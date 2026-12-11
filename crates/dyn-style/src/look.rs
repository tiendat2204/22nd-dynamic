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

/// Shadow of the capsules (idle, compact, activity, bubble): small glass
/// casts a short, faint shadow.
pub const SHADOW_THIN: ShadowSpec = ShadowSpec { radius: 6.0, offset_y: 2.0, opacity: 0.18, fade: SHADOW.fade };
/// Shadow of the cards (alert, expanded): bigger glass casts deeper.
pub const SHADOW_THICK: ShadowSpec = ShadowSpec { radius: 24.0, offset_y: 10.0, opacity: 0.35, fade: SHADOW.fade };
/// Heights between which the island goes from thin to thick: the tallest
/// capsule (activity, 36) and the shortest card (the alert card).
pub const THIN_H: f32 = 36.0;
pub const THICK_H: f32 = crate::alert::SIZE.1;
/// Rim alphas are this much stronger on a card (the "thicker" edge).
pub const RIM_THICK_GAIN: f64 = 1.10;

/// How "thick" glass of `size` looks: 0 for capsules, 1 for cards, linear in
/// the height between [`THIN_H`] and [`THICK_H`] (so the values can ride the
/// shape's own spring). Non-finite sizes count as thin.
pub fn thickness(size: (f32, f32)) -> f64 {
    let t = (size.1 - THIN_H) / (THICK_H - THIN_H);
    if t.is_finite() {
        f64::from(t.clamp(0.0, 1.0))
    } else {
        0.0
    }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Drop shadow for an island of `size`: [`SHADOW_THIN`] → [`SHADOW_THICK`]
/// by [`thickness`]. Spring radius, offset and opacity with the shape.
pub fn shadow_for(size: (f32, f32)) -> ShadowSpec {
    let t = thickness(size);
    let (a, b) = (SHADOW_THIN, SHADOW_THICK);
    ShadowSpec {
        radius: lerp(a.radius, b.radius, t),
        offset_y: lerp(a.offset_y, b.offset_y, t),
        opacity: lerp(a.opacity, b.opacity, t),
        fade: a.fade,
    }
}

/// Rim for an island of `size`: [`RIM`] with its alphas raised by up to
/// [`RIM_THICK_GAIN`] by [`thickness`] (capped at 1).
pub fn rim_for(size: (f32, f32)) -> RimSpec {
    let gain = lerp(1.0, RIM_THICK_GAIN, thickness(size));
    RimSpec { stops: RIM.stops.map(|(pos, a)| (pos, (a * gain).min(1.0))), width: RIM.width }
}

/// Pointer-following specular highlight (Rex's "Specular highlights",
/// `motion.specular`): while hovered, a bright spot on the rim's top edge
/// slides to the pointer's x on `Springs::interactive`, and settles back to
/// the centre on leave. Updated per mouse event, at most `max_hz` times a
/// second; off under Reduce Motion / Increase Contrast / low power
/// (`Springs::specular`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Specular {
    /// White alpha the spot adds over the base rim.
    pub alpha: f64,
    /// Spot radius = this × the island width, within `min_radius..=max_radius`.
    pub radius_ratio: f32,
    pub min_radius: f32,
    pub max_radius: f32,
    /// Radial falloff: (position 0 = centre … 1 = edge, share of `alpha`).
    pub falloff: [(f64, f64); 3],
    /// Pointer updates per second, at most.
    pub max_hz: f64,
}

pub const SPECULAR: Specular = Specular {
    alpha: 0.10,
    radius_ratio: 0.3,
    min_radius: 24.0,
    max_radius: 64.0,
    falloff: [(0.0, 1.0), (0.45, 0.5), (1.0, 0.0)],
    max_hz: 30.0,
};

impl Specular {
    /// Spot radius on an island `island_w` wide.
    pub fn radius(&self, island_w: f32) -> f32 {
        let r = island_w * self.radius_ratio;
        if r.is_finite() {
            r.clamp(self.min_radius, self.max_radius)
        } else {
            self.min_radius
        }
    }

    /// Spot centre x (island coordinates) for a pointer at `pointer_x`:
    /// clamped onto the island, the middle for a non-finite pointer.
    pub fn spot_x(&self, pointer_x: f32, island_w: f32) -> f32 {
        if pointer_x.is_finite() && island_w.is_finite() {
            pointer_x.clamp(0.0, island_w.max(0.0))
        } else {
            island_w.max(0.0) / 2.0
        }
    }

    /// Whether a pointer event at `now` may move the spot, the last move
    /// having been at `last` (seconds; `None` = never).
    pub fn due(&self, last: Option<f64>, now: f64) -> bool {
        last.is_none_or(|t| now - t >= 1.0 / self.max_hz - 1e-9)
    }
}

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

/// White label alphas, one ramp for every text and glyph on the dark island
/// (slightly brighter than AppKit's .85 / .55 / .25 / .10 for the darker glass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    /// Title, lyric, compact text, clock.
    Primary,
    /// Artist, times, paused fill.
    Secondary,
    /// Source eyebrow, inactive tab, gear, placeholder glyph.
    Tertiary,
    /// Progress / level tracks, placeholder tile fill.
    Quaternary,
}

impl Label {
    pub const ALL: [Label; 4] = [Label::Primary, Label::Secondary, Label::Tertiary, Label::Quaternary];

    pub const fn alpha(self) -> f64 {
        match self {
            Label::Primary => 0.92,
            Label::Secondary => 0.72,
            Label::Tertiary => 0.50,
            Label::Quaternary => 0.18,
        }
    }

    /// The ramp under Increase Contrast / Windows High Contrast.
    pub const fn high_contrast(self) -> f64 {
        match self {
            Label::Primary => 1.0,
            Label::Secondary => 0.78,
            Label::Tertiary => 0.58,
            Label::Quaternary => 0.34,
        }
    }

    /// Alpha for the current contrast setting.
    pub const fn alpha_for(self, high_contrast: bool) -> f64 {
        if high_contrast {
            self.high_contrast()
        } else {
            self.alpha()
        }
    }
}

/// Increase Contrast / High Contrast look (Apple gives no numbers; HIG:
/// "thicker materials", a visible border, brighter secondary text).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighContrast {
    /// Rim stop alphas are multiplied by this (capped at 1).
    pub rim_strength: f64,
    /// Solid hairline around the island and the bubble, points.
    pub stroke_width: f64,
    /// White alpha of that hairline (≥ 0.4 per the round-3 research).
    pub stroke_alpha: f64,
    /// Alpha of the black fills that are translucent normally (bubble 0.92).
    pub glass_alpha: f64,
    /// Floor of the glass dim layer (more opaque glass behind fine text).
    pub dim: f64,
}

pub const HC: HighContrast =
    HighContrast { rim_strength: 1.6, stroke_width: 1.0, stroke_alpha: 0.4, glass_alpha: 1.0, dim: 0.75 };

impl HighContrast {
    /// A rim stop alpha under high contrast.
    pub fn rim(&self, alpha: f64) -> f64 {
        (alpha * self.rim_strength).min(1.0)
    }

    /// The glass dim under high contrast: never below [`HighContrast::dim`].
    pub fn glass_dim(&self, dim: f64) -> f64 {
        dim.max(self.dim)
    }
}

/// Dark-mode system orange (focus timer ring, wing, status).
pub const SYSTEM_ORANGE: (f64, f64, f64) = (1.0, 0.624, 0.039);
/// Dark-mode system green (status, privacy dot).
pub const SYSTEM_GREEN: (f64, f64, f64) = (0.188, 0.82, 0.345);
/// Dark-mode system red (a System Monitor metric in its warning range).
pub const SYSTEM_RED: (f64, f64, f64) = (1.0, 0.271, 0.227);

/// White alpha of the neutral capsule behind the selected tab.
pub const TAB_CAPSULE_WHITE: f64 = 0.12;

/// [`accent_on_dark`] lifts lightness to at least this…
pub const ACCENT_MIN_L: f64 = 0.62;
/// …and caps saturation at this.
pub const ACCENT_MAX_S: f64 = 0.85;

/// sRGB (0..1) → HSL (hue 0..1, saturation, lightness).
pub fn rgb_to_hsl((r, g, b): (f64, f64, f64)) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

/// HSL (hue 0..1, saturation, lightness) → sRGB (0..1).
pub fn hsl_to_rgb((h, s, l): (f64, f64, f64)) -> (f64, f64, f64) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(1.0) * 6.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as u8 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    (r + m, g + m, b + m)
}

/// An artwork accent made legible on the dark island: lightness lifted to
/// [`ACCENT_MIN_L`], saturation capped at [`ACCENT_MAX_S`], hue kept. Used for
/// the progress fill, EQ bars and lyric mix (fallback white stays white).
/// Components are clamped to 0..=1 first; any non-finite one gives white.
pub fn accent_on_dark(rgb: (f64, f64, f64)) -> (f64, f64, f64) {
    let (r, g, b) = rgb;
    if !(r.is_finite() && g.is_finite() && b.is_finite()) {
        return (1.0, 1.0, 1.0);
    }
    let rgb = (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
    let (h, s, l) = rgb_to_hsl(rgb);
    let (s2, l2) = (s.min(ACCENT_MAX_S), l.max(ACCENT_MIN_L));
    if s2 == s && l2 == l {
        return rgb;
    }
    hsl_to_rgb((h, s2, l2))
}
/// How much of the artwork accent the lyric line takes (the rest is white).
/// None: the artwork colour stays in the artwork and the compact equalizer
/// (ambient); text and controls are neutral white, as in Control Center.
pub const LYRIC_ACCENT_MIX: f64 = 0.0;
/// Opaque island fill when there is no blurred backdrop.
pub const SOLID_FALLBACK: (f32, f32, f32) = (0.08, 0.08, 0.09);

/// Paused media: fill at Secondary, equalizer bars resting at 3 pt in Tertiary, artwork scaled to 0.92.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paused {
    pub eq_rest_h: f64,
    pub art_scale: f64,
}

/// Paused-state look (audit #7).
pub const PAUSED: Paused = Paused { eq_rest_h: 3.0, art_scale: 0.92 };

/// White at a level of the label ramp, sRGB + alpha.
pub const fn white(level: Label) -> (f64, f64, f64, f64) {
    (1.0, 1.0, 1.0, level.alpha())
}

/// Progress fill colour (sRGB + alpha): neutral white, as Control Center's
/// Now Playing and the mixer's sliders — Primary while playing, Secondary
/// while paused. The artwork accent never tints controls (it stays in the
/// artwork and the compact equalizer, [`eq_tint`]). Both apps.
pub fn progress_fill(_accent: Option<(f64, f64, f64)>, playing: bool) -> (f64, f64, f64, f64) {
    white(if playing { Label::Primary } else { Label::Secondary })
}

/// Shuffle / repeat glyphs: neutral like the rest of the controls —
/// Primary white while on, Tertiary while off (the artwork accent is not a
/// state colour).
pub fn toggle_tint(_accent: Option<(f64, f64, f64)>, on: bool) -> (f64, f64, f64, f64) {
    white(if on { Label::Primary } else { Label::Tertiary })
}

/// Per-app mixer slider fill (Control Center's volume slider): neutral white,
/// never the accent; muted, it drops to Tertiary so the kept level still
/// reads. Both apps.
pub fn mixer_fill(muted: bool) -> (f64, f64, f64, f64) {
    white(if muted { Label::Tertiary } else { Label::Primary })
}

/// Share of the track's alpha left while the app is muted.
pub const MIXER_MUTED_TRACK: f64 = 0.6;

/// Per-app mixer slider track: the translucent Quaternary track, dimmed while
/// the app is muted.
pub fn mixer_track(muted: bool) -> (f64, f64, f64, f64) {
    let (r, g, b, a) = white(Label::Quaternary);
    (r, g, b, if muted { a * MIXER_MUTED_TRACK } else { a })
}

/// Per-app mixer speaker glyph: Primary, Secondary while muted (the slashed
/// glyph says it; the accent is not a mute colour).
pub fn mixer_speaker(muted: bool) -> (f64, f64, f64, f64) {
    white(if muted { Label::Secondary } else { Label::Primary })
}

/// Output picker tones (white alphas over the glass), Control Center's Sound
/// module: the icon well of an output that is not the current one (the
/// current one is filled with the system accent), the soft highlight of the
/// row under the pointer, and the hairline over "Sound Settings…".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickerTones {
    pub well: f64,
    pub hover: f64,
    pub divider: f64,
}

/// [`PickerTones`], stronger under Increase Contrast.
pub const fn picker_tones(high_contrast: bool) -> PickerTones {
    if high_contrast {
        PickerTones { well: 0.26, hover: 0.16, divider: 0.24 }
    } else {
        PickerTones { well: 0.14, hover: 0.08, divider: 0.10 }
    }
}

/// Output picker sheet over the media page (which fades out under it): a
/// raised dark card, black under High Contrast.
pub fn picker_sheet(high_contrast: bool) -> (f64, f64, f64, f64) {
    if high_contrast {
        (0.0, 0.0, 0.0, 1.0)
    } else {
        (0.11, 0.11, 0.12, 1.0)
    }
}

/// Equalizer bars: the one ambient use of the artwork colour — the legible
/// accent at full alpha while playing (white Primary without one), Tertiary
/// at rest.
pub fn eq_tint(accent: Option<(f64, f64, f64)>, playing: bool) -> (f64, f64, f64, f64) {
    match (playing, accent) {
        (false, _) => white(Label::Tertiary),
        (true, Some(a)) => {
            let (r, g, b) = accent_on_dark(a);
            (r, g, b, 1.0)
        }
        (true, None) => white(Label::Primary),
    }
}

/// Scale of the expanded Media page's artwork at rest: paused media settles
/// to `PAUSED.art_scale` (Apple Music), playing media is full size. Only the
/// expanded artwork: the compact tile, the minimal bubble and the "Not
/// playing" / timer placeholder (`has_media == false`) always stay at 1.
pub fn expanded_art_scale(has_media: bool, playing: bool) -> f64 {
    if has_media && !playing {
        PAUSED.art_scale
    } else {
        1.0
    }
}

/// The paused / playing artwork scale springs with this on both apps (Reduce
/// Motion: each app's in-place change instead — a cross-fade on macOS, at
/// once on Windows).
pub const ART_SCALE_SPRING: crate::Spring = crate::Spring::SNAPPY;

/// WCAG relative luminance of an sRGB colour (0–1 channels).
pub fn luminance((r, g, b): (f64, f64, f64)) -> f64 {
    let lin = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// A filled button's colour under a white label: darkened (same hue) until
/// the label reaches 4.5:1 contrast (WCAG AA; HIG asks for it on text). A
/// pastel status tint (Blocked, a dev server) left white text near 2:1.
pub fn white_label_fill(rgb: (f64, f64, f64)) -> (f64, f64, f64) {
    // White on L reaches 4.5:1 at L <= 1.05 / 4.5 - 0.05.
    const MAX_L: f64 = 1.05 / 4.5 - 0.05;
    let mut c = rgb;
    for _ in 0..40 {
        if luminance(c) <= MAX_L {
            break;
        }
        c = (c.0 * 0.95, c.1 * 0.95, c.2 * 0.95);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_is_neutral_only_the_eq_takes_the_accent() {
        let accent = Some((1.0, 0.2, 0.4));
        assert_eq!(progress_fill(accent, false), white(Label::Secondary));
        assert_eq!(eq_tint(accent, false), white(Label::Tertiary));
        // The fill stays white with or without an accent (both apps).
        assert_eq!(progress_fill(accent, true), white(Label::Primary));
        assert_eq!(progress_fill(None, true), white(Label::Primary));
        // The equalizer is the ambient accent.
        let (r, g, b) = accent_on_dark((1.0, 0.2, 0.4));
        assert_eq!(eq_tint(accent, true), (r, g, b, 1.0));
        assert_eq!(eq_tint(None, true), white(Label::Primary));
        // A black cover still gives visible bars.
        let f = eq_tint(Some((0.0, 0.0, 0.0)), true);
        assert!(f.0.max(f.1).max(f.2) >= 0.6, "{f:?}");
        assert_eq!(LYRIC_ACCENT_MIX, 0.0);
    }

    #[test]
    fn only_paused_media_art_rests_smaller() {
        assert_eq!(expanded_art_scale(true, false), PAUSED.art_scale);
        assert_eq!(expanded_art_scale(true, true), 1.0);
        // Nothing playing ("Not playing" placeholder) / timer only: full size.
        assert_eq!(expanded_art_scale(false, false), 1.0);
        assert_eq!(expanded_art_scale(false, true), 1.0);
        assert_eq!(ART_SCALE_SPRING, crate::Spring::SNAPPY);
    }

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
    fn label_ramp() {
        assert_eq!(Label::Primary.alpha(), 0.92);
        assert_eq!(Label::Secondary.alpha(), 0.72);
        assert_eq!(Label::Tertiary.alpha(), 0.50);
        assert_eq!(Label::Quaternary.alpha(), 0.18);
        let ramp = Label::ALL.map(Label::alpha);
        assert!(ramp.windows(2).all(|w| w[0] > w[1]));
    }

    #[test]
    fn high_contrast_ramp() {
        assert_eq!(Label::ALL.map(Label::high_contrast), [1.0, 0.78, 0.58, 0.34]);
        for l in Label::ALL {
            assert!(l.high_contrast() > l.alpha(), "{l:?} brighter");
            assert_eq!(l.alpha_for(true), l.high_contrast());
            assert_eq!(l.alpha_for(false), l.alpha());
        }
    }

    #[test]
    fn high_contrast_look() {
        assert_eq!(HC.stroke_width, 1.0);
        const { assert!(HC.stroke_alpha >= 0.4) };
        assert_eq!(HC.rim(RIM.stops[0].1), 0.55 * 1.6);
        assert_eq!(HC.rim(0.9), 1.0);
        assert_eq!(HC.glass_dim(0.2), 0.75);
        assert_eq!(HC.glass_dim(0.82), 0.82);
        const { assert!(HC.glass_alpha >= 0.92) };
    }

    #[test]
    fn system_colours() {
        assert_eq!(SYSTEM_ORANGE, (1.0, 0.624, 0.039));
        assert_eq!(SYSTEM_GREEN, (0.188, 0.82, 0.345));
        assert_eq!(SYSTEM_RED, (1.0, 0.271, 0.227));
        assert_eq!(TAB_CAPSULE_WHITE, 0.12);
        assert_eq!(toggle_tint(None, false), white(Label::Tertiary));
        assert_eq!(toggle_tint(Some((0.2, 0.4, 0.9)), false), white(Label::Tertiary));
        assert_eq!(toggle_tint(None, true), white(Label::Primary));
        assert_eq!(toggle_tint(Some((0.2, 0.4, 0.9)), true), white(Label::Primary));
        assert_eq!(picker_sheet(true).3, 1.0);
    }

    #[test]
    fn mixer_slider_is_neutral_and_mute_dims_it() {
        assert_eq!(mixer_fill(false), white(Label::Primary));
        assert_eq!(mixer_fill(true), white(Label::Tertiary));
        assert!(mixer_track(true).3 < mixer_track(false).3);
        assert_eq!(mixer_track(false), white(Label::Quaternary));
        assert_eq!(mixer_speaker(true), white(Label::Secondary));
        assert_eq!(mixer_speaker(false), white(Label::Primary));
    }

    fn close(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9
    }

    #[test]
    fn hsl_round_trips() {
        for c in [(0.2, 0.5, 0.9), (1.0, 0.0, 0.0), (0.4, 0.26, 0.13), (0.5, 0.5, 0.5), (0.0, 0.0, 0.0)] {
            assert!(close(hsl_to_rgb(rgb_to_hsl(c)), c), "{c:?}");
        }
    }

    #[test]
    fn accent_on_dark_lifts_black() {
        let c = accent_on_dark((0.0, 0.0, 0.0));
        let (_, _, l) = rgb_to_hsl(c);
        assert!(l >= ACCENT_MIN_L - 1e-9, "{c:?}");
    }

    #[test]
    fn accent_on_dark_keeps_white() {
        assert!(close(accent_on_dark((1.0, 1.0, 1.0)), (1.0, 1.0, 1.0)));
    }

    #[test]
    fn accent_on_dark_lifts_brown_keeps_hue() {
        let brown = (0.40, 0.26, 0.13);
        let c = accent_on_dark(brown);
        let (h0, s0, l0) = rgb_to_hsl(brown);
        let (h, s, l) = rgb_to_hsl(c);
        assert!(l0 < ACCENT_MIN_L && (l - ACCENT_MIN_L).abs() < 1e-9);
        assert!((h - h0).abs() < 1e-9 && (s - s0).abs() < 1e-9);
    }

    #[test]
    fn accent_on_dark_tames_neon() {
        let (_, s, l) = rgb_to_hsl(accent_on_dark((1.0, 0.0, 0.0)));
        assert!((s - ACCENT_MAX_S).abs() < 1e-9);
        assert!(l >= ACCENT_MIN_L - 1e-9);
        // Already within bounds: unchanged.
        let ok = hsl_to_rgb((0.6, 0.5, 0.7));
        assert!(close(accent_on_dark(ok), ok));
    }

    #[test]
    fn accent_on_dark_non_finite_is_white() {
        assert_eq!(accent_on_dark((f64::NAN, 0.5, 0.5)), (1.0, 1.0, 1.0));
        assert_eq!(accent_on_dark((0.2, f64::INFINITY, 0.5)), (1.0, 1.0, 1.0));
        assert_eq!(accent_on_dark((0.2, 0.3, f64::NEG_INFINITY)), (1.0, 1.0, 1.0));
    }

    #[test]
    fn accent_on_dark_lifts_grey_without_hue() {
        let c = accent_on_dark((0.3, 0.3, 0.3));
        assert!(close(c, (ACCENT_MIN_L, ACCENT_MIN_L, ACCENT_MIN_L)), "{c:?}");
    }

    #[test]
    fn accent_on_dark_clamps_out_of_range() {
        // > 1 and < 0 clamp to [0, 1] first: (2, 2, 2) is white.
        assert!(close(accent_on_dark((2.0, 2.0, 2.0)), (1.0, 1.0, 1.0)));
        let c = accent_on_dark((1.5, -0.5, 0.0));
        assert!(close(c, accent_on_dark((1.0, 0.0, 0.0))), "{c:?}");
        for v in [c.0, c.1, c.2] {
            assert!((0.0..=1.0).contains(&v));
        }
    }

    #[test]
    fn shadow_grows_from_capsule_to_card() {
        // Idle, compact and activity capsules: the thin shadow.
        for size in [(110.0, 30.0), (250.0, 34.0), (290.0, 36.0)] {
            assert_eq!(shadow_for(size), SHADOW_THIN, "{size:?}");
            assert_eq!(thickness(size), 0.0);
        }
        // Alert card and expanded: the thick one.
        for size in [crate::alert::SIZE, (420.0, 206.0), (420.0, 290.0)] {
            assert_eq!(shadow_for(size), SHADOW_THICK, "{size:?}");
            assert_eq!(thickness(size), 1.0);
        }
        assert_eq!((SHADOW_THIN.radius, SHADOW_THIN.offset_y, SHADOW_THIN.opacity), (6.0, 2.0, 0.18));
        assert_eq!((SHADOW_THICK.radius, SHADOW_THICK.offset_y, SHADOW_THICK.opacity), (24.0, 10.0, 0.35));
        // Halfway up the height range: halfway along every value (linear, so it
        // can ride the shape's own spring).
        let mid = shadow_for((300.0, (THIN_H + THICK_H) / 2.0));
        assert!((mid.radius - 15.0).abs() < 1e-9 && (mid.offset_y - 6.0).abs() < 1e-9, "{mid:?}");
        assert!((mid.opacity - 0.265).abs() < 1e-9, "{mid:?}");
        assert_eq!(mid.fade, SHADOW.fade);
        // Monotonic, and garbage sizes give the thin shadow.
        let r = |h: f32| shadow_for((300.0, h)).radius;
        assert!(r(40.0) < r(50.0) && r(50.0) < r(80.0));
        assert_eq!(shadow_for((f32::NAN, f32::NAN)), SHADOW_THIN);
    }

    #[test]
    fn rim_is_ten_percent_brighter_on_cards() {
        assert_eq!(rim_for((250.0, 34.0)), RIM);
        let thick = rim_for((420.0, 206.0));
        for (a, b) in thick.stops.iter().zip(RIM.stops) {
            assert_eq!(a.0, b.0);
            assert!((a.1 - (b.1 * RIM_THICK_GAIN).min(1.0)).abs() < 1e-12);
        }
        assert_eq!(RIM_THICK_GAIN, 1.10);
        assert_eq!(thick.width, RIM.width);
    }

    #[test]
    fn specular_spot_follows_the_pointer_at_30_hz() {
        let s = SPECULAR;
        assert_eq!((s.alpha, s.max_hz), (0.10, 30.0));
        assert_eq!(s.radius(110.0), 33.0);
        assert_eq!(s.radius(420.0), 64.0);
        assert_eq!(s.radius(30.0), 24.0);
        assert_eq!(s.radius(f32::NAN), 24.0);
        assert_eq!(s.spot_x(50.0, 250.0), 50.0);
        assert_eq!(s.spot_x(-20.0, 250.0), 0.0);
        assert_eq!(s.spot_x(900.0, 250.0), 250.0);
        assert_eq!(s.spot_x(f32::NAN, 250.0), 125.0);
        assert!(s.due(None, 0.0));
        assert!(!s.due(Some(1.0), 1.02));
        assert!(s.due(Some(1.0), 1.0 + 1.0 / 30.0));
        // Falloff runs centre → edge, bright to nothing.
        assert!(s.falloff.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 > w[1].1));
        assert_eq!((s.falloff[0], s.falloff[2]), ((0.0, 1.0), (1.0, 0.0)));
        // Over the brightest rim stop it still stays below white.
        const { assert!(RIM.stops[0].1 * RIM_THICK_GAIN + SPECULAR.alpha <= 1.0) };
    }

    #[test]
    fn glint_peak_capped() {
        let peak = GLINT.peak;
        assert!(peak <= 0.6);
    }

    #[test]
    fn a_white_label_always_reads_on_its_fill() {
        let contrast = |c| 1.05 / (luminance(c) + 0.05);
        for c in [(0.55, 0.72, 0.98), SYSTEM_GREEN, (0.04, 0.52, 1.0), (1.0, 0.8, 0.0), (0.2, 0.2, 0.2)] {
            assert!(contrast(white_label_fill(c)) >= 4.5, "{c:?}");
        }
        // Already dark enough: unchanged.
        assert_eq!(white_label_fill((0.2, 0.2, 0.2)), (0.2, 0.2, 0.2));
    }
}
