//! Activity liveliness decisions (pure, no Windows types): how the level
//! number rolls. What a screen reader hears is `dyn_style::speech` (shared
//! with macOS); the attention bounce is cued by `split::Cues`.
//!
//! - **Roll reset** ([`arrives`]): the level value jumps (no roll) when the
//!   island showed no activity before or one of another kind (volume →
//!   brightness); level ticks of the same kind roll.
//! - **Roll**: the changed digits roll ([`crate::digits`]), up while the
//!   level rises.

pub use dyn_style::speech::kind;

/// The roll starts afresh (the value jumps): the island showed no activity
/// (`shown` = `None`) or one of another kind.
pub fn arrives(shown: Option<&str>, icon: &str) -> bool {
    shown != Some(kind(icon))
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
}
