//! Text roles: one size / weight / alpha per kind of label.

use crate::look::Label;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Clock,
    Compact,
    Title,
    Artist,
    Source,
    Times,
    Lyric,
    Activity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f64,
    pub weight: Weight,
    /// White alpha, always one of [`Label`]'s.
    pub alpha: f64,
    /// Monospaced digits (clocks, timers).
    pub mono_digits: bool,
    /// Letter spacing in points (see [`tracking`]).
    pub tracking: f64,
    /// Drawn in all caps.
    pub caps: bool,
}

/// Letter spacing (points) for a style: all caps +0.5 pt; display sizes
/// (≥ 20 pt) tighten by 0.3 % of the size; body text 0.
pub const fn tracking(size: f64, caps: bool) -> f64 {
    if caps {
        0.5
    } else if size >= 20.0 {
        -0.003 * size
    } else {
        0.0
    }
}

const fn t(size: f64, weight: Weight, label: Label) -> TextStyle {
    TextStyle { size, weight, alpha: label.alpha(), mono_digits: false, tracking: tracking(size, false), caps: false }
}

const fn mono(size: f64, label: Label) -> TextStyle {
    TextStyle { mono_digits: true, ..t(size, Weight::Medium, label) }
}

/// Small all-caps label (source eyebrow, timer caption "FOCUS · 25 MIN"):
/// 11 pt Semibold, Tertiary, +0.5 pt tracking.
pub const CAPS: TextStyle =
    TextStyle { caps: true, tracking: tracking(11.0, true), ..t(11.0, Weight::Semibold, Label::Tertiary) };

/// Small sentence-case caption (the timer's status line, System row names):
/// 12 pt Medium, Secondary — the muted grey under a primary value, no caps.
pub const CAPTION: TextStyle = t(12.0, Weight::Medium, Label::Secondary);

pub const fn style(role: TextRole) -> TextStyle {
    match role {
        TextRole::Clock => mono(12.0, Label::Primary),
        TextRole::Compact => t(12.0, Weight::Medium, Label::Primary),
        TextRole::Title => t(15.0, Weight::Semibold, Label::Primary),
        TextRole::Artist => t(13.0, Weight::Medium, Label::Secondary),
        // The player's name above the title: sentence case, muted (as
        // Control Center names the app; no tracked caps eyebrow).
        TextRole::Source => t(11.0, Weight::Medium, Label::Tertiary),
        TextRole::Times => mono(11.0, Label::Secondary),
        TextRole::Lyric => t(13.0, Weight::Semibold, Label::Primary),
        // The compact pill's trailing text ("in 2 min", the level value):
        // monospaced digits like the clock and the timer wing, so a ticking
        // countdown never jitters.
        TextRole::Activity => mono(12.0, Label::Primary),
    }
}

/// An activity level (0..=1: volume, brightness, battery) as the whole-percent
/// value shown beside its bar ("62"), clamped.
pub fn level_value(level: f32) -> String {
    format!("{}", (level.clamp(0.0, 1.0) * 100.0).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_value_is_a_whole_clamped_percent() {
        assert_eq!(level_value(0.62), "62");
        assert_eq!(level_value(0.625), "63");
        assert_eq!(level_value(1.0), "100");
        assert_eq!(level_value(1.4), "100");
        assert_eq!(level_value(-0.2), "0");
        assert_eq!(level_value(0.005), "1");
    }

    use crate::look::Label;

    const ROLES: [TextRole; 8] = [
        TextRole::Clock,
        TextRole::Compact,
        TextRole::Title,
        TextRole::Artist,
        TextRole::Source,
        TextRole::Times,
        TextRole::Lyric,
        TextRole::Activity,
    ];

    #[test]
    fn title_is_semibold_15() {
        let s = style(TextRole::Title);
        assert_eq!((s.size, s.weight, s.alpha, s.mono_digits), (15.0, Weight::Semibold, 0.92, false));
    }

    #[test]
    fn every_role_on_the_label_ramp() {
        use TextRole::*;
        let want = |r| match r {
            Clock | Compact | Title | Lyric | Activity => Label::Primary,
            Artist | Times => Label::Secondary,
            Source => Label::Tertiary,
        };
        for r in ROLES {
            assert_eq!(style(r).alpha, want(r).alpha(), "{r:?}");
        }
        assert_eq!(CAPS.alpha, Label::Tertiary.alpha());
    }

    #[test]
    fn island_text_is_medium_plus_and_at_least_10pt() {
        for r in ROLES {
            let s = style(r);
            assert!(s.size >= 10.0, "{r:?}");
            assert_ne!(s.weight, Weight::Regular, "{r:?}");
        }
    }

    #[test]
    fn tracking_rule() {
        assert_eq!(tracking(11.0, true), 0.5);
        assert_eq!(tracking(13.0, false), 0.0);
        assert!((tracking(50.0, false) - -0.15).abs() < 1e-12);
        assert!((tracking(20.0, false) - -0.06).abs() < 1e-12);
        for r in ROLES {
            let s = style(r);
            assert_eq!(s.tracking, tracking(s.size, s.caps), "{r:?}");
        }
        assert_eq!(CAPS.tracking, tracking(CAPS.size, true));
    }

    #[test]
    fn source_is_a_muted_sentence_case_line() {
        let s = style(TextRole::Source);
        assert_eq!((s.size, s.weight, s.caps, s.tracking), (11.0, Weight::Medium, false, 0.0));
        assert_eq!(s.alpha, Label::Tertiary.alpha());
    }

    #[test]
    fn caption_is_sentence_case_secondary() {
        assert_eq!((CAPTION.size, CAPTION.weight, CAPTION.caps, CAPTION.tracking), (12.0, Weight::Medium, false, 0.0));
        assert_eq!(CAPTION.alpha, Label::Secondary.alpha());
    }

    #[test]
    fn mono_roles_are_medium() {
        assert_eq!(style(TextRole::Clock).weight, Weight::Medium);
        assert_eq!(style(TextRole::Times).weight, Weight::Medium);
    }

    #[test]
    fn clock_and_times_are_mono() {
        assert!(style(TextRole::Activity).mono_digits);
        assert!(style(TextRole::Clock).mono_digits);
        assert!(style(TextRole::Times).mono_digits);
        assert!(!style(TextRole::Compact).mono_digits);
    }
}
