//! Pure pieces of the island's keyboard and gesture input on macOS: what a key does while
//! the island has the keyboard, what the hotkey does, what a two-finger swipe does in each
//! mode, and how much the island swells. No AppKit, so the tests run on every host
//! (`cargo test -p twentysecond-dynamic`). The AppKit side is `crate::input`.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use dyn_style::gesture::{SwipeDir, HOVER_BULGE, SWIPE_HOVER_FLOOR_MS};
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
    pub const DOWN: u16 = 125;
    pub const UP: u16 = 126;
    pub const RETURN: u16 = 36;
    pub const P: u16 = 35;
    pub const N: u16 = 45;
    pub const K: u16 = 40;
    pub const J: u16 = 38;
}

/// A key on the Dev page (`dyn_style::dev_page::nav`, Rex's list keys).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevKey {
    Up,
    Down,
    /// Return: the selected row's click.
    Open,
}

/// ↑ / ↓ (plain), ⌃P / ⌃N and ⌃K / ⌃J select rows; Return opens the
/// selected one. `control`: Control is held (and nothing but Shift else).
pub fn dev_key(code: u16, control: bool, plain: bool) -> Option<DevKey> {
    match (code, control, plain) {
        (vk::UP, _, true) | (vk::P | vk::K, true, _) => Some(DevKey::Up),
        (vk::DOWN, _, true) | (vk::N | vk::J, true, _) => Some(DevKey::Down),
        (vk::RETURN, _, true) => Some(DevKey::Open),
        _ => None,
    }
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

/// The page after (or before) `page` in tab order, wrapping; `dev`: the
/// Dev tab shows (`Page::tabs`).
pub fn cycle_page(page: Page, forward: bool, dev: bool) -> Page {
    let all = Page::tabs(dev);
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

/// The hover-open delay (ms) for the resting island: the user's `delay_ms`, at least
/// [`SWIPE_HOVER_FLOOR_MS`] where a swipe does something (`swipeable`, see [`swipes`]).
pub fn hover_open_delay_ms(delay_ms: u32, swipeable: bool) -> u32 {
    if swipeable && delay_ms > 0 { delay_ms.max(SWIPE_HOVER_FLOOR_MS) } else { delay_ms }
}

/// A scroll event's phase as far as hover-open cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase {
    /// Fingers touched the trackpad (`MayBegin`), or a gesture began / moved.
    Touch,
    /// The fingers lifted without scrolling (`MayBegin` then `Cancelled`).
    Lifted,
    /// A gesture ended after moving, or its momentum glide.
    Ended,
    /// A mouse wheel notch (no phase).
    Wheel,
}

/// The phase flags of one scroll event (`NSEvent.phase` / `momentumPhase`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhaseBits {
    /// `momentumPhase` is not None (the glide after lift-off).
    pub momentum: bool,
    /// `phase` is None (a mouse wheel, or a momentum event).
    pub none: bool,
    pub may_begin: bool,
    pub began: bool,
    pub changed: bool,
    pub ended: bool,
    pub cancelled: bool,
}

/// Classify a scroll event for hover-open. `moved`: this touch already began / changed
/// (fingers travelled); returns the phase and the new `moved`. A `Cancelled` counts as
/// [`ScrollPhase::Lifted`] only when the fingers never moved — a real swipe the system
/// cancels mid-way must not re-arm the open.
pub fn classify_scroll(b: PhaseBits, moved: bool) -> (ScrollPhase, bool) {
    if b.momentum {
        (ScrollPhase::Ended, false)
    } else if b.none {
        (ScrollPhase::Wheel, false)
    } else if b.cancelled {
        (if moved { ScrollPhase::Ended } else { ScrollPhase::Lifted }, false)
    } else if b.ended {
        (ScrollPhase::Ended, false)
    } else if b.began || b.changed {
        (ScrollPhase::Touch, true)
    } else if b.may_begin {
        (ScrollPhase::Touch, false)
    } else {
        // Stationary.
        (ScrollPhase::Touch, moved)
    }
}

/// A live two-finger gesture is over: an event with no phase that is not a momentum glide
/// (a mouse wheel), or fingers landing anew (`MayBegin`) — a lost `Ended` must not keep
/// the next gesture from starting its own axis lock.
pub fn ends_live_gesture(b: PhaseBits) -> bool {
    (b.none && !b.momentum) || b.may_begin
}

/// What a scroll over the resting island does to a pending hover-open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverOnScroll {
    /// Cancel it: a swipe (or the wheel's volume) is starting; the island stays as it is.
    Hold,
    /// The fingers rested and lifted without a swipe: hover-open counts again from now.
    Rearm,
    /// Nothing to do.
    Keep,
}

/// A scroll in `phase` over the island; `expanded`: it is open (hover-open does not apply).
/// After a real swipe or wheel scroll the island stays as it is until the pointer leaves
/// and comes back (the swipe was the intent, not opening).
pub fn hover_on_scroll(expanded: bool, phase: ScrollPhase) -> HoverOnScroll {
    match (expanded, phase) {
        (true, _) => HoverOnScroll::Keep,
        (false, ScrollPhase::Touch | ScrollPhase::Wheel) => HoverOnScroll::Hold,
        (false, ScrollPhase::Lifted) => HoverOnScroll::Rearm,
        (false, ScrollPhase::Ended) => HoverOnScroll::Keep,
    }
}

/// A trackpad scroll event starts a two-finger gesture: its `Began` phase, or a `Changed`
/// event with no gesture live (the `Began` went elsewhere — e.g. it landed just outside
/// the island's shape — so the axis lock must still run instead of every event counting
/// as vertical volume travel).
pub fn starts_gesture(began: bool, changed: bool, live: bool) -> bool {
    began || (changed && !live)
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
    fn dev_page_keys_select_and_open_rows() {
        assert_eq!(dev_key(vk::UP, false, true), Some(DevKey::Up));
        assert_eq!(dev_key(vk::DOWN, false, true), Some(DevKey::Down));
        assert_eq!(dev_key(vk::P, true, false), Some(DevKey::Up));
        assert_eq!(dev_key(vk::N, true, false), Some(DevKey::Down));
        assert_eq!(dev_key(vk::K, true, false), Some(DevKey::Up));
        assert_eq!(dev_key(vk::J, true, false), Some(DevKey::Down));
        assert_eq!(dev_key(vk::RETURN, false, true), Some(DevKey::Open));
        // Letters without Control type nothing here; Return with a chord passes.
        assert_eq!(dev_key(vk::N, false, true), None);
        assert_eq!(dev_key(vk::RETURN, false, false), None);
        assert_eq!(dev_key(vk::SPACE, false, true), None);
    }

    #[test]
    fn command_chords_pass_on() {
        assert_eq!(key_command(vk::TAB, false, false, false), None);
        assert_eq!(key_command(vk::LEFT, false, false, false), None);
    }

    #[test]
    fn pages_cycle_both_ways() {
        assert_eq!(cycle_page(Page::Media, true, false), Page::Shelf);
        assert_eq!(cycle_page(Page::System, true, false), Page::Media);
        assert_eq!(cycle_page(Page::Media, false, false), Page::System);
        assert_eq!(cycle_page(Page::Timer, false, false), Page::Shelf);
        assert_eq!(cycle_page(Page::System, true, true), Page::Dev);
        assert_eq!(cycle_page(Page::Dev, true, true), Page::Media);
        assert_eq!(cycle_page(Page::Media, false, true), Page::Dev);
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

    #[test]
    fn hover_open_waits_for_a_swipe_where_one_acts() {
        assert_eq!(hover_open_delay_ms(90, true), SWIPE_HOVER_FLOOR_MS);
        assert_eq!(hover_open_delay_ms(90, false), 90);
        assert_eq!(hover_open_delay_ms(600, true), 600);
        // "Open at once" stays at once.
        assert_eq!(hover_open_delay_ms(0, true), 0);
    }

    #[test]
    fn a_scroll_holds_hover_open_and_a_rest_rearms_it() {
        use ScrollPhase::*;
        assert_eq!(hover_on_scroll(false, Touch), HoverOnScroll::Hold);
        assert_eq!(hover_on_scroll(false, Wheel), HoverOnScroll::Hold);
        assert_eq!(hover_on_scroll(false, Lifted), HoverOnScroll::Rearm);
        assert_eq!(hover_on_scroll(false, Ended), HoverOnScroll::Keep);
        for p in [Touch, Lifted, Ended, Wheel] {
            assert_eq!(hover_on_scroll(true, p), HoverOnScroll::Keep);
        }
    }

    #[test]
    fn a_cancel_rearms_only_when_the_fingers_never_moved() {
        let may = PhaseBits { may_begin: true, ..Default::default() };
        let began = PhaseBits { began: true, ..Default::default() };
        let cancel = PhaseBits { cancelled: true, ..Default::default() };
        let (p, moved) = classify_scroll(may, false);
        assert_eq!((p, moved), (ScrollPhase::Touch, false));
        assert_eq!(classify_scroll(cancel, moved), (ScrollPhase::Lifted, false));
        let (p, moved) = classify_scroll(began, false);
        assert_eq!((p, moved), (ScrollPhase::Touch, true));
        assert_eq!(classify_scroll(cancel, moved), (ScrollPhase::Ended, false));
        let wheel = PhaseBits { none: true, ..Default::default() };
        assert_eq!(classify_scroll(wheel, true), (ScrollPhase::Wheel, false));
        let glide = PhaseBits { none: true, momentum: true, ..Default::default() };
        assert_eq!(classify_scroll(glide, false).0, ScrollPhase::Ended);
    }

    #[test]
    fn wheel_or_new_touch_ends_a_live_gesture() {
        assert!(ends_live_gesture(PhaseBits { none: true, ..Default::default() }));
        assert!(ends_live_gesture(PhaseBits { may_begin: true, ..Default::default() }));
        assert!(!ends_live_gesture(PhaseBits { none: true, momentum: true, ..Default::default() }));
        assert!(!ends_live_gesture(PhaseBits { changed: true, ..Default::default() }));
    }

    #[test]
    fn a_missed_began_still_starts_the_gesture() {
        assert!(starts_gesture(true, false, false));
        assert!(starts_gesture(true, false, true));
        assert!(starts_gesture(false, true, false));
        assert!(!starts_gesture(false, true, true));
        assert!(!starts_gesture(false, false, false));
    }
}
