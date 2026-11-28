//! Local text preview foundation, following the pinned T3 WorkspaceFileSystem.
//! A file is opened relative to the registered workspace, never the process cwd.
use std::{
    io,
    path::{Component, Path},
};

pub const TEXT_PREVIEW_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub text: String,
    pub byte_length: u64,
    pub truncated: bool,
}

pub(crate) fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Select a regular file in the open project.",
    )
}

fn normal_parts(path: &Path) -> io::Result<Vec<&std::ffi::OsStr>> {
    let parts: Vec<_> = path
        .components()
        .map(|part| match part {
            Component::Normal(name) if name != ".git" => Ok(name),
            _ => Err(invalid_path()),
        })
        .collect::<io::Result<_>>()?;
    if parts.is_empty() {
        Err(invalid_path())
    } else {
        Ok(parts)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub paths: Vec<std::path::PathBuf>,
    pub truncated: bool,
}

pub const INDEX_LIMIT: usize = 25_000;
pub const PICKER_RESULT_LIMIT: usize = 200;

pub fn matching_files(index: &Index, query: &str) -> Vec<std::path::PathBuf> {
    let query: Vec<_> = query
        .trim()
        .trim_start_matches(['@', '.', '/'])
        .to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .encode_utf16()
        .collect();
    let mut matches = index
        .paths
        .iter()
        .filter_map(|path| {
            let value = path
                .to_str()?
                .to_lowercase()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let chars: Vec<_> = value.encode_utf16().collect();
            subsequence_score(&chars, &query).map(|score| (score, value, path))
        })
        .collect::<Vec<_>>();
    matches.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    matches
        .into_iter()
        .take(PICKER_RESULT_LIMIT)
        .map(|(_, _, path)| path.clone())
        .collect()
}

fn subsequence_score(value: &[u16], query: &[u16]) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let mut first = None;
    let mut previous = None;
    let mut next = 0;
    let mut gap = 0;
    for (index, unit) in value.iter().enumerate() {
        if *unit != query[next] {
            continue;
        }
        let start = *first.get_or_insert(index);
        if let Some(prev) = previous {
            gap += index - prev - 1;
        }
        previous = Some(index);
        next += 1;
        if next == query.len() {
            let span = index - start + 1 - query.len();
            return Some(start * 2 + gap * 3 + span + (value.len() - query.len()).min(64));
        }
    }
    None
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn index_local(root: &Path) -> io::Result<Index> {
    use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    let dir = root_descriptor(root)?;
    let git_entry = fs::statat(&dir, ".git", AtFlags::SYMLINK_NOFOLLOW).ok();
    if git_entry.is_some_and(|entry| {
        matches!(
            FileType::from_raw_mode(entry.st_mode),
            FileType::Directory | FileType::RegularFile
        )
    }) {
        let git = crate::clone_runner::local::system_git_for_local_builtins().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Git is not available to index this project.",
            )
        })?;
        return git_paths(&dir, &git);
    }
    fn walk(
        directory: &rustix::fd::OwnedFd,
        path: &Path,
        depth: usize,
        seen: &mut usize,
        out: &mut Index,
    ) -> io::Result<()> {
        if depth == 64 {
            out.truncated = true;
            return Ok(());
        }
        let dir = fs::Dir::read_from(directory)?;
        for entry in dir {
            if *seen >= INDEX_LIMIT {
                out.truncated = true;
                return Ok(());
            }
            let entry = entry?;
            let raw = entry.file_name().to_bytes();
            if matches!(raw, b"." | b".." | b".git") {
                continue;
            }
            *seen += 1;
            let name = std::ffi::OsStr::from_bytes(raw);
            if name.to_str().is_none() {
                continue;
            }
            let path = path.join(name);
            match entry.file_type() {
                FileType::RegularFile => out.paths.push(path),
                FileType::Directory => {
                    let child = fs::openat(
                        directory,
                        name,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                        Mode::empty(),
                    );
                    if let Ok(child) = child {
                        walk(&child, &path, depth + 1, seen, out)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut result = Index {
        paths: Vec::new(),
        truncated: false,
    };
    walk(&dir, &PathBuf::new(), 0, &mut 0, &mut result)?;
    result.paths.sort();
    Ok(result)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn git_paths(directory: &rustix::fd::OwnedFd, git: &Path) -> io::Result<Index> {
    use crate::clone_runner::local::{anchor_process, wait_bounded};
    use std::{
        io::Read,
        process::{Command, Stdio},
        thread,
        time::Duration,
    };
    const MAX_OUTPUT: usize = 16 * 1024 * 1024;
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
            ("LC_ALL", "C"),
        ])
        .args([
            "--no-pager",
            "--git-dir=.git",
            "--work-tree=.",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    let anchored = std::fs::File::from(rustix::io::dup(directory)?);
    anchor_process(&mut command, &anchored)?;
    let mut child = command.spawn()?;
    let stdout = child.stdout.take().expect("Git stdout piped");
    let bytes = thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            stdout
                .take((MAX_OUTPUT + 1) as u64)
                .read_to_end(&mut bytes)?;
            Ok::<_, io::Error>(bytes)
        });
        let status = wait_bounded(&mut child, Duration::from_secs(10))?;
        if !status.success() {
            return Err(io::Error::other(
                "Git could not index files in this project.",
            ));
        }
        reader
            .join()
            .map_err(|_| io::Error::other("Could not read the local Git index."))?
    })?;
    if bytes.len() > MAX_OUTPUT {
        return Err(io::Error::other(
            "The project file index exceeded its size limit.",
        ));
    }
    use rustix::fs::{self, AtFlags, FileType};
    let mut paths = std::collections::BTreeSet::new();
    let mut truncated = false;
    for raw in bytes.split(|byte| *byte == 0) {
        let Ok(value) = std::str::from_utf8(raw) else {
            continue;
        };
        let path = Path::new(value);
        let Ok(parts) = normal_parts(path) else {
            continue;
        };
        // Reopen every path component without following symlinks, including
        // tracked directories replaced by symlinks since Git wrote the index.
        let Some((leaf, parents)) = parts.split_last() else {
            continue;
        };
        let Ok(parent) = descend(rustix::io::dup(directory)?, parents.iter().copied()) else {
            continue;
        };
        let Ok(metadata) = fs::statat(&parent, *leaf, AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        if FileType::from_raw_mode(metadata.st_mode) != FileType::RegularFile {
            continue;
        }
        if paths.len() == INDEX_LIMIT {
            truncated = true;
            break;
        }
        paths.insert(path.to_owned());
    }
    Ok(Index {
        paths: paths.into_iter().collect(),
        truncated,
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn descend<'a>(
    mut directory: rustix::fd::OwnedFd,
    parts: impl IntoIterator<Item = &'a std::ffi::OsStr>,
) -> io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{self, Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for name in parts {
        directory = fs::openat(&directory, name, flags, Mode::empty())?;
    }
    Ok(directory)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn root_descriptor(root: &Path) -> io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{self, Mode, OFlags};
    let tail = root.strip_prefix("/").map_err(|_| invalid_path())?;
    let anchor = normal_parts(tail)?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    descend(fs::open("/", flags, Mode::empty())?, anchor)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn read_text(root: &Path, relative: &Path) -> io::Result<Preview> {
    use rustix::fs::{self, Mode, OFlags};
    use std::io::Read;
    let relative = normal_parts(relative)?;
    let directory = descend(
        root_descriptor(root)?,
        relative.iter().take(relative.len() - 1).copied(),
    )?;
    // NOFOLLOW protects the selected leaf too. NONBLOCK avoids holding a
    // worker indefinitely if an ordinary file was switched for a pipe.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let file: std::fs::File =
        fs::openat(&directory, *relative.last().unwrap(), flags, Mode::empty())?.into();
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid_path());
    }
    let mut bytes = Vec::new();
    file.take((TEXT_PREVIEW_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    let truncated = metadata.len() > TEXT_PREVIEW_BYTES as u64 || bytes.len() > TEXT_PREVIEW_BYTES;
    bytes.truncate(TEXT_PREVIEW_BYTES);
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    if bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Binary files cannot be previewed as text.",
        ));
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()])
                .expect("leading UTF-8 validated by the decoder")
        }
        Err(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Binary files cannot be previewed as text.",
            ));
        }
    };
    Ok(Preview {
        text: text.to_owned(),
        byte_length: metadata.len(),
        truncated,
    })
}

/// Reads a selected static image through the same workspace descriptor chain.
pub fn read_image_bytes(root: &Path, relative: &Path) -> io::Result<Vec<u8>> {
    use rustix::fs::{self, Mode, OFlags};
    use std::io::Read;
    const MAX: usize = 16 * 1024 * 1024;
    let (directory, leaf) = anchored_target(root, relative)?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let file = std::fs::File::from(fs::openat(&directory, leaf, flags, Mode::empty())?);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid_path());
    }
    if metadata.len() > MAX as u64 {
        return Err(io::Error::other("Image exceeds the preview size limit."));
    }
    let mut bytes = Vec::new();
    file.take((MAX + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX {
        return Err(io::Error::other("Image exceeds the preview size limit."));
    }
    Ok(bytes)
}

pub(crate) fn anchored_target<'a>(
    root: &Path,
    relative: &'a Path,
) -> io::Result<(rustix::fd::OwnedFd, &'a std::ffi::OsStr)> {
    let relative = normal_parts(relative)?;
    let (leaf, ancestors) = relative.split_last().ok_or_else(invalid_path)?;
    let directory = descend(root_descriptor(root)?, ancestors.iter().copied())?;
    Ok((directory, *leaf))
}

/// One direct child of a known workspace directory. Paths are relative to
/// the registered root so explorer actions can reuse the safe file opener.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerEntry {
    pub path: std::path::PathBuf,
    pub directory: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerChildren {
    pub entries: Vec<ExplorerEntry>,
    pub truncated: bool,
}

/// Lists one level on demand. The File Explorer may show ignored entries
/// even though the command palette excludes them from project search.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn explorer_children(root: &Path, folder: Option<&Path>) -> io::Result<ExplorerChildren> {
    use rustix::fs::{self, AtFlags, FileType};
    use std::os::unix::ffi::OsStrExt;
    let root = root_descriptor(root)?;
    let fd = if let Some(folder) = folder {
        descend(root, normal_parts(folder)?)?
    } else {
        root
    };
    let mut entries = Vec::new();
    let mut scanned = 0;
    let mut truncated = false;
    for entry in fs::Dir::read_from(&fd)? {
        let entry = entry?;
        let raw = entry.file_name().to_bytes();
        if matches!(raw, b"." | b".." | b".git") {
            continue;
        }
        if scanned == INDEX_LIMIT {
            truncated = true;
            break;
        }
        scanned += 1;
        let name = std::ffi::OsStr::from_bytes(raw);
        if name.to_str().is_none() {
            continue;
        }
        let kind = match entry.file_type() {
            FileType::Unknown => {
                let Ok(stat) = fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW) else {
                    continue;
                };
                FileType::from_raw_mode(stat.st_mode)
            }
            kind => kind,
        };
        if !matches!(kind, FileType::Directory | FileType::RegularFile) {
            continue;
        }
        let path = folder.unwrap_or_else(|| Path::new("")).join(name);
        entries.push(ExplorerEntry {
            path,
            directory: kind == FileType::Directory,
        });
    }
    entries.sort_by_cached_key(|entry| {
        (
            !entry.directory,
            entry
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase(),
            entry.path.clone(),
        )
    });
    Ok(ExplorerChildren { entries, truncated })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct OpenExplorerTree {
    pub folders: Vec<(std::path::PathBuf, ExplorerChildren)>,
    pub truncated: bool,
}

/// Expand visible indexed descendant directories in one bounded worker.
/// Git-ignored trees remain available through manual folder opens; they
/// are not recursively traversed merely because the user expanded all.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn expand_explorer_tree(root: &Path) -> io::Result<OpenExplorerTree> {
    let index = index_local(root)?;
    Ok(expand_indexed_explorer_tree(root, &index))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn expand_indexed_explorer_tree(root: &Path, index: &Index) -> OpenExplorerTree {
    let mut directories = std::collections::BTreeSet::new();
    for path in &index.paths {
        directories.extend(
            path.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
    }
    let mut remaining = INDEX_LIMIT;
    let mut folders = Vec::new();
    let mut truncated = index.truncated;
    for path in directories {
        if remaining == 0 || folders.len() >= INDEX_LIMIT {
            truncated = true;
            break;
        }
        // A removed or unreadable directory is not a successful reveal.
        let Ok(mut children) = explorer_children(root, Some(&path)) else {
            continue;
        };
        if children.entries.len() > remaining {
            children.entries.truncate(remaining);
            children.truncated = true;
        }
        truncated |= children.truncated;
        remaining -= children.entries.len();
        folders.push((path, children));
    }
    OpenExplorerTree { folders, truncated }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub regular_expression: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    pub path: std::path::PathBuf,
    pub line: usize,
    pub excerpt: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentResults {
    pub rows: Vec<LineMatch>,
    pub incomplete: bool,
}

impl ContentOptions {
    pub fn compile(self, query: &str) -> Result<Option<regex::Regex>, String> {
        if query.trim().is_empty() {
            return Ok(None);
        }
        if query.len() > 4096 {
            return Err("The search query is too long.".into());
        }
        let mut source = if self.regular_expression {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        if self.whole_word {
            source = format!(r"\b(?:{source})\b");
        }
        regex::RegexBuilder::new(&source)
            .case_insensitive(!self.match_case)
            .size_limit(1024 * 1024)
            .build()
            .map(Some)
            .map_err(|error| format!("Invalid search pattern: {error}"))
    }
}

/// First local, read-only equivalent of content search. All file paths are
/// reopened via the same anchored descriptor used for preview.
pub fn search_contents(
    root: &Path,
    index: &Index,
    pattern: &regex::Regex,
    cancel: &std::sync::atomic::AtomicBool,
) -> ContentResults {
    use std::sync::atomic::Ordering;
    const INPUT_BYTES: u64 = 64 * 1024 * 1024;
    const RESULTS: usize = 1000;
    const PER_FILE: usize = 100;
    let mut result = ContentResults {
        rows: Vec::new(),
        incomplete: index.truncated,
    };
    let mut scanned = 0_u64;
    for path in &index.paths {
        if cancel.load(Ordering::Relaxed) || scanned >= INPUT_BYTES || result.rows.len() >= RESULTS
        {
            result.incomplete = true;
            break;
        }
        let Ok(file) = read_text(root, path) else {
            continue;
        };
        scanned += file.byte_length.min(TEXT_PREVIEW_BYTES as u64);
        result.incomplete |= file.truncated;
        let mut per_file = 0;
        'lines: for (line, text) in file.text.lines().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                result.incomplete = true;
                return result;
            }
            for hit in pattern.find_iter(text).filter(|hit| !hit.is_empty()) {
                if per_file == PER_FILE || result.rows.len() >= RESULTS {
                    result.incomplete = true;
                    break 'lines;
                }
                let (excerpt, start, end) = clipped_excerpt(text, hit.start(), hit.end());
                result.rows.push(LineMatch {
                    path: path.clone(),
                    line: line + 1,
                    excerpt,
                    start,
                    end,
                });
                per_file += 1;
            }
        }
    }
    result
}

fn clipped_excerpt(text: &str, start: usize, end: usize) -> (String, usize, usize) {
    const MAX: usize = 512;
    if text.len() <= MAX {
        return (text.to_owned(), start, end);
    }
    let mut left = start.saturating_sub(48);
    while !text.is_char_boundary(left) {
        left -= 1;
    }
    let mut right = (left + MAX).min(text.len());
    while !text.is_char_boundary(right) {
        right -= 1;
    }
    let prefix = if left > 0 { "…" } else { "" };
    let suffix = if right < text.len() { "…" } else { "" };
    (
        format!("{prefix}{}{suffix}", &text[left..right]),
        prefix.len() + start - left,
        prefix.len() + end.min(right) - left,
    )
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::PathBuf};
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn content_options_find_real_lines_with_exact_nonmutating_coordinates() {
        let f = Fixture(
            std::env::temp_dir().join(format!("butler-content-search-{}", uuid::Uuid::new_v4())),
        );
        let root = f.0.join("root");
        fs::create_dir_all(&root).unwrap();
        let fixture = root.join("sample.txt");
        let original = "Moss cave
mossier ground
moss patch
not a result";
        fs::write(&fixture, original).unwrap();
        let root = root.canonicalize().unwrap();
        let index = index_local(&root).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let options = ContentOptions {
            whole_word: true,
            ..ContentOptions::default()
        };
        let pattern = options.compile("moss").unwrap().unwrap();
        let result = search_contents(&root, &index, &pattern, &cancel);
        assert_eq!(
            result.rows.iter().map(|row| row.line).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(
            &result.rows[0].excerpt[result.rows[0].start..result.rows[0].end],
            "Moss"
        );
        let pattern = ContentOptions {
            match_case: true,
            ..options
        }
        .compile("moss")
        .unwrap()
        .unwrap();
        assert_eq!(
            search_contents(&root, &index, &pattern, &cancel).rows[0].line,
            3
        );
        let options = ContentOptions {
            regular_expression: true,
            ..ContentOptions::default()
        };
        assert!(options.compile("[").is_err());
        let pattern = options.compile(r"M.ss .*").unwrap().unwrap();
        assert_eq!(
            search_contents(&root, &index, &pattern, &cancel).rows.len(),
            2
        );
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(search_contents(&root, &index, &pattern, &cancel).incomplete);
        assert_eq!(fs::read_to_string(fixture).unwrap(), original);
    }

    #[test]
    fn local_index_excludes_git_ignores_and_matches_names_with_the_source_subsequence() {
        let f = Fixture(
            std::env::temp_dir().join(format!("butler-file-index-{}", uuid::Uuid::new_v4())),
        );
        let root = f.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("build")).unwrap();
        fs::write(root.join("src/active-file.rs"), "fn main() {}").unwrap();
        fs::write(root.join("README.md"), "A project.").unwrap();
        fs::write(root.join("build/noise.txt"), "ignored").unwrap();
        fs::write(
            root.join(".gitignore"),
            "build/
",
        )
        .unwrap();
        fs::write(f.0.join("outside"), "Not in this project.").unwrap();
        symlink(f.0.join("outside"), root.join("escape-link")).unwrap();
        let root = root.canonicalize().unwrap();
        let plain = index_local(&root).unwrap();
        assert!(plain.paths.contains(&PathBuf::from("build/noise.txt")));
        assert!(!plain.paths.contains(&PathBuf::from("escape-link")));
        // The fixture runner can mount system binaries with mapped ownership.
        // Inject just the known test executable, never change production trust.
        let git = Path::new("/usr/bin/git");
        let status = std::process::Command::new(git)
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success());
        let index = git_paths(&root_descriptor(&root).unwrap(), git).unwrap();
        assert!(index.paths.contains(&PathBuf::from("README.md")));
        assert!(!index.paths.iter().any(|path| path.starts_with("build")
            || path.starts_with(".git")
            || path == Path::new("escape-link")));
        assert_eq!(
            matching_files(&index, "@/src afrs"),
            [PathBuf::from("src/active-file.rs")]
        );
        assert_eq!(matching_files(&index, "rme"), [PathBuf::from("README.md")]);
        assert!(matching_files(&index, "not-existent").is_empty());
        let all = expand_indexed_explorer_tree(&root, &index);
        assert_eq!(
            all.folders
                .iter()
                .map(|(path, _)| path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("src")],
            "bulk expansion never crawls the Git-ignored build tree"
        );
        assert_eq!(
            explorer_children(&root, Some(Path::new("build")))
                .unwrap()
                .entries[0]
                .path,
            Path::new("build/noise.txt"),
            "the same ignored folder remains reachable by explicit open"
        );
    }

    #[test]
    fn explorer_reads_direct_children_in_order_without_following_links() {
        let fixture =
            Fixture(std::env::temp_dir().join(format!("butler-explorer-{}", uuid::Uuid::new_v4())));
        fs::create_dir_all(fixture.0.join("root/src/deeper")).unwrap();
        fs::create_dir_all(fixture.0.join("root/empty")).unwrap();
        fs::create_dir_all(fixture.0.join("root/.git")).unwrap();
        fs::write(fixture.0.join("root/readme.md"), "readme").unwrap();
        fs::write(fixture.0.join("root/A.txt"), "first").unwrap();
        fs::write(fixture.0.join("root/src/visible.rs"), "child").unwrap();
        fs::write(fixture.0.join("outside.txt"), "outside").unwrap();
        let root = fixture.0.join("root").canonicalize().unwrap();
        symlink(&fixture.0, root.join("parent-link")).unwrap();
        let roots = explorer_children(&root, None).unwrap();
        let found = roots
            .entries
            .into_iter()
            .map(|entry| (entry.path, entry.directory))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (PathBuf::from("empty"), true),
                (PathBuf::from("src"), true),
                (PathBuf::from("A.txt"), false),
                (PathBuf::from("readme.md"), false),
            ]
        );
        assert!(!roots.truncated);
        assert!(
            explorer_children(&root, Some(Path::new("empty")))
                .unwrap()
                .entries
                .is_empty()
        );
        let nested = explorer_children(&root, Some(Path::new("src"))).unwrap();
        assert_eq!(
            nested
                .entries
                .iter()
                .map(|entry| entry.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("src/deeper"), Path::new("src/visible.rs")]
        );
        for path in ["../", ".git", "parent-link"] {
            assert!(explorer_children(&root, Some(Path::new(path))).is_err());
        }
    }

    #[test]
    fn preview_stays_within_the_registered_descriptor_tree_and_preserves_utf8() {
        let f = Fixture(
            std::env::temp_dir().join(format!("butler-file-preview-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(f.0.join("root/src")).unwrap();
        fs::write(f.0.join("outside"), b"Must not be read").unwrap();
        fs::write(f.0.join("root/src/main.rs"), "\u{feff}let glyph = '🌱';\n").unwrap();
        fs::write(f.0.join("root/raw"), [0, 0xff]).unwrap();
        let root = f.0.join("root").canonicalize().unwrap();
        symlink(f.0.join("outside"), root.join("outside-link")).unwrap();
        symlink(&f.0, root.join("dir-link")).unwrap();
        let preview = read_text(&root, Path::new("src/main.rs")).unwrap();
        assert_eq!(preview.text, "let glyph = '🌱';\n");
        assert!(!preview.truncated);
        assert!(read_text(&root, Path::new("../outside")).is_err());
        assert!(read_text(&root, Path::new("outside-link")).is_err());
        assert!(read_text(&root, Path::new("dir-link/outside")).is_err());
        assert!(read_text(&root, Path::new("raw")).is_err());
        assert!(read_text(&root, Path::new("src")).is_err());
    }
}
