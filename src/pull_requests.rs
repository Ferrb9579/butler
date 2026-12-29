//! Reads and acts on GitHub pull requests with the user's own `gh`, for the
//! Pull requests page. Pinned T3 pullRequestList.logic.ts and
//! PullRequestDetailPanel.tsx.

use crate::{
    git_actions::{ActionError, Runner},
    pull_request_host::Repository,
    pull_request_query::{Checks as CheckFilter, Draft, Filters, Review as ReviewFilter},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

const LISTED: &str = "50";
const LIST_FIELDS: &str = "number,title,url,state,isDraft,author,baseRefName,headRefName,labels,reviewDecision,reviewRequests,statusCheckRollup,additions,deletions,updatedAt,createdAt,mergeable";
const DETAIL_FIELDS: &str = "number,title,url,state,isDraft,author,baseRefName,headRefName,labels,reviewDecision,reviewRequests,statusCheckRollup,additions,deletions,updatedAt,createdAt,body,mergeable,headRefOid,mergeStateStatus,files,comments,reviews";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Open,
    Closed,
    Merged,
}

/// Pull requests that build on each other, the lowest first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stack {
    pub number: u64,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layer {
    pub number: u64,
    pub title: String,
    pub branch: String,
    pub state: State,
    pub is_draft: bool,
}

#[derive(Deserialize)]
struct RawStack {
    number: u64,
    #[serde(default)]
    pull_requests: Vec<RawLayer>,
}

#[derive(Deserialize)]
struct RawLayer {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    draft: bool,
    head: Head,
    state: Option<String>,
    merged_at: Option<String>,
}

#[derive(Deserialize)]
struct Head {
    #[serde(rename = "ref")]
    name: String,
}

impl From<RawStack> for Stack {
    fn from(raw: RawStack) -> Self {
        let layers = raw.pull_requests.into_iter().map(|layer| Layer {
            number: layer.number,
            title: if layer.title.is_empty() {
                layer.head.name.clone()
            } else {
                layer.title
            },
            branch: layer.head.name,
            state: if layer.merged_at.is_some() {
                State::Merged
            } else if layer
                .state
                .is_some_and(|state| state.eq_ignore_ascii_case("closed"))
            {
                State::Closed
            } else {
                State::Open
            },
            is_draft: layer.draft,
        });
        Self {
            number: raw.number,
            layers: layers.collect(),
        }
    }
}

impl Stack {
    /// Where a pull request stands in it, from one.
    pub fn position(&self, number: u64) -> Option<usize> {
        let place = self.layers.iter().position(|layer| layer.number == number);
        place.map(|place| place + 1)
    }
}

/// Which ones the list shows.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shown {
    All,
    #[default]
    Open,
    Closed,
    Merged,
}

impl Shown {
    pub const ALL: [Self; 4] = [Self::All, Self::Open, Self::Closed, Self::Merged];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::Merged => "Merged",
        }
    }

    fn argument(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Merged => "merged",
        }
    }

    fn holds(self, state: State) -> bool {
        match self {
            Self::All => true,
            Self::Open => state == State::Open,
            Self::Closed => state == State::Closed,
            Self::Merged => state == State::Merged,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
pub struct Actor {
    #[serde(default)]
    pub login: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Label {
    pub name: String,
}

/// A person or a team that was asked to review.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default)]
struct Reviewer {
    login: Option<String>,
    name: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Decision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

/// `gh` writes "no decision" as an empty string.
fn decision<'de, D: Deserializer<'de>>(raw: D) -> Result<Option<Decision>, D::Error> {
    let raw = Option::<String>::deserialize(raw)?;
    Ok(match raw.as_deref() {
        Some("APPROVED") => Some(Decision::Approved),
        Some("CHANGES_REQUESTED") => Some(Decision::ChangesRequested),
        Some("REVIEW_REQUIRED") => Some(Decision::ReviewRequired),
        _ => None,
    })
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CheckState {
    Failing,
    Pending,
    Passing,
}

/// Either a check run or the older commit status.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Check {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    details_url: Option<String>,
    target_url: Option<String>,
}

impl Check {
    pub fn title(&self) -> &str {
        self.name
            .as_deref()
            .or(self.context.as_deref())
            .unwrap_or("Check")
    }

    pub fn state(&self) -> CheckState {
        let said = self
            .state
            .as_deref()
            .or(self.conclusion.as_deref().filter(|said| !said.is_empty()));
        match said {
            Some("SUCCESS" | "NEUTRAL" | "SKIPPED") => CheckState::Passing,
            Some("PENDING" | "EXPECTED") | None => CheckState::Pending,
            Some(_) => CheckState::Failing,
        }
    }

    pub fn url(&self) -> Option<&str> {
        self.details_url
            .as_deref()
            .or(self.target_url.as_deref())
            .filter(|url| url.starts_with("https://"))
    }
}

/// The worst state that any check is in.
pub fn overall(checks: &[Check]) -> Option<CheckState> {
    checks.iter().map(Check::state).min()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: State,
    pub is_draft: bool,
    #[serde(default)]
    pub author: Actor,
    pub base_ref_name: String,
    pub head_ref_name: String,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default, deserialize_with = "decision")]
    pub review_decision: Option<Decision>,
    #[serde(default)]
    review_requests: Vec<Reviewer>,
    #[serde(default, rename = "statusCheckRollup")]
    pub checks: Vec<Check>,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    mergeable: String,
}

impl Summary {
    fn conflicts(&self) -> bool {
        self.mergeable == "CONFLICTING"
    }

    fn size(&self) -> u64 {
        self.additions + self.deletions
    }

    /// Who was asked for a review. Teams are not listed.
    pub fn reviewers(&self) -> impl Iterator<Item = &str> {
        self.review_requests
            .iter()
            .filter_map(|reviewer| reviewer.login.as_deref())
    }
}

/// One row, and the project it was found through.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub project: PathBuf,
    pub project_title: String,
    pub request: Summary,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Listing {
    pub viewer: Option<String>,
    pub entries: Vec<Entry>,
    /// Projects that could not be read, with the reason.
    pub problems: Vec<String>,
    /// Whether any project is on GitHub at all.
    pub hosted: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Authored,
    ReviewRequested,
    Others,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::Authored, Self::ReviewRequested, Self::Others];

    pub fn label(self) -> &'static str {
        match self {
            Self::Authored => "Authored",
            Self::ReviewRequested => "Review requested",
            Self::Others => "Others",
        }
    }
}

impl Filters {
    /// The part of a search that is about people and labels.
    pub(crate) fn fits(&self, author: &str, labels: &[Label], viewer: Option<&str>) -> bool {
        let labeled = |wanted: &String| {
            labels
                .iter()
                .any(|label| label.name.eq_ignore_ascii_case(wanted))
        };
        self.labels.iter().all(|group| group.iter().any(labeled))
            && !self.excluded_labels.iter().any(labeled)
            && self.author.as_ref().is_none_or(|wanted| {
                let wanted = wanted.trim_start_matches('@');
                let wanted = if wanted.eq_ignore_ascii_case("me") {
                    viewer.unwrap_or(wanted)
                } else {
                    wanted
                };
                author.eq_ignore_ascii_case(wanted)
            })
    }
}

impl Listing {
    pub fn group(&self, entry: &Entry) -> Group {
        let Some(viewer) = &self.viewer else {
            return Group::Others;
        };
        let request = &entry.request;
        if request.author.login.eq_ignore_ascii_case(viewer) {
            Group::Authored
        } else if request.review_requests.iter().any(|reviewer| {
            reviewer
                .login
                .as_ref()
                .is_some_and(|login| login.eq_ignore_ascii_case(viewer))
        }) {
            Group::ReviewRequested
        } else {
            Group::Others
        }
    }

    /// What the search field asks for, newest first.
    pub fn matching(&self, text: &str, filters: &Filters) -> Vec<&Entry> {
        let words = text.to_lowercase();
        let words = words.split_whitespace().collect::<Vec<_>>();
        self.entries
            .iter()
            .filter(|entry| {
                let request = &entry.request;
                let place = format!(
                    "#{} {} {} {} {}",
                    request.number,
                    request.title,
                    request.head_ref_name,
                    request.author.login,
                    entry.project_title
                )
                .to_lowercase();
                words.iter().all(|word| place.contains(word)) && self.passes(request, filters)
            })
            .collect()
    }

    fn passes(&self, request: &Summary, filters: &Filters) -> bool {
        filters.fits(
            &request.author.login,
            &request.labels,
            self.viewer.as_deref(),
        ) && filters
            .draft
            .is_none_or(|draft| request.is_draft == (draft == Draft::Only))
            && filters.review.is_none_or(|review| {
                request.review_decision
                    == match review {
                        ReviewFilter::Approved => Some(Decision::Approved),
                        ReviewFilter::ChangesRequested => Some(Decision::ChangesRequested),
                        ReviewFilter::Required => Some(Decision::ReviewRequired),
                        ReviewFilter::None => None,
                    }
            })
            && filters.checks.is_none_or(|checks| {
                overall(&request.checks)
                    == Some(match checks {
                        CheckFilter::Passing => CheckState::Passing,
                        CheckFilter::Failing => CheckState::Failing,
                    })
            })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct ChangedFile {
    pub path: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Remark {
    author: Actor,
    body: String,
    created_at: Option<String>,
    submitted_at: Option<String>,
    state: Option<String>,
}

impl Remark {
    pub(crate) fn said(&self, did: &'static str) -> Reply {
        Reply {
            author: self.author.login.clone(),
            did,
            body: self.body.clone(),
            at: self
                .created_at
                .clone()
                .or_else(|| self.submitted_at.clone())
                .unwrap_or_default(),
        }
    }
}

/// A comment or a review, in the order they were made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reply {
    pub author: String,
    pub did: &'static str,
    pub body: String,
    pub at: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    #[serde(flatten)]
    pub summary: Summary,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    head_ref_oid: String,
    #[serde(default)]
    merge_state_status: String,
    #[serde(default)]
    pub files: Vec<ChangedFile>,
    #[serde(default)]
    comments: Vec<Remark>,
    #[serde(default)]
    reviews: Vec<Remark>,
}

impl Detail {
    /// Why it cannot be merged now, if GitHub says so.
    pub fn blocked(&self) -> Option<String> {
        if self.summary.is_draft {
            Some("This pull request is still a draft.".into())
        } else if self.summary.conflicts() {
            Some(format!(
                "This branch has conflicts with {}.",
                self.summary.base_ref_name
            ))
        } else if self.merge_state_status == "BLOCKED" {
            Some("GitHub blocks merging until its rules are met.".into())
        } else {
            None
        }
    }

    /// Whether GitHub could merge it by itself later.
    pub fn waits(&self) -> bool {
        matches!(
            self.merge_state_status.as_str(),
            "BLOCKED" | "UNSTABLE" | "BEHIND"
        ) && !self.summary.conflicts()
    }

    /// The first message of a thread that works on it.
    pub fn prompt(&self) -> String {
        format!(
            "Work on pull request #{}: {}\n{}\nIts branch is {}.",
            self.summary.number, self.summary.title, self.summary.url, self.summary.head_ref_name
        )
    }

    /// The commit that a comment on a line is about.
    pub fn commit(&self) -> &str {
        &self.head_ref_oid
    }

    pub fn conversation(&self) -> Vec<Reply> {
        let mut replies = self
            .comments
            .iter()
            .map(|comment| comment.said("commented"))
            .collect::<Vec<_>>();
        replies.extend(self.reviews.iter().filter_map(|review| {
            let did = match review.state.as_deref()? {
                "APPROVED" => "approved these changes",
                "CHANGES_REQUESTED" => "requested changes",
                "DISMISSED" => "had a review dismissed",
                // An empty one only holds comments on lines.
                "COMMENTED" if !review.body.trim().is_empty() => "reviewed",
                _ => return None,
            };
            Some(review.said(did))
        }));
        // GitHub's times sort as text.
        replies.sort_by(|a, b| a.at.cmp(&b.at));
        replies
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Method {
    #[default]
    Squash,
    Merge,
    Rebase,
}

impl Method {
    pub const ALL: [Self; 3] = [Self::Squash, Self::Merge, Self::Rebase];

    pub fn label(self) -> &'static str {
        match self {
            Self::Squash => "Squash and merge",
            Self::Merge => "Create a merge commit",
            Self::Rebase => "Rebase and merge",
        }
    }
}

/// A search of the list that has a name.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedView {
    pub name: String,
    pub search: String,
    pub shown: Shown,
    pub sort: Sort,
}

/// The order inside each group. Pinned T3 pullRequestListOptions.ts and
/// sortPullRequestGroups.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Sort {
    #[default]
    Ready,
    Blocked,
    Updated,
    Newest,
    Oldest,
    Largest,
    Smallest,
}

impl Sort {
    pub const ALL: [Self; 7] = [
        Self::Ready,
        Self::Blocked,
        Self::Updated,
        Self::Newest,
        Self::Oldest,
        Self::Largest,
        Self::Smallest,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Merge readiness",
            Self::Blocked => "Blocked on me",
            Self::Updated => "Recently updated",
            Self::Newest => "Newest shown",
            Self::Oldest => "Oldest shown",
            Self::Largest => "Largest shown",
            Self::Smallest => "Smallest shown",
        }
    }

    /// `entries` are one group's, most recently updated first.
    pub fn arrange(self, group: Group, searched: bool, entries: &mut [&Entry]) {
        let approved = |request: &Summary| {
            overall(&request.checks) == Some(CheckState::Passing)
                && request.review_decision == Some(Decision::Approved)
        };
        // Sorting is stable, so equal ones stay in the order of their update.
        match self {
            Self::Ready | Self::Blocked if searched => {}
            Self::Updated => {}
            Self::Ready => entries.sort_by_key(|entry| {
                let request = &entry.request;
                let tier = if request.conflicts() {
                    4
                } else if request.state != State::Open {
                    3
                } else if request.is_draft {
                    2
                } else if approved(request) {
                    0
                } else if overall(&request.checks) == Some(CheckState::Passing) {
                    1
                } else {
                    2
                };
                (tier, request.size() == 0, request.size())
            }),
            Self::Blocked => entries.sort_by_key(|entry| {
                let request = &entry.request;
                match group {
                    Group::Others => 0,
                    Group::ReviewRequested => u8::from(request.state != State::Open),
                    Group::Authored if request.state != State::Open => 6,
                    Group::Authored if request.conflicts() => 0,
                    Group::Authored
                        if request.review_decision == Some(Decision::ChangesRequested) =>
                    {
                        1
                    }
                    Group::Authored if overall(&request.checks) == Some(CheckState::Failing) => 2,
                    Group::Authored if request.is_draft => 3,
                    Group::Authored if approved(request) => 5,
                    Group::Authored => 4,
                }
            }),
            // GitHub's times sort as text.
            Self::Newest => {
                entries.sort_by(|a, b| b.request.created_at.cmp(&a.request.created_at));
            }
            Self::Oldest => {
                entries.sort_by(|a, b| a.request.created_at.cmp(&b.request.created_at));
            }
            Self::Largest => entries.sort_by_key(|entry| std::cmp::Reverse(entry.request.size())),
            Self::Smallest => {
                entries.sort_by_key(|entry| (entry.request.size() == 0, entry.request.size()))
            }
        }
    }
}

/// A line of a pull request's patch.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Spot {
    pub path: String,
    pub line: u64,
    /// The file as it was, for a removed line.
    pub before: bool,
}

/// A conversation on one line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thread {
    id: String,
    first: u64,
    pub path: String,
    /// None once the line is no longer in the patch.
    pub spot: Option<Spot>,
    pub resolved: bool,
    pub replies: Vec<Reply>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThread {
    id: String,
    is_resolved: bool,
    path: String,
    line: Option<u64>,
    diff_side: Option<String>,
    comments: Nodes<RawNote>,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawNote {
    database_id: Option<u64>,
    // A deleted account has none.
    author: Option<Actor>,
    body: String,
    created_at: String,
}

impl RawThread {
    fn read(self) -> Option<Thread> {
        let notes = self.comments.nodes;
        let before = self.diff_side.as_deref() == Some("LEFT");
        Some(Thread {
            id: self.id,
            first: notes.first()?.database_id?,
            spot: self.line.map(|line| Spot {
                path: self.path.clone(),
                line,
                before,
            }),
            path: self.path,
            resolved: self.is_resolved,
            replies: notes
                .into_iter()
                .map(|note| Reply {
                    author: note.author.map(|author| author.login).unwrap_or_default(),
                    did: "commented",
                    body: note.body,
                    at: note.created_at,
                })
                .collect(),
        })
    }
}

const THREADS: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){reviewThreads(first:100){nodes{id isResolved path line diffSide comments(first:50){nodes{databaseId author{login} body createdAt}}}}}}}";
const RESOLVE: &str = "mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{id}}}";
const UNRESOLVE: &str =
    "mutation($id:ID!){unresolveReviewThread(input:{threadId:$id}){thread{id}}}";

/// What a pull request here can be given.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Choices {
    pub labels: Vec<String>,
    pub people: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Act {
    Merge(Method),
    MergeWhenReady(Method),
    Label {
        name: String,
        on: bool,
    },
    Reviewer {
        login: String,
        on: bool,
    },
    /// A new conversation on a line of this commit.
    Note {
        at: Spot,
        commit: String,
        body: String,
    },
    Answer {
        thread: Thread,
        body: String,
    },
    Resolve {
        thread: Thread,
        resolved: bool,
    },
    /// Switch the project's own folder to the branch.
    CheckOut,
    Close,
    Reopen,
    Ready,
    Draft,
    Comment(String),
    Approve(String),
    RequestChanges(String),
}

/// A pull request's patch, one piece for each changed file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Changes(BTreeMap<String, String>);

impl Changes {
    fn split(patch: &str) -> Self {
        let mut files = BTreeMap::new();
        let mut piece = String::new();
        // Lines inside a hunk start with a space, plus or minus, so this
        // heading can only be a new file.
        for line in patch.split_inclusive('\n') {
            if line.starts_with("diff --git ") {
                Self::keep(&mut files, std::mem::take(&mut piece));
            }
            piece.push_str(line);
        }
        Self::keep(&mut files, piece);
        Self(files)
    }

    fn keep(files: &mut BTreeMap<String, String>, mut piece: String) {
        let head = || piece.lines().take_while(|line| !line.starts_with("@@ "));
        let named = |prefix: &str| {
            head()
                .find_map(|line| line.strip_prefix(prefix))
                .map(|path| path.trim_end_matches('\t').to_owned())
        };
        let path = named("+++ b/")
            .or_else(|| named("--- a/"))
            .or_else(|| named("rename to "))
            // Empty and binary files name themselves only in the heading.
            .or_else(|| Some(named("diff --git a/")?.split_once(" b/")?.0.to_owned()));
        if let Some(path) = path {
            if !piece.ends_with('\n') {
                piece.push('\n');
            }
            files.insert(path, piece);
        }
    }

    pub fn file(&self, path: &str) -> Option<&str> {
        self.0.get(path).map(String::as_str)
    }
}

impl Runner {
    /// The GitHub repository that `origin`, or the only remote, stands for.
    pub fn repository(&self) -> Option<Repository> {
        let name = self.remote()?;
        let url = self.git(["remote", "get-url", &name]).ok()?;
        Repository::from_remote(url.trim())
    }

    pub fn viewer(&self) -> Option<String> {
        self.github(&["api", "user", "--jq", ".login"], None)
            .ok()
            .filter(|login| !login.is_empty())
    }

    pub fn pull_requests(&self, shown: Shown) -> Result<Vec<Summary>, ActionError> {
        let said = self.github(
            &[
                "pr",
                "list",
                "--state",
                shown.argument(),
                "--limit",
                LISTED,
                "--json",
                LIST_FIELDS,
            ],
            None,
        )?;
        let mut found = serde_json::from_str::<Vec<Summary>>(&said).map_err(unreadable)?;
        // "closed" also gives the merged ones.
        found.retain(|request| shown.holds(request.state) && request.url.starts_with("https://"));
        Ok(found)
    }

    pub fn pull_request_detail(&self, number: u64) -> Result<Detail, ActionError> {
        let said = self.github(
            &["pr", "view", &number.to_string(), "--json", DETAIL_FIELDS],
            None,
        )?;
        serde_json::from_str::<Detail>(&said).map_err(unreadable)
    }

    pub fn pull_request_changes(&self, number: u64) -> Result<Changes, ActionError> {
        self.github(
            &["pr", "diff", &number.to_string(), "--color", "never"],
            None,
        )
        .map(|patch| Changes::split(&patch))
    }

    /// The conversations on lines, in the order they began.
    pub fn pull_request_threads(&self, number: u64) -> Result<Vec<Thread>, ActionError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Pull {
            review_threads: Nodes<RawThread>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            pull_request: Pull,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        #[derive(Deserialize)]
        struct Answer {
            data: Data,
        }
        let repository = self.repository().ok_or(ActionError::NoGitHub)?;
        let said = self.github(
            &[
                "api",
                "graphql",
                "-f",
                &format!("query={THREADS}"),
                "-f",
                &format!("owner={}", repository.owner()),
                "-f",
                &format!("name={}", repository.name()),
                "-F",
                &format!("number={number}"),
            ],
            None,
        )?;
        let answer = serde_json::from_str::<Answer>(&said).map_err(unreadable)?;
        let found = answer.data.repository.pull_request.review_threads.nodes;
        Ok(found.into_iter().filter_map(RawThread::read).collect())
    }

    /// The stack that holds a pull request. Many repositories have none, and
    /// many hosts do not know stacks, so an error means the same.
    pub fn pull_request_stack(&self, number: u64) -> Option<Stack> {
        let place = format!("repos/{}/stacks", self.repository()?.slug());
        let ask = |path: &str| self.github(&["api", path], None).ok();
        let found = ask(&format!("{place}?pull_request={number}"))?;
        let found = serde_json::from_str::<Vec<RawStack>>(&found).ok()?;
        let brief = found.into_iter().next()?;
        // The list leaves out titles.
        let full = ask(&format!("{place}/{}", brief.number))
            .and_then(|said| serde_json::from_str::<RawStack>(&said).ok());
        Some(full.unwrap_or(brief).into())
    }

    /// The repository's labels and the people who can review.
    pub fn pull_request_choices(&self) -> Result<Choices, ActionError> {
        let repository = self.repository().ok_or(ActionError::NoGitHub)?;
        let list = |what: &str, field: &str| {
            let said = self.github(
                &[
                    "api",
                    &format!("repos/{}/{what}?per_page=100", repository.slug()),
                    "--jq",
                    &format!(".[].{field}"),
                ],
                None,
            )?;
            Ok::<_, ActionError>(said.lines().map(str::to_owned).collect::<Vec<_>>())
        };
        Ok(Choices {
            labels: list("labels", "name")?,
            people: list("assignees", "login")?,
        })
    }

    /// The acts that `gh pr` has no command for.
    fn act_through_api(&self, number: u64, act: &Act) -> Option<Result<(), ActionError>> {
        let post = |path: String, body: serde_json::Value| {
            let Some(repository) = self.repository() else {
                return Err(ActionError::NoGitHub);
            };
            let place = format!("repos/{}/pulls/{number}/{path}", repository.slug());
            self.github(
                &["api", &place, "--method", "POST", "--input", "-"],
                Some(body.to_string().as_bytes()),
            )
            .map(drop)
        };
        Some(match act {
            Act::Note { at, commit, body } => post(
                "comments".into(),
                serde_json::json!({
                    "body": body,
                    "commit_id": commit,
                    "path": at.path,
                    "line": at.line,
                    "side": if at.before { "LEFT" } else { "RIGHT" },
                }),
            ),
            Act::Answer { thread, body } => post(
                format!("comments/{}/replies", thread.first),
                serde_json::json!({ "body": body }),
            ),
            Act::Resolve { thread, resolved } => {
                let query = if *resolved { RESOLVE } else { UNRESOLVE };
                let (query, id) = (format!("query={query}"), format!("id={}", thread.id));
                self.github(&["api", "graphql", "-f", &query, "-f", &id], None)
                    .map(drop)
            }
            _ => return None,
        })
    }

    pub fn act_on_pull_request(&self, number: u64, act: &Act) -> Result<(), ActionError> {
        if let Some(done) = self.act_through_api(number, act) {
            return done;
        }
        let number = number.to_string();
        let (arguments, body): (&[&str], Option<&str>) = match act {
            Act::Merge(Method::Squash) => (&["merge", &number, "--squash"], None),
            Act::Merge(Method::Merge) => (&["merge", &number, "--merge"], None),
            Act::Merge(Method::Rebase) => (&["merge", &number, "--rebase"], None),
            Act::MergeWhenReady(method) => (
                match method {
                    Method::Squash => &["merge", &number, "--auto", "--squash"],
                    Method::Merge => &["merge", &number, "--auto", "--merge"],
                    Method::Rebase => &["merge", &number, "--auto", "--rebase"],
                },
                None,
            ),
            Act::Label { name, on: true } => {
                (&["edit", &number, "--add-label", &listed(name)], None)
            }
            Act::Label { name, on: false } => {
                (&["edit", &number, "--remove-label", &listed(name)], None)
            }
            Act::Reviewer { login, on: true } => {
                (&["edit", &number, "--add-reviewer", login], None)
            }
            Act::Reviewer { login, on: false } => {
                (&["edit", &number, "--remove-reviewer", login], None)
            }
            Act::CheckOut => (&["checkout", &number], None),
            Act::Note { .. } | Act::Answer { .. } | Act::Resolve { .. } => {
                unreachable!("these go through the API")
            }
            Act::Close => (&["close", &number], None),
            Act::Reopen => (&["reopen", &number], None),
            Act::Ready => (&["ready", &number], None),
            Act::Draft => (&["ready", &number, "--undo"], None),
            Act::Comment(body) => (&["comment", &number, "--body-file", "-"], Some(body)),
            Act::Approve(body) if body.trim().is_empty() => {
                (&["review", &number, "--approve"], None)
            }
            Act::Approve(body) => (
                &["review", &number, "--approve", "--body-file", "-"],
                Some(body),
            ),
            Act::RequestChanges(body) => (
                &["review", &number, "--request-changes", "--body-file", "-"],
                Some(body),
            ),
        };
        let mut words = vec!["pr"];
        words.extend(arguments);
        self.github(&words, body.map(str::as_bytes)).map(drop)
    }
}

/// `gh` reads a list with commas there, so a name with one is quoted.
fn listed(name: &str) -> String {
    if name.contains([',', '"']) {
        format!("\"{}\"", name.replace('"', "\"\""))
    } else {
        name.to_owned()
    }
}

pub(crate) fn unreadable(_: serde_json::Error) -> ActionError {
    ActionError::Command(
        "GitHub CLI gave an answer that Butler cannot read. Updating gh may help.".into(),
    )
}

pub(crate) struct Hosted<T> {
    pub viewer: Option<String>,
    pub found: Vec<(PathBuf, String, T)>,
    pub problems: Vec<String>,
    pub hosted: bool,
}

/// Reads every project's GitHub repository at the same time. Two projects on
/// one repository count once.
pub(crate) fn hosted<T: Send>(
    projects: Vec<(PathBuf, String, Runner)>,
    read: impl Fn(&Runner) -> Result<Vec<T>, ActionError> + Sync,
) -> Hosted<T> {
    let mut seen = BTreeSet::new();
    let projects = projects
        .into_iter()
        .filter(|(_, _, runner)| {
            runner
                .repository()
                .is_some_and(|repository| seen.insert(repository.slug().to_lowercase()))
        })
        .collect::<Vec<_>>();
    let mut all = Hosted {
        viewer: None,
        found: Vec::new(),
        problems: Vec::new(),
        hosted: !projects.is_empty(),
    };
    std::thread::scope(|scope| {
        let viewer = projects
            .first()
            .map(|(_, _, runner)| scope.spawn(move || runner.viewer()));
        let read = &read;
        let reads = projects
            .iter()
            .map(|project| (project, scope.spawn(move || read(&project.2))))
            .collect::<Vec<_>>();
        for ((root, title, _), reading) in reads {
            match reading.join() {
                Ok(Ok(found)) => all.found.extend(
                    found
                        .into_iter()
                        .map(|item| (root.clone(), title.clone(), item)),
                ),
                Ok(Err(error)) => all.problems.push(format!("{title}: {error}")),
                Err(_) => all
                    .problems
                    .push(format!("{title}: The read stopped early.")),
            }
        }
        all.viewer = viewer.and_then(|viewer| viewer.join().ok().flatten());
    });
    all
}

/// Every project's pull requests, newest first.
pub fn list(projects: Vec<(PathBuf, String, Runner)>, shown: Shown) -> Listing {
    let read = hosted(projects, |runner| runner.pull_requests(shown));
    let mut listing = Listing {
        viewer: read.viewer,
        entries: read
            .found
            .into_iter()
            .map(|(project, project_title, request)| Entry {
                project,
                project_title,
                request,
            })
            .collect(),
        problems: read.problems,
        hosted: read.hosted,
    };
    listing
        .entries
        .sort_by(|a, b| b.request.updated_at.cmp(&a.request.updated_at));
    listing
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_patch_is_split_by_file_whatever_its_lines_say() {
        let one = "diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-diff --git a/x b/x\n+++ b/fake\n";
        let gone = "diff --git a/old b/old\ndeleted file mode 100644\nindex 1..0\n--- a/old\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let moved =
            "diff --git a/b c b/d e\nsimilarity index 100%\nrename from b c\nrename to d e\n";
        let picture = "diff --git a/p.png b/p.png\nindex 1..2 100644\nBinary files a/p.png and b/p.png differ\n";
        let changes = Changes::split(&[one, gone, moved, picture].concat());
        assert_eq!(changes.0.len(), 4);
        for (path, piece) in [
            ("a.rs", one),
            ("old", gone),
            ("d e", moved),
            ("p.png", picture),
        ] {
            assert_eq!(changes.file(path), Some(piece));
            crate::review_patch::parse_file_patch(piece.as_bytes()).unwrap();
        }
    }

    use crate::{agent::program::Programs, pull_request_query::parse};
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    pub const LIST: &str = r#"[
 {"number":7,"title":"Stop the queue","url":"https://github.com/o/r/pull/7","state":"OPEN","isDraft":false,
  "author":{"login":"Me","name":""},"baseRefName":"main","headRefName":"stop","labels":[{"name":"bug","color":"f00"}],
  "reviewDecision":"","reviewRequests":[],"statusCheckRollup":[
   {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://x/1"},
   {"__typename":"StatusContext","context":"deploy","state":"PENDING","targetUrl":"http://x"}],
  "additions":3,"deletions":1,"updatedAt":"2026-12-01T00:00:00Z"},
 {"number":8,"title":"Docs","url":"https://github.com/o/r/pull/8","state":"OPEN","isDraft":true,
  "author":{"login":"ann"},"baseRefName":"main","headRefName":"docs","labels":[],
  "reviewDecision":"APPROVED","reviewRequests":[{"__typename":"User","login":"me"},{"__typename":"Team","name":"core"}],
  "statusCheckRollup":[],"additions":1,"deletions":0,"updatedAt":"2026-12-02T00:00:00Z"},
 {"number":9,"title":"Old","url":"https://github.com/o/r/pull/9","state":"MERGED","isDraft":false,
  "author":{"login":"bob"},"baseRefName":"main","headRefName":"old","updatedAt":"2026-12-03T00:00:00Z"}]"#;

    const THREAD_LIST: &str = r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[
 {"id":"T1","isResolved":false,"path":"a.rs","line":4,"diffSide":"LEFT","comments":{"nodes":[
  {"databaseId":11,"author":{"login":"ann"},"body":"Why?","createdAt":"2026-12-01T00:00:00Z"}]}},
 {"id":"T2","isResolved":true,"path":"a.rs","line":null,"diffSide":"RIGHT","comments":{"nodes":[
  {"databaseId":12,"author":null,"body":"Old","createdAt":"2026-12-01T00:00:00Z"}]}}]}}}}}"#;

    #[test]
    fn sorting_puts_what_can_go_first_and_what_is_stuck_first() {
        let make = |number: u64, more: &str| {
            let request: Summary = serde_json::from_str(&format!(
                r#"{{"number":{number},"title":"t","url":"https://x","state":"OPEN","author":{{"login":"me"}},
                "baseRefName":"main","headRefName":"h","updatedAt":"2026-12-0{number}T00:00:00Z",
                "createdAt":"2026-11-0{number}T00:00:00Z",{more}}}"#
            ))
            .unwrap();
            Entry {
                project: "/r".into(),
                project_title: "r".into(),
                request,
            }
        };
        let passing = r#""statusCheckRollup":[{"__typename":"CheckRun","name":"c","status":"COMPLETED","conclusion":"SUCCESS"}]"#;
        let entries = [
            make(
                1,
                &format!(
                    r#""isDraft":false,"mergeable":"CONFLICTING","additions":1,"deletions":1,{passing}"#
                ),
            ),
            make(
                2,
                &format!(
                    r#""isDraft":false,"reviewDecision":"APPROVED","additions":90,"deletions":1,{passing}"#
                ),
            ),
            make(3, r#""isDraft":true,"additions":5,"deletions":0"#),
            make(
                4,
                &format!(r#""isDraft":false,"additions":7,"deletions":0,{passing}"#),
            ),
        ];
        let order = |sort: Sort, searched: bool| {
            let mut all = entries.iter().rev().collect::<Vec<_>>();
            sort.arrange(Group::Authored, searched, &mut all);
            all.iter()
                .map(|entry| entry.request.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(Sort::Ready, false), [2, 4, 3, 1]);
        assert_eq!(order(Sort::Ready, true), [4, 3, 2, 1]);
        assert_eq!(order(Sort::Blocked, false), [1, 3, 4, 2]);
        assert_eq!(order(Sort::Oldest, false), [1, 2, 3, 4]);
        assert_eq!(order(Sort::Newest, false), [4, 3, 2, 1]);
        assert_eq!(order(Sort::Largest, false), [2, 4, 3, 1]);
        assert_eq!(order(Sort::Smallest, false), [1, 3, 4, 2]);
    }

    #[test]
    fn a_detail_tells_why_it_waits_and_what_was_said() {
        let mut detail: Detail = serde_json::from_str(
            r#"{"number":7,"title":"t","url":"https://x","state":"OPEN","isDraft":false,"author":{"login":"a"},
            "baseRefName":"main","headRefName":"h","body":"Hi","mergeable":"CONFLICTING","mergeStateStatus":"DIRTY",
            "files":[{"path":"a.rs","additions":1,"deletions":2}],
            "comments":[{"author":{"login":"b"},"body":"later","createdAt":"2026-02-02T00:00:00Z"}],
            "reviews":[{"author":{"login":"c"},"body":"","state":"APPROVED","submittedAt":"2026-01-01T00:00:00Z"},
                       {"author":{"login":"c"},"body":"","state":"COMMENTED","submittedAt":"2026-01-02T00:00:00Z"}]}"#,
        )
        .unwrap();
        assert!(detail.blocked().unwrap().contains("conflicts with main"));
        detail.summary.mergeable = "MERGEABLE".into();
        assert_eq!(detail.blocked(), None);
        let said = detail
            .conversation()
            .into_iter()
            .map(|reply| (reply.author, reply.did))
            .collect::<Vec<_>>();
        assert_eq!(
            said,
            [
                ("c".to_owned(), "approved these changes"),
                ("b".to_owned(), "commented")
            ]
        );
    }

    #[test]
    fn projects_are_listed_grouped_searched_and_acted_on() {
        let folder = tempfile::tempdir().unwrap();
        let bin = folder.path().join("bin");
        fs::create_dir(&bin).unwrap();
        fs::write(bin.join("list"), LIST).unwrap();
        fs::write(bin.join("threads"), THREAD_LIST).unwrap();
        let git = which::which("git").unwrap();
        for (name, script) in [
            ("git", format!("exec {} \"$@\"\n", git.display())),
            (
                "gh",
                r#"here=$(dirname "$0")
case "$*" in
"api user"*) echo me ;;
"pr list"*) cat "$here/list" ;;
"api graphql"*reviewThreads*) cat "$here/threads" ;;
"api repos/o/r/labels"*) printf 'bug\nneeds, care\n' ;;
"api repos/o/r/assignees"*) echo ann ;;
"api repos/o/r/stacks?pull_request=7") echo '[{"number":4,"url":"u","base":"main","pull_requests":[{"number":7,"head":{"ref":"stop"}}]}]' ;;
"api repos/o/r/stacks/4") echo '{"number":4,"url":"u","base":{"ref":"main"},"pull_requests":[{"number":6,"title":"Ground","head":{"ref":"ground"},"state":"closed","merged_at":"2026-12-01T00:00:00Z"},{"number":7,"title":"","draft":true,"head":{"ref":"stop"},"state":"open"}]}' ;;
"api repos/o/r/stacks"*) echo '[]' ;;
*) echo "$@" >> "$here/acts"; cat >> "$here/acts" ;;
esac
"#
                .to_owned(),
            ),
        ] {
            let path = bin.join(name);
            fs::write(&path, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{script}")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let programs = Programs::only_in(&bin);
        let project = |name: &str, remote: &str| {
            let root = folder.path().join(name);
            fs::create_dir(&root).unwrap();
            for words in [&["init", "-q"][..], &["remote", "add", "origin", remote]] {
                assert!(
                    Command::new(&git)
                        .args(words)
                        .current_dir(&root)
                        .status()
                        .unwrap()
                        .success()
                );
            }
            let runner = Runner::new(&programs, &root, None).unwrap();
            (root, name.to_owned(), runner)
        };
        let one = project("one", "git@github.com:o/r.git");
        let runner = one.2.clone();
        let listing = list(
            vec![
                one,
                project("same", "https://github.com/O/R"),
                project("elsewhere", "https://example.com/o/r"),
            ],
            Shown::Open,
        );
        assert!(listing.hosted && listing.problems.is_empty());
        let find = |text: &str| {
            let query = parse(text);
            listing
                .matching(&query.text, &query.filters)
                .iter()
                .map(|entry| entry.request.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(find(""), [8, 7]);
        assert_eq!(find("queue"), [7]);
        assert_eq!(find("label:bug author:@me"), [7]);
        assert_eq!(find("review:approved draft:true"), [8]);
        assert_eq!(find("status:success"), [0; 0]);
        let groups = listing
            .entries
            .iter()
            .map(|entry| listing.group(entry))
            .collect::<Vec<_>>();
        assert_eq!(groups, [Group::ReviewRequested, Group::Authored]);
        assert_eq!(
            overall(&listing.entries[1].request.checks),
            Some(CheckState::Pending)
        );

        runner
            .act_on_pull_request(7, &Act::Comment("--body hi".into()))
            .unwrap();
        runner
            .act_on_pull_request(7, &Act::Merge(Method::Squash))
            .unwrap();
        assert_eq!(
            fs::read_to_string(bin.join("acts")).unwrap(),
            "pr comment 7 --body-file -\n--body hipr merge 7 --squash\n"
        );
        fs::remove_file(bin.join("acts")).unwrap();

        let stack = runner.pull_request_stack(7).unwrap();
        assert_eq!((stack.number, stack.position(7)), (4, Some(2)));
        assert_eq!(stack.layers[0].state, State::Merged);
        assert_eq!(stack.layers[1].title, "stop");
        assert!(stack.layers[1].is_draft && stack.layers[1].state == State::Open);
        assert_eq!(runner.pull_request_stack(8), None);
        let threads = runner.pull_request_threads(7).unwrap();
        assert_eq!(threads.len(), 2);
        let spot = Spot {
            path: "a.rs".into(),
            line: 4,
            before: true,
        };
        assert_eq!(threads[0].spot.as_ref(), Some(&spot));
        assert_eq!((threads[0].first, threads[0].resolved), (11, false));
        assert_eq!(threads[0].replies[0].author, "ann");
        // Its line is gone, and so is the account that wrote it.
        assert!(threads[1].spot.is_none() && threads[1].resolved);
        assert_eq!(threads[1].replies[0].author, "");
        let choices = runner.pull_request_choices().unwrap();
        assert_eq!(choices.labels, ["bug", "needs, care"]);
        assert_eq!(choices.people, ["ann"]);

        let thread = threads[0].clone();
        for act in [
            Act::Note {
                at: spot,
                commit: "abc".into(),
                body: "Why?".into(),
            },
            Act::Answer {
                thread: thread.clone(),
                body: "Done".into(),
            },
            Act::Resolve {
                thread,
                resolved: true,
            },
            Act::Label {
                name: "needs, care".into(),
                on: true,
            },
            Act::Reviewer {
                login: "ann".into(),
                on: false,
            },
            Act::MergeWhenReady(Method::Rebase),
            Act::CheckOut,
        ] {
            runner.act_on_pull_request(7, &act).unwrap();
        }
        assert_eq!(
            fs::read_to_string(bin.join("acts")).unwrap(),
            [
                "api repos/o/r/pulls/7/comments --method POST --input -\n",
                r#"{"body":"Why?","commit_id":"abc","path":"a.rs","line":4,"side":"LEFT"}"#,
                "api repos/o/r/pulls/7/comments/11/replies --method POST --input -\n",
                r#"{"body":"Done"}"#,
                &format!("api graphql -f query={RESOLVE} -f id=T1\n"),
                "pr edit 7 --add-label \"needs, care\"\n",
                "pr edit 7 --remove-reviewer ann\n",
                "pr merge 7 --auto --rebase\n",
                "pr checkout 7\n",
            ]
            .concat()
        );
    }
}
