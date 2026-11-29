//! Read branch and commit metadata for a registered worktree without changing it.
use std::path::Path;

/// A missing, detached, unsupported or non-UTF-8 branch has no read-only label.
pub fn named(root: &Path) -> Option<String> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        local::probe(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = root;
        None
    }
}

/// Full object IDs, never revisions supplied by a command or project setting.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitDiff {
    head: String,
    first_parent: Option<String>,
    pub subject: String,
    metadata: Vec<u8>,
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
        crate::diff_metadata::parse_review_numstat(&self.metadata)
    }
}

/// Read a committed tree versus its first parent. No working files, checkout,
/// hooks, text conversion, index update or external diff process are involved.
pub fn commit_diff(root: &Path, oid: &str, ignore_whitespace: bool) -> Option<CommitDiff> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        local::probe_commit(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            oid,
            ignore_whitespace,
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (root, oid, ignore_whitespace);
        None
    }
}

/// Load a committed file patch lazily, using only paths present in its metadata.
pub fn commit_file_patch(
    root: &Path,
    diff: &CommitDiff,
    path: &[u8],
    ignore_whitespace: bool,
) -> Option<Vec<u8>> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        local::file_patch(
            &crate::clone_runner::local::system_git_for_local_builtins()?,
            root,
            diff,
            path,
            ignore_whitespace,
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (root, diff, path, ignore_whitespace);
        None
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod local {
    use super::*;
    use crate::clone_runner::local::{anchor_process, wait_bounded};
    use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
    use std::{
        ffi::{OsStr, OsString},
        fs::File,
        io::Read,
        os::unix::ffi::{OsStrExt, OsStringExt},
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

    fn worktree(git: &Path, root: &Path) -> Option<File> {
        if !root.is_absolute() || root.canonicalize().ok()? != root {
            return None;
        }
        let directory: File = fs::open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?
        .into();
        let entry = fs::statat(&directory, ".git", AtFlags::SYMLINK_NOFOLLOW).ok()?;
        // A normal worktree has a directory. Linked worktrees and submodules
        // use a Git file. Don't discover a parent repository or follow a .git
        // symlink; the built-in verifies root and interprets valid Git files.
        if !matches!(
            FileType::from_raw_mode(entry.st_mode),
            FileType::Directory | FileType::RegularFile
        ) {
            return None;
        }
        let worktree = run(git, &directory, &["rev-parse", "--show-toplevel"])?;
        if worktree.strip_suffix(b"\n")? != root.as_os_str().as_bytes() {
            return None;
        }
        Some(directory)
    }

    pub(super) fn probe(git: &Path, root: &Path) -> Option<String> {
        let directory = worktree(git, root)?;
        let head = run(git, &directory, &["symbolic-ref", "--quiet", "HEAD"])?;
        branch(&head)
    }

    fn full_oid(oid: &str) -> bool {
        matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn is_exact_commit(git: &Path, directory: &File, oid: &str) -> Option<bool> {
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
            metadata,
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

    fn literal_pathspec(path: &[u8]) -> Option<OsString> {
        if path.contains(&0)
            || path
                .split(|b| *b == b'/')
                .any(|p| matches!(p, b"" | b"." | b".."))
        {
            return None;
        }
        Some(OsString::from_vec(
            [b":(literal)".as_slice(), path].concat(),
        ))
    }

    pub(super) fn file_patch(
        git: &Path,
        root: &Path,
        diff: &CommitDiff,
        path: &[u8],
        ignore_whitespace: bool,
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

    fn run(git: &Path, directory: &File, args: &[&str]) -> Option<Vec<u8>> {
        run_with_limit(git, directory, args, MAX_OUTPUT, TIMEOUT)
    }

    fn run_with_limit<S: AsRef<OsStr>>(
        git: &Path,
        directory: &File,
        args: &[S],
        max_output: usize,
        timeout: Duration,
    ) -> Option<Vec<u8>> {
        let mut command = command(git);
        anchor_process(command.args(args), directory).ok()?;
        let mut child = command.spawn().ok()?;
        let stdout = child.stdout.take().expect("piped Git stdout");
        thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut result = Vec::new();
                stdout
                    .take((max_output + 1) as u64)
                    .read_to_end(&mut result)?;
                std::io::Result::Ok(result)
            });
            let status = wait_bounded(&mut child, timeout).ok()?;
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
                    .canonicalize()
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
            let info = probe_commit(git, root, &merged, false).unwrap();
            assert_eq!(info.first_parent.as_deref(), Some(main.as_str()));
            let diff = info.files().unwrap();
            assert_eq!(diff.len(), 1);
            assert_eq!(diff[0].path, b"renamed");
            assert_eq!(diff[0].previous_path, Some(b"same".as_slice()));
            assert_eq!(diff[0].change, Some(ChangeType::RenamePure));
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
