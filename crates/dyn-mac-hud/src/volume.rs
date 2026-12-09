//! Default output device volume / mute through the CoreAudio HAL.

use crate::decode::step_level;
use crate::ffi::*;
use dyn_core::{HudKind, HudState};
use std::ffi::c_void;
use std::ptr;

fn addr(selector: u32, scope: u32, element: u32) -> PropertyAddress {
    PropertyAddress { selector, scope, element }
}

fn has(id: u32, a: PropertyAddress) -> bool {
    // SAFETY: `a` outlives the call.
    unsafe { AudioObjectHasProperty(id, &a) != 0 }
}

fn settable(id: u32, a: PropertyAddress) -> bool {
    if !has(id, a) {
        return false;
    }
    let mut out = 0u8;
    // SAFETY: `a` and `out` outlive the call.
    let st = unsafe { AudioObjectIsPropertySettable(id, &a, &mut out) };
    st == 0 && out != 0
}

fn get<T: Copy + Default>(id: u32, a: PropertyAddress) -> Option<T> {
    let mut v = T::default();
    let mut size = std::mem::size_of::<T>() as u32;
    // SAFETY: `v` is a writable buffer of `size` bytes.
    let st = unsafe {
        AudioObjectGetPropertyData(id, &a, 0, ptr::null(), &mut size, (&mut v as *mut T).cast())
    };
    (st == 0 && size as usize == std::mem::size_of::<T>()).then_some(v)
}

fn set<T: Copy>(id: u32, a: PropertyAddress, v: T) -> bool {
    // SAFETY: `v` is a readable buffer of size_of::<T>() bytes.
    let st = unsafe {
        AudioObjectSetPropertyData(
            id,
            &a,
            0,
            ptr::null(),
            std::mem::size_of::<T>() as u32,
            (&v as *const T).cast::<c_void>(),
        )
    };
    st == 0
}

/// Current default output device.
pub fn default_output() -> Option<u32> {
    let a = addr(kAudioHardwarePropertyDefaultOutputDevice, SCOPE_GLOBAL, 0);
    get::<u32>(kAudioObjectSystemObject, a).filter(|&d| d != 0)
}

/// How the device's volume can be controlled.
#[derive(Debug, Clone, Copy)]
enum Control {
    /// `kAudioHardwareServiceDeviceProperty_VirtualMainVolume`.
    Virtual,
    /// `kAudioDevicePropertyVolumeScalar` on the main element.
    Main,
    /// Per-channel `VolumeScalar` on the stereo channels (1 and/or 2).
    Channels([bool; 2]),
}

fn control(dev: u32) -> Option<Control> {
    if settable(dev, addr(kAudioHardwareServiceDeviceProperty_VirtualMainVolume, SCOPE_OUTPUT, 0)) {
        return Some(Control::Virtual);
    }
    if settable(dev, addr(kAudioDevicePropertyVolumeScalar, SCOPE_OUTPUT, 0)) {
        return Some(Control::Main);
    }
    let ch = [1, 2].map(|e| settable(dev, addr(kAudioDevicePropertyVolumeScalar, SCOPE_OUTPUT, e)));
    (ch[0] || ch[1]).then_some(Control::Channels(ch))
}

fn get_volume(dev: u32, c: Control) -> Option<f32> {
    match c {
        Control::Virtual => get::<f32>(
            dev,
            addr(kAudioHardwareServiceDeviceProperty_VirtualMainVolume, SCOPE_OUTPUT, 0),
        ),
        Control::Main => get::<f32>(dev, addr(kAudioDevicePropertyVolumeScalar, SCOPE_OUTPUT, 0)),
        Control::Channels(ch) => {
            let vals: Vec<f32> = (1..=2u32)
                .filter(|&e| ch[e as usize - 1])
                .filter_map(|e| get::<f32>(dev, addr(kAudioDevicePropertyVolumeScalar, SCOPE_OUTPUT, e)))
                .collect();
            (!vals.is_empty()).then(|| vals.iter().copied().fold(0.0f32, f32::max))
        }
    }
}

fn set_volume(dev: u32, c: Control, v: f32) -> bool {
    let v = v.clamp(0.0, 1.0);
    match c {
        Control::Virtual => set(
            dev,
            addr(kAudioHardwareServiceDeviceProperty_VirtualMainVolume, SCOPE_OUTPUT, 0),
            v,
        ),
        Control::Main => set(dev, addr(kAudioDevicePropertyVolumeScalar, SCOPE_OUTPUT, 0), v),
        Control::Channels(ch) => {
            // Set every channel; succeed if any accepted the value.
            let mut ok = false;
            for e in (1..=2u32).filter(|&e| ch[e as usize - 1]) {
                ok |= set(dev, addr(kAudioDevicePropertyVolumeScalar, SCOPE_OUTPUT, e), v);
            }
            ok
        }
    }
}

fn mute_addr() -> PropertyAddress {
    addr(kAudioDevicePropertyMute, SCOPE_OUTPUT, 0)
}

fn get_mute(dev: u32) -> bool {
    get::<u32>(dev, mute_addr()).is_some_and(|m| m != 0)
}

fn set_mute(dev: u32, on: bool) -> bool {
    settable(dev, mute_addr()) && set(dev, mute_addr(), on as u32)
}

/// The default output's volume can be changed by us.
pub fn controllable() -> bool {
    default_output().and_then(control).is_some()
}

fn state(dev: u32, c: Control) -> Option<HudState> {
    Some(HudState {
        kind: HudKind::Volume,
        level: get_volume(dev, c)?.clamp(0.0, 1.0),
        muted: get_mute(dev),
    })
}

/// Current volume state of the default output.
pub fn read() -> Option<HudState> {
    let dev = default_output()?;
    state(dev, control(dev)?)
}

/// One volume step up / down. Raising the volume unmutes.
pub fn step(up: bool, step: f32) -> Option<HudState> {
    let dev = default_output()?;
    let c = control(dev)?;
    let cur = get_volume(dev, c)?;
    let next = step_level(cur, up, step);
    if !set_volume(dev, c, next) {
        return None;
    }
    if up && get_mute(dev) {
        set_mute(dev, false);
    }
    let mut s = state(dev, c)?;
    // Some drivers report the old value for a moment; prefer what we set if far off.
    if (s.level - next).abs() > step / 2.0 {
        s.level = next;
    }
    Some(s)
}

/// Toggles mute. Devices without a mute control are left untouched.
pub fn toggle_mute() -> Option<HudState> {
    let dev = default_output()?;
    let c = control(dev)?;
    let target = !get_mute(dev);
    set_mute(dev, target);
    state(dev, c)
}
