//! Default glass look, copied from the macOS settings model
//! (`app/src/settings/config.rs`: `GlassPreset::Liquid`, `Glass::default()`).
//!
//! TODO(dyn-settings): read these from `dyn_settings::Config` (`glass.preset.tint()`,
//! `glass.dim`, `glass.rim_light`, `glass.rim_intensity`) once that crate lands.

/// The look of the island's glass.
#[derive(Clone, Copy, Debug)]
pub struct GlassLook {
    /// sRGBA tint laid over the backdrop (`GlassPreset::Liquid.tint()`).
    pub tint: (f32, f32, f32, f32),
    /// Opacity of the black dim layer (`GlassPreset::Liquid.default_dim()`).
    pub dim: f32,
    /// Gradient edge light on (`Glass::rim_light`).
    pub rim_light: bool,
    /// Brightness of the edge light, 0..1 (`Glass::rim_intensity`).
    pub rim_intensity: f32,
}

/// `Glass::default()` on macOS: Liquid preset.
pub const GLASS: GlassLook = GlassLook {
    tint: (0.0, 0.0, 0.0, 0.82),
    dim: 0.55,
    rim_light: true,
    rim_intensity: 0.7,
};

/// Opaque fill used when there is no blurred backdrop (transparency effects
/// off, Energy Saver on, or the host backdrop brush unavailable).
pub const SOLID: (f32, f32, f32) = (0.08, 0.08, 0.09);
