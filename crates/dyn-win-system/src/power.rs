//! Battery / power source state.

use dyn_core::PowerState;
use std::cell::Cell;
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    GetSystemPowerStatus, RegisterPowerSettingNotification, RegisterSuspendResumeNotification,
    UnregisterPowerSettingNotification, UnregisterSuspendResumeNotification, HPOWERNOTIFY,
    SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, DEVICE_NOTIFY_WINDOW_HANDLE,
    HWND_MESSAGE, PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_POWERSETTINGCHANGE, WM_POWERBROADCAST, WNDCLASSW,
};

/// The fields of `SYSTEM_POWER_STATUS` we use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawPowerStatus {
    /// 0 = offline (battery), 1 = online (AC), 255 = unknown.
    pub ac_line_status: u8,
    /// Bit 128 = no system battery, 8 = charging, 255 = unknown.
    pub battery_flag: u8,
    /// 0..=100, 255 = unknown.
    pub battery_life_percent: u8,
    /// Seconds of battery life left, `u32::MAX` = unknown.
    pub battery_life_time: u32,
}

/// Pure mapping from `SYSTEM_POWER_STATUS` to a [`PowerState`].
pub(crate) fn power_state_from_status(s: RawPowerStatus) -> PowerState {
    let has_battery =
        s.battery_flag & 128 == 0 && s.battery_flag != 255 && s.battery_life_percent != 255;
    if !has_battery {
        // Desktop (or battery removed): nothing to report beyond "plugged in".
        return PowerState {
            has_battery: false,
            percent: 100,
            charging: false,
            on_ac: s.ac_line_status != 0,
            minutes_remaining: None,
        };
    }
    let on_ac = s.ac_line_status == 1;
    // No reliable time-to-full from this API, only time-to-empty.
    let minutes_remaining = (!on_ac && s.battery_life_time != u32::MAX)
        .then_some(s.battery_life_time / 60);
    PowerState {
        has_battery: true,
        percent: s.battery_life_percent.min(100),
        charging: s.battery_flag & 8 != 0,
        on_ac,
        minutes_remaining,
    }
}

/// Reads the current power state (`GetSystemPowerStatus`).
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub fn read_power_state() -> PowerState {
    let mut st = SYSTEM_POWER_STATUS::default();
    // SAFETY: valid out-pointer.
    if unsafe { GetSystemPowerStatus(&mut st) }.is_err() {
        // Cannot tell: behave like a desktop on AC (shows nothing).
        return power_state_from_status(RawPowerStatus {
            ac_line_status: 1,
            battery_flag: 128,
            battery_life_percent: 255,
            battery_life_time: u32::MAX,
        });
    }
    power_state_from_status(RawPowerStatus {
        ac_line_status: st.ACLineStatus,
        battery_flag: st.BatteryFlag,
        battery_life_percent: st.BatteryLifePercent,
        battery_life_time: st.BatteryLifeTime,
    })
}

/// The battery's charge rate in whole watts (`Battery.AggregateBattery` report), or `None`
/// without a battery, when not charging, or when the driver reports no rate.
pub(crate) fn charge_watts() -> Option<u32> {
    let report = windows::Devices::Power::Battery::AggregateBattery().ok()?.GetReport().ok()?;
    let mw = report.ChargeRateInMilliwatts().ok()?.Value().ok()?;
    watts_from_milliwatts(mw)
}

/// Positive milliwatts (charging) rounded to watts; at least 1 W to count.
pub(crate) fn watts_from_milliwatts(mw: i32) -> Option<u32> {
    let w = (mw as f64 / 1000.0).round();
    (w >= 1.0).then_some(w as u32)
}

thread_local! {
    /// Set by the window procedure on the worker thread when something power-related changed.
    static POWER_DIRTY: Cell<bool> = const { Cell::new(false) };
    /// Set on resume from sleep / hibernate: device lists and privacy state may be stale too.
    static POWER_RESUMED: Cell<bool> = const { Cell::new(false) };
}

/// Returns `(power_changed, resumed)` since the last call. Worker thread only.
pub(crate) fn take_flags() -> (bool, bool) {
    (POWER_DIRTY.replace(false), POWER_RESUMED.replace(false))
}

unsafe extern "system" fn power_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_POWERBROADCAST {
        match wparam.0 as u32 {
            PBT_POWERSETTINGCHANGE | PBT_APMPOWERSTATUSCHANGE => POWER_DIRTY.set(true),
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                POWER_DIRTY.set(true);
                POWER_RESUMED.set(true);
            }
            _ => {}
        }
        return LRESULT(1); // TRUE: request handled
    }
    // SAFETY: forwards the window procedure's own arguments.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A hidden message-only window on the worker thread that receives `WM_POWERBROADCAST`:
/// AC/DC source and battery-percentage setting notifications plus suspend/resume. Dropping it
/// unregisters everything. Must be created, pumped and dropped on one thread.
pub(crate) struct PowerWatcher {
    hwnd: HWND,
    notifications: Vec<HPOWERNOTIFY>,
    resume: Option<HPOWERNOTIFY>,
}

impl PowerWatcher {
    pub fn new() -> Option<Self> {
        let class = w!("dyn-win-system-power");
        // SAFETY: registers a window class with a static procedure and creates a message-only
        // window on this thread; failures are handled by returning None.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(power_wndproc),
                hInstance: hinst,
                lpszClassName: class,
                ..Default::default()
            };
            // Returns 0 if the class already exists (a second monitor in-process): fine.
            RegisterClassW(&wc);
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
            let recipient = HANDLE(hwnd.0);
            let notifications = [GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING]
                .iter()
                .filter_map(|g| {
                    RegisterPowerSettingNotification(recipient, g, DEVICE_NOTIFY_WINDOW_HANDLE).ok()
                })
                .collect();
            let resume =
                RegisterSuspendResumeNotification(recipient, DEVICE_NOTIFY_WINDOW_HANDLE).ok();
            Some(Self { hwnd, notifications, resume })
        }
    }
}

impl Drop for PowerWatcher {
    fn drop(&mut self) {
        // SAFETY: tears down what `new` created, on the same thread.
        unsafe {
            for n in self.notifications.drain(..) {
                let _ = UnregisterPowerSettingNotification(n);
            }
            if let Some(r) = self.resume.take() {
                let _ = UnregisterSuspendResumeNotification(r);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_rate_rounds_to_whole_watts() {
        assert_eq!(watts_from_milliwatts(45_400), Some(45));
        assert_eq!(watts_from_milliwatts(600), Some(1));
        assert_eq!(watts_from_milliwatts(400), None);
        assert_eq!(watts_from_milliwatts(-12_000), None, "discharging");
    }

    fn raw(ac: u8, flag: u8, pct: u8, secs: u32) -> RawPowerStatus {
        RawPowerStatus {
            ac_line_status: ac,
            battery_flag: flag,
            battery_life_percent: pct,
            battery_life_time: secs,
        }
    }

    #[test]
    fn desktop_without_battery() {
        let s = power_state_from_status(raw(1, 128, 255, u32::MAX));
        assert!(!s.has_battery);
        assert!(s.on_ac);
        assert!(!s.charging);
        assert_eq!(s.percent, 100);
        assert_eq!(s.minutes_remaining, None);
    }

    #[test]
    fn unknown_percent_is_no_battery() {
        assert!(!power_state_from_status(raw(1, 1, 255, u32::MAX)).has_battery);
        assert!(!power_state_from_status(raw(255, 255, 255, u32::MAX)).has_battery);
    }

    #[test]
    fn discharging_reports_minutes_left() {
        let s = power_state_from_status(raw(0, 1, 42, 10_800));
        assert_eq!(
            s,
            PowerState {
                has_battery: true,
                percent: 42,
                charging: false,
                on_ac: false,
                minutes_remaining: Some(180),
            }
        );
    }

    #[test]
    fn discharging_with_unknown_time_has_no_estimate() {
        let s = power_state_from_status(raw(0, 1, 70, u32::MAX));
        assert!(s.has_battery && !s.on_ac);
        assert_eq!(s.minutes_remaining, None);
    }

    #[test]
    fn charging_on_ac() {
        let s = power_state_from_status(raw(1, 8 | 1, 80, u32::MAX));
        assert!(s.has_battery && s.on_ac && s.charging);
        assert_eq!(s.percent, 80);
        assert_eq!(s.minutes_remaining, None);
    }

    #[test]
    fn full_on_ac_is_not_charging() {
        let s = power_state_from_status(raw(1, 1, 100, u32::MAX));
        assert!(s.has_battery && s.on_ac && !s.charging);
        assert_eq!(s.percent, 100);
    }

    #[test]
    fn percent_is_clamped() {
        assert_eq!(power_state_from_status(raw(0, 2, 101, 60)).percent, 100);
    }
}
