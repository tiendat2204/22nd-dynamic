//! Focus timer page tokens shared by both apps: the preset chips (one row of
//! equal capsules on an 8 pt gap, the custom chip last) and their look.
//!
//! The timer's colour is the dark-mode system orange (ring, running status);
//! the selected chip takes it as a tinted capsule (Rex's tinted pills),
//! the others are neutral white-on-translucent with Secondary text.

use crate::look::{Label, SYSTEM_ORANGE};

/// sRGB + alpha.
pub type Rgba = (f64, f64, f64, f64);

/// Chip height: a 28 pt capsule (radius `CHIP_H / 2`).
pub const CHIP_H: f32 = 28.0;
/// Gap between chips.
pub const CHIP_GAP: f32 = 8.0;
/// Left edge of the chip row (the right column of the page).
pub const CHIPS_X: f32 = 176.0;
/// Right margin of the row (the page's content inset).
pub const RIGHT_MARGIN: f32 = 22.0;
/// Chips in the row: the presets and the custom chip.
pub const CHIPS: usize = 5;
/// Each chip's width: the row from `CHIPS_X` to the right margin of the 420
/// page, split evenly.
pub const CHIP_W: f32 = (420.0 - RIGHT_MARGIN - CHIPS_X - (CHIPS as f32 - 1.0) * CHIP_GAP) / CHIPS as f32;

/// Left edge of chip `i` (0..CHIPS; the custom chip is the last).
pub fn chip_x(i: usize) -> f32 {
    CHIPS_X + i as f32 * (CHIP_W + CHIP_GAP)
}

/// A chip's fill and text colours (sRGB + alpha): the selected one is the
/// timer's orange as a tinted capsule with orange text; the others a faint
/// white fill with Secondary text. Hover lifts the fill a step.
pub fn chip_look(selected: bool, hover: bool) -> (Rgba, Rgba) {
    let (r, g, b) = SYSTEM_ORANGE;
    if selected {
        ((r, g, b, if hover { 0.32 } else { 0.24 }), (r, g, b, 1.0))
    } else {
        ((1.0, 1.0, 1.0, if hover { 0.14 } else { 0.08 }), (1.0, 1.0, 1.0, Label::Secondary.alpha()))
    }
}

/// The chip text size (monospaced digits, Medium).
pub const CHIP_PT: f64 = 12.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_are_equal_capsules_filling_the_row() {
        assert_eq!(CHIP_W, 38.0);
        let last = chip_x(CHIPS - 1) + CHIP_W;
        assert!((last - (420.0 - RIGHT_MARGIN)).abs() < 1e-4, "{last}");
        for i in 1..CHIPS {
            assert!((chip_x(i) - chip_x(i - 1) - (CHIP_W + CHIP_GAP)).abs() < 1e-4);
        }
        assert_eq!(CHIP_GAP % 4.0, 0.0);
    }

    #[test]
    fn selected_chip_is_the_timer_orange_others_neutral() {
        let (fill, text) = chip_look(true, false);
        assert_eq!((fill.0, fill.1, fill.2), SYSTEM_ORANGE);
        assert_eq!(text, (SYSTEM_ORANGE.0, SYSTEM_ORANGE.1, SYSTEM_ORANGE.2, 1.0));
        let (fill, text) = chip_look(false, false);
        assert_eq!((fill.0, fill.1, fill.2), (1.0, 1.0, 1.0));
        assert_eq!(text.3, Label::Secondary.alpha());
        assert!(chip_look(false, true).0 .3 > fill.3, "hover lifts the fill");
    }
}
