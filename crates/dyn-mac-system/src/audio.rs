//! CoreAudio HAL: output devices, default output, volume / mute, input "in use".

use crate::cf;
use crate::ffi::*;
use dyn_core::{AudioDevice, AudioDeviceKind, AudioState};
use std::ffi::c_void;
use std::fmt;

/// Error from a CoreAudio control call (raw `OSStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioError(pub i32);

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CoreAudio error {}", self.0)
    }
}

impl std::error::Error for AudioError {}

const TRANSPORT_BUILT_IN: u32 = fourcc(b"bltn");
const TRANSPORT_BLUETOOTH: u32 = fourcc(b"blue");
const TRANSPORT_BLUETOOTH_LE: u32 = fourcc(b"blea");
const TRANSPORT_HDMI: u32 = fourcc(b"hdmi");
const TRANSPORT_DISPLAYPORT: u32 = fourcc(b"dprt");
const TRANSPORT_USB: u32 = fourcc(b"usb ");
const TRANSPORT_AIRPLAY: u32 = fourcc(b"airp");
const DATA_SOURCE_HEADPHONES: u32 = fourcc(b"hdpn");

/// Maps a device's transport type (and, for built-in devices, the active data source)
/// to a UI-level [`AudioDeviceKind`].
pub fn kind_for_transport(transport: u32, data_source: Option<u32>) -> AudioDeviceKind {
    match transport {
        TRANSPORT_BUILT_IN if data_source == Some(DATA_SOURCE_HEADPHONES) => {
            AudioDeviceKind::Headphones
        }
        TRANSPORT_BUILT_IN => AudioDeviceKind::BuiltInSpeaker,
        TRANSPORT_BLUETOOTH | TRANSPORT_BLUETOOTH_LE => AudioDeviceKind::Bluetooth,
        TRANSPORT_HDMI | TRANSPORT_DISPLAYPORT => AudioDeviceKind::Display,
        TRANSPORT_USB => AudioDeviceKind::Usb,
        TRANSPORT_AIRPLAY => AudioDeviceKind::AirPlay,
        _ => AudioDeviceKind::Other,
    }
}

// ------------------------------------------------------------------ property helpers

pub(crate) fn has(id: u32, addr: PropertyAddress) -> bool {
    // SAFETY: addr is a valid pointer for the duration of the call.
    unsafe { AudioObjectHasProperty(id, &addr) != 0 }
}

pub(crate) fn get<T: Copy + Default>(id: u32, addr: PropertyAddress) -> Option<T> {
    let mut v = T::default();
    let mut size = std::mem::size_of::<T>() as u32;
    // SAFETY: `v` is a writable buffer of `size` bytes.
    let st = unsafe {
        AudioObjectGetPropertyData(
            id,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            (&mut v as *mut T).cast(),
        )
    };
    (st == 0 && size as usize == std::mem::size_of::<T>()).then_some(v)
}

pub(crate) fn set<T: Copy>(id: u32, addr: PropertyAddress, v: T) -> Result<(), AudioError> {
    // SAFETY: `v` is a readable buffer of size_of::<T>() bytes.
    let st = unsafe {
        AudioObjectSetPropertyData(
            id,
            &addr,
            0,
            std::ptr::null(),
            std::mem::size_of::<T>() as u32,
            (&v as *const T).cast(),
        )
    };
    if st == 0 {
        Ok(())
    } else {
        Err(AudioError(st))
    }
}

fn settable(id: u32, addr: PropertyAddress) -> bool {
    let mut out = 0u8;
    // SAFETY: valid pointers.
    has(id, addr) && unsafe { AudioObjectIsPropertySettable(id, &addr, &mut out) } == 0 && out != 0
}

pub(crate) fn data_size(id: u32, addr: PropertyAddress) -> u32 {
    let mut size = 0u32;
    // SAFETY: valid pointers.
    let st = unsafe { AudioObjectGetPropertyDataSize(id, &addr, 0, std::ptr::null(), &mut size) };
    if st == 0 {
        size
    } else {
        0
    }
}

pub(crate) fn get_string(id: u32, addr: PropertyAddress) -> Option<String> {
    let mut s: CFStringRef = std::ptr::null();
    let mut size = std::mem::size_of::<CFStringRef>() as u32;
    // SAFETY: the HAL returns a +1 CFString into `s`.
    let st = unsafe {
        AudioObjectGetPropertyData(
            id,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            (&mut s as *mut CFStringRef).cast(),
        )
    };
    if st != 0 {
        return None;
    }
    let owned = cf::Owned::new(s)?;
    // SAFETY: owned.0 is a valid CFString.
    unsafe { cf::to_string(owned.0) }
}

/// All HAL audio device ids.
pub(crate) fn all_devices() -> Vec<u32> {
    let addr = PropertyAddress::new(kAudioHardwarePropertyDevices, SCOPE_GLOBAL);
    let size = data_size(kAudioObjectSystemObject, addr);
    let mut ids = vec![0u32; size as usize / 4];
    if ids.is_empty() {
        return ids;
    }
    let mut io = size;
    // SAFETY: `ids` has room for `size` bytes.
    let st = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &addr,
            0,
            std::ptr::null(),
            &mut io,
            ids.as_mut_ptr().cast::<c_void>(),
        )
    };
    if st != 0 {
        return Vec::new();
    }
    ids.truncate(io as usize / 4);
    ids
}

/// Whether the device has at least one stream in `scope`.
pub(crate) fn has_streams(id: u32, scope: u32) -> bool {
    data_size(id, PropertyAddress::new(kAudioDevicePropertyStreams, scope)) > 0
}

fn is_hidden(id: u32) -> bool {
    get::<u32>(
        id,
        PropertyAddress::new(kAudioDevicePropertyIsHidden, SCOPE_GLOBAL),
    )
    .unwrap_or(0)
        != 0
}

/// Visible output-capable devices.
pub(crate) fn output_device_ids() -> Vec<u32> {
    all_devices()
        .into_iter()
        .filter(|&d| has_streams(d, SCOPE_OUTPUT) && !is_hidden(d))
        .collect()
}

/// Input-capable devices (for microphone in-use detection).
pub(crate) fn input_device_ids() -> Vec<u32> {
    all_devices()
        .into_iter()
        .filter(|&d| has_streams(d, SCOPE_INPUT))
        .collect()
}

fn device_info(id: u32) -> AudioDevice {
    let name = get_string(
        id,
        PropertyAddress::new(kAudioObjectPropertyName, SCOPE_GLOBAL),
    )
    .unwrap_or_else(|| format!("Device {id}"));
    let transport = get::<u32>(
        id,
        PropertyAddress::new(kAudioDevicePropertyTransportType, SCOPE_GLOBAL),
    )
    .unwrap_or(0);
    let source = if transport == TRANSPORT_BUILT_IN {
        get::<u32>(
            id,
            PropertyAddress::new(kAudioDevicePropertyDataSource, SCOPE_OUTPUT),
        )
    } else {
        None
    };
    let maker = get_string(id, PropertyAddress::new(kAudioObjectPropertyManufacturer, SCOPE_GLOBAL));
    AudioDevice {
        id,
        name,
        kind: kind_for_transport(transport, source),
        port: port_for_transport(transport),
        apple: maker.as_deref().is_some_and(is_apple),
    }
}

/// The connection as Apple's Sound settings names it, for the transports
/// whose kind does not say it (a display's HDMI or DisplayPort).
pub fn port_for_transport(transport: u32) -> Option<&'static str> {
    match transport {
        TRANSPORT_HDMI => Some("HDMI"),
        TRANSPORT_DISPLAYPORT => Some("DisplayPort"),
        _ => None,
    }
}

/// CoreAudio's manufacturer string is Apple's ("Apple Inc.").
fn is_apple(maker: &str) -> bool {
    maker.trim().starts_with("Apple")
}

pub fn default_output() -> Option<u32> {
    get::<u32>(
        kAudioObjectSystemObject,
        PropertyAddress::new(kAudioHardwarePropertyDefaultOutputDevice, SCOPE_GLOBAL),
    )
    .filter(|&d| d != 0)
}

const VMVC: PropertyAddress = PropertyAddress::new(
    kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
    SCOPE_OUTPUT,
);
const MUTE: PropertyAddress = PropertyAddress::new(kAudioDevicePropertyMute, SCOPE_OUTPUT);

/// Per-channel volume addresses (main element 0, then L/R 1 and 2) as a fallback for
/// devices that don't expose the virtual main volume.
fn channel_volume(ch: u32) -> PropertyAddress {
    PropertyAddress {
        selector: kAudioDevicePropertyVolumeScalar,
        scope: SCOPE_OUTPUT,
        element: ch,
    }
}

/// Volume 0..=1 of a device; `None` if it has no software volume (e.g. HDMI passthrough).
pub(crate) fn device_volume(id: u32) -> Option<f32> {
    if has(id, VMVC) {
        if let Some(v) = get::<f32>(id, VMVC) {
            return Some(v.clamp(0.0, 1.0));
        }
    }
    if let Some(v) = get::<f32>(id, channel_volume(0)) {
        return Some(v.clamp(0.0, 1.0));
    }
    let chans: Vec<f32> = [1, 2]
        .iter()
        .filter_map(|&c| get::<f32>(id, channel_volume(c)))
        .collect();
    (!chans.is_empty()).then(|| (chans.iter().sum::<f32>() / chans.len() as f32).clamp(0.0, 1.0))
}

/// The default output's volume 0..=1 as the system reports it right now; `None` with no
/// default output or no software volume (never a made-up 0 or 1).
pub fn output_volume() -> Option<f32> {
    default_output().and_then(device_volume)
}

pub(crate) fn device_muted(id: u32) -> bool {
    get::<u32>(id, MUTE).unwrap_or(0) != 0
}

/// Properties on an output device whose change should refresh [`AudioState`].
pub(crate) fn output_watch_addresses() -> [PropertyAddress; 6] {
    [
        VMVC,
        MUTE,
        channel_volume(0),
        channel_volume(1),
        PropertyAddress::new(kAudioDevicePropertyDataSource, SCOPE_OUTPUT),
        PropertyAddress::new(kAudioObjectPropertyName, SCOPE_GLOBAL),
    ]
}

/// Full snapshot of the output side.
pub fn read_audio_state() -> AudioState {
    let outputs: Vec<AudioDevice> = output_device_ids().into_iter().map(device_info).collect();
    let default_output = default_output();
    let (volume, muted) = match default_output {
        Some(d) => (device_volume(d).unwrap_or(1.0), device_muted(d)),
        None => (0.0, false),
    };
    AudioState {
        default_output,
        outputs,
        volume,
        muted,
    }
}

/// Whether any input device is being captured by any process.
/// The default input device's mute property (input scope, main element).
pub(crate) const MIC_MUTE: PropertyAddress = PropertyAddress::new(kAudioDevicePropertyMute, SCOPE_INPUT);

/// The default input device, if any.
pub(crate) fn default_input() -> Option<u32> {
    get::<u32>(
        kAudioObjectSystemObject,
        PropertyAddress::new(kAudioHardwarePropertyDefaultInputDevice, SCOPE_GLOBAL),
    )
    .filter(|&d| d != 0)
}

/// `(default input, muted)`; `muted` is `None` when the device has no mute control.
pub(crate) fn mic_mute_state() -> Option<(u32, Option<bool>)> {
    let d = default_input()?;
    Some((d, has(d, MIC_MUTE).then(|| get::<u32>(d, MIC_MUTE).unwrap_or(0) != 0)))
}

pub fn mic_in_use() -> bool {
    let addr = PropertyAddress::new(kAudioDevicePropertyDeviceIsRunningSomewhere, SCOPE_GLOBAL);
    input_device_ids()
        .into_iter()
        .any(|d| get::<u32>(d, addr).unwrap_or(0) != 0)
}

// ------------------------------------------------------------------ control

/// Makes `id` the system default output device.
pub fn set_default_output(id: u32) -> Result<(), AudioError> {
    set(
        kAudioObjectSystemObject,
        PropertyAddress::new(kAudioHardwarePropertyDefaultOutputDevice, SCOPE_GLOBAL),
        id,
    )
}

/// Sets the default output's volume (0..=1). Unmutes only when raising the volume.
pub fn set_volume(v: f32) -> Result<(), AudioError> {
    let dev = default_output().ok_or(AudioError(-1))?;
    let v = v.clamp(0.0, 1.0);
    let before = device_volume(dev);
    let res = if settable(dev, VMVC) {
        set(dev, VMVC, v)
    } else if settable(dev, channel_volume(0)) {
        set(dev, channel_volume(0), v)
    } else {
        let mut any = Err(AudioError(fourcc(b"who?") as i32));
        for ch in [1, 2] {
            if settable(dev, channel_volume(ch)) {
                any = set(dev, channel_volume(ch), v);
            }
        }
        any
    };
    // Only *raising* the volume unmutes; lowering a muted device stays silent.
    let raising = before.is_none_or(|b| v > b + 1e-4);
    if res.is_ok() && v > 0.0 && raising && device_muted(dev) {
        let _ = set_muted(false);
    }
    res
}

/// Mutes / unmutes the default output.
pub fn set_muted(m: bool) -> Result<(), AudioError> {
    let dev = default_output().ok_or(AudioError(-1))?;
    set(dev, MUTE, m as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_and_makers() {
        assert_eq!(port_for_transport(fourcc(b"hdmi")), Some("HDMI"));
        assert_eq!(port_for_transport(fourcc(b"dprt")), Some("DisplayPort"));
        assert_eq!(port_for_transport(fourcc(b"blue")), None);
        assert!(is_apple("Apple Inc.") && !is_apple("MSI") && !is_apple(""));
    }

    #[test]
    fn transport_mapping() {
        use AudioDeviceKind::*;
        assert_eq!(kind_for_transport(fourcc(b"bltn"), None), BuiltInSpeaker);
        assert_eq!(
            kind_for_transport(fourcc(b"bltn"), Some(fourcc(b"ispk"))),
            BuiltInSpeaker
        );
        assert_eq!(
            kind_for_transport(fourcc(b"bltn"), Some(fourcc(b"hdpn"))),
            Headphones
        );
        assert_eq!(kind_for_transport(fourcc(b"blue"), None), Bluetooth);
        assert_eq!(kind_for_transport(fourcc(b"blea"), None), Bluetooth);
        assert_eq!(kind_for_transport(fourcc(b"hdmi"), None), Display);
        assert_eq!(kind_for_transport(fourcc(b"dprt"), None), Display);
        assert_eq!(kind_for_transport(fourcc(b"usb "), None), Usb);
        assert_eq!(kind_for_transport(fourcc(b"airp"), None), AirPlay);
        assert_eq!(kind_for_transport(fourcc(b"virt"), None), Other);
        assert_eq!(kind_for_transport(fourcc(b"grup"), None), Other);
        assert_eq!(kind_for_transport(0, None), Other);
        // Headphone data source only matters for built-in devices.
        assert_eq!(
            kind_for_transport(fourcc(b"usb "), Some(fourcc(b"hdpn"))),
            Usb
        );
    }

    #[test]
    fn fourcc_matches_coreaudio() {
        assert_eq!(fourcc(b"dOut"), 0x644F_7574);
        assert_eq!(fourcc(b"vmvc"), 0x766D_7663);
    }
}
