//! What the island does with the hotkey, the keyboard, swipes, the peek and
//! a file drag nearing it (the controller's side of `keys`, `input` and
//! `dragnear`). Everything runs on the UI thread, per event.

use dyn_core::hotkey::HotkeyAction;
use dyn_style::gesture::SwipeDir;

use crate::controller::{self, with_island};
use crate::island::{Mode, Page};
use crate::keys::{self, seek_target, step_page, KeyCommand, KeyEvent};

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
    // An agent's ask card is up: the hotkey only lends the island the
    // keyboard (Esc then passes the request to the terminal); no button is
    // the default.
    if with_island(|i| i.ask_key().is_some()).unwrap_or(false) {
        keys::take(hit);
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
    // Over an ask card only Esc counts (no decision); everything else, Return
    // included, answers nothing.
    if let Some((key, ask_id)) = with_island(|i| i.ask_key()).flatten() {
        if matches!(e, KeyEvent::Command(KeyCommand::Close)) {
            controller::answer_agent(key, ask_id, dyn_core::agent::Decision::Pass);
            keys::release(true);
        }
        return;
    }
    match e {
        KeyEvent::Command(KeyCommand::Seek(delta)) => {
            if let Some(to) = controller::media_position().and_then(|(pos, dur)| seek_target(pos, dur, delta)) {
                controller::action(&format!("seek:{to}"));
            }
        }
        KeyEvent::Command(KeyCommand::TogglePlay) => controller::action("toggle"),
        KeyEvent::Command(KeyCommand::Page(step)) => step_pages(step),
        KeyEvent::Command(KeyCommand::Close) => close(true),
        // The Dev page's rows (Rex's Activity keys); elsewhere nothing.
        KeyEvent::Command(KeyCommand::Row(step)) => log_err("dev keys", with_island(|i| i.dev_page_select(step).map(|_| ()))),
        KeyEvent::Command(KeyCommand::Open) => {
            if let Some(a) = with_island(|i| i.dev_page_selected()).flatten() {
                crate::dev::run_action(&a);
            }
        }
        KeyEvent::Deactivated => {
            // Clicked elsewhere: close like a pointer leaving, unless pinned or hovered.
            let keep = with_island(|i| i.input_state().keep_expanded).unwrap_or(true) || crate::input::pointer_inside();
            if !keep {
                close(false);
            }
        }
        KeyEvent::HoldEnded => hold_ended(),
    }
}

/// Our menu / Share sheet is gone: keep the island (listening again if the
/// keyboard came back to it) or close it as the deferred leave / click
/// elsewhere would have.
fn hold_ended() {
    use dyn_core::hold::{after_hold, AfterHold};
    let Some((expanded, pinned)) = with_island(|i| (i.mode() == Mode::Expanded, i.input_state().keep_expanded)) else {
        return;
    };
    let (keyboard, ours) = (keys::active(), keys::has_foreground());
    // The keyboard went elsewhere meanwhile: stop listening whatever happens next.
    if keyboard && !ours {
        keys::release(false);
    }
    match after_hold(expanded, keyboard, ours, pinned, crate::input::pointer_over_hit()) {
        AfterHold::Resume | AfterHold::Stay | AfterHold::Nothing => {}
        AfterHold::Close => close(false),
    }
}

/// Move `step` pages along the tab row (wrapping).
fn step_pages(step: i32) {
    log_err(
        "page",
        with_island(|i| {
            let tabs = Page::tabs(i.dev_tab());
            let at = tabs.iter().position(|&p| p == i.page()).unwrap_or(0);
            i.set_page(tabs[step_page(at, tabs.len(), step)])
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

/// What a committed swipe does (macOS `gestures::swipe_action`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeAction {
    /// The pill with media: next / previous track (fingers left = next).
    Next,
    Prev,
    /// Expanded: the next / previous page.
    PageNext,
    PagePrev,
    /// An activity, alert or banner: swiped away.
    Dismiss,
}

/// The swipe's action in `mode` (`media`: a player is showing), if any
/// (the island then never stretches).
pub fn swipe_action(mode: Mode, media: bool, dir: SwipeDir) -> Option<SwipeAction> {
    let left = dir == SwipeDir::Left;
    match mode {
        Mode::Compact if media => Some(if left { SwipeAction::Next } else { SwipeAction::Prev }),
        Mode::Expanded => Some(if left { SwipeAction::PageNext } else { SwipeAction::PagePrev }),
        Mode::Activity => Some(SwipeAction::Dismiss),
        Mode::Compact | Mode::Idle => None,
    }
}

/// A swipe acts in the island's current state (so it may stretch).
pub fn swipes() -> bool {
    with_island(|i| swipe_action(i.mode(), i.display_snapshot().has_media, SwipeDir::Left).is_some()).unwrap_or(false)
}

/// A committed swipe (`dir`, the fingers' way) over the island in `mode`.
pub fn swipe(dir: SwipeDir, mode: Mode) {
    let media = with_island(|i| i.display_snapshot().has_media).unwrap_or(false);
    match swipe_action(mode, media, dir) {
        Some(SwipeAction::Next) => controller::action("next"),
        Some(SwipeAction::Prev) => controller::action("prev"),
        Some(SwipeAction::PageNext) => step_pages(1),
        Some(SwipeAction::PagePrev) => step_pages(-1),
        Some(SwipeAction::Dismiss) => controller::dismiss_activity(),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipes_per_mode() {
        use SwipeDir::{Left, Right};
        assert_eq!(swipe_action(Mode::Compact, true, Left), Some(SwipeAction::Next));
        assert_eq!(swipe_action(Mode::Compact, true, Right), Some(SwipeAction::Prev));
        assert_eq!(swipe_action(Mode::Compact, false, Left), None);
        assert_eq!(swipe_action(Mode::Expanded, false, Left), Some(SwipeAction::PageNext));
        assert_eq!(swipe_action(Mode::Expanded, true, Right), Some(SwipeAction::PagePrev));
        assert_eq!(swipe_action(Mode::Activity, false, Right), Some(SwipeAction::Dismiss));
        assert_eq!(swipe_action(Mode::Idle, true, Left), None);
    }

    #[test]
    fn page_steps_walk_the_tab_row() {
        let at = |p: Page| Page::ALL.iter().position(|&x| x == p).unwrap();
        assert_eq!(Page::ALL[step_page(at(Page::Media), 4, 1)], Page::Shelf);
        assert_eq!(Page::ALL[step_page(at(Page::Media), 4, -1)], Page::System);
    }
}
