//! Per-app volume (macOS 14.4+): the apps playing audio, each with its own
//! level and mute, applied through a Core Audio process tap per adjusted app
//! ([`tap::Tap`]); reported as `Event::Mixer`.
//!
//! Only an app moved off 100 % or muted gets a tap (`dyn_core::mixer::needs_tap`):
//! every other app keeps its untouched path to the device. Levels live in
//! memory only, so after a restart every app is back at 100 %.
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
use dyn_core::mixer::{self, Levels, MixerApp, MixerState, Recency};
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
    /// `None` below macOS 14.4.
    pub fn start(sink: EventSink) -> Option<AppVolumeMixer> {
        if !supported() {
            return None;
        }
        install_panic_teardown();
        let (tx, rx) = channel();
        let ttx = tx.clone();
        let thread = std::thread::Builder::new().name("dyn-mac-mixer".into()).spawn(move || run(rx, ttx, sink)).ok()?;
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

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, sink: EventSink) {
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
    let mut m = Mixer {
        sink,
        levels: Levels::default(),
        recency: Recency::default(),
        taps: HashMap::new(),
        apps: Vec::new(),
        heard: HashSet::new(),
        blocked: false,
        last: None,
        start: Instant::now(),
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
    m.taps.clear();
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
                Cmd::Level(key, level) => m.levels.set_level(&key, level),
                Cmd::Mute(key, muted) => m.levels.set_muted(&key, muted),
                // Granted: the adjusted apps get their taps now (`sync_taps`).
                Cmd::Permission(granted) => {
                    m.blocked = !granted && m.apps.iter().any(|a| m.levels.adjusted(&a.key));
                    refresh |= granted;
                }
            }
            next = rx.try_recv().ok();
        }
        if device {
            // Every aggregate is built around the old output.
            m.taps.clear();
        }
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
        let device_uid = default_output().and_then(|d| get_string(d, PropertyAddress::new(DEVICE_UID, SCOPE_GLOBAL)));
        let Some(uid) = device_uid.filter(|u| !tap::is_ours(u)) else {
            self.taps.clear();
            return;
        };
        // Without the audio-capture permission a tap delivers silence while it
        // mutes the app: build none until it is granted (the sheet says so).
        let granted = permission::status() == Some(true);
        if !granted {
            self.taps.clear();
            self.blocked = self.apps.iter().any(|a| self.levels.adjusted(&a.key));
            return;
        }
        let apps = &self.apps;
        let levels = &self.levels;
        self.taps.retain(|key, t| {
            let app = apps.iter().find(|a| &a.key == key);
            levels.adjusted(key) && app.is_some_and(|a| a.objects == t.objects) && t.device_uid == uid
        });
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
            match Tap::new(&a.key, &a.objects, &uid, gain) {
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

    /// The rows: apps playing, heard this session, or adjusted.
    fn emit(&mut self) {
        for a in self.apps.iter().filter(|a| a.playing) {
            self.heard.insert(a.key.clone());
        }
        let mut rows: Vec<MixerApp> = self
            .apps
            .iter()
            .filter(|a| a.playing || self.heard.contains(&a.key) || self.levels.adjusted(&a.key))
            .map(|a| MixerApp {
                key: a.key.clone(),
                name: a.name.clone(),
                pid: a.pid,
                path: None,
                level: 1.0,
                muted: false,
                playing: a.playing,
            })
            .collect();
        self.levels.apply(&mut rows);
        self.recency.order(&mut rows, self.start.elapsed().as_millis() as u64);
        let state = MixerState { apps: rows, blocked: self.blocked };
        if self.last.as_ref() != Some(&state) {
            self.last = Some(state.clone());
            (self.sink)(Event::Mixer(state));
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
fn responsible_pid(pid: u32) -> Option<u32> {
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
