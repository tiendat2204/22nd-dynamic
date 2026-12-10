//! Text transitions for lyrics and titles (the macOS `push_transition`,
//! a `CATransition` on the label), as two compositor legs: the outgoing text
//! animates out while the incoming text animates in.
//!
//! | setting | macOS | here |
//! |---|---|---|
//! | Fade | `kCATransitionFade` | out, then in: the old text fades over the first [`OUT_SHARE`] of the time, the new one over the rest (two titles are never legible at once) |
//! | Slide | `kCATransitionPush`, next text in from below | old moves up and out, new comes up from below (clipped to the text box) |
//! | Wipe | `kCATransitionMoveIn` from the right | new text moves in from the right *over* the old one, which stays fully visible underneath and is hidden when the move ends |
//! | Instant | no animation | swap |
//! | Karaoke | fade, then the accent fill | as Fade (the fill is the island's `KaraokeFill`) |
//!
//! Duration `dyn_style::timing::text_transition(speed)` (0.32 s / speed, floored at 0.1), ease-in-out,
//! as on macOS. The incoming text is always drawn above the outgoing one.
//! Pure: no Windows types.

use dyn_settings::Transition;

/// How a leg's opacity goes from its first to its last value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpacityCurve {
    /// Eased over the whole transition.
    Eased,
    /// Held at the first value, switched to the last one when the transition ends.
    AtEnd,
    /// Held at the first value outside `(start, end)` (shares of the
    /// transition, 0..1), eased in between.
    Within(f32, f32),
}

/// Share of a Fade the outgoing text takes to go; the incoming one fades
/// in over the rest (0.32 s at speed 1: ≈ 0.12 s out, then 0.2 s in).
pub const OUT_SHARE: f32 = 0.38;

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
        Transition::Fade | Transition::Karaoke => Some((
            Leg { opacity: (1.0, 0.0), curve: OpacityCurve::Within(0.0, OUT_SHARE), from: still, to: still },
            Leg { opacity: (0.0, 1.0), curve: OpacityCurve::Within(OUT_SHARE, 1.0), from: still, to: still },
        )),
        Transition::Slide => Some((eased((1.0, 1.0), still, (0.0, -h)), eased((1.0, 1.0), (0.0, h), still))),
        Transition::Wipe => Some((
            Leg { opacity: (1.0, 0.0), curve: OpacityCurve::AtEnd, from: still, to: still },
            eased((1.0, 1.0), (w, 0.0), still),
        )),
    }
}

/// Seconds the incoming leg waits so its text shows no earlier than
/// `ready` (the pill has widened for it, `crate::morph::reach`): the leg
/// starts `ready` less the part of a `secs` transition before it shows
/// (a Fade's out share; a Slide or Wipe moves in at once). 0 when ready now.
pub fn in_wait(kind: Transition, secs: f64, ready: f64) -> f64 {
    let shows_at = match kind {
        Transition::Fade | Transition::Karaoke => f64::from(OUT_SHARE) * secs,
        Transition::Slide | Transition::Wipe | Transition::Instant => 0.0,
    };
    (ready - shows_at).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_does_not_animate() {
        assert_eq!(legs(Transition::Instant, 200.0, 16.0), None);
    }

    #[test]
    fn fade_goes_out_before_in() {
        let (out, inn) = legs(Transition::Fade, 200.0, 16.0).unwrap();
        assert_eq!(out.opacity, (1.0, 0.0));
        assert_eq!(inn.opacity, (0.0, 1.0));
        let (OpacityCurve::Within(o0, o1), OpacityCurve::Within(i0, i1)) = (out.curve, inn.curve) else {
            panic!("fade legs are windowed")
        };
        // The old title is gone before the new one starts: never two legible.
        assert_eq!((o0, i1), (0.0, 1.0));
        assert!(o1 <= i0);
        // ≈ 0.12 s out at the default 0.32 s.
        assert!(((o1 as f64) * 0.32 - 0.12).abs() < 0.01);
        assert_eq!((out.from, out.to, inn.from, inn.to), ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)));
    }

    #[test]
    fn incoming_text_waits_for_a_widening_pill() {
        // Fade: the new line starts showing at 38 % of 0.32 s; a pill ready
        // at 0.25 s holds the leg 0.128 s.
        let w = in_wait(Transition::Fade, 0.32, 0.25);
        assert!((w - (0.25 - 0.38 * 0.32)).abs() < 1e-6, "{w}");
        assert!((w + f64::from(OUT_SHARE) * 0.32 - 0.25).abs() < 1e-6);
        assert_eq!(in_wait(Transition::Slide, 0.32, 0.25), 0.25);
        // Ready before the fade shows anything: no wait.
        assert_eq!(in_wait(Transition::Fade, 0.32, 0.05), 0.0);
        assert_eq!(in_wait(Transition::Wipe, 0.32, 0.0), 0.0);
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
