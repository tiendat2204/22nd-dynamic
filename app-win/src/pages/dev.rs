//! Development flags of the pages (debug builds only; read here, nowhere else):
//! * `--shelf-store=<path>`: keep the shelf in that file instead of `%APPDATA%`.
//! * `--shelf-demo`: fill the shelf with a few system files (in memory unless
//!   `--shelf-store` is also given).
//! * `--timer-demo`: start a 25-minute run with 7:23 already used (the macOS
//!   `--widget-preview=timer` state).
//! * `--timer-demo=<minutes>:<skip seconds>`: the same with other numbers.
//! * `--shelf-hot`: show the drag-hover highlight of the drop zone (screenshots).
//! * `--selftest-drop=<file>`: 1.5 s after start, drag that file onto the
//!   island through real OLE with no mouse button (the pointer is parked over
//!   the island for the drop and put back); checks the whole drop path.
//!
//! What the island does with the pages' events is the controller's.

use std::path::PathBuf;
use std::time::Duration;

use windows::core::Result;

use super::Pages;

fn value(name: &str) -> Option<String> {
    std::env::args().find_map(|a| a.strip_prefix(name).map(str::to_string))
}

fn has(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

/// A handful of files that exist on every Windows install.
fn demo_files() -> Vec<PathBuf> {
    let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
    let sys = root.join("System32");
    vec![
        root.join("explorer.exe"),
        sys.join("notepad.exe"),
        sys.join("calc.exe"),
        sys.join("drivers").join("etc").join("hosts"),
        sys.join("cmd.exe"),
        root.join("Fonts"),
        sys.join("mspaint.exe"),
        sys.join("charmap.exe"),
        sys.join("control.exe"),
    ]
}

/// Parse `--timer-demo` / `--timer-demo=<minutes>:<skip seconds>`.
fn timer_demo() -> Option<(u32, Duration)> {
    if let Some(v) = value("--timer-demo=") {
        let (m, s) = v.split_once(':')?;
        return Some((m.parse().ok()?, Duration::from_secs(s.parse().ok()?)));
    }
    has("--timer-demo").then(|| (25, Duration::from_secs(7 * 60 + 23)))
}

/// Apply the dev flags to `pages`: the store before [`Pages::attach`], the rest
/// after (call it once attached).
pub fn dev_flags(pages: &Pages) -> Result<()> {
    let store = value("--shelf-store=").map(PathBuf::from);
    if store.is_some() || has("--shelf-demo") {
        pages.set_store_path(store)?;
    }
    if has("--shelf-demo") {
        pages.add_files(demo_files())?;
    }
    if has("--shelf-hot") {
        pages.set_drag_hot(true)?;
    }
    if let Some(file) = value("--selftest-drop=") {
        pages.selftest_drop(PathBuf::from(file), 1500);
    }
    if let Some((minutes, skip)) = timer_demo() {
        pages.demo_timer(minutes, skip)?;
    }
    Ok(())
}
