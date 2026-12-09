//! W4 shared-element morph (round 2): the pure scalar decisions both apps
//! share. On Compact ↔ Expanded the artwork and the title move between
//! their compact and expanded rects on the shape spring: a wrapper springs
//! from anchor A to anchor B and its uniform scale from `ref_A / ref_B` to 1
//! (FLIP), and each view's slot rests at `ref_cfg / ref_slot` so both views
//! cover the same rect at every instant. The structure, the decisions that
//! depend on each app's compositor and the wiring stay in `app/src/morph.rs`
//! and `app-win/src/morph.rs`.

use crate::layout::Mode;
use crate::{timing, Spring};

/// One opacity (or scale) change: go to `to` over `duration` after `delay`
/// (seconds; duration 0 = at once, after `delay` if any).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub to: f32,
    pub duration: f64,
    pub delay: f64,
}

impl Step {
    pub const fn now(to: f32) -> Step {
        Step { to, duration: 0.0, delay: 0.0 }
    }
}

/// Which view of a shared element: the compact or the expanded one (slot index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Compact = 0,
    Expanded = 1,
}

impl Slot {
    pub fn other(self) -> Slot {
        match self {
            Slot::Compact => Slot::Expanded,
            Slot::Expanded => Slot::Compact,
        }
    }
}

/// The shared elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Art,
    Title,
}

impl Element {
    pub const ALL: [Element; 2] = [Element::Art, Element::Title];
}

/// The slot `mode` shows the shared elements in; `None` = no morph there
/// (Idle, Activity keep the round-1 transitions).
pub fn slot_for(mode: Mode) -> Option<Slot> {
    match mode {
        Mode::Compact => Some(Slot::Compact),
        Mode::Expanded => Some(Slot::Expanded),
        Mode::Idle | Mode::Activity => None,
    }
}

/// Cross-fade of the two title sizes and fade-out of the outgoing artwork
/// during a shared morph: the bulk of the spring's travel.
pub const SHARED_FADE: f64 = timing::CONTENT.in_duration;

/// Content follows the container by `MORPH_CONTENT_LAG` when it starts from
/// rest; a reversal mid-flight (`moving`) starts at once (a delay would
/// freeze it).
pub fn lag(moving: bool) -> f64 {
    if moving {
        0.0
    } else {
        timing::MORPH_CONTENT_LAG
    }
}

/// Resting scale of each slot when `cfg`'s view is the reference (`refs` =
/// native size of each view: artwork side, title run width / font size):
/// both views then cover the same rect.
pub fn slot_scales(refs: [f64; 2], cfg: Slot) -> [f64; 2] {
    let r = refs[cfg as usize];
    let k = |v: f64| if v > 0.0 { r / v } else { 1.0 };
    [k(refs[0]), k(refs[1])]
}

/// Corner radius of each slot's picture (its own units) for a reference
/// corner `radius` and the slots' `scales`: `radius / scale`, the same
/// corner-to-side ratio, so coinciding tiles have coinciding corners.
pub fn slot_corners(radius: f64, scales: [f64; 2]) -> [f64; 2] {
    let c = |s: f64| if s > 0.0 { radius / s } else { radius };
    [c(scales[0]), c(scales[1])]
}

/// Wrapper scale that shows the element `size` big in reference units of
/// `ref_new` (same on-screen size): the FLIP re-base on a retarget.
pub fn rebase(size: f64, ref_new: f64) -> f64 {
    if ref_new > 0.0 {
        size / ref_new
    } else {
        1.0
    }
}

/// FLIP re-base of the wrapper's `(scale, velocity)` when its reference
/// changes from `ref_old` to `ref_new`: the same on-screen size and growth
/// rate, in the new reference.
pub fn flip(scale: f64, velocity: f64, ref_old: f64, ref_new: f64) -> (f64, f64) {
    if ref_old <= 0.0 || ref_new <= 0.0 {
        return (1.0, 0.0);
    }
    let k = rebase(ref_old, ref_new);
    (scale * k, velocity * k)
}

/// ζω·t for which a spring of damping ζ ≤ 1 has settled (≤ 1 % left;
/// critical damping needs ~6.6).
pub const SETTLE_RADIANS: f64 = 7.0;

/// Seconds until a morph on `spring` has settled, the content lag included.
/// The expanded title's marquee restarts on expand, and its first
/// `MARQUEE.dwell` must outlast this (tested), so it only moves at rest.
pub fn settle(spring: Spring) -> f64 {
    timing::MORPH_CONTENT_LAG + SETTLE_RADIANS / (spring.omega() * spring.zeta().min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_compact_and_expanded_morph() {
        assert_eq!(slot_for(Mode::Compact), Some(Slot::Compact));
        assert_eq!(slot_for(Mode::Expanded), Some(Slot::Expanded));
        assert_eq!(slot_for(Mode::Idle), None);
        assert_eq!(slot_for(Mode::Activity), None);
        assert_eq!(Slot::Compact.other(), Slot::Expanded);
        assert_eq!(Slot::Expanded.other(), Slot::Compact);
    }

    #[test]
    fn content_lags_only_from_rest() {
        assert_eq!(lag(false), timing::MORPH_CONTENT_LAG);
        assert_eq!(lag(true), 0.0);
        assert_eq!(SHARED_FADE, timing::CONTENT.in_duration);
    }

    #[test]
    fn slots_cover_the_same_rect() {
        let refs = [22.0, 64.0];
        assert_eq!(slot_scales(refs, Slot::Compact), [1.0, 22.0 / 64.0]);
        assert_eq!(slot_scales(refs, Slot::Expanded), [64.0 / 22.0, 1.0]);
        for cfg in [Slot::Compact, Slot::Expanded] {
            let s = slot_scales(refs, cfg);
            assert!((s[0] * refs[0] - s[1] * refs[1]).abs() < 1e-9);
        }
        assert_eq!(slot_scales([0.0, 15.0], Slot::Expanded), [1.0, 1.0]);
    }

    #[test]
    fn corners_coincide_and_ease_from_7_to_14() {
        let refs = [22.0, 64.0];
        for (cfg, r) in [(Slot::Compact, 7.0), (Slot::Expanded, 14.0)] {
            let s = slot_scales(refs, cfg);
            let c = slot_corners(r, s);
            // The reference keeps its own corner; on screen both coincide.
            assert!((c[cfg as usize] - r).abs() < 1e-9);
            assert!((s[0] * c[0] - s[1] * c[1]).abs() < 1e-9);
            assert!((s[0] * c[0] - r).abs() < 1e-9);
        }
        // From rest in compact: wrap at 22/64, the compact picture shows 7.
        let s = slot_scales(refs, Slot::Expanded);
        let k0 = 22.0 / 64.0;
        let c = slot_corners(7.0 / k0, s);
        assert!((k0 * s[0] * c[0] - 7.0).abs() < 1e-9);
        assert!((k0 * s[1] * c[1] - 7.0).abs() < 1e-9);
        assert_eq!(slot_corners(5.0, [0.0, 1.0]), [5.0, 5.0]);
    }

    #[test]
    fn flip_keeps_the_on_screen_size_and_rate() {
        // Compact (22) → expanded (64): the wrapper starts at 22/64 and grows to 1.
        let (s, v) = flip(1.0, 0.0, 22.0, 64.0);
        assert!((s - 22.0 / 64.0).abs() < 1e-12 && v == 0.0);
        // Interrupted at 60 % growing at 2/s (expanded reference) → compact reference.
        let (s, v) = flip(0.6, 2.0, 64.0, 22.0);
        assert!((s * 22.0 - 0.6 * 64.0).abs() < 1e-9);
        assert!((v * 22.0 - 2.0 * 64.0).abs() < 1e-9);
        assert_eq!(flip(0.8, -1.0, 15.0, 15.0), (0.8, -1.0));
        assert_eq!(flip(0.8, -1.0, 0.0, 15.0), (1.0, 0.0));
    }

    #[test]
    fn rebase_keeps_the_on_screen_size() {
        // Expanded (64) at 60 %: 38.4 pt on screen; reversed towards compact (22).
        let size = 0.6 * 64.0;
        let k = rebase(size, 22.0);
        assert!((k * 22.0 - size).abs() < 1e-9);
        assert_eq!(rebase(10.0, 0.0), 1.0);
        // Slots are re-based with it: wrap × slot scale stays the same per slot.
        let refs = [22.0, 64.0];
        let (old, new) = (slot_scales(refs, Slot::Expanded), slot_scales(refs, Slot::Compact));
        for i in 0..2 {
            assert!((0.6 * old[i] - k * new[i]).abs() < 1e-9);
        }
    }

    #[test]
    fn delayed_start_reads_as_not_started() {
        // A reversal inside the lag: the track hasn't begun — no velocity, no travel.
        let t = crate::SpringTrack { spring: Spring::SNAPPY, start: 10.0 + timing::MORPH_CONTENT_LAG, from: 0.0, to: 100.0, v0: 0.0 };
        assert_eq!(t.state(10.01), (0.0, 0.0));
        let (p, v) = t.state(10.0 + timing::MORPH_CONTENT_LAG + 0.05);
        assert!(p > 0.0 && v > 0.0);
    }

    #[test]
    fn marquee_waits_for_the_spring_to_settle() {
        let n = crate::Springs::NATURAL;
        for s in [Spring::SMOOTH, Spring::SNAPPY, n.collapse, n.expand] {
            let t = settle(s);
            assert!(t > timing::MORPH_CONTENT_LAG + s.duration * 0.8, "{s:?} {t}");
            assert!(t < 1.0, "{s:?} {t}");
            // Within 1 % of the travel by then.
            let (pos, _) = s.state_at(t - timing::MORPH_CONTENT_LAG, 0.0, 1.0, 0.0);
            assert!((1.0 - pos).abs() < 0.01, "{s:?} {pos}");
            // The restarted marquee is still dwelling then.
            assert!(t < timing::MARQUEE.dwell, "{s:?} {t}");
        }
    }
}
