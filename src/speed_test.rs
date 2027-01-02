//! How long large reviews and file trees take to appear and to scroll.
//!
//! Nothing here fails: the numbers are read by a person. Run it with
//! `cargo test --release -p butler -- --ignored --nocapture speed_`.
use crate::{diff_file_tree, diff_panel, preferences, thread_details, typography};
use butler::{
    diff_metadata::ChangeType,
    profile::Profile,
    review_index::{Attribute, FileComparison, FileVersion, ReviewAttributes, WorktreeSummary},
    settings::DiffFiles,
    threads::{Conversation, Workspace},
    workspace_branch::{WorkingFileRow, WorkingReview},
};
use incular::{
    prelude::*,
    runtime::{Application, Simulation},
};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

mod everyday;
mod terminal_and_code;

fn window_size() -> Size {
    // What a simulated window has, so that nothing is laid out twice.
    Size::new(800.0, 600.0)
}

/// What a person does to the window.
type Act = Box<dyn FnOnce(&Simulation) + Send>;

/// One window driven by hand, so that each frame can be timed.
struct Stage {
    app: Application,
    acts: mpsc::Sender<Act>,
    done: mpsc::Receiver<()>,
}

impl Stage {
    fn new(app: Application) -> Self {
        let sim = app.simulation();
        let (acts, asked) = mpsc::channel::<Act>();
        let (finished, done) = mpsc::channel();
        std::thread::spawn(move || {
            for act in asked {
                act(&sim);
                if finished.send(()).is_err() {
                    return;
                }
            }
        });
        Self { app, acts, done }
    }

    /// The time the window takes to answer, and to draw what came of it.
    fn act(&mut self, act: impl FnOnce(&Simulation) + Send + 'static) -> Duration {
        self.acts.send(Box::new(act)).expect("worker");
        let began = Instant::now();
        while self.done.try_recv().is_err() {
            self.app.process_simulation_requests();
            std::thread::yield_now();
            assert!(began.elapsed() < Duration::from_secs(60));
        }
        let handled = began.elapsed();
        handled + self.frame()
    }

    fn frame(&mut self) -> Duration {
        let began = Instant::now();
        self.app.process_runtime_work_at(began);
        let window = self.app.primary_window();
        self.app
            .run_window_frame_at(window, Constraints::tight(window_size()), began)
            .expect("frame");
        began.elapsed()
    }

    fn shows(&mut self, wanted: &'static str) -> bool {
        let (send, receive) = mpsc::channel();
        self.app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids: Vec<_> = tree.roots().to_vec();
            let mut seen = false;
            while let Some(id) = ids.pop() {
                if let Some(node) = tree.node(id) {
                    seen |= [&node.label, &node.value]
                        .into_iter()
                        .flatten()
                        .any(|text| text.contains(wanted));
                    ids.extend(node.children.iter().copied());
                }
            }
            let _ = send.send(seen);
        });
        self.app.process_runtime_work();
        receive.try_recv().unwrap_or(false)
    }

    /// The time until `wanted` is on screen, less the time spent looking.
    fn until(&mut self, wanted: &'static str, limit: Duration) -> Option<Duration> {
        let began = Instant::now();
        let mut looking = Duration::ZERO;
        while began.elapsed() < limit {
            self.frame();
            let look = Instant::now();
            let seen = self.shows(wanted);
            looking += look.elapsed();
            if seen {
                return Some(began.elapsed() - looking);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    }

    fn settle(&mut self, time: Duration) {
        let began = Instant::now();
        while began.elapsed() < time {
            self.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn scroll(&mut self, by: f32, steps: usize) -> Frames {
        self.act(|sim| {
            sim.mouse()
                .move_to(Offset::new(300.0, 400.0))
                .expect("pointer");
        });
        self.repeat(steps, |stage, _| {
            stage.act(move |sim| sim.scroll(Offset::new(0.0, by)).expect("scroll"))
        })
    }

    /// Does the same again and again, for as long as a person would wait.
    fn repeat(
        &mut self,
        steps: usize,
        mut step: impl FnMut(&mut Self, usize) -> Duration,
    ) -> Frames {
        let mut times = Vec::with_capacity(steps);
        for index in 0..steps {
            times.push(step(self, index));
            if times.iter().sum::<Duration>() > Duration::from_secs(20) {
                break;
            }
        }
        times.sort_unstable();
        Frames(times)
    }
}

struct Frames(Vec<Duration>);

impl std::fmt::Display for Frames {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let at = |part: f64| self.0[((self.0.len() - 1) as f64 * part) as usize];
        write!(
            out,
            "median {:.1?}, 95th {:.1?}, worst {:.1?} over {} steps",
            at(0.5),
            at(0.95),
            at(1.0),
            self.0.len()
        )
    }
}

#[cfg(target_os = "linux")]
fn resident_mb() -> f64 {
    let pages = procfs::process::Process::myself()
        .and_then(|me| me.statm())
        .map_or(0, |memory| memory.resident);
    pages as f64 * 4096.0 / 1e6
}
#[cfg(not(target_os = "linux"))]
fn resident_mb() -> f64 {
    0.0
}

fn show(value: Option<Duration>) -> String {
    value.map_or("not shown".into(), |time| format!("{time:.1?}"))
}

/// A patch whose every hunk has three lines around one changed line.
fn patch(name: &str, hunks: usize) -> Vec<u8> {
    use std::fmt::Write;
    let mut text = format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n");
    for hunk in 0..hunks {
        let at = hunk * 20 + 1;
        let _ = write!(
            text,
            "@@ -{at},7 +{at},7 @@ fn part_{hunk}()\n     let first = call({hunk});\n     let second = first + {hunk};\n     if second > 10 {{\n-        report(\"old words {hunk}\", second);\n+        report(\"new words {hunk}\", first + second);\n     }}\n     finish(first);\n     // the end of part {hunk}\n"
        );
    }
    text.into_bytes()
}

fn review_stage(files: usize, hunks: usize, tree: bool) -> Stage {
    let root = std::env::temp_dir().join("butler-speed");
    let thread = uuid::Uuid::new_v4();
    let profile = None::<Profile>;
    let preferences = preferences::Preferences::new(profile.clone());
    preferences.update(|settings| settings.diff_files = DiffFiles::Expanded);
    let rows: Vec<_> = (0..files)
        .map(|index| WorkingFileRow {
            untracked: false,
            path: format!(
                "src/area_{}/part_{}/file_{index}.rs",
                index / 100,
                index / 10
            )
            .into_bytes(),
            previous_path: None,
            summary: WorktreeSummary::Text {
                added: hunks as u32 as _,
                removed: hunks as u32 as _,
            },
            change: ChangeType::Change,
        })
        .collect();
    let pane = diff_panel::Pane::new(
        profile,
        preferences,
        thread_details::ClipboardWriter::default(),
    )
    .with_test_services(diff_panel::ReviewServices {
        worktree: Arc::new(move |_, _, _, _| {
            Some(WorkingReview {
                head: "head".into(),
                baseline: "base".into(),
                omitted: 0,
                files: rows.clone(),
            })
        }),
        working_patch: Arc::new(move |_, _, _, path, _, _| {
            Some(patch(std::str::from_utf8(path).ok()?, hunks))
        }),
        comparison_refs: Arc::new(|_| None),
        ..Default::default()
    });
    if tree {
        pane.show_file_tree();
    }
    pane.open(thread, root.clone());
    let conversation = Conversation {
        id: thread,
        workspace: Workspace::Local(root.clone()),
        prompt: "Speed".into(),
        reply: String::new(),
        follow_ups: Vec::new(),
        worktree: None,
    };
    typography::register();
    let app = Application::new(move |cx| {
        let review = pane
            .widget(
                cx,
                Some(&conversation),
                Some(&root),
                800.0,
                0,
                Rc::new(|_| {}),
                None,
            )
            .expect("review");
        Directionality::new(TextDirection::Ltr, review).into()
    })
    .expect("window");
    Stage::new(app)
}

#[test]
#[ignore = "prints measurements"]
fn speed_reviews() {
    let only = std::env::var("BUTLER_SPEED_ONLY").unwrap_or_default();
    for (name, files, hunks) in [
        ("200 files, 1,600 lines open", 200, 1),
        ("2,000 files, 64,000 lines open", 2_000, 4),
        ("1 file of 2,400 lines", 1, 300),
        ("1 file of 100,000 lines", 1, 12_500),
    ] {
        if !name.contains(&only) {
            continue;
        }
        let before = resident_mb();
        let mut stage = review_stage(files, hunks, false);
        let first = stage.until("report(", Duration::from_secs(25));
        stage.settle(Duration::from_millis(1500));
        let frames = stage.scroll(240.0, 120);
        eprintln!(
            "REVIEW {name}: first lines {}, scrolling {frames}, memory +{:.0} MB",
            show(first),
            resident_mb() - before
        );
    }
}

fn kernel_paths(limit: usize) -> Vec<Vec<u8>> {
    // Pierre's own list of Linux's files, or a made-up one of that shape.
    let listed = std::env::var_os("BUTLER_SPEED_PATHS")
        .map(PathBuf::from)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok());
    let paths = listed.unwrap_or_else(|| {
        (0..90_000)
            .map(|index| format!("dir{}/sub{}/file{index}.c", index / 3000, index / 30))
            .collect()
    });
    paths
        .into_iter()
        .take(limit)
        .map(String::into_bytes)
        .collect()
}

#[test]
#[ignore = "prints measurements"]
fn speed_change_trees() {
    for count in [2_000, 10_000, 90_000] {
        let entries: Rc<[_]> = kernel_paths(count)
            .into_iter()
            .map(|path| diff_file_tree::Entry {
                path,
                change: Some(ChangeType::Change),
            })
            .collect();
        let before = resident_mb();
        let panel = diff_file_tree::TreePanel::new(true);
        typography::register();
        let app = Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                panel.view(&entries, 400.0, Rc::new(|_| {})),
            )
            .into()
        })
        .expect("window");
        let mut stage = Stage::new(app);
        let first = stage.until("diff folder", Duration::from_secs(60));
        let frames = stage.scroll(240.0, 120);
        eprintln!(
            "TREE {count} files: first rows {}, scrolling {frames}, memory +{:.0} MB",
            show(first),
            resident_mb() - before
        );
    }
}

#[test]
#[ignore = "prints measurements"]
fn speed_edits() {
    for lines in [1_000usize, 5_000, 50_000] {
        let old: String = (0..lines).map(|n| format!("line {n}\n")).collect();
        for (name, every) in [("one line in 100 changed", 100), ("every line changed", 1)] {
            let new: String = (0..lines)
                .map(|n| match n % every == every / 2 {
                    true => format!("changed {n}\n"),
                    false => format!("line {n}\n"),
                })
                .collect();
            let began = Instant::now();
            let version = |text: &str| {
                Some(FileVersion {
                    bytes: text.as_bytes().to_vec(),
                    executable: false,
                })
            };
            let compared = FileComparison {
                committed: version(&old),
                working: version(&new),
                attributes: ReviewAttributes {
                    filter: Attribute::Unspecified,
                    text: Attribute::Unspecified,
                    eol: Attribute::Unspecified,
                    encoding: Attribute::Unspecified,
                    diff: Attribute::Unspecified,
                },
            };
            let made = butler::review_worktree_patch::working_patch(&compared).is_ok();
            eprintln!(
                "EDITS {lines} lines, {name}: {:.1?}, {}",
                began.elapsed(),
                if made { "shown" } else { "refused" }
            );
        }
    }
}

/// One text in place of GitHub's answer.
struct Canned(Vec<u8>);

impl butler::diff_fetch::Source for Canned {
    fn open(
        &self,
        _: &butler_diffs::hub::Target,
    ) -> Result<Box<dyn std::io::Read + Send>, butler::diff_fetch::FetchError> {
        Ok(Box::new(std::io::Cursor::new(self.0.clone())))
    }
}

#[test]
#[ignore = "prints measurements"]
fn speed_hub() {
    for (files, hunks) in [(200, 4), (3_000, 25), (20_000, 4)] {
        let text: Vec<u8> = (0..files)
            .flat_map(|index| patch(&format!("src/area_{}/file_{index}.rs", index / 50), hunks))
            .collect();
        let size = text.len() as f64 / 1e6;
        let before = resident_mb();
        let page = crate::diffs_page::DiffsPage::new(
            Arc::new(Canned(text)),
            preferences::Preferences::new(None),
            thread_details::ClipboardWriter::default(),
        );
        typography::register();
        let shown = page.clone();
        let app = Application::new(move |cx| {
            Directionality::new(TextDirection::Ltr, shown.view(cx, 16.0)).into()
        })
        .expect("window");
        let mut stage = Stage::new(app);
        stage.settle(Duration::from_millis(50));
        page.open("o/r#1");
        let first = stage.until("report(", Duration::from_secs(25));
        let wanted: &'static str = format!("{files} files").leak();
        let all = stage.until(wanted, Duration::from_secs(25));
        stage.settle(Duration::from_millis(1500));
        let frames = stage.scroll(240.0, 120);
        eprintln!(
            "HUB {files} files, {} lines, {size:.1} MB: first lines {}, all {} later, scrolling {frames}, memory +{:.0} MB",
            files * hunks * 8,
            show(first),
            show(all),
            resident_mb() - before
        );
    }
}
