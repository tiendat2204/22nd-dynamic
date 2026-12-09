//! A small progress ring around an activity glyph (the download activity,
//! `glance::Ring`): a dim track circle and a tinted arc from 12 o'clock,
//! clockwise. The arc's end springs to each new fraction; an unknown size
//! shows a quarter arc spinning on the render server (no CPU per frame).

use objc2::rc::Retained;
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGMutablePath};
use objc2_foundation::{NSNumber, NSString};
use objc2_quartz_core::{kCALineCapRound, CABasicAnimation, CALayer, CAMediaTiming, CAShapeLayer};

use crate::motion::{self, no_actions};

/// Stroke width of the ring, points.
const LINE: CGFloat = 2.0;
/// Arc shown while the size is unknown.
const SPIN_ARC: CGFloat = 0.28;
/// Seconds per turn of the unknown-size arc.
const SPIN_SECS: f64 = 1.1;
const SPIN_KEY: &str = "ringSpin";
const END_KEY: &str = "strokeEnd";

pub struct ProgressRing {
    /// Holds both shapes; rotated by the spin.
    root: Retained<CALayer>,
    track: Retained<CAShapeLayer>,
    arc: Retained<CAShapeLayer>,
}

impl ProgressRing {
    /// Built hidden, as a sublayer of `parent`.
    pub fn new(parent: &CALayer) -> ProgressRing {
        let root = CALayer::new();
        let track = CAShapeLayer::new();
        let arc = CAShapeLayer::new();
        for s in [&track, &arc] {
            s.setFillColor(None);
            s.setLineWidth(LINE);
            s.setLineCap(unsafe { kCALineCapRound });
            root.addSublayer(s);
        }
        track.setStrokeColor(Some(&CGColor::new_generic_gray(1.0, 0.22)));
        no_actions(|| {
            arc.setStrokeEnd(0.0);
            root.setHidden(true);
        });
        parent.addSublayer(&root);
        ProgressRing { root, track, arc }
    }

    /// Centre the ring (`diameter` across) in `frame` (the parent's coordinates, y up).
    pub fn layout(&self, frame: CGRect, diameter: CGFloat, scale: CGFloat) {
        let d = diameter;
        let bounds = CGRect::new(CGPoint::ZERO, CGSize::new(d, d));
        let r = (d - LINE) / 2.0;
        // From 12 o'clock clockwise (y up: π/2 down to π/2 − 2π).
        let path = CGMutablePath::new();
        let top = std::f64::consts::FRAC_PI_2;
        unsafe { CGMutablePath::add_arc(Some(&path), std::ptr::null(), d / 2.0, d / 2.0, r, top, top - std::f64::consts::TAU, true) };
        no_actions(|| {
            self.root.setBounds(bounds);
            self.root.setPosition(CGPoint::new(frame.origin.x + frame.size.width / 2.0, frame.origin.y + frame.size.height / 2.0));
            for s in [&self.track, &self.arc] {
                s.setFrame(bounds);
                s.setPath(Some(&path));
                s.setContentsScale(scale);
            }
        });
    }

    /// Show `progress` (`None`: spinning) in `rgb`; `animate` springs the arc's end.
    pub fn set(&self, progress: Option<f32>, (r, g, b): (f64, f64, f64), animate: bool) {
        self.arc.setStrokeColor(Some(&CGColor::new_srgb(r, g, b, 1.0)));
        let spin_key = NSString::from_str(SPIN_KEY);
        // SAFETY: reads the layer's animation for a key we set ourselves.
        let spinning = unsafe { self.root.animationForKey(&spin_key) }.is_some();
        let target = progress.map_or(SPIN_ARC, |p| CGFloat::from(p.clamp(0.0, 1.0)));
        let shown = unsafe { self.arc.presentationLayer() }
            .and_then(|p| p.downcast::<CAShapeLayer>().ok())
            .map_or(self.arc.strokeEnd(), |p| p.strokeEnd());
        no_actions(|| {
            self.root.setHidden(false);
            self.arc.setStrokeEnd(target);
        });
        if animate && (shown - target).abs() > 1e-3 && !motion::fades() {
            let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(END_KEY)));
            unsafe {
                anim.setFromValue(Some(&NSNumber::new_f64(shown)));
                anim.setToValue(Some(&NSNumber::new_f64(target)));
            }
            anim.setDuration(motion::secs(0.35));
            self.arc.addAnimation_forKey(&anim, Some(&NSString::from_str(END_KEY)));
        }
        match (progress.is_none(), spinning) {
            // Decorative loop: only while motion runs and loops are allowed.
            (true, false) if motion::springs().loops && !motion::fades() => {
                let spin = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.rotation.z")));
                unsafe {
                    spin.setFromValue(Some(&NSNumber::new_f64(0.0)));
                    // Clockwise on a y-up layer.
                    spin.setToValue(Some(&NSNumber::new_f64(-std::f64::consts::TAU)));
                }
                spin.setDuration(SPIN_SECS);
                spin.setRepeatCount(f32::INFINITY);
                self.root.addAnimation_forKey(&spin, Some(&spin_key));
            }
            (false, true) => self.root.removeAnimationForKey(&spin_key),
            _ => {}
        }
    }

    /// The pill is not the island (expanded, resting): end the spin (an endless
    /// render-server loop otherwise); what it shows stays for the fade-out.
    pub fn stop(&self) {
        self.root.removeAnimationForKey(&NSString::from_str(SPIN_KEY));
    }

    /// Off: hidden, nothing running.
    pub fn hide(&self) {
        if self.root.isHidden() {
            return;
        }
        no_actions(|| self.root.setHidden(true));
        self.root.removeAllAnimations();
        self.arc.removeAllAnimations();
    }
}
