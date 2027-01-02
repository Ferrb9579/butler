//! A queue that forgets what is old.
use std::{collections::VecDeque, time::Duration};

pub const LIMIT: usize = 64;

/// One thing that waits, and since when.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting<'a, T: Clone> {
    pub name: &'a str,
    since: Duration,
    what: Option<T>,
}

impl<'a, T: Clone> Waiting<'a, T> {
    pub fn is_old(&self, now: Duration) -> bool {
        // A minute is long enough.
        now - self.since > Duration::from_secs(60) && self.what.is_some()
    }
}

fn main() {
    let mut queue = VecDeque::with_capacity(LIMIT);
    for number in 0..10_u8 {
        queue.push_back(format!("part {number}\n"));
    }
    match queue.pop_front() {
        Some(first) if first.len() != 3 => println!("{}", first.trim()),
        _ => unreachable!(),
    }
}
