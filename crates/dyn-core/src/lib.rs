//! Shared types for 22nd Dynamic.
//!
//! This crate is the contract between the feature crates (`dyn-media`,
//! `dyn-lyrics`, `dyn-mac-system`) and the AppKit front end in `app`.
//! Feature crates never touch AppKit; they produce [`Event`]s on a background
//! thread and push them through an [`EventSink`]. The app forwards each event
//! to the main thread.

pub mod activity;
pub mod agent;
pub mod awake;
pub mod calendar;
pub mod clock;
pub mod dev;
pub mod download;
pub mod focus;
pub mod hold;
pub mod hot;
pub mod hotkey;
pub mod input;
pub mod karaoke;
pub mod mixer;
pub mod meeting_link;
pub mod notice;
pub mod pair;
pub mod paths;
pub mod peek;
pub mod privacy;
pub mod quota;
pub mod rex;
pub mod rex_hosts;
pub mod rex_ports;
pub mod schedule;
pub mod status;
pub mod tint;
pub mod visualizer;
pub mod weather;

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Callback used by background workers to publish events.
/// Must be cheap and thread-safe; the app implementation hops to the main queue.
pub type EventSink = Arc<dyn Fn(Event) + Send + Sync + 'static>;

/// Everything a background worker can report.
#[derive(Debug, Clone)]
pub enum Event {
    /// Now-playing state changed (track, playback state, or artwork).
    /// `None` = nothing is playing / session ended.
    NowPlaying(Option<NowPlaying>),
    /// Lyrics resolved for a track. `None` lines = no lyrics found.
    Lyrics(LyricsUpdate),
    /// Battery / power source changed.
    Power(PowerState),
    /// Periodic CPU / RAM sample.
    Load(LoadSample),
    /// Camera or microphone started/stopped being used by any process.
    Privacy(PrivacyState),
    /// Default output device or its volume / mute changed.
    Audio(AudioState),
    /// A Bluetooth audio device (e.g. AirPods) connected or disconnected.
    Bluetooth(BluetoothEvent),
    /// Frontmost app entered / left fullscreen on the island's screen.
    Fullscreen(bool),
    /// A system HUD key was handled (volume, brightness, keyboard backlight, Caps / Num Lock).
    Hud(HudState),
    /// A removable device (USB) was plugged in or removed.
    Device(DeviceEvent),
    /// Audio spectrum of what is playing: five bands (bass .. treble), each 0.0..=1.0.
    /// Only sent while the visualizer backend is active, at most ~30 times a second.
    Spectrum([f32; 5]),
    /// Another app posted a notification (a Windows toast, or a browser tab's
    /// unread count went up). Windows only for now.
    Notification(Banner),
    /// A download in the Downloads folder started, grew, finished or was cancelled.
    Download(download::DownloadEvent),
    /// A short system alert: output device, mic mute, battery low / full, charger watts,
    /// online / offline ([`notice::SysNotice`]).
    Notice(notice::SysNotice),
    /// Keep Awake turned on / off (or its time ran out).
    KeepAwake(awake::KeepAwakeState),
    /// The global hotkey was pressed.
    Hotkey(hotkey::HotkeyAction),
    /// Fresh weather for the chosen city (`weather.enabled`; about every 30 minutes).
    Weather(weather::WeatherNow),
    /// The per-app mixer's apps (only while `media.per_app_volume` is on).
    Mixer(mixer::MixerState),
    /// Calendar access and the events around now (`calendar.enabled`; on a
    /// store change and at least every [`calendar::REFETCH_SECS`]).
    Calendar(calendar::CalendarUpdate),
    /// AI quota of one provider (`ai_quota.enabled`): Claude Code / Codex usage windows and
    /// their resets; empty windows clear it.
    Quota(quota::QuotaReading),
    /// Developer: Rex blocks running / waiting / done, a long command finished
    /// (`developer.*`).
    Dev(dev::DevEvent),
    /// An AI-agent hook or a script posted to the local IPC listener (`agents.enabled`).
    Agent(agent::AgentEvent),
    /// One process stayed over the CPU line or passed the memory line
    /// (`hot_process.*`; [`hot::HotWatch`] already debounced it).
    HotProcess(hot::HotAlert),
}

// ---------------------------------------------------------------- notifications

/// One notification to show as a banner.
#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
    /// Increases with every banner from one monitor (never 0).
    pub id: u64,
    /// Source app or brand (`"Instagram"`, `"Zalo"`, `"Google Chrome"`).
    pub app: String,
    /// First line (sender / tab title), sanitised and length-capped.
    pub title: String,
    /// Remaining lines joined with `" · "`; may be empty.
    pub body: String,
    /// Source app logo (PNG), when the system exposes one. Shared to avoid copies.
    pub icon: Option<Arc<Vec<u8>>>,
    /// Brand accent colour, `0xRRGGBB`.
    pub accent: u32,
    /// Short glyph for the badge when there is no icon (`"IG"`, `"f"`, `"!"`).
    pub badge: &'static str,
    /// Unread count for a browser-tab banner (`"(3) Instagram"`); 0 for toasts.
    pub unread: u32,
    /// What clicking the banner should bring to the front.
    pub target: BannerTarget,
    /// A one-time code found in the title / body (digits only), for a "Copy code" button.
    pub otp: Option<String>,
    /// A meeting's join link (the calendar's card): the button says "Join"
    /// and opens it, instead of "Copy code".
    pub join: Option<String>,
    /// The update card (`dyn_style::update`): the button says "Update"
    /// (instead of "Copy code" / "Join") and the host handles it.
    pub update: bool,
}

/// Where a banner came from, for bringing it to the front on click.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BannerTarget {
    /// Source top-level window (a Windows `HWND` as `isize`); 0 = unknown, find it by `hint`.
    pub window: isize,
    /// Text the source window or browser tab title contains (brand or app name).
    pub hint: String,
}

// ---------------------------------------------------------------- hud

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudKind {
    Volume,
    Brightness,
    KeyboardBacklight,
    /// Caps Lock toggled: `level` 1.0 = on, 0.0 = off.
    CapsLock,
    /// Num Lock toggled (Windows only): `level` 1.0 = on, 0.0 = off.
    NumLock,
}

impl HudKind {
    /// Caps / Num Lock: an on/off state rather than a level bar.
    pub fn is_lock_key(self) -> bool {
        matches!(self, HudKind::CapsLock | HudKind::NumLock)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudState {
    pub kind: HudKind,
    /// 0.0..=1.0 after the change (lock keys: 1.0 = on, 0.0 = off).
    pub level: f32,
    /// Volume only: output is muted.
    pub muted: bool,
}

/// A volume key press that cannot move the level: up at 100 %, down at 0 %. Windows would still
/// show its flyout for it, so a host replacing that flyout swallows the key and shows its own
/// HUD at the end instead. A muted output is never at an end: the key unmutes it.
pub fn volume_key_at_end(up: bool, level: f32, muted: bool) -> bool {
    const EDGE: f32 = 0.005;
    !muted && if up { level >= 1.0 - EDGE } else { level <= EDGE }
}

// ---------------------------------------------------------------- media

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Track duration in seconds (0 if unknown, e.g. live streams).
    pub duration: f64,
    /// Elapsed seconds at `timestamp`.
    pub elapsed: f64,
    /// Wall-clock moment `elapsed` was sampled.
    #[serde(skip, default = "SystemTime::now")]
    pub timestamp: SystemTime,
    /// 1.0 normal, 0.0 paused.
    pub playback_rate: f64,
    pub is_playing: bool,
    /// Bundle id of the source app (e.g. `com.spotify.client`, `com.google.Chrome`).
    pub bundle_id: String,
    /// Raw artwork bytes (JPEG/PNG). Shared to avoid copies.
    #[serde(skip)]
    pub artwork: Option<Arc<Vec<u8>>>,
    /// Stable id for artwork content, so the UI can skip re-decoding.
    pub artwork_id: Option<String>,
    /// Shuffle on / off; `None` = the player doesn't expose shuffle (the
    /// island hides its button).
    #[serde(default)]
    pub shuffle: Option<bool>,
    /// Repeat mode; `None` = the player doesn't expose repeat (button hidden).
    #[serde(default)]
    pub repeat: Option<RepeatMode>,
}

/// A player's repeat mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    /// Repeat the playlist / queue.
    All,
    /// Repeat the current track.
    One,
}

impl RepeatMode {
    /// The mode a tap on the repeat button moves to: Off → All → One → Off.
    pub fn next(self) -> RepeatMode {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }

    /// The repeat button is drawn "on" (tinted).
    pub fn is_on(self) -> bool {
        self != RepeatMode::Off
    }

    /// SF Symbol for the repeat button (`repeat.1` while repeating one track).
    pub fn symbol(self) -> &'static str {
        match self {
            RepeatMode::One => "repeat.1",
            RepeatMode::Off | RepeatMode::All => "repeat",
        }
    }
}

impl NowPlaying {
    /// Current position extrapolated from the last sample.
    pub fn position_now(&self) -> f64 {
        let dt = SystemTime::now()
            .duration_since(self.timestamp)
            .unwrap_or(Duration::ZERO)
            .as_secs_f64();
        let p = self.elapsed + dt * self.playback_rate;
        if self.duration > 0.0 {
            p.clamp(0.0, self.duration)
        } else {
            p.max(0.0)
        }
    }

    /// Identity of the track (ignores position / artwork).
    pub fn track_key(&self) -> String {
        format!("{}\u{1f}{}\u{1f}{}", self.artist, self.title, self.album)
    }
}

/// Commands the UI sends to the media controller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaCommand {
    TogglePlayPause,
    Play,
    Pause,
    Next,
    Previous,
    /// Seek to absolute position in seconds.
    Seek(f64),
    /// Turn shuffle on / off.
    SetShuffle(bool),
    /// Set the repeat mode.
    SetRepeat(RepeatMode),
}

// ---------------------------------------------------------------- lyrics

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LyricLine {
    /// Start time in seconds from track start.
    pub start: f64,
    pub text: String,
    /// Optional translation / romanization line (bilingual sources).
    pub translation: Option<String>,
    /// Per-word (or per-syllable) timings, sorted by `start`; empty when the
    /// source only has line timing. Concatenating the word texts and collapsing
    /// whitespace gives `text`; a word's text keeps its trailing space, if any.
    pub words: Vec<LyricWord>,
}

/// One timed word / syllable of a [`LyricLine`] (karaoke sources: NetEase YRC,
/// enhanced LRC `<mm:ss.xx>` tags, word-timed TTML).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LyricWord {
    /// Seconds from track start.
    pub start: f64,
    /// Seconds from track start; `>= start`.
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LyricsUpdate {
    /// `NowPlaying::track_key()` this result belongs to.
    pub track_key: String,
    /// Sorted by `start`. Empty = instrumental / not found.
    pub lines: Arc<Vec<LyricLine>>,
    /// Which provider answered (`"lrclib"`, `"netease"`, `"cache"`).
    pub source: &'static str,
}

/// Index of the active line for a playback position, honoring an offset (seconds,
/// positive = lyrics appear later).
pub fn active_line(lines: &[LyricLine], position: f64, offset: f64) -> Option<usize> {
    let t = position - offset;
    match lines.partition_point(|l| l.start <= t) {
        0 => None,
        n => Some(n - 1),
    }
}

// ---------------------------------------------------------------- system

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerState {
    pub has_battery: bool,
    /// 0..=100
    pub percent: u8,
    pub charging: bool,
    pub on_ac: bool,
    /// Minutes until empty / full, if the system reports it.
    pub minutes_remaining: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoadSample {
    /// 0.0..=1.0 across all cores.
    pub cpu: f32,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrivacyState {
    pub camera_in_use: bool,
    pub mic_in_use: bool,
    /// Who is capturing, when the platform says ([`privacy::tidy`]): empty
    /// = in use by someone unnamed (macOS never names the camera's user).
    pub camera_apps: Vec<String>,
    pub mic_apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
    pub kind: AudioDeviceKind,
    /// The connection as Apple's Sound settings names it ("HDMI",
    /// "DisplayPort"), when the kind alone does not say it.
    pub port: Option<&'static str>,
    /// Made by Apple (CoreAudio's manufacturer): a Bluetooth one is AirPods
    /// or Beats, whatever the user named it.
    pub apple: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioDeviceKind {
    BuiltInSpeaker,
    Headphones,
    Bluetooth,
    Display,
    Usb,
    AirPlay,
    #[default]
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioState {
    pub default_output: Option<u32>,
    pub outputs: Vec<AudioDevice>,
    /// 0.0..=1.0
    pub volume: f32,
    pub muted: bool,
}

impl AudioState {
    /// The default output is a Bluetooth device (AirPods, BT headphones / speakers).
    pub fn default_is_bluetooth(&self) -> bool {
        self.default_output
            .and_then(|id| self.outputs.iter().find(|d| d.id == id))
            .is_some_and(|d| d.kind == AudioDeviceKind::Bluetooth)
    }

    /// Rows of the output picker: the default output first, then the others
    /// by name (case-insensitive), so the current one is always in view.
    pub fn picker_rows(&self) -> Vec<OutputRow> {
        self.picker_rows_with(|_| None)
    }

    /// [`AudioState::picker_rows`] with each Bluetooth device's battery
    /// (percent) looked up by its name.
    pub fn picker_rows_with(&self, battery: impl Fn(&str) -> Option<u8>) -> Vec<OutputRow> {
        let mut rows: Vec<OutputRow> = self
            .outputs
            .iter()
            .map(|d| OutputRow {
                id: d.id,
                name: d.name.trim().to_owned(),
                symbol: d.symbol(),
                selected: self.default_output == Some(d.id),
                kind: d.kind,
                port: d.port,
                battery: if d.kind == AudioDeviceKind::Bluetooth { battery(d.name.trim()) } else { None },
            })
            .collect();
        rows.sort_by(|a, b| {
            b.selected
                .cmp(&a.selected)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        rows
    }
}

impl AudioDevice {
    /// SF Symbol for this device (picker rows, the output button): an
    /// Apple-made Bluetooth device is AirPods (or Beats) whatever its name.
    pub fn symbol(&self) -> &'static str {
        if self.apple && self.kind == AudioDeviceKind::Bluetooth {
            return "airpods";
        }
        self.kind.symbol(&self.name)
    }
}

/// Words in a Bluetooth device's name that say what it is (lowercase; the
/// name is matched with a trailing space).
const BT_SPEAKER_WORDS: [&str; 8] = ["speaker", "soundlink", "flip", "charge", "boom", "pulse", "homepod", "loa "];
const BT_HEADPHONE_WORDS: [&str; 12] =
    ["headphone", "headset", "earphone", "buds", "beats", "bose", "wh-", "wf-", "jabra", "qc", "tai nghe", "耳机"];

impl AudioDeviceKind {
    /// SF Symbol for a device of this kind called `name` (picker rows, the
    /// output button). A Bluetooth device's name says whether it is
    /// headphones or a speaker; one whose name does not is drawn as
    /// Bluetooth.
    pub fn symbol(self, name: &str) -> &'static str {
        let lower = format!("{} ", name.to_lowercase());
        let says = |words: &[&str]| words.iter().any(|w| lower.contains(w));
        match self {
            AudioDeviceKind::Bluetooth if lower.contains("airpods") => "airpods",
            AudioDeviceKind::Bluetooth if says(&BT_HEADPHONE_WORDS) => "headphones",
            AudioDeviceKind::Bluetooth if says(&BT_SPEAKER_WORDS) => "hifispeaker.fill",
            AudioDeviceKind::Bluetooth => "bluetooth",
            AudioDeviceKind::Headphones => "headphones",
            AudioDeviceKind::Display => "display",
            AudioDeviceKind::AirPlay => "airplayaudio",
            AudioDeviceKind::Usb => "cable.connector",
            AudioDeviceKind::BuiltInSpeaker | AudioDeviceKind::Other => "hifispeaker.fill",
        }
    }

    /// The i18n key of the picker row's type line ("Built-in", "Bluetooth"…),
    /// `None` for a device of no known kind (an aggregate, a virtual one).
    pub fn label_key(self) -> Option<&'static str> {
        Some(match self {
            AudioDeviceKind::BuiltInSpeaker => "island.output.builtin",
            AudioDeviceKind::Headphones => "island.output.headphones",
            AudioDeviceKind::Bluetooth => "island.output.bluetooth",
            AudioDeviceKind::Display => "island.output.display",
            AudioDeviceKind::Usb => "island.output.usb",
            AudioDeviceKind::AirPlay => "island.output.airplay",
            AudioDeviceKind::Other => return None,
        })
    }
}

/// One row of the output picker ([`AudioState::picker_rows`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OutputRow {
    /// [`AudioDevice::id`]: what selecting the row sets as the default output.
    pub id: u32,
    pub name: String,
    /// SF Symbol for the device ([`AudioDevice::symbol`]).
    pub symbol: &'static str,
    /// The current default output (its icon well is filled).
    pub selected: bool,
    pub kind: AudioDeviceKind,
    /// [`AudioDevice::port`].
    pub port: Option<&'static str>,
    /// A Bluetooth device's battery, percent, when it reports one.
    pub battery: Option<u8>,
}

impl OutputRow {
    /// The row's type line: the port or the kind's label (through `t`, the
    /// app's i18n lookup), then the battery: "HDMI", "Bluetooth · 82%".
    /// `None` when nothing is known.
    pub fn detail(&self, t: impl Fn(&'static str) -> String) -> Option<String> {
        let kind = self.port.map(str::to_owned).or_else(|| self.kind.label_key().map(&t));
        let battery = self.battery.map(|b| format!("{b}%"));
        match (kind, battery) {
            (Some(k), Some(b)) => Some(format!("{k} \u{00B7} {b}")),
            (k, b) => k.or(b),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BluetoothEvent {
    pub name: String,
    pub connected: bool,
    /// Battery percent if exposed (AirPods often expose left/right/case; we take the minimum).
    pub battery: Option<u8>,
    /// A live connect / disconnect to show. `false`: a device already
    /// connected at launch, reported only for its battery (no activity).
    pub announce: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Usb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEvent {
    /// Friendly name (e.g. "SanDisk Cruzer Blade", "USB Receiver").
    pub name: String,
    pub kind: DeviceKind,
    /// `true` = plugged in, `false` = removed.
    pub connected: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_keys_at_the_ends() {
        assert!(volume_key_at_end(true, 1.0, false));
        assert!(volume_key_at_end(true, 0.999_99, false), "float noise at 100 %");
        assert!(!volume_key_at_end(true, 0.98, false));
        assert!(volume_key_at_end(false, 0.0, false));
        assert!(!volume_key_at_end(false, 0.01, false), "1 % still steps down");
        assert!(!volume_key_at_end(true, 0.0, false) && !volume_key_at_end(false, 1.0, false));
        assert!(!volume_key_at_end(true, 1.0, true) && !volume_key_at_end(false, 0.0, true), "muted: the key unmutes");
    }

    fn l(start: f64) -> LyricLine {
        LyricLine { start, ..Default::default() }
    }

    #[test]
    fn active_line_picks_last_started() {
        let lines = vec![l(1.0), l(5.0), l(9.0)];
        assert_eq!(active_line(&lines, 0.5, 0.0), None);
        assert_eq!(active_line(&lines, 1.0, 0.0), Some(0));
        assert_eq!(active_line(&lines, 6.0, 0.0), Some(1));
        assert_eq!(active_line(&lines, 100.0, 0.0), Some(2));
        assert_eq!(active_line(&lines, 6.0, 2.0), Some(0));
    }

    #[test]
    fn repeat_cycles_off_all_one() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
        assert_eq!(RepeatMode::All.next(), RepeatMode::One);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
        assert!(!RepeatMode::Off.is_on());
        assert!(RepeatMode::All.is_on() && RepeatMode::One.is_on());
        assert_eq!(RepeatMode::One.symbol(), "repeat.1");
        assert_eq!(RepeatMode::All.symbol(), "repeat");
    }

    #[test]
    fn now_playing_without_shuffle_fields_deserializes_as_unsupported() {
        let json = r#"{"title":"t","artist":"a","album":"b","duration":1.0,"elapsed":0.0,
            "playback_rate":1.0,"is_playing":true,"bundle_id":"x","artwork_id":null}"#;
        let np: NowPlaying = serde_json::from_str(json).unwrap();
        assert_eq!((np.shuffle, np.repeat), (None, None));
    }

    fn dev(id: u32, name: &str, kind: AudioDeviceKind) -> AudioDevice {
        AudioDevice { id, name: name.into(), kind, ..Default::default() }
    }

    #[test]
    fn picker_rows_put_the_default_first_then_sort_by_name() {
        let a = AudioState {
            default_output: Some(3),
            outputs: vec![
                dev(1, "speakers (Realtek)", AudioDeviceKind::BuiltInSpeaker),
                dev(2, "AirPods Pro", AudioDeviceKind::Bluetooth),
                dev(3, "LG Monitor", AudioDeviceKind::Display),
                dev(4, " Headphones (USB) ", AudioDeviceKind::Headphones),
            ],
            volume: 0.5,
            muted: false,
        };
        let rows = a.picker_rows();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["LG Monitor", "AirPods Pro", "Headphones (USB)", "speakers (Realtek)"]);
        assert_eq!(rows.iter().filter(|r| r.selected).map(|r| r.id).collect::<Vec<_>>(), [3]);
        let symbols: Vec<&str> = rows.iter().map(|r| r.symbol).collect();
        assert_eq!(symbols, ["display", "airpods", "headphones", "hifispeaker.fill"]);
    }

    #[test]
    fn picker_rows_without_a_default_select_nothing() {
        let a = AudioState {
            default_output: None,
            outputs: vec![dev(9, "B", AudioDeviceKind::Usb), dev(8, "a", AudioDeviceKind::Other)],
            volume: 0.0,
            muted: false,
        };
        let rows = a.picker_rows();
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [8, 9]);
        assert!(rows.iter().all(|r| !r.selected));
    }

    #[test]
    fn bluetooth_names_say_headphones_or_speaker() {
        use AudioDeviceKind::*;
        assert_eq!(Bluetooth.symbol("JBL Flip 6"), "hifispeaker.fill");
        assert_eq!(Bluetooth.symbol("WH-1000XM5"), "headphones");
        assert_eq!(Bluetooth.symbol("Galaxy Buds2"), "headphones");
        assert_eq!(Bluetooth.symbol("Tien's AirPods Pro"), "airpods");
        assert_eq!(Bluetooth.symbol("Kitchen"), "bluetooth");
        assert_eq!(AirPlay.symbol("Living room"), "airplayaudio");
        assert_eq!(Display.symbol("LG HDR 4K"), "display");
        assert_eq!(Usb.symbol("Scarlett 2i2"), "cable.connector");
        // Renamed AirPods: Apple made them.
        let renamed = AudioDevice { name: "Tien Dat".into(), kind: Bluetooth, apple: true, ..Default::default() };
        assert_eq!(renamed.symbol(), "airpods");
        let mac = AudioDevice { name: "Speakers".into(), kind: BuiltInSpeaker, apple: true, ..Default::default() };
        assert_eq!(mac.symbol(), "hifispeaker.fill");
    }

    #[test]
    fn output_rows_carry_type_line_and_battery() {
        let a = AudioState {
            default_output: Some(1),
            outputs: vec![
                AudioDevice { id: 1, name: "AirPods".into(), kind: AudioDeviceKind::Bluetooth, apple: true, ..Default::default() },
                AudioDevice { id: 2, name: "Mi".into(), kind: AudioDeviceKind::Display, port: Some("HDMI"), ..Default::default() },
                dev(3, "Speakers", AudioDeviceKind::BuiltInSpeaker),
                dev(4, "Multi-Output Device", AudioDeviceKind::Other),
            ],
            volume: 0.5,
            muted: false,
        };
        // Only Bluetooth devices look their battery up.
        let rows = a.picker_rows_with(|n| Some(if n == "AirPods" { 82 } else { 50 }));
        let t = |k: &str| k.rsplit('.').next().unwrap().to_owned();
        let details: Vec<Option<String>> = rows.iter().map(|r| r.detail(t)).collect();
        assert_eq!(details[0].as_deref(), Some("bluetooth \u{00B7} 82%"));
        assert_eq!(details[1].as_deref(), Some("HDMI"));
        assert_eq!(details[2], None, "{:?}", rows[2]);
        assert_eq!(details[3].as_deref(), Some("builtin"));
        assert_eq!((rows[0].battery, rows[1].battery), (Some(82), None));
    }
}
