//! Ready-made glue between the pages and the island, for the demo build and
//! as the model for the controller: what the island does when a file drag
//! hovers, when the timer ticks, and when a run finishes.
//!
//! Dev flags (read here, nowhere else):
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

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use dyn_settings::Language;
use windows::core::Result;

use super::{focus_done_activity, PagesEvent};
use crate::island::{Island, Mode};
use crate::layout::Page;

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

/// Connect `island`'s pages: attach them to the hit window, react to their
/// events, apply the dev flags.
pub fn wire(island: &Rc<Island>) -> Result<()> {
    let pages = island.pages();

    let store = value("--shelf-store=").map(PathBuf::from);
    if store.is_some() || has("--shelf-demo") {
        pages.set_store_path(store)?;
    }
    if has("--shelf-demo") {
        pages.add_files(demo_files())?;
    }
    pages.attach(island.panel().hit_hwnd())?;

    if has("--shelf-hot") {
        pages.set_drag_hot(true)?;
    }
    if let Some(file) = value("--selftest-drop=") {
        pages.selftest_drop(PathBuf::from(file), 1500);
    }

    // The island is expanded because a drag hovers (collapse again if it leaves).
    let opened_by_drag = Cell::new(false);
    // Id of the "Focus complete" activity on screen, if ours.
    let activity_id = Cell::new(None::<u64>);
    let next_id = Cell::new(1u64 << 40);
    let weak = Rc::downgrade(island);
    pages.on_event(move |event| {
        let Some(island) = weak.upgrade() else { return };
        let result = (|| -> Result<()> {
            match event {
                PagesEvent::DragHover(true) => {
                    island.set_page(Page::Shelf)?;
                    if island.mode() != Mode::Expanded {
                        opened_by_drag.set(true);
                        island.apply(Mode::Expanded, true)?;
                    }
                }
                PagesEvent::DragHover(false) => {
                    if opened_by_drag.replace(false) && island.mode() == Mode::Expanded {
                        island.apply(island.resting_mode(), true)?;
                    }
                }
                PagesEvent::Dropped => opened_by_drag.set(false),
                PagesEvent::TimerChanged => {
                    let text = island.pages().timer_compact_text();
                    let mut d = island.display_snapshot();
                    if d.timer != text {
                        d.timer = text;
                        island.set_display(d)?;
                    }
                }
                PagesEvent::TimerFinished => {
                    let id = next_id.get();
                    next_id.set(id + 1);
                    activity_id.set(Some(id));
                    let mut d = island.display_snapshot();
                    d.activity = Some(focus_done_activity(Language::default(), id));
                    island.set_display(d)?;
                }
                PagesEvent::FinishedExpired => {
                    let mut d = island.display_snapshot();
                    if d.activity.as_ref().map(|a| a.id) == activity_id.take() && d.activity.is_some() {
                        d.activity = None;
                        island.set_display(d)?;
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("22nd Dynamic: pages: {event:?}: {e}");
        }
    });

    if let Some((minutes, skip)) = timer_demo() {
        pages.demo_timer(minutes, skip)?;
    }
    Ok(())
}
