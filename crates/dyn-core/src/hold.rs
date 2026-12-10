//! The island's own popups — a right-click menu, the Share sheet — *hold* the
//! open island. Without a hold, a hotkey-opened island closes as soon as one
//! of them appears: the popup takes the pointer (the island sees it leave and
//! collapses) or the keyboard (the island loses activation and stops
//! listening). While held, neither closes it; when the last popup ends,
//! [`after_hold`] decides once what the island does, from where the pointer
//! and the keyboard are by then. Pure, so the decision is tested on every host.

/// How long the Share sheet gets to take the foreground before the hold
/// gives up on it (it failed to show, or showed nothing) (s).
pub const SHEET_APPEAR_S: f64 = 3.0;

/// What the island does when the last popup that held it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterHold {
    /// The keyboard is back on the island: it stays open and keeps listening
    /// (←/→, Space, Tab, Esc work as before the popup).
    Resume,
    /// It stays open but no longer listens (the keyboard went elsewhere).
    Stay,
    /// Back to rest, as the pointer leaving or a click elsewhere would have done.
    Close,
    /// It is not open (closed meanwhile): nothing to do.
    Nothing,
}

/// The decision when the last hold ends. `expanded`: the island is open;
/// `keyboard`: it was opened by the hotkey and listens; `foreground_ours`: the
/// island's window has the keyboard again (the menu handed it back, the sheet
/// closed); `pinned`: keep expanded is on; `pointer_inside`: the pointer is
/// over the island.
pub fn after_hold(expanded: bool, keyboard: bool, foreground_ours: bool, pinned: bool, pointer_inside: bool) -> AfterHold {
    if !expanded {
        AfterHold::Nothing
    } else if keyboard && foreground_ours {
        AfterHold::Resume
    } else if pinned || pointer_inside {
        AfterHold::Stay
    } else {
        AfterHold::Close
    }
}

/// Follows the foreground window while the Share sheet is up, to tell when it
/// ends: the sheet takes the foreground (a window that is not the island's, in
/// some process), then the foreground either comes back to the island (the
/// sheet was dismissed) or moves to another process (a share target opened, or
/// the user clicked elsewhere). Windows tells nothing else about the sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SheetWatch {
    /// The process of the window that took the foreground first: the sheet.
    sheet: Option<u32>,
}

impl SheetWatch {
    /// The foreground moved to a window: the island's own (`island`), or one
    /// in process `pid`. True when the sheet is over.
    pub fn foreground(&mut self, island: bool, pid: u32) -> bool {
        match (self.sheet, island) {
            // Our own activation before the sheet shows.
            (None, true) => false,
            (None, false) => {
                self.sheet = Some(pid);
                false
            }
            // Back on the island: the sheet was dismissed.
            (Some(_), true) => true,
            // Another window of the sheet (a sub-page) keeps it; any other process ends it.
            (Some(sheet), false) => sheet != pid,
        }
    }

    /// [`SHEET_APPEAR_S`] passed: true when the sheet never took the foreground.
    pub fn timed_out(&self) -> bool {
        self.sheet.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_island_has_nothing_to_do() {
        for k in [false, true] {
            assert_eq!(after_hold(false, k, k, k, k), AfterHold::Nothing);
        }
    }

    #[test]
    fn the_hotkey_island_resumes_when_the_keyboard_comes_back() {
        assert_eq!(after_hold(true, true, true, false, false), AfterHold::Resume, "pointer gone: still open");
        assert_eq!(after_hold(true, true, true, true, true), AfterHold::Resume);
    }

    #[test]
    fn the_keyboard_gone_elsewhere_closes_unless_pinned_or_hovered() {
        assert_eq!(after_hold(true, true, false, false, false), AfterHold::Close, "a share target opened");
        assert_eq!(after_hold(true, true, false, true, false), AfterHold::Stay, "pinned");
        assert_eq!(after_hold(true, true, false, false, true), AfterHold::Stay, "pointer on it");
    }

    #[test]
    fn a_pointer_opened_island_follows_the_pointer() {
        // The menu hands the keyboard back to the app that had it: never ours.
        assert_eq!(after_hold(true, false, false, false, true), AfterHold::Stay);
        assert_eq!(after_hold(true, false, false, false, false), AfterHold::Close, "the leave the menu deferred");
        assert_eq!(after_hold(true, false, true, false, false), AfterHold::Close, "no keyboard mode to resume");
    }

    #[test]
    fn the_sheet_ends_when_the_island_gets_the_keyboard_back() {
        let mut w = SheetWatch::default();
        assert!(!w.foreground(true, 10), "our own activation first");
        assert!(!w.foreground(false, 42), "the sheet shows");
        assert!(!w.foreground(false, 42), "another page of the sheet");
        assert!(w.foreground(true, 10), "dismissed");
    }

    #[test]
    fn the_sheet_ends_when_another_app_takes_over() {
        let mut w = SheetWatch::default();
        assert!(!w.foreground(false, 42));
        assert!(w.foreground(false, 77), "the share target (or a click elsewhere)");
    }

    #[test]
    fn a_sheet_that_never_shows_times_out() {
        let mut w = SheetWatch::default();
        assert!(w.timed_out());
        w.foreground(true, 10);
        assert!(w.timed_out(), "only our own activation");
        w.foreground(false, 42);
        assert!(!w.timed_out());
    }
}
