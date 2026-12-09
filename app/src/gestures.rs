//! Pure pieces of the island's keyboard and gesture input on macOS: what a key does while
//! the island has the keyboard, what the hotkey does, what a two-finger swipe does in each
//! mode, and how much the island swells. No AppKit, so the tests run on every host
//! (`cargo test -p twentysecond-dynamic`). The AppKit side is `crate::input`.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use dyn_style::gesture::{SwipeDir, HOVER_BULGE};
use dyn_style::layout::{Mode, Page};
use dyn_style::timing::ISLAND_PRESS;

/// Seconds ←/→ seek.
pub const SEEK_KEY_STEP: f64 = 10.0;

/// macOS virtual key codes (Carbon `kVK_*`).
pub mod vk {
    pub const TAB: u16 = 48;
    pub const SPACE: u16 = 49;
    pub const ESCAPE: u16 = 53;
    pub const LEFT: u16 = 123;
    pub const RIGHT: u16 = 124;
}

/// A key while the hotkey-opened island has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCmd {
    /// Seek back / forward [`SEEK_KEY_STEP`] seconds.
    SeekBack,
    SeekForward,
    PlayPause,
    NextPage,
    PrevPage,
    /// Close the island and give the keyboard back.
    Close,
}

/// The command for key `code`. `plain`: no Command / Control / Option held (those keys pass
/// on). Arrows repeat while held; the rest act once per press.
pub fn key_command(code: u16, shift: bool, plain: bool, repeat: bool) -> Option<KeyCmd> {
    if !plain {
        return None;
    }
    let cmd = match code {
        vk::LEFT => return Some(KeyCmd::SeekBack),
        vk::RIGHT => return Some(KeyCmd::SeekForward),
        vk::SPACE => KeyCmd::PlayPause,
        vk::TAB if shift => KeyCmd::PrevPage,
        vk::TAB => KeyCmd::NextPage,
        vk::ESCAPE => KeyCmd::Close,
        _ => return None,
    };
    (!repeat).then_some(cmd)
}

/// The page after (or before) `page` in tab order, wrapping.
pub fn cycle_page(page: Page, forward: bool) -> Page {
    let all = Page::ALL;
    let i = all.iter().position(|p| *p == page).unwrap_or(0);
    let n = all.len();
    all[if forward { (i + 1) % n } else { (i + n - 1) % n }]
}

/// What the global hotkey does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyStep {
    /// Open the island and take the keyboard.
    Open,
    /// Close it (and give the keyboard back).
    Close,
    /// Pinned open: take the keyboard / give it back, the island stays.
    Focus,
    Unfocus,
}

/// `expanded`: the island is open; `pinned`: Keep expanded; `keyed`: it has the keyboard.
pub fn hotkey_step(expanded: bool, pinned: bool, keyed: bool) -> HotkeyStep {
    match (expanded, pinned, keyed) {
        (false, ..) => HotkeyStep::Open,
        (true, true, true) => HotkeyStep::Unfocus,
        (true, true, false) => HotkeyStep::Focus,
        (true, false, _) => HotkeyStep::Close,
    }
}

/// What a committed two-finger swipe does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeAction {
    /// Compact media: next / previous track (fingers left = next).
    Next,
    Prev,
    /// Expanded: the next / previous page.
    PageNext,
    PagePrev,
    /// An activity or alert: swiped away.
    Dismiss,
}

/// The swipe's action in `mode` (`media`: a player is showing), `None` where a swipe does
/// nothing (the island then never stretches).
pub fn swipe_action(mode: Mode, media: bool, dir: SwipeDir) -> Option<SwipeAction> {
    let left = dir == SwipeDir::Left;
    match mode {
        Mode::Compact if media => Some(if left { SwipeAction::Next } else { SwipeAction::Prev }),
        Mode::Expanded => Some(if left { SwipeAction::PageNext } else { SwipeAction::PagePrev }),
        Mode::Activity => Some(SwipeAction::Dismiss),
        Mode::Compact | Mode::Idle => None,
    }
}

/// A swipe does something in `mode`: horizontal travel stretches the island.
pub fn swipes(mode: Mode, media: bool) -> bool {
    swipe_action(mode, media, SwipeDir::Left).is_some()
}

/// The pointer over the resting island bulges it (elastic motion only, never the open island).
pub fn bulges(mode: Mode, elastic: bool) -> bool {
    elastic && mode != Mode::Expanded
}

/// How much the resting island swells: a press (`ISLAND_PRESS`) on top of the hover bulge.
pub fn swell_scale(pressed: bool, bulged: bool) -> f64 {
    let press = if pressed { ISLAND_PRESS.swell } else { 1.0 };
    let bulge = if bulged { HOVER_BULGE } else { 1.0 };
    press * bulge
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_commands() {
        assert_eq!(key_command(vk::LEFT, false, true, false), Some(KeyCmd::SeekBack));
        assert_eq!(key_command(vk::RIGHT, false, true, false), Some(KeyCmd::SeekForward));
        assert_eq!(key_command(vk::SPACE, false, true, false), Some(KeyCmd::PlayPause));
        assert_eq!(key_command(vk::TAB, false, true, false), Some(KeyCmd::NextPage));
        assert_eq!(key_command(vk::TAB, true, true, false), Some(KeyCmd::PrevPage));
        assert_eq!(key_command(vk::ESCAPE, false, true, false), Some(KeyCmd::Close));
        assert_eq!(key_command(0, false, true, false), None);
    }

    #[test]
    fn held_arrows_repeat_other_keys_do_not() {
        assert_eq!(key_command(vk::RIGHT, false, true, true), Some(KeyCmd::SeekForward));
        assert_eq!(key_command(vk::SPACE, false, true, true), None);
        assert_eq!(key_command(vk::TAB, false, true, true), None);
        assert_eq!(key_command(vk::ESCAPE, false, true, true), None);
    }

    #[test]
    fn command_chords_pass_on() {
        assert_eq!(key_command(vk::TAB, false, false, false), None);
        assert_eq!(key_command(vk::LEFT, false, false, false), None);
    }

    #[test]
    fn pages_cycle_both_ways() {
        assert_eq!(cycle_page(Page::Media, true), Page::Shelf);
        assert_eq!(cycle_page(Page::System, true), Page::Media);
        assert_eq!(cycle_page(Page::Media, false), Page::System);
        assert_eq!(cycle_page(Page::Timer, false), Page::Shelf);
    }

    #[test]
    fn hotkey_toggles_and_focuses_a_pinned_island() {
        assert_eq!(hotkey_step(false, false, false), HotkeyStep::Open);
        assert_eq!(hotkey_step(false, true, false), HotkeyStep::Open);
        assert_eq!(hotkey_step(true, false, true), HotkeyStep::Close);
        assert_eq!(hotkey_step(true, false, false), HotkeyStep::Close);
        assert_eq!(hotkey_step(true, true, false), HotkeyStep::Focus);
        assert_eq!(hotkey_step(true, true, true), HotkeyStep::Unfocus);
    }

    #[test]
    fn swipes_per_mode() {
        use SwipeDir::{Left, Right};
        assert_eq!(swipe_action(Mode::Compact, true, Left), Some(SwipeAction::Next));
        assert_eq!(swipe_action(Mode::Compact, true, Right), Some(SwipeAction::Prev));
        assert_eq!(swipe_action(Mode::Compact, false, Left), None);
        assert_eq!(swipe_action(Mode::Expanded, false, Left), Some(SwipeAction::PageNext));
        assert_eq!(swipe_action(Mode::Expanded, true, Right), Some(SwipeAction::PagePrev));
        assert_eq!(swipe_action(Mode::Activity, false, Right), Some(SwipeAction::Dismiss));
        assert_eq!(swipe_action(Mode::Idle, false, Left), None);
        assert!(swipes(Mode::Activity, false) && !swipes(Mode::Idle, true));
    }

    #[test]
    fn bulge_and_press_swell() {
        assert!(bulges(Mode::Compact, true) && bulges(Mode::Idle, true) && bulges(Mode::Activity, true));
        assert!(!bulges(Mode::Expanded, true) && !bulges(Mode::Compact, false));
        assert_eq!(swell_scale(false, false), 1.0);
        assert_eq!(swell_scale(true, false), ISLAND_PRESS.swell);
        assert_eq!(swell_scale(false, true), HOVER_BULGE);
        assert!((swell_scale(true, true) - ISLAND_PRESS.swell * HOVER_BULGE).abs() < 1e-12);
    }
}
