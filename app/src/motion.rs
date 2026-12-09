//! Motion system: SwiftUI-style springs driven by CoreAnimation.
//!
//! Every animation is a `CASpringAnimation` created from a perceptual duration
//! and bounce (the same parameters as SwiftUI's `.smooth` / `.snappy`), so the
//! springs run on the render server — zero CPU per frame on our side.
//!
//! Animations are *interruptible*: the from-value is always read from the
//! presentation layer, so retargeting mid-flight continues from where the
//! shape currently is instead of jumping. They also keep their *velocity*:
//! each animated value has a [`SpringTrack`] (the analytic solution of the
//! spring it is on), so a retarget asks the track how fast the value is moving
//! now and hands that to `CASpringAnimation.initialVelocity`.
//!
//! Layers that must move as one (the island body, its glass, black layer, rim
//! and content) are sprung as a [`Group`]: one snapshot of all their on-screen
//! values, one model change, and the same spring and initial velocity for all.
//!
//! `DYN_SLOW=<factor>` (e.g. `DYN_SLOW=5`) stretches every animation and its
//! delays by that factor — the stand-in for Debug ▸ Slow Animations, which
//! AppKit apps don't get. Unset or invalid → 1.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, Message};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect};
use objc2_foundation::{NSNumber, NSString, NSValue};
use objc2_quartz_core::{
    CABasicAnimation, CACurrentMediaTime, CALayer, CAMediaTiming, CAMediaTimingFunction, CASpringAnimation,
    CATransaction, kCAMediaTimingFunctionEaseInEaseOut,
};

pub use dyn_style::Spring;
use dyn_style::SpringTrack;

// ---------------------------------------------------------------- slow motion

/// Animation time factor from `DYN_SLOW` (read once; default 1).
pub fn slow() -> f64 {
    static SLOW: OnceLock<f64> = OnceLock::new();
    *SLOW.get_or_init(|| parse_slow(std::env::var("DYN_SLOW").ok().as_deref()))
}

fn parse_slow(v: Option<&str>) -> f64 {
    v.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|f| f.is_finite() && *f > 0.0)
        .unwrap_or(1.0)
}

/// `t` seconds of animation (or of a delay tied to one), scaled by [`slow`].
pub fn secs(t: f64) -> f64 {
    t * slow()
}

fn slowed(spring: Spring) -> Spring {
    Spring { duration: secs(spring.duration), ..spring }
}

/// Run `f` with implicit animations off (layer changes apply instantly).
pub fn no_actions<R>(f: impl FnOnce() -> R) -> R {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    let r = f();
    CATransaction::commit();
    r
}

// ---------------------------------------------------------------- velocity

thread_local! {
    /// Spring each animated value is on, per (layer address, component).
    /// Main thread only (all layer work is); entries are replaced on every
    /// retarget, so the table never outgrows the set of animated layers.
    static TRACKS: RefCell<HashMap<(usize, &'static str), SpringTrack>> = RefCell::new(HashMap::new());
}

fn layer_id(layer: &CALayer) -> usize {
    layer as *const CALayer as usize
}

/// Start new spring tracks for `layer`'s changing components (`(name, on-screen
/// value, target)`) at time `t` and return the `initialVelocity` for the animation.
///
/// A vector property (bounds, position) is one `CASpringAnimation` with one
/// scalar `initialVelocity` — a fraction of the distance per second, shared by
/// all its components. We take it from the component that travels furthest:
/// it dominates what the eye sees, and components that were retargeted
/// together (the usual case) share the same ratio anyway.
fn carry_velocity(layer: &CALayer, spring: Spring, t: f64, comps: &[(&'static str, f64, f64)]) -> f64 {
    let id = layer_id(layer);
    TRACKS.with(|tracks| {
        let mut tracks = tracks.borrow_mut();
        let mut best: Option<(f64, f64)> = None;
        for &(name, from, to) in comps {
            let key = (id, name);
            let v0 = tracks.get(&key).map_or(0.0, |old| {
                let next = old.retarget(t, to, spring);
                // The track only knows springs we started; if the value was
                // moved some other way it no longer describes the layer.
                let slack = 2.0_f64.max(0.15 * (old.to - old.from).abs());
                if (next.from - from).abs() <= slack { next.v0 } else { 0.0 }
            });
            let dist = (to - from).abs();
            if dist < 1e-6 {
                tracks.remove(&key);
                continue;
            }
            let track = SpringTrack { spring, start: t, from, to, v0 };
            tracks.insert(key, track);
            if best.is_none_or(|(d, _)| dist > d) {
                best = Some((dist, track.initial_velocity_ratio()));
            }
        }
        best.map_or(0.0, |(_, ratio)| ratio)
    })
}

// ---------------------------------------------------------------- animations

/// A `CASpringAnimation` for `key` with `spring`'s perceptual duration and
/// bounce (already slowed) and an initial velocity as a fraction of the
/// distance per second.
fn ca_spring(spring: Spring, key: &str, velocity: f64) -> Retained<CASpringAnimation> {
    let anim = CASpringAnimation::initWithPerceptualDuration_bounce(
        CASpringAnimation::alloc(),
        spring.duration,
        spring.bounce,
    );
    anim.setKeyPath(Some(&NSString::from_str(key)));
    anim.setInitialVelocity(velocity);
    anim.setDuration(anim.settlingDuration());
    anim
}

/// Which value of a layer we animate.
enum Val {
    Rect(CGRect),
    Point(CGPoint),
    Num(CGFloat),
}

impl Val {
    fn object(&self) -> Retained<AnyObject> {
        unsafe {
            match *self {
                Val::Rect(r) => Retained::into_super(Retained::into_super(NSValue::valueWithRect(r))),
                Val::Point(p) => Retained::into_super(Retained::into_super(NSValue::valueWithPoint(p))),
                Val::Num(n) => Retained::into_super(Retained::into_super(Retained::into_super(
                    NSNumber::new_f64(n),
                ))),
            }
        }
    }
}

fn presentation(layer: &CALayer) -> Retained<CALayer> {
    unsafe { layer.presentationLayer() }.unwrap_or_else(|| layer.retain())
}

fn add(layer: &CALayer, spring: Spring, velocity: f64, key: &str, from: Val, to: Val) {
    let anim = ca_spring(spring, key, velocity);
    unsafe {
        anim.setFromValue(Some(&from.object()));
        anim.setToValue(Some(&to.object()));
    }
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str(key)));
}

/// Geometry of a layer that springs.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geo {
    bounds: CGRect,
    position: CGPoint,
    radius: CGFloat,
}

impl Geo {
    fn of(layer: &CALayer) -> Geo {
        Geo { bounds: layer.bounds(), position: layer.position(), radius: layer.cornerRadius() }
    }

    fn components(from: &Geo, to: &Geo) -> [(&'static str, f64, f64); 5] {
        [
            ("bounds.w", from.bounds.size.width, to.bounds.size.width),
            ("bounds.h", from.bounds.size.height, to.bounds.size.height),
            ("position.x", from.position.x, to.position.x),
            ("position.y", from.position.y, to.position.y),
            ("cornerRadius", from.radius, to.radius),
        ]
    }
}

/// Layers that spring together: their on-screen values are captured before
/// the model changes, then every changed geometric property (bounds,
/// position, corner radius) springs from there to the new model value.
///
/// The first layer is the *lead*: its tracks decide the initial velocity,
/// which every layer of the group shares, so they stay in lockstep (no gap
/// between the shape and its glass when a spring is retargeted mid-flight).
pub struct Group {
    items: Vec<(Retained<CALayer>, Geo)>,
}

impl Group {
    /// Capture the on-screen geometry of `layers` (lead first).
    pub fn take(layers: &[&CALayer]) -> Group {
        Group { items: layers.iter().map(|l| (l.retain(), Geo::of(&presentation(l)))).collect() }
    }

    /// On-screen bounds of `layer` when the group was taken.
    pub fn bounds_of(&self, layer: &CALayer) -> Option<CGRect> {
        self.items.iter().find(|(l, _)| std::ptr::eq(&**l, layer)).map(|(_, g)| g.bounds)
    }

    /// Spring `layer` from `frame` (in its superlayer) instead of from its
    /// on-screen value — for a layer that is invisible now, so it comes in
    /// from where it lines up with the shape. Call after the model change.
    pub fn start_from_frame(&mut self, layer: &CALayer, frame: CGRect) {
        let anchor = layer.anchorPoint();
        let model = layer.bounds();
        if let Some((_, g)) = self.items.iter_mut().find(|(l, _)| std::ptr::eq(&**l, layer)) {
            g.bounds = CGRect::new(model.origin, frame.size);
            g.position = CGPoint::new(
                frame.origin.x + anchor.x * frame.size.width,
                frame.origin.y + anchor.y * frame.size.height,
            );
        }
    }

    /// Spring every layer from its captured value to its model value. Returns
    /// the shared initial velocity (for other animations tied to the lead,
    /// such as the shadow path).
    pub fn spring(self, spring: Spring) -> f64 {
        let spring = slowed(spring);
        let Some((lead, from)) = self.items.first() else { return 0.0 };
        let velocity = carry_velocity(lead, spring, CACurrentMediaTime(), &Geo::components(from, &Geo::of(lead)));
        for (layer, from) in &self.items {
            let to = Geo::of(layer);
            if from.bounds != to.bounds {
                add(layer, spring, velocity, "bounds", Val::Rect(from.bounds), Val::Rect(to.bounds));
            }
            if from.position != to.position {
                add(layer, spring, velocity, "position", Val::Point(from.position), Val::Point(to.position));
            }
            if (from.radius - to.radius).abs() > 0.01 {
                add(layer, spring, velocity, "cornerRadius", Val::Num(from.radius), Val::Num(to.radius));
            }
        }
        velocity
    }
}

/// Seconds until a `spring` (slowed) started with `velocity` (as returned by
/// [`Group::spring`]) has settled — the duration of that very animation, plus
/// a frame.
pub fn settle_secs(spring: Spring, velocity: f64) -> f64 {
    ca_spring(slowed(spring), "bounds", velocity).settlingDuration() + secs(1.0 / 60.0)
}

/// Run `apply` (which changes a layer's model geometry — directly or through
/// AppKit, e.g. `NSView::setFrame`) and spring every geometric property that
/// changed from its current on-screen value to the new model value, keeping
/// the velocity it had.
pub fn spring_change(layer: &CALayer, spring: Spring, apply: impl FnOnce()) {
    let group = Group::take(&[layer]);
    no_actions(apply);
    group.spring(spring);
}

/// Set a layer's `shadowPath` and spring it from the on-screen path with
/// `velocity` (the shape's — see [`Group::spring`]), so the shadow follows the
/// shape (a path-less shadow would re-render the whole subtree offscreen on
/// every change). Both paths must have the same elements (see `shape`).
pub fn spring_shadow_path(layer: &CALayer, spring: Spring, velocity: f64, path: &objc2_core_graphics::CGPath) {
    let from = presentation(layer).shadowPath();
    no_actions(|| layer.setShadowPath(Some(path)));
    let Some(from) = from else { return };
    let anim = ca_spring(slowed(spring), "shadowPath", velocity);
    // SAFETY: CGPath is a CF type, toll-free bridged to an Objective-C object.
    unsafe {
        let f = &*(&*from as *const objc2_core_graphics::CGPath as *const AnyObject);
        let t = &*(path as *const objc2_core_graphics::CGPath as *const AnyObject);
        anim.setFromValue(Some(f));
        anim.setToValue(Some(t));
    }
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str("shadowPath")));
}

/// Ease-in-out tween of the numeric `key` (duration and delay get [`secs`]).
fn tween(layer: &CALayer, key: &str, from: f64, to: f64, duration: f64, delay: f64, anim_key: &str) {
    let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
    unsafe {
        anim.setFromValue(Some(&Val::Num(from).object()));
        anim.setToValue(Some(&Val::Num(to).object()));
        anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseInEaseOut,
        )));
        anim.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    anim.setDuration(secs(duration));
    if delay > 0.0 {
        anim.setBeginTime(CACurrentMediaTime() + secs(delay));
    }
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str(anim_key)));
}

/// Ease-in-out fade with a delay — used to bring content in after the shape
/// has started to open (Apple staggers content behind the morph).
pub fn fade(layer: &CALayer, to: f32, duration: f64, delay: f64) {
    let from = presentation(layer).opacity();
    no_actions(|| layer.setOpacity(to));
    tween(layer, "opacity", f64::from(from), f64::from(to), duration, delay, "fade");
}

/// Fade a layer's `shadowOpacity` to `to` over `duration`.
pub fn fade_shadow(layer: &CALayer, to: f32, duration: f64) {
    let from = presentation(layer).shadowOpacity();
    no_actions(|| layer.setShadowOpacity(to));
    if (from - to).abs() > 1e-3 {
        tween(layer, "shadowOpacity", f64::from(from), f64::from(to), duration, 0.0, "shadowFade");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(layer: &CALayer, name: &'static str) -> SpringTrack {
        TRACKS.with(|t| t.borrow()[&(layer_id(layer), name)])
    }

    #[test]
    fn slow_parses_factor() {
        assert_eq!(parse_slow(None), 1.0);
        assert_eq!(parse_slow(Some("5")), 5.0);
        assert_eq!(parse_slow(Some(" 2.5 ")), 2.5);
        assert_eq!(parse_slow(Some("0")), 1.0);
        assert_eq!(parse_slow(Some("-3")), 1.0);
        assert_eq!(parse_slow(Some("fast")), 1.0);
        assert_eq!(parse_slow(Some("inf")), 1.0);
    }

    #[test]
    fn velocity_carries_on_retarget() {
        let layer = CALayer::new();
        let s = Spring::SNAPPY;
        // Fresh: starts from rest.
        assert_eq!(carry_velocity(&layer, s, 10.0, &[("bounds.w", 0.0, 100.0)]), 0.0);
        // 80 ms in, reverse towards 0 from where the spring is: velocity kept.
        let (pos, vel) = track(&layer, "bounds.w").state(10.08);
        assert!(vel > 0.0);
        let ratio = carry_velocity(&layer, s, 10.08, &[("bounds.w", pos, 0.0)]);
        let expect = vel / (0.0 - pos);
        assert!(ratio < 0.0, "{ratio}");
        assert!((ratio - expect).abs() < 1e-9, "{ratio} vs {expect}");
        assert_eq!(track(&layer, "bounds.w").v0, vel);
    }

    #[test]
    fn velocity_dropped_when_value_moved_elsewhere() {
        let layer = CALayer::new();
        let s = Spring::SMOOTH;
        carry_velocity(&layer, s, 5.0, &[("position.x", 0.0, 100.0)]);
        // On-screen value far from the track's: start from rest.
        assert_eq!(carry_velocity(&layer, s, 5.05, &[("position.x", 400.0, 0.0)]), 0.0);
    }

    #[test]
    fn settled_value_has_no_velocity() {
        let layer = CALayer::new();
        let s = Spring::SMOOTH;
        carry_velocity(&layer, s, 1.0, &[("bounds.h", 0.0, 50.0)]);
        let ratio = carry_velocity(&layer, s, 4.0, &[("bounds.h", 50.0, 80.0)]);
        assert!(ratio.abs() < 1e-3, "{ratio}");
    }

    #[test]
    fn dominant_component_sets_velocity() {
        let layer = CALayer::new();
        let s = Spring::SMOOTH;
        carry_velocity(&layer, s, 2.0, &[("bounds.w", 0.0, 300.0), ("bounds.h", 0.0, 10.0)]);
        let (w, wv) = track(&layer, "bounds.w").state(2.05);
        let (h, _) = track(&layer, "bounds.h").state(2.05);
        let ratio = carry_velocity(&layer, s, 2.05, &[("bounds.w", w, 400.0), ("bounds.h", h, 12.0)]);
        // Width travels further than height: its ratio wins.
        let expect = wv / (400.0 - w);
        assert!((ratio - expect).abs() < 1e-9, "{ratio} vs {expect}");
    }
}
