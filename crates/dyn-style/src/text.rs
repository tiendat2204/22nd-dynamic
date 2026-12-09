//! Text roles: one size / weight / alpha per kind of label.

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
    pub alpha: f64,
    /// Monospaced digits (clocks, timers).
    pub mono_digits: bool,
}

const fn t(size: f64, weight: Weight, alpha: f64) -> TextStyle {
    TextStyle { size, weight, alpha, mono_digits: false }
}

const fn mono(size: f64, alpha: f64) -> TextStyle {
    TextStyle { size, weight: Weight::Medium, alpha, mono_digits: true }
}

pub const fn style(role: TextRole) -> TextStyle {
    match role {
        TextRole::Clock => mono(12.0, 0.9),
        TextRole::Compact => t(12.0, Weight::Medium, 0.9),
        TextRole::Title => t(15.0, Weight::Semibold, 0.96),
        TextRole::Artist => t(13.0, Weight::Medium, 0.6),
        // Both apps draw the source label in Medium today.
        TextRole::Source => t(11.0, Weight::Medium, 0.45),
        TextRole::Times => mono(11.0, 0.55),
        TextRole::Lyric => t(13.0, Weight::Semibold, 0.85),
        // Both apps draw the activity text at 0.95 today.
        TextRole::Activity => t(12.0, Weight::Semibold, 0.95),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_semibold_15() {
        let s = style(TextRole::Title);
        assert_eq!((s.size, s.weight, s.alpha, s.mono_digits), (15.0, Weight::Semibold, 0.96, false));
    }

    #[test]
    fn mono_roles_are_medium() {
        assert_eq!(style(TextRole::Clock).weight, Weight::Medium);
        assert_eq!(style(TextRole::Times).weight, Weight::Medium);
    }

    #[test]
    fn clock_and_times_are_mono() {
        assert!(style(TextRole::Clock).mono_digits);
        assert!(style(TextRole::Times).mono_digits);
        assert!(!style(TextRole::Compact).mono_digits);
    }
}
