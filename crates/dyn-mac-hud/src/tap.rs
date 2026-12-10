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
use std::sync::mpsc::{Receiver, Sender, SyncSender};
use std::sync::Arc;
use std::time::Duration;

/// In report-only mode macOS applies the change after our callback returns;
/// wait a little before reading the new level.
const REPORT_DELAY: Duration = Duration::from_millis(60);
/// The swallow self-check (macOS 27.2+) reads the level again this long
/// after our own step: a system that handled the key too has stepped by then.
const VERIFY_DELAY: Duration = Duration::from_millis(250);

/// What the worker is asked to do.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Msg {
    Key(Job),
    /// Displays were added, removed or reconfigured: re-check brightness /
    /// backlight availability (instead of a timed re-probe).
    Reprobe,
}

/// Slot of a kind in [`Shared::system_owns`] (CapsLock / NumLock: none).
fn kind_slot(kind: HudKind) -> Option<usize> {
    match kind {
        HudKind::Volume => Some(0),
        HudKind::Brightness => Some(1),
        HudKind::KeyboardBacklight => Some(2),
        HudKind::CapsLock | HudKind::NumLock => None,
    }
}

/// `DYN_DEBUG` set: per-key log lines (read once).
pub(crate) fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DYN_DEBUG").is_some())
}

pub(crate) struct Shared {
    pub swallow: AtomicBool,
    pub can_swallow: AtomicBool,
    pub stop: AtomicBool,
    pub brightness_ok: AtomicBool,
    pub keyboard_ok: AtomicBool,
    /// Report Caps Lock toggles (`set_caps_lock_hud`).
    pub caps_lock_hud: AtomicBool,
    /// macOS 27.2+: check after the first swallowed keys that the system
    /// really did not act on them too ([`double_stepped`]).
    pub verify: bool,
    /// Per kind ([`kind_slot`]): the system handles that key itself (the
    /// self-check saw a double step) — pass it through and never report it,
    /// so only one HUD (the system's) shows.
    pub system_owns: [AtomicBool; 3],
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
            verify: crate::macos_at_least(MENU_BAR_OSD.0, MENU_BAR_OSD.1),
            system_owns: [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)],
        }
    }

    fn system_owns(&self, kind: HudKind) -> bool {
        kind_slot(kind).is_some_and(|i| self.system_owns[i].load(Relaxed))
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
    jobs: Sender<Msg>,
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
        // The self-check found the system acting on this key too: it is the
        // system's (its HUD alone), never ours as well.
        let available = !self.shared.system_owns(key.kind())
            && match key.kind() {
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
            let _ = self.jobs.send(Msg::Key(Job { key, fine: is_fine(flags), perform: swallow }));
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
    jobs: Sender<Msg>,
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
    jobs: Receiver<Msg>,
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
    // Per kind: what the swallow self-check has seen (macOS 27.2+).
    let mut verdicts = [Verdict::Unchecked; 3];
    // Messages taken off the queue during a self-check, handled next.
    let mut pending: Vec<Msg> = Vec::new();

    loop {
        // Blocks until a key or a display change: no timed wake-ups.
        let first = if pending.is_empty() {
            match jobs.recv() {
                Ok(m) => m,
                Err(_) => return,
            }
        } else {
            pending.remove(0)
        };
        let first = match first {
            Msg::Key(j) => j,
            Msg::Reprobe => {
                // Several per reconfiguration (one per display): one probe.
                let rest: Vec<Msg> = jobs.try_iter().collect();
                pending.extend(rest.into_iter().filter(|m| matches!(m, Msg::Key(_))));
                backends.probe(&shared);
                if debug() {
                    eprintln!(
                        "dyn-mac-hud: displays changed: brightness {}, keyboard light {}",
                        shared.brightness_ok.load(Relaxed),
                        shared.keyboard_ok.load(Relaxed)
                    );
                }
                continue;
            }
        };
        if !first.perform {
            std::thread::sleep(REPORT_DELAY);
        }
        // Coalesce whatever queued up meanwhile (key repeat).
        let mut batch: Vec<Job> = vec![first];
        let mut reprobe = false;
        let queued: Vec<Msg> = pending.drain(..).chain(jobs.try_iter()).collect();
        for m in queued {
            match m {
                Msg::Key(j) => batch.push(j),
                Msg::Reprobe => reprobe = true,
            }
        }
        if reprobe {
            backends.probe(&shared);
        }
        let single = batch.len() == 1;
        let mut reports: Vec<HudKind> = Vec::new();
        for job in batch {
            let kind = job.key.kind();
            if job.perform {
                match backends.perform(job) {
                    Some(s) => {
                        if debug() {
                            eprintln!(
                                "dyn-mac-hud: swallowed {:?} -> {:.3}{}",
                                job.key,
                                s.level,
                                if s.muted { " (muted)" } else { "" }
                            );
                        }
                        sink(Event::Hud(s));
                        if shared.verify && single {
                            verify(&backends, &shared, &jobs, &mut verdicts, &mut pending, job, s);
                        }
                    }
                    // Swallowed but failed: stop swallowing this kind until the
                    // next display change re-probes it.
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

/// macOS 27.2+ self-check of the swallow, on a lone key press of a kind not
/// judged yet: read the level again after [`VERIFY_DELAY`]. One more step
/// the same way means the system handled the key too (its own HUD showed
/// beside ours, and the level moved twice): log it, put the level back and
/// leave that key to the system from now on, so only one HUD shows. Keys
/// pressed meanwhile wait in `pending` (their own changes would spoil the
/// reading: then no verdict this time).
fn verify(
    backends: &Backends,
    shared: &Shared,
    jobs: &Receiver<Msg>,
    verdicts: &mut [Verdict; 3],
    pending: &mut Vec<Msg>,
    job: Job,
    set: dyn_core::HudState,
) {
    let kind = job.key.kind();
    let (Some(slot), Some(up)) = (kind_slot(kind), job.key.direction()) else { return };
    if verdicts[slot] != Verdict::Unchecked || set.muted {
        return;
    }
    // The output the step went to: a switch during the wait (another
    // device, another level) is no evidence, and nothing may be written to
    // a device that never got our step.
    let output = || if kind == HudKind::Volume { volume::default_output() } else { None };
    let before = output();
    std::thread::sleep(VERIFY_DELAY);
    pending.extend(jobs.try_iter());
    // A display change (brightness) or another key of this kind spoils the reading.
    if pending.iter().any(|m| matches!(m, Msg::Reprobe) || matches!(m, Msg::Key(j) if j.key.kind() == kind)) {
        return;
    }
    if output() != before {
        return;
    }
    let Some(read) = backends.read(kind) else { return };
    if output() != before {
        return;
    }
    let step = step_size(job.fine);
    match double_stepped(set.level, read.level, up, step) {
        Some(false) => {
            verdicts[slot] = Verdict::Ours;
            eprintln!("22nd Dynamic: HUD check ({kind:?}): the system HUD stays hidden (key swallowed)");
        }
        Some(true) => {
            verdicts[slot] = Verdict::System;
            shared.system_owns[slot].store(true, Relaxed);
            eprintln!(
                "22nd Dynamic: HUD check ({kind:?}): macOS acted on the swallowed key too \
                 (set {:.3}, read {:.3}); leaving this key to the system HUD",
                set.level, read.level
            );
            // Undo our own step (the system's stays, matching its HUD).
            let _ = backends.perform(Job { key: job.key.reverse(), fine: job.fine, perform: true });
        }
        None => {}
    }
}
