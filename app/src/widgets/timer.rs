//! Focus timer.
//!
//! - [`FocusTimer`]: pure model on a wall-clock deadline with an injectable
//!   [`Clock`] (unit tested; no tick counting — remaining time is always
//!   `deadline - now`, so it stays right across sleep and view rebuilds).
//! - Engine (module functions): one app-wide timer on the main thread that
//!   schedules the finish callback, drives a 1 Hz text tick only while somebody
//!   is looking, and keeps every [`TimerView`] in sync.
//! - [`TimerView`]: the expanded-island view (420 × 178) with a progress ring
//!   animated by CoreAnimation (one linear `strokeEnd` animation for the whole
//!   remaining time — the ring never redraws per second on our side).

use std::cell::{OnceCell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSButton, NSEvent, NSFontWeightMedium, NSFontWeightSemibold, NSMenu,
    NSMenuItem, NSSound, NSTextAlignment, NSTextField, NSView,
};
use objc2_core_foundation::CGFloat;
use objc2_foundation::{MainThreadMarker, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSString};
use objc2_quartz_core::{
    kCALineCapRound, kCAMediaTimingFunctionLinear, CABasicAnimation, CAMediaTiming,
    CAMediaTimingFunction, CAShapeLayer, CATransaction,
};

use dyn_style::look::{Label, SYSTEM_ORANGE};
use dyn_style::focus;
use dyn_style::text::{self as tokens, CAPTION};

use super::{color, label, label_white, layer, mono_label, rect, round, styled, symbol, top_rect, tracked, white};

// ================================================================ model

/// Wall-clock source in seconds (any epoch).
pub trait Clock {
    fn now(&self) -> f64;
}

/// `SystemTime` — keeps counting while the Mac sleeps.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Set to the full duration, not started.
    Ready,
    /// Counting down to `deadline` (clock seconds).
    Running { deadline: f64 },
    Paused { remaining: f64 },
    /// Reached zero (the finish callback has fired).
    Finished,
}

#[derive(Clone, Debug)]
pub struct FocusTimer<C: Clock = SystemClock> {
    clock: C,
    duration: f64,
    phase: Phase,
}

/// Preset lengths in minutes.
pub const PRESETS: [u32; 4] = [5, 15, 25, 50];
/// Choices offered by the "Custom" chip.
pub const CUSTOM_CHOICES: [u32; 10] = [1, 2, 3, 10, 20, 30, 45, 60, 90, 120];
/// Allowed custom range in minutes.
pub const MAX_MINUTES: u32 = 600;

impl<C: Clock> FocusTimer<C> {
    pub fn new(clock: C, minutes: u32) -> Self {
        FocusTimer { clock, duration: minutes.clamp(1, MAX_MINUTES) as f64 * 60.0, phase: Phase::Ready }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Full length in seconds.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn minutes(&self) -> u32 {
        (self.duration / 60.0).round() as u32
    }

    /// Change the length (1…600 min). Resets to `Ready`.
    pub fn set_minutes(&mut self, minutes: u32) {
        self.duration = minutes.clamp(1, MAX_MINUTES) as f64 * 60.0;
        self.phase = Phase::Ready;
    }

    /// Ready/Finished → run the full duration; Paused → resume; Running → no-op.
    pub fn start(&mut self) {
        let now = self.clock.now();
        self.phase = match self.phase {
            Phase::Ready | Phase::Finished => Phase::Running { deadline: now + self.duration },
            Phase::Paused { remaining } => Phase::Running { deadline: now + remaining },
            running @ Phase::Running { .. } => running,
        };
    }

    pub fn pause(&mut self) {
        if let Phase::Running { .. } = self.phase {
            let remaining = self.remaining();
            self.phase = if remaining > 0.0 { Phase::Paused { remaining } } else { Phase::Finished };
        }
    }

    pub fn resume(&mut self) {
        if let Phase::Paused { .. } = self.phase {
            self.start();
        }
    }

    /// Start/pause button: Running → pause, anything else → start/resume.
    pub fn toggle(&mut self) {
        match self.phase {
            Phase::Running { .. } => self.pause(),
            _ => self.start(),
        }
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Ready;
    }

    /// Seconds left (never negative).
    pub fn remaining(&self) -> f64 {
        match self.phase {
            Phase::Ready => self.duration,
            Phase::Running { deadline } => (deadline - self.clock.now()).max(0.0),
            Phase::Paused { remaining } => remaining,
            Phase::Finished => 0.0,
        }
    }

    /// Elapsed fraction, 0.0 (just started) … 1.0 (done).
    pub fn progress(&self) -> f64 {
        (1.0 - self.remaining() / self.duration).clamp(0.0, 1.0)
    }

    pub fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    /// Running or paused — what the island shows as a live activity.
    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Running { .. } | Phase::Paused { .. })
    }

    /// Move Running → Finished once the deadline has passed. Returns `true`
    /// exactly once per run, on the transition.
    pub fn poll(&mut self) -> bool {
        if let Phase::Running { deadline } = self.phase {
            if self.clock.now() >= deadline {
                self.phase = Phase::Finished;
                return true;
            }
        }
        false
    }

    /// "24:59" (or "1:05:00" for an hour or more).
    pub fn compact_text(&self) -> String {
        format_clock(self.remaining())
    }

    /// Shift a running deadline (dev preview only).
    fn skip(&mut self, secs: f64) {
        if let Phase::Running { deadline } = self.phase {
            self.phase = Phase::Running { deadline: deadline - secs };
        }
    }
}

/// Countdown text. Rounds *up* so the display reads "0:01" until the very end.
pub fn format_clock(secs: f64) -> String {
    let s = secs.max(0.0).ceil() as u64;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

// ================================================================ engine

type Callback = Rc<dyn Fn()>;

struct Engine {
    timer: FocusTimer,
    /// Bumped on every change; stale finish checks compare against it.
    generation: u64,
    ticking: bool,
    on_finish: Option<Callback>,
    on_update: Option<Callback>,
    views: Vec<Weak<TimerView>>,
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::new(Engine {
        timer: FocusTimer::new(SystemClock, 25),
        generation: 0,
        ticking: false,
        on_finish: None,
        on_update: None,
        views: Vec::new(),
    });
}

fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> R {
    ENGINE.with(|e| f(&mut e.borrow_mut()))
}

/// Read the app-wide timer.
pub fn with_timer<R>(f: impl FnOnce(&FocusTimer) -> R) -> R {
    with(|e| f(&e.timer))
}

/// Called once when a run reaches zero. The integrator shows a transient
/// activity and plays [`play_finish_sound`].
pub fn set_on_finish(f: impl Fn() + 'static) {
    with(|e| e.on_finish = Some(Rc::new(f)));
}

/// Called on every state change and once per second while running — use it
/// to refresh the compact island (`compact_text()` / `progress()`).
pub fn set_on_update(f: impl Fn() + 'static) {
    with(|e| e.on_update = Some(Rc::new(f)));
    ensure_ticking();
}

pub fn start() {
    mutate(|t| t.start());
}
pub fn pause() {
    mutate(|t| t.pause());
}
pub fn resume() {
    mutate(|t| t.resume());
}
pub fn toggle() {
    mutate(|t| t.toggle());
}
pub fn reset() {
    mutate(|t| t.reset());
}
pub fn set_minutes(minutes: u32) {
    mutate(|t| t.set_minutes(minutes));
}

pub fn phase() -> Phase {
    with_timer(|t| t.phase())
}
pub fn minutes() -> u32 {
    with_timer(|t| t.minutes())
}
pub fn remaining() -> f64 {
    with_timer(|t| t.remaining())
}
/// Elapsed fraction 0…1 (for a compact ring beside the notch).
pub fn progress() -> f64 {
    with_timer(|t| t.progress())
}
/// "24:59" — for the compact island.
pub fn compact_text() -> String {
    with_timer(|t| t.compact_text())
}
pub fn is_running() -> bool {
    with_timer(|t| t.is_running())
}
/// Running or paused: the island should show the timer as a live activity.
pub fn is_active() -> bool {
    with_timer(|t| t.is_active())
}

/// `NSSound(named: "Glass")`.
pub fn play_finish_sound() {
    if let Some(sound) = NSSound::soundNamed(&NSString::from_str("Glass")) {
        sound.play();
    }
}

#[doc(hidden)]
/// Dev preview: pretend `secs` of the current run have passed.
pub fn debug_skip(secs: f64) {
    mutate(|t| t.skip(secs));
}

fn mutate(f: impl FnOnce(&mut FocusTimer)) {
    let finished = with(|e| {
        f(&mut e.timer);
        e.generation += 1;
        e.timer.poll()
    });
    changed(true);
    if finished {
        fire_finish();
    }
}

/// After any change: re-arm the finish deadline, refresh views and listeners.
fn changed(full_sync: bool) {
    let (generation, running, remaining) = with(|e| (e.generation, e.timer.is_running(), e.timer.remaining()));
    if running {
        // Wall-clock dispatch so the finish fires on time after sleep.
        super::dispatch_after_wall(remaining + 0.02, move || check_finish(generation));
    }
    sync_views(full_sync);
    notify_update();
    ensure_ticking();
}

fn check_finish(generation: u64) {
    // Check the generation *before* polling: a stale callback must not move the
    // current run to Finished (that would swallow the real finish event).
    let Some((finished, running)) = with(|e| (e.generation == generation).then(|| (e.timer.poll(), e.timer.is_running()))) else {
        return;
    };
    if finished {
        with(|e| e.generation += 1);
        sync_views(true);
        notify_update();
        fire_finish();
    } else if running {
        // Woke early (shouldn't happen with a wall-clock deadline): re-arm.
        let left = remaining();
        super::dispatch_after_wall(left + 0.02, move || check_finish(generation));
    }
}

fn fire_finish() {
    if let Some(cb) = with(|e| e.on_finish.clone()) {
        cb();
    }
}

fn notify_update() {
    if let Some(cb) = with(|e| e.on_update.clone()) {
        cb();
    }
}

fn live_views() -> Vec<Retained<TimerView>> {
    with(|e| {
        e.views.retain(|w| w.load().is_some());
        e.views.iter().filter_map(|w| w.load()).collect()
    })
}

fn sync_views(full: bool) {
    for v in live_views() {
        v.sync(full);
    }
}

/// Run a 1 Hz tick (aligned to the displayed second) while the timer runs
/// and someone is watching: a visible `TimerView` or an `on_update` listener.
fn ensure_ticking() {
    let should = with(|e| !e.ticking && e.timer.is_running() && (e.on_update.is_some() || e.views.iter().any(|w| w.load().is_some_and(|v| v.is_visible()))));
    if !should {
        return;
    }
    with(|e| e.ticking = true);
    let left = remaining();
    let frac = left - left.floor();
    let delay = if frac < 0.005 { 1.0 } else { frac } + 0.005;
    super::dispatch_after(delay, || {
        with(|e| e.ticking = false);
        for v in live_views() {
            if v.is_visible() {
                v.sync(false);
            }
        }
        notify_update();
        ensure_ticking();
    });
}

// ================================================================ view

/// Ring, status and wing: the dark-mode system orange.
const ACCENT: (f64, f64, f64) = SYSTEM_ORANGE;
/// Countdown digits: 50 pt semibold, tabular (as Windows), display tracking.
const DIGITS_PT: CGFloat = 50.0;
/// The page is laid out top-down (`top_rect`): the island shows the top
/// `layout::page_heights::TIMER` (156) of it, 4 pt of which hang under the
/// floating island's bottom edge — the ring sits centred in the 152 pt left.
const RING_SIDE: CGFloat = 128.0;
const RING_TOP: CGFloat = 12.0;
const RING: NSRect = NSRect {
    origin: NSPoint { x: 26.0, y: super::EXPANDED.height - RING_TOP - RING_SIDE },
    size: objc2_foundation::NSSize { width: RING_SIDE, height: RING_SIDE },
};
/// Right column, from the page top: status line, digits + reset, chips.
const STATUS_TOP: CGFloat = 10.0;
const DIGITS_TOP: CGFloat = 29.0;
const RESET_TOP: CGFloat = 43.0;
const CHIPS_TOP: CGFloat = 107.0;
const RING_WIDTH: CGFloat = 8.0;
/// Equal capsules on an 8 pt gap (`dyn_style::focus`, both apps).
const CHIP_W: CGFloat = focus::CHIP_W as CGFloat;
const CHIP_H: CGFloat = focus::CHIP_H as CGFloat;
const RIGHT_X: CGFloat = focus::CHIPS_X as CGFloat;

pub struct TimerIvars {
    progress: OnceCell<Retained<CAShapeLayer>>,
    digits: OnceCell<Retained<NSTextField>>,
    status: OnceCell<Retained<NSTextField>>,
    toggle: OnceCell<Retained<NSButton>>,
    reset: OnceCell<Retained<NSButton>>,
    chips: OnceCell<Vec<Retained<NSButton>>>,
    custom: OnceCell<Retained<NSButton>>,
}

define_class!(
    /// Focus timer as shown in the expanded island (420 wide; the top
    /// `layout::page_heights::TIMER` of the 178 pt page coordinates). Any number of
    /// these can exist; they all mirror the one app-wide timer.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TimerIvars]
    pub struct TimerView;

    unsafe impl NSObjectProtocol for TimerView {}

    impl TimerView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            self.sync(true);
            ensure_ticking();
        }

        #[unsafe(method(viewDidUnhide))]
        fn view_did_unhide(&self) {
            self.sync(true);
            ensure_ticking();
        }

        #[unsafe(method(timerToggle:))]
        fn action_toggle(&self, _s: Option<&AnyObject>) {
            toggle();
        }

        #[unsafe(method(timerReset:))]
        fn action_reset(&self, _s: Option<&AnyObject>) {
            reset();
        }

        #[unsafe(method(timerPreset:))]
        fn action_preset(&self, sender: Option<&NSButton>) {
            if let Some(b) = sender {
                set_minutes(b.tag() as u32);
            }
        }

        #[unsafe(method(timerCustom:))]
        fn action_custom(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let mtm = self.mtm();
            let menu = NSMenu::new(mtm);
            let current = minutes();
            for m in CUSTOM_CHOICES {
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(&super::strings::minutes_item(crate::settings::language(), m)),
                        Some(sel!(timerPick:)),
                        &NSString::from_str(""),
                    )
                };
                unsafe { item.setTarget(Some(self)) };
                item.setTag(m as isize);
                if m == current {
                    item.setState(objc2_app_kit::NSControlStateValueOn);
                }
                menu.addItem(&item);
            }
            menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, b.bounds().size.height + 4.0), Some(b));
        }

        #[unsafe(method(timerPick:))]
        fn action_pick(&self, sender: Option<&NSMenuItem>) {
            if let Some(item) = sender {
                set_minutes(item.tag() as u32);
            }
        }
    }
);

impl TimerView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TimerIvars {
            progress: OnceCell::new(),
            digits: OnceCell::new(),
            status: OnceCell::new(),
            toggle: OnceCell::new(),
            reset: OnceCell::new(),
            chips: OnceCell::new(),
            custom: OnceCell::new(),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.setWantsLayer(true);
        this.build(mtm);
        with(|e| e.views.push(Weak::from_retained(&this)));
        this.sync(true);
        this
    }

    fn is_visible(&self) -> bool {
        self.window().is_some() && !self.isHiddenOrHasHiddenAncestor()
    }

    fn build(&self, mtm: MainThreadMarker) {
        let iv = self.ivars();
        let accent = color(ACCENT.0, ACCENT.1, ACCENT.2, 1.0);

        // Ring: track + progress arc from 12 o'clock, clockwise.
        let ring = super::layer_view(mtm, RING);
        let rl = layer(&ring);
        let b = ring.bounds();
        let path = objc2_core_graphics::CGMutablePath::new();
        unsafe {
            objc2_core_graphics::CGMutablePath::add_arc(
                Some(&path),
                std::ptr::null(),
                b.size.width / 2.0,
                b.size.height / 2.0,
                (b.size.width - RING_WIDTH) / 2.0,
                PI / 2.0,
                PI / 2.0 - 2.0 * PI,
                true,
            );
        }
        let track = CAShapeLayer::new();
        let progress = CAShapeLayer::new();
        for (l, c) in [(&track, label_white(Label::Quaternary)), (&progress, accent.clone())] {
            l.setFrame(b);
            l.setPath(Some(&path));
            l.setFillColor(None);
            l.setStrokeColor(Some(&c.CGColor()));
            l.setLineWidth(RING_WIDTH);
            l.setLineCap(unsafe { kCALineCapRound });
            rl.addSublayer(l);
        }
        self.addSubview(&ring);

        let toggle = icon_button(mtm, "play.fill", 30.0, self, sel!(timerToggle:));
        toggle.setFrame(rect(RING.origin.x + (RING.size.width - 64.0) / 2.0, RING.origin.y + (RING.size.height - 64.0) / 2.0, 64.0, 64.0));
        round(&toggle, 32.0, Some(&white(0.08)));
        self.addSubview(&toggle);

        // Right column: status, digits + reset, chips.
        let status = label(mtm, CAPTION.size, unsafe { NSFontWeightMedium }, CAPTION.alpha);
        status.setFrame(top_rect(RIGHT_X + 2.0, STATUS_TOP, 200.0, 15.0));
        self.addSubview(&status);

        let digits = mono_label(mtm, DIGITS_PT, unsafe { NSFontWeightSemibold }, Label::Primary.alpha());
        digits.setFrame(top_rect(RIGHT_X - 2.0, DIGITS_TOP, 186.0, 62.0));
        self.addSubview(&digits);

        let reset = icon_button(mtm, "arrow.counterclockwise", 13.0, self, sel!(timerReset:));
        reset.setFrame(top_rect(420.0 - 22.0 - 32.0, RESET_TOP, 32.0, 32.0));
        round(&reset, 16.0, Some(&white(0.12)));
        self.addSubview(&reset);

        let mut chips = Vec::new();
        for (i, m) in PRESETS.iter().enumerate() {
            let chip = chip_button(mtm, "", self, sel!(timerPreset:));
            chip.setTag(*m as isize);
            chip.setFrame(top_rect(CGFloat::from(focus::chip_x(i)), CHIPS_TOP, CHIP_W, CHIP_H));
            self.addSubview(&chip);
            chips.push(chip);
        }
        let custom = chip_button(mtm, "", self, sel!(timerCustom:));
        custom.setFrame(top_rect(CGFloat::from(focus::chip_x(PRESETS.len())), CHIPS_TOP, CHIP_W, CHIP_H));
        self.addSubview(&custom);

        let _ = iv.progress.set(progress);
        let _ = iv.digits.set(digits);
        let _ = iv.status.set(status);
        let _ = iv.toggle.set(toggle);
        let _ = iv.reset.set(reset);
        let _ = iv.chips.set(chips);
        let _ = iv.custom.set(custom);
    }

    /// Re-set the page's text in the current language (Studio changed it).
    pub fn localize(&self) {
        self.sync(true);
    }

    /// Refresh from the engine. `full` also re-syncs the ring animation and
    /// controls; the per-second tick only updates the text.
    fn sync(&self, full: bool) {
        let (phase, left, mins) = with_timer(|t| (t.phase(), t.remaining(), t.minutes()));
        let iv = self.ivars();
        if let Some(d) = iv.digits.get() {
            set_tracked(d, &format_clock(left), tokens::tracking(DIGITS_PT, false), None);
        }
        if !full {
            self.correct_ring_drift();
            return;
        }
        let status = super::strings::status_text(
            crate::settings::language(),
            match phase {
                Phase::Ready => super::strings::Status::Ready(mins),
                Phase::Running { .. } => super::strings::Status::Running,
                Phase::Paused { .. } => super::strings::Status::Paused,
                Phase::Finished => super::strings::Status::Finished,
            },
        );
        if let Some(s) = iv.status.get() {
            let (r, g, b) = ACCENT;
            let c = if matches!(phase, Phase::Running { .. } | Phase::Finished) { color(r, g, b, 1.0) } else { label_white(Label::Secondary) };
            s.setTextColor(Some(&c));
            set_tracked(s, &status, CAPTION.tracking, Some(&c));
        }
        if let Some(t) = iv.toggle.get() {
            let name = match phase {
                Phase::Running { .. } => "pause.fill",
                Phase::Finished => "arrow.clockwise",
                _ => "play.fill",
            };
            if let Some(img) = symbol(name, 30.0) {
                t.setImage(Some(&img));
            }
            use crate::accessibility::label as ax;
            let what = match phase {
                Phase::Running { .. } => ax::TIMER_PAUSE,
                Phase::Finished => ax::TIMER_RESTART,
                _ => ax::TIMER_START,
            };
            crate::accessibility::set_label(t, ax::t(what));
        }
        if let Some(r) = iv.reset.get() {
            crate::accessibility::set_label(r, crate::accessibility::label::t(crate::accessibility::label::TIMER_RESET));
            let on = phase != Phase::Ready;
            r.setEnabled(on);
            // Disabled: Tertiary glyph on a Quaternary fill (still legible).
            r.setContentTintColor(Some(&label_white(if on { Label::Primary } else { Label::Tertiary })));
            let fill = if on { white(0.12) } else { label_white(Label::Quaternary) };
            layer(r).setBackgroundColor(Some(&fill.CGColor()));
        }
        let lang = crate::settings::language();
        let mut preset_hit = false;
        for chip in iv.chips.get().into_iter().flatten() {
            let m = chip.tag() as u32;
            let selected = m == mins;
            preset_hit |= selected;
            style_chip(chip, &super::strings::chip_label(lang, m), selected);
            let ax = crate::accessibility::label::t(crate::accessibility::label::TIMER_MINUTES);
            crate::accessibility::set_label(chip, &ax.replace("{n}", &m.to_string()));
        }
        if let Some(c) = iv.custom.get() {
            let title = if preset_hit { "···".to_string() } else { super::strings::chip_label(lang, mins) };
            style_chip(c, &title, !preset_hit);
            crate::accessibility::set_label(c, crate::accessibility::label::t(crate::accessibility::label::TIMER_CUSTOM));
        }
        self.sync_ring(phase, left, with_timer(|t| t.duration()));
    }

    /// Ring = remaining fraction. While running, one linear animation from
    /// the current fraction to 0 over the remaining time.
    fn sync_ring(&self, phase: Phase, left: f64, duration: f64) {
        let Some(p) = self.ivars().progress.get() else { return };
        let frac = (left / duration).clamp(0.0, 1.0);
        let key = NSString::from_str("countdown");
        p.removeAnimationForKey(&key);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let running = matches!(phase, Phase::Running { .. }) && left > 0.0;
        // At rest (Ready) only the grey track shows: a full accent ring
        // would read as "done" (UI/UX audit, timer).
        let ready = matches!(phase, Phase::Ready);
        p.setStrokeEnd(if running || ready { 0.0 } else { frac });
        CATransaction::commit();
        if running {
            let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("strokeEnd")));
            unsafe {
                anim.setFromValue(Some(&NSNumber::new_f64(frac)));
                anim.setToValue(Some(&NSNumber::new_f64(0.0)));
                anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionLinear)));
            }
            anim.setDuration(left);
            p.addAnimation_forKey(&anim, Some(&key));
        }
    }

    /// The render server's clock pauses during sleep; if the ring has fallen
    /// more than a second behind the wall clock, re-sync it.
    fn correct_ring_drift(&self) {
        let Some(p) = self.ivars().progress.get() else { return };
        let (phase, left, duration) = with_timer(|t| (t.phase(), t.remaining(), t.duration()));
        if !matches!(phase, Phase::Running { .. }) {
            return;
        }
        let shown = unsafe { p.presentationLayer() }
            .map(|l| unsafe { Retained::cast_unchecked::<CAShapeLayer>(l) }.strokeEnd())
            .unwrap_or(0.0);
        if ((shown - left / duration) * duration).abs() > 1.0 {
            self.sync_ring(phase, left, duration);
        }
    }
}

impl TimerView {
    /// Increase Contrast switched: re-tint what the view walk can't reach
    /// (the ring's track sublayer, chip and status titles) from the
    /// contrast-aware ramp.
    pub fn restyle(&self) {
        if let Some(track) = self.ivars().progress.get().and_then(|p| p.superlayer()).and_then(|r| unsafe { r.sublayers() }).and_then(|s| s.firstObject()) {
            if let Ok(track) = track.downcast::<CAShapeLayer>() {
                track.setStrokeColor(Some(&label_white(Label::Quaternary).CGColor()));
            }
        }
        self.sync(true);
    }
}

/// Symbol button with the island's press feedback (scale 0.92, spring back).
fn icon_button(_mtm: MainThreadMarker, name: &str, points: CGFloat, target: &NSView, action: objc2::runtime::Sel) -> Retained<NSButton> {
    let img = symbol(name, points).expect("SF Symbol");
    let b = crate::island::press_button(&img, target, action);
    b.setContentTintColor(Some(&label_white(Label::Primary)));
    b
}

/// Set `t`'s text with `tracking` points of letter spacing, in its font and
/// `fg` (or its text colour).
pub(crate) fn set_tracked(t: &NSTextField, text: &str, tracking: f64, fg: Option<&objc2_app_kit::NSColor>) {
    let Some(font) = t.font() else { return };
    let Some(fg) = fg.map(objc2::Message::retain).or_else(|| t.textColor()) else { return };
    t.setAttributedStringValue(&tracked(text, &font, &fg, tracking));
}

fn chip_button(mtm: MainThreadMarker, title: &str, target: &NSView, action: objc2::runtime::Sel) -> Retained<NSButton> {
    let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm) };
    b.setBordered(false);
    b.setAlignment(NSTextAlignment::Center);
    round(&b, CHIP_H / 2.0, Some(&white(0.08)));
    b
}

/// A chip in `dyn_style::focus::chip_look`: the selected one an orange-tinted
/// capsule, the others neutral; monospaced digits so "5m" and "50m" align.
fn style_chip(b: &NSButton, title: &str, selected: bool) {
    let font = objc2_app_kit::NSFont::monospacedDigitSystemFontOfSize_weight(focus::CHIP_PT, unsafe { NSFontWeightMedium });
    let ((fr, fg_, fb, fa), (tr, tg, tb, ta)) = focus::chip_look(selected, false);
    let high = crate::accessibility::increase_contrast();
    // Increase Contrast: the neutral text moves up the ramp.
    let ta = if selected { ta } else { Label::Secondary.alpha_for(high) };
    b.setAttributedTitle(&styled(title, &font, &color(tr, tg, tb, ta)));
    layer(b).setBackgroundColor(Some(&color(fr, fg_, fb, if high && !selected { fa * 2.0 } else { fa }).CGColor()));
}

// ================================================================ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn timer_page_fits_its_content_height() {
        // The floating island shows the page's top `TIMER` minus the 4 pt
        // the pages container hangs below its edge.
        let visible = CGFloat::from(dyn_style::layout::page_heights::TIMER) - 4.0;
        let top_of = |r: NSRect| super::super::EXPANDED.height - r.origin.y - r.size.height;
        let ring_top = top_of(RING);
        assert_eq!(ring_top, visible - ring_top - RING.size.height, "ring centred in what shows");
        for (top, h) in [(STATUS_TOP, 15.0), (DIGITS_TOP, 62.0), (RESET_TOP, 32.0), (CHIPS_TOP, CHIP_H)] {
            assert!(top >= 8.0 && top + h <= visible - 8.0, "right column row at {top} fits");
        }
    }

    #[derive(Clone)]
    struct FakeClock(Rc<Cell<f64>>);

    impl FakeClock {
        fn new() -> Self {
            FakeClock(Rc::new(Cell::new(1_000.0)))
        }
        fn advance(&self, secs: f64) {
            self.0.set(self.0.get() + secs);
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> f64 {
            self.0.get()
        }
    }

    #[test]
    fn counts_down_from_wall_clock_deadline() {
        let clock = FakeClock::new();
        let mut t = FocusTimer::new(clock.clone(), 25);
        assert_eq!(t.phase(), Phase::Ready);
        assert_eq!(t.compact_text(), "25:00");
        assert_eq!(t.progress(), 0.0);

        t.start();
        clock.advance(0.4);
        assert_eq!(t.compact_text(), "25:00"); // rounds up
        clock.advance(0.6);
        assert_eq!(t.compact_text(), "24:59");
        clock.advance(299.0);
        assert_eq!(t.remaining(), 1200.0);
        assert!((t.progress() - 0.2).abs() < 1e-9);
        assert!(!t.poll());
    }

    #[test]
    fn pause_freezes_and_resume_continues() {
        let clock = FakeClock::new();
        let mut t = FocusTimer::new(clock.clone(), 5);
        t.start();
        clock.advance(60.0);
        t.pause();
        assert_eq!(t.phase(), Phase::Paused { remaining: 240.0 });
        clock.advance(1_000.0); // time passes while paused
        assert_eq!(t.remaining(), 240.0);
        assert!(!t.poll());
        t.toggle(); // resume
        assert!(t.is_running());
        clock.advance(40.0);
        assert_eq!(t.compact_text(), "03:20");
    }

    #[test]
    fn finishes_once_and_reset_restores() {
        let clock = FakeClock::new();
        let mut t = FocusTimer::new(clock.clone(), 15);
        t.start();
        clock.advance(15.0 * 60.0 - 0.5);
        assert!(!t.poll());
        assert_eq!(t.compact_text(), "00:01");
        clock.advance(0.5);
        assert!(t.poll());
        assert_eq!(t.phase(), Phase::Finished);
        assert!(!t.poll(), "finish reported only once");
        assert_eq!(t.remaining(), 0.0);
        assert_eq!(t.progress(), 1.0);
        assert!(!t.is_active());

        t.reset();
        assert_eq!(t.phase(), Phase::Ready);
        assert_eq!(t.remaining(), 900.0);

        // Finished → start runs the full length again.
        t.start();
        clock.advance(900.0);
        assert!(t.poll());
        t.start();
        assert_eq!(t.remaining(), 900.0);
    }

    #[test]
    fn deadline_survives_long_gaps() {
        // A long sleep: no ticks at all, remaining is still exact.
        let clock = FakeClock::new();
        let mut t = FocusTimer::new(clock.clone(), 50);
        t.start();
        clock.advance(49.0 * 60.0);
        assert_eq!(t.compact_text(), "01:00");
        clock.advance(3600.0);
        assert_eq!(t.remaining(), 0.0);
        assert!(t.poll());
    }

    #[test]
    fn set_minutes_clamps_and_resets() {
        let clock = FakeClock::new();
        let mut t = FocusTimer::new(clock.clone(), 25);
        t.start();
        t.set_minutes(0);
        assert_eq!(t.phase(), Phase::Ready);
        assert_eq!(t.minutes(), 1);
        t.set_minutes(10_000);
        assert_eq!(t.minutes(), MAX_MINUTES);
        t.set_minutes(45);
        assert_eq!(t.compact_text(), "45:00");
    }

    #[test]
    fn pause_after_deadline_finishes() {
        let clock = FakeClock::new();
        let mut t = FocusTimer::new(clock.clone(), 1);
        t.start();
        clock.advance(61.0);
        t.pause();
        assert_eq!(t.phase(), Phase::Finished);
    }

    #[test]
    fn clock_format() {
        assert_eq!(format_clock(0.0), "00:00");
        assert_eq!(format_clock(-3.0), "00:00");
        assert_eq!(format_clock(59.01), "01:00");
        assert_eq!(format_clock(1499.0), "24:59");
        assert_eq!(format_clock(3900.0), "1:05:00");
    }
}
