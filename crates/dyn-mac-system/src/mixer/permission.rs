//! The audio-capture permission (`kTCCServiceAudioCapture`): no public API
//! checks or requests it, so this uses the TCC SPI the way FineTune's
//! `AudioRecordingPermission.swift` does (ronitsingh10/FineTune, GPL-3.0):
//! `dlopen` TCC.framework, `TCCAccessPreflight` / `TCCAccessRequest`. When the
//! SPI is missing the first tap still triggers the system prompt.

use crate::cf;
use block2::RcBlock;
use objc2::runtime::Bool;
use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

const TCC: &std::ffi::CStr = c"/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC";
const SERVICE: &str = "kTCCServiceAudioCapture";
const RTLD_NOW: i32 = 2;

extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type Preflight = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;
type Request = unsafe extern "C" fn(*const c_void, *const c_void, *const block2::Block<dyn Fn(Bool)>);

/// (preflight, request), resolved once (null when unavailable).
fn spi() -> (Option<Preflight>, Option<Request>) {
    static SPI: OnceLock<(usize, usize)> = OnceLock::new();
    let &(p, r) = SPI.get_or_init(|| {
        // SAFETY: dlopen / dlsym with NUL-terminated names; null on failure.
        unsafe {
            let h = dlopen(TCC.as_ptr(), RTLD_NOW);
            let found = if h.is_null() {
                (0, 0)
            } else {
                (dlsym(h, c"TCCAccessPreflight".as_ptr()) as usize, dlsym(h, c"TCCAccessRequest".as_ptr()) as usize)
            };
            // Logged once: without it the permission reads as unknown, so the
            // mixer lists apps but builds no taps.
            if found.0 == 0 || found.1 == 0 {
                eprintln!("22nd Dynamic: TCC SPI unavailable; the mixer cannot check the audio-capture permission and makes no taps");
            }
            found
        }
    });
    // SAFETY: non-null symbols of the documented-by-use signatures above.
    unsafe {
        (
            (p != 0).then(|| std::mem::transmute::<usize, Preflight>(p)),
            (r != 0).then(|| std::mem::transmute::<usize, Request>(r)),
        )
    }
}

/// `Some(true)` granted, `Some(false)` denied, `None` not asked yet / unknown.
pub fn status() -> Option<bool> {
    let (Some(preflight), _) = spi() else { return None };
    let service = cf::string(SERVICE);
    // SAFETY: a CFString service name, no options.
    match unsafe { preflight(service.0, std::ptr::null()) } {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// Ask for the permission (the system prompt shows once per app); `done`
/// gets the answer on an arbitrary thread. Granted already → `done(true)`.
pub fn request(done: impl Fn(bool) + Send + Sync + 'static) {
    if status() == Some(true) {
        done(true);
        return;
    }
    let (_, Some(request)) = spi() else { return };
    let service = cf::string(SERVICE);
    let block = RcBlock::new(move |granted: Bool| done(granted.as_bool()));
    // SAFETY: TCC copies the block; the service string lives for the call.
    unsafe { request(service.0, std::ptr::null(), &*block) };
}
