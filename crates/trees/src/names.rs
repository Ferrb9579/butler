//! Each name is stored once, with what its natural order compares.
use std::{cmp::Ordering, collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct SegmentId(u32);

#[derive(Debug)]
pub(crate) struct Names {
    ids: HashMap<Arc<[u8]>, SegmentId>,
    values: Vec<Arc<[u8]>>,
    /// Made when a name is first compared: most are only looked up.
    keys: Vec<Option<SortKey>>,
}

impl Names {
    pub const ROOT: SegmentId = SegmentId(0);

    pub fn new() -> Self {
        let mut names = Self {
            ids: HashMap::new(),
            values: Vec::new(),
            keys: Vec::new(),
        };
        names.intern(b"");
        names
    }

    pub fn intern(&mut self, name: &[u8]) -> SegmentId {
        if let Some(id) = self.ids.get(name) {
            return *id;
        }
        let id = SegmentId(u32::try_from(self.values.len()).expect("fewer than 2^32 names"));
        let value: Arc<[u8]> = name.into();
        self.ids.insert(value.clone(), id);
        self.values.push(value);
        self.keys.push(None);
        id
    }

    pub fn find(&self, name: &[u8]) -> Option<SegmentId> {
        self.ids.get(name).copied()
    }

    pub fn value(&self, id: SegmentId) -> &[u8] {
        &self.values[id.0 as usize]
    }

    pub fn prepare(&mut self, id: SegmentId) {
        let slot = id.0 as usize;
        if self.keys[slot].is_none() {
            self.keys[slot] = Some(SortKey::new(&self.values[slot]));
        }
    }

    /// Natural order. Both names must be prepared.
    pub fn compare(&self, left: SegmentId, right: SegmentId) -> Ordering {
        if left == right {
            return Ordering::Equal;
        }
        let key = |id: SegmentId| self.keys[id.0 as usize].as_ref().expect("prepared");
        key(left)
            .compare(key(right))
            .then_with(|| self.value(left).cmp(self.value(right)))
    }
}

/// A name in lower case, split where digits begin and end.
#[derive(Debug)]
struct SortKey {
    lower: String,
    tokens: Vec<Token>,
}

#[derive(Debug, Eq, PartialEq)]
enum Token {
    Text(String),
    /// Digits without leading zeros, so that any length compares.
    Number(String),
}

impl Token {
    fn text(&self) -> &str {
        let (Self::Text(text) | Self::Number(text)) = self;
        text
    }
}

impl SortKey {
    fn new(name: &[u8]) -> Self {
        let lower = String::from_utf8_lossy(name).to_lowercase();
        let mut tokens = Vec::new();
        let mut rest = lower.as_str();
        while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
            if start > 0 {
                tokens.push(Token::Text(rest[..start].to_owned()));
            }
            let end = rest[start..]
                .find(|c: char| !c.is_ascii_digit())
                .map_or(rest.len(), |length| start + length);
            let digits = rest[start..end].trim_start_matches('0');
            let digits = if digits.is_empty() { "0" } else { digits };
            tokens.push(Token::Number(digits.to_owned()));
            rest = &rest[end..];
        }
        if !rest.is_empty() || tokens.is_empty() {
            tokens.push(Token::Text(rest.to_owned()));
        }
        Self { lower, tokens }
    }

    fn compare(&self, other: &Self) -> Ordering {
        for pair in self.tokens.iter().zip(&other.tokens) {
            let order = match pair {
                (Token::Number(left), Token::Number(right)) => {
                    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
                }
                (left, right) => left.text().cmp(right.text()),
            };
            if order.is_ne() {
                return order;
            }
        }
        self.tokens
            .len()
            .cmp(&other.tokens.len())
            .then_with(|| self.lower.cmp(&other.lower))
    }
}
