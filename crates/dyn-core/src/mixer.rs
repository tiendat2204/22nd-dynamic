//! Per-app volume mixer (`Event::Mixer`): the apps that play audio, each with
//! its own level and mute, and the pure rules both apps share — level and gain
//! mapping, rolling helper processes up to their app, ordering by last
//! activity, and diffing two session lists.
//!
//! Backends: macOS `dyn_mac_system::mixer` (Core Audio process taps, 14.4+),
//! Windows `dyn_win_system` (`IAudioSessionManager2` sessions). The rules for
//! which app gets a tap (only one moved off 100 % or muted) and the helper
//! roll-up are ported from Atoll's `PerAppVolumeManager.swift`
//! (Ebullioscopic/Atoll, GPL-3.0).

use std::collections::HashMap;

/// One app in the mixer.
#[derive(Debug, Clone, PartialEq)]
pub struct MixerApp {
    /// Stable key: macOS the app's bundle id (helpers rolled up), Windows the
    /// executable's file name, lower-case (every session of the process).
    pub key: String,
    /// What the row shows (the app's localized name / the session's display
    /// name / the executable's name).
    pub name: String,
    /// One process of the app (icon lookup on macOS; 0 = unknown).
    pub pid: u32,
    /// Windows: the executable's path (its icon); macOS: `None`.
    pub path: Option<String>,
    /// 0.0..=1.0 (the slider: Windows' session volume, macOS before the taper).
    pub level: f32,
    pub muted: bool,
    /// Sending audio right now.
    pub playing: bool,
}

/// Everything the mixer reports.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MixerState {
    /// In row order ([`Recency::order`]).
    pub apps: Vec<MixerApp>,
    /// macOS: a tap was refused — the audio-capture permission is missing, so
    /// the sliders have no effect (the sheet says so).
    pub blocked: bool,
}

/// A level clamped to 0..=1 (NaN = full).
pub fn clamp_level(level: f32) -> f32 {
    if level.is_nan() {
        1.0
    } else {
        level.clamp(0.0, 1.0)
    }
}

/// The slider level for a pointer at `fraction` of the track, in whole
/// percent steps.
pub fn level_from_fraction(fraction: f32) -> f32 {
    (clamp_level(fraction) * 100.0).round() / 100.0
}

/// The level as a whole percent (the row's accessibility value).
pub fn percent(level: f32) -> u8 {
    (clamp_level(level) * 100.0).round() as u8
}

/// The level that sounds: muting wins over the slider (a muted app stays
/// silent when its level changes).
pub fn effective_level(level: f32, muted: bool) -> f32 {
    if muted {
        0.0
    } else {
        clamp_level(level)
    }
}

/// macOS: whether the app needs a tap at all. An app at full volume and
/// unmuted keeps its own path to the device (nothing of ours in it).
pub fn needs_tap(level: f32, muted: bool) -> bool {
    muted || clamp_level(level) < 1.0
}

/// macOS: the linear amplitude the tap multiplies samples by for a slider
/// `level`. Squared, so the slider's middle sounds like the middle (≈ −12 dB
/// at 50 %), as a volume slider does; Windows' session volume is already a
/// slider scalar and is used as is.
pub fn tap_amplitude(level: f32, muted: bool) -> f32 {
    let l = effective_level(level, muted);
    l * l
}

/// macOS: rolls a helper process's bundle id up to the running app the user
/// recognises (`com.google.Chrome.helper` → `com.google.Chrome`): the longest
/// running ancestor wins; unknown ids stay as they are.
pub fn canonical_bundle_id(id: &str, running: impl Fn(&str) -> bool) -> String {
    if running(id) {
        return id.to_owned();
    }
    let mut parts: Vec<&str> = id.split('.').collect();
    while parts.len() > 1 {
        parts.pop();
        let candidate = parts.join(".");
        if running(&candidate) {
            return candidate;
        }
    }
    id.to_owned()
}

/// Last-resort name for an app with no localized name: the id's last
/// component (`com.spotify.client` → `client`), or a file name without its
/// extension (`Discord.exe` → `Discord`).
pub fn fallback_name(key: &str) -> String {
    let file = key.rsplit(['\\', '/']).next().unwrap_or(key);
    if let Some(stem) = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")) {
        return stem.to_owned();
    }
    file.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or(file).to_owned()
}

/// Remembers when each app last played, to order the rows: playing apps
/// first, then the most recently heard, then by name.
#[derive(Debug, Default, Clone)]
pub struct Recency {
    last: HashMap<String, u64>,
}

impl Recency {
    /// Note which apps play at `now` (any monotonic clock, e.g. ms since
    /// start) and sort `apps` into row order.
    pub fn order(&mut self, apps: &mut [MixerApp], now: u64) {
        for a in apps.iter().filter(|a| a.playing) {
            self.last.insert(a.key.clone(), now);
        }
        // Apps that left keep their time for a while: a helper process that
        // comes back keeps its place. Forget the long-gone ones.
        if self.last.len() > 64 {
            let keep: std::collections::HashSet<&str> = apps.iter().map(|a| a.key.as_str()).collect();
            self.last.retain(|k, _| keep.contains(k.as_str()));
        }
        let last = &self.last;
        apps.sort_by(|a, b| {
            b.playing
                .cmp(&a.playing)
                .then_with(|| last.get(&b.key).cmp(&last.get(&a.key)))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.key.cmp(&b.key))
        });
    }
}

/// What changed between two session lists (by key).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MixerDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Same key, different name / level / mute / playing / process.
    pub changed: Vec<String>,
}

impl MixerDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// Keys added, removed and changed going from `old` to `new` (order ignored).
pub fn diff(old: &[MixerApp], new: &[MixerApp]) -> MixerDiff {
    let before: HashMap<&str, &MixerApp> = old.iter().map(|a| (a.key.as_str(), a)).collect();
    let after: HashMap<&str, &MixerApp> = new.iter().map(|a| (a.key.as_str(), a)).collect();
    let mut d = MixerDiff::default();
    for a in new {
        match before.get(a.key.as_str()) {
            None => d.added.push(a.key.clone()),
            Some(b) if *b != a => d.changed.push(a.key.clone()),
            Some(_) => {}
        }
    }
    d.removed = old.iter().filter(|a| !after.contains_key(a.key.as_str())).map(|a| a.key.clone()).collect();
    d
}

/// macOS: the levels the user set, by app key (in memory only: every app is
/// back at 100 % after a restart, so a crash can never leave one quiet).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Levels {
    map: HashMap<String, (f32, bool)>,
}

impl Levels {
    /// (level, muted) of `key`; untouched apps are at (1.0, false).
    pub fn get(&self, key: &str) -> (f32, bool) {
        self.map.get(key).copied().unwrap_or((1.0, false))
    }

    pub fn set_level(&mut self, key: &str, level: f32) {
        let muted = self.get(key).1;
        self.put(key, clamp_level(level), muted);
    }

    pub fn set_muted(&mut self, key: &str, muted: bool) {
        let level = self.get(key).0;
        self.put(key, level, muted);
    }

    /// Whether `key` needs a tap ([`needs_tap`]).
    pub fn adjusted(&self, key: &str) -> bool {
        let (l, m) = self.get(key);
        needs_tap(l, m)
    }

    /// Fill each app's level / mute from the store.
    pub fn apply(&self, apps: &mut [MixerApp]) {
        for a in apps {
            (a.level, a.muted) = self.get(&a.key);
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    fn put(&mut self, key: &str, level: f32, muted: bool) {
        if needs_tap(level, muted) {
            self.map.insert(key.to_owned(), (level, muted));
        } else {
            self.map.remove(key);
        }
    }
}

/// An island action for the mixer, parsed from its string form
/// (`mixer-level:<level>:<key>`, `mixer-mute:<0|1>:<key>`); the key goes last
/// because it may hold `:`.
#[derive(Debug, Clone, PartialEq)]
pub enum MixerAction {
    Level { key: String, level: f32 },
    Mute { key: String, muted: bool },
}

impl MixerAction {
    pub fn parse(s: &str) -> Option<MixerAction> {
        if let Some(rest) = s.strip_prefix("mixer-level:") {
            let (level, key) = rest.split_once(':')?;
            let level = level.parse::<f32>().ok().filter(|l| l.is_finite())?;
            return (!key.is_empty()).then(|| MixerAction::Level { key: key.to_owned(), level: clamp_level(level) });
        }
        let rest = s.strip_prefix("mixer-mute:")?;
        let (m, key) = rest.split_once(':')?;
        let muted = match m {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        (!key.is_empty()).then(|| MixerAction::Mute { key: key.to_owned(), muted })
    }

    /// The string form [`MixerAction::parse`] reads.
    pub fn encode(&self) -> String {
        match self {
            MixerAction::Level { key, level } => format!("mixer-level:{:.2}:{key}", clamp_level(*level)),
            MixerAction::Mute { key, muted } => format!("mixer-mute:{}:{key}", u8::from(*muted)),
        }
    }
}

/// Fake apps for the `--demo-mixer` screenshots (no audio is touched): the
/// keys are real bundle ids so macOS finds their icons when installed.
#[doc(hidden)]
pub fn demo() -> MixerState {
    let app = |key: &str, name: &str, level: f32, muted: bool, playing: bool| MixerApp {
        key: key.into(),
        name: name.into(),
        pid: 0,
        path: None,
        level,
        muted,
        playing,
    };
    MixerState {
        apps: vec![
            app("com.spotify.client", "Spotify", 0.8, false, true),
            app("com.apple.Safari", "Safari", 0.45, false, true),
            app("com.hnc.Discord", "Discord", 1.0, true, false),
            app("com.apple.Music", "Music", 1.0, false, false),
        ],
        blocked: false,
    }
}

/// The output listed beside [`demo`] (the picker needs one to open).
#[doc(hidden)]
pub fn demo_outputs() -> Vec<crate::OutputRow> {
    vec![crate::OutputRow { id: 1, name: "Speakers".into(), symbol: "hifispeaker.fill", selected: true }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str, name: &str, playing: bool) -> MixerApp {
        MixerApp { key: key.into(), name: name.into(), pid: 1, path: None, level: 1.0, muted: false, playing }
    }

    #[test]
    fn levels_clamp_and_snap_to_percent() {
        assert_eq!(clamp_level(f32::NAN), 1.0);
        assert_eq!(clamp_level(-0.2), 0.0);
        assert_eq!(clamp_level(1.7), 1.0);
        assert_eq!(level_from_fraction(0.4249), 0.42);
        assert_eq!(level_from_fraction(2.0), 1.0);
        assert_eq!(percent(0.666), 67);
    }

    #[test]
    fn mute_wins_and_taper_is_squared() {
        assert_eq!(effective_level(0.8, true), 0.0);
        assert_eq!(effective_level(0.8, false), 0.8);
        assert_eq!(tap_amplitude(0.5, false), 0.25);
        assert_eq!(tap_amplitude(1.0, false), 1.0);
        assert_eq!(tap_amplitude(1.0, true), 0.0);
        // ≈ −12 dB at the middle.
        let db = 20.0 * tap_amplitude(0.5, false).log10();
        assert!((db + 12.04).abs() < 0.1);
    }

    #[test]
    fn only_adjusted_apps_need_a_tap() {
        assert!(!needs_tap(1.0, false));
        assert!(needs_tap(0.99, false));
        assert!(needs_tap(1.0, true));
    }

    #[test]
    fn helpers_roll_up_to_the_running_app() {
        let running = |id: &str| ["com.google.Chrome", "com.google", "com.spotify.client"].contains(&id);
        assert_eq!(canonical_bundle_id("com.google.Chrome.helper", running), "com.google.Chrome");
        assert_eq!(canonical_bundle_id("com.google.Chrome.helper.Renderer", running), "com.google.Chrome");
        assert_eq!(canonical_bundle_id("com.spotify.client", running), "com.spotify.client");
        assert_eq!(canonical_bundle_id("org.unknown.thing", running), "org.unknown.thing");
    }

    #[test]
    fn fallback_names() {
        assert_eq!(fallback_name("com.spotify.client"), "client");
        assert_eq!(fallback_name("Discord.exe"), "Discord");
        assert_eq!(fallback_name(r"C:\Apps\vlc.exe"), "vlc");
        assert_eq!(fallback_name("plain"), "plain");
    }

    #[test]
    fn order_is_playing_then_last_heard_then_name() {
        let mut r = Recency::default();
        let mut apps = vec![app("b", "Beta", false), app("a", "alpha", false), app("c", "Gamma", true)];
        r.order(&mut apps, 10);
        assert_eq!(apps.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
        // Beta plays at 20, then stops: it now ranks above alpha (never heard)
        // and above Gamma (heard at 10, silent too).
        apps.iter_mut().for_each(|a| a.playing = a.key == "b");
        r.order(&mut apps, 20);
        apps.iter_mut().for_each(|a| a.playing = false);
        r.order(&mut apps, 30);
        assert_eq!(apps.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), ["b", "c", "a"]);
    }

    #[test]
    fn diff_reports_added_removed_changed() {
        let old = vec![app("a", "A", true), app("b", "B", false)];
        let mut new = vec![app("b", "B", true), app("c", "C", false)];
        let d = diff(&old, &new);
        assert_eq!(d.added, ["c"]);
        assert_eq!(d.removed, ["a"]);
        assert_eq!(d.changed, ["b"]);
        new[0].playing = false;
        new.remove(1);
        new.push(app("a", "A", true));
        new.reverse();
        assert!(diff(&old, &new).is_empty(), "order alone is no change");
    }

    #[test]
    fn levels_store_only_adjusted_apps() {
        let mut l = Levels::default();
        assert_eq!(l.get("x"), (1.0, false));
        l.set_level("x", 0.3);
        assert!(l.adjusted("x"));
        l.set_muted("x", true);
        assert_eq!(l.get("x"), (0.3, true));
        l.set_muted("x", false);
        l.set_level("x", 1.0);
        assert!(!l.adjusted("x"));
        assert_eq!(l, Levels::default(), "back at 100 % unmuted is forgotten");
        let mut apps = vec![app("y", "Y", true)];
        l.set_level("y", 0.5);
        l.apply(&mut apps);
        assert_eq!((apps[0].level, apps[0].muted), (0.5, false));
    }

    #[test]
    fn actions_round_trip_keys_with_colons() {
        let a = MixerAction::Level { key: "C:\\x.exe".into(), level: 0.42 };
        assert_eq!(MixerAction::parse(&a.encode()), Some(a));
        let m = MixerAction::Mute { key: "com.spotify.client".into(), muted: true };
        assert_eq!(m.encode(), "mixer-mute:1:com.spotify.client");
        assert_eq!(MixerAction::parse(&m.encode()), Some(m));
        assert_eq!(MixerAction::parse("mixer-level:2:k"), Some(MixerAction::Level { key: "k".into(), level: 1.0 }));
        assert_eq!(MixerAction::parse("mixer-level:nan:k"), None);
        assert_eq!(MixerAction::parse("mixer-mute:2:k"), None);
        assert_eq!(MixerAction::parse("mixer-mute:1:"), None);
        assert_eq!(MixerAction::parse("output:3"), None);
    }
}
