//! The global hotkey on macOS: Carbon `RegisterEventHotKey` on the application event target,
//! with a `kEventHotKeyPressed` handler. Works without Accessibility permission. Main thread
//! only (the app's event loop delivers the presses).

use crate::ffi::*;
use dyn_core::hotkey::{Hotkey, HotkeyAction};
use dyn_core::{Event, EventSink};
use std::ffi::c_void;

/// `'22nd'`: tells our hotkey events from other handlers' on the same target.
const SIGNATURE: u32 = fourcc(b"22nd");
const ID: u32 = 1;

struct Ctx {
    action: HotkeyAction,
    sink: EventSink,
}

extern "C" fn pressed(_call: EventHandlerCallRef, event: EventRef, user: *mut c_void) -> OSStatus {
    let mut id = EventHotKeyID::default();
    // SAFETY: reads the hot key id parameter into a struct of the right size.
    let st = unsafe {
        GetEventParameter(
            event,
            kEventParamDirectObject,
            typeEventHotKeyID,
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>() as u32,
            std::ptr::null_mut(),
            (&mut id as *mut EventHotKeyID).cast(),
        )
    };
    if st != 0 || id.signature != SIGNATURE || id.id != ID {
        // eventNotHandledErr: let other handlers see it.
        return -9874;
    }
    // SAFETY: `user` is the Box<Ctx> owned by the GlobalHotkey that installed this handler.
    let ctx = unsafe { &*(user as *const Ctx) };
    (ctx.sink)(Event::Hotkey(ctx.action));
    0
}

/// A registered global hotkey; dropping it unregisters it. Create and drop on the main thread.
pub struct GlobalHotkey {
    hotkey: EventHotKeyRef,
    handler: EventHandlerRef,
    _ctx: Box<Ctx>,
}

impl GlobalHotkey {
    /// Registers `hotkey`; each press sends `Event::Hotkey(action)` to `sink`. Fails (with the
    /// OSStatus) when the combination is taken.
    pub fn register(hotkey: Hotkey, action: HotkeyAction, sink: EventSink) -> Result<GlobalHotkey, String> {
        let ctx = Box::new(Ctx { action, sink });
        let spec = EventTypeSpec { event_class: kEventClassKeyboard, event_kind: kEventHotKeyPressed };
        let mut handler: EventHandlerRef = std::ptr::null_mut();
        let mut hk: EventHotKeyRef = std::ptr::null_mut();
        // SAFETY: the handler's user data is the boxed Ctx, kept alive until it is removed.
        unsafe {
            let target = GetApplicationEventTarget();
            let user = &*ctx as *const Ctx as *mut c_void;
            let st = InstallEventHandler(target, pressed, 1, &spec, user, &mut handler);
            if st != 0 {
                return Err(format!("InstallEventHandler failed: {st}"));
            }
            let id = EventHotKeyID { signature: SIGNATURE, id: ID };
            let st = RegisterEventHotKey(
                u32::from(hotkey.mac_keycode()),
                hotkey.mac_modifiers(),
                id,
                target,
                0,
                &mut hk,
            );
            if st != 0 {
                RemoveEventHandler(handler);
                return Err(format!("{} is taken ({st})", hotkey.label_mac()));
            }
        }
        Ok(GlobalHotkey { hotkey: hk, handler, _ctx: ctx })
    }
}

impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        // SAFETY: our own registrations, removed once, before the Ctx box is freed.
        unsafe {
            UnregisterEventHotKey(self.hotkey);
            RemoveEventHandler(self.handler);
        }
    }
}
