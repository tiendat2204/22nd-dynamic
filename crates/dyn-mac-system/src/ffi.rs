//! Raw FFI for the C frameworks this crate talks to.
//!
//! Hand-written (rather than pulled from binding crates) so the surface stays tiny and
//! explicit: CoreFoundation, IOKit power sources, Mach host statistics, CoreAudio HAL,
//! CoreMediaIO and CoreGraphics window list.

#![allow(non_upper_case_globals, non_snake_case, dead_code)]

use std::ffi::{c_char, c_void};

/// Four-char code as used by CoreAudio / CoreMediaIO selectors.
pub const fn fourcc(b: &[u8; 4]) -> u32 {
    ((b[0] as u32) << 24) | ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32)
}

// ------------------------------------------------------------------ CoreFoundation

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFNumberRef = *const c_void;
pub type CFBooleanRef = *const c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CFAllocatorRef = *const c_void;
pub type CFIndex = isize;
pub type CFTypeID = usize;

pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;
pub const kCFNumberSInt64Type: CFIndex = 4;
pub const kCFNumberFloat64Type: CFIndex = 6;

#[repr(C)]
pub struct CFRunLoopSourceContext {
    pub version: CFIndex,
    pub info: *mut c_void,
    pub retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    pub release: Option<extern "C" fn(*const c_void)>,
    pub copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
    pub equal: Option<extern "C" fn(*const c_void, *const c_void) -> u8>,
    pub hash: Option<extern "C" fn(*const c_void) -> usize>,
    pub schedule: Option<extern "C" fn(*mut c_void, CFRunLoopRef, CFStringRef)>,
    pub cancel: Option<extern "C" fn(*mut c_void, CFRunLoopRef, CFStringRef)>,
    pub perform: Option<extern "C" fn(*mut c_void)>,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFRunLoopDefaultMode: CFStringRef;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;
    pub fn CFBooleanGetTypeID() -> CFTypeID;
    pub fn CFDictionaryGetTypeID() -> CFTypeID;

    pub fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: u32,
        external: u8,
    ) -> CFStringRef;
    pub fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    pub fn CFStringGetMaximumSizeForEncoding(len: CFIndex, encoding: u32) -> CFIndex;
    pub fn CFStringGetCString(s: CFStringRef, buf: *mut c_char, size: CFIndex, encoding: u32)
        -> u8;

    pub fn CFNumberGetValue(n: CFNumberRef, ty: CFIndex, out: *mut c_void) -> u8;
    pub fn CFBooleanGetValue(b: CFBooleanRef) -> u8;

    pub fn CFDictionaryGetValue(d: CFDictionaryRef, key: *const c_void) -> *const c_void;
    pub fn CFArrayGetCount(a: CFArrayRef) -> CFIndex;
    pub fn CFArrayGetValueAtIndex(a: CFArrayRef, i: CFIndex) -> *const c_void;

    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopRun();
    pub fn CFRunLoopStop(rl: CFRunLoopRef);
    pub fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, src: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRemoveSource(rl: CFRunLoopRef, src: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopSourceCreate(
        alloc: CFAllocatorRef,
        order: CFIndex,
        ctx: *mut CFRunLoopSourceContext,
    ) -> CFRunLoopSourceRef;
    pub fn CFRunLoopSourceInvalidate(src: CFRunLoopSourceRef);
    pub fn CFRunLoopSourceSignal(src: CFRunLoopSourceRef);
}

// ------------------------------------------------------------------ IOKit power sources

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    pub fn IOPSNotificationCreateRunLoopSource(
        callback: extern "C" fn(*mut c_void),
        context: *mut c_void,
    ) -> CFRunLoopSourceRef;
    pub fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    pub fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    pub fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;
    pub fn IOPSGetProvidingPowerSourceType(blob: CFTypeRef) -> CFStringRef;
}

// ------------------------------------------------------------------ Mach / sysctl

pub type MachPort = u32;
pub type KernReturn = i32;

pub const HOST_CPU_LOAD_INFO: i32 = 3;
pub const HOST_VM_INFO64: i32 = 4;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct HostCpuLoadInfo {
    /// user, system, idle, nice
    pub ticks: [u32; 4],
}

#[repr(C, align(8))]
#[derive(Default, Clone, Copy)]
pub struct VmStatistics64 {
    pub free_count: u32,
    pub active_count: u32,
    pub inactive_count: u32,
    pub wire_count: u32,
    pub zero_fill_count: u64,
    pub reactivations: u64,
    pub pageins: u64,
    pub pageouts: u64,
    pub faults: u64,
    pub cow_faults: u64,
    pub lookups: u64,
    pub hits: u64,
    pub purges: u64,
    pub purgeable_count: u32,
    pub speculative_count: u32,
    pub decompressions: u64,
    pub compressions: u64,
    pub swapins: u64,
    pub swapouts: u64,
    pub compressor_page_count: u32,
    pub throttled_count: u32,
    pub external_page_count: u32,
    pub internal_page_count: u32,
    pub total_uncompressed_pages_in_compressor: u64,
    pub swapped_count: u64,
}

extern "C" {
    pub fn mach_host_self() -> MachPort;
    pub fn mach_task_self() -> MachPort;
    pub fn mach_port_deallocate(task: MachPort, name: MachPort) -> KernReturn;
    pub fn host_statistics(
        host: MachPort,
        flavor: i32,
        info: *mut i32,
        count: *mut u32,
    ) -> KernReturn;
    pub fn host_statistics64(
        host: MachPort,
        flavor: i32,
        info: *mut i32,
        count: *mut u32,
    ) -> KernReturn;
    pub fn host_page_size(host: MachPort, out: *mut usize) -> KernReturn;
    pub fn sysctlbyname(
        name: *const c_char,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> i32;
}

// ------------------------------------------------------------------ CoreAudio / CoreMediaIO

pub type AudioObjectID = u32;
pub type OSStatus = i32;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PropertyAddress {
    pub selector: u32,
    pub scope: u32,
    pub element: u32,
}

impl PropertyAddress {
    pub const fn new(selector: u32, scope: u32) -> Self {
        Self {
            selector,
            scope,
            element: 0,
        }
    }
}

pub type PropertyListenerProc =
    extern "C" fn(AudioObjectID, u32, *const PropertyAddress, *mut c_void) -> OSStatus;

pub const kAudioObjectSystemObject: AudioObjectID = 1;
pub const SCOPE_GLOBAL: u32 = fourcc(b"glob");
pub const SCOPE_INPUT: u32 = fourcc(b"inpt");
pub const SCOPE_OUTPUT: u32 = fourcc(b"outp");

pub const kAudioHardwarePropertyDevices: u32 = fourcc(b"dev#");
pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = fourcc(b"dOut");
pub const kAudioHardwarePropertyDefaultInputDevice: u32 = fourcc(b"dIn ");
pub const kAudioObjectPropertyName: u32 = fourcc(b"lnam");
pub const kAudioDevicePropertyStreams: u32 = fourcc(b"stm#");
pub const kAudioDevicePropertyTransportType: u32 = fourcc(b"tran");
pub const kAudioObjectPropertyManufacturer: u32 = fourcc(b"lmak");
pub const kAudioDevicePropertyDataSource: u32 = fourcc(b"ssrc");
pub const kAudioDevicePropertyIsHidden: u32 = fourcc(b"hidn");
pub const kAudioDevicePropertyDeviceIsRunningSomewhere: u32 = fourcc(b"gone");
pub const kAudioDevicePropertyMute: u32 = fourcc(b"mute");
pub const kAudioDevicePropertyVolumeScalar: u32 = fourcc(b"volm");
pub const kAudioHardwareServiceDeviceProperty_VirtualMainVolume: u32 = fourcc(b"vmvc");

/// CoreMediaIO uses the same address layout and the same selector values we need.
pub const kCMIOObjectSystemObject: AudioObjectID = 1;
pub const kCMIOHardwarePropertyDevices: u32 = fourcc(b"dev#");
pub const kCMIODevicePropertyDeviceIsRunningSomewhere: u32 = fourcc(b"gone");

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    pub fn AudioObjectHasProperty(id: AudioObjectID, addr: *const PropertyAddress) -> u8;
    pub fn AudioObjectIsPropertySettable(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        out: *mut u8,
    ) -> OSStatus;
    pub fn AudioObjectGetPropertyDataSize(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        out_size: *mut u32,
    ) -> OSStatus;
    pub fn AudioObjectGetPropertyData(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        io_size: *mut u32,
        out: *mut c_void,
    ) -> OSStatus;
    pub fn AudioObjectSetPropertyData(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
    pub fn AudioObjectAddPropertyListener(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        proc_: PropertyListenerProc,
        client: *mut c_void,
    ) -> OSStatus;
    pub fn AudioObjectRemovePropertyListener(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        proc_: PropertyListenerProc,
        client: *mut c_void,
    ) -> OSStatus;
}

// The virtual main volume property is implemented by AudioToolbox on top of the HAL;
// linking it makes sure that handler is loaded.
#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {}

#[link(name = "CoreMediaIO", kind = "framework")]
extern "C" {
    pub fn CMIOObjectHasProperty(id: AudioObjectID, addr: *const PropertyAddress) -> u8;
    pub fn CMIOObjectGetPropertyDataSize(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        out_size: *mut u32,
    ) -> OSStatus;
    pub fn CMIOObjectGetPropertyData(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        data_size: u32,
        data_used: *mut u32,
        out: *mut c_void,
    ) -> OSStatus;
    pub fn CMIOObjectAddPropertyListener(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        proc_: PropertyListenerProc,
        client: *mut c_void,
    ) -> OSStatus;
    pub fn CMIOObjectRemovePropertyListener(
        id: AudioObjectID,
        addr: *const PropertyAddress,
        proc_: PropertyListenerProc,
        client: *mut c_void,
    ) -> OSStatus;
}

// ------------------------------------------------------------------ CoreGraphics

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

pub const kCGWindowListOptionOnScreenOnly: u32 = 1 << 0;
pub const kCGWindowListExcludeDesktopElements: u32 = 1 << 4;
pub const kCGNullWindowID: u32 = 0;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub static kCGWindowLayer: CFStringRef;
    pub static kCGWindowBounds: CFStringRef;
    pub static kCGWindowOwnerPID: CFStringRef;
    pub static kCGWindowAlpha: CFStringRef;

    pub fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    pub fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect)
        -> bool;
    pub fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    pub fn CGDisplayBounds(display: u32) -> CGRect;
}

// ------------------------------------------------------------------ CoreFoundation (more)

pub type CFDataRef = *const c_void;
pub type CFTimeInterval = f64;

/// Opaque; only its address is passed (`kCFTypeArrayCallBacks`).
#[repr(C)]
pub struct CFArrayCallBacks {
    _private: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFTypeArrayCallBacks: CFArrayCallBacks;
    pub fn CFRunLoopRunInMode(mode: CFStringRef, seconds: CFTimeInterval, return_after_source: u8) -> i32;
    pub fn CFArrayCreate(
        alloc: CFAllocatorRef,
        values: *const *const c_void,
        count: CFIndex,
        callbacks: *const CFArrayCallBacks,
    ) -> CFArrayRef;
    pub fn CFDataCreate(alloc: CFAllocatorRef, bytes: *const u8, len: CFIndex) -> CFDataRef;
    pub fn CFPropertyListCreateWithData(
        alloc: CFAllocatorRef,
        data: CFDataRef,
        options: usize,
        format: *mut CFIndex,
        error: *mut *const c_void,
    ) -> CFTypeRef;
}

// ------------------------------------------------------------------ FSEvents (CoreServices)

pub type FSEventStreamRef = *mut c_void;

pub const kFSEventStreamEventIdSinceNow: u64 = u64::MAX;
pub const kFSEventStreamCreateFlagNoDefer: u32 = 0x02;

#[repr(C)]
pub struct FSEventStreamContext {
    pub version: CFIndex,
    pub info: *mut c_void,
    pub retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    pub release: Option<extern "C" fn(*const c_void)>,
    pub copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
}

pub type FSEventStreamCallback = extern "C" fn(
    stream: FSEventStreamRef,
    info: *mut c_void,
    count: usize,
    paths: *mut c_void,
    flags: *const u32,
    ids: *const u64,
);

#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    pub fn FSEventStreamCreate(
        alloc: CFAllocatorRef,
        callback: FSEventStreamCallback,
        context: *mut FSEventStreamContext,
        paths: CFArrayRef,
        since: u64,
        latency: CFTimeInterval,
        flags: u32,
    ) -> FSEventStreamRef;
    pub fn FSEventStreamScheduleWithRunLoop(stream: FSEventStreamRef, rl: CFRunLoopRef, mode: CFStringRef);
    pub fn FSEventStreamStart(stream: FSEventStreamRef) -> u8;
    pub fn FSEventStreamStop(stream: FSEventStreamRef);
    pub fn FSEventStreamInvalidate(stream: FSEventStreamRef);
    pub fn FSEventStreamRelease(stream: FSEventStreamRef);
}

// ------------------------------------------------------------------ IOKit power management

pub type IOPMAssertionID = u32;
pub const kIOPMAssertionLevelOn: u32 = 255;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    pub fn IOPMAssertionCreateWithName(
        assertion_type: CFStringRef,
        level: u32,
        name: CFStringRef,
        id: *mut IOPMAssertionID,
    ) -> i32;
    pub fn IOPMAssertionRelease(id: IOPMAssertionID) -> i32;
    pub fn IOPSCopyExternalPowerAdapterDetails() -> CFDictionaryRef;
}

// ------------------------------------------------------------------ SystemConfiguration reachability

pub type SCNetworkReachabilityRef = *const c_void;
pub const kSCNetworkReachabilityFlagsReachable: u32 = 1 << 1;
pub const kSCNetworkReachabilityFlagsConnectionRequired: u32 = 1 << 2;

#[repr(C)]
pub struct SCNetworkReachabilityContext {
    pub version: CFIndex,
    pub info: *mut c_void,
    pub retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    pub release: Option<extern "C" fn(*const c_void)>,
    pub copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
}

/// `struct sockaddr_in` (BSD layout, with the length byte).
#[repr(C)]
#[derive(Default)]
pub struct SockAddrIn {
    pub len: u8,
    pub family: u8,
    pub port: u16,
    pub addr: u32,
    pub zero: [u8; 8],
}

pub const AF_INET: u8 = 2;

pub type SCNetworkReachabilityCallBack = extern "C" fn(SCNetworkReachabilityRef, u32, *mut c_void);

#[link(name = "SystemConfiguration", kind = "framework")]
extern "C" {
    pub fn SCNetworkReachabilityCreateWithAddress(
        alloc: CFAllocatorRef,
        address: *const SockAddrIn,
    ) -> SCNetworkReachabilityRef;
    pub fn SCNetworkReachabilityGetFlags(target: SCNetworkReachabilityRef, flags: *mut u32) -> u8;
    pub fn SCNetworkReachabilitySetCallback(
        target: SCNetworkReachabilityRef,
        callback: Option<SCNetworkReachabilityCallBack>,
        context: *mut SCNetworkReachabilityContext,
    ) -> u8;
    pub fn SCNetworkReachabilityScheduleWithRunLoop(
        target: SCNetworkReachabilityRef,
        rl: CFRunLoopRef,
        mode: CFStringRef,
    ) -> u8;
    pub fn SCNetworkReachabilityUnscheduleFromRunLoop(
        target: SCNetworkReachabilityRef,
        rl: CFRunLoopRef,
        mode: CFStringRef,
    ) -> u8;
}

// ------------------------------------------------------------------ Carbon hot keys

pub type EventTargetRef = *mut c_void;
pub type EventHotKeyRef = *mut c_void;
pub type EventHandlerRef = *mut c_void;
pub type EventHandlerCallRef = *mut c_void;
pub type EventRef = *mut c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct EventHotKeyID {
    pub signature: u32,
    pub id: u32,
}

#[repr(C)]
pub struct EventTypeSpec {
    pub event_class: u32,
    pub event_kind: u32,
}

pub const kEventClassKeyboard: u32 = fourcc(b"keyb");
pub const kEventHotKeyPressed: u32 = 5;
pub const kEventParamDirectObject: u32 = fourcc(b"----");
pub const typeEventHotKeyID: u32 = fourcc(b"hkid");

pub type EventHandlerProc = extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OSStatus;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    pub fn GetApplicationEventTarget() -> EventTargetRef;
    pub fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerProc,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out: *mut EventHandlerRef,
    ) -> OSStatus;
    pub fn RemoveEventHandler(handler: EventHandlerRef) -> OSStatus;
    pub fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out: *mut EventHotKeyRef,
    ) -> OSStatus;
    pub fn UnregisterEventHotKey(hot_key: EventHotKeyRef) -> OSStatus;
    pub fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        size: u32,
        actual_size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
}
