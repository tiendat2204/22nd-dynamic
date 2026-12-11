//! Where the island sits and where it takes the pointer: the **Size**
//! setting, **auto-hide at the top edge** and the hit zone. Pure math, no
//! Windows types (everything here is unit-tested); the `app/src/island.rs`
//! behaviour it ports is named next to each function.
//!
//! ## Coordinates
//!
//! The island is laid out in *design DIPs* ([`crate::layout`]). The **Size**
//! setting `s` (0.85-1.25) magnifies the whole island about the panel's top
//! centre, exactly like macOS shrinks the host view's bounds: the panel is
//! `PANEL` DIPs wide at 96 dpi, the design space is `PANEL / s`, and one design
//! DIP is `k = dpi_scale * s` device pixels ([`pixel_scale`]). The island
//! (shape, content, text surfaces, hit zone) uses `k`; only the panel window
//! itself keeps `dpi_scale`. Because `PANEL` already holds the island at 1.25x,
//! no size ever overflows the panel.
//!
//! ## Auto-hide at the top edge
//!
//! Floating pill only. While *resting* (idle or compact), with the pointer away
//! and the setting on, the pill is **tucked**: it slides up so that only a
//! [`TUCK_SLIVER`]-DIP lip stays on screen (the panel window clips the rest).
//! The pointer reveals it through a [`reveal_band`] at the screen's top edge
//! (at least 160 x 16 DIP). Activities and the expanded island always show.
//!
//! The band is watched, not covered: a window over it would swallow the clicks
//! meant for the app below (a maximised browser's tab strip), because a
//! cross-process click cannot fall through a window. So the hit window only
//! ever covers the island itself ([`hit_rect`]; nothing while tucked), and
//! [`crate::input`] follows the pointer through the [`reveal_zone`] with Raw
//! Input while auto-hide is on. Revealed, that zone spans the band *and* the
//! island, so a pointer held at the very top edge never falls into a dead strip
//! between the two and flickers tuck / reveal.
//!
//! ## While the shape springs
//!
//! The shape takes ~0.5 s to spring to a new mode; the hit window cannot
//! follow it frame by frame (no per-frame work). So a placement is applied in
//! two steps ([`plan_hit`]): at once, the hit window covers **both** what is on
//! screen and where it is going ([`springing_zone`]); one one-shot timer at
//! the spring's [`settling_duration`] later, it shrinks to the target. A
//! collapsing card keeps taking its clicks, an opening one takes them at once.

use crate::layout::{radius_for, Mode, Rect, PANEL};
use crate::motion::Spring;
pub use dyn_style::position::Anchor;

/// How much of a tucked pill stays on screen (macOS `rect_for`).
pub const TUCK_SLIVER: f32 = 4.0;
/// The reveal band is at least this wide (macOS `update_tracking`) ...
pub const REVEAL_MIN_W: f32 = 160.0;
/// ... this tall ...
pub const REVEAL_H: f32 = 16.0;
/// ... and `REVEAL_PAD` wider than the pill (or the minimum), centred on it.
pub const REVEAL_PAD: f32 = 16.0;
/// Clicks within this many DIPs of the island's rect still count (macOS
/// `event_in_island`).
pub const SLACK: f32 = 4.0;

/// A rect in device pixels, `RECT`-shaped without the Windows type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    #[cfg(test)]
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    /// No area (the tucked hit rect).
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// The bounding box of both; an empty rect adds nothing.
    pub fn union(self, other: PxRect) -> PxRect {
        match (self.is_empty(), other.is_empty()) {
            (_, true) => self,
            (true, false) => other,
            (false, false) => PxRect {
                left: self.left.min(other.left),
                top: self.top.min(other.top),
                right: self.right.max(other.right),
                bottom: self.bottom.max(other.bottom),
            },
        }
    }
}

/// The Size setting as the island uses it: finite and within the allowed range
/// (`dyn_settings` clamps on load; this guards live edits).
pub fn clamp_scale(s: f64) -> f32 {
    let (lo, hi) = dyn_settings::Config::SCALE_RANGE;
    if s.is_finite() {
        s.clamp(lo, hi) as f32
    } else {
        1.0
    }
}

/// Device pixels per design DIP: the monitor's DPI factor times the Size setting.
pub fn pixel_scale(dpi_scale: f32, user: f32) -> f32 {
    dpi_scale * user
}

/// The coordinate space the island is laid out in: the panel shrunk by `user`.
pub fn design_space(user: f32) -> (f32, f32) {
    (PANEL.0 / user, PANEL.1 / user)
}

/// Auto-hide: the resting pill is tucked while the pointer is away (macOS
/// `tucked`; the notch case never applies on Windows).
pub fn is_tucked(mode: Mode, pointer_inside: bool, auto_hide: bool) -> bool {
    auto_hide && !pointer_inside && matches!(mode, Mode::Idle | Mode::Compact)
}

/// Island rect in design DIPs (macOS `rect_for`): centred, `FLOAT_GAP` below
/// the top edge, or - tucked - raised so only [`TUCK_SLIVER`] stays visible.
#[cfg(test)]
pub fn island_rect(size: (f32, f32), user: f32, tucked: bool) -> Rect {
    island_rect_at(size, user, tucked, &Anchor::default())
}

/// Island rect in design DIPs where `anchor` pins it in the panel (the
/// position setting / a drag): left, centred or right, below the top edge or
/// - growing upward - above the bottom; tucked, raised off the top edge.
pub fn island_rect_at(size: (f32, f32), user: f32, tucked: bool, anchor: &Anchor) -> Rect {
    let space = design_space(user);
    let y = if tucked { TUCK_SLIVER - size.1 } else { anchor.island_y(space, size.1) };
    Rect::new(anchor.island_x(space, size.0), y, size.0, size.1)
}

/// The top-edge band that reveals a tucked pill, in design DIPs: at least
/// 160 x 16, centred on the island, along the panel's top edge.
pub fn reveal_band(island: Rect) -> Rect {
    let w = island.w.max(REVEAL_MIN_W) + REVEAL_PAD;
    Rect::new(island.x + island.w / 2.0 - w / 2.0, 0.0, w, REVEAL_H)
}

/// Where the hit window sits, in design DIPs: the island itself, so everything
/// else stays click-through; nothing (an empty rect) while tucked.
pub fn hit_rect(island: Rect, tucked: bool) -> Rect {
    if tucked {
        Rect::new(island.x, 0.0, 0.0, 0.0)
    } else {
        island
    }
}

/// Where the pointer counts as "over the island" for auto-hide, in design DIPs
/// (hover only, nothing is captured there; `None` with auto-hide off):
/// - tucked: the reveal band;
/// - revealed: the bounding box of the band and the island, from the top edge
///   down to the island's bottom.
pub fn reveal_zone(island: Rect, tucked: bool, auto_hide: bool, user: f32) -> Option<Rect> {
    if !auto_hide {
        return None;
    }
    let band = reveal_band(island);
    let zone = if tucked {
        band
    } else {
        let left = band.x.min(island.x);
        let right = band.right().max(island.right());
        let bottom = band.bottom().max(island.bottom());
        Rect::new(left, 0.0, right - left, bottom)
    };
    // Never hang outside the panel.
    let space = design_space(user);
    let left = zone.x.max(0.0);
    let right = zone.right().min(space.0);
    Some(Rect::new(left, zone.y.max(0.0), (right - left).max(0.0), zone.h))
}

/// What the island's windows need after a placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The island's rect (design DIPs): what the shape springs to.
    pub island: Rect,
    /// Where the hit window sits (design DIPs).
    pub hit: Rect,
    /// Auto-hide's hover zone ([`reveal_zone`]).
    pub reveal: Option<Rect>,
    /// The island's corner radius (design DIPs): the hit window is cut to match.
    pub radius: f32,
    pub tucked: bool,
}

/// Everything for one mode: size, Size setting, pointer and auto-hide state.
#[cfg(test)]
pub fn place(size: (f32, f32), mode: Mode, pointer_inside: bool, auto_hide: bool, user: f32) -> Placement {
    place_at(size, mode, pointer_inside, auto_hide, user, &Anchor::default())
}

/// [`place`] where `anchor` pins the island in the panel. Auto-hide only
/// applies while the panel hangs from the display's top edge.
pub fn place_at(size: (f32, f32), mode: Mode, pointer_inside: bool, auto_hide: bool, user: f32, anchor: &Anchor) -> Placement {
    let auto_hide = auto_hide && anchor.top_edge && !anchor.up;
    let tucked = is_tucked(mode, pointer_inside, auto_hide);
    let island = island_rect_at(size, user, tucked, anchor);
    Placement {
        island,
        hit: hit_rect(island, tucked),
        reveal: reveal_zone(island, tucked, auto_hide, user),
        radius: radius_for(mode, size),
        tucked,
    }
}

/// A corner radius in design DIPs as device pixels: at most half the shorter side
/// (a capsule), never negative.
pub fn corner_px(radius: f32, size: (f32, f32), k: f32) -> i32 {
    (radius.min(size.0 / 2.0).min(size.1 / 2.0).max(0.0) * k).round() as i32
}

/// Design DIPs -> device pixels: left / top round down, right / bottom up, so a
/// hit rect never shrinks below the drawn shape.
pub fn to_px(r: Rect, k: f32) -> PxRect {
    PxRect {
        left: (r.x * k).floor() as i32,
        top: (r.y * k).floor() as i32,
        right: (r.right() * k).ceil() as i32,
        bottom: (r.bottom() * k).ceil() as i32,
    }
}

/// A [`Placement`] in device pixels (panel-client coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    /// The hit window's rect (feed `HitWindow::set_rect`); while the shape
    /// springs, the island's old and new rects together ([`springing_zone`]).
    pub hit: PxRect,
    /// Auto-hide's hover zone, if auto-hide is on.
    pub reveal: Option<PxRect>,
    /// The island's rect; may reach above the panel while tucked.
    pub island: PxRect,
    /// Corner radius of the hit window's shape (the island's, at rest), pixels.
    pub corner: i32,
    /// Device pixels per design DIP.
    pub k: f32,
}

impl Placement {
    pub fn zone(&self, k: f32) -> Zone {
        Zone {
            hit: to_px(self.hit, k),
            reveal: self.reveal.map(|r| to_px(r, k)),
            island: to_px(self.island, k),
            corner: corner_px(self.radius, (self.island.w, self.island.h), k),
            k,
        }
    }
}

impl Zone {
    /// A point in panel-client pixels lies in auto-hide's hover zone.
    pub fn in_reveal(&self, x: i32, y: i32) -> bool {
        self.reveal.is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
    }

    /// A point in panel-client pixels lies on the island (with [`SLACK`]), or
    /// anywhere in the hit rect (at rest that is the island itself; while the
    /// shape springs, the shape on screen).
    pub fn on_island(&self, x: i32, y: i32) -> bool {
        let slack = (SLACK * self.k).round() as i32;
        let in_hit = !self.hit.is_empty()
            && x >= self.hit.left
            && x < self.hit.right
            && y >= self.hit.top
            && y < self.hit.bottom;
        in_hit
            || (x >= self.island.left - slack
                && x <= self.island.right + slack
                && y >= self.island.top - slack
                && y <= self.island.bottom + slack)
    }

    /// A point in panel-client pixels in the island's own design DIPs (origin at
    /// the island's top-left), for hit-testing its content.
    pub fn island_point(&self, x: i32, y: i32) -> (f32, f32) {
        ((x - self.island.left) as f32 / self.k, (y - self.island.top) as f32 / self.k)
    }
}

// ============================================================ while springing

/// The shape counts as settled once it is within this fraction of its travel
/// of the target, for good: 0.5 %, under 1 DIP for the largest move (172 DIP).
pub const SETTLE_EPSILON: f64 = 0.005;
/// [`settling_duration`] gives up here (a strongly overdamped spring).
const SETTLE_MAX_S: f64 = 5.0;

/// How far a spring still is from its target at `t` seconds, as a fraction of
/// the travel (1 at the start; negative = overshoot). The released-from-rest
/// response of the mass-spring the compositor runs ([`crate::motion`]):
/// `ω = 2π / duration`, damping ratio `ζ` from the bounce.
pub fn spring_residual(spring: Spring, t: f64) -> f64 {
    let w = spring.omega();
    let z = spring.zeta();
    if (z - 1.0).abs() < 1e-6 {
        (1.0 + w * t) * (-w * t).exp()
    } else if z < 1.0 {
        let wd = w * (1.0 - z * z).sqrt();
        (-z * w * t).exp() * ((wd * t).cos() + z * w / wd * (wd * t).sin())
    } else {
        let s = (z * z - 1.0).sqrt();
        let (r1, r2) = (-w * (z - s), -w * (z + s));
        (r2 * (r1 * t).exp() - r1 * (r2 * t).exp()) / (r2 - r1)
    }
}

/// When the shape has settled (`CASpringAnimation.settlingDuration`-like): the
/// last moment the spring is more than [`SETTLE_EPSILON`] away from its
/// target, to the millisecond. For the 0.5 s presets: SMOOTH 0.592 s, SNAPPY
/// 0.539 s, BOUNCY 0.557 s (they arrive sooner but overshoot). A cheap scan (a
/// few thousand evaluations), once per placement.
pub fn settling_duration(spring: Spring) -> f64 {
    let steps = (SETTLE_MAX_S * 1000.0) as u32;
    let last_out = (0..=steps).rev().find(|&ms| spring_residual(spring, f64::from(ms) / 1000.0).abs() > SETTLE_EPSILON);
    last_out.map_or(0.0, |ms| f64::from(ms + 1) / 1000.0)
}

/// The hit zone while the shape springs from where `current` put it to
/// `target`: the hit rect is the **bounding box** of both hit rects, cut with
/// the **smaller** corner of the two.
///
/// Size, offset and corner radius spring with the same parameters, so the shape
/// on screen is a blend of the two rest shapes: a rect inside their bounding
/// box with a radius between theirs, which the box with the smaller radius
/// always contains. (The exact union of two rounded rects would not: a wide
/// lyric pill turning into the taller, narrower card passes through shapes
/// wider than the card and taller than the pill. The larger radius would shave
/// the corners of the shape.) The price is a little transparent corner taking
/// clicks for half a second. Overshoot (SNAPPY 0.6 %, BOUNCY 4.6 % of the
/// travel: ~1 DIP for small moves, up to ~8 DIP on the largest 172 DIP move)
/// is not covered.
///
/// An empty (tucked) hit rect adds nothing, so a tucking pill keeps its hit
/// window while it slides away and a revealed one only gets its own. The reveal
/// zone, the island rect (click coordinates) and the scale are the target's.
/// A scale change (Size, DPI) goes straight to the target: the old rect was in
/// other pixels, and the shape was re-scaled at once.
pub fn springing_zone(current: &Zone, target: Zone) -> Zone {
    if current.k != target.k {
        return target;
    }
    let hit = current.hit.union(target.hit);
    let corner = match (current.hit.is_empty(), target.hit.is_empty()) {
        (false, false) => current.corner.min(target.corner),
        (false, true) => current.corner,
        _ => target.corner,
    };
    Zone { hit, corner, ..target }
}

/// What to do with the hit window for a new placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitPlan {
    /// Apply now.
    pub now: Zone,
    /// Then, after this many seconds (one one-shot; a newer placement replaces
    /// it), this: the target itself.
    pub settle: Option<(f64, Zone)>,
}

/// The hit window for a move to `target`, from the zone applied so far
/// (`current`, possibly itself a springing one: a change mid-flight keeps
/// covering what is on screen). `spring` = the shape springs with it; `None` =
/// it jumps, and so does the hit window.
pub fn plan_hit(current: Option<Zone>, target: Zone, spring: Option<Spring>) -> HitPlan {
    let (Some(current), Some(spring)) = (current, spring) else {
        return HitPlan { now: target, settle: None };
    };
    let now = springing_zone(&current, target);
    HitPlan { now, settle: (now != target).then(|| (settling_duration(spring), target)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::FLOAT_GAP;

    const IDLE: (f32, f32) = (110.0, 30.0);
    const COMPACT: (f32, f32) = (250.0, 34.0);
    const EXPANDED: (f32, f32) = (420.0, 206.0);

    #[test]
    fn an_anchor_moves_the_island_and_turns_auto_hide_off_away_from_the_top() {
        use dyn_style::position::{HAlign, BOTTOM_PAD, RIGHT_PAD, SIDE_PAD};
        let left = Anchor { h: HAlign::Left, ..Anchor::default() };
        let p = place_at(COMPACT, Mode::Compact, false, true, 1.0, &left);
        assert_eq!((p.island.x, p.island.y), (SIDE_PAD, TUCK_SLIVER - COMPACT.1));
        assert!(p.tucked && p.reveal.is_some_and(|r| r.x <= p.island.x));
        let low = Anchor { h: HAlign::Right, up: true, gap: BOTTOM_PAD, top_edge: false };
        let p = place_at(COMPACT, Mode::Compact, false, true, 1.0, &low);
        assert!(!p.tucked && p.reveal.is_none(), "no auto-hide away from the top edge");
        assert_eq!(p.island.right(), PANEL.0 - RIGHT_PAD);
        assert_eq!(p.island.bottom(), PANEL.1 - BOTTOM_PAD);
        // The default anchor is the old placement.
        assert_eq!(place_at(COMPACT, Mode::Compact, false, true, 1.1, &Anchor::default()), place(COMPACT, Mode::Compact, false, true, 1.1));
    }

    #[test]
    fn scale_is_clamped_and_finite() {
        assert_eq!(clamp_scale(1.0), 1.0);
        assert_eq!(clamp_scale(0.5), 0.85);
        assert_eq!(clamp_scale(3.0), 1.25);
        assert_eq!(clamp_scale(f64::NAN), 1.0);
        assert_eq!(clamp_scale(f64::INFINITY), 1.0);
    }

    #[test]
    fn pixel_scale_multiplies_dpi_and_size() {
        assert_eq!(pixel_scale(1.25, 1.0), 1.25);
        assert!((pixel_scale(1.5, 0.85) - 1.275).abs() < 1e-6);
    }

    #[test]
    fn design_space_shrinks_with_size() {
        assert_eq!(design_space(1.0), PANEL);
        let s = design_space(1.25);
        assert!((s.0 - PANEL.0 / 1.25).abs() < 1e-3 && (s.1 - PANEL.1 / 1.25).abs() < 1e-3);
        // Smaller island: more design space.
        assert!(design_space(0.85).0 > PANEL.0);
    }

    #[test]
    fn untucked_rect_is_centred_below_the_gap() {
        let r = island_rect(COMPACT, 1.0, false);
        assert_eq!(r, Rect::new(195.0, FLOAT_GAP, 250.0, 34.0));
    }

    #[test]
    fn scaled_rect_stays_centred_on_the_panel_in_pixels() {
        // Whatever Size is, the island's pixel centre is the panel's centre and its
        // pixel size is `size * k`.
        for user in [0.85_f32, 1.0, 1.1, 1.25] {
            let dpi = 1.5;
            let k = pixel_scale(dpi, user);
            let r = island_rect(COMPACT, user, false);
            let px = to_px(r, k);
            let panel_px_w = PANEL.0 * dpi;
            assert!(((px.left + px.right) as f32 / 2.0 - panel_px_w / 2.0).abs() <= 1.0, "user {user}");
            // floor / ceil on both edges: at most one pixel wider on each side.
            let w = px.width() as f32;
            assert!(w >= COMPACT.0 * k - 1e-3 && w <= COMPACT.0 * k + 2.0, "user {user}: {w}");
            assert!((px.top as f32 - FLOAT_GAP * k).abs() <= 1.0);
        }
    }

    #[test]
    fn largest_island_fits_the_panel_at_max_size() {
        let k = pixel_scale(1.0, 1.25);
        let px = to_px(island_rect(EXPANDED, 1.25, false), k);
        assert!(px.left >= 0 && px.right as f32 <= PANEL.0);
        assert!(px.bottom as f32 <= PANEL.1);
    }

    #[test]
    fn tucked_rect_leaves_only_the_sliver() {
        for size in [IDLE, COMPACT] {
            let r = island_rect(size, 1.0, true);
            assert_eq!(r.bottom(), TUCK_SLIVER);
            assert_eq!(r.y, TUCK_SLIVER - size.1);
            // Same x as untucked: it slides straight up.
            assert_eq!(r.x, island_rect(size, 1.0, false).x);
        }
    }

    #[test]
    fn only_a_resting_pill_tucks() {
        assert!(is_tucked(Mode::Idle, false, true));
        assert!(is_tucked(Mode::Compact, false, true));
        assert!(!is_tucked(Mode::Activity, false, true));
        assert!(!is_tucked(Mode::Expanded, false, true));
        assert!(!is_tucked(Mode::Idle, true, true), "pointer over it reveals");
        assert!(!is_tucked(Mode::Idle, false, false), "setting off");
    }

    #[test]
    fn band_is_at_least_160_by_16_at_the_top_edge() {
        let b = reveal_band(island_rect(IDLE, 1.0, true));
        assert_eq!((b.y, b.h), (0.0, 16.0));
        assert!(b.w >= 160.0 && b.h >= 16.0);
        assert_eq!(b.w, 160.0 + REVEAL_PAD, "a narrow pill gets the minimum, plus padding");
        // Centred on the pill (and on the panel).
        assert!((b.x + b.w / 2.0 - PANEL.0 / 2.0).abs() < 1e-3);
    }

    #[test]
    fn band_widens_with_a_wide_pill() {
        let island = island_rect((300.0, 34.0), 1.0, true);
        let b = reveal_band(island);
        assert_eq!(b.w, 316.0);
        assert!(b.x < island.x && b.right() > island.right());
    }

    #[test]
    fn hit_rect_is_the_island_or_nothing() {
        let island = island_rect(COMPACT, 1.0, false);
        assert_eq!(hit_rect(island, false), island);
        // Tucked: no window over the band (it would swallow clicks below).
        let tucked = hit_rect(island_rect(IDLE, 1.0, true), true);
        assert_eq!((tucked.w, tucked.h), (0.0, 0.0));
        // Auto-hide on, revealed: still only the island captures the pointer.
        let shown = place(IDLE, Mode::Idle, true, true, 1.0);
        assert_eq!(shown.hit, shown.island);
    }

    #[test]
    fn reveal_zone_only_with_auto_hide() {
        let island = island_rect(IDLE, 1.0, true);
        assert_eq!(reveal_zone(island, true, false, 1.0), None);
        assert_eq!(reveal_zone(island, true, true, 1.0), Some(reveal_band(island)));
    }

    #[test]
    fn revealed_zone_bridges_the_top_edge_gap() {
        // The pointer that revealed the pill (anywhere in the band) must still be
        // inside the zone once the pill has moved down: no flicker.
        let tucked = place(IDLE, Mode::Idle, false, true, 1.0);
        let shown = place(IDLE, Mode::Idle, true, true, 1.0);
        assert!(tucked.tucked && !shown.tucked);
        let band = tucked.reveal.unwrap();
        let zone = shown.reveal.unwrap();
        assert!(zone.x <= band.x && zone.right() >= band.right());
        assert!(zone.y == 0.0 && zone.bottom() >= band.bottom());
        // ... and it reaches down to the island's bottom edge.
        assert!(zone.bottom() >= shown.island.bottom());
        // But no further than needed.
        assert!(zone.bottom() <= shown.island.bottom().max(REVEAL_H));
    }

    #[test]
    fn reveal_zone_stays_inside_the_panel() {
        let space = design_space(1.25);
        let island = island_rect((500.0, 34.0), 1.25, false);
        let zone = reveal_zone(island, false, true, 1.25).unwrap();
        assert!(zone.x >= 0.0 && zone.right() <= space.0 + 1e-3);
    }

    #[test]
    fn px_rect_covers_the_shape() {
        let r = Rect::new(10.3, 5.2, 20.1, 10.0);
        let px = to_px(r, 1.5);
        assert!(px.left as f32 <= r.x * 1.5 && px.top as f32 <= r.y * 1.5);
        assert!(px.right as f32 >= r.right() * 1.5 && px.bottom as f32 >= r.bottom() * 1.5);
    }

    #[test]
    fn hit_corners_follow_the_island_shape() {
        // The expanded card has 42 DIP corners; the pills are capsules.
        let p = place(EXPANDED, Mode::Expanded, true, false, 1.0);
        assert_eq!(p.zone(1.0).corner, 42);
        assert_eq!(p.zone(1.5).corner, 63, "DPI scales the radius");
        let p = place(COMPACT, Mode::Compact, true, false, 1.0);
        assert_eq!(p.zone(1.0).corner, 17);
        assert_eq!(p.zone(2.0).corner, 34);
        // Size (user scale) is part of k.
        let k = pixel_scale(1.25, 1.1);
        assert_eq!(place(EXPANDED, Mode::Expanded, true, false, 1.1).zone(k).corner, (42.0 * k).round() as i32);
    }

    #[test]
    fn corner_is_never_more_than_a_capsule() {
        assert_eq!(corner_px(36.0, (100.0, 30.0), 1.0), 15);
        assert_eq!(corner_px(36.0, (30.0, 100.0), 1.0), 15);
        assert_eq!(corner_px(-4.0, (100.0, 30.0), 1.0), 0);
        assert_eq!(corner_px(36.0, (0.0, 0.0), 1.0), 0);
    }

    #[test]
    fn island_gating_has_four_dip_slack() {
        let p = place(COMPACT, Mode::Compact, true, false, 1.0);
        let z = p.zone(1.0);
        let (l, t, r, b) = (z.island.left, z.island.top, z.island.right, z.island.bottom);
        assert!(z.on_island(l, t) && z.on_island(r, b));
        assert!(z.on_island(l - 4, t + 5) && z.on_island(r + 4, b));
        assert!(!z.on_island(l - 5, t + 5));
        assert!(!z.on_island(l + 5, t - 5));
    }

    #[test]
    fn tucked_band_is_hover_only() {
        // In the band but off the sliver: hover counts, a click does not.
        let p = place(IDLE, Mode::Idle, false, true, 1.0);
        let z = p.zone(1.0);
        let band = z.reveal.unwrap();
        let in_band = ((band.left + band.right) / 2, 12);
        assert!(z.in_reveal(in_band.0, in_band.1));
        assert!(!z.on_island(in_band.0, in_band.1));
        assert!(!z.in_reveal(in_band.0, 40));
        // The lip itself is on the island.
        assert!(z.on_island((z.island.left + z.island.right) / 2, 2));
    }

    // ------------------------------------------------- hit area while springing

    const WIDE_PILL: (f32, f32) = (500.0, 34.0);

    fn zone(size: (f32, f32), mode: Mode, k: f32) -> Zone {
        place(size, mode, true, false, 1.0).zone(k)
    }

    fn px(left: i32, top: i32, right: i32, bottom: i32) -> PxRect {
        PxRect { left, top, right, bottom }
    }

    /// A point (pixel centre) inside a rect with round corners, as GDI's round-rect
    /// region (and the island's shape) has them.
    fn in_round_rect(r: PxRect, corner: i32, x: f32, y: f32) -> bool {
        let (l, t, rt, b) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        if x < l || x > rt || y < t || y > b {
            return false;
        }
        let c = corner as f32;
        let cx = x.clamp(l + c, rt - c);
        let cy = y.clamp(t + c, b - c);
        (x - cx).powi(2) + (y - cy).powi(2) <= c * c + 1e-3
    }

    #[test]
    fn union_is_the_bounding_box_and_ignores_empty_rects() {
        let a = px(10, 5, 50, 20);
        let b = px(30, 0, 80, 40);
        assert_eq!(a.union(b), px(10, 0, 80, 40));
        assert_eq!(b.union(a), px(10, 0, 80, 40));
        let empty = px(300, 0, 300, 0);
        assert!(empty.is_empty() && !a.is_empty());
        assert_eq!(a.union(empty), a, "a tucked (empty) hit adds nothing");
        assert_eq!(empty.union(a), a);
        assert!(empty.union(px(7, 0, 7, 0)).is_empty());
    }

    #[test]
    fn a_jump_or_the_first_placement_goes_straight_to_the_target() {
        let c = zone(COMPACT, Mode::Compact, 1.0);
        let e = zone(EXPANDED, Mode::Expanded, 1.0);
        let jump = plan_hit(Some(e), c, None);
        assert_eq!((jump.now, jump.settle), (c, None));
        let first = plan_hit(None, e, Some(Spring::SNAPPY));
        assert_eq!((first.now, first.settle), (e, None));
        // Same place again (a re-asserted mode): nothing to settle.
        let same = plan_hit(Some(c), c, Some(Spring::SMOOTH));
        assert_eq!((same.now, same.settle), (c, None));
    }

    #[test]
    fn collapsing_keeps_the_card_hit_until_the_spring_settles() {
        let e = zone(EXPANDED, Mode::Expanded, 1.0);
        let c = zone(COMPACT, Mode::Compact, 1.0);
        let plan = plan_hit(Some(e), c, Some(Spring::SMOOTH));
        // While springing: the still visible card takes the clicks ...
        assert_eq!(plan.now.hit, e.hit);
        // ... cut with the smaller of the two corners (see `springing_zone`).
        assert_eq!(plan.now.corner, c.corner.min(e.corner));
        // ... but clicks are read against the island it is becoming.
        assert_eq!((plan.now.island, plan.now.reveal, plan.now.k), (c.island, c.reveal, c.k));
        // Settled: only the pill.
        let (secs, settled) = plan.settle.expect("settles");
        assert_eq!(settled, c);
        assert!((secs - settling_duration(Spring::SMOOTH)).abs() < 1e-9);
    }

    #[test]
    fn expanding_hits_the_card_at_once_and_settles_to_it() {
        let c = zone(COMPACT, Mode::Compact, 1.5);
        let e = zone(EXPANDED, Mode::Expanded, 1.5);
        let plan = plan_hit(Some(c), e, Some(Spring::SNAPPY));
        // The card contains the pill: the union is the card itself, same corner
        // as the pill's capsule (the smaller one) until it settles.
        assert_eq!(plan.now.hit, e.hit);
        assert_eq!(plan.now.corner, c.corner);
        assert_eq!(plan.settle.map(|s| s.1), Some(e));
    }

    #[test]
    fn rects_that_do_not_nest_take_their_bounding_box() {
        let pill = zone(WIDE_PILL, Mode::Compact, 1.0);
        let e = zone(EXPANDED, Mode::Expanded, 1.0);
        let now = plan_hit(Some(pill), e, Some(Spring::SNAPPY)).now;
        assert_eq!(now.hit, px(pill.hit.left, pill.hit.top, pill.hit.right, e.hit.bottom));
        assert_eq!(now.corner, pill.corner);
    }

    #[test]
    fn the_springing_shape_stays_inside_the_hit_area() {
        // Size, offset and corner radius spring with one set of parameters, so the
        // shape on screen is a blend of the two rest shapes (overshoot aside).
        for (from, to) in [
            ((EXPANDED, Mode::Expanded), (COMPACT, Mode::Compact)),
            ((IDLE, Mode::Idle), (EXPANDED, Mode::Expanded)),
            ((WIDE_PILL, Mode::Compact), (EXPANDED, Mode::Expanded)),
            ((EXPANDED, Mode::Expanded), (WIDE_PILL, Mode::Compact)),
            ((COMPACT, Mode::Compact), ((290.0, 36.0), Mode::Activity)),
        ] {
            for k in [1.0_f32, 1.25, 1.5, 2.0] {
                let a = place(from.0, from.1, true, false, 1.0);
                let b = place(to.0, to.1, true, false, 1.0);
                let now = plan_hit(Some(a.zone(k)), b.zone(k), Some(to.1.spring())).now;
                for step in 0..=10 {
                    let p = step as f32 / 10.0;
                    let lerp = |x: f32, y: f32| x + (y - x) * p;
                    let r = Rect::new(
                        lerp(a.island.x, b.island.x),
                        lerp(a.island.y, b.island.y),
                        lerp(a.island.w, b.island.w),
                        lerp(a.island.h, b.island.h),
                    );
                    let radius = lerp(a.radius, b.radius).min(r.w / 2.0).min(r.h / 2.0);
                    // Walk the shape's outline (corner arcs and edges), in pixels.
                    for i in 0..64 {
                        let t = i as f32 / 64.0 * std::f32::consts::TAU;
                        let (dx, dy) = (t.cos(), t.sin());
                        let cx = if dx < 0.0 { r.x + radius } else { r.right() - radius };
                        let cy = if dy < 0.0 { r.y + radius } else { r.bottom() - radius };
                        let (x, y) = ((cx + dx * radius) * k, (cy + dy * radius) * k);
                        // 0.5 px for the region's pixel grid.
                        let inset = |v: f32, c: f32| v + (c - v).signum() * 0.5;
                        let mid = ((now.hit.left + now.hit.right) as f32 / 2.0, (now.hit.top + now.hit.bottom) as f32 / 2.0);
                        assert!(
                            in_round_rect(now.hit, now.corner, inset(x, mid.0), inset(y, mid.1)),
                            "{from:?} -> {to:?} at k {k}, p {p}: ({x}, {y}) outside {:?} r {}",
                            now.hit,
                            now.corner
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_newer_change_unions_with_what_is_on_screen() {
        // Compact -> expanded, then back before it settled: the hit must still cover
        // the (partly open) card, and the settle moves to the newer target.
        let c = zone(COMPACT, Mode::Compact, 1.0);
        let e = zone(EXPANDED, Mode::Expanded, 1.0);
        let a = zone((290.0, 36.0), Mode::Activity, 1.0);
        let opening = plan_hit(Some(c), e, Some(Spring::SNAPPY));
        let back = plan_hit(Some(opening.now), c, Some(Spring::SMOOTH));
        assert_eq!(back.now.hit, e.hit);
        assert_eq!(back.settle.map(|s| s.1), Some(c));
        // ... and once settled, a further change starts from the settled pill.
        let next = plan_hit(back.settle.map(|s| s.1), a, Some(Spring::BOUNCY));
        assert_eq!(next.now.hit, c.hit.union(a.hit));
        assert_eq!(next.settle.map(|s| s.1), Some(a));
    }

    #[test]
    fn tucking_ends_with_no_hit_window() {
        // Auto-hide: the expanded card collapses into a tucked pill.
        let e = place(EXPANDED, Mode::Expanded, false, true, 1.0).zone(1.0);
        let tucked = place(COMPACT, Mode::Compact, false, true, 1.0).zone(1.0);
        assert!(tucked.hit.is_empty());
        let plan = plan_hit(Some(e), tucked, Some(Spring::SMOOTH));
        // The card is still on screen while it slides away ...
        assert_eq!(plan.now.hit, e.hit);
        assert_eq!(plan.now.corner, e.corner, "an empty hit brings no corner");
        // ... auto-hide's band is watched as for the target ...
        assert_eq!(plan.now.reveal, tucked.reveal);
        // ... and settled, nothing covers the top edge.
        assert!(plan.settle.expect("settles").1.hit.is_empty());
    }

    #[test]
    fn revealing_hits_only_the_island() {
        // Tucked -> revealed: there was no hit window, so nothing to keep.
        let tucked = place(IDLE, Mode::Idle, false, true, 1.0).zone(1.0);
        let shown = place(IDLE, Mode::Idle, true, true, 1.0).zone(1.0);
        let plan = plan_hit(Some(tucked), shown, Some(Spring::SMOOTH));
        assert_eq!((plan.now, plan.settle), (shown, None));
        // Two empty rects stay empty.
        let still = plan_hit(Some(tucked), tucked, Some(Spring::SMOOTH));
        assert!(still.now.hit.is_empty() && still.settle.is_none());
    }

    #[test]
    fn a_size_or_dpi_change_does_not_mix_scales() {
        // The old rect was in pixels at another scale (and the shape was re-scaled
        // at once): go straight to the new rect.
        let old = zone(EXPANDED, Mode::Expanded, 1.0);
        let new = zone(EXPANDED, Mode::Expanded, 1.25);
        let plan = plan_hit(Some(old), new, Some(Spring::SNAPPY));
        assert_eq!((plan.now, plan.settle), (new, None));
    }

    #[test]
    fn the_whole_springing_hit_counts_as_the_island() {
        let e = zone(EXPANDED, Mode::Expanded, 1.0);
        let c = zone(COMPACT, Mode::Compact, 1.0);
        let now = plan_hit(Some(e), c, Some(Spring::SMOOTH)).now;
        // Low on the collapsing card, far outside the pill: still a click on the island.
        let (x, y) = ((e.hit.left + e.hit.right) / 2, e.hit.bottom - 10);
        assert!(!c.on_island(x, y));
        assert!(now.on_island(x, y));
        // Settled: only the pill (with its slack) again.
        assert!(!plan_hit(Some(e), c, Some(Spring::SMOOTH)).settle.unwrap().1.on_island(x, y));
    }

    #[test]
    fn springs_settle_shortly_after_their_duration() {
        let smooth = settling_duration(Spring::SMOOTH);
        // Critically damped: (1 + wt) e^-wt = 0.5 % at wt = 7.43, w = 2π / duration.
        let expected = 7.43 / (2.0 * std::f64::consts::PI / Spring::SMOOTH.duration);
        assert!((smooth - expected).abs() < 0.01, "{smooth} vs {expected}");
        // Every spring settles near its perceptual duration (springs with bounce a little
        // sooner, the critically damped one a little later), well under a second.
        for spring in [Spring::SMOOTH, Spring::SNAPPY, Spring::BOUNCY] {
            let s = settling_duration(spring);
            assert!(s >= spring.duration * 0.6 && s <= spring.duration * 1.6 && s < 1.0, "{spring:?}: {s}");
        }
        // Past it, the shape is within SETTLE_EPSILON of the target, for good.
        for spring in [Spring::SMOOTH, Spring::SNAPPY, Spring::BOUNCY] {
            let t0 = settling_duration(spring);
            for i in 0..2000 {
                let t = t0 + i as f64 * 0.001;
                assert!(spring_residual(spring, t).abs() <= SETTLE_EPSILON, "{spring:?} at {t}");
            }
            assert!((spring_residual(spring, 0.0) - 1.0).abs() < 1e-9);
        }
        // An overdamped spring is slower; a degenerate one is still finite.
        assert!(settling_duration(Spring { duration: 0.5, bounce: -0.5 }) > smooth);
        assert!(settling_duration(Spring { duration: 0.0, bounce: 0.0 }).is_finite());
    }

    #[test]
    fn pointer_converts_to_island_coordinates() {
        let p = place(COMPACT, Mode::Compact, true, false, 1.25);
        let k = pixel_scale(1.0, 1.25);
        let z = p.zone(k);
        let (x, y) = z.island_point(z.island.left + (125.0 * k) as i32, z.island.top + (17.0 * k) as i32);
        assert!((x - 125.0).abs() < 1.0 && (y - 17.0).abs() < 1.0, "{x},{y}");
    }
}
