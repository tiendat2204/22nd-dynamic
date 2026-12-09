//! Camera in-use detection via CoreMediaIO.

use crate::ffi::*;

pub(crate) const DEVICES: PropertyAddress =
    PropertyAddress::new(kCMIOHardwarePropertyDevices, SCOPE_GLOBAL);
pub(crate) const RUNNING: PropertyAddress =
    PropertyAddress::new(kCMIODevicePropertyDeviceIsRunningSomewhere, SCOPE_GLOBAL);

/// All CoreMediaIO video devices.
pub(crate) fn devices() -> Vec<u32> {
    let mut size = 0u32;
    // SAFETY: valid pointers for the call duration.
    unsafe {
        if CMIOObjectGetPropertyDataSize(
            kCMIOObjectSystemObject,
            &DEVICES,
            0,
            std::ptr::null(),
            &mut size,
        ) != 0
        {
            return Vec::new();
        }
        let mut ids = vec![0u32; size as usize / 4];
        if ids.is_empty() {
            return ids;
        }
        let mut used = 0u32;
        if CMIOObjectGetPropertyData(
            kCMIOObjectSystemObject,
            &DEVICES,
            0,
            std::ptr::null(),
            size,
            &mut used,
            ids.as_mut_ptr().cast(),
        ) != 0
        {
            return Vec::new();
        }
        ids.truncate(used as usize / 4);
        ids
    }
}

pub(crate) fn device_running(id: u32) -> bool {
    let mut v = 0u32;
    let mut used = 0u32;
    // SAFETY: `v` is a 4-byte writable buffer.
    let st = unsafe {
        CMIOObjectGetPropertyData(
            id,
            &RUNNING,
            0,
            std::ptr::null(),
            4,
            &mut used,
            (&mut v as *mut u32).cast(),
        )
    };
    st == 0 && v != 0
}

/// Whether any camera is being captured by any process.
pub fn camera_in_use() -> bool {
    devices().into_iter().any(device_running)
}
