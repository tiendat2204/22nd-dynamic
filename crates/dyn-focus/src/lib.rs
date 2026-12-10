//! The macOS Focus filter: a Swift `SetFocusFilterIntent` (`swift/FocusFilter.swift`,
//! linked as a static library by `build.rs`) reports the filter's values for the
//! Focus that is on, and Rust turns them into a [`dyn_core::focus::QuietLayer`].
//!
//! [`start`] registers the callback: the Swift side reads `.current` once (changes
//! missed while the app was quit) and then calls back on every `perform()` (a Focus
//! turned on, changed, or ended). The callback runs on an App Intents thread: hop
//! to the main thread before touching the UI.
//!
//! Without the Swift build (not a Mac host, `DYN_FOCUS_SKIP_SWIFT_BUILD`, or swiftc
//! failed) the crate is a stub with the same API: [`start`] returns `false` and
//! never calls back.

use dyn_core::focus::{Cards, QuietLayer};
use std::sync::OnceLock;

/// A parameter the filter leaves unset.
pub const UNSET: u8 = 255;

/// What the Swift side sends: five bytes, as `perform()` saw the filter.
/// `cards`: 0 all, 1 important only, 2 none; flags: 0 off, 1 on; [`UNSET`] = not set.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusFilterState {
    /// 1 = a Focus with this filter is on (some parameter is set).
    pub active: u8,
    pub cards: u8,
    pub peeks: u8,
    pub lyrics: u8,
    pub sounds: u8,
}

impl FocusFilterState {
    /// No Focus filter in force.
    pub const INACTIVE: FocusFilterState = FocusFilterState { active: 0, cards: UNSET, peeks: UNSET, lyrics: UNSET, sounds: UNSET };

    /// The filter is in force.
    pub fn is_active(&self) -> bool {
        self.active == 1
    }

    /// The layer this filter asks for, its unset values taken from `preset`;
    /// [`QuietLayer::OFF`] when no filter is in force.
    pub fn layer(&self, preset: &QuietLayer) -> QuietLayer {
        if !self.is_active() {
            return QuietLayer::OFF;
        }
        let flag = |v: u8, d: bool| match v {
            0 => false,
            1 => true,
            _ => d,
        };
        QuietLayer {
            cards: match self.cards {
                0 => Cards::All,
                1 => Cards::Important,
                2 => Cards::None,
                _ => preset.cards,
            },
            peeks: flag(self.peeks, preset.peeks),
            lyrics: flag(self.lyrics, preset.lyrics),
            sounds: flag(self.sounds, preset.sounds),
        }
    }
}

/// Called with every filter change (any thread).
pub type Callback = fn(FocusFilterState);

static CALLBACK: OnceLock<Callback> = OnceLock::new();

/// Copies the five bytes and hands them to the registered callback.
extern "C" fn trampoline(state: *const FocusFilterState) {
    if state.is_null() {
        return;
    }
    // SAFETY: the Swift side passes a pointer to five initialised bytes it owns for
    // the duration of the call; the struct is five `u8`s (alignment 1).
    let s = unsafe { *state };
    if let Some(cb) = CALLBACK.get() {
        cb(s);
    }
}

#[cfg(not(dyn_focus_stub))]
extern "C" {
    fn dyn_focus_register(cb: extern "C" fn(*const FocusFilterState));
}

/// Listen for the Focus filter (once per process; later calls do nothing).
/// Returns whether this build has a filter at all (`false`: the stub).
pub fn start(cb: Callback) -> bool {
    if CALLBACK.set(cb).is_err() {
        return available();
    }
    register();
    available()
}

#[cfg(not(dyn_focus_stub))]
fn register() {
    // SAFETY: registers a plain C function pointer that lives for the whole process.
    unsafe { dyn_focus_register(trampoline) }
}

#[cfg(dyn_focus_stub)]
fn register() {
    // Nothing calls back in the stub; the trampoline stays for the tests.
    let _ = trampoline as extern "C" fn(*const FocusFilterState);
}

/// This build has the Swift filter (not the stub).
pub fn available() -> bool {
    !cfg!(dyn_focus_stub)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(active: u8, cards: u8, peeks: u8, lyrics: u8, sounds: u8) -> FocusFilterState {
        FocusFilterState { active, cards, peeks, lyrics, sounds }
    }

    #[test]
    fn the_struct_is_five_bytes() {
        assert_eq!(std::mem::size_of::<FocusFilterState>(), 5);
        assert_eq!(std::mem::align_of::<FocusFilterState>(), 1);
    }

    #[test]
    fn inactive_holds_nothing() {
        let preset = QuietLayer::FOCUS_DEFAULT;
        assert_eq!(FocusFilterState::INACTIVE.layer(&preset), QuietLayer::OFF);
        // A Focus that ended: perform() with every value unset.
        assert_eq!(state(0, 2, 0, 0, 0).layer(&preset), QuietLayer::OFF);
    }

    #[test]
    fn set_values_win_and_unset_ones_come_from_the_preset() {
        let preset = QuietLayer { cards: Cards::None, peeks: true, lyrics: false, sounds: true };
        let l = state(1, 0, UNSET, 1, UNSET).layer(&preset);
        assert_eq!(l, QuietLayer { cards: Cards::All, peeks: true, lyrics: true, sounds: true });
        let l = state(1, UNSET, 0, UNSET, 0).layer(&preset);
        assert_eq!(l, QuietLayer { cards: Cards::None, peeks: false, lyrics: false, sounds: false });
        assert_eq!(state(1, 1, 0, 1, 0).layer(&preset), QuietLayer::FOCUS_DEFAULT);
    }

    #[test]
    fn the_trampoline_copies_and_forwards() {
        use std::sync::atomic::{AtomicU8, Ordering};
        static SEEN: AtomicU8 = AtomicU8::new(0);
        fn cb(s: FocusFilterState) {
            SEEN.store(s.cards + 10, Ordering::SeqCst);
        }
        let _ = start(cb);
        let s = state(1, 2, 0, 1, 0);
        trampoline(&s);
        trampoline(std::ptr::null());
        assert_eq!(SEEN.load(Ordering::SeqCst), 12);
    }
}
