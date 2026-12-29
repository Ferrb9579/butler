//! Registry for opening existing local folders without modifying them.

use crate::RealPath;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
const TITLE_RECORD: &str = "title\t";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalProject {
    pub root: PathBuf,
    managed_title: Option<String>,
}

impl LocalProject {
    pub fn title(&self) -> String {
        if let Some(title) = &self.managed_title {
            return title.clone();
        }
        self.root
            .file_name()
            .unwrap_or(self.root.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}

fn valid_title(title: &str) -> io::Result<String> {
    let title = title.trim();
    if title.is_empty() || title.encode_utf16().count() > 200 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid project name.",
        ));
    }
    Ok(title.to_owned())
}

pub fn normalize_absolute_folder_path(input: &Path) -> Option<PathBuf> {
    if !input.is_absolute() || input.to_str()?.contains(['\r', '\n']) {
        return None;
    }
    let mut resolved = PathBuf::new();
    for part in input.components() {
        use std::path::Component;
        match part {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            part => resolved.push(part.as_os_str()),
        }
    }
    resolved.is_absolute().then_some(resolved)
}

#[derive(Clone, Debug)]
pub struct LocalProjects {
    state: PathBuf,
}

impl LocalProjects {
    pub fn new(state: impl Into<PathBuf>) -> Self {
        Self {
            state: state.into(),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.state
    }

    /// Last opened project is first. Keep missing entries so removing a drive
    /// temporarily does not silently delete saved projects.
    pub fn list(&self) -> io::Result<Vec<LocalProject>> {
        let raw = match fs::read_to_string(self.state.join("local-projects")) {
            Ok(raw) => raw,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut lines = raw.lines().peekable();
        let mut projects = Vec::new();
        while let Some(entry) = lines.next() {
            let root = PathBuf::from(entry);
            if !root.is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid saved project path.",
                ));
            }
            // Original records are still one absolute path per line. A
            // named record has an optional following line that cannot be
            // mistaken for an absolute path; JSON preserves the display text.
            let managed_title = lines
                .peek()
                .and_then(|line| line.strip_prefix(TITLE_RECORD))
                .map(serde_json::from_str::<String>)
                .transpose()
                .map_err(io::Error::other)?;
            if managed_title.is_some() {
                lines.next();
            }
            projects.push(LocalProject {
                root,
                managed_title,
            });
        }
        Ok(projects)
    }

    pub fn open(&self, input: &Path) -> io::Result<LocalProject> {
        self.register(input, None)
    }

    /// Adds an explicit local folder path from the picker. A missing directory
    /// is created only for a user-confirmed Create & Add request, never while
    /// browsing. Existing directories and their contents are not changed.
    pub fn add_folder(&self, input: &Path, allow_create: bool) -> io::Result<LocalProject> {
        if !allow_create {
            return self.open(input);
        }
        let resolved = normalize_absolute_folder_path(input).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Enter a valid absolute folder path.",
            )
        })?;
        match fs::metadata(&resolved) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Select a folder, not a file.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Never replace or create through a dangling link at the leaf.
                match fs::symlink_metadata(&resolved) {
                    Ok(_) => {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            "The folder path already exists.",
                        ));
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        fs::create_dir_all(&resolved)?
                    }
                    Err(error) => return Err(error),
                }
            }
            Err(error) => return Err(error),
        }
        self.open(&resolved)
    }

    pub fn open_named(&self, input: &Path, title: &str) -> io::Result<LocalProject> {
        self.register(input, Some(valid_title(title)?))
    }

    /// Give a listed project another name. Its place in the list stays.
    pub fn rename(&self, root: &Path, title: &str) -> io::Result<LocalProject> {
        let title = valid_title(title)?;
        self.change(|projects| {
            let project = projects
                .iter_mut()
                .find(|project| project.root == root)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Unknown project."))?;
            project.managed_title = Some(title);
            Ok(project.clone())
        })
    }

    /// Take a project off the list. Its folder is not touched.
    pub fn remove(&self, root: &Path) -> io::Result<()> {
        self.change(|projects| {
            projects.retain(|project| project.root != root);
            Ok(())
        })
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut Vec<LocalProject>) -> io::Result<T>,
    ) -> io::Result<T> {
        fs::create_dir_all(&self.state)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.state.join("local-projects.lock"))?;
        lock.lock()?;
        let mut projects = self.list()?;
        let result = change(&mut projects)?;
        self.save(&projects)?;
        Ok(result)
    }

    fn register(&self, input: &Path, title: Option<String>) -> io::Result<LocalProject> {
        if !input.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Enter an absolute folder path.",
            ));
        }
        let canonical = input.real_path()?;
        // Windows canonicalization emits verbatim paths; keep those intact on disk.
        if !fs::metadata(&canonical)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select a folder, not a file.",
            ));
        }
        if canonical
            .to_str()
            .is_none_or(|root| root.contains(['\r', '\n']))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Unsupported characters in folder path.",
            ));
        }
        self.change(|projects| {
            let managed_title = title.or_else(|| {
                projects
                    .iter()
                    .find(|item| item.root == canonical)
                    .and_then(|item| item.managed_title.clone())
            });
            let project = LocalProject {
                root: canonical,
                managed_title,
            };
            projects.retain(|item| item.root != project.root);
            projects.insert(0, project.clone());
            Ok(project)
        })
    }

    fn save(&self, projects: &[LocalProject]) -> io::Result<()> {
        let (temporary, mut file) = loop {
            let counter = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = self
                .state
                .join(format!(".local-projects-{}-{counter}", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let result = (|| {
            for project in projects {
                let path = project.root.to_str().expect("validated on read or import");
                writeln!(file, "{path}")?;
                if let Some(title) = &project.managed_title {
                    writeln!(file, "{TITLE_RECORD}{}", serde_json::to_string(title)?)?;
                }
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, self.state.join("local-projects"))?;
            #[cfg(unix)]
            fs::File::open(&self.state)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let folder = loop {
                let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let p = std::env::temp_dir()
                    .real_path()
                    .unwrap()
                    .join(format!("butler-open-local-{}-{id}", std::process::id()));
                match fs::create_dir(&p) {
                    Ok(()) => break p,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("{e}"),
                }
            };
            Self(folder)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_project_is_renamed_in_place_and_removed_without_its_folder() {
        let temp = Temp::new();
        let projects = LocalProjects::new(temp.0.join("state"));
        for name in ["one", "two"] {
            fs::create_dir(temp.0.join(name)).unwrap();
            projects.open(&temp.0.join(name)).unwrap();
        }
        let titles = || {
            projects
                .list()
                .unwrap()
                .iter()
                .map(LocalProject::title)
                .collect::<Vec<_>>()
        };
        let one = temp.0.join("one").real_path().unwrap();
        assert_eq!(projects.rename(&one, " First ").unwrap().title(), "First");
        assert_eq!(titles(), ["two", "First"]);
        assert!(projects.rename(&one, "  ").is_err());
        assert!(projects.rename(&temp.0, "Unknown").is_err());
        projects.remove(&one).unwrap();
        assert_eq!(titles(), ["two"]);
        assert!(one.is_dir());
    }

    #[test]
    fn only_explicit_local_create_adds_missing_folders_and_preserves_existing_files() {
        let tmp = Temp::new();
        let store = LocalProjects::new(tmp.0.join("profile"));
        let destination = tmp.0.join("Created").join("Nested");
        assert!(store.add_folder(&destination, false).is_err());
        assert!(!destination.exists());
        assert!(store.list().unwrap().is_empty());

        let lexical = tmp
            .0
            .join("Do not create")
            .join("..")
            .join("Created")
            .join("Nested");
        let project = store.add_folder(&lexical, true).unwrap();
        assert_eq!(project.root, destination.real_path().unwrap());
        assert!(!tmp.0.join("Do not create").exists());
        assert_eq!(store.list().unwrap(), [project.clone()]);
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);

        let sentinel = destination.join("keep.txt");
        fs::write(&sentinel, b"original").unwrap();
        assert!(store.add_folder(&sentinel, true).is_err());
        assert_eq!(fs::read(&sentinel).unwrap(), b"original");
        assert_eq!(store.add_folder(&destination, true).unwrap(), project);
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn explicitly_adding_a_dangling_leaf_does_not_create_through_the_link() {
        let tmp = Temp::new();
        let profile = tmp.0.join("profile");
        let leaf = tmp.0.join("dangling");
        let target = tmp.0.join("not-created");
        std::os::unix::fs::symlink(&target, &leaf).unwrap();
        assert!(
            LocalProjects::new(&profile)
                .add_folder(&leaf, true)
                .is_err()
        );
        assert!(!target.exists());
        assert!(leaf.is_symlink());
        assert!(!profile.exists());
    }

    #[test]
    fn retains_named_title_when_a_saved_project_is_reopened_by_path() {
        let tmp = Temp::new();
        let slug = tmp.0.join("local-demo");
        let legacy = tmp.0.join("Legacy Project");
        let state = tmp.0.join("state");
        fs::create_dir(&slug).unwrap();
        fs::create_dir(&legacy).unwrap();
        fs::create_dir(&state).unwrap();
        let legacy = legacy.real_path().unwrap();
        fs::write(
            state.join("local-projects"),
            format!("{}\n", legacy.display()),
        )
        .unwrap();
        let store = LocalProjects::new(&state);
        let named = store.open_named(&slug, "  Local Démo  ").unwrap();
        assert_eq!(named.title(), "Local Démo");
        let list = LocalProjects::new(&state).list().unwrap();
        assert_eq!(list[0], named);
        assert_eq!(list[1].title(), "Legacy Project");
        assert_eq!(store.open(&slug).unwrap(), named);
        assert_eq!(store.list().unwrap(), list);
    }

    #[test]
    fn imports_without_touching_the_selected_folder_and_reopens_most_recent() {
        let tmp = Temp::new();
        let first = tmp.0.join("one");
        let second = tmp.0.join("contains spaces");
        let state = tmp.0.join("state");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let store = LocalProjects::new(&state);
        assert!(store.list().unwrap().is_empty());
        let a = store.open(&first).unwrap();
        let b = store.open(&second).unwrap();
        assert_eq!(b.title(), "contains spaces");
        assert_eq!(b.root, second.real_path().unwrap());
        assert_eq!(
            LocalProjects::new(&state).list().unwrap(),
            [b.clone(), a.clone()]
        );
        assert_eq!(store.open(&first.join(".")).unwrap(), a);
        assert_eq!(LocalProjects::new(&state).list().unwrap(), [a, b]);
        assert!(fs::read_dir(&second).unwrap().next().is_none());
        assert!(fs::read_dir(&first).unwrap().next().is_none());
    }

    #[test]
    fn invalid_input_does_not_replace_a_saved_project() {
        let tmp = Temp::new();
        let state = tmp.0.join("state");
        let good = tmp.0.join("good");
        let file = tmp.0.join("not a folder");
        fs::create_dir(&good).unwrap();
        fs::write(&file, "keep").unwrap();
        let store = LocalProjects::new(state);
        let project = store.open(&good).unwrap();
        assert!(store.open(Path::new("relative")).is_err());
        assert!(store.open(&tmp.0.join("missing")).is_err());
        assert!(store.open(&file).is_err());
        assert_eq!(store.list().unwrap(), [project]);
        assert_eq!(fs::read_to_string(file).unwrap(), "keep");
    }

    #[test]
    fn concurrent_opens_keep_both_projects() {
        let tmp = Temp::new();
        let a = tmp.0.join("a");
        let b = tmp.0.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let store = LocalProjects::new(tmp.0.join("state"));
        std::thread::scope(|scope| {
            let left = scope.spawn(|| store.open(&a).unwrap());
            let right = scope.spawn(|| store.open(&b).unwrap());
            left.join().unwrap();
            right.join().unwrap();
        });
        assert_eq!(store.list().unwrap().len(), 2);
    }
}

/// Visible children for the local-folder palette. This only reads directory
/// entries, never project files or Git metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderListing {
    pub directory: PathBuf,
    pub children: Vec<(String, PathBuf)>,
}

impl FolderListing {
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_inner(path, false)
    }

    /// Includes dot-prefixed children so the picker can reveal them on demand.
    pub fn read_for_picker(path: &Path) -> io::Result<Self> {
        Self::read_inner(path, true)
    }

    fn read_inner(path: &Path, include_dot_entries: bool) -> io::Result<Self> {
        let directory = path.real_path()?;
        let mut children = fs::read_dir(&directory)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                if !include_dot_entries && name.starts_with('.') {
                    return None;
                }
                let path = entry.path();
                path.is_dir().then_some((name, path))
            })
            .collect::<Vec<_>>();
        children.sort_by_cached_key(|(name, _)| (name.to_lowercase(), name.clone()));
        Ok(Self {
            directory,
            children,
        })
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    #[test]
    fn lists_visible_directories_in_case_insensitive_order() {
        let path = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-folder-list-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        let result = (|| {
            for name in ["Zoo", ".hidden", "alpha"] {
                fs::create_dir(path.join(name))?;
            }
            fs::write(path.join("notes"), "not listed")?;
            FolderListing::read(&path)
        })();
        fs::remove_dir_all(path).unwrap();
        let listing = result.unwrap();
        assert_eq!(
            listing
                .children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "Zoo"]
        );
    }
}
