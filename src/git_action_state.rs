//! Presentation state from the pinned T3 GitActionsControl.logic.ts.
//! These decisions describe UI actions; evaluating them never runs Git.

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
        let (additions, deletions) =
            review
                .files
                .iter()
                .fold((0_u64, 0_u64), |(a, d), file| match file.summary {
                    WorktreeSummary::Text { added, removed } => (
                        a.saturating_add(added as u64),
                        d.saturating_add(removed as u64),
                    ),
                    _ => (a, d),
                });
        Some(Self {
            base,
            additions,
            deletions,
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
