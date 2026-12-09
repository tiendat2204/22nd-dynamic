//! Shared types for 22nd Dynamic.
//!
//! This crate is the contract between the feature crates (`dyn-media`,
//! `dyn-lyrics`, `dyn-mac-system`) and the AppKit front end in `app`.
//! Feature crates never touch AppKit; they produce [`Event`]s on a background
//! thread and push them through an [`EventSink`]. The app forwards each event
//! to the main thread.

pub mod activity;
pub mod clock;
pub mod input;
pub mod paths;
pub mod status;
pub mod tint;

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
    /// A system HUD key was handled (volume, brightness, keyboard backlight).
    Hud(HudState),
}

// ---------------------------------------------------------------- hud

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudKind {
    Volume,
    Brightness,
    KeyboardBacklight,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudState {
    pub kind: HudKind,
    /// 0.0..=1.0 after the change.
    pub level: f32,
    /// Volume only: output is muted.
    pub muted: bool,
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

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    /// Start time in seconds from track start.
    pub start: f64,
    pub text: String,
    /// Optional translation / romanization line (bilingual sources).
    pub translation: Option<String>,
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

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PrivacyState {
    pub camera_in_use: bool,
    pub mic_in_use: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
    pub kind: AudioDeviceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioDeviceKind {
    BuiltInSpeaker,
    Headphones,
    Bluetooth,
    Display,
    Usb,
    AirPlay,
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
        let mut rows: Vec<OutputRow> = self
            .outputs
            .iter()
            .map(|d| OutputRow {
                id: d.id,
                name: d.name.trim().to_owned(),
                symbol: d.kind.symbol(&d.name),
                selected: self.default_output == Some(d.id),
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

impl AudioDeviceKind {
    /// SF Symbol for a device of this kind called `name` (picker rows, the
    /// output button).
    pub fn symbol(self, name: &str) -> &'static str {
        match self {
            AudioDeviceKind::Bluetooth if name.to_lowercase().contains("airpods") => "airpods",
            AudioDeviceKind::Headphones | AudioDeviceKind::Bluetooth => "headphones",
            AudioDeviceKind::Display => "tv",
            AudioDeviceKind::AirPlay => "airplayaudio",
            AudioDeviceKind::BuiltInSpeaker | AudioDeviceKind::Usb | AudioDeviceKind::Other => "hifispeaker.fill",
        }
    }
}

/// One row of the output picker ([`AudioState::picker_rows`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OutputRow {
    /// [`AudioDevice::id`]: what selecting the row sets as the default output.
    pub id: u32,
    pub name: String,
    /// SF Symbol for the device kind ([`AudioDeviceKind::symbol`]).
    pub symbol: &'static str,
    /// The current default output (checkmark).
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BluetoothEvent {
    pub name: String,
    pub connected: bool,
    /// Battery percent if exposed (AirPods often expose left/right/case; we take the minimum).
    pub battery: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(start: f64) -> LyricLine {
        LyricLine { start, text: String::new(), translation: None }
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
        AudioDevice { id, name: name.into(), kind }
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
        assert_eq!(symbols, ["tv", "airpods", "headphones", "hifispeaker.fill"]);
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
    fn bluetooth_speakers_read_as_headphones_like_dynamicrust() {
        assert_eq!(AudioDeviceKind::Bluetooth.symbol("JBL Flip"), "headphones");
        assert_eq!(AudioDeviceKind::AirPlay.symbol("Living room"), "airplayaudio");
    }
}
