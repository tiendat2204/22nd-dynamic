//! Caps Lock / Num Lock state → HUD events (pure).

use dyn_core::{HudKind, HudState};

/// Last seen toggle state of the lock keys. The first observation is a baseline and
/// reports nothing; afterwards each flip yields one HUD (`level` 1.0 = on, 0.0 = off).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LockKeys {
    caps: Option<bool>,
    num: Option<bool>,
}

impl LockKeys {
    /// Folds the current `(caps, num)` state; returns the HUDs for keys that flipped
    /// (Caps Lock first).
    pub fn observe(&mut self, caps: bool, num: bool) -> Vec<HudState> {
        let mut out = Vec::new();
        for (slot, now, kind) in [
            (&mut self.caps, caps, HudKind::CapsLock),
            (&mut self.num, num, HudKind::NumLock),
        ] {
            if slot.replace(now).is_some_and(|was| was != now) {
                out.push(HudState {
                    kind,
                    level: if now { 1.0 } else { 0.0 },
                    muted: false,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_observation_is_silent() {
        let mut k = LockKeys::default();
        assert!(k.observe(true, false).is_empty());
        assert!(k.observe(true, false).is_empty());
    }

    #[test]
    fn caps_flip_reports_on_then_off() {
        let mut k = LockKeys::default();
        k.observe(false, true);
        let on = k.observe(true, true);
        assert_eq!(
            on,
            vec![HudState {
                kind: HudKind::CapsLock,
                level: 1.0,
                muted: false
            }]
        );
        let off = k.observe(false, true);
        assert_eq!(
            off,
            vec![HudState {
                kind: HudKind::CapsLock,
                level: 0.0,
                muted: false
            }]
        );
    }

    #[test]
    fn num_flip_and_both_at_once() {
        let mut k = LockKeys::default();
        k.observe(false, false);
        assert_eq!(k.observe(false, true)[0].kind, HudKind::NumLock);
        let both = k.observe(true, false);
        assert_eq!(both.len(), 2);
        assert_eq!((both[0].kind, both[0].level), (HudKind::CapsLock, 1.0));
        assert_eq!((both[1].kind, both[1].level), (HudKind::NumLock, 0.0));
    }
}
