//! The idle island's glyphs (`glance::IdleGlance`): a small cup while Keep
//! Awake is on, the weather glyph + temperature, and the AI quota ring (an
//! activity ring whose arc springs on the render server, with its percent
//! from the warning threshold). On the floating pill
//! they sit around its clock / status line (`glance::idle_xs`); on a notch
//! display they sit in two wings beside the notch (`glance::notch_xs`).
//! Nothing here runs unless the glance changes or the island is laid out.

use super::*;
use crate::glance::{self, IdleGlance, IDLE_GLYPH};

/// Point size of the idle glyphs (they sit in `IDLE_GLYPH` boxes).
const GLYPH_PT: CGFloat = 11.0;
const CUP: &str = "cup.and.saucer.fill";

pub struct IdleGlanceView {
    cup: Retained<NSImageView>,
    sky: Retained<NSImageView>,
    temp: Retained<NSTextField>,
    /// The quota ring's layer host (an `IDLE_GLYPH` box) and the ring in it.
    ring_host: Retained<NSView>,
    ring: crate::ring::ProgressRing,
    /// The quota percent beside the ring.
    ring_label: Retained<NSTextField>,
    /// What is shown.
    shown: RefCell<IdleGlance>,
}

impl IdleGlanceView {
    pub fn build(mtm: MainThreadMarker, parent: &NSView) -> IdleGlanceView {
        let glyph = |name: &str| {
            let v = NSImageView::new(mtm);
            if let Some(img) = symbol(name, GLYPH_PT) {
                v.setImage(Some(&img));
            }
            v.setImageScaling(NSImageScaling::ScaleNone);
            v.setContentTintColor(Some(&ramp(Label::Secondary)));
            v.setHidden(true);
            crate::accessibility::set_decorative(&v);
            parent.addSubview(&v);
            v
        };
        let cup = glyph(CUP);
        let sky = glyph("cloud.fill");
        let temp = role_label(mtm, TextRole::Clock);
        temp.setAlignment(objc2_app_kit::NSTextAlignment::Left);
        temp.setHidden(true);
        crate::accessibility::set_decorative(&temp);
        parent.addSubview(&temp);
        let side = CGFloat::from(IDLE_GLYPH);
        let ring_host = layer_view(mtm, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side)));
        ring_host.setHidden(true);
        crate::accessibility::set_decorative(&ring_host);
        parent.addSubview(&ring_host);
        let ring = crate::ring::ProgressRing::new(&layer(&ring_host));
        let ring_label = role_label(mtm, TextRole::Clock);
        ring_label.setAlignment(objc2_app_kit::NSTextAlignment::Left);
        ring_label.setHidden(true);
        crate::accessibility::set_decorative(&ring_label);
        parent.addSubview(&ring_label);
        IdleGlanceView { cup, sky, temp, ring_host, ring, ring_label, shown: RefCell::new(IdleGlance::default()) }
    }

    /// Show `g`. Whether anything changed.
    pub fn set(&self, g: &IdleGlance) -> bool {
        if *self.shown.borrow() == *g {
            return false;
        }
        self.cup.setHidden(!g.awake);
        match &g.weather {
            Some((name, temp)) => {
                let old = self.shown.borrow().weather.as_ref().map(|w| w.0.clone());
                if old.as_deref() != Some(name.as_str()) {
                    if let Some(img) = symbol(name, GLYPH_PT) {
                        self.sky.setImage(Some(&img));
                    }
                }
                self.temp.setStringValue(&NSString::from_str(temp));
                self.sky.setHidden(false);
                self.temp.setHidden(false);
            }
            None => {
                self.sky.setHidden(true);
                self.temp.setHidden(true);
            }
        }
        match &g.quota {
            Some(q) => {
                let was_shown = !self.ring_host.isHidden();
                self.ring_host.setHidden(false);
                // The arc springs to each new fraction on the render server.
                self.ring.set(Some(q.fraction), q.rgb, was_shown);
                match &q.label {
                    Some(text) => {
                        let (r, gr, b) = q.rgb;
                        self.ring_label.setTextColor(Some(&color(r, gr, b, 1.0)));
                        self.ring_label.setStringValue(&NSString::from_str(text));
                        self.ring_label.setHidden(false);
                    }
                    None => self.ring_label.setHidden(true),
                }
            }
            None => {
                self.ring.hide();
                self.ring_host.setHidden(true);
                self.ring_label.setHidden(true);
            }
        }
        *self.shown.borrow_mut() = g.clone();
        true
    }

    fn ring_w(&self) -> f32 {
        let g = self.shown.borrow();
        let label_w = if g.quota.as_ref().is_some_and(|q| q.label.is_some()) { self.ring_label.fittingSize().width as f32 } else { 0.0 };
        glance::ring_part_w(&g, label_w)
    }

    fn temp_w(&self) -> f32 {
        if self.shown.borrow().weather.is_some() {
            self.temp.fittingSize().width as f32
        } else {
            0.0
        }
    }

    /// The idle line's width with the glyphs, for a clock / status text `text_w` wide.
    pub fn line_w(&self, text_w: f32) -> f32 {
        glance::idle_line_w(&self.shown.borrow(), text_w, self.temp_w(), self.ring_w())
    }

    /// Each wing beside the notch (0: the bare notch).
    pub fn notch_wing(&self) -> f32 {
        glance::notch_wing(&self.shown.borrow(), self.temp_w(), self.ring_w())
    }

    /// Place the glyphs and `text` (the clock label) in an island `size`
    /// big: around the text on a floating pill, or in the wings beside a
    /// notch `notch_w` wide (the label stays where it was, under the notch).
    /// Without glyphs the label keeps the full-width frame it was given.
    pub fn layout(&self, size: NSSize, notch_w: Option<CGFloat>, text: &NSView, text_w: f32, align: impl Fn(NSRect) -> NSRect) {
        let ring_w = self.ring_w();
        let g = self.shown.borrow();
        if !g.awake && g.weather.is_none() && g.quota.is_none() {
            return;
        }
        let temp_w = self.temp_w();
        let xs = match notch_w {
            Some(n) => glance::notch_xs(size.width as f32, n as f32, &g, temp_w, ring_w),
            None => glance::idle_xs(size.width as f32, &g, text_w, temp_w, ring_w),
        };
        let h = size.height;
        let glyph_y = (h - CGFloat::from(IDLE_GLYPH)) / 2.0;
        let side = CGFloat::from(IDLE_GLYPH);
        self.cup.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.cup), glyph_y), NSSize::new(side, side))));
        self.sky.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.sky), glyph_y), NSSize::new(side, side))));
        let line_y = (h - 16.0) / 2.0;
        // A little slack on the text frames: a fitting width cut to whole
        // points must not clip the last glyph.
        self.temp.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.temp), line_y), NSSize::new(CGFloat::from(temp_w) + 2.0, 16.0))));
        if g.quota.is_some() {
            let host = align(NSRect::new(NSPoint::new(CGFloat::from(xs.ring), glyph_y), NSSize::new(side, side)));
            self.ring_host.setFrame(host);
            let scale = self.ring_host.window().map_or(2.0, |w| w.backingScaleFactor());
            self.ring.layout(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side)), side - 1.0, scale);
            let label_x = CGFloat::from(xs.ring + IDLE_GLYPH + glance::TEMP_GAP);
            let label_w = self.ring_label.fittingSize().width;
            self.ring_label.setFrame(align(NSRect::new(NSPoint::new(label_x, line_y), NSSize::new(label_w + 2.0, 16.0))));
        }
        if text_w > 0.0 && notch_w.is_none() {
            text.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.text) - 1.0, line_y), NSSize::new(CGFloat::from(text_w) + 2.0, 16.0))));
        }
    }
}
