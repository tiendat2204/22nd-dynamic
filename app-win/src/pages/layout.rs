//! Pure layout and hit-testing of the Shelf and Timer pages.
//!
//! The frames are the macOS ones (`app/src/widgets/{shelf,timer}.rs`, laid out
//! in a 420 × 178 root with a bottom-left origin) flipped to a top-left
//! origin, then laid out top-down for the content heights
//! (`dyn_style::layout::page_height`): the empty shelf's drop zone and the
//! timer page are shorter than 178. All coordinates are DIPs relative to the
//! page's top-left corner, which sits just below the tab row. No Windows
//! types: everything here is unit-tested.

use crate::layout::{page_height, page_heights, Page, PageState, Rect, EXPANDED, TAB_ROW};

/// Gap above the tab row: the pages container's offset in the island
/// (`layout::pages_rect`). The island is only `page_h + TAB_ROW` high, so this
/// pad pushes the page's last `TOP_PAD` DIP below the island's bottom edge:
/// what shows of a page is `page_h - TOP_PAD`.
pub const TOP_PAD: f32 = 4.0;

/// Top-left of the page area inside the island (the island is exactly as wide
/// as the page, so only the top pad and the tab row count).
pub const ORIGIN: (f32, f32) = (0.0, TOP_PAD + TAB_ROW);

/// Island-local DIPs to page-local DIPs.
pub fn to_page(island: (f32, f32)) -> (f32, f32) {
    (island.0 - ORIGIN.0, island.1 - ORIGIN.1)
}

/// Client pixels of the island's hit window to island-local DIPs.
pub fn px_to_dips(px: (i32, i32), scale: f32) -> (f32, f32) {
    let k = if scale > 0.0 { scale } else { 1.0 };
    (px.0 as f32 / k, px.1 as f32 / k)
}

pub fn contains(r: Rect, p: (f32, f32)) -> bool {
    p.0 >= r.x && p.0 < r.right() && p.1 >= r.y && p.1 < r.bottom()
}

/// Height of the Shelf / Timer page (without the tab row) holding
/// `shelf_count` items: the island's expanded height follows it.
pub fn page_h(page: Page, shelf_count: usize) -> f32 {
    page_height(page, PageState { has_media: true, lyrics: false, shelf_count, translation: false, battery: false, picker: None, quota_rows: 0, dev_rows: [0; 4] })
}

/// The page area is 420 wide and `page_h` high.
pub fn inside_page(p: (f32, f32), page_h: f32) -> bool {
    contains(Rect::new(0.0, 0.0, EXPANDED.0, page_h), p)
}

/// Did the shelf go from empty to holding items or back (its page height
/// changes, so the expanded island must be re-sized)?
pub fn emptiness_flipped(before: usize, after: usize) -> bool {
    (before == 0) != (after == 0)
}

// ------------------------------------------------------------------ shelf

pub mod shelf {
    use super::{contains, page_heights, Rect};

    pub const HEADER_GLYPH: Rect = Rect::new(22.0, 20.0, 20.0, 18.0);
    /// The item count ("8 items") after the tray glyph: the tab already says
    /// "Shelf", so the header carries no title of its own.
    pub const COUNT: Rect = Rect::new(46.0, 20.0, 200.0, 18.0);
    /// "Clear" pill, right end of the header.
    pub const CLEAR: Rect = Rect::new(328.0, 16.0, 74.0, 26.0);
    /// Dashed drop zone over the tile row (shown while a drag hovers a full
    /// shelf).
    pub const ZONE: Rect = Rect::new(18.0, 52.0, 384.0, 112.0);
    /// Space under the zone / tile row to the page's bottom edge.
    pub const BOTTOM: f32 = 14.0;
    /// The drop zone of the empty shelf, on its shorter page
    /// (`page_heights::SHELF_EMPTY`): the empty shelf has no header, so the
    /// zone takes the whole page, `BOTTOM` clear of the tab row too.
    pub const ZONE_EMPTY: Rect = Rect::new(ZONE.x, BOTTOM, ZONE.w, page_heights::SHELF_EMPTY - 2.0 * BOTTOM);
    /// Concentric with the island's corners (radius 42, inset 18).
    pub const ZONE_RADIUS: f32 = 24.0;
    /// The tile row (clipped; scrolls sideways).
    pub const ROW: Rect = Rect::new(12.0, 52.0, 396.0, 112.0);
    pub const TILE_W: f32 = 80.0;
    pub const TILE_H: f32 = 104.0;
    pub const TILE_GAP: f32 = 4.0;
    pub const TILE_INSET: f32 = 6.0;
    pub const TILE_RADIUS: f32 = 16.0;
    /// Inside a tile.
    pub const ICON: Rect = Rect::new(16.0, 16.0, 48.0, 48.0);
    pub const NAME: Rect = Rect::new(4.0, 74.0, 72.0, 16.0);
    pub const REMOVE: Rect = Rect::new(58.0, 2.0, 20.0, 20.0);
    /// Empty state: glyph, 4 gap, hint, 2 gap, its second line (muted),
    /// centred in `ZONE_EMPTY` (macOS `EMPTY_GLYPH` / `EMPTY_HINT` / `EMPTY_SUB`).
    const EMPTY_BLOCK: f32 = 34.0 + 4.0 + 18.0 + 2.0 + 14.0;
    pub const EMPTY_GLYPH: Rect = Rect::new(18.0, ZONE_EMPTY.y + (ZONE_EMPTY.h - EMPTY_BLOCK) / 2.0, 384.0, 34.0);
    pub const EMPTY_HINT: Rect = Rect::new(18.0, EMPTY_GLYPH.y + 34.0 + 4.0, 384.0, 18.0);
    pub const EMPTY_SUB: Rect = Rect::new(18.0, EMPTY_HINT.y + 18.0 + 2.0, 384.0, 14.0);

    /// The drop zone for `n` items: the short one of the empty page, else
    /// over the tile row.
    pub fn zone(n: usize) -> Rect {
        if n == 0 {
            ZONE_EMPTY
        } else {
            ZONE
        }
    }

    /// Opacity of a tile the row's edge cuts (Rex fades trailing content
    /// instead of cutting it hard).
    pub const CUT_OPACITY: f32 = 0.3;
    /// The "+3" pill over the trailing edge while tiles hide past it.
    pub const MORE_H: f32 = 24.0;
    const MORE_MARGIN: f32 = 10.0;

    /// Tile `i` of `n` is not wholly inside the row scrolled by `scroll`.
    pub fn is_cut(i: usize, n: usize, scroll: f32) -> bool {
        let t = tile_in_strip(i, n);
        t.x < scroll - 0.5 || t.right() > scroll + ROW.w + 0.5
    }

    /// Tiles past the row's trailing edge (cut or wholly hidden).
    pub fn hidden_after(n: usize, scroll: f32) -> usize {
        (0..n).filter(|&i| tile_in_strip(i, n).right() > scroll + ROW.w + 0.5).count()
    }

    /// The "+N" pill, `w` wide, at the row's trailing end, centred on the
    /// tiles' icons.
    pub fn more(w: f32) -> Rect {
        let icon_mid = ROW.y + (ROW.h - TILE_H) / 2.0 + ICON.y + ICON.h / 2.0;
        Rect::new(ROW.right() - MORE_MARGIN - w, icon_mid - MORE_H / 2.0, w, MORE_H)
    }

    /// Width of the scrolling strip for `n` tiles (at least the row).
    pub fn strip_width(n: usize) -> f32 {
        (TILE_INSET * 2.0 + n as f32 * (TILE_W + TILE_GAP) - TILE_GAP).max(ROW.w)
    }

    /// How far the strip can scroll.
    pub fn max_scroll(n: usize) -> f32 {
        (strip_width(n) - ROW.w).max(0.0)
    }

    /// A short row is centred in the strip; a long one starts at the inset.
    pub fn first_x(n: usize) -> f32 {
        let used = n as f32 * (TILE_W + TILE_GAP) - TILE_GAP;
        if used < ROW.w - 2.0 * TILE_INSET {
            (ROW.w - used) / 2.0
        } else {
            TILE_INSET
        }
    }

    /// Tile `i` of `n` in strip coordinates.
    pub fn tile_in_strip(i: usize, n: usize) -> Rect {
        Rect::new(first_x(n) + i as f32 * (TILE_W + TILE_GAP), (ROW.h - TILE_H) / 2.0, TILE_W, TILE_H)
    }

    /// Tile `i` of `n` in page coordinates, with the strip scrolled by `scroll`.
    pub fn tile(i: usize, n: usize, scroll: f32) -> Rect {
        let t = tile_in_strip(i, n);
        Rect::new(ROW.x + t.x - scroll, ROW.y + t.y, t.w, t.h)
    }

    /// The tile under `p` (page coordinates), if any. Gaps and the area
    /// outside the row hit nothing.
    pub fn tile_at(p: (f32, f32), n: usize, scroll: f32) -> Option<usize> {
        if !contains(ROW, p) {
            return None;
        }
        (0..n).find(|&i| contains(tile(i, n, scroll), p))
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Hit {
        Clear,
        /// The "+N" pill: scroll on to the hidden tiles.
        More,
        /// The × on a hovered tile.
        Remove(usize),
        Tile(usize),
    }

    /// What `p` (page coordinates) is over. The × of a tile only exists while
    /// the pointer is over that tile, so it needs no hover state here.
    pub fn hit(p: (f32, f32), n: usize, scroll: f32, more_w: f32) -> Option<Hit> {
        if n > 0 && contains(CLEAR, p) {
            return Some(Hit::Clear);
        }
        if hidden_after(n, scroll) > 0 && contains(more(more_w), p) {
            return Some(Hit::More);
        }
        let i = tile_at(p, n, scroll)?;
        let t = tile(i, n, scroll);
        let remove = Rect::new(t.x + REMOVE.x, t.y + REMOVE.y, REMOVE.w, REMOVE.h);
        Some(if contains(remove, p) { Hit::Remove(i) } else { Hit::Tile(i) })
    }

    /// Scroll offset after `delta` DIPs, clamped to the strip.
    pub fn scrolled(scroll: f32, delta: f32, n: usize) -> f32 {
        (scroll + delta).clamp(0.0, max_scroll(n))
    }

    /// Scroll that keeps `i` fully inside the row (after adding / removing).
    pub fn scroll_to_show(i: usize, n: usize, scroll: f32) -> f32 {
        let t = tile_in_strip(i, n);
        let s = if t.x < scroll + TILE_INSET {
            t.x - TILE_INSET
        } else if t.right() > scroll + ROW.w - TILE_INSET {
            t.right() - ROW.w + TILE_INSET
        } else {
            scroll
        };
        s.clamp(0.0, max_scroll(n))
    }
}

// ------------------------------------------------------------------ timer

pub mod timer {
    use super::{contains, page_heights, Rect};

    /// Ring top: the 128 DIP ring centred in the page that shows,
    /// `page_heights::TIMER` minus the island's `TOP_PAD` (152): 12 above and
    /// below, like macOS (`RING_TOP`). Centring it in the full 156 left it 14
    /// under the tab row and 10 above the island's edge. Everything else keeps
    /// its macOS distance to the ring (whose macOS top was 25 in the 178 root).
    pub const RING_Y: f32 = (page_heights::TIMER - super::TOP_PAD - 128.0) / 2.0;
    /// Progress ring (128 DIP square, 8 DIP stroke).
    pub const RING: Rect = Rect::new(26.0, RING_Y, 128.0, 128.0);
    pub const RING_WIDTH: f32 = 8.0;
    /// Start / pause button, a 64 DIP disc in the middle of the ring.
    pub const TOGGLE: Rect = Rect::new(58.0, RING_Y + 32.0, 64.0, 64.0);
    pub const STATUS: Rect = Rect::new(178.0, RING_Y - 2.0, 200.0, 15.0);
    pub const DIGITS: Rect = Rect::new(174.0, RING_Y + 17.0, 186.0, 62.0);
    pub const RESET: Rect = Rect::new(366.0, RING_Y + 31.0, 32.0, 32.0);
    /// Equal capsules on an 8 DIP gap (`dyn_style::focus`, as macOS).
    pub const CHIP_W: f32 = dyn_style::focus::CHIP_W;
    pub const CHIP_H: f32 = dyn_style::focus::CHIP_H;
    pub const CHIP_GAP: f32 = dyn_style::focus::CHIP_GAP;
    pub const CHIPS_X: f32 = dyn_style::focus::CHIPS_X;
    pub const CHIPS_Y: f32 = RING_Y + 95.0;
    /// While a run counts down the chips hide and the status / digits /
    /// reset column moves down this far, centring it on the ring.
    pub const RUN_SHIFT: f32 = 24.0;

    /// The reset button, moved down while running.
    pub fn reset(running: bool) -> Rect {
        if running {
            Rect::new(RESET.x, RESET.y + RUN_SHIFT, RESET.w, RESET.h)
        } else {
            RESET
        }
    }

    /// Preset chip `i` (0..4).
    pub fn chip(i: usize) -> Rect {
        Rect::new(CHIPS_X + i as f32 * (CHIP_W + CHIP_GAP), CHIPS_Y, CHIP_W, CHIP_H)
    }

    /// The "custom length" chip after the presets, as wide as they are,
    /// ending at the right margin.
    pub fn custom_chip(presets: usize) -> Rect {
        Rect::new(dyn_style::focus::chip_x(presets), CHIPS_Y, CHIP_W, CHIP_H)
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Hit {
        Toggle,
        Reset,
        Preset(usize),
        Custom,
    }

    /// What `p` (page coordinates) is over, for `presets` preset chips
    /// (hidden, so never hit, while `running`).
    pub fn hit(p: (f32, f32), presets: usize, running: bool) -> Option<Hit> {
        // The toggle is a disc: its corners belong to the ring beneath.
        let c = (TOGGLE.x + TOGGLE.w / 2.0, TOGGLE.y + TOGGLE.h / 2.0);
        if (p.0 - c.0).hypot(p.1 - c.1) <= TOGGLE.w / 2.0 {
            return Some(Hit::Toggle);
        }
        let reset = reset(running);
        if (p.0 - (reset.x + reset.w / 2.0)).hypot(p.1 - (reset.y + reset.h / 2.0)) <= reset.w / 2.0 {
            return Some(Hit::Reset);
        }
        if running {
            return None;
        }
        if let Some(i) = (0..presets).find(|&i| contains(chip(i), p)) {
            return Some(Hit::Preset(i));
        }
        contains(custom_chip(presets), p).then_some(Hit::Custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sits_below_the_tab_row() {
        assert_eq!(ORIGIN, (0.0, 32.0));
        assert_eq!(to_page((10.0, 40.0)), (10.0, 8.0));
        assert_eq!(px_to_dips((150, 75), 1.5), (100.0, 50.0));
        assert_eq!(px_to_dips((150, 75), 0.0), (150.0, 75.0));
        assert!(inside_page((0.0, 0.0), 178.0));
        assert!(inside_page((419.9, 177.9), 178.0));
        assert!(!inside_page((420.0, 10.0), 178.0));
        assert!(!inside_page((10.0, -0.1), 178.0));
        // A shorter page ends at its own height.
        assert!(inside_page((10.0, 149.9), 150.0));
        assert!(!inside_page((10.0, 150.0), 150.0));
    }

    #[test]
    fn page_heights_follow_the_shelf_and_the_timer() {
        assert_eq!(page_h(Page::Shelf, 0), page_heights::SHELF_EMPTY);
        assert_eq!(page_h(Page::Shelf, 1), page_heights::SHELF);
        assert_eq!(page_h(Page::Shelf, 30), page_heights::SHELF);
        assert_eq!(page_h(Page::Timer, 0), page_heights::TIMER);
        assert_eq!(page_h(Page::Timer, 5), page_heights::TIMER);
        assert!(emptiness_flipped(0, 1));
        assert!(emptiness_flipped(3, 0));
        assert!(!emptiness_flipped(2, 5));
        assert!(!emptiness_flipped(0, 0));
    }

    /// Nothing a page draws or hit-tests may hang below its (shorter) height.
    #[test]
    fn pages_fit_their_content_heights() {
        let empty = page_heights::SHELF_EMPTY;
        let full = page_heights::SHELF;
        for r in [shelf::ZONE_EMPTY, shelf::EMPTY_GLYPH, shelf::EMPTY_HINT, shelf::EMPTY_SUB, shelf::CLEAR, shelf::HEADER_GLYPH, shelf::more(40.0)] {
            assert!(r.bottom() <= empty - shelf::BOTTOM, "{r:?} below the empty shelf");
        }
        assert_eq!(shelf::ZONE_EMPTY.bottom(), empty - shelf::BOTTOM);
        assert_eq!(shelf::ZONE.bottom(), full - shelf::BOTTOM);
        assert_eq!(shelf::ROW.bottom(), full - shelf::BOTTOM);
        assert_eq!(shelf::zone(0), shelf::ZONE_EMPTY);
        assert_eq!(shelf::zone(2), shelf::ZONE);
        // The empty glyph + hint sit centred in the short zone.
        let z = shelf::ZONE_EMPTY;
        let above = shelf::EMPTY_GLYPH.y - z.y;
        let below = z.bottom() - shelf::EMPTY_SUB.bottom();
        assert!((above - below).abs() < 0.01, "{above} vs {below}");
        assert!(shelf::EMPTY_HINT.y >= shelf::EMPTY_GLYPH.bottom());

        let h = shown_h(Page::Timer);
        for r in [timer::RING, timer::TOGGLE, timer::STATUS, timer::DIGITS, timer::RESET, timer::chip(0), timer::custom_chip(4), timer::reset(true)] {
            assert!(r.y >= 0.0 && r.bottom() <= h, "{r:?} outside the timer page");
        }
        // Running, the digits column centres on the ring.
        let top = timer::STATUS.y + timer::RUN_SHIFT;
        let bottom = timer::DIGITS.bottom() + timer::RUN_SHIFT;
        let ring_mid = timer::RING.y + timer::RING.h / 2.0;
        assert!(((top + bottom) / 2.0 - ring_mid).abs() <= 2.0, "{top}..{bottom} vs {ring_mid}");
    }

    /// What the expanded island shows of `page` (Timer, no shelf items): its
    /// real height (`size_for`, page + tab row) minus the top pad and the tab
    /// row above the page area. The 4 DIP top pad hangs the page's last 4 DIP
    /// below the island's edge, so this is `page_h - 4`, not `page_h`.
    fn shown_h(page: Page) -> f32 {
        use crate::layout::{size_for, Mode, SizeInput};
        let state = PageState { has_media: true, lyrics: false, shelf_count: 0, translation: false, battery: false, picker: None, quota_rows: 0, dev_rows: [0; 4] };
        let island = size_for(Mode::Expanded, &SizeInput { page, page_state: Some(state), ..SizeInput::default() });
        island.1 - ORIGIN.1
    }

    /// R3-4a: the 128 DIP ring has the same space under the tab row as above
    /// the island's bottom edge (measured on screen: 14.4 above, 10.4 below
    /// when it was centred in the 156 DIP page that the top pad cuts to 152).
    #[test]
    fn timer_ring_is_centred_in_the_page_that_shows() {
        let shown = shown_h(Page::Timer);
        assert_eq!(shown, page_heights::TIMER - TOP_PAD);
        let above = timer::RING.y;
        let below = shown - timer::RING.bottom();
        assert_eq!(above, below, "ring margins {above} above, {below} below");
        // macOS `RING_TOP`: both apps centre it in the same 152 DIP.
        assert_eq!(above, 12.0);
        // The top pad is the pages container's offset in the island.
        assert_eq!(TOP_PAD, crate::layout::pages_rect((EXPANDED.0, shown), false).y);
        assert_eq!(ORIGIN.1, TOP_PAD + TAB_ROW);
        // The right column keeps the macOS offsets from the page top.
        assert_eq!(
            (timer::STATUS.y, timer::DIGITS.y, timer::RESET.y, timer::CHIPS_Y),
            (10.0, 29.0, 43.0, 107.0)
        );
    }

    /// The System Monitor rows sit inside what shows of their page, with the
    /// same room under the last bar as above the first row (the page's top pad
    /// cuts the bottom 4 DIP).
    #[test]
    fn system_rows_fit_what_shows_of_their_page() {
        use crate::layout::{size_for, system, Mode, SizeInput};
        for (rows, battery) in [(2, false), (3, true)] {
            let state = PageState { has_media: false, lyrics: false, shelf_count: 0, translation: false, battery, picker: None, quota_rows: 0, dev_rows: [0; 4] };
            let island = size_for(Mode::Expanded, &SizeInput { page: Page::System, page_state: Some(state), ..SizeInput::default() });
            let shown = island.1 - ORIGIN.1;
            let last = system::bar(rows - 1);
            assert!(last.bottom() < shown, "{rows} rows: the last bar ends at {} of {shown}", last.bottom());
            let below = shown - last.bottom();
            assert!((below - system::TOP).abs() <= 4.0, "{rows} rows: {below} below, {} above", system::TOP);
        }
    }

    // ---- shelf

    #[test]
    fn macos_frames_flipped() {
        // macOS (bottom-left, 178 high): zone (18, 14, 384, 112) → top 52.
        assert_eq!(shelf::ZONE, Rect::new(18.0, 178.0 - 14.0 - 112.0, 384.0, 112.0));
        assert_eq!(shelf::CLEAR.y, 178.0 - 136.0 - 26.0);
        assert_eq!(shelf::ROW.y, shelf::ZONE.y);
        // Timer: the macOS frames (ring top 25 in the 178 root; chips y 30 →
        // top 120; reset y 90 → top 56; …) keep their distance to the ring,
        // which moved up to the shorter page's centre.
        let lift = 25.0 - timer::RING.y;
        assert_eq!(timer::CHIPS_Y, 178.0 - 30.0 - 28.0 - lift);
        assert_eq!(timer::RESET.y, 178.0 - 90.0 - 32.0 - lift);
        assert_eq!(timer::DIGITS.y, 178.0 - 74.0 - 62.0 - lift);
        assert_eq!(timer::STATUS.y, 178.0 - 140.0 - 15.0 - lift);
        // The toggle is centred on the ring.
        assert_eq!(timer::TOGGLE.x + 32.0, timer::RING.x + 64.0);
        assert_eq!(timer::TOGGLE.y + 32.0, timer::RING.y + 64.0);
    }

    #[test]
    fn strip_and_scroll_limits() {
        // A few tiles fit in the row: no scrolling.
        assert_eq!(shelf::strip_width(0), 396.0);
        assert_eq!(shelf::max_scroll(4), 0.0);
        // 24 tiles: 12 + 24 · 84 − 4 = 2024.
        assert_eq!(shelf::strip_width(24), 2024.0);
        assert_eq!(shelf::max_scroll(24), 2024.0 - 396.0);
        assert_eq!(shelf::scrolled(0.0, -50.0, 24), 0.0);
        assert_eq!(shelf::scrolled(0.0, 100.0, 24), 100.0);
        assert_eq!(shelf::scrolled(1600.0, 100.0, 24), 2024.0 - 396.0);
        assert_eq!(shelf::scrolled(5.0, 100.0, 3), 0.0);
    }

    #[test]
    fn short_rows_are_centred_and_long_ones_start_at_the_inset() {
        // One tile: centred in the 396 row.
        assert_eq!(shelf::first_x(1), (396.0 - 80.0) / 2.0);
        // Four tiles (332 wide) still centred; five (416) overflow → inset.
        assert_eq!(shelf::first_x(4), (396.0 - 332.0) / 2.0);
        assert_eq!(shelf::first_x(5), shelf::TILE_INSET);
        let t = shelf::tile(0, 24, 0.0);
        assert_eq!((t.x, t.y, t.w, t.h), (12.0 + 6.0, 52.0 + 4.0, 80.0, 104.0));
        // Scrolling moves tiles left.
        assert_eq!(shelf::tile(0, 24, 50.0).x, t.x - 50.0);
        // Tiles are spaced by width + gap.
        assert_eq!(shelf::tile(1, 24, 0.0).x - t.x, 84.0);
    }

    #[test]
    fn tile_hit_testing() {
        let n = 3;
        let t1 = shelf::tile(1, n, 0.0);
        // Middle of the icon.
        assert_eq!(shelf::hit((t1.x + 40.0, t1.y + 40.0), n, 0.0, 40.0), Some(shelf::Hit::Tile(1)));
        // The × corner of the same tile.
        assert_eq!(shelf::hit((t1.x + 68.0, t1.y + 10.0), n, 0.0, 40.0), Some(shelf::Hit::Remove(1)));
        // The gap between two tiles hits nothing.
        let gap = (t1.right() + 2.0, t1.y + 40.0);
        assert_eq!(shelf::hit(gap, n, 0.0, 40.0), None);
        // Above the row (header) and below it.
        assert_eq!(shelf::hit((t1.x + 40.0, shelf::ROW.y - 1.0), n, 0.0, 40.0), None);
        assert_eq!(shelf::hit((t1.x + 40.0, shelf::ROW.bottom() + 1.0), n, 0.0, 40.0), None);
        // Scrolled-away tiles are not hit outside the row.
        let t0 = shelf::tile(0, 24, 100.0);
        assert!(t0.right() < shelf::ROW.x + 80.0);
        assert_eq!(shelf::tile_at((shelf::ROW.x + 2.0, t0.y + 20.0), 24, 100.0), Some(1));
    }

    #[test]
    fn clear_button_only_with_items() {
        let p = (shelf::CLEAR.x + 5.0, shelf::CLEAR.y + 5.0);
        assert_eq!(shelf::hit(p, 2, 0.0, 40.0), Some(shelf::Hit::Clear));
        assert_eq!(shelf::hit(p, 0, 0.0, 40.0), None);
    }

    #[test]
    fn cut_tiles_fade_and_a_pill_counts_the_hidden_ones() {
        // 8 tiles: 4 whole ones, the 5th cut by the edge, 3 more past it.
        assert_eq!(shelf::hidden_after(8, 0.0), 4);
        assert!(!shelf::is_cut(3, 8, 0.0));
        assert!(shelf::is_cut(4, 8, 0.0));
        assert!(shelf::is_cut(7, 8, 0.0));
        // Few tiles: nothing hidden.
        assert_eq!(shelf::hidden_after(4, 0.0), 0);
        assert!(!shelf::is_cut(0, 4, 0.0));
        // Scrolled to the end: nothing after, the first ones cut at the lead.
        let end = shelf::max_scroll(8);
        assert_eq!(shelf::hidden_after(8, end), 0);
        assert!(shelf::is_cut(0, 8, end));
        // The pill takes its click only while tiles hide.
        let m = shelf::more(40.0);
        assert!(m.right() <= shelf::ROW.right() && m.y >= shelf::ROW.y && m.bottom() <= shelf::ROW.bottom());
        let p = (m.x + 5.0, m.y + 5.0);
        assert_eq!(shelf::hit(p, 8, 0.0, 40.0), Some(shelf::Hit::More));
        assert_ne!(shelf::hit(p, 8, end, 40.0), Some(shelf::Hit::More));
    }

    #[test]
    fn scroll_to_show_keeps_a_tile_in_view() {
        let n = 24;
        assert_eq!(shelf::scroll_to_show(0, n, 0.0), 0.0);
        // A tile far to the right scrolls its right edge into view.
        let s = shelf::scroll_to_show(10, n, 0.0);
        let t = shelf::tile_in_strip(10, n);
        assert!(t.right() <= s + shelf::ROW.w);
        assert!(t.x >= s);
        // Already visible: unchanged.
        assert_eq!(shelf::scroll_to_show(10, n, s), s);
        // Never past the ends.
        assert_eq!(shelf::scroll_to_show(23, n, 0.0), shelf::max_scroll(n));
    }

    // ---- timer

    #[test]
    fn chip_geometry() {
        // Five equal 38 DIP capsules on an 8 DIP gap (`dyn_style::focus`).
        assert_eq!(timer::chip(0), Rect::new(176.0, timer::CHIPS_Y, 38.0, 28.0));
        assert_eq!(timer::chip(3).x, 176.0 + 3.0 * 46.0);
        // The custom chip is as wide as the presets, ending at the 22 DIP margin.
        let c = timer::custom_chip(4);
        assert_eq!(c.x, 360.0);
        assert_eq!(c.w, timer::CHIP_W);
        assert_eq!(c.right(), 420.0 - 22.0);
        // It lines up under the reset button's right edge.
        assert_eq!(c.right(), timer::RESET.right());
    }

    #[test]
    fn timer_hit_testing() {
        use timer::Hit;
        let centre = (timer::TOGGLE.x + 32.0, timer::TOGGLE.y + 32.0);
        assert_eq!(timer::hit(centre, 4, false), Some(Hit::Toggle));
        // The toggle's bounding-box corner is outside the disc.
        assert_eq!(timer::hit((timer::TOGGLE.x + 1.0, timer::TOGGLE.y + 1.0), 4, false), None);
        assert_eq!(timer::hit((timer::RESET.x + 16.0, timer::RESET.y + 16.0), 4, false), Some(Hit::Reset));
        for i in 0..4 {
            let c = timer::chip(i);
            assert_eq!(timer::hit((c.x + 20.0, c.y + 14.0), 4, false), Some(Hit::Preset(i)));
        }
        // The gap between chips.
        assert_eq!(timer::hit((timer::chip(0).right() + 3.0, timer::CHIPS_Y + 14.0), 4, false), None);
        let c = timer::custom_chip(4);
        assert_eq!(timer::hit((c.x + 5.0, c.y + 5.0), 4, false), Some(Hit::Custom));
        // Running: the chips are gone and the reset button moved down.
        assert_eq!(timer::hit((c.x + 5.0, c.y + 5.0), 4, true), None);
        assert_eq!(timer::hit((timer::chip(0).x + 20.0, timer::CHIPS_Y + 14.0), 4, true), None);
        let r = timer::reset(true);
        assert_eq!(timer::hit((r.x + 16.0, r.y + 16.0), 4, true), Some(Hit::Reset));
        assert_eq!(timer::hit(centre, 4, true), Some(Hit::Toggle));
        // The ring itself and empty space hit nothing.
        assert_eq!(timer::hit((timer::RING.x + 4.0, timer::RING.y + 64.0), 4, false), None);
        assert_eq!(timer::hit((300.0, 100.0), 4, false), None);
    }
}
