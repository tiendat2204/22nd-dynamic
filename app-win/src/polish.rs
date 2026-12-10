//! Pure decisions of the Apple + Rex polish on Windows (no Composition
//! types, unit-tested everywhere): the per-axis shape springs ("width leads,
//! height drips"), the island's press swell, the pointer glow's centre, the
//! symbol-effect keyframes and when the extras may run. The visuals that use
//! them live in `island.rs` / `compose.rs`.

use dyn_style::layout::{Mode, Rect};
use dyn_style::status::Status;
use dyn_style::symbol::{SymbolEffect, SymbolTiming};
use dyn_style::{Spring, Springs};

// ---------------------------------------------------------------- axis stagger

/// How long the trailing axis waits (seconds): the height when the island
/// grows, the width when it shrinks.
pub const AXIS_LAG: f64 = 0.02;
/// Height changes smaller than this (DIPs) move both axes together.
pub const AXIS_MIN_DH: f32 = 4.0;
/// Pacing of the leading / trailing axis, × the mode spring's duration:
/// Natural expand 0.5 s → width 0.46, height 0.52; collapse 0.45 s →
/// height 0.42, width 0.46 (the research's G2 numbers).
const GROW_W: f64 = 0.92;
const GROW_H: f64 = 1.04;
const SHRINK_H: f64 = 0.93;
const SHRINK_W: f64 = 1.02;

/// The shape's springs per axis for one change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisPlan {
    pub w: Spring,
    pub h: Spring,
    /// Seconds each axis waits before it starts.
    pub w_delay: f64,
    pub h_delay: f64,
}

impl AxisPlan {
    /// Both axes on `s`, at once.
    pub const fn uniform(s: Spring) -> AxisPlan {
        AxisPlan { w: s, h: s, w_delay: 0.0, h_delay: 0.0 }
    }

    /// The axis that settles last (its spring), for the hit zone's settle timer.
    pub fn settle_spring(&self) -> Spring {
        let (w, h) = (self.w.duration + self.w_delay, self.h.duration + self.h_delay);
        let s = if h >= w { self.h } else { self.w };
        Spring { duration: w.max(h), ..s }
    }
}

/// Apple's "widen, then drip down": growing taller, the width leads and the
/// height follows a little later and softer; shrinking, the height retracts
/// first. Only with the elastic extras (not on the fade path, not for a
/// width-only change or garbage sizes).
pub fn axis_plan(s: Spring, from: (f32, f32), to: (f32, f32), elastic: bool) -> AxisPlan {
    let dh = to.1 - from.1;
    if !elastic || !dh.is_finite() || !(from.0 + to.0).is_finite() || dh.abs() < AXIS_MIN_DH {
        return AxisPlan::uniform(s);
    }
    let k = |f: f64| Spring { duration: s.duration * f, bounce: s.bounce };
    if dh > 0.0 {
        AxisPlan { w: k(GROW_W), h: k(GROW_H), w_delay: 0.0, h_delay: AXIS_LAG }
    } else {
        AxisPlan { w: k(SHRINK_W), h: k(SHRINK_H), w_delay: AXIS_LAG, h_delay: 0.0 }
    }
}

// ---------------------------------------------------------------- press

/// The island swells under the pointer in these modes (not the open card).
pub fn swells(mode: Mode) -> bool {
    matches!(mode, Mode::Idle | Mode::Compact | Mode::Activity)
}

/// A press held this long on a resting island opens it, when hover-to-open
/// is off (Apple's touch-and-hold); with hover-open on, hovering opens it anyway.
pub fn hold_expands(mode: Mode, hover_open: bool) -> bool {
    swells(mode) && !hover_open
}

/// The island's scale while pressed (`on`): `ISLAND_PRESS.swell` about its
/// centre, none on the fade path or in a mode that does not swell.
pub fn swell_scale(on: bool, mode: Mode, fade: bool) -> f32 {
    if on && swells(mode) && !fade {
        dyn_style::timing::ISLAND_PRESS.swell as f32
    } else {
        1.0
    }
}

/// What bends the resting island's shape right now: the press swell, the
/// two-stage hover's peek and a swipe's stretch (points, + = towards the right).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Deform {
    pub pressed: bool,
    pub peeking: bool,
    pub stretch: f32,
}

/// The island's scale for a [`Deform`]: `sx` / `sy` about its centre, then
/// moved `tx` DIPs sideways. (A fixed centre: moving the centre point while
/// scaled would make the shape jump.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub sx: f32,
    pub sy: f32,
    pub tx: f32,
}

impl Shape {
    pub const IDENTITY: Shape = Shape { sx: 1.0, sy: 1.0, tx: 0.0 };
}

/// How much thinner the island gets per unit of horizontal stretch.
const STRETCH_SQUASH: f32 = 0.25;

/// The island's shape for `d` in `mode` (`w` = its width, DIPs): the press
/// swell × the peek ([`dyn_style::gesture::HOVER_BULGE`]) about the centre on
/// a resting island, and a swipe's stretch: wider by the stretch and moved
/// half of it, so the far edge stays and the island reaches the way the
/// finger goes. Nothing on the fade path.
pub fn deform(d: Deform, mode: Mode, fade: bool, w: f32) -> Shape {
    if fade || w.is_nan() || w <= 0.0 {
        return Shape::IDENTITY;
    }
    let peek = if d.peeking && swells(mode) { dyn_style::gesture::HOVER_BULGE as f32 } else { 1.0 };
    let k = swell_scale(d.pressed, mode, false) * peek;
    let s = if d.stretch.is_finite() { d.stretch } else { 0.0 };
    let f = s.abs() / w;
    Shape { sx: k * (1.0 + f), sy: k * (1.0 - STRETCH_SQUASH * f), tx: s / 2.0 }
}

/// Where the press glow starts for a pointer at `p` over `control` (both in
/// the same coordinates): the pointer, kept on the control; its centre
/// without a pointer.
pub fn glow_center(p: Option<(f32, f32)>, control: Rect) -> (f32, f32) {
    let mid = (control.x + control.w / 2.0, control.y + control.h / 2.0);
    match p {
        Some((x, y)) if x.is_finite() && y.is_finite() => {
            (x.clamp(control.x, control.x + control.w), y.clamp(control.y, control.y + control.h))
        }
        _ => mid,
    }
}

// ---------------------------------------------------------------- symbol effects

/// Wiggle keyframes (progress 0..1, degrees): `swings` left-right pairs of
/// `angle_deg`, dying out linearly, back to 0 at the end.
pub fn wiggle_keys(t: &SymbolTiming) -> Vec<(f32, f32)> {
    let n = (t.swings * 2) as usize;
    if n == 0 || t.angle_deg == 0.0 {
        return vec![(0.0, 0.0), (1.0, 0.0)];
    }
    let mut keys = vec![(0.0, 0.0)];
    for i in 0..n {
        let p = (i + 1) as f32 / (n + 1) as f32;
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        let decay = 1.0 - i as f32 / n as f32;
        keys.push((p, sign * t.angle_deg as f32 * decay));
    }
    keys.push((1.0, 0.0));
    keys
}

/// Pulse keyframes for one period: full, the trough, full.
pub fn pulse_keys(t: &SymbolTiming) -> [(f32, f32); 3] {
    [(0.0, 1.0), (0.5, t.opacity as f32), (1.0, 1.0)]
}

// ---------------------------------------------------------------- specular

/// The pointer-following rim light runs: the setting is on, the motion
/// budget allows it (not Reduce Motion / Off / low power), not High
/// Contrast, and the rim it rides on is lit.
pub fn specular_on(setting: bool, springs: &Springs, high_contrast: bool, rim_on: bool) -> bool {
    setting && springs.specular && !high_contrast && rim_on
}

// ---------------------------------------------------------------- alert card

/// What the alert card shows (`dyn_style::alert`): the activity's glyph and
/// tint in the tile, a title and an optional subtitle, and the glyph's
/// symbol effect on arrival.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertContent {
    pub title: String,
    pub subtitle: String,
    /// The Rex status it reads as (tile tint, effect, `Working` pulses).
    pub status: Status,
    pub effect: SymbolEffect,
    /// The trailing slot (Apple's trailing presentation): a battery level,
    /// a wattage; empty: the card puts the time there for a developer or
    /// agent card ([`AlertContent::timed`]), else nothing.
    pub trailing: String,
    /// A developer / agent card: the time it came trails it.
    pub timed: bool,
}

/// A level-like value ("80%", "65 W"): it belongs in the trailing slot.
fn trailing_value(s: &str) -> bool {
    let s = s.trim();
    let num = s.strip_suffix('%').or_else(|| s.strip_suffix(" W")).or_else(|| s.strip_suffix('W'));
    num.is_some_and(|n| !n.is_empty() && n.trim().chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// The first "NN%" in `s` (the battery notice's "15% left").
fn percent_in(s: &str) -> Option<String> {
    s.split_whitespace().find(|w| trailing_value(w) && w.ends_with('%')).map(str::to_string)
}

/// The status glyphs an activity can carry (Rex vocabulary,
/// `Status::symbol`), and the alert-worthy events: focus timer done (the
/// glyph wiggles: the timer ended), a USB device in / out, a Bluetooth
/// device connecting / leaving. Indicators (volume, brightness, charging,
/// lock keys) and notification banners stay on the pill. `None`: not an alert.
/// Leads a developer card's text (invisible): [`alert_for`] splits only
/// those at " · " whatever their status glyph.
pub const DEV_MARK: char = '\u{2063}';
/// Leads an AI agent card's text (invisible): "Claude · proj · Waiting for you"
/// splits at its last " · ", the project kept in the title.
pub const AGENT_MARK: char = '\u{2064}';

pub fn alert_for(icon: &str, text: &str) -> Option<AlertContent> {
    let card = |title: &str, subtitle: &str, status: Status, effect: SymbolEffect| AlertContent {
        title: title.trim().to_string(),
        subtitle: subtitle.trim().to_string(),
        status,
        effect,
        trailing: String::new(),
        timed: false,
    };
    // A level-like subtitle moves to the trailing slot ("AirPods" … "80%").
    let leveled = |title: &str, sub: &str, status: Status, effect: SymbolEffect| {
        if trailing_value(sub) {
            AlertContent { trailing: sub.trim().to_string(), ..card(title, "", status, effect) }
        } else {
            card(title, sub, status, effect)
        }
    };
    let status = [Status::Working, Status::Blocked, Status::Done, Status::Error].into_iter().find(|s| s.symbol() == icon);
    // Developer cards (Rex status, `dev::card_activity`): marked, "title · subtitle"; the
    // terminal glyph is a finished command without an exit code; the bell
    // a terminal's own notification or bell (`dev::on_notice`), read as attention.
    if let Some(rest) = text.strip_prefix(DEV_MARK) {
        let s = status.or((icon == "terminal").then_some(Status::Done)).or((icon == "bell.badge").then_some(Status::Blocked))?;
        let (title, sub) = rest.split_once(" · ").unwrap_or((rest, ""));
        return Some(AlertContent { timed: true, ..card(title, sub, s, s.effect()) });
    }
    // Agent cards (`system::agent_activity`): marked, under a status glyph.
    if let Some(rest) = text.strip_prefix(AGENT_MARK) {
        let s = status?;
        let (title, sub) = rest.rsplit_once(" · ").unwrap_or((rest, ""));
        return Some(AlertContent { timed: true, ..card(title, sub, s, s.effect()) });
    }
    match icon {
        // The focus timer's "done" (`pages::focus_done_activity`) wiggles: the
        // timer ended; "Downloaded · report.pdf · Click to show in folder"
        // (`glance::download_done`) bounces, the name kept with the hint.
        "checkmark.circle.fill" => match text.split_once(" · ") {
            Some((title, sub)) => Some(card(title, sub, Status::Done, SymbolEffect::Bounce)),
            None => Some(card(text, "", Status::Done, SymbolEffect::Wiggle)),
        },
        // System notices (`glance::notice_activity`): "title · subtitle".
        "hifispeaker.fill" | "mic.fill" | "battery.100" | "bolt.fill" | "network" | "mic.slash.fill" | "battery.25"
        | "network.slash" => {
            let (title, sub) = text.split_once(" · ").unwrap_or((text, ""));
            let status = match icon {
                "mic.slash.fill" => Status::Blocked,
                "battery.25" | "network.slash" => Status::Error,
                _ => Status::Done,
            };
            let mut c = leveled(title, sub, status, status.effect());
            // The battery's level trails its card ("Battery low" … "15%").
            if c.trailing.is_empty() && icon.starts_with("battery") {
                c.trailing = percent_in(sub).unwrap_or_default();
            }
            Some(c)
        }
        // AI quota alerts (`dyn_style::quota::card`): "title · subtitle".
        "gauge.high" | "exclamationmark.triangle.fill" | "arrow.counterclockwise" => {
            let (title, sub) = text.split_once(" · ").unwrap_or((text, ""));
            let status = match icon {
                "gauge.high" => Status::Blocked,
                "exclamationmark.triangle.fill" => Status::Error,
                _ => Status::Done,
            };
            Some(card(title, sub, status, status.effect()))
        }
        "cable.connector" => Some(card(text, "", Status::Done, SymbolEffect::Bounce)),
        "cable.connector.slash" => Some(card(text, "", Status::Error, SymbolEffect::Wiggle)),
        "airpods" | "headphones" => {
            // "AirPods · 80%" → "AirPods" over "80%"; "AirPods ✕" left.
            let (title, sub) = text.split_once(" · ").unwrap_or((text, ""));
            match title.strip_suffix('✕') {
                Some(name) => Some(card(name, "", Status::Error, SymbolEffect::Bounce)),
                None => Some(leveled(title, sub, Status::Done, SymbolEffect::Bounce)),
            }
        }
        // Other status glyphs: one title (developer and agent cards are marked above).
        _ => status.map(|s| card(text, "", s, s.effect())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::symbol::SymbolEffect;
    use dyn_style::{springs_for, MotionStyle};

    #[test]
    fn expand_widens_then_drips_down() {
        let n = Springs::NATURAL;
        let p = axis_plan(n.expand, (250.0, 34.0), (420.0, 206.0), true);
        assert!((p.w.duration - 0.46).abs() < 1e-9 && (p.h.duration - 0.52).abs() < 1e-9, "{p:?}");
        assert_eq!((p.w.bounce, p.h.bounce), (n.expand.bounce, n.expand.bounce));
        assert_eq!((p.w_delay, p.h_delay), (0.0, AXIS_LAG));
        // The height settles last: the hit zone waits for it.
        assert_eq!(p.settle_spring().duration, p.h.duration + AXIS_LAG);
    }

    #[test]
    fn collapse_retracts_the_height_first() {
        let n = Springs::NATURAL;
        let p = axis_plan(n.collapse, (420.0, 206.0), (250.0, 34.0), true);
        assert!((p.h.duration - 0.4185).abs() < 1e-9 && (p.w.duration - 0.459).abs() < 1e-9, "{p:?}");
        assert_eq!((p.w_delay, p.h_delay), (AXIS_LAG, 0.0));
        assert!(p.h.duration < p.w.duration);
        assert_eq!(p.settle_spring().duration, p.w.duration + AXIS_LAG);
    }

    #[test]
    fn no_stagger_without_elastic_or_height_change() {
        let s = Springs::NATURAL.expand;
        assert_eq!(axis_plan(s, (250.0, 34.0), (420.0, 206.0), false), AxisPlan::uniform(s));
        assert_eq!(axis_plan(s, (250.0, 34.0), (290.0, 36.0), true), AxisPlan::uniform(s));
        assert_eq!(axis_plan(s, (f32::NAN, 34.0), (420.0, 206.0), true), AxisPlan::uniform(s));
        assert_eq!(AxisPlan::uniform(s).settle_spring(), s);
    }

    #[test]
    fn alerts_are_the_alert_worthy_events_only() {
        let done = alert_for("checkmark.circle.fill", "Focus done").unwrap();
        assert_eq!((done.title.as_str(), done.subtitle.as_str()), ("Focus done", ""));
        assert_eq!((done.status, done.effect), (Status::Done, SymbolEffect::Wiggle), "the timer ended");
        let bt = alert_for("airpods", "AirPods Pro · 80%").unwrap();
        assert_eq!((bt.title.as_str(), bt.subtitle.as_str(), bt.trailing.as_str(), bt.effect), ("AirPods Pro", "", "80%", SymbolEffect::Bounce));
        assert!(!bt.timed);
        // Levels trail the card; battery low keeps its line and trails its %.
        let low = alert_for("battery.25", "Battery low · 15% left").unwrap();
        assert_eq!((low.subtitle.as_str(), low.trailing.as_str()), ("15% left", "15%"));
        assert_eq!(alert_for("bolt.fill", "Charging · 65 W").unwrap().trailing, "65 W");
        assert_eq!(alert_for("hifispeaker.fill", "Speakers · Sound output").unwrap().trailing, "");
        // A terminal's bell / notification reads as attention, timed.
        let bell = alert_for("bell.badge", &format!("{DEV_MARK}api · Bell")).unwrap();
        assert_eq!((bell.status, bell.timed), (Status::Blocked, true));
        assert_eq!(alert_for("bell.badge", "x"), None, "unmarked: no card");
        let gone = alert_for("headphones", "WH-1000 ✕").unwrap();
        assert_eq!((gone.title.as_str(), gone.status), ("WH-1000", Status::Error));
        assert_eq!(alert_for("cable.connector.slash", "USB removed").unwrap().effect, SymbolEffect::Wiggle);
        // The Rex status glyphs read as their status.
        let working = alert_for(Status::Working.symbol(), "Building").unwrap();
        assert_eq!((working.status, working.effect), (Status::Working, SymbolEffect::Pulse));
        assert_eq!(alert_for(Status::Blocked.symbol(), "Needs input").unwrap().effect, SymbolEffect::Bounce);
        // Only developer cards split at " · " under any status glyph.
        assert_eq!(alert_for(Status::Error.symbol(), "a · b").unwrap().title, "a · b");
        let dev = alert_for(Status::Error.symbol(), &format!("{DEV_MARK}cargo test · Failed · exit 101")).unwrap();
        assert_eq!((dev.title.as_str(), dev.subtitle.as_str(), dev.status), ("cargo test", "Failed · exit 101", Status::Error));
        let rex = alert_for("terminal", &format!("{DEV_MARK}make · Finished")).unwrap();
        assert_eq!((rex.title.as_str(), rex.status), ("make", Status::Done));
        assert_eq!(alert_for("terminal", "make"), None, "unmarked terminal glyph");
        // Agent cards split at the last " · ": the project stays in the title.
        let agent = alert_for(Status::Done.symbol(), &format!("{AGENT_MARK}Claude · proj · Finished")).unwrap();
        assert_eq!((agent.title.as_str(), agent.subtitle.as_str(), agent.status), ("Claude · proj", "Finished", Status::Done));
        assert_eq!(alert_for("sparkle", &format!("{AGENT_MARK}Claude · x")), None, "a brand mark is no card");
        // Indicators and banners stay on the pill.
        for icon in ["speaker.wave.2.fill", "sun.max.fill", "battery.75.bolt", "capslock.fill", crate::banner::ICON] {
            assert_eq!(alert_for(icon, "x"), None, "{icon}");
        }
    }

    #[test]
    fn the_peek_bulges_the_resting_island_and_a_press_adds_to_it() {
        let rest = Deform::default();
        let d = |pressed, peeking, stretch, mode, fade| deform(Deform { pressed, peeking, stretch }, mode, fade, 200.0);
        assert_eq!(d(false, false, 0.0, Mode::Compact, false), Shape::IDENTITY);
        let peek = d(false, true, 0.0, Mode::Compact, false);
        let bulge = dyn_style::gesture::HOVER_BULGE as f32;
        assert!((peek.sx - bulge).abs() < 1e-6 && peek.sx == peek.sy && peek.tx == 0.0);
        let both = d(true, true, 0.0, Mode::Idle, false);
        assert!((both.sx - bulge * 1.03).abs() < 1e-5);
        assert_eq!(d(false, true, 0.0, Mode::Expanded, false), Shape::IDENTITY, "the card never peeks");
        assert_eq!(d(true, true, 30.0, Mode::Compact, true), Shape::IDENTITY, "fade path: nothing moves");
        assert_eq!(deform(rest, Mode::Compact, false, 200.0), Shape::IDENTITY);
    }

    #[test]
    fn a_swipe_stretches_the_island_from_the_far_edge() {
        let d = |stretch, mode| deform(Deform { stretch, ..Deform::default() }, mode, false, 200.0);
        let right = d(20.0, Mode::Compact);
        assert!((right.sx - 1.1).abs() < 1e-6, "{right:?}");
        assert!(right.sy < 1.0 && right.sy > 0.95, "a little thinner");
        // 20 wider and 10 to the right: the left edge stays, it reaches right.
        assert_eq!(right.tx, 10.0);
        let left = d(-20.0, Mode::Compact);
        assert_eq!((left.sx, left.sy, left.tx), (right.sx, right.sy, -10.0));
        // The open card stretches too (page swipes), without the peek.
        assert!(d(20.0, Mode::Expanded).sx > 1.0);
        // A zero-width island never divides by zero.
        assert_eq!(deform(Deform { stretch: 5.0, ..Deform::default() }, Mode::Compact, false, 0.0), Shape::IDENTITY);
    }

    #[test]
    fn swell_grows_three_percent_about_the_centre() {
        assert!((swell_scale(true, Mode::Compact, false) - 1.03).abs() < 1e-6);
        assert_eq!(swell_scale(false, Mode::Compact, false), 1.0);
        assert_eq!(swell_scale(true, Mode::Compact, true), 1.0, "fade path");
        assert_eq!(swell_scale(true, Mode::Expanded, false), 1.0, "the card never swells");
        for m in [Mode::Idle, Mode::Compact, Mode::Activity] {
            assert!(swells(m) && hold_expands(m, false) && !hold_expands(m, true));
        }
        assert!(!swells(Mode::Expanded) && !hold_expands(Mode::Expanded, false));
    }

    #[test]
    fn glow_starts_under_the_pointer_on_the_control() {
        let c = Rect::new(10.0, 20.0, 30.0, 30.0);
        assert_eq!(glow_center(Some((15.0, 25.0)), c), (15.0, 25.0));
        assert_eq!(glow_center(Some((0.0, 100.0)), c), (10.0, 50.0));
        assert_eq!(glow_center(None, c), (25.0, 35.0));
        assert_eq!(glow_center(Some((f32::NAN, 1.0)), c), (25.0, 35.0));
    }

    #[test]
    fn wiggle_swings_and_dies_out() {
        let t = SymbolEffect::Wiggle.timing();
        let k = wiggle_keys(&t);
        assert_eq!(k.len(), 2 * t.swings as usize + 2);
        assert_eq!((k[0], *k.last().unwrap()), ((0.0, 0.0), (1.0, 0.0)));
        assert_eq!(k[1].1, t.angle_deg as f32);
        // Alternating, shrinking, progress ascending.
        for w in k[1..k.len() - 1].windows(2) {
            assert!(w[0].1.signum() != w[1].1.signum() && w[0].1.abs() > w[1].1.abs() && w[0].0 < w[1].0);
        }
        assert_eq!(wiggle_keys(&SymbolEffect::Bounce.timing()), vec![(0.0, 0.0), (1.0, 0.0)]);
        assert_eq!(pulse_keys(&SymbolEffect::Pulse.timing()), [(0.0, 1.0), (0.5, 0.5), (1.0, 1.0)]);
    }

    #[test]
    fn specular_only_with_setting_budget_rim_and_no_contrast() {
        let n = springs_for(MotionStyle::Natural, false, false);
        assert!(specular_on(true, &n, false, true));
        assert!(!specular_on(false, &n, false, true));
        assert!(!specular_on(true, &n, true, true));
        assert!(!specular_on(true, &n, false, false));
        assert!(!specular_on(true, &springs_for(MotionStyle::Natural, false, true), false, true), "low power");
        assert!(!specular_on(true, &springs_for(MotionStyle::Off, false, false), false, true));
    }
}
