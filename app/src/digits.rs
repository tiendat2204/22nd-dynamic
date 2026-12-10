//! Per-digit number roll (SwiftUI `numericText`, `dyn_style::roll`): a
//! label's text is drawn by one `CATextLayer` per character slot over the
//! (now transparent) label, so only the digits that change move — the old
//! glyph leaves, the new one enters vertically (up while the value rises),
//! shrinking / growing and fading at the ends, staggered from the right.
//! The label itself stays for layout, sizing and VoiceOver.
//!
//! Everything runs on the render server: one set of animations per value
//! change, coalesced like `timing::ROLL`; nothing per frame.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, AllocAnyThread, Message};
use objc2_app_kit::{NSColor, NSFont, NSFontAttributeName, NSTextAlignment, NSTextField};
use objc2_core_foundation::{CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSDictionary, NSNumber, NSObjectProtocol, NSSize, NSString};
use objc2_quartz_core::{
    kCAAlignmentCenter, kCAMediaTimingFunctionEaseIn, CABasicAnimation, CACurrentMediaTime, CALayer, CAMediaTiming,
    CAMediaTimingFunction, CASpringAnimation, CATextLayer, CATransform3D,
};

use dyn_style::roll::{self, RollDir, DIGIT_ROLL};

use crate::motion::{self, no_actions, secs};
use crate::polish::{layer_dy, slot_xs, Align};

/// The text cell's own side padding (an `NSTextField` label draws its text
/// this far in from its aligned edge).
const CELL_INSET: CGFloat = 2.0;

/// A label whose value rolls digit by digit.
pub struct DigitRoll {
    label: Retained<NSTextField>,
    /// Holds the glyph layers, over the label's (transparent) text.
    host: Retained<CALayer>,
    /// Resting glyphs, left to right, and the characters they show.
    glyphs: RefCell<Vec<(char, Retained<CATextLayer>)>>,
    text: RefCell<String>,
    align: Align,
    /// When the value last rolled (`CACurrentMediaTime`), for the coalesce.
    rolled_at: Cell<f64>,
    /// Colour and label size of the last render (`set` skips a repeat).
    shown: RefCell<Option<(Retained<NSColor>, NSSize)>>,
}

impl DigitRoll {
    /// Take over drawing `label`'s text, in the label's alignment (set it first).
    pub fn attach(label: &NSTextField) -> DigitRoll {
        let align = match label.alignment() {
            NSTextAlignment::Right => Align::Right,
            NSTextAlignment::Center => Align::Center,
            _ => Align::Left,
        };
        label.setWantsLayer(true);
        label.setTextColor(Some(&NSColor::clearColor()));
        let host = CALayer::new();
        host.setAnchorPoint(CGPoint::ZERO);
        // Above the label's own contents, holding the rolling glyphs in.
        host.setMasksToBounds(false);
        if let Some(l) = label.layer() {
            l.addSublayer(&host);
        }
        let text = label.stringValue().to_string();
        DigitRoll {
            label: label.retain(),
            host,
            glyphs: RefCell::new(Vec::new()),
            text: RefCell::new(text),
            align,
            rolled_at: Cell::new(0.0),
            shown: RefCell::new(None),
        }
    }

    /// Show `text` in `color`. `roll`: the direction to roll in (the value is
    /// on screen and of the same kind), else the new text simply replaces
    /// the old. At most one roll per `DIGIT_ROLL.coalesce`; changes in
    /// between land without one.
    pub fn set(&self, text: &str, color: &NSColor, roll: Option<RollDir>) {
        // The same text in the same colour at the same size: nothing to
        // draw (refreshes call this every tick).
        let size = self.label.bounds().size;
        if *self.text.borrow() == text
            && self.shown.borrow().as_ref().is_some_and(|(c, s)| *s == size && c.isEqual(Some(color)))
        {
            return;
        }
        *self.shown.borrow_mut() = Some((color.retain(), size));
        let old = self.text.replace(text.to_owned());
        if self.label.stringValue().to_string() != text {
            self.label.setStringValue(&NSString::from_str(text));
        }
        let now = CACurrentMediaTime();
        let roll = roll.filter(|_| old != text && now - self.rolled_at.get() >= secs(DIGIT_ROLL.coalesce));
        if roll.is_some() {
            self.rolled_at.set(now);
        }
        self.render(&old, text, color, roll);
    }

    /// Re-place the glyphs after the label moved or resized.
    pub fn relayout(&self, color: &NSColor) {
        *self.shown.borrow_mut() = Some((color.retain(), self.label.bounds().size));
        let text = self.text.borrow().clone();
        self.render(&text, &text, color, None);
    }

    /// The backing scale or the island's size setting changed: the glyphs
    /// redraw at the label's new pixel density.
    pub fn rescale(&self) {
        let scale = self.scale();
        no_actions(|| {
            for (_, l) in self.glyphs.borrow().iter() {
                l.setContentsScale(scale);
            }
        });
    }

    /// Device pixels per point of the label: the backing scale times the
    /// island's magnification (`Island::apply_scale` shrinks the host's
    /// bounds), else what the label's own layer draws at.
    fn scale(&self) -> CGFloat {
        let s = self.label.window().map(|_| self.label.convertSizeToBacking(NSSize::new(1.0, 1.0)).width);
        s.filter(|s| *s > 0.0).or_else(|| self.label.layer().map(|l| l.contentsScale())).unwrap_or(2.0)
    }

    fn render(&self, old: &str, new: &str, color: &NSColor, roll: Option<RollDir>) {
        let Some(font) = self.label.font() else { return };
        let Some(label_layer) = self.label.layer() else { return };
        let bounds = self.label.bounds();
        let flipped = label_layer.isGeometryFlipped();
        let scale = self.scale();
        let cg = color.CGColor();
        let line_h = (font.ascender() - font.descender()).ceil();
        let widths = |s: &str| s.chars().map(|c| char_width(c, &font)).collect::<Vec<_>>();
        let new_xs = slot_xs(&widths(new), bounds.size.width, self.align, CELL_INSET);
        let old_xs = slot_xs(&widths(old), bounds.size.width, self.align, CELL_INSET);
        let new_chars: Vec<char> = new.chars().collect();
        let fades = motion::fades();
        let springs = motion::springs();
        let spring = motion::real(roll::roll_spring(&springs));

        no_actions(|| {
            self.host.setFrame(CGRect::new(CGPoint::ZERO, bounds.size));
        });
        let mut glyphs = self.glyphs.borrow_mut();
        let previous: Vec<(char, Retained<CATextLayer>)> = std::mem::take(&mut *glyphs);
        let slots = roll::slots(old, new);
        let n = slots.len();
        let (old_n, new_n) = (old.chars().count(), new_chars.len());
        // Resting glyph per new character, reusing an unchanged slot's layer.
        for (i, s) in slots.iter().enumerate() {
            let old_i = (i + old_n).checked_sub(n);
            let new_i = (i + new_n).checked_sub(n);
            let kept = old_i.filter(|_| !s.changed).and_then(|k| previous.get(k)).cloned();
            if let (Some(c), Some(j)) = (s.new, new_i) {
                let frame = CGRect::new(CGPoint::new(new_xs[j], 0.0), CGSize::new(char_width(c, &font), bounds.size.height));
                let layer = match &kept {
                    Some((_, l)) => l.clone(),
                    None => glyph_layer(c, &font, scale),
                };
                let from_x = old_i.and_then(|k| old_xs.get(k)).copied();
                no_actions(|| {
                    layer.setFrame(frame);
                    layer.setForegroundColor(Some(&cg));
                    layer.setContentsScale(scale);
                    if layer.superlayer().is_none() {
                        self.host.addSublayer(&layer);
                    }
                });
                if roll.is_some() && !s.changed {
                    // An unchanged digit the new length shifted (centred
                    // text): it slides over rather than jumping.
                    if let Some(fx) = from_x.filter(|fx| (fx - new_xs[j]).abs() > 0.25 && !fades) {
                        add_spring(&layer, spring, "position.x", fx + frame.size.width / 2.0, frame.origin.x + frame.size.width / 2.0, 0.0);
                    }
                }
                if let (Some(dir), true) = (roll, s.changed) {
                    enter(&layer, dir, line_h, flipped, spring, secs(s.delay), fades);
                }
                glyphs.push((c, layer));
            }
            // The old glyph of a changed slot leaves (or, unrolled, goes).
            if let Some((_, gone)) = old_i.filter(|_| s.changed).and_then(|k| previous.get(k)) {
                match roll {
                    Some(dir) => leave(gone, dir, line_h, flipped, spring, secs(s.delay), fades),
                    None => no_actions(|| gone.removeFromSuperlayer()),
                }
            }
        }
        // Glyphs of the old text that no slot kept (an unrolled change).
        for (_, l) in previous {
            if !glyphs.iter().any(|(_, g)| std::ptr::eq(&**g, &*l)) && roll.is_none() {
                no_actions(|| l.removeFromSuperlayer());
            }
        }
    }
}

/// A one-character text layer in `font`.
fn glyph_layer(c: char, font: &NSFont, scale: CGFloat) -> Retained<CATextLayer> {
    let l = CATextLayer::new();
    // SAFETY: NSFont is toll-free bridged to CTFont (a CFType).
    unsafe {
        l.setFont(Some(&*(font as *const NSFont as *const CFType)));
        l.setString(Some(&NSString::from_str(&c.to_string())));
    }
    l.setFontSize(font.pointSize());
    l.setAlignmentMode(unsafe { kCAAlignmentCenter });
    l.setContentsScale(scale);
    l
}

/// Advance width of `c` in `font`, measured once per (character, font).
fn char_width(c: char, font: &NSFont) -> CGFloat {
    thread_local! {
        /// Keyed by the font's name and size (a few fonts, digits and ':').
        static WIDTHS: RefCell<std::collections::HashMap<(char, String, u64), CGFloat>> = RefCell::new(std::collections::HashMap::new());
    }
    let key = (c, font.fontName().to_string(), font.pointSize().to_bits());
    if let Some(w) = WIDTHS.with(|m| m.borrow().get(&key).copied()) {
        return w;
    }
    let s = NSString::from_str(&c.to_string());
    let keys = [unsafe { NSFontAttributeName }];
    let values: [&AnyObject; 1] = [font];
    let attrs = NSDictionary::from_slices(&keys, &values);
    let size: NSSize = unsafe { msg_send![&*s, sizeWithAttributes: &*attrs] };
    WIDTHS.with(|m| m.borrow_mut().insert(key, size.width));
    size.width
}

/// The new glyph comes in: from `incoming_from` (travel, scale, opacity 0)
/// to rest, on the roll spring, after `delay`. Fade path: opacity only.
fn enter(l: &CALayer, dir: RollDir, line_h: CGFloat, flipped: bool, spring: dyn_style::Spring, delay: f64, fades: bool) {
    let y = l.position().y;
    let dy = layer_dy(dir.incoming_from(line_h as f32), flipped);
    ease_opacity(l, 0.0, 1.0, spring.duration * 0.6, delay, false);
    if fades {
        return;
    }
    add_spring(l, spring, "position.y", y + dy, y, delay);
    add_spring(l, spring, "transform.scale", DIGIT_ROLL.scale, 1.0, delay);
}

/// The old glyph goes: to `outgoing_to`, shrinking and fading, then it is
/// removed. Fade path: it fades out in place.
fn leave(l: &CALayer, dir: RollDir, line_h: CGFloat, flipped: bool, spring: dyn_style::Spring, delay: f64, fades: bool) {
    let p = l.position();
    let dy = layer_dy(dir.outgoing_to(line_h as f32), flipped);
    let duration = spring.duration * 0.6;
    ease_opacity(l, 1.0, 0.0, duration, delay, true);
    if !fades {
        no_actions(|| {
            l.setPosition(CGPoint::new(p.x, p.y + dy));
            l.setTransform(CATransform3D::new_scale(DIGIT_ROLL.scale, DIGIT_ROLL.scale, 1.0));
        });
        add_spring(l, spring, "position.y", p.y, p.y + dy, delay);
        add_spring(l, spring, "transform.scale", 1.0, DIGIT_ROLL.scale, delay);
    }
    let gone = l.retain();
    crate::island::dispatch_after(delay + spring.duration.max(duration) + secs(1.0 / 30.0), move || {
        no_actions(|| gone.removeFromSuperlayer());
    });
}

/// Spring `key` (a scalar) from `from` to `to` (the model already holds
/// `to`), `delay` real seconds from now, holding `from` until then.
fn add_spring(l: &CALayer, spring: dyn_style::Spring, key: &str, from: f64, to: f64, delay: f64) {
    let a = CASpringAnimation::initWithPerceptualDuration_bounce(CASpringAnimation::alloc(), spring.duration, spring.bounce);
    a.setKeyPath(Some(&NSString::from_str(key)));
    a.setDuration(a.settlingDuration());
    unsafe {
        a.setFromValue(Some(&NSNumber::new_f64(from)));
        a.setToValue(Some(&NSNumber::new_f64(to)));
        a.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
    }
    if delay > 0.0 {
        a.setBeginTime(CACurrentMediaTime() + delay);
    }
    l.addAnimation_forKey(&a, Some(&NSString::from_str(key)));
}

/// Opacity `from` → `to` over `duration` after `delay` (model set to `to`).
fn ease_opacity(l: &CALayer, from: f32, to: f32, duration: f64, delay: f64, ease_in: bool) {
    no_actions(|| l.setOpacity(to));
    let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    unsafe {
        a.setFromValue(Some(&NSNumber::new_f32(from)));
        a.setToValue(Some(&NSNumber::new_f32(to)));
        a.setFillMode(objc2_quartz_core::kCAFillModeBackwards);
        if ease_in {
            a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseIn)));
        }
    }
    a.setDuration(duration);
    if delay > 0.0 {
        a.setBeginTime(CACurrentMediaTime() + delay);
    }
    l.addAnimation_forKey(&a, Some(&NSString::from_str("rollFade")));
}
