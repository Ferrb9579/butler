//! Presentation state from the pinned T3 GitActionsControl.logic.ts.
//! These decisions describe UI actions; evaluating them never runs Git.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ChangeRequest {
    #[default]
    Pull,
    Merge,
    Generic,
}

impl ChangeRequest {
    const fn short(self) -> &'static str {
        match self {
            Self::Pull => "PR",
            Self::Merge => "MR",
            Self::Generic => "change request",
        }
    }

    const fn full(self) -> &'static str {
        match self {
            Self::Pull => "pull request",
            Self::Merge => "merge request",
            Self::Generic => "change request",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Status {
    pub named_ref: bool,
    pub dirty: bool,
    pub upstream: bool,
    pub primary_remote: bool,
    pub default_ref: bool,
    pub open_change_request: bool,
    pub kind: ChangeRequest,
    pub ahead: u64,
    pub behind: u64,
    pub ahead_of_default: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    Commit,
    CommitPush,
    CommitPushRequest,
    Push,
    CreateRequest,
    PublishRepository,
    Pull,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Quick {
    Available { label: String, action: Action },
    Hint { label: &'static str, reason: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuItem {
    pub label: String,
    pub action: Action,
    pub enabled: bool,
}

pub fn menu(status: Option<Status>, busy: bool) -> Vec<MenuItem> {
    let Some(status) = status else {
        return Vec::new();
    };
    let item = |label: String, action, enabled| MenuItem {
        label,
        action,
        enabled,
    };
    let mut result = vec![item("Commit".into(), Action::Commit, !busy && status.dirty)];
    if !status.primary_remote {
        return result;
    }
    let may_publish = !busy
        && status.named_ref
        && status.behind == 0
        && (status.upstream || status.primary_remote);
    result.push(item(
        "Push".into(),
        Action::Push,
        may_publish && status.ahead > 0,
    ));
    if !status.open_change_request {
        result.push(item(
            format!("Create {}", status.kind.short()),
            Action::CreateRequest,
            may_publish && status.ahead_of_default.unwrap_or(status.ahead) > 0,
        ));
    }
    result
}

pub fn menu_disabled_reason(item: &MenuItem, status: Option<Status>, busy: bool) -> Option<String> {
    if item.enabled {
        return None;
    }
    if busy {
        return Some("Git action in progress.".into());
    }
    let Some(status) = status else {
        return Some("Git status is unavailable.".into());
    };
    let term = status.kind.full();
    let reason = match item.action {
        Action::Commit => if status.dirty {
            "Commit is currently unavailable."
        } else {
            "Worktree is clean. Make changes before committing."
        }
        .into(),
        Action::Push => if !status.named_ref {
            "Detached HEAD: check out a branch before pushing."
        } else if status.behind > 0 {
            "Branch is behind upstream. Pull/rebase before pushing."
        } else if !status.upstream && !status.primary_remote {
            r#"Add an "origin" remote before pushing."#
        } else if status.ahead == 0 {
            "No local commits to push."
        } else {
            "Push is currently unavailable."
        }
        .into(),
        Action::CreateRequest => {
            if !status.named_ref {
                format!("Detached HEAD: check out a branch before creating a {term}.")
            } else if !status.upstream && !status.primary_remote {
                format!(r#"Add an "origin" remote before creating a {term}."#)
            } else if status.ahead_of_default.unwrap_or(status.ahead) == 0 {
                format!("No local commits to include in a {term}.")
            } else if status.behind > 0 {
                format!("Branch is behind upstream. Pull/rebase before creating a {term}.")
            } else {
                format!("Create {term} is currently unavailable.")
            }
        }
        _ => return None,
    };
    Some(reason)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefaultBranchPrompt {
    pub title: String,
    pub description: String,
    pub continue_label: String,
}

pub fn default_branch_prompt(
    action: Action,
    branch: &str,
    includes_commit: bool,
    kind: ChangeRequest,
) -> Option<DefaultBranchPrompt> {
    let (title, effect, continue_label) = match (action, includes_commit) {
        (Action::Push | Action::CommitPush, true) => (
            "Commit & push to default ref?".to_owned(),
            format!(r#"commit and push changes on "{branch}""#),
            format!("Commit & push to {branch}"),
        ),
        (Action::Push | Action::CommitPush, false) => (
            "Push to default ref?".to_owned(),
            format!(r#"push local commits on "{branch}""#),
            format!("Push to {branch}"),
        ),
        (Action::CreateRequest | Action::CommitPushRequest, true) => (
            format!("Commit, push & create {} from default ref?", kind.short()),
            format!(
                r#"commit, push, and create a {} on "{branch}""#,
                kind.full()
            ),
            format!("Commit, push & create {}", kind.short()),
        ),
        (Action::CreateRequest | Action::CommitPushRequest, false) => (
            format!("Push & create {} from default ref?", kind.short()),
            format!(
                r#"push local commits and create a {} on "{branch}""#,
                kind.full()
            ),
            format!("Push & create {}", kind.short()),
        ),
        _ => return None,
    };
    Some(DefaultBranchPrompt {
        title,
        continue_label,
        description: format!(
            "This action will {effect}. You can continue on this ref or create a feature ref and run the same action there."
        ),
    })
}

pub fn feature_branch_disabled(action: Action, branch: &str, dirty: bool) -> Option<String> {
    if !dirty {
        Some(format!(
            "There are no changes to commit, so a feature branch can't be named. Create a branch yourself or continue on {branch}."
        ))
    } else if matches!(action, Action::Push | Action::CreateRequest) {
        Some(format!(
            "This action doesn't commit your changes, so a feature branch can't be named. Create a branch yourself or continue on {branch}."
        ))
    } else {
        None
    }
}

pub fn quick(status: Option<Status>, busy: bool) -> Quick {
    fn hint(label: &'static str, reason: impl Into<String>) -> Quick {
        Quick::Hint {
            label,
            reason: reason.into(),
        }
    }
    fn show(label: impl Into<String>, action: Action) -> Quick {
        Quick::Available {
            label: label.into(),
            action,
        }
    }
    fn current() -> Quick {
        hint("Commit", "Branch is up to date. No action needed.")
    }
    if busy {
        return hint("Commit", "Git action in progress.");
    }
    let Some(status) = status else {
        return hint("Commit", "Git status is unavailable.");
    };
    if !status.named_ref {
        return hint(
            "Commit",
            format!(
                "Create and checkout a ref before pushing or opening a {}.",
                status.kind.full(),
            ),
        );
    }
    if status.dirty {
        if status.behind > 0 || !status.upstream && !status.primary_remote {
            return show("Commit", Action::Commit);
        }
        if status.open_change_request || status.default_ref {
            return show("Commit & push", Action::CommitPush);
        }
        return show(
            format!("Commit, push & {}", status.kind.short()),
            Action::CommitPushRequest,
        );
    }
    let push = || {
        if status.open_change_request || status.default_ref {
            show(
                "Push",
                if status.default_ref {
                    Action::CommitPush
                } else {
                    Action::Push
                },
            )
        } else {
            show(
                format!("Push & create {}", status.kind.short()),
                Action::CreateRequest,
            )
        }
    };
    if !status.upstream {
        if !status.primary_remote {
            return show("Publish repository", Action::PublishRepository);
        }
        if status.ahead == 0 {
            return if status.open_change_request {
                current()
            } else {
                hint("Push", "No local commits to push.")
            };
        }
        return push();
    }
    if status.behind > 0 {
        return if status.ahead > 0 {
            hint(
                "Sync ref",
                "Branch has diverged from upstream. Rebase/merge first.",
            )
        } else {
            show("Pull", Action::Pull)
        };
    }
    if status.ahead > 0 {
        return push();
    }
    if !status.open_change_request
        && !status.default_ref
        && status.ahead_of_default.unwrap_or(status.ahead) > 0
    {
        return show(
            format!("Create {}", status.kind.short()),
            Action::CreateRequest,
        );
    }
    current()
}

/// The details row uses the branch preview if complete, even at +0/-0;
/// otherwise it can fall back to an independently complete working-tree scan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangesTotals {
    pub base: Option<String>,
    pub additions: u64,
    pub deletions: u64,
    pub breakdown: crate::changed_file_kind::Breakdown,
}

impl ChangesTotals {
    pub fn from_review(
        review: &crate::workspace_branch::WorkingReview,
        base: Option<String>,
    ) -> Option<Self> {
        if review.omitted != 0 {
            return None;
        }
        use crate::review_index::WorktreeSummary;
        let mut breakdown = crate::changed_file_kind::Breakdown::default();
        let mut additions = 0_u64;
        let mut deletions = 0_u64;
        for file in &review.files {
            if let WorktreeSummary::Text { added, removed } = file.summary {
                additions = additions.saturating_add(added as u64);
                deletions = deletions.saturating_add(removed as u64);
                breakdown.add(&file.path, added as u64, removed as u64);
            }
        }
        Some(Self {
            base,
            additions,
            deletions,
            breakdown,
        })
    }

    pub fn accessibility_summary(&self) -> String {
        let added = if self.additions == 1 {
            "line added"
        } else {
            "lines added"
        };
        let removed = if self.deletions == 1 {
            "line removed"
        } else {
            "lines removed"
        };
        format!(
            "{}, {} {added}, {} {removed}",
            self.base_caption(),
            format_count(self.additions),
            format_count(self.deletions)
        )
    }

    pub fn base_caption(&self) -> String {
        self.base
            .as_ref()
            .map_or_else(|| "Uncommitted".to_owned(), |name| format!("vs {name}"))
    }
}

/// Match the English reference's Intl.NumberFormat without losing precision
/// when a large line count is stored as an integer.
pub fn format_count(count: u64) -> String {
    let raw = count.to_string();
    let mut out = String::new();
    for (i, c) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// DiffStatLabel uses compact units, without the full Details row's commas.
pub fn format_compact_count(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    let (div, unit) = if value < 999_500 {
        (1_000, 'k')
    } else if value < 999_500_000 {
        (1_000_000, 'm')
    } else {
        (1_000_000_000, 'b')
    };
    if value < 10 * div {
        // JS toFixed rounds the represented binary fraction, not the
        // original decimal numerator. Example: 1.15 becomes 1.1.
        let binary = (value as f64 / div as f64).to_bits();
        let mantissa = (binary & ((1 << 52) - 1)) | (1 << 52);
        let shift = (1075 - ((binary >> 52) & 0x7ff) as i32) as u32;
        let tenths = (mantissa * 10 + (1 << (shift - 1))) >> shift;
        if tenths.is_multiple_of(10) {
            format!("{}{unit}", tenths / 10)
        } else {
            format!("{}.{:01}{unit}", tenths / 10, tenths % 10)
        }
    } else {
        let rounded = value / div + u64::from(value % div >= div / 2);
        format!("{rounded}{unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(status: Status) -> Action {
        let Quick::Available { action, .. } = quick(Some(status), false) else {
            panic!("expected an available action for {status:?}");
        };
        action
    }

    #[test]
    fn quick_actions_distinguish_git_and_provider_states() {
        let local = Status {
            named_ref: true,
            ..Status::default()
        };
        let tracked = Status {
            upstream: true,
            primary_remote: true,
            ..local
        };
        assert_eq!(active(local), Action::PublishRepository);
        assert_eq!(
            active(Status {
                dirty: true,
                ..local
            }),
            Action::Commit
        );
        assert_eq!(
            active(Status {
                dirty: true,
                behind: 1,
                ..tracked
            }),
            Action::Commit
        );
        assert_eq!(
            active(Status {
                dirty: true,
                default_ref: true,
                ..tracked
            }),
            Action::CommitPush
        );
        assert_eq!(
            active(Status {
                dirty: true,
                ..tracked
            }),
            Action::CommitPushRequest
        );
        assert_eq!(
            active(Status {
                behind: 1,
                ..tracked
            }),
            Action::Pull
        );
        assert!(matches!(
            quick(
                Some(Status {
                    ahead: 3,
                    behind: 1,
                    ..tracked
                }),
                false
            ),
            Quick::Hint {
                label: "Sync ref",
                ..
            }
        ));
        assert_eq!(
            active(Status {
                ahead: 1,
                open_change_request: true,
                ..tracked
            }),
            Action::Push
        );
        assert_eq!(
            active(Status {
                ahead: 1,
                default_ref: true,
                ..tracked
            }),
            Action::CommitPush
        );
        assert_eq!(
            active(Status {
                ahead: 1,
                ..tracked
            }),
            Action::CreateRequest
        );
        assert_eq!(
            active(Status {
                ahead_of_default: Some(8),
                ..tracked
            }),
            Action::CreateRequest
        );
        assert!(matches!(
            quick(Some(tracked), false),
            Quick::Hint {
                label: "Commit",
                ..
            }
        ));
        assert!(matches!(
            quick(None, false),
            Quick::Hint {
                label: "Commit",
                ..
            }
        ));
        assert!(matches!(
            quick(Some(tracked), true),
            Quick::Hint {
                label: "Commit",
                ..
            }
        ));
    }

    #[test]
    fn compact_diff_counts_use_the_reference_units_and_binary_rounding() {
        let samples = [
            (999, "999"),
            (1_000, "1k"),
            (1_050, "1.1k"),
            (1_150, "1.1k"),
            (1_250, "1.3k"),
            (999_499, "999k"),
            (999_500, "1m"),
            (1_249_999, "1.2m"),
            (1_250_000, "1.3m"),
            (999_500_000, "1b"),
        ];
        for (value, formatted) in samples {
            assert_eq!(format_compact_count(value), formatted, "{value}");
        }
    }

    #[test]
    fn change_counts_keep_actual_zero_binary_and_partial_states_distinct() {
        use crate::{
            diff_metadata::ChangeType,
            review_index::WorktreeSummary,
            workspace_branch::{WorkingFileRow, WorkingReview},
        };
        let file = |path: &[u8], summary| WorkingFileRow {
            untracked: false,
            path: path.to_vec(),
            previous_path: None,
            summary,
            change: ChangeType::Change,
        };
        let mut review = WorkingReview {
            head: "h".into(),
            baseline: "b".into(),
            omitted: 0,
            files: vec![
                file(
                    b"fixture.txt",
                    WorktreeSummary::Text {
                        added: 10_002,
                        removed: 1,
                    },
                ),
                file(b"binary.png", WorktreeSummary::Binary),
            ],
        };
        let totals = ChangesTotals::from_review(&review, Some("origin/main".into())).unwrap();
        assert_eq!(
            totals.accessibility_summary(),
            "vs origin/main, 10,002 lines added, 1 line removed"
        );
        assert_eq!(format_count(u64::MAX), "18,446,744,073,709,551,615");
        review.omitted = 1;
        assert!(ChangesTotals::from_review(&review, None).is_none());
        review.files.clear();
        review.omitted = 0;
        let empty = ChangesTotals::from_review(&review, None).unwrap();
        assert_eq!((empty.additions, empty.deletions), (0, 0));
        assert_eq!(empty.base_caption(), "Uncommitted");
    }

    #[test]
    fn default_branch_prompt_distinguishes_commits_push_and_provider_words() {
        let not_writing =
            default_branch_prompt(Action::Push, "release/v1", false, ChangeRequest::Pull).unwrap();
        assert_eq!(not_writing.title, "Push to default ref?");
        assert_eq!(not_writing.continue_label, "Push to release/v1");
        assert!(
            not_writing
                .description
                .contains(r#"push local commits on "release/v1""#)
        );
        let includes_changes = default_branch_prompt(
            Action::CommitPushRequest,
            "main",
            true,
            ChangeRequest::Merge,
        )
        .unwrap();
        assert_eq!(
            includes_changes.title,
            "Commit, push & create MR from default ref?"
        );
        assert!(
            includes_changes
                .description
                .contains(r#"create a merge request on "main""#)
        );
        assert_eq!(
            default_branch_prompt(Action::Commit, "main", true, ChangeRequest::Pull),
            None
        );
        assert!(
            feature_branch_disabled(Action::Push, "main", true)
                .unwrap()
                .contains("doesn't commit")
        );
        assert!(
            feature_branch_disabled(Action::CommitPush, "main", false)
                .unwrap()
                .contains("no changes")
        );
        assert_eq!(
            feature_branch_disabled(Action::CommitPush, "main", true),
            None
        );
    }

    #[test]
    fn menu_reasons_respect_prerequisite_order_without_changing_capabilities() {
        let item = MenuItem {
            label: "Create MR".into(),
            action: Action::CreateRequest,
            enabled: false,
        };
        let detached = Status {
            kind: ChangeRequest::Merge,
            ..Status::default()
        };
        assert!(
            menu_disabled_reason(&item, Some(detached), false)
                .unwrap()
                .starts_with("Detached HEAD")
        );
        let named = Status {
            named_ref: true,
            ..detached
        };
        assert!(
            menu_disabled_reason(&item, Some(named), false)
                .unwrap()
                .contains("origin")
        );
        let behind = Status {
            primary_remote: true,
            behind: 1,
            ..named
        };
        assert!(
            menu_disabled_reason(&item, Some(behind), false)
                .unwrap()
                .starts_with("No local commits")
        );
        let previously_committed = Status { ahead: 2, ..behind };
        assert!(
            menu_disabled_reason(&item, Some(previously_committed), false)
                .unwrap()
                .contains("Pull/rebase")
        );
        assert_eq!(
            menu_disabled_reason(&item, Some(previously_committed), true).as_deref(),
            Some("Git action in progress.")
        );
    }

    #[test]
    fn menu_keeps_order_and_never_offers_duplicate_change_request_creation() {
        let local = Status {
            named_ref: true,
            dirty: true,
            ..Status::default()
        };
        let normal = Status {
            primary_remote: true,
            ahead: 1,
            kind: ChangeRequest::Merge,
            ..local
        };
        assert_eq!(
            menu(Some(local), false)
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["Commit"]
        );
        let menu_items = menu(Some(normal), false);
        assert_eq!(
            menu_items
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["Commit", "Push", "Create MR"]
        );
        assert!(menu_items.iter().all(|item| item.enabled));
        assert!(menu(Some(normal), true).iter().all(|item| !item.enabled));
        assert_eq!(
            menu(
                Some(Status {
                    open_change_request: true,
                    ..normal
                }),
                false
            )
            .len(),
            2
        );
        assert!(
            !menu(
                Some(Status {
                    ahead_of_default: Some(0),
                    ..normal
                }),
                false
            )[2]
            .enabled
        );
        assert!(
            !menu(
                Some(Status {
                    behind: 1,
                    ..normal
                }),
                false
            )[1]
            .enabled
        );
        let detached = Status {
            named_ref: false,
            ..normal
        };
        assert!(!menu(Some(detached), false)[1].enabled);
        assert!(matches!(quick(Some(detached), false), Quick::Hint { .. }));
        assert!(menu(None, false).is_empty());
    }
}
