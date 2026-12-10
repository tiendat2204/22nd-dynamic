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
//! Nothing polls. While Rex is not running ([`Watcher::set_rex_running`],
//! driven by the app's launch / quit notifications) the thread sleeps on a
//! condition variable; while connected it blocks on the stream. With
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

use dyn_core::dev::DevEvent;
use dyn_core::rex::{self, RexBoard, RexMsg, RexOut};
use dyn_core::{Event, EventSink};

/// First pause before reconnecting after the stream ended; it doubles up to
/// [`RECONNECT_MAX`] while connections keep failing.
pub const RECONNECT: Duration = Duration::from_secs(3);
pub const RECONNECT_MAX: Duration = Duration::from_secs(60);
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

/// `rex version` names Rex (another tool may share the name).
fn is_rex_cli(p: &Path) -> bool {
    command(p, &["version".to_string()])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("rex "))
}

/// The `rex` CLI, if Rex is installed.
pub fn find_rex() -> Option<PathBuf> {
    if let Some(p) = bundled().filter(|p| p.is_file()) {
        return Some(p);
    }
    other_candidates().into_iter().find(|p| p.is_file() && is_rex_cli(p))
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

/// Run `rex focus` with `bin` (detached; the result is not awaited).
fn focus_with(bin: &Path, session: &str, block: &str) -> bool {
    let Some(args) = focus_args(session, block) else { return false };
    match command(bin, &args).stdout(Stdio::null()).spawn() {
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
}

struct Shared {
    ctl: Mutex<Ctl>,
    cv: Condvar,
    child: Mutex<Option<Child>>,
    /// The CLI the watcher found (so a click never searches, or runs
    /// `rex version`, on the caller's thread).
    bin: Mutex<Option<PathBuf>>,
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
        let r = self.cv.wait_timeout_while(g, d, |c| !c.stop && c.rex_running);
        r.is_ok_and(|(c, _)| !c.stop)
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

    /// The user clicked a Rex card: focus that block with the CLI the
    /// watcher found. Returns whether the command started (false before
    /// the watcher has connected once).
    pub fn focus(&self, session: &str, block: &str) -> bool {
        let bin = self.shared.bin.lock().ok().and_then(|b| b.clone());
        bin.is_some_and(|b| focus_with(&b, session, block))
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
    let shared = Arc::new(Shared { ctl: Mutex::new(Ctl::default()), cv: Condvar::new(), child: Mutex::new(None), bin: Mutex::new(None) });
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
    while sh.wait_for_rex() {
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
        connect(sh, sink, &bin);
        sh.kill_child();
        sink(Event::Dev(DevEvent::RexGone));
        backoff = if began.elapsed() >= HEALTHY { RECONNECT } else { (backoff * 2).min(RECONNECT_MAX) };
        if !sh.pause(backoff) {
            break;
        }
    }
}

/// Re-read a session's blocks (seeding new ones) and its view.
fn refresh_session(bin: &Path, board: &mut RexBoard, session: &str) {
    if let Some(json) = call(bin, &Call::ListBlocks { session: session.into() }) {
        for block in board.set_blocks(session, rex::parse_blocks(&json)) {
            seed_block(bin, board, session, &block);
        }
    }
    if let Some((id, focused)) = call(bin, &Call::View { session: session.into() }).and_then(|j| rex::parse_view(&j)) {
        if id == session {
            board.set_view(session, focused);
        }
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
        refresh_session(bin, board, &id);
    }
}

fn refresh_clients(bin: &Path, board: &mut RexBoard) {
    if let Some(json) = call(bin, &Call::Clients) {
        board.set_attached(rex::parse_clients(&json));
    }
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
fn connect(sh: &Shared, sink: &EventSink, bin: &Path) {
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
            RexOut::Status(ch) => DevEvent::RexStatus(ch),
            RexOut::Done(ev) => DevEvent::CommandDone(ev),
        }))
    };
    let mut board = RexBoard::new();
    refresh_sessions(bin, &mut board);
    refresh_clients(bin, &mut board);
    board.drain();
    let mut running = board.running();
    let mut on_screen = board.on_screen();
    sink(Event::Dev(DevEvent::RexOnScreen(on_screen.clone())));
    sink(Event::Dev(DevEvent::RexRunning(running.clone())));

    let mut dirty: Vec<Dirty> = Vec::new();
    let mut dirty_since: Option<Instant> = None;
    let mut last_line = Instant::now();
    loop {
        // Block on the stream; wake early only to settle a burst of view changes.
        let got = if dirty.is_empty() { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout(VIEW_SETTLE) };
        let msg = match got {
            Ok(line) => {
                last_line = Instant::now();
                rex::parse_event_line(&line)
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
            board.apply(msg, t0.elapsed().as_secs_f64()).into_iter().for_each(emit);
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
                        refresh_sessions(bin, &mut board);
                        refresh_clients(bin, &mut board);
                    }
                    Dirty::Session(s) => refresh_session(bin, &mut board, &s),
                    Dirty::Clients => refresh_clients(bin, &mut board),
                }
            }
            board.drain().into_iter().for_each(emit);
        }
        let now_on = board.on_screen();
        if now_on != on_screen {
            on_screen = now_on;
            sink(Event::Dev(DevEvent::RexOnScreen(on_screen.clone())));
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
            Call::View { session: S.into() },
            Call::Clients,
            Call::Process { session: S.into(), block: B.into() },
            Call::ProgramStatus { session: S.into(), block: B.into() },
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
        ]);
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
}
