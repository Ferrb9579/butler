// Included in the application's private UI test module. A shell script stands
// in for the installed agent, so these run the real process, protocol, chat
// state and window together.

#[cfg(unix)]
struct AgentWindow {
    app: Application,
    state: PathBuf,
    _folder: Fixture,
}

#[cfg(unix)]
impl AgentWindow {
    fn new(provider: butler::profile::Provider, script: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let folder = Fixture::new();
        let state = folder.0.join("profile");
        let program = folder.0.join("fake-agent");
        fs::write(&program, format!("#!/bin/sh\nPATH=/usr/bin:/bin\nplace=$PWD\ncd '{}'\nif [ \"$1\" = -p ]; then case \"$*\" in *'{{\"title\"'*) cat title; exit;; esac; fi\n{script}", folder.0.display())).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        for other in butler::profile::Provider::ALL {
            profile.save_provider_enabled(other, other == provider).unwrap();
        }
        profile
            .update_settings(|settings| {
                settings.provider_binaries.insert(provider, program);
            })
            .unwrap();
        Self {
            app: Self::open(&state),
            state,
            _folder: folder,
        }
    }

    fn open(state: &Path) -> Application {
        application(Some(state.to_owned()), None, "Agent device".into()).unwrap()
    }

    /// Close the window and open a new one on the same profile.
    fn reopen(&mut self) {
        self.app = Self::open(&self.state);
    }

    /// Move the pointer down the conversation until a message offers this.
    #[track_caller]
    fn hover_for(&mut self, label: &str) {
        for y in (60..700).step_by(12) {
            #[expect(clippy::cast_precision_loss)]
            self.act(move |sim| sim.move_mouse_to(Offset::new(900.0, y as f32)).unwrap());
            if has(&self.labels(), label) {
                return;
            }
        }
        panic!("no message offers {label}");
    }

    fn labels(&mut self) -> Vec<String> {
        let window = self.app.primary_window();
        self.app.process_runtime_work();
        self.app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        self.app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            let mut labels = Vec::new();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                labels.extend(node.label.clone());
                labels.extend(node.description.clone());
                ids.extend(node.children.iter().rev().copied());
            }
            send.send(labels).unwrap();
        });
        self.app.process_runtime_work();
        receive.try_recv().unwrap()
    }

    #[track_caller]
    fn wait(&mut self, what: &str, mut ready: impl FnMut(&[String]) -> bool) -> Vec<String> {
        let started = std::time::Instant::now();
        loop {
            let labels = self.labels();
            if ready(&labels) {
                return labels;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{what}: {labels:#?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn wait_for(&mut self, label: &str) -> Vec<String> {
        self.wait(label, |labels| labels.iter().any(|found| found == label))
    }

    fn act(&mut self, action: impl FnOnce(Simulation) + Send + 'static) {
        interact(&mut self.app, action);
    }

    fn send(&mut self, field: &'static str, text: &'static str) {
        self.act(move |sim| {
            sim.focus(field).unwrap();
            sim.type_text(text).unwrap();
            sim.press(Code::Enter).unwrap();
        });
    }

    fn conversation(&self) -> Conversation {
        let store = ThreadStore::new(&self.state);
        let projects = LocalProjects::new(&self.state).list().unwrap();
        let mut places = vec![Workspace::Scratch];
        places.extend(projects.into_iter().map(|it| Workspace::Local(it.root)));
        let rows: Vec<_> = places
            .iter()
            .flat_map(|place| store.history(place).unwrap())
            .collect();
        assert_eq!(rows.len(), 1);
        store.load_active(rows[0].id).unwrap().unwrap()
    }
}

#[cfg(unix)]
fn has(labels: &[String], text: &str) -> bool {
    labels.iter().any(|label| label == text)
}

#[cfg(unix)]
#[test]
fn a_new_thread_runs_a_real_agent_turn_with_approval_and_survives_a_restart() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"echo "$@" >> arguments
read open
while read turn; do
echo '{"type":"system","subtype":"init","session_id":"native-1"}'
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Checking the folder."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls -la"}}]}}'
echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t1","input":{"command":"ls -la"}}}'
read answer
echo "$answer" >> answers
echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"notes.txt"}]}}'
cat <<'LINE'
{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"There is **one** file:\n\n- `notes.txt`"}]}}
LINE
echo '{"type":"result","subtype":"success","is_error":false,"result":"done"}'
done
"##,
    );
    let window_folder = window._folder.0.clone();
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    window.send("Message New thread", "What is here?");

    let labels = window.wait_for("Waiting for approval");
    for text in ["What is here?", "ls -la", "Approve", "Decline", "Pending Approval"] {
        assert!(has(&labels, text), "{text}: {labels:#?}");
    }
    assert!(labels.iter().any(|label| label.starts_with("Working for ")));
    assert!(has(&labels, "Stop generation"));
    // The message is safe on disk before the agent has answered.
    let saved = window.conversation();
    assert_eq!((saved.prompt.as_str(), saved.reply.as_str()), ("What is here?", ""));

    window.act(|sim| sim.click("Approve").unwrap());
    let labels = window.wait("the answer", |labels| {
        labels.iter().any(|label| label.starts_with("Worked for "))
    });
    window.wait_for("There is one file:");
    assert!(!has(&labels, "ls -la"), "finished work starts folded");
    assert!(!has(&labels, "Waiting for approval"));
    let answers = fs::read_to_string(window._folder.0.join("answers")).unwrap();
    assert!(answers.contains(r#""behavior":"allow""#), "{answers}");
    assert_eq!(
        window.conversation().reply,
        "There is **one** file:\n\n- `notes.txt`"
    );

    let fold = labels.iter().find(|label| label.starts_with("Worked for ")).unwrap().clone();
    window.act(move |sim| sim.click(fold).unwrap());
    window.wait_for("ls -la");

    window.reopen();
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Open thread: What is here?");
    window.act(|sim| sim.click("Open thread: What is here?").unwrap());
    let labels = window.wait_for("Submit message");
    assert!(labels.iter().any(|label| label.starts_with("Worked for ")));
    window.send("Message What is here?", "And now?");
    window.wait_for("Waiting for approval");
    let arguments = fs::read_to_string(window._folder.0.join("arguments")).unwrap();
    let resumed = arguments.lines().last().unwrap();
    assert!(resumed.contains("--resume native-1"), "{arguments}");

    // Writing to a waiting approval declines it and follows with the text.
    window.send("Message What is here?", "Use git instead");
    window.wait("the declined approval", |_| {
        fs::read_to_string(window_folder.join("answers"))
            .is_ok_and(|answers| answers.contains(r#""behavior":"deny""#))
    });
    window.wait_for("Use git instead");
}

#[cfg(unix)]
#[test]
fn messages_queue_while_claude_works_and_stop_keeps_what_was_said() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"read open
read turn
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"First part."}]}}'
while [ ! -e go ]; do sleep 0.02; done
echo '{"type":"result","subtype":"success","is_error":false,"result":"First part."}'
read turn
echo "$turn" > second
echo '{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"Second part."}]}}'
read interrupt
echo '{"type":"result","subtype":"error_during_execution","is_error":true}'
read forever
"##,
    );
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    window.send("Message New thread", "Start");
    window.wait_for("First part.");
    window.send("Message Start", "Then this");
    window.wait_for("Remove queued message");
    assert!(window.conversation().follow_ups.is_empty(), "queued, not sent");
    fs::write(window._folder.0.join("go"), "").unwrap();

    let labels = window.wait_for("Second part.");
    assert!(!has(&labels, "Remove queued message"));
    let sent = fs::read_to_string(window._folder.0.join("second")).unwrap();
    assert!(sent.contains("Then this"), "{sent}");
    window.act(|sim| sim.click("Stop generation").unwrap());
    let labels = window.wait_for("Submit message");
    assert!(labels.iter().any(|label| label.starts_with("You stopped")), "{labels:#?}");
    let saved = window.conversation();
    assert_eq!(saved.reply, "First part.");
    assert_eq!(saved.follow_ups[0].reply, "Second part.");
}

#[cfg(unix)]
#[test]
fn suggestions_insert_commands_and_files_and_pictures_reach_the_agent() {
    use butler::attachments::Attachments;
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"read open
read turn
echo "$turn" > first
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
read forever
"##,
    );
    let root = window._folder.0.join("work");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join(".claude/skills/pdf")).unwrap();
    fs::write(root.join("src/parser.rs"), "").unwrap();
    fs::write(
        root.join(".claude/skills/pdf/SKILL.md"),
        "---\nname: pdf\ndescription: Read PDF files\n---\n",
    )
    .unwrap();
    LocalProjects::new(&window.state).open(&root).unwrap();
    window.reopen();
    window.wait_for("Submit message");

    window.act(|sim| {
        sim.focus("Message New thread").unwrap();
        sim.type_text("/pd").unwrap();
    });
    let labels = window.wait_for("/skill:pdf");
    assert!(!has(&labels, "/model"));
    window.act(|sim| {
        sim.press(Code::Enter).unwrap();
        sim.type_text("with @pars").unwrap();
    });
    window.wait_for("parser.rs");
    window.act(|sim| {
        sim.press(Code::Tab).unwrap();
        sim.type_text("/nothing-like-this").unwrap();
    });
    window.wait_for("No matching command.");
    window.act(|sim| {
        for _ in 0.."/nothing-like-this".len() {
            sim.press(Code::Backspace).unwrap();
        }
    });

    // A copied screenshot arrives as pixels.
    let picture = Attachments::new(&window.state).import_rgba(2, 2, &[9; 16]).unwrap();
    let copied = picture.clone();
    window.app.dispatch(move |runtime| {
        runtime
            .write_clipboard(incular::platform::DataTransfer::files([copied]))
            .unwrap();
    });
    window.act(|sim| {
        sim.key_down(PRIMARY).unwrap();
        sim.press_key(KeyboardKey::Character("v".into()), Code::KeyV).unwrap();
        sim.key_up(PRIMARY).unwrap();
    });
    window.wait_for("Remove picture 1");
    window.act(|sim| sim.click("Submit message").unwrap());
    let labels = window.wait_for("Open picture 1");
    assert!(!has(&labels, "Remove picture 1"));
    let sent = window._folder.0.join("first");
    window.wait("the message", |_| sent.exists());
    let sent = fs::read_to_string(sent).unwrap();
    assert!(sent.contains("/pdf with [parser.rs](src/parser.rs)"), "{sent}");
    assert!(sent.contains("image/png"), "{sent}");
}

#[cfg(unix)]
#[test]
fn settings_pages_change_the_app_at_once_and_after_a_restart() {
    use butler::settings::{ColorScheme, SendShortcut};
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        "if [ \"$1\" = --version ]; then echo '2.1.358 (Claude Code)'; exit 0; fi\nwhile read line; do :; done\n",
    );
    window.act(|sim| sim.click("Settings").unwrap());
    window.wait_for("Select Claude");
    window.act(|sim| sim.click("Select Claude").unwrap());
    window.wait_for("Installed · v2.1.358");
    window.wait_for("Binary path");
    window.act(|sim| sim.click("Appearance").unwrap());
    window.wait_for("Color scheme: System");
    assert!(!theme::is_dark());
    window.act(|sim| sim.click("Color scheme: System").unwrap());
    window.wait_for("Dark");
    window.act(|sim| sim.click("Dark").unwrap());
    window.wait_for("Reset color scheme to default");
    assert!(theme::is_dark());

    window.act(|sim| sim.click("Chat").unwrap());
    window.wait_for("Send shortcut: Enter");
    window.act(|sim| sim.click("Send shortcut: Enter").unwrap());
    let always = if cfg!(target_os = "macos") { "⌘ + Enter always" } else { "Ctrl + Enter always" };
    window.wait_for(always);
    window.act(move |sim| sim.click(always).unwrap());
    window.wait_for(&format!("Send shortcut: {always}"));
    let saved = Profile::new(&window.state).settings().unwrap();
    assert_eq!(saved.color_scheme, ColorScheme::Dark);
    assert_eq!(saved.send_shortcut, SendShortcut::ModEnter);
    assert_eq!(saved.provider_binaries.len(), 1, "other settings are kept");

    theme::set_dark(false);
    window.reopen();
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    assert!(theme::is_dark());
    // Enter alone now adds a line.
    window.send("Message New thread", "First");
    assert!(ThreadStore::new(&window.state)
        .history(&Workspace::Scratch)
        .unwrap()
        .is_empty());
    window.act(|sim| {
        sim.key_down(PRIMARY).unwrap();
        sim.press(Code::Enter).unwrap();
        sim.key_up(PRIMARY).unwrap();
    });
    window.wait_for("Stop generation");
    theme::set_dark(false);
}

#[cfg(unix)]
#[test]
fn details_commit_a_project_with_a_message_the_agent_wrote() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"[ "$1" = -p ] || exit 0
cat > prompt
echo '{"structured_output":{"subject":"Greet the reader","body":""}}'
"##,
    );
    let root = window._folder.0.join("project");
    fs::create_dir(&root).unwrap();
    let root = root.real_path().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git").args(args).current_dir(&root).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "Fixture"), ("user.email", "fixture@example.com"), ("commit.gpgsign", "false")] {
        git(&["config", key, value]);
    }
    fs::write(root.join("notes.txt"), "old\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "Start"]);
    fs::write(root.join("notes.txt"), "hello\n").unwrap();
    if butler::workspace_branch::git_action_facts(&root).is_none() {
        eprintln!("skipped: this machine's Git is not one Butler reads with");
        return;
    }
    let project = LocalProjects::new(&window.state).open(&root).unwrap();
    ThreadStore::new(&window.state)
        .save(&Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "Say hello".into(),
            reply: "Done".into(),
            follow_ups: Vec::new(),
            worktree: None,
        })
        .unwrap();
    window.reopen();
    window.wait_for("Open thread: Say hello");
    window.act(|sim| sim.click("Open thread: Say hello").unwrap());
    window.wait_for("Git action options");
    window.act(|sim| sim.click("Git action options").unwrap());
    window.wait_for("Git action: Commit");
    window.act(|sim| sim.click("Git action: Commit").unwrap());
    window.wait_for("Commit on new branch");
    window.act(|sim| sim.click("Commit on new branch").unwrap());
    let labels = window.wait("the new commit", |labels| {
        labels.iter().any(|label| label.starts_with("Committed ") || label == "Action failed")
    });
    assert!(has(&labels, "Greet the reader"), "{labels:#?}");
    assert_eq!(git(&["log", "-1", "--format=%s"]), "Greet the reader");
    assert_eq!(git(&["branch", "--show-current"]), "feature/greet-the-reader");
    assert_eq!(git(&["status", "--porcelain"]), "");
    let prompt = fs::read_to_string(window._folder.0.join("prompt"));
    assert!(prompt.is_ok_and(|prompt| prompt.contains("+hello")));
    // The branch and the clean checkout are read again.
    window.wait_for("Branch: feature/greet-the-reader");
    // Moving back to the first branch from the same card.
    window.act(|sim| sim.click("Branch: feature/greet-the-reader").unwrap());
    window.wait_for("main");
    window.act(|sim| {
        sim.type_text("mai").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("Switched to main");
    window.wait_for("Branch: main");
    assert_eq!(git(&["branch", "--show-current"]), "main");
}

#[cfg(unix)]
#[test]
fn a_new_thread_gets_a_short_title_unless_it_was_named_first() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read forever\n");
    let answer = r#"{"structured_output":{"title":"Queue Shutdown Failure"}}"#;
    fs::write(window._folder.0.join("title"), answer).unwrap();
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    window.send("Message New thread", "please look at why the queue never ever stops");
    window.wait_for("Open thread: Queue Shutdown Failure");
    let saved = window.conversation();
    let store = ThreadStore::new(&window.state);
    store.rename(saved.id, &Workspace::Scratch, "Mine").unwrap();
    store.suggest_title(saved.id, &Workspace::Scratch, "Not mine").unwrap();
    assert_eq!(store.history(&Workspace::Scratch).unwrap()[0].title, "Mine");
}

#[cfg(unix)]
#[test]
fn a_new_thread_works_in_its_own_worktree_and_takes_it_along_when_deleted() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"echo "$place" > place
read open
read turn
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Done here."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
read forever
"##,
    );
    let answer = r#"{"structured_output":{"title":"Queue Shutdown Failure"}}"#;
    fs::write(window._folder.0.join("title"), answer).unwrap();
    let root = window._folder.0.join("work");
    fs::create_dir(&root).unwrap();
    let git = |folder: &Path, words: &[&str]| {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=Fixture", "-c", "user.email=f@example.com"])
            .args(words)
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let root = LocalProjects::new(&window.state).open(&root).unwrap().root;
    window.reopen();
    window.wait_for("Branch: main");
    window.wait_for("Workspace: Current checkout");
    window.act(|sim| {
        sim.click("Workspace: Current checkout").unwrap();
        sim.click("New worktree").unwrap();
    });
    window.wait_for("Branch: From main");
    window.send("Message New thread", "Why does the queue stop?");
    window.wait_for("Done here.");

    let store = ThreadStore::new(&window.state);
    let workspace = Workspace::Local(root.clone());
    let id = store.history(&workspace).unwrap()[0].id;
    let tree = store.load(id).unwrap().unwrap().worktree.expect("a worktree");
    assert!(tree.starts_with(window.state.real_path().unwrap().join("worktrees/work")));
    assert_eq!(
        fs::read_to_string(window._folder.0.join("place")).unwrap().trim(),
        tree.to_str().unwrap(),
        "the agent runs there"
    );
    window.wait_for("Branch: butler/queue-shutdown-failure");
    assert_eq!(git(&root, &["branch", "--show-current"]), "main");

    // The next thread can work in the same one.
    window.act(|sim| sim.click("New thread").unwrap());
    window.wait_for("Workspace: Current checkout");
    window.act(|sim| {
        sim.key_down(PRIMARY).unwrap();
        sim.key_down(Code::ShiftLeft).unwrap();
        sim.press_key(KeyboardKey::Character("L".into()), Code::KeyL).unwrap();
        sim.key_up(Code::ShiftLeft).unwrap();
        sim.key_up(PRIMARY).unwrap();
    });
    window.wait_for("Workspace: Previous worktree");
    window.act(|sim| {
        sim.click("Workspace: Previous worktree").unwrap();
        sim.click("Current checkout").unwrap();
    });
    window.wait_for("Workspace: Current checkout");
    window.act(|sim| {
        sim.click("Workspace: Current checkout").unwrap();
        sim.click("Previous worktree (butler/queue-shutdown-failure)").unwrap();
    });
    window.wait_for("Branch: butler/queue-shutdown-failure");
    // From the sidebar the keyboard goes on to the message box, and back.
    window.act(|sim| {
        sim.focus("Settings").unwrap();
        sim.press_key(KeyboardKey::Named(NamedKey::F6), Code::F6).unwrap();
        sim.type_text("And the workers").unwrap();
        sim.key_down(Code::ShiftLeft).unwrap();
        sim.press_key(KeyboardKey::Named(NamedKey::F6), Code::F6).unwrap();
        sim.key_up(Code::ShiftLeft).unwrap();
        sim.type_text("lost").unwrap();
        sim.press_key(KeyboardKey::Named(NamedKey::F6), Code::F6).unwrap();
        sim.type_text("?").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait("a second thread", |_| store.history(&workspace).unwrap().len() == 2);
    let history = store.history(&workspace).unwrap();
    let second = history.iter().find(|thread| thread.id != id).unwrap().id;
    let second = store.load(second).unwrap().unwrap();
    assert_eq!(second.prompt, "And the workers?");
    assert_eq!(second.worktree.as_ref(), Some(&tree));
    window.wait_for("Done here.");
    store.leave_worktree(second.id).unwrap();

    // Its folder goes with it only when that is turned on.
    window.act(|sim| {
        sim.click("Settings").unwrap();
        sim.click("Worktrees").unwrap();
        sim.click("Delete worktrees with deleted threads").unwrap();
        sim.click("Back to workspace").unwrap();
    });
    store.set_archived(id, &workspace, true).unwrap();
    window.reopen();
    window.act(|sim| {
        sim.click("Settings").unwrap();
        sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 320.0)).unwrap();
        sim.focus("Archive").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait("the archive", |labels| labels.iter().any(|label| label.starts_with("Delete ")));
    window.act(|sim| {
        sim.click("Delete Queue Shutdown Failure").unwrap();
    });
    window.wait_for("Confirm");
    window.act(|sim| {
        sim.click("Confirm").unwrap();
    });
    window.wait("the folder is gone", |_| !tree.exists());
    assert!(git(&root, &["branch"]).contains("butler/queue-shutdown-failure"));
}

#[cfg(unix)]
#[test]
fn an_earlier_message_is_edited_and_a_reply_forked_with_the_conversation_retold() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"echo "$@" >> arguments
read open
while read turn; do
echo "$turn" >> turns
n=$(($(wc -l < turns)))
echo '{"type":"system","subtype":"init","session_id":"native-1"}'
echo '{"type":"assistant","message":{"id":"m'$n'","content":[{"type":"text","text":"Answer '$n'"}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"done"}'
done
"##,
    );
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    window.send("Message New thread", "Alpha");
    window.wait_for("Answer 1");
    window.send("Message Alpha", "Bravo");
    window.wait_for("Answer 2");
    window.send("Message Alpha", "Charlie");
    window.wait_for("Answer 3");

    // Alpha starts the thread, so the first message that can be edited is Bravo.
    window.hover_for("Edit from here");
    window.act(|sim| sim.click("Edit from here").unwrap());
    window.wait_for("Edit from here?");
    window.act(|sim| sim.click("Confirm").unwrap());
    let labels = window.wait("the later messages are gone", |labels| {
        !labels.iter().any(|label| label == "Answer 2")
    });
    assert!(has(&labels, "Answer 1") && !has(&labels, "Answer 3"));
    let saved = window.conversation();
    assert!(saved.follow_ups.is_empty());

    // The old text is back in the message box; send it on.
    window.act(|sim| {
        sim.focus("Message Alpha").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("Answer 4");
    let turns = fs::read_to_string(window._folder.0.join("turns")).unwrap();
    let last = turns.lines().last().unwrap();
    assert!(last.contains("User: Alpha"), "{last}");
    assert!(last.contains("You: Answer 1"), "{last}");
    assert!(last.contains("Bravo") && !last.contains("Charlie"), "{last}");
    assert_eq!(window.conversation().follow_ups[0].prompt, "Bravo");
    let arguments = fs::read_to_string(window._folder.0.join("arguments")).unwrap();
    assert!(!arguments.lines().last().unwrap().contains("native-1"), "a new session");

    window.hover_for("Reply to this response");
    window.act(|sim| sim.click("Reply to this response").unwrap());
    window.send("Message Alpha", "Why");
    window.wait_for("Answer 5");
    assert_eq!(
        window.conversation().follow_ups[1].prompt,
        "> Answer 1\n\nWhy"
    );

    window.hover_for("Fork from this response");
    window.act(|sim| sim.click("Fork from this response").unwrap());
    window.wait("only the first exchange is copied", |labels| {
        labels.iter().any(|label| label == "Answer 1")
            && !labels.iter().any(|label| label == "Answer 4")
    });
    let store = ThreadStore::new(&window.state);
    assert_eq!(store.history(&Workspace::Scratch).unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn project_scripts_are_imported_added_and_run_in_the_terminal_drawer() {
    use std::os::unix::fs::PermissionsExt;
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"read open
read turn
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Done here."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
read forever
"##,
    );
    let root = window._folder.0.join("work");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("t3.json"),
        r#"{"scripts":[{"name":"Install","command":"npm i","runOnWorktreeCreate":true,"async":false}]}"#,
    )
    .unwrap();
    for words in [
        &["init", "-q", "-b", "main"][..],
        &["add", "."],
        &["commit", "-q", "-m", "first"],
    ] {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=Fixture", "-c", "user.email=f@example.com"])
            .args(words)
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(done.success());
    }
    LocalProjects::new(&window.state).open(&root).unwrap();
    window.reopen();
    window.wait_for("Project actions");
    window.act(|sim| {
        sim.click("Project actions").unwrap();
        sim.click("Import Install").unwrap();
    });
    window.wait_for("Run Install");
    window.wait_for("Workspace: Current checkout");
    window.act(|sim| {
        sim.click("Workspace: Current checkout").unwrap();
        sim.click("New worktree").unwrap();
    });
    window.send("Message New thread", "Why does the queue stop?");
    // The new worktree is set up without being asked, and the agent waits.
    let mut ended = None;
    let labels = window.wait("the setup runs", |labels| {
        // A long path goes on in the terminal's next line.
        let screen = labels.concat();
        let name = screen
            .find("butler-setup-")
            .and_then(|at| screen.get(at..at + "butler-setup-".len() + 36));
        ended = name.map(|name| std::env::temp_dir().join(name));
        ended.is_some()
    });
    assert!(!has(&labels, "Done here."));
    let ended = ended.unwrap();
    thread::sleep(Duration::from_millis(300));
    assert!(!has(&window.labels(), "Done here."));
    fs::write(&ended, "").unwrap();
    window.wait_for("Done here.");
    assert!(!ended.exists());

    window.act(|sim| {
        sim.click("Script actions").unwrap();
        sim.click("Add project script").unwrap();
        sim.focus("Action name").unwrap();
        sim.type_text("Check").unwrap();
        sim.click("Save action").unwrap();
    });
    window.wait_for("Command is required.");
    window.act(|sim| {
        sim.focus("Action command").unwrap();
        sim.type_text("cargo test").unwrap();
        sim.click("Lint").unwrap();
        sim.click("Save action").unwrap();
    });
    window.wait_for("Run Check");
    window.act(|sim| sim.click("Run Check").unwrap());
    window.wait_for("FixtureReply: cargo test");

    // Its shortcut is recorded from the keys, and runs it.
    let shortcut = |sim: &Simulation| {
        sim.key_down(PRIMARY).unwrap();
        sim.key_down(Code::ShiftLeft).unwrap();
        sim.press_key(KeyboardKey::Character("U".into()), Code::KeyU).unwrap();
        sim.key_up(Code::ShiftLeft).unwrap();
        sim.key_up(PRIMARY).unwrap();
    };
    window.act(move |sim| {
        sim.click("Script actions").unwrap();
        sim.click("Edit Check").unwrap();
        sim.focus("Action command").unwrap();
        sim.type_text("echo again; ").unwrap();
        sim.focus("Action shortcut").unwrap();
        shortcut(&sim);
        sim.click("Run when a thread with its own worktree settles").unwrap();
        sim.click("Save changes").unwrap();
    });
    window.wait("the form is closed", |labels| !has(labels, "Edit Action"));
    let saved = Profile::new(&window.state).settings().unwrap();
    let check = &saved.project_actions.values().next().unwrap()[1];
    assert_eq!(check.shortcut.as_deref(), Some("mod+shift+u"));
    assert!(check.run_on_settle && !check.stop_on_settle);
    let command = check.command.clone();
    window.act(move |sim| shortcut(&sim));
    window.wait("the shortcut ran it", |labels| {
        has(labels, &format!("FixtureReply: {command}"))
    });

    // Once its pull request is merged, the thread settles by itself.
    let tools = window._folder.0.join("tools");
    fs::create_dir(&tools).unwrap();
    std::os::unix::fs::symlink("/usr/bin/git", tools.join("git")).unwrap();
    let gh = tools.join("gh");
    fs::write(
        &gh,
        "#!/bin/sh\nPATH=/usr/bin:/bin\nprintf '{\"state\":\"MERGED\",\"headRefOid\":\"%s\"}' \"$(git rev-parse HEAD)\"\n",
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    crate::provider_programs::TEST_TOOLS.set(Some(tools));
    window.reopen();
    window.wait_for("Settled threads: 1");
    crate::provider_programs::TEST_TOOLS.set(None);
    window.act(|sim| sim.click("Settled threads: 1").unwrap());

    window.act(|sim| {
        sim.click("Script actions").unwrap();
        sim.click("Edit Check").unwrap();
        sim.click("Delete").unwrap();
    });
    window.wait_for("Confirm");
    window.act(|sim| sim.click("Confirm").unwrap());
    window.wait_for("Run Install");
    let saved = Profile::new(&window.state).settings().unwrap();
    let actions = saved.project_actions.values().next().unwrap();
    assert_eq!(actions.len(), 1);
    assert!(actions[0].run_on_worktree_create);
}

#[cfg(unix)]
#[test]
fn pull_requests_are_listed_searched_and_merged_only_after_the_question() {
    use std::os::unix::fs::PermissionsExt;
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read forever\n");
    let folder = window._folder.0.clone();
    let tools = folder.join("tools");
    fs::create_dir(&tools).unwrap();
    std::os::unix::fs::symlink("/usr/bin/git", tools.join("git")).unwrap();
    let one = |number: u32, title: &str, author: &str| {
        format!(
            r#"{{"number":{number},"title":"{title}","url":"https://github.com/o/r/pull/{number}","state":"OPEN","isDraft":false,"author":{{"login":"{author}"}},"baseRefName":"main","headRefName":"b{number}","updatedAt":"2026-12-01T00:00:00Z""#
        )
    };
    let list = format!("[{}}},{}}}]", one(7, "Stop the queue", "me"), one(8, "Docs", "ann"));
    fs::write(tools.join("list"), list).unwrap();
    let view = format!(
        r#"{},"body":"Waits first.","mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","headRefOid":"abc","files":[{{"path":"src/a.rs"}}]}}"#,
        one(7, "Stop the queue", "me")
    );
    fs::write(tools.join("view"), view).unwrap();
    let gh = tools.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
PATH=/usr/bin:/bin
here=$(dirname "$0")
case "$*" in
"api user"*) echo me ;;
"pr list"*) cat "$here/list" ;;
"pr view"*) cat "$here/view" ;;
"api graphql"*reviewThreads*) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[{"id":"T1","isResolved":false,"path":"src/a.rs","line":1,"diffSide":"RIGHT","comments":{"nodes":[{"databaseId":11,"author":{"login":"ann"},"body":"Why wait here?","createdAt":"2026-12-01T00:00:00Z"}]}}]}}}}}' ;;
"api repos/o/r/labels"*) echo bug ;;
"api repos/o/r/pulls/7 -H Accept: application/vnd.github.diff") printf 'diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@ fn run()\n-stop();\n+wait();\n' ;;
"api repos/o/r/pulls/7/merge-async"*) echo "$@" >> "$here/acts"; echo '{"status":"enqueued"}' ;;
"api repos/o/r/stacks"*) echo '[{"number":4,"base":"main","pull_requests":[{"number":6,"title":"Ground","head":{"ref":"ground"},"merged_at":"2026-12-01T00:00:00Z"},{"number":7,"title":"Stop the queue","head":{"ref":"b7","sha":"abc"},"state":"open"}]}]' ;;
"api repos/o/r/assignees"*) echo ann ;;
"pr diff 7"*) printf 'diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@ fn run()\n-stop();\n+wait();\n' ;;
*) echo "$@" >> "$here/acts"; cat >> "$here/acts" ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    crate::provider_programs::TEST_TOOLS.set(Some(tools.clone()));
    let root = folder.join("work");
    fs::create_dir(&root).unwrap();
    for words in [&["init", "-q"][..], &["remote", "add", "origin", "git@github.com:o/r.git"]] {
        let git = std::process::Command::new("git").args(words).current_dir(&root).status();
        assert!(git.unwrap().success());
    }
    LocalProjects::new(&window.state).open(&root).unwrap();
    window.reopen();
    window.act(|sim| sim.click("Pull requests").unwrap());
    let labels = window.wait_for("Open pull request 7: Stop the queue");
    assert!(has(&labels, "Authored") && has(&labels, "Others"));
    window.act(|sim| {
        sim.focus("Search pull requests").unwrap();
        sim.type_text("author:me").unwrap();
    });
    window.wait("the other author's is left out", |labels| {
        !has(labels, "Open pull request 8: Docs")
    });
    window.act(|sim| sim.click("Saved pull request views: Views").unwrap());
    window.wait_for("View name");
    window.act(|sim| {
        sim.focus("View name").unwrap();
        sim.type_text("Mine").unwrap();
        sim.click("Save view").unwrap();
    });
    window.wait_for("Saved pull request views: Mine");
    window.act(|sim| {
        sim.focus("Search pull requests").unwrap();
        for _ in 0.."author:me".len() {
            sim.press(Code::Backspace).unwrap();
        }
    });
    window.wait_for("Open pull request 8: Docs");
    window.act(|sim| sim.click("Saved pull request views: Views").unwrap());
    window.act(|sim| sim.click("Show view: Mine").unwrap());
    window.wait("the saved search is back", |labels| {
        !has(labels, "Open pull request 8: Docs")
    });
    window.act(|sim| sim.click("Open pull request 7: Stop the queue").unwrap());
    window.wait_for("Waits first.");
    window.wait_for("Stack 4, layer 2 of 2");
    window.act(|sim| sim.click("Stack 4, layer 2 of 2").unwrap());
    window.wait_for("#6 Ground");
    window.act(|sim| sim.click("#7 Stop the queue").unwrap());
    window.wait("the stack is closed", |labels| !has(labels, "#6 Ground"));
    window.act(|sim| sim.click("Read the whole diff").unwrap());
    let labels = window.wait_for("1 file");
    assert!(has(&labels, "o/r #7"));
    window.wait_for("wait();");
    window.act(|sim| sim.click("Back to pull requests").unwrap());
    window.wait_for("Waits first.");
    window.act(|sim| sim.click("Code (1) · 1 open").unwrap());
    window.act(|sim| sim.click("Expand src/a.rs").unwrap());
    window.wait("the file's lines", |labels| {
        has(labels, "Comment on line 1: wait();") && has(labels, "Comment on removed line 1: stop();") && has(labels, "Line 1  fn run()")
    });
    let labels = window.wait_for("Why wait here?");
    assert!(has(&labels, "Code (1) · 1 open"));
    let acts = tools.join("acts");
    let told = |window: &mut AgentWindow, expected: &str| {
        window.wait("gh was told", |_| acts.exists());
        window.wait("the buttons are back", |labels| !has(labels, "Working…"));
        assert_eq!(fs::read_to_string(&acts).unwrap(), expected);
        fs::remove_file(&acts).unwrap();
    };
    window.act(|sim| sim.click("Comment on removed line 1: stop();").unwrap());
    window.wait_for("Line comment");
    window.act(|sim| {
        sim.focus("Line comment").unwrap();
        sim.type_text("Keep it").unwrap();
    });
    window.act(|sim| sim.click("Comment").unwrap());
    told(
        &mut window,
        "api repos/o/r/pulls/7/comments --method POST --input -\n{\"body\":\"Keep it\",\"commit_id\":\"abc\",\"path\":\"src/a.rs\",\"line\":1,\"side\":\"LEFT\"}",
    );
    window.wait("the form is gone", |labels| !has(labels, "Line comment"));
    window.act(|sim| sim.click("Resolve").unwrap());
    window.wait("gh was told", |_| acts.exists());
    window.wait("the buttons are back", |labels| !has(labels, "Working…"));
    assert!(fs::read_to_string(&acts).unwrap().contains("resolveReviewThread"));
    fs::remove_file(&acts).unwrap();
    window.act(|sim| sim.click("Collapse src/a.rs").unwrap());
    window.act(|sim| sim.click("Summary").unwrap());
    window.wait_for("Waits first.");
    window.act(|sim| sim.click("Change labels").unwrap());
    window.wait_for("Add bug");
    window.act(|sim| sim.click("Add bug").unwrap());
    told(&mut window, "pr edit 7 --add-label bug\n");
    window.act(|sim| sim.click("Squash and merge").unwrap());
    window.wait_for("Merge pull request #7?");
    window.act(|sim| sim.click("Cancel").unwrap());
    let labels = window.labels();
    assert!(!has(&labels, "Merge pull request #7?"));
    assert!(!tools.join("acts").exists(), "nothing happens before the answer");
    window.act(|sim| {
        sim.click("Choose how to merge").unwrap();
        sim.click("Rebase and merge").unwrap();
    });
    window.act(|sim| sim.click("Rebase and merge").unwrap());
    window.wait_for("Merge pull request #7?");
    window.act(|sim| sim.click("Confirm").unwrap());
    window.wait("gh was told", |_| tools.join("acts").exists());
    window.wait("the buttons are back", |labels| !has(labels, "Working…"));
    assert_eq!(fs::read_to_string(tools.join("acts")).unwrap(), "pr merge 7 --rebase\n");
    fs::remove_file(tools.join("acts")).unwrap();
    window.act(|sim| sim.click("Stack 4, layer 2 of 2").unwrap());
    window.act(|sim| sim.click("Merge stack").unwrap());
    window.wait_for("Merge 1 pull request?");
    window.act(|sim| sim.click("Confirm").unwrap());
    window.wait("gh was told", |_| tools.join("acts").exists());
    window.wait("the buttons are back", |labels| !has(labels, "Working…"));
    assert_eq!(
        fs::read_to_string(tools.join("acts")).unwrap(),
        "api repos/o/r/pulls/7/merge-async --method PUT --input -\n"
    );
    window.act(|sim| sim.click("Back to threads").unwrap());
    window.wait_for("Message New thread");
    crate::provider_programs::TEST_TOOLS.set(None);
}

#[cfg(unix)]
#[test]
fn the_usage_page_opens_beside_settings_and_goes_back() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, r#"read a; read b
echo '{"type":"control_response","response":{"subtype":"success","request_id":"limits","response":{"subscription_type":"pro","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":20}}}}}'
"#);
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.act(|sim| sim.click("Usage").unwrap());
    window.wait_for("Usage metric: Limits");
    window.wait_for("Session: 80% left");
    window.act(|sim| sim.click("Usage providers: All providers").unwrap());
    window.wait_for("Hide Claude");
    window.act(|sim| sim.click("Hide Claude").unwrap());
    window.wait_for("Usage providers: Codex");
    window.wait("Claude's limits are gone", |labels| {
        !labels.iter().any(|label| label.contains("Session: 80% left"))
    });
    window.act(|sim| sim.click("Show all providers").unwrap());
    window.wait_for("Usage providers: All providers");
    window.act(|sim| sim.press(Code::Escape).unwrap());
    window.act(|sim| sim.click("Tokens").unwrap());
    window.wait_for("No activity in this window.");
    window.act(|sim| sim.click("Day").unwrap());
    window.wait_for("Usage breakdown: Day");
    window.act(|sim| sim.click("Cost").unwrap());
    window.wait_for("$0.00");
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(700.0, 500.0)).unwrap();
        sim.scroll(Offset::new(0.0, 3000.0)).unwrap();
        sim.click("Set price").unwrap();
    });
    window.wait_for("Enter a model id, and its input and output prices as numbers.");
    for (field, text) in [("Model id", "my-model"), ("Input price", "2"), ("Output price", "10")] {
        window.act(move |sim| {
            sim.focus(field).unwrap();
            sim.type_text(text).unwrap();
        });
    }
    window.act(|sim| sim.click("Set price").unwrap());
    window.wait_for("$2.00 in · $10.00 out");
    window.act(|sim| sim.click("Remove the price of my-model").unwrap());
    window.wait("the price is gone", |labels| {
        !labels.iter().any(|label| label.contains("my-model"))
    });
    window.act(|sim| sim.click("7 days").unwrap());
    window.wait_for("Usage period: 7 days");
    window.act(|sim| sim.click("Back to threads").unwrap());
    window.wait_for("Message New thread");
}

#[cfg(unix)]
#[test]
fn settings_for_the_clock_sleep_shelves_and_commit_texts_are_kept() {
    use butler::settings::{AutoSettle, TimeFormat, WritingStyle};
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read forever\n");
    window.act(|sim| sim.click("Settings").unwrap());
    window.act(|sim| sim.click("General").unwrap());
    window.act(|sim| {
        sim.click("Time format: System default").unwrap();
        sim.click("24-hour").unwrap();
    });
    window.wait_for("Time format: 24-hour");
    window.act(|sim| sim.click("Keep awake while agents work").unwrap());
    window.act(|sim| sim.click("Threads").unwrap());
    window.act(|sim| {
        sim.click("Auto-settle inactive threads: After 7 days").unwrap();
        sim.click("Never").unwrap();
    });
    window.act(|sim| sim.click("Source control & issues").unwrap());
    window.act(|sim| {
        sim.click("Commit and pull request writing: Repository conventions").unwrap();
        sim.click("Custom instructions").unwrap();
    });
    window.wait_for("Commit and pull request writing: Custom instructions");
    let saved = Profile::new(&window.state).settings().unwrap();
    assert_eq!(saved.time_format, TimeFormat::Hours24);
    assert_eq!(saved.auto_settle, AutoSettle::Never);
    assert_eq!(saved.writing_style, WritingStyle::Custom);
    assert!(!saved.keep_awake);
}

#[cfg(unix)]
#[test]
fn an_issue_is_read_commented_on_and_becomes_a_threads_first_message() {
    use std::os::unix::fs::PermissionsExt;
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"read open
read turn
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"On it."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
read forever
"##,
    );
    let folder = window._folder.0.clone();
    let tools = folder.join("tools");
    fs::create_dir(&tools).unwrap();
    std::os::unix::fs::symlink("/usr/bin/git", tools.join("git")).unwrap();
    let gh = tools.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
PATH=/usr/bin:/bin
here=$(dirname "$0")
one='"number":4,"title":"Queue stops","url":"https://github.com/o/r/issues/4","state":"OPEN","author":{"login":"ann"}'
case "$*" in
"api user"*) echo me ;;
"issue list"*) echo "[{$one}]" ;;
"issue view"*) echo "{$one,\"body\":\"It hangs.\"}" ;;
*) echo "$@" >> "$here/acts"; cat >> "$here/acts" ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    crate::provider_programs::TEST_TOOLS.set(Some(tools.clone()));
    let root = folder.join("work");
    fs::create_dir(&root).unwrap();
    for words in [&["init", "-q"][..], &["remote", "add", "origin", "https://github.com/o/r"]] {
        let git = std::process::Command::new("git").args(words).current_dir(&root).status();
        assert!(git.unwrap().success());
    }
    LocalProjects::new(&window.state).open(&root).unwrap();
    window.reopen();
    window.act(|sim| sim.click("Issues").unwrap());
    window.wait_for("Open issue 4: Queue stops");
    window.act(|sim| sim.click("Saved issue views: Views").unwrap());
    window.wait_for("View name");
    window.act(|sim| {
        sim.focus("View name").unwrap();
        sim.type_text("Open ones").unwrap();
        sim.click("Save view").unwrap();
    });
    window.wait_for("Saved issue views: Open ones");
    window.act(|sim| sim.click("Saved issue views: Open ones").unwrap());
    window.act(|sim| sim.click("Delete view: Open ones").unwrap());
    window.wait_for("Saved issue views: Views");
    window.act(|sim| sim.press(Code::Escape).unwrap());
    window.act(|sim| sim.click("Open issue 4: Queue stops").unwrap());
    window.wait_for("It hangs.");
    window.act(|sim| {
        sim.focus("Issue comment").unwrap();
        sim.type_text("Looking").unwrap();
    });
    window.act(|sim| sim.click("Start thread").unwrap());
    window.wait_for("Message New thread");
    window.act(|sim| {
        sim.focus("Message New thread").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("On it.");
    assert!(!tools.join("acts").exists(), "nothing was posted");
    let store = ThreadStore::new(&window.state);
    let root = root.real_path().unwrap();
    let id = store.history(&Workspace::Local(root)).unwrap()[0].id;
    assert_eq!(
        store.load(id).unwrap().unwrap().prompt,
        "Work on issue #4: Queue stops\nhttps://github.com/o/r/issues/4\n\nIt hangs."
    );
    crate::provider_programs::TEST_TOOLS.set(None);
}

#[cfg(unix)]
#[test]
fn panels_opened_before_the_first_message_stay_with_the_thread() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"read open
read turn
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"On it."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
read forever
"##,
    );
    let root = window._folder.0.join("work");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("notes.txt"), "kept open").unwrap();
    LocalProjects::new(&window.state).open(&root).unwrap();
    window.reopen();
    window.act(|sim| {
        sim.key_down(PRIMARY).unwrap();
        sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP).unwrap();
        sim.key_up(PRIMARY).unwrap();
        sim.type_text("notes").unwrap();
    });
    window.wait_for("Open file: notes.txt");
    window.act(|sim| sim.press(Code::Enter).unwrap());
    window.wait_for("Edit file: notes.txt");
    window.act(|sim| sim.click("Toggle terminal drawer").unwrap());
    window.wait_for("Terminal drawer input");
    window.act(|sim| {
        sim.focus("Message New thread").unwrap();
        sim.type_text("go").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("On it.");
    let labels = window.labels();
    assert!(has(&labels, "Edit file: notes.txt"), "{labels:?}");
    assert!(has(&labels, "Terminal drawer input"), "{labels:?}");
    // The project's next thread starts without them.
    window.act(|sim| sim.click("New thread").unwrap());
    window.wait("an empty new thread", |labels| {
        has(labels, "Message New thread") && !has(labels, "Edit file: notes.txt")
    });
}

#[cfg(unix)]
#[test]
fn a_theme_file_and_fonts_are_chosen_in_settings() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read forever\n");
    let file = window._folder.0.join("dusk.json");
    fs::write(
        &file,
        r##"{"version":1,"name":"Dusk","appearance":"light","colors":{"canvas":"#fff0e0"}}"##,
    )
    .unwrap();
    window.act(|sim| {
        sim.click("Settings").unwrap();
        sim.click("Appearance").unwrap();
    });
    window.act(|sim| sim.click("Light theme: T3 Code").unwrap());
    window.act(|sim| sim.click("Ocean").unwrap());
    window.wait_for("Light theme: Ocean");
    let ocean = theme::rgba(252, 252, 252, 255);
    assert_ne!(ocean, Color::rgba(252, 252, 252, 255));
    window.act(|sim| {
        sim.focus("/path/to/theme.json").unwrap();
        sim.type_text("/nowhere.json").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait("what went wrong", |labels| {
        labels.iter().any(|label| label.starts_with("Could not read the theme file"))
    });
    window.act(move |sim| {
        for _ in 0.."/nowhere.json".len() {
            sim.press(Code::Backspace).unwrap();
        }
        sim.type_text(file.to_str().unwrap()).unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("Light theme: Dusk");
    assert_eq!(theme::rgba(252, 252, 252, 255), Color::rgba(255, 240, 224, 255));
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(700.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 500.0)).unwrap();
    });
    window.act(|sim| sim.click("Prompt font size: 14 px").unwrap());
    window.act(|sim| sim.click("16 px").unwrap());
    window.wait_for("Prompt font size: 16 px");
    assert_eq!(typography::prompt_size(), 16.0);
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(700.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, -2000.0)).unwrap();
    });
    window.act(|sim| {
        sim.scroll(Offset::new(0.0, 150.0)).unwrap();
    });
    window.act(|sim| {
        sim.click("Contrast: 100%").unwrap();
    });
    window.act(|sim| sim.click("150%").unwrap());
    window.wait_for("Contrast: 150%");
    let settings = Profile::new(&window.state).settings().unwrap();
    assert_eq!(settings.contrast, 150);
    theme::set_contrast(100);
    assert_eq!((settings.light_theme.as_str(), settings.prompt_font_size), ("dusk", 16));
    theme::set_colors(None);
    typography::choose(&butler::settings::Settings::default());
}

#[cfg(unix)]
#[test]
fn a_second_account_with_variables_is_added_and_used_by_a_thread() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        "read turn\necho \"$CLAUDE_CONFIG_DIR|$TOKEN\" >> used\nread forever\n",
    );
    window.act(|sim| sim.click("Settings").unwrap());
    window.wait_for("Select Claude");
    window.act(|sim| sim.click("Select Claude").unwrap());
    window.wait_for("Add account");
    window.act(|sim| {
        sim.focus("New account's name").unwrap();
        sim.type_text("Work").unwrap();
    });
    window.act(|sim| sim.click("Add account").unwrap());
    window.wait_for("Work");
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(900.0, 400.0)).unwrap();
        sim.scroll(Offset::new(0.0, 900.0)).unwrap();
    });
    window.wait_for("Environment variables");
    // The rest is further down the page around the card.
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(900.0, 400.0)).unwrap();
        sim.scroll(Offset::new(0.0, 900.0)).unwrap();
    });
    window.wait_for("New variable");
    window.act(|sim| {
        sim.focus("New variable").unwrap();
        sim.type_text("TOKEN").unwrap();
    });
    window.act(|sim| sim.click("Add variable").unwrap());
    window.wait("what is wrong is said", |labels| {
        labels.iter().any(|label| label.starts_with("Write it as NAME=value"))
    });
    window.act(|sim| {
        sim.focus("New variable").unwrap();
        for _ in 0..5 {
            sim.press(Code::Backspace).unwrap();
            sim.press(Code::Delete).unwrap();
        }
        sim.type_text("TOKEN=secret").unwrap();
    });
    window.act(|sim| sim.click("Add variable").unwrap());
    let labels = window.wait_for("Remove TOKEN");
    assert!(!labels.iter().any(|label| label.contains("secret")));
    window.reopen();
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Claude Opus 5.5, Medium");
    window.act(|sim| sim.click("Claude Opus 5.5, Medium").unwrap());
    window.labels();
    // The menu's labels end where the message box does (IG-018), so this
    // points at the account named "Work".
    window.act(|sim| sim.click_at(Offset::new(862.0, 30.0)).unwrap());
    window.send("Message New thread", "Hello");
    let used = window._folder.0.join("used");
    window.wait("the agent ran", |_| used.exists());
    let used = fs::read_to_string(used).unwrap();
    assert!(used.contains("/profile/accounts/claude-") && used.trim().ends_with("|secret"));
}

#[cfg(unix)]
#[test]
fn a_scheduled_task_is_added_and_starts_a_thread() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        "read open\nread turn\necho \"$turn\" >> used\nread forever\n",
    );
    window.act(|sim| sim.click("Settings").unwrap());
    window.wait_for("Scheduled tasks");
    window.act(|sim| sim.click("Scheduled tasks").unwrap());
    window.wait_for("New scheduled task");
    window.act(|sim| sim.click("Add scheduled task").unwrap());
    window.wait_for("Give the task a name and a prompt.");
    for (field, text) in [("Task name", "Nightly"), ("Task prompt", "Tidy the notes")] {
        window.act(move |sim| {
            sim.focus(field).unwrap();
            sim.type_text(text).unwrap();
        });
    }
    window.act(|sim| sim.click("Repeating").unwrap());
    window.wait_for("Minutes between runs");
    window.act(|sim| sim.click("One thread, continuing the conversation").unwrap());
    window.act(|sim| sim.click("Add scheduled task").unwrap());
    window.wait_for("Edit Nightly");
    window.act(|sim| sim.click("Edit Nightly").unwrap());
    window.wait_for("Save scheduled task");
    window.act(|sim| {
        sim.focus("Task name").unwrap();
        sim.type_text("Tidy ").unwrap();
    });
    window.act(|sim| sim.click("Save scheduled task").unwrap());
    window.wait("the new name", |labels| {
        labels.iter().any(|label| label.contains("Edit ") && label.contains("Tidy"))
    });
    window.wait_for("Add scheduled task");
    let used = window._folder.0.join("used");
    let runs = || {
        fs::read_to_string(&used).map_or(0, |used| used.matches("Tidy the notes").count())
    };
    assert_eq!(runs(), 0, "nothing runs before its time");

    // The hour is over: the clock starts it with nobody pressing anything.
    let file = window.state.join("scheduled-tasks.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    saved[0]["next"] = "2026-01-01T00:00:00Z".into();
    fs::write(&file, saved.to_string()).unwrap();
    window.reopen();
    window.wait("the agent ran", |_| runs() > 0);
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait("the thread is listed", |labels| {
        labels.iter().any(|label| label.contains("Tidy the notes"))
    });
    assert_eq!(runs(), 1);
    let after = fs::read_to_string(&file).unwrap();
    assert!(!after.contains("2026-01-01T00:00:00Z") && after.contains("\"last\": \"2"));

    // The second run joins the first one's thread.
    window.act(|sim| sim.click("Settings").unwrap());
    window.act(|sim| sim.click("Scheduled tasks").unwrap());
    window.act(|sim| sim.click("Run now").unwrap());
    let mut thread = None;
    window.wait("the run waits in the thread", |_| {
        let after: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        thread = after[0]["thread"].as_str().map(str::to_owned);
        thread.is_some()
    });
    let threads = ThreadStore::new(&window.state).listed(&[Workspace::Scratch]).unwrap();
    assert_eq!(threads.len(), 1);
    window.act(|sim| sim.click("Back to workspace").unwrap());
    window.wait_for("Open thread: Tidy the notes");
    window.act(|sim| sim.click("Open thread: Tidy the notes").unwrap());
    window.wait_for("Edit queued message");
}

#[cfg(unix)]
#[test]
fn a_thread_is_marked_unread_kept_open_and_deleted_after_a_question() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read turn\nread forever\n");
    let store = ThreadStore::new(&window.state);
    let id = uuid::Uuid::new_v4();
    butler::scratch::ScratchWorkspaces::new(&window.state)
        .prepare(id, "2026-11-24", "Old thread")
        .unwrap();
    store
        .save(&Conversation {
            id,
            workspace: Workspace::Scratch,
            prompt: "Old thread".into(),
            reply: "Fine.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        })
        .unwrap();
    window.reopen();
    window.act(|sim| sim.click("Start without a project").unwrap());
    let open_menu = |window: &mut AgentWindow| {
        window.wait_for("Open thread: Old thread");
        window.act(|sim| {
            sim.focus("Open thread: Old thread").unwrap();
            sim.press(Code::ContextMenu).unwrap();
        });
        window.wait_for("Delete thread");
    };
    open_menu(&mut window);
    window.act(|sim| sim.click("Mark unread").unwrap());
    window.wait("the mark is saved", |_| store.places().unwrap()[&id].unread);
    open_menu(&mut window);
    window.act(|sim| sim.click("Auto-settle behavior").unwrap());
    window.wait_for("Never");
    window.act(|sim| sim.click("Never").unwrap());
    window.wait("it stays open", |_| store.places().unwrap()[&id].stays);
    window.act(|sim| sim.click("Open thread: Old thread").unwrap());
    window.wait("opening it clears the mark", |_| !store.places().unwrap()[&id].unread);
    open_menu(&mut window);
    window.act(|sim| sim.click("Delete thread").unwrap());
    window.wait_for("Confirm");
    assert!(store.load(id).unwrap().is_some());
    window.act(|sim| sim.click("Confirm").unwrap());
    window.wait("it is gone", |_| store.load(id).unwrap().is_none());
    let labels = window.labels();
    assert!(!labels.iter().any(|label| label.contains("Old thread") || label.contains("Undo")));
}

// Butler finds servers through /proc.
#[cfg(target_os = "linux")]
#[test]
fn a_server_that_the_agent_started_is_listed_and_can_be_stopped() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        "read open\nread turn\n(cd \"$HOME\"; exec setsid python3 -m http.server 0) >/dev/null 2>&1 &\necho $! > server\nread forever\n",
    );
    let root = window._folder.0.join("work");
    fs::create_dir(&root).unwrap();
    LocalProjects::new(&window.state).open(&root).unwrap();
    window.reopen();
    window.wait_for("Claude Opus 5.5, Medium");
    window.send("Message New thread", "Serve it");
    let labels = window.wait("the server is listed", |labels| {
        labels.iter().any(|label| label.starts_with("Open localhost:"))
    });
    let stop = labels
        .iter()
        .find(|label| label.starts_with("Stop localhost:"))
        .unwrap()
        .clone();
    window.act(move |sim| sim.click(&stop).unwrap());
    window.wait("it is gone", |labels| {
        !labels.iter().any(|label| label.starts_with("Open localhost:"))
    });
}

#[cfg(unix)]
fn chord(sim: &Simulation, held: &[Code], key: Code) {
    for code in held {
        sim.key_down(*code).unwrap();
    }
    sim.press(key).unwrap();
    for code in held.iter().rev() {
        sim.key_up(*code).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_prompt_is_stashed_listed_restored_and_kept_over_a_restart() {
    const NEW: &str = "Message New thread";
    let stash = |window: &mut AgentWindow| {
        window.act(|sim| {
            sim.focus(NEW).unwrap();
            chord(&sim, &[PRIMARY], Code::KeyS);
        });
    };
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read open");
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    for text in ["First idea", "Second idea"] {
        window.act(move |sim| {
            sim.focus(NEW).unwrap();
            sim.type_text(text).unwrap();
        });
        stash(&mut window);
    }
    window.wait_for("Stashed prompts: 2. Open stash.");

    window.reopen();
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Stashed prompts: 2. Open stash.");
    // With nothing written and two to choose from, the shortcut lists them.
    stash(&mut window);
    let labels = window.wait_for("Restore stashed prompt: First idea");
    assert!(has(&labels, "Restore stashed prompt: Second idea"));
    window.act(|sim| {
        sim.press(Code::ArrowDown).unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("Stashed prompts: 1. Open stash.");
    // The first one is back in the box, and goes away again.
    stash(&mut window);
    window.wait_for("Stashed prompts: 2. Open stash.");
    window.act(|sim| sim.click("Stashed prompts: 2. Open stash.").unwrap());
    window.wait_for("Restore stashed prompt: First idea");
    window.act(|sim| chord(&sim, &[PRIMARY], Code::Backspace));
    window.wait("one is deleted", |labels| {
        !has(labels, "Restore stashed prompt: First idea")
            && has(labels, "Restore stashed prompt: Second idea")
    });
    window.act(|sim| sim.press(Code::Escape).unwrap());
    window.wait_for("Stashed prompts: 1. Open stash.");
    // The only one comes straight back.
    stash(&mut window);
    window.wait("nothing is left in the stash", |labels| {
        !labels.iter().any(|label| label.starts_with("Stashed prompts"))
    });
}

#[cfg(unix)]
#[test]
fn a_queued_message_returns_to_the_box_and_a_thread_starts_in_the_background() {
    let mut window = AgentWindow::new(
        butler::profile::Provider::Claude,
        r##"read open
read turn
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Busy."}]}}'
while [ ! -e go ]; do sleep 0.02; done
echo '{"type":"result","subtype":"success","is_error":false,"result":"Busy."}'
read turn
echo "$turn" > second
"##,
    );
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Submit message");
    window.act(|sim| {
        sim.focus("Message New thread").unwrap();
        sim.type_text("Behind").unwrap();
        chord(&sim, &[PRIMARY], Code::Enter);
    });
    let labels = window.wait_for("Open thread: Behind");
    assert!(has(&labels, "Message New thread"), "a new thread stays open");
    window.act(|sim| sim.click("Open thread: Behind").unwrap());
    window.wait_for("Busy.");
    window.send("Message Behind", "Later");
    let labels = window.wait_for("Edit queued message");
    assert!(!has(&labels, "Send queued message now"), "Claude cannot take it");
    window.act(|sim| {
        sim.focus("Message Behind").unwrap();
        chord(&sim, &[Code::AltLeft], Code::ArrowUp);
    });
    window.wait("the message is no longer queued", |labels| {
        !has(labels, "Edit queued message")
    });
    window.act(|sim| {
        sim.type_text(" today").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("Edit queued message");
    fs::write(window._folder.0.join("go"), "").unwrap();
    let folder = window._folder.0.clone();
    window.wait("the edited message", |_| {
        fs::read_to_string(folder.join("second")).is_ok_and(|sent| sent.contains("Later today"))
    });
}

#[cfg(unix)]
#[test]
fn shortcuts_open_and_steer_the_usage_page_but_not_while_a_price_is_typed() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read open");
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Message New thread");
    window.act(|sim| chord(&sim, &[PRIMARY], Code::KeyU));
    window.wait_for("Usage metric: Limits");
    window.act(|sim| sim.press(Code::KeyC).unwrap());
    window.wait_for("Usage metric: Cost");
    window.act(|sim| chord(&sim, &[PRIMARY, Code::ShiftLeft], Code::Digit2));
    window.wait_for("Usage period: 7 days");
    window.act(|sim| {
        sim.focus("Model id").unwrap();
        sim.press(Code::KeyT).unwrap();
    });
    assert!(has(&window.labels(), "Usage metric: Cost"));
    window.act(|sim| sim.click("Back to threads").unwrap());
    window.wait_for("Message New thread");
    window.act(|sim| sim.press(Code::KeyT).unwrap());
    window.act(|sim| chord(&sim, &[PRIMARY], Code::KeyU));
    window.wait_for("Usage metric: Cost");
}

#[cfg(unix)]
#[test]
fn a_command_shows_what_is_left_of_the_plan_over_the_message_box() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, r#"read a; read b
echo '{"type":"control_response","response":{"subtype":"success","request_id":"limits","response":{"subscription_type":"pro","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":20}}}}}'
"#);
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Message New thread");
    window.act(|sim| {
        sim.focus("Message New thread").unwrap();
        sim.type_text("/usage").unwrap();
    });
    window.wait_for("/usage-limits");
    window.act(|sim| sim.press(Code::Enter).unwrap());
    window.wait_for("Session: 80% left");
    window.act(|sim| sim.click("Dismiss usage limits").unwrap());
    window.wait("the limits are gone", |labels| {
        !labels.iter().any(|label| label.contains("Session: 80% left"))
    });
}

#[cfg(unix)]
#[test]
fn a_theme_is_made_of_two_colors_and_worn_at_once() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read forever\n");
    window.act(|sim| sim.click("Settings").unwrap());
    window.act(|sim| sim.click("Appearance").unwrap());
    window.wait_for("Make theme");
    for (field, text) in [("Theme name", "Dusk"), ("Background, like #101418", "#101418"), ("Accent, like #ff8800", "orange-ish")] {
        window.act(move |sim| {
            sim.focus(field).unwrap();
            sim.type_text(text).unwrap();
        });
    }
    window.act(|sim| sim.click("Make theme").unwrap());
    window.wait_for("“orange-ish” is not a color. Type one like #1b4ed8.");
    window.act(|sim| {
        sim.focus("Accent, like #ff8800").unwrap();
        for _ in 0.."orange-ish".len() {
            sim.press(Code::Backspace).unwrap();
        }
        sim.type_text("orange").unwrap();
    });
    window.act(|sim| sim.click("Make theme").unwrap());
    window.wait_for("Dark theme: Dusk");
    assert_eq!(Profile::new(&window.state).settings().unwrap().dark_theme, "dusk");
}

#[cfg(unix)]
#[test]
fn a_theme_is_found_online_worn_and_its_colors_edited() {
    use sha2::Digest as _;
    use std::io::{BufRead as _, Write as _};
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [
        ("extension/package.json", r#"{"name":"night","publisher":"ann","version":"1.0.0","contributes":{"themes":[{"label":"Night Sky","uiTheme":"vs-dark","path":"./night.json"}]}}"#),
        ("extension/night.json", r##"{"colors":{"editor.background":"#101418"}}"##),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    let package = zip.finish().unwrap().into_inner();
    let sum = sha2::Sha256::digest(&package).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let facts = format!(
        r#"{{"namespace":"ann","name":"night","version":"1.0.0","displayName":"Night Themes","license":"MIT","downloadCount":12,"files":{{"download":"{address}/vsix","sha256":"{address}/sum"}}}}"#
    );
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
            let asked = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
            let body: &[u8] = match asked.split([' ', '?']).nth(1).unwrap() {
                "/api/-/search" => br#"{"extensions":[{"namespace":"ann","name":"night"}]}"#,
                "/api/ann/night" => facts.as_bytes(),
                "/vsix" => &package,
                _ => sum.as_bytes(),
            };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        }
    });
    crate::preferences::TEST_STORE.set(Some(butler::theme_search::Store::at(&address)));
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "read forever\n");
    crate::preferences::TEST_STORE.set(None);
    window.act(|sim| sim.click("Settings").unwrap());
    window.act(|sim| sim.click("Appearance").unwrap());
    window.wait_for("Find a theme");
    window.act(|sim| {
        sim.click("Color scheme: System").unwrap();
        sim.click("Dark").unwrap();
    });
    window.act(|sim| {
        sim.focus("Search VS Code themes").unwrap();
        sim.type_text("night").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("ann · MIT · 12 downloads");
    window.act(|sim| sim.click("Add Night Themes").unwrap());
    window.wait_for("Dark theme: Night Sky");
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(800.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 500.0)).unwrap();
        sim.click("Edit colors").unwrap();
    });
    window.wait_for("Accent");
    window.act(|sim| {
        sim.focus("Accent").unwrap();
        for _ in 0.."#rrggbb".len() {
            sim.press(Code::Backspace).unwrap();
        }
        sim.type_text("orange").unwrap();
    });
    window.act(|sim| {
        sim.move_mouse_to(Offset::new(800.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 500.0)).unwrap();
        sim.click("Save theme").unwrap();
    });
    let file = window.state.join("themes/night-sky.json");
    window.wait("the theme is saved", |_| fs::read_to_string(&file).unwrap().contains("orange"));
    let kept = fs::read_to_string(&file).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["colors"]["accent"], "orange");
    assert_eq!(kept["colors"]["canvas"], "#101418");
}

/// A server that runs on this computer for one test, with an agent of its own.
#[cfg(unix)]
struct TestServer {
    folder: PathBuf,
    port: u16,
    running: Option<(tokio::task::JoinHandle<()>, std::sync::Arc<butler_server::Hub>)>,
}

#[cfg(unix)]
impl TestServer {
    fn new(folder: &Path, agent: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let folder = folder.join("server");
        fs::create_dir_all(folder.join("programs")).unwrap();
        fs::create_dir_all(folder.join("shop")).unwrap();
        let program = folder.join("programs/claude");
        fs::write(&program, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{agent}")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let git = which::which("git").unwrap();
        std::os::unix::fs::symlink(git, folder.join("programs/git")).unwrap();
        let mut server = Self { folder, port: 0, running: None };
        server.start();
        server
    }

    fn store(&self) -> butler_server::Store {
        butler_server::Store::open(&self.folder.join("data")).unwrap()
    }

    fn start(&mut self) {
        let store = self.store();
        store.add_project(&self.folder.join("shop"), None).unwrap();
        let programs = butler::agent::program::Programs::only_in(&self.folder.join("programs"));
        let runtime = butler::agent::session::runtime().unwrap();
        let (data, port) = (self.folder.join("data"), self.port);
        let (task, hub, port) = runtime.block_on(async move {
            let hub = butler_server::Hub::start(store, programs, &data).unwrap();
            // After a restart another test can have the port for a moment.
            let mut tries = 0;
            let listener = loop {
                match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                    Ok(listener) => break listener,
                    Err(problem) if tries == 50 => panic!("{problem}"),
                    Err(_) => tries += 1,
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            };
            let port = listener.local_addr().unwrap().port();
            let app = butler_server::router(hub.clone(), "Home server");
            (tokio::spawn(async move { butler_server::serve(listener, app).await.unwrap() }), hub, port)
        });
        self.port = port;
        self.running = Some((task, hub));
    }

    fn stop(&mut self) {
        let (task, hub) = self.running.take().unwrap();
        butler::agent::session::runtime().unwrap().block_on(async move {
            task.abort();
            let _ = task.await;
            hub.stop().await;
        });
    }

    fn code(&self) -> String {
        self.store().new_code(butler_server::store::now()).unwrap()
    }
}

/// The desktop app has no agent of its own here, so all work is the server's.
#[cfg(unix)]
#[test]
fn a_server_does_the_work_and_carries_on_while_the_app_is_closed() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "exit 1");
    fs::remove_file(window._folder.0.join("fake-agent")).unwrap();
    let mut server = TestServer::new(
        &window._folder.0,
        r##"read open
while read turn; do
pwd >> ../data/folders
echo '{"type":"system","subtype":"init","session_id":"native-1"}'
echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t1","input":{"command":"ls -la"}}}'
read answer
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Started on it."}]}}'
while [ ! -e ../go ]; do sleep 0.05; done
rm ../go
echo '{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"The shop is ready."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"done"}'
done
"##,
    );
    // A project of this computer stays the thread's place in the list.
    window.act(|sim| sim.click("Settings").unwrap());
    window.act(|sim| sim.click("Environments").unwrap());
    window.wait_for("Add a server");
    let (address, code) = (format!("127.0.0.1:{}", server.port), server.code());
    window.act(|sim| {
        sim.focus("Server address").unwrap();
        sim.type_text("127.0.0.1:1").unwrap();
        sim.focus("Pairing code").unwrap();
        sim.type_text("WRNG-CODE").unwrap();
        sim.click("Connect").unwrap();
    });
    window.wait("why it did not connect", |labels| {
        labels.iter().any(|label| label.starts_with("Could not reach the server"))
    });
    window.act(move |sim| {
        for (field, text) in [("Server address", address), ("Pairing code", code)] {
            sim.focus(field).unwrap();
            for _ in 0..20 {
                sim.press(Code::Backspace).unwrap();
            }
            sim.type_text(&text).unwrap();
        }
        sim.click("Connect").unwrap();
    });
    window.wait_for("Home server");
    window.wait_for("Projects: shop");
    window.wait_for("Agent device");
    #[expect(clippy::items_after_statements)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(window.state.join("servers.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    window.act(|sim| sim.press(Code::Escape).unwrap());
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Runs on: This computer");
    window.act(|sim| sim.click("Runs on: This computer").unwrap());
    window.wait_for("Home server · shop");
    window.act(|sim| sim.click("Home server · shop").unwrap());
    window.wait_for("Submit message");
    window.send("Message New thread", "Set up the shop");
    window.wait_for("ls -la");
    window.act(|sim| sim.click("Approve").unwrap());
    window.wait_for("Started on it.");

    // The agent finishes while no app is there to see it.
    window.app = AgentWindow::open(&window._folder.0.join("nobody"));
    fs::write(server.folder.join("go"), "").unwrap();
    let started = std::time::Instant::now();
    while server.store().threads().unwrap()[0].running {
        assert!(started.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
    window.reopen();
    window.wait_for("Open thread: Set up the shop");
    window.act(|sim| sim.click("Open thread: Set up the shop").unwrap());
    window.wait_for("The shop is ready.");
    let ran = fs::read_to_string(server.folder.join("data/folders")).unwrap();
    assert!(ran.trim_end().ends_with("server/shop"), "{ran}");
    assert_eq!(
        window.conversation().reply,
        "Started on it.\n\nThe shop is ready."
    );

    // A message goes out twice only in transit: the server ran it once.
    fs::write(server.folder.join("go"), "").unwrap();
    window.send("Message Set up the shop", "And the till?");
    window.wait_for("Approve");
    window.act(|sim| sim.click("Approve").unwrap());
    window.wait("the second answer", |labels| {
        labels.iter().filter(|label| *label == "The shop is ready.").count() == 2
    });
    let ran = fs::read_to_string(server.folder.join("data/folders")).unwrap();
    assert_eq!(ran.lines().count(), 2);

    // Written while the server is away, and the app is closed before it is back.
    server.stop();
    window.send("Message Set up the shop", "And the sign?");
    window.wait("the lost server", |labels| {
        labels.iter().any(|label| label.starts_with("Trying to reach it again"))
    });
    window.app = AgentWindow::open(&window._folder.0.join("nobody"));
    server.start();
    window.reopen();
    // Nobody opens the thread.
    window.wait("the message on the server", |_| {
        fs::read_to_string(server.folder.join("data/folders"))
            .is_ok_and(|ran| ran.lines().count() == 3)
    });
}

/// Pair through Settings, and stay on that page.
#[cfg(unix)]
fn pair_in_settings(window: &mut AgentWindow, server: &TestServer) {
    window.act(|sim| sim.click("Settings").unwrap());
    window.act(|sim| sim.click("Environments").unwrap());
    window.wait_for("Add a server");
    let (address, code) = (format!("127.0.0.1:{}", server.port), server.code());
    window.act(move |sim| {
        sim.focus("Server address").unwrap();
        sim.type_text(&address).unwrap();
        sim.focus("Pairing code").unwrap();
        sim.type_text(&code).unwrap();
        sim.click("Connect").unwrap();
    });
    window.wait_for("Projects: shop");
}

#[cfg(unix)]
#[test]
fn a_second_app_opens_the_first_ones_thread_and_can_take_its_access_away() {
    let agent = r##"read open
while read turn; do
echo '{"type":"system","subtype":"init","session_id":"native-1"}'
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Swept the floor."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"done"}'
done
"##;
    let mut first = AgentWindow::new(butler::profile::Provider::Claude, "exit 1");
    let server = TestServer::new(&first._folder.0, agent);
    pair_in_settings(&mut first, &server);
    first.act(|sim| sim.press(Code::Escape).unwrap());
    first.act(|sim| sim.click("Start without a project").unwrap());
    first.wait_for("Runs on: This computer");
    first.act(|sim| sim.click("Runs on: This computer").unwrap());
    first.wait_for("Home server · shop");
    first.act(|sim| sim.click("Home server · shop").unwrap());
    first.wait_for("Submit message");
    first.send("Message New thread", "Sweep the shop");
    first.wait_for("Swept the floor.");

    let mut second = AgentWindow::new(butler::profile::Provider::Claude, "exit 1");
    pair_in_settings(&mut second, &server);
    second.wait_for("Open Sweep the shop here");
    second.act(|sim| sim.click("Open Sweep the shop here").unwrap());
    second.wait("the thread to leave the list", |labels| {
        !has(labels, "Open Sweep the shop here")
    });
    second.wait_for("Take away access from Agent device");
    second.act(|sim| sim.click("Take away access from Agent device").unwrap());
    second.act(|sim| sim.press(Code::Escape).unwrap());
    second.act(|sim| sim.click("Start without a project").unwrap());
    second.wait_for("Open thread: Sweep the shop");
    second.act(|sim| sim.click("Open thread: Sweep the shop").unwrap());
    second.wait_for("Swept the floor.");
    second.send("Message Sweep the shop", "And the stairs?");
    second.wait("a second answer", |labels| {
        labels.iter().filter(|label| *label == "Swept the floor.").count() == 2
    });
    // The first one is out, and says so.
    first.wait("no access", |labels| {
        labels.iter().any(|label| label.starts_with("No access"))
    });
    assert_eq!(server.store().devices().unwrap().len(), 1);
}

/// Files, changes, Git and the terminal of a server's project, in an app that
/// has nothing of it on its own computer.
#[cfg(unix)]
#[test]
fn a_servers_project_is_worked_on_in_the_panels() {
    let mut window = AgentWindow::new(butler::profile::Provider::Claude, "exit 1");
    let mut server = TestServer::new(
        &window._folder.0,
        r##"case "$*" in *--json-schema*)
cat > /dev/null
echo '{"type":"result","is_error":false,"result":"","structured_output":{"subject":"Say when it opens","body":"","branch":"hours"}}'
exit;; esac
read open
while read turn; do
echo '{"type":"system","subtype":"init","session_id":"native-1"}'
printf 'Opens at nine.\n' > hours.txt
echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Wrote `hours.txt`."}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"done"}'
done
"##,
    );
    let shop = server.folder.join("shop");
    let git = |arguments: &[&str]| {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=Fixture", "-c", "user.email=f@example.com"])
            .args(arguments)
            .current_dir(&shop)
            .output()
            .unwrap();
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    fs::write(shop.join("README.md"), "# The shop\n").unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "f@example.com"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "First"]);
    server.stop();
    server.start();
    pair_in_settings(&mut window, &server);
    window.act(|sim| sim.press(Code::Escape).unwrap());
    window.act(|sim| sim.click("Start without a project").unwrap());
    window.wait_for("Runs on: This computer");
    window.act(|sim| sim.click("Runs on: This computer").unwrap());
    window.wait_for("Home server · shop");
    window.act(|sim| sim.click("Home server · shop").unwrap());
    window.wait_for("Submit message");
    window.send("Message New thread", "When does it open?");
    window.wait("the answer", |labels| {
        labels.iter().any(|label| label.contains("hours.txt"))
    });
    // What the agent wrote can be committed, and the server's Git has it.
    window.wait_for("Commit");
    window.act(|sim| sim.click("Changes").unwrap());
    window.wait("the changed file", |labels| {
        labels.iter().any(|label| label.contains("hours.txt") && !label.starts_with("Wrote"))
    });
    window.act(|sim| sim.click("Expand hours.txt").unwrap());
    window.wait("the added line", |labels| {
        labels.iter().any(|label| label.contains("Opens at nine."))
    });
    window.act(|sim| sim.click("Open hours.txt").unwrap());
    window.wait_for("Edit file: hours.txt");
    window.act(|sim| {
        sim.focus("Edit file: hours.txt").unwrap();
        sim.type_text("Daily. ").unwrap();
    });
    let hours = shop.join("hours.txt");
    window.wait("the edit on the server", |_| {
        fs::read_to_string(&hours).unwrap().contains("Daily. ")
    });
    window.act(|sim| sim.click("Toggle right panel").unwrap());

    // The terminal is the server's, in its own folder.
    window.act(|sim| sim.click("Toggle terminal drawer").unwrap());
    window.wait_for("Terminal drawer input");
    let type_line = |line: &'static str| {
        move |sim: Simulation| {
            sim.focus("Terminal drawer input").unwrap();
            for letter in line.chars() {
                let key = KeyboardKey::Character(letter.to_string());
                sim.press_key(key, Code::KeyA).unwrap();
            }
            sim.press(Code::Enter).unwrap();
        }
    };
    window.act(type_line("echo in-$(basename \"$PWD\")"));
    window.wait("the server's folder", |labels| {
        labels.iter().any(|label| label.starts_with("in-shop"))
    });

    // It goes on while the app is closed, and is there again.
    window.act(type_line("read word; echo got-$word"));
    window.reopen();
    window.wait_for("Open thread: When does it open?");
    window.act(|sim| sim.click("Open thread: When does it open?").unwrap());
    window.wait_for("Connected");
    window.wait_for("Commit");
    window.act(|sim| sim.click("Toggle terminal drawer").unwrap());
    window.wait("the earlier output", |labels| {
        labels.iter().any(|label| label.starts_with("in-shop"))
    });
    window.act(type_line("milk"));
    window.wait("the answer of the same shell", |labels| {
        labels.iter().any(|label| label.starts_with("got-milk"))
    });

    // The server's own agent writes the message.
    window.act(|sim| sim.click("Commit").unwrap());
    window.wait("the commit", |labels| {
        labels.iter().any(|label| label.starts_with("Committed "))
    });
    assert_eq!(git(&["log", "-1", "--format=%s"]), "Say when it opens\n");
    assert_eq!(git(&["status", "--porcelain"]), "");

    // A branch that is made here is the server's too.
    window.act(|sim| sim.click("Branch: main").unwrap());
    window.wait_for("main");
    window.act(|sim| {
        sim.type_text("winter hours").unwrap();
        sim.press(Code::Enter).unwrap();
    });
    window.wait_for("Branch: winter-hours");
    assert_eq!(git(&["branch", "--show-current"]), "winter-hours\n");

    // What changed while the server was away is read again.
    server.stop();
    window.wait("the lost server", |labels| {
        labels.iter().any(|label| label.starts_with("Trying to reach it again"))
    });
    fs::write(shop.join("closed.md"), "On Sundays.\n").unwrap();
    server.start();
    window.wait("the new change", |labels| {
        labels.iter().any(|label| label.starts_with("Docs: 1 added"))
    });
    window.wait("the end of the old shell", |labels| {
        labels.iter().any(|label| label.contains("no longer open on the server"))
    });
}
