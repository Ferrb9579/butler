//! Everything an app can ask about a project on a server. Each call names its
//! answer, and the server carries it out with the same functions that the app
//! uses for its own computer. Those open every path from the project's folder,
//! one name at a time and never through a link, and refuse `.git`.

use crate::{
    agent::{Provider, writer::Writer},
    branches::Branch,
    git_actions::{ActionError, Outcome, PullRequest, Request, Runner, Style, Visibility},
    large_text::{self, Lines, Stamp},
    project_file_edit::{self, Saved},
    project_file_views::{
        self as files, ContentOptions, ContentResults, ExplorerChildren, Index, OpenExplorerTree,
        Preview,
    },
    remote::{self, Ask, Fault, FaultKind, Work},
    workspace_branch::{
        self as git, CommitDiff, ComparisonRefs, GitActionFacts, ReviewCommitList, ReviewRange,
        WorkingReview, WorkingScope,
    },
};
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use std::{path::Path, sync::atomic::AtomicBool};

/// Contents of a file or a patch, which can hold any bytes.
#[serde_as]
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Bytes(#[serde_as(as = "Base64")] pub Vec<u8>);

macro_rules! calls {
    ($(
        $(#[$doc:meta])*
        $name:ident { $($(#[$attribute:meta])* $field:ident: $kind:ty,)* } -> $answer:ty,
        |$call:ident, $work:ident| $run:expr;
    )*) => {
        $(
            $(#[$doc])*
            #[serde_as]
            #[derive(Clone, Debug, Deserialize, Serialize)]
            pub struct $name { $($(#[$attribute])* pub $field: $kind,)* }

            impl From<$name> for Call {
                fn from(call: $name) -> Self {
                    Self::$name(call)
                }
            }

            impl Ask for $name {
                type Answer = $answer;

                fn run(self, $work: &Work<'_>) -> Result<$answer, Fault> {
                    let $call = self;
                    $run
                }
            }
        )*

        #[derive(Clone, Debug, Deserialize, Serialize)]
        #[serde(tag = "type", rename_all = "kebab-case")]
        pub enum Call { $($name($name),)* }

        impl Call {
            /// The answer's shape is the one that the call names.
            pub fn run(self, work: &Work<'_>) -> Result<serde_json::Value, Fault> {
                match self {
                    $(Self::$name(call) => serde_json::to_value(call.run(work)?)
                        .map_err(Fault::other),)*
                }
            }

            /// Whether it changes something, so that doing it twice is not the
            /// same as doing it once.
            pub fn writes(&self) -> bool {
                matches!(
                    self,
                    Self::SaveFile(_)
                        | Self::RunGit(_)
                        | Self::Publish(_)
                        | Self::Initialize(_)
                        | Self::SwitchBranch(_)
                        | Self::CreateBranch(_)
                )
            }

            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$name(_) => stringify!($name),)*
                }
            }
        }
    };
}

calls! {
    /// Every file that Git does not ignore.
    IndexFiles {} -> Index, |_call, work| Ok(files::index_local(work.root)?);

    /// What is directly in a folder; none is the project's own.
    ListFolder { folder: Option<String>, } -> ExplorerChildren, |call, work| {
        Ok(files::explorer_children(work.root, call.folder.as_deref().map(Path::new))?)
    };

    ExpandFolders {} -> OpenExplorerTree, |_call, work| Ok(files::expand_explorer_tree(work.root)?);

    Exists { path: String, folder: bool, } -> bool, |call, work| {
        Ok(files::saved_view_exists(work.root, Path::new(&call.path), call.folder))
    };

    /// The first MiB of a text file.
    ReadText { path: String, } -> Preview, |call, work| {
        Ok(files::read_text(work.root, Path::new(&call.path))?)
    };

    /// Enough of a text file for the first screen.
    ReadStart { path: String, } -> String, |call, work| {
        Ok(large_text::prefix_text(work.root, Path::new(&call.path))?)
    };

    ReadImage { path: String, } -> Bytes, |call, work| {
        Ok(Bytes(files::read_image_bytes(work.root, Path::new(&call.path))?))
    };

    /// Where the pages of a large text file begin.
    IndexLines { path: String, } -> Lines, |call, work| {
        Ok(large_text::index_lines(work.root, Path::new(&call.path))?)
    };

    /// Part of a file that is still the one that was indexed.
    ReadRange { path: String, stamp: Stamp, start: u64, length: u32, } -> Bytes, |call, work| {
        let path = Path::new(&call.path);
        Ok(Bytes(large_text::read_range(work.root, path, call.stamp, call.start, call.length)?))
    };

    SearchText { query: String, options: ContentOptions, } -> ContentResults, |call, work| {
        let index = files::index_local(work.root)?;
        files::search_text(work.root, &index, &call.query, call.options, &AtomicBool::new(false))
            .map_err(|problem| Fault::new(FaultKind::Invalid, problem))
    };

    OpenFile { path: String, } -> Saved, |call, work| {
        Ok(project_file_edit::open_edit(work.root, Path::new(&call.path))?.saved())
    };

    /// Replaces the file only if it still is what the app opened.
    SaveFile {
        path: String,
        opened: Saved,
        text: String,
    } -> Saved, |call, work| {
        let opened = call.opened.snapshot(work.root, Path::new(&call.path))?;
        Ok(project_file_edit::save_edit(&opened, &call.text)?.saved())
    };

    BranchName {} -> Option<String>, |_call, work| Ok(git::named(work.root));

    GitFacts {} -> Option<GitActionFacts>, |_call, work| Ok(git::git_action_facts(work.root));

    Commit { id: String, ignore_whitespace: bool, } -> Option<CommitDiff>, |call, work| {
        Ok(git::commit_diff(work.root, &call.id, call.ignore_whitespace))
    };

    CommitFile {
        id: String,
        #[serde_as(as = "Base64")]
        path: Vec<u8>,
        ignore_whitespace: bool,
        whole: bool,
    } -> Option<Bytes>, |call, work| {
        let commit = git::commit_diff(work.root, &call.id, call.ignore_whitespace);
        Ok(commit.and_then(|commit| git::commit_file_patch_with_context(
            work.root, &commit, &call.path, call.ignore_whitespace, call.whole,
        )).map(Bytes))
    };

    Commits { merge_base: String, head: String, } -> Option<ReviewCommitList>, |call, work| {
        Ok(git::review_commits(work.root, &call.merge_base, &call.head))
    };

    /// From a base branch, or the one that Git knows, to what is checked out.
    Range { base: Option<String>, } -> Option<ReviewRange>, |call, work| {
        Ok(git::review_range(work.root, call.base.as_deref()))
    };

    Bases {} -> Option<ComparisonRefs>, |_call, work| Ok(git::comparison_refs(work.root));

    Changes {
        scope: WorkingScope,
        base: Option<String>,
        ignore_whitespace: bool,
    } -> Option<WorkingReview>, |call, work| {
        Ok(git::review_worktree_changes_with_whitespace(
            work.root, call.scope, call.base.as_deref(), call.ignore_whitespace,
        ))
    };

    ChangedFile {
        head: String,
        baseline: String,
        #[serde_as(as = "Base64")]
        path: Vec<u8>,
        #[serde_as(as = "Option<Base64>")]
        previous: Option<Vec<u8>>,
        ignore_whitespace: bool,
        whole: bool,
    } -> Option<Bytes>, |call, work| {
        Ok(git::working_review_patch_with_context(
            work.root, &call.head, &call.baseline, &call.path, call.previous.as_deref(),
            call.ignore_whitespace, call.whole,
        ).map(Bytes))
    };

    /// Commit, push, pull or open a pull request, as the server's own user.
    RunGit {
        request: Request,
        style: Style,
        /// The agent that writes what is not written yet, if the server has it.
        writer: Option<Provider>,
    } -> Outcome, |call, work| {
        let writer = call.writer.into_iter().chain(Provider::ALL).map(|one| (one, None));
        let writer = Writer::choose(work.programs, writer);
        let runner = in_repository(work, writer)?.styled(call.style);
        Ok(runner.run(&call.request, work.progress)?)
    };

    FindPullRequest {} -> Option<PullRequest>, |_call, work| Ok(runner(work)?.pull_request());

    Publish { name: String, visibility: Visibility, } -> Outcome, |call, work| {
        Ok(runner(work)?.publish(&call.name, call.visibility)?)
    };

    Initialize {} -> (), |_call, work| {
        Ok(Runner::new(work.programs, work.root, None)?.initialize()?)
    };

    Branches {} -> Vec<Branch>, |_call, work| Ok(runner(work)?.list_branches(work.root)?);

    SwitchBranch { name: String, remote: Option<String>, } -> (), |call, work| {
        let runner = runner(work)?;
        // Only one that Git listed, so that no name reads as an option.
        let branch = runner.list_branches(work.root)?
            .into_iter()
            .find(|branch| branch.name == call.name && branch.remote == call.remote)
            .ok_or_else(|| Fault::new(FaultKind::NotFound, "That branch is no longer there."))?;
        Ok(runner.switch_branch(&branch)?)
    };

    CreateBranch { name: String, } -> (), |call, work| Ok(runner(work)?.create_branch(&call.name)?);
}

fn runner(work: &Work<'_>) -> Result<Runner, Fault> {
    in_repository(work, None)
}

/// Git would go on to a repository that the project is only a part of, whose
/// other files are not the app's to change.
fn in_repository(work: &Work<'_>, writer: Option<Writer>) -> Result<Runner, Fault> {
    if !remote::is_repository(work.root) {
        let problem = "This project is not a Git repository.";
        return Err(Fault::new(FaultKind::NotFound, problem));
    }
    Ok(Runner::new(work.programs, work.root, writer)?)
}

impl From<ActionError> for Fault {
    fn from(error: ActionError) -> Self {
        Self::other(error)
    }
}

impl From<Fault> for ActionError {
    fn from(fault: Fault) -> Self {
        Self::Command(fault.message)
    }
}
