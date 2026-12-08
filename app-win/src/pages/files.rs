//! Shell file operations for the Shelf: the icon of a file (as PNG bytes for
//! `ImageSurface`) and opening a file with its default app.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP, DIBSECTION, HGDIOBJ};
use windows::Win32::System::Com::IBindCtx;
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, ShellExecuteW, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::png;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// Straight-alpha RGBA pixels of an icon-sized bitmap, from the raw BGRA rows
/// of a DIB section.
///
/// `rows` is `height` rows of `stride` bytes (top row first, after any flip).
/// The shell's icon bitmaps carry an alpha channel but some producers leave
/// it all zero (an opaque 24-bit image in a 32-bit bitmap): then the image is
/// opaque. Colour channels larger than alpha can only be straight alpha;
/// otherwise the data is premultiplied (the usual case).
pub fn rgba_from_bgra_rows(bgra: &[u8]) -> Vec<u8> {
    let pixels = bgra.as_chunks::<4>().0;
    if pixels.iter().all(|p| p[3] == 0) {
        let mut out = png::bgra_to_rgba(bgra);
        for px in out.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        return out;
    }
    let straight = pixels.iter().any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
    if straight {
        png::bgra_to_rgba(bgra)
    } else {
        png::unpremultiply_bgra(bgra)
    }
}

/// The icon the shell shows for `path`, `px` × `px` pixels, as a PNG.
/// `None` when the shell has none (the caller shows a generic glyph).
pub fn icon_png(path: &Path, px: u32) -> Option<Vec<u8>> {
    let px = px.clamp(16, 256);
    unsafe {
        let name = wide(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None::<&IBindCtx>).ok()?;
        let hbmp = factory.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let png = read_bitmap(HGDIOBJ(hbmp.0));
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        png
    }
}

/// Pixels of a 32-bit DIB section as a PNG.
unsafe fn read_bitmap(h: HGDIOBJ) -> Option<Vec<u8>> {
    let mut ds = DIBSECTION::default();
    let got = GetObjectW(h, std::mem::size_of::<DIBSECTION>() as i32, Some(&mut ds as *mut _ as *mut c_void));
    let bm: BITMAP = if got as usize >= std::mem::size_of::<DIBSECTION>() {
        ds.dsBm
    } else {
        // Not a DIB section: no bits to read.
        return None;
    };
    if bm.bmBitsPixel != 32 || bm.bmBits.is_null() || bm.bmWidth <= 0 || bm.bmHeight == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth as usize, bm.bmHeight.unsigned_abs() as usize);
    let stride = bm.bmWidthBytes as usize;
    let bits = std::slice::from_raw_parts(bm.bmBits as *const u8, stride * h);
    // biHeight > 0: bottom-up rows; flip so the top row comes first.
    let bottom_up = ds.dsBmih.biHeight > 0;
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = if bottom_up { h - 1 - y } else { y };
        bgra.extend_from_slice(&bits[row * stride..row * stride + w * 4]);
    }
    Some(png::encode_rgba(w as u32, h as u32, &rgba_from_bgra_rows(&bgra)))
}

/// Open `path` with its default app (a folder opens in Explorer).
pub fn open(path: &Path) {
    let name = wide(path);
    unsafe {
        let r = ShellExecuteW(None, w!("open"), PCWSTR(name.as_ptr()), None, None, SW_SHOWNORMAL);
        // ShellExecute reports success with a value above 32.
        if r.0 as isize <= 32 {
            eprintln!("22nd Dynamic: could not open {} (ShellExecute: {})", path.display(), r.0 as isize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplied_rows_are_unpremultiplied() {
        // 50 % alpha, colour channels 64 ≤ alpha → premultiplied: 64 → 128.
        let out = rgba_from_bgra_rows(&[64, 64, 64, 128, 0, 0, 0, 255]);
        assert_eq!(&out[..4], &[128, 128, 128, 128]);
        assert_eq!(&out[4..], &[0, 0, 0, 255]);
    }

    #[test]
    fn straight_alpha_rows_are_left_alone() {
        // A channel above alpha cannot be premultiplied.
        let out = rgba_from_bgra_rows(&[10, 20, 200, 100]);
        assert_eq!(out, [200, 20, 10, 100]);
    }

    #[test]
    fn rows_without_alpha_become_opaque() {
        let out = rgba_from_bgra_rows(&[1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(out, [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    fn init_com() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    }

    #[test]
    fn the_shell_gives_icons_for_files_and_folders() {
        init_com();
        let win = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
        for p in [win.join("explorer.exe"), win.clone()] {
            let png = icon_png(&p, 48).unwrap_or_else(|| panic!("no icon for {}", p.display()));
            assert_eq!(&png[1..4], b"PNG");
            // 48 × 48 (or larger when the shell returned a bigger size).
            let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
            assert!((16..=256).contains(&w), "{w}");
        }
    }

    #[test]
    fn a_missing_file_has_no_icon() {
        init_com();
        assert!(icon_png(Path::new("C:\\no\\such\\folder\\file.xyz"), 48).is_none());
    }
}
