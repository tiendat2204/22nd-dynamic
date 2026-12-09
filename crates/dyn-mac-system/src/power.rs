//! Battery / power source state via IOKit power sources (`IOPS*`).

use crate::cf;
use crate::ffi::*;
use dyn_core::PowerState;

/// Fields we care about from one `IOPSGetPowerSourceDescription` dictionary.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct BatteryInfo {
    pub present: Option<bool>,
    pub current_capacity: Option<i64>,
    pub max_capacity: Option<i64>,
    pub is_charging: Option<bool>,
    /// `"AC Power"` / `"Battery Power"` / `"Off Line"`.
    pub source_state: Option<String>,
    /// Minutes; `-1` while the system is still estimating.
    pub time_to_empty: Option<i64>,
    pub time_to_full: Option<i64>,
}

/// Pure mapping from the parsed IOPS snapshot to a [`PowerState`].
///
/// `providing` is `IOPSGetProvidingPowerSourceType` (`"AC Power"`, `"Battery Power"`,
/// `"UPS Power"`); `battery` is the internal battery description, if any.
pub(crate) fn power_state(providing: Option<&str>, battery: Option<&BatteryInfo>) -> PowerState {
    let providing_ac = providing.map(|p| p != "Battery Power").unwrap_or(true);
    let Some(b) = battery.filter(|b| b.present != Some(false)) else {
        // Desktop Mac (or battery removed): always on AC, nothing to report.
        return PowerState {
            has_battery: false,
            percent: 100,
            charging: false,
            on_ac: providing_ac,
            minutes_remaining: None,
        };
    };
    let percent = match (b.current_capacity, b.max_capacity) {
        (Some(cur), Some(max)) if max > 0 => {
            ((cur as f64 * 100.0 / max as f64).round()).clamp(0.0, 100.0) as u8
        }
        (Some(cur), _) => cur.clamp(0, 100) as u8,
        _ => 0,
    };
    let on_ac = match b.source_state.as_deref() {
        Some(s) => s == "AC Power",
        None => providing_ac,
    };
    let charging = b.is_charging.unwrap_or(false);
    let minutes = if charging {
        b.time_to_full
    } else if !on_ac {
        b.time_to_empty
    } else {
        None
    };
    PowerState {
        has_battery: true,
        percent,
        charging,
        on_ac,
        minutes_remaining: minutes.filter(|&m| m >= 0).map(|m| m as u32),
    }
}

/// Parses one power-source description dictionary.
///
/// # Safety
/// `d` must be a valid CFDictionary.
unsafe fn parse_description(d: CFDictionaryRef) -> BatteryInfo {
    BatteryInfo {
        present: cf::as_bool(cf::get(d, "Is Present")),
        current_capacity: cf::as_i64(cf::get(d, "Current Capacity")),
        max_capacity: cf::as_i64(cf::get(d, "Max Capacity")),
        is_charging: cf::as_bool(cf::get(d, "Is Charging")),
        source_state: cf::to_string(cf::get(d, "Power Source State")),
        time_to_empty: cf::as_i64(cf::get(d, "Time to Empty")),
        time_to_full: cf::as_i64(cf::get(d, "Time to Full Charge")),
    }
}

/// Reads the current power state from IOKit.
pub fn read_power_state() -> PowerState {
    // SAFETY: standard IOPS copy/get pattern; every Copy result is released via `Owned`,
    // Get results are borrowed from the snapshot which outlives them.
    unsafe {
        let Some(blob) = cf::Owned::new(IOPSCopyPowerSourcesInfo()) else {
            return power_state(None, None);
        };
        let providing = cf::to_string(IOPSGetProvidingPowerSourceType(blob.0));
        let mut battery = None;
        if let Some(list) = cf::Owned::new(IOPSCopyPowerSourcesList(blob.0)) {
            for i in 0..CFArrayGetCount(list.0) {
                let ps = CFArrayGetValueAtIndex(list.0, i);
                let d = IOPSGetPowerSourceDescription(blob.0, ps);
                if d.is_null() || CFGetTypeID(d) != CFDictionaryGetTypeID() {
                    continue;
                }
                if cf::to_string(cf::get(d, "Type")).as_deref() == Some("InternalBattery") {
                    battery = Some(parse_description(d));
                    break;
                }
            }
        }
        power_state(providing.as_deref(), battery.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batt(cur: i64, charging: bool, state: &str, tte: i64, ttf: i64) -> BatteryInfo {
        BatteryInfo {
            present: Some(true),
            current_capacity: Some(cur),
            max_capacity: Some(100),
            is_charging: Some(charging),
            source_state: Some(state.into()),
            time_to_empty: Some(tte),
            time_to_full: Some(ttf),
        }
    }

    #[test]
    fn desktop_without_battery() {
        let s = power_state(Some("AC Power"), None);
        assert!(!s.has_battery);
        assert!(s.on_ac);
        assert!(!s.charging);
        assert_eq!(s.minutes_remaining, None);
    }

    #[test]
    fn not_present_battery_is_no_battery() {
        let mut b = batt(50, false, "AC Power", -1, -1);
        b.present = Some(false);
        assert!(!power_state(Some("AC Power"), Some(&b)).has_battery);
    }

    #[test]
    fn discharging_reports_time_to_empty() {
        let s = power_state(
            Some("Battery Power"),
            Some(&batt(42, false, "Battery Power", 180, -1)),
        );
        assert_eq!(
            s,
            PowerState {
                has_battery: true,
                percent: 42,
                charging: false,
                on_ac: false,
                minutes_remaining: Some(180)
            }
        );
    }

    #[test]
    fn charging_reports_time_to_full() {
        let s = power_state(Some("AC Power"), Some(&batt(80, true, "AC Power", -1, 35)));
        assert!(s.charging && s.on_ac);
        assert_eq!(s.minutes_remaining, Some(35));
    }

    #[test]
    fn estimating_time_is_none() {
        let s = power_state(
            Some("Battery Power"),
            Some(&batt(70, false, "Battery Power", -1, -1)),
        );
        assert_eq!(s.minutes_remaining, None);
    }

    #[test]
    fn on_ac_full_not_charging() {
        let s = power_state(Some("AC Power"), Some(&batt(100, false, "AC Power", 0, 0)));
        assert!(s.on_ac && !s.charging);
        assert_eq!(s.minutes_remaining, None);
        assert_eq!(s.percent, 100);
    }

    #[test]
    fn percent_scales_by_max_capacity() {
        let mut b = batt(2500, false, "Battery Power", 60, -1);
        b.max_capacity = Some(5000);
        assert_eq!(power_state(None, Some(&b)).percent, 50);
    }
}
