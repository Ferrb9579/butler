//! Local text preview foundation, following the pinned T3 WorkspaceFileSystem.
//! A file is opened relative to the registered workspace, never the process cwd.
use crate::{
    calls::{self, Bytes},
    folder::{Folder, Kind, below},
    remote::{self, wire},
    text_search::{Pattern, search_contents},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Component, Path},
};

pub const TEXT_PREVIEW_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Index {
    pub paths: Vec<std::path::PathBuf>,
    pub truncated: bool,
}

pub const INDEX_LIMIT: usize = 25_000;
pub const PICKER_RESULT_LIMIT: usize = 200;

/// The files whose path has the letters of `query` in order, best first. The
/// scores are T3 Code's.
pub fn matching_files(index: &Index, query: &str) -> Vec<std::path::PathBuf> {
    let query: String = query
        .trim()
        .trim_start_matches(['@', '.', '/'])
        .to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let units: Vec<u16> = query.encode_utf16().collect();
    let mut matches: Vec<_> = index
        .paths
        .iter()
        .filter_map(|path| {
            let name = path.to_str()?;
            let score = if name.is_ascii() {
                subsequence_score(lowered(name), &units)
            } else {
                let name: Vec<_> = written(name).encode_utf16().collect();
                subsequence_score(name.into_iter(), &units)
            };
            Some((score?, name, path))
        })
        .collect();
    let better = |left: &(usize, &str, _), right: &(usize, &str, _)| {
        left.0.cmp(&right.0).then_with(|| {
            if left.1.is_ascii() && right.1.is_ascii() {
                lowered(left.1).cmp(lowered(right.1))
            } else {
                written(left.1).cmp(&written(right.1))
            }
        })
    };
    // Only what is shown has to be in order.
    if matches.len() > PICKER_RESULT_LIMIT {
        matches.select_nth_unstable_by(PICKER_RESULT_LIMIT, better);
        matches.truncate(PICKER_RESULT_LIMIT);
    }
    matches.sort_by(better);
    matches
        .into_iter()
        .map(|(_, _, path)| path.clone())
        .collect()
}

fn written(path: &str) -> String {
    path.to_lowercase().replace(std::path::MAIN_SEPARATOR, "/")
}

/// The same as `written` for a path of ASCII letters, without a copy.
fn lowered(path: &str) -> impl ExactSizeIterator<Item = u16> {
    path.bytes().map(|letter| {
        u16::from(match letter {
            letter if char::from(letter) == std::path::MAIN_SEPARATOR => b'/',
            letter => letter.to_ascii_lowercase(),
        })
    })
}

fn subsequence_score(value: impl ExactSizeIterator<Item = u16>, query: &[u16]) -> Option<usize> {
    let length = value.len();
    let Some(&first) = query.first() else {
        return Some(0);
    };
    let mut wanted = first;
    let mut next = 0;
    let mut start = 0;
    for (index, unit) in value.enumerate() {
        if unit != wanted {
            continue;
        }
        if next == 0 {
            start = index;
        }
        next += 1;
        match query.get(next) {
            Some(&unit) => wanted = unit,
            None => {
                // What lies between the first letter and the last, but is
                // not one of them, is all of the gaps together.
                let gaps = index - start + 1 - query.len();
                return Some(start * 2 + gaps * 4 + (length - query.len()).min(64));
            }
        }
    }
    None
}

pub fn index_local(root: &Path) -> io::Result<Index> {
    if let Some(answer) = remote::ask(root, || Ok(calls::IndexFiles {})) {
        return Ok(answer?);
    }
    use std::path::PathBuf;
    let dir = Folder::open(root)?;
    if matches!(dir.kind(".git".as_ref()), Ok(Kind::Folder | Kind::File)) {
        let git = crate::clone_runner::local::system_git_for_local_builtins().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Git is not available to index this project.",
            )
        })?;
        return git_paths(&dir, &git);
    }
    fn walk(
        directory: &Folder,
        path: &Path,
        depth: usize,
        seen: &mut usize,
        out: &mut Index,
    ) -> io::Result<()> {
        if depth == 64 {
            out.truncated = true;
            return Ok(());
        }
        for entry in directory.entries()? {
            if *seen >= INDEX_LIMIT {
                out.truncated = true;
                return Ok(());
            }
            let (name, kind) = entry?;
            if name == ".git" {
                continue;
            }
            *seen += 1;
            if name.to_str().is_none() {
                continue;
            }
            let path = below(path, &name);
            match kind {
                Kind::File => out.paths.push(path),
                Kind::Folder => {
                    if let Ok(child) = directory.child(&name) {
                        walk(&child, &path, depth + 1, seen, out)?;
                    }
                }
                Kind::Other => {}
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

fn git_paths(directory: &Folder, git: &Path) -> io::Result<Index> {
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
    anchor_process(&mut command, directory)?;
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
    let mut paths = std::collections::BTreeSet::new();
    let mut nearby = Nearby::within(directory.try_clone()?);
    let mut truncated = false;
    for raw in bytes.split(|byte| *byte == 0) {
        let Ok(value) = std::str::from_utf8(raw) else {
            continue;
        };
        let path = Path::new(value);
        // Reach every file without following symlinks, including tracked
        // directories replaced by symlinks since Git wrote the index.
        if !matches!(nearby.kind(path), Ok(Kind::File)) {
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

/// Check a saved view against the registered project without reading its
/// contents or following a symlink. Actual preview reads recheck the path.
pub fn saved_view_exists(root: &Path, relative: &Path, folder: bool) -> bool {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::Exists {
            path: wire(relative)?,
            folder,
        })
    }) {
        return answer.unwrap_or(false);
    }
    if folder && relative.as_os_str().is_empty() {
        return Folder::open(root).is_ok();
    }
    let expected = if folder { Kind::Folder } else { Kind::File };
    anchored_target(root, relative)
        .and_then(|(directory, leaf)| directory.kind(leaf))
        .is_ok_and(|kind| kind == expected)
}

fn regular(file: std::fs::File) -> io::Result<(std::fs::File, u64)> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid_path());
    }
    Ok((file, metadata.len()))
}

pub(crate) fn open_regular_file(root: &Path, relative: &Path) -> io::Result<(std::fs::File, u64)> {
    let (directory, leaf) = anchored_target(root, relative)?;
    regular(directory.read(leaf)?)
}

/// Opens many files of one project, as `open_regular_file` opens one. The
/// folder of the last file stays open, since the next is mostly beside it.
pub(crate) struct Nearby {
    root: Folder,
    last: Option<(std::path::PathBuf, Folder)>,
}

impl Nearby {
    pub(crate) fn new(root: &Path) -> io::Result<Self> {
        Folder::open(root).map(Self::within)
    }

    fn within(root: Folder) -> Self {
        Self { root, last: None }
    }

    fn folder<'a>(&mut self, relative: &'a Path) -> io::Result<(&Folder, &'a std::ffi::OsStr)> {
        let parts = normal_parts(relative)?;
        let (leaf, parents) = parts.split_last().ok_or_else(invalid_path)?;
        let parent = relative.parent().ok_or_else(invalid_path)?;
        let known = self.last.take_if(|(path, _)| path == parent);
        let folder = match known {
            Some(known) => known,
            None => (
                parent.to_owned(),
                self.root.descend(parents.iter().copied())?,
            ),
        };
        Ok((&self.last.insert(folder).1, *leaf))
    }

    pub(crate) fn open(&mut self, relative: &Path) -> io::Result<(std::fs::File, u64)> {
        let (folder, leaf) = self.folder(relative)?;
        regular(folder.read(leaf)?)
    }

    fn kind(&mut self, relative: &Path) -> io::Result<Kind> {
        let (folder, leaf) = self.folder(relative)?;
        folder.kind(leaf)
    }
}

pub fn read_text(root: &Path, relative: &Path) -> io::Result<Preview> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::ReadText {
            path: wire(relative)?,
        })
    }) {
        return Ok(answer?);
    }
    use std::io::Read;
    let (file, byte_length) = open_regular_file(root, relative)?;
    let mut bytes = Vec::new();
    file.take((TEXT_PREVIEW_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    let truncated = byte_length > TEXT_PREVIEW_BYTES as u64 || bytes.len() > TEXT_PREVIEW_BYTES;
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
        byte_length,
        truncated,
    })
}

/// Reads a selected static image through the same workspace descriptor chain.
pub fn read_image_bytes(root: &Path, relative: &Path) -> io::Result<Vec<u8>> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::ReadImage {
            path: wire(relative)?,
        })
    }) {
        return Ok(answer.map(|Bytes(bytes)| bytes)?);
    }
    use std::io::Read;
    const MAX: usize = 16 * 1024 * 1024;
    let (file, length) = open_regular_file(root, relative)?;
    if length > MAX as u64 {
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
) -> io::Result<(Folder, &'a std::ffi::OsStr)> {
    let relative = normal_parts(relative)?;
    let (leaf, ancestors) = relative.split_last().ok_or_else(invalid_path)?;
    let directory = Folder::open(root)?.descend(ancestors.iter().copied())?;
    Ok((directory, *leaf))
}

/// One direct child of a known workspace directory. Paths are relative to
/// the registered root so explorer actions can reuse the safe file opener.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExplorerEntry {
    pub path: std::path::PathBuf,
    pub directory: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExplorerChildren {
    pub entries: Vec<ExplorerEntry>,
    pub truncated: bool,
}

/// Lists one level on demand. The File Explorer may show ignored entries
/// even though the command palette excludes them from project search.
pub fn explorer_children(root: &Path, folder: Option<&Path>) -> io::Result<ExplorerChildren> {
    if let Some(answer) = remote::ask(root, || {
        Ok(calls::ListFolder {
            folder: folder.map(wire).transpose()?,
        })
    }) {
        return Ok(answer?);
    }
    let mut opened = Folder::open(root)?;
    if let Some(folder) = folder {
        opened = opened.descend(normal_parts(folder)?)?;
    }
    let mut entries = Vec::new();
    let mut scanned = 0;
    let mut truncated = false;
    for entry in opened.entries()? {
        let (name, kind) = entry?;
        if name == ".git" {
            continue;
        }
        if scanned == INDEX_LIMIT {
            truncated = true;
            break;
        }
        scanned += 1;
        if name.to_str().is_none() || kind == Kind::Other {
            continue;
        }
        entries.push(ExplorerEntry {
            path: below(folder.unwrap_or_else(|| Path::new("")), &name),
            directory: kind == Kind::Folder,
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

#[derive(Deserialize, Serialize)]
pub struct OpenExplorerTree {
    pub folders: Vec<(std::path::PathBuf, ExplorerChildren)>,
    pub truncated: bool,
}

/// Expand visible indexed descendant directories in one bounded worker.
/// Git-ignored trees remain available through manual folder opens; they
/// are not recursively traversed merely because the user expanded all.
pub fn expand_explorer_tree(root: &Path) -> io::Result<OpenExplorerTree> {
    if let Some(answer) = remote::ask(root, || Ok(calls::ExpandFolders {})) {
        return Ok(answer?);
    }
    let index = index_local(root)?;
    Ok(expand_indexed_explorer_tree(root, &index))
}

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

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ContentOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub regular_expression: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LineMatch {
    pub path: std::path::PathBuf,
    pub line: usize,
    pub excerpt: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ContentResults {
    pub rows: Vec<LineMatch>,
    pub incomplete: bool,
}

impl ContentOptions {
    pub fn compile(self, query: &str) -> Result<Option<Pattern>, String> {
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
        Pattern::new(&source, self.match_case).map(Some)
    }
}

/// Looks for what a person typed. A server looks through its own list of files.
pub fn search_text(
    root: &Path,
    index: &Index,
    query: &str,
    options: ContentOptions,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ContentResults, String> {
    let pattern = options
        .compile(query)
        .map_err(|error| {
            if error.starts_with("Invalid search pattern:") {
                "Invalid regular expression.".to_owned()
            } else {
                error
            }
        })?
        .ok_or_else(|| "Enter a search query.".to_owned())?;
    let call = || {
        Ok(calls::SearchText {
            query: query.to_owned(),
            options,
        })
    };
    match remote::ask(root, call) {
        Some(answer) => answer.map_err(|fault| fault.message),
        None => Ok(search_contents(root, index, &pattern, cancel)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::{fs, path::PathBuf};
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn content_options_find_real_lines_with_exact_nonmutating_coordinates() {
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-content-search-{}", uuid::Uuid::new_v4())),
        );
        let root = f.0.join("root");
        fs::create_dir_all(&root).unwrap();
        let fixture = root.join("sample.txt");
        let original = "Moss cave
mossier ground
moss patch
not a result";
        fs::write(&fixture, original).unwrap();
        let root = root.real_path().unwrap();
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
    fn content_search_streams_past_preview_without_making_large_files_editable() {
        use std::{io::Write, sync::atomic::AtomicBool};
        let fixture = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-stream-search-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(&fixture.0).unwrap();
        let root = fixture.0.real_path().unwrap();
        let entry = root.join("long.txt");
        let old_line = format!("{}\n", "A".repeat(127));
        let deep_text = "Obsidian needle beyond the preview boundary";
        let mut file = fs::File::create(&entry).unwrap();
        for _ in 0..8192 {
            file.write_all(old_line.as_bytes()).unwrap();
        }
        file.write_all(format!("{deep_text}\r\n").as_bytes())
            .unwrap();
        drop(file);
        let initial = fs::read(&entry).unwrap();
        assert_eq!(
            &initial[TEXT_PREVIEW_BYTES..],
            format!("{deep_text}\r\n").as_bytes()
        );
        let preview = read_text(&root, Path::new("long.txt")).unwrap();
        assert!(preview.truncated);
        assert!(!preview.text.contains(deep_text));
        assert!(crate::project_file_edit::open_edit(&root, Path::new("long.txt")).is_err());
        fs::write(
            root.join("binary.txt"),
            b"Obsidian needle found before a NUL\n\0",
        )
        .unwrap();
        let index = index_local(&root).unwrap();
        let regex = Pattern::new("Obsidian needle", true).unwrap();
        let result = search_contents(&root, &index, &regex, &AtomicBool::new(false));
        assert!(!result.incomplete);
        assert_eq!(result.rows.len(), 1);
        let row = &result.rows[0];
        assert_eq!(row.path, Path::new("long.txt"));
        assert_eq!(row.line, 8193);
        assert_eq!(row.excerpt, deep_text);
        assert_eq!(&row.excerpt[row.start..row.end], "Obsidian needle");
        assert_eq!(fs::read(entry).unwrap(), initial);
    }

    #[test]
    fn content_search_skips_a_huge_line_without_turning_its_partial_prefix_into_a_match() {
        use std::{io::Write, sync::atomic::AtomicBool};
        let fixture = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-long-line-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(&fixture.0).unwrap();
        let root = fixture.0.real_path().unwrap();
        let mut file = fs::File::create(root.join("long-line.txt")).unwrap();
        let chunk = [b'x'; 8192];
        for _ in 0..512 {
            file.write_all(&chunk).unwrap();
        }
        file.write_all(b"\nnext complete line\n").unwrap();
        drop(file);
        let pattern = Pattern::new(r"^x+$|^next complete line$", true).unwrap();
        let out = search_contents(
            &root,
            &index_local(&root).unwrap(),
            &pattern,
            &AtomicBool::new(false),
        );
        assert!(out.incomplete);
        assert_eq!(out.rows.len(), 1);
        assert_eq!(out.rows[0].line, 2);
        assert_eq!(out.rows[0].excerpt, "next complete line");
    }

    /// The score as T3 Code writes it down, one letter at a time.
    fn plain_matches(index: &Index, query: &str) -> Vec<PathBuf> {
        let query: Vec<u16> = query.to_lowercase().encode_utf16().collect();
        let mut found = Vec::new();
        for path in &index.paths {
            let value = path.to_str().unwrap().to_lowercase();
            let value = value.replace(std::path::MAIN_SEPARATOR, "/");
            let units: Vec<u16> = value.encode_utf16().collect();
            let (mut places, mut from) = (Vec::new(), 0);
            for letter in &query {
                let Some(at) = units[from..].iter().position(|unit| unit == letter) else {
                    break;
                };
                places.push(from + at);
                from += at + 1;
            }
            if places.len() < query.len() {
                continue;
            }
            let gaps: usize = places.windows(2).map(|two| two[1] - two[0] - 1).sum();
            let span = places[places.len() - 1] - places[0] + 1 - query.len();
            let rest = (units.len() - query.len()).min(64);
            found.push((places[0] * 2 + gaps * 3 + span + rest, value, path.clone()));
        }
        found.sort();
        found.truncate(PICKER_RESULT_LIMIT);
        found.into_iter().map(|(_, _, path)| path).collect()
    }

    #[test]
    fn file_names_rank_as_in_t3_code_however_many_there_are() {
        let mut paths: Vec<PathBuf> = (0..1_500)
            .map(|at| format!("Area-{}/group{}/Panel_{at}.rs", at % 7, at % 31).into())
            .collect();
        paths.extend(["Übung/Panel.rs", "docs/İstanbul.md", "src/日本.rs"].map(Into::into));
        let index = Index {
            paths,
            truncated: false,
        };
        for query in [
            "p", "panel", "area-3/g", "a1rs", "ü", "übpan", "i", "日", "1499",
        ] {
            assert_eq!(
                matching_files(&index, query),
                plain_matches(&index, query),
                "{query}"
            );
        }
        assert_eq!(matching_files(&index, "").len(), PICKER_RESULT_LIMIT);
    }

    #[cfg(unix)]
    #[test]
    fn local_index_excludes_git_ignores_and_matches_names_with_the_source_subsequence() {
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-file-index-{}", uuid::Uuid::new_v4())),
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
        let root = root.real_path().unwrap();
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
        let index = git_paths(&Folder::open(&root).unwrap(), git).unwrap();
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

    #[cfg(unix)]
    #[test]
    fn explorer_reads_direct_children_in_order_without_following_links() {
        let fixture = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-explorer-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(fixture.0.join("root/src/deeper")).unwrap();
        fs::create_dir_all(fixture.0.join("root/empty")).unwrap();
        fs::create_dir_all(fixture.0.join("root/.git")).unwrap();
        fs::write(fixture.0.join("root/readme.md"), "readme").unwrap();
        fs::write(fixture.0.join("root/A.txt"), "first").unwrap();
        fs::write(fixture.0.join("root/src/visible.rs"), "child").unwrap();
        fs::write(fixture.0.join("outside.txt"), "outside").unwrap();
        let root = fixture.0.join("root").real_path().unwrap();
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

    #[cfg(unix)]
    #[test]
    fn preview_stays_within_the_registered_descriptor_tree_and_preserves_utf8() {
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-file-preview-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(f.0.join("root/src")).unwrap();
        fs::write(f.0.join("outside"), b"Must not be read").unwrap();
        fs::write(f.0.join("root/src/main.rs"), "\u{feff}let glyph = '🌱';\n").unwrap();
        fs::write(f.0.join("root/raw"), [0, 0xff]).unwrap();
        let root = f.0.join("root").real_path().unwrap();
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
