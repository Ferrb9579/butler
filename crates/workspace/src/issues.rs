//! Reads and acts on GitHub issues with the user's own `gh`, for the Issues
//! page. Pinned T3 IssuesPage.tsx and issueList.logic.ts.

use crate::{
    git_actions::{ActionError, Runner},
    pull_request_query::Filters,
    pull_requests::{Actor, Label, Remark, Reply, hosted, unreadable},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FIELDS: &str = "number,title,url,state,author,assignees,labels,updatedAt";
const DETAIL_FIELDS: &str =
    "number,title,url,state,author,assignees,labels,updatedAt,body,comments";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shown {
    All,
    #[default]
    Open,
    Closed,
}

impl Shown {
    pub const ALL: [Self; 3] = [Self::All, Self::Open, Self::Closed];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Open => "Open",
            Self::Closed => "Closed",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: State,
    #[serde(default)]
    pub author: Actor,
    #[serde(default)]
    pub assignees: Vec<Actor>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub project: PathBuf,
    pub project_title: String,
    pub issue: Issue,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Listing {
    pub viewer: Option<String>,
    pub entries: Vec<Entry>,
    pub problems: Vec<String>,
    pub hosted: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Assigned,
    Authored,
    Others,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::Assigned, Self::Authored, Self::Others];

    pub fn label(self) -> &'static str {
        match self {
            Self::Assigned => "Assigned to you",
            Self::Authored => "Authored",
            Self::Others => "Others",
        }
    }
}

impl Listing {
    pub fn group(&self, entry: &Entry) -> Group {
        let Some(viewer) = &self.viewer else {
            return Group::Others;
        };
        let me = |actor: &Actor| actor.login.eq_ignore_ascii_case(viewer);
        if entry.issue.assignees.iter().any(me) {
            Group::Assigned
        } else if me(&entry.issue.author) {
            Group::Authored
        } else {
            Group::Others
        }
    }

    pub fn matching(&self, text: &str, filters: &Filters) -> Vec<&Entry> {
        let words = text.to_lowercase();
        let words = words.split_whitespace().collect::<Vec<_>>();
        self.entries
            .iter()
            .filter(|entry| {
                let issue = &entry.issue;
                let place = format!(
                    "#{} {} {} {}",
                    issue.number, issue.title, issue.author.login, entry.project_title
                )
                .to_lowercase();
                words.iter().all(|word| place.contains(word))
                    && filters.fits(&issue.author.login, &issue.labels, self.viewer.as_deref())
            })
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Detail {
    #[serde(flatten)]
    pub issue: Issue,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    comments: Vec<Remark>,
}

impl Detail {
    pub fn conversation(&self) -> Vec<Reply> {
        self.comments
            .iter()
            .map(|comment| comment.said("commented"))
            .collect()
    }

    /// The first message of a thread that works on it.
    pub fn prompt(&self) -> String {
        format!(
            "Work on issue #{}: {}\n{}\n\n{}",
            self.issue.number,
            self.issue.title,
            self.issue.url,
            self.body.trim()
        )
        .trim_end()
        .to_owned()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Act {
    Close,
    Reopen,
    Comment(String),
}

impl Runner {
    pub fn issues(&self, shown: Shown) -> Result<Vec<Issue>, ActionError> {
        let state = shown.label().to_lowercase();
        let said = self.github(
            &[
                "issue", "list", "--state", &state, "--limit", "50", "--json", FIELDS,
            ],
            None,
        )?;
        let mut found = serde_json::from_str::<Vec<Issue>>(&said).map_err(unreadable)?;
        found.retain(|issue| issue.url.starts_with("https://"));
        Ok(found)
    }

    pub fn issue_detail(&self, number: u64) -> Result<Detail, ActionError> {
        let said = self.github(
            &[
                "issue",
                "view",
                &number.to_string(),
                "--json",
                DETAIL_FIELDS,
            ],
            None,
        )?;
        serde_json::from_str::<Detail>(&said).map_err(unreadable)
    }

    pub fn act_on_issue(&self, number: u64, act: &Act) -> Result<(), ActionError> {
        let number = number.to_string();
        match act {
            Act::Close => self.github(&["issue", "close", &number], None),
            Act::Reopen => self.github(&["issue", "reopen", &number], None),
            Act::Comment(body) => self.github(
                &["issue", "comment", &number, "--body-file", "-"],
                Some(body.as_bytes()),
            ),
        }
        .map(drop)
    }
}

/// Reads every project's issues at the same time.
pub fn list(projects: Vec<(PathBuf, String, Runner)>, shown: Shown) -> Listing {
    let read = hosted(projects, |runner| runner.issues(shown));
    let mut listing = Listing {
        viewer: read.viewer,
        entries: read
            .found
            .into_iter()
            .map(|(project, project_title, issue)| Entry {
                project,
                project_title,
                issue,
            })
            .collect(),
        problems: read.problems,
        hosted: read.hosted,
    };
    listing
        .entries
        .sort_by(|a, b| b.issue.updated_at.cmp(&a.issue.updated_at));
    listing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pull_request_query::parse;

    #[test]
    fn issues_are_grouped_and_searched_by_people_and_labels() {
        let issue = |number: u64, author: &str, assignee: &str, label: &str| {
            Entry {
            project: "/p".into(),
            project_title: "p".into(),
            issue: serde_json::from_value(serde_json::json!({
                "number": number, "title": format!("Issue {number}"), "url": "https://x", "state": "OPEN",
                "author": {"login": author}, "assignees": [{"login": assignee}], "labels": [{"name": label}],
            }))
            .unwrap(),
        }
        };
        let listing = Listing {
            viewer: Some("me".into()),
            entries: vec![
                issue(1, "ann", "Me", "bug"),
                issue(2, "me", "bob", "docs"),
                issue(3, "bob", "ann", "bug"),
            ],
            ..Listing::default()
        };
        let groups = listing.entries.iter().map(|entry| listing.group(entry));
        assert_eq!(
            groups.collect::<Vec<_>>(),
            [Group::Assigned, Group::Authored, Group::Others]
        );
        let find = |text: &str| {
            let query = parse(text);
            let found = listing.matching(&query.text, &query.filters);
            found
                .iter()
                .map(|entry| entry.issue.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(find("label:bug"), [1, 3]);
        assert_eq!(find("author:@me"), [2]);
        assert_eq!(find("#3 bob"), [3]);
    }

    #[test]
    fn a_thread_can_start_from_an_issue() {
        let detail: Detail = serde_json::from_str(
            r#"{"number":4,"title":"Queue stops","url":"https://github.com/o/r/issues/4","state":"OPEN",
            "body":" It hangs. ","comments":[{"author":{"login":"ann"},"body":"Same here","createdAt":"2026-01-01T00:00:00Z"}]}"#,
        )
        .unwrap();
        assert_eq!(
            detail.prompt(),
            "Work on issue #4: Queue stops\nhttps://github.com/o/r/issues/4\n\nIt hangs."
        );
        assert_eq!(detail.conversation()[0].author, "ann");
    }
}
