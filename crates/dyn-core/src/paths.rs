//! Per-user data folder shared by every 22nd Dynamic build.
//!
//! This is the single place that knows where each OS keeps app data, so the
//! platform-neutral crates (`dyn-settings`, `dyn-widgets`) stay free of
//! `cfg(target_os)`.

use std::path::PathBuf;

/// Folder name under the OS data directory.
pub const APP_DIR: &str = "22nd Dynamic";

/// `~/Library/Application Support/22nd Dynamic` on macOS,
/// `%APPDATA%\22nd Dynamic` on Windows, `~/.config/22nd Dynamic` elsewhere.
/// `None` if the base environment variable is not set.
pub fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support");
    #[cfg(target_os = "windows")]
    let dir = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let dir = PathBuf::from(std::env::var_os("HOME")?).join(".config");
    Some(dir.join(APP_DIR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_ends_with_app_folder() {
        if let Some(d) = data_dir() {
            assert!(d.ends_with(APP_DIR), "{}", d.display());
            #[cfg(target_os = "macos")]
            assert!(
                d.to_string_lossy().contains("Library/Application Support"),
                "{}",
                d.display()
            );
        }
    }
}
