//! Workspace shortcuts owned by the focused desktop window, not an editor.
use crate::{local_keybindings::LocalKeybindings, thread_commands::Command};
use butler::keybindings::{Rule, defaults, merge, resolve_native};
use incular::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Action = Rc<dyn Fn()>;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone)]
struct TerminalScope {
    panel: crate::terminal_panel::Panel,
    scope: crate::right_panel_layout::Scope,
    new_tab: Rc<dyn Fn(crate::right_panel_layout::Scope) -> bool>,
}

#[derive(Default)]
struct Actions {
    sidebar: Option<Action>,
    settings: Option<Action>,
    scratch: Option<Action>,
    file_picker: Option<Action>,
    content_search: Option<Action>,
    file_back: Option<Rc<dyn Fn() -> bool>>,
    palette: Option<Action>,
    new_thread: Option<Action>,
    new_here: Option<Action>,
    find_thread: Option<Action>,
    review_find: Option<Rc<dyn Fn(Code, bool) -> bool>>,
    modal_dismiss: Option<Rc<dyn Fn() -> bool>>,
    thread_details: Option<Action>,
    diff_toggle: Option<Rc<dyn Fn() -> bool>>,
    right_panel_close: Option<Rc<dyn Fn() -> bool>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    tab_drag_cancel: Option<Rc<dyn Fn() -> bool>>,
    right_panel_toggle: Option<Rc<dyn Fn() -> bool>>,
    right_panel_maximize: Option<Rc<dyn Fn() -> bool>>,
    archive_undo: Option<Rc<dyn Fn(bool) -> bool>>,
    commands: Option<Rc<dyn Fn(Command) -> bool>>,
    /// A project's own shortcuts. The app's shortcuts come first.
    scripts: Option<Rc<dyn Fn(&KeyboardEvent) -> bool>>,
    models_open: Option<Rc<dyn Fn() -> bool>>,
    /// Conditions of shortcuts that only the page on screen knows.
    holds: Option<Rc<dyn Fn(&str) -> bool>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    terminal_scope: Option<TerminalScope>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    drawer_scope: Option<TerminalScope>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    drawer_toggle: Option<Rc<dyn Fn() -> bool>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn focused_terminal(actions: &RefCell<Actions>) -> Option<TerminalScope> {
    let actions = actions.borrow();
    actions
        .terminal_scope
        .iter()
        .chain(actions.drawer_scope.iter())
        .find(|term| term.panel.has_focus(&term.scope))
        .cloned()
}

/// Only the presently implemented app commands can claim a chord. The
/// remaining reference commands stay visible in Settings but cannot swallow
/// input in the existing workspace.
fn shell_route_code(command: &str) -> Option<Code> {
    match command {
        "sidebar.toggle" | "threadPanel.toggle" => Some(Code::KeyB),
        "chat.find" | "projectSearch.toggle" => Some(Code::KeyF),
        "commandPalette.toggle" => Some(Code::KeyK),
        "filePicker.toggle" => Some(Code::KeyP),
        "chat.newLocal" | "chat.new" | "chat.newWithoutProject" => Some(Code::KeyN),
        "thread.undo" => Some(Code::KeyZ),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "diff.toggle" => Some(Code::KeyD),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "rightPanel.close" => Some(Code::KeyW),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "rightPanel.toggle" => Some(Code::KeyB),
        // The T3 catalog exposes this command without a default binding.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "rightPanel.toggleMaximized" => Some(Code::F12),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "terminal.split" | "terminal.splitVertical" => Some(Code::KeyD),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "terminal.new" => Some(Code::KeyN),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "terminal.toggle" => Some(Code::KeyJ),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        "terminal.close" => Some(Code::KeyW),
        // No page gives this key a rule of its own.
        _ => Command::named(command).map(|_| Code::KeyB),
    }
}

fn shell_default_bindings() -> Vec<Rule> {
    defaults()
        .into_iter()
        .filter(|rule| shell_route_code(&rule.command).is_some())
        .collect()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn terminal_shortcut_labels(
    custom: &[Rule],
    mac: bool,
) -> std::collections::BTreeMap<String, String> {
    use std::collections::{BTreeMap, HashSet};
    let custom: Vec<_> = custom
        .iter()
        .filter(|r| shell_route_code(&r.command).is_some())
        .cloned()
        .collect();
    let mut claimed = HashSet::new();
    let mut labels = BTreeMap::new();
    for rule in merge(&shell_default_bindings(), &custom).iter().rev() {
        if rule.when.as_ref().is_some_and(|when| {
            !when.matches(&|name| matches!(name, "isDesktop" | "terminalFocus"))
        }) {
            continue;
        }
        let m = rule.shortcut.resolved_modifiers(mac);
        if !claimed.insert((rule.shortcut.key.clone(), m.ctrl, m.alt, m.shift, m.meta)) {
            continue;
        }
        if rule.command.starts_with("terminal.") {
            labels
                .entry(rule.command.clone())
                .or_insert_with(|| rule.shortcut.display(mac));
        }
    }
    labels
}

#[derive(Clone)]
pub struct ShellKeys {
    actions: Rc<RefCell<Actions>>,
    installed: Rc<Cell<bool>>,
    subscription: Rc<RefCell<Option<incular::core::HardwareKeySubscription>>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    terminal_subscription: Rc<RefCell<Option<FocusKeySubscription>>>,
    local_keys: LocalKeybindings,
}

impl ShellKeys {
    pub fn new(local_keys: LocalKeybindings) -> Self {
        Self {
            actions: Rc::default(),
            installed: Rc::default(),
            subscription: Rc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            terminal_subscription: Rc::default(),
            local_keys,
        }
    }

    pub fn install(&self, cx: &BuildContext, allowed: impl Fn(Code) -> bool + 'static) {
        if self.installed.replace(true) {
            return;
        }
        let actions = self.actions.clone();
        let slot = self.subscription.clone();
        let local_keys = self.local_keys.clone();
        let allowed = Rc::new(allowed);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let terminal_slot = self.terminal_subscription.clone();
        cx.spawn_into(async {}, move |result, runtime| {
            if result.is_err() {
                return;
            }
            let held_archive_undo = Cell::new(None);
            let defaults = shell_default_bindings();
            let bindings = RefCell::new(None::<(Rc<Vec<Rule>>, Rc<Vec<Rule>>)>);
            let resolved_bindings = Rc::new(move || {
                let custom = local_keys.custom_untracked();
                let mut bindings = bindings.borrow_mut();
                if let Some((cached, resolved)) = bindings.as_ref()
                    && Rc::ptr_eq(cached, &custom)
                {
                    return Rc::clone(resolved);
                }
                let supported: Vec<_> = custom
                    .iter()
                    .filter(|rule| shell_route_code(&rule.command).is_some())
                    .cloned()
                    .collect();
                let resolved = Rc::new(merge(&defaults, &supported));
                *bindings = Some((custom, Rc::clone(&resolved)));
                resolved
            });
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            {
                let actions = actions.clone();
                let resolved_bindings = resolved_bindings.clone();
                let allowed = allowed.clone();
                // Hardware observers still notify the focused subtree. Handle
                // terminal commands in Flutter's early focus dispatch instead
                // so the matched chord cannot become PTY input.
                let terminal_listener = runtime.add_early_focus_key_handler(move |event| {
                    let m = event.modifiers;
                    let primary = if cfg!(target_os = "macos") {
                        m.meta() && !m.ctrl()
                    } else {
                        m.ctrl() && !m.meta()
                    };
                    if (event.code == Code::Comma && primary && !m.shift() && !m.alt())
                        || (event.code == Code::Escape
                            && !m.ctrl()
                            && !m.meta()
                            && !m.shift()
                            && !m.alt())
                    {
                        return KeyEventResult::Ignored;
                    }
                    if event.is_composing || !event.state.is_down() {
                        return KeyEventResult::Ignored;
                    }
                    let focused = focused_terminal(&actions);
                    let drawer = actions.borrow().drawer_scope.clone();
                    let rules = resolved_bindings();
                    let command =
                        resolve_native(&rules, event, cfg!(target_os = "macos"), &|condition| {
                            condition == "isDesktop"
                                || condition == "terminalFocus" && focused.is_some()
                                || condition == "terminalOpen"
                                    && drawer
                                        .as_ref()
                                        .is_some_and(|term| term.panel.is_active(&term.scope))
                        });
                    if command == Some("terminal.toggle") && allowed(Code::KeyJ) {
                        let toggle = actions.borrow().drawer_toggle.clone();
                        if let Some(toggle) = toggle {
                            if !event.repeat && !toggle() {
                                return KeyEventResult::Ignored;
                            }
                            return KeyEventResult::Handled;
                        }
                    }
                    let Some(term) = focused else {
                        return KeyEventResult::Ignored;
                    };
                    use butler::terminal_surface::SplitDirection;
                    let run = match command {
                        Some("terminal.split") if allowed(Code::KeyD) => {
                            Some(SplitDirection::Horizontal)
                        }
                        Some("terminal.splitVertical") if allowed(Code::KeyD) => {
                            Some(SplitDirection::Vertical)
                        }
                        Some("terminal.new") if allowed(Code::KeyN) => {
                            if !event.repeat {
                                (term.new_tab)(term.scope);
                            }
                            return KeyEventResult::Handled;
                        }
                        Some("terminal.close") if allowed(Code::KeyW) => {
                            if !event.repeat {
                                term.panel.request_close_member(&term.scope);
                            }
                            return KeyEventResult::Handled;
                        }
                        _ => return KeyEventResult::Ignored,
                    };
                    if let Some(direction) = run
                        && !event.repeat
                    {
                        term.panel.split(&term.scope, direction);
                    }
                    KeyEventResult::Handled
                });
                *terminal_slot.borrow_mut() = Some(terminal_listener);
            }
            let listener = runtime.add_hardware_key_handler(move |event| {
                let modifiers = event.modifiers;
                let primary = if cfg!(target_os = "macos") {
                    modifiers.meta() && !modifiers.ctrl()
                } else {
                    modifiers.ctrl() && !modifiers.meta()
                };
                if !event.state.is_down() {
                    if Some(event.code) == held_archive_undo.get() {
                        held_archive_undo.set(None);
                    }
                    return false;
                }
                let plain_escape = event.code == Code::Escape
                    && !modifiers.meta()
                    && !modifiers.ctrl()
                    && !modifiers.alt()
                    && !modifiers.shift();
                let settings_accelerator =
                    primary && event.code == Code::Comma && !modifiers.shift() && !modifiers.alt();
                if event.is_composing {
                    return false;
                }
                let resolved =
                    (!plain_escape && !settings_accelerator).then(|| resolved_bindings());
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let terminal_focus = focused_terminal(&actions).is_some();
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                let terminal_focus = false;
                let models_open = actions.borrow().models_open.clone();
                let models_open = models_open.is_some_and(|open| open());
                let holds = actions.borrow().holds.clone();
                let command = resolved.as_ref().and_then(|rules| {
                    resolve_native(rules, event, cfg!(target_os = "macos"), &|condition| {
                        condition == "isDesktop"
                            || condition == "terminalFocus" && terminal_focus
                            || condition == "modelPickerOpen" && models_open
                            || holds.as_ref().is_some_and(|holds| holds(condition))
                    })
                });
                // The legacy gate is a window/page guard, not a binding.
                // Remapping a command preserves its existing route policy.
                if !allowed(command.and_then(shell_route_code).unwrap_or(event.code)) {
                    return false;
                }
                if command.is_none() && !event.repeat && !terminal_focus && !plain_escape {
                    let scripts = actions.borrow().scripts.clone();
                    if scripts.is_some_and(|press| press(event)) {
                        return true;
                    }
                }
                if matches!(
                    command,
                    Some(
                        "terminal.split"
                            | "terminal.splitVertical"
                            | "terminal.new"
                            | "terminal.close"
                            | "terminal.toggle"
                    )
                ) {
                    return false; // The early focus listener owns these commands.
                }
                if event.repeat {
                    return Some(event.code) == held_archive_undo.get();
                }
                let modifier_only = matches!(
                    event.code,
                    Code::AltLeft
                        | Code::AltRight
                        | Code::ControlLeft
                        | Code::ControlRight
                        | Code::MetaLeft
                        | Code::MetaRight
                        | Code::ShiftLeft
                        | Code::ShiftRight
                );
                if !modifier_only {
                    held_archive_undo.set(None);
                    let is_undo = command == Some("thread.undo");
                    let archive = actions.borrow().archive_undo.clone();
                    if archive.is_some_and(|archive| archive(is_undo)) {
                        held_archive_undo.set(is_undo.then_some(event.code));
                        return true;
                    }
                }
                if plain_escape {
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    {
                        let drag = actions.borrow().tab_drag_cancel.clone();
                        if drag.is_some_and(|cancel| cancel()) {
                            return true;
                        }
                    }
                    if models_open {
                        let run = actions.borrow().commands.clone();
                        return run.is_some_and(|run| run(Command::Models));
                    }
                    let modal = actions.borrow().modal_dismiss.clone();
                    if modal.is_some_and(|modal| modal()) {
                        return true;
                    }
                    let search = actions.borrow().review_find.clone();
                    if search.is_some_and(|search| search(event.code, false)) {
                        return true;
                    }
                    let back = actions.borrow().file_back.clone();
                    if let Some(back) = back {
                        return back();
                    }
                    return false;
                }
                if primary
                    && !modifiers.alt()
                    && (event.code == Code::KeyG || event.code == Code::KeyF && !modifiers.shift())
                {
                    let search = actions.borrow().review_find.clone();
                    if search.is_some_and(|search| search(event.code, modifiers.shift())) {
                        return true;
                    }
                }
                if matches!(
                    command,
                    Some(
                        "diff.toggle"
                            | "rightPanel.close"
                            | "rightPanel.toggle"
                            | "rightPanel.toggleMaximized"
                    )
                ) {
                    let route = {
                        let actions = actions.borrow();
                        match command {
                            Some("diff.toggle") => actions.diff_toggle.clone(),
                            Some("rightPanel.close") => actions.right_panel_close.clone(),
                            Some("rightPanel.toggle") => actions.right_panel_toggle.clone(),
                            _ => actions.right_panel_maximize.clone(),
                        }
                    };
                    return route.is_some_and(|run| run());
                }
                if let Some(command) = command.and_then(Command::named) {
                    let run = actions.borrow().commands.clone();
                    return run.is_some_and(|run| run(command));
                }
                let action = {
                    let actions = actions.borrow();
                    if settings_accelerator {
                        // T3 desktop's Settings menu accelerator is outside
                        // its editable command registry.
                        actions.settings.clone()
                    } else {
                        match command {
                            Some("sidebar.toggle") => actions.sidebar.clone(),
                            Some("threadPanel.toggle") => actions.thread_details.clone(),
                            Some("chat.find") => actions.find_thread.clone(),
                            Some("commandPalette.toggle") => actions.palette.clone(),
                            Some("filePicker.toggle") => actions.file_picker.clone(),
                            Some("projectSearch.toggle") => actions.content_search.clone(),
                            Some("chat.newLocal") => actions.new_here.clone(),
                            Some("chat.new") => actions.new_thread.clone(),
                            Some("chat.newWithoutProject") => actions.scratch.clone(),
                            _ => None,
                        }
                    }
                };
                if let Some(action) = action {
                    action();
                    true
                } else {
                    false
                }
            });
            *slot.borrow_mut() = Some(listener);
        });
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_terminal_scope(
        &self,
        panel: crate::terminal_panel::Panel,
        scope: Option<crate::right_panel_layout::Scope>,
        new_tab: Rc<dyn Fn(crate::right_panel_layout::Scope) -> bool>,
    ) {
        self.actions.borrow_mut().terminal_scope = scope.map(|scope| TerminalScope {
            panel,
            scope,
            new_tab,
        });
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_drawer_scope(
        &self,
        owner: crate::terminal_panel::Panel,
        scope: Option<crate::right_panel_layout::Scope>,
        toggle: Option<Rc<dyn Fn() -> bool>>,
    ) {
        let mut actions = self.actions.borrow_mut();
        actions.drawer_scope = scope.map(|scope| {
            let panel = owner.clone();
            TerminalScope {
                panel: owner,
                scope,
                new_tab: Rc::new(move |scope| panel.open(scope).is_ok()),
            }
        });
        actions.drawer_toggle = toggle;
    }

    pub fn set_sidebar(&self, action: impl Fn() + 'static) {
        self.actions.borrow_mut().sidebar = Some(Rc::new(action));
    }

    pub fn set_palette(&self, action: impl Fn() + 'static) {
        self.actions.borrow_mut().palette = Some(Rc::new(action));
    }

    pub fn run_current_project_draft(&self) {
        let action = self.actions.borrow().new_here.clone();
        if let Some(action) = action {
            action();
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn run_right_panel_toggle(&self) {
        let action = self.actions.borrow().right_panel_toggle.clone();
        if let Some(action) = action {
            action();
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn run_drawer_toggle(&self) {
        let action = self.actions.borrow().drawer_toggle.clone();
        if let Some(action) = action {
            action();
        }
    }

    pub fn set_settings(&self, action: impl Fn() + 'static) {
        self.actions.borrow_mut().settings = Some(Rc::new(action));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_modal_dismiss(&self, callback: impl Fn() -> bool + 'static) {
        self.actions.borrow_mut().modal_dismiss = Some(Rc::new(callback));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_review_find(&self, action: impl Fn(Code, bool) -> bool + 'static) {
        self.actions.borrow_mut().review_find = Some(Rc::new(action));
    }

    pub fn set_threads(&self, choose: impl Fn() + 'static, here: Option<impl Fn() + 'static>) {
        let mut actions = self.actions.borrow_mut();
        actions.new_thread = Some(Rc::new(choose));
        actions.new_here = here.map(|action| Rc::new(action) as Action);
    }

    pub fn set_commands(
        &self,
        run: Rc<dyn Fn(Command) -> bool>,
        models_open: impl Fn() -> bool + 'static,
        holds: impl Fn(&str) -> bool + 'static,
    ) {
        let mut actions = self.actions.borrow_mut();
        actions.commands = Some(run);
        actions.models_open = Some(Rc::new(models_open));
        actions.holds = Some(Rc::new(holds));
    }

    pub fn set_scripts(&self, handler: Option<Rc<dyn Fn(&KeyboardEvent) -> bool>>) {
        self.actions.borrow_mut().scripts = handler;
    }

    pub fn set_archive_undo(&self, handler: Option<Rc<dyn Fn(bool) -> bool>>) {
        self.actions.borrow_mut().archive_undo = handler;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_diff_toggle(&self, action: Option<Rc<dyn Fn() -> bool>>) {
        self.actions.borrow_mut().diff_toggle = action;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_right_panel_toggle(&self, action: Option<Rc<dyn Fn() -> bool>>) {
        self.actions.borrow_mut().right_panel_toggle = action;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_right_panel_close(&self, action: Option<Rc<dyn Fn() -> bool>>) {
        self.actions.borrow_mut().right_panel_close = action;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_right_panel_maximize(&self, action: Option<Rc<dyn Fn() -> bool>>) {
        self.actions.borrow_mut().right_panel_maximize = action;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_tab_drag_cancel(&self, cancel: Rc<dyn Fn() -> bool>) {
        self.actions.borrow_mut().tab_drag_cancel = Some(cancel);
    }

    pub fn set_thread_view(&self, find: Option<Action>, details: Option<Action>) {
        let mut actions = self.actions.borrow_mut();
        actions.find_thread = find;
        actions.thread_details = details;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_file_picker(&self, action: impl Fn() + 'static) {
        self.actions.borrow_mut().file_picker = Some(Rc::new(action));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_content_search(&self, action: impl Fn() + 'static) {
        self.actions.borrow_mut().content_search = Some(Rc::new(action));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn set_file_back(&self, action: Option<impl Fn() -> bool + 'static>) {
        self.actions.borrow_mut().file_back =
            action.map(|action| Rc::new(action) as Rc<dyn Fn() -> bool>);
    }

    pub fn set_scratch(&self, scratch: Option<Action>) {
        self.actions.borrow_mut().scratch = scratch;
    }

    pub fn run_thread_find(&self) {
        let action = self.actions.borrow().find_thread.clone();
        if let Some(action) = action {
            action();
        }
    }

    pub fn clear_threads(&self) {
        let mut actions = self.actions.borrow_mut();
        actions.commands = None;
        actions.models_open = None;
        actions.holds = None;
        actions.new_thread = None;
        actions.new_here = None;
        actions.find_thread = None;
        actions.thread_details = None;
        actions.diff_toggle = None;
        actions.right_panel_close = None;
        actions.right_panel_toggle = None;
        actions.right_panel_maximize = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn terminal_hints_respect_replacements_and_conflicts_in_active_scope() {
        let base = terminal_shortcut_labels(&[], false);
        assert_eq!(base.get("terminal.new").map(String::as_str), Some("Ctrl+N"));
        let remaps = [
            Rule::compile("terminal.new", "mod+alt+n", Some("terminalFocus")).unwrap(),
            Rule::compile("terminal.split", "mod+k", Some("terminalFocus")).unwrap(),
            Rule::compile("commandPalette.toggle", "mod+k", Some("terminalFocus")).unwrap(),
            Rule::compile("terminal.close", "mod+w", Some("false")).unwrap(),
        ];
        let changed = terminal_shortcut_labels(&remaps, false);
        assert_eq!(
            changed.get("terminal.new").map(String::as_str),
            Some("Ctrl+Alt+N")
        );
        assert!(!changed.contains_key("terminal.split"));
        assert!(!changed.contains_key("terminal.close"));
        assert_eq!(
            terminal_shortcut_labels(&[], true)
                .get("terminal.new")
                .map(String::as_str),
            Some("⌘N")
        );
    }

    #[test]
    fn pinned_sidebar_action_uses_the_logical_letter_in_the_mounted_workspace() {
        probe_sidebar(
            None,
            (KeyboardKey::Character("a".into()), Code::KeyB),
            (KeyboardKey::Character("b".into()), Code::KeyA),
        );
    }

    #[test]
    fn startup_loads_the_saved_sidebar_binding_instead_of_the_default() {
        probe_sidebar(
            Some(r#"[{"command":"sidebar.toggle","key":"mod+f9","when":"isDesktop"}]"#),
            (KeyboardKey::Character("b".into()), Code::KeyB),
            (KeyboardKey::Named(NamedKey::F9), Code::F9),
        );
    }

    #[test]
    fn malformed_binding_file_leaves_default_shortcuts_active() {
        probe_sidebar(
            Some("{ not even an array"),
            (KeyboardKey::Named(NamedKey::F9), Code::F9),
            (KeyboardKey::Character("b".into()), Code::KeyB),
        );
    }

    fn probe_sidebar(
        config: Option<&str>,
        nonactivating: (KeyboardKey, Code),
        activating: (KeyboardKey, Code),
    ) {
        use butler::profile::Profile;
        use std::{
            fs,
            path::PathBuf,
            thread,
            time::{Duration, Instant},
        };

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Fixture(std::env::temp_dir().join(format!(
            "butler-keybinding-workspace-{}",
            uuid::Uuid::new_v4()
        )));
        let path = temp.0.join("profile");
        let profile = Profile::new(&path);
        profile.complete_onboarding().unwrap();
        if let Some(config) = config {
            fs::write(path.join("keybindings.json"), config).unwrap();
        }
        let mut app =
            crate::application(Some(path), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            assert!((0..60).any(|_| {
                if simulation.focus("Settings").is_ok() {
                    true
                } else {
                    thread::sleep(Duration::from_millis(4));
                    false
                }
            }));
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let chord = |(key, code): (KeyboardKey, Code)| {
                simulation.key_down(modifier).unwrap();
                simulation.press_key(key, code).unwrap();
                simulation.key_up(modifier).unwrap();
            };
            chord(nonactivating);
            simulation.focus("Settings").unwrap();
            chord(activating);
            assert!(simulation.focus("Settings").is_err());
            simulation.focus("Add project").unwrap();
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
                assert!(!profile.sidebar_open().unwrap());
                return;
            }
            thread::park_timeout(Duration::from_millis(4));
        }
        panic!("layout-aware shortcut UI fixture did not finish");
    }
}
