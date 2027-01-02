//! From Pierre's `path-store-ingest-basics.test.ts` and
//! `path-store-mutations-events.test.ts`.
mod common;
use butler_trees::{Collision, Entry, Expansion, Moved, Options, Order, Tree, TreeError};
use common::*;

#[test]
fn a_file_has_no_children_even_when_the_next_name_exists_elsewhere() {
    let mut tree = store(CLOSED, &["other", "plain"]);
    assert_eq!(tree.find(b"plain/other"), None);
    assert_eq!(
        rename(&mut tree, "other", "plain/other"),
        Err(TreeError::MissingParent("plain/other".into()))
    );
    assert_eq!(list(&tree), ["other", "plain"]);
}

#[test]
fn folders_come_before_files_in_natural_order() {
    let tree = store(
        CLOSED,
        &["b.txt", "a/file.ts", "a10.txt", "a2.txt", "a1.txt", "a/"],
    );
    assert_eq!(all(&tree), ["a/", "a1.txt", "a2.txt", "a10.txt", "b.txt"]);
    assert_eq!(
        list(&tree),
        ["a/file.ts", "a1.txt", "a2.txt", "a10.txt", "b.txt"]
    );
}

#[test]
fn a_mixed_list_is_ordered_as_pierre_orders_it() {
    let tree = store(
        apart(OPEN),
        &[
            "README.md",
            "a10.txt",
            "a2.txt",
            "a1.txt",
            "a/",
            "a/file.ts",
            "src/index.ts",
            "src/lib/",
            "src/lib/util10.ts",
            "src/lib/util2.ts",
            "src/Alpha.ts",
            "src/alpha.ts",
            "docs/",
            "docs/guide10.md",
            "docs/guide2.md",
            "tmp/",
            "tmp/10.log",
            "tmp/2.log",
        ],
    );
    assert_eq!(
        all(&tree),
        [
            "a/",
            "a/file.ts",
            "docs/",
            "docs/guide2.md",
            "docs/guide10.md",
            "src/",
            "src/lib/",
            "src/lib/util2.ts",
            "src/lib/util10.ts",
            "src/Alpha.ts",
            "src/alpha.ts",
            "src/index.ts",
            "tmp/",
            "tmp/2.log",
            "tmp/10.log",
            "a1.txt",
            "a2.txt",
            "a10.txt",
            "README.md",
        ]
    );
}

#[test]
fn numbers_of_any_length_compare_as_numbers() {
    let long = format!("v1{}", "0".repeat(40));
    let tree = store(CLOSED, &["v9", long.as_str(), "v010", "v10", "V2"]);
    assert_eq!(all(&tree), ["V2", "v9", "v010", "v10", long.as_str()]);
}

#[test]
fn a_folder_named_before_its_contents_is_not_nested_in_itself() {
    for paths in [
        vec!["/home/user/photos/", "/home/user/photos/raw/"],
        vec!["/a/b/", "/a/b/c/", "/a/b/c/d/"],
        vec!["/a/b/", "/a/c/", "/a/c/d/"],
    ] {
        let together = store(OPEN, &paths);
        let mut alone = store::<&str>(OPEN, &[]);
        for path in paths.iter().rev() {
            add(&mut alone, path).unwrap();
        }
        assert_eq!(all(&together), all(&alone));
    }
    assert_eq!(
        all(&store(
            OPEN,
            &["/home/user/photos/", "/home/user/photos/raw/"]
        )),
        ["/home/user/photos/raw/"]
    );
}

#[test]
fn flattening_is_the_default_and_can_be_off() {
    assert!(Options::default().flatten);
    let paths = ["src/lib/index.ts"];
    assert_eq!(all(&store(OPEN, &paths)), ["src/lib/", "src/lib/index.ts"]);
    assert_eq!(
        all(&store(apart(OPEN), &paths)),
        ["src/", "src/lib/", "src/lib/index.ts"]
    );
}

#[test]
fn a_chain_of_single_folders_is_one_row() {
    let tree = store(OPEN, &DEMO);
    assert_eq!(tree.visible_len(), 15);
    assert_eq!(
        paths(&tree, 11, 14),
        [
            "beta/keep.txt",
            "gamma/logs/",
            "gamma/logs/today.txt",
            "zeta.md"
        ]
    );
    let rows = tree.rows(12..14);
    assert_eq!(
        shown(&rows[0]),
        (
            "gamma/logs/".into(),
            "gamma/logs".into(),
            0,
            true,
            true,
            2,
            4
        )
    );
    assert_eq!(rows[0].chain().len(), 2);
    assert_ne!(rows[0].id, rows[0].head);
    assert_eq!((rows[1].depth, rows[1].is_folder()), (1, false));
}

#[test]
fn closed_chains_are_flattened_before_anything_is_opened() {
    let mut tree = store(CLOSED, &["config/project/app.config.json", "src/index.ts"]);
    assert_eq!(all(&tree), ["config/project/", "src/"]);
    assert!(!tree.row_at(0).unwrap().is_expanded());
    assert_eq!(tree.expand(b"config/project/"), Ok(1));
    assert_eq!(
        all(&tree),
        ["config/project/", "config/project/app.config.json", "src/"]
    );
}

#[test]
fn an_empty_tree_has_no_rows() {
    let tree = Tree::<()>::new(CLOSED);
    assert!(tree.is_empty() && list(&tree).is_empty() && tree.rows(0..10).is_empty());
    assert_eq!(tree.visible_len(), 0);
    assert!(tree.row_at(0).is_none() && tree.context(0).is_none());
}

#[test]
fn an_open_tree_closes_and_opens_again() {
    let mut tree = store(OPEN, &["README.md", "src/index.ts", "src/lib/util.ts"]);
    let open = [
        "src/",
        "src/lib/",
        "src/lib/util.ts",
        "src/index.ts",
        "README.md",
    ];
    assert_eq!(all(&tree), open);
    assert_eq!(tree.collapse(b"src/"), Ok(-3));
    assert_eq!(all(&tree), ["src/", "README.md"]);
    assert_eq!(tree.expand(b"src/"), Ok(3));
    assert_eq!(all(&tree), open);
}

#[test]
fn leaves_are_files_and_named_empty_folders() {
    let tree = store(
        CLOSED,
        &[
            "README.md",
            "src/index.ts",
            "src/components/Button.tsx",
            "tmp/",
        ],
    );
    assert_eq!(
        list(&tree),
        [
            "src/components/Button.tsx",
            "src/index.ts",
            "tmp/",
            "README.md"
        ]
    );
    for path in ["src", "src/"] {
        assert_eq!(
            list_in(&tree, path),
            ["src/components/Button.tsx", "src/index.ts"]
        );
    }
    assert_eq!(list_in(&tree, "tmp"), ["tmp/"]);
    assert!(list_in(&tree, "missing").is_empty());
    assert_eq!(list(&store(CLOSED, &list(&tree))), list(&tree));
}

#[test]
fn an_emptied_folder_stays_and_a_full_one_needs_saying_so() {
    let mut tree = store(CLOSED, &["src/index.ts"]);
    remove(&mut tree, "src/index.ts").unwrap();
    assert_eq!(list(&tree), ["src/"]);
    let mut tree = store(CLOSED, &["src/index.ts", "src/components/Button.tsx"]);
    assert_eq!(
        remove(&mut tree, "src/"),
        Err(TreeError::NotEmpty("src/".into()))
    );
    tree.remove(b"src/", true).unwrap();
    assert!(list(&tree).is_empty() && tree.is_empty());
}

#[test]
fn a_folder_cannot_go_into_itself_or_nowhere() {
    let mut tree = store(CLOSED, &["src/index.ts", "src/components/Button.tsx"]);
    assert_eq!(
        rename(&mut tree, "src/", "src/components/"),
        Err(TreeError::IntoItself)
    );
    assert_eq!(
        rename(&mut tree, "src/index.ts", "missing/index.ts"),
        Err(TreeError::MissingParent("missing/index.ts".into()))
    );
}

#[test]
fn a_moved_folder_keeps_what_was_open() {
    let mut tree = store(
        apart(OPEN),
        &["README.md", "src/components/Button.tsx", "tmp/"],
    );
    rename(&mut tree, "src/components/", "tmp/").unwrap();
    assert_eq!(
        all(&tree),
        [
            "src/",
            "tmp/",
            "tmp/components/",
            "tmp/components/Button.tsx",
            "README.md"
        ]
    );
    assert_eq!(
        list(&tree),
        ["src/", "tmp/components/Button.tsx", "README.md"]
    );
}

#[test]
fn saved_folders_open_with_those_above_them() {
    let tree = opened(
        apart(CLOSED),
        &["docs/guide.md", "src/live/main.ts", "src/old/other.ts"],
        &["docs/guide.md", "src/live/", "src/old/gone/"],
    );
    assert_eq!(
        all(&tree),
        ["docs/", "src/", "src/live/", "src/live/main.ts", "src/old/"]
    );
    let tree = opened(
        apart(CLOSED),
        &["/abs/file", "/other/file", "a//file", "a/other"],
        &["", "/", "/abs/", "a/", "a//"],
    );
    assert_eq!(
        all(&tree),
        [
            "/",
            "/abs/",
            "/abs/file",
            "/other/",
            "a/",
            "a//",
            "a//file",
            "a/other"
        ]
    );
    for path in ["", "/"] {
        let tree = opened(CLOSED, &["/file"], &[path]);
        assert_eq!(expanded(&tree, "/"), path == "/");
    }
    let tree = opened(apart(CLOSED), &["a/cab/c/c.ts"], &["a/b/abc.ts", "a/cab/c"]);
    assert_eq!(all(&tree), ["a/", "a/cab/", "a/cab/c/", "a/cab/c/c.ts"]);
}

#[test]
fn a_file_and_a_folder_can_share_a_name() {
    let mut tree = opened(CLOSED, &["other/file", "same/file", "same"], &["same/"]);
    assert_eq!(all(&tree), ["other/", "same/", "same/file", "same"]);
    let file = tree.find(b"same").unwrap();
    let folder = tree.find(b"same/").unwrap();
    assert!(!tree.is_folder(file) && tree.is_folder(folder));
    assert_eq!(
        (tree.index_of(file), tree.index_of(folder)),
        (Some(3), Some(1))
    );
    // Changed from Pierre, which refuses to add either beside the other.
    add(&mut tree, "other").unwrap();
    assert_eq!(
        all(&tree),
        ["other/", "same/", "same/file", "other", "same"]
    );
}

#[test]
fn siblings_can_stay_as_given() {
    let options = Options {
        order: Order::AsGiven,
        ..OPEN
    };
    let mut tree = store(options, &["z.ts", "b/2", "a.ts", "b/1", "a/x"]);
    assert_eq!(
        all(&tree),
        ["z.ts", "b/", "b/2", "b/1", "a.ts", "a/", "a/x"]
    );
    add(&mut tree, "b/0").unwrap();
    add(&mut tree, "0").unwrap();
    assert_eq!(
        all(&tree),
        ["z.ts", "b/", "b/2", "b/1", "b/0", "a.ts", "a/", "a/x", "0"]
    );
}

#[test]
fn paths_need_not_be_text() {
    let name = b"odd\xff/\xfe.rs".as_slice();
    let tree = Tree::build(OPEN, [Entry::File(name, 7)]).unwrap();
    let id = tree.find(name).unwrap();
    assert_eq!((tree.path(id), tree.file(id)), (name.to_vec(), Some(&7)));
}

#[test]
fn additions_land_in_order_and_only_once() {
    let mut tree = store(CLOSED, &["README.md", "src/index.ts"]);
    add(&mut tree, "src/components/").unwrap();
    add(&mut tree, "src/components/Button.tsx").unwrap();
    assert_eq!(
        list(&tree),
        ["src/components/Button.tsx", "src/index.ts", "README.md"]
    );
    for path in ["src/index.ts", "src/components/"] {
        assert_eq!(add(&mut tree, path), Err(TreeError::Exists(path.into())));
    }
    assert!(matches!(
        Tree::build(CLOSED, ["a", "a"].map(entry)),
        Err(TreeError::Exists(_))
    ));
    assert_eq!(tree.len(), 5);
}

#[test]
fn moving_into_a_folder_keeps_the_name() {
    let mut tree = store(CLOSED, &["README.md", "src/index.ts", "tmp/"]);
    rename(&mut tree, "README.md", "tmp/").unwrap();
    assert_eq!(list(&tree), ["src/index.ts", "tmp/README.md"]);
}

#[test]
fn moving_across_the_open_depth_changes_what_is_open() {
    let options = apart(Options {
        expansion: Expansion::To(2),
        ..OPEN
    });
    let mut tree = store(options, &["d/sub/z", "d/item", "t/next/k"]);
    let before = all(&tree);
    assert_eq!(
        rename(&mut tree, "d/", "t/next/d/"),
        Ok(Moved::To { rows: -3 })
    );
    assert_eq!(all(&tree), ["t/", "t/next/", "t/next/d/", "t/next/k"]);
    assert_eq!(index(&tree, "t/next/k"), Some(3));
    assert_eq!(index(&tree, "t/next/d/sub/z"), None);
    assert_eq!(
        rename(&mut tree, "t/next/d/", "d/"),
        Ok(Moved::To { rows: 3 })
    );
    assert_eq!(all(&tree), before);
}

#[test]
fn a_moved_wide_folder_keeps_its_choices() {
    let options = Options {
        expansion: Expansion::To(2),
        ..OPEN
    };
    let mut paths: Vec<_> = (0..130).map(|n| format!("d/sub{n}/x")).collect();
    paths.push("t/other".into());
    let mut tree = store(options, &paths);
    tree.collapse(b"d/sub0/").unwrap();
    tree.collapse(b"d/sub1/").unwrap();
    rename(&mut tree, "d/", "t/d/").unwrap();
    assert_eq!(tree.visible_len(), 133);
    assert_eq!(index(&tree, "t/d/sub129/"), Some(131));
    assert_eq!(common::paths(&tree, 131, 132), ["t/d/sub129/", "t/other"]);
    tree.expand(b"t/d/sub0/").unwrap();
    assert!(expanded(&tree, "t/d/sub0/"));
    assert_eq!(index(&tree, "t/d/sub129/"), Some(132));
    rename(&mut tree, "t/d/", "d/").unwrap();
    assert!(!expanded(&tree, "d/sub1/"));
    assert_eq!(tree.visible_len(), 262);
    assert_eq!(index(&tree, "d/sub129/x"), Some(259));
}

#[test]
fn a_moved_chain_follows_the_depth_of_its_last_folder() {
    let options = Options {
        expansion: Expansion::To(2),
        ..OPEN
    };
    let mut tree = store(options, &["d/sub/x", "t/other"]);
    rename(&mut tree, "d/", "t/d/").unwrap();
    assert_eq!(all(&tree), ["t/", "t/d/sub/", "t/other"]);
    assert_eq!(index(&tree, "t/other"), Some(2));
}

#[test]
fn collisions_are_refused_skipped_or_replaced() {
    let mut tree = store(CLOSED, &["a.ts", "b.ts"]);
    let mut go = |how| tree.rename(b"a.ts", b"b.ts", how);
    assert_eq!(go(Collision::Refuse), Err(TreeError::Exists("b.ts".into())));
    assert_eq!(go(Collision::Skip), Ok(Moved::Stayed));
    assert_eq!(go(Collision::Replace), Ok(Moved::To { rows: -1 }));
    assert_eq!((list(&tree), tree.len()), (vec!["b.ts".to_owned()], 1));
}

#[test]
fn siblings_keep_their_places_after_one_is_removed_and_one_moved() {
    let options = apart(Options {
        expansion: Expansion::To(1),
        ..OPEN
    });
    let mut tree = store(options, &["src/a.ts", "src/b.ts", "src/c.ts"]);
    remove(&mut tree, "src/b.ts").unwrap();
    rename(&mut tree, "src/c.ts", "c.ts").unwrap();
    assert_eq!(all(&tree), ["src/", "src/a.ts", "c.ts"]);
}

#[test]
fn a_chain_splits_and_joins_as_siblings_come_and_go() {
    let mut tree = store(OPEN, &["a/b/c/file.ts"]);
    assert_eq!(
        depths(&tree),
        [(0, "a/b/c/".into()), (1, "a/b/c/file.ts".into())]
    );
    assert_matches_rebuild(&tree, OPEN);
    assert_eq!(add(&mut tree, "a/b/peer.ts"), Ok(2));
    assert_eq!(
        depths(&tree),
        [
            (0, "a/b/".into()),
            (1, "a/b/c/".into()),
            (2, "a/b/c/file.ts".into()),
            (1, "a/b/peer.ts".into()),
        ]
    );
    assert_matches_rebuild(&tree, OPEN);
    assert_eq!(remove(&mut tree, "a/b/peer.ts"), Ok(-2));
    assert_eq!(all(&tree), ["a/b/c/", "a/b/c/file.ts"]);
    assert_matches_rebuild(&tree, OPEN);
}

#[test]
fn every_folder_opens_and_closes_at_once() {
    let mut tree = store(OPEN, &DEMO);
    assert!(!tree.any_collapsed());
    tree.collapse(b"alpha/").unwrap();
    assert!(tree.any_collapsed());
    assert_eq!(tree.chosen_folders(false), [b"alpha/".to_vec()]);
    tree.set_all_expanded(false);
    assert_eq!(all(&tree), ["alpha/", "beta/", "gamma/logs/", "zeta.md"]);
    tree.set_all_expanded(true);
    assert_eq!(tree.visible_len(), 15);
    tree.set_all_expanded(false);
    let id = tree.find(b"alpha/src/utils/math.ts").unwrap();
    assert_eq!(tree.index_of(id), None);
    let at = tree.reveal(id).unwrap();
    assert_eq!(paths(&tree, at, at), ["alpha/src/utils/math.ts"]);
}
