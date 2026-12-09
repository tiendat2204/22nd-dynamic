//! USB device arrival / removal: names from the device-interface path (pure parsing) and
//! the PnP configuration manager.

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_PHANTOM, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_FriendlyName,
    DEVPROPTYPE, DEVPROP_TYPE_STRING,
};
use windows::Win32::Foundation::DEVPROPKEY;

/// Device instance id from a device-interface path:
/// `\\?\USB#VID_046D&PID_C52B#5&2a5c&0&2#{a5dcbf10-...}` → `USB\VID_046D&PID_C52B\5&2a5c&0&2`.
pub(crate) fn instance_id_from_interface_path(path: &str) -> Option<String> {
    let rest = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix(r"\??\"))
        .unwrap_or(path);
    // Drop the trailing `#{interface class guid}`.
    let rest = match rest.rfind("#{") {
        Some(i) => &rest[..i],
        None => rest,
    };
    let id = rest.replace('#', "\\");
    (id.split('\\').filter(|p| !p.is_empty()).count() >= 2).then_some(id)
}

/// `(vid, pid)` hex strings of a USB instance id, e.g. `("046D", "C52B")`.
pub(crate) fn vid_pid(instance_id: &str) -> Option<(String, String)> {
    let up = instance_id.to_ascii_uppercase();
    let field = |tag: &str| {
        let i = up.find(tag)? + tag.len();
        let v: String = up[i..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect();
        (v.len() == 4).then_some(v)
    };
    Some((field("VID_")?, field("PID_")?))
}

/// The name to show: the first non-blank of friendly name, the product string the device
/// reports, the driver's description; else `USB device (VID:PID)` / `USB device`.
pub(crate) fn pick_device_name(
    friendly: Option<String>,
    bus_reported: Option<String>,
    description: Option<String>,
    instance_id: &str,
) -> String {
    [friendly, bus_reported, description]
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| match vid_pid(instance_id) {
            Some((v, p)) => format!("USB device ({v}:{p})"),
            None => "USB device".to_string(),
        })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn string_property(devinst: u32, key: &DEVPROPKEY) -> Option<String> {
    let mut ty = DEVPROPTYPE::default();
    let mut buf = [0u16; 256];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: buffer and size describe `buf`; the result is checked before use.
    let cr = unsafe {
        CM_Get_DevNode_PropertyW(
            devinst,
            key,
            &mut ty,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            0,
        )
    };
    if cr != CR_SUCCESS || ty != DEVPROP_TYPE_STRING {
        return None;
    }
    let len = (size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    Some(s.trim_end_matches('\0').to_string())
}

/// Friendly name of a device instance, also for one that was just removed (phantom node).
pub(crate) fn device_name(instance_id: &str) -> String {
    let id = wide(instance_id);
    let mut devinst = 0u32;
    // SAFETY: NUL-terminated id; out-pointer valid.
    let found =
        unsafe { CM_Locate_DevNodeW(&mut devinst, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_PHANTOM) }
            == CR_SUCCESS;
    let get = |k: &DEVPROPKEY| found.then(|| string_property(devinst, k)).flatten();
    pick_device_name(
        get(&DEVPKEY_Device_FriendlyName),
        get(&DEVPKEY_Device_BusReportedDeviceDesc),
        get(&DEVPKEY_Device_DeviceDesc),
        instance_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str =
        r"\\?\USB#VID_046D&PID_C52B#5&2a5c3b1&0&2#{a5dcbf10-6530-11d2-901f-00c04fb951ed}";

    #[test]
    fn interface_path_to_instance_id() {
        assert_eq!(
            instance_id_from_interface_path(PATH).as_deref(),
            Some(r"USB\VID_046D&PID_C52B\5&2a5c3b1&0&2")
        );
        assert_eq!(
            instance_id_from_interface_path(r"\??\USB#VID_0781&PID_5567#4C530001#{guid}")
                .as_deref(),
            Some(r"USB\VID_0781&PID_5567\4C530001")
        );
        assert_eq!(instance_id_from_interface_path(""), None);
        assert_eq!(instance_id_from_interface_path(r"\\?\#{guid}"), None);
    }

    #[test]
    fn vid_pid_from_instance_id() {
        assert_eq!(
            vid_pid(r"USB\VID_046d&PID_c52b\5&2a"),
            Some(("046D".to_string(), "C52B".to_string()))
        );
        assert_eq!(vid_pid(r"USB\ROOT_HUB30\4&1"), None);
    }

    #[test]
    fn name_prefers_friendly_then_product_then_description() {
        let s = |v: &str| Some(v.to_string());
        let id = r"USB\VID_046D&PID_C52B\1";
        assert_eq!(
            pick_device_name(
                s("My Mouse"),
                s("USB Receiver"),
                s("USB Composite Device"),
                id
            ),
            "My Mouse"
        );
        assert_eq!(
            pick_device_name(None, s(" USB Receiver "), s("USB Composite Device"), id),
            "USB Receiver"
        );
        assert_eq!(
            pick_device_name(s("  "), None, s("USB Mass Storage Device"), id),
            "USB Mass Storage Device"
        );
        assert_eq!(
            pick_device_name(None, None, None, id),
            "USB device (046D:C52B)"
        );
        assert_eq!(pick_device_name(None, None, None, "weird"), "USB device");
    }

    #[test]
    fn unknown_instance_falls_back_to_vid_pid() {
        assert_eq!(
            device_name(r"USB\VID_FFFE&PID_0001\NOPE"),
            "USB device (FFFE:0001)"
        );
    }
}
