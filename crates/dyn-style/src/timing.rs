//! Animation timings (seconds), shared by both apps.

/// Mode-content transition: old content scales/fades out, new content in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentTransition {
    pub out_duration: f64,
    pub in_duration: f64,
    pub in_delay: f64,
    /// Scale of content at the faded end.
    pub scale: f64,
    /// Blur radius at the faded end (applied on macOS only).
    pub blur: f64,
}

pub const CONTENT: ContentTransition = ContentTransition {
    out_duration: 0.12,
    in_duration: 0.30,
    in_delay: 0.08,
    scale: 0.96,
    blur: 6.0,
};

/// Press feedback on buttons; release springs back with `Spring::SNAPPY`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub scale: f64,
    pub opacity: f64,
    /// Seconds to press down.
    pub down: f64,
}

pub const PRESS: Press = Press { scale: 0.92, opacity: 0.7, down: 0.08 };

/// Cross-fade length used instead of a spring under Reduce Motion.
pub const REDUCED_FADE: f64 = 0.2;

/// Black (notch merge) / glass dim cross-fade.
pub const BLACK_FADE: f64 = 0.22;
pub const BLACK_FADE_DELAY: f64 = 0.12;
/// Rim visibility fade.
pub const RIM_FADE: f64 = 0.25;
/// Rim fade-in delay when switching on.
pub const RIM_FADE_DELAY: f64 = 0.05;
/// Expanded page cross-fade.
pub const PAGE_IN: f64 = 0.22;
pub const PAGE_OUT: f64 = 0.08;
/// Delay before the page that was left is hidden.
pub const PAGE_HIDE_DELAY: f64 = 0.12;
/// Delay before a page fades in after a tab switch.
pub const PAGE_IN_DELAY: f64 = 0.06;
/// Minimal bubble fade.
pub const BUBBLE_IN: f64 = 0.25;
pub const BUBBLE_OUT: f64 = 0.18;
pub const BUBBLE_IN_DELAY: f64 = 0.06;
/// Camera / microphone dots fade.
pub const DOTS: f64 = 0.2;
/// Fade used when the island is suspended / resumed.
pub const SUSPEND: f64 = 0.2;
/// Delay before the suspended island is taken off screen (after the fade).
pub const SUSPEND_HIDE_DELAY: f64 = 0.22;
/// Lyric / title text transition at speed 1.
pub const TEXT_TRANSITION: f64 = 0.32;
/// Loop period of each equalizer bar.
pub const EQ_PERIODS: [f64; 4] = [0.42, 0.55, 0.37, 0.61];

/// Expanded-title marquee (Apple Music style), only while the title overflows
/// and never under Reduce Motion (the fade mask stays).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marquee {
    /// Seconds the title rests before (each) scroll.
    pub dwell: f64,
    /// Scroll speed, points per second.
    pub speed: f64,
    /// Gap between the end of the title and its repeat, points.
    pub gap: f64,
    /// Width of the edge fade mask, points (also the compact / lyric pill's
    /// trailing fade).
    pub fade: f64,
}

pub const MARQUEE: Marquee = Marquee { dwell: 1.5, speed: 30.0, gap: 24.0, fade: 20.0 };

/// Shared-element morph: content (art, title) follows the container this
/// long after it starts moving — 1.5 frames at 60 Hz.
pub const MORPH_CONTENT_LAG: f64 = 1.0 / 60.0 * 1.5;

/// Secondary controls (gear, unselected tabs, shelf header pills) rest dim
/// and fade up while the pointer is in their band (Rex hover-reveal). Off
/// under Increase Contrast (they stay at `shown`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub idle: crate::look::Label,
    pub shown: crate::look::Label,
    /// Fade either way, seconds.
    pub fade: f64,
    /// How far beyond a band the pointer still reveals it, points.
    pub slack: f64,
}

pub const REVEAL: Reveal = Reveal { idle: crate::look::Label::Tertiary, shown: crate::look::Label::Primary, fade: 0.15, slack: 8.0 };

/// Activity icon attention bounce: on arrival or a kind change (not on level
/// ticks) the icon jumps to `scale` and springs back to 1. None under Reduce
/// Motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attention {
    pub scale: f64,
    pub spring: crate::Spring,
}

pub const ATTENTION: Attention = Attention { scale: 1.12, spring: crate::Spring::BOUNCY };

/// Rolling level number: the old value pushes out up (rising) or down
/// (falling) as the new one pushes in; at most one roll per `coalesce`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub duration: f64,
    pub coalesce: f64,
}

pub const ROLL: Roll = Roll { duration: 0.18, coalesce: 0.05 };

/// Text transition length for a speed multiplier (1 = normal, higher = faster).
/// Speed is floored at 0.1; a non-finite speed counts as 1.
pub fn text_transition(speed: f64) -> f64 {
    let speed = if speed.is_finite() { speed } else { 1.0 };
    TEXT_TRANSITION / speed.max(0.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Spring;

    #[test]
    fn duration_follows_speed() {
        assert_eq!(text_transition(1.0), 0.32);
        assert_eq!(text_transition(2.0), 0.16);
        assert!((text_transition(0.5) - 0.64).abs() < 1e-12);
        // Floored like macOS (0.32 / max(speed, 0.1)).
        assert!((text_transition(0.0) - 3.2).abs() < 1e-12);
        assert!((text_transition(-4.0) - 3.2).abs() < 1e-12);
        assert_eq!(text_transition(f64::NAN), 0.32);
    }

    #[test]
    fn content_in_ends_before_spring_settles() {
        let end = CONTENT.in_delay + CONTENT.in_duration;
        assert!(end <= Spring::SNAPPY.duration + 0.05);
        assert!(end <= crate::Springs::NATURAL.expand.duration + 0.05);
    }

    #[test]
    fn marquee_tokens() {
        assert_eq!(MARQUEE, Marquee { dwell: 1.5, speed: 30.0, gap: 24.0, fade: 20.0 });
    }

    #[test]
    fn morph_content_lags_one_and_a_half_frames() {
        assert!((MORPH_CONTENT_LAG - 0.025).abs() < 1e-12);
        // Within Rex's "1–2 frames later" at 60 Hz.
        assert!((1.0 / 60.0..=2.0 / 60.0).contains(&MORPH_CONTENT_LAG));
    }

    #[test]
    fn liveliness_tokens() {
        use crate::look::Label;
        assert_eq!(REVEAL.idle, Label::Tertiary);
        assert_eq!(REVEAL.shown, Label::Primary);
        // Research: 120–180 ms.
        assert!((0.12..=0.18).contains(&REVEAL.fade));
        assert_eq!(REVEAL.fade, 0.15);
        assert_eq!(REVEAL.slack, 8.0);
        assert_eq!(ATTENTION, Attention { scale: 1.12, spring: Spring::BOUNCY });
        // Spec: amplitude ≤ 1.15, done well inside Apple's 2 s.
        const { assert!(ATTENTION.scale > 1.0 && ATTENTION.scale <= 1.15) };
        const { assert!(ATTENTION.spring.duration < 2.0) };
        assert_eq!(ROLL, Roll { duration: 0.18, coalesce: 0.05 });
        const { assert!(ROLL.coalesce < ROLL.duration) };
    }

    #[test]
    fn press_and_fade_tokens() {
        assert_eq!(PRESS, Press { scale: 0.92, opacity: 0.7, down: 0.08 });
        assert_eq!(REDUCED_FADE, 0.2);
    }
}
