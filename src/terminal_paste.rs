//! Byte-for-byte clipboard encoding for the pinned T3Code Ghostty VT build.
//! The clipboard is human-initiated; terminal output cannot trigger a read.

const START: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";

pub(crate) fn encode(text: &str, bracketed: bool) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut bytes =
        Vec::with_capacity(text.len() + usize::from(bracketed) * (START.len() + END.len()));
    if bracketed {
        bytes.extend_from_slice(START);
    }
    bytes.extend(text.bytes().map(|byte| match byte {
        0 | 3..=5 | 8 | 15 | 17..=19 | 21..=23 | 26..=28 | 127 => b' ',
        b'\n' if !bracketed => b'\r',
        _ => byte,
    }));
    if bracketed {
        bytes.extend_from_slice(END);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_pinned_ghostty_vt_control_bytes_and_preserves_unicode() {
        let ascii = String::from_utf8((0..=127).collect()).unwrap();
        let expected =
            b" \x01\x02   \x06\x07 \t\r\x0b\x0c\r\x0e \x10   \x14   \x18\x19   \x1d\x1e\x1f";
        let bytes = encode(&ascii, false);
        assert_eq!(&bytes[..32], expected);
        assert_eq!(&bytes[32..127], &ascii.as_bytes()[32..127]);
        assert_eq!(bytes[127], b' ');
        assert_eq!(encode("one\r\ntwo\n", false), b"one\r\rtwo\r");
        assert_eq!(
            encode("\u{feff}界\r\na\x1b[201~", true),
            "\x1b[200~\u{feff}界\r\na [201~\x1b[201~".as_bytes()
        );
        assert!(encode("", true).is_empty());
    }
}
