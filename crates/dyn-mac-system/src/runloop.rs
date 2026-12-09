//! Dedicated CFRunLoop thread hosting the IOKit power-source notification, the
//! IOBluetooth connect notifications and the network reachability callback (all run-loop
//! based).

use crate::bluetooth::{self, BluetoothStatus};
use crate::cf;
use crate::ffi::*;
use crate::power;
use dyn_core::notice::SysNotice;
use dyn_core::{Event, EventSink, PowerState};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// CFRunLoopSource is documented thread-safe for signalling.
struct SendSource(CFRunLoopSourceRef);
// SAFETY: only used for CFRunLoopSourceSignal / CFRunLoopWakeUp, both thread-safe.
unsafe impl Send for SendSource {}

struct SendRunLoop(CFRunLoopRef);
// SAFETY: see above.
unsafe impl Send for SendRunLoop {}

pub(crate) struct RunLoopThread {
    stop_src: SendSource,
    rl: SendRunLoop,
    handle: Option<JoinHandle<()>>,
}

struct PowerCtx {
    sink: EventSink,
    last: RefCell<Option<PowerState>>,
}

impl PowerCtx {
    fn emit(&self) {
        let s = power::read_power_state();
        let mut last = self.last.borrow_mut();
        let plugged = s.has_battery && s.on_ac && last.is_some_and(|p| !p.on_ac);
        if *last != Some(s) {
            *last = Some(s);
            (self.sink)(Event::Power(s));
        }
        if plugged {
            if let Some(w) = adapter_watts() {
                (self.sink)(Event::Notice(SysNotice::ChargingWatts(w)));
            }
        }
    }
}

/// The connected power adapter's rating in watts, when macOS knows it.
fn adapter_watts() -> Option<u32> {
    // SAFETY: a +1 dictionary released by `cf::Owned`; typed lookups.
    unsafe {
        let d = cf::Owned::new(IOPSCopyExternalPowerAdapterDetails())?;
        let w = cf::as_i64(cf::get(d.0, "Watts"))?;
        u32::try_from(w).ok().filter(|w| *w > 0)
    }
}

/// Online / offline from SystemConfiguration reachability of the default route.
struct NetCtx {
    sink: EventSink,
    /// Last state; the first reading is the baseline.
    online: RefCell<Option<bool>>,
}

impl NetCtx {
    fn update(&self, flags: u32) {
        let on = flags & kSCNetworkReachabilityFlagsReachable != 0
            && flags & kSCNetworkReachabilityFlagsConnectionRequired == 0;
        let prev = self.online.borrow_mut().replace(on);
        if prev.is_some_and(|p| p != on) {
            (self.sink)(Event::Notice(SysNotice::Network { online: on }));
        }
    }
}

extern "C" fn reachability_changed(_target: SCNetworkReachabilityRef, flags: u32, info: *mut c_void) {
    // SAFETY: info is the Box<NetCtx> owned by the run-loop thread for its lifetime.
    let ctx = unsafe { &*(info as *const NetCtx) };
    ctx.update(flags);
}

extern "C" fn power_changed(ctx: *mut c_void) {
    // SAFETY: ctx is the Box<PowerCtx> owned by the run-loop thread for its lifetime.
    let ctx = unsafe { &*(ctx as *const PowerCtx) };
    ctx.emit();
}

extern "C" fn stop_perform(_info: *mut c_void) {
    // SAFETY: perform runs on the run-loop thread itself.
    unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
}

impl RunLoopThread {
    pub fn spawn(sink: EventSink, bt_status: Arc<Mutex<BluetoothStatus>>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<(SendSource, SendRunLoop)>();
        let handle = std::thread::Builder::new()
            .name("dyn-mac-system-runloop".into())
            .spawn(move || {
                // SAFETY: all CF objects created here are used and released on this thread.
                unsafe {
                    let rl = CFRunLoopGetCurrent();
                    let mut sctx = CFRunLoopSourceContext {
                        version: 0,
                        info: std::ptr::null_mut(),
                        retain: None,
                        release: None,
                        copy_description: None,
                        equal: None,
                        hash: None,
                        schedule: None,
                        cancel: None,
                        perform: Some(stop_perform),
                    };
                    // Doubles as keep-alive (a run loop with no sources returns at once)
                    // and race-free stop signal (a signalled source survives until run).
                    let stop_src = CFRunLoopSourceCreate(std::ptr::null(), 0, &mut sctx);
                    CFRunLoopAddSource(rl, stop_src, kCFRunLoopDefaultMode);
                    let _ = tx.send((SendSource(stop_src), SendRunLoop(rl)));

                    let pctx = Box::new(PowerCtx {
                        sink: sink.clone(),
                        last: RefCell::new(None),
                    });
                    let pptr = &*pctx as *const PowerCtx as *mut c_void;
                    let psrc = IOPSNotificationCreateRunLoopSource(power_changed, pptr);
                    if !psrc.is_null() {
                        CFRunLoopAddSource(rl, psrc, kCFRunLoopDefaultMode);
                    }
                    pctx.emit();

                    let nctx = Box::new(NetCtx { sink: sink.clone(), online: RefCell::new(None) });
                    let addr = SockAddrIn { len: std::mem::size_of::<SockAddrIn>() as u8, family: AF_INET, ..Default::default() };
                    let reach = SCNetworkReachabilityCreateWithAddress(std::ptr::null(), &addr);
                    if !reach.is_null() {
                        let mut flags = 0u32;
                        if SCNetworkReachabilityGetFlags(reach, &mut flags) != 0 {
                            nctx.update(flags);
                        }
                        let mut rctx = SCNetworkReachabilityContext {
                            version: 0,
                            info: &*nctx as *const NetCtx as *mut c_void,
                            retain: None,
                            release: None,
                            copy_description: None,
                        };
                        SCNetworkReachabilitySetCallback(reach, Some(reachability_changed), &mut rctx);
                        SCNetworkReachabilityScheduleWithRunLoop(reach, rl, kCFRunLoopDefaultMode);
                    }

                    let st = bluetooth::start(sink);
                    *bt_status.lock().unwrap_or_else(|e| e.into_inner()) = st;

                    CFRunLoopRun();

                    bluetooth::stop();
                    if !reach.is_null() {
                        SCNetworkReachabilityUnscheduleFromRunLoop(reach, rl, kCFRunLoopDefaultMode);
                        SCNetworkReachabilitySetCallback(reach, None, std::ptr::null_mut());
                        CFRelease(reach);
                    }
                    drop(nctx);
                    if !psrc.is_null() {
                        CFRunLoopRemoveSource(rl, psrc, kCFRunLoopDefaultMode);
                        CFRunLoopSourceInvalidate(psrc);
                        CFRelease(psrc);
                    }
                    drop(pctx);
                    CFRunLoopSourceInvalidate(stop_src);
                    // Released by the owner after join (it still holds the pointer).
                }
            })
            .expect("spawn dyn-mac-system-runloop");
        let (stop_src, rl) = rx.recv().expect("run-loop thread failed to start");
        Self {
            stop_src,
            rl,
            handle: Some(handle),
        }
    }
}

impl Drop for RunLoopThread {
    fn drop(&mut self) {
        // SAFETY: source and run loop stay alive until we release them below.
        unsafe {
            CFRunLoopSourceSignal(self.stop_src.0);
            CFRunLoopWakeUp(self.rl.0);
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        // SAFETY: +1 from CFRunLoopSourceCreate; thread has finished using it.
        unsafe { CFRelease(self.stop_src.0) };
    }
}
