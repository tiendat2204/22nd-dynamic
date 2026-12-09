//! Windows High Contrast (pure, no Windows types). Read with
//! `SPI_GETHIGHCONTRAST` in [`crate::accessibility`] and re-read live on
//! `WM_SETTINGCHANGE` / `WM_SYSCOLORCHANGE` / `WM_THEMECHANGED`.
//!
//! While it is on the island keeps its own dark look but loses every
//! translucent or decorative layer:
//! - solid black fill (`look::HC.glass_alpha`), no blur, tint or dim;
//! - every text and glyph moves up the `Label::high_contrast` ramp
//!   ([`alpha`]: the normal ramp alphas map onto the high-contrast ones);
//! - no rim gradient, glint or drop shadow; instead a solid
//!   `look::HC.stroke_width` outline in a system colour ([`outline`]) so the
//!   island's edge holds against any background;
//! - no hover-dimmed controls ([`crate::reveal`]).

use dyn_style::look::Label;

/// `HIGHCONTRASTW::dwFlags` bit: High Contrast is on.
pub const HCF_HIGHCONTRASTON: u32 = 0x1;

/// High Contrast is on, from the `HIGHCONTRASTW` flags (`None`: unreadable).
pub fn is_on(flags: Option<u32>) -> bool {
    flags.is_some_and(|f| f & HCF_HIGHCONTRASTON != 0)
}

/// A text / glyph alpha under High Contrast: the normal `Label` ramp
/// (Primary .92, Secondary .60, …) maps onto `Label::high_contrast`
/// (1, .78, …), piecewise linear in between, 0 and 1 kept. Off: unchanged.
pub fn alpha(a: f32, high_contrast: bool) -> f32 {
    if !high_contrast {
        return a;
    }
    let a = a.clamp(0.0, 1.0);
    // (normal, high contrast) knots, ascending.
    let mut knots = [(0.0f32, 0.0f32); Label::ALL.len() + 2];
    for (i, l) in Label::ALL.iter().rev().enumerate() {
        knots[i + 1] = (l.alpha() as f32, l.high_contrast() as f32);
    }
    knots[Label::ALL.len() + 1] = (1.0, 1.0);
    for w in knots.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if a <= x1 {
            return if x1 > x0 { y0 + (a - x0) / (x1 - x0) * (y1 - y0) } else { y1 };
        }
    }
    1.0
}

/// Relative luminance of an sRGB colour (0..1 components, WCAG).
pub fn luminance((r, g, b): (f32, f32, f32)) -> f32 {
    let lin = |c: f32| if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// The outline colour: of the theme's window text and window background
/// (`COLOR_WINDOWTEXT`, `COLOR_WINDOW`), the lighter one, so it reads on the
/// island's black fill in dark themes (white / yellow text) and light ones
/// (the light window colour).
pub fn outline(window_text: (f32, f32, f32), window: (f32, f32, f32)) -> (f32, f32, f32) {
    if luminance(window_text) >= luminance(window) {
        window_text
    } else {
        window
    }
}

/// A `COLORREF` (0x00BBGGRR) as sRGB 0..1.
pub fn from_colorref(c: u32) -> (f32, f32, f32) {
    let ch = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    (ch(0), ch(8), ch(16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_decodes() {
        assert!(is_on(Some(0x1)));
        assert!(is_on(Some(0x1 | 0x4)));
        assert!(!is_on(Some(0x4)));
        assert!(!is_on(None));
    }

    #[test]
    fn ramp_maps_onto_the_high_contrast_ramp() {
        for l in Label::ALL {
            let got = alpha(l.alpha() as f32, true);
            assert!((got - l.high_contrast() as f32).abs() < 1e-5, "{l:?}: {got}");
            assert_eq!(alpha(l.alpha() as f32, false), l.alpha() as f32, "off: unchanged");
        }
        assert_eq!(alpha(0.0, true), 0.0, "invisible stays invisible");
        assert_eq!(alpha(1.0, true), 1.0);
        assert_eq!(alpha(1.5, true), 1.0);
    }

    #[test]
    fn mapping_is_monotonic_and_never_darker() {
        let mut prev = 0.0;
        for i in 0..=100 {
            let a = i as f32 / 100.0;
            let m = alpha(a, true);
            assert!(m >= prev - 1e-6, "monotonic at {a}");
            assert!(m >= a - 1e-6, "never darker at {a}");
            prev = m;
        }
    }

    #[test]
    fn outline_is_the_lighter_system_colour() {
        let (white, black, yellow) = ((1.0, 1.0, 1.0), (0.0, 0.0, 0.0), (1.0, 1.0, 0.0));
        assert_eq!(outline(white, black), white, "Night sky");
        assert_eq!(outline(yellow, black), yellow, "Aquatic-like");
        assert_eq!(outline(black, (1.0, 0.98, 0.94)), (1.0, 0.98, 0.94), "Desert");
    }

    #[test]
    fn colorref_is_bgr() {
        assert_eq!(from_colorref(0x0000_00FF), (1.0, 0.0, 0.0));
        assert_eq!(from_colorref(0x00FF_0000), (0.0, 0.0, 1.0));
    }
}
