//! Camera / microphone in use: who is using them, the sentence that says so
//! ("Zoom is using the microphone"), and when the island names the app on
//! its own (a short cue when capture starts or another app joins).
//!
//! The platform monitors fill [`crate::PrivacyState`]: macOS names the apps
//! capturing audio from Core Audio's process objects (macOS 14+), never the
//! camera's (no public API); Windows names both from the ConsentStore keys
//! ([`app_from_consent_key`]).

use crate::PrivacyState;
use std::collections::HashMap;

/// The two privacy devices, in Apple's privacy colours (orange = mic,
/// green = camera).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Device {
    Mic,
    Camera,
}

impl Device {
    /// The glyph (SF Symbol name; Phosphor on both apps).
    pub fn symbol(self) -> &'static str {
        match self {
            Device::Mic => "mic.fill",
            Device::Camera => "video.fill",
        }
    }

    /// The i18n keys: (one app, several apps, no name known).
    pub fn keys(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Device::Mic => ("privacy.mic.one", "privacy.mic.many", "privacy.mic.unnamed"),
            Device::Camera => ("privacy.camera.one", "privacy.camera.many", "privacy.camera.unnamed"),
        }
    }
}

/// At most this many names in a sentence.
pub const MAX_NAMES: usize = 3;

/// Sorted, de-duplicated, non-empty display names, at most [`MAX_NAMES`].
pub fn tidy(mut names: Vec<String>) -> Vec<String> {
    for n in &mut names {
        *n = n.trim().to_string();
    }
    names.retain(|n| !n.is_empty());
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names.truncate(MAX_NAMES);
    names
}

/// "Zoom is using the microphone", "Zoom, Slack are using the camera", or
/// "Microphone in use" without a name. `t` looks a key up; `{app}` is
/// replaced.
pub fn sentence(device: Device, apps: &[String], t: impl Fn(&'static str) -> String) -> String {
    let (one, many, unnamed) = device.keys();
    match apps {
        [] => t(unnamed),
        [a] => t(one).replace("{app}", a),
        more => t(many).replace("{app}", &more.join(", ")),
    }
}

/// The tooltip / VoiceOver line for the dots: one sentence per device in
/// use, camera first; empty when neither is.
pub fn summary(s: &PrivacyState, t: impl Fn(&'static str) -> String) -> String {
    let mut parts = Vec::new();
    if s.camera_in_use {
        parts.push(sentence(Device::Camera, &s.camera_apps, &t));
    }
    if s.mic_in_use {
        parts.push(sentence(Device::Mic, &s.mic_apps, &t));
    }
    parts.join(". ")
}

/// A ConsentStore app key as a name: a packaged app's family name
/// (`Microsoft.WindowsCamera_8wekyb3d8bbwe` → `WindowsCamera`), or a
/// `NonPackaged` exe path with `#` for `\` (`C:#Program Files#Zoom#bin#Zoom.exe`
/// → `Zoom`).
pub fn app_from_consent_key(key: &str) -> String {
    if key.contains('#') {
        let file = key.rsplit('#').next().unwrap_or(key);
        let stem = file.rsplit_once('.').map_or(file, |(s, ext)| if ext.eq_ignore_ascii_case("exe") { s } else { file });
        return stem.to_string();
    }
    let family = key.split('_').next().unwrap_or(key);
    family.rsplit('.').next().unwrap_or(family).to_string()
}

/// Seconds the same (device, app) cue is not repeated.
pub const CUE_REPEAT_SECS: u64 = 60;

/// One cue: name who just started using a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub device: Device,
    /// `None`: in use, nobody named.
    pub app: Option<String>,
}

/// Decides the cues from successive states: the device turning on, or a
/// new app on a device already on. The first state is the baseline (a call
/// already running at launch says nothing); a (device, app) cue does not
/// repeat within [`CUE_REPEAT_SECS`] (a call toggling the mic).
#[derive(Debug, Default)]
pub struct CueGate {
    last: Option<PrivacyState>,
    shown: HashMap<(Device, Option<String>), u64>,
}

impl CueGate {
    pub fn observe(&mut self, now: u64, s: &PrivacyState) -> Vec<Cue> {
        let prev = self.last.replace(s.clone());
        let Some(prev) = prev else { return Vec::new() };
        let mut out = Vec::new();
        for (device, on, was_on, apps, was_apps) in [
            (Device::Camera, s.camera_in_use, prev.camera_in_use, &s.camera_apps, &prev.camera_apps),
            (Device::Mic, s.mic_in_use, prev.mic_in_use, &s.mic_apps, &prev.mic_apps),
        ] {
            if !on {
                continue;
            }
            let fresh: Vec<Option<String>> = if apps.is_empty() {
                if was_on { Vec::new() } else { vec![None] }
            } else {
                apps.iter().filter(|a| !was_on || !was_apps.contains(a)).cloned().map(Some).collect()
            };
            for app in fresh {
                let key = (device, app.clone());
                if self.shown.get(&key).is_some_and(|&at| now.saturating_sub(at) < CUE_REPEAT_SECS) {
                    continue;
                }
                self.shown.insert(key, now);
                out.push(Cue { device, app });
            }
        }
        self.shown.retain(|_, at| now.saturating_sub(*at) < CUE_REPEAT_SECS);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en(k: &str) -> String {
        match k {
            "privacy.mic.one" => "{app} is using the microphone",
            "privacy.mic.many" => "{app} are using the microphone",
            "privacy.mic.unnamed" => "Microphone in use",
            "privacy.camera.one" => "{app} is using the camera",
            "privacy.camera.many" => "{app} are using the camera",
            "privacy.camera.unnamed" => "Camera in use",
            _ => k,
        }
        .to_string()
    }

    fn st(cam: bool, mic: bool, cam_apps: &[&str], mic_apps: &[&str]) -> PrivacyState {
        PrivacyState {
            camera_in_use: cam,
            mic_in_use: mic,
            camera_apps: cam_apps.iter().map(|s| s.to_string()).collect(),
            mic_apps: mic_apps.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn sentences() {
        assert_eq!(sentence(Device::Mic, &["Zoom".into()], en), "Zoom is using the microphone");
        assert_eq!(sentence(Device::Camera, &["FaceTime".into(), "Zoom".into()], en), "FaceTime, Zoom are using the camera");
        assert_eq!(sentence(Device::Mic, &[], en), "Microphone in use");
        assert_eq!(summary(&st(true, true, &[], &["Zoom"]), en), "Camera in use. Zoom is using the microphone");
        assert_eq!(summary(&st(false, false, &[], &[]), en), "");
    }

    #[test]
    fn tidy_names() {
        let v = tidy(vec![" zoom ".into(), "Slack".into(), "Zoom".into(), "".into(), "Arc".into(), "Teams".into()]);
        assert_eq!(v, ["Arc", "Slack", "Teams"]);
    }

    #[test]
    fn consent_keys() {
        assert_eq!(app_from_consent_key("C:#Program Files#Zoom#bin#Zoom.exe"), "Zoom");
        assert_eq!(app_from_consent_key("C:#Users#me#AppData#Local#Discord#app-1.0#Discord.EXE"), "Discord");
        assert_eq!(app_from_consent_key("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "WindowsCamera");
        assert_eq!(app_from_consent_key("MSTeams_8wekyb3d8bbwe"), "MSTeams");
    }

    #[test]
    fn cues_on_start_and_new_apps_only() {
        let mut g = CueGate::default();
        // Baseline: already in use at launch.
        assert!(g.observe(0, &st(false, true, &[], &["Zoom"])).is_empty());
        assert!(g.observe(1, &st(false, false, &[], &[])).is_empty());
        // Mic starts, no name: one unnamed cue.
        assert_eq!(g.observe(2, &st(false, true, &[], &[])), vec![Cue { device: Device::Mic, app: None }]);
        // The name arrives later: named cue.
        assert_eq!(g.observe(3, &st(false, true, &[], &["Zoom"])), vec![Cue { device: Device::Mic, app: Some("Zoom".into()) }]);
        // Same state: nothing. Another app joins: only it.
        assert!(g.observe(4, &st(false, true, &[], &["Zoom"])).is_empty());
        assert_eq!(
            g.observe(5, &st(true, true, &[], &["Slack", "Zoom"])),
            vec![Cue { device: Device::Camera, app: None }, Cue { device: Device::Mic, app: Some("Slack".into()) }]
        );
    }

    #[test]
    fn cues_do_not_repeat_within_a_minute() {
        let mut g = CueGate::default();
        g.observe(0, &PrivacyState::default());
        assert_eq!(g.observe(1, &st(false, true, &[], &["Zoom"])).len(), 1);
        g.observe(2, &PrivacyState::default());
        assert!(g.observe(30, &st(false, true, &[], &["Zoom"])).is_empty());
        g.observe(31, &PrivacyState::default());
        assert_eq!(g.observe(100, &st(false, true, &[], &["Zoom"])).len(), 1);
    }
}
