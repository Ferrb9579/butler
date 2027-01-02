//! Android's keyboard edits a text, while a shell wants keys. A field that
//! nobody sees takes the edits, and this tells what was typed.

/// Something to delete, so that the keyboard offers its Backspace, and so
/// that a word typed by a swipe gets no space in front.
pub const GUARD: &str = "                                ";
/// Starting over makes the keyboard forget what it was doing, so it is done
/// seldom.
const LONGEST: usize = 1_000;
const FEWEST: usize = 8;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Typing {
    /// How many signs before the cursor were taken back first.
    pub taken_back: usize,
    pub typed: String,
}

#[derive(Debug)]
pub struct Typewriter {
    /// What the field held last.
    before: String,
    /// What it held before it was started over. An edit that the keyboard made
    /// before it heard of that still has it.
    stale: Option<String>,
}

impl Default for Typewriter {
    fn default() -> Self {
        Self {
            before: GUARD.into(),
            stale: None,
        }
    }
}

impl Typewriter {
    pub fn edit(&mut self, now: &str) -> Typing {
        let stale = self.stale.take().filter(|stale| {
            // A field that only ran out of its guard looks like the new one.
            let of_old = stale.len() > GUARD.len() || !now.starts_with(&GUARD[..FEWEST]);
            now.starts_with(stale) && of_old
        });
        let before = stale.unwrap_or_else(|| std::mem::take(&mut self.before));
        let same: usize = before
            .chars()
            .zip(now.chars())
            .take_while(|(was, is)| was == is)
            .map(|(was, _)| was.len_utf8())
            .sum();
        // The guard stands for nothing in the shell, however much of it goes.
        let guard = before.len() - before.trim_start_matches(' ').len();
        let guard = guard.min(GUARD.len());
        let real = before[same.max(guard).min(before.len())..].chars().count();
        let typing = Typing {
            taken_back: real + usize::from(same < guard),
            typed: now[same..].to_owned(),
        };
        now.clone_into(&mut self.before);
        typing
    }

    pub fn must_start_over(&self) -> bool {
        let guard = self.before.len() - self.before.trim_start_matches(' ').len();
        guard < FEWEST || self.before.len() > LONGEST
    }

    /// The field holds `GUARD` from now on.
    pub fn start_over(&mut self) {
        self.stale = Some(std::mem::replace(&mut self.before, GUARD.into()));
    }
}

/// What a letter is with Ctrl and Alt.
pub fn with_modifiers(typed: &str, ctrl: bool, alt: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(typed.len() + 1);
    let mut signs = typed.chars();
    if let Some(first) = signs.next() {
        if alt {
            bytes.push(0x1b);
        }
        match first {
            '\n' => bytes.push(b'\r'),
            ' ' | '@' | '2' if ctrl => bytes.push(0),
            '/' | '-' if ctrl => bytes.push(0x1f),
            '?' if ctrl => bytes.push(0x7f),
            first
                if ctrl && first.is_ascii_alphabetic() || ctrl && ('['..='_').contains(&first) =>
            {
                bytes.push(first as u8 & 0x1f);
            }
            first => bytes.extend(first.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    // A shell takes Enter for the end of a line.
    bytes.extend(signs.as_str().replace('\n', "\r").into_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typing(taken_back: usize, typed: &str) -> Typing {
        Typing {
            taken_back,
            typed: typed.into(),
        }
    }

    #[test]
    fn edits_become_keys() {
        let mut field = Typewriter::default();
        let now = |text: &str| format!("{GUARD}{text}");
        assert_eq!(field.edit(&now("l")), typing(0, "l"));
        assert_eq!(field.edit(&now("ls")), typing(0, "s"));
        // The keyboard puts another word in place of the last one.
        assert_eq!(field.edit(&now("let it")), typing(1, "et it"));
        assert_eq!(field.edit(&now("let i")), typing(1, ""));
        assert_eq!(field.edit(&now("let i\n")), typing(0, "\n"));
        assert_eq!(field.edit(&now("let i\né")), typing(0, "é"));
        assert_eq!(field.edit(&now("let i\n")), typing(1, ""));
    }

    #[test]
    fn backspace_works_where_nothing_was_typed() {
        let mut field = Typewriter::default();
        for left in (FEWEST - 1..GUARD.len()).rev() {
            assert!(!field.must_start_over());
            assert_eq!(field.edit(&GUARD[..left]), typing(1, ""));
        }
        assert!(field.must_start_over());
        field.start_over();
        assert!(!field.must_start_over());
        assert_eq!(field.edit(&GUARD[1..]), typing(1, ""));
        // Held down, it takes whole words, and the guard looks like one.
        assert_eq!(field.edit(""), typing(1, ""));
    }

    #[test]
    fn a_late_edit_does_not_send_old_commands_again() {
        let mut field = Typewriter::default();
        let old = format!("{GUARD}{}\n", "x".repeat(LONGEST));
        field.edit(&old);
        assert!(field.must_start_over());
        field.start_over();
        assert_eq!(field.edit(&format!("{old}r")), typing(0, "r"));
        // And one that came in time is no different from any other.
        let mut field = Typewriter::default();
        field.edit(&old);
        field.start_over();
        assert_eq!(field.edit(&format!("{GUARD}r")), typing(0, "r"));
    }

    #[test]
    fn letters_with_ctrl_and_alt_are_what_a_shell_expects() {
        assert_eq!(with_modifiers("c", true, false), [3]);
        assert_eq!(with_modifiers("C", true, false), [3]);
        assert_eq!(with_modifiers("[", true, false), [27]);
        assert_eq!(with_modifiers("b", false, true), b"\x1bb");
        assert_eq!(with_modifiers("ä", true, false), "ä".as_bytes());
        assert_eq!(with_modifiers("ls\n", false, false), b"ls\r");
        assert_eq!(with_modifiers("\n", false, false), b"\r");
        assert!(with_modifiers("", true, true).is_empty());
    }
}
