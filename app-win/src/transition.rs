//! Text transitions for lyrics and titles (the macOS `push_transition`,
//! a `CATransition` on the label), as two compositor legs: the outgoing text
//! animates out while the incoming text animates in.
//!
//! | setting | macOS | here |
//! |---|---|---|
//! | Fade | `kCATransitionFade` | cross-fade |
//! | Slide | `kCATransitionPush`, next text in from below | old moves up and out, new comes up from below (clipped to the text box) |
//! | Wipe | `kCATransitionMoveIn` from the right | new text moves in from the right *over* the old one, which stays fully visible underneath and is hidden when the move ends |
//! | Instant | no animation | swap |
//!
//! Duration `0.32 s / transition_speed` (speed floored at 0.1), ease-in-out,
//! as on macOS. The incoming text is always drawn above the outgoing one.
//! Pure: no Windows types.

use dyn_settings::Transition;

/// macOS duration at speed 1.
pub const BASE_SECS: f64 = 0.32;

/// Transition length for a speed multiplier (1 = normal, higher = faster).
pub fn duration(speed: f64) -> f64 {
    let speed = if speed.is_finite() { speed } else { 1.0 };
    BASE_SECS / speed.max(0.1)
}

/// How a leg's opacity goes from its first to its last value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpacityCurve {
    /// Eased over the whole transition.
    Eased,
    /// Held at the first value, switched to the last one when the transition ends.
    AtEnd,
}

/// One text's animation: opacity and offset (DIPs, relative to its box) from → to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub opacity: (f32, f32),
    pub curve: OpacityCurve,
    pub from: (f32, f32),
    pub to: (f32, f32),
}

/// Outgoing and incoming legs for a text box `w × h` DIPs; `None` = swap
/// without animating.
pub fn legs(kind: Transition, w: f32, h: f32) -> Option<(Leg, Leg)> {
    let still = (0.0, 0.0);
    let eased = |opacity, from, to| Leg { opacity, curve: OpacityCurve::Eased, from, to };
    match kind {
        Transition::Instant => None,
        Transition::Fade => Some((eased((1.0, 0.0), still, still), eased((0.0, 1.0), still, still))),
        Transition::Slide => Some((eased((1.0, 1.0), still, (0.0, -h)), eased((1.0, 1.0), (0.0, h), still))),
        Transition::Wipe => Some((
            Leg { opacity: (1.0, 0.0), curve: OpacityCurve::AtEnd, from: still, to: still },
            eased((1.0, 1.0), (w, 0.0), still),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_follows_speed() {
        assert_eq!(duration(1.0), 0.32);
        assert_eq!(duration(2.0), 0.16);
        assert!((duration(0.5) - 0.64).abs() < 1e-12);
        // Floored like macOS (0.32 / max(speed, 0.1)).
        assert!((duration(0.0) - 3.2).abs() < 1e-12);
        assert!((duration(-4.0) - 3.2).abs() < 1e-12);
        assert_eq!(duration(f64::NAN), 0.32);
    }

    #[test]
    fn instant_does_not_animate() {
        assert_eq!(legs(Transition::Instant, 200.0, 16.0), None);
    }

    #[test]
    fn fade_crosses_in_place() {
        let (out, inn) = legs(Transition::Fade, 200.0, 16.0).unwrap();
        assert_eq!(out.opacity, (1.0, 0.0));
        assert_eq!(inn.opacity, (0.0, 1.0));
        assert_eq!((out.curve, inn.curve), (OpacityCurve::Eased, OpacityCurve::Eased));
        assert_eq!((out.from, out.to, inn.from, inn.to), ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)));
    }

    #[test]
    fn slide_pushes_up_from_below() {
        let (out, inn) = legs(Transition::Slide, 200.0, 32.0).unwrap();
        assert_eq!(out.to, (0.0, -32.0));
        assert_eq!(inn.from, (0.0, 32.0));
        assert_eq!(inn.to, (0.0, 0.0));
        assert_eq!(out.opacity, (1.0, 1.0));
    }

    #[test]
    fn wipe_moves_in_over_the_old_text() {
        let (out, inn) = legs(Transition::Wipe, 240.0, 16.0).unwrap();
        // New text moves in from the right, fully opaque.
        assert_eq!(inn.from, (240.0, 0.0));
        assert_eq!(inn.to, (0.0, 0.0));
        assert_eq!(inn.opacity, (1.0, 1.0));
        // Old text stays put and fully visible, hidden only at the end.
        assert_eq!((out.from, out.to), ((0.0, 0.0), (0.0, 0.0)));
        assert_eq!(out.opacity, (1.0, 0.0));
        assert_eq!(out.curve, OpacityCurve::AtEnd);
    }
}
