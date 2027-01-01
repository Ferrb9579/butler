//! Installs the container image and the download the way SERVER.md says, each
//! on a system that has nothing else, and uses them from an app. Needs Docker:
//!
//! ```sh
//! docker build -t butler-server .
//! docker build --target download --output dist .
//! BUTLER_IMAGE=butler-server BUTLER_DOWNLOAD=dist/butler-server-linux-x86_64.tar.gz \
//!     cargo test -p butler-server --test installed -- --ignored
//! ```
#![cfg(unix)]

mod common;

use butler_agent::AgentEvent;
use butler_protocol::{
    Address, ProjectId, Sequence, ThreadId, TurnId, What,
    client::{ConnectError, pair},
};
use common::{AGENT, App, approve, asks, ends, start};
use std::{
    env,
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

fn docker_with(input: &str, arguments: &[&str]) -> String {
    let mut child = Command::new("docker")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn docker(arguments: &[&str]) -> String {
    docker_with("", arguments)
}

/// A container, and a volume of the same name. Both go away with this.
struct Container(String);

impl Container {
    fn new() -> Self {
        Self(format!("butler-test-{}", Uuid::new_v4()))
    }

    fn shell(&self, script: &str) -> String {
        docker(&["exec", &self.0, "sh", "-c", script])
    }

    fn inspect(&self, format: &str) -> String {
        docker(&["inspect", "--format", format, &self.0])
    }

    /// Docker picks a free port each time that the container starts.
    fn address(&self) -> Address {
        docker(&["port", &self.0, "4100/tcp"]).parse().unwrap()
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        for arguments in [["rm", "-f"], ["volume", "rm"]] {
            let _ = Command::new("docker").args(arguments).arg(&self.0).output();
        }
    }
}

async fn paired(address: &Address, code: &str) -> String {
    timeout(Duration::from_secs(30), async {
        loop {
            match pair(address, code, "Laptop").await {
                Ok(access) => return access.token.unwrap(),
                Err(ConnectError::Refused(refusal)) => panic!("{refusal}"),
                Err(_) => sleep(Duration::from_millis(200)).await,
            }
        }
    })
    .await
    .expect("the server did not start")
}

/// Sets a server up, chats, starts it anew and goes on where the chat was.
async fn keeps_its_work(server: &Container, start_again: impl FnOnce()) {
    docker_with(
        AGENT,
        &[
            "exec",
            "-i",
            &server.0,
            "sh",
            "-c",
            "mkdir -p ~/.local/bin ~/shop && cat > ~/.local/bin/claude && chmod +x ~/.local/bin/claude",
        ],
    );
    let added = server.shell(r#"PATH="$HOME/.local/bin:$PATH" butler-server project add ~/shop"#);
    let (project, name) = added.split_once("  ").unwrap();
    assert_eq!(name, "shop");
    let project = ProjectId(project.parse().unwrap());
    let code = server.shell(r#"PATH="$HOME/.local/bin:$PATH" butler-server pair"#);
    let address = server.address();
    let app = App::connect(&address, &paired(&address, &code).await);

    let thread = ThreadId::new();
    app.follow(thread, Sequence::default());
    app.connection
        .request(start(project, thread, TurnId::new()));
    let mut before = app.steps(asks).await;
    app.connection.request(approve(thread));
    before.extend(app.steps(ends).await);
    let App { token, .. } = app;

    start_again();
    let app = App::connect(&server.address(), &token);
    app.follow(thread, Sequence::default());
    assert_eq!(app.steps(ends).await, before);
    app.connection
        .request(start(project, thread, TurnId::new()));
    let next = app.steps(asks).await;
    assert!(
        next.iter().any(|step| matches!(&step.what,
            What::Agent { event: AgentEvent::AssistantText { text, .. } } if text == "Resumed: native-1")),
        "{next:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker and a built image"]
async fn the_image_keeps_its_work_in_a_new_container() {
    let image = env::var("BUTLER_IMAGE").expect("BUTLER_IMAGE names the image");
    let server = Container::new();
    let volume = format!("{}:/home/butler", server.0);
    let run = || {
        docker(&[
            "run",
            "-d",
            "--name",
            &server.0,
            "-p",
            "127.0.0.1::4100",
            "-v",
            &volume,
            &image,
        ]);
    };
    run();
    keeps_its_work(&server, || {
        docker(&["stop", &server.0]);
        // It ended by itself, and was not killed for taking too long.
        assert_eq!(server.inspect("{{.State.ExitCode}}"), "0");
        docker(&["rm", &server.0]);
        run();
    })
    .await;
    assert_eq!(server.shell("id -un"), "butler");
    timeout(Duration::from_secs(60), async {
        while server.inspect("{{.State.Health.Status}}") != "healthy" {
            sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("the health check did not pass");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker and a built download"]
async fn the_download_runs_on_old_and_small_systems() {
    let download = env::var("BUTLER_DOWNLOAD").expect("BUTLER_DOWNLOAD is the .tar.gz");
    let systems = [
        "ubuntu:20.04",
        "debian:12-slim",
        "rockylinux:8",
        "alpine:3.22",
    ];
    for system in systems {
        println!("{system}");
        let server = Container::new();
        docker(&[
            "run",
            "-d",
            "--init",
            "--name",
            &server.0,
            "-p",
            "127.0.0.1::4100",
            system,
            "sleep",
            "infinity",
        ]);
        docker(&["cp", &download, &format!("{}:/tmp/butler.tar.gz", server.0)]);
        server.shell(
            "mkdir -p ~/.local/bin && tar -xzf /tmp/butler.tar.gz -C ~/.local/bin butler-server",
        );
        let serve = || {
            docker(&[
                "exec",
                "-d",
                &server.0,
                "sh",
                "-c",
                "~/.local/bin/butler-server serve --address 0.0.0.0 --allow-any-address",
            ]);
        };
        serve();
        keeps_its_work(&server, || {
            docker(&["restart", "-t", "1", &server.0]);
            serve();
        })
        .await;
    }
}
