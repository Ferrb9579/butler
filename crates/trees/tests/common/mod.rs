//! Shared by the tests translated from Pierre's `packages/path-store/test`.
#![allow(dead_code, reason = "each test file uses a part of this")]
use butler_trees::{Collision, Entry, Expansion, Moved, Options, Row, RowKind, Tree, TreeError};

pub type Store = Tree<()>;

pub const OPEN: Options = Options {
    order: butler_trees::Order::Natural,
    expansion: Expansion::Open,
    flatten: true,
};
pub const CLOSED: Options = Options {
    expansion: Expansion::Closed,
    ..OPEN
};

pub const fn apart(options: Options) -> Options {
    Options {
        flatten: false,
        ..options
    }
}

/// As Pierre writes them: a path ending in a slash is a folder.
pub fn entry(path: &str) -> Entry<&str, ()> {
    if path.ends_with('/') {
        Entry::Folder(path)
    } else {
        Entry::File(path, ())
    }
}

pub fn store<P: AsRef<str>>(options: Options, paths: &[P]) -> Store {
    opened(options, paths, &[])
}

pub fn opened<P: AsRef<str>>(options: Options, paths: &[P], open: &[&str]) -> Store {
    let entries = paths.iter().map(|path| entry(path.as_ref()));
    Tree::build_opened(options, entries, open).expect("a valid list")
}

pub fn add(store: &mut Store, path: &str) -> Result<isize, TreeError> {
    store.extend([entry(path)])
}

pub fn remove(store: &mut Store, path: &str) -> Result<isize, TreeError> {
    store.remove(path.as_bytes(), false)
}

pub fn rename(store: &mut Store, from: &str, to: &str) -> Result<Moved, TreeError> {
    store.rename(from.as_bytes(), to.as_bytes(), Collision::Refuse)
}

pub fn text(path: Vec<u8>) -> String {
    String::from_utf8(path).expect("text")
}

pub fn list(store: &Store) -> Vec<String> {
    let ids = store.leaves(None);
    ids.into_iter().map(|id| text(store.path(id))).collect()
}

pub fn list_in(store: &Store, path: &str) -> Vec<String> {
    let ids = store
        .find(path.as_bytes())
        .map(|id| store.leaves(Some(id)))
        .unwrap_or_default();
    ids.into_iter().map(|id| text(store.path(id))).collect()
}

/// Pierre's slices name their last row.
pub fn paths(store: &Store, first: usize, last: usize) -> Vec<String> {
    let rows = store.rows(first..last + 1);
    rows.iter().map(|row| text(row.path())).collect()
}

pub fn all(store: &Store) -> Vec<String> {
    paths(store, 0, store.visible_len())
}

pub fn index(store: &Store, path: &str) -> Option<usize> {
    store.index_of(store.find(path.as_bytes())?)
}

pub fn expanded(store: &Store, path: &str) -> bool {
    store.is_expanded(store.find(path.as_bytes()).expect("a folder"))
}

pub type Shown = (String, String, usize, bool, bool, usize, usize);

pub fn shown(row: &Row<'_, ()>) -> Shown {
    let children = matches!(
        row.kind,
        RowKind::Folder {
            has_children: true,
            ..
        }
    );
    (
        text(row.path()),
        text(row.label()),
        row.depth,
        row.is_expanded(),
        children,
        row.position,
        row.siblings,
    )
}

pub fn depths(store: &Store) -> Vec<(usize, String)> {
    let rows = store.rows(0..store.visible_len());
    rows.iter()
        .map(|row| (row.depth, text(row.path())))
        .collect()
}

/// A tree made afresh from this one's list shows the same rows, and each row
/// is found alone and by its path.
pub fn assert_matches_rebuild(store: &Store, options: Options) {
    let rows: Vec<_> = store
        .rows(0..store.visible_len())
        .iter()
        .map(shown)
        .collect();
    assert_eq!(rows.len(), store.visible_len());
    let open: Vec<_> = {
        let ids = store.leaves(None);
        let mut folders = std::collections::BTreeSet::new();
        for id in ids {
            let path = text(store.path(id));
            for (at, _) in path.match_indices('/') {
                folders.insert(path[..=at].to_owned());
            }
        }
        folders
            .into_iter()
            .filter(|path| expanded(store, path))
            .collect()
    };
    let closed = Options {
        expansion: Expansion::Closed,
        ..options
    };
    let mut rebuilt = store_of(closed, &list(store));
    for path in &open {
        rebuilt.expand(path.as_bytes()).expect("a folder");
    }
    let again: Vec<_> = rebuilt
        .rows(0..rebuilt.visible_len())
        .iter()
        .map(shown)
        .collect();
    assert_eq!(rows, again);
    for (at, row) in rows.iter().enumerate() {
        assert_eq!(index(store, &row.0), Some(at), "{}", row.0);
        assert_eq!(shown(&store.row_at(at).expect("a row")), *row);
    }
}

fn store_of(options: Options, paths: &[String]) -> Store {
    store(options, paths)
}

pub fn wide(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("wide/item{n}.ts")).collect()
}

pub fn wide_root(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("item{n}.ts")).collect()
}

pub fn deep(levels: usize, sibling: bool) -> Vec<String> {
    let folders: Vec<_> = (1..=levels).map(|n| format!("level{n}")).collect();
    let mut paths = vec![format!("{}/leaf.txt", folders.join("/"))];
    if sibling {
        paths.push("sibling-folder/child.txt".into());
    }
    paths.push("root.txt".into());
    paths
}

pub const DEMO: [&str; 8] = [
    "alpha/docs/readme.md",
    "alpha/src/app.ts",
    "alpha/src/utils/math.ts",
    "alpha/todo.txt",
    "beta/archive/notes.txt",
    "beta/keep.txt",
    "gamma/logs/today.txt",
    "zeta.md",
];
