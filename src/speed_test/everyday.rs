//! Searching a project, reading a reply while it is written, and typing in a
//! file.
use super::{Frames, Stage, resident_mb, terminal_and_code};
use crate::{chat_markdown_view, file_editor::Editor, thread_details, typography};
use butler::{
    project_file_edit::open_edit,
    project_file_views::{ContentOptions, Index, index_local, matching_files, search_text},
};
use incular::prelude::*;
use std::{
    cell::Cell,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

/// Whether `BUTLER_SPEED_ONLY` asks for this one, as it does when unset.
pub(super) fn wanted(name: &str) -> bool {
    std::env::var("BUTLER_SPEED_ONLY").map_or(true, |only| name.contains(&only))
}

/// The middle one of several runs.
pub(super) fn median(runs: usize, mut run: impl FnMut() -> Duration) -> Duration {
    let mut times: Vec<_> = (0..runs).map(|_| run()).collect();
    times.sort_unstable();
    times[runs / 2]
}

/// Code that no two files share, about 40 bytes to a line.
pub(super) fn code(seed: usize, lines: usize) -> String {
    let mut text = String::new();
    for line in 0..lines {
        let _ = match line % 8 {
            0 => writeln!(text, "/// Part {line} of file {seed}."),
            1 => writeln!(text, "pub fn part_{seed}_{line}(input: &str) -> usize {{"),
            2 => writeln!(text, "    let first = input.len() + {line};"),
            3 => writeln!(text, "    let words = format!(\"{{first}} of {seed}\");"),
            4 => writeln!(
                text,
                "    if words.contains(\"{line}\") {{ return first; }}"
            ),
            5 => writeln!(text, "    words.chars().filter(|c| *c == 'x').count()"),
            6 => writeln!(text, "}}"),
            _ => writeln!(text),
        };
    }
    text
}

/// Names of the lengths and depths that real projects have.
fn name(index: usize) -> PathBuf {
    format!(
        "packages/area-{}/src/components/group-{}/panel-{index}-view.rs",
        index / 1000,
        index / 20
    )
    .into()
}

struct Project {
    _folder: Option<tempfile::TempDir>,
    root: PathBuf,
}

/// `files` files of 300 lines, or the folder that `BUTLER_SPEED_PROJECT` names.
fn project(files: usize) -> Project {
    let folder = tempfile::tempdir().expect("folder");
    let root = dunce::canonicalize(folder.path()).expect("folder");
    for index in 0..files {
        let path = root.join(name(index));
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        let mut text = code(index, 300);
        if index + 1 == files {
            text.push_str("// the last needle\n");
        }
        fs::write(path, text).expect("file");
    }
    Project {
        _folder: Some(folder),
        root,
    }
}

fn time_searches(name: &str, root: &Path, queries: &[(&str, &str, ContentOptions)]) {
    let began = Instant::now();
    let index = index_local(root).expect("index");
    eprintln!(
        "INDEX {name}, {} files: {:.1?}",
        index.paths.len(),
        began.elapsed()
    );
    let size: u64 = index
        .paths
        .iter()
        .filter_map(|path| fs::metadata(root.join(path)).ok())
        .map(|file| file.len())
        .sum();
    for (what, query, options) in queries {
        let mut found = None;
        let time = median(5, || {
            let began = Instant::now();
            let cancel = AtomicBool::new(false);
            found = search_text(root, &index, query, *options, &cancel).ok();
            began.elapsed()
        });
        let found = found.expect("searched");
        eprintln!(
            "SEARCH {name}, {} files, {:.0} MB, {what}: {time:.1?}, {} lines{}",
            index.paths.len(),
            size as f64 / 1e6,
            found.rows.len(),
            if found.incomplete {
                ", stopped early"
            } else {
                ""
            }
        );
    }
}

#[test]
#[ignore = "prints measurements"]
fn speed_text_search() {
    let plain = ContentOptions::default();
    let regular = ContentOptions {
        regular_expression: true,
        ..plain
    };
    let queries = [
        ("words in one file", "the last needle", plain),
        ("words in no file", "nowhere to be found", plain),
        ("words in every file", "return first", plain),
        ("a pattern in no file", r"fn \w+_missing\(", regular),
    ];
    for files in [500, 5_000, 20_000] {
        let project = project(files);
        time_searches("made up", &project.root, &queries);
    }
    if let Some(root) = std::env::var_os("BUTLER_SPEED_PROJECT") {
        let root = dunce::canonicalize(root).expect("project");
        time_searches("real", &root, &queries);
    }
}

#[test]
#[ignore = "prints measurements"]
fn speed_names() {
    for files in [2_000, 25_000] {
        let index = Index {
            paths: (0..files).map(name).collect(),
            truncated: false,
        };
        for query in [
            "p",
            "panel",
            "pan19view",
            "src/components/panel-1999",
            "zzz",
        ] {
            let mut found = 0;
            let time = median(21, || {
                let began = Instant::now();
                found = matching_files(&index, query).len();
                began.elapsed()
            });
            eprintln!("NAMES {files} files, \"{query}\": {time:.1?}, {found} shown");
        }
    }
}

/// Words, lists, tables and code, as agents mix them.
fn reply(bytes: usize) -> String {
    let mut text = String::new();
    let mut part = 0;
    while text.len() < bytes {
        part += 1;
        let _ = write!(
            text,
            "## Part {part}\n\nI changed **two** files in `src/area_{part}/main.rs`, and [the guide](https://example.com/{part}) says why. The old one read the whole list again each time, which is what made it slow.\n\n1. Read the list once.\n2. Keep what was read:\n   - by name\n   - by number {part}\n\n```rust\n{}```\n\n| Step | Time |\n|---|---:|\n| before | {part} ms |\n| after | 1 ms |\n\n> Nothing else uses part {part}.\n\n",
            code(part, 16)
        );
    }
    text.truncate(text.floor_char_boundary(bytes));
    text
}

fn write_reply(before: &str, added: &str, each: usize) -> Frames {
    let source = Signal::new(before.to_owned());
    let clipboard = thread_details::ClipboardWriter::default();
    typography::register();
    let shown = source.clone();
    let app = Application::new(move |_| {
        let page = chat_markdown_view::Page {
            clipboard: &clipboard,
            files: None,
            tasks: None,
        };
        let text = chat_markdown_view::view(&shown.get(), true, &page);
        Directionality::new(
            TextDirection::Ltr,
            SingleChildScrollView::new(text).reverse(true),
        )
        .into()
    })
    .expect("window");
    let mut stage = Stage::new(app);
    stage.settle(Duration::from_millis(100));
    stage.repeat(100, |stage, step| {
        let end = added.floor_char_boundary((step + 1) * each % added.len().max(1));
        let next = format!("{before}{}", &added[..end]);
        let began = Instant::now();
        source.set(next);
        stage.frame();
        began.elapsed()
    })
}

#[test]
#[ignore = "prints measurements"]
fn speed_replies() {
    let added = reply(8_000);
    for size in [2_000, 20_000, 100_000] {
        if !wanted(&format!("mixed {size}")) {
            continue;
        }
        let before = resident_mb();
        let frames = write_reply(&reply(size), &format!("\n\n{added}"), 40);
        eprintln!(
            "REPLY {} KB, mixed, 40 more letters: {frames}, memory +{:.0} MB",
            size / 1000,
            resident_mb() - before
        );
    }
    for lines in [100, 1_000, 2_500] {
        if !wanted(&format!("code {lines}")) {
            continue;
        }
        let open = format!("Here is the file:\n\n```rust\n{}", code(1, lines));
        let frames = write_reply(&open, &code(2, 200), 40);
        eprintln!("REPLY one block of {lines} lines of code, 40 more letters: {frames}");
    }
}

fn type_in_file(name: &str, text: &str, wrap: bool) {
    let folder = tempfile::tempdir().expect("folder");
    let root = dunce::canonicalize(folder.path()).expect("folder");
    fs::write(root.join(name), text).expect("file");
    let began = Instant::now();
    let editor = Editor::new(open_edit(&root, Path::new(name)).expect("opened"));
    let (shown, title) = (editor.clone(), name.to_owned());
    let scroll = ScrollController::new();
    let placed = Rc::new(Cell::new(false));
    let lines = text.lines().count();
    typography::register();
    let app = Application::new(move |cx| {
        shown.poll(cx);
        let view = shown.view(
            &title,
            scroll.clone(),
            Some(lines / 2),
            false,
            wrap,
            placed.clone(),
        );
        Directionality::new(TextDirection::Ltr, view).into()
    })
    .expect("window");
    let mut stage = Stage::new(app);
    let first = stage.frame();
    let opened = began.elapsed();
    stage.settle(Duration::from_millis(3000));
    editor.focus_open_content(Some(lines / 2));
    stage.settle(Duration::from_millis(100));
    let typed = stage.repeat(40, |stage, _| {
        stage.act(|sim| sim.type_text("x").expect("typed"))
    });
    assert!(editor.draft_text().len() > text.len(), "nothing was typed");
    let moved = stage.repeat(20, |stage, _| {
        stage.act(|sim| sim.press(Code::ArrowDown).expect("pressed"))
    });
    eprintln!(
        "EDITOR {lines} lines, {:.0} KB, {name}, {}: open {opened:.1?} (first frame {first:.1?}), one letter {typed}; one line down {moved}",
        text.len() as f64 / 1e3,
        if wrap { "wrapped" } else { "not wrapped" },
    );
}

#[test]
#[ignore = "prints measurements"]
fn speed_editor() {
    if std::env::var_os("BUTLER_SPEED_CODE").is_some() {
        for (path, text) in terminal_and_code::files() {
            let name = path.file_name().expect("name").to_string_lossy();
            type_in_file(&name, &text, true);
        }
        return;
    }
    for (name, lines) in [
        ("code.rs", 500),
        ("code.rs", 2_500),
        ("code.rs", 6_500),
        ("words.txt", 25_000),
    ] {
        for wrap in [true, false] {
            if !wanted(&format!("{name} {lines} {wrap}")) {
                continue;
            }
            type_in_file(name, &code(1, lines), wrap);
        }
    }
}
