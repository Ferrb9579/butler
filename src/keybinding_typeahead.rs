//! Command Select typeahead from the pinned Base UI v1.9.0 useTypeahead.
use std::time::{Duration, Instant};

const RESET_AFTER: Duration = Duration::from_millis(750);

#[derive(Default)]
pub(super) struct Typeahead {
    buffer: String,
    base: Option<usize>,
    matched: Option<usize>,
    typed_at: Option<Instant>,
}

impl Typeahead {
    pub(super) fn reset(&mut self) {
        self.buffer.clear();
        self.base = None;
        self.matched = None;
        self.typed_at = None;
    }

    fn expire(&mut self, now: Instant) {
        if self
            .typed_at
            .is_some_and(|then| now.saturating_duration_since(then) >= RESET_AFTER)
        {
            self.reset();
        }
    }

    pub(super) fn is_typing(&mut self, now: Instant) -> bool {
        self.expire(now);
        !self.buffer.is_empty()
    }

    pub(super) fn find(
        &mut self,
        key: &str,
        options: &[(&str, &str)],
        selected: Option<usize>,
        active: Option<usize>,
        now: Instant,
    ) -> Option<usize> {
        if key.encode_utf16().count() != 1 || options.is_empty() {
            return None;
        }
        let new_session = !self.is_typing(now);
        if new_session {
            self.base = selected.or(active);
        }
        if self.buffer == key
            && options.iter().all(|(_, label)| {
                let mut chars = label.chars().flat_map(char::to_lowercase);
                let first = chars.next();
                let second = chars.next();
                first.is_none() || first != second
            })
        {
            self.buffer.clear();
            self.base = self.matched;
        }
        self.buffer.push_str(key);
        self.typed_at = Some(now);
        let prefix = self.buffer.to_lowercase();
        let head = self.base.map_or(0, |i| i.saturating_add(1) % options.len());
        let found = (0..options.len())
            .map(|i| (head + i) % options.len())
            .find(|i| options[*i].1.to_lowercase().starts_with(&prefix));
        if let Some(found) = found {
            self.matched = Some(found);
        } else if key != " " {
            self.buffer.clear();
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: &[(&str, &str)] = &[
        ("appearance", "Appearance: Cycle"),
        ("chat", "Chat: Find"),
        ("palette", "Command Palette: Toggle"),
        ("composer", "Composer: Branch"),
        ("review", "Diff: Toggle"),
    ];

    #[test]
    fn typeahead_cycles_then_keeps_its_start_for_a_multi_word_prefix() {
        let at = Instant::now();
        let mut keys = Typeahead::default();
        assert_eq!(keys.find("c", OPTIONS, None, None, at), Some(1));
        assert_eq!(keys.find("c", OPTIONS, None, Some(1), at), Some(2));
        assert_eq!(keys.find("c", OPTIONS, None, Some(2), at), Some(3));
        assert_eq!(keys.find("c", OPTIONS, None, Some(3), at), Some(1));
        keys.reset();
        for letter in "command p".chars() {
            let prefix = letter.to_string();
            let selected = keys.find(&prefix, OPTIONS, Some(2), Some(1), at);
            if letter == ' ' || letter == 'p' {
                assert_eq!(selected, Some(2));
                assert!(keys.is_typing(at));
            }
        }
    }

    #[test]
    fn typeahead_expires_at_750ms_and_uses_selection_before_active() {
        let at = Instant::now();
        let mut keys = Typeahead::default();
        assert_eq!(keys.find("c", OPTIONS, Some(1), Some(2), at), Some(2));
        assert!(keys.is_typing(at + Duration::from_millis(749)));
        assert!(!keys.is_typing(at + Duration::from_millis(750)));
        assert_eq!(
            keys.find("d", OPTIONS, None, Some(3), at + RESET_AFTER),
            Some(4)
        );
        assert_eq!(
            keys.find("z", OPTIONS, None, Some(4), at + RESET_AFTER),
            None
        );
        assert!(!keys.is_typing(at + RESET_AFTER));
    }
}
