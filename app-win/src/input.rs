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
//! one one-shot timer on the hit window.
//!
// Integration is by the island / controller (see the Task 7 report); until then
// parts of this module are only reached from its tests.
#![allow(dead_code)]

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
            Wheel::Precise(points) => self.acc.feed(points, true, false),
        }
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

    /// The pointer left the hit zone: cancels a pending open.
    pub fn leave(&mut self, s: InputState) -> HoverAction {
        if !self.inside {
            return HoverAction::None;
        }
        self.inside = false;
        self.gen += 1;
        self.pending = None;
        if s.mode == Mode::Expanded {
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

// ====================================================================== clicks

/// What a mouse-button message means for the island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Left button, first click: opens the island (unless a control takes it).
    Click,
    /// Left button, second click of a double-click: activate the source app.
    Double,
    /// Middle button: play / pause.
    Middle,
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
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetMessageTime, KillTimer, SetTimer, SetWindowDisplayAffinity, WindowFromPoint,
        WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_DISPLAY_AFFINITY, WM_CAPTURECHANGED, WM_LBUTTONDBLCLK,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WM_TIMER,
    };

    use super::*;
    use crate::placement::Zone;
    use crate::window::Panel;

    /// Pointer position in the island's own design DIPs (origin at its top-left).
    pub type Point = (f32, f32);

    /// Hover-open timer, on the hit window.
    pub const HOVER_TIMER: usize = 0x2201;

    /// `WM_MOUSELEAVE` (`TrackMouseEvent`); `windows` keeps it in `Win32_UI_Controls`.
    const WM_MOUSELEAVE: u32 = 0x02A3;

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
        /// Scroll over the island: signed volume steps (+ = up).
        fn scroll_steps(&self, steps: i32);

        /// Left button pressed on the island at `p`. Return true when a control
        /// takes it (a button, a tab, the progress bar): no open-on-click then,
        /// and the pointer is captured until the button is released
        /// ([`pointer_drag`](Self::pointer_drag), [`pointer_up`](Self::pointer_up)).
        fn pointer_down(&self, _p: Point) -> bool {
            false
        }
        fn pointer_drag(&self, _p: Point) {}
        fn pointer_up(&self, _p: Point) {}
    }

    /// `input: ...` on stderr, stamped with the time (Unix ms modulo 10^6) so the
    /// hover delay can be read off the log.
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
    /// Used when `DYN_DEBUG` is set and nothing else is installed.
    #[derive(Default)]
    pub struct DebugSink {
        mode: Cell<Option<Mode>>,
    }

    impl DebugSink {
        fn mode(&self) -> Mode {
            self.mode.get().unwrap_or(Mode::Idle)
        }
    }

    impl InputSink for DebugSink {
        fn state(&self) -> InputState {
            let d = Config::default().island;
            InputState { mode: self.mode(), hover_open: d.hover_open, hover_delay_ms: d.hover_delay_ms }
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
        zone: Option<Zone>,
        /// `TrackMouseEvent(TME_LEAVE)` is armed on the hit window.
        tracking: bool,
        /// A control took the left button: moves and the release go to it.
        captured: bool,
    }

    thread_local! {
        static SINK: RefCell<Option<Rc<dyn InputSink>>> = const { RefCell::new(None) };
        static INPUT: RefCell<Input> = RefCell::new(Input::default());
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
        INPUT.with(|i| *i.borrow_mut() = Input::default());
    }

    /// The sink: the installed one, or - with `DYN_DEBUG` set and none installed -
    /// a [`DebugSink`], so the message path can be exercised standalone.
    fn sink() -> Option<Rc<dyn InputSink>> {
        SINK.with(|s| {
            let mut s = s.borrow_mut();
            if s.is_none() && std::env::var_os("DYN_DEBUG").is_some() {
                *s = Some(Rc::new(DebugSink::default()));
            }
            s.clone()
        })
    }

    /// Place the hit window and remember the zone for click gating / pointer
    /// coordinates. Call from the island's `apply` after every placement.
    pub fn apply_zone(panel: &Panel, zone: Zone) {
        panel.set_hit_rect(windows::Win32::Foundation::RECT {
            left: zone.hit.left,
            top: zone.hit.top,
            right: zone.hit.right,
            bottom: zone.hit.bottom,
        });
        INPUT.with(|i| i.borrow_mut().zone = Some(zone));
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
                let (px, py) = (z.hit.left + x, z.hit.top + y);
                (z.on_island(px, py), z.island_point(px, py))
            }
            None => (true, (x as f32, y as f32)),
        })
    }

    fn state_of(sink: &dyn InputSink) -> InputState {
        sink.state()
    }

    fn enter(hwnd: HWND, sink: &dyn InputSink) {
        // Every mouse move lands here: the common case must stay a flag check.
        if INPUT.with(|i| i.borrow().hover.inside()) {
            return;
        }
        let s = state_of(sink);
        let action = INPUT.with(|i| i.borrow_mut().hover.enter(s));
        sink.hover(true);
        run(hwnd, sink, action);
    }

    fn leave(hwnd: HWND, sink: &dyn InputSink) {
        let s = state_of(sink);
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
        sink.hover(false);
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

    fn press(msg: u32) -> Option<Press> {
        match msg {
            WM_LBUTTONDOWN => Some(Press::Click),
            WM_LBUTTONDBLCLK => Some(Press::Double),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => Some(Press::Middle),
            _ => None,
        }
    }

    /// The hit window's mouse handling. `None` = not ours, use the default.
    pub fn hit_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONDBLCLK | WM_MOUSEWHEEL | WM_TIMER | WM_CAPTURECHANGED => {}
            _ => return None,
        }
        if msg == WM_TIMER && wparam.0 != HOVER_TIMER {
            return None;
        }
        let Some(sink) = sink() else { return Some(LRESULT(0)) };
        let sink = &*sink;
        match msg {
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                enter(hwnd, sink);
                if INPUT.with(|i| i.borrow().captured) {
                    sink.pointer_drag(locate(x_of(lparam), y_of(lparam)).1);
                }
            }
            WM_MOUSELEAVE => {
                INPUT.with(|i| i.borrow_mut().tracking = false);
                // While a control holds the pointer the release decides.
                if !INPUT.with(|i| i.borrow().captured) {
                    leave(hwnd, sink);
                }
            }
            WM_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), HOVER_TIMER);
                }
                let s = state_of(sink);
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
                    } else if press(msg) == Some(Press::Double) {
                        sink.double_click();
                    } else {
                        INPUT.with(|i| i.borrow_mut().hover.cancel());
                        sink.click();
                    }
                }
            }
            WM_LBUTTONUP => {
                if INPUT.with(|i| std::mem::replace(&mut i.borrow_mut().captured, false)) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    sink.pointer_up(locate(x_of(lparam), y_of(lparam)).1);
                    // The pointer may have left while captured.
                    let mut at = POINT::default();
                    // SAFETY: plain out-parameter queries.
                    let outside = unsafe { GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) != hwnd };
                    if outside {
                        leave(hwnd, sink);
                    }
                }
            }
            WM_CAPTURECHANGED => {
                // Capture was taken away (another window, Alt+Tab): end the drag.
                if INPUT.with(|i| std::mem::replace(&mut i.borrow_mut().captured, false)) {
                    sink.pointer_up((0.0, 0.0));
                }
            }
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
                if locate(x_of(lparam), y_of(lparam)).0 {
                    sink.middle_click();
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

    /// Make the Run-key entry match `want` (see [`login_action`]).
    pub fn sync_launch_at_login(prev: Option<bool>, want: bool) -> bool {
        match login_action(prev, want, dyn_win_system::is_start_with_windows()) {
            Some(on) => dyn_win_system::set_start_with_windows(on),
            None => true,
        }
    }

    /// Apply a settings change to the windows and the OS: ghost mode, launch at
    /// login. `old` is `None` at startup. Returns whether Size or auto-hide
    /// changed, i.e. the island has to re-apply its mode.
    pub fn apply_settings(panel: &Panel, old: Option<&Behaviour>, new: &Behaviour) -> bool {
        let c = changes(old, new);
        if c.ghost {
            let ok = set_ghost(panel, new.ghost);
            if std::env::var_os("DYN_DEBUG").is_some() {
                log!("ghost mode {} -> {}", new.ghost, if ok { "applied" } else { "REFUSED" });
            }
        }
        if c.login {
            sync_launch_at_login(old.map(|o| o.launch_at_login), new.launch_at_login);
        }
        c.relayout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------- scroll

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
        InputState { mode, hover_open: true, hover_delay_ms: 90 }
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
