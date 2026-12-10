//! System observers for 22nd Dynamic: power, CPU/RAM load, camera/mic in-use,
//! audio outputs + volume, Bluetooth audio connect/disconnect, fullscreen detection.
//!
//! Everything is event-driven and runs off the main thread:
//!
//! - **`dyn-mac-system-runloop`** thread: owns a CFRunLoop hosting the IOKit power-source
//!   notification and IOBluetooth connect/disconnect notifications.
//! - **`dyn-mac-system-worker`** thread: receives CoreAudio / CoreMediaIO property-listener
//!   pings, coalesces them, re-reads state and emits only on change. It also samples
//!   CPU/RAM every 2 s (the first 0.25 s after it turns on), but only while [`SystemMonitor::set_load_sampling`] is on;
//!   otherwise it blocks, so idle CPU is ~0. With the hot process alert on it also wakes
//!   every 10 s for a few `proc_pid_rusage` reads ([`SystemMonitor::set_hot_process`]).
//!
//! Each observer emits its current state once at start, then on change.

// AppKit / CoreAudio / IOKit: macOS only. Empty on other targets so the
// workspace (which also holds the Windows app) checks everywhere.
#![cfg(target_os = "macos")]

mod audio;
mod awake;
mod bluetooth;
mod calendar;
mod camera;
mod capture;
mod cf;
mod downloads;
mod ffi;
mod fullscreen;
mod hotkey;
mod load;
pub mod mixer;
mod power;
mod procs;
mod runloop;
mod worker;

pub use audio::mic_in_use;
pub use audio::{output_volume, read_audio_state, set_default_output, set_muted, set_volume, AudioError};
pub use awake::KeepAwake;
pub use bluetooth::BluetoothStatus;
pub use calendar::CalendarWatch;
pub use camera::camera_in_use;
pub use capture::app_for_pid;
pub use downloads::{downloads_dir, DownloadWatcher};
pub use fullscreen::{display_bounds, is_fullscreen_app_active, is_fullscreen_for_pid, windows_of};
pub use hotkey::GlobalHotkey;
pub use mixer::AppVolumeMixer;
pub use power::read_power_state;

use dyn_core::EventSink;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use worker::Msg;

/// Owns the observer threads. Dropping it unregisters all listeners and joins threads.
pub struct SystemMonitor {
    tx: Sender<Msg>,
    worker: Option<JoinHandle<()>>,
    runloop: Option<runloop::RunLoopThread>,
    bt_status: Arc<Mutex<BluetoothStatus>>,
}

impl SystemMonitor {
    /// Starts all observers. Emits initial `Power`, `Audio` and `Privacy` events right
    /// away; `Bluetooth` only on later connect/disconnect; `Load` only while enabled.
    ///
    /// Raw system alerts (`Event::Notice`, after a first reading that is the baseline):
    /// `MicMuted` when the default input's mute toggles (devices with a mute control),
    /// `Network` when reachability of the default route changes, `ChargingWatts` (the
    /// adapter's rating) when the charger is plugged in. Output-changed and low / full
    /// battery alerts are derived from `Audio` / `Power` by `dyn_core::notice::gated`.
    pub fn start(sink: EventSink) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = worker::ListenerCtx::leak(tx.clone());
        let wsink = sink.clone();
        let worker = std::thread::Builder::new()
            .name("dyn-mac-system-worker".into())
            .spawn(move || worker::run(rx, wsink, ctx))
            .expect("spawn dyn-mac-system-worker");
        let bt_status = Arc::new(Mutex::new(BluetoothStatus::Starting));
        let runloop = runloop::RunLoopThread::spawn(sink, bt_status.clone());
        Self {
            tx,
            worker: Some(worker),
            runloop: Some(runloop),
            bt_status,
        }
    }

    /// Turns periodic CPU/RAM sampling (every 2 s, `Event::Load`) on or off.
    /// The first sample arrives about 0.25 s after enabling.
    pub fn set_load_sampling(&self, on: bool) {
        let _ = self.tx.send(Msg::SetLoad(on));
    }

    /// Turns the hot process alert (`Event::HotProcess`) on with these
    /// thresholds, or off (`None`). While on, the worker wakes every
    /// `dyn_core::hot::TICK_SECS` for a handful of `proc_pid_rusage` reads
    /// (all processes every `SCAN_EVERY`-th tick); off, it does nothing.
    pub fn set_hot_process(&self, cfg: Option<dyn_core::hot::HotConfig>) {
        let _ = self.tx.send(Msg::SetHot(cfg));
    }

    /// Whether Bluetooth notifications are running, and why not if they aren't.
    pub fn bluetooth_status(&self) -> BluetoothStatus {
        *self.bt_status.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// See [`set_default_output`].
    pub fn set_default_output(&self, id: u32) -> Result<(), AudioError> {
        audio::set_default_output(id)
    }

    /// See [`set_volume`].
    pub fn set_volume(&self, v: f32) -> Result<(), AudioError> {
        audio::set_volume(v)
    }

    /// See [`set_muted`].
    pub fn set_muted(&self, m: bool) -> Result<(), AudioError> {
        audio::set_muted(m)
    }
}

impl Drop for SystemMonitor {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        drop(self.runloop.take());
    }
}
