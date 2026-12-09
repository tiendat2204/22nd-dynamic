//! Release-build logging: the release exe has no console, so `eprintln!` and
//! panic messages would be lost. At startup [`init`] opens
//! `%LOCALAPPDATA%\22nd Dynamic\logs\22nd-dynamic.log` (append; rotated to
//! `22nd-dynamic.log.1` past 1 MiB), points the process stderr at it, writes
//! one startup line and installs a panic hook that logs the panic first
//! (the release profile is `panic = "abort"`; the hook runs before the abort).
//!
//! Any failure leaves the process as it was: no log, no redirect.

// Debug builds keep the console and never call `init`.
#![cfg_attr(debug_assertions, allow(dead_code))]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::System::SystemInformation::GetLocalTime;

/// Rotate when the log is larger than this (1 MiB).
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;
const APP_DIR: &str = "22nd Dynamic";
const LOG_NAME: &str = "22nd-dynamic.log";
const ROTATED_NAME: &str = "22nd-dynamic.log.1";

/// The open log, kept for the life of the process (the redirected stderr
/// handle and the panic hook both use it).
static LOG: OnceLock<File> = OnceLock::new();

/// `<local app data>\22nd Dynamic\logs`.
pub fn log_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_DIR).join("logs")
}

pub fn log_path(dir: &Path) -> PathBuf {
    dir.join(LOG_NAME)
}

pub fn rotated_path(dir: &Path) -> PathBuf {
    dir.join(ROTATED_NAME)
}

/// Strictly larger than the limit: a log of exactly 1 MiB still takes lines.
pub fn needs_rotation(len: u64) -> bool {
    len > MAX_LOG_BYTES
}

/// `2026-12-09T14:03:22.123` (local time, no offset).
pub fn format_timestamp(t: &windows::Win32::Foundation::SYSTEMTIME) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// `26300.1234` from the build number and the update revision; either may be
/// missing.
pub fn format_build(build: Option<&str>, revision: Option<u32>) -> String {
    match (build, revision) {
        (Some(b), Some(r)) => format!("{b}.{r}"),
        (Some(b), None) => b.to_string(),
        (None, _) => "unknown".to_string(),
    }
}

pub fn startup_line(timestamp: &str, version: &str, build: &str, pid: u32) -> String {
    format!("[{timestamp}] 22nd Dynamic {version} started (Windows build {build}, pid {pid})\n")
}

/// `location` is `(file, line, column)`.
pub fn panic_line(timestamp: &str, thread: &str, location: Option<(&str, u32, u32)>, message: &str) -> String {
    match location {
        Some((file, line, col)) => format!("[{timestamp}] PANIC in thread '{thread}' at {file}:{line}:{col}: {message}\n"),
        None => format!("[{timestamp}] PANIC in thread '{thread}': {message}\n"),
    }
}

/// Create the directory, rotate an oversized log, open it for appending.
fn open_log(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let path = log_path(dir);
    if let Ok(meta) = fs::metadata(&path) {
        if needs_rotation(meta.len()) {
            // Replaces an older `.1` (MOVEFILE_REPLACE_EXISTING). If the rename fails
            // (file held without share-delete), keep appending to the current log.
            let _ = fs::rename(&path, rotated_path(dir));
        }
    }
    OpenOptions::new().create(true).append(true).open(path)
}

fn now() -> String {
    format_timestamp(&unsafe { GetLocalTime() })
}

/// The Windows build number (`CurrentBuildNumber`) and update revision
/// (`UBR`) from the registry; `GetVersionEx` and friends are not needed.
fn windows_build() -> String {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
    const KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    unsafe {
        let mut buf = [0u16; 16];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let err = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        );
        let build = err.is_ok().then(|| {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        });
        let mut ubr = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let err = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("UBR"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut ubr as *mut u32).cast()),
            Some(&mut size),
        );
        format_build(build.as_deref(), err.is_ok().then_some(ubr))
    }
}

// kernel32's `SetStdHandle`. The `windows` feature for it
// (`Win32_System_Console`) is not enabled for this crate, and this is the
// only console call needed.
#[link(name = "kernel32")]
extern "system" {
    fn SetStdHandle(std_handle: u32, handle: *mut std::ffi::c_void) -> i32;
}
/// `STD_ERROR_HANDLE` = `(DWORD)-12`.
const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;

/// Write a whole line to the log (one `WriteFile`, so lines don't interleave).
fn write_log(line: &str) {
    if let Some(mut file) = LOG.get() {
        let _ = file.write_all(line.as_bytes());
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(non-string payload)");
        let location = info.location().map(|l| (l.file(), l.line(), l.column()));
        let thread = std::thread::current();
        write_log(&panic_line(&now(), thread.name().unwrap_or("<unnamed>"), location, message));
    }));
}

/// Open the log in `dir`, redirect stderr to it, write the startup line and
/// install the panic hook. `false` (and nothing changed) if the log cannot be
/// opened or was already set up.
fn init_in(dir: &Path) -> bool {
    let Ok(file) = open_log(dir) else {
        return false;
    };
    if LOG.set(file).is_err() {
        return false;
    }
    let file = LOG.get().expect("just set");
    // Rust's stderr looks the handle up on every write, so this reaches all
    // existing `eprintln!` calls. A failed redirect still leaves the log
    // usable for the startup line and panics.
    use std::os::windows::io::AsRawHandle;
    let _ = unsafe { SetStdHandle(STD_ERROR_HANDLE, file.as_raw_handle()) };
    write_log(&startup_line(&now(), env!("CARGO_PKG_VERSION"), &windows_build(), std::process::id()));
    install_panic_hook();
    true
}

/// Release builds: call first thing in `main`.
pub fn init() {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    init_in(&log_dir(&base));
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::SYSTEMTIME;

    /// A fresh scratch directory under the temp dir.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("22nd-dynamic-log-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn paths() {
        let dir = log_dir(Path::new(r"C:\Users\me\AppData\Local"));
        assert_eq!(dir, PathBuf::from(r"C:\Users\me\AppData\Local\22nd Dynamic\logs"));
        assert_eq!(log_path(&dir), PathBuf::from(r"C:\Users\me\AppData\Local\22nd Dynamic\logs\22nd-dynamic.log"));
        assert_eq!(rotated_path(&dir), PathBuf::from(r"C:\Users\me\AppData\Local\22nd Dynamic\logs\22nd-dynamic.log.1"));
    }

    #[test]
    fn rotation_decision() {
        assert!(!needs_rotation(0));
        assert!(!needs_rotation(MAX_LOG_BYTES - 1));
        assert!(!needs_rotation(MAX_LOG_BYTES), "exactly 1 MiB is not larger than 1 MiB");
        assert!(needs_rotation(MAX_LOG_BYTES + 1));
    }

    #[test]
    fn timestamp_is_zero_padded() {
        let t = SYSTEMTIME { wYear: 2026, wMonth: 1, wDay: 9, wHour: 4, wMinute: 5, wSecond: 6, wMilliseconds: 7, wDayOfWeek: 0 };
        assert_eq!(format_timestamp(&t), "2026-01-09T04:05:06.007");
    }

    #[test]
    fn build_formats() {
        assert_eq!(format_build(Some("26300"), Some(1234)), "26300.1234");
        assert_eq!(format_build(Some("26300"), None), "26300");
        assert_eq!(format_build(None, Some(1)), "unknown");
        assert_eq!(format_build(None, None), "unknown");
    }

    #[test]
    fn lines() {
        assert_eq!(
            startup_line("2026-12-09T14:03:22.123", "0.1.0", "26300.1234", 42),
            "[2026-12-09T14:03:22.123] 22nd Dynamic 0.1.0 started (Windows build 26300.1234, pid 42)\n"
        );
        assert_eq!(
            panic_line("T", "main", Some(("app-win/src/x.rs", 12, 5)), "boom"),
            "[T] PANIC in thread 'main' at app-win/src/x.rs:12:5: boom\n"
        );
        assert_eq!(panic_line("T", "w", None, "boom"), "[T] PANIC in thread 'w': boom\n");
    }

    #[test]
    fn open_creates_dirs_and_appends() {
        let dir = scratch("append").join("a").join("b");
        let mut f = open_log(&dir).unwrap();
        f.write_all(b"one\n").unwrap();
        drop(f);
        let mut f = open_log(&dir).unwrap();
        f.write_all(b"two\n").unwrap();
        drop(f);
        assert_eq!(fs::read_to_string(log_path(&dir)).unwrap(), "one\ntwo\n");
        assert!(!rotated_path(&dir).exists());
        let _ = fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn open_rotates_a_big_log_and_replaces_the_old_rotation() {
        let dir = scratch("rotate");
        fs::create_dir_all(&dir).unwrap();
        fs::write(rotated_path(&dir), "ancient").unwrap();
        fs::write(log_path(&dir), vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        let mut f = open_log(&dir).unwrap();
        f.write_all(b"fresh\n").unwrap();
        drop(f);
        assert_eq!(fs::read_to_string(log_path(&dir)).unwrap(), "fresh\n");
        assert_eq!(fs::metadata(rotated_path(&dir)).unwrap().len(), MAX_LOG_BYTES + 1);
        // At the limit: kept.
        fs::write(log_path(&dir), vec![b'y'; MAX_LOG_BYTES as usize]).unwrap();
        let mut f = open_log(&dir).unwrap();
        f.write_all(b"more\n").unwrap();
        drop(f);
        assert_eq!(fs::metadata(log_path(&dir)).unwrap().len(), MAX_LOG_BYTES + 5);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Runs only as the child of `stderr_and_panic_reach_the_log`: sets up the
    /// log, writes to stderr before and after, then panics.
    #[test]
    fn child_entry() {
        let Some(dir) = std::env::var_os("DYN_LOG_TEST_DIR") else {
            return;
        };
        eprintln!("probe-before-init");
        assert!(init_in(Path::new(&dir)));
        eprintln!("probe-after-init");
        panic!("probe-panic");
    }

    /// Stderr follows `SetStdHandle` on every write, and the hook logs panics.
    #[test]
    fn stderr_and_panic_reach_the_log() {
        let dir = scratch("e2e");
        fs::create_dir_all(&dir).unwrap();
        // An oversized log from an earlier run is rotated by the child's init.
        fs::write(log_path(&dir), vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "log::tests::child_entry", "--nocapture", "--test-threads=1"])
            .env("DYN_LOG_TEST_DIR", &dir)
            .output()
            .unwrap();
        let piped = String::from_utf8_lossy(&out.stderr);
        let log = fs::read_to_string(log_path(&dir)).unwrap();
        assert!(!out.status.success(), "the child panics on purpose");
        assert!(piped.contains("probe-before-init"), "before init stderr is the pipe: {piped}");
        assert!(!piped.contains("probe-after-init"), "after init stderr is the log: {piped}");
        assert!(log.contains(&format!("22nd Dynamic {} started (Windows build ", env!("CARGO_PKG_VERSION"))), "{log}");
        assert!(log.contains("probe-after-init\n"), "{log}");
        assert!(!log.contains("probe-before-init"), "{log}");
        assert!(log.contains("PANIC in thread ") && log.contains("log.rs:") && log.contains("probe-panic"), "{log}");
        assert_eq!(fs::metadata(rotated_path(&dir)).unwrap().len(), MAX_LOG_BYTES + 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
