#![cfg(windows)]
//! System observers for 22nd Dynamic on Windows: power, CPU/RAM load, camera/mic in use,
//! audio outputs + volume, Bluetooth audio connect/disconnect, fullscreen detection and
//! start-with-Windows. Mirrors the API of the macOS `dyn_mac_system` crate.
//!
//! Everything is event-driven and runs off the main thread, on one worker thread
//! (`dyn-win-system`):
//!
//! - Core Audio: an `IAudioEndpointVolumeCallback` on the default render endpoint reports
//!   volume / mute changes made by anyone (`Audio` + `Hud`; this app's own `set_volume` /
//!   `set_muted` produce `Audio` only, the app shows its own HUD for those); an
//!   `IMMNotificationClient` reports device add / remove / state / default changes (and
//!   drives Bluetooth connect / disconnect).
//! - Power: a hidden message-only window receives `WM_POWERBROADCAST` (AC/DC source,
//!   battery percentage, suspend/resume).
//! - Privacy: `RegNotifyChangeKeyValue` on the CapabilityAccessManager ConsentStore keys (one
//!   event per key; keys that fail to open are retried).
//! - Load: CPU/RAM every 2 s, only while [`SystemMonitor::set_load_sampling`] is on; the
//!   thread otherwise blocks in the kernel, so idle CPU is ~0.
//!
//! - System HUDs (off until [`SystemMonitor::set_system_huds`]): Caps / Num Lock through a
//!   listen-only Raw Input keyboard sink, laptop panel brightness through power-setting
//!   notifications, USB device arrival / removal through `WM_DEVICECHANGE`, all on one hidden
//!   message-only window that exists only while enabled.
//!
//! - Visualizer: [`SpectrumMonitor`] (its own thread) captures the default output through WASAPI
//!   loopback and emits `Spectrum` bands at most ~30 Hz, only while active.
//!
//! Each observer emits its current state once at start, then on change.

mod audio;
mod awake;
mod bluetooth;
mod brightness;
mod calendar;
pub mod classify;
mod devices;
mod downloads;
mod focus;
mod fullscreen;
mod hotkey;
mod huds;
mod load;
mod lockkeys;
mod mixer;
mod network;
#[doc(hidden)]
pub mod osd;
mod power;
mod privacy;
mod spectrum;
mod startup;
mod volkeys;
mod worker;

pub use audio::{list_output_devices, read_audio_state, read_volume, set_default_output, set_muted, set_volume};
pub use awake::KeepAwake;
pub use brightness::read_laptop_brightness;
pub use calendar::{has_package_identity, CalendarWatch};
pub use downloads::{downloads_dir, DownloadWatcher};
pub use focus::{focus_active, FocusWatch};
pub use fullscreen::is_fullscreen_app_active;
pub use hotkey::GlobalHotkey;
pub use mixer::AudioMixer;
pub use osd::{osd_guard, restore_windows_osd, GUARD_FLAG as OSD_GUARD_FLAG};
pub use power::read_power_state;
pub use spectrum::SpectrumMonitor;
pub use startup::{is_start_with_windows, set_start_with_windows};

use dyn_core::EventSink;
use std::sync::Arc;
use std::thread::JoinHandle;
use worker::{Msg, Waker};

/// Owns the worker thread. Dropping it unregisters all listeners and joins the thread.
pub struct SystemMonitor {
    waker: Arc<Waker>,
    worker: Option<JoinHandle<()>>,
}

impl SystemMonitor {
    /// Starts all observers. Emits initial `Power`, `Audio` and `Privacy` events right away
    /// (from the worker thread); `Bluetooth` only on later connect / disconnect; `Load` only
    /// while enabled.
    ///
    /// Raw system alerts (`Event::Notice`, after a first reading that is the baseline):
    /// `MicMuted` when the default microphone is muted / unmuted, `Network` when the
    /// connectivity hint goes from / to internet (settled 2 s), `ChargingWatts` a few
    /// seconds after the charger is plugged in (the battery's charge rate). Output-changed and
    /// low / full battery alerts are derived from `Audio` / `Power` by
    /// `dyn_core::notice::gated`.
    ///
    /// Volume / mute changes made by anyone else (volume keys, the Windows flyout, another
    /// app) emit `Audio` then `Hud`. Changes made through this crate's [`set_volume`] /
    /// [`set_muted`] emit `Audio` only: the caller shows its own HUD for those, as the macOS
    /// controller does for scroll-volume.
    ///
    /// # Panics
    /// If the OS refuses to create the wake event or the thread.
    pub fn start(sink: EventSink) -> Self {
        let (waker, rx) = Waker::new().expect("create wake event");
        volkeys::set_sink(Some(sink.clone()));
        let w = waker.clone();
        let worker = std::thread::Builder::new()
            .name("dyn-win-system".into())
            .spawn(move || worker::run(rx, w, sink))
            .expect("spawn dyn-win-system");
        Self { waker, worker: Some(worker) }
    }

    /// Turns periodic CPU/RAM sampling (every 2 s, `Event::Load`) on or off.
    /// The first sample arrives one interval after enabling.
    pub fn set_load_sampling(&self, on: bool) {
        self.waker.send(Msg::SetLoad(on));
    }

    /// Turns the system HUD sources on or off (default off; off costs nothing):
    /// - `Event::Hud` with `HudKind::CapsLock` / `HudKind::NumLock` (`level` 1.0 = on,
    ///   0.0 = off) on every toggle;
    /// - `Event::Hud` with `HudKind::Brightness` when the built-in panel brightness changes
    ///   (laptops only; nothing on desktops);
    /// - `Event::Device` when a USB device is plugged in or removed (with its friendly name;
    ///   suppressed for a few seconds after resume).
    ///
    /// Enabling records the current state as a baseline and emits nothing by itself.
    pub fn set_system_huds(&self, on: bool) {
        self.waker.send(Msg::SetSystemHuds(on));
    }

    /// `system.replace_windows_osd`: hide Windows' own volume / brightness flyout while the
    /// island shows the HUD (default off). On starts a guard process (this exe with
    /// `--osd-guard <pid>`, which the host must answer with [`osd_guard`] before anything
    /// else) that restores the flyout if this process dies; off, or dropping the monitor,
    /// restores it and stops the guard. Only flyouts visible right after a volume or
    /// brightness change from someone else are touched. A volume key at 0 % / 100 % (no
    /// change, flyout regardless) is swallowed by a keyboard hook and emits `Hud` at the end.
    pub fn set_replace_windows_osd(&self, on: bool) {
        osd::set_replace_windows_osd(on);
    }

    /// See [`set_volume`].
    pub fn set_volume(&self, v: f32) -> Result<(), String> {
        audio::set_volume(v)
    }

    /// See [`set_muted`].
    pub fn set_muted(&self, m: bool) -> Result<(), String> {
        audio::set_muted(m)
    }
}

impl Drop for SystemMonitor {
    fn drop(&mut self) {
        self.waker.send(Msg::Stop);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        // Quit: Windows' flyout comes back and the guard stops.
        osd::set_replace_windows_osd(false);
        volkeys::set_sink(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::Event;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Starts the real monitor (read-only): initial Power / Privacy / Audio arrive right away,
    /// Load only after sampling is enabled and one interval has passed, and drop is prompt.
    #[test]
    fn monitor_emits_initial_state_then_load_on_demand() {
        let events: Arc<Mutex<Vec<(Instant, Event)>>> = Arc::default();
        let e = events.clone();
        let sink: EventSink = Arc::new(move |ev| e.lock().unwrap().push((Instant::now(), ev)));

        let mon = SystemMonitor::start(sink);
        let has = |f: fn(&Event) -> bool| events.lock().unwrap().iter().any(|(_, ev)| f(ev));

        let deadline = Instant::now() + Duration::from_secs(5);
        while !(has(|e| matches!(e, Event::Power(_)))
            && has(|e| matches!(e, Event::Privacy(_)))
            && has(|e| matches!(e, Event::Audio(_))))
        {
            assert!(Instant::now() < deadline, "no initial events: {:?}", events.lock().unwrap());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!has(|e| matches!(e, Event::Load(_))), "Load must stay off until enabled");

        let enabled = Instant::now();
        mon.set_load_sampling(true);
        let deadline = enabled + Duration::from_secs(6);
        let first_load = loop {
            let found = events.lock().unwrap().iter().find_map(|(t, e)| match e {
                Event::Load(l) => Some((*t, *l)),
                _ => None,
            });
            if let Some(f) = found {
                break f;
            }
            assert!(Instant::now() < deadline, "no Load sample within 6 s");
            std::thread::sleep(Duration::from_millis(20));
        };
        let after = first_load.0.duration_since(enabled);
        assert!(after >= Duration::from_millis(1500), "first sample came after {after:?}");
        assert!((0.0..=1.0).contains(&first_load.1.cpu));
        assert!(first_load.1.mem_total_bytes > 0);
        assert!(first_load.1.mem_used_bytes <= first_load.1.mem_total_bytes);

        let stop = Instant::now();
        drop(mon);
        assert!(stop.elapsed() < Duration::from_secs(1), "drop took {:?}", stop.elapsed());
    }
}
