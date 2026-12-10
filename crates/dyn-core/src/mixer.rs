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

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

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
    /// macOS: the level / mute the user set that does not sound yet (no tap:
    /// the audio-capture permission is missing). `level` / `muted` then say
    /// what plays (100 %, unmuted) and the row shows this as a hint; never a
    /// mute that is not applied. `None` on Windows.
    pub pending: Option<(f32, bool)>,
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

/// macOS: the levels the user set, by app key. Seeded at start from the
/// saved list ([`SavedLevel`], [`Levels::merge_saved`]); a crash can never
/// leave an app quiet (taps are private and die with the process).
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

    /// Merge the saved list in: an app the store already holds keeps its live
    /// value (it was adjusted since); the others take their saved one.
    /// Entries back at 100 % unmuted carry nothing and are skipped.
    pub fn merge_saved(&mut self, saved: &[SavedLevel]) {
        for s in saved {
            if !self.map.contains_key(&s.key) && !s.key.is_empty() {
                self.put(&s.key, clamp_level(s.level), s.muted);
            }
        }
    }

    fn put(&mut self, key: &str, level: f32, muted: bool) {
        if needs_tap(level, muted) {
            self.map.insert(key.to_owned(), (level, muted));
        } else {
            self.map.remove(key);
        }
    }
}

/// macOS: whether an app with an audio process gets a row — it plays, it was
/// heard this session, or the user adjusted it (saved levels included), so a
/// turned-down app stays listed while it runs, silent or not, and can be
/// brought back to 100 %.
pub fn listed(playing: bool, heard: bool, adjusted: bool) -> bool {
    playing || heard || adjusted
}

/// macOS: seconds of slider / mute quiet before the saved levels are written
/// (a drag sends a level per step; the config file is written once).
pub const SAVE_IDLE_S: f64 = 1.0;

/// How many apps' levels are remembered ([`remember`]); the least recently
/// adjusted goes first.
pub const SAVED_MAX: usize = 50;

/// macOS: one app's level kept across restarts (config `media.app_levels`,
/// oldest adjustment first). Only apps off 100 % or muted are kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLevel {
    /// The canonical bundle id (helpers rolled up), as [`MixerApp::key`].
    pub key: String,
    pub level: f32,
    #[serde(default)]
    pub muted: bool,
}

/// The saved (level, muted) of `key`, or (1.0, false).
pub fn saved_of(saved: &[SavedLevel], key: &str) -> (f32, bool) {
    saved.iter().rev().find(|s| s.key == key).map_or((1.0, false), |s| (s.level, s.muted))
}

/// Note an adjustment in the saved list: `key` moves to the end (most recent),
/// is removed when back at 100 % unmuted, and the oldest entries go past
/// [`SAVED_MAX`].
///
/// `live`: apps that run turned down right now ([`live_keys`]). Their entries
/// are never evicted (a relaunch would bring the app back at 100 % without a
/// word); past the cap the oldest other entry goes, and when every entry is
/// live the list stays over the cap until one is not.
pub fn remember(saved: &mut Vec<SavedLevel>, key: &str, level: f32, muted: bool, live: impl Fn(&str) -> bool) {
    saved.retain(|s| s.key != key);
    let level = clamp_level(level);
    if !key.is_empty() && needs_tap(level, muted) {
        saved.push(SavedLevel { key: key.to_owned(), level, muted });
    }
    while saved.len() > SAVED_MAX {
        let Some(i) = saved.iter().position(|s| s.key != key && !live(&s.key)) else { break };
        saved.remove(i);
    }
}

/// The apps that run turned down or muted right now, applied or pending:
/// their saved entries must not be evicted ([`remember`]).
pub fn live_keys(state: &MixerState) -> HashSet<String> {
    state.apps.iter().filter(|a| needs_tap(a.level, a.muted) || a.pending.is_some()).map(|a| a.key.clone()).collect()
}

/// Clean a list read from disk: drop empty keys and entries at 100 %
/// unmuted, clamp levels (NaN = full), keep the last of duplicate keys, cap at
/// [`SAVED_MAX`] (the newest stay).
pub fn normalize_saved(saved: &mut Vec<SavedLevel>) {
    // Only the newest can stay: a hand-edited huge list costs O(cap²), not O(n²).
    let over = saved.len().saturating_sub(SAVED_MAX);
    let raw: Vec<SavedLevel> = saved.drain(..).skip(over).collect();
    for s in raw {
        remember(saved, &s.key, s.level, s.muted, |_| false);
    }
}

/// At or below this level a saved app counts as "quiet" for the cue
/// ([`QuietCues`]).
pub const QUIET_CUE_LEVEL: f32 = 0.10;

/// Whether a level is muted or at most [`QUIET_CUE_LEVEL`].
pub fn quiet(level: f32, muted: bool) -> bool {
    muted || clamp_level(level) <= QUIET_CUE_LEVEL + 1e-4
}

/// macOS: the forgotten-mute cue. When an app whose muted / quiet level came
/// back from the saved list starts playing with that level applied, the
/// island says so once per launch of that app (its pid), since the rows are
/// only seen in the picker's Apps view.
#[derive(Debug, Default, Clone)]
pub struct QuietCues {
    /// App key → the pid it was announced for.
    announced: HashMap<String, u32>,
}

impl QuietCues {
    /// True when the cue is due now. `from_saved`: its level is the saved one
    /// (not set by the user this session) and applied (a tap is live).
    pub fn due(&mut self, key: &str, pid: u32, playing: bool, from_saved: bool, level: f32, muted: bool) -> bool {
        if !playing || !from_saved || !quiet(level, muted) || self.announced.get(key) == Some(&pid) {
            return false;
        }
        self.announced.insert(key.to_owned(), pid);
        true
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
        pending: None,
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

/// The outputs listed beside [`demo`] (the picker needs one to open), for
/// the `--demo-mixer` / `--demo-output` screenshots: AirPods (the default),
/// the built-in speakers, two displays and an AirPlay speaker. Made-up
/// names; nothing is read from or sent to the audio system.
#[doc(hidden)]
pub fn demo_outputs() -> Vec<crate::OutputRow> {
    use crate::{AudioDevice, AudioDeviceKind as K, AudioState};
    let dev = |id, name: &str, kind, port| AudioDevice { id, name: name.into(), kind, port, apple: id < 3 };
    AudioState {
        default_output: Some(1),
        outputs: vec![
            dev(1, "AirPods Pro", K::Bluetooth, None),
            dev(2, "Mac mini Speakers", K::BuiltInSpeaker, None),
            dev(3, "LG HDR 4K", K::Display, Some("HDMI")),
            dev(4, "DELL U2723QE", K::Display, Some("DisplayPort")),
            dev(5, "Living Room", K::AirPlay, None),
        ],
        volume: DEMO_VOLUME,
        muted: false,
    }
    .picker_rows_with(|_| Some(82))
}

/// The output volume beside [`demo_outputs`].
#[doc(hidden)]
pub const DEMO_VOLUME: f32 = 0.62;

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str, name: &str, playing: bool) -> MixerApp {
        MixerApp { key: key.into(), name: name.into(), pid: 1, path: None, level: 1.0, muted: false, playing, pending: None }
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

    fn saved(entries: &[(&str, f32, bool)]) -> Vec<SavedLevel> {
        entries.iter().map(|&(k, l, m)| SavedLevel { key: k.into(), level: l, muted: m }).collect()
    }

    fn keys(s: &[SavedLevel]) -> Vec<&str> {
        s.iter().map(|e| e.key.as_str()).collect()
    }

    #[test]
    fn remember_moves_to_most_recent_and_forgets_full_volume() {
        let mut s = saved(&[("a", 0.5, false), ("b", 1.0, true)]);
        remember(&mut s, "a", 0.3, false, |_| false);
        assert_eq!(s, saved(&[("b", 1.0, true), ("a", 0.3, false)]));
        // Back at 100 % unmuted: removed.
        remember(&mut s, "b", 1.0, false, |_| false);
        assert_eq!(keys(&s), ["a"]);
        // An untouched app set to 100 % is not added.
        remember(&mut s, "c", 1.0, false, |_| false);
        assert_eq!(keys(&s), ["a"]);
        remember(&mut s, "", 0.2, false, |_| false);
        assert_eq!(keys(&s), ["a"]);
        assert_eq!(saved_of(&s, "a"), (0.3, false));
        assert_eq!(saved_of(&s, "zz"), (1.0, false));
    }

    #[test]
    fn remember_caps_at_fifty_dropping_the_least_recent() {
        let mut s = Vec::new();
        for i in 0..SAVED_MAX {
            remember(&mut s, &format!("app{i}"), 0.5, false, |_| false);
        }
        // Touch the oldest: it becomes the newest, so app1 is now the oldest.
        remember(&mut s, "app0", 0.4, false, |_| false);
        remember(&mut s, "new", 0.2, true, |_| false);
        assert_eq!(s.len(), SAVED_MAX);
        assert_eq!(s[0].key, "app2");
        assert!(s.iter().any(|e| e.key == "app0"));
        assert!(!s.iter().any(|e| e.key == "app1"));
        assert_eq!(s.last().map(|e| e.key.as_str()), Some("new"));
    }

    #[test]
    fn eviction_spares_apps_turned_down_right_now() {
        let mut s = Vec::new();
        for i in 0..SAVED_MAX {
            remember(&mut s, &format!("app{i}"), 0.5, false, |_| false);
        }
        // app0 and app1 (the oldest) are muted live: app2 goes instead.
        let live = |k: &str| k == "app0" || k == "app1";
        remember(&mut s, "new", 0.3, false, live);
        assert_eq!(s.len(), SAVED_MAX);
        assert_eq!(keys(&s)[..2], ["app0", "app1"]);
        assert!(!s.iter().any(|e| e.key == "app2"));
        // Every entry live: the list grows past the cap rather than drop one.
        remember(&mut s, "more", 0.3, false, |_| true);
        assert_eq!(s.len(), SAVED_MAX + 1);
        // Once they are not live, the next adjustment trims back to the cap.
        remember(&mut s, "more", 0.2, false, |_| false);
        assert_eq!(s.len(), SAVED_MAX);
    }

    #[test]
    fn live_keys_are_turned_down_or_pending_rows() {
        let mut st = MixerState { apps: vec![app("a", "A", true), app("b", "B", false), app("c", "C", false)], blocked: true };
        st.apps[0].level = 0.4;
        st.apps[1].pending = Some((1.0, true));
        let k = live_keys(&st);
        assert!(k.contains("a") && k.contains("b") && !k.contains("c"));
    }

    #[test]
    fn quiet_cue_once_per_app_launch() {
        let mut c = QuietCues::default();
        assert!(quiet(0.1, false) && quiet(0.8, true) && !quiet(0.11, false));
        // Not playing yet, not from the saved list, or not quiet: nothing.
        assert!(!c.due("s", 10, false, true, 1.0, true));
        assert!(!c.due("s", 10, true, false, 1.0, true));
        assert!(!c.due("s", 10, true, true, 0.4, false));
        assert!(c.due("s", 10, true, true, 0.05, false));
        assert!(!c.due("s", 10, true, true, 0.05, false), "once per launch");
        assert!(c.due("s", 11, true, true, 1.0, true), "relaunched: again");
        assert!(c.due("t", 12, true, true, 0.0, false));
    }

    #[test]
    fn normalize_handles_a_huge_list() {
        let mut big: Vec<SavedLevel> = (0..200_000).map(|i| SavedLevel { key: format!("k{i}"), level: 0.3, muted: false }).collect();
        normalize_saved(&mut big);
        assert_eq!(big.len(), SAVED_MAX);
        assert_eq!(big.last().map(|e| e.key.as_str()), Some("k199999"));
    }

    #[test]
    fn normalize_cleans_a_list_from_disk() {
        let mut s = saved(&[
            ("a", 0.5, false),
            ("", 0.2, false),
            ("b", 1.0, false),
            ("c", f32::NAN, true),
            ("d", -1.0, false),
            ("a", 0.7, false),
        ]);
        normalize_saved(&mut s);
        assert_eq!(s, saved(&[("c", 1.0, true), ("d", 0.0, false), ("a", 0.7, false)]));
        let mut many: Vec<SavedLevel> = (0..60).map(|i| SavedLevel { key: format!("k{i}"), level: 0.1, muted: false }).collect();
        normalize_saved(&mut many);
        assert_eq!(many.len(), SAVED_MAX);
        assert_eq!(many[0].key, "k10", "the newest stay");
    }

    #[test]
    fn saved_levels_merge_under_live_ones() {
        let mut l = Levels::default();
        l.set_level("live", 0.2);
        l.merge_saved(&saved(&[("live", 0.9, false), ("old", 0.4, true), ("full", 1.0, false)]));
        assert_eq!(l.get("live"), (0.2, false), "a live adjustment wins");
        assert_eq!(l.get("old"), (0.4, true));
        assert!(!l.adjusted("full"));
        let mut apps = vec![app("old", "Old", false)];
        l.apply(&mut apps);
        assert_eq!((apps[0].level, apps[0].muted), (0.4, true));
        l.clear();
        assert_eq!(l, Levels::default(), "reset all");
    }

    #[test]
    fn adjusted_apps_stay_listed_while_silent() {
        assert!(listed(true, false, false));
        assert!(listed(false, true, false));
        assert!(listed(false, false, true), "a saved / adjusted app shows while it runs, even silent");
        assert!(!listed(false, false, false));
    }

    #[test]
    fn saved_level_json_round_trip() {
        let s = saved(&[("com.spotify.client", 0.3, true)]);
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(j, r#"[{"key":"com.spotify.client","level":0.3,"muted":true}]"#);
        let back: Vec<SavedLevel> = serde_json::from_str(r#"[{"key":"x","level":0.5}]"#).unwrap();
        assert_eq!(back, saved(&[("x", 0.5, false)]));
        assert_eq!(serde_json::from_str::<Vec<SavedLevel>>(&j).unwrap(), s);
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
