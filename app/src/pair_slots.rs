//! Side by side (`dyn_core::pair`, `crate::pair_view`): the two sides'
//! views inside the compact root. The trailing side is always drawn here; the
//! leading side too unless it is media, which keeps the compact artwork,
//! title / lyric and equalizer (`Island::layout_pair`).
//!
//! Geometry is `dyn_style::pair`'s: on the floating pill the trailing segment
//! (34 / 72 pt) right-aligned behind a hairline, at constant width; under a
//! notch the mirrored wings `[glyph value] notch [value glyph]`.
//! Everything that moves runs on Core Animation: the ring's arc and spin,
//! the equalizer loop, content transitions; the value text is set at most
//! once a second (a running timer) and only rolls the digits that change.

use std::cell::{Cell, RefCell};

use dyn_core::pair::Side;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSColor, NSFont, NSFontWeightSemibold, NSImageScaling, NSImageView, NSTextAlignment, NSTextField, NSView};
use objc2_core_foundation::CGFloat;
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::kCACornerCurveContinuous;

use dyn_style::look::Label;
use dyn_style::pair as tok;
use dyn_style::text::TextRole;
use dyn_style::{layout as tok_layout, timing};

use crate::motion::{self, ContentTransition};
use crate::pair_view::{PairGlyph, PairSide};

use super::{build_eq, color, flip, label, layer, layer_view, placeholder, ramp, role_label, set_art, set_eq_look, set_eq_running, symbol, RING_GLYPH_PT};

/// The slot glyph's symbol size (the bubble's).
const GLYPH_PT: CGFloat = dyn_style::layout::BUBBLE_GLYPH_PT as CGFloat;
/// The equalizer box (`build_eq`).
const EQ: (f32, f32) = (20.0, 14.0);
/// The value text: 12 pt semibold, monospaced digits.
const VALUE_PT: CGFloat = 12.0;
/// The ×n badge.
const BADGE_PT: CGFloat = 9.0;

/// One side of the pair.
pub(super) struct SlotView {
    /// The side's region (transitions, press feedback, VoiceOver).
    pub root: Retained<NSView>,
    art: Retained<NSImageView>,
    icon: Retained<NSImageView>,
    ring: crate::ring::ProgressRing,
    value: Retained<NSTextField>,
    roll: crate::digits::DigitRoll,
    pub eq: Retained<NSView>,
    badge: Retained<NSTextField>,
    /// The floating pill's leading line (a leading side that is not media).
    text: Retained<NSTextField>,
    /// What it shows (re-set only on change).
    shown: RefCell<Option<PairSide>>,
}

/// Both sides and the floating pill's hairline.
pub(super) struct PairViews {
    pub lead: SlotView,
    pub trail: SlotView,
    pub divider: Retained<NSView>,
    /// VoiceOver's two buttons, one over each side (`PairAxView`).
    ax: [Retained<PairAxView>; 2],
}

pub struct PairAxIvars {
    side: Cell<Side>,
}

define_class!(
    /// One side of the pair for VoiceOver: a button over the side's region
    /// whose press does what a click on that side does (its own action, else
    /// its page). Draws nothing and never takes the pointer.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = PairAxIvars]
    pub struct PairAxView;

    unsafe impl NSObjectProtocol for PairAxView {}

    impl PairAxView {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn ax_press(&self) -> bool {
            let side = self.ivars().side.get();
            super::with(|i| i.press_pair_side(side)).unwrap_or(false)
        }
    }
);

impl PairAxView {
    fn new(mtm: MainThreadMarker, side: Side) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PairAxIvars { side: Cell::new(side) });
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        v.setAccessibilityElement(false);
        v.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityButtonRole }));
        v
    }
}

impl SlotView {
    fn build(mtm: MainThreadMarker, parent: &NSView, align: NSTextAlignment) -> SlotView {
        let root = layer_view(mtm, NSRect::ZERO);
        motion::no_actions(|| layer(&root).setOpacity(0.0));
        let art = NSImageView::imageViewWithImage(&placeholder(tok::GLYPH).expect("placeholder"), mtm);
        art.setWantsLayer(true);
        art.setImageScaling(NSImageScaling::ScaleNone);
        art.setContentTintColor(Some(&ramp(Label::Tertiary)));
        let al = layer(&art);
        al.setCornerRadius(CGFloat::from(tok::ART_RADIUS));
        al.setCornerCurve(unsafe { kCACornerCurveContinuous });
        al.setMasksToBounds(true);
        al.setBackgroundColor(Some(&ramp(Label::Quaternary).CGColor()));
        root.addSubview(&art);
        let icon = NSImageView::new(mtm);
        icon.setImageScaling(NSImageScaling::ScaleNone);
        root.addSubview(&icon);
        let ring = crate::ring::ProgressRing::new(&layer(&root));
        let value = label(mtm, VALUE_PT, unsafe { NSFontWeightSemibold }, Label::Primary.alpha());
        value.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(VALUE_PT, unsafe { NSFontWeightSemibold })));
        value.setAlignment(align);
        root.addSubview(&value);
        let roll = crate::digits::DigitRoll::attach(&value);
        let eq = build_eq(mtm);
        root.addSubview(&eq);
        let badge = label(mtm, BADGE_PT, unsafe { NSFontWeightSemibold }, Label::Secondary.alpha());
        badge.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(BADGE_PT, unsafe { NSFontWeightSemibold })));
        root.addSubview(&badge);
        let text = role_label(mtm, TextRole::Compact);
        // A countdown in the line holds still: tabular digits.
        if let Some(f) = text.font() {
            text.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(f.pointSize(), unsafe { objc2_app_kit::NSFontWeightMedium })));
        }
        root.addSubview(&text);
        for v in [&*art, &*icon, &*eq] {
            crate::accessibility::set_decorative(v);
        }
        crate::accessibility::set_decorative(&value);
        crate::accessibility::set_decorative(&badge);
        crate::accessibility::set_decorative(&text);
        root.setAccessibilityElement(false);
        parent.addSubview(&root);
        SlotView { root, art, icon, ring, value, roll, eq, badge, text, shown: RefCell::new(None) }
    }

    /// Show `side` (`lead_line`: the floating pill's leading line instead
    /// of the value). `roll`: the side was on screen with the same member,
    /// so a changed value rolls its digits.
    pub fn render(&self, side: &PairSide, lead_line: bool, roll: bool, eq_on: bool, eq_look: &NSColor) {
        let old = self.shown.replace(Some(side.clone()));
        let same = old.as_ref().is_some_and(|o| o.member == side.member);
        let (r, g, b) = side.tint;
        let tint = color(r, g, b, 1.0);
        match &side.glyph {
            PairGlyph::Art { dim } => {
                self.art.setHidden(false);
                self.icon.setHidden(true);
                self.ring.hide();
                let a = if *dim { tok::PAUSED_ART_ALPHA } else { 1.0 };
                motion::fade(&layer(&self.art), a, timing::RIM_FADE, 0.0);
            }
            PairGlyph::Symbol(name) => {
                self.art.setHidden(true);
                self.ring.hide();
                self.set_icon(name, GLYPH_PT, &tint);
            }
            PairGlyph::Ring { fraction, symbol } => {
                self.art.setHidden(true);
                // The arc springs to a new fraction only on screen, same member.
                self.ring.set(*fraction, side.tint, roll && same);
                match symbol {
                    Some(name) => self.set_icon(name, RING_GLYPH_PT, &tint),
                    None => self.icon.setHidden(true),
                }
            }
        }
        let value = if lead_line { None } else { side.value.as_deref().filter(|_| !side.eq) };
        self.value.setHidden(value.is_none());
        if let Some(v) = value {
            let c = if side.member == dyn_core::pair::Member::Timer { tint.clone() } else { ramp(Label::Primary) };
            let prev = old.as_ref().and_then(|o| o.value.clone()).unwrap_or_default();
            let dir = (roll && same && !prev.is_empty() && prev != v).then(|| dyn_style::roll::direction(&prev, v));
            self.roll.set(v, &c, dir);
        }
        let eq = side.eq && !lead_line;
        self.eq.setHidden(!eq);
        set_eq_running(&self.eq, eq && eq_on);
        set_eq_look(&self.eq, eq_look);
        match side.badge {
            Some(n) => {
                super::set_text_if_changed(&self.badge, &format!("×{n}"));
                self.badge.setHidden(false);
            }
            None => self.badge.setHidden(true),
        }
        self.text.setHidden(!lead_line);
        if lead_line {
            super::set_text_if_changed(&self.text, &side.lead);
        }
    }

    fn set_icon(&self, name: &str, points: CGFloat, tint: &NSColor) {
        self.icon.setHidden(false);
        if let Some(img) = symbol(name, points).filter(|i| self.icon.image().is_none_or(|on| !std::ptr::eq(&*on, &**i))) {
            self.icon.setImage(Some(&img));
        }
        if self.icon.contentTintColor().is_none_or(|c| !c.isEqual(Some(tint))) {
            self.icon.setContentTintColor(Some(tint));
        }
    }

    /// The artwork changed (or went).
    pub fn set_artwork(&self, image: Option<&objc2_app_kit::NSImage>) {
        set_art(&self.art, image, tok::GLYPH);
    }

    /// Lay the side out: its `region` in the island and the parts in
    /// island coordinates (top-left, `dyn_style`), the island `h` high.
    pub fn layout(&self, region: tok_layout::Rect, h: CGFloat, parts: Parts, scale: CGFloat) {
        let local = |r: tok_layout::Rect| flip(tok_layout::Rect::new(r.x - region.x, r.y - region.y, r.w, r.h), CGFloat::from(region.h));
        self.root.setFrame(flip(region, h));
        let g = local(parts.glyph);
        self.art.setFrame(g);
        self.icon.setFrame(g);
        self.ring.layout(g, CGFloat::from(tok::GLYPH), scale);
        if let Some(v) = parts.value {
            self.value.setFrame(local(v));
            // The equalizer hugs the value box's inner edge.
            let x = if parts.eq_right { v.right() - EQ.0 } else { v.x };
            self.eq.setFrame(local(tok_layout::Rect::new(x, v.y + (v.h - EQ.1) / 2.0, EQ.0, EQ.1)));
        }
        let b = parts.glyph;
        self.badge.setFrame(local(tok_layout::Rect::new(b.right() - 6.0, b.y + b.h - 9.0, 18.0, 11.0)));
        if let Some(t) = parts.text {
            self.text.setFrame(local(t));
        }
        let c = self.shown.borrow().as_ref().map_or_else(|| ramp(Label::Primary), |s| {
            let (r, g, b) = s.tint;
            if s.member == dyn_core::pair::Member::Timer { color(r, g, b, 1.0) } else { ramp(Label::Primary) }
        });
        self.roll.relayout(&c);
    }

    /// Off screen: an unknown-size ring stops spinning (a render-server loop).
    pub fn stop_ring(&self) {
        self.ring.stop();
    }

    /// Back on screen: the ring shows what the side holds again (its spin).
    pub fn resume_ring(&self) {
        if let Some(PairSide { glyph: PairGlyph::Ring { fraction, .. }, tint, .. }) = self.shown.borrow().as_ref() {
            self.ring.set(*fraction, *tint, false);
        }
    }

    /// The backing scale changed: the rolled digits redraw.
    pub fn rescale(&self) {
        self.roll.rescale();
    }

    /// Bring the side in or out: about its outer (trailing) edge with
    /// `animate`, else at once.
    pub fn present(&self, on: bool, animate: bool) {
        let l = layer(&self.root);
        if !on {
            // Nothing loops on the render server for a side that is gone.
            self.ring.stop();
            set_eq_running(&self.eq, false);
        }
        if animate {
            motion::content_about(&l, &timing::CONTENT, on, (1.0, 0.5));
        } else {
            motion::no_actions(|| {
                l.removeAllAnimations();
                l.setOpacity(if on { 1.0 } else { 0.0 });
            });
        }
    }

    /// Another member in place: the slot cross-fades (call before the new
    /// content is set).
    pub fn replace(&self) {
        super::cross_fade(&self.root, timing::CONTENT.in_duration);
    }

    /// Arrival bounce (`timing::ATTENTION`), as the content lands.
    pub fn attention(&self) {
        let c: ContentTransition = timing::CONTENT;
        motion::attention(&layer(&self.root), timing::ATTENTION, c.in_delay + c.in_duration / 2.0);
    }

    /// Is the side shown?
    pub fn is_on(&self) -> bool {
        layer(&self.root).opacity() > 0.5
    }
}

fn side_index(side: Side) -> usize {
    match side {
        Side::Leading => 0,
        Side::Trailing => 1,
    }
}

/// Where a side's parts go, in island coordinates.
#[derive(Clone, Copy, Debug)]
pub(super) struct Parts {
    pub glyph: tok_layout::Rect,
    pub value: Option<tok_layout::Rect>,
    /// The equalizer sits at the value box's right end (the leading notch
    /// wing: it hugs the notch).
    pub eq_right: bool,
    /// The floating pill's leading line.
    pub text: Option<tok_layout::Rect>,
}

impl PairViews {
    pub fn build(mtm: MainThreadMarker, parent: &NSView) -> PairViews {
        let divider = layer_view(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(1.0, CGFloat::from(tok::DIVIDER.height))));
        motion::no_actions(|| layer(&divider).setOpacity(0.0));
        parent.addSubview(&divider);
        let lead = SlotView::build(mtm, parent, NSTextAlignment::Right);
        let trail = SlotView::build(mtm, parent, NSTextAlignment::Left);
        // Over everything else in the compact root (VoiceOver's order: leading first).
        let ax = [PairAxView::new(mtm, Side::Leading), PairAxView::new(mtm, Side::Trailing)];
        for a in &ax {
            parent.addSubview(a);
        }
        let v = PairViews { lead, trail, divider, ax };
        v.restyle(false);
        v
    }

    /// VoiceOver's button for `side`: over `region` (island coordinates, the
    /// island `h` high).
    pub fn set_ax_frame(&self, side: Side, region: tok_layout::Rect, h: CGFloat) {
        self.ax[side_index(side)].setFrame(flip(region, h));
    }

    /// VoiceOver's buttons: each side's words while paired (`labels`), else none.
    pub fn set_ax(&self, labels: Option<(&str, &str)>) {
        for (n, a) in self.ax.iter().enumerate() {
            let label = labels.map(|(l, t)| if n == 0 { l } else { t });
            a.setAccessibilityElement(label.is_some());
            if let Some(l) = label {
                if a.accessibilityLabel().is_none_or(|on| on.to_string() != l) {
                    a.setAccessibilityLabel(Some(&NSString::from_str(l)));
                }
            }
        }
    }

    /// The hairline's colour: white 15 % on glass, grey 25 % on the solid
    /// fill (Reduce Transparency).
    pub fn restyle(&self, solid: bool) {
        let d = tok::DIVIDER;
        let c = if solid { color(0.5, 0.5, 0.5, f64::from(d.alpha_solid)) } else { color(1.0, 1.0, 1.0, f64::from(d.alpha)) };
        motion::no_actions(|| layer(&self.divider).setBackgroundColor(Some(&c.CGColor())));
    }

    /// The hairline in or out with the trailing side (floating only).
    pub fn divider_on(&self, on: bool, animate: bool) {
        let l = layer(&self.divider);
        let c = timing::CONTENT;
        if animate {
            let (d, delay) = if on { (c.in_duration, c.in_delay) } else { (c.out_duration, 0.0) };
            motion::fade(&l, if on { 1.0 } else { 0.0 }, d, delay);
        } else {
            motion::no_actions(|| {
                l.removeAllAnimations();
                l.setOpacity(if on { 1.0 } else { 0.0 });
            });
        }
    }

    pub fn set_divider(&self, r: tok_layout::Rect, h: CGFloat) {
        self.divider.setFrame(flip(r, h));
    }

    pub fn set_artwork(&self, image: Option<&objc2_app_kit::NSImage>) {
        self.lead.set_artwork(image);
        self.trail.set_artwork(image);
    }
}
