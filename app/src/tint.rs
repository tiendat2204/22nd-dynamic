//! Album-art accent: the dominant *vibrant* colour of the artwork.
//!
//! The artwork is drawn into a tiny 24×24 RGBA buffer, then pixels vote into
//! 12 hue buckets weighted by saturation × brightness. The winning bucket's
//! average colour is lifted to a readable brightness for use on dark glass.

use std::ffi::c_void;

use objc2_app_kit::NSImage;
use objc2_foundation::{NSPoint, NSRect, NSSize};

const SIDE: usize = 24;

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
    dominant(&buf)
}

/// Pure colour vote over RGBA8 pixels.
pub fn dominant(rgba: &[u8]) -> Option<(f64, f64, f64)> {
    let mut weight = [0f64; 12];
    let mut sum = [(0f64, 0f64, 0f64); 12];
    for &[pr, pg, pb, pa] in rgba.as_chunks::<4>().0 {
        if pa < 128 {
            continue;
        }
        let (r, g, b) = (pr as f64 / 255.0, pg as f64 / 255.0, pb as f64 / 255.0);
        let (h, s, v) = hsv(r, g, b);
        if s < 0.25 || v < 0.2 {
            continue;
        }
        let bucket = ((h / 30.0) as usize).min(11);
        let w = s * v;
        weight[bucket] += w;
        sum[bucket].0 += r * w;
        sum[bucket].1 += g * w;
        sum[bucket].2 += b * w;
    }
    let (best, &w) = weight.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    // Require a meaningful share of vivid pixels (≈ 4% of a fully vivid image).
    if w < (rgba.len() / 4) as f64 * 0.04 {
        return None;
    }
    let (r, g, b) = (sum[best].0 / w, sum[best].1 / w, sum[best].2 / w);
    let (h, s, _) = hsv(r, g, b);
    // Readable on dark glass: bright, fairly saturated.
    Some(from_hsv(h, s.clamp(0.45, 0.85), 0.95))
}

fn hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

fn from_hsv(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(px: [u8; 4], n: usize) -> Vec<u8> {
        px.iter().copied().cycle().take(n * 4).collect()
    }

    #[test]
    fn grey_art_has_no_accent() {
        assert_eq!(dominant(&image([128, 128, 128, 255], 100)), None);
    }

    #[test]
    fn red_art_gives_red_accent() {
        let (r, g, b) = dominant(&image([200, 30, 40, 255], 100)).unwrap();
        assert!(r > 0.8 && g < 0.5 && b < 0.5, "{r} {g} {b}");
    }

    #[test]
    fn majority_vivid_hue_wins() {
        let mut px = image([20, 60, 220, 255], 70);
        px.extend(image([220, 200, 30, 255], 30));
        let (r, _, b) = dominant(&px).unwrap();
        assert!(b > r);
    }
}
