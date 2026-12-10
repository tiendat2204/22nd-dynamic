//! Hover reveal of the expanded island's secondary controls (pure, no
//! Windows types): the gear, the unselected tab glyphs and the shelf's Clear
//! pill rest at `timing::REVEAL.idle` and fade up to `REVEAL.shown` over
//! `REVEAL.fade` while the pointer is in their band (Rex pane-header reveal;
//! macOS tracking areas). They stay hittable while dim. Off under High
//! Contrast: everything rests at `shown`.
//!
//! Bands (island DIPs, from `input`'s `pointer_move`):
//! - **tab row**: the top of the island down to just below the tab row
//!   (tabs on the left, gear on the right);
//! - **shelf header**: on the Shelf page, the header row (title on the left,
//!   Clear on the right) with the same slack;
//! - **media header**: on the Media page, the source line with the lyric
//!   nudge at its end (`media::NUDGE`), with the same slack.

use dyn_style::layout::{media, Page, Rect, TAB_ROW};
use dyn_style::timing::REVEAL;

/// How far beyond a band the pointer still reveals it, DIPs (`REVEAL.slack`,
/// shared with macOS).
pub const SLACK: f32 = REVEAL.slack as f32;

/// Which bands hold the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bands {
    pub tab_row: bool,
    pub shelf_header: bool,
    pub media_header: bool,
}

/// The bands under `p` (island DIPs; `None` = the pointer left), for the
/// expanded island whose page area is `pages` (`layout::pages_rect`) showing
/// `page`; `clear` is the shelf's Clear pill (page-local DIPs, the page's
/// origin is just below the tab row).
pub fn bands(p: Option<(f32, f32)>, pages: Rect, page: Page, clear: Rect) -> Bands {
    let Some((_, y)) = p else { return Bands::default() };
    let row_bottom = pages.y + TAB_ROW;
    let header = (row_bottom + clear.y - SLACK, row_bottom + clear.bottom() + SLACK);
    let nudge = (row_bottom + media::NUDGE.y - SLACK, row_bottom + media::NUDGE.bottom() + SLACK);
    Bands {
        tab_row: y < row_bottom + SLACK,
        shelf_header: page == Page::Shelf && y >= header.0 && y < header.1,
        media_header: page == Page::Media && y >= nudge.0 && y < nudge.1,
    }
}

/// The lyric nudge [− value +] (labels drawn at `REVEAL.shown`): shown while
/// revealed or under High Contrast, otherwise hidden — but a set offset keeps
/// its readout showing at the idle ratio, so a shifted track says so (macOS
/// `style_nudge`).
pub fn nudge_opacity(readout: bool, set: bool, revealed: bool, high_contrast: bool) -> f32 {
    if revealed || high_contrast {
        1.0
    } else if readout && set {
        opacity(false, false)
    } else {
        0.0
    }
}

/// Opacity of a secondary control's label, which is drawn at `REVEAL.shown`:
/// the idle ratio, or 1 while revealed or under High Contrast.
pub fn opacity(revealed: bool, high_contrast: bool) -> f32 {
    if revealed || high_contrast {
        1.0
    } else {
        (REVEAL.idle.alpha() / REVEAL.shown.alpha()) as f32
    }
}

/// A tab glyph: the selected one always shows, the others reveal.
pub fn tab_opacity(selected: bool, revealed: bool, high_contrast: bool) -> f32 {
    if selected {
        1.0
    } else {
        opacity(revealed, high_contrast)
    }
}

/// The pin: shown at full strength while pinned (it is the pinned state's
/// indicator); otherwise it reveals like the gear.
pub fn pin_opacity(pinned: bool, revealed: bool, high_contrast: bool) -> f32 {
    if pinned {
        1.0
    } else {
        opacity(revealed, high_contrast)
    }
}

/// The Clear pill: reveals while there is something to clear; with nothing
/// to clear it is already drawn dim (Tertiary) and stays as it is.
pub fn clear_opacity(live: bool, revealed: bool, high_contrast: bool) -> f32 {
    if live {
        opacity(revealed, high_contrast)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::look::Label;

    const PAGES: Rect = Rect::new(0.0, 4.0, 420.0, 206.0);
    const CLEAR: Rect = Rect::new(328.0, 16.0, 74.0, 26.0);

    #[test]
    fn tab_row_band_covers_the_row_and_its_slack() {
        let b = |y: f32| bands(Some((200.0, y)), PAGES, Page::Media, CLEAR);
        assert!(b(0.0).tab_row);
        assert!(b(4.0 + TAB_ROW).tab_row, "just below the row");
        assert!(b(4.0 + TAB_ROW + SLACK - 0.5).tab_row);
        assert!(!b(4.0 + TAB_ROW + SLACK).tab_row);
        assert!(!b(120.0).tab_row);
        assert_eq!(bands(None, PAGES, Page::Media, CLEAR), Bands::default(), "left the island");
    }

    #[test]
    fn shelf_header_band_only_on_the_shelf() {
        let top = 4.0 + TAB_ROW;
        let mid = top + CLEAR.y + CLEAR.h / 2.0;
        assert!(bands(Some((360.0, mid)), PAGES, Page::Shelf, CLEAR).shelf_header);
        assert!(bands(Some((20.0, mid)), PAGES, Page::Shelf, CLEAR).shelf_header, "whole row");
        assert!(!bands(Some((360.0, mid)), PAGES, Page::Media, CLEAR).shelf_header);
        assert!(!bands(Some((360.0, top + CLEAR.bottom() + SLACK)), PAGES, Page::Shelf, CLEAR).shelf_header);
        assert!(bands(Some((360.0, top + CLEAR.y - SLACK)), PAGES, Page::Shelf, CLEAR).shelf_header);
    }

    #[test]
    fn media_header_band_holds_the_nudge_only_on_media() {
        let top = 4.0 + TAB_ROW;
        let mid = top + media::NUDGE.y + media::NUDGE.h / 2.0;
        assert!(bands(Some((360.0, mid)), PAGES, Page::Media, CLEAR).media_header);
        assert!(!bands(Some((360.0, mid)), PAGES, Page::Timer, CLEAR).media_header);
        assert!(!bands(Some((360.0, top + media::NUDGE.bottom() + SLACK)), PAGES, Page::Media, CLEAR).media_header);
    }

    #[test]
    fn nudge_hides_at_rest_but_a_set_offset_keeps_its_readout() {
        assert_eq!(nudge_opacity(false, true, false, false), 0.0);
        assert_eq!(nudge_opacity(true, false, false, false), 0.0);
        assert_eq!(nudge_opacity(true, true, false, false), opacity(false, false));
        assert_eq!(nudge_opacity(false, false, true, false), 1.0);
        assert_eq!(nudge_opacity(false, false, false, true), 1.0);
    }

    #[test]
    fn idle_is_the_reveal_ramp_ratio() {
        let idle = opacity(false, false);
        let want = (Label::Tertiary.alpha() / Label::Primary.alpha()) as f32;
        assert!((idle - want).abs() < 1e-6);
        assert_eq!(opacity(true, false), 1.0);
    }

    #[test]
    fn high_contrast_never_dims() {
        assert_eq!(opacity(false, true), 1.0);
        assert_eq!(tab_opacity(false, false, true), 1.0);
        assert_eq!(clear_opacity(true, false, true), 1.0);
    }

    #[test]
    fn the_pin_stays_visible_while_pinned() {
        assert_eq!(pin_opacity(true, false, false), 1.0);
        assert_eq!(pin_opacity(false, true, false), 1.0);
        assert_eq!(pin_opacity(false, false, false), opacity(false, false));
        assert!(pin_opacity(false, false, false) < 1.0);
    }

    #[test]
    fn selected_tab_and_dead_clear_ignore_reveal() {
        assert_eq!(tab_opacity(true, false, false), 1.0);
        assert!(tab_opacity(false, false, false) < 1.0);
        assert_eq!(tab_opacity(false, true, false), 1.0);
        assert_eq!(clear_opacity(false, false, false), 1.0);
        assert!(clear_opacity(true, false, false) < 1.0);
    }
}
