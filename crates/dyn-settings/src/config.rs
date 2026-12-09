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
pub const CONFIG_VERSION: u32 = 2;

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
    /// Overall size multiplier of the island.
    pub scale: f64,
    pub show_clock: bool,
    pub show_battery: bool,
    pub show_cpu_ram: bool,
    /// Camera / microphone in-use dots.
    pub privacy_dots: bool,
    pub fullscreen_autohide: bool,
    /// Hide the island from screenshots / screen sharing (`sharingType = none`).
    pub ghost_mode: bool,
    /// Slide the floating pill off the top edge until the pointer touches it (no-notch displays).
    pub auto_hide_top_edge: bool,
    /// Draw a simulated notch on displays without one (development aid).
    pub fake_notch: bool,
}

impl Default for Island {
    fn default() -> Self {
        Island {
            hover_open: true,
            hover_delay_ms: 90,
            scale: 1.0,
            show_clock: true,
            show_battery: true,
            show_cpu_ram: false,
            privacy_dots: true,
            fullscreen_autohide: true,
            ghost_mode: false,
            auto_hide_top_edge: false,
            fake_notch: false,
        }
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
    /// Extra offset per track, keyed by [`track_key`].
    pub per_track_offsets: BTreeMap<String, f64>,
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
        }
    }
}

impl Lyrics {
    pub const OFFSET_RANGE: (f64, f64) = (-5.0, 5.0);
    pub const DEFAULT_BLUETOOTH_OFFSET_S: f64 = 0.22;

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
}

impl Default for Media {
    fn default() -> Self {
        Media { web_browsing_mode: true }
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
    pub charging_activity: bool,
    pub bluetooth_activity: bool,
    pub launch_at_login: bool,
    pub language: Language,
}

impl Default for System {
    fn default() -> Self {
        System {
            replace_system_hud: true,
            charging_activity: true,
            bluetooth_activity: true,
            launch_at_login: false,
            language: Language::En,
        }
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
    pub const HOVER_DELAY_MAX_MS: u32 = 600;
    pub const SCALE_RANGE: (f64, f64) = (0.85, 1.25);
    pub const SPEED_RANGE: (f64, f64) = (0.3, 2.5);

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
fn migrate(c: &mut Config, from_version: u32) {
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
fn lenient<T: Serialize + DeserializeOwned + Clone>(default: &T, input: &Value) -> T {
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
    fn defaults_are_sane() {
        let c = Config::default();
        assert_eq!(c.version, CONFIG_VERSION);
        assert_eq!(c.glass.preset, GlassPreset::Liquid);
        assert_eq!(c.glass.dim, GlassPreset::Liquid.default_dim());
        assert!(c.glass.rim_light && c.glass.glint && c.glass.shadow);
        assert_eq!(c.accent, Accent::Blue);
        assert!(c.island.hover_open);
        assert!(c.island.hover_delay_ms <= Config::HOVER_DELAY_MAX_MS);
        assert_eq!(c.island.scale, 1.0);
        assert!(!c.island.fake_notch && !c.island.ghost_mode);
        assert!(c.lyrics.enabled);
        assert_eq!(c.lyrics.pill_lines, 1);
        assert_eq!(c.lyrics.pill_width, PillWidth::Auto);
        assert_eq!(c.lyrics.transition, Transition::Fade);
        assert!(c.media.web_browsing_mode);
        assert_eq!(c.system.language, Language::En);
        assert!(!c.system.launch_at_login);
        // Defaults are already within range.
        let mut d = c.clone();
        d.clamp();
        assert_eq!(c, d);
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
        assert_eq!(c.version, 2);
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
}
