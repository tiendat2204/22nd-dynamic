//! Where the island docks on a display, and dragging it somewhere else: the
//! position presets (top centre / left / right + offsets), a dragged custom
//! spot, the magnetic snap while dragging and what a drop persists.
//!
//! Pure maths in DIPs with a **top-left** origin, shared by both apps (macOS
//! flips its frames). Three coordinate spaces:
//!
//! - **area** DIPs: the display's area (Windows: the monitor's work area;
//!   macOS: the screen frame), origin at its top-left, one DIP = the display's
//!   scale factor in pixels;
//! - **design** DIPs: the panel's own space, `PANEL / user` (the Size setting
//!   magnifies everything drawn in the panel by `user`);
//! - device pixels, for the platform glue.
//!
//! An [`Anchor`] says which point of the island stays put while it changes
//! size: its left edge, centre or right edge, and its top edge (it grows down)
//! or bottom edge (it grows up, low on the display). The panel is placed so
//! that this point lands on the requested spot ([`panel_origin`]).

use dyn_settings::config::{Dock, Position};

use crate::layout::{Rect, FLOAT_GAP, PANEL};

/// The left preset and snap target sit this far from the left edge (area DIPs).
pub const EDGE: f32 = 12.0;
/// Room right of the island for the split bubble (`split::GAP` + `BUBBLE`), DIPs.
pub const BUBBLE_ROOM: f32 = crate::split::GAP + crate::layout::BUBBLE;
/// The right preset and snap target sit this far from the right edge (area
/// DIPs): [`EDGE`] plus room for the split bubble, which comes out on the right.
pub const RIGHT_EDGE: f32 = EDGE + BUBBLE_ROOM;
/// A left aligned island keeps this much panel beside it for its shadow (design DIPs).
pub const SIDE_PAD: f32 = 24.0;
/// A right aligned island keeps this much panel beside it for the bubble and its shadow (design DIPs).
pub const RIGHT_PAD: f32 = SIDE_PAD + BUBBLE_ROOM;
/// An island growing upward keeps this much panel below it for its shadow (design DIPs).
pub const BOTTOM_PAD: f32 = 40.0;
/// Snap targets attract within this distance (area DIPs).
pub const SNAP_DISTANCE: f32 = 24.0;
/// A press turns into a drag once the pointer moved more than this (|dx| + |dy|, pixels).
pub const DRAG_SLOP_PX: i32 = 5;
/// A custom spot stays at least this far inside the area (area DIPs).
pub const INSET: f32 = 4.0;
/// The bottom snap target leaves this gap above the area's bottom edge (area DIPs).
const BOTTOM_GAP: f32 = 8.0;

/// Which vertical edge of the island stays put.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Which point of the island is pinned, and where it sits in the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub h: HAlign,
    /// The island grows upward (its bottom edge is pinned).
    pub up: bool,
    /// Distance from the panel's top edge (or bottom edge, `up`) to the island, design DIPs.
    pub gap: f32,
    /// The panel's top is the area's top edge: auto-hide at the top edge applies.
    pub top_edge: bool,
}

impl Default for Anchor {
    /// Top centre, [`FLOAT_GAP`] below the top edge.
    fn default() -> Self {
        Anchor { h: HAlign::Center, up: false, gap: FLOAT_GAP, top_edge: true }
    }
}

/// The panel's design space for the Size setting `user`.
pub fn space(user: f32) -> (f32, f32) {
    (PANEL.0 / user, PANEL.1 / user)
}

impl Anchor {
    /// The island's left edge in the panel (design DIPs) at width `w`.
    pub fn island_x(&self, space: (f32, f32), w: f32) -> f32 {
        match self.h {
            HAlign::Left => SIDE_PAD,
            HAlign::Center => (space.0 - w) / 2.0,
            HAlign::Right => space.0 - w - RIGHT_PAD,
        }
    }

    /// The island's top edge in the panel (design DIPs) at height `h`, untucked.
    /// Never below the panel: a large top offset gives way to a tall island.
    pub fn island_y(&self, space: (f32, f32), h: f32) -> f32 {
        let y = if self.up { space.1 - self.gap - h } else { self.gap };
        y.min(space.1 - h).max(0.0)
    }

    /// The pinned point in the panel (design DIPs).
    pub fn point_in_panel(&self, space: (f32, f32)) -> (f32, f32) {
        let x = match self.h {
            HAlign::Left => SIDE_PAD,
            HAlign::Center => space.0 / 2.0,
            HAlign::Right => space.0 - RIGHT_PAD,
        };
        (x, if self.up { space.1 - self.gap } else { self.gap })
    }
}

/// The alignment for a pinned point at `x` across an area `w` wide (thirds).
pub fn align_for(x: f32, w: f32) -> HAlign {
    if x < w * 0.34 {
        HAlign::Left
    } else if x > w * 0.66 {
        HAlign::Right
    } else {
        HAlign::Center
    }
}

/// The dock that is actually used: a custom dock without a spot is the default.
pub fn effective_dock(pos: &Position) -> Dock {
    match (pos.dock, pos.custom) {
        (Dock::Custom, None) => Dock::TopCenter,
        (d, _) => d,
    }
}

/// The island's top edge (area DIPs) for the top presets.
pub fn preset_top(pos: &Position, user: f32) -> f32 {
    (FLOAT_GAP + pos.top_offset as f32) * user
}

/// Where the island goes on an area of `area` DIPs: the pinned point (area
/// DIPs) and the anchor.
pub fn resolve(pos: &Position, area: (f32, f32), user: f32) -> ((f32, f32), Anchor) {
    let clamp_x = |x: f32| x.clamp(INSET, (area.0 - INSET).max(INSET));
    let top = |h: HAlign| Anchor { h, up: false, gap: FLOAT_GAP + pos.top_offset as f32, top_edge: true };
    let hoff = pos.horizontal_offset as f32;
    let y = preset_top(pos, user);
    match (effective_dock(pos), pos.custom) {
        (Dock::TopLeft, _) => ((clamp_x(EDGE + hoff), y), top(HAlign::Left)),
        (Dock::TopRight, _) => ((clamp_x(area.0 - RIGHT_EDGE + hoff), y), top(HAlign::Right)),
        (Dock::Custom, Some([cx, cy])) => {
            let x = clamp_x(cx as f32);
            let y = (cy as f32).clamp(INSET, (area.1 - INSET).max(INSET));
            let up = y > area.1 * 0.5;
            let gap = if up { BOTTOM_PAD } else { FLOAT_GAP };
            ((x, y), Anchor { h: align_for(x, area.0), up, gap, top_edge: false })
        }
        _ => ((clamp_x(area.0 / 2.0 + hoff), y), top(HAlign::Center)),
    }
}

/// The panel's top-left (pixels) that puts the anchor's point on `point`
/// (area DIPs) of an area whose top-left is `area_origin` (pixels), on a
/// display of scale `dpi`, at Size `user`.
pub fn panel_origin(area_origin: (i32, i32), point: (f32, f32), anchor: &Anchor, dpi: f32, user: f32) -> (i32, i32) {
    let k = dpi * user;
    let pip = anchor.point_in_panel(space(user));
    let x = area_origin.0 as f32 + point.0 * dpi - pip.0 * k;
    let y = area_origin.1 as f32 + point.1 * dpi - pip.1 * k;
    (x.round() as i32, y.round() as i32)
}

/// What [`snap`] made of a dragged island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapped {
    pub left: f32,
    pub top: f32,
    /// Both edges caught a preset's spot: dropping here picks that preset.
    pub preset: Option<Dock>,
}

/// Magnetic snap of a dragged island (`island`, area DIPs) to the top centre,
/// the top corners, the side edges and the bottom of an `area`: each axis
/// snaps on its own to the nearest target within `threshold`. `top` is where
/// the top presets put the island's top edge ([`preset_top`]).
pub fn snap(island: Rect, area: (f32, f32), top: f32, threshold: f32) -> Snapped {
    let (w, h) = (island.w, island.h);
    let h_targets = [
        (HAlign::Left, EDGE),
        (HAlign::Center, ((area.0 - w) * 0.5).max(INSET)),
        (HAlign::Right, (area.0 - w - RIGHT_EDGE).max(INSET)),
    ];
    let best_h = nearest(island.x, &h_targets, threshold);
    let bottom = (area.1 - h - BOTTOM_GAP).max(INSET);
    let best_v = nearest(island.y, &[(true, top), (false, bottom)], threshold);
    let preset = match (best_h, best_v) {
        (Some((HAlign::Center, _)), Some((true, _))) => Some(Dock::TopCenter),
        (Some((HAlign::Left, _)), Some((true, _))) => Some(Dock::TopLeft),
        (Some((HAlign::Right, _)), Some((true, _))) => Some(Dock::TopRight),
        _ => None,
    };
    Snapped {
        left: best_h.map_or(island.x, |(_, x)| x),
        top: best_v.map_or(island.y, |(_, y)| y),
        preset,
    }
}

/// The target nearest to `v` within `threshold` (the first of equals).
fn nearest<T: Copy>(v: f32, targets: &[(T, f32)], threshold: f32) -> Option<(T, f32)> {
    let mut best: Option<(T, f32, f32)> = None;
    for &(id, t) in targets {
        let d = (v - t).abs();
        if d <= threshold && best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((id, t, d));
        }
    }
    best.map(|(id, t, _)| (id, t))
}

/// Keep a dropped island (area DIPs) inside the area, [`INSET`] from its edges
/// (the top edge may be touched: the top presets sit there; the right edge
/// leaves room for the split bubble).
pub fn clamp_into(island: Rect, area: (f32, f32)) -> Rect {
    let x = island.x.clamp(INSET, (area.0 - island.w - INSET - BUBBLE_ROOM).max(INSET));
    let y = island.y.clamp(0.0, (area.1 - island.h - INSET).max(0.0));
    Rect::new(x, y, island.w, island.h)
}

/// One decimal is plenty for a stored spot (and keeps `config.json` tidy).
fn tidy(v: f32) -> f64 {
    (f64::from(v) * 10.0).round() / 10.0
}

/// The position a drop persists: the island ended at `island` (area DIPs,
/// already snapped) on the display identified by `monitor`; `preset` = the snap
/// caught one. A preset keeps the top offset and drops the horizontal one
/// (the snap targets have none); anything else is a custom spot pinned at the
/// island's nearest edges (left / centre / right by thirds, top or bottom by halves).
pub fn drop_at(prev: &Position, island: Rect, area: (f32, f32), preset: Option<Dock>, monitor: [i32; 2]) -> Position {
    let mut p = Position { monitor: Some(monitor), ..*prev };
    if let Some(d) = preset {
        p.dock = d;
        p.horizontal_offset = 0.0;
        return p;
    }
    let r = clamp_into(island, area);
    let cx = r.x + r.w / 2.0;
    let x = match align_for(cx, area.0) {
        HAlign::Left => r.x,
        HAlign::Center => cx,
        HAlign::Right => r.right(),
    };
    let up = r.y + r.h / 2.0 > area.1 * 0.5;
    let y = if up { r.bottom() } else { r.y };
    p.dock = Dock::Custom;
    p.custom = Some([tidy(x), tidy(y)]);
    p
}

/// Whether a press that moved by (`dx`, `dy`) pixels is a drag.
pub fn past_slop(dx: i32, dy: i32) -> bool {
    dx.abs() + dy.abs() > DRAG_SLOP_PX
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: (f32, f32) = (1536.0, 816.0);
    const PILL: (f32, f32) = (250.0, 34.0);

    /// The island's rect in area DIPs for `pos` (what a user sees), via the panel.
    fn on_screen(pos: &Position, size: (f32, f32), dpi: f32, user: f32) -> Rect {
        let (pt, a) = resolve(pos, AREA, user);
        let (ox, oy) = panel_origin((0, 0), pt, &a, dpi, user);
        let sp = space(user);
        let k = dpi * user;
        let x = ox as f32 + a.island_x(sp, size.0) * k;
        let y = oy as f32 + a.island_y(sp, size.1) * k;
        Rect::new(x / dpi, y / dpi, size.0 * user, size.1 * user)
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.75
    }

    #[test]
    fn default_is_the_old_top_centre_panel() {
        // The panel used to be centred on the work area, at its top.
        for (w_px, dpi) in [(1920, 1.25_f32), (2560, 1.5), (1366, 1.0), (3840, 2.0)] {
            let area = (w_px as f32 / dpi, 900.0);
            let (pt, a) = resolve(&Position::default(), area, 1.0);
            assert_eq!(a, Anchor::default());
            let panel_w = (PANEL.0 * dpi).round() as i32;
            let (x, y) = panel_origin((100, 40), pt, &a, dpi, 1.0);
            assert!((x - (100 + (w_px - panel_w) / 2)).abs() <= 1, "{w_px} @ {dpi}: {x}");
            assert_eq!(y, 40);
        }
        // Size does not move a centred panel.
        let (pt, a) = resolve(&Position::default(), AREA, 1.25);
        assert_eq!(panel_origin((0, 0), pt, &a, 1.25, 1.25), panel_origin((0, 0), resolve(&Position::default(), AREA, 1.0).0, &Anchor::default(), 1.25, 1.0));
    }

    #[test]
    fn presets_put_the_island_where_they_say() {
        for (dpi, user) in [(1.0, 1.0), (1.25, 1.25), (1.5, 0.85)] {
            let top = (FLOAT_GAP) * user;
            let p = |dock| Position { dock, ..Default::default() };
            let c = on_screen(&p(Dock::TopCenter), PILL, dpi, user);
            assert!(close(c.x + c.w / 2.0, AREA.0 / 2.0) && close(c.y, top), "{c:?}");
            let l = on_screen(&p(Dock::TopLeft), PILL, dpi, user);
            assert!(close(l.x, EDGE) && close(l.y, top), "{l:?}");
            let r = on_screen(&p(Dock::TopRight), PILL, dpi, user);
            assert!(close(r.right(), AREA.0 - RIGHT_EDGE) && close(r.y, top), "{r:?}");
        }
    }

    #[test]
    fn offsets_move_the_presets() {
        let pos = Position { dock: Dock::TopLeft, top_offset: 20.0, horizontal_offset: 30.0, ..Default::default() };
        let r = on_screen(&pos, PILL, 1.0, 1.0);
        assert!(close(r.x, EDGE + 30.0) && close(r.y, FLOAT_GAP + 20.0), "{r:?}");
        let (_, a) = resolve(&pos, AREA, 1.0);
        assert!(a.top_edge && !a.up, "the panel still hangs from the top edge");
        // A large offset never pushes the anchor off the area.
        let far = Position { horizontal_offset: -300.0, dock: Dock::TopLeft, ..Default::default() };
        assert_eq!(resolve(&far, AREA, 1.0).0 .0, INSET);
    }

    #[test]
    fn custom_spots_pin_the_nearest_edges() {
        let at = |x: f64, y: f64| Position { dock: Dock::Custom, custom: Some([x, y]), ..Default::default() };
        let (_, a) = resolve(&at(100.0, 300.0), AREA, 1.0);
        assert_eq!((a.h, a.up, a.top_edge), (HAlign::Left, false, false));
        let (_, a) = resolve(&at(1400.0, 700.0), AREA, 1.0);
        assert_eq!((a.h, a.up), (HAlign::Right, true));
        assert_eq!(a.gap, BOTTOM_PAD);
        let (pt, a) = resolve(&at(800.0, 99999.0), AREA, 1.0);
        assert_eq!((a.h, pt.1), (HAlign::Center, AREA.1 - INSET));
        // Without a spot, Custom is the default.
        let none = Position { dock: Dock::Custom, ..Default::default() };
        assert_eq!(resolve(&none, AREA, 1.0).1, Anchor::default());
    }

    #[test]
    fn island_rect_in_the_panel_follows_the_anchor() {
        let sp = space(1.0);
        let up = Anchor { h: HAlign::Right, up: true, gap: BOTTOM_PAD, top_edge: false };
        assert_eq!(up.island_x(sp, 250.0), PANEL.0 - 250.0 - RIGHT_PAD);
        // The split bubble fits right of a right aligned island.
        let bubble = crate::split::bubble_rect(Rect::new(up.island_x(sp, 250.0), 0.0, 250.0, 34.0), 1.0);
        assert!(bubble.right() + crate::look::SHADOW.radius as f32 <= sp.0);
        assert_eq!(up.island_y(sp, 34.0), PANEL.1 - BOTTOM_PAD - 34.0);
        // Growing up keeps the bottom edge where it was.
        assert_eq!(up.island_y(sp, 206.0) + 206.0, up.island_y(sp, 34.0) + 34.0);
        // A tall island under a big top offset stays inside the panel.
        let low = Anchor { gap: 100.0, ..Anchor::default() };
        assert_eq!(low.island_y(space(1.25), 206.0), PANEL.1 / 1.25 - 206.0);
    }

    #[test]
    fn snap_catches_canonical_spots_and_edges() {
        let top = preset_top(&Position::default(), 1.0);
        let s = snap(Rect::new(640.0, 18.0, PILL.0, PILL.1), AREA, top, SNAP_DISTANCE);
        assert_eq!(s.preset, Some(Dock::TopCenter));
        assert!(close(s.left, (AREA.0 - PILL.0) / 2.0) && close(s.top, top));
        let s = snap(Rect::new(20.0, 0.0, PILL.0, PILL.1), AREA, top, SNAP_DISTANCE);
        assert_eq!((s.preset, s.left), (Some(Dock::TopLeft), EDGE));
        let s = snap(Rect::new(AREA.0 - PILL.0 - RIGHT_EDGE - 1.0, 25.0, PILL.0, PILL.1), AREA, top, SNAP_DISTANCE);
        assert_eq!(s.preset, Some(Dock::TopRight));
        // An edge alone snaps that axis only.
        let s = snap(Rect::new(5.0, 400.0, PILL.0, PILL.1), AREA, top, SNAP_DISTANCE);
        assert_eq!((s.preset, s.left, s.top), (None, EDGE, 400.0));
        let s = snap(Rect::new(300.0, AREA.1 - 50.0, PILL.0, PILL.1), AREA, top, SNAP_DISTANCE);
        assert_eq!((s.preset, s.top), (None, AREA.1 - PILL.1 - 8.0));
        // Free space: nothing moves.
        let s = snap(Rect::new(420.0, 360.0, PILL.0, PILL.1), AREA, top, SNAP_DISTANCE);
        assert_eq!((s.preset, s.left, s.top), (None, 420.0, 360.0));
        // The top row follows the top offset.
        let off = Position { top_offset: 30.0, ..Default::default() };
        let s = snap(Rect::new(640.0, 40.0, PILL.0, PILL.1), AREA, preset_top(&off, 1.0), SNAP_DISTANCE);
        assert_eq!((s.preset, s.top), (Some(Dock::TopCenter), 36.0));
    }

    #[test]
    fn clamping_keeps_a_drop_on_the_area() {
        let r = clamp_into(Rect::new(-80.0, -30.0, PILL.0, PILL.1), AREA);
        assert_eq!((r.x, r.y), (INSET, 0.0));
        let r = clamp_into(Rect::new(9000.0, 9000.0, PILL.0, PILL.1), AREA);
        assert_eq!((r.right(), r.bottom()), (AREA.0 - INSET - BUBBLE_ROOM, AREA.1 - INSET));
    }

    #[test]
    fn a_drop_comes_back_where_it_was_left() {
        let prev = Position { top_offset: 10.0, horizontal_offset: 40.0, ..Default::default() };
        for (x, y) in [(100.0, 200.0), (700.0, 120.0), (1150.0, 300.0), (90.0, 700.0), (640.0, 600.0), (1150.0, 740.0)] {
            for (dpi, user) in [(1.0, 1.0), (1.5, 1.25)] {
                let size = (PILL.0 * user, PILL.1 * user);
                let dropped = Rect::new(x, y, size.0, size.1);
                let p = drop_at(&prev, dropped, AREA, None, [7, 8]);
                assert_eq!((p.dock, p.monitor, p.top_offset), (Dock::Custom, Some([7, 8]), 10.0));
                // Persisted and loaded again, it lands on the same spot.
                let cfg = dyn_settings::Config { position: p, ..Default::default() };
                let back = dyn_settings::Config::from_json(&cfg.to_json()).position;
                let r = on_screen(&back, PILL, dpi, user);
                assert!(close(r.x, x) && close(r.y, y), "({x}, {y}) @ {dpi}/{user}: {r:?}");
            }
        }
    }

    #[test]
    fn a_drop_on_a_preset_picks_it() {
        let prev = Position { dock: Dock::Custom, custom: Some([5.0, 5.0]), top_offset: 10.0, horizontal_offset: 40.0, ..Default::default() };
        let p = drop_at(&prev, Rect::new(0.0, 0.0, 10.0, 10.0), AREA, Some(Dock::TopRight), [1, 2]);
        assert_eq!((p.dock, p.horizontal_offset, p.top_offset, p.monitor), (Dock::TopRight, 0.0, 10.0, Some([1, 2])));
    }

    #[test]
    fn slop_is_a_manhattan_distance() {
        assert!(!past_slop(3, 2));
        assert!(past_slop(3, 3));
        assert!(past_slop(-6, 0));
    }
}
