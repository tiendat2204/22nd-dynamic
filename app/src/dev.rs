//! Developer activities on macOS: the Rex terminal (commands running, a
//! block waiting for you / done / failed) and "long command finished".
//!
//! The logic lives in `dyn_core::{rex, dev}` and the wording in
//! `dyn_style::dev`; this module adapts: it runs the read-only Rex watcher
//! (`dyn_rex`) while `developer.rex` is on, pushes arbiter entries
//! (`Kind::DevRunning`, keyed `Kind::DevStatus`), and handles their clicks.
//!
//! Dev server ports (`developer.ports`): a short card per (block, port)
//! appearance, `localhost:5173` in monospace over "program · block", with
//! Open (the link is built from the port number: `dyn_core::rex_ports`).
//! Remote hosts (`developer.hosts`, opt-in): one `rex -S <label> events`
//! per checked host (`dyn_rex::Hub`); their cards carry the host's label,
//! and their ports show without Open.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use dyn_core::activity::{Kind, DEV_DONE_SECS, DEV_RUNNING_SECS, DEV_WAITING_SECS};
use dyn_core::dev::{key_of, terminal_is_frontmost, CommandEvent, CommandSource, DevEvent, DoneMerger, REX_BUNDLE};
use dyn_core::peek::{self, FirstError, Progress};
use dyn_core::rex::{RexState, RunningBlock, StatusChange};
use dyn_core::rex_ports::{self, PortCard};
use dyn_core::EventSink;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSRunningApplication, NSWorkspace, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{NSNotification, NSObjectProtocol, NSString};

use crate::controller;
use crate::island::{self, Activity, CardButtons};
use crate::settings::{self, t};

/// Click actions of developer cards.
const FOCUS_PREFIX: &str = "rex-focus:";
const ACTIVATE_PREFIX: &str = "app-activate:";
/// A port card's Open / × (`rex-port-open:5173`, `rex-port-dismiss:5173`).
const PORT_OPEN_PREFIX: &str = "rex-port-open:";
const PORT_DISMISS_PREFIX: &str = "rex-port-dismiss:";
/// The Dev page's Open on a port row: opens it, no card to dismiss.
const PORT_VISIT_PREFIX: &str = "rex-port-visit:";
/// A port card's glyph and how long it stays (card and arbiter entry).
const PORT_ICON: &str = "globe";
const PORT_SECS: f64 = 8.0;
/// Open the file a first error named (`dev-open:<token>`; the path never
/// travels in the action).
const OPEN_PREFIX: &str = "dev-open:";
/// A Rex card's Later (`rex-later:<session> <block>`) and Mute
/// (`rex-mute:<session> <window>`): Rex's client actions (`dyn_rex::DoAction`).
const LATER_PREFIX: &str = "rex-later:";
const MUTE_PREFIX: &str = "rex-mute:";
/// A terminal notification's / bell's glyph.
const NOTICE_ICON: &str = "bell.badge";

#[derive(Default)]
struct Dev {
    sink: Option<EventSink>,
    /// This machine's watcher and one per checked remote host.
    watcher: Option<dyn_rex::Hub>,
    rex_on: bool,
    ports_on: bool,
    /// Port cards by (block, port): their arbiter ids.
    ports: HashMap<(String, u16), u64>,
    long_on: bool,
    rules: dyn_core::dev::DevRules,
    /// The "running" pill: its arbiter id and text.
    running: Option<(u64, String)>,
    /// Rex status cards by block key.
    rex_cards: HashMap<u64, u64>,
    merger: DoneMerger,
    /// The Rex blocks on screen (`None`: not known; then every Rex block counts).
    on_screen: Option<Vec<String>>,
    /// Rex blocks seen running or reporting: block id -> (session id, label).
    /// A shell report names only its block (`$REX_BLOCK`); this gives its
    /// card the session to focus and the block's name.
    rex_blocks: HashMap<String, (String, String)>,
    /// App launch / quit observers (Rex started / quit).
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    /// `developer.rex_output`: the running peek and first errors.
    output_on: bool,
    /// `developer.open_in_vscode`.
    vscode: bool,
    /// The blocks the last `RexRunning` listed (the pill comes back from them).
    last_running: Vec<RunningBlock>,
    /// The one Rex block whose running command is followed (`peek`).
    peek: Option<Peek>,
    /// Bumped whenever the peek starts or ends: stale timers and reads drop.
    peek_gen: u64,
    /// Files first errors named, by click token (the newest few).
    files: Vec<(u64, OpenFile)>,
    next_token: u64,
    /// Agent sessions' Rex panes (`$REX_BLOCK`): one card per pane, the agent's.
    agent_blocks: dyn_core::agent::AgentBlocks,
    /// Rex status cards up, by block key: what Later / Mute / "seen" need.
    card_info: HashMap<u64, RexCard>,
    /// Rex tabs muted from a card (this run): their cards stay away.
    muted: Vec<String>,
}

/// A Rex status card on the island.
#[derive(Clone)]
struct RexCard {
    id: u64,
    session: String,
    block: String,
    seen_key: String,
    window: String,
    activity: Activity,
}

/// A command running in one Rex block, and what its output said last.
struct Peek {
    session: String,
    block: String,
    label: String,
    command: String,
    /// Its keyed slot (`key_of(block)`), also the live card's key.
    key: u64,
    /// Its arbiter entry, once the running card was shown.
    id: Option<u64>,
    line: Option<String>,
    progress: Option<Progress>,
    /// The whole output's size at the last read (bytes).
    total: u64,
    reading: bool,
    /// Reads in a row that failed.
    misses: u32,
}

/// A file a first error named: canonical, inside `dir` (re-checked on click).
#[derive(Clone)]
struct OpenFile {
    dir: PathBuf,
    path: PathBuf,
    line: u32,
    col: Option<u32>,
}

/// A command shows the running card after running this long in its block.
const PEEK_AFTER: f64 = 10.0;
/// The running card's dwell (hover holds it), then the pill.
const PEEK_CARD_DWELL: f64 = 6.0;
/// Reads while the running card shows ...
const READ_CARD: f64 = 2.0;
/// ... and while only the pill's progress ring needs them (slower for a
/// long output: each read formats it whole in Rex).
const READ_RING: f64 = 3.0;
const READ_RING_MAX: f64 = 15.0;
/// Failed reads before the peek stops reading.
const MAX_MISSES: u32 = 3;
/// The failure card waits this long for its first error, then shows without.
const ERROR_WAIT: f64 = 1.5;
/// Files remembered for clicks.
const MAX_FILES: usize = 16;

thread_local! {
    static DEV: RefCell<Dev> = RefCell::new(Dev::default());
    static EPOCH: Instant = Instant::now();
}

/// The owner's Rex hosts (`rex hosts --json`): `None` until read, or when
/// Rex did not answer.
static HOSTS: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Read the hosts again, off the main thread (Studio shows them).
pub fn refresh_hosts() {
    let _ = std::thread::Builder::new().name("rex-hosts".into()).spawn(|| {
        if let Some(h) = dyn_rex::list_hosts() {
            if let Ok(mut g) = HOSTS.lock() {
                *g = Some(h);
            }
        }
    });
}

/// The hosts for Studio's list: the last read (`None`: Rex did not answer,
/// or not read yet). Never blocks the main thread: a read starts off it,
/// and Studio shows its answer the next time the page is built.
pub fn hosts_for_studio() -> Option<Vec<String>> {
    let h = HOSTS.lock().ok().and_then(|g| g.clone());
    refresh_hosts();
    h
}

fn now() -> f64 {
    EPOCH.with(|e| e.elapsed().as_secs_f64())
}

thread_local! {
    /// Bumped on every arm: an older elapsed one-shot drops.
    static ELAPSED_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Side by side: a working side (agents at work, Rex running) shows the
/// minutes since its run began (`3m`, `dyn_core::pair::started`), and one
/// one-shot refreshes at the next minute change (no 1 Hz tick). `now` is
/// the arbiter's clock. Called on every refresh; no working side disarms.
pub fn fill_elapsed<T>(
    pair: Option<&mut crate::pair_view::Pair>,
    view: dyn_core::pair::View,
    arbiter: &dyn_core::activity::Arbiter<T>,
    now: f64,
) {
    let mut next: Option<f64> = None;
    if let (Some(p), dyn_core::pair::View::Pair { leading, trailing }) = (pair, view) {
        for (side, o) in [(&mut p.leading, leading), (&mut p.trailing, trailing)] {
            if let Some(since) = dyn_core::pair::started(arbiter, &o) {
                side.value = Some(dyn_core::pair::elapsed_value(now - since));
                let at = dyn_core::pair::next_elapsed_change(since, now);
                next = Some(next.map_or(at, |n: f64| n.min(at)));
            }
        }
    }
    let gen = ELAPSED_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    if let Some(at) = next {
        // Just past the boundary, so the refresh reads the new minute.
        island::dispatch_after((at - now).max(0.0) + 0.05, move || {
            if ELAPSED_GEN.with(|g| g.get()) == gen {
                controller::refresh();
            }
        });
    }
}

/// Is an app with `bundle` running?
fn app_running(bundle: &str) -> bool {
    !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle)).is_empty()
}

/// Tell the watcher whether Rex runs (at start and on every app launch / quit).
fn sync_rex_running() {
    let on = app_running(REX_BUNDLE);
    DEV.with(|d| {
        if let Some(w) = d.borrow().watcher.as_ref() {
            w.set_rex_running(on);
        }
    });
    if on {
        refresh_hosts();
    }
}

/// Follow app launches / quits (event-driven: no polling while Rex is closed).
/// Rex coming to the front shows its panes: their cards close (Rex's rule:
/// they clear when you look at their pane).
fn observe_rex_front() -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = block2::RcBlock::new(|n: std::ptr::NonNull<NSNotification>| {
        // SAFETY: the notification is live for the block's call.
        let n = unsafe { n.as_ref() };
        let app = n
            .userInfo()
            .and_then(|info| unsafe { info.objectForKey(objc2_app_kit::NSWorkspaceApplicationKey) })
            .and_then(|a| a.downcast::<NSRunningApplication>().ok());
        let rex = app.and_then(|a| a.bundleIdentifier()).is_some_and(|b| b.to_string() == REX_BUNDLE);
        if rex {
            retract_viewed();
        }
        // Rex's Quick Terminal takes the focus as it drops, and hides when
        // it loses it: look once it has settled.
        if rex || QUICK_DOWN.with(|q| q.get()) {
            island::dispatch_after(0.3, check_quick_terminal);
        }
    });
    unsafe { center.addObserverForName_object_queue_usingBlock(Some(objc2_app_kit::NSWorkspaceDidActivateApplicationNotification), None, None, &block) }
}

fn observe_rex() -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = block2::RcBlock::new(|n: std::ptr::NonNull<NSNotification>| {
        // Only Rex coming or going matters (every other launch / quit would
        // ask the running-apps list for nothing). Unknown app: check.
        // SAFETY: the notification is live for the block's call.
        let n = unsafe { n.as_ref() };
        let app = n
            .userInfo()
            .and_then(|info| unsafe { info.objectForKey(objc2_app_kit::NSWorkspaceApplicationKey) })
            .and_then(|a| a.downcast::<NSRunningApplication>().ok());
        let bundle = app.as_ref().and_then(|a| a.bundleIdentifier()).map(|b| b.to_string());
        if bundle.is_none_or(|b| b == REX_BUNDLE) {
            sync_rex_running();
        }
    });
    let names = unsafe { [NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification] };
    names.iter().map(|name| unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) }).collect()
}

/// The app quits: stop the watcher (and its `rex events` child) now.
pub fn shutdown() {
    let w = DEV.with(|d| d.borrow_mut().watcher.take());
    if let Some(mut w) = w {
        w.stop();
    }
}

/// The frontmost app's bundle id.
fn frontmost() -> Option<String> {
    NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|a| a.bundleIdentifier()).map(|b| b.to_string())
}

/// Called once the controller starts (the sink is ready).
pub fn start(sink: EventSink) {
    DEV.with(|d| d.borrow_mut().sink = Some(sink));
    let cfg = settings::read(|c| c.clone());
    on_settings(&cfg);
}

/// Studio changed (and at launch): start / stop the watcher, keep the rules.
pub fn on_settings(cfg: &settings::Config) {
    // Scheduled cards are kept whatever the settings (read once).
    schedule_init();
    let dv = &cfg.developer;
    let (start, stopped) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rules = dv.rules();
        d.long_on = dv.long_commands;
        d.ports_on = dv.ports;
        d.output_on = dv.rex_output;
        d.vscode = dv.open_in_vscode;
        let was = d.rex_on;
        d.rex_on = dv.rex;
        let start = dv.rex && d.watcher.is_none() && d.sink.is_some();
        let stopped = !dv.rex && was;
        if stopped {
            d.watcher = None; // Drop stops it.
            d.on_screen = None;
            let center = NSWorkspace::sharedWorkspace().notificationCenter();
            for o in d.observers.drain(..) {
                unsafe { center.removeObserver(o.as_ref()) };
            }
        }
        (start.then(|| d.sink.clone()).flatten(), stopped)
    });
    if let Some(sink) = start {
        // Done / Error the user saw stay seen across relaunches.
        if let Some(dir) = dyn_core::paths::data_dir() {
            dyn_rex::seen::init(dir.join("rex-seen.txt"));
        }
        let mut w = dyn_rex::Hub::new(sink);
        w.start_local();
        let mut observers = observe_rex();
        observers.push(observe_rex_front());
        DEV.with(|d| {
            let mut d = d.borrow_mut();
            d.watcher = Some(w);
            d.observers = observers;
        });
        sync_rex_running();
    }
    if stopped {
        clear_rex();
        set_quick(false);
    } else if !dv.rex_output && DEV.with(|d| d.borrow().peek.is_some()) {
        // Output off: the running card goes, the pill comes back.
        end_peek();
        let blocks = DEV.with(|d| d.borrow().last_running.clone());
        on_running(&blocks);
    }
    // The checked remote hosts (none while Rex is off; Drop kills a host's child).
    DEV.with(|d| {
        if let Some(w) = d.borrow_mut().watcher.as_mut() {
            w.set_remotes(&dv.hosts);
        }
    });
    if !dv.ports {
        clear_ports();
    }
}

/// An `Event::Dev` on the main thread.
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
        DevEvent::RexOnScreen(blocks) => {
            DEV.with(|d| d.borrow_mut().on_screen = Some(blocks));
            retract_viewed();
        }
        DevEvent::RexGone => {
            DEV.with(|d| d.borrow_mut().on_screen = None);
            clear_rex();
        }
        DevEvent::PortOpened(card) => on_port(&card),
        DevEvent::PortClosed { block_id, port } => {
            crate::dev_page::on_port_closed(&block_id, port);
            if let Some(id) = DEV.with(|d| d.borrow_mut().ports.remove(&(block_id, port))) {
                take_card(id);
            }
        }
        DevEvent::RexNotice(n) => {
            remember_block(&n.session_id, &n.block_id, &n.label);
            on_notice(&n);
        }
        // A script toggled it: look once its window has moved.
        DevEvent::RexQuickTerminal => island::dispatch_after(0.4, check_quick_terminal),
    }
}

// ---------------------------------------------------------------- Rex Quick Terminal

thread_local! {
    /// Rex's Quick Terminal is down over the top edge: the island is tucked.
    static QUICK_DOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A fullscreen app hides the island (the controller's last word).
    static FULLSCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The controller's fullscreen hide, ORed with the Quick Terminal's tuck.
pub fn hide_for(fullscreen: bool) -> bool {
    FULLSCREEN.with(|f| f.set(fullscreen));
    fullscreen || QUICK_DOWN.with(|q| q.get())
}

/// Look at Rex's windows once (Rex or another app activated, a Rex toggle
/// event): one floating window hanging from the top edge over a display's
/// centre is the Quick Terminal (`dyn_core::rex::quick_terminal_down`) →
/// tuck the island (the fullscreen hide path); gone → bring it back. One
/// window-list read per event; nothing polls.
fn check_quick_terminal() {
    let pid = (rex_on() || QUICK_DOWN.with(|q| q.get()))
        .then(|| NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(REX_BUNDLE)))
        .and_then(|apps| apps.iter().next().map(|a| a.processIdentifier()));
    let down = rex_on()
        && pid.is_some_and(|pid| {
            let wins: Vec<dyn_core::rex::RexWindow> = dyn_mac_system::windows_of(pid)
                .into_iter()
                .map(|(layer, x, y, w, h)| dyn_core::rex::RexWindow { x, y, w, h, floating: layer > 0, title: String::new() })
                .collect();
            dyn_mac_system::display_bounds().into_iter().any(|d| dyn_core::rex::quick_terminal_down(&wins, d))
        });
    set_quick(down);
}

fn set_quick(down: bool) {
    if QUICK_DOWN.with(|q| q.replace(down)) == down {
        return;
    }
    let hide = FULLSCREEN.with(|f| f.get()) || down;
    island::with(|i| i.set_suppressed(hide)).unwrap_or(());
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

/// Drop every Rex activity (Rex quit, turned off).
fn clear_rex() {
    crate::dev_page::clear_rex();
    end_peek();
    let (running, cards) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rex_blocks.clear();
        d.last_running.clear();
        d.card_info.clear();
        (d.running.take(), std::mem::take(&mut d.rex_cards))
    });
    for id in running.map(|(id, _)| id).into_iter().chain(cards.into_values()) {
        controller::remove_activity(id);
    }
    clear_ports();
}

/// Take a card's entry away, and the card if it still shows.
fn take_card(id: u64) {
    controller::remove_activity(id);
    island::with(|i| i.close_card(Some(id)));
}

fn clear_ports() {
    crate::dev_page::clear_ports();
    let ids: Vec<u64> = DEV.with(|d| d.borrow_mut().ports.drain().map(|(_, id)| id).collect());
    for id in ids {
        take_card(id);
    }
}

/// A dev server port opened: its card, once (`dyn_core::rex_ports`).
fn on_port(card: &PortCard) {
    let on = DEV.with(|d| {
        let d = d.borrow();
        d.rex_on && d.ports_on
    });
    if on {
        crate::dev_page::on_port_opened(card);
        let id = show_port(card);
        DEV.with(|d| d.borrow_mut().ports.insert((card.block_id.clone(), card.port), id));
    }
}

/// The port card: globe tile, `localhost:5173` (monospace) over
/// "vite · web", Open and ×; a remote host's port reads
/// `studio-win:5173` and has only the × (localhost would be this Mac).
fn show_port(card: &PortCard) -> u64 {
    let open = card.openable().then(|| format!("{PORT_OPEN_PREFIX}{}", card.port));
    // Attention blue, as the meeting card: news to act on, not a result.
    let status = dyn_style::status::Status::Blocked;
    let (r, g, b, _) = status.tint();
    let title = card.title();
    let subtitle = card.subtitle();
    let speech = if subtitle.is_empty() { title.clone() } else { format!("{title}, {subtitle}") };
    controller::show_activity_keyed(
        Kind::DevStatus,
        card.key(),
        Activity {
            icon: PORT_ICON.into(),
            logo: tool_logo(dyn_style::logo::for_program(&card.program)),
            text: title,
            tint: (r, g, b),
            status: Some(status),
            detail: Some(subtitle),
            click: open.clone(),
            buttons: Some(CardButtons {
                primary: open.as_ref().map(|_| t("dev.ports.open").to_string()),
                // A dev server's Open: the arrow on the attention blue (as Windows).
                glyph: Some(dyn_style::dev::FOCUS_HINT_ICON.into()),
                fill: None,
                on_primary: open.unwrap_or_default(),
                close_label: t("dev.ports.dismiss").into(),
                on_close: format!("{PORT_DISMISS_PREFIX}{}", card.port),
            }),
            dwell: Some(PORT_SECS),
            speech: Some(speech),
            mono: true,
            ..Default::default()
        },
        PORT_SECS,
    )
}

/// Open `http://localhost:<port>/` in the default browser: the link is
/// built from the validated number only, never from text Rex sent.
fn open_port(port: &str) {
    let Some(url) = rex_ports::parse_port(port).and_then(rex_ports::open_url) else { return };
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {url}");
        return;
    }
    if let Some(u) = objc2_foundation::NSURL::URLWithString(&NSString::from_str(&url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

/// The port card for `port` goes (opened or dismissed).
fn dismiss_port(port: &str) {
    let Some(port) = rex_ports::parse_port(port) else { return };
    let ids: Vec<u64> = DEV.with(|d| {
        let mut d = d.borrow_mut();
        let keys: Vec<(String, u16)> = d.ports.keys().filter(|(_, p)| *p == port).cloned().collect();
        keys.iter().filter_map(|k| d.ports.remove(k)).collect()
    });
    if ids.is_empty() {
        // A demo card is not tracked: the card showing goes.
        island::with(|i| i.close_card(None));
    }
    for id in ids {
        take_card(id);
    }
}

/// `--demo-port[=remote]`: a dev server's port card (no Rex).
pub fn demo_port(remote: bool) {
    show_port(&PortCard {
        session_id: String::new(),
        block_id: "demo".into(),
        port: if remote { 3000 } else { 5173 },
        program: "vite".into(),
        label: "web".into(),
        host: remote.then(|| "studio-win".into()),
    });
}

/// `--demo-remote`: a long build finished in a Rex block on a remote host.
pub fn demo_remote() {
    let ev = CommandEvent {
        name: "cargo build --release".into(),
        exit: None,
        duration_ms: Some(214_000),
        source: CommandSource::Rex {
            session_id: String::new(),
            block_id: String::new(),
            label: dyn_core::rex_hosts::with_host("api", "studio-win"),
        },
    };
    let card = dyn_style::dev::command_card(&ev, t);
    let (r, g, b, _) = card.status.tint();
    controller::show_activity_keyed(
        Kind::DevStatus,
        key_of(&ev.name),
        Activity {
            icon: card.icon.into(),
            text: card.title,
            tint: (r, g, b),
            status: Some(card.status),
            detail: Some(card.subtitle),
            ..Default::default()
        },
        600.0,
    );
}

fn focus_click(session: &str, block: &str) -> Option<String> {
    dyn_rex::focus_args(session, block).map(|_| format!("{FOCUS_PREFIX}{session} {block}"))
}

/// The Dev page's click on a Rex block's row: focus it, as its card does.
pub fn focus_action(session: &str, block: &str) -> Option<String> {
    focus_click(session, block)
}

/// The Dev page's Open on a port row (the port number only; validated again
/// by `rex_ports::parse_port` on the way back).
pub fn open_port_action(port: u16) -> String {
    format!("{PORT_VISIT_PREFIX}{port}")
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
    crate::dev_page::on_running(&shown);
    follow_peek(&shown);
    let prev = DEV.with(|d| d.borrow().running.clone());
    // The running card / its pill stands for the one command: no second pill.
    let peeking = DEV.with(|d| d.borrow().peek.as_ref().is_some_and(|p| p.id.is_some()));
    if shown.is_empty() || peeking {
        if let Some((id, _)) = prev {
            DEV.with(|d| d.borrow_mut().running = None);
            controller::remove_activity(id);
        }
        return;
    }
    let commands: Vec<String> = shown.iter().map(|b| b.command.clone()).collect();
    let text = dyn_style::dev::running_text(&commands, |k| t(k).to_owned());
    if prev.as_ref().is_some_and(|(id, old)| *old == text && controller::activity_live(*id)) {
        return;
    }
    let first = shown[0];
    let id = controller::show_activity_keyed(
        Kind::DevRunning,
        0,
        Activity {
            icon: dyn_style::dev::RUNNING_ICON.into(),
            text: text.clone(),
            tint: dyn_style::dev::running_tint(),
            click: focus_click(&first.session_id, &first.block_id),
            ..Default::default()
        },
        DEV_RUNNING_SECS,
    );
    DEV.with(|d| d.borrow_mut().running = Some((id, text)));
}

/// A block waits for you, finished or failed (or stopped waiting).
fn on_status(ch: &StatusChange) {
    if !rex_on() {
        return;
    }
    let key = key_of(&ch.block_id);
    let Some(card) = dyn_style::dev::rex_card(ch, t) else {
        // No longer waiting: its card goes.
        take_rex_card(key);
        return;
    };
    // One card per pane: an agent whose hook named this pane has its own
    // (with Allow / Deny); a tab muted from a card stays quiet.
    let (covered, muted) = DEV.with(|d| {
        let d = d.borrow();
        (d.agent_blocks.covers(&ch.block_id), !ch.window_id.is_empty() && d.muted.contains(&ch.window_id))
    });
    if covered || muted {
        take_rex_card(key);
        return;
    }
    // Apple: don't notify what the user is looking at (the block on screen
    // while Rex is in front; other tabs and sessions still get their card).
    let (always, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        (d.rules.always_show, d.on_screen.clone())
    });
    let source = CommandSource::Rex { session_id: ch.session_id.clone(), block_id: ch.block_id.clone(), label: String::new() };
    if !always && terminal_is_frontmost(&source, frontmost().as_deref(), on_screen.as_deref()) {
        // Seen as it happened.
        dyn_rex::seen::mark(&ch.seen_key);
        return;
    }
    let (r, g, b, _) = card.status.tint();
    let activity = Activity {
        icon: card.icon.into(),
        text: card.title,
        tint: (r, g, b),
        status: Some(card.status),
        detail: Some(card.subtitle),
        click: focus_click(&ch.session_id, &ch.block_id),
        // The time it came trails the card (as Windows).
        timed: true,
        ..Default::default()
    };
    let shown = with_actions(&activity, &ch.session_id, &ch.block_id, &ch.window_id);
    let secs = if ch.state == RexState::Blocked { DEV_WAITING_SECS } else { DEV_DONE_SECS };
    let id = controller::show_activity_keyed(Kind::DevStatus, key, shown, secs);
    let info = RexCard {
        id,
        session: ch.session_id.clone(),
        block: ch.block_id.clone(),
        seen_key: ch.seen_key.clone(),
        window: ch.window_id.clone(),
        activity,
    };
    DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rex_cards.insert(key, id);
        d.card_info.insert(key, info);
    });
    probe_remote_control(&ch.session_id, &ch.block_id);
}

/// `a` with Later / Mute when Rex takes client actions (Remote Control;
/// unknown until the first card probed it).
fn with_actions(a: &Activity, session: &str, block: &str, window: &str) -> Activity {
    let mut a = a.clone();
    if dyn_rex::remote_control() == Some(true) {
        if (dyn_rex::DoAction::Later { block: block.to_string() }).args().is_some() {
            a.stacked.push((t("dev.rex.later").to_owned(), format!("{LATER_PREFIX}{session} {block}")));
        }
        if (dyn_rex::DoAction::Mute { window: window.to_string() }).args().is_some() {
            a.stacked.push((t("dev.rex.mute").to_owned(), format!("{MUTE_PREFIX}{session} {window}")));
        }
    }
    a
}

/// Block `key`'s Rex card goes (if up).
fn take_rex_card(key: u64) {
    let id = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.card_info.remove(&key);
        d.rex_cards.remove(&key)
    });
    if let Some(id) = id {
        take_card(id);
    }
}

/// The first Rex card of the run asks Rex once whether it takes client
/// actions (Remote Control): Later / Mute show only if it does; if not,
/// Studio › System › Developer says how to turn it on. Never polled.
fn probe_remote_control(session: &str, block: &str) {
    // Asked again after a refusal once its back-off ran out (`dyn_rex::reprobe_due`,
    // inside the probe): the user may have followed the Studio hint.
    DEV.with(|d| {
        if let Some(h) = d.borrow().watcher.as_ref() {
            h.probe_remote_control(session, block, |_| {
                dispatch2::DispatchQueue::main().exec_async(|| {
                    // The Studio's Remote Control hint follows the answer.
                    crate::settings::refresh_studio();
                    // The buttons on the cards up now.
                    let cards: Vec<RexCard> = DEV.with(|d| d.borrow().card_info.values().cloned().collect());
                    for c in cards {
                        controller::update_activity(c.id, with_actions(&c.activity, &c.session, &c.block, &c.window));
                    }
                });
            });
        }
    });
}

/// Rex is in front: the cards of the panes on screen close, and what they
/// said counts as seen (Rex clears its notifications the same way).
fn retract_viewed() {
    let Some(front) = frontmost() else { return };
    let (on_screen, cards) = DEV.with(|d| {
        let d = d.borrow();
        (d.on_screen.clone(), d.card_info.iter().map(|(k, c)| (*k, c.clone())).collect::<Vec<_>>())
    });
    for (key, c) in cards {
        let source = CommandSource::Rex { session_id: c.session.clone(), block_id: c.block.clone(), label: String::new() };
        if terminal_is_frontmost(&source, Some(&front), on_screen.as_deref()) {
            dyn_rex::seen::mark(&c.seen_key);
            take_rex_card(key);
        }
    }
}

/// An agent message (`agents.enabled`): a session tied to a Rex pane takes
/// that pane's Rex card away (its own card speaks for it).
pub fn on_agent(msg: &dyn_core::agent::AgentMsg) {
    let msg = msg.clone().sanitized();
    let block = DEV.with(|d| d.borrow_mut().agent_blocks.observe(&msg));
    if let Some(b) = block {
        take_rex_card(key_of(&b));
    }
}

/// The Rex pane an agent session (`key`) works in, as a click: its card
/// opens that pane (`rex focus <block>`).
pub fn agent_click(key: u64) -> Option<String> {
    let block = DEV.with(|d| d.borrow().agent_blocks.block_of(key).map(str::to_string))?;
    let session = DEV.with(|d| d.borrow().rex_blocks.get(&block).map(|(s, _)| s.clone())).unwrap_or_default();
    focus_click(&session, &block)
}

/// A terminal's own notification or bell (`desktop_notification`, `bell`):
/// a short card, attributed to its pane, unless that pane already has a card
/// (Rex's or an agent's) or the user is looking at it.
fn on_notice(n: &dyn_core::rex::RexNotice) {
    if !rex_on() {
        return;
    }
    let key = key_of(&n.block_id);
    let (covered, carded, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        (d.agent_blocks.covers(&n.block_id), d.rex_cards.get(&key).is_some_and(|id| controller::activity_live(*id)), d.on_screen.clone())
    });
    let source = CommandSource::Rex { session_id: n.session_id.clone(), block_id: n.block_id.clone(), label: String::new() };
    if covered || carded || terminal_is_frontmost(&source, frontmost().as_deref(), on_screen.as_deref()) {
        return;
    }
    let (title, sub) = if n.bell {
        (n.label.clone(), t("dev.rex.bell").to_string())
    } else if n.title.is_empty() {
        (n.body.clone(), n.label.clone())
    } else {
        (n.title.clone(), [n.body.as_str(), n.label.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · "))
    };
    let status = dyn_style::status::Status::Blocked;
    let (r, g, b, _) = status.tint();
    let a = Activity {
        icon: NOTICE_ICON.into(),
        text: title,
        tint: (r, g, b),
        status: Some(status),
        detail: Some(sub),
        click: focus_click(&n.session_id, &n.block_id),
        timed: true,
        ..Default::default()
    };
    controller::show_activity_keyed(Kind::DevStatus, key, a, DEV_DONE_SECS);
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
    island::dispatch_after((at - now()).max(0.0) + 0.01, || {
        let due = DEV.with(|d| d.borrow_mut().merger.due(now()));
        for e in &due {
            show_command(e);
        }
        arm_merge();
    });
}

fn show_command(ev: &CommandEvent) {
    let (rules, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        (d.rules.clone(), d.on_screen.clone())
    });
    let key = key_of(ev.rex_block().unwrap_or(&ev.name));
    let shown = rules.should_show(ev, terminal_is_frontmost(&ev.source, frontmost().as_deref(), on_screen.as_deref()));
    let resolved = in_known_block(ev);
    let ev = resolved.as_ref().unwrap_or(ev);
    let click = match &ev.source {
        CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
        CommandSource::Shell { bundle, .. } if valid_bundle(bundle) => Some(format!("{ACTIVATE_PREFIX}{bundle}")),
        CommandSource::Shell { .. } => None,
    };
    // The Dev page lists it whether or not a card shows.
    let row = crate::dev_page::on_command_done(ev, click.clone());
    if !shown {
        return;
    }
    // Its running card (if any) gives way: the finished card arrives afresh.
    if let Some(block) = ev.rex_block() {
        end_peek_of(block);
    }
    if read_first_error(ev, key, click.clone(), row) {
        return;
    }
    controller::show_activity_keyed(Kind::DevStatus, key, command_activity(ev, click), DEV_DONE_SECS);
}

/// The compact command card for `ev`; a click that focuses a Rex block gets
/// the jump hint.
fn command_activity(ev: &CommandEvent, click: Option<String>) -> Activity {
    let a = card_activity(dyn_style::dev::command_card(ev, t), click, None);
    Activity { logo: tool_logo(dyn_style::logo::for_command(&ev.name)), ..a }
}

/// A dev tool's logo token for a card, unless Studio's "Show brand logos"
/// is off (then the card keeps its glyph, as the agents' cards do).
fn tool_logo(logo: Option<dyn_style::logo::Logo>) -> Option<String> {
    logo.filter(|_| settings::read(|c| c.agents.brand_logos)).map(|l| l.token())
}

/// A card as the island's activity; `live`: the running card's key.
fn card_activity(card: dyn_style::dev::Card, click: Option<String>, live: Option<u64>) -> Activity {
    let (r, g, b, _) = card.status.tint();
    let hint = click.as_deref().is_some_and(|c| c.starts_with(FOCUS_PREFIX) || c.starts_with(OPEN_PREFIX));
    let open_hint = click.as_deref().is_some_and(|c| c.starts_with(OPEN_PREFIX));
    let ring = live.and(card.progress).map(|p| crate::glance::Ring { progress: Some(p), label: format!("{}%", (p * 100.0).floor() as u32) });
    Activity {
        icon: card.icon.into(),
        text: card.title,
        tint: if live.is_some() { dyn_style::dev::running_tint() } else { (r, g, b) },
        status: Some(card.status),
        detail: Some(card.subtitle),
        ring,
        dwell: live.map(|_| PEEK_CARD_DWELL),
        command: Some(island::CommandLook {
            line: card.line,
            trailing: card.trailing,
            hint,
            open_hint,
            mono_line: card.mono_line,
            progress: card.progress,
            live,
        }),
        click,
        ..Default::default()
    }
}

// ---------------------------------------------------------------- running peek

fn peek_allowed() -> bool {
    DEV.with(|d| {
        let d = d.borrow();
        d.output_on && d.rex_on && d.watcher.is_some()
    })
}

/// The blocks running (ignored ones left out): exactly one with a command
/// is followed; anything else ends the peek.
fn follow_peek(shown: &[&RunningBlock]) {
    let one = match shown {
        [b] if !b.command.is_empty() && dyn_rex::valid_id(&b.session_id) && dyn_rex::valid_id(&b.block_id) => Some(*b),
        _ => None,
    }
    .filter(|_| peek_allowed());
    let current = DEV.with(|d| d.borrow().peek.as_ref().map(|p| p.block.clone()));
    match (one, current) {
        (Some(b), Some(c)) if b.block_id == c => {}
        (Some(b), _) => {
            end_peek();
            start_peek(b);
        }
        (None, Some(_)) => end_peek(),
        (None, None) => {}
    }
}

fn start_peek(b: &RunningBlock) {
    let gen = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.peek_gen += 1;
        d.peek = Some(Peek {
            session: b.session_id.clone(),
            block: b.block_id.clone(),
            label: b.label.clone(),
            command: b.command.clone(),
            key: key_of(&b.block_id),
            id: None,
            line: None,
            progress: None,
            total: 0,
            reading: false,
            misses: 0,
        });
        d.peek_gen
    });
    // Nothing is read for a short command.
    island::dispatch_after(PEEK_AFTER, move || read_peek(gen));
}

/// Stop following: its running card / pill goes (the "running" pill comes
/// back on the next `RexRunning`, or at once from `on_running`).
fn end_peek() {
    let id = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.peek_gen += 1;
        d.peek.take().and_then(|p| p.id)
    });
    if let Some(id) = id {
        controller::remove_activity(id);
    }
}

fn end_peek_of(block: &str) {
    if DEV.with(|d| d.borrow().peek.as_ref().is_some_and(|p| p.block == block)) {
        end_peek();
    }
}

/// Read the followed block's tail (off the main thread), at most one read
/// at a time.
fn read_peek(gen: u64) {
    let job = DEV.with(|d| {
        let mut d = d.borrow_mut();
        if d.peek_gen != gen {
            return None;
        }
        let p = d.peek.as_mut().filter(|p| !p.reading)?;
        p.reading = true;
        Some((p.session.clone(), p.block.clone()))
    });
    let Some((session, block)) = job else { return };
    let started = DEV.with(|d| {
        d.borrow().watcher.as_ref().is_some_and(|w| {
            w.read_output(&session, &block, peek::TAIL_BYTES, false, move |out| {
                // Parsed on the worker; only short strings cross to the main thread.
                let read = out.map(|o| (peek::last_line(&o.tail, o.partial, peek::LINE_MAX), peek::progress(&o.tail, o.partial), o.total));
                island::dispatch_after(0.0, move || on_peek_read(gen, read));
            })
        })
    });
    if !started {
        on_peek_read(gen, None);
    }
}

type PeekRead = Option<(Option<String>, Option<Progress>, u64)>;

fn on_peek_read(gen: u64, read: PeekRead) {
    let Some((act, id, first, key)) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        if d.peek_gen != gen {
            return None;
        }
        let p = d.peek.as_mut()?;
        p.reading = false;
        match read {
            Some((line, progress, total)) => {
                p.misses = 0;
                p.line = line.or(p.line.take());
                p.progress = progress;
                p.total = total;
                let (block, progress) = (p.block.clone(), p.progress.clone());
                // The Dev page's running row (after the borrow ends).
                island::dispatch_after(0.0, move || crate::dev_page::on_progress(&block, progress));
            }
            None => p.misses += 1,
        }
        let card = dyn_style::dev::running_card(&p.command, &p.label, p.line.as_deref(), p.progress.as_ref(), t);
        let act = card_activity(card, focus_click(&p.session, &p.block), Some(p.key));
        Some((act, p.id, p.id.is_none(), p.key))
    }) else {
        return;
    };
    if first && watching_block() {
        // The user is looking at that block in Rex: no card over it; look
        // again a little later (the "running" pill stays meanwhile).
        island::dispatch_after(PEEK_AFTER / 2.0, move || read_peek(gen));
        return;
    }
    if first {
        // The running card arrives (then rests as the pill); the "running"
        // pill stands down for it.
        let id = controller::show_activity_keyed(Kind::DevStatus, key, act, DEV_RUNNING_SECS);
        let pill = DEV.with(|d| {
            let mut d = d.borrow_mut();
            if let Some(p) = d.peek.as_mut() {
                p.id = Some(id);
            }
            d.running.take()
        });
        if let Some((pill, _)) = pill {
            controller::remove_activity(pill);
        }
    } else if let Some(id) = id {
        let shown = controller::activity_payload(id);
        if shown.as_ref().is_some_and(|s| s.text != act.text || s.detail != act.detail || s.ring != act.ring || s.command != act.command) {
            controller::update_activity(id, act);
        }
    }
    schedule_peek(gen, key);
}

/// The followed block is on screen with Rex in front (and "always show" off).
fn watching_block() -> bool {
    let (always, on_screen, source) = DEV.with(|d| {
        let d = d.borrow();
        let source = d.peek.as_ref().map(|p| CommandSource::Rex { session_id: p.session.clone(), block_id: p.block.clone(), label: String::new() });
        (d.rules.always_show, d.on_screen.clone(), source)
    });
    source.is_some_and(|s| !always && terminal_is_frontmost(&s, frontmost().as_deref(), on_screen.as_deref()))
}

/// The next read: often while the running card shows, slowly while only
/// the pill's progress ring needs it, else none (CPU idle until the card
/// or the next command).
fn schedule_peek(gen: u64, key: u64) {
    let Some((misses, progress, total)) = DEV.with(|d| d.borrow().peek.as_ref().map(|p| (p.misses, p.progress.is_some(), p.total))) else { return };
    if misses >= MAX_MISSES {
        return;
    }
    let card = island::with(|i| i.live_card_showing(key)).unwrap_or(false);
    let wait = if card {
        READ_CARD
    } else if progress {
        (READ_RING * (1.0 + total as f64 / (1 << 20) as f64)).min(READ_RING_MAX)
    } else {
        return;
    };
    island::dispatch_after(wait, move || read_peek(gen));
}

// ---------------------------------------------------------------- first error

/// This Mac's host name (`file://<host>/…` working directories), once.
fn local_host() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| {
        std::process::Command::new("/bin/hostname")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    })
}

/// A failed command in a known Rex block: read its tail once (with the
/// block's directory) and show the card with its first error; the card
/// shows without it if the read takes longer than [`ERROR_WAIT`]. Returns
/// whether the card is now pending here.
fn read_first_error(ev: &CommandEvent, key: u64, click: Option<String>, row: Option<u64>) -> bool {
    if !matches!(ev.exit, Some(code) if code != 0) || !peek_allowed() {
        return false;
    }
    let CommandSource::Rex { session_id, block_id, .. } = &ev.source else { return false };
    let token = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.next_token += 1;
        d.next_token
    });
    let (ev2, click2) = (ev.clone(), click.clone());
    let started = DEV.with(|d| {
        d.borrow().watcher.as_ref().is_some_and(|w| {
            w.read_output(session_id, block_id, peek::TAIL_BYTES, true, move |out| {
                // All parsing and file checks here, on the worker.
                let found = out.and_then(|o| {
                    let e = peek::first_error(&o.tail, o.partial)?;
                    let file = e.location.as_ref().and_then(|l| {
                        let dir = peek::pwd_dir(o.pwd.as_deref()?, local_host())?;
                        let path = peek::resolve(&dir, &l.path)?;
                        Some(OpenFile { dir, path, line: l.line, col: l.col })
                    });
                    Some((e, file))
                });
                island::dispatch_after(0.0, move || finish_failure(token, key, &ev2, click2, found, row));
            })
        })
    });
    if !started {
        return false;
    }
    PENDING.with(|p| p.borrow_mut().push(token));
    let ev = ev.clone();
    island::dispatch_after(ERROR_WAIT, move || finish_failure(token, key, &ev, click, None, None));
    true
}

thread_local! {
    /// Failure cards waiting for their first error (whichever of the read
    /// and the timeout comes first shows the card).
    static PENDING: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn finish_failure(token: u64, key: u64, ev: &CommandEvent, click: Option<String>, found: Option<(FirstError, Option<OpenFile>)>, row: Option<u64>) {
    let pending = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        let i = p.iter().position(|t| *t == token);
        i.map(|i| p.remove(i)).is_some()
    });
    if !pending {
        return;
    }
    let mut card = dyn_style::dev::command_card(ev, t);
    let mut click = click;
    if let Some((e, file)) = found {
        card = dyn_style::dev::with_error(card, &e);
        if let Some(f) = file {
            let tok = DEV.with(|d| {
                let mut d = d.borrow_mut();
                d.next_token += 1;
                let tok = d.next_token;
                if d.files.len() >= MAX_FILES {
                    d.files.remove(0);
                }
                d.files.push((tok, f));
                tok
            });
            click = Some(format!("{OPEN_PREFIX}{tok}"));
        }
        if let Some(row) = row {
            crate::dev_page::on_first_error(row, &e.message, click.clone());
        }
    }
    let act = Activity { logo: tool_logo(dyn_style::logo::for_command(&ev.name)), ..card_activity(card, click, None) };
    controller::show_activity_keyed(Kind::DevStatus, key, act, DEV_DONE_SECS);
}

/// Open a first error's file: checked again (still a regular file of an
/// openable kind inside its directory), then through Launch Services
/// (`NSWorkspace openURL`: the file's default app; nothing is executed),
/// or VS Code at its line when the setting says so.
fn open_file(f: &OpenFile) {
    use objc2_foundation::NSURL;
    let Some(path) = f.path.to_str().and_then(|p| peek::resolve(&f.dir, p)).filter(|p| *p == f.path) else { return };
    let ws = NSWorkspace::sharedWorkspace();
    if DEV.with(|d| d.borrow().vscode) {
        if let Some(url) = peek::vscode_url(&path, f.line, f.col).and_then(|u| NSURL::URLWithString(&NSString::from_str(&u))) {
            if ws.openURL(&url) {
                return;
            }
        }
    }
    if let Some(url) = NSURL::from_file_path(Path::new(&path)) {
        ws.openURL(&url);
    }
}

/// `--demo-command[=fail|progress|fail-error]`: a long build finished in a
/// Rex block (the jump hint shows; without the watcher a click only brings
/// Rex forward); `=fail`: tests failed in Terminal; `=progress`: the
/// running card of a build in a Rex block, its output moving on once;
/// `=fail-error`: a failed build in Rex with its first error. No shell, no
/// IPC, no Rex.
pub fn demo(kind: &str) {
    let rex = CommandSource::Rex { session_id: "session:demo".into(), block_id: "block:demo".into(), label: "api".into() };
    match kind {
        // Rex's Quick Terminal down / up: the island tucks and comes back.
        "quick-down" | "quick-up" => set_quick(kind == "quick-down"),
        // A scheduled card due now.
        "schedule" => on_schedule(dyn_core::schedule::ScheduleOp::Add(dyn_core::schedule::Scheduled {
            id: "demo".into(),
            at: unix_now(),
            text: "Stand-up in 5 minutes".into(),
            title: String::new(),
        })),
        "progress" => {
            let key = key_of("block:demo");
            let at = move |line: &str, done: u64| {
                let p = Progress { fraction: done as f32 / 432.0, label: format!("{done}/432") };
                let card = dyn_style::dev::running_card("cargo", "api", Some(line), Some(&p), t);
                card_activity(card, Some(format!("{FOCUS_PREFIX}demo")), Some(key))
            };
            let id = controller::show_activity_keyed(Kind::DevStatus, key, at("Compiling objc2-app-kit v0.3.2", 287), 600.0);
            island::dispatch_after(2.0, move || {
                controller::update_activity(id, at("Compiling twentysecond-dynamic v0.2.0 (/Users/someone/22nd-dynamic/app)", 431));
            });
        }
        "fail-error" => {
            let ev = CommandEvent { name: "cargo build --release".into(), exit: Some(101), duration_ms: Some(48_000), source: rex };
            let e = FirstError {
                message: "error[E0308]: mismatched types".into(),
                location: Some(peek::Location { path: "src/main.rs".into(), line: 42, col: Some(5) }),
            };
            let card = dyn_style::dev::with_error(dyn_style::dev::command_card(&ev, t), &e);
            controller::show_activity_keyed(Kind::DevStatus, key_of(&ev.name), card_activity(card, Some(format!("{OPEN_PREFIX}0")), None), 600.0);
        }
        _ => {
            let ev = if kind == "fail" {
                CommandEvent {
                    name: "cargo test --workspace".into(),
                    exit: Some(101),
                    duration_ms: Some(130_000),
                    source: CommandSource::Shell { term: "Apple_Terminal".into(), bundle: "com.apple.Terminal".into(), rex_block: String::new() },
                }
            } else {
                CommandEvent { name: "cargo build --release".into(), exit: Some(0), duration_ms: Some(214_000), source: rex }
            };
            let click = match &ev.source {
                CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
                CommandSource::Shell { .. } => None,
            };
            controller::show_activity_keyed(Kind::DevStatus, key_of(&ev.name), command_activity(&ev, click), 600.0);
        }
    }
}

/// A bundle id we activate on click (reverse-DNS characters only).
fn valid_bundle(b: &str) -> bool {
    !b.is_empty() && b.len() <= 200 && b.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn activate(bundle: &str) {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle));
    if let Some(app) = apps.iter().next() {
        #[allow(deprecated)]
        app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
    }
}

// ---------------------------------------------------------------- scheduled cards

/// A scheduled card stays this long (hover holds it, like a notice).
const SCHEDULE_SECS: f64 = 8.0;

thread_local! {
    /// `22nd-notify schedule`'s cards (`dyn_core::schedule`), read at launch.
    static SCHED: RefCell<Option<dyn_core::schedule::Schedule>> = const { RefCell::new(None) };
    /// Bumped on every arm: an older one-shot drops.
    static SCHED_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Launch: read the list, show what came due while the app was closed (at
/// most `LATE_MAX` late), arm for the next.
fn schedule_init() {
    if SCHED.with(|s| s.borrow().is_some()) {
        return;
    }
    SCHED.with(|s| *s.borrow_mut() = Some(dyn_core::schedule::load()));
    // Once the island is up (a card that came due while closed shows then).
    let gen = SCHED_GEN.with(|g| g.get());
    island::dispatch_after(3.0, move || {
        if SCHED_GEN.with(|g| g.get()) == gen {
            fire_schedule();
        }
    });
}

/// `22nd-notify schedule` added or cancelled a card (on the main queue).
pub fn on_schedule(op: dyn_core::schedule::ScheduleOp) {
    schedule_init();
    let changed = SCHED.with(|s| s.borrow_mut().as_mut().is_some_and(|s| s.apply(op, unix_now()) == Ok(true)));
    if changed {
        save_schedule();
    }
    fire_schedule();
}

fn save_schedule() {
    if let Some(s) = SCHED.with(|s| s.borrow().clone()) {
        if let Err(e) = dyn_core::schedule::save(&s) {
            eprintln!("22nd Dynamic: schedule: {e}");
        }
    }
}

/// Show what is due (one card), then arm one one-shot for the next.
fn fire_schedule() {
    let now = unix_now();
    let (due, next) = SCHED.with(|s| match s.borrow_mut().as_mut() {
        Some(s) => (s.take_due(now), s.next_at()),
        None => (Vec::new(), None),
    });
    if !due.is_empty() {
        save_schedule();
        if let Some((title, text)) = dyn_core::schedule::card(&due, t("schedule.title")) {
            let status = dyn_style::status::Status::Blocked;
            let (r, g, b, _) = status.tint();
            let a = Activity { icon: NOTICE_ICON.into(), text: title, tint: (r, g, b), status: Some(status), detail: Some(text), ..Default::default() };
            controller::show_activity_keyed(Kind::Notice, 0, a, SCHEDULE_SECS);
        }
    }
    let gen = SCHED_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    if let Some(at) = next {
        // A little past the second, so the card is due when it fires.
        island::dispatch_after(dyn_core::schedule::wait_for(at, now) + 0.2, move || {
            if SCHED_GEN.with(|g| g.get()) == gen {
                fire_schedule();
            }
        });
    }
}

/// A developer card was clicked. Returns whether `name` was ours.
pub fn action(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix(FOCUS_PREFIX) {
        if let Some((session, block)) = rest.split_once(' ') {
            // The one call that changes anything in Rex, on the user's click
            // (with the CLI the watcher already found: no search here).
            DEV.with(|d| d.borrow().watcher.as_ref().map(|w| w.focus(session, block)));
            // Opened: its card is seen.
            if let Some(seen) = DEV.with(|d| d.borrow().card_info.get(&key_of(block)).map(|c| c.seen_key.clone())) {
                dyn_rex::seen::mark(&seen);
            }
        }
        activate(REX_BUNDLE);
        return true;
    }
    if let Some(rest) = name.strip_prefix(LATER_PREFIX) {
        // The card goes and stays seen; the pane keeps its unread dot in Rex.
        if let Some((session, block)) = rest.split_once(' ') {
            let key = key_of(block);
            if let Some(seen) = DEV.with(|d| d.borrow().card_info.get(&key).map(|c| c.seen_key.clone())) {
                dyn_rex::seen::mark(&seen);
            }
            take_rex_card(key);
            let act = dyn_rex::DoAction::Later { block: block.to_string() };
            DEV.with(|d| d.borrow().watcher.as_ref().map(|w| w.perform(session, &act, |_| {})));
        }
        return true;
    }
    if let Some(rest) = name.strip_prefix(MUTE_PREFIX) {
        // Rex mutes the tab; the island keeps it quiet too (this run).
        if let Some((session, window)) = rest.split_once(' ') {
            let keys: Vec<u64> = DEV.with(|d| {
                let mut d = d.borrow_mut();
                if !d.muted.iter().any(|w| w == window) {
                    d.muted.push(window.to_string());
                }
                d.card_info.iter().filter(|(_, c)| c.window == window).map(|(k, _)| *k).collect()
            });
            keys.into_iter().for_each(take_rex_card);
            let act = dyn_rex::DoAction::Mute { window: window.to_string() };
            DEV.with(|d| d.borrow().watcher.as_ref().map(|w| w.perform(session, &act, |_| {})));
        }
        return true;
    }
    if let Some(port) = name.strip_prefix(PORT_OPEN_PREFIX) {
        open_port(port);
        dismiss_port(port);
        return true;
    }
    if let Some(port) = name.strip_prefix(PORT_DISMISS_PREFIX) {
        dismiss_port(port);
        return true;
    }
    if let Some(port) = name.strip_prefix(PORT_VISIT_PREFIX) {
        open_port(port);
        return true;
    }
    if let Some(tok) = name.strip_prefix(OPEN_PREFIX) {
        let file = tok.parse::<u64>().ok().and_then(|tok| DEV.with(|d| d.borrow().files.iter().find(|(t, _)| *t == tok).map(|(_, f)| f.clone())));
        if let Some(f) = file {
            open_file(&f);
        }
        return true;
    }
    if let Some(bundle) = name.strip_prefix(ACTIVATE_PREFIX) {
        if valid_bundle(bundle) {
            activate(bundle);
        }
        return true;
    }
    false
}

/// Studio's "Copy" buttons: the shell snippet for `shell` on the clipboard,
/// pointing at the bridge inside the app by its absolute path (nothing goes
/// into `PATH`). `false`: the app runs from App Translocation (nothing copied).
pub fn copy_snippet(shell: Shell) -> bool {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    let kind = match shell {
        Shell::Zsh | Shell::Bash => dyn_core::dev::SnippetShell::Posix,
        Shell::Fish => dyn_core::dev::SnippetShell::Fish,
    };
    // A development build without the bridge beside it: the plain snippet (PATH).
    let text = match crate::agents::bridge_path() {
        Some(p) => match dyn_core::dev::snippet_with_bridge(kind, shell.snippet(), &p.to_string_lossy()) {
            Ok(t) => t,
            Err(_) => return false,
        },
        None => shell.snippet().to_string(),
    };
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(&text), unsafe { NSPasteboardTypeString });
    true
}

/// The shells with an integration snippet (`assets/shell/`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Zsh,
    Bash,
    Fish,
}

impl Shell {
    pub const ALL: [Shell; 3] = [Shell::Zsh, Shell::Bash, Shell::Fish];

    pub fn name(self) -> &'static str {
        match self {
            Shell::Zsh => "zsh",
            Shell::Bash => "bash",
            Shell::Fish => "fish",
        }
    }

    pub fn snippet(self) -> &'static str {
        match self {
            Shell::Zsh => include_str!("../../assets/shell/22nd-notify.zsh"),
            Shell::Bash => include_str!("../../assets/shell/22nd-notify.bash"),
            Shell::Fish => include_str!("../../assets/shell/22nd-notify.fish"),
        }
    }
}
