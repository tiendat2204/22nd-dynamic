//! Minimal CoreFoundation helpers (owned refs, typed dictionary lookups).

use crate::ffi::*;
use std::ffi::c_void;

/// Owned (+1) CF reference, released on drop.
pub struct Owned(pub CFTypeRef);

impl Owned {
    /// Wraps a +1 reference; `None` for null.
    pub fn new(r: CFTypeRef) -> Option<Self> {
        (!r.is_null()).then_some(Self(r))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: we hold a +1 reference that is non-null by construction.
        unsafe { CFRelease(self.0) }
    }
}

/// Creates an owned CFString from a Rust str.
pub fn string(s: &str) -> Owned {
    // SAFETY: bytes/len describe a valid UTF-8 buffer.
    let r = unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            s.as_ptr(),
            s.len() as CFIndex,
            kCFStringEncodingUTF8,
            0,
        )
    };
    Owned::new(r).expect("CFStringCreateWithBytes failed")
}

/// Converts a CFString (borrowed) to a Rust `String`.
///
/// # Safety
/// `s` must be null or a valid CFTypeRef.
pub unsafe fn to_string(s: CFTypeRef) -> Option<String> {
    if s.is_null() || CFGetTypeID(s) != CFStringGetTypeID() {
        return None;
    }
    let len = CFStringGetLength(s);
    let cap = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
    let mut buf = vec![0u8; cap as usize];
    if CFStringGetCString(s, buf.as_mut_ptr().cast(), cap, kCFStringEncodingUTF8) == 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    buf.truncate(end);
    String::from_utf8(buf).ok()
}

/// Borrowed dictionary lookup by string key.
///
/// # Safety
/// `d` must be a valid CFDictionary.
pub unsafe fn get(d: CFDictionaryRef, key: &str) -> *const c_void {
    let k = string(key);
    CFDictionaryGetValue(d, k.0)
}

/// # Safety
/// `v` must be null or a valid CFTypeRef.
pub unsafe fn as_i64(v: *const c_void) -> Option<i64> {
    if v.is_null() {
        return None;
    }
    let tid = CFGetTypeID(v);
    if tid == CFNumberGetTypeID() {
        let mut out: i64 = 0;
        (CFNumberGetValue(v, kCFNumberSInt64Type, (&mut out as *mut i64).cast()) != 0)
            .then_some(out)
    } else if tid == CFBooleanGetTypeID() {
        Some(CFBooleanGetValue(v) as i64)
    } else {
        None
    }
}

/// # Safety
/// `v` must be null or a valid CFTypeRef.
pub unsafe fn as_f64(v: *const c_void) -> Option<f64> {
    if v.is_null() || CFGetTypeID(v) != CFNumberGetTypeID() {
        return None;
    }
    let mut out: f64 = 0.0;
    (CFNumberGetValue(v, kCFNumberFloat64Type, (&mut out as *mut f64).cast()) != 0).then_some(out)
}

/// # Safety
/// `v` must be null or a valid CFTypeRef.
pub unsafe fn as_bool(v: *const c_void) -> Option<bool> {
    if v.is_null() {
        return None;
    }
    if CFGetTypeID(v) == CFBooleanGetTypeID() {
        Some(CFBooleanGetValue(v) != 0)
    } else {
        as_i64(v).map(|n| n != 0)
    }
}
