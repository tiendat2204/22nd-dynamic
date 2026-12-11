//! Keyboard and gesture input beyond plain pointing (the pure decisions are in
//! `crate::gestures` and `dyn_style::gesture`):
//!
//! - the global hotkey opens the island and gives it the keyboard ([`IslandPanel`] may then
//!   become key): ←/→ seek, Space play/pause, Tab / Shift+Tab pages, Esc closes and hands
//!   the keyboard back to the app that was frontmost. Opened by the pointer it stays
//!   non-activating, as before;
//! - the hover haptic (paced);
//! - two-finger horizontal swipes: the island follows on a rubber band, then commits
//!   (next / previous track, page, dismiss) or springs back;
//! - a system-wide drag watch: a file drag nearing the island opens the Shelf.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSBackingStoreType, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventPhase, NSHapticFeedbackManager, NSHapticFeedbackPattern, NSHapticFeedbackPerformanceTime,
    NSHapticFeedbackPerformer, NSPanel, NSPasteboard, NSPasteboardNameDrag, NSPasteboardTypeFileURL,
    NSRunningApplication, NSWindow, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSRect};
use objc2_quartz_core::{CACurrentMediaTime, CATransform3D};

use dyn_core::hotkey::HotkeyAction;
use dyn_style::gesture::{self, DragEdge, DragWatch, Swipe, SwipeStep};
use dyn_style::Spring;

use crate::gestures::{self as pure, HotkeyStep, KeyCmd, SwipeAction};
use crate::island::{self, Mode};
use crate::motion;

thread_local! {
    /// The island holds the keyboard (opened by the hotkey): the panel may become key.
    static KEYED: Cell<bool> = const { Cell::new(false) };
    /// The app that was frontmost when the hotkey took the keyboard.
    static PREVIOUS: RefCell<Option<Retained<NSRunningApplication>>> = const { RefCell::new(None) };
    /// Our own window (the Studio) that was key when the hotkey took the keyboard.
    static PREVIOUS_WINDOW: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
    static LAST_HAPTIC: Cell<Option<f64>> = const { Cell::new(None) };
    static SWIPE: RefCell<Swipe> = RefCell::new(Swipe::default());
    /// A two-finger gesture is live in [`SWIPE`] (begun, not yet ended or cancelled).
    static SWIPE_LIVE: Cell<bool> = const { Cell::new(false) };
    /// The island's sideways offset under a swipe (points).
    static STRETCH: Cell<f64> = const { Cell::new(0.0) };
    /// The host layer's own `sublayerTransform` (AppKit's bounds scale) at swipe start: the
    /// stretch only adds to its x translation.
    static BASE: Cell<Option<CATransform3D>> = const { Cell::new(None) };
    static DRAG: RefCell<DragWatch> = RefCell::new(DragWatch::default());
    /// The global drag monitors (kept for the app's life).
    static MONITORS: RefCell<Vec<Retained<AnyObject>>> = const { RefCell::new(Vec::new()) };
}

// ---------------------------------------------------------------- panel

define_class!(
    /// The island's panel: borderless and non-activating; it becomes key only while the
    /// hotkey gave the island the keyboard, and then takes its keys.
    #[unsafe(super = NSPanel)]
    #[thread_kind = MainThreadOnly]
    pub struct IslandPanel;

    unsafe impl NSObjectProtocol for IslandPanel {}

    impl IslandPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            KEYED.with(Cell::get)
        }

        /// The notch island hangs from the screen's top edge (in the notch, or in
        /// the menu bar on a display without one): never pushed below the menu
        /// bar. The floating pill is, as any window (it docks below the menu bar).
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain_frame_rect(&self, frame: NSRect, screen: Option<&AnyObject>) -> NSRect {
            if HANGS_FROM_TOP.with(Cell::get) {
                frame
            } else {
                unsafe { msg_send![super(self), constrainFrameRect: frame, toScreen: screen] }
            }
        }

        /// Keys the island has no use for are swallowed (no beep).
        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            key(e);
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            close();
        }

        /// The user went elsewhere (clicked another app): the keyboard is theirs again, and
        /// the island rests once the pointer is not over it.
        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            let _: () = unsafe { msg_send![super(self), resignKeyWindow] };
            if KEYED.with(|k| k.replace(false)) {
                PREVIOUS.with(|p| p.borrow_mut().take());
                PREVIOUS_WINDOW.with(|p| p.borrow_mut().take());
                island::with(|i| i.collapse_when_mouse_leaves());
            }
        }
    }
);

thread_local! {
    /// The panel hangs from the top edge over the menu bar (a notch island).
    static HANGS_FROM_TOP: Cell<bool> = const { Cell::new(false) };
}

/// Whether the panel may sit over the menu bar ([`IslandPanel`]'s constraint).
pub fn set_hangs_from_top(on: bool) {
    HANGS_FROM_TOP.with(|h| h.set(on));
}

/// The island's panel ([`IslandPanel`]) as a plain `NSPanel`.
pub fn new_panel(mtm: MainThreadMarker, frame: NSRect, style: NSWindowStyleMask) -> Retained<NSPanel> {
    let panel: Retained<IslandPanel> = unsafe {
        msg_send![
            IslandPanel::alloc(mtm),
            initWithContentRect: frame,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    Retained::into_super(panel)
}

// ---------------------------------------------------------------- hotkey + keys

/// `Event::Hotkey`: open / close the island (a pinned one takes / gives back the keyboard).
pub fn hotkey(action: HotkeyAction) {
    match action {
        HotkeyAction::ToggleIsland => toggle(),
    }
}

fn toggle() {
    let Some((expanded, pinned, hidden)) = island::with(|i| (i.mode() == Mode::Expanded, i.pinned(), i.hidden())) else {
        return;
    };
    if hidden {
        return;
    }
    // An agent's ask card is up: the hotkey only lends the island the
    // keyboard (Esc then dismisses the card); the card stays, no button is
    // the default.
    if island::with(|i| i.ask_key().is_some()).unwrap_or(false) {
        take_keyboard();
        return;
    }
    match pure::hotkey_step(expanded, pinned, KEYED.with(Cell::get)) {
        HotkeyStep::Open => {
            take_keyboard();
            island::with(|i| i.open_from_key());
        }
        HotkeyStep::Focus => take_keyboard(),
        HotkeyStep::Close => close(),
        HotkeyStep::Unfocus => give_back_keyboard(),
    }
}

/// Remember the frontmost app (or our own key window, the Studio), activate and make the
/// panel key.
fn take_keyboard() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let me = NSRunningApplication::currentApplication().processIdentifier();
    if !KEYED.with(Cell::get) {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication().filter(|a| a.processIdentifier() != me);
        let own = if app.isActive() { app.keyWindow() } else { None };
        let own = own.filter(|w| {
            island::with(|i| {
                let panel: &NSWindow = i.panel();
                !std::ptr::eq(&**w, panel)
            })
            .unwrap_or(true)
        });
        PREVIOUS.with(|p| *p.borrow_mut() = front);
        PREVIOUS_WINDOW.with(|p| *p.borrow_mut() = own);
    }
    KEYED.with(|k| k.set(true));
    // Kept on purpose: the give-back hands the keyboard over by re-activating the app that
    // was frontmost. Were the non-activating panel made key while that app stayed active,
    // re-activating it would be a no-op and the still-visible panel would keep the keys.
    app.activate();
    island::with(|i| {
        let panel = i.panel();
        panel.makeKeyAndOrderFront(None);
        // The panel itself takes the keys: Space must not press a focused button (Full
        // Keyboard Access).
        panel.makeFirstResponder(None);
    });
}

/// Hand the keyboard back: re-activate the app that was frontmost, or make our own window
/// that was key (the Studio) key again, or just step aside. A no-op unless the hotkey gave
/// the island the keyboard; `island::apply` calls it whenever the open island rests.
pub fn give_back_keyboard() {
    if !KEYED.with(|k| k.replace(false)) {
        return;
    }
    let previous = PREVIOUS.with(|p| p.borrow_mut().take());
    let window = PREVIOUS_WINDOW.with(|p| p.borrow_mut().take());
    match (previous.filter(|a| !a.isTerminated()), window.filter(|w| w.isVisible())) {
        (Some(app), _) => {
            app.activateWithOptions(NSApplicationActivationOptions::empty());
        }
        (None, Some(window)) => window.makeKeyAndOrderFront(None),
        (None, None) => {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).deactivate();
            }
        }
    }
}

/// Esc / the hotkey: close the island (a pinned one stays) and give the keyboard back.
fn close() {
    island::with(|i| i.close_from_key());
    give_back_keyboard();
}

fn key(e: &NSEvent) {
    // Over an agent's ask card only Esc counts: no decision, the agent asks
    // in its terminal. Return (or anything else) answers nothing.
    if island::with(|i| i.ask_key().is_some()).unwrap_or(false) {
        if e.keyCode() == crate::glance::KC_ESCAPE {
            island::with(|i| i.dismiss_ask());
            give_back_keyboard();
        }
        return;
    }
    // Closed some other way meanwhile: the keys go back where they belong (this one is
    // dropped rather than typed into the wrong place).
    if island::with(|i| i.mode() != Mode::Expanded).unwrap_or(true) {
        give_back_keyboard();
        return;
    }
    let flags = e.modifierFlags();
    let plain = !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option);
    // The Dev page: Rex's list keys select rows, Return opens one.
    let control = flags.contains(NSEventModifierFlags::Control) && !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    if island::with(|i| i.page() == island::Page::Dev).unwrap_or(false) {
        if let Some(k) = pure::dev_key(e.keyCode(), control, plain) {
            island::with(|i| i.dev_key(k));
            return;
        }
    }
    let Some(cmd) = pure::key_command(e.keyCode(), flags.contains(NSEventModifierFlags::Shift), plain, e.isARepeat()) else {
        return;
    };
    match cmd {
        KeyCmd::SeekBack | KeyCmd::SeekForward => {
            let step = if cmd == KeyCmd::SeekBack { -pure::SEEK_KEY_STEP } else { pure::SEEK_KEY_STEP };
            island::with(|i| i.seek_by(step));
        }
        KeyCmd::PlayPause => {
            island::with(|i| i.host().fire("toggle"));
        }
        KeyCmd::NextPage | KeyCmd::PrevPage => {
            island::with(|i| i.set_page(pure::cycle_page(i.page(), cmd == KeyCmd::NextPage, i.dev_tab_shown())));
        }
        KeyCmd::Close => close(),
    }
}

// ---------------------------------------------------------------- haptics

fn haptic(pattern: NSHapticFeedbackPattern) {
    NSHapticFeedbackManager::defaultPerformer().performFeedbackPattern_performanceTime(pattern, NSHapticFeedbackPerformanceTime::Now);
}

/// The pointer reached the resting island: a light tap on a Force Touch trackpad, at most
/// every `HAPTIC_GAP` seconds.
pub fn hover_haptic() {
    let now = CACurrentMediaTime();
    if gesture::haptic_due(LAST_HAPTIC.with(Cell::get), now) {
        LAST_HAPTIC.with(|t| t.set(Some(now)));
        haptic(NSHapticFeedbackPattern::Alignment);
    }
}

// ---------------------------------------------------------------- swipe

/// A scroll over the island: a two-finger horizontal swipe is taken here (stretch, then
/// commit or spring back); the rest comes back as `SwipeStep::Vertical` for the volume.
pub fn scroll(e: &NSEvent) -> SwipeStep {
    let dy = e.scrollingDeltaY();
    if pure::ends_live_gesture(crate::island::phase_bits(e)) {
        SWIPE_LIVE.set(false);
    }
    // A mouse wheel, or the glide after lift-off: never a swipe.
    if !e.hasPreciseScrollingDeltas() || e.momentumPhase() != NSEventPhase::None {
        return SwipeStep::Vertical(dy);
    }
    // Finger travel: with natural scrolling the deltas follow the fingers.
    let dx = if e.isDirectionInvertedFromDevice() { e.scrollingDeltaX() } else { -e.scrollingDeltaX() };
    let phase = e.phase();
    if pure::starts_gesture(phase.contains(NSEventPhase::Began), phase.contains(NSEventPhase::Changed), SWIPE_LIVE.get()) {
        SWIPE.with(|s| s.borrow_mut().begin());
        SWIPE_LIVE.set(true);
    }
    if phase.intersects(NSEventPhase::Ended | NSEventPhase::Cancelled) {
        SWIPE_LIVE.set(false);
        let (was, dir, held) = SWIPE.with(|s| {
            let mut s = s.borrow_mut();
            let was = s.horizontal();
            // Lifted before the axis locked: the vertical travel held so far is the volume's.
            let held = s.pending_dy();
            let dir = if phase.contains(NSEventPhase::Cancelled) {
                s.cancel();
                None
            } else {
                s.end()
            };
            (was, dir, held)
        });
        if !was {
            return SwipeStep::Vertical(held + dy);
        }
        let action = dir.and_then(|d| island::with(|i| pure::swipe_action(i.mode(), i.has_media(), d)).flatten());
        release(action);
        return SwipeStep::Pending;
    }
    let step = SWIPE.with(|s| s.borrow_mut().update(dx, dy));
    if let SwipeStep::Stretch(x) = step {
        let swipes = island::with(|i| pure::swipes(i.mode(), i.has_media())).unwrap_or(false);
        if swipes && motion::springs().elastic {
            stretch(x, None);
        }
    }
    step
}

/// The fingers lifted: run the committed action (with a haptic) and spring the island back
/// — with a bounce on a commit.
fn release(action: Option<SwipeAction>) {
    let springs = motion::springs();
    stretch(0.0, Some(if action.is_some() { springs.pop } else { springs.interactive }));
    let Some(action) = action else { return };
    haptic(NSHapticFeedbackPattern::LevelChange);
    island::with(|i| match action {
        SwipeAction::Next => i.host().fire("next"),
        SwipeAction::Prev => i.host().fire("prev"),
        SwipeAction::PageNext | SwipeAction::PagePrev => {
            i.set_page(pure::cycle_page(i.page(), action == SwipeAction::PageNext, i.dev_tab_shown()));
        }
        SwipeAction::Dismiss => i.dismiss_activity(),
    });
}

/// Move everything in the island's panel sideways by `x` points; `spring`: spring there
/// from where it is (the release), else follow the fingers at once.
///
/// The host view's layer keeps its own `sublayerTransform` (AppKit puts the bounds scale of
/// `Island::apply_scale` there), so the stretch never replaces it: the transform at swipe
/// start is kept as the base and only its x translation (`m41`) is offset, which is the
/// component the `translation.x` spring animates, so spring and model agree whatever the
/// scale. Back at rest the base is restored exactly. (Chosen over moving a wrapper layer:
/// no new layer in the panel's tree, nothing for AppKit to lay out.)
fn stretch(x: f64, spring: Option<Spring>) {
    let Some(l) = island::with(|i| i.host().layer()).flatten() else { return };
    let base = BASE.with(Cell::get).unwrap_or_else(|| {
        // Swipe start (at rest: the model is the base).
        let b = l.sublayerTransform();
        if std::env::var_os("DYN_DEBUG").is_some() {
            eprintln!(
                "swipe base sublayerTransform: scale ({:.3}, {:.3}) translation ({:.1}, {:.1})",
                b.m11, b.m22, b.m41, b.m42
            );
        }
        BASE.with(|c| c.set(Some(b)));
        b
    });
    let from = STRETCH.with(|s| s.replace(x));
    let key = "sublayerTransform.translation.x";
    let mut t = base;
    t.m41 = base.m41 + x;
    motion::no_actions(|| l.setSublayerTransform(t));
    match spring {
        Some(s) => motion::spring_scalar(&l, s, key, base.m41 + from, base.m41 + x),
        None => l.removeAnimationForKey(&objc2_foundation::NSString::from_str(key)),
    }
    if x == 0.0 {
        // At rest again (the model is exactly the base): the next swipe reads it afresh.
        BASE.with(|c| c.set(None));
    }
}

// ---------------------------------------------------------------- drag watch

/// The system drag pasteboard.
fn drag_pasteboard() -> Retained<NSPasteboard> {
    NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag })
}

/// The drag carries files (what the Shelf takes).
fn drag_has_files() -> bool {
    let pb = drag_pasteboard();
    pb.types().is_some_and(|types| types.iter().any(|t| &*t == unsafe { NSPasteboardTypeFileURL }))
}

/// Dragged events of one press during which the drag pasteboard is read to
/// see a drag session start (it writes the pasteboard as the drag begins).
const DRAG_PROBE_EVENTS: u32 = 24;
/// After those, the pasteboard is still checked this often until mouse-up.
const DRAG_PROBE_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

/// Per press: how far the pasteboard check got.
#[derive(Clone, Copy, Debug, Default)]
struct DragProbe {
    /// Dragged events checked so far.
    events: u32,
    /// The drag's content is known: files (`Some(true)`) or not.
    files: Option<bool>,
    /// The change count to hand on once files are known.
    count: i64,
    /// When the pasteboard was last checked (the throttle past `DRAG_PROBE_EVENTS`).
    last: Option<std::time::Instant>,
}

thread_local! {
    static DRAG_PROBE: std::cell::Cell<DragProbe> = std::cell::Cell::new(DragProbe::default());
}

/// Watch drags in other apps (global monitors: no permission needed): a file drag within
/// `DRAG_NEAR_PT` of the island opens it on the Shelf; leaving the zone, or dropping
/// elsewhere, lets it rest again. Over the panel itself the drop catcher takes the drop.
pub fn start_drag_watch() {
    let down = block2::RcBlock::new(|_e: NonNull<NSEvent>| {
        let count = drag_pasteboard().changeCount() as i64;
        DRAG.with(|d| d.borrow_mut().mouse_down(count));
        DRAG_PROBE.with(|p| p.set(DragProbe { events: 0, files: None, count, last: None }));
    });
    let dragged = block2::RcBlock::new(|_e: NonNull<NSEvent>| {
        // The drag pasteboard (pasteboard-server IPC) is read only while
        // this drag may still turn into a file drag: a drag session writes it
        // in its first moves. A window move or a text selection is checked
        // every event for `DRAG_PROBE_EVENTS`, then every `DRAG_PROBE_EVERY`;
        // a non-file drag no more once it is known.
        let mut probe = DRAG_PROBE.with(|p| p.get());
        let count = match probe.files {
            Some(false) => return,
            Some(true) => probe.count,
            // Past the first moves: a payload published later in the same
            // press is still seen, checked at most every `DRAG_PROBE_EVERY`.
            None if probe.events >= DRAG_PROBE_EVENTS
                && probe.last.is_some_and(|t| t.elapsed() < DRAG_PROBE_EVERY) =>
            {
                return
            }
            None => {
                probe.events = probe.events.saturating_add(1);
                probe.last = Some(std::time::Instant::now());
                drag_pasteboard().changeCount() as i64
            }
        };
        let seen = std::cell::Cell::new(None);
        let has_files = || {
            let f = drag_has_files();
            seen.set(Some(f));
            f
        };
        // The island's geometry only once the drag carries files (ordinary drags stop here).
        let inside = || island::with(|i| !i.hidden() && near(i.screen_rect())).unwrap_or(false);
        let edge = DRAG.with(|d| d.borrow_mut().dragged(count, has_files, inside));
        if let Some(f) = seen.get() {
            probe.files = Some(f);
            probe.count = count;
        }
        DRAG_PROBE.with(|p| p.set(probe));
        match edge {
            Some(DragEdge::Entered) => island::with(|i| i.drag_hover(true)),
            Some(DragEdge::Left) => island::with(|i| i.drag_hover(false)),
            None => None,
        };
    });
    let up = block2::RcBlock::new(|_e: NonNull<NSEvent>| {
        if DRAG.with(|d| d.borrow_mut().mouse_up()) {
            island::with(|i| i.drag_hover(false));
        }
    });
    let monitors = [
        (NSEventMask::LeftMouseDown, &down),
        (NSEventMask::LeftMouseDragged, &dragged),
        (NSEventMask::LeftMouseUp, &up),
    ]
    .into_iter()
    .filter_map(|(mask, block)| NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, block))
    .collect::<Vec<_>>();
    MONITORS.with(|m| *m.borrow_mut() = monitors);
}

/// The pointer is within the drag zone around the island's on-screen `rect`.
fn near(rect: NSRect) -> bool {
    let p = NSEvent::mouseLocation();
    let r = (rect.origin.x, rect.origin.y, rect.size.width, rect.size.height);
    gesture::near((p.x, p.y), r, gesture::DRAG_NEAR_PT)
}
