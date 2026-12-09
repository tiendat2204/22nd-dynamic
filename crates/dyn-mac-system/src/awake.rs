//! Keep Awake on macOS: an IOPMAssertion (`PreventUserIdleDisplaySleep`, which also keeps the
//! system awake) held by [`dyn_core::awake::Holder`]'s thread. It shows in
//! `pmset -g assertions` while on and is released when turned off, when its time runs out, or
//! when the app exits.

use crate::cf;
use crate::ffi::*;
use dyn_core::awake::{Holder, KeepAwakeRequest, KeepAwakeState};
use dyn_core::EventSink;

/// The assertion's name in `pmset -g assertions`.
pub const REASON: &str = "22nd Dynamic: Keep Awake";

/// A held assertion; released on drop.
struct Assertion(IOPMAssertionID);

impl Assertion {
    fn take() -> Option<Assertion> {
        let kind = cf::string("PreventUserIdleDisplaySleep");
        let name = cf::string(REASON);
        let mut id: IOPMAssertionID = 0;
        // SAFETY: valid CFStrings and out-pointer for the call.
        let r = unsafe { IOPMAssertionCreateWithName(kind.0, kIOPMAssertionLevelOn, name.0, &mut id) };
        (r == 0).then_some(Assertion(id))
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        // SAFETY: our own assertion id, released once.
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

/// Keep Awake: on / off / for a while; every change is an `Event::KeepAwake`. Dropping it
/// releases the assertion.
pub struct KeepAwake(Holder);

impl KeepAwake {
    pub fn new(sink: EventSink) -> KeepAwake {
        KeepAwake(Holder::new(sink))
    }

    /// On for `minutes` (`None` = until turned off), or off.
    pub fn set(&mut self, on: bool, minutes: Option<u32>) {
        self.0.set(on, minutes, Assertion::take);
    }

    /// Apply a `keep-awake…` action.
    pub fn request(&mut self, r: KeepAwakeRequest) {
        let (on, minutes) = r.resolve(self.state().on);
        self.set(on, minutes);
    }

    pub fn state(&self) -> KeepAwakeState {
        self.0.state()
    }
}
