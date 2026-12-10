//! SF Symbol names (as used by the shared controller / island code) → glyphs
//! of the Windows icon font.
//!
//! The island draws its UI icons as Phosphor paths, as on macOS: a name
//! `dyn_style::phosphor` maps becomes that icon's token ([`glyph_str`]),
//! which the text surface draws as a path in the text's colour. The names
//! Phosphor has no picture for (`dyn_style::phosphor::KEPT_SYSTEM`) stay
//! glyphs of **Segoe Fluent Icons** (Windows 11), falling back to **Segoe
//! MDL2 Assets**; every code point below exists in both fonts (checked by
//! rendering them side by side on Windows 11 26300). The table also stays
//! the fallback for any name without a mark.

/// Private-use code point for `symbol`, or `None` for an unknown name.
pub fn glyph(symbol: &str) -> Option<char> {
    let cp = match symbol {
        // Volume HUD.
        "speaker.slash.fill" => 0xE74F,  // Mute
        "speaker.wave.1.fill" => 0xE993, // Volume1
        "speaker.wave.2.fill" => 0xE994, // Volume2
        "speaker.wave.3.fill" => 0xE995, // Volume3
        // Display / keyboard brightness HUD.
        "sun.max.fill" => 0xE706, // Brightness
        "light.max" => 0xEA80,    // Lightbulb (keyboard backlight)
        // Lock keys (on / off differ by tint) and USB devices.
        "capslock.fill" | "capslock" => 0xE752,           // Shift arrow
        "number.square.fill" | "number.square" => 0xF14F, // "10" (fallback; drawn as Phosphor)
        "cable.connector" => 0xE88E,                      // USB
        "cable.connector.slash" => 0xECF0,                // USB plug (removed)
        // Charging.
        "battery.100.bolt" => 0xEA93, // BatteryCharging10
        "battery.75.bolt" => 0xE861,  // BatteryCharging7
        // Bluetooth audio.
        "airpods" => 0xF4C0,    // Earbuds
        "headphones" => 0xE7F6, // Headphone
        // Focus timer finished.
        "checkmark.circle.fill" => 0xEC61, // CompletedSolid
        // Media.
        "music.note" => 0xEC4F,    // MusicNote
        "backward.fill" => 0xF8AC, // filled Previous
        "play.fill" => 0xF5B0,     // PlaySolid
        "pause.fill" => 0xF8AE,    // filled Pause
        "forward.fill" => 0xF8AD,  // filled Next
        "shuffle" => 0xE8B1,       // Shuffle
        "repeat" => 0xE8EE,        // RepeatAll
        "repeat.1" => 0xE8ED,      // RepeatOne
        // Audio outputs (picker rows, the output button).
        "hifispeaker.fill" | "airplayaudio" => 0xE7F5, // Speakers
        "tv" | "display" => 0xE7F4,                    // TVMonitor (a monitor's speakers)
        "bluetooth" => 0xE702,                         // Bluetooth
        "checkmark" => 0xE73E,                         // CheckMark
        // Rex status vocabulary (`dyn_style::status`) and developer activities.
        "xmark.circle.fill" => 0xEB90,           // StatusErrorFull
        "exclamationmark.circle.fill" => 0xE783, // Error (circle with "!")
        "ellipsis" => 0xE712,                    // More
        "terminal" | "terminal.fill" => 0xE756,  // CommandPrompt
        // Tabs and settings.
        "timer" => 0xE916,                        // Stopwatch
        "tray.full.fill" => 0xE7B8,               // Archive box (Shelf tab)
        "cpu" => 0xE950,                          // Processing: the chip (System tab)
        "gearshape" | "gearshape.fill" => 0xE713, // Settings
        // Notification banners.
        "bell.fill" => 0xEA8F, // Ringer
        // The next meeting: the pill / badge, the card's Join.
        "calendar" => 0xE787,   // Calendar
        "video.fill" => 0xE714, // Video
        // AI agents without a brand mark (`dyn_style::agent::icon`), scripts.
        "sparkle" => 0xE735,                                  // FavoriteStarFill
        "chevron.left.forwardslash.chevron.right" => 0xE943, // Code
        "hammer.fill" => 0xE90F,                              // Repair
        "info.circle" => 0xE946,                              // Info (the ask card's footnote)
        "xmark" => 0xE711,     // Cancel
        // Downloads, system notices, Keep Awake, the banner's Copy code.
        "arrow.down.circle" => 0xE896,  // Download
        "mic.fill" => 0xE720,           // Microphone
        "mic.slash.fill" => 0xEC54,     // MicOff
        "battery.25" => 0xE851,         // Battery1 (low)
        "battery.100" => 0xE83F,        // Battery10 (full)
        "bolt.fill" => 0xE945,          // LightningBolt
        "network" => 0xE774,            // Globe
        "network.slash" => 0xF384,      // NetworkOffline (globe crossed out)
        "cup.and.saucer.fill" => 0xEC32, // Coffee
        "doc.on.doc" => 0xE8C8,         // Copy
        "folder" => 0xE838,             // FolderOpen
        // AI quota alerts.
        "gauge.high" => 0xEC4A,                    // Speedometer
        "exclamationmark.triangle.fill" => 0xE7BA, // Warning
        "arrow.counterclockwise" => 0xE72C,        // Refresh
        // Keep expanded (the pin): outline when off, filled when on.
        "pin" => 0xE718,      // Pin
        "pin.fill" => 0xE842, // PinnedFill
        _ => return None,
    };
    char::from_u32(cp)
}

/// Glyph for `symbol` as a string: the token of the vector mark it resolves
/// to (`dyn_style::mark`: the Phosphor icon an SF Symbol name maps to, a
/// brand mark, a logo), which the text surface draws as a path; else the
/// icon font's glyph. An unknown name falls back to the music note so the
/// slot never renders as an empty box.
pub fn glyph_str(symbol: &str) -> String {
    // Windows stand-ins for names it has no picture of: one earbuds mark
    // everywhere (Segoe's Earbuds reads as "pq" at the island's sizes), Rex's
    // hourglass ("Waiting", "No updates") as the timer, a terminal's own
    // notification as the bell.
    let symbol = match symbol {
        "airpods" => "headphones",
        "hourglass" => "timer",
        "bell.badge" => "bell.fill",
        s => s,
    };
    if let Some(mark) = dyn_style::mark::Mark::resolve(symbol) {
        return mark.key();
    }
    glyph(symbol).map(String::from).unwrap_or_else(|| glyph_str("music.note"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every SF Symbol name the controller and island use.
    const USED: [&str; 63] = [
        "display",
        "bluetooth",
        "info.circle",
        "calendar",
        "video.fill",
        "arrow.down.circle",
        "mic.fill",
        "mic.slash.fill",
        "battery.25",
        "battery.100",
        "bolt.fill",
        "network",
        "network.slash",
        "cup.and.saucer.fill",
        "doc.on.doc",
        "folder",
        "capslock.fill",
        "capslock",
        "number.square.fill",
        "number.square",
        "cable.connector",
        "cable.connector.slash",
        "bell.fill",
        "xmark",
        "shuffle",
        "repeat",
        "repeat.1",
        "hifispeaker.fill",
        "airplayaudio",
        "tv",
        "checkmark",
        "speaker.slash.fill",
        "speaker.wave.1.fill",
        "speaker.wave.2.fill",
        "speaker.wave.3.fill",
        "sun.max.fill",
        "light.max",
        "battery.100.bolt",
        "battery.75.bolt",
        "airpods",
        "headphones",
        "checkmark.circle.fill",
        "music.note",
        "timer",
        "backward.fill",
        "play.fill",
        "pause.fill",
        "forward.fill",
        "gearshape",
        "gearshape.fill",
        "tray.full.fill",
        "cpu",
        "pin",
        "pin.fill",
        "speaker.wave.2.fill",
        "gauge.high",
        "exclamationmark.triangle.fill",
        "arrow.counterclockwise",
        "xmark.circle.fill",
        "exclamationmark.circle.fill",
        "ellipsis",
        "terminal",
        "terminal.fill",
    ];

    #[test]
    fn every_used_symbol_has_a_glyph() {
        for name in USED {
            assert!(glyph(name).is_some(), "no glyph for {name}");
        }
    }

    #[test]
    fn glyphs_are_private_use() {
        for name in USED {
            let c = glyph(name).unwrap() as u32;
            assert!((0xE000..=0xF8FF).contains(&c), "{name} → {c:X} is not in the PUA");
        }
    }

    #[test]
    fn known_code_points() {
        assert_eq!(glyph("play.fill"), Some('\u{F5B0}'));
        assert_eq!(glyph("pause.fill"), Some('\u{F8AE}'));
        assert_eq!(glyph("speaker.wave.2.fill"), Some('\u{E994}'));
        assert_eq!(glyph("gearshape"), glyph("gearshape.fill"));
    }

    #[test]
    fn unknown_falls_back_to_music_note() {
        assert_eq!(glyph("no.such.symbol"), None);
        assert_eq!(glyph_str("no.such.symbol"), glyph_str("music.note"));
        assert_eq!(glyph_str("music.note"), "ph:music-note-fill");
    }

    #[test]
    fn phosphor_tokens_and_kept_system_glyphs() {
        // Mapped names draw the Phosphor path; kept names stay Segoe glyphs.
        assert_eq!(glyph_str("play.fill"), "ph:play-fill");
        assert_eq!(glyph_str("brand:claude"), "brand:claude");
        // One earbuds mark for alert, notice and header (never Segoe's "pq").
        assert_eq!(glyph_str("airpods"), glyph_str("headphones"));
        assert!(glyph_str("airpods").starts_with("ph:"));
        assert_eq!(glyph_str("hourglass"), glyph_str("timer"));
        assert_eq!(glyph_str("bell.badge"), glyph_str("bell.fill"));
        for kept in dyn_style::phosphor::KEPT_SYSTEM.iter().filter(|k| **k != "airpods") {
            if let Some(g) = glyph(kept) {
                assert_eq!(glyph_str(kept), g.to_string(), "{kept}");
            }
        }
    }
}
