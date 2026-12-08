//! Album-art accent: the dominant *vibrant* colour of the artwork, shared by
//! the macOS and Windows apps (each supplies the pixels from its own image API).
//!
//! The artwork is drawn / scaled into a tiny [`SIDE`]×[`SIDE`] RGBA buffer,
//! then pixels vote into 12 hue buckets weighted by saturation × brightness.
//! The winning bucket's average colour is lifted to a readable brightness for
//! use on dark glass.

/// Side of the pixel sample the colour vote is meant to run on.
pub const SIDE: usize = 24;

/// Pure colour vote over straight-alpha RGBA8 pixels. `None` when the art
/// has no vivid hue (grey, transparent, empty).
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
    // No vivid pixel at all (also guards the division below), or too small a
    // share of vivid pixels (≈ 4% of a fully vivid image).
    if w <= 0.0 || w < (rgba.len() / 4) as f64 * 0.04 {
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
    fn transparent_grey_or_empty_art_never_gives_nan() {
        // Every pixel skipped: all weights stay 0, so no 0/0 colour.
        assert_eq!(dominant(&[]), None);
        assert_eq!(dominant(&image([200, 30, 40, 0], SIDE * SIDE)), None);
        assert_eq!(dominant(&image([0, 0, 0, 0], SIDE * SIDE)), None);
        assert_eq!(dominant(&image([90, 90, 90, 255], SIDE * SIDE)), None);
        // A buffer shorter than one pixel.
        assert_eq!(dominant(&[255, 0, 0]), None);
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

    #[test]
    fn accent_is_lifted_for_dark_glass() {
        // A dark, muted blue still comes out bright.
        let (r, g, b) = dominant(&image([30, 40, 90, 255], 100)).unwrap();
        assert!(r.max(g).max(b) > 0.9, "{r} {g} {b}");
        assert!([r, g, b].iter().all(|c| c.is_finite()));
    }
}
