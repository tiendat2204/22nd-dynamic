//! The island's glass look, taken from the shared settings model
//! (`dyn_settings::Glass`, same semantics as the macOS Studio).

use dyn_settings::{Config, Glass};

/// The look of the island's glass, in the units Composition wants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLook {
    /// sRGBA tint laid over the backdrop (the preset's tint).
    pub tint: (f32, f32, f32, f32),
    /// Opacity of the black dim layer.
    pub dim: f32,
    /// Gradient edge light on.
    pub rim_light: bool,
    /// Brightness of the edge light, 0..1.
    pub rim_intensity: f32,
}

impl GlassLook {
    pub fn from_settings(glass: &Glass) -> GlassLook {
        let (r, g, b, a) = glass.preset.tint();
        GlassLook {
            tint: (r as f32, g as f32, b as f32, a as f32),
            dim: glass.dim as f32,
            rim_light: glass.rim_light,
            rim_intensity: glass.rim_intensity as f32,
        }
    }
}

/// The default look (`Config::default().glass`: Liquid preset).
pub fn glass() -> GlassLook {
    GlassLook::from_settings(&Config::default().glass)
}

/// Opaque fill used when there is no blurred backdrop (transparency effects
/// off, Energy Saver on, or the host backdrop brush unavailable).
pub const SOLID: (f32, f32, f32) = (0.08, 0.08, 0.09);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_liquid() {
        let g = glass();
        assert_eq!(g.tint, (0.0, 0.0, 0.0, 0.82));
        assert_eq!(g.dim, 0.55);
        assert!(g.rim_light);
        assert_eq!(g.rim_intensity, 0.7);
    }
}
