//! Animation timings (seconds), shared by both apps.

/// Outgoing mode content fades out this fast.
pub const CONTENT_OUT: f64 = 0.10;
/// Incoming mode content fades in over this long…
pub const CONTENT_IN: f64 = 0.28;
/// …after waiting for the shape to start opening.
pub const CONTENT_IN_DELAY: f64 = 0.10;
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

/// Text transition length for a speed multiplier (1 = normal, higher = faster).
/// Speed is floored at 0.1; a non-finite speed counts as 1.
pub fn text_transition(speed: f64) -> f64 {
    let speed = if speed.is_finite() { speed } else { 1.0 };
    TEXT_TRANSITION / speed.max(0.1)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
