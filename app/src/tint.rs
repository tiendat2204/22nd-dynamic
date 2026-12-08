//! Album-art accent: the dominant *vibrant* colour of the artwork.
//!
//! The artwork is drawn into a tiny 24×24 RGBA buffer with CoreGraphics; the
//! colour vote itself is shared with Windows ([`dyn_core::tint::dominant`]).

use std::ffi::c_void;

use objc2_app_kit::NSImage;
use objc2_foundation::{NSPoint, NSRect, NSSize};

const SIDE: usize = dyn_core::tint::SIDE;

#[repr(C)]
struct CGRectFFI {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(cs: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextDrawImage(c: *mut c_void, rect: CGRectFFI, image: *const c_void);
    fn CGContextRelease(c: *mut c_void);
}

/// kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
const BITMAP_INFO: u32 = 1 | (4 << 12);

/// Accent colour (sRGB 0..1) for an artwork image, if it has a vibrant hue.
pub fn accent_for(image: &NSImage) -> Option<(f64, f64, f64)> {
    let mut rect = NSRect::new(NSPoint::ZERO, NSSize::new(SIDE as f64, SIDE as f64));
    let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
    let mut buf = vec![0u8; SIDE * SIDE * 4];
    unsafe {
        let cs = CGColorSpaceCreateDeviceRGB();
        let ctx = CGBitmapContextCreate(buf.as_mut_ptr().cast(), SIDE, SIDE, 8, SIDE * 4, cs, BITMAP_INFO);
        CGColorSpaceRelease(cs);
        if ctx.is_null() {
            return None;
        }
        let img_ptr: *const c_void = (&*cg as *const objc2_core_graphics::CGImage).cast();
        CGContextDrawImage(ctx, CGRectFFI { x: 0.0, y: 0.0, w: SIDE as f64, h: SIDE as f64 }, img_ptr);
        CGContextRelease(ctx);
    }
    dyn_core::tint::dominant(&buf)
}
