//! The expanded media page's optional controls (as on Windows): shuffle /
//! repeat beside the transport (shown only when the player supports them),
//! the audio output button in the tab row and the output picker it opens — a
//! sheet over the media page laid out like Control Center's Sound module:
//! the output volume slider, one row per device (a round icon well, filled
//! with the system accent on the current output; the name over a type line
//! such as "Bluetooth · 82%"; a click sets the default output) and a
//! "Sound Settings…" row. With the per-app mixer on (`media.per_app_volume`,
//! macOS 14.4+) the sheet's header is a two-segment control, Output and
//! Apps; the Apps view lists one row per app in the same grid (its icon in
//! the well, name, a level slider, a mute toggle). The sliders are dragged
//! through the island's mouse events ([`MediaExtras::slider_at`]); the row
//! under the pointer gets a soft highlight ([`MediaExtras::hover_at`]).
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

/// Row slots built once: enough for the tallest list.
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

fn contains(r: TokRect, p: (f32, f32)) -> bool {
    p.0 >= r.x && p.0 < r.right() && p.1 >= r.y && p.1 < r.bottom()
}

/// A layer-backed view with continuous rounded corners.
fn rounded(mtm: MainThreadMarker, radius: f32) -> Retained<NSView> {
    let v = layer_view(mtm, NSRect::ZERO);
    let l = layer(&v);
    l.setCornerRadius(CGFloat::from(radius));
    l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    v
}

/// A borderless, title-less button over its whole parent, sending `action`.
fn hit_button(mtm: MainThreadMarker, host: &HostView, action: Sel, tag: isize) -> Retained<NSButton> {
    // SAFETY: `host` lives as long as the panel and implements `action`.
    let hit = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(host), Some(action), mtm) };
    hit.setBordered(false);
    hit.setTransparent(true);
    hit.setTag(tag);
    hit.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    hit
}

/// A slider: the progress bar's track and its fill.
struct Slider {
    track: Retained<NSView>,
    fill: Retained<CALayer>,
}

impl Slider {
    fn build(mtm: MainThreadMarker, parent: &NSView) -> Slider {
        let track = layer_view(mtm, NSRect::ZERO);
        layer(&track).setMasksToBounds(true);
        let fill = CALayer::new();
        fill.setAnchorPoint(CGPoint::ZERO);
        fill.setPosition(CGPoint::ZERO);
        layer(&track).addSublayer(&fill);
        crate::accessibility::set_decorative(&track);
        parent.addSubview(&track);
        Slider { track, fill }
    }

    /// Frame (the hovered or resting track), level and tones, without
    /// implicit animation: the fill follows the pointer exactly.
    fn show(&self, frame: CGRect, level: f32, muted: bool, high: bool) {
        objc2_quartz_core::CATransaction::begin();
        objc2_quartz_core::CATransaction::setDisableActions(true);
        self.track.setFrame(frame);
        let l = layer(&self.track);
        l.setCornerRadius(frame.size.height / 2.0);
        // Control Center's slider: a neutral fill on the translucent track;
        // muted dims both.
        l.setBackgroundColor(Some(&rgba(contrast_rgba(look::mixer_track(muted), high)).CGColor()));
        let w = frame.size.width * CGFloat::from(dyn_core::mixer::clamp_level(level));
        self.fill.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(w, frame.size.height)));
        self.fill.setBackgroundColor(Some(&rgba(contrast_rgba(look::mixer_fill(muted), high)).CGColor()));
        objc2_quartz_core::CATransaction::commit();
    }
}

/// One device row of the Outputs view.
struct Row {
    root: Retained<NSView>,
    well: Retained<NSView>,
    icon: Retained<NSImageView>,
    name: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    hit: Retained<NSButton>,
}

/// One row of the Apps view.
struct MixRow {
    root: Retained<NSView>,
    icon: Retained<NSImageView>,
    name: Retained<NSTextField>,
    slider: Slider,
    mute: Retained<NSButton>,
}

/// The Outputs view's volume row: speaker glyph, slider, level readout.
struct Volume {
    root: Retained<NSView>,
    glyph: Retained<NSImageView>,
    slider: Slider,
    value: Retained<NSTextField>,
}

/// What the pointer is over in the open picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hover {
    /// A device row (visible slot).
    Row(usize),
    /// A mixer row's slider (visible slot).
    Mix(usize),
    Volume,
    Footer,
}

/// A slider under the pointer ([`MediaExtras::slider_at`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SliderHit {
    /// The output volume, at this fraction.
    Volume(f32),
    /// App `Some(index)` (a press) or the held one (`None`), at this fraction.
    App(Option<usize>, f32),
}

/// Diameter of a toggle's "on" dot and its inset from the glyph box's bottom.
const STATE_DOT: CGFloat = 4.0;
const STATE_DOT_INSET: CGFloat = 2.0;

pub(super) struct MediaExtras {
    shuffle: Retained<NSButton>,
    repeat: Retained<NSButton>,
    /// The "on" dots under shuffle and repeat.
    state_dots: [Retained<NSView>; 2],
    output: Retained<NSButton>,
    /// The picker: above everything on the media page.
    sheet: Retained<NSView>,
    /// The media page's own views (faded out under the open sheet).
    content: Retained<NSView>,
    caption: Retained<NSTextField>,
    rows: Vec<Row>,
    volume: Volume,
    /// The hairline over the footer, and the "Sound Settings…" row.
    divider: Retained<NSView>,
    footer: Retained<NSView>,
    footer_label: Retained<NSTextField>,
    footer_hit: Retained<NSButton>,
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
    /// The output volume slider being dragged, at this level.
    volume_drag: Cell<Option<f32>>,
    hover: Cell<Option<Hover>>,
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
            use crate::accessibility::{label as ax, set_label};
            set_label(&shuffle, ax::t(ax::SHUFFLE));
            set_label(&repeat, ax::t(ax::REPEAT));
            set_label(&output, ax::t(ax::OUTPUT));
        }
        for b in [&shuffle, &repeat] {
            b.setHidden(true);
            content.addSubview(b);
        }
        // The "on" dot under shuffle / repeat (Apple: the active state is
        // marked, not just brighter; as on Windows).
        let state_dots = [&shuffle, &repeat].map(|b| {
            let f = b.frame();
            let y = if content.isFlipped() { f.origin.y + f.size.height - STATE_DOT_INSET - STATE_DOT } else { f.origin.y + STATE_DOT_INSET };
            let d = layer_view(mtm, NSRect::new(NSPoint::new(f.origin.x + (f.size.width - STATE_DOT) / 2.0, y), NSSize::new(STATE_DOT, STATE_DOT)));
            let l = layer(&d);
            l.setCornerRadius(STATE_DOT / 2.0);
            l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, 1.0).CGColor()));
            d.setHidden(true);
            crate::accessibility::set_decorative(&d);
            content.addSubview(&d);
            d
        });
        output.setHidden(true);
        tabbar.addSubview(&output);

        // No card of its own: the rows sit on the island's glass, as Control
        // Center's do, and the media page under them fades out while it is
        // open ([`MediaExtras::set_open`]).
        let sheet = layer_view(mtm, NSRect::ZERO);
        sheet.setHidden(true);
        let caption = role_label(mtm, TextRole::Source);
        sheet.addSubview(&caption);

        let volume = {
            let root = layer_view(mtm, NSRect::ZERO);
            let glyph = NSImageView::new(mtm);
            glyph.setImageScaling(NSImageScaling::ScaleNone);
            crate::accessibility::set_decorative(&glyph);
            root.addSubview(&glyph);
            let slider = Slider::build(mtm, &root);
            // Rex's touch: the level in monospaced digits, muted.
            let value = mono_label(mtm, CGFloat::from(picker::DETAIL_PT), Label::Secondary.alpha());
            value.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            crate::accessibility::set_decorative(&value);
            root.addSubview(&value);
            root.setHidden(true);
            sheet.addSubview(&root);
            Volume { root, glyph, slider, value }
        };

        let mut rows = Vec::with_capacity(SLOTS);
        for slot in 0..SLOTS {
            let row = rounded(mtm, picker::ROW_RADIUS);
            let well = rounded(mtm, picker::WELL / 2.0);
            let icon = NSImageView::new(mtm);
            icon.setImageScaling(NSImageScaling::ScaleNone);
            well.addSubview(&icon);
            let name = label(mtm, CGFloat::from(picker::NAME_PT), unsafe { NSFontWeightRegular }, Label::Primary.alpha());
            let detail = label(mtm, CGFloat::from(picker::DETAIL_PT), unsafe { NSFontWeightRegular }, Label::Secondary.alpha());
            for v in [&*well as &NSView, &name, &detail] {
                crate::accessibility::set_decorative(v);
                row.addSubview(v);
            }
            // The whole row is one borderless, title-less button.
            let hit = hit_button(mtm, host, sel!(actionDevice:), slot as isize);
            row.addSubview(&hit);
            row.setHidden(true);
            sheet.addSubview(&row);
            rows.push(Row { root: row, well, icon, name, detail, hit });
        }

        let divider = layer_view(mtm, NSRect::ZERO);
        crate::accessibility::set_decorative(&divider);
        divider.setHidden(true);
        sheet.addSubview(&divider);
        let footer = rounded(mtm, picker::ROW_RADIUS);
        let footer_label = label(mtm, CGFloat::from(picker::NAME_PT), unsafe { NSFontWeightRegular }, Label::Secondary.alpha());
        crate::accessibility::set_decorative(&footer_label);
        footer.addSubview(&footer_label);
        let footer_hit = hit_button(mtm, host, sel!(actionSoundSettings:), 0);
        footer.addSubview(&footer_hit);
        footer.setHidden(true);
        sheet.addSubview(&footer);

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
            let hit = hit_button(mtm, host, sel!(actionPickerView:), tag);
            hit.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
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
            let name = label(mtm, CGFloat::from(picker::NAME_PT), unsafe { NSFontWeightRegular }, Label::Primary.alpha());
            for v in [&*icon as &NSView, &name] {
                crate::accessibility::set_decorative(v);
                root.addSubview(v);
            }
            let slider = Slider::build(mtm, &root);
            let mute = symbol_button(mtm, "speaker.wave.2.fill", ROW_PT, host, sel!(actionMixerMute:));
            mute.setTag(slot as isize);
            root.addSubview(&mute);
            sheet.addSubview(&root);
            mix.push(MixRow { root, icon, name, slider, mute });
        }
        let note = label(mtm, CGFloat::from(picker::NAME_PT), unsafe { NSFontWeightRegular }, Label::Secondary.alpha());
        note.setHidden(true);
        sheet.addSubview(&note);
        root.addSubview(&sheet);
        MediaExtras {
            shuffle,
            repeat,
            state_dots,
            output,
            sheet,
            content: objc2::Message::retain(content),
            caption,
            rows,
            volume,
            divider,
            footer,
            footer_label,
            footer_hit,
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
            volume_drag: Cell::new(None),
            hover: Cell::new(None),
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
        self.hover.set(None);
        *self.drag.borrow_mut() = None;
        self.volume_drag.set(None);
        true
    }

    /// The open sheet's view and rows (`PageState::picker`): the page fits it.
    pub(super) fn picker_rows(&self, d: &Display) -> Option<(PickerView, usize)> {
        self.open.get().then(|| (self.view(d), self.rows(d)))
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

    pub(super) fn set_volume_drag(&self, level: Option<f32>) {
        self.volume_drag.set(level);
    }

    pub(super) fn volume_drag(&self) -> Option<f32> {
        self.volume_drag.get()
    }

    /// A mouse event at `window_point` in pages-rect coordinates.
    fn local(&self, window_point: NSPoint, page_h: f32) -> (f32, f32) {
        let s = picker::sheet(page_h);
        let p = self.sheet.convertPoint_fromView(window_point, None);
        (p.x as f32 + s.x, s.y + s.h - p.y as f32)
    }

    /// The slider under a mouse event at `window_point`: on a press, a
    /// slider's grab rect must contain it (the volume slider in the Outputs
    /// view, an app's in the Apps view); while dragging (`held`: `true` the
    /// volume, `false` an app) any height does.
    pub(super) fn slider_at(&self, window_point: NSPoint, d: &Display, page_h: f32, held: Option<bool>) -> Option<SliderHit> {
        let local = self.local(window_point, page_h);
        let volume = picker::volume_parts().track;
        let parts = |slot: usize| mixer::row_parts(mixer::row(slot));
        match held {
            Some(true) => return Some(SliderHit::Volume(picker::slider_fraction(volume, local.0))),
            Some(false) => return Some(SliderHit::App(None, mixer::fraction_at(&parts(0), local.0))),
            None => {}
        }
        if self.view(d) == PickerView::Outputs {
            return contains(picker::slider_grab(volume), local).then(|| SliderHit::Volume(picker::slider_fraction(volume, local.0)));
        }
        let first = self.first.get();
        (0..SLOTS).find_map(|slot| {
            contains(mixer::grab(&parts(slot)), local).then(|| SliderHit::App(Some(first + slot), mixer::fraction_at(&parts(slot), local.0)))
        })
    }

    /// The pointer moved to `window_point` (`None`: it left the island):
    /// the row (or slider) under it gets its hover look. Whether that
    /// changed.
    pub(super) fn hover_at(&self, window_point: Option<NSPoint>, d: &Display, page_h: f32) -> bool {
        let next = window_point.filter(|_| self.open.get()).and_then(|wp| {
            let local = self.local(wp, page_h);
            let view = self.view(d);
            let shown = picker::visible(view, self.rows(d), self.first.get(), page_h);
            match view {
                PickerView::Outputs => {
                    if contains(picker::slider_grab(picker::volume_parts().track), local) {
                        return Some(Hover::Volume);
                    }
                    if picker::footer(view, shown.len()).is_some_and(|f| contains(f, local)) {
                        return Some(Hover::Footer);
                    }
                    (0..shown.len()).find(|&slot| contains(picker::row(view, slot), local)).map(Hover::Row)
                }
                PickerView::Apps => (0..shown.len()).find(|&slot| contains(mixer::grab(&mixer::row_parts(mixer::row(slot))), local)).map(Hover::Mix),
            }
        });
        self.hover.replace(next) != next
    }

    /// `--demo-output=hover`: the second device row as under the pointer.
    pub(super) fn demo_hover(&self) {
        self.hover.set(Some(Hover::Row(1)));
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

    /// The language changed: the VoiceOver labels follow.
    pub(super) fn localize(&self) {
        use crate::accessibility::{label as ax, set_label};
        set_label(&self.shuffle, ax::t(ax::SHUFFLE));
        set_label(&self.repeat, ax::t(ax::REPEAT));
        set_label(&self.output, ax::t(ax::OUTPUT));
    }

    /// The output button shows (media with a device to pick).
    pub(super) fn output_shown(&self) -> bool {
        !self.output.isHidden()
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.get()
    }

    /// Frames for a media page `page_h` tall (the footer follows the list
    /// in [`MediaExtras::render`]).
    pub(super) fn layout(&self, page_h: f32) {
        let s = picker::sheet(page_h);
        self.sheet.setFrame(on_page(s));
        self.caption.setFrame(inside(picker::TITLE, s));
        let vr = picker::volume_row();
        let vp = picker::volume_parts();
        self.volume.root.setFrame(inside(vr, s));
        self.volume.glyph.setFrame(inside(vp.glyph, vr));
        self.volume.value.setFrame(inside(vp.value, vr));
        for (slot, row) in self.rows.iter().enumerate() {
            let r = picker::row(PickerView::Outputs, slot);
            row.root.setFrame(inside(r, s));
            let well = picker::well(r);
            row.well.setFrame(inside(well, r));
            row.icon.setFrame(inside(TokRect::new(0.0, 0.0, well.w, well.h), TokRect::new(0.0, 0.0, well.w, well.h)));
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
            let r = mixer::row(slot);
            row.root.setFrame(inside(r, s));
            let parts = mixer::row_parts(r);
            row.icon.setFrame(inside(parts.icon, r));
            row.name.setFrame(inside(parts.name, r));
            row.mute.setFrame(inside(parts.mute, r));
        }
        let first = mixer::row(0);
        let x = picker::text_x(first);
        self.note.setFrame(inside(TokRect::new(x, first.y + (first.h - 16.0) / 2.0, first.right() - picker::ROW_PAD - x, 16.0), s));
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
        let dots_on = [shuffle == Some(true), repeat.is_some_and(|m| m.is_on())];
        for (dot, on) in self.state_dots.iter().zip(dots_on) {
            if dot.isHidden() == on {
                dot.setHidden(!on);
            }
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

        let high = crate::accessibility::increase_contrast();
        let tones = look::picker_tones(high);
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
        let shown = picker::visible(view, self.rows(d), self.first.get(), page_h);
        self.first.set(shown.start);
        let devices = view == PickerView::Outputs;
        let hover = self.hover.get();
        let hover_bg = |on: bool| if on { color(1.0, 1.0, 1.0, tones.hover).CGColor() } else { color(0.0, 0.0, 0.0, 0.0).CGColor() };

        // The volume row.
        self.volume.root.setHidden(!devices);
        if devices {
            self.render_volume(d, hover == Some(Hover::Volume), high);
        }

        let accent = output_accent();
        let mut ids = Vec::new();
        for (slot, row) in self.rows.iter().enumerate() {
            let i = shown.start + slot;
            let item: Option<&OutputRow> = d.outputs.get(i).filter(|_| devices && i < shown.end);
            row.root.setHidden(item.is_none());
            let Some(o) = item else { continue };
            ids.push(o.id);
            // The filled well is the state (Control Center's): the accent
            // with a white glyph on the current output, a quiet grey well
            // with a Primary glyph on the others.
            let (well_bg, glyph) = if o.selected { (accent.clone(), color(1.0, 1.0, 1.0, 1.0)) } else { (color(1.0, 1.0, 1.0, tones.well), ramp(Label::Primary)) };
            layer(&row.well).setBackgroundColor(Some(&well_bg.CGColor()));
            row.icon.setImage(symbol(o.symbol, ROW_PT).as_deref());
            row.icon.setContentTintColor(Some(&glyph));
            let detail = o.detail(|k| crate::settings::t(k).to_owned());
            let r = picker::row(PickerView::Outputs, slot);
            let parts = picker::device_parts(r, detail.is_some());
            row.name.setFrame(inside(parts.name, r));
            row.detail.setFrame(inside(parts.detail, r));
            row.name.setStringValue(&NSString::from_str(&o.name));
            row.name.setTextColor(Some(&ramp(Label::Primary)));
            row.detail.setHidden(detail.is_none());
            row.detail.setStringValue(&NSString::from_str(detail.as_deref().unwrap_or("")));
            row.detail.setTextColor(Some(&ramp(Label::Secondary)));
            motion::no_actions(|| layer(&row.root).setBackgroundColor(Some(&hover_bg(hover == Some(Hover::Row(slot))))));
            // VoiceOver: "AirPods Pro, Bluetooth · 82%, current output".
            let mut spoken = o.name.clone();
            if let Some(dt) = &detail {
                spoken = format!("{spoken}, {dt}");
            }
            if o.selected {
                spoken = format!("{spoken}, {}", crate::settings::t("island.output.current"));
            }
            crate::accessibility::set_label(&row.hit, &spoken);
            row.hit.setAccessibilitySelected(o.selected);
        }
        *self.slot_ids.borrow_mut() = ids;

        // The footer: a hairline, then "Sound Settings…" (Outputs only).
        let s = picker::sheet(page_h);
        let footer = picker::footer(view, shown.len()).filter(|_| devices);
        self.footer.setHidden(footer.is_none());
        self.divider.setHidden(footer.is_none());
        if let (Some(f), Some(line)) = (footer, picker::divider(view, shown.len())) {
            self.footer.setFrame(inside(f, s));
            self.footer_label.setFrame(inside(picker::footer_label(f), f));
            self.divider.setFrame(inside(line, s));
            layer(&self.divider).setBackgroundColor(Some(&color(1.0, 1.0, 1.0, tones.divider).CGColor()));
            let text = crate::settings::t("island.sound_settings");
            self.footer_label.setStringValue(&NSString::from_str(text));
            let on = hover == Some(Hover::Footer);
            self.footer_label.setTextColor(Some(&ramp(if on { Label::Primary } else { Label::Secondary })));
            motion::no_actions(|| layer(&self.footer).setBackgroundColor(Some(&hover_bg(on))));
            crate::accessibility::set_label(&self.footer_hit, text);
        }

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
            let dragging = self.drag.borrow().as_ref().is_some_and(|(key, _)| *key == a.key);
            self.render_mix_row(row, slot, a, level, hover == Some(Hover::Mix(slot)) || dragging, high);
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

    /// The volume row: the level being dragged, else the system's.
    fn render_volume(&self, d: &Display, hover: bool, high: bool) {
        let (level, muted) = match (self.volume_drag.get(), d.volume) {
            (Some(l), _) => (l, false),
            (None, Some((l, m))) => (l, m),
            (None, None) => (0.0, false),
        };
        let shown = if muted { 0.0 } else { level };
        let grow = hover || self.volume_drag.get().is_some();
        let vr = picker::volume_row();
        let t = picker::slider_track(picker::volume_parts().track, grow);
        self.volume.slider.show(inside(t, vr), shown, muted, high);
        let glyph = if muted || shown <= 0.0 {
            "speaker.slash.fill"
        } else if shown < 0.5 {
            "speaker.wave.1.fill"
        } else {
            "speaker.wave.2.fill"
        };
        self.volume.glyph.setImage(symbol(glyph, ROW_PT).as_deref());
        self.volume.glyph.setContentTintColor(Some(&rgba(contrast_rgba(look::mixer_speaker(muted), high))));
        let percent = dyn_core::mixer::percent(shown);
        self.volume.value.setStringValue(&NSString::from_str(&format!("{percent}%")));
        self.volume.value.setTextColor(Some(&ramp(Label::Secondary)));
        let title = crate::settings::t("island.output.volume");
        self.volume.root.setAccessibilityElement(true);
        self.volume.root.setAccessibilityLabel(Some(&NSString::from_str(&format!("{title}, {percent}%"))));
    }

    fn render_mix_row(&self, row: &MixRow, slot: usize, a: &MixerApp, level: f32, grow: bool, high: bool) {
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
        let r = mixer::row(slot);
        let t = mixer::track(&mixer::row_parts(r), grow);
        row.slider.show(inside(t, r), level, a.muted, high);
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
        self.volume_drag.set(None);
        self.hover.set(None);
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
    pub(super) fn scroll(&self, steps: i32, d: &Display, page_h: f32) -> bool {
        let want = (self.first.get() as i64 + i64::from(steps)).max(0) as usize;
        let next = picker::clamp_first(self.view(d), want, self.rows(d), page_h);
        self.hover.set(None);
        self.first.replace(next) != next
    }
}

/// The current output's well: the system accent, darkened if needed so the
/// white glyph reads (as the ask card's primary button).
fn output_accent() -> Retained<NSColor> {
    ask_accent()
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
    fn slots_cover_the_tallest_list() {
        for view in [PickerView::Outputs, PickerView::Apps] {
            let h = picker::content_height(view, usize::MAX);
            assert!(SLOTS >= picker::max_rows(view, h.max(tok_layout::page_heights::MEDIA_TRANSLATION)), "{view:?}");
        }
    }
}
