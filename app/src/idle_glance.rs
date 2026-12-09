//! The floating idle pill's glyphs around its clock / status line
//! (`glance::IdleGlance`): a small cup while Keep Awake is on, and the
//! weather glyph + temperature at the end. Laid out by `glance::idle_xs`;
//! nothing here runs unless the glance changes or the pill is laid out.

use super::*;
use crate::glance::{self, IdleGlance, IDLE_GLYPH};

/// Point size of the idle glyphs (they sit in `IDLE_GLYPH` boxes).
const GLYPH_PT: CGFloat = 11.0;
const CUP: &str = "cup.and.saucer.fill";

pub struct IdleGlanceView {
    cup: Retained<NSImageView>,
    sky: Retained<NSImageView>,
    temp: Retained<NSTextField>,
    /// What is shown (empty on a notch display, where no idle pill shows).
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
        IdleGlanceView { cup, sky, temp, shown: RefCell::new(IdleGlance::default()) }
    }

    /// Show `g` (`visible`: a floating pill, not the notch). Whether anything changed.
    pub fn set(&self, g: &IdleGlance, visible: bool) -> bool {
        let g = if visible { g.clone() } else { IdleGlance::default() };
        if *self.shown.borrow() == g {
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
        *self.shown.borrow_mut() = g;
        true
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
        glance::idle_line_w(&self.shown.borrow(), text_w, self.temp_w())
    }

    /// Place the glyphs and `text` (the clock label) in a pill `size` big.
    /// Without glyphs the label keeps the full-width frame it was given.
    pub fn layout(&self, size: NSSize, text: &NSView, text_w: f32, align: impl Fn(NSRect) -> NSRect) {
        let g = self.shown.borrow();
        if !g.awake && g.weather.is_none() {
            return;
        }
        let temp_w = self.temp_w();
        let xs = glance::idle_xs(size.width as f32, &g, text_w, temp_w);
        let h = size.height;
        let glyph_y = (h - CGFloat::from(IDLE_GLYPH)) / 2.0;
        let side = CGFloat::from(IDLE_GLYPH);
        self.cup.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.cup), glyph_y), NSSize::new(side, side))));
        self.sky.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.sky), glyph_y), NSSize::new(side, side))));
        let line_y = (h - 16.0) / 2.0;
        // A little slack on the text frames: a fitting width cut to whole
        // points must not clip the last glyph.
        self.temp.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.temp), line_y), NSSize::new(CGFloat::from(temp_w) + 2.0, 16.0))));
        if text_w > 0.0 {
            text.setFrame(align(NSRect::new(NSPoint::new(CGFloat::from(xs.text) - 1.0, line_y), NSSize::new(CGFloat::from(text_w) + 2.0, 16.0))));
        }
    }
}
