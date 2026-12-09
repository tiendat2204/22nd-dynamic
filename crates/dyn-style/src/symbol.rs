//! Symbol effects (SF Symbols on macOS 14+, emulated with sprites on
//! Windows): their timing and amplitude, and when the motion budget allows
//! them.

use crate::spring::Springs;

/// The effects the island uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolEffect {
    /// One glyph swaps for another (play ⇄ pause, mute ⇄ unmute): the old
    /// one shrinks and fades out, the new one springs in from the same scale.
    Replace,
    /// Arrival / attention: a jump in scale, springing back (`Springs::pop`).
    Bounce,
    /// An ongoing state (working, recording): opacity breathes, forever.
    Pulse,
    /// Something ended and wants a look (timer done, error): a short shake.
    Wiggle,
}

/// Timing and amplitude of one [`SymbolEffect`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SymbolTiming {
    /// Seconds: the outgoing half of a replace, the whole bounce / wiggle,
    /// or one period of a pulse.
    pub duration: f64,
    /// Scale at the far end (replace: outgoing / incoming start; bounce: peak).
    pub scale: f64,
    /// Opacity at the far end (replace: 0; pulse: the trough).
    pub opacity: f64,
    /// Wiggle amplitude, degrees either side.
    pub angle_deg: f64,
    /// Wiggle swings (left-right counts one).
    pub swings: u32,
    /// Repeats until stopped (pulse).
    pub looping: bool,
}

const NONE: SymbolTiming = SymbolTiming { duration: 0.0, scale: 1.0, opacity: 1.0, angle_deg: 0.0, swings: 0, looping: false };

impl SymbolEffect {
    pub const ALL: [SymbolEffect; 4] = [Self::Replace, Self::Bounce, Self::Pulse, Self::Wiggle];

    /// The effect's timing table.
    pub const fn timing(self) -> SymbolTiming {
        match self {
            // Out: 0.12 s ease to 0.6 / transparent; in: `Springs::expand` from 0.6.
            Self::Replace => SymbolTiming { duration: 0.12, scale: 0.6, opacity: 0.0, ..NONE },
            // Peak `timing::ATTENTION.scale`, back on `Springs::pop`.
            Self::Bounce => SymbolTiming { duration: 0.5, scale: crate::timing::ATTENTION.scale, ..NONE },
            Self::Pulse => SymbolTiming { duration: 1.2, opacity: 0.5, looping: true, ..NONE },
            Self::Wiggle => SymbolTiming { duration: 0.6, angle_deg: 10.0, swings: 3, ..NONE },
        }
    }

    /// Whether the effect runs under `springs`. Replace always does (a plain
    /// cross-fade on the fade path); bounce and wiggle are elastic extras;
    /// pulse is a decorative loop (paused under low power).
    pub fn allowed(self, springs: &Springs) -> bool {
        match self {
            Self::Replace => true,
            Self::Bounce | Self::Wiggle => springs.elastic,
            Self::Pulse => springs.loops,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::{springs_for, MotionStyle};

    #[test]
    fn timing_table() {
        let r = SymbolEffect::Replace.timing();
        assert_eq!((r.duration, r.scale, r.opacity, r.looping), (0.12, 0.6, 0.0, false));
        let b = SymbolEffect::Bounce.timing();
        assert_eq!((b.scale, b.opacity), (crate::timing::ATTENTION.scale, 1.0));
        let p = SymbolEffect::Pulse.timing();
        assert_eq!((p.duration, p.opacity, p.scale, p.looping), (1.2, 0.5, 1.0, true));
        let w = SymbolEffect::Wiggle.timing();
        assert_eq!((w.duration, w.angle_deg, w.swings), (0.6, 10.0, 3));
        for e in SymbolEffect::ALL {
            let t = e.timing();
            // Apple: Live Activity animations stay under 2 s.
            assert!(t.duration > 0.0 && t.duration < 2.0, "{e:?}");
            assert!(t.scale > 0.0 && t.scale <= 1.15, "{e:?}");
            assert!((0.0..=1.0).contains(&t.opacity), "{e:?}");
        }
    }

    #[test]
    fn budget_gates_the_effects() {
        let all = |s: &Springs| SymbolEffect::ALL.map(|e| e.allowed(s));
        assert_eq!(all(&springs_for(MotionStyle::Natural, false, false)), [true; 4]);
        // Reduce Motion / Off: replace cross-fades, pulse still breathes, no bounce / wiggle.
        assert_eq!(all(&springs_for(MotionStyle::Off, false, false)), [true, false, true, false]);
        assert_eq!(all(&springs_for(MotionStyle::Snappy, true, false)), [true, false, true, false]);
        // Low power: no loops.
        assert_eq!(all(&springs_for(MotionStyle::Natural, false, true)), [true, true, false, true]);
    }
}
