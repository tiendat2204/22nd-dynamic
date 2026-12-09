//! Split island geometry: the detached bubble beside the island and the
//! gooey neck joining them while they merge or split.
//!
//! Coordinates are top-left DIPs like [`crate::layout`] (panel space). The
//! bubble sits right of the island, vertically centred on it.
//!
//! - [`bubble_rect`] places the bubble along its travel, `t` = 0 docked under
//!   the island's right end (hidden) to `t` = 1 split, [`GAP`] outside.
//! - [`neck_width`] is the waist of the bridge for a separation: the full
//!   bubble diameter while they overlap or touch, thinning smoothly to 0 at
//!   [`NECK_BREAK`] (before the bubble settles, so the rest state has a clean
//!   gap) and 0 beyond.
//! - [`metaball`] is the union outline (pill + circle + bridge) as a path with
//!   a **fixed** element list ([`ELEMENTS`]), so Core Animation can spring a
//!   `CAShapeLayer.path` between any two states: same element count and types,
//!   only the points move. Every sub-path winds the same way, so a non-zero
//!   fill gives the union. **Fill only**: the sub-paths overlap, so stroking
//!   it draws the inner edges too; a high-contrast hairline must stroke
//!   separate pill and circle outlines. At zero neck the bridge collapses to a point at the
//!   bubble's centre (zero area, inside the circle) instead of disappearing.

use crate::layout::{Rect, BUBBLE};

/// Gap between the island and the split bubble (`layout::bubble_rect`'s 8).
pub const GAP: f32 = 8.0;
/// Separation at which the neck has thinned to nothing (≈ 70 % of the gap).
pub const NECK_BREAK: f32 = 6.0;
/// Circle approximation constant for one cubic per quarter arc.
const KAPPA: f32 = 0.552_284_8;

/// A point, DIPs.
pub type Pt = (f32, f32);

/// One path element (`CGPath` / D2D geometry sink vocabulary).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum El {
    Move(Pt),
    Line(Pt),
    /// Cubic Bézier: control 1, control 2, end.
    Cubic(Pt, Pt, Pt),
    Close,
}

/// Elements in a [`metaball`] path: pill 10 + circle 6 + bridge 7.
pub const ELEMENTS: usize = 23;

/// The bubble rect at travel `t` (0 docked under the island's right end,
/// 1 split; values outside 0..=1 extrapolate, so a spring may overshoot).
pub fn bubble_rect(island: Rect, t: f32) -> Rect {
    let docked = island.right() - BUBBLE;
    let out = island.right() + GAP;
    let y = island.y + (island.h - BUBBLE) / 2.0;
    Rect::new(docked + (out - docked) * t, y, BUBBLE, BUBBLE)
}

/// Horizontal distance from the island's right edge to the bubble's left edge
/// (negative while they overlap).
pub fn separation(island: Rect, bubble: Rect) -> f32 {
    bubble.x - island.right()
}

/// Bridge waist (vertical thickness) for a separation: `full` at ≤ 0, 0 at
/// ≥ [`NECK_BREAK`], a smoothstep fall in between (C¹, so the pinch has no
/// visible kink in speed).
pub fn neck_width(separation: f32, full: f32) -> f32 {
    let u = (separation / NECK_BREAK).clamp(0.0, 1.0);
    let smooth = u * u * (3.0 - 2.0 * u);
    full * (1.0 - smooth)
}

/// Corner radius limited to half the short side; never panics: negative or
/// NaN sizes and radii (spring overshoot, presentation values) give 0.
fn corner(radius: f32, r: Rect) -> f32 {
    let max = (r.w.min(r.h) / 2.0).max(0.0);
    radius.max(0.0).min(max)
}

fn rounded_rect(r: Rect, radius: f32, out: &mut Vec<El>) {
    let rad = corner(radius, r);
    let k = rad * KAPPA;
    let (l, t, rt, b) = (r.x, r.y, r.right(), r.bottom());
    // Clockwise on screen (y down): top edge left → right.
    out.push(El::Move((l + rad, t)));
    out.push(El::Line((rt - rad, t)));
    out.push(El::Cubic((rt - rad + k, t), (rt, t + rad - k), (rt, t + rad)));
    out.push(El::Line((rt, b - rad)));
    out.push(El::Cubic((rt, b - rad + k), (rt - rad + k, b), (rt - rad, b)));
    out.push(El::Line((l + rad, b)));
    out.push(El::Cubic((l + rad - k, b), (l, b - rad + k), (l, b - rad)));
    out.push(El::Line((l, t + rad)));
    out.push(El::Cubic((l, t + rad - k), (l + rad - k, t), (l + rad, t)));
    out.push(El::Close);
}

fn circle(r: Rect, out: &mut Vec<El>) {
    let (cx, cy, rad) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w.min(r.h) / 2.0);
    let k = rad * KAPPA;
    out.push(El::Move((cx, cy - rad)));
    out.push(El::Cubic((cx + k, cy - rad), (cx + rad, cy - k), (cx + rad, cy)));
    out.push(El::Cubic((cx + rad, cy + k), (cx + k, cy + rad), (cx, cy + rad)));
    out.push(El::Cubic((cx - k, cy + rad), (cx - rad, cy + k), (cx - rad, cy)));
    out.push(El::Cubic((cx - rad, cy - k), (cx - k, cy - rad), (cx, cy - rad)));
    out.push(El::Close);
}

/// Union outline of the island pill (`island`, corner `radius`), the bubble
/// circle and the bridge between them for the current separation.
pub fn metaball(island: Rect, radius: f32, bubble: Rect) -> [El; ELEMENTS] {
    let mut v = Vec::with_capacity(ELEMENTS);
    rounded_rect(island, radius, &mut v);
    circle(bubble, &mut v);

    let full = bubble.h.min(island.h);
    let neck = neck_width(separation(island, bubble), full);
    let cy = bubble.y + bubble.h / 2.0;
    let cap = corner(radius, island);
    // Ends anchored inside each body: where the pill's cap ends, and the
    // bubble's centre line. As the neck thins the island end slides over to
    // the bubble's centre, so a broken neck is a point *inside the circle*:
    // a spring interpolating towards it (Core Animation moves the points
    // linearly) retracts the thread into the bubble, and an overshoot past
    // it stays hidden in the circle instead of turning the bridge inside out
    // across the gap.
    let x1 = bubble.x + bubble.w / 2.0;
    let anchor = (island.right() - cap).min(x1);
    let f = if full > 0.0 { (neck / full).clamp(0.0, 1.0) } else { 0.0 };
    let x0 = x1 - (x1 - anchor) * f;
    let xm = ((island.right() + bubble.x) / 2.0).max(x0).min(x1);
    // Waist half and end half-heights: the ends flare to the full height as
    // the neck fills and close on the centre line with it (gooey, concave).
    let w = neck / 2.0;
    let e0 = (w + (full / 2.0 - w) * f).min(island.h / 2.0);
    let e1 = (w + (full / 2.0 - w) * f).min(bubble.h / 2.0);
    let (h0, h1) = ((xm - x0) / 2.0, (x1 - xm) / 2.0);
    // Clockwise like the bodies: top edge left → right, back along the bottom.
    v.push(El::Move((x0, cy - e0)));
    v.push(El::Cubic((x0 + h0, cy - e0), (xm - h0, cy - w), (xm, cy - w)));
    v.push(El::Cubic((xm + h1, cy - w), (x1 - h1, cy - e1), (x1, cy - e1)));
    v.push(El::Line((x1, cy + e1)));
    v.push(El::Cubic((x1 - h1, cy + e1), (xm + h1, cy + w), (xm, cy + w)));
    v.push(El::Cubic((xm - h0, cy + w), (x0 + h0, cy + e0), (x0, cy + e0)));
    v.push(El::Close);

    v.try_into().unwrap_or_else(|v: Vec<El>| panic!("metaball path has {} elements, not {ELEMENTS}", v.len()))
}

/// The points of a path, in order (for interpolation checks and tests).
pub fn points(path: &[El]) -> Vec<Pt> {
    let mut out = Vec::new();
    for e in path {
        match *e {
            El::Move(p) | El::Line(p) => out.push(p),
            El::Cubic(a, b, c) => out.extend([a, b, c]),
            El::Close => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout;

    fn island() -> Rect {
        Rect::new(175.0, 6.0, 290.0, 36.0)
    }

    fn kinds(p: &[El]) -> Vec<u8> {
        p.iter()
            .map(|e| match e {
                El::Move(_) => 0,
                El::Line(_) => 1,
                El::Cubic(..) => 2,
                El::Close => 3,
            })
            .collect()
    }

    /// Signed area of the polygon through a sub-path's on-curve points
    /// (positive = clockwise on a y-down screen).
    fn winding(path: &[El]) -> Vec<f32> {
        let mut areas = Vec::new();
        let mut pts: Vec<Pt> = Vec::new();
        for e in path {
            match *e {
                El::Move(p) => pts = vec![p],
                El::Line(p) | El::Cubic(_, _, p) => pts.push(p),
                El::Close => {
                    let n = pts.len();
                    let a: f32 = (0..n).map(|i| {
                        let (p, q) = (pts[i], pts[(i + 1) % n]);
                        p.0 * q.1 - q.0 * p.1
                    }).sum();
                    areas.push(a / 2.0);
                }
            }
        }
        areas
    }

    #[test]
    fn degenerate_sizes_never_panic() {
        let bad = [
            (Rect::new(0.0, 0.0, -10.0, -4.0), 18.0),
            (Rect::new(0.0, 0.0, f32::NAN, 36.0), 18.0),
            (Rect::new(0.0, 0.0, f32::NAN, f32::NAN), f32::NAN),
            (Rect::new(0.0, 0.0, 290.0, 36.0), -5.0),
            (Rect::new(0.0, 0.0, 290.0, 36.0), f32::NAN),
        ];
        for (isl, r) in bad {
            for b in [bubble_rect(isl, 0.5), Rect::new(f32::NAN, 0.0, -30.0, f32::NAN)] {
                assert_eq!(metaball(isl, r, b).len(), ELEMENTS);
            }
        }
        assert_eq!(corner(f32::NAN, Rect::new(0.0, 0.0, 10.0, 10.0)), 0.0);
        assert_eq!(corner(4.0, Rect::new(0.0, 0.0, -10.0, 10.0)), 0.0);
        assert_eq!(corner(4.0, Rect::new(0.0, 0.0, f32::NAN, 10.0)), 4.0);
    }

    #[test]
    fn bubble_travel_matches_the_layout_bubble() {
        let i = island();
        assert_eq!(bubble_rect(i, 1.0), layout::bubble_rect(i, true));
        assert_eq!(bubble_rect(i, 0.0), layout::bubble_rect(i, false));
        let b = bubble_rect(i, 1.0);
        assert_eq!((b.w, b.h), (BUBBLE, BUBBLE));
        assert_eq!(separation(i, b), GAP);
        // Vertically centred on the island.
        assert_eq!(b.y + b.h / 2.0, i.y + i.h / 2.0);
        // Overshoot extrapolates.
        assert!(bubble_rect(i, 1.1).x > b.x);
    }

    #[test]
    fn neck_thins_with_separation_and_breaks() {
        let full = BUBBLE;
        assert_eq!(neck_width(-20.0, full), full);
        assert_eq!(neck_width(0.0, full), full);
        assert_eq!(neck_width(NECK_BREAK, full), 0.0);
        assert_eq!(neck_width(GAP, full), 0.0, "split at rest: no neck");
        assert_eq!(neck_width(100.0, full), 0.0);
        assert!((neck_width(NECK_BREAK / 2.0, full) - full / 2.0).abs() < 1e-4);
        // Monotone and continuous (no jump bigger than the slope allows).
        let mut prev = neck_width(-5.0, full);
        let mut s = -5.0;
        while s < 12.0 {
            s += 0.01;
            let n = neck_width(s, full);
            assert!(n <= prev + 1e-6, "non-increasing at {s}");
            assert!((prev - n).abs() < 0.1, "continuous at {s}");
            prev = n;
        }
        const { assert!(NECK_BREAK < GAP) };
    }

    #[test]
    fn metaball_has_a_fixed_element_list() {
        let i = island();
        let want = kinds(&metaball(i, i.h / 2.0, bubble_rect(i, 0.0)));
        assert_eq!(want.len(), ELEMENTS);
        for t in [-0.2, 0.0, 0.3, 0.5, 0.7, 0.9, 1.0, 1.3] {
            for (isl, r) in [(i, 18.0), (Rect::new(195.0, 6.0, 250.0, 34.0), 17.0), (Rect::new(10.0, 0.0, 110.0, 30.0), 0.0)] {
                let p = metaball(isl, r, bubble_rect(isl, t));
                assert_eq!(kinds(&p), want, "t={t}");
                assert_eq!(points(&p).len(), points(&metaball(i, 18.0, bubble_rect(i, 0.0))).len());
            }
        }
        assert_eq!(want.iter().filter(|&&k| k == 0).count(), 3, "pill, circle, bridge");
    }

    #[test]
    fn metaball_points_move_continuously() {
        let i = island();
        let mut prev = points(&metaball(i, 18.0, bubble_rect(i, -0.1)));
        let mut t = -0.1;
        while t < 1.2 {
            t += 0.002;
            let now = points(&metaball(i, 18.0, bubble_rect(i, t)));
            let jump = prev.iter().zip(&now).map(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1)).fold(0.0, f32::max);
            // The bubble moves 38 × 0.002 = 0.076 per step and the neck at most
            // 1.5 × 30 / 6 × that (0.57); nothing may leap.
            assert!(jump < 1.0, "t={t} jump={jump}");
            for p in &now {
                assert!(p.0.is_finite() && p.1.is_finite());
            }
            prev = now;
        }
    }

    #[test]
    fn every_sub_path_winds_the_same_way() {
        let i = island();
        for t in [0.0, 0.5, 0.8] {
            let w = winding(&metaball(i, 18.0, bubble_rect(i, t)));
            assert_eq!(w.len(), 3);
            assert!(w[0] > 0.0 && w[1] > 0.0, "{w:?}");
            assert!(w[2] >= 0.0, "bridge {w:?}");
        }
    }

    #[test]
    fn bridge_collapses_to_zero_area_when_split() {
        let i = island();
        let p = metaball(i, 18.0, bubble_rect(i, 1.0));
        let bridge = &p[16..];
        let cy = i.y + i.h / 2.0;
        for (_, y) in points(bridge) {
            assert!((y - cy).abs() < 1e-4, "bridge point off the centre line: {y}");
        }
        assert_eq!(winding(&p)[2], 0.0);
    }

    #[test]
    fn broken_neck_is_a_point_inside_the_bubble() {
        let i = island();
        let b = bubble_rect(i, 1.0);
        let c = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        for p in points(&metaball(i, 18.0, b)[16..]) {
            assert!((p.0 - c.0).abs() < 1e-4 && (p.1 - c.1).abs() < 1e-4, "{p:?}");
        }
        // Linear interpolation from docked past split (a spring's overshoot):
        // the bridge stays inside the circle, never across the gap.
        let docked = points(&metaball(i, 18.0, bubble_rect(i, 0.0))[16..]);
        let split = points(&metaball(i, 18.0, b)[16..]);
        for p in [1.05, 1.15] {
            let over = bubble_rect(i, p);
            let oc = (over.x + over.w / 2.0, over.y + over.h / 2.0);
            for (d, s) in docked.iter().zip(&split) {
                let q = (d.0 + (s.0 - d.0) * p, d.1 + (s.1 - d.1) * p);
                assert!((q.0 - oc.0).hypot(q.1 - oc.1) < over.w / 2.0, "p={p} {q:?}");
            }
        }
    }

    #[test]
    fn merged_bridge_spans_both_bodies_at_full_height() {
        let i = island();
        let b = bubble_rect(i, 0.1);
        let p = metaball(i, 18.0, b);
        let pts = points(&p[16..]);
        let cy = i.y + i.h / 2.0;
        // Ends inside the pill (left of its cap) and at the bubble's centre.
        assert!(pts[0].0 <= i.right() - 18.0 + 1e-4);
        assert!((pts.iter().map(|p| p.0).fold(f32::MIN, f32::max) - (b.x + b.w / 2.0)).abs() < 1e-4);
        // Full waist: the top edge sits a full bubble radius above the centre.
        let top = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        assert!((cy - top - BUBBLE / 2.0).abs() < 1e-4, "top={top}");
        // Bridge points stay inside the island's height band.
        for (_, y) in &pts {
            assert!(*y >= i.y - 1e-4 && *y <= i.bottom() + 1e-4);
        }
    }

    #[test]
    fn pill_and_circle_outline_their_rects() {
        let i = island();
        let b = bubble_rect(i, 1.0);
        let p = metaball(i, 18.0, b);
        let bounds = |pts: &[Pt]| {
            pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |a, p| (a.0.min(p.0), a.1.min(p.1), a.2.max(p.0), a.3.max(p.1)))
        };
        assert_eq!(bounds(&points(&p[..10])), (i.x, i.y, i.right(), i.bottom()));
        assert_eq!(bounds(&points(&p[10..16])), (b.x, b.y, b.right(), b.bottom()));
        // A radius above half the height is a capsule, not a self-crossing shape.
        assert_eq!(metaball(i, 100.0, b), metaball(i, 18.0, b));
    }
}
