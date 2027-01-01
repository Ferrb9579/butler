//! A project's own commands in Thread details: run one in the terminal
//! drawer, add, edit or import. Pinned T3 ProjectScriptsControl.tsx and
//! projectScriptEditor.tsx.

use crate::{
    archive_settings::destructive_confirmation_overlay,
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color, rule_color},
    git_commit_dialog::{dialog_shell, paragraph},
    git_controls::{footer_style, primary_footer_style},
    popover,
    preferences::Preferences,
    provider_settings::settings_switch,
    right_panel_layout::Scope,
    settings_icons::icon,
    terminal_panel::Panel,
    thread_details::detail_button,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    keybindings::record_input,
    project_actions::{self, Icon, ProjectAction},
};
use incular::{
    prelude::*,
    runtime::BuildContext,
    widgets::{KeyboardListener, MenuController},
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

const ROW: f32 = 32.0;

/// The open "Add Action" or "Edit Action" dialog.
#[derive(Clone)]
struct Editing {
    project: PathBuf,
    /// Its place in the list, when it is not a new one.
    place: Option<usize>,
    name: TextEditingController,
    command: TextEditingController,
    icon: Signal<Icon>,
    setup: Signal<bool>,
    hold: Signal<bool>,
    preview: TextEditingController,
    open_preview: Signal<bool>,
    run_on_settle: Signal<bool>,
    stop_on_settle: Signal<bool>,
    shortcut: TextEditingController,
    problem: Signal<Option<String>>,
    deleting: Signal<bool>,
}

impl PartialEq for Editing {
    fn eq(&self, other: &Self) -> bool {
        self.project == other.project && self.place == other.place && self.name == other.name
    }
}

#[derive(Clone)]
pub struct ActionControls {
    preferences: Preferences,
    terminals: Panel,
    menu: MenuController,
    offers: Lookup<(PathBuf, u64), Vec<ProjectAction>>,
    editing: Signal<Option<Editing>>,
    error: Signal<Option<String>>,
    delete_focus: (FocusNode, FocusNode),
    /// Terminals to close when their thread settles.
    stopping: Rc<RefCell<Vec<(Scope, u64)>>>,
}

/// One thread's project and checkout.
#[derive(Clone)]
pub struct Actions {
    owner: ActionControls,
    project: PathBuf,
    /// None until the thread has started.
    scope: Option<Scope>,
    offers: Rc<Vec<ProjectAction>>,
}

fn glyph(icon: Icon) -> &'static str {
    match icon {
        Icon::Play => "play",
        Icon::Test => "flask-conical",
        Icon::Lint => "list-checks",
        Icon::Configure => "wrench",
        Icon::Build => "hammer",
        Icon::Debug => "bug",
    }
}

impl ActionControls {
    pub fn new(preferences: Preferences, terminals: Panel) -> Self {
        Self {
            preferences,
            terminals,
            menu: MenuController::new(),
            offers: Lookup::default(),
            editing: Signal::new(None),
            error: Signal::new(None),
            delete_focus: (FocusNode::new(), FocusNode::new()),
            stopping: Rc::default(),
        }
    }

    pub fn poll(
        &self,
        cx: &BuildContext,
        project: Option<&Path>,
        scope: Option<Scope>,
    ) -> Option<Actions> {
        let folder = project.map(Path::to_owned);
        let key = folder.clone().map(|root| (root, 0));
        let offers = self.offers.latest(cx, key, move || {
            folder.map(|root| project_actions::offered(&root))
        });
        Some(Actions {
            owner: self.clone(),
            project: project?.to_owned(),
            scope,
            offers: offers.unwrap_or_default(),
        })
    }

    fn list(&self, project: &Path) -> Vec<ProjectAction> {
        self.preferences
            .get()
            .project_actions
            .get(project)
            .cloned()
            .unwrap_or_default()
    }

    fn change(&self, project: &Path, change: impl FnOnce(&mut Vec<ProjectAction>)) {
        let project = project.to_owned();
        self.preferences.update(|settings| {
            let actions = settings.project_actions.entry(project.clone()).or_default();
            change(actions);
            if actions.is_empty() {
                settings.project_actions.remove(&project);
            }
        });
    }

    /// Runs what the project wants done in each new worktree. If the agent
    /// is to wait for it, this is the file that says that it ended.
    pub fn set_up(&self, project: &Path, scope: &Scope) -> Option<PathBuf> {
        let actions = self.list(project);
        let action = project_actions::setup(&actions)?;
        if action.beside_agent {
            self.run(project, scope, action);
            return None;
        }
        let ended = std::env::temp_dir().join(format!("butler-setup-{}", scope.thread));
        self.run_line(project, scope, action, &action.input_until(&ended))
            .then_some(ended)
    }

    fn run(&self, project: &Path, scope: &Scope, action: &ProjectAction) {
        self.run_line(project, scope, action, &action.input());
    }

    fn run_line(&self, project: &Path, scope: &Scope, action: &ProjectAction, line: &[u8]) -> bool {
        let started = self.terminals.run(
            scope,
            &project_actions::environment(project, &scope.root),
            line,
        );
        let runs = started.is_ok();
        if let Some(address) = action
            .preview_url
            .clone()
            .filter(|_| runs && action.auto_open_preview)
        {
            std::thread::spawn(move || open_once_served(&address));
        }
        match started {
            Ok(key) => {
                if action.stop_on_settle {
                    self.stopping.borrow_mut().push((scope.clone(), key));
                }
                self.error.set(None);
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Could not run {}: {error}", action.name)));
            }
        }
        runs
    }

    /// A thread was settled. Only one with its own worktree runs anything.
    pub fn settled(&self, project: Option<&Path>, thread: uuid::Uuid, worktree: Option<&Path>) {
        let (stopping, kept) = self
            .stopping
            .take()
            .into_iter()
            .partition::<Vec<_>, _>(|(scope, _)| scope.thread == thread);
        self.stopping.replace(kept);
        for (scope, key) in stopping {
            self.terminals.close_drawer_group(&scope, key);
        }
        let (Some(project), Some(worktree)) = (project, worktree) else {
            return;
        };
        if butler::remote::is_remote(worktree) {
            return;
        }
        let scope = Scope {
            root: worktree.to_owned(),
            thread,
        };
        for action in self.list(project) {
            if action.run_on_settle {
                self.run(project, &scope, &action);
            }
        }
    }

    /// Runs the open project's action with this shortcut, if there is one.
    pub fn press(&self, project: &Path, scope: Option<&Scope>, event: &KeyboardEvent) -> bool {
        let actions = self.list(project);
        let Some(action) = project_actions::pressed(&actions, event, cfg!(target_os = "macos"))
        else {
            return false;
        };
        if let Some(scope) = scope {
            self.run(project, scope, action);
        }
        scope.is_some()
    }

    fn edit(&self, project: &Path, place: Option<usize>, action: &ProjectAction) {
        self.menu.close();
        let field = |text: &str| {
            let field = TextEditingController::new();
            field.set_text(text);
            field
        };
        self.editing.set(Some(Editing {
            project: project.to_owned(),
            place,
            name: field(&action.name),
            command: field(&action.command),
            icon: Signal::new(action.icon),
            setup: Signal::new(action.run_on_worktree_create),
            hold: Signal::new(!action.beside_agent),
            run_on_settle: Signal::new(action.run_on_settle),
            stop_on_settle: Signal::new(action.stop_on_settle),
            preview: field(action.preview_url.as_deref().unwrap_or_default()),
            open_preview: Signal::new(action.auto_open_preview),
            shortcut: field(action.shortcut.as_deref().unwrap_or_default()),
            problem: Signal::new(None),
            deleting: Signal::new(false),
        }));
    }

    fn save(&self, form: &Editing) {
        let action = ProjectAction {
            name: form.name.text(),
            command: form.command.text(),
            icon: form.icon.get(),
            run_on_worktree_create: form.setup.get(),
            beside_agent: !form.hold.get(),
            run_on_settle: form.run_on_settle.get(),
            stop_on_settle: form.stop_on_settle.get(),
            preview_url: Some(form.preview.text()),
            auto_open_preview: form.open_preview.get(),
            shortcut: Some(form.shortcut.text()),
        };
        match action.checked() {
            Ok(action) => {
                self.change(&form.project, |actions| {
                    project_actions::put(actions, form.place, action);
                });
                self.editing.set(None);
            }
            Err(invalid) => {
                form.problem.set(Some(invalid.to_string()));
            }
        }
    }

    pub fn overlay(&self, workspace: Widget) -> Widget {
        let Some(form) = self.editing.get() else {
            return workspace;
        };
        let close: Rc<dyn Fn()> = {
            let editing = self.editing.clone();
            Rc::new(move || {
                editing.set(None);
            })
        };
        let title = if form.place.is_some() {
            "Edit Action"
        } else {
            "Add Action"
        };
        let (controls, abort, shown) = (self.clone(), close.clone(), form.clone());
        let dialog = dialog_shell(workspace, title, 512.0, close, move |compact| {
            controls.form(title, &shown, &abort, compact)
        });
        if !form.deleting.get() {
            return dialog;
        }
        let (cancel, controls) = (form.deleting.clone(), self.clone());
        destructive_confirmation_overlay(
            dialog,
            format!("Delete action \"{}\"?", form.name.text()),
            "This action cannot be undone.".into(),
            self.delete_focus.0.clone(),
            self.delete_focus.1.clone(),
            Rc::new(move || {
                cancel.set(false);
            }),
            Rc::new(move || {
                controls.editing.set(None);
                controls.change(&form.project, |actions| {
                    if let Some(place) = form.place.filter(|place| *place < actions.len()) {
                        actions.remove(place);
                    }
                });
            }),
        )
    }

    fn form(&self, title: &str, form: &Editing, abort: &Rc<dyn Fn()>, compact: bool) -> Widget {
        let chosen = form.icon.get();
        let icons = Icon::ALL.map(|choice| {
            let pick = form.icon.clone();
            Widget::from(Expanded::new(
                Button::with_child(
                    choice.label(),
                    Column::new([
                        icon(glyph(choice), 16.0, ink_color()),
                        paragraph(choice.label(), 12.0, false),
                    ])
                    .spacing(4.0)
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
                )
                .style(
                    ButtonStyle::new()
                        .variant(if choice == chosen {
                            ButtonVariant::Outline
                        } else {
                            ButtonVariant::Ghost
                        })
                        .height(52.0)
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || {
                    pick.set(choice);
                }),
            ))
        });
        let mut switches = vec![("Run automatically on worktree creation", &form.setup)];
        if form.setup.get() {
            switches.push(("Start the agent only after it has ended", &form.hold));
        }
        switches.extend([
            (
                "Run when a thread with its own worktree settles",
                &form.run_on_settle,
            ),
            ("Stop when its thread settles", &form.stop_on_settle),
            ("Open its preview once it answers", &form.open_preview),
        ]);
        let automatic = Container::new()
            .padding(EdgeInsets::symmetric(12.0, 0.0))
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Column::new(
                    switches
                        .into_iter()
                        .map(|(label, value)| {
                            let (on, flip) = (value.get(), value.clone());
                            Widget::from(
                                Container::new().height(38.0).child(
                                    Row::new([
                                        Widget::from(Expanded::new(paragraph(label, 14.0, false))),
                                        settings_switch(label.into(), on, false, true, move || {
                                            flip.set(!on);
                                        }),
                                    ])
                                    .cross_axis_alignment(CrossAxisAlignment::Center),
                                ),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
                .main_axis_size(MainAxisSize::Min),
            );
        // Press the keys, or type them.
        let recorded = form.shortcut.clone();
        let shortcut = KeyboardListener::new(field(
            &form.shortcut,
            "Action shortcut",
            "Press keys, for example Ctrl+Shift+T",
            false,
        ))
        .on_key(move |event| {
            let modified =
                event.modifiers.ctrl() || event.modifiers.alt() || event.modifiers.meta();
            let keys = Some(event)
                .filter(|_| modified)
                .and_then(|event| record_input(&event, cfg!(target_os = "macos"), false));
            if let Some(keys) = &keys {
                recorded.set_text(keys.clone());
            }
            keys.is_some()
        });
        let mut buttons = Vec::new();
        if form.place.is_some() {
            let deleting = form.deleting.clone();
            buttons.push(
                Button::new("Delete")
                    .style(footer_style(compact).variant(ButtonVariant::DestructiveOutline))
                    .on_click(move || {
                        deleting.set(true);
                    })
                    .into(),
            );
        }
        buttons.push(Widget::from(Expanded::new(SizedBox::shrink())));
        let (abort, controls, answer) = (abort.clone(), self.clone(), form.clone());
        buttons.push(
            Button::new("Cancel")
                .style(footer_style(compact))
                .on_click(move || abort())
                .into(),
        );
        buttons.push(
            Button::new(if form.place.is_some() {
                "Save changes"
            } else {
                "Save action"
            })
            .style(primary_footer_style(compact))
            .on_click(move || controls.save(&answer))
            .into(),
        );
        let mut parts = vec![
            paragraph(title, 20.0, true),
            paragraph(
                "Actions are commands of this project that you can run from thread details.",
                14.0,
                false,
            ),
            labeled("Name", field(&form.name, "Action name", "Test", false)),
            Row::new(icons).spacing(4.0).into(),
            labeled(
                "Command",
                field(&form.command, "Action command", "bun test", true),
            ),
            labeled("Shortcut", shortcut.into()),
            labeled(
                "Preview",
                field(
                    &form.preview,
                    "Action preview",
                    "http://localhost:5173",
                    false,
                ),
            ),
            automatic.into(),
        ];
        if let Some(problem) = form.problem.get() {
            parts.push(problem_line(problem));
        }
        parts.push(Row::new(buttons).spacing(8.0).into());
        Column::new(parts)
            .spacing(14.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }
}

/// A server that never answers within ten minutes is not opened.
fn open_once_served(address: &str) {
    for _ in 0..600 {
        if butler::dev_servers::answers(address) {
            return crate::thread_details::open_link(address);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn problem_line(problem: String) -> Widget {
    Text::new(problem)
        .style(
            typography::interface()
                .font_size(12.0)
                .color(crate::ui::destructive_color()),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

fn labeled(label: &str, field: Widget) -> Widget {
    Column::new([
        Text::new(label)
            .style(
                typography::interface()
                    .font_size(14.0)
                    .font_weight(FontWeight::W500)
                    .color(ink_color()),
            )
            .into(),
        field,
    ])
    .spacing(6.0)
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn field(
    input: &TextEditingController,
    label: &str,
    placeholder: &str,
    several_lines: bool,
) -> Widget {
    let height = if several_lines { 70.0 } else { 32.0 };
    let mut editor = EditableText::new(input.clone())
        .center_single_line_vertically(true)
        .placeholder(placeholder)
        .placeholder_color(muted_color())
        .size(Size::new(0.0, height))
        .content_padding(EdgeInsets::symmetric(
            10.0,
            if several_lines { 8.0 } else { 0.0 },
        ))
        .style(typography::interface().font_size(14.0).color(ink_color()));
    if several_lines {
        editor = editor
            .input_type(TextInputTypeHint::Multiline)
            .input_action(TextInputActionHint::Newline)
            .max_lines(None);
    }
    Container::new()
        .height(height)
        .decoration(
            BoxDecoration::new()
                .border(Border::new(1.0, rule_color()))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(Widget::from(editor).accessibility_label(label))
        .into()
}

impl Actions {
    fn run(&self, action: &ProjectAction) {
        match &self.scope {
            Some(scope) => self.owner.run(&self.project, scope, action),
            None => self.owner.menu.open(None),
        }
    }

    fn add(&self) {
        self.owner
            .edit(&self.project, None, &ProjectAction::default());
    }

    /// The row, and its height.
    pub fn row(&self) -> (Widget, f32) {
        let actions = self.owner.list(&self.project);
        let offers = project_actions::importable(&self.offers, &actions);
        let main = match project_actions::primary(&actions) {
            Some(action) => {
                let (run, action) = (self.clone(), action.clone());
                let (name, glyph) = (action.name.clone(), glyph(action.icon));
                detail_button(&format!("Run {name}"), glyph, &name, move || {
                    run.run(&action);
                })
            }
            None if !offers.is_empty() => detail_button(
                "Project actions",
                "wrench",
                "Actions",
                popover::toggle(&self.owner.menu),
            ),
            None => {
                let add = self.clone();
                detail_button(
                    "Add project script",
                    "plus",
                    "Add project script",
                    move || add.add(),
                )
            }
        };
        let row = if actions.is_empty() && offers.is_empty() {
            main
        } else {
            Row::new([
                Widget::from(Expanded::new(main)),
                self.choices(actions, offers),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into()
        };
        let Some(error) = self.owner.error.get() else {
            return (row, ROW);
        };
        let column = Column::new([
            row,
            Container::new()
                .height(20.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .child(problem_line(error))
                .into(),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
        (column.into(), ROW + 20.0)
    }

    fn choices(&self, actions: Vec<ProjectAction>, offers: Vec<ProjectAction>) -> Widget {
        let chevron =
            Button::with_child("Script actions", icon("chevron-down", 14.0, muted_color()))
                .style(square())
                .on_click(popover::toggle(&self.owner.menu));
        let rows = actions.len() + offers.len() + 1 + usize::from(!offers.is_empty());
        let controls = self.clone();
        #[expect(clippy::cast_precision_loss, reason = "a menu has few rows")]
        let height = ROW * rows as f32 + 10.0;
        popover::panel(
            &self.owner.menu,
            Size::new(260.0, height),
            chevron.into(),
            move || {
                let mut rows = Vec::new();
                for (place, action) in actions.iter().enumerate() {
                    let (run, edit) = (controls.clone(), controls.clone());
                    let (chosen, edited) = (action.clone(), action.clone());
                    let name = if action.run_on_worktree_create {
                        format!("{} (setup)", action.name)
                    } else {
                        action.name.clone()
                    };
                    rows.push(
                        Row::new([
                            Widget::from(Expanded::new(line(
                                &format!("Run {}", action.name),
                                glyph(action.icon),
                                &name,
                                controls.scope.is_some(),
                                move || {
                                    run.owner.menu.close();
                                    run.run(&chosen);
                                },
                            ))),
                            Button::with_child(
                                format!("Edit {}", action.name),
                                icon("settings", 14.0, muted_color()),
                            )
                            .style(square())
                            .on_click(move || {
                                edit.owner.edit(&edit.project, Some(place), &edited);
                            })
                            .into(),
                        ])
                        .into(),
                    );
                }
                if !offers.is_empty() {
                    rows.push(
                        Container::new()
                            .height(ROW)
                            .padding(EdgeInsets::symmetric(8.0, 8.0))
                            .child(Text::new(format!("From {}", project_actions::FILE)).style(
                                typography::interface().font_size(12.0).color(muted_color()),
                            ))
                            .into(),
                    );
                }
                for offer in &offers {
                    let (import, taken) = (controls.clone(), offer.clone());
                    rows.push(line(
                        &format!("Import {}", offer.name),
                        glyph(offer.icon),
                        &offer.name,
                        true,
                        move || {
                            import.owner.menu.close();
                            import.owner.change(&import.project, |actions| {
                                project_actions::put(actions, None, taken.clone());
                            });
                        },
                    ));
                }
                let add = controls.clone();
                rows.push(line(
                    "Add project script",
                    "plus",
                    "Add project script",
                    true,
                    move || add.add(),
                ));
                Container::new()
                    .padding(EdgeInsets::all(4.0))
                    .child(Column::new(rows).cross_axis_alignment(CrossAxisAlignment::Stretch))
                    .into()
            },
        )
    }
}

fn square() -> ButtonStyle {
    ButtonStyle::new()
        .variant(ButtonVariant::Ghost)
        .background(Color::TRANSPARENT)
        .fixed_size(Size::new(ROW, ROW))
        .padding(EdgeInsets::ZERO)
}

fn line(
    label: &str,
    glyph: &str,
    words: &str,
    enabled: bool,
    press: impl Fn() + 'static,
) -> Widget {
    Button::with_child(
        label,
        Row::new([
            icon(glyph, 16.0, muted_color()),
            Expanded::new(
                Text::new(words)
                    .style(typography::interface().font_size(13.0).color(ink_color()))
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis),
            )
            .into(),
        ])
        .spacing(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .height(ROW)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .alignment(Alignment::CENTER_LEFT),
    )
    .enabled(enabled)
    .on_click(press)
    .into()
}
