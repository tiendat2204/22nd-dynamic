//! What the Wave C activities say (pure, unit-tested): the "Up Next" peek and
//! when it may show, the download pill and its "Downloaded" card, the system
//! notice cards, and the idle pill's Keep Awake / weather glance. The island
//! draws them with its existing parts (activity pill, alert card, idle text);
//! the controller and `system.rs` decide when.

use dyn_core::download::{DownloadEvent, DownloadState};
use dyn_core::notice::SysNotice;
use dyn_core::weather::WeatherNow;
use dyn_settings::i18n::t_in;
use dyn_settings::Language;
use dyn_style::look::{SYSTEM_GREEN, SYSTEM_ORANGE, SYSTEM_RED};

use crate::island::Activity;
use crate::layout::Mode;

// ---------------------------------------------------------------- Up Next

/// How long the widened "title · artist" pill stays (Apple's track peek).
pub const PEEK_SECS: f64 = 2.5;
/// A track change this soon after the user pressed next / previous on the
/// island is the user's own: no peek (they are looking at it already).
pub const USER_SKIP_SECS: f64 = 4.0;

/// What the peek decision looks at besides the track keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeekGate {
    /// The island's mode now.
    pub mode: Mode,
    /// Hidden (fullscreen auto-hide, the tray's Hide island).
    pub hidden: bool,
    /// The new track plays.
    pub playing: bool,
    /// Seconds since the user pressed next / previous on the island, if ever.
    pub since_user_skip: Option<f64>,
}

/// A new track (`old` → `new`, `NowPlaying::track_key`s) gets the peek: a real
/// change from one track to another (not the first track, not a track going
/// away), playing, on the resting island (compact or idle: not expanded,
/// not under an activity), visible, and not a skip the user just made on
/// the island.
pub fn peek_wanted(old: Option<&str>, new: Option<&str>, g: PeekGate) -> bool {
    let changed = matches!((old, new), (Some(o), Some(n)) if o != n);
    let resting = matches!(g.mode, Mode::Compact | Mode::Idle);
    let own_skip = g.since_user_skip.is_some_and(|s| (0.0..USER_SKIP_SECS).contains(&s));
    changed && resting && !g.hidden && g.playing && !own_skip
}

/// The peek pill is wider than the plain compact pill (250), so it reads as
/// the pill widening to announce the track, even for a short name.
pub const PEEK_MIN_W: f32 = 300.0;

/// The peek pill's width: as wide as the text needs (`fit_w`), never
/// narrower than [`PEEK_MIN_W`] (the compact limits cap it later).
pub fn peek_width(fit_w: f32) -> f32 {
    fit_w.max(PEEK_MIN_W)
}

/// "Title · Artist" (either alone when the other is empty; `None` when both are).
pub fn peek_text(title: &str, artist: &str) -> Option<String> {
    match (title.trim(), artist.trim()) {
        ("", "") => None,
        (t, "") => Some(t.to_string()),
        ("", a) => Some(a.to_string()),
        (t, a) => Some(format!("{t} \u{00B7} {a}")),
    }
}

// ---------------------------------------------------------------- downloads

/// The running download's glyph (`dyn_style::download`, shared with macOS);
/// the island lays an activity with it out as icon · name · bar · value
/// ([`download_parts`]).
pub const DOWNLOAD_ICON: &str = dyn_style::download::ICON;
/// Separates the name from the size in a download without a known total.
const SEP: &str = " \u{00B7} ";

/// The download pill's size: a little wider than the other activities, for
/// the name next to the bar.
pub const DOWNLOAD_SIZE: (f32, f32) = (340.0, 36.0);
/// The value's box ("100%", "12.3 MB").
const DOWNLOAD_VALUE_W: f32 = 58.0;

/// Where the download pill's parts sit (island DIPs): icon, the name
/// (left-aligned), the bar when the total is known, the value on the right.
pub fn download_rects(size: (f32, f32), has_level: bool) -> crate::layout::ActivityRects {
    use crate::layout::Rect;
    let h = size.1;
    // The plain pill's leading / trailing slots (`layout::activity_rects`).
    let slots = crate::layout::activity_rects(size);
    let icon = slots.icon;
    let value = Rect::new(slots.text.right() - DOWNLOAD_VALUE_W, (h - 16.0) / 2.0, DOWNLOAD_VALUE_W, 16.0);
    let text_x = icon.right() + 10.0;
    let end = value.x - 8.0;
    let text_w = if has_level { ((end - text_x) * 0.55).floor() } else { end - text_x };
    let track_x = text_x + text_w + 8.0;
    crate::layout::ActivityRects {
        icon,
        text: Rect::new(text_x, (h - 16.0) / 2.0, text_w, 16.0),
        track: Rect::new(track_x, (h - 5.0) / 2.0, (end - track_x).max(0.0), 5.0),
        value,
    }
}

/// "512 B", "38 KB", "12.3 MB", "1.24 GB" (Explorer's powers of 1024).
pub fn fmt_bytes(b: u64) -> String {
    dyn_style::download::bytes_label(b, dyn_style::download::Units::Binary)
}

fn download_name(ev: &DownloadEvent, lang: Language) -> String {
    let unnamed = t_in(lang, dyn_style::download::UNNAMED_KEY);
    dyn_style::download::short_name(dyn_style::download::name(&ev.name, unnamed), dyn_style::download::NAME_MAX)
}

/// The pill of a running download: the name with a level bar while the
/// total is known (Safari, Firefox with a size), else the name and the bytes
/// so far. `None` for an end state (`Done` / `Cancelled`).
pub fn download_activity(ev: &DownloadEvent, lang: Language) -> Option<Activity> {
    if matches!(ev.state, DownloadState::Done | DownloadState::Cancelled) {
        return None;
    }
    let name = download_name(ev, lang);
    let (text, level) = match ev.progress.filter(|p| p.is_finite()) {
        Some(p) => (name, Some(p.clamp(0.0, 1.0))),
        None if ev.bytes > 0 => (format!("{name}{SEP}{}", fmt_bytes(ev.bytes)), None),
        None => (name, None),
    };
    Some(Activity { icon: DOWNLOAD_ICON.into(), text, level, tint: dyn_style::download::TINT, command: None, id: 0 })
}

/// The download pill's name and trailing value: "45%" with a level, the
/// size without one ("12.3 MB"), or nothing yet.
pub fn download_parts(a: &Activity) -> (String, String) {
    match a.level {
        Some(l) => (a.text.clone(), dyn_style::download::percent_label(l)),
        None => match a.text.rsplit_once(SEP) {
            Some((name, size)) => (name.to_string(), size.to_string()),
            None => (a.text.clone(), String::new()),
        },
    }
}

/// The "Downloaded · report.pdf" card (`dyn_style::download::DONE_CARD`:
/// `Status::Done`'s checkmark; a click shows the file in its folder).
pub fn download_done(ev: &DownloadEvent, lang: Language) -> Activity {
    let card = dyn_style::download::DONE_CARD;
    let (r, g, b, _) = card.status.tint();
    Activity {
        icon: card.icon.into(),
        text: format!(
            "{}{SEP}{}",
            t_in(lang, card.title_key),
            dyn_style::download::done_subtitle(&download_name(ev, lang), t_in(lang, dyn_style::download::REVEAL_KEY))
        ),
        level: None,
        tint: (r, g, b),
        command: None, id: 0,
    }
}

// ---------------------------------------------------------------- developer

/// The "long command finished" card (`dyn_style::dev::command_card`) as the
/// compact command card: "cargo build" in mono over "Finished · api", the
/// duration trailing. `hint`: a click jumps to its Rex block; `logos`:
/// Studio's "Show brand logos" (the tool's logo, the status as its badge).
pub fn command_activity(ev: &dyn_core::dev::CommandEvent, lang: Language, hint: bool, logos: bool) -> Activity {
    let card = dyn_style::dev::command_card(ev, |k| t_in(lang, k));
    let logo = dyn_style::logo::for_command(&ev.name).filter(|_| logos).map(|l| l.token());
    card_activity(card, CardHints { focus: hint, open: false }, false, logo)
}

/// What a click on a command card does (the hint glyph at its second row's end).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardHints {
    /// Jumps to its Rex block.
    pub focus: bool,
    /// Opens the file its first error names.
    pub open: bool,
}

/// A `dyn_style::dev` card as the compact command card; `live`: the running
/// card (fixed width, the neutral working tint, texts updated in place).
pub fn card_activity(card: dyn_style::dev::Card, hints: CardHints, live: bool, logo: Option<String>) -> Activity {
    let (r, g, b, _) = card.status.tint();
    Activity {
        icon: card.icon.into(),
        text: card.title,
        level: None,
        tint: if live { dyn_style::dev::running_tint() } else { (r, g, b) },
        command: Some(crate::island::CommandLook {
            line: card.line,
            trailing: card.trailing,
            hint: hints.focus || hints.open,
            open_hint: hints.open,
            mono_line: card.mono_line,
            progress: card.progress,
            live,
            logo,
        }),
        id: 0,
    }
}

// ---------------------------------------------------------------- system notices

const BLUE: (f64, f64, f64) = (0.35, 0.65, 1.0);

/// The alert card of a system notice: its glyph, "title · subtitle" and tint
/// (`polish::alert_for` reads the card from the glyph).
pub fn notice_activity(n: &SysNotice, lang: Language) -> Activity {
    let t = |k: &'static str| t_in(lang, k).to_string();
    let (icon, text, tint) = match n {
        SysNotice::OutputChanged { name } => {
            let name = if name.trim().is_empty() { t("island.output") } else { crate::system::short(name.trim(), 32) };
            (dyn_core::notice::output_symbol(&name), format!("{name}{SEP}{}", t("island.notice.output")), BLUE)
        }
        SysNotice::MicMuted(true) => ("mic.slash.fill", t("island.notice.mic_muted"), SYSTEM_RED),
        SysNotice::MicMuted(false) => ("mic.fill", t("island.notice.mic_on"), SYSTEM_GREEN),
        SysNotice::BatteryLow { percent, threshold } => (
            "battery.25",
            format!("{}{SEP}{}", t("island.notice.battery_low"), t("island.notice.battery_left").replace("{n}", &percent.to_string())),
            if *threshold <= 10 { SYSTEM_RED } else { SYSTEM_ORANGE },
        ),
        SysNotice::BatteryFull => ("battery.100", format!("{}{SEP}100%", t("island.notice.battery_full")), SYSTEM_GREEN),
        SysNotice::ChargingWatts(w) => ("bolt.fill", format!("{}{SEP}{w} W", t("island.notice.charging")), SYSTEM_GREEN),
        SysNotice::Network { online: false } => {
            ("network.slash", format!("{}{SEP}{}", t("island.notice.offline"), t("island.notice.offline.desc")), SYSTEM_RED)
        }
        SysNotice::Network { online: true } => {
            ("network", format!("{}{SEP}{}", t("island.notice.online"), t("island.notice.online.desc")), SYSTEM_GREEN)
        }
        // Shared wording (`dyn_style::quota::card`); tinted by its status.
        SysNotice::Quota(q) => {
            let c = dyn_style::quota::card(q, lang, crate::system::unix_now());
            let tint = match c.status {
                dyn_style::status::Status::Error => SYSTEM_RED,
                dyn_style::status::Status::Blocked => SYSTEM_ORANGE,
                _ => SYSTEM_GREEN,
            };
            (c.icon, format!("{}{SEP}{}", c.title, c.subtitle), tint)
        }
        // macOS only (Windows keeps per-app volume itself); worded the same.
        SysNotice::MixerQuiet { name, muted } => (
            if *muted { "speaker.slash.fill" } else { "speaker.wave.1.fill" },
            format!("{name}{SEP}{}", t(if *muted { "island.mixer.cue.muted" } else { "island.mixer.cue.quiet" })),
            BLUE,
        ),
    };
    Activity { icon: icon.into(), text, level: None, tint, command: None, id: 0 }
}

// ---------------------------------------------------------------- idle glance

/// The Keep Awake cup on the idle status line.
pub const AWAKE_GLYPH: char = '\u{2615}';

/// The weather glance on the idle status line: condition symbol and the
/// rounded temperature ("☀ 24°").
pub fn weather_glance(w: &WeatherNow) -> String {
    format!("{} {}", w.condition.segoe_symbol(w.is_day), w.temp_label())
}

/// The idle status parts before battery / CPU: the cup while Keep Awake is
/// on, then the weather glance when the setting is on and a reading came.
pub fn idle_glance(awake: bool, weather: Option<&WeatherNow>) -> Vec<String> {
    let mut parts = Vec::new();
    if awake {
        parts.push(AWAKE_GLYPH.to_string());
    }
    parts.extend(weather.map(weather_glance));
    parts
}

/// The idle status's AI quota part: a quarter-circle glyph for the ring's fill
/// (text-only pill), then the percent when the ring has one ("◕ 82%").
pub fn quota_glance(r: &dyn_style::quota::IdleRing) -> String {
    let glyph = match r.fraction {
        f if f >= 0.875 => '\u{25CF}', // ●
        f if f >= 0.625 => '\u{25D5}', // ◕
        f if f >= 0.375 => '\u{25D1}', // ◑
        f if f >= 0.125 => '\u{25D4}', // ◔
        _ => '\u{25CB}',               // ○
    };
    match &r.label {
        Some(l) => format!("{glyph} {l}"),
        None => glyph.to_string(),
    }
}

/// The System page's weather line: "Hanoi · Cloudy · 24°C · H:26° L:18°".
pub fn weather_line(w: &WeatherNow, lang: Language) -> String {
    format!(
        "{}{SEP}{}{SEP}{}{}{SEP}{}",
        w.city.trim(),
        t_in(lang, w.condition.key()),
        w.temp.round() as i32,
        w.unit.suffix(),
        w.range_label()
    )
}

/// The System page's Keep Awake line: "On until 14:30" (`until` already as
/// local "HH:MM"), "On until turned off", "Off".
pub fn keep_awake_line(on: bool, until: Option<&str>, lang: Language) -> String {
    match (on, until) {
        (false, _) => t_in(lang, "keep_awake.off").to_string(),
        (true, Some(t)) => t_in(lang, "keep_awake.until").replace("{n}", t),
        (true, None) => t_in(lang, "keep_awake.on").to_string(),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn quota_glance_is_a_fill_glyph_and_percent() {
        let ring = |fraction, label: Option<&str>| dyn_style::quota::IdleRing { fraction, rgb: SYSTEM_RED, label: label.map(Into::into) };
        assert_eq!(quota_glance(&ring(0.96, Some("96%"))), "\u{25CF} 96%");
        assert_eq!(quota_glance(&ring(0.6, None)), "\u{25D1}");
        assert_eq!(quota_glance(&ring(0.05, None)), "\u{25CB}");
    }

    use super::*;
    use dyn_core::weather::{TempUnit, WeatherCondition};

    fn gate(mode: Mode) -> PeekGate {
        PeekGate { mode, hidden: false, playing: true, since_user_skip: None }
    }

    #[test]
    fn peek_only_on_a_real_track_change_on_the_resting_island() {
        assert!(peek_wanted(Some("a"), Some("b"), gate(Mode::Compact)));
        assert!(peek_wanted(Some("a"), Some("b"), gate(Mode::Idle)));
        assert!(!peek_wanted(None, Some("b"), gate(Mode::Compact)), "first track: the baseline");
        assert!(!peek_wanted(Some("a"), None, gate(Mode::Compact)), "nothing new to show");
        assert!(!peek_wanted(Some("a"), Some("a"), gate(Mode::Compact)), "same track");
        assert!(!peek_wanted(Some("a"), Some("b"), gate(Mode::Expanded)), "the card shows it already");
        assert!(!peek_wanted(Some("a"), Some("b"), gate(Mode::Activity)), "under an activity");
    }

    #[test]
    fn no_peek_when_hidden_paused_or_after_the_users_own_skip() {
        let g = gate(Mode::Compact);
        assert!(!peek_wanted(Some("a"), Some("b"), PeekGate { hidden: true, ..g }));
        assert!(!peek_wanted(Some("a"), Some("b"), PeekGate { playing: false, ..g }));
        assert!(!peek_wanted(Some("a"), Some("b"), PeekGate { since_user_skip: Some(0.8), ..g }));
        assert!(peek_wanted(Some("a"), Some("b"), PeekGate { since_user_skip: Some(USER_SKIP_SECS + 0.1), ..g }), "an old skip");
    }

    #[test]
    fn the_peek_pill_widens_past_the_compact_pill() {
        let (plain, _) = dyn_style::layout::compact_size(None);
        assert!(peek_width(120.0) > plain);
        assert_eq!(peek_width(120.0), PEEK_MIN_W);
        assert_eq!(peek_width(410.0), 410.0);
    }

    #[test]
    fn peek_text_joins_title_and_artist() {
        assert_eq!(peek_text("Midnight City", "M83").as_deref(), Some("Midnight City · M83"));
        assert_eq!(peek_text(" Song ", "").as_deref(), Some("Song"));
        assert_eq!(peek_text("", "Artist").as_deref(), Some("Artist"));
        assert_eq!(peek_text(" ", ""), None);
    }

    fn dl(name: &str, progress: Option<f32>, bytes: u64, state: DownloadState) -> DownloadEvent {
        DownloadEvent { name: name.into(), progress, bytes, state }
    }

    #[test]
    fn bytes_read_like_explorer() {
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(38 * 1024), "38 KB");
        assert_eq!(fmt_bytes(12_900_000), "12.3 MB");
        assert_eq!(fmt_bytes(1_331_439_862), "1.24 GB");
    }

    #[test]
    fn download_pill_shows_the_name_and_percent_or_size() {
        let a = download_activity(&dl("report.pdf", Some(0.454), 100, DownloadState::Progress), Language::En).unwrap();
        assert_eq!((a.icon.as_str(), a.level), (DOWNLOAD_ICON, Some(0.454)));
        assert_eq!(download_parts(&a), ("report.pdf".to_string(), "45%".to_string()));
        let a = download_activity(&dl("setup.exe", None, 12_900_000, DownloadState::Progress), Language::En).unwrap();
        assert_eq!(a.level, None);
        assert_eq!(download_parts(&a), ("setup.exe".to_string(), "12.3 MB".to_string()));
        let a = download_activity(&dl("", None, 0, DownloadState::Started), Language::Vi).unwrap();
        assert_eq!(download_parts(&a), ("Tệp tải xuống".to_string(), String::new()));
        // A name with the separator in it keeps its own text.
        let a = download_activity(&dl("a · b.zip", None, 2048, DownloadState::Progress), Language::En).unwrap();
        assert_eq!(download_parts(&a).0, "a · b.zip");
        assert!(download_activity(&dl("x", Some(1.0), 1, DownloadState::Done), Language::En).is_none());
        assert!(download_activity(&dl("x", None, 1, DownloadState::Cancelled), Language::En).is_none());
    }

    #[test]
    fn download_rects_keep_name_bar_and_value_apart() {
        let r = download_rects(DOWNLOAD_SIZE, true);
        assert!(r.icon.right() < r.text.x && r.text.right() < r.track.x && r.track.right() < r.value.x);
        assert!(r.track.w >= 80.0 && r.text.w >= 100.0, "{r:?}");
        // The value ends in the plain pill's trailing slot (where the equalizer ends).
        assert_eq!(r.value.right(), crate::layout::activity_rects(DOWNLOAD_SIZE).text.right());
        // Without a total the name runs up to the value.
        let r = download_rects(DOWNLOAD_SIZE, false);
        assert!((r.text.right() - (r.value.x - 8.0)).abs() < 0.01);
    }

    #[test]
    fn a_finished_download_is_a_done_card() {
        let a = download_done(&dl("report.pdf", Some(1.0), 9, DownloadState::Done), Language::En);
        assert_eq!(a.icon, "checkmark.circle.fill");
        assert_eq!(a.text, "Downloaded · report.pdf · Click to show in folder");
        let al = crate::polish::alert_for(&a.icon, &a.text).unwrap();
        assert_eq!((al.title.as_str(), al.subtitle.as_str()), ("Downloaded", "report.pdf · Click to show in folder"));
        assert_eq!(al.status, dyn_style::status::Status::Done);
    }

    #[test]
    fn notices_read_as_alert_cards_in_every_language() {
        use dyn_style::status::Status;
        let cases = [
            (SysNotice::OutputChanged { name: "Headphones (Realtek)".into() }, "Headphones (Realtek)", "Sound output", Status::Done),
            (SysNotice::MicMuted(true), "Microphone muted", "", Status::Blocked),
            (SysNotice::MicMuted(false), "Microphone on", "", Status::Done),
            (SysNotice::BatteryLow { percent: 9, threshold: 10 }, "Battery low", "9% left", Status::Error),
            (SysNotice::BatteryFull, "Battery full", "100%", Status::Done),
            (SysNotice::ChargingWatts(65), "Charging", "65 W", Status::Done),
            (SysNotice::Network { online: false }, "Offline", "No internet connection", Status::Error),
            (SysNotice::Network { online: true }, "Back online", "Internet connected", Status::Done),
        ];
        for (n, title, sub, status) in cases {
            let a = notice_activity(&n, Language::En);
            assert!(crate::icons::glyph(&a.icon).is_some(), "{n:?}: no glyph for {}", a.icon);
            let al = crate::polish::alert_for(&a.icon, &a.text).unwrap_or_else(|| panic!("{n:?} is not a card"));
            // A level ("100%", "65 W") sits in the trailing slot instead of the subtitle.
            let line = if al.subtitle.is_empty() { al.trailing.as_str() } else { al.subtitle.as_str() };
            assert_eq!((al.title.as_str(), line, al.status), (title, sub, status), "{n:?}");
            for lang in [Language::Vi, Language::Zh] {
                let a = notice_activity(&n, lang);
                assert!(crate::polish::alert_for(&a.icon, &a.text).is_some_and(|al| !al.title.is_empty()), "{n:?} {lang:?}");
            }
        }
        assert_eq!(notice_activity(&SysNotice::BatteryLow { percent: 20, threshold: 20 }, Language::En).tint, SYSTEM_ORANGE);
        assert_eq!(notice_activity(&SysNotice::MicMuted(true), Language::Vi).text, "Đã tắt micro");
        assert_eq!(notice_activity(&SysNotice::BatteryLow { percent: 9, threshold: 10 }, Language::Zh).text, "电量不足 · 剩余 9%");
    }

    fn weather(unit: TempUnit) -> WeatherNow {
        WeatherNow {
            temp: 23.6,
            code: 3,
            condition: WeatherCondition::Overcast,
            high: 26.2,
            low: 18.4,
            city: "Hanoi".into(),
            unit,
            is_day: true,
        }
    }

    #[test]
    fn weather_glance_and_line() {
        assert_eq!(weather_glance(&weather(TempUnit::Celsius)), "\u{2601} 24°");
        assert_eq!(weather_line(&weather(TempUnit::Celsius), Language::En), "Hanoi · Cloudy · 24°C · H:26° L:18°");
        assert_eq!(weather_line(&weather(TempUnit::Fahrenheit), Language::Vi), "Hanoi · Nhiều mây · 24°F · H:26° L:18°");
    }

    #[test]
    fn idle_glance_puts_the_cup_before_the_weather() {
        let w = weather(TempUnit::Celsius);
        assert_eq!(idle_glance(false, None), Vec::<String>::new());
        assert_eq!(idle_glance(true, None), vec!["☕".to_string()]);
        assert_eq!(idle_glance(true, Some(&w)), vec!["☕".to_string(), "\u{2601} 24°".to_string()]);
    }

    #[test]
    fn keep_awake_line_says_until_when() {
        assert_eq!(keep_awake_line(false, Some("14:30"), Language::En), "Off");
        assert_eq!(keep_awake_line(true, Some("14:30"), Language::En), "On until 14:30");
        assert_eq!(keep_awake_line(true, None, Language::Vi), "Bật cho đến khi tắt");
    }
}
