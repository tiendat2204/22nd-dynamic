//! Animation timings (seconds), shared by both apps.

/// Mode-content transition: old content scales/fades out, new content in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentTransition {
    pub out_duration: f64,
    pub in_duration: f64,
    pub in_delay: f64,
    /// Scale of content at the faded end.
    pub scale: f64,
    /// Blur radius at the faded end (applied on macOS only).
    pub blur: f64,
}

pub const CONTENT: ContentTransition = ContentTransition {
    out_duration: 0.12,
    in_duration: 0.30,
    in_delay: 0.08,
    scale: 0.96,
    blur: 6.0,
};

/// Press feedback on buttons; release springs back with `Spring::SNAPPY`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub scale: f64,
    pub opacity: f64,
    /// Seconds to press down.
    pub down: f64,
}

pub const PRESS: Press = Press { scale: 0.92, opacity: 0.7, down: 0.08 };

/// Apple / Liquid Glass press on a glyph button (transport, tabs, gear): the
/// glyph shrinks (no dim), a white round platter grows in behind it, and a
/// radial glow spreads from the pointer. Down: `down` s; release:
/// `Springs::expand`. Increase Contrast: platter only, no glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphPress {
    pub scale: f64,
    /// Seconds to press down (platter in, glyph shrink).
    pub down: f64,
    /// Platter diameter = this × the glyph's point size.
    pub platter_ratio: f64,
    /// Platter white alpha at full press.
    pub platter_alpha: f64,
    /// The platter grows from this scale on press.
    pub platter_scale_from: f64,
    /// Peak white alpha of the pointer glow.
    pub glow_alpha: f64,
    /// Glow radius = this × the control's larger side.
    pub glow_ratio: f64,
    /// Seconds for the glow to spread, then to fade out.
    pub glow_grow: f64,
    pub glow_fade: f64,
}

pub const GLYPH_PRESS: GlyphPress = GlyphPress {
    scale: 0.90,
    down: 0.08,
    platter_ratio: 1.6,
    platter_alpha: 0.14,
    platter_scale_from: 0.8,
    glow_alpha: 0.18,
    glow_ratio: 1.5,
    glow_grow: 0.25,
    glow_fade: 0.3,
};

/// The press platter of a `control` whose glyph is `glyph_pt` points: a
/// circle [`GlyphPress::platter_ratio`] × the glyph, centred, no larger
/// than the control's smaller side (0 for a non-finite size).
pub fn press_platter(control: crate::layout::Rect, glyph_pt: f32) -> crate::layout::Rect {
    let d = glyph_pt * GLYPH_PRESS.platter_ratio as f32;
    let d = if d.is_finite() { d.clamp(0.0, control.w.min(control.h)) } else { 0.0 };
    crate::layout::Rect::new(control.x + (control.w - d) / 2.0, control.y + (control.h - d) / 2.0, d, d)
}

/// Radius the pointer glow spreads to for `control`.
pub fn press_glow_radius(control: crate::layout::Rect) -> f32 {
    control.w.max(control.h) * GLYPH_PRESS.glow_ratio as f32
}

/// Pressing the island itself (idle / compact / activity): it swells by
/// growing its bounds (not a transform, so the rim stays crisp) on
/// `Springs::interactive`, and springs back on `Springs::pop`. Held for
/// `hold` seconds with hover-to-open off, it expands (Apple's long-press).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandPress {
    pub swell: f64,
    pub hold: f64,
}

pub const ISLAND_PRESS: IslandPress = IslandPress { swell: 1.03, hold: 0.35 };

impl IslandPress {
    /// The pressed size of an island of `size`.
    pub fn swell_size(&self, size: (f32, f32)) -> (f32, f32) {
        let k = self.swell as f32;
        (size.0 * k, size.1 * k)
    }
}

/// Cross-fade length used instead of a spring under Reduce Motion.
pub const REDUCED_FADE: f64 = 0.2;

/// Black (notch merge) / glass dim cross-fade.
pub const BLACK_FADE: f64 = 0.22;
pub const BLACK_FADE_DELAY: f64 = 0.12;
/// Rim visibility fade.
pub const RIM_FADE: f64 = 0.25;
/// Rim fade-in delay when switching on.
pub const RIM_FADE_DELAY: f64 = 0.05;
/// Expanded page cross-fade.
pub const PAGE_IN: f64 = 0.22;
pub const PAGE_OUT: f64 = 0.08;
/// Delay before the page that was left is hidden.
pub const PAGE_HIDE_DELAY: f64 = 0.12;
/// Delay before a page fades in after a tab switch.
pub const PAGE_IN_DELAY: f64 = 0.06;
/// Minimal bubble fade.
pub const BUBBLE_IN: f64 = 0.25;
pub const BUBBLE_OUT: f64 = 0.18;
pub const BUBBLE_IN_DELAY: f64 = 0.06;
/// Camera / microphone dots fade.
pub const DOTS: f64 = 0.2;
/// Fade used when the island is suspended / resumed.
pub const SUSPEND: f64 = 0.2;
/// Delay before the suspended island is taken off screen (after the fade).
pub const SUSPEND_HIDE_DELAY: f64 = 0.22;
/// Lyric / title text transition at speed 1.
pub const TEXT_TRANSITION: f64 = 0.32;
/// Loop period of each equalizer bar.
pub const EQ_PERIODS: [f64; 4] = [0.42, 0.55, 0.37, 0.61];

/// Expanded-title marquee (Apple Music style), only while the title overflows
/// and never under Reduce Motion (the fade mask stays).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marquee {
    /// Seconds the title rests before (each) scroll.
    pub dwell: f64,
    /// Scroll speed, points per second.
    pub speed: f64,
    /// Gap between the end of the title and its repeat, points.
    pub gap: f64,
    /// Width of the edge fade mask, points (also the compact / lyric pill's
    /// trailing fade).
    pub fade: f64,
}

pub const MARQUEE: Marquee = Marquee { dwell: 1.5, speed: 30.0, gap: 24.0, fade: 20.0 };

/// Shared-element morph: content (art, title) follows the container this
/// long after it starts moving — 1.5 frames at 60 Hz.
pub const MORPH_CONTENT_LAG: f64 = 1.0 / 60.0 * 1.5;

/// Secondary controls (gear, unselected tabs, shelf header pills) rest dim
/// and fade up while the pointer is in their band (Rex hover-reveal). Off
/// under Increase Contrast (they stay at `shown`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub idle: crate::look::Label,
    pub shown: crate::look::Label,
    /// Fade either way, seconds.
    pub fade: f64,
    /// How far beyond a band the pointer still reveals it, points.
    pub slack: f64,
}

pub const REVEAL: Reveal = Reveal { idle: crate::look::Label::Tertiary, shown: crate::look::Label::Primary, fade: 0.15, slack: 8.0 };

/// Activity icon attention bounce: on arrival or a kind change (not on level
/// ticks) the icon jumps to `scale` and springs back to 1. None under Reduce
/// Motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attention {
    pub scale: f64,
    pub spring: crate::Spring,
}

pub const ATTENTION: Attention = Attention { scale: 1.12, spring: crate::Spring::BOUNCY };

/// Rolling level number: the old value pushes out up (rising) or down
/// (falling) as the new one pushes in; at most one roll per `coalesce`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub duration: f64,
    pub coalesce: f64,
}

pub const ROLL: Roll = Roll { duration: 0.18, coalesce: 0.05 };

/// Glass "materialize": a new surface (bubble, HUD, alert card) emerges from
/// the island — scale from `scale_from` about the edge facing the island,
/// blur from `blur_from` (macOS only), opacity over the first
/// `opacity_portion` of its spring — never a free-standing fade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Materialize {
    pub scale_from: f64,
    pub blur_from: f64,
    pub opacity_portion: f64,
}

pub const MATERIALIZE: Materialize = Materialize { scale_from: 0.6, blur_from: 8.0, opacity_portion: 0.4 };

impl Materialize {
    /// What runs under `springs`: the full effect, or (fade path) a plain
    /// opacity fade with no scale or blur.
    pub fn under(springs: &crate::Springs) -> Materialize {
        if springs.elastic {
            MATERIALIZE
        } else {
            Materialize { scale_from: 1.0, blur_from: 0.0, opacity_portion: 1.0 }
        }
    }

    /// Seconds the opacity takes on `spring`.
    pub fn opacity_duration(&self, spring: crate::Spring) -> f64 {
        spring.duration * self.opacity_portion
    }

    /// The scale step of a surface that is now shown (`show`) and was shown
    /// before (`was`): it grows from `scale_from` to 1 when it comes, shrinks
    /// back to `scale_from` when it goes (fading meanwhile), keeps whatever
    /// runs when nothing changed, and rests at 1 when the change doesn't
    /// animate (`animate` false) or the motion budget has no scale.
    /// `running`: the scale a grow / shrink still in flight is at (held at
    /// its start during its delay); a reversal grows on from there instead
    /// of jumping back to `scale_from`.
    pub fn step(&self, show: bool, was: bool, animate: bool, running: Option<f64>) -> MaterializeStep {
        if !animate || self.scale_from >= 1.0 || !self.scale_from.is_finite() {
            MaterializeStep::Rest
        } else if show == was {
            MaterializeStep::Keep
        } else if show {
            match running.filter(|s| s.is_finite()) {
                Some(s) => MaterializeStep::Grow { from: s.clamp(self.scale_from, 1.0), carry: true },
                None => MaterializeStep::Grow { from: self.scale_from, carry: false },
            }
        } else {
            MaterializeStep::Shrink { to: self.scale_from }
        }
    }

    /// Unit anchor point (0..1, top-left origin) of a surface `child` growing
    /// out of `island`: the point of `child` nearest the island's centre, so
    /// a bubble right of the island grows from its left edge and a card
    /// under it from its top.
    pub fn anchor(child: crate::layout::Rect, island: crate::layout::Rect) -> (f32, f32) {
        let unit = |c: f32, o: f32, len: f32| {
            let u = (c - o) / len;
            if u.is_finite() { u.clamp(0.0, 1.0) } else { 0.5 }
        };
        let (cx, cy) = (island.x + island.w / 2.0, island.y + island.h / 2.0);
        (unit(cx, child.x, child.w), unit(cy, child.y, child.h))
    }
}

/// What [`Materialize::step`] does with a surface's scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaterializeStep {
    /// Stop and sit at 1.
    Rest,
    /// Leave a running grow / shrink alone.
    Keep,
    /// Spring from `from` to 1 (`carry`: keeping the running velocity).
    Grow { from: f64, carry: bool },
    /// Spring from where it is to `to`.
    Shrink { to: f64 },
}

/// Text transition length for a speed multiplier (1 = normal, higher = faster).
/// Speed is floored at 0.1; a non-finite speed counts as 1.
pub fn text_transition(speed: f64) -> f64 {
    let speed = if speed.is_finite() { speed } else { 1.0 };
    TEXT_TRANSITION / speed.max(0.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Spring;

    #[test]
    fn duration_follows_speed() {
        assert_eq!(text_transition(1.0), 0.32);
        assert_eq!(text_transition(2.0), 0.16);
        assert!((text_transition(0.5) - 0.64).abs() < 1e-12);
        // Floored like macOS (0.32 / max(speed, 0.1)).
        assert!((text_transition(0.0) - 3.2).abs() < 1e-12);
        assert!((text_transition(-4.0) - 3.2).abs() < 1e-12);
        assert_eq!(text_transition(f64::NAN), 0.32);
    }

    #[test]
    fn content_in_ends_before_spring_settles() {
        let end = CONTENT.in_delay + CONTENT.in_duration;
        assert!(end <= Spring::SNAPPY.duration + 0.05);
        assert!(end <= crate::Springs::NATURAL.expand.duration + 0.05);
    }

    #[test]
    fn marquee_tokens() {
        assert_eq!(MARQUEE, Marquee { dwell: 1.5, speed: 30.0, gap: 24.0, fade: 20.0 });
    }

    #[test]
    fn morph_content_lags_one_and_a_half_frames() {
        assert!((MORPH_CONTENT_LAG - 0.025).abs() < 1e-12);
        // Within Rex's "1–2 frames later" at 60 Hz.
        assert!((1.0 / 60.0..=2.0 / 60.0).contains(&MORPH_CONTENT_LAG));
    }

    #[test]
    fn liveliness_tokens() {
        use crate::look::Label;
        assert_eq!(REVEAL.idle, Label::Tertiary);
        assert_eq!(REVEAL.shown, Label::Primary);
        // Research: 120–180 ms.
        assert!((0.12..=0.18).contains(&REVEAL.fade));
        assert_eq!(REVEAL.fade, 0.15);
        assert_eq!(REVEAL.slack, 8.0);
        assert_eq!(ATTENTION, Attention { scale: 1.12, spring: Spring::BOUNCY });
        // Spec: amplitude ≤ 1.15, done well inside Apple's 2 s.
        const { assert!(ATTENTION.scale > 1.0 && ATTENTION.scale <= 1.15) };
        const { assert!(ATTENTION.spring.duration < 2.0) };
        assert_eq!(ROLL, Roll { duration: 0.18, coalesce: 0.05 });
        const { assert!(ROLL.coalesce < ROLL.duration) };
    }

    #[test]
    fn glyph_press_is_apple_platter_and_glow() {
        let p = GLYPH_PRESS;
        assert_eq!((p.scale, p.down), (0.90, 0.08));
        assert_eq!((p.platter_ratio, p.platter_alpha, p.platter_scale_from), (1.6, 0.14, 0.8));
        assert_eq!((p.glow_alpha, p.glow_ratio, p.glow_grow, p.glow_fade), (0.18, 1.5, 0.25, 0.3));
        // Shrinks less than the old dim-and-shrink, and no dim.
        const { assert!(GLYPH_PRESS.scale < 1.0 && GLYPH_PRESS.scale < PRESS.scale) };
        // Platter: 1.6 × the glyph, centred, kept inside the control.
        use crate::layout::{media, Rect};
        let c = media::PREV;
        let d = press_platter(c, 16.0);
        assert!((d.w - 25.6).abs() < 1e-4 && d.w == d.h);
        assert_eq!((d.x + d.w / 2.0, d.y + d.h / 2.0), (c.x + c.w / 2.0, c.y + c.h / 2.0));
        let big = press_platter(c, 40.0);
        assert_eq!(big.w, c.w.min(c.h));
        assert_eq!(press_platter(Rect::new(0.0, 0.0, 28.0, 28.0), f32::NAN).w, 0.0);
        // Glow radius from the control's larger side.
        assert_eq!(press_glow_radius(media::TOGGLE), 60.0);
    }

    #[test]
    fn island_press_swells_three_percent_and_holds_to_expand() {
        assert_eq!(ISLAND_PRESS, IslandPress { swell: 1.03, hold: 0.35 });
        let (w, h) = ISLAND_PRESS.swell_size((250.0, 34.0));
        assert!((w - 257.5).abs() < 1e-3 && (h - 35.02).abs() < 1e-3, "{w} {h}");
        // Hold is a deliberate press, well past a click.
        const { assert!(ISLAND_PRESS.hold >= 0.3 && ISLAND_PRESS.hold < 0.5) };
    }

    #[test]
    fn materialize_grows_out_of_the_island() {
        use crate::layout::Rect;
        use crate::{springs_for, MotionStyle};
        assert_eq!(MATERIALIZE, Materialize { scale_from: 0.6, blur_from: 8.0, opacity_portion: 0.4 });
        let n = springs_for(MotionStyle::Natural, false, false);
        assert_eq!(Materialize::under(&n), MATERIALIZE);
        assert!((MATERIALIZE.opacity_duration(n.pop) - 0.2).abs() < 1e-12);
        let faded = Materialize::under(&springs_for(MotionStyle::Off, false, false));
        assert_eq!((faded.scale_from, faded.blur_from, faded.opacity_portion), (1.0, 0.0, 1.0));
        let island = Rect::new(100.0, 6.0, 290.0, 36.0);
        // Bubble right of the island: from its left edge, vertical middle.
        assert_eq!(Materialize::anchor(Rect::new(398.0, 7.0, 34.0, 34.0), island), (0.0, 0.5));
        // A card hanging under the island: from its top centre.
        assert_eq!(Materialize::anchor(Rect::new(55.0, 48.0, 380.0, 84.0), island), (0.5, 0.0));
        assert_eq!(Materialize::anchor(Rect::new(0.0, 0.0, 0.0, 0.0), island), (0.5, 0.5));
        // Both ways: grows in, shrinks back out, nothing while it stays.
        assert_eq!(MATERIALIZE.step(true, false, true, None), MaterializeStep::Grow { from: 0.6, carry: false });
        assert_eq!(MATERIALIZE.step(false, true, true, None), MaterializeStep::Shrink { to: 0.6 });
        for was in [false, true] {
            assert_eq!(MATERIALIZE.step(was, was, true, None), MaterializeStep::Keep);
        }
        // Re-split during a merge: grows on from where the shrink is (still
        // 1 during its delay), never snapping an opaque bubble to 0.6.
        assert_eq!(MATERIALIZE.step(true, false, true, Some(1.0)), MaterializeStep::Grow { from: 1.0, carry: true });
        assert_eq!(MATERIALIZE.step(true, false, true, Some(0.8)), MaterializeStep::Grow { from: 0.8, carry: true });
        // An overshoot below the token or a bad value stays in range.
        assert_eq!(MATERIALIZE.step(true, false, true, Some(0.5)), MaterializeStep::Grow { from: 0.6, carry: true });
        assert_eq!(MATERIALIZE.step(true, false, true, Some(f64::NAN)), MaterializeStep::Grow { from: 0.6, carry: false });
        // Not animated, or the fade path (reduce motion): round at rest.
        assert_eq!(MATERIALIZE.step(true, false, false, None), MaterializeStep::Rest);
        assert_eq!(faded.step(true, false, true, Some(0.8)), MaterializeStep::Rest);
        assert_eq!(faded.step(false, true, true, None), MaterializeStep::Rest);
    }

    #[test]
    fn press_and_fade_tokens() {
        assert_eq!(PRESS, Press { scale: 0.92, opacity: 0.7, down: 0.08 });
        assert_eq!(REDUCED_FADE, 0.2);
    }
}
