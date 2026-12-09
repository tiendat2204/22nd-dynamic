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
//! Composition's `Period` is not the oscillation period (as the docs word
//! it) but the spring's time constant `1 / ω`. Measured on DWM
//! (`tests::period_probe`, 40 samples over 0.8 s per run, Windows 11 26300):
//! `Period` 50 ms / `DampingRatio` 0.3 peaks at 1.370 after ≈ 0.17 s (1/ω
//! predicts 1.372 at 0.165 s; a 50 ms oscillation would peak at 0.026 s); the
//! 1/ω model fits every run to an RMS of 0.004–0.007 (≈ 8 ms start latency),
//! the "one oscillation" readings miss by 0.16–0.45. Hence
//! `Period = d / (2π)` and `DampingRatio = ζ`:
//!
//! | spring | d | b | Period | DampingRatio |
//! |---|---|---|---|---|
//! | SMOOTH (Snappy collapse) | 0.38 s | 0 | 60.5 ms | 1.0 (critically damped, no overshoot) |
//! | SNAPPY (Snappy expand) | 0.42 s | 0.12 | 66.8 ms | 0.88 (~0.3 % overshoot) |
//! | BOUNCY (Snappy pop) | 0.5 s | 0.25 | 79.6 ms | 0.75 (~2.8 % overshoot) |
//! | Natural collapse | 0.45 s | 0 | 71.6 ms | 1.0 |
//! | Natural expand | 0.5 s | 0.15 | 79.6 ms | 0.85 (~0.6 % overshoot) |
//! | Natural pop | 0.5 s | 0.3 | 79.6 ms | 0.7 (~4.6 % overshoot) |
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
use windows::UI::Composition::{AnimationDelayBehavior, CompositionObject, Compositor, SpringScalarNaturalMotionAnimation};
use windows_numerics::Vector2;

pub use dyn_style::Spring;
use dyn_style::SpringTrack;

/// NaturalMotion `Period`: the time constant `d / 2π` (`1 / ω`), in 100 ns
/// ticks — measured, see the module docs and `tests::period_probe`.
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

impl Natural {
    /// The spring this animation runs.
    pub fn spring(&self) -> Spring {
        self.spring
    }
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

/// Where `track` says its channel is at `now`, and how fast it moves: a run
/// started with a delay ([`spring_from`]) holds its first value until then.
pub fn track_state(track: &SpringTrack, now: f64) -> (f64, f64) {
    if now < track.start {
        (track.from, 0.0)
    } else {
        track.state(now)
    }
}

/// Below this a channel counts as at rest (units, units/s): a hundredth of
/// a DIP, or of the scale.
const MOVING_EPS: f64 = 0.01;

/// The channel is still on its way at `now` (moving, or not yet at its target).
pub fn track_moving(track: &SpringTrack, now: f64) -> bool {
    let (pos, vel) = track_state(track, now);
    vel.abs() > MOVING_EPS || (pos - track.to).abs() > MOVING_EPS
}

/// The run that starts at `now` towards `to`, from where `prev` predicts the
/// channel is and keeping its velocity. `None` when the channel has no
/// history: its on-screen value is unknown, so the run starts with `v0` 0 and
/// nothing is recorded (a guessed start would give the next retarget a
/// made-up velocity; it starts from rest too until a [`rest`] or [`stop`]).
pub fn next_track(prev: Option<SpringTrack>, now: f64, to: f64, spring: Spring) -> Option<SpringTrack> {
    prev.map(|p| {
        let (from, v0) = track_state(&p, now);
        SpringTrack { spring, start: now, from, to, v0 }
    })
}

/// Initial velocity (units/s) for a run: the track's, 0 without one or when
/// it isn't finite.
fn initial_velocity(track: Option<SpringTrack>) -> f32 {
    track.map_or(0.0, |t| if t.v0.is_finite() { t.v0 as f32 } else { 0.0 })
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
        if let Some(n) = next {
            m.insert(k, n);
        }
        next
    });
    anim.anim.SetInitialVelocity(initial_velocity(track))?;
    anim.anim.SetFinalValue(&boxed(value)?)?;
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), &anim.anim)
}

/// Position and velocity the channel has right now, per its track (`None`
/// without one).
pub fn state(target: &impl Interface, property: &str) -> Result<Option<(f64, f64)>> {
    let k = key(target, property)?;
    let t = now();
    Ok(TRACKS.with(|m| m.borrow().get(&k).map(|tr| track_state(tr, t))))
}

/// Any of `properties` of `target` is still springing.
pub fn moving(target: &impl Interface, properties: &[&str]) -> Result<bool> {
    let t = now();
    for p in properties {
        let k = key(target, p)?;
        if TRACKS.with(|m| m.borrow().get(&k).is_some_and(|tr| track_moving(tr, t))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Spring `property` from `from` (moving at `v0` units/s) to `to` after
/// `delay` seconds, holding `from` meanwhile. For a channel that is re-based
/// (FLIP) or that must start late (content following the container).
#[allow(clippy::too_many_arguments)]
pub fn spring_from(
    c: &Compositor,
    target: &impl Interface,
    property: &str,
    from: f32,
    v0: f32,
    to: f32,
    spring: Spring,
    delay: f64,
) -> Result<()> {
    let a = c.CreateSpringScalarAnimation()?;
    a.SetPeriod(period(spring))?;
    a.SetDampingRatio(damping_ratio(spring))?;
    a.SetInitialValue(&boxed(from)?)?;
    a.SetInitialVelocity(if v0.is_finite() { v0 } else { 0.0 })?;
    a.SetFinalValue(&boxed(to)?)?;
    if delay > 0.0 {
        a.SetDelayTime(secs(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    let k = key(target, property)?;
    let track = SpringTrack { spring, start: now() + delay.max(0.0), from: from.into(), to: to.into(), v0: v0.into() };
    TRACKS.with(|m| m.borrow_mut().insert(k, track));
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), &a)
}

/// [`spring_to`] starting `delay` seconds from now (from where the channel
/// is now, with its velocity); no delay = [`spring_to`]. The delay needs
/// the channel's track (its held start value): an untracked channel starts
/// at once (callers [`rest`] their channels first).
pub fn spring_after(c: &Compositor, target: &impl Interface, property: &str, to: f32, spring: Spring, delay: f64) -> Result<()> {
    let state = state(target, property)?;
    debug_assert!(delay <= 0.0 || state.is_some(), "spring_after: delay on an untracked channel ({property})");
    match state {
        Some((from, v0)) if delay > 0.0 => spring_from(c, target, property, from as f32, v0 as f32, to, spring, delay),
        _ => spring_to(target, property, to, &natural_motion(c, spring)?),
    }
}

/// Stop any animation on `property` (it keeps its current value).
pub fn stop(target: &impl Interface, property: &str) -> Result<()> {
    let k = key(target, property)?;
    let t = now();
    TRACKS.with(|m| {
        if let Some(track) = m.borrow_mut().get_mut(&k) {
            *track = resting(t, track_state(track, t).0);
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

/// Seconds as a Composition `TimeSpan` (100 ns ticks; negative = 0).
pub fn secs(s: f64) -> TimeSpan {
    TimeSpan { Duration: (s.max(0.0) * 1e7).round() as i64 }
}

/// A cubic-bezier easing curve: its two control points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve(pub (f32, f32), pub (f32, f32));

/// Content transitions (`timing::CONTENT`): a strong ease-out.
pub const CONTENT_EASE: Curve = Curve((0.2, 0.0), (0.0, 1.0));

/// Ease scalar `property` of `target` (e.g. `"Opacity"`, `"Scale.X"`) to `to`
/// over `duration` after `delay` (seconds), from the value it shows now:
/// along `curve`, or Composition's default keyframe easing.
pub fn ease(
    c: &Compositor,
    target: &impl Interface,
    property: &str,
    to: f32,
    duration: f64,
    delay: f64,
    curve: Option<Curve>,
) -> Result<()> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
    match curve {
        Some(Curve((x1, y1), (x2, y2))) => {
            let e = c.CreateCubicBezierEasingFunction(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 })?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &e)?;
        }
        None => a.InsertKeyFrame(1.0, to)?,
    }
    a.SetDuration(secs(duration))?;
    if delay > 0.0 {
        a.SetDelayTime(secs(delay))?;
    }
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), &a)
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
        let n = dyn_style::Springs::NATURAL;
        assert_eq!(period(n.collapse).Duration, 716_197);
        assert_eq!(period(n.expand).Duration, 795_775);
        assert_eq!(period(n.pop).Duration, 795_775);
        assert!((damping_ratio(n.expand) - 0.85).abs() < 1e-6 && (damping_ratio(n.pop) - 0.7).abs() < 1e-6);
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
    fn untracked_channel_starts_at_rest_and_records_nothing() {
        let t = next_track(None, 1.0, 40.0, Spring::SNAPPY);
        assert_eq!(t, None);
        assert_eq!(initial_velocity(t), 0.0);
        // So the next retarget of that channel also starts from rest.
        assert_eq!(initial_velocity(next_track(t, 1.1, 0.0, Spring::SMOOTH)), 0.0);
    }

    #[test]
    fn retarget_carries_velocity() {
        let first = next_track(Some(resting(0.0, 0.0)), 0.0, 100.0, Spring::SNAPPY).unwrap();
        assert_eq!(first.v0, 0.0);
        let (pos, vel) = first.state(0.1);
        assert!(vel > 0.0);
        let back = next_track(Some(first), 0.1, 0.0, Spring::SMOOTH).unwrap();
        assert_eq!(initial_velocity(Some(back)), back.v0 as f32);
        assert!((back.from - pos).abs() < 1e-9 && (back.v0 - vel).abs() < 1e-9);
        assert_eq!(back.to, 0.0);
    }

    #[test]
    fn delayed_run_holds_its_start_until_it_begins() {
        let t = SpringTrack { spring: Spring::SNAPPY, start: 1.0, from: 0.4, to: 1.0, v0: 2.0 };
        assert_eq!(track_state(&t, 0.99), (0.4, 0.0));
        assert!(track_moving(&t, 0.99), "not at its target yet");
        // Retargeted during the delay: from the held value, at rest.
        let n = next_track(Some(t), 0.99, 0.0, Spring::SMOOTH).unwrap();
        assert_eq!((n.from, n.v0, n.start), (0.4, 0.0, 0.99));
        // After the start it follows the spring.
        assert_eq!(track_state(&t, 1.1), t.state(1.1));
    }

    #[test]
    fn settled_channel_is_not_moving() {
        assert!(!track_moving(&resting(0.0, 5.0), 3.0));
        let run = next_track(Some(resting(0.0, 0.0)), 0.0, 100.0, Spring::SMOOTH).unwrap();
        assert!(track_moving(&run, 0.05));
        assert!(!track_moving(&run, 10.0));
    }

    #[test]
    fn timespan_from_seconds() {
        assert_eq!(secs(0.28).Duration, 2_800_000);
        assert_eq!(secs(-1.0).Duration, 0);
    }

    #[test]
    fn content_ease_is_a_strong_ease_out() {
        assert_eq!(CONTENT_EASE, Curve((0.2, 0.0), (0.0, 1.0)));
    }

    /// What NaturalMotion's `Period` means, measured on the real compositor:
    /// springs 0 → 1 on a property set, stopped after `t` and read back (a
    /// stopped animation leaves its current value), fitted against
    /// `Period` = 1/ω (our mapping), = 2π/ω (one undamped oscillation, the
    /// docs' wording) and = one damped oscillation; plus the time each run
    /// reports done (scoped batch). Prints the numbers.
    /// `cargo test -p app-win motion::tests::period_probe -- --ignored --nocapture`
    #[test]
    #[ignore = "drives the real compositor (no window); manual"]
    fn period_probe() {
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        use windows::Foundation::TypedEventHandler;
        use windows::UI::Composition::CompositionBatchTypes;
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};

        let _queue = crate::window::dispatcher_queue().expect("dispatcher queue");
        let c = Compositor::new().expect("compositor");
        let pump_until = |end: Instant| loop {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            if Instant::now() >= end {
                break;
            }
            std::thread::yield_now();
        };
        let name = HSTRING::from("v");
        let anim = |period_s: f64, zeta: f32| {
            let a = c.CreateSpringScalarAnimation().unwrap();
            a.SetPeriod(secs(period_s)).unwrap();
            a.SetDampingRatio(zeta).unwrap();
            a.SetInitialValue(&boxed(0.0).unwrap()).unwrap();
            a.SetFinalValue(&boxed(1.0).unwrap()).unwrap();
            a
        };
        // The spring's value at each of `ts` (s after its start), from one
        // run: a key-frame "sampler" per time, started with the spring (same
        // commit, same frame), copies `v` through an expression and ends at
        // its time; a finished animation's value is synced back to the
        // property set, so it can be read once all have ended. (A running
        // animation can't be read: stop-and-read returns the static value.)
        let samples = |period_s: f64, zeta: f32, ts: &[f64]| -> Vec<f64> {
            let ps = c.CreatePropertySet().unwrap();
            ps.InsertScalar(&name, 0.0).unwrap();
            let names: Vec<HSTRING> = (0..ts.len()).map(|i| HSTRING::from(format!("s{i}"))).collect();
            for n in &names {
                ps.InsertScalar(n, -99.0).unwrap();
            }
            ps.StartAnimation(&name, &anim(period_s, zeta)).unwrap();
            for (n, &t) in names.iter().zip(ts) {
                let k = c.CreateScalarKeyFrameAnimation().unwrap();
                k.SetReferenceParameter(&HSTRING::from("p"), &ps).unwrap();
                k.InsertExpressionKeyFrame(0.0, &HSTRING::from("p.v")).unwrap();
                k.InsertExpressionKeyFrame(1.0, &HSTRING::from("p.v")).unwrap();
                k.SetDuration(secs(t)).unwrap();
                ps.StartAnimation(n, &k).unwrap();
            }
            let end = ts.iter().copied().fold(0.0, f64::max);
            pump_until(Instant::now() + Duration::from_secs_f64(end + 1.0));
            names
                .iter()
                .map(|n| {
                    let mut v = f32::NAN;
                    ps.TryGetScalar(n, &mut v).unwrap();
                    f64::from(v)
                })
                .collect()
        };
        // Seconds until the run's batch completes.
        let done_after = |period_s: f64, zeta: f32| -> f64 {
            let ps = c.CreatePropertySet().unwrap();
            ps.InsertScalar(&name, 0.0).unwrap();
            let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation).unwrap();
            let t0 = Instant::now();
            ps.StartAnimation(&name, &anim(period_s, zeta)).unwrap();
            batch.End().unwrap();
            let done: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            let d = done.clone();
            batch
                .Completed(&TypedEventHandler::new(move |_, _| {
                    *d.lock().unwrap() = Some(Instant::now());
                    Ok(())
                }))
                .unwrap();
            let limit = t0 + Duration::from_secs(20);
            while done.lock().unwrap().is_none() && Instant::now() < limit {
                pump_until(Instant::now() + Duration::from_millis(1));
            }
            let at = *done.lock().unwrap();
            at.map_or(f64::NAN, |t| (t - t0).as_secs_f64())
        };

        // The three readings of `Period` as the SwiftUI-style duration (2π/ω).
        let models = |p: f64, z: f64| {
            [
                ("1/omega (ours)", 2.0 * std::f64::consts::PI * p),
                ("2pi/omega (undamped oscillation)", p),
                ("damped oscillation", p * (1.0 - z * z).max(0.0).sqrt()),
            ]
        };
        // Hand-picked runs, then the shared Natural tokens through `period` /
        // `damping_ratio` exactly as the island starts them.
        let natural = dyn_style::Springs::NATURAL;
        let token = |s: Spring| (period(s).Duration as f64 / 1e7, damping_ratio(s));
        let runs = [(0.2, 0.3_f32), (0.05, 0.3), (0.1, 1.0), token(natural.expand), token(natural.pop), token(natural.collapse)];
        for (p, z) in runs {
            let ts: Vec<f64> = (1..=40).map(|i| f64::from(i) * 0.02).collect();
            let vs = samples(p, z, &ts);
            println!("\nPeriod {p:.4} s, DampingRatio {z}: t -> value");
            for (t, v) in ts.iter().zip(&vs) {
                print!("{t:.2}:{v:.3} ");
            }
            println!();
            let zf = f64::from(z);
            let fits: Vec<f64> = models(p, zf)
                .into_iter()
                .map(|(label, d)| {
                    let s = Spring { duration: d, bounce: 1.0 - zf };
                    // Best start latency 0..60 ms (the run starts on a compositor frame).
                    let (rms, lag) = (0..=60)
                        .map(|ms| {
                            let lag = f64::from(ms) / 1000.0;
                            let e: f64 =
                                ts.iter().zip(&vs).map(|(&t, &v)| (v - s.state_at(t - lag, 0.0, 1.0, 0.0).0).powi(2)).sum();
                            ((e / ts.len() as f64).sqrt(), lag)
                        })
                        .fold((f64::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
                    println!("  model {label:34} duration {d:.4} s: rms {rms:.4} (lag {:.0} ms)", lag * 1000.0);
                    rms
                })
                .collect();
            println!("  batch completed after {:.3} s", done_after(p, z));
            // `Period` = 1/ω tracks the compositor within a few hundredths;
            // the oscillation readings are far off.
            assert!(fits[0] < 0.02, "1/ω rms {}", fits[0]);
            assert!(fits[1] > 5.0 * fits[0] && fits[2] > 5.0 * fits[0], "{fits:?}");
        }
    }
}
