//! Inline Add Keybinding form. The grant is supplied by the environment
//! boundary, never inferred from the existence of a local config file.
use super::{INK, MUTED, icon, label};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::{
    keybinding_conditions::{Change, ConditionBuilder},
    keybinding_config::Entry,
    keybinding_rows::{
        Draft, EnvironmentAccess, LocalTarget, Mutation, ScopeAccess, conflict_labels,
        edit_local_scope,
    },
    keybindings::{When, command_options, defaults},
    profile::Profile,
};
use incular::{
    gestures::KeyEventResult,
    prelude::*,
    widgets::{MenuController, RawMenuAnchor, RawTooltip},
};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[path = "keybinding_recording_field.rs"]
mod recording;
use recording::RecordingField;

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Target {
    pub(super) id: String,
    pub(super) profile: Profile,
    pub(super) grant: EnvironmentAccess,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Scope {
    pub(super) primary: Option<String>,
    pub(super) targets: Vec<Target>,
}

impl Scope {
    pub(super) fn owned_desktop(profile: Profile) -> Self {
        const DESKTOP_ID: &str = "owned-desktop";
        Self {
            primary: Some(DESKTOP_ID.into()),
            targets: vec![Target {
                id: DESKTOP_ID.into(),
                profile,
                grant: EnvironmentAccess {
                    keybindings_write: true,
                    editor_operate: false,
                    keybindings_path_known: true,
                },
            }],
        }
    }

    pub(super) fn can_save(&self) -> bool {
        let connected: Vec<_> = self.targets.iter().map(|target| target.grant).collect();
        ScopeAccess {
            primary: self
                .targets
                .iter()
                .find(|t| Some(t.id.as_str()) == self.primary.as_deref())
                .map(|t| t.grant),
            connected: &connected,
        }
        .can_save_or_remove()
    }

    fn save(self, mutation: Mutation) -> Result<(), String> {
        let entries = defaults()
            .into_iter()
            .map(|rule| Entry {
                command: rule.command,
                key: rule.shortcut.input(),
                when: rule.when.as_ref().map(When::input_expression),
            })
            .collect::<Vec<_>>();
        let targets = self
            .targets
            .iter()
            .map(|target| LocalTarget {
                id: &target.id,
                profile: &target.profile,
                grant: target.grant,
            })
            .collect::<Vec<_>>();
        let known = |id: &str| command_options().iter().any(|(command, _)| *command == id);
        let result = edit_local_scope(
            self.primary.as_deref(),
            &targets,
            &mutation,
            &entries,
            &known,
        )
        .map_err(|_| "The current environment cannot change this keybinding.".to_owned())?;
        if let Some((_, Err(error))) = result.into_iter().find(|(_, result)| result.is_err()) {
            Err(error.to_string())
        } else {
            Ok(())
        }
    }
}

#[derive(Clone)]
pub(super) struct Editor {
    draft: Signal<Draft>,
    recorder: RecordingField,
    pub(super) active: Signal<bool>,
    saving: Signal<bool>,
    error: Signal<Option<String>>,
    pending: Rc<RefCell<Option<Mutation>>>,
    commands: MenuController,
    command_focus: FocusNode,
    command_index: Signal<usize>,
    command_scroll: ScrollController,
    command_prefix: Rc<RefCell<Option<(Instant, String)>>>,
    condition_menu: MenuController,
    condition: Signal<ConditionBuilder>,
    condition_input: TextEditingController,
}

impl Editor {
    pub(super) fn new() -> Self {
        let draft = Signal::new(Draft::new());
        Self {
            recorder: RecordingField::new(draft.clone()),
            draft,
            active: Signal::new(false),
            saving: Signal::new(false),
            error: Signal::new(None),
            pending: Rc::default(),
            commands: MenuController::new(),
            command_focus: FocusNode::new(),
            command_index: Signal::new(0),
            command_scroll: ScrollController::default(),
            command_prefix: Rc::default(),
            condition_menu: MenuController::new(),
            condition: Signal::new(ConditionBuilder::new(None)),
            condition_input: TextEditingController::new(),
        }
    }

    pub(super) fn begin(&self) {
        if self.saving.get() || self.active.get() {
            return;
        }
        self.draft.set(Draft::new());
        self.error.set(None);
        self.condition.set(ConditionBuilder::new(None));
        self.condition_input.set_text("");
        self.active.set(true);
    }

    pub(super) fn cancel(&self) {
        if !self.saving.get() {
            if self.commands.is_open() {
                self.commands.close();
            }
            if self.condition_menu.is_open() {
                self.condition_menu.close();
            }
            self.active.set(false);
        }
    }

    pub(super) fn poll(&self, cx: &BuildContext, scope: Option<&Scope>) {
        // The signal wakes the enclosing Settings frame after the click. This
        // reservation is consumed once, even if the route is closed meanwhile.
        if !self.saving.get() {
            return;
        }
        let Some(mutation) = self.pending.borrow_mut().take() else {
            return;
        };
        let Some(scope) = scope.cloned() else {
            self.saving.set(false);
            return;
        };
        let editor = self.clone();
        cx.spawn_blocking(
            move || scope.save(mutation),
            move |result, _| {
                editor.saving.set(false);
                match result {
                    Ok(Ok(())) => editor.cancel(),
                    Ok(Err(error)) => {
                        editor.error.set(Some(error));
                    }
                    Err(_) => {
                        editor
                            .error
                            .set(Some("The keybinding was not saved.".into()));
                    }
                }
            },
        );
    }

    fn save(&self) {
        if self.saving.get() {
            return;
        }
        let Some(request) = self.draft.get().save_request() else {
            return;
        };
        self.error.set(None);
        *self.pending.borrow_mut() = Some(Mutation::Save(request));
        self.saving.set(true);
    }

    fn choose(&self, index: usize) {
        if let Some((command, _)) = command_options().get(index) {
            let mut draft = self.draft.get();
            draft.select_command(*command);
            self.draft.set(draft);
            self.commands.close();
            self.command_focus.request_focus();
        }
    }

    fn command_choice(&self, compact: bool) -> Widget {
        let editor = self.clone();
        let item_height = if compact { 32.0 } else { 28.0 };
        let focus = self.command_focus.clone();
        let panel = RawMenuAnchor::new(self.commands.clone(), move |_, placement| {
            let width = 322.0_f32.min((placement.overlay_size.width - 16.0).max(0.0));
            let height = 288.0_f32.min((placement.overlay_size.height - 16.0).max(0.0));
            let x = placement
                .anchor_rect
                .origin
                .x
                .min((placement.overlay_size.width - width - 8.0).max(8.0));
            let y = (placement.anchor_rect.origin.y + placement.anchor_rect.size.height + 4.0)
                .min((placement.overlay_size.height - height - 8.0).max(8.0));
            let selection = editor.clone();
            let group = placement.tap_region_group_id.clone();
            let node = Builder::new(move |_| {
                let index = selection.command_index.get();
                let rows: Vec<Widget> = command_options()
                    .iter()
                    .enumerate()
                    .map(|(i, (_, caption))| {
                        let selection = selection.clone();
                        Button::new(*caption)
                            .style(
                                ButtonStyle::new()
                                    .variant(ButtonVariant::Ghost)
                                    .background(if index == i {
                                        Color::rgba(244, 244, 245, 255)
                                    } else {
                                        Color::TRANSPARENT
                                    })
                                    .fixed_size(Size::new((width - 10.0).max(0.0), item_height))
                                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                                    .alignment(Alignment::CENTER_LEFT)
                                    .border_radius(4.0)
                                    .text_style(
                                        crate::typography::interface()
                                            .font_size(if compact { 16.0 } else { 14.0 })
                                            .line_height_absolute(20.0),
                                    ),
                            )
                            .on_click(move || selection.choose(i))
                            .into()
                    })
                    .collect();
                let view = SingleChildScrollView::new(
                    Column::new(rows)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .controller(selection.command_scroll.clone());
                let close = selection.commands.clone();
                let card = Container::new()
                    .width(width)
                    .height(height)
                    .padding(EdgeInsets::all(4.0))
                    .decoration(
                        BoxDecoration::new()
                            .color(Color::WHITE)
                            .border(Border::new(1.0, Color::rgba(228, 228, 231, 255)))
                            .border_radius(BorderRadius::circular(8.0)),
                    )
                    .child(view);
                TapRegion::new(card)
                    .group_id(group.clone())
                    .on_tap_outside(move |_| close.close())
                    .into()
            });
            Stack::new([Positioned::new(node).left(x).top(y).width(width)]).into()
        })
        .child_focus_node(focus.clone());
        let caption = self
            .draft
            .get()
            .command()
            .and_then(|id| {
                command_options()
                    .iter()
                    .find(|(candidate, _)| *candidate == id)
            })
            .map_or("Command", |(_, caption)| *caption);
        let row = Row::new([
            Expanded::new(label(
                caption,
                if compact { 16.0 } else { 14.0 },
                20.0,
                FontWeight::W400,
                if caption == "Command" { MUTED } else { INK },
            ))
            .into(),
            icon("chevron-down", 14.0, MUTED),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(6.0);
        let toggle = self.clone();
        let trigger = Button::with_child("Command", row.into())
            .style(
                ButtonStyle::new()
                    .fixed_size(Size::new(224.0, item_height))
                    .padding(EdgeInsets::symmetric(9.0, 0.0)),
            )
            .on_click(move || {
                if toggle.commands.is_open() {
                    toggle.commands.close();
                } else {
                    let current = toggle
                        .draft
                        .get()
                        .command()
                        .and_then(|id| {
                            command_options()
                                .iter()
                                .position(|(candidate, _)| *candidate == id)
                        })
                        .unwrap_or(0);
                    toggle.command_index.set(current);
                    toggle.command_prefix.borrow_mut().take();
                    toggle.command_focus.request_focus();
                    toggle.commands.open(None);
                }
            });
        let key = self.clone();
        panel
            .child(
                Focus::new(trigger)
                    .node(focus)
                    .include_semantics(false)
                    .on_key_event(move |_, event| {
                        if !key.commands.is_open() || !event.state.is_down() {
                            return KeyEventResult::Ignored;
                        }
                        let index = key.command_index.get();
                        let last = command_options().len() - 1;
                        let next = match event.code {
                            Code::ArrowUp => index.checked_sub(1).unwrap_or(last),
                            Code::ArrowDown => {
                                if index < last {
                                    index + 1
                                } else {
                                    0
                                }
                            }
                            Code::Home => 0,
                            Code::End => last,
                            Code::Escape | Code::Tab => {
                                key.commands.close();
                                return if event.code == Code::Tab {
                                    KeyEventResult::Ignored
                                } else {
                                    KeyEventResult::Handled
                                };
                            }
                            Code::Enter | Code::Space => {
                                key.choose(index);
                                return KeyEventResult::Handled;
                            }
                            _ => {
                                let KeyboardKey::Character(character) = &event.key else {
                                    return KeyEventResult::Ignored;
                                };
                                if event.modifiers.ctrl()
                                    || event.modifiers.meta()
                                    || event.modifiers.alt()
                                    || character.is_empty()
                                {
                                    return KeyEventResult::Ignored;
                                }
                                let mut prefix = key.command_prefix.borrow_mut();
                                let now = Instant::now();
                                let letter = character.to_lowercase();
                                prefix.get_or_insert_with(|| (now, String::new()));
                                if prefix.as_ref().is_some_and(|(previous, _)| {
                                    now.duration_since(*previous) > Duration::from_millis(700)
                                }) {
                                    *prefix = Some((now, String::new()));
                                }
                                let (previous, text) = prefix.as_mut().expect("prefix initialized");
                                let same_repeat = !text.is_empty()
                                    && text
                                        .chars()
                                        .all(|character| letter == character.to_string());
                                text.push_str(&letter);
                                *previous = now;
                                let needle = if same_repeat {
                                    letter.as_str()
                                } else {
                                    text.as_str()
                                };
                                (1..=last + 1)
                                    .map(|step| (index + step) % (last + 1))
                                    .find(|candidate| {
                                        command_options()[*candidate]
                                            .1
                                            .to_lowercase()
                                            .starts_with(needle)
                                    })
                                    .unwrap_or(index)
                            }
                        };
                        key.command_index.set(next);
                        let offset = key.command_scroll.offset();
                        let target = next as f32 * item_height;
                        if target < offset || target > offset + 288.0 - item_height - 16.0 {
                            key.command_scroll.jump_to(target);
                        }
                        KeyEventResult::Handled
                    }),
            )
            .into()
    }

    fn condition_control(&self) -> Widget {
        let draft = self.draft.get();
        let expression = draft.condition();
        let control = self.clone();
        let title = if expression.is_empty() {
            "Always".to_owned()
        } else {
            expression
        };
        let trigger = Button::with_child(
            "Edit when clause for new keybinding",
            Row::new([
                label(title, 11.0, 16.0, FontWeight::W500, MUTED),
                icon("chevron-down", 14.0, MUTED),
            ])
            .spacing(2.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .main_axis_size(MainAxisSize::Min)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .height(20.0)
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .padding(EdgeInsets::symmetric(6.0, 0.0)),
        )
        .on_click(move || {
            if control.condition_menu.is_open() {
                control.condition_menu.close();
                return;
            }
            let builder = ConditionBuilder::new(control.draft.get().condition_node());
            control.condition_input.set_text(builder.source());
            control.condition.set(builder);
            control.condition_menu.open(None);
        });
        let panel = self.clone();
        let closed = self.clone();
        let trigger = RawMenuAnchor::new(self.condition_menu.clone(), move |_, placement| {
            let width = 578.0_f32.min((placement.overlay_size.width - 16.0).max(0.0));
            let x = placement
                .anchor_rect
                .origin
                .x
                .clamp(8.0, (placement.overlay_size.width - width - 8.0).max(8.0));
            let y = placement.anchor_rect.origin.y + placement.anchor_rect.size.height + 6.0;
            let room = (placement.overlay_size.height - y - 8.0).max(0.0);
            let panel = panel.clone();
            let group = placement.tap_region_group_id.clone();
            let content = Builder::new(move |_| {
                let close = panel.condition_menu.clone();
                let menu = Container::new()
                    .width(width)
                    .constraints(Constraints::new(0.0, width, 0.0, room))
                    .padding(EdgeInsets::all(16.0))
                    .decoration(
                        BoxDecoration::new()
                            .color(Color::WHITE)
                            .border(Border::new(1.0, Color::rgba(228, 228, 231, 255)))
                            .border_radius(BorderRadius::circular(8.0)),
                    )
                    .child(SingleChildScrollView::new(panel.condition_panel()));
                TapRegion::new(menu)
                    .group_id(group.clone())
                    .on_tap_outside(move |_| close.close())
                    .into()
            });
            Stack::new([Positioned::new(content).left(x).top(y).width(width)]).into()
        })
        .on_close(move || {
            let mut draft = closed.draft.get();
            draft.close_condition_editor();
            closed.draft.set(draft);
        })
        .child(trigger);
        Row::new([
            label("When", 12.0, 12.0, FontWeight::W400, MUTED),
            trigger.into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(6.0)
        .into()
    }

    fn condition_panel(&self) -> Widget {
        let edit = self.clone();
        let add = self.clone();
        let group = self.clone();
        let clear = self.clone();
        let button = |name, click: Rc<dyn Fn()>| -> Widget {
            Button::new(name)
                .style(ButtonStyle::new().height(26.0))
                .on_click(move || click())
                .into()
        };
        let controls = Row::new([
            label("When", 14.0, 20.0, FontWeight::W500, INK),
            button(
                "Condition",
                Rc::new(move || add.edit_condition(Some(false))),
            ),
            button("Group", Rc::new(move || group.edit_condition(Some(true)))),
            button(
                "Clear all conditions",
                Rc::new(move || clear.edit_condition(None)),
            ),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(8.0);
        let input = EditableText::new(self.condition_input.clone())
            .style(
                crate::typography::interface()
                    .font_size(12.0)
                    .line_height_absolute(18.0),
            )
            .placeholder("Always")
            .on_changed(move |text| {
                let mut builder = edit.condition.get();
                builder.set_source(text.to_owned());
                let mut draft = edit.draft.get();
                draft.set_condition(builder.source());
                edit.draft.set(draft);
                edit.condition.set(builder);
            });
        let input = Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(8.0, 2.0))
            .decoration(
                BoxDecoration::new()
                    .color(Color::WHITE)
                    .border(Border::new(1.0, Color::rgba(212, 212, 216, 255)))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(Widget::from(input).accessibility_label("When expression"));
        let mut items = vec![controls.into(), input.into()];
        let condition = self.condition.get();
        if !condition.is_valid() {
            items.push(label(
                "Use variables with !, &&, ||, and parentheses.",
                12.0,
                16.0,
                FontWeight::W400,
                crate::ui::DESTRUCTIVE,
            ));
        } else if !condition.unknown_names().is_empty() {
            items.push(label(
                format!(
                    "Unknown variables: {}",
                    condition.unknown_names().join(", ")
                ),
                12.0,
                16.0,
                FontWeight::W400,
                MUTED,
            ));
        }
        Column::new(items)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .main_axis_size(MainAxisSize::Min)
            .spacing(8.0)
            .into()
    }

    fn edit_condition(&self, group: Option<bool>) {
        let mut builder = self.condition.get();
        let changed = if let Some(group) = group {
            builder.append_at_root(group)
        } else {
            builder.edit(&[], Change::Remove)
        };
        if changed {
            self.condition_input.set_text(builder.source());
            let mut draft = self.draft.get();
            draft.set_condition(builder.source());
            self.draft.set(draft);
            self.condition.set(builder);
        }
    }

    pub(super) fn view(
        &self,
        compact: bool,
        inset: f32,
        rows: Vec<butler::keybinding_rows::Row>,
    ) -> Widget {
        let save_action = self.clone();
        let cancel = self.clone();
        let draft = self.draft.get();
        let recording_name = draft
            .command()
            .and_then(|id| {
                command_options()
                    .iter()
                    .find(|(candidate, _)| *candidate == id)
            })
            .map_or_else(
                || "Keybinding for new keybinding".into(),
                |(_, title)| format!("Keybinding for {title}"),
            );
        let saving = self.saving.get();
        let height = if compact { 32.0 } else { 28.0 };
        let mut controls = vec![self.command_choice(compact)];
        let conflicts = conflict_labels(
            &rows,
            None,
            draft.key(),
            &draft.condition(),
            cfg!(target_os = "macos"),
            |id| {
                command_options()
                    .iter()
                    .find(|(candidate, _)| *candidate == id)
                    .map_or_else(|| id.to_owned(), |(_, title)| (*title).to_owned())
            },
        );
        if !conflicts.is_empty() {
            let names = conflicts[..conflicts.len().min(3)].join(", ");
            let warning = if conflicts.len() > 3 {
                format!("Conflicts with {names}, and more.")
            } else {
                format!("Conflicts with {names}.")
            };
            let trigger = Widget::from(
                Container::new()
                    .width(20.0)
                    .height(20.0)
                    .alignment(Alignment::CENTER)
                    .child(icon("triangle-alert", 14.0, Color::rgba(254, 154, 0, 255))),
            )
            .accessibility_label(warning.clone());
            controls.push(RawTooltip::new(
                format!("{warning} The most recent matching binding wins when both conditions can apply."),
                trigger,
            ).prefer_below(false).into());
        }
        controls.extend([
            self.recorder.view(recording_name, compact, || {}),
            Button::new(if saving { "Saving" } else { "Save" })
                .style(
                    ButtonStyle::new()
                        .height(height)
                        .variant(ButtonVariant::Primary),
                )
                .enabled(!saving && draft.save_request().is_some())
                .on_click(move || save_action.save())
                .into(),
            Button::with_child("Cancel new keybinding", icon("x", 14.0, MUTED))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .background(Color::TRANSPARENT)
                        .fixed_size(Size::new(height, height))
                        .padding(EdgeInsets::ZERO),
                )
                .enabled(!saving)
                .on_click(move || cancel.cancel())
                .into(),
        ]);
        let headings = Column::new([
            label("New keybinding", 14.0, 20.0, FontWeight::W500, INK),
            self.condition_control(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .main_axis_size(MainAxisSize::Min)
        .spacing(4.0);
        let actions = Wrap::new(controls)
            .spacing(8.0)
            .run_spacing(8.0)
            .cross_axis_alignment(WrapCrossAlignment::Center);
        let row: Widget = if compact {
            Column::new([Widget::from(headings), actions.into()])
                .main_axis_size(MainAxisSize::Min)
                .spacing(12.0)
                .into()
        } else {
            Row::new([Widget::from(Expanded::new(headings)), actions.into()])
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .spacing(32.0)
                .into()
        };
        let mut body = vec![row];
        if let Some(error) = self.error.get() {
            body.push(label(
                format!("Unable to save keybinding: {error}"),
                12.0,
                18.0,
                FontWeight::W400,
                crate::ui::DESTRUCTIVE,
            ));
        }
        Container::new()
            .padding(EdgeInsets::symmetric(inset, 12.0))
            .color(Color::rgba(244, 244, 245, 38))
            .child(
                Column::new(body)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .main_axis_size(MainAxisSize::Min)
                    .spacing(12.0),
            )
            .into()
    }
}
