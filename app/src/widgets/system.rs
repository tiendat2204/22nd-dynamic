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
use objc2_app_kit::{NSFontWeightMedium, NSFontWeightSemibold, NSTextAlignment, NSTextField, NSView};
use objc2_foundation::{MainThreadMarker, NSRect, NSString};

use dyn_style::layout::system as lay;
use dyn_style::look::Label;
use dyn_style::sysmon::{self, Metric, Reading, Row};
use dyn_style::text::CAPS;

use super::timer::set_tracked;
use super::{color, label, label_white, layer, layer_view, mono_label, round, top_rect};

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

pub struct SystemView {
    /// The page view (the expanded island's 420 × 178 page coordinates).
    pub root: Retained<NSView>,
    rows: [RowView; 3],
    shown: RefCell<Shown>,
}

impl SystemView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> SystemView {
        let root = layer_view(mtm, frame);
        let rows = [0, 1, 2].map(|i| {
            let view = layer_view(mtm, frame);
            let name = label(mtm, CAPS.size, unsafe { NSFontWeightSemibold }, CAPS.alpha);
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

    /// Show the reading (CPU, RAM, the battery when present) with the accent
    /// the bars take. Rows beyond what the reading has are hidden.
    pub fn apply(&self, reading: &Reading, accent: Option<(f64, f64, f64)>) {
        let rows = sysmon::rows(reading);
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
            let name = match row.metric {
                Metric::Cpu => crate::settings::t("monitor.cpu"),
                Metric::Ram => crate::settings::t("monitor.ram"),
                Metric::Battery => crate::settings::t("monitor.battery"),
            };
            view.name.setTextColor(Some(&label_white(Label::Tertiary)));
            set_tracked(&view.name, &name.to_uppercase(), CAPS.tracking, None);
            let value_color = if row.warn {
                let (r, g, b, a) = sysmon::bar_color(None, true);
                color(r, g, b, a)
            } else {
                label_white(Label::Primary)
            };
            view.value.setTextColor(Some(&value_color));
            view.value.setStringValue(&NSString::from_str(&row.value));
            layer(&view.track).setBackgroundColor(Some(&label_white(Label::Quaternary).CGColor()));
            let b = lay::bar(i);
            let w = sysmon::fill_width(b.w, row.fraction);
            let mut f = top_rect(b.x as f64, b.y as f64, w as f64, b.h as f64);
            f.size.width = w as f64;
            view.fill.setFrame(f);
            view.fill.setHidden(w <= 0.0);
            let (r, g, bl, a) = sysmon::bar_color(s.accent, row.warn);
            layer(&view.fill).setBackgroundColor(Some(&color(r, g, bl, a).CGColor()));
        }
    }
}
