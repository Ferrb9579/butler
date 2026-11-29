use butler::profile::Profile;
use std::{fs, io, path::PathBuf};

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn editor_target_is_exact_and_existing_bytes_are_not_rewritten() {
    let fixture = Temporary(
        std::env::temp_dir().join(format!("butler-editor-target-{}", uuid::Uuid::new_v4())),
    );
    let profile = Profile::new(&fixture.0);
    profile.complete_onboarding().unwrap();
    assert_eq!(
        profile
            .existing_keybinding_editor_target()
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert!(!profile.keybinding_config_path().exists());
    let contents = b"[ /* Keep operator comments. */ ]\n";
    fs::write(profile.keybinding_config_path(), contents).unwrap();
    let (directory, target) = profile.existing_keybinding_editor_target().unwrap();
    assert_eq!(directory, fs::canonicalize(&fixture.0).unwrap());
    assert_eq!(target, directory.join("keybindings.json"));
    assert_eq!(fs::read(target).unwrap(), contents);
}

#[cfg(unix)]
#[test]
fn editor_target_refuses_even_in_profile_symlink_and_directories() {
    let fixture = Temporary(
        std::env::temp_dir().join(format!("butler-editor-target-{}", uuid::Uuid::new_v4())),
    );
    let profile = Profile::new(&fixture.0);
    profile.complete_onboarding().unwrap();
    let other = fixture.0.join("unrelated.json");
    fs::write(&other, b"do not open instead").unwrap();
    let path = profile.keybinding_config_path();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    assert_eq!(
        profile
            .existing_keybinding_editor_target()
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(
        profile
            .existing_keybinding_editor_target()
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn explicit_prepare_populates_only_a_missing_factory_file_and_keeps_custom_format() {
    let fixture = Temporary(
        std::env::temp_dir().join(format!("butler-editor-seed-{}", uuid::Uuid::new_v4())),
    );
    let profile = Profile::new(&fixture.0);
    profile.complete_onboarding().unwrap();
    let (_, path) = profile.prepare_keybinding_editor_target().unwrap();
    let entries: Vec<butler::keybinding_config::Entry> =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(entries.len(), butler::keybindings::defaults().len());
    assert_eq!(
        entries[0].command,
        butler::keybindings::defaults()[0].command
    );
    let custom = b"  [ /* human formatting */ ]\n";
    fs::write(&path, custom).unwrap();
    assert_eq!(profile.prepare_keybinding_editor_target().unwrap().1, path);
    assert_eq!(fs::read(path).unwrap(), custom);
}

#[test]
fn simultaneous_explicit_preparation_creates_one_complete_file() {
    let fixture = Temporary(
        std::env::temp_dir().join(format!("butler-editor-seed-race-{}", uuid::Uuid::new_v4())),
    );
    let profile = Profile::new(&fixture.0);
    profile.complete_onboarding().unwrap();
    let workers: Vec<_> = (0..6)
        .map(|_| {
            let profile = profile.clone();
            std::thread::spawn(move || profile.prepare_keybinding_editor_target().unwrap())
        })
        .collect();
    for worker in workers {
        assert_eq!(
            worker.join().unwrap().1.file_name().unwrap(),
            "keybindings.json"
        );
    }
    let file = fs::read(profile.keybinding_config_path()).unwrap();
    let entries: Vec<butler::keybinding_config::Entry> = serde_json::from_slice(&file).unwrap();
    assert_eq!(entries.len(), butler::keybindings::defaults().len());
    assert_eq!(
        fs::read_dir(&fixture.0).unwrap().count(),
        2,
        "only factory config and onboarding marker remain"
    );
}
