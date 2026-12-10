//! The expanded media page's optional controls: shuffle / repeat beside the
//! transport (shown only when the player supports them), the audio output
//! button in the tab row and the output picker it opens — a sheet over the
//! media page listing the output devices (glyph, name, checkmark on the
//! default; the selected one sets the default output).
//!
//! A child of [`crate::island`], so it builds from the island's own visual
//! helpers. The island hooks it in at its build, layout, render, press,
//! page / mode change and hover-reveal points.

use super::*;
use crate::render::Weight;
use dyn_core::OutputRow;
use dyn_style::layout::{output_rect, picker, MediaChrome, PickerState, PickerView, OUTPUT_GLYPH_PT};

/// Row slots built once: enough for the tallest media page.
const SLOTS: usize = 8;

/// Picker caption ("OUTPUT"): the media page's caps eyebrow.
const CAPTION: TextStyle = token(TextRole::Source);

fn row_name(selected: bool) -> TextStyle {
    TextStyle::text(13.0, if selected { Weight::Semibold } else { Weight::Regular }, Label::Primary.alpha() as f32)
}

struct Row {
    button: Button,
    /// Neutral capsule behind the selected row.
    capsule: SpriteVisual,
    icon: TextSurface,
    check: TextSurface,
}

struct Sheet {
    /// Positioned on the pages rect, above the shared artwork / title.
    root: ContainerVisual,
    brush: CompositionColorBrush,
    clip: CompositionRoundedRectangleGeometry,
    back: SpriteVisual,
    caption: TextSurface,
    rows: Vec<Row>,
}

pub(super) struct MediaExtras {
    shuffle: Button,
    repeat: Button,
    output: Button,
    sheet: Sheet,
    /// The media page (faded out under the open sheet).
    media: ContainerVisual,
    open: Cell<bool>,
    /// First device shown (the list scrolls with the wheel).
    first: Cell<usize>,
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
        let mut rows = Vec::with_capacity(SLOTS);
        for i in 0..SLOTS {
            let name = TextSurface::new(r, row_name(false))?;
            let button = Button::new(c, &root, name)?;
            let (capsule, _) = solid(c, &button.root, (1.0, 1.0, 1.0, look::TAB_CAPSULE_WHITE as f32))?;
            // Below the name.
            button.root.Children()?.Remove(&capsule)?;
            button.root.Children()?.InsertAtBottom(&capsule)?;
            let row = picker::row(i);
            let (icon_r, name_r, check_r) = picker::row_parts(row);
            capsule.SetOffset(Vector3 { X: row.x, Y: row.y, Z: 0.0 })?;
            capsule.SetSize(Vector2 { X: row.w, Y: row.h })?;
            round_clip(c, &capsule, (row.w, row.h), picker::ROW_RADIUS)?;
            let icon = TextSurface::new(r, TextStyle::icon(picker::GLYPH_PT, label(Label::Secondary)))?;
            add(&button.root, icon.visual())?;
            icon.set_frame(icon_r)?;
            let check = TextSurface::new(r, TextStyle::icon(picker::GLYPH_PT, label(Label::Primary)))?;
            add(&button.root, check.visual())?;
            check.set_frame(check_r)?;
            button.set_frame(name_r)?;
            // The press scales the whole row about its centre.
            button.root.SetCenterPoint(Vector3 { X: row.x + row.w / 2.0, Y: row.y + row.h / 2.0, Z: 0.0 })?;
            button.root.SetIsVisible(false)?;
            rows.push(Row { button, capsule, icon, check });
        }
        let sheet = Sheet { root, brush, clip, back, caption, rows };
        Ok(MediaExtras { shuffle, repeat, output, sheet, media: media.clone(), open: Cell::new(false), first: Cell::new(0) })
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
            picker: (output && self.open.get()).then(|| PickerState { rows: d.outputs.len(), first: self.first.get(), page_h, view: PickerView::Outputs, apps: false }),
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
        }
        let repeat = d.repeat.filter(|_| d.has_media);
        self.repeat.root.SetIsVisible(repeat.is_some())?;
        if let Some(m) = repeat {
            self.repeat.label.set_text(&glyph_str(m.symbol()))?;
            self.repeat.label.set_color(tint(m.is_on()))?;
        }
        let outputs = has_outputs(d);
        self.output.root.SetIsVisible(outputs)?;
        let current = d.outputs.iter().find(|o| o.selected).map_or("hifispeaker.fill", |o| o.symbol);
        self.output.label.set_text(&glyph_str(current))?;
        self.output.label.set_color(if self.open.get() { tint(true) } else { contrast_tint(label(Label::Primary), hc) })?;

        let sheet = &self.sheet;
        sheet.brush.SetColor(color(rgba(look::picker_sheet(hc))))?;
        sheet.caption.set_text(dyn_settings::i18n::t_in(lang, "island.output"))?;
        let shown = picker::visible(d.outputs.len(), self.first.get(), page_h);
        self.first.set(shown.start);
        let rows: Vec<Option<&OutputRow>> = (0..SLOTS).map(|slot| d.outputs.get(shown.start + slot).filter(|_| shown.start + slot < shown.end)).collect();
        for (row, item) in sheet.rows.iter().zip(rows) {
            row.button.root.SetIsVisible(item.is_some())?;
            let Some(o) = item else { continue };
            row.button.label.set_style(row_name(o.selected))?;
            row.button.label.set_text(&o.name)?;
            row.icon.set_text(&glyph_str(o.symbol))?;
            row.icon.set_color(tint(o.selected))?;
            row.check.set_text(if o.selected { glyph_str("checkmark") } else { String::new() }.as_str())?;
            row.check.set_color(tint(true))?;
            row.capsule.SetIsVisible(o.selected)?;
        }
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
    pub(super) fn scroll(&self, steps: i32, rows: usize, page_h: f32) -> bool {
        let want = (self.first.get() as i64 + i64::from(steps)).max(0) as usize;
        let next = picker::clamp_first(want, rows, page_h);
        self.first.replace(next) != next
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
            _ => return None,
        })
    }

    /// The output glyph's hover-reveal opacity (the gear's).
    pub(super) fn reveal(&self, c: &Compositor, opacity: f32, duration: f64, animate: bool) -> Result<()> {
        fade(c, self.output.label.visual(), opacity, duration, 0.0, animate)
    }
}

/// The output button shows while media plays and there is a device to list.
fn has_outputs(d: &Display) -> bool {
    d.has_media && !d.outputs.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(outputs: usize) -> Display {
        let row = |i: usize| OutputRow { id: i as u32, name: format!("D{i}"), symbol: "tv", selected: i == 0 };
        Display { has_media: true, outputs: (0..outputs).map(row).collect(), ..Default::default() }
    }

    #[test]
    fn output_button_needs_media_and_a_device() {
        assert!(has_outputs(&display(1)));
        assert!(!has_outputs(&display(0)));
        assert!(!has_outputs(&Display { has_media: false, ..display(2) }));
    }

    #[test]
    fn slots_cover_the_tallest_page() {
        assert!(SLOTS >= picker::max_rows(layout::page_heights::MEDIA_TRANSLATION));
    }
}
