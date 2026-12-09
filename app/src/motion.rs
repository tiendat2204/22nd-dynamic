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
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{msg_send, AllocAnyThread, Message};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSNumber, NSString, NSValue};
use objc2_quartz_core::{
    kCAMediaTimingFunctionEaseIn, kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut, kCATransitionFade,
    CAAnimation, CAAnimationGroup, CABasicAnimation, CACurrentMediaTime, CALayer, CAMediaTiming, CAMediaTimingFunction,
    CASpringAnimation, CATransaction, CATransform3D, CATransition, NSValueCATransform3DAdditions,
};

pub use dyn_style::timing::ContentTransition;
pub use dyn_style::{Motion, Spring};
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

    /// On-screen corner radius of `layer` when the group was taken.
    pub fn radius_of(&self, layer: &CALayer) -> Option<CGFloat> {
        self.items.iter().find(|(l, _)| std::ptr::eq(&**l, layer)).map(|(_, g)| g.radius)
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
    ///
    /// With Reduce Motion on, nothing springs: the layers jump to their model
    /// values and the change cross-fades instead (returns 0).
    pub fn spring(self, spring: Spring) -> f64 {
        match motion_for(spring, crate::accessibility::reduce_motion()) {
            Motion::Spring(spring) => self.run(spring),
            Motion::Fade { duration } => {
                if self.moved() {
                    self.cross_fade(duration);
                }
                0.0
            }
        }
    }

    /// Spring every layer from its captured value to its model value with a
    /// given initial `velocity` (another animation's, to move in lockstep
    /// with it) instead of the lead's carried one. No Reduce Motion fade:
    /// the caller decides how a reduced change looks.
    pub fn spring_with(self, spring: Spring, velocity: f64) {
        let spring = slowed(spring);
        for (layer, from) in &self.items {
            let to = Geo::of(layer);
            if from.bounds != to.bounds {
                add(layer, spring, velocity, "bounds", Val::Rect(from.bounds), Val::Rect(to.bounds));
            }
            if from.position != to.position {
                add(layer, spring, velocity, "position", Val::Point(from.position), Val::Point(to.position));
            }
        }
    }

    /// Some layer's model geometry differs from what was captured.
    pub fn moved(&self) -> bool {
        self.items.iter().any(|(layer, from)| geo_moved(from, &Geo::of(layer)))
    }

    fn run(self, spring: Spring) -> f64 {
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

    /// Reduce Motion: stop any spring in flight (the model already holds the
    /// target), forget the tracks and cross-fade the lead's parent from the
    /// old picture to the new one.
    fn cross_fade(self, duration: f64) {
        let keys = ["bounds", "position", "cornerRadius"].map(NSString::from_str);
        for (layer, _) in &self.items {
            for k in &keys {
                layer.removeAnimationForKey(k);
            }
            let id = layer_id(layer);
            TRACKS.with(|t| t.borrow_mut().retain(|(l, _), _| *l != id));
        }
        let Some(parent) = self.items.first().and_then(|(lead, _)| lead.superlayer()) else { return };
        let fade = CATransition::new();
        unsafe {
            fade.setType(kCATransitionFade);
            fade.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
        }
        fade.setDuration(secs(duration));
        parent.addAnimation_forKey(&fade, Some(&NSString::from_str("reducedFade")));
    }
}

/// `from` and `to` differ in a way [`Group::spring`] would animate.
fn geo_moved(from: &Geo, to: &Geo) -> bool {
    from.bounds != to.bounds || from.position != to.position || (from.radius - to.radius).abs() > 0.01
}

/// How a change with `spring` moves: the spring itself, or — with Reduce
/// Motion — a short cross-fade. An instant change (the `animate == false`
/// path) stays instant either way.
pub fn motion_for(spring: Spring, reduce_motion: bool) -> Motion {
    if spring.duration <= INSTANT {
        Motion::Spring(spring)
    } else {
        dyn_style::motion(spring, reduce_motion)
    }
}

/// Springs this short are a "jump" (`Island::apply` with `animate == false`).
const INSTANT: f64 = 0.01;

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

/// Spring one scalar `key` path of `layer` (e.g. `bounds.size.height`, which
/// leaves a running `bounds.size.width` animation alone) from `from` to `to`.
/// The caller sets the model value. Reduce Motion: no animation (instant).
pub fn spring_scalar(layer: &CALayer, spring: Spring, key: &str, from: f64, to: f64) {
    let ns_key = NSString::from_str(key);
    if crate::accessibility::reduce_motion() || (from - to).abs() < 1e-6 {
        layer.removeAnimationForKey(&ns_key);
        return;
    }
    add(layer, slowed(spring), 0.0, key, Val::Num(from), Val::Num(to));
}

/// Initial velocity (fraction of the distance per second) for springing
/// `layer`'s components `comps` — `(name, on-screen value, target)`, in any
/// units — with `spring`, starting `delay` seconds (slowed) from now; carried
/// from the spring they were on. A spring that was started with a delay
/// reads as not yet begun during it (its start value, its initial velocity).
pub fn carry(layer: &CALayer, spring: Spring, delay: f64, comps: &[(&'static str, f64, f64)]) -> f64 {
    carry_velocity(layer, slowed(spring), CACurrentMediaTime() + secs(delay), comps)
}

/// Spring the scalar `key` path of `layer` from `from` to `to` with initial
/// `velocity` (see [`carry`]), `delay` seconds (slowed) from now, holding
/// `from` until then; stored as `anim_key`. The caller sets the model value.
#[allow(clippy::too_many_arguments)]
pub fn spring_key(layer: &CALayer, spring: Spring, velocity: f64, delay: f64, key: &str, anim_key: &str, from: f64, to: f64) {
    let ns_key = NSString::from_str(anim_key);
    if (from - to).abs() < 1e-9 {
        layer.removeAnimationForKey(&ns_key);
        return;
    }
    let anim = ca_spring(slowed(spring), key, velocity);
    unsafe {
        anim.setFromValue(Some(&Val::Num(from).object()));
        anim.setToValue(Some(&Val::Num(to).object()));
        anim.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    if delay > 0.0 {
        anim.setBeginTime(CACurrentMediaTime() + secs(delay));
    }
    layer.addAnimation_forKey(&anim, Some(&ns_key));
}

/// Set a layer's `shadowPath` and spring it from the on-screen path with
/// `velocity` (the shape's — see [`Group::spring`]), so the shadow follows the
/// shape (a path-less shadow would re-render the whole subtree offscreen on
/// every change). Both paths must have the same elements (see `shape`).
pub fn spring_shadow_path(layer: &CALayer, spring: Spring, velocity: f64, path: &objc2_core_graphics::CGPath) {
    let from = presentation(layer).shadowPath();
    no_actions(|| layer.setShadowPath(Some(path)));
    let Some(from) = from else { return };
    if matches!(motion_for(spring, crate::accessibility::reduce_motion()), Motion::Fade { .. }) {
        layer.removeAnimationForKey(&NSString::from_str("shadowPath"));
        return;
    }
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

/// Spring a `CGPath` property `key` of `layer` (e.g. a `CAShapeLayer`'s
/// `path`) from `from` to `to` with initial `velocity`. Both paths must have
/// the same element list. The caller sets the model value. Reduce Motion: no
/// animation (the caller cross-fades if it wants one).
pub fn spring_path(layer: &CALayer, key: &str, spring: Spring, velocity: f64, from: &objc2_core_graphics::CGPath, to: &objc2_core_graphics::CGPath) {
    let ns_key = NSString::from_str(key);
    if matches!(motion_for(spring, crate::accessibility::reduce_motion()), Motion::Fade { .. }) {
        layer.removeAnimationForKey(&ns_key);
        return;
    }
    let anim = ca_spring(slowed(spring), key, velocity);
    // SAFETY: CGPath is a CF type, toll-free bridged to an Objective-C object.
    unsafe {
        let f = &*(from as *const objc2_core_graphics::CGPath as *const AnyObject);
        let t = &*(to as *const objc2_core_graphics::CGPath as *const AnyObject);
        anim.setFromValue(Some(f));
        anim.setToValue(Some(t));
    }
    layer.addAnimation_forKey(&anim, Some(&ns_key));
}

/// Ease a `CGPath` property `key` of `layer` from `from` to `to` over
/// `duration` (slowed). The caller sets the model value.
pub fn ease_path(layer: &CALayer, key: &str, duration: f64, from: &objc2_core_graphics::CGPath, to: &objc2_core_graphics::CGPath) {
    let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
    // SAFETY: as in `spring_path`.
    unsafe {
        let f = &*(from as *const objc2_core_graphics::CGPath as *const AnyObject);
        let t = &*(to as *const objc2_core_graphics::CGPath as *const AnyObject);
        anim.setFromValue(Some(f));
        anim.setToValue(Some(t));
        anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
    }
    anim.setDuration(secs(duration));
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str(key)));
}

/// The spring a value is on, slowed by [`slow`] (real seconds), for tracks
/// kept outside this module.
pub fn real(spring: Spring) -> Spring {
    slowed(spring)
}

// ---------------------------------------------------------------- press

/// Reduce Motion for press feedback: the one place it is gated (opacity
/// only, no scale, no spring).
fn press_reduced() -> bool {
    crate::accessibility::reduce_motion()
}

/// Press feedback on a control's layer: `down` dips it to `timing::PRESS`
/// (scale about its centre + opacity, ease-out over `PRESS.down`); up springs
/// it back to rest with `Spring::SNAPPY`. Starts from what is on screen, so a
/// quick tap reverses mid-dip without a jump.
pub fn press(layer: &CALayer, down: bool) {
    press_with(layer, down, press_reduced());
}

/// Where a press goes: scale, opacity, and whether it springs there
/// (release with motion) or eases (press down, or any Reduce Motion change).
#[derive(Clone, Copy, Debug, PartialEq)]
struct PressTarget {
    scale: f64,
    opacity: f32,
    spring: bool,
}

fn press_target(down: bool, reduced: bool) -> PressTarget {
    let p = dyn_style::timing::PRESS;
    PressTarget {
        scale: if down && !reduced { p.scale } else { 1.0 },
        opacity: if down { p.opacity as f32 } else { 1.0 },
        spring: !down && !reduced,
    }
}

fn press_with(layer: &CALayer, down: bool, reduced: bool) {
    let p = dyn_style::timing::PRESS;
    let target = press_target(down, reduced);
    let on_screen = presentation(layer);
    let (from_t, from_o) = (on_screen.transform(), on_screen.opacity());
    let to_t = centred_scale(target.scale, layer.bounds().size, layer.anchorPoint());
    let to_o = target.opacity;
    no_actions(|| {
        layer.setTransform(to_t);
        layer.setOpacity(to_o);
    });
    let anim = |key: &str| -> Retained<CABasicAnimation> {
        if !target.spring {
            let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
            unsafe {
                a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut)));
            }
            a.setDuration(secs(p.down));
            a
        } else {
            Retained::into_super(ca_spring(slowed(Spring::SNAPPY), key, 0.0))
        }
    };
    let t = anim("transform");
    unsafe {
        t.setFromValue(Some(&NSValue::valueWithCATransform3D(from_t)));
        t.setToValue(Some(&NSValue::valueWithCATransform3D(to_t)));
    }
    layer.addAnimation_forKey(&t, Some(&NSString::from_str("press")));
    let o = anim("opacity");
    unsafe {
        o.setFromValue(Some(&Val::Num(f64::from(from_o)).object()));
        o.setToValue(Some(&Val::Num(f64::from(to_o)).object()));
    }
    layer.addAnimation_forKey(&o, Some(&NSString::from_str("pressFade")));
}

/// Spring a layer's scale (about its centre) to `scale` with `spring`, from
/// what is on screen, so a quick toggle reverses smoothly. Reduce Motion:
/// the change cross-fades instead.
pub fn spring_scale(layer: &CALayer, scale: f64, spring: Spring) {
    let from = presentation(layer).transform();
    let to = centred_scale(scale, layer.bounds().size, layer.anchorPoint());
    no_actions(|| layer.setTransform(to));
    let key = NSString::from_str("scale");
    match motion_for(spring, crate::accessibility::reduce_motion()) {
        Motion::Spring(spring) => {
            let a = ca_spring(slowed(spring), "transform", 0.0);
            unsafe {
                a.setFromValue(Some(&NSValue::valueWithCATransform3D(from)));
                a.setToValue(Some(&NSValue::valueWithCATransform3D(to)));
            }
            layer.addAnimation_forKey(&a, Some(&key));
        }
        Motion::Fade { duration } => {
            layer.removeAnimationForKey(&key);
            let fade = CATransition::new();
            unsafe { fade.setType(kCATransitionFade) };
            fade.setDuration(secs(duration));
            layer.addAnimation_forKey(&fade, Some(&NSString::from_str("scaleFade")));
        }
    }
}

/// Attention bounce (`timing::ATTENTION`): the layer jumps to `a.scale` about
/// its centre and springs back to rest, `delay` seconds (slowed) from now.
/// A new bounce replaces one in flight (same key) — never a pile-up.
/// Reduce Motion: nothing.
pub fn attention(layer: &CALayer, a: dyn_style::timing::Attention, delay: f64) {
    let key = NSString::from_str("attention");
    if crate::accessibility::reduce_motion() {
        layer.removeAnimationForKey(&key);
        return;
    }
    let from = centred_scale(a.scale, layer.bounds().size, layer.anchorPoint());
    let rest = CATransform3D::new_scale(1.0, 1.0, 1.0);
    no_actions(|| layer.setTransform(rest));
    let anim = ca_spring(slowed(a.spring), "transform", 0.0);
    unsafe {
        anim.setFromValue(Some(&NSValue::valueWithCATransform3D(from)));
        anim.setToValue(Some(&NSValue::valueWithCATransform3D(rest)));
        anim.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    if delay > 0.0 {
        anim.setBeginTime(CACurrentMediaTime() + secs(delay));
    }
    layer.addAnimation_forKey(&anim, Some(&key));
}

/// Rolling number (`timing::ROLL`): the next text pushes the old one out
/// upwards (`up`, a rising value) or downwards. Reduce Motion: a cross-fade.
/// The caller sets the text right after, in the same transaction.
pub fn roll(layer: &CALayer, up: bool, duration: f64) {
    // Keep the rolling digits inside the label.
    layer.setMasksToBounds(true);
    let t = CATransition::new();
    unsafe {
        if crate::accessibility::reduce_motion() {
            t.setType(kCATransitionFade);
        } else {
            t.setType(objc2_quartz_core::kCATransitionPush);
            // A text field's layer draws flipped: "from bottom" enters from
            // below on screen (checked frame by frame under `DYN_SLOW`).
            t.setSubtype(Some(if up {
                objc2_quartz_core::kCATransitionFromBottom
            } else {
                objc2_quartz_core::kCATransitionFromTop
            }));
        }
        t.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut)));
    }
    t.setDuration(secs(duration));
    layer.addAnimation_forKey(&t, Some(&NSString::from_str("roll")));
}

/// Ease a layer's `backgroundColor` to `to` over `duration` (from what is on
/// screen); nothing happens when it is already `to`.
pub fn fade_background(layer: &CALayer, to: &objc2_core_graphics::CGColor, duration: f64) {
    let model = layer.backgroundColor();
    if model.as_deref().is_some_and(|c| objc2_core_graphics::CGColor::equal_to_color(Some(c), Some(to))) {
        return;
    }
    let from = presentation(layer).backgroundColor();
    no_actions(|| layer.setBackgroundColor(Some(to)));
    let Some(from) = from else { return };
    let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("backgroundColor")));
    // SAFETY: CGColor is a CF type, toll-free bridged to an Objective-C object.
    unsafe {
        let f = &*(&*from as *const objc2_core_graphics::CGColor as *const AnyObject);
        let t = &*(to as *const objc2_core_graphics::CGColor as *const AnyObject);
        anim.setFromValue(Some(f));
        anim.setToValue(Some(t));
        anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
    }
    anim.setDuration(secs(duration));
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str("backgroundColor")));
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

/// [`fade`] from a known `from` (a layer just set up in this transaction,
/// whose presentation still shows an older value).
pub fn fade_from(layer: &CALayer, from: f32, to: f32, duration: f64, delay: f64) {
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

// ---------------------------------------------------------------- content

/// `filters` name of the transition blur (key path `filters.contentBlur.inputRadius`).
const BLUR: &str = "contentBlur";
/// Animation key of a content transition (one `CAAnimationGroup`).
const CONTENT_KEY: &str = "content";

// CIFilter lives in CoreImage; make sure it is loaded (QuartzCore pulls it in
// anyway, but don't rely on that).
#[link(name = "CoreImage", kind = "framework")]
extern "C" {}

/// What content looks like on screen during a transition.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    opacity: f64,
    scale: f64,
    blur: f64,
}

impl Look {
    /// Fully in: opaque, full size, sharp.
    const SHOWN: Look = Look { opacity: 1.0, scale: 1.0, blur: 0.0 };

    /// Fully out: transparent, shrunk and blurred (or just transparent when
    /// motion is `reduced`).
    fn hidden(t: &ContentTransition, reduced: bool) -> Look {
        if reduced {
            Look { opacity: 0.0, ..Look::SHOWN }
        } else {
            Look { opacity: 0.0, scale: t.scale, blur: t.blur }
        }
    }

    /// The look at `opacity` on the way between [`Look::hidden`] and
    /// [`Look::SHOWN`]. Every transition runs all three values on one curve
    /// between two such looks, so a layer at rest or in flight is always on
    /// this line — which lets a layer at rest (no transition running, model
    /// tidied up) be read back from its opacity alone.
    fn at(opacity: f64, t: &ContentTransition, reduced: bool) -> Look {
        let h = Look::hidden(t, reduced);
        let k = opacity.clamp(0.0, 1.0);
        Look { opacity: k, scale: h.scale + (1.0 - h.scale) * k, blur: h.blur * (1.0 - k) }
    }

    fn close(&self, o: &Look) -> bool {
        (self.opacity - o.opacity).abs() < 1e-3 && (self.scale - o.scale).abs() < 1e-4 && (self.blur - o.blur).abs() < 1e-2
    }
}

/// `scale` about the centre of a layer of `size` whose anchor is `anchor`
/// (a view's backing layer anchors at its bottom-left corner, and AppKit owns
/// its anchor and position — so the centre is kept by the transform itself).
fn centred_scale(scale: f64, size: CGSize, anchor: CGPoint) -> CATransform3D {
    let cx = (0.5 - anchor.x) * size.width;
    let cy = (0.5 - anchor.y) * size.height;
    let mut m = CATransform3D::new_scale(scale, scale, 1.0);
    m.m41 = cx * (1.0 - scale);
    m.m42 = cy * (1.0 - scale);
    m
}

/// A `CIGaussianBlur` named [`BLUR`] with `radius`.
fn blur_filter(radius: f64) -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"CIFilter")?;
    unsafe {
        let f: Option<Retained<AnyObject>> = msg_send![class, filterWithName: &*NSString::from_str("CIGaussianBlur")];
        let f = f?;
        let _: () = msg_send![&f, setDefaults];
        let _: () = msg_send![&f, setName: &*NSString::from_str(BLUR)];
        let _: () = msg_send![&f, setValue: &*NSNumber::new_f64(radius), forKey: &*NSString::from_str("inputRadius")];
        Some(f)
    }
}

/// Blur radius of the presentation layer `p`'s transition blur, if it has one.
fn presented_blur(p: &CALayer) -> Option<f64> {
    let filters = p.filters()?;
    let name = NSString::from_str(BLUR);
    filters.iter().find_map(|f| unsafe {
        let n: Option<Retained<NSString>> = msg_send![&f, name];
        if n.is_some_and(|n| *n == *name) {
            let v: Option<Retained<AnyObject>> = msg_send![&f, valueForKey: &*NSString::from_str("inputRadius")];
            v?.downcast::<NSNumber>().ok().map(|n| n.as_f64())
        } else {
            None
        }
    })
}

thread_local! {
    /// Transition each content layer is on: (generation, going in). Main thread only.
    static CONTENT: RefCell<HashMap<usize, (u64, bool)>> = RefCell::new(HashMap::new());
}

/// Bring content in (iOS-style): fade up, grow from `t.scale` and sharpen from
/// `t.blur`, after `t.in_delay` — one `CAAnimationGroup`. Retargets from
/// what is on screen; the blur filter is dropped once in, so text rests crisp
/// and no offscreen pass remains.
pub fn content_in(layer: &CALayer, t: &ContentTransition) {
    let reduced = crate::accessibility::reduce_motion();
    content(layer, &content_transition(t, reduced), true, reduced);
}

/// Send content out: fade, shrink to `t.scale` and blur to `t.blur` over
/// `t.out_duration`.
pub fn content_out(layer: &CALayer, t: &ContentTransition) {
    let reduced = crate::accessibility::reduce_motion();
    content(layer, &content_transition(t, reduced), false, reduced);
}

/// `t`, or with Reduce Motion a plain [`REDUCED_FADE`](dyn_style::timing::REDUCED_FADE)
/// cross-fade: no delay, no scale, no blur.
fn content_transition(t: &ContentTransition, reduced: bool) -> ContentTransition {
    if !reduced {
        return *t;
    }
    let fade = dyn_style::timing::REDUCED_FADE;
    ContentTransition { out_duration: fade, in_duration: fade, in_delay: 0.0, scale: 1.0, blur: 0.0 }
}

/// One content transition; `reduced` (Reduce Motion) fades only.
fn content(layer: &CALayer, t: &ContentTransition, on: bool, reduced: bool) {
    let id = layer_id(layer);
    let key = NSString::from_str(CONTENT_KEY);
    let running = unsafe { layer.animationForKey(&key) }.is_some();
    if running && CONTENT.with(|c| c.borrow().get(&id).is_some_and(|&(_, was)| was == on)) {
        return; // Already heading there: don't restart (or re-delay) it.
    }
    // In flight: read every value off the presentation layer. At rest (or not
    // yet on screen, when the model holds the end values but AppKit may have
    // reset the transform): the look that goes with the opacity.
    let shown = unsafe { layer.presentationLayer() };
    let p = shown.clone().unwrap_or_else(|| layer.retain());
    let opacity = f64::from(p.opacity());
    let at = Look::at(opacity, t, reduced);
    let from = match shown {
        Some(p) if running => Look { opacity, scale: p.transform().m11, blur: presented_blur(&p).unwrap_or(at.blur) },
        _ => at,
    };
    let to = if on { Look::SHOWN } else { Look::hidden(t, reduced) };
    let size = layer.bounds().size;
    let anchor = layer.anchorPoint();
    let gen = CONTENT.with(|c| {
        let mut c = c.borrow_mut();
        let gen = c.get(&id).map_or(0, |&(g, _)| g) + 1;
        c.insert(id, (gen, on));
        gen
    });

    if from.close(&to) {
        // Nothing to animate (e.g. re-applying the same mode): settle the model.
        no_actions(|| {
            layer.removeAnimationForKey(&key);
            layer.setOpacity(to.opacity as f32);
            layer.setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0));
            unsafe { layer.setFilters(None) };
        });
        return;
    }

    let blur = from.blur > 0.0 || to.blur > 0.0;
    no_actions(|| {
        layer.setOpacity(to.opacity as f32);
        layer.setTransform(centred_scale(to.scale, size, anchor));
        let filter = if blur { blur_filter(to.blur) } else { None };
        unsafe { layer.setFilters(filter.map(|f| NSArray::from_retained_slice(&[f])).as_deref()) };
    });

    let (duration, delay) = if on { (secs(t.in_duration), secs(t.in_delay)) } else { (secs(t.out_duration), 0.0) };
    let basic = |key: &str, from: Retained<AnyObject>, to: Retained<AnyObject>| {
        let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
        unsafe {
            a.setFromValue(Some(&from));
            a.setToValue(Some(&to));
        }
        a.setDuration(duration);
        Retained::into_super(Retained::into_super(a))
    };
    let num = |v: f64| Val::Num(v).object();
    let xform = |s: f64| unsafe {
        Retained::into_super(Retained::into_super(NSValue::valueWithCATransform3D(centred_scale(s, size, anchor))))
    };
    let mut parts: Vec<Retained<CAAnimation>> = vec![
        basic("opacity", num(from.opacity), num(to.opacity)),
        basic("transform", xform(from.scale), xform(to.scale)),
    ];
    if blur {
        parts.push(basic(&format!("filters.{BLUR}.inputRadius"), num(from.blur), num(to.blur)));
    }
    let group = CAAnimationGroup::animation();
    group.setAnimations(Some(&NSArray::from_retained_slice(&parts)));
    group.setDuration(duration);
    unsafe {
        group.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(if on {
            kCAMediaTimingFunctionEaseOut
        } else {
            kCAMediaTimingFunctionEaseIn
        })));
        group.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    if delay > 0.0 {
        group.setBeginTime(CACurrentMediaTime() + delay);
    }
    layer.addAnimation_forKey(&group, Some(&key));

    // At rest: drop the blur (crisp text, no offscreen pass) and, once out,
    // the shrink too (the layer is invisible; `Look::at` restores it).
    let layer = layer.retain();
    let tidy = delay + duration + secs(1.0 / 60.0);
    crate::island::dispatch_after(tidy, move || {
        if CONTENT.with(|c| c.borrow().get(&id).is_some_and(|&(g, _)| g == gen)) {
            no_actions(|| {
                unsafe { layer.setFilters(None) };
                layer.setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(layer: &CALayer, name: &'static str) -> SpringTrack {
        TRACKS.with(|t| t.borrow()[&(layer_id(layer), name)])
    }

    #[test]
    fn reduce_motion_turns_springs_into_fades() {
        let fade = Motion::Fade { duration: dyn_style::timing::REDUCED_FADE };
        for s in [Spring::SMOOTH, Spring::SNAPPY, Spring::BOUNCY] {
            assert_eq!(motion_for(s, true), fade);
            assert_eq!(motion_for(s, false), Motion::Spring(s));
        }
    }

    #[test]
    fn reduced_content_is_a_short_plain_fade() {
        let t = dyn_style::timing::CONTENT;
        assert_eq!(content_transition(&t, false), t);
        let r = content_transition(&t, true);
        let fade = dyn_style::timing::REDUCED_FADE;
        assert_eq!((r.in_duration, r.out_duration, r.in_delay), (fade, fade, 0.0));
        assert_eq!((r.scale, r.blur), (1.0, 0.0));
        // So the reduced looks only fade.
        assert_eq!(Look::hidden(&r, true), Look { opacity: 0.0, ..Look::SHOWN });
    }

    #[test]
    fn unchanged_geometry_does_not_cross_fade() {
        let g = Geo { bounds: CGRect::new(CGPoint::ZERO, CGSize::new(200.0, 34.0)), position: CGPoint::new(100.0, 17.0), radius: 17.0 };
        assert!(!geo_moved(&g, &g));
        assert!(!geo_moved(&g, &Geo { radius: 17.005, ..g }));
        assert!(geo_moved(&g, &Geo { radius: 20.0, ..g }));
        assert!(geo_moved(&g, &Geo { position: CGPoint::new(101.0, 17.0), ..g }));
        assert!(geo_moved(&g, &Geo { bounds: CGRect::new(CGPoint::ZERO, CGSize::new(210.0, 34.0)), ..g }));
        // A group whose model never changed reports no move.
        let layer = CALayer::new();
        layer.setBounds(g.bounds);
        assert!(!Group::take(&[&layer]).moved());
    }

    #[test]
    fn instant_change_stays_instant() {
        let jump = Spring { duration: 0.001, bounce: 0.0 };
        assert_eq!(motion_for(jump, true), Motion::Spring(jump));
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
    fn delayed_spring_reverses_from_its_start() {
        let layer = CALayer::new();
        let s = Spring::SNAPPY;
        // Started at t = 3 with a 0.025 s lag: the track begins at 3.025.
        carry_velocity(&layer, s, 3.025, &[("x", 0.0, 100.0)]);
        // Reversed at 3.01, inside the lag: nothing has moved, no velocity carried.
        assert_eq!(carry_velocity(&layer, s, 3.01, &[("x", 0.0, -50.0)]), 0.0);
        assert_eq!(track(&layer, "x").from, 0.0);
    }

    #[test]
    fn spring_key_holds_its_start_through_the_delay() {
        let layer = CALayer::new();
        spring_key(&layer, Spring::SNAPPY, 0.0, 0.025, "transform.scale", "k", 0.5, 1.0);
        let a = unsafe { layer.animationForKey(&NSString::from_str("k")) }.expect("added");
        assert!(a.beginTime() > 0.0);
        // No travel: nothing added (and an old one removed).
        spring_key(&layer, Spring::SNAPPY, 0.0, 0.0, "transform.scale", "k", 1.0, 1.0);
        assert!(unsafe { layer.animationForKey(&NSString::from_str("k")) }.is_none());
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

    #[test]
    fn content_looks_follow_the_token() {
        let t = dyn_style::timing::CONTENT;
        assert_eq!(Look::hidden(&t, false), Look { opacity: 0.0, scale: 0.96, blur: 6.0 });
        assert!(Look::at(1.0, &t, false).close(&Look::SHOWN));
        assert!(Look::at(0.0, &t, false).close(&Look::hidden(&t, false)));
        // Halfway on every value at once (one curve drives all three).
        let mid = Look::at(0.5, &t, false);
        assert!((mid.scale - 0.98).abs() < 1e-9 && (mid.blur - 3.0).abs() < 1e-9, "{mid:?}");
        // Reduce Motion: opacity only.
        assert_eq!(Look::at(0.3, &t, true), Look { opacity: 0.3, scale: 1.0, blur: 0.0 });
    }

    #[test]
    fn content_scales_about_its_centre() {
        let size = CGSize::new(200.0, 40.0);
        for anchor in [CGPoint::new(0.0, 0.0), CGPoint::new(0.5, 0.5), CGPoint::new(1.0, 0.25)] {
            let m = centred_scale(0.96, size, anchor);
            // The centre, relative to the anchor, maps to itself.
            let (cx, cy) = ((0.5 - anchor.x) * size.width, (0.5 - anchor.y) * size.height);
            let (x, y) = (cx * m.m11 + m.m41, cy * m.m22 + m.m42);
            assert!((x - cx).abs() < 1e-9 && (y - cy).abs() < 1e-9, "{anchor:?}: {x},{y}");
            assert_eq!(m.m11, 0.96);
        }
        let id = centred_scale(1.0, size, CGPoint::new(0.0, 0.0));
        assert_eq!((id.m11, id.m41, id.m42), (1.0, 0.0, 0.0));
    }

    #[test]
    fn content_retarget_keeps_the_running_transition() {
        // A layer with no presentation (never committed) reads its model.
        let layer = CALayer::new();
        layer.setOpacity(0.0);
        content_in(&layer, &dyn_style::timing::CONTENT);
        assert_eq!(layer.opacity(), 1.0);
        let key = NSString::from_str(CONTENT_KEY);
        let first = unsafe { layer.animationForKey(&key) }.expect("group added");
        // Same direction again: left alone (no restart, no new delay).
        content_in(&layer, &dyn_style::timing::CONTENT);
        let again = unsafe { layer.animationForKey(&key) }.unwrap();
        assert!(std::ptr::eq(&*first, &*again));
        // Reverse: a new group from what is shown.
        content_out(&layer, &dyn_style::timing::CONTENT);
        assert_eq!(layer.opacity(), 0.0);
        assert!(layer.filters().is_some_and(|f| f.count() == 1), "blur filter while in flight");
    }

    #[test]
    fn press_dips_and_springs_back() {
        let p = dyn_style::timing::PRESS;
        assert_eq!(press_target(true, false), PressTarget { scale: p.scale, opacity: p.opacity as f32, spring: false });
        assert_eq!(press_target(false, false), PressTarget { scale: 1.0, opacity: 1.0, spring: true });
    }

    #[test]
    fn reduced_press_only_dims_and_never_springs() {
        let p = dyn_style::timing::PRESS;
        assert_eq!(press_target(true, true), PressTarget { scale: 1.0, opacity: p.opacity as f32, spring: false });
        assert_eq!(press_target(false, true), PressTarget { scale: 1.0, opacity: 1.0, spring: false });

        let layer = CALayer::new();
        layer.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(36.0, 32.0)));
        let identity = |t: CATransform3D| {
            (t.m11, t.m22, t.m33, t.m44, t.m41, t.m42) == (1.0, 1.0, 1.0, 1.0, 0.0, 0.0)
        };
        press_with(&layer, true, true);
        assert_eq!(layer.opacity(), p.opacity as f32);
        assert!(identity(layer.transform()), "no scale under Reduce Motion");
        press_with(&layer, false, true);
        assert_eq!(layer.opacity(), 1.0);
        assert!(identity(layer.transform()));
        // The release eases (a basic animation), it does not spring.
        let anim = unsafe { layer.animationForKey(&NSString::from_str("pressFade")) }.expect("fade added");
        assert!(!objc2::runtime::NSObjectProtocol::isKindOfClass(&*anim, <CASpringAnimation as objc2::ClassType>::class()));
    }
}
