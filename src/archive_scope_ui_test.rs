// Included in the application's private UI test module.
#[test]
fn archive_scope_selects_registered_projects_and_the_local_environment() {
    let tmp = Fixture::new();
    let state = tmp.0.join("profile");
    let projects = LocalProjects::new(&state);
    Profile::new(&state).complete_onboarding().unwrap();
    let store = ThreadStore::new(&state);
    let mut archived = Vec::new();
    for (name, caption) in [
        ("Scope Alpha Project", Some("Alpha archive record")),
        ("Scope Beta Project", Some("Beta archive record")),
        ("Scope Empty Project", None),
    ] {
        let folder = tmp.0.join(name);
        fs::create_dir(&folder).unwrap();
        let project = projects.open(&folder).unwrap();
        if let Some(prompt) = caption {
            let data = Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: prompt.into(),
                reply: "Keep this snapshot unchanged".into(),
                follow_ups: vec![],
                worktree: None,
            };
            store.save(&data).unwrap();
            store
                .archive_with_undo(data.id, &data.workspace)
                .unwrap()
                .unwrap();
            archived.push(data);
        }
    }

    let mut app = application(Some(state), Some(tmp.0.clone()), "Archive device".into()).unwrap();
    interact(&mut app, |sim| {
        sim.click("Open provider settings").unwrap();
        sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 320.0)).unwrap();
        sim.focus("Archive").unwrap();
        sim.press(Code::Enter).unwrap();
        assert!((0..120).any(|_| {
            if sim.focus("Unarchive Alpha archive record").is_ok() {
                true
            } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
        sim.focus("Unarchive Beta archive record").unwrap();
        sim.focus("Environment scope: All environments").unwrap();
        sim.click("Project scope: All projects").unwrap();
        sim.click("Scope Beta Project").unwrap();
        sim.focus("Project scope: Scope Beta Project").unwrap();
        sim.focus("Unarchive Beta archive record").unwrap();
        assert!(sim.focus("Unarchive Alpha archive record").is_err());
        sim.click("Project scope: Scope Beta Project").unwrap();
        sim.click("Scope Empty Project").unwrap();
        sim.focus("Project scope: Scope Empty Project").unwrap();
        assert!(sim.focus("Unarchive Beta archive record").is_err());
        sim.click("Project scope: Scope Empty Project").unwrap();
        sim.click("All projects").unwrap();
        sim.focus("Unarchive Alpha archive record").unwrap();
        sim.focus("Unarchive Beta archive record").unwrap();
        sim.click("Environment scope: All environments").unwrap();
        sim.click("Archive device").unwrap();
        sim.focus("Environment scope: Archive device").unwrap();
        sim.focus("Unarchive Alpha archive record").unwrap();
        sim.focus("Unarchive Beta archive record").unwrap();
    });
    for thread in archived {
        assert!(store.load_active(thread.id).unwrap().is_none());
        assert_eq!(store.load(thread.id).unwrap(), Some(thread));
    }
}

#[test]
fn archive_scope_searches_more_than_six_registered_projects_and_resets_when_closed() {
    let tmp = Fixture::new();
    let state = tmp.0.join("profile");
    Profile::new(&state).complete_onboarding().unwrap();
    let registry = LocalProjects::new(&state);
    for (suffix, caption) in [
        ("1", "Search Fixture One"),
        ("2", "Search Fixture Two"),
        ("3", "Search Fixture Three"),
        ("4", "Search Fixture Four"),
        ("5", "Search Fixture Five"),
        ("6", "Search Fixture Six"),
        ("needle-target", "Distinct Project Name"),
    ] {
        let folder = tmp.0.join(suffix);
        fs::create_dir(&folder).unwrap();
        registry.open_named(&folder, caption).unwrap();
    }
    let mut app = application(Some(state), Some(tmp.0.clone()), "Archive device".into()).unwrap();
    interact(&mut app, |sim| {
        sim.click("Open provider settings").unwrap();
        sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 320.0)).unwrap();
        sim.focus("Archive").unwrap();
        sim.press(Code::Enter).unwrap();
        assert!((0..120).any(|_| {
            if sim.focus("No archived threads").is_ok() {
                true
            } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
        sim.click("Project scope: All projects").unwrap();
        sim.click("Search projects").unwrap();
        sim.type_text("NEEDLE-TARGET").unwrap();
        assert!(sim.focus("Search Fixture Six").is_err());
        sim.press(Code::Enter).unwrap();
        sim.click("Project scope: Distinct Project Name").unwrap();
        sim.focus("Search Fixture Six").unwrap();
        sim.click("Search projects").unwrap();
        sim.type_text("not-a-real-project-name").unwrap();
        sim.focus("No matches found.").unwrap();
        // Escape should be handled while typing, not after a simulator focus move
        // to the result label.
        sim.click("Search projects").unwrap();
        sim.press(Code::Escape).unwrap();
        sim.focus("Project scope: Distinct Project Name").unwrap();
        assert!(sim.focus("No matches found.").is_err());
        sim.click("Project scope: Distinct Project Name").unwrap();
        sim.click("Search projects").unwrap();
        sim.type_text("SEARCH FIXTURE").unwrap();
        sim.press(Code::ArrowDown).unwrap();
        sim.press(Code::Enter).unwrap();
        sim.focus("Project scope: Search Fixture Five").unwrap();
    });
}

#[cfg(target_os = "linux")]
#[test]
fn archived_thread_delete_requires_explicit_confirm_and_preserves_other_threads() {
    archive_delete_scenario(false, false);
}

#[cfg(target_os = "linux")]
#[test]
fn archived_thread_delete_only_accepts_keyboard_confirm_after_reaching_it() {
    archive_delete_scenario(true, false);
}

#[cfg(target_os = "linux")]
#[test]
fn archived_thread_delete_escape_preserves_the_thread_and_returns_focus() {
    archive_delete_scenario(true, true);
}

#[cfg(target_os = "linux")]
fn archive_delete_scenario(keyboard_confirmation: bool, restore_focus: bool) {
    let tmp = Fixture::new();
    let state = tmp.0.join("profile");
    let root = tmp.0.join("Delete test project");
    let project_file = root.join("keep.txt");
    fs::create_dir(&root).unwrap();
    fs::write(&project_file, b"untouched").unwrap();
    let project = LocalProjects::new(&state).open(&root).unwrap();
    Profile::new(&state).complete_onboarding().unwrap();
    let store = ThreadStore::new(&state);
    let primary = Conversation {
        id: uuid::Uuid::new_v4(),
        workspace: Workspace::Local(project.root),
        prompt: "Archive delete target".into(),
        reply: "Local-only fixture".into(),
        follow_ups: vec![],
        worktree: None,
    };
    let other = Conversation {
        id: uuid::Uuid::new_v4(),
        prompt: "Other archived thread".into(),
        ..primary.clone()
    };
    for thread in [&primary, &other] {
        store.save(thread).unwrap();
        store
            .archive_with_undo(thread.id, &thread.workspace)
            .unwrap();
    }

    let mut app = application(Some(state), Some(tmp.0.clone()), "Archive device".into()).unwrap();
    let viewport = Size::new(1280.0, 800.0);
    interact_with_frames(&mut app, viewport, move |sim| {
        sim.click("Open provider settings").unwrap();
        sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 320.0)).unwrap();
        if restore_focus {
            sim.click("Archive").unwrap();
        } else {
            sim.focus("Archive").unwrap();
            sim.press(Code::Enter).unwrap();
        }
        // Match the actual native pointer route: do not focus the target
        // as a readiness probe before clicking it.
        assert!((0..120).any(|_| {
            let ready = if restore_focus {
                sim.click("Delete Archive delete target").is_ok()
            } else {
                sim.focus("Delete Archive delete target").is_ok()
            };
            if ready {
                true
            } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
    });
    if keyboard_confirmation {
        if !restore_focus {
            interact_with_frames(&mut app, viewport, |sim| {
                sim.click("Delete Archive delete target").unwrap();
            });
        }
        let window = app.primary_window();
        for _ in 0..6 {
            app.run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap();
        }
        let mut runtime = app.into_runtime();
        let focused = |runtime: &incular::runtime::Runtime| {
            runtime
                .focused_element()
                .and_then(|id| runtime.tree().focus_node_at(id))
                .and_then(|node| node.debug_label())
        };
        assert_eq!(focused(&runtime).as_deref(), Some("archive-cancel"));
        let focus_ring_width = |runtime: &mut incular::runtime::Runtime| {
            use incular::rendering::PaintCommand;
            let (paint, _) = runtime.run_frame(Constraints::tight(viewport)).unwrap();
            let widths: Vec<f32> = incular::rendering::expand_pictures(paint.commands()).filter_map(|command| {
                match command {
                    PaintCommand::Border { rrect, border }
                        if border.width == 2.0 && border.color == Color::rgba(27, 78, 216, 255) =>
                            Some(rrect.rect.size.width),
                    _ => None,
                }
            }).collect();
            assert_eq!(widths.len(), 1, "only the active modal action paints a ring: {widths:?}");
            widths[0]
        };
        let cancel_ring_width = focus_ring_width(&mut runtime);
        {
            let semantics = runtime.tree().semantics();
            let mut pending = semantics.roots().to_vec();
            let mut found = false;
            while let Some(id) = pending.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if node.label.as_deref() == Some("Delete thread \"Archive delete target\"?")
                    && node.role == incular::prelude::SemanticRole::AlertDialog
                {
                    found = true;
                }
                pending.extend(node.children.iter().copied());
            }
            assert!(
                found,
                "destructive confirmation is exposed as an alert dialog"
            );
        }
        if restore_focus {
            let escape = incular::core::KeyboardKey::Named(incular::core::NamedKey::Escape);
            for event in [
                incular::core::KeyboardEvent::key_down(escape.clone(), Code::Escape),
                incular::core::KeyboardEvent::key_up(escape, Code::Escape),
            ] {
                runtime.handle_input_at(
                    incular::core::InputEvent::Key(event),
                    std::time::Instant::now(),
                );
            }
            for _ in 0..3 {
                runtime.run_frame(Constraints::tight(viewport)).unwrap();
            }
            let expected = format!("archive-delete-{}", primary.id);
            assert_eq!(focused(&runtime).as_deref(), Some(expected.as_str()));
            let enter = incular::core::KeyboardKey::Named(incular::core::NamedKey::Enter);
            assert!(runtime.dispatch_keyboard_event(incular::core::KeyboardEvent::key_down(enter.clone(), Code::Enter)));
            let _ = runtime.dispatch_keyboard_event(incular::core::KeyboardEvent::key_up(enter.clone(), Code::Enter));
            for _ in 0..3 {
                runtime.run_frame(Constraints::tight(viewport)).unwrap();
            }
            assert_eq!(focused(&runtime).as_deref(), Some("archive-cancel"));
            assert!(runtime.dispatch_keyboard_event(incular::core::KeyboardEvent::key_down(enter.clone(), Code::Enter)));
            let _ = runtime.dispatch_keyboard_event(incular::core::KeyboardEvent::key_up(enter, Code::Enter));
            for _ in 0..3 {
                runtime.run_frame(Constraints::tight(viewport)).unwrap();
            }
            assert_eq!(focused(&runtime).as_deref(), Some(expected.as_str()));
            assert_eq!(store.load(primary.id).unwrap(), Some(primary));
            assert_eq!(store.load(other.id).unwrap(), Some(other));
            assert_eq!(fs::read(project_file).unwrap(), b"untouched");
            return;
        }
        let step_tab = |runtime: &mut incular::runtime::Runtime, reverse: bool| {
            let tab = incular::core::KeyboardKey::Named(incular::core::NamedKey::Tab);
            let down = incular::core::KeyboardEvent {
                modifiers: if reverse { incular::core::Modifiers::SHIFT } else { incular::core::Modifiers::empty() },
                ..incular::core::KeyboardEvent::key_down(tab.clone(), Code::Tab)
            };
            assert!(runtime.dispatch_keyboard_event(down));
            let _ = runtime.dispatch_keyboard_event(incular::core::KeyboardEvent::key_up(tab, Code::Tab));
        };
        for (reverse, expected) in [
            (false, "archive-confirm"),
            (true, "archive-cancel"),
            (true, "archive-confirm"),
            (false, "archive-cancel"),
            (false, "archive-confirm"),
        ] {
            step_tab(&mut runtime, reverse);
            assert_eq!(focused(&runtime).as_deref(), Some(expected));
            let ring_width = focus_ring_width(&mut runtime);
            if expected == "archive-cancel" {
                assert_eq!(ring_width, cancel_ring_width);
            } else {
                assert!(ring_width > cancel_ring_width, "the longer Confirm button should own the ring");
            }
        }
        let key = incular::core::KeyboardKey::Named(incular::core::NamedKey::Enter);
        for event in [
            incular::core::KeyboardEvent::key_down(key.clone(), Code::Enter),
            incular::core::KeyboardEvent::key_up(key, Code::Enter),
        ] {
            let _ = runtime.handle_input_at(
                incular::core::InputEvent::Key(event),
                std::time::Instant::now(),
            );
        }
        runtime.run_frame(Constraints::tight(viewport)).unwrap();
        let tree = runtime.tree().semantics();
        let mut pending = tree.roots().to_vec();
        while let Some(id) = pending.pop() {
            let Some(item) = tree.node(id) else { continue };
            assert_ne!(
                item.label.as_deref(),
                Some("Delete thread \"Archive delete target\"?"),
                "Enter must dismiss confirmation"
            );
            pending.extend(item.children.iter().copied());
        }
        assert!((0..120).any(|_| {
            let now = std::time::Instant::now();
            runtime.process_runtime_work_at(now);
            runtime.run_frame(Constraints::tight(viewport)).unwrap();
            if store.load(primary.id).unwrap().is_none() {
                true
            } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
    } else {
        let window = app.primary_window();
        let frames = |app: &mut Application| {
            for _ in 0..5 {
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
            }
        };
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Delete Archive delete target").unwrap();
            sim.move_mouse_to(Offset::new(38.0, 790.0)).unwrap();
        });
        frames(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press(Code::Enter).unwrap();
        });
        frames(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Confirm").is_err(), "default Enter cancels");
            sim.focus("Delete Archive delete target").unwrap();
            sim.press(Code::Enter).unwrap();
        });
        frames(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.focus("Delete thread \"Archive delete target\"?")
                .unwrap();
            assert!(sim.focus("Delete Other archived thread").is_err());
            sim.click_at(Offset::new(40.0, 740.0)).unwrap();
            sim.click("Cancel").unwrap();
        });
        assert_eq!(store.load(primary.id).unwrap(), Some(primary.clone()));
        frames(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Delete Archive delete target").unwrap();
            sim.move_mouse_to(Offset::new(38.0, 790.0)).unwrap();
        });
        frames(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Confirm").unwrap();
            assert!((0..120).any(|_| {
                if sim.focus("Delete Other archived thread").is_ok()
                    && sim.focus("Delete Archive delete target").is_err()
                {
                    true
                } else {
                    thread::sleep(Duration::from_millis(5));
                    false
                }
            }));
        });
        assert!(store.load(primary.id).unwrap().is_none());
    }
    assert_eq!(store.load(other.id).unwrap(), Some(other));
    assert_eq!(fs::read(project_file).unwrap(), b"untouched");
}

#[cfg(target_os = "linux")]
#[test]
fn archive_short_project_menu_follows_pointer_keyboard_and_screen_reader_paths() {
    use incular::core::{KeyboardEvent, KeyboardKey, NamedKey};
    let tmp = Fixture::new();
    let state = tmp.0.join("profile");
    Profile::new(&state).complete_onboarding().unwrap();
    let folder = tmp.0.join("Menu fixture");
    fs::create_dir_all(&folder).unwrap();
    LocalProjects::new(&state)
        .open_named(&folder, "Menu fixture only")
        .unwrap();
    let mut app = application(Some(state), Some(tmp.0.clone()), "Archive device".into()).unwrap();
    let viewport = Size::new(1280.0, 800.0);
    interact_with_frames(&mut app, viewport, |sim| {
        sim.click("Open provider settings").unwrap();
        sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 320.0)).unwrap();
        sim.focus("Archive").unwrap();
        sim.press(Code::Enter).unwrap();
        sim.click("Project scope: All projects").unwrap();
        sim.move_mouse_to(Offset::new(50.0, 780.0)).unwrap();
    });
    let window = app.primary_window();
    for _ in 0..4 {
        app.run_window_frame_at(
            window,
            Constraints::tight(viewport),
            std::time::Instant::now(),
        )
        .unwrap();
    }
    let mut runtime = app.into_runtime();
    let trigger_state = |runtime: &incular::runtime::Runtime| {
        let tree = runtime.tree().semantics();
        let mut nodes = tree.roots().to_vec();
        let (mut trigger, mut controlled_menu) = (None, false);
        while let Some(id) = nodes.pop() {
            let Some(node) = tree.node(id) else { continue };
            if node.label.as_deref() == Some("Project scope: All projects")
                && node.role == incular::prelude::SemanticRole::Button
            {
                assert!(trigger.is_none(), "only one accessible scope trigger");
                let controls = node.state.controls_nodes.as_deref().unwrap_or_default();
                assert_eq!(controls, ["archive-scope:Project scope"]);
                trigger = Some((id, node.state.expanded));
            }
            if node.role == incular::prelude::SemanticRole::Menu
                && node.state.identifier.as_deref() == Some("archive-scope:Project scope")
            {
                controlled_menu = true;
            }
            nodes.extend(node.children.iter().copied());
        }
        let (id, expanded) = trigger.expect("Project trigger semantic node");
        (id, expanded, controlled_menu)
    };
    let menu_item_point = |runtime: &incular::runtime::Runtime| {
        let semantics = runtime.tree().semantics();
        let mut pending = semantics.roots().to_vec();
        while let Some(id) = pending.pop() {
            let Some(node) = semantics.node(id) else {
                continue;
            };
            // The workspace behind Settings can have a same-name text node.
            // Only the named radio item in the popup's own region proves it is open.
            if node.label.as_deref() == Some("Menu fixture only")
                && node.role == incular::prelude::SemanticRole::MenuItemRadio
                && (415.0..800.0).contains(&node.bounds.origin.x)
                && (110.0..410.0).contains(&node.bounds.origin.y)
            {
                return Some(Offset::new(
                    node.bounds.origin.x + node.bounds.size.width / 2.0,
                    node.bounds.origin.y + node.bounds.size.height / 2.0,
                ));
            }
            pending.extend(node.children.iter().copied());
        }
        None
    };
    let has_menu_button = |runtime: &incular::runtime::Runtime| menu_item_point(runtime).is_some();
    assert!(has_menu_button(&runtime));
    let focus_label = |runtime: &incular::runtime::Runtime| {
        runtime.focused_element().and_then(|id| runtime.tree().focus_node_at(id))
            .and_then(|node| node.debug_label())
    };
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu"));
    let (_, expanded, menu) = trigger_state(&runtime);
    assert_eq!((expanded, menu), (Some(true), true));
    let second_row = menu_item_point(&runtime).unwrap();
    for (position, expected) in [(second_row, "scope-menu-item-1"), (Offset::new(50.0, 780.0), "scope-menu")] {
        let _ = runtime.handle_input(incular::core::InputEvent::Pointer {
            phase: incular::core::PointerPhase::Move, position,
        });
        for _ in 0..3 {
            runtime.run_frame(Constraints::tight(viewport)).unwrap();
        }
        assert_eq!(focus_label(&runtime).as_deref(), Some(expected));
    }
    let (paint, _) = runtime.run_frame(Constraints::tight(viewport)).unwrap();
    assert!(incular::rendering::expand_pictures(paint.commands()).any(|command| matches!(
        command,
        incular::rendering::PaintCommand::RRect {
            rrect, brush: incular::rendering::Brush::Solid(color),
        } if *color == Color::rgba(0, 0, 0, 140)
            && rrect.rect.size == Size::new(262.0, 39.0)
    )), "the 298x75 source popup casts its shadow from a -18px spread");
    assert!(incular::rendering::expand_pictures(paint.commands()).any(|command| matches!(
        command,
        incular::rendering::PaintCommand::PushBlur { blur, .. }
            if (blur.sigma_x - 20.0).abs() < 0.0001
                && (blur.sigma_y - 20.0).abs() < 0.0001
    )), "the 40px CSS scope shadow uses sigma 20 in both axes");
    let key = KeyboardKey::Named(NamedKey::Escape);
    assert!(runtime.dispatch_keyboard_event(KeyboardEvent::key_down(key.clone(), Code::Escape)));
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(key, Code::Escape));
    runtime.run_frame(Constraints::tight(viewport)).unwrap();
    assert!(!has_menu_button(&runtime));
    let (trigger, expanded, menu) = trigger_state(&runtime);
    assert_eq!((expanded, menu), (Some(false), false));
    assert!(runtime.dispatch_semantic_action(trigger, SemanticAction::Activate));
    for _ in 0..3 {
        runtime.run_frame(Constraints::tight(viewport)).unwrap();
    }
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-0"));
    let key = KeyboardKey::Named(NamedKey::Escape);
    assert!(runtime.dispatch_keyboard_event(KeyboardEvent::key_down(key.clone(), Code::Escape)));
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(key, Code::Escape));
    runtime.run_frame(Constraints::tight(viewport)).unwrap();

    let press = |runtime: &mut incular::runtime::Runtime, key, code| {
        let key = KeyboardKey::Named(key);
        assert!(runtime.dispatch_keyboard_event(KeyboardEvent::key_down(key.clone(), code)),
            "{code:?} was not routed to the scope menu");
        let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(key, code));
        for _ in 0..3 {
            runtime.run_frame(Constraints::tight(viewport)).unwrap();
        }
    };
    // After a pointer open and Escape, the same trigger accepts the T3
    // menu's ArrowUp open, which focuses the last item (not the checked one).
    press(&mut runtime, NamedKey::ArrowUp, Code::ArrowUp);
    assert!(has_menu_button(&runtime));
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-1"));
    press(&mut runtime, NamedKey::ArrowDown, Code::ArrowDown);
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-0"));
    press(&mut runtime, NamedKey::End, Code::End);
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-1"));
    press(&mut runtime, NamedKey::Home, Code::Home);
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-0"));
    let typed = KeyboardKey::Character("m".into());
    assert!(runtime.dispatch_keyboard_event(KeyboardEvent::key_down(typed.clone(), Code::KeyM)));
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(typed, Code::KeyM));
    for _ in 0..3 {
        runtime.run_frame(Constraints::tight(viewport)).unwrap();
    }
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-1"));
    let space = KeyboardKey::Character(" ".into());
    assert!(runtime.dispatch_keyboard_event(KeyboardEvent::key_down(space.clone(), Code::Space)));
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(space, Code::Space));
    runtime.run_frame(Constraints::tight(viewport)).unwrap();
    assert!(has_menu_button(&runtime), "Space must not activate while typing");
    press(&mut runtime, NamedKey::Enter, Code::Enter);
    assert!(!has_menu_button(&runtime));
    press(&mut runtime, NamedKey::ArrowDown, Code::ArrowDown);
    assert_eq!(focus_label(&runtime).as_deref(), Some("scope-menu-item-0"));
    // Navigation changed focus but only activation changed the filter.
    let semantics = runtime.tree().semantics();
    let mut pending = semantics.roots().to_vec();
    let mut checked = Vec::new();
    let mut labelled_menu_seen = false;
    let mut all = None;
    while let Some(id) = pending.pop() {
        let Some(node) = semantics.node(id) else { continue };
        if node.role == incular::prelude::SemanticRole::Menu && node.label.as_deref() == Some("Project scope") {
            labelled_menu_seen = true;
        }
        if node.role == incular::prelude::SemanticRole::MenuItemRadio {
            use incular::semantics::CheckedState;
            match node.state.checked {
                Some(CheckedState::Checked) => checked.push(node.label.as_deref()),
                Some(CheckedState::Unchecked) if node.label.as_deref() == Some("All projects") => {
                    all = Some(id);
                }
                _ => {}
            }
        }
        pending.extend(node.children.iter().copied());
    }
    assert!(labelled_menu_seen);
    assert_eq!(checked, [Some("Menu fixture only")]);
    assert!(runtime.dispatch_semantic_action(all.expect("unchecked All projects"), SemanticAction::Activate));
    runtime.run_frame(Constraints::tight(viewport)).unwrap();
    assert!(!has_menu_button(&runtime));

    press(&mut runtime, NamedKey::ArrowDown, Code::ArrowDown);
    let tab = KeyboardKey::Named(NamedKey::Tab);
    let down = KeyboardEvent {
        modifiers: incular::core::Modifiers::SHIFT,
        ..KeyboardEvent::key_down(tab.clone(), Code::Tab)
    };
    assert!(runtime.dispatch_keyboard_event(down));
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(tab, Code::Tab));
    runtime.run_frame(Constraints::tight(viewport)).unwrap();
    assert!(!has_menu_button(&runtime));
    press(&mut runtime, NamedKey::ArrowDown, Code::ArrowDown);
    assert!(has_menu_button(&runtime));
    let tab = KeyboardKey::Named(NamedKey::Tab);
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_down(tab.clone(), Code::Tab));
    let _ = runtime.dispatch_keyboard_event(KeyboardEvent::key_up(tab, Code::Tab));
    for _ in 0..3 {
        runtime.run_frame(Constraints::tight(viewport)).unwrap();
    }
    assert!(!has_menu_button(&runtime));
    press(&mut runtime, NamedKey::ArrowDown, Code::ArrowDown);
    let tree = runtime.tree().semantics();
    let mut todo = tree.roots().to_vec();
    let mut environment_menu = false;
    while let Some(id) = todo.pop() {
        let Some(node) = tree.node(id) else { continue };
        if node.role == incular::prelude::SemanticRole::Menu {
            environment_menu |= node.label.as_deref() == Some("Environment scope");
        }
        todo.extend(node.children.iter().copied());
    }
    assert!(environment_menu, "ordinary Tab should leave the Project menu on the next trigger");
}

#[cfg(target_os = "linux")]
#[test]
fn archive_unarchive_waits_on_one_row_without_blocking_other_archive_actions() {
    let tmp = Fixture::new();
    let state = tmp.0.join("profile");
    let root = tmp.0.join("Concurrent archive project");
    fs::create_dir(&root).unwrap();
    let project_file = root.join("keep.txt");
    fs::write(&project_file, b"do not modify").unwrap();
    let project = LocalProjects::new(&state).open(&root).unwrap();
    Profile::new(&state).complete_onboarding().unwrap();
    let store = ThreadStore::new(&state);
    let busy = Conversation {
        id: uuid::Uuid::new_v4(),
        workspace: Workspace::Local(project.root),
        prompt: "Busy archive entry".into(),
        reply: "Independent archived transcript".into(),
        follow_ups: vec![],
        worktree: None,
    };
    let free = Conversation {
        id: uuid::Uuid::new_v4(),
        prompt: "Unblocked archive entry".into(),
        ..busy.clone()
    };
    for row in [&busy, &free] {
        store.save(row).unwrap();
        store.archive_with_undo(row.id, &row.workspace).unwrap().unwrap();
    }
    let file = fs::OpenOptions::new().read(true).write(true)
        .open(state.join("threads").join(format!("{}.lock", busy.id))).unwrap();
    file.lock().unwrap();
    let (release, hold) = std::sync::mpsc::channel();
    // Bound the hold so a regression to synchronous store I/O fails the
    // assertion instead of hanging the test runner.
    let locker = thread::spawn(move || {
        let outcome = hold.recv_timeout(Duration::from_secs(6));
        drop(file);
        outcome
    });
    let mut app = application(Some(state), Some(tmp.0.clone()), "Archive device".into()).unwrap();
    let viewport = Size::new(1280.0, 800.0);
    let observed = store.clone();
    let pending = busy.clone();
    let free_id = free.id;
    interact_with_frames(&mut app, viewport, move |sim| {
        sim.click("Open provider settings").unwrap();
        sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
        sim.scroll(Offset::new(0.0, 320.0)).unwrap();
        sim.focus("Archive").unwrap();
        sim.press(Code::Enter).unwrap();
        assert!((0..120).any(|_| {
            if sim.focus("Unarchive Busy archive entry").is_ok() { true } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
        sim.click("Unarchive Busy archive entry").unwrap();
        let _ = sim.click("Delete Busy archive entry");
        assert!(sim.focus("Delete thread \"Busy archive entry\"?").is_err());
        sim.click("Delete Unblocked archive entry").unwrap();
        sim.focus("Delete thread \"Unblocked archive entry\"?").unwrap();
        sim.click("Cancel").unwrap();
        sim.click("Unarchive Unblocked archive entry").unwrap();
        assert!((0..120).any(|_| {
            let _ = sim.focus("Archive");
            if observed.load_active(free_id).unwrap().is_some() { true } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
        assert!(observed.load_active(pending.id).unwrap().is_none());
        assert_eq!(observed.load(pending.id).unwrap(), Some(pending));
    });
    release.send(()).unwrap();
    locker.join().unwrap().unwrap();
    let observed = store.clone();
    let busy_id = busy.id;
    interact_with_frames(&mut app, viewport, move |sim| {
        assert!((0..120).any(|_| {
            let _ = sim.focus("Archive");
            if observed.load_active(busy_id).unwrap().is_some() { true } else {
                thread::sleep(Duration::from_millis(5));
                false
            }
        }));
    });
    assert_eq!(store.load_active(busy.id).unwrap(), Some(busy));
    assert_eq!(store.load_active(free.id).unwrap(), Some(free));
    assert_eq!(fs::read(project_file).unwrap(), b"do not modify");
}
