//! The Rex terminal, read-only: parse what the Rex server reports (the
//! `rex events --json --all` stream and a few read-only `rex api call`
//! results) and track which blocks run a command, wait for the user, or
//! finished.
//!
//! Pure and platform-free; the worker that runs the `rex` CLI lives in the
//! app crates. Nothing here ever writes to Rex: the only state is what the
//! server reported.
//!
//! What Rex reports (API revision 31, Rex 1.0):
//! - `process_changed` (block event): the terminal's foreground process. A
//!   shell in the foreground = at its prompt; anything else = a command runs.
//!   The foreground of a wrapper (`cargo`, `git`, `sudo`) is the command it
//!   runs, so a command keeps the name and start time of its first process.
//! - `program_status_changed` / `program_status_removed` (block events):
//!   OSC 7501 records (`idle`, `working`, `blocked`, `done`, `error`), which
//!   programs such as AI agents and build tools report.
//! - `block_closed`, `session_destroyed`, `session_view_changed`,
//!   `session_label_changed`: structure changes (labels are re-read).
//!
//! - `progress_report` (ConEmu OSC 9;4), `desktop_notification` (OSC 9 /
//!   OSC 777) and `bell`: terminal events from the same stream. Progress
//!   stands in for the root record only while the block has no OSC 7501
//!   record (the protocol's rule); notifications and bells become
//!   [`RexOut::Notice`] (rate-limited per block, [`NOTICE_GAP_SECS`]).
//!
//! Notification hygiene (Rex's own rules, from its changelog): only the
//! main program's record raises a card, never a sub-agent's (a record whose
//! parent record exists), unless it is blocked; a cancel (Esc / Ctrl+C) is
//! reported `idle` and raises nothing; a background task finishing under a
//! working parent is a child record and raises nothing; Done / Error that
//! the user has seen stay seen across relaunches ([`SeenSet`]).
//!
//! Rex does not report a typed command's exit code (only the block's own
//! program's, `child_exited`); the shell snippet fills that in
//! ([`crate::dev::DoneMerger`]).

use std::collections::{BTreeMap, VecDeque};

use serde_json::Value;

use crate::dev::{CommandEvent, CommandSource};

/// The block creator of Rex terminals.
pub const TERMINAL_CREATOR: &str = "com.superlogical.terminal";
/// Longest text kept from a status record (characters).
pub const TEXT_MAX: usize = 120;
/// Longest terminal notification title kept (characters).
pub const NOTICE_TITLE_MAX: usize = 60;
/// A block's terminal notifications and bells: at most one per this many
/// seconds (the protocol's advice for notifications).
pub const NOTICE_GAP_SECS: f64 = 3.0;
/// Seen Done / Error reports remembered ([`SeenSet`]).
pub const SEEN_MAX: usize = 256;
/// The record OSC 9;4 progress stands in as (never a real record's id: the
/// protocol's ids are `[A-Za-z0-9_.+-/]`).
const OSC_KEY: &str = "\u{1}osc9;4";

/// Foreground process names that mean "at the prompt".
const SHELLS: &[&str] =
    &["zsh", "bash", "fish", "sh", "dash", "ksh", "mksh", "tcsh", "csh", "nu", "xonsh", "elvish", "pwsh", "powershell", "cmd", "login"];

/// A foreground process name is a shell (the block is at its prompt).
pub fn is_shell(name: &str) -> bool {
    let n = name.trim_start_matches('-');
    let n = n.strip_suffix(".exe").unwrap_or(n);
    SHELLS.iter().any(|s| s.eq_ignore_ascii_case(n))
}

/// An OSC 7501 state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RexState {
    #[default]
    Idle,
    Working,
    Blocked,
    Done,
    Error,
}

impl RexState {
    /// Rex: "Treat a value you don't know as 'idle'."
    pub fn parse(s: &str) -> RexState {
        match s {
            "working" => RexState::Working,
            "blocked" => RexState::Blocked,
            "done" => RexState::Done,
            "error" => RexState::Error,
            _ => RexState::Idle,
        }
    }
}

/// One OSC 7501 record (`program_status`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusRecord {
    /// `""` for the root record.
    pub id: String,
    pub state: RexState,
    /// `effective_app` (or `app`): `claude-code`, `cargo`.
    pub app: String,
    pub title: String,
    pub msg: String,
    /// What a blocked program waits for: `permission`, `question`, `auth`.
    pub kind: String,
    pub progress: Option<u8>,
    /// When the program last reported it (Rex's timestamp, as sent): with
    /// the block and the id it names one report ([`seen_key`]).
    pub updated_at: String,
}

/// One block of a session (`session.list_blocks`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockInfo {
    pub block_id: String,
    pub label: String,
    pub creator: String,
}

/// One line of the event stream, reduced to what the tracker uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RexMsg {
    /// The foreground process changed (`None`: none / unreadable).
    Process { session_id: String, block_id: String, foreground: Option<String> },
    /// A status record was created or replaced.
    Status { session_id: String, block_id: String, record: StatusRecord },
    /// Status records were removed.
    StatusRemoved { session_id: String, block_id: String, ids: Vec<String> },
    /// The block's own program exited.
    ChildExited { session_id: String, block_id: String, exit_code: i32 },
    BlockClosed { session_id: String, block_id: String },
    BlockCreated { session_id: String, block_id: String },
    SessionGone { session_id: String },
    /// Labels or structure may have changed: re-read the session's blocks.
    ViewChanged { session_id: String },
    /// The session list changed (created / relabelled / moved).
    SessionsChanged,
    /// A client changed or attached to / left a session (a window shows
    /// another session now): re-read the clients. Server-wide joins / leaves
    /// are not reported: every CLI call is one.
    ClientsChanged,
    /// OSC 9;4 progress (`progress_report`): ConEmu's `state` (0 remove,
    /// 1 value, 2 error, 3 busy, 4 paused) and the percentage.
    Progress { session_id: String, block_id: String, state: u8, progress: Option<u8> },
    /// OSC 9 / OSC 777 (`desktop_notification`).
    Notify { session_id: String, block_id: String, title: String, body: String },
    /// The terminal rang its bell.
    Bell { session_id: String, block_id: String },
    /// A client performed `client.quick_terminal.toggle` for another one
    /// (`rex do`, a script; the server's `client_performed` event). The
    /// hotkey inside Rex sends nothing: the app also looks at Rex's window
    /// when Rex comes to the front ([`quick_terminal_down`]).
    QuickTerminal,
}

/// The action that shows / hides Rex's Quick Terminal.
pub const QUICK_TERMINAL_ACTION: &str = "client.quick_terminal.toggle";

/// One of Rex's windows as the platform sees it: its frame in screen
/// coordinates with the origin at the top left (pixels on Windows, points
/// on macOS), whether it floats above normal windows (macOS window level
/// above 0; Windows topmost or a tool window), and its title.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RexWindow {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub floating: bool,
    pub title: String,
}

/// Rex's Quick Terminal is down over the top of `screen` (`x, y, w, h`,
/// same coordinates), where the island sits: one of `windows` hangs from
/// the top edge (within the menu bar's height), is less than 90 % of the
/// screen tall, spans the screen's centre, and floats (or is titled "Quick
/// Terminal"). A normal Rex window snapped to the top half does not float.
pub fn quick_terminal_down(windows: &[RexWindow], screen: (f64, f64, f64, f64)) -> bool {
    let (sx, sy, sw, sh) = screen;
    if sw <= 0.0 || sh <= 0.0 {
        return false;
    }
    let cx = sx + sw / 2.0;
    let top_slack = (sh * 0.05).max(48.0);
    windows.iter().any(|w| {
        let titled = w.title.to_ascii_lowercase().contains("quick terminal");
        (w.floating || titled)
            && w.w >= 200.0
            && w.h >= 80.0
            && w.h < sh * 0.9
            && (w.y - sy).abs() <= top_slack
            && w.x <= cx
            && w.x + w.w >= cx
    })
}

/// A `client_performed` payload names the Quick Terminal toggle (at its top
/// or in a nested request: the payload's shape is not documented).
fn performs_quick_terminal(v: &Value) -> bool {
    match v {
        Value::String(s) => s == QUICK_TERMINAL_ACTION,
        Value::Object(m) => m.values().any(performs_quick_terminal),
        _ => false,
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Keep `t` to one line of at most `max` characters (program text, shown as plain text).
pub fn clean(t: &str, max: usize) -> String {
    let one: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    crate::dev::ellipsize(one.split_whitespace().collect::<Vec<_>>().join(" ").as_str(), max)
}

/// A record from its JSON (`program_status` result items, event `record`).
pub fn parse_record(r: &Value) -> StatusRecord {
    let app = match s(r, "effective_app") {
        a if a.is_empty() => s(r, "app"),
        a => a,
    };
    StatusRecord {
        id: s(r, "id"),
        state: RexState::parse(&s(r, "state")),
        app: clean(&app, 40),
        title: clean(&s(r, "title"), TEXT_MAX),
        msg: clean(&s(r, "msg"), TEXT_MAX),
        kind: s(r, "kind"),
        progress: r.get("progress").and_then(Value::as_u64).map(|p| p.min(100) as u8),
        updated_at: clean(&s(r, "updated_at"), 40),
    }
}

/// Parse one line of `rex events --json --all`. Unknown events are `None`.
pub fn parse_event_line(line: &str) -> Option<RexMsg> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let top = s(&v, "type");
    let payload = v.get("payload").unwrap_or(&Value::Null);
    match top.as_str() {
        "session_event" => {}
        "session_destroyed" => return Some(RexMsg::SessionGone { session_id: s(payload, "session_id") }),
        "session_created" | "session_moved" | "session_label_changed" => return Some(RexMsg::SessionsChanged),
        "client_changed" => return Some(RexMsg::ClientsChanged),
        "client_performed" => return performs_quick_terminal(payload).then_some(RexMsg::QuickTerminal),
        _ => return None,
    }
    let session_id = s(payload, "session_id");
    let ev = payload.get("event")?;
    let ep = ev.get("payload").unwrap_or(&Value::Null);
    match s(ev, "type").as_str() {
        "block_event" => {}
        "block_closed" => return Some(RexMsg::BlockClosed { session_id, block_id: s(ep, "block_id") }),
        "block_created" => return Some(RexMsg::BlockCreated { session_id, block_id: s(ep, "block_id") }),
        "session_destroyed" => return Some(RexMsg::SessionGone { session_id }),
        "session_view_changed" | "window_closed" => return Some(RexMsg::ViewChanged { session_id }),
        "session_label_changed" => return Some(RexMsg::SessionsChanged),
        // A client (a Rex window) attached to / left this session: what is on screen changed.
        "client_connected" | "client_disconnected" => return Some(RexMsg::ClientsChanged),
        _ => return None,
    }
    let block_id = s(ep, "block_id");
    if block_id.is_empty() {
        return None;
    }
    let bp = ep.get("payload").unwrap_or(&Value::Null);
    match s(ep, "name").as_str() {
        "process_changed" => {
            let foreground = bp.get("foreground").and_then(|f| f.get("name")).and_then(Value::as_str).map(str::to_string);
            Some(RexMsg::Process { session_id, block_id, foreground })
        }
        "program_status_changed" => {
            let mut record = parse_record(bp.get("record").unwrap_or(&Value::Null));
            // The event's `id` is always present ("" for the root record).
            record.id = s(bp, "id");
            Some(RexMsg::Status { session_id, block_id, record })
        }
        "program_status_removed" => {
            let ids = bp
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            Some(RexMsg::StatusRemoved { session_id, block_id, ids })
        }
        "child_exited" => {
            let exit_code = bp.get("exit_code").and_then(Value::as_i64).unwrap_or(-1) as i32;
            Some(RexMsg::ChildExited { session_id, block_id, exit_code })
        }
        "progress_report" => {
            let state = bp.get("state").and_then(Value::as_u64).filter(|s| *s <= 4)? as u8;
            let progress = bp.get("progress").and_then(Value::as_u64).map(|p| p.min(100) as u8);
            Some(RexMsg::Progress { session_id, block_id, state, progress })
        }
        "desktop_notification" => {
            let (title, body) = (clean(&s(bp, "title"), NOTICE_TITLE_MAX), clean(&s(bp, "body"), TEXT_MAX));
            (!title.is_empty() || !body.is_empty()).then_some(RexMsg::Notify { session_id, block_id, title, body })
        }
        "bell" => Some(RexMsg::Bell { session_id, block_id }),
        _ => None,
    }
}

/// `session.view`: each window and the blocks in it (the layout's shape is
/// not documented: every `block:` id anywhere under a window counts).
pub fn parse_view_windows(json: &str) -> Vec<(String, Vec<String>)> {
    fn blocks_in(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(x) if x.starts_with("block:") => {
                if !out.contains(x) {
                    out.push(x.clone());
                }
            }
            Value::Array(a) => a.iter().for_each(|x| blocks_in(x, out)),
            Value::Object(m) => m.values().for_each(|x| blocks_in(x, out)),
            _ => {}
        }
    }
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.get("windows")
        .and_then(Value::as_array)
        .map(|ws| {
            ws.iter()
                .filter_map(|w| {
                    let id = s(w, "window_id");
                    let mut blocks = Vec::new();
                    blocks_in(w, &mut blocks);
                    (!id.is_empty()).then_some((id, blocks))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `rex ls --json` / `session.list`: (session id, label).
pub fn parse_sessions(json: &str) -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.get("sessions")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|x| (s(x, "session_id"), clean(&s(x, "label"), 60))).filter(|(id, _)| !id.is_empty()).collect())
        .unwrap_or_default()
}

/// `session.list_blocks`: the session's blocks.
pub fn parse_blocks(json: &str) -> Vec<BlockInfo> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.get("blocks")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|b| BlockInfo { block_id: s(b, "block_id"), label: clean(&s(b, "label"), 60), creator: s(b, "creator_name") })
                .filter(|b| !b.block_id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// `session.view`: (session id, the active window's focused block).
pub fn parse_view(json: &str) -> Option<(String, Option<String>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let session = s(&v, "session_id");
    let active = s(&v, "active_window_id");
    let focused = v
        .get("windows")
        .and_then(Value::as_array)
        .and_then(|ws| ws.iter().find(|w| s(w, "window_id") == active))
        .map(|w| s(w, "focused_block_id"))
        .filter(|b| !b.is_empty());
    (!session.is_empty()).then_some((session, focused))
}

/// `client.list`: every session some client attached to (the ones on screen).
pub fn parse_clients(json: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out: Vec<String> = v
        .get("clients")
        .and_then(Value::as_array)
        .map(|cs| cs.iter().filter_map(|c| c.get("session_ids")?.as_array().cloned()).flatten().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

/// `com.superlogical.terminal.process`: the foreground process name.
pub fn parse_process(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("foreground")?.get("name")?.as_str().map(str::to_string)
}

/// `com.superlogical.terminal.program_status`: every record.
pub fn parse_program_status(json: &str) -> Vec<StatusRecord> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.get("records").and_then(Value::as_array).map(|a| a.iter().map(parse_record).collect()).unwrap_or_default()
}

/// The name a card shows for a block: its label without a leading status
/// glyph (`✓ build` → `build`), else the session's label.
pub fn display_label(session_label: &str, block_label: &str) -> String {
    let b = block_label.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    // Rex's default block label is the block's id (`Block 89abcdef`) or its flavor.
    let default = b.is_empty() || b.starts_with("Block ") || b.starts_with("com.superlogical");
    let name = if default { session_label.trim() } else { b };
    clean(name, 40)
}

// ---------------------------------------------------------------- tracker

/// What a block runs now.
#[derive(Clone, Debug, PartialEq)]
struct Running {
    /// The first process of the command.
    name: String,
    /// Tracker clock (seconds) when it started; `None` when it was already
    /// running when watching began (its duration is unknown).
    since: Option<f64>,
}

#[derive(Clone, Debug, Default)]
struct Block {
    session_id: String,
    label: String,
    running: Option<Running>,
    records: BTreeMap<String, StatusRecord>,
    /// A real OSC 7501 record arrived: OSC 9;4 progress no longer stands in
    /// (until the records are cleared).
    real: bool,
    /// The Rex window (tab) the block is in (`session.view`).
    window: String,
}

/// Most urgent first: blocked > error > done > working > idle.
fn rank(s: RexState) -> u8 {
    match s {
        RexState::Blocked => 4,
        RexState::Error => 3,
        RexState::Done => 2,
        RexState::Working => 1,
        RexState::Idle => 0,
    }
}

/// The parent of a record id: `a/b` → `a`, a top-level `a` → the root `""`,
/// the root → none.
fn parent(id: &str) -> Option<&str> {
    if id.is_empty() {
        None
    } else {
        Some(id.rsplit_once('/').map_or("", |(p, _)| p))
    }
}

impl Block {
    /// The most urgent state among the records (blocked > error > done > working).
    fn state(&self) -> RexState {
        self.records.values().map(|r| r.state).max_by_key(|s| rank(*s)).unwrap_or_default()
    }

    /// A record that speaks for the program: its parent record is absent
    /// (the main program's), or it is blocked (a sub-agent waiting for you
    /// still needs you).
    fn speaks(&self, id: &str, r: &StatusRecord) -> bool {
        r.state == RexState::Blocked || parent(id).is_none_or(|p| !self.records.contains_key(p))
    }

    /// The state a card follows: the most urgent among the records that
    /// speak for the program (a sub-agent's Done / Error never raises one).
    fn card_state(&self) -> RexState {
        self.records.iter().filter(|(id, r)| self.speaks(id, r)).map(|(_, r)| r.state).max_by_key(|s| rank(*s)).unwrap_or_default()
    }

    /// The record that carries [`Block::card_state`].
    fn lead(&self) -> Option<&StatusRecord> {
        let st = self.card_state();
        self.records.iter().rev().find(|(id, r)| r.state == st && self.speaks(id, r)).map(|(_, r)| r)
    }

    /// The latest message of a working / waiting program (the Dev tab's capsule).
    fn message(&self) -> String {
        let st = self.state();
        self.records.values().rev().find(|r| r.state == st && !r.msg.is_empty()).map(|r| r.msg.clone()).unwrap_or_default()
    }

    /// The progress of the record that carries [`Block::state`].
    fn progress(&self) -> Option<u8> {
        let st = self.state();
        self.records.values().rev().find(|r| r.state == st).and_then(|r| r.progress)
    }
}

/// A block running a command or a working program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningBlock {
    pub session_id: String,
    pub block_id: String,
    pub label: String,
    /// The foreground command (empty when only a status record says working).
    pub command: String,
    /// `Working`, or `Blocked` while it waits for the user.
    pub state: RexState,
    /// The program's latest message (its status record's `msg`), may be empty.
    pub msg: String,
    /// The program's progress (OSC 7501, or OSC 9;4 standing in), 0–100.
    pub progress: Option<u8>,
    /// Its server stopped answering (a remote host dropped): shown as
    /// "Waiting", dimmed, until it answers again or goes.
    pub stale: bool,
}

/// A block's status changed to waiting for the user, done or error.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusChange {
    pub session_id: String,
    pub block_id: String,
    /// Session / block name ([`display_label`]).
    pub label: String,
    /// `Blocked`, `Done` or `Error`; `Idle` = the block's earlier change is over
    /// (no longer waiting): take its card away.
    pub state: RexState,
    pub app: String,
    pub title: String,
    pub msg: String,
    /// The report this card is for ([`seen_key`]); empty: cannot be marked seen.
    pub seen_key: String,
    /// The Rex window (tab) the block is in, when known (Mute).
    pub window_id: String,
}

/// A terminal's own notification or bell (`desktop_notification`, `bell`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RexNotice {
    pub session_id: String,
    pub block_id: String,
    /// Session / block name ([`display_label`]).
    pub label: String,
    /// The notification's title and body; both empty for a bell.
    pub title: String,
    pub body: String,
    pub bell: bool,
    /// The Rex window (tab) the block is in, when known (a muted tab's notices stay away).
    pub window_id: String,
}

/// What a tracker update asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RexOut {
    /// A block changed status ([`StatusChange`]).
    Status(StatusChange),
    /// A command finished in a block (no exit code; duration when known).
    Done(CommandEvent),
    /// A terminal notification or a bell (rate-limited per block).
    Notice(RexNotice),
}

/// "No longer waiting": the block's card goes.
fn idle_change(session_id: String, block_id: String) -> StatusChange {
    StatusChange { session_id, block_id, state: RexState::Idle, ..Default::default() }
}

/// The key that names one Done / Error report: block, record id and its
/// `updated_at` (empty when Rex sent no timestamp: then it is never "seen",
/// so a later report can still raise its card).
pub fn seen_key(block_id: &str, r: &StatusRecord) -> String {
    if r.updated_at.is_empty() || block_id.is_empty() {
        String::new()
    } else {
        format!("{block_id}|{}|{}", r.id, r.updated_at)
    }
}

/// Done / Error reports the user has seen (clicked, viewed the pane, sent
/// "Later"), newest last, at most [`SEEN_MAX`]: kept in a small text file
/// by the app so "seen" survives a relaunch or a reconnect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeenSet {
    keys: VecDeque<String>,
}

impl SeenSet {
    /// One key per line (anything odd is skipped); the newest [`SEEN_MAX`] kept.
    pub fn parse(text: &str) -> SeenSet {
        let mut s = SeenSet::default();
        for l in text.lines().map(str::trim) {
            if !l.is_empty() && l.len() <= 400 && !l.chars().any(char::is_control) {
                s.insert(l);
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        self.keys.iter().map(|k| format!("{k}\n")).collect()
    }

    pub fn contains(&self, key: &str) -> bool {
        !key.is_empty() && self.keys.iter().any(|k| k == key)
    }

    /// Remember `key` (the newest). Returns whether it was new.
    pub fn insert(&mut self, key: &str) -> bool {
        if key.is_empty() {
            return false;
        }
        let had = match self.keys.iter().position(|k| k == key) {
            Some(i) => {
                self.keys.remove(i);
                true
            }
            None => false,
        };
        self.keys.push_back(key.to_string());
        while self.keys.len() > SEEN_MAX {
            self.keys.pop_front();
        }
        !had
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// A Done / Error card the user has already seen: not shown again.
pub fn already_seen(ch: &StatusChange, seen: &SeenSet) -> bool {
    matches!(ch.state, RexState::Done | RexState::Error) && seen.contains(&ch.seen_key)
}

/// Tracks every Rex block from the snapshot and the event stream.
#[derive(Clone, Debug, Default)]
pub struct RexBoard {
    sessions: BTreeMap<String, String>,
    blocks: BTreeMap<String, Block>,
    /// Each session's focused block in its active window (`session.view`).
    focused: BTreeMap<String, String>,
    /// Sessions some Rex client shows (`client.list`); `None` until read.
    attached: Option<Vec<String>>,
    /// Changes found outside [`RexBoard::apply`] (a waiting block that went
    /// away in a snapshot): [`RexBoard::drain`].
    pending: Vec<RexOut>,
    /// When each block last raised a notice (rate limit).
    last_notice: BTreeMap<String, f64>,
}

impl RexBoard {
    pub fn new() -> Self {
        Self::default()
    }

    /// The session list (`rex ls --json`): labels; sessions that went away are dropped.
    pub fn set_sessions(&mut self, sessions: Vec<(String, String)>) {
        self.sessions = sessions.into_iter().collect();
        let live = self.sessions.clone();
        self.drop_blocks(|_, b| !live.contains_key(&b.session_id));
        self.focused.retain(|s, _| live.contains_key(s));
    }

    /// Remove the blocks `gone` matches; a waiting one's card goes ([`RexBoard::drain`]).
    fn drop_blocks(&mut self, gone: impl Fn(&str, &Block) -> bool) {
        let ids: Vec<String> = self.blocks.iter().filter(|(id, b)| gone(id, b)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Some(b) = self.blocks.remove(&id) {
                if b.state() == RexState::Blocked {
                    self.pending.push(RexOut::Status(idle_change(b.session_id, id)));
                }
            }
        }
    }

    /// Changes found while applying snapshots (a waiting block that went away).
    pub fn drain(&mut self) -> Vec<RexOut> {
        std::mem::take(&mut self.pending)
    }

    /// A session's view (`session.view`): its active window's focused block.
    pub fn set_view(&mut self, session_id: &str, focused_block: Option<String>) {
        match focused_block {
            Some(b) => self.focused.insert(session_id.to_string(), b),
            None => self.focused.remove(session_id),
        };
    }

    /// A session's windows and their blocks ([`parse_view_windows`]): which
    /// tab each block is in (Mute names the tab).
    pub fn set_windows(&mut self, session_id: &str, windows: &[(String, Vec<String>)]) {
        for (id, b) in self.blocks.iter_mut().filter(|(_, b)| b.session_id == session_id) {
            b.window = windows.iter().find(|(_, bs)| bs.contains(id)).map(|(w, _)| w.clone()).unwrap_or_default();
        }
    }

    /// The sessions Rex clients show (`client.list`).
    pub fn set_attached(&mut self, sessions: Vec<String>) {
        self.attached = Some(sessions);
    }

    /// The blocks on screen in Rex: the focused block of each session a
    /// client shows (of every session until the clients are known).
    pub fn on_screen(&self) -> Vec<String> {
        self.focused
            .iter()
            .filter(|(s, _)| self.attached.as_ref().is_none_or(|a| a.contains(s)))
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// A session's blocks (`session.list_blocks`): labels; terminals only;
    /// blocks that went away are dropped. Returns the new terminal blocks
    /// (to read their process / status).
    pub fn set_blocks(&mut self, session_id: &str, blocks: Vec<BlockInfo>) -> Vec<String> {
        let terms: Vec<BlockInfo> = blocks.into_iter().filter(|b| b.creator == TERMINAL_CREATOR).collect();
        self.drop_blocks(|id, b| b.session_id == session_id && !terms.iter().any(|t| t.block_id == id));
        let mut fresh = Vec::new();
        for t in terms {
            let b = self.blocks.entry(t.block_id.clone()).or_insert_with(|| {
                fresh.push(t.block_id.clone());
                Block { session_id: session_id.to_string(), ..Default::default() }
            });
            b.label = t.label;
        }
        fresh
    }

    /// The snapshot of one block (already running when watching began:
    /// duration unknown).
    pub fn seed(&mut self, session_id: &str, block_id: &str, foreground: Option<String>, records: Vec<StatusRecord>) {
        let b = self.block(session_id, block_id);
        b.running = foreground.filter(|f| !is_shell(f)).map(|name| Running { name, since: None });
        b.records = records.into_iter().map(|r| (r.id.clone(), r)).collect();
        // Real OSC 7501 records: 9;4 progress no longer stands in.
        b.real = !b.records.is_empty();
    }

    fn block(&mut self, session_id: &str, block_id: &str) -> &mut Block {
        self.blocks
            .entry(block_id.to_string())
            .or_insert_with(|| Block { session_id: session_id.to_string(), ..Default::default() })
    }

    /// The name a card shows for a block ([`display_label`]).
    pub fn block_label(&self, block_id: &str) -> String {
        self.label_of(block_id)
    }

    /// Is the block a known terminal?
    pub fn has_block(&self, block_id: &str) -> bool {
        self.blocks.contains_key(block_id)
    }

    fn label_of(&self, block_id: &str) -> String {
        let b = self.blocks.get(block_id);
        let session = b.and_then(|b| self.sessions.get(&b.session_id)).map(String::as_str).unwrap_or("");
        display_label(session, b.map(|b| b.label.as_str()).unwrap_or(""))
    }

    fn change(&self, block_id: &str) -> Option<StatusChange> {
        let b = self.blocks.get(block_id)?;
        let lead = b.lead().cloned().unwrap_or_default();
        Some(StatusChange {
            session_id: b.session_id.clone(),
            block_id: block_id.to_string(),
            label: self.label_of(block_id),
            state: b.card_state(),
            seen_key: seen_key(block_id, &lead),
            window_id: b.window.clone(),
            app: lead.app,
            title: lead.title,
            msg: lead.msg,
        })
    }

    fn window_of(&self, block_id: &str) -> String {
        self.blocks.get(block_id).map(|b| b.window.clone()).unwrap_or_default()
    }

    fn card_state_of(&self, block_id: &str) -> RexState {
        self.blocks.get(block_id).map(Block::card_state).unwrap_or_default()
    }

    /// One notice per block per [`NOTICE_GAP_SECS`].
    fn notice_due(&mut self, block_id: &str, now: f64) -> bool {
        if self.last_notice.get(block_id).is_some_and(|t| now - t < NOTICE_GAP_SECS) {
            return false;
        }
        if self.last_notice.len() >= 512 {
            self.last_notice.clear();
        }
        self.last_notice.insert(block_id.to_string(), now);
        true
    }

    /// Apply one event at `now` (seconds, any monotonic clock).
    pub fn apply(&mut self, msg: RexMsg, now: f64) -> Vec<RexOut> {
        let mut out = Vec::new();
        match msg {
            RexMsg::Process { session_id, block_id, foreground } => {
                // No foreground (unreadable for a moment): no news. The block's
                // own program ending comes as `child_exited`.
                let Some(fg) = foreground.filter(|f| !f.is_empty()) else { return out };
                let b = self.block(&session_id, &block_id);
                match (b.running.take(), is_shell(&fg)) {
                    // A command runs on (its wrapper ran another process, or it changed directory).
                    (Some(r), false) => b.running = Some(r),
                    (None, false) => b.running = Some(Running { name: fg, since: Some(now) }),
                    // Back at the prompt: the command finished.
                    (Some(r), true) => {
                        // OSC 9;4 progress belonged to the command.
                        let before = b.card_state();
                        b.records.remove(OSC_KEY);
                        self.status_out(&block_id, before, &mut out);
                        let label = self.label_of(&block_id);
                        out.push(RexOut::Done(CommandEvent {
                            name: r.name,
                            exit: None,
                            duration_ms: r.since.map(|t| ((now - t).max(0.0) * 1000.0).round() as u64),
                            source: CommandSource::Rex { session_id, block_id, label },
                        }));
                    }
                    (None, true) => {}
                }
            }
            RexMsg::Status { session_id, block_id, record } => {
                let before = self.card_state_of(&block_id);
                let b = self.block(&session_id, &block_id);
                // A real report: OSC 9;4 stops standing in (the protocol's rule).
                b.records.remove(OSC_KEY);
                b.real = true;
                b.records.insert(record.id.clone(), record);
                self.status_out(&block_id, before, &mut out);
            }
            RexMsg::StatusRemoved { block_id, ids, .. } => {
                let before = self.card_state_of(&block_id);
                if let Some(b) = self.blocks.get_mut(&block_id) {
                    for id in &ids {
                        b.records.remove(id);
                    }
                    if b.records.is_empty() {
                        b.real = false;
                    }
                }
                self.status_out(&block_id, before, &mut out);
            }
            RexMsg::Progress { session_id, block_id, state, progress } => {
                let before = self.card_state_of(&block_id);
                let b = self.block(&session_id, &block_id);
                if b.real {
                    return out;
                }
                if state == 0 {
                    b.records.remove(OSC_KEY);
                } else {
                    let st = if state == 2 { RexState::Error } else { RexState::Working };
                    let app = b.running.as_ref().map(|r| r.name.clone()).unwrap_or_default();
                    let progress = if state == 3 { None } else { progress };
                    b.records.insert(OSC_KEY.into(), StatusRecord { id: OSC_KEY.into(), state: st, app, progress, ..Default::default() });
                }
                self.status_out(&block_id, before, &mut out);
            }
            RexMsg::Notify { session_id, block_id, title, body } => {
                if self.notice_due(&block_id, now) {
                    let (label, window_id) = (self.label_of(&block_id), self.window_of(&block_id));
                    out.push(RexOut::Notice(RexNotice { session_id, block_id, label, title, body, bell: false, window_id }));
                }
            }
            RexMsg::Bell { session_id, block_id } => {
                // Always forwarded: whether the user is looking at the pane
                // (Rex in front, the pane on screen) is the app's check.
                if self.notice_due(&block_id, now) {
                    let (label, window_id) = (self.label_of(&block_id), self.window_of(&block_id));
                    out.push(RexOut::Notice(RexNotice { session_id, block_id, label, bell: true, window_id, ..Default::default() }));
                }
            }
            RexMsg::ChildExited { block_id, .. } => {
                if let Some(b) = self.blocks.get_mut(&block_id) {
                    b.running = None;
                }
            }
            RexMsg::BlockClosed { block_id, .. } => {
                if let Some(b) = self.blocks.remove(&block_id) {
                    if b.state() == RexState::Blocked {
                        out.push(RexOut::Status(idle_change(b.session_id, block_id)));
                    }
                }
            }
            RexMsg::SessionGone { session_id } => {
                self.sessions.remove(&session_id);
                self.focused.remove(&session_id);
                self.drop_blocks(|_, b| b.session_id == session_id);
                out.append(&mut self.pending);
            }
            RexMsg::BlockCreated { .. }
            | RexMsg::ViewChanged { .. }
            | RexMsg::SessionsChanged
            | RexMsg::ClientsChanged
            | RexMsg::QuickTerminal => {}
        }
        out
    }

    /// A status transition worth a card: into blocked / done / error, or out
    /// of blocked (the card goes).
    fn status_out(&self, block_id: &str, before: RexState, out: &mut Vec<RexOut>) {
        let Some(mut ch) = self.change(block_id) else { return };
        let after = ch.state;
        let shows = matches!(after, RexState::Blocked | RexState::Done | RexState::Error);
        if shows && after != before {
            out.push(RexOut::Status(ch));
        } else if before == RexState::Blocked && !shows {
            ch.state = RexState::Idle;
            out.push(RexOut::Status(ch));
        }
    }

    /// Blocks running a command (or a working / blocked program), by session then block.
    pub fn running(&self) -> Vec<RunningBlock> {
        self.blocks
            .iter()
            .filter(|(_, b)| b.running.is_some() || matches!(b.state(), RexState::Working | RexState::Blocked))
            .map(|(id, b)| RunningBlock {
                session_id: b.session_id.clone(),
                block_id: id.clone(),
                label: self.label_of(id),
                command: b.running.as_ref().map(|r| r.name.clone()).unwrap_or_default(),
                state: if b.state() == RexState::Blocked { RexState::Blocked } else { RexState::Working },
                msg: b.message(),
                progress: b.progress(),
                stale: false,
            })
            .collect()
    }

    /// Blocks waiting for the user.
    pub fn waiting(&self) -> usize {
        self.blocks.values().filter(|b| b.state() == RexState::Blocked).count()
    }

    /// Every tracked (session id, block id).
    pub fn blocks(&self) -> Vec<(String, String)> {
        self.blocks.iter().map(|(id, b)| (b.session_id.clone(), id.clone())).collect()
    }

    /// Known terminal blocks.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic fixtures in the shape the Rex server sends (API revision 31);
    // ids, labels and names are made up.
    const S: &str = "session:00000000-0000-0000-0000-000000000001";
    const B: &str = "block:00000000-0000-0000-0000-0000000000b1";

    fn block_event(name: &str, payload: &str) -> String {
        format!(
            r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"block_event","payload":{{"block_id":"{B}","creator_name":"com.superlogical.terminal","name":"{name}","payload":{payload}}}}}}}}}"#
        )
    }

    fn process(fg: &str) -> String {
        block_event("process_changed", &format!(r#"{{"generation":3,"foreground":{{"pid":4242,"user_id":501,"name":"{fg}","cwd":"/tmp/x"}}}}"#))
    }

    fn status(id: &str, state: &str) -> String {
        block_event(
            "program_status_changed",
            &format!(
                r#"{{"id":"{id}","reason":"report","record":{{"id":"{id}","state":"{state}","app":"cargo","title":"Build","msg":"compiling\u0007 crate","updated_at":"2026-12-10T10:00:00Z","owner":{{"pid":4242,"name":"cargo"}}}}}}"#
            ),
        )
    }

    #[test]
    fn parses_block_events() {
        assert_eq!(
            parse_event_line(&process("cargo")),
            Some(RexMsg::Process { session_id: S.into(), block_id: B.into(), foreground: Some("cargo".into()) })
        );
        let none = block_event("process_changed", r#"{"generation":9,"foreground":null}"#);
        assert_eq!(parse_event_line(&none), Some(RexMsg::Process { session_id: S.into(), block_id: B.into(), foreground: None }));
        let Some(RexMsg::Status { record, .. }) = parse_event_line(&status("build", "working")) else { panic!() };
        assert_eq!((record.id.as_str(), record.state, record.app.as_str()), ("build", RexState::Working, "cargo"));
        assert_eq!(record.msg, "compiling crate", "control characters cleaned");
        let removed = block_event("program_status_removed", r#"{"ids":["","build"],"reason":"prompt"}"#);
        assert_eq!(
            parse_event_line(&removed),
            Some(RexMsg::StatusRemoved { session_id: S.into(), block_id: B.into(), ids: vec!["".into(), "build".into()] })
        );
        let exited = block_event("child_exited", r#"{"exit_code":1,"error":"exit status 1"}"#);
        assert_eq!(parse_event_line(&exited), Some(RexMsg::ChildExited { session_id: S.into(), block_id: B.into(), exit_code: 1 }));
        // Events the tracker does not use.
        assert_eq!(parse_event_line(&block_event("bell", "{}")), Some(RexMsg::Bell { session_id: S.into(), block_id: B.into() }));
        assert_eq!(parse_event_line(&block_event("title_changed", r#"{"title":"x"}"#)), None);
        assert_eq!(parse_event_line(r#"{"type":"client_joined","payload":{"client_id":"c"}}"#), None);
        assert_eq!(parse_event_line("not json"), None);
    }

    #[test]
    fn parses_structure_events() {
        let closed = format!(r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"block_closed","payload":{{"block_id":"{B}"}}}}}}}}"#);
        assert_eq!(parse_event_line(&closed), Some(RexMsg::BlockClosed { session_id: S.into(), block_id: B.into() }));
        let view = format!(r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"session_view_changed","payload":{{"revision":42}}}}}}}}"#);
        assert_eq!(parse_event_line(&view), Some(RexMsg::ViewChanged { session_id: S.into() }));
        let gone = format!(r#"{{"type":"session_destroyed","payload":{{"session_id":"{S}"}}}}"#);
        assert_eq!(parse_event_line(&gone), Some(RexMsg::SessionGone { session_id: S.into() }));
        assert_eq!(parse_event_line(r#"{"type":"session_created","payload":{"session_id":"x","label":"y"}}"#), Some(RexMsg::SessionsChanged));
    }

    #[test]
    fn parses_call_results() {
        assert_eq!(
            parse_sessions(r#"{"sessions":[{"session_id":"session:a","label":"work"},{"session_id":"","label":"bad"}]}"#),
            [("session:a".to_string(), "work".to_string())]
        );
        let blocks = parse_blocks(
            r#"{"blocks":[{"block_id":"block:1","label":"✓ build","creator_name":"com.superlogical.terminal","flavor":"com.superlogical.terminal.shell","placement":"placed"},{"block_id":"block:2","label":"files","creator_name":"com.superlogical.fs"}]}"#,
        );
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].label, "✓ build");
        let p = r#"{"child":{"pid":1,"user_id":501,"name":"login"},"foreground":{"pid":2,"user_id":501,"name":"zsh","argv0":"-zsh"},"home":"/Users/someone","last_exit":null}"#;
        assert_eq!(parse_process(p).as_deref(), Some("zsh"));
        assert_eq!(parse_process(r#"{"last_exit":{"exit_code":0}}"#), None);
        let st = parse_program_status(
            r#"{"records":[{"state":"working","app":"claude-code","updated_at":"2026-12-10T10:00:00Z"},{"id":"t1","state":"blocked","effective_app":"claude-code","kind":"permission","msg":"Allow edit?","progress":300,"updated_at":"2026-12-10T10:00:01Z"}]}"#,
        );
        assert_eq!(st.len(), 2);
        assert_eq!((st[0].id.as_str(), st[0].state), ("", RexState::Working));
        assert_eq!((st[1].state, st[1].kind.as_str(), st[1].progress), (RexState::Blocked, "permission", Some(100)));
        assert_eq!(RexState::parse("someday"), RexState::Idle);
    }

    #[test]
    fn labels_drop_status_glyphs_and_defaults() {
        assert_eq!(display_label("work", "✓ XONG  api"), "XONG api");
        assert_eq!(display_label("work", "Block 89abcdef"), "work");
        assert_eq!(display_label("work", ""), "work");
        assert_eq!(display_label("work", "com.superlogical.terminal.shell"), "work");
        assert!(is_shell("-zsh") && is_shell("pwsh.exe") && is_shell("login") && !is_shell("cargo"));
    }

    fn board() -> RexBoard {
        let mut b = RexBoard::new();
        b.set_sessions(vec![(S.into(), "work".into())]);
        let fresh = b.set_blocks(S, vec![BlockInfo { block_id: B.into(), label: "api".into(), creator: TERMINAL_CREATOR.into() }]);
        assert_eq!(fresh, [B.to_string()]);
        b.seed(S, B, Some("zsh".into()), vec![]);
        b
    }

    fn apply(b: &mut RexBoard, line: &str, now: f64) -> Vec<RexOut> {
        b.apply(parse_event_line(line).unwrap(), now)
    }

    #[test]
    fn a_command_runs_and_finishes_with_its_duration() {
        let mut b = board();
        assert!(b.running().is_empty());
        assert!(apply(&mut b, &process("cargo"), 10.0).is_empty());
        // The wrapper runs rustc, then cd: still the same command.
        assert!(apply(&mut b, &process("rustc"), 11.0).is_empty());
        assert!(apply(&mut b, &process("cargo"), 40.0).is_empty());
        let r = b.running();
        assert_eq!((r.len(), r[0].command.as_str(), r[0].label.as_str()), (1, "cargo", "api"));
        // An unreadable foreground is no news.
        let none = block_event("process_changed", r#"{"generation":9,"foreground":null}"#);
        assert!(apply(&mut b, &none, 50.0).is_empty());
        assert_eq!(b.running().len(), 1);
        let out = apply(&mut b, &process("zsh"), 93.0);
        let [RexOut::Done(ev)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!((ev.name.as_str(), ev.exit, ev.duration_ms), ("cargo", None, Some(83_000)));
        assert_eq!(ev.rex_block(), Some(B));
        assert!(b.running().is_empty());
        // Back at the prompt again: nothing more.
        assert!(apply(&mut b, &process("zsh"), 94.0).is_empty());
    }

    #[test]
    fn a_command_running_at_snapshot_has_no_duration() {
        let mut b = board();
        b.seed(S, B, Some("make".into()), vec![]);
        assert_eq!(b.running().len(), 1);
        let out = apply(&mut b, &process("zsh"), 5.0);
        let [RexOut::Done(ev)] = out.as_slice() else { panic!() };
        assert_eq!(ev.duration_ms, None);
    }

    #[test]
    fn status_transitions_raise_cards_once() {
        let mut b = board();
        assert!(apply(&mut b, &status("build", "working"), 0.0).is_empty());
        assert_eq!(b.running().len(), 1, "a working record counts as running");
        let out = apply(&mut b, &status("build", "blocked"), 1.0);
        let [RexOut::Status(ch)] = out.as_slice() else { panic!() };
        assert_eq!((ch.state, ch.label.as_str(), ch.app.as_str()), (RexState::Blocked, "api", "cargo"));
        assert_eq!(b.waiting(), 1);
        // A repeated report of the same state: no second card.
        assert!(apply(&mut b, &status("build", "blocked"), 2.0).is_empty());
        // Answered: back to working, the waiting card goes.
        let out = apply(&mut b, &status("build", "working"), 3.0);
        assert!(matches!(out.as_slice(), [RexOut::Status(StatusChange { state: RexState::Idle, .. })]));
        let out = apply(&mut b, &status("build", "error"), 4.0);
        assert!(matches!(out.as_slice(), [RexOut::Status(StatusChange { state: RexState::Error, .. })]));
        // The prompt clears the records.
        let removed = block_event("program_status_removed", r#"{"ids":["build"],"reason":"prompt"}"#);
        assert!(apply(&mut b, &removed, 5.0).is_empty());
        assert!(b.running().is_empty());
    }

    fn status_of(id: &str, state: &str, msg: &str) -> String {
        block_event(
            "program_status_changed",
            &format!(r#"{{"id":"{id}","reason":"report","record":{{"id":"{id}","state":"{state}","app":"claude-code","msg":"{msg}","updated_at":"2026-12-10T10:00:0{}Z"}}}}"#, msg.len() % 10),
        )
    }

    #[test]
    fn sub_agents_never_raise_cards_unless_blocked() {
        let mut b = board();
        assert!(apply(&mut b, &status_of("", "working", "thinking"), 0.0).is_empty());
        // A sub-agent (child of the root) finishes or fails while the main program works.
        assert!(apply(&mut b, &status_of("task1", "done", "sub done"), 1.0).is_empty());
        assert!(apply(&mut b, &status_of("task1/bg", "error", "bg failed"), 2.0).is_empty());
        // A sub-agent waiting for you still needs you.
        let out = apply(&mut b, &status_of("task2", "blocked", "Allow?"), 3.0);
        let [RexOut::Status(ch)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!((ch.state, ch.msg.as_str()), (RexState::Blocked, "Allow?"));
        // The main program's own Done raises the card.
        apply(&mut b, &status_of("task2", "working", "ok"), 4.0);
        let out = apply(&mut b, &status_of("", "done", "all done"), 5.0);
        let [RexOut::Status(ch)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!((ch.state, ch.msg.as_str()), (RexState::Done, "all done"));
        assert!(!ch.seen_key.is_empty() && ch.seen_key.starts_with(B));
        // A cancel (Esc) is reported idle: nothing.
        apply(&mut b, &status_of("", "working", "again"), 6.0);
        assert!(apply(&mut b, &status_of("", "idle", ""), 7.0).is_empty());
    }

    #[test]
    fn running_blocks_carry_state_message_and_progress() {
        let mut b = board();
        apply(&mut b, &status_of("", "working", "Editing main.rs"), 0.0);
        let r = &b.running()[0];
        assert_eq!((r.state, r.msg.as_str(), r.stale), (RexState::Working, "Editing main.rs", false));
        apply(&mut b, &status_of("", "blocked", "Allow edit?"), 1.0);
        assert_eq!(b.running()[0].state, RexState::Blocked);
    }

    #[test]
    fn osc_9_4_progress_stands_in_until_a_real_record() {
        let mut b = board();
        apply(&mut b, &process("winget"), 0.0);
        let p = |state: u8, pr: u8| block_event("progress_report", &format!(r#"{{"state":{state},"progress":{pr}}}"#));
        assert!(apply(&mut b, &p(1, 40), 1.0).is_empty());
        assert_eq!(b.running()[0].progress, Some(40));
        // An error state raises the error card.
        let out = apply(&mut b, &p(2, 40), 2.0);
        assert!(matches!(out.as_slice(), [RexOut::Status(StatusChange { state: RexState::Error, .. })]), "{out:?}");
        assert!(apply(&mut b, &p(0, 0), 3.0).is_empty());
        assert_eq!(b.running()[0].progress, None);
        // A real OSC 7501 record: progress is ignored from then on.
        apply(&mut b, &status("build", "working"), 4.0);
        apply(&mut b, &p(2, 10), 5.0);
        assert_eq!(b.running()[0].progress, None);
        assert_eq!(parse_event_line(&p(9, 1)), None, "unknown state");
        // A real record already there when watching began: 9;4 never stands in.
        let mut b = board();
        let working = StatusRecord { state: RexState::Working, progress: Some(60), ..Default::default() };
        b.seed(S, B, Some("winget".into()), vec![working]);
        assert!(apply(&mut b, &p(2, 10), 1.0).is_empty(), "no Error card from 9;4");
        assert_eq!(b.running()[0].progress, Some(60));
    }

    #[test]
    fn notifications_and_bells_are_rate_limited() {
        let mut b = board();
        let note = block_event("desktop_notification", r#"{"title":"Build\u0007 done","body":"3 warnings"}"#);
        let out = apply(&mut b, &note, 0.0);
        let [RexOut::Notice(n)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!((n.title.as_str(), n.body.as_str(), n.label.as_str(), n.bell), ("Build done", "3 warnings", "api", false));
        assert!(apply(&mut b, &note, 1.0).is_empty(), "within the gap");
        let bell = block_event("bell", "{}");
        assert!(apply(&mut b, &bell, 2.0).is_empty(), "still within the gap");
        assert!(matches!(apply(&mut b, &bell, 3.5).as_slice(), [RexOut::Notice(RexNotice { bell: true, .. })]));
        // The pane selected in Rex still rings: the window may be minimised or
        // behind; the app's foreground check decides.
        b.set_view(S, Some(B.into()));
        assert!(matches!(apply(&mut b, &bell, 10.0).as_slice(), [RexOut::Notice(RexNotice { bell: true, .. })]));
        assert_eq!(parse_event_line(&block_event("desktop_notification", r#"{"title":"","body":""}"#)), None);
    }

    #[test]
    fn windows_name_each_blocks_tab() {
        let view = format!(r#"{{"session_id":"{S}","windows":[{{"window_id":"window:1","layout":{{"split":[{{"block_id":"block:x"}},{{"leaf":{{"block_id":"{B}"}}}}]}}}},{{"window_id":"window:2","focused_block_id":"block:y"}}]}}"#);
        let w = parse_view_windows(&view);
        assert_eq!(w, [("window:1".to_string(), vec!["block:x".to_string(), B.to_string()]), ("window:2".to_string(), vec!["block:y".to_string()])]);
        let mut b = board();
        b.set_windows(S, &w);
        let out = apply(&mut b, &status("", "blocked"), 0.0);
        let [RexOut::Status(ch)] = out.as_slice() else { panic!() };
        assert_eq!(ch.window_id, "window:1");
        // Notices name the tab too (a muted tab's bell stays quiet).
        let out = apply(&mut b, &block_event("bell", "{}"), 10.0);
        let [RexOut::Notice(n)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!(n.window_id, "window:1");
    }

    #[test]
    fn seen_reports_stay_seen() {
        let mut s = SeenSet::default();
        assert!(s.insert("a|x|1") && !s.insert("a|x|1") && !s.insert(""));
        for i in 0..SEEN_MAX + 5 {
            s.insert(&format!("k{i}"));
        }
        assert_eq!(s.len(), SEEN_MAX);
        assert!(!s.contains("a|x|1"), "oldest dropped");
        let back = SeenSet::parse(&format!("{}\nbad\u{7}line\n\n", s.to_text()));
        assert_eq!(back, s);
        let ch = StatusChange { state: RexState::Done, seen_key: "b|r|t".into(), ..Default::default() };
        let mut seen = SeenSet::default();
        assert!(!already_seen(&ch, &seen));
        seen.insert("b|r|t");
        assert!(already_seen(&ch, &seen));
        assert!(!already_seen(&StatusChange { state: RexState::Blocked, ..ch.clone() }, &seen), "blocked always shows");
        assert_eq!(seen_key("b", &StatusRecord::default()), "", "no timestamp: never seen");
    }

    #[test]
    fn closing_a_waiting_block_takes_its_card_away() {
        let mut b = board();
        apply(&mut b, &status("", "blocked"), 0.0);
        let closed = format!(r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"block_closed","payload":{{"block_id":"{B}"}}}}}}}}"#);
        let out = apply(&mut b, &closed, 1.0);
        assert!(matches!(out.as_slice(), [RexOut::Status(StatusChange { state: RexState::Idle, .. })]));
        assert!(b.is_empty());
    }

    #[test]
    fn structure_snapshots_drop_gone_blocks_and_sessions() {
        let mut b = board();
        apply(&mut b, &process("make"), 0.0);
        assert_eq!(b.set_blocks(S, vec![]), Vec::<String>::new());
        assert!(b.running().is_empty());
        let mut b = board();
        b.set_sessions(vec![]);
        assert!(b.is_empty());
        // Non-terminal blocks are not tracked.
        let mut b = RexBoard::new();
        assert!(b.set_blocks(S, vec![BlockInfo { block_id: "block:f".into(), label: String::new(), creator: "com.superlogical.fs".into() }]).is_empty());
        assert_eq!(b.len(), 0);
    }

    #[test]
    fn parses_views_and_clients() {
        let view = r#"{"revision":7,"session_id":"session:a","label":"work","active_window_id":"window:2","windows":[{"window_id":"window:1","focused_block_id":"block:1","layers":[]},{"window_id":"window:2","focused_block_id":"block:2","layers":[]}]}"#;
        assert_eq!(parse_view(view), Some(("session:a".into(), Some("block:2".into()))));
        assert_eq!(parse_view(r#"{"revision":1,"session_id":"session:a","windows":[]}"#), Some(("session:a".into(), None)));
        let clients = r#"{"clients":[{"client_id":"c1","session_ids":["session:b","session:a"]},{"client_id":"c2"},{"client_id":"c3","session_ids":["session:a"]}]}"#;
        assert_eq!(parse_clients(clients), ["session:a", "session:b"]);
        assert_eq!(parse_event_line(r#"{"type":"client_changed","payload":{"client_id":"c1"}}"#), Some(RexMsg::ClientsChanged));
        assert_eq!(parse_event_line(r#"{"type":"client_joined","payload":{"client_id":"c1"}}"#), None);
        let attached = format!(r#"{{"type":"session_event","payload":{{"session_id":"{S}","event":{{"type":"client_connected","payload":{{"client_id":"c1"}}}}}}}}"#);
        assert_eq!(parse_event_line(&attached), Some(RexMsg::ClientsChanged));
    }

    #[test]
    fn a_performed_quick_terminal_toggle_is_news() {
        let ev = |action: &str| format!(r#"{{"type":"client_performed","payload":{{"client_id":"c1","action":"{action}","ok":true}}}}"#);
        assert_eq!(parse_event_line(&ev("client.quick_terminal.toggle")), Some(RexMsg::QuickTerminal));
        assert_eq!(parse_event_line(&ev("client.tab.mute")), None);
        // The action may sit in a nested request.
        let nested = r#"{"type":"client_performed","payload":{"request":{"action":"client.quick_terminal.toggle"}}}"#;
        assert_eq!(parse_event_line(nested), Some(RexMsg::QuickTerminal));
        assert_eq!(parse_event_line(r#"{"type":"client_performed","payload":{}}"#), None);
        let mut b = board();
        assert!(b.apply(RexMsg::QuickTerminal, 0.0).is_empty(), "the app looks at the window");
    }

    fn win(x: f64, y: f64, w: f64, h: f64, floating: bool, title: &str) -> RexWindow {
        RexWindow { x, y, w, h, floating, title: title.into() }
    }

    #[test]
    fn the_quick_terminal_is_a_floating_window_down_from_the_top() {
        // A 1920 × 1080 screen at the origin; the island at its top centre.
        let screen = (0.0, 0.0, 1920.0, 1080.0);
        // Pinned to the top, 40 % tall, full width, floating: down.
        assert!(quick_terminal_down(&[win(0.0, 0.0, 1920.0, 432.0, true, "")], screen));
        // On a Mac, just under the menu bar.
        assert!(quick_terminal_down(&[win(0.0, 33.0, 1920.0, 432.0, true, "")], screen));
        // Narrower but over the centre (where the island is).
        assert!(quick_terminal_down(&[win(480.0, 0.0, 960.0, 500.0, true, "")], screen));
        // A normal Rex window snapped to the top half: not floating.
        assert!(!quick_terminal_down(&[win(0.0, 0.0, 1920.0, 540.0, false, "api — Rex")], screen));
        // Floating but maximised, or away from the top, or off the centre.
        assert!(!quick_terminal_down(&[win(0.0, 0.0, 1920.0, 1080.0, true, "")], screen));
        assert!(!quick_terminal_down(&[win(0.0, 400.0, 1920.0, 400.0, true, "")], screen));
        assert!(!quick_terminal_down(&[win(0.0, 0.0, 600.0, 400.0, true, "")], screen));
        // A small floating popup (a menu, a hover card) at the top.
        assert!(!quick_terminal_down(&[win(900.0, 0.0, 160.0, 60.0, true, "")], screen));
        // Its title says so (a window that does not float).
        assert!(quick_terminal_down(&[win(0.0, 0.0, 1920.0, 432.0, false, "Quick Terminal")], screen));
        // A second display to the right: its own coordinates.
        let right = (1920.0, 0.0, 2560.0, 1440.0);
        assert!(quick_terminal_down(&[win(1920.0, 0.0, 2560.0, 600.0, true, "")], right));
        assert!(!quick_terminal_down(&[win(0.0, 0.0, 1920.0, 432.0, true, "")], right), "another display");
        assert!(!quick_terminal_down(&[], screen));
    }

    #[test]
    fn on_screen_is_the_focused_block_of_shown_sessions() {
        let mut b = board();
        b.set_view(S, Some(B.into()));
        b.set_view("session:other", Some("block:x".into()));
        assert_eq!(b.on_screen(), [B.to_string(), "block:x".to_string()], "clients unknown: every session");
        b.set_attached(vec![S.into()]);
        assert_eq!(b.on_screen(), [B.to_string()]);
        b.set_view(S, None);
        assert!(b.on_screen().is_empty());
    }

    #[test]
    fn a_waiting_block_gone_from_a_snapshot_takes_its_card_away() {
        for how in 0..3 {
            let mut b = board();
            apply(&mut b, &status("", "blocked"), 0.0);
            let out = match how {
                0 => {
                    b.set_blocks(S, vec![]);
                    b.drain()
                }
                1 => {
                    b.set_sessions(vec![]);
                    b.drain()
                }
                _ => {
                    let gone = format!(r#"{{"type":"session_destroyed","payload":{{"session_id":"{S}"}}}}"#);
                    apply(&mut b, &gone, 1.0)
                }
            };
            assert!(matches!(out.as_slice(), [RexOut::Status(StatusChange { state: RexState::Idle, .. })]), "{how}: {out:?}");
            assert!(b.drain().is_empty());
        }
    }
}
