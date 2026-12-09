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
    fn reduce_motion_is_fade() {
        assert_eq!(motion(Spring::BOUNCY, true), Motion::Fade { duration: REDUCED_FADE });
        assert_eq!(motion(Spring::SNAPPY, false), Motion::Spring(Spring::SNAPPY));
    }
}
