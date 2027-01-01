//! Source-derived PR row selection and first paint for the desktop list.

pub const FIRST_PAINT_ROWS: usize = 24;
pub const INTENT_DELAY_MS: u64 = 150;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowTarget {
    pub environment: String,
    pub project: String,
    pub host: String,
    pub repository: String,
    pub number: u64,
}

impl RowTarget {
    // The list highlight follows the route fields, not the project assignment.
    pub fn highlights(&self, row: &Self) -> bool {
        self.environment == row.environment
            && self.repository == row.repository
            && self.host.eq_ignore_ascii_case(&row.host)
            && self.number == row.number
    }

    // Requests and intent use the project as well. A response from a different
    // project must not populate the current panel, even if the route highlights both.
    fn matches_request(&self, row: &Self) -> bool {
        self.environment == row.environment
            && self.project == row.project
            && self.host.eq_ignore_ascii_case(&row.host)
            && self.repository.eq_ignore_ascii_case(&row.repository)
            && self.number == row.number
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PaintedGroup<'a, T> {
    pub entries: &'a [T],
    pub full_count: usize,
}

pub fn first_paint<T>(groups: &[Vec<T>]) -> Vec<PaintedGroup<'_, T>> {
    let mut remaining = FIRST_PAINT_ROWS;
    groups
        .iter()
        .filter_map(|entries| {
            let limit = entries.len().min(remaining);
            remaining -= limit;
            (limit != 0).then(|| PaintedGroup {
                entries: &entries[..limit],
                full_count: entries.len(),
            })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct PanelRequest {
    pub target: RowTarget,
    sequence: u64,
}

#[derive(Default)]
pub struct PanelSelection {
    active: Option<PanelRequest>,
    last_sequence: u64,
}

impl PanelSelection {
    pub fn select(&mut self, target: RowTarget) -> PanelRequest {
        self.last_sequence = self
            .last_sequence
            .checked_add(1)
            .expect("panel request sequence exhausted");
        let next = PanelRequest {
            target,
            sequence: self.last_sequence,
        };
        self.active = Some(next.clone());
        next
    }

    pub fn clear(&mut self) {
        self.active = None;
    }

    pub fn accepts(&self, request: &PanelRequest, actual: &RowTarget) -> bool {
        self.active.as_ref().is_some_and(|active| {
            active.sequence == request.sequence
                && active.target.matches_request(&request.target)
                && active.target.matches_request(actual)
        })
    }
}

/// The current row intent. The UI supplies a monotonic clock and the actual
/// listed rows; background reads are emitted only after the T3 delay.
#[derive(Default)]
pub struct RowIntent {
    pending: Option<(RowTarget, u64)>,
    active: Option<RowTarget>,
}

impl RowIntent {
    pub fn intend(&mut self, target: RowTarget, now_ms: u64) {
        self.pending = Some((target, now_ms.saturating_add(INTENT_DELAY_MS)));
    }

    // A pointer leave keeps intent when the row still has focus, and a blur
    // keeps intent while the pointer is still over the row.
    pub fn leave(&mut self, target: &RowTarget, still_hovered_or_focused: bool) {
        if still_hovered_or_focused {
            return;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|(row, _)| row.matches_request(target))
        {
            self.pending = None;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|row| row.matches_request(target))
        {
            self.active = None;
        }
    }

    pub fn advance(&mut self, now_ms: u64, is_listed: impl Fn(&RowTarget) -> bool) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| !is_listed(active))
        {
            self.active = None;
        }
        let Some((row, deadline)) = self.pending.as_ref() else {
            return;
        };
        if !is_listed(row) {
            self.pending = None;
        } else if now_ms >= *deadline {
            self.active = self.pending.take().map(|(row, _)| row);
        }
    }

    pub fn active(&self) -> Option<&RowTarget> {
        self.active.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(environment: &str) -> RowTarget {
        RowTarget {
            environment: environment.into(),
            project: "project".into(),
            host: "github.com".into(),
            repository: "Team/Demo".into(),
            number: 17,
        }
    }

    #[test]
    fn list_highlight_is_environment_and_exact_repository_scoped() {
        let a = target("a");
        assert!(!a.highlights(&target("b")));
        let mut b = a.clone();
        b.host = "GitHub.com".into();
        b.project = "other".into();
        assert!(a.highlights(&b));
        b.repository = "team/Demo".into();
        assert!(!a.highlights(&b));
        let mut other_host = a.clone();
        other_host.host = "elsewhere.example".into();
        assert!(!a.highlights(&other_host));
        let mut other_number = a.clone();
        other_number.number = 18;
        assert!(!a.highlights(&other_number));
    }

    #[test]
    fn first_paint_shares_row_limit_and_preserves_full_group_counts() {
        let groups = vec![vec![], vec![1; 20], vec![2; 19], vec![3; 30]];
        let rows = first_paint(&groups);
        assert_eq!(
            rows.iter()
                .map(|group| (group.entries.len(), group.full_count))
                .collect::<Vec<_>>(),
            vec![(20, 20), (4, 19)],
        );
    }

    #[test]
    fn late_same_number_receipts_cannot_replace_the_active_project() {
        let mut selection = PanelSelection::default();
        let a = selection.select(target("a"));
        let b = selection.select(target("b"));
        assert!(!selection.accepts(&a, &a.target));
        assert!(!selection.accepts(&b, &a.target));
        assert!(selection.accepts(&b, &b.target));
        let mut other_project = b.target.clone();
        other_project.project = "different".into();
        assert!(!selection.accepts(&b, &other_project));
        selection.clear();
        assert!(!selection.accepts(&b, &b.target));
        let reopened = selection.select(target("b"));
        assert!(!selection.accepts(&b, &reopened.target));
        assert!(selection.accepts(&reopened, &b.target));
    }
}

#[cfg(test)]
mod intent_tests {
    use super::*;

    fn row(n: u64) -> RowTarget {
        RowTarget {
            environment: "local".into(),
            project: "demo".into(),
            host: "github.com".into(),
            repository: "Test/Demo".into(),
            number: n,
        }
    }

    #[test]
    fn rapid_pass_and_removed_rows_do_not_start_reads() {
        let mut intent = RowIntent::default();
        intent.intend(row(1), 0);
        intent.leave(&row(1), false);
        intent.intend(row(2), 75);
        intent.advance(224, |_| true);
        assert!(intent.active().is_none());
        intent.advance(225, |candidate| candidate.number == 1);
        assert!(intent.active().is_none());
        intent.advance(400, |_| true);
        assert!(intent.active().is_none());
    }

    #[test]
    fn sustained_focus_survives_pointer_exit_until_blur_or_removal() {
        let mut intent = RowIntent::default();
        intent.intend(row(17), 0);
        intent.leave(&row(17), true);
        intent.advance(149, |_| true);
        assert!(intent.active().is_none());
        intent.advance(150, |_| true);
        assert_eq!(intent.active(), Some(&row(17)));
        intent.leave(&row(999), false);
        assert_eq!(intent.active(), Some(&row(17)));
        intent.advance(151, |_| false);
        assert!(intent.active().is_none());
    }
}
