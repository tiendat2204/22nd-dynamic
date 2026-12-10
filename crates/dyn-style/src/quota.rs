//! AI quota glance (`ai_quota.*`): what the idle ring, the System page rows and the alert
//! cards show for Claude Code / Codex usage (`dyn_core::quota`). Pure and shared, so both apps
//! say the same thing and only draw it.
//!
//! Colours are Apple's system colours: green while normal, orange from the warning threshold
//! (80 % by default), red from the critical one (95 %).

use dyn_core::quota::{self, Level, Provider, QuotaNotice, QuotaReading, Source, Thresholds, WindowKind};
use dyn_settings::i18n::t_in;
use dyn_settings::Language;

use crate::look;
use crate::status::Status;
use crate::sysmon::{Metric, Row, NO_VALUE};

/// Separator between the parts of a value line.
pub const SEP: &str = " · ";

/// The ring / bar colour for a level.
pub fn level_rgb(level: Level) -> (f64, f64, f64) {
    match level {
        Level::Normal => look::SYSTEM_GREEN,
        Level::Warning => look::SYSTEM_ORANGE,
        Level::Critical => look::SYSTEM_RED,
    }
}

/// A compact countdown: "1h 12m", "3d 4h", "12m", "<1m" (localised units).
pub fn duration_text(lang: Language, secs: i64) -> String {
    let secs = secs.max(0);
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    let fill = |key: &'static str| {
        t_in(lang, key).replace("{d}", &d.to_string()).replace("{h}", &h.to_string()).replace("{m}", &m.to_string())
    };
    if d > 0 {
        fill("quota.dur.dh")
    } else if h > 0 {
        fill("quota.dur.hm")
    } else if m > 0 {
        fill("quota.dur.m")
    } else {
        t_in(lang, "quota.dur.lt1m").to_string()
    }
}

/// "resets in 1h 12m" for a window resetting at `resets_at` (Unix seconds), seen at `now`.
pub fn resets_text(lang: Language, resets_at: i64, now: i64) -> String {
    t_in(lang, "quota.resets_in").replace("{n}", &duration_text(lang, quota::seconds_left(resets_at, now)))
}

/// "350k", "1.2M": a token count.
pub fn tokens_short(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{}k", (n as f64 / 1_000.0).round() as u64),
        _ => {
            let m = n as f64 / 1_000_000.0;
            if m < 10.0 {
                format!("{m:.1}M")
            } else {
                format!("{}M", m.round() as u64)
            }
        }
    }
}

/// i18n key of a window's name ("5-hour", "Weekly").
pub fn window_key(kind: WindowKind) -> &'static str {
    match kind {
        WindowKind::FiveHour => "quota.five_hour",
        WindowKind::Weekly => "quota.weekly",
    }
}

/// i18n key of a System page row name ("Claude · 5h").
pub fn metric_key(provider: Provider, kind: WindowKind) -> &'static str {
    match (provider, kind) {
        (Provider::Claude, WindowKind::FiveHour) => "monitor.claude_5h",
        (Provider::Claude, WindowKind::Weekly) => "monitor.claude_week",
        (Provider::Codex, WindowKind::FiveHour) => "monitor.codex_5h",
        (Provider::Codex, WindowKind::Weekly) => "monitor.codex_week",
    }
}

// ------------------------------------------------------------------ idle ring

/// Below this used fraction the idle ring stays hidden (nothing worth a glance).
pub const RING_MIN: f32 = 0.5;

/// The compact ring glyph: an activity ring from 12 o'clock, its colour, and the percent
/// beside it (from the warning threshold, or while hovered).
#[derive(Clone, Debug, PartialEq)]
pub struct IdleRing {
    /// Arc fill, 0..=1.
    pub fraction: f32,
    pub rgb: (f64, f64, f64),
    pub label: Option<String>,
}

/// The fullest known window across `readings` (`None`: nothing measured).
pub fn fullest(readings: &[QuotaReading]) -> Option<(Provider, quota::QuotaWindow)> {
    readings
        .iter()
        .filter_map(|r| r.headline().map(|w| (r.provider, *w)))
        .fold(None, |best: Option<(Provider, quota::QuotaWindow)>, x| match best {
            Some(b) if b.1.used >= x.1.used => Some(b),
            _ => Some(x),
        })
}

/// The idle island's ring for `readings`: the fullest window, shown from [`RING_MIN`] (or
/// always while `hovered`); the percent beside it from the warning threshold or while hovered.
pub fn idle_ring(readings: &[QuotaReading], th: &Thresholds, hovered: bool) -> Option<IdleRing> {
    let (_, w) = fullest(readings)?;
    let used = w.used?;
    if used < RING_MIN && !hovered {
        return None;
    }
    let level = th.level(Some(used));
    let label = (hovered || level >= Level::Warning).then(|| format!("{}%", quota::percent(Some(used)).unwrap_or(0)));
    Some(IdleRing { fraction: used.clamp(0.0, 1.0), rgb: level_rgb(level), label })
}

// ------------------------------------------------------------------ System page rows

/// Most quota rows the System page shows (two providers × two windows).
pub const MAX_ROWS: usize = 4;

/// The System page's rows for `readings` (Claude first, the 5-hour window before the weekly):
/// "82% · resets in 1h 12m"; a local estimate reads "1.2M tokens · resets in 2h 3m · estimate"
/// with an empty bar. Normal rows take the accent like the other bars; warning / critical
/// ones are orange / red.
pub fn rows(readings: &[QuotaReading], th: &Thresholds, lang: Language, now: i64) -> Vec<Row> {
    let mut rs: Vec<&QuotaReading> = readings.iter().collect();
    rs.sort_by_key(|r| r.provider);
    let mut out = Vec::new();
    for r in rs {
        let mut ws = r.windows.clone();
        ws.sort_by_key(|w| w.kind);
        for w in ws {
            let mut parts: Vec<String> = Vec::new();
            match (quota::percent(w.used), w.tokens) {
                (Some(p), _) => parts.push(format!("{p}%")),
                (None, Some(t)) => parts.push(t_in(lang, "quota.tokens").replace("{n}", &tokens_short(t))),
                (None, None) => parts.push(NO_VALUE.into()),
            }
            if let Some(at) = w.resets_at {
                parts.push(resets_text(lang, at, now));
            }
            if r.source.is_estimate() {
                parts.push(t_in(lang, "quota.estimate").into());
            }
            let level = th.level(w.used);
            out.push(Row {
                metric: Metric::Quota(r.provider, w.kind),
                fraction: w.used.filter(|u| u.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0),
                value: parts.join(SEP),
                warn: level == Level::Critical,
                tint: (level > Level::Normal).then(|| level_rgb(level)),
            });
        }
    }
    out.truncate(MAX_ROWS);
    out
}

/// One provider's status line for the Studio: "5-hour 82% · resets in 1h 12m · Weekly 40%".
pub fn status_line(r: &QuotaReading, lang: Language, now: i64) -> String {
    let mut ws = r.windows.clone();
    ws.sort_by_key(|w| w.kind);
    let parts: Vec<String> = ws
        .iter()
        .map(|w| {
            let amount = match (quota::percent(w.used), w.tokens) {
                (Some(p), _) => format!("{p}%"),
                (None, Some(t)) => t_in(lang, "quota.tokens").replace("{n}", &tokens_short(t)),
                (None, None) => NO_VALUE.into(),
            };
            let mut s = format!("{} {amount}", t_in(lang, window_key(w.kind)));
            if let Some(at) = w.resets_at {
                s.push_str(SEP);
                s.push_str(&resets_text(lang, at, now));
            }
            s
        })
        .collect();
    let mut line = parts.join(SEP);
    if r.source.is_estimate() && !line.is_empty() {
        line.push_str(SEP);
        line.push_str(t_in(lang, "quota.estimate"));
    }
    if r.source == Source::LoginRefused {
        if !line.is_empty() {
            line.push_str(SEP);
        }
        line.push_str(t_in(lang, "quota.login_refused"));
    }
    line
}

// ------------------------------------------------------------------ alert card

/// SF Symbol of a warning crossing (Windows maps the icons in `icons.rs`, and its alert
/// card reads the status from the icon).
pub const ICON_HIGH: &str = "gauge.high";
/// SF Symbol of a critical crossing.
pub const ICON_CRITICAL: &str = "exclamationmark.triangle.fill";
/// SF Symbol of a reset alert.
pub const ICON_RESET: &str = "arrow.counterclockwise";

/// An alert's card: icon, Rex status, title ("Claude at 82%") and subtitle
/// ("5-hour · resets in 1h 12m").
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub icon: &'static str,
    pub status: Status,
    pub title: String,
    pub subtitle: String,
}

/// The card for a quota alert: a crossing wants attention (Blocked: warning; Error: critical),
/// a reset is good news (Done).
pub fn card(n: &QuotaNotice, lang: Language, now: i64) -> Card {
    match n {
        QuotaNotice::Crossed { provider, kind, level, percent, resets_at } => {
            let mut subtitle = t_in(lang, window_key(*kind)).to_string();
            if let Some(at) = resets_at {
                subtitle.push_str(SEP);
                subtitle.push_str(&resets_text(lang, *at, now));
            }
            let critical = *level >= Level::Critical;
            Card {
                icon: if critical { ICON_CRITICAL } else { ICON_HIGH },
                status: if critical { Status::Error } else { Status::Blocked },
                title: t_in(lang, "island.notice.quota_used").replace("{p}", provider.name()).replace("{n}", &percent.to_string()),
                subtitle,
            }
        }
        QuotaNotice::Reset { provider, kind } => Card {
            icon: ICON_RESET,
            status: Status::Done,
            title: t_in(lang, "island.notice.quota_reset").replace("{p}", provider.name()),
            subtitle: t_in(lang, window_key(*kind)).to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::quota::QuotaWindow;

    const NOW: i64 = 1_796_911_500;

    fn win(kind: WindowKind, used: Option<f32>, resets_in: Option<i64>) -> QuotaWindow {
        QuotaWindow { kind, used, resets_at: resets_in.map(|s| NOW + s), tokens: None }
    }

    fn claude(windows: Vec<QuotaWindow>) -> QuotaReading {
        QuotaReading { provider: Provider::Claude, source: Source::Account, windows }
    }

    #[test]
    fn durations_read_compactly_in_every_language() {
        assert_eq!(duration_text(Language::En, 72 * 60), "1h 12m");
        assert_eq!(duration_text(Language::En, 3 * 86_400 + 4 * 3600 + 59), "3d 4h");
        assert_eq!(duration_text(Language::En, 12 * 60 + 30), "12m");
        assert_eq!(duration_text(Language::En, 30), "<1m");
        assert_eq!(duration_text(Language::En, -5), "<1m");
        assert_eq!(duration_text(Language::Vi, 72 * 60), "1 giờ 12 phút");
        assert_eq!(duration_text(Language::Zh, 72 * 60), "1小时12分");
        assert_eq!(resets_text(Language::En, NOW + 72 * 60, NOW), "resets in 1h 12m");
        assert_eq!(resets_text(Language::Zh, NOW + 600, NOW), "10分钟后重置");
    }

    #[test]
    fn colours_are_apple_system_colours() {
        assert_eq!(level_rgb(Level::Normal), look::SYSTEM_GREEN);
        assert_eq!(level_rgb(Level::Warning), look::SYSTEM_ORANGE);
        assert_eq!(level_rgb(Level::Critical), look::SYSTEM_RED);
    }

    #[test]
    fn tokens_shorten() {
        assert_eq!(tokens_short(950), "950");
        assert_eq!(tokens_short(350_400), "350k");
        assert_eq!(tokens_short(1_234_567), "1.2M");
        assert_eq!(tokens_short(45_600_000), "46M");
    }

    #[test]
    fn idle_ring_shows_from_half_and_labels_from_warning() {
        let th = Thresholds::default();
        let low = [claude(vec![win(WindowKind::FiveHour, Some(0.3), None)])];
        assert_eq!(idle_ring(&low, &th, false), None);
        let hover = idle_ring(&low, &th, true).unwrap();
        assert_eq!((hover.label.as_deref(), hover.rgb), (Some("30%"), look::SYSTEM_GREEN));
        let mid = [claude(vec![win(WindowKind::FiveHour, Some(0.6), None)])];
        assert_eq!(idle_ring(&mid, &th, false).unwrap().label, None, "ring only below warning");
        let codex = QuotaReading { provider: Provider::Codex, source: Source::SessionLog, windows: vec![win(WindowKind::Weekly, Some(0.96), None)] };
        let both = [mid[0].clone(), codex];
        let r = idle_ring(&both, &th, false).unwrap();
        assert_eq!((r.fraction, r.label.as_deref(), r.rgb), (0.96, Some("96%"), look::SYSTEM_RED));
        let over = [claude(vec![win(WindowKind::FiveHour, Some(1.3), None)])];
        assert_eq!(idle_ring(&over, &th, false).unwrap().fraction, 1.0);
        // A local estimate has no percentage: no ring.
        let est = [quota::local_estimate(&[quota::UsageEntry { at: NOW, tokens: 9, key: String::new() }], NOW + 1)];
        assert_eq!(idle_ring(&est, &th, true), None);
    }

    #[test]
    fn rows_name_each_window_with_its_reset() {
        let th = Thresholds::default();
        let codex = QuotaReading { provider: Provider::Codex, source: Source::SessionLog, windows: vec![win(WindowKind::FiveHour, Some(0.1), None)] };
        let c = claude(vec![win(WindowKind::Weekly, Some(0.4), Some(3 * 86_400)), win(WindowKind::FiveHour, Some(0.82), Some(72 * 60))]);
        let rs = rows(&[codex, c], &th, Language::En, NOW);
        assert_eq!(rs.len(), 3);
        assert_eq!(rs[0].metric, Metric::Quota(Provider::Claude, WindowKind::FiveHour));
        assert_eq!(rs[0].value, "82% · resets in 1h 12m");
        assert_eq!((rs[0].tint, rs[0].warn), (Some(look::SYSTEM_ORANGE), false));
        assert_eq!(rs[1].value, "40% · resets in 3d 0h");
        assert_eq!(rs[1].tint, None, "normal rows take the accent");
        assert_eq!((rs[2].metric, rs[2].value.as_str()), (Metric::Quota(Provider::Codex, WindowKind::FiveHour), "10%"));
        let est = quota::local_estimate(&[quota::UsageEntry { at: NOW - 3600, tokens: 1_234_567, key: String::new() }], NOW);
        let r = &rows(&[est], &th, Language::En, NOW)[0];
        assert_eq!(r.value, "1.2M tokens · resets in 3h 55m · estimate");
        assert_eq!(r.fraction, 0.0);
        assert!(rows(&[QuotaReading::empty(Provider::Claude)], &th, Language::En, NOW).is_empty());
        for (p, k) in [(Provider::Claude, WindowKind::FiveHour), (Provider::Codex, WindowKind::Weekly)] {
            assert!(dyn_settings::i18n::has_key(metric_key(p, k)));
        }
    }

    #[test]
    fn status_line_lists_both_windows() {
        let c = claude(vec![win(WindowKind::Weekly, Some(0.4), None), win(WindowKind::FiveHour, Some(0.82), Some(72 * 60))]);
        assert_eq!(status_line(&c, Language::En, NOW), "5-hour 82% · resets in 1h 12m · Weekly 40%");
        assert_eq!(status_line(&QuotaReading::empty(Provider::Codex), Language::En, NOW), "");
        let refused = QuotaReading { source: Source::LoginRefused, ..QuotaReading::empty(Provider::Claude) };
        assert_eq!(status_line(&refused, Language::En, NOW), "Access to the Claude sign-in was refused. Press Refresh to try again.");
    }

    #[test]
    fn cards_read_like_the_other_alerts() {
        let n = QuotaNotice::Crossed { provider: Provider::Claude, kind: WindowKind::FiveHour, level: Level::Warning, percent: 82, resets_at: Some(NOW + 72 * 60) };
        let c = card(&n, Language::En, NOW);
        assert_eq!((c.title.as_str(), c.subtitle.as_str(), c.status), ("Claude at 82%", "5-hour · resets in 1h 12m", Status::Blocked));
        let n = QuotaNotice::Crossed { provider: Provider::Codex, kind: WindowKind::Weekly, level: Level::Critical, percent: 97, resets_at: None };
        assert_eq!(card(&n, Language::Vi, NOW).status, Status::Error);
        assert_eq!(card(&n, Language::Vi, NOW).title, "Codex đã dùng 97%");
        let r = card(&QuotaNotice::Reset { provider: Provider::Claude, kind: WindowKind::Weekly }, Language::Zh, NOW);
        assert_eq!((r.title.as_str(), r.subtitle.as_str(), r.status, r.icon), ("Claude 额度已重置", "每周", Status::Done, ICON_RESET));
    }
}
