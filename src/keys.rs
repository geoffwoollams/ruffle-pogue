//! Keys by name, for a controller's buttons: where a key is on the keyboard (SDL's scancode, the USB number) and what it
//! types on an American one (SDL's keycode).

use crate::wire::Key;

pub const SHIFT: u16 = 0x3;
pub const CONTROL: u16 = 0xC0;
pub const NUM_LOCK: u16 = 0x1000;

const NAMED: &[(&str, u16)] = &[
    ("enter", 40), ("escape", 41), ("backspace", 42), ("tab", 43), ("space", 44), ("minus", 45), ("equals", 46), ("leftbracket", 47),
    ("rightbracket", 48), ("backslash", 49), ("semicolon", 51), ("quote", 52), ("backquote", 53), ("comma", 54), ("period", 55), ("slash", 56),
    ("insert", 73), ("home", 74), ("pageup", 75), ("delete", 76), ("end", 77), ("pagedown", 78), ("right", 79), ("left", 80), ("down", 81), ("up", 82),
    ("numpad_divide", 84), ("numpad_multiply", 85), ("numpad_minus", 86), ("numpad_plus", 87), ("numpad_enter", 88), ("ctrl", 224), ("shift", 225), ("alt", 226),
];

/// A key's place by its name: `a`, `7`, `f5`, `space`, `up`, `numpad_4`
pub fn place(name: &str) -> Option<u16> {
    let bytes = name.as_bytes();
    let number = |start: &str, most: u16| name.strip_prefix(start)?.parse::<u16>().ok().filter(|n| *n <= most);
    match bytes {
        [letter @ b'a'..=b'z'] => return Some(4 + (letter - b'a') as u16),
        [b'0'] => return Some(39),
        [digit @ b'1'..=b'9'] => return Some(30 + (digit - b'1') as u16),
        _ => {}
    }
    if let Some(n) = number("f", 12).filter(|n| *n > 0) {
        return Some(57 + n);
    }
    if let Some(n) = number("numpad_", 9) {
        return Some(if n == 0 { 98 } else { 88 + n });
    }
    NAMED.iter().find(|(known, _)| *known == name).map(|(_, place)| *place)
}

/// What the key at a place types
pub fn code(place: u16) -> u32 {
    let plain = |c: u8| c as u32;
    match place {
        4..=29 => plain(b'a') + place as u32 - 4,
        30..=38 => plain(b'1') + place as u32 - 30,
        39 => plain(b'0'),
        40 => 13,
        41 => 27,
        42 => 8,
        43 => 9,
        44..=49 => plain(b" -=[]\\"[place as usize - 44]),
        51..=56 => plain(b";'`,./"[place as usize - 51]),
        76 => 127,
        _ => 1 << 30 | place as u32,
    }
}

pub fn press(place: u16, down: bool) -> Key {
    Key { down, place, code: code(place), modifiers: if (84..=99).contains(&place) { NUM_LOCK } else { 0 } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (name, at, types) in [("a", 4, 'a'), ("z", 29, 'z'), ("1", 30, '1'), ("0", 39, '0'), ("space", 44, ' '), ("slash", 56, '/'), ("backslash", 49, '\\')] {
            assert_eq!(place(name), Some(at));
            assert_eq!(code(at), types as u32);
        }
        assert_eq!((place("f1"), place("f12"), place("f13"), place("f0"), place("f")), (Some(58), Some(69), None, None, Some(9)));
        assert_eq!((place("numpad_0"), place("numpad_1"), place("nothing"), place("")), (Some(98), Some(89), None, None));
    }
}
