//! Launch at login via `SMAppService.mainAppService` (ServiceManagement, macOS 13+).
//!
//! Only works for a signed `.app` bundle; a bare `cargo run` binary reports
//! "not found" or fails to register, which the Studio shows as a status line.

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::msg_send;
use objc2_foundation::{NSError, NSInteger};

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NotRegistered,
    Enabled,
    RequiresApproval,
    /// No bundle / not signed / framework missing.
    Unavailable,
}

fn service() -> Option<Retained<AnyObject>> {
    // Only meaningful from inside an .app bundle.
    let exe = std::env::current_exe().ok()?;
    if !exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        return None;
    }
    let cls = AnyClass::get(c"SMAppService")?;
    unsafe { msg_send![cls, mainAppService] }
}

pub fn status() -> Status {
    let Some(svc) = service() else { return Status::Unavailable };
    let raw: NSInteger = unsafe { msg_send![&svc, status] };
    match raw {
        0 => Status::NotRegistered,
        1 => Status::Enabled,
        2 => Status::RequiresApproval,
        _ => Status::Unavailable,
    }
}

/// Register or unregister the app as a login item.
pub fn set(enabled: bool) -> Result<Status, String> {
    let Some(svc) = service() else { return Err(String::new()) };
    let result: Result<(), Retained<NSError>> = unsafe {
        if enabled {
            msg_send![&svc, registerAndReturnError: _]
        } else {
            msg_send![&svc, unregisterAndReturnError: _]
        }
    };
    result.map(|_| status()).map_err(|e| e.localizedDescription().to_string())
}
