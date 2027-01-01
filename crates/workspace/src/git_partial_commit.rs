//! Read-only preflight for selected-file commits. Choosing an index policy
//! is separate from requesting or authorizing a Git write.

use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagingSnapshot {
    pub head: String,
    pub branch: Option<String>,
    pub staged: BTreeSet<Vec<u8>>,
    pub unmerged: BTreeSet<Vec<u8>>,
    pub(crate) index_entries: Arc<[u8]>,
}
impl StagingSnapshot {
    /// Compare exact path, OID and merge-stage records, not just their names.
    /// The caller must also bind one canonical registered worktree identity.
    pub fn still_matches(&self, observed: &Self) -> bool {
        self == observed
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionImpact {
    pub selected_already_staged: Vec<Vec<u8>>,
    pub excluded_already_staged: Vec<Vec<u8>>,
    pub selected_conflicts: Vec<Vec<u8>>,
    pub excluded_conflicts: Vec<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExcludedStaging {
    Preserve,
    ResetLikeReference,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Preflight {
    InvalidSelection,
    DifferentSnapshot,
    Conflicts(SelectionImpact),
    RequiresStagingChoice(SelectionImpact),
    Ready {
        impact: SelectionImpact,
        policy: ExcludedStaging,
    },
}

/// Decide whether an already reviewed selection can go to the write
/// implementation. This does not perform a write or waive its confirmation.
pub fn preflight(
    reviewed: &StagingSnapshot,
    current: &StagingSnapshot,
    included: impl IntoIterator<Item = Vec<u8>>,
    policy: Option<ExcludedStaging>,
) -> Preflight {
    if !reviewed.still_matches(current) {
        return Preflight::DifferentSnapshot;
    }
    let Some(impact) = inspect(current, included) else {
        return Preflight::InvalidSelection;
    };
    // Do not automatically resolve selected conflicts or consume the index's
    // unselected conflict stages. A full merge review uses another action.
    if !impact.selected_conflicts.is_empty() || !impact.excluded_conflicts.is_empty() {
        return Preflight::Conflicts(impact);
    }
    if !impact.excluded_already_staged.is_empty() && policy.is_none() {
        return Preflight::RequiresStagingChoice(impact);
    }
    Preflight::Ready {
        impact,
        policy: policy.unwrap_or(ExcludedStaging::Preserve),
    }
}

pub fn inspect(
    snapshot: &StagingSnapshot,
    included: impl IntoIterator<Item = Vec<u8>>,
) -> Option<SelectionImpact> {
    let mut paths = BTreeSet::new();
    for path in included {
        if path.is_empty()
            || path.contains(&0)
            || path
                .split(|&c| c == b'/')
                .any(|p| matches!(p, b"" | b"." | b".." | b".git"))
            || !paths.insert(path)
        {
            return None;
        }
    }
    if paths.is_empty() {
        return None;
    }
    let selected_already_staged = snapshot.staged.intersection(&paths).cloned().collect();
    let excluded_already_staged = snapshot.staged.difference(&paths).cloned().collect();
    let selected_conflicts = snapshot.unmerged.intersection(&paths).cloned().collect();
    let excluded_conflicts = snapshot.unmerged.difference(&paths).cloned().collect();
    Some(SelectionImpact {
        selected_already_staged,
        excluded_already_staged,
        selected_conflicts,
        excluded_conflicts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_index_or_unconfirmed_excluded_staging_never_prepares_a_write() {
        let reviewed = StagingSnapshot {
            head: "fixture".into(),
            branch: Some("preview".into()),
            staged: BTreeSet::from([b"selected".to_vec(), b"other".to_vec()]),
            unmerged: BTreeSet::new(),
            index_entries: Arc::from(b"original".as_slice()),
        };
        let mut updated = reviewed.clone();
        updated.index_entries = Arc::from(b"new staged bytes".as_slice());
        let selection = || [b"selected".to_vec()];
        assert_eq!(
            preflight(&reviewed, &updated, selection(), None),
            Preflight::DifferentSnapshot
        );
        assert!(matches!(preflight(&reviewed, &reviewed, selection(), None),
            Preflight::RequiresStagingChoice(SelectionImpact { excluded_already_staged, .. })
                if excluded_already_staged == [b"other".to_vec()]));
        for policy in [
            ExcludedStaging::Preserve,
            ExcludedStaging::ResetLikeReference,
        ] {
            assert!(
                matches!(preflight(&reviewed, &reviewed, selection(), Some(policy)),
                Preflight::Ready { policy: candidate, .. } if candidate == policy)
            );
        }
        let mut conflict = reviewed.clone();
        conflict.unmerged.insert(b"other".to_vec());
        assert!(matches!(
            preflight(
                &conflict,
                &conflict,
                selection(),
                Some(ExcludedStaging::Preserve)
            ),
            Preflight::Conflicts(_)
        ));
        assert_eq!(
            preflight(&reviewed, &reviewed, [b".git/config".to_vec()], None),
            Preflight::InvalidSelection
        );
    }

    #[test]
    fn separates_unselected_staging_and_conflicts_without_losing_path_bytes() {
        let snapshot = StagingSnapshot {
            head: "fixture".into(),
            branch: Some("preview".into()),
            staged: BTreeSet::from([
                b"selected file".to_vec(),
                b"excluded-update".to_vec(),
                b"raw-\xff".to_vec(),
            ]),
            unmerged: BTreeSet::from([b"selected file".to_vec(), b"excluded-conflict".to_vec()]),
            index_entries: Arc::from(b"opaque fixture entries".as_slice()),
        };
        let result = inspect(&snapshot, [b"selected file".to_vec(), b"raw-\xff".to_vec()]).unwrap();
        assert_eq!(
            result.selected_already_staged,
            [b"raw-\xff".to_vec(), b"selected file".to_vec()]
        );
        assert_eq!(
            result.excluded_already_staged,
            [b"excluded-update".to_vec()]
        );
        assert_eq!(result.selected_conflicts, [b"selected file".to_vec()]);
        assert_eq!(result.excluded_conflicts, [b"excluded-conflict".to_vec()]);
        assert!(inspect(&snapshot, [b"../src".to_vec()]).is_none());
        assert!(inspect(&snapshot, [b"duplicate".to_vec(), b"duplicate".to_vec()]).is_none());
        assert!(inspect(&snapshot, []).is_none());
    }
}
