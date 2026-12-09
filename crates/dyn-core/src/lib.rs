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
}

#[derive(Debug, Clone, PartialEq)]
pub struct BluetoothEvent {
    pub name: String,
    pub connected: bool,
    /// Battery percent if exposed (AirPods often expose left/right/case; we take the minimum).
    pub battery: Option<u8>,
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
}
