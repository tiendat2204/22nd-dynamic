//! System accessibility switches the island follows (`UISettings`):
//!
//! - **Animation effects** (Settings ▸ Accessibility ▸ Visual effects;
//!   `AnimationsEnabled`): off = reduce motion. Springs become short
//!   cross-fades (`dyn_style::motion`), no glint, no press scale.
//! - **Transparency effects** (`AdvancedEffectsEnabled`): off = the solid
//!   fallback material instead of the blurred glass (the same path as Energy
//!   Saver, see `compose::translucency_allowed`).
//!
//! - **High Contrast** (`SPI_GETHIGHCONTRAST`): the island's high-contrast
//!   look ([`crate::contrast`]). Windows broadcasts `WM_SETTINGCHANGE` /
//!   `WM_SYSCOLORCHANGE` when it is switched, which the panel turns into
//!   `PanelEvent::Material` too.
//!
//! All are read live. `UISettings` raises its change events on a background
//! thread, so [`watch`] only posts [`WM_ACCESSIBILITY`] to the panel; the
//! panel turns it into `PanelEvent::Material` on the UI thread, which re-reads
//! both switches.

use std::cell::OnceCell;

use windows::core::{IInspectable, Result};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_WINDOW, COLOR_WINDOWTEXT};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::HIGHCONTRASTW;
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_APP,
};
use windows::UI::ViewManagement::{UISettings, UISettingsAnimationsEnabledChangedEventArgs};

/// Posted to the panel when an accessibility switch changed.
pub const WM_ACCESSIBILITY: u32 = WM_APP + 3;

thread_local! {
    /// One `UISettings` per (UI) thread; `None` if it can't be created.
    static SETTINGS: OnceCell<Option<UISettings>> = const { OnceCell::new() };
}

fn with_settings<T>(f: impl FnOnce(&UISettings) -> Result<T>) -> Option<T> {
    SETTINGS.with(|s| s.get_or_init(|| UISettings::new().ok()).as_ref().and_then(|u| f(u).ok()))
}

/// Windows animation effects are on (no reduce motion). On when unknown.
pub fn animations_enabled() -> bool {
    with_settings(|u| u.AnimationsEnabled()).unwrap_or(true)
}

/// Windows transparency effects are on. Falls back to the `EnableTransparency`
/// registry value when `UISettings` can't tell; on when both are unknown.
pub fn transparency_enabled() -> bool {
    with_settings(|u| u.AdvancedEffectsEnabled()).unwrap_or_else(registry_transparency)
}

/// Windows High Contrast is on (Settings ▸ Accessibility ▸ Contrast themes).
/// Off when it can't be read.
pub fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    // SAFETY: `hc` is a valid HIGHCONTRASTW with its size set, as SPI_GETHIGHCONTRAST requires.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    crate::contrast::is_on(read.is_ok().then_some(hc.dwFlags.0))
}

/// The High Contrast outline colour (sRGB) for the current contrast theme
/// ([`crate::contrast::outline`]).
pub fn contrast_outline() -> (f32, f32, f32) {
    // SAFETY: plain reads of system colours.
    let (text, window) = unsafe { (GetSysColor(COLOR_WINDOWTEXT), GetSysColor(COLOR_WINDOW)) };
    crate::contrast::outline(crate::contrast::from_colorref(text), crate::contrast::from_colorref(window))
}

fn registry_transparency() -> bool {
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value` / `size` are valid for the DWORD read.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            windows::core::w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    reads_on(err.is_ok(), value)
}

/// A registry switch: on unless it was read and is 0.
fn reads_on(read: bool, value: u32) -> bool {
    !read || value != 0
}

/// Change notifications, posted to a window as [`WM_ACCESSIBILITY`].
/// Unregistered on drop.
pub struct Watcher {
    settings: UISettings,
    animations: Option<i64>,
    effects: Option<i64>,
}

/// Post [`WM_ACCESSIBILITY`] to `hwnd` whenever animation or transparency
/// effects are switched. `None` if `UISettings` is unavailable. Failures are
/// logged (stderr, the log file in release builds).
pub fn watch(hwnd: HWND) -> Option<Watcher> {
    let Some(settings) = with_settings(|u| Ok(u.clone())) else {
        eprintln!("22nd Dynamic: UISettings unavailable: accessibility changes are not watched");
        return None;
    };
    // The handlers run on a background thread: only post (HWND as an integer
    // so the closure is Send).
    let target = hwnd.0 as isize;
    let notify = move || unsafe {
        let _ = PostMessageW(Some(HWND(target as *mut _)), WM_ACCESSIBILITY, WPARAM(0), LPARAM(0));
    };
    let animations = settings
        .AnimationsEnabledChanged(&TypedEventHandler::<UISettings, UISettingsAnimationsEnabledChangedEventArgs>::new(
            move |_, _| {
                notify();
                Ok(())
            },
        ))
        .map_err(|e| eprintln!("22nd Dynamic: AnimationsEnabledChanged not watched: {e}"))
        .ok();
    let effects = settings
        .AdvancedEffectsEnabledChanged(&TypedEventHandler::<UISettings, IInspectable>::new(move |_, _| {
            notify();
            Ok(())
        }))
        .map_err(|e| eprintln!("22nd Dynamic: AdvancedEffectsEnabledChanged not watched: {e}"))
        .ok();
    Some(Watcher { settings, animations, effects })
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(t) = self.animations.take() {
            let _ = self.settings.RemoveAnimationsEnabledChanged(t);
        }
        if let Some(t) = self.effects.take() {
            let _ = self.settings.RemoveAdvancedEffectsEnabledChanged(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_switch_defaults_on() {
        assert!(reads_on(false, 0), "unreadable = on");
        assert!(reads_on(true, 1));
        assert!(!reads_on(true, 0));
    }

    #[test]
    fn switches_can_be_read() {
        // Whatever the machine's settings, reading them must not panic and the
        // watcher must register and unregister cleanly.
        let _ = (animations_enabled(), transparency_enabled(), high_contrast(), contrast_outline());
        drop(watch(HWND::default()));
    }
}
