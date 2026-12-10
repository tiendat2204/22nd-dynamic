//! The island's Dev page on Windows: agents, Rex commands running, dev
//! server ports and recent commands in one list — the model half of
//! `app/src/dev_page.rs` (`dyn_style::dev_page` holds the model, the wording
//! and the layout; the island draws it, `island/dev_page_view.rs`).
//!
//! Nothing here polls: `crate::dev` and the controller's agent events call
//! the `on_…` hooks. While the page is on screen and something shows a
//! clock (elapsed, "4m ago"), the island re-reads it once a second; off
//! screen, nothing runs.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use dyn_core::agent::AgentMsg;
use dyn_core::dev::CommandEvent;
use dyn_core::peek::Progress;
use dyn_core::rex::RunningBlock;
use dyn_core::rex_ports::PortCard;
use dyn_rex::action::DevAction;
use dyn_settings::Language;
use dyn_style::dev_page::{self as tok, Board, Click, Section};

thread_local! {
    static BOARD: RefCell<Board> = RefCell::new(Board::default());
    /// `demo-dev`: the fake board stays (live events are ignored).
    static DEMO: Cell<bool> = const { Cell::new(false) };
    /// A one-second text refresh is queued.
    static TICKING: Cell<bool> = const { Cell::new(false) };
    static EPOCH: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn now() -> f64 {
    EPOCH.with(|e| {
        let t = e.get().unwrap_or_else(Instant::now);
        e.set(Some(t));
        t.elapsed().as_secs_f64()
    })
}

/// Apply `f` to the board; when it changed, the island redraws the page
/// (and refits it, and the tab's badge).
fn update(f: impl FnOnce(&mut Board, f64) -> bool) {
    if DEMO.with(Cell::get) {
        return;
    }
    if BOARD.with(|b| f(&mut b.borrow_mut(), now())) {
        crate::controller::dev_page_changed();
    }
}

/// An agent message (`agents.enabled`).
pub fn on_agent(msg: &AgentMsg) {
    let msg = msg.clone().sanitized();
    update(|b, now| b.on_agent(&msg, now));
}

/// Session `key`'s last waiting request was answered on the island.
pub fn on_answered(key: u64) {
    update(|b, now| b.answered(key, now));
}

/// Agents turned off.
pub fn clear_agents() {
    update(|b, _| b.clear_agents());
}

/// The Rex blocks running now (ignored commands left out).
pub fn on_running(blocks: &[&RunningBlock]) {
    let blocks: Vec<RunningBlock> = blocks.iter().map(|b| (*b).clone()).collect();
    update(|b, now| b.set_running(&blocks, now));
}

/// The output peek read a block's progress.
pub fn on_progress(block: &str, progress: Option<Progress>) {
    update(|b, _| b.set_progress(block, progress));
}

pub fn on_port_opened(card: &PortCard) {
    let card = card.clone();
    update(|b, _| b.port_opened(card));
}

pub fn on_port_closed(block: &str, port: u16) {
    update(|b, _| b.port_closed(block, port));
}

pub fn clear_ports() {
    update(|b, _| b.clear_ports());
}

pub fn clear_rex() {
    update(|b, _| b.clear_rex());
}

/// A finished command (admitted, merged); `click` as on its card. Its row
/// id, to add the first error later.
pub fn on_command_done(ev: &CommandEvent, click: Option<&DevAction>) -> Option<u64> {
    if DEMO.with(Cell::get) {
        return None;
    }
    let id = BOARD.with(|b| b.borrow_mut().command_done(ev, click.map(DevAction::encode), now()));
    if id.is_some() {
        crate::controller::dev_page_changed();
    }
    id
}

/// A failed command's first error (and the click opening its file).
pub fn on_first_error(id: u64, line: &str, click: Option<&DevAction>) {
    let click = click.map(DevAction::encode);
    update(|b, _| b.set_error(id, line, click));
}

/// Rows per section (`PageState::dev_rows`).
pub fn counts() -> [usize; 4] {
    BOARD.with(|b| b.borrow().counts())
}

/// An agent waits for the user: the tab's dot.
pub fn waiting() -> bool {
    BOARD.with(|b| b.borrow().waiting())
}

/// The page's sections now (`logos`: Studio's "Show brand logos").
pub fn sections(lang: Language, logos: bool) -> Vec<Section> {
    BOARD.with(|b| tok::sections(&b.borrow(), now(), logos, |k| dyn_settings::i18n::t_in(lang, k)))
}

/// A row's click (checked again: ids, ports, file tokens).
pub fn action_of(click: &Click) -> Option<DevAction> {
    match click {
        Click::Focus { session_id, block_id } => DevAction::focus(session_id, block_id),
        Click::Action(a) => DevAction::parse(a),
    }
}

/// The page shows: re-read the clocks in a second (once queued, it keeps
/// going while the page shows and something has a clock).
pub fn kick() {
    if TICKING.with(Cell::get) || !BOARD.with(|b| b.borrow().ticking()) {
        return;
    }
    TICKING.with(|t| t.set(true));
    crate::ui::dispatch_after(1.0, || {
        TICKING.with(|t| t.set(false));
        if crate::controller::dev_page_tick() {
            kick();
        }
    });
}

/// `demo-dev[:empty]` (debug action): fake agents, running commands, ports
/// and recent commands (no Rex, no listener); live events leave it alone.
#[cfg(debug_assertions)]
pub fn demo(kind: &str) {
    use dyn_core::agent::{Phase, Source};
    use dyn_core::dev::CommandSource;
    DEMO.with(|d| d.set(true));
    let t0 = now();
    let mut b = Board::default();
    if kind != "empty" {
        let agent = |source, session: &str, phase, project: &str| AgentMsg { source, session: session.into(), phase, project: project.into(), ..Default::default() };
        let mut working = agent(Source::Claude, "a", Phase::Working, "22nd-dynamic");
        working.tool = "Bash".into();
        working.detail = "cargo test -p dyn-core".into();
        b.on_agent(&working, t0 - 754.0);
        b.on_agent(&agent(Source::Codex, "b", Phase::Ask, "website"), t0 - 41.0);
        b.on_agent(&agent(Source::Claude, "c", Phase::Done, "api-server"), t0 - 380.0);
        let block = |s: &str, l: &str, c: &str| RunningBlock { session_id: format!("session:{s}"), block_id: format!("block:{s}"), label: l.into(), command: c.into(), ..Default::default() };
        let blocked = RunningBlock { state: dyn_core::rex::RexState::Blocked, msg: "Allow edit to src/main.rs?".into(), ..block("4", "docs", "claude") };
        let working = RunningBlock { msg: "Compiling dyn-core".into(), ..block("1", "api", "cargo") };
        let remote = RunningBlock { stale: true, ..block("5", "ci · studio-win", "make") };
        b.set_running(&[working, block("2", "web", "pnpm"), blocked, remote], t0 - 96.0);
        b.set_progress("block:1", Some(Progress { fraction: 0.66, label: "287/432".into() }));
        b.port_opened(PortCard { session_id: "session:2".into(), block_id: "block:2".into(), port: 5173, program: "vite".into(), label: "web".into(), host: None });
        b.port_opened(PortCard { session_id: "session:3".into(), block_id: "block:3".into(), port: 3000, program: "node".into(), label: "api".into(), host: Some("studio-win".into()) });
        let rex = |l: &str| CommandSource::Rex { session_id: "session:1".into(), block_id: "block:1".into(), label: l.into() };
        let done = |name: &str, exit, ms, l: &str| CommandEvent { name: name.into(), exit, duration_ms: Some(ms), source: rex(l) };
        b.command_done(&done("npm test", Some(0), 38_000, "web"), None, t0 - 2_400.0);
        if let Some(id) = b.command_done(&done("cargo build", Some(101), 48_000, "api"), None, t0 - 260.0) {
            b.set_error(id, "error[E0308]: mismatched types", None);
        }
        b.command_done(&done("cargo test", Some(0), 83_000, "api"), None, t0 - 20.0);
    }
    BOARD.with(|x| *x.borrow_mut() = b);
    crate::controller::dev_page_changed();
}
