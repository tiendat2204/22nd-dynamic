//! Rex's status vocabulary for activities, alert cards and banners:
//! working, blocked (waits for the user), done, error. Each has one glyph,
//! one tint and one symbol effect, the same on both platforms.

use crate::look::{white, Label, SYSTEM_GREEN, SYSTEM_RED};
use crate::symbol::SymbolEffect;

/// Needs-attention blue (Rex's badge dot on dark, `#77aff7`).
pub const ATTENTION_BLUE: (f64, f64, f64) = (0.467, 0.686, 0.969);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    /// Running (working dots, or a progress pie with a percentage).
    Working,
    /// Waiting for the user (permission, question, sign-in): its message
    /// replaces the title.
    Blocked,
    /// Finished, not seen yet.
    Done,
    /// Failed, not seen yet.
    Error,
}

impl Status {
    pub const ALL: [Status; 4] = [Self::Working, Self::Blocked, Self::Done, Self::Error];

    /// SF Symbol name (Windows maps it to Segoe Fluent Icons in `icons.rs`).
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Working => "ellipsis",
            Self::Blocked => "exclamationmark.circle.fill",
            Self::Done => "checkmark.circle.fill",
            Self::Error => "xmark.circle.fill",
        }
    }

    /// Glyph tint, sRGB + alpha: working stays neutral (shape and motion
    /// carry it, as in Rex), the others take their colour.
    pub const fn tint(self) -> (f64, f64, f64, f64) {
        let c = match self {
            Self::Working => return white(Label::Secondary),
            Self::Blocked => ATTENTION_BLUE,
            Self::Done => SYSTEM_GREEN,
            Self::Error => SYSTEM_RED,
        };
        (c.0, c.1, c.2, 1.0)
    }

    /// The glyph's effect on arrival (pulse: for as long as it lasts).
    pub const fn effect(self) -> SymbolEffect {
        match self {
            Self::Working => SymbolEffect::Pulse,
            Self::Blocked | Self::Done => SymbolEffect::Bounce,
            Self::Error => SymbolEffect::Wiggle,
        }
    }

    /// Sort key, most urgent first: blocked, error, done, working.
    pub const fn priority(self) -> u8 {
        match self {
            Self::Blocked => 0,
            Self::Error => 1,
            Self::Done => 2,
            Self::Working => 3,
        }
    }

    /// Stays until seen (done, error); working / blocked end with their record.
    pub const fn persists(self) -> bool {
        matches!(self, Self::Done | Self::Error)
    }

    /// i18n key of the status's name.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Working => "status.working",
            Self::Blocked => "status.blocked",
            Self::Done => "status.done",
            Self::Error => "status.error",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_vocabulary() {
        assert_eq!(Status::ALL, [Status::Working, Status::Blocked, Status::Done, Status::Error]);
        assert_eq!(Status::ALL.map(Status::symbol), ["ellipsis", "exclamationmark.circle.fill", "checkmark.circle.fill", "xmark.circle.fill"]);
        assert_eq!(Status::Working.tint(), white(Label::Secondary));
        let rgb = |c: (f64, f64, f64, f64)| (c.0, c.1, c.2);
        assert_eq!(rgb(Status::Blocked.tint()), ATTENTION_BLUE);
        assert_eq!(rgb(Status::Done.tint()), SYSTEM_GREEN);
        assert_eq!(rgb(Status::Error.tint()), SYSTEM_RED);
        // Rex's activity order: blocked → error → done → working.
        let mut by_priority = Status::ALL;
        by_priority.sort_by_key(|s| s.priority());
        assert_eq!(by_priority, [Status::Blocked, Status::Error, Status::Done, Status::Working]);
        // Done / error stay until seen; working / blocked end with their record.
        assert_eq!(Status::ALL.map(Status::persists), [false, false, true, true]);
        assert_eq!(Status::ALL.map(Status::effect), [
            SymbolEffect::Pulse,
            SymbolEffect::Bounce,
            SymbolEffect::Bounce,
            SymbolEffect::Wiggle,
        ]);
        assert_eq!(Status::ALL.map(Status::key), ["status.working", "status.blocked", "status.done", "status.error"]);
    }

    #[test]
    fn every_status_has_a_string() {
        for s in Status::ALL {
            assert!(dyn_settings::i18n::has_key(s.key()), "{s:?}");
        }
    }
}
