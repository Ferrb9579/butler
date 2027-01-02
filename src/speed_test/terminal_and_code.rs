//! What a terminal prints, and the colors of code.
use super::{Stage, everyday};
use crate::{
    code_colors::{Language, Living},
    review_file::{Inks, Parsed},
    typography,
};
use butler::{
    terminal_grid::TerminalGrid,
    terminal_worker::{Feed, Line, LineInput, PtySize, RejectedInput, TerminalWorker},
};
use butler_terminal::view::{Geometry, Theme, viewport};
use incular::prelude::*;
use std::{
    cell::RefCell,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

const ROWS: u16 = 50;
const COLS: u16 = 160;
const PIECES: usize = 32;

struct Unheard;

impl Line for Unheard {
    fn send(&self, _: LineInput) -> Result<(), RejectedInput> {
        Ok(())
    }
}

fn size() -> PtySize {
    PtySize {
        rows: ROWS,
        cols: COLS,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// About so many bytes of what programs print.
fn output(what: &str, bytes: usize) -> String {
    let mut text = String::with_capacity(bytes + 200);
    let mut line = 0;
    while text.len() < bytes {
        line += 1;
        let _ = match what {
            "plain lines" => writeln!(
                text,
                "{line:>8} the quick brown fox jumps over the lazy dog, and then once more\r"
            ),
            "a colorful build" => writeln!(
                text,
                "\x1b[1m\x1b[32m   Compiling\x1b[0m part-{line} v1.{}.0 (\x1b[36m/work/crates/part-{line}\x1b[0m) \x1b[38;5;208mwarning\x1b[0m: \x1b[1munused variable\x1b[0m \x1b[38;2;90;90;220m`x{line}`\x1b[0m\r",
                line % 60
            ),
            "wide letters" => writeln!(text, "{line:>8} 端末の出力を速く読む 🚀 é ü — “ok”\r"),
            // A program like top, which draws the same screen again.
            _ => writeln!(
                text,
                "\x1b[{};{}H\x1b[7m{line:>6}\x1b[27m \x1b[33m{:>5.1}\x1b[39m name-{line}\x1b[K\r",
                line % usize::from(ROWS) + 1,
                line % 7 * 20 + 1,
                line as f64 % 100.0
            ),
        };
    }
    text
}

fn fill(feed: &Feed, text: &str) {
    for piece in text.as_bytes().chunks(4096) {
        assert!(feed.output(piece.to_vec()));
    }
}

#[test]
#[ignore = "prints measurements"]
fn speed_terminal() {
    const BYTES: usize = 20_000_000;
    for what in [
        "plain lines",
        "a colorful build",
        "wide letters",
        "a full screen",
    ] {
        if !everyday::wanted(what) {
            continue;
        }
        let text = output(what, BYTES);
        let time = everyday::median(5, || {
            let (worker, feed) = TerminalWorker::elsewhere(size(), Box::new(Unheard));
            fill(&feed, &text);
            let mut grid = TerminalGrid::new(ROWS, COLS).expect("grid");
            let began = Instant::now();
            while worker.drain(&mut grid, PIECES) > 0 {}
            began.elapsed()
        });
        eprintln!("TERMINAL 20 MB, {what}: {time:.1?}");

        // The same text again and again, 128 KB before each frame.
        let grid = Rc::new(RefCell::new(TerminalGrid::new(ROWS, COLS).expect("grid")));
        let count = Signal::new(0_usize);
        let (shown, seen) = (grid.clone(), count.clone());
        typography::register();
        let app = Application::new(move |_| {
            seen.get();
            let geometry = Geometry::measure(8.0);
            let theme = Theme::default_for(true);
            let screen = shown.borrow();
            let view = viewport(screen.screen(), geometry, theme, true, true, 600.0);
            Directionality::new(TextDirection::Ltr, view).into()
        })
        .expect("window");
        let mut stage = Stage::new(app);
        let chunks: Vec<_> = text.as_bytes().chunks(128 * 1024).take(40).collect();
        let (mut reading, mut drawing) = (Vec::new(), Vec::new());
        for chunk in chunks {
            let began = Instant::now();
            grid.borrow_mut().push(chunk);
            reading.push(began.elapsed());
            count.update(|count| *count += 1);
            drawing.push(stage.frame());
        }
        reading.sort_unstable();
        drawing.sort_unstable();
        eprintln!(
            "TERMINAL frame after 128 KB, {what}: {:.1?} to read, {:.1?} to lay out and paint",
            reading[20], drawing[20]
        );
    }
}

/// A real shell that prints a file of 20 MB.
#[cfg(unix)]
#[test]
#[ignore = "prints measurements"]
fn speed_shell() {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join("output");
    fs::write(&file, output("a colorful build", 20_000_000)).expect("file");
    let time = everyday::median(3, || {
        let mut command = butler::terminal_worker::interactive_shell_command();
        *command.get_argv_mut() = vec!["cat".into(), file.clone().into()];
        let worker = TerminalWorker::start(command, size()).expect("started");
        let mut grid = TerminalGrid::new(ROWS, COLS).expect("grid");
        let began = Instant::now();
        while !worker.output_closed() {
            if worker.drain(&mut grid, PIECES) == 0 {
                std::thread::yield_now();
            }
        }
        began.elapsed()
    });
    eprintln!("SHELL cat of 20 MB, colorful: {time:.1?}");
}

/// The files that `BUTLER_SPEED_CODE` names, between colons, or made-up code.
pub(super) fn files() -> Vec<(PathBuf, String)> {
    match std::env::var("BUTLER_SPEED_CODE") {
        Ok(names) => std::env::split_paths(&names)
            .map(|path| {
                let text = fs::read_to_string(&path).expect("file");
                (path, text)
            })
            .collect(),
        Err(_) => [500, 2_500, 6_500]
            .map(|lines| ("made-up.rs".into(), everyday::code(1, lines)))
            .into(),
    }
}

/// Every eighth line changed, with three lines around each change.
fn change(name: &str, text: &str) -> String {
    let lines: Vec<_> = text.lines().collect();
    let mut patch = format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n");
    for (at, part) in lines.chunks_exact(20).enumerate() {
        let first = at * 20 + 1;
        let _ = writeln!(patch, "@@ -{first},7 +{first},7 @@");
        for (row, line) in part[..7].iter().enumerate() {
            let _ = match row {
                3 => writeln!(patch, "-{line}\n+{line} "),
                _ => writeln!(patch, " {line}"),
            };
        }
    }
    patch
}

#[test]
#[ignore = "prints measurements"]
fn speed_colors() {
    for (path, text) in files() {
        let name = path.file_name().expect("name").to_string_lossy();
        let Some(language) = Language::of_file(&path) else {
            eprintln!("COLORS {name}: no colors");
            continue;
        };
        // The first reading also loads the grammar, as it does for a person.
        let began = Instant::now();
        Living::new(language).read("x");
        let first = began.elapsed();
        let whole = everyday::median(5, || {
            let began = Instant::now();
            Living::new(language).read(&text);
            began.elapsed()
        });
        let mut living = Living::new(language);
        living.read(&text);
        let mut edited = text.clone();
        let middle = text.len() / 2;
        let middle = middle + text[middle..].find('\n').expect("a line");
        let mut times: Vec<Duration> = (0..40)
            .map(|_| {
                edited.insert(middle, 'x');
                let began = Instant::now();
                living.read(&edited);
                began.elapsed()
            })
            .collect();
        times.sort_unstable();
        let patch = change(&name, &text);
        let parsed = Parsed::read(patch.clone().into_bytes()).expect("patch");
        let diff = everyday::median(5, || {
            let began = Instant::now();
            let inks = Inks::of(
                &parsed.diff,
                Path::new(&*name).as_os_str().as_encoded_bytes(),
            );
            assert!(inks.is_some());
            began.elapsed()
        });
        eprintln!(
            "COLORS {name}, {} lines, {:.0} KB: loading {first:.1?}, whole file {whole:.1?}, one letter {:.2?} (worst {:.1?}), a change of {} KB {diff:.1?}",
            text.lines().count(),
            text.len() as f64 / 1e3,
            times[20],
            times[39],
            patch.len() / 1000,
        );
    }
}
