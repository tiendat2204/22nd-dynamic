//! Split island on macOS: the island's continuous-corner outline (`shape`)
//! joined by `dyn_style::split`'s bubble circle and gooey bridge, as one path
//! with a fixed element list, so Core Animation can spring it between any two
//! states on the render server. It masks the body (island + bubble share the
//! glass / black / solid fill), and its host-space copy is the shadow path.
//! Pure: no AppKit, unit-tested.
//!
//! Coordinates are body-local: y up, origin at the island's bottom-left (the
//! body layer's own space). The bubble centres on the island's top `band`
//! (floating: the whole island; notch: the notch-height row the wings sit in).
//!
//! The path is **fill only** (its sub-paths overlap); a hairline around the
//! split shapes must stroke separate outlines.

use dyn_style::layout::{Mode, Rect, BUBBLE};
use dyn_style::split::{self, El as SplitEl};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};

use crate::shape::{self, Corners, El, P};

/// Room right of the island the material must cover while a bubble may be
/// out: gap + bubble + spring overshoot.
pub const REACH: f64 = (split::GAP + BUBBLE) as f64 + 14.0;

/// Elements of `dyn_style::split::metaball`'s pill (replaced by the
/// continuous-corner outline here).
const PILL_ELEMENTS: usize = 10;

/// Elements of a continuous-corner outline (`shape::outline`).
const OUTLINE_ELEMENTS: usize = 17;

/// Elements of [`outline`]: island outline + bubble circle + bridge.
pub const ELEMENTS: usize = OUTLINE_ELEMENTS + split::ELEMENTS - PILL_ELEMENTS;

/// Elements of [`rim_cut`]: two rectangles.
pub const CUT_ELEMENTS: usize = 10;

/// The island the bubble splits from (body-local sizes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Island {
    pub w: f64,
    pub h: f64,
    pub radius: f64,
    pub corners: Corners,
    /// Height of the top row the bubble centres on (clamped to `h`).
    pub band: f64,
}

impl Island {
    /// Island and band in `dyn_style` (top-left) coordinates.
    fn tl(&self) -> (Rect, Rect) {
        let (w, h) = (self.w as f32, self.h as f32);
        (Rect::new(0.0, 0.0, w, h), Rect::new(0.0, 0.0, w, (self.band as f32).min(h)))
    }

    /// Bubble rect at travel `t` (0 docked inside the island's right end,
    /// 1 split; a spring may overshoot), body-local, y up.
    pub fn bubble(&self, t: f64) -> CGRect {
        let (_, band) = self.tl();
        let b = fit(split::bubble_rect(band, t as f32), band.h);
        let (x, y, w, h) = (f64::from(b.x), f64::from(b.y), f64::from(b.w), f64::from(b.h));
        CGRect::new(CGPoint::new(x, self.h - y - h), CGSize::new(w, h))
    }

    /// Centre line of the band (y up), where the bridge runs.
    fn centre_y(&self) -> f64 {
        self.h - self.band.min(self.h) / 2.0
    }
}

/// The bubble never stands taller than the band it sits on: on a short band
/// (a notch lower than [`BUBBLE`]) it shrinks about its own centre, so the
/// docked circle stays inside the island instead of poking out above and below.
fn fit(b: Rect, band_h: f32) -> Rect {
    let d = b.h.min(band_h.max(0.0));
    if d >= b.h {
        return b;
    }
    let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    Rect::new(cx - d / 2.0, cy - d / 2.0, d, d)
}

fn flip(p: split::Pt, h: f64) -> P {
    (f64::from(p.0), h - f64::from(p.1))
}

/// Union outline of the island and the bubble at travel `t`: the island's
/// continuous-corner outline (as the body draws it, so attaching the mask
/// changes nothing on screen), then the bubble circle and the bridge.
pub fn outline(island: Island, t: f64) -> Vec<El> {
    let (isl, band) = island.tl();
    let b = fit(split::bubble_rect(band, t as f32), band.h);
    let mb = split::metaball(isl, island.radius as f32, b);
    let rect = CGRect::new(CGPoint::ZERO, CGSize::new(island.w, island.h));
    let mut out = shape::outline(rect, island.radius, island.corners);
    let h = island.h;
    out.extend(mb[PILL_ELEMENTS..].iter().map(|e| match *e {
        SplitEl::Move(p) => El::Move(flip(p, h)),
        SplitEl::Line(p) => El::Line(flip(p, h)),
        SplitEl::Cubic(a, b, c) => El::Curve(flip(a, h), flip(b, h), flip(c, h)),
        SplitEl::Close => El::Close,
    }));
    debug_assert_eq!(out.len(), ELEMENTS);
    out
}

/// Even-odd mask for the rim while the bubble travels: everything, less a
/// band across the island's right cap (`open`), where the bubble and the
/// bridge pass over the island's edge — the rim there would be a seam inside
/// the merged shape. Closed (`!open`) it is the whole plane.
pub fn rim_cut(island: Island, open: bool) -> Vec<El> {
    const OUT: f64 = 200.0;
    let cap = island.radius.min(island.h / 2.0).max(0.0);
    let cy = island.centre_y();
    // Wide enough for the bubble (and the bridge) to pass, but always leave
    // at least RIM_KEEP of the top and bottom edge lit on a short island.
    const RIM_KEEP: f64 = 1.5;
    let band = island.band.min(island.h);
    let e = if open { (f64::from(BUBBLE).min(band) / 2.0 + 1.0).min(band / 2.0 - RIM_KEEP).max(0.0) } else { 0.0 };
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        [El::Move((x0, y0)), El::Line((x1, y0)), El::Line((x1, y1)), El::Line((x0, y1)), El::Close]
    };
    let mut v = rect(-OUT, -OUT, island.w + OUT, island.h + OUT).to_vec();
    v.extend(rect(island.w - cap, cy - e, island.w + REACH, cy + e));
    debug_assert_eq!(v.len(), CUT_ELEMENTS);
    v
}

/// The bubble shows beside the island: compact or activity with a detached
/// slot; never expanded (it merges in and returns on collapse) or tucked.
pub fn bubble_out(mode: Mode, has_bubble: bool, tucked: bool) -> bool {
    has_bubble && !tucked && matches!(mode, Mode::Compact | Mode::Activity)
}

/// The body needs the split mask: a bubble is out, or one is still on its
/// way in (not docked yet), or the mask is attached and waiting for its
/// detach at rest.
pub fn needs_mask(out: bool, travel_now: f64, attached: bool) -> bool {
    out || attached || travel_now.abs() > 1e-3
}

/// The bubble moves along its travel in this change (the neck changes).
pub fn travels(travel_now: f64, travel_velocity: f64, to: f64) -> bool {
    (travel_now - to).abs() > 1e-3 || travel_velocity.abs() > 1e-3
}

/// Initial velocity of the path spring: the body's while the body moves (one
/// shared progress keeps the outline on the springing body, glass and
/// content), else the bubble's own carried travel velocity.
pub fn path_velocity(body_moves: bool, body: f64, travel: f64) -> f64 {
    if body_moves {
        body
    } else {
        travel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floating() -> Island {
        Island { w: 290.0, h: 36.0, radius: 18.0, corners: Corners::ALL, band: 36.0 }
    }

    fn notch() -> Island {
        Island { w: 280.0, h: 37.0, radius: 10.0, corners: Corners::BOTTOM, band: 37.0 }
    }

    fn kinds(p: &[El]) -> Vec<u8> {
        p.iter()
            .map(|e| match e {
                El::Move(_) => 0,
                El::Line(_) => 1,
                El::Curve(..) => 2,
                El::Close => 3,
            })
            .collect()
    }

    fn points(p: &[El]) -> Vec<P> {
        p.iter()
            .flat_map(|e| match *e {
                El::Move(a) | El::Line(a) => vec![a],
                El::Curve(a, b, c) => vec![a, b, c],
                El::Close => vec![],
            })
            .collect()
    }

    #[test]
    fn one_element_list_for_every_state() {
        let want = kinds(&outline(floating(), 0.0));
        assert_eq!(want.len(), ELEMENTS);
        for isl in [floating(), notch(), Island { w: 420.0, h: 206.0, radius: 36.0, corners: Corners::ALL, band: 206.0 }] {
            for t in [-0.2, 0.0, 0.4, 0.8, 1.0, 1.2] {
                assert_eq!(kinds(&outline(isl, t)), want, "t={t} {isl:?}");
            }
        }
        // The shadow path today is the plain outline: same leading elements.
        let plain = shape::outline(CGRect::new(CGPoint::ZERO, CGSize::new(290.0, 36.0)), 18.0, Corners::ALL);
        assert_eq!(outline(floating(), 0.0)[..OUTLINE_ELEMENTS], plain[..]);
    }

    #[test]
    fn docked_bubble_and_bridge_stay_inside_the_island() {
        // A band lower than BUBBLE (a short notch) shrinks the bubble to fit.
        for isl in [floating(), notch(), Island { w: 110.0, h: 30.0, radius: 15.0, corners: Corners::ALL, band: 30.0 }] {
            for (x, y) in points(&outline(isl, 0.0)[OUTLINE_ELEMENTS..]) {
                assert!((0.0..=isl.w + 1e-6).contains(&x) && (-1e-6..=isl.h + 1e-6).contains(&y), "{isl:?} ({x}, {y})");
            }
        }
    }

    #[test]
    fn split_bubble_sits_a_gap_right_of_the_island_on_the_band() {
        let isl = floating();
        let b = isl.bubble(1.0);
        assert_eq!(b.origin.x, isl.w + f64::from(split::GAP));
        assert_eq!((b.size.width, b.size.height), (f64::from(BUBBLE), f64::from(BUBBLE)));
        assert_eq!(b.origin.y + b.size.height / 2.0, isl.h / 2.0);
        // Notch with a lyric row: the bubble stays on the notch-height row at the top.
        let n = Island { h: 59.0, band: 37.0, ..notch() };
        let b = n.bubble(1.0);
        assert_eq!(b.origin.y + b.size.height / 2.0, n.h - 37.0 / 2.0);
        // The material reaches past the bubble with room for overshoot.
        assert!(REACH > f64::from(split::GAP + BUBBLE));
        assert!(isl.bubble(1.1).origin.x + f64::from(BUBBLE) < isl.w + REACH);
    }

    #[test]
    fn split_outline_circle_matches_the_bubble_rect() {
        let isl = notch();
        let p = outline(isl, 1.0);
        let circle = points(&p[OUTLINE_ELEMENTS..OUTLINE_ELEMENTS + 6]);
        let b = isl.bubble(1.0);
        let (minx, maxx) = circle.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
        let (miny, maxy) = circle.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        assert!((minx - b.origin.x).abs() < 1e-4 && (maxx - b.origin.x - b.size.width).abs() < 1e-4);
        assert!((miny - b.origin.y).abs() < 1e-4 && (maxy - b.origin.y - b.size.height).abs() < 1e-4);
        // Split at rest: the bridge has no area (a point at the bubble's centre).
        for (x, y) in points(&p[OUTLINE_ELEMENTS + 6..]) {
            assert!((y - (b.origin.y + b.size.height / 2.0)).abs() < 1e-4);
            assert!((x - (b.origin.x + b.size.width / 2.0)).abs() < 1e-4);
        }
    }

    #[test]
    fn rim_cut_opens_only_across_the_right_cap() {
        let isl = floating();
        let open = rim_cut(isl, true);
        let closed = rim_cut(isl, false);
        assert_eq!((open.len(), kinds(&open)), (CUT_ELEMENTS, kinds(&closed)));
        let hole = points(&open[5..]);
        let (x0, y0, y1) = (hole[0].0, hole[0].1, hole[2].1);
        assert_eq!(x0, isl.w - 18.0, "starts where the right cap begins");
        assert!(y0 > 0.0 && y1 < isl.h, "keeps the top and bottom edges lit");
        assert!(y1 - y0 >= f64::from(BUBBLE).min(isl.h) - 3.0, "wide enough for the bubble to pass");
        // Closed: a zero-height hole on the centre line.
        let hole = points(&closed[5..]);
        assert_eq!(hole[0].1, hole[2].1);
    }

    #[test]
    fn bubble_fits_a_band_lower_than_bubble() {
        let short = Island { w: 200.0, h: 30.0, radius: 15.0, corners: Corners::ALL, band: 30.0 };
        let b = short.bubble(1.0);
        assert_eq!((b.size.width, b.size.height), (30.0, 30.0));
        assert_eq!(b.origin.y + b.size.height / 2.0, 15.0, "keeps its centre on the band");
        // A tall enough band keeps the full size.
        assert_eq!(floating().bubble(1.0).size.height, f64::from(BUBBLE));
    }

    #[test]
    fn bubble_out_only_beside_a_resting_compact_or_activity_island() {
        assert!(bubble_out(Mode::Compact, true, false));
        assert!(bubble_out(Mode::Activity, true, false));
        assert!(!bubble_out(Mode::Expanded, true, false), "merges while expanded");
        assert!(!bubble_out(Mode::Idle, true, false));
        assert!(!bubble_out(Mode::Compact, true, true), "tucked with the island");
        assert!(!bubble_out(Mode::Activity, false, false));
    }

    #[test]
    fn mask_stays_until_docked_and_detached() {
        assert!(needs_mask(true, 0.0, false));
        assert!(needs_mask(false, 0.4, false), "still merging");
        assert!(needs_mask(false, 0.0, true), "attached: waits for the detach at rest");
        assert!(!needs_mask(false, 0.0, false));
    }

    #[test]
    fn travel_detects_a_moving_or_retargeted_bubble() {
        assert!(!travels(1.0, 0.0, 1.0), "split at rest");
        assert!(!travels(0.0, 0.0, 0.0), "docked at rest");
        assert!(travels(0.0, 0.0, 1.0));
        assert!(travels(1.0, 0.5, 1.0), "still springing into place");
    }

    #[test]
    fn path_follows_the_body_while_it_moves() {
        assert_eq!(path_velocity(true, 2.0, 5.0), 2.0);
        assert_eq!(path_velocity(false, 2.0, 5.0), 5.0);
    }
}
