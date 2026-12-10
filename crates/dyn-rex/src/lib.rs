//! Watches the Rex terminal, read-only, for the island's developer
//! activities ([`dyn_core::rex`], [`dyn_core::dev`]).
//!
//! It runs the `rex` CLI (never a shell): one long-lived
//! `rex events --json --all` stream for pushes, and a handful of read-only
//! `rex api call` requests for snapshots ([`Call`]: the complete list).
//! Every invocation passes `--autostart=false`, so the island never starts a
//! Rex server. The one call that changes anything in Rex is [`Watcher::focus`], and
//! only for the user's click on a Rex card.
//!
//! Dev server ports: each terminal block's `com.superlogical.terminal.ports`
//! is read once when the block is first seen (silently), then the pushed
//! `ports_changed` block event carries the whole list ([`dyn_core::rex_ports`]).
//!
//! Remote hosts: [`start_remote`] watches another Rex server by its host
//! label (`rex -S <label> …`, [`dyn_core::rex_hosts::valid_label`]); its
//! cards carry the host's label. [`Hub`] runs the local watcher and one per
//! enabled host, and merges what they report.
//!
//! Nothing polls. While Rex is not running ([`Watcher::set_rex_running`],
//! driven by the app's launch / quit notifications) the thread sleeps on a
//! condition variable; while connected it blocks on the stream. On Windows,
//! where there is no launch notification, the local watcher first checks that
//! the server's named pipe (`\\.\pipe\rex-<user SID>`) exists, which spawns
//! nothing; only then does it run the CLI. The check backs off 5 s -> 60 s and
//! runs again at once on [`Watcher::reconnect_now`]. [`find_rex`] is cached
//! (path + modification time), so `rex version` runs once per install. With
//! `event_scope` `all` the server sends every `block_event`, and
//! `process_changed` "is sent when the terminal's foreground process
//! changes" (Rex API docs), so foregrounds are never re-read.

use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dyn_core::dev::{CommandSource, DevEvent};
use dyn_core::rex::{self, RexBoard, RexMsg, RexOut, RexState, RunningBlock, StatusChange};
use dyn_core::rex_hosts;
use dyn_core::rex_ports::{self, PortBoard, PortNudges, PortOut};
use dyn_core::{Event, EventSink};

pub mod action;
pub mod output;

/// First pause before reconnecting after the stream ended; it doubles up to
/// [`RECONNECT_MAX`] while connections keep failing.
pub const RECONNECT: Duration = Duration::from_secs(3);
pub const RECONNECT_MAX: Duration = Duration::from_secs(60);
/// Windows: the local server's pipe is looked for this often while it is
/// missing, doubling up to [`SERVER_PROBE_MAX`].
pub const SERVER_PROBE: Duration = Duration::from_secs(5);
pub const SERVER_PROBE_MAX: Duration = Duration::from_secs(60);
/// A connection that lasted this long resets the back-off.
const HEALTHY: Duration = Duration::from_secs(60);
/// Re-read a session once its view changes stop for this long ...
const VIEW_SETTLE: Duration = Duration::from_millis(400);
/// ... or at the latest this long after the first change.
const VIEW_MAX_WAIT: Duration = Duration::from_secs(3);
/// Longest event line read; longer ones are skipped (never buffered whole).
pub const MAX_LINE: usize = 1 << 20;
/// Event lines buffered between the reader and the tracker.
const QUEUE: usize = 256;
/// Each request's own limit (the CLI's `--timeout`).
const CALL_TIMEOUT: &str = "--timeout=5s";

/// The read-only requests the watcher makes. Nothing else is ever sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// `rex ls --json`.
    ListSessions,
    /// `session.list_blocks`.
    ListBlocks { session: String },
    /// `session.view` (windows and focused blocks; structure only).
    View { session: String },
    /// `client.list` (which sessions the Rex windows show).
    Clients,
    /// `com.superlogical.terminal.process` (foreground process; no output text).
    Process { session: String, block: String },
    /// `com.superlogical.terminal.program_status` (OSC 7501 records).
    ProgramStatus { session: String, block: String },
    /// `com.superlogical.terminal.ports` (listening TCP ports and their
    /// programs' names; Rex never returns other arguments).
    Ports { session: String, block: String },
    /// `rex hosts --json` (the hosts' labels).
    Hosts,
}

/// A Rex id we pass on: `kind:` + uuid-ish characters only (so it can never
/// be read as a flag or break the JSON we build).
pub fn valid_id(id: &str) -> bool {
    let ok = |prefix: &str| {
        id.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    };
    ok("session:") || ok("block:")
}

/// A Rex window (tab) id: `window:` + uuid-ish characters only.
pub fn valid_window(id: &str) -> bool {
    id.strip_prefix("window:").is_some_and(|rest| !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

// ---------------------------------------------------------------- seen

/// Done / Error reports the user has seen ([`rex::SeenSet`]), kept in one
/// small text file so "seen" survives a relaunch and a reconnect: a card
/// for a seen report is never raised again.
pub mod seen {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use dyn_core::rex::SeenSet;

    static STORE: Mutex<Option<(Option<PathBuf>, SeenSet)>> = Mutex::new(None);

    fn with<R>(f: impl FnOnce(&mut Option<PathBuf>, &mut SeenSet) -> R) -> R {
        let mut g = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let (path, set) = g.get_or_insert_with(|| (None, SeenSet::default()));
        f(path, set)
    }

    /// Keep the set in `path` (read it now; written on each change).
    pub fn init(path: PathBuf) {
        let set = std::fs::read_to_string(&path).map(|t| SeenSet::parse(&t)).unwrap_or_default();
        with(|p, s| {
            *p = Some(path);
            *s = set;
        });
    }

    pub fn contains(key: &str) -> bool {
        with(|_, s| s.contains(key))
    }

    /// The user saw report `key`: remember it (and save, when it is new).
    pub fn mark(key: &str) {
        let save = with(|p, s| s.insert(key).then(|| p.clone().map(|p| (p, s.to_text()))).flatten());
        if let Some((path, text)) = save {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, text);
        }
    }
}

// ---------------------------------------------------------------- rex do

/// The two Rex client actions the island may ask for, each on the user's
/// own click: "Later" (`client.tab.unread`: the pane keeps its unread dot,
/// nothing re-alerts) and "Mute" (`client.tab.mute`). They need Rex's
/// Settings › General › Remote Control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DoAction {
    Later { block: String },
    Mute { window: String },
}

impl DoAction {
    /// `rex do …` arguments, or `None` for an invalid id.
    pub fn args(&self) -> Option<Vec<String>> {
        let (action, arg) = match self {
            DoAction::Later { block } if block.starts_with("block:") && valid_id(block) => ("client.tab.unread", vec![format!("block_id={block}"), "unread=true".into()]),
            DoAction::Mute { window } if valid_window(window) => ("client.tab.mute", vec![format!("window_id={window}"), "muted=true".into()]),
            _ => return None,
        };
        let mut a: Vec<String> = ["--autostart=false", CALL_TIMEOUT, "do", action].map(String::from).to_vec();
        a.extend(arg);
        Some(a)
    }
}

/// Whether Rex accepts `rex do` client actions (Remote Control on):
/// `None` until the first Rex card probed it ([`Hub::probe_remote_control`]).
pub fn remote_control() -> Option<bool> {
    match REMOTE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

static REMOTE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// The last refusal and how many in a row (the re-probe back-off).
static REFUSED: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
/// After a refusal, the next Rex card probes again once this long has
/// passed (the user may have turned Remote Control on from the Studio
/// hint), doubling per refusal up to [`REPROBE_MAX`]. Never polled: only a
/// card arriving asks.
pub const REPROBE_AFTER: Duration = Duration::from_secs(30);
pub const REPROBE_MAX: Duration = Duration::from_secs(600);

/// A card arrived at `now`: ask Rex again? Unknown: yes; accepted: no;
/// refused (`refused`: when, refusals in a row): once the back-off ran out.
pub fn reprobe_due(state: Option<bool>, refused: Option<(Instant, u32)>, now: Instant) -> bool {
    match (state, refused) {
        (None, _) => true,
        (Some(true), _) => false,
        (Some(false), None) => true,
        (Some(false), Some((at, n))) => {
            let wait = REPROBE_AFTER.saturating_mul(1u32 << n.saturating_sub(1).min(5)).min(REPROBE_MAX);
            now.saturating_duration_since(at) >= wait
        }
    }
}
static PROBING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Debug demos only (`demo-command:rex`): pretend the probe answered.
#[doc(hidden)]
pub fn demo_remote_control(ok: bool) {
    set_remote(ok);
}

fn set_remote(ok: bool) {
    REMOTE.store(if ok { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
}

impl Call {
    /// The CLI arguments (after the binary), or `None` for an invalid id.
    pub fn args(&self) -> Option<Vec<String>> {
        let api = |method: &str, json: String| vec!["api".into(), "call".into(), method.into(), json];
        let block_call = |method: &str, session: &str, block: &str| {
            (valid_id(session) && valid_id(block))
                .then(|| api(method, format!(r#"{{"session_id":"{session}","block_id":"{block}","args":{{}}}}"#)))
        };
        let session_call = |method: &str, session: &str| valid_id(session).then(|| api(method, format!(r#"{{"session_id":"{session}"}}"#)));
        let mut a = match self {
            Call::ListSessions => Some(vec!["ls".into(), "--json".into()]),
            Call::ListBlocks { session } => session_call("session.list_blocks", session),
            Call::View { session } => session_call("session.view", session),
            Call::Clients => Some(api("client.list", "{}".into())),
            Call::Process { session, block } => block_call("com.superlogical.terminal.process", session, block),
            Call::ProgramStatus { session, block } => block_call("com.superlogical.terminal.program_status", session, block),
            Call::Ports { session, block } => block_call("com.superlogical.terminal.ports", session, block),
            Call::Hosts => Some(vec!["hosts".into(), "--json".into()]),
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
    // An agent card knows only its pane (`$REX_BLOCK`): a full block id is
    // a target of its own.
    if session.is_empty() {
        return (valid_id(block) && block.starts_with("block:")).then(|| ["--autostart=false", CALL_TIMEOUT, "focus", block].map(String::from).to_vec());
    }
    (valid_id(session) && valid_id(block)).then(|| ["--autostart=false", CALL_TIMEOUT, "focus", "-s", session, block].map(String::from).to_vec())
}

/// The CLI inside the Rex Server bundle (trusted by location).
fn bundled() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(home.join("Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex"))
}

/// Other places a `rex` may live: each must prove it is Rex's ([`is_rex_cli`]).
fn other_candidates() -> Vec<PathBuf> {
    let mut c = Vec::new();
    if cfg!(windows) {
        if let Some(l) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            c.push(l.join("Programs").join("Rex").join("rex.exe"));
        }
    } else {
        c.push(PathBuf::from("/opt/homebrew/bin/rex"));
        c.push(PathBuf::from("/usr/local/bin/rex"));
        if let Some(h) = std::env::var_os("HOME").map(PathBuf::from) {
            c.push(h.join(".local/bin/rex"));
        }
    }
    let exe = if cfg!(windows) { "rex.exe" } else { "rex" };
    if let Some(path) = std::env::var_os("PATH") {
        c.extend(std::env::split_paths(&path).map(|d| d.join(exe)));
    }
    c
}

/// `rex version`'s answer when it names Rex (`rex 1.0.2 …`; another tool
/// may share the name): its first line.
fn rex_cli_version(p: &Path) -> Option<String> {
    let o = command(p, &["version".to_string()]).output().ok()?;
    let out = String::from_utf8_lossy(&o.stdout);
    (o.status.success() && out.starts_with("rex ")).then(|| out.lines().next().unwrap_or("").trim().to_string())
}

/// A file's modification time: `None` when it is not a file, `Some(None)`
/// when the system does not say.
type Stamp = Option<std::time::SystemTime>;

/// Candidates that answered `rex version` as something else are remembered
/// (at most this many), so they are not asked again until they change.
const REJECTED_MAX: usize = 16;

/// What [`find_rex`] remembers between calls (pure: the file system and
/// `rex version` come in as functions, so the rules are tested).
#[derive(Debug, Default)]
struct RexCache {
    /// The CLI found last: its path, modification time and `rex version`
    /// line (`None` for the bundled CLI, trusted by location).
    found: Option<(PathBuf, Stamp, Option<String>)>,
    /// Candidates that are not Rex's CLI, by path and modification time.
    rejected: Vec<(PathBuf, Stamp)>,
}

impl RexCache {
    /// The CLI: the cached one while its file is unchanged; else the
    /// bundled CLI, or the first candidate that proves it is Rex's. A
    /// candidate rejected before is skipped until its file changes, so
    /// `rex version` runs once per file version, not on every reconnect.
    fn resolve(
        &mut self,
        bundled: Option<PathBuf>,
        candidates: impl IntoIterator<Item = PathBuf>,
        stamp: impl Fn(&Path) -> Option<Stamp>,
        version: impl Fn(&Path) -> Option<String>,
    ) -> Option<PathBuf> {
        if let Some((p, t, _)) = &self.found {
            if stamp(p) == Some(*t) {
                return Some(p.clone());
            }
        }
        self.found = None;
        if let Some(b) = bundled {
            if let Some(t) = stamp(&b) {
                self.found = Some((b.clone(), t, None));
                return Some(b);
            }
        }
        for c in candidates {
            let Some(t) = stamp(&c) else { continue };
            if self.rejected.iter().any(|(p, s)| *p == c && *s == t) {
                continue;
            }
            match version(&c) {
                Some(v) => {
                    self.found = Some((c.clone(), t, Some(v)));
                    return Some(c);
                }
                None => {
                    self.rejected.retain(|(p, _)| *p != c);
                    if self.rejected.len() >= REJECTED_MAX {
                        self.rejected.remove(0);
                    }
                    self.rejected.push((c, t));
                }
            }
        }
        None
    }
}

static REX_CACHE: Mutex<RexCache> = Mutex::new(RexCache { found: None, rejected: Vec::new() });

fn file_stamp(p: &Path) -> Option<Stamp> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.modified().ok())
}

/// The `rex` CLI, if Rex is installed. Cached (see `RexCache::resolve`):
/// while the file found last is unchanged it is returned without running
/// `rex version`; a `rex` that is not Rex's is not asked again until it
/// changes; [`forget_rex`] drops the answer after a failure.
pub fn find_rex() -> Option<PathBuf> {
    let Ok(mut c) = REX_CACHE.lock() else { return None };
    c.resolve(bundled(), other_candidates(), file_stamp, rex_cli_version)
}

/// The found CLI's `rex version` line (`None`: not found, or the bundled
/// CLI, which is trusted without asking).
pub fn rex_version() -> Option<String> {
    REX_CACHE.lock().ok()?.found.as_ref().and_then(|(_, _, v)| v.clone())
}

/// The cached CLI failed to start: look again on the next [`find_rex`].
pub fn forget_rex() {
    if let Ok(mut c) = REX_CACHE.lock() {
        c.found = None;
    }
}

/// The pipe a local Rex server listens on, among the names in `\\.\pipe\`
/// (`rex-<user SID>`, e.g. `rex-S-1-5-21-…-1001`).
pub fn is_server_pipe(name: &str) -> bool {
    name.len() > 6 && name.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("rex-S-")) && name[6..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

/// Whether this machine's Rex server is up, without running anything:
/// `Some` on Windows (its named pipe exists), `None` where that cannot be
/// told this way (the caller just tries the CLI).
pub fn local_server_up() -> Option<bool> {
    if !cfg!(windows) {
        return None;
    }
    // Listing the pipe namespace opens no pipe (a client open would be a
    // connection the server sees).
    let dir = std::fs::read_dir(r"\\.\pipe\").ok()?;
    Some(dir.flatten().any(|e| e.file_name().to_str().is_some_and(is_server_pipe)))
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

/// `args` for the server `server` (a remote host's label: `-S <label>`
/// first), or unchanged for this machine's server. `None` for an invalid label.
pub fn server_args(server: Option<&str>, args: Vec<String>) -> Option<Vec<String>> {
    match server {
        None => Some(args),
        Some(label) if rex_hosts::valid_label(label) => Some(["-S".to_string(), label.to_string()].into_iter().chain(args).collect()),
        Some(_) => None,
    }
}

/// The CLI and the server it talks to.
#[derive(Clone, Debug)]
struct Cli {
    bin: PathBuf,
    /// A remote host's label (`-S`); `None`: this machine's server.
    server: Option<String>,
}

impl Cli {
    fn command(&self, args: Vec<String>) -> Option<Command> {
        server_args(self.server.as_deref(), args).map(|a| command(&self.bin, &a))
    }

    /// Run one read-only [`Call`]; its JSON on success.
    fn call(&self, c: &Call) -> Option<String> {
        let out = self.command(c.args()?)?.output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// The owner's Rex hosts' labels (`rex hosts --json`), valid labels only;
/// `None` when Rex is not installed or did not answer. Blocks for up to the
/// call's timeout: run it off the main thread.
pub fn list_hosts() -> Option<Vec<String>> {
    let cli = Cli { bin: find_rex()?, server: None };
    rex_hosts::parse_hosts(&cli.call(&Call::Hosts)?)
}

/// Run `rex focus` with `cli` (detached; the result is not awaited).
fn focus_with(cli: &Cli, session: &str, block: &str) -> bool {
    let Some(args) = focus_args(session, block) else { return false };
    let Some(mut cmd) = cli.command(args) else { return false };
    match cmd.stdout(Stdio::null()).spawn() {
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

/// Read one line of at most `max` bytes into `buf` (newline dropped).
/// `Ok(None)` at the end; `Ok(Some(false))` for a longer line, which is
/// skipped without being kept.
pub fn read_line_bounded(r: &mut impl BufRead, buf: &mut Vec<u8>, max: usize) -> io::Result<Option<bool>> {
    buf.clear();
    let n = r.by_ref().take(max as u64 + 1).read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        return Ok(Some(true));
    }
    if buf.len() <= max {
        return Ok(Some(true)); // The last line, without a newline.
    }
    // Too long: drop the rest of it.
    buf.clear();
    loop {
        let chunk = r.fill_buf()?;
        if chunk.is_empty() {
            return Ok(Some(false));
        }
        match chunk.iter().position(|b| *b == b'\n') {
            Some(i) => {
                r.consume(i + 1);
                return Ok(Some(false));
            }
            None => {
                let l = chunk.len();
                r.consume(l);
            }
        }
    }
}

// ---------------------------------------------------------------- watcher

#[derive(Default)]
struct Ctl {
    stop: bool,
    rex_running: bool,
    /// Try to connect now, ending a back-off pause ([`Watcher::reconnect_now`]).
    nudge: bool,
}

struct Shared {
    ctl: Mutex<Ctl>,
    cv: Condvar,
    child: Mutex<Option<Child>>,
    /// The CLI the watcher found (so a click never searches, or runs
    /// `rex version`, on the caller's thread).
    bin: Mutex<Option<PathBuf>>,
    /// A remote host's label; `None`: this machine's server.
    server: Option<String>,
}

impl Shared {
    fn kill_child(&self) {
        if let Some(mut c) = self.child.lock().ok().and_then(|mut g| g.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn stopped(&self) -> bool {
        self.ctl.lock().map(|c| c.stop).unwrap_or(true)
    }

    /// Sleep until Rex runs (true) or the watcher stops (false).
    fn wait_for_rex(&self) -> bool {
        let Ok(g) = self.ctl.lock() else { return false };
        let g = self.cv.wait_while(g, |c| !c.stop && !c.rex_running);
        g.is_ok_and(|c| !c.stop)
    }

    /// Sleep `d` unless the watcher stops or Rex quits first. Returns false once stopped.
    fn pause(&self, d: Duration) -> bool {
        let Ok(g) = self.ctl.lock() else { return false };
        let r = self.cv.wait_timeout_while(g, d, |c| !c.stop && c.rex_running && !c.nudge);
        r.is_ok_and(|(c, _)| !c.stop)
    }

    /// A nudge ended the last pause (and is used up): reconnect without the back-off.
    fn take_nudge(&self) -> bool {
        self.ctl.lock().map(|mut c| std::mem::take(&mut c.nudge)).unwrap_or(false)
    }
}

/// A running watcher; stops on [`Watcher::stop`] or drop.
pub struct Watcher {
    shared: Arc<Shared>,
}

impl Watcher {
    /// The Rex app started or quit (the app's launch / quit notifications).
    /// Quitting ends the connection at once.
    pub fn set_rex_running(&self, on: bool) {
        if let Ok(mut c) = self.shared.ctl.lock() {
            c.rex_running = on;
        }
        self.shared.cv.notify_all();
        if !on {
            self.shared.kill_child();
        }
    }

    /// Rex was seen (Windows: its window came to the front) while the
    /// watcher waits out a reconnect back-off: try to connect now. Nothing
    /// happens while connected or while Rex counts as not running.
    pub fn reconnect_now(&self) {
        if let Ok(mut c) = self.shared.ctl.lock() {
            c.nudge = true;
        }
        self.shared.cv.notify_all();
    }

    /// The user clicked a Rex card: focus that block with the CLI the
    /// watcher found. Returns whether the command started (false before
    /// the watcher has connected once).
    pub fn focus(&self, session: &str, block: &str) -> bool {
        let bin = self.shared.bin.lock().ok().and_then(|b| b.clone());
        bin.is_some_and(|bin| focus_with(&Cli { bin, server: self.shared.server.clone() }, session, block))
    }

    /// Run a client action (the user's click) off the caller's thread;
    /// `done(accepted)` runs there when Rex answered. False at once before
    /// the watcher has connected once, or for an invalid id.
    pub fn perform(&self, a: &DoAction, done: impl FnOnce(bool) + Send + 'static) -> bool {
        let bin = self.shared.bin.lock().ok().and_then(|b| b.clone());
        let Some(cmd) = bin.and_then(|bin| Cli { bin, server: self.shared.server.clone() }.command(a.args()?)) else { return false };
        let mut cmd = cmd;
        thread::Builder::new()
            .name("rex-do".into())
            .spawn(move || {
                let ok = cmd.stdout(Stdio::null()).status().is_ok_and(|s| s.success());
                done(ok);
            })
            .is_ok()
    }

    /// Stop: the `rex events` child is killed before this returns.
    pub fn stop(&self) {
        if let Ok(mut c) = self.shared.ctl.lock() {
            c.stop = true;
        }
        self.shared.cv.notify_all();
        self.shared.kill_child();
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start watching with the installed `rex` ([`find_rex`]). Rex counts as
/// not running until [`Watcher::set_rex_running`]. Events arrive as [`Event::Dev`].
pub fn start(sink: EventSink) -> Watcher {
    start_with(sink, Arc::new(find_rex))
}

/// How the watcher finds the CLI ([`find_rex`]; tests run a fake `rex`).
pub type Finder = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

/// [`start`] with another way to find the CLI.
pub fn start_with(sink: EventSink, find: Finder) -> Watcher {
    spawn_watcher(sink, find, None)
}

/// Watch the remote Rex server `label` (`rex -S <label> …`): connects at
/// once (no local Rex app needed), reconnects with the same back-off, and
/// its `rex events` child is killed on [`Watcher::stop`] / drop. Its cards
/// carry the label ([`tag_remote`]). `None` for an invalid label.
pub fn start_remote(sink: EventSink, label: &str) -> Option<Watcher> {
    start_remote_with(sink, label, Arc::new(find_rex))
}

/// [`start_remote`] with another way to find the CLI.
pub fn start_remote_with(sink: EventSink, label: &str, find: Finder) -> Option<Watcher> {
    if !rex_hosts::valid_label(label) {
        return None;
    }
    let host = label.to_string();
    let tagged: EventSink = Arc::new(move |ev| {
        sink(match ev {
            Event::Dev(d) => Event::Dev(tag_remote(&host, d)),
            other => other,
        })
    });
    let w = spawn_watcher(tagged, find, Some(label.to_string()));
    w.set_rex_running(true);
    Some(w)
}

/// A remote host's event: its names get the host's label (`api · studio-win`);
/// its ports get the host (shown, never opened).
pub fn tag_remote(host: &str, ev: DevEvent) -> DevEvent {
    match ev {
        DevEvent::RexRunning(list) => {
            DevEvent::RexRunning(list.into_iter().map(|b| RunningBlock { label: rex_hosts::with_host(&b.label, host), ..b }).collect())
        }
        DevEvent::RexStatus(ch) => DevEvent::RexStatus(StatusChange { label: rex_hosts::with_host(&ch.label, host), ..ch }),
        DevEvent::RexNotice(n) => DevEvent::RexNotice(rex::RexNotice { label: rex_hosts::with_host(&n.label, host), ..n }),
        DevEvent::CommandDone(mut ev) => {
            if let CommandSource::Rex { label, .. } = &mut ev.source {
                *label = rex_hosts::with_host(label, host);
            }
            DevEvent::CommandDone(ev)
        }
        DevEvent::PortOpened(mut card) => {
            card.host = Some(host.to_string());
            DevEvent::PortOpened(card)
        }
        other => other,
    }
}

fn spawn_watcher(sink: EventSink, find: Finder, server: Option<String>) -> Watcher {
    let shared =
        Arc::new(Shared { ctl: Mutex::new(Ctl::default()), cv: Condvar::new(), child: Mutex::new(None), bin: Mutex::new(None), server });
    let sh = shared.clone();
    let spawned = thread::Builder::new().name("rex-watch".into()).spawn(move || supervise(&sh, &sink, &find));
    if spawned.is_err() {
        if let Ok(mut c) = shared.ctl.lock() {
            c.stop = true;
        }
    }
    Watcher { shared }
}

fn supervise(sh: &Shared, sink: &EventSink, find: &Finder) {
    let mut backoff = RECONNECT;
    let mut probe = SERVER_PROBE;
    while sh.wait_for_rex() {
        // No server here (Windows can tell without a process): look again later.
        if sh.server.is_none() && local_server_up() == Some(false) {
            if !sh.pause(probe) {
                break;
            }
            probe = if sh.take_nudge() { SERVER_PROBE } else { (probe * 2).min(SERVER_PROBE_MAX) };
            continue;
        }
        probe = SERVER_PROBE;
        let Some(bin) = find() else {
            if !sh.pause(RECONNECT_MAX) {
                break;
            }
            continue;
        };
        if let Ok(mut b) = sh.bin.lock() {
            *b = Some(bin.clone());
        }
        let began = Instant::now();
        // A nudge from before this attempt is stale.
        sh.take_nudge();
        connect(sh, sink, &Cli { bin, server: sh.server.clone() });
        sh.kill_child();
        sink(Event::Dev(DevEvent::RexGone));
        backoff = if began.elapsed() >= HEALTHY { RECONNECT } else { (backoff * 2).min(RECONNECT_MAX) };
        if !sh.pause(backoff) {
            break;
        }
        if sh.take_nudge() {
            backoff = RECONNECT;
        }
    }
}

/// What one connection tracks.
#[derive(Default)]
struct Boards {
    rex: RexBoard,
    ports: PortBoard,
}

/// Re-read a session's blocks (seeding new ones) and its view.
fn refresh_session(cli: &Cli, b: &mut Boards, session: &str) {
    if let Some(json) = cli.call(&Call::ListBlocks { session: session.into() }) {
        for block in b.rex.set_blocks(session, rex::parse_blocks(&json)) {
            seed_block(cli, b, session, &block);
        }
    }
    if let Some(json) = cli.call(&Call::View { session: session.into() }) {
        if let Some((id, focused)) = rex::parse_view(&json) {
            if id == session {
                b.rex.set_view(session, focused);
                b.rex.set_windows(session, &rex::parse_view_windows(&json));
            }
        }
    }
}

fn seed_block(cli: &Cli, b: &mut Boards, session: &str, block: &str) {
    let fg = cli.call(&Call::Process { session: session.into(), block: block.into() }).and_then(|j| rex::parse_process(&j));
    let records = cli
        .call(&Call::ProgramStatus { session: session.into(), block: block.into() })
        .map(|j| rex::parse_program_status(&j))
        .unwrap_or_default();
    b.rex.seed(session, block, fg, records);
    // Ports already open when the block is first seen are not news.
    if !b.ports.knows(block) {
        if let Some(reply) = cli.call(&Call::Ports { session: session.into(), block: block.into() }).and_then(|j| rex_ports::parse_ports(&j)) {
            b.ports.seed(session, block, &reply);
        }
    }
}

fn refresh_sessions(cli: &Cli, b: &mut Boards) {
    let Some(json) = cli.call(&Call::ListSessions) else { return };
    let sessions = rex::parse_sessions(&json);
    let ids: Vec<String> = sessions.iter().map(|(id, _)| id.clone()).collect();
    b.rex.set_sessions(sessions);
    for id in ids {
        refresh_session(cli, b, &id);
    }
}

fn refresh_clients(cli: &Cli, b: &mut Boards) {
    if let Some(json) = cli.call(&Call::Clients) {
        b.rex.set_attached(rex::parse_clients(&json));
    }
}

fn port_event(o: PortOut) -> Event {
    Event::Dev(match o {
        PortOut::Opened(card) => DevEvent::PortOpened(card),
        PortOut::Closed { block_id, port } => DevEvent::PortClosed { block_id, port },
    })
}

/// What a re-read is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Dirty {
    Sessions,
    Session(String),
    Clients,
}

/// One connection: snapshot, then the stream until it ends (Rex quit, the
/// server went away, or the watcher stopped: the child is killed).
fn connect(sh: &Shared, sink: &EventSink, cli: &Cli) {
    // Stream first, so nothing between the snapshot and the stream is lost.
    let Some(mut cmd) = cli.command(events_args()) else { return };
    let Ok(mut child) = cmd.stdout(Stdio::piped()).spawn() else {
        // The CLI moved or went: search again next time.
        forget_rex();
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    if let Ok(mut g) = sh.child.lock() {
        *g = Some(child);
    }
    if sh.stopped() {
        return;
    }
    let (tx, rx) = mpsc::sync_channel::<String>(QUEUE);
    let reader = thread::Builder::new().name("rex-events".into()).spawn(move || {
        let mut r = BufReader::new(stdout);
        let mut buf = Vec::new();
        while let Ok(Some(ok)) = read_line_bounded(&mut r, &mut buf, MAX_LINE) {
            if ok && tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                break;
            }
        }
    });
    if reader.is_err() {
        return;
    }

    let t0 = Instant::now();
    let emit = |out: RexOut| {
        sink(Event::Dev(match out {
            // A Done / Error the user already saw (this run or an earlier one) stays seen.
            RexOut::Status(ch) if matches!(ch.state, RexState::Done | RexState::Error) && seen::contains(&ch.seen_key) => return,
            RexOut::Status(ch) => DevEvent::RexStatus(ch),
            RexOut::Done(ev) => DevEvent::CommandDone(ev),
            RexOut::Notice(n) => DevEvent::RexNotice(n),
        }))
    };
    let mut boards = Boards::default();
    refresh_sessions(cli, &mut boards);
    refresh_clients(cli, &mut boards);
    boards.rex.drain();
    let mut running = boards.rex.running();
    let mut on_screen = boards.rex.on_screen();
    sink(Event::Dev(DevEvent::RexOnScreen(on_screen.clone())));
    sink(Event::Dev(DevEvent::RexRunning(running.clone())));

    let mut dirty: Vec<Dirty> = Vec::new();
    let mut dirty_since: Option<Instant> = None;
    let mut last_line = Instant::now();
    let mut nudges = PortNudges::new();
    let now = || t0.elapsed().as_secs_f64();
    loop {
        // Block on the stream; wake early only to settle a burst of view
        // changes, or for a ports check after a program started.
        let settle = (!dirty.is_empty()).then_some(VIEW_SETTLE);
        let nudge = nudges.next_due().map(|t| Duration::from_secs_f64((t - now()).max(0.0)));
        let got = match [settle, nudge].into_iter().flatten().min() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(wait) => rx.recv_timeout(wait),
        };
        let msg = match got {
            Ok(line) => {
                last_line = Instant::now();
                match rex_ports::parse_ports_event(&line) {
                    // A block's listening ports changed (the whole list).
                    Some((session, block, reply)) => {
                        let label = boards.rex.block_label(&block);
                        boards.ports.update(&session, &block, &reply, &label).into_iter().for_each(|o| sink(port_event(o)));
                        None
                    }
                    None => rex::parse_event_line(&line),
                }
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if let Some(msg) = msg {
            let d = match &msg {
                RexMsg::ViewChanged { session_id } | RexMsg::BlockCreated { session_id, .. } => Some(Dirty::Session(session_id.clone())),
                RexMsg::SessionsChanged => Some(Dirty::Sessions),
                RexMsg::ClientsChanged => Some(Dirty::Clients),
                _ => None,
            };
            let closed = match &msg {
                RexMsg::BlockClosed { block_id, .. } => {
                    nudges.forget(block_id);
                    boards.ports.forget(block_id)
                }
                RexMsg::SessionGone { session_id } => boards.ports.forget_session(session_id),
                // A program started (or the block is back at its prompt).
                RexMsg::Process { session_id, block_id, foreground: Some(fg) } if !fg.is_empty() => {
                    if rex::is_shell(fg) {
                        nudges.forget(block_id);
                    } else {
                        nudges.started(session_id, block_id, now());
                    }
                    Vec::new()
                }
                _ => Vec::new(),
            };
            // This machine's Quick Terminal (a remote server's clients are elsewhere).
            if msg == RexMsg::QuickTerminal && cli.server.is_none() {
                sink(Event::Dev(DevEvent::RexQuickTerminal));
            }
            boards.rex.apply(msg, t0.elapsed().as_secs_f64()).into_iter().for_each(emit);
            closed.into_iter().for_each(|o| sink(port_event(o)));
            if let Some(d) = d {
                if !dirty.contains(&d) {
                    dirty.push(d);
                }
                dirty_since.get_or_insert_with(Instant::now);
            }
        }
        let settled = last_line.elapsed() >= VIEW_SETTLE || dirty_since.is_some_and(|t| t.elapsed() >= VIEW_MAX_WAIT);
        if !dirty.is_empty() && settled {
            dirty_since = None;
            for d in std::mem::take(&mut dirty) {
                match d {
                    Dirty::Sessions => {
                        refresh_sessions(cli, &mut boards);
                        refresh_clients(cli, &mut boards);
                    }
                    Dirty::Session(s) => refresh_session(cli, &mut boards, &s),
                    Dirty::Clients => refresh_clients(cli, &mut boards),
                }
            }
            boards.rex.drain().into_iter().for_each(emit);
            let Boards { rex: board, ports } = &mut boards;
            ports.retain(|b| board.has_block(b)).into_iter().for_each(|o| sink(port_event(o)));
        }
        for (session, block) in nudges.due(now()) {
            if let Some(reply) = cli.call(&Call::Ports { session: session.clone(), block: block.clone() }).and_then(|j| rex_ports::parse_ports(&j)) {
                let label = boards.rex.block_label(&block);
                boards.ports.update(&session, &block, &reply, &label).into_iter().for_each(|o| sink(port_event(o)));
            }
        }
        let now_on = boards.rex.on_screen();
        if now_on != on_screen {
            on_screen = now_on;
            sink(Event::Dev(DevEvent::RexOnScreen(on_screen.clone())));
        }
        let now_running = boards.rex.running();
        if now_running != running {
            running = now_running;
            sink(Event::Dev(DevEvent::RexRunning(running.clone())));
        }
    }
}

// ---------------------------------------------------------------- hub

/// What the hub remembers per server ("" = this machine), to merge the
/// running lists and to clean up after a remote host goes away.
#[derive(Default)]
struct HubState {
    running: std::collections::BTreeMap<String, Vec<RunningBlock>>,
    /// Session id → its server (routes a click's `rex focus`).
    sessions: std::collections::HashMap<String, String>,
    /// Blocks waiting for the user, per server: (session, block).
    blocked: std::collections::BTreeMap<String, std::collections::BTreeSet<(String, String)>>,
    /// Open dev ports with a card, per server: (block, port).
    ports: std::collections::BTreeMap<String, std::collections::BTreeSet<(String, u16)>>,
}

impl HubState {
    fn all_running(&self) -> Vec<RunningBlock> {
        self.running.values().flatten().cloned().collect()
    }

    /// One server's event → what the app gets.
    fn route(&mut self, server: &str, ev: DevEvent) -> Vec<DevEvent> {
        let mut out = Vec::new();
        match ev {
            DevEvent::RexRunning(list) => {
                for b in &list {
                    self.sessions.insert(b.session_id.clone(), server.to_string());
                }
                self.running.insert(server.to_string(), list);
                out.push(DevEvent::RexRunning(self.all_running()));
            }
            // What a local Rex window shows; a remote server's clients are elsewhere.
            DevEvent::RexOnScreen(v) => {
                if server.is_empty() {
                    out.push(DevEvent::RexOnScreen(v));
                }
            }
            DevEvent::RexStatus(ch) => {
                self.sessions.insert(ch.session_id.clone(), server.to_string());
                let set = self.blocked.entry(server.to_string()).or_default();
                let id = (ch.session_id.clone(), ch.block_id.clone());
                if ch.state == RexState::Blocked {
                    set.insert(id);
                } else {
                    set.remove(&id);
                }
                out.push(DevEvent::RexStatus(ch));
            }
            DevEvent::RexNotice(n) => {
                self.sessions.insert(n.session_id.clone(), server.to_string());
                out.push(DevEvent::RexNotice(n));
            }
            DevEvent::RexQuickTerminal => {
                if server.is_empty() {
                    out.push(DevEvent::RexQuickTerminal);
                }
            }
            DevEvent::CommandDone(ev) => {
                if let CommandSource::Rex { session_id, .. } = &ev.source {
                    self.sessions.insert(session_id.clone(), server.to_string());
                }
                out.push(DevEvent::CommandDone(ev));
            }
            DevEvent::PortOpened(card) => {
                self.sessions.insert(card.session_id.clone(), server.to_string());
                self.ports.entry(server.to_string()).or_default().insert((card.block_id.clone(), card.port));
                out.push(DevEvent::PortOpened(card));
            }
            DevEvent::PortClosed { block_id, port } => {
                if let Some(set) = self.ports.get_mut(server) {
                    set.remove(&(block_id.clone(), port));
                }
                out.push(DevEvent::PortClosed { block_id, port });
            }
            DevEvent::RexGone if server.is_empty() => {
                // This machine's Rex went: the app drops every Rex activity
                // (as before); the remote hosts' running blocks come back.
                self.running.remove(server);
                self.blocked.clear();
                self.ports.clear();
                out.push(DevEvent::RexGone);
                let rest = self.all_running();
                if !rest.is_empty() {
                    out.push(DevEvent::RexRunning(rest));
                }
            }
            DevEvent::RexGone => {
                // A remote host stopped answering: its running blocks stay,
                // dimmed as "Waiting" (Rex's look for an unreachable host),
                // until it answers again (its next list replaces them) or is
                // turned off ([`Hub::set_remotes`]); its cards go.
                if let Some(list) = self.running.get_mut(server) {
                    list.iter_mut().for_each(|b| b.stale = true);
                }
                out.push(DevEvent::RexRunning(self.all_running()));
                for (session_id, block_id) in self.blocked.remove(server).unwrap_or_default() {
                    out.push(DevEvent::RexStatus(StatusChange { session_id, block_id, state: RexState::Idle, ..Default::default() }));
                }
                for (block_id, port) in self.ports.remove(server).unwrap_or_default() {
                    out.push(DevEvent::PortClosed { block_id, port });
                }
            }
        }
        out
    }
}

/// The local watcher plus one per enabled remote host, merged into one
/// stream of [`Event::Dev`]: running lists are combined, only this
/// machine's on-screen blocks count, and a remote host going away takes
/// only its own activities. Stops everything on drop.
pub struct Hub {
    sink: EventSink,
    state: Arc<Mutex<HubState>>,
    local: Option<Watcher>,
    remotes: std::collections::BTreeMap<String, Watcher>,
    find: Finder,
}

impl Hub {
    /// A hub with the installed `rex` ([`find_rex`]); nothing runs yet.
    pub fn new(sink: EventSink) -> Hub {
        Hub::with_finder(sink, Arc::new(find_rex))
    }

    /// [`Hub::new`] with another way to find the CLI (tests).
    pub fn with_finder(sink: EventSink, find: Finder) -> Hub {
        Hub { sink, state: Arc::new(Mutex::new(HubState::default())), local: None, remotes: Default::default(), find }
    }

    fn sink_for(&self, server: &str) -> EventSink {
        let (state, sink, server) = (self.state.clone(), self.sink.clone(), server.to_string());
        Arc::new(move |ev| match ev {
            Event::Dev(d) => {
                let out = state.lock().map(|mut s| s.route(&server, d)).unwrap_or_default();
                for d in out {
                    sink(Event::Dev(d));
                }
            }
            other => sink(other),
        })
    }

    /// Start this machine's watcher (idle until [`Hub::set_rex_running`]).
    pub fn start_local(&mut self) {
        if self.local.is_none() {
            self.local = Some(start_with(self.sink_for(""), self.find.clone()));
        }
    }

    /// The Rex app started or quit ([`Watcher::set_rex_running`]).
    pub fn set_rex_running(&self, on: bool) {
        if let Some(w) = &self.local {
            w.set_rex_running(on);
        }
    }

    /// This machine's Rex was seen: reconnect now if the local watcher is
    /// waiting out a back-off ([`Watcher::reconnect_now`]).
    pub fn reconnect_now(&self) {
        if let Some(w) = &self.local {
            w.reconnect_now();
        }
    }

    /// Watch exactly these remote hosts ([`rex_hosts::watch_list`]): new
    /// ones start, the others stop (their `rex events` child is killed).
    pub fn set_remotes(&mut self, labels: &[String]) {
        let want = rex_hosts::watch_list(labels);
        self.remotes.retain(|l, _| want.contains(l)); // Drop stops the rest.
        // A host turned off: its (possibly "Waiting") rows go now.
        let dropped = self.state.lock().ok().map(|mut s| {
            let before = s.running.len();
            s.running.retain(|server, _| server.is_empty() || want.contains(server));
            s.sessions.retain(|_, server| server.is_empty() || want.contains(server));
            (s.running.len() != before).then(|| s.all_running())
        });
        if let Some(Some(list)) = dropped {
            (self.sink)(Event::Dev(DevEvent::RexRunning(list)));
        }
        for l in want {
            if !self.remotes.contains_key(&l) {
                if let Some(w) = start_remote_with(self.sink_for(&l), &l, self.find.clone()) {
                    self.remotes.insert(l, w);
                }
            }
        }
    }

    /// The remote hosts watched now.
    pub fn remotes(&self) -> Vec<String> {
        self.remotes.keys().cloned().collect()
    }

    /// Focus a block on the server its session belongs to (the user's click).
    pub fn focus(&self, session: &str, block: &str) -> bool {
        let server = self.state.lock().ok().and_then(|s| s.sessions.get(session).cloned()).unwrap_or_default();
        match self.remotes.get(&server) {
            Some(w) => w.focus(session, block),
            None => self.local.as_ref().is_some_and(|w| w.focus(session, block)),
        }
    }

    fn watcher_for(&self, session: &str) -> Option<&Watcher> {
        let server = self.state.lock().ok().and_then(|s| s.sessions.get(session).cloned()).unwrap_or_default();
        match self.remotes.get(&server) {
            Some(w) => Some(w),
            None => self.local.as_ref(),
        }
    }

    /// A client action on the server `session` belongs to (the user's click
    /// on Later / Mute); `done(accepted)` on a worker thread.
    pub fn perform(&self, session: &str, a: &DoAction, done: impl FnOnce(bool) + Send + 'static) -> bool {
        self.watcher_for(session).is_some_and(|w| w.perform(a, done))
    }

    /// Once per run, when the first Rex card shows: does Rex accept client
    /// actions (Remote Control)? Asks it to mark that card's own pane unread
    /// (which Rex has already done for a Done / Error / Blocked pane), so the
    /// probe changes nothing the user sees. [`remote_control`] holds the
    /// answer; `done` runs (on a worker thread) once it is known.
    pub fn probe_remote_control(&self, session: &str, block: &str, done: impl FnOnce(bool) + Send + 'static) {
        use std::sync::atomic::Ordering;
        let due = REFUSED.lock().map(|r| reprobe_due(remote_control(), *r, Instant::now())).unwrap_or(false);
        if !due || PROBING.swap(true, Ordering::Relaxed) {
            return;
        }
        let started = self.perform(session, &DoAction::Later { block: block.to_string() }, move |ok| {
            if let Ok(mut r) = REFUSED.lock() {
                *r = if ok { None } else { Some((Instant::now(), r.map_or(1, |(_, n)| n.saturating_add(1)))) };
            }
            set_remote(ok);
            PROBING.store(false, Ordering::Relaxed);
            done(ok);
        });
        if !started {
            PROBING.store(false, Ordering::Relaxed);
        }
    }

    /// Stop every watcher now (each `rex events` child is killed).
    pub fn stop(&mut self) {
        if let Some(w) = self.local.take() {
            w.stop();
        }
        for (_, w) in std::mem::take(&mut self.remotes) {
            w.stop();
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop();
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
            Call::View { session: S.into() },
            Call::Clients,
            Call::Process { session: S.into(), block: B.into() },
            Call::ProgramStatus { session: S.into(), block: B.into() },
            Call::Ports { session: S.into(), block: B.into() },
            Call::Hosts,
        ];
        let mut methods = Vec::new();
        for c in &calls {
            let a = c.args().unwrap();
            assert_eq!(a[..2], ["--autostart=false", CALL_TIMEOUT]);
            methods.push(a[2..a.len().min(5)].join(" "));
        }
        assert_eq!(methods, [
            "ls --json",
            "api call session.list_blocks",
            "api call session.view",
            "api call client.list",
            "api call com.superlogical.terminal.process",
            "api call com.superlogical.terminal.program_status",
            "api call com.superlogical.terminal.ports",
            "hosts --json",
        ]);
        assert_eq!(Call::Ports { session: S.into(), block: "--x".into() }.args(), None);
        assert_eq!(calls[4].args().unwrap()[5], format!(r#"{{"session_id":"{S}","block_id":"{B}","args":{{}}}}"#));
        assert_eq!(events_args(), ["--autostart=false", "events", "--json", "--all"]);
    }

    #[test]
    fn ids_are_validated_before_use() {
        assert!(valid_id(S) && valid_id(B));
        for bad in ["", "session:", "--kill", "session:a\"b", "block:a b", "window:1", "session:x;rm"] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert_eq!(Call::ListBlocks { session: "--all".into() }.args(), None);
        assert_eq!(Call::View { session: "x".into() }.args(), None);
        assert_eq!(focus_args(S, "block:\"}"), None);
        assert_eq!(focus_args(S, B).unwrap()[2..], ["focus", "-s", S, B]);
        assert_eq!(focus_args("", B).unwrap()[2..], ["focus", B], "a pane on its own");
        assert_eq!(focus_args("", S), None);
        assert_eq!(focus_args("", "--x"), None);
    }

    #[test]
    fn client_actions_are_checked_and_never_autostart() {
        let later = DoAction::Later { block: B.into() }.args().unwrap();
        assert_eq!(later, ["--autostart=false", CALL_TIMEOUT, "do", "client.tab.unread", &format!("block_id={B}"), "unread=true"]);
        let w = "window:01a258a1-2192-7d0b-a07c-0000000000aa";
        let mute = DoAction::Mute { window: w.into() }.args().unwrap();
        assert_eq!(mute[2..], ["do", "client.tab.mute", &format!("window_id={w}"), "muted=true"]);
        for bad in ["", "--x", "block:a b", "session:x", "window:1;x"] {
            assert_eq!(DoAction::Later { block: bad.into() }.args(), None, "{bad}");
            assert_eq!(DoAction::Mute { window: bad.into() }.args(), None, "{bad}");
        }
        assert_eq!(DoAction::Mute { window: B.into() }.args(), None, "a block is not a window");
    }

    #[test]
    fn a_refusal_is_asked_again_on_a_later_card_with_a_back_off() {
        let t0 = Instant::now();
        assert!(reprobe_due(None, None, t0), "never asked");
        assert!(!reprobe_due(Some(true), None, t0), "accepted: no more probes");
        let one = Some((t0, 1));
        assert!(!reprobe_due(Some(false), one, t0 + Duration::from_secs(5)));
        assert!(reprobe_due(Some(false), one, t0 + REPROBE_AFTER), "the next card after the back-off asks again");
        let three = Some((t0, 3));
        assert!(!reprobe_due(Some(false), three, t0 + REPROBE_AFTER * 3));
        assert!(reprobe_due(Some(false), three, t0 + REPROBE_AFTER * 4), "doubles per refusal");
        assert!(reprobe_due(Some(false), Some((t0, 40)), t0 + REPROBE_MAX), "capped");
    }

    #[test]
    fn seen_reports_persist_in_their_file() {
        let path = std::env::temp_dir().join(format!("dyn-rex-seen-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        seen::init(path.clone());
        assert!(!seen::contains("block:1|x|t"));
        seen::mark("block:1|x|t");
        assert!(seen::contains("block:1|x|t"));
        seen::init(path.clone());
        assert!(seen::contains("block:1|x|t"), "read back after a relaunch");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_nudge_ends_the_back_off_pause_once() {
        let sh = Arc::new(Shared {
            ctl: Mutex::new(Ctl { rex_running: true, ..Ctl::default() }),
            cv: Condvar::new(),
            child: Mutex::new(None),
            bin: Mutex::new(None),
            server: None,
        });
        let w = Watcher { shared: sh.clone() };
        let t = Instant::now();
        let sh2 = sh.clone();
        let pausing = thread::spawn(move || sh2.pause(Duration::from_secs(30)));
        thread::sleep(Duration::from_millis(50));
        w.reconnect_now();
        assert!(pausing.join().unwrap(), "not stopped");
        assert!(t.elapsed() < Duration::from_secs(10), "the nudge ended the pause");
        assert!(sh.take_nudge());
        assert!(!sh.take_nudge(), "used up");
        // Rex not running: a nudge does not start a connection.
        w.set_rex_running(false);
        w.reconnect_now();
        assert!(!sh.ctl.lock().unwrap().rex_running);
    }

    #[test]
    fn long_lines_are_skipped_without_being_kept() {
        let data = format!("short\n{}\nafter\nlast", "x".repeat(50));
        let mut r = BufReader::with_capacity(8, data.as_bytes());
        let mut buf = Vec::new();
        let mut got = Vec::new();
        while let Some(ok) = read_line_bounded(&mut r, &mut buf, 10).unwrap() {
            got.push(ok.then(|| String::from_utf8_lossy(&buf).into_owned()));
            assert!(buf.len() <= 11);
        }
        assert_eq!(got, [Some("short".into()), None, Some("after".into()), Some("last".into())]);
    }

    /// A fake `rex` (a shell script) that serves a snapshot and a short event
    /// stream: the watcher waits for Rex, connects, reports, and kills its child on stop.
    #[test]
    fn server_pipe_names() {
        assert!(is_server_pipe("rex-S-1-5-21-3290641562-1889610063-1180222940-1001"));
        assert!(is_server_pipe("REX-S-1-5-18"));
        assert!(!is_server_pipe("rex-"));
        assert!(!is_server_pipe("rex-S-"));
        assert!(!is_server_pipe("rex-S-1-5-21-x"));
        assert!(!is_server_pipe("rexx-S-1-5"));
        assert!(!is_server_pipe("mojo.1234.rex-S-1"));
    }

    /// Windows: the pipe listing works (no Rex server is assumed either way).
    #[cfg(windows)]
    #[test]
    fn local_server_check_runs_without_a_process() {
        let t = Instant::now();
        assert!(local_server_up().is_some());
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }

    /// `rex version` runs once per file version: the found CLI while it is
    /// unchanged, and a `rex` that is not Rex's, are not asked again.
    #[test]
    fn the_cli_cache_asks_rex_version_once_per_file() {
        use std::cell::{Cell, RefCell};
        use std::time::SystemTime;
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + Duration::from_secs(60);
        let files: RefCell<Vec<(PathBuf, SystemTime)>> = RefCell::new(vec![(PathBuf::from("/a/rex"), t0), (PathBuf::from("/b/rex"), t0)]);
        let asked = Cell::new(0);
        let stamp = |p: &Path| files.borrow().iter().find(|(f, _)| f == p).map(|(_, t)| Some(*t));
        // /a/rex is another tool; /b/rex is Rex's.
        let version = |p: &Path| {
            asked.set(asked.get() + 1);
            (p == Path::new("/b/rex")).then(|| "rex 1.0.2".to_string())
        };
        let cands = || vec![PathBuf::from("/a/rex"), PathBuf::from("/b/rex"), PathBuf::from("/missing/rex")];
        let mut c = RexCache::default();
        assert_eq!(c.resolve(None, cands(), stamp, version), Some(PathBuf::from("/b/rex")));
        assert_eq!(asked.get(), 2);
        assert_eq!(c.found.as_ref().and_then(|f| f.2.clone()).as_deref(), Some("rex 1.0.2"));
        // Unchanged: nothing asked.
        assert_eq!(c.resolve(None, cands(), stamp, version), Some(PathBuf::from("/b/rex")));
        assert_eq!(asked.get(), 2);
        // Rex's CLI goes: /a/rex (rejected, unchanged) is not asked again.
        files.borrow_mut().retain(|(p, _)| p != Path::new("/b/rex"));
        assert_eq!(c.resolve(None, cands(), stamp, version), None);
        assert_eq!(asked.get(), 2);
        // /a/rex changes (an update): asked once more.
        files.borrow_mut()[0].1 = t1;
        assert_eq!(c.resolve(None, cands(), stamp, version), None);
        assert_eq!(asked.get(), 3);
        // The bundled CLI is trusted by location: never asked.
        files.borrow_mut().push((PathBuf::from("/bundle/rex"), t0));
        assert_eq!(c.resolve(Some(PathBuf::from("/bundle/rex")), cands(), stamp, version), Some(PathBuf::from("/bundle/rex")));
        assert_eq!(asked.get(), 3);
        // A failure forgets the answer; the search runs again.
        c.found = None;
        files.borrow_mut().push((PathBuf::from("/b/rex"), t1));
        assert_eq!(c.resolve(None, cands(), stamp, version), Some(PathBuf::from("/b/rex")));
        assert_eq!(asked.get(), 4, "only /b/rex: /a/rex is still rejected");
    }

    /// The found CLI is cached: a second search reuses it while the file is unchanged.
    #[test]
    fn find_rex_is_cached() {
        let first = find_rex();
        let t = Instant::now();
        assert_eq!(find_rex(), first);
        if first.is_some() {
            assert!(t.elapsed() < Duration::from_millis(50), "re-ran `rex version`: {:?}", t.elapsed());
        }
    }

    #[cfg(unix)]
    #[test]
    #[allow(clippy::format_in_format_args)]
    fn lifecycle_with_a_fake_rex() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::mpsc::channel;

        let dir = std::env::temp_dir().join(format!("dyn-rex-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("events.pid");
        let ev = |name: &str, payload: &str| {
            format!(
                r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"block_event","payload":{{"block_id":"{B}","creator_name":"com.superlogical.terminal","name":"{name}","payload":{payload}}}}}}}}}"#
            )
        };
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n  *\"events --json --all\"*)\n    echo $$ > '{pid}'\n    echo '{e1}'\n    echo '{e2}'\n    exec sleep 30 ;;\n  *\"ls --json\"*) echo '{ls}' ;;\n  *session.list_blocks*) echo '{blocks}' ;;\n  *session.view*) echo '{view}' ;;\n  *client.list*) echo '{clients}' ;;\n  *terminal.process*) echo '{process}' ;;\n  *program_status*) echo '{{\"records\":[]}}' ;;\n  *) exit 2 ;;\nesac\n",
            pid = pidfile.display(),
            e1 = ev("process_changed", r#"{"generation":2,"foreground":{"pid":7,"user_id":501,"name":"cargo"}}"#),
            e2 = ev(
                "program_status_changed",
                r#"{"id":"","reason":"report","record":{"state":"blocked","app":"tool","msg":"Continue?","updated_at":"2026-12-10T00:00:00Z"}}"#
            ),
            ls = format!(r#"{{"sessions":[{{"session_id":"{S}","label":"work"}}]}}"#),
            blocks = format!(r#"{{"blocks":[{{"block_id":"{B}","label":"api","creator_name":"com.superlogical.terminal"}}]}}"#),
            view = format!(r#"{{"revision":1,"session_id":"{S}","active_window_id":"window:1","windows":[{{"window_id":"window:1","focused_block_id":"{B}"}}]}}"#),
            clients = format!(r#"{{"clients":[{{"client_id":"c","session_ids":["{S}"]}}]}}"#),
            process = r#"{"foreground":{"pid":5,"user_id":501,"name":"zsh"},"last_exit":null}"#,
        );
        let bin = dir.join("rex");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();

        let (tx, rx) = channel::<DevEvent>();
        let tx = Mutex::new(tx);
        let sink: EventSink = Arc::new(move |ev| {
            if let Event::Dev(d) = ev {
                let _ = tx.lock().unwrap().send(d);
            }
        });
        let b2 = bin.clone();
        let w = start_with(sink, Arc::new(move || Some(b2.clone())));
        // Rex not running: nothing happens.
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        w.set_rex_running(true);
        let next = || rx.recv_timeout(Duration::from_secs(10)).expect("event");
        assert_eq!(next(), DevEvent::RexOnScreen(vec![B.into()]));
        assert_eq!(next(), DevEvent::RexRunning(vec![]));
        let (mut seen_running, mut seen_blocked) = (false, false);
        while !(seen_running && seen_blocked) {
            match next() {
                DevEvent::RexRunning(r) => seen_running |= r.len() == 1 && r[0].command == "cargo",
                DevEvent::RexStatus(ch) => seen_blocked |= ch.state == rex::RexState::Blocked && ch.label == "api",
                other => panic!("{other:?}"),
            }
        }
        // Stopping kills the stream's child.
        let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_string();
        w.stop();
        let alive = Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success();
        assert!(!alive, "the events child is gone after stop");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_calls_name_the_host_first_and_labels_are_checked() {
        let a = server_args(Some("studio-win"), Call::ListSessions.args().unwrap()).unwrap();
        assert_eq!(a[..4], ["-S", "studio-win", "--autostart=false", CALL_TIMEOUT]);
        assert_eq!(server_args(None, vec!["x".into()]).unwrap(), ["x"]);
        for bad in ["-oProxyCommand=x", "--server", "a b", "h:7297", ""] {
            assert_eq!(server_args(Some(bad), vec![]), None, "{bad}");
        }
        let sink: EventSink = Arc::new(|_| {});
        assert!(start_remote(sink, "-x").is_none());
    }

    fn card(block: &str, port: u16) -> dyn_core::rex_ports::PortCard {
        dyn_core::rex_ports::PortCard {
            session_id: S.into(),
            block_id: block.into(),
            port,
            program: "vite".into(),
            label: "web".into(),
            host: None,
        }
    }

    #[test]
    fn remote_events_carry_the_host() {
        let run = RunningBlock { session_id: S.into(), block_id: B.into(), label: "api".into(), command: "cargo".into(), ..Default::default() };
        let DevEvent::RexRunning(r) = tag_remote("studio", DevEvent::RexRunning(vec![run])) else { panic!() };
        assert_eq!(r[0].label, "api · studio");
        let note = rex::RexNotice { label: "api".into(), bell: true, ..Default::default() };
        let DevEvent::RexNotice(n) = tag_remote("studio", DevEvent::RexNotice(note)) else { panic!() };
        assert_eq!(n.label, "api · studio");
        let DevEvent::PortOpened(c) = tag_remote("studio", DevEvent::PortOpened(card(B, 3000))) else { panic!() };
        assert_eq!((c.host.as_deref(), c.openable(), c.title().as_str()), (Some("studio"), false, "studio:3000"));
        let done = dyn_core::dev::CommandEvent {
            name: "make".into(),
            exit: None,
            duration_ms: None,
            source: CommandSource::Rex { session_id: S.into(), block_id: B.into(), label: "api".into() },
        };
        let DevEvent::CommandDone(d) = tag_remote("studio", DevEvent::CommandDone(done)) else { panic!() };
        assert!(matches!(d.source, CommandSource::Rex { label, .. } if label == "api · studio"));
        assert_eq!(tag_remote("studio", DevEvent::RexGone), DevEvent::RexGone);
    }

    #[test]
    fn the_hub_merges_servers_and_cleans_up_after_a_host() {
        let mut h = HubState::default();
        let run = |s: &str, b: &str| RunningBlock { session_id: s.into(), block_id: b.into(), command: "x".into(), ..Default::default() };
        assert_eq!(h.route("", DevEvent::RexRunning(vec![run("session:l", "block:l")])), [DevEvent::RexRunning(vec![run("session:l", "block:l")])]);
        let out = h.route("studio", DevEvent::RexRunning(vec![run("session:r", "block:r")]));
        assert_eq!(out, [DevEvent::RexRunning(vec![run("session:l", "block:l"), run("session:r", "block:r")])]);
        // Only this machine's on-screen blocks count.
        assert!(h.route("studio", DevEvent::RexOnScreen(vec!["block:r".into()])).is_empty());
        assert_eq!(h.route("", DevEvent::RexOnScreen(vec![])).len(), 1);
        let blocked =
            StatusChange { session_id: "session:r".into(), block_id: "block:r".into(), label: "api · studio".into(), state: RexState::Blocked, ..Default::default() };
        h.route("studio", DevEvent::RexStatus(blocked));
        h.route("studio", DevEvent::PortOpened(card("block:r", 3000)));
        assert_eq!(h.sessions.get("session:r").map(String::as_str), Some("studio"));
        // The host stops answering: its rows stay as "Waiting" (stale), its
        // waiting card and port card go; the local ones stay as they were.
        let out = h.route("studio", DevEvent::RexGone);
        let stale = RunningBlock { stale: true, ..run("session:r", "block:r") };
        assert_eq!(out[0], DevEvent::RexRunning(vec![run("session:l", "block:l"), stale]));
        assert!(matches!(&out[1], DevEvent::RexStatus(c) if c.state == RexState::Idle && c.block_id == "block:r"));
        assert_eq!(out[2], DevEvent::PortClosed { block_id: "block:r".into(), port: 3000 });
        assert_eq!(out.len(), 3);
        // This machine's Rex quits while a host still runs something.
        h.route("studio", DevEvent::RexRunning(vec![run("session:r", "block:r")]));
        let out = h.route("", DevEvent::RexGone);
        assert_eq!(out, [DevEvent::RexGone, DevEvent::RexRunning(vec![run("session:r", "block:r")])]);
    }

    /// A fake remote `rex`: every call must start with `-S studio`; the
    /// stream reports a dev server's port. The hub tags it, and turning the
    /// host off kills its `rex events` child.
    #[cfg(unix)]
    #[test]
    #[allow(clippy::format_in_format_args)]
    fn remote_host_with_a_fake_rex() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::mpsc::channel;

        let dir = std::env::temp_dir().join(format!("dyn-rex-remote-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("events.pid");
        let ports = r#"{"status":"ok","ports":[{"port":5173,"address":"::1","protocol":"tcp","first_seen_at":"2026-12-10T07:23:29Z","pid":9}],"processes":[{"pid":9,"user_id":501,"name":"node","argv0":"node","script":"/home/dev/web/node_modules/vite/bin/vite.js"}]}"#;
        let ev = format!(
            r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"block_event","payload":{{"block_id":"{B}","creator_name":"com.superlogical.terminal","name":"ports_changed","payload":{ports}}}}}}}}}"#
        );
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n  \"-S studio \"*) ;;\n  *) exit 3 ;;\nesac\ncase \"$*\" in\n  *\"events --json --all\"*)\n    echo $$ > '{pid}'\n    echo '{ev}'\n    exec sleep 30 ;;\n  *\"ls --json\"*) echo '{ls}' ;;\n  *session.list_blocks*) echo '{blocks}' ;;\n  *terminal.ports*) echo '{{\"status\":\"ok\",\"ports\":[],\"processes\":[]}}' ;;\n  *) exit 2 ;;\nesac\n",
            pid = pidfile.display(),
            ls = format!(r#"{{"sessions":[{{"session_id":"{S}","label":"web"}}]}}"#),
            blocks = format!(r#"{{"blocks":[{{"block_id":"{B}","label":"dev","creator_name":"com.superlogical.terminal"}}]}}"#),
        );
        let bin = dir.join("rex");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();

        let (tx, rx) = channel::<DevEvent>();
        let tx = Mutex::new(tx);
        let sink: EventSink = Arc::new(move |ev| {
            if let Event::Dev(d) = ev {
                let _ = tx.lock().unwrap().send(d);
            }
        });
        let b2 = bin.clone();
        let mut hub = Hub::with_finder(sink, Arc::new(move || Some(b2.clone())));
        hub.set_remotes(&["studio".into(), "-bad".into()]);
        assert_eq!(hub.remotes(), ["studio"]);
        let card = loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("event") {
                DevEvent::PortOpened(c) => break c,
                DevEvent::RexRunning(_) => {}
                other => panic!("{other:?}"),
            }
        };
        assert_eq!((card.port, card.program.as_str(), card.label.as_str(), card.host.as_deref()), (5173, "vite", "dev", Some("studio")));
        let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_string();
        hub.set_remotes(&[]);
        let alive = Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success();
        assert!(!alive, "the host's events child is gone once it is turned off");
        // Its port card goes with it.
        let closed = (0..10).find_map(|_| match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(DevEvent::PortClosed { port, .. }) => Some(port),
            _ => None,
        });
        assert_eq!(closed, Some(5173));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
