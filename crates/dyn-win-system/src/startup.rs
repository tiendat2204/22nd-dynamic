//! Start with Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

/// Registry value name under the Run key.
pub(crate) const RUN_VALUE_NAME: &str = "22nd Dynamic";

/// The Run-key command line for an exe path: the path, quoted. `None` for paths that cannot be
/// stored safely (empty, or containing a quote or NUL).
pub(crate) fn run_command_for_exe(path: &str) -> Option<String> {
    if path.trim().is_empty() || path.contains('"') || path.contains('\0') {
        return None;
    }
    Some(format!("\"{path}\""))
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Whether the Run-key entry for this app exists.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub fn is_start_with_windows() -> bool {
    let name = wide_z(RUN_VALUE_NAME);
    let mut key = HKEY::default();
    // SAFETY: read-only open / query / close of the Run key.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return false;
        }
        let found =
            RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, None) == ERROR_SUCCESS;
        let _ = RegCloseKey(key);
        found
    }
}

/// Adds (the current exe, quoted) or removes the Run-key entry. Returns whether the registry
/// now matches `on`.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub fn set_start_with_windows(on: bool) -> bool {
    let name = wide_z(RUN_VALUE_NAME);
    let mut key = HKEY::default();
    // SAFETY: opens the Run key for writing, sets / deletes one value, closes it.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key) != ERROR_SUCCESS
        {
            return false;
        }
        let ok = if on {
            let cmd = std::env::current_exe()
                .ok()
                .and_then(|p| run_command_for_exe(&p.to_string_lossy()));
            match cmd {
                Some(cmd) => {
                    let w = wide_z(&cmd);
                    // SAFETY: reinterprets the UTF-16 buffer (incl. NUL) as bytes for REG_SZ.
                    let bytes = std::slice::from_raw_parts(w.as_ptr().cast::<u8>(), w.len() * 2);
                    RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes))
                        == ERROR_SUCCESS
                }
                None => false,
            }
        } else {
            let r = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND
        };
        let _ = RegCloseKey(key);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_the_path() {
        assert_eq!(
            run_command_for_exe(r"C:\Program Files\22nd Dynamic\22nd-dynamic.exe").as_deref(),
            Some(r#""C:\Program Files\22nd Dynamic\22nd-dynamic.exe""#)
        );
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert_eq!(run_command_for_exe(""), None);
        assert_eq!(run_command_for_exe("   "), None);
        assert_eq!(run_command_for_exe("C:\\a\"b.exe"), None);
        assert_eq!(run_command_for_exe("C:\\a\0b.exe"), None);
    }
}
