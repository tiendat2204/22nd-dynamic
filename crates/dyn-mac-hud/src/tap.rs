//! Event-tap thread (decides pass / swallow, must stay fast) and the action
//! worker thread (talks to CoreAudio / DisplayServices / CoreBrightness).

use crate::brightness::DisplayServices;
use crate::decode::*;
use crate::ffi::*;
use crate::keyboard::KeyboardBacklight;
use crate::{volume, HudError};
use dyn_core::{Event, EventSink, HudKind};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::Duration;

/// In report-only mode macOS applies the change after our callback returns;
/// wait a little before reading the new level.
const REPORT_DELAY: Duration = Duration::from_millis(60);
/// How often the worker re-checks brightness availability (display hot-plug).
const REPROBE_EVERY: Duration = Duration::from_secs(5);

pub(crate) struct Shared {
    pub swallow: AtomicBool,
    pub can_swallow: AtomicBool,
    pub stop: AtomicBool,
    pub brightness_ok: AtomicBool,
    pub keyboard_ok: AtomicBool,
    /// Report Caps Lock toggles (`set_caps_lock_hud`).
    pub caps_lock_hud: AtomicBool,
}

impl Shared {
    pub fn new(swallow: bool) -> Self {
        Self {
            swallow: AtomicBool::new(swallow),
            can_swallow: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            brightness_ok: AtomicBool::new(false),
            keyboard_ok: AtomicBool::new(false),
            caps_lock_hud: AtomicBool::new(false),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Job {
    key: HudKey,
    fine: bool,
    /// `true`: we perform the change (event swallowed). `false`: macOS performs it, we only report.
    perform: bool,
}

// ------------------------------------------------------------------ tap thread

struct TapCtx {
    port: CFMachPortRef,
    shared: Arc<Shared>,
    jobs: Sender<Job>,
    /// Whether the last key-down of each key was swallowed, so its key-up matches.
    swallowed_down: [bool; HudKey::ALL.len()],
    sink: EventSink,
    /// Caps Lock state as of the last `flagsChanged` (seeded at start).
    caps: Option<bool>,
}

/// Current Caps Lock state of the HID system.
pub(crate) fn caps_lock_now() -> bool {
    // SAFETY: plain query.
    caps_lock_on(unsafe { CGEventSourceFlagsState(kCGEventSourceStateHIDSystemState) })
}

pub(crate) struct TapStarted {
    pub run_loop: usize,
    pub can_swallow: bool,
}

/// Reads `subtype` / `data1` of an `NX_SYSDEFINED` CGEvent via `NSEvent`.
///
/// # Safety
/// `ev` must be a valid CGEvent.
unsafe fn sysdefined_fields(ev: CGEventRef) -> Option<(i16, i64)> {
    autoreleasepool(|| {
        let cls = objc_getClass(c"NSEvent".as_ptr());
        if cls.is_null() {
            return None;
        }
        let ns: Id = msg!(cls, sel(c"eventWithCGEvent:"), ev => CGEventRef; -> Id);
        if ns.is_null() {
            return None;
        }
        let ty: usize = msg!(ns, sel(c"type"); -> usize);
        if ty != NX_SYSDEFINED as usize {
            return None;
        }
        let subtype: i16 = msg!(ns, sel(c"subtype"); -> i16);
        let data1: isize = msg!(ns, sel(c"data1"); -> isize);
        Some((subtype, data1 as i64))
    })
}

impl TapCtx {
    /// Returns `true` to swallow the event.
    fn handle(&mut self, key: HudKey, aux: AuxKey, flags: u64) -> bool {
        let idx = key.index();
        if !aux.down {
            return std::mem::take(&mut self.swallowed_down[idx]);
        }
        if is_system_combo(flags) {
            self.swallowed_down[idx] = false;
            return false;
        }
        let available = match key.kind() {
            HudKind::Volume => volume::controllable(),
            HudKind::Brightness => self.shared.brightness_ok.load(Relaxed),
            HudKind::KeyboardBacklight => self.shared.keyboard_ok.load(Relaxed),
            HudKind::CapsLock | HudKind::NumLock => false,
        };
        let swallow = available
            && self.shared.can_swallow.load(Relaxed)
            && self.shared.swallow.load(Relaxed);
        self.swallowed_down[idx] = swallow;
        // Holding mute auto-repeats; only the first press toggles.
        let act = available && !(key == HudKey::Mute && aux.repeat);
        if act {
            let _ = self.jobs.send(Job { key, fine: is_fine(flags), perform: swallow });
        }
        swallow
    }

    /// `flagsChanged`: report a Caps Lock flip. Never swallows.
    fn flags_changed(&mut self, flags: u64) {
        if let Some(h) = caps_lock_transition(&mut self.caps, flags) {
            if self.shared.caps_lock_hud.load(Relaxed) {
                (self.sink)(Event::Hud(h));
            }
        }
    }
}

unsafe extern "C" fn tap_callback(
    _proxy: CGEventTapProxy,
    ty: u32,
    ev: CGEventRef,
    user: *mut c_void,
) -> CGEventRef {
    let ctx = user.cast::<TapCtx>();
    if ty == kCGEventTapDisabledByTimeout || ty == kCGEventTapDisabledByUserInput {
        // SAFETY: ctx is live for the whole run loop; port set before enabling.
        let port = unsafe { (*ctx).port };
        if !port.is_null() {
            unsafe { CGEventTapEnable(port, true) };
        }
        return ev;
    }
    if ty == FLAGS_CHANGED && !ev.is_null() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: valid event; only the tap thread touches ctx.
            unsafe { (*ctx).flags_changed(CGEventGetFlags(ev)) }
        }));
        return ev;
    }
    if ty != NX_SYSDEFINED || ev.is_null() {
        return ev;
    }
    let swallow = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ev is the live event handed to us by the tap.
        let (subtype, data1) = unsafe { sysdefined_fields(ev) }?;
        if subtype != AUX_CONTROL_BUTTONS {
            return None;
        }
        let aux = decode_aux(data1);
        let key = HudKey::from_code(aux.code)?;
        // SAFETY: valid event.
        let flags = unsafe { CGEventGetFlags(ev) };
        // SAFETY: only the tap thread touches ctx.
        Some(unsafe { (*ctx).handle(key, aux, flags) })
    }))
    .ok()
    .flatten()
    .unwrap_or(false);
    if swallow {
        std::ptr::null_mut()
    } else {
        ev
    }
}

/// Body of the tap thread: create the tap, report the outcome, run until stopped.
pub(crate) fn run_tap(
    shared: Arc<Shared>,
    jobs: Sender<Job>,
    sink: EventSink,
    swallow_requested: bool,
    started: SyncSender<Result<TapStarted, HudError>>,
) {
    let ctx = Box::into_raw(Box::new(TapCtx {
        port: std::ptr::null_mut(),
        shared: shared.clone(),
        jobs,
        swallowed_down: [false; HudKey::ALL.len()],
        sink,
        caps: Some(caps_lock_now()),
    }));
    let mask = (1u64 << NX_SYSDEFINED) | (1u64 << FLAGS_CHANGED);
    let create = |opt| unsafe {
        // SAFETY: callback/ctx stay valid until the tap is invalidated below.
        CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, opt, mask, tap_callback, ctx.cast())
    };
    let mut port = create(kCGEventTapOptionDefault);
    let mut can_swallow = true;
    if port.is_null() && !swallow_requested {
        // Input Monitoring alone allows a listen-only tap: report, never swallow.
        port = create(kCGEventTapOptionListenOnly);
        can_swallow = false;
    }
    if port.is_null() {
        // SAFETY: tap was never created, so nothing else references ctx.
        drop(unsafe { Box::from_raw(ctx) });
        let _ = started.send(Err(HudError::TapCreate {
            accessibility: crate::accessibility_trusted(false),
            input_monitoring: crate::input_monitoring_granted(),
        }));
        return;
    }
    shared.can_swallow.store(can_swallow, Relaxed);
    // SAFETY: standard CFMachPort / CFRunLoop plumbing on this thread's run loop.
    unsafe {
        (*ctx).port = port;
        let src = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
        let rl = CFRunLoopGetCurrent();
        CFRunLoopAddSource(rl, src, kCFRunLoopCommonModes);
        CGEventTapEnable(port, true);
        CFRetain(rl as CFTypeRef); // released by HudInterceptor::drop
        let _ = started.send(Ok(TapStarted { run_loop: rl as usize, can_swallow }));

        while !shared.stop.load(Relaxed) {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, 1.0, 0);
        }

        CGEventTapEnable(port, false);
        CFRunLoopRemoveSource(rl, src, kCFRunLoopCommonModes);
        CFMachPortInvalidate(port);
        CFRelease(src as CFTypeRef);
        CFRelease(port as CFTypeRef);
        drop(Box::from_raw(ctx)); // drops the job sender → worker exits
    }
}

// ------------------------------------------------------------------ worker thread

struct Backends {
    display: Option<DisplayServices>,
    keyboard: Option<KeyboardBacklight>,
}

impl Backends {
    fn probe(&self, shared: &Shared) {
        let b = self.display.as_ref().and_then(|d| d.read()).is_some();
        shared.brightness_ok.store(b, Relaxed);
        let k = self.keyboard.as_ref().and_then(|k| k.read()).is_some();
        shared.keyboard_ok.store(k, Relaxed);
    }

    fn perform(&self, job: Job) -> Option<dyn_core::HudState> {
        let step = step_size(job.fine);
        match (job.key.kind(), job.key.direction()) {
            (HudKind::Volume, None) => volume::toggle_mute(),
            (HudKind::Volume, Some(up)) => volume::step(up, step),
            (HudKind::Brightness, Some(up)) => self.display.as_ref()?.step(up, step),
            (HudKind::KeyboardBacklight, Some(up)) => self.keyboard.as_ref()?.step(up, step),
            _ => None,
        }
    }

    fn read(&self, kind: HudKind) -> Option<dyn_core::HudState> {
        match kind {
            HudKind::Volume => volume::read(),
            HudKind::Brightness => self.display.as_ref()?.read(),
            HudKind::KeyboardBacklight => self.keyboard.as_ref()?.read(),
            HudKind::CapsLock | HudKind::NumLock => None,
        }
    }
}

pub(crate) fn run_worker(
    jobs: Receiver<Job>,
    shared: Arc<Shared>,
    sink: EventSink,
    ready: SyncSender<()>,
) {
    let backends = Backends {
        display: DisplayServices::load(),
        keyboard: KeyboardBacklight::load(),
    };
    backends.probe(&shared);
    let _ = ready.send(());

    loop {
        let first = match jobs.recv_timeout(REPROBE_EVERY) {
            Ok(j) => j,
            Err(RecvTimeoutError::Timeout) => {
                backends.probe(&shared);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if !first.perform {
            std::thread::sleep(REPORT_DELAY);
        }
        // Coalesce whatever queued up meanwhile (key repeat).
        let batch: Vec<Job> = std::iter::once(first).chain(jobs.try_iter()).collect();
        let mut reports: Vec<HudKind> = Vec::new();
        for job in batch {
            let kind = job.key.kind();
            if job.perform {
                match backends.perform(job) {
                    Some(s) => sink(Event::Hud(s)),
                    // Swallowed but failed: stop swallowing this kind until it works again.
                    None => match kind {
                        HudKind::Brightness => shared.brightness_ok.store(false, Relaxed),
                        HudKind::KeyboardBacklight => shared.keyboard_ok.store(false, Relaxed),
                        HudKind::Volume | HudKind::CapsLock | HudKind::NumLock => {}
                    },
                }
            } else if !reports.contains(&kind) {
                reports.push(kind);
            }
        }
        if !reports.is_empty() && first.perform {
            std::thread::sleep(REPORT_DELAY);
        }
        for kind in reports {
            if let Some(s) = backends.read(kind) {
                sink(Event::Hud(s));
            }
        }
    }
}
