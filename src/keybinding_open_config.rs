//! The Open keybindings.json command uses a separate owned-editor grant.
//! It prepares/opens exactly the primary profile file on explicit activation.
use super::Scope;
use butler::profile::Profile;
use incular::prelude::*;
use std::{rc::Rc, sync::Arc};

type Open = Arc<dyn Fn(&Profile) -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub(super) struct OpenConfig {
    queued: Rc<std::cell::Cell<bool>>,
    busy: Signal<bool>,
    error: Signal<Option<String>>,
    open: Open,
}

impl OpenConfig {
    pub(super) fn new() -> Self {
        Self {
            queued: Rc::default(),
            busy: Signal::new(false),
            error: Signal::new(None),
            open: Arc::new(open_local),
        }
    }

    #[cfg(test)]
    pub(super) fn with_open(mut self, open: Open) -> Self {
        self.open = open;
        self
    }

    pub(super) fn can_start(&self, scope: Option<&Scope>) -> bool {
        !self.busy.get() && scope.and_then(Scope::editor_profile).is_some()
    }

    pub(super) fn request(&self) {
        if !self.busy.get_untracked() {
            self.queued.set(true);
            self.error.set(None);
            self.busy.set(true);
        }
    }

    pub(super) fn error(&self) -> Option<String> {
        self.error.get()
    }

    pub(super) fn clear_error(&self) {
        self.error.set(None);
    }

    pub(super) fn poll(&self, cx: &BuildContext, scope: Option<&Scope>) {
        if !self.busy.get() || !self.queued.replace(false) {
            return;
        }
        let Some(profile) = scope.and_then(Scope::editor_profile).cloned() else {
            self.busy.set(false);
            self.error.set(Some(
                "This connection cannot open an editor on this environment.".into(),
            ));
            return;
        };
        let open = self.open.clone();
        let complete = self.clone();
        cx.spawn_blocking(
            move || open(&profile),
            move |result, _| {
                complete.busy.set(false);
                if let Err(error) =
                    result.unwrap_or_else(|_| Err("The keybindings file was not opened.".into()))
                {
                    complete.error.set(Some(error));
                }
            },
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn open_local(profile: &Profile) -> Result<(), String> {
    use butler::editor_host::Host;

    let config_path = profile.keybinding_config_path();
    let directory = config_path
        .parent()
        .ok_or_else(|| "The keybindings file has no local profile.".to_owned())?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let host = Host::local(&directory)
        .ok_or_else(|| "No editor is available for this profile.".to_owned())?;
    let saved = profile
        .preferred_editor()
        .map_err(|error| error.to_string())?;
    let editor = host
        .preferred(saved.map(|editor| editor.id))
        .ok_or_else(|| "No local editor is available.".to_owned())?;
    let (registered, target) = profile
        .prepare_keybinding_editor_target()
        .map_err(|error| error.to_string())?;
    if registered != host.workspace() {
        return Err("The keybindings profile changed before the editor could open.".into());
    }
    host.open_file(editor, &target)
        .map_err(|error| error.to_string())?;
    if saved != Some(editor) {
        // Opening succeeded; don't mislabel it if a preference write fails.
        let _ = profile.set_preferred_editor(editor.id);
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_local(_: &Profile) -> Result<(), String> {
    Err("A local editor is not available for this desktop.".into())
}
