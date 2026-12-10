//! AI-agent sessions and script messages (`agents.enabled`): the local
//! listener (`dyn_ipc::server`), the session board (`dyn_core::agent`) and
//! the activities they show. The rules live in the shared crates; this only
//! adapts them to the macOS island.
//!
//! - working: the tool's mark and "Claude · project" on the pill (the bubble
//!   beside media);
//! - a permission request: the ask card with the whole command and Allow /
//!   Deny (+ Always Allow), until answered, swiped away / Esc (the terminal
//!   asks) or timed out. Answers name the request they answer (`ask_id`);
//!   a second request of the session waits its turn;
//! - waiting for the user: the Blocked card, then the pill;
//! - done / error / a script's message: the brief completion card or bubble.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use dyn_core::activity::Kind;
use dyn_core::agent::{AgentBoard, AgentEvent, AgentMsg, Decision, Step};
use dyn_style::agent as tok;

use crate::island::{Activity, AgentAsk};

#[derive(Default)]
struct State {
    listener: Option<dyn_ipc::server::Listener>,
    /// The wait told to asking clients (`agents.timeout_s`).
    wait: Option<dyn_ipc::server::WaitSecs>,
    board: AgentBoard,
    /// The listener could not start (shown in the Studio).
    error: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        // A request the card cannot show in full can never be allowed.
        board: AgentBoard::new().with_fit(|d, t| tok::rows(d, t).full),
        ..Default::default()
    });
}

/// Start or stop the listener for the settings (launch and every change).
/// It also carries the Developer shell snippets' "command finished" reports
/// (`22nd-notify command-done`), so it runs while either feature is on.
pub fn apply(cfg: &crate::settings::Config) {
    let on = cfg.agents.enabled || cfg.developer.long_commands;
    let secs = cfg.agents.timeout_secs() as u64;
    let running = STATE.with(|s| {
        let s = s.borrow();
        if let Some(w) = &s.wait {
            w.store(secs, Ordering::SeqCst);
        }
        s.listener.is_some()
    });
    if on && !running {
        let handler: dyn_ipc::server::Handler = Arc::new(|i: dyn_ipc::server::Incoming| {
            dispatch2::DispatchQueue::main().exec_async(move || match i {
                dyn_ipc::server::Incoming::Agent(ev) => on_event(ev),
                dyn_ipc::server::Incoming::Command(c) => crate::dev::on_dev(dyn_core::dev::DevEvent::CommandDone(c)),
                dyn_ipc::server::Incoming::Schedule(op) => crate::dev::on_schedule(op),
            });
        });
        let wait: dyn_ipc::server::WaitSecs = Arc::new(AtomicU64::new(secs));
        let started = dyn_ipc::Endpoint::default_for_user()
            .ok_or_else(|| "no home folder".to_string())
            .and_then(|ep| dyn_ipc::server::listen(ep, handler, wait.clone()).map_err(|e| e.to_string()));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            match started {
                Ok(l) => {
                    s.listener = Some(l);
                    s.wait = Some(wait);
                    s.error = None;
                }
                Err(e) => {
                    eprintln!("22nd Dynamic: agents listener: {e}");
                    s.error = Some(e);
                }
            }
        });
    } else if !on && running {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.listener = None;
            s.wait = None;
        });
    }
    if !cfg.agents.enabled {
        STATE.with(|s| s.borrow_mut().board.pass_all());
        crate::dev_page::clear_agents();
    }
    if !on {
        STATE.with(|s| s.borrow_mut().error = None);
    }
}

/// Why the listener is not running, if it failed.
pub fn listener_error() -> Option<String> {
    STATE.with(|s| s.borrow().error.clone())
}

/// A message from a hook or a script (main thread).
pub fn on_event(ev: AgentEvent) {
    let (enabled, approvals, secs) = crate::settings::read(|c| (c.agents.enabled, c.agents.approvals, c.agents.timeout_secs()));
    if !enabled {
        if let Some(r) = ev.reply {
            r.respond(Decision::Pass);
        }
        return;
    }
    crate::dev_page::on_agent(&ev.msg);
    // A session in a Rex pane: one card per pane, the agent's.
    crate::dev::on_agent(&ev.msg);
    let step = STATE.with(|s| s.borrow_mut().board.apply(ev, approvals, secs));
    show(step);
}

fn show(step: Step) {
    match step {
        Step::None => {}
        Step::Remove { key } => crate::controller::remove_agent(key),
        Step::Push { kind, key, secs, msg } => {
            crate::controller::show_agent(kind, key, activity(kind, key, &msg), secs);
        }
    }
}

/// The island's view of a message.
fn activity(kind: Kind, key: u64, msg: &AgentMsg) -> Activity {
    let logos = crate::settings::read(|c| c.agents.brand_logos);
    let status = tok::status(msg.phase);
    let (r, g, b, _) = status.tint();
    let detail = tok::subtitle(msg).unwrap_or_else(|k| crate::settings::t(k).to_owned());
    let icon = tok::glyph(msg, logos).to_string();
    // Its card / pill opens the Rex pane the session works in (`$REX_BLOCK`).
    let click = crate::dev::agent_click(key);
    let a = match kind {
        // The pill: mark and "Claude · project" (no status: not a card).
        Kind::Agent => Activity { icon, text: tok::title(msg), tint: (r, g, b), effect: Some(status.effect()), ..Default::default() },
        Kind::AgentAsk => {
            let rows = tok::rows(&msg.detail, msg.truncated);
            Activity {
                icon,
                text: tok::ask_title(msg),
                tint: (r, g, b),
                status: Some(status),
                detail: Some(msg.detail.clone()),
                ask: Some(AgentAsk {
                    key,
                    ask_id: msg.ask_id,
                    full: rows.full,
                    rows: rows.lines,
                    always_rule: (msg.can_always && rows.full).then(|| msg.always_rule.clone()),
                }),
                ..Default::default()
            }
        }
        // Cards show one line of detail (the pill / card never asks anything).
        _ => Activity {
            icon,
            text: tok::title(msg),
            tint: (r, g, b),
            status: Some(status),
            detail: Some(detail.lines().next().unwrap_or("").to_string()),
            // The time it came trails the card (as Windows).
            timed: true,
            ..Default::default()
        },
    };
    Activity { click, ..a }
}

/// An island action of ours (`agent-allow:<key>:<ask_id>`, …,
/// `agent-dismiss:<key>:<ask_id>`). Returns whether it was one.
pub fn action(name: &str) -> bool {
    if !name.starts_with("agent-") {
        return false;
    }
    if let Some((d, key, ask_id)) = tok::parse_action(name) {
        answer(key, ask_id, d);
    }
    true
}

/// Answer request `ask_id` of session `key` (only if it is the one on the
/// card); the card goes, or the session's next request takes it.
pub fn answer(key: u64, ask_id: u64, d: Decision) {
    let step = STATE.with(|s| s.borrow_mut().board.answer(key, ask_id, d));
    let Some(step) = step else { return };
    // The hotkey may have lent the island the keyboard for this card.
    crate::input::give_back_keyboard();
    if matches!(step, Step::Remove { .. }) {
        // No request of the session waits any more: the Dev tab stops
        // showing it as waiting (and its badge goes).
        crate::dev_page::on_answered(key);
    }
    match step {
        // The card goes; the agent's next event shows the session again.
        Step::Remove { key } if crate::controller::agent_ask_live(key, ask_id) => crate::controller::remove_agent(key),
        Step::Remove { .. } => {}
        s => show(s),
    }
}

/// Pass requests whose card went (timed out, swiped away); the next request
/// of the session shows. Cheap; called after every refresh.
pub fn sweep() {
    if STATE.with(|s| s.borrow().board.pending()) == 0 {
        return;
    }
    // The arbiter lives in the controller's state (a separate cell).
    let steps = STATE.with(|s| s.borrow_mut().board.sweep(crate::controller::agent_ask_live));
    for s in steps {
        show(s);
    }
}

/// `--demo-agent`: Claude asks to run a multi-line command (the ask card).
/// Built locally: no listener, nothing waits for the answer.
pub fn demo() {
    let msg = AgentMsg {
        source: dyn_core::agent::Source::Claude,
        session: "demo".into(),
        phase: dyn_core::agent::Phase::Ask,
        project: "website".into(),
        tool: "Bash".into(),
        detail: "pnpm install\npnpm build && pnpm test --run".into(),
        can_always: true,
        always_rule: "Bash(pnpm build:*)".into(),
        ask_id: 1,
        ..Default::default()
    };
    let key = dyn_core::agent::session_key(msg.source, &msg.session);
    crate::controller::show_agent(Kind::AgentAsk, key, activity(Kind::AgentAsk, key, &msg), 600.0);
}

/// The bridge binary installed next to the app (`Contents/MacOS/22nd-notify`).
pub fn bridge_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join("22nd-notify");
    p.is_file().then_some(p)
}
