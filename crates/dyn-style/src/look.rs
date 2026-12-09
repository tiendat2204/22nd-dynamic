//! Rim, glint and shadow specs plus accent colours.

/// Edge light: gradient stops top → bottom (`pos` 0 = top edge) and hairline width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimSpec {
    pub stops: [(f64, f64); 4],
    pub width: f64,
}

/// Bright top edge, fading down the sides, faint bottom lip.
pub const RIM: RimSpec = RimSpec {
    stops: [(0.0, 0.55), (0.25, 0.18), (0.75, 0.18), (1.0, 0.30)],
    width: 1.0,
};

/// The band of light that sweeps along the rim when the island expands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlintSpec {
    /// Band width as a fraction of the island width…
    pub band_ratio: f64,
    /// …but at least this many points.
    pub band_min: f64,
    /// Peak alpha of the band.
    pub peak: f64,
    pub delay: f64,
    pub duration: f64,
    /// Tilt of the band in radians (0 = vertical).
    pub tilt: f64,
}

pub const GLINT: GlintSpec = GlintSpec {
    band_ratio: 0.35,
    band_min: 60.0,
    peak: 0.6,
    delay: 0.12,
    duration: 0.9,
    tilt: 0.35,
};

/// Soft drop shadow under the glass island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSpec {
    pub radius: f64,
    /// Vertical offset, down positive.
    pub offset_y: f64,
    pub opacity: f64,
    pub fade: f64,
}

pub const SHADOW: ShadowSpec = ShadowSpec { radius: 8.0, offset_y: 2.0, opacity: 0.3, fade: 0.2 };

/// Share of the artwork accent in the rim colour (the rest is white).
pub const RIM_ACCENT_MIX: f64 = 0.30;

/// Colour of the rim edge light (sRGB 0..1): white, tinted by the artwork
/// `accent` while media is showing.
pub fn rim_color(accent: Option<(f64, f64, f64)>, showing_media: bool) -> (f64, f64, f64) {
    match accent {
        Some((r, g, b)) if showing_media => {
            let m = |a: f64| a * RIM_ACCENT_MIX + (1.0 - RIM_ACCENT_MIX);
            (m(r), m(g), m(b))
        }
        _ => (1.0, 1.0, 1.0),
    }
}

/// Focus-timer / wing text orange.
pub const TIMER_ORANGE: (f64, f64, f64) = (1.0, 0.7, 0.25);
/// How much of the artwork accent the lyric line takes (the rest is white).
pub const LYRIC_ACCENT_MIX: f64 = 0.35;
/// Opaque island fill when there is no blurred backdrop.
pub const SOLID_FALLBACK: (f32, f32, f32) = (0.08, 0.08, 0.09);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rim_stops_run_top_to_bottom() {
        assert!(RIM.stops.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(RIM.stops[0], (0.0, 0.55));
    }

    #[test]
    fn rim_color_white_without_media() {
        assert_eq!(rim_color(Some((1., 0., 0.)), false), (1., 1., 1.));
    }

    #[test]
    fn rim_color_white_without_accent() {
        assert_eq!(rim_color(None, true), (1., 1., 1.));
    }

    #[test]
    fn rim_color_mixes_30_percent() {
        let (r, g, b) = rim_color(Some((1., 0., 0.)), true);
        assert!((r - 1.0).abs() < 1e-9 && (g - 0.7).abs() < 1e-9 && (b - 0.7).abs() < 1e-9);
    }

    #[test]
    fn rim_sides_are_60_percent() {
        for i in [1, 2] {
            assert!((RIM.stops[i].1 - 0.6 * RIM.stops[3].1).abs() < 1e-9);
        }
    }

    #[test]
    fn glint_peak_capped() {
        let peak = GLINT.peak;
        assert!(peak <= 0.6);
    }
}
