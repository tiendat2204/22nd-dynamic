//! The Windows 11 toggle switch, minus the Win32: geometry, hit-testing, colours and the
//! knob animation curve. `win::toggle` draws and wires it; everything that can be decided
//! without a window is decided here so it can be tested.
//!
//! ```text
//!   ┌──────────────── control window (48 × 28 DIP) ───────────────┐
//!   │   focus ring (2 DIP) around the track, 2 DIP clear of it    │
//!   │      ╭────────────────────────────────────╮                 │
//!   │      │  ●                  track 40 × 20  │                 │
//!   │      ╰────────────────────────────────────╯                 │
//!   └─────────────────────────────────────────────────────────────┘
//! ```

use crate::layout::RectI;

// ------------------------------------------------------------------ geometry (DIPs)

/// Track (the pill).
pub const TRACK_W: f32 = 40.0;
pub const TRACK_H: f32 = 20.0;
/// Room around the track for the focus ring.
pub const RING_PAD: f32 = 4.0;
/// Knob sizes: at rest, under the pointer, and while pressed (it stretches).
const KNOB_REST: (f32, f32) = (12.0, 12.0);
const KNOB_HOVER: (f32, f32) = (14.0, 14.0);
const KNOB_PRESSED: (f32, f32) = (17.0, 14.0);

/// Knob slide duration. Short, and the timer only runs while it slides.
pub const ANIM_MS: u32 = 120;

/// What the pointer / keyboard is doing to the switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interaction {
    Rest,
    Hover,
    Pressed,
}

/// A rectangle in client pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The switch at one DPI.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    s: f32,
}

impl Geometry {
    pub fn new(dpi: u32) -> Geometry {
        Geometry { s: dpi.max(1) as f32 / 96.0 }
    }

    /// Pixels per DIP.
    pub fn scale(&self) -> f32 {
        self.s
    }

    /// Size in pixels of the control window: the track plus the focus-ring margin.
    pub fn control_size(&self) -> (i32, i32) {
        (((TRACK_W + 2.0 * RING_PAD) * self.s).round() as i32, ((TRACK_H + 2.0 * RING_PAD) * self.s).round() as i32)
    }

    /// Track width in pixels.
    pub fn track_width(&self) -> i32 {
        (TRACK_W * self.s).round() as i32
    }

    /// Margin between the control window's edge and the track, in pixels.
    pub fn ring_pad(&self) -> i32 {
        (self.control_size().0 - self.track_width()) / 2
    }

    /// Where the control window goes so that the *track's* right edge sits at `right` and
    /// the track is centred in a row spanning `row_top .. row_top + row_h`.
    pub fn place(&self, right: i32, row_top: i32, row_h: i32) -> RectI {
        let (cw, ch) = self.control_size();
        RectI::new(right + self.ring_pad() - cw, row_top + (row_h - ch) / 2, cw, ch)
    }

    /// The track, in control-window pixels.
    pub fn track(&self) -> RectF {
        let (cw, ch) = self.control_size();
        let (w, h) = (TRACK_W * self.s, TRACK_H * self.s);
        RectF { x: (cw as f32 - w) / 2.0, y: (ch as f32 - h) / 2.0, w, h }
    }

    /// The knob for a slide position `pos` (0 = off end, 1 = on end). It is anchored to the
    /// end it is travelling from / to, so a stretched (pressed) knob grows inwards.
    pub fn knob(&self, pos: f32, state: Interaction) -> RectF {
        let (kw, kh) = match state {
            Interaction::Rest => KNOB_REST,
            Interaction::Hover => KNOB_HOVER,
            Interaction::Pressed => KNOB_PRESSED,
        };
        let (kw, kh) = (kw * self.s, kh * self.s);
        let t = self.track();
        let inset = (t.h - kh) / 2.0;
        let off_left = t.x + inset;
        let on_left = t.x + t.w - inset - kw;
        RectF { x: lerp(off_left, on_left, pos.clamp(0.0, 1.0)), y: t.y + inset, w: kw, h: kh }
    }

    /// The focus ring's outline: the whole control window (it is drawn as a 2 DIP stroke).
    pub fn focus_ring(&self) -> RectF {
        let (cw, ch) = self.control_size();
        RectF { x: 0.0, y: 0.0, w: cw as f32, h: ch as f32 }
    }

    /// Whether the client point `(x, y)` is on the track (a pill: the ends are semicircles).
    pub fn hit_track(&self, x: f32, y: f32) -> bool {
        let t = self.track();
        if x < t.x || x >= t.x + t.w || y < t.y || y >= t.y + t.h {
            return false;
        }
        let r = t.h / 2.0;
        let cy = t.y + r;
        let cx = if x < t.x + r {
            t.x + r
        } else if x > t.x + t.w - r {
            t.x + t.w - r
        } else {
            return true;
        };
        (x - cx).powi(2) + (y - cy).powi(2) <= r * r
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ------------------------------------------------------------------ animation

/// Cubic ease-out: fast start, soft landing.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// The knob position `elapsed_ms` into a slide from `from` to `to`; `(position, finished)`.
pub fn slide(from: f32, to: f32, elapsed_ms: u32) -> (f32, bool) {
    let t = (elapsed_ms as f32 / ANIM_MS as f32).min(1.0);
    (lerp(from, to, ease_out(t)), elapsed_ms >= ANIM_MS)
}

// ------------------------------------------------------------------ colours

/// `0xAARRGGBB` (GDI+).
const fn argb(a: u8, rgb: u32) -> u32 {
    (a as u32) << 24 | (rgb & 0x00FF_FFFF)
}

/// Windows 11's default dark-mode accent (`SystemAccentColorLight2`).
pub const FALLBACK_ACCENT: u32 = 0x4C_C2_FF;

/// Below this HSL saturation the system accent is a grey (Windows' "dark grey" accents)
/// and an ON switch would read as OFF: the app's accent takes its place.
pub const MIN_ACCENT_SATURATION: f32 = 0.25;

/// The accent the controls paint with (`0xRRGGBB`): the system's, unless it is a grey;
/// then the app's own accent (`config.accent`), unless that is grey too (Graphite, album
/// art); then [`FALLBACK_ACCENT`].
pub fn effective_accent(system: u32, app: Option<u32>) -> u32 {
    let colourful = |c: &u32| rgb_to_hsl(*c).1 >= MIN_ACCENT_SATURATION;
    Some(system).filter(colourful).or(app.filter(colourful)).unwrap_or(FALLBACK_ACCENT)
}

/// `(r, g, b)` in 0..=1 to `0xRRGGBB`.
pub fn rgb_u32((r, g, b): (f64, f64, f64)) -> u32 {
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    ch(r) << 16 | ch(g) << 8 | ch(b)
}

/// `DwmGetColorizationColor` result (`0xAARRGGBB`) to the `0xRRGGBB` accent.
pub fn from_colorization(c: u32) -> u32 {
    c & 0x00FF_FFFF
}

/// The accent as a dark theme paints it (`SystemAccentColorLight2`): same hue and
/// saturation, lightened to about 64 % so black text reads on it. The system's own
/// palette gives `#0078D4 -> #4CC2FF` and `#4C4A48 -> #A6A5A1`; this reproduces both
/// to within a few units per channel.
pub fn accent_fill(base: u32) -> u32 {
    let (h, s, l) = rgb_to_hsl(base);
    hsl_to_rgb(h, s, l.max(0.645))
}

/// The knob colour on an accent fill: black or white, whichever contrasts more.
pub fn on_accent_ink(fill: u32) -> u32 {
    let lin = |c: u32| {
        let c = (c & 0xFF) as f32 / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = 0.2126 * lin(fill >> 16) + 0.7152 * lin(fill >> 8) + 0.0722 * lin(fill);
    if l >= 0.179 {
        0x00_00_00
    } else {
        0xFF_FF_FF
    }
}

fn rgb_to_hsl(rgb: u32) -> (f32, f32, f32) {
    let (r, g, b) = (((rgb >> 16) & 0xFF) as f32 / 255.0, ((rgb >> 8) & 0xFF) as f32 / 255.0, (rgb & 0xFF) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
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
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h / 60.0).rem_euclid(6.0);
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let ch = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    ch(r) << 16 | ch(g) << 8 | ch(b)
}

/// Fill, outline and knob of the switch, `0xAARRGGBB` (alpha 0 = not drawn).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub fill: u32,
    pub stroke: u32,
    pub knob: u32,
}

/// The Windows 11 dark-theme switch palette, over a `#2B2B2B` card.
/// `accent` is `0xRRGGBB` (the system accent, or [`FALLBACK_ACCENT`]).
pub fn colors(on: bool, enabled: bool, state: Interaction, accent: u32) -> Colors {
    const WHITE: u32 = 0xFF_FF_FF;
    match (on, enabled) {
        (true, true) => {
            let fill = accent_fill(accent);
            // Accent at 100 / 90 / 80 % (default / hover / pressed).
            let alpha = match state {
                Interaction::Rest => 255,
                Interaction::Hover => 230,
                Interaction::Pressed => 204,
            };
            Colors { fill: argb(alpha, fill), stroke: 0, knob: argb(255, on_accent_ink(fill)) }
        }
        (true, false) => Colors { fill: argb(0x28, WHITE), stroke: 0, knob: argb(0x87, WHITE) },
        (false, true) => Colors {
            fill: argb(
                match state {
                    Interaction::Rest => 0,
                    Interaction::Hover => 0x0F,
                    Interaction::Pressed => 0x1A,
                },
                WHITE,
            ),
            stroke: argb(0x8B, WHITE),
            knob: argb(0xC5, WHITE),
        },
        (false, false) => Colors { fill: 0, stroke: argb(0x38, WHITE), knob: argb(0x5D, WHITE) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DPIS: [u32; 6] = [96, 120, 144, 168, 192, 288];

    fn alpha(c: u32) -> u8 {
        (c >> 24) as u8
    }

    fn near(a: u32, b: u32, tol: i32) -> bool {
        [16, 8, 0].iter().all(|sh| (((a >> sh) & 0xFF) as i32 - ((b >> sh) & 0xFF) as i32).abs() <= tol)
    }

    // ---- geometry

    #[test]
    fn at_100_percent_the_switch_is_40_by_20_in_a_48_by_28_window() {
        let g = Geometry::new(96);
        assert_eq!(g.control_size(), (48, 28));
        assert_eq!(g.track_width(), 40);
        assert_eq!(g.ring_pad(), 4);
        let t = g.track();
        assert_eq!((t.x, t.y, t.w, t.h), (4.0, 4.0, 40.0, 20.0));
    }

    #[test]
    fn the_track_is_centred_and_scales_with_dpi() {
        for dpi in DPIS {
            let g = Geometry::new(dpi);
            let (cw, ch) = g.control_size();
            let t = g.track();
            assert!((t.x - (cw as f32 - t.x - t.w)).abs() < 1e-3, "dpi {dpi}: horizontal margins differ");
            assert!((t.y - (ch as f32 - t.y - t.h)).abs() < 1e-3, "dpi {dpi}: vertical margins differ");
            assert!((t.w - 40.0 * dpi as f32 / 96.0).abs() < 1e-3);
            assert!((t.w / t.h - 2.0).abs() < 1e-3, "the track stays 2:1");
        }
    }

    #[test]
    fn the_control_is_placed_with_the_track_flush_right_and_centred_in_the_row() {
        for dpi in DPIS {
            let g = Geometry::new(dpi);
            let r = g.place(1000, 200, 80);
            assert_eq!(r.right() - g.ring_pad(), 1000, "dpi {dpi}: track right edge");
            let (_, ch) = g.control_size();
            assert_eq!(r.y, 200 + (80 - ch) / 2);
        }
    }

    #[test]
    fn the_knob_sits_at_either_end_of_the_track_and_never_leaves_it() {
        for dpi in DPIS {
            let g = Geometry::new(dpi);
            let t = g.track();
            for state in [Interaction::Rest, Interaction::Hover, Interaction::Pressed] {
                let (off, on) = (g.knob(0.0, state), g.knob(1.0, state));
                assert!(off.x > t.x && on.x + on.w < t.x + t.w, "{state:?} dpi {dpi}");
                assert!(off.y >= t.y && off.y + off.h <= t.y + t.h);
                // Same inset at both ends.
                assert!((off.x - t.x - (t.x + t.w - on.x - on.w)).abs() < 1e-3, "{state:?} dpi {dpi}");
                assert!(on.x > off.x);
                // Vertically centred.
                assert!((off.y - t.y - (t.y + t.h - off.y - off.h)).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn the_knob_grows_under_the_pointer_and_stretches_when_pressed() {
        let g = Geometry::new(96);
        let (rest, hover, pressed) = (g.knob(0.0, Interaction::Rest), g.knob(0.0, Interaction::Hover), g.knob(0.0, Interaction::Pressed));
        assert_eq!((rest.w, rest.h), (12.0, 12.0));
        assert_eq!((hover.w, hover.h), (14.0, 14.0));
        assert_eq!((pressed.w, pressed.h), (17.0, 14.0));
        // Off end: left edges anchored; on end: right edges anchored.
        let t = g.track();
        assert_eq!(g.knob(0.0, Interaction::Rest).x, t.x + 4.0);
        assert_eq!(g.knob(0.0, Interaction::Hover).x, t.x + 3.0);
        let on = g.knob(1.0, Interaction::Pressed);
        assert_eq!(on.x + on.w, t.x + t.w - 3.0);
    }

    #[test]
    fn knob_position_is_linear_and_clamped() {
        let g = Geometry::new(96);
        let (a, b) = (g.knob(0.0, Interaction::Rest).x, g.knob(1.0, Interaction::Rest).x);
        assert_eq!(g.knob(0.5, Interaction::Rest).x, (a + b) / 2.0);
        assert_eq!(g.knob(-3.0, Interaction::Rest).x, a);
        assert_eq!(g.knob(7.0, Interaction::Rest).x, b);
    }

    #[test]
    fn hit_test_follows_the_pill_not_its_bounding_box() {
        let g = Geometry::new(96);
        let t = g.track();
        // Centre, middle of either half.
        assert!(g.hit_track(t.x + t.w / 2.0, t.y + t.h / 2.0));
        assert!(g.hit_track(t.x + 5.0, t.y + t.h / 2.0));
        assert!(g.hit_track(t.x + t.w - 5.0, t.y + t.h / 2.0));
        // The very corners of the bounding box are outside the rounded ends.
        assert!(!g.hit_track(t.x + 0.5, t.y + 0.5));
        assert!(!g.hit_track(t.x + t.w - 0.5, t.y + t.h - 0.5));
        // Outside the track altogether, including the focus-ring margin.
        assert!(!g.hit_track(1.0, 1.0));
        assert!(!g.hit_track(t.x - 1.0, t.y + t.h / 2.0));
        assert!(!g.hit_track(t.x + t.w / 2.0, t.y + t.h + 1.0));
        assert!(!g.hit_track(t.x + t.w + 0.5, t.y + t.h / 2.0));
    }

    #[test]
    fn hit_test_holds_at_every_dpi() {
        for dpi in DPIS {
            let g = Geometry::new(dpi);
            let t = g.track();
            assert!(g.hit_track(t.x + t.w / 2.0, t.y + t.h / 2.0), "dpi {dpi}");
            assert!(!g.hit_track(t.x - 2.0, t.y + t.h / 2.0), "dpi {dpi}");
        }
    }

    #[test]
    fn the_focus_ring_encloses_the_track_with_room_for_its_stroke() {
        let g = Geometry::new(96);
        let (ring, t) = (g.focus_ring(), g.track());
        assert!(ring.x + 2.0 <= t.x - 2.0 + 1e-3, "2 DIP stroke + 2 DIP clearance");
        assert!(ring.x + ring.w - 2.0 >= t.x + t.w + 2.0 - 1e-3);
        assert!(ring.y + 2.0 <= t.y - 2.0 + 1e-3 && ring.y + ring.h - 2.0 >= t.y + t.h + 2.0 - 1e-3);
    }

    // ---- animation

    #[test]
    fn the_slide_is_short_and_lands_exactly() {
        const { assert!(ANIM_MS <= 150, "the brief caps the slide at 150 ms") };
        assert_eq!(slide(0.0, 1.0, 0), (0.0, false));
        assert_eq!(slide(0.0, 1.0, ANIM_MS), (1.0, true));
        assert_eq!(slide(1.0, 0.0, ANIM_MS + 500), (0.0, true));
    }

    #[test]
    fn the_slide_is_monotonic_and_eases_out() {
        let mut last = 0.0;
        for ms in (0..=ANIM_MS).step_by(5) {
            let (p, _) = slide(0.0, 1.0, ms);
            assert!(p >= last && (0.0..=1.0).contains(&p));
            last = p;
        }
        // Ease-out: more than half way by half time.
        assert!(slide(0.0, 1.0, ANIM_MS / 2).0 > 0.5);
        // A reversed slide stays between its ends.
        let (p, _) = slide(0.8, 0.2, ANIM_MS / 3);
        assert!((0.2..0.8).contains(&p));
    }

    #[test]
    fn easing_is_clamped() {
        assert_eq!(ease_out(-1.0), 0.0);
        assert_eq!(ease_out(2.0), 1.0);
    }

    // ---- colours

    #[test]
    fn accent_is_lightened_like_the_systems_light2() {
        // Windows' own palette: default blue and this machine's graphite.
        assert!(near(accent_fill(0x00_78_D4), 0x4C_C2_FF, 24), "{:06X}", accent_fill(0x00_78_D4));
        assert!(near(accent_fill(0x4C_4A_48), 0xA6_A5_A1, 8), "{:06X}", accent_fill(0x4C_4A_48));
        // Already light accents are kept; black becomes a neutral grey.
        assert_eq!(accent_fill(0xE0_E0_E0), 0xE0_E0_E0);
        let grey = accent_fill(0x00_00_00);
        assert!(((grey >> 16) & 0xFF) == (grey & 0xFF) && (grey & 0xFF) > 0x90);
    }

    #[test]
    fn a_grey_system_accent_gives_way_to_the_apps() {
        let grey = 0x4C_4A_48;
        let blue = 0x00_78_D4;
        let pink = rgb_u32((1.0, 0.18, 0.47));
        assert_eq!(effective_accent(blue, Some(pink)), blue, "a real system accent wins");
        assert_eq!(effective_accent(grey, Some(pink)), pink);
        assert_eq!(effective_accent(grey, None), FALLBACK_ACCENT);
        assert_eq!(effective_accent(grey, Some(0x8E_8E_93)), FALLBACK_ACCENT, "graphite is grey too");
        assert_eq!(rgb_u32((1.0, 0.0, 0.5)), 0xFF_00_80);
    }

    #[test]
    fn the_fallback_accent_is_windows_11_dark_blue() {
        assert_eq!(FALLBACK_ACCENT, 0x4CC2FF);
        assert_eq!(from_colorization(0xC4_4C_4A_48), 0x4C_4A_48);
    }

    #[test]
    fn the_knob_ink_contrasts_with_the_fill() {
        assert_eq!(on_accent_ink(0x4C_C2_FF), 0x000000);
        assert_eq!(on_accent_ink(0xA6_A5_A1), 0x000000);
        assert_eq!(on_accent_ink(0x10_20_60), 0xFFFFFF);
    }

    #[test]
    fn an_on_switch_is_filled_with_the_accent_and_has_no_outline() {
        let c = colors(true, true, Interaction::Rest, 0x00_78_D4);
        assert_eq!(c.fill & 0xFF_FFFF, accent_fill(0x00_78_D4));
        assert_eq!(alpha(c.fill), 255);
        assert_eq!(c.stroke, 0);
        assert_eq!(c.knob, 0xFF_00_00_00);
    }

    #[test]
    fn hover_and_press_soften_the_on_fill() {
        let a = |s| alpha(colors(true, true, s, FALLBACK_ACCENT).fill);
        assert!(a(Interaction::Rest) > a(Interaction::Hover) && a(Interaction::Hover) > a(Interaction::Pressed));
    }

    #[test]
    fn an_off_switch_is_an_outline_with_a_light_knob() {
        let c = colors(false, true, Interaction::Rest, FALLBACK_ACCENT);
        assert_eq!(alpha(c.fill), 0, "transparent track");
        assert!(alpha(c.stroke) > 0x60, "visible outline");
        assert!(alpha(c.knob) > 0xA0);
        // Hover and press tint the empty track.
        let hover = colors(false, true, Interaction::Hover, FALLBACK_ACCENT);
        let press = colors(false, true, Interaction::Pressed, FALLBACK_ACCENT);
        assert!(alpha(hover.fill) > 0 && alpha(press.fill) > alpha(hover.fill));
    }

    #[test]
    fn disabled_switches_are_dimmed() {
        let on = colors(true, true, Interaction::Rest, FALLBACK_ACCENT);
        let on_off = colors(true, false, Interaction::Rest, FALLBACK_ACCENT);
        assert_ne!(on_off.fill & 0xFF_FFFF, on.fill & 0xFF_FFFF, "no accent when disabled");
        assert!(alpha(on_off.fill) < 0x60);
        let off = colors(false, true, Interaction::Rest, FALLBACK_ACCENT);
        let off_off = colors(false, false, Interaction::Rest, FALLBACK_ACCENT);
        assert!(alpha(off_off.stroke) < alpha(off.stroke));
        assert!(alpha(off_off.knob) < alpha(off.knob));
        // Hover / press do not light up a disabled switch.
        assert_eq!(colors(false, false, Interaction::Hover, FALLBACK_ACCENT), off_off);
        assert_eq!(colors(true, false, Interaction::Pressed, FALLBACK_ACCENT), on_off);
    }
}
