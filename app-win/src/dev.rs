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
//! Dev server ports (`developer.ports`): a card per (block, port)
//! appearance — a banner with Open (the meeting card's button) over
//! "vite · web"; Open runs `ShellExecuteW` "open" on `http://localhost:<port>/`
//! built from the checked number only. Remote hosts (`developer.hosts`,
//! opt-in): one `rex -S <label> events` per typed host that Rex itself lists
//! (`dyn_core::rex_hosts::known_only`); their cards carry the host's label
//! and their ports show without Open.
//!
//! Running peek, progress and first error (`developer.rex_output`): the one
//! Rex block running one command for 10 s gets a live running card (its
//! last output line, progress counter and bar), which rests as a pill with a
//! level bar; a failed command's card gets its first error line. Reads go
//! through `Hub::read_output` on a worker thread (`dyn_core::peek` parses
//! there). A click on an error opens its file only after
//! `dyn_core::peek::resolve` (canonical, inside the block's directory, a
//! regular file of an allowed kind), checked again on the click, with
//! `ShellExecuteW` "open" on the path, or a `vscode://file/…` link with
//! `developer.open_in_vscode`. Nothing from the output is run.
//!
//! Rex running: Windows has no app launch notification here, so the watcher
//! is told Rex runs from the start and waits out its reconnect back-off
//! (3 s → 60 s) while no Rex server answers; a Rex window coming to the
//! front ends the back-off at once (a `EVENT_SYSTEM_FOREGROUND` hook on the
//! UI thread, only while not connected).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use dyn_core::activity::{Kind, DEV_DONE_SECS, DEV_RUNNING_SECS, DEV_WAITING_SECS};
use dyn_core::dev::{key_of, terminal_is_frontmost, CommandEvent, CommandSource, DevEvent, DoneMerger};
use dyn_core::peek::{self, FirstError, Progress};
use dyn_core::rex::{RexState, RunningBlock, StatusChange};
use dyn_core::rex_ports::{self, PortCard};
use dyn_core::{Banner, BannerTarget};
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
    ports_on: bool,
    /// Port cards by (block, port): their banner ids.
    ports: HashMap<(String, u16), u64>,
    /// Banner ids for port cards (a range clear of toasts' and meetings').
    next_banner: u64,
    /// `developer.hosts` as typed (watched once Rex lists them).
    hosts_wanted: Vec<String>,
    /// The owner's Rex hosts (`rex hosts --json`): `None` until read, or
    /// when Rex did not answer.
    hosts: Option<Vec<String>>,
    /// A hosts read is running.
    hosts_reading: bool,
    /// `developer.rex_output`: the running peek and first errors.
    output_on: bool,
    /// `developer.open_in_vscode`.
    vscode: bool,
    /// The one Rex block whose running command is followed.
    peek: Option<Peek>,
    /// Bumped whenever the peek starts or ends: stale timers and reads drop.
    peek_gen: u64,
    /// Files first errors named, by click token (the newest few).
    files: Vec<(u64, OpenFile)>,
    next_token: u64,
    /// Failure cards waiting for their first error (the read or the timeout shows it).
    pending: Vec<u64>,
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
}

/// A command running in one Rex block, and what its output said last.
struct Peek {
    session: String,
    block: String,
    label: String,
    command: String,
    /// Its keyed slot (`key_of(block)`).
    key: u64,
    /// Its arbiter entry, once the running card was shown.
    id: Option<u64>,
    /// The card shows (else its pill).
    card: bool,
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
/// ... and while only the pill's level bar needs them (slower for a long
/// output: each read formats it whole in Rex).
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
    static MERGE_T: ui::OneShot = const { ui::OneShot::new() };
    /// The paired working side's next elapsed-minute change.
    static ELAPSED_T: ui::OneShot = const { ui::OneShot::new() };
    static EPOCH: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Side by side: a working side (agents, Rex running) counts its minutes
/// from `since` (controller clock): one one-shot at the next change of
/// `3m`, which refreshes (no 1 Hz tick). `None`: nothing counts, disarm.
pub fn arm_elapsed(since: Option<f64>, now: f64) {
    ELAPSED_T.with(|t| match since {
        // Just past the boundary, so the refresh reads the new minute.
        Some(s) => t.schedule((dyn_core::pair::next_elapsed_change(s, now) - now).max(0.0) + 0.05, crate::controller::refresh),
        None => t.cancel(),
    });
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
    // Scheduled cards are kept whatever the settings (read once).
    schedule_init();
    let dv = &cfg.developer;
    let (start, stopped) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rules = dv.rules();
        d.long_on = dv.long_commands;
        d.lang = cfg.system.language;
        d.ports_on = dv.ports;
        d.output_on = dv.rex_output;
        d.vscode = dv.open_in_vscode;
        d.hosts_wanted = dv.hosts.clone();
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
        // Done / Error the user saw stay seen across relaunches.
        if let Some(dir) = dyn_core::paths::data_dir() {
            dyn_rex::seen::init(dir.join("rex-seen.txt"));
        }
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
        set_quick(None);
    }
    if start {
        refresh_hosts();
    }
    if !stopped && !dv.rex_output && DEV.with(|d| d.borrow().peek.is_some()) {
        // Output off: the running card goes, the pill comes back.
        end_peek();
        let blocks = DEV.with(|d| d.borrow().last_running.clone());
        on_running(&blocks);
    }
    sync_remotes();
    if !dv.ports {
        clear_ports();
    }
}

/// Watch the typed hosts Rex lists (none while Rex is off; dropping a
/// host's watcher kills its `rex events` child).
fn sync_remotes() {
    DEV.with(|d| {
        let mut d = d.borrow_mut();
        let want = dyn_core::rex_hosts::known_only(&d.hosts_wanted, d.hosts.as_deref());
        if let Some(h) = d.hub.as_mut() {
            if h.remotes() != want {
                h.set_remotes(&want);
            }
        }
    });
}

/// Read the owner's Rex hosts off the UI thread (`rex hosts --json`, bounded
/// by the CLI's timeout), then watch the typed ones it lists.
pub fn refresh_hosts() {
    let busy = DEV.with(|d| std::mem::replace(&mut d.borrow_mut().hosts_reading, true));
    if busy {
        return;
    }
    let spawned = std::thread::Builder::new().name("rex-hosts".into()).spawn(|| {
        let hosts = dyn_rex::list_hosts();
        ui::post_from_any(move || {
            DEV.with(|d| {
                let mut d = d.borrow_mut();
                d.hosts_reading = false;
                if hosts.is_some() {
                    d.hosts = hosts;
                }
            });
            sync_remotes();
            crate::controller::publish_live();
        });
    });
    if spawned.is_err() {
        DEV.with(|d| d.borrow_mut().hosts_reading = false);
    }
}

/// Studio's line under Remote hosts: the hosts Rex lists, none yet, or no answer.
pub fn hosts_line(lang: Language) -> String {
    let tr = t(lang);
    match DEV.with(|d| d.borrow().hosts.clone()) {
        None => tr("dev.hosts.unknown").to_string(),
        Some(h) if h.is_empty() => tr("dev.hosts.none").to_string(),
        Some(h) => tr("dev.hosts.known").replace("{list}", &h.join(", ")),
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
    ELAPSED_T.with(|t| t.cancel());
    SCHED_T.with(|t| t.cancel());
}

// ---------------------------------------------------------------- Rex Quick Terminal

/// Rex's Quick Terminal is down over the top edge: its window, and the
/// hook that hears it hide (scoped to Rex's process; 0 for the demo).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Quick {
    hwnd: isize,
    hook: isize,
}

thread_local! {
    static QUICK: Cell<Option<Quick>> = const { Cell::new(None) };
}

/// The island is tucked for Rex's Quick Terminal (the controller ORs it
/// into the fullscreen hide).
pub fn quick_terminal_down() -> bool {
    QUICK.with(|q| q.get().is_some())
}

/// A window as `dyn_core::rex::quick_terminal_down` reads it (`None`:
/// hidden or minimised).
fn rex_window(hwnd: HWND) -> Option<dyn_core::rex::RexWindow> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, GetWindowRect, GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    // SAFETY: plain reads of a window handle that may have gone (each call checks it).
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut buf = [0u16; 128];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        Some(dyn_core::rex::RexWindow {
            x: f64::from(r.left),
            y: f64::from(r.top),
            w: f64::from(r.right - r.left),
            h: f64::from(r.bottom - r.top),
            floating: ex & (WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0) != 0,
            title: String::from_utf16_lossy(&buf[..n.min(buf.len())]),
        })
    }
}

/// The monitor a window is on (`x, y, w, h`, pixels).
fn monitor_of(hwnd: HWND) -> Option<(f64, f64, f64, f64)> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    // SAFETY: MONITORINFO sized for the call; the handle comes from MonitorFromWindow.
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return None;
        }
        let r = mi.rcMonitor;
        Some((f64::from(r.left), f64::from(r.top), f64::from(r.right - r.left), f64::from(r.bottom - r.top)))
    }
}

fn is_quick_window(hwnd: HWND) -> bool {
    match (rex_window(hwnd), monitor_of(hwnd)) {
        (Some(w), Some(screen)) => dyn_core::rex::quick_terminal_down(&[w], screen),
        _ => false,
    }
}

/// Look again (on each foreground change while Rex is watched, a Rex toggle
/// event, the Quick Terminal's window hiding): the front Rex window, or the
/// one held, is the Quick Terminal down over the top edge → tuck the island
/// (the fullscreen hide path); gone → bring it back. Reads one or two
/// windows per event; nothing polls.
fn check_quick_terminal() {
    if !rex_on() {
        set_quick(None);
        return;
    }
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    // SAFETY: no arguments.
    let fg = unsafe { GetForegroundWindow() };
    let held = QUICK.with(|q| q.get()).filter(|q| q.hwnd != 0).map(|q| HWND(q.hwnd as *mut _));
    let front_rex = !fg.is_invalid() && dyn_win_notify::foreground_exe().is_some_and(|e| dyn_core::dev::is_rex_exe(&e));
    let down = front_rex.then_some(fg).into_iter().chain(held).find(|h| is_quick_window(*h));
    set_quick(down);
}

extern "system" fn on_quick_hidden(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    use windows::Win32::UI::WindowsAndMessaging::OBJID_WINDOW;
    if object == OBJID_WINDOW.0 && QUICK.with(|q| q.get().is_some_and(|q| q.hwnd == hwnd.0 as isize)) {
        ui::post(check_quick_terminal);
    }
}

/// Hold `down` (the Quick Terminal's window) or let go, and tuck / bring
/// back the island when that changes.
fn set_quick(down: Option<HWND>) {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE};
    let was = QUICK.with(|q| q.get());
    let want = down.map(|h| h.0 as isize);
    if was.map(|q| q.hwnd) == want {
        return;
    }
    if let Some(q) = was.filter(|q| q.hook != 0) {
        // SAFETY: our own hook handle.
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(q.hook as *mut _));
        }
    }
    let next = down.map(|h| {
        let mut pid = 0u32;
        // SAFETY: a window handle; the pid is written to our local.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        // Destroy / show / hide of Rex's own windows only (out of context).
        let hook = if pid == 0 {
            0
        } else {
            // SAFETY: a static callback; unhooked above or when it goes.
            let hk = unsafe { SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_quick_hidden), pid, 0, WINEVENT_OUTOFCONTEXT) };
            if hk.is_invalid() {
                0
            } else {
                hk.0 as isize
            }
        };
        Quick { hwnd: h.0 as isize, hook }
    });
    QUICK.with(|q| q.set(next));
    if was.is_some() != next.is_some() {
        apply_quick_tuck();
    }
}

/// The island's hide follows fullscreen OR the Quick Terminal.
fn apply_quick_tuck() {
    let fullscreen = with_system(|sys| (Reaction::default(), sys.suppressed()));
    let down = quick_terminal_down();
    if let Some(Err(e)) = crate::controller::with_island(|i| i.set_suppressed(fullscreen || down)) {
        eprintln!("22nd Dynamic: quick terminal tuck: {e}");
    }
}

/// `demo-command:quick-down` / `:quick-up` (debug): the tuck as for a Quick
/// Terminal window pinned to the top (no Rex needed).
#[cfg(debug_assertions)]
fn demo_quick(down: bool) {
    let w = dyn_core::rex::RexWindow { x: 0.0, y: 0.0, w: 1920.0, h: 432.0, floating: true, title: String::new() };
    let tuck = down && dyn_core::rex::quick_terminal_down(&[w], (0.0, 0.0, 1920.0, 1080.0));
    let was = QUICK.with(|q| q.replace(tuck.then_some(Quick { hwnd: 0, hook: 0 })));
    if let Some(q) = was.filter(|q| q.hook != 0) {
        // SAFETY: our own hook handle.
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(q.hook as *mut _));
        }
    }
    apply_quick_tuck();
}

// ---------------------------------------------------------------- Rex in front

extern "system" fn on_foreground(_: HWINEVENTHOOK, event: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if event != EVENT_SYSTEM_FOREGROUND {
        return;
    }
    // Rex's Quick Terminal dropping (it takes the focus) or going.
    ui::post(check_quick_terminal);
    // Connected: a Rex window coming to the front shows its panes; their
    // cards close (Rex's rule: they clear when you look at their pane).
    if DEV.with(|d| d.try_borrow().map(|d| d.connected && !d.card_info.is_empty()).unwrap_or(false)) {
        ui::post(retract_viewed);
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
        DevEvent::RexOnScreen(blocks) => {
            let first = DEV.with(|d| {
                let mut d = d.borrow_mut();
                // Only this machine's server reports what is on screen: connected.
                d.on_screen = Some(blocks);
                !std::mem::replace(&mut d.connected, true)
            });
            if first {
                // Rex answers now: its hosts too.
                refresh_hosts();
            }
            retract_viewed();
        }
        DevEvent::RexNotice(n) => {
            remember_block(&n.session_id, &n.block_id, &n.label);
            on_notice(&n);
        }
        DevEvent::RexGone => {
            DEV.with(|d| {
                let mut d = d.borrow_mut();
                d.on_screen = None;
                d.connected = false;
            });
            clear_rex();
        }
        // A script toggled it: look once its window has moved (no event for the hotkey).
        DevEvent::RexQuickTerminal => {
            ui::dispatch_after(0.4, check_quick_terminal);
        }
        DevEvent::PortOpened(card) => on_port(&card),
        DevEvent::PortClosed { block_id, port } => {
            crate::dev_page::on_port_closed(&block_id, port);
            if let Some(id) = DEV.with(|d| d.borrow_mut().ports.remove(&(block_id, port))) {
                take_port_card(id);
            }
        }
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
        remove(id);
    }
    clear_ports();
}

// ---------------------------------------------------------------- ports

/// A port card's banner hint: `rex-port:<banner id>` (the banner tells the
/// clicks which card it is; nothing from Rex travels in it).
const PORT_HINT: &str = "rex-port:";
/// How long a port card stays.
const PORT_SECS: f64 = 8.0;

/// The banner is a port card (`crate::banner_view` labels its button Open).
pub fn is_port_banner(b: &Banner) -> bool {
    b.target.hint.starts_with(PORT_HINT)
}

fn clear_ports() {
    crate::dev_page::clear_ports();
    let ids: Vec<u64> = DEV.with(|d| d.borrow_mut().ports.drain().map(|(_, id)| id).collect());
    for id in ids {
        take_port_card(id);
    }
}

/// The port card with banner id `id` goes, if it is the one showing.
fn take_port_card(id: u64) {
    with_system(|sys| {
        let shown = sys.banner().is_some_and(|b| b.id == id && is_port_banner(b));
        (if shown { sys.dismiss_banner() } else { Reaction::default() }, ())
    });
}

/// A dev server port opened: its card, once (`dyn_core::rex_ports`).
fn on_port(card: &PortCard) {
    let on = DEV.with(|d| {
        let d = d.borrow();
        d.rex_on && d.ports_on
    });
    if !on {
        return;
    }
    crate::dev_page::on_port_opened(card);
    let b = port_banner(card);
    let id = b.id;
    with_system(|sys| (sys.offer_card(b, PORT_SECS), ()));
    DEV.with(|d| d.borrow_mut().ports.insert((card.block_id.clone(), card.port), id));
}

/// The port card as a banner: "localhost:5173" over "vite · web", the
/// globe badge, Open (this machine's ports only) and ×.
fn port_banner(card: &PortCard) -> Banner {
    let id = DEV.with(|d| {
        let mut d = d.borrow_mut();
        if d.next_banner == 0 {
            d.next_banner = u64::MAX / 4 * 3;
        }
        d.next_banner += 1;
        d.next_banner
    });
    let (r, g, b, _) = dyn_style::status::Status::Blocked.tint();
    let rgb24 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    Banner {
        id,
        app: t(lang())("dev.page.ports").to_string(),
        title: card.title(),
        body: card.subtitle(),
        icon: None,
        accent: (rgb24(r) << 16) | (rgb24(g) << 8) | rgb24(b),
        badge: globe_badge(),
        unread: 0,
        target: BannerTarget { window: 0, hint: format!("{PORT_HINT}{id}") },
        otp: None,
        // The only link: built from the port number (`rex_ports::open_url`).
        join: card.openable().then(|| rex_ports::open_url(card.port)).flatten(),
        update: false,
    }
}

/// The port card's badge: the globe (`icons::glyph_str`, a vector mark).
fn globe_badge() -> &'static str {
    static BADGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    BADGE.get_or_init(|| Box::leak(crate::icons::glyph_str("globe").into_boxed_str()))
}

/// The port the shown port card is for, if one shows: (port, openable).
fn shown_port() -> Option<(u16, bool)> {
    let b = with_system(|sys| (Reaction::default(), sys.banner().filter(|b| is_port_banner(b)).cloned()))?;
    let port = DEV.with(|d| d.borrow().ports.iter().find(|(_, id)| **id == b.id).map(|((_, p), _)| *p));
    // A demo card is not tracked: its link names the port.
    let port = port.or_else(|| b.join.as_deref().and_then(port_of_url))?;
    Some((port, b.join.is_some()))
}

/// The port of a link we built (`http://localhost:<port>/`).
fn port_of_url(url: &str) -> Option<u16> {
    url.strip_prefix("http://localhost:").and_then(|r| r.strip_suffix('/')).and_then(rex_ports::parse_port)
}

/// The island shows a port card (its clicks open / dismiss it).
pub fn port_card_shown() -> bool {
    with_system(|sys| (Reaction::default(), sys.banner().is_some_and(is_port_banner)))
}

/// A click on the shown port card: Open (`open`) or the ×.
pub fn port_clicked(open: bool) {
    let Some((port, openable)) = shown_port() else { return };
    run(&if open && openable { DevAction::PortOpen(port) } else { DevAction::PortDismiss(port) });
}

/// Open `http://localhost:<port>/` in the default browser: the link is built
/// from the checked number only, never from text Rex sent; `ShellExecuteW`
/// "open" on that URL (no shell, nothing else passed).
fn open_port(port: u16) {
    let Some(url) = rex_ports::open_url(port) else { return };
    shell_open(&url);
}

/// `ShellExecuteW(open)` on a URL or a path we built and checked.
/// `DYN_OPEN_DRY_RUN` set: only log it.
fn shell_open(target: &str) -> bool {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {target}");
        return true;
    }
    allow_foreground();
    let h = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
    // Success is a value above 32.
    h.0 as isize > 32
}

/// The port card for `port` goes (opened or dismissed).
fn dismiss_port(port: u16) {
    let ids: Vec<u64> = DEV.with(|d| {
        let mut d = d.borrow_mut();
        let keys: Vec<(String, u16)> = d.ports.keys().filter(|(_, p)| *p == port).cloned().collect();
        keys.iter().filter_map(|k| d.ports.remove(k)).collect()
    });
    if ids.is_empty() {
        // A demo card is not tracked: the port card showing goes.
        with_system(|sys| (if sys.banner().is_some_and(is_port_banner) { sys.dismiss_banner() } else { Reaction::default() }, ()));
    }
    for id in ids {
        take_port_card(id);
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
    crate::dev_page::on_running(&shown);
    follow_peek(&shown);
    let prev = DEV.with(|d| d.borrow().running.clone());
    // The running card / its pill stands for the one command: no second pill.
    let peeking = DEV.with(|d| d.borrow().peek.as_ref().is_some_and(|p| p.id.is_some()));
    if shown.is_empty() || peeking {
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
    if rex_on() {
        show_status(ch);
    }
}

fn show_status(ch: &StatusChange) {
    let key = key_of(&ch.block_id);
    let lang = lang();
    let Some(card) = dyn_style::dev::rex_card(ch, t(lang)) else {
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
    // Don't notify what the user is looking at (the block on screen while a
    // Rex window is in front; other tabs and sessions still get their card).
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
    let secs = if ch.state == RexState::Blocked { DEV_WAITING_SECS } else { DEV_DONE_SECS };
    let activity = card_activity(&card);
    let click = focus_click(&ch.session_id, &ch.block_id);
    let id = show(Kind::DevStatus, key, activity, secs, click);
    let info = RexCard {
        id,
        session: ch.session_id.clone(),
        block: ch.block_id.clone(),
        seen_key: ch.seen_key.clone(),
        window: ch.window_id.clone(),
    };
    DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rex_cards.insert(key, id);
        d.card_info.insert(key, info);
    });
    // `show` drew the card before its info was known (`card_actions` found
    // nothing): with Remote Control already known on, redraw it now with
    // Later / Mute (same id and dwell).
    if dyn_rex::remote_control() == Some(true) {
        crate::controller::with_island(|i| i.redraw_alert());
    }
    probe_remote_control(&ch.session_id, &ch.block_id);
}

/// Block `key`'s Rex card goes (if up).
fn take_rex_card(key: u64) {
    let id = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.card_info.remove(&key);
        d.rex_cards.remove(&key)
    });
    if let Some(id) = id {
        remove(id);
    }
}

/// A Rex card asks Rex whether it takes client actions (Remote Control):
/// the first card of the run, and after a refusal the next card once the
/// back-off ran out (`dyn_rex::reprobe_due`: the user may have followed the
/// hint). Later / Mute show only if it does; if not, Studio › System ›
/// Developer says how to turn it on. Never polled.
fn probe_remote_control(session: &str, block: &str) {
    DEV.with(|d| {
        if let Some(h) = d.borrow().hub.as_ref() {
            h.probe_remote_control(session, block, |_| {
                ui::post_from_any(|| {
                    // The card up redraws with (or without) its buttons, same
                    // id and dwell; the Studio hint follows.
                    crate::controller::with_island(|i| i.redraw_alert());
                    crate::controller::publish_live();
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

/// The card's Later / Mute (for the alert card's trailing buttons): only on
/// a Rex status card, and only once Rex said it takes client actions.
pub fn card_actions(id: u64) -> Option<(DevAction, Option<DevAction>)> {
    if dyn_rex::remote_control() != Some(true) {
        return None;
    }
    let c = DEV.with(|d| d.borrow().card_info.values().find(|c| c.id == id).cloned())?;
    let later = DevAction::later(&c.session, &c.block)?;
    Some((later, DevAction::mute(&c.session, &c.window)))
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

/// The Rex pane behind an agent card `id` (the hook's `$REX_BLOCK`).
fn agent_pane(id: u64) -> Option<DevAction> {
    let links: Vec<(u64, String)> = DEV.with(|d| d.borrow().agent_blocks.iter().map(|(k, b)| (k, b.to_string())).collect());
    let (_, block) = links.into_iter().find(|(key, _)| with_system(|sys| (Reaction::default(), sys.agent_card(*key))) == Some(id))?;
    let session = DEV.with(|d| d.borrow().rex_blocks.get(&block).map(|(s, _)| s.clone())).unwrap_or_default();
    DevAction::focus(&session, &block)
}

/// A terminal's own notification or bell (`desktop_notification`, `bell`):
/// a short card, attributed to its pane, unless that pane already has a card
/// (Rex's or an agent's) or the user is looking at it.
fn on_notice(n: &dyn_core::rex::RexNotice) {
    if rex_on() {
        show_notice(n);
    }
}

fn show_notice(n: &dyn_core::rex::RexNotice) {
    let key = key_of(&n.block_id);
    let (covered, carded, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        // A tab muted from a card stays quiet for its notices and bells too.
        let muted = !n.window_id.is_empty() && d.muted.contains(&n.window_id);
        (d.agent_blocks.covers(&n.block_id) || muted, d.rex_cards.get(&key).is_some_and(|id| live(*id)), d.on_screen.clone())
    });
    let source = CommandSource::Rex { session_id: n.session_id.clone(), block_id: n.block_id.clone(), label: String::new() };
    if covered || carded || terminal_is_frontmost(&source, frontmost().as_deref(), on_screen.as_deref()) {
        return;
    }
    let tr = t(lang());
    let (title, sub) = if n.bell {
        (n.label.clone(), tr("dev.rex.bell").to_string())
    } else if n.title.is_empty() {
        (n.body.clone(), n.label.clone())
    } else {
        (n.title.clone(), [n.body.as_str(), n.label.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · "))
    };
    let (r, g, b, _) = dyn_style::status::Status::Blocked.tint();
    let text = format!("{}{} · {}", crate::polish::DEV_MARK, title, sub);
    let a = Activity { icon: NOTICE_ICON.into(), text, level: None, tint: (r, g, b), command: None, id: 0 };
    show(Kind::DevStatus, key, a, DEV_DONE_SECS, focus_click(&n.session_id, &n.block_id));
}

/// A terminal notification's / bell's glyph (`polish::alert_for` reads it as attention).
pub const NOTICE_ICON: &str = "bell.badge";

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
    let shown = rules.should_show(ev, front);
    let resolved = in_known_block(ev);
    let ev = resolved.as_ref().unwrap_or(ev);
    let click = match &ev.source {
        CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
        CommandSource::Shell { .. } => None,
    };
    // The Dev page lists it whether or not a card shows.
    let row = crate::dev_page::on_command_done(ev, click.as_ref());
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
    let hint = click.as_ref().is_some_and(DevAction::is_focus);
    let a = crate::glance::command_activity(ev, lang(), hint, logos());
    show(Kind::DevStatus, key, a, DEV_DONE_SECS, click);
}

// ---------------------------------------------------------------- running peek

fn peek_allowed() -> bool {
    DEV.with(|d| {
        let d = d.borrow();
        d.output_on && d.rex_on && d.hub.is_some()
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
            card: false,
            line: None,
            progress: None,
            total: 0,
            reading: false,
            misses: 0,
        });
        d.peek_gen
    });
    // Nothing is read for a short command.
    ui::dispatch_after(PEEK_AFTER, move || read_peek(gen));
}

/// Stop following: its running card / pill goes (the "running" pill comes
/// back on the next `RexRunning`).
fn end_peek() {
    let id = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.peek_gen += 1;
        d.peek.take().and_then(|p| p.id)
    });
    if let Some(id) = id {
        remove(id);
    }
}

fn end_peek_of(block: &str) {
    if DEV.with(|d| d.borrow().peek.as_ref().is_some_and(|p| p.block == block)) {
        end_peek();
    }
}

/// Read the followed block's tail (off the UI thread), one read at a time.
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
        d.borrow().hub.as_ref().is_some_and(|h| {
            h.read_output(&session, &block, peek::TAIL_BYTES, false, move |out| {
                // Parsed on the worker; only short strings cross to the UI thread.
                let read = out.map(|o| (peek::last_line(&o.tail, o.partial, peek::LINE_MAX), peek::progress(&o.tail, o.partial), o.total));
                ui::post_from_any(move || on_peek_read(gen, read));
            })
        })
    });
    if !started {
        on_peek_read(gen, None);
    }
}

type PeekRead = Option<(Option<String>, Option<Progress>, u64)>;

/// The followed command as its running card (`card`) or its pill (the
/// command, the progress as a level bar).
fn peek_activity(p: &Peek, card: bool) -> Activity {
    if !card {
        return Activity {
            icon: dyn_style::dev::RUNNING_ICON.into(),
            text: dyn_core::dev::ellipsize(&p.command, dyn_core::dev::NAME_MAX),
            level: p.progress.as_ref().map(|g| g.fraction.clamp(0.0, 1.0)),
            tint: dyn_style::dev::running_tint(),
            command: None,
            id: 0,
        };
    }
    // Called inside `DEV`'s borrow (`on_peek_read`): the language from the settings.
    let lang = settings::read(|c| c.system.language);
    let c = dyn_style::dev::running_card(&p.command, &p.label, p.line.as_deref(), p.progress.as_ref(), t(lang));
    let logo = dyn_style::logo::for_program(&p.command).filter(|_| logos()).map(|l| l.token());
    let hints = crate::glance::CardHints { focus: DevAction::focus(&p.session, &p.block).is_some(), open: false };
    crate::glance::card_activity(c, hints, true, logo)
}

fn on_peek_read(gen: u64, read: PeekRead) {
    let Some((act, id, key, session, block)) = DEV.with(|d| {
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
                // The Dev page's running row (after the borrow ends).
                let (block, progress) = (p.block.clone(), p.progress.clone());
                ui::post(move || crate::dev_page::on_progress(&block, progress));
            }
            None => p.misses += 1,
        }
        let card = p.id.is_none() || p.card;
        Some((peek_activity(p, card), p.id, p.key, p.session.clone(), p.block.clone()))
    }) else {
        return;
    };
    match id {
        None if watching_block() => {
            // The user is looking at that block in Rex: no card over it; look
            // again a little later (the "running" pill stays meanwhile).
            ui::dispatch_after(PEEK_AFTER / 2.0, move || read_peek(gen));
            return;
        }
        None => {
            // The running card arrives (then rests as the pill); the "running"
            // pill stands down for it.
            let id = show(Kind::DevStatus, key, act, DEV_RUNNING_SECS, DevAction::focus(&session, &block));
            let pill = DEV.with(|d| {
                let mut d = d.borrow_mut();
                if let Some(p) = d.peek.as_mut() {
                    p.id = Some(id);
                    p.card = true;
                }
                d.running.take()
            });
            if let Some((pill, _)) = pill {
                remove(pill);
            }
            ui::dispatch_after(PEEK_CARD_DWELL, move || rest_peek(gen));
        }
        Some(id) => {
            with_system(|sys| (sys.update_activity(id, act), ()));
        }
    }
    schedule_peek(gen);
}

/// The running card's dwell ended: it rests as the pill (not while hovered).
fn rest_peek(gen: u64) {
    if with_system(|sys| (Reaction::default(), sys.hovered())) {
        ui::dispatch_after(1.0, move || rest_peek(gen));
        return;
    }
    let Some((id, act)) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        if d.peek_gen != gen {
            return None;
        }
        let p = d.peek.as_mut()?;
        p.card = false;
        Some((p.id?, peek_activity(p, false)))
    }) else {
        return;
    };
    with_system(|sys| (sys.update_activity(id, act), ()));
}

/// The followed block is on screen with a Rex window in front (and "always show" off).
fn watching_block() -> bool {
    let (always, on_screen, source) = DEV.with(|d| {
        let d = d.borrow();
        let source = d.peek.as_ref().map(|p| CommandSource::Rex { session_id: p.session.clone(), block_id: p.block.clone(), label: String::new() });
        (d.rules.always_show, d.on_screen.clone(), source)
    });
    source.is_some_and(|s| !always && terminal_is_frontmost(&s, frontmost().as_deref(), on_screen.as_deref()))
}

/// The next read: often while the running card shows, slowly while only
/// the pill's level bar needs it, else none (idle until the next command).
fn schedule_peek(gen: u64) {
    let Some((misses, card, progress, total)) =
        DEV.with(|d| d.borrow().peek.as_ref().map(|p| (p.misses, p.card, p.progress.is_some(), p.total)))
    else {
        return;
    };
    if misses >= MAX_MISSES {
        return;
    }
    let wait = if card {
        READ_CARD
    } else if progress {
        (READ_RING * (1.0 + total as f64 / (1 << 20) as f64)).min(READ_RING_MAX)
    } else {
        return;
    };
    ui::dispatch_after(wait, move || read_peek(gen));
}

// ---------------------------------------------------------------- first error

/// This PC's name (`file://<host>/…` working directories), once.
fn local_host() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| std::env::var("COMPUTERNAME").unwrap_or_default())
}

/// A failed command in a known Rex block: read its tail once (with the
/// block's directory) and show the card with its first error; the card
/// shows without it if the read takes longer than [`ERROR_WAIT`]. Returns
/// whether the card is now pending here.
fn read_first_error(ev: &CommandEvent, key: u64, click: Option<DevAction>, row: Option<u64>) -> bool {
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
        d.borrow().hub.as_ref().is_some_and(|h| {
            h.read_output(session_id, block_id, peek::TAIL_BYTES, true, move |out| {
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
                ui::post_from_any(move || finish_failure(token, key, &ev2, click2, found, row));
            })
        })
    });
    if !started {
        return false;
    }
    DEV.with(|d| d.borrow_mut().pending.push(token));
    let ev = ev.clone();
    ui::dispatch_after(ERROR_WAIT, move || finish_failure(token, key, &ev, click, None, None));
    true
}

fn finish_failure(
    token: u64,
    key: u64,
    ev: &CommandEvent,
    click: Option<DevAction>,
    found: Option<(FirstError, Option<OpenFile>)>,
    row: Option<u64>,
) {
    let pending = DEV.with(|d| {
        let mut d = d.borrow_mut();
        let i = d.pending.iter().position(|t| *t == token);
        i.map(|i| d.pending.remove(i)).is_some()
    });
    if !pending {
        return;
    }
    let mut card = dyn_style::dev::command_card(ev, t(lang()));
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
            click = Some(DevAction::OpenFile(tok));
        }
        if let Some(row) = row {
            crate::dev_page::on_first_error(row, &e.message, click.as_ref());
        }
    }
    let hints = crate::glance::CardHints {
        focus: click.as_ref().is_some_and(DevAction::is_focus),
        open: matches!(click, Some(DevAction::OpenFile(_))),
    };
    let logo = dyn_style::logo::for_command(&ev.name).filter(|_| logos()).map(|l| l.token());
    show(Kind::DevStatus, key, crate::glance::card_activity(card, hints, false, logo), DEV_DONE_SECS, click);
}

/// Open a first error's file: checked again (still a regular file of an
/// openable kind inside its directory), then `ShellExecuteW` "open" on the
/// path (its default app; nothing is executed: no script kinds are
/// allowed), or VS Code at its line when the setting says so.
fn open_file(f: &OpenFile) {
    let Some(path) = f.path.to_str().and_then(|p| peek::resolve(&f.dir, p)).filter(|p| *p == f.path) else { return };
    if DEV.with(|d| d.borrow().vscode) {
        if let Some(url) = peek::vscode_url(&path, f.line, f.col) {
            if shell_open(&url) {
                return;
            }
        }
    }
    let plain = peek::plain_path(&path);
    if let Some(p) = plain.to_str() {
        shell_open(p);
    }
}

// ---------------------------------------------------------------- clicks

/// The activity `id` on the island was clicked: its developer action, if it
/// has one. Returns whether it was ours.
pub fn click(id: u64) -> bool {
    // An agent card whose hook named its Rex pane opens that pane.
    let Some(a) = DEV.with(|d| d.borrow().clicks.get(&id).cloned()).or_else(|| agent_pane(id)) else { return false };
    run(&a);
    true
}

/// A Dev page row's click (as its card's).
pub fn run_action(a: &DevAction) {
    run(a);
}

/// Carry out a developer click (ids / numbers were checked when parsed).
fn run(a: &DevAction) {
    if let DevAction::Focus { session, block } = a {
        // The one call that changes anything in Rex, on the user's click:
        // `rex focus` (fixed arguments, the CLI the watcher found, no shell).
        // Rex may bring its window forward.
        allow_foreground();
        DEV.with(|d| d.borrow().hub.as_ref().map(|h| h.focus(session, block)));
        // Opened: its card is seen.
        let key = key_of(block);
        if let Some(seen) = DEV.with(|d| d.borrow().card_info.get(&key).map(|c| c.seen_key.clone())) {
            dyn_rex::seen::mark(&seen);
        }
        return;
    }
    match a {
        DevAction::Later { session, block } => {
            // The card goes and stays seen; the pane keeps its unread dot in Rex.
            let key = key_of(block);
            if let Some(seen) = DEV.with(|d| d.borrow().card_info.get(&key).map(|c| c.seen_key.clone())) {
                dyn_rex::seen::mark(&seen);
            }
            take_rex_card(key);
            let act = dyn_rex::DoAction::Later { block: block.clone() };
            DEV.with(|d| d.borrow().hub.as_ref().map(|h| h.perform(session, &act, |_| {})));
            return;
        }
        DevAction::Mute { session, window } => {
            // Rex mutes the tab; the island keeps it quiet too (this run).
            let keys: Vec<u64> = DEV.with(|d| {
                let mut d = d.borrow_mut();
                if !d.muted.contains(window) {
                    d.muted.push(window.clone());
                }
                d.card_info.iter().filter(|(_, c)| &c.window == window).map(|(k, _)| *k).collect()
            });
            keys.into_iter().for_each(take_rex_card);
            let act = dyn_rex::DoAction::Mute { window: window.clone() };
            DEV.with(|d| d.borrow().hub.as_ref().map(|h| h.perform(session, &act, |_| {})));
            return;
        }
        _ => {}
    }
    match *a {
        DevAction::PortOpen(p) => {
            open_port(p);
            dismiss_port(p);
        }
        DevAction::PortDismiss(p) => dismiss_port(p),
        DevAction::PortVisit(p) => open_port(p),
        DevAction::OpenFile(tok) => {
            let file = DEV.with(|d| d.borrow().files.iter().find(|(t, _)| *t == tok).map(|(_, f)| f.clone()));
            if let Some(f) = file {
                open_file(&f);
            }
        }
        DevAction::Focus { .. } | DevAction::Later { .. } | DevAction::Mute { .. } => {}
    }
}

/// The click is the user's: let the process we start next take the foreground.
fn allow_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

// ---------------------------------------------------------------- scheduled cards

/// A scheduled card stays this long (hover holds it, like a notice).
const SCHEDULE_SECS: f64 = 8.0;

thread_local! {
    /// `22nd-notify schedule`'s cards (`dyn_core::schedule`), read at launch.
    static SCHED: RefCell<Option<dyn_core::schedule::Schedule>> = const { RefCell::new(None) };
    /// The one one-shot at the next card (at most an hour ahead).
    static SCHED_T: ui::OneShot = const { ui::OneShot::new() };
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
    SCHED_T.with(|t| t.schedule(SCHEDULE_LAUNCH_DELAY, fire_schedule));
}

/// Seconds after launch before the scheduled cards are looked at.
const SCHEDULE_LAUNCH_DELAY: f64 = 3.0;

/// `22nd-notify schedule` added or cancelled a card (listener thread → here).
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

/// Show what is due (one card), then arm for the next.
fn fire_schedule() {
    let now = unix_now();
    let (due, next) = SCHED.with(|s| match s.borrow_mut().as_mut() {
        Some(s) => (s.take_due(now), s.next_at()),
        None => (Vec::new(), None),
    });
    if !due.is_empty() {
        save_schedule();
        let lang = settings::read(|c| c.system.language);
        if let Some((title, text)) = dyn_core::schedule::card(&due, t(lang)("schedule.title")) {
            show_scheduled(&title, &text);
        }
    }
    SCHED_T.with(|t| match next {
        // A little past the second, so the card is due when it fires.
        Some(at) => t.schedule(dyn_core::schedule::wait_for(at, now) + 0.2, fire_schedule),
        None => t.cancel(),
    });
}

/// A scheduled card: a notice with the bell (an alert card, "title · text").
fn show_scheduled(title: &str, text: &str) {
    let (r, g, b, _) = dyn_style::status::Status::Blocked.tint();
    let a = Activity {
        icon: NOTICE_ICON.into(),
        text: format!("{}{title} · {text}", crate::polish::DEV_MARK),
        level: None,
        tint: (r, g, b),
        command: None,
        id: 0,
    };
    with_system(|sys| sys.push_keyed_for(Kind::Notice, 0, a, SCHEDULE_SECS));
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

/// `demo-port[:remote]` (debug action): a dev server's port card (no Rex).
#[cfg(debug_assertions)]
pub fn demo_port(remote: bool) {
    let card = PortCard {
        session_id: String::new(),
        block_id: "demo".into(),
        port: if remote { 3000 } else { 5173 },
        program: "vite".into(),
        label: "web".into(),
        host: remote.then(|| "studio-win".into()),
    };
    let b = port_banner(&card);
    with_system(|sys| (sys.offer_card(b, PORT_SECS), ()));
}

/// `demo-command[:fail|:progress|:fail-error]` (debug action): a long build
/// finished in a Rex block, tests failed in Windows Terminal, a build's
/// running card (its output moves on once after 2 s), or a failed build with
/// its first error. No shell, no pipe, no Rex.
#[cfg(debug_assertions)]
pub fn demo(kind: &str) {
    let lang = settings::read(|c| c.system.language);
    let rex = || CommandSource::Rex { session_id: "session:demo".into(), block_id: "block:demo".into(), label: "api".into() };
    match kind {
        // Rex's Quick Terminal down / up: the island tucks and comes back.
        "quick-down" | "quick-up" => demo_quick(kind == "quick-down"),
        // Rex running (a pill with its elapsed minutes side by side).
        "running" => {
            let b = RunningBlock {
                session_id: "session:demo".into(),
                block_id: "block:demo".into(),
                label: "api".into(),
                command: "cargo build".into(),
                ..Default::default()
            };
            on_running(&[b]);
        }
        // A scheduled card due now (as `22nd-notify schedule --in …` at its time).
        "schedule" => show_scheduled(t(lang)("schedule.title"), "Stand-up in 5 minutes"),
        // A Rex status card with Later / Mute (`:rex`), or without (`:rex-off`:
        // Remote Control off; Studio's Developer section shows the hint).
        "rex" | "rex-off" => {
            dyn_rex::demo_remote_control(kind == "rex");
            let ch = StatusChange {
                session_id: "session:0000demo".into(),
                block_id: "block:0000demo".into(),
                label: "api".into(),
                state: RexState::Done,
                app: "claude-code".into(),
                msg: "Refactor finished".into(),
                window_id: "window:0000demo".into(),
                ..Default::default()
            };
            show_status(&ch);
            crate::controller::publish_live();
            return;
        }
        // A terminal's bell / notification in a Rex block.
        "bell" | "notify" => {
            let n = dyn_core::rex::RexNotice {
                session_id: "session:0000demo".into(),
                block_id: "block:0000bell".into(),
                label: "api".into(),
                title: if kind == "notify" { "Tests passed".into() } else { String::new() },
                body: if kind == "notify" { "412 passed, 0 failed".into() } else { String::new() },
                bell: kind == "bell",
                window_id: String::new(),
            };
            show_notice(&n);
            return;
        }
        "progress" => {
            let at = move |line: &str, done: u64| {
                let p = Progress { fraction: done as f32 / 432.0, label: format!("{done}/432") };
                let card = dyn_style::dev::running_card("cargo", "api", Some(line), Some(&p), t(lang));
                let logo = dyn_style::logo::for_program("cargo").filter(|_| logos()).map(|l| l.token());
                crate::glance::card_activity(card, crate::glance::CardHints { focus: true, open: false }, true, logo)
            };
            let id = show(Kind::DevStatus, key_of("block:demo"), at("Compiling windows v0.62.2", 287), 600.0, None);
            ui::dispatch_after(2.0, move || {
                with_system(|sys| (sys.update_activity(id, at("Compiling twentysecond-dynamic-win v0.3.2 (C:\\src\\app-win)", 431)), ()));
            });
            // As the real peek: after its dwell the card rests as the pill.
            fn rest(id: u64) {
                if with_system(|sys| (Reaction::default(), sys.hovered())) {
                    ui::dispatch_after(1.0, move || rest(id));
                    return;
                }
                let pill = Activity {
                    icon: dyn_style::dev::RUNNING_ICON.into(),
                    text: "cargo".into(),
                    level: Some(431.0 / 432.0),
                    tint: dyn_style::dev::running_tint(),
                    command: None,
                    id: 0,
                };
                with_system(|sys| (sys.update_activity(id, pill), ()));
            }
            ui::dispatch_after(PEEK_CARD_DWELL, move || rest(id));
            return;
        }
        "fail-error" => {
            let ev = CommandEvent { name: "cargo build --release".into(), exit: Some(101), duration_ms: Some(48_000), source: rex() };
            let e = FirstError {
                message: "error[E0308]: mismatched types".into(),
                location: Some(peek::Location { path: "src\\main.rs".into(), line: 42, col: Some(5) }),
            };
            let card = dyn_style::dev::with_error(dyn_style::dev::command_card(&ev, t(lang)), &e);
            let hints = crate::glance::CardHints { focus: false, open: true };
            show(Kind::DevStatus, key_of(&ev.name), crate::glance::card_activity(card, hints, false, None), 600.0, None);
            return;
        }
        _ => {}
    }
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
            source: rex(),
        }
    };
    let a = crate::glance::command_activity(&ev, lang, kind != "fail", logos());
    show(Kind::DevStatus, key_of(&ev.name), a, 600.0, None);
}
