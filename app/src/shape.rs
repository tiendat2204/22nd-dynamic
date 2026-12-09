//! Continuous-corner ("squircle") outline of the island, as a `CGPath`.
//!
//! Core Animation draws the body with `kCACornerCurveContinuous`, but a
//! `shadowPath` must be built by hand. The corner follows Figma's corner
//! smoothing (≈ iOS continuous corners at 60 %): a short Bézier lead-in, a
//! circular arc, a Bézier lead-out. When the side is too short for the full
//! lead-in the smoothing is reduced, down to a plain circular arc — so a
//! capsule stays a capsule, as with Core Animation.
//!
//! Every outline has the same element list (move, then per corner one line and
//! three curves, then close) whatever the size, radius or corner mask, so Core
//! Animation can interpolate between any two of them.

use objc2_core_foundation::{CFRetained, CGRect};
use objc2_core_graphics::{CGMutablePath, CGPath};

/// Corner smoothing of continuous corners (0 = circular arc, 1 = maximal).
const SMOOTHING: f64 = 0.6;

/// Which corners are rounded, in y-up layer coordinates (as `CACornerMask`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corners {
    pub min_x_min_y: bool,
    pub max_x_min_y: bool,
    pub min_x_max_y: bool,
    pub max_x_max_y: bool,
}

impl Corners {
    pub const ALL: Corners = Corners { min_x_min_y: true, max_x_min_y: true, min_x_max_y: true, max_x_max_y: true };
    /// Notch mode: attached to the screen top, only the bottom (min-y) corners round.
    pub const BOTTOM: Corners = Corners { min_x_min_y: true, max_x_min_y: true, min_x_max_y: false, max_x_max_y: false };
}

pub type P = (f64, f64);

/// One path element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum El {
    Move(P),
    Line(P),
    Curve(P, P, P),
    Close,
}

/// One corner in its own frame: starts on the incoming edge `p` before the
/// corner and ends on the outgoing edge `p` after it. Points are `(along the
/// incoming edge, along the outgoing edge)` measured from the start point.
fn corner(radius: f64, budget: f64) -> [P; 9] {
    let r = radius.clamp(0.0, budget.max(0.0));
    if r <= 0.0 {
        return [(0.0, 0.0); 9];
    }
    // Less smoothing when the side can't fit the lead-in (capsules → circular).
    let s = SMOOTHING.min(budget / r - 1.0).max(0.0);
    let p = (1.0 + s) * r;
    let arc = 90.0 * (1.0 - s);
    let arc_len = (arc / 2.0).to_radians().sin() * r * std::f64::consts::SQRT_2;
    let alpha = (90.0 - arc) / 2.0;
    let p3_p4 = r * (alpha / 2.0).to_radians().tan();
    let beta = (45.0 * s).to_radians();
    let c = p3_p4 * beta.cos();
    let d = c * beta.tan();
    let b = (p - arc_len - c - d) / 3.0;
    let a = 2.0 * b;

    // Lead-in.
    let p1 = (a + b + c, d);
    // Circular arc as one cubic (handle 4/3·tan(θ/4)·r), tangents at the ends
    // continue the lead-in / lead-out directions.
    let p2 = (p1.0 + arc_len, p1.1 + arc_len);
    let k = 4.0 / 3.0 * (arc.to_radians() / 4.0).tan() * r;
    let (sb, cb) = beta.sin_cos();
    [
        (a, 0.0),
        (a + b, 0.0),
        p1,
        (p1.0 + k * cb, p1.1 + k * sb),
        (p2.0 - k * sb, p2.1 - k * cb),
        p2,
        // Lead-out (mirror of the lead-in).
        (p2.0 + d, p2.1 + c),
        (p2.0 + d, p2.1 + b + c),
        (p, p),
    ]
}

/// Outline of `rect` (y-up) with continuous corners of `radius` on `corners`.
pub fn outline(rect: CGRect, radius: f64, corners: Corners) -> Vec<El> {
    let (x0, y0) = (rect.origin.x, rect.origin.y);
    let (x1, y1) = (x0 + rect.size.width, y0 + rect.size.height);
    let budget = rect.size.width.min(rect.size.height) / 2.0;
    // Clockwise (y up) from the top edge: corner point, incoming edge, outgoing edge.
    let order: [(P, P, P, bool); 4] = [
        ((x1, y1), (1.0, 0.0), (0.0, -1.0), corners.max_x_max_y),
        ((x1, y0), (0.0, -1.0), (-1.0, 0.0), corners.max_x_min_y),
        ((x0, y0), (-1.0, 0.0), (0.0, 1.0), corners.min_x_min_y),
        ((x0, y1), (0.0, 1.0), (1.0, 0.0), corners.min_x_max_y),
    ];
    let mut out = Vec::with_capacity(17);
    for (n, &(c, e1, e2, on)) in order.iter().enumerate() {
        let pts = corner(if on { radius } else { 0.0 }, budget);
        let p = pts[8].0;
        let start = (c.0 - p * e1.0, c.1 - p * e1.1);
        let at = |q: P| (start.0 + q.0 * e1.0 + q.1 * e2.0, start.1 + q.0 * e1.1 + q.1 * e2.1);
        out.push(if n == 0 { El::Move(start) } else { El::Line(start) });
        for seg in pts.chunks(3) {
            out.push(El::Curve(at(seg[0]), at(seg[1]), at(seg[2])));
        }
    }
    out.push(El::Close);
    out
}

/// A `CGPath` from elements, moved by `offset`.
pub fn build(els: &[El], offset: P) -> CFRetained<CGPath> {
    let path = CGMutablePath::new();
    let m = Some(&*path);
    let at = |(x, y): P| (x + offset.0, y + offset.1);
    for &el in els {
        // SAFETY: a null transform is allowed.
        unsafe {
            match el {
                El::Move(p) => {
                    let (x, y) = at(p);
                    CGMutablePath::move_to_point(m, std::ptr::null(), x, y)
                }
                El::Line(p) => {
                    let (x, y) = at(p);
                    CGMutablePath::add_line_to_point(m, std::ptr::null(), x, y)
                }
                El::Curve(a, b, c) => {
                    let (a, b, c) = (at(a), at(b), at(c));
                    CGMutablePath::add_curve_to_point(m, std::ptr::null(), a.0, a.1, b.0, b.1, c.0, c.1)
                }
                El::Close => CGMutablePath::close_subpath(m),
            }
        }
    }
    // An immutable copy: what `shadowPath` / `CAShapeLayer.path` keep anyway.
    CGPath::new_copy(Some(&path)).expect("copy of a valid path")
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::{CGPoint, CGSize};

    fn rect(w: f64, h: f64) -> CGRect {
        CGRect::new(CGPoint::new(10.0, 20.0), CGSize::new(w, h))
    }

    fn kinds(els: &[El]) -> Vec<u8> {
        els.iter()
            .map(|e| match e {
                El::Move(_) => 0,
                El::Line(_) => 1,
                El::Curve(..) => 2,
                El::Close => 3,
            })
            .collect()
    }

    fn end(e: &El) -> P {
        match *e {
            El::Move(p) | El::Line(p) | El::Curve(_, _, p) => p,
            El::Close => panic!("close has no end"),
        }
    }

    #[test]
    fn same_elements_for_every_shape() {
        let a = kinds(&outline(rect(200.0, 34.0), 17.0, Corners::ALL));
        let b = kinds(&outline(rect(440.0, 226.0), 32.0, Corners::BOTTOM));
        let c = kinds(&outline(rect(0.0, 0.0), 0.0, Corners::ALL));
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(a.len(), 17);
    }

    #[test]
    fn stays_inside_and_touches_every_edge() {
        let r = rect(420.0, 200.0);
        let els = outline(r, 36.0, Corners::ALL);
        let pts: Vec<P> = els.iter().filter(|e| !matches!(e, El::Close)).map(end).collect();
        let (x1, y1) = (r.origin.x + r.size.width, r.origin.y + r.size.height);
        for &(x, y) in &pts {
            assert!(x >= r.origin.x - 1e-9 && x <= x1 + 1e-9 && y >= r.origin.y - 1e-9 && y <= y1 + 1e-9, "{x},{y}");
        }
        assert!(pts.iter().any(|p| (p.0 - x1).abs() < 1e-9));
        assert!(pts.iter().any(|p| (p.1 - r.origin.y).abs() < 1e-9));
    }

    #[test]
    fn continuous_corner_reaches_past_the_radius() {
        // Smoothing makes the corner start 1.6 r before the corner point.
        let els = outline(rect(420.0, 200.0), 36.0, Corners::ALL);
        let x1 = 10.0 + 420.0;
        assert!((end(&els[0]).0 - (x1 - 1.6 * 36.0)).abs() < 1e-9);
        // …and ends 1.6 r below the top.
        assert!((end(&els[3]).1 - (220.0 - 1.6 * 36.0)).abs() < 1e-9);
    }

    #[test]
    fn capsule_is_circular() {
        // r = h/2 leaves no room for smoothing: the corner is a quarter circle.
        let r = rect(200.0, 34.0);
        let els = outline(r, 17.0, Corners::ALL);
        let mid = end(&els[2]); // arc start == arc end for a pure arc lead-in
        let (cx, cy) = (10.0 + 200.0 - 17.0, 20.0 + 34.0 - 17.0);
        let d = ((mid.0 - cx).powi(2) + (mid.1 - cy).powi(2)).sqrt();
        assert!((d - 17.0).abs() < 1e-9, "{d}");
        assert!((end(&els[3]).1 - cy).abs() < 1e-9);
    }

    #[test]
    fn unmasked_corners_are_square() {
        let r = rect(300.0, 40.0);
        let els = outline(r, 10.0, Corners::BOTTOM);
        // First corner (max-x, max-y) is square: everything sits on the corner point.
        for e in &els[0..4] {
            assert_eq!(end(e), (310.0, 60.0));
        }
        // Bottom-right is round: the corner starts above it.
        assert!(end(&els[4]).1 > 20.0);
    }

    #[test]
    fn corners_are_symmetric() {
        // The lead-out mirrors the lead-in: corner points are symmetric about the diagonal.
        let pts = corner(30.0, 200.0);
        let p = pts[8].0;
        for (a, b) in [(0, 7), (1, 6), (2, 5), (3, 4)] {
            assert!((pts[a].0 - (p - pts[b].1)).abs() < 1e-9 && (pts[a].1 - (p - pts[b].0)).abs() < 1e-9, "{a}/{b}");
        }
    }
}
