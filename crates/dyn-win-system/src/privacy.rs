//! Camera / microphone "in use" from the CapabilityAccessManager ConsentStore registry.

use dyn_core::PrivacyState;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET,
    REG_NOTIFY_CHANGE_NAME, REG_QWORD, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, QueryFullProcessImageNameW, ResetEvent, WaitForSingleObject,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Whether a ConsentStore app key means "using the device right now", from its
/// `LastUsedTimeStart` / `LastUsedTimeStop` QWORD values (missing = `None`).
///
/// Windows writes `Start = now, Stop = 0` when capture begins and `Stop = now` when it ends.
pub(crate) fn consent_in_use(start: Option<u64>, stop: Option<u64>) -> bool {
    // Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
    let Some(start) = start.filter(|&s| s > 0) else {
        return false;
    };
    // A missing / zero Stop on a started session means still active.
    match stop {
        None | Some(0) => true,
        Some(stop) => stop < start,
    }
}

/// `NonPackaged` ConsentStore keys are exe paths with `\` replaced by `#`
/// (`C:#Windows#System32#foo.exe`). Returns the lowercase real path.
pub(crate) fn nonpackaged_key_to_path(key: &str) -> String {
    key.replace('#', "\\").to_ascii_lowercase()
}

const WEBCAM_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam");
const MIC_KEY: PCWSTR = w!(
    "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone"
);

/// Paths of all running executables (lowercase), for validating `NonPackaged` consent keys: a
/// crashed app leaves `LastUsedTimeStop = 0` behind forever.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
fn running_exe_paths() -> Vec<String> {
    let mut pids = vec![0u32; 1024];
    let count = loop {
        let mut bytes = 0u32;
        // SAFETY: the buffer is `pids.len() * 4` bytes.
        let ok = unsafe {
            EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut bytes)
        }
        .is_ok();
        if !ok {
            return Vec::new();
        }
        let n = bytes as usize / 4;
        if n < pids.len() {
            break n;
        }
        pids.resize(pids.len() * 2, 0); // buffer was full: there may be more
    };
    let mut paths = Vec::with_capacity(count);
    let mut buf = [0u16; 1040];
    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        // SAFETY: handle opened and closed here; buffer length passed in/out.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                continue;
            };
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                .is_ok()
                && len > 0
            {
                paths.push(String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase());
            }
            let _ = CloseHandle(h);
        }
    }
    paths
}

fn read_reg_u64(key: HKEY, name: PCWSTR) -> Option<u64> {
    let mut ty = REG_VALUE_TYPE::default();
    let mut val = 0u64;
    let mut size = 8u32;
    // SAFETY: an 8-byte buffer with its size passed in.
    let r = unsafe {
        RegQueryValueExW(
            key,
            name,
            None,
            Some(&mut ty),
            Some((&mut val as *mut u64).cast::<u8>()),
            Some(&mut size),
        )
    };
    (r == ERROR_SUCCESS && ty == REG_QWORD).then_some(val)
}

/// Pushes the app key names under `parent` currently using the device into `using`
/// (`dyn_core::privacy::app_from_consent_key` turns them into names). `depth` 0 is the
/// `webcam` / `microphone` key (packaged apps + the `NonPackaged` container), depth 1 the
/// `NonPackaged` children.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
fn scan_consent_key(parent: HKEY, depth: u8, exes: &mut Option<Vec<String>>, using: &mut Vec<String>) {
    let mut name_buf = [0u16; 512];
    let mut idx = 0u32;
    loop {
        let mut len = name_buf.len() as u32;
        // SAFETY: `name_buf` is writable for `len` u16s.
        let r = unsafe {
            RegEnumKeyExW(parent, idx, Some(PWSTR(name_buf.as_mut_ptr())), &mut len, None, None, None, None)
        };
        if r != ERROR_SUCCESS {
            return;
        }
        idx += 1;
        let n = (len as usize).min(name_buf.len() - 1);
        if n == 0 {
            continue;
        }
        name_buf[n] = 0;
        let name = String::from_utf16_lossy(&name_buf[..n]);

        let mut sub = HKEY::default();
        // SAFETY: `name_buf` is NUL-terminated at `n`.
        let opened = unsafe {
            RegOpenKeyExW(parent, PCWSTR(name_buf.as_ptr()), None, KEY_READ, &mut sub)
        } == ERROR_SUCCESS;
        if !opened {
            continue;
        }
        let active = if depth == 0 && name.eq_ignore_ascii_case("NonPackaged") {
            scan_consent_key(sub, 1, exes, using);
            false
        } else {
            let mut a = consent_in_use(
                read_reg_u64(sub, w!("LastUsedTimeStart")),
                read_reg_u64(sub, w!("LastUsedTimeStop")),
            );
            if a && depth == 1 {
                // Only enumerate processes when a NonPackaged key claims to be active.
                let path = nonpackaged_key_to_path(&name);
                a = exes.get_or_insert_with(running_exe_paths).contains(&path);
            }
            a
        };
        // SAFETY: `sub` was opened above.
        let _ = unsafe { RegCloseKey(sub) };
        if active {
            using.push(name);
        }
    }
}

/// The apps (names) currently using the capability, from HKCU and HKLM; `None` when none is.
fn capability_users(path: PCWSTR, exes: &mut Option<Vec<String>>) -> Option<Vec<String>> {
    let mut using = Vec::new();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut key = HKEY::default();
        // SAFETY: opens, scans and closes a read-only key.
        unsafe {
            if RegOpenKeyExW(root, path, None, KEY_READ, &mut key) == ERROR_SUCCESS {
                scan_consent_key(key, 0, exes, &mut using);
                let _ = RegCloseKey(key);
            }
        }
    }
    (!using.is_empty()).then(|| dyn_core::privacy::tidy(using.iter().map(|k| dyn_core::privacy::app_from_consent_key(k)).collect()))
}

/// Current camera / microphone usage from the ConsentStore.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub(crate) fn read_privacy() -> PrivacyState {
    let mut exes = None;
    let camera = capability_users(WEBCAM_KEY, &mut exes);
    let mic = capability_users(MIC_KEY, &mut exes);
    PrivacyState {
        camera_in_use: camera.is_some(),
        mic_in_use: mic.is_some(),
        camera_apps: camera.unwrap_or_default(),
        mic_apps: mic.unwrap_or_default(),
    }
}

/// One watched ConsentStore key with its own auto-reset event.
struct WatchSlot {
    root: HKEY,
    path: PCWSTR,
    /// `None` while the key could not be opened (retried by [`ConsentRegWatcher::retry_missing`]).
    key: Option<HKEY>,
    event: HANDLE,
}

impl WatchSlot {
    /// Registers for the next change on the open key. Exactly one wait is pending per key, so
    /// call it only for a key that was just opened or whose own event just fired. A key that
    /// cannot be armed (e.g. deleted) is closed and reported missing again.
    fn arm(&mut self) {
        let Some(k) = self.key else { return };
        let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        // SAFETY: `k` is an open notify key; `event` outlives the registration. The event is
        // manual-reset and cleared *before* re-arming, so a change landing in between is seen
        // by the state read that follows every signal rather than lost.
        let r = unsafe {
            let _ = ResetEvent(self.event);
            RegNotifyChangeKeyValue(k, true, filter, Some(self.event), true)
        };
        if r != ERROR_SUCCESS {
            // SAFETY: closes the handle opened in `open`.
            let _ = unsafe { RegCloseKey(k) };
            self.key = None;
        }
    }

    /// Opens the key if it is not open yet and arms it. Returns whether it was newly opened.
    fn open(&mut self) -> bool {
        if self.key.is_some() {
            return false;
        }
        let mut k = HKEY::default();
        // SAFETY: opens a read / notify handle, closed in `arm` on failure or in Drop.
        let ok = unsafe {
            RegOpenKeyExW(self.root, self.path, None, KEY_NOTIFY | KEY_READ, &mut k)
        } == ERROR_SUCCESS;
        if !ok {
            return false;
        }
        self.key = Some(k);
        self.arm();
        self.key.is_some()
    }
}

/// Kernel-event watcher on the camera / microphone ConsentStore keys (HKCU + HKLM, whole
/// subtree). The events are signaled whenever any app starts or stops using either device, so
/// the worker sleeps in the kernel in between.
///
/// Every key has its **own** event and is re-armed only when its own event fired: re-registering
/// keys that did not fire would stack up duplicate pending waits in the kernel. Keys that fail
/// to open are retried via [`retry_missing`](Self::retry_missing). Must be created, polled and
/// dropped on one thread (`RegNotifyChangeKeyValue` ties the notification to the calling thread).
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub(crate) struct ConsentRegWatcher {
    slots: Vec<WatchSlot>,
}

impl ConsentRegWatcher {
    /// `None` only if the OS refuses to create events. Keys that cannot be opened are retried
    /// later rather than making the watcher unavailable.
    pub fn new() -> Option<Self> {
        Self::with_keys(&[
            (HKEY_CURRENT_USER, WEBCAM_KEY),
            (HKEY_CURRENT_USER, MIC_KEY),
            (HKEY_LOCAL_MACHINE, WEBCAM_KEY),
            (HKEY_LOCAL_MACHINE, MIC_KEY),
        ])
    }

    /// Watches arbitrary `(root, subkey path)` pairs, one event each.
    fn with_keys(keys: &[(HKEY, PCWSTR)]) -> Option<Self> {
        let mut w = Self { slots: Vec::with_capacity(keys.len()) };
        for &(root, path) in keys {
            // SAFETY: creates a manual-reset event, closed in Drop (also when we bail out).
            // Manual-reset because the worker's `MsgWaitForMultipleObjectsEx` would otherwise
            // consume the signal, leaving `take_signaled` unable to tell which key fired.
            let event = unsafe { CreateEventW(None, true, false, None) }.ok()?;
            w.slots.push(WatchSlot { root, path, key: None, event });
        }
        for s in &mut w.slots {
            s.open();
        }
        Some(w)
    }

    /// Appends the events of the armed keys to a wait set.
    pub fn push_events(&self, out: &mut Vec<HANDLE>) {
        out.extend(self.slots.iter().filter(|s| s.key.is_some()).map(|s| s.event));
    }

    /// Consumes the signaled events, re-arming just those keys. Returns whether any fired.
    pub fn take_signaled(&mut self) -> bool {
        let mut any = false;
        for s in &mut self.slots {
            // SAFETY: the event handle is valid until Drop.
            if s.key.is_some() && unsafe { WaitForSingleObject(s.event, 0) } == WAIT_OBJECT_0 {
                any = true;
                s.arm();
            }
        }
        any
    }

    /// Whether some key is not being watched (could not be opened, or went away).
    pub fn has_missing(&self) -> bool {
        self.slots.iter().any(|s| s.key.is_none())
    }

    /// Tries to open the keys that are not watched yet. Returns whether any was newly opened
    /// (the caller should then re-read the state: it may have changed in between).
    pub fn retry_missing(&mut self) -> bool {
        let mut opened = false;
        for s in &mut self.slots {
            opened |= s.open();
        }
        opened
    }
}

impl Drop for ConsentRegWatcher {
    fn drop(&mut self) {
        // SAFETY: closes what `new` / `open` created.
        unsafe {
            for s in self.slots.drain(..) {
                if let Some(k) = s.key {
                    let _ = RegCloseKey(k);
                }
                let _ = CloseHandle(s.event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::WaitForMultipleObjects;

    #[test]
    fn consent_decision() {
        assert!(!consent_in_use(None, None));
        assert!(!consent_in_use(Some(0), None));
        assert!(!consent_in_use(Some(0), Some(0)));
        assert!(consent_in_use(Some(133_000_000_000_000_000), None));
        assert!(consent_in_use(Some(133_000_000_000_000_000), Some(0)));
        // Stopped after it started.
        assert!(!consent_in_use(Some(100), Some(200)));
        // Restarted without Stop being reset.
        assert!(consent_in_use(Some(300), Some(200)));
        // Start and stop in the same tick: not in use.
        assert!(!consent_in_use(Some(200), Some(200)));
    }

    /// Runs against a throwaway key under HKCU\Software (not the ConsentStore).
    #[test]
    fn watcher_retries_missing_keys_and_rearms_only_the_fired_key() {
        const SUBKEY: PCWSTR = w!("Software\\dyn-win-system-watcher-test");
        const PATH: &str = r"HKCU\Software\dyn-win-system-watcher-test";
        fn reg(args: &[&str]) {
            let _ = std::process::Command::new("reg").args(args).output();
        }
        fn settle() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                reg(&["delete", PATH, "/f"]);
            }
        }
        let _cleanup = Cleanup;
        reg(&["delete", PATH, "/f"]);

        // Key missing at start: watcher exists, reports it missing, retries fail quietly.
        let mut w = ConsentRegWatcher::with_keys(&[(HKEY_CURRENT_USER, SUBKEY)]).expect("watcher");
        assert!(w.has_missing());
        assert!(!w.take_signaled());
        assert!(!w.retry_missing());
        let mut events = Vec::new();
        w.push_events(&mut events);
        assert!(events.is_empty(), "missing keys are not in the wait set");

        // Key appears: the retry opens + arms it.
        reg(&["add", PATH, "/f"]);
        assert!(w.retry_missing());
        assert!(!w.has_missing());
        assert!(!w.retry_missing(), "already open: nothing newly opened");
        w.push_events(&mut events);
        assert_eq!(events.len(), 1);
        assert!(!w.take_signaled(), "arming must not itself signal");

        // Each change fires exactly once and re-arms its key.
        reg(&["add", PATH, "/v", "X", "/t", "REG_DWORD", "/d", "1", "/f"]);
        // The worker blocks on these handles with a wait function: that wait must not consume
        // the signal (manual-reset), or `take_signaled` could not tell which key fired.
        // SAFETY: waits on the watcher's own live event handle.
        let r = unsafe { WaitForMultipleObjects(&events, false, 2000) };
        assert_eq!(r, WAIT_OBJECT_0, "change must signal the key's event");
        assert!(w.take_signaled(), "signal survives the wait");
        assert!(!w.take_signaled(), "no duplicate signal for one change");
        reg(&["add", PATH, "/v", "X", "/t", "REG_DWORD", "/d", "2", "/f"]);
        settle();
        assert!(w.take_signaled(), "re-armed after the first signal");

        // Key deleted: one last signal, then it is reported missing again (not silently lost).
        reg(&["delete", PATH, "/f"]);
        settle();
        assert!(w.take_signaled());
        assert!(w.has_missing());
    }

    #[test]
    fn nonpackaged_path_decoding() {
        assert_eq!(
            nonpackaged_key_to_path("C:#Program Files#Zoom#bin#Zoom.exe"),
            "c:\\program files\\zoom\\bin\\zoom.exe"
        );
        assert_eq!(nonpackaged_key_to_path("plain.exe"), "plain.exe");
    }
}
