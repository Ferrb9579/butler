//! What an app can do in a server's project: files, Git and terminals.
#![cfg(unix)]

use butler_agent::program::Programs;
use butler_protocol::{
    Address, FaultKind, Overview, ProjectId, Request, TerminalId, TerminalPlace, TerminalSize,
    ThreadId,
    client::{Connection, News, Status, pair},
};
use butler_server::{Hub, Store, router, store::now};
use butler_workspace::{
    calls,
    git_action_state::Action,
    git_actions::{Request as GitRequest, Style},
    project_file_views::ContentOptions,
    remote::{Ask, Fault, ask_host},
    terminal_grid::TerminalGrid,
    terminal_worker::{SessionStatus, TerminalWorker},
    workspace_branch::WorkingScope,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::runtime::Runtime;

const SIZE: TerminalSize = TerminalSize { rows: 24, cols: 80 };

/// The server works on its own threads, and the test is the app that waits.
struct Server {
    _folder: TempDir,
    root: PathBuf,
    hub: Arc<Hub>,
    address: Address,
    project: ProjectId,
    runtime: Runtime,
}

fn git(root: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

impl Server {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap().join("shop");
        let programs = folder.path().join("programs");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(&programs).unwrap();
        std::os::unix::fs::symlink(which::which("git").unwrap(), programs.join("git")).unwrap();
        fs::write(folder.path().join("secret.txt"), "not yours").unwrap();
        fs::write(root.join("README.md"), "# Shop\n").unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        for (name, value) in [
            ("user.name", "Fixture"),
            ("user.email", "fixture@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            git(&root, &["config", name, value]);
        }
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "First"]);
        let runtime = Runtime::new().unwrap();
        let data = folder.path().join("data");
        let store = Store::open(&data).unwrap();
        let project = store.add_project(&root, None).unwrap().id;
        let (hub, address) = runtime.block_on(async {
            let hub = Hub::start(store, Programs::only_in(&programs), &data).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
            let app = router(hub.clone(), "Test server");
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            (hub, address.parse().unwrap())
        });
        Self {
            _folder: folder,
            root,
            hub,
            address,
            project,
            runtime,
        }
    }

    fn app(&self, name: &str) -> App {
        let code = self.hub.store().new_code(now()).unwrap();
        self.runtime.block_on(async {
            let token = pair(&self.address, &code, name).await.unwrap().token;
            let (send, news) = async_channel::unbounded();
            let connection = Connection::keep(self.address.clone(), token.unwrap(), (), send);
            let connected = |news| matches!(news, News::Status(Status::Connected));
            while !connected(news.recv().await.unwrap().1) {}
            App {
                connection,
                news,
                project: self.project,
            }
        })
    }
}

struct App {
    connection: Connection,
    news: async_channel::Receiver<((), News)>,
    project: ProjectId,
}

impl App {
    fn ask<A: Ask>(&self, call: A) -> Result<A::Answer, Fault> {
        ask_host(&self.connection.project(self.project), call, &|_| ())
    }

    fn overview(&self, wanted: impl Fn(&Overview) -> bool) -> Overview {
        loop {
            if let News::Overview(overview) = self.news.recv_blocking().unwrap().1
                && wanted(&overview)
            {
                return overview;
            }
        }
    }

    fn terminal(&self) -> (TerminalId, Screen) {
        let terminal = TerminalId::new();
        let project = self.connection.project(self.project);
        let worker = project
            .open_terminal(terminal, ThreadId::new(), TerminalPlace::Panel, SIZE)
            .unwrap();
        (terminal, Screen::new(worker))
    }
}

struct Screen {
    worker: TerminalWorker,
    grid: TerminalGrid,
}

impl Screen {
    fn new(worker: TerminalWorker) -> Self {
        let grid = TerminalGrid::new(SIZE.rows, SIZE.cols).unwrap();
        Self { worker, grid }
    }

    fn until(&mut self, wanted: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !wanted(self) {
            assert!(Instant::now() < end, "the screen shows:\n{}", self.text());
            if self.worker.drain(&mut self.grid, 32) == 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn text(&self) -> String {
        self.grid.screen().contents()
    }

    fn shows(&mut self, text: &str) {
        self.until(|screen| screen.text().contains(text));
    }

    fn type_in(&self, line: &str) {
        self.worker.send(line.as_bytes()).unwrap();
    }
}

#[test]
fn an_app_reads_edits_and_searches_the_servers_files() {
    let server = Server::new();
    let app = server.app("App");
    let index = app.ask(calls::IndexFiles {}).unwrap();
    assert_eq!(index.paths, ["README.md", "src/main.rs"].map(PathBuf::from));
    let path = || "src/main.rs".to_owned();
    let text = app.ask(calls::ReadText { path: path() }).unwrap().text;
    assert_eq!(text, "fn main() {}\n");
    let found = app.ask(calls::SearchText {
        query: "MAIN".into(),
        options: ContentOptions::default(),
    });
    assert_eq!(found.unwrap().rows.len(), 1);

    let opened = app.ask(calls::OpenFile { path: path() }).unwrap();
    let save = |opened, text: &str| {
        app.ask(calls::SaveFile {
            path: path(),
            opened,
            text: text.into(),
        })
    };
    let saved = save(opened.clone(), "fn main() { one() }\n").unwrap();
    let file = server.root.join("src/main.rs");
    assert_eq!(fs::read_to_string(&file).unwrap(), "fn main() { one() }\n");
    // Someone who opened it earlier does not overwrite that.
    let problem = save(opened, "fn main() { two() }\n").unwrap_err();
    assert_eq!(problem.kind, FaultKind::Changed);
    save(saved, "fn main() { three() }\n").unwrap();
    assert!(fs::read_to_string(&file).unwrap().contains("three"));
}

#[test]
fn no_path_leads_out_of_the_project() {
    let server = Server::new();
    let app = server.app("App");
    let outside = server.root.parent().unwrap().join("secret.txt");
    std::os::unix::fs::symlink(&outside, server.root.join("link.txt")).unwrap();
    std::os::unix::fs::symlink(server.root.parent().unwrap(), server.root.join("up")).unwrap();
    let absolute = outside.to_str().unwrap().to_owned();
    for path in [
        "../secret.txt",
        "src/../../secret.txt",
        &absolute,
        "link.txt",
        "up/secret.txt",
        ".git/config",
        "src/../.git/config",
        "",
    ] {
        let path = || path.to_owned();
        assert!(app.ask(calls::ReadText { path: path() }).is_err());
        assert!(app.ask(calls::ReadStart { path: path() }).is_err());
        assert!(app.ask(calls::ReadImage { path: path() }).is_err());
        assert!(app.ask(calls::IndexLines { path: path() }).is_err());
        assert!(app.ask(calls::OpenFile { path: path() }).is_err());
        let exists = calls::Exists {
            path: path(),
            folder: false,
        };
        assert!(!app.ask(exists).unwrap());
    }
    for folder in ["..", "up", ".git", "/"] {
        let folder = Some(folder.to_owned());
        assert!(app.ask(calls::ListFolder { folder }).is_err());
    }
    let opened = app.ask(calls::OpenFile {
        path: "README.md".into(),
    });
    let elsewhere = calls::SaveFile {
        path: "../secret.txt".into(),
        opened: opened.unwrap(),
        text: "mine now".into(),
    };
    assert!(app.ask(elsewhere).is_err());
    assert_eq!(fs::read_to_string(outside).unwrap(), "not yours");

    server.hub.store().remove_project(server.project).unwrap();
    let problem = app.ask(calls::IndexFiles {}).unwrap_err();
    assert_eq!(problem.kind, FaultKind::NotFound);
    let (_, mut screen) = app.terminal();
    screen.until(|screen| matches!(screen.worker.status(), SessionStatus::Failed(_)));
}

#[test]
fn an_app_reviews_and_commits_the_servers_changes() {
    let server = Server::new();
    let app = server.app("App");
    fs::write(server.root.join("README.md"), "# Shop\n\nOpen.\n").unwrap();
    fs::write(server.root.join("new.txt"), "new\n").unwrap();
    let changes = app.ask(calls::Changes {
        scope: WorkingScope::Uncommitted,
        base: None,
        ignore_whitespace: false,
    });
    let changes = changes.unwrap().unwrap();
    let paths: Vec<_> = changes.files.iter().map(|row| row.path.clone()).collect();
    assert_eq!(paths, [b"README.md".to_vec(), b"new.txt".to_vec()]);
    let patch = app.ask(calls::ChangedFile {
        head: changes.head.clone(),
        baseline: changes.baseline.clone(),
        path: b"README.md".to_vec(),
        previous: None,
        ignore_whitespace: false,
        whole: false,
    });
    let patch = String::from_utf8(patch.unwrap().unwrap().0).unwrap();
    assert!(patch.contains("+Open."), "{patch}");

    let commit = calls::RunGit {
        request: GitRequest {
            message: Some("Say when it is open".into()),
            files: Some(vec![b"README.md".to_vec()]),
            ..GitRequest::new(Action::Commit)
        },
        style: Style::default(),
        writer: None,
    };
    let steps = std::cell::RefCell::new(Vec::new());
    let host = app.connection.project(app.project);
    let done = ask_host(&host, commit, &|line| {
        steps.borrow_mut().push(line.to_owned());
    });
    assert!(done.unwrap().title.starts_with("Committed "));
    assert!(steps.borrow().contains(&"Committing...".to_owned()));
    assert_eq!(
        git(&server.root, &["log", "-1", "--format=%s"]),
        "Say when it is open"
    );
    assert_eq!(git(&server.root, &["status", "--porcelain"]), "?? new.txt");
    let head = git(&server.root, &["rev-parse", "HEAD"]);
    let commit = app.ask(calls::Commit {
        id: head,
        ignore_whitespace: false,
    });
    assert_eq!(commit.unwrap().unwrap().subject, "Say when it is open");
    // A name is never read as something else.
    for id in ["HEAD", "--output=/tmp/x", "main"] {
        let commit = app.ask(calls::Commit {
            id: id.into(),
            ignore_whitespace: false,
        });
        assert!(commit.unwrap().is_none());
    }

    for name in ["--orphan", "-f", "a b", "x..y"] {
        let name = name.to_owned();
        assert!(app.ask(calls::CreateBranch { name }).is_err());
    }
    app.ask(calls::CreateBranch {
        name: "hours".into(),
    })
    .unwrap();
    assert_eq!(app.ask(calls::BranchName {}).unwrap(), Some("hours".into()));
    let switch = |name: &str| {
        app.ask(calls::SwitchBranch {
            name: name.into(),
            remote: None,
        })
    };
    assert_eq!(switch("--detach").unwrap_err().kind, FaultKind::NotFound);
    switch("main").unwrap();
    let branches = app.ask(calls::Branches {}).unwrap();
    let names: Vec<_> = branches.iter().map(|branch| &*branch.name).collect();
    assert_eq!(names, ["main", "hours"]);
}

#[test]
fn a_part_of_a_repository_does_not_reach_the_rest() {
    let server = Server::new();
    let app = server.app("App");
    let store = server.hub.store();
    let part = store.add_project(&server.root.join("src"), None).unwrap();
    assert!(!part.repository);
    fs::write(server.root.join("README.md"), "changed\n").unwrap();
    let host = app.connection.project(part.id);
    let commit = calls::RunGit {
        request: GitRequest {
            message: Some("Everything".into()),
            ..GitRequest::new(Action::Commit)
        },
        style: Style::default(),
        writer: None,
    };
    let fault = ask_host(&host, commit, &|_| ()).unwrap_err();
    assert_eq!(fault.kind, FaultKind::NotFound);
    assert!(ask_host(&host, calls::Branches {}, &|_| ()).is_err());
    assert_eq!(ask_host(&host, calls::GitFacts {}, &|_| ()).unwrap(), None);
    assert_eq!(git(&server.root, &["log", "--format=%s"]), "First");

    // It can become a repository of its own, which every app hears of.
    ask_host(&host, calls::Initialize {}, &|_| ()).unwrap();
    app.overview(|overview| {
        let mut projects = overview.projects.iter();
        projects.any(|project| project.id == part.id && project.repository)
    });
}

#[test]
fn a_terminal_goes_on_without_its_app() {
    let server = Server::new();
    let app = server.app("App");
    let (id, mut screen) = app.terminal();
    screen.type_in("echo sum $((40 + 2)) in $(basename \"$PWD\")\r");
    screen.shows("sum 42 in shop");
    screen
        .worker
        .resize(TerminalSize { rows: 30, cols: 90 }.into())
        .unwrap();
    screen.until(|screen| screen.worker.applied_size().rows == 30);
    screen.type_in("stty size; (sleep 1; echo later) &\r");
    screen.shows("30 90");
    // The app closes its window without closing the terminal.
    drop(screen);
    drop(app);

    let other = server.app("App");
    let open = other.overview(|overview| !overview.terminals.is_empty());
    assert_eq!(open.terminals[0].id, id);
    let mut again = Screen::new(
        other
            .connection
            .project(other.project)
            .show_terminal(id, SIZE)
            .unwrap(),
    );
    again.shows("sum 42 in shop");
    again.shows("later");
    again.type_in("exit 3\r");
    again.until(|screen| screen.worker.status() == SessionStatus::Exited(3));
}

#[test]
fn a_busy_terminal_can_still_be_stopped() {
    let server = Server::new();
    let app = server.app("App");
    let (_, mut screen) = app.terminal();
    screen.type_in("yes flood\r");
    screen.shows("flood");
    // The app does not look for a while, and then asks for other things.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(app.ask(calls::IndexFiles {}).unwrap().paths.len(), 2);
    screen.type_in("\x03");
    screen.type_in("echo stopped $((1 + 1))\r");
    screen.shows("stopped 2");
}

#[test]
fn a_terminal_ends_with_its_devices_access_or_when_it_is_closed() {
    let server = Server::new();
    let (first, second) = (server.app("First"), server.app("Second"));
    let (_, mut theirs) = first.terminal();
    let (id, mut ours) = second.terminal();
    theirs.type_in("echo ready\r");
    theirs.shows("ready");
    ours.type_in("echo ready\r");
    ours.shows("ready");
    let owner = {
        let devices = server.hub.store().devices().unwrap();
        let first = devices.iter().find(|device| device.name == "First");
        first.unwrap().id
    };
    second.connection.request(Request::Revoke { device: owner });
    theirs.until(|screen| screen.worker.status() == SessionStatus::Lost);
    // An older overview, from before this terminal, may come first.
    second.overview(|overview| matches!(&overview.terminals[..], [left] if left.id == id));
    while !matches!(
        first.news.recv_blocking().unwrap().1,
        News::Status(Status::Refused(_))
    ) {}
    let fault = first.ask(calls::IndexFiles {}).unwrap_err();
    assert_eq!(fault.kind, FaultKind::Unreachable);

    ours.worker.close();
    second.overview(|overview| overview.terminals.is_empty());
}
