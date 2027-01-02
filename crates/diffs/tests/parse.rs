//! From Pierre's `parsePatchFiles.test.ts` and
//! `parseQuotedDiffFileName.test.ts`.
use butler_diffs::{
    Block, FileChange, FileDiff, Parsed, ProblemKind, Side, parse_patches, quoted_name,
};
use std::sync::Arc;

fn parse(text: impl AsRef<[u8]>) -> Parsed {
    parse_patches(&Arc::from(text.as_ref()))
}

/// One file, with nothing wrong in it.
fn only(text: impl AsRef<[u8]>) -> FileDiff {
    let mut parsed = parse(text);
    assert_eq!(parsed.problems, []);
    assert_eq!(parsed.commits.len(), 1);
    let mut files = std::mem::take(&mut parsed.commits[0].files);
    assert_eq!(files.len(), 1);
    files.remove(0)
}

fn kinds(parsed: &Parsed) -> Vec<ProblemKind> {
    parsed.problems.iter().map(|problem| problem.kind).collect()
}

fn lines(file: &FileDiff, side: Side) -> Vec<&str> {
    (0..file.line_count(side))
        .map(|index| std::str::from_utf8(file.line(side, index)).unwrap())
        .collect()
}

fn path(file: &FileDiff) -> &str {
    std::str::from_utf8(&file.path).unwrap()
}

fn previous(file: &FileDiff) -> Option<&str> {
    file.previous
        .as_deref()
        .map(|name| std::str::from_utf8(name).unwrap())
}

/// Counts that headers and contents must agree on.
fn verify(parsed: &Parsed) {
    for file in parsed.commits.iter().flat_map(|commit| &commit.files) {
        let (mut old, mut new, mut end) = (0, 0, 0);
        for hunk in &file.hunks {
            assert_eq!((hunk.old.index, hunk.new.index), (old, new));
            for block in file.hunk_blocks(hunk) {
                let (removed, added) = match *block {
                    Block::Context {
                        old: a,
                        new: b,
                        lines,
                    } => {
                        assert_eq!((a, b), (old, new));
                        (lines, lines)
                    }
                    Block::Change {
                        old: a,
                        removed,
                        new: b,
                        added,
                        shift,
                    } => {
                        assert_eq!((a, b), (old, new));
                        assert!(shift <= removed.abs_diff(added));
                        (removed, added)
                    }
                };
                old += removed;
                new += added;
            }
            assert_eq!(hunk.old.index + hunk.old.count, old);
            assert_eq!(hunk.new.index + hunk.new.count, new);
            assert_eq!(hunk.hidden_before, hunk.new.before().saturating_sub(end));
            end = hunk.new.after();
        }
        assert_eq!(file.line_count(Side::Old), old);
        assert_eq!(file.line_count(Side::New), new);
    }
}

#[test]
fn a_bare_line_in_a_hunk_is_passed_over_and_the_rest_kept() {
    let parsed = parse("--- a\n+++ a\n@@ -1,3 +1,3 @@\n-old\n\n+new\n keep\n");
    assert_eq!(
        kinds(&parsed),
        [ProblemKind::HunkLine, ProblemKind::LineCount]
    );
    let file = &parsed.commits[0].files[0];
    assert_eq!((file.hunks[0].old.count, file.hunks[0].new.count), (2, 2));
    assert_eq!(lines(file, Side::New), ["new", "keep"]);
    verify(&parsed);
}

#[test]
fn a_wrong_count_is_mended_by_what_the_hunk_holds() {
    let body = "-a\n+A\n c0\n c1\n-b\n+B\n";
    let parsed = parse(format!("--- f\n+++ f\n@@ -1,6 +1,6 @@\n{body}"));
    assert_eq!(kinds(&parsed), [ProblemKind::LineCount]);
    verify(&parsed);
    let file = &parsed.commits[0].files[0];
    assert_eq!((file.hunks[0].old.count, file.hunks[0].new.count), (4, 4));
    assert_eq!(lines(file, Side::New), ["A", "c0", "c1", "B"]);
    assert_eq!(lines(file, Side::Old), ["a", "c0", "c1", "b"]);
    assert!(matches!(
        file.blocks[..],
        [
            Block::Change { .. },
            Block::Context { .. },
            Block::Change { .. }
        ]
    ));
    let right = only(format!("--- f\n+++ f\n@@ -1,4 +1,4 @@\n{body}"));
    assert_eq!(right.blocks, file.blocks);
}

#[test]
fn mended_counts_keep_the_place_in_the_file() {
    for (name, header, body, new, old, wrong) in [
        (
            "additions become none",
            "-5,1 +5,1",
            "-gone\n",
            (4, 0),
            (5, 1),
            true,
        ),
        (
            "removals become none",
            "-5,1 +5,1",
            "+added\n",
            (5, 1),
            (4, 0),
            true,
        ),
        (
            "additions come from none",
            "-5,1 +4,0",
            "-old\n+new\n",
            (5, 1),
            (5, 1),
            true,
        ),
        (
            "removals come from none",
            "-4,0 +5,1",
            "-old\n+new\n",
            (5, 1),
            (5, 1),
            true,
        ),
        ("both cross", "-5,1 +4,0", "+added\n", (5, 1), (4, 0), true),
        (
            "both come from none",
            "-4,0 +4,0",
            "-old\n+new\n",
            (5, 1),
            (5, 1),
            true,
        ),
        (
            "more than said",
            "-5,1 +5,1",
            "-old\n+new\n-extra\n",
            (5, 1),
            (5, 2),
            true,
        ),
        (
            "an empty side that is right",
            "-4,0 +5,1",
            "+added\n",
            (5, 1),
            (4, 0),
            false,
        ),
    ] {
        let parsed = parse(format!("--- b\n+++ b\n@@ {header} @@\n{body}"));
        assert_eq!(parsed.problems.len(), usize::from(wrong), "{name}");
        let hunk = &parsed.commits[0].files[0].hunks[0];
        assert_eq!((hunk.new.start, hunk.new.count), new, "{name}");
        assert_eq!((hunk.old.start, hunk.old.count), old, "{name}");
        assert_eq!(hunk.hidden_before, 4, "{name}");
        verify(&parsed);
    }
}

#[test]
fn hunks_after_a_mended_one_count_from_its_true_end() {
    for first in [
        "@@ -5,1 +4,0 @@\n+new\n-old\n@@ -8 +8 @@\n",
        "@@ -1,4 +1,4 @@\n-old\n+new\n context\n-tail\n+TAIL\n@@ -6 +6 @@\n",
    ] {
        let parsed = parse(format!("--- m\n+++ m\n{first}-later old\n+later new\n"));
        assert_eq!(kinds(&parsed), [ProblemKind::LineCount]);
        assert_eq!(parsed.commits[0].files[0].hunks[1].hidden_before, 2);
        verify(&parsed);
    }
}

#[test]
fn a_mailed_patch_ends_before_gits_version() {
    let mailed = "From 1234567890abcdef1234567890abcdef12345678 Mon Sep 17 00:00:00 2001\nSubject: one\n\n---\n a | 1 +\n\ndiff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1,2 @@\n one\n+two\n-- \n2.50.0\n\n";
    let parsed = parse(format!("{mailed}{mailed}"));
    assert_eq!(parsed.problems, []);
    assert_eq!(parsed.commits.len(), 2);
    for commit in &parsed.commits {
        assert_eq!((commit.files[0].added, commit.files[0].removed), (1, 0));
        assert_eq!(
            commit.sha(format!("{mailed}{mailed}").as_bytes()),
            Some("1234567890abcdef1234567890abcdef12345678")
        );
    }
    verify(&parsed);
}

#[test]
fn text_above_the_first_file_is_kept_apart() {
    let text = "Notes that say @@ -1 +1 @@ early.\n@@ -1 +1 @@ is here.\n\n--- m.txt\n+++ m.txt\n@@ -1 +1 @@\n-old line\n+new line\n";
    let parsed = parse(text);
    assert_eq!(parsed.problems, []);
    let commit = &parsed.commits[0];
    let preamble = &text[commit.preamble.clone().unwrap()];
    assert!(preamble.starts_with("Notes") && preamble.ends_with("here.\n\n"));
    assert_eq!((commit.files.len(), path(&commit.files[0])), (1, "m.txt"));
}

#[test]
fn code_that_looks_like_headers_stays_code() {
    let file = only(
        "--- sql/test.sql\n+++ sql/test.sql\n@@ -1,5 +1,4 @@\n -- This is a test sql file\n--- This is an sql comment\n \n CREATE TABLE users (\n id BIGSERIAL PRIMARY KEY,\n",
    );
    assert_eq!(path(&file), "sql/test.sql");
    assert_eq!(lines(&file, Side::Old)[1], "-- This is an sql comment");
    assert_eq!(file.line_count(Side::New), 4);
    let file = only("--- m\n+++ m\n@@ -1 +1 @@\n--- old marker\n+++ new marker\n");
    assert_eq!(lines(&file, Side::Old), ["-- old marker"]);
    assert_eq!(lines(&file, Side::New), ["++ new marker"]);
    let parsed = parse("--- m\n+++ m\n@@ -1 +1 @@\n--- a\n+++ b\n--- fake\n+++ fake\n");
    assert_eq!(kinds(&parsed), [ProblemKind::NoHunks]);
}

#[test]
fn bytes_of_a_line_are_kept_as_they_are() {
    let file = only(b"--- a\n+++ a\n@@ -1 +1 @@\n-\xef\xbb\xbfold\r\n+\xff\xfe\tnew\n");
    assert_eq!(file.line(Side::Old, 0), b"\xef\xbb\xbfold\r");
    assert_eq!(file.line(Side::New, 0), b"\xff\xfe\tnew");
    assert_eq!(file.line(Side::New, 1), b"");
}

#[test]
fn quoted_names_end_at_their_closing_quote() {
    assert_eq!(
        quoted_name(br#""a\303\274\"b\t" rest"#),
        Some((b"a\xc3\xbc\"b\t".to_vec(), 16))
    );
    for broken in [
        &br#""never closed"#[..],
        br#""bad\q""#,
        br#""\400""#,
        br#""\38x""#,
        br"plain",
        br#""\"#,
    ] {
        assert_eq!(quoted_name(broken), None);
    }
}

#[test]
fn quotes_are_undone_before_one_prefix_is_taken_off() {
    let file = only(concat!(
        "diff --git a/fallback.ts b/fallback.ts\nsimilarity index 80%\n",
        r#"--- "a/a/\303\274ber.ts""#,
        "\n",
        r#"+++ "b/b/\303\274ber.ts""#,
        "\n@@ -1 +1 @@\n-old\n+new\n"
    ));
    assert_eq!(
        (previous(&file), path(&file)),
        (Some("a/über.ts"), "b/über.ts")
    );
    let parsed = parse(concat!(
        r#"--- "a/\303\274ber.ts""#,
        "\told timestamp\n",
        r#"+++ "b/\303\274ber.ts""#,
        "\tnew timestamp\n@@ -1 +1 @@\n-old\n+new\n--- sp ace.ts\told timestamp\n+++ sp ace.ts\tnew timestamp\n@@ -1 +1 @@\n-before\n+after\n"
    ));
    let files = &parsed.commits[0].files;
    assert_eq!(files.len(), 2);
    assert_eq!(
        (previous(&files[0]), path(&files[0]), files[0].change),
        (Some("a/über.ts"), "b/über.ts", FileChange::RenameChanged)
    );
    assert_eq!(
        (previous(&files[1]), path(&files[1]), files[1].change),
        (None, "sp ace.ts", FileChange::Change)
    );
}

#[test]
fn renames_and_copies_name_real_folders() {
    for kind in ["rename", "copy"] {
        let file = only(format!(
            "diff --git a/old.ts b/new.ts\nsimilarity index 100%\n{kind} from {}\n{kind} to {}\n",
            r#""a/\303\274ber.ts""#, r#""b/new\"name.ts""#
        ));
        assert_eq!(
            (previous(&file), path(&file), file.change),
            (Some("a/über.ts"), "b/new\"name.ts", FileChange::RenamePure)
        );
        assert!(file.is_empty());
    }
}

#[test]
fn new_and_deleted_files_have_one_name() {
    let quoted = r#"diff --git "a/\303\274ber.ts" "b/\303\274ber.ts""#;
    for (text, change) in [
        (
            r#"new file mode 100644
--- /dev/null
+++ "b/\303\274ber.ts"
@@ -0,0 +1 @@
+new
"#,
            FileChange::New,
        ),
        (
            r#"deleted file mode 100644
--- "a/\303\274ber.ts"
+++ /dev/null
@@ -1 +0,0 @@
-old
"#,
            FileChange::Deleted,
        ),
        ("old mode 100644\nnew mode 100755\n", FileChange::Change),
        (
            "new file mode 100644\nBinary files /dev/null and b/name differ\n",
            FileChange::New,
        ),
    ] {
        let file = only(format!("{quoted}\n{text}"));
        assert_eq!(
            (path(&file), previous(&file), file.change),
            ("über.ts", None, change)
        );
        assert_eq!(file.binary, text.contains("Binary"));
    }
}

#[test]
fn a_header_with_spaces_is_read_by_its_equal_halves() {
    let file = only("diff --git a/x b/y z b/x b/y z\nold mode 100644\nnew mode 100755\n");
    assert_eq!((path(&file), previous(&file)), ("x b/y z", None));
    assert_eq!(
        (file.old_mode, file.new_mode),
        (Some(0o100644), Some(0o100755))
    );
    let file = only("diff --git a/one b/two\nsimilarity index 100%\nindex 12ab..34CD 100644\n");
    assert_eq!((previous(&file), path(&file)), (Some("one"), "two"));
    assert_eq!(
        (file.old_object.as_deref(), file.new_object.as_deref()),
        (Some("12ab"), Some("34CD"))
    );
}

#[test]
fn a_name_that_cannot_be_read_is_kept_or_reported() {
    let file = only("--- \"bad\\q.ts\"\n+++ \"bad\\q.ts\"\n@@ -1 +1 @@\n-old\n+new\n");
    assert_eq!(path(&file), r#""bad\q.ts""#);
    let parsed = parse("diff --git nonsense\n");
    assert_eq!(kinds(&parsed), [ProblemKind::GitHeader]);
}

#[test]
fn headings_and_missing_line_breaks_are_kept() {
    let text = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -2,2 +2,3 @@ fn run\n keep\n-old\n\\ No newline at end of file\n+new\n+\tend\n\\ No newline at end of file\n";
    let file = only(text);
    let hunk = &file.hunks[0];
    assert_eq!(file.heading(hunk), b"fn run");
    assert!(hunk.old.no_newline && hunk.new.no_newline);
    assert_eq!((file.added, file.removed, file.last_number()), (2, 1, 4));
}

#[test]
fn nothing_is_a_patch_without_files() {
    let parsed = parse("");
    assert_eq!(parsed.problems, []);
    assert!(parsed.commits.iter().all(|commit| commit.files.is_empty()));
}
