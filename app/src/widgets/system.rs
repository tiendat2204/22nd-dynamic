//! The System Monitor page of the expanded island (CPU, RAM and, with one, the
//! battery): a row per metric, its name left, its value right and a bar under
//! both. What the rows say, their warning ranges and the bar maths are
//! `dyn_style::sysmon` (shared with Windows); this file draws them.
//!
//! Nothing here runs on its own: the controller samples CPU / RAM only while
//! the page is on screen (`dyn_style::sysmon::wants_load_sampling`) and every
//! sample reaches [`SystemView::apply`] through the island's `Display`.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2_app_kit::{NSFontWeightMedium, NSTextAlignment, NSTextField, NSView};
use objc2_foundation::{MainThreadMarker, NSMutableAttributedString, NSRect, NSString};

use dyn_style::layout::system as lay;
use dyn_style::look::Label;
use dyn_style::sysmon::{self, Reading, Row};
use dyn_style::text::CAPTION;

use super::{color, label, label_white, layer, layer_view, mono_label, round, styled, top_rect};

struct RowView {
    root: Retained<NSView>,
    name: Retained<NSTextField>,
    value: Retained<NSTextField>,
    track: Retained<NSView>,
    fill: Retained<NSView>,
}

/// What the page last drew (`apply` redraws only what changed).
#[derive(Default)]
struct Shown {
    rows: Vec<Row>,
    accent: Option<(f64, f64, f64)>,
    lang: Option<dyn_settings::Language>,
}

/// Most rows the page draws.
const ROWS: usize = 3 + dyn_style::quota::MAX_ROWS;

pub struct SystemView {
    /// The page view (the expanded island's 420 × 178 page coordinates).
    pub root: Retained<NSView>,
    /// CPU, RAM, battery and up to `quota::MAX_ROWS` AI usage rows.
    rows: [RowView; ROWS],
    shown: RefCell<Shown>,
}

impl SystemView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> SystemView {
        let root = layer_view(mtm, frame);
        let rows = std::array::from_fn::<_, ROWS, _>(|i| {
            let view = layer_view(mtm, frame);
            let name = label(mtm, CAPTION.size, unsafe { NSFontWeightMedium }, CAPTION.alpha);
            let l = lay::label(i);
            name.setFrame(top_rect(l.x as f64, l.y as f64, l.w as f64, l.h as f64));
            let value = mono_label(mtm, 13.0, unsafe { NSFontWeightMedium }, Label::Primary.alpha());
            value.setAlignment(NSTextAlignment::Right);
            let v = lay::value(i);
            value.setFrame(top_rect(v.x as f64, v.y as f64, v.w as f64, v.h as f64));
            let b = lay::bar(i);
            let bar = top_rect(b.x as f64, b.y as f64, b.w as f64, b.h as f64);
            let track = layer_view(mtm, bar);
            round(&track, b.h as f64 / 2.0, Some(&label_white(Label::Quaternary)));
            let fill = layer_view(mtm, bar);
            round(&fill, b.h as f64 / 2.0, None);
            for sub in [&*track, &*fill, &*name, &*value] {
                view.addSubview(sub);
            }
            view.setHidden(true);
            root.addSubview(&view);
            RowView { root: view, name, value, track, fill }
        });
        SystemView { root, rows, shown: RefCell::new(Shown::default()) }
    }

    /// Show the reading (CPU, RAM, the battery when present) and the AI usage
    /// rows with the accent the bars take. Rows beyond those are hidden.
    pub fn apply(&self, reading: &Reading, quota: &[Row], accent: Option<(f64, f64, f64)>) {
        let mut rows = sysmon::rows(reading);
        rows.extend(quota.iter().cloned());
        let lang = crate::settings::language();
        {
            let mut s = self.shown.borrow_mut();
            if s.rows == rows && s.accent == accent && s.lang == Some(lang) {
                return;
            }
            s.rows = rows;
            s.accent = accent;
            s.lang = Some(lang);
        }
        self.paint();
    }

    /// Increase Contrast switched: the tracks, names and values take the ramp again.
    pub fn restyle(&self) {
        self.paint();
    }

    fn paint(&self) {
        let s = self.shown.borrow();
        for (i, view) in self.rows.iter().enumerate() {
            let Some(row) = s.rows.get(i) else {
                view.root.setHidden(true);
                continue;
            };
            view.root.setHidden(false);
            // Muted sentence-case name; the value's number in Primary mono
            // digits, its detail ("8.0 / 15.7 GB") Secondary (Rex).
            let name = crate::settings::t(row.metric.key());
            view.name.setTextColor(Some(&label_white(Label::Secondary)));
            view.name.setStringValue(&NSString::from_str(name));
            let value_color = match sysmon::value_color(row) {
                Some((r, g, b, a)) => color(r, g, b, a),
                None => label_white(Label::Primary),
            };
            view.value.setTextColor(Some(&value_color));
            if let Some(font) = view.value.font() {
                let (head, detail) = sysmon::value_parts(&row.value, crate::settings::t("island.charging"));
                let text = NSMutableAttributedString::new();
                text.appendAttributedString(&styled(head, &font, &value_color));
                if let Some(detail) = detail {
                    text.appendAttributedString(&styled(&format!("  {detail}"), &font, &label_white(Label::Secondary)));
                }
                // An attributed value draws with its own paragraph style: trailing.
                let para = objc2_app_kit::NSMutableParagraphStyle::new();
                para.setAlignment(NSTextAlignment::Right);
                let all = objc2_foundation::NSRange::new(0, text.length());
                // SAFETY: the paragraph-style key takes an NSParagraphStyle.
                unsafe { text.addAttribute_value_range(objc2_app_kit::NSParagraphStyleAttributeName, &para, all) };
                view.value.setAttributedStringValue(&text);
            }
            layer(&view.track).setBackgroundColor(Some(&label_white(Label::Quaternary).CGColor()));
            let b = lay::bar(i);
            let w = sysmon::fill_width(b.w, row.fraction);
            let mut f = top_rect(b.x as f64, b.y as f64, w as f64, b.h as f64);
            f.size.width = w as f64;
            view.fill.setFrame(f);
            view.fill.setHidden(w <= 0.0);
            let (r, g, bl, a) = sysmon::row_color(s.accent, row);
            layer(&view.fill).setBackgroundColor(Some(&color(r, g, bl, a).CGColor()));
        }
    }
}
