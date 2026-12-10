//! Pure helpers: decoding `NX_SYSDEFINED` aux-button events and level step math.

/// `NX_SYSDEFINED` CGEvent / NSEvent type.
pub const NX_SYSDEFINED: u32 = 14;
/// `kCGEventFlagsChanged`: a modifier (or Caps Lock) changed state.
pub const FLAGS_CHANGED: u32 = 12;
/// `kCGEventFlagMaskAlphaShift`: Caps Lock is on.
pub const FLAG_CAPS_LOCK: u64 = 0x0001_0000;
/// `NX_SUBTYPE_AUX_CONTROL_BUTTONS`: media / volume / brightness keys.
pub const AUX_CONTROL_BUTTONS: i16 = 8;

pub const NX_KEYTYPE_SOUND_UP: u32 = 0;
pub const NX_KEYTYPE_SOUND_DOWN: u32 = 1;
pub const NX_KEYTYPE_BRIGHTNESS_UP: u32 = 2;
pub const NX_KEYTYPE_BRIGHTNESS_DOWN: u32 = 3;
pub const NX_KEYTYPE_MUTE: u32 = 7;
pub const NX_KEYTYPE_ILLUMINATION_UP: u32 = 21;
pub const NX_KEYTYPE_ILLUMINATION_DOWN: u32 = 22;

/// `kCGEventFlagMaskShift`.
pub const FLAG_SHIFT: u64 = 0x0002_0000;
/// `kCGEventFlagMaskAlternate` (Option).
pub const FLAG_OPTION: u64 = 0x0008_0000;

/// `kCGEventFlagMaskControl`.
pub const FLAG_CONTROL: u64 = 0x0004_0000;
/// `kCGEventFlagMaskCommand`.
pub const FLAG_COMMAND: u64 = 0x0010_0000;

/// Normal step: 16 notches, like the system HUD.
pub const COARSE_STEP: f32 = 1.0 / 16.0;
/// Shift+Option step: quarter notches.
pub const FINE_STEP: f32 = 1.0 / 64.0;

/// One aux-button event decoded from `NSEvent.data1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuxKey {
    /// `NX_KEYTYPE_*` code.
    pub code: u32,
    /// Key-down (`true`) or key-up (`false`).
    pub down: bool,
    /// Auto-repeat of a held key.
    pub repeat: bool,
}

/// Decodes `data1` of an `NX_SYSDEFINED` / subtype 8 event.
///
/// Layout: bits 16..32 = key code, bits 8..16 = key state (`0x0A` down, `0x0B` up),
/// bit 0 = repeat.
pub fn decode_aux(data1: i64) -> AuxKey {
    let d = data1 as u64;
    let code = ((d >> 16) & 0xFFFF) as u32;
    let flags = d & 0xFFFF;
    let state = (flags >> 8) & 0xFF;
    AuxKey {
        code,
        down: state == 0x0A,
        repeat: flags & 0x1 != 0,
    }
}

/// The HUD keys this crate handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudKey {
    VolumeUp,
    VolumeDown,
    Mute,
    BrightnessUp,
    BrightnessDown,
    IlluminationUp,
    IlluminationDown,
}

impl HudKey {
    pub const ALL: [HudKey; 7] = [
        HudKey::VolumeUp,
        HudKey::VolumeDown,
        HudKey::Mute,
        HudKey::BrightnessUp,
        HudKey::BrightnessDown,
        HudKey::IlluminationUp,
        HudKey::IlluminationDown,
    ];

    pub fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            NX_KEYTYPE_SOUND_UP => HudKey::VolumeUp,
            NX_KEYTYPE_SOUND_DOWN => HudKey::VolumeDown,
            NX_KEYTYPE_MUTE => HudKey::Mute,
            NX_KEYTYPE_BRIGHTNESS_UP => HudKey::BrightnessUp,
            NX_KEYTYPE_BRIGHTNESS_DOWN => HudKey::BrightnessDown,
            NX_KEYTYPE_ILLUMINATION_UP => HudKey::IlluminationUp,
            NX_KEYTYPE_ILLUMINATION_DOWN => HudKey::IlluminationDown,
            _ => return None,
        })
    }

    pub fn kind(self) -> dyn_core::HudKind {
        use dyn_core::HudKind::*;
        match self {
            HudKey::VolumeUp | HudKey::VolumeDown | HudKey::Mute => Volume,
            HudKey::BrightnessUp | HudKey::BrightnessDown => Brightness,
            HudKey::IlluminationUp | HudKey::IlluminationDown => KeyboardBacklight,
        }
    }

    /// `Some(true)` = increase, `Some(false)` = decrease, `None` = toggle (mute).
    pub fn direction(self) -> Option<bool> {
        match self {
            HudKey::VolumeUp | HudKey::BrightnessUp | HudKey::IlluminationUp => Some(true),
            HudKey::VolumeDown | HudKey::BrightnessDown | HudKey::IlluminationDown => Some(false),
            HudKey::Mute => None,
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// The key stepping the other way (mute: itself).
    pub fn reverse(self) -> HudKey {
        match self {
            HudKey::VolumeUp => HudKey::VolumeDown,
            HudKey::VolumeDown => HudKey::VolumeUp,
            HudKey::BrightnessUp => HudKey::BrightnessDown,
            HudKey::BrightnessDown => HudKey::BrightnessUp,
            HudKey::IlluminationUp => HudKey::IlluminationDown,
            HudKey::IlluminationDown => HudKey::IlluminationUp,
            HudKey::Mute => HudKey::Mute,
        }
    }
}

/// Shift+Option held → fine step.
pub fn is_fine(flags: u64) -> bool {
    flags & (FLAG_SHIFT | FLAG_OPTION) == (FLAG_SHIFT | FLAG_OPTION)
}

/// Modifier combos that mean something else to macOS (Option alone opens the
/// matching System Settings pane; Command / Control combos belong to other
/// shortcuts). Those presses are always passed through untouched.
pub fn is_system_combo(flags: u64) -> bool {
    flags & (FLAG_COMMAND | FLAG_CONTROL) != 0
        || (flags & FLAG_OPTION != 0 && flags & FLAG_SHIFT == 0)
}

/// Caps Lock state in a set of event flags.
pub fn caps_lock_on(flags: u64) -> bool {
    flags & FLAG_CAPS_LOCK != 0
}

/// Tracks Caps Lock across `flagsChanged` events. `last` holds the previous
/// state (seeded from the current flags when the tap starts); returns the HUD
/// to show when the state flipped. Other modifier changes return `None`.
pub fn caps_lock_transition(last: &mut Option<bool>, flags: u64) -> Option<dyn_core::HudState> {
    let on = caps_lock_on(flags);
    let prev = last.replace(on);
    (prev.is_some() && prev != Some(on)).then_some(dyn_core::HudState {
        kind: dyn_core::HudKind::CapsLock,
        level: if on { 1.0 } else { 0.0 },
        muted: false,
    })
}

pub fn step_size(fine: bool) -> f32 {
    if fine {
        FINE_STEP
    } else {
        COARSE_STEP
    }
}

/// Moves `current` to the next grid point (multiples of `step`) strictly above
/// (`up`) or below it, clamped to `0.0..=1.0`. Off-grid values snap to the
/// neighbouring grid point, so 0.55 → up 0.5625 / down 0.5 with a 1/16 step.
pub fn step_level(current: f32, up: bool, step: f32) -> f32 {
    const EPS: f32 = 1e-3;
    let cur = if current.is_finite() { current.clamp(0.0, 1.0) } else { 0.0 };
    let pos = cur / step;
    let n = if up {
        (pos + EPS).floor() + 1.0
    } else {
        (pos - EPS).ceil() - 1.0
    };
    (n * step).clamp(0.0, 1.0)
}

/// First macOS whose volume / brightness OSD is the segmented bar under the
/// menu-bar icon (MacRumors 2026-09-21: shown only for keyboard changes).
pub const MENU_BAR_OSD: (u32, u32) = (27, 2);

/// The self-check after a swallowed key we performed (macOS 27.2+, see
/// `tap::run_worker`): we set `set` stepping `up` by `step`; `read` is the
/// level a moment later. `Some(true)`: it moved on by about one more step the
/// same way, so the system handled the key as well (the swallow did not
/// reach it: two HUDs, a double step). `Some(false)`: it stayed. `None`: no
/// verdict (at an end, where a second step can't show).
pub fn double_stepped(set: f32, read: f32, up: bool, step: f32) -> Option<bool> {
    let at_end = if up { set >= 1.0 - 1e-3 } else { set <= 1e-3 };
    if at_end {
        return None;
    }
    let moved = if up { read - set } else { set - read };
    Some(moved >= step * 0.5)
}

/// What the self-check knows about one HUD kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Verdict {
    /// Not checked yet (or no verdict so far).
    #[default]
    Unchecked,
    /// The swallow holds: only our HUD shows.
    Ours,
    /// The system acts on the key too: leave the key to it (one HUD, its own).
    System,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_step_is_one_more_step_the_same_way() {
        let s = COARSE_STEP;
        assert_eq!(double_stepped(0.5, 0.5, true, s), Some(false), "held: ours alone");
        assert_eq!(double_stepped(0.5, 0.5 + s, true, s), Some(true), "the system stepped too");
        assert_eq!(double_stepped(0.5, 0.5 - s, false, s), Some(true));
        assert_eq!(double_stepped(0.5, 0.5 + s, false, s), Some(false), "the other way: not a double step");
        assert_eq!(double_stepped(0.5, 0.505, true, s), Some(false), "quantisation noise");
        assert_eq!(double_stepped(1.0, 1.0, true, s), None, "at the top a second step can't show");
        assert_eq!(double_stepped(0.0, 0.0, false, s), None);
        assert_eq!(double_stepped(0.25, 0.25 + FINE_STEP, true, FINE_STEP), Some(true));
    }

    fn data1(code: u32, state: u32, repeat: bool) -> i64 {
        ((code << 16) | (state << 8) | repeat as u32) as i64
    }

    #[test]
    fn decodes_down_up_repeat() {
        assert_eq!(
            decode_aux(data1(NX_KEYTYPE_SOUND_UP, 0x0A, false)),
            AuxKey { code: 0, down: true, repeat: false }
        );
        assert_eq!(
            decode_aux(data1(NX_KEYTYPE_MUTE, 0x0B, false)),
            AuxKey { code: 7, down: false, repeat: false }
        );
        assert_eq!(
            decode_aux(data1(NX_KEYTYPE_ILLUMINATION_DOWN, 0x0A, true)),
            AuxKey { code: 22, down: true, repeat: true }
        );
    }

    #[test]
    fn decode_ignores_high_bits() {
        let d = data1(NX_KEYTYPE_BRIGHTNESS_DOWN, 0x0A, false) | (0x7F << 40);
        assert_eq!(decode_aux(d).code, 3);
        assert!(decode_aux(d).down);
    }

    #[test]
    fn key_mapping() {
        assert_eq!(HudKey::from_code(0), Some(HudKey::VolumeUp));
        assert_eq!(HudKey::from_code(1), Some(HudKey::VolumeDown));
        assert_eq!(HudKey::from_code(2), Some(HudKey::BrightnessUp));
        assert_eq!(HudKey::from_code(3), Some(HudKey::BrightnessDown));
        assert_eq!(HudKey::from_code(7), Some(HudKey::Mute));
        assert_eq!(HudKey::from_code(21), Some(HudKey::IlluminationUp));
        assert_eq!(HudKey::from_code(22), Some(HudKey::IlluminationDown));
        assert_eq!(HudKey::from_code(16), None); // play/pause
        for (i, k) in HudKey::ALL.iter().enumerate() {
            assert_eq!(k.index(), i);
        }
        assert_eq!(HudKey::Mute.kind(), dyn_core::HudKind::Volume);
        assert_eq!(HudKey::IlluminationUp.kind(), dyn_core::HudKind::KeyboardBacklight);
    }

    #[test]
    fn fine_needs_shift_and_option() {
        assert!(is_fine(FLAG_SHIFT | FLAG_OPTION));
        assert!(is_fine(FLAG_SHIFT | FLAG_OPTION | 0x100));
        assert!(!is_fine(FLAG_SHIFT));
        assert!(!is_fine(FLAG_OPTION));
        assert!(!is_system_combo(0));
        assert!(!is_system_combo(FLAG_SHIFT | FLAG_OPTION));
        assert!(!is_system_combo(FLAG_SHIFT));
        assert!(is_system_combo(FLAG_OPTION));
        assert!(is_system_combo(FLAG_COMMAND));
        assert!(is_system_combo(FLAG_CONTROL | FLAG_SHIFT));
        assert_eq!(step_size(true), 1.0 / 64.0);
        assert_eq!(step_size(false), 1.0 / 16.0);
    }

    #[test]
    fn caps_lock_emits_only_on_flip() {
        let mut last = Some(false);
        // Shift pressed: flagsChanged, but Caps Lock unchanged.
        assert_eq!(caps_lock_transition(&mut last, FLAG_SHIFT), None);
        let on = caps_lock_transition(&mut last, FLAG_CAPS_LOCK).unwrap();
        assert_eq!(on.kind, dyn_core::HudKind::CapsLock);
        assert_eq!(on.level, 1.0);
        // Shift while Caps Lock stays on.
        assert_eq!(caps_lock_transition(&mut last, FLAG_CAPS_LOCK | FLAG_SHIFT), None);
        let off = caps_lock_transition(&mut last, 0).unwrap();
        assert_eq!(off.level, 0.0);
        assert_eq!(last, Some(false));
    }

    #[test]
    fn caps_lock_first_observation_is_a_baseline() {
        let mut last = None;
        assert_eq!(caps_lock_transition(&mut last, FLAG_CAPS_LOCK), None);
        assert_eq!(last, Some(true));
    }

    #[test]
    fn steps_on_grid() {
        assert_eq!(step_level(0.5, true, COARSE_STEP), 0.5625);
        assert_eq!(step_level(0.5, false, COARSE_STEP), 0.4375);
        assert_eq!(step_level(0.5, true, FINE_STEP), 0.515625);
    }

    #[test]
    fn steps_snap_off_grid() {
        assert_eq!(step_level(0.55, true, COARSE_STEP), 0.5625);
        assert_eq!(step_level(0.55, false, COARSE_STEP), 0.5);
        // float noise around a grid point counts as on the grid
        assert_eq!(step_level(0.562_499, true, COARSE_STEP), 0.625);
        assert_eq!(step_level(0.562_501, false, COARSE_STEP), 0.5);
    }

    #[test]
    fn steps_clamp() {
        assert_eq!(step_level(1.0, true, COARSE_STEP), 1.0);
        assert_eq!(step_level(0.0, false, COARSE_STEP), 0.0);
        assert_eq!(step_level(0.99, true, COARSE_STEP), 1.0);
        assert_eq!(step_level(0.01, false, COARSE_STEP), 0.0);
        assert_eq!(step_level(1.7, false, COARSE_STEP), 0.9375);
        assert_eq!(step_level(-1.0, true, COARSE_STEP), 0.0625);
        assert_eq!(step_level(f32::NAN, true, COARSE_STEP), 0.0625);
    }
}
