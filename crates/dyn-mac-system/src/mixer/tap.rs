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
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Every aggregate device and tap we create carries this prefix (name and
/// UID), so a later run can find what a crashed one left behind.
pub const TAG: &str = "io.github.tiendat2204.22nd-dynamic.mixer";

const CLASS_AGGREGATE: u32 = fourcc(b"aagg");
const PROP_CLASS: u32 = fourcc(b"clas");
const PROP_DEVICE_UID: u32 = fourcc(b"uid ");
const PROP_IS_ALIVE: u32 = fourcc(b"livn");
const PROP_TAP_LIST: u32 = fourcc(b"tps#");
const PROP_TAP_DESCRIPTION: u32 = fourcc(b"tdsc");
const PROP_STREAM_FORMAT: u32 = fourcc(b"sfmt");
const PROP_TAP_FORMAT: u32 = fourcc(b"tfmt");
const FORMAT_LPCM: u32 = fourcc(b"lpcm");
const FLAG_FLOAT: u32 = 1;
const FLAG_NON_INTERLEAVED: u32 = 1 << 5;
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

/// `AudioStreamBasicDescription`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Asbd {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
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
    fn AudioHardwareCreateAggregateDevice(description: CFDictionaryRef, out: *mut AudioObjectID) -> OSStatus;
    fn AudioHardwareDestroyAggregateDevice(device: AudioObjectID) -> OSStatus;
    fn AudioDeviceCreateIOProcID(device: AudioObjectID, proc_: IoProc, client: *mut c_void, out: *mut IoProcId) -> OSStatus;
    fn AudioDeviceDestroyIOProcID(device: AudioObjectID, id: IoProcId) -> OSStatus;
    fn AudioDeviceStart(device: AudioObjectID, id: IoProcId) -> OSStatus;
    fn AudioDeviceStop(device: AudioObjectID, id: IoProcId) -> OSStatus;
}

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type CreateTap = unsafe extern "C" fn(*mut AnyObject, *mut AudioObjectID) -> OSStatus;
type DestroyTap = unsafe extern "C" fn(AudioObjectID) -> OSStatus;

/// The process-tap calls (macOS 14.2+), looked up at run time: linking them
/// would keep the whole app from launching on 14.0 / 14.1 (the bundle's
/// minimum). `None` where they are missing.
fn tap_api() -> Option<(CreateTap, DestroyTap)> {
    static API: OnceLock<(usize, usize)> = OnceLock::new();
    let &(c, d) = API.get_or_init(|| {
        // `RTLD_DEFAULT`: CoreAudio is already loaded.
        let default = -2isize as *mut c_void;
        // SAFETY: dlsym with NUL-terminated names; null when missing.
        unsafe {
            (
                dlsym(default, c"AudioHardwareCreateProcessTap".as_ptr()) as usize,
                dlsym(default, c"AudioHardwareDestroyProcessTap".as_ptr()) as usize,
            )
        }
    });
    if c == 0 || d == 0 {
        return None;
    }
    // SAFETY: non-null symbols with the signatures of AudioHardwareTapping.h.
    unsafe { Some((std::mem::transmute::<usize, CreateTap>(c), std::mem::transmute::<usize, DestroyTap>(d))) }
}

fn destroy_tap(tap: AudioObjectID) -> OSStatus {
    match tap_api() {
        // SAFETY: a tap id; destroying a gone one fails harmlessly.
        Some((_, destroy)) => unsafe { destroy(tap) },
        None => -1,
    }
}

/// Waits (10 ms each) for the aggregate after which the app has been silent
/// long enough that the tap fades in from 0.
const SLOW_ONSET: u32 = 5;

/// Why a tap could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapError {
    /// No process-tap API (macOS < 14.2).
    Unsupported,
    Tap(i32),
    Aggregate(i32),
    /// The aggregate's streams are not what the IO proc can render (not
    /// Float32, no tap stream, no output).
    Format,
    IoProc(i32),
    Start(i32),
}

/// One stream of the aggregate, as the IO proc sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StreamFormat {
    pub channels: usize,
    pub interleaved: bool,
    pub float32: bool,
}

/// Where the IO proc reads the tap and writes the output (plain numbers, read
/// on the realtime thread).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Plan {
    /// First input buffer of the tap's stream, its channels, interleaving.
    pub in_buf: usize,
    pub in_ch: usize,
    pub in_interleaved: bool,
    /// First buffer of the first output stream, its channels, interleaving.
    pub out_buf: usize,
    pub out_ch: usize,
    pub out_interleaved: bool,
}

/// Buffers a stream takes in an `AudioBufferList`.
fn buffers_of(f: &StreamFormat) -> usize {
    if f.interleaved {
        1
    } else {
        f.channels
    }
}

/// Where to read and write, from the aggregate's input and output streams.
/// The tap's stream follows the output sub-device's own `sub_inputs` input
/// streams (such as a headset microphone, never played): the aggregate must
/// have exactly one more input stream than the sub-device, with the tap's
/// channel count (`tap_channels`, when known), else no plan — failing closed
/// rather than playing the wrong stream. Everything must be Float32.
pub(crate) fn plan(inputs: &[StreamFormat], outputs: &[StreamFormat], sub_inputs: usize, tap_channels: Option<usize>) -> Option<Plan> {
    if inputs.len() != sub_inputs + 1 {
        return None;
    }
    let tap = inputs.last().filter(|f| f.float32 && f.channels > 0)?;
    if tap_channels.is_some_and(|c| c != tap.channels) {
        return None;
    }
    let out = outputs.first().filter(|f| f.float32 && f.channels > 0)?;
    let in_buf = inputs[..inputs.len() - 1].iter().map(buffers_of).sum();
    Some(Plan { in_buf, in_ch: tap.channels, in_interleaved: tap.interleaved, out_buf: 0, out_ch: out.channels, out_interleaved: out.interleaved })
}

/// The tap's (stereo) frames onto the output's first two channels (mono out:
/// the average), scaled by a gain moving linearly from `start` to `end`.
/// `src(frame, channel)` / `dst(frame, channel, value)`; the caller zeroed
/// every output channel first.
pub(crate) fn mix(in_ch: usize, out_ch: usize, frames: usize, src: impl Fn(usize, usize) -> f32, mut dst: impl FnMut(usize, usize, f32), start: f32, end: f32) {
    if in_ch == 0 || out_ch == 0 {
        return;
    }
    let step = if frames > 0 { (end - start) / frames as f32 } else { 0.0 };
    for f in 0..frames {
        let g = if start == end { end } else { start + step * f as f32 };
        let l = src(f, 0);
        let r = src(f, 1.min(in_ch - 1));
        if out_ch >= 2 {
            dst(f, 0, l * g);
            dst(f, 1, r * g);
        } else {
            dst(f, 0, (l + r) * 0.5 * g);
        }
    }
}

/// What the realtime callback reads: the gain (written by the mixer thread,
/// the ramp's end point by the IO thread, both lock-free) and the plan.
struct Shared {
    /// Target linear amplitude, f32 bits.
    target: AtomicU32,
    /// Amplitude applied at the end of the previous buffer (IO thread only).
    applied: AtomicU32,
    plan: Plan,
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
    shared: Box<Shared>,
    /// The process objects and output it was built for (rebuilt when they change).
    pub objects: Vec<AudioObjectID>,
    pub device_uid: String,
}

// SAFETY: the ids are plain integers and `io` an opaque HAL token; `shared` is
// atomics and plain numbers. The tap is owned and dropped by one thread at a time.
unsafe impl Send for Tap {}

fn any<T: Message>(o: &T) -> &AnyObject {
    // SAFETY: every Objective-C object is an `AnyObject`.
    unsafe { &*(o as *const T).cast::<AnyObject>() }
}

fn set_live(tap: AudioObjectID, aggregate: AudioObjectID) {
    let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    match live.iter_mut().find(|e| e.1 == tap) {
        Some(e) => e.0 = aggregate,
        None => live.push((aggregate, tap)),
    }
}

impl Tap {
    /// Tap `objects` (one app's process objects), out to the output device
    /// `device` (`device_uid`), and start rendering at `gain`, ramping over the
    /// first buffer from `from` (1.0: the app was at full volume on its own
    /// path; `gain`: a rebuild that replaces a tap already at `gain`). When
    /// the aggregate came up slowly the app was silent meanwhile: the ramp
    /// starts from 0 instead.
    pub fn new(key: &str, objects: &[AudioObjectID], device: AudioObjectID, device_uid: &str, gain: f32, from: f32) -> Result<Tap, TapError> {
        let (create, _) = tap_api().ok_or(TapError::Unsupported)?;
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
        let st = unsafe { create(Retained::as_ptr(&desc).cast_mut(), &mut tap) };
        if st != 0 || tap == 0 {
            return Err(TapError::Tap(st));
        }
        set_live(tap, 0);
        let mut t = Tap {
            tap,
            aggregate: 0,
            io: std::ptr::null_mut(),
            shared: Box::new(Shared {
                target: AtomicU32::new(gain.to_bits()),
                applied: AtomicU32::new(from.to_bits()),
                plan: Plan { in_buf: 0, in_ch: 0, in_interleaved: true, out_buf: 0, out_ch: 0, out_interleaved: true },
            }),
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
        set_live(t.tap, t.aggregate);
        // The aggregate brings its sub-devices up first; starting before it
        // is alive gives silent buffers (the app would drop out), and its
        // streams are only final then. Wait a little on this (non-realtime) thread.
        let mut waited = 0;
        while waited < 50 && get::<u32>(t.aggregate, PropertyAddress::new(PROP_IS_ALIVE, SCOPE_GLOBAL)) != Some(1) {
            std::thread::sleep(Duration::from_millis(10));
            waited += 1;
        }
        if waited >= SLOW_ONSET {
            t.shared.applied.store(0f32.to_bits(), Relaxed);
        }
        let inputs = stream_formats(t.aggregate, SCOPE_INPUT);
        let outputs = stream_formats(t.aggregate, SCOPE_OUTPUT);
        let sub_inputs = stream_formats(device, SCOPE_INPUT).len();
        let tap_channels = get::<Asbd>(t.tap, PropertyAddress::new(PROP_TAP_FORMAT, SCOPE_GLOBAL)).map(|f| f.channels_per_frame as usize).filter(|&c| c > 0);
        t.shared.plan = plan(&inputs, &outputs, sub_inputs, tap_channels).ok_or(TapError::Format)?;
        let client = (&*t.shared as *const Shared).cast_mut().cast::<c_void>();
        // SAFETY: `client` points into the boxed shared state, alive until the proc is destroyed in Drop.
        let st = unsafe { AudioDeviceCreateIOProcID(t.aggregate, render, client, &mut t.io) };
        if st != 0 || t.io.is_null() {
            return Err(TapError::IoProc(st));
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
        self.shared.target.store(gain.to_bits(), Relaxed);
    }
}

/// The tap goes for good (back to 100 % unmuted, feature off, quit): ramp
/// every one to full volume — where the app's own path resumes — over the
/// next buffers, then destroy them. A plain drop (a rebuild, whose new tap
/// already plays; the app gone) skips the ramp.
pub fn retire(taps: impl IntoIterator<Item = Tap>) {
    let taps: Vec<Tap> = taps.into_iter().collect();
    if taps.is_empty() {
        return;
    }
    for t in &taps {
        t.set_gain(1.0);
    }
    std::thread::sleep(Duration::from_millis(40));
    drop(taps);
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
        }
        destroy_tap(self.tap);
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).retain(|&(_, t)| t != self.tap);
    }
}

/// The Float32 / channel layout of `device`'s streams in `scope`, in order.
fn stream_formats(device: AudioObjectID, scope: u32) -> Vec<StreamFormat> {
    object_list_in(device, kAudioDevicePropertyStreams, scope)
        .into_iter()
        .map(|stream| {
            let f = get::<Asbd>(stream, PropertyAddress::new(PROP_STREAM_FORMAT, SCOPE_GLOBAL)).unwrap_or_default();
            StreamFormat {
                channels: f.channels_per_frame as usize,
                interleaved: f.format_flags & FLAG_NON_INTERLEAVED == 0,
                float32: f.format_id == FORMAT_LPCM && f.format_flags & FLAG_FLOAT != 0 && f.bits_per_channel == 32,
            }
        })
        .collect()
}

/// The IO proc, on Core Audio's realtime thread: no allocation, no locks, no
/// logging. Plays the tap's stream (and only it: never the sub-device's own
/// inputs) on the output's first channels, scaled by the gain, ramping across
/// the buffer when the gain changed (a step would click).
extern "C" fn render(
    _device: AudioObjectID,
    _now: *const c_void,
    input: *const AudioBufferList,
    _input_time: *const c_void,
    output: *mut AudioBufferList,
    _output_time: *const c_void,
    client: *mut c_void,
) -> OSStatus {
    if output.is_null() || client.is_null() {
        return 0;
    }
    // SAFETY: `client` is the boxed `Shared` (see `Tap::new`); each list is
    // valid for the call and holds `count` buffers laid out after `count`.
    unsafe {
        let outs = std::slice::from_raw_parts_mut(std::ptr::addr_of_mut!((*output).buffers).cast::<AudioBuffer>(), (*output).count as usize);
        for b in outs.iter() {
            if !b.data.is_null() {
                std::ptr::write_bytes(b.data.cast::<u8>(), 0, b.size as usize);
            }
        }
        if input.is_null() {
            return 0;
        }
        let ins = std::slice::from_raw_parts(std::ptr::addr_of!((*input).buffers).cast::<AudioBuffer>(), (*input).count as usize);
        let shared = &*(client as *const Shared);
        let p = shared.plan;
        let target = f32::from_bits(shared.target.load(Relaxed));
        let start = f32::from_bits(shared.applied.load(Relaxed));
        shared.applied.store(target.to_bits(), Relaxed);
        let in_n = if p.in_interleaved { 1 } else { p.in_ch };
        let out_n = if p.out_interleaved { 1 } else { p.out_ch };
        let (Some(src), Some(dst)) = (ins.get(p.in_buf..p.in_buf + in_n), outs.get(p.out_buf..p.out_buf + out_n)) else { return 0 };
        if src.iter().chain(dst.iter()).any(|b| b.data.is_null()) {
            return 0;
        }
        // Frames each side holds (floats per buffer / channels per buffer).
        let in_stride = if p.in_interleaved { p.in_ch } else { 1 };
        let out_stride = if p.out_interleaved { p.out_ch } else { 1 };
        let in_frames = src.iter().map(|b| b.size as usize / 4 / in_stride).min().unwrap_or(0);
        let out_frames = dst.iter().map(|b| b.size as usize / 4 / out_stride).min().unwrap_or(0);
        let frames = in_frames.min(out_frames);
        let read = |f: usize, ch: usize| -> f32 {
            if p.in_interleaved {
                *src[0].data.cast::<f32>().add(f * p.in_ch + ch)
            } else {
                *src[ch].data.cast::<f32>().add(f)
            }
        };
        let write = |f: usize, ch: usize, v: f32| {
            if p.out_interleaved {
                *dst[0].data.cast::<f32>().add(f * p.out_ch + ch) = v;
            } else {
                *dst[ch].data.cast::<f32>().add(f) = v;
            }
        };
        mix(p.in_ch, p.out_ch, frames, read, write, start, target);
    }
    0
}

/// Destroy every tap and aggregate still live (the panic hook and the quit
/// path: the owners' `Drop` will not run). Never blocks.
pub fn teardown_all() {
    let Ok(mut live) = LIVE.try_lock() else { return };
    for (aggregate, tap) in live.drain(..) {
        // SAFETY: ids we created; destroying a gone one fails harmlessly.
        if aggregate != 0 {
            // SAFETY: an aggregate we created; a gone one fails harmlessly.
            unsafe { AudioHardwareDestroyAggregateDevice(aggregate) };
        }
        destroy_tap(tap);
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
        if tap_name(tap).is_some_and(|name| is_ours(&name)) && destroy_tap(tap) == 0 {
            n += 1;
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
    // The header does not say the caller owns it (it does for the UID): take
    // it as +0 and retain, which at worst leaks one object per tap at launch
    // instead of over-releasing.
    // SAFETY: valid buffer for one object pointer.
    let st = unsafe { AudioObjectGetPropertyData(tap, &addr, 0, std::ptr::null(), &mut size, (&mut desc as *mut *mut AnyObject).cast()) };
    if st != 0 || desc.is_null() {
        return None;
    }
    // SAFETY: a live object returned by the HAL; we retain our own reference.
    let desc = unsafe { Retained::retain(desc) }?;
    // SAFETY: `name` is a CATapDescription property.
    let name: Option<Retained<NSString>> = unsafe { msg_send![&*desc, name] };
    name.map(|n| n.to_string())
}

/// An `AudioObjectID` list property of `id`.
pub(crate) fn object_list(id: AudioObjectID, selector: u32) -> Vec<AudioObjectID> {
    object_list_in(id, selector, SCOPE_GLOBAL)
}

/// An `AudioObjectID` list property of `id` in `scope`.
fn object_list_in(id: AudioObjectID, selector: u32, scope: u32) -> Vec<AudioObjectID> {
    let addr = PropertyAddress::new(selector, scope);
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

    fn fmt(channels: usize, interleaved: bool) -> StreamFormat {
        StreamFormat { channels, interleaved, float32: true }
    }

    #[test]
    fn plan_reads_the_tap_stream_never_the_headset_mic() {
        // Output device with a mic (1 ch, non-interleaved: 1 buffer), then the tap.
        let p = plan(&[fmt(1, false), fmt(2, true)], &[fmt(2, true)], 1, Some(2)).unwrap();
        assert_eq!((p.in_buf, p.in_ch, p.in_interleaved), (1, 2, true));
        // A non-interleaved 2-ch input first takes two buffers.
        let p = plan(&[fmt(2, false), fmt(2, false)], &[fmt(4, false)], 1, None).unwrap();
        assert_eq!((p.in_buf, p.out_buf, p.out_ch, p.out_interleaved), (2, 0, 4, false));
        // Just the tap.
        assert_eq!(plan(&[fmt(2, true)], &[fmt(2, true)], 0, Some(2)).unwrap().in_buf, 0);
    }

    #[test]
    fn plan_fails_closed_when_the_tap_stream_is_unclear() {
        // One input more or less than the sub-device's own + the tap.
        assert_eq!(plan(&[fmt(1, false), fmt(2, true)], &[fmt(2, true)], 0, None), None);
        assert_eq!(plan(&[fmt(2, true)], &[fmt(2, true)], 1, None), None);
        // The last stream is not the tap's channel count.
        assert_eq!(plan(&[fmt(1, false), fmt(1, true)], &[fmt(2, true)], 1, Some(2)), None);
    }

    #[test]
    fn plan_needs_float32_a_tap_and_an_output() {
        let int16 = StreamFormat { channels: 2, interleaved: true, float32: false };
        assert_eq!(plan(&[int16], &[fmt(2, true)], 0, None), None);
        assert_eq!(plan(&[fmt(2, true)], &[int16], 0, None), None);
        assert_eq!(plan(&[], &[fmt(2, true)], 0, None), None);
        assert_eq!(plan(&[fmt(2, true)], &[], 0, None), None);
    }

    #[test]
    fn mix_maps_stereo_to_the_first_two_channels_and_ramps() {
        // Stereo interleaved tap → 4-channel interleaved output.
        let src = [1.0f32, 0.5, 1.0, 0.5];
        let mut out = [0.0f32; 8];
        mix(2, 4, 2, |f, c| src[f * 2 + c], |f, c, v| out[f * 4 + c] = v, 1.0, 1.0);
        assert_eq!(out, [1.0, 0.5, 0.0, 0.0, 1.0, 0.5, 0.0, 0.0]);
        // Ramp from 0 to 1 over two frames: 0, then 0.5.
        let mut l = [0.0f32; 2];
        let mut r = [0.0f32; 2];
        mix(2, 2, 2, |_, _| 1.0, |f, c, v| if c == 0 { l[f] = v } else { r[f] = v }, 0.0, 1.0);
        assert_eq!((l, r), ([0.0, 0.5], [0.0, 0.5]));
        // Mono output: the average; mono tap: duplicated.
        let mut m = [0.0f32; 1];
        mix(2, 1, 1, |_, c| if c == 0 { 1.0 } else { 0.0 }, |f, _, v| m[f] = v, 1.0, 1.0);
        assert_eq!(m, [0.5]);
        let mut st = [0.0f32; 2];
        mix(1, 2, 1, |_, _| 0.8, |_, c, v| st[c] = v, 0.5, 0.5);
        assert_eq!(st, [0.4, 0.4]);
        mix(0, 2, 4, |_, _| 1.0, |_, _, _| panic!("no input"), 1.0, 1.0);
    }

    #[test]
    fn our_tag_is_recognised() {
        assert!(is_ours(&format!("{TAG}.1234")));
        assert!(is_ours(&format!("{TAG} com.spotify.client")));
        assert!(!is_ours("FineTune-com.spotify.client"));
        assert!(!is_ours("BuiltInSpeakerDevice"));
    }
}
