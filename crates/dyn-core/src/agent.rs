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

/// Longest text field kept (characters).
pub const TEXT_MAX: usize = 160;
/// Longest session id / key text kept.
pub const SESSION_MAX: usize = 128;

/// Who sent a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Claude,
    Codex,
    /// `22nd-notify send` from a script.
    Script,
}

impl Source {
    /// The name shown on the card ("Claude", "Codex"); scripts show their title.
    pub const fn name(self) -> &'static str {
        match self {
            Source::Claude => "Claude",
            Source::Codex => "Codex",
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
    /// Short summary: the command, the file, the URL; a script's body.
    pub detail: String,
    /// A script's title (hooks leave it empty: the card says the agent's name).
    pub title: String,
    /// A script's SF Symbol name (Windows maps it), optional.
    pub icon: String,
    /// A request can be allowed for the rest of the session ("Always allow").
    pub can_always: bool,
    /// Request number assigned by the listener (pairs a withdrawal with its request).
    pub ask_id: u64,
}

/// Remove control characters, collapse white space and cap at `max` characters
/// (an ellipsis marks a cut).
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars() {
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

impl AgentMsg {
    /// The message with every text field cleaned and capped (the listener
    /// calls it on everything it receives).
    pub fn sanitized(mut self) -> AgentMsg {
        self.session = clean(&self.session, SESSION_MAX);
        self.project = clean(&self.project, 60);
        self.tool = clean(&self.tool, 60);
        self.detail = clean(&self.detail, TEXT_MAX);
        self.title = clean(&self.title, 80);
        self.icon = clean(&self.icon, 60);
        if !self.icon.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
            self.icon.clear();
        }
        self
    }
}

/// The user's answer to a permission request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and the same request for the rest of the session.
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

/// What the app shows for a session after a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Nothing changes on screen.
    None,
    /// Push `kind` into slot `key` for `secs` seconds (`Arbiter::push_keyed_for`).
    Push { kind: Kind, key: u64, secs: f64, msg: AgentMsg },
    /// Take the session's entry away.
    Remove { key: u64 },
}

/// A permission request waiting for the user.
#[derive(Debug)]
struct Pending {
    key: u64,
    ask_id: u64,
    reply: Responder,
}

/// The sessions' pending permission requests and the message → push rules.
#[derive(Debug, Default)]
pub struct AgentBoard {
    pending: Vec<Pending>,
}

impl AgentBoard {
    pub fn new() -> AgentBoard {
        AgentBoard::default()
    }

    /// Fold one message. `approvals`: the island may answer requests (else a
    /// request shows as "waiting" and passes at once to the terminal).
    /// `ask_secs`: how long a request waits for an answer.
    pub fn apply(&mut self, ev: AgentEvent, approvals: bool, ask_secs: f64) -> Step {
        let AgentEvent { msg, reply } = ev;
        let key = session_key(msg.source, &msg.session);
        match msg.phase {
            Phase::Withdrawn => {
                let i = self.pending.iter().position(|p| p.key == key && p.ask_id == msg.ask_id);
                match i {
                    Some(i) => {
                        self.pending.remove(i);
                        Step::Push { kind: Kind::Agent, key, secs: AGENT_WORKING_SECS, msg: Self::working(msg) }
                    }
                    None => Step::None,
                }
            }
            Phase::Started => Step::None,
            Phase::Ended => {
                self.pass(key);
                Step::Remove { key }
            }
            Phase::Ask => {
                // A newer request of the same session replaces the older (that one asks in the terminal).
                self.pass(key);
                match reply {
                    Some(reply) if approvals => {
                        self.pending.push(Pending { key, ask_id: msg.ask_id, reply });
                        Step::Push { kind: Kind::AgentAsk, key, secs: ask_secs, msg }
                    }
                    other => {
                        if let Some(r) = other {
                            r.respond(Decision::Pass);
                        }
                        Step::Push { kind: Kind::AgentWaiting, key, secs: AGENT_WAITING_SECS, msg }
                    }
                }
            }
            phase => {
                if let Some(r) = reply {
                    r.respond(Decision::Pass);
                }
                // A notification about the open request's own prompt leaves
                // its card; anything else (the tool ran, the turn ended) means
                // it was answered in the terminal: the card goes.
                if self.is_pending(key) {
                    if phase == Phase::Waiting {
                        return Step::None;
                    }
                    self.pass(key);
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

    /// Answer the request of session `key` (a button, Esc). Returns whether
    /// one was waiting.
    pub fn answer(&mut self, key: u64, d: Decision) -> bool {
        match self.pending.iter().position(|p| p.key == key) {
            Some(i) => {
                self.pending.remove(i).reply.respond(d);
                true
            }
            None => false,
        }
    }

    /// The session's request goes unanswered: the agent asks in its terminal.
    fn pass(&mut self, key: u64) {
        self.answer(key, Decision::Pass);
    }

    /// Requests whose card is gone (timed out, swiped away): pass them.
    /// `live(key)` tells whether the session's request card is still shown.
    /// Returns how many were passed.
    pub fn sweep(&mut self, live: impl Fn(u64) -> bool) -> usize {
        let gone: Vec<u64> = self.pending.iter().filter(|p| !live(p.key)).map(|p| p.key).collect();
        for k in &gone {
            self.pass(*k);
        }
        gone.len()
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

    /// Open requests.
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

    #[test]
    fn clean_strips_controls_and_caps() {
        assert_eq!(clean("  a\n\tb\u{7}  c ", 20), "a b c");
        assert_eq!(clean("abcdef", 4), "abc…");
        assert_eq!(clean("", 4), "");
        let m = AgentMsg { icon: "bell; rm -rf".into(), detail: "x".repeat(500), ..Default::default() }.sanitized();
        assert!(m.icon.is_empty(), "only symbol-name characters");
        assert_eq!(m.detail.chars().count(), TEXT_MAX);
        assert_eq!(AgentMsg { icon: "bell.fill".into(), ..Default::default() }.sanitized().icon, "bell.fill");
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
        let key = session_key(Source::Claude, "s");
        assert_eq!(b.apply(plain(Phase::Ended, "s"), true, 60.0), Step::Remove { key });
    }

    #[test]
    fn a_request_waits_and_is_answered_once() {
        let mut b = AgentBoard::new();
        let (ev, rx) = ask("s", 1);
        let step = b.apply(ev, true, 30.0);
        let key = session_key(Source::Claude, "s");
        assert!(matches!(step, Step::Push { kind: Kind::AgentAsk, secs, key: k, .. } if secs == 30.0 && k == key));
        assert!(b.is_pending(key));
        // A notification about the same prompt leaves the card.
        assert_eq!(b.apply(plain(Phase::Waiting, "s"), true, 30.0), Step::None);
        assert!(b.answer(key, Decision::Allow));
        assert_eq!(rx.try_recv(), Ok(Decision::Allow));
        assert!(!b.answer(key, Decision::Deny), "answered already");
        assert!(rx.try_recv().is_err());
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
    fn a_newer_request_passes_the_older_one() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        let (e2, r2) = ask("s", 2);
        b.apply(e1, true, 30.0);
        b.apply(e2, true, 30.0);
        assert_eq!(r1.try_recv(), Ok(Decision::Pass));
        assert!(r2.try_recv().is_err());
        assert_eq!(b.pending(), 1);
        // Another session's request coexists.
        let (e3, _r3) = ask("t", 3);
        b.apply(e3, true, 30.0);
        assert_eq!(b.pending(), 2);
    }

    #[test]
    fn a_withdrawn_request_goes_back_to_working() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 7);
        b.apply(e1, true, 30.0);
        // A withdrawal for another request number is stale.
        let stale = AgentEvent { msg: AgentMsg { ask_id: 6, ..msg(Phase::Withdrawn, "s") }, reply: None };
        assert_eq!(b.apply(stale, true, 30.0), Step::None);
        let w = AgentEvent { msg: AgentMsg { ask_id: 7, ..msg(Phase::Withdrawn, "s") }, reply: None };
        assert_eq!(kind(&b.apply(w, true, 30.0)), Some(Kind::Agent));
        assert_eq!(b.pending(), 0);
        assert!(r1.try_recv().is_err(), "nobody left to answer");
    }

    #[test]
    fn sweep_passes_requests_whose_card_went() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        let (e2, r2) = ask("t", 2);
        b.apply(e1, true, 30.0);
        b.apply(e2, true, 30.0);
        let live = session_key(Source::Claude, "t");
        assert_eq!(b.sweep(|k| k == live), 1);
        assert_eq!(r1.try_recv(), Ok(Decision::Pass));
        assert!(r2.try_recv().is_err());
        b.pass_all();
        assert_eq!(r2.try_recv(), Ok(Decision::Pass));
        assert_eq!(b.pending(), 0);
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
    fn the_session_ending_passes_its_request() {
        let mut b = AgentBoard::new();
        let (e1, r1) = ask("s", 1);
        b.apply(e1, true, 30.0);
        b.apply(plain(Phase::Ended, "s"), true, 30.0);
        assert_eq!(r1.try_recv(), Ok(Decision::Pass));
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
