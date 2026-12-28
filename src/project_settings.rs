//! Settings > Projects: rename a project or take it off the list.
//! Pinned T3 ProjectsSettings.tsx and ProjectSettingsPanel.tsx.

use crate::{
    archive_settings::destructive_confirmation_overlay,
    preferences::{SettingsRow, page, text_field},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::projects::{LocalProject, LocalProjects};
use incular::prelude::*;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

/// What happened to a project of the list.
#[derive(Clone, Debug)]
pub enum Change {
    Renamed(LocalProject),
    Removed(PathBuf),
}

type Changed = Rc<dyn Fn(Change)>;

#[derive(Clone)]
struct Entry {
    project: LocalProject,
    name: TextEditingController,
}

#[derive(Clone)]
pub struct Projects {
    store: Option<LocalProjects>,
    entries: Signal<Rc<Vec<Entry>>>,
    managed: Signal<Option<PathBuf>>,
    removing: Signal<Option<LocalProject>>,
    error: Signal<Option<String>>,
    changed: Rc<RefCell<Option<Changed>>>,
    cancel_focus: FocusNode,
    confirm_focus: FocusNode,
}

/// The name's field follows its project.
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.project == other.project
    }
}

impl Projects {
    pub fn new(store: Option<LocalProjects>) -> Self {
        Self {
            store,
            entries: Signal::new(Rc::default()),
            managed: Signal::new(None),
            removing: Signal::new(None),
            error: Signal::new(None),
            changed: Rc::default(),
            cancel_focus: FocusNode::new(),
            confirm_focus: FocusNode::new(),
        }
    }

    pub fn on_change(&self, changed: impl Fn(Change) + 'static) {
        self.changed.replace(Some(Rc::new(changed)));
    }

    /// Runs when the page opens, and after each change.
    pub fn refresh(&self) {
        let listed = self
            .store
            .as_ref()
            .map_or(Ok(Vec::new()), LocalProjects::list);
        match listed {
            Ok(projects) => {
                self.error.set(None);
                self.entries.set(Rc::new(
                    projects
                        .into_iter()
                        .map(|project| {
                            let name = TextEditingController::new();
                            name.set_text(project.title());
                            Entry { project, name }
                        })
                        .collect(),
                ));
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Could not read projects: {error}")));
            }
        }
    }

    pub fn close(&self) {
        self.managed.set(None);
        self.removing.set(None);
    }

    fn tell(&self, change: Change) {
        let changed = self.changed.borrow().clone();
        if let Some(changed) = changed {
            changed(change);
        }
    }

    fn rename(&self, entry: &Entry) {
        let typed = entry.name.text();
        let typed = typed.trim();
        if typed == entry.project.title() {
            return;
        }
        let Some(store) = &self.store else { return };
        match store.rename(&entry.project.root, typed) {
            Ok(project) => {
                self.refresh();
                self.tell(Change::Renamed(project));
            }
            Err(error) => {
                entry.name.set_text(entry.project.title());
                self.error
                    .set(Some(format!("Could not rename the project: {error}")));
            }
        }
    }

    fn remove(&self, root: &Path) {
        let Some(store) = &self.store else { return };
        self.removing.set(None);
        match store.remove(root) {
            Ok(()) => {
                self.managed.set(None);
                self.refresh();
                self.tell(Change::Removed(root.to_owned()));
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Could not remove the project: {error}")));
            }
        }
    }

    pub fn view(&self, compact: bool) -> Widget {
        let entries = self.entries.get();
        let managed = self.managed.get();
        let entry = managed
            .as_ref()
            .and_then(|root| entries.iter().find(|entry| &entry.project.root == root));
        let Some(entry) = entry else {
            let rows = entries.iter().map(|entry| {
                let (managed, root) = (self.managed.clone(), entry.project.root.clone());
                SettingsRow {
                    title: entry.project.title().into(),
                    description: entry.project.root.display().to_string().into(),
                    reset: None,
                    control: button(
                        format!("Manage {}", entry.project.title()),
                        "Manage",
                        ButtonVariant::Outline,
                        move || {
                            managed.set(Some(root.clone()));
                        },
                    ),
                }
            });
            let mut rows = rows.collect::<Vec<_>>();
            if rows.is_empty() {
                rows.push(SettingsRow {
                    title: "No projects yet".into(),
                    description: "Projects you add show up here.".into(),
                    reset: None,
                    control: SizedBox::shrink().into(),
                });
            }
            return page(compact, self.error.get(), vec![("Projects", rows)]);
        };
        let back = self.managed.clone();
        let (pages, renamed) = (self.clone(), entry.clone());
        let (removing, project) = (self.removing.clone(), entry.project.clone());
        page(
            compact,
            self.error.get(),
            vec![
                (
                    "Project",
                    vec![
                        SettingsRow {
                            title: "Name".into(),
                            description: "Shown in the sidebar and thread lists.".into(),
                            reset: None,
                            control: text_field(
                                &entry.name,
                                "Project name",
                                Rc::new(move || pages.rename(&renamed)),
                            ),
                        },
                        SettingsRow {
                            title: "Folder".into(),
                            description: entry.project.root.display().to_string().into(),
                            reset: None,
                            control: button(
                                "All projects".into(),
                                "All projects",
                                ButtonVariant::Outline,
                                move || {
                                    back.set(None);
                                },
                            ),
                        },
                    ],
                ),
                (
                    "Danger",
                    vec![SettingsRow {
                        title: "Remove project".into(),
                        description: "Takes the project and its threads off the list. Files on disk are not touched, and adding the folder again brings the threads back.".into(),
                        reset: None,
                        control: button(
                            "Remove project".into(),
                            "Remove project",
                            ButtonVariant::DestructiveOutline,
                            move || {
                                removing.set(Some(project.clone()));
                            },
                        ),
                    }],
                ),
            ],
        )
    }

    pub fn confirmation_overlay(&self, underneath: Widget) -> Widget {
        let Some(project) = self.removing.get() else {
            return underneath;
        };
        let (cancel, confirm) = (self.removing.clone(), self.clone());
        destructive_confirmation_overlay(
            underneath,
            format!("Remove project \"{}\"?", project.title()),
            "Its files and saved threads stay on disk.".into(),
            self.cancel_focus.clone(),
            self.confirm_focus.clone(),
            Rc::new(move || {
                cancel.set(None);
            }),
            Rc::new(move || confirm.remove(&project.root)),
        )
    }
}

fn button(
    label: String,
    words: &str,
    variant: ButtonVariant,
    press: impl Fn() + 'static,
) -> Widget {
    Button::with_child(
        label,
        Text::new(words)
            .style(
                crate::typography::interface()
                    .font_size(14.0)
                    .font_weight(FontWeight::W500)
                    .color(if matches!(variant, ButtonVariant::DestructiveOutline) {
                        crate::ui::destructive_color()
                    } else {
                        crate::empty_workspace::ink_color()
                    }),
            )
            .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(variant)
            .height(32.0)
            .padding(EdgeInsets::symmetric(12.0, 0.0)),
    )
    .on_click(press)
    .into()
}
