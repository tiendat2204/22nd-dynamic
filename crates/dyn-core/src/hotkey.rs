//! The global hotkey (`island.hotkey`): its text form, parsed into modifiers + one key, and the
//! platform key codes (Windows virtual keys, macOS Carbon key codes).
//!
//! Accepted text: tokens joined by `+` (`"Alt+Win+I"`, `"ctrl + shift + space"`,
//! `"Option+Command+I"`) or macOS glyphs (`"⌥⌘I"`, `"⌃⇧F5"`), case-insensitive. At least one
//! of Ctrl / Alt / Win-Command is needed unless the key is a function key, so a hotkey never
//! swallows plain typing.

use std::fmt;

/// What a hotkey does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Open / close the island.
    ToggleIsland,
}

/// The default on Windows.
pub const DEFAULT_WINDOWS: &str = "Alt+Win+I";
/// The default on macOS.
pub const DEFAULT_MAC: &str = "Option+Command+I";

/// This platform's default hotkey text.
pub fn default_text() -> &'static str {
    if cfg!(target_os = "macos") {
        DEFAULT_MAC
    } else {
        DEFAULT_WINDOWS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Windows key / Command.
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// `b'A'..=b'Z'`.
    Letter(u8),
    /// `0..=9`.
    Digit(u8),
    /// `1..=20`.
    F(u8),
    Space,
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    Comma,
    Period,
    Slash,
    Semicolon,
    Quote,
    LeftBracket,
    RightBracket,
    Backslash,
    Minus,
    Equal,
    Grave,
}

/// Named keys: (accepted names, display name).
const NAMED: &[(&[&str], Key, &str)] = &[
    (&["space"], Key::Space, "Space"),
    (&["enter", "return", "↩"], Key::Enter, "Enter"),
    (&["tab", "⇥"], Key::Tab, "Tab"),
    (&["esc", "escape", "⎋"], Key::Escape, "Esc"),
    (&["backspace", "⌫"], Key::Backspace, "Backspace"),
    (&["delete", "del", "⌦"], Key::Delete, "Delete"),
    (&["home"], Key::Home, "Home"),
    (&["end"], Key::End, "End"),
    (&["pageup", "pgup"], Key::PageUp, "PageUp"),
    (&["pagedown", "pgdn"], Key::PageDown, "PageDown"),
    (&["up", "↑"], Key::Up, "Up"),
    (&["down", "↓"], Key::Down, "Down"),
    (&["left", "←"], Key::Left, "Left"),
    (&["right", "→"], Key::Right, "Right"),
    (&[",", "comma"], Key::Comma, ","),
    (&[".", "period"], Key::Period, "."),
    (&["/", "slash"], Key::Slash, "/"),
    (&[";", "semicolon"], Key::Semicolon, ";"),
    (&["'", "quote"], Key::Quote, "'"),
    (&["[", "leftbracket"], Key::LeftBracket, "["),
    (&["]", "rightbracket"], Key::RightBracket, "]"),
    (&["\\", "backslash"], Key::Backslash, "\\"),
    (&["-", "minus"], Key::Minus, "-"),
    (&["=", "equal", "plus"], Key::Equal, "="),
    (&["`", "grave", "backquote"], Key::Grave, "`"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub mods: Mods,
    pub key: Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    Empty,
    UnknownToken(String),
    NoKey,
    TwoKeys,
    /// Needs Ctrl, Alt or Win / Command (function keys excepted).
    NoModifier,
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty hotkey"),
            Self::UnknownToken(t) => write!(f, "unknown key {t:?}"),
            Self::NoKey => write!(f, "no key, only modifiers"),
            Self::TwoKeys => write!(f, "more than one key"),
            Self::NoModifier => write!(f, "needs Ctrl, Alt or Win/Command"),
        }
    }
}

impl std::error::Error for HotkeyError {}

fn key_of(token: &str) -> Option<Key> {
    let lower = token.to_lowercase();
    if let Some((_, k, _)) = NAMED.iter().find(|(names, ..)| names.contains(&lower.as_str())) {
        return Some(*k);
    }
    let mut chars = token.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        if c.is_ascii_alphabetic() {
            return Some(Key::Letter(c.to_ascii_uppercase() as u8));
        }
        if let Some(d) = c.to_digit(10) {
            return Some(Key::Digit(d as u8));
        }
    }
    let n = lower.strip_prefix('f')?.parse::<u8>().ok()?;
    (1..=20).contains(&n).then_some(Key::F(n))
}

impl Hotkey {
    pub fn parse(text: &str) -> Result<Hotkey, HotkeyError> {
        // macOS glyphs stand alone: "⌥⌘I" → "⌥+⌘+I".
        let mut spaced = String::new();
        for c in text.chars() {
            if matches!(c, '⌃' | '⌥' | '⇧' | '⌘') {
                spaced.push('+');
                spaced.push(c);
                spaced.push('+');
            } else {
                spaced.push(c);
            }
        }
        let tokens: Vec<&str> = spaced.split('+').map(str::trim).filter(|t| !t.is_empty()).collect();
        if tokens.is_empty() {
            return Err(HotkeyError::Empty);
        }
        let mut mods = Mods::default();
        let mut key = None;
        for t in tokens {
            match t.to_lowercase().as_str() {
                "ctrl" | "control" | "ctl" | "⌃" => mods.ctrl = true,
                "alt" | "option" | "opt" | "⌥" => mods.alt = true,
                "shift" | "⇧" => mods.shift = true,
                "win" | "windows" | "super" | "meta" | "cmd" | "command" | "⌘" => mods.meta = true,
                _ => {
                    let k = key_of(t).ok_or_else(|| HotkeyError::UnknownToken(t.to_string()))?;
                    if key.replace(k).is_some() {
                        return Err(HotkeyError::TwoKeys);
                    }
                }
            }
        }
        let key = key.ok_or(HotkeyError::NoKey)?;
        if !(mods.ctrl || mods.alt || mods.meta) && !matches!(key, Key::F(_)) {
            return Err(HotkeyError::NoModifier);
        }
        Ok(Hotkey { mods, key })
    }

    fn key_name(&self) -> String {
        match self.key {
            Key::Letter(c) => (c as char).to_string(),
            Key::Digit(d) => d.to_string(),
            Key::F(n) => format!("F{n}"),
            k => NAMED.iter().find(|(_, nk, _)| *nk == k).map(|(.., name)| name.to_string()).unwrap_or_default(),
        }
    }

    /// `"Ctrl+Alt+Shift+Win+I"` (Windows order).
    pub fn label_windows(&self) -> String {
        let m = self.mods;
        let mut parts: Vec<String> = [(m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift"), (m.meta, "Win")]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, n)| n.to_string())
            .collect();
        parts.push(self.key_name());
        parts.join("+")
    }

    /// `"⌃⌥⇧⌘I"` (macOS order).
    pub fn label_mac(&self) -> String {
        let m = self.mods;
        let mut s: String = [(m.ctrl, '⌃'), (m.alt, '⌥'), (m.shift, '⇧'), (m.meta, '⌘')]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, c)| *c)
            .collect();
        s.push_str(&self.key_name());
        s
    }

    /// This platform's label.
    pub fn label(&self) -> String {
        if cfg!(target_os = "macos") {
            self.label_mac()
        } else {
            self.label_windows()
        }
    }

    /// `RegisterHotKey` modifiers (`MOD_ALT` 1, `MOD_CONTROL` 2, `MOD_SHIFT` 4, `MOD_WIN` 8),
    /// without `MOD_NOREPEAT`.
    pub fn win_modifiers(&self) -> u32 {
        let m = self.mods;
        (m.alt as u32) | (m.ctrl as u32) << 1 | (m.shift as u32) << 2 | (m.meta as u32) << 3
    }

    /// Windows virtual-key code.
    pub fn vk(&self) -> u16 {
        match self.key {
            Key::Letter(c) => c as u16,
            Key::Digit(d) => 0x30 + d as u16,
            Key::F(n) => 0x70 + (n as u16 - 1),
            Key::Space => 0x20,
            Key::Enter => 0x0D,
            Key::Tab => 0x09,
            Key::Escape => 0x1B,
            Key::Backspace => 0x08,
            Key::Delete => 0x2E,
            Key::Home => 0x24,
            Key::End => 0x23,
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
            Key::Left => 0x25,
            Key::Up => 0x26,
            Key::Right => 0x27,
            Key::Down => 0x28,
            Key::Semicolon => 0xBA,
            Key::Equal => 0xBB,
            Key::Comma => 0xBC,
            Key::Minus => 0xBD,
            Key::Period => 0xBE,
            Key::Slash => 0xBF,
            Key::Grave => 0xC0,
            Key::LeftBracket => 0xDB,
            Key::Backslash => 0xDC,
            Key::RightBracket => 0xDD,
            Key::Quote => 0xDE,
        }
    }

    /// Carbon `RegisterEventHotKey` modifiers (`cmdKey` 256, `shiftKey` 512, `optionKey` 2048,
    /// `controlKey` 4096).
    pub fn mac_modifiers(&self) -> u32 {
        let m = self.mods;
        (m.meta as u32) << 8 | (m.shift as u32) << 9 | (m.alt as u32) << 11 | (m.ctrl as u32) << 12
    }

    /// macOS virtual key code (`kVK_*`, ANSI layout positions).
    pub fn mac_keycode(&self) -> u16 {
        const LETTERS: [u16; 26] = [
            0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, // A..M
            0x2D, 0x1F, 0x23, 0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06, // N..Z
        ];
        const DIGITS: [u16; 10] = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
        const FKEYS: [u16; 20] = [
            0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F,
            0x50, 0x5A,
        ];
        match self.key {
            Key::Letter(c) => LETTERS[(c - b'A') as usize],
            Key::Digit(d) => DIGITS[d as usize],
            Key::F(n) => FKEYS[(n - 1) as usize],
            Key::Space => 0x31,
            Key::Enter => 0x24,
            Key::Tab => 0x30,
            Key::Escape => 0x35,
            Key::Backspace => 0x33,
            Key::Delete => 0x75,
            Key::Home => 0x73,
            Key::End => 0x77,
            Key::PageUp => 0x74,
            Key::PageDown => 0x79,
            Key::Left => 0x7B,
            Key::Right => 0x7C,
            Key::Down => 0x7D,
            Key::Up => 0x7E,
            Key::Comma => 0x2B,
            Key::Period => 0x2F,
            Key::Slash => 0x2C,
            Key::Semicolon => 0x29,
            Key::Quote => 0x27,
            Key::LeftBracket => 0x21,
            Key::RightBracket => 0x1E,
            Key::Backslash => 0x2A,
            Key::Minus => 0x1B,
            Key::Equal => 0x18,
            Key::Grave => 0x32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(s: &str) -> Hotkey {
        Hotkey::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn defaults_parse_to_the_same_combo() {
        let w = hk(DEFAULT_WINDOWS);
        let m = hk(DEFAULT_MAC);
        assert_eq!(w, m);
        assert_eq!(w, Hotkey { mods: Mods { alt: true, meta: true, ..Default::default() }, key: Key::Letter(b'I') });
        assert_eq!(w.label_windows(), "Alt+Win+I");
        assert_eq!(w.label_mac(), "⌥⌘I");
        assert_eq!(hk(default_text()), w);
    }

    #[test]
    fn spellings_and_glyphs() {
        assert_eq!(hk("⌥⌘I"), hk("alt+win+i"));
        assert_eq!(hk(" ctrl + shift + space "), hk("Control+Shift+Space"));
        assert_eq!(hk("⌃⇧F5").key, Key::F(5));
        assert_eq!(hk("Cmd+Opt+Esc").key, Key::Escape);
        assert_eq!(hk("Ctrl+Alt+7").key, Key::Digit(7));
        assert_eq!(hk("Super+,").key, Key::Comma);
        assert_eq!(hk("F12").mods, Mods::default(), "a function key may stand alone");
        assert_eq!(hk("Ctrl+Alt+I").label_windows(), "Ctrl+Alt+I");
        assert_eq!(hk("shift+ctrl+alt+win+pageup").label_windows(), "Ctrl+Alt+Shift+Win+PageUp");
        assert_eq!(hk("Ctrl+Shift+Space").label_mac(), "⌃⇧Space");
    }

    #[test]
    fn errors() {
        assert_eq!(Hotkey::parse(""), Err(HotkeyError::Empty));
        assert_eq!(Hotkey::parse(" + "), Err(HotkeyError::Empty));
        assert_eq!(Hotkey::parse("Ctrl+Alt"), Err(HotkeyError::NoKey));
        assert_eq!(Hotkey::parse("Ctrl+A+B"), Err(HotkeyError::TwoKeys));
        assert_eq!(Hotkey::parse("A"), Err(HotkeyError::NoModifier));
        assert_eq!(Hotkey::parse("Shift+A"), Err(HotkeyError::NoModifier));
        assert_eq!(Hotkey::parse("Ctrl+Hyper"), Err(HotkeyError::UnknownToken("Hyper".into())));
        assert_eq!(Hotkey::parse("Ctrl+F21"), Err(HotkeyError::UnknownToken("F21".into())));
    }

    #[test]
    fn windows_codes() {
        let h = hk("Alt+Win+I");
        assert_eq!((h.win_modifiers(), h.vk()), (1 | 8, 0x49));
        let h = hk("Ctrl+Shift+F1");
        assert_eq!((h.win_modifiers(), h.vk()), (2 | 4, 0x70));
        assert_eq!(hk("Ctrl+Alt+0").vk(), 0x30);
        assert_eq!(hk("Ctrl+Alt+Space").vk(), 0x20);
        assert_eq!(hk("Ctrl+Alt+/").vk(), 0xBF);
    }

    #[test]
    fn mac_codes() {
        let h = hk("⌥⌘I");
        assert_eq!((h.mac_modifiers(), h.mac_keycode()), (2048 | 256, 0x22));
        let h = hk("⌃⇧Space");
        assert_eq!((h.mac_modifiers(), h.mac_keycode()), (4096 | 512, 0x31));
        assert_eq!(hk("Cmd+A").mac_keycode(), 0x00);
        assert_eq!(hk("Cmd+Z").mac_keycode(), 0x06);
        assert_eq!(hk("Cmd+0").mac_keycode(), 0x1D);
        assert_eq!(hk("Cmd+9").mac_keycode(), 0x19);
        assert_eq!(hk("F1").mac_keycode(), 0x7A);
        assert_eq!(hk("F12").mac_keycode(), 0x6F);
    }
}
