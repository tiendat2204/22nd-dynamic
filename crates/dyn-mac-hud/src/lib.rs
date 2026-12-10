//! System HUD replacement for 22nd Dynamic.
//!
//! [`HudInterceptor`] installs a session-level `CGEventTap` for `NX_SYSDEFINED`
//! aux-button events (volume up/down/mute, brightness up/down, keyboard
//! backlight up/down). On a key-down it performs the change itself (CoreAudio,
//! private `DisplayServices`, private CoreBrightness) and emits
//! [`Event::Hud`](dyn_core::Event::Hud). With swallowing on, the event is
//! dropped so the macOS HUD never appears; with it off, macOS handles the key
//! and we only report the resulting level.
//!
//! Keys we can't act on (brightness of a non-Apple external display, keyboard
//! backlight on a Mac without one, an output device without volume control)
//! are always passed through and never reported.
//!
//! The same tap also watches `flagsChanged` for Caps Lock and, while enabled
//! ([`HudInterceptor::set_caps_lock_hud`]), reports
//! [`HudKind::CapsLock`](dyn_core::HudKind::CapsLock) on/off (listen-only:
//! those events are never swallowed). Macs have no Num Lock.
//!
//! Requires Accessibility permission (see [`accessibility_trusted`]); with only
//! Input Monitoring a listen-only tap is used and nothing can be swallowed.

// AppKit / CoreAudio / IOKit: macOS only. Empty on other targets so the
// workspace (which also holds the Windows app) checks everywhere.
#![cfg(target_os = "macos")]

mod brightness;
pub mod decode;
mod ffi;
mod keyboard;
mod tap;
mod volume;

use dyn_core::EventSink;
use std::fmt;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

pub use decode::HudKey;

/// Why the interceptor could not start.
#[derive(Debug)]
pub enum HudError {
    /// `CGEventTapCreate` returned NULL — almost always missing permission.
    TapCreate {
        /// `AXIsProcessTrusted` at the time of failure.
        accessibility: bool,
        /// `CGPreflightListenEventAccess` at the time of failure.
        input_monitoring: bool,
    },
    /// A background thread could not be spawned or died during startup.
    Thread(String),
}

impl fmt::Display for HudError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HudError::TapCreate { accessibility, input_monitoring } => write!(
                f,
                "could not create the HUD key event tap (accessibility trusted: {accessibility}, \
                 input monitoring: {input_monitoring}); grant this app Accessibility in \
                 System Settings > Privacy & Security > Accessibility and restart it"
            ),
            HudError::Thread(e) => write!(f, "HUD interceptor thread failed: {e}"),
        }
    }
}

impl std::error::Error for HudError {}

/// Whether this process is trusted for Accessibility. With `prompt`, macOS
/// shows its "grant access" dialog if it isn't (once per process launch).
pub fn accessibility_trusted(prompt: bool) -> bool {
    use ffi::*;
    // SAFETY: CF objects built from system constants; dictionary released after use.
    unsafe {
        let key = kAXTrustedCheckOptionPrompt;
        let value = if prompt { kCFBooleanTrue } else { kCFBooleanFalse };
        let dict = CFDictionaryCreate(
            std::ptr::null(),
            &key,
            &value,
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        let trusted = AXIsProcessTrustedWithOptions(dict) != 0;
        if !dict.is_null() {
            CFRelease(dict);
        }
        trusted
    }
}

/// Whether Input Monitoring (listen-only event taps) is granted. Never prompts.
pub fn input_monitoring_granted() -> bool {
    // SAFETY: plain query.
    unsafe { ffi::CGPreflightListenEventAccess() }
}

/// Current level of one HUD channel, or `None` if this Mac can't control it
/// (e.g. brightness of a non-Apple external display, no keyboard backlight,
/// output device without volume control). Handy for UI and diagnostics.
pub fn read_level(kind: dyn_core::HudKind) -> Option<dyn_core::HudState> {
    use dyn_core::HudKind::*;
    match kind {
        Volume => volume::read(),
        Brightness => brightness::DisplayServices::load()?.read(),
        KeyboardBacklight => keyboard::KeyboardBacklight::load()?.read(),
        CapsLock => Some(dyn_core::HudState {
            kind: CapsLock,
            level: if tap::caps_lock_now() { 1.0 } else { 0.0 },
            muted: false,
        }),
        NumLock => None,
    }
}

/// Running HUD key interceptor. Dropping it removes the tap and stops its threads.
pub struct HudInterceptor {
    shared: Arc<tap::Shared>,
    run_loop: usize,
    can_swallow: bool,
    tap_thread: Option<JoinHandle<()>>,
    worker: Option<JoinHandle<()>>,
    /// Re-probes brightness when displays change.
    display_cb: Option<DisplayWatch>,
}

impl HudInterceptor {
    /// Installs the event tap on a dedicated run-loop thread.
    ///
    /// `swallow = true` replaces the system HUD (needs Accessibility; fails
    /// otherwise). `swallow = false` only reports; it falls back to a
    /// listen-only tap when just Input Monitoring is granted.
    pub fn start(sink: EventSink, swallow: bool) -> Result<Self, HudError> {
        let shared = Arc::new(tap::Shared::new(swallow));
        let (job_tx, job_rx) = mpsc::channel();
        // Display changes re-probe brightness (no timed re-probe).
        let display_tx = job_tx.clone();

        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let s = shared.clone();
        let tap_sink = sink.clone();
        let worker = std::thread::Builder::new()
            .name("dyn-mac-hud-worker".into())
            .spawn(move || tap::run_worker(job_rx, s, sink, ready_tx))
            .map_err(|e| HudError::Thread(e.to_string()))?;
        // Backends probed → availability flags are meaningful before the first key.
        let _ = ready_rx.recv_timeout(Duration::from_secs(2));

        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let s = shared.clone();
        let tap_thread = match std::thread::Builder::new()
            .name("dyn-mac-hud-tap".into())
            .spawn(move || tap::run_tap(s, job_tx, tap_sink, swallow, started_tx))
        {
            Ok(t) => t,
            Err(e) => {
                // job_tx was moved into the failed closure and dropped → worker exits.
                drop(display_tx);
                let _ = worker.join();
                return Err(HudError::Thread(e.to_string()));
            }
        };

        match started_rx.recv() {
            Ok(Ok(started)) => {
                // The macOS 27.2 OSD sits under the menu-bar icon and shows for
                // keyboard changes only: a swallowed key never reaches it. One
                // line so a hand check can tell what this run does.
                if shared.verify || tap::debug() {
                    eprintln!(
                        "22nd Dynamic: HUD tap up: macOS 27.2+ menu-bar OSD {}, swallow requested {swallow}, \
                         can swallow {}, self-check {}",
                        shared.verify,
                        started.can_swallow,
                        if shared.verify && swallow { "on" } else { "off" },
                    );
                }
                let display_cb = DisplayWatch::register(display_tx);
                Ok(Self {
                    shared,
                    run_loop: started.run_loop,
                    can_swallow: started.can_swallow,
                    tap_thread: Some(tap_thread),
                    worker: Some(worker),
                    display_cb,
                })
            }
            Ok(Err(e)) => {
                drop(display_tx);
                let _ = tap_thread.join();
                let _ = worker.join();
                Err(e)
            }
            Err(_) => {
                drop(display_tx);
                let _ = tap_thread.join();
                let _ = worker.join();
                Err(HudError::Thread("event tap thread exited during startup".into()))
            }
        }
    }

    /// Turns swallowing on / off at runtime. No effect on a listen-only tap
    /// (see [`can_swallow`](Self::can_swallow)).
    pub fn set_swallow(&self, on: bool) {
        self.shared.swallow.store(on, Relaxed);
    }

    /// Turns the Caps Lock HUD on / off (default off). When on, every Caps Lock
    /// toggle emits `Event::Hud` with [`HudKind::CapsLock`](dyn_core::HudKind::CapsLock),
    /// `level` 1.0 = on / 0.0 = off. The key itself is never swallowed.
    pub fn set_caps_lock_hud(&self, on: bool) {
        self.shared.caps_lock_hud.store(on, Relaxed);
    }

    /// Whether the tap may drop events (`false` = listen-only, Input Monitoring only).
    pub fn can_swallow(&self) -> bool {
        self.can_swallow
    }
}

/// The display-reconfiguration callback's registration: its boxed sender
/// (the `userInfo`). Registered on the calling (main) thread, whose run loop
/// delivers the callbacks.
struct DisplayWatch(*mut mpsc::Sender<tap::Msg>);

unsafe extern "C" fn display_changed(_display: ffi::CGDirectDisplayID, flags: u32, user: *mut std::ffi::c_void) {
    if flags & ffi::kCGDisplayBeginConfigurationFlag != 0 || user.is_null() {
        return;
    }
    // SAFETY: `user` is the box `DisplayWatch` owns; removed before it is freed.
    let tx = unsafe { &*user.cast::<mpsc::Sender<tap::Msg>>() };
    let _ = tx.send(tap::Msg::Reprobe);
}

impl DisplayWatch {
    fn register(tx: mpsc::Sender<tap::Msg>) -> Option<DisplayWatch> {
        let user = Box::into_raw(Box::new(tx));
        // SAFETY: plain registration; `user` lives until `Drop` removes it.
        let err = unsafe { ffi::CGDisplayRegisterReconfigurationCallback(display_changed, user.cast()) };
        if err != 0 {
            // SAFETY: not registered, so nothing else holds it.
            drop(unsafe { Box::from_raw(user) });
            eprintln!("22nd Dynamic: display change callback not registered ({err}); brightness is probed at start only");
            return None;
        }
        Some(DisplayWatch(user))
    }
}

impl Drop for DisplayWatch {
    fn drop(&mut self) {
        // SAFETY: same pair as registered; afterwards nothing references the box.
        unsafe {
            ffi::CGDisplayRemoveReconfigurationCallback(display_changed, self.0.cast());
            drop(Box::from_raw(self.0));
        }
    }
}

/// The running macOS is at least `major.minor`.
pub fn macos_at_least(major: u32, minor: u32) -> bool {
    use ffi::*;
    let want = OsVersion { major: major as isize, minor: minor as isize, patch: 0 };
    // SAFETY: NSProcessInfo exists on every supported macOS; the selector
    // takes the struct by value (a plain C call through objc_msgSend).
    autoreleasepool(|| unsafe {
        let cls = objc_getClass(c"NSProcessInfo".as_ptr());
        if cls.is_null() {
            return false;
        }
        let info: Id = msg!(cls, sel(c"processInfo"); -> Id);
        if info.is_null() {
            return false;
        }
        msg!(info, sel(c"isOperatingSystemAtLeastVersion:"), want => OsVersion; -> i8) != 0
    })
}

impl Drop for HudInterceptor {
    fn drop(&mut self) {
        // First: the callback's sender keeps the worker's channel open.
        self.display_cb = None;
        self.shared.stop.store(true, Relaxed);
        let rl = self.run_loop as ffi::CFRunLoopRef;
        // SAFETY: rl was retained by the tap thread; CFRunLoopStop/WakeUp are thread-safe.
        unsafe {
            ffi::CFRunLoopStop(rl);
            ffi::CFRunLoopWakeUp(rl);
        }
        if let Some(t) = self.tap_thread.take() {
            let _ = t.join();
        }
        // SAFETY: balances the CFRetain in run_tap.
        unsafe { ffi::CFRelease(rl as ffi::CFTypeRef) };
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
