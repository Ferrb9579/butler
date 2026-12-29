//! Searches of the pull request and issue lists that were saved under a name.
//! Pinned T3 SavedViewsMenu.tsx.

use crate::{issues, pull_requests};
use serde::{Deserialize, Serialize};

pub const NAME_LIMIT: usize = 80;

/// `F` is what a list can be narrowed by, apart from the words.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedView<F> {
    pub name: String,
    pub search: String,
    #[serde(flatten)]
    pub filters: F,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PullRequestFilters {
    pub shown: pull_requests::Shown,
    pub sort: pull_requests::Sort,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct IssueFilters {
    pub shown: issues::Shown,
}

/// A view with a name that is taken changes the one that has it. False when
/// the name cannot be used.
pub fn save<F>(views: &mut Vec<SavedView<F>>, mut view: SavedView<F>) -> bool {
    view.name = view.name.trim().to_owned();
    if view.name.is_empty() || view.name.chars().count() > NAME_LIMIT {
        return false;
    }
    match views.iter_mut().find(|old| old.name == view.name) {
        Some(old) => *old = view,
        None => views.push(view),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_keeps_its_name_once_and_is_read_back() {
        let view = |name: &str, search: &str| SavedView {
            name: name.into(),
            search: search.into(),
            filters: IssueFilters {
                shown: issues::Shown::Closed,
            },
        };
        let mut views = Vec::new();
        assert!(!save(&mut views, view("  ", "a")));
        assert!(!save(&mut views, view(&"x".repeat(81), "a")));
        assert!(save(&mut views, view(" Mine ", "a")));
        assert!(save(&mut views, view("Mine", "b")));
        assert_eq!(views, [view("Mine", "b")]);
        let text = serde_json::to_string(&views).unwrap();
        assert_eq!(text, r#"[{"name":"Mine","search":"b","shown":"closed"}]"#);
        assert_eq!(serde_json::from_str::<Vec<_>>(&text).ok(), Some(views));
    }
}
