//! The rows of the file explorer, kept from one look to the next. Only what
//! a new listing or an opened folder changes is worked out again.
use butler::project_file_views::{ExplorerChildren, ExplorerEntry};
use butler_trees::{Entry, Expansion, Options, Order, Tree};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const fn options(expansion: Expansion) -> Options {
    Options {
        order: Order::Natural,
        expansion,
        flatten: false,
    }
}

/// A path as the tree keeps it, with slashes on every system.
#[cfg(unix)]
fn bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}
#[cfg(not(unix))]
fn bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().replace('\\', "/").into_bytes()
}

#[cfg(unix)]
fn path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}
#[cfg(not(unix))]
fn path(bytes: &[u8]) -> PathBuf {
    // With slashes, as the listings have it.
    String::from_utf8_lossy(bytes).as_ref().into()
}

fn folder_bytes(path: &Path) -> Vec<u8> {
    let mut bytes = bytes(path);
    bytes.push(b'/');
    bytes
}

/// One row and how deep it stands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shown {
    pub entry: ExplorerEntry,
    pub depth: usize,
    pub expanded: bool,
}

pub struct ExplorerTree {
    tree: Tree<()>,
    /// Which listing of each folder is in the tree.
    applied: BTreeMap<Option<PathBuf>, u64>,
    expanded: BTreeSet<PathBuf>,
}

impl Default for ExplorerTree {
    fn default() -> Self {
        Self {
            tree: Tree::new(options(Expansion::Closed)),
            applied: BTreeMap::new(),
            expanded: BTreeSet::new(),
        }
    }
}

impl ExplorerTree {
    /// The files a search found, with their folders open.
    pub fn found(files: &[PathBuf]) -> Self {
        let options = options(Expansion::Open);
        let paths: Vec<_> = files.iter().map(|file| bytes(file)).collect();
        let files = paths.iter().map(|path| Entry::File(path, ()));
        Self {
            tree: Tree::build(options, files).unwrap_or_else(|_| Tree::new(options)),
            ..Self::default()
        }
    }

    /// Take in listings by the folder they are of. One that failed is empty.
    pub fn list<'a>(
        &mut self,
        listings: impl Iterator<Item = (&'a Option<PathBuf>, u64, Option<&'a ExplorerChildren>)>,
    ) {
        for (folder, generation, children) in listings {
            // A folder comes after the one it is in, which may be missing.
            let known = self.applied.get(folder) == Some(&generation);
            let place = folder.as_deref().map(folder_bytes);
            let id = place.as_ref().map(|place| self.tree.find(place));
            if known || id == Some(None) {
                continue;
            }
            let entries = children.map_or(&[][..], |children| &children.entries);
            let wanted: BTreeMap<Vec<u8>, &ExplorerEntry> = entries
                .iter()
                .map(|entry| {
                    let key = if entry.directory {
                        folder_bytes(&entry.path)
                    } else {
                        bytes(&entry.path)
                    };
                    (key, entry)
                })
                .collect();
            let here = self.tree.children(id.flatten());
            let here: Vec<_> = here.iter().map(|id| self.tree.path(*id)).collect();
            let gone = here.iter().filter(|path| !wanted.contains_key(*path));
            for gone in gone {
                let _ = self.tree.remove(gone, true);
                if let Some(folder) = gone.strip_suffix(b"/") {
                    let folder = path(folder);
                    self.applied.retain(|listed, _| {
                        listed
                            .as_ref()
                            .is_none_or(|listed| !listed.starts_with(&folder))
                    });
                }
            }
            let here: BTreeSet<_> = here.into_iter().collect();
            let new = wanted.iter().filter(|(path, _)| !here.contains(*path));
            let new: Vec<_> = new.collect();
            let _ = self
                .tree
                .extend(new.iter().map(|(path, entry)| match entry.directory {
                    true => Entry::Folder(path.as_slice()),
                    false => Entry::File(path.as_slice(), ()),
                }));
            for (path, entry) in new {
                if entry.directory && self.expanded.contains(&entry.path) {
                    let _ = self.tree.expand(path);
                }
            }
            self.applied.insert(folder.clone(), generation);
        }
    }

    pub fn expand(&mut self, expanded: &BTreeSet<PathBuf>) {
        if self.expanded == *expanded {
            return;
        }
        let changed = self.expanded.symmetric_difference(expanded);
        for folder in changed {
            if let Some(id) = self.tree.find(&folder_bytes(folder)) {
                self.tree.set_expanded(id, expanded.contains(folder));
            }
        }
        self.expanded.clone_from(expanded);
    }

    pub fn len(&self) -> usize {
        self.tree.visible_len()
    }

    pub fn has_folders(&self) -> bool {
        self.tree.has_folders()
    }

    pub fn any_collapsed(&self) -> bool {
        self.tree.any_collapsed()
    }

    pub fn row(&self, index: usize) -> Option<Shown> {
        let row = self.tree.row_at(index)?;
        let bytes = row.path();
        let directory = row.is_folder();
        let name = if directory {
            bytes.strip_suffix(b"/").unwrap_or(&bytes)
        } else {
            &bytes
        };
        Some(Shown {
            entry: ExplorerEntry {
                path: path(name),
                directory,
            },
            depth: row.depth,
            expanded: row.is_expanded(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn children(names: &[&str]) -> ExplorerChildren {
        let entries = names.iter().map(|name| ExplorerEntry {
            path: name.trim_end_matches('/').split('/').collect(),
            directory: name.ends_with('/'),
        });
        ExplorerChildren {
            entries: entries.collect(),
            truncated: false,
        }
    }

    fn shown(tree: &ExplorerTree) -> Vec<(String, usize)> {
        (0..tree.len())
            .filter_map(|index| tree.row(index))
            .map(|row| {
                let parts = row.entry.path.iter().map(|part| part.to_string_lossy());
                (parts.collect::<Vec<_>>().join("/"), row.depth)
            })
            .collect()
    }

    #[test]
    fn listings_come_in_any_order_and_change_only_their_folder() {
        let (root, src) = (None, Some(PathBuf::from("src")));
        let first = children(&["src/", "b10", "b2"]);
        let inner = children(&["src/lib.rs", "src/deep/"]);
        let mut tree = ExplorerTree::default();
        tree.expand(&BTreeSet::from(["src".into()]));
        // The folder is not there until the one around it is listed.
        tree.list([(&src, 2, Some(&inner))].into_iter());
        assert_eq!(tree.len(), 0);
        tree.list([(&root, 1, Some(&first)), (&src, 2, Some(&inner))].into_iter());
        let row = |name: &str, depth| (name.to_owned(), depth);
        let all = [
            row("src", 0),
            row("src/deep", 1),
            row("src/lib.rs", 1),
            row("b2", 0),
            row("b10", 0),
        ];
        assert_eq!(shown(&tree), all);
        assert!(tree.any_collapsed());

        let less = children(&["src/new.rs"]);
        tree.list([(&root, 1, Some(&first)), (&src, 3, Some(&less))].into_iter());
        assert_eq!(shown(&tree)[1], row("src/new.rs", 1));
        tree.expand(&BTreeSet::new());
        assert_eq!(tree.len(), 3);
        // A folder that went away and came back is listed again.
        tree.list([(&root, 4, None)].into_iter());
        assert_eq!(tree.len(), 0);
        tree.expand(&BTreeSet::from(["src".into()]));
        tree.list([(&root, 5, Some(&first)), (&src, 3, Some(&less))].into_iter());
        assert_eq!(shown(&tree)[1], row("src/new.rs", 1));
    }

    #[test]
    fn a_search_shows_its_files_with_every_folder_open() {
        let files = ["a/b/one", "a/two", "three"].map(|path| path.split('/').collect());
        let tree = ExplorerTree::found(&files);
        let names: Vec<_> = shown(&tree).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["a", "a/b", "a/b/one", "a/two", "three"]);
        assert!(tree.row(0).unwrap().expanded);
    }
}
