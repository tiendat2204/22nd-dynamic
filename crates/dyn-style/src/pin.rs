//! Keep expanded (the pin): when the island may collapse and when it must
//! open. Pure, shared by both apps, so the pinned behaviour is tested once.

/// The pointer left the expanded island: it collapses unless it is pinned.
pub fn collapses_on_leave(keep_expanded: bool) -> bool {
    !keep_expanded
}

/// An activity over the expanded island ended: the island reopens when the
/// pointer is still over it (and hover opens it) — or always while pinned.
/// (Activities themselves are unchanged: they still show over a pinned island.)
pub fn reopens_after_activity(pointer_inside: bool, hover_open: bool, keep_expanded: bool) -> bool {
    keep_expanded || (pointer_inside && hover_open)
}

/// Pinned was switched off (the pin button, the Studio): an expanded island
/// with the pointer elsewhere goes back to rest now; with the pointer on it, it
/// collapses when the pointer leaves.
pub fn collapses_on_unpin(expanded: bool, pointer_inside: bool) -> bool {
    expanded && !pointer_inside
}

/// Pinned was switched on, or the app starts pinned: the island opens now.
pub fn expands_on_pin(keep_expanded: bool, expanded: bool) -> bool {
    keep_expanded && !expanded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinned_island_does_not_collapse() {
        assert!(collapses_on_leave(false));
        assert!(!collapses_on_leave(true));
    }

    #[test]
    fn an_activity_over_a_pinned_island_gives_it_back() {
        assert!(reopens_after_activity(true, true, false), "hovered");
        assert!(!reopens_after_activity(false, true, false), "pointer gone");
        assert!(!reopens_after_activity(true, false, false), "hover opening is off");
        assert!(reopens_after_activity(false, false, true), "pinned: always");
    }

    #[test]
    fn pinning_and_unpinning_move_the_island() {
        assert!(expands_on_pin(true, false));
        assert!(!expands_on_pin(true, true));
        assert!(!expands_on_pin(false, false));
        assert!(collapses_on_unpin(true, false), "pointer elsewhere: rest now");
        assert!(!collapses_on_unpin(true, true), "pointer on it: it collapses on leave");
        assert!(!collapses_on_unpin(false, false));
    }
}
