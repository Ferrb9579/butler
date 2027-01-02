//! Replies that are read again and again while they are written.

use crate::{Block, parse};

/// What a page made of each block of a reply. New words at the end of a reply
/// leave the blocks before them as they were, so those are not made again.
///
/// The whole reply is parsed every time: that is a small part of the work,
/// and only so does a later line change an earlier block as Markdown says.
pub struct Growing<T> {
    source: String,
    blocks: Vec<Block>,
    made: Vec<T>,
}

impl<T> Default for Growing<T> {
    fn default() -> Self {
        Self {
            source: String::new(),
            blocks: Vec::new(),
            made: Vec::new(),
        }
    }
}

impl<T> Growing<T> {
    /// How much of `source` is this reply, if the rest may be new words.
    pub fn grows_into(&self, source: &str) -> Option<usize> {
        let known = !self.source.is_empty() && source.starts_with(&self.source);
        known.then_some(self.source.len())
    }

    /// Takes in the whole reply as it is now.
    pub fn read(&mut self, source: &str) {
        if self.source == source {
            return;
        }
        let blocks = parse(source);
        let same = self
            .blocks
            .iter()
            .zip(&blocks)
            .take_while(|(old, new)| old == new)
            .count();
        self.made.truncate(same);
        self.blocks = blocks;
        source.clone_into(&mut self.source);
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Everything is to be made again, as when the page's colors change.
    pub fn forget(&mut self) {
        self.made.clear();
    }

    /// Calls `new` with all blocks and the place of each one that is new, or
    /// that comes after a new one.
    pub fn make(&mut self, mut new: impl FnMut(&[Block], usize) -> T) -> &[T] {
        for at in self.made.len()..self.blocks.len() {
            self.made.push(new(&self.blocks, at));
        }
        &self.made
    }
}

/// The replies on a page, the one shown last at the end.
pub struct Replies<T> {
    most: usize,
    shown: Vec<T>,
}

impl<T: Default> Replies<T> {
    pub const fn new(most: usize) -> Self {
        Self {
            most,
            shown: Vec::new(),
        }
    }

    /// The reply that `fits` best, or an empty one in place of the one that
    /// was not shown for longest.
    pub fn find(&mut self, fits: impl Fn(&T) -> Option<usize>) -> &mut T {
        let known = self.shown.iter().enumerate();
        let best = known
            .filter_map(|(at, one)| Some((fits(one)?, at)))
            .max()
            .map(|(_, at)| at);
        let found = best.map(|at| self.shown.remove(at)).unwrap_or_default();
        if self.shown.len() >= self.most {
            self.shown.remove(0);
        }
        self.shown.push(found);
        self.shown.last_mut().expect("one was just added")
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.shown.iter().rev()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = "# One\n\nSee [the guide][g] and `code`.\n\n1. a\n\n2. b\n   ```rust\n   fn a() {}\n   ```\n\nTitle\n=====\n\n| a | b |\n|--|--|\n| 1 | 2 |\n\n> quote\nlazy\n\n```\nopen\n\n```\n\n- x\n- [ ] y\n\n***\n\n<b>é</b>\n\n[g]: https://example.com\n\nEnd";

    #[test]
    fn a_reply_reads_the_same_however_it_arrives() {
        for step in [1, 2, 3, 7, 40] {
            let mut growing = Growing::default();
            let mut end = 0;
            while end < REPLY.len() {
                end = REPLY.ceil_char_boundary(end + step);
                let source = &REPLY[..end];
                growing.read(source);
                let made = growing.make(|blocks, at| (at, blocks[at].clone()));
                let whole: Vec<_> = parse(source).into_iter().enumerate().collect();
                assert_eq!(made, whole, "{source:?}");
            }
        }
    }

    #[test]
    fn finished_blocks_are_made_once() {
        let mut growing = Growing::default();
        let mut made = 0;
        let mut source = "para\n\n".repeat(200);
        growing.read(&source);
        growing.make(|_, _| made += 1);
        assert_eq!(made, 200);
        for _ in 0..50 {
            assert_eq!(
                growing.grows_into(&format!("{source}x")),
                Some(source.len())
            );
            source.push_str("x ");
            growing.read(&source);
            growing.make(|_, _| made += 1);
        }
        assert_eq!(made, 250);
        assert_eq!(growing.grows_into("other"), None);
        growing.read("other");
        growing.make(|_, _| made += 1);
        assert_eq!(made, 251);
    }

    #[test]
    fn the_reply_shown_longest_ago_makes_room_and_the_longest_match_wins() {
        let mut replies = Replies::<Growing<()>>::new(2);
        for (source, known) in [
            ("Done", None),
            ("Done with it", Some(4)),
            ("Done", None),
            ("Done with it all", Some(12)),
            ("Done", Some(4)),
            ("More", None),
            ("Done with it all", Some(4)),
        ] {
            let found = replies.find(|reply| reply.grows_into(source));
            assert_eq!(found.grows_into(source), known, "{source}");
            found.read(source);
        }
        assert_eq!(replies.iter().count(), 2);
    }
}
