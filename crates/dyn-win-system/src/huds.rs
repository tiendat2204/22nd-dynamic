//! System HUD sources on the worker thread, all event-driven through one hidden message-only
//! window that exists only while system HUDs are enabled:
//!
//! - Caps / Num Lock: Raw Input keyboard sink (`RIDEV_INPUTSINK`, listen-only: nothing is
//!   swallowed or delayed). Only `VK_CAPITAL` / `VK_NUMLOCK` presses mark the state dirty; the
//!   worker then reads the toggle bits with `GetKeyState`.
//! - Brightness (laptops with an internal panel only): power-setting notifications for the
//!   current / configured panel brightness; the worker then reads `\\.\LCD`.
//! - USB devices: `RegisterDeviceNotification` for `GUID_DEVINTERFACE_USB_DEVICE`
//!   (`WM_DEVICECHANGE` arrival / removal with the device-interface path).
//!
//! The window procedure only records what happened ([`take_signals`]); the worker turns that
//! into events after pumping messages.

use crate::devices::instance_id_from_interface_path;
use std::cell::RefCell;
use windows::core::{w, GUID};
use windows::Win32::Devices::Usb::GUID_DEVINTERFACE_USB_DEVICE;
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
    POWERBROADCAST_SETTING,
};
use windows::Win32::System::SystemServices::{
    GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS, GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CAPITAL, VK_NUMLOCK};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, RegisterDeviceNotificationW,
    UnregisterDeviceNotification, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE,
    DBT_DEVTYP_DEVICEINTERFACE, DEVICE_NOTIFY_WINDOW_HANDLE, DEV_BROADCAST_DEVICEINTERFACE_W,
    DEV_BROADCAST_HDR, HDEVNOTIFY, HWND_MESSAGE, PBT_POWERSETTINGCHANGE, WM_DEVICECHANGE, WM_INPUT,
    WM_POWERBROADCAST, WNDCLASSW,
};

const HID_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_KEYBOARD: u16 = 0x06;
const BRIGHTNESS_SETTINGS: [GUID; 2] = [
    GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
    GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS,
];

/// What the window procedure saw since the last [`take_signals`].
#[derive(Debug, Default)]
pub(crate) struct Signals {
    /// Caps Lock or Num Lock was pressed / released.
    pub lock_keys: bool,
    /// A brightness power setting changed.
    pub brightness: bool,
    /// USB devices: `(instance id, arrived)` in order.
    pub devices: Vec<(String, bool)>,
}

thread_local! {
    static SIGNALS: RefCell<Signals> = RefCell::default();
}

/// Takes what happened since the last call. Worker thread only.
pub(crate) fn take_signals() -> Signals {
    SIGNALS.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// Current `(caps, num)` toggle state.
pub(crate) fn read_lock_keys() -> (bool, bool) {
    // SAFETY: plain queries.
    unsafe {
        (
            GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0,
            GetKeyState(VK_NUMLOCK.0 as i32) & 1 != 0,
        )
    }
}

/// Whether a `WM_INPUT` is a Caps / Num Lock key event.
///
/// # Safety
/// `lparam` must be the `HRAWINPUT` of a `WM_INPUT` being handled.
unsafe fn is_lock_key_input(lparam: LPARAM) -> bool {
    let mut raw = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    // SAFETY: `raw` is large enough for any keyboard packet; `size` says so.
    let n = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut _),
            RID_INPUT,
            Some((&raw mut raw).cast()),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if n == u32::MAX || n == 0 || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return false;
    }
    // SAFETY: the header says this is a keyboard packet.
    let vk = unsafe { raw.data.keyboard.VKey };
    vk == VK_CAPITAL.0 || vk == VK_NUMLOCK.0
}

/// The USB instance id of a `DBT_DEVTYP_DEVICEINTERFACE` broadcast, if it is one of ours.
///
/// # Safety
/// `lparam` must be the `DEV_BROADCAST_HDR` pointer of a `WM_DEVICECHANGE` arrival / removal.
unsafe fn usb_instance_id(lparam: LPARAM) -> Option<String> {
    let hdr = lparam.0 as *const DEV_BROADCAST_HDR;
    // SAFETY: per the caller; checked for null and type before the cast.
    unsafe {
        if hdr.is_null() || (*hdr).dbch_devicetype != DBT_DEVTYP_DEVICEINTERFACE {
            return None;
        }
        let di = hdr.cast::<DEV_BROADCAST_DEVICEINTERFACE_W>();
        if (*di).dbcc_classguid != GUID_DEVINTERFACE_USB_DEVICE {
            return None;
        }
        let total = (*hdr).dbch_size as usize;
        let offset = std::mem::offset_of!(DEV_BROADCAST_DEVICEINTERFACE_W, dbcc_name);
        let max = total.saturating_sub(offset) / 2;
        let name = (&raw const (*di).dbcc_name).cast::<u16>();
        let len = (0..max).take_while(|&i| *name.add(i) != 0).count();
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        instance_id_from_interface_path(&path)
    }
}

unsafe extern "system" fn huds_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            // SAFETY: lparam is this WM_INPUT's handle.
            if unsafe { is_lock_key_input(lparam) } {
                SIGNALS.with(|s| s.borrow_mut().lock_keys = true);
            }
        }
        WM_DEVICECHANGE => {
            let w = wparam.0 as u32;
            if w == DBT_DEVICEARRIVAL || w == DBT_DEVICEREMOVECOMPLETE {
                // SAFETY: lparam is the broadcast header for these two codes.
                if let Some(id) = unsafe { usb_instance_id(lparam) } {
                    SIGNALS.with(|s| s.borrow_mut().devices.push((id, w == DBT_DEVICEARRIVAL)));
                }
            }
            return LRESULT(1);
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_POWERSETTINGCHANGE {
                let ps = lparam.0 as *const POWERBROADCAST_SETTING;
                // SAFETY: for PBT_POWERSETTINGCHANGE lparam points at a POWERBROADCAST_SETTING.
                if !ps.is_null() && BRIGHTNESS_SETTINGS.contains(unsafe { &(*ps).PowerSetting }) {
                    SIGNALS.with(|s| s.borrow_mut().brightness = true);
                }
            }
            return LRESULT(1);
        }
        _ => {}
    }
    // SAFETY: forwards the window procedure's own arguments (WM_INPUT needs it for cleanup).
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn keyboard_sink(target: Option<HWND>) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: HID_PAGE_GENERIC,
        usUsage: HID_USAGE_KEYBOARD,
        dwFlags: if target.is_some() {
            RIDEV_INPUTSINK
        } else {
            RIDEV_REMOVE
        },
        hwndTarget: target.unwrap_or_default(),
    };
    // SAFETY: one fully initialised device record.
    unsafe { RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32) }
        .is_ok()
}

/// The hidden window and its registrations. Create, pump and drop on one thread.
pub(crate) struct HudWindow {
    hwnd: HWND,
    keyboard: bool,
    usb: Option<HDEVNOTIFY>,
    brightness: Vec<HPOWERNOTIFY>,
}

impl HudWindow {
    /// `brightness`: also listen for panel-brightness changes (only worth it with an
    /// internal panel).
    pub fn new(brightness: bool) -> Option<Self> {
        let class = w!("dyn-win-system-huds");
        // SAFETY: registers a class with a static procedure and creates a message-only window
        // on this thread; every registration is undone in Drop.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(huds_wndproc),
                hInstance: hinst,
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc); // 0 if it already exists: fine
            let hwnd = CreateWindowExW(
                Default::default(),
                class,
                w!(""),
                Default::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                None,
            )
            .ok()?;
            let keyboard = keyboard_sink(Some(hwnd));
            let filter = DEV_BROADCAST_DEVICEINTERFACE_W {
                dbcc_size: std::mem::size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
                dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE.0,
                dbcc_classguid: GUID_DEVINTERFACE_USB_DEVICE,
                ..Default::default()
            };
            let recipient = HANDLE(hwnd.0);
            let usb = RegisterDeviceNotificationW(
                recipient,
                (&raw const filter).cast(),
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
            .ok();
            let brightness = if brightness {
                BRIGHTNESS_SETTINGS
                    .iter()
                    .filter_map(|g| {
                        RegisterPowerSettingNotification(recipient, g, DEVICE_NOTIFY_WINDOW_HANDLE)
                            .ok()
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Some(Self {
                hwnd,
                keyboard,
                usb,
                brightness,
            })
        }
    }
}

impl Drop for HudWindow {
    fn drop(&mut self) {
        if self.keyboard {
            keyboard_sink(None);
        }
        // SAFETY: undoes what `new` registered, on the same thread.
        unsafe {
            if let Some(n) = self.usb.take() {
                let _ = UnregisterDeviceNotification(n);
            }
            for n in self.brightness.drain(..) {
                let _ = UnregisterPowerSettingNotification(n);
            }
            let _ = DestroyWindow(self.hwnd);
        }
        // Nothing queued for a window that no longer exists.
        let _ = take_signals();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_registers_and_unregisters() {
        let lcd = crate::brightness::read_laptop_brightness().is_some();
        let w = HudWindow::new(lcd).expect("hud window");
        assert!(w.keyboard, "raw keyboard sink");
        assert!(w.usb.is_some(), "USB device notifications");
        assert_eq!(w.brightness.len(), if lcd { 2 } else { 0 });
        drop(w);
        // Unregistered: a new window can take the keyboard sink again.
        let again = HudWindow::new(false).expect("hud window");
        assert!(again.keyboard && again.brightness.is_empty());
    }
}
