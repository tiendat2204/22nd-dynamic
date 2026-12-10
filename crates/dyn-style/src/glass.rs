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
//!
//! ## Density floor per shape (light backgrounds)
//!
//! That ≈ 0.46 reads as glass over a dark desktop, but over a light
//! wallpaper the island turns mid-grey and its labels fail contrast (the
//! 2026-12-11 audit measured the Secondary label at 2.05:1). Apple keeps
//! the island near-black and Liquid Glass thickens behind text, so the dim
//! is raised to a floor of total darkening per shape — [`COMPACT_FLOOR`]
//! on the capsule, [`CARD_FLOOR`] on a card or the expanded island (more
//! density on the bigger shape, which carries more text) — chosen so the
//! Secondary label clears 4.5:1 over pure white ([`contrast_over_white`],
//! tested). The user's dim stays live as a delta from the preset default:
//! `dim = max(floor dim, preset dim) + (user dim − preset dim)`. Over a
//! dark desktop the blur still shows through, so Liquid stays glassy.

use dyn_settings::Glass;

/// Factor applied to the preset tint's alpha on Windows (see the module doc).
pub const TINT_ALPHA_SCALE: f32 = 0.15;

/// Least total darkening on the capsule (idle / compact / HUD pill).
pub const COMPACT_FLOOR: f32 = 0.66;
/// Least total darkening on a card or the expanded island
/// (`look::THICK_H` and taller): dense enough that the Tertiary text the
/// card carries (the player's name, the dimmed lyric lines) clears 4.5:1
/// over pure white too (audit 2 #15: 4.19:1 and 3.0:1 at 0.75).
pub const CARD_FLOOR: f32 = 0.81;

/// The look of the island's glass, in the units Composition wants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLook {
    /// sRGBA tint laid over the backdrop (the preset's tint, alpha scaled).
    pub tint: (f32, f32, f32, f32),
    /// Opacity of the black dim layer on the capsule ([`COMPACT_FLOOR`]).
    pub dim: f32,
    /// Opacity of the black dim on a card ([`CARD_FLOOR`]); the island
    /// eases from `dim` to it with its height (`look::thickness`).
    pub dim_card: f32,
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
        let tint = (r as f32, g as f32, b as f32, a as f32 * TINT_ALPHA_SCALE);
        let default = glass.preset.default_dim() as f32;
        let user = glass.dim as f32;
        let dim = |floor: f32| (floor_dim(tint, floor).max(default) + (user - default)).clamp(0.0, 1.0);
        GlassLook {
            tint,
            dim: dim(COMPACT_FLOOR),
            dim_card: dim(CARD_FLOOR),
            rim_light: glass.rim_light,
            rim_intensity: glass.rim_intensity as f32,
            glint: glass.glint,
        }
    }
}

/// Fraction of black over the blur for a black tint: `1 − (1 − tint α)(1 − dim)`
/// (on the capsule; [`darkening_card`] on a card).
pub fn darkening(look: &GlassLook) -> f32 {
    1.0 - (1.0 - look.tint.3) * (1.0 - look.dim)
}

/// [`darkening`] on a card / the expanded island.
pub fn darkening_card(look: &GlassLook) -> f32 {
    1.0 - (1.0 - look.tint.3) * (1.0 - look.dim_card)
}

/// Share of the tint that darkens: its alpha times how dark its colour is
/// (a black tint counts fully, Frosted's white one hardly).
fn tint_darkening((r, g, b, a): (f32, f32, f32, f32)) -> f32 {
    a * (1.0 - (r + g + b) / 3.0)
}

/// Dim alpha that brings the glass to `floor` total darkening under `tint`.
fn floor_dim(tint: (f32, f32, f32, f32), floor: f32) -> f32 {
    (1.0 - (1.0 - floor) / (1.0 - tint_darkening(tint)).max(1e-3)).clamp(0.0, 1.0)
}

/// Opacity of the extra dim a card adds over the capsule's: black at this
/// alpha over `dim` gives `dim_card` (0 when the card is no darker).
pub fn card_extra(look: &GlassLook) -> f32 {
    if look.dim >= 1.0 {
        return 0.0;
    }
    (1.0 - (1.0 - look.dim_card) / (1.0 - look.dim)).clamp(0.0, 1.0)
}

/// WCAG contrast of white text at `alpha` over glass of `darkening` laid on
/// a pure white backdrop (sRGB blending, as the compositor does).
pub fn contrast_over_white(darkening: f32, alpha: f32) -> f32 {
    let lin = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let surface = 1.0 - darkening;
    let text = alpha + (1.0 - alpha) * surface;
    (lin(text) + 0.05) / (lin(surface) + 0.05)
}


#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::GlassPreset;

    fn glass() -> GlassLook {
        GlassLook::from_settings(&Glass::default())
    }

    #[test]
    fn default_is_liquid() {
        let g = glass();
        assert_eq!(g.tint.0, 0.0);
        assert!((g.tint.3 - 0.70 * TINT_ALPHA_SCALE).abs() < 1e-6);
        // The floors, not the 0.40 preset dim.
        assert!((darkening(&g) - COMPACT_FLOOR).abs() < 1e-4);
        assert!((darkening_card(&g) - CARD_FLOOR).abs() < 1e-4);
        assert!(g.rim_light);
        assert!(g.glint);
        assert_eq!(g.rim_intensity, 0.6);
    }

    #[test]
    fn liquid_stays_glass_not_solid() {
        // Denser than the bare 0.46, but far from the ~0.82 of tint 0.70 +
        // dim 0.40 at full alpha on the capsule: the blur still shows.
        let d = darkening(&glass());
        assert!((0.6..0.7).contains(&d), "darkening {d}");
        assert!(darkening_card(&glass()) < 0.82);
    }

    #[test]
    fn secondary_label_clears_aa_over_white_at_every_default_preset() {
        use crate::look::Label;
        for p in GlassPreset::ALL {
            let look = GlassLook::from_settings(&Glass { preset: p, dim: p.default_dim(), ..Glass::default() });
            // Frosted's white tint barely darkens: count only the dim there.
            let dark = |dim: f32| 1.0 - (1.0 - tint_darkening(look.tint)) * (1.0 - dim);
            for d in [dark(look.dim), dark(look.dim_card)] {
                let c = contrast_over_white(d, Label::Secondary.alpha() as f32);
                assert!(c >= 4.5, "{p:?}: secondary {c:.2}:1 at darkening {d:.3}");
                assert!(contrast_over_white(d, Label::Primary.alpha() as f32) >= 6.0, "{p:?} primary");
            }
            assert!(look.dim_card >= look.dim, "{p:?}: the card is never thinner");
        }
    }

    #[test]
    fn card_text_tiers_clear_aa_over_white() {
        use crate::look::Label;
        // The eyebrow (Tertiary) and the lyric's neighbour lines (Primary
        // dimmed by their row) on the expanded card.
        assert!(contrast_over_white(CARD_FLOOR, Label::Tertiary.alpha() as f32) >= 4.5);
        let neighbour = Label::Primary.alpha() as f32 * crate::lyric_scroll::NEIGHBOUR_OPACITY;
        assert!(contrast_over_white(CARD_FLOOR, neighbour) >= 4.5);
    }

    #[test]
    fn audit_measurement_reproduces() {
        // The audit's 2.05:1 for Secondary 0.60 over the light wallpaper at
        // ≈ 0.46 (it measured over a not-quite-white photo; pure white is
        // a little better). The floors fix it.
        assert!(contrast_over_white(0.46, 0.60) < 3.0);
        assert!(contrast_over_white(COMPACT_FLOOR, 0.72) >= 4.5);
        assert!(contrast_over_white(CARD_FLOOR, 0.72) >= 6.0);
    }

    #[test]
    fn user_dim_stays_a_live_delta() {
        let at = |dim: f64| GlassLook::from_settings(&Glass { dim, ..Glass::default() });
        let base = at(0.40);
        let darker = at(0.50);
        let lighter = at(0.30);
        assert!((darker.dim - base.dim - 0.10).abs() < 1e-5);
        assert!((base.dim - lighter.dim - 0.10).abs() < 1e-5);
        assert_eq!(at(1.0).dim, 1.0);
        assert_eq!(at(0.0).dim_card, (base.dim_card - 0.40).max(0.0));
        // Smoked already sits above the floors: its dim is the user's.
        let smoked = GlassLook::from_settings(&Glass { preset: GlassPreset::Smoked, dim: 0.82, ..Glass::default() });
        assert_eq!((smoked.dim, smoked.dim_card), (0.82, 0.82));
        assert_eq!(card_extra(&smoked), 0.0);
    }

    #[test]
    fn card_extra_stacks_to_the_card_dim() {
        let g = glass();
        let e = card_extra(&g);
        assert!(e > 0.0);
        let stacked = 1.0 - (1.0 - g.dim) * (1.0 - e);
        assert!((stacked - g.dim_card).abs() < 1e-5);
    }

    #[test]
    fn presets_keep_their_tint_colour() {
        for p in GlassPreset::ALL {
            let glass = Glass { preset: p, dim: p.default_dim(), ..Glass::default() };
            let look = GlassLook::from_settings(&glass);
            let (r, g, b, a) = p.tint();
            assert_eq!((look.tint.0, look.tint.1, look.tint.2), (r as f32, g as f32, b as f32));
            assert!(look.tint.3 < a as f32);
            assert!(look.dim >= p.default_dim() as f32);
        }
    }
}
