//! Contiguous non-whitespace span tracking and URL/domain/email/mention/path guards.
//!
//! Core span classification and buffering live in `tlm_core::span` so `tlm-desktop` and
//! `tlm-ibus` share the exact same URL, domain, email, handle, hashtag, and file-path guards.

use rdev::Key;
pub use tlm_core::span::{is_guarded_span, SpanBuffer};

/// Maps non-whitespace printable keys (US layout) to their character for span tracking.
pub fn key_to_span_char(k: Key, shift: bool) -> Option<char> {
    let c = match k {
        Key::KeyA => if shift { 'A' } else { 'a' },
        Key::KeyB => if shift { 'B' } else { 'b' },
        Key::KeyC => if shift { 'C' } else { 'c' },
        Key::KeyD => if shift { 'D' } else { 'd' },
        Key::KeyE => if shift { 'E' } else { 'e' },
        Key::KeyF => if shift { 'F' } else { 'f' },
        Key::KeyG => if shift { 'G' } else { 'g' },
        Key::KeyH => if shift { 'H' } else { 'h' },
        Key::KeyI => if shift { 'I' } else { 'i' },
        Key::KeyJ => if shift { 'J' } else { 'j' },
        Key::KeyK => if shift { 'K' } else { 'k' },
        Key::KeyL => if shift { 'L' } else { 'l' },
        Key::KeyM => if shift { 'M' } else { 'm' },
        Key::KeyN => if shift { 'N' } else { 'n' },
        Key::KeyO => if shift { 'O' } else { 'o' },
        Key::KeyP => if shift { 'P' } else { 'p' },
        Key::KeyQ => if shift { 'Q' } else { 'q' },
        Key::KeyR => if shift { 'R' } else { 'r' },
        Key::KeyS => if shift { 'S' } else { 's' },
        Key::KeyT => if shift { 'T' } else { 't' },
        Key::KeyU => if shift { 'U' } else { 'u' },
        Key::KeyV => if shift { 'V' } else { 'v' },
        Key::KeyW => if shift { 'W' } else { 'w' },
        Key::KeyX => if shift { 'X' } else { 'x' },
        Key::KeyY => if shift { 'Y' } else { 'y' },
        Key::KeyZ => if shift { 'Z' } else { 'z' },
        Key::Num0 => if shift { ')' } else { '0' },
        Key::Num1 => if shift { '!' } else { '1' },
        Key::Num2 => if shift { '@' } else { '2' },
        Key::Num3 => if shift { '#' } else { '3' },
        Key::Num4 => if shift { '$' } else { '4' },
        Key::Num5 => if shift { '%' } else { '5' },
        Key::Num6 => if shift { '^' } else { '6' },
        Key::Num7 => if shift { '&' } else { '7' },
        Key::Num8 => if shift { '*' } else { '8' },
        Key::Num9 => if shift { '(' } else { '9' },
        Key::Dot => if shift { '>' } else { '.' },
        Key::Comma => if shift { '<' } else { ',' },
        Key::Slash => if shift { '?' } else { '/' },
        Key::BackSlash => if shift { '|' } else { '\\' },
        Key::SemiColon => if shift { ':' } else { ';' },
        Key::Minus => if shift { '_' } else { '-' },
        Key::Equal => if shift { '+' } else { '=' },
        Key::LeftBracket => if shift { '{' } else { '[' },
        Key::RightBracket => if shift { '}' } else { ']' },
        Key::Quote => if shift { '"' } else { '\'' },
        Key::BackQuote => if shift { '~' } else { '`' },
        Key::Kp0 => '0',
        Key::Kp1 => '1',
        Key::Kp2 => '2',
        Key::Kp3 => '3',
        Key::Kp4 => '4',
        Key::Kp5 => '5',
        Key::Kp6 => '6',
        Key::Kp7 => '7',
        Key::Kp8 => '8',
        Key::Kp9 => '9',
        Key::KpDivide => '/',
        Key::KpMultiply => '*',
        Key::KpMinus => '-',
        Key::KpPlus => '+',
        _ => return None,
    };
    Some(c)
}

/// Returns true for keys that move the caret or break the current non-whitespace token.
pub fn is_navigation_or_boundary_key(k: Key) -> bool {
    matches!(
        k,
        Key::Space
            | Key::Return
            | Key::KpReturn
            | Key::Tab
            | Key::Escape
            | Key::Delete
            | Key::Insert
            | Key::LeftArrow
            | Key::RightArrow
            | Key::UpArrow
            | Key::DownArrow
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_to_span_char_maps_letters_with_and_without_shift() {
        let letters = [
            (Key::KeyA, 'a', 'A'),
            (Key::KeyB, 'b', 'B'),
            (Key::KeyC, 'c', 'C'),
            (Key::KeyD, 'd', 'D'),
            (Key::KeyE, 'e', 'E'),
            (Key::KeyF, 'f', 'F'),
            (Key::KeyG, 'g', 'G'),
            (Key::KeyH, 'h', 'H'),
            (Key::KeyI, 'i', 'I'),
            (Key::KeyJ, 'j', 'J'),
            (Key::KeyK, 'k', 'K'),
            (Key::KeyL, 'l', 'L'),
            (Key::KeyM, 'm', 'M'),
            (Key::KeyN, 'n', 'N'),
            (Key::KeyO, 'o', 'O'),
            (Key::KeyP, 'p', 'P'),
            (Key::KeyQ, 'q', 'Q'),
            (Key::KeyR, 'r', 'R'),
            (Key::KeyS, 's', 'S'),
            (Key::KeyT, 't', 'T'),
            (Key::KeyU, 'u', 'U'),
            (Key::KeyV, 'v', 'V'),
            (Key::KeyW, 'w', 'W'),
            (Key::KeyX, 'x', 'X'),
            (Key::KeyY, 'y', 'Y'),
            (Key::KeyZ, 'z', 'Z'),
        ];
        for (key, lower, upper) in letters {
            assert_eq!(key_to_span_char(key, false), Some(lower));
            assert_eq!(key_to_span_char(key, true), Some(upper));
        }
    }

    #[test]
    fn key_to_span_char_maps_digits_punctuation_and_keypad() {
        let pairs = [
            (Key::Num0, '0', ')'),
            (Key::Num1, '1', '!'),
            (Key::Num2, '2', '@'),
            (Key::Num3, '3', '#'),
            (Key::Num4, '4', '$'),
            (Key::Num5, '5', '%'),
            (Key::Num6, '6', '^'),
            (Key::Num7, '7', '&'),
            (Key::Num8, '8', '*'),
            (Key::Num9, '9', '('),
            (Key::Dot, '.', '>'),
            (Key::Comma, ',', '<'),
            (Key::Slash, '/', '?'),
            (Key::BackSlash, '\\', '|'),
            (Key::SemiColon, ';', ':'),
            (Key::Minus, '-', '_'),
            (Key::Equal, '=', '+'),
            (Key::LeftBracket, '[', '{'),
            (Key::RightBracket, ']', '}'),
            (Key::Quote, '\'', '"'),
            (Key::BackQuote, '`', '~'),
        ];
        for (key, plain, shifted) in pairs {
            assert_eq!(key_to_span_char(key, false), Some(plain));
            assert_eq!(key_to_span_char(key, true), Some(shifted));
        }

        let keypad = [
            (Key::Kp0, '0'),
            (Key::Kp1, '1'),
            (Key::Kp2, '2'),
            (Key::Kp3, '3'),
            (Key::Kp4, '4'),
            (Key::Kp5, '5'),
            (Key::Kp6, '6'),
            (Key::Kp7, '7'),
            (Key::Kp8, '8'),
            (Key::Kp9, '9'),
            (Key::KpDivide, '/'),
            (Key::KpMultiply, '*'),
            (Key::KpMinus, '-'),
            (Key::KpPlus, '+'),
        ];
        for (key, ch) in keypad {
            assert_eq!(key_to_span_char(key, false), Some(ch));
            assert_eq!(key_to_span_char(key, true), Some(ch));
        }
    }

    #[test]
    fn key_to_span_char_returns_none_for_non_span_keys() {
        for key in [
            Key::Space,
            Key::Return,
            Key::KpReturn,
            Key::Tab,
            Key::Backspace,
            Key::Escape,
            Key::LeftArrow,
            Key::ShiftLeft,
            Key::ControlLeft,
            Key::Alt,
            Key::MetaLeft,
            Key::F1,
        ] {
            assert_eq!(key_to_span_char(key, false), None);
            assert_eq!(key_to_span_char(key, true), None);
        }
    }

    #[test]
    fn is_navigation_or_boundary_key_classifies_keys() {
        let boundary_keys = [
            Key::Space,
            Key::Return,
            Key::KpReturn,
            Key::Tab,
            Key::Escape,
            Key::Delete,
            Key::Insert,
            Key::LeftArrow,
            Key::RightArrow,
            Key::UpArrow,
            Key::DownArrow,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::PageDown,
        ];
        for key in boundary_keys {
            assert!(
                is_navigation_or_boundary_key(key),
                "expected boundary/navigation key: {key:?}"
            );
        }

        let non_boundary_keys = [
            Key::KeyA,
            Key::Num2,
            Key::Dot,
            Key::Slash,
            Key::SemiColon,
            Key::Kp0,
            Key::Backspace,
            Key::ShiftLeft,
            Key::ControlLeft,
            Key::Alt,
            Key::MetaLeft,
            Key::F1,
        ];
        for key in non_boundary_keys {
            assert!(
                !is_navigation_or_boundary_key(key),
                "unexpected boundary/navigation key: {key:?}"
            );
        }
    }
}
