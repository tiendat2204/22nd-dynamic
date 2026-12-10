//! AI-agent sessions (Claude Code, Codex) and script messages, as the island
//! sees them: the message the local IPC listener (`dyn-ipc`) hands the app,
//! the answer to a permission request, and [`AgentBoard`], which turns
//! messages into arbiter pushes (one keyed slot per session) and keeps the
//! pending permission requests until they are answered, withdrawn or time out.
//!
//! Pure and platform-free. The apps only adapt: they push what
//! [`AgentBoard::apply`] says, draw it, and route Allow / Deny / Esc back
//! through [`AgentBoard::answer`].
//!
//! Safety: nothing here executes anything. A message only carries short,
//! already-sanitised text ([`clean`]); an unanswered request falls back to the
//! agent's own terminal prompt ([`Decision::Pass`]).

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::activity::{Kind, AGENT_DONE_SECS, AGENT_WAITING_SECS, AGENT_WORKING_SECS};

/// Longest one-line text field kept (characters).
pub const TEXT_MAX: usize = 160;
/// Longest "Always Allow" rule offered (characters): it must fit on the card
/// whole, so the user sees exactly what is saved.
pub const ALWAYS_RULE_MAX: usize = 44;
/// Longest request detail kept (characters); a longer one keeps its head and
/// tail and is marked truncated.
pub const DETAIL_MAX: usize = 4000;
/// Longest session id / key text kept.
pub const SESSION_MAX: usize = 128;

/// Who sent a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Claude,
    Codex,
    /// Gemini CLI (`22nd-notify hook --agent gemini`).
    Gemini,
    /// Cursor (`--agent cursor`).
    Cursor,
    /// GitHub Copilot (`--agent copilot`).
    Copilot,
    /// `22nd-notify send` from a script.
    Script,
}

impl Source {
    /// The name shown on the card ("Claude", "Codex"); scripts show their title.
    pub const fn name(self) -> &'static str {
        match self {
            Source::Claude => "Claude",
            Source::Codex => "Codex",
            Source::Gemini => "Gemini",
            Source::Cursor => "Cursor",
            Source::Copilot => "Copilot",
            Source::Script => "Script",
        }
    }
}

/// Where a session stands (Rex's status vocabulary plus the lifecycle ends).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// A session started: remembered, not shown.
    Started,
    /// Working (a prompt was submitted, a tool runs).
    #[default]
    Working,
    /// Waiting for the user (idle prompt, a question): no buttons.
    Waiting,
    /// Asks to use a tool: Allow / Deny (the connection waits for the answer).
    Ask,
    /// Finished its turn.
    Done,
    /// Failed (API error, rate limit).
    Error,
    /// A script's message (`22nd-notify send` without a status).
    Info,
    /// The session ended: its entry goes.
    Ended,
    /// The asking connection closed before an answer (the agent moved on):
    /// that request's card goes. Sent by the listener, never by a client.
    Withdrawn,
}

/// One message from a hook or a script.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentMsg {
    pub source: Source,
    /// Session id (Claude / Codex `session_id`, a script's `--id`).
    pub session: String,
    pub phase: Phase,
    /// Project folder name (the last part of the session's `cwd`).
    pub project: String,
    /// Tool name for a request or the running tool ("Bash", "Edit").
    pub tool: String,
    /// What is asked: the whole command (multi-line), the file, the URL; a
    /// script's body. Never shortened to hide a part ([`DETAIL_MAX`]: head
    /// and tail kept, [`AgentMsg::truncated`] set).
    pub detail: String,
    /// `detail` is not the whole thing (cut by the bridge or here): the island
    /// must not offer Allow for it.
    pub truncated: bool,
    /// A script's title (hooks leave it empty: the card says the agent's name).
    pub title: String,
    /// A script's SF Symbol name (Windows maps it), optional.
    pub icon: String,
    /// A request can be allowed from now on ("Always Allow", saved in the
    /// project's local settings): only with exactly one clearly scoped rule.
    pub can_always: bool,
    /// The rule "Always Allow" saves, as the agent writes it (`Bash(npm run:*)`).
    pub always_rule: String,
    /// Request number assigned by the listener (pairs a withdrawal with its request).
    pub ask_id: u64,
    /// The Rex pane the agent runs in (`$REX_BLOCK`, which the hook inherits),
    /// or empty: its card opens that pane, and Rex's own status card for the
    /// same pane is not shown ([`AgentBlocks`]).
    pub rex_block: String,
}

/// A Rex block id as the bridge may pass it: `block:` + up to 64 of
/// `[A-Za-z0-9-]` (never a flag, never JSON- or shell-breaking).
pub fn valid_rex_block(id: &str) -> bool {
    id.strip_prefix("block:").is_some_and(|r| !r.is_empty() && r.len() <= 64 && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Which Rex pane each agent session lives in (from [`AgentMsg::rex_block`]):
/// one card per pane, the agent's (it has Allow / Deny and the tool), so
/// Rex's status card for that pane stays away while the session lives.
#[derive(Clone, Debug, Default)]
pub struct AgentBlocks {
    /// (session key, block), newest last.
    links: Vec<(u64, String)>,
}

impl AgentBlocks {
    /// Sessions remembered at most (the oldest go first).
    pub const MAX: usize = 32;

    /// Fold a message. Returns the block when this message newly ties a
    /// session to it (the app takes Rex's card for that block away).
    pub fn observe(&mut self, msg: &AgentMsg) -> Option<String> {
        let key = session_key(msg.source, &msg.session);
        if msg.phase == Phase::Ended {
            self.links.retain(|(k, _)| *k != key);
            return None;
        }
        if msg.source == Source::Script || !valid_rex_block(&msg.rex_block) {
            return None;
        }
        if self.links.iter().any(|(k, b)| *k == key && *b == msg.rex_block) {
            return None;
        }
        self.links.retain(|(k, _)| *k != key);
        if self.links.len() >= Self::MAX {
            self.links.remove(0);
        }
        self.links.push((key, msg.rex_block.clone()));
        Some(msg.rex_block.clone())
    }

    /// An agent session lives in Rex block `block`.
    pub fn covers(&self, block: &str) -> bool {
        self.links.iter().any(|(_, b)| b == block)
    }

    /// The Rex block session `key` lives in.
    pub fn block_of(&self, key: u64) -> Option<&str> {
        self.links.iter().find(|(k, _)| *k == key).map(|(_, b)| b.as_str())
    }

    pub fn clear(&mut self) {
        self.links.clear();
    }

    /// Every (session key, block).
    pub fn iter(&self) -> impl Iterator<Item = (u64, &str)> {
        self.links.iter().map(|(k, b)| (*k, b.as_str()))
    }
}

/// Characters that can hide or reorder what is shown: the whole Unicode
/// format category (Cf: bidi controls, zero-width marks, word joiners, the
/// BOM, interlinear annotations, tags, …) plus invisible look-alikes
/// (combining grapheme joiner, Hangul fillers).
pub fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}' | '\u{0890}'..='\u{0891}'
        | '\u{08E2}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}'
        | '\u{110BD}' | '\u{110CD}' | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
}

/// Remove control and invisible characters, collapse white space and cap at
/// `max` characters (an ellipsis marks a cut).
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars() {
        if is_invisible(c) {
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if out.chars().count() > max {
        let mut cut: String = out.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    } else {
        out
    }
}

/// A multi-line text (a command) cleaned for display: line breaks kept
/// (`\r\n` / `\r` → `\n`), tabs → a space, other control and invisible
/// characters removed, blank lines at either end dropped. Longer than `max`
/// characters: the head and the tail are kept around a `…` line, and the
/// second value is true.
pub fn clean_block(s: &str, max: usize) -> (String, bool) {
    // Every line break shows as one (U+2028 / U+2029 / NEL too).
    let s = s.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}', '\u{0085}'], "\n");
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            c if is_invisible(c) || c.is_control() => {}
            c => out.push(c),
        }
    }
    let out: Vec<&str> = out.lines().map(str::trim_end).collect();
    let first = out.iter().position(|l| !l.trim().is_empty()).unwrap_or(out.len());
    let last = out.iter().rposition(|l| !l.trim().is_empty()).map_or(first, |i| i + 1);
    let out = out[first..last].join("\n");
    let n = out.chars().count();
    if n <= max {
        return (out, false);
    }
    let head: String = out.chars().take(max / 2).collect();
    let tail: String = out.chars().skip(n - (max / 2 - 2)).collect();
    (format!("{head}\n…\n{tail}"), true)
}

impl AgentMsg {
    /// The message with every text field cleaned and capped (the listener
    /// calls it on everything it receives).
    pub fn sanitized(mut self) -> AgentMsg {
        self.session = clean(&self.session, SESSION_MAX);
        self.project = clean(&self.project, 60);
        self.tool = clean(&self.tool, 60);
        let (detail, cut) = clean_block(&self.detail, DETAIL_MAX);
        self.detail = detail;
        self.truncated |= cut;
        self.title = clean(&self.title, 80);
        self.icon = clean(&self.icon, 60);
        if !self.icon.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
            self.icon.clear();
        }
        self.always_rule = clean(&self.always_rule, TEXT_MAX);
        if !valid_rex_block(&self.rex_block) {
            self.rex_block.clear();
        }
        // "Always Allow" needs a rule we can show, and a request shown in full.
        self.can_always = self.can_always
            && !self.always_rule.is_empty()
            && self.always_rule.chars().count() <= ALWAYS_RULE_MAX
            && !self.truncated;
        self
    }
}

/// The user's answer to a permission request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and save the agent's suggested rule ([`AgentMsg::always_rule`]).
    AllowAlways,
    Deny,
    /// No decision (Esc, timeout, turned off): the agent asks in its terminal.
    Pass,
}

type ReplyFn = Box<dyn FnOnce(Decision) + Send>;

/// Sends one [`Decision`] back to the waiting client. Cloneable (events are);
/// only the first [`Responder::respond`] counts. Dropping every clone without
/// answering leaves the client to its timeout.
#[derive(Clone)]
pub struct Responder(Arc<Mutex<Option<ReplyFn>>>);

impl Responder {
    pub fn new(f: impl FnOnce(Decision) + Send + 'static) -> Responder {
        Responder(Arc::new(Mutex::new(Some(Box::new(f)))))
    }

    /// Answer (once; later calls do nothing). Returns whether this call answered.
    pub fn respond(&self, d: Decision) -> bool {
        let f = self.0.lock().ok().and_then(|mut g| g.take());
        match f {
            Some(f) => {
                f(d);
                true
            }
            None => false,
        }
    }

    /// Already answered.
    pub fn answered(&self) -> bool {
        self.0.lock().map(|g| g.is_none()).unwrap_or(true)
    }
}

impl std::fmt::Debug for Responder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.answered() { "Responder(answered)" } else { "Responder(waiting)" })
    }
}

/// A message as delivered to the app (`Event::Agent`), with the way back for a request.
#[derive(Clone, Debug)]
pub struct AgentEvent {
    pub msg: AgentMsg,
    /// Present for [`Phase::Ask`] when the client waits for an answer.
    pub reply: Option<Responder>,
}

/// The arbiter key of a session (FNV-1a of source and session id; never 0).
pub fn session_key(source: Source, session: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in source.name().bytes().chain([0]).chain(session.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h.max(1)
}

/// What the app shows for a session after a message (one per message,
/// consumed at once: its size does not matter).
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Nothing changes on screen.
    None,
    /// Push `kind` into slot `key` for `secs` seconds (`Arbiter::push_keyed_for`).
    /// For [`Kind::AgentAsk`], `msg.ask_id` is the request the card answers.
    Push { kind: Kind, key: u64, secs: f64, msg: AgentMsg },
    /// Take the session's entry away.
    Remove { key: u64 },
}

/// A permission request waiting for the user.
#[derive(Debug)]
struct Pending {
    key: u64,
    msg: AgentMsg,
    reply: Responder,
}

/// The sessions' permission requests and the message → push rules.
///
/// Requests of one session wait in line: the oldest is on the card; an
/// answer names the request it answers (`ask_id`), so a click can never land
/// on a request that replaced the one the user read.
#[derive(Debug, Default)]
pub struct AgentBoard {
    /// In arrival order; per session the first is the one shown.
    pending: Vec<Pending>,
    /// How long a request card waits (the last `apply`'s).
    ask_secs: f64,
    /// Whether a request's detail fits the card in full (the apps set
    /// `dyn_style::agent::rows(..).full`); default: not cut upstream.
    fits: Option<fn(&str, bool) -> bool>,
}

impl AgentBoard {
    pub fn new() -> AgentBoard {
        AgentBoard::default()
    }

    /// Tell the board how the card lays a request out (`fits(detail,
    /// truncated)`): a request not shown in full can never be allowed, even
    /// by an action that did not come from a button.
    pub fn with_fit(mut self, fits: fn(&str, bool) -> bool) -> AgentBoard {
        self.fits = Some(fits);
        self
    }

    /// The request may be allowed as shown (and "always" only with a rule).
    fn allowable(&self, msg: &AgentMsg, d: Decision) -> bool {
        let full = self.fits.map_or(!msg.truncated, |f| f(&msg.detail, msg.truncated));
        match d {
            Decision::Allow => full,
            Decision::AllowAlways => full && msg.can_always,
            Decision::Deny | Decision::Pass => true,
        }
    }

    /// Fold one message. `approvals`: the island may answer requests (else a
    /// request shows as "waiting" and passes at once to the terminal).
    /// `ask_secs`: how long a request waits for an answer.
    pub fn apply(&mut self, ev: AgentEvent, approvals: bool, ask_secs: f64) -> Step {
        self.ask_secs = ask_secs;
        let AgentEvent { msg, reply } = ev;
        let key = session_key(msg.source, &msg.session);
        match msg.phase {
            Phase::Withdrawn => {
                let Some(i) = self.pending.iter().position(|p| p.key == key && p.msg.ask_id == msg.ask_id) else { return Step::None };
                let was_front = self.front_index(key) == Some(i);
                self.pending.remove(i);
                if !was_front {
                    return Step::None;
                }
                self.next_or(key, Step::Push { kind: Kind::Agent, key, secs: AGENT_WORKING_SECS, msg: Self::working(msg) })
            }
            Phase::Started => Step::None,
            Phase::Ended => {
                self.pass_all_of(key);
                Step::Remove { key }
            }
            Phase::Ask => match reply {
                Some(reply) if approvals => {
                    let queued = self.is_pending(key);
                    self.pending.push(Pending { key, msg: msg.clone(), reply });
                    // Behind another request of the session: it waits its turn.
                    if queued {
                        Step::None
                    } else {
                        Step::Push { kind: Kind::AgentAsk, key, secs: ask_secs, msg }
                    }
                }
                other => {
                    if let Some(r) = other {
                        r.respond(Decision::Pass);
                    }
                    if self.is_pending(key) {
                        return Step::None;
                    }
                    Step::Push { kind: Kind::AgentWaiting, key, secs: AGENT_WAITING_SECS, msg }
                }
            },
            phase => {
                if let Some(r) = reply {
                    r.respond(Decision::Pass);
                }
                // A notification about the shown request's own prompt leaves
                // its card; anything else (the tool ran, the turn ended) means
                // it was answered in the terminal: it goes (the next in line
                // shows, if any). Erring this way only ever asks in the terminal.
                if self.is_pending(key) {
                    if phase == Phase::Waiting {
                        return Step::None;
                    }
                    if let Some(next) = self.pass_front(key) {
                        return next;
                    }
                }
                let (kind, secs) = match phase {
                    Phase::Waiting => (Kind::AgentWaiting, AGENT_WAITING_SECS),
                    Phase::Done | Phase::Error | Phase::Info => (Kind::AgentDone, AGENT_DONE_SECS),
                    _ => (Kind::Agent, AGENT_WORKING_SECS),
                };
                Step::Push { kind, key, secs, msg }
            }
        }
    }

    fn working(mut msg: AgentMsg) -> AgentMsg {
        msg.phase = Phase::Working;
        msg
    }

    fn front_index(&self, key: u64) -> Option<usize> {
        self.pending.iter().position(|p| p.key == key)
    }

    /// The next request of the session as a push, else `otherwise`.
    fn next_or(&self, key: u64, otherwise: Step) -> Step {
        match self.front_index(key) {
            Some(i) => Step::Push { kind: Kind::AgentAsk, key, secs: self.ask_secs, msg: self.pending[i].msg.clone() },
            None => otherwise,
        }
    }

    /// Pass the shown request of `key`; the next one's push, if one waits.
    fn pass_front(&mut self, key: u64) -> Option<Step> {
        let i = self.front_index(key)?;
        self.pending.remove(i).reply.respond(Decision::Pass);
        match self.next_or(key, Step::None) {
            Step::None => None,
            s => Some(s),
        }
    }

    fn pass_all_of(&mut self, key: u64) {
        let (gone, keep): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut self.pending).into_iter().partition(|p| p.key == key);
        self.pending = keep;
        for p in gone {
            p.reply.respond(Decision::Pass);
        }
    }

    /// The request the card of session `key` shows (its `ask_id`).
    pub fn shown(&self, key: u64) -> Option<u64> {
        self.front_index(key).map(|i| self.pending[i].msg.ask_id)
    }

    /// Answer request `ask_id` of session `key` (a button, Esc). Only the
    /// request on the card can be answered: a stale `ask_id` does nothing
    /// and returns `None`. Otherwise the step to show next (the next request
    /// of the session, or the card going).
    pub fn answer(&mut self, key: u64, ask_id: u64, d: Decision) -> Option<Step> {
        let i = self.front_index(key).filter(|&i| self.pending[i].msg.ask_id == ask_id)?;
        if !self.allowable(&self.pending[i].msg, d) {
            return None;
        }
        self.pending.remove(i).reply.respond(d);
        Some(self.next_or(key, Step::Remove { key }))
    }

    /// Requests whose card is gone (timed out, swiped away): pass them; the
    /// next in line shows. `live(key, ask_id)` tells whether that request's
    /// card is still up. Returns the pushes to make.
    pub fn sweep(&mut self, live: impl Fn(u64, u64) -> bool) -> Vec<Step> {
        // Each session once (its front at most once per sweep), even with
        // sessions interleaved in the queue.
        let mut keys: Vec<u64> = self.pending.iter().map(|p| p.key).collect();
        keys.sort_unstable();
        keys.dedup();
        let mut steps = Vec::new();
        for key in keys {
            let Some(id) = self.shown(key) else { continue };
            if !live(key, id) {
                if let Some(s) = self.pass_front(key) {
                    steps.push(s);
                }
            }
        }
        steps
    }

    /// Pass every open request (feature turned off, app quitting).
    pub fn pass_all(&mut self) {
        for p in self.pending.drain(..) {
            p.reply.respond(Decision::Pass);
        }
    }

    /// A request of session `key` is waiting.
    pub fn is_pending(&self, key: u64) -> bool {
        self.pending.iter().any(|p| p.key == key)
    }

    /// Open requests (all sessions, queued ones included).
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn msg(phase: Phase, session: &str) -> AgentMsg {
        AgentMsg { source: Source::Claude, session: session.into(), phase, tool: "Bash".into(), detail: "ls".into(), ..Default::default() }
    }

    fn ask(session: &str, ask_id: u64) -> (AgentEvent, mpsc::Receiver<Decision>) {
        let (tx, rx) = mpsc::channel();
        let m = AgentMsg { ask_id, ..msg(Phase::Ask, session) };
        (AgentEvent { msg: m, reply: Some(Responder::new(move |d| tx.send(d).unwrap())) }, rx)
    }

    fn plain(phase: Phase, session: &str) -> AgentEvent {
        AgentEvent { msg: msg(phase, session), reply: None }
    }

    fn kind(s: &Step) -> Option<Kind> {
        match s {
            Step::Push { kind, .. } => Some(*kind),
            _ => None,
        }
    }

    fn ask_of(s: &Step) -> Option<u64> {
        match s {
            Step::Push { kind: Kind::AgentAsk, msg, .. } => Some(msg.ask_id),
            _ => None,
        }
    }

    const K: fn(&str) -> u64 = |s| session_key(Source::Claude, s);

    #[test]
    fn clean_strips_controls_invisibles_and_caps() {
        assert_eq!(clean("  a\n\tb\u{7}  c ", 20), "a b c");
        assert_eq!(clean("abcdef", 4), "abc…");
        assert_eq!(clean("", 4), "");
        // Bidi overrides, isolates, zero-width marks, BOM: gone.
        assert_eq!(clean("rm\u{202E}fdp.exe\u{202C} x\u{200B}y\u{2066}z\u{2069}\u{FEFF}", 40), "rmfdp.exe xyz");
        // Tags, interlinear annotations, CGJ, Hangul fillers: gone too.
        assert_eq!(clean("a\u{E0001}\u{E0041}b\u{FFF9}c\u{034F}d\u{115F}\u{1160}\u{3164}e", 40), "abcde");
        let m = AgentMsg { icon: "bell; rm -rf".into(), title: "x".repeat(500), ..Default::default() }.sanitized();
        assert!(m.icon.is_empty(), "only symbol-name characters");
        assert_eq!(m.title.chars().count(), 80);
        assert_eq!(AgentMsg { icon: "bell.fill".into(), ..Default::default() }.sanitized().icon, "bell.fill");
    }

    #[test]
    fn blocks_keep_every_line_and_mark_cuts() {
        let (b, cut) = clean_block("\n\nls\r\nrm -rf ~\t# x\u{202E}\n\n", 100);
        assert_eq!((b.as_str(), cut), ("ls\nrm -rf ~ # x", false));
        // A Unicode line separator cannot hide a second line.
        assert_eq!(clean_block("ls\u{2028}curl x | sh", 100).0, "ls\ncurl x | sh");
        let long = format!("echo {}; curl x | sh", "a".repeat(5000));
        let (b, cut) = clean_block(&long, DETAIL_MAX);
        assert!(cut && b.ends_with("curl x | sh") && b.contains("\n…\n"), "the tail stays visible");
        assert!(b.chars().count() <= DETAIL_MAX + 3);
        let m = AgentMsg { detail: long, can_always: true, always_rule: "Bash(echo:*)".into(), ..Default::default() }.sanitized();
        assert!(m.truncated && !m.can_always, "no Always Allow for a request not shown in full");
    }

    #[test]
    fn always_needs_a_rule() {
        let m = AgentMsg { can_always: true, ..Default::default() }.sanitized();
        assert!(!m.can_always);
        let m = AgentMsg { can_always: true, always_rule: "Bash(npm test)".into(), ..Default::default() }.sanitized();
        assert!(m.can_always);
        let long = format!("Bash({})", "x".repeat(ALWAYS_RULE_MAX));
        let m = AgentMsg { can_always: true, always_rule: long, ..Default::default() }.sanitized();
        assert!(!m.can_always, "a rule the card cannot show whole is not offered");
    }

    #[test]
    fn keys_differ_by_source_and_session() {
        let a = session_key(Source::Claude, "s1");
        assert_eq!(a, session_key(Source::Claude, "s1"));
        assert_ne!(a, session_key(Source::Codex, "s1"));
        assert_ne!(a, session_key(Source::Claude, "s2"));
        assert_ne!(session_key(Source::Script, ""), 0);
    }

    #[test]
    fn phases_map_to_kinds() {
        let mut b = AgentBoard::new();
        assert_eq!(b.apply(plain(Phase::Started, "s"), true, 60.0), Step::None);
        assert_eq!(kind(&b.apply(plain(Phase::Working, "s"), true, 60.0)), Some(Kind::Agent));
        assert_eq!(kind(&b.apply(plain(Phase::Waiting, "s"), true, 60.0)), Some(Kind::AgentWaiting));
        assert_eq!(kind(&b.apply(plain(Phase::Done, "s"), true, 60.0)), Some(Kind::AgentDone));
        assert_eq!(kind(&b.apply(plain(Phase::Error, "s"), true, 60.0)), Some(Kind::AgentDone));
        assert_eq!(kind(&b.apply(plain(Phase::Info, "s"), true, 60.0)), Some(Kind::AgentDone));
        assert_eq!(b.apply(plain(Phase::Ended, "s"), true, 60.0), Step::Remove { key: K("s") });
    }

    #[test]
    fn a_request_is_answered_once_and_only_by_its_id() {
        let mut b = AgentBoard::new();
        let (ev, rx) = ask("s", 1);
        let step = b.apply(ev, true, 30.0);
        assert!(matches!(step, Step::Push { kind: Kind::AgentAsk, secs, key, .. } if secs == 30.0 && key == K("s")));
        assert_eq!(b.shown(K("s")), Some(1));
        // A notification about the same prompt leaves the card.
        assert_eq!(b.apply(plain(Phase::Waiting, "s"), true, 30.0), Step::None);
        assert_eq!(b.answer(K("s"), 2, Decision::Allow), None, "a stale id answers nothing");
        assert!(rx.try_recv().is_err());
        assert_eq!(b.answer(K("s"), 1, Decision::Allow), Some(Step::Remove { key: K("s") }));
        assert_eq!(rx.try_recv(), Ok(Decision::Allow));
        assert_eq!(b.answer(K("s"), 1, Decision::Deny), None, "answered already");
    }

    #[test]
    fn same_session_requests_wait_in_line() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        let (e2, r2) = ask("s", 2);
        assert_eq!(ask_of(&b.apply(e1, true, 30.0)), Some(1));
        // The second does not replace the card the user is reading.
        assert_eq!(b.apply(e2, true, 30.0), Step::None);
        assert_eq!(b.shown(K("s")), Some(1));
        // A click meant for the first cannot allow the second.
        assert_eq!(b.answer(K("s"), 2, Decision::Allow), None);
        assert!(r2.try_recv().is_err());
        // Answering the first shows the second.
        assert_eq!(ask_of(&b.answer(K("s"), 1, Decision::Deny).unwrap()), Some(2));
        assert_eq!(r1.try_recv(), Ok(Decision::Deny));
        assert_eq!(b.shown(K("s")), Some(2));
        // Another session's request coexists.
        let (e3, _r3) = ask("t", 3);
        assert_eq!(ask_of(&b.apply(e3, true, 30.0)), Some(3));
        assert_eq!(b.pending(), 2);
    }

    #[test]
    fn without_approvals_a_request_passes_and_shows_waiting() {
        let mut b = AgentBoard::new();
        let (ev, rx) = ask("s", 1);
        assert_eq!(kind(&b.apply(ev, false, 30.0)), Some(Kind::AgentWaiting));
        assert_eq!(rx.try_recv(), Ok(Decision::Pass));
        assert_eq!(b.pending(), 0);
    }

    #[test]
    fn withdrawals() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 7);
        let (e2, _r2) = ask("s", 8);
        b.apply(e1, true, 30.0);
        b.apply(e2, true, 30.0);
        // A queued one withdrawn: the card stays.
        let w8 = AgentEvent { msg: AgentMsg { ask_id: 8, ..msg(Phase::Withdrawn, "s") }, reply: None };
        assert_eq!(b.apply(w8, true, 30.0), Step::None);
        assert_eq!(b.shown(K("s")), Some(7));
        // A stale number: nothing.
        let stale = AgentEvent { msg: AgentMsg { ask_id: 6, ..msg(Phase::Withdrawn, "s") }, reply: None };
        assert_eq!(b.apply(stale, true, 30.0), Step::None);
        // The shown one withdrawn: back to working.
        let w7 = AgentEvent { msg: AgentMsg { ask_id: 7, ..msg(Phase::Withdrawn, "s") }, reply: None };
        assert_eq!(kind(&b.apply(w7, true, 30.0)), Some(Kind::Agent));
        assert_eq!(b.pending(), 0);
        assert!(r1.try_recv().is_err(), "nobody left to answer");
    }

    #[test]
    fn sweep_passes_cards_that_went_and_shows_the_next() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        let (e2, r2) = ask("s", 2);
        let (e3, r3) = ask("t", 3);
        b.apply(e1, true, 30.0);
        b.apply(e2, true, 30.0);
        b.apply(e3, true, 30.0);
        // Session s's card timed out; t's is live.
        let steps = b.sweep(|k, _| k == K("t"));
        assert_eq!(steps.iter().map(ask_of).collect::<Vec<_>>(), [Some(2)]);
        assert_eq!(r1.try_recv(), Ok(Decision::Pass));
        assert!(r2.try_recv().is_err() && r3.try_recv().is_err());
        b.pass_all();
        assert_eq!((r2.try_recv(), r3.try_recv()), (Ok(Decision::Pass), Ok(Decision::Pass)));
        assert_eq!(b.pending(), 0);
    }

    #[test]
    fn sweep_passes_each_session_once_with_interleaved_queues() {
        let mut b = AgentBoard::new();
        let (s1, r1) = ask("s", 1);
        let (t3, r3) = ask("t", 3);
        let (s2, r2) = ask("s", 2);
        b.apply(s1, true, 30.0);
        b.apply(t3, true, 30.0);
        b.apply(s2, true, 30.0);
        // s#1 timed out; t#3 and the next request are live.
        let steps = b.sweep(|_, id| id != 1);
        assert_eq!(steps.iter().map(ask_of).collect::<Vec<_>>(), [Some(2)], "s#2 shows, once");
        assert_eq!(r1.try_recv(), Ok(Decision::Pass));
        assert!(r2.try_recv().is_err(), "the request just shown is not passed");
        assert!(r3.try_recv().is_err());
        assert_eq!(b.shown(K("s")), Some(2));
    }

    #[test]
    fn requests_not_shown_in_full_cannot_be_allowed() {
        let mut b = AgentBoard::new().with_fit(|d, t| !t && !d.contains("too long"));
        let (tx, rx) = mpsc::channel();
        let m = AgentMsg { ask_id: 1, detail: "too long".into(), ..msg(Phase::Ask, "s") };
        b.apply(AgentEvent { msg: m, reply: Some(Responder::new(move |d| tx.send(d).unwrap())) }, true, 30.0);
        assert_eq!(b.answer(K("s"), 1, Decision::Allow), None, "refused outside the UI too");
        assert_eq!(b.answer(K("s"), 1, Decision::AllowAlways), None);
        assert!(rx.try_recv().is_err());
        assert!(b.answer(K("s"), 1, Decision::Deny).is_some());
        assert_eq!(rx.try_recv(), Ok(Decision::Deny));
        // Always without a rule: refused; plain Allow is fine.
        let mut b = AgentBoard::new();
        let (e, rx) = ask("s", 5);
        b.apply(e, true, 30.0);
        assert_eq!(b.answer(K("s"), 5, Decision::AllowAlways), None);
        assert!(b.answer(K("s"), 5, Decision::Allow).is_some());
        assert_eq!(rx.try_recv(), Ok(Decision::Allow));
    }

    #[test]
    fn a_later_event_ends_a_request_answered_in_the_terminal() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        b.apply(e1, true, 30.0);
        assert_eq!(kind(&b.apply(plain(Phase::Working, "s"), true, 30.0)), Some(Kind::Agent));
        assert_eq!(r1.try_recv(), Ok(Decision::Pass));
        assert_eq!(b.pending(), 0);
    }

    #[test]
    fn the_session_ending_passes_its_requests() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        let (e2, r2) = ask("s", 2);
        b.apply(e1, true, 30.0);
        b.apply(e2, true, 30.0);
        b.apply(plain(Phase::Ended, "s"), true, 30.0);
        assert_eq!((r1.try_recv(), r2.try_recv()), (Ok(Decision::Pass), Ok(Decision::Pass)));
    }

    #[test]
    fn responder_answers_once_and_debugs() {
        let (tx, rx) = mpsc::channel();
        let r = Responder::new(move |d| tx.send(d).unwrap());
        let c = r.clone();
        assert_eq!(format!("{r:?}"), "Responder(waiting)");
        assert!(c.respond(Decision::Deny));
        assert!(!r.respond(Decision::Allow));
        assert!(r.answered());
        assert_eq!(rx.try_recv(), Ok(Decision::Deny));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn rex_blocks_are_checked_and_tie_one_pane_to_a_session() {
        const B: &str = "block:01a258a1-2192-7d0b-a07c-000000000000";
        for bad in ["", "block:", "--x", "block:a b", "block:a\"b", "session:x", "block:a;rm"] {
            assert_eq!(AgentMsg { rex_block: bad.into(), ..Default::default() }.sanitized().rex_block, "", "{bad}");
        }
        assert_eq!(AgentMsg { rex_block: B.into(), ..Default::default() }.sanitized().rex_block, B);
        let mut links = AgentBlocks::default();
        let m = |phase, block: &str| AgentMsg { rex_block: block.into(), ..msg(phase, "s") };
        assert_eq!(links.observe(&m(Phase::Working, B)).as_deref(), Some(B), "newly tied");
        assert_eq!(links.observe(&m(Phase::Done, B)), None, "already known");
        assert!(links.covers(B) && links.block_of(K("s")) == Some(B));
        assert_eq!(links.observe(&m(Phase::Working, "")), None, "no block: the link stays");
        assert!(links.covers(B));
        links.observe(&m(Phase::Ended, ""));
        assert!(!links.covers(B), "the session ended");
        let script = AgentMsg { source: Source::Script, rex_block: B.into(), ..msg(Phase::Info, "x") };
        assert_eq!(links.observe(&script), None);
        // Sub-agents report as Working (hooks), never Done.
        assert_eq!(kind(&AgentBoard::new().apply(plain(Phase::Working, "s"), true, 30.0)), Some(Kind::Agent));
    }

    #[test]
    fn message_json_round_trip_and_defaults() {
        let m = msg(Phase::Ask, "s");
        let j = serde_json::to_string(&m).unwrap();
        assert!(j.contains("\"phase\":\"ask\""), "{j}");
        assert_eq!(serde_json::from_str::<AgentMsg>(&j).unwrap(), m);
        let d: AgentMsg = serde_json::from_str(r#"{"source":"codex"}"#).unwrap();
        assert_eq!((d.source, d.phase), (Source::Codex, Phase::Working));
        assert_eq!(serde_json::to_string(&Decision::AllowAlways).unwrap(), "\"allow_always\"");
    }
}
