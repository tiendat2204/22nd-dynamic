//! Keep Awake on Windows: a power request (`PowerCreateRequest` + `PowerSetRequest` for the
//! system and the display), held by [`dyn_core::awake::Holder`]'s thread. It shows in
//! `powercfg /requests` with its reason while on, and is cleared when turned off, when its
//! time runs out, or when the app exits.

use dyn_core::awake::{Holder, KeepAwakeRequest, KeepAwakeState};
use dyn_core::EventSink;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest,
};
use windows::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

/// What `powercfg /requests` shows next to the app.
pub const REASON: &str = "22nd Dynamic: Keep Awake";

/// A power request set for the system and the display; cleared and closed on drop.
struct PowerRequest(HANDLE);

impl PowerRequest {
    fn take() -> Option<PowerRequest> {
        let mut reason: Vec<u16> = REASON.encode_utf16().chain(std::iter::once(0)).collect();
        let ctx = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(reason.as_mut_ptr()) },
        };
        // SAFETY: `ctx` and the string it points to outlive the call (the string is copied).
        let h = unsafe { PowerCreateRequest(&ctx) }.ok()?;
        let req = PowerRequest(h);
        // SAFETY: a live request handle.
        unsafe {
            PowerSetRequest(req.0, PowerRequestSystemRequired).ok()?;
            PowerSetRequest(req.0, PowerRequestDisplayRequired).ok()?;
        }
        Some(req)
    }
}

impl Drop for PowerRequest {
    fn drop(&mut self) {
        // SAFETY: our own request handle; clearing an unset type fails harmlessly.
        unsafe {
            let _ = PowerClearRequest(self.0, PowerRequestDisplayRequired);
            let _ = PowerClearRequest(self.0, PowerRequestSystemRequired);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Keep Awake: on / off / for a while; every change is an `Event::KeepAwake`. Dropping it
/// releases the request.
pub struct KeepAwake(Holder);

impl KeepAwake {
    pub fn new(sink: EventSink) -> KeepAwake {
        KeepAwake(Holder::new(sink))
    }

    /// On for `minutes` (`None` = until turned off), or off.
    pub fn set(&mut self, on: bool, minutes: Option<u32>) {
        self.0.set(on, minutes, PowerRequest::take);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Takes a real power request and releases it at once (no lasting change).
    #[test]
    fn a_request_can_be_taken_and_released() {
        let r = PowerRequest::take();
        assert!(r.is_some());
        drop(r);
        let mut k = KeepAwake::new(Arc::new(|_| {}));
        k.request(KeepAwakeRequest::For(1));
        assert!(k.state().on && k.state().until.is_some());
        k.request(KeepAwakeRequest::Toggle);
        assert!(!k.state().on);
    }
}
