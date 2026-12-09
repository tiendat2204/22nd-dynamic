//! Display brightness through the private `DisplayServices` framework, resolved
//! at runtime so a missing symbol never breaks linking or launch.

use crate::decode::step_level;
use crate::ffi::*;
use dyn_core::{HudKind, HudState};

type GetFn = unsafe extern "C" fn(CGDirectDisplayID, *mut f32) -> i32;
type SetFn = unsafe extern "C" fn(CGDirectDisplayID, f32) -> i32;
type CanFn = unsafe extern "C" fn(CGDirectDisplayID) -> u8;
type ChangedFn = unsafe extern "C" fn(CGDirectDisplayID, f64);

pub struct DisplayServices {
    get: GetFn,
    set: SetFn,
    can_change: Option<CanFn>,
    changed: Option<ChangedFn>,
}

impl DisplayServices {
    pub fn load() -> Option<Self> {
        let h = open_framework(
            c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices",
        )?;
        // SAFETY: the symbols have these C signatures in DisplayServices.
        unsafe {
            Some(Self {
                get: std::mem::transmute::<*mut _, GetFn>(symbol(h, c"DisplayServicesGetBrightness")?),
                set: std::mem::transmute::<*mut _, SetFn>(symbol(h, c"DisplayServicesSetBrightness")?),
                can_change: symbol(h, c"DisplayServicesCanChangeBrightness")
                    .map(|p| std::mem::transmute::<*mut _, CanFn>(p)),
                changed: symbol(h, c"DisplayServicesBrightnessChanged")
                    .map(|p| std::mem::transmute::<*mut _, ChangedFn>(p)),
            })
        }
    }

    /// Built-in panel if there is one, otherwise the main display
    /// (Apple external displays such as Studio Display answer DisplayServices too).
    fn target() -> CGDirectDisplayID {
        let mut ids = [0u32; 16];
        let mut n = 0u32;
        // SAFETY: buffer holds 16 entries.
        let st = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) };
        if st == 0 {
            // SAFETY: plain query on an id we got from the system.
            if let Some(&id) = ids[..n as usize].iter().find(|&&id| unsafe { CGDisplayIsBuiltin(id) } != 0) {
                return id;
            }
        }
        // SAFETY: plain query.
        unsafe { CGMainDisplayID() }
    }

    fn get_on(&self, id: CGDirectDisplayID) -> Option<f32> {
        if let Some(can) = self.can_change {
            // SAFETY: valid fn pointer from dlsym.
            if unsafe { can(id) } == 0 {
                return None;
            }
        }
        let mut v = 0f32;
        // SAFETY: valid fn pointer; `v` is writable.
        let st = unsafe { (self.get)(id, &mut v) };
        (st == 0 && v.is_finite()).then_some(v.clamp(0.0, 1.0))
    }

    pub fn read(&self) -> Option<HudState> {
        let level = self.get_on(Self::target())?;
        Some(HudState { kind: HudKind::Brightness, level, muted: false })
    }

    pub fn step(&self, up: bool, step: f32) -> Option<HudState> {
        let id = Self::target();
        let cur = self.get_on(id)?;
        let next = step_level(cur, up, step);
        // SAFETY: valid fn pointer.
        if unsafe { (self.set)(id, next) } != 0 {
            return None;
        }
        if let Some(changed) = self.changed {
            // SAFETY: valid fn pointer; tells the system (and its observers) about the change.
            unsafe { changed(id, next as f64) };
        }
        Some(HudState { kind: HudKind::Brightness, level: next, muted: false })
    }
}
