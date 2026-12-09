//! The single worker thread behind [`crate::SystemMonitor`].
//!
//! It sleeps in `MsgWaitForMultipleObjectsEx` on three sources: a wake event signaled by
//! other threads (Core Audio callbacks, `set_load_sampling`, shutdown), the ConsentStore
//! registry-change event, and its own message queue (the hidden power-notification window).
//! The only timeouts are a short coalescing delay after a change, a one-shot follow-up read
//! after a power event, and the 2 s load interval while load sampling is on, so with nothing
//! happening the thread is blocked in the kernel and idle CPU is ~0.

use crate::audio::{self, Attached, ComGuard, DeviceClient};
use crate::bluetooth::diff_connections;
use crate::brightness::{brightness_hud, read_laptop_brightness};
use crate::devices::device_name;
use crate::huds::{self, HudWindow, Signals};
use crate::lockkeys::LockKeys;
use crate::load::LoadSampler;
use crate::power::{self, PowerWatcher};
use crate::privacy::{self, ConsentRegWatcher};
use dyn_core::{
    AudioState, DeviceEvent, DeviceKind, Event, EventSink, HudKind, HudState, PowerState,
    PrivacyState,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, IMMNotificationClient};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
};

pub(crate) const LOAD_INTERVAL: Duration = Duration::from_secs(2);
/// Coalesces bursts (a hot-plugged headset fires many notifications at once).
const SETTLE: Duration = Duration::from_millis(150);
/// The battery driver updates the charging flag a moment after the AC/DC notification.
const POWER_RECHECK: Duration = Duration::from_millis(1200);
/// USB arrivals / removals right after resume are internal devices re-enumerating, not the
/// user plugging something in.
const DEVICE_QUIET_AFTER_RESUME: Duration = Duration::from_secs(5);
/// How often to retry ConsentStore keys that could not be opened (only while some are missing).
const PRIVACY_KEY_RETRY: Duration = Duration::from_secs(60);

pub(crate) enum Msg {
    /// Volume / mute changed on the attached endpoint.
    Volume { epoch: u64, level: f32, muted: bool, own: bool },
    /// Device added / removed / state changed, or the default output changed.
    Devices,
    SetLoad(bool),
    /// Brightness / Caps & Num Lock / USB device sources on or off.
    SetSystemHuds(bool),
    Stop,
}

/// Posts a message to the worker and wakes it. Cheap and non-blocking, so it is safe to call
/// from COM callbacks. Owns the wake event, which therefore outlives every callback object.
pub(crate) struct Waker {
    tx: Sender<Msg>,
    event: isize,
}

impl Waker {
    pub fn new() -> Option<(Arc<Self>, Receiver<Msg>)> {
        // SAFETY: creates an auto-reset event, closed in Drop.
        let event = unsafe { CreateEventW(None, false, false, None) }.ok()?;
        let (tx, rx) = channel();
        Some((Arc::new(Self { tx, event: event.0 as isize }), rx))
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.event as *mut _)
    }

    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        // SAFETY: the event handle is valid until Drop.
        let _ = unsafe { SetEvent(self.handle()) };
    }
}

impl Drop for Waker {
    fn drop(&mut self) {
        // SAFETY: closes the handle created in `new`.
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

#[derive(Default)]
struct Dirty {
    devices: bool,
    privacy: bool,
    power: bool,
    brightness: bool,
}

impl Dirty {
    fn any(&self) -> bool {
        self.devices || self.privacy || self.power || self.brightness
    }
}

struct Worker {
    sink: EventSink,
    waker: Arc<Waker>,
    enumerator: Option<IMMDeviceEnumerator>,
    dev_client: Option<IMMNotificationClient>,
    attached: Option<Attached>,
    epoch: u64,
    last_audio: Option<AudioState>,
    last_power: Option<PowerState>,
    last_privacy: Option<PrivacyState>,
    bt_connected: BTreeSet<String>,
    sampler: LoadSampler,
    reg_watcher: Option<ConsentRegWatcher>,
    power_watcher: Option<PowerWatcher>,
    /// Present only while system HUDs are on.
    hud_window: Option<HudWindow>,
    lock_keys: LockKeys,
    last_brightness: Option<u8>,
    /// USB instance id → name seen at arrival (the node may be gone at removal).
    usb_names: HashMap<String, String>,
    devices_quiet_until: Option<Instant>,
}

impl Worker {
    fn emit(&self, e: Event) {
        (self.sink)(e);
    }

    fn new(sink: EventSink, waker: Arc<Waker>) -> Self {
        Self {
            sink,
            waker,
            enumerator: None,
            dev_client: None,
            attached: None,
            epoch: 0,
            last_audio: None,
            last_power: None,
            last_privacy: None,
            bt_connected: BTreeSet::new(),
            sampler: LoadSampler::new(),
            reg_watcher: None,
            power_watcher: None,
            hud_window: None,
            lock_keys: LockKeys::default(),
            last_brightness: None,
            usb_names: HashMap::new(),
            devices_quiet_until: None,
        }
    }

    fn set_system_huds(&mut self, on: bool) {
        if on == self.hud_window.is_some() {
            return;
        }
        if !on {
            self.hud_window = None;
            self.lock_keys = LockKeys::default();
            self.last_brightness = None;
            self.usb_names.clear();
            return;
        }
        // Baselines first, so enabling never shows a HUD by itself.
        let (caps, num) = huds::read_lock_keys();
        self.lock_keys.observe(caps, num);
        self.last_brightness = read_laptop_brightness();
        self.hud_window = HudWindow::new(self.last_brightness.is_some());
    }

    /// Turns what the HUD window recorded into events (brightness goes through the settle
    /// delay: a slider drag fires many notifications).
    fn on_hud_signals(&mut self, sig: Signals, now: Instant, dirty: &mut Dirty) {
        if self.hud_window.is_none() {
            return;
        }
        if sig.lock_keys {
            let (caps, num) = huds::read_lock_keys();
            for h in self.lock_keys.observe(caps, num) {
                self.emit(Event::Hud(h));
            }
        }
        if sig.brightness {
            dirty.brightness = true;
        }
        let quiet = self.devices_quiet_until.is_some_and(|t| now < t);
        for (id, connected) in sig.devices {
            let name = if connected {
                let n = device_name(&id);
                self.usb_names.insert(id, n.clone());
                n
            } else {
                self.usb_names.remove(&id).unwrap_or_else(|| device_name(&id))
            };
            if !quiet {
                self.emit(Event::Device(DeviceEvent { name, kind: DeviceKind::Usb, connected }));
            }
        }
    }

    fn refresh_brightness(&mut self) {
        if self.hud_window.is_none() {
            return;
        }
        if let Some(h) = brightness_hud(&mut self.last_brightness, read_laptop_brightness()) {
            self.emit(Event::Hud(h));
            crate::osd::after_change();
        }
    }

    /// Re-reads topology + default volume, (re)attaches the volume callback when the default
    /// output changed (or was dropped, e.g. after resume), emits `Audio` if anything changed,
    /// and `Bluetooth` for devices that connected / disconnected.
    fn refresh_devices(&mut self) {
        let Some(en) = self.enumerator.clone() else {
            return;
        };
        let scan = audio::scan(&en);
        if self.attached.as_ref().map(|a| a.id.as_str()) != scan.default_render_id.as_deref() {
            // Drop (unregister) the old callback first, then attach to the new default.
            self.attached = None;
            self.epoch += 1;
            if scan.default_render_id.is_some() {
                self.attached = Attached::new(&en, &self.waker, self.epoch);
            }
        }
        let state = audio::audio_state_from(&en, &scan);
        if self.last_audio.as_ref() != Some(&state) {
            self.last_audio = Some(state.clone());
            self.emit(Event::Audio(state));
        }
        let now = scan.bluetooth_names();
        let events = diff_connections(&self.bt_connected, &now);
        self.bt_connected = now;
        for e in events {
            self.emit(Event::Bluetooth(e));
        }
    }

    fn on_volume(&mut self, epoch: u64, level: f32, muted: bool, own: bool) {
        if epoch != self.epoch {
            return; // from a previous attachment
        }
        let level = level.clamp(0.0, 1.0);
        let Some(a) = self.last_audio.as_mut() else {
            return;
        };
        if (a.volume - level).abs() < 1e-6 && a.muted == muted {
            return;
        }
        a.volume = level;
        a.muted = muted;
        let state = a.clone();
        self.emit(Event::Audio(state));
        // The app shows its own HUD for its own changes; everyone else's get one here.
        if !own {
            self.emit(Event::Hud(HudState { kind: HudKind::Volume, level, muted }));
            crate::osd::after_change();
        }
    }

    fn refresh_power(&mut self) {
        let s = power::read_power_state();
        if self.last_power != Some(s) {
            self.last_power = Some(s);
            self.emit(Event::Power(s));
        }
    }

    /// Retries opening ConsentStore keys that could not be watched. Returns whether any opened.
    fn retry_privacy_keys(&mut self) -> bool {
        self.reg_watcher.as_mut().is_some_and(|r| r.retry_missing())
    }

    fn refresh_privacy(&mut self) {
        let s = privacy::read_privacy();
        if self.last_privacy != Some(s) {
            self.last_privacy = Some(s);
            self.emit(Event::Privacy(s));
        }
    }

    fn start(&mut self) {
        self.enumerator = audio::create_enumerator();
        if let Some(en) = &self.enumerator {
            let client: IMMNotificationClient = DeviceClient { waker: self.waker.clone() }.into();
            // SAFETY: registered here, unregistered in `stop`.
            if unsafe { en.RegisterEndpointNotificationCallback(&client) }.is_ok() {
                self.dev_client = Some(client);
            }
            self.attached = Attached::new(en, &self.waker, self.epoch);
            let scan = audio::scan(en);
            self.bt_connected = scan.bluetooth_names(); // baseline: no events at start
            let state = audio::audio_state_from(en, &scan);
            self.last_audio = Some(state.clone());
            self.emit(Event::Audio(state));
        } else {
            // Core Audio unavailable: the initial Audio event is still emitted (empty state).
            let state = AudioState {
                default_output: None,
                outputs: Vec::new(),
                volume: 0.0,
                muted: false,
            };
            self.last_audio = Some(state.clone());
            self.emit(Event::Audio(state));
        }
        self.power_watcher = PowerWatcher::new();
        self.refresh_power();
        self.reg_watcher = ConsentRegWatcher::new();
        self.refresh_privacy();
    }

    fn stop(&mut self) {
        self.hud_window = None;
        self.attached = None;
        if let (Some(en), Some(c)) = (&self.enumerator, &self.dev_client) {
            // SAFETY: unregisters the client registered in `start`.
            let _ = unsafe { en.UnregisterEndpointNotificationCallback(c) };
        }
        self.dev_client = None;
        self.enumerator = None;
        self.reg_watcher = None;
        self.power_watcher = None;
    }
}

/// Drains the thread's message queue so the power window's procedure runs.
fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: standard peek / dispatch loop on this thread's queue.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn wait_ms(deadline: Option<Instant>, now: Instant) -> u32 {
    match deadline {
        None => u32::MAX, // INFINITE
        Some(d) => {
            let left = d.saturating_duration_since(now);
            // Round up so the wake lands on or after the deadline.
            (left.as_micros().div_ceil(1000)).min(u32::MAX as u128 - 1) as u32
        }
    }
}

pub(crate) fn run(rx: Receiver<Msg>, waker: Arc<Waker>, sink: EventSink) {
    let _com = ComGuard::new();
    let mut w = Worker::new(sink, waker.clone());
    w.start();

    let mut dirty = Dirty::default();
    let mut settle_at: Option<Instant> = None;
    let mut power_recheck_at: Option<Instant> = None;
    let mut next_load: Option<Instant> = None;
    let mut privacy_retry_at: Option<Instant> = None;

    'outer: loop {
        let now = Instant::now();
        // Only while some ConsentStore key is not being watched: at most one retry a minute.
        if w.reg_watcher.as_ref().is_some_and(|r| r.has_missing()) {
            privacy_retry_at.get_or_insert(now + PRIVACY_KEY_RETRY);
        } else {
            privacy_retry_at = None;
        }
        let deadline = [settle_at, power_recheck_at, next_load, privacy_retry_at]
            .into_iter()
            .flatten()
            .min();
        let mut handles = vec![waker.handle()];
        if let Some(r) = &w.reg_watcher {
            r.push_events(&mut handles);
        }
        // SAFETY: `handles` are valid for the call; QS_ALLINPUT wakes for the power window.
        let _ = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&handles),
                wait_ms(deadline, now),
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        // Whatever woke us, consume every signaled registry event (each re-arms only its own
        // key); several keys can fire together and the wait returns just one index.
        if w.reg_watcher.as_mut().is_some_and(|r| r.take_signaled()) {
            dirty.privacy = true;
        }
        if privacy_retry_at.is_some_and(|t| Instant::now() >= t) {
            privacy_retry_at = None;
            if w.retry_privacy_keys() {
                dirty.privacy = true; // state may have changed while the key was unwatched
            }
        }

        pump_messages();
        let (power_changed, resumed) = power::take_flags();
        if power_changed {
            dirty.power = true;
        }
        if resumed {
            // Device lists and camera / mic state may have changed while asleep, and the
            // endpoint we are attached to may have been recreated: drop it so the next
            // device refresh attaches a fresh one.
            w.attached = None;
            dirty.devices = true;
            dirty.privacy = true;
            w.devices_quiet_until = Some(Instant::now() + DEVICE_QUIET_AFTER_RESUME);
        }
        w.on_hud_signals(huds::take_signals(), Instant::now(), &mut dirty);

        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Volume { epoch, level, muted, own } => w.on_volume(epoch, level, muted, own),
                Msg::Devices => dirty.devices = true,
                Msg::SetLoad(true) => {
                    if next_load.is_none() {
                        w.sampler.reset();
                        next_load = Some(Instant::now() + LOAD_INTERVAL);
                    }
                }
                Msg::SetLoad(false) => next_load = None,
                Msg::SetSystemHuds(on) => w.set_system_huds(on),
                Msg::Stop => break 'outer,
            }
        }

        let now = Instant::now();
        if dirty.any() && settle_at.is_none() {
            settle_at = Some(now + SETTLE);
        }
        if settle_at.is_some_and(|t| now >= t) {
            settle_at = None;
            let d = std::mem::take(&mut dirty);
            if d.devices {
                w.refresh_devices();
            }
            if d.privacy {
                // Any privacy event is a good moment to retry keys that failed to open.
                w.retry_privacy_keys();
                w.refresh_privacy();
            }
            if d.brightness {
                w.refresh_brightness();
            }
            if d.power {
                w.refresh_power();
                power_recheck_at = Some(Instant::now() + POWER_RECHECK);
            }
        }
        if power_recheck_at.is_some_and(|t| now >= t) {
            power_recheck_at = None;
            w.refresh_power();
        }
        if let Some(t) = next_load {
            if now >= t {
                let s = w.sampler.sample();
                w.emit(Event::Load(s));
                next_load = Some((t + LOAD_INTERVAL).max(Instant::now()));
            }
        }
    }
    w.stop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::{AudioDevice, AudioDeviceKind};
    use std::sync::Mutex;

    fn collecting_sink() -> (EventSink, Arc<Mutex<Vec<Event>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let e = events.clone();
        let sink: EventSink = Arc::new(move |ev| e.lock().unwrap().push(ev));
        (sink, events)
    }

    /// A worker with a known audio state and no COM objects, for the pure event logic.
    fn worker(volume: f32, muted: bool) -> (Worker, Arc<Mutex<Vec<Event>>>) {
        let (sink, events) = collecting_sink();
        let (waker, _rx) = Waker::new().expect("wake event");
        let mut w = Worker::new(sink, waker);
        w.epoch = 3;
        w.last_audio = Some(AudioState {
            default_output: Some(1),
            outputs: vec![AudioDevice {
                id: 1,
                name: "Speakers".into(),
                kind: AudioDeviceKind::BuiltInSpeaker,
            }],
            volume,
            muted,
        });
        (w, events)
    }

    #[test]
    fn others_volume_change_emits_audio_then_hud() {
        let (mut w, events) = worker(0.30, false);
        w.on_volume(3, 0.45, false, false);
        let ev = events.lock().unwrap();
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert!(matches!(&ev[0], Event::Audio(a) if (a.volume - 0.45).abs() < 1e-6 && !a.muted));
        assert!(matches!(
            &ev[1],
            Event::Hud(h) if h.kind == HudKind::Volume && (h.level - 0.45).abs() < 1e-6 && !h.muted
        ));
    }

    #[test]
    fn mute_by_others_shows_hud_with_muted() {
        let (mut w, events) = worker(0.30, false);
        w.on_volume(3, 0.30, true, false);
        let ev = events.lock().unwrap();
        assert!(matches!(&ev[0], Event::Audio(a) if a.muted));
        assert!(matches!(&ev[1], Event::Hud(h) if h.muted && (h.level - 0.30).abs() < 1e-6));
    }

    #[test]
    fn own_change_updates_audio_but_not_hud() {
        // The app already shows its own HUD for its own changes.
        let (mut w, events) = worker(0.30, false);
        w.on_volume(3, 0.40, false, true);
        let ev = events.lock().unwrap();
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert!(matches!(&ev[0], Event::Audio(a) if (a.volume - 0.40).abs() < 1e-6));
    }

    #[test]
    fn stale_or_unchanged_notifications_are_dropped() {
        let (mut w, events) = worker(0.30, false);
        w.on_volume(2, 0.90, false, false); // previous attachment
        w.on_volume(3, 0.30, false, false); // same state
        w.on_volume(3, 0.30 + 1e-7, false, false); // float noise
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn volume_is_clamped() {
        let (mut w, events) = worker(0.30, false);
        w.on_volume(3, 1.7, false, false);
        let ev = events.lock().unwrap();
        assert!(matches!(&ev[1], Event::Hud(h) if h.level == 1.0));
    }

    fn signals(lock_keys: bool, devices: &[(&str, bool)]) -> Signals {
        Signals {
            lock_keys,
            brightness: false,
            devices: devices.iter().map(|(id, c)| (id.to_string(), *c)).collect(),
        }
    }

    #[test]
    fn hud_signals_are_ignored_while_off() {
        let (mut w, events) = worker(0.3, false);
        let mut dirty = Dirty::default();
        let sig = signals(true, &[(r"USB\VID_FFFE&PID_0001\X", true)]);
        w.on_hud_signals(sig, Instant::now(), &mut dirty);
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn usb_arrival_and_removal_use_the_same_name() {
        let (mut w, events) = worker(0.3, false);
        w.set_system_huds(true);
        let id = r"USB\VID_FFFE&PID_0001\NOPE";
        let mut dirty = Dirty::default();
        w.on_hud_signals(signals(false, &[(id, true)]), Instant::now(), &mut dirty);
        w.usb_names.insert(id.to_string(), "Cached Name".into()); // as if renamed meanwhile
        w.on_hud_signals(signals(false, &[(id, false)]), Instant::now(), &mut dirty);
        let ev = events.lock().unwrap();
        assert!(matches!(&ev[0], Event::Device(d)
            if d.connected && d.name == "USB device (FFFE:0001)" && d.kind == DeviceKind::Usb));
        assert!(matches!(&ev[1], Event::Device(d) if !d.connected && d.name == "Cached Name"));
        assert!(w.usb_names.is_empty());
    }

    #[test]
    fn usb_events_are_quiet_right_after_resume() {
        let (mut w, events) = worker(0.3, false);
        w.set_system_huds(true);
        let now = Instant::now();
        w.devices_quiet_until = Some(now + Duration::from_secs(5));
        let mut dirty = Dirty::default();
        let id = r"USB\VID_FFFE&PID_0001\Q";
        w.on_hud_signals(signals(false, &[(id, true)]), now, &mut dirty);
        assert!(events.lock().unwrap().is_empty());
        let later = now + Duration::from_secs(6);
        w.on_hud_signals(signals(false, &[(id, false)]), later, &mut dirty);
        assert_eq!(events.lock().unwrap().len(), 1);
    }

    #[test]
    fn enabling_huds_sets_baselines_without_events() {
        let (mut w, events) = worker(0.3, false);
        w.set_system_huds(true);
        let mut dirty = Dirty::default();
        // Unchanged lock state: nothing to report.
        w.on_hud_signals(signals(true, &[]), Instant::now(), &mut dirty);
        w.refresh_brightness();
        assert!(events.lock().unwrap().is_empty());
        w.set_system_huds(false);
        assert!(w.hud_window.is_none() && w.last_brightness.is_none());
    }

    #[test]
    fn wait_timeout_rounds_up_to_whole_milliseconds() {
        let now = Instant::now();
        assert_eq!(wait_ms(None, now), u32::MAX);
        assert_eq!(wait_ms(Some(now), now), 0);
        assert_eq!(wait_ms(Some(now - Duration::from_secs(1)), now), 0);
        assert_eq!(wait_ms(Some(now + Duration::from_micros(1)), now), 1);
        assert_eq!(wait_ms(Some(now + Duration::from_micros(1500)), now), 2);
        assert_eq!(wait_ms(Some(now + Duration::from_secs(2)), now), 2000);
    }
}
