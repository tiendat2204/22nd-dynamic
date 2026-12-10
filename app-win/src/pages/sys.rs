//! The System Monitor page of the expanded island (CPU, RAM and, with one, the
//! battery): a row per metric, its name left, its value right and a bar under
//! both. What the rows say, their warning ranges and the bar maths are
//! `dyn_style::sysmon` (shared with macOS); this file draws them.
//!
//! Nothing here runs on its own: the controller samples CPU / RAM only while
//! the page is on screen (`dyn_style::sysmon::wants_load_sampling`) and every
//! sample reaches [`SystemPage::apply`] through the island's `Display`.

use std::cell::RefCell;

use dyn_settings::Language;
use dyn_style::layout::system as lay;
use dyn_style::look::Label;
use dyn_style::sysmon::{self, Row};
use dyn_style::text as tokens;
use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use super::strings;
use super::vis::{add, container, white, Rounded};
use crate::contrast;
use crate::layout::Rect;
use crate::render::{HAlign, Renderer, Rgba, TextStyle, TextSurface};

/// Metric name: the shared sentence-case caption (Secondary).
const NAME: TextStyle = TextStyle::from_token(tokens::CAPTION);
/// Metric value: mono Medium, Primary, right aligned.
const VALUE: TextStyle = TextStyle::mono(13.0, Label::Primary.alpha() as f32).align(HAlign::Right);

/// The bar's track, like every other track: Quaternary.
fn track_fill(high_contrast: bool) -> Rgba {
    white(contrast::alpha(Label::Quaternary.alpha() as f32, high_contrast))
}

fn rgba((r, g, b, a): (f64, f64, f64, f64)) -> Rgba {
    (r as f32, g as f32, b as f32, a as f32)
}

struct RowView {
    root: ContainerVisual,
    name: TextSurface,
    value: TextSurface,
    track: Rounded,
    fill: Rounded,
}

/// What the page last drew (`apply` redraws only what changed).
#[derive(Default)]
struct Shown {
    rows: Vec<Row>,
    accent: Option<(f64, f64, f64)>,
    lang: Language,
    high_contrast: bool,
}

/// Most rows the page draws.
const ROWS: usize = 3 + dyn_style::quota::MAX_ROWS;

pub struct SystemPage {
    r: Renderer,
    /// CPU, RAM, battery and up to `quota::MAX_ROWS` AI usage rows.
    rows: [RowView; ROWS],
    shown: RefCell<Shown>,
}

impl SystemPage {
    /// Build the page's visuals inside `parent` (the island's system page container).
    pub fn new(r: &Renderer, parent: &ContainerVisual) -> Result<SystemPage> {
        let c = r.compositor();
        let k = r.scale();
        let hc = r.high_contrast();
        let row = |i: usize| -> Result<RowView> {
            let root = container(c, parent)?;
            let text = |style: TextStyle, frame: Rect| -> Result<TextSurface> {
                let t = TextSurface::new(r, style)?;
                add(&root, t.visual())?;
                t.set_frame(frame)?;
                Ok(t)
            };
            let name = text(NAME, lay::label(i))?;
            let value = text(VALUE, lay::value(i))?;
            let bar = lay::bar(i);
            let radius = bar.h / 2.0;
            let track = Rounded::new(c, &root, bar, radius, track_fill(hc), k)?;
            let fill = Rounded::new(c, &root, Rect::new(bar.x, bar.y, 0.0, bar.h), radius, white(1.0), k)?;
            root.SetIsVisible(false)?;
            Ok(RowView { root, name, value, track, fill })
        };
        Ok(SystemPage {
            r: r.clone(),
            rows: {
                let built: Vec<RowView> = (0..ROWS).map(row).collect::<Result<_>>()?;
                built.try_into().unwrap_or_else(|_| unreachable!("ROWS rows"))
            },
            shown: RefCell::new(Shown { high_contrast: hc, ..Shown::default() }),
        })
    }

    /// Show `rows` (CPU, RAM, battery when present) with the accent the bars
    /// take, named in `lang`. Rows beyond `rows` are hidden.
    pub fn apply(&self, rows: &[Row], accent: Option<(f64, f64, f64)>, lang: Language) -> Result<()> {
        {
            let mut s = self.shown.borrow_mut();
            if s.rows == rows && s.accent == accent && s.lang == lang {
                return Ok(());
            }
            s.rows = rows.to_vec();
            s.accent = accent;
            s.lang = lang;
        }
        self.paint()
    }

    /// Windows High Contrast on or off: the tracks move up the ramp (the island's
    /// `apply_contrast` reaches this through `Pages::set_reveal`).
    pub fn set_high_contrast(&self, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.shown.borrow_mut().high_contrast, on) == on {
            return Ok(());
        }
        for row in &self.rows {
            row.track.set_fill(track_fill(on))?;
        }
        Ok(())
    }

    fn paint(&self) -> Result<()> {
        let k = self.r.scale();
        let s = self.shown.borrow();
        for (i, view) in self.rows.iter().enumerate() {
            let Some(row) = s.rows.get(i) else {
                view.root.SetIsVisible(false)?;
                continue;
            };
            view.root.SetIsVisible(true)?;
            view.name.set_text(strings::metric_name(s.lang, row.metric))?;
            view.value.set_text(&row.value)?;
            let mut style = VALUE;
            if let Some(c) = sysmon::value_color(row) {
                style.color = rgba(c);
            }
            view.value.set_style(style)?;
            let bar = lay::bar(i);
            let w = sysmon::fill_width(bar.w, row.fraction);
            view.fill.set_frame(Rect::new(bar.x, bar.y, w, bar.h), bar.h / 2.0, k)?;
            view.fill.sprite.SetIsVisible(w > 0.0)?;
            view.fill.set_fill(rgba(sysmon::row_color(s.accent, row)))?;
        }
        Ok(())
    }
}
