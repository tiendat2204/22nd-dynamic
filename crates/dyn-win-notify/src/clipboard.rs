//! Plain text onto the Windows clipboard (the banner's "Copy code" button).

use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;

/// Another app may hold the clipboard for a moment; try this many times, 10 ms apart.
const OPEN_TRIES: u32 = 10;

/// Puts `text` on the clipboard as Unicode text, replacing what is there. False when the
/// clipboard stayed busy or Windows refused. Call it from a thread without a clipboard
/// viewer of its own (any thread is fine; it opens the clipboard without an owner window).
pub fn copy_to_clipboard(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        let mut opened = false;
        for i in 0..OPEN_TRIES {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            if i + 1 < OPEN_TRIES {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if !opened {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes).ok()?;
            let dst = GlobalLock(mem) as *mut u16;
            if dst.is_null() {
                let _ = GlobalFree(Some(mem));
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(mem);
            // On success the clipboard owns the memory.
            if SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(mem.0))).is_err() {
                let _ = GlobalFree(Some(mem));
                return None;
            }
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}
