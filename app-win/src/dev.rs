//! Developer activities on Windows: the Rex terminal (commands running, a
//! block waiting for you / done / failed) and "long command finished" — the
//! Windows half of `app/src/dev.rs`.
//!
//! The logic lives in `dyn_core::{rex, dev}` and the wording in
//! `dyn_style::dev`; this module adapts: it runs the read-only Rex watcher
//! (`dyn_rex::Hub`, the `rex` CLI with a hidden console: `CREATE_NO_WINDOW`,
//! never a shell) while `developer.rex` is on, pushes arbiter entries
//! (`Kind::DevRunning`, keyed `Kind::DevStatus`) through the system state,
//! and handles their clicks (`dyn_rex::action::DevAction`, checked again on
//! the way back).
//!
//! Rex running: Windows has no app launch notification here, so the watcher
//! is told Rex runs from the start and waits out its reconnect back-off
//! (3 s → 60 s) while no Rex server answers; a Rex window coming to the
//! front ends the back-off at once (a `EVENT_SYSTEM_FOREGROUND` hook on the
//! UI thread, only while not connected).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use dyn_core::activity::{Kind, DEV_DONE_SECS, DEV_RUNNING_SECS, DEV_WAITING_SECS};
use dyn_core::dev::{key_of, terminal_is_frontmost, CommandEvent, CommandSource, DevEvent, DoneMerger};
use dyn_core::rex::{RexState, RunningBlock, StatusChange};
use dyn_rex::action::DevAction;
use dyn_settings::Language;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};

use crate::controller::with_system;
use crate::island::Activity;
use crate::settings::{self, Config};
use crate::system::Reaction;
use crate::ui;

#[derive(Default)]
struct Dev {
    /// This machine's watcher and one per checked remote host.
    hub: Option<dyn_rex::Hub>,
    rex_on: bool,
    long_on: bool,
    rules: dyn_core::dev::DevRules,
    lang: Language,
    /// The local Rex server is connected (between its first snapshot and `RexGone`).
    connected: bool,
    /// The foreground hook (Rex coming to the front ends a back-off).
    hook: Option<isize>,
    /// The "running" pill: its arbiter id and text.
    running: Option<(u64, String)>,
    /// Rex status cards by block key.
    rex_cards: HashMap<u64, u64>,
    merger: DoneMerger,
    /// The Rex blocks on screen (`None`: not known; then every Rex block counts).
    on_screen: Option<Vec<String>>,
    /// Rex blocks seen running or reporting: block id -> (session id, label).
    rex_blocks: HashMap<String, (String, String)>,
    /// The blocks the last `RexRunning` listed.
    last_running: Vec<RunningBlock>,
    /// What a click on an activity does, by arbiter id.
    clicks: HashMap<u64, DevAction>,
}

thread_local! {
    static DEV: RefCell<Dev> = RefCell::new(Dev::default());
    static MERGE_T: ui::OneShot = const { ui::OneShot::new() };
    static EPOCH: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn now() -> f64 {
    EPOCH.with(|e| {
        let t = e.get().unwrap_or_else(Instant::now);
        e.set(Some(t));
        t.elapsed().as_secs_f64()
    })
}

fn t(lang: Language) -> impl Fn(&'static str) -> &'static str {
    move |k| dyn_settings::i18n::t_in(lang, k)
}

/// The foreground app as `dyn_core::dev::terminal_is_frontmost` wants it
/// (a Rex window reads as Rex's bundle id).
fn frontmost() -> Option<String> {
    dyn_win_notify::foreground_exe().map(|e| dyn_core::dev::frontmost_id(&e).to_string())
}

/// Studio changed (and at launch, once the backends started): start / stop the watcher, keep the rules.
pub fn on_settings(cfg: &Config) {
    let dv = &cfg.developer;
    let (start, stopped) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rules = dv.rules();
        d.long_on = dv.long_commands;
        d.lang = cfg.system.language;
        let was = d.rex_on;
        d.rex_on = dv.rex;
        let start = dv.rex && d.hub.is_none();
        let stopped = !dv.rex && was;
        if stopped {
            d.hub = None; // Drop stops it (and kills each `rex events` child).
            d.on_screen = None;
            d.connected = false;
        }
        (start, stopped)
    });
    if start {
        let mut hub = dyn_rex::Hub::new(ui::sink());
        hub.start_local();
        // No launch notification for Rex here: try now, then back off.
        hub.set_rex_running(true);
        DEV.with(|d| d.borrow_mut().hub = Some(hub));
        hook_foreground(true);
    }
    if stopped {
        hook_foreground(false);
        clear_rex();
    }
}

/// The app quits: stop the watcher (and its `rex events` children) now.
pub fn shutdown() {
    hook_foreground(false);
    let hub = DEV.with(|d| d.borrow_mut().hub.take());
    if let Some(mut h) = hub {
        h.stop();
    }
    MERGE_T.with(|t| t.cancel());
}

// ---------------------------------------------------------------- Rex in front

extern "system" fn on_foreground(_: HWINEVENTHOOK, event: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if event != EVENT_SYSTEM_FOREGROUND {
        return;
    }
    // Only while waiting for a connection: a Rex window in front means its
    // server runs now.
    if DEV.with(|d| d.try_borrow().map(|d| d.connected || d.hub.is_none()).unwrap_or(true)) {
        return;
    }
    if dyn_win_notify::foreground_exe().is_some_and(|e| dyn_core::dev::is_rex_exe(&e)) {
        DEV.with(|d| {
            if let Some(h) = d.borrow().hub.as_ref() {
                h.reconnect_now();
            }
        });
    }
}

fn hook_foreground(on: bool) {
    let had = DEV.with(|d| d.borrow().hook);
    match (on, had) {
        (true, None) => {
            let h = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(on_foreground),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !h.is_invalid() {
                DEV.with(|d| d.borrow_mut().hook = Some(h.0 as isize));
            }
        }
        (false, Some(h)) => {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(h as *mut _));
            }
            DEV.with(|d| d.borrow_mut().hook = None);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- events

/// An `Event::Dev` on the UI thread.
pub fn on_dev(ev: DevEvent) {
    match ev {
        DevEvent::RexRunning(blocks) => {
            for b in &blocks {
                remember_block(&b.session_id, &b.block_id, &b.label);
            }
            on_running(&blocks)
        }
        DevEvent::RexStatus(ch) => {
            remember_block(&ch.session_id, &ch.block_id, &ch.label);
            on_status(&ch)
        }
        DevEvent::CommandDone(ev) => on_done(ev),
        DevEvent::RexOnScreen(blocks) => DEV.with(|d| {
            let mut d = d.borrow_mut();
            // Only this machine's server reports what is on screen: connected.
            d.connected = true;
            d.on_screen = Some(blocks);
        }),
        DevEvent::RexGone => {
            DEV.with(|d| {
                let mut d = d.borrow_mut();
                d.on_screen = None;
                d.connected = false;
            });
            clear_rex();
        }
        DevEvent::PortOpened(_) | DevEvent::PortClosed { .. } => {}
    }
}

/// At most this many Rex blocks are remembered (then the map starts over).
const MAX_REX_BLOCKS: usize = 512;

fn remember_block(session: &str, block: &str, label: &str) {
    if session.is_empty() || block.is_empty() {
        return;
    }
    DEV.with(|d| {
        let mut d = d.borrow_mut();
        if d.rex_blocks.len() >= MAX_REX_BLOCKS && !d.rex_blocks.contains_key(block) {
            d.rex_blocks.clear();
        }
        d.rex_blocks.insert(block.to_string(), (session.to_string(), label.to_string()));
    });
}

/// A shell report from inside a Rex block the watcher has seen: as that
/// block's report (its session, to focus it on a click, and its name), with
/// the shell's exit code and duration kept.
fn in_known_block(ev: &CommandEvent) -> Option<CommandEvent> {
    let CommandSource::Shell { rex_block, .. } = &ev.source else { return None };
    let (session_id, label) = DEV.with(|d| d.borrow().rex_blocks.get(rex_block).cloned())?;
    Some(CommandEvent { source: CommandSource::Rex { session_id, block_id: rex_block.clone(), label }, ..ev.clone() })
}

fn rex_on() -> bool {
    DEV.with(|d| d.borrow().rex_on)
}

/// Studio's "Show brand logos" (`agents.brand_logos`): tool logos on cards.
fn logos() -> bool {
    settings::read(|c| c.agents.brand_logos)
}

fn lang() -> Language {
    DEV.with(|d| d.borrow().lang)
}

/// Take an activity away now.
fn remove(id: u64) {
    with_system(|sys| (sys.dismiss(id), ()));
    DEV.with(|d| d.borrow_mut().clicks.remove(&id));
}

/// Push a keyed activity for `secs`, remembering its click. Returns its id.
fn show(kind: Kind, key: u64, a: Activity, secs: f64, click: Option<DevAction>) -> u64 {
    let id = with_system(|sys| sys.push_keyed_for(kind, key, a, secs));
    // Forget the clicks of entries that are gone.
    let known: Vec<u64> = DEV.with(|d| d.borrow().clicks.keys().copied().collect());
    let gone: Vec<u64> = known.into_iter().filter(|old| !live(*old)).collect();
    DEV.with(|d| {
        let mut d = d.borrow_mut();
        for old in gone {
            d.clicks.remove(&old);
        }
        match click {
            Some(c) => d.clicks.insert(id, c),
            None => d.clicks.remove(&id),
        };
    });
    id
}

/// The arbiter entry `id` is still live.
fn live(id: u64) -> bool {
    with_system(|sys| (Reaction::default(), sys.activity_live(id)))
}

/// Drop every Rex activity (Rex quit, turned off).
fn clear_rex() {
    let (running, cards) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rex_blocks.clear();
        d.last_running.clear();
        (d.running.take(), std::mem::take(&mut d.rex_cards))
    });
    for id in running.map(|(id, _)| id).into_iter().chain(cards.into_values()) {
        remove(id);
    }
}

fn focus_click(session: &str, block: &str) -> Option<DevAction> {
    DevAction::focus(session, block)
}

/// Blocks running something: the pill with the count (ignored commands left out).
fn on_running(blocks: &[RunningBlock]) {
    if !rex_on() {
        return;
    }
    let ignore = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.last_running = blocks.to_vec();
        d.rules.ignore.clone()
    });
    let shown: Vec<&RunningBlock> =
        blocks.iter().filter(|b| b.command.is_empty() || !dyn_core::dev::is_ignored(&b.command, &ignore)).collect();
    let prev = DEV.with(|d| d.borrow().running.clone());
    if shown.is_empty() {
        if let Some((id, _)) = prev {
            DEV.with(|d| d.borrow_mut().running = None);
            remove(id);
        }
        return;
    }
    let lang = lang();
    let commands: Vec<String> = shown.iter().map(|b| b.command.clone()).collect();
    let text = dyn_style::dev::running_text(&commands, |k| t(lang)(k).to_owned());
    if prev.as_ref().is_some_and(|(id, old)| *old == text && live(*id)) {
        return;
    }
    let first = shown[0];
    let a = Activity { icon: dyn_style::dev::RUNNING_ICON.into(), text: text.clone(), level: None, tint: dyn_style::dev::running_tint(), command: None, id: 0 };
    let id = show(Kind::DevRunning, 0, a, DEV_RUNNING_SECS, focus_click(&first.session_id, &first.block_id));
    DEV.with(|d| d.borrow_mut().running = Some((id, text)));
}

/// A developer alert card: "title · subtitle" behind the developer mark
/// (`polish::alert_for` splits it), the status glyph and tint.
fn card_activity(card: &dyn_style::dev::Card) -> Activity {
    let (r, g, b, _) = card.status.tint();
    let text = format!("{}{} · {}", crate::polish::DEV_MARK, card.title, card.subtitle);
    Activity { icon: card.icon.into(), text, level: None, tint: (r, g, b), command: None, id: 0 }
}

/// A block waits for you, finished or failed (or stopped waiting).
fn on_status(ch: &StatusChange) {
    if !rex_on() {
        return;
    }
    let key = key_of(&ch.block_id);
    let lang = lang();
    let Some(card) = dyn_style::dev::rex_card(ch, t(lang)) else {
        // No longer waiting: its card goes.
        if let Some(id) = DEV.with(|d| d.borrow_mut().rex_cards.remove(&key)) {
            remove(id);
        }
        return;
    };
    // Don't notify what the user is looking at (the block on screen while a
    // Rex window is in front; other tabs and sessions still get their card).
    let (always, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        (d.rules.always_show, d.on_screen.clone())
    });
    let source = CommandSource::Rex { session_id: ch.session_id.clone(), block_id: ch.block_id.clone(), label: String::new() };
    if !always && terminal_is_frontmost(&source, frontmost().as_deref(), on_screen.as_deref()) {
        return;
    }
    let secs = if ch.state == RexState::Blocked { DEV_WAITING_SECS } else { DEV_DONE_SECS };
    let id = show(Kind::DevStatus, key, card_activity(&card), secs, focus_click(&ch.session_id, &ch.block_id));
    DEV.with(|d| d.borrow_mut().rex_cards.insert(key, id));
}

/// A command finished: checked against the ignore list on its full line,
/// then only its short name is kept (`DevRules::admit`); Rex's and the
/// shell's reports are merged, then the card.
pub fn on_done(ev: CommandEvent) {
    let admitted = DEV.with(|d| {
        let d = d.borrow();
        let ok = d.long_on && (d.rex_on || !matches!(ev.source, CommandSource::Rex { .. }));
        ok.then(|| d.rules.admit(ev)).flatten()
    });
    let Some(ev) = admitted else { return };
    if let Some(e) = DEV.with(|d| d.borrow_mut().merger.offer(ev, now())) {
        show_command(&e);
    }
    arm_merge();
}

fn arm_merge() {
    let Some(at) = DEV.with(|d| d.borrow().merger.next_due()) else { return };
    MERGE_T.with(|t| {
        t.schedule((at - now()).max(0.0) + 0.01, || {
            let due = DEV.with(|d| d.borrow_mut().merger.due(now()));
            for e in &due {
                show_command(e);
            }
            arm_merge();
        })
    });
}

fn show_command(ev: &CommandEvent) {
    let (rules, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        (d.rules.clone(), d.on_screen.clone())
    });
    let key = key_of(ev.rex_block().unwrap_or(&ev.name));
    let front = terminal_is_frontmost(&ev.source, frontmost().as_deref(), on_screen.as_deref());
    if !rules.should_show(ev, front) {
        return;
    }
    let resolved = in_known_block(ev);
    let ev = resolved.as_ref().unwrap_or(ev);
    let click = match &ev.source {
        CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
        CommandSource::Shell { .. } => None,
    };
    let hint = click.as_ref().is_some_and(DevAction::is_focus);
    let a = crate::glance::command_activity(ev, lang(), hint, logos());
    show(Kind::DevStatus, key, a, DEV_DONE_SECS, click);
}

// ---------------------------------------------------------------- clicks

/// The activity `id` on the island was clicked: its developer action, if it
/// has one. Returns whether it was ours.
pub fn click(id: u64) -> bool {
    let Some(a) = DEV.with(|d| d.borrow().clicks.get(&id).cloned()) else { return false };
    run(&a);
    true
}

/// Carry out a developer click (ids / numbers were checked when parsed).
fn run(a: &DevAction) {
    if let DevAction::Focus { session, block } = a {
        // The one call that changes anything in Rex, on the user's click:
        // `rex focus` (fixed arguments, the CLI the watcher found, no shell).
        // Rex may bring its window forward.
        allow_foreground();
        DEV.with(|d| d.borrow().hub.as_ref().map(|h| h.focus(session, block)));
    }
}

/// The click is the user's: let the process we start next take the foreground.
fn allow_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// A host action (`--action=`, Studio) that is a developer click.
pub fn action(name: &str) -> bool {
    match DevAction::parse(name) {
        Some(a) => {
            run(&a);
            true
        }
        None => false,
    }
}

/// `demo-command[:fail]` (debug action): a long build finished in a Rex block, or
/// tests failed in Windows Terminal. No shell, no pipe, no Rex.
#[cfg(debug_assertions)]
pub fn demo(kind: &str) {
    let ev = if kind == "fail" {
        CommandEvent {
            name: "cargo test --workspace".into(),
            exit: Some(101),
            duration_ms: Some(130_000),
            source: CommandSource::Shell { term: "WindowsTerminal.exe".into(), bundle: String::new(), rex_block: String::new() },
        }
    } else {
        CommandEvent {
            name: "cargo build --release".into(),
            exit: Some(0),
            duration_ms: Some(214_000),
            source: CommandSource::Rex { session_id: "session:demo".into(), block_id: "block:demo".into(), label: "api".into() },
        }
    };
    let a = crate::glance::command_activity(&ev, settings::read(|c| c.system.language), kind != "fail", logos());
    show(Kind::DevStatus, key_of(&ev.name), a, 600.0, None);
}
