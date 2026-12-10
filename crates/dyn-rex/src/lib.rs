//! Watches the Rex terminal, read-only, for the island's developer
//! activities ([`dyn_core::rex`], [`dyn_core::dev`]).
//!
//! It runs the `rex` CLI (never a shell): one long-lived
//! `rex events --json --all` stream for pushes, and a handful of read-only
//! `rex api call` requests for the snapshot when it connects ([`Call`]: the
//! complete list). Every invocation passes `--autostart=false`, so the
//! island never starts a Rex server. The one call that changes anything in
//! Rex is [`focus`], and only for the user's click on a Rex card.
//!
//! It runs only while the Rex app is running (the app's `rex_running`
//! check, polled every few seconds while idle, so ~0 % CPU); the stream
//! itself is push-only. Rex may not push `process_changed` for blocks that
//! no client watches; until one arrives on a connection, the foreground of
//! each block is re-read every [`FALLBACK_POLL`].

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dyn_core::dev::DevEvent;
use dyn_core::rex::{self, RexBoard, RexMsg, RexOut};
use dyn_core::{Event, EventSink};

/// How often the idle watcher checks whether Rex started.
pub const IDLE_POLL: Duration = Duration::from_secs(5);
/// How often a connected watcher checks that Rex still runs.
pub const LIVE_CHECK: Duration = Duration::from_secs(5);
/// Re-read foreground processes this often until Rex pushes `process_changed`.
pub const FALLBACK_POLL: Duration = Duration::from_secs(10);
/// Re-read a session's blocks once its view changes stop for this long ...
const VIEW_SETTLE: Duration = Duration::from_millis(400);
/// ... or at the latest this long after the first change.
const VIEW_MAX_WAIT: Duration = Duration::from_secs(3);
/// Pause before reconnecting after the stream ended.
pub const RECONNECT: Duration = Duration::from_secs(3);
/// Each request's own limit (the CLI's `--timeout`).
const CALL_TIMEOUT: &str = "--timeout=5s";

/// The read-only requests the watcher makes. Nothing else is ever sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// `rex ls --json`.
    ListSessions,
    /// `session.list_blocks`.
    ListBlocks { session: String },
    /// `com.superlogical.terminal.process` (foreground process; no arguments,
    /// no output text).
    Process { session: String, block: String },
    /// `com.superlogical.terminal.program_status` (OSC 7501 records).
    ProgramStatus { session: String, block: String },
}

/// A Rex id we pass on: `kind:` + uuid-ish characters only (so it can never
/// be read as a flag or break the JSON we build).
pub fn valid_id(id: &str) -> bool {
    let ok = |prefix: &str| {
        id.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    };
    ok("session:") || ok("block:")
}

impl Call {
    /// The CLI arguments (after the binary), or `None` for an invalid id.
    pub fn args(&self) -> Option<Vec<String>> {
        let block_call = |method: &str, session: &str, block: &str| {
            (valid_id(session) && valid_id(block)).then(|| {
                let json = format!(r#"{{"session_id":"{session}","block_id":"{block}","args":{{}}}}"#);
                vec!["api".into(), "call".into(), method.into(), json]
            })
        };
        let mut a = match self {
            Call::ListSessions => Some(vec!["ls".into(), "--json".into()]),
            Call::ListBlocks { session } => valid_id(session).then(|| {
                vec!["api".into(), "call".into(), "session.list_blocks".into(), format!(r#"{{"session_id":"{session}"}}"#)]
            }),
            Call::Process { session, block } => block_call("com.superlogical.terminal.process", session, block),
            Call::ProgramStatus { session, block } => block_call("com.superlogical.terminal.program_status", session, block),
        }?;
        a.splice(0..0, ["--autostart=false".to_string(), CALL_TIMEOUT.to_string()]);
        Some(a)
    }
}

/// The event stream's arguments.
pub fn events_args() -> Vec<String> {
    ["--autostart=false", "events", "--json", "--all"].map(String::from).to_vec()
}

/// `rex focus -s <session> <block>`: the user clicked a Rex card. `None`
/// for an invalid id.
pub fn focus_args(session: &str, block: &str) -> Option<Vec<String>> {
    (valid_id(session) && valid_id(block)).then(|| {
        ["--autostart=false", CALL_TIMEOUT, "focus", "-s", session, block].map(String::from).to_vec()
    })
}

/// Where the `rex` CLI may live.
fn candidates() -> Vec<PathBuf> {
    let mut c = Vec::new();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        if let Some(h) = &home {
            c.push(h.join("Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex"));
        }
        c.push(PathBuf::from("/Applications/Rex.app/Contents/Helpers/rex"));
    }
    if cfg!(windows) {
        if let Some(l) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            c.push(l.join("Programs").join("Rex").join("rex.exe"));
            c.push(l.join("com.superlogical.rex").join("rex.exe"));
        }
    } else {
        c.push(PathBuf::from("/opt/homebrew/bin/rex"));
        c.push(PathBuf::from("/usr/local/bin/rex"));
        if let Some(h) = &home {
            c.push(h.join(".local/bin/rex"));
        }
    }
    c
}

/// The `rex` CLI, if Rex is installed. A `rex` found on `PATH` only counts
/// when `rex version` names Rex (another tool may share the name).
pub fn find_rex() -> Option<PathBuf> {
    if let Some(p) = candidates().into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    let exe = if cfg!(windows) { "rex.exe" } else { "rex" };
    let path = std::env::var_os("PATH")?;
    let p = std::env::split_paths(&path).map(|d| d.join(exe)).find(|p| p.is_file())?;
    let out = Command::new(&p).arg("version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).starts_with("rex ").then_some(p)
}

fn command(bin: &Path, args: &[String]) -> Command {
    let mut c = Command::new(bin);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Run one read-only [`Call`]; its JSON on success.
fn call(bin: &Path, c: &Call) -> Option<String> {
    let out = command(bin, &c.args()?).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The user clicked a Rex card: focus that block (detached; the result is
/// not awaited). Returns whether the command started.
pub fn focus(session: &str, block: &str) -> bool {
    let (Some(bin), Some(args)) = (find_rex(), focus_args(session, block)) else { return false };
    match command(&bin, &args).stdout(Stdio::null()).spawn() {
        Ok(mut child) => {
            // Reap it off the caller's thread.
            thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------- watcher

struct Shared {
    stop: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Shared {
    fn kill_child(&self) {
        if let Some(mut c) = self.child.lock().ok().and_then(|mut g| g.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Sleep `d`, waking early when stopped. Returns false once stopped.
    fn nap(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            thread::sleep(Duration::from_millis(250).min(end.saturating_duration_since(Instant::now())));
        }
        !self.stop.load(Ordering::Relaxed)
    }
}

/// A running watcher; stops on [`Watcher::stop`] or drop.
pub struct Watcher {
    shared: Arc<Shared>,
}

impl Watcher {
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.kill_child();
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Is the Rex app running (the app's check: `NSWorkspace` / the process list)?
pub type RunningCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// Start watching. Events arrive as [`Event::Dev`].
pub fn start(sink: EventSink, rex_running: RunningCheck) -> Watcher {
    let shared = Arc::new(Shared { stop: AtomicBool::new(false), child: Mutex::new(None) });
    let sh = shared.clone();
    let spawned = thread::Builder::new().name("rex-watch".into()).spawn(move || supervise(&sh, &sink, &rex_running));
    if spawned.is_err() {
        shared.stop.store(true, Ordering::Relaxed);
    }
    Watcher { shared }
}

fn supervise(sh: &Shared, sink: &EventSink, rex_running: &RunningCheck) {
    while !sh.stop.load(Ordering::Relaxed) {
        if !rex_running() {
            if !sh.nap(IDLE_POLL) {
                break;
            }
            continue;
        }
        let Some(bin) = find_rex() else {
            if !sh.nap(IDLE_POLL * 6) {
                break;
            }
            continue;
        };
        connect(sh, sink, rex_running, &bin);
        sh.kill_child();
        sink(Event::Dev(DevEvent::RexGone));
        if !sh.nap(RECONNECT) {
            break;
        }
    }
}

/// Seconds since `t0`, the tracker's clock.
fn secs(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64()
}

/// Re-read a session's blocks; seed the new ones.
fn refresh_blocks(bin: &Path, board: &mut RexBoard, session: &str) {
    let Some(json) = call(bin, &Call::ListBlocks { session: session.into() }) else { return };
    for block in board.set_blocks(session, rex::parse_blocks(&json)) {
        seed_block(bin, board, session, &block);
    }
}

fn seed_block(bin: &Path, board: &mut RexBoard, session: &str, block: &str) {
    let fg = call(bin, &Call::Process { session: session.into(), block: block.into() }).and_then(|j| rex::parse_process(&j));
    let records = call(bin, &Call::ProgramStatus { session: session.into(), block: block.into() })
        .map(|j| rex::parse_program_status(&j))
        .unwrap_or_default();
    board.seed(session, block, fg, records);
}

fn refresh_sessions(bin: &Path, board: &mut RexBoard) {
    let Some(json) = call(bin, &Call::ListSessions) else { return };
    let sessions = rex::parse_sessions(&json);
    let ids: Vec<String> = sessions.iter().map(|(id, _)| id.clone()).collect();
    board.set_sessions(sessions);
    for id in ids {
        refresh_blocks(bin, board, &id);
    }
}

/// One connection: snapshot, then the stream until it ends, Rex quits or the
/// watcher stops.
fn connect(sh: &Shared, sink: &EventSink, rex_running: &RunningCheck, bin: &Path) {
    // Stream first, so nothing between the snapshot and the stream is lost.
    let Ok(mut child) = command(bin, &events_args()).stdout(Stdio::piped()).spawn() else { return };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    if let Ok(mut g) = sh.child.lock() {
        *g = Some(child);
    }
    let (tx, rx) = mpsc::channel::<String>();
    let reader = thread::Builder::new().name("rex-events".into()).spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    if reader.is_err() {
        return;
    }

    let t0 = Instant::now();
    let mut board = RexBoard::new();
    refresh_sessions(bin, &mut board);
    let mut running = board.running();
    sink(Event::Dev(DevEvent::RexRunning(running.clone())));

    let mut pushed_process = false;
    let mut last_check = Instant::now();
    let mut last_poll = Instant::now();
    // Sessions whose blocks to re-read (`None` key: the session list), and
    // since when: view changes come in bursts, so they are re-read once the
    // burst settles ([`VIEW_SETTLE`]) or at most every [`VIEW_MAX_WAIT`].
    let mut dirty: Vec<Option<String>> = Vec::new();
    let mut dirty_since: Option<Instant> = None;
    let mut last_line = Instant::now();
    loop {
        if sh.stop.load(Ordering::Relaxed) {
            return;
        }
        let mut msgs: Vec<RexMsg> = Vec::new();
        let wait = if dirty.is_empty() { LIVE_CHECK } else { VIEW_SETTLE };
        match rx.recv_timeout(wait) {
            Ok(line) => {
                last_line = Instant::now();
                let msg = rex::parse_event_line(&line);
                pushed_process |= matches!(msg, Some(RexMsg::Process { .. }));
                msgs.extend(msg);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if last_check.elapsed() >= LIVE_CHECK {
            last_check = Instant::now();
            if !rex_running() {
                return;
            }
        }
        // Fallback until Rex pushes foreground changes itself.
        if !pushed_process && last_poll.elapsed() >= FALLBACK_POLL {
            last_poll = Instant::now();
            for (session, block) in board.blocks() {
                // A failed read changes nothing (it is not "back at the prompt").
                let Some(json) = call(bin, &Call::Process { session: session.clone(), block: block.clone() }) else { continue };
                msgs.push(RexMsg::Process { session_id: session, block_id: block, foreground: rex::parse_process(&json) });
            }
        }
        for msg in msgs {
            let structural = match &msg {
                RexMsg::ViewChanged { session_id } | RexMsg::BlockCreated { session_id, .. } => Some(Some(session_id.clone())),
                RexMsg::SessionsChanged => Some(None),
                _ => None,
            };
            for out in board.apply(msg, secs(t0)) {
                sink(Event::Dev(match out {
                    RexOut::Status(ch) => DevEvent::RexStatus(ch),
                    RexOut::Done(ev) => DevEvent::CommandDone(ev),
                }));
            }
            if let Some(key) = structural {
                if !dirty.contains(&key) {
                    dirty.push(key);
                }
                dirty_since.get_or_insert_with(Instant::now);
            }
        }
        let settled = last_line.elapsed() >= VIEW_SETTLE || dirty_since.is_some_and(|t| t.elapsed() >= VIEW_MAX_WAIT);
        if !dirty.is_empty() && settled {
            dirty_since = None;
            if dirty.contains(&None) {
                dirty.clear();
                refresh_sessions(bin, &mut board);
            }
            for session in dirty.drain(..).flatten() {
                refresh_blocks(bin, &mut board, &session);
            }
        }
        let now_running = board.running();
        if now_running != running {
            running = now_running;
            sink(Event::Dev(DevEvent::RexRunning(running.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "session:01a258cc-12de-768b-b4ed-000000000000";
    const B: &str = "block:01a258a1-2192-7d0b-a07c-000000000000";

    #[test]
    fn only_read_only_requests_never_autostart() {
        let calls = [
            Call::ListSessions,
            Call::ListBlocks { session: S.into() },
            Call::Process { session: S.into(), block: B.into() },
            Call::ProgramStatus { session: S.into(), block: B.into() },
        ];
        for c in &calls {
            let a = c.args().unwrap();
            assert_eq!(a[0], "--autostart=false", "{c:?}");
            assert!(a[2] == "ls" || (a[2] == "api" && a[3] == "call"), "{c:?}");
        }
        assert_eq!(calls[2].args().unwrap()[4], "com.superlogical.terminal.process");
        assert_eq!(calls[2].args().unwrap()[5], format!(r#"{{"session_id":"{S}","block_id":"{B}","args":{{}}}}"#));
        assert_eq!(events_args(), ["--autostart=false", "events", "--json", "--all"]);
    }

    #[test]
    fn ids_are_validated_before_use() {
        assert!(valid_id(S) && valid_id(B));
        for bad in ["", "session:", "--kill", "session:a\"b", "block:a b", "window:1", "session:x;rm"] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert_eq!(Call::ListBlocks { session: "--all".into() }.args(), None);
        assert_eq!(focus_args(S, "block:\"}"), None);
        assert_eq!(focus_args(S, B).unwrap()[2..], ["focus", "-s", S, B]);
    }
}
