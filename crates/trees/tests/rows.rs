//! From Pierre's `path-store-visible-projection.test.ts`,
//! `path-store-wide-adds.test.ts` and `path-store-async-loading.test.ts`.
mod common;
use butler_trees::{Entry, Expansion, LoadState, Options, RowKind, TreeError};
use common::*;

#[test]
fn a_row_knows_the_folders_it_stands_in() {
    let tree = store(
        OPEN,
        &[
            "README.md",
            "src/index.ts",
            "src/lib/a.ts",
            "src/lib/b.ts",
            "src/test/spec.ts",
        ],
    );
    let context = tree.context(2).unwrap();
    assert_eq!(text(context.row.path()), "src/lib/a.ts");
    assert_eq!(
        (
            context.index,
            context.last_index,
            context.row.position,
            context.row.siblings
        ),
        (2, 2, 0, 2)
    );
    let above: Vec<_> = context
        .ancestors
        .iter()
        .map(|above| {
            let row = &above.row;
            (
                above.index,
                text(row.path()),
                row.position,
                row.siblings,
                above.last_index,
            )
        })
        .collect();
    assert_eq!(
        above,
        [(0, "src/".into(), 0, 2, 6), (1, "src/lib/".into(), 0, 3, 3)]
    );
}

#[test]
fn a_flattened_row_closes_and_opens_at_the_same_depth() {
    let mut tree = store(OPEN, &["src/lib/index.ts"]);
    let open = depths(&tree);
    tree.collapse(b"src/lib/").unwrap();
    assert_eq!(depths(&tree), [(0, "src/lib/".into())]);
    tree.expand(b"src/lib/").unwrap();
    assert_eq!(depths(&tree), open);
}

#[test]
fn folders_open_to_a_depth_and_where_chosen() {
    let options = Options {
        expansion: Expansion::To(1),
        ..OPEN
    };
    let paths = ["README.md", "src/index.ts", "src/lib/util.ts"];
    assert_eq!(
        all(&store(options, &paths)),
        ["src/", "src/lib/", "src/index.ts", "README.md"]
    );
    assert_eq!(
        all(&opened(options, &paths, &["src/lib/"])),
        [
            "src/",
            "src/lib/",
            "src/lib/util.ts",
            "src/index.ts",
            "README.md"
        ]
    );
}

#[test]
fn counts_follow_opening() {
    let mut tree = store(
        apart(CLOSED),
        &[
            "README.md",
            "src/index.ts",
            "src/components/Button.tsx",
            "tmp/",
        ],
    );
    assert_eq!(all(&tree), ["src/", "tmp/", "README.md"]);
    tree.expand(b"src/").unwrap();
    assert_eq!(
        all(&tree),
        [
            "src/",
            "src/components/",
            "src/index.ts",
            "tmp/",
            "README.md"
        ]
    );
    tree.expand(b"src/components/").unwrap();
    assert_eq!(tree.visible_len(), 6);
    assert_eq!(
        paths(&tree, 1, 3),
        [
            "src/components/",
            "src/components/Button.tsx",
            "src/index.ts"
        ]
    );
}

#[test]
fn changes_in_a_closed_folder_leave_the_rows() {
    let mut tree = store(apart(CLOSED), &["src/a.ts", "src/b.ts", "b/y.ts"]);
    assert_eq!(add(&mut tree, "src/c.ts"), Ok(0));
    assert_eq!(remove(&mut tree, "src/b.ts"), Ok(0));
    rename(&mut tree, "src/a.ts", "b/").unwrap();
    assert_eq!(all(&tree), ["b/", "src/"]);
}

#[test]
fn rows_past_either_end_are_left_out() {
    let tree = store(CLOSED, &["a", "b"]);
    assert_eq!(tree.rows(0..50).len(), 2);
    assert!(tree.rows(2..50).is_empty() && tree.row_at(2).is_none());
}

#[test]
fn depth_returns_after_a_deep_folder() {
    assert_eq!(
        depths(&store(apart(OPEN), &deep(5, true))),
        [
            (0, "level1/".into()),
            (1, "level1/level2/".into()),
            (2, "level1/level2/level3/".into()),
            (3, "level1/level2/level3/level4/".into()),
            (4, "level1/level2/level3/level4/level5/".into()),
            (5, "level1/level2/level3/level4/level5/leaf.txt".into()),
            (0, "sibling-folder/".into()),
            (1, "sibling-folder/child.txt".into()),
            (0, "root.txt".into()),
        ]
    );
    assert_eq!(
        depths(&store(OPEN, &deep(5, true))),
        [
            (0, "level1/level2/level3/level4/level5/".into()),
            (1, "level1/level2/level3/level4/level5/leaf.txt".into()),
            (0, "sibling-folder/".into()),
            (1, "sibling-folder/child.txt".into()),
            (0, "root.txt".into()),
        ]
    );
    for options in [OPEN, apart(OPEN)] {
        for paths in [deep(5, false), deep(80, true)] {
            assert_matches_rebuild(&store(options, &paths), options);
        }
    }
}

#[test]
fn places_among_siblings_count_the_whole_folder() {
    let tree = store(apart(OPEN), &wide(1000));
    let rows = tree.rows(0..512);
    assert_eq!((rows[0].position, rows[0].siblings), (0, 1));
    assert_eq!((rows[1].position, rows[1].siblings), (0, 1000));
    assert_eq!(text(rows[511].path()), "wide/item511.ts");
    assert_eq!((rows[511].position, rows[511].siblings), (510, 1000));
}

#[test]
fn rows_change_at_once_inside_open_folders() {
    let options = apart(Options {
        expansion: Expansion::To(1),
        ..OPEN
    });
    let mut tree = store(options, &["README.md", "src/index.ts"]);
    add(&mut tree, "src/components/").unwrap();
    add(&mut tree, "src/components/Button.tsx").unwrap();
    let closed = ["src/", "src/components/", "src/index.ts", "README.md"];
    assert_eq!(all(&tree), closed);
    tree.expand(b"src/components/").unwrap();
    assert_eq!(tree.visible_len(), 5);
    remove(&mut tree, "src/components/Button.tsx").unwrap();
    assert_eq!(all(&tree), closed);
    assert_eq!(
        list(&tree),
        ["src/components/", "src/index.ts", "README.md"]
    );
}

#[test]
fn a_chain_splits_while_it_is_open_or_closed() {
    let mut tree = store(CLOSED, &["config/project/app.config.json", "src/index.ts"]);
    tree.expand(b"config/project/").unwrap();
    assert_eq!(add(&mut tree, "config/peer.ts"), Ok(-1));
    assert_eq!(all(&tree), ["config/", "src/"]);
    assert_eq!(remove(&mut tree, "config/peer.ts"), Ok(1));
    assert_eq!(
        all(&tree),
        ["config/project/", "config/project/app.config.json", "src/"]
    );
}

#[test]
fn the_demo_tree_moves_as_expected() {
    let mut tree = store(OPEN, &DEMO);
    assert_eq!(
        paths(&tree, 2, 5),
        [
            "alpha/docs/readme.md",
            "alpha/src/",
            "alpha/src/utils/",
            "alpha/src/utils/math.ts"
        ]
    );
    tree.collapse(b"alpha/src/utils/").unwrap();
    assert_eq!(
        paths(&tree, 8, 11),
        [
            "beta/archive/",
            "beta/archive/notes.txt",
            "beta/keep.txt",
            "gamma/logs/"
        ]
    );
    tree.expand(b"alpha/src/utils/").unwrap();
    rename(&mut tree, "alpha/docs/readme.md", "alpha/").unwrap();
    assert_eq!(
        paths(&tree, 0, 7),
        [
            "alpha/",
            "alpha/docs/",
            "alpha/src/",
            "alpha/src/utils/",
            "alpha/src/utils/math.ts",
            "alpha/src/app.ts",
            "alpha/readme.md",
            "alpha/todo.txt",
        ]
    );
    assert_matches_rebuild(&tree, OPEN);
}

#[test]
fn windows_in_the_middle_of_wide_folders() {
    assert_eq!(
        paths(&store(OPEN, &wide_root(160)), 95, 97),
        ["item96.ts", "item97.ts", "item98.ts"]
    );
    assert_eq!(
        paths(&store(OPEN, &wide(160)), 95, 97),
        ["wide/item95.ts", "wide/item96.ts", "wide/item97.ts"]
    );
}

#[test]
fn wide_folders_match_a_rebuild_after_changes() {
    for (inside, names) in [("wide/", wide(160)), ("", wide_root(160))] {
        let mut tree = store(OPEN, &names);
        let at = |name: &str| format!("{inside}{name}");
        remove(&mut tree, &at("item32.ts")).unwrap();
        rename(&mut tree, &at("item97.ts"), &at("item97-renamed.ts")).unwrap();
        add(&mut tree, &at("item161.ts")).unwrap();
        assert_matches_rebuild(&tree, OPEN);
    }
    for count in [63, 127, 128] {
        let mut tree = store(OPEN, &wide(count));
        let next = format!("wide/item{}.ts", count + 1);
        add(&mut tree, &next).unwrap();
        assert_matches_rebuild(&tree, OPEN);
        remove(&mut tree, &next).unwrap();
        assert_matches_rebuild(&tree, OPEN);
    }
}

#[test]
fn many_additions_at_once_match_one_by_one() {
    let given: Vec<_> = wide(300).into_iter().skip(1).step_by(2).collect();
    let (mut together, mut alone) = (store(OPEN, &given), store(OPEN, &given));
    let mut added = Vec::new();
    for n in (1..300).rev().step_by(2) {
        added.push(format!("wide/item{n}.ts"));
        added.push(format!("other/dir{n}/a/b"));
    }
    let rows = together
        .extend(added.iter().map(|path| entry(path)))
        .unwrap();
    let singly: isize = added
        .iter()
        .map(|path| add(&mut alone, path).unwrap())
        .sum();
    assert_eq!(rows, singly);
    assert_eq!(all(&together), all(&alone));
    for tree in [&mut together, &mut alone] {
        add(tree, "other/dir1/extra").unwrap();
        rename(tree, "other/dir1/", "wide/dir1/").unwrap();
        add(tree, "wide/a").unwrap();
        remove(tree, "wide/item127.ts").unwrap();
        add(tree, "wide/item127.ts").unwrap();
        assert_matches_rebuild(tree, OPEN);
    }
    assert_eq!(all(&together), all(&alone));
}

#[test]
fn reversed_additions_to_a_wide_folder_end_in_order() {
    let paths: Vec<_> = (0..1024).map(|n| format!("wide/dir{n}/")).collect();
    for reverse in [false, true] {
        let mut tree = store(OPEN, &["wide/"]);
        let mut given: Vec<_> = paths.iter().map(|path| entry(path)).collect();
        if reverse {
            given.reverse();
        }
        tree.extend(given).unwrap();
        assert_eq!(list(&tree), paths);
        assert_eq!(common::paths(&tree, 992, 1024), paths[991..]);
    }
}

#[test]
fn a_refused_addition_leaves_the_earlier_ones_in_order() {
    let paths = wide(257);
    let mut tree = store::<&str>(OPEN, &[]);
    let given = paths.iter().rev().chain(&paths[..1]);
    let refused = tree.extend(given.map(|path| entry(path)));
    assert_eq!(refused, Err(TreeError::Exists(paths[0].clone())));
    assert_eq!(list(&tree), paths);
    assert_eq!(index(&tree, &paths[128]), Some(129));
    remove(&mut tree, &paths[0]).unwrap();
    assert_eq!(common::paths(&tree, 256, 256), paths[256..]);
}

#[test]
fn a_folder_says_whether_its_contents_are_known() {
    let mut tree = store(apart(OPEN), &["src/"]);
    let src = tree.find(b"src/").unwrap();
    let row_load = |tree: &Store| match tree.row_at(0).unwrap().kind {
        RowKind::Folder { load, .. } => load,
        RowKind::File(()) => panic!("a folder"),
    };
    assert_eq!(row_load(&tree), LoadState::Loaded);
    tree.mark_unloaded(b"src/").unwrap();
    assert_eq!(row_load(&tree), LoadState::Unloaded);
    let first = tree.begin_load(src).unwrap();
    assert!(!first.reused && tree.begin_load(src).unwrap().reused);
    assert_eq!(row_load(&tree), LoadState::Loading);
    assert!(tree.fail_load(&first, Some("boom".into())));
    assert_eq!(row_load(&tree), LoadState::Failed(Some("boom".into())));
    let retry = tree.begin_load(src).unwrap();
    assert!(!tree.finish_load(&first) && !tree.fail_load(&first, None));
    assert_eq!(
        tree.apply_load(&first, vec![entry("src/stale.ts")]),
        Ok(false)
    );
    assert_eq!(
        tree.apply_load(&retry, vec![entry("src/live.ts")]),
        Ok(true)
    );
    assert!(tree.finish_load(&retry));
    assert_eq!(list(&tree), ["src/live.ts"]);
    assert_eq!(
        tree.mark_unloaded(b"src/"),
        Err(TreeError::NotEmpty("src/".into()))
    );
}

#[test]
fn a_page_of_contents_is_taken_whole_or_not_at_all() {
    let mut tree = store(OPEN, &["src/lib/existing.ts", "src/z.ts", "tmp/"]);
    let src = tree.find(b"src/").unwrap();
    let ticket = tree.begin_load(src).unwrap();
    let mut page = |paths: &[&str]| {
        let entries: Vec<Entry<&str, ()>> = paths.iter().map(|path| entry(path)).collect();
        tree.apply_load(&ticket, entries)
    };
    assert_eq!(page(&["src/lib/", "src/b.ts"]), Ok(true));
    assert_eq!(page(&["src/new/", "src/a.ts"]), Ok(true));
    for refused in ["src/lib/", "src/b.ts", "src/c.ts", "tmp/outside.ts", "src/"] {
        assert!(page(&["src/c.ts", refused]).is_err(), "{refused}");
    }
    assert_eq!(
        list(&tree),
        [
            "src/lib/existing.ts",
            "src/new/",
            "src/a.ts",
            "src/b.ts",
            "src/z.ts",
            "tmp/"
        ]
    );
}

#[test]
fn a_load_follows_its_folder() {
    let mut tree = store(OPEN, &["src/", "tmp/"]);
    let src = tree.find(b"src/").unwrap();
    let ticket = tree.begin_load(src).unwrap();
    assert_eq!(
        tree.apply_load(&ticket, vec![entry("src/lib/index.ts")]),
        Ok(true)
    );
    // The chain shows as loading while its first folder still is.
    assert!(matches!(
        tree.row_at(0).unwrap().kind,
        RowKind::Folder {
            load: LoadState::Loading,
            ..
        }
    ));
    rename(&mut tree, "src/", "tmp/").unwrap();
    assert_eq!(
        tree.apply_load(&ticket, vec![entry("tmp/src/file.ts")]),
        Ok(true)
    );
    assert!(tree.finish_load(&ticket));
    let again = tree.begin_load(src).unwrap();
    tree.remove(b"tmp/src/", true).unwrap();
    assert!(!tree.finish_load(&again) && !tree.fail_load(&again, None));
}
