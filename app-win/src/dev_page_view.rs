//! The Dev page's drawing (`dyn_style::dev_page::layout`): section captions
//! in small caps, then rows on the output picker's grid — a 26 DIP round
//! icon well (the accent while an agent waits, a tool's logo, a status
//! glyph), the name (mono for commands) over a secondary line, and a
//! trailing value in tabular digits, an Open capsule for a port on this PC,
//! or a short progress bar under the clock. More rows than fit scroll with
//! the wheel. The model lives in [`crate::dev_page`].
//!
//! A child of [`crate::island`], like the ask view.

use super::*;
use crate::render::{Face, Weight};
use dyn_style::dev_page::{layout as lay, Section, Well, SECTION_KEYS};
use dyn_style::layout::{picker, EXPANDED};

const NAME: TextStyle = TextStyle::text(picker::NAME_PT, Weight::Regular, Label::Primary.alpha() as f32);
const DETAIL: TextStyle = TextStyle::text(picker::DETAIL_PT, Weight::Regular, Label::Secondary.alpha() as f32);
const TRAIL: TextStyle = TextStyle::mono(picker::DETAIL_PT, Label::Secondary.alpha() as f32).align(HAlign::Right);
const OPEN: TextStyle = TextStyle::text(picker::DETAIL_PT, Weight::Semibold, Label::Primary.alpha() as f32).align(HAlign::Center);
const EMPTY: TextStyle = TextStyle::text(13.0, Weight::Medium, Label::Secondary.alpha() as f32).align(HAlign::Center);
const HINT: TextStyle = TextStyle::text(11.0, Weight::Regular, Label::Tertiary.alpha() as f32).align(HAlign::Center);
/// A logo fills its well (the glyphs sit smaller).
const LOGO_PT: f32 = 15.0;
/// The waiting row's soft accent wash.
const HIGHLIGHT_ALPHA: f32 = 0.16;
/// Rows the page can hold (every section full).
const MAX_ROWS: usize = tok_max_rows();

const fn tok_max_rows() -> usize {
    use dyn_style::dev_page::{MAX_AGENTS, MAX_PORTS, MAX_RECENT, MAX_RUNNING};
    MAX_AGENTS + MAX_RUNNING + MAX_PORTS + MAX_RECENT
}

fn mono(mut s: TextStyle, on: bool) -> TextStyle {
    if on {
        s.face = Face::Mono;
    }
    s
}

struct RowView {
    high: SpriteVisual,
    high_brush: CompositionColorBrush,
    high_clip: CompositionRoundedRectangleGeometry,
    well: SpriteVisual,
    well_brush: CompositionColorBrush,
    well_clip: CompositionRoundedRectangleGeometry,
    icon: TextSurface,
    title: TextSurface,
    detail: TextSurface,
    trail: TextSurface,
    open: SpriteVisual,
    open_clip: CompositionRoundedRectangleGeometry,
    open_label: TextSurface,
    track: SpriteVisual,
    track_clip: CompositionRoundedRectangleGeometry,
    fill: SpriteVisual,
    fill_clip: CompositionRoundedRectangleGeometry,
}

/// What the page drew last (it redraws only on a change).
#[derive(Clone, Default, PartialEq)]
struct Shown {
    sections: Vec<Section>,
    offset: f32,
    page_h: f32,
    high_contrast: bool,
    lang: Option<dyn_settings::Language>,
}

pub(super) struct DevPageView {
    clip: CompositionRoundedRectangleGeometry,
    content: ContainerVisual,
    captions: Vec<TextSurface>,
    rows: Vec<RowView>,
    empty: TextSurface,
    hint: TextSurface,
    shown: RefCell<Shown>,
}

fn place(v: &SpriteVisual, r: Rect) -> Result<()> {
    v.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    v.SetSize(Vector2 { X: r.w, Y: r.h })
}

impl DevPageView {
    /// Built inside the page container `page` (just under the tab row).
    pub(super) fn build(r: &Renderer, page: &ContainerVisual) -> Result<DevPageView> {
        let c = r.compositor();
        let clip = round_clip(c, page, (EXPANDED.0, lay::MIN_H), 0.0)?;
        let content = container(c, page)?;
        let text = |style: TextStyle, parent: &ContainerVisual| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(parent, t.visual())?;
            Ok(t)
        };
        let mut captions = Vec::new();
        for _ in 0..SECTION_KEYS.len() {
            captions.push(text(token_caps(), &content)?);
        }
        let mut rows = Vec::new();
        for _ in 0..MAX_ROWS {
            let (high, high_brush) = solid(c, &content, (1.0, 1.0, 1.0, 0.0))?;
            let high_clip = round_clip(c, &high, (1.0, 1.0), picker::ROW_RADIUS)?;
            let (well, well_brush) = solid(c, &content, (1.0, 1.0, 1.0, 0.0))?;
            let well_clip = round_clip(c, &well, (picker::WELL, picker::WELL), picker::WELL / 2.0)?;
            let icon = text(TextStyle::icon(picker::GLYPH_PT, label(Label::Primary)), &content)?;
            let title = text(NAME, &content)?;
            let detail = text(DETAIL, &content)?;
            let trail = text(TRAIL, &content)?;
            let (open, _) = solid(c, &content, (1.0, 1.0, 1.0, Label::Quaternary.alpha() as f32))?;
            let open_clip = round_clip(c, &open, (lay::OPEN_W, lay::OPEN_H), lay::OPEN_H / 2.0)?;
            let open_label = text(OPEN, &content)?;
            let (track, _) = solid(c, &content, (1.0, 1.0, 1.0, dyn_style::dev::layout::BAR_TRACK_ALPHA as f32))?;
            let track_clip = round_clip(c, &track, (1.0, lay::BAR_H), lay::BAR_H / 2.0)?;
            let (fill, _) = solid(c, &content, (1.0, 1.0, 1.0, dyn_style::dev::layout::BAR_FILL_ALPHA as f32))?;
            let fill_clip = round_clip(c, &fill, (1.0, lay::BAR_H), lay::BAR_H / 2.0)?;
            let row = RowView {
                high,
                high_brush,
                high_clip,
                well,
                well_brush,
                well_clip,
                icon,
                title,
                detail,
                trail,
                open,
                open_clip,
                open_label,
                track,
                track_clip,
                fill,
                fill_clip,
            };
            row.set_visible(false)?;
            rows.push(row);
        }
        let empty = text(EMPTY, page)?;
        let hint = text(HINT, page)?;
        Ok(DevPageView { clip, content, captions, rows, empty, hint, shown: RefCell::new(Shown::default()) })
    }

    /// Draw `sections` in a page `page_h` tall, scrolled by `offset`.
    /// `accent`: the waiting row's wash and well.
    pub(super) fn render(
        &self,
        sections: Vec<Section>,
        page_h: f32,
        offset: f32,
        lang: dyn_settings::Language,
        high_contrast: bool,
        accent: Rgba,
    ) -> Result<()> {
        let next = Shown { sections, offset, page_h, high_contrast, lang: Some(lang) };
        if *self.shown.borrow() == next {
            return Ok(());
        }
        set_round(&self.clip, (EXPANDED.0, page_h), 0.0)?;
        self.content.SetOffset(Vector3 { X: 0.0, Y: -offset, Z: 0.0 })?;
        let t = |k: &'static str| dyn_settings::i18n::t_in(lang, k);
        let none = next.sections.is_empty();
        self.empty.visual().SetIsVisible(none)?;
        self.hint.visual().SetIsVisible(none)?;
        if none {
            let (a, b) = lay::empty(page_h);
            self.empty.set_text(t(dyn_style::dev_page::EMPTY_KEY))?;
            self.empty.set_frame(a)?;
            self.hint.set_text(t(dyn_style::dev_page::HINT_KEY))?;
            self.hint.set_frame(b)?;
        }
        let counts: Vec<usize> = SECTION_KEYS.iter().map(|k| next.sections.iter().find(|s| s.key == *k).map_or(0, |s| s.rows.len())).collect();
        let tones = look::picker_tones(high_contrast);
        let (mut cap_n, mut row_n) = (0, 0);
        for item in lay::items(&counts) {
            match item {
                lay::Item::Caption { s, rect } => {
                    if let Some(cap) = self.captions.get(cap_n) {
                        cap.set_text(&crate::render::display_text(t(SECTION_KEYS[s]), true))?;
                        cap.set_frame(rect)?;
                        cap.visual().SetIsVisible(true)?;
                    }
                    cap_n += 1;
                }
                lay::Item::Row { s, r, rect } => {
                    let row = next.sections.iter().find(|x| x.key == SECTION_KEYS[s]).and_then(|x| x.rows.get(r));
                    if let (Some(view), Some(row)) = (self.rows.get(row_n), row) {
                        view.show(row, rect, &tones, accent, t(dyn_style::dev_page::OPEN_KEY))?;
                    }
                    row_n += 1;
                }
            }
        }
        for cap in self.captions.iter().skip(cap_n) {
            cap.visual().SetIsVisible(false)?;
        }
        for row in self.rows.iter().skip(row_n) {
            row.set_visible(false)?;
        }
        *self.shown.borrow_mut() = next;
        Ok(())
    }
}

/// The section caption: `dyn_style::text::CAPS` (small caps, tertiary).
fn token_caps() -> TextStyle {
    TextStyle::from_token(dyn_style::text::CAPS)
}

impl RowView {
    fn set_visible(&self, on: bool) -> Result<()> {
        for v in [&self.high, &self.well, &self.open, &self.track, &self.fill] {
            v.SetIsVisible(on)?;
        }
        for t in [&self.icon, &self.title, &self.detail, &self.trail, &self.open_label] {
            t.visual().SetIsVisible(on)?;
        }
        Ok(())
    }

    fn show(&self, row: &dyn_style::dev_page::Row, rect: Rect, tones: &look::PickerTones, accent: Rgba, open_word: &str) -> Result<()> {
        self.set_visible(true)?;
        let has_trail = !row.trail.is_empty() || row.open.is_some();
        let p = lay::row_parts(rect, has_trail);
        // The waiting row's soft accent wash.
        self.high.SetIsVisible(row.highlight)?;
        if row.highlight {
            self.high_brush.SetColor(color((accent.0, accent.1, accent.2, HIGHLIGHT_ALPHA)))?;
            place(&self.high, rect)?;
            set_round(&self.high_clip, (rect.w, rect.h), picker::ROW_RADIUS)?;
        }
        // The well and its glyph.
        let well_fill = match row.well {
            Well::Accent => accent,
            _ => (1.0, 1.0, 1.0, tones.well as f32),
        };
        self.well_brush.SetColor(color(well_fill))?;
        place(&self.well, p.well)?;
        set_round(&self.well_clip, (p.well.w, p.well.h), p.well.w / 2.0)?;
        let pt = if row.well == Well::Logo { LOGO_PT } else { picker::GLYPH_PT };
        if self.icon.style().size != pt {
            self.icon.set_style(TextStyle::icon(pt, label(Label::Primary)))?;
        }
        self.icon.set_text(&glyph_str(&row.glyph))?;
        let ink = match row.well {
            Well::Accent => (1.0, 1.0, 1.0, 1.0),
            Well::Status(s) => rgba(s.tint()),
            Well::Plain | Well::Logo => label(Label::Primary),
        };
        self.icon.set_color(ink)?;
        self.icon.set_frame(p.well)?;
        // Name over its line.
        if self.title.style() != mono(NAME, row.title_mono) {
            self.title.set_style(mono(NAME, row.title_mono))?;
        }
        self.title.set_text(&row.title)?;
        self.title.set_frame(p.title)?;
        if self.detail.style() != mono(DETAIL, row.detail_mono) {
            self.detail.set_style(mono(DETAIL, row.detail_mono))?;
        }
        self.detail.set_text(&row.detail)?;
        self.detail.set_frame(p.detail)?;
        // The trailing column: Open, or the value (over a short bar).
        let open = row.open.is_some();
        self.open.SetIsVisible(open)?;
        self.open_label.visual().SetIsVisible(open)?;
        self.trail.visual().SetIsVisible(!open && !row.trail.is_empty())?;
        if open {
            place(&self.open, p.open)?;
            set_round(&self.open_clip, (p.open.w, p.open.h), p.open.h / 2.0)?;
            self.open_label.set_text(open_word)?;
            self.open_label.set_frame(p.open)?;
        }
        let bar = row.progress.filter(|_| !open);
        self.trail.set_text(&row.trail)?;
        self.trail.set_frame(if bar.is_some() { p.trail_top } else { p.trail })?;
        self.track.SetIsVisible(bar.is_some())?;
        self.fill.SetIsVisible(bar.is_some())?;
        if let Some(f) = bar {
            place(&self.track, p.bar)?;
            set_round(&self.track_clip, (p.bar.w, p.bar.h), p.bar.h / 2.0)?;
            let w = (p.bar.w * f.clamp(0.0, 1.0)).max(p.bar.h);
            place(&self.fill, Rect::new(p.bar.x, p.bar.y, w, p.bar.h))?;
            set_round(&self.fill_clip, (w, p.bar.h), p.bar.h / 2.0)?;
        }
        Ok(())
    }
}

/// The row (section, index) under a page point and whether it hit its
/// Open capsule.
pub(super) fn hit(sections: &[Section], offset: f32, page_h: f32, p: (f32, f32)) -> Option<(&dyn_style::dev_page::Row, bool)> {
    let counts: Vec<usize> = SECTION_KEYS.iter().map(|k| sections.iter().find(|s| s.key == *k).map_or(0, |s| s.rows.len())).collect();
    let (s, r) = lay::hit(&counts, offset, page_h, p)?;
    let row = sections.iter().find(|x| x.key == SECTION_KEYS[s])?.rows.get(r)?;
    let rect = lay::items(&counts).into_iter().find_map(|i| match i {
        lay::Item::Row { s: si, r: ri, rect } if si == s && ri == r => Some(rect),
        _ => None,
    })?;
    let open = lay::row_parts(rect, true).open;
    let y = p.1 + offset;
    let on_open = row.open.is_some() && p.0 >= open.x && p.0 < open.right() && y >= open.y && y < open.bottom();
    Some((row, on_open))
}
