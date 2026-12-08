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

use crate::layout::{radius_for, Mode, Rect, FLOAT_GAP, PANEL};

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

#[cfg(test)]
impl PxRect {
    pub fn width(&self) -> i32 {
        self.right - self.left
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

/// Island rect in design DIPs (macOS `rect_for`): centred, [`FLOAT_GAP`] below
/// the top edge, or - tucked - raised so only [`TUCK_SLIVER`] stays visible.
pub fn island_rect(size: (f32, f32), user: f32, tucked: bool) -> Rect {
    let space = design_space(user);
    let y = if tucked { TUCK_SLIVER - size.1 } else { FLOAT_GAP };
    Rect::new((space.0 - size.0) / 2.0, y, size.0, size.1)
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
pub fn place(size: (f32, f32), mode: Mode, pointer_inside: bool, auto_hide: bool, user: f32) -> Placement {
    let tucked = is_tucked(mode, pointer_inside, auto_hide);
    let island = island_rect(size, user, tucked);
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
    /// The hit window's rect (feed `Panel::set_hit_rect`).
    pub hit: PxRect,
    /// Auto-hide's hover zone, if auto-hide is on.
    pub reveal: Option<PxRect>,
    /// The island's rect; may reach above the panel while tucked.
    pub island: PxRect,
    /// Corner radius of the island (and so of the hit window's shape), pixels.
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

    /// A point in panel-client pixels lies on the island (with [`SLACK`]).
    pub fn on_island(&self, x: i32, y: i32) -> bool {
        let slack = (SLACK * self.k).round() as i32;
        x >= self.island.left - slack
            && x <= self.island.right + slack
            && y >= self.island.top - slack
            && y <= self.island.bottom + slack
    }

    /// A point in panel-client pixels in the island's own design DIPs (origin at
    /// the island's top-left), for hit-testing its content.
    pub fn island_point(&self, x: i32, y: i32) -> (f32, f32) {
        ((x - self.island.left) as f32 / self.k, (y - self.island.top) as f32 / self.k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: (f32, f32) = (110.0, 30.0);
    const COMPACT: (f32, f32) = (250.0, 34.0);
    const EXPANDED: (f32, f32) = (420.0, 206.0);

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
        assert!((s.0 - 512.0).abs() < 1e-3 && (s.1 - 264.0).abs() < 1e-3);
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
        // The expanded card has 36 DIP corners; the pills are capsules.
        let p = place(EXPANDED, Mode::Expanded, true, false, 1.0);
        assert_eq!(p.zone(1.0).corner, 36);
        assert_eq!(p.zone(1.5).corner, 54, "DPI scales the radius");
        let p = place(COMPACT, Mode::Compact, true, false, 1.0);
        assert_eq!(p.zone(1.0).corner, 17);
        assert_eq!(p.zone(2.0).corner, 34);
        // Size (user scale) is part of k.
        let k = pixel_scale(1.25, 1.1);
        assert_eq!(place(EXPANDED, Mode::Expanded, true, false, 1.1).zone(k).corner, (36.0 * k).round() as i32);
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

    #[test]
    fn pointer_converts_to_island_coordinates() {
        let p = place(COMPACT, Mode::Compact, true, false, 1.25);
        let k = pixel_scale(1.0, 1.25);
        let z = p.zone(k);
        let (x, y) = z.island_point(z.island.left + (125.0 * k) as i32, z.island.top + (17.0 * k) as i32);
        assert!((x - 125.0).abs() < 1.0 && (y - 17.0).abs() < 1.0, "{x},{y}");
    }
}
