//! Motion system: SwiftUI-style springs run by the Windows compositor.
//!
//! Same model as the macOS app (`app/src/motion.rs`): every spring is described
//! by a perceptual duration and a bounce, the parameters of SwiftUI's
//! `.smooth` / `.snappy` / `.bouncy`. Here they become
//! `SpringScalarNaturalMotionAnimation`s, which DWM integrates on its own
//! thread — zero CPU per frame in this process.
//!
//! ## Mapping (duration d, bounce b) → NaturalMotion
//!
//! SwiftUI defines a spring by its undamped natural period `d`, so the angular
//! frequency is `ω = 2π / d` (stiffness `k = ω²` for unit mass), and the
//! damping ratio is `ζ = 1 − b` for `b ≥ 0` (`ζ = 1 / (1 + b)` for `b < 0`,
//! an overdamped spring).
//!
//! Composition's `Period` is not the oscillation period but the spring's time
//! constant `1 / ω` (its default, 50 ms with `DampingRatio` 0.8, settles in
//! roughly a quarter second, which only fits `1 / ω`). Hence
//! `Period = d / (2π)` and `DampingRatio = ζ`:
//!
//! | spring | d | b | Period | DampingRatio |
//! |---|---|---|---|---|
//! | SMOOTH | 0.5 s | 0 | 79.6 ms | 1.0 (critically damped, no overshoot) |
//! | SNAPPY | 0.5 s | 0.15 | 79.6 ms | 0.85 (~0.6 % overshoot) |
//! | BOUNCY | 0.5 s | 0.3 | 79.6 ms | 0.7 (~4.6 % overshoot) |
//!
//! With ω ≈ 12.6 rad/s a critically damped spring is within 1 % of its target
//! after ≈ 6.6 / ω ≈ 0.53 s, the same settling time as `CASpringAnimation`'s
//! `settlingDuration` for `.smooth` on macOS.
//!
//! ## Interruptible
//!
//! A NaturalMotion animation started on a property that is already animating
//! starts from the property's current (on-screen) value, so retargeting
//! mid-flight continues from where the shape is — as the macOS version does by
//! reading the presentation layer. (Velocity is not carried over, on either
//! platform.)
//!
//! ## Scalar channels
//!
//! Vector properties are driven per axis (`Size.X`, `Size.Y`, …). A linear
//! spring is separable, so two scalar springs with the same parameters trace
//! exactly the path of one 2-D spring. Scalars are used because windows 0.62
//! has no way to box a `Vector2` into the `IReference<Vector2>` that
//! `SpringVector2NaturalMotionAnimation::SetFinalValue` needs.

use std::f64::consts::PI;

use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::UI::Composition::{CompositionObject, Compositor, SpringScalarNaturalMotionAnimation};

/// A spring described like SwiftUI: how long it feels and how much it bounces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub duration: f64,
    pub bounce: f64,
}

impl Spring {
    /// SwiftUI `.smooth` — no overshoot. Used for collapsing.
    pub const SMOOTH: Spring = Spring { duration: 0.5, bounce: 0.0 };
    /// SwiftUI `.snappy` — quick with a small overshoot. Used for expanding.
    pub const SNAPPY: Spring = Spring { duration: 0.5, bounce: 0.15 };
    /// SwiftUI `.bouncy` — playful, used for transient activities (charging, HUD).
    pub const BOUNCY: Spring = Spring { duration: 0.5, bounce: 0.3 };

    /// NaturalMotion `Period`: the time constant `d / 2π`, in 100 ns ticks.
    pub fn period(self) -> TimeSpan {
        let secs = self.duration.max(0.001) / (2.0 * PI);
        TimeSpan { Duration: (secs * 1e7).round() as i64 }
    }

    /// NaturalMotion `DampingRatio`: `1 − b` (`1 / (1 + b)` for negative bounce).
    pub fn damping_ratio(self) -> f32 {
        let b = self.bounce.clamp(-0.95, 0.95);
        (if b >= 0.0 { 1.0 - b } else { 1.0 / (1.0 + b) }) as f32
    }
}

/// A scalar spring animation configured for `spring`. Set its final value with
/// [`spring_to`]; the same animation object can drive several channels (an
/// animation is a template, copied by `StartAnimation`).
pub fn natural_motion(compositor: &Compositor, spring: Spring) -> Result<SpringScalarNaturalMotionAnimation> {
    let a = compositor.CreateSpringScalarAnimation()?;
    a.SetPeriod(spring.period())?;
    a.SetDampingRatio(spring.damping_ratio())?;
    Ok(a)
}

fn boxed(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}

/// Spring `property` of `target` (e.g. `"Size.X"`) to `value`, starting from
/// whatever value it shows right now.
pub fn spring_to(
    target: &impl Interface,
    property: &str,
    value: f32,
    anim: &SpringScalarNaturalMotionAnimation,
) -> Result<()> {
    anim.SetFinalValue(&boxed(value)?)?;
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), anim)
}

/// Stop any animation on `property` (it keeps its current value).
pub fn stop(target: &impl Interface, property: &str) -> Result<()> {
    target.cast::<CompositionObject>()?.StopAnimation(&HSTRING::from(property))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_macos() {
        assert_eq!(Spring::SMOOTH, Spring { duration: 0.5, bounce: 0.0 });
        assert_eq!(Spring::SNAPPY, Spring { duration: 0.5, bounce: 0.15 });
        assert_eq!(Spring::BOUNCY, Spring { duration: 0.5, bounce: 0.3 });
    }

    #[test]
    fn period_is_time_constant() {
        // 0.5 / 2π s = 79.577 ms = 795 775 ticks.
        assert_eq!(Spring::SMOOTH.period().Duration, 795_775);
    }

    #[test]
    fn damping_from_bounce() {
        assert_eq!(Spring::SMOOTH.damping_ratio(), 1.0);
        assert!((Spring::SNAPPY.damping_ratio() - 0.85).abs() < 1e-6);
        assert!((Spring::BOUNCY.damping_ratio() - 0.7).abs() < 1e-6);
        // Negative bounce = overdamped.
        assert!((Spring { duration: 0.5, bounce: -0.5 }.damping_ratio() - 2.0).abs() < 1e-6);
    }
}
