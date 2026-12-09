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
    /// The icon bytes last handed to the image (by pointer), so a re-render
    /// doesn't copy them again.
    icon_of: Cell<usize>,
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
        let (close_disc, _) = solid(c, &root, (1.0, 1.0, 1.0, CLOSE_DISC))?;
        let close_clip = round_clip(c, &close_disc, (banner::CLOSE_SIDE, banner::CLOSE_SIDE), banner::CLOSE_SIDE / 2.0)?;
        let close = text(TextStyle::icon(CLOSE_GLYPH, label(Label::Primary)))?;
        close.set_text(&glyph_str("xmark"))?;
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
            icon_of: Cell::new(0),
        })
    }

    pub(super) fn set_visible(&self, on: bool) -> Result<()> {
        self.root.SetIsVisible(on)
    }

    /// Body lines `b` needs (1–2) in the banner's text column.
    pub(super) fn lines_for(r: &Renderer, b: &Banner, lang: Language) -> Result<u8> {
        let l = banner::lines(b, lang);
        if l.body.is_empty() {
            return Ok(1);
        }
        let mut one = BODY;
        one.lines = 1;
        Ok(banner::body_lines(r.measure(&l.body, &one)?, Layout::text_w()))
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
        self.close.set_frame(x)
    }

    /// Draw `b` in `lang`.
    pub(super) fn render(&self, b: &Banner, lang: Language) -> Result<()> {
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
            let mut style = TextStyle::text(size, Weight::Semibold, 0.98).align(HAlign::Center);
            style.color = ink;
            self.badge_text.set_style(style)?;
            self.badge_text.set_text(b.badge)?;
        }
        Ok(())
    }
}

use std::sync::Arc;
