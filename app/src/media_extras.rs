//! The expanded media page's optional controls (as on Windows): shuffle /
//! repeat beside the transport (shown only when the player supports them),
//! the audio output button in the tab row and the output picker it opens — a
//! sheet over the media page listing the output devices (glyph, name,
//! checkmark on the default; a click sets the default output).
//!
//! A child of [`crate::island`], so it builds from the island's own view
//! helpers. The island hooks it in at its build, layout, render, page / mode
//! change and secondary-style points.

use super::*;
use dyn_core::OutputRow;
use dyn_style::layout::{output_rect, picker, Rect as TokRect, OUTPUT_GLYPH_PT};
use dyn_style::look;

/// Row slots built once: enough for the tallest media page.
const SLOTS: usize = 8;

const MODE_PT: CGFloat = tok_layout::media::MODE_GLYPH_PT as CGFloat;
const ROW_PT: CGFloat = picker::GLYPH_PT as CGFloat;

/// A pages-rect rect (top-left origin, tab row included) in the media
/// page's coordinates (`EXPANDED`, bottom-left origin).
fn on_page(r: TokRect) -> CGRect {
    flip(TokRect::new(r.x, r.y - tok_layout::TAB_ROW, r.w, r.h), crate::widgets::EXPANDED.height)
}

/// `r` inside `outer` (both pages-rect rects), in `outer`'s view coordinates.
fn inside(r: TokRect, outer: TokRect) -> CGRect {
    flip(TokRect::new(r.x - outer.x, r.y - outer.y, r.w, r.h), CGFloat::from(outer.h))
}

fn tint((r, g, b, a): (f64, f64, f64, f64)) -> Retained<NSColor> {
    color(r, g, b, a)
}

struct Row {
    root: Retained<NSView>,
    icon: Retained<NSImageView>,
    name: Retained<NSTextField>,
    check: Retained<NSImageView>,
}

pub(super) struct MediaExtras {
    shuffle: Retained<NSButton>,
    repeat: Retained<NSButton>,
    output: Retained<NSButton>,
    /// The picker: above everything on the media page.
    sheet: Retained<NSView>,
    caption: Retained<NSTextField>,
    rows: Vec<Row>,
    open: Cell<bool>,
    /// First device shown (the list scrolls with the wheel).
    first: Cell<usize>,
    /// Device ids of the shown slots (what a row click selects).
    slot_ids: RefCell<Vec<u32>>,
}

impl MediaExtras {
    /// Shuffle / repeat and the sheet on the media page `root`, the output
    /// button in `tabbar`; buttons send to `host`.
    pub(super) fn build(mtm: MainThreadMarker, host: &HostView, root: &NSView, tabbar: &NSView) -> MediaExtras {
        let shuffle = symbol_button(mtm, "shuffle", MODE_PT, host, sel!(actionShuffle:));
        let repeat = symbol_button(mtm, "repeat", MODE_PT, host, sel!(actionRepeat:));
        shuffle.setFrame(on_page_media(tok_layout::media::SHUFFLE));
        repeat.setFrame(on_page_media(tok_layout::media::REPEAT));
        let output = symbol_button(mtm, "hifispeaker.fill", CGFloat::from(OUTPUT_GLYPH_PT), host, sel!(actionOutput:));
        output.setFrame(flip(output_rect(), TAB_ROW));
        {
            use crate::accessibility::set_label;
            set_label(&shuffle, "Shuffle");
            set_label(&repeat, "Repeat");
            set_label(&output, "Audio output");
        }
        for b in [&shuffle, &repeat] {
            b.setHidden(true);
            root.addSubview(b);
        }
        output.setHidden(true);
        tabbar.addSubview(&output);

        let sheet = layer_view(mtm, NSRect::ZERO);
        {
            let l = layer(&sheet);
            let (r, g, b, a) = look::picker_sheet(false);
            l.setBackgroundColor(Some(&color(r, g, b, a).CGColor()));
            l.setCornerRadius(CGFloat::from(picker::SHEET_RADIUS));
            l.setCornerCurve(unsafe { kCACornerCurveContinuous });
        }
        sheet.setHidden(true);
        let caption = role_label(mtm, TextRole::Source);
        sheet.addSubview(&caption);
        let mut rows = Vec::with_capacity(SLOTS);
        for slot in 0..SLOTS {
            let row = layer_view(mtm, NSRect::ZERO);
            {
                let l = layer(&row);
                l.setCornerRadius(CGFloat::from(picker::ROW_RADIUS));
                l.setCornerCurve(unsafe { kCACornerCurveContinuous });
            }
            let icon = NSImageView::new(mtm);
            icon.setImageScaling(NSImageScaling::ScaleNone);
            let name = label(mtm, 13.0, unsafe { NSFontWeightRegular }, Label::Primary.alpha());
            let check = NSImageView::new(mtm);
            check.setImageScaling(NSImageScaling::ScaleNone);
            for v in [&*icon as &NSView, &name, &check] {
                crate::accessibility::set_decorative(v);
                row.addSubview(v);
            }
            // The whole row is one borderless, title-less button.
            // SAFETY: `host` lives as long as the panel and implements `actionDevice:`.
            let hit = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(host), Some(sel!(actionDevice:)), mtm) };
            hit.setBordered(false);
            hit.setTransparent(true);
            hit.setTag(slot as isize);
            hit.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
            row.addSubview(&hit);
            row.setHidden(true);
            sheet.addSubview(&row);
            rows.push(Row { root: row, icon, name, check });
        }
        root.addSubview(&sheet);
        MediaExtras {
            shuffle,
            repeat,
            output,
            sheet,
            caption,
            rows,
            open: Cell::new(false),
            first: Cell::new(0),
            slot_ids: RefCell::new(Vec::new()),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.get()
    }

    /// Frames for a media page `page_h` tall.
    pub(super) fn layout(&self, page_h: f32) {
        let s = picker::sheet(page_h);
        self.sheet.setFrame(on_page(s));
        self.caption.setFrame(inside(picker::TITLE, s));
        for (slot, row) in self.rows.iter().enumerate() {
            let r = picker::row(slot);
            row.root.setFrame(inside(r, s));
            let (icon, name, check) = picker::row_parts(r);
            row.icon.setFrame(inside(icon, r));
            row.name.setFrame(inside(name, r));
            row.check.setFrame(inside(check, r));
        }
    }

    /// Shuffle / repeat state and tint, the output button, the picker rows.
    pub(super) fn render(&self, d: &Display, page_h: f32) {
        let on = |b: bool| tint(look::toggle_tint(d.accent, b));
        let shuffle = d.shuffle.filter(|_| d.has_media);
        self.shuffle.setHidden(shuffle.is_none());
        if let Some(s) = shuffle {
            self.shuffle.setContentTintColor(Some(&on(s)));
        }
        let repeat = d.repeat.filter(|_| d.has_media);
        self.repeat.setHidden(repeat.is_none());
        if let Some(m) = repeat {
            if let Some(img) = symbol(m.symbol(), MODE_PT) {
                self.repeat.setImage(Some(&img));
            }
            self.repeat.setContentTintColor(Some(&on(m.is_on())));
        }
        let outputs = has_outputs(d);
        if !outputs {
            self.set_open(false);
        }
        self.output.setHidden(!outputs);
        let current = d.outputs.iter().find(|o| o.selected).map_or("hifispeaker.fill", |o| o.symbol);
        if let Some(img) = symbol(current, CGFloat::from(OUTPUT_GLYPH_PT)) {
            self.output.setImage(Some(&img));
        }
        if self.open.get() {
            self.output.setContentTintColor(Some(&on(true)));
        }

        let (r, g, b, a) = look::picker_sheet(crate::accessibility::increase_contrast());
        layer(&self.sheet).setBackgroundColor(Some(&color(r, g, b, a).CGColor()));
        set_role_text(&self.caption, TextRole::Source, crate::settings::t("island.output"));
        let shown = picker::visible(d.outputs.len(), self.first.get(), page_h);
        self.first.set(shown.start);
        let mut ids = Vec::new();
        for (slot, row) in self.rows.iter().enumerate() {
            let i = shown.start + slot;
            let item: Option<&OutputRow> = d.outputs.get(i).filter(|_| i < shown.end);
            row.root.setHidden(item.is_none());
            let Some(o) = item else { continue };
            ids.push(o.id);
            row.icon.setImage(symbol(o.symbol, ROW_PT).as_deref());
            row.icon.setContentTintColor(Some(&on(o.selected)));
            let weight = if o.selected { unsafe { NSFontWeightSemibold } } else { unsafe { NSFontWeightRegular } };
            row.name.setFont(Some(&NSFont::systemFontOfSize_weight(13.0, weight)));
            row.name.setStringValue(&NSString::from_str(&o.name));
            row.check.setImage(if o.selected { symbol("checkmark", ROW_PT) } else { None }.as_deref());
            row.check.setContentTintColor(Some(&on(true)));
            let capsule = if o.selected { color(1.0, 1.0, 1.0, look::TAB_CAPSULE_WHITE).CGColor() } else { color(0.0, 0.0, 0.0, 0.0).CGColor() };
            layer(&row.root).setBackgroundColor(Some(&capsule));
            row.root.setAccessibilityElement(true);
            row.root.setAccessibilityLabel(Some(&NSString::from_str(&o.name)));
        }
        *self.slot_ids.borrow_mut() = ids;
    }

    /// The output glyph's tint while the picker is closed (the gear's).
    pub(super) fn style_output(&self, alpha: f64) {
        if !self.open.get() {
            self.output.setContentTintColor(Some(&color(1.0, 1.0, 1.0, alpha)));
        }
    }

    /// Open (fading in) or close the picker; returns whether it changed.
    pub(super) fn set_open(&self, open: bool) -> bool {
        if self.open.replace(open) == open {
            return false;
        }
        if open {
            self.first.set(0);
            self.sheet.setHidden(false);
            motion::fade_from(&layer(&self.sheet), 0.0, 1.0, timing::PAGE_IN, 0.0);
        } else {
            // Hidden at once: its rows must not take clicks any more.
            self.sheet.setHidden(true);
        }
        true
    }

    /// Device id behind visible row `slot`.
    pub(super) fn device_at(&self, slot: usize) -> Option<u32> {
        self.slot_ids.borrow().get(slot).copied()
    }

    /// Scroll the list by `steps` rows (+ = down); whether it moved.
    pub(super) fn scroll(&self, steps: i32, rows: usize, page_h: f32) -> bool {
        let want = (self.first.get() as i64 + i64::from(steps)).max(0) as usize;
        let next = picker::clamp_first(want, rows, page_h);
        self.first.replace(next) != next
    }
}

/// A media-page rect (`tok_layout::media`, below the tab row) in the page's
/// coordinates.
fn on_page_media(r: TokRect) -> CGRect {
    flip(r, crate::widgets::EXPANDED.height)
}

/// The output button shows while media plays and there is a device to list.
fn has_outputs(d: &Display) -> bool {
    d.has_media && !d.outputs.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_rects_flip_below_the_tab_row() {
        // The page's top edge (just under the tab row) is the root's top.
        let r = on_page(TokRect::new(10.0, tok_layout::TAB_ROW, 20.0, 30.0));
        assert_eq!(r.origin.y + r.size.height, crate::widgets::EXPANDED.height);
        let outer = TokRect::new(5.0, 40.0, 100.0, 50.0);
        let c = inside(TokRect::new(15.0, 40.0, 10.0, 10.0), outer);
        assert_eq!((c.origin.x, c.origin.y), (10.0, 40.0));
    }

    #[test]
    fn slots_cover_the_tallest_page() {
        assert!(SLOTS >= picker::max_rows(tok_layout::EXPANDED.1 + tok_layout::LYRIC_ROW));
    }
}
