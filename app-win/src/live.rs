//! Activity liveliness decisions (pure, no Windows types): how the level
//! number rolls. What a screen reader hears is `dyn_style::speech` (shared
//! with macOS); the attention bounce is cued by `split::Cues`.
//!
//! - **Roll reset** ([`arrives`]): the level value jumps (no roll) when the
//!   island showed no activity before or one of another kind (volume →
//!   brightness); level ticks of the same kind roll.
//! - **Roll** (`timing::ROLL`): the level value pushes out up while rising
//!   and down while falling; within `ROLL.coalesce` of the last roll the
//!   running one is retargeted in place (no pile-up); a plain cross-fade
//!   under reduce motion.

use dyn_style::timing::ROLL;

pub use dyn_style::speech::kind;

/// The roll starts afresh (the value jumps): the island showed no activity
/// (`shown` = `None`) or one of another kind.
pub fn arrives(shown: Option<&str>, icon: &str) -> bool {
    shown != Some(kind(icon))
}

/// How the level value changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Roll {
    /// Set at once (first value of an arrival, or nothing to show moving).
    Jump,
    /// Within `ROLL.coalesce` of the last roll: swap the incoming text in
    /// place and let the running roll finish.
    InPlace,
    /// Cross-fade (reduce motion).
    Fade,
    /// Rising: old value out to the top, new one in from below.
    Up,
    /// Falling: old value out to the bottom, new one in from above.
    Down,
}

/// The roll from the level shown (`prev`, `None` on arrival) to `next`;
/// `since_last` = seconds since the last roll started (`None`: none yet).
pub fn roll(prev: Option<f32>, next: f32, since_last: Option<f64>, reduce_motion: bool) -> Roll {
    let Some(prev) = prev else { return Roll::Jump };
    if percent(prev) == percent(next) {
        return Roll::Jump;
    }
    if since_last.is_some_and(|s| s < ROLL.coalesce) {
        return Roll::InPlace;
    }
    if reduce_motion {
        Roll::Fade
    } else if next > prev {
        Roll::Up
    } else {
        Roll::Down
    }
}

/// A level 0..=1 as a whole percentage (what the value label shows).
pub fn percent(level: f32) -> u32 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roll_resets_only_on_a_kind_change() {
        assert!(arrives(None, "speaker.wave.1.fill"), "first activity");
        assert!(!arrives(Some("speaker"), "speaker.wave.3.fill"), "level tick");
        assert!(!arrives(Some("speaker"), "speaker.slash.fill"), "mute is the same kind");
        assert!(arrives(Some("speaker"), "sun.max.fill"), "kind change");
    }

    #[test]
    fn roll_direction_follows_the_value() {
        assert_eq!(roll(None, 0.5, None, false), Roll::Jump, "arrival sets the value");
        assert_eq!(roll(Some(0.5), 0.5625, None, false), Roll::Up);
        assert_eq!(roll(Some(0.5625), 0.5, Some(1.0), false), Roll::Down);
        assert_eq!(roll(Some(0.5), 0.501, None, false), Roll::Jump, "same percentage");
        assert_eq!(roll(Some(0.5), 0.6, None, true), Roll::Fade, "reduce motion");
    }

    #[test]
    fn rapid_ticks_coalesce_into_the_running_roll() {
        let quick = ROLL.coalesce * 0.5;
        assert_eq!(roll(Some(0.5), 0.6, Some(quick), false), Roll::InPlace);
        assert_eq!(roll(Some(0.5), 0.6, Some(quick), true), Roll::InPlace);
        assert_eq!(roll(Some(0.5), 0.6, Some(ROLL.coalesce), false), Roll::Up);
    }
}
