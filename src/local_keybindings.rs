//! Observe the owner profile's keybinding file; Settings and hardware keys
//! consume the same validated snapshot. File observation grants no write scope.
use butler::{
    keybindings::{Rule, command_options},
    profile::Profile,
};
use incular::{prelude::*, runtime::RuntimeSpawner};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::{cell::Cell, fs, io, rc::Rc, time::Duration};

const DEBOUNCE: Duration = Duration::from_millis(100);

fn load(profile: &Profile) -> io::Result<Vec<Rule>> {
    match profile
        .keybinding_config(&|command| command_options().iter().any(|(id, _)| *id == command))
    {
        Ok(document) => Ok(document.custom_rules().cloned().collect()),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

#[derive(Clone)]
pub(crate) struct LocalKeybindings {
    profile: Option<Profile>,
    custom: Signal<Rc<Vec<Rule>>>,
    installed: Rc<Cell<bool>>,
}

impl LocalKeybindings {
    pub(crate) fn new(profile: Option<&Profile>) -> Self {
        Self {
            profile: profile.cloned(),
            custom: Signal::new(Rc::new(
                profile
                    .and_then(|profile| load(profile).ok())
                    .unwrap_or_default(),
            )),
            installed: Rc::new(Cell::new(false)),
        }
    }

    pub(crate) fn custom(&self) -> Rc<Vec<Rule>> {
        self.custom.get()
    }

    pub(crate) fn custom_untracked(&self) -> Rc<Vec<Rule>> {
        self.custom.get_untracked()
    }

    pub(crate) fn install(&self, cx: &BuildContext) {
        let Some(profile) = self.profile.clone() else {
            return;
        };
        if self.installed.replace(true) {
            return;
        }
        let custom = self.custom.clone();
        cx.spawn_into(
            async move {
                tokio::task::spawn_blocking(move || {
                    let source = Source::new(profile).ok()?;
                    // Observe first, then re-read to close the gap before startup.
                    let initial = load(&source.profile);
                    Some((source, initial))
                })
                .await
                .ok()
                .flatten()
            },
            move |result, runtime| {
                if let Ok(Some((source, initial))) = result {
                    publish(&custom, initial);
                    arm(runtime.spawner(), source, custom);
                }
            },
        );
    }
}

fn publish(signal: &Signal<Rc<Vec<Rule>>>, result: io::Result<Vec<Rule>>) {
    // Permission/I/O errors retain the last good snapshot. Invalid syntax
    // explicitly falls back to factory bindings, just as a cold start does.
    if let Ok(rules) = result
        && signal.get_untracked().as_ref() != &rules
    {
        signal.set(Rc::new(rules));
    }
}

struct Source {
    _watcher: RecommendedWatcher,
    events: async_channel::Receiver<()>,
    profile: Profile,
}

impl Source {
    fn new(profile: Profile) -> notify::Result<Self> {
        let path = std::path::absolute(profile.keybinding_config_path())?;
        let directory = path.parent().expect("profile config is a file");
        fs::create_dir_all(directory)?;
        let (sender, events) = async_channel::bounded(1);
        let watched_path = path.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if let Ok(event) = event
                && (event.need_rescan()
                    || (!(event.kind.is_access())
                        && event.paths.iter().any(|path| path == &watched_path)))
            {
                let _ = sender.try_send(());
            }
        })?;
        watcher.watch(directory, RecursiveMode::NonRecursive)?;
        Ok(Self {
            _watcher: watcher,
            events,
            profile,
        })
    }

    async fn changed(events: &async_channel::Receiver<()>) -> bool {
        if events.recv().await.is_err() {
            return false;
        }
        loop {
            match tokio::time::timeout(DEBOUNCE, events.recv()).await {
                Ok(Ok(())) => (),
                Ok(Err(_)) => return false,
                Err(_) => return true,
            }
        }
    }
}

fn arm(spawner: RuntimeSpawner, source: Source, custom: Signal<Rc<Vec<Rule>>>) {
    spawner.spawn_into(
        async move {
            if !Source::changed(&source.events).await {
                return None;
            }
            let profile = source.profile.clone();
            let result = tokio::task::spawn_blocking(move || load(&profile))
                .await
                .ok()?;
            Some((source, result))
        },
        move |result, runtime| {
            if let Ok(Some((source, rules))) = result {
                publish(&custom, rules);
                arm(runtime.spawner(), source, custom);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler::RealPath;
    use butler::keybinding_config::Entry;
    use std::{path::PathBuf, thread, time::Instant};

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn watch_read_errors_keep_the_last_snapshot_and_recover_on_the_next_change() {
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-live-keys-error-{}", uuid::Uuid::new_v4())),
        );
        let profile = Profile::new(&temp.0);
        profile.complete_onboarding().unwrap();
        let path = profile.keybinding_config_path();
        fs::write(&path, r#"[{"command":"sidebar.toggle","key":"mod+f9"}]"#).unwrap();
        let source = Source::new(profile.clone()).unwrap();
        let original = Rc::new(load(&profile).unwrap());
        let snapshot = Signal::new(Rc::clone(&original));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let wait = || {
            runtime.block_on(async {
                assert!(
                    tokio::time::timeout(Duration::from_secs(3), Source::changed(&source.events))
                        .await
                        .unwrap()
                );
            });
        };

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        wait();
        let result = load(&profile);
        assert!(result.is_err());
        publish(&snapshot, result);
        assert!(Rc::ptr_eq(&original, &snapshot.get_untracked()));

        fs::remove_dir(&path).unwrap();
        fs::write(&path, r#"[{"command":"sidebar.toggle","key":"mod+f10"}]"#).unwrap();
        wait();
        publish(&snapshot, load(&profile));
        assert_eq!(snapshot.get_untracked()[0].shortcut.input(), "mod+f10");

        fs::write(&path, "{malformed").unwrap();
        wait();
        publish(&snapshot, load(&profile));
        assert!(snapshot.get_untracked().is_empty());
    }

    #[test]
    fn running_workspace_reloads_atomic_saves_in_settings_and_shortcut_dispatch() {
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-live-keys-{}", uuid::Uuid::new_v4())),
        );
        let profile_path = temp.0.join("profile");
        let profile = Profile::new(&profile_path);
        profile.complete_onboarding().unwrap();
        let mut app =
            crate::application(Some(profile_path), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            let until = |check: &dyn Fn() -> bool| -> bool {
                (0..120).any(|_| {
                    if check() {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(10));
                        false
                    }
                })
            };
            assert!(until(&|| simulation.focus("Settings").is_ok()));
            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation.type_into("Search keybindings", "f9").unwrap();
            simulation
                .focus("No keybindings match your search.")
                .unwrap();
            profile
                .edit_keybinding_config(&|id| id == "sidebar.toggle", |document| {
                    document
                        .upsert(
                            Entry {
                                command: "sidebar.toggle".into(),
                                key: "mod+f9".into(),
                                when: Some("isDesktop".into()),
                            },
                            None,
                            &[],
                            &|id| id == "sidebar.toggle",
                        )
                        .unwrap();
                    Ok(())
                })
                .unwrap();
            assert!(until(&|| simulation.focus("Sidebar: Toggle").is_ok()));
            simulation.focus("Custom").unwrap();
            simulation.click("Back to workspace").unwrap();

            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let chord = |key: KeyboardKey, code: Code| {
                simulation.key_down(modifier).unwrap();
                simulation.press_key(key, code).unwrap();
                simulation.key_up(modifier).unwrap();
            };
            chord(KeyboardKey::Character("b".into()), Code::KeyB);
            assert!(profile.sidebar_open().unwrap());
            chord(KeyboardKey::Named(NamedKey::F9), Code::F9);
            assert!(!profile.sidebar_open().unwrap());
            chord(KeyboardKey::Named(NamedKey::F9), Code::F9);
            assert!(profile.sidebar_open().unwrap());

            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation.type_into("Search keybindings", "f9").unwrap();
            simulation.focus("Sidebar: Toggle").unwrap();
            fs::remove_file(profile.keybinding_config_path()).unwrap();
            assert!(until(&|| simulation
                .focus("No keybindings match your search.")
                .is_ok()));
            simulation.click("Back to workspace").unwrap();
            chord(KeyboardKey::Named(NamedKey::F9), Code::F9);
            assert!(profile.sidebar_open().unwrap());
            chord(KeyboardKey::Character("b".into()), Code::KeyB);
            assert!(!profile.sidebar_open().unwrap());
        });
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            let now = Instant::now();
            app.process_simulation_requests();
            app.process_runtime_work_at(now);
            app.run_window_frame_at(window, Constraints::tight(Size::new(1280.0, 800.0)), now)
                .unwrap();
            if worker.is_finished() {
                worker.join().unwrap();
                return;
            }
            thread::park_timeout(Duration::from_millis(4));
        }
        panic!("running keybinding reload fixture did not finish");
    }
}
