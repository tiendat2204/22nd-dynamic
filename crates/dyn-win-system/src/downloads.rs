//! Downloads in progress in the user's Downloads folder (`Event::Download`).
//!
//! One thread watches the folder's file names (not its subfolders) with an overlapped
//! `ReadDirectoryChangesW` and feeds [`dyn_core::download::Tracker`]. Sizes are read every
//! [`TICK_MS`] only while a partial file exists and keeps changing; otherwise the thread
//! blocks in the kernel until a name changes or the watcher is dropped. A partial file that
//! stalled (paused or abandoned, [`dyn_core::download::STALL_MS`]) is not sampled: the watch
//! then also listens for size / write changes in the folder and samples again on the next one.

use dyn_core::download::{Sample, Tracker, STALE_SECS, TICK_MS};
use dyn_core::{Event, EventSink};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME,
    FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

/// Debug / test override of the watched folder (never the real Downloads in tests).
pub const DIR_ENV: &str = "DYN_DOWNLOADS_DIR";
/// The wait before the watch starts again after it failed (folder moved, read error).
const RETRY: Duration = Duration::from_secs(5);

/// A kernel handle closed on drop; usable from any thread.
struct Owned(HANDLE);
// SAFETY: kernel handles may be used and closed from any thread.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn event() -> Option<Owned> {
    // SAFETY: a manual-reset event, closed by `Owned`.
    unsafe { CreateEventW(None, true, false, None) }.ok().map(Owned)
}

/// The folder to watch: [`DIR_ENV`] when set, else the user's Downloads folder (wherever
/// they moved it).
pub fn downloads_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os(DIR_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    // SAFETY: the returned string is freed with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let dir = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as _));
        dir
    }
}

/// Watches a folder for downloads; dropping it stops the thread (a shown download is then
/// reported `Cancelled` so the island never keeps a stale one).
pub struct DownloadWatcher {
    stop: std::sync::Arc<Owned>,
    thread: Option<JoinHandle<()>>,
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
        let stop = std::sync::Arc::new(event()?);
        let s = stop.clone();
        let thread = std::thread::Builder::new()
            .name("dyn-win-downloads".into())
            .spawn(move || run(&dir, &sink, &s))
            .ok()?;
        Some(DownloadWatcher { stop, thread: Some(thread) })
    }
}

impl Drop for DownloadWatcher {
    fn drop(&mut self) {
        // SAFETY: the event lives until both sides drop their Arc.
        let _ = unsafe { SetEvent(self.stop.0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn ms_since(epoch: Instant) -> u64 {
    epoch.elapsed().as_millis() as u64
}

fn emit_all(sink: &EventSink, ev: Vec<dyn_core::download::DownloadEvent>) {
    for e in ev {
        sink(Event::Download(e));
    }
}

/// Size of a partial file (or of everything in a `.download` bundle folder).
fn read(dir: &Path, file: &str) -> Option<Sample> {
    let p = dir.join(file);
    let m = std::fs::metadata(&p).ok()?;
    let bytes = if m.is_dir() {
        std::fs::read_dir(&p).ok()?.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
    } else {
        m.len()
    };
    Some(Sample { bytes, progress: None })
}

fn run(dir: &Path, sink: &EventSink, stop: &Owned) {
    let mut tracker = Tracker::default();
    let epoch = Instant::now();
    // Downloads that were already running.
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let fresh = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(STALE_SECS));
        if let Some(name) = entry.file_name().to_str().filter(|_| fresh) {
            emit_all(sink, tracker.added(name));
        }
    }
    loop {
        if !watch(dir, sink, stop, &mut tracker, epoch) {
            break;
        }
        // SAFETY: waits on our own event.
        let woke = unsafe { WaitForMultipleObjects(&[stop.0], false, RETRY.as_millis() as u32) };
        if woke == WAIT_OBJECT_0 {
            break;
        }
    }
    emit_all(sink, tracker.clear());
}

/// One watch of the folder until it fails (returns `true`: retry) or `stop` is set (`false`).
fn watch(dir: &Path, sink: &EventSink, stop: &Owned, tracker: &mut Tracker, epoch: Instant) -> bool {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED;
    // SAFETY: opens the folder for change notifications; closed by `Owned`.
    let Ok(h) = (unsafe { CreateFileW(&HSTRING::from(dir.as_os_str()), FILE_LIST_DIRECTORY.0, share, None, OPEN_EXISTING, flags, None) }) else {
        return true;
    };
    let folder = Owned(h);
    let Some(ready) = event() else { return true };
    // u32 for FILE_NOTIFY_INFORMATION's alignment; 64 KB, the most a network folder takes.
    let mut buf = vec![0u32; 16 * 1024];
    let mut ov: OVERLAPPED;
    let mut next_tick = 0u64;
    // Names always; sizes and writes only while every tracked download stalled.
    let filter_for = |t: &Tracker| {
        if t.stalled() {
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE
        } else {
            FILE_NOTIFY_CHANGE_FILE_NAME
        }
    };
    let mut filter: FILE_NOTIFY_CHANGE;
    let retry = 'read: loop {
        filter = filter_for(tracker);
        ov = OVERLAPPED { hEvent: ready.0, ..Default::default() };
        // SAFETY: `buf` and `ov` outlive the read (it is cancelled and waited for below).
        let armed = unsafe {
            let _ = ResetEvent(ready.0);
            ReadDirectoryChangesW(
                folder.0,
                buf.as_mut_ptr().cast(),
                (buf.len() * 4) as u32,
                false,
                filter,
                None,
                Some(&mut ov),
                None,
            )
        };
        if armed.is_err() {
            break true;
        }
        loop {
            let now = ms_since(epoch);
            if tracker.busy() && now >= next_tick {
                emit_all(sink, tracker.sample(now, |f| read(dir, f)));
                emit_all(sink, tracker.expire(now, |f| dir.join(f).exists()));
                next_tick = now + TICK_MS;
            }
            if filter_for(tracker) != filter {
                // Stalled now (or no longer): read again with the other filter.
                // SAFETY: same handle / OVERLAPPED as the read; waited for before re-arming.
                unsafe {
                    if CancelIoEx(folder.0, Some(&ov)).is_ok() {
                        let mut bytes = 0u32;
                        let _ = GetOverlappedResult(folder.0, &ov, &mut bytes, true);
                    }
                }
                continue 'read;
            }
            // Nothing running: wait for a change or the stop, with no timeout.
            let timeout = if tracker.busy() { next_tick.saturating_sub(ms_since(epoch)).max(1) as u32 } else { INFINITE };
            // SAFETY: both handles are valid for the call.
            let woke = unsafe { WaitForMultipleObjects(&[ready.0, stop.0], false, timeout) };
            if woke == WAIT_TIMEOUT {
                continue;
            }
            if woke != WAIT_OBJECT_0 {
                break 'read false;
            }
            let mut bytes = 0u32;
            // SAFETY: the read completed (its event is set).
            if unsafe { GetOverlappedResult(folder.0, &ov, &mut bytes, false) }.is_err() {
                break 'read true;
            }
            // 0 bytes: the buffer overflowed; sampling still notices a partial file that went away.
            let now = ms_since(epoch);
            // A write (or any change) in the folder: stalled downloads are sampled again.
            tracker.poke(now);
            let mut old: Option<String> = None;
            let mut at = 0usize;
            while (at as u32) < bytes {
                // SAFETY: the kernel wrote `bytes` bytes of chained records into `buf`.
                let (action, name, step) = unsafe {
                    let info = (buf.as_ptr() as *const u8).add(at) as *const FILE_NOTIFY_INFORMATION;
                    let len = (*info).FileNameLength as usize / 2;
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(
                        std::ptr::addr_of!((*info).FileName) as *const u16,
                        len,
                    ));
                    ((*info).Action, name, (*info).NextEntryOffset as usize)
                };
                if action == FILE_ACTION_ADDED {
                    emit_all(sink, tracker.added(&name));
                } else if action == FILE_ACTION_REMOVED {
                    tracker.removed(&name, now);
                } else if action == FILE_ACTION_RENAMED_OLD_NAME {
                    old = Some(name);
                } else if action == FILE_ACTION_RENAMED_NEW_NAME {
                    emit_all(
                        sink,
                        match old.take() {
                            Some(old) => tracker.renamed(&old, &name),
                            None => tracker.added(&name),
                        },
                    );
                }
                if step == 0 {
                    break;
                }
                at += step;
            }
            continue 'read;
        }
    };
    // The read may still be running: cancel it and wait, since it writes into `buf` and `ov`.
    // SAFETY: same handle / OVERLAPPED as the read.
    unsafe {
        if CancelIoEx(folder.0, Some(&ov)).is_ok() {
            let mut bytes = 0u32;
            let _ = GetOverlappedResult(folder.0, &ov, &mut bytes, true);
        }
    }
    retry
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::download::{DownloadEvent, DownloadState};
    use std::sync::{Arc, Mutex};

    fn wait_for(events: &Arc<Mutex<Vec<DownloadEvent>>>, pred: impl Fn(&[DownloadEvent]) -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if pred(&events.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// A real watcher on a temp folder (never the user's Downloads): a partial file starts a
    /// download, growing it reports progress, renaming it finishes it; dropping is prompt.
    #[test]
    fn watches_a_temp_folder() {
        let dir = std::env::temp_dir().join(format!("dyn-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let events: Arc<Mutex<Vec<DownloadEvent>>> = Arc::default();
        let e = events.clone();
        let sink: EventSink = Arc::new(move |ev| {
            if let Event::Download(d) = ev {
                e.lock().unwrap().push(d);
            }
        });
        let w = DownloadWatcher::start_in(dir.clone(), sink).expect("watcher");
        std::thread::sleep(Duration::from_millis(100));
        let part = dir.join("movie.mkv.crdownload");
        std::fs::write(&part, vec![0u8; 1000]).unwrap();
        assert!(wait_for(&events, |ev| ev.iter().any(|d| d.state == DownloadState::Started && d.name == "movie.mkv")));
        std::fs::write(&part, vec![0u8; 5000]).unwrap();
        assert!(wait_for(&events, |ev| ev.iter().any(|d| d.state == DownloadState::Progress && d.bytes == 5000)));
        std::fs::rename(&part, dir.join("movie.mkv")).unwrap();
        assert!(wait_for(&events, |ev| ev.iter().any(|d| d.state == DownloadState::Done && d.name == "movie.mkv")));
        let t = Instant::now();
        drop(w);
        assert!(t.elapsed() < Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
