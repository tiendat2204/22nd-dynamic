//! The island's glass look, taken from the shared settings model
//! (`dyn_settings::Glass`, same semantics as the macOS Studio).
//!
//! ## Preset tint on Windows
//!
//! On macOS the preset tint goes to `NSGlassEffectView.tintColor`, which the
//! Liquid Glass material blends in softly — a black tint at α 0.70 still reads
//! as glass — and the "Glass Opacity" dim (black at `dim`) sits on top. The
//! Windows host backdrop brush is a plain blur with no material of its own, so
//! a straight-alpha tint at the preset's α would add up with the dim to
//! ≈ 82 % black for Liquid (1 − 0.30 × 0.60), far darker than macOS.
//!
//! Mapping used here: the tint is laid over the blur at **α × [`TINT_ALPHA_SCALE`]**
//! (0.15), then the dim at the setting's value. The dim then dominates like on
//! macOS and the tint only colours the glass:
//!
//! | preset | macOS tint α | Windows tint α | dim | total darkening (black presets) |
//! |---|---|---|---|---|
//! | Liquid | 0.70 | 0.105 | 0.40 | ≈ 0.46 |
//! | Crystal | 0.35 | 0.053 | 0.20 | ≈ 0.24 |
//! | Frosted | 0.22 (white) | 0.033 (white) | 0.35 | — |
//! | Smoked | 0.95 | 0.143 | 0.82 | ≈ 0.85 |

use dyn_settings::Glass;

/// Factor applied to the preset tint's alpha on Windows (see the module doc).
pub const TINT_ALPHA_SCALE: f32 = 0.15;

/// The look of the island's glass, in the units Composition wants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLook {
    /// sRGBA tint laid over the backdrop (the preset's tint, alpha scaled).
    pub tint: (f32, f32, f32, f32),
    /// Opacity of the black dim layer.
    pub dim: f32,
    /// Gradient edge light on.
    pub rim_light: bool,
    /// Brightness of the edge light, 0..1.
    pub rim_intensity: f32,
    /// Glint sweeps along the rim on expand.
    pub glint: bool,
}

impl GlassLook {
    pub fn from_settings(glass: &Glass) -> GlassLook {
        let (r, g, b, a) = glass.preset.tint();
        GlassLook {
            tint: (r as f32, g as f32, b as f32, a as f32 * TINT_ALPHA_SCALE),
            dim: glass.dim as f32,
            rim_light: glass.rim_light,
            rim_intensity: glass.rim_intensity as f32,
            glint: glass.glint,
        }
    }

    /// Fraction of black over the blur for a black tint: `1 − (1 − tint α)(1 − dim)`.
    #[cfg(test)]
    pub fn darkening(&self) -> f32 {
        1.0 - (1.0 - self.tint.3) * (1.0 - self.dim)
    }
}

/// The default look (`Config::default().glass`: Liquid preset).
#[cfg(test)]
pub fn glass() -> GlassLook {
    GlassLook::from_settings(&dyn_settings::Config::default().glass)
}

/// Opaque fill used when there is no blurred backdrop (transparency effects
/// off, Energy Saver on, or the host backdrop brush unavailable).
pub const SOLID: (f32, f32, f32) = (0.08, 0.08, 0.09);

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::GlassPreset;

    #[test]
    fn default_is_liquid() {
        let g = glass();
        assert_eq!(g.tint.0, 0.0);
        assert!((g.tint.3 - 0.70 * TINT_ALPHA_SCALE).abs() < 1e-6);
        assert_eq!(g.dim, 0.40);
        assert!(g.rim_light);
        assert!(g.glint);
        assert_eq!(g.rim_intensity, 0.6);
    }

    #[test]
    fn liquid_reads_like_the_macos_dim() {
        // ≈ the 0.40 dim over the blur, not the ~0.82 of tint 0.70 + dim 0.40 at full alpha.
        let d = glass().darkening();
        assert!((0.45..0.50).contains(&d), "darkening {d}");
    }

    #[test]
    fn presets_keep_their_tint_colour() {
        for p in GlassPreset::ALL {
            let glass = Glass { preset: p, dim: p.default_dim(), ..Glass::default() };
            let look = GlassLook::from_settings(&glass);
            let (r, g, b, a) = p.tint();
            assert_eq!((look.tint.0, look.tint.1, look.tint.2), (r as f32, g as f32, b as f32));
            assert!(look.tint.3 < a as f32);
            assert_eq!(look.dim, p.default_dim() as f32);
        }
    }
}
