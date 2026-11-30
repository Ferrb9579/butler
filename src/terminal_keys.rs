//! Legacy named-key packets measured against the pinned T3Code Ghostty VT
//! binary. Application navigation uses the modes advertised by the live PTY.
use incular::prelude::{Modifiers, NamedKey};

/// Desktop editing shortcuts that T3Code's drawer handles before Ghostty.
pub(crate) fn desktop_override(key: NamedKey, modifiers: Modifiers, mac: bool) -> Option<Vec<u8>> {
    if modifiers.shift() || modifiers.ctrl() {
        return None;
    }
    match (key, modifiers.meta(), modifiers.alt(), mac) {
        (NamedKey::ArrowLeft, false, true, _) => Some(b"\x1bb".to_vec()),
        (NamedKey::ArrowRight, false, true, _) => Some(b"\x1bf".to_vec()),
        (NamedKey::ArrowLeft, true, false, true) => Some(vec![1]),
        (NamedKey::ArrowRight, true, false, true) => Some(vec![5]),
        (NamedKey::Backspace, true, false, true) => Some(vec![21]),
        _ => None,
    }
}

pub(crate) fn encode(
    key: NamedKey,
    modifiers: Modifiers,
    application_cursor: bool,
    application_keypad: bool,
) -> Option<Vec<u8>> {
    let modifier = 1
        + u8::from(modifiers.shift())
        + 2 * u8::from(modifiers.alt())
        + 4 * u8::from(modifiers.ctrl())
        + 8 * u8::from(modifiers.meta());
    let letter = |final_byte: char, ss3: bool| {
        if modifier == 1 {
            vec![27, if ss3 { b'O' } else { b'[' }, final_byte as u8]
        } else {
            format!("\x1b[1;{modifier}{final_byte}").into_bytes()
        }
    };
    let tilde = |code| {
        if modifier == 1 {
            format!("\x1b[{code}~").into_bytes()
        } else {
            format!("\x1b[{code};{modifier}~").into_bytes()
        }
    };
    Some(match key {
        NamedKey::ArrowUp => letter('A', application_cursor),
        NamedKey::ArrowDown => letter('B', application_cursor),
        NamedKey::ArrowRight => letter('C', application_cursor),
        NamedKey::ArrowLeft => letter('D', application_cursor),
        NamedKey::Home => letter('H', application_cursor),
        NamedKey::End => letter('F', application_cursor),
        NamedKey::Insert => tilde(2),
        NamedKey::Delete => tilde(3),
        NamedKey::PageUp => tilde(5),
        NamedKey::PageDown => tilde(6),
        NamedKey::F1 => letter('P', true),
        NamedKey::F2 => letter('Q', true),
        NamedKey::F3 if modifier != 1 && !application_keypad => tilde(13),
        NamedKey::F3 => letter('R', true),
        NamedKey::F4 => letter('S', true),
        NamedKey::F5 => tilde(15),
        NamedKey::F6 => tilde(17),
        NamedKey::F7 => tilde(18),
        NamedKey::F8 => tilde(19),
        NamedKey::F9 => tilde(20),
        NamedKey::F10 => tilde(21),
        NamedKey::F11 => tilde(23),
        NamedKey::F12 => tilde(24),
        NamedKey::Backspace => {
            let byte = if modifiers.ctrl() { 8 } else { 127 };
            if modifiers.alt() {
                vec![27, byte]
            } else {
                vec![byte]
            }
        }
        NamedKey::Tab if modifier == 2 => b"\x1b[Z".to_vec(),
        NamedKey::Tab | NamedKey::Enter | NamedKey::Escape => {
            let byte = match key {
                NamedKey::Tab => b'\t',
                NamedKey::Enter => b'\r',
                _ => 27,
            };
            match modifier {
                1 => vec![byte],
                3 => vec![27, byte],
                _ => format!("\x1b[27;{modifier};{byte}~").into_bytes(),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t3_desktop_word_and_line_shortcuts_precede_ghostty() {
        assert_eq!(
            desktop_override(NamedKey::ArrowLeft, Modifiers::ALT, false),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(
            desktop_override(NamedKey::ArrowRight, Modifiers::ALT, true),
            Some(b"\x1bf".to_vec())
        );
        assert_eq!(
            desktop_override(NamedKey::ArrowLeft, Modifiers::META, true),
            Some(vec![1])
        );
        assert_eq!(
            desktop_override(NamedKey::ArrowRight, Modifiers::META, true),
            Some(vec![5])
        );
        assert_eq!(
            desktop_override(NamedKey::Backspace, Modifiers::META, true),
            Some(vec![21])
        );
        assert_eq!(
            desktop_override(NamedKey::ArrowLeft, Modifiers::CONTROL, false),
            None
        );
        assert_eq!(
            desktop_override(NamedKey::ArrowLeft, Modifiers::META, false),
            None
        );
    }

    #[test]
    fn pinned_ghostty_legacy_key_packets_follow_live_modes() {
        for (key, mods, cursor, keypad, expected) in [
            (
                NamedKey::ArrowUp,
                Modifiers::empty(),
                false,
                false,
                "\x1b[A",
            ),
            (NamedKey::ArrowUp, Modifiers::empty(), true, false, "\x1bOA"),
            (NamedKey::Home, Modifiers::empty(), true, false, "\x1bOH"),
            (NamedKey::End, Modifiers::empty(), false, false, "\x1b[F"),
            (
                NamedKey::ArrowLeft,
                Modifiers::CONTROL,
                true,
                true,
                "\x1b[1;5D",
            ),
            (
                NamedKey::Delete,
                Modifiers::ALT | Modifiers::SHIFT,
                true,
                true,
                "\x1b[3;4~",
            ),
            (NamedKey::F3, Modifiers::CONTROL, true, false, "\x1b[13;5~"),
            (NamedKey::F3, Modifiers::CONTROL, true, true, "\x1b[1;5R"),
            (NamedKey::F12, Modifiers::ALT, false, false, "\x1b[24;3~"),
            (NamedKey::Tab, Modifiers::SHIFT, false, false, "\x1b[Z"),
            (
                NamedKey::Enter,
                Modifiers::CONTROL,
                false,
                false,
                "\x1b[27;5;13~",
            ),
            (
                NamedKey::Backspace,
                Modifiers::ALT | Modifiers::CONTROL,
                false,
                false,
                "\x1b\x08",
            ),
        ] {
            assert_eq!(
                encode(key, mods, cursor, keypad).unwrap(),
                expected.as_bytes(),
                "{key:?}"
            );
        }
    }
}
