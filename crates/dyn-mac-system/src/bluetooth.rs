//! Bluetooth audio device connect / disconnect via IOBluetooth.
//!
//! Must run on a thread with a CFRunLoop (the monitor's run-loop thread); all callbacks
//! are delivered there. State is thread-local to that thread.

use dyn_core::{BluetoothEvent, Event, EventSink};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject, NSObject, Sel};
use objc2::{define_class, msg_send, sel, ClassType};
use objc2_foundation::NSString;
use std::cell::RefCell;
use std::time::{Duration, Instant};

#[link(name = "IOBluetooth", kind = "framework")]
extern "C" {}
#[link(name = "CoreBluetooth", kind = "framework")]
extern "C" {}

/// Whether Bluetooth connect notifications are running, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluetoothStatus {
    /// Not started yet (monitor still initialising).
    Starting,
    /// Notifications registered.
    Active,
    /// The user denied (or MDM restricted) Bluetooth access for this app.
    Denied,
    /// Access not yet granted and the main bundle has no `NSBluetoothAlwaysUsageDescription`,
    /// so asking would get the process killed by TCC. Run from a signed `.app` with the key.
    MissingUsageDescription,
    /// IOBluetooth classes missing or registration returned nil.
    Unavailable,
}

/// `CBManagerAuthorization` values.
const AUTH_NOT_DETERMINED: isize = 0;
const AUTH_ALLOWED: isize = 3;

/// Connect callbacks during registration (which can block for seconds) or within this
/// window after it returns are the already-connected devices IOBluetooth replays at
/// startup; they are tracked (for disconnect) but not reported.
const INITIAL_REPLAY_WINDOW: Duration = Duration::from_millis(1500);

/// Bluetooth class-of-device helpers.
pub(crate) fn is_audio_class(cod: u32) -> bool {
    const MAJOR_AUDIO: u32 = 0x04;
    const SERVICE_AUDIO: u32 = 1 << 21;
    ((cod >> 8) & 0x1F) == MAJOR_AUDIO || cod & SERVICE_AUDIO != 0
}

/// Picks a single battery figure: the lower earbud when both are known, else the
/// single-unit value. 0 means "unknown" in IOBluetooth. The case is ignored on purpose:
/// a low case shouldn't make the buds look empty.
pub(crate) fn pick_battery(single: u8, left: u8, right: u8) -> Option<u8> {
    let valid = |v: u8| (1..=100).contains(&v).then_some(v);
    match (valid(left), valid(right)) {
        (Some(l), Some(r)) => Some(l.min(r)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => valid(single),
    }
}

/// Sends a no-arg message returning an integer, reading it as `u64`.
/// Bypasses objc2's encoding check because private getters vary in declared width.
unsafe fn msg_int(obj: *const AnyObject, sel: Sel) -> u64 {
    let f: unsafe extern "C" fn(*const AnyObject, Sel) -> u64 =
        std::mem::transmute(objc2::ffi::objc_msgSend as *const ());
    f(obj, sel)
}

unsafe fn responds(obj: &AnyObject, sel: Sel) -> bool {
    msg_send![obj, respondsToSelector: sel]
}

fn device_name(dev: &AnyObject) -> String {
    // SAFETY: IOBluetoothDevice implements -nameOrAddress returning NSString.
    let s: Option<Retained<NSString>> = unsafe { msg_send![dev, nameOrAddress] };
    s.map(|s| s.to_string())
        .unwrap_or_else(|| "Bluetooth device".into())
}

fn device_battery(dev: &AnyObject) -> Option<u8> {
    // These getters are private IOBluetoothDevice API; guard every call.
    let get = |name: Sel| -> u8 {
        // SAFETY: only called if the object responds; low byte of an integer return.
        unsafe {
            if responds(dev, name) {
                (msg_int(dev, name) & 0xFF) as u8
            } else {
                0
            }
        }
    };
    pick_battery(
        get(sel!(batteryPercentSingle)),
        get(sel!(batteryPercentLeft)),
        get(sel!(batteryPercentRight)),
    )
}

fn is_audio_device(dev: &AnyObject) -> bool {
    // SAFETY: -classOfDevice is public IOBluetoothDevice API returning a 32-bit value.
    let cod = unsafe { msg_int(dev, sel!(classOfDevice)) } as u32;
    is_audio_class(cod)
}

struct BtState {
    sink: EventSink,
    observer: Retained<BtObserver>,
    connect_note: Option<Retained<AnyObject>>,
    disconnect_notes: Vec<Retained<AnyObject>>,
    /// Set when `registerForConnectNotifications` returned; `None` while it runs.
    registered_at: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<BtState>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[name = "DynSystemBluetoothObserver"]
    struct BtObserver;

    impl BtObserver {
        #[unsafe(method(connected:device:))]
        fn connected(&self, _note: Option<&AnyObject>, device: Option<&AnyObject>) {
            if let Some(d) = device {
                on_connected(d);
            }
        }

        #[unsafe(method(disconnected:device:))]
        fn disconnected(&self, note: Option<&AnyObject>, device: Option<&AnyObject>) {
            on_disconnected(note, device);
        }
    }
);

fn on_connected(dev: &AnyObject) {
    let Some((observer, sink, replay)) = STATE.with_borrow(|s| {
        s.as_ref().map(|s| {
            (
                s.observer.clone(),
                s.sink.clone(),
                s.registered_at
                    .is_none_or(|t| t.elapsed() < INITIAL_REPLAY_WINDOW),
            )
        })
    }) else {
        return;
    };
    if !is_audio_device(dev) {
        return;
    }
    // SAFETY: public IOBluetoothDevice API; selector matches BtObserver's method.
    let note: Option<Retained<AnyObject>> = unsafe {
        msg_send![dev, registerForDisconnectNotification: &*observer, selector: sel!(disconnected:device:)]
    };
    if let Some(n) = note {
        STATE.with_borrow_mut(|s| {
            if let Some(s) = s {
                s.disconnect_notes.push(n);
            }
        });
    }
    // A replayed (already connected) device is reported for its battery
    // only: the output picker shows it, no activity announces it.
    sink(Event::Bluetooth(BluetoothEvent {
        name: device_name(dev),
        connected: true,
        battery: device_battery(dev),
        announce: !replay,
    }));
}

fn on_disconnected(note: Option<&AnyObject>, dev: Option<&AnyObject>) {
    if let Some(n) = note {
        // SAFETY: IOBluetoothUserNotification -unregister.
        unsafe {
            let _: () = msg_send![n, unregister];
        }
        STATE.with_borrow_mut(|s| {
            if let Some(s) = s {
                s.disconnect_notes.retain(|x| !std::ptr::eq(&**x, n));
            }
        });
    }
    let sink = STATE.with_borrow(|s| s.as_ref().map(|s| s.sink.clone()));
    if let (Some(sink), Some(d)) = (sink, dev) {
        sink(Event::Bluetooth(BluetoothEvent {
            name: device_name(d),
            connected: false,
            battery: None,
            announce: true,
        }));
    }
}

/// Decides whether it is safe to touch IOBluetooth from this process.
fn authorization() -> BluetoothStatus {
    if std::env::var_os("DYN_SYSTEM_BT_FORCE").is_some() {
        return BluetoothStatus::Active;
    }
    let Some(cb) = AnyClass::get(c"CBManager") else {
        return BluetoothStatus::Unavailable;
    };
    // SAFETY: +[CBManager authorization] (macOS 10.15+) returns NSInteger, never prompts.
    let auth = unsafe {
        if !msg_send![cb, respondsToSelector: sel!(authorization)] {
            return BluetoothStatus::Unavailable;
        }
        msg_int((cb as *const AnyClass).cast(), sel!(authorization)) as isize
    };
    match auth {
        AUTH_ALLOWED => BluetoothStatus::Active,
        AUTH_NOT_DETERMINED if has_usage_description() => BluetoothStatus::Active,
        AUTH_NOT_DETERMINED => BluetoothStatus::MissingUsageDescription,
        _ => BluetoothStatus::Denied,
    }
}

fn has_usage_description() -> bool {
    let Some(bundle_cls) = AnyClass::get(c"NSBundle") else {
        return false;
    };
    let key = NSString::from_str("NSBluetoothAlwaysUsageDescription");
    // SAFETY: +[NSBundle mainBundle], -objectForInfoDictionaryKey:.
    unsafe {
        let bundle: Option<Retained<AnyObject>> = msg_send![bundle_cls, mainBundle];
        let Some(bundle) = bundle else { return false };
        let v: Option<Retained<AnyObject>> = msg_send![&*bundle, objectForInfoDictionaryKey: &*key];
        v.is_some()
    }
}

/// Registers for connect notifications. Call on the run-loop thread.
pub(crate) fn start(sink: EventSink) -> BluetoothStatus {
    let status = authorization();
    if status != BluetoothStatus::Active {
        return status;
    }
    autoreleasepool(|_| {
        let Some(dev_cls) = AnyClass::get(c"IOBluetoothDevice") else {
            return BluetoothStatus::Unavailable;
        };
        // SAFETY: plain NSObject subclass with no ivars.
        let observer: Retained<BtObserver> = unsafe { msg_send![BtObserver::class(), new] };
        STATE.with_borrow_mut(|s| {
            *s = Some(BtState {
                sink,
                observer: observer.clone(),
                connect_note: None,
                disconnect_notes: Vec::new(),
                registered_at: None,
            })
        });
        // SAFETY: +[IOBluetoothDevice registerForConnectNotifications:selector:]; the
        // observer implements the selector. May call back synchronously (no borrow held).
        let note: Option<Retained<AnyObject>> = unsafe {
            msg_send![dev_cls, registerForConnectNotifications: &*observer, selector: sel!(connected:device:)]
        };
        match note {
            Some(n) => {
                STATE.with_borrow_mut(|s| {
                    if let Some(s) = s {
                        s.connect_note = Some(n);
                        s.registered_at = Some(Instant::now());
                    }
                });
                BluetoothStatus::Active
            }
            None => {
                STATE.with_borrow_mut(|s| *s = None);
                BluetoothStatus::Unavailable
            }
        }
    })
}

/// Unregisters everything. Call on the run-loop thread.
pub(crate) fn stop() {
    let Some(state) = STATE.with_borrow_mut(|s| s.take()) else {
        return;
    };
    autoreleasepool(|_| {
        for n in state
            .connect_note
            .iter()
            .chain(state.disconnect_notes.iter())
        {
            // SAFETY: IOBluetoothUserNotification -unregister.
            unsafe {
                let _: () = msg_send![&**n, unregister];
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_class_detection() {
        // AirPods: major Audio/Video (0x04), minor headphones, audio service bit.
        assert!(is_audio_class(0x240418));
        // Service bit only (e.g. phone advertising audio).
        assert!(is_audio_class(0x20020C));
        // Keyboard: major peripheral (0x05), no audio service.
        assert!(!is_audio_class(0x002540));
    }

    #[test]
    fn battery_pick() {
        assert_eq!(pick_battery(0, 80, 60), Some(60));
        assert_eq!(pick_battery(0, 0, 70), Some(70));
        assert_eq!(pick_battery(55, 0, 0), Some(55));
        assert_eq!(pick_battery(0, 0, 0), None);
        assert_eq!(pick_battery(0, 200, 0), None);
    }
}
