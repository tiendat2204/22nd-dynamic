//! Activity liveliness decisions (pure, no Windows types): when the icon
//! gets its attention bounce, how the level number rolls, and what a screen
//! reader hears for an activity or the island.
//!
//! - **Arrival** (`timing::ATTENTION`): an activity arrives when the island
//!   shows none before, or one of another kind (volume → brightness). Level
//!   ticks of the same kind (each volume step is a new activity id) are not
//!   arrivals, so the icon bounces once per burst of key presses.
//! - **Roll** (`timing::ROLL`): the level value pushes out up while rising
//!   and down while falling; within `ROLL.coalesce` of the last roll the
//!   running one is retargeted in place (no pile-up); a plain cross-fade
//!   under reduce motion.

use dyn_style::timing::ROLL;

/// Text of a muted volume HUD (hidden behind its bar): what tells a mute
/// from volume 0 for a screen reader.
pub const MUTED: &str = "Muted";

/// An activity's kind: the SF Symbol family of its icon (`speaker`, `sun`,
/// `light`, `battery`, `airpods`, …). A mute keeps `speaker`.
pub fn kind(icon: &str) -> &str {
    icon.split('.').next().unwrap_or(icon)
}

/// The icon bounces: the island showed no activity (`shown` = `None`) or one
/// of another kind.
pub fn arrives(shown: Option<&str>, icon: &str) -> bool {
    shown != Some(kind(icon))
}

/// How the level value changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Roll {
    /// Set at once (first value of an arrival, or nothing to show moving).
    Jump,
    /// Within `ROLL.coalesce` of the last roll: swap the incoming text in
    /// place and let the running roll finish.
    InPlace,
    /// Cross-fade (reduce motion).
    Fade,
    /// Rising: old value out to the top, new one in from below.
    Up,
    /// Falling: old value out to the bottom, new one in from above.
    Down,
}

/// The roll from the level shown (`prev`, `None` on arrival) to `next`;
/// `since_last` = seconds since the last roll started (`None`: none yet).
pub fn roll(prev: Option<f32>, next: f32, since_last: Option<f64>, reduce_motion: bool) -> Roll {
    let Some(prev) = prev else { return Roll::Jump };
    if percent(prev) == percent(next) {
        return Roll::Jump;
    }
    if since_last.is_some_and(|s| s < ROLL.coalesce) {
        return Roll::InPlace;
    }
    if reduce_motion {
        Roll::Fade
    } else if next > prev {
        Roll::Up
    } else {
        Roll::Down
    }
}

/// A level 0..=1 as a whole percentage (what the value label shows).
pub fn percent(level: f32) -> u32 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// What a screen reader announces for an activity (UIA live region / name):
/// "Volume 62%", "Volume muted" (only when muted: [`MUTED`]; volume 0 is
/// "Volume 0%"), "Brightness 40%", "Charging, 85%", or the
/// activity's own text ("AirPods, 80%").
pub fn speech(icon: &str, text: &str, level: Option<f32>) -> String {
    let pct = level.map(percent);
    let named = |name: &str| match pct {
        Some(p) => format!("{name} {p}%"),
        None => name.to_string(),
    };
    match kind(icon) {
        "speaker" if text == MUTED => "Volume muted".into(),
        "speaker" => named("Volume"),
        "sun" => named("Brightness"),
        "light" => named("Keyboard brightness"),
        "battery" if icon.contains("bolt") && !text.is_empty() => format!("Charging, {text}"),
        _ if !text.is_empty() => text.replace(" · ", ", ").replace(" ✕", " disconnected"),
        _ => pct.map(|p| format!("{p}%")).unwrap_or_default(),
    }
}

/// What the island is, for a screen reader: the activity while one shows,
/// else the media ("Midnight City, M83", ", paused" when paused), the timer
/// countdown, or the idle text (clock, status).
pub fn island_name(media: Option<(&str, &str, bool)>, activity: Option<String>, timer: Option<&str>, idle: &str) -> String {
    if let Some(a) = activity.filter(|a| !a.is_empty()) {
        return a;
    }
    if let Some((title, artist, playing)) = media {
        let mut s = title.to_string();
        if !artist.is_empty() {
            s = if s.is_empty() { artist.to_string() } else { format!("{s}, {artist}") };
        }
        if !playing {
            s.push_str(", paused");
        }
        return s;
    }
    if let Some(t) = timer.filter(|t| !t.is_empty()) {
        return format!("Timer {t}");
    }
    if idle.is_empty() {
        "22nd Dynamic".into()
    } else {
        idle.to_string()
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
        assert_eq!(kind("airpods"), "airpods");
        assert_eq!(kind(""), "");
    }

    #[test]
    fn bounce_once_per_arrival_not_per_tick() {
        assert!(arrives(None, "speaker.wave.1.fill"), "first activity");
        assert!(!arrives(Some("speaker"), "speaker.wave.3.fill"), "level tick");
        assert!(!arrives(Some("speaker"), "speaker.slash.fill"), "mute is the same kind");
        assert!(arrives(Some("speaker"), "sun.max.fill"), "kind change");
    }

    #[test]
    fn roll_direction_follows_the_value() {
        assert_eq!(roll(None, 0.5, None, false), Roll::Jump, "arrival sets the value");
        assert_eq!(roll(Some(0.5), 0.5625, None, false), Roll::Up);
        assert_eq!(roll(Some(0.5625), 0.5, Some(1.0), false), Roll::Down);
        assert_eq!(roll(Some(0.5), 0.501, None, false), Roll::Jump, "same percentage");
        assert_eq!(roll(Some(0.5), 0.6, None, true), Roll::Fade, "reduce motion");
    }

    #[test]
    fn rapid_ticks_coalesce_into_the_running_roll() {
        let quick = ROLL.coalesce * 0.5;
        assert_eq!(roll(Some(0.5), 0.6, Some(quick), false), Roll::InPlace);
        assert_eq!(roll(Some(0.5), 0.6, Some(quick), true), Roll::InPlace);
        assert_eq!(roll(Some(0.5), 0.6, Some(ROLL.coalesce), false), Roll::Up);
    }

    #[test]
    fn speech_names_the_purpose() {
        assert_eq!(speech("speaker.wave.2.fill", "", Some(0.62)), "Volume 62%");
        assert_eq!(speech("speaker.slash.fill", MUTED, Some(0.0)), "Volume muted");
        assert_eq!(speech("speaker.slash.fill", "", Some(0.0)), "Volume 0%", "volume 0, not muted");
        assert_eq!(speech("sun.max.fill", "", Some(0.4)), "Brightness 40%");
        assert_eq!(speech("light.max", "", Some(1.0)), "Keyboard brightness 100%");
        assert_eq!(speech("battery.75.bolt", "85%", Some(0.85)), "Charging, 85%");
        assert_eq!(speech("airpods", "AirPods · 80%", None), "AirPods, 80%");
        assert_eq!(speech("headphones", "WH-1000 ✕", None), "WH-1000 disconnected");
        assert_eq!(speech("checkmark.circle.fill", "Done", None), "Done");
        assert_eq!(speech("questionmark", "", Some(0.3)), "30%");
    }

    #[test]
    fn island_name_prefers_the_activity_then_media() {
        let media = Some(("Midnight City", "M83", true));
        assert_eq!(island_name(media, Some("Volume 62%".into()), None, "12:00"), "Volume 62%");
        assert_eq!(island_name(media, None, None, "12:00"), "Midnight City, M83");
        assert_eq!(island_name(Some(("Song", "", false)), None, None, ""), "Song, paused");
        assert_eq!(island_name(None, None, Some("24:59"), "12:00"), "Timer 24:59");
        assert_eq!(island_name(None, Some(String::new()), None, "12:00  85%"), "12:00  85%");
        assert_eq!(island_name(None, None, None, ""), "22nd Dynamic");
    }
}
