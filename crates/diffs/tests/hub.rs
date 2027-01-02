//! From Pierre's `getPatchViewerHref.test.ts`, `describeDiffTarget.test.ts`
//! and `diffsHubDataAccumulator.test.ts` in `apps/diffshub`.
use butler_diffs::{
    FileChange,
    hub::{Arrived, BadLink, Collection, Rest, Splitter, Target},
};

const SHA: &str = "83fea5e63ef8751ddbcfabe33154bc2e096c3d85";

#[test]
fn every_way_to_write_a_link_leads_to_the_same_patch() {
    for (input, page, name) in [
        (
            "https://github.com/o/r/pull/123",
            "o/r/pull/123",
            "o/r #123",
        ),
        (
            "https://github.com/o/r/pull/123/changes",
            "o/r/pull/123",
            "o/r #123",
        ),
        (
            "https://github.com/o/r/pull/123/files?w=1#diff-1",
            "o/r/pull/123",
            "o/r #123",
        ),
        ("github.com/o/r/pull/123", "o/r/pull/123", "o/r #123"),
        (" o/r/pull/123/ ", "o/r/pull/123", "o/r #123"),
        ("/o/r/pull/123.diff", "o/r/pull/123", "o/r #123"),
        (
            "node.js/n.ode#59805",
            "node.js/n.ode/pull/59805",
            "node.js/n.ode #59805",
        ),
        (
            "https://patch-diff.githubusercontent.com/raw/o/r/pull/9.diff",
            "o/r/pull/9",
            "o/r #9",
        ),
        ("o/r/commit/abc1234", "o/r/commit/abc1234", "o/r@abc1234"),
        (
            "https://github.com/torvalds/linux/compare/v6.0...v7.0",
            "torvalds/linux/compare/v6.0...v7.0",
            "torvalds/linux v6.0...v7.0",
        ),
        (
            "https://github.com/o/r/compare/main...me:feature%2Fone%23two",
            "o/r/compare/main...me:feature/one%23two",
            "o/r main...me:feature/one#two",
        ),
    ] {
        let target = Target::parse(input).unwrap_or_else(|error| panic!("{input}: {error}"));
        assert_eq!(
            target.page(),
            format!("https://github.com/{page}"),
            "{input}"
        );
        assert_eq!(target.diff(), format!("https://github.com/{page}.diff"));
        assert_eq!(target.to_string(), name);
        // What is shown can be opened again.
        assert_eq!(Target::parse(&target.page()).as_ref(), Ok(&target));
    }
    for tab in ["files", "changes", "commits"] {
        let link = format!("https://github.com/o/r/pull/1/{tab}/{SHA}");
        let target = Target::parse(&link).unwrap();
        assert_eq!(target.to_string(), "o/r@83fea5e");
        assert_eq!(target.api_path(), format!("repos/o/r/commits/{SHA}"));
    }
    let range = Target::parse("o/r/compare/a/b...c").unwrap();
    assert_eq!(range.api_path(), "repos/o/r/compare/a%2Fb...c");
}

#[test]
fn other_links_are_turned_away_with_the_reason() {
    for (input, reason) in [
        ("  ", BadLink::Empty),
        ("not a link", BadLink::NoDiff),
        ("o/r", BadLink::NoDiff),
        ("https://github.com/", BadLink::NoDiff),
        ("https://github.com/o/r/tree/main", BadLink::NoDiff),
        ("https://github.com/o/r/pull/one", BadLink::NoDiff),
        ("https://github.com/o/r/commit/main", BadLink::NoDiff),
        ("https://github.com/../r/pull/1", BadLink::NoDiff),
        ("https://github.com/o%2F/r/pull/1", BadLink::NoDiff),
        ("https://gitlab.com/o/r/pull/1", BadLink::OtherSite),
        ("example.com/o/r/pull/1", BadLink::OtherSite),
        (
            "https://github.com.example.com/o/r/pull/1",
            BadLink::OtherSite,
        ),
        ("https://me@github.com/o/r/pull/1", BadLink::OtherSite),
        ("file:///etc/passwd", BadLink::OtherSite),
    ] {
        assert_eq!(Target::parse(input), Err(reason), "{input}");
    }
}

fn file(path: &str, lines: &str) -> String {
    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n{lines}")
}

/// Cut into pieces of one size, a patch gives the same files.
fn split(patch: &str, size: usize) -> (Vec<String>, Rest) {
    let mut splitter = Splitter::default();
    let files: Vec<_> = patch
        .as_bytes()
        .chunks(size)
        .flat_map(|chunk| splitter.push(chunk))
        .map(|file| String::from_utf8(file).unwrap())
        .collect();
    (files, splitter.finish())
}

#[test]
fn files_are_whole_however_the_patch_arrives() {
    let (one, two) = (file("one", "-a\n+b\n"), file("two", "-c\n+d\n"));
    let three = file("three", "-diff --git old\n+diff --git new\n");
    let patch = format!("{one}{two}{three}");
    for size in [1, 2, 7, 11, 12, 13, 64, 10_000] {
        let (files, rest) = split(&patch, size);
        assert_eq!(files, [one.clone(), two.clone()], "{size}");
        assert_eq!(rest, Rest::File(three.clone().into_bytes()));
    }
    assert_eq!(split("\n \n", 1).1, Rest::Nothing);
    let plain = "--- a\n+++ a\n@@ -1 +1 @@\n-a\n+b\n";
    assert_eq!(split(plain, 3), (vec![], Rest::Whole(plain.into())));
}

fn collect(patch: &str) -> Collection {
    let mut all = Collection::default();
    let mut splitter = Splitter::default();
    for file in splitter.push(patch.as_bytes()) {
        all.take(Arrived::file(file));
    }
    match splitter.finish() {
        Rest::Nothing => {}
        Rest::File(file) => all.take(Arrived::file(file)),
        Rest::Whole(text) => all.take(Arrived::whole(text)),
    }
    all
}

fn paths(all: &Collection) -> Vec<String> {
    let path = |entry: &butler_diffs::hub::Entry| String::from_utf8_lossy(&entry.path).into_owned();
    all.entries().iter().map(path).collect()
}

#[test]
fn each_commit_of_a_mailed_patch_has_a_folder() {
    let mail = |sha: &str, name: &str| {
        format!(
            "From {sha} Mon Sep 17 00:00:00 2001\nSubject: x\n\n---\n {name} | 2 +-\n\n{}-- \n2.50.0\n\n",
            file(name, "-a\n+b\n")
        )
    };
    let patch = format!("{}{}", mail("1234567aa", "x"), mail("abcdef012", "x"));
    for size in [5, 10_000] {
        let (files, rest) = split(&patch, size);
        assert!(files[0].starts_with("From 1234567aa") && files[0].ends_with("2.50.0\n\n"));
        assert!(matches!(rest, Rest::File(text) if text.starts_with(b"From abcdef012")));
    }
    let all = collect(&patch);
    assert_eq!(paths(&all), ["12345/x", "abcde/x"]);
    assert_eq!(all.problems, []);
    let stats = all.stats();
    assert_eq!((stats.files, stats.added, stats.removed), (2, 2, 2));
}

#[test]
fn a_file_that_comes_twice_is_found_at_its_last_place() {
    let gone = "diff --git a/x b/x\ndeleted file mode 120000\n--- a/x\n+++ /dev/null\n@@ -1 +0,0 @@\n-to\n";
    let new =
        "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+text\n";
    let all = collect(&format!("{gone}{new}"));
    let [before, after] = all.entries() else {
        panic!("two entries");
    };
    assert!(before.replaced && !after.replaced);
    assert_eq!(
        (before.change, after.change),
        (FileChange::Deleted, FileChange::Change)
    );
    assert_eq!(after.diff.change, FileChange::New);
}

#[test]
fn a_patch_without_git_headers_is_read_at_the_end() {
    let all = collect("--- a\n+++ a\n@@ -1 +1 @@\n-a\n+b\n--- c\n+++ c\n@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(paths(&all), ["a", "c"]);
}
