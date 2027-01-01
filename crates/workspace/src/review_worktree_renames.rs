//! Unambiguous byte-identical move detection for a bounded worktree review.
//! The digest only narrows the search. Both complete normalized contents
//! must agree; similar edits and ambiguous duplicate bodies are not inferred.

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};

const BUFFER_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct ExactRenames {
    bytes: usize,
    disabled: bool,
    buckets: BTreeMap<(usize, u64), Bucket>,
}

#[derive(Default)]
struct Bucket {
    added: Vec<Version>,
    deleted: Vec<Version>,
}

struct Version {
    row: usize,
    bytes: Vec<u8>,
    executable: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Rename {
    pub deleted: usize,
    pub added: usize,
    pub mode_changed: bool,
}

impl ExactRenames {
    pub fn record(&mut self, row: usize, bytes: &[u8], executable: bool, added: bool) {
        if self.disabled {
            return;
        }
        if self.bytes.saturating_add(bytes.len()) > BUFFER_LIMIT {
            self.disabled = true;
            self.buckets.clear();
            return;
        }
        self.bytes += bytes.len();
        let mut hash = DefaultHasher::new();
        bytes.hash(&mut hash);
        let bucket = self
            .buckets
            .entry((bytes.len(), hash.finish()))
            .or_default();
        let list = if added {
            &mut bucket.added
        } else {
            &mut bucket.deleted
        };
        list.push(Version {
            row,
            bytes: bytes.to_vec(),
            executable,
        });
    }

    pub fn matches(self) -> Vec<Rename> {
        self.buckets
            .into_values()
            .filter_map(|bucket| {
                let [new] = bucket.added.as_slice() else {
                    return None;
                };
                let [old] = bucket.deleted.as_slice() else {
                    return None;
                };
                (old.bytes == new.bytes).then_some(Rename {
                    deleted: old.row,
                    added: new.row,
                    mode_changed: old.executable != new.executable,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_content_only_and_no_ambiguous_pairs() {
        let mut observed = ExactRenames::default();
        observed.record(0, b"exact\0raw\n", false, false);
        observed.record(1, b"exact\0raw\n", true, true);
        observed.record(2, b"neighbor v1", false, false);
        observed.record(3, b"neighbor v2", false, true);
        observed.record(4, b"ambiguous", false, false);
        observed.record(5, b"ambiguous", false, true);
        observed.record(6, b"ambiguous", false, true);
        assert_eq!(
            observed.matches(),
            [Rename {
                deleted: 0,
                added: 1,
                mode_changed: true
            }]
        );
    }

    #[test]
    fn overflow_does_not_pair_an_incomplete_inventory() {
        let mut observed = ExactRenames::default();
        observed.record(0, b"unique", false, false);
        observed.record(1, b"unique", false, true);
        observed.record(2, &vec![0; BUFFER_LIMIT], false, true);
        observed.record(3, b"unique", false, true);
        assert!(observed.matches().is_empty());
    }
}
