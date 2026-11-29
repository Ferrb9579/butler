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
