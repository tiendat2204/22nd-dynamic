//! System Monitor page: pure, shared by both apps, so the sampling rule and
//! the rows' text are tested once on every host.

use crate::layout::{Mode, Page};
use crate::look;

/// CPU at or above this fraction is drawn in the warning colour.
pub const CPU_WARN: f32 = 0.85;
/// RAM at or above this fraction is drawn in the warning colour.
pub const RAM_WARN: f32 = 0.88;
/// Battery at or below this percent (and not charging) is drawn in the warning colour.
pub const BATTERY_WARN: u8 = 15;

/// One CPU / RAM sample (`dyn_core::LoadSample` without the dependency).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// Busy fraction, 0..=1.
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// What the System page shows: the latest sample (none until sampling has
/// produced one) and the battery (none on a desktop).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub load: Option<Load>,
    pub battery: Option<Battery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Ram,
    Battery,
    /// An AI usage window (`crate::quota::rows`).
    Quota(dyn_core::quota::Provider, dyn_core::quota::WindowKind),
}

impl Metric {
    /// i18n key of the row's name.
    pub fn key(self) -> &'static str {
        match self {
            Metric::Cpu => "monitor.cpu",
            Metric::Ram => "monitor.ram",
            Metric::Battery => "monitor.battery",
            Metric::Quota(p, k) => crate::quota::metric_key(p, k),
        }
    }
}

/// One row of the page: its bar fraction, its value text and whether it is in
/// the warning range.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub metric: Metric,
    /// Bar fill, 0..=1.
    pub fraction: f32,
    pub value: String,
    pub warn: bool,
    /// Bar and value colour that overrides the accent / warning red (the quota rows' orange
    /// and red); `None` for the usual colours.
    pub tint: Option<(f64, f64, f64)>,
}

/// Shown while there is no sample yet.
pub const NO_VALUE: &str = "—";

const GIB: f64 = (1u64 << 30) as f64;

/// "37%" for a busy fraction.
pub fn percent_text(fraction: f32) -> String {
    format!("{}%", percent(fraction))
}

/// Whole percent of a fraction, clamped to 0..=100.
pub fn percent(fraction: f32) -> u32 {
    if fraction.is_finite() {
        (f64::from(fraction) * 100.0).round().clamp(0.0, 100.0) as u32
    } else {
        0
    }
}

/// Used fraction of the memory, 0 without a total.
pub fn ram_fraction(l: &Load) -> f32 {
    if l.mem_total == 0 {
        0.0
    } else {
        (l.mem_used as f64 / l.mem_total as f64).clamp(0.0, 1.0) as f32
    }
}

/// "51% · 8.0 / 15.7 GB" (percent, used / total in GiB).
pub fn ram_text(l: &Load) -> String {
    format!("{} · {:.1} / {:.1} GB", percent_text(ram_fraction(l)), l.mem_used as f64 / GIB, l.mem_total as f64 / GIB)
}

/// "85%", with the charging bolt in front while charging ("⚡85%", as the idle pill).
pub fn battery_text(b: &Battery) -> String {
    format!("{}{}%", if b.charging { "⚡" } else { "" }, b.percent.min(100))
}

/// The page's rows: CPU, RAM, and the battery when there is one.
pub fn rows(r: &Reading) -> Vec<Row> {
    let mut rows = Vec::with_capacity(3);
    rows.push(match r.load {
        Some(l) => Row {
            metric: Metric::Cpu,
            fraction: l.cpu.clamp(0.0, 1.0),
            value: percent_text(l.cpu),
            warn: l.cpu >= CPU_WARN,
            tint: None,
        },
        None => Row { metric: Metric::Cpu, fraction: 0.0, value: NO_VALUE.into(), warn: false, tint: None },
    });
    rows.push(match r.load {
        Some(l) => Row {
            metric: Metric::Ram,
            fraction: ram_fraction(&l),
            value: ram_text(&l),
            warn: ram_fraction(&l) >= RAM_WARN,
            tint: None,
        },
        None => Row { metric: Metric::Ram, fraction: 0.0, value: NO_VALUE.into(), warn: false, tint: None },
    });
    if let Some(b) = r.battery {
        rows.push(Row {
            metric: Metric::Battery,
            fraction: f32::from(b.percent.min(100)) / 100.0,
            value: battery_text(&b),
            warn: !b.charging && b.percent <= BATTERY_WARN,
            tint: None,
        });
    }
    rows
}

/// A fill is at least this wide (DIPs) when there is anything to show.
pub const MIN_FILL: f32 = 4.0;

/// Width of the bar's filled part: `fraction` of the track, at least
/// [`MIN_FILL`] when above zero, never wider than the track.
pub fn fill_width(track_w: f32, fraction: f32) -> f32 {
    if !fraction.is_finite() || fraction <= 0.0 {
        return 0.0;
    }
    (track_w * fraction.min(1.0)).max(MIN_FILL).min(track_w)
}

/// Bar fill colour (sRGB + alpha): the warning red, else neutral white like
/// the progress bar (`look::progress_fill`: the artwork accent never tints it).
pub fn bar_color(accent: Option<(f64, f64, f64)>, warn: bool) -> (f64, f64, f64, f64) {
    if warn {
        let (r, g, b) = look::SYSTEM_RED;
        (r, g, b, 1.0)
    } else {
        look::progress_fill(accent, true)
    }
}

/// A row's bar fill colour: its own tint, else [`bar_color`].
pub fn row_color(accent: Option<(f64, f64, f64)>, row: &Row) -> (f64, f64, f64, f64) {
    match row.tint {
        Some((r, g, b)) => (r, g, b, 1.0),
        None => bar_color(accent, row.warn),
    }
}

/// A row's value text colour when it is not the plain label colour: its tint, else the
/// warning red while `warn`.
pub fn value_color(row: &Row) -> Option<(f64, f64, f64, f64)> {
    match row.tint {
        Some((r, g, b)) => Some((r, g, b, 1.0)),
        None => row.warn.then(|| bar_color(None, true)),
    }
}

/// A value split for drawing: the headline (Primary) and its detail
/// (Secondary), Rex's "number first" — "51%" + "8.0 / 15.7 GB" (after
/// " · "), or a charging battery's "82%" + `charging` ("Charging", in the
/// page's language) instead of the idle pill's bolt.
pub fn value_parts<'a>(value: &'a str, charging: &'a str) -> (&'a str, Option<&'a str>) {
    if let Some(head) = value.strip_prefix('⚡') {
        return (head, Some(charging));
    }
    match value.split_once(" · ") {
        Some((head, detail)) => (head, Some(detail)),
        None => (value, None),
    }
}

// ------------------------------------------------------------------ sampling

/// The System page is on screen: the island is expanded on it (an activity over
/// it, a collapsed island or another page hide it).
pub fn system_page_visible(mode: Mode, page: Page) -> bool {
    mode == Mode::Expanded && page == Page::System
}

/// CPU / RAM sampling (every 2 s) is wanted only while something shows it: the
/// floating idle pill with "CPU & RAM" on (`idle_pill_shows_load`), or the System
/// page (`page_visible`) — and never while the island is hidden (a fullscreen app).
pub fn wants_load_sampling(idle_pill_shows_load: bool, page_visible: bool, hidden: bool) -> bool {
    !hidden && (idle_pill_shows_load || page_visible)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(cpu: f32, used_gib: f64, total_gib: f64) -> Load {
        Load { cpu, mem_used: (used_gib * GIB) as u64, mem_total: (total_gib * GIB) as u64 }
    }

    #[test]
    fn percent_is_whole_and_clamped() {
        assert_eq!(percent_text(0.374), "37%");
        assert_eq!(percent_text(0.376), "38%");
        assert_eq!(percent_text(1.7), "100%");
        assert_eq!(percent_text(-0.2), "0%");
        assert_eq!(percent_text(f32::NAN), "0%");
    }

    #[test]
    fn ram_text_shows_percent_and_gigabytes() {
        assert_eq!(ram_text(&load(0.0, 8.0, 16.0)), "50% · 8.0 / 16.0 GB");
        assert_eq!(ram_text(&load(0.0, 7.94, 15.73)), "50% · 7.9 / 15.7 GB");
        // No total (the first sample failed): no division by zero.
        assert_eq!(ram_text(&Load::default()), "0% · 0.0 / 0.0 GB");
        assert_eq!(ram_fraction(&Load { cpu: 0.0, mem_used: 5, mem_total: 0 }), 0.0);
        // Used above total (a racy read) stays a full bar.
        assert_eq!(ram_fraction(&Load { cpu: 0.0, mem_used: 20, mem_total: 10 }), 1.0);
    }

    #[test]
    fn battery_text_marks_charging() {
        assert_eq!(battery_text(&Battery { percent: 85, charging: false }), "85%");
        assert_eq!(battery_text(&Battery { percent: 40, charging: true }), "⚡40%");
        assert_eq!(battery_text(&Battery { percent: 200, charging: false }), "100%");
    }

    #[test]
    fn values_split_into_headline_and_detail() {
        assert_eq!(value_parts("51% · 8.0 / 15.7 GB", "Charging"), ("51%", Some("8.0 / 15.7 GB")));
        assert_eq!(value_parts("37%", "Charging"), ("37%", None));
        assert_eq!(value_parts(NO_VALUE, "Charging"), (NO_VALUE, None));
        let b = battery_text(&Battery { percent: 82, charging: true });
        assert_eq!(value_parts(&b, "Đang sạc"), ("82%", Some("Đang sạc")));
    }

    #[test]
    fn rows_without_a_sample_are_dashes() {
        let r = rows(&Reading::default());
        assert_eq!(r.iter().map(|r| r.metric).collect::<Vec<_>>(), [Metric::Cpu, Metric::Ram]);
        assert!(r.iter().all(|r| r.value == NO_VALUE && r.fraction == 0.0 && !r.warn));
    }

    #[test]
    fn rows_carry_the_sample() {
        let reading = Reading { load: Some(load(0.37, 8.0, 16.0)), battery: Some(Battery { percent: 80, charging: false }) };
        let r = rows(&reading);
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].metric, r[0].value.as_str()), (Metric::Cpu, "37%"));
        assert!((r[0].fraction - 0.37).abs() < 1e-6);
        assert_eq!((r[1].metric, r[1].value.as_str()), (Metric::Ram, "50% · 8.0 / 16.0 GB"));
        assert!((r[1].fraction - 0.5).abs() < 1e-6);
        assert_eq!((r[2].metric, r[2].value.as_str()), (Metric::Battery, "80%"));
        assert!((r[2].fraction - 0.8).abs() < 1e-6);
        // The row count is what `layout::PageState::battery` sizes the page for.
        assert_eq!(rows(&Reading { battery: None, ..reading }).len(), 2);
    }

    #[test]
    fn warnings_start_at_the_thresholds() {
        let at = |cpu: f32, ram: f64| rows(&Reading { load: Some(load(cpu, ram, 100.0)), battery: None });
        assert!(!at(0.84, 87.0)[0].warn && !at(0.84, 87.0)[1].warn);
        assert!(at(0.85, 88.0)[0].warn && at(0.85, 88.0)[1].warn);
        let batt = |percent, charging| {
            rows(&Reading { load: None, battery: Some(Battery { percent, charging }) })[2].warn
        };
        assert!(batt(15, false));
        assert!(!batt(16, false));
        assert!(!batt(5, true), "charging is not a warning");
    }

    #[test]
    fn the_fill_is_a_share_of_the_track_with_a_visible_minimum() {
        assert_eq!(fill_width(376.0, 0.0), 0.0);
        assert_eq!(fill_width(376.0, 0.5), 188.0);
        assert_eq!(fill_width(376.0, 1.0), 376.0);
        assert_eq!(fill_width(376.0, 0.001), MIN_FILL, "a tiny share still shows");
        assert_eq!(fill_width(376.0, 2.0), 376.0, "clamped");
        assert_eq!(fill_width(376.0, f32::NAN), 0.0);
        assert_eq!(fill_width(2.0, 1.0), 2.0, "never wider than the track");
    }

    #[test]
    fn the_bar_is_neutral_or_the_warning_red() {
        let accent = Some((0.2, 0.4, 0.9));
        assert_eq!(bar_color(accent, true), (1.0, 0.271, 0.227, 1.0));
        assert_eq!(bar_color(None, true), bar_color(accent, true));
        assert_eq!(bar_color(accent, false), look::progress_fill(accent, true));
        // Neutral white with or without an accent.
        assert_eq!(bar_color(None, false), look::progress_fill(None, true));
        assert_eq!(bar_color(accent, false), (1.0, 1.0, 1.0, look::Label::Primary.alpha()));
    }

    #[test]
    fn the_page_is_visible_only_expanded_on_system() {
        assert!(system_page_visible(Mode::Expanded, Page::System));
        for page in [Page::Media, Page::Shelf, Page::Timer] {
            assert!(!system_page_visible(Mode::Expanded, page));
        }
        for mode in [Mode::Idle, Mode::Compact, Mode::Activity] {
            assert!(!system_page_visible(mode, Page::System), "{mode:?}");
        }
    }

    #[test]
    fn sampling_runs_for_the_idle_pill_or_the_visible_page() {
        assert!(!wants_load_sampling(false, false, false), "nothing shows it");
        assert!(wants_load_sampling(true, false, false), "the idle pill");
        assert!(wants_load_sampling(false, true, false), "the System page");
        assert!(wants_load_sampling(true, true, false));
        // Hidden for a fullscreen app: never.
        assert!(!wants_load_sampling(true, true, true));
        assert!(!wants_load_sampling(false, true, true));
    }

    #[test]
    fn switching_away_from_the_page_stops_sampling() {
        let wants = |mode, page| wants_load_sampling(false, system_page_visible(mode, page), false);
        assert!(wants(Mode::Expanded, Page::System));
        assert!(!wants(Mode::Expanded, Page::Media), "another tab");
        assert!(!wants(Mode::Activity, Page::System), "an activity covers the page");
        assert!(!wants(Mode::Compact, Page::System), "the island collapsed");
    }
}
