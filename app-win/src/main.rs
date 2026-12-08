//! 22nd Dynamic for Windows 11: the island on Windows.UI.Composition.
//!
//! The shape is a Composition visual tree driven by compositor springs (see
//! `motion`), so the app does no per-frame work: it only reacts to events.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Shared event types; the controller (media, system activities) builds on them.
use dyn_core as _;

#[cfg(windows)]
mod compose;
#[cfg(windows)]
mod defaults;
#[cfg(windows)]
mod island;
#[cfg(windows)]
mod motion;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
fn main() {
    eprintln!("app-win is the Windows build of 22nd Dynamic; use the `app` crate on macOS.");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = run() {
        eprintln!("22nd Dynamic: {e}");
        std::process::exit(1);
    }
}

/// `--demo` timer: cycles the modes every 1.5 s (one-shot chain).
#[cfg(windows)]
const DEMO_TIMER: usize = 1;
#[cfg(windows)]
const DEMO_STEP_MS: u32 = 1500;

#[cfg(windows)]
fn run() -> windows::core::Result<()> {
    use std::rc::Rc;

    use island::{Island, Mode};
    use window::{Panel, PanelEvent};

    let demo = std::env::args().skip(1).any(|a| a == "--demo");
    let Some(_instance) = window::single_instance() else {
        return Ok(()); // already running
    };
    window::set_dpi_awareness();
    let queue = window::dispatcher_queue()?;

    let panel = Panel::create()?;
    let glass = compose::Glass::new(panel.hwnd(), &defaults::glass())?;
    let island = Rc::new(Island::new(panel, glass)?);

    let handler = {
        let island = island.clone();
        move |event: PanelEvent| {
            let result = match event {
                PanelEvent::Timer(DEMO_TIMER) => {
                    island.panel().start_timer(DEMO_TIMER, DEMO_STEP_MS);
                    island.apply(island.mode().next_demo())
                }
                PanelEvent::Timer(_) => Ok(()),
                PanelEvent::Relayout => island.relayout(),
                PanelEvent::Material => island.refresh_material(),
            };
            if let Err(e) = result {
                eprintln!("22nd Dynamic: {event:?}: {e}");
            }
        }
    };
    island.panel().on_event(handler);
    island.apply(Mode::Idle)?;
    island.panel().show();
    if demo {
        island.panel().start_timer(DEMO_TIMER, DEMO_STEP_MS);
    }

    window::run_loop();

    // Orderly teardown: the handler (and its island reference) first, then
    // the island (visual tree, then both windows), then the DispatcherQueue.
    window::clear_handler();
    debug_assert_eq!(Rc::strong_count(&island), 1);
    drop(island);
    window::shutdown_queue(queue);
    Ok(())
}
