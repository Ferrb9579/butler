//! Read branch and commit metadata for a registered worktree without changing it.
use crate::RealPath;
use crate::{
    calls::{self, Bytes},
    remote,
};
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use std::path::Path;

/// A bounded worktree scan does not infer a clean tree from omitted paths.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkingTreeState {
    Clean,
    Dirty,
    Incomplete,
}

/// Local facts used to derive Git action presentation. The upstream and
/// default branch are cached refs only. Change-request state is separate.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GitActionFacts {
    pub head: String,
    pub branch: Option<String>,
    pub primary_remote: Option<String>,
    pub upstream: Option<String>,
    pub default_ref: bool,
    pub ahead: u64,
    pub behind: u64,
    pub ahead_of_default: u64,
    pub worktree: WorkingTreeState,
}

pub fn git_action_facts(root: &Path) -> Option<GitActionFacts> {
    if let Some(answer) = remote::ask(root, || Ok(calls::GitFacts {})) {
        return answer.ok().flatten();
    }
    {
        local::action_facts(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
        )
    }
}

/// Read the live index without refreshing it, probing worktree content,
/// or executing any hooks or filter. This does not choose an index policy.
pub fn staging_snapshot(root: &Path) -> Option<crate::git_partial_commit::StagingSnapshot> {
    {
        local::staging_snapshot(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
        )
    }
}

/// A missing, detached, unsupported or non-UTF-8 branch has no read-only label.
pub fn named(root: &Path) -> Option<String> {
    if let Some(answer) = remote::ask(root, || Ok(calls::BranchName {})) {
        return answer.ok().flatten();
    }
    {
        local::probe(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
        )
    }
}

/// Full object IDs, never revisions supplied by a command or project setting.
#[serde_as]
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommitDiff {
    head: String,
    first_parent: Option<String>,
    pub subject: String,
    #[serde_as(as = "Base64")]
    metadata: std::sync::Arc<[u8]>,
    ignore_whitespace: bool,
}

impl CommitDiff {
    pub fn head(&self) -> &str {
        &self.head
    }

    pub fn first_parent(&self) -> Option<&str> {
        self.first_parent.as_deref()
    }

    pub fn files(
        &self,
    ) -> Result<
        Vec<crate::diff_metadata::DiffFileStat<'_>>,
        crate::diff_metadata::InvalidDiffMetadata,
    > {
        crate::diff_metadata::parse_review_numstat_with_whitespace(
            &self.metadata,
            self.ignore_whitespace,
        )
    }
}

/// Read a committed tree versus its first parent. No working files, checkout,
/// hooks, text conversion, index update or external diff process are involved.
pub fn commit_diff(root: &Path, oid: &str, ignore_whitespace: bool) -> Option<CommitDiff> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::Commit {
            id: oid.into(),
            ignore_whitespace,
        })
    }) {
        return answer.ok().flatten();
    }
    {
        local::probe_commit(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            oid,
            ignore_whitespace,
        )
    }
}

/// Load a committed file patch lazily, using only paths present in its metadata.
pub fn commit_file_patch(
    root: &Path,
    diff: &CommitDiff,
    path: &[u8],
    ignore_whitespace: bool,
) -> Option<Vec<u8>> {
    commit_file_patch_with_context(root, diff, path, ignore_whitespace, false)
}

/// Request collapsed context explicitly; the same path and immutable commit
/// checks still apply. The bounded command never reads the working tree.
pub fn commit_file_patch_with_context(
    root: &Path,
    diff: &CommitDiff,
    path: &[u8],
    ignore_whitespace: bool,
    expanded_context: bool,
) -> Option<Vec<u8>> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::CommitFile {
            id: diff.head.clone(),
            path: path.into(),
            ignore_whitespace,
            whole: expanded_context,
        })
    }) {
        return answer.ok().flatten().map(|Bytes(patch)| patch);
    }
    {
        local::file_patch_with_context(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            diff,
            path,
            ignore_whitespace,
            expanded_context,
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewCommit {
    pub sha: String,
    pub subject: String,
    pub committed_at: String,
    pub committed_unix_seconds: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewCommitList {
    pub commits: Vec<ReviewCommit>,
    pub truncated: bool,
}

/// List the commits unique to a verified head relative to a verified merge
/// base. The caller resolves the comparison branch separately; this command
/// accepts only immutable object IDs, never shell input or an implicit ref.
pub fn review_commits(root: &Path, merge_base: &str, head: &str) -> Option<ReviewCommitList> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::Commits {
            merge_base: merge_base.into(),
            head: head.into(),
        })
    }) {
        return answer.ok().flatten();
    }
    {
        local::review_commits(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            merge_base,
            head,
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewRange {
    pub base_label: Option<String>,
    pub merge_base: String,
    pub head: String,
}

/// Resolve a named review base using already-available local branches and
/// remote-tracking refs; this never contacts a remote or updates Git config.
pub fn review_range(root: &Path, explicit_base: Option<&str>) -> Option<ReviewRange> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::Range {
            base: explicit_base.map(str::to_owned),
        })
    }) {
        return answer.ok().flatten();
    }
    {
        local::review_range(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            explicit_base,
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComparisonRef {
    pub name: String,
    pub full: String,
    pub remote: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComparisonRefs {
    pub head: String,
    pub automatic: Option<String>,
    pub local: Vec<ComparisonRef>,
    pub remote: Vec<ComparisonRef>,
}

/// Names from this checkout only. Remote rows are cached tracking refs;
/// this function never fetches from the associated remote.
pub fn comparison_refs(root: &Path) -> Option<ComparisonRefs> {
    if let Some(answer) = remote::ask(root, || Ok(calls::Bases {})) {
        return answer.ok().flatten();
    }
    {
        local::comparison_refs(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
        )
    }
}

/// Inventory the index and untracked paths without reading file content,
/// refreshing the index, running clean filters or entering nested projects.
pub fn review_worktree_inventory(root: &Path) -> Option<crate::review_index::WorktreeInventory> {
    {
        local::review_worktree_inventory(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
        )
    }
}

/// Compare one literal normal file to an immutable commit without executing
/// Git worktree filters or writing to the checkout or index.
pub fn review_worktree_file(
    root: &Path,
    base_oid: &str,
    path: &[u8],
) -> Option<crate::review_index::FileComparison> {
    {
        local::review_worktree_file(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            base_oid,
            path,
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkingScope {
    Changes,
    Uncommitted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeReviewPlan {
    pub compare_to: String,
    pub head: String,
    pub candidates:
        std::collections::BTreeMap<Vec<u8>, crate::review_worktree_candidates::Candidate>,
}

/// Capture the comparison baseline and Git candidate paths without fetching
/// or changing the real index or worktree. No file contents are read here.
pub fn review_worktree_plan(
    root: &Path,
    scope: WorkingScope,
    base: Option<&str>,
) -> Option<WorktreeReviewPlan> {
    {
        local::review_worktree_plan(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            scope,
            base,
        )
    }
}

#[serde_as]
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkingFileRow {
    /// New file without an index entry or immutable baseline path.
    pub untracked: bool,
    #[serde_as(as = "Base64")]
    pub path: Vec<u8>,
    #[serde_as(as = "Option<Base64>")]
    pub previous_path: Option<Vec<u8>>,
    pub summary: crate::review_index::WorktreeSummary,
    pub change: crate::diff_metadata::ChangeType,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkingReview {
    pub head: String,
    pub baseline: String,
    pub files: Vec<WorkingFileRow>,
    pub omitted: usize,
}

/// Build a bounded review from this registered checkout. Unsupported and
/// remaining paths are counted explicitly, never reported as clean.
pub fn review_worktree_changes(
    root: &Path,
    scope: WorkingScope,
    base: Option<&str>,
) -> Option<WorkingReview> {
    review_worktree_changes_with_whitespace(root, scope, base, false)
}

pub fn review_worktree_changes_with_whitespace(
    root: &Path,
    scope: WorkingScope,
    base: Option<&str>,
    ignore_whitespace: bool,
) -> Option<WorkingReview> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::Changes {
            scope,
            base: base.map(str::to_owned),
            ignore_whitespace,
        })
    }) {
        return answer.ok().flatten();
    }
    {
        local::review_worktree_changes_with_whitespace(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            scope,
            base,
            ignore_whitespace,
        )
    }
}

pub fn working_review_patch(
    root: &Path,
    head: &str,
    baseline: &str,
    path: &[u8],
    previous: Option<&[u8]>,
) -> Option<Vec<u8>> {
    working_review_patch_with_whitespace(root, head, baseline, path, previous, false)
}

pub fn working_review_patch_with_whitespace(
    root: &Path,
    head: &str,
    baseline: &str,
    path: &[u8],
    previous: Option<&[u8]>,
    ignore_whitespace: bool,
) -> Option<Vec<u8>> {
    working_review_patch_with_context(
        root,
        head,
        baseline,
        path,
        previous,
        ignore_whitespace,
        false,
    )
}

pub fn working_review_patch_with_context(
    root: &Path,
    head: &str,
    baseline: &str,
    path: &[u8],
    previous: Option<&[u8]>,
    ignore_whitespace: bool,
    expanded_context: bool,
) -> Option<Vec<u8>> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::ChangedFile {
            head: head.into(),
            baseline: baseline.into(),
            path: path.into(),
            previous: previous.map(Into::into),
            ignore_whitespace,
            whole: expanded_context,
        })
    }) {
        return answer.ok().flatten().map(|Bytes(patch)| patch);
    }
    {
        local::working_review_patch_with_context(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            head,
            baseline,
            path,
            previous,
            ignore_whitespace,
            expanded_context,
        )
    }
}

mod local {
    use super::*;
    use crate::clone_runner::local::{anchor_process, wait_bounded};
    use crate::folder::{Folder, Kind, git_path};
    use std::{
        collections::BTreeMap,
        ffi::{OsStr, OsString},
        io::{Read, Write},
        process::{Command, Stdio},
        thread,
        time::Duration,
    };

    const MAX_OUTPUT: usize = 16 * 1024;
    const TIMEOUT: Duration = Duration::from_secs(2);
    const COMMIT_OBJECT_LIMIT: usize = 1024 * 1024;
    const DIFF_STAT_LIMIT: usize = 16 * 1024 * 1024;
    const DIFF_FILE_LIMIT: usize = 1024 * 1024;
    const DIFF_TIMEOUT: Duration = Duration::from_secs(8);

    fn worktree(git: &Path, root: &Path) -> Option<Folder> {
        if !root.is_absolute() || root.real_path().ok()? != root {
            return None;
        }
        let directory = Folder::open(root).ok()?;
        // A normal worktree has a directory. Linked worktrees and submodules
        // use a Git file. Don't discover a parent repository or follow a .git
        // symlink; the built-in verifies root and interprets valid Git files.
        if directory.kind(".git".as_ref()).ok()? == Kind::Other {
            return None;
        }
        let worktree = run(git, &directory, &["rev-parse", "--show-toplevel"])?;
        if git_path(worktree.strip_suffix(b"\n")?)? != root {
            return None;
        }
        Some(directory)
    }

    pub(super) fn probe(git: &Path, root: &Path) -> Option<String> {
        let directory = worktree(git, root)?;
        let head = run(git, &directory, &["symbolic-ref", "--quiet", "HEAD"])?;
        branch(&head)
    }

    pub(super) fn staging_snapshot(
        git: &Path,
        root: &Path,
    ) -> Option<crate::git_partial_commit::StagingSnapshot> {
        use crate::{
            git_partial_commit::StagingSnapshot,
            review_index::{parse_index, parse_untracked},
        };
        let directory = worktree(git, root)?;
        let observe_branch = || {
            run(git, &directory, &["symbolic-ref", "--quiet", "HEAD"]).and_then(|raw| branch(&raw))
        };
        let read_index = || {
            run_with_limit(
                git,
                &directory,
                &["ls-files", "-z", "--stage", "--"],
                DIFF_STAT_LIMIT,
                DIFF_TIMEOUT,
            )
        };
        let head = review_head(git, &directory)?;
        let branch = observe_branch();
        let before = read_index()?;
        let mut args = vec![
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=none",
        ];
        if full_oid(&head) {
            args.push(&head);
        }
        args.push("--");
        let staged = parse_untracked(&run_with_limit(
            git,
            &directory,
            &args,
            DIFF_STAT_LIMIT,
            DIFF_TIMEOUT,
        )?)?
        .into_iter()
        .collect();
        let unmerged = parse_index(&before)?
            .into_iter()
            .filter(|entry| entry.stage != 0)
            .map(|entry| entry.path)
            .collect();
        if before != read_index()?
            || review_head(git, &directory)? != head
            || observe_branch() != branch
        {
            return None;
        }
        Some(StagingSnapshot {
            head,
            branch,
            staged,
            unmerged,
            index_entries: before.into(),
        })
    }

    pub(super) fn action_facts(git: &Path, root: &Path) -> Option<GitActionFacts> {
        use std::collections::BTreeSet;
        let directory = worktree(git, root)?;
        let symref = || {
            run(git, &directory, &["symbolic-ref", "--quiet", "HEAD"])
                .and_then(|full| branch(&full))
        };
        let initial_branch = symref();
        let snapshot_head = review_head(git, &directory)?;
        let remotes = String::from_utf8(run(git, &directory, &["remote"])?).ok()?;
        if remotes
            .lines()
            .any(|remote| remote.chars().any(char::is_control))
        {
            return None;
        }
        let primary = if remotes.lines().any(|remote| remote == "origin") {
            Some("origin")
        } else {
            remotes.lines().next()
        };
        let default_branch = primary.and_then(|remote| remote_head(git, &directory, remote));
        let default_ref = initial_branch.as_deref().is_some_and(|name| {
            default_branch
                .as_deref()
                .map_or(matches!(name, "main" | "master"), |base| name == base)
        });
        let read_upstream = || {
            initial_branch.as_deref()?;
            let full = output_line(run(
                git,
                &directory,
                &[
                    "rev-parse",
                    "--symbolic-full-name",
                    "--verify",
                    "--end-of-options",
                    "@{upstream}",
                ],
            )?)?;
            let oid = exact_ref(git, &directory, &full)?;
            Some((full, oid))
        };
        let upstream = read_upstream();
        let (mut ahead, behind) = match &upstream {
            Some((_, oid)) if full_oid(&snapshot_head) => {
                let divergence = format!("{snapshot_head}...{oid}");
                let counts = run(
                    git,
                    &directory,
                    &[
                        "rev-list",
                        "--left-right",
                        "--count",
                        "--end-of-options",
                        &divergence,
                        "--",
                    ],
                )?;
                let mut fields = std::str::from_utf8(&counts).ok()?.split_ascii_whitespace();
                let pair = (
                    fields.next()?.parse::<u64>().ok()?,
                    fields.next()?.parse::<u64>().ok()?,
                );
                if fields.next().is_some() {
                    return None;
                }
                pair
            }
            _ => (0, 0),
        };
        let against_default = if initial_branch.is_some()
            && (!default_ref || upstream.is_none())
            && full_oid(&snapshot_head)
        {
            if let Some((_, base)) =
                comparison_base(git, &directory, initial_branch.as_deref()?, false)
            {
                let span = format!("{base}..{snapshot_head}");
                let raw = run(
                    git,
                    &directory,
                    &["rev-list", "--count", "--end-of-options", &span, "--"],
                )?;
                std::str::from_utf8(&raw).ok()?.trim().parse::<u64>().ok()?
            } else {
                0
            }
        } else {
            0
        };
        if upstream.is_none() {
            ahead = against_default;
        }
        let include_untracked = run(
            git,
            &directory,
            &["config", "--local", "--get", "status.showUntrackedFiles"],
        )
        .and_then(output_line)
        .is_none_or(|flag| {
            matches!(
                flag.to_ascii_lowercase().as_str(),
                "all" | "normal" | "yes" | "on" | "true" | "1"
            )
        });
        let ignored = if include_untracked {
            BTreeSet::<Vec<u8>>::new()
        } else {
            inventory_from_dir(git, &directory)?
                .untracked
                .into_iter()
                .collect()
        };
        let staged_paths = || {
            // Compare the index to committed objects without reading worktree
            // content. A staged edit remains dirty even if an unstaged
            // reversal makes the working file match HEAD again.
            let mut args = vec![
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=none",
            ];
            if full_oid(&snapshot_head) {
                args.push(&snapshot_head);
            }
            args.push("--");
            run_with_limit(git, &directory, &args, DIFF_STAT_LIMIT, DIFF_TIMEOUT)
        };
        let index_changes = staged_paths()?;
        let snapshot = review_worktree_changes_with_whitespace(
            git,
            root,
            WorkingScope::Uncommitted,
            None,
            false,
        )?;
        if snapshot.head != snapshot_head
            || symref() != initial_branch
            || review_head(git, &directory)? != snapshot_head
            || read_upstream() != upstream
            || staged_paths()? != index_changes
        {
            return None;
        }
        let worktree = if !index_changes.is_empty()
            || snapshot
                .files
                .iter()
                .any(|entry| !ignored.contains(&entry.path))
        {
            WorkingTreeState::Dirty
        } else if snapshot.omitted > 0 {
            WorkingTreeState::Incomplete
        } else {
            WorkingTreeState::Clean
        };
        Some(GitActionFacts {
            head: snapshot_head,
            branch: initial_branch,
            primary_remote: primary.map(str::to_owned),
            upstream: upstream.map(|(name, _)| name),
            default_ref,
            ahead,
            behind,
            ahead_of_default: if default_ref { 0 } else { against_default },
            worktree,
        })
    }

    pub(super) fn review_worktree_inventory(
        git: &Path,
        root: &Path,
    ) -> Option<crate::review_index::WorktreeInventory> {
        let directory = worktree(git, root)?;
        inventory_from_dir(git, &directory)
    }

    fn inventory_from_dir(
        git: &Path,
        directory: &Folder,
    ) -> Option<crate::review_index::WorktreeInventory> {
        use crate::review_index::{WorktreeInventory, parse_index, parse_untracked};
        let read =
            |args: &[&str]| run_with_limit(git, directory, args, DIFF_STAT_LIMIT, DIFF_TIMEOUT);
        let index_args = ["ls-files", "-z", "--stage", "--"];
        let first = read(&index_args)?;
        let untracked = read(&["ls-files", "-z", "--others", "--exclude-standard", "--"])?;
        if read(&index_args)? != first {
            return None;
        }
        Some(WorktreeInventory {
            index: parse_index(&first)?,
            untracked: parse_untracked(&untracked)?,
        })
    }

    pub(super) fn review_worktree_plan(
        git: &Path,
        root: &Path,
        scope: WorkingScope,
        base: Option<&str>,
    ) -> Option<WorktreeReviewPlan> {
        use crate::review_worktree_candidates::{parse_tree, review_candidates};
        let directory = worktree(git, root)?;
        let head_read = || review_head(git, &directory);
        let head = head_read()?;
        if !full_oid(&head) && scope != WorkingScope::Uncommitted {
            return None;
        }
        let compare_to = match scope {
            WorkingScope::Changes => {
                let range = review_range(git, root, base)?;
                if range.head != head {
                    return None;
                }
                range.merge_base
            }
            WorkingScope::Uncommitted => head.clone(),
        };
        let records = if full_oid(&compare_to) {
            run_with_limit(
                git,
                &directory,
                &["ls-tree", "--full-tree", "-r", "-z", &compare_to, "--"],
                DIFF_STAT_LIMIT,
                DIFF_TIMEOUT,
            )?
        } else {
            Vec::new()
        };
        let inventory = inventory_from_dir(git, &directory)?;
        if head_read()? != head {
            return None;
        }
        let candidates = review_candidates(parse_tree(&records)?, inventory)?;
        Some(WorktreeReviewPlan {
            compare_to,
            head,
            candidates,
        })
    }

    fn read_head(git: &Path, directory: &Folder) -> Option<String> {
        let head = output_line(run(
            git,
            directory,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )?)?;
        full_oid(&head).then_some(head)
    }

    // Git distinguishes a genuinely missing branch (exit 2) from an
    // unreadable ref (exit 1). Key its empty baseline by the full symref
    // so an old lazy patch can't cross even an unborn branch switch.
    fn review_head(git: &Path, directory: &Folder) -> Option<String> {
        if let Some(commit) = read_head(git, directory) {
            return Some(commit);
        }
        let raw = run(git, directory, &["symbolic-ref", "--quiet", "HEAD"])?;
        branch(&raw)?;
        let name = output_line(raw)?;
        let mut command = command(git);
        anchor_process(
            command
                .args(["show-ref", "--exists", &name])
                .stdout(Stdio::null()),
            directory,
        )
        .ok()?;
        let mut child = command.spawn().ok()?;
        (wait_bounded(&mut child, TIMEOUT).ok()?.code() == Some(2))
            .then(|| format!("unborn:{name}"))
    }

    fn trust_executable_bit(git: &Path, directory: &Folder) -> Option<bool> {
        let value = run(
            git,
            directory,
            &[
                "config",
                "--type=bool",
                "--default=true",
                "--get",
                "core.filemode",
            ],
        )?;
        match value.as_slice() {
            b"true\n" => Some(true),
            b"false\n" => Some(false),
            _ => None,
        }
    }

    /// The files that are still what the index has, by mode and id. That is
    /// told from sizes and times alone, as Git does it, so nothing is read
    /// and no filter runs. Every file that is in doubt is left out.
    #[cfg(unix)]
    fn untouched(git: &Path, directory: &Folder) -> Option<BTreeMap<Vec<u8>, (u32, String)>> {
        use rustix::fs::{AtFlags, statat};
        let here = directory.handle().ok()?;
        let index = output_line(run(git, directory, &["rev-parse", "--git-path", "index"])?)?;
        let written = statat(&here, &*index, AtFlags::empty()).ok()?.st_mtime;
        let raw = run_with_limit(
            git,
            directory,
            &["ls-files", "--stage", "--debug", "-z"],
            DIFF_STAT_LIMIT * 4,
            DIFF_TIMEOUT,
        )?;
        let mut found = BTreeMap::new();
        for entry in crate::review_index::parse_index_times(&raw)? {
            // One as new as the index may have changed since without a trace.
            if entry.stage != 0 || entry.mtime.0 >= written {
                continue;
            }
            let Ok(now) = statat(&here, entry.path, AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            let same = |(seconds, nanos): (i64, i64), now: (i64, i64)| {
                // A Git that was built without them has no nanoseconds.
                seconds == now.0 && (nanos == 0 || nanos == now.1)
            };
            #[allow(clippy::useless_conversion, reason = "they differ between systems")]
            let (changed, modified) = (
                (now.st_ctime.into(), now.st_ctime_nsec as i64),
                (now.st_mtime.into(), now.st_mtime_nsec as i64),
            );
            // Git keeps only the lower half of the longer numbers.
            if same(entry.ctime, changed)
                && same(entry.mtime, modified)
                && entry.size == now.st_size as u32
                && entry.inode == now.st_ino as u32
            {
                found.insert(entry.path.to_vec(), (entry.mode, entry.oid.to_owned()));
            }
        }
        Some(found)
    }

    #[cfg(windows)]
    fn untouched(_: &Path, _: &Folder) -> Option<BTreeMap<Vec<u8>, (u32, String)>> {
        None
    }

    // The pinned T3 review index will not restage files that the user
    // explicitly deleted from the index, even if a disk copy still exists.
    // Compare only immutable HEAD and the real index; no working-file
    // conversion, nested Git, write, diff driver or pager is needed.
    fn staged_deletions(
        git: &Path,
        directory: &Folder,
        head: &str,
        paths: &[&OsStr],
    ) -> Option<std::collections::BTreeSet<Vec<u8>>> {
        if head.starts_with("unborn:refs/heads/") {
            return Some(Default::default());
        }
        if !full_oid(head) {
            return None;
        }
        let switches = [
            "-c",
            "diff.relative=false",
            "diff",
            "--cached",
            "--no-renames",
            "--name-only",
            "--diff-filter=D",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            head,
            "--",
        ];
        let mut args: Vec<_> = switches.into_iter().map(OsStr::new).collect();
        args.extend_from_slice(paths);
        let raw = run_with_limit(git, directory, &args, DIFF_STAT_LIMIT, DIFF_TIMEOUT)?;
        Some(
            crate::review_index::parse_untracked(&raw)?
                .into_iter()
                .collect(),
        )
    }

    #[cfg(all(test, unix))]
    fn review_worktree_changes(
        git: &Path,
        root: &Path,
        scope: WorkingScope,
        base: Option<&str>,
    ) -> Option<WorkingReview> {
        review_worktree_changes_with_whitespace(git, root, scope, base, false)
    }

    pub(super) fn review_worktree_changes_with_whitespace(
        git: &Path,
        root: &Path,
        scope: WorkingScope,
        base: Option<&str>,
        ignore_whitespace: bool,
    ) -> Option<WorkingReview> {
        use crate::{diff_metadata::ChangeType, review_index::WorktreeSummary};
        let mut plan = review_worktree_plan(git, root, scope, base)?;
        let directory = worktree(git, root)?;
        // Only so many files are read, so none of them should be one that Git
        // knows to be as it was.
        if let Some(untouched) = untouched(git, &directory) {
            plan.candidates.retain(|path, candidate| {
                let known = untouched.get(path);
                let same = candidate.baseline.as_ref().is_some_and(|old| {
                    known.is_some_and(|(mode, oid)| (old.mode, &old.oid) == (*mode, oid))
                });
                !same
            });
        }
        let trust_mode = trust_executable_bit(git, &directory)?;
        let removed_from_index = staged_deletions(git, &directory, &plan.head, &[])?;
        let mut files = Vec::new();
        let mut renames = crate::review_worktree_renames::ExactRenames::default();
        let mut omitted = 0;
        let started = std::time::Instant::now();
        let total = plan.candidates.len();
        let candidates: Vec<_> = plan
            .candidates
            .into_iter()
            .take(512)
            .filter(|(path, candidate)| {
                let regular = |mode| matches!(mode, 0o100644 | 0o100755);
                path.len() <= 4096
                    && literal_pathspec(path).is_some()
                    && candidate.conflict_stages == 0
                    && !candidate.nested_repository
                    && candidate
                        .baseline
                        .as_ref()
                        .is_none_or(|old| regular(old.mode))
                    && candidate.indexed_mode.is_none_or(regular)
            })
            .collect();
        omitted += total - candidates.len();
        'scan: for (batch, chunk) in candidates.chunks(16).enumerate() {
            if started.elapsed() >= DIFF_TIMEOUT {
                omitted += candidates.len() - batch * 16;
                break;
            }
            let paths: Vec<_> = chunk.iter().map(|(path, _)| path.as_slice()).collect();
            let cached = read_attributes(git, &directory, &paths);
            let oids: Vec<_> = chunk
                .iter()
                .filter_map(|(_, candidate)| {
                    candidate.baseline.as_ref().map(|entry| entry.oid.as_str())
                })
                .collect();
            let stored = review_blob_batch(git, &directory, &oids);
            for (i, (path, candidate)) in chunk.iter().enumerate() {
                if started.elapsed() >= DIFF_TIMEOUT {
                    omitted += candidates.len() - batch * 16 - i;
                    break 'scan;
                }
                let Some(comparison) = file_from_tree(
                    git,
                    &directory,
                    root,
                    path,
                    candidate.baseline.as_ref(),
                    (!trust_mode).then_some(candidate.indexed_mode == Some(0o100755)),
                    cached.as_ref().and_then(|cache| cache.get(i)).cloned(),
                    stored.as_ref(),
                    removed_from_index.contains(path),
                ) else {
                    omitted += 1;
                    continue;
                };
                let Ok(summary) = comparison.change_summary_with_whitespace(ignore_whitespace)
                else {
                    omitted += 1;
                    continue;
                };
                if summary == WorktreeSummary::Unchanged {
                    continue;
                }
                let change = if comparison.committed.is_none() {
                    ChangeType::New
                } else if comparison.working.is_none() {
                    ChangeType::Deleted
                } else {
                    ChangeType::Change
                };
                match change {
                    ChangeType::New => {
                        if let (Some(current), Ok(Some(normalized))) =
                            (&comparison.working, comparison.normalized_working())
                        {
                            renames.record(
                                files.len(),
                                normalized.as_ref(),
                                current.executable,
                                true,
                            );
                        }
                    }
                    ChangeType::Deleted => {
                        if let Some(original) = &comparison.committed {
                            renames.record(
                                files.len(),
                                &original.bytes,
                                original.executable,
                                false,
                            );
                        }
                    }
                    _ => {}
                }
                files.push(WorkingFileRow {
                    untracked: candidate.untracked && candidate.baseline.is_none(),
                    path: path.clone(),
                    previous_path: None,
                    summary,
                    change,
                });
            }
        }
        if review_head(git, &directory)? != plan.head
            || trust_executable_bit(git, &directory)? != trust_mode
            || staged_deletions(git, &directory, &plan.head, &[])? != removed_from_index
        {
            return None;
        }
        if omitted == 0 {
            let pairs = renames.matches();
            if !pairs.is_empty() {
                let mut available: Vec<_> = files.into_iter().map(Some).collect();
                for pair in pairs {
                    let old = available[pair.deleted].take()?;
                    let new = available[pair.added].as_mut()?;
                    new.previous_path = Some(old.path);
                    new.change = ChangeType::RenamePure;
                    new.summary = if pair.mode_changed {
                        WorktreeSummary::ModeOnly
                    } else {
                        WorktreeSummary::Unchanged
                    };
                }
                files = available.into_iter().flatten().collect();
            }
        }
        Some(WorkingReview {
            head: plan.head,
            baseline: plan.compare_to,
            files,
            omitted,
        })
    }

    #[cfg(all(test, unix))]
    fn working_review_patch(
        git: &Path,
        root: &Path,
        head: &str,
        baseline: &str,
        path: &[u8],
        previous: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        working_review_patch_with_whitespace(git, root, head, baseline, path, previous, false)
    }

    #[cfg(all(test, unix))]
    fn working_review_patch_with_whitespace(
        git: &Path,
        root: &Path,
        head: &str,
        baseline: &str,
        path: &[u8],
        previous: Option<&[u8]>,
        ignore_whitespace: bool,
    ) -> Option<Vec<u8>> {
        working_review_patch_with_context(
            git,
            root,
            head,
            baseline,
            path,
            previous,
            ignore_whitespace,
            false,
        )
    }

    pub(super) fn working_review_patch_with_context(
        git: &Path,
        root: &Path,
        head: &str,
        baseline: &str,
        path: &[u8],
        previous: Option<&[u8]>,
        ignore_whitespace: bool,
        expanded_context: bool,
    ) -> Option<Vec<u8>> {
        let directory = worktree(git, root)?;
        if review_head(git, &directory)? != head {
            return None;
        }
        let mut value = review_worktree_file_at_head(git, root, baseline, head, path)?;
        if let Some(previous) = previous {
            if previous == path || value.committed.is_some() {
                return None;
            }
            let old = review_worktree_file_at_head(git, root, baseline, head, previous)?;
            let original = old.committed?;
            if old.working.is_some()
                || value.normalized_working().ok()?.as_deref() != Some(original.bytes.as_slice())
            {
                return None;
            }
            value.committed = Some(original);
        }
        let mut patch = crate::review_worktree_patch::working_patch_with_context(
            &value,
            ignore_whitespace,
            expanded_context,
        )
        .ok()?;
        if expanded_context && patch.len() > DIFF_FILE_LIMIT {
            return None;
        }
        if previous.is_some() && patch.is_empty() {
            patch.extend_from_slice(
                b"diff --git a/working-file b/working-file\nsimilarity index 100%\n",
            );
        }
        if review_head(git, &directory)? != head {
            return None;
        }
        Some(patch)
    }

    pub(super) fn review_worktree_file(
        git: &Path,
        root: &Path,
        base_oid: &str,
        path: &[u8],
    ) -> Option<crate::review_index::FileComparison> {
        let directory = worktree(git, root)?;
        let head = review_head(git, &directory)?;
        review_worktree_file_at_head(git, root, base_oid, &head, path)
    }

    fn review_worktree_file_at_head(
        git: &Path,
        root: &Path,
        base_oid: &str,
        head: &str,
        path: &[u8],
    ) -> Option<crate::review_index::FileComparison> {
        let unborn = base_oid == head && head.starts_with("unborn:refs/heads/");
        if (!unborn && !full_oid(base_oid))
            || path
                .split(|b| *b == b'/')
                .any(|name| name.eq_ignore_ascii_case(b".git"))
        {
            return None;
        }
        let literal = literal_pathspec(path)?;
        let directory = worktree(git, root)?;
        let oid = base_oid.to_ascii_lowercase();
        let tree = if unborn {
            Vec::new()
        } else {
            if !is_exact_commit(git, &directory, &oid)? {
                return None;
            }
            let args = ["ls-tree", "--full-tree", "-r", "-z", &oid, "--"];
            let mut args: Vec<&OsStr> = args.into_iter().map(OsStr::new).collect();
            args.push(&literal);
            run_with_limit(git, &directory, &args, MAX_OUTPUT, DIFF_TIMEOUT)?
        };
        let records = crate::review_worktree_candidates::parse_tree(&tree)?;
        let baseline = match records.as_slice() {
            [] => None,
            [only] if only.path == path && only.oid.len() == oid.len() => Some(only),
            _ => return None,
        };
        let trust_mode = trust_executable_bit(git, &directory)?;
        let args = ["ls-files", "-z", "--stage", "--"];
        let mut args: Vec<&OsStr> = args.into_iter().map(OsStr::new).collect();
        args.push(&literal);
        let read_index = || run_with_limit(git, &directory, &args, MAX_OUTPUT, DIFF_TIMEOUT);
        let before = read_index()?;
        let index = crate::review_index::parse_index(&before)?;
        let executable = match index.as_slice() {
            [] => false,
            [entry] if entry.path == path && entry.stage == 0 && entry.mode == 0o100644 => false,
            [entry] if entry.path == path && entry.stage == 0 && entry.mode == 0o100755 => true,
            _ => return None,
        };
        let deleted = || {
            if before.is_empty() {
                let paths = staged_deletions(git, &directory, head, &[&literal])?;
                match paths.len() {
                    0 => Some(false),
                    1 if paths.contains(path) => Some(true),
                    _ => None,
                }
            } else {
                Some(false)
            }
        };
        let removed = deleted()?;
        let file = file_from_tree(
            git,
            &directory,
            root,
            path,
            baseline,
            (!trust_mode).then_some(executable),
            None,
            None,
            removed,
        )?;
        (review_head(git, &directory)? == head
            && read_index()? == before
            && trust_executable_bit(git, &directory)? == trust_mode
            && deleted()? == removed)
            .then_some(file)
    }

    fn file_from_tree(
        git: &Path,
        directory: &Folder,
        root: &Path,
        path: &[u8],
        baseline: Option<&crate::review_worktree_candidates::TreeEntry>,
        override_executable: Option<bool>,
        attributes: Option<crate::review_index::ReviewAttributes>,
        stored: Option<&std::collections::BTreeMap<String, Vec<u8>>>,
        deleted_from_index: bool,
    ) -> Option<crate::review_index::FileComparison> {
        use crate::review_index::{FileComparison, FileVersion};
        literal_pathspec(path)?;
        if path
            .split(|b| *b == b'/')
            .any(|part| part.eq_ignore_ascii_case(b".git"))
        {
            return None;
        }
        let committed = if let Some(base) = baseline {
            if path != base.path || !matches!(base.mode, 0o100644 | 0o100755) {
                return None;
            }
            let blob_oid = base.oid.as_str();
            if !full_oid(blob_oid) {
                return None;
            }
            let bytes = match stored {
                Some(cache) => cache.get(blob_oid)?.clone(),
                None => review_blob_batch(git, directory, &[blob_oid])?.remove(blob_oid)?,
            };
            Some(FileVersion {
                executable: base.mode == 0o100755,
                bytes,
            })
        } else {
            None
        };
        let relative = git_path(path)?;
        let working = if deleted_from_index {
            None
        } else {
            match crate::project_file_views::open_regular_file(root, relative) {
                Ok((file, len)) => {
                    if len > DIFF_FILE_LIMIT as u64 {
                        return None;
                    }
                    let before = file.metadata().ok()?;
                    let mut bytes = Vec::with_capacity(len as usize);
                    (&file)
                        .take(DIFF_FILE_LIMIT as u64 + 1)
                        .read_to_end(&mut bytes)
                        .ok()?;
                    let after = file.metadata().ok()?;
                    if bytes.len() as u64 != len
                        || after.len() != len
                        || before.modified().ok()? != after.modified().ok()?
                    {
                        return None;
                    }
                    Some(FileVersion {
                        executable: override_executable
                            .unwrap_or_else(|| executable(&after, committed.as_ref())),
                        bytes,
                    })
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return None,
            }
        };
        let attributes = match attributes {
            Some(value) => value,
            None => read_attributes(git, directory, &[path])?.pop()?,
        };
        Some(FileComparison {
            committed,
            working,
            attributes,
        })
    }

    fn read_attributes(
        git: &Path,
        directory: &Folder,
        paths: &[&[u8]],
    ) -> Option<Vec<crate::review_index::ReviewAttributes>> {
        let switches = [
            "check-attr",
            "-z",
            "filter",
            "text",
            "eol",
            "working-tree-encoding",
            "diff",
            "--",
        ];
        let mut args: Vec<&OsStr> = switches.into_iter().map(OsStr::new).collect();
        for path in paths {
            args.push(git_path(path)?.as_os_str());
        }
        let attr = run_with_limit(git, directory, &args, DIFF_FILE_LIMIT, TIMEOUT)?;
        crate::review_index::parse_review_attribute_batch(&attr, paths.iter().copied())
    }

    /// Read only the exact raw, verified objects; never use --filters or
    /// --textconv. Preflight sizes so one oversized object can't hide the
    /// ordinary paths that share its batch.
    fn review_blob_batch(
        git: &Path,
        directory: &Folder,
        oids: &[&str],
    ) -> Option<std::collections::BTreeMap<String, Vec<u8>>> {
        use std::collections::{BTreeMap, BTreeSet};
        if oids.len() > 16 || !oids.iter().all(|oid| full_oid(oid)) {
            return None;
        }
        let ids: Vec<_> = oids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let request = |items: &[&str]| items.join("\n") + "\n";
        if ids.is_empty() {
            return Some(BTreeMap::new());
        }
        let raw = run_with_input(
            git,
            directory,
            &["cat-file", "--batch-check"],
            MAX_OUTPUT,
            TIMEOUT,
            Some(request(&ids).as_bytes()),
        )?;
        let mut rows = raw.strip_suffix(b"\n")?.split(|byte| *byte == b'\n');
        let mut accepted = Vec::new();
        for oid in ids {
            let row = rows.next()?;
            let mut fields = row.split(|byte| *byte == b' ');
            if fields.next()? != oid.as_bytes() {
                return None;
            }
            let kind = fields.next()?;
            if kind == b"missing" || kind == b"ambiguous" {
                if fields.next().is_some() {
                    return None;
                }
                continue;
            }
            let size = std::str::from_utf8(fields.next()?)
                .ok()?
                .parse::<usize>()
                .ok()?;
            if fields.next().is_some() {
                return None;
            }
            if kind == b"blob" && size <= DIFF_FILE_LIMIT {
                accepted.push((oid, size));
            }
        }
        if rows.next().is_some() {
            return None;
        }
        if accepted.is_empty() {
            return Some(BTreeMap::new());
        }
        let sizes: usize = accepted.iter().map(|(_, size)| size + 96).sum();
        let ids: Vec<_> = accepted.iter().map(|(id, _)| *id).collect();
        let content = run_with_input(
            git,
            directory,
            &["cat-file", "--batch"],
            sizes,
            TIMEOUT,
            Some(request(&ids).as_bytes()),
        )?;
        let mut content = content.as_slice();
        let mut result = BTreeMap::new();
        for (oid, size) in accepted {
            let line = format!("{oid} blob {size}\n");
            content = content.strip_prefix(line.as_bytes())?;
            let (bytes, rest) = content.split_at_checked(size)?;
            result.insert(oid.to_owned(), bytes.to_vec());
            content = rest.strip_prefix(b"\n")?;
        }
        content.is_empty().then_some(result)
    }

    fn full_oid(oid: &str) -> bool {
        matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
    }

    const REVIEW_COMMIT_LIMIT: usize = 100;
    const REVIEW_COMMIT_BYTES: usize = 128 * 1024;

    pub(super) fn review_commits(
        git: &Path,
        root: &Path,
        merge_base: &str,
        head: &str,
    ) -> Option<ReviewCommitList> {
        if !full_oid(merge_base) || !full_oid(head) || merge_base.len() != head.len() {
            return None;
        }
        let directory = worktree(git, root)?;
        let base = merge_base.to_ascii_lowercase();
        let head = head.to_ascii_lowercase();
        if !is_exact_commit(git, &directory, &base)? || !is_exact_commit(git, &directory, &head)? {
            return None;
        }
        let range = format!("{base}..{head}");
        let limit = format!("--max-count={}", REVIEW_COMMIT_LIMIT + 1);
        let result = run_with_limit(
            git,
            &directory,
            &[
                "log",
                "-z",
                "--no-notes",
                "--no-show-signature",
                "--format=%H%x00%s%x00%cI%x00%ct",
                &limit,
                &range,
                "--",
            ],
            REVIEW_COMMIT_BYTES,
            DIFF_TIMEOUT,
        )?;
        parse_review_commits(&result, head.len())
    }

    fn parse_review_commits(raw: &[u8], oid_length: usize) -> Option<ReviewCommitList> {
        let mut commits = Vec::new();
        if !raw.is_empty() {
            let mut fields = raw.strip_suffix(b"\0")?.split(|b| *b == 0);
            while let Some(id) = fields.next() {
                let sha = std::str::from_utf8(id).ok()?;
                if !full_oid(sha) || sha.len() != oid_length {
                    return None;
                }
                let subject = String::from_utf8_lossy(fields.next()?)
                    .chars()
                    .take(300)
                    .collect();
                let date = std::str::from_utf8(fields.next()?).ok()?;
                if date.len() < 20
                    || !date
                        .bytes()
                        .all(|c| c.is_ascii_digit() || b"+-:TZ".contains(&c))
                {
                    return None;
                }
                let committed_unix_seconds =
                    std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
                commits.push(ReviewCommit {
                    sha: sha.to_owned(),
                    subject,
                    committed_at: date.to_owned(),
                    committed_unix_seconds,
                });
            }
        }
        let truncated = commits.len() > REVIEW_COMMIT_LIMIT;
        commits.truncate(REVIEW_COMMIT_LIMIT);
        Some(ReviewCommitList { commits, truncated })
    }

    fn output_line(raw: Vec<u8>) -> Option<String> {
        let text = String::from_utf8(raw).ok()?;
        let line = text.strip_suffix('\n')?;
        (!line.is_empty() && !line.chars().any(char::is_control)).then(|| line.to_owned())
    }

    fn exact_ref(git: &Path, directory: &Folder, full: &str) -> Option<String> {
        if !full.starts_with("refs/heads/") && !full.starts_with("refs/remotes/") {
            return None;
        }
        let oid = output_line(run(
            git,
            directory,
            &["show-ref", "--verify", "--hash", "--", full],
        )?)?;
        full_oid(&oid).then_some(oid)
    }

    fn remote_or_full(git: &Path, directory: &Folder, name: &str) -> Option<String> {
        if name.starts_with("refs/") {
            return exact_ref(git, directory, name);
        }
        if name.contains('/') {
            return exact_ref(git, directory, &format!("refs/remotes/{name}"));
        }
        None
    }

    fn tracked_base(git: &Path, directory: &Folder, branch: &str) -> Option<(String, String)> {
        let rev = format!("refs/heads/{branch}@{{upstream}}");
        let full = output_line(run(
            git,
            directory,
            &[
                "rev-parse",
                "--symbolic-full-name",
                "--verify",
                "--end-of-options",
                &rev,
            ],
        )?)?;
        let short = full.strip_prefix("refs/remotes/")?.to_owned();
        Some((short, exact_ref(git, directory, &full)?))
    }

    fn remote_head(git: &Path, directory: &Folder, remote: &str) -> Option<String> {
        let prefix = format!("refs/remotes/{remote}/");
        let full = output_line(run(
            git,
            directory,
            &["symbolic-ref", "--quiet", &format!("{prefix}HEAD")],
        )?)?;
        exact_ref(git, directory, &full)?;
        full.strip_prefix(&prefix).map(str::to_owned)
    }

    fn automatic_base(git: &Path, directory: &Folder, current: &str) -> Option<(String, String)> {
        comparison_base(git, directory, current, true)
    }

    fn comparison_base(
        git: &Path,
        directory: &Folder,
        current: &str,
        allow_current: bool,
    ) -> Option<(String, String)> {
        let setting = |suffix: &str| {
            let key = format!("branch.{current}.{suffix}");
            output_line(run(git, directory, &["config", "--local", "--get", &key])?)
        };
        if let Some(full) = setting("t3-merge-base-ref")
            && let Some(oid) = exact_ref(git, directory, &full)
        {
            let short = full.strip_prefix("refs/remotes/").unwrap_or(&full);
            let label = if exact_ref(git, directory, &format!("refs/heads/{short}")).is_some() {
                full
            } else {
                short.to_owned()
            };
            return Some((label, oid));
        }
        let configured = setting("t3-merge-base").or_else(|| setting("gh-merge-base"));
        if let Some(name) = configured.as_deref() {
            if let Some(oid) = remote_or_full(git, directory, name) {
                if !name.starts_with("refs/") && name.contains('/') {
                    let branch = format!("refs/heads/{name}");
                    if let Some(local) = exact_ref(git, directory, &branch) {
                        return Some((branch, local));
                    }
                }
                return Some((name.to_owned(), oid));
            }
            if name != current
                && let Some(base) = tracked_base(git, directory, name)
            {
                return Some(base);
            }
        }
        let remotes = run(git, directory, &["remote"])
            .and_then(|raw| String::from_utf8(raw).ok())
            .unwrap_or_default();
        let primary = if remotes.lines().any(|r| r == "origin") {
            Some("origin")
        } else {
            remotes.lines().next()
        };
        let remote_default = primary.and_then(|remote| remote_head(git, directory, remote));
        for name in [
            configured.as_deref(),
            remote_default.as_deref(),
            Some("main"),
            Some("master"),
        ]
        .into_iter()
        .flatten()
        {
            let prefix = primary.map(|remote| format!("{remote}/"));
            let candidate = name
                .strip_prefix("origin/")
                .or_else(|| {
                    prefix
                        .as_deref()
                        .and_then(|prefix| name.strip_prefix(prefix))
                })
                .unwrap_or(name);
            if candidate == current {
                if !allow_current {
                    continue;
                }
                if let Some(base) = tracked_base(git, directory, current) {
                    return Some(base);
                }
            }
            if let Some(remote) = primary {
                let label = format!("{remote}/{candidate}");
                if let Some(oid) = exact_ref(git, directory, &format!("refs/remotes/{label}")) {
                    return Some((label, oid));
                }
            }
            if candidate != current
                && let Some(oid) = exact_ref(git, directory, &format!("refs/heads/{candidate}"))
            {
                return Some((candidate.to_owned(), oid));
            }
        }
        None
    }

    pub(super) fn comparison_refs(git: &Path, root: &Path) -> Option<ComparisonRefs> {
        let directory = worktree(git, root)?;
        let current =
            run(git, &directory, &["symbolic-ref", "--quiet", "HEAD"]).and_then(|raw| branch(&raw));
        let automatic = current
            .as_deref()
            .and_then(|head| automatic_base(git, &directory, head))
            .map(|(name, _)| name);
        let refs = run_with_limit(
            git,
            &directory,
            &[
                "for-each-ref",
                "--sort=refname",
                "--format=%(refname)%00%(symref)%00%(objecttype)",
                "--",
                "refs/heads",
                "refs/remotes",
            ],
            1024 * 1024,
            DIFF_TIMEOUT,
        )?;
        let mut local = Vec::new();
        let mut remote = Vec::new();
        for row in refs.split(|ch| *ch == b'\n').filter(|row| !row.is_empty()) {
            let [full, symbolic, object_type]: [&[u8]; 3] = row
                .split(|ch| *ch == 0)
                .collect::<Vec<_>>()
                .try_into()
                .ok()?;
            if !symbolic.is_empty() || object_type != b"commit" {
                continue;
            }
            let Ok(full) = std::str::from_utf8(full) else {
                continue;
            };
            if full.chars().any(char::is_control) {
                continue;
            }
            if let Some(name) = full.strip_prefix("refs/heads/") {
                if Some(name) != current.as_deref() {
                    local.push(ComparisonRef {
                        name: name.into(),
                        full: full.into(),
                        remote: None,
                    });
                }
            } else if let Some(name) = full.strip_prefix("refs/remotes/")
                && let Some((host, branch)) = name.split_once('/')
                && branch != "HEAD"
            {
                remote.push(ComparisonRef {
                    name: name.into(),
                    full: full.into(),
                    remote: Some(host.into()),
                });
            }
        }
        Some(ComparisonRefs {
            head: current.unwrap_or_else(|| "HEAD".into()),
            automatic,
            local,
            remote,
        })
    }

    pub(super) fn review_range(
        git: &Path,
        root: &Path,
        explicit_base: Option<&str>,
    ) -> Option<ReviewRange> {
        let directory = worktree(git, root)?;
        let head = output_line(run(
            git,
            &directory,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )?)?;
        if !full_oid(&head) {
            return None;
        }
        let selected = match explicit_base {
            Some(name) => {
                let name = name.trim();
                let oid = remote_or_full(git, &directory, name)
                    .or_else(|| exact_ref(git, &directory, &format!("refs/heads/{name}")))
                    .or_else(|| {
                        (full_oid(name)
                            && is_exact_commit(git, &directory, &name.to_ascii_lowercase())
                                == Some(true))
                        .then(|| name.to_ascii_lowercase())
                    })?;
                Some((name.to_owned(), oid))
            }
            None => run(git, &directory, &["symbolic-ref", "--quiet", "HEAD"])
                .and_then(|raw| branch(&raw))
                .and_then(|current| automatic_base(git, &directory, &current)),
        };
        let (base_label, merge_base) = match selected {
            Some((label, value)) => {
                let merge_base = output_line(run_with_limit(
                    git,
                    &directory,
                    &["merge-base", "--end-of-options", &value, &head],
                    MAX_OUTPUT,
                    DIFF_TIMEOUT,
                )?)?;
                if !full_oid(&merge_base) || merge_base.len() != head.len() {
                    return None;
                }
                (Some(label), merge_base)
            }
            None => (None, head.clone()),
        };
        Some(ReviewRange {
            base_label,
            merge_base,
            head,
        })
    }

    fn is_exact_commit(git: &Path, directory: &Folder, oid: &str) -> Option<bool> {
        // A branch can itself have a hex-looking name. Do not accept
        // a symbolic result when the caller selected an object ID.
        let resolved = run(
            git,
            directory,
            &["rev-parse", "--verify", "--end-of-options", oid],
        )?;
        Some(
            resolved.strip_suffix(b"\n")? == oid.as_bytes()
                && run(git, directory, &["cat-file", "-t", oid])? == b"commit\n",
        )
    }

    pub(super) fn probe_commit(
        git: &Path,
        root: &Path,
        oid: &str,
        ignore_whitespace: bool,
    ) -> Option<CommitDiff> {
        if !full_oid(oid) {
            return None;
        }
        let directory = worktree(git, root)?;
        let head = oid.to_ascii_lowercase();
        if !is_exact_commit(git, &directory, &head)? {
            return None;
        }
        let object = run_with_limit(
            git,
            &directory,
            &["cat-file", "commit", &head],
            COMMIT_OBJECT_LIMIT,
            TIMEOUT,
        )?;
        let separator = object.windows(2).position(|pair| pair == b"\n\n")?;
        let headers = std::str::from_utf8(&object[..separator]).ok()?;
        let message = String::from_utf8_lossy(&object[separator + 2..]);
        let parents: Vec<_> = headers
            .lines()
            .filter_map(|line| line.strip_prefix("parent "))
            .collect();
        if !parents.iter().all(|p| p.len() == head.len() && full_oid(p)) {
            return None;
        }
        let first_parent = parents.first().map(|p| p.to_ascii_lowercase());
        let subject = message
            .trim_start_matches('\n')
            .lines()
            .take_while(|line| !line.trim().is_empty())
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
        let mut args = diff_tree_args();
        args.extend(["--raw", "--numstat", "-z"]);
        if ignore_whitespace {
            args.push("--ignore-all-space");
        }
        if let Some(parent) = &first_parent {
            if !is_exact_commit(git, &directory, parent)? {
                return None;
            }
            args.push(parent);
        } else {
            args.push("--root");
        }
        args.extend([head.as_str(), "--"]);
        let metadata = run_with_limit(git, &directory, &args, DIFF_STAT_LIMIT, DIFF_TIMEOUT)?;
        let diff = CommitDiff {
            head,
            first_parent,
            subject,
            ignore_whitespace,
            metadata: metadata.into(),
        };
        diff.files().ok()?;
        Some(diff)
    }

    fn diff_tree_args() -> Vec<&'static str> {
        vec![
            "-c",
            "diff.suppressBlankEmpty=false",
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--find-renames",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--submodule=short",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ]
    }

    /// Windows does not keep this with the file, so it stays as committed.
    fn executable(
        file: &std::fs::Metadata,
        committed: Option<&crate::review_index::FileVersion>,
    ) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = committed;
            file.permissions().mode() & 0o100 != 0
        }
        #[cfg(windows)]
        {
            let _ = file;
            committed.is_some_and(|committed| committed.executable)
        }
    }

    fn literal_pathspec(path: &[u8]) -> Option<OsString> {
        if path.contains(&0)
            || path
                .split(|b| *b == b'/')
                .any(|p| matches!(p, b"" | b"." | b".."))
        {
            return None;
        }
        let mut spec = OsString::from(":(literal)");
        spec.push(git_path(path)?);
        Some(spec)
    }

    #[cfg(all(test, unix))]
    fn file_patch(
        git: &Path,
        root: &Path,
        diff: &CommitDiff,
        path: &[u8],
        ignore_whitespace: bool,
    ) -> Option<Vec<u8>> {
        file_patch_with_context(git, root, diff, path, ignore_whitespace, false)
    }

    pub(super) fn file_patch_with_context(
        git: &Path,
        root: &Path,
        diff: &CommitDiff,
        path: &[u8],
        ignore_whitespace: bool,
        expanded_context: bool,
    ) -> Option<Vec<u8>> {
        let file = diff
            .files()
            .ok()?
            .into_iter()
            .find(|file| file.path == path)?;
        let pathspec = literal_pathspec(file.path)?;
        let previous = match file.previous_path {
            Some(path) => Some(literal_pathspec(path)?),
            None => None,
        };
        let directory = worktree(git, root)?;
        let head = &diff.head;
        if !is_exact_commit(git, &directory, head)? {
            return None;
        }
        let mut args = diff_tree_args();
        args.push("--patch");
        if expanded_context {
            // The display reads bounded output and later proves exactly
            // which line ranges the expansion may add to the current patch.
            args.push("--unified=1048576");
        }
        if ignore_whitespace {
            args.push("--ignore-all-space");
        }
        if let Some(parent) = &diff.first_parent {
            if !is_exact_commit(git, &directory, parent)? {
                return None;
            }
            args.push(parent);
        } else {
            args.push("--root");
        }
        args.extend([head.as_str(), "--"]);
        let mut args: Vec<&OsStr> = args.into_iter().map(OsStr::new).collect();
        if let Some(previous) = &previous {
            args.push(previous);
        }
        args.push(&pathspec);
        run_with_limit(git, &directory, &args, DIFF_FILE_LIMIT, DIFF_TIMEOUT)
    }

    fn branch(stdout: &[u8]) -> Option<String> {
        let branch =
            std::str::from_utf8(stdout.strip_suffix(b"\n")?.strip_prefix(b"refs/heads/")?).ok()?;
        (!branch.is_empty() && !branch.chars().any(char::is_control)).then(|| branch.to_owned())
    }

    fn command(git: &Path) -> Command {
        let mut command = Command::new(git);
        command
            .env_clear()
            .envs([
                ("HOME", "/dev/null"),
                ("XDG_CONFIG_HOME", "/dev/null"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_CONFIG_SYSTEM", "/dev/null"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_ALLOW_PROTOCOL", ""),
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_OPTIONAL_LOCKS", "0"),
                ("GIT_NO_LAZY_FETCH", "1"),
                ("GIT_NO_REPLACE_OBJECTS", "1"),
                ("LC_ALL", "C"),
            ])
            .args([
                "--no-pager",
                "--git-dir=.git",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "maintenance.auto=false",
                "-c",
                "gc.auto=0",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    }

    fn run(git: &Path, directory: &Folder, args: &[&str]) -> Option<Vec<u8>> {
        run_with_limit(git, directory, args, MAX_OUTPUT, TIMEOUT)
    }

    fn run_with_limit<S: AsRef<OsStr>>(
        git: &Path,
        directory: &Folder,
        args: &[S],
        max_output: usize,
        timeout: Duration,
    ) -> Option<Vec<u8>> {
        run_with_input(git, directory, args, max_output, timeout, None)
    }

    fn run_with_input<S: AsRef<OsStr>>(
        git: &Path,
        directory: &Folder,
        args: &[S],
        max_output: usize,
        timeout: Duration,
        input: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let mut command = command(git);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        anchor_process(command.args(args), directory).ok()?;
        let mut child = command.spawn().ok()?;
        let stdout = child.stdout.take().expect("piped Git stdout");
        let stdin = child.stdin.take();
        thread::scope(|scope| {
            let writer = stdin
                .zip(input)
                .map(|(mut stdin, bytes)| scope.spawn(move || stdin.write_all(bytes)));
            let reader = scope.spawn(|| {
                let mut result = Vec::new();
                stdout
                    .take((max_output + 1) as u64)
                    .read_to_end(&mut result)?;
                std::io::Result::Ok(result)
            });
            let status = wait_bounded(&mut child, timeout).ok()?;
            if let Some(writer) = writer {
                writer.join().ok()?.ok()?;
            }
            let output = reader.join().ok()?.ok()?;
            (status.success() && output.len() <= max_output).then_some(output)
        })
    }

    #[cfg(all(test, target_os = "linux"))]
    mod tests {
        use super::*;
        use std::{ffi::OsStr, fs, os::unix::fs::symlink, path::PathBuf};

        struct Fixture(PathBuf);

        impl Fixture {
            fn new() -> Self {
                let path = std::env::temp_dir()
                    .real_path()
                    .unwrap()
                    .join(format!("butler-branch-{}", uuid::Uuid::new_v4()));
                fs::create_dir(&path).unwrap();
                Self(path)
            }
        }

        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        const GIT: &str = "/usr/bin/git";

        fn fixture_git(root: &Path, args: &[&str]) {
            assert!(
                Command::new(GIT)
                    .env_clear()
                    .current_dir(root)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .args([
                        "-c",
                        "core.hooksPath=/dev/null",
                        "-c",
                        "user.name=Offline fixture",
                        "-c",
                        "user.email=offline@example.test"
                    ])
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        }

        #[test]
        fn named_head_in_normal_unborn_and_linked_worktrees_but_not_detached_or_plain() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = fixture.0.join("normal checkout");
            fs::create_dir(&root).unwrap();
            assert_eq!(probe(git, &root), None);
            fixture_git(
                &root,
                &["init", "--initial-branch=owner/unborn", "--template="],
            );
            assert_eq!(probe(git, &root).as_deref(), Some("owner/unborn"));
            assert!(!root.join(".git/index").exists());
            let child = root.join("unregistered subtree");
            fs::create_dir(&child).unwrap();
            assert_eq!(probe(git, &child), None);
            fixture_git(&root, &["commit", "--allow-empty", "-m", "offline fixture"]);
            let linked = fixture.0.join("linked worktree");
            fixture_git(
                &root,
                &[
                    "worktree",
                    "add",
                    "-b",
                    "feature/linked",
                    linked.to_str().unwrap(),
                ],
            );
            assert!(linked.join(".git").is_file());
            assert_eq!(probe(git, &linked).as_deref(), Some("feature/linked"));
            assert_eq!(probe(git, &root).as_deref(), Some("owner/unborn"));
            let git_file = fs::read_to_string(linked.join(".git")).unwrap();
            let worktree_git_dir = Path::new(git_file.strip_prefix("gitdir: ").unwrap().trim());
            let commit = Command::new(GIT)
                .env_clear()
                .current_dir(&linked)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            assert!(commit.status.success());
            fs::write(worktree_git_dir.join("HEAD"), commit.stdout).unwrap();
            assert_eq!(probe(git, &linked), None);
            assert_eq!(fs::read_to_string(linked.join(".git")).unwrap(), git_file);
            let alias = fixture.0.join("noncanonical alias");
            symlink(&root, &alias).unwrap();
            assert_eq!(probe(git, &alias), None);
            let deceptive = fixture.0.join("untrusted git symlink");
            fs::create_dir(&deceptive).unwrap();
            symlink(root.join(".git"), deceptive.join(".git")).unwrap();
            assert_eq!(probe(git, &deceptive), None);
            fs::remove_file(deceptive.join(".git")).unwrap();
            fs::write(deceptive.join(".git"), b"malformed git file").unwrap();
            assert_eq!(probe(git, &deceptive), None);

            let bare = fixture.0.join("bare");
            fs::create_dir(&bare).unwrap();
            fixture_git(&bare, &["init", "--bare", "--template="]);
            assert_eq!(probe(git, &bare), None);
        }

        #[test]
        fn comparison_targets_are_exact_distinct_local_and_cached_remote_refs() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let temp = Fixture::new();
            let root = &temp.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fixture_git(root, &["commit", "--allow-empty", "-m", "Baseline"]);
            fixture_git(root, &["branch", "stable"]);
            fixture_git(root, &["branch", "origin/stable"]);
            fixture_git(root, &["update-ref", "refs/remotes/origin/stable", "HEAD"]);
            fixture_git(
                root,
                &["update-ref", "refs/remotes/upstream/stable", "HEAD"],
            );
            fixture_git(
                root,
                &[
                    "symbolic-ref",
                    "refs/remotes/origin/HEAD",
                    "refs/remotes/origin/stable",
                ],
            );
            fixture_git(root, &["checkout", "-b", "feature/current"]);
            let index_before = fs::read(root.join(".git/index")).ok();
            let found = comparison_refs(git, root).unwrap();
            assert_eq!(found.head, "feature/current");
            assert_eq!(found.automatic.as_deref(), Some("main"));
            assert_eq!(
                found
                    .local
                    .iter()
                    .map(|item| item.name.as_str())
                    .collect::<Vec<_>>(),
                ["main", "origin/stable", "stable"]
            );
            assert_eq!(
                found
                    .remote
                    .iter()
                    .map(|item| (item.name.as_str(), item.remote.as_deref()))
                    .collect::<Vec<_>>(),
                [
                    ("origin/stable", Some("origin")),
                    ("upstream/stable", Some("upstream"))
                ]
            );
            for target in found.local.iter().chain(&found.remote) {
                let result = review_range(git, root, Some(&target.full)).unwrap();
                assert_eq!(result.base_label.as_deref(), Some(target.full.as_str()));
            }
            assert_eq!(probe(git, root).as_deref(), Some("feature/current"));
            assert_eq!(fs::read(root.join(".git/index")).ok(), index_before);
        }

        #[test]
        fn complete_context_reads_keep_the_git_baseline_and_reject_a_stale_working_patch() {
            use crate::review_context::expanded_gaps;
            use crate::review_patch::parse_file_patch;
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let temp = Fixture::new();
            let root = &temp.0;
            const NAME: &str = "context source.txt";
            let base: String = (1..=36)
                .map(|n| format!("original line {n:02}\n"))
                .collect();
            let committed = base
                .replace("original line 09", "committed amber line 09")
                .replace("original line 26", "committed copper line 26");
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            let path = root.join(NAME);
            fs::write(&path, &base).unwrap();
            fixture_git(root, &["add", "--", NAME]);
            fixture_git(root, &["commit", "-m", "Baseline"]);
            fs::write(&path, &committed).unwrap();
            fixture_git(root, &["add", "--", NAME]);
            fixture_git(root, &["commit", "-m", "Two exact changes"]);
            let directory = worktree(git, root).unwrap();
            let head = read_head(git, &directory).unwrap();
            let index = fs::read(root.join(".git/index")).unwrap();
            let commit = probe_commit(git, root, &head, false).unwrap();
            let partial =
                file_patch_with_context(git, root, &commit, NAME.as_bytes(), false, false).unwrap();
            let local = committed.replace("original line 18", "working teal line 18");
            fs::write(&path, &local).unwrap();
            let full =
                file_patch_with_context(git, root, &commit, NAME.as_bytes(), false, true).unwrap();
            let full = parse_file_patch(&full).unwrap();
            let old = parse_file_patch(&partial).unwrap();
            let gaps = expanded_gaps(&old, &full).unwrap();
            assert_eq!(
                gaps.iter().map(|gap| gap.lines.len()).collect::<Vec<_>>(),
                [5, 10, 7]
            );
            assert_eq!(gaps[1].lines[5].text, b"original line 18");
            assert!(
                file_patch_with_context(git, root, &commit, b"not registered", false, true)
                    .is_none()
            );
            let first = working_review_patch_with_context(
                git,
                root,
                &head,
                &head,
                NAME.as_bytes(),
                None,
                false,
                false,
            )
            .unwrap();
            let full_live = working_review_patch_with_context(
                git,
                root,
                &head,
                &head,
                NAME.as_bytes(),
                None,
                false,
                true,
            )
            .unwrap();
            let first = parse_file_patch(&first).unwrap();
            let live = parse_file_patch(&full_live).unwrap();
            let working_gaps = expanded_gaps(&first, &live).unwrap();
            assert!(!working_gaps.is_empty());
            assert_eq!(working_gaps[0].lines[0].text, b"original line 01");
            let second = local.replace("original line 34", "new external edit");
            fs::write(&path, &second).unwrap();
            let stale = working_review_patch_with_context(
                git,
                root,
                &head,
                &head,
                NAME.as_bytes(),
                None,
                false,
                true,
            )
            .unwrap();
            assert!(expanded_gaps(&first, &parse_file_patch(&stale).unwrap()).is_none());
            assert_eq!(fs::read(&path).unwrap(), second.as_bytes());
            assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
        }

        #[test]
        fn commit_diff_reads_root_and_merge_first_parent_without_reading_dirty_files() {
            use crate::diff_metadata::ChangeType;
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            let head = || {
                let output = Command::new(GIT)
                    .env_clear()
                    .current_dir(root)
                    .args(["rev-parse", "HEAD"])
                    .output()
                    .unwrap();
                assert!(output.status.success());
                String::from_utf8(output.stdout).unwrap().trim().to_owned()
            };
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("same"), b"base\n").unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "First line\nsecond line"]);
            let first = head();
            let added = probe_commit(git, root, &first, false).unwrap();
            assert_eq!(added.first_parent, None);
            assert_eq!(added.subject, "First line second line");
            assert_eq!(added.files().unwrap()[0].change, Some(ChangeType::New));
            fixture_git(root, &["checkout", "-b", "feature"]);
            fs::rename(root.join("same"), root.join("renamed")).unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Rename"]);
            fixture_git(root, &["checkout", "main"]);
            fs::write(root.join("only-on-main"), b"current main\n").unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Main change"]);
            let main = head();
            fixture_git(root, &["merge", "--no-ff", "-m", "Merge", "feature"]);
            let merged = head();
            fs::write(root.join("renamed"), b"dirty worktree\n").unwrap();
            fs::write(root.join("untracked"), b"not part of the commit\n").unwrap();
            let index_path = root.join(".git/index");
            let index = fs::read(&index_path).unwrap();
            let inventory = review_worktree_inventory(git, root).unwrap();
            assert!(
                inventory
                    .index
                    .iter()
                    .any(|entry| entry.path == b"renamed" && entry.stage == 0)
            );
            assert_eq!(inventory.untracked, vec![b"untracked".to_vec()]);
            assert_eq!(fs::read(&index_path).unwrap(), index);

            let plan = review_worktree_plan(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(plan.compare_to, merged);
            assert_eq!(
                plan.candidates[b"renamed".as_slice()].indexed_mode,
                Some(0o100644)
            );
            assert!(plan.candidates[b"untracked".as_slice()].untracked);
            let range =
                review_worktree_plan(git, root, WorkingScope::Changes, Some(&first)).unwrap();
            assert_eq!(range.compare_to, first);
            assert!(range.candidates[b"same".as_slice()].baseline.is_some());
            assert!(range.candidates[b"renamed".as_slice()].baseline.is_none());
            let changes =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(changes.omitted, 0);
            let row = changes
                .files
                .iter()
                .find(|row| row.path == b"renamed")
                .unwrap();
            assert_eq!(
                row.summary,
                crate::review_index::WorktreeSummary::Text {
                    added: 1,
                    removed: 1
                }
            );
            assert!(
                changes
                    .files
                    .iter()
                    .any(|row| row.path == b"untracked" && row.change == ChangeType::New)
            );
            let patch = working_review_patch(
                git,
                root,
                &changes.head,
                &changes.baseline,
                b"renamed",
                None,
            )
            .unwrap();
            let parsed = crate::review_patch::parse_file_patch(&patch).unwrap();
            assert_eq!(parsed.hunks[0].lines[0].text, b"base");
            assert_eq!(parsed.hunks[0].lines[1].text, b"dirty worktree");
            assert!(
                working_review_patch(git, root, &first, &changes.baseline, b"renamed", None)
                    .is_none()
            );
            let versions = review_worktree_file(git, root, &merged, b"renamed").unwrap();
            assert_eq!(versions.committed.unwrap().bytes, b"base\n");
            assert_eq!(versions.working.unwrap().bytes, b"dirty worktree\n");
            let versions = review_worktree_file(git, root, &merged, b"untracked").unwrap();
            assert!(versions.committed.is_none());
            assert_eq!(versions.working.unwrap().bytes, b"not part of the commit\n");
            assert!(review_worktree_file(git, root, &merged, b".git/HEAD").is_none());
            assert!(review_worktree_file(git, root, &merged, b"../outside").is_none());
            symlink("/dev/null", root.join("symlink-review")).unwrap();
            assert!(review_worktree_file(git, root, &merged, b"symlink-review").is_none());
            fs::write(
                root.join(".gitattributes"),
                b"renamed filter=sample text eol=lf -diff\n",
            )
            .unwrap();
            let attrs = review_worktree_file(git, root, &merged, b"renamed")
                .unwrap()
                .attributes;
            assert_eq!(
                attrs.filter,
                crate::review_index::Attribute::Named(b"sample".to_vec())
            );
            assert_eq!(attrs.diff, crate::review_index::Attribute::Unset);
            let info = probe_commit(git, root, &merged, false).unwrap();
            assert_eq!(info.first_parent.as_deref(), Some(main.as_str()));
            let diff = info.files().unwrap();
            assert_eq!(diff.len(), 1);
            assert_eq!(diff[0].path, b"renamed");
            assert_eq!(diff[0].previous_path, Some(b"same".as_slice()));
            assert_eq!(diff[0].change, Some(ChangeType::RenamePure));
            let root_range = review_range(git, root, Some(&first)).unwrap();
            assert_eq!(root_range.merge_base, first);
            assert_eq!(root_range.head, merged);
            assert!(review_range(git, root, Some("HEAD~1")).is_none());
            let main_range = review_range(git, root, None).unwrap();
            assert_eq!(main_range.base_label, None);
            assert_eq!(main_range.merge_base, merged);
            fixture_git(
                root,
                &[
                    "config",
                    "branch.main.t3-merge-base-ref",
                    "refs/heads/feature",
                ],
            );
            let configured = review_range(git, root, None).unwrap();
            assert_eq!(configured.base_label.as_deref(), Some("refs/heads/feature"));
            assert_ne!(configured.merge_base, merged);
            let list = review_commits(git, root, &first, &merged).unwrap();
            assert!(!list.truncated);
            assert_eq!(list.commits[0].sha, merged);
            assert_eq!(list.commits[0].subject, "Merge");
            assert_eq!(list.commits.iter().filter(|row| row.sha == main).count(), 1);
            assert_eq!(list.commits.len(), 3);
            assert!(
                review_commits(git, root, &merged, &merged)
                    .unwrap()
                    .commits
                    .is_empty()
            );
            assert!(review_commits(git, root, "HEAD", &merged).is_none());
            let patch = String::from_utf8(file_patch(git, root, &info, b"renamed", false).unwrap())
                .unwrap();
            assert!(patch.contains("rename from same\nrename to renamed"));
            assert!(
                crate::review_patch::parse_file_patch(patch.as_bytes())
                    .unwrap()
                    .hunks
                    .is_empty()
            );
            let root_patch = file_patch(git, root, &added, b"same", false).unwrap();
            let root_hunk = &crate::review_patch::parse_file_patch(&root_patch)
                .unwrap()
                .hunks[0];
            assert_eq!(root_hunk.lines[0].old, None);
            assert_eq!(root_hunk.lines[0].new, Some(1));
            assert_eq!(root_hunk.lines[0].text, b"base");
            assert!(!patch.contains("dirty worktree"));
            assert!(file_patch(git, root, &info, b"*", false).is_none());
            assert!(file_patch(git, root, &info, b"untracked", false).is_none());
            assert_eq!(head(), merged);
            assert_eq!(fs::read(index_path).unwrap(), index);
            assert_eq!(fs::read(root.join("renamed")).unwrap(), b"dirty worktree\n");
            assert!(probe_commit(git, root, "HEAD", false).is_none());
            assert!(probe_commit(git, root, "--ext-diff", false).is_none());
            assert!(probe_commit(git, root, &merged[..7], false).is_none());
            let not_an_oid = "a".repeat(merged.len());
            fixture_git(root, &["branch", &not_an_oid]);
            assert!(probe_commit(git, root, &not_an_oid, false).is_none());

            fs::write(root.join("tool.sh"), b"fixture only\n").unwrap();
            fixture_git(root, &["add", "--", "tool.sh"]);
            fixture_git(root, &["update-index", "--chmod=-x", "--", "tool.sh"]);
            fixture_git(
                root,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    "160000",
                    &first,
                    "nested",
                ],
            );
            fixture_git(root, &["commit", "-m", "Seed the two metadata-only routes"]);
            fixture_git(root, &["update-index", "--chmod=+x", "--", "tool.sh"]);
            fixture_git(
                root,
                &["update-index", "--cacheinfo", "160000", &main, "nested"],
            );
            fixture_git(
                root,
                &["commit", "-m", "Change executable mode and gitlink"],
            );
            let head = head();
            let info = probe_commit(git, root, &head, false).unwrap();
            let files = info.files().unwrap();
            let mode_only = files.iter().find(|f| f.path == b"tool.sh").unwrap();
            assert_eq!((mode_only.additions, mode_only.deletions), (0, 0));
            assert_eq!(mode_only.change, Some(ChangeType::Change));
            let bytes = file_patch(git, root, &info, b"tool.sh", false).unwrap();
            let patch = crate::review_patch::parse_file_patch(&bytes).unwrap();
            assert_eq!(
                patch.mode_change,
                Some(crate::review_patch::ModeChange {
                    old: 0o100644,
                    new: 0o100755
                })
            );
            assert!(patch.hunks.is_empty());
            let gitlink = file_patch(git, root, &info, b"nested", false).unwrap();
            let parsed = crate::review_patch::parse_file_patch(&gitlink).unwrap();
            assert_eq!(
                parsed.hunks[0].lines[0].text,
                format!("Subproject commit {first}").as_bytes()
            );
            assert_eq!(
                parsed.hunks[0].lines[1].text,
                format!("Subproject commit {main}").as_bytes()
            );
            assert!(!root.join("nested").exists());
        }

        #[test]
        fn commit_preview_counts_staged_additions_but_not_untracked_diff_bodies() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("tracked.txt"), b"old tracked line\n").unwrap();
            fixture_git(root, &["add", "--", "tracked.txt"]);
            fixture_git(root, &["commit", "-m", "First"]);
            fs::write(root.join("tracked.txt"), b"new tracked line\n").unwrap();
            fs::write(
                root.join("staged.txt"),
                b"first staged line\nsecond staged line\n",
            )
            .unwrap();
            fs::write(root.join("untracked.txt"), b"one untracked line\n").unwrap();
            fixture_git(root, &["add", "--", "staged.txt"]);
            let before = fs::read(root.join(".git/index")).unwrap();
            let review =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            let row = review
                .files
                .iter()
                .find(|row| row.path == b"untracked.txt")
                .unwrap();
            assert!(row.untracked);
            assert_eq!(
                row.summary,
                crate::review_index::WorktreeSummary::Text {
                    added: 1,
                    removed: 0
                }
            );
            let staged = review
                .files
                .iter()
                .find(|row| row.path == b"staged.txt")
                .unwrap();
            assert!(!staged.untracked);
            let selection = crate::git_commit_selection::Selection::from_review(&review).unwrap();
            let summary = selection
                .files()
                .iter()
                .map(|file| (file.path.as_slice(), file.additions, file.deletions))
                .collect::<Vec<_>>();
            assert_eq!(
                summary,
                [
                    (b"staged.txt".as_slice(), 2, 0),
                    (b"tracked.txt", 1, 1),
                    (b"untracked.txt", 0, 0)
                ]
            );
            assert_eq!(selection.totals(), (3, 1));
            assert_eq!(fs::read(root.join(".git/index")).unwrap(), before);
        }

        #[test]
        fn partial_commit_preflight_reports_exact_excluded_staging_without_touching_it() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let f = Fixture::new();
            let root = &f.0;
            fixture_git(root, &["init", "--initial-branch=fixture", "--template="]);
            for path in ["selected.txt", "other.txt"] {
                fs::write(root.join(path), b"original\n").unwrap();
            }
            fixture_git(root, &["add", "--", "selected.txt", "other.txt"]);
            fixture_git(root, &["commit", "-m", "Disposable preflight fixture"]);
            for path in ["selected.txt", "other.txt"] {
                fs::write(root.join(path), b"original staged bytes\n").unwrap();
            }
            fixture_git(root, &["add", "--", "selected.txt", "other.txt"]);
            for path in ["selected.txt", "other.txt"] {
                fs::write(root.join(path), b"later working bytes\n").unwrap();
            }
            let before = fs::read(root.join(".git/index")).unwrap();
            let snapshot = staging_snapshot(git, root).unwrap();
            let effect =
                crate::git_partial_commit::inspect(&snapshot, [b"selected.txt".to_vec()]).unwrap();
            assert_eq!(effect.selected_already_staged, [b"selected.txt".to_vec()]);
            assert_eq!(effect.excluded_already_staged, [b"other.txt".to_vec()]);
            assert!(effect.excluded_conflicts.is_empty());
            assert_eq!(fs::read(root.join(".git/index")).unwrap(), before);
            assert_eq!(
                fs::read(root.join("other.txt")).unwrap(),
                b"later working bytes\n"
            );
            assert!(snapshot.still_matches(&staging_snapshot(git, root).unwrap()));
            fixture_git(root, &["add", "--", "other.txt"]);
            let changed = staging_snapshot(git, root).unwrap();
            assert_eq!(snapshot.staged, changed.staged);
            assert!(
                !snapshot.still_matches(&changed),
                "the same staged names can contain different data"
            );
        }

        #[test]
        fn git_action_facts_distinguish_real_cached_divergence_and_worktree_state() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            let initial = action_facts(git, root).unwrap();
            assert_eq!(initial.branch.as_deref(), Some("main"));
            assert!(initial.default_ref);
            assert_eq!(initial.worktree, WorkingTreeState::Clean);
            fs::write(root.join("notes.txt"), b"alpha\n").unwrap();
            fixture_git(root, &["add", "notes.txt"]);
            assert_eq!(
                action_facts(git, root).unwrap().worktree,
                WorkingTreeState::Dirty
            );
            fixture_git(root, &["commit", "-m", "Common fixture root"]);
            let directory = worktree(git, root).unwrap();
            let original = read_head(git, &directory).unwrap();
            fixture_git(
                root,
                &["remote", "add", "origin", "https://offline.invalid/project"],
            );
            fixture_git(root, &["update-ref", "refs/remotes/origin/main", &original]);
            fixture_git(
                root,
                &[
                    "symbolic-ref",
                    "refs/remotes/origin/HEAD",
                    "refs/remotes/origin/main",
                ],
            );
            fixture_git(root, &["switch", "-c", "local-work"]);
            let probe = || {
                let bytes = fs::read(root.join(".git/index")).unwrap();
                let facts = action_facts(git, root).unwrap();
                assert_eq!(fs::read(root.join(".git/index")).unwrap(), bytes);
                facts
            };
            assert!(!probe().default_ref);
            assert_eq!(probe().primary_remote.as_deref(), Some("origin"));
            fs::write(
                root.join("scratch.txt"),
                b"ignored from status config only\n",
            )
            .unwrap();
            assert_eq!(probe().worktree, WorkingTreeState::Dirty);
            fixture_git(root, &["config", "status.showUntrackedFiles", "no"]);
            assert_eq!(probe().worktree, WorkingTreeState::Clean);
            fs::write(root.join("notes.txt"), b"staged\n").unwrap();
            fixture_git(root, &["add", "notes.txt"]);
            fs::write(root.join("notes.txt"), b"alpha\n").unwrap();
            assert_eq!(probe().worktree, WorkingTreeState::Dirty);
            fs::write(root.join("notes.txt"), b"staged\n").unwrap();
            fixture_git(root, &["commit", "-m", "The local side"]);
            let without_tracking = probe();
            assert_eq!(
                (
                    without_tracking.ahead,
                    without_tracking.behind,
                    without_tracking.ahead_of_default
                ),
                (1, 0, 1)
            );
            assert!(without_tracking.upstream.is_none());
            fixture_git(
                root,
                &["update-ref", "refs/remotes/origin/local-work", &original],
            );
            fixture_git(
                root,
                &[
                    "branch",
                    "--set-upstream-to=origin/local-work",
                    "local-work",
                ],
            );
            let ahead = probe();
            assert_eq!((ahead.ahead, ahead.behind), (1, 0));
            assert_eq!(
                ahead.upstream.as_deref(),
                Some("refs/remotes/origin/local-work")
            );

            fixture_git(root, &["switch", "-c", "peer-work", &original]);
            fs::write(root.join("notes.txt"), b"peer\n").unwrap();
            fixture_git(root, &["add", "notes.txt"]);
            fixture_git(root, &["commit", "-m", "The peer side"]);
            let peer = read_head(git, &directory).unwrap();
            assert_ne!(peer.as_bytes(), original.as_bytes());
            fixture_git(
                root,
                &["update-ref", "refs/remotes/origin/local-work", &peer],
            );
            fixture_git(root, &["switch", "local-work"]);
            let diverged = probe();
            assert_eq!(
                (diverged.ahead, diverged.behind, diverged.ahead_of_default),
                (1, 1, 1)
            );
            assert_eq!(diverged.worktree, WorkingTreeState::Clean);

            fixture_git(
                root,
                &["update-ref", "-d", "refs/remotes/origin/local-work"],
            );
            assert!(probe().upstream.is_none());
            fixture_git(root, &["checkout", "--detach", &original]);
            assert!(probe().branch.is_none());
            assert_eq!(fs::read(root.join("notes.txt")).unwrap(), b"alpha\n");
        }

        #[test]
        fn explicit_crlf_checkout_only_reports_the_actual_edited_line() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(
                root.join(".gitattributes"),
                b"*.txt text eol=crlf\ncontrol.txt -text eol=crlf\n",
            )
            .unwrap();
            fs::write(root.join("sample.txt"), b"alpha\nbeta\n").unwrap();
            fs::write(root.join("control.txt"), b"alpha\nbeta\n").unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Line ending fixture"]);
            fs::remove_file(root.join("sample.txt")).unwrap();
            fs::remove_file(root.join("control.txt")).unwrap();
            fixture_git(
                root,
                &[
                    "checkout-index",
                    "--force",
                    "--",
                    "sample.txt",
                    "control.txt",
                ],
            );
            let directory = worktree(git, root).unwrap();
            let oid = output_line(run(git, &directory, &["rev-parse", "HEAD"]).unwrap()).unwrap();
            let stat = |path| {
                run(
                    git,
                    &directory,
                    &[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--numstat",
                        "HEAD",
                        "--",
                        path,
                    ],
                )
                .unwrap()
            };
            let clean = review_worktree_file(git, root, &oid, b"sample.txt").unwrap();
            assert_eq!(clean.working.as_ref().unwrap().bytes, b"alpha\r\nbeta\r\n");
            assert_eq!(clean.committed.as_ref().unwrap().bytes, b"alpha\nbeta\n");
            assert!(!clean.is_content_modified().unwrap());
            assert_eq!(
                clean.change_summary().unwrap(),
                crate::review_index::WorktreeSummary::Unchanged
            );
            assert!(stat("sample.txt").is_empty());
            fs::write(root.join("sample.txt"), b"alpha\r\ngamma\r\n").unwrap();
            let changed = review_worktree_file(git, root, &oid, b"sample.txt").unwrap();
            assert!(changed.is_content_modified().unwrap());
            assert_eq!(
                changed.normalized_working().unwrap().unwrap().as_ref(),
                b"alpha\ngamma\n"
            );
            assert_eq!(stat("sample.txt"), b"1\t1\tsample.txt\n");
            assert_eq!(
                changed.change_summary().unwrap(),
                crate::review_index::WorktreeSummary::Text {
                    added: 1,
                    removed: 1
                }
            );
            fs::write(root.join("control.txt"), b"alpha\r\nbeta\r\n").unwrap();
            let control = review_worktree_file(git, root, &oid, b"control.txt").unwrap();
            assert!(control.is_content_modified().unwrap());
            assert_eq!(
                control.normalized_working().unwrap().unwrap().as_ref(),
                b"alpha\r\nbeta\r\n"
            );
            assert_eq!(stat("control.txt"), b"2\t2\tcontrol.txt\n");
            assert_eq!(
                control.change_summary().unwrap(),
                crate::review_index::WorktreeSummary::Text {
                    added: 2,
                    removed: 2
                }
            );
        }

        #[test]
        fn worktree_diff_whitespace_mode_matches_git_without_writing_the_checkout() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("spaces.txt"), b"alpha beta\n").unwrap();
            fs::write(root.join("newline.txt"), b"last line\n").unwrap();
            fs::write(root.join("mixed.txt"), b"    context\nbefore\n").unwrap();
            fs::write(root.join("blank.txt"), b"header\n\n").unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Whitespace fixture"]);
            let index = fs::read(root.join(".git/index")).unwrap();
            fs::write(root.join("spaces.txt"), b"alpha\tbeta\n").unwrap();
            fs::write(root.join("newline.txt"), b"last line").unwrap();
            fs::write(root.join("mixed.txt"), b"context\nafter\n").unwrap();
            fs::write(root.join("blank.txt"), b"header\n").unwrap();
            let unfiltered =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(unfiltered.files.len(), 4);
            let filtered = review_worktree_changes_with_whitespace(
                git,
                root,
                WorkingScope::Uncommitted,
                None,
                true,
            )
            .unwrap();
            assert_eq!(filtered.omitted, 0);
            let directory = worktree(git, root).unwrap();
            let expected = run(
                git,
                &directory,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--ignore-all-space",
                    "--numstat",
                    "HEAD",
                ],
            )
            .unwrap();
            let actual: Vec<u8> = filtered
                .files
                .iter()
                .flat_map(|row| {
                    let crate::review_index::WorktreeSummary::Text { added, removed } = row.summary
                    else {
                        panic!("expected text row");
                    };
                    [
                        format!("{added}\t{removed}\t").into_bytes(),
                        row.path.clone(),
                        b"\n".to_vec(),
                    ]
                    .concat()
                })
                .collect();
            assert_eq!(actual, expected);
            assert_eq!(actual, b"0\t1\tblank.txt\n1\t1\tmixed.txt\n");
            let patch = working_review_patch_with_whitespace(
                git,
                root,
                &filtered.head,
                &filtered.baseline,
                b"mixed.txt",
                None,
                true,
            )
            .unwrap();
            let parsed = crate::review_patch::parse_file_patch(&patch).unwrap();
            assert_eq!(
                parsed.hunks[0]
                    .lines
                    .iter()
                    .map(|line| line.text)
                    .collect::<Vec<_>>(),
                [b"context".as_slice(), b"before", b"after",]
            );
            assert_eq!(fs::read(root.join("spaces.txt")).unwrap(), b"alpha\tbeta\n");
            assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Committed whitespace fixture"]);
            let tip = read_head(git, &directory).unwrap();
            let full = probe_commit(git, root, &tip, false).unwrap();
            assert_eq!(full.files().unwrap().len(), 4);
            let hidden = probe_commit(git, root, &tip, true).unwrap();
            assert_eq!(
                hidden
                    .files()
                    .unwrap()
                    .iter()
                    .map(|row| row.path)
                    .collect::<Vec<_>>(),
                [b"blank.txt".as_slice(), b"mixed.txt"]
            );
            let bytes = file_patch(git, root, &hidden, b"mixed.txt", true).unwrap();
            assert_eq!(
                crate::review_patch::parse_file_patch(&bytes).unwrap().hunks[0].lines[0].text,
                b"context"
            );
        }

        #[test]
        fn a_large_project_is_reviewed_to_its_last_file() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            for number in 0..700 {
                fs::write(root.join(format!("{number:03}.txt")), b"as it was\n").unwrap();
            }
            fs::write(root.join("large.csv"), vec![b'x'; 2 * DIFF_FILE_LIMIT]).unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Many files"]);
            // Git looks again at files that are as new as its index.
            thread::sleep(Duration::from_millis(1100));
            fixture_git(root, &["update-index", "--really-refresh"]);
            fs::write(root.join("000.txt"), b"IS IT WAS\n").unwrap();
            fs::write(root.join("699.txt"), b"other\n").unwrap();
            fs::write(root.join("new.txt"), b"new\n").unwrap();
            let review =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            let found: Vec<_> = review.files.iter().map(|file| &*file.path).collect();
            assert_eq!(found, [&b"000.txt"[..], b"699.txt", b"new.txt"]);
            assert_eq!(review.omitted, 0);
        }

        #[test]
        fn uncommitted_review_uses_a_checked_empty_baseline_before_first_commit() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("README.md"), b"Prepared first README\n").unwrap();
            fixture_git(root, &["add", "--", "README.md"]);
            fs::write(root.join("draft.txt"), b"Untracked first draft\n").unwrap();
            let index = fs::read(root.join(".git/index")).unwrap();
            let review =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(review.head, "unborn:refs/heads/main");
            assert_eq!(review.baseline, review.head);
            assert_eq!(review.files.len(), 2);
            assert_eq!(review.omitted, 0);
            for (path, text) in [
                (b"README.md".as_slice(), b"Prepared first README".as_slice()),
                (b"draft.txt", b"Untracked first draft"),
            ] {
                let row = review.files.iter().find(|row| row.path == path).unwrap();
                assert_eq!(row.change, crate::diff_metadata::ChangeType::New);
                assert_eq!(
                    row.summary,
                    crate::review_index::WorktreeSummary::Text {
                        added: 1,
                        removed: 0
                    }
                );
                let patch =
                    working_review_patch(git, root, &review.head, &review.baseline, path, None)
                        .unwrap();
                let parsed = crate::review_patch::parse_file_patch(&patch).unwrap();
                assert_eq!(
                    parsed.hunks[0].lines[0].kind,
                    crate::review_patch::LineKind::Addition
                );
                assert_eq!(parsed.hunks[0].lines[0].text, text);
            }
            assert!(review_worktree_changes(git, root, WorkingScope::Changes, None).is_none());
            assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
            assert_eq!(
                fs::read(root.join("README.md")).unwrap(),
                b"Prepared first README\n"
            );
            assert_eq!(
                fs::read(root.join("draft.txt")).unwrap(),
                b"Untracked first draft\n"
            );
            fixture_git(root, &["symbolic-ref", "HEAD", "refs/heads/next"]);
            assert!(
                working_review_patch(
                    git,
                    root,
                    &review.head,
                    &review.baseline,
                    b"README.md",
                    None
                )
                .is_none()
            );
            fixture_git(root, &["commit", "-m", "First"]);
            let after =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert!(full_oid(&after.head));
            assert_eq!(after.files.len(), 1);
            assert_eq!(after.files[0].path, b"draft.txt");
            assert!(
                working_review_patch(
                    git,
                    root,
                    &review.head,
                    &review.baseline,
                    b"draft.txt",
                    None
                )
                .is_none()
            );
        }

        #[test]
        fn broken_branch_ref_is_not_an_empty_review() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join(".git/refs/heads/main"), b"not an object id\n").unwrap();
            assert!(review_head(git, &worktree(git, root).unwrap()).is_none());
            assert!(review_worktree_changes(git, root, WorkingScope::Uncommitted, None).is_none());
        }

        #[test]
        fn worktree_review_matches_unambiguous_moves_and_rechecks_the_lazy_patch() {
            use crate::diff_metadata::ChangeType;
            use crate::review_index::WorktreeSummary;
            use std::os::unix::fs::PermissionsExt;
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("before"), b"exact move bytes\n").unwrap();
            fs::set_permissions(root.join("before"), fs::Permissions::from_mode(0o644)).unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Before"]);
            let directory = worktree(git, root).unwrap();
            let head = read_head(git, &directory).unwrap();
            let index = fs::read(root.join(".git/index")).unwrap();
            fs::rename(root.join("before"), root.join("after name")).unwrap();
            fs::set_permissions(root.join("after name"), fs::Permissions::from_mode(0o755))
                .unwrap();
            let review =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(review.omitted, 0);
            assert_eq!(
                review.files,
                [WorkingFileRow {
                    untracked: true,
                    path: b"after name".to_vec(),
                    previous_path: Some(b"before".to_vec()),
                    summary: WorktreeSummary::ModeOnly,
                    change: ChangeType::RenamePure,
                }]
            );
            let patch =
                working_review_patch(git, root, &head, &head, b"after name", Some(b"before"))
                    .unwrap();
            let parsed = crate::review_patch::parse_file_patch(&patch).unwrap();
            assert_eq!(parsed.mode_change.unwrap().new, 0o100755);
            assert!(parsed.hunks.is_empty());
            assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);

            fixture_git(root, &["add", "--all"]);
            let porcelain = run(
                git,
                &directory,
                &[
                    "diff",
                    "--cached",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--find-renames",
                    "--name-status",
                    "-z",
                    "HEAD",
                ],
            )
            .unwrap();
            assert_eq!(porcelain, b"R100\0before\0after name\0");
            let mut staged_expected = review.clone();
            staged_expected.files[0].untracked = false;
            assert_eq!(
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap(),
                staged_expected
            );
            fs::write(
                root.join("after name"),
                b"changed after the list was rendered\n",
            )
            .unwrap();
            assert!(
                working_review_patch(git, root, &head, &head, b"after name", Some(b"before"))
                    .is_none()
            );
        }

        #[test]
        fn cached_deletion_does_not_readd_the_existing_working_file() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("kept"), b"base\n").unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Base"]);
            let directory = worktree(git, root).unwrap();
            let base = read_head(git, &directory).unwrap();
            fs::write(root.join("remove.txt"), b"old recorded line\n").unwrap();
            fixture_git(root, &["add", "--", "remove.txt"]);
            fixture_git(root, &["commit", "-m", "Extra file"]);
            let head = read_head(git, &directory).unwrap();
            fixture_git(root, &["rm", "--cached", "--", "remove.txt"]);
            fs::write(root.join("remove.txt"), b"retained disk copy\n").unwrap();
            fs::write(root.join("untracked.txt"), b"new draft\n").unwrap();
            let uncommitted =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(uncommitted.omitted, 0);
            assert_eq!(
                uncommitted
                    .files
                    .iter()
                    .map(|row| (&row.path[..], row.change))
                    .collect::<Vec<_>>(),
                [
                    (
                        b"remove.txt".as_slice(),
                        crate::diff_metadata::ChangeType::Deleted
                    ),
                    (
                        b"untracked.txt".as_slice(),
                        crate::diff_metadata::ChangeType::New
                    ),
                ]
            );
            let changes =
                review_worktree_changes(git, root, WorkingScope::Changes, Some(&base)).unwrap();
            assert_eq!(changes.files.len(), 1);
            assert_eq!(changes.files[0].path, b"untracked.txt");
            let patch = working_review_patch(git, root, &head, &head, b"remove.txt", None).unwrap();
            let parsed = crate::review_patch::parse_file_patch(&patch).unwrap();
            assert_eq!(parsed.hunks[0].lines[0].text, b"old recorded line");
            assert_eq!(
                parsed.hunks[0].lines[0].kind,
                crate::review_patch::LineKind::Deletion
            );
            assert_eq!(
                fs::read(root.join("remove.txt")).unwrap(),
                b"retained disk copy\n"
            );
        }

        #[test]
        fn worktree_blob_batch_preserves_raw_bytes_and_bounds_paths_independently() {
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            let binary = b"raw\0body\nnot a Git batch header\xff";
            fs::write(root.join("regular.bin"), binary).unwrap();
            fs::write(root.join("empty"), b"").unwrap();
            fs::write(root.join("huge"), vec![0; DIFF_FILE_LIMIT + 1]).unwrap();
            fixture_git(root, &["add", "--all"]);
            fixture_git(root, &["commit", "-m", "Batch fixture"]);
            let directory = worktree(git, root).unwrap();
            let lookup = |path: &str| {
                output_line(run(git, &directory, &["rev-parse", path]).unwrap()).unwrap()
            };
            let empty = lookup("HEAD:empty");
            let regular = lookup("HEAD:regular.bin");
            let huge = lookup("HEAD:huge");
            let commit = lookup("HEAD");
            let missing = "0".repeat(commit.len());
            let blobs = review_blob_batch(
                git,
                &directory,
                &[&commit, &empty, &regular, &huge, &regular, &missing],
            )
            .unwrap();
            assert_eq!(blobs.len(), 2);
            assert_eq!(blobs[&regular], binary);
            assert!(blobs[&empty].is_empty());
            assert!(review_blob_batch(git, &directory, &["--filters"]).is_none());
        }

        #[test]
        fn worktree_attribute_batch_is_literal_and_preserves_order() {
            use crate::review_index::Attribute;
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(
                root.join(".gitattributes"),
                b"*.txt text eol=lf\n*.bin -diff\n",
            )
            .unwrap();
            let directory = worktree(git, root).unwrap();
            let paths: &[&[u8]] = &[b"-one\t.txt", b"two\n\xff.bin"];
            let attrs = read_attributes(git, &directory, paths).unwrap();
            assert_eq!(attrs[0].text, Attribute::Set);
            assert_eq!(attrs[0].eol, Attribute::Named(b"lf".to_vec()));
            assert_eq!(attrs[1].text, Attribute::Unspecified);
            assert_eq!(attrs[1].diff, Attribute::Unset);
        }

        #[test]
        fn worktree_review_uses_staged_mode_when_checkout_modes_are_untrusted() {
            use std::os::unix::fs::PermissionsExt;
            let git = Path::new(GIT);
            if !git.is_file() {
                return;
            }
            let fixture = Fixture::new();
            let root = &fixture.0;
            fixture_git(root, &["init", "--initial-branch=main", "--template="]);
            fs::write(root.join("mode.txt"), b"unchanged\n").unwrap();
            fs::set_permissions(root.join("mode.txt"), fs::Permissions::from_mode(0o644)).unwrap();
            fixture_git(root, &["add", "--", "mode.txt"]);
            fixture_git(root, &["commit", "-m", "Mode fixture"]);
            let directory = worktree(git, root).unwrap();
            let head = read_head(git, &directory).unwrap();
            fixture_git(root, &["config", "core.filemode", "false"]);
            fs::set_permissions(root.join("mode.txt"), fs::Permissions::from_mode(0o755)).unwrap();
            assert!(
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None)
                    .unwrap()
                    .files
                    .is_empty()
            );
            assert!(
                run(
                    git,
                    &directory,
                    &[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--summary",
                        "HEAD"
                    ]
                )
                .unwrap()
                .is_empty()
            );

            fs::set_permissions(root.join("mode.txt"), fs::Permissions::from_mode(0o644)).unwrap();
            fixture_git(root, &["update-index", "--chmod=+x", "--", "mode.txt"]);
            let review =
                review_worktree_changes(git, root, WorkingScope::Uncommitted, None).unwrap();
            assert_eq!(review.files.len(), 1);
            assert_eq!(review.files[0].path, b"mode.txt");
            fs::write(root.join("untracked"), b"not indexed\n").unwrap();
            fs::set_permissions(root.join("untracked"), fs::Permissions::from_mode(0o755)).unwrap();
            let untracked = review_worktree_file(git, root, &head, b"untracked").unwrap();
            assert!(!untracked.working.unwrap().executable);
            let patch = working_review_patch(git, root, &head, &head, b"mode.txt", None).unwrap();
            let expected = b"old mode 100644\nnew mode 100755\n";
            assert!(patch.windows(expected.len()).any(|line| line == expected));
            let porcelain = run(
                git,
                &directory,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--summary",
                    "HEAD",
                    "--",
                    "mode.txt",
                ],
            )
            .unwrap();
            assert_eq!(porcelain, b" mode change 100644 => 100755 mode.txt\n");
        }

        #[test]
        fn probe_uses_fixed_commands_and_no_inherited_repository_or_profile_values() {
            let plan = command(Path::new(GIT));
            let env = plan.get_envs().map(|(key, _)| key).collect::<Vec<_>>();
            for excluded in [
                "PATH",
                "GIT_DIR",
                "GIT_WORK_TREE",
                "GIT_CONFIG_COUNT",
                "GIT_CONFIG_PARAMETERS",
                "GIT_COMMON_DIR",
                "GIT_INDEX_FILE",
                "GIT_NAMESPACE",
                "GIT_OBJECT_DIRECTORY",
                "GIT_TRACE",
                "SSH_AUTH_SOCK",
                "GITHUB_TOKEN",
            ] {
                assert!(!env.contains(&OsStr::new(excluded)));
            }
            assert!(
                plan.get_envs()
                    .any(|(key, value)| key == "HOME" && value == Some(OsStr::new("/dev/null")))
            );
            assert_eq!(
                branch(b"refs/heads/team/feature\n").as_deref(),
                Some("team/feature")
            );
            for invalid in [
                &b"refs/tags/not-a-branch\n"[..],
                &b"refs/heads/foo\nbar\n"[..],
                &b"refs/heads/\xff\n"[..],
            ] {
                assert_eq!(branch(invalid), None);
            }
        }
    }
}
