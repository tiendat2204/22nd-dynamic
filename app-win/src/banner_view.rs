//! The notification banner's visuals in the activity presentation: the app
//! icon (or the brand badge in its colour), the caps header "APP · now" in
//! the brand colour, the title, one or two body lines and the × button.
//! Layout and text come from [`crate::banner`].
//!
//! A child of [`crate::island`], so it builds from the island's own visual
//! helpers. The island hooks it in at its build, size, layout and activity
//! render points.

use super::*;
use crate::banner::{self, Layout};
use crate::render::Weight;
use dyn_core::Banner;
use dyn_settings::i18n::Language;

const HEADER: TextStyle = {
    let mut s = TextStyle::text(10.0, Weight::Semibold, 0.95);
    s.caps = true;
    s.tracking = 0.5;
    s
};
const TITLE_TEXT: TextStyle = TextStyle::text(13.0, Weight::Semibold, Label::Primary.alpha() as f32);
const BODY: TextStyle = {
    let mut s = TextStyle::text(11.5, Weight::Medium, Label::Secondary.alpha() as f32);
    s.lines = 2;
    s
};
const BADGE_ONE: f32 = 17.0;
const BADGE_MORE: f32 = 13.5;
const CLOSE_GLYPH: f32 = 9.0;
/// The × button's disc: white at this alpha over the glass.
const CLOSE_DISC: f32 = 0.14;
/// "Copy code": label and glyph sizes, and the padding around them.
const COPY_TEXT: TextStyle = TextStyle::text(11.5, Weight::Semibold, Label::Primary.alpha() as f32);
const COPY_GLYPH: f32 = 11.0;
const COPY_PAD: f32 = 10.0;
const COPY_GAP: f32 = 6.0;

pub(super) struct BannerView {
    root: ContainerVisual,
    badge: SpriteVisual,
    badge_brush: CompositionColorBrush,
    badge_clip: CompositionRoundedRectangleGeometry,
    badge_text: TextSurface,
    image: ImageSurface,
    header: TextSurface,
    title: TextSurface,
    body: TextSurface,
    close_disc: SpriteVisual,
    close_clip: CompositionRoundedRectangleGeometry,
    close: TextSurface,
    /// "Copy code" (a banner with a one-time code): pill, glyph, label.
    copy_pill: SpriteVisual,
    copy_brush: CompositionColorBrush,
    copy_clip: CompositionRoundedRectangleGeometry,
    copy_glyph: TextSurface,
    copy_label: TextSurface,
    /// The icon bytes last handed to the image (by pointer), so a re-render
    /// doesn't copy them again.
    icon_of: Cell<usize>,
    /// The pointer is over the island (the × shows).
    hover: Cell<bool>,
}

impl BannerView {
    /// Built hidden inside the activity root.
    pub(super) fn build(r: &Renderer, parent: &ContainerVisual) -> Result<BannerView> {
        let c = r.compositor();
        let root = container(c, parent)?;
        root.SetIsVisible(false)?;
        let (badge, badge_brush) = solid(c, &root, (1.0, 1.0, 1.0, 1.0))?;
        let badge_clip = round_clip(c, &badge, (banner::ICON_SIDE, banner::ICON_SIDE), banner::ICON_RADIUS)?;
        let text = |style: TextStyle| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(&root, t.visual())?;
            Ok(t)
        };
        let badge_text = text(TextStyle::text(BADGE_ONE, Weight::Semibold, 0.98).align(HAlign::Center))?;
        let image = ImageSurface::new(r)?;
        add(&root, image.visual())?;
        let header = text(HEADER)?;
        let title = text(TITLE_TEXT)?;
        let body = text(BODY)?;
        // The ×: a dark disc with a hairline (it may sit over the icon), shown on hover.
        let (close_disc, _) = solid(c, &root, (0.18, 0.18, 0.2, 0.96))?;
        let close_clip = round_clip(c, &close_disc, (banner::CLOSE_SIDE, banner::CLOSE_SIDE), banner::CLOSE_SIDE / 2.0)?;
        // No glyph until hovered ([`BannerView::set_hover`]).
        let close = text(TextStyle::icon(CLOSE_GLYPH, label(Label::Primary)))?;
        close_disc.SetIsVisible(false)?;
        let (copy_pill, copy_brush) = solid(c, &root, (1.0, 1.0, 1.0, CLOSE_DISC))?;
        let copy_clip = round_clip(c, &copy_pill, (80.0, banner::COPY_H), banner::COPY_H / 2.0)?;
        let copy_glyph = text(TextStyle::icon(COPY_GLYPH, label(Label::Primary)))?;
        let copy_label = text(COPY_TEXT)?;
        Ok(BannerView {
            root,
            badge,
            badge_brush,
            badge_clip,
            badge_text,
            image,
            header,
            title,
            body,
            close_disc,
            close_clip,
            close,
            copy_pill,
            copy_brush,
            copy_clip,
            copy_glyph,
            copy_label,
            icon_of: Cell::new(0),
            hover: Cell::new(false),
        })
    }

    pub(super) fn set_visible(&self, on: bool) -> Result<()> {
        self.root.SetIsVisible(on)
    }

    /// Body lines `b` needs (1–2) in a text column `w` wide.
    fn lines_in(r: &Renderer, b: &Banner, lang: Language, w: f32) -> Result<u8> {
        let l = banner::lines(b, lang);
        if l.body.is_empty() {
            return Ok(1);
        }
        let mut one = BODY;
        one.lines = 1;
        Ok(banner::body_lines(r.measure(&l.body, &one)?, w))
    }

    /// The banner's layout: a card with an action (Copy code, a meeting's
    /// Join, a port's Open, Update) gets its trailing capsule (the body
    /// measured beside it); a notification the plain layout.
    pub(super) fn layout_for(r: &Renderer, b: &Banner, lang: Language) -> Result<Layout> {
        let whats_new = crate::onboarding::is_card(b);
        if b.otp.is_none() && b.join.is_none() && !b.update && !whats_new {
            return Ok(Layout::new(Self::lines_in(r, b, lang, Layout::text_w())?));
        }
        let key = match (&b.otp, b.update) {
            (Some(_), _) => None,
            (None, true) => Some("update.update"),
            (None, false) if whats_new => Some("whatsnew.card.see"),
            (None, false) if crate::dev::is_port_banner(b) => Some("dev.ports.open"),
            (None, false) => Some("calendar.join"),
        };
        let w = Self::copy_width(r, lang, key)?;
        Ok(Layout::with_action(Self::lines_in(r, b, lang, Layout::action_text_w(w))?, w))
    }

    /// The pointer is over the island: the × shows (hover only, Apple / Rex).
    pub(super) fn set_hover(&self, on: bool) -> Result<()> {
        self.hover.set(on);
        self.close_disc.SetIsVisible(on)?;
        // A text surface shows whenever it has text: the glyph comes and goes.
        self.close.set_text(&if on { glyph_str("xmark") } else { String::new() })
    }

    /// The button's width for its label in `lang`: "Copy code" (and
    /// "Copied", `label` `None`), or a fixed label's key (a meeting's
    /// "Join", the update card's "Update").
    pub(super) fn copy_width(r: &Renderer, lang: Language, label: Option<&'static str>) -> Result<f32> {
        let label_w = if let Some(key) = label {
            r.measure(dyn_settings::i18n::t_in(lang, key), &COPY_TEXT)?
        } else {
            let copy = r.measure(dyn_settings::i18n::t_in(lang, "notification.copy_code"), &COPY_TEXT)?;
            copy.max(r.measure(dyn_settings::i18n::t_in(lang, "notification.copied"), &COPY_TEXT)?)
        };
        Ok(2.0 * COPY_PAD + COPY_GLYPH + COPY_GAP + label_w.ceil() + 2.0)
    }

    /// Place the parts for `l`.
    pub(super) fn layout(&self, l: &Layout) -> Result<()> {
        let i = l.icon;
        self.badge.SetOffset(Vector3 { X: i.x, Y: i.y, Z: 0.0 })?;
        self.badge.SetSize(Vector2 { X: i.w, Y: i.h })?;
        set_round(&self.badge_clip, (i.w, i.h), banner::ICON_RADIUS)?;
        self.badge_text.set_frame(i)?;
        self.image.set_frame(i, banner::ICON_RADIUS)?;
        self.header.set_frame(l.header)?;
        self.title.set_frame(l.title)?;
        self.body.set_frame(l.body)?;
        let x = l.close;
        self.close_disc.SetOffset(Vector3 { X: x.x, Y: x.y, Z: 0.0 })?;
        self.close_disc.SetSize(Vector2 { X: x.w, Y: x.h })?;
        set_round(&self.close_clip, (x.w, x.h), x.w / 2.0)?;
        self.close.set_frame(x)?;
        let copy = l.copy.is_some();
        for v in [self.copy_pill.cast::<Visual>()?, self.copy_glyph.visual().cast()?, self.copy_label.visual().cast()?] {
            v.SetIsVisible(copy)?;
        }
        if let Some(c) = l.copy {
            self.copy_pill.SetOffset(Vector3 { X: c.x, Y: c.y, Z: 0.0 })?;
            self.copy_pill.SetSize(Vector2 { X: c.w, Y: c.h })?;
            set_round(&self.copy_clip, (c.w, c.h), c.h / 2.0)?;
            let g = Rect::new(c.x + COPY_PAD, c.y + (c.h - 14.0) / 2.0, COPY_GLYPH + 2.0, 14.0);
            self.copy_glyph.set_frame(g)?;
            let lx = g.x + COPY_GLYPH + COPY_GAP;
            self.copy_label.set_frame(Rect::new(lx, c.y + (c.h - 15.0) / 2.0, c.x + c.w - lx - COPY_PAD / 2.0, 15.0))?;
        }
        Ok(())
    }

    /// Draw `b` in `lang`; `copied`: its code was just copied (the button
    /// says so, in the done green).
    pub(super) fn render(&self, b: &Banner, lang: Language, copied: bool) -> Result<()> {
        if b.otp.is_some() {
            let (glyph, key, tint) = if copied {
                (dyn_style::status::Status::Done.symbol(), "notification.copied", dyn_style::status::Status::Done.tint())
            } else {
                ("doc.on.doc", "notification.copy_code", (1.0, 1.0, 1.0, Label::Primary.alpha()))
            };
            self.copy_glyph.set_text(&glyph_str(glyph))?;
            self.copy_glyph.set_color(rgba(tint))?;
            self.copy_label.set_text(dyn_settings::i18n::t_in(lang, key))?;
            self.copy_label.set_color(if copied { rgba(tint) } else { label(Label::Primary) })?;
            let fill = if copied { (tint.0, tint.1, tint.2, 0.22) } else { (1.0, 1.0, 1.0, CLOSE_DISC as f64) };
            self.copy_brush.SetColor(color(rgba(fill)))?;
        } else if b.update {
            // The update card's Update: the arrow and the word on the download blue.
            self.copy_glyph.set_text(&glyph_str(dyn_style::update::GLYPH))?;
            self.copy_glyph.set_color(label(Label::Primary))?;
            self.copy_label.set_text(dyn_settings::i18n::t_in(lang, "update.update"))?;
            self.copy_label.set_color(label(Label::Primary))?;
            let (r, g, b) = dyn_style::download::TINT;
            self.copy_brush.SetColor(color(rgba((r, g, b, 0.9))))?;
        } else if crate::onboarding::is_card(b) {
            // What's New: its sparkle and See on the card's own blue.
            self.copy_glyph.set_text(&glyph_str(dyn_onboard::CARD_GLYPH))?;
            self.copy_glyph.set_color(label(Label::Primary))?;
            self.copy_label.set_text(dyn_settings::i18n::t_in(lang, "whatsnew.card.see"))?;
            self.copy_label.set_color(label(Label::Primary))?;
            let (r, g, b, _) = dyn_style::update::CARD_STATUS.tint();
            self.copy_brush.SetColor(color(rgba((r, g, b, 0.9))))?;
        } else if b.join.is_some() && crate::dev::is_port_banner(b) {
            // A dev server's Open: the arrow and the word on the attention blue.
            self.copy_glyph.set_text(&glyph_str(dyn_style::dev::FOCUS_HINT_ICON))?;
            self.copy_glyph.set_color(label(Label::Primary))?;
            self.copy_label.set_text(dyn_settings::i18n::t_in(lang, "dev.ports.open"))?;
            self.copy_label.set_color(label(Label::Primary))?;
            let (r, g, b, _) = dyn_style::status::Status::Blocked.tint();
            self.copy_brush.SetColor(color(rgba((r, g, b, 0.9))))?;
        } else if b.join.is_some() {
            // A meeting's Join: the camera and the word on a green capsule.
            self.copy_glyph.set_text(&glyph_str(dyn_style::calendar::JOIN_GLYPH))?;
            self.copy_glyph.set_color(label(Label::Primary))?;
            self.copy_label.set_text(dyn_settings::i18n::t_in(lang, "calendar.join"))?;
            self.copy_label.set_color(label(Label::Primary))?;
            let (r, g, b) = dyn_style::look::SYSTEM_GREEN;
            self.copy_brush.SetColor(color(rgba((r, g, b, 0.9))))?;
        }
        let l = banner::lines(b, lang);
        let rgb = banner::accent_rgb(b.accent);
        self.header.set_color(rgb_a(accent_on_dark(rgb), 0.95))?;
        self.header.set_text(&l.header)?;
        self.title.set_text(&l.title)?;
        self.body.set_text(&l.body)?;
        // The app's own icon when Windows gave one; else the brand badge.
        let key = b.icon.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize);
        if self.icon_of.replace(key) != key {
            self.image.set(b.icon.as_ref().map(|a| Rc::<[u8]>::from(a.as_slice())))?;
        }
        let image = self.image.shown();
        self.badge.SetIsVisible(!image)?;
        self.badge_text.visual().SetIsVisible(!image)?;
        if !image {
            self.badge_brush.SetColor(color(rgb_a(rgb, 0.92)))?;
            let ink = if banner::badge_text_dark(b.accent) { (0.06, 0.09, 0.16, 0.96) } else { (1.0, 1.0, 1.0, 0.98) };
            let size = if b.badge.chars().count() > 1 { BADGE_MORE } else { BADGE_ONE };
            // The calendar's badge: a vector mark's token (`icons::glyph_str`,
            // drawn as a path) or a Segoe Fluent glyph (private use area).
            let glyph = dyn_style::mark::Mark::from_token(b.badge).is_some()
                || b.badge.chars().next().is_some_and(|c| ('\u{E000}'..='\u{F8FF}').contains(&c));
            let mut style =
                if glyph { TextStyle::icon(BADGE_ONE, ink) } else { TextStyle::text(size, Weight::Semibold, 0.98).align(HAlign::Center) };
            style.color = ink;
            self.badge_text.set_style(style)?;
            self.badge_text.set_text(b.badge)?;
        }
        Ok(())
    }
}

use std::sync::Arc;
