//! Built-in (laptop) panel brightness via `\\.\LCD`.

use dyn_core::{HudKind, HudState};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = 0x0023_0498;
/// `DISPLAYPOLICY_AC` / `DISPLAYPOLICY_DC` bits of `DISPLAY_BRIGHTNESS::ucDisplayPolicy`.
const POLICY_AC: u8 = 0x01;
const POLICY_DC: u8 = 0x02;

/// Picks the active level from a `DISPLAY_BRIGHTNESS` reply: the DC (battery) value only when
/// the policy is DC-only, otherwise AC. Clamped to `0..=100`.
pub(crate) fn pick_brightness(policy: u8, ac: u8, dc: u8) -> u8 {
    let v = if policy & POLICY_DC != 0 && policy & POLICY_AC == 0 {
        dc
    } else {
        ac
    };
    v.min(100)
}

/// Folds a fresh reading into `last`; returns the HUD when the level changed. The first
/// reading is a baseline; a failed read (`None`) keeps the last value.
pub(crate) fn brightness_hud(last: &mut Option<u8>, now: Option<u8>) -> Option<HudState> {
    let now = now?;
    let prev = last.replace(now);
    (prev.is_some() && prev != Some(now)).then(|| HudState {
        kind: HudKind::Brightness,
        level: f32::from(now) / 100.0,
        muted: false,
    })
}

/// Current built-in panel brightness in percent (`0..=100`), or `None` when there is no
/// internal panel (desktops, external-only setups). Cheap: one `DeviceIoControl`. Read-only.
pub fn read_laptop_brightness() -> Option<u8> {
    #[repr(C)]
    #[derive(Default)]
    struct DisplayBrightness {
        display_policy: u8,
        ac_brightness: u8,
        dc_brightness: u8,
    }
    // SAFETY: opens the LCD device read-only, one query into a correctly sized buffer, closes.
    unsafe {
        let handle = CreateFileW(
            w!("\\\\.\\LCD"),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        let mut db = DisplayBrightness::default();
        let mut returned = 0u32;
        let ok = DeviceIoControl(
            handle,
            IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
            None,
            0,
            Some((&raw mut db).cast()),
            std::mem::size_of::<DisplayBrightness>() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        (ok && returned >= 3)
            .then(|| pick_brightness(db.display_policy, db.ac_brightness, db.dc_brightness))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac_unless_dc_only() {
        assert_eq!(pick_brightness(POLICY_AC, 80, 40), 80);
        assert_eq!(pick_brightness(POLICY_DC, 80, 40), 40);
        assert_eq!(pick_brightness(POLICY_AC | POLICY_DC, 80, 40), 80);
        assert_eq!(pick_brightness(0, 80, 40), 80);
    }

    #[test]
    fn clamped_to_percent() {
        assert_eq!(pick_brightness(POLICY_AC, 250, 0), 100);
    }

    #[test]
    fn hud_only_on_change_after_a_baseline() {
        let mut last = None;
        assert_eq!(brightness_hud(&mut last, Some(60)), None); // baseline
        assert_eq!(brightness_hud(&mut last, Some(60)), None);
        let h = brightness_hud(&mut last, Some(45)).unwrap();
        assert_eq!(h.kind, HudKind::Brightness);
        assert!((h.level - 0.45).abs() < 1e-6 && !h.muted);
        // A failed read keeps the last value.
        assert_eq!(brightness_hud(&mut last, None), None);
        assert_eq!(last, Some(45));
        assert_eq!(
            brightness_hud(&mut last, Some(100)).map(|h| h.level),
            Some(1.0)
        );
    }

    #[test]
    fn reading_is_a_percent_or_none() {
        // Read-only; `None` on a desktop.
        if let Some(b) = read_laptop_brightness() {
            assert!(b <= 100);
        }
    }
}
