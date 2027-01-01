//! Opens a thread's folder in an installed editor or the file manager.
//! Pinned T3 OpenInPicker.tsx.

use crate::{
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color},
    popover,
    settings_icons::icon,
    thread_details::detail_button,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::RealPath;
use butler::{editor_host::Host, editor_launch::EDITORS, profile::Profile};
use incular::{prelude::*, runtime::BuildContext, widgets::MenuController};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

const FILES: &str = "file-manager";
const ROW: f32 = 32.0;

#[derive(Clone)]
pub struct OpenIn {
    profile: Option<Profile>,
    menu: MenuController,
    /// Installed editors, looked for once for each folder.
    hosts: Lookup<(PathBuf, u64), Host>,
    preferred: Signal<Option<&'static str>>,
    error: Signal<Option<String>>,
}

/// What the row can offer for one folder.
#[derive(Clone)]
pub struct Editors {
    owner: OpenIn,
    root: PathBuf,
    host: Option<Rc<Host>>,
}

impl OpenIn {
    pub fn new(profile: Option<Profile>) -> Self {
        let preferred = profile
            .as_ref()
            .and_then(|profile| profile.preferred_editor().ok().flatten())
            .map(|editor| editor.id);
        Self {
            profile,
            menu: MenuController::new(),
            hosts: Lookup::default(),
            preferred: Signal::new(preferred),
            error: Signal::new(None),
        }
    }

    pub fn poll(&self, cx: &BuildContext, root: Option<&Path>) -> Option<Editors> {
        // Programs here cannot open a folder of a server.
        let root = root.filter(|root| !butler::remote::is_remote(root));
        let folder = root.map(Path::to_owned);
        let key = folder.clone().map(|root| (root, 0));
        let host = self
            .hosts
            .latest(cx, key, move || Host::local(&folder?.real_path().ok()?));
        Some(Editors {
            owner: self.clone(),
            root: root?.to_owned(),
            host,
        })
    }

    /// Opens a folder in the editor picked last, or else the first one found.
    pub fn open_favorite(&self, cx: &BuildContext, root: PathBuf) {
        if butler::remote::is_remote(&root) {
            let problem = "This folder is on a server, where programs here cannot open it.";
            self.error.set(Some(problem.into()));
            return;
        }
        let (owner, preferred) = (self.clone(), self.preferred.get());
        let folder = root.clone();
        let _ = cx.spawn_blocking(
            move || {
                let host = Host::local(&folder.real_path().ok()?)?;
                let found = host.available();
                let editor = found
                    .iter()
                    .find(|editor| Some(editor.id) == preferred)
                    .or(found.first())
                    .filter(|_| preferred != Some(FILES))
                    .copied()?;
                Some(host.open_folder(editor))
            },
            move |opened, _| {
                let opened = opened
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| open::that_detached(&root));
                owner.error.set(
                    opened
                        .err()
                        .map(|error| format!("Could not open the folder: {error}")),
                );
            },
        );
    }

    fn remember(&self, id: &'static str) {
        self.preferred.set(Some(id));
        if let Some(profile) = &self.profile
            && let Err(error) = profile.set_preferred_editor(id)
        {
            eprintln!("Butler: could not save the preferred editor: {error}");
        }
    }
}

impl Editors {
    /// Editors first; the file manager is always last.
    fn choices(&self) -> Vec<(&'static str, &'static str)> {
        let mut choices = self
            .host
            .iter()
            .flat_map(|host| host.available())
            .map(|editor| (editor.id, editor.label))
            .collect::<Vec<_>>();
        choices.retain(|(id, _)| *id != FILES);
        choices.push((
            FILES,
            if cfg!(target_os = "macos") {
                "Finder"
            } else {
                "Files"
            },
        ));
        choices
    }

    fn first(&self) -> (&'static str, &'static str) {
        let choices = self.choices();
        let preferred = self.owner.preferred.get();
        choices
            .iter()
            .find(|(id, _)| Some(*id) == preferred)
            .copied()
            .unwrap_or(choices[0])
    }

    fn open(&self, id: &'static str) {
        let opened = if id == FILES {
            open::that_detached(&self.root)
        } else {
            let editor = EDITORS.iter().find(|editor| editor.id == id);
            match self.host.as_ref().zip(editor) {
                Some((host, editor)) => host.open_folder(*editor),
                None => return,
            }
        };
        self.owner.error.set(
            opened
                .err()
                .map(|error| format!("Could not open the folder: {error}")),
        );
    }

    /// The row, and its height.
    pub fn row(&self) -> (Widget, f32) {
        let (id, label) = self.first();
        let press = self.clone();
        let name = format!("Open in {label}");
        let main = detail_button(
            &name,
            if id == FILES { "folder" } else { "code-xml" },
            &name,
            move || press.open(id),
        );
        let choices = self.choices();
        let chevron =
            Button::with_child("Choose editor", icon("chevron-down", 14.0, muted_color()))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .background(Color::TRANSPARENT)
                        .fixed_size(Size::new(ROW, ROW))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(popover::toggle(&self.owner.menu));
        let editors = self.clone();
        let menu = popover::panel(
            &self.owner.menu,
            Size::new(200.0, ROW * choices.len() as f32 + 10.0),
            chevron.into(),
            move || {
                let rows = choices.iter().map(|&(id, label)| {
                    let editors = editors.clone();
                    let mut line = vec![Widget::from(Expanded::new(
                        Text::new(label)
                            .style(typography::interface().font_size(13.0).color(ink_color())),
                    ))];
                    if editors.first().0 == id {
                        line.push(icon("check", 14.0, ink_color()));
                    }
                    Button::with_child(
                        label,
                        Row::new(line)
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
                    .on_click(move || {
                        editors.owner.menu.close();
                        editors.owner.remember(id);
                        editors.open(id);
                    })
                    .into()
                });
                Container::new()
                    .padding(EdgeInsets::all(4.0))
                    .child(
                        Column::new(rows.collect::<Vec<Widget>>())
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    )
                    .into()
            },
        );
        let row = Row::new([Widget::from(Expanded::new(main)), menu])
            .cross_axis_alignment(CrossAxisAlignment::Center);
        let Some(error) = self.owner.error.get() else {
            return (row.into(), ROW);
        };
        let column = Column::new([
            Widget::from(row),
            Container::new()
                .height(20.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .child(
                    Text::new(error)
                        .style(
                            typography::interface()
                                .font_size(12.0)
                                .color(crate::ui::destructive_color()),
                        )
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis),
                )
                .into(),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
        (column.into(), ROW + 20.0)
    }
}
