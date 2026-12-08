//! Motion system: SwiftUI-style springs driven by CoreAnimation.
//!
//! Every animation is a `CASpringAnimation` created from a perceptual duration
//! and bounce (the same parameters as SwiftUI's `.smooth` / `.snappy`), so the
//! springs run on the render server — zero CPU per frame on our side.
//!
//! Animations are *interruptible*: the from-value is always read from the
//! presentation layer, so retargeting mid-flight continues from where the
//! shape currently is instead of jumping.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, Message};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect};
use objc2_foundation::{NSNumber, NSString, NSValue};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CASpringAnimation,
    CATransaction, kCAMediaTimingFunctionEaseInEaseOut,
};

/// A spring described like SwiftUI: how long it feels and how much it bounces.
#[derive(Clone, Copy, Debug)]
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

    fn make(&self, key: &str) -> Retained<CASpringAnimation> {
        let anim = CASpringAnimation::initWithPerceptualDuration_bounce(
            CASpringAnimation::alloc(),
            self.duration,
            self.bounce,
        );
        anim.setKeyPath(Some(&NSString::from_str(key)));
        anim.setDuration(anim.settlingDuration());
        anim
    }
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
    unsafe { layer.presentationLayer() }
        .map(|p| unsafe { Retained::cast_unchecked::<CALayer>(p) })
        .unwrap_or_else(|| layer.retain())
}

fn add(layer: &CALayer, spring: Spring, key: &str, from: Val, to: Val) {
    let anim = spring.make(key);
    unsafe {
        anim.setFromValue(Some(&from.object()));
        anim.setToValue(Some(&to.object()));
    }
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str(key)));
}

/// Run `apply` (which changes a layer's model geometry — directly or through
/// AppKit, e.g. `NSView::setFrame`) and spring every geometric property that
/// changed from its current on-screen value to the new model value.
pub fn spring_change(layer: &CALayer, spring: Spring, apply: impl FnOnce()) {
    let p = presentation(layer);
    let (fb, fp, fr) = (p.bounds(), p.position(), p.cornerRadius());

    CATransaction::begin();
    CATransaction::setDisableActions(true);
    apply();
    CATransaction::commit();

    let (tb, tp, tr) = (layer.bounds(), layer.position(), layer.cornerRadius());
    if fb != tb {
        add(layer, spring, "bounds", Val::Rect(fb), Val::Rect(tb));
    }
    if fp != tp {
        add(layer, spring, "position", Val::Point(fp), Val::Point(tp));
    }
    if (fr - tr).abs() > 0.01 {
        add(layer, spring, "cornerRadius", Val::Num(fr), Val::Num(tr));
    }
}

/// Set a layer's `shadowPath` and spring it from the on-screen path, so the
/// shadow follows the shape's springs (a path-less shadow would re-render the
/// whole subtree offscreen on every change).
pub fn spring_shadow_path(layer: &CALayer, spring: Spring, path: &objc2_core_graphics::CGPath) {
    let from = presentation(layer).shadowPath();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setShadowPath(Some(path));
    CATransaction::commit();
    let Some(from) = from else { return };
    let anim = spring.make("shadowPath");
    // SAFETY: CGPath is a CF type, toll-free bridged to an Objective-C object.
    unsafe {
        let f = &*(&*from as *const objc2_core_graphics::CGPath as *const AnyObject);
        let t = &*(path as *const objc2_core_graphics::CGPath as *const AnyObject);
        anim.setFromValue(Some(f));
        anim.setToValue(Some(t));
    }
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str("shadowPath")));
}

/// Ease-in-out fade with a delay — used to bring content in after the shape
/// has started to open (Apple staggers content behind the morph).
pub fn fade(layer: &CALayer, to: f32, duration: f64, delay: f64) {
    let from = presentation(layer).opacity();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setOpacity(to);
    CATransaction::commit();
    let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    unsafe {
        anim.setFromValue(Some(&Val::Num(from as f64).object()));
        anim.setToValue(Some(&Val::Num(to as f64).object()));
        anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseInEaseOut,
        )));
        anim.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    anim.setDuration(duration);
    if delay > 0.0 {
        anim.setBeginTime(objc2_quartz_core::CACurrentMediaTime() + delay);
    }
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str("fade")));
}
