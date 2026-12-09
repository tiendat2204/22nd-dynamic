//! Long titles (round 2, #4): the platform-neutral decisions of the edge
//! fade and the expanded title's marquee, shared by both apps (each runs
//! them on its own compositor: Core Animation keyframes on macOS, Composition
//! keyframes on Windows).
//!
//! - **Fade** (compact text, lyric pill): no ellipsis; an overflowing text
//!   runs on under a `MARQUEE.fade`-wide trailing fade.
//! - **Marquee** (expanded title): an overflowing title rests `dwell`, then
//!   scrolls left by one copy plus the gap at `speed`, and repeats; the two
//!   copies make the loop seamless. The trailing end always fades; the
//!   leading fade comes in only while the title moves (Apple Music).
//!
//! One rule for both apps (they had drifted):
//! - the leading fade ramps in over the time the text takes to move one fade
//!   width, **at most a quarter of the scroll** each way, so on a barely
//!   overflowing title the in and out ramps never meet;
//! - each fade is at most **half the box** (trailing only) or **a third of the
//!   box** with both ends, so a narrow box never fades out entirely and the
//!   two fades never cross.

use crate::timing::Marquee;

/// Points a text may exceed its box by and still count as fitting (rounding:
/// a box sized to its text never fades).
pub const SLACK: f64 = 0.5;

/// Text `text_w` wide overflows a `box_w` box. A box that isn't laid out yet
/// (`box_w <= 0`) never overflows.
pub fn overflows(text_w: f64, box_w: f64) -> bool {
    box_w > 0.0 && text_w > box_w + SLACK
}

/// Where the rest sits in the loop. Core Animation repeats the whole loop,
/// so macOS rests first; Composition delays the first iteration
/// (`DelayTime`), so Windows scrolls first and rests at the (identical) end
/// frame. Both rest `dwell` before every scroll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    DwellFirst,
    ScrollFirst,
}

/// One marquee loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Measured width of the text.
    pub text_w: f64,
    /// Seconds of rest before each scroll.
    pub dwell: f64,
    /// Scroll distance per loop: one copy plus the gap.
    pub distance: f64,
    /// Seconds of movement per loop.
    pub scroll: f64,
    /// Seconds the leading fade takes to come in (and to go out again).
    pub ramp: f64,
}

impl Plan {
    /// Seconds per loop.
    pub fn period(&self) -> f64 {
        self.dwell + self.scroll
    }

    /// Width of a strip / surface holding both copies (`text`, gap, `text`).
    pub fn surface_w(&self) -> f64 {
        self.distance + self.text_w
    }

    /// Key times (0..1 of the loop) where the movement starts and ends.
    pub fn scroll_span(&self, order: Order) -> (f64, f64) {
        let p = self.period();
        match order {
            Order::DwellFirst => (self.dwell / p, 1.0),
            Order::ScrollFirst => (0.0, self.scroll / p),
        }
    }

    /// The leading fade over one loop as (key time, share of the fade on):
    /// off while resting, ramps in as the scroll starts and out as the
    /// repeat arrives. Ascending; equal neighbours are dropped.
    pub fn leading_keys(&self, order: Order) -> Vec<(f64, f64)> {
        let (a, b) = self.scroll_span(order);
        let r = self.ramp / self.period();
        let mut keys: Vec<(f64, f64)> = Vec::with_capacity(6);
        for k in [(0.0, 0.0), (a, 0.0), (a + r, 1.0), (b - r, 1.0), (b, 0.0), (1.0, 0.0)] {
            if keys.last() != Some(&k) {
                keys.push(k);
            }
        }
        keys
    }
}

/// The marquee for a `text_w` title in a `box_w` box, or `None` when it fits
/// (or `m` doesn't move).
pub fn plan(text_w: f64, box_w: f64, m: Marquee) -> Option<Plan> {
    if !overflows(text_w, box_w) || m.speed <= 0.0 {
        return None;
    }
    let distance = text_w + m.gap;
    let scroll = distance / m.speed;
    let ramp = (m.fade / m.speed).min(scroll / 4.0);
    Some(Plan { text_w, dwell: m.dwell, distance, scroll, ramp })
}

/// Width of one edge fade `fade` points wide, as a share of a `box_w` box:
/// at most half the box, a third when both ends fade (0 for an empty box).
pub fn fade_share(fade: f64, box_w: f64, both_ends: bool) -> f64 {
    if box_w <= 0.0 {
        return 0.0;
    }
    let cap = if both_ends { 1.0 / 3.0 } else { 0.5 };
    (fade / box_w).clamp(0.0, cap)
}

/// Mask gradient locations for a box: `[0, leading, 1 − trailing, 1]`
/// (clear → opaque → opaque → clear).
pub fn fade_locations(leading: f64, trailing: f64) -> [f64; 4] {
    [0.0, leading, 1.0 - trailing, 1.0]
}

/// Fade mask over a `box_w` box as (offset 0..1, alpha) gradient stops.
/// `leading`: the marquee's mask (both ends, the leading stop at full fade);
/// otherwise a trailing fade only.
pub fn mask_stops(fade: f64, box_w: f64, leading: bool) -> [(f64, f64); 4] {
    let f = fade_share(fade, box_w, leading);
    let l = fade_locations(if leading { f } else { 0.0 }, f);
    [(l[0], if leading { 0.0 } else { 1.0 }), (l[1], 1.0), (l[2], 1.0), (l[3], 0.0)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::MARQUEE;

    #[test]
    fn overflow_needs_more_than_half_a_point() {
        assert!(!overflows(0.0, 290.0));
        assert!(!overflows(290.0, 290.0));
        assert!(!overflows(290.4, 290.0), "rounding slack");
        assert!(overflows(291.0, 290.0));
        assert!(!overflows(5.0, 290.0), "one character");
        assert!(overflows(1600.0, 290.0), "200 characters");
        // A box that is not laid out yet never fades.
        assert!(!overflows(50.0, 0.0));
    }

    #[test]
    fn no_marquee_when_the_title_fits_or_stands_still() {
        assert_eq!(plan(200.0, 290.0, MARQUEE), None);
        assert_eq!(plan(290.0, 290.0, MARQUEE), None);
        assert_eq!(plan(400.0, 290.0, Marquee { speed: 0.0, ..MARQUEE }), None);
    }

    #[test]
    fn marquee_scrolls_title_plus_gap_at_speed_after_the_dwell() {
        // 336 pt title: 336 + 24 = 360 pt at 30 pt/s = 12 s, after 1.5 s.
        let p = plan(336.0, 290.0, MARQUEE).unwrap();
        assert_eq!(p.distance, 360.0);
        assert_eq!(p.surface_w(), 696.0);
        assert_eq!(p.scroll, 12.0);
        assert_eq!(p.dwell, 1.5);
        assert_eq!(p.period(), 13.5);
        // The leading fade ramps over the time 20 pt take to pass.
        assert!((p.ramp - 20.0 / 30.0).abs() < 1e-9);
        assert_eq!(p.scroll_span(Order::DwellFirst), (1.5 / 13.5, 1.0));
        assert_eq!(p.scroll_span(Order::ScrollFirst), (0.0, 12.0 / 13.5));
    }

    #[test]
    fn leading_fade_only_while_moving() {
        let p = plan(336.0, 290.0, MARQUEE).unwrap();
        let r = p.ramp / p.period();
        // macOS: rest, then ramp in, scroll, ramp out at the loop's end.
        let k = p.leading_keys(Order::DwellFirst);
        let d = 1.5 / 13.5;
        assert_eq!(k.len(), 5, "{k:?}");
        assert_eq!(k[0], (0.0, 0.0));
        assert_eq!(k[1], (d, 0.0));
        assert!((k[2].0 - (d + r)).abs() < 1e-12 && k[2].1 == 1.0);
        assert!((k[3].0 - (1.0 - r)).abs() < 1e-12 && k[3].1 == 1.0);
        assert_eq!(k[4], (1.0, 0.0));
        // Windows: scroll first, then rest at the end frame.
        let k = p.leading_keys(Order::ScrollFirst);
        let end = 12.0 / 13.5;
        assert_eq!(k.len(), 5, "{k:?}");
        assert_eq!(k[0], (0.0, 0.0));
        assert!((k[1].0 - r).abs() < 1e-12 && k[1].1 == 1.0);
        assert!((k[2].0 - (end - r)).abs() < 1e-12 && k[2].1 == 1.0);
        assert_eq!(k[3], (end, 0.0));
        assert_eq!(k[4], (1.0, 0.0));
        // In over 20 pt at 30 pt/s = 2/3 s of the 13.5 s loop.
        assert!((r - 2.0 / 3.0 / 13.5).abs() < 1e-12);
    }

    #[test]
    fn ramps_never_meet_on_a_barely_overflowing_title() {
        let short = Marquee { gap: 0.0, ..MARQUEE };
        for p in [plan(10.0, 9.0, short).unwrap(), plan(291.0, 290.0, MARQUEE).unwrap()] {
            assert!(p.ramp <= p.scroll / 4.0, "{p:?}");
            for order in [Order::DwellFirst, Order::ScrollFirst] {
                let k = p.leading_keys(order);
                assert!(k.windows(2).all(|w| w[0].0 <= w[1].0), "{k:?}");
                assert!(k.iter().any(|&(_, v)| v == 1.0));
            }
        }
    }

    #[test]
    fn fade_shares() {
        assert_eq!(fade_share(MARQUEE.fade, 200.0, false), 0.1);
        assert_eq!(fade_share(MARQUEE.fade, 200.0, true), 0.1);
        // A tiny box: half of it trailing only, a third with both ends.
        assert_eq!(fade_share(20.0, 10.0, false), 0.5);
        assert_eq!(fade_share(20.0, 30.0, true), 1.0 / 3.0);
        assert_eq!(fade_share(20.0, 0.0, false), 0.0);
        assert_eq!(fade_locations(0.0, 0.1), [0.0, 0.0, 0.9, 1.0]);
        assert_eq!(fade_locations(0.1, 0.1), [0.0, 0.1, 0.9, 1.0]);
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn masks() {
        // Trailing only: opaque to w − 20, clear at the end.
        let t = mask_stops(MARQUEE.fade, 200.0, false);
        assert!(near(t[0], (0.0, 1.0)));
        assert!(near(t[2], (0.9, 1.0)));
        assert!(near(t[3], (1.0, 0.0)));
        // Both ends for the marquee.
        let b = mask_stops(MARQUEE.fade, 200.0, true);
        assert!(near(b[0], (0.0, 0.0)));
        assert!(near(b[1], (0.1, 1.0)));
        assert!(near(b[2], (0.9, 1.0)));
        // A narrow box never fades out entirely.
        let n = mask_stops(MARQUEE.fade, 30.0, true);
        assert!(n[1].0 < n[2].0);
        assert!(mask_stops(MARQUEE.fade, 0.0, false).iter().all(|s| s.0.is_finite() && s.1.is_finite()));
    }
}
