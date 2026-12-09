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
//! | SMOOTH | 0.38 s | 0 | 60.5 ms | 1.0 (critically damped, no overshoot) |
//! | SNAPPY | 0.42 s | 0.12 | 66.8 ms | 0.88 (~0.3 % overshoot) |
//! | BOUNCY | 0.5 s | 0.25 | 79.6 ms | 0.75 (~2.8 % overshoot) |
//!
//! With ω = 2π / 0.38 ≈ 16.5 rad/s a critically damped spring is within 1 % of
//! its target after ≈ 6.6 / ω ≈ 0.4 s, the same settling time as
//! `CASpringAnimation`'s `settlingDuration` for `.smooth` on macOS.
//!
//! ## Interruptible, velocity carried
//!
//! A NaturalMotion animation started on a property that is already animating
//! starts from the property's current (on-screen) value, so retargeting
//! mid-flight continues from where the shape is — as the macOS version does by
//! reading the presentation layer. Composition can't be asked for a running
//! animation's velocity, so this module keeps a [`SpringTrack`] per (object,
//! property): the analytic model (`dyn_style::spring`) is the same
//! damped oscillator DWM integrates, so `retarget` predicts the on-screen
//! velocity and it is passed on as `InitialVelocity` (units per second, the
//! unit NaturalMotion wants). Channels set without a spring must say so with
//! [`rest`] (or [`stop`]) so the table doesn't predict a stale flight.
//!
//! ## Scalar channels
//!
//! Vector properties are driven per axis (`Size.X`, `Size.Y`, …). A linear
//! spring is separable, so two scalar springs with the same parameters trace
//! exactly the path of one 2-D spring. Scalars are used because windows 0.62
//! has no way to box a `Vector2` into the `IReference<Vector2>` that
//! `SpringVector2NaturalMotionAnimation::SetFinalValue` needs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use windows::core::{IUnknown, Interface, Result, HSTRING};
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::UI::Composition::{CompositionObject, Compositor, SpringScalarNaturalMotionAnimation};

pub use dyn_style::Spring;
use dyn_style::SpringTrack;

/// NaturalMotion `Period`: the time constant `d / 2π` (`1 / ω`), in 100 ns ticks.
pub fn period(spring: Spring) -> TimeSpan {
    TimeSpan { Duration: (1e7 / spring.omega()).round() as i64 }
}

/// NaturalMotion `DampingRatio`: `1 − b` (`1 / (1 + b)` for negative bounce),
/// with the bounce clamped to ±0.95.
pub fn damping_ratio(spring: Spring) -> f32 {
    Spring { bounce: spring.bounce.clamp(-0.95, 0.95), ..spring }.zeta() as f32
}

/// A scalar spring animation configured for a [`Spring`]. Set its final value
/// with [`spring_to`]; the same object can drive several channels (an
/// animation is a template, copied by `StartAnimation`).
pub struct Natural {
    anim: SpringScalarNaturalMotionAnimation,
    spring: Spring,
}

/// A [`Natural`] spring animation for `spring`.
pub fn natural_motion(compositor: &Compositor, spring: Spring) -> Result<Natural> {
    let anim = compositor.CreateSpringScalarAnimation()?;
    anim.SetPeriod(period(spring))?;
    anim.SetDampingRatio(damping_ratio(spring))?;
    Ok(Natural { anim, spring })
}

fn boxed(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}

/// (COM identity of the object, property name).
type Key = (usize, String);

thread_local! {
    /// Last spring run per channel (UI thread only; a handful of visuals).
    static TRACKS: RefCell<HashMap<Key, SpringTrack>> = RefCell::new(HashMap::new());
    static EPOCH: Instant = Instant::now();
}

fn now() -> f64 {
    EPOCH.with(|e| e.elapsed().as_secs_f64())
}

fn key(target: &impl Interface, property: &str) -> Result<Key> {
    Ok((target.cast::<IUnknown>()?.as_raw() as usize, property.to_owned()))
}

/// The run that starts at `now` towards `to`: from where `prev` predicts the
/// channel is, keeping its velocity; at rest (`v0` 0) when the channel has no
/// history (its on-screen value is then unknown, so no velocity is guessed).
pub fn next_track(prev: Option<SpringTrack>, now: f64, to: f64, spring: Spring) -> SpringTrack {
    match prev {
        Some(p) => p.retarget(now, to, spring),
        None => SpringTrack { spring, start: now, from: to, to, v0: 0.0 },
    }
}

/// A channel held still at `value` from `now` on.
fn resting(now: f64, value: f64) -> SpringTrack {
    SpringTrack { spring: Spring::SMOOTH, start: now, from: value, to: value, v0: 0.0 }
}

/// Spring `property` of `target` (e.g. `"Size.X"`) to `value`, starting from
/// whatever value it shows right now with the velocity it has right now.
pub fn spring_to(target: &impl Interface, property: &str, value: f32, anim: &Natural) -> Result<()> {
    let k = key(target, property)?;
    let t = now();
    let track = TRACKS.with(|m| {
        let mut m = m.borrow_mut();
        let next = next_track(m.get(&k).copied(), t, value as f64, anim.spring);
        m.insert(k, next);
        next
    });
    let v0 = if track.v0.is_finite() { track.v0 as f32 } else { 0.0 };
    anim.anim.SetInitialVelocity(v0)?;
    anim.anim.SetFinalValue(&boxed(value)?)?;
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), &anim.anim)
}

/// Stop any animation on `property` (it keeps its current value).
pub fn stop(target: &impl Interface, property: &str) -> Result<()> {
    let k = key(target, property)?;
    let t = now();
    TRACKS.with(|m| {
        if let Some(track) = m.borrow_mut().get_mut(&k) {
            *track = resting(t, track.state(t).0);
        }
    });
    target.cast::<CompositionObject>()?.StopAnimation(&HSTRING::from(property))
}

/// Stop any animation on `property`; the caller sets it to `value` right
/// after (`SetOffset`, `SetSize`, …). Records the jump so the next spring
/// starts from rest there.
pub fn rest(target: &impl Interface, property: &str, value: f32) -> Result<()> {
    let k = key(target, property)?;
    let t = now();
    TRACKS.with(|m| m.borrow_mut().insert(k, resting(t, value as f64)));
    target.cast::<CompositionObject>()?.StopAnimation(&HSTRING::from(property))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_macos() {
        assert_eq!(Spring::SMOOTH, Spring { duration: 0.38, bounce: 0.0 });
        assert_eq!(Spring::SNAPPY, Spring { duration: 0.42, bounce: 0.12 });
        assert_eq!(Spring::BOUNCY, Spring { duration: 0.5, bounce: 0.25 });
    }

    #[test]
    fn period_is_time_constant() {
        // d / 2π s in 100 ns ticks.
        assert_eq!(period(Spring::SMOOTH).Duration, 604_789);
        assert_eq!(period(Spring::SNAPPY).Duration, 668_451);
        assert_eq!(period(Spring::BOUNCY).Duration, 795_775);
    }

    #[test]
    fn damping_from_bounce() {
        assert_eq!(damping_ratio(Spring::SMOOTH), 1.0);
        assert!((damping_ratio(Spring::SNAPPY) - 0.88).abs() < 1e-6);
        assert!((damping_ratio(Spring::BOUNCY) - 0.75).abs() < 1e-6);
        // Negative bounce = overdamped.
        assert!((damping_ratio(Spring { duration: 0.5, bounce: -0.5 }) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn first_run_starts_at_rest() {
        let t = next_track(None, 1.0, 40.0, Spring::SNAPPY);
        assert_eq!((t.from, t.to, t.v0, t.start), (40.0, 40.0, 0.0, 1.0));
    }

    #[test]
    fn retarget_carries_velocity() {
        let first = next_track(Some(resting(0.0, 0.0)), 0.0, 100.0, Spring::SNAPPY);
        assert_eq!(first.v0, 0.0);
        let (pos, vel) = first.state(0.1);
        assert!(vel > 0.0);
        let back = next_track(Some(first), 0.1, 0.0, Spring::SMOOTH);
        assert!((back.from - pos).abs() < 1e-9 && (back.v0 - vel).abs() < 1e-9);
        assert_eq!(back.to, 0.0);
    }
}
