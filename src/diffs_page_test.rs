use super::{DiffsPage, path_of};
use crate::{preferences::Preferences, thread_details::ClipboardWriter, typography};
use butler::diff_fetch::{FetchError, Source};
use butler_diffs::hub::Target;
use incular::{prelude::*, runtime::Application, testing::Simulation};
use std::{
    io::{self, Read},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

/// Gives out what the test sends, and ends when the sender is dropped.
struct Wire(mpsc::Receiver<io::Result<Vec<u8>>>, io::Cursor<Vec<u8>>);

impl Read for Wire {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            let length = self.1.read(into)?;
            if length > 0 {
                return Ok(length);
            }
            match self.0.recv() {
                Ok(piece) => self.1 = io::Cursor::new(piece?),
                Err(_) => return Ok(0),
            }
        }
    }
}

type Feed = mpsc::Sender<io::Result<Vec<u8>>>;

/// Stands in for GitHub: each link asked for waits for the test's answer.
#[derive(Default)]
struct Desk(Mutex<Vec<(Target, Result<Feed, ()>)>>, bool);

impl Source for Desk {
    fn open(&self, target: &Target) -> Result<Box<dyn Read + Send>, FetchError> {
        let mut asked = self.0.lock().unwrap();
        if self.1 && asked.is_empty() {
            asked.push((target.clone(), Err(())));
            return Err(FetchError::NotFound);
        }
        let (feed, pieces) = mpsc::channel();
        asked.push((target.clone(), Ok(feed)));
        Ok(Box::new(Wire(pieces, io::Cursor::default())))
    }
}

struct Window {
    app: Application,
    page: DiffsPage,
    desk: Arc<Desk>,
}

impl Window {
    fn new(desk: Desk) -> Self {
        let desk = Arc::new(desk);
        let page = DiffsPage::new(
            desk.clone(),
            Preferences::new(None),
            ClipboardWriter::default(),
        );
        typography::register();
        let shown = page.clone();
        let app = Application::new(move |cx| {
            Directionality::new(TextDirection::Ltr, shown.view(cx, 16.0)).into()
        })
        .unwrap();
        Self { app, page, desk }
    }

    fn labels(&mut self) -> Vec<String> {
        let window = self.app.primary_window();
        self.app.process_runtime_work();
        let size = Constraints::tight(Size::new(800.0, 600.0));
        self.app
            .run_window_frame_at(window, size, Instant::now())
            .unwrap();
        let (send, receive) = mpsc::channel();
        self.app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            let mut labels = Vec::new();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                labels.extend(node.label.clone());
                ids.extend(node.children.iter().rev().copied());
            }
            send.send(labels).unwrap();
        });
        self.app.process_runtime_work();
        receive.try_recv().unwrap()
    }

    #[track_caller]
    fn wait(&mut self, wanted: &str) -> Vec<String> {
        let began = Instant::now();
        loop {
            let labels = self.labels();
            if labels.iter().any(|label| label.contains(wanted)) {
                return labels;
            }
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "no {wanted}: {labels:#?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn act(&mut self, action: impl FnOnce(Simulation) + Send + 'static) {
        let sim = self.app.simulation();
        let worker = std::thread::spawn(move || action(sim));
        while !worker.is_finished() {
            self.app.process_simulation_requests();
            std::thread::yield_now();
        }
        worker.join().unwrap();
    }

    /// Wait until so many links were asked for.
    #[track_caller]
    fn asked(&self, count: usize) {
        let began = Instant::now();
        while self.desk.0.lock().unwrap().len() < count {
            assert!(began.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn send(&self, text: &str) {
        self.asked(1);
        let asked = self.desk.0.lock().unwrap();
        let feed = asked.last().unwrap().1.as_ref().unwrap();
        feed.send(Ok(text.as_bytes().to_vec())).unwrap();
    }

    /// GitHub has nothing more to send.
    fn end(&self) {
        self.desk.0.lock().unwrap().last_mut().unwrap().1 = Err(());
    }
}

fn file(path: &str, new: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n\
         @@ -9,3 +9,3 @@ fn main()\n before\n-old words\n+{new}\n after\n"
    )
}

fn has(labels: &[String], text: &str) -> bool {
    labels.iter().any(|label| label.contains(text))
}

#[test]
fn files_show_while_the_rest_of_the_diff_still_comes() {
    let mut window = Window::new(Desk::default());
    let labels = window.wait("Read any diff on GitHub");
    assert!(!has(&labels, "Open on GitHub"));
    window.act(|sim| {
        sim.focus("Link to a diff").unwrap();
        sim.type_text("https://example.com/a/b/pull/1").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait("Only links to GitHub");
    window.page.open("o/r#12");
    window.wait("Fetching diff");
    window.send(&file("src/one.rs", "first words"));
    window.send(&file("src/two.rs", "second words"));
    // The second file may still go on, so only the first is there.
    let labels = window.wait("first words");
    assert!(has(&labels, "o/r #12"), "{labels:#?}");
    assert!(has(&labels, "Loading more"));
    assert!(has(&labels, "8 unmodified lines"));
    assert!(!has(&labels, "second words"));
    window.end();
    let labels = window.wait("second words");
    assert!(has(&labels, "2 files"), "{labels:#?}");
    assert!(!has(&labels, "Loading more"));
    assert!(has(&labels, "Open on GitHub"));
}

#[test]
fn a_new_link_takes_the_place_of_one_that_still_loads() {
    let mut window = Window::new(Desk::default());
    window.labels();
    window.page.open("o/r#1");
    window.wait("Fetching diff");
    window.send(&file("old.rs", "old page"));
    window.send(&file("old2.rs", "old page"));
    window.wait("old page");
    window
        .page
        .open("https://github.com/o/r/commit/83fea5e63ef8751d");
    let labels = window.wait("Fetching diff");
    assert!(!has(&labels, "old page"));
    window.asked(2);
    window.send(&file("new.rs", "new page"));
    window.end();
    let labels = window.wait("new page");
    assert!(has(&labels, "o/r@83fea5e") && !has(&labels, "old page"));
}

#[test]
fn a_diff_that_fails_or_breaks_off_can_be_loaded_again() {
    let mut window = Window::new(Desk(Mutex::default(), true));
    window.labels();
    window.page.open("o/r#1");
    window.wait("Couldn't load the diff");
    window.act(|sim| sim.click("Try again").unwrap());
    window.wait("Fetching diff");
    window.asked(2);
    window.send(&file("a.rs", "one"));
    window.send(&file("b.rs", "two"));
    window.wait("Loading more");
    {
        let asked = window.desk.0.lock().unwrap();
        let feed = asked[1].1.as_ref().unwrap();
        feed.send(Err(io::Error::other("the line went dead")))
            .unwrap();
    }
    // What came stays.
    let labels = window.wait("the line went dead");
    assert!(has(&labels, "Load again") && has(&labels, "1 file"));
}

#[test]
fn the_tree_narrows_to_a_name_or_a_kind_and_files_fold() {
    let mut window = Window::new(Desk::default());
    window.labels();
    window.page.open("o/r/compare/v1...v2");
    window.wait("Fetching diff");
    window.send(&file("src/apple.rs", "red"));
    window.send(&file("docs/pear.md", "green"));
    window.send(
        "diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n\
         @@ -0,0 +1 @@\n+fresh\n",
    );
    window.end();
    let labels = window.wait("fresh");
    let rows = |labels: &[String], name: &str| labels.iter().filter(|l| l.ends_with(name)).count();
    let both = rows(&labels, "pear.md");
    assert!(has(&labels, "Show only added files (1)"), "{labels:#?}");
    window.act(|sim| sim.click("Show only added files (1)").unwrap());
    let labels = window.labels();
    assert!(rows(&labels, "pear.md") < both, "{labels:#?}");
    window.act(|sim| sim.click("Show only added files (1)").unwrap());
    window.act(|sim| {
        sim.focus("Search files").unwrap();
        sim.type_text("nothing like it").unwrap();
    });
    window.wait("No files match");
    window.act(|sim| sim.click("Collapse all files").unwrap());
    let labels = window.wait("Expand all files");
    assert!(!has(&labels, "fresh") && has(&labels, "Expand src/apple.rs"));
}

#[test]
fn a_file_that_comes_twice_keeps_both_places() {
    let mut window = Window::new(Desk::default());
    window.labels();
    window.page.open("o/r#1");
    window.wait("Fetching diff");
    window.send(&file("same.rs", "first time"));
    window.send(&file("same.rs", "second time"));
    window.end();
    let labels = window.wait("second time");
    assert!(has(&labels, "first time"));
    assert_eq!(path_of(b"same.rs\x000"), b"same.rs");
}

#[test]
fn find_goes_through_every_file() {
    let mut window = Window::new(Desk::default());
    window.labels();
    window.page.open("o/r#1");
    window.wait("Fetching diff");
    for at in 0..200 {
        window.send(&file(&format!("file{at}.rs"), &format!("needle {at}.")));
    }
    window.end();
    window.wait("200 files");
    assert!(window.page.find_shortcut(Code::KeyF, false));
    window.labels();
    window.act(|sim| {
        sim.focus("Search diff").unwrap();
        sim.type_text("needle").unwrap();
    });
    window.wait("1 of 200");
    assert!(window.page.find_shortcut(Code::KeyG, true));
    window.wait("200 of 200");
    // The list went to the match in the last file.
    window.wait("needle 199.");
}
