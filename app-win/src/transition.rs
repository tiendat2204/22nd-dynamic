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
//! | Karaoke | fade, then the accent fill | cross-fade (the fill is the island's `KaraokeFill`) |
//!
//! Duration `dyn_style::timing::text_transition(speed)` (0.32 s / speed, floored at 0.1), ease-in-out,
//! as on macOS. The incoming text is always drawn above the outgoing one.
//! Pure: no Windows types.

use dyn_settings::Transition;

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
        Transition::Fade | Transition::Karaoke => {
            Some((eased((1.0, 0.0), still, still), eased((0.0, 1.0), still, still)))
        }
        Transition::Slide => Some((eased((1.0, 1.0), still, (0.0, -h)), eased((1.0, 1.0), (0.0, h), still))),
        Transition::Wipe => Some((
            Leg { opacity: (1.0, 0.0), curve: OpacityCurve::AtEnd, from: still, to: still },
            eased((1.0, 1.0), (w, 0.0), still),
        )),
    }
}

/// Rolling number legs for a text box `h` DIPs tall (`timing::ROLL`): the
/// old value pushes out and the new one in, fading, both clipped to the box.
/// `rising`: out to the top, in from below (the Slide direction); falling:
/// out to the bottom, in from above.
pub fn roll_legs(rising: bool, h: f32) -> (Leg, Leg) {
    let d = if rising { h } else { -h };
    let still = (0.0, 0.0);
    (
        Leg { opacity: (1.0, 0.0), curve: OpacityCurve::Eased, from: still, to: (0.0, -d) },
        Leg { opacity: (0.0, 1.0), curve: OpacityCurve::Eased, from: (0.0, d), to: still },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roll_pushes_up_when_rising_and_down_when_falling() {
        let (out, inn) = roll_legs(true, 14.0);
        assert_eq!((out.to, inn.from, inn.to), ((0.0, -14.0), (0.0, 14.0), (0.0, 0.0)));
        let (out, inn) = roll_legs(false, 14.0);
        assert_eq!((out.to, inn.from, inn.to), ((0.0, 14.0), (0.0, -14.0), (0.0, 0.0)));
        assert_eq!((out.opacity, inn.opacity), ((1.0, 0.0), (0.0, 1.0)));
        assert_eq!(out.from, (0.0, 0.0), "the old value starts where it rests");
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
    fn karaoke_lines_cross_fade() {
        assert_eq!(legs(Transition::Karaoke, 200.0, 16.0), legs(Transition::Fade, 200.0, 16.0));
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
