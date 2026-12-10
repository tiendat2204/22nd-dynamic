//! Apple / Liquid Glass touches on single views: the press platter and
//! pointer glow behind a glyph button (G6), and SF Symbol effects (G5) —
//! native on macOS 14+ (`NSImageView.addSymbolEffect`, run by the render
//! server), Core Animation stand-ins elsewhere. Main thread only; CPU per
//! event, nothing per frame.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{msg_send, sel, Message};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSNumber, NSObjectProtocol, NSPoint, NSString, NSValue};
use objc2_app_kit::{NSImageView, NSView};
use objc2_quartz_core::{
    kCAGradientLayerRadial, kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut, CABasicAnimation, CAGradientLayer,
    CAKeyframeAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransform3D, NSValueCATransform3DAdditions,
};

use dyn_style::symbol::SymbolEffect;
use dyn_style::timing::{press_glow_radius, press_platter, GLYPH_PRESS};

use crate::motion::{self, no_actions, secs};

// ---------------------------------------------------------------- press platter

/// The layers behind one glyph button: a round platter and the pointer glow.
struct Behind {
    platter: Retained<CALayer>,
    glow: Retained<CAGradientLayer>,
}

thread_local! {
    /// Per button (by address). Buttons live as long as the island, so the
    /// table only ever holds the island's fixed set.
    static BEHIND: RefCell<HashMap<usize, Behind>> = RefCell::new(HashMap::new());
    /// Per image view (by address): bumped by [`stop_effects`], so a delayed
    /// native effect scheduled before it never starts.
    static EFFECT_GEN: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
}

fn effect_gen(view: &NSImageView) -> u64 {
    EFFECT_GEN.with(|g| g.borrow().get(&(view as *const NSImageView as usize)).copied().unwrap_or(0))
}

fn white(alpha: f64) -> Retained<objc2_core_graphics::CGColor> {
    objc2_app_kit::NSColor::colorWithWhite_alpha(1.0, alpha).CGColor()
}

/// The platter and glow under `own`, in `own`'s superlayer — the layer it
/// really sits in (AppKit may host a view's layer in a layer that is not
/// the superview's backing layer); `None` when it has none yet.
fn behind(button: &NSView, own: &CALayer) -> Option<(Retained<CALayer>, Retained<CAGradientLayer>)> {
    let superlayer = own.superlayer()?;
    BEHIND.with(|map| {
        let mut map = map.borrow_mut();
        let b = map.entry(button as *const NSView as usize).or_insert_with(|| {
            let platter = CALayer::new();
            platter.setBackgroundColor(Some(&white(1.0)));
            platter.setOpacity(0.0);
            let glow = CAGradientLayer::new();
            unsafe { glow.setType(kCAGradientLayerRadial) };
            glow.setStartPoint(CGPoint::new(0.5, 0.5));
            glow.setEndPoint(CGPoint::new(1.0, 1.0));
            let colors: Vec<Retained<AnyObject>> = [GLYPH_PRESS.glow_alpha, GLYPH_PRESS.glow_alpha * 0.45, 0.0]
                .iter()
                .map(|&a| unsafe { Retained::cast_unchecked::<AnyObject>(white(a)) })
                .collect();
            unsafe { glow.setColors(Some(&NSArray::from_retained_slice(&colors))) };
            let locations: Vec<_> = [0.0, 0.5, 1.0].iter().map(|&l| NSNumber::new_f64(l)).collect();
            glow.setLocations(Some(&NSArray::from_retained_slice(&locations)));
            glow.setOpacity(0.0);
            Behind { platter, glow }
        });
        // Directly under the button's own layer (its glyph is that layer's
        // contents, which any sublayer would cover); re-inserted when AppKit
        // moved the button or rebuilt the tree.
        // (Inserting moves a layer that already has a superlayer.)
        for l in [&*b.platter as &CALayer, &b.glow] {
            superlayer.insertSublayer_below(l, Some(own));
        }
        Some((b.platter.clone(), b.glow.clone()))
    })
}

/// Apple's press on a glyph button (`timing::GLYPH_PRESS`): on `down` a
/// white platter grows in behind the glyph and a radial glow spreads from
/// `pointer` (the button's own coordinates); on release the platter springs
/// away and the glow fades. Increase Contrast: platter only. Fade path:
/// opacity only (no growth, no glow). The glyph's own shrink is
/// `motion::press`.
pub fn glyph_press(button: &NSView, down: bool, pointer: Option<NSPoint>) {
    let (Some(own), Some(superview)) = (button.layer(), unsafe { button.superview() }) else { return };
    let Some((platter, glow)) = behind(button, &own) else { return };
    let s = motion::springs();
    let look = crate::polish::glyph_look(down, s.fade, crate::accessibility::increase_contrast());
    let frame = button.frame();
    let control = dyn_style::layout::Rect::new(0.0, 0.0, frame.size.width as f32, frame.size.height as f32);
    let glyph_pt = glyph_points(button, frame.size);
    let disc = press_platter(control, glyph_pt as f32);
    let centre = CGPoint::new(frame.origin.x + frame.size.width / 2.0, frame.origin.y + frame.size.height / 2.0);
    let p = GLYPH_PRESS;
    if down {
        let d = CGFloat::from(disc.w);
        let r = CGFloat::from(press_glow_radius(control));
        // Pointer in the superview, else the centre.
        let at = pointer.map_or(centre, |pt| superview.convertPoint_fromView(pt, Some(button)));
        no_actions(|| {
            platter.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(d, d)));
            platter.setCornerRadius(d / 2.0);
            platter.setPosition(centre);
            platter.setBackgroundColor(Some(&white(look.platter_alpha)));
            glow.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(2.0 * r, 2.0 * r)));
            glow.setPosition(at);
        });
        ease(&platter, "opacity", None, 1.0, p.down, "pressIn");
        if !s.fade {
            ease_scale(&platter, p.platter_scale_from, 1.0, p.down);
        }
        if look.glow {
            ease(&glow, "opacity", Some(0.0), 1.0, p.glow_grow, "glowIn");
            ease_scale(&glow, 0.05, 1.0, p.glow_grow);
        }
    } else {
        // Release: the platter shrinks back on the expand spring as it
        // fades; the glow fades where it is.
        ease(&platter, "opacity", None, 0.0, p.glow_fade, "pressIn");
        if !s.fade {
            motion::spring_scale(&platter, look.platter_scale, s.expand);
        }
        ease(&glow, "opacity", None, 0.0, p.glow_fade, "glowIn");
    }
}

/// The glyph's point size: the image's larger side, else most of the button.
fn glyph_points(button: &NSView, size: CGSize) -> CGFloat {
    let image = button
        .downcast_ref::<objc2_app_kit::NSButton>()
        .and_then(|b| b.image())
        .map(|i| i.size())
        .filter(|s| s.width > 0.0 && s.height > 0.0);
    match image {
        Some(s) => s.width.max(s.height),
        None => size.width.min(size.height) * 0.6,
    }
}

/// Ease `key` (opacity) from what is on screen (or `from`) to `to`.
fn ease(layer: &CALayer, key: &str, from: Option<f64>, to: f32, duration: f64, anim_key: &str) {
    let shown = unsafe { layer.presentationLayer() }.map_or(layer.opacity(), |p| p.opacity());
    let from = from.unwrap_or(f64::from(shown));
    no_actions(|| layer.setOpacity(to));
    let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
    unsafe {
        a.setFromValue(Some(&NSNumber::new_f64(from)));
        a.setToValue(Some(&NSNumber::new_f64(f64::from(to))));
        a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut)));
    }
    a.setDuration(secs(duration));
    layer.addAnimation_forKey(&a, Some(&NSString::from_str(anim_key)));
}

/// Ease a layer's scale (about its centre: a plain sublayer anchors there).
fn ease_scale(layer: &CALayer, from: f64, to: f64, duration: f64) {
    let t = |s: f64| CATransform3D::new_scale(s, s, 1.0);
    no_actions(|| layer.setTransform(t(to)));
    let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform")));
    unsafe {
        a.setFromValue(Some(&NSValue::valueWithCATransform3D(t(from))));
        a.setToValue(Some(&NSValue::valueWithCATransform3D(t(to))));
        a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut)));
    }
    a.setDuration(secs(duration));
    layer.addAnimation_forKey(&a, Some(&NSString::from_str("scale")));
}

// ---------------------------------------------------------------- OS version gates

/// The running macOS is at least `major.minor` (asked once per pair).
pub fn os_at_least(major: isize, minor: isize) -> bool {
    use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};
    thread_local! {
        static SEEN: RefCell<HashMap<(isize, isize), bool>> = RefCell::new(HashMap::new());
    }
    SEEN.with(|s| {
        *s.borrow_mut().entry((major, minor)).or_insert_with(|| {
            NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
                majorVersion: major,
                minorVersion: minor,
                patchVersion: 0,
            })
        })
    })
}

/// The system's own volume / brightness HUD is the segmented bar under the
/// menu-bar icon (macOS 27.2+): `HudStyle::Auto` draws segments too.
pub fn system_hud_segmented() -> bool {
    os_at_least(27, 2)
}

/// macOS 27's Liquid Glass follows System Settings › Appearance (the clear
/// ↔ opaque slider): `glass.follow_system` leaves the darkening to it.
pub fn system_glass_slider() -> bool {
    os_at_least(27, 0)
}

/// SF Symbols 7 Variable Draw (`NSImageSymbolVariableValueModeDraw`,
/// macOS 26+): the symbol configuration class answers the selector.
pub fn variable_draw() -> bool {
    thread_local! {
        static ON: bool = AnyClass::get(c"NSImageSymbolConfiguration")
            .is_some_and(|c| c.class_method(sel!(configurationWithVariableValueMode:)).is_some())
            && os_at_least(26, 0);
    }
    ON.with(|o| *o)
}

// ---------------------------------------------------------------- symbol effects

/// SF Symbols 7 Draw On (`NSSymbolDrawOnEffect`, by layer) and the Draw Off
/// that hides the glyph first, when the system has them (macOS 26+).
fn draw_effects() -> Option<(Retained<AnyObject>, Retained<AnyObject>)> {
    if !os_at_least(26, 0) {
        return None;
    }
    let on_cls = AnyClass::get(c"NSSymbolDrawOnEffect")?;
    let off_cls = AnyClass::get(c"NSSymbolDrawOffEffect")?;
    unsafe {
        let on: Option<Retained<AnyObject>> = msg_send![on_cls, effect];
        let on = on?;
        let off: Option<Retained<AnyObject>> = msg_send![off_cls, effect];
        let off = off?;
        let by_layer: bool = msg_send![&*on, respondsToSelector: sel!(effectWithByLayer)];
        let layered: Option<Retained<AnyObject>> = if by_layer { msg_send![&*on, effectWithByLayer] } else { None };
        let on = layered.unwrap_or(on);
        Some((on, off))
    }
}

/// How long a Draw On arrival may take before its effects are cleared (the
/// glyph then simply shows, whatever the effect did).
const DRAW_ON_CLEANUP: f64 = 1.0;

/// An arriving glyph (HUD, alert card): Draw On where SF Symbols 7 has it
/// and the glyph is an SF Symbol (macOS 26+), replacing the default bounce
/// (`effect` Bounce); every other effect, a drawn mark (Phosphor, logo) and
/// older systems keep [`symbol_effect`].
pub fn arrival_effect(view: &NSImageView, effect: SymbolEffect, delay: f64) {
    let s = motion::springs();
    let drawn = view.image().is_some_and(|i| crate::island::is_drawn(&i));
    let can = effect == SymbolEffect::Bounce
        && effect.allowed(&s)
        && !s.fade
        && !drawn
        && view.respondsToSelector(sel!(addSymbolEffect:options:animated:));
    let Some((on, off)) = draw_effects().filter(|_| can) else {
        symbol_effect(view, effect, delay);
        return;
    };
    let Some(once) = native_options(false) else {
        symbol_effect(view, effect, delay);
        return;
    };
    let gen = effect_gen(view);
    let view = view.retain();
    let run = move || {
        if effect_gen(&view) != gen {
            return;
        }
        unsafe {
            // Hidden at once, then drawn in stroke by stroke.
            let _: () = msg_send![&*view, addSymbolEffect: &*off, options: &*once, animated: false];
            let _: () = msg_send![&*view, addSymbolEffect: &*on, options: &*once, animated: true];
        }
        // Whatever the system made of the pair, the glyph ends up plainly
        // shown (no glyph left drawn off).
        let view2 = view.clone();
        crate::island::dispatch_after(secs(DRAW_ON_CLEANUP), move || {
            if effect_gen(&view2) == gen && view2.respondsToSelector(sel!(removeAllSymbolEffectsWithOptions:animated:)) {
                if let Some(o) = native_options(false) {
                    unsafe {
                        let _: () = msg_send![&*view2, removeAllSymbolEffectsWithOptions: &*o, animated: false];
                    }
                }
            }
        });
    };
    if delay > 0.0 {
        crate::island::dispatch_after(secs(delay), run);
    } else {
        run();
    }
}

/// `cls.effect` (an `NSSymbolEffect`), if the class exists (macOS 14+,
/// wiggle 15+).
fn native_effect(effect: SymbolEffect) -> Option<Retained<AnyObject>> {
    let name = match effect {
        SymbolEffect::Bounce => c"NSSymbolBounceEffect",
        SymbolEffect::Pulse => c"NSSymbolPulseEffect",
        SymbolEffect::Wiggle => c"NSSymbolWiggleEffect",
        SymbolEffect::Replace => return None,
    };
    let cls = AnyClass::get(name)?;
    unsafe { msg_send![cls, effect] }
}

/// `NSSymbolEffectOptions`: repeating forever (pulse) or once.
fn native_options(repeating: bool) -> Option<Retained<AnyObject>> {
    let cls = AnyClass::get(c"NSSymbolEffectOptions")?;
    unsafe {
        if repeating {
            msg_send![cls, optionsWithRepeating]
        } else {
            msg_send![cls, optionsWithNonRepeating]
        }
    }
}

/// Play `effect` on a symbol image view, `delay` seconds (slowed) from now,
/// when the motion budget allows it (`SymbolEffect::allowed`). Native SF
/// Symbol effect where the system has it, else a Core Animation stand-in
/// (bounce = `motion::attention`, pulse = an opacity loop, wiggle = a short
/// rotation shake). A pulse runs until [`stop_effects`].
pub fn symbol_effect(view: &NSImageView, effect: SymbolEffect, delay: f64) {
    let s = motion::springs();
    if !effect.allowed(&s) {
        stop_effects(view);
        return;
    }
    let native = native_effect(effect).zip(native_options(effect.timing().looping));
    // A drawn mark (Phosphor icon, logo) is no SF Symbol: native effects
    // would do nothing on it, so it gets the Core Animation stand-in.
    let drawn = view.image().is_some_and(|i| crate::island::is_drawn(&i));
    let can = !drawn && view.respondsToSelector(sel!(addSymbolEffect:options:animated:));
    match native {
        Some((e, o)) if can => {
            let gen = effect_gen(view);
            let view = view.retain();
            let run = move || {
                // Stopped (card gone, a HUD took over) while waiting.
                if effect_gen(&view) != gen {
                    return;
                }
                unsafe {
                    let _: () = msg_send![&*view, addSymbolEffect: &*e, options: &*o, animated: true];
                }
            };
            if delay > 0.0 {
                crate::island::dispatch_after(secs(delay), run);
            } else {
                run();
            }
        }
        _ => {
            let Some(layer) = view.layer() else { return };
            match effect {
                SymbolEffect::Bounce => motion::attention(&layer, dyn_style::timing::ATTENTION, delay),
                SymbolEffect::Pulse => pulse(&layer),
                SymbolEffect::Wiggle => wiggle(&layer, delay),
                SymbolEffect::Replace => motion::replace(&layer),
            }
        }
    }
}

/// Stop any running effect (a pulse) on `view`.
pub fn stop_effects(view: &NSImageView) {
    EFFECT_GEN.with(|g| *g.borrow_mut().entry(view as *const NSImageView as usize).or_insert(0) += 1);
    if view.respondsToSelector(sel!(removeAllSymbolEffects)) {
        unsafe {
            let _: () = msg_send![view, removeAllSymbolEffects];
        }
    }
    if let Some(l) = view.layer() {
        for k in ["pulse", "wiggle"] {
            l.removeAnimationForKey(&NSString::from_str(k));
        }
    }
}

/// Opacity breathes 1 → `Pulse.opacity` → 1 every period, forever (render
/// server; removed by [`stop_effects`]).
fn pulse(layer: &CALayer) {
    let t = SymbolEffect::Pulse.timing();
    let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    unsafe {
        a.setFromValue(Some(&NSNumber::new_f64(1.0)));
        a.setToValue(Some(&NSNumber::new_f64(t.opacity)));
        a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
    }
    a.setDuration(secs(t.duration / 2.0));
    a.setAutoreverses(true);
    a.setRepeatCount(f32::INFINITY);
    layer.addAnimation_forKey(&a, Some(&NSString::from_str("pulse")));
}

/// A short rotation shake about the layer's centre: `swings` left-right
/// swings of `angle_deg`, decaying, over `duration`.
fn wiggle(layer: &CALayer, delay: f64) {
    let t = SymbolEffect::Wiggle.timing();
    let size = layer.bounds().size;
    let anchor = layer.anchorPoint();
    // Rotation about the centre for a layer anchored elsewhere (a view's
    // backing layer anchors at a corner).
    let about_centre = |deg: f64| {
        let (cx, cy) = ((0.5 - anchor.x) * size.width, (0.5 - anchor.y) * size.height);
        let r = deg.to_radians();
        let mut m = CATransform3D::new_rotation(r, 0.0, 0.0, 1.0);
        // Translate the centre back where it was: p' = R·p + t, t = c − R·c.
        m.m41 = cx - (cx * r.cos() - cy * r.sin());
        m.m42 = cy - (cx * r.sin() + cy * r.cos());
        m
    };
    let n = t.swings.max(1) as usize;
    let mut values: Vec<Retained<AnyObject>> = vec![to_obj(about_centre(0.0))];
    for i in 0..n {
        let amp = t.angle_deg * (1.0 - i as f64 / n as f64);
        values.push(to_obj(about_centre(amp)));
        values.push(to_obj(about_centre(-amp)));
    }
    values.push(to_obj(about_centre(0.0)));
    let k = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("transform")));
    unsafe {
        k.setValues(Some(&NSArray::from_retained_slice(&values)));
        k.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    k.setDuration(secs(t.duration));
    if delay > 0.0 {
        k.setBeginTime(objc2_quartz_core::CACurrentMediaTime() + secs(delay));
    }
    layer.addAnimation_forKey(&k, Some(&NSString::from_str("wiggle")));
}

fn to_obj(t: CATransform3D) -> Retained<AnyObject> {
    unsafe { Retained::into_super(Retained::into_super(NSValue::valueWithCATransform3D(t))) }
}
