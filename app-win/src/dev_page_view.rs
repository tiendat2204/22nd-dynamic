//! The Dev page's drawing (`dyn_style::dev_page::layout`): Rex's Activity
//! by priority — sentence-case section captions (Needs you, Failed, Done,
//! Working), then rows on the output picker's grid: one tile shape for every
//! row (a tool's logo or the program's glyph on the quiet well) with the
//! status as a badge on its corner, the name in the UI font over a secondary
//! line that carries the program's latest message in a capsule, and a
//! trailing value in tabular digits, an Open capsule for a port on this PC,
//! or a short progress bar under the clock. A stale row (a host that stopped
//! answering, an agent with no news) is dimmed with the hourglass.
//!
//! More rows than fit scroll with the wheel; they stop above the bottom
//! corner (`layout::BOTTOM`) under a short fade. ↑ / ↓ (⌃P / ⌃N, ⌃K / ⌃J)
//! move a selection in keyboard mode; Return opens it. The model lives in
//! [`crate::dev_page`].
//!
//! A child of [`crate::island`], like the ask view.

use super::*;
use crate::render::{Face, Weight};
use dyn_style::dev_page::{layout as lay, nav, Section, Well, SECTION_KEYS};
use dyn_style::layout::{picker, EXPANDED};

const NAME: TextStyle = TextStyle::text(picker::NAME_PT, Weight::Semibold, Label::Primary.alpha() as f32);
const DETAIL: TextStyle = TextStyle::text(picker::DETAIL_PT, Weight::Regular, Label::Secondary.alpha() as f32);
const TRAIL: TextStyle = TextStyle::mono(picker::DETAIL_PT, Label::Secondary.alpha() as f32).align(HAlign::Right);
const OPEN: TextStyle = TextStyle::text(picker::DETAIL_PT, Weight::Semibold, Label::Primary.alpha() as f32).align(HAlign::Center);
const CAPSULE: TextStyle = TextStyle::text(10.5, Weight::Medium, Label::Primary.alpha() as f32 * 0.9).align(HAlign::Center);
const EMPTY: TextStyle = TextStyle::text(13.0, Weight::Medium, Label::Secondary.alpha() as f32).align(HAlign::Center);
const HINT: TextStyle = TextStyle::text(11.0, Weight::Regular, Label::Tertiary.alpha() as f32).align(HAlign::Center);
/// Section captions: Rex's sentence case, 12 pt semibold, secondary.
const CAPTION: TextStyle = TextStyle::text(12.0, Weight::Semibold, Label::Secondary.alpha() as f32);
/// A logo fills its tile (the glyphs sit smaller).
const LOGO_PT: f32 = 15.0;
/// The tile's corner, × its side (Rex's tab tile; the command card's).
const TILE_RADIUS: f32 = 0.3;
/// The status badge on the tile's corner, and its glyph.
const BADGE: f32 = 13.0;
const BADGE_PT: f32 = 10.0;
/// The waiting row's soft accent wash; the keyboard selection's.
const HIGHLIGHT_ALPHA: f32 = 0.16;
const SELECT_ALPHA: f32 = 0.10;
/// A stale row's opacity (Apple's stale Live Activity, Rex's "Waiting").
const STALE_OPACITY: f32 = 0.6;
/// The capsule's fill (white over the glass).
const CAPSULE_FILL: f32 = 0.12;
/// Rows the page can hold (every source full).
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
    /// Holds the row's parts (a stale row dims as one).
    root: ContainerVisual,
    high: SpriteVisual,
    high_brush: CompositionColorBrush,
    high_clip: CompositionRoundedRectangleGeometry,
    well: SpriteVisual,
    well_brush: CompositionColorBrush,
    well_clip: CompositionRoundedRectangleGeometry,
    icon: TextSurface,
    badge: SpriteVisual,
    badge_clip: CompositionRoundedRectangleGeometry,
    badge_glyph: TextSurface,
    title: TextSurface,
    detail: TextSurface,
    capsule: SpriteVisual,
    capsule_clip: CompositionRoundedRectangleGeometry,
    capsule_text: TextSurface,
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
    selected: Option<usize>,
}

pub(super) struct DevPageView {
    clip: CompositionRoundedRectangleGeometry,
    content: ContainerVisual,
    captions: Vec<TextSurface>,
    rows: Vec<RowView>,
    empty: TextSurface,
    hint: TextSurface,
    /// The fade over the rows at the scroll edge.
    fade: SpriteVisual,
    shown: RefCell<Shown>,
    /// The keyboard selection (a flat row index).
    selected: Cell<Option<usize>>,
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
            captions.push(text(CAPTION, &content)?);
        }
        let mut rows = Vec::new();
        for _ in 0..MAX_ROWS {
            let root = container(c, &content)?;
            let (high, high_brush) = solid(c, &root, (1.0, 1.0, 1.0, 0.0))?;
            let high_clip = round_clip(c, &high, (1.0, 1.0), picker::ROW_RADIUS)?;
            let (well, well_brush) = solid(c, &root, (1.0, 1.0, 1.0, 0.0))?;
            let well_clip = round_clip(c, &well, (picker::WELL, picker::WELL), picker::WELL * TILE_RADIUS)?;
            let icon = text(TextStyle::icon(picker::GLYPH_PT, label(Label::Primary)), &root)?;
            let (sr, sg, sb) = dyn_style::logo::SURFACE;
            let (badge, _) = solid(c, &root, (sr as f32, sg as f32, sb as f32, 1.0))?;
            let badge_clip = round_clip(c, &badge, (BADGE, BADGE), BADGE / 2.0)?;
            let badge_glyph = text(TextStyle::icon(BADGE_PT, label(Label::Primary)), &root)?;
            let title = text(NAME, &root)?;
            let detail = text(DETAIL, &root)?;
            let (capsule, _) = solid(c, &root, (1.0, 1.0, 1.0, CAPSULE_FILL))?;
            let capsule_clip = round_clip(c, &capsule, (1.0, lay::CAPSULE_H), lay::CAPSULE_H / 2.0)?;
            let capsule_text = text(CAPSULE, &root)?;
            let trail = text(TRAIL, &root)?;
            let (open, _) = solid(c, &root, (1.0, 1.0, 1.0, Label::Quaternary.alpha() as f32))?;
            let open_clip = round_clip(c, &open, (lay::OPEN_W, lay::OPEN_H), lay::OPEN_H / 2.0)?;
            let open_label = text(OPEN, &root)?;
            let (track, _) = solid(c, &root, (1.0, 1.0, 1.0, dyn_style::dev::layout::BAR_TRACK_ALPHA as f32))?;
            let track_clip = round_clip(c, &track, (1.0, lay::BAR_H), lay::BAR_H / 2.0)?;
            let (fill, _) = solid(c, &root, (1.0, 1.0, 1.0, dyn_style::dev::layout::BAR_FILL_ALPHA as f32))?;
            let fill_clip = round_clip(c, &fill, (1.0, lay::BAR_H), lay::BAR_H / 2.0)?;
            let row = RowView {
                root,
                high,
                high_brush,
                high_clip,
                well,
                well_brush,
                well_clip,
                icon,
                badge,
                badge_clip,
                badge_glyph,
                title,
                detail,
                capsule,
                capsule_clip,
                capsule_text,
                trail,
                open,
                open_clip,
                open_label,
                track,
                track_clip,
                fill,
                fill_clip,
            };
            row.root.SetIsVisible(false)?;
            rows.push(row);
        }
        // The scroll edge's fade: the island's dark glass coming up over the rows.
        let fade = c.CreateSpriteVisual()?;
        let brush = c.CreateLinearGradientBrush()?;
        brush.SetStartPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        brush.SetEndPoint(Vector2 { X: 0.5, Y: 1.0 })?;
        for (o, a) in [(0.0, 0.0), (1.0, 0.55)] {
            brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(o, color((0.0, 0.0, 0.0, a)))?)?;
        }
        fade.SetBrush(&brush)?;
        fade.SetIsVisible(false)?;
        page.Children()?.InsertAtTop(&fade)?;
        let empty = text(EMPTY, page)?;
        let hint = text(HINT, page)?;
        Ok(DevPageView { clip, content, captions, rows, empty, hint, fade, shown: RefCell::new(Shown::default()), selected: Cell::new(None) })
    }

    /// Draw `sections` in a page `page_h` tall, scrolled by `offset`.
    /// `accent`: the waiting row's wash.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render(
        &self,
        r: &Renderer,
        sections: Vec<Section>,
        page_h: f32,
        offset: f32,
        lang: dyn_settings::Language,
        high_contrast: bool,
        accent: Rgba,
    ) -> Result<()> {
        let next = Shown { sections, offset, page_h, high_contrast, lang: Some(lang), selected: self.selected.get() };
        if *self.shown.borrow() == next {
            return Ok(());
        }
        let counts = counts_of(&next.sections);
        // Rows stop above the bottom corner while the page scrolls.
        let view = lay::viewport(&counts).min(page_h);
        set_round(&self.clip, (EXPANDED.0, view), 0.0)?;
        self.content.SetOffset(Vector3 { X: 0.0, Y: -offset, Z: 0.0 })?;
        let fades = lay::fades(&counts, offset);
        self.fade.SetIsVisible(fades)?;
        if fades {
            place(&self.fade, Rect::new(0.0, view - lay::FADE_H, EXPANDED.0, lay::FADE_H))?;
        }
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
        let tones = look::picker_tones(high_contrast);
        let (mut cap_n, mut row_n) = (0, 0);
        for item in lay::items(&counts) {
            match item {
                lay::Item::Caption { s, rect } => {
                    if let Some(cap) = self.captions.get(cap_n) {
                        cap.set_text(t(SECTION_KEYS[s]))?;
                        cap.set_frame(rect)?;
                        cap.visual().SetIsVisible(true)?;
                    }
                    cap_n += 1;
                }
                lay::Item::Row { s, r: ri, rect } => {
                    let row = next.sections.iter().find(|x| x.key == SECTION_KEYS[s]).and_then(|x| x.rows.get(ri));
                    if let (Some(v), Some(row)) = (self.rows.get(row_n), row) {
                        let look = RowLook { accent, selected: next.selected == Some(row_n), open_word: t(dyn_style::dev_page::OPEN_KEY) };
                        v.show(r, row, rect, &tones, &look)?;
                    }
                    row_n += 1;
                }
            }
        }
        for cap in self.captions.iter().skip(cap_n) {
            cap.visual().SetIsVisible(false)?;
        }
        for row in self.rows.iter().skip(row_n) {
            row.root.SetIsVisible(false)?;
        }
        *self.shown.borrow_mut() = next;
        Ok(())
    }
}

/// Rows per section, in section order.
fn counts_of(sections: &[Section]) -> Vec<usize> {
    SECTION_KEYS.iter().map(|k| sections.iter().find(|s| s.key == *k).map_or(0, |s| s.rows.len())).collect()
}

struct RowLook<'a> {
    accent: Rgba,
    selected: bool,
    open_word: &'a str,
}

impl RowView {
    fn show(&self, r: &Renderer, row: &dyn_style::dev_page::Row, rect: Rect, tones: &look::PickerTones, look: &RowLook) -> Result<()> {
        self.root.SetIsVisible(true)?;
        self.root.SetOpacity(if row.stale { STALE_OPACITY } else { 1.0 })?;
        let has_trail = !row.trail.is_empty() || row.open.is_some();
        let p = lay::row_parts(rect, has_trail);
        // The waiting row's soft accent wash; the keyboard selection's white one.
        let wash = if row.highlight {
            Some((look.accent.0, look.accent.1, look.accent.2, HIGHLIGHT_ALPHA + if look.selected { 0.08 } else { 0.0 }))
        } else {
            look.selected.then_some((1.0, 1.0, 1.0, SELECT_ALPHA))
        };
        self.high.SetIsVisible(wash.is_some())?;
        if let Some(w) = wash {
            self.high_brush.SetColor(color(w))?;
            place(&self.high, rect)?;
            set_round(&self.high_clip, (rect.w, rect.h), picker::ROW_RADIUS)?;
        }
        // One tile shape for every row, the glyph or logo on it.
        self.well_brush.SetColor(color(match row.well {
            Well::Accent => look.accent,
            _ => (1.0, 1.0, 1.0, tones.well as f32),
        }))?;
        place(&self.well, p.well)?;
        set_round(&self.well_clip, (p.well.w, p.well.h), p.well.w * TILE_RADIUS)?;
        let pt = if row.well == Well::Logo { LOGO_PT } else { picker::GLYPH_PT };
        if self.icon.style().size != pt {
            self.icon.set_style(TextStyle::icon(pt, label(Label::Primary)))?;
        }
        self.icon.set_text(&glyph_str(&row.glyph))?;
        self.icon.set_color(match row.well {
            Well::Accent => (1.0, 1.0, 1.0, 1.0),
            Well::Status(s) => rgba(s.tint()),
            Well::Plain | Well::Logo => label(Label::Primary),
        })?;
        self.icon.set_frame(p.well)?;
        // The status as a badge on the tile's corner (Rex's tab badge).
        self.badge.SetIsVisible(row.badge.is_some())?;
        self.badge_glyph.visual().SetIsVisible(row.badge.is_some())?;
        if let Some(s) = row.badge {
            let b = Rect::new(p.well.right() - BADGE + 4.0, p.well.bottom() - BADGE + 4.0, BADGE, BADGE);
            place(&self.badge, b)?;
            set_round(&self.badge_clip, (b.w, b.h), b.w / 2.0)?;
            self.badge_glyph.set_text(&glyph_str(s.symbol()))?;
            self.badge_glyph.set_color(rgba(s.tint()))?;
            self.badge_glyph.set_frame(b)?;
        }
        // Name over its line; the message capsule after the line.
        self.title.set_text(&row.title)?;
        self.title.set_frame(p.title)?;
        if self.detail.style() != mono(DETAIL, row.detail_mono) {
            self.detail.set_style(mono(DETAIL, row.detail_mono))?;
        }
        self.detail.set_text(&row.detail)?;
        let capsule = !row.capsule.is_empty();
        self.capsule.SetIsVisible(capsule)?;
        self.capsule_text.visual().SetIsVisible(capsule)?;
        if capsule {
            // The capsule takes what it needs (up to 60 % of the line); the
            // line's text gets the rest.
            let cap_w = (fit_width(r.measure(&row.capsule, &CAPSULE)?) + 2.0 * lay::CAPSULE_PAD).min(p.detail.w * 0.6);
            let line_w = fit_width(r.measure(&row.detail, &DETAIL)?).min(p.detail.w - cap_w - lay::CAPSULE_GAP).max(0.0);
            self.detail.set_frame(Rect::new(p.detail.x, p.detail.y, line_w, p.detail.h))?;
            let x = if row.detail.is_empty() { p.detail.x } else { p.detail.x + line_w + lay::CAPSULE_GAP };
            let c = Rect::new(x, p.detail.y + (p.detail.h - lay::CAPSULE_H) / 2.0, cap_w, lay::CAPSULE_H);
            place(&self.capsule, c)?;
            set_round(&self.capsule_clip, (c.w, c.h), c.h / 2.0)?;
            self.capsule_text.set_text(&row.capsule)?;
            self.capsule_text.set_frame(Rect::new(c.x + lay::CAPSULE_PAD / 2.0, c.y, c.w - lay::CAPSULE_PAD, c.h))?;
        } else {
            self.detail.set_frame(p.detail)?;
        }
        // The trailing column: Open, or the value (over a short bar).
        let open = row.open.is_some();
        self.open.SetIsVisible(open)?;
        self.open_label.visual().SetIsVisible(open)?;
        self.trail.visual().SetIsVisible(!open && !row.trail.is_empty())?;
        if open {
            place(&self.open, p.open)?;
            set_round(&self.open_clip, (p.open.w, p.open.h), p.open.h / 2.0)?;
            self.open_label.set_text(look.open_word)?;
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
    let counts = counts_of(sections);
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

impl Island {
    /// ↑ / ↓ on the Dev page (keyboard mode): move the selection, keep it
    /// in view. Whether the page took the key.
    pub fn dev_page_select(&self, step: i32) -> Result<bool> {
        if !self.dev_page_visible() {
            return Ok(false);
        }
        let counts = self.page_state().dev_rows;
        let total: usize = counts.iter().sum();
        let v = &self.views.dev_page;
        let dir = if step < 0 { nav::Step::Up } else { nav::Step::Down };
        let sel = nav::step(total, v.selected.get(), dir);
        v.selected.set(sel);
        if let Some((s, r)) = sel.and_then(|i| nav::locate(&counts, i)) {
            self.dev_scroll.set(lay::reveal(&counts, self.dev_scroll.get(), s, r));
        }
        self.render_dev_page()?;
        Ok(true)
    }

    /// Return on the Dev page: the selected row's click (Open for a port of
    /// this PC), as a pointer click would run it.
    pub fn dev_page_selected(&self) -> Option<dyn_rex::action::DevAction> {
        if !self.dev_page_visible() {
            return None;
        }
        let counts = self.page_state().dev_rows;
        let (s, r) = nav::locate(&counts, self.views.dev_page.selected.get()?)?;
        let (lang, logos) = {
            let c = self.cfg.borrow();
            (c.system.language, c.agents.brand_logos)
        };
        let sections = crate::dev_page::sections(lang, logos);
        let row = sections.iter().find(|x| x.key == SECTION_KEYS[s])?.rows.get(r)?;
        match row.open {
            Some(port) => Some(dyn_rex::action::DevAction::PortVisit(port)),
            None => row.click.as_ref().and_then(crate::dev_page::action_of),
        }
    }
}
