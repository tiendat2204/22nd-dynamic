//! Long titles (round 2, #4): what a text does when it is wider than its box.
//!
//! - **Fade** (compact text, lyric pill): no ellipsis; the text runs on under
//!   a `MARQUEE.fade`-wide trailing fade, only when it overflows.
//! - **Marquee** (expanded title): when it overflows, the title rests for
//!   `dwell`, scrolls left by one copy (`text + gap`) at `speed`, and repeats.
//!   The surface holds two copies `gap` apart, so the loop is seamless; one
//!   compositor keyframe animation (`Forever`, `DelayTime = dwell`) moves it.
//!   The trailing end always fades; the leading fade comes in only while
//!   the title moves (Apple Music), keyed on the same loop. Not on screen, or animation effects off: no scroll, the
//!   trailing fade stays.
//!
//! Pure: no Windows types.

use dyn_style::timing::{Marquee, MARQUEE};

/// The text is wider than its box (half a DIP of slack for rounding).
pub fn overflows(text_w: f32, box_w: f32) -> bool {
    text_w > box_w + 0.5
}

/// How a fading / scrolling text is drawn this time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// Fits: drawn as a plain label.
    Plain,
    /// Overflows: drawn into the box with a trailing fade.
    Fade,
    /// Overflows and may move: two copies, scrolling.
    Scroll(Plan),
}

/// One marquee loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Scroll distance per loop: one copy plus the gap (DIPs).
    pub distance: f32,
    /// Surface width: two copies and the gap between them (DIPs).
    pub surface_w: f32,
    /// Rest before the first scroll (`DelayTime`) and before each later one.
    pub delay: f64,
    /// Seconds of movement per loop.
    pub scroll: f64,
    /// Loop length: the scroll, then the rest at the (identical) end frame.
    pub period: f64,
}

impl Plan {
    /// Keyframe progress where the scroll ends and the rest begins.
    pub fn scroll_end(&self) -> f32 {
        (self.scroll / self.period) as f32
    }
}

/// The marquee for a `text_w`-wide title in a `box_w` box, or `None` when it
/// fits or the doubled surface would exceed `max_surface_w` DIPs.
pub fn plan(text_w: f32, box_w: f32, max_surface_w: f32, m: Marquee) -> Option<Plan> {
    if !overflows(text_w, box_w) || m.speed <= 0.0 {
        return None;
    }
    let distance = text_w + m.gap as f32;
    let surface_w = distance + text_w;
    if surface_w > max_surface_w {
        return None;
    }
    let scroll = f64::from(distance) / m.speed;
    Some(Plan { distance, surface_w, delay: m.dwell, scroll, period: scroll + m.dwell })
}

/// What the text does: `scroll` = a marquee may run (on screen, animation
/// effects on); otherwise an overflowing text only fades.
pub fn look(text_w: f32, box_w: f32, scroll: bool, max_surface_w: f32) -> Look {
    if !overflows(text_w, box_w) {
        return Look::Plain;
    }
    match plan(text_w, box_w, max_surface_w, MARQUEE).filter(|_| scroll) {
        Some(p) => Look::Scroll(p),
        None => Look::Fade,
    }
}

/// The leading fade over one marquee loop: (keyframe progress, share of the
/// fade width). None while resting, in over the time the text takes to move
/// one fade width once the scroll starts, out again by the end of the scroll
/// (a quarter of the scroll at most each way).
pub fn leading_keys(p: &Plan) -> [(f32, f32); 5] {
    let ramp = (MARQUEE.fade / MARQUEE.speed).min(p.scroll / 4.0);
    let r = (ramp / p.period) as f32;
    let end = p.scroll_end();
    [(0.0, 0.0), (r, 1.0), (end - r, 1.0), (end, 0.0), (1.0, 0.0)]
}

/// A line of a multi-line text keeps its configured alignment when it fits;
/// an overflowing line starts at the leading edge (its tail fades).
pub fn keeps_alignment(line_w: f32, box_w: f32) -> bool {
    !overflows(line_w, box_w)
}

/// Fade mask over a `box_w` box: (offset 0..1, alpha) stops of a horizontal
/// gradient. `leading` fades the start too (marquee). The fade shrinks to
/// half the box (a third with both ends) for very narrow boxes.
pub fn mask_stops(box_w: f32, leading: bool) -> [(f32, f32); 4] {
    let w = box_w.max(1.0);
    let cap = if leading { w / 3.0 } else { w / 2.0 };
    let f = (MARQUEE.fade as f32).min(cap) / w;
    let start = if leading { 0.0 } else { 1.0 };
    [(0.0, start), (if leading { f } else { 0.0 }, 1.0), (1.0 - f, 1.0), (1.0, 0.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIG: f32 = 100_000.0;

    #[test]
    fn overflow_only_past_the_box() {
        assert!(!overflows(0.0, 290.0));
        assert!(!overflows(290.0, 290.0));
        assert!(!overflows(290.4, 290.0), "rounding slack");
        assert!(overflows(291.0, 290.0));
        assert!(overflows(1600.0, 290.0), "200 chars");
    }

    #[test]
    fn short_titles_stay_plain() {
        assert_eq!(look(8.0, 290.0, true, BIG), Look::Plain, "1 char");
        assert_eq!(look(290.0, 290.0, false, BIG), Look::Plain);
    }

    #[test]
    fn long_titles_fade_or_scroll() {
        assert_eq!(look(400.0, 290.0, false, BIG), Look::Fade, "reduce motion / hidden");
        assert!(matches!(look(400.0, 290.0, true, BIG), Look::Scroll(_)));
        // Too wide for one surface: fade instead of a broken scroll.
        assert_eq!(look(400.0, 290.0, true, 500.0), Look::Fade);
    }

    #[test]
    fn marquee_distance_and_timing() {
        // 336 + 24 gap = 360 DIPs at 30 DIP/s = 12 s, plus the 1.5 s rest.
        let p = plan(336.0, 290.0, BIG, MARQUEE).unwrap();
        assert_eq!(p.distance, 360.0);
        assert_eq!(p.surface_w, 696.0);
        assert_eq!(p.delay, 1.5);
        assert!((p.scroll - 12.0).abs() < 1e-9);
        assert!((p.period - 13.5).abs() < 1e-9);
        assert!((p.scroll_end() - 12.0 / 13.5).abs() < 1e-6);
        assert_eq!(plan(200.0, 290.0, BIG, MARQUEE), None, "fits: no marquee");
        let still = Marquee { speed: 0.0, ..MARQUEE };
        assert_eq!(plan(400.0, 290.0, BIG, still), None);
    }

    #[test]
    fn leading_fade_only_while_moving() {
        let p = plan(336.0, 290.0, BIG, MARQUEE).unwrap();
        let k = leading_keys(&p);
        // Off at rest (start and the whole end rest), on mid-scroll.
        assert_eq!((k[0].1, k[3].1, k[4].1), (0.0, 0.0, 0.0));
        assert_eq!((k[1].1, k[2].1), (1.0, 1.0));
        assert_eq!(k[3].0, p.scroll_end());
        assert_eq!(k[4].0, 1.0);
        // In over 20 DIP at 30 DIP/s = 2/3 s of the 13.5 s loop.
        assert!((k[1].0 - (2.0 / 3.0 / 13.5) as f32).abs() < 1e-5);
        assert!(k.windows(2).all(|w| w[0].0 <= w[1].0), "progress ascends");
        // A barely-overflowing title: ramps never cross.
        let short = plan(291.0, 290.0, BIG, MARQUEE).unwrap();
        let k = leading_keys(&short);
        assert!(k[1].0 <= k[2].0);
    }

    #[test]
    fn only_overflowing_lines_lose_their_alignment() {
        assert!(keeps_alignment(120.0, 200.0));
        assert!(!keeps_alignment(260.0, 200.0));
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5
    }

    #[test]
    fn masks() {
        // Trailing only: opaque to w − 20, clear at the end.
        let t = mask_stops(200.0, false);
        assert!(near(t[0], (0.0, 1.0)));
        assert!(near(t[2], (0.9, 1.0)));
        assert!(near(t[3], (1.0, 0.0)));
        // Both ends for the marquee.
        let b = mask_stops(200.0, true);
        assert!(near(b[0], (0.0, 0.0)));
        assert!(near(b[1], (0.1, 1.0)));
        assert!(near(b[2], (0.9, 1.0)));
        // A narrow box never fades out entirely.
        let n = mask_stops(30.0, true);
        assert!(n[1].0 <= n[2].0);
        assert!(mask_stops(0.0, false).iter().all(|s| s.0.is_finite()));
    }
}
