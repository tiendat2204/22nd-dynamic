//! Long titles (round 2, #4): what a text does when it is wider than its box.
//!
//! - **Fade** (compact text, lyric pill): no ellipsis; the text runs on under
//!   a `MARQUEE.fade`-wide trailing fade, only when it overflows.
//! - **Marquee** (expanded title): when it overflows, the title rests for
//!   `dwell`, scrolls left by one copy (`text + gap`) at `speed`, and repeats.
//!   The surface holds two copies `gap` apart, so the loop is seamless; one
//!   compositor keyframe animation (`Forever`, `DelayTime = dwell`) moves it.
//!   The trailing end always fades; the leading fade comes in only while
//!   the title moves (Apple Music), keyed on the same loop. Not on screen,
//!   or animation effects off: no scroll, the trailing fade stays.
//!
//! The overflow rule, the loop plan, the leading-fade keys and the mask
//! stops are `dyn_style::marquee` (one rule with macOS, tested there); this
//! adds the Windows surface limit. Pure: no Windows types.

use dyn_style::marquee::{self as shared, Order};
use dyn_style::timing::MARQUEE;

pub use dyn_style::marquee::Plan;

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

/// The text is wider than its box (`dyn_style::marquee::overflows`).
pub fn overflows(text_w: f32, box_w: f32) -> bool {
    shared::overflows(f64::from(text_w), f64::from(box_w))
}

/// The marquee for a `text_w`-wide title in a `box_w` box, or `None` when it
/// fits or the doubled surface would exceed `max_surface_w` DIPs.
pub fn plan(text_w: f32, box_w: f32, max_surface_w: f32) -> Option<Plan> {
    shared::plan(f64::from(text_w), f64::from(box_w), MARQUEE).filter(|p| p.surface_w() <= f64::from(max_surface_w))
}

/// What the text does: `scroll` = a marquee may run (on screen, animation
/// effects on); otherwise an overflowing text only fades.
pub fn look(text_w: f32, box_w: f32, scroll: bool, max_surface_w: f32) -> Look {
    if !overflows(text_w, box_w) {
        return Look::Plain;
    }
    match plan(text_w, box_w, max_surface_w).filter(|_| scroll) {
        Some(p) => Look::Scroll(p),
        None => Look::Fade,
    }
}

/// Keyframe progress where the scroll ends and the rest begins (the
/// Composition loop scrolls first, `DelayTime` gives the first rest).
pub fn scroll_end(p: &Plan) -> f32 {
    p.scroll_span(Order::ScrollFirst).1 as f32
}

/// The leading fade over one loop: (keyframe progress, share of the fade).
pub fn leading_keys(p: &Plan) -> Vec<(f32, f32)> {
    p.leading_keys(Order::ScrollFirst).into_iter().map(|(t, v)| (t as f32, v as f32)).collect()
}

/// A line of a multi-line text keeps its configured alignment when it fits;
/// an overflowing line starts at the leading edge (its tail fades).
pub fn keeps_alignment(line_w: f32, box_w: f32) -> bool {
    !overflows(line_w, box_w)
}

/// Fade mask over a `box_w` box: (offset 0..1, alpha) gradient stops;
/// `leading` fades the start too (marquee).
pub fn mask_stops(box_w: f32, leading: bool) -> [(f32, f32); 4] {
    shared::mask_stops(MARQUEE.fade, f64::from(box_w), leading).map(|(o, a)| (o as f32, a as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIG: f32 = 100_000.0;

    #[test]
    fn long_titles_fade_or_scroll() {
        assert_eq!(look(8.0, 290.0, true, BIG), Look::Plain, "1 char");
        assert_eq!(look(400.0, 290.0, false, BIG), Look::Fade, "reduce motion / hidden");
        assert!(matches!(look(400.0, 290.0, true, BIG), Look::Scroll(_)));
        // Too wide for one surface: fade instead of a broken scroll.
        assert_eq!(look(400.0, 290.0, true, 500.0), Look::Fade);
    }

    #[test]
    fn only_overflowing_lines_lose_their_alignment() {
        assert!(keeps_alignment(120.0, 200.0));
        assert!(!keeps_alignment(260.0, 200.0));
    }
}
