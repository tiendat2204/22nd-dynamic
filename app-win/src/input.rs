//! Pointer input and window behaviour: hover-open delay, clicks, scroll →
//! volume, the island's hit zone, ghost mode and launch at login.
//!
//! Mouse messages arrive at the island's invisible **hit window**
//! ([`crate::window`], the only window that takes the pointer; the panel is
//! click-through). `window::hit_proc` forwards them to [`hit_message`], which
//! turns them into semantic events for an [`InputSink`] (the island /
//! controller implements it and [`install`]s it).
//!
//! The decisions are pure and unit-tested:
//!
//! - [`classify_wheel`] / [`Scroll`]: `WM_MOUSEWHEEL` delta → volume steps via
//!   `dyn_core::input::ScrollAccumulator`;
//! - [`Hover`]: the generation-guarded hover-open delay (macOS `hover`);
//! - [`login_action`]: when the Run-key entry has to change.
//!
//! Where the island and the hit window sit (Size, auto-hide) is
//! [`crate::placement`]; [`apply_zone`] hands its result to both the hit window
//! and the click gating here.
//!
//! No polling: hover is `WM_MOUSEMOVE` + `TrackMouseEvent(TME_LEAVE)`; the delay is
//! one one-shot timer on the hit window. With auto-hide on, the top-edge band is
//! watched with Raw Input (`WM_INPUT`, `RIDEV_INPUTSINK`) instead of being covered
//! by a window: a window there would swallow the clicks meant for the app below
//! (see [`crate::placement`]). Raw Input is registered only while auto-hide is on and
//! the island is on screen (not hidden for a fullscreen app).
//!
//! Scroll-to-volume needs the Windows setting "Scroll inactive windows when I
//! hover over them" (on by default): otherwise the wheel goes to the focused
//! window, never to the island's non-activating hit window.

use dyn_core::input::{ScrollAccumulator, SCROLL_STEP_PT};
use dyn_settings::Config;

use crate::layout::Mode;

// ===================================================================== scroll

/// One mouse-wheel notch in `WM_MOUSEWHEEL` units.
pub const WHEEL_DELTA: i32 = 120;

/// Precision-touchpad travel, in `ScrollAccumulator` "points", per `WM_MOUSEWHEEL`
/// delta unit. Chosen so that **120 units of touchpad travel = one volume step =
/// one wheel notch** (26 points per step on macOS, 120 units per notch here):
/// a touchpad and a wheel then feel the same.
pub const POINTS_PER_DELTA: f64 = SCROLL_STEP_PT / WHEEL_DELTA as f64;

/// A pause longer than this ends a scroll gesture: the partial step is dropped
/// (macOS resets on the `Began` phase; Windows has no phases).
pub const GESTURE_GAP_MS: u32 = 300;

/// Precise scrolling takes at most [`BURST_STEPS`] volume steps per
/// [`BURST_MS`]: a touchpad's inertia keeps sending deltas after the finger
/// lifts, and Windows (unlike macOS) does not mark them as momentum.
pub const BURST_MS: u32 = 100;
pub const BURST_STEPS: i32 = 2;

/// How one `WM_MOUSEWHEEL` delta is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// A wheel: a non-zero multiple of 120 = that many notches (non-precise,
    /// one step per notch).
    Notches(i32),
    /// Anything else (a precision touchpad, or a free-spinning high-resolution
    /// wheel): travel in accumulator points (precise, 26 per step).
    Precise(f64),
}

/// Windows has no momentum phase: nothing is ever treated as glide.
pub fn classify_wheel(delta: i16) -> Wheel {
    let d = i32::from(delta);
    if d != 0 && d % WHEEL_DELTA == 0 {
        Wheel::Notches(d / WHEEL_DELTA)
    } else {
        Wheel::Precise(f64::from(d) * POINTS_PER_DELTA)
    }
}

/// Wheel events → signed volume steps (+ = up).
#[derive(Debug, Default)]
pub struct Scroll {
    acc: ScrollAccumulator,
    last_ms: Option<u32>,
    /// Start of the current precise burst window and the steps taken in it.
    burst: Option<(u32, i32)>,
}

impl Scroll {
    /// Feed one `WM_MOUSEWHEEL` (`delta` = the high word of `wParam`, `now_ms` =
    /// the message time). Returns the volume steps to take now.
    pub fn feed(&mut self, delta: i16, now_ms: u32) -> i32 {
        if self.last_ms.is_some_and(|t| now_ms.wrapping_sub(t) > GESTURE_GAP_MS) {
            self.acc.reset();
        }
        self.last_ms = Some(now_ms);
        match classify_wheel(delta) {
            Wheel::Notches(n) => {
                let dir = f64::from(n.signum());
                (0..n.unsigned_abs()).map(|_| self.acc.feed(dir, false, false)).sum()
            }
            Wheel::Precise(points) => {
                let steps = self.acc.feed(points, true, false);
                self.cap_burst(steps, now_ms)
            }
        }
    }

    /// At most [`BURST_STEPS`] precise steps per [`BURST_MS`].
    fn cap_burst(&mut self, steps: i32, now_ms: u32) -> i32 {
        if steps == 0 {
            return 0;
        }
        let (start, taken) = match self.burst {
            Some((start, taken)) if now_ms.wrapping_sub(start) < BURST_MS => (start, taken),
            _ => (now_ms, 0),
        };
        let allowed = (BURST_STEPS - taken).max(0);
        let steps = steps.clamp(-allowed, allowed);
        self.burst = Some((start, taken + steps.abs()));
        steps
    }
}

/// One `WM_MOUSEHWHEEL` delta as finger travel in points (+ = right, the
/// `dyn_style::gesture` convention). Windows reports where the view scrolls
/// (+ = right), which the fingers do the opposite of under the default
/// (natural) touchpad direction. A touchpad's travel is at the volume scale
/// ([`POINTS_PER_DELTA`]); a tilt-wheel notch is a whole swipe (its repeats
/// while held stay one gesture, one commit).
pub fn swipe_travel(delta: i16) -> f64 {
    -match classify_wheel(delta) {
        Wheel::Notches(n) => f64::from(n) * dyn_style::gesture::COMMIT_PT,
        Wheel::Precise(points) => points,
    }
}

// ====================================================================== hover

/// What the hover state machine needs to know about the island right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputState {
    pub mode: Mode,
    /// `island.hover_open`: hovering expands the island.
    pub hover_open: bool,
    /// `island.hover_delay_ms`: 0 = open immediately.
    pub hover_delay_ms: u32,
    /// `island.keep_expanded`: the pin; the expanded island stays open when the
    /// pointer leaves.
    pub keep_expanded: bool,
}

/// What a hover transition asks the island to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverAction {
    None,
    /// Expand now (delay 0).
    Expand,
    /// Start a one-shot timer of this many ms; when it fires call [`Hover::fire`].
    Arm(u32),
    /// The pointer left the expanded island: go back to the resting mode.
    Collapse,
}

/// The hover-open state machine (macOS `Island::hover`, `hover_gen`): enter /
/// leave bump a generation, and the delayed open only fires if nothing changed
/// since it was armed and the pointer is still inside.
#[derive(Debug, Default)]
pub struct Hover {
    gen: u64,
    inside: bool,
    /// The generation a delay was armed for.
    pending: Option<u64>,
}

impl Hover {
    /// The pointer is over the island's hit zone.
    pub fn inside(&self) -> bool {
        self.inside
    }

    /// The pointer entered the hit zone. Repeats are ignored.
    pub fn enter(&mut self, s: InputState) -> HoverAction {
        if self.inside {
            return HoverAction::None;
        }
        self.inside = true;
        self.gen += 1;
        self.pending = None;
        if !matches!(s.mode, Mode::Idle | Mode::Compact | Mode::Activity) || !s.hover_open {
            return HoverAction::None;
        }
        if s.hover_delay_ms == 0 {
            return HoverAction::Expand;
        }
        self.pending = Some(self.gen);
        HoverAction::Arm(s.hover_delay_ms)
    }

    /// The pointer left the hit zone: cancels a pending open; collapses an
    /// expanded island unless it is pinned.
    pub fn leave(&mut self, s: InputState) -> HoverAction {
        if !self.inside {
            return HoverAction::None;
        }
        self.inside = false;
        self.gen += 1;
        self.pending = None;
        if s.mode == Mode::Expanded && dyn_style::pin::collapses_on_leave(s.keep_expanded) {
            HoverAction::Collapse
        } else {
            HoverAction::None
        }
    }

    /// The hover delay elapsed. True = expand now: it is still the same hover,
    /// the pointer is still inside and the island is not expanded yet.
    pub fn fire(&mut self, s: InputState) -> bool {
        let live = self.pending.take() == Some(self.gen);
        live && self.inside && s.mode != Mode::Expanded
    }

    /// Something else decided the island's state (a click opened it): drop a
    /// pending hover open.
    pub fn cancel(&mut self) {
        self.gen += 1;
        self.pending = None;
    }
}

/// The two-stage hover's first stage: entering the resting island bulges it
/// ([`dyn_style::gesture::HOVER_BULGE`]) until it opens (the hover delay or a
/// click) or the pointer leaves. Not when hovering opens it at once, nor
/// on the open card. With "Open on hover" off it only bulges (a click opens).
pub fn peeks(s: InputState) -> bool {
    matches!(s.mode, Mode::Idle | Mode::Compact | Mode::Activity) && !(s.hover_open && s.hover_delay_ms == 0)
}

// ===================================================================== login

/// What to do with the Run-key entry: `Some(on)` = call `set_start_with_windows(on)`.
///
/// `prev` is the setting before this change (`None` at startup), `registered`
/// whether the entry exists now. At startup an entry is only ever *added*: a
/// default-settings run (a demo, a dev build) must not delete the entry an
/// installed copy made.
pub fn login_action(prev: Option<bool>, want: bool, registered: bool) -> Option<bool> {
    if want == registered || (prev.is_none() && !want) {
        None
    } else {
        Some(want)
    }
}

// ================================================================== raw input

/// Whether the reveal band is watched with Raw Input: auto-hide is on (`reveal`
/// zone) and the island is not hidden for a fullscreen app (`suppressed`; nothing
/// to reveal, so no wake-up per mouse move).
pub fn raw_input_wanted(reveal: bool, suppressed: bool) -> bool {
    reveal && !suppressed
}

// ================================================================== settings

/// The settings this module and [`crate::placement`] act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Behaviour {
    pub scale: f32,
    pub auto_hide: bool,
    pub ghost: bool,
    pub launch_at_login: bool,
}

impl Behaviour {
    pub fn from_config(c: &Config) -> Behaviour {
        Behaviour {
            scale: crate::placement::clamp_scale(c.island.scale),
            auto_hide: c.island.auto_hide_top_edge,
            ghost: c.island.ghost_mode,
            launch_at_login: c.system.launch_at_login,
        }
    }
}

/// What a settings change touches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// The windows' capture affinity has to change.
    pub ghost: bool,
    /// The Run-key entry may have to change.
    pub login: bool,
    /// Size or auto-hide changed: the island must re-apply its mode (new
    /// scale, new rect, new hit zone).
    pub relayout: bool,
}

/// `old` is `None` for the first call (startup): everything is applied.
pub fn changes(old: Option<&Behaviour>, new: &Behaviour) -> Changes {
    match old {
        None => Changes { ghost: new.ghost, login: true, relayout: false },
        Some(o) => Changes {
            ghost: o.ghost != new.ghost,
            login: o.launch_at_login != new.launch_at_login,
            relayout: o.scale != new.scale || o.auto_hide != new.auto_hide,
        },
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
    use windows::Win32::System::SystemServices::MK_SHIFT;
    use windows::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetMessageTime, KillTimer, SetTimer, SetWindowDisplayAffinity, WindowFromPoint,
        WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_DISPLAY_AFFINITY, WM_CAPTURECHANGED, WM_LBUTTONDBLCLK,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONUP,
        WM_INPUT, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_TIMER,
    };

    use super::*;
    use crate::motion::Spring;
    use crate::placement::Zone;
    use crate::ui::OneShot;
    use crate::window::{HitWindow, Panel};

    /// Pointer position in the island's own design DIPs (origin at its top-left).
    pub type Point = (f32, f32);

    /// Hover-open timer, on the hit window (`crate::pages` owns 0x2201..0x2203).
    pub const HOVER_TIMER: usize = 0x2101;
    /// Ends a horizontal swipe after `SWIPE_QUIET_MS` without an event.
    pub const SWIPE_TIMER: usize = 0x2102;

    /// `WM_MOUSELEAVE` (`TrackMouseEvent`); `windows` keeps it in `Win32_UI_Controls`.
    const WM_MOUSELEAVE: u32 = 0x02A3;
    /// HID usage of a mouse (generic desktop page 1, usage 2) for Raw Input.
    const HID_PAGE_GENERIC: u16 = 1;
    const HID_USAGE_MOUSE: u16 = 2;

    /// What the input layer drives. The island / controller implements it.
    ///
    /// All methods take `&self` and run on the UI thread, never while the input
    /// layer holds a borrow, so an implementation may freely call back into the
    /// island (apply, `SetWindowPos` on the hit window, ...).
    pub trait InputSink {
        /// Current mode and the hover settings, read at every transition.
        fn state(&self) -> InputState;
        /// The pointer entered (`true`) or left (`false`) the hit zone. Raw, and
        /// called first: set `hover_inside`, and when auto-hide's tucked state
        /// flips ([`crate::placement::is_tucked`]) re-apply the mode so the pill
        /// slides out or away.
        fn hover(&self, inside: bool);
        /// Open the island: the hover delay elapsed with the pointer still
        /// inside (or the delay is 0). `apply(Expanded, true)`.
        fn expand(&self);
        /// The pointer left the expanded island: `apply(resting_mode(), true)`.
        fn collapse(&self);
        /// Left click on the island that no control took: open it
        /// (`open_on_click`; the only way when "Open on hover" is off).
        fn click(&self);
        /// Double click: activate the source app.
        fn double_click(&self);
        /// Middle click: play / pause.
        fn middle_click(&self);
        /// Right click on the island (a notification banner: dismiss it).
        fn right_click(&self) {}
        /// Scroll over the island: signed volume steps (+ = up).
        fn scroll_steps(&self, steps: i32);
        /// A horizontal swipe over the island is under way: stretch it by
        /// `pts` the way the fingers go (+ = right; the travel so far,
        /// rubber-banded by `dyn_style::gesture::WheelSwipe`).
        fn swipe_move(&self, _pts: f64) {}
        /// The swipe ended (no event for `gesture::QUIET_MS`, inertia
        /// included): commit `dir` if it went far enough, spring the stretch back.
        fn swipe_end(&self, _dir: Option<dyn_style::gesture::SwipeDir>) {}
        /// The two-stage hover's bulge on (the pointer came onto the resting
        /// island, [`peeks`]) or off (it left). Opening replaces it.
        fn peek(&self, _on: bool) {}

        /// Left button pressed on the island at `p`. Return true when a control
        /// takes it (a button, a tab, the progress bar): no open-on-click then,
        /// and the pointer is captured until the button is released
        /// ([`pointer_drag`](Self::pointer_drag), [`pointer_up`](Self::pointer_up)).
        fn pointer_down(&self, _p: Point) -> bool {
            false
        }
        fn pointer_drag(&self, _p: Point) {}
        /// The pointer moved over the island without a press (`Some`), or
        /// left the hit window (`None`): hover feedback (progress track).
        fn pointer_move(&self, _p: Option<Point>) {}
        fn pointer_up(&self, _p: Point) {}
        /// The press ended without a release on the island (capture lost).
        fn pointer_cancel(&self) {}

        /// Left press on the island that no control took: arm a drag of the
        /// island (it follows the pointer once that moved past the slop).
        /// Return true when armed: the click then waits for the release.
        fn drag_begin(&self) -> bool {
            false
        }
        /// The pointer moved (`dx`, `dy`) screen pixels since the armed press,
        /// past the slop; `free` = Shift held (no snapping).
        fn drag_move(&self, _dx: i32, _dy: i32, _free: bool) {}
        /// The armed press ended (released, or the capture was lost): drop the
        /// island. Return whether it was a drag; a released press that was not
        /// is a click.
        fn drag_end(&self, _free: bool) -> bool {
            false
        }
    }

    /// `input: ...` on stderr, stamped with the time (Unix ms modulo 10^6) so the
    /// hover delay can be read off the log.
    #[cfg(debug_assertions)]
    macro_rules! log {
        ($($arg:tt)*) => {{
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() % 1_000_000);
            eprintln!("t={ms:06} input: {}", format_args!($($arg)*));
        }};
    }

    /// Logs every event to stderr and keeps a mode of its own, so the whole
    /// message path (hover delay included) can be watched without an island.
    /// Used in debug builds when `DYN_DEBUG` is set and nothing else is installed.
    #[cfg(debug_assertions)]
    #[derive(Default)]
    pub struct DebugSink {
        mode: std::cell::Cell<Option<Mode>>,
    }

    #[cfg(debug_assertions)]
    impl DebugSink {
        fn mode(&self) -> Mode {
            self.mode.get().unwrap_or(Mode::Idle)
        }
    }

    #[cfg(debug_assertions)]
    impl InputSink for DebugSink {
        fn state(&self) -> InputState {
            let d = Config::default().island;
            InputState { mode: self.mode(), hover_open: d.hover_open, hover_delay_ms: d.hover_delay_ms, keep_expanded: d.keep_expanded }
        }
        fn hover(&self, inside: bool) {
            log!("hover inside={inside} mode={:?}", self.mode());
        }
        fn expand(&self) {
            self.mode.set(Some(Mode::Expanded));
            log!("expand");
        }
        fn collapse(&self) {
            self.mode.set(Some(Mode::Idle));
            log!("collapse");
        }
        fn click(&self) {
            self.mode.set(Some(Mode::Expanded));
            log!("click (open)");
        }
        fn double_click(&self) {
            log!("double click (activate source)");
        }
        fn middle_click(&self) {
            log!("middle click (toggle)");
        }
        fn scroll_steps(&self, steps: i32) {
            log!("scroll steps={steps}");
        }
        fn pointer_down(&self, p: Point) -> bool {
            log!("pointer down at ({:.1}, {:.1})", p.0, p.1);
            false
        }
    }

    #[derive(Default)]
    struct Input {
        hover: Hover,
        scroll: Scroll,
        swipe: dyn_style::gesture::WheelSwipe,
        zone: Option<Zone>,
        /// The hit window ([`apply_zone`]), to re-place it for a drag nearby.
        hit: Option<Weak<HitWindow>>,
        /// A drag may be nearing: the hit window reaches this many pixels past
        /// the zone on every side ([`set_drag_near`]); 0 otherwise.
        drag_px: i32,
        /// The panel window (pointer positions for auto-hide are in its client pixels).
        panel: Option<HWND>,
        /// Raw Input is registered on this hit window (auto-hide on, island visible).
        raw: Option<HWND>,
        /// The island is hidden for a fullscreen app ([`set_suppressed`]).
        suppressed: bool,
        /// Auto-hide: the pointer is in the reveal zone (what the sink was last told).
        in_zone: bool,
        /// `TrackMouseEvent(TME_LEAVE)` is armed on the hit window.
        tracking: bool,
        /// A control took the left button: moves and the release go to it.
        captured: bool,
        /// A drag is armed ([`InputSink::drag_begin`]): where it was pressed
        /// (screen pixels) and whether it moved past the slop.
        press: Option<(POINT, bool)>,
    }

    thread_local! {
        static SINK: RefCell<Option<Rc<dyn InputSink>>> = const { RefCell::new(None) };
        static INPUT: RefCell<Input> = RefCell::new(Input::default());
        /// Settles the hit window once the shape has sprung ([`apply_zone`]).
        static SETTLE: OneShot = const { OneShot::new() };
    }

    /// Route the hit window's input to `sink` (one per thread).
    pub fn install(sink: Rc<dyn InputSink>) {
        SINK.with(|s| *s.borrow_mut() = Some(sink));
    }

    /// Drop the sink (and whatever island reference it holds). `window::clear_handler`
    /// calls this, before the windows are torn down.
    pub fn clear() {
        let old = SINK.with(|s| s.borrow_mut().take());
        drop(old);
        SETTLE.with(OneShot::cancel);
        let raw = INPUT.with(|i| std::mem::take(&mut *i.borrow_mut()).raw);
        if raw.is_some() {
            set_raw_input(None);
        }
    }

    /// The installed sink (debug builds: with `DYN_DEBUG` set and none installed, a
    /// [`DebugSink`], so the message path can be exercised standalone).
    fn sink() -> Option<Rc<dyn InputSink>> {
        #[cfg(debug_assertions)]
        SINK.with(|s| {
            let mut s = s.borrow_mut();
            if s.is_none() && std::env::var_os("DYN_DEBUG").is_some() {
                *s = Some(Rc::new(DebugSink::default()));
            }
        });
        SINK.with(|s| s.borrow().clone())
    }

    /// Place the hit window and remember the zone for click gating / pointer
    /// coordinates. Call from the island's `apply` after every placement, with
    /// the spring the shape moves with (`None`: it jumps). While it springs the
    /// hit window covers both the old and the new island, then one one-shot
    /// settles it on the new one ([`crate::placement::plan_hit`]); a newer
    /// placement replaces that one-shot. With auto-hide on, the reveal zone is
    /// watched through Raw Input.
    pub fn apply_zone(panel: &Panel, zone: Zone, spring: Option<Spring>) {
        SETTLE.with(OneShot::cancel);
        let current = INPUT.with(|i| i.borrow().zone);
        let plan = crate::placement::plan_hit(current, zone, spring);
        place_hit(&panel.hit_window(), plan.now);
        INPUT.with(|i| {
            let mut i = i.borrow_mut();
            i.panel = Some(panel.hwnd());
            i.hit = Some(panel.hit_window());
        });
        // The springing zone watches the target's reveal zone: one sync covers both.
        sync_raw_input(panel);
        if let Some((secs, settled)) = plan.settle {
            let hit = panel.hit_window();
            SETTLE.with(|t| t.schedule(secs, move || place_hit(&hit, settled)));
        }
    }

    /// Move the hit window to `zone` and read clicks against it (nothing once the
    /// panel is gone).
    fn place_hit(hit: &Weak<HitWindow>, zone: Zone) {
        let Some(hit) = hit.upgrade() else { return };
        // A drag may be nearing: reach past the island (`crate::dragnear`).
        let (by, hidden) = INPUT.with(|i| (i.borrow().drag_px, i.borrow().suppressed));
        let (r, corner) = crate::dragnear::reach(zone.hit, zone.corner, zone.reveal, hidden, by);
        hit.set_rect(windows::Win32::Foundation::RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, corner);
        INPUT.with(|i| i.borrow_mut().zone = Some(zone));
    }

    /// Grow the hit window (the drop target) by `dragnear`'s margin while a
    /// drag may be nearing (`on`), or shrink it back. Tucked by auto-hide, it
    /// grows from the reveal band ([`crate::dragnear::reach`]).
    pub fn set_drag_near(on: bool) {
        let (zone, hit, was) = INPUT.with(|i| {
            let i = i.borrow();
            (i.zone, i.hit.clone(), i.drag_px)
        });
        let Some(zone) = zone else { return };
        let want = if on { crate::dragnear::margin_px(zone.k) } else { 0 };
        if want == was {
            return;
        }
        INPUT.with(|i| i.borrow_mut().drag_px = want);
        if let Some(hit) = hit {
            place_hit(&hit, zone);
        }
    }

    /// Client pixels of the hit window → panel-client pixels.
    fn client_origin(i: &Input, z: &Zone) -> (i32, i32) {
        let (r, _) = crate::dragnear::reach(z.hit, z.corner, z.reveal, i.suppressed, i.drag_px);
        (r.left, r.top)
    }

    /// The island is hidden for a fullscreen app (or shown again): stop watching the
    /// pointer while there is nothing to reveal, and pick it up again on return.
    pub fn set_suppressed(panel: &Panel, suppressed: bool) {
        if INPUT.with(|i| std::mem::replace(&mut i.borrow_mut().suppressed, suppressed)) == suppressed {
            return;
        }
        sync_raw_input(panel);
        if !suppressed && auto_hide_on() {
            // The pointer may have crossed the zone while nobody was watching.
            crate::ui::post(|| {
                if let Some(sink) = sink() {
                    raw_moved(&*sink);
                }
            });
        }
    }

    /// Make the Raw Input registration match [`raw_input_wanted`].
    fn sync_raw_input(panel: &Panel) {
        let (had_raw, reveal, suppressed) = INPUT.with(|i| {
            let i = i.borrow();
            (i.raw, i.zone.is_some_and(|z| z.reveal.is_some()), i.suppressed)
        });
        let want_raw = raw_input_wanted(reveal, suppressed).then(|| panel.hit_hwnd());
        if had_raw != want_raw {
            set_raw_input(want_raw);
            INPUT.with(|i| i.borrow_mut().raw = want_raw);
        }
        if !reveal {
            // Auto-hide is off: hover follows the hit window again. (While merely
            // suppressed, the last zone state is kept for the catch-up on return.)
            INPUT.with(|i| i.borrow_mut().in_zone = false);
        }
    }

    /// Register (`Some(hit)`) or remove Raw Input mouse events for the hit window.
    fn set_raw_input(target: Option<HWND>) {
        let device = RAWINPUTDEVICE {
            usUsagePage: HID_PAGE_GENERIC,
            usUsage: HID_USAGE_MOUSE,
            dwFlags: if target.is_some() { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
            hwndTarget: target.unwrap_or_default(),
        };
        // SAFETY: one valid, fully initialised device record.
        let ok = unsafe { RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32) };
        if ok.is_err() {
            eprintln!("22nd Dynamic: auto-hide: Raw Input unavailable ({ok:?})");
        }
    }

    /// Auto-hide: the pointer moved somewhere on screen. Tell the sink when it
    /// enters or leaves the reveal zone (the band / band + island).
    fn raw_moved(sink: &dyn InputSink) {
        let Some((zone, panel, was)) = INPUT.with(|i| {
            let i = i.borrow();
            Some((i.zone?, i.panel?, i.in_zone))
        }) else {
            return;
        };
        let mut at = POINT::default();
        // SAFETY: plain out-parameter queries on our own window.
        let ok = unsafe { GetCursorPos(&mut at).is_ok() && ScreenToClient(panel, &mut at).as_bool() };
        if !ok {
            return;
        }
        // Over the hit window (the island) counts too, e.g. a tall expanded island.
        let inside = zone.in_reveal(at.x, at.y) || INPUT.with(|i| i.borrow().hover.inside());
        if inside != was {
            INPUT.with(|i| i.borrow_mut().in_zone = inside);
            sink.hover(inside);
        }
    }

    /// Hover in the auto-hide sense follows Raw Input while auto-hide is on.
    fn auto_hide_on() -> bool {
        INPUT.with(|i| i.borrow().raw.is_some())
    }

    /// The pointer is over the island's hit window.
    pub fn pointer_inside() -> bool {
        INPUT.with(|i| i.borrow().hover.inside())
    }

    /// The pointer is over the island's hit window right now (asked, not
    /// tracked: after a popup's own mouse loop the hover state may be stale).
    pub fn pointer_over_hit() -> bool {
        let hit = INPUT.with(|i| i.borrow().hit.as_ref().and_then(Weak::upgrade));
        hit.is_some_and(|h| !pointer_outside(h.hwnd()))
    }

    /// The zone applied last (`None` before the island was placed).
    pub fn zone() -> Option<Zone> {
        INPUT.with(|i| i.borrow().zone)
    }

    /// Shift is held during a mouse message (its `wParam` key state).
    fn shift(wparam: WPARAM) -> bool {
        wparam.0 & MK_SHIFT.0 as usize != 0
    }

    /// A mouse message's client point on screen.
    fn to_screen(hwnd: HWND, lparam: LPARAM) -> POINT {
        let mut at = POINT { x: x_of(lparam), y: y_of(lparam) };
        // SAFETY: `at` is a valid point; `hwnd` is our window.
        let _ = unsafe { ClientToScreen(hwnd, &mut at) };
        at
    }

    /// A point in hit-window client pixels in the island's design DIPs (origin
    /// at its top-left), once the island has been placed.
    pub fn island_point(x: i32, y: i32) -> Option<Point> {
        INPUT.with(|i| {
            let i = i.borrow();
            i.zone.map(|z| {
                let (ox, oy) = client_origin(&i, &z);
                z.island_point(ox + x, oy + y)
            })
        })
    }

    /// The signed low word of a mouse message's `lParam` (GET_X_LPARAM).
    pub fn x_of(lparam: LPARAM) -> i32 {
        i32::from((lparam.0 & 0xffff) as u16 as i16)
    }

    /// The signed high word of a mouse message's `lParam` (GET_Y_LPARAM).
    pub fn y_of(lparam: LPARAM) -> i32 {
        i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16)
    }

    /// A point in hit-window client pixels -> (on the island?, island design DIPs).
    /// Without a zone (nothing placed yet) everything counts and coordinates are
    /// the client ones in DIPs at k = 1.
    fn locate(x: i32, y: i32) -> (bool, Point) {
        INPUT.with(|i| match i.borrow().zone {
            Some(z) => {
                let (ox, oy) = client_origin(&i.borrow(), &z);
                let (px, py) = (ox + x, oy + y);
                (z.on_island(px, py), z.island_point(px, py))
            }
            None => (true, (x as f32, y as f32)),
        })
    }

    fn enter(hwnd: HWND, sink: &dyn InputSink) {
        // Every mouse move lands here: the common case must stay a flag check.
        if INPUT.with(|i| i.borrow().hover.inside()) {
            return;
        }
        let s = sink.state();
        let action = INPUT.with(|i| i.borrow_mut().hover.enter(s));
        if !auto_hide_on() {
            sink.hover(true);
        }
        if peeks(s) {
            sink.peek(true);
        }
        run(hwnd, sink, action);
    }

    fn leave(hwnd: HWND, sink: &dyn InputSink) {
        let s = sink.state();
        let (was_inside, action) = INPUT.with(|i| {
            let mut i = i.borrow_mut();
            (i.hover.inside(), i.hover.leave(s))
        });
        if !was_inside {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(hwnd), HOVER_TIMER);
        }
        if !auto_hide_on() {
            sink.hover(false);
        }
        sink.peek(false);
        run(hwnd, sink, action);
    }

    fn run(hwnd: HWND, sink: &dyn InputSink, action: HoverAction) {
        match action {
            HoverAction::None => {}
            HoverAction::Expand => sink.expand(),
            HoverAction::Collapse => sink.collapse(),
            HoverAction::Arm(ms) => unsafe {
                // One-shot: killed on fire; a re-arm replaces it.
                SetTimer(Some(hwnd), HOVER_TIMER, ms, None);
            },
        }
    }

    fn track_leave(hwnd: HWND) {
        let armed = INPUT.with(|i| std::mem::replace(&mut i.borrow_mut().tracking, true));
        if armed {
            return;
        }
        let mut t = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: `t` is a valid, fully initialised TRACKMOUSEEVENT.
        if unsafe { TrackMouseEvent(&mut t) }.is_err() {
            INPUT.with(|i| i.borrow_mut().tracking = false);
        }
    }

    /// The pointer is outside the hit window (after a capture ended).
    fn pointer_outside(hwnd: HWND) -> bool {
        let mut at = POINT::default();
        // SAFETY: plain out-parameter queries.
        unsafe { GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) != hwnd }
    }

    /// A control's capture ended (released, or taken away). With the pointer
    /// already `outside` the hit window (no `WM_MOUSELEAVE` comes for it):
    /// what `WM_MOUSELEAVE` does — forget the pointer (the revealed tab row,
    /// the progress hover; a later expand must not use its old spot), leave.
    fn capture_ended(hwnd: HWND, sink: &dyn InputSink, outside: bool) {
        if outside {
            sink.pointer_move(None);
            leave(hwnd, sink);
        }
    }

    /// The hit window's mouse handling. `None` = not ours, use the default.
    pub fn hit_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONDBLCLK | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_TIMER | WM_CAPTURECHANGED
            | WM_INPUT => {}
            _ => return None,
        }
        if msg == WM_TIMER && wparam.0 != HOVER_TIMER && wparam.0 != SWIPE_TIMER {
            return None;
        }
        let Some(sink) = sink() else { return (msg != WM_INPUT).then_some(LRESULT(0)) };
        let sink = &*sink;
        match msg {
            WM_INPUT => {
                raw_moved(sink);
                // DefWindowProc releases the raw input data.
                return None;
            }
            WM_MOUSEMOVE if INPUT.with(|i| i.borrow().press.is_some()) => {
                let at = to_screen(hwnd, lparam);
                let Some((start, was_active)) = INPUT.with(|i| i.borrow().press) else { unreachable!() };
                let (dx, dy) = (at.x - start.x, at.y - start.y);
                let active = was_active || dyn_style::position::past_slop(dx, dy);
                if active && !was_active {
                    // It is a drag: no hover open on the way.
                    INPUT.with(|i| {
                        let mut i = i.borrow_mut();
                        i.press = Some((start, true));
                        i.hover.cancel();
                    });
                    unsafe {
                        let _ = KillTimer(Some(hwnd), HOVER_TIMER);
                    }
                }
                if active {
                    sink.drag_move(dx, dy, shift(wparam));
                } else {
                    let (on_island, p) = locate(x_of(lparam), y_of(lparam));
                    sink.pointer_move(on_island.then_some(p));
                }
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (on_island, p) = locate(x_of(lparam), y_of(lparam));
                let captured = INPUT.with(|i| i.borrow().captured);
                // The point first: a hover that opens at once opens the side
                // of a paired island under it (`dyn_style::pair::hit_floating`).
                if !captured {
                    sink.pointer_move(on_island.then_some(p));
                }
                enter(hwnd, sink);
                if captured {
                    sink.pointer_drag(p);
                }
            }
            WM_MOUSELEAVE => {
                INPUT.with(|i| i.borrow_mut().tracking = false);
                // While a control or a drag holds the pointer the release decides.
                if !INPUT.with(|i| i.borrow().captured || i.borrow().press.is_some()) {
                    sink.pointer_move(None);
                    leave(hwnd, sink);
                }
            }
            WM_TIMER if wparam.0 == SWIPE_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), SWIPE_TIMER);
                }
                let dir = INPUT.with(|i| i.borrow_mut().swipe.end());
                sink.swipe_end(dir);
            }
            WM_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), HOVER_TIMER);
                }
                let s = sink.state();
                if INPUT.with(|i| i.borrow_mut().hover.fire(s)) {
                    sink.expand();
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (on_island, p) = locate(x_of(lparam), y_of(lparam));
                // Clicks on the hover-only part of the zone (tucked band, the strip
                // above the island) never act on the island.
                if on_island {
                    // A control (button, tab, progress bar) gets first refusal.
                    if sink.pointer_down(p) {
                        INPUT.with(|i| i.borrow_mut().captured = true);
                        unsafe {
                            SetCapture(hwnd);
                        }
                    } else if msg == WM_LBUTTONDOWN && sink.drag_begin() {
                        // Press-and-drag moves the island; a plain click opens it on release.
                        let at = to_screen(hwnd, lparam);
                        INPUT.with(|i| i.borrow_mut().press = Some((at, false)));
                        unsafe {
                            SetCapture(hwnd);
                        }
                    } else if msg == WM_LBUTTONDBLCLK {
                        sink.double_click();
                    } else {
                        INPUT.with(|i| i.borrow_mut().hover.cancel());
                        sink.click();
                    }
                }
            }
            WM_LBUTTONUP if INPUT.with(|i| i.borrow().press.is_some()) => {
                INPUT.with(|i| i.borrow_mut().press = None);
                unsafe {
                    let _ = ReleaseCapture();
                }
                if !sink.drag_end(shift(wparam)) {
                    INPUT.with(|i| i.borrow_mut().hover.cancel());
                    sink.click();
                }
                capture_ended(hwnd, sink, pointer_outside(hwnd));
            }
            WM_LBUTTONUP => {
                if INPUT.with(|i| std::mem::replace(&mut i.borrow_mut().captured, false)) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    sink.pointer_up(locate(x_of(lparam), y_of(lparam)).1);
                    // The pointer may have left while captured.
                    capture_ended(hwnd, sink, pointer_outside(hwnd));
                }
            }
            WM_CAPTURECHANGED => {
                // Capture was taken away (another window, Alt+Tab): end the drag
                // where it is, and catch up with a pointer that left meanwhile.
                if INPUT.with(|i| std::mem::replace(&mut i.borrow_mut().captured, false)) {
                    sink.pointer_cancel();
                    capture_ended(hwnd, sink, pointer_outside(hwnd));
                }
                // A drag drops where it is (an armed press that never moved does nothing).
                if INPUT.with(|i| i.borrow_mut().press.take()).is_some() {
                    sink.drag_end(false);
                    capture_ended(hwnd, sink, pointer_outside(hwnd));
                }
            }
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
                if locate(x_of(lparam), y_of(lparam)).0 {
                    sink.middle_click();
                }
            }
            WM_RBUTTONUP => {
                if locate(x_of(lparam), y_of(lparam)).0 {
                    sink.right_click();
                }
            }
            WM_MOUSEWHEEL => {
                // lParam is in screen coordinates here.
                let mut at = POINT { x: x_of(lparam), y: y_of(lparam) };
                // SAFETY: `at` is a valid point; `hwnd` is our window.
                let _ = unsafe { ScreenToClient(hwnd, &mut at) };
                if locate(at.x, at.y).0 {
                    let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16;
                    let now = unsafe { GetMessageTime() } as u32;
                    let steps = INPUT.with(|i| i.borrow_mut().scroll.feed(delta, now));
                    if steps != 0 {
                        sink.scroll_steps(steps);
                    }
                }
            }
            WM_MOUSEHWHEEL => {
                // Horizontal: a two-finger swipe or a tilt wheel. lParam is on screen.
                let mut at = POINT { x: x_of(lparam), y: y_of(lparam) };
                // SAFETY: `at` is a valid point; `hwnd` is our window.
                let _ = unsafe { ScreenToClient(hwnd, &mut at) };
                if locate(at.x, at.y).0 {
                    let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16;
                    let now = unsafe { GetMessageTime() } as u32;
                    let stretch = INPUT.with(|i| i.borrow_mut().swipe.feed(swipe_travel(delta), now));
                    // One-shot, replaced by every event: fires once the gesture is quiet.
                    unsafe {
                        SetTimer(Some(hwnd), SWIPE_TIMER, dyn_style::gesture::QUIET_MS, None);
                    }
                    sink.swipe_move(stretch);
                }
            }
            _ => unreachable!("filtered above"),
        }
        Some(LRESULT(0))
    }

    // ------------------------------------------------------------ ghost mode

    /// The display affinity for ghost mode: excluded from screenshots, screen
    /// recording and screen sharing (Windows 10 2004+), or normal.
    pub fn affinity(ghost: bool) -> WINDOW_DISPLAY_AFFINITY {
        if ghost {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        }
    }

    /// Ghost mode on both of the island's windows. Returns false if the system
    /// refused either (the island then stays visible to capture).
    pub fn set_ghost(panel: &Panel, on: bool) -> bool {
        let mut ok = true;
        for hwnd in [panel.hwnd(), panel.hit_hwnd()] {
            // SAFETY: both windows belong to this thread and outlive the call.
            if unsafe { SetWindowDisplayAffinity(hwnd, affinity(on)) }.is_err() {
                ok = false;
            }
        }
        ok
    }

    // -------------------------------------------------------- launch at login

    /// Make the Run-key entry match `want` (see [`login_action`]). `Err(actual)`
    /// when the registry could not be changed: the entry's real state.
    pub fn sync_launch_at_login(prev: Option<bool>, want: bool) -> Result<(), bool> {
        let registered = dyn_win_system::is_start_with_windows();
        match login_action(prev, want, registered) {
            Some(on) if !dyn_win_system::set_start_with_windows(on) => Err(dyn_win_system::is_start_with_windows()),
            _ => Ok(()),
        }
    }

    /// What [`apply_settings`] did.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Applied {
        /// Size or auto-hide changed: the island has to re-apply its mode.
        pub relayout: bool,
        /// Launch at login could not be changed; the setting should settle to
        /// this, the real state.
        pub login_failed: Option<bool>,
    }

    /// Apply a settings change to the windows and the OS: ghost mode, launch at
    /// login. `old` is `None` at startup.
    pub fn apply_settings(panel: &Panel, old: Option<&Behaviour>, new: &Behaviour) -> Applied {
        let c = changes(old, new);
        if c.ghost {
            let ok = set_ghost(panel, new.ghost);
            if !ok {
                eprintln!("22nd Dynamic: ghost mode {} refused by the system", new.ghost);
            }
        }
        let mut applied = Applied { relayout: c.relayout, login_failed: None };
        if c.login {
            if let Err(actual) = sync_launch_at_login(old.map(|o| o.launch_at_login), new.launch_at_login) {
                eprintln!("22nd Dynamic: launch at login could not be changed");
                applied.login_failed = Some(actual);
            }
        }
        applied
    }

    #[cfg(test)]
    mod capture_tests {
        use super::*;

        fn compact() -> InputState {
            InputState { mode: Mode::Compact, hover_open: true, hover_delay_ms: 90, keep_expanded: false }
        }

        /// Records what the input layer told it.
        #[derive(Default)]
        struct Recorder(RefCell<Vec<String>>);

        impl InputSink for Recorder {
            fn state(&self) -> InputState {
                compact()
            }
            fn hover(&self, inside: bool) {
                self.0.borrow_mut().push(format!("hover {inside}"));
            }
            fn expand(&self) {
                self.0.borrow_mut().push("expand".into());
            }
            fn collapse(&self) {
                self.0.borrow_mut().push("collapse".into());
            }
            fn click(&self) {}
            fn double_click(&self) {}
            fn middle_click(&self) {}
            fn scroll_steps(&self, _steps: i32) {}
            fn pointer_move(&self, p: Option<Point>) {
                self.0.borrow_mut().push(format!("move {p:?}"));
            }
        }

        /// A press released (or its capture taken away) off the island: the
        /// pointer's hover feedback goes (the revealed tab row, the progress
        /// hover; a later expand doesn't use the old spot) and the hover leaves.
        #[test]
        fn a_capture_ending_outside_forgets_the_pointer() {
            let sink = Recorder::default();
            INPUT.with(|i| {
                i.borrow_mut().hover.enter(compact());
            });
            capture_ended(HWND::default(), &sink, true);
            assert_eq!(*sink.0.borrow(), ["move None", "hover false"]);
            assert!(!INPUT.with(|i| i.borrow().hover.inside()));

            // Released over the island: the moves that follow carry on.
            let sink = Recorder::default();
            INPUT.with(|i| {
                i.borrow_mut().hover.enter(compact());
            });
            capture_ended(HWND::default(), &sink, false);
            assert!(sink.0.borrow().is_empty());
            assert!(INPUT.with(|i| i.borrow().hover.inside()));
        }

        /// Records clicks and the drag calls; a release is a drag once it moved.
        #[derive(Default)]
        struct Dragger {
            log: RefCell<Vec<String>>,
            moved: std::cell::Cell<bool>,
        }

        impl InputSink for Dragger {
            fn state(&self) -> InputState {
                compact()
            }
            fn hover(&self, _inside: bool) {}
            fn expand(&self) {}
            fn collapse(&self) {}
            fn click(&self) {
                self.log.borrow_mut().push("click".into());
            }
            fn double_click(&self) {}
            fn middle_click(&self) {}
            fn scroll_steps(&self, _steps: i32) {}
            fn drag_begin(&self) -> bool {
                self.log.borrow_mut().push("arm".into());
                true
            }
            fn drag_move(&self, dx: i32, dy: i32, free: bool) {
                self.moved.set(true);
                self.log.borrow_mut().push(format!("drag {dx} {dy} {free}"));
            }
            fn drag_end(&self, free: bool) -> bool {
                self.log.borrow_mut().push(format!("drop {free}"));
                self.moved.replace(false)
            }
        }

        fn at(x: i32, y: i32) -> LPARAM {
            LPARAM(((y as u16 as isize) << 16) | x as u16 as isize)
        }

        /// Press-and-drag moves the island past the slop (Shift = no snap) and
        /// the release drops it without a click; a press released in place clicks.
        #[test]
        fn a_press_that_moves_drags_and_one_that_does_not_clicks() {
            let sink = Rc::new(Dragger::default());
            install(sink.clone());
            let h = HWND::default();
            let send = |msg, w: usize, l| {
                hit_message(h, msg, WPARAM(w), l);
            };
            send(WM_LBUTTONDOWN, 0, at(10, 10));
            send(WM_MOUSEMOVE, 0, at(12, 11)); // within the slop
            send(WM_MOUSEMOVE, 0, at(30, 14));
            send(WM_MOUSEMOVE, MK_SHIFT.0 as usize, at(40, 20));
            send(WM_LBUTTONUP, MK_SHIFT.0 as usize, at(40, 20));
            let log: Vec<String> = sink.log.borrow().clone();
            assert_eq!(log, ["arm", "drag 20 4 false", "drag 30 10 true", "drop true"]);

            sink.log.borrow_mut().clear();
            send(WM_LBUTTONDOWN, 0, at(10, 10));
            send(WM_MOUSEMOVE, 0, at(11, 12));
            send(WM_LBUTTONUP, 0, at(11, 12));
            assert_eq!(*sink.log.borrow(), ["arm", "drop false", "click"]);
            assert!(INPUT.with(|i| i.borrow().press.is_none()));
            clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------- scroll

    // ---------------------------------------------------------- raw input

    #[test]
    fn raw_input_is_watched_only_for_auto_hide_on_a_visible_island() {
        assert!(raw_input_wanted(true, false));
        assert!(!raw_input_wanted(true, true), "hidden for a fullscreen app");
        assert!(!raw_input_wanted(false, false), "auto-hide off");
        assert!(!raw_input_wanted(false, true));
    }

    #[test]
    fn a_tilt_notch_is_a_whole_swipe_touchpad_travel_is_scaled() {
        use dyn_style::gesture::{SwipeDir, WheelSwipe, COMMIT_PT};
        // Scrolling right = fingers moving left.
        assert_eq!(swipe_travel(120), -COMMIT_PT);
        assert_eq!(swipe_travel(-240), 2.0 * COMMIT_PT);
        assert!((swipe_travel(60) + 13.0).abs() < 1e-9, "26 pt per 120 units");
        // A two-finger flick left (view scrolls right, ~600 units, inertia): one "next".
        let mut s = WheelSwipe::default();
        for i in 0..40 {
            s.feed(swipe_travel(15), i * 8);
        }
        assert_eq!(s.end(), Some(SwipeDir::Left));
        // A nudge of ~200 units springs back.
        for i in 0..10 {
            s.feed(swipe_travel(-20), 1000 + i * 8);
        }
        assert_eq!(s.end(), None);
    }

    #[test]
    fn wheel_multiples_of_120_are_notches() {
        assert_eq!(classify_wheel(120), Wheel::Notches(1));
        assert_eq!(classify_wheel(-120), Wheel::Notches(-1));
        assert_eq!(classify_wheel(240), Wheel::Notches(2));
        assert_eq!(classify_wheel(-360), Wheel::Notches(-3));
    }

    #[test]
    fn small_deltas_are_precise_touchpad_travel() {
        let Wheel::Precise(p) = classify_wheel(30) else { panic!("30 is not a notch") };
        assert!((p - 30.0 * 26.0 / 120.0).abs() < 1e-9);
        assert!(matches!(classify_wheel(-7), Wheel::Precise(p) if p < 0.0));
        assert!(matches!(classify_wheel(121), Wheel::Precise(_)), "not a clean multiple");
        assert!(matches!(classify_wheel(0), Wheel::Precise(p) if p == 0.0));
    }

    #[test]
    fn one_notch_is_one_step() {
        let mut s = Scroll::default();
        assert_eq!(s.feed(120, 0), 1);
        assert_eq!(s.feed(120, 50), 1);
        assert_eq!(s.feed(-120, 100), -1);
    }

    #[test]
    fn a_fast_spin_counts_every_notch() {
        let mut s = Scroll::default();
        assert_eq!(s.feed(360, 0), 3);
        assert_eq!(s.feed(-240, 10), -2);
    }

    #[test]
    fn touchpad_needs_120_units_per_step() {
        let mut s = Scroll::default();
        // 119 units of travel: not yet a step.
        let mut t = 0;
        let mut steps = 0;
        for _ in 0..7 {
            steps += s.feed(17, t);
            t += 16;
        }
        assert_eq!(steps, 0);
        // ... the next small delta crosses 120 (7 * 17 + 2 = 121 units).
        assert_eq!(s.feed(2, t), 1);
    }

    #[test]
    fn touchpad_and_wheel_feel_alike() {
        // A full 120 units of precise travel = one step, like one notch.
        let mut tp = Scroll::default();
        let steps: i32 = (0..12).map(|i| tp.feed(10, i * 10)).sum();
        assert_eq!(steps, 1);
        // Downward: the same, negative.
        let mut tp = Scroll::default();
        let steps: i32 = (0..24).map(|i| tp.feed(-10, i * 10)).sum();
        assert_eq!(steps, -2);
    }

    #[test]
    fn a_pause_ends_the_gesture() {
        let mut s = Scroll::default();
        assert_eq!(s.feed(100, 0), 0); // 100 of 120
        // 301 ms later: a new gesture, the partial step is forgotten.
        assert_eq!(s.feed(100, 301), 0);
        // Within the gap it would have completed a step.
        let mut s = Scroll::default();
        assert_eq!(s.feed(100, 0), 0);
        assert_eq!(s.feed(100, 300), 1);
    }

    #[test]
    fn message_time_wraps() {
        let mut s = Scroll::default();
        assert_eq!(s.feed(100, u32::MAX - 5), 0);
        // 10 ms later across the 32-bit wrap: same gesture.
        assert_eq!(s.feed(100, 4), 1);
    }

    #[test]
    fn touchpad_inertia_is_capped_per_burst() {
        let mut s = Scroll::default();
        // A flick: 10 steps worth of travel within 50 ms gives 2 steps.
        let steps: i32 = (0..10).map(|i| s.feed(120 + 1, i * 5)).sum();
        assert_eq!(steps, BURST_STEPS);
        // The next window allows more.
        assert_eq!(s.feed(121, 120), 1);
        // Wheel notches are never capped.
        let mut w = Scroll::default();
        assert_eq!(w.feed(600, 0), 5);
    }

    #[test]
    fn reversing_direction_drops_the_remainder() {
        let mut s = Scroll::default();
        assert_eq!(s.feed(60, 0), 0);
        assert_eq!(s.feed(-60, 10), 0);
        assert_eq!(s.feed(-60, 20), -1);
    }

    #[test]
    fn a_notch_clears_a_touchpad_remainder() {
        let mut s = Scroll::default();
        assert_eq!(s.feed(100, 0), 0);
        assert_eq!(s.feed(120, 10), 1);
        assert_eq!(s.feed(30, 20), 0, "starts from zero");
    }

    // -------------------------------------------------------------- hover

    fn st(mode: Mode) -> InputState {
        InputState { mode, hover_open: true, hover_delay_ms: 90, keep_expanded: false }
    }

    #[test]
    fn the_resting_island_peeks_before_it_opens() {
        assert!(peeks(st(Mode::Compact)));
        assert!(peeks(st(Mode::Idle)));
        assert!(peeks(st(Mode::Activity)));
        assert!(!peeks(st(Mode::Expanded)));
        // Opening at once leaves no time for a first stage.
        assert!(!peeks(InputState { hover_delay_ms: 0, ..st(Mode::Compact) }));
        // Hover-open off: the peek is all hovering does.
        assert!(peeks(InputState { hover_open: false, hover_delay_ms: 0, ..st(Mode::Compact) }));
    }

    #[test]
    fn enter_arms_the_delay_and_fire_opens() {
        let mut h = Hover::default();
        assert_eq!(h.enter(st(Mode::Idle)), HoverAction::Arm(90));
        assert!(h.inside());
        assert!(h.fire(st(Mode::Idle)));
    }

    #[test]
    fn leaving_before_the_delay_cancels_the_open() {
        let mut h = Hover::default();
        h.enter(st(Mode::Compact));
        assert_eq!(h.leave(st(Mode::Compact)), HoverAction::None);
        assert!(!h.fire(st(Mode::Compact)), "stale timer");
    }

    #[test]
    fn a_stale_fire_cannot_open_a_newer_hover() {
        let mut h = Hover::default();
        h.enter(st(Mode::Idle));
        h.leave(st(Mode::Idle));
        h.enter(st(Mode::Idle)); // re-armed
        assert!(h.fire(st(Mode::Idle)), "the live one fires");
        assert!(!h.fire(st(Mode::Idle)), "once");
    }

    #[test]
    fn delay_zero_expands_at_once_without_a_timer() {
        let mut h = Hover::default();
        let s = InputState { hover_delay_ms: 0, ..st(Mode::Idle) };
        assert_eq!(h.enter(s), HoverAction::Expand);
        assert!(!h.fire(s), "nothing was armed");
    }

    #[test]
    fn hover_open_off_never_expands() {
        let mut h = Hover::default();
        let s = InputState { hover_open: false, ..st(Mode::Idle) };
        assert_eq!(h.enter(s), HoverAction::None);
        assert!(h.inside(), "still tracked (auto-hide reveals on hover)");
        assert!(!h.fire(s));
    }

    #[test]
    fn activity_opens_on_hover_like_compact() {
        let mut h = Hover::default();
        assert_eq!(h.enter(st(Mode::Activity)), HoverAction::Arm(90));
    }

    #[test]
    fn entering_an_expanded_island_does_nothing() {
        let mut h = Hover::default();
        assert_eq!(h.enter(st(Mode::Expanded)), HoverAction::None);
        assert!(!h.fire(st(Mode::Expanded)));
    }

    #[test]
    fn leaving_the_expanded_island_collapses_it() {
        let mut h = Hover::default();
        h.enter(st(Mode::Idle));
        assert_eq!(h.leave(st(Mode::Expanded)), HoverAction::Collapse);
        assert!(!h.inside());
    }

    #[test]
    fn leaving_a_pinned_island_keeps_it_open() {
        let pinned = |mode| InputState { keep_expanded: true, ..st(mode) };
        let mut h = Hover::default();
        h.enter(st(Mode::Idle));
        assert_eq!(h.leave(pinned(Mode::Expanded)), HoverAction::None);
        assert!(!h.inside(), "the pointer still left");
        // Coming back to a pinned, expanded island arms nothing; unpinned, the
        // next leave collapses it again.
        assert_eq!(h.enter(pinned(Mode::Expanded)), HoverAction::None);
        assert_eq!(h.leave(st(Mode::Expanded)), HoverAction::Collapse);
    }

    #[test]
    fn leaving_a_resting_island_does_nothing() {
        let mut h = Hover::default();
        h.enter(st(Mode::Compact));
        assert_eq!(h.leave(st(Mode::Compact)), HoverAction::None);
    }

    #[test]
    fn repeated_enter_and_leave_are_ignored() {
        let mut h = Hover::default();
        assert_eq!(h.leave(st(Mode::Expanded)), HoverAction::None, "never entered");
        h.enter(st(Mode::Idle));
        assert_eq!(h.enter(st(Mode::Idle)), HoverAction::None, "already inside");
        assert!(h.fire(st(Mode::Idle)), "the first arming is intact");
    }

    #[test]
    fn a_click_cancels_the_pending_hover_open() {
        let mut h = Hover::default();
        h.enter(st(Mode::Idle));
        h.cancel();
        assert!(!h.fire(st(Mode::Idle)));
        assert!(h.inside(), "the pointer is still there");
    }

    #[test]
    fn fire_does_nothing_once_expanded() {
        let mut h = Hover::default();
        h.enter(st(Mode::Idle));
        assert!(!h.fire(st(Mode::Expanded)));
    }

    // -------------------------------------------------------------- login

    #[test]
    fn login_follows_the_setting() {
        assert_eq!(login_action(Some(false), true, false), Some(true));
        assert_eq!(login_action(Some(true), false, true), Some(false));
        assert_eq!(login_action(Some(true), true, true), None, "already set");
        assert_eq!(login_action(Some(false), false, false), None);
    }

    #[test]
    fn startup_only_adds_never_removes() {
        assert_eq!(login_action(None, true, false), Some(true), "self-heal");
        assert_eq!(login_action(None, false, true), None, "a default-settings run keeps an installed entry");
        assert_eq!(login_action(None, true, true), None);
    }

    #[test]
    fn a_repaired_registry_is_left_alone() {
        // The setting changed but the registry already agrees.
        assert_eq!(login_action(Some(false), true, true), None);
    }

    // ----------------------------------------------------------- settings

    fn b() -> Behaviour {
        Behaviour { scale: 1.0, auto_hide: false, ghost: false, launch_at_login: false }
    }

    #[test]
    fn behaviour_reads_the_config() {
        let mut c = Config::default();
        c.island.scale = 2.0;
        c.island.ghost_mode = true;
        c.island.auto_hide_top_edge = true;
        c.system.launch_at_login = true;
        assert_eq!(
            Behaviour::from_config(&c),
            Behaviour { scale: 1.25, auto_hide: true, ghost: true, launch_at_login: true }
        );
    }

    #[test]
    fn startup_applies_ghost_and_login_but_needs_no_relayout() {
        let on = Behaviour { ghost: true, ..b() };
        assert_eq!(changes(None, &on), Changes { ghost: true, login: true, relayout: false });
        assert_eq!(changes(None, &b()), Changes { ghost: false, login: true, relayout: false });
    }

    #[test]
    fn only_what_changed_is_touched() {
        assert_eq!(changes(Some(&b()), &b()), Changes::default());
        assert!(changes(Some(&b()), &Behaviour { ghost: true, ..b() }).ghost);
        assert!(changes(Some(&b()), &Behaviour { launch_at_login: true, ..b() }).login);
        let c = changes(Some(&b()), &Behaviour { scale: 1.1, ..b() });
        assert!(c.relayout && !c.ghost && !c.login);
        assert!(changes(Some(&b()), &Behaviour { auto_hide: true, ..b() }).relayout);
    }
}

#[cfg(all(test, windows))]
mod win_tests {
    use windows::Win32::UI::WindowsAndMessaging::{WDA_EXCLUDEFROMCAPTURE, WDA_NONE};

    use super::*;

    #[test]
    fn ghost_mode_excludes_from_capture() {
        assert_eq!(affinity(true), WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(affinity(false), WDA_NONE);
    }

    /// The real thing: both of the island's windows (the panel is layered and
    /// click-through, the hit window has no redirection bitmap) accept
    /// `WDA_EXCLUDEFROMCAPTURE` and take it off again.
    #[test]
    fn ghost_mode_applies_to_both_windows() {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity;

        use crate::window::Panel;

        let Ok(panel) = Panel::create() else {
            eprintln!("no desktop to create windows on: skipped");
            return;
        };
        let affinity_of = |h| {
            let mut a = 0u32;
            unsafe { GetWindowDisplayAffinity(h, &mut a) }.expect("GetWindowDisplayAffinity");
            a
        };
        assert!(set_ghost(&panel, true), "the system refused WDA_EXCLUDEFROMCAPTURE");
        for h in [panel.hwnd(), panel.hit_hwnd()] {
            assert_eq!(affinity_of(h), WDA_EXCLUDEFROMCAPTURE.0);
        }
        assert!(set_ghost(&panel, false));
        for h in [panel.hwnd(), panel.hit_hwnd()] {
            assert_eq!(affinity_of(h), WDA_NONE.0);
        }
    }

    /// The real thing: a collapse keeps the card's hit window, and one one-shot
    /// later (the message loop running) it settles on the pill.
    #[test]
    fn the_hit_window_springs_then_settles() {
        use std::time::{Duration, Instant};

        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetWindowRect, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        };

        use crate::motion::Spring;
        use crate::placement::{place, settling_duration};
        use crate::window::Panel;

        if crate::ui::init().is_err() {
            eprintln!("no message window: skipped");
            return;
        }
        let Ok(panel) = Panel::create() else {
            eprintln!("no desktop to create windows on: skipped");
            return;
        };
        let size = || {
            let mut r = RECT::default();
            unsafe { GetWindowRect(panel.hit_hwnd(), &mut r) }.expect("GetWindowRect");
            (r.right - r.left, r.bottom - r.top)
        };
        let card = place((420.0, 206.0), Mode::Expanded, true, false, 1.0).zone(1.0);
        let pill = place((250.0, 34.0), Mode::Compact, true, false, 1.0).zone(1.0);
        let dims = |z: crate::placement::Zone| (z.hit.right - z.hit.left, z.hit.bottom - z.hit.top);
        apply_zone(&panel, card, None);
        assert_eq!(size(), dims(card));

        let start = Instant::now();
        apply_zone(&panel, pill, Some(Spring::SMOOTH));
        assert_eq!(size(), dims(card), "still the card while it springs");
        let mut msg = MSG::default();
        while size() != dims(pill) && start.elapsed() < Duration::from_secs(3) {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let took = start.elapsed().as_secs_f64();
        assert_eq!(size(), dims(pill), "settled on the pill");
        assert!(took >= settling_duration(Spring::SMOOTH) - 0.02, "settled after {took} s");
        // Clicks are read against the settled hit window.
        assert_eq!(island_point(0, 0), Some(pill.island_point(pill.hit.left, pill.hit.top)));

        // A jump cancels a pending settle.
        apply_zone(&panel, card, Some(Spring::SNAPPY));
        apply_zone(&panel, pill, None);
        assert_eq!(size(), dims(pill));
        crate::ui::shutdown();
    }

    #[test]
    fn mouse_coordinates_are_signed_words() {
        use windows::Win32::Foundation::LPARAM;
        // (-5, 7): the high and low words are signed 16-bit.
        let l = LPARAM((((7_i32 as u32) << 16) | (-5_i32 as u16 as u32)) as isize);
        assert_eq!((x_of(l), y_of(l)), (-5, 7));
        let l = LPARAM((((-1200_i32 as u16 as u32) << 16) | 3000) as isize);
        assert_eq!((x_of(l), y_of(l)), (3000, -1200));
    }
}
