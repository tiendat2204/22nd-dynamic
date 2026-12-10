//! The Focus timer page of the expanded island (behaviour of
//! `app/src/widgets/timer.rs`).
//!
//! * [`TimerEngine`]: `dyn_widgets::timer::FocusTimer` driven by an injected
//!   `Instant`.
//! * [`view_model`]: what the page shows for a timer state (pure, tested).
//! * [`TimerPage`]: the Composition visuals: progress ring, start / pause
//!   button, status line, big countdown, reset, preset chips and the "custom"
//!   chip. At rest the ring is a neutral grey (orange reads as "done"); while
//!   a run counts down the chips fade out and the countdown column springs
//!   down to centre on the ring.
//!
//! The ring is a stroked ellipse whose `TrimEnd` runs one linear keyframe
//! animation for the whole remaining time, so the ring never redraws per
//! second; only the countdown text does (one one-shot timer per displayed
//! second, armed from `FocusTimer::next_wake`).

use std::cell::{Cell, RefCell};
use std::time::Instant;

use dyn_settings::Language;
use dyn_widgets::timer::{FocusTimer, Phase, PRESETS};
use windows::core::{Result, HSTRING};
use windows::UI::Composition::{
    CompositionColorBrush, CompositionEllipseGeometry, CompositionStrokeCap, ContainerVisual, ShapeVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::layout::timer as lay;
use super::strings::{self, Status};
use super::vis::{add, color, container, fade, secs, white, Rounded};
use crate::contrast;
use crate::layout::Rect;
use crate::motion;
use crate::render::{label, HAlign, Renderer, Rgba, TextStyle, TextSurface, Weight};
use dyn_style::look::{Label, SYSTEM_ORANGE};
use dyn_style::text as tokens;

/// The timer's orange: the dark-mode system orange (ring, hot status).
pub const ACCENT: (f32, f32, f32) = (SYSTEM_ORANGE.0 as f32, SYSTEM_ORANGE.1 as f32, SYSTEM_ORANGE.2 as f32);

/// A white fill at alpha `a` (button, chip, track). Under High Contrast it
/// moves up the same ramp as the text (`contrast::alpha`, macOS `label_white`
/// / `swap_ramp`), so the island's translucent fills don't vanish on its
/// solid black. Text colours are NOT passed through here: the renderer maps
/// them when it draws.
fn fill(a: f32, high_contrast: bool) -> Rgba {
    white(contrast::alpha(a, high_contrast))
}

/// The ring's track, like every other track: Quaternary.
fn ring_track(high_contrast: bool) -> Rgba {
    fill(Label::Quaternary.alpha() as f32, high_contrast)
}

/// The ring's arc: the timer's orange once a run started (running, paused,
/// done); a neutral grey at rest, so a timer that has not run never reads
/// as "done".
fn ring_arc(status: Status, high_contrast: bool) -> Rgba {
    match status {
        Status::Ready(_) => fill(Label::Tertiary.alpha() as f32, high_contrast),
        _ => (ACCENT.0, ACCENT.1, ACCENT.2, 1.0),
    }
}

// ------------------------------------------------------------------ engine

/// The focus timer, driven by an injected `Instant` (`QueryPerformanceCounter`
/// on Windows, which keeps counting while the PC sleeps, so a countdown that
/// spans a sleep is exact without any wall-clock bookkeeping).
#[derive(Clone, Debug, Default)]
pub struct TimerEngine {
    timer: FocusTimer,
}

impl TimerEngine {
    pub fn timer(&self) -> &FocusTimer {
        &self.timer
    }

    /// Finish a run whose deadline passed. Returns `true` exactly once per
    /// run, on the finishing transition: play the sound and show the activity
    /// when it does.
    pub fn sync(&mut self, now: Instant) -> bool {
        self.timer.poll(now)
    }

    /// Start / pause button. Returns whether a pending finish was reported first.
    pub fn toggle(&mut self, now: Instant) -> bool {
        let finished = self.sync(now);
        self.timer.toggle(now);
        finished
    }

    pub fn reset(&mut self, now: Instant) -> bool {
        let finished = self.sync(now);
        self.timer.reset();
        finished
    }

    /// A preset chip: pick the length (and reset to ready). Returns the finish flag.
    pub fn set_minutes(&mut self, minutes: u32, now: Instant) -> bool {
        let finished = self.sync(now);
        self.timer.set_minutes(minutes);
        finished
    }

    /// Move a running countdown forward by `by` (dev previews).
    #[cfg(any(debug_assertions, test))]
    pub fn skip(&mut self, by: std::time::Duration, now: Instant) {
        self.timer.skip(by, now);
    }

    /// "24:59" while running or paused, `None` otherwise (the compact island
    /// shows the timer only while it is active).
    pub fn compact_text(&self, now: Instant) -> Option<String> {
        self.timer.is_active().then(|| self.timer.compact_text(now))
    }

    /// Milliseconds until the displayed second changes (at least 1), if running.
    pub fn next_wake_ms(&self, now: Instant) -> Option<u32> {
        let wake = self.timer.next_wake(now)?;
        // +1 ms: a timer that fires a hair early would show the old second.
        let ms = wake.saturating_duration_since(now).as_millis() as u32 + 1;
        Some(ms.max(1))
    }
}

// ------------------------------------------------------------------ view model

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleGlyph {
    Play,
    Pause,
    Restart,
}

/// How the ring is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ring {
    /// A still arc covering `fraction` of the circle.
    Still(f32),
    /// Counting down: from `from` to nothing, linearly over `secs`.
    Run { from: f32, secs: f64 },
}

/// Everything the page shows for one timer state.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewModel {
    pub status: Status,
    /// Status in the accent colour (running or done).
    pub hot: bool,
    pub digits: String,
    pub toggle: ToggleGlyph,
    pub reset_enabled: bool,
    pub preset_selected: Vec<bool>,
    pub custom_title: String,
    pub custom_selected: bool,
    /// The run's length (the custom chip's "45m" in the page's language).
    pub minutes: u32,
    pub ring: Ring,
}

pub fn view_model(t: &FocusTimer, now: Instant) -> ViewModel {
    let mins = t.minutes();
    let left = t.remaining(now);
    let frac = (left.as_secs_f64() / t.duration().as_secs_f64()).clamp(0.0, 1.0) as f32;
    let phase = t.phase();
    let preset_selected: Vec<bool> = PRESETS.iter().map(|&m| m == mins).collect();
    let preset_hit = preset_selected.iter().any(|&s| s);
    ViewModel {
        status: match phase {
            Phase::Ready => Status::Ready(mins),
            Phase::Running { .. } => Status::Running,
            Phase::Paused { .. } => Status::Paused,
            Phase::Finished => Status::Finished,
        },
        hot: matches!(phase, Phase::Running { .. } | Phase::Finished),
        digits: t.compact_text(now),
        toggle: match phase {
            Phase::Running { .. } => ToggleGlyph::Pause,
            Phase::Finished => ToggleGlyph::Restart,
            _ => ToggleGlyph::Play,
        },
        reset_enabled: phase != Phase::Ready,
        preset_selected,
        custom_title: if preset_hit { "···".to_string() } else { format!("{mins}m") },
        custom_selected: !preset_hit,
        minutes: mins,
        ring: match phase {
            Phase::Running { .. } if !left.is_zero() => Ring::Run { from: frac, secs: left.as_secs_f64() },
            _ => Ring::Still(frac),
        },
    }
}

// ------------------------------------------------------------------ visuals

struct Chip {
    bg: Rounded,
    label: TextSurface,
}

#[derive(Default)]
struct PageState {
    vm: Option<ViewModel>,
    hover: Option<lay::Hit>,
    lang: Language,
    /// Windows High Contrast is on ([`TimerPage::set_high_contrast`]).
    high_contrast: bool,
}

pub struct TimerPage {
    r: Renderer,
    _track: ShapeVisual,
    track_brush: CompositionColorBrush,
    ring: ShapeVisual,
    ring_geo: CompositionEllipseGeometry,
    ring_brush: CompositionColorBrush,
    /// Status, countdown and reset: springs down while a run counts down.
    column: ContainerVisual,
    /// The preset and custom chips: faded out while a run counts down.
    chip_row: ContainerVisual,
    /// The running layout as last shown (`None`: not shown yet).
    running: Cell<Option<bool>>,
    toggle: Rounded,
    toggle_glyph: TextSurface,
    status: TextSurface,
    digits: TextSurface,
    reset: Rounded,
    reset_glyph: TextSurface,
    chips: Vec<Chip>,
    custom: Chip,
    state: RefCell<PageState>,
    /// A ring animation is running (stopped when the page is hidden).
    animating: Cell<bool>,
}

/// The countdown: semibold tabular figures (Apple asks for medium weight or
/// more in the island; the light 50 pt read thin on the glass).
const DIGITS: TextStyle = {
    let mut s = TextStyle::text(50.0, Weight::Semibold, Label::Primary.alpha() as f32);
    s.tabular = true;
    s.tracking = tokens::tracking(50.0, false) as f32;
    s
};
/// "Focus · 25 min": the shared sentence-case caption (Secondary).
const STATUS: TextStyle = TextStyle::from_token(tokens::CAPTION);

/// Start / pause disc fill: lightens on hover.
fn toggle_fill(hover: bool, high_contrast: bool) -> Rgba {
    fill(if hover { 0.14 } else { 0.08 }, high_contrast)
}

/// Reset button (fill, glyph): a live button lightens on hover; a disabled
/// one is a Tertiary glyph on a Quaternary fill so it stays legible. The
/// glyph is text (the renderer applies High Contrast), the fill is not.
fn reset_look(enabled: bool, hover: bool, high_contrast: bool) -> (Rgba, Rgba) {
    if enabled {
        (fill(if hover { 0.20 } else { 0.12 }, high_contrast), label(Label::Primary))
    } else {
        (ring_track(high_contrast), label(Label::Tertiary))
    }
}

/// Preset / custom chip (fill, text): `dyn_style::focus::chip_look` (as
/// macOS) — the selected one an orange-tinted capsule with orange text, the
/// others a faint white fill with Secondary text; hover lifts the fill, High
/// Contrast strengthens it.
fn chip_look(selected: bool, hover: bool, high_contrast: bool) -> (Rgba, Rgba) {
    let ((r, g, b, a), (tr, tg, tb, ta)) = dyn_style::focus::chip_look(selected, hover);
    let bg = if selected {
        (r as f32, g as f32, b as f32, contrast::alpha(a as f32, high_contrast))
    } else {
        fill(a as f32, high_contrast)
    };
    (bg, (tr as f32, tg as f32, tb as f32, ta as f32))
}

/// Status line colour: orange while the timer is hot, else the caption's Secondary.
fn status_color(hot: bool) -> Rgba {
    if hot {
        (ACCENT.0, ACCENT.1, ACCENT.2, 1.0)
    } else {
        STATUS.color
    }
}

fn ring_shape(
    r: &Renderer,
    parent: &ContainerVisual,
    brush: &CompositionColorBrush,
    round: bool,
) -> Result<(ShapeVisual, CompositionEllipseGeometry)> {
    let c = r.compositor();
    let rect = lay::RING;
    let visual = c.CreateShapeVisual()?;
    visual.SetOffset(Vector3 { X: rect.x, Y: rect.y, Z: 0.0 })?;
    visual.SetSize(Vector2 { X: rect.w, Y: rect.h })?;
    // An ellipse geometry's path starts at 12 o'clock and runs clockwise (checked
    // on screen), so `TrimEnd` retracts the arc towards 12 like the macOS ring.
    let geo = c.CreateEllipseGeometry()?;
    geo.SetCenter(Vector2 { X: rect.w / 2.0, Y: rect.h / 2.0 })?;
    let radius = (rect.w - lay::RING_WIDTH) / 2.0;
    geo.SetRadius(Vector2 { X: radius, Y: radius })?;
    let shape = c.CreateSpriteShapeWithGeometry(&geo)?;
    shape.SetStrokeBrush(brush)?;
    shape.SetStrokeThickness(lay::RING_WIDTH)?;
    if round {
        shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
    }
    visual.Shapes()?.Append(&shape)?;
    add(parent, &visual)?;
    Ok((visual, geo))
}

impl TimerPage {
    /// Build the page's visuals inside `parent` (the island's timer page container).
    pub fn new(r: &Renderer, parent: &ContainerVisual) -> Result<TimerPage> {
        let c = r.compositor();
        let k = r.scale();
        let root = container(c, parent)?;

        let track_brush = c.CreateColorBrushWithColor(color(ring_track(r.high_contrast())))?;
        let (track, _) = ring_shape(r, &root, &track_brush, false)?;
        let ring_brush = c.CreateColorBrushWithColor(color(ring_arc(Status::Ready(0), r.high_contrast())))?;
        let (ring, ring_geo) = ring_shape(r, &root, &ring_brush, true)?;

        let text = |parent: &ContainerVisual, style: TextStyle, frame: Rect| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(parent, t.visual())?;
            t.set_frame(frame)?;
            Ok(t)
        };

        let toggle = Rounded::new(c, &root, lay::TOGGLE, lay::TOGGLE.w / 2.0, white(0.08), k)?;
        let toggle_glyph = text(&root, TextStyle::icon(30.0, label(Label::Primary)), lay::TOGGLE)?;
        let column = container(c, &root)?;
        let status = text(&column, STATUS, lay::STATUS)?;
        let digits = text(&column, DIGITS, lay::DIGITS)?;
        let reset = Rounded::new(c, &column, lay::RESET, lay::RESET.w / 2.0, white(0.12), k)?;
        let reset_glyph = text(&column, TextStyle::icon(13.0, label(Label::Primary)), lay::RESET)?;
        reset_glyph.set_text(super::glyph::RESET)?;

        let chip_row = container(c, &root)?;
        let chip_style = TextStyle::mono(12.0, Label::Primary.alpha() as f32).align(HAlign::Center);
        let chip = |rect: Rect| -> Result<Chip> {
            let bg = Rounded::new(c, &chip_row, rect, lay::CHIP_H / 2.0, white(0.10), k)?;
            let label = text(&chip_row, chip_style, rect)?;
            Ok(Chip { bg, label })
        };
        let mut chips = Vec::new();
        for (i, m) in PRESETS.iter().enumerate() {
            let ch = chip(lay::chip(i))?;
            ch.label.set_text(&strings::chip_label(Language::En, *m))?;
            chips.push(ch);
        }
        let custom = chip(lay::custom_chip(PRESETS.len()))?;

        Ok(TimerPage {
            r: r.clone(),
            _track: track,
            track_brush,
            ring,
            ring_geo,
            ring_brush,
            column,
            chip_row,
            running: Cell::new(None),
            toggle,
            toggle_glyph,
            status,
            digits,
            reset,
            reset_glyph,
            chips,
            custom,
            state: RefCell::new(PageState { high_contrast: r.high_contrast(), ..PageState::default() }),
            animating: Cell::new(false),
        })
    }

    /// Show a whole timer state (state changes, language change, page shown).
    pub fn apply(&self, vm: &ViewModel, lang: Language) -> Result<()> {
        {
            let mut st = self.state.borrow_mut();
            st.vm = Some(vm.clone());
            st.lang = lang;
        }
        self.digits.set_text(&vm.digits)?;
        self.status.set_text(&strings::status_text(lang, vm.status))?;
        self.toggle_glyph.set_text(super::glyph::toggle(vm.toggle))?;
        // Chip lengths in the page's language ("25m", "25p", "25分").
        for (chip, &m) in self.chips.iter().zip(PRESETS.iter()) {
            chip.label.set_text(&strings::chip_label(lang, m))?;
        }
        let custom = if vm.custom_selected { strings::chip_label(lang, vm.minutes) } else { vm.custom_title.clone() };
        self.custom.label.set_text(&custom)?;
        self.set_running(vm.status == Status::Running)?;
        self.paint()?;
        self.set_ring(vm.ring)
    }

    /// A run counting down hides the chips (noise during a run) and centres
    /// the countdown column on the ring; animated after the first showing.
    fn set_running(&self, running: bool) -> Result<()> {
        let was = self.running.replace(Some(running));
        if was == Some(running) {
            return Ok(());
        }
        let y = if running { lay::RUN_SHIFT } else { 0.0 };
        let c = self.r.compositor();
        let chips = if running { 0.0 } else { 1.0 };
        if was.is_none() {
            motion::rest(&self.column, "Offset.Y", y)?;
            self.column.SetOffset(Vector3 { X: 0.0, Y: y, Z: 0.0 })?;
            return fade(c, &self.chip_row, chips, 0.0);
        }
        let a = motion::natural_motion(c, motion::Spring { duration: 0.35, bounce: 0.0 })?;
        motion::spring_to(&self.column, "Offset.Y", y, &a)?;
        fade(c, &self.chip_row, chips, dyn_style::timing::REVEAL.fade)
    }

    /// The chips are shown (and take clicks): no run is counting down.
    pub fn chips_shown(&self) -> bool {
        self.running.get() != Some(true)
    }

    /// The displayed second changed: the countdown text only.
    pub fn tick(&self, digits: &str) -> Result<()> {
        if let Some(vm) = self.state.borrow_mut().vm.as_mut() {
            vm.digits = digits.to_string();
        }
        self.digits.set_text(digits)
    }

    /// Windows High Contrast on or off: the ring's track and every button and
    /// chip fill move up the High Contrast ramp (or back); the island's
    /// `apply_contrast` reaches this through `Pages::set_reveal`.
    pub fn set_high_contrast(&self, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.state.borrow_mut().high_contrast, on) == on {
            return Ok(());
        }
        self.track_brush.SetColor(color(ring_track(on)))?;
        if let Some(vm) = self.state.borrow().vm.as_ref() {
            self.ring_brush.SetColor(color(ring_arc(vm.status, on)))?;
        }
        self.paint()
    }

    /// The pointer moved over `hit` (or off every control).
    pub fn set_hover(&self, hit: Option<lay::Hit>) -> Result<()> {
        {
            let mut st = self.state.borrow_mut();
            if st.hover == hit {
                return Ok(());
            }
            st.hover = hit;
        }
        self.paint()
    }

    /// Stop the ring animation (the page is no longer shown): nothing animates
    /// off screen. `apply` starts it again.
    pub fn suspend(&self) -> Result<()> {
        if self.animating.replace(false) {
            motion::stop(&self.ring_geo, "TrimEnd")?;
        }
        Ok(())
    }

    fn set_ring(&self, ring: Ring) -> Result<()> {
        motion::stop(&self.ring_geo, "TrimEnd")?;
        self.animating.set(false);
        match ring {
            Ring::Still(f) => {
                self.ring_geo.SetTrimEnd(f)?;
                // A zero-length round cap would still draw a dot.
                self.ring.SetIsVisible(f > 0.001)
            }
            Ring::Run { from, secs: s } => {
                self.ring.SetIsVisible(true)?;
                let c = self.r.compositor();
                let linear = c.CreateLinearEasingFunction()?;
                let a = c.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrameWithEasingFunction(0.0, from, &linear)?;
                a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &linear)?;
                a.SetDuration(secs(s))?;
                self.ring_geo.StartAnimation(&HSTRING::from("TrimEnd"), &a)?;
                self.animating.set(true);
                Ok(())
            }
        }
    }

    /// Button, chip and label colours from the current state and hover.
    fn paint(&self) -> Result<()> {
        let st = self.state.borrow();
        let Some(vm) = st.vm.as_ref() else { return Ok(()) };
        let on = |h: lay::Hit| st.hover == Some(h);
        let hc = st.high_contrast;
        self.toggle.set_fill(toggle_fill(on(lay::Hit::Toggle), hc))?;

        let (bg, glyph) = reset_look(vm.reset_enabled, on(lay::Hit::Reset), hc);
        self.reset.set_fill(bg)?;
        self.reset_glyph.set_color(glyph)?;

        self.status.set_color(status_color(vm.hot))?;
        self.ring_brush.SetColor(color(ring_arc(vm.status, hc)))?;

        let paint_chip = |chip: &Chip, selected: bool, hover: bool| -> Result<()> {
            let (bg, fg) = chip_look(selected, hover, hc);
            chip.bg.set_fill(bg)?;
            chip.label.set_color(fg)
        };
        for (i, chip) in self.chips.iter().enumerate() {
            paint_chip(chip, vm.preset_selected.get(i).copied().unwrap_or(false), on(lay::Hit::Preset(i)))?;
        }
        paint_chip(&self.custom, vm.custom_selected, on(lay::Hit::Custom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn disabled_reset_stays_legible() {
        let (fill, glyph) = reset_look(false, true, false);
        assert_eq!(fill, label(Label::Quaternary));
        assert_eq!(glyph, label(Label::Tertiary));
        assert_eq!(reset_look(true, false, false).1, label(Label::Primary));
        assert!(reset_look(true, true, false).0 .3 > reset_look(true, false, false).0 .3, "hover lightens");
    }

    /// Normal contrast keeps the plain ramp; High Contrast moves the ring's
    /// track and the disabled reset's fill (both Quaternary) up the ramp, as
    /// macOS does (`label_white`).
    #[test]
    fn high_contrast_boosts_the_track_and_the_disabled_reset_fill() {
        assert_eq!(ring_track(false), label(Label::Quaternary));
        let hc = ring_track(true);
        assert_eq!((hc.0, hc.1, hc.2), (1.0, 1.0, 1.0));
        assert!((hc.3 - Label::Quaternary.high_contrast() as f32).abs() < 1e-5, "{hc:?}");
        let (fill, glyph) = reset_look(false, false, true);
        assert_eq!(fill, hc, "same Quaternary level as the track");
        // The glyph is text: the renderer maps its alpha, so it stays on the plain ramp here.
        assert_eq!(glyph, label(Label::Tertiary));
        assert_eq!(reset_look(false, false, false).0, ring_track(false));
    }

    #[test]
    fn high_contrast_chip_and_button_fills_only_get_stronger() {
        for hover in [false, true] {
            assert!(toggle_fill(hover, true).3 > toggle_fill(hover, false).3, "toggle hover={hover}");
            assert!(reset_look(true, hover, true).0 .3 > reset_look(true, hover, false).0 .3, "reset hover={hover}");
            for selected in [false, true] {
                let (hc, plain) = (chip_look(selected, hover, true), chip_look(selected, hover, false));
                assert!(hc.0 .3 >= plain.0 .3, "chip fill selected={selected} hover={hover}");
                assert!(hc.0 .3 <= 1.0);
                // Text is the renderer's to map: never mapped twice.
                assert_eq!(hc.1, plain.1, "chip text selected={selected} hover={hover}");
            }
        }
        // Hover still lightens, and the selected chip is still the strongest fill.
        for hc in [false, true] {
            assert!(chip_look(false, true, hc).0 .3 > chip_look(false, false, hc).0 .3);
            assert!(chip_look(true, false, hc).0 .3 > chip_look(false, true, hc).0 .3);
            // The selected chip is the timer's orange.
            assert_eq!(chip_look(true, false, hc).1, (ACCENT.0, ACCENT.1, ACCENT.2, 1.0));
            assert!(toggle_fill(true, hc).3 > toggle_fill(false, hc).3);
        }
    }

    #[test]
    fn the_ring_is_grey_at_rest_and_orange_once_a_run_started() {
        assert_eq!(ring_arc(Status::Ready(25), false), label(Label::Tertiary));
        for s in [Status::Running, Status::Paused, Status::Finished] {
            assert_eq!(ring_arc(s, false), (ACCENT.0, ACCENT.1, ACCENT.2, 1.0), "{s:?}");
        }
        // High Contrast lifts the resting grey up its ramp.
        assert!(ring_arc(Status::Ready(25), true).3 > ring_arc(Status::Ready(25), false).3);
    }

    #[test]
    fn the_countdown_is_semibold_and_tabular() {
        const { assert!(DIGITS.tabular) };
        assert_eq!(DIGITS.weight, Weight::Semibold);
    }

    #[test]
    fn status_is_a_sentence_case_caption_and_orange_when_hot() {
        const { assert!(!STATUS.caps) };
        assert_eq!(STATUS.tracking, 0.0);
        assert_eq!(status_color(true), (ACCENT.0, ACCENT.1, ACCENT.2, 1.0));
        assert_eq!(status_color(false), label(Label::Secondary));
        assert_eq!(ACCENT, (1.0, 0.624, 0.039));
    }

    fn secs_after(base: Instant, s: u64) -> Instant {
        base + Duration::from_secs(s)
    }

    fn started(minutes: u32) -> (TimerEngine, Instant) {
        let base = Instant::now();
        let mut e = TimerEngine::default();
        e.set_minutes(minutes, base);
        e.toggle(base);
        (e, base)
    }

    // ---- view model

    #[test]
    fn ready_state() {
        let now = Instant::now();
        let vm = view_model(&FocusTimer::new(25), now);
        assert_eq!(vm.status, Status::Ready(25));
        assert!(!vm.hot);
        assert_eq!(vm.digits, "25:00");
        assert_eq!(vm.toggle, ToggleGlyph::Play);
        assert!(!vm.reset_enabled);
        assert_eq!(vm.preset_selected, [false, false, true, false]);
        assert_eq!(vm.custom_title, "···");
        assert!(!vm.custom_selected);
        assert_eq!(vm.ring, Ring::Still(1.0));
    }

    #[test]
    fn custom_length_selects_the_custom_chip() {
        let vm = view_model(&FocusTimer::new(45), Instant::now());
        assert_eq!(vm.preset_selected, [false; 4]);
        assert_eq!(vm.custom_title, "45m");
        assert!(vm.custom_selected);
        assert_eq!(vm.status, Status::Ready(45));
    }

    #[test]
    fn running_state_runs_the_ring() {
        let (e, base) = started(25);
        let vm = view_model(e.timer(), secs_after(base, 60));
        assert_eq!(vm.status, Status::Running);
        assert!(vm.hot);
        assert_eq!(vm.toggle, ToggleGlyph::Pause);
        assert!(vm.reset_enabled);
        assert_eq!(vm.digits, "24:00");
        let Ring::Run { from, secs } = vm.ring else { panic!("ring should run: {:?}", vm.ring) };
        assert!((from - 24.0 / 25.0).abs() < 1e-6);
        assert_eq!(secs, 24.0 * 60.0);
    }

    #[test]
    fn paused_and_finished_rings_are_still() {
        let (mut e, base) = started(5);
        e.toggle(secs_after(base, 60)); // pause with 4 min left
        let vm = view_model(e.timer(), secs_after(base, 600));
        assert_eq!(vm.status, Status::Paused);
        assert!(!vm.hot);
        assert_eq!(vm.toggle, ToggleGlyph::Play);
        assert_eq!(vm.ring, Ring::Still(0.8));
        assert_eq!(vm.digits, "04:00");

        e.toggle(secs_after(base, 100)); // resume
        assert!(e.sync(secs_after(base, 100 + 240)));
        let vm = view_model(e.timer(), secs_after(base, 400));
        assert_eq!(vm.status, Status::Finished);
        assert!(vm.hot);
        assert_eq!(vm.toggle, ToggleGlyph::Restart);
        assert_eq!(vm.digits, "00:00");
        assert_eq!(vm.ring, Ring::Still(0.0));
    }

    // ---- engine

    #[test]
    fn finish_is_reported_once() {
        let (mut e, base) = started(1);
        assert!(!e.sync(secs_after(base, 30)));
        assert!(e.sync(secs_after(base, 60)));
        assert!(!e.sync(secs_after(base, 61)));
        assert!(!e.timer().is_running());
    }

    #[test]
    fn a_click_after_the_deadline_still_reports_the_finish_first() {
        let (mut e, base) = started(1);
        // The wake never ran (say the UI thread was stuck): the toggle click
        // reports the finish, then starts a new run.
        assert!(e.toggle(secs_after(base, 90)));
        assert!(e.timer().is_running());
        assert_eq!(e.timer().remaining(secs_after(base, 90)), Duration::from_secs(60));
    }

    #[test]
    fn compact_text_only_while_active() {
        let (mut e, base) = started(25);
        assert_eq!(e.compact_text(secs_after(base, 1)), Some("24:59".to_string()));
        e.toggle(secs_after(base, 1)); // pause
        assert_eq!(e.compact_text(secs_after(base, 50)), Some("24:59".to_string()));
        e.reset(secs_after(base, 2));
        assert_eq!(e.compact_text(secs_after(base, 50)), None);
    }

    #[test]
    fn picking_a_length_resets_a_run() {
        let (mut e, base) = started(25);
        e.set_minutes(15, secs_after(base, 10));
        assert!(!e.timer().is_active());
        assert_eq!(e.timer().minutes(), 15);
        assert_eq!(e.compact_text(secs_after(base, 11)), None);
    }

    #[test]
    fn skip_moves_a_running_countdown() {
        let (mut e, base) = started(25);
        e.skip(Duration::from_secs(7 * 60 + 23), base);
        assert_eq!(e.compact_text(base), Some("17:37".to_string()));
    }

    #[test]
    fn next_wake_is_the_next_displayed_second() {
        let (e, base) = started(25);
        // 400 ms in: the shown "25:00" (rounded up) changes at the 1 s mark.
        let ms = e.next_wake_ms(base + Duration::from_millis(400)).unwrap();
        assert!((600..=602).contains(&ms), "{ms}");
        // Not running: no wake.
        let idle = TimerEngine::default();
        assert_eq!(idle.next_wake_ms(base), None);
    }
}
