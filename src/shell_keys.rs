//! Workspace shortcuts owned by the focused desktop window, not an editor.
use incular::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Action = Rc<dyn Fn()>;

#[derive(Default)]
struct Actions {
    sidebar: Option<Action>,
    settings: Option<Action>,
    palette: Option<Action>,
    new_thread: Option<Action>,
    new_here: Option<Action>,
}

#[derive(Clone, Default)]
pub struct ShellKeys {
    actions: Rc<RefCell<Actions>>,
    installed: Rc<Cell<bool>>,
    subscription: Rc<RefCell<Option<incular::core::HardwareKeySubscription>>>,
}

impl ShellKeys {
    pub fn install(&self, cx: &BuildContext, allowed: impl Fn(Code) -> bool + 'static) {
        if self.installed.replace(true) {
            return;
        }
        let actions = self.actions.clone();
        let slot = self.subscription.clone();
        cx.spawn_into(async {}, move |result, runtime| {
            if result.is_err() {
                return;
            }
            let listener = runtime.add_hardware_key_handler(move |event| {
                let modifiers = event.modifiers;
                let primary = if cfg!(target_os = "macos") {
                    modifiers.meta() && !modifiers.ctrl()
                } else {
                    modifiers.ctrl() && !modifiers.meta()
                };
                if !event.state.is_down()
                    || event.repeat
                    || event.is_composing
                    || !primary
                    || modifiers.alt()
                    || !allowed(event.code)
                {
                    return false;
                }
                let action = {
                    let actions = actions.borrow();
                    match (event.code, modifiers.shift()) {
                        (Code::KeyB, false) => actions.sidebar.clone(),
                        (Code::Comma, false) => actions.settings.clone(),
                        (Code::KeyK, false) => actions.palette.clone(),
                        (Code::KeyN, true) => actions.new_here.clone(),
                        (Code::KeyN, false) | (Code::KeyO, true) => actions.new_thread.clone(),
                        _ => None,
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

    pub fn set_settings(&self, action: impl Fn() + 'static) {
        self.actions.borrow_mut().settings = Some(Rc::new(action));
    }

    pub fn set_threads(&self, choose: impl Fn() + 'static, here: Option<impl Fn() + 'static>) {
        let mut actions = self.actions.borrow_mut();
        actions.new_thread = Some(Rc::new(choose));
        actions.new_here = here.map(|action| Rc::new(action) as Action);
    }

    pub fn clear_threads(&self) {
        let mut actions = self.actions.borrow_mut();
        actions.new_thread = None;
        actions.new_here = None;
    }
}
