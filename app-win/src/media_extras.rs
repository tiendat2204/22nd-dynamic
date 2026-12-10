//! The expanded media page's optional controls: shuffle / repeat beside the
//! transport (shown only when the player supports them), the audio output
//! button in the tab row and the output picker it opens — a sheet over the
//! media page laid out like the macOS one (Control Center's Sound module):
//! the output volume slider, one row per device (a round icon well, filled
//! with the system accent on the default output; the name over a type line)
//! and a "Sound settings" row. With the per-app mixer on
//! (`media.per_app_volume`) the sheet's header is a two-segment control
//! (Output / Apps, drawn like the tab row: a recessed track, the shown
//! view's segment raised); the Apps view lists one row per app playing
//! audio in the same grid (its icon in the well, name, a level slider, a
//! mute toggle). The row under the pointer gets a soft rounded highlight
//! and a hovered (or dragged) slider's track grows, as on macOS
//! (`picker::hover_at`).
//!
//! A child of [`crate::island`], so it builds from the island's own visual
//! helpers. The island hooks it in at its build, layout, render, press,
//! page / mode change and hover-reveal points.

use super::*;
use crate::render::Weight;
use dyn_core::mixer::{MixerApp, MixerState};
use dyn_core::OutputRow;
use dyn_style::layout::picker::Hover;
use dyn_style::layout::{mixer, output_rect, picker, tab_track, MediaChrome, PickerState, PickerView, OUTPUT_GLYPH_PT};
use std::collections::HashMap;

/// Row slots built once: enough for the tallest media page.
const SLOTS: usize = 8;

/// A segment label's line box, DIPs.
const SEG_LINE: f32 = 16.0;

/// Picker caption ("Output", mixer off): the media page's eyebrow.
const CAPTION: TextStyle = token(TextRole::Source);

fn row_name() -> TextStyle {
    TextStyle::text(picker::NAME_PT, Weight::Regular, Label::Primary.alpha() as f32)
}

fn row_detail() -> TextStyle {
    TextStyle::text(picker::DETAIL_PT, Weight::Regular, Label::Secondary.alpha() as f32)
}

/// A device row: the whole row presses as one button (its label the name).
struct Row {
    button: Button,
    /// The round icon well: the accent on the default output, a quiet grey
    /// on the others.
    well_brush: CompositionColorBrush,
    icon: TextSurface,
    detail: TextSurface,
}

/// A slider: the progress bar's track and fill (kept alive with its row).
struct Slider {
    track: ContainerVisual,
    track_brush: CompositionColorBrush,
    clip: CompositionRoundedRectangleGeometry,
    fill: SpriteVisual,
    fill_brush: CompositionColorBrush,
}

impl Slider {
    fn build(c: &Compositor, parent: &ContainerVisual, t: Rect) -> Result<Slider> {
        let track = container(c, parent)?;
        track.SetOffset(Vector3 { X: t.x, Y: t.y, Z: 0.0 })?;
        track.SetSize(Vector2 { X: t.w, Y: t.h })?;
        let clip = round_clip(c, &track, (t.w, t.h), t.h / 2.0)?;
        let (bg, track_brush) = solid(c, &track, label(Label::Quaternary))?;
        bg.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let (fill, fill_brush) = solid(c, &track, fill_tint(None, true, false))?;
        fill.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        fill.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
        Ok(Slider { track, track_brush, clip, fill, fill_brush })
    }

    /// The track at `t` (at rest, or grown while hovered / dragged);
    /// instant, as macOS (hover changes do not animate).
    fn place(&self, t: Rect) -> Result<()> {
        self.track.SetOffset(Vector3 { X: t.x, Y: t.y, Z: 0.0 })?;
        self.track.SetSize(Vector2 { X: t.w, Y: t.h })?;
        set_round(&self.clip, (t.w, t.h), t.h / 2.0)
    }

    /// Control Center's slider: a neutral fill on the translucent track;
    /// muted dims both.
    fn show(&self, level: f32, muted: bool, hc: bool) -> Result<()> {
        self.fill.SetScale(Vector3 { X: dyn_core::mixer::clamp_level(level), Y: 1.0, Z: 1.0 })?;
        self.fill_brush.SetColor(color(contrast_tint(rgba(look::mixer_fill(muted)), hc)))?;
        self.track_brush.SetColor(color(contrast_tint(rgba(look::mixer_track(muted)), hc)))
    }
}

/// The Outputs view's volume row: speaker glyph, slider, level readout.
struct Volume {
    root: ContainerVisual,
    glyph: TextSurface,
    slider: Slider,
    value: TextSurface,
}

/// One row of the Apps view.
struct MixRow {
    root: ContainerVisual,
    /// The round well behind the icon (the device rows' quiet grey).
    well_brush: CompositionColorBrush,
    icon: ImageSurface,
    /// When the app has no icon.
    fallback: TextSurface,
    name: TextSurface,
    slider: Slider,
    mute: Button,
}

struct Sheet {
    /// Positioned on the pages rect, above the shared artwork / title.
    root: ContainerVisual,
    brush: CompositionColorBrush,
    clip: CompositionRoundedRectangleGeometry,
    back: SpriteVisual,
    caption: TextSurface,
    /// The soft rounded rect behind the hovered row or footer.
    highlight: SpriteVisual,
    highlight_brush: CompositionColorBrush,
    highlight_clip: CompositionRoundedRectangleGeometry,
    /// Mixer on: the segmented control's recessed track, the raised
    /// segment of the shown view, and the two labels (Output, Apps).
    segments: SpriteVisual,
    segment: SpriteVisual,
    segment_labels: [TextSurface; 2],
    rows: Vec<Row>,
    volume: Volume,
    /// The hairline over the footer, and the "Sound settings" row.
    divider: SpriteVisual,
    divider_brush: CompositionColorBrush,
    footer: Button,
    mix: Vec<MixRow>,
    /// "No app is playing sound" / the permission hint, on the first row.
    note: TextSurface,
}

pub(super) struct MediaExtras {
    shuffle: Button,
    repeat: Button,
    output: Button,
    sheet: Sheet,
    /// The media page (faded out under the open sheet).
    media: ContainerVisual,
    open: Cell<bool>,
    /// First row shown (the list scrolls with the wheel).
    first: Cell<usize>,
    view: Cell<PickerView>,
    /// What the pointer is over (`picker::hover_at`).
    hover: Cell<Option<Hover>>,
    /// The view the raised segment sits on (`None`: not placed yet).
    segment_at: Cell<Option<PickerView>>,
    /// A slider being dragged: (app key, level); the row holds it (by key:
    /// the list may reorder mid-drag).
    drag: RefCell<Option<(String, f32)>>,
    /// The output volume slider being dragged, at this level.
    volume_drag: Cell<Option<f32>>,
    /// App icons by executable path (`None`: the shell has none).
    icons: RefCell<HashMap<String, Option<Rc<[u8]>>>>,
}

impl MediaExtras {
    /// Shuffle / repeat in `media` (the media page), the output button in
    /// `tabbar`, the picker sheet in `content` (the island's content root,
    /// above the shared elements).
    pub(super) fn build(r: &Renderer, tabbar: &ContainerVisual, media: &ContainerVisual, content: &ContainerVisual) -> Result<MediaExtras> {
        let c = r.compositor();
        let button = |symbol: &str, size: f32, parent: &ContainerVisual| -> Result<Button> {
            let t = TextSurface::new(r, TextStyle::icon(size, label(Label::Secondary)))?;
            t.set_text(&glyph_str(symbol))?;
            let b = Button::glyph(c, parent, t, size, None)?;
            b.root.SetIsVisible(false)?;
            Ok(b)
        };
        let shuffle = button("shuffle", media::MODE_GLYPH_PT, media)?;
        let repeat = button("repeat", media::MODE_GLYPH_PT, media)?;
        let output = button("hifispeaker.fill", OUTPUT_GLYPH_PT, tabbar)?;
        output.label.set_color(label(Label::Primary))?;

        let root = container(c, content)?;
        root.SetOpacity(0.0)?;
        root.SetIsVisible(false)?;
        let (back, brush) = solid(c, &root, rgba(look::picker_sheet(false)))?;
        let clip = round_clip(c, &back, (1.0, 1.0), picker::SHEET_RADIUS)?;
        let caption = TextSurface::new(r, CAPTION)?;
        add(&root, caption.visual())?;
        caption.set_frame(picker::TITLE)?;
        // Under the rows: the hover highlight.
        let (highlight, highlight_brush) = solid(c, &root, (1.0, 1.0, 1.0, 0.0))?;
        let highlight_clip = round_clip(c, &highlight, (1.0, 1.0), picker::ROW_RADIUS)?;
        highlight.SetIsVisible(false)?;
        // The segmented control (mixer on), drawn like the tab row.
        let track = picker::segments();
        let (segments, _) = solid(c, &root, (1.0, 1.0, 1.0, tab_track::FILL_WHITE as f32))?;
        segments.SetOffset(Vector3 { X: track.x, Y: track.y, Z: 0.0 })?;
        segments.SetSize(Vector2 { X: track.w, Y: track.h })?;
        round_clip(c, &segments, (track.w, track.h), picker::SEG_RADIUS)?;
        let first_seg = picker::view_tab(PickerView::Outputs);
        let (segment, _) = solid(c, &root, (1.0, 1.0, 1.0, tab_track::CAPSULE_WHITE as f32))?;
        segment.SetOffset(Vector3 { X: first_seg.x, Y: first_seg.y, Z: 0.0 })?;
        segment.SetSize(Vector2 { X: first_seg.w, Y: first_seg.h })?;
        round_clip(c, &segment, (first_seg.w, first_seg.h), picker::segment_radius())?;
        let seg_label = |view: PickerView| -> Result<TextSurface> {
            let style = TextStyle::text(picker::SEG_LABEL_PT, Weight::Medium, Label::Primary.alpha() as f32).align(HAlign::Center);
            let t = TextSurface::new(r, style)?;
            add(&root, t.visual())?;
            let s = picker::view_tab(view);
            // The label's line box centred on its segment.
            t.set_frame(Rect::new(s.x, s.y + (s.h - SEG_LINE) / 2.0, s.w, SEG_LINE))?;
            t.visual().SetIsVisible(false)?;
            Ok(t)
        };
        let segment_labels = [seg_label(PickerView::Outputs)?, seg_label(PickerView::Apps)?];
        for v in [&segments, &segment] {
            v.SetIsVisible(false)?;
        }
        let tones = look::picker_tones(false);
        let mut rows = Vec::with_capacity(SLOTS);
        for i in 0..SLOTS {
            let row = picker::row(PickerView::Outputs, i);
            let name = TextSurface::new(r, row_name())?;
            let button = Button::new(c, &root, name)?;
            let well_r = picker::well(row);
            let (well, well_brush) = solid(c, &button.root, (1.0, 1.0, 1.0, tones.well as f32))?;
            well.SetOffset(Vector3 { X: well_r.x, Y: well_r.y, Z: 0.0 })?;
            well.SetSize(Vector2 { X: well_r.w, Y: well_r.h })?;
            round_clip(c, &well, (well_r.w, well_r.h), well_r.w / 2.0)?;
            let icon = TextSurface::new(r, TextStyle::icon(picker::GLYPH_PT, label(Label::Primary)))?;
            add(&button.root, icon.visual())?;
            icon.set_frame(well_r)?;
            let detail = TextSurface::new(r, row_detail())?;
            add(&button.root, detail.visual())?;
            button.set_frame(picker::device_parts(row, true).name)?;
            // The press scales the whole row about its centre.
            button.root.SetCenterPoint(Vector3 { X: row.x + row.w / 2.0, Y: row.y + row.h / 2.0, Z: 0.0 })?;
            button.root.SetIsVisible(false)?;
            rows.push(Row { button, well_brush, icon, detail });
        }
        let volume = {
            let root = container(c, &root)?;
            let v = picker::volume_parts();
            let glyph = TextSurface::new(r, TextStyle::icon(picker::GLYPH_PT, label(Label::Primary)))?;
            add(&root, glyph.visual())?;
            glyph.set_frame(v.glyph)?;
            let slider = Slider::build(c, &root, v.track)?;
            // Rex's touch: the level in tabular digits, muted.
            let value = TextSurface::new(r, TextStyle::mono(picker::DETAIL_PT, Label::Secondary.alpha() as f32).align(HAlign::Right))?;
            add(&root, value.visual())?;
            value.set_frame(v.value)?;
            root.SetIsVisible(false)?;
            Volume { root, glyph, slider, value }
        };
        let (divider, divider_brush) = solid(c, &root, (1.0, 1.0, 1.0, tones.divider as f32))?;
        divider.SetIsVisible(false)?;
        let footer = Button::new(c, &root, TextSurface::new(r, TextStyle::text(picker::NAME_PT, Weight::Regular, Label::Secondary.alpha() as f32))?)?;
        footer.root.SetIsVisible(false)?;
        let mut mix = Vec::with_capacity(SLOTS);
        for i in 0..SLOTS {
            mix.push(mix_row(r, &root, layout::mixer::row(i))?);
        }
        let note = TextSurface::new(r, row_name())?;
        add(&root, note.visual())?;
        let first = layout::mixer::row(0);
        let x = picker::text_x(first);
        note.set_frame(Rect::new(x, first.y + (first.h - 16.0) / 2.0, first.right() - picker::ROW_PAD - x, 16.0))?;
        note.visual().SetIsVisible(false)?;
        let sheet = Sheet {
            root,
            brush,
            clip,
            back,
            caption,
            highlight,
            highlight_brush,
            highlight_clip,
            segments,
            segment,
            segment_labels,
            rows,
            volume,
            divider,
            divider_brush,
            footer,
            mix,
            note,
        };
        Ok(MediaExtras {
            shuffle,
            repeat,
            output,
            sheet,
            media: media.clone(),
            open: Cell::new(false),
            first: Cell::new(0),
            view: Cell::new(PickerView::Outputs),
            hover: Cell::new(None),
            segment_at: Cell::new(None),
            drag: RefCell::new(None),
            volume_drag: Cell::new(None),
            icons: RefCell::new(HashMap::new()),
        })
    }

    /// What the sheet lists (Outputs whenever the mixer is off).
    pub(super) fn view(&self, d: &Display) -> PickerView {
        if d.mixer.is_some() {
            self.view.get()
        } else {
            PickerView::Outputs
        }
    }

    /// Show `view`'s list (from the top); whether it changed.
    pub(super) fn set_view(&self, view: PickerView) -> bool {
        if self.view.replace(view) == view {
            return false;
        }
        self.first.set(0);
        self.hover.set(None);
        self.volume_drag.set(None);
        true
    }

    /// The raised segment onto `view`'s half (springing with `anim`, as the
    /// tab capsule; `None` jumps).
    pub(super) fn place_segment(&self, view: PickerView, anim: Option<&Natural>) -> Result<()> {
        frame(&self.sheet.segment, picker::view_tab(view), 1.0, anim)?;
        self.segment_at.set(Some(view));
        Ok(())
    }

    /// The pointer moved to `p` (pages-rect DIPs; `None`: it left): the part
    /// under it gets its hover look. Whether that changed.
    pub(super) fn hover_at(&self, p: Option<(f32, f32)>, d: &Display, page_h: f32) -> bool {
        let next = p.filter(|_| self.open.get()).and_then(|p| {
            let view = self.view(d);
            let shown = picker::visible(view, self.rows(d), self.first.get(), page_h);
            picker::hover_at(view, shown.len(), p)
        });
        self.hover.replace(next) != next
    }

    /// The open sheet's view and rows (`PageState::picker`): the page fits it.
    pub(super) fn picker_rows(&self, d: &Display) -> Option<(PickerView, usize)> {
        self.open.get().then(|| (self.view(d), self.rows(d)))
    }

    /// The output volume slider held at `level` (`None`: let go).
    pub(super) fn set_volume_drag(&self, level: Option<f32>) {
        self.volume_drag.set(level);
    }

    pub(super) fn volume_drag(&self) -> Option<f32> {
        self.volume_drag.get()
    }

    /// A slider drag at `level` of app `key`, or its end (`None`).
    pub(super) fn set_drag(&self, drag: Option<(String, f32)>) {
        *self.drag.borrow_mut() = drag;
    }

    pub(super) fn drag(&self) -> Option<(String, f32)> {
        self.drag.borrow().clone()
    }

    /// Rows listed in the current view.
    pub(super) fn rows(&self, d: &Display) -> usize {
        match self.view(d) {
            PickerView::Outputs => d.outputs.len(),
            PickerView::Apps => d.mixer.as_ref().map_or(0, |m| m.apps.len()),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.get()
    }

    /// What the media page's hit test sees.
    pub(super) fn chrome(&self, d: &Display, page_h: f32) -> MediaChrome {
        let output = has_outputs(d);
        MediaChrome {
            shuffle: d.has_media && d.shuffle.is_some(),
            repeat: d.has_media && d.repeat.is_some(),
            output,
            picker: (output && self.open.get()).then(|| PickerState {
                rows: self.rows(d),
                first: self.first.get(),
                page_h,
                view: self.view(d),
                apps: d.mixer.is_some(),
            }),
            dev_tab: false,
        }
    }

    /// Fixed frames (relative to their parents), and the sheet on `pages`
    /// (island DIPs) for a media page `page_h` tall.
    pub(super) fn layout(&self, pages: Rect, page_h: f32, scale: f32, anim: Option<&Natural>) -> Result<()> {
        self.shuffle.set_frame(media::SHUFFLE)?;
        self.repeat.set_frame(media::REPEAT)?;
        self.output.set_frame(output_rect())?;
        frame(&self.sheet.root, pages, scale, anim)?;
        let s = picker::sheet(page_h);
        self.sheet.back.SetOffset(Vector3 { X: s.x, Y: s.y, Z: 0.0 })?;
        self.sheet.back.SetSize(Vector2 { X: s.w, Y: s.h })?;
        set_round(&self.sheet.clip, (s.w, s.h), picker::SHEET_RADIUS)
    }

    /// Shuffle / repeat state and tint, the output button, the picker rows.
    pub(super) fn render(&self, c: &Compositor, d: &Display, lang: dyn_settings::Language, page_h: f32, hc: bool) -> Result<()> {
        if !has_outputs(d) {
            // Media ended (or no device left): nothing to pick from.
            self.set_open(c, false, true)?;
        }
        let tint = |on: bool| contrast_tint(rgba(look::toggle_tint(d.accent, on)), hc);
        let shuffle = d.shuffle.filter(|_| d.has_media);
        self.shuffle.root.SetIsVisible(shuffle.is_some())?;
        if let Some(on) = shuffle {
            self.shuffle.label.set_color(tint(on))?;
            self.shuffle.set_on(c, on)?;
        }
        let repeat = d.repeat.filter(|_| d.has_media);
        self.repeat.root.SetIsVisible(repeat.is_some())?;
        if let Some(m) = repeat {
            self.repeat.label.set_text(&glyph_str(m.symbol()))?;
            self.repeat.label.set_color(tint(m.is_on()))?;
            self.repeat.set_on(c, m.is_on())?;
        }
        let outputs = has_outputs(d);
        self.output.root.SetIsVisible(outputs)?;
        let current = d.outputs.iter().find(|o| o.selected).map_or("hifispeaker.fill", |o| o.symbol);
        self.output.label.set_text(&glyph_str(current))?;
        // The header glyph keeps its colour while the picker is open (the
        // sheet says it is; the accent marks state, not "open").
        self.output.label.set_color(contrast_tint(label(Label::Primary), hc))?;

        let sheet = &self.sheet;
        sheet.brush.SetColor(color(rgba(look::picker_sheet(hc))))?;
        sheet.caption.set_text(dyn_settings::i18n::t_in(lang, "island.output"))?;
        let view = self.view(d);
        // Mixer off: the "Output" eyebrow. On: the Output / Apps segments,
        // sentence case, the shown one Primary on the raised segment.
        let mixer_on = d.mixer.is_some();
        sheet.caption.visual().SetIsVisible(!mixer_on)?;
        sheet.caption.set_color(CAPTION.color)?;
        for v in [&sheet.segments, &sheet.segment] {
            v.SetIsVisible(mixer_on)?;
        }
        let segs = [(PickerView::Outputs, "island.output"), (PickerView::Apps, "island.apps")];
        for (t, (v, key)) in sheet.segment_labels.iter().zip(segs) {
            t.visual().SetIsVisible(mixer_on)?;
            if mixer_on {
                t.set_text(dyn_settings::i18n::t_in(lang, key))?;
                t.set_color(contrast_tint(label(if v == view { Label::Primary } else { Label::Secondary }), hc))?;
            }
        }
        if mixer_on && self.segment_at.get() != Some(view) {
            self.place_segment(view, None)?;
        }
        let shown = picker::visible(view, self.rows(d), self.first.get(), page_h);
        self.first.set(shown.start);
        let devices = view == PickerView::Outputs;
        let tones = look::picker_tones(hc);
        let hover = self.hover.get();

        // The soft rounded rect behind the hovered row or footer.
        let lit = hover.and_then(|h| picker::hover_rect(view, shown.len(), h)).filter(|_| devices);
        sheet.highlight.SetIsVisible(lit.is_some())?;
        if let Some(h) = lit {
            sheet.highlight.SetOffset(Vector3 { X: h.x, Y: h.y, Z: 0.0 })?;
            sheet.highlight.SetSize(Vector2 { X: h.w, Y: h.h })?;
            set_round(&sheet.highlight_clip, (h.w, h.h), picker::ROW_RADIUS)?;
            sheet.highlight_brush.SetColor(color((1.0, 1.0, 1.0, tones.hover as f32)))?;
        }

        // The volume row: the level being dragged, else the system's.
        sheet.volume.root.SetIsVisible(devices)?;
        if devices {
            let (level, muted) = match (self.volume_drag.get(), d.volume) {
                (Some(l), _) => (l, false),
                (None, Some((l, m))) => (l, m),
                (None, None) => (0.0, false),
            };
            let level = if muted { 0.0 } else { level };
            let grow = hover == Some(Hover::Volume) || self.volume_drag.get().is_some();
            sheet.volume.slider.place(picker::slider_track(picker::volume_parts().track, grow))?;
            sheet.volume.slider.show(level, muted, hc)?;
            let glyph = if level <= 0.0 { "speaker.slash.fill" } else if level < 0.5 { "speaker.wave.1.fill" } else { "speaker.wave.2.fill" };
            sheet.volume.glyph.set_text(&glyph_str(glyph))?;
            sheet.volume.glyph.set_color(contrast_tint(rgba(look::mixer_speaker(muted)), hc))?;
            sheet.volume.value.set_text(&format!("{}%", dyn_core::mixer::percent(level)))?;
        }

        let accent = accent_fill(d.accent);
        let rows: Vec<Option<&OutputRow>> =
            (0..SLOTS).map(|slot| d.outputs.get(shown.start + slot).filter(|_| devices && shown.start + slot < shown.end)).collect();
        for (slot, (row, item)) in sheet.rows.iter().zip(rows).enumerate() {
            row.button.root.SetIsVisible(item.is_some())?;
            let Some(o) = item else { continue };
            // The filled well is the state (Control Center's): the accent
            // with a white glyph on the default output, a quiet grey well
            // with a Primary glyph on the others.
            row.well_brush.SetColor(color(if o.selected { accent } else { (1.0, 1.0, 1.0, tones.well as f32) }))?;
            row.icon.set_text(&glyph_str(o.symbol))?;
            row.icon.set_color(if o.selected { (1.0, 1.0, 1.0, 1.0) } else { contrast_tint(label(Label::Primary), hc) })?;
            let detail = o.detail(|k| dyn_settings::i18n::t_in(lang, k).to_owned());
            let parts = picker::device_parts(picker::row(PickerView::Outputs, slot), detail.is_some());
            row.button.label.set_frame(parts.name)?;
            // The device's own name ("Wuzhi Audio"), not the endpoint's "Speakers (…)".
            let bluetooth = o.kind == dyn_core::AudioDeviceKind::Bluetooth;
            row.button.label.set_text(&dyn_win_system::classify::output_display_name(&o.name, bluetooth))?;
            row.detail.visual().SetIsVisible(detail.is_some())?;
            row.detail.set_frame(parts.detail)?;
            row.detail.set_text(detail.as_deref().unwrap_or(""))?;
            row.detail.set_color(contrast_tint(label(Label::Secondary), hc))?;
        }

        // The footer: a hairline, then "Sound settings" (Outputs only).
        let footer = picker::footer(view, shown.len()).filter(|_| devices);
        sheet.footer.root.SetIsVisible(footer.is_some())?;
        sheet.divider.SetIsVisible(footer.is_some())?;
        if let (Some(f), Some(line)) = (footer, picker::divider(view, shown.len())) {
            sheet.divider.SetOffset(Vector3 { X: line.x, Y: line.y, Z: 0.0 })?;
            sheet.divider.SetSize(Vector2 { X: line.w, Y: line.h })?;
            sheet.divider_brush.SetColor(color((1.0, 1.0, 1.0, tones.divider as f32)))?;
            sheet.footer.set_frame(picker::footer_label(f))?;
            sheet.footer.root.SetCenterPoint(Vector3 { X: f.x + f.w / 2.0, Y: f.y + f.h / 2.0, Z: 0.0 })?;
            sheet.footer.label.set_text(dyn_settings::i18n::t_in(lang, "island.sound_settings"))?;
            let on = hover == Some(Hover::Footer);
            sheet.footer.label.set_color(contrast_tint(label(if on { Label::Primary } else { Label::Secondary }), hc))?;
        }
        let apps: &[MixerApp] = match (&d.mixer, view) {
            (Some(m), PickerView::Apps) => &m.apps,
            _ => &[],
        };
        for (slot, row) in sheet.mix.iter().enumerate() {
            let i = shown.start + slot;
            let app = apps.get(i).filter(|_| i < shown.end);
            row.root.SetIsVisible(app.is_some())?;
            let Some(a) = app else { continue };
            let (level, dragging) = match &*self.drag.borrow() {
                Some((key, l)) if *key == a.key => (*l, true),
                _ => (a.level, false),
            };
            let grow = dragging || hover == Some(Hover::Mix(slot));
            row.slider.place(mixer::track(&mixer::row_parts(mixer::row(slot)), grow))?;
            row.well_brush.SetColor(color((1.0, 1.0, 1.0, tones.well as f32)))?;
            self.render_mix_row(row, a, level, hc)?;
        }
        let note = match (&d.mixer, view) {
            (Some(MixerState { blocked: true, .. }), PickerView::Apps) => Some("island.mixer.blocked"),
            (Some(m), PickerView::Apps) if m.apps.is_empty() => Some("island.mixer.empty"),
            _ => None,
        };
        sheet.note.visual().SetIsVisible(note.is_some())?;
        if let Some(key) = note {
            sheet.note.set_text(dyn_settings::i18n::t_in(lang, key))?;
            sheet.note.set_color(contrast_tint(label(Label::Secondary), hc))?;
        }
        Ok(())
    }

    fn render_mix_row(&self, row: &MixRow, a: &MixerApp, level: f32, hc: bool) -> Result<()> {
        row.name.set_text(&a.name)?;
        let png = a.path.as_ref().and_then(|p| {
            self.icons
                .borrow_mut()
                .entry(p.clone())
                .or_insert_with(|| crate::pages::app_icon_png(std::path::Path::new(p), 64))
                .clone()
        });
        let shown = row.icon.set(png)?;
        row.fallback.visual().SetIsVisible(!shown)?;
        row.slider.show(level, a.muted, hc)?;
        let symbol = if a.muted { "speaker.slash.fill" } else { "speaker.wave.2.fill" };
        row.mute.label.set_text(&glyph_str(symbol))?;
        row.mute.label.set_color(contrast_tint(rgba(look::mixer_speaker(a.muted)), hc))?;
        Ok(())
    }

    /// Open or close the picker (fading); closing also resets the scroll.
    /// Returns whether it changed.
    pub(super) fn set_open(&self, c: &Compositor, open: bool, animate: bool) -> Result<bool> {
        if self.open.replace(open) == open {
            return Ok(false);
        }
        let root = &self.sheet.root;
        // The sheet and the media page cross-fade like two pages.
        *self.drag.borrow_mut() = None;
        self.volume_drag.set(None);
        self.hover.set(None);
        if open {
            self.first.set(0);
            root.SetIsVisible(true)?;
            fade(c, root, 1.0, timing::PAGE_IN, 0.0, animate)?;
            fade(c, &self.media, 0.0, timing::PAGE_OUT, 0.0, animate)?;
        } else {
            fade(c, root, 0.0, timing::PAGE_OUT, 0.0, animate)?;
            fade(c, &self.media, 1.0, timing::PAGE_IN, 0.0, animate)?;
        }
        Ok(true)
    }

    /// Scroll the device list by `steps` rows (+ = down the list). Returns
    /// whether it moved.
    pub(super) fn scroll(&self, steps: i32, d: &Display, page_h: f32) -> bool {
        let want = (self.first.get() as i64 + i64::from(steps)).max(0) as usize;
        let next = picker::clamp_first(self.view(d), want, self.rows(d), page_h);
        let moved = self.first.replace(next) != next;
        if moved {
            // Another row is under the pointer now; the next move says which.
            self.hover.set(None);
        }
        moved
    }

    /// The button drawn pressed for `control`, if it is one of these.
    pub(super) fn button(&self, control: layout::Control) -> Option<&Button> {
        use layout::Control;
        Some(match control {
            Control::Shuffle => &self.shuffle,
            Control::Repeat => &self.repeat,
            Control::Output => &self.output,
            Control::Device(i) => {
                let slot = i.checked_sub(self.first.get())?;
                &self.sheet.rows.get(slot)?.button
            }
            Control::MixerMute(i) => {
                let slot = i.checked_sub(self.first.get())?;
                &self.sheet.mix.get(slot)?.mute
            }
            Control::SoundSettings => &self.sheet.footer,
            _ => return None,
        })
    }

    /// The output glyph's hover-reveal opacity (the gear's).
    pub(super) fn reveal(&self, c: &Compositor, opacity: f32, duration: f64, animate: bool) -> Result<()> {
        fade(c, self.output.label.visual(), opacity, duration, 0.0, animate)
    }
}

/// The widgets of one Apps-view row in rect `row` (pages coordinates).
fn mix_row(r: &Renderer, parent: &ContainerVisual, row: Rect) -> Result<MixRow> {
    let c = r.compositor();
    let root = container(c, parent)?;
    root.SetIsVisible(false)?;
    let parts = mixer::row_parts(row);
    // The app's icon sits in the same round well as a device glyph.
    let well = parts.icon;
    let (well_v, well_brush) = solid(c, &root, (1.0, 1.0, 1.0, look::picker_tones(false).well as f32))?;
    well_v.SetOffset(Vector3 { X: well.x, Y: well.y, Z: 0.0 })?;
    well_v.SetSize(Vector2 { X: well.w, Y: well.h })?;
    round_clip(c, &well_v, (well.w, well.h), well.w / 2.0)?;
    let icon = ImageSurface::new(r)?;
    add(&root, icon.visual())?;
    icon.set_frame(mix_icon(well), 3.0)?;
    let fallback = TextSurface::new(r, TextStyle::icon(picker::GLYPH_PT, label(Label::Secondary)))?;
    add(&root, fallback.visual())?;
    fallback.set_frame(parts.icon)?;
    fallback.set_text(&glyph_str("music.note"))?;
    let name = TextSurface::new(r, row_name())?;
    add(&root, name.visual())?;
    name.set_frame(parts.name)?;
    // The slider: the progress bar's track and fill.
    let slider = Slider::build(c, &root, parts.track)?;
    let label_t = TextSurface::new(r, TextStyle::icon(picker::GLYPH_PT, label(Label::Secondary)))?;
    let mute = Button::glyph(c, &root, label_t, picker::GLYPH_PT, None)?;
    mute.set_frame(parts.mute)?;
    Ok(MixRow { root, well_brush, icon, fallback, name, slider, mute })
}

/// The app icon inside its well: 16 of the well's 26, centred.
fn mix_icon(well: Rect) -> Rect {
    let s = (well.w * MIX_ICON_SHARE).round();
    Rect::new(well.x + (well.w - s) / 2.0, well.y + (well.h - s) / 2.0, s, s)
}

/// Share of the well the app icon fills.
const MIX_ICON_SHARE: f32 = 0.62;

/// Below this HSL saturation the system accent is a grey (Windows' "dark
/// grey" accents) and would not mark the current output: the app's accent
/// (or the default blue) takes its place.
const MIN_ACCENT_SATURATION: f64 = 0.25;

fn saturation((r, g, b): (f64, f64, f64)) -> f64 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max - min < 1e-9 {
        0.0
    } else if l > 0.5 {
        (max - min) / (2.0 - max - min)
    } else {
        (max - min) / (max + min)
    }
}

/// The accent the current output's well takes: the system's, unless it is a
/// grey; then the app's (`Display::accent`), then the default blue.
fn well_accent(system: Option<(f64, f64, f64)>, app: Option<(f64, f64, f64)>) -> (f64, f64, f64) {
    let colourful = |c: &(f64, f64, f64)| saturation(*c) >= MIN_ACCENT_SATURATION;
    system.filter(colourful).or(app.filter(colourful)).unwrap_or(dyn_style::agent::DEFAULT_ACCENT)
}

/// The default output's well: the system accent (`UISettings`; a grey one
/// gives way to the app's accent, see [`well_accent`]), darkened if needed so
/// the white glyph reads (`dyn_style::agent::on_accent`), as the ask card's
/// Allow.
fn accent_fill(app: Option<(f64, f64, f64)>) -> Rgba {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let system = UISettings::new()
        .and_then(|s| s.GetColorValue(UIColorType::Accent))
        .map(|c| (f64::from(c.R) / 255.0, f64::from(c.G) / 255.0, f64::from(c.B) / 255.0))
        .ok();
    let (r, g, b) = dyn_style::agent::on_accent(well_accent(system, app));
    (r as f32, g as f32, b as f32, 1.0)
}

/// The output button shows while media plays and there is a device to list.
pub(super) fn has_outputs(d: &Display) -> bool {
    d.has_media && !d.outputs.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(outputs: usize) -> Display {
        let row = |i: usize| OutputRow { id: i as u32, name: format!("D{i}"), symbol: "display", selected: i == 0, ..Default::default() };
        Display { has_media: true, outputs: (0..outputs).map(row).collect(), ..Default::default() }
    }

    #[test]
    fn output_button_needs_media_and_a_device() {
        assert!(has_outputs(&display(1)));
        assert!(!has_outputs(&display(0)));
        assert!(!has_outputs(&Display { has_media: false, ..display(2) }));
    }

    #[test]
    fn a_grey_system_accent_gives_way_to_the_apps() {
        let grey = (0x4C as f64 / 255.0, 0x4A as f64 / 255.0, 0x48 as f64 / 255.0);
        let blue = (0.0, 0.47, 0.83);
        let pink = (0.98, 0.45, 0.62);
        assert_eq!(well_accent(Some(blue), Some(pink)), blue, "a real system accent wins");
        assert_eq!(well_accent(Some(grey), Some(pink)), pink);
        assert_eq!(well_accent(Some(grey), None), dyn_style::agent::DEFAULT_ACCENT);
        assert_eq!(well_accent(Some(grey), Some((0.5, 0.5, 0.5))), dyn_style::agent::DEFAULT_ACCENT, "graphite too");
        assert_eq!(well_accent(None, None), dyn_style::agent::DEFAULT_ACCENT);
        assert!(saturation(grey) < 0.05);
        assert!(saturation(blue) > 0.9);
    }

    #[test]
    fn the_app_icon_is_centred_in_its_well() {
        let well = Rect::new(22.0, 10.0, 26.0, 26.0);
        let i = mix_icon(well);
        assert_eq!((i.w, i.h), (16.0, 16.0));
        assert_eq!((i.x + i.w / 2.0, i.y + i.h / 2.0), (35.0, 23.0));
    }

    #[test]
    fn slots_cover_the_tallest_list() {
        for view in [PickerView::Outputs, PickerView::Apps] {
            let h = picker::content_height(view, usize::MAX);
            assert!(SLOTS >= picker::max_rows(view, h.max(layout::page_heights::MEDIA_TRANSLATION)), "{view:?}");
        }
    }
}
