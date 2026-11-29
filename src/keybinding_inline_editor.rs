//! Inline capture replaces a single rendered shortcut pill, not the row or
//! its identity. Writes run through the same scoped mutation queue as Add.
use super::{ConditionEditor, Editor, recording::RecordingField};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::{
    keybinding_rows::{Draft, Identity, Mutation, Row as BindingRow},
    keybindings::Shortcut,
};
use incular::{gestures::KeyEventResult, prelude::*};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Default)]
pub(in super::super) struct Sessions(Rc<RefCell<HashMap<Identity, Inline>>>);

#[derive(Clone)]
pub(in super::super) struct Inline {
    draft: Signal<Draft>,
    recorder: RecordingField,
    when: ConditionEditor,
    restore_pill: Signal<bool>,
    pill_focus: FocusNode,
}

impl Sessions {
    pub(in super::super) fn for_row(&self, row: &BindingRow) -> Inline {
        self.0
            .borrow_mut()
            .entry(row.identity.clone())
            .or_insert_with(|| {
                let draft = Signal::new(Draft::for_row(row.clone()));
                Inline {
                    recorder: RecordingField::new(draft.clone()),
                    when: ConditionEditor::new(draft.clone()),
                    draft,
                    restore_pill: Signal::new(false),
                    pill_focus: FocusNode::new(),
                }
            })
            .clone()
    }

    pub(in super::super) fn retain(&self, keep: impl FnMut(&Identity) -> bool) {
        let mut keep = keep;
        self.0.borrow_mut().retain(|identity, _| keep(identity));
    }
}

impl Inline {
    pub(in super::super) fn condition_view(
        &self,
        title: &'static str,
        unassigned_help: Option<Widget>,
    ) -> Widget {
        let edit = self.clone();
        Builder::new(move |_| {
            if let Some(help) = &unassigned_help
                && edit.draft.get().save_request().is_none()
            {
                return help.clone();
            }
            edit.when.view(format!("Edit when clause for {title}"))
        })
        .into()
    }

    pub(in super::super) fn view(
        &self,
        editor: Editor,
        title: &'static str,
        row: BindingRow,
        pill: Widget,
        compact: bool,
    ) -> Widget {
        let edit = self.clone();
        Builder::new(move |_| {
            let draft = edit.draft.get();
            let saving = editor.is_saving();
            let height = if compact { 32.0 } else { 28.0 };
            if !draft.recording()
                && draft.save_request().is_none()
                && draft.key() == row.identity.key
            {
                let shortcut = if row.unassigned {
                    "Unassigned".to_string()
                } else {
                    Shortcut::parse(&row.identity.key)
                        .map(|shortcut| shortcut.display(cfg!(target_os = "macos")))
                        .unwrap_or_else(|| row.identity.key.clone())
                };
                let clicked = edit.clone();
                let gained = edit.restore_pill.clone();
                let show_input = move || {
                    clicked.restore_pill.set(false);
                    let mut state = clicked.draft.get();
                    state.set_recording(true);
                    clicked.draft.set(state);
                };
                let activate = show_input.clone();
                return Focus::new(
                    Button::with_child(
                        format!("Edit shortcut for {title}: {shortcut}"),
                        pill.clone(),
                    )
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(Color::TRANSPARENT)
                            .padding(EdgeInsets::symmetric(6.0, 0.0))
                            .border_radius(6.0)
                            .height(height),
                    )
                    .enabled(!saving)
                    .on_click(show_input),
                )
                .node(edit.pill_focus.clone())
                .autofocus(edit.restore_pill.get())
                .on_key_event(move |node, event| {
                    if node.has_primary_focus()
                        && event.state.is_down()
                        && matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
                    {
                        activate();
                        KeyEventResult::Handled
                    } else {
                        KeyEventResult::Ignored
                    }
                })
                .on_focus_change(move |focused| {
                    if focused {
                        gained.set(false);
                    }
                })
                .include_semantics(false)
                .into();
            }
            let restore = edit.restore_pill.clone();
            let field = edit.recorder.view_with_autofocus(
                format!("Keybinding for {title}"),
                compact,
                draft.recording(),
                move || {
                    restore.set(true);
                },
            );
            let mut widgets = Vec::new();
            if let Some(change) = draft.save_request() {
                let save = editor.clone();
                widgets.push(
                    Button::new(if saving { "Saving" } else { "Save" })
                        .style(
                            ButtonStyle::new()
                                .height(height)
                                .variant(ButtonVariant::Primary),
                        )
                        .enabled(!saving)
                        .on_click(move || save.queue(Mutation::Save(change.clone()), false))
                        .into(),
                );
            }
            widgets.push(field);
            Row::new(widgets)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .spacing(6.0)
                .into()
        })
        .into()
    }
}
