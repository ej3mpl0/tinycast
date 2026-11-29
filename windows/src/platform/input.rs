//! Keyboard: parsing shortcuts like "Ctrl+Alt+Left", and synthesizing key presses (paste, media
//! keys, Win+D) with `SendInput`.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY,
};

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub mods: u32,
    pub vk: u16,
}

const NAMED_KEYS: &[(&str, u16)] = &[
    ("space", 0x20),
    ("enter", 0x0D),
    ("return", 0x0D),
    ("tab", 0x09),
    ("escape", 0x1B),
    ("esc", 0x1B),
    ("backspace", 0x08),
    ("delete", 0x2E),
    ("del", 0x2E),
    ("insert", 0x2D),
    ("home", 0x24),
    ("end", 0x23),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("-", 0xBD),
    ("minus", 0xBD),
    ("=", 0xBB),
    ("plus", 0xBB),
    ("equal", 0xBB),
    (",", 0xBC),
    ("comma", 0xBC),
    (".", 0xBE),
    ("period", 0xBE),
    ("/", 0xBF),
    ("slash", 0xBF),
    (";", 0xBA),
    ("semicolon", 0xBA),
    ("'", 0xDE),
    ("quote", 0xDE),
    ("[", 0xDB),
    ("]", 0xDD),
    ("\\", 0xDC),
    ("backslash", 0xDC),
    ("`", 0xC0),
    ("backquote", 0xC0),
    ("printscreen", 0x2C),
    ("pause", 0x13),
];

impl Shortcut {
    pub fn parse(text: &str) -> Option<Self> {
        let mut mods = 0;
        let mut vk = None;
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        for (i, part) in parts.iter().enumerate() {
            // "Ctrl++" splits into an empty trailing part: that is the plus key.
            let part = if part.is_empty() && i == parts.len() - 1 { "=" } else { part };
            let lower = part.to_ascii_lowercase();
            match lower.as_str() {
                "ctrl" | "control" => mods |= MOD_CONTROL,
                "alt" | "option" => mods |= MOD_ALT,
                "shift" => mods |= MOD_SHIFT,
                "win" | "windows" | "super" | "meta" | "cmd" => mods |= MOD_WIN,
                "" => {}
                key => {
                    if vk.is_some() {
                        return None;
                    }
                    vk = Some(key_code(key)?);
                }
            }
        }
        Some(Self { mods, vk: vk? })
    }

    pub fn label(&self) -> String {
        self.parts().join("+")
    }

    /// Keycap labels, modifiers first: ["Ctrl", "Alt", "←"].
    pub fn parts(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.mods & MOD_CONTROL != 0 {
            out.push("Ctrl".to_string());
        }
        if self.mods & MOD_ALT != 0 {
            out.push("Alt".to_string());
        }
        if self.mods & MOD_SHIFT != 0 {
            out.push("Shift".to_string());
        }
        if self.mods & MOD_WIN != 0 {
            out.push("Win".to_string());
        }
        out.push(key_name(self.vk));
        out
    }
}

fn key_code(key: &str) -> Option<u16> {
    if let Some(&(_, vk)) = NAMED_KEYS.iter().find(|(n, _)| *n == key) {
        return Some(vk);
    }
    let chars: Vec<char> = key.chars().collect();
    if chars.len() == 1 {
        let c = chars[0].to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Some(c as u16);
        }
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    if let Some(n) = key.strip_prefix("numpad").and_then(|n| n.parse::<u16>().ok()) {
        if n <= 9 {
            return Some(0x60 + n);
        }
    }
    None
}

fn key_name(vk: u16) -> String {
    match vk {
        0x20 => "Space".into(),
        0x0D => "Enter".into(),
        0x09 => "Tab".into(),
        0x1B => "Esc".into(),
        0x08 => "Backspace".into(),
        0x2E => "Delete".into(),
        0x2D => "Insert".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xBA => ";".into(),
        0xDE => "'".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0xDC => "\\".into(),
        0xC0 => "`".into(),
        _ => format!("0x{vk:02X}"),
    }
}

// ---- Synthesis ----------------------------------------------------------------------------

const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
const MODIFIER_KEYS: &[u16] = &[0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, VK_LWIN, VK_RWIN];

fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0xA3 | 0xA5 | 0xAD..=0xB3)
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, ..Default::default() } },
    }
}

fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Lifts any modifier the user still holds (the tail of a hotkey chord), so a synthetic Ctrl+V
/// is not read as Ctrl+Shift+V or Win+V.
pub fn release_modifiers() {
    let held: Vec<INPUT> = MODIFIER_KEYS
        .iter()
        .filter(|&&vk| unsafe { GetAsyncKeyState(vk as i32) } < 0)
        .map(|&vk| key(vk, true))
        .collect();
    if !held.is_empty() {
        send(&held);
    }
}

/// Presses `mods` + `vk` and releases everything in reverse.
pub fn chord(mods: &[u16], vk: u16) {
    let mut inputs: Vec<INPUT> = mods.iter().map(|&m| key(m, false)).collect();
    inputs.push(key(vk, false));
    inputs.push(key(vk, true));
    inputs.extend(mods.iter().rev().map(|&m| key(m, true)));
    send(&inputs);
}

pub fn paste() {
    release_modifiers();
    chord(&[VK_CONTROL], b'V' as u16);
}

pub fn tap(vk: u16) {
    send(&[key(vk, false), key(vk, true)]);
}

pub fn backspaces(count: usize) {
    let mut inputs = Vec::with_capacity(count * 2);
    for _ in 0..count {
        inputs.push(key(0x08, false));
        inputs.push(key(0x08, true));
    }
    send(&inputs);
}

/// Types text as Unicode key events (no clipboard involved).
pub fn type_text(text: &str) {
    let mut inputs = Vec::new();
    for unit in text.encode_utf16() {
        for up in [false, true] {
            let mut flags = KEYEVENTF_UNICODE;
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: unit, dwFlags: flags, ..Default::default() } },
            });
        }
    }
    send(&inputs);
}

pub fn win_chord(vk: u16) {
    release_modifiers();
    chord(&[VK_LWIN], vk);
}

pub fn ctrl_win_chord(vk: u16) {
    release_modifiers();
    chord(&[VK_CONTROL, VK_LWIN], vk);
}

pub const VK_VOLUME_MUTE: u16 = 0xAD;
pub const VK_VOLUME_DOWN: u16 = 0xAE;
pub const VK_VOLUME_UP: u16 = 0xAF;
pub const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
pub const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
pub const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;

#[allow(dead_code)]
pub fn is_shift_held() -> bool {
    unsafe { GetAsyncKeyState(VK_SHIFT as i32) < 0 }
}

#[allow(dead_code)]
pub fn is_alt_held() -> bool {
    unsafe { GetAsyncKeyState(VK_MENU as i32) < 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        let s = Shortcut::parse("Alt+Space").unwrap();
        assert_eq!((s.mods, s.vk), (MOD_ALT, 0x20));
        let s = Shortcut::parse("ctrl + alt + left").unwrap();
        assert_eq!((s.mods, s.vk), (MOD_CONTROL | MOD_ALT, 0x25));
        assert_eq!(Shortcut::parse("Win+Shift+F12").unwrap().vk, 0x7B);
        assert_eq!(Shortcut::parse("Ctrl++").unwrap().vk, 0xBB);
        assert!(Shortcut::parse("Ctrl+Alt").is_none());
        assert!(Shortcut::parse("Ctrl+A+B").is_none());
        assert_eq!(Shortcut::parse("Ctrl+Alt+Left").unwrap().label(), "Ctrl+Alt+←");
    }
}
