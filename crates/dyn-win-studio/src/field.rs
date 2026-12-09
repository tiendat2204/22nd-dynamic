//! Pure parts of the Studio's text fields: the shortcut field (a pressed
//! combination or typed text → `island.hotkey`, checked with the shared
//! hotkey parser) and the city field.

use dyn_core::hotkey::{Hotkey, HotkeyError};

/// Modifier keys held with a key press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// The parser's name of a virtual key (`"I"`, `"F5"`, `"Space"`), or `None`
/// for a modifier or a key a shortcut can't use.
pub fn vk_name(vk: u16) -> Option<String> {
    let named = match vk {
        0x41..=0x5A | 0x30..=0x39 => return Some((vk as u8 as char).to_string()),
        0x70..=0x83 => return Some(format!("F{}", vk - 0x6F)),
        0x20 => "Space",
        0x0D => "Enter",
        0x08 => "Backspace",
        0x2E => "Delete",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => return None,
    };
    Some(named.to_string())
}

/// The text of a combination pressed in the shortcut field ("Alt+Win+I"),
/// or `None` when it is no shortcut yet: a modifier alone, or a plain key
/// typed without Ctrl / Alt / Win (that is typing, F-keys excepted).
pub fn captured(held: Held, vk: u16) -> Option<String> {
    let key = vk_name(vk)?;
    let f_key = (0x70..=0x83).contains(&vk);
    if !(held.ctrl || held.alt || held.win || f_key) {
        return None;
    }
    let mut parts: Vec<&str> = [(held.ctrl, "Ctrl"), (held.alt, "Alt"), (held.shift, "Shift"), (held.win, "Win")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| *n)
        .collect();
    parts.push(&key);
    Some(parts.join("+"))
}

/// Check the shortcut field's text: the stored form ("Alt+Win+I", Windows
/// order and names) or the i18n key of what is wrong. Empty text turns the
/// shortcut off (`Ok("")`).
pub fn check_hotkey(text: &str) -> Result<String, &'static str> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    match Hotkey::parse(text) {
        Ok(hk) => Ok(hk.label_windows()),
        Err(HotkeyError::NoModifier) => Err("island.hotkey.error.modifier"),
        Err(HotkeyError::NoKey | HotkeyError::Empty) => Err("island.hotkey.error.key"),
        Err(HotkeyError::TwoKeys) => Err("island.hotkey.error.two"),
        Err(HotkeyError::UnknownToken(_)) => Err("island.hotkey.error.unknown"),
    }
}

/// The city as stored: trimmed, at most `max` characters.
pub fn clean_city(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect::<String>().trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALT_WIN: Held = Held { ctrl: false, alt: true, shift: false, win: true };

    #[test]
    fn pressed_combinations_read_in_windows_order() {
        assert_eq!(captured(ALT_WIN, 0x49).as_deref(), Some("Alt+Win+I"));
        let all = Held { ctrl: true, alt: true, shift: true, win: true };
        assert_eq!(captured(all, 0x20).as_deref(), Some("Ctrl+Alt+Shift+Win+Space"));
        assert_eq!(captured(Held { ctrl: true, ..Held::default() }, 0x35).as_deref(), Some("Ctrl+5"));
        assert_eq!(captured(Held::default(), 0x74).as_deref(), Some("F5"), "a function key alone");
    }

    #[test]
    fn modifiers_alone_and_plain_typing_are_no_shortcut() {
        for vk in [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA4] {
            assert_eq!(captured(ALT_WIN, vk), None, "modifier vk {vk:#x}");
        }
        assert_eq!(captured(Held::default(), 0x49), None, "typing I");
        assert_eq!(captured(Held { shift: true, ..Held::default() }, 0x49), None, "typing a capital I");
    }

    #[test]
    fn every_captured_text_parses_back() {
        for vk in (0x08..=0xDE).filter(|vk| vk_name(*vk).is_some()) {
            let text = captured(ALT_WIN, vk).unwrap();
            let hk = Hotkey::parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(hk.vk(), vk, "{text}");
            assert_eq!(check_hotkey(&text), Ok(hk.label_windows()));
        }
    }

    #[test]
    fn typed_text_is_checked_and_normalised() {
        assert_eq!(check_hotkey("alt + win + i"), Ok("Alt+Win+I".into()));
        assert_eq!(check_hotkey("⌥⌘I"), Ok("Alt+Win+I".into()));
        assert_eq!(check_hotkey("   "), Ok(String::new()), "empty: off");
        assert_eq!(check_hotkey("I"), Err("island.hotkey.error.modifier"));
        assert_eq!(check_hotkey("Ctrl+Alt"), Err("island.hotkey.error.key"));
        assert_eq!(check_hotkey("Ctrl+A+B"), Err("island.hotkey.error.two"));
        assert_eq!(check_hotkey("Ctrl+Banana"), Err("island.hotkey.error.unknown"));
        for key in ["island.hotkey.error.modifier", "island.hotkey.error.key", "island.hotkey.error.two", "island.hotkey.error.unknown"] {
            assert!(dyn_settings::i18n::has_key(key), "{key}");
        }
    }

    #[test]
    fn city_is_trimmed_and_capped() {
        assert_eq!(clean_city("  Hanoi  ", 100), "Hanoi");
        assert_eq!(clean_city("Ho Chi Minh City", 7), "Ho Chi");
        assert_eq!(clean_city("", 100), "");
    }
}
