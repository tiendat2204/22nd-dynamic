//! SwiftUI-style springs: a perceptual duration and bounce, plus the analytic
//! damped-oscillator solution so both platforms (and tests) can predict the
//! motion and retarget it mid-flight without losing velocity.

use std::f64::consts::PI;

use crate::timing::REDUCED_FADE;

/// A spring described like SwiftUI: how long it feels and how much it bounces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub duration: f64,
    pub bounce: f64,
}

impl Spring {
    /// SwiftUI `.smooth` — no overshoot. Used for collapsing.
    pub const SMOOTH: Spring = Spring { duration: 0.38, bounce: 0.0 };
    /// SwiftUI `.snappy` — quick with a small overshoot. Used for expanding.
    pub const SNAPPY: Spring = Spring { duration: 0.42, bounce: 0.12 };
    /// SwiftUI `.bouncy` — playful, used for transient activities (charging, HUD).
    pub const BOUNCY: Spring = Spring { duration: 0.5, bounce: 0.25 };
    /// SwiftUI `interactiveSpring`-like: quick and critically damped, for
    /// things that follow the pointer (press swell, drag, specular spot).
    pub const INTERACTIVE: Spring = Spring { duration: 0.25, bounce: 0.0 };

    /// The same pacing with no overshoot (bounce clamped to ≤ 0): the low-power budget.
    pub const fn without_bounce(self) -> Spring {
        Spring { duration: self.duration, bounce: if self.bounce > 0.0 { 0.0 } else { self.bounce } }
    }

    /// Undamped angular frequency `2π / duration` (rad/s).
    pub fn omega(self) -> f64 {
        2.0 * PI / self.duration.max(0.001)
    }

    /// Damping ratio: `1 − bounce` (`1 / (1 + bounce)` for negative bounce),
    /// with the bounce clamped to ±0.95.
    pub fn zeta(self) -> f64 {
        let b = self.bounce.clamp(-0.95, 0.95);
        if b >= 0.0 {
            1.0 - b
        } else {
            1.0 / (1.0 + b)
        }
    }

    /// Position and velocity (per second) `t` seconds after leaving `from`
    /// towards `to` with initial velocity `v0`.
    pub fn state_at(self, t: f64, from: f64, to: f64, v0: f64) -> (f64, f64) {
        if t <= 0.0 {
            return (from, v0);
        }
        let w = self.omega();
        let z = self.zeta();
        let d0 = from - to;
        let (d, v) = if (z - 1.0).abs() < 1e-9 {
            // Critically damped.
            let c = v0 + w * d0;
            let e = (-w * t).exp();
            (e * (d0 + c * t), e * (c - w * (d0 + c * t)))
        } else if z < 1.0 {
            // Under-damped.
            let wd = w * (1.0 - z * z).sqrt();
            let k = (v0 + z * w * d0) / wd;
            let e = (-z * w * t).exp();
            let (s, c) = (wd * t).sin_cos();
            (
                e * (d0 * c + k * s),
                e * (-z * w * (d0 * c + k * s) + (-d0 * wd * s + k * wd * c)),
            )
        } else {
            // Over-damped.
            let q = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w * (z - q), -w * (z + q));
            let b = (v0 - r1 * d0) / (r2 - r1);
            let a = d0 - b;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (a * e1 + b * e2, a * r1 * e1 + b * r2 * e2)
        };
        (to + d, v)
    }
}

/// One spring run: from `from` to `to` starting at `start` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringTrack {
    pub spring: Spring,
    pub start: f64,
    pub from: f64,
    pub to: f64,
    pub v0: f64,
}

impl SpringTrack {
    /// Position and velocity at absolute time `now` (seconds).
    pub fn state(&self, now: f64) -> (f64, f64) {
        self.spring.state_at(now - self.start, self.from, self.to, self.v0)
    }

    /// A new track from where this one is at `now`, keeping its velocity.
    pub fn retarget(&self, now: f64, new_to: f64, spring: Spring) -> SpringTrack {
        let (pos, vel) = self.state(now);
        SpringTrack { spring, start: now, from: pos, to: new_to, v0: vel }
    }

    /// `v0 / (to − from)` — the unit `CASpringAnimation.initialVelocity` wants;
    /// 0 when there is no distance to travel.
    pub fn initial_velocity_ratio(&self) -> f64 {
        let dist = self.to - self.from;
        if dist.abs() < 1e-9 {
            0.0
        } else {
            self.v0 / dist
        }
    }
}

/// How a state change moves: a spring, or a plain fade under Reduce Motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Spring(Spring),
    Fade { duration: f64 },
}

/// `spring`, or a [`REDUCED_FADE`] fade when the user prefers reduced motion.
pub fn motion(spring: Spring, reduce_motion: bool) -> Motion {
    if reduce_motion {
        Motion::Fade { duration: REDUCED_FADE }
    } else {
        Motion::Spring(spring)
    }
}

pub use dyn_settings::MotionStyle;

/// The springs of one motion style by role, plus what the motion budget
/// allows. Resolve it once per settings / system change with [`springs_for`];
/// every animation then reads its role from here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Springs {
    /// Collapse to idle / compact (SwiftUI `.smooth`).
    pub collapse: Spring,
    /// Expand, press release, tab capsule move (`.snappy`).
    pub expand: Spring,
    /// Activity pop, attention, alert card, bubble (`.bouncy`).
    pub pop: Spring,
    /// Following the pointer: press swell, drag, swipe, specular spot (`interactiveSpring`).
    pub interactive: Spring,
    /// Style Off or Reduce Motion: cross-fade for [`REDUCED_FADE`] instead of
    /// springing (no stagger, no swell, no travel).
    pub fade: bool,
    /// The glint sweep may run (AND it with `glass.glint`).
    pub glint: bool,
    /// The pointer-following specular may move (AND it with `motion.specular`
    /// and "not Increase Contrast").
    pub specular: bool,
    /// Elastic extras may run: press swell, attention / symbol bounce,
    /// width-then-height stagger, digit roll travel, materialize scale.
    pub elastic: bool,
    /// Decorative repeating loops may run (Classic equalizer loop, pulse /
    /// breathe). Off under Low Power Mode / Energy Saver.
    pub loops: bool,
}

impl Springs {
    /// Style Snappy: the island's original, quicker tokens.
    pub const SNAPPY: Springs = Springs {
        collapse: Spring::SMOOTH,
        expand: Spring::SNAPPY,
        pop: Spring::BOUNCY,
        interactive: Spring::INTERACTIVE,
        fade: false,
        glint: true,
        specular: true,
        elastic: true,
        loops: true,
    };

    /// Style Natural (default): Apple's presets — `.smooth` stretched to
    /// 0.45 s, `.snappy(duration: 0.5)` bounce 0.15, `.bouncy(duration: 0.5)`
    /// bounce 0.3.
    pub const NATURAL: Springs = Springs {
        collapse: Spring { duration: 0.45, bounce: 0.0 },
        expand: Spring { duration: 0.5, bounce: 0.15 },
        pop: Spring { duration: 0.5, bounce: 0.3 },
        ..Springs::SNAPPY
    };

    /// Spring used to move *into* `mode`.
    pub fn for_mode(&self, mode: crate::layout::Mode) -> Spring {
        use crate::layout::Mode;
        match mode {
            Mode::Expanded => self.expand,
            Mode::Activity => self.pop,
            Mode::Idle | Mode::Compact => self.collapse,
        }
    }

    /// How a change on `spring` runs: the spring, or the fade path.
    pub fn motion(&self, spring: Spring) -> Motion {
        motion(spring, self.fade)
    }

    /// [`Springs::motion`] of the spring into `mode`.
    pub fn mode_motion(&self, mode: crate::layout::Mode) -> Motion {
        self.motion(self.for_mode(mode))
    }

    /// Length of the fade path ([`REDUCED_FADE`]).
    pub fn fade_duration(&self) -> f64 {
        REDUCED_FADE
    }
}

/// The springs for the user's `motion.style`, the system's Reduce Motion
/// (Windows: animation effects off) and Low Power Mode / Energy Saver. Reduce
/// Motion wins over any style; low power keeps the pacing but drops every
/// bounce, the glint, the pointer specular and decorative loops.
pub fn springs_for(style: MotionStyle, reduce_motion: bool, low_power: bool) -> Springs {
    let mut s = match style {
        MotionStyle::Snappy => Springs::SNAPPY,
        MotionStyle::Natural | MotionStyle::Off => Springs::NATURAL,
    };
    if style == MotionStyle::Off || reduce_motion {
        s.fade = true;
        s.glint = false;
        s.specular = false;
        s.elastic = false;
    }
    if low_power {
        s.collapse = s.collapse.without_bounce();
        s.expand = s.expand.without_bounce();
        s.pop = s.pop.without_bounce();
        s.interactive = s.interactive.without_bounce();
        s.glint = false;
        s.specular = false;
        s.loops = false;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: [Spring; 3] = [Spring::SMOOTH, Spring::SNAPPY, Spring::BOUNCY];

    #[test]
    fn state_at_starts_at_from() {
        for s in PRESETS {
            assert_eq!(s.state_at(0.0, 10.0, 20.0, 0.0), (10.0, 0.0), "{s:?}");
        }
    }

    #[test]
    fn state_at_settles() {
        for s in PRESETS {
            let (pos, vel) = s.state_at(1.2 * s.duration, 10.0, 20.0, 0.0);
            assert!((pos - 20.0).abs() < 0.01 * 10.0, "{s:?} pos {pos}");
            assert!(vel.abs() < 0.05 * 10.0 / s.duration, "{s:?} vel {vel}");
        }
    }

    #[test]
    fn smooth_never_overshoots() {
        for i in 0..=1000 {
            let (pos, _) = Spring::SMOOTH.state_at(i as f64 / 1000.0, 0.0, 1.0, 0.0);
            assert!(pos <= 1.0 + 1e-9, "t={i}ms pos {pos}");
        }
    }

    #[test]
    fn bouncy_overshoots() {
        let max = (0..=1000)
            .map(|i| Spring::BOUNCY.state_at(i as f64 / 1000.0, 0.0, 1.0, 0.0).0)
            .fold(f64::MIN, f64::max);
        assert!(max > 1.0, "max {max}");
    }

    #[test]
    fn overdamped_settles_without_overshoot() {
        let s = Spring { duration: 0.5, bounce: -0.5 };
        let (pos, _) = s.state_at(0.05, 0.0, 1.0, 0.0);
        assert!(pos < 1.0);
        let (pos, vel) = s.state_at(3.0, 0.0, 1.0, 0.0);
        assert!((pos - 1.0).abs() < 1e-3 && vel.abs() < 1e-2);
    }

    #[test]
    fn retarget_keeps_position_and_velocity() {
        let track = SpringTrack { spring: Spring::SNAPPY, start: 0.0, from: 0.0, to: 100.0, v0: 0.0 };
        let (pos, vel) = track.state(0.1);
        let next = track.retarget(0.1, 0.0, Spring::SMOOTH);
        assert!((next.from - pos).abs() < 1e-9);
        assert!((next.v0 - vel).abs() < 1e-9);
        assert_eq!((next.start, next.to), (0.1, 0.0));
    }

    #[test]
    fn initial_velocity_ratio_zero_distance() {
        let track = SpringTrack { spring: Spring::SMOOTH, start: 0.0, from: 5.0, to: 5.0, v0: 3.0 };
        assert_eq!(track.initial_velocity_ratio(), 0.0);
        let moving = SpringTrack { to: 15.0, ..track };
        assert!((moving.initial_velocity_ratio() - 0.3).abs() < 1e-12);
    }

    #[test]
    fn presets_are_apple_timing() {
        assert_eq!(Spring::SMOOTH, Spring { duration: 0.38, bounce: 0.0 });
        assert_eq!(Spring::SNAPPY, Spring { duration: 0.42, bounce: 0.12 });
        assert_eq!(Spring::BOUNCY, Spring { duration: 0.5, bounce: 0.25 });
    }

    #[test]
    fn zeta_clamped_for_extreme_bounce() {
        let z = Spring { duration: 0.5, bounce: -5.0 }.zeta();
        assert!(z.is_finite() && z > 0.0, "{z}");
        let z = Spring { duration: 0.5, bounce: 2.0 }.zeta();
        assert!(z >= 0.05, "{z}");
    }

    #[test]
    fn natural_is_apple_presets() {
        let n = Springs::NATURAL;
        assert_eq!(n.collapse, Spring { duration: 0.45, bounce: 0.0 });
        assert_eq!(n.expand, Spring { duration: 0.5, bounce: 0.15 });
        assert_eq!(n.pop, Spring { duration: 0.5, bounce: 0.3 });
        assert_eq!(n.interactive, Spring::INTERACTIVE);
        // WWDC23 10158: be cautious above ~0.4 bounce; Apple's cap of 2 s.
        for s in [n.collapse, n.expand, n.pop, n.interactive] {
            assert!(s.bounce <= 0.4 && s.duration < 2.0, "{s:?}");
        }
        // Natural is softer / slower than Snappy in every role.
        let s = Springs::SNAPPY;
        assert!(n.collapse.duration > s.collapse.duration);
        assert!(n.expand.duration > s.expand.duration && n.expand.bounce > s.expand.bounce);
        assert!(n.pop.bounce > s.pop.bounce);
    }

    #[test]
    fn snappy_is_the_current_tokens() {
        let s = Springs::SNAPPY;
        assert_eq!((s.collapse, s.expand, s.pop), (Spring::SMOOTH, Spring::SNAPPY, Spring::BOUNCY));
        assert_eq!(Spring::INTERACTIVE, Spring { duration: 0.25, bounce: 0.0 });
    }

    #[test]
    fn springs_for_resolves_style_reduce_motion_and_budget() {
        let natural = springs_for(MotionStyle::Natural, false, false);
        assert_eq!(natural, Springs::NATURAL);
        assert!(!natural.fade && natural.glint && natural.specular && natural.elastic && natural.loops);
        assert_eq!(springs_for(MotionStyle::Snappy, false, false), Springs::SNAPPY);

        // Off and Reduce Motion are the same fade path: no glint, specular or elastic extras.
        for s in [springs_for(MotionStyle::Off, false, false), springs_for(MotionStyle::Natural, true, false)] {
            assert!(s.fade && !s.glint && !s.specular && !s.elastic, "{s:?}");
            assert_eq!(s.motion(s.expand), Motion::Fade { duration: REDUCED_FADE });
            assert_eq!(s.fade_duration(), REDUCED_FADE);
        }
        // Reduce Motion wins over any style.
        assert!(springs_for(MotionStyle::Snappy, true, false).fade);

        // Low power: no glint, no pointer specular, no loops, every bounce forced to 0.
        for style in [MotionStyle::Snappy, MotionStyle::Natural] {
            let lp = springs_for(style, false, true);
            assert!(!lp.fade && !lp.glint && !lp.specular && !lp.loops, "{style:?}");
            for sp in [lp.collapse, lp.expand, lp.pop, lp.interactive] {
                assert_eq!(sp.bounce, 0.0, "{style:?}");
            }
            // Durations keep the style's pacing.
            let full = springs_for(style, false, false);
            assert_eq!(lp.expand.duration, full.expand.duration);
            assert_eq!(lp.motion(lp.pop), Motion::Spring(Spring { bounce: 0.0, ..full.pop }));
        }
    }

    #[test]
    fn springs_per_mode() {
        use crate::layout::Mode;
        let n = Springs::NATURAL;
        assert_eq!(n.for_mode(Mode::Expanded), n.expand);
        assert_eq!(n.for_mode(Mode::Activity), n.pop);
        assert_eq!(n.for_mode(Mode::Idle), n.collapse);
        assert_eq!(n.for_mode(Mode::Compact), n.collapse);
        // The legacy `Mode::spring` is the Snappy style.
        for m in [Mode::Idle, Mode::Compact, Mode::Expanded, Mode::Activity] {
            assert_eq!(m.spring(), Springs::SNAPPY.for_mode(m));
        }
        let off = springs_for(MotionStyle::Off, false, false);
        assert_eq!(off.mode_motion(Mode::Expanded), Motion::Fade { duration: REDUCED_FADE });
        assert_eq!(n.mode_motion(Mode::Activity), Motion::Spring(n.pop));
    }

    #[test]
    fn without_bounce_keeps_duration() {
        assert_eq!(Spring::BOUNCY.without_bounce(), Spring { duration: 0.5, bounce: 0.0 });
        // Overdamped stays overdamped (no overshoot either way).
        let od = Spring { duration: 0.4, bounce: -0.2 };
        assert_eq!(od.without_bounce(), od);
    }

    #[test]
    fn reduce_motion_is_fade() {
        assert_eq!(motion(Spring::BOUNCY, true), Motion::Fade { duration: REDUCED_FADE });
        assert_eq!(motion(Spring::SNAPPY, false), Motion::Spring(Spring::SNAPPY));
    }
}
