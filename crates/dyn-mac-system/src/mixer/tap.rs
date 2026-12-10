//! One app's volume tap: a Core Audio process tap that mutes the app's own
//! path to the device (`CATapMutedWhenTapped`) plus a private stacked
//! aggregate device (the tap + the real output) whose IO callback scales the
//! samples and writes them out. The app is only audible through that
//! callback, so the tap is torn down carefully (on drop, on quit, from the
//! panic hook) and leftovers of a crashed run are destroyed at launch
//! ([`destroy_orphans`]).
//!
//! Ported from Atoll's `AppVolumeTap.swift` (Ebullioscopic/Atoll, GPL-3.0) and
//! FineTune's `OrphanedTapCleanup.swift` (ronitsingh10/FineTune, GPL-3.0),
//! translated to Rust with plain C IO procs instead of blocks.

use crate::audio::{data_size, get, get_string};
use crate::ffi::*;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{msg_send, Message};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

/// Every aggregate device and tap we create carries this prefix (name and
/// UID), so a later run can find what a crashed one left behind.
pub const TAG: &str = "io.github.tiendat2204.22nd-dynamic.mixer";

const CLASS_AGGREGATE: u32 = fourcc(b"aagg");
const PROP_CLASS: u32 = fourcc(b"clas");
const PROP_DEVICE_UID: u32 = fourcc(b"uid ");
const PROP_IS_ALIVE: u32 = fourcc(b"livn");
const PROP_TAP_LIST: u32 = fourcc(b"tps#");
const PROP_TAP_DESCRIPTION: u32 = fourcc(b"tdsc");
/// `CATapMutedWhenTapped`: the app is silent at its source while we tap it.
const MUTED_WHEN_TAPPED: isize = 2;

/// `AudioDeviceIOProcID`.
type IoProcId = *mut c_void;

#[repr(C)]
struct AudioBuffer {
    channels: u32,
    size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    count: u32,
    buffers: [AudioBuffer; 1],
}

type IoProc = extern "C" fn(
    AudioObjectID,
    *const c_void,
    *const AudioBufferList,
    *const c_void,
    *mut AudioBufferList,
    *const c_void,
    *mut c_void,
) -> OSStatus;

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioHardwareCreateProcessTap(description: *mut AnyObject, out: *mut AudioObjectID) -> OSStatus;
    fn AudioHardwareDestroyProcessTap(tap: AudioObjectID) -> OSStatus;
    fn AudioHardwareCreateAggregateDevice(description: CFDictionaryRef, out: *mut AudioObjectID) -> OSStatus;
    fn AudioHardwareDestroyAggregateDevice(device: AudioObjectID) -> OSStatus;
    fn AudioDeviceCreateIOProcID(device: AudioObjectID, proc_: IoProc, client: *mut c_void, out: *mut IoProcId) -> OSStatus;
    fn AudioDeviceDestroyIOProcID(device: AudioObjectID, id: IoProcId) -> OSStatus;
    fn AudioDeviceStart(device: AudioObjectID, id: IoProcId) -> OSStatus;
    fn AudioDeviceStop(device: AudioObjectID, id: IoProcId) -> OSStatus;
}

/// Why a tap could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapError {
    /// `CATapDescription` is missing (macOS < 14.2).
    Unsupported,
    Tap(i32),
    Aggregate(i32),
    IoProc(i32),
    Start(i32),
}

/// The gain the realtime callback reads: written by the mixer thread, read
/// (and the ramp's end point written) by the IO thread, both lock-free.
struct Gain {
    /// Target linear amplitude, f32 bits.
    target: AtomicU32,
    /// Amplitude applied at the end of the previous buffer (IO thread only).
    applied: AtomicU32,
}

/// Aggregate + tap ids of every live tap, for the panic hook / quit path
/// ([`teardown_all`]) which cannot reach the owners.
static LIVE: Mutex<Vec<(AudioObjectID, AudioObjectID)>> = Mutex::new(Vec::new());

/// A live tap on one app's processes, rendering to one output device.
pub struct Tap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    io: IoProcId,
    /// Boxed: its address is the IO proc's client data.
    gain: Box<Gain>,
    /// The process objects and output it was built for (rebuilt when they change).
    pub objects: Vec<AudioObjectID>,
    pub device_uid: String,
}

// SAFETY: the ids are plain integers and `io` an opaque HAL token; `gain` is
// atomics only. The tap is owned and dropped by one thread at a time.
unsafe impl Send for Tap {}

fn any<T: Message>(o: &T) -> &AnyObject {
    // SAFETY: every Objective-C object is an `AnyObject`.
    unsafe { &*(o as *const T).cast::<AnyObject>() }
}

impl Tap {
    /// Tap `objects` (one app's process objects) at amplitude `gain`, out to
    /// the output device `device_uid`, and start rendering.
    pub fn new(key: &str, objects: &[AudioObjectID], device_uid: &str, gain: f32) -> Result<Tap, TapError> {
        let class = AnyClass::get(c"CATapDescription").ok_or(TapError::Unsupported)?;
        let numbers: Vec<Retained<NSNumber>> = objects.iter().map(|&o| NSNumber::new_u32(o)).collect();
        let list = NSArray::from_retained_slice(&numbers);
        let uuid = NSUUID::new();
        let name = NSString::from_str(&format!("{TAG} {key}"));
        // SAFETY: CATapDescription's documented initializer and setters (CATapDescription.h).
        let desc: Retained<AnyObject> = unsafe {
            let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
            let desc: Option<Retained<AnyObject>> = msg_send![alloc, initStereoMixdownOfProcesses: &*list];
            let desc = desc.ok_or(TapError::Unsupported)?;
            let _: () = msg_send![&*desc, setUUID: &*uuid];
            let _: () = msg_send![&*desc, setName: &*name];
            let _: () = msg_send![&*desc, setMuteBehavior: MUTED_WHEN_TAPPED];
            let _: () = msg_send![&*desc, setPrivate: Bool::YES];
            desc
        };
        let mut tap: AudioObjectID = 0;
        // SAFETY: `desc` is a valid CATapDescription for the call.
        let st = unsafe { AudioHardwareCreateProcessTap(Retained::as_ptr(&desc).cast_mut(), &mut tap) };
        if st != 0 || tap == 0 {
            return Err(TapError::Tap(st));
        }
        let mut t = Tap {
            tap,
            aggregate: 0,
            io: std::ptr::null_mut(),
            gain: Box::new(Gain { target: AtomicU32::new(gain.to_bits()), applied: AtomicU32::new(gain.to_bits()) }),
            objects: objects.to_vec(),
            device_uid: device_uid.to_owned(),
        };
        // From here on `t` tears down whatever exists if we bail out: the
        // tap already mutes the app, and must not stay with nothing rendering.
        let tap_uid = uuid.UUIDString();
        let s = |v: &str| NSString::from_str(v);
        let yes = NSNumber::new_bool(true);
        let no = NSNumber::new_bool(false);
        let out_uid = s(device_uid);
        let sub = NSDictionary::<NSString, AnyObject>::from_slices(&[&*s("uid")], &[any(&*out_uid)]);
        let tap_entry = NSDictionary::<NSString, AnyObject>::from_slices(&[&*s("uid"), &*s("drift")], &[any(&*tap_uid), any(&*no)]);
        let subs = NSArray::from_retained_slice(&[sub]);
        let taps = NSArray::from_retained_slice(&[tap_entry]);
        let agg_name = s(&format!("{TAG} {key}"));
        let agg_uid = s(&format!("{TAG}.{}", NSUUID::new().UUIDString()));
        let keys = ["name", "uid", "master", "clock", "private", "stacked", "tapautostart", "subdevices", "taps"].map(s);
        let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
        let values: [&AnyObject; 9] =
            [any(&*agg_name), any(&*agg_uid), any(&*out_uid), any(&*out_uid), any(&*yes), any(&*yes), any(&*yes), any(&*subs), any(&*taps)];
        let dict = NSDictionary::<NSString, AnyObject>::from_slices(&key_refs, &values);
        // SAFETY: an NSDictionary is a CFDictionary (toll-free bridged).
        let st = unsafe { AudioHardwareCreateAggregateDevice(Retained::as_ptr(&dict).cast(), &mut t.aggregate) };
        if st != 0 || t.aggregate == 0 {
            return Err(TapError::Aggregate(st));
        }
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).push((t.aggregate, t.tap));
        let client = (&*t.gain as *const Gain).cast_mut().cast::<c_void>();
        // SAFETY: `client` points into the boxed gain, alive until the proc is destroyed in Drop.
        let st = unsafe { AudioDeviceCreateIOProcID(t.aggregate, render, client, &mut t.io) };
        if st != 0 || t.io.is_null() {
            return Err(TapError::IoProc(st));
        }
        // The aggregate brings its sub-devices up first; starting before it
        // is alive gives silent buffers (the app would drop out). Wait a
        // little on this (non-realtime) thread.
        for _ in 0..50 {
            if get::<u32>(t.aggregate, PropertyAddress::new(PROP_IS_ALIVE, SCOPE_GLOBAL)) == Some(1) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // SAFETY: a valid device / proc pair.
        let st = unsafe { AudioDeviceStart(t.aggregate, t.io) };
        if st != 0 {
            return Err(TapError::Start(st));
        }
        Ok(t)
    }

    /// New target amplitude; the next buffer ramps to it.
    pub fn set_gain(&self, gain: f32) {
        self.gain.target.store(gain.to_bits(), Relaxed);
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: tearing down exactly what `new` created, in reverse order.
        unsafe {
            if !self.io.is_null() {
                AudioDeviceStop(self.aggregate, self.io);
                AudioDeviceDestroyIOProcID(self.aggregate, self.io);
            }
            if self.aggregate != 0 {
                AudioHardwareDestroyAggregateDevice(self.aggregate);
            }
            AudioHardwareDestroyProcessTap(self.tap);
        }
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).retain(|&(a, t)| (a, t) != (self.aggregate, self.tap));
    }
}

/// The IO proc, on Core Audio's realtime thread: no allocation, no locks, no
/// logging. Copies the tap's input to the output, scaled by the gain,
/// ramping across the buffer when the gain changed (a step would click).
extern "C" fn render(
    _device: AudioObjectID,
    _now: *const c_void,
    input: *const AudioBufferList,
    _input_time: *const c_void,
    output: *mut AudioBufferList,
    _output_time: *const c_void,
    client: *mut c_void,
) -> OSStatus {
    if input.is_null() || output.is_null() || client.is_null() {
        return 0;
    }
    // SAFETY: `client` is the boxed `Gain` (see `Tap::new`); the buffer lists
    // are valid for the call, each holding `count` buffers.
    unsafe {
        let gain = &*(client as *const Gain);
        let target = f32::from_bits(gain.target.load(Relaxed));
        let start = f32::from_bits(gain.applied.load(Relaxed));
        gain.applied.store(target.to_bits(), Relaxed);
        let ins = std::slice::from_raw_parts((*input).buffers.as_ptr(), (*input).count as usize);
        let outs = std::slice::from_raw_parts_mut((*output).buffers.as_mut_ptr(), (*output).count as usize);
        for (i, out) in outs.iter_mut().enumerate() {
            if out.data.is_null() {
                continue;
            }
            let n_out = out.size as usize / 4;
            let dst = std::slice::from_raw_parts_mut(out.data.cast::<f32>(), n_out);
            let Some(inp) = ins.get(i).filter(|b| !b.data.is_null()) else {
                dst.fill(0.0);
                continue;
            };
            let n = n_out.min(inp.size as usize / 4);
            let src = std::slice::from_raw_parts(inp.data.cast::<f32>(), n);
            scale(src, &mut dst[..n], start, target);
            dst[n..].fill(0.0);
        }
    }
    0
}

/// `dst = src × gain`, the gain moving linearly from `start` to `end` over
/// the buffer.
fn scale(src: &[f32], dst: &mut [f32], start: f32, end: f32) {
    if start == end {
        if end == 1.0 {
            dst.copy_from_slice(src);
        } else {
            for (d, s) in dst.iter_mut().zip(src) {
                *d = s * end;
            }
        }
        return;
    }
    let step = (end - start) / src.len().max(1) as f32;
    let mut g = start;
    for (d, s) in dst.iter_mut().zip(src) {
        *d = s * g;
        g += step;
    }
}

/// Destroy every tap and aggregate still live (the panic hook and the quit
/// path: the owners' `Drop` will not run). Never blocks.
pub fn teardown_all() {
    let Ok(mut live) = LIVE.try_lock() else { return };
    for (aggregate, tap) in live.drain(..) {
        // SAFETY: ids we created; destroying a gone one fails harmlessly.
        unsafe {
            AudioHardwareDestroyAggregateDevice(aggregate);
            AudioHardwareDestroyProcessTap(tap);
        }
    }
}

/// Destroy aggregate devices and taps an earlier run left behind (crash,
/// force quit): their tap would keep an app muted. Ours carry [`TAG`].
pub fn destroy_orphans() -> usize {
    let mut n = 0;
    for dev in object_list(kAudioObjectSystemObject, kAudioHardwarePropertyDevices) {
        if get::<u32>(dev, PropertyAddress::new(PROP_CLASS, SCOPE_GLOBAL)) != Some(CLASS_AGGREGATE) {
            continue;
        }
        let uid = get_string(dev, PropertyAddress::new(PROP_DEVICE_UID, SCOPE_GLOBAL)).unwrap_or_default();
        let name = get_string(dev, PropertyAddress::new(kAudioObjectPropertyName, SCOPE_GLOBAL)).unwrap_or_default();
        if is_ours(&uid) || is_ours(&name) {
            // SAFETY: an aggregate device id from the HAL.
            if unsafe { AudioHardwareDestroyAggregateDevice(dev) } == 0 {
                n += 1;
            }
        }
    }
    for tap in object_list(kAudioObjectSystemObject, PROP_TAP_LIST) {
        if tap_name(tap).is_some_and(|name| is_ours(&name)) {
            // SAFETY: a tap id from the HAL.
            if unsafe { AudioHardwareDestroyProcessTap(tap) } == 0 {
                n += 1;
            }
        }
    }
    n
}

/// A name / UID we gave something.
pub fn is_ours(s: &str) -> bool {
    s.starts_with(TAG)
}

/// The `name` of a tap's `CATapDescription`.
fn tap_name(tap: AudioObjectID) -> Option<String> {
    let mut desc: *mut AnyObject = std::ptr::null_mut();
    let mut size = std::mem::size_of::<*mut AnyObject>() as u32;
    let addr = PropertyAddress::new(PROP_TAP_DESCRIPTION, SCOPE_GLOBAL);
    // SAFETY: the HAL returns a +1 CATapDescription.
    let st = unsafe { AudioObjectGetPropertyData(tap, &addr, 0, std::ptr::null(), &mut size, (&mut desc as *mut *mut AnyObject).cast()) };
    if st != 0 || desc.is_null() {
        return None;
    }
    // SAFETY: a +1 object we now own.
    let desc = unsafe { Retained::from_raw(desc) }?;
    // SAFETY: `name` is a CATapDescription property.
    let name: Option<Retained<NSString>> = unsafe { msg_send![&*desc, name] };
    name.map(|n| n.to_string())
}

/// An `AudioObjectID` list property of `id`.
pub(crate) fn object_list(id: AudioObjectID, selector: u32) -> Vec<AudioObjectID> {
    let addr = PropertyAddress::new(selector, SCOPE_GLOBAL);
    let size = data_size(id, addr);
    let mut ids = vec![0u32; size as usize / 4];
    if ids.is_empty() {
        return ids;
    }
    let mut io = size;
    // SAFETY: `ids` has room for `size` bytes.
    let st = unsafe { AudioObjectGetPropertyData(id, &addr, 0, std::ptr::null(), &mut io, ids.as_mut_ptr().cast()) };
    if st != 0 {
        return Vec::new();
    }
    ids.truncate(io as usize / 4);
    ids.retain(|&o| o != 0);
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_copies_scales_and_ramps() {
        let src = [1.0f32; 4];
        let mut dst = [0.0f32; 4];
        scale(&src, &mut dst, 1.0, 1.0);
        assert_eq!(dst, [1.0; 4]);
        scale(&src, &mut dst, 0.5, 0.5);
        assert_eq!(dst, [0.5; 4]);
        scale(&src, &mut dst, 0.0, 1.0);
        assert_eq!(dst, [0.0, 0.25, 0.5, 0.75]);
        scale(&[], &mut [], 0.0, 1.0);
    }

    #[test]
    fn our_tag_is_recognised() {
        assert!(is_ours(&format!("{TAG}.1234")));
        assert!(is_ours(&format!("{TAG} com.spotify.client")));
        assert!(!is_ours("FineTune-com.spotify.client"));
        assert!(!is_ours("BuiltInSpeakerDevice"));
    }
}
