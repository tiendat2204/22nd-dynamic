//! Developer activities on macOS: the Rex terminal (commands running, a
//! block waiting for you / done / failed) and "long command finished".
//!
//! The logic lives in `dyn_core::{rex, dev}` and the wording in
//! `dyn_style::dev`; this module adapts: it runs the read-only Rex watcher
//! (`dyn_rex`) while `developer.rex` is on, pushes arbiter entries
//! (`Kind::DevRunning`, keyed `Kind::DevStatus`), and handles their clicks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use dyn_core::activity::{Kind, DEV_DONE_SECS, DEV_RUNNING_SECS, DEV_WAITING_SECS};
use dyn_core::dev::{key_of, terminal_is_frontmost, CommandEvent, CommandSource, DevEvent, DoneMerger, REX_BUNDLE};
use dyn_core::rex::{RexState, RunningBlock, StatusChange};
use dyn_core::EventSink;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSRunningApplication, NSWorkspace, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{NSNotification, NSObjectProtocol, NSString};

use crate::controller;
use crate::island::{self, Activity};
use crate::settings::{self, t};

/// Click actions of developer cards.
const FOCUS_PREFIX: &str = "rex-focus:";
const ACTIVATE_PREFIX: &str = "app-activate:";

#[derive(Default)]
struct Dev {
    sink: Option<EventSink>,
    watcher: Option<dyn_rex::Watcher>,
    rex_on: bool,
    long_on: bool,
    rules: dyn_core::dev::DevRules,
    /// The "running" pill: its arbiter id and text.
    running: Option<(u64, String)>,
    /// Rex status cards by block key.
    rex_cards: HashMap<u64, u64>,
    merger: DoneMerger,
    /// The Rex blocks on screen (`None`: not known; then every Rex block counts).
    on_screen: Option<Vec<String>>,
    /// App launch / quit observers (Rex started / quit).
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

thread_local! {
    static DEV: RefCell<Dev> = RefCell::new(Dev::default());
    static EPOCH: Instant = Instant::now();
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
    if let Some(w) = w {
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
        let w = dyn_rex::start(sink);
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
}

/// An `Event::Dev` on the main thread.
pub fn on_dev(ev: DevEvent) {
    match ev {
        DevEvent::RexRunning(blocks) => on_running(&blocks),
        DevEvent::RexStatus(ch) => on_status(&ch),
        DevEvent::CommandDone(ev) => on_done(ev),
        DevEvent::RexOnScreen(blocks) => DEV.with(|d| d.borrow_mut().on_screen = Some(blocks)),
        DevEvent::RexGone => {
            DEV.with(|d| d.borrow_mut().on_screen = None);
            clear_rex();
        }
    }
}

fn rex_on() -> bool {
    DEV.with(|d| d.borrow().rex_on)
}

/// Drop every Rex activity (Rex quit, turned off).
fn clear_rex() {
    let (running, cards) = DEV.with(|d| {
        let mut d = d.borrow_mut();
        (d.running.take(), std::mem::take(&mut d.rex_cards))
    });
    for id in running.map(|(id, _)| id).into_iter().chain(cards.into_values()) {
        controller::remove_activity(id);
    }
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
    let card = dyn_style::dev::command_card(ev, t);
    let key = key_of(ev.rex_block().unwrap_or(&ev.name));
    let click = match &ev.source {
        CommandSource::Rex { session_id, block_id, .. } => focus_click(session_id, block_id),
        CommandSource::Shell { bundle, .. } if valid_bundle(bundle) => Some(format!("{ACTIVATE_PREFIX}{bundle}")),
        CommandSource::Shell { .. } => None,
    };
    let (r, g, b, _) = card.status.tint();
    controller::show_activity_keyed(
        Kind::DevStatus,
        key,
        Activity {
            icon: card.icon.into(),
            text: card.title,
            tint: (r, g, b),
            status: Some(card.status),
            detail: Some(card.subtitle),
            click,
            ..Default::default()
        },
        DEV_DONE_SECS,
    );
}

/// `--demo-command`: a long build finished in Rex (the card, without a shell).
pub fn demo() {
    let ev = CommandEvent {
        name: "cargo build".into(),
        exit: Some(0),
        duration_ms: Some(214_000),
        source: CommandSource::Shell { term: "rex".into(), bundle: String::new(), rex_block: String::new() },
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
