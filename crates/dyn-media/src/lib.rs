//! Now-playing for all apps on macOS, including 15.4+ where MediaRemote is
//! restricted to entitled processes.
//!
//! Primary path: the vendored [mediaremote-adapter] (BSD-3-Clause) — a small
//! framework loaded into the entitled `/usr/bin/perl`, streaming JSON lines.
//! The crate runs `/usr/bin/perl mediaremote-adapter.pl <framework> stream`
//! as a supervised child process (restart with backoff, killed on drop).
//! Fallback: AppleScript polling of Spotify / Music.
//!
//! # Helper files
//!
//! [`helper_dir`] must contain (all produced by `helper/build-helper.sh`,
//! which `build.rs` runs into `$OUT_DIR/media-helper`):
//!
//! ```text
//! media-helper/
//!   mediaremote-adapter.pl
//!   MediaRemoteAdapter.framework/        (keep symlinks: cp -R / ditto)
//!   MediaRemoteAdapterTestClient
//!   LICENSE-mediaremote-adapter
//! ```
//!
//! In a release `.app` they go in `22nd Dynamic.app/Contents/Resources/media-helper/`.
//! The framework is *not* linked against; it is only passed to perl.
//!
//! [mediaremote-adapter]: https://github.com/ungive/mediaremote-adapter

mod activate;
mod adapter;
mod applescript;
mod dedup;
pub mod artgate;
pub mod browsers;
pub mod guard;
pub mod youtube;
mod noise;

pub use adapter::{artwork_id, AdapterState};
pub use artgate::{ArtDecision, ArtworkGate};
pub use dedup::Deduper;
pub use guard::MusicGuard;
pub use noise::{is_browser, is_noise};

use dyn_core::{Event, EventSink, MediaCommand, NowPlaying};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const SCRIPT: &str = "mediaremote-adapter.pl";
const FRAMEWORK: &str = "MediaRemoteAdapter.framework";
const TEST_CLIENT: &str = "MediaRemoteAdapterTestClient";
const PERL: &str = "/usr/bin/perl";

/// Directory holding the adapter helper files. Checked in order:
/// 1. `<exe>/../Resources/media-helper` (inside an `.app` bundle),
/// 2. `$DYN_MEDIA_HELPER_DIR`,
/// 3. the build output dir baked in at compile time (dev builds).
pub fn helper_dir() -> PathBuf {
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("../Resources/media-helper")))
        .filter(|p| p.is_dir())
    {
        return p.canonicalize().unwrap_or(p);
    }
    if let Some(d) = std::env::var_os("DYN_MEDIA_HELPER_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    PathBuf::from(env!("DYN_MEDIA_BUILD_HELPER_DIR"))
}

/// Resolved helper file paths.
#[derive(Debug, Clone)]
struct Helper {
    script: PathBuf,
    framework: PathBuf,
    test_client: PathBuf,
}

impl Helper {
    fn locate(dir: &Path) -> Option<Self> {
        let h = Helper {
            script: dir.join(SCRIPT),
            framework: dir.join(FRAMEWORK),
            test_client: dir.join(TEST_CLIENT),
        };
        (h.script.is_file() && h.framework.join("MediaRemoteAdapter").exists()).then_some(h)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(PERL);
        c.arg(&self.script).arg(&self.framework);
        if args.first() == Some(&"test") {
            c.arg(&self.test_client);
        }
        c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
        c
    }
}

/// MediaRemote command ids understood by the adapter's `send`.
fn mr_command_id(cmd: MediaCommand) -> Option<u32> {
    Some(match cmd {
        MediaCommand::Play => 0,
        MediaCommand::Pause => 1,
        MediaCommand::TogglePlayPause => 2,
        MediaCommand::Next => 4,
        MediaCommand::Previous => 5,
        MediaCommand::Seek(_) | MediaCommand::SetShuffle(_) | MediaCommand::SetRepeat(_) => return None,
    })
}

/// Web players (Safari / Chrome tabs via the Media Session API) list Play and Pause
/// but not TogglePlayPause, so MediaRemote rejects id 2 for them: resolve the toggle
/// from the known playing state; unknown state keeps the toggle.
fn resolve_toggle(cmd: MediaCommand, playing: Option<bool>) -> MediaCommand {
    match (cmd, playing) {
        (MediaCommand::TogglePlayPause, Some(true)) => MediaCommand::Pause,
        (MediaCommand::TogglePlayPause, Some(false)) => MediaCommand::Play,
        _ => cmd,
    }
}

/// Adapter arguments for a command: `send <id>`, `seek <micros>`,
/// `shuffle <mode>` or `repeat <mode>` (MediaRemote modes: shuffle 1 off,
/// 3 tracks; repeat 1 off, 2 track, 3 playlist).
fn adapter_args(cmd: MediaCommand) -> Option<Vec<String>> {
    let (f, v) = match cmd {
        MediaCommand::Seek(s) => ("seek", ((s.max(0.0) * 1_000_000.0) as u64).to_string()),
        MediaCommand::SetShuffle(on) => ("shuffle", if on { "3" } else { "1" }.to_owned()),
        MediaCommand::SetRepeat(m) => ("repeat", adapter::repeat_code(m).to_string()),
        _ => ("send", mr_command_id(cmd)?.to_string()),
    };
    Some(vec![f.to_owned(), v])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Starting,
    Adapter,
    AppleScript,
}

struct Shared {
    sink: EventSink,
    stop: Mutex<bool>,
    stop_cv: Condvar,
    child: Mutex<Option<Child>>,
    mode: Mutex<Mode>,
    /// Last full snapshot (with artwork), for commands / activation.
    current: Mutex<Option<NowPlaying>>,
    helper: Option<Helper>,
    /// What the AppleScript fallback's reads wait on (`applescript::next_poll`).
    poll: Mutex<PollHints>,
    poll_cv: Condvar,
}

/// The app's hints to the AppleScript fallback.
#[derive(Debug, Default)]
struct PollHints {
    /// Bundle ids of the scriptable players running (the app's launch / quit
    /// notifications); `None`: unknown, `pgrep` each round.
    running: Option<Vec<String>>,
    /// The island is off screen (fullscreen app, "Hide island", displays asleep).
    hidden: bool,
    /// Read again now (a player's change notification, a command, a launch).
    poked: bool,
}

impl Shared {
    /// Update the fallback's hints and wake its wait.
    fn hint(&self, f: impl FnOnce(&mut PollHints)) {
        let mut h = self.poll.lock().unwrap();
        f(&mut h);
        h.poked = true;
        self.poll_cv.notify_all();
    }

    /// Sleeps until `d` passes (no timer with `None`), a poke, or shutdown.
    /// Returns (shutdown, woken by a poke).
    fn wait_poll(&self, d: Option<Duration>) -> (bool, bool) {
        let g = self.poll.lock().unwrap();
        let keep = |h: &mut PollHints| !h.poked && !self.stopped();
        let mut g = match d {
            Some(d) => self.poll_cv.wait_timeout_while(g, d, keep).unwrap().0,
            None => self.poll_cv.wait_while(g, keep).unwrap(),
        };
        let poked = std::mem::take(&mut g.poked);
        (self.stopped(), poked)
    }

    fn stopped(&self) -> bool {
        *self.stop.lock().unwrap()
    }

    /// Sleeps up to `d`; returns true if shutdown was requested.
    fn wait(&self, d: Duration) -> bool {
        let g = self.stop.lock().unwrap();
        let (g, _) = self.stop_cv.wait_timeout_while(g, d, |s| !*s).unwrap();
        *g
    }

    fn publish(&self, dedup: &mut Deduper, np: Option<NowPlaying>) {
        *self.current.lock().unwrap() = np.clone();
        if let Some(ev) = dedup.filter(np) {
            if !self.stopped() {
                (self.sink)(Event::NowPlaying(ev));
            }
        }
    }

    fn kill_child(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Supervises the now-playing source and executes media commands.
pub struct MediaController {
    shared: Arc<Shared>,
    /// Commands run one at a time, in order, on a dedicated thread.
    commands: std::sync::mpsc::Sender<Job>,
}

/// A queued command; `target` = AppleScript app to address directly instead
/// of the system now-playing app.
struct Job {
    cmd: MediaCommand,
    target: Option<&'static str>,
}

/// AppleScript name of a player that can be commanded directly.
pub fn applescript_target(bundle_id: &str) -> Option<&'static str> {
    match bundle_id {
        applescript::SPOTIFY => Some("Spotify"),
        applescript::MUSIC => Some("Music"),
        _ => None,
    }
}

impl MediaController {
    /// Starts the background worker. Events go to `sink` from a background thread.
    pub fn start(sink: EventSink) -> Self {
        Self::start_with_helper_dir(sink, &helper_dir())
    }

    /// Like [`start`](Self::start) with an explicit helper directory.
    pub fn start_with_helper_dir(sink: EventSink, dir: &Path) -> Self {
        let shared = Arc::new(Shared {
            sink,
            stop: Mutex::new(false),
            stop_cv: Condvar::new(),
            child: Mutex::new(None),
            mode: Mutex::new(Mode::Starting),
            current: Mutex::new(None),
            helper: Helper::locate(dir),
            poll: Mutex::new(PollHints::default()),
            poll_cv: Condvar::new(),
        });
        let s = Arc::clone(&shared);
        thread::Builder::new()
            .name("dyn-media".into())
            .spawn(move || worker(s))
            .expect("spawn dyn-media worker");
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let s = Arc::clone(&shared);
        thread::Builder::new()
            .name("dyn-media-cmd".into())
            .spawn(move || command_worker(s, rx))
            .expect("spawn dyn-media command worker");
        MediaController { shared, commands: tx }
    }

    /// Sends a playback command to the current source (non-blocking).
    /// Commands execute sequentially in send order; queued seeks collapse to
    /// the latest one, so an older seek can never land after a newer one.
    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.commands.send(Job { cmd, target: None });
    }

    /// Send `cmd` to a specific player (the one the island shows) when it can be
    /// scripted; otherwise to the system now-playing app.
    pub fn send_to(&self, bundle_id: &str, cmd: MediaCommand) {
        let _ = self.commands.send(Job { cmd, target: applescript_target(bundle_id) });
    }

    /// Bring a specific track's app to the front (see [`Self::activate_source_app`]).
    pub fn activate(&self, np: &NowPlaying) {
        let (bundle, title) = (np.bundle_id.clone(), np.title.clone());
        thread::spawn(move || activate::activate(&bundle, &title));
    }

    /// Brings the source app to the front; for browsers, best-effort selects the
    /// tab whose title contains the track title (Safari, Chrome, Arc, Brave, Edge).
    /// Non-blocking. May trigger a one-time Automation permission prompt.
    pub fn activate_source_app(&self) {
        let Some(np) = self.shared.current.lock().unwrap().clone() else {
            return;
        };
        thread::spawn(move || activate::activate(&np.bundle_id, &np.title));
    }

    /// True while the MediaRemote adapter (rather than AppleScript) is in use.
    pub fn using_adapter(&self) -> bool {
        *self.shared.mode.lock().unwrap() == Mode::Adapter
    }

    /// The bundle ids the AppleScript fallback can read (Spotify, Music):
    /// the ones whose launch / quit the app reports.
    pub fn scriptable_players() -> impl Iterator<Item = &'static str> {
        applescript::PLAYERS.iter().map(|(_, bid, _)| *bid)
    }

    /// The scriptable players running now (bundle ids, from the app's
    /// launch / quit notifications): the fallback then never runs `pgrep`,
    /// and reads nothing while none runs.
    pub fn set_players_running<S: AsRef<str>>(&self, bundle_ids: &[S]) {
        let ids = bundle_ids.iter().map(|b| b.as_ref().to_owned()).collect();
        self.shared.hint(|h| h.running = Some(ids));
    }

    /// The island is on screen or not: the fallback reads less often while hidden.
    pub fn set_visible(&self, visible: bool) {
        self.shared.hint(|h| h.hidden = !visible);
    }

    /// A player said its state changed (its distributed notification): the
    /// fallback reads now. A no-op cost for the adapter.
    pub fn poke(&self) {
        self.shared.hint(|_| {});
    }
}

impl Drop for MediaController {
    fn drop(&mut self) {
        *self.shared.stop.lock().unwrap() = true;
        self.shared.stop_cv.notify_all();
        // Under the poll lock: the fallback is either waiting (woken) or
        // about to check `stopped` (sees it).
        {
            let _g = self.shared.poll.lock().unwrap();
            self.shared.poll_cv.notify_all();
        }
        self.shared.kill_child();
    }
}

// ---------------------------------------------------------------- worker

const MAX_QUICK_FAILURES: u32 = 5;
const HEALTHY_RUNTIME: Duration = Duration::from_secs(20);
const TEST_TIMEOUT: Duration = Duration::from_secs(8);

fn worker(s: Arc<Shared>) {
    let ok = match &s.helper {
        Some(h) => adapter_test(&s, h),
        None => false,
    };
    if ok && !s.stopped() {
        *s.mode.lock().unwrap() = Mode::Adapter;
        if run_adapter(&s) {
            return; // shut down
        }
    }
    *s.mode.lock().unwrap() = Mode::AppleScript;
    run_applescript(&s);
}

/// Runs the adapter's `test` command (exit 0 = MediaRemote usable).
fn adapter_test(s: &Shared, h: &Helper) -> bool {
    let Ok(mut child) = h.command(&["test"]).stdout(Stdio::null()).spawn() else {
        return false;
    };
    let deadline = Instant::now() + TEST_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) if Instant::now() < deadline && !s.stopped() => {
                thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Returns true on shutdown, false when the adapter keeps failing.
fn run_adapter(s: &Arc<Shared>) -> bool {
    let h = s.helper.clone().expect("helper");
    let mut quick_failures = 0u32;
    loop {
        if s.stopped() {
            return true;
        }
        let started = Instant::now();
        let spawned = h
            .command(&["stream", "--micros", "--debounce=100"])
            .stdout(Stdio::piped())
            .spawn();
        if let Ok(mut child) = spawned {
            let stdout = child.stdout.take();
            *s.child.lock().unwrap() = Some(child);
            if s.stopped() {
                s.kill_child();
                return true;
            }
            if let Some(out) = stdout {
                let mut state = AdapterState::new();
                let mut dedup = Deduper::new();
                // Keep the dedup baseline across restarts to avoid flicker.
                if let Some(cur) = s.current.lock().unwrap().clone() {
                    dedup.filter(Some(cur));
                }
                for line in BufReader::new(out).lines() {
                    let Ok(line) = line else { break };
                    if let Ok(np) = state.apply_line(&line) {
                        s.publish(&mut dedup, np);
                    }
                }
            }
            s.kill_child();
        }
        if s.stopped() {
            return true;
        }
        if started.elapsed() >= HEALTHY_RUNTIME {
            quick_failures = 0;
        } else {
            quick_failures += 1;
            if quick_failures >= MAX_QUICK_FAILURES {
                return false;
            }
        }
        let backoff = Duration::from_secs((1u64 << quick_failures.min(5)).min(30));
        if s.wait(backoff) {
            return true;
        }
    }
}

fn run_applescript(s: &Arc<Shared>) {
    let mut dedup = Deduper::new();
    let mut art_cache: HashMap<String, (Arc<Vec<u8>>, String)> = HashMap::new();
    // Reads in a row with nothing playing (the back-off).
    let mut idle_reads = 0u32;
    loop {
        let (known, visible) = {
            let mut h = s.poll.lock().unwrap();
            h.poked = false;
            (h.running.clone(), !h.hidden)
        };
        // Only a player that runs is asked (AppleScript would launch it);
        // with the app's launch / quit reports, no `pgrep` at all.
        let running: Vec<_> = applescript::PLAYERS
            .iter()
            .filter(|(proc_name, bid, _)| match &known {
                Some(ids) => ids.iter().any(|b| b == bid),
                None => applescript::is_running(proc_name),
            })
            .collect();
        let replies: Vec<_> = running
            .iter()
            .filter_map(|(_, bid, app)| applescript::query(app, bid))
            .collect();
        let best = replies
            .iter()
            .position(|r| r.np.is_playing)
            .or(if replies.is_empty() { None } else { Some(0) })
            .map(|i| &replies[i]);
        let np = best.map(|r| {
            let mut np = r.np.clone();
            if let Some(url) = &r.artwork_url {
                if !art_cache.contains_key(url) {
                    if let Some(bytes) = applescript::fetch_url(url) {
                        art_cache.clear();
                        let id = artwork_id(&bytes);
                        art_cache.insert(url.clone(), (Arc::new(bytes), id));
                    }
                }
                if let Some((b, id)) = art_cache.get(url) {
                    np.artwork = Some(Arc::clone(b));
                    np.artwork_id = Some(id.clone());
                }
            }
            np
        });
        let playing = np.as_ref().is_some_and(|n| n.is_playing);
        if playing {
            idle_reads = 0;
        }
        let wait = applescript::next_poll(applescript::PollState {
            known: known.is_some(),
            any_running: !running.is_empty(),
            playing,
            visible,
            idle_reads,
        });
        if !playing {
            idle_reads = idle_reads.saturating_add(1);
        }
        s.publish(&mut dedup, np);
        let (stop, poked) = s.wait_poll(wait);
        if stop {
            return;
        }
        if poked {
            // Something changed (a player's notification, a command): quick
            // reads again.
            idle_reads = 0;
        }
    }
}

/// Executes media commands one at a time, in order. Consecutive queued seeks
/// collapse into the newest, so a drag/re-seek never lands on a stale spot.
fn command_worker(shared: Arc<Shared>, rx: std::sync::mpsc::Receiver<Job>) {
    while let Ok(mut job) = rx.recv() {
        if matches!(job.cmd, MediaCommand::Seek(_)) {
            let mut later = Vec::new();
            while let Ok(next) = rx.try_recv() {
                match next.cmd {
                    MediaCommand::Seek(_) if later.is_empty() && next.target == job.target => job = next,
                    _ => later.push(next),
                }
            }
            run_job(&shared, job);
            for j in later {
                run_job(&shared, j);
            }
        } else {
            run_job(&shared, job);
        }
    }
}

fn run_job(shared: &Shared, job: Job) {
    match job.target {
        Some(app) => {
            let _ = applescript::osascript(&applescript::command_script(app, job.cmd), &[]);
            // The fallback shows the result at once (no wait for its timer).
            shared.hint(|_| {});
        }
        None => run_command(shared, job.cmd),
    }
}

fn run_command(shared: &Shared, cmd: MediaCommand) {
    let mode = *shared.mode.lock().unwrap();
    let current = shared.current.lock().unwrap().clone();
    match (mode, shared.helper.clone()) {
        (Mode::Adapter, Some(h)) => {
            let cmd = resolve_toggle(cmd, current.as_ref().map(|n| n.is_playing));
            let Some(args) = adapter_args(cmd) else { return };
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let _ = h.command(&args).stdout(Stdio::null()).status();
        }
        _ => {
            let app = match current.as_ref().map(|n| n.bundle_id.as_str()) {
                Some(applescript::SPOTIFY) => "Spotify",
                Some(applescript::MUSIC) => "Music",
                _ => return,
            };
            let _ = applescript::osascript(&applescript::command_script(app, cmd), &[]);
            shared.hint(|_| {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scriptable_players() {
        assert_eq!(applescript_target("com.spotify.client"), Some("Spotify"));
        assert_eq!(applescript_target("com.apple.Music"), Some("Music"));
        assert_eq!(applescript_target("com.google.Chrome"), None);
    }

    #[test]
    fn command_ids() {
        assert_eq!(mr_command_id(MediaCommand::Play), Some(0));
        assert_eq!(mr_command_id(MediaCommand::TogglePlayPause), Some(2));
        assert_eq!(mr_command_id(MediaCommand::Next), Some(4));
        assert_eq!(mr_command_id(MediaCommand::Previous), Some(5));
        assert_eq!(mr_command_id(MediaCommand::Seek(1.0)), None);
        assert_eq!(mr_command_id(MediaCommand::SetShuffle(true)), None);
    }

    #[test]
    fn toggle_resolves_to_play_or_pause_for_web_players() {
        assert_eq!(resolve_toggle(MediaCommand::TogglePlayPause, Some(true)), MediaCommand::Pause);
        assert_eq!(resolve_toggle(MediaCommand::TogglePlayPause, Some(false)), MediaCommand::Play);
        assert_eq!(resolve_toggle(MediaCommand::TogglePlayPause, None), MediaCommand::TogglePlayPause);
        assert_eq!(resolve_toggle(MediaCommand::Next, Some(true)), MediaCommand::Next);
    }

    #[test]
    fn adapter_arguments() {
        let a = |c| adapter_args(c).unwrap().join(" ");
        assert_eq!(a(MediaCommand::Next), "send 4");
        assert_eq!(a(MediaCommand::Seek(1.5)), "seek 1500000");
        assert_eq!(a(MediaCommand::SetShuffle(true)), "shuffle 3");
        assert_eq!(a(MediaCommand::SetShuffle(false)), "shuffle 1");
        assert_eq!(a(MediaCommand::SetRepeat(dyn_core::RepeatMode::Off)), "repeat 1");
        assert_eq!(a(MediaCommand::SetRepeat(dyn_core::RepeatMode::One)), "repeat 2");
        assert_eq!(a(MediaCommand::SetRepeat(dyn_core::RepeatMode::All)), "repeat 3");
    }

    #[test]
    fn helper_locate_requires_files() {
        assert!(Helper::locate(Path::new("/nonexistent")).is_none());
    }

    #[test]
    fn env_override_used_outside_bundle() {
        // Test binaries are not inside an .app, so (b)/(c) apply.
        let d = helper_dir();
        assert!(!d.as_os_str().is_empty());
    }
}
