//! The persisted settings model.
//!
//! Stored as pretty JSON at [`default_path`] (`~/Library/Application Support/22nd Dynamic/`
//! on macOS, `%APPDATA%\22nd Dynamic\` on Windows).
//! Loading is forgiving: unknown fields are ignored, missing fields take their
//! defaults, and a field holding a value this build does not understand (a newer
//! enum variant, a wrong type) falls back to its default without discarding the
//! rest of the file. Every numeric field is clamped to its documented range.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bumped only for migrations that cannot be expressed with `#[serde(default)]`.
pub const CONFIG_VERSION: u32 = 3;

// ------------------------------------------------------------------ glass

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlassPreset {
    #[default]
    Liquid,
    Crystal,
    Frosted,
    Smoked,
}

impl GlassPreset {
    pub const ALL: [GlassPreset; 4] = [Self::Liquid, Self::Crystal, Self::Frosted, Self::Smoked];

    /// Darkening the preset starts from (the user can still change it).
    pub fn default_dim(self) -> f64 {
        match self {
            Self::Liquid => 0.40,
            Self::Crystal => 0.20,
            Self::Frosted => 0.35,
            Self::Smoked => 0.82,
        }
    }

    /// sRGBA tint to give the glass material (`NSGlassEffectView.tintColor`).
    pub fn tint(self) -> (f64, f64, f64, f64) {
        match self {
            Self::Liquid => (0.0, 0.0, 0.0, 0.70),
            Self::Crystal => (0.08, 0.10, 0.14, 0.35),
            Self::Frosted => (0.92, 0.94, 0.98, 0.22),
            Self::Smoked => (0.04, 0.04, 0.05, 0.95),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glass {
    pub preset: GlassPreset,
    /// Darkening over the glass: 0 = clear glass, 1 = solid black.
    pub dim: f64,
    pub rim_light: bool,
    /// Animated glint sweeping along the rim on expand / new activity.
    pub glint: bool,
    pub rim_intensity: f64,
    pub shadow: bool,
    /// macOS 27+: the Liquid Glass follows System Settings › Appearance (its
    /// clear ↔ opaque slider) instead of our own darkening on top. Elsewhere
    /// (older macOS, Windows) the preset and `dim` apply as before.
    pub follow_system: bool,
}

impl Default for Glass {
    fn default() -> Self {
        Glass {
            preset: GlassPreset::Liquid,
            dim: GlassPreset::Liquid.default_dim(),
            rim_light: true,
            glint: true,
            rim_intensity: 0.6,
            shadow: true,
            follow_system: true,
        }
    }
}

// ------------------------------------------------------------------ accent

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
    /// Tint taken from the current artwork's dominant saturated hue.
    AlbumArt,
}

impl Accent {
    /// The eight fixed colours, in picker order (album art is shown after them).
    pub const NAMED: [Accent; 8] = [
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Graphite,
    ];

    /// sRGB of a named accent; `None` for [`Accent::AlbumArt`] (derive it from artwork).
    pub fn rgb(self) -> Option<(f64, f64, f64)> {
        Some(match self {
            Self::Blue => (0.04, 0.52, 1.00),
            Self::Purple => (0.69, 0.32, 0.87),
            Self::Pink => (1.00, 0.18, 0.47),
            Self::Red => (1.00, 0.27, 0.23),
            Self::Orange => (1.00, 0.62, 0.04),
            Self::Yellow => (1.00, 0.84, 0.04),
            Self::Green => (0.19, 0.82, 0.35),
            Self::Graphite => (0.60, 0.60, 0.62),
            Self::AlbumArt => return None,
        })
    }

    /// i18n key of the colour's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Blue => "accent.blue",
            Self::Purple => "accent.purple",
            Self::Pink => "accent.pink",
            Self::Red => "accent.red",
            Self::Orange => "accent.orange",
            Self::Yellow => "accent.yellow",
            Self::Green => "accent.green",
            Self::Graphite => "accent.graphite",
            Self::AlbumArt => "accent.album",
        }
    }
}

// ------------------------------------------------------------------ island

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Island {
    pub hover_open: bool,
    pub hover_delay_ms: u32,
    /// Keep the island expanded (pinned): it stays open when the pointer leaves, until unpinned.
    /// Set from the pin button in the expanded tab row or the Studio; persisted.
    pub keep_expanded: bool,
    /// Overall size multiplier of the island.
    pub scale: f64,
    /// Global shortcut that opens / closes the island (`"Alt+Win+I"`, `"⌥⌘I"`, …; see
    /// `dyn_core::hotkey`); empty = none.
    pub hotkey: String,
    pub show_clock: bool,
    /// 24-hour clock ("21:30"); off = 12-hour ("9:30 PM").
    pub clock_24h: bool,
    pub show_battery: bool,
    pub show_cpu_ram: bool,
    /// Camera / microphone in-use dots.
    pub privacy_dots: bool,
    pub fullscreen_autohide: bool,
    /// Hide the island from screenshots / screen sharing (`sharingType = none`).
    pub ghost_mode: bool,
    /// Slide the floating pill off the top edge until the pointer touches it (no-notch displays).
    pub auto_hide_top_edge: bool,
    /// Notch or Dynamic Island look (macOS); see [`IslandStyle`].
    pub style: IslandStyle,
    /// Draw a simulated notch on displays without one (development aid).
    pub fake_notch: bool,
    /// Two activities at once: side by side in one island (default) or the
    /// detached bubble.
    pub multi_activity: MultiActivity,
}

/// The island's look (macOS).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IslandStyle {
    /// Follows the display: a notch display gets the notch island, any other
    /// display the floating Dynamic Island pill.
    #[default]
    Auto,
    /// The notch island everywhere: on a display without a notch it rests in
    /// the menu bar as a notch as tall as the menu bar (never over the top of
    /// app windows). No menu bar on that display: the pill.
    Notch,
    /// The floating Dynamic Island pill everywhere, below the menu bar (also
    /// on a notch display).
    Dynamic,
}

impl IslandStyle {
    pub const ALL: [IslandStyle; 3] = [Self::Auto, Self::Notch, Self::Dynamic];

    /// i18n key of the option's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "island.style.auto",
            Self::Notch => "island.style.notch",
            Self::Dynamic => "island.style.dynamic",
        }
    }
}

/// How the island shows a second activity (`dyn_core::pair`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiActivity {
    /// Both in one island, leading and trailing (iPhone 18 Pro).
    #[default]
    Pair,
    /// The second as an icon bubble beside the island (iPhone 14–17).
    Bubble,
}

impl MultiActivity {
    pub const ALL: [MultiActivity; 2] = [Self::Pair, Self::Bubble];

    /// i18n key of the option's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Pair => "island.multi_activity.pair",
            Self::Bubble => "island.multi_activity.bubble",
        }
    }
}

impl Island {
    /// The global shortcut, if one is set and valid.
    pub fn hotkey(&self) -> Option<dyn_core::hotkey::Hotkey> {
        dyn_core::hotkey::Hotkey::parse(&self.hotkey).ok()
    }

    /// Studio switch: on puts the platform default back when none is set; off clears it.
    pub fn set_hotkey_enabled(&mut self, on: bool) {
        if !on {
            self.hotkey.clear();
        } else if self.hotkey().is_none() {
            self.hotkey = dyn_core::hotkey::default_text().to_string();
        }
    }
}

impl Default for Island {
    fn default() -> Self {
        Island {
            hover_open: true,
            hover_delay_ms: 90,
            keep_expanded: false,
            scale: 1.0,
            hotkey: dyn_core::hotkey::default_text().to_string(),
            show_clock: true,
            clock_24h: true,
            show_battery: true,
            show_cpu_ram: false,
            privacy_dots: true,
            fullscreen_autohide: true,
            ghost_mode: false,
            auto_hide_top_edge: false,
            style: IslandStyle::Auto,
            fake_notch: false,
            multi_activity: MultiActivity::Pair,
        }
    }
}

/// The idle clock at `hour`:`minute` (local time): "21:30" (24-hour) or
/// "9:30 PM" (12-hour).
pub fn format_clock(hour: u32, minute: u32, h24: bool) -> String {
    let (h, m) = (hour % 24, minute % 60);
    if h24 {
        format!("{h:02}:{m:02}")
    } else {
        let suffix = if h >= 12 { "PM" } else { "AM" };
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12}:{m:02} {suffix}")
    }
}

// ------------------------------------------------------------------ lyrics

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PillWidth {
    /// Grow with the current line.
    #[default]
    Auto,
    /// Fixed width in points.
    Fixed(f64),
}

impl PillWidth {
    pub const MIN: f64 = 160.0;
    pub const MAX: f64 = 520.0;
    pub const DEFAULT_FIXED: f64 = 300.0;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    #[default]
    Fade,
    Slide,
    Wipe,
    Instant,
    /// The line cross-fades in, then fills word by word with the accent
    /// colour (by line progress without word timing).
    Karaoke,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lyrics {
    pub enabled: bool,
    pub pill_lines: u8,
    pub pill_width: PillWidth,
    pub align: Align,
    pub show_icon: bool,
    pub transition: Transition,
    /// Animation speed multiplier (1 = normal, higher = faster).
    pub transition_speed: f64,
    /// Lyric delay in seconds. Positive = lyrics appear later.
    pub global_offset_s: f64,
    /// Used instead of `global_offset_s` while audio plays on a Bluetooth device
    /// (and `auto_bluetooth_offset` is on): Bluetooth audio lags.
    pub bluetooth_offset_s: f64,
    pub auto_bluetooth_offset: bool,
    /// Extra offset per track, keyed by [`track_key`] (set with the island's
    /// [− offset +] nudge, see [`Lyrics::nudge_track_offset`]).
    pub per_track_offsets: BTreeMap<String, f64>,
    /// Show a line's translation (NetEase bilingual lyrics) under it in the
    /// expanded lyric row.
    pub show_translation: bool,
}

impl Default for Lyrics {
    fn default() -> Self {
        Lyrics {
            enabled: true,
            pill_lines: 1,
            pill_width: PillWidth::Auto,
            align: Align::Center,
            show_icon: true,
            transition: Transition::Fade,
            transition_speed: 1.0,
            global_offset_s: 0.0,
            bluetooth_offset_s: Lyrics::DEFAULT_BLUETOOTH_OFFSET_S,
            auto_bluetooth_offset: true,
            per_track_offsets: BTreeMap::new(),
            show_translation: false,
        }
    }
}

impl Lyrics {
    pub const OFFSET_RANGE: (f64, f64) = (-5.0, 5.0);
    pub const DEFAULT_BLUETOOTH_OFFSET_S: f64 = 0.22;
    /// One press of the island's per-track nudge.
    pub const NUDGE_STEP_S: f64 = 0.1;
    /// Most per-track offsets kept; nudging a new track past it drops the
    /// first (alphabetical) entry.
    pub const MAX_PER_TRACK: usize = 200;

    /// The per-track offset of a track (0 when none is set).
    pub fn track_offset(&self, artist: &str, title: &str) -> f64 {
        self.per_track_offsets.get(&track_key(artist, title)).copied().unwrap_or(0.0)
    }

    /// Move a track's own offset by `delta` seconds (rounded to 0.1 s, clamped
    /// to [`Lyrics::OFFSET_RANGE`]; back at 0 the entry goes) and return it.
    pub fn nudge_track_offset(&mut self, artist: &str, title: &str, delta: f64) -> f64 {
        let key = track_key(artist, title);
        let current = self.per_track_offsets.get(&key).copied().unwrap_or(0.0);
        let (lo, hi) = Self::OFFSET_RANGE;
        let next = ((current + delta) * 10.0).round() / 10.0;
        let next = if next.is_finite() { next.clamp(lo, hi) } else if delta > 0.0 { hi } else { lo };
        if next.abs() < 0.05 {
            self.per_track_offsets.remove(&key);
            return 0.0;
        }
        if !self.per_track_offsets.contains_key(&key) && self.per_track_offsets.len() >= Self::MAX_PER_TRACK {
            if let Some(first) = self.per_track_offsets.keys().next().cloned() {
                self.per_track_offsets.remove(&first);
            }
        }
        self.per_track_offsets.insert(key, next);
        next
    }

    /// The nudge's readout: "0.0s", "+0.3s", "−1.2s" (a true minus sign).
    pub fn offset_label(v: f64) -> String {
        let v = (v * 10.0).round() / 10.0;
        if v.abs() < 0.05 {
            "0.0s".to_string()
        } else if v > 0.0 {
            format!("+{v:.1}s")
        } else {
            format!("\u{2212}{:.1}s", -v)
        }
    }

    /// The translation to show under `line` (the active line), if the setting
    /// is on and it adds something: not blank, not a repeat of the line, not
    /// under an instrumental break.
    pub fn translation_of(&self, line: Option<&dyn_core::LyricLine>) -> Option<String> {
        if !self.show_translation {
            return None;
        }
        let line = line?;
        let text = line.text.trim();
        let tr = line.translation.as_deref()?.trim();
        (!text.is_empty() && !tr.is_empty() && !tr.eq_ignore_ascii_case(text)).then(|| tr.to_string())
    }

    /// Total lyric offset for a track (positive = later): the Bluetooth offset
    /// replaces the global one while on Bluetooth; the per-track one is added.
    pub fn offset_for(&self, artist: &str, title: &str, on_bluetooth: bool) -> f64 {
        let per_track = self.per_track_offsets.get(&track_key(artist, title)).copied().unwrap_or(0.0);
        dyn_core::clock::effective_lyric_offset(
            self.global_offset_s,
            self.bluetooth_offset_s,
            on_bluetooth && self.auto_bluetooth_offset,
            per_track,
        )
    }
}

/// Stable key for per-track settings: lowercased, whitespace-collapsed `artist — title`.
pub fn track_key(artist: &str, title: &str) -> String {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    format!("{} — {}", norm(artist), norm(title))
}

// ------------------------------------------------------------------ media / system

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Media {
    /// Ignore short web clips / social video when picking what is "now playing".
    pub web_browsing_mode: bool,
    /// What the compact equalizer draws while media plays.
    pub visualizer_style: VisualizerStyle,
    /// The output picker's Apps view: each app's own volume and mute. Off by
    /// default on macOS (it asks for the audio-capture permission), on by
    /// default on Windows (no permission).
    pub per_app_volume: bool,
    /// macOS: the levels of the apps the user turned down or muted, by
    /// canonical bundle id, oldest adjustment first (at most
    /// `dyn_core::mixer::SAVED_MAX`; apps back at 100 % are removed). Applied
    /// again when the mixer starts. Unused on Windows (it remembers each app's
    /// session volume itself).
    pub app_levels: Vec<dyn_core::mixer::SavedLevel>,
}

impl Default for Media {
    fn default() -> Self {
        Media {
            web_browsing_mode: true,
            visualizer_style: VisualizerStyle::default(),
            per_app_volume: !cfg!(target_os = "macos"),
            app_levels: Vec::new(),
        }
    }
}

/// The compact equalizer's look while media plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualizerStyle {
    /// Four bars following the sound that plays (Windows: the system audio
    /// spectrum); the looping animation until sound is heard, and on macOS.
    #[default]
    Bars,
    /// A dot that swells with the beat.
    Pulse,
    /// The looping bar animation, without listening to the sound.
    Classic,
    /// Still bars.
    Off,
}

impl VisualizerStyle {
    pub const ALL: [VisualizerStyle; 4] = [Self::Bars, Self::Pulse, Self::Classic, Self::Off];

    /// i18n key of the style's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Bars => "media.visualizer.bars",
            Self::Pulse => "media.visualizer.pulse",
            Self::Classic => "media.visualizer.classic",
            Self::Off => "media.visualizer.off",
        }
    }

    /// The style follows the sound (Windows listens to the output only while it shows).
    pub fn is_live(self) -> bool {
        matches!(self, Self::Bars | Self::Pulse)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    En,
    Vi,
    Zh,
}

impl Language {
    pub const ALL: [Language; 3] = [Self::En, Self::Vi, Self::Zh];

    /// The language's name written in itself (never translated).
    pub fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Vi => "Tiếng Việt",
            Self::Zh => "中文",
        }
    }

    /// Best match for a BCP-47 tag like `vi-VN` or `zh-Hans-CN`.
    pub fn from_tag(tag: &str) -> Language {
        let t = tag.to_ascii_lowercase();
        if t.starts_with("vi") {
            Self::Vi
        } else if t.starts_with("zh") {
            Self::Zh
        } else {
            Self::En
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    /// Replace the volume / brightness / keyboard backlight HUD (needs Accessibility).
    pub replace_system_hud: bool,
    /// Windows: hide Windows' own volume / brightness flyout while the island shows its HUD
    /// (opt-in; a guard process puts it back if the app ends without cleaning up).
    pub replace_windows_osd: bool,
    pub charging_activity: bool,
    pub bluetooth_activity: bool,
    /// Show downloads running in the Downloads folder (watches the folder's file names).
    pub downloads: bool,
    /// Alert when the default output device changes.
    pub notify_output: bool,
    /// Alert when the microphone is muted / unmuted.
    pub notify_mic: bool,
    /// Alert at 20 % / 10 % battery, when it is full, and the charger's wattage.
    pub notify_battery: bool,
    /// Alert when the internet goes away / comes back.
    pub notify_network: bool,
    /// Caps Lock / Num Lock, laptop brightness (Windows) and USB device (Windows) activities.
    pub system_huds: bool,
    pub launch_at_login: bool,
    pub language: Language,
    /// The volume / brightness HUD's level: a plain bar or 16 segments.
    pub hud_style: HudStyle,
}

impl Default for System {
    fn default() -> Self {
        System {
            replace_system_hud: true,
            replace_windows_osd: false,
            charging_activity: true,
            bluetooth_activity: true,
            downloads: true,
            notify_output: true,
            notify_mic: true,
            notify_battery: true,
            notify_network: true,
            system_huds: true,
            launch_at_login: true,
            language: Language::En,
            hud_style: HudStyle::Auto,
        }
    }
}

/// How the volume / brightness HUD draws its level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudStyle {
    /// As the system draws it: segments where the system HUD is segmented
    /// (macOS 27.2+), else the bar.
    #[default]
    Auto,
    /// One continuous bar.
    Bar,
    /// 16 segments, one per key press (⌥⇧ quarter steps fill a segment by quarters).
    Segments,
}

impl HudStyle {
    pub const ALL: [HudStyle; 3] = [Self::Auto, Self::Bar, Self::Segments];

    /// i18n key of the style's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "system.hud_style.auto",
            Self::Bar => "system.hud_style.bar",
            Self::Segments => "system.hud_style.segments",
        }
    }

    /// Whether the HUD draws segments; `system_segmented`: the system's own
    /// HUD is the segmented one (macOS 27.2+).
    pub fn segmented(self, system_segmented: bool) -> bool {
        match self {
            Self::Auto => system_segmented,
            Self::Bar => false,
            Self::Segments => true,
        }
    }
}

impl System {
    /// The alert groups these settings turn on.
    pub fn notice_kinds(&self) -> dyn_core::notice::NoticeKinds {
        dyn_core::notice::NoticeKinds {
            output: self.notify_output,
            mic: self.notify_mic,
            battery: self.notify_battery,
            network: self.notify_network,
        }
    }
}

// ------------------------------------------------------------------ weather

pub use dyn_core::weather::TempUnit;

/// Weather glance (Open-Meteo, no key). Off by default: it is the one feature that talks to
/// a weather service about where the user is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Weather {
    pub enabled: bool,
    /// Typed city (`"Hanoi"`, `"Paris, FR"`); empty = nothing to fetch.
    pub city: String,
    pub units: TempUnit,
}

impl Default for Weather {
    fn default() -> Self {
        Weather { enabled: false, city: String::new(), units: TempUnit::Celsius }
    }
}

impl Weather {
    /// Longest city text kept.
    pub const CITY_MAX: usize = 100;

    /// The city to fetch, when the glance is on and a city is set.
    pub fn active_city(&self) -> Option<&str> {
        let c = self.city.trim();
        (self.enabled && !c.is_empty()).then_some(c)
    }
}

// ------------------------------------------------------------------ calendar

/// Next meeting from the system calendar (EventKit / Windows appointments; no accounts).
/// Off by default: turning it on asks for calendar access.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Calendar {
    pub enabled: bool,
    /// Minutes before a meeting its countdown appears (`dyn_core::calendar::LEAD_CHOICES`).
    pub lead_min: u32,
    /// Calendar names to use; empty = all.
    pub calendars: Vec<String>,
}

impl Default for Calendar {
    fn default() -> Self {
        Calendar { enabled: false, lead_min: dyn_core::calendar::DEFAULT_LEAD_MIN, calendars: Vec::new() }
    }
}

impl Calendar {
    /// Longest lead time kept (minutes).
    pub const LEAD_MAX: u32 = 60;
    /// Most calendar names kept.
    pub const CALENDARS_MAX: usize = 64;

    /// The view settings for `dyn_core::calendar::Board::view`.
    pub fn prefs(&self) -> dyn_core::calendar::Prefs {
        dyn_core::calendar::Prefs { lead_min: self.lead_min, calendars: self.calendars.clone() }
    }

    /// Whether calendar `name` is used.
    pub fn uses(&self, name: &str) -> bool {
        self.calendars.is_empty() || self.calendars.iter().any(|c| c == name)
    }

    /// Use / stop using calendar `name`, out of `all` the store has. Using
    /// every one again goes back to "all" (empty), so new calendars show.
    pub fn toggle(&mut self, name: &str, all: &[String]) {
        let mut on: Vec<String> = if self.calendars.is_empty() { all.to_vec() } else { self.calendars.clone() };
        match on.iter().position(|c| c == name) {
            Some(i) => {
                on.remove(i);
            }
            None => on.push(name.to_string()),
        }
        self.calendars = if all.iter().all(|a| on.contains(a)) { Vec::new() } else { on };
    }
}

// ------------------------------------------------------------------ AI quota

/// AI usage glance (Claude Code / Codex limits). Off by default: with `claude_account` it
/// reads Claude Code's stored login (the macOS Keychain may ask) and calls Anthropic's usage
/// endpoint; without it everything stays on this machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiQuota {
    pub enabled: bool,
    pub claude: bool,
    pub codex: bool,
    /// Claude: use the signed-in account's exact limits (network); off = local estimate only.
    pub claude_account: bool,
    /// Warning at this used percent (orange).
    pub warn_percent: u8,
    /// Critical at this used percent (red).
    pub critical_percent: u8,
    /// An alert when a window crosses a threshold or resets.
    pub alerts: bool,
}

impl Default for AiQuota {
    fn default() -> Self {
        AiQuota { enabled: false, claude: true, codex: true, claude_account: true, warn_percent: 80, critical_percent: 95, alerts: true }
    }
}

impl AiQuota {
    /// The warning choices offered (percent).
    pub const WARN_CHOICES: [u8; 5] = [60, 70, 75, 80, 90];
    /// The critical choices offered (percent).
    pub const CRITICAL_CHOICES: [u8; 4] = [90, 95, 98, 100];

    /// The thresholds as fractions (critical never below warning).
    pub fn thresholds(&self) -> dyn_core::quota::Thresholds {
        let warn = f32::from(self.warn_percent.clamp(1, 100)) / 100.0;
        let critical = (f32::from(self.critical_percent.clamp(1, 100)) / 100.0).max(warn);
        dyn_core::quota::Thresholds { warn, critical }
    }

    /// `provider` is on (and the feature).
    pub fn wants(&self, provider: dyn_core::quota::Provider) -> bool {
        self.enabled
            && match provider {
                dyn_core::quota::Provider::Claude => self.claude,
                dyn_core::quota::Provider::Codex => self.codex,
            }
    }
}

// ------------------------------------------------------------------ developer

/// Developer activities (Studio › System › Developer): the Rex terminal and
/// "long command finished". Both on by default (no permission needed); the
/// Rex part stays idle while Rex is not running.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Developer {
    /// Rex: commands running, a block waiting for you / done / failed.
    pub rex: bool,
    /// A command that ran at least `threshold_secs` finished.
    pub long_commands: bool,
    pub threshold_secs: u32,
    /// Commands that never show a card (interactive / long-lived).
    pub ignore: Vec<String>,
    /// Show the card even while the terminal that ran it is frontmost.
    pub always_show: bool,
    /// Rex: a card when a dev server in a block starts listening on a port.
    pub ports: bool,
    /// Rex remote hosts watched too (`rex -S <label>`), by label; opt-in,
    /// none by default.
    pub hosts: Vec<String>,
    /// Rex: a long command's last output line and progress, and a failed
    /// command's first error (read-only reads of the block's output).
    pub rex_output: bool,
    /// Open the file a first error names in VS Code (`vscode://file/…`)
    /// instead of its default app.
    pub open_in_vscode: bool,
    /// The island's Dev tab (agents, Rex commands, ports, recent commands);
    /// shown only while a feature that feeds it is on ([`Config::dev_tab_shown`]).
    pub dev_tab: bool,
}

impl Default for Developer {
    fn default() -> Self {
        Developer {
            rex: true,
            long_commands: true,
            threshold_secs: dyn_core::dev::DEFAULT_THRESHOLD_SECS,
            ignore: dyn_core::dev::default_ignore(),
            always_show: false,
            ports: true,
            hosts: Vec::new(),
            rex_output: true,
            open_in_vscode: false,
            dev_tab: true,
        }
    }
}

impl Developer {
    /// Longest ignore list kept (entries).
    pub const IGNORE_MAX: usize = 200;

    /// The rules the long-command card follows.
    pub fn rules(&self) -> dyn_core::dev::DevRules {
        dyn_core::dev::DevRules { threshold_secs: self.threshold_secs, ignore: self.ignore.clone(), always_show: self.always_show }
    }
}

// ------------------------------------------------------------------ notifications

/// Notification banners in the island (Windows: toasts and social-tab messages).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    /// How long a banner stays before it dismisses itself, milliseconds.
    pub duration_ms: u32,
    /// Windows: turn Windows' own banner off for the apps the island shows (restored when
    /// turned off or on quit), so each notification pops up once.
    pub hide_system_banner: bool,
}

impl Notifications {
    pub const DURATION_RANGE_MS: (u32, u32) = (2000, 15000);
    pub const DEFAULT_DURATION_MS: u32 = 5000;

    /// The banner's life in seconds, clamped to the allowed range.
    pub fn duration_secs(&self) -> f64 {
        let (lo, hi) = Self::DURATION_RANGE_MS;
        f64::from(self.duration_ms.clamp(lo, hi)) / 1000.0
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications { enabled: true, duration_ms: Self::DEFAULT_DURATION_MS, hide_system_banner: false }
    }
}

// ------------------------------------------------------------------ agents

/// AI-agent status (Claude Code, Codex) and script messages (`22nd-notify`),
/// over a local socket / pipe that only this user can reach. Off by default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// Listen for hooks and scripts and show their sessions.
    pub enabled: bool,
    /// Answer permission requests from the island (Allow / Deny); off: they
    /// show as "waiting" and the agent asks in its terminal.
    pub approvals: bool,
    /// How long a permission request waits for an answer before the agent
    /// asks in its terminal, seconds.
    pub timeout_s: u32,
    /// Draw the tools' brand marks (Claude, Codex, …); off: plain symbols.
    pub brand_logos: bool,
}

impl Agents {
    pub const TIMEOUT_RANGE_S: (u32, u32) = (15, 300);
    pub const DEFAULT_TIMEOUT_S: u32 = 60;

    /// The request's wait in seconds, clamped.
    pub fn timeout_secs(&self) -> f64 {
        let (lo, hi) = Self::TIMEOUT_RANGE_S;
        f64::from(self.timeout_s.clamp(lo, hi))
    }
}

impl Default for Agents {
    fn default() -> Self {
        Agents { enabled: false, approvals: true, timeout_s: Self::DEFAULT_TIMEOUT_S, brand_logos: true }
    }
}

// ------------------------------------------------------------------ updates

/// In-app updates (`dyn_update`): the automatic check and what the user
/// already saw or skipped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Check GitHub for a newer release at launch and once a day.
    pub auto_check: bool,
    /// The version whose island card was shown (it is shown once per version).
    pub announced: String,
    /// "Skip This Version": no card for it (Studio still offers it).
    pub skipped: String,
}

impl Updates {
    /// Longest stored version string (a strict version is shorter).
    pub const VERSION_MAX: usize = 64;
}

impl Default for Updates {
    fn default() -> Self {
        Updates { auto_check: true, announced: String::new(), skipped: String::new() }
    }
}

// ------------------------------------------------------------------ hot process

/// Hot process alert (`dyn_core::hot`): a card when one process stays over
/// the CPU line for a while, or passes the memory line. Never kills anything.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotProcess {
    pub enabled: bool,
    /// CPU line in percent of one core (150 = 1.5 cores).
    pub cpu_percent: f64,
    /// Minutes the CPU must stay over the line.
    pub minutes: f64,
    /// Memory line in GB.
    pub memory_gb: f64,
}

impl HotProcess {
    pub const CPU_RANGE: (f64, f64) = (50.0, 1600.0);
    pub const MINUTES_RANGE: (f64, f64) = (1.0, 30.0);
    pub const MEMORY_RANGE_GB: (f64, f64) = (1.0, 64.0);

    /// The thresholds for [`dyn_core::hot::HotWatch`].
    pub fn config(&self) -> dyn_core::hot::HotConfig {
        dyn_core::hot::HotConfig {
            cpu_cores: (self.cpu_percent / 100.0) as f32,
            sustain_secs: (self.minutes * 60.0).round() as u64,
            mem_bytes: (self.memory_gb * dyn_core::hot::GIB as f64).round() as u64,
        }
    }
}

impl Default for HotProcess {
    fn default() -> Self {
        let d = dyn_core::hot::HotConfig::default();
        HotProcess {
            enabled: true,
            cpu_percent: f64::from(d.cpu_cores) * 100.0,
            minutes: d.sustain_secs as f64 / 60.0,
            memory_gb: (d.mem_bytes / dyn_core::hot::GIB) as f64,
        }
    }
}

// ------------------------------------------------------------------ focus

/// The quiet layer while a system Focus is on (`dyn_core::focus`): Windows Focus
/// sessions apply this preset; on macOS a Focus filter sets its own values and
/// this preset fills the ones it leaves unset. Never written by a Focus.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Focus {
    /// Quiet the island while a Focus is on.
    pub follow_system: bool,
    /// Island cards shown meanwhile.
    pub cards: dyn_core::focus::Cards,
    /// "Up Next" peeks meanwhile.
    pub peeks: bool,
    /// The lyric pill meanwhile.
    pub lyrics: bool,
    /// The island's sounds meanwhile.
    pub sounds: bool,
}

impl Focus {
    /// The preset as a layer.
    pub fn layer(&self) -> dyn_core::focus::QuietLayer {
        dyn_core::focus::QuietLayer { cards: self.cards, peeks: self.peeks, lyrics: self.lyrics, sounds: self.sounds }
    }
}

impl Default for Focus {
    fn default() -> Self {
        let d = dyn_core::focus::QuietLayer::FOCUS_DEFAULT;
        Focus { follow_system: true, cards: d.cards, peeks: d.peeks, lyrics: d.lyrics, sounds: d.sounds }
    }
}

// ------------------------------------------------------------------ motion

/// How the island moves (Rex's "Animation style"). Reduce Motion (macOS) /
/// animation effects off (Windows) always wins and behaves as [`MotionStyle::Off`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionStyle {
    /// The quicker, stiffer springs the island shipped with.
    Snappy,
    /// Apple's spring presets (0.5 s pacing, small bounce on expand).
    #[default]
    Natural,
    /// Short cross-fades instead of springs (the Reduce Motion path).
    Off,
}

impl MotionStyle {
    pub const ALL: [MotionStyle; 3] = [Self::Snappy, Self::Natural, Self::Off];

    /// i18n key of the style's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Snappy => "motion.snappy",
            Self::Natural => "motion.natural",
            Self::Off => "motion.off",
        }
    }
}

/// The `motion` section: animation style and the pointer-following rim light.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionSettings {
    pub style: MotionStyle,
    /// Specular highlights: the rim's bright spot follows the pointer over the island.
    pub specular: bool,
}

impl Default for MotionSettings {
    fn default() -> Self {
        MotionSettings { style: MotionStyle::Natural, specular: true }
    }
}

// ------------------------------------------------------------------ position

/// Where the island docks (no-notch displays; a notch Mac keeps it in the notch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dock {
    #[default]
    TopCenter,
    TopLeft,
    TopRight,
    /// Wherever it was dropped: [`Position::custom`] on [`Position::monitor`].
    Custom,
}

impl Dock {
    pub const ALL: [Dock; 4] = [Self::TopCenter, Self::TopLeft, Self::TopRight, Self::Custom];

    /// i18n key of the preset's name.
    pub fn key(self) -> &'static str {
        match self {
            Self::TopCenter => "position.top_center",
            Self::TopLeft => "position.top_left",
            Self::TopRight => "position.top_right",
            Self::Custom => "position.custom",
        }
    }
}

/// The island's place on screen: a preset at the top of a display, or a spot it
/// was dragged to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Position {
    pub dock: Dock,
    /// Extra gap below the top edge for the top presets, DIPs.
    pub top_offset: f64,
    /// Sideways shift of the top presets, DIPs (+ = right).
    pub horizontal_offset: f64,
    /// [`Dock::Custom`]: the island's anchor point (its left edge / centre / right
    /// edge, top or bottom edge, by where it sits) in DIPs from the top-left of
    /// the display's area (the work area on Windows, the screen frame on macOS).
    pub custom: Option<[f64; 2]>,
    /// A point on the chosen display (virtual-screen pixels on Windows, global
    /// points on macOS); `None` = the primary display.
    pub monitor: Option<[i32; 2]>,
    /// No dragging.
    pub lock: bool,
    /// Snap to the top centre, corners and edges while dragging.
    pub magnetic_snap: bool,
}

impl Default for Position {
    fn default() -> Self {
        Position {
            dock: Dock::TopCenter,
            top_offset: 0.0,
            horizontal_offset: 0.0,
            custom: None,
            monitor: None,
            lock: false,
            magnetic_snap: true,
        }
    }
}

impl Position {
    pub const TOP_OFFSET_RANGE: (f64, f64) = (0.0, 60.0);
    pub const H_OFFSET_RANGE: (f64, f64) = (-300.0, 300.0);
    /// Custom anchors stay within this many DIPs of the area's origin.
    pub const CUSTOM_MAX: f64 = 16384.0;
}

// ------------------------------------------------------------------ welcome

/// First-run setup and What's New (`dyn_onboard`): what the app remembers
/// between launches, and the one switch the user sees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Welcome {
    /// The version that ran last (What's New shows once after it changes).
    pub last_seen_version: String,
    /// Show What's New once after an update (its "Don't show again").
    pub whats_new: bool,
    /// The first-run setup was finished or skipped.
    pub onboarded: bool,
}

impl Default for Welcome {
    fn default() -> Self {
        Welcome { last_seen_version: String::new(), whats_new: true, onboarded: false }
    }
}

// ------------------------------------------------------------------ root

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub glass: Glass,
    pub accent: Accent,
    pub island: Island,
    pub lyrics: Lyrics,
    pub media: Media,
    pub system: System,
    pub position: Position,
    pub weather: Weather,
    pub ai_quota: AiQuota,
    pub notifications: Notifications,
    pub motion: MotionSettings,
    pub calendar: Calendar,
    pub developer: Developer,
    pub agents: Agents,
    pub updates: Updates,
    pub hot_process: HotProcess,
    pub focus: Focus,
    pub welcome: Welcome,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: CONFIG_VERSION,
            glass: Glass::default(),
            accent: Accent::default(),
            island: Island::default(),
            lyrics: Lyrics::default(),
            media: Media::default(),
            system: System::default(),
            position: Position::default(),
            weather: Weather::default(),
            ai_quota: AiQuota::default(),
            notifications: Notifications::default(),
            motion: MotionSettings::default(),
            calendar: Calendar::default(),
            developer: Developer::default(),
            agents: Agents::default(),
            updates: Updates::default(),
            hot_process: HotProcess::default(),
            focus: Focus::default(),
            welcome: Welcome::default(),
        }
    }
}

/// Clamp `v` into `[lo, hi]`; a non-finite value becomes `fallback`.
fn clampf(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

impl Config {
    /// The island shows its Dev tab: the setting is on and something feeds
    /// the page (Rex, long commands or the agents).
    pub fn dev_tab_shown(&self) -> bool {
        self.developer.dev_tab && (self.developer.rex || self.developer.long_commands || self.agents.enabled)
    }

    pub const HOVER_DELAY_MAX_MS: u32 = 600;
    pub const SCALE_RANGE: (f64, f64) = (0.85, 1.25);
    pub const SPEED_RANGE: (f64, f64) = (0.3, 2.5);

    /// "Reset to defaults": every setting back to its default except the
    /// language.
    pub fn reset_keeping_language(&self) -> Config {
        let mut c = Config::default();
        c.system.language = self.system.language;
        // What the updater announced / the user skipped is memory, not a setting.
        c.updates.announced = self.updates.announced.clone();
        c.updates.skipped = self.updates.skipped.clone();
        c.welcome.last_seen_version = self.welcome.last_seen_version.clone();
        c.welcome.onboarded = self.welcome.onboarded;
        c
    }

    /// Force every value into its valid range.
    pub fn clamp(&mut self) {
        let d = Config::default();
        self.version = CONFIG_VERSION;

        let g = &mut self.glass;
        g.dim = clampf(g.dim, 0.0, 1.0, g.preset.default_dim());
        g.rim_intensity = clampf(g.rim_intensity, 0.0, 1.0, d.glass.rim_intensity);

        let i = &mut self.island;
        i.hover_delay_ms = i.hover_delay_ms.min(Self::HOVER_DELAY_MAX_MS);
        i.scale = clampf(i.scale, Self::SCALE_RANGE.0, Self::SCALE_RANGE.1, 1.0);
        i.hotkey = i.hotkey.trim().to_string();

        let l = &mut self.lyrics;
        l.pill_lines = l.pill_lines.clamp(1, 3);
        if let PillWidth::Fixed(px) = &mut l.pill_width {
            *px = clampf(*px, PillWidth::MIN, PillWidth::MAX, PillWidth::DEFAULT_FIXED);
        }
        l.transition_speed = clampf(l.transition_speed, Self::SPEED_RANGE.0, Self::SPEED_RANGE.1, 1.0);
        let (lo, hi) = Lyrics::OFFSET_RANGE;
        l.global_offset_s = clampf(l.global_offset_s, lo, hi, 0.0);
        l.bluetooth_offset_s = clampf(l.bluetooth_offset_s, lo, hi, Lyrics::DEFAULT_BLUETOOTH_OFFSET_S);
        l.per_track_offsets.retain(|k, v| !k.is_empty() && v.is_finite());
        for v in l.per_track_offsets.values_mut() {
            *v = v.clamp(lo, hi);
        }
        // A zero per-track offset carries no information.
        l.per_track_offsets.retain(|_, v| *v != 0.0);

        dyn_core::mixer::normalize_saved(&mut self.media.app_levels);

        let w = &mut self.weather;
        w.city = w.city.trim().chars().take(Weather::CITY_MAX).collect();

        let cal = &mut self.calendar;
        cal.lead_min = cal.lead_min.clamp(1, Calendar::LEAD_MAX);
        cal.calendars.retain(|c| !c.trim().is_empty());
        cal.calendars.dedup();
        cal.calendars.truncate(Calendar::CALENDARS_MAX);
        let q = &mut self.ai_quota;
        q.warn_percent = q.warn_percent.clamp(1, 100);
        q.critical_percent = q.critical_percent.clamp(q.warn_percent, 100);
        let dv = &mut self.developer;
        let (lo, hi) = dyn_core::dev::THRESHOLD_RANGE;
        dv.threshold_secs = dv.threshold_secs.clamp(lo, hi);
        dv.ignore = dyn_core::dev::parse_ignore(&dv.ignore.join("\n"));
        dv.ignore.truncate(Developer::IGNORE_MAX);
        dv.hosts = dyn_core::rex_hosts::watch_list(&dv.hosts);

        let n = &mut self.notifications;
        let (lo, hi) = Notifications::DURATION_RANGE_MS;
        n.duration_ms = n.duration_ms.clamp(lo, hi);

        let u = &mut self.updates;
        for v in [&mut u.announced, &mut u.skipped] {
            *v = v.trim().chars().take(Updates::VERSION_MAX).collect();
        }
        let w = &mut self.welcome;
        w.last_seen_version = w.last_seen_version.trim().chars().take(Updates::VERSION_MAX).collect();

        let a = &mut self.agents;
        let (lo, hi) = Agents::TIMEOUT_RANGE_S;
        a.timeout_s = a.timeout_s.clamp(lo, hi);

        let h = &mut self.hot_process;
        let dh = &d.hot_process;
        h.cpu_percent = clampf(h.cpu_percent, HotProcess::CPU_RANGE.0, HotProcess::CPU_RANGE.1, dh.cpu_percent);
        h.minutes = clampf(h.minutes, HotProcess::MINUTES_RANGE.0, HotProcess::MINUTES_RANGE.1, dh.minutes);
        h.memory_gb = clampf(h.memory_gb, HotProcess::MEMORY_RANGE_GB.0, HotProcess::MEMORY_RANGE_GB.1, dh.memory_gb);

        let p = &mut self.position;
        let (lo, hi) = Position::TOP_OFFSET_RANGE;
        p.top_offset = clampf(p.top_offset, lo, hi, 0.0);
        let (lo, hi) = Position::H_OFFSET_RANGE;
        p.horizontal_offset = clampf(p.horizontal_offset, lo, hi, 0.0);
        p.custom = p.custom.filter(|c| c.iter().all(|v| v.is_finite())).map(|c| c.map(|v| v.clamp(0.0, Position::CUSTOM_MAX)));
    }

    /// Parse leniently (see module docs) and clamp.
    pub fn from_json(text: &str) -> Config {
        let value: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => return Config::default(),
        };
        // `clamp` overwrites `version`, so read the stored one from the raw JSON first.
        let from_version = value.get("version").and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1);
        let mut c: Config = lenient(&Config::default(), &value);
        migrate(&mut c, from_version);
        // Version 3: launch at login became on by default; the live config
        // saved with the old default (off) turns it on once. Only here, not
        // in `migrate`: an imported settings file never turns it on.
        if from_version < 3 {
            c.system.launch_at_login = true;
        }
        // 0.3.6–0.3.7 had a "Rest in the menu bar" switch (on by default) in
        // place of the style: keep what it showed. It only touched displays
        // without a notch, so off is Auto (a notch display keeps its notch).
        if let Some(menu_bar) = value.pointer("/island/menu_bar_island").and_then(Value::as_bool) {
            if value.pointer("/island/style").is_none() {
                c.island.style = if menu_bar { IslandStyle::Notch } else { IslandStyle::Auto };
            }
        }
        c.clamp();
        c
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("config serialises")
    }

    pub fn load_from(path: &Path) -> std::io::Result<Config> {
        let text = std::fs::read_to_string(path)?;
        Ok(Config::from_json(&text))
    }

    /// Atomic save: write a sibling temp file, fsync, rename over the target.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        let result = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(self.to_json().as_bytes())?;
            f.write_all(b"\n")?;
            f.sync_all()?;
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// Where the settings live: `~/Library/Application Support/22nd Dynamic/config.json` on
/// macOS, `%APPDATA%\22nd Dynamic\config.json` on Windows, `~/.config/22nd Dynamic/config.json`
/// elsewhere. `None` if the base environment variable is not set.
pub fn default_path() -> Option<PathBuf> {
    Some(dyn_core::paths::data_dir()?.join("config.json"))
}

/// Upgrade values saved by an older version. Only values still equal to the old
/// defaults (serialised verbatim, so exact comparison is safe) are replaced.
pub(crate) fn migrate(c: &mut Config, from_version: u32) {
    if from_version < 2 {
        if c.glass.preset == GlassPreset::Liquid && c.glass.dim == 0.55 {
            c.glass.dim = GlassPreset::Liquid.default_dim();
        }
        if c.glass.rim_intensity == 0.7 {
            c.glass.rim_intensity = Glass::default().rim_intensity;
        }
    }
}

/// Overlay `input` onto `default` one leaf at a time, keeping only the leaves
/// that still produce a valid `T`. A bad field therefore costs only that field.
pub(crate) fn lenient<T: Serialize + DeserializeOwned + Clone>(default: &T, input: &Value) -> T {
    let Ok(mut base) = serde_json::to_value(default) else {
        return default.clone();
    };
    let valid = |v: &Value| serde_json::from_value::<T>(v.clone()).is_ok();
    // Fast path: the whole document is valid.
    let mut whole = base.clone();
    merge_all(&mut whole, input);
    if valid(&whole) {
        return serde_json::from_value(whole).unwrap_or_else(|_| default.clone());
    }
    merge_checked(&mut base, input, &mut Vec::new(), &valid);
    serde_json::from_value(base).unwrap_or_else(|_| default.clone())
}

fn merge_all(base: &mut Value, input: &Value) {
    match (base, input) {
        (Value::Object(b), Value::Object(i)) => {
            for (k, v) in i {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => merge_all(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, i) => *b = i.clone(),
    }
}

fn merge_checked(root: &mut Value, input: &Value, path: &mut Vec<String>, valid: &dyn Fn(&Value) -> bool) {
    let Value::Object(map) = input else { return };
    for (k, v) in map {
        path.push(k.clone());
        let existing_is_object = pointer(root, path).is_some_and(Value::is_object);
        if existing_is_object && v.is_object() {
            merge_checked(root, v, path, valid);
        } else {
            let previous = pointer(root, path).cloned();
            set_at(root, path, Some(v.clone()));
            if !valid(root) {
                set_at(root, path, previous);
            }
        }
        path.pop();
    }
}

fn pointer<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(root, |v, k| v.get(k))
}

fn set_at(root: &mut Value, path: &[String], value: Option<Value>) {
    let Some((last, parents)) = path.split_last() else { return };
    let mut cur = root;
    for k in parents {
        match cur.get_mut(k) {
            Some(next) => cur = next,
            None => return,
        }
    }
    if let Value::Object(m) = cur {
        match value {
            Some(v) => {
                m.insert(last.clone(), v);
            }
            None => {
                m.remove(last);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_preset_defaults() {
        let d = Focus::default();
        assert!(d.follow_system);
        assert_eq!(d.layer(), dyn_core::focus::QuietLayer::FOCUS_DEFAULT);
        let old: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(old.focus, Focus::default());
        let c: Config = serde_json::from_str(r#"{"focus":{"cards":"none"}}"#).unwrap();
        assert_eq!(c.focus.cards, dyn_core::focus::Cards::None);
        assert!(c.focus.follow_system);
    }

    #[test]
    fn hot_process_defaults_and_clamp() {
        let d = HotProcess::default();
        assert!(d.enabled);
        assert_eq!(d.config(), dyn_core::hot::HotConfig::default());
        let mut c = Config {
            hot_process: HotProcess { enabled: true, cpu_percent: f64::NAN, minutes: 0.0, memory_gb: 999.0 },
            ..Default::default()
        };
        c.clamp();
        assert_eq!(c.hot_process.cpu_percent, 150.0);
        assert_eq!(c.hot_process.minutes, 1.0);
        assert_eq!(c.hot_process.memory_gb, 64.0);
        // Older configs without the section get the defaults.
        let old: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(old.hot_process, HotProcess::default());
    }

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert_eq!(c.version, CONFIG_VERSION);
        assert_eq!(c.glass.preset, GlassPreset::Liquid);
        assert_eq!(c.glass.dim, GlassPreset::Liquid.default_dim());
        assert!(c.glass.rim_light && c.glass.glint && c.glass.shadow);
        assert_eq!(c.accent, Accent::Blue);
        assert!(c.island.hover_open);
        assert!(!c.island.keep_expanded, "pinned is opt-in");
        assert!(c.island.hover_delay_ms <= Config::HOVER_DELAY_MAX_MS);
        assert_eq!(c.island.scale, 1.0);
        assert!(!c.island.fake_notch && !c.island.ghost_mode);
        assert!(c.lyrics.enabled);
        assert_eq!(c.lyrics.pill_lines, 1);
        assert_eq!(c.lyrics.pill_width, PillWidth::Auto);
        assert_eq!(c.lyrics.transition, Transition::Fade);
        assert!(c.media.web_browsing_mode);
        assert_eq!(c.system.language, Language::En);
        assert!(c.system.launch_at_login);
        // Defaults are already within range.
        let mut d = c.clone();
        d.clamp();
        assert_eq!(c, d);
    }

    #[test]
    fn hotkey_defaults_per_platform_and_switches() {
        let mut i = Island::default();
        let hk = i.hotkey().expect("default parses");
        assert_eq!(hk.label_windows(), "Alt+Win+I");
        i.set_hotkey_enabled(false);
        assert_eq!((i.hotkey.as_str(), i.hotkey()), ("", None));
        i.set_hotkey_enabled(true);
        assert_eq!(i.hotkey(), Some(hk));
        i.hotkey = "Ctrl+Shift+Space".into();
        i.set_hotkey_enabled(true);
        assert_eq!(i.hotkey, "Ctrl+Shift+Space", "a custom shortcut is kept");
        let c = Config::from_json(r#"{"island":{"hotkey":"  ⌃⌥K "}}"#);
        assert_eq!(c.island.hotkey, "⌃⌥K");
        assert!(c.island.hotkey().is_some());
    }

    #[test]
    fn calendar_is_opt_in_and_clamped() {
        let c = Config::default();
        assert!(!c.calendar.enabled, "asks for calendar access: off by default");
        assert_eq!(c.calendar.lead_min, 10);
        let c = Config::from_json(r#"{"calendar":{"enabled":true,"lead_min":900,"calendars":["Work","","Work"]}}"#);
        assert!(c.calendar.enabled);
        assert_eq!(c.calendar.lead_min, Calendar::LEAD_MAX);
        assert_eq!(c.calendar.calendars, ["Work"]);
        let c = Config::from_json(r#"{"calendar":{"lead_min":"soon"}}"#);
        assert_eq!(c.calendar.lead_min, 10, "a bad value falls back");
    }

    #[test]
    fn calendar_choice_toggles_back_to_all() {
        let all = ["Work".to_string(), "Family".to_string()];
        let mut c = Calendar::default();
        assert!(c.uses("Family"));
        c.toggle("Family", &all);
        assert_eq!(c.calendars, ["Work"]);
        assert!(!c.uses("Family") && c.uses("Work"));
        c.toggle("Family", &all);
        assert!(c.calendars.is_empty(), "every one on again = all");
    }

    #[test]
    fn ai_quota_is_opt_in_with_sane_thresholds() {
        use dyn_core::quota::Provider;
        let c = Config::default();
        assert!(!c.ai_quota.enabled && !c.ai_quota.wants(Provider::Claude));
        assert_eq!(c.ai_quota.thresholds(), dyn_core::quota::Thresholds { warn: 0.8, critical: 0.95 });
        let c = Config::from_json(r#"{"ai_quota":{"enabled":true,"codex":false,"warn_percent":90,"critical_percent":50}}"#);
        assert!(c.ai_quota.wants(Provider::Claude) && !c.ai_quota.wants(Provider::Codex));
        assert_eq!((c.ai_quota.warn_percent, c.ai_quota.critical_percent), (90, 90), "critical never under warning");
        let c = Config::from_json(r#"{"ai_quota":{"enabled":"yes","warn_percent":0}}"#);
        assert!(!c.ai_quota.enabled);
        assert_eq!(c.ai_quota.warn_percent, 1);
    }

    #[test]
    fn weather_is_opt_in_and_needs_a_city() {
        let c = Config::default();
        assert!(!c.weather.enabled);
        assert_eq!(c.weather.active_city(), None);
        let c = Config::from_json(r#"{"weather":{"enabled":true,"city":"  Hanoi ","units":"fahrenheit"}}"#);
        assert_eq!(c.weather.active_city(), Some("Hanoi"));
        assert_eq!(c.weather.units, TempUnit::Fahrenheit);
        let c = Config::from_json(r#"{"weather":{"enabled":true,"city":"   ","units":"kelvin"}}"#);
        assert_eq!(c.weather.active_city(), None);
        assert_eq!(c.weather.units, TempUnit::Celsius, "an unknown unit falls back");
        let long = "x".repeat(300);
        let c = Config::from_json(&format!(r#"{{"weather":{{"city":"{long}"}}}}"#));
        assert_eq!(c.weather.city.len(), Weather::CITY_MAX);
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.glass.preset = GlassPreset::Smoked;
        c.glass.dim = 0.9;
        c.accent = Accent::AlbumArt;
        c.island.scale = 1.1;
        c.lyrics.pill_width = PillWidth::Fixed(320.0);
        c.lyrics.align = Align::Right;
        c.lyrics.transition = Transition::Wipe;
        c.lyrics.per_track_offsets.insert(track_key("M83", "Midnight City"), -0.4);
        c.system.language = Language::Vi;
        let back = Config::from_json(&c.to_json());
        assert_eq!(c, back);
    }

    #[test]
    fn karaoke_transition_is_stored_by_name() {
        let mut c = Config::default();
        c.lyrics.transition = Transition::Karaoke;
        assert!(c.to_json().contains("\"karaoke\""));
        assert_eq!(Config::from_json(&c.to_json()).lyrics.transition, Transition::Karaoke);
    }

    #[test]
    fn default_path_is_in_the_app_folder() {
        // `None` only when HOME / APPDATA is unset; otherwise the layout is fixed.
        if let Some(p) = default_path() {
            assert!(p.ends_with("22nd Dynamic/config.json"), "{}", p.display());
            #[cfg(windows)]
            assert!(
                p.starts_with(std::env::var_os("APPDATA").unwrap()),
                "{}",
                p.display()
            );
        }
    }

    #[test]
    fn file_round_trip_is_atomic() {
        let dir = std::env::temp_dir().join(format!("22nd-dynamic-test-{}", std::process::id()));
        let path = dir.join("nested/config.json");
        let c = Config { accent: Accent::Green, ..Default::default() };
        c.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).unwrap(), c);
        // No temp files left behind.
        let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(entries.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tolerates_unknown_and_missing_fields() {
        let json = r#"{
            "from_the_future": {"x": 1},
            "glass": {"preset": "crystal", "sparkle": true},
            "island": {"hover_open": false}
        }"#;
        let c = Config::from_json(json);
        assert_eq!(c.glass.preset, GlassPreset::Crystal);
        // Missing field in a present section → default.
        assert_eq!(c.glass.rim_intensity, Glass::default().rim_intensity);
        assert!(!c.island.hover_open);
        assert_eq!(c.island.scale, 1.0);
        assert_eq!(c.lyrics, Lyrics::default());
    }

    #[test]
    fn motion_defaults_to_natural_with_specular() {
        let c = Config::default();
        assert_eq!(c.motion.style, MotionStyle::Natural);
        assert!(c.motion.specular);
        assert_eq!(MotionStyle::ALL, [MotionStyle::Snappy, MotionStyle::Natural, MotionStyle::Off]);
        assert_eq!(MotionStyle::ALL.map(MotionStyle::key), ["motion.snappy", "motion.natural", "motion.off"]);
    }

    #[test]
    fn motion_section_loads_leniently() {
        // A config.json written before the section existed keeps working.
        let old = Config::from_json(r#"{"version":2,"glass":{"preset":"smoked"},"island":{"hover_open":false}}"#);
        assert_eq!(old.motion, MotionSettings::default());
        assert_eq!(old.glass.preset, GlassPreset::Smoked);
        assert!(!old.island.hover_open);
        // Stored values round-trip as snake_case.
        let c = Config { motion: MotionSettings { style: MotionStyle::Off, specular: false }, ..Config::default() };
        assert!(c.to_json().contains(r#""style": "off""#));
        assert_eq!(Config::from_json(&c.to_json()).motion, c.motion);
        // An unknown style (a newer build) costs only that field.
        let c = Config::from_json(r#"{"motion":{"style":"bouncy","specular":false}}"#);
        assert_eq!(c.motion.style, MotionStyle::Natural);
        assert!(!c.motion.specular);
        assert_eq!(Config::from_json(r#"{"motion":{"style":"snappy"}}"#).motion.style, MotionStyle::Snappy);
    }

    #[test]
    fn keep_expanded_is_persisted_and_missing_means_unpinned() {
        let mut c = Config::default();
        c.island.keep_expanded = true;
        let back = Config::from_json(&c.to_json());
        assert!(back.island.keep_expanded);
        // A config written before the pin existed: not pinned.
        assert!(!Config::from_json(r#"{"island": {"hover_open": true}}"#).island.keep_expanded);
    }

    #[test]
    fn bad_field_only_loses_that_field() {
        let json = r#"{
            "accent": "ultraviolet",
            "glass": {"preset": "holographic", "dim": 0.3, "shadow": "yes"},
            "lyrics": {"pill_lines": 2, "align": 7, "pill_width": {"fixed": 250}},
            "system": {"language": "vi"}
        }"#;
        let c = Config::from_json(json);
        assert_eq!(c.accent, Accent::Blue);
        assert_eq!(c.glass.preset, GlassPreset::Liquid);
        assert_eq!(c.glass.dim, 0.3);
        assert!(c.glass.shadow);
        assert_eq!(c.lyrics.pill_lines, 2);
        assert_eq!(c.lyrics.align, Align::Center);
        assert_eq!(c.lyrics.pill_width, PillWidth::Fixed(250.0));
        assert_eq!(c.system.language, Language::Vi);
    }

    #[test]
    fn garbage_gives_defaults() {
        assert_eq!(Config::from_json("not json"), Config::default());
        assert_eq!(Config::from_json("[1,2]"), Config::default());
        assert_eq!(Config::from_json(""), Config::default());
    }

    #[test]
    fn v1_defaults_migrate() {
        let c = Config::from_json(r#"{"version":1,"glass":{"preset":"liquid","dim":0.55,"rim_intensity":0.7}}"#);
        assert_eq!(c.glass.dim, 0.40);
        assert_eq!(c.glass.rim_intensity, 0.6);
        assert_eq!(c.version, CONFIG_VERSION);
    }

    #[test]
    fn v1_hand_tuned_kept() {
        let c = Config::from_json(r#"{"version":1,"glass":{"preset":"liquid","dim":0.3,"rim_intensity":0.9}}"#);
        assert_eq!(c.glass.dim, 0.3);
        assert_eq!(c.glass.rim_intensity, 0.9);
    }

    #[test]
    fn v1_other_preset_dim_kept() {
        let c = Config::from_json(r#"{"version":1,"glass":{"preset":"smoked","dim":0.82}}"#);
        assert_eq!(c.glass.dim, 0.82);
    }

    #[test]
    fn app_levels_default_empty_and_clean_on_load() {
        assert!(Config::default().media.app_levels.is_empty());
        let c = Config::from_json(r#"{"version":2,"media":{"per_app_volume":true}}"#);
        assert!(c.media.per_app_volume && c.media.app_levels.is_empty());
        let c = Config::from_json(
            r#"{"version":2,"media":{"app_levels":[{"key":"a","level":0.4},{"key":"b","level":1.0},{"key":"a","level":2,"muted":true}]}}"#,
        );
        assert_eq!(c.media.app_levels, vec![dyn_core::mixer::SavedLevel { key: "a".into(), level: 1.0, muted: true }]);
        // A malformed list falls back to empty, the rest of the file survives.
        let c = Config::from_json(r#"{"version":2,"media":{"app_levels":"nope","web_browsing_mode":false}}"#);
        assert!(c.media.app_levels.is_empty() && !c.media.web_browsing_mode);
        let back = Config::from_json(&c.to_json());
        assert_eq!(back, c);
    }

    #[test]
    fn v2_not_remigrated() {
        let c = Config::from_json(r#"{"version":2,"glass":{"dim":0.55}}"#);
        assert_eq!(c.glass.dim, 0.55);
    }

    #[test]
    fn missing_version_is_v1() {
        let c = Config::from_json(r#"{"glass":{"dim":0.55}}"#);
        assert_eq!(c.glass.dim, 0.40);
    }

    #[test]
    fn liquid_windows_darkening_floor() {
        let tint = GlassPreset::Liquid.tint().3 * 0.15;
        let dim = GlassPreset::Liquid.default_dim();
        let d = 1.0 - (1.0 - tint) * (1.0 - dim);
        assert!(d >= 0.45, "darkening {d}");
    }

    #[test]
    fn clamping() {
        let json = r#"{
            "glass": {"dim": 3.0, "rim_intensity": -1},
            "island": {"hover_delay_ms": 5000, "scale": 9.0},
            "lyrics": {"pill_lines": 7, "pill_width": {"fixed": 10}, "transition_speed": 0.01,
                       "global_offset_s": -99, "per_track_offsets": {"a — b": 42, "c — d": 0}}
        }"#;
        let c = Config::from_json(json);
        assert_eq!(c.glass.dim, 1.0);
        assert_eq!(c.glass.rim_intensity, 0.0);
        assert_eq!(c.island.hover_delay_ms, 600);
        assert_eq!(c.island.scale, 1.25);
        assert_eq!(c.lyrics.pill_lines, 3);
        assert_eq!(c.lyrics.pill_width, PillWidth::Fixed(PillWidth::MIN));
        assert_eq!(c.lyrics.transition_speed, 0.3);
        assert_eq!(c.lyrics.global_offset_s, -5.0);
        assert_eq!(c.lyrics.per_track_offsets.get("a — b"), Some(&5.0));
        assert!(!c.lyrics.per_track_offsets.contains_key("c — d"));

        let mut c = Config::default();
        c.lyrics.pill_lines = 0;
        c.glass.dim = f64::NAN;
        c.island.scale = f64::INFINITY;
        c.clamp();
        assert_eq!(c.lyrics.pill_lines, 1);
        assert_eq!(c.glass.dim, GlassPreset::Liquid.default_dim());
        assert_eq!(c.island.scale, 1.0);
    }

    #[test]
    fn notifications_default_and_clamp() {
        let d = Config::default();
        assert!(d.notifications.enabled);
        assert_eq!(d.notifications.duration_ms, 5000);
        assert_eq!(d.notifications.duration_secs(), 5.0);
        let c = Config::from_json(r#"{"notifications": {"duration_ms": 90000}}"#);
        assert_eq!(c.notifications.duration_ms, 15000);
        assert!(c.notifications.enabled, "missing field keeps its default");
        let c = Config::from_json(r#"{"notifications": {"enabled": false, "duration_ms": 10}}"#);
        assert_eq!((c.notifications.enabled, c.notifications.duration_ms), (false, 2000));
        // Unclamped values still give a valid life.
        let n = Notifications { duration_ms: 1, ..Default::default() };
        assert_eq!(n.duration_secs(), 2.0);
        let n = Notifications { duration_ms: u32::MAX, ..Default::default() };
        assert_eq!(n.duration_secs(), 15.0);
        assert_eq!(Config::from_json(&d.to_json()).notifications, d.notifications);
    }

    #[test]
    fn track_keys_and_offsets() {
        assert_eq!(track_key("  M83 ", "Midnight   City"), "m83 — midnight city");
        let mut l = Lyrics { global_offset_s: 0.5, ..Default::default() };
        l.per_track_offsets.insert(track_key("M83", "Midnight City"), -0.2);
        assert!((l.offset_for("m83", "MIDNIGHT CITY", false) - 0.3).abs() < 1e-9);
        assert_eq!(l.offset_for("other", "song", false), 0.5);
        // Bluetooth replaces the global base; per-track still adds.
        assert!((l.offset_for("M83", "Midnight City", true) - 0.02).abs() < 1e-9);
        l.auto_bluetooth_offset = false;
        assert_eq!(l.offset_for("other", "song", true), 0.5);
    }

    #[test]
    fn bluetooth_offset_default_and_clamp() {
        assert_eq!(Lyrics::default().bluetooth_offset_s, 0.22);
        let mut c = Config::default();
        c.lyrics.bluetooth_offset_s = 9.0;
        c.clamp();
        assert_eq!(c.lyrics.bluetooth_offset_s, 5.0);
        c.lyrics.bluetooth_offset_s = f64::NAN;
        c.clamp();
        assert_eq!(c.lyrics.bluetooth_offset_s, 0.22);
    }

    #[test]
    fn nudge_steps_rounds_and_clamps_per_track() {
        let mut l = Lyrics::default();
        assert_eq!(l.track_offset("M83", "Midnight City"), 0.0);
        // Steps of 0.1 s without float drift.
        for _ in 0..3 {
            l.nudge_track_offset("M83", "Midnight City", Lyrics::NUDGE_STEP_S);
        }
        assert_eq!(l.track_offset("m83", "midnight city"), 0.3);
        assert_eq!(l.per_track_offsets.get(&track_key("M83", "Midnight City")), Some(&0.3));
        assert_eq!(l.nudge_track_offset("M83", "Midnight City", -0.45), -0.2);
        // Back to zero removes the entry.
        assert_eq!(l.nudge_track_offset("M83", "Midnight City", 0.2), 0.0);
        assert!(l.per_track_offsets.is_empty());
        // Clamped to the offset range.
        assert_eq!(l.nudge_track_offset("a", "b", 99.0), Lyrics::OFFSET_RANGE.1);
        assert_eq!(l.nudge_track_offset("a", "b", -99.0), Lyrics::OFFSET_RANGE.0);
        assert_eq!(l.nudge_track_offset("a", "b", f64::NAN), Lyrics::OFFSET_RANGE.0);
        // The total offset follows.
        assert_eq!(l.offset_for("a", "b", false), -5.0);
    }

    #[test]
    fn nudge_keeps_the_table_bounded() {
        let mut l = Lyrics::default();
        for n in 0..Lyrics::MAX_PER_TRACK + 5 {
            l.nudge_track_offset("artist", &format!("song {n:03}"), 0.1);
        }
        assert_eq!(l.per_track_offsets.len(), Lyrics::MAX_PER_TRACK);
        // The newest entry is kept.
        assert_eq!(l.track_offset("artist", &format!("song {:03}", Lyrics::MAX_PER_TRACK + 4)), 0.1);
        // Changing an existing entry evicts nothing.
        let before = l.per_track_offsets.len();
        l.nudge_track_offset("artist", &format!("song {:03}", Lyrics::MAX_PER_TRACK + 4), 0.1);
        assert_eq!(l.per_track_offsets.len(), before);
    }

    #[test]
    fn offset_labels() {
        assert_eq!(Lyrics::offset_label(0.0), "0.0s");
        assert_eq!(Lyrics::offset_label(0.3), "+0.3s");
        assert_eq!(Lyrics::offset_label(-1.2), "\u{2212}1.2s");
        assert_eq!(Lyrics::offset_label(-0.04), "0.0s");
    }

    #[test]
    fn clock_formats() {
        assert_eq!(format_clock(9, 5, true), "09:05");
        assert_eq!(format_clock(21, 30, true), "21:30");
        assert_eq!(format_clock(0, 7, false), "12:07 AM");
        assert_eq!(format_clock(12, 0, false), "12:00 PM");
        assert_eq!(format_clock(21, 30, false), "9:30 PM");
        assert_eq!(format_clock(11, 59, false), "11:59 AM");
        assert!(Island::default().clock_24h);
    }

    #[test]
    fn translation_selection() {
        let line = |text: &str, tr: Option<&str>| dyn_core::LyricLine { start: 0.0, text: text.into(), translation: tr.map(Into::into), ..Default::default() };
        let mut l = Lyrics::default();
        assert!(!l.show_translation);
        let a = line("你好", Some("hello"));
        assert_eq!(l.translation_of(Some(&a)), None, "off by default");
        l.show_translation = true;
        assert_eq!(l.translation_of(Some(&a)).as_deref(), Some("hello"));
        assert_eq!(l.translation_of(None), None);
        assert_eq!(l.translation_of(Some(&line("x", None))), None);
        assert_eq!(l.translation_of(Some(&line("x", Some("  ")))), None);
        // A translation that only repeats the line is not shown.
        assert_eq!(l.translation_of(Some(&line("Hello", Some(" hello ")))), None);
        // No translation under an instrumental break.
        assert_eq!(l.translation_of(Some(&line(" ", Some("hi")))), None);
        assert_eq!(l.translation_of(Some(&line("a", Some(" b ")))).as_deref(), Some("b"));
    }

    #[test]
    fn reset_keeps_only_the_language() {
        let mut c = Config::default();
        c.system.language = Language::Zh;
        c.accent = Accent::Red;
        c.island.clock_24h = false;
        c.lyrics.per_track_offsets.insert("a — b".into(), 1.0);
        let r = c.reset_keeping_language();
        assert_eq!(r.system.language, Language::Zh);
        assert_eq!(Config { system: System { language: Language::En, ..r.system.clone() }, ..r }, Config::default());
    }

    #[test]
    fn language_from_tag() {
        assert_eq!(Language::from_tag("vi-VN"), Language::Vi);
        assert_eq!(Language::from_tag("zh-Hans-CN"), Language::Zh);
        assert_eq!(Language::from_tag("en-US"), Language::En);
        assert_eq!(Language::from_tag("fr"), Language::En);
    }
    #[test]
    fn position_defaults_keep_the_island_top_centre() {
        let p = Position::default();
        assert_eq!(p.dock, Dock::TopCenter);
        assert_eq!((p.top_offset, p.horizontal_offset), (0.0, 0.0));
        assert_eq!((p.custom, p.monitor), (None, None));
        assert!(!p.lock && p.magnetic_snap);
        assert_eq!(Config::default().position, p);
    }

    #[test]
    fn position_round_trips_and_clamps() {
        let c = Config {
            position: Position {
                dock: Dock::Custom,
                top_offset: 12.0,
                horizontal_offset: -40.0,
                custom: Some([311.5, 902.0]),
                monitor: Some([-960, 540]),
                lock: true,
                magnetic_snap: false,
            },
            ..Default::default()
        };
        assert_eq!(Config::from_json(&c.to_json()), c);

        let json = r#"{"position": {"dock": "top_left", "top_offset": 500, "horizontal_offset": -9000,
            "custom": [1e12, -5], "monitor": [1, 2], "lock": true}}"#;
        let c = Config::from_json(json);
        assert_eq!(c.position.dock, Dock::TopLeft);
        assert_eq!(c.position.top_offset, Position::TOP_OFFSET_RANGE.1);
        assert_eq!(c.position.horizontal_offset, Position::H_OFFSET_RANGE.0);
        assert_eq!(c.position.custom, Some([Position::CUSTOM_MAX, 0.0]));
        assert_eq!(c.position.monitor, Some([1, 2]));
        assert!(c.position.lock && c.position.magnetic_snap);

        // A bad dock name costs only the dock; a non-finite custom point is dropped.
        let c = Config::from_json(r#"{"position": {"dock": "taskbar_left", "top_offset": 8}}"#);
        assert_eq!((c.position.dock, c.position.top_offset), (Dock::TopCenter, 8.0));
        let mut c = Config::default();
        c.position.custom = Some([f64::NAN, 3.0]);
        c.position.top_offset = f64::INFINITY;
        c.clamp();
        assert_eq!((c.position.custom, c.position.top_offset), (None, 0.0));
    }

    #[test]
    fn visualizer_style_defaults_to_live_bars_and_round_trips() {
        let c = Config::default();
        assert_eq!(c.media.visualizer_style, VisualizerStyle::Bars);
        assert!(VisualizerStyle::Bars.is_live() && VisualizerStyle::Pulse.is_live());
        assert!(!VisualizerStyle::Classic.is_live() && !VisualizerStyle::Off.is_live());
        for style in VisualizerStyle::ALL {
            let mut c = Config::default();
            c.media.visualizer_style = style;
            assert_eq!(Config::from_json(&c.to_json()).media.visualizer_style, style);
        }
        let c = Config::from_json(r#"{"media": {"visualizer_style": "pulse", "web_browsing_mode": false}}"#);
        assert_eq!((c.media.visualizer_style, c.media.web_browsing_mode), (VisualizerStyle::Pulse, false));
        // An unknown style costs only the style.
        let c = Config::from_json(r#"{"media": {"visualizer_style": "spiral", "web_browsing_mode": false}}"#);
        assert_eq!((c.media.visualizer_style, c.media.web_browsing_mode), (VisualizerStyle::Bars, false));
    }

    #[test]
    fn hud_style_defaults_to_the_systems_look() {
        let d = Config::default();
        assert_eq!(d.system.hud_style, HudStyle::Auto);
        assert!(d.system.hud_style.segmented(true), "macOS 27.2+: segments, as the system");
        assert!(!d.system.hud_style.segmented(false), "older: the bar");
        assert!(HudStyle::Segments.segmented(false) && !HudStyle::Bar.segmented(true));
        let c = Config::from_json(r#"{"system": {"hud_style": "segments"}}"#);
        assert_eq!(c.system.hud_style, HudStyle::Segments);
        assert!(c.glass.follow_system, "missing key: follow the system glass");
        let c = Config::from_json(r#"{"glass": {"follow_system": false}}"#);
        assert!(!c.glass.follow_system);
        for s in HudStyle::ALL {
            assert!(crate::i18n::has_key(s.key()), "{}", s.key());
        }
    }

    #[test]
    fn system_huds_default_on() {
        assert!(Config::default().system.system_huds);
        let c = Config::from_json(r#"{"system": {"system_huds": false}}"#);
        assert!(!c.system.system_huds && c.system.charging_activity);
    }

    #[test]
    fn developer_defaults_on_and_clamps() {
        let d = Config::default().developer;
        assert!(d.rex && d.long_commands && !d.always_show);
        assert!(d.rex_output && !d.open_in_vscode);
        assert_eq!(d.threshold_secs, 10);
        assert!(d.ignore.iter().any(|e| e == "vim"));
        let c = Config::from_json(r#"{"developer": {"rex": false, "threshold_secs": 0, "ignore": [" tail  -f ", "", "vim", "vim"]}}"#);
        assert!(!c.developer.rex && c.developer.long_commands);
        assert_eq!(c.developer.threshold_secs, dyn_core::dev::THRESHOLD_RANGE.0);
        assert_eq!(c.developer.ignore, ["tail -f", "vim"]);
        assert_eq!(Config::from_json(&c.to_json()).developer, c.developer);
        assert_eq!(c.developer.rules().threshold_secs, 2);
        assert!(d.ports && d.hosts.is_empty(), "ports on, remote hosts opt-in");
        let c = Config::from_json(r#"{"developer": {"ports": false, "hosts": ["studio-win", "-oProxyCommand=x", "a b", "STUDIO-WIN", "attic"]}}"#);
        assert!(!c.developer.ports);
        assert_eq!(c.developer.hosts, ["studio-win", "attic"]);
    }

    #[test]
    fn updates_default_on_and_survive_reset() {
        // A config from before the updater: the check is on.
        let c = Config::from_json(r#"{"version": 1, "system": {}}"#);
        assert!(c.updates.auto_check);
        assert_eq!(c.updates.skipped, "");
        let mut c = Config::from_json(r#"{"updates": {"auto_check": false, "skipped": " 0.3.0 ", "announced": "0.3.0"}}"#);
        assert!(!c.updates.auto_check);
        assert_eq!(c.updates.skipped, "0.3.0");
        c.updates.skipped = "x".repeat(500);
        c.clamp();
        assert_eq!(c.updates.skipped.len(), Updates::VERSION_MAX);
        let r = c.reset_keeping_language();
        assert!(r.updates.auto_check);
        assert_eq!(r.updates.announced, "0.3.0");
    }

    #[test]
    fn welcome_defaults_clamp_and_survive_reset() {
        let d = Config::default().welcome;
        assert_eq!(d.last_seen_version, "");
        assert!(d.whats_new && !d.onboarded);
        // A config from before What's New: the section's defaults.
        assert_eq!(Config::from_json(r#"{"version": 2}"#).welcome, d);
        let mut c = Config::from_json(r#"{"welcome": {"last_seen_version": " 0.3.2 ", "whats_new": false, "onboarded": true}}"#);
        assert_eq!(c.welcome.last_seen_version, "0.3.2");
        assert!(!c.welcome.whats_new && c.welcome.onboarded);
        c.welcome.last_seen_version = "9".repeat(300);
        c.clamp();
        assert_eq!(c.welcome.last_seen_version.len(), Updates::VERSION_MAX);
        // Memory, not a setting: kept by Reset (the "show after updates" switch resets).
        c.welcome.last_seen_version = "0.3.2".into();
        let r = c.reset_keeping_language();
        assert_eq!(r.welcome.last_seen_version, "0.3.2");
        assert!(r.welcome.onboarded && r.welcome.whats_new);
        assert_eq!(Config::from_json(&c.to_json()).welcome, c.welcome);
    }

    #[test]
    fn multi_activity_defaults_to_pair_and_round_trips() {
        assert_eq!(Config::default().island.multi_activity, MultiActivity::Pair);
        // A config from before the setting: side by side.
        let c = Config::from_json(r#"{"island": {"show_clock": false}}"#);
        assert_eq!((c.island.multi_activity, c.island.show_clock), (MultiActivity::Pair, false));
        for m in MultiActivity::ALL {
            let mut c = Config::default();
            c.island.multi_activity = m;
            assert_eq!(Config::from_json(&c.to_json()).island.multi_activity, m);
        }
        let c = Config::from_json(r#"{"island": {"multi_activity": "bubble"}}"#);
        assert_eq!(c.island.multi_activity, MultiActivity::Bubble);
        // An unknown value costs only this setting.
        let c = Config::from_json(r#"{"island": {"multi_activity": "stack", "show_clock": false}}"#);
        assert_eq!((c.island.multi_activity, c.island.show_clock), (MultiActivity::Pair, false));
        for m in MultiActivity::ALL {
            assert!(crate::i18n::has_key(m.key()), "{m:?}");
        }
    }

    #[test]
    fn the_menu_bar_switch_becomes_the_style() {
        let style = |island: &str| Config::from_json(&format!(r#"{{"version": 3, "island": {island}}}"#)).island.style;
        assert_eq!(style(r#"{"menu_bar_island": true}"#), IslandStyle::Notch);
        assert_eq!(style(r#"{"menu_bar_island": false}"#), IslandStyle::Auto);
        assert_eq!(style(r#"{}"#), IslandStyle::Auto);
        assert_eq!(style(r#"{"menu_bar_island": true, "style": "dynamic"}"#), IslandStyle::Dynamic);
        assert_eq!(Config::default().island.style, IslandStyle::Auto);
    }

    #[test]
    fn launch_at_login_turns_on_once_for_older_configs() {
        let old = Config::from_json(r#"{"version":2,"system":{"launch_at_login":false}}"#);
        assert!(old.system.launch_at_login, "the old default moves to the new one");
        let chosen = Config::from_json(r#"{"version":3,"system":{"launch_at_login":false}}"#);
        assert!(!chosen.system.launch_at_login, "a choice made since sticks");
    }
}
