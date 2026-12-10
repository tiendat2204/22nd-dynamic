//! Worker thread for CoreAudio / CoreMediaIO listeners and load sampling.
//!
//! HAL and CMIO callbacks fire on their own notification threads; they only post a
//! message here. The worker coalesces bursts, re-reads state, and emits events only
//! when something actually changed. When load sampling is off it blocks in `recv()`,
//! so idle CPU is zero.

use crate::audio;
use crate::camera;
use crate::capture;
use crate::ffi::*;
use crate::load::LoadSampler;
use crate::procs::HotSampler;
use dyn_core::hot::{HotConfig, TICK_SECS};
use dyn_core::notice::SysNotice;
use dyn_core::{AudioState, Event, EventSink, PrivacyState};
use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub(crate) const LOAD_INTERVAL: Duration = Duration::from_secs(2);
/// The first sample after sampling turns on comes this soon (a CPU delta over a
/// quarter second is already meaningful), so the System page does not sit on "—"
/// for a whole [`LOAD_INTERVAL`]; later samples follow every interval.
pub(crate) const FIRST_LOAD: Duration = Duration::from_millis(250);
const DEBOUNCE: Duration = Duration::from_millis(40);

pub(crate) enum Msg {
    /// Output device list / default / volume / mute / data source changed.
    Audio,
    /// HAL device list changed: re-register per-device listeners.
    AudioDevices,
    Mic,
    /// The default input device or its mute changed.
    MicMute,
    Camera,
    CameraDevices,
    SetLoad(bool),
    /// The hot process alert on (with its thresholds) or off.
    SetHot(Option<HotConfig>),
    /// Core Audio's process list changed: re-register the per-process
    /// "running input" listeners (who is capturing).
    AudioProcesses,
    Stop,
}

/// Client data for the C listener procs. Intentionally leaked (see `ListenerCtx::leak`):
/// the HAL may still be delivering a callback while we unregister, so the pointer must
/// stay valid forever. Sending on it after the worker exits is a harmless error.
pub(crate) struct ListenerCtx {
    tx: Sender<Msg>,
}

impl ListenerCtx {
    pub fn leak(tx: Sender<Msg>) -> &'static ListenerCtx {
        Box::leak(Box::new(ListenerCtx { tx }))
    }
    fn ptr(&'static self) -> *mut c_void {
        self as *const Self as *mut c_void
    }
}

extern "C" fn audio_listener(
    _id: u32,
    n: u32,
    addrs: *const PropertyAddress,
    client: *mut c_void,
) -> OSStatus {
    // SAFETY: client is a leaked &'static ListenerCtx; addrs has n entries.
    let ctx = unsafe { &*(client as *const ListenerCtx) };
    let addrs = unsafe { std::slice::from_raw_parts(addrs, n as usize) };
    for a in addrs {
        let msg = if a.selector == kAudioHardwarePropertyDevices {
            Msg::AudioDevices
        } else if a.selector == kAudioDevicePropertyDeviceIsRunningSomewhere
            || a.selector == capture::PROCESS_RUNNING_INPUT
        {
            Msg::Mic
        } else if a.selector == capture::PROCESS_LIST {
            Msg::AudioProcesses
        } else if a.selector == kAudioHardwarePropertyDefaultInputDevice
            || (a.selector == kAudioDevicePropertyMute && a.scope == SCOPE_INPUT)
        {
            Msg::MicMute
        } else {
            Msg::Audio
        };
        let _ = ctx.tx.send(msg);
    }
    0
}

extern "C" fn cmio_listener(
    _id: u32,
    n: u32,
    addrs: *const PropertyAddress,
    client: *mut c_void,
) -> OSStatus {
    // SAFETY: as above.
    let ctx = unsafe { &*(client as *const ListenerCtx) };
    let addrs = unsafe { std::slice::from_raw_parts(addrs, n as usize) };
    for a in addrs {
        let msg = if a.selector == kCMIOHardwarePropertyDevices {
            Msg::CameraDevices
        } else {
            Msg::Camera
        };
        let _ = ctx.tx.send(msg);
    }
    0
}

#[derive(Default)]
struct Dirty {
    audio: bool,
    audio_devices: bool,
    privacy: bool,
    camera_devices: bool,
    mic_mute: bool,
    processes: bool,
}

struct Worker {
    sink: EventSink,
    ctx: &'static ListenerCtx,
    audio_listeners: HashSet<(u32, PropertyAddress)>,
    cmio_listeners: HashSet<(u32, PropertyAddress)>,
    last_audio: Option<AudioState>,
    last_privacy: Option<PrivacyState>,
    sampler: LoadSampler,
    /// Default input device and its mute state (the baseline; no alert for a device switch).
    mic: Option<(u32, Option<bool>)>,
}

impl Worker {
    fn sync_audio_listeners(&mut self) {
        let mut want = HashSet::new();
        want.insert((
            kAudioObjectSystemObject,
            PropertyAddress::new(kAudioHardwarePropertyDevices, SCOPE_GLOBAL),
        ));
        want.insert((
            kAudioObjectSystemObject,
            PropertyAddress::new(kAudioHardwarePropertyDefaultOutputDevice, SCOPE_GLOBAL),
        ));
        for d in audio::output_device_ids() {
            for a in audio::output_watch_addresses() {
                if audio::has(d, a) {
                    want.insert((d, a));
                }
            }
        }
        want.insert((
            kAudioObjectSystemObject,
            PropertyAddress::new(kAudioHardwarePropertyDefaultInputDevice, SCOPE_GLOBAL),
        ));
        if let Some(d) = audio::default_input().filter(|&d| audio::has(d, audio::MIC_MUTE)) {
            want.insert((d, audio::MIC_MUTE));
        }
        let running =
            PropertyAddress::new(kAudioDevicePropertyDeviceIsRunningSomewhere, SCOPE_GLOBAL);
        for d in audio::input_device_ids() {
            want.insert((d, running));
        }
        // Who captures (macOS 14+; nothing to add where the list is missing).
        let procs = PropertyAddress::new(capture::PROCESS_LIST, SCOPE_GLOBAL);
        if audio::has(kAudioObjectSystemObject, procs) {
            want.insert((kAudioObjectSystemObject, procs));
            let input = PropertyAddress::new(capture::PROCESS_RUNNING_INPUT, SCOPE_GLOBAL);
            for p in capture::process_objects() {
                want.insert((p, input));
            }
        }
        let ptr = self.ctx.ptr();
        for &(id, a) in self.audio_listeners.difference(&want) {
            // SAFETY: same proc/client pair as registration. Fails harmlessly for dead devices.
            unsafe { AudioObjectRemovePropertyListener(id, &a, audio_listener, ptr) };
        }
        let mut now = HashSet::new();
        for &(id, a) in &want {
            // SAFETY: valid address; ctx outlives the registration (leaked).
            if self.audio_listeners.contains(&(id, a))
                || unsafe { AudioObjectAddPropertyListener(id, &a, audio_listener, ptr) } == 0
            {
                now.insert((id, a));
            }
        }
        self.audio_listeners = now;
    }

    fn sync_cmio_listeners(&mut self) {
        let mut want = HashSet::new();
        want.insert((kCMIOObjectSystemObject, camera::DEVICES));
        for d in camera::devices() {
            want.insert((d, camera::RUNNING));
        }
        let ptr = self.ctx.ptr();
        for &(id, a) in self.cmio_listeners.difference(&want) {
            // SAFETY: see sync_audio_listeners.
            unsafe { CMIOObjectRemovePropertyListener(id, &a, cmio_listener, ptr) };
        }
        let mut now = HashSet::new();
        for &(id, a) in &want {
            // SAFETY: see sync_audio_listeners.
            if self.cmio_listeners.contains(&(id, a))
                || unsafe { CMIOObjectAddPropertyListener(id, &a, cmio_listener, ptr) } == 0
            {
                now.insert((id, a));
            }
        }
        self.cmio_listeners = now;
    }

    fn remove_all(&mut self) {
        let ptr = self.ctx.ptr();
        for (id, a) in self.audio_listeners.drain() {
            // SAFETY: see sync_audio_listeners.
            unsafe { AudioObjectRemovePropertyListener(id, &a, audio_listener, ptr) };
        }
        for (id, a) in self.cmio_listeners.drain() {
            // SAFETY: see sync_audio_listeners.
            unsafe { CMIOObjectRemovePropertyListener(id, &a, cmio_listener, ptr) };
        }
    }

    fn emit_audio(&mut self) {
        let s = audio::read_audio_state();
        if self.last_audio.as_ref() != Some(&s) {
            self.last_audio = Some(s.clone());
            (self.sink)(Event::Audio(s));
        }
    }

    fn emit_privacy(&mut self) {
        let (mic_in_use, mic_apps) = capture::mic_state();
        let s = PrivacyState {
            camera_in_use: camera::camera_in_use(),
            mic_in_use,
            // No public API names the camera's user on macOS.
            camera_apps: Vec::new(),
            mic_apps,
        };
        if self.last_privacy.as_ref() != Some(&s) {
            self.last_privacy = Some(s.clone());
            (self.sink)(Event::Privacy(s));
        }
    }

    /// Alerts a mute toggle of the same default input; a new device is a new baseline.
    fn check_mic_mute(&mut self) {
        let now = audio::mic_mute_state();
        let prev = std::mem::replace(&mut self.mic, now);
        if let (Some((pd, Some(pm))), Some((d, Some(m)))) = (prev, now) {
            if pd == d && pm != m {
                (self.sink)(Event::Notice(SysNotice::MicMuted(m)));
            }
        }
    }

    fn handle(&mut self, d: Dirty) {
        // A new default input needs its mute listener: re-sync with the device list.
        if d.audio_devices || d.mic_mute || d.processes {
            self.sync_audio_listeners();
        }
        if d.mic_mute || d.audio_devices {
            self.check_mic_mute();
        }
        if d.camera_devices {
            self.sync_cmio_listeners();
        }
        if d.audio || d.audio_devices {
            self.emit_audio();
        }
        if d.privacy || d.audio_devices || d.camera_devices || d.processes {
            self.emit_privacy();
        }
    }
}

/// When the first sample is due if sampling turns on at `now`.
fn first_load_at(now: Instant) -> Instant {
    now + FIRST_LOAD
}

/// The hot process sampler and its next tick, while the alert is on.
#[derive(Default)]
struct Hot {
    sampler: Option<HotSampler>,
    next: Option<Instant>,
}

/// The first hot tick after the alert turns on (a baseline scan; rates
/// come from the next one).
const FIRST_HOT: Duration = Duration::from_secs(1);
const HOT_INTERVAL: Duration = Duration::from_secs(TICK_SECS);

/// Folds one message into `dirty`; returns `Err(())` on Stop.
fn apply(
    m: Msg,
    dirty: &mut Dirty,
    load: &mut Option<Instant>,
    sampler: &mut LoadSampler,
    hot: &mut Hot,
) -> Result<(), ()> {
    match m {
        Msg::AudioProcesses => dirty.processes = true,
        Msg::SetHot(Some(cfg)) => match hot.sampler.as_mut() {
            Some(s) => s.set_config(cfg),
            None => {
                hot.sampler = Some(HotSampler::new(cfg));
                hot.next = Some(Instant::now() + FIRST_HOT);
            }
        },
        Msg::SetHot(None) => *hot = Hot::default(),
        Msg::Audio => dirty.audio = true,
        Msg::AudioDevices => dirty.audio_devices = true,
        Msg::Mic | Msg::Camera => dirty.privacy = true,
        Msg::MicMute => dirty.mic_mute = true,
        Msg::CameraDevices => dirty.camera_devices = true,
        Msg::SetLoad(true) => {
            if load.is_none() {
                sampler.reset();
                *load = Some(first_load_at(Instant::now()));
            }
        }
        Msg::SetLoad(false) => *load = None,
        Msg::Stop => return Err(()),
    }
    Ok(())
}

pub(crate) fn run(rx: Receiver<Msg>, sink: EventSink, ctx: &'static ListenerCtx) {
    let mut w = Worker {
        sink,
        ctx,
        audio_listeners: HashSet::new(),
        cmio_listeners: HashSet::new(),
        last_audio: None,
        last_privacy: None,
        sampler: LoadSampler::new(),
        mic: audio::mic_mute_state(),
    };
    w.sync_audio_listeners();
    w.sync_cmio_listeners();
    w.emit_audio();
    w.emit_privacy();

    let mut next_load: Option<Instant> = None;
    let mut hot = Hot::default();
    'outer: loop {
        // Asleep in `recv` unless a sampler is due (idle CPU stays ~0).
        let deadline = match (next_load, hot.next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let first = match deadline {
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            },
            Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
        };
        if let Some(m) = first {
            let mut dirty = Dirty::default();
            if apply(m, &mut dirty, &mut next_load, &mut w.sampler, &mut hot).is_err() {
                break;
            }
            // Coalesce bursts (device hot-plug fires many properties at once).
            let until = Instant::now() + DEBOUNCE;
            loop {
                match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(m) => {
                        if apply(m, &mut dirty, &mut next_load, &mut w.sampler, &mut hot).is_err() {
                            break 'outer;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => break 'outer,
                }
            }
            w.handle(dirty);
        }
        if let Some(t) = next_load {
            if Instant::now() >= t {
                let s = w.sampler.sample();
                (w.sink)(Event::Load(s));
                next_load = Some(t + LOAD_INTERVAL).map(|n| n.max(Instant::now()));
            }
        }
        if let (Some(t), Some(s)) = (hot.next, hot.sampler.as_mut()) {
            if Instant::now() >= t {
                for a in s.tick() {
                    (w.sink)(Event::HotProcess(a));
                }
                hot.next = Some((t + HOT_INTERVAL).max(Instant::now()));
            }
        }
    }
    w.remove_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_load_sample_comes_quickly() {
        let now = Instant::now();
        assert_eq!(first_load_at(now) - now, FIRST_LOAD);
        assert!(FIRST_LOAD < LOAD_INTERVAL / 4);
    }
}
