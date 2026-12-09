//! Keyboard backlight through the private CoreBrightness `KeyboardBrightnessClient`
//! class, looked up at runtime.

use crate::decode::step_level;
use crate::ffi::*;
use dyn_core::{HudKind, HudState};

pub struct KeyboardBacklight {
    client: Id,
    keyboard: u64,
}

impl KeyboardBacklight {
    /// `None` when the class or a backlit keyboard is missing (e.g. Mac mini).
    pub fn load() -> Option<Self> {
        open_framework(c"/System/Library/PrivateFrameworks/CoreBrightness.framework/CoreBrightness")?;
        autoreleasepool(|| {
            // SAFETY: runtime lookups; every message is guarded by respondsToSelector:.
            unsafe {
                let cls = objc_getClass(c"KeyboardBrightnessClient".as_ptr());
                if cls.is_null() {
                    return None;
                }
                let obj: Id = msg!(cls, sel(c"alloc"); -> Id);
                let client: Id = msg!(obj, sel(c"init"); -> Id);
                if client.is_null() {
                    return None;
                }
                let needed = [
                    sel(c"copyKeyboardBacklightIDs"),
                    sel(c"brightnessForKeyboard:"),
                    sel(c"setBrightness:forKeyboard:"),
                ];
                let release = |o: Id| msg!(o, sel(c"release"); -> ());
                if !needed.iter().all(|&s| responds(client, s)) {
                    release(client);
                    return None;
                }
                let ids: Id = msg!(client, sel(c"copyKeyboardBacklightIDs"); -> Id);
                if ids.is_null() {
                    release(client);
                    return None;
                }
                let count: usize = msg!(ids, sel(c"count"); -> usize);
                let first: Id = if count > 0 {
                    msg!(ids, sel(c"objectAtIndex:"), 0usize => usize; -> Id)
                } else {
                    std::ptr::null_mut()
                };
                let keyboard = (!first.is_null())
                    .then(|| msg!(first, sel(c"unsignedLongLongValue"); -> u64));
                release(ids); // copy… → we own it
                match keyboard {
                    Some(keyboard) => Some(Self { client, keyboard }),
                    None => {
                        release(client);
                        None
                    }
                }
            }
        })
    }

    fn get(&self) -> Option<f32> {
        // SAFETY: selector verified in `load`.
        let v: f32 = autoreleasepool(|| unsafe {
            msg!(self.client, sel(c"brightnessForKeyboard:"), self.keyboard => u64; -> f32)
        });
        v.is_finite().then_some(v.clamp(0.0, 1.0))
    }

    pub fn read(&self) -> Option<HudState> {
        Some(HudState { kind: HudKind::KeyboardBacklight, level: self.get()?, muted: false })
    }

    pub fn step(&self, up: bool, step: f32) -> Option<HudState> {
        let next = step_level(self.get()?, up, step);
        // SAFETY: selector verified in `load`.
        let ok: i8 = autoreleasepool(|| unsafe {
            msg!(self.client, sel(c"setBrightness:forKeyboard:"), next => f32, self.keyboard => u64; -> i8)
        });
        (ok != 0).then_some(HudState { kind: HudKind::KeyboardBacklight, level: next, muted: false })
    }
}

impl Drop for KeyboardBacklight {
    fn drop(&mut self) {
        // SAFETY: we own the +1 reference from alloc/init.
        unsafe { msg!(self.client, sel(c"release"); -> ()) }
    }
}
