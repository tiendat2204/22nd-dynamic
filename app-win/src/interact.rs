//! What the island does with the hotkey, the keyboard, swipes, the peek and
//! a file drag nearing it (the controller's side of `keys`, `input` and
//! `dragnear`). Everything runs on the UI thread, per event.

use dyn_core::gesture::{seek_target, step_page, KeyCommand, SwipeDir};
use dyn_core::hotkey::HotkeyAction;

use crate::controller::{self, with_island};
use crate::island::{Mode, Page};
use crate::keys::{self, KeyEvent};

fn log_err(what: &str, r: Option<windows::core::Result<()>>) {
    if let Some(Err(e)) = r {
        eprintln!("22nd Dynamic: {what}: {e}");
    }
}

/// Install the keyboard handler and watch for drags nearing the island
/// (once, at attach).
pub fn attach() {
    keys::set_handler(on_key);
    crate::dragnear::start();
}

/// Let go of the hooks (shutdown).
pub fn shutdown() {
    crate::dragnear::stop();
    keys::release(false);
}

/// The global hotkey: open the island and take the keyboard, or close it and
/// give the keyboard back.
pub fn on_hotkey(a: HotkeyAction) {
    match a {
        HotkeyAction::ToggleIsland => toggle(),
    }
}

fn toggle() {
    let Some((mode, hidden, hit)) = with_island(|i| (i.mode(), i.user_hidden(), i.panel().hit_hwnd())) else { return };
    if hidden {
        return;
    }
    if mode == Mode::Expanded {
        close(true);
        return;
    }
    log_err("hotkey", with_island(|i| i.apply(Mode::Expanded, true)));
    keys::take(hit);
}

/// Back to the resting mode; `restore`: hand the keyboard back.
fn close(restore: bool) {
    log_err("close", with_island(|i| if i.mode() == Mode::Expanded { i.apply(i.resting_mode(), true) } else { Ok(()) }));
    keys::release(restore);
}

fn on_key(e: KeyEvent) {
    match e {
        KeyEvent::Command(KeyCommand::Seek(delta)) => {
            if let Some(to) = controller::media_position().and_then(|(pos, dur)| seek_target(pos, dur, delta)) {
                controller::action(&format!("seek:{to}"));
            }
        }
        KeyEvent::Command(KeyCommand::TogglePlay) => controller::action("toggle"),
        KeyEvent::Command(KeyCommand::Page(step)) => step_pages(step),
        KeyEvent::Command(KeyCommand::Close) => close(true),
        KeyEvent::Deactivated => {
            // Clicked elsewhere: close like a pointer leaving, unless pinned or hovered.
            let keep = with_island(|i| i.input_state().keep_expanded).unwrap_or(true) || crate::input::pointer_inside();
            if !keep {
                close(false);
            }
        }
    }
}

/// Move `step` pages along the tab row (wrapping).
fn step_pages(step: i32) {
    log_err(
        "page",
        with_island(|i| {
            let at = Page::ALL.iter().position(|&p| p == i.page()).unwrap_or(0);
            i.set_page(Page::ALL[step_page(at, Page::ALL.len(), step)])
        }),
    );
}

/// The island's mode or page changed: a closed island stops listening to the
/// keyboard and gives it back.
pub fn mode_changed() {
    if keys::active() && with_island(|i| i.mode()) != Some(Mode::Expanded) {
        keys::release(true);
    }
}

/// A committed swipe (`dir`) over the island in `mode`: next / previous
/// track on the pill, the next / previous page when expanded, dismissing
/// an activity or alert.
pub fn swipe(dir: SwipeDir, mode: Mode) {
    match mode {
        Mode::Expanded => step_pages(dir.sign()),
        Mode::Activity => controller::dismiss_activity(),
        Mode::Compact | Mode::Idle => {
            if controller::media_position().is_some() || with_island(|i| i.display_snapshot().has_media).unwrap_or(false) {
                controller::action(if dir == SwipeDir::Forward { "next" } else { "prev" });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_steps_walk_the_tab_row() {
        let at = |p: Page| Page::ALL.iter().position(|&x| x == p).unwrap();
        assert_eq!(Page::ALL[step_page(at(Page::Media), 4, 1)], Page::Shelf);
        assert_eq!(Page::ALL[step_page(at(Page::Media), 4, -1)], Page::System);
    }
}
