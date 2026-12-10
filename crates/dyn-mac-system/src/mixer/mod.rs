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

/// Listener client data: the thread's sender (leaked, as `worker::ListenerCtx`).
struct Ctx {
    tx: Sender<Cmd>,
}

extern "C" fn on_change(_id: AudioObjectID, n: u32, addrs: *const PropertyAddress, client: *mut c_void) -> OSStatus {
    // SAFETY: `client` is the leaked `Ctx`; `addrs` holds `n` addresses.
    let (ctx, addrs) = unsafe { (&*(client as *const Ctx), std::slice::from_raw_parts(addrs, n as usize)) };
    let device = addrs.iter().any(|a| a.selector == kAudioHardwarePropertyDefaultOutputDevice);
    let _ = ctx.tx.send(if device { Cmd::Device } else { Cmd::Refresh });
    0
}

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, sink: EventSink) {
    let ctx: &'static Ctx = Box::leak(Box::new(Ctx { tx: tx.clone() }));
    let client = (ctx as *const Ctx).cast_mut().cast::<c_void>();
    let system = [
        PropertyAddress::new(PROCESS_LIST, SCOPE_GLOBAL),
        PropertyAddress::new(kAudioHardwarePropertyDefaultOutputDevice, SCOPE_GLOBAL),
    ];
    for a in &system {
        // SAFETY: a valid address; `ctx` is never freed.
        unsafe { AudioObjectAddPropertyListener(kAudioObjectSystemObject, a, on_change, client) };
    }
    let running = PropertyAddress::new(PROCESS_RUNNING_OUTPUT, SCOPE_GLOBAL);
    let mut watched: HashSet<AudioObjectID> = HashSet::new();
    let mut m = Mixer {
        sink,
        levels: Levels::default(),
        recency: Recency::default(),
        taps: HashMap::new(),
        apps: Vec::new(),
        heard: HashSet::new(),
        blocked: permission::status() == Some(false),
        last: None,
        start: Instant::now(),
    };
    let _ = tx.send(Cmd::Refresh);
    'run: while let Ok(cmd) = rx.recv() {
        let mut next = Some(cmd);
        let (mut refresh, mut device) = (false, false);
        // Coalesce a burst (a slider drag, a browser starting helpers).
        while let Some(c) = next {
            match c {
                Cmd::Stop => break 'run,
                Cmd::Refresh => refresh = true,
                Cmd::Device => device = true,
                Cmd::Level(key, level) => m.levels.set_level(&key, level),
                Cmd::Mute(key, muted) => m.levels.set_muted(&key, muted),
                Cmd::Permission(granted) => {
                    m.blocked = !granted;
                    // Granted after a refused tap: try again.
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
                unsafe { AudioObjectRemovePropertyListener(o, &running, on_change, client) };
            }
            for &o in now.difference(&watched) {
                // SAFETY: as above.
                unsafe { AudioObjectAddPropertyListener(o, &running, on_change, client) };
            }
            watched = now;
        }
        m.sync_taps();
        m.emit();
    }
    m.taps.clear();
    for o in watched {
        // SAFETY: see above.
        unsafe { AudioObjectRemovePropertyListener(o, &running, on_change, client) };
    }
    for a in &system {
        // SAFETY: see above.
        unsafe { AudioObjectRemovePropertyListener(kAudioObjectSystemObject, a, on_change, client) };
    }
}

impl Mixer {
    /// Bring the live taps in line with the levels and the apps: drop the
    /// unwanted / stale ones, make the missing ones, set every gain.
    fn sync_taps(&mut self) {
        let device_uid = default_output().and_then(|d| get_string(d, PropertyAddress::new(DEVICE_UID, SCOPE_GLOBAL)));
        let Some(uid) = device_uid.filter(|u| !tap::is_ours(u)) else {
            self.taps.clear();
            return;
        };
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
        let key = mixer::canonical_bundle_id(&raw, |id| running.contains_key(id));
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
