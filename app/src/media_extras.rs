//! The expanded media page's optional controls (as on Windows): shuffle /
//! repeat beside the transport (shown only when the player supports them),
//! the audio output button in the tab row and the output picker it opens — a
//! sheet over the media page listing the output devices (glyph, name,
//! checkmark on the default; a click sets the default output). With the
//! per-app mixer on (`media.per_app_volume`, macOS 14.4+) the sheet's title
//! row has two captions, Output and Apps; the Apps view lists one row per
//! app (its icon, name, a level slider drawn like the progress bar, a mute
//! toggle). The slider is dragged through the island's mouse events
//! ([`MediaExtras::slider_at`]).
//!
//! A child of [`crate::island`], so it builds from the island's own view
//! helpers. The island hooks it in at its build, layout, render, page / mode
//! change and secondary-style points.

use super::*;
use dyn_core::mixer::{MixerApp, MixerState};
use dyn_core::OutputRow;
use dyn_style::layout::{mixer, output_rect, picker, PickerView, Rect as TokRect, OUTPUT_GLYPH_PT};
use dyn_style::look;
use std::collections::HashMap;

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

/// One row of the Apps view.
struct MixRow {
    root: Retained<NSView>,
    icon: Retained<NSImageView>,
    name: Retained<NSTextField>,
    track: Retained<NSView>,
    fill: Retained<CALayer>,
    mute: Retained<NSButton>,
}

pub(super) struct MediaExtras {
    shuffle: Retained<NSButton>,
    repeat: Retained<NSButton>,
    output: Retained<NSButton>,
    /// The picker: above everything on the media page.
    sheet: Retained<NSView>,
    /// The media page's own views (faded out under the open sheet).
    content: Retained<NSView>,
    caption: Retained<NSTextField>,
    rows: Vec<Row>,
    /// While the mixer is on, the caption's place holds a two-segment
    /// control (as the tab row): the recessed track, the raised segment of
    /// the shown view, and the "Output" / "Apps" labels; the hits above
    /// them switch the view.
    segments: Retained<NSView>,
    segment: Retained<NSView>,
    segment_labels: [Retained<NSTextField>; 2],
    view_hits: [Retained<NSButton>; 2],
    mix: Vec<MixRow>,
    /// "No app is playing sound" / the permission hint, on the first row.
    note: Retained<NSTextField>,
    open: Cell<bool>,
    /// First row shown (the list scrolls with the wheel).
    first: Cell<usize>,
    /// Device ids of the shown slots (what a row click selects).
    slot_ids: RefCell<Vec<u32>>,
    view: Cell<PickerView>,
    /// A slider being dragged: (app key, level); the row holds it (by key:
    /// the list may reorder mid-drag).
    drag: RefCell<Option<(String, f32)>>,
    /// App icons by key (`None`: none found, the row shows a glyph).
    icons: RefCell<HashMap<String, Option<Retained<NSImage>>>>,
}

impl MediaExtras {
    /// Shuffle / repeat in the media page's `content`, the sheet on its
    /// `root` (above `content`), the output button in `tabbar`; buttons send
    /// to `host`.
    pub(super) fn build(mtm: MainThreadMarker, host: &HostView, root: &NSView, content: &NSView, tabbar: &NSView) -> MediaExtras {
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
            content.addSubview(b);
        }
        output.setHidden(true);
        tabbar.addSubview(&output);

        // No card of its own: the rows sit on the island's glass, as Control
        // Center's do, and the media page under them fades out while it is
        // open ([`MediaExtras::set_open`]).
        let sheet = layer_view(mtm, NSRect::ZERO);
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
        let segments = layer_view(mtm, NSRect::ZERO);
        let segment = layer_view(mtm, NSRect::ZERO);
        for (v, white, r) in [
            (&segments, tok_layout::tab_track::FILL_WHITE, picker::SEG_RADIUS),
            (&segment, tok_layout::tab_track::CAPSULE_WHITE, picker::segment_radius()),
        ] {
            let l = layer(v);
            l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, white).CGColor()));
            l.setCornerRadius(CGFloat::from(r));
            l.setCornerCurve(unsafe { kCACornerCurveContinuous });
            crate::accessibility::set_decorative(v);
            v.setHidden(true);
            sheet.addSubview(v);
        }
        let segment_labels = [0, 1].map(|_| {
            let t = label(mtm, CGFloat::from(picker::SEG_LABEL_PT), unsafe { NSFontWeightMedium }, Label::Primary.alpha());
            t.setAlignment(objc2_app_kit::NSTextAlignment::Center);
            crate::accessibility::set_decorative(&t);
            t.setHidden(true);
            sheet.addSubview(&t);
            t
        });
        // Segment hits: 0 = Output, 1 = Apps (above the labels).
        let view_hits = [0isize, 1].map(|tag| {
            // SAFETY: `host` lives as long as the panel and implements `actionPickerView:`.
            let hit = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(host), Some(sel!(actionPickerView:)), mtm) };
            hit.setBordered(false);
            hit.setTransparent(true);
            hit.setTag(tag);
            hit.setHidden(true);
            sheet.addSubview(&hit);
            hit
        });
        let mut mix = Vec::with_capacity(SLOTS);
        for slot in 0..SLOTS {
            let root = layer_view(mtm, NSRect::ZERO);
            root.setHidden(true);
            let icon = NSImageView::new(mtm);
            icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            let name = label(mtm, 13.0, unsafe { NSFontWeightRegular }, Label::Primary.alpha());
            let track = layer_view(mtm, NSRect::ZERO);
            {
                let l = layer(&track);
                l.setCornerRadius(CGFloat::from(tok_layout::track_radius(false)));
                l.setMasksToBounds(true);
            }
            let fill = CALayer::new();
            fill.setAnchorPoint(CGPoint::ZERO);
            fill.setPosition(CGPoint::ZERO);
            layer(&track).addSublayer(&fill);
            for v in [&*icon as &NSView, &name, &track] {
                crate::accessibility::set_decorative(v);
                root.addSubview(v);
            }
            let mute = symbol_button(mtm, "speaker.wave.2.fill", ROW_PT, host, sel!(actionMixerMute:));
            mute.setTag(slot as isize);
            root.addSubview(&mute);
            sheet.addSubview(&root);
            mix.push(MixRow { root, icon, name, track, fill, mute });
        }
        let note = label(mtm, 13.0, unsafe { NSFontWeightRegular }, Label::Secondary.alpha());
        note.setHidden(true);
        sheet.addSubview(&note);
        root.addSubview(&sheet);
        MediaExtras {
            shuffle,
            repeat,
            output,
            sheet,
            content: objc2::Message::retain(content),
            caption,
            rows,
            segments,
            segment,
            segment_labels,
            view_hits,
            mix,
            note,
            open: Cell::new(false),
            first: Cell::new(0),
            slot_ids: RefCell::new(Vec::new()),
            view: Cell::new(PickerView::Outputs),
            drag: RefCell::new(None),
            icons: RefCell::new(HashMap::new()),
        }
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
        *self.drag.borrow_mut() = None;
        true
    }

    /// Rows of the open sheet's list (`PageState::picker`): the page fits it.
    pub(super) fn picker_rows(&self, d: &Display) -> Option<usize> {
        self.open.get().then(|| self.rows(d))
    }

    /// Rows listed in the current view.
    pub(super) fn rows(&self, d: &Display) -> usize {
        match self.view(d) {
            PickerView::Outputs => d.outputs.len(),
            PickerView::Apps => d.mixer.as_ref().map_or(0, |m| m.apps.len()),
        }
    }

    pub(super) fn set_drag(&self, drag: Option<(String, f32)>) {
        *self.drag.borrow_mut() = drag;
    }

    pub(super) fn drag(&self) -> Option<(String, f32)> {
        self.drag.borrow().clone()
    }

    /// The slider under a mouse event at `window_point` (pages-rect
    /// coordinates from the sheet): on a press, the row's grab rect must
    /// contain it; while dragging (`held`) any row and height does.
    /// Returns (app index, or `None` while held; track fraction).
    pub(super) fn slider_at(&self, window_point: NSPoint, page_h: f32, held: bool) -> Option<(Option<usize>, f32)> {
        let s = picker::sheet(page_h);
        let p = self.sheet.convertPoint_fromView(window_point, None);
        let local = (p.x as f32 + s.x, s.y + s.h - p.y as f32);
        let parts = |slot: usize| mixer::row_parts(picker::row(slot));
        if held {
            return Some((None, mixer::fraction_at(&parts(0), local.0)));
        }
        let first = self.first.get();
        (0..SLOTS).find_map(|slot| {
            let g = mixer::grab(&parts(slot));
            let hit = local.0 >= g.x && local.0 < g.right() && local.1 >= g.y && local.1 < g.bottom();
            hit.then(|| (Some(first + slot), mixer::fraction_at(&parts(slot), local.0)))
        })
    }

    /// The icon of app `a`, cached by key: its running process's, else the
    /// installed app's (by bundle id), else the system's generic app icon
    /// (an app not installed here, as in the demo). `None` only when even
    /// that is missing: the row then shows a glyph.
    fn icon_for(&self, a: &MixerApp) -> Option<Retained<NSImage>> {
        self.icons
            .borrow_mut()
            .entry(a.key.clone())
            .or_insert_with(|| {
                let ws = objc2_app_kit::NSWorkspace::sharedWorkspace();
                let running = (a.pid != 0).then(|| objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(a.pid as i32)).flatten();
                // The bundle's own icon first: a helper process's `icon` can be
                // the generic one.
                let bundle = running.as_ref().and_then(|r| r.bundleURL()).and_then(|u| u.path()).map(|p| ws.iconForFile(&p));
                bundle
                    .or_else(|| running.and_then(|r| r.icon()))
                    .or_else(|| {
                        let url = ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(&a.key))?;
                        let path = url.path()?;
                        Some(ws.iconForFile(&path))
                    })
                    .or_else(|| generic_app_icon(&ws))
            })
            .clone()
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
        self.segments.setFrame(inside(picker::segments(), s));
        for (i, v) in [PickerView::Outputs, PickerView::Apps].into_iter().enumerate() {
            self.view_hits[i].setFrame(inside(picker::view_tab_hit(v), s));
            // The label's line box centred on its segment.
            let t = picker::view_tab(v);
            let h = 16.0;
            self.segment_labels[i].setFrame(inside(TokRect::new(t.x, t.y + (t.h - h) / 2.0, t.w, h), s));
        }
        let shown = picker::view_tab(self.view.get());
        motion::no_actions(|| self.segment.setFrame(inside(shown, s)));
        for (slot, row) in self.mix.iter().enumerate() {
            let r = picker::row(slot);
            row.root.setFrame(inside(r, s));
            let parts = mixer::row_parts(r);
            row.icon.setFrame(inside(parts.icon, r));
            row.name.setFrame(inside(parts.name, r));
            row.track.setFrame(inside(parts.track, r));
            row.mute.setFrame(inside(parts.mute, r));
        }
        let first = picker::row(0);
        self.note.setFrame(inside(TokRect::new(first.x + 8.0, first.y + (first.h - 18.0) / 2.0, first.w - 16.0, 18.0), s));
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
            self.output.setContentTintColor(Some(&ramp(Label::Primary)));
        }

        let view = self.view(d);
        let mixer_on = d.mixer.is_some();
        // Mixer off: the "OUTPUT" eyebrow. On: the Output / Apps segments.
        self.caption.setHidden(mixer_on);
        for v in [&*self.segments, &self.segment] {
            v.setHidden(!mixer_on);
        }
        for hit in &self.view_hits {
            hit.setHidden(!mixer_on);
        }
        if mixer_on {
            let views = [PickerView::Outputs, PickerView::Apps];
            for ((t, v), key) in self.segment_labels.iter().zip(views).zip(["island.output", "island.apps"]) {
                t.setHidden(false);
                t.setStringValue(&NSString::from_str(crate::settings::t(key)));
                t.setTextColor(Some(&ramp(if v == view { Label::Primary } else { Label::Secondary })));
            }
            // The raised segment springs to the shown view (as the tab capsule).
            let to = inside(picker::view_tab(view), picker::sheet(page_h));
            if self.segment.frame() != to {
                let l = layer(&self.segment);
                if self.sheet.isHidden() {
                    motion::no_actions(|| self.segment.setFrame(to));
                } else {
                    motion::spring_change(&l, motion::springs().expand, || self.segment.setFrame(to));
                }
            }
            let a11y = |v: &NSButton, key: &'static str, on: bool| {
                crate::accessibility::set_label(v, crate::settings::t(key));
                v.setAccessibilitySelected(on);
            };
            a11y(&self.view_hits[0], "island.output", view == PickerView::Outputs);
            a11y(&self.view_hits[1], "island.apps", view == PickerView::Apps);
        } else {
            for t in &self.segment_labels {
                t.setHidden(true);
            }
            self.caption.setTextColor(Some(&color(1.0, 1.0, 1.0, tokens::style(TextRole::Source).alpha)));
            set_role_text(&self.caption, TextRole::Source, crate::settings::t("island.output"));
        }
        let shown = picker::visible(self.rows(d), self.first.get(), page_h);
        self.first.set(shown.start);
        let devices = view == PickerView::Outputs;
        let mut ids = Vec::new();
        for (slot, row) in self.rows.iter().enumerate() {
            let i = shown.start + slot;
            let item: Option<&OutputRow> = d.outputs.get(i).filter(|_| devices && i < shown.end);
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
        let apps: &[MixerApp] = match (&d.mixer, view) {
            (Some(m), PickerView::Apps) => &m.apps,
            _ => &[],
        };
        for (slot, row) in self.mix.iter().enumerate() {
            let i = shown.start + slot;
            let app = apps.get(i).filter(|_| i < shown.end);
            row.root.setHidden(app.is_none());
            let Some(a) = app else { continue };
            let level = match &*self.drag.borrow() {
                Some((key, l)) if *key == a.key => *l,
                _ => a.level,
            };
            self.render_mix_row(row, a, level);
        }
        let note = match (&d.mixer, view) {
            (Some(MixerState { blocked: true, .. }), PickerView::Apps) => Some("island.mixer.blocked"),
            (Some(m), PickerView::Apps) if m.apps.is_empty() => Some("island.mixer.empty"),
            _ => None,
        };
        self.note.setHidden(note.is_none());
        if let Some(key) = note {
            self.note.setStringValue(&NSString::from_str(crate::settings::t(key)));
        }
    }

    fn render_mix_row(&self, row: &MixRow, a: &MixerApp, level: f32) {
        let high = crate::accessibility::increase_contrast();
        // A level set but not applied (no audio-capture permission): the row
        // shows what plays (100 %) and names the saved level; the sheet's note
        // says what to allow.
        let name = match pending_hint(a.pending) {
            Some(hint) => format!("{} \u{00B7} {hint}", a.name),
            None => a.name.clone(),
        };
        row.name.setStringValue(&NSString::from_str(&name));
        match self.icon_for(a) {
            Some(img) => {
                row.icon.setImage(Some(&img));
                row.icon.setContentTintColor(None);
            }
            None => {
                row.icon.setImage(symbol("music.note", ROW_PT).as_deref());
                row.icon.setContentTintColor(Some(&ramp(Label::Secondary)));
            }
        }
        let t = row.track.frame().size;
        // No implicit animation: the fill follows the pointer exactly.
        objc2_quartz_core::CATransaction::begin();
        objc2_quartz_core::CATransaction::setDisableActions(true);
        // Control Center's slider: a neutral fill on the translucent track;
        // muted dims both.
        layer(&row.track).setBackgroundColor(Some(&rgba(contrast_rgba(look::mixer_track(a.muted), high)).CGColor()));
        row.fill.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(t.width * CGFloat::from(dyn_core::mixer::clamp_level(level)), t.height)));
        row.fill.setBackgroundColor(Some(&rgba(contrast_rgba(look::mixer_fill(a.muted), high)).CGColor()));
        objc2_quartz_core::CATransaction::commit();
        let symbol_name = if a.muted { "speaker.slash.fill" } else { "speaker.wave.2.fill" };
        if let Some(img) = symbol(symbol_name, ROW_PT) {
            row.mute.setImage(Some(&img));
        }
        row.mute.setContentTintColor(Some(&rgba(contrast_rgba(look::mixer_speaker(a.muted), high))));
        row.name.setTextColor(Some(&ramp(if a.muted { Label::Secondary } else { Label::Primary })));
        use crate::accessibility::set_label;
        set_label(&row.mute, crate::settings::t(if a.muted { "island.mixer.unmute" } else { "island.mixer.mute" }));
        row.root.setAccessibilityElement(true);
        let title = crate::settings::t("island.mixer.volume").replace("{n}", &name);
        row.root.setAccessibilityLabel(Some(&NSString::from_str(&format!("{title}, {}%", dyn_core::mixer::percent(level)))));
    }

    /// The output glyph's tint while the picker is closed (the gear's); open,
    /// it is at full strength (as the pin while pinned), never the accent.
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
        *self.drag.borrow_mut() = None;
        if open {
            self.first.set(0);
            self.sheet.setHidden(false);
            motion::fade_from(&layer(&self.sheet), 0.0, 1.0, timing::PAGE_IN, 0.0);
            motion::fade(&layer(&self.content), 0.0, timing::PAGE_IN, 0.0);
        } else {
            // Hidden at once: its rows must not take clicks any more. The page
            // is back at once too (a morph may start right after).
            self.sheet.setHidden(true);
            let l = layer(&self.content);
            motion::no_actions(|| {
                l.removeAnimationForKey(&NSString::from_str("fade"));
                l.setOpacity(1.0);
            });
        }
        true
    }



    /// App behind visible mixer row `slot` (`d`'s apps).
    pub(super) fn app_at<'a>(&self, d: &'a Display, slot: usize) -> Option<(usize, &'a MixerApp)> {
        let i = self.first.get() + slot;
        d.mixer.as_ref()?.apps.get(i).map(|a| (i, a))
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

/// The generic application icon (`UTType` `com.apple.application-bundle`),
/// looked up at run time so no framework feature is needed.
fn generic_app_icon(ws: &objc2_app_kit::NSWorkspace) -> Option<Retained<NSImage>> {
    let cls = objc2::runtime::AnyClass::get(c"UTType")?;
    let id = NSString::from_str("com.apple.application-bundle");
    // SAFETY: `+[UTType typeWithIdentifier:]` takes an NSString and returns a
    // UTType or nil; `-[NSWorkspace iconForContentType:]` takes a UTType and
    // returns an NSImage (macOS 11+, below the app's minimum).
    let ty: Option<Retained<AnyObject>> = unsafe { objc2::msg_send![cls, typeWithIdentifier: &*id] };
    let ty = ty?;
    let img: Retained<NSImage> = unsafe { objc2::msg_send![ws, iconForContentType: &*ty] };
    Some(img)
}

/// The output button shows while media plays and there is a device to list.
fn has_outputs(d: &Display) -> bool {
    d.has_media && !d.outputs.is_empty()
}

/// "Saved 40%" / "Saved: muted" for a row whose level is not applied
/// ([`MixerApp::pending`]).
fn pending_hint(pending: Option<(f32, bool)>) -> Option<String> {
    let (level, muted) = pending?;
    Some(if muted {
        crate::settings::t("island.mixer.saved_muted").to_owned()
    } else {
        crate::settings::t("island.mixer.saved").replace("{n}", &dyn_core::mixer::percent(level).to_string())
    })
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
        assert!(SLOTS >= picker::max_rows(tok_layout::page_heights::MEDIA_TRANSLATION));
    }
}
