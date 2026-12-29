//! Inline Add Keybinding form. The grant is supplied by the environment
//! boundary, never inferred from the existence of a local config file.
use super::{icon, ink_color, label, muted_color};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::{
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
    widgets::{Listener, MenuController, MouseRegion, RawMenuAnchor, RawTooltip, StackFit},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

#[path = "keybinding_inline_editor.rs"]
pub(super) mod inline;
#[path = "keybinding_recording_field.rs"]
mod recording;
use recording::RecordingField;
#[path = "keybinding_condition_editor.rs"]
mod condition_editor;
use condition_editor::ConditionEditor;
#[path = "keybinding_scroll_arrows.rs"]
mod scroll_arrows;
use scroll_arrows::{Direction, LIST_PADDING, ScrollArrows};
#[path = "keybinding_typeahead.rs"]
mod typeahead;
use typeahead::Typeahead;

fn save_fill_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}

// T3 Button variant=default, size=sm: primary fill/foreground remain
// present when disabled; the whole control is painted at 64% opacity.
fn save_style(compact: bool) -> ButtonStyle {
    ButtonStyle::new()
        .variant(ButtonVariant::Primary)
        .height(if compact { 32.0 } else { 28.0 })
        .background(save_fill_color())
        .foreground(Color::WHITE)
        .padding(EdgeInsets::symmetric(9.0, 0.0))
        .border_radius(8.0)
        .text_style(
            crate::typography::interface()
                .font_size(if compact { 16.0 } else { 14.0 })
                .line_height_absolute(if compact { 24.0 } else { 20.0 })
                .font_weight(FontWeight::W500),
        )
}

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
                    editor_operate: cfg!(any(target_os = "linux", target_os = "macos")),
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

    pub(super) fn editor_profile(&self) -> Option<&Profile> {
        let id = self.primary.as_deref()?;
        let target = self.targets.iter().find(|target| target.id == id)?;
        let scope = ScopeAccess {
            primary: Some(target.grant),
            connected: &[],
        };
        scope.can_open_config().then_some(&target.profile)
    }

    pub(super) fn read_only_reason(&self) -> butler::keybinding_rows::ReadOnlyReason {
        use butler::keybinding_rows::ReadOnlyReason;
        if self.targets.is_empty() {
            ReadOnlyReason::Disconnected
        } else {
            ReadOnlyReason::InsufficientScope
        }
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

struct PendingMutation {
    mutation: Mutation,
    close_add_on_success: bool,
}

#[derive(Clone)]
pub(super) struct Editor {
    draft: Signal<Draft>,
    recorder: RecordingField,
    pub(super) active: Signal<bool>,
    saving: Signal<bool>,
    error: Signal<Option<String>>,
    pending: Rc<RefCell<Option<PendingMutation>>>,
    commands: MenuController,
    command_focus: FocusNode,
    command_index: Signal<usize>,
    command_highlight: Signal<bool>,
    command_hovered: Rc<Cell<Option<usize>>>,
    command_scroll: ScrollController,
    command_scroll_arrows: ScrollArrows,
    command_touch_open: Signal<bool>,
    command_touch_candidate: Rc<Cell<bool>>,
    command_initial_reveal: Rc<Cell<Option<usize>>>,
    command_prefix: Rc<RefCell<Typeahead>>,
    condition: ConditionEditor,
}

impl Editor {
    pub(super) fn new() -> Self {
        let draft = Signal::new(Draft::new());
        let command_highlight = Signal::new(false);
        let command_scroll = ScrollController::default();
        let command_scroll_arrows =
            ScrollArrows::new(command_scroll.clone(), command_highlight.clone());
        Self {
            recorder: RecordingField::new(draft.clone()),
            condition: ConditionEditor::new(draft.clone()),
            draft,
            active: Signal::new(false),
            saving: Signal::new(false),
            error: Signal::new(None),
            pending: Rc::default(),
            commands: MenuController::new(),
            command_focus: FocusNode::new(),
            command_index: Signal::new(0),
            command_highlight,
            command_hovered: Rc::default(),
            command_scroll,
            command_scroll_arrows,
            command_touch_open: Signal::new(false),
            command_touch_candidate: Rc::default(),
            command_initial_reveal: Rc::default(),
            command_prefix: Rc::default(),
        }
    }

    pub(super) fn begin(&self) {
        if self.saving.get() || self.active.get() {
            return;
        }
        self.draft.set(Draft::new());
        self.error.set(None);
        self.active.set(true);
    }

    pub(super) fn cancel(&self) {
        if !self.saving.get() {
            if self.commands.is_open() {
                self.commands.close();
            }
            self.condition.close();
            self.active.set(false);
        }
    }

    pub(super) fn poll(&self, cx: &BuildContext, scope: Option<&Scope>) {
        // The signal wakes the enclosing Settings frame after the click. This
        // reservation is consumed once, even if the route is closed meanwhile.
        if !self.saving.get() {
            return;
        }
        let Some(pending) = self.pending.borrow_mut().take() else {
            return;
        };
        let Some(scope) = scope.cloned() else {
            self.saving.set(false);
            return;
        };
        let editor = self.clone();
        let closes_add = pending.close_add_on_success;
        cx.spawn_blocking(
            move || scope.save(pending.mutation),
            move |result, _| {
                editor.saving.set(false);
                match result {
                    Ok(Ok(())) if closes_add => editor.cancel(),
                    Ok(Ok(())) => (),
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
        let Some(request) = self.draft.get().save_request() else {
            return;
        };
        self.queue(Mutation::Save(request), true);
    }

    fn queue(&self, mutation: Mutation, close_add_on_success: bool) {
        if self.saving.get() {
            return;
        }
        self.error.set(None);
        *self.pending.borrow_mut() = Some(PendingMutation {
            mutation,
            close_add_on_success,
        });
        self.saving.set(true);
    }

    pub(super) fn send_row_action(
        &self,
        row: &butler::keybinding_rows::Row,
        action: butler::keybinding_rows::RowAction,
    ) {
        if let Some(mutation) = row.action_mutation(action) {
            self.queue(mutation, false);
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving.get()
    }

    pub(super) fn failure(&self) -> Option<String> {
        self.error.get()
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

    fn draft_command_index(&self) -> Option<usize> {
        self.draft.get().command().and_then(|id| {
            command_options()
                .iter()
                .position(|(candidate, _)| *candidate == id)
        })
    }

    fn open_command_menu(&self, from_touch: bool, from_arrow: Option<Code>) {
        let initial = self.draft_command_index().unwrap_or_else(|| {
            if from_arrow == Some(Code::ArrowUp) {
                command_options().len() - 1
            } else {
                0
            }
        });
        let keyboard_open = from_arrow.is_some();
        self.command_touch_open.set(from_touch);
        self.command_scroll.jump_to(0.0);
        self.command_initial_reveal
            .set(keyboard_open.then_some(initial));
        self.command_index.set(initial);
        self.command_highlight.set(keyboard_open);
        self.command_hovered.set(None);
        self.command_prefix.borrow_mut().reset();
        self.command_focus.request_focus();
        self.commands.open(None);
    }

    fn command_choice(&self, compact: bool) -> Widget {
        let editor = self.clone();
        let item_height = if compact { 32.0 } else { 28.0 };
        let focus = self.command_focus.clone();
        let dismiss_arrows = self.command_scroll_arrows.clone();
        let panel = RawMenuAnchor::new(self.commands.clone(), move |_, placement| {
            // Pinned T3 renderer: desktop popup 312.59375 × 290,
            // including a 288px scroll viewport and a 1px rim per side.
            let natural_width: f32 = if compact { 322.0 } else { 312.59375 };
            let width = natural_width.min((placement.overlay_size.width - 16.0).max(0.0));
            let height = 290.0_f32.min((placement.overlay_size.height - 16.0).max(0.0));
            let x = placement
                .anchor_rect
                .origin
                .x
                .min((placement.overlay_size.width - width - 8.0).max(8.0));
            let y = (placement.anchor_rect.origin.y + placement.anchor_rect.size.height + 4.0)
                .min((placement.overlay_size.height - height - 8.0).max(8.0));
            // The overlay may first build at its pre-layout zero size.
            // Consume the request only once real viewport geometry exists.
            if height > 2.0
                && let Some(initial) = editor.command_initial_reveal.take()
            {
                let viewport = height - 2.0;
                let bottom = LIST_PADDING + (initial + 1) as f32 * item_height;
                editor
                    .command_scroll
                    .deferred_jump_to((bottom - viewport).max(0.0));
            }
            let selection = editor.clone();
            let group = placement.tap_region_group_id.clone();
            let node = Builder::new(move |_| {
                let index = selection.command_index.get();
                let highlight = selection.command_highlight.get();
                let committed = selection.draft.get().command().map(str::to_owned);
                let rows: Vec<Widget> = command_options()
                    .iter()
                    .enumerate()
                    .map(|(i, (id, caption))| {
                        let selection = selection.clone();
                        let is_committed = committed.as_deref() == Some(*id);
                        let click = selection.clone();
                        let leave = selection.clone();
                        let item = Button::new(*caption)
                            .style(
                                ButtonStyle::new()
                                    .variant(ButtonVariant::Ghost)
                                    .background(if (highlight && index == i) || is_committed {
                                        crate::theme::rgba(244, 244, 245, 255)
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
                            .on_click(move || click.choose(i));
                        MouseRegion::new(item)
                            .on_hover(move |event| {
                                if event.kind == PointerDeviceKind::Mouse
                                    && !event.synthesized
                                    && event.delta != Offset::ZERO
                                    && (selection.command_hovered.get() != Some(i)
                                        || !selection.command_highlight.get())
                                {
                                    selection.command_hovered.set(Some(i));
                                    selection.command_index.set(i);
                                    selection.command_highlight.set(true);
                                }
                            })
                            .on_exit(move |_| {
                                if leave.command_hovered.get() == Some(i) {
                                    leave.command_hovered.set(None);
                                    leave.command_highlight.set(false);
                                }
                            })
                            .into()
                    })
                    .collect();
                let view = SingleChildScrollView::new(Padding::new(
                    EdgeInsets::all(LIST_PADDING),
                    Column::new(rows)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                ))
                .controller(selection.command_scroll.clone());
                let close = selection.commands.clone();
                let background = Container::new().decoration(
                    BoxDecoration::new()
                        .color(crate::theme::white())
                        .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 255)))
                        .border_radius(BorderRadius::circular(8.0)),
                );
                let mut layers = vec![
                    Positioned::fill(IgnorePointer::new(background)).into(),
                    Positioned::fill(Padding::new(EdgeInsets::all(1.0), view)).into(),
                ];
                if !selection.command_touch_open.get()
                    && height >= scroll_arrows::HEIGHT * 2.0 + 2.0
                {
                    let offset = selection.command_scroll.offset();
                    let max = selection.command_scroll.max_offset();
                    for direction in [Direction::Up, Direction::Down] {
                        if direction.visible(offset, max) {
                            layers.extend(
                                direction
                                    .positioned(
                                        selection.command_scroll_arrows.clone(),
                                        item_height,
                                        command_options().len(),
                                        compact,
                                    )
                                    .map(Widget::from),
                            );
                        }
                    }
                }
                let card = Container::new()
                    .width(width)
                    .height(height)
                    .child(Stack::new(layers).fit(StackFit::Expand));
                TapRegion::new(card)
                    .group_id(group.clone())
                    .on_tap_outside(move |_| close.close())
                    .into()
            });
            Stack::new([Positioned::new(node).left(x).top(y).width(width)]).into()
        })
        .child_focus_node(focus.clone())
        .on_close(move || dismiss_arrows.stop());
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
                if caption == "Command" {
                    muted_color()
                } else {
                    ink_color()
                },
            ))
            .into(),
            icon("chevron-down", 14.0, muted_color()),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(6.0);
        let toggle = self.clone();
        let trigger = Button::with_child("Command", row.into())
            .style(
                ButtonStyle::new()
                    .fixed_size(Size::new(224.0, item_height))
                    .background(crate::theme::rgba(252, 252, 252, 255))
                    .padding(EdgeInsets::symmetric(9.0, 0.0)),
            )
            .on_click(move || {
                let from_touch = toggle.command_touch_candidate.replace(false);
                if toggle.commands.is_open() {
                    toggle.commands.close();
                } else {
                    toggle.open_command_menu(from_touch, None);
                }
            });
        let touch_down = self.command_touch_candidate.clone();
        let touch_cancel = self.command_touch_candidate.clone();
        let trigger = Listener::new(trigger)
            .on_pointer_down(move |event| touch_down.set(event.kind == PointerDeviceKind::Touch))
            .on_pointer_cancel(move |_| touch_cancel.set(false));
        let key = self.clone();
        panel
            .child(
                Focus::new(trigger)
                    .node(focus)
                    .include_semantics(false)
                    .on_key_event(move |_, event| {
                        if !event.state.is_down() {
                            return KeyEventResult::Ignored;
                        }
                        key.command_touch_candidate.set(false);
                        let now = Instant::now();
                        let unmodified = !event.modifiers.ctrl()
                            && !event.modifiers.meta()
                            && !event.modifiers.alt();
                        let character = match &event.key {
                            KeyboardKey::Character(text)
                                if unmodified && text.encode_utf16().count() == 1 =>
                            {
                                Some(text.as_str())
                            }
                            _ => None,
                        };
                        if !key.commands.is_open() {
                            if matches!(event.code, Code::ArrowUp | Code::ArrowDown) {
                                key.open_command_menu(false, Some(event.code));
                                return KeyEventResult::Handled;
                            }
                            // Closed Select typeahead commits a draft value.
                            // Open Select typeahead below only moves the highlight.
                            if let Some(character) = character.filter(|value| *value != " ") {
                                let selected = key.draft_command_index();
                                let found = key.command_prefix.borrow_mut().find(
                                    character,
                                    command_options(),
                                    selected,
                                    None,
                                    now,
                                );
                                if let Some(found) = found {
                                    key.choose(found);
                                    return KeyEventResult::Handled;
                                }
                            }
                            return KeyEventResult::Ignored;
                        }
                        key.command_scroll_arrows.stop();
                        let index = key.command_index.get();
                        let highlighted = key.command_highlight.get();
                        let typing = key.command_prefix.borrow_mut().is_typing(now);
                        let last = command_options().len() - 1;
                        let next = match event.code {
                            // Base UI Select's useListNavigation defaults
                            // to no looping; an unfocused list starts at
                            // the end toward which the key is navigating.
                            Code::ArrowUp if !highlighted => last,
                            Code::ArrowDown if !highlighted => 0,
                            Code::ArrowUp => index.saturating_sub(1),
                            Code::ArrowDown => (index + 1).min(last),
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
                            Code::Enter | Code::Space if event.code == Code::Enter || !typing => {
                                // Base UI commits from a focused option, not
                                // from the list after a hover target is lost.
                                if highlighted {
                                    key.choose(index);
                                }
                                return KeyEventResult::Handled;
                            }
                            _ => {
                                let Some(character) = character else {
                                    return KeyEventResult::Ignored;
                                };
                                let selected = key.draft_command_index();
                                let Some(found) = key.command_prefix.borrow_mut().find(
                                    character,
                                    command_options(),
                                    selected,
                                    highlighted.then_some(index),
                                    now,
                                ) else {
                                    return KeyEventResult::Handled;
                                };
                                found
                            }
                        };
                        key.command_hovered.set(None);
                        key.command_index.set(next);
                        key.command_highlight.set(true);
                        let scroll = &key.command_scroll;
                        let offset = scroll.offset();
                        let top = LIST_PADDING + next as f32 * item_height;
                        let bottom = top + item_height;
                        let viewport = scroll.viewport_extent();
                        // Match scrollIntoView({block: "nearest"}), using
                        // the real compact/clamped native list geometry.
                        let target = if top < offset {
                            top
                        } else if bottom > offset + viewport {
                            bottom - viewport
                        } else {
                            offset
                        }
                        .clamp(scroll.min_offset(), scroll.max_offset());
                        if target != offset {
                            scroll.jump_to(target);
                        }
                        KeyEventResult::Handled
                    }),
            )
            .into()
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
                    .child(icon(
                        "triangle-alert",
                        14.0,
                        crate::theme::rgba(254, 154, 0, 255),
                    )),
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
                .style(save_style(compact))
                .enabled(!saving && draft.save_request().is_some())
                .on_click(move || save_action.save())
                .into(),
            Button::with_child("Cancel new keybinding", icon("x", 14.0, muted_color()))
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
            label("New keybinding", 14.0, 20.0, FontWeight::W500, ink_color()),
            self.condition
                .view("Edit when clause for new keybinding".into()),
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
                crate::ui::destructive_color(),
            ));
        }
        Container::new()
            .padding(EdgeInsets::symmetric(inset, 12.0))
            .color(crate::theme::rgba(250, 250, 250, 38))
            .child(
                Column::new(body)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .main_axis_size(MainAxisSize::Min)
                    .spacing(12.0),
            )
            .into()
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;
    use incular::{
        core::time::Instant,
        rendering::{Brush, PaintCommand},
        runtime::Runtime,
    };
    use std::time::Duration;

    #[test]
    fn mounted_command_scroll_arrows_wait_for_mouse_motion_and_cancel_on_exit_or_close() {
        use incular::{
            animation::scheduler::next_scheduled_frame_deadline,
            core::{InputEvent, PRIMARY_POINTER_BUTTON, PointerPhase, PointerSampleMetadata},
            platform::{PlatformEvent, WindowEvent},
            runtime::Application,
        };
        crate::typography::register();
        let editor = Editor::new();
        let shown = editor.clone();
        let mut app = Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                Stack::new([Positioned::new(shown.command_choice(false))
                    .left(48.0)
                    .top(32.0)]),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(570.0, 420.0));
        let at = Cell::new(Instant::now());
        app.run_window_frame_at(window, bounds, at.get()).unwrap();
        let packet = |app: &mut Application, phase, kind, position| {
            let buttons = if phase == PointerPhase::Down {
                PRIMARY_POINTER_BUTTON
            } else {
                0
            };
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 1,
                    device: 0,
                    kind,
                    buttons,
                    button: matches!(phase, PointerPhase::Down | PointerPhase::Up)
                        .then_some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position,
                }),
            ));
        };
        let trigger = Offset::new(155.0, 44.0);
        let arrow = Offset::new(204.0, 342.0);
        let render_pending = |app: &mut Application| {
            for _ in 0..6 {
                if !app.frame_requested(window) {
                    return;
                }
                at.set(at.get() + Duration::from_millis(1));
                app.run_window_frame_at(window, bounds, at.get()).unwrap();
            }
        };
        packet(
            &mut app,
            PointerPhase::Down,
            PointerDeviceKind::Mouse,
            trigger,
        );
        packet(
            &mut app,
            PointerPhase::Up,
            PointerDeviceKind::Mouse,
            trigger,
        );
        render_pending(&mut app);
        assert!(editor.commands.is_open());
        assert_eq!(editor.command_scroll.viewport_extent(), 288.0);
        assert!(editor.command_scroll.max_offset() > 48.0);
        assert_eq!(next_scheduled_frame_deadline(), None);
        packet(
            &mut app,
            PointerPhase::Move,
            PointerDeviceKind::Mouse,
            Offset::new(205.0, 335.0),
        );
        packet(
            &mut app,
            PointerPhase::Move,
            PointerDeviceKind::Mouse,
            arrow,
        );
        let due = next_scheduled_frame_deadline().expect("real hover schedules next item");
        app.run_window_frame_at(window, bounds, due - Duration::from_millis(1))
            .unwrap();
        assert_eq!(editor.command_scroll.offset(), 0.0);
        app.run_window_frame_at(window, bounds, due).unwrap();
        assert_eq!(editor.command_scroll.offset(), 20.0);
        assert_eq!(
            next_scheduled_frame_deadline(),
            Some(due + Duration::from_millis(40))
        );

        packet(
            &mut app,
            PointerPhase::Move,
            PointerDeviceKind::Mouse,
            Offset::new(450.0, 350.0),
        );
        assert_eq!(next_scheduled_frame_deadline(), None);
        packet(
            &mut app,
            PointerPhase::Move,
            PointerDeviceKind::Mouse,
            arrow,
        );
        assert!(next_scheduled_frame_deadline().is_some());
        editor.commands.close();
        assert_eq!(next_scheduled_frame_deadline(), None);
        at.set(due + Duration::from_millis(1));
        render_pending(&mut app);

        packet(
            &mut app,
            PointerPhase::Down,
            PointerDeviceKind::Touch,
            trigger,
        );
        packet(
            &mut app,
            PointerPhase::Up,
            PointerDeviceKind::Touch,
            trigger,
        );
        render_pending(&mut app);
        assert!(editor.commands.is_open());
        assert!(editor.command_touch_open.get());
        assert_eq!(editor.command_scroll.offset(), 0.0);
        packet(
            &mut app,
            PointerPhase::Move,
            PointerDeviceKind::Mouse,
            Offset::new(205.0, 335.0),
        );
        packet(
            &mut app,
            PointerPhase::Move,
            PointerDeviceKind::Mouse,
            arrow,
        );
        assert_eq!(
            next_scheduled_frame_deadline(),
            None,
            "touch-open hides hover affordances"
        );
    }

    #[test]
    fn mounted_command_keyboard_navigation_keeps_boundaries_and_uses_the_real_viewport() {
        use incular::{
            core::{InputEvent, KeyboardEvent, NamedKey, PointerPhase},
            platform::{PlatformEvent, WindowEvent},
            runtime::Application,
        };
        crate::typography::register();
        let editor = Editor::new();
        let control = editor.clone();
        let mut app = Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                Stack::new([Positioned::new(control.command_choice(false))
                    .left(48.0)
                    .top(32.0)]),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        // Advertise the same native viewport to the hosted view and the
        // frame layout, as a desktop surface does before opening a menu.
        app.handle_window_event(WindowEvent::platform(
            window,
            PlatformEvent::Metrics(incular::platform::WindowMetrics::new(
                incular::platform::PhysicalSize::new(570, 230),
                1.0,
            )),
        ));
        let bounds = Constraints::tight(Size::new(570.0, 230.0));
        let input = |app: &mut Application, event| {
            app.handle_window_event(WindowEvent::platform(window, PlatformEvent::Input(event)))
        };
        let render = |app: &mut Application| {
            for _ in 0..4 {
                app.run_window_frame_at(window, bounds, Instant::now())
                    .unwrap();
            }
        };
        render(&mut app);
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            input(
                &mut app,
                InputEvent::Pointer {
                    phase,
                    position: Offset::new(155.0, 44.0),
                },
            );
        }
        render(&mut app);
        assert!(editor.commands.is_open());
        assert_eq!(editor.command_scroll.viewport_extent(), 212.0);
        let key = |app: &mut Application, named, code| {
            input(
                app,
                InputEvent::Key(KeyboardEvent::key_down(KeyboardKey::Named(named), code)),
            );
            input(
                app,
                InputEvent::Key(KeyboardEvent::key_up(KeyboardKey::Named(named), code)),
            );
            render(app);
        };
        key(&mut app, NamedKey::ArrowDown, Code::ArrowDown);
        assert!(editor.command_highlight.get());
        assert_eq!(editor.command_index.get(), 0);
        key(&mut app, NamedKey::ArrowUp, Code::ArrowUp);
        assert_eq!(editor.command_index.get(), 0);
        key(&mut app, NamedKey::End, Code::End);
        let last = command_options().len() - 1;
        let bottom = editor.command_scroll.max_offset() - LIST_PADDING;
        assert_eq!(editor.command_index.get(), last);
        assert_eq!(editor.command_scroll.offset(), bottom);
        key(&mut app, NamedKey::ArrowDown, Code::ArrowDown);
        assert_eq!(editor.command_index.get(), last);
        assert_eq!(editor.command_scroll.offset(), bottom);
        key(&mut app, NamedKey::ArrowUp, Code::ArrowUp);
        assert_eq!(editor.command_index.get(), last - 1);
        assert_eq!(editor.command_scroll.offset(), bottom);
        key(&mut app, NamedKey::Home, Code::Home);
        assert_eq!(editor.command_index.get(), 0);
        assert_eq!(editor.command_scroll.offset(), LIST_PADDING);
        key(&mut app, NamedKey::Escape, Code::Escape);
        assert!(!editor.commands.is_open());
        assert!(editor.draft.get().command().is_none());
    }

    #[test]
    fn mounted_keyboard_opener_selects_initial_highlight_without_editing_the_binding() {
        use incular::{
            core::{InputEvent, KeyboardEvent, NamedKey},
            platform::{PlatformEvent, WindowEvent},
            runtime::Application,
        };
        crate::typography::register();
        let editor = Editor::new();
        let control = editor.clone();
        let mut app = Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                Stack::new([Positioned::new(control.command_choice(false))
                    .left(48.0)
                    .top(32.0)]),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        // Advertise the same native viewport to the hosted view and the
        // frame layout, as a desktop surface does before opening a menu.
        app.handle_window_event(WindowEvent::platform(
            window,
            PlatformEvent::Metrics(incular::platform::WindowMetrics::new(
                incular::platform::PhysicalSize::new(570, 230),
                1.0,
            )),
        ));
        let bounds = Constraints::tight(Size::new(570.0, 230.0));
        let render = |app: &mut Application| {
            for _ in 0..4 {
                app.run_window_frame_at(window, bounds, Instant::now())
                    .unwrap();
            }
        };
        let key = |app: &mut Application, named, code| {
            for packet in [
                KeyboardEvent::key_down(KeyboardKey::Named(named), code),
                KeyboardEvent::key_up(KeyboardKey::Named(named), code),
            ] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::Key(packet)),
                ));
            }
            render(app);
        };
        render(&mut app);
        key(&mut app, NamedKey::Tab, Code::Tab);
        key(&mut app, NamedKey::ArrowDown, Code::ArrowDown);
        assert!(
            editor.commands.is_open(),
            "open from a keyboard-only focus route"
        );
        assert!(editor.command_highlight.get());
        assert_eq!(editor.command_index.get(), 0);
        assert_eq!(editor.command_scroll.offset(), 0.0);
        assert!(editor.draft.get().command().is_none());
        key(&mut app, NamedKey::Escape, Code::Escape);
        assert!(!editor.commands.is_open());

        key(&mut app, NamedKey::ArrowUp, Code::ArrowUp);
        let last = command_options().len() - 1;
        assert!(editor.commands.is_open());
        assert_eq!(editor.command_index.get(), last);
        assert_eq!(editor.command_scroll.viewport_extent(), 212.0);
        assert_eq!(
            editor.command_scroll.offset(),
            editor.command_scroll.max_offset() - LIST_PADDING
        );
        assert!(editor.draft.get().command().is_none());

        key(&mut app, NamedKey::Enter, Code::Enter);
        assert!(!editor.commands.is_open());
        assert_eq!(
            editor.draft.get().command(),
            Some(command_options()[last].0)
        );
        key(&mut app, NamedKey::ArrowDown, Code::ArrowDown);
        assert!(editor.commands.is_open());
        assert_eq!(editor.command_index.get(), last);
        assert!(editor.command_highlight.get());
        assert_eq!(
            editor.command_scroll.offset(),
            editor.command_scroll.max_offset() - LIST_PADDING
        );
        key(&mut app, NamedKey::Escape, Code::Escape);
        assert!(!editor.commands.is_open());
        assert_eq!(
            editor.draft.get().command(),
            Some(command_options()[last].0)
        );
    }

    #[test]
    fn mounted_command_typeahead_only_commits_when_closed_or_enter_is_pressed() {
        use incular::{
            core::{InputEvent, KeyboardEvent, NamedKey},
            platform::{PlatformEvent, WindowEvent},
            runtime::Application,
        };
        crate::typography::register();
        let editor = Editor::new();
        let control = editor.clone();
        let mut app = Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                Stack::new([Positioned::new(control.command_choice(false))
                    .left(48.0)
                    .top(32.0)]),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(570.0, 420.0));
        let render = |app: &mut Application| {
            for _ in 0..4 {
                app.run_window_frame_at(window, bounds, Instant::now())
                    .unwrap();
            }
        };
        let key = |app: &mut Application, logical: KeyboardKey, code| {
            for packet in [
                KeyboardEvent::key_down(logical.clone(), code),
                KeyboardEvent::key_up(logical, code),
            ] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::Key(packet)),
                ));
            }
        };
        render(&mut app);
        key(&mut app, KeyboardKey::Named(NamedKey::Tab), Code::Tab);
        render(&mut app);
        key(&mut app, KeyboardKey::Character("a".into()), Code::KeyA);
        assert!(!editor.commands.is_open());
        assert_eq!(editor.draft.get().command(), Some("appearance.cycle"));
        key(
            &mut app,
            KeyboardKey::Named(NamedKey::ArrowDown),
            Code::ArrowDown,
        );
        render(&mut app);
        assert!(editor.commands.is_open());
        for (text, code) in [
            ("c", Code::KeyC),
            ("o", Code::KeyO),
            ("m", Code::KeyM),
            ("m", Code::KeyM),
            ("a", Code::KeyA),
            ("n", Code::KeyN),
            ("d", Code::KeyD),
            (" ", Code::Space),
            ("p", Code::KeyP),
        ] {
            key(&mut app, KeyboardKey::Character(text.into()), code);
        }
        assert!(
            editor.commands.is_open(),
            "space in a phrase does not choose the row"
        );
        assert_eq!(editor.draft.get().command(), Some("appearance.cycle"));
        assert_eq!(
            command_options()[editor.command_index.get()].0,
            "commandPalette.toggle"
        );
        key(&mut app, KeyboardKey::Named(NamedKey::Enter), Code::Enter);
        assert!(!editor.commands.is_open());
        assert_eq!(editor.draft.get().command(), Some("commandPalette.toggle"));
    }

    #[test]
    fn mounted_command_hover_moves_keyboard_target_and_does_not_commit() {
        use incular::{
            core::{
                InputEvent, KeyboardEvent, NamedKey, PRIMARY_POINTER_BUTTON, PointerPhase,
                PointerSampleMetadata,
            },
            platform::{PlatformEvent, WindowEvent},
            runtime::Application,
        };
        crate::typography::register();
        let editor = Editor::new();
        let control = editor.clone();
        let mut app = Application::new(move |_| {
            Directionality::new(
                TextDirection::Ltr,
                Stack::new([Positioned::new(control.command_choice(false))
                    .left(48.0)
                    .top(32.0)]),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(570.0, 420.0));
        let process = |app: &mut Application, event| {
            app.handle_window_event(WindowEvent::platform(window, PlatformEvent::Input(event)));
        };
        let pointer = |app: &mut Application, phase, x, y| {
            process(
                app,
                InputEvent::PointerWithMetadata {
                    pointer: 1,
                    device: 0,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Down {
                        PRIMARY_POINTER_BUTTON
                    } else {
                        0
                    },
                    button: matches!(phase, PointerPhase::Down | PointerPhase::Up)
                        .then_some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position: Offset::new(x, y),
                },
            );
        };
        let render = |app: &mut Application| {
            for _ in 0..4 {
                app.run_window_frame_at(window, bounds, Instant::now())
                    .unwrap();
            }
        };
        render(&mut app);
        pointer(&mut app, PointerPhase::Down, 155.0, 44.0);
        pointer(&mut app, PointerPhase::Up, 155.0, 44.0);
        render(&mut app);
        assert!(editor.commands.is_open());
        assert!(!editor.command_highlight.get());
        pointer(&mut app, PointerPhase::Move, 80.0, 110.0);
        pointer(&mut app, PointerPhase::Move, 84.0, 110.0);
        assert_eq!(command_options()[editor.command_index.get()].0, "chat.find");
        assert!(editor.command_highlight.get());
        assert!(editor.draft.get().command().is_none());
        pointer(&mut app, PointerPhase::Move, 434.0, 110.0);
        assert!(!editor.command_highlight.get());
        assert!(editor.commands.is_open());
        let enter = |app: &mut Application| {
            for packet in [
                KeyboardEvent::key_down(KeyboardKey::Named(NamedKey::Enter), Code::Enter),
                KeyboardEvent::key_up(KeyboardKey::Named(NamedKey::Enter), Code::Enter),
            ] {
                process(app, InputEvent::Key(packet));
            }
        };
        enter(&mut app);
        assert!(
            editor.commands.is_open(),
            "a stale mouse row cannot receive Enter"
        );
        assert!(editor.draft.get().command().is_none());
        pointer(&mut app, PointerPhase::Move, 84.0, 110.0);
        assert!(editor.command_highlight.get());
        enter(&mut app);
        assert!(!editor.commands.is_open());
        assert_eq!(editor.draft.get().command(), Some("chat.find"));
    }

    #[test]
    fn enabled_and_disabled_save_share_reference_primary_fill_and_control_height() {
        crate::typography::register();
        for (compact, height) in [(false, 28.0), (true, 32.0)] {
            for enabled in [false, true] {
                let app = Directionality::new(
                    TextDirection::Ltr,
                    Align::new(
                        Alignment::CENTER,
                        Button::new("Save")
                            .style(save_style(compact))
                            .enabled(enabled)
                            .on_click(|| panic!("paint is not an action")),
                    ),
                );
                let mut runtime = Runtime::new(app.into()).unwrap();
                let (display, _) = runtime
                    .run_frame_at(Constraints::tight(Size::new(200.0, 120.0)), Instant::now())
                    .unwrap();
                assert!(incular::rendering::expand_pictures(display.commands()).any(
                    |draw| matches!(draw,
                    PaintCommand::RRect {rrect,brush:Brush::Solid(color)}
                      if *color==save_fill_color() && rrect.rect.size.height==height-1.0)
                ));
                // Incular lowers Flutter's opacity through the nearest
                // 8-bit alpha. Allow half a step of quantization.
                let faded = incular::rendering::expand_pictures(display.commands()).any(|draw| {
                    matches!(
                    draw, PaintCommand::PushOpacity { alpha, .. }
                        if (*alpha - 0.64).abs() <= 0.5 / 255.0)
                });
                assert_eq!(faded, !enabled);
            }
        }
    }
}
