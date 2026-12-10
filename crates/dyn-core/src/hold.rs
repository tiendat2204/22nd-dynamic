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

/// However the sheet behaves, the hold ends this long after it began (s): a
/// missed end can never leave the island stuck open for good.
pub const SHEET_MAX_S: f64 = 120.0;

/// Follows the Share sheet's window, to tell when it ends. Windows says
/// nothing about the sheet itself, and its host process may be a shared shell
/// process (Explorer, which also owns the desktop and the taskbar), so the
/// sheet is tracked by its *window*: the first window other than the island's
/// to take the foreground. It ends when that window is hidden or destroyed,
/// when the foreground comes back to the island, or when it moves to any
/// window that is neither the sheet nor owned by it. Window ids are opaque
/// (an `HWND`'s value).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SheetWatch {
    /// The sheet's window, once it took the foreground.
    sheet: Option<isize>,
}

impl SheetWatch {
    /// The foreground moved to `window`, whose root owner is `root_owner`
    /// (itself when unowned); `island`: it is the island's own window. True
    /// when the sheet is over.
    pub fn foreground(&mut self, island: bool, window: isize, root_owner: isize) -> bool {
        match (self.sheet, island) {
            // Our own activation before the sheet shows.
            (None, true) => false,
            (None, false) => {
                self.sheet = Some(window);
                false
            }
            // Back on the island: the sheet was dismissed.
            (Some(_), true) => true,
            // The sheet, or a dialog it owns, keeps it; anything else ends it
            // (a share target, the desktop, the taskbar, another app).
            (Some(sheet), false) => window != sheet && root_owner != sheet,
        }
    }

    /// The sheet's window, once known (to watch it being hidden or destroyed).
    pub fn sheet(&self) -> Option<isize> {
        self.sheet
    }

    /// `window` was hidden or destroyed: true when it is the sheet's.
    pub fn gone(&self, window: isize) -> bool {
        self.sheet == Some(window)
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
        assert!(!w.foreground(true, 1, 1), "our own activation first");
        assert!(!w.foreground(false, 42, 42), "the sheet shows");
        assert_eq!(w.sheet(), Some(42));
        assert!(!w.foreground(false, 42, 42), "the sheet again");
        assert!(!w.foreground(false, 43, 42), "a dialog the sheet owns");
        assert!(w.foreground(true, 1, 1), "dismissed");
    }

    #[test]
    fn any_other_window_ends_it_even_in_the_sheets_process() {
        // Desktop / taskbar live in Explorer, which may host the sheet too:
        // windows, not processes, tell them apart.
        let mut w = SheetWatch::default();
        assert!(!w.foreground(false, 42, 42));
        assert!(w.foreground(false, 77, 77), "the desktop, the taskbar, a share target");
    }

    #[test]
    fn the_sheet_ends_when_its_window_goes() {
        let mut w = SheetWatch::default();
        assert!(!w.gone(42), "nothing known yet");
        w.foreground(false, 42, 42);
        assert!(!w.gone(43), "some other window");
        assert!(w.gone(42), "hidden or destroyed");
    }

    #[test]
    fn a_sheet_that_never_shows_times_out() {
        let mut w = SheetWatch::default();
        assert!(w.timed_out());
        w.foreground(true, 1, 1);
        assert!(w.timed_out(), "only our own activation");
        w.foreground(false, 42, 42);
        assert!(!w.timed_out());
    }
}
