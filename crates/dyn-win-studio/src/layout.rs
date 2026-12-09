//! Pure layout math of the Studio window (no Win32, so it is unit-tested everywhere).
//!
//! Everything is in DIPs (1/96 inch) at the interface and pixels at the output; the
//! window code feeds the actual pane width and DPI in and moves controls with what
//! comes out. The rules, in one place:
//!
//! * the cards are at most [`MAX_CARD_W`] wide and centred in the pane;
//! * a row's text column never gets narrower than [`MIN_TEXT_W`] while the window is at
//!   least [`MIN_W`] wide: the slider (the only elastic control) shrinks instead.

/// Width of the glass navigation strip.
pub const SIDEBAR_W: i32 = 208;
/// Default client width of the window.
pub const WIN_W: i32 = 800;
/// Narrowest client width the user can drag the window to. At this width a slider row
/// still has a [`MIN_TEXT_W`] text column and a slider of at least [`SLIDER_MIN`].
pub const MIN_W: i32 = 740;

/// Space between the pane edge and a card (minimum; wide panes centre the card).
pub const MARGIN: i32 = 28;
pub const MIN_CARD_W: i32 = 300;
pub const MAX_CARD_W: i32 = 720;
/// Inner padding of a card.
pub const PAD: i32 = 16;
/// Gap between a row's text column and its control.
pub const CTL_GAP: i32 = 20;
/// The text column of a row is at least this wide (titles do not ellipsize, descriptions
/// wrap in a readable measure) at the minimum window width.
pub const MIN_TEXT_W: i32 = 220;

/// The slider is [`SLIDER_MAX`] wide when there is room, down to [`SLIDER_MIN`].
pub const SLIDER_MAX: i32 = 150;
pub const SLIDER_MIN: i32 = 80;
/// Width of the value read-out right of a slider, and the gap before it.
pub const VALUE_W: i32 = 72;
pub const VALUE_GAP: i32 = 8;

/// Scale a 96-dpi value to `dpi`, rounding.
pub fn scale(v: i32, dpi: u32) -> i32 {
    ((i64::from(v) * i64::from(dpi) + if v >= 0 { 48 } else { -48 }) / 96) as i32
}

/// Integer rectangle (x, y, width, height).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> RectI {
        RectI { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn offset(self, dx: i32, dy: i32) -> RectI {
        RectI { x: self.x + dx, y: self.y + dy, ..self }
    }

    /// Whether the point is inside (right and bottom edges excluded).
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

#[cfg(windows)]
impl RectI {
    pub fn to_rect(self) -> windows::Win32::Foundation::RECT {
        windows::Win32::Foundation::RECT { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

/// `(x, width)` in pixels of the cards in a pane whose layout width is `layout_w` px
/// (the pane width minus the scroll bar): capped at [`MAX_CARD_W`] and centred.
pub fn card_span(layout_w: i32, dpi: u32) -> (i32, i32) {
    let w = (layout_w - 2 * scale(MARGIN, dpi)).clamp(scale(MIN_CARD_W, dpi), scale(MAX_CARD_W, dpi));
    (((layout_w - w) / 2).max(0), w)
}

/// Pixels a row's control cluster may take so that its text column keeps `text_need`
/// pixels of width (usually [`min_text_px`]).
pub fn cluster_budget(card_w: i32, dpi: u32, text_need: i32) -> i32 {
    (card_w - 2 * scale(PAD, dpi) - scale(CTL_GAP, dpi) - text_need).max(0)
}

/// [`MIN_TEXT_W`] in pixels.
pub fn min_text_px(dpi: u32) -> i32 {
    scale(MIN_TEXT_W, dpi)
}

/// Width of a row's text column next to a control cluster of `cluster_w` px
/// (`0` = the row has no control).
pub fn text_width(card_w: i32, dpi: u32, cluster_w: i32) -> i32 {
    let gap = if cluster_w > 0 { cluster_w + scale(CTL_GAP, dpi) } else { 0 };
    (card_w - 2 * scale(PAD, dpi) - gap).max(scale(40, dpi))
}

/// The slider + value read-out cluster for a `budget` (from [`cluster_budget`]):
/// `(cluster_w, slider_w, value_w)` in pixels. The slider takes what is left, between
/// [`SLIDER_MIN`] and [`SLIDER_MAX`]; below that minimum it shrinks further rather than
/// squeezing the text.
pub fn slider_cluster(budget: i32, dpi: u32) -> (i32, i32, i32) {
    let (value_w, gap) = (scale(VALUE_W, dpi), scale(VALUE_GAP, dpi));
    let slider = (budget - gap - value_w).clamp(scale(SLIDER_MIN, dpi), scale(SLIDER_MAX, dpi));
    let slider = slider.min((budget - gap - value_w).max(scale(40, dpi)));
    (slider + gap + value_w, slider, value_w)
}

/// A control that wants `natural` px but may not exceed `budget` px.
pub fn fit_cluster(natural: i32, budget: i32, dpi: u32) -> i32 {
    natural.min(budget.max(scale(60, dpi)))
}

/// Dot size and gap (px) of an `n`-dot swatch strip laid into `width` px, given the
/// nominal `dot` and `gap`: unchanged when it fits, shrunk proportionally when not.
pub fn swatch_metrics(width: i32, n: i32, dot: i32, gap: i32) -> (i32, i32) {
    let natural = n * dot + (n - 1) * gap;
    if width >= natural || natural <= 0 {
        return (dot, gap);
    }
    let k = |v: i32| ((i64::from(v) * i64::from(width.max(1))) / i64::from(natural)) as i32;
    (k(dot).max(1), k(gap))
}

/// Where focus goes when the focused control (index `cur` in tab order) disables itself:
/// the next tab stop, or, when the next one wrapped around to the start of the page,
/// the previous one (so the view does not jump); `None` = the navigation list.
pub fn pick_focus_target(cur: usize, next: Option<usize>, prev: Option<usize>) -> Option<usize> {
    next.filter(|n| *n > cur).or(prev.filter(|p| *p < cur))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DPIS: [u32; 6] = [96, 120, 144, 168, 192, 288];
    /// Nominal width of the pane's vertical scroll bar (the real one comes from the system).
    const SCROLLBAR_W: i32 = 17;

    /// Pane layout width (pane minus scroll bar) of a window `client_w` DIPs wide.
    fn layout_w(client_w: i32, dpi: u32) -> i32 {
        scale(client_w - SIDEBAR_W, dpi) - scale(SCROLLBAR_W, dpi)
    }

    /// Text column of a slider row at `client_w` DIPs.
    fn slider_row(client_w: i32, dpi: u32) -> (i32, i32, i32) {
        let (_, card_w) = card_span(layout_w(client_w, dpi), dpi);
        let (cw, slider, _) = slider_cluster(cluster_budget(card_w, dpi, min_text_px(dpi)), dpi);
        (text_width(card_w, dpi, cw), slider, card_w)
    }

    #[test]
    fn scale_rounds_to_nearest() {
        assert_eq!(scale(10, 96), 10);
        assert_eq!(scale(10, 120), 13); // 12.5 rounds up
        assert_eq!(scale(16, 144), 24);
        assert_eq!(scale(-10, 120), -13);
    }

    #[test]
    fn slider_text_column_is_wide_enough_at_the_minimum_width() {
        for dpi in DPIS {
            let (text, slider, _) = slider_row(MIN_W, dpi);
            assert!(text >= scale(MIN_TEXT_W, dpi), "dpi {dpi}: text column {text}px < {}px", scale(MIN_TEXT_W, dpi));
            assert!(slider >= scale(SLIDER_MIN, dpi), "dpi {dpi}: slider {slider}px collapsed");
        }
    }

    #[test]
    fn the_old_minimum_width_starved_the_text_column() {
        // Regression: at a 620 DIP window the 150+8+76 DIP cluster left ~53 DIP for text.
        let (_, card_w) = card_span(layout_w(620, 96), 96);
        let text = text_width(card_w, 96, scale(150 + 8 + 76, 96));
        assert!((50..60).contains(&text), "{text}");
    }

    #[test]
    fn default_width_gives_the_slider_its_full_length() {
        for dpi in DPIS {
            let (text, slider, _) = slider_row(WIN_W, dpi);
            assert_eq!(slider, scale(SLIDER_MAX, dpi), "dpi {dpi}");
            assert!(text >= scale(MIN_TEXT_W, dpi));
        }
    }

    #[test]
    fn slider_never_exceeds_its_maximum_however_wide_the_window() {
        for dpi in DPIS {
            let (_, slider, _) = slider_row(3000, dpi);
            assert_eq!(slider, scale(SLIDER_MAX, dpi));
        }
    }

    #[test]
    fn slider_shrinks_monotonically_with_the_window() {
        let mut last = i32::MAX;
        for client_w in (MIN_W..=WIN_W + 200).rev().step_by(10) {
            let (_, slider, _) = slider_row(client_w, 96);
            assert!(slider <= last);
            last = slider;
        }
    }

    #[test]
    fn below_the_slider_minimum_it_gives_way_instead_of_the_text() {
        let (cw, slider, value) = slider_cluster(scale(100, 96), 96);
        assert_eq!(cw, slider + scale(VALUE_GAP, 96) + value);
        assert!(slider >= scale(40, 96));
        let (cw0, slider0, _) = slider_cluster(0, 96);
        assert!(slider0 >= scale(40, 96) && cw0 > 0);
    }

    #[test]
    fn cards_are_capped_and_centred_in_a_wide_pane() {
        for dpi in DPIS {
            for client_w in [1100, 1400, 2400, 3840] {
                let lw = layout_w(client_w, dpi);
                let (x, w) = card_span(lw, dpi);
                assert_eq!(w, scale(MAX_CARD_W, dpi), "dpi {dpi} client {client_w}");
                let (left, right) = (x, lw - (x + w));
                assert!((left - right).abs() <= 1, "dpi {dpi} client {client_w}: margins {left} / {right}");
                assert!(left >= scale(MARGIN, dpi));
            }
        }
    }

    #[test]
    fn narrow_cards_keep_the_margin_on_both_sides() {
        for dpi in DPIS {
            let lw = layout_w(MIN_W, dpi);
            let (x, w) = card_span(lw, dpi);
            assert_eq!(x, scale(MARGIN, dpi));
            assert!((lw - (x + w) - x).abs() <= 1);
            assert!(w >= scale(MIN_CARD_W, dpi));
        }
    }

    #[test]
    fn card_span_is_sane_for_tiny_panes() {
        let (x, w) = card_span(10, 96);
        assert!(x >= 0 && w >= scale(MIN_CARD_W, 96));
    }

    #[test]
    fn control_wider_than_the_budget_is_trimmed() {
        assert_eq!(fit_cluster(264, 300, 96), 264);
        assert_eq!(fit_cluster(264, 187, 96), 187);
        assert_eq!(fit_cluster(264, 0, 96), scale(60, 96));
    }

    #[test]
    fn swatch_dots_keep_their_size_when_they_fit_and_shrink_in_proportion_otherwise() {
        assert_eq!(swatch_metrics(264, 9, 24, 6), (24, 6));
        assert_eq!(swatch_metrics(400, 9, 24, 6), (24, 6));
        let (d, g) = swatch_metrics(187, 9, 24, 6);
        assert!(d < 24 && g < 6 && d >= 1);
        assert!(9 * d + 8 * g <= 187);
        assert_eq!(swatch_metrics(0, 9, 24, 6).0, 1);
    }

    #[test]
    fn focus_leaves_a_disabled_control_for_the_next_tab_stop() {
        assert_eq!(pick_focus_target(3, Some(4), Some(2)), Some(4));
        // The next stop wrapped to the top of the page: stay near the control instead.
        assert_eq!(pick_focus_target(9, Some(0), Some(8)), Some(8));
        assert_eq!(pick_focus_target(9, None, Some(8)), Some(8));
        // The only tab stop on the page: hand focus to the navigation list.
        assert_eq!(pick_focus_target(0, Some(0), Some(0)), None);
        assert_eq!(pick_focus_target(0, None, None), None);
    }

    #[test]
    fn rect_contains_excludes_the_far_edges() {
        let r = RectI::new(10, 20, 30, 40);
        assert!(r.contains(10, 20));
        assert!(r.contains(39, 59));
        assert!(!r.contains(40, 30));
        assert!(!r.contains(20, 60));
        assert!(!r.contains(9, 30));
        assert_eq!(r.offset(5, -5), RectI::new(15, 15, 30, 40));
        assert_eq!((r.right(), r.bottom()), (40, 60));
    }
}
