//! "Are you sure?", asked over the window before something is done.

use crate::archive_settings::destructive_confirmation_overlay;
use incular::prelude::*;
use std::{cell::RefCell, rc::Rc};

type Act = Rc<dyn Fn()>;

#[derive(Clone)]
pub struct Question {
    /// The title and the words under it.
    asked: Signal<Option<(String, &'static str)>>,
    act: Rc<RefCell<Option<Act>>>,
    focus: Signal<(FocusNode, FocusNode)>,
}

impl Default for Question {
    fn default() -> Self {
        Self {
            asked: Signal::new(None),
            act: Rc::default(),
            focus: Signal::new((FocusNode::new(), FocusNode::new())),
        }
    }
}

impl Question {
    pub fn ask(&self, title: String, words: &'static str, act: impl Fn() + 'static) {
        let focus = (FocusNode::new(), FocusNode::new());
        // The safe answer has the keyboard first.
        focus.0.request_focus();
        self.focus.set(focus);
        self.act.replace(Some(Rc::new(act)));
        self.asked.set(Some((title, words)));
    }

    pub fn overlay(&self, underneath: Widget) -> Widget {
        let Some((title, words)) = self.asked.get() else {
            return underneath;
        };
        let (cancel, confirm) = self.focus.get();
        let (no, yes) = (self.clone(), self.clone());
        destructive_confirmation_overlay(
            underneath,
            title,
            words.into(),
            cancel,
            confirm,
            Rc::new(move || {
                no.close();
            }),
            Rc::new(move || {
                if let Some(act) = yes.close() {
                    act();
                }
            }),
        )
    }

    fn close(&self) -> Option<Act> {
        self.asked.set(None);
        self.act.take()
    }
}
