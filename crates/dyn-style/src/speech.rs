//! What a screen reader hears (VoiceOver on macOS, UIA on Windows): one
//! wording set for activities, the island and its split bubble, so both
//! apps say the same thing. Pure strings, English for now (the one table an
//! i18n pass changes).
//!
//! Display glyphs never reach speech: the "·" separator, the "✕" of a
//! disconnected device and the idle pill's "⚡" are translated ([`spoken`]).

/// Text of a muted volume HUD (Windows hides it behind the bar): what tells a
/// mute from volume 0. A slashed speaker icon (`speaker.slash…`) also means
/// muted: both apps slash the icon only when muted, never at volume 0.
pub const MUTED: &str = "Muted";

/// An activity's kind: the SF Symbol family of its icon, the first dotted
/// segment (`speaker.slash.fill` and `speaker.wave.2.fill` → `speaker`,
/// `battery.75.bolt` → `battery`).
pub fn kind(icon: &str) -> &str {
    icon.split('.').next().unwrap_or(icon)
}

/// Display text made speakable: "AirPods · 80%" → "AirPods, 80%",
/// "WH-1000 ✕" → "WH-1000 disconnected", "⚡85%" → "charging 85%"; a gap of
/// two or more spaces (the idle pill's separator) becomes ", "; trimmed.
pub fn spoken(text: &str) -> String {
    let mut s = text.trim().replace(" · ", ", ").replace('·', ",").replace('⚡', " charging ");
    if let Some(head) = s.strip_suffix('✕') {
        s = format!("{} disconnected", head.trim_end());
    }
    let s = s.replace('✕', " disconnected ");
    // Words split on whitespace; a run of 2+ spaces in the display text
    // separates parts.
    let mut out = String::new();
    for part in s.split("  ").map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&part);
    }
    out.replace(" ,", ",")
}

/// What a screen reader announces for an activity: "Volume 62%",
/// "Volume muted" (only when muted; volume 0 is "Volume 0%"),
/// "Brightness 40%", "Keyboard brightness 100%", "Charging, 85%", or the
/// activity's own text made speakable ("AirPods, 80%", "Done").
pub fn speech(icon: &str, text: &str, level: Option<f32>) -> String {
    let pct = level.map(|l| format!("{}%", crate::text::level_value(l)));
    let named = |name: &str| match &pct {
        Some(p) => format!("{name} {p}"),
        None => name.to_string(),
    };
    let text = spoken(text);
    match kind(icon) {
        "speaker" if text == MUTED || icon.starts_with("speaker.slash") => "Volume muted".into(),
        "speaker" => named("Volume"),
        "sun" => named("Brightness"),
        "light" => named("Keyboard brightness"),
        "battery" if icon.contains("bolt") => match (text.is_empty(), &pct) {
            (false, _) => format!("Charging, {text}"),
            (true, Some(p)) => format!("Charging, {p}"),
            (true, None) => "Charging".into(),
        },
        _ if !text.is_empty() => text,
        _ => pct.unwrap_or_default(),
    }
}

/// Now-playing media: "Midnight City, M83", ", paused" when paused;
/// "Now playing" with neither title nor artist.
pub fn media_name(title: &str, artist: &str, playing: bool) -> String {
    let mut s = match (title.trim(), artist.trim()) {
        ("", "") => "Now playing".to_string(),
        (t, "") => t.to_string(),
        ("", a) => a.to_string(),
        (t, a) => format!("{t}, {a}"),
    };
    if !playing {
        s.push_str(", paused");
    }
    s
}

/// The focus timer: "Focus timer 24:59", or "Focus timer" without a countdown.
pub fn timer_name(countdown: Option<&str>) -> String {
    match countdown.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("Focus timer {t}"),
        None => "Focus timer".to_string(),
    }
}

/// What the island is: the activity while one shows (already [`speech`]),
/// else the media (`(title, artist, playing)`), the timer countdown, or the
/// idle text (clock, status); "22nd Dynamic" when all are empty.
pub fn island_name(media: Option<(&str, &str, bool)>, activity: Option<String>, timer: Option<&str>, idle: &str) -> String {
    if let Some(a) = activity.filter(|a| !a.is_empty()) {
        return a;
    }
    if let Some((title, artist, playing)) = media {
        return media_name(title, artist, playing);
    }
    if let Some(t) = timer.filter(|t| !t.is_empty()) {
        return timer_name(Some(t));
    }
    match spoken(idle) {
        i if i.is_empty() => "22nd Dynamic".into(),
        i => i,
    }
}

/// The island's name with its split bubble: what is attached, then what the
/// bubble shows ("Midnight City, M83. Charging, 85%").
pub fn with_bubble(attached: String, bubble: Option<String>) -> String {
    match bubble.filter(|b| !b.is_empty()) {
        Some(b) if !attached.is_empty() => format!("{attached}. {b}"),
        Some(b) => b,
        None => attached,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_is_the_symbol_family() {
        assert_eq!(kind("speaker.wave.2.fill"), "speaker");
        assert_eq!(kind("speaker.slash.fill"), "speaker");
        assert_eq!(kind("sun.max.fill"), "sun");
        assert_eq!(kind("battery.75.bolt"), "battery");
        assert_eq!(kind("airpods"), "airpods");
        assert_eq!(kind(""), "");
    }

    #[test]
    fn speech_names_the_purpose() {
        assert_eq!(speech("speaker.wave.2.fill", "", Some(0.62)), "Volume 62%");
        assert_eq!(speech("speaker.slash.fill", MUTED, Some(0.0)), "Volume muted", "Windows: hidden text");
        assert_eq!(speech("speaker.slash.fill", "", Some(0.0)), "Volume muted", "macOS: slashed icon");
        assert_eq!(speech("speaker.wave.1.fill", "", Some(0.0)), "Volume 0%", "volume 0 is not muted");
        assert_eq!(speech("sun.max.fill", "", Some(0.4)), "Brightness 40%");
        assert_eq!(speech("light.max", "", Some(1.0)), "Keyboard brightness 100%");
        assert_eq!(speech("battery.75.bolt", "85%", Some(0.85)), "Charging, 85%");
        assert_eq!(speech("battery.100.bolt", "", Some(1.0)), "Charging, 100%");
        assert_eq!(speech("checkmark.circle.fill", "Done", None), "Done");
        assert_eq!(speech("questionmark", "", Some(0.3)), "30%");
        assert_eq!(speech("questionmark", "", None), "");
    }

    #[test]
    fn display_glyphs_are_never_spoken() {
        assert_eq!(speech("airpods", "AirPods · 80%", None), "AirPods, 80%");
        assert_eq!(speech("headphones", "WH-1000 ✕", None), "WH-1000 disconnected");
        assert_eq!(speech("headphones", "WH-1000…", None), "WH-1000…");
        for s in [spoken("A·B"), spoken("x ✕ y"), spoken(" ✕ "), spoken("⚡40%")] {
            assert!(!s.contains('·') && !s.contains('✕') && !s.contains('⚡'), "{s}");
        }
        assert_eq!(spoken("⚡85%"), "charging 85%");
        assert_eq!(island_name(None, None, None, "12:00  ⚡85%  CPU 12% · RAM 50%"), "12:00, charging 85%, CPU 12%, RAM 50%");
        assert_eq!(island_name(None, None, None, "⚡40%"), "charging 40%");
    }

    #[test]
    fn media_and_timer_names() {
        assert_eq!(media_name("Midnight City", "M83", true), "Midnight City, M83");
        assert_eq!(media_name("Song", "", false), "Song, paused");
        assert_eq!(media_name(" ", "M83", true), "M83");
        assert_eq!(media_name("", "", true), "Now playing");
        assert_eq!(timer_name(Some("24:59")), "Focus timer 24:59");
        assert_eq!(timer_name(None), "Focus timer");
        assert_eq!(timer_name(Some("")), "Focus timer");
    }

    #[test]
    fn island_name_prefers_the_activity_then_media() {
        let media = Some(("Midnight City", "M83", true));
        assert_eq!(island_name(media, Some("Volume 62%".into()), None, "12:00"), "Volume 62%");
        assert_eq!(island_name(media, None, None, "12:00"), "Midnight City, M83");
        assert_eq!(island_name(Some(("Song", "", false)), None, None, ""), "Song, paused");
        assert_eq!(island_name(None, None, Some("24:59"), "12:00"), "Focus timer 24:59");
        assert_eq!(island_name(None, Some(String::new()), None, "12:00  85%"), "12:00, 85%");
        assert_eq!(island_name(None, None, None, ""), "22nd Dynamic");
    }

    #[test]
    fn with_bubble_says_both() {
        assert_eq!(with_bubble("Midnight City, M83".into(), Some("Charging, 85%".into())), "Midnight City, M83. Charging, 85%");
        assert_eq!(with_bubble("Volume 50%".into(), None), "Volume 50%");
        assert_eq!(with_bubble("Volume 50%".into(), Some(String::new())), "Volume 50%");
        assert_eq!(with_bubble(String::new(), Some("Focus timer 24:59".into())), "Focus timer 24:59");
    }
}
