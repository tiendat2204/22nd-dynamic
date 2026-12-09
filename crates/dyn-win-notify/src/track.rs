//! Dedupe: which toasts and tab unread counts are news.
//!
//! The first pass after start / enable / access granted only seeds what is already there,
//! so old Action Center toasts and existing unread tabs never pop up as banners.

use crate::text::{hash_text, is_generic_brand_title};
use std::collections::{HashMap, HashSet};

/// Fingerprint of a toast, so a toast replaced in place (same `Id`) still counts as new
/// when its creation time or text changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToastSig {
    creation_ticks: i64,
    content_hash: u64,
}

/// Toasts seen in the Action Center, by id.
#[derive(Debug, Default)]
pub(crate) struct ToastTracker {
    seen: HashMap<u32, ToastSig>,
    seeded: bool,
}

impl ToastTracker {
    /// The toast is known with the same creation time: no need to read its text again.
    pub fn is_unchanged(&self, id: u32, creation_ticks: i64) -> bool {
        self.seeded && self.seen.get(&id).is_some_and(|prev| prev.creation_ticks == creation_ticks)
    }

    /// Records a toast; true when it is new or changed (never during the seeding pass).
    pub fn observe(&mut self, id: u32, creation_ticks: i64, app: &str, title: &str, body: &str) -> bool {
        let sig = ToastSig { creation_ticks, content_hash: hash_text(app, title, body) };
        let prev = self.seen.insert(id, sig);
        self.seeded && prev != Some(sig)
    }

    /// Ends a pass: forgets toasts no longer listed; later passes report news.
    pub fn end_pass(&mut self, live_ids: &HashSet<u32>) {
        self.seen.retain(|id, _| live_ids.contains(id));
        self.seeded = true;
    }

    /// Forget everything; the next pass seeds again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// One browser tab (or window title) showing an unread count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabUnread {
    /// Top-level browser window (`HWND` as `isize`).
    pub window: isize,
    pub brand: &'static str,
    pub count: u32,
    pub title: String,
}

/// Unread counts per (window, brand).
#[derive(Debug, Default)]
pub(crate) struct TabTracker {
    states: HashMap<(isize, &'static str), (u32, String)>,
    seeded: bool,
}

impl TabTracker {
    /// Folds one scan. Returns the first tab whose count went up, that newly appeared, or
    /// whose title changed to something more than the bare brand. The first scan only seeds.
    pub fn observe(&mut self, found: Vec<TabUnread>) -> Option<TabUnread> {
        let mut fresh = None;
        let mut live = HashSet::with_capacity(found.len());
        for tab in found {
            let key = (tab.window, tab.brand);
            live.insert(key);
            let prev = self.states.insert(key, (tab.count, tab.title.clone()));
            if !self.seeded || fresh.is_some() {
                continue;
            }
            let news = match prev {
                None => true,
                Some((count, title)) => {
                    tab.count > count || (tab.title != title && !is_generic_brand_title(tab.brand, &tab.title))
                }
            };
            if news {
                fresh = Some(tab);
            }
        }
        self.states.retain(|k, _| live.contains(k));
        self.seeded = true;
        fresh
    }

    /// Forget everything; the next scan seeds again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[u32]) -> HashSet<u32> {
        v.iter().copied().collect()
    }

    #[test]
    fn first_toast_pass_only_seeds() {
        let mut t = ToastTracker::default();
        assert!(!t.observe(1, 100, "Zalo", "An", "hi"));
        assert!(!t.observe(2, 200, "Mail", "x", ""));
        t.end_pass(&ids(&[1, 2]));
        assert!(t.is_unchanged(1, 100));
        assert!(!t.is_unchanged(3, 300));
    }

    #[test]
    fn new_and_replaced_toasts_are_news_repeats_are_not() {
        let mut t = ToastTracker::default();
        t.observe(1, 100, "Zalo", "An", "hi");
        t.end_pass(&ids(&[1]));

        assert!(!t.observe(1, 100, "Zalo", "An", "hi"), "same toast again");
        assert!(t.observe(2, 300, "Zalo", "Binh", "yo"), "new id");
        // same id, replaced in place with a new creation time
        assert!(t.observe(1, 400, "Zalo", "An", "hi"));
        t.end_pass(&ids(&[1, 2]));
        // same id and time, but the text changed
        assert!(t.observe(2, 300, "Zalo", "Binh", "yo yo"));
        assert!(!t.is_unchanged(1, 100));
        assert!(t.is_unchanged(1, 400));
    }

    #[test]
    fn dismissed_toasts_are_forgotten() {
        let mut t = ToastTracker::default();
        t.observe(1, 100, "a", "b", "c");
        t.end_pass(&ids(&[1]));
        t.end_pass(&ids(&[]));
        assert!(!t.is_unchanged(1, 100));
        assert!(t.observe(1, 100, "a", "b", "c"));
    }

    #[test]
    fn toast_reset_seeds_again() {
        let mut t = ToastTracker::default();
        t.observe(1, 100, "a", "b", "c");
        t.end_pass(&ids(&[1]));
        t.reset();
        assert!(!t.is_unchanged(1, 100));
        assert!(!t.observe(5, 500, "a", "b", "c"), "seeding again");
    }

    fn tab(window: isize, brand: &'static str, count: u32, title: &str) -> TabUnread {
        TabUnread { window, brand, count, title: title.into() }
    }

    #[test]
    fn first_tab_scan_only_seeds() {
        let mut t = TabTracker::default();
        assert_eq!(t.observe(vec![tab(1, "Instagram", 3, "Instagram")]), None);
        assert_eq!(t.observe(vec![tab(1, "Instagram", 3, "Instagram")]), None);
    }

    #[test]
    fn count_up_and_new_tabs_are_news() {
        let mut t = TabTracker::default();
        t.observe(vec![tab(1, "Instagram", 3, "Instagram")]);
        let up = tab(1, "Instagram", 4, "Instagram");
        assert_eq!(t.observe(vec![up.clone()]), Some(up.clone()));
        // count going down is not news
        assert_eq!(t.observe(vec![tab(1, "Instagram", 1, "Instagram")]), None);
        // a new brand in the same window, or the same brand in another window
        let zalo = tab(1, "Zalo", 1, "Zalo");
        assert_eq!(t.observe(vec![tab(1, "Instagram", 1, "Instagram"), zalo.clone()]), Some(zalo));
        let other = tab(2, "Instagram", 1, "Instagram");
        assert_eq!(
            t.observe(vec![tab(1, "Instagram", 1, "Instagram"), tab(1, "Zalo", 1, "Zalo"), other.clone()]),
            Some(other)
        );
    }

    #[test]
    fn title_change_is_news_unless_generic() {
        let mut t = TabTracker::default();
        t.observe(vec![tab(1, "Messenger", 2, "Messenger")]);
        let named = tab(1, "Messenger", 2, "An - Messenger");
        assert_eq!(t.observe(vec![named.clone()]), Some(named));
        assert_eq!(t.observe(vec![tab(1, "Messenger", 2, "Messenger")]), None, "back to the bare brand");
    }

    #[test]
    fn gone_tabs_are_forgotten_and_first_trigger_wins() {
        let mut t = TabTracker::default();
        t.observe(vec![tab(1, "Instagram", 3, "Instagram")]);
        assert_eq!(t.observe(vec![]), None);
        let a = tab(1, "Instagram", 3, "Instagram");
        let b = tab(1, "Zalo", 1, "Zalo");
        assert_eq!(t.observe(vec![a.clone(), b]), Some(a));
        // both were recorded: nothing new next time
        assert_eq!(t.observe(vec![tab(1, "Instagram", 3, "Instagram"), tab(1, "Zalo", 1, "Zalo")]), None);
    }

    #[test]
    fn tab_reset_seeds_again() {
        let mut t = TabTracker::default();
        t.observe(vec![]);
        t.reset();
        assert_eq!(t.observe(vec![tab(1, "Instagram", 3, "Instagram")]), None);
    }
}
