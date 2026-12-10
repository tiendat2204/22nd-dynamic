//! Per-app volume (macOS 14.4+): the apps playing audio, each with its own
//! level and mute, applied through a Core Audio process tap per adjusted app
//! ([`tap::Tap`]); reported as `Event::Mixer`.
//!
//! Only an app moved off 100 % or muted gets a tap (`dyn_core::mixer::needs_tap`):
//! every other app keeps its untouched path to the device. The app keeps the
//! levels the user set (config `media.app_levels`) and hands them to
//! [`AppVolumeMixer::start`]: they come back only for apps that run, and only
//! once the audio-capture permission is granted (no tap is built before).
//!
//! Runs on its own thread (`dyn-mac-mixer`), which exists only while the
//! mixer is on. Core Audio property listeners (the process list, each
//! process's "running output", the default output) only post a message; the
//! thread re-reads the processes, rebuilds taps whose processes or output
//! changed, and emits when the list changed. The manager rules are ported
//! from Atoll's `PerAppVolumeManager.swift` (Ebullioscopic/Atoll, GPL-3.0).

pub mod permission;
pub mod tap;

use crate::audio::{default_output, get, get_string};
use crate::ffi::*;
use dyn_core::mixer::{self, Levels, MixerApp, MixerState, QuietCues, Recency, SavedLevel};
use dyn_core::notice::SysNotice;
use dyn_core::{Event, EventSink};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Instant;
use tap::{Tap, TapError};

const PROCESS_LIST: u32 = fourcc(b"prs#");
const PROCESS_PID: u32 = fourcc(b"ppid");
const PROCESS_BUNDLE_ID: u32 = fourcc(b"pbid");
const PROCESS_RUNNING_OUTPUT: u32 = fourcc(b"piro");
const DEVICE_UID: u32 = fourcc(b"uid ");

/// Process taps are reliable from 14.4 (the API is 14.2; 14.2 / 14.3 drop
/// audio). The mixer is hidden below.
pub fn supported() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 14,
        minorVersion: 4,
        patchVersion: 0,
    })
}

enum Cmd {
    /// A process came, went, or started / stopped playing.
    Refresh,
    /// The default output changed: every tap renders to the old one.
    Device,
    Level(String, f32),
    Mute(String, bool),
    /// The permission prompt was answered.
    Permission(bool),
    /// Studio › Reset all: every app back to 100 % (taps retire).
    Reset,
    Stop,
}

/// The mixer's thread; dropping it destroys every tap (each app's own path
/// comes back) and removes the listeners.
pub struct AppVolumeMixer {
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl AppVolumeMixer {
    /// Starts listing apps (emits the first `Event::Mixer` right away) and
    /// asks for the audio-capture permission if it was never answered.
    /// `saved`: the levels kept from earlier runs, applied to those apps
    /// while they run. `None` below macOS 14.4.
    pub fn start(sink: EventSink, saved: Vec<SavedLevel>) -> Option<AppVolumeMixer> {
        if !supported() {
            return None;
        }
        install_panic_teardown();
        let (tx, rx) = channel();
        let ttx = tx.clone();
        let thread = std::thread::Builder::new().name("dyn-mac-mixer".into()).spawn(move || run(rx, ttx, sink, saved)).ok()?;
        let ptx = std::sync::Mutex::new(tx.clone());
        permission::request(move |granted| {
            let _ = ptx.lock().map(|t| t.send(Cmd::Permission(granted)));
        });
        Some(AppVolumeMixer { tx, thread: Some(thread) })
    }

    pub fn set_level(&self, key: &str, level: f32) {
        let _ = self.tx.send(Cmd::Level(key.to_owned(), mixer::clamp_level(level)));
    }

    pub fn set_muted(&self, key: &str, muted: bool) {
        let _ = self.tx.send(Cmd::Mute(key.to_owned(), muted));
    }

    /// Every app back to 100 % unmuted (their taps ramp out).
    pub fn reset(&self) {
        let _ = self.tx.send(Cmd::Reset);
    }
}

impl Drop for AppVolumeMixer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Destroy every live tap at once (quit path): the mixer thread may not get
/// to drop them.
pub fn teardown_all() {
    tap::teardown_all();
}

/// At launch: destroy taps / aggregate devices a crashed run left behind.
/// Returns how many were destroyed. A no-op below 14.4.
pub fn destroy_orphans() -> usize {
    if supported() {
        tap::destroy_orphans()
    } else {
        0
    }
}

/// With `panic = "abort"` no destructor runs on a panic: the hook destroys
/// the taps first so no app stays muted.
fn install_panic_teardown() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            tap::teardown_all();
            previous(info);
        }));
    });
}

// ------------------------------------------------------------------ thread

/// One app as Core Audio sees it.
#[derive(Clone, Debug, PartialEq)]
struct AudioApp {
    key: String,
    name: String,
    pid: u32,
    playing: bool,
    /// Its process objects, sorted (what a tap is built from).
    objects: Vec<AudioObjectID>,
}

struct Mixer {
    sink: EventSink,
    levels: Levels,
    recency: Recency,
    taps: HashMap<String, Tap>,
    apps: Vec<AudioApp>,
    /// Apps heard playing this session: they stay listed when they pause.
    heard: HashSet<String>,
    blocked: bool,
    last: Option<MixerState>,
    start: Instant,
    /// Cached audio-capture permission ([`Mixer::granted`]) and when it was read.
    permission: Option<bool>,
    permission_read: Option<Instant>,
    /// Apps whose level came from the saved list and was not changed this
    /// session (the forgotten-mute cue, [`QuietCues`]).
    from_saved: HashSet<String>,
    cues: QuietCues,
}

/// What becomes of a live tap when the apps, levels or output change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TapFate {
    Keep,
    /// Same app and level, new process objects or output: a new tap replaces
    /// it at the same level (no ramp through full volume).
    Rebuild,
    /// Back to 100 % unmuted: ramp out to full volume, where the app's own
    /// path resumes.
    Retire,
    /// The app is gone: nothing to protect, just destroy it.
    Drop,
}

fn tap_fate(adjusted: bool, app_present: bool, same_objects: bool, same_device: bool) -> TapFate {
    if !app_present {
        TapFate::Drop
    } else if !adjusted {
        TapFate::Retire
    } else if same_objects && same_device {
        TapFate::Keep
    } else {
        TapFate::Rebuild
    }
}

/// Where the listeners post: the running mixer thread's sender (`None`
/// between runs). A static instead of client data, so nothing is leaked per
/// start and a late callback after the listeners are removed finds `None`.
static LISTENER: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

extern "C" fn on_change(_id: AudioObjectID, n: u32, addrs: *const PropertyAddress, _client: *mut c_void) -> OSStatus {
    // SAFETY: Core Audio passes `n` addresses.
    let addrs = unsafe { std::slice::from_raw_parts(addrs, n as usize) };
    let device = addrs.iter().any(|a| a.selector == kAudioHardwarePropertyDefaultOutputDevice);
    if let Ok(tx) = LISTENER.lock() {
        if let Some(tx) = tx.as_ref() {
            let _ = tx.send(if device { Cmd::Device } else { Cmd::Refresh });
        }
    }
    0
}

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, sink: EventSink, saved: Vec<SavedLevel>) {
    *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
    let client = std::ptr::null_mut::<c_void>();
    let system = [
        PropertyAddress::new(PROCESS_LIST, SCOPE_GLOBAL),
        PropertyAddress::new(kAudioHardwarePropertyDefaultOutputDevice, SCOPE_GLOBAL),
    ];
    for a in &system {
        // SAFETY: a valid address; `ctx` is never freed.
        unsafe { AudioObjectAddPropertyListener(kAudioObjectSystemObject, a, on_change, client) };
    }
    let mut watched: HashSet<AudioObjectID> = HashSet::new();
    let mut levels = Levels::default();
    levels.merge_saved(&saved);
    let from_saved = saved.iter().map(|s| s.key.clone()).filter(|k| levels.adjusted(k)).collect();
    let mut m = Mixer {
        sink,
        levels,
        recency: Recency::default(),
        taps: HashMap::new(),
        apps: Vec::new(),
        heard: HashSet::new(),
        blocked: false,
        last: None,
        start: Instant::now(),
        permission: None,
        permission_read: None,
        from_saved,
        cues: QuietCues::default(),
    };
    let _ = tx.send(Cmd::Refresh);
    while let Ok(cmd) = rx.recv() {
        // NSWorkspace / CATapDescription objects made here are released
        // every turn (this thread has no run loop draining a pool).
        let stop = objc2::rc::autoreleasepool(|_| m.turn(cmd, &rx, &mut watched, client));
        if stop {
            break;
        }
    }
    // Off / quit: every app ramps back to full volume on its own path.
    tap::retire(m.taps.drain().map(|(_, t)| t));
    for o in watched {
        // SAFETY: same proc / client as the registration; fails harmlessly for gone objects.
        unsafe { AudioObjectRemovePropertyListener(o, &RUNNING, on_change, client) };
    }
    for a in &system {
        // SAFETY: see above.
        unsafe { AudioObjectRemovePropertyListener(kAudioObjectSystemObject, a, on_change, client) };
    }
    *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// A process's "running output" flips when it starts / stops playing.
const RUNNING: PropertyAddress = PropertyAddress::new(PROCESS_RUNNING_OUTPUT, SCOPE_GLOBAL);

impl Mixer {
    /// One command (and any queued behind it); true on `Stop`.
    fn turn(&mut self, cmd: Cmd, rx: &Receiver<Cmd>, watched: &mut HashSet<AudioObjectID>, client: *mut c_void) -> bool {
        let m = self;
        let mut next = Some(cmd);
        let (mut refresh, mut device) = (false, false);
        // Coalesce a burst (a slider drag, a browser starting helpers).
        while let Some(c) = next {
            match c {
                Cmd::Stop => return true,
                Cmd::Refresh => refresh = true,
                Cmd::Device => device = true,
                Cmd::Level(key, level) => {
                    m.from_saved.remove(&key);
                    m.levels.set_level(&key, level);
                }
                Cmd::Mute(key, muted) => {
                    m.from_saved.remove(&key);
                    m.levels.set_muted(&key, muted);
                }
                Cmd::Reset => {
                    m.from_saved.clear();
                    m.levels.clear();
                    m.blocked = false;
                }
                // Granted: the adjusted apps get their taps now (`sync_taps`).
                Cmd::Permission(granted) => {
                    m.permission = Some(granted);
                    m.permission_read = Some(Instant::now());
                    m.blocked = !granted && m.apps.iter().any(|a| m.levels.adjusted(&a.key));
                    refresh |= granted;
                }
            }
            next = rx.try_recv().ok();
        }
        // A new output rebuilds every tap in `sync_taps` (their aggregates
        // render to the old one).
        if refresh || device {
            m.apps = read_apps();
            // Each process's "running output" flips when it starts / stops.
            let now: HashSet<AudioObjectID> = m.apps.iter().flat_map(|a| a.objects.iter().copied()).collect();
            for &o in watched.difference(&now) {
                // SAFETY: same proc / client as the registration; fails harmlessly for gone objects.
                unsafe { AudioObjectRemovePropertyListener(o, &RUNNING, on_change, client) };
            }
            for &o in now.difference(watched) {
                // SAFETY: as above.
                unsafe { AudioObjectAddPropertyListener(o, &RUNNING, on_change, client) };
            }
            *watched = now;
        }
        m.sync_taps();
        m.emit();
        false
    }

    /// Bring the live taps in line with the levels and the apps: drop the
    /// unwanted / stale ones, make the missing ones, set every gain.
    fn sync_taps(&mut self) {
        let device = default_output();
        let device_uid = device.and_then(|d| get_string(d, PropertyAddress::new(DEVICE_UID, SCOPE_GLOBAL)));
        let (Some(device), Some(uid)) = (device, device_uid.filter(|u| !tap::is_ours(u))) else {
            tap::retire(self.taps.drain().map(|(_, t)| t));
            return;
        };
        // Without the audio-capture permission a tap delivers silence while it
        // mutes the app: build none until it is granted (the sheet says so).
        if !self.granted() {
            tap::retire(self.taps.drain().map(|(_, t)| t));
            self.blocked = self.apps.iter().any(|a| self.levels.adjusted(&a.key));
            return;
        }
        let fates: Vec<(String, TapFate)> = self
            .taps
            .iter()
            .map(|(key, t)| {
                let app = self.apps.iter().find(|a| &a.key == key);
                let fate = tap_fate(self.levels.adjusted(key), app.is_some(), app.is_some_and(|a| a.objects == t.objects), t.device_uid == uid);
                (key.clone(), fate)
            })
            .collect();
        let mut retiring = Vec::new();
        for (key, fate) in fates {
            match fate {
                TapFate::Keep => {}
                TapFate::Drop => drop(self.taps.remove(&key)),
                TapFate::Retire => retiring.extend(self.taps.remove(&key)),
                TapFate::Rebuild => {
                    let Some(a) = self.apps.iter().find(|a| a.key == key) else { continue };
                    let (level, muted) = self.levels.get(&key);
                    let gain = mixer::tap_amplitude(level, muted);
                    // The new tap first, already at the app's level; then the
                    // old one goes without a ramp (no blip at full volume).
                    match Tap::new(&key, &a.objects, device, &uid, gain, gain) {
                        Ok(new) => drop(self.taps.insert(key, new)),
                        Err(e) => {
                            eprintln!("22nd Dynamic: mixer tap rebuild for {key}: {e:?}");
                            retiring.extend(self.taps.remove(&key));
                        }
                    }
                }
            }
        }
        tap::retire(retiring);
        for a in &self.apps {
            let (level, muted) = self.levels.get(&a.key);
            let gain = mixer::tap_amplitude(level, muted);
            if let Some(t) = self.taps.get(&a.key) {
                t.set_gain(gain);
                continue;
            }
            if !self.levels.adjusted(&a.key) || a.objects.is_empty() {
                continue;
            }
            // From full volume: the app was on its own path until now.
            match Tap::new(&a.key, &a.objects, device, &uid, gain, 1.0) {
                Ok(t) => {
                    self.taps.insert(a.key.clone(), t);
                    self.blocked = false;
                }
                // A refused tap is almost always the missing permission.
                Err(e @ (TapError::Tap(_) | TapError::Aggregate(_))) => {
                    eprintln!("22nd Dynamic: mixer tap for {}: {e:?}", a.key);
                    self.blocked = true;
                }
                Err(e) => eprintln!("22nd Dynamic: mixer tap for {}: {e:?}", a.key),
            }
        }
    }

    /// The audio-capture permission, cached: `TCCAccessPreflight` is an IPC,
    /// too slow for every slider step. Re-read at most every 5 s until granted
    /// (and on the prompt's answer, `Cmd::Permission`).
    fn granted(&mut self) -> bool {
        if self.permission == Some(true) {
            return true;
        }
        if self.permission_read.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(5)) {
            self.permission = permission::status();
            self.permission_read = Some(Instant::now());
        }
        self.permission == Some(true)
    }

    /// The rows: apps playing, heard this session, or adjusted (saved levels
    /// included: they stay listed while they run, silent or not). A row shows
    /// what sounds: an adjusted app without a tap (no permission) reads 100 %
    /// with its wanted level as `pending`. Then the forgotten-mute cue.
    fn emit(&mut self) {
        for a in self.apps.iter().filter(|a| a.playing) {
            self.heard.insert(a.key.clone());
        }
        let mut rows: Vec<MixerApp> = self
            .apps
            .iter()
            .filter(|a| mixer::listed(a.playing, self.heard.contains(&a.key), self.levels.adjusted(&a.key)))
            .map(|a| {
                let (level, muted) = self.levels.get(&a.key);
                let applied = !mixer::needs_tap(level, muted) || self.taps.contains_key(&a.key);
                let (level, muted, pending) = if applied { (level, muted, None) } else { (1.0, false, Some((level, muted))) };
                MixerApp { key: a.key.clone(), name: a.name.clone(), pid: a.pid, path: None, level, muted, playing: a.playing, pending }
            })
            .collect();
        let cues: Vec<SysNotice> = rows
            .iter()
            .filter(|r| {
                let saved = r.pending.is_none() && self.from_saved.contains(&r.key);
                self.cues.due(&r.key, r.pid, r.playing, saved, r.level, r.muted)
            })
            .map(|r| SysNotice::MixerQuiet { name: r.name.clone(), muted: r.muted })
            .collect();
        self.recency.order(&mut rows, self.start.elapsed().as_millis() as u64);
        let state = MixerState { apps: rows, blocked: self.blocked };
        if self.last.as_ref() != Some(&state) {
            self.last = Some(state.clone());
            (self.sink)(Event::Mixer(state));
        }
        for n in cues {
            (self.sink)(Event::Notice(n));
        }
    }
}

/// Every app with an audio process, helpers rolled up into their app.
fn read_apps() -> Vec<AudioApp> {
    // Running GUI apps: bundle id → (name, pid).
    let mut running: HashMap<String, (String, u32)> = HashMap::new();
    for app in NSWorkspace::sharedWorkspace().runningApplications().iter() {
        if let Some(id) = app.bundleIdentifier() {
            let name = app.localizedName().map(|n| n.to_string()).unwrap_or_default();
            running.insert(id.to_string(), (name, app.processIdentifier().max(0) as u32));
        }
    }
    let by_pid: HashMap<u32, String> = running.iter().map(|(id, (_, pid))| (*pid, id.clone())).collect();
    let own = std::process::id();
    let mut by_key: HashMap<String, AudioApp> = HashMap::new();
    for obj in tap::object_list(kAudioObjectSystemObject, PROCESS_LIST) {
        let pid = get::<i32>(obj, PropertyAddress::new(PROCESS_PID, SCOPE_GLOBAL)).unwrap_or(0).max(0) as u32;
        if pid == own {
            continue;
        }
        let Some(raw) = get_string(obj, PropertyAddress::new(PROCESS_BUNDLE_ID, SCOPE_GLOBAL)).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut key = mixer::canonical_bundle_id(&raw, |id| running.contains_key(id));
        // Helpers outside the app's id space (Safari's `com.apple.WebKit.WebContent`)
        // belong to the app responsible for them.
        if !running.contains_key(&key) {
            if let Some(owner) = responsible_pid(pid).filter(|&r| r != pid).and_then(|r| by_pid.get(&r)) {
                key = owner.clone();
            }
        }
        let playing = get::<u32>(obj, PropertyAddress::new(PROCESS_RUNNING_OUTPUT, SCOPE_GLOBAL)).unwrap_or(0) != 0;
        let entry = by_key.entry(key.clone()).or_insert_with(|| {
            let (name, app_pid) = running.get(&key).cloned().unwrap_or_default();
            AudioApp {
                name: if name.is_empty() { mixer::fallback_name(&key) } else { name },
                pid: if app_pid != 0 { app_pid } else { pid },
                key,
                playing: false,
                objects: Vec::new(),
            }
        });
        entry.playing |= playing;
        entry.objects.push(obj);
    }
    let mut apps: Vec<AudioApp> = by_key.into_values().collect();
    for a in &mut apps {
        a.objects.sort_unstable();
    }
    apps
}

/// The app responsible for `pid` (a helper's host app), from the private
/// `responsibility_get_pid_responsible_for_pid` (looked up at run time; `None`
/// where it is missing).
pub(crate) fn responsible_pid(pid: u32) -> Option<u32> {
    use std::sync::OnceLock;
    extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
    }
    type Responsible = unsafe extern "C" fn(i32) -> i32;
    static FN: OnceLock<usize> = OnceLock::new();
    let f = *FN.get_or_init(|| {
        // SAFETY: dlsym on `RTLD_DEFAULT` (libSystem is loaded); null when missing.
        unsafe { dlsym(-2isize as *mut c_void, c"responsibility_get_pid_responsible_for_pid".as_ptr()) as usize }
    });
    if f == 0 || pid == 0 {
        return None;
    }
    // SAFETY: a non-null symbol of this signature (pid_t → pid_t).
    let r = unsafe { std::mem::transmute::<usize, Responsible>(f)(pid as i32) };
    (r > 0).then_some(r as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps_retire_only_when_the_app_goes_back_to_full_volume() {
        // Still turned down, same processes and output: kept.
        assert_eq!(tap_fate(true, true, true, true), TapFate::Keep);
        // A helper spawned / the output switched: rebuilt at its level, no ramp.
        assert_eq!(tap_fate(true, true, false, true), TapFate::Rebuild);
        assert_eq!(tap_fate(true, true, true, false), TapFate::Rebuild);
        // Back to 100 % unmuted: ramps out to full volume.
        assert_eq!(tap_fate(false, true, true, true), TapFate::Retire);
        assert_eq!(tap_fate(false, true, false, false), TapFate::Retire);
        // The app quit: just destroyed.
        assert_eq!(tap_fate(true, false, false, false), TapFate::Drop);
    }
}
