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
use std::time::Instant;

use dyn_core::activity::{Kind, DEV_DONE_SECS, DEV_RUNNING_SECS, DEV_WAITING_SECS};
use dyn_core::dev::{key_of, terminal_is_frontmost, CommandEvent, CommandSource, DevEvent, DoneMerger, REX_BUNDLE};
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
/// A port card's glyph and how long it stays (card and arbiter entry).
const PORT_ICON: &str = "globe";
const PORT_SECS: f64 = 8.0;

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
}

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

/// The hosts for Studio's list: the last read, or (never read yet) one read
/// now, bounded by the CLI's timeout. `None`: Rex did not answer.
pub fn hosts_for_studio() -> Option<Vec<String>> {
    if let Some(h) = HOSTS.lock().ok().and_then(|g| g.clone()) {
        refresh_hosts();
        return Some(h);
    }
    let h = dyn_rex::list_hosts();
    if let (Some(h), Ok(mut g)) = (&h, HOSTS.lock()) {
        *g = Some(h.clone());
    }
    h
}

fn now() -> f64 {
    EPOCH.with(|e| e.elapsed().as_secs_f64())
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
fn observe_rex() -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = block2::RcBlock::new(|_n: std::ptr::NonNull<NSNotification>| sync_rex_running());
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
    let dv = &cfg.developer;
    let (start, stopped) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rules = dv.rules();
        d.long_on = dv.long_commands;
        d.ports_on = dv.ports;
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
        let mut w = dyn_rex::Hub::new(sink);
        w.start_local();
        let observers = observe_rex();
        DEV.with(|d| {
            let mut d = d.borrow_mut();
            d.watcher = Some(w);
            d.observers = observers;
        });
        sync_rex_running();
    }
    if stopped {
        clear_rex();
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
        DevEvent::RexOnScreen(blocks) => DEV.with(|d| d.borrow_mut().on_screen = Some(blocks)),
        DevEvent::RexGone => {
            DEV.with(|d| d.borrow_mut().on_screen = None);
            clear_rex();
        }
        DevEvent::PortOpened(card) => on_port(&card),
        DevEvent::PortClosed { block_id, port } => {
            if let Some(id) = DEV.with(|d| d.borrow_mut().ports.remove(&(block_id, port))) {
                take_card(id);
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

/// Drop every Rex activity (Rex quit, turned off).
fn clear_rex() {
    let (running, cards) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        d.rex_blocks.clear();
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
            text: title,
            tint: (r, g, b),
            status: Some(status),
            detail: Some(subtitle),
            click: open.clone(),
            buttons: Some(CardButtons {
                primary: open.as_ref().map(|_| t("dev.ports.open").to_string()),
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

/// Blocks running something: the pill with the count (ignored commands left out).
fn on_running(blocks: &[RunningBlock]) {
    if !rex_on() {
        return;
    }
    let ignore = DEV.with(|d| d.borrow().rules.ignore.clone());
    let shown: Vec<&RunningBlock> =
        blocks.iter().filter(|b| b.command.is_empty() || !dyn_core::dev::is_ignored(&b.command, &ignore)).collect();
    let prev = DEV.with(|d| d.borrow().running.clone());
    if shown.is_empty() {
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
        if let Some(id) = DEV.with(|d| d.borrow_mut().rex_cards.remove(&key)) {
            controller::remove_activity(id);
        }
        return;
    };
    // Apple: don't notify what the user is looking at (the block on screen
    // while Rex is in front; other tabs and sessions still get their card).
    let (always, on_screen) = DEV.with(|d| {
        let d = d.borrow();
        (d.rules.always_show, d.on_screen.clone())
    });
    let source = CommandSource::Rex { session_id: ch.session_id.clone(), block_id: ch.block_id.clone(), label: String::new() };
    if !always && terminal_is_frontmost(&source, frontmost().as_deref(), on_screen.as_deref()) {
        return;
    }
    let (r, g, b, _) = card.status.tint();
    let id = controller::show_activity_keyed(
        Kind::DevStatus,
        key,
        Activity {
            icon: card.icon.into(),
            text: card.title,
            tint: (r, g, b),
            status: Some(card.status),
            detail: Some(card.subtitle),
            click: focus_click(&ch.session_id, &ch.block_id),
            ..Default::default()
        },
        if ch.state == RexState::Blocked { DEV_WAITING_SECS } else { DEV_DONE_SECS },
    );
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
    if !rules.should_show(ev, terminal_is_frontmost(&ev.source, frontmost().as_deref(), on_screen.as_deref())) {
        return;
    }
    let key = key_of(ev.rex_block().unwrap_or(&ev.name));
    let resolved = in_known_block(ev);
    let ev = resolved.as_ref().unwrap_or(ev);
    let click = match &ev.source {
        CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
        CommandSource::Shell { bundle, .. } if valid_bundle(bundle) => Some(format!("{ACTIVATE_PREFIX}{bundle}")),
        CommandSource::Shell { .. } => None,
    };
    controller::show_activity_keyed(Kind::DevStatus, key, command_activity(ev, click), DEV_DONE_SECS);
}

/// The compact command card for `ev`; a click that focuses a Rex block gets
/// the jump hint.
fn command_activity(ev: &CommandEvent, click: Option<String>) -> Activity {
    let card = dyn_style::dev::command_card(ev, t);
    let (r, g, b, _) = card.status.tint();
    let hint = click.as_deref().is_some_and(|c| c.starts_with(FOCUS_PREFIX));
    Activity {
        icon: card.icon.into(),
        text: card.title,
        tint: (r, g, b),
        status: Some(card.status),
        detail: Some(card.subtitle),
        command: Some(island::CommandLook { line: card.line, trailing: card.trailing, hint }),
        click,
        ..Default::default()
    }
}

/// `--demo-command[=fail]`: a long build finished in a Rex block (the jump
/// hint shows; without the watcher a click only brings Rex forward), or
/// `=fail`: tests failed in Terminal. No shell, no IPC.
pub fn demo(fail: bool) {
    let ev = if fail {
        CommandEvent {
            name: "cargo test --workspace".into(),
            exit: Some(101),
            duration_ms: Some(130_000),
            source: CommandSource::Shell { term: "Apple_Terminal".into(), bundle: "com.apple.Terminal".into(), rex_block: String::new() },
        }
    } else {
        CommandEvent {
            name: "cargo build --release".into(),
            exit: Some(0),
            duration_ms: Some(214_000),
            source: CommandSource::Rex { session_id: "session:demo".into(), block_id: "block:demo".into(), label: "api".into() },
        }
    };
    let click = match &ev.source {
        CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
        CommandSource::Shell { .. } => None,
    };
    controller::show_activity_keyed(Kind::DevStatus, key_of(&ev.name), command_activity(&ev, click), 600.0);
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

/// A developer card was clicked. Returns whether `name` was ours.
pub fn action(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix(FOCUS_PREFIX) {
        if let Some((session, block)) = rest.split_once(' ') {
            // The one call that changes anything in Rex, on the user's click
            // (with the CLI the watcher already found: no search here).
            DEV.with(|d| d.borrow().watcher.as_ref().map(|w| w.focus(session, block)));
        }
        activate(REX_BUNDLE);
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
