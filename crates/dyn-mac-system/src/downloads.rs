//! Downloads in progress in the user's Downloads folder (`Event::Download`).
//!
//! One thread with its own CFRunLoop hosts an FSEvents stream on the folder. On a change it
//! lists the folder's names and diffs them with the last listing
//! ([`dyn_core::download::diff`]), feeding [`dyn_core::download::Tracker`]. Sizes (and, for
//! Safari's `.download` bundles, the progress in their `Info.plist`) are read every
//! [`TICK_MS`] only while a partial file exists; otherwise the run loop sleeps until FSEvents
//! or the stop source wakes it.

use crate::cf;
use crate::ffi::*;
use dyn_core::download::{diff, fraction, Sample, Tracker, STALE_SECS, TICK_MS};
use dyn_core::{Event, EventSink};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Debug / test override of the watched folder (never the real Downloads in tests).
pub const DIR_ENV: &str = "DYN_DOWNLOADS_DIR";
/// FSEvents coalescing: at most two folder scans a second while files are written.
const LATENCY_S: f64 = 0.5;

/// The folder to watch: [`DIR_ENV`] when set, else `~/Downloads`.
pub fn downloads_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os(DIR_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join("Downloads"))
}

struct SendPtr(*mut c_void);
// SAFETY: only used for CFRunLoopSourceSignal / CFRunLoopWakeUp, both thread-safe.
unsafe impl Send for SendPtr {}

/// Watches a folder for downloads; dropping it stops the thread (a shown download is then
/// reported `Cancelled`).
pub struct DownloadWatcher {
    stop_src: SendPtr,
    rl: SendPtr,
    thread: Option<JoinHandle<()>>,
}

struct Watch {
    dir: PathBuf,
    sink: EventSink,
    tracker: Tracker,
    listing: BTreeSet<String>,
    epoch: Instant,
    next_tick: u64,
    stopped: bool,
}

impl Watch {
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn emit(&self, ev: Vec<dyn_core::download::DownloadEvent>) {
        for e in ev {
            (self.sink)(Event::Download(e));
        }
    }

    fn rescan(&mut self) {
        let now_list = list(&self.dir);
        let now = self.now();
        // Any change in the folder (a resumed download's writes too) wakes stalled ones.
        self.tracker.poke(now);
        for ch in diff(&self.listing, &now_list) {
            let ev = self.tracker.apply(&ch, now);
            self.emit(ev);
        }
        self.listing = now_list;
    }

    fn tick(&mut self) {
        let now = self.now();
        if !self.tracker.busy() || now < self.next_tick {
            return;
        }
        let dir = self.dir.clone();
        let ev = self.tracker.sample(now, |f| read(&dir, f));
        self.emit(ev);
        let ev = self.tracker.expire(now, |f| dir.join(f).exists());
        self.emit(ev);
        self.next_tick = now + TICK_MS;
    }

    /// Seconds the run loop may sleep: until the next tick while busy, else "forever".
    fn sleep_s(&self) -> f64 {
        if self.tracker.busy() {
            (self.next_tick.saturating_sub(self.now()).max(1)) as f64 / 1000.0
        } else {
            1.0e10
        }
    }
}

/// The folder's entry names (not recursive).
fn list(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect()
}

/// A partial file's size, or a Safari bundle's data size and progress.
fn read(dir: &Path, file: &str) -> Option<Sample> {
    let p = dir.join(file);
    let m = std::fs::metadata(&p).ok()?;
    if !m.is_dir() {
        return Some(Sample { bytes: m.len(), progress: None });
    }
    let bytes = std::fs::read_dir(&p)
        .ok()?
        .flatten()
        .filter(|e| e.file_name() != "Info.plist")
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum();
    Some(Sample { bytes, progress: safari_progress(&p.join("Info.plist")) })
}

/// `DownloadEntryProgressBytesSoFar / DownloadEntryProgressTotalToLoad` of a Safari bundle.
fn safari_progress(plist: &Path) -> Option<f32> {
    let data = std::fs::read(plist).ok()?;
    // SAFETY: CF objects created here are released by `cf::Owned`.
    unsafe {
        let d = cf::Owned::new(CFDataCreate(std::ptr::null(), data.as_ptr(), data.len() as CFIndex))?;
        let dict = cf::Owned::new(CFPropertyListCreateWithData(
            std::ptr::null(),
            d.0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ))?;
        if CFGetTypeID(dict.0) != CFDictionaryGetTypeID() {
            return None;
        }
        let so_far = cf::as_i64(cf::get(dict.0, "DownloadEntryProgressBytesSoFar"))?;
        let total = cf::as_i64(cf::get(dict.0, "DownloadEntryProgressTotalToLoad"))?;
        fraction(so_far.max(0) as u64, total.max(0) as u64)
    }
}

extern "C" fn fs_changed(
    _stream: FSEventStreamRef,
    info: *mut c_void,
    _count: usize,
    _paths: *mut c_void,
    _flags: *const u32,
    _ids: *const u64,
) {
    // SAFETY: info is the RefCell<Watch> owned by the watcher thread, which outlives the stream.
    let w = unsafe { &*(info as *const RefCell<Watch>) };
    if let Ok(mut w) = w.try_borrow_mut() {
        w.rescan();
    }
}

extern "C" fn stop_perform(info: *mut c_void) {
    // SAFETY: info is the RefCell<Watch> (see fs_changed); perform runs on the watcher thread.
    let w = unsafe { &*(info as *const RefCell<Watch>) };
    if let Ok(mut w) = w.try_borrow_mut() {
        w.stopped = true;
    }
    // SAFETY: on the watcher thread.
    unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
}

impl DownloadWatcher {
    /// Watches [`downloads_dir`]. `None` if there is no such folder or the thread failed.
    pub fn start(sink: EventSink) -> Option<DownloadWatcher> {
        Self::start_in(downloads_dir()?, sink)
    }

    /// Watches `dir`. Partial files written in the last [`STALE_SECS`] count as running
    /// downloads (`Started` right away); older ones are leftovers and ignored.
    pub fn start_in(dir: PathBuf, sink: EventSink) -> Option<DownloadWatcher> {
        if !dir.is_dir() {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Option<(SendPtr, SendPtr)>>();
        let thread = std::thread::Builder::new()
            .name("dyn-mac-downloads".into())
            .spawn(move || run(dir, sink, tx))
            .ok()?;
        match rx.recv() {
            Ok(Some((stop_src, rl))) => Some(DownloadWatcher { stop_src, rl, thread: Some(thread) }),
            _ => {
                let _ = thread.join();
                None
            }
        }
    }
}

impl Drop for DownloadWatcher {
    fn drop(&mut self) {
        // SAFETY: source and run loop stay alive until the thread ends (joined below).
        unsafe {
            CFRunLoopSourceSignal(self.stop_src.0);
            CFRunLoopWakeUp(self.rl.0);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // SAFETY: +1 from CFRunLoopSourceCreate; the thread has finished using it.
        unsafe { CFRelease(self.stop_src.0) };
    }
}

fn run(dir: PathBuf, sink: EventSink, tx: std::sync::mpsc::Sender<Option<(SendPtr, SendPtr)>>) {
    let watch = Box::new(RefCell::new(Watch {
        dir: dir.clone(),
        sink,
        tracker: Tracker::default(),
        listing: list(&dir),
        epoch: Instant::now(),
        next_tick: 0,
        stopped: false,
    }));
    let info = &*watch as *const RefCell<Watch> as *mut c_void;
    // SAFETY: every CF object below is created, used and released on this thread (the stop
    // source is released by the owner after join).
    unsafe {
        let rl = CFRunLoopGetCurrent();
        let Some(path) = dir.to_str().map(cf::string) else {
            let _ = tx.send(None);
            return;
        };
        let values = [path.0];
        let Some(paths) = cf::Owned::new(CFArrayCreate(std::ptr::null(), values.as_ptr(), 1, &kCFTypeArrayCallBacks)) else {
            let _ = tx.send(None);
            return;
        };
        let mut ctx = FSEventStreamContext { version: 0, info, retain: None, release: None, copy_description: None };
        let stream = FSEventStreamCreate(
            std::ptr::null(),
            fs_changed,
            &mut ctx,
            paths.0,
            kFSEventStreamEventIdSinceNow,
            LATENCY_S,
            kFSEventStreamCreateFlagNoDefer,
        );
        if stream.is_null() {
            let _ = tx.send(None);
            return;
        }
        let mut sctx = CFRunLoopSourceContext {
            version: 0,
            info,
            retain: None,
            release: None,
            copy_description: None,
            equal: None,
            hash: None,
            schedule: None,
            cancel: None,
            perform: Some(stop_perform),
        };
        let stop_src = CFRunLoopSourceCreate(std::ptr::null(), 0, &mut sctx);
        CFRunLoopAddSource(rl, stop_src, kCFRunLoopDefaultMode);
        FSEventStreamScheduleWithRunLoop(stream, rl, kCFRunLoopDefaultMode);
        FSEventStreamStart(stream);
        let _ = tx.send(Some((SendPtr(stop_src), SendPtr(rl))));

        // Downloads that were already running.
        {
            let mut w = watch.borrow_mut();
            let fresh: Vec<String> = w
                .listing
                .iter()
                .filter(|f| {
                    std::fs::metadata(w.dir.join(f))
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age < Duration::from_secs(STALE_SECS))
                })
                .cloned()
                .collect();
            for f in fresh {
                let ev = w.tracker.added(&f);
                w.emit(ev);
            }
        }

        loop {
            let secs = {
                let w = watch.borrow();
                if w.stopped {
                    break;
                }
                w.sleep_s()
            };
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 1);
            let mut w = watch.borrow_mut();
            if w.stopped {
                break;
            }
            w.tick();
        }

        FSEventStreamStop(stream);
        FSEventStreamInvalidate(stream);
        FSEventStreamRelease(stream);
        CFRunLoopSourceInvalidate(stop_src);
        let mut w = watch.borrow_mut();
        let ev = w.tracker.clear();
        w.emit(ev);
    }
}
