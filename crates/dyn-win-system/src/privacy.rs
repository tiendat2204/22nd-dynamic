//! Camera / microphone "in use" from the CapabilityAccessManager ConsentStore registry.

use dyn_core::PrivacyState;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET,
    REG_NOTIFY_CHANGE_NAME, REG_QWORD, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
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

/// Whether any app key under `parent` is currently using the device. `depth` 0 is the
/// `webcam` / `microphone` key (packaged apps + the `NonPackaged` container), depth 1 the
/// `NonPackaged` children.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
fn scan_consent_key(parent: HKEY, depth: u8, exes: &mut Option<Vec<String>>) -> bool {
    let mut name_buf = [0u16; 512];
    let mut idx = 0u32;
    loop {
        let mut len = name_buf.len() as u32;
        // SAFETY: `name_buf` is writable for `len` u16s.
        let r = unsafe {
            RegEnumKeyExW(parent, idx, Some(PWSTR(name_buf.as_mut_ptr())), &mut len, None, None, None, None)
        };
        if r != ERROR_SUCCESS {
            return false;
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
            scan_consent_key(sub, 1, exes)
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
            return true;
        }
    }
}

/// Checks both HKCU and HKLM for apps currently using the capability.
fn capability_in_use(path: PCWSTR, exes: &mut Option<Vec<String>>) -> bool {
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut key = HKEY::default();
        // SAFETY: opens, scans and closes a read-only key.
        unsafe {
            if RegOpenKeyExW(root, path, None, KEY_READ, &mut key) == ERROR_SUCCESS {
                let active = scan_consent_key(key, 0, exes);
                let _ = RegCloseKey(key);
                if active {
                    return true;
                }
            }
        }
    }
    false
}

/// Current camera / microphone usage from the ConsentStore.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub(crate) fn read_privacy() -> PrivacyState {
    let mut exes = None;
    PrivacyState {
        camera_in_use: capability_in_use(WEBCAM_KEY, &mut exes),
        mic_in_use: capability_in_use(MIC_KEY, &mut exes),
    }
}

/// Kernel-event watcher on the camera / microphone ConsentStore keys (HKCU + HKLM, whole
/// subtree). The event is signaled whenever any app starts or stops using either device, so the
/// worker sleeps in the kernel in between. Must be created, re-armed and dropped on one thread
/// (`RegNotifyChangeKeyValue` ties the notification to the calling thread).
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub(crate) struct ConsentRegWatcher {
    keys: Vec<HKEY>,
    event: HANDLE,
}

impl ConsentRegWatcher {
    pub fn new() -> Option<Self> {
        // SAFETY: creates an auto-reset event and opens notify keys; all closed in Drop.
        unsafe {
            let event = CreateEventW(None, false, false, None).ok()?;
            let mut keys = Vec::with_capacity(4);
            for (root, path) in [
                (HKEY_CURRENT_USER, WEBCAM_KEY),
                (HKEY_CURRENT_USER, MIC_KEY),
                (HKEY_LOCAL_MACHINE, WEBCAM_KEY),
                (HKEY_LOCAL_MACHINE, MIC_KEY),
            ] {
                let mut k = HKEY::default();
                if RegOpenKeyExW(root, path, None, KEY_NOTIFY | KEY_READ, &mut k) == ERROR_SUCCESS {
                    keys.push(k);
                }
            }
            if keys.is_empty() {
                let _ = CloseHandle(event);
                return None;
            }
            let w = Self { keys, event };
            w.rearm();
            Some(w)
        }
    }

    /// Registers for the next change; call after every signal.
    pub fn rearm(&self) {
        let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        for &k in &self.keys {
            // SAFETY: `k` is an open notify key; `event` outlives the registration.
            let _ = unsafe { RegNotifyChangeKeyValue(k, true, filter, Some(self.event), true) };
        }
    }

    pub fn event(&self) -> HANDLE {
        self.event
    }
}

impl Drop for ConsentRegWatcher {
    fn drop(&mut self) {
        // SAFETY: closes what `new` opened.
        unsafe {
            for k in self.keys.drain(..) {
                let _ = RegCloseKey(k);
            }
            let _ = CloseHandle(self.event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn nonpackaged_path_decoding() {
        assert_eq!(
            nonpackaged_key_to_path("C:#Program Files#Zoom#bin#Zoom.exe"),
            "c:\\program files\\zoom\\bin\\zoom.exe"
        );
        assert_eq!(nonpackaged_key_to_path("plain.exe"), "plain.exe");
    }
}
