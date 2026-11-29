//! Local Archive settings, following T3 Code's ArchivedThreadsPanel and SettingsRow.
use crate::{
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    projects::LocalProjects,
    threads::{ArchivedThread, ThreadStore, Workspace},
};
use incular::{prelude::*, widgets::RawTooltip};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

const INK: Color = Color::rgba(24, 24, 27, 255);
const MUTED: Color = Color::rgba(113, 113, 123, 255);
const BORDER: Color = Color::rgba(228, 228, 231, 153);
const DIVIDER: Color = Color::rgba(228, 228, 231, 128);
const RED: Color = Color::rgba(231, 0, 11, 255);

#[derive(Clone, Eq, PartialEq)]
struct Group {
    workspace: Workspace,
    title: String,
    rows: Vec<ArchivedThread>,
}

#[derive(Clone)]
pub struct Archive {
    store: Option<ThreadStore>,
    projects: Option<LocalProjects>,
    groups: Signal<Vec<Group>>,
    error: Signal<Option<String>>,
}

impl Archive {
    pub fn new(store: Option<ThreadStore>, projects: Option<LocalProjects>) -> Self {
        Self {
            store,
            projects,
            groups: Signal::new(Vec::new()),
            error: Signal::new(None),
        }
    }

    fn snapshot(&self) -> io::Result<Vec<Group>> {
        let Some(store) = &self.store else {
            return Ok(Vec::new());
        };
        let local = self
            .projects
            .as_ref()
            .map(LocalProjects::list)
            .transpose()?
            .unwrap_or_default();
        let mut groups = local
            .into_iter()
            .map(|project| Group {
                title: project.title(),
                workspace: Workspace::Local(project.root),
                rows: Vec::new(),
            })
            .collect::<Vec<_>>();
        groups.push(Group {
            workspace: Workspace::Scratch,
            title: "No project".into(),
            rows: Vec::new(),
        });
        let allowed = groups
            .iter()
            .map(|group| group.workspace.clone())
            .collect::<Vec<_>>();
        for row in store.archived(&allowed)? {
            if let Some(group) = groups
                .iter_mut()
                .find(|group| group.workspace == row.thread.workspace)
            {
                group.rows.push(row);
            }
        }
        groups.retain(|group| !group.rows.is_empty());
        Ok(groups)
    }

    pub fn refresh(&self) {
        match self.snapshot() {
            Ok(groups) => {
                self.groups.set(groups);
                self.error.set(None);
            }
            Err(error) => {
                self.groups.set(Vec::new());
                self.error.set(Some(error.to_string()));
            }
        }
    }

    fn restore(
        &self,
        thread: &ArchivedThread,
        refresh_active_history: &dyn Fn(uuid::Uuid, &Workspace),
    ) {
        let result = self
            .store
            .as_ref()
            .ok_or_else(|| io::Error::other("No local profile."))
            .and_then(|store| {
                store.set_archived(thread.thread.summary.id, &thread.thread.workspace, false)
            });
        match result {
            Ok(()) => {
                self.refresh();
                refresh_active_history(thread.thread.summary.id, &thread.thread.workspace);
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Failed to unarchive thread: {error}")));
            }
        }
    }

    pub fn view(
        &self,
        refresh_active_history: impl Fn(uuid::Uuid, &Workspace) + Clone + 'static,
    ) -> Widget {
        let groups = self.groups.get();
        let error = self.error.get();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| u64::try_from(time.as_millis()).ok())
            .unwrap_or_default();
        LayoutBuilder::new({
            let source = self.clone();
            move |_, constraints| {
                let width = constraints.max_width();
                // SettingsRow switches from a stacked group at 32rem of
                // available row content. Section headings share its inset.
                let pad = if width >= 600.0 { 16.0 } else { 12.0 };
                if groups.is_empty() {
                    let title = if error.is_some() {
                        "Could not load archived threads"
                    } else {
                        "No archived threads"
                    };
                    let description = error
                        .as_deref()
                        .unwrap_or("Archived threads will appear here.");
                    let heading = Row::new([
                        icon("archive", 14.0, MUTED),
                        text(title, 14.0, 20.0, FontWeight::W500, INK),
                    ])
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center);
                    return section(
                        "Archived threads",
                        None,
                        vec![row(heading.into(), description, None, width, pad)],
                        pad,
                    );
                }

                let mut sections = Vec::new();
                if let Some(error) = error.as_deref() {
                    sections.push(text(error, 13.0, 18.0, FontWeight::W400, RED));
                }
                for group in &groups {
                    let mut rows = Vec::new();
                    for (index, thread) in group.rows.iter().enumerate() {
                        if index != 0 {
                            rows.push(Container::new().height(1.0).color(DIVIDER).into());
                        }
                        let title = &thread.thread.summary.title;
                        let mut description =
                            format!("Archived {}", elapsed(now, thread.archived_at_millis));
                        if let Some(created) = thread.created_at_millis {
                            description.push_str(&format!(" · Created {}", elapsed(now, created)));
                        }
                        let restore_label = format!("Unarchive {title}");
                        let archived = thread.clone();
                        let archive = source.clone();
                        let refresh = refresh_active_history.clone();
                        let restore =
                            Button::with_child(restore_label, icon("archive-x", 14.0, INK))
                                .style(action_style(DIVIDER))
                                .on_click(move || archive.restore(&archived, &refresh));
                        let delete = Button::with_child(
                            format!("Delete {title}"),
                            icon("trash-2", 14.0, RED),
                        )
                        .style(action_style(Color::rgba(231, 0, 11, 51)));
                        let controls = Row::new([
                            Widget::from(RawTooltip::new("Unarchive", restore)),
                            RawTooltip::new("Delete", delete).into(),
                        ])
                        .spacing(8.0)
                        .main_axis_size(MainAxisSize::Min);
                        rows.push(row(
                            text(title, 14.0, 20.0, FontWeight::W500, INK),
                            &description,
                            Some(controls.into()),
                            width,
                            pad,
                        ));
                    }
                    let mark = match &group.workspace {
                        Workspace::Local(_) => {
                            crate::project_icon_view::project_mark(&group.title, None, 16.0)
                        }
                        Workspace::Scratch => icon("folder", 16.0, MUTED),
                    };
                    sections.push(section(&group.title, Some(mark), rows, pad));
                }
                Column::new(sections)
                    .spacing(32.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .main_axis_size(MainAxisSize::Min)
                    .into()
            }
        })
        .into()
    }
}

fn action_style(border: Color) -> ButtonStyle {
    ButtonStyle::new()
        .variant(ButtonVariant::Outline)
        .fixed_size(Size::new(28.0, 28.0))
        .border_radius(8.0)
        .border_color(border)
        .padding(EdgeInsets::ZERO)
}

fn section(title: &str, mark: Option<Widget>, rows: Vec<Widget>, pad: f32) -> Widget {
    let mut heading = Vec::new();
    heading.extend(mark);
    heading.push(text(title, 16.0, 24.0, FontWeight::W600, INK));
    let rows: [Widget; 2] = [
        Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(pad, 0.0))
            .child(
                Row::new(heading)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into(),
        Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(Color::rgba(255, 255, 255, 102))
                    .border(Border::new(1.0, BORDER))
                    .border_radius(BorderRadius::circular(12.0)),
            )
            .child(
                Column::new(rows)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .main_axis_size(MainAxisSize::Min),
            )
            .into(),
    ];
    Column::new(rows)
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .main_axis_size(MainAxisSize::Min)
        .into()
}

fn row(title: Widget, description: &str, controls: Option<Widget>, width: f32, pad: f32) -> Widget {
    let description = text(description, 14.0, 20.0, FontWeight::W400, MUTED);
    let body = Column::new([title, description])
        .spacing(4.0)
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .main_axis_size(MainAxisSize::Min);
    let content: Widget = match controls {
        None => body.into(),
        Some(controls) if width - (pad * 2.0) >= 512.0 => {
            Row::new([Expanded::new(body).into(), controls])
                .spacing(32.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into()
        }
        Some(controls) => Column::new([body.into(), controls])
            .spacing(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .main_axis_size(MainAxisSize::Min)
            .into(),
    };
    Container::new()
        .padding(EdgeInsets::symmetric(pad, 12.0))
        .child(content)
        .into()
}

fn text(value: &str, size: f32, line: f32, weight: FontWeight, paint: Color) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(line)
                .font_weight(weight)
                .color(paint),
        )
        .into()
}

fn elapsed(now: u64, date: u64) -> String {
    let elapsed = now.saturating_sub(date) / 1_000;
    match elapsed {
        ..60 => "just now".into(),
        60..3600 => format!("{}m ago", elapsed / 60),
        3600..86400 => format!("{}h ago", elapsed / 3600),
        _ => format!("{}d ago", elapsed / 86_400),
    }
}
