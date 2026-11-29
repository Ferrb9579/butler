//! Read-only selection for T3's Commit dialog. This module does not
//! stage, execute, or authorize an operation against the repository.

use crate::{review_index::WorktreeSummary, workspace_branch::WorkingReview};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct File {
    pub path: Vec<u8>,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllFiles {
    Empty,
    All,
    Some,
    None,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    files: Vec<File>,
    excluded: BTreeSet<Vec<u8>>,
    pub editing: bool,
}

impl Selection {
    /// Load an immutable list from the validated current worktree review.
    /// A rename's deletion remains separately selectable, as in T3's
    /// source-control response. An incomplete review cannot be prepared.
    pub fn from_review(review: &WorkingReview) -> Option<Self> {
        if review.omitted != 0 {
            return None;
        }
        let mut files = BTreeMap::<Vec<u8>, File>::new();
        let valid = |path: &[u8]| {
            !path.is_empty()
                && !path.contains(&0)
                && !path
                    .split(|&b| b == b'/')
                    .any(|part| matches!(part, b"" | b"." | b".." | b".git"))
        };
        for row in &review.files {
            if !valid(&row.path) {
                return None;
            }
            // T3 combines current status paths with tracked diff-index
            // numstat. An untracked file remains selectable but has no
            // status numstat; do not substitute its full diff preview.
            let (additions, deletions) = match (&row.summary, row.untracked) {
                (WorktreeSummary::Text { added, removed }, false) => {
                    (*added as u64, *removed as u64)
                }
                _ => (0, 0),
            };
            if files
                .insert(
                    row.path.clone(),
                    File {
                        path: row.path.clone(),
                        additions,
                        deletions,
                    },
                )
                .is_some()
            {
                return None;
            }
        }
        for row in &review.files {
            if let Some(old) = &row.previous_path {
                if old == &row.path || !valid(old) {
                    return None;
                }
                files.entry(old.clone()).or_insert_with(|| File {
                    path: old.clone(),
                    additions: 0,
                    deletions: 0,
                });
            }
        }
        Some(Self {
            files: files.into_values().collect(),
            excluded: BTreeSet::new(),
            editing: false,
        })
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    pub fn included(&self) -> impl Iterator<Item = &File> {
        self.files
            .iter()
            .filter(|file| !self.excluded.contains(&file.path))
    }

    pub fn is_included(&self, path: &[u8]) -> bool {
        self.files
            .binary_search_by(|file| file.path.as_slice().cmp(path))
            .is_ok()
            && !self.excluded.contains(path)
    }

    pub fn toggle(&mut self, path: &[u8]) -> bool {
        if self
            .files
            .binary_search_by(|file| file.path.as_slice().cmp(path))
            .is_err()
        {
            return false;
        }
        if !self.excluded.remove(path) {
            self.excluded.insert(path.to_vec());
        }
        true
    }

    pub fn toggle_all(&mut self) {
        if self.excluded.is_empty() {
            self.excluded = self.files.iter().map(|file| file.path.clone()).collect();
        } else {
            self.excluded.clear();
        }
    }

    pub fn checkbox(&self) -> AllFiles {
        match (self.files.len(), self.excluded.len()) {
            (0, _) => AllFiles::Empty,
            (_, 0) => AllFiles::All,
            (total, excluded) if total == excluded => AllFiles::None,
            _ => AllFiles::Some,
        }
    }

    pub fn counts(&self) -> Option<(usize, usize)> {
        if self.editing || self.excluded.is_empty() {
            None
        } else {
            Some((self.files.len() - self.excluded.len(), self.files.len()))
        }
    }

    pub fn totals(&self) -> (u64, u64) {
        self.included()
            .fold((0_u64, 0_u64), |(added, deleted), file| {
                (
                    added.saturating_add(file.additions),
                    deleted.saturating_add(file.deletions),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diff_metadata::ChangeType, workspace_branch::WorkingFileRow};

    fn sample() -> WorkingReview {
        let moved = WorkingFileRow {
            untracked: false,
            path: b"r\xfcst.rs".to_vec(),
            previous_path: Some(b"old path.rs".to_vec()),
            change: ChangeType::RenameChanged,
            summary: WorktreeSummary::Text {
                added: 17,
                removed: 6,
            },
        };
        let edited = WorkingFileRow {
            untracked: false,
            path: "r�st.rs".as_bytes().to_vec(),
            previous_path: None,
            change: ChangeType::Change,
            summary: WorktreeSummary::Text {
                added: 11,
                removed: 2,
            },
        };
        WorkingReview {
            head: "fixture head".into(),
            baseline: "fixture base".into(),
            files: vec![moved, edited],
            omitted: 0,
        }
    }

    #[test]
    fn rename_paths_are_separate_and_selected_totals_follow_the_actual_bytes() {
        let mut selection = Selection::from_review(&sample()).unwrap();
        assert_eq!(selection.checkbox(), AllFiles::All);
        assert_eq!(selection.files().len(), 3);
        assert_eq!(selection.totals(), (28, 8));
        selection.editing = true;
        assert!(selection.toggle(b"r\xfcst.rs"));
        assert!(selection.is_included("r�st.rs".as_bytes()));
        assert!(selection.is_included(b"old path.rs"));
        assert!(!selection.toggle(b"not there"));
        assert_eq!(selection.totals(), (11, 2));
        assert_eq!(selection.checkbox(), AllFiles::Some);
        assert_eq!(selection.counts(), None);
        selection.editing = false;
        assert_eq!(selection.counts(), Some((2, 3)));
        selection.toggle_all();
        assert_eq!(selection.checkbox(), AllFiles::All);
        selection.toggle_all();
        assert_eq!(selection.checkbox(), AllFiles::None);
        assert_eq!(selection.totals(), (0, 0));
    }

    #[test]
    fn partial_and_ambiguous_reviews_never_prepare_a_selection() {
        let mut incomplete = sample();
        incomplete.omitted = 1;
        assert!(Selection::from_review(&incomplete).is_none());
        incomplete.omitted = 0;
        incomplete.files.push(incomplete.files[0].clone());
        assert!(Selection::from_review(&incomplete).is_none());
        incomplete.files = vec![];
        assert_eq!(
            Selection::from_review(&incomplete).unwrap().checkbox(),
            AllFiles::Empty
        );
    }
}
