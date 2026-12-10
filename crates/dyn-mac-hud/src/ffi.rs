//! Hand-written bindings for the few system APIs this crate needs.
#![allow(non_upper_case_globals, non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::{c_char, c_int, c_void, CStr};

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFMachPortRef = *mut c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CGEventRef = *mut c_void;
pub type CGEventTapProxy = *mut c_void;
pub type CGDirectDisplayID = u32;

pub type CGEventTapCallBack =
    unsafe extern "C" fn(CGEventTapProxy, u32, CGEventRef, *mut c_void) -> CGEventRef;

pub const kCGSessionEventTap: u32 = 1;
pub const kCGHeadInsertEventTap: u32 = 0;
pub const kCGEventTapOptionDefault: u32 = 0;
pub const kCGEventTapOptionListenOnly: u32 = 1;
pub const kCGEventTapDisabledByTimeout: u32 = 0xFFFF_FFFE;
pub const kCGEventTapDisabledByUserInput: u32 = 0xFFFF_FFFF;
pub const kCGEventSourceStateHIDSystemState: i32 = 1;

#[repr(C)]
pub struct Opaque {
    _p: [u8; 0],
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventGetFlags(event: CGEventRef) -> u64;
    /// `stateID`: [`kCGEventSourceStateHIDSystemState`].
    pub fn CGEventSourceFlagsState(state_id: i32) -> u64;
    pub fn CGMainDisplayID() -> CGDirectDisplayID;
    pub fn CGGetActiveDisplayList(
        max: u32,
        displays: *mut CGDirectDisplayID,
        count: *mut u32,
    ) -> i32;
    pub fn CGDisplayIsBuiltin(display: CGDirectDisplayID) -> u32;
    pub fn CGPreflightListenEventAccess() -> bool;
    /// Delivered on the registering thread's run loop (the main thread here).
    pub fn CGDisplayRegisterReconfigurationCallback(
        callback: CGDisplayReconfigurationCallBack,
        user_info: *mut c_void,
    ) -> i32;
    pub fn CGDisplayRemoveReconfigurationCallback(
        callback: CGDisplayReconfigurationCallBack,
        user_info: *mut c_void,
    ) -> i32;
}

pub type CGDisplayReconfigurationCallBack = unsafe extern "C" fn(CGDirectDisplayID, u32, *mut c_void);
/// `kCGDisplayBeginConfigurationFlag`: the change is about to happen (a
/// second call follows when it is done).
pub const kCGDisplayBeginConfigurationFlag: u32 = 1;

/// `NSOperatingSystemVersion`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct OsVersion {
    pub major: isize,
    pub minor: isize,
    pub patch: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFRunLoopCommonModes: CFStringRef;
    pub static kCFRunLoopDefaultMode: CFStringRef;
    pub static kCFBooleanTrue: CFTypeRef;
    pub static kCFBooleanFalse: CFTypeRef;
    pub static kCFTypeDictionaryKeyCallBacks: Opaque;
    pub static kCFTypeDictionaryValueCallBacks: Opaque;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFMachPortCreateRunLoopSource(
        alloc: *const c_void,
        port: CFMachPortRef,
        order: isize,
    ) -> CFRunLoopSourceRef;
    pub fn CFMachPortInvalidate(port: CFMachPortRef);
    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, return_after_source: u8) -> i32;
    pub fn CFRunLoopStop(rl: CFRunLoopRef);
    pub fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    pub fn CFDictionaryCreate(
        alloc: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: isize,
        key_callbacks: *const Opaque,
        value_callbacks: *const Opaque,
    ) -> CFDictionaryRef;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub static kAXTrustedCheckOptionPrompt: CFStringRef;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
}

// NSEvent lives in AppKit; we only message it through the runtime.
#[link(name = "AppKit", kind = "framework")]
extern "C" {}

// ------------------------------------------------------------------ CoreAudio

pub type AudioObjectID = u32;
pub type OSStatus = i32;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertyAddress {
    pub selector: u32,
    pub scope: u32,
    pub element: u32,
}

pub const fn fourcc(b: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*b)
}

pub const kAudioObjectSystemObject: AudioObjectID = 1;
pub const SCOPE_GLOBAL: u32 = fourcc(b"glob");
pub const SCOPE_OUTPUT: u32 = fourcc(b"outp");
pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = fourcc(b"dOut");
pub const kAudioDevicePropertyMute: u32 = fourcc(b"mute");
pub const kAudioDevicePropertyVolumeScalar: u32 = fourcc(b"volm");
pub const kAudioHardwareServiceDeviceProperty_VirtualMainVolume: u32 = fourcc(b"vmvc");

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    pub fn AudioObjectHasProperty(id: AudioObjectID, addr: *const PropertyAddress) -> u8;
    pub fn AudioObjectIsPropertySettable(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        out: *mut u8,
    ) -> OSStatus;
    pub fn AudioObjectGetPropertyData(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        io_size: *mut u32,
        out: *mut c_void,
    ) -> OSStatus;
    pub fn AudioObjectSetPropertyData(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
}

// The virtual main volume property is served by AudioToolbox on top of the HAL.
#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {}

// ------------------------------------------------------------------ dyld / objc runtime

pub const RTLD_LAZY: c_int = 0x1;
pub const RTLD_LOCAL: c_int = 0x4;

extern "C" {
    pub fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    pub fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

pub type Id = *mut c_void;
pub type Sel = *const c_void;

#[link(name = "objc")]
extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Id;
    pub fn sel_registerName(name: *const c_char) -> Sel;
    pub fn objc_msgSend();
    pub fn objc_autoreleasePoolPush() -> *mut c_void;
    pub fn objc_autoreleasePoolPop(pool: *mut c_void);
}

pub fn sel(name: &CStr) -> Sel {
    // SAFETY: name is a valid NUL-terminated string.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// Runs `f` inside an Objective-C autorelease pool.
pub fn autoreleasepool<R>(f: impl FnOnce() -> R) -> R {
    struct Pool(*mut c_void);
    impl Drop for Pool {
        fn drop(&mut self) {
            // SAFETY: pops the pool pushed below, on the same thread.
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }
    // SAFETY: plain runtime call.
    let _pool = Pool(unsafe { objc_autoreleasePoolPush() });
    f()
}

/// `objc_msgSend` cast to a concrete signature. On arm64 / x86_64 every
/// non-struct return goes through plain `objc_msgSend`.
macro_rules! msg {
    ($obj:expr, $sel:expr $(, $arg:expr => $ty:ty)* ; -> $ret:ty) => {{
        let f: unsafe extern "C" fn($crate::ffi::Id, $crate::ffi::Sel $(, $ty)*) -> $ret =
            std::mem::transmute($crate::ffi::objc_msgSend as unsafe extern "C" fn());
        f($obj, $sel $(, $arg)*)
    }};
}
pub(crate) use msg;

/// `[obj respondsToSelector:sel]`.
///
/// # Safety
/// `obj` must be a valid Objective-C object or class.
pub unsafe fn responds(obj: Id, s: Sel) -> bool {
    msg!(obj, sel(c"respondsToSelector:"), s => Sel; -> i8) != 0
}

/// Opens a framework binary with `dlopen`; never closed (lives for the process).
pub fn open_framework(path: &CStr) -> Option<*mut c_void> {
    // SAFETY: valid C string; dlopen is thread-safe.
    let h = unsafe { dlopen(path.as_ptr(), RTLD_LAZY | RTLD_LOCAL) };
    (!h.is_null()).then_some(h)
}

/// Looks up `name` in `handle`.
pub fn symbol(handle: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    // SAFETY: handle came from dlopen; name is a valid C string.
    let p = unsafe { dlsym(handle, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}
