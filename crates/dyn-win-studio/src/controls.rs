//! Windows 11 push buttons, drop-down boxes and sliders, minus the Win32: colours per
//! state and the slider's geometry. `win::controls` paints the native controls with them
//! (the controls stay native for keyboard, focus and accessibility).
//!
//! Colours are the dark theme's control fills composited over the `#2B2B2B` card
//! (`ControlFillColorDefault` / `Secondary` / `Tertiary`, `ControlStrokeColorDefault`),
//! `0xAARRGGBB` for GDI+; text is `0xRRGGBB`.

use crate::switch::{accent_fill, Interaction};

/// Corner radius of buttons and drop-down boxes (`ControlCornerRadius`), DIPs.
pub const CORNER: f32 = 4.0;
/// Room between a drop-down box's text and its edges, and the chevron's box, DIPs.
pub const COMBO_PAD: f32 = 11.0;
pub const CHEVRON: f32 = 8.0;

/// Slider rail thickness and thumb sizes (outer disc; inner accent dot at rest / under
/// the pointer / pressed), DIPs.
pub const RAIL_H: f32 = 4.0;
pub const THUMB: f32 = 20.0;
const DOT_REST: f32 = 12.0;
const DOT_HOVER: f32 = 14.0;
const DOT_PRESSED: f32 = 10.0;

/// Fill, outline and text of a button or drop-down box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonColors {
    pub fill: u32,
    pub stroke: u32,
    pub text: u32,
}

const fn opaque(rgb: u32) -> u32 {
    0xFF00_0000 | rgb
}

/// A standard (not accent) button or drop-down box.
pub fn button_colors(enabled: bool, state: Interaction) -> ButtonColors {
    if !enabled {
        return ButtonColors { fill: opaque(0x31_31_31), stroke: opaque(0x3A_3A_3A), text: 0x6A_6A_6A };
    }
    match state {
        Interaction::Rest => ButtonColors { fill: opaque(0x37_37_37), stroke: opaque(0x45_45_45), text: 0xF4_F4_F4 },
        Interaction::Hover => ButtonColors { fill: opaque(0x3C_3C_3C), stroke: opaque(0x48_48_48), text: 0xF4_F4_F4 },
        Interaction::Pressed => ButtonColors { fill: opaque(0x0032_3232), stroke: opaque(0x3D_3D_3D), text: 0xC5_C5_C5 },
    }
}

/// The slider's parts in client pixels: the rail, the filled part up to the thumb, the
/// thumb's disc and its accent dot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderParts {
    /// Rail (x, y, w, h); the fill is its left `fill_w`.
    pub rail: (f32, f32, f32, f32),
    pub fill_w: f32,
    /// Thumb disc and dot: (centre x, centre y, diameter).
    pub thumb: (f32, f32, f32),
    pub dot: f32,
}

/// The slider for a native channel spanning `left..right` (client pixels), the thumb's
/// centre at `(cx, cy)`, at `scale` pixels per DIP.
pub fn slider_parts(left: f32, right: f32, cx: f32, cy: f32, scale: f32, state: Interaction) -> SliderParts {
    let h = RAIL_H * scale;
    let thumb = THUMB * scale;
    // The rail runs under the thumb's travel only (its ends tuck under the disc).
    let (x0, x1) = (left.min(cx), right.max(cx));
    let dot = match state {
        Interaction::Rest => DOT_REST,
        Interaction::Hover => DOT_HOVER,
        Interaction::Pressed => DOT_PRESSED,
    } * scale;
    SliderParts { rail: (x0, cy - h / 2.0, (x1 - x0).max(h), h), fill_w: (cx - x0).max(0.0), thumb: (cx, cy, thumb), dot }
}

/// Slider colours: (rail, fill, disc, disc outline, dot), `0xAARRGGBB`.
pub fn slider_colors(enabled: bool, accent: u32) -> (u32, u32, u32, u32, u32) {
    if enabled {
        let a = opaque(accent_fill(accent));
        (opaque(0x8A_8A_8A), a, opaque(0x45_45_45), opaque(0x50_50_50), a)
    } else {
        (opaque(0x4A_4A_4A), opaque(0x5C_5C_5C), opaque(0x3A_3A_3A), opaque(0x42_42_42), opaque(0x5C_5C_5C))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_lighten_under_the_pointer_and_darken_when_pressed() {
        let lum = |c: u32| c & 0xFF;
        let rest = button_colors(true, Interaction::Rest);
        let hover = button_colors(true, Interaction::Hover);
        let pressed = button_colors(true, Interaction::Pressed);
        assert!(lum(hover.fill) > lum(rest.fill));
        assert!(lum(pressed.fill) < lum(rest.fill));
        assert!(lum(pressed.text) < lum(rest.text), "pressed text dims like Windows 11");
        // Every fill is opaque and lighter than the 0x2B card.
        for c in [rest, hover, pressed, button_colors(false, Interaction::Rest)] {
            assert_eq!(c.fill >> 24, 0xFF);
            assert!(lum(c.fill) > 0x2B);
        }
        assert_eq!(button_colors(false, Interaction::Hover), button_colors(false, Interaction::Rest), "no hover when disabled");
    }

    #[test]
    fn the_slider_fills_up_to_the_thumb_and_its_dot_reacts() {
        let p = slider_parts(10.0, 210.0, 60.0, 15.0, 1.0, Interaction::Rest);
        assert_eq!(p.rail, (10.0, 13.0, 200.0, 4.0));
        assert_eq!(p.fill_w, 50.0);
        assert_eq!(p.thumb, (60.0, 15.0, 20.0));
        assert!(slider_parts(10.0, 210.0, 60.0, 15.0, 1.0, Interaction::Hover).dot > p.dot);
        assert!(slider_parts(10.0, 210.0, 60.0, 15.0, 1.0, Interaction::Pressed).dot < p.dot);
        // At 150 % everything scales; at the left end nothing is filled.
        let big = slider_parts(10.0, 210.0, 10.0, 15.0, 1.5, Interaction::Rest);
        assert_eq!(big.fill_w, 0.0);
        assert_eq!(big.rail.3, 6.0);
        assert_eq!(big.thumb.2, 30.0);
    }

    #[test]
    fn the_slider_takes_the_accent_and_greys_out_when_disabled() {
        let (_, fill, _, _, dot) = slider_colors(true, 0x00_78_D4);
        assert_eq!(fill & 0xFF_FFFF, accent_fill(0x00_78_D4));
        assert_eq!(dot, fill);
        let (_, off, ..) = slider_colors(false, 0x00_78_D4);
        assert_ne!(off & 0xFF_FFFF, accent_fill(0x00_78_D4));
    }
}
