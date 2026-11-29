//! The pinned T3 default catalog, in the disconnected/read-only settings state.
use crate::{
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle},
};
use incular::{prelude::*, widgets::StackFit};

#[path = "reference_keybindings_icon.rs"]
mod artwork;
#[path = "reference_keybindings_generated.rs"]
mod generated;

const INK: Color = Color::rgba(24, 24, 27, 255);
const MUTED: Color = Color::rgba(113, 113, 123, 255);
const RULE: Color = Color::rgba(228, 228, 231, 128);
const INPUT: Color = Color::rgba(212, 212, 216, 255);

struct RowData {
    group: &'static str,
    title: &'static str,
    command: &'static str,
    key: &'static str,
    when: &'static str,
}

fn catalog(query: &str) -> impl Iterator<Item = &'static RowData> {
    let query = query.trim().to_lowercase();
    generated::DEFAULTS.iter().filter(move |row| {
        query.is_empty()
            || [row.title, row.command, row.key, row.when, "Default"]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
    })
}

#[derive(Clone)]
pub(super) struct Keybindings {
    input: TextEditingController,
    query: Signal<String>,
    focus: FocusNode,
}

impl Keybindings {
    pub(super) fn new() -> Self {
        Self {
            input: TextEditingController::new(),
            query: Signal::new(String::new()),
            focus: FocusNode::new(),
        }
    }

    pub(super) fn reset(&self) {
        self.input.set_text("");
        self.query.set(String::new());
    }

    pub(super) fn view(&self, compact: bool) -> Widget {
        let search = self.clone();
        Builder::new(move |_| {
            let pane_inset = if compact { 12.0 } else { 16.0 };
            let field = search_field(&search, compact);
            let inline_controls = action_buttons(compact);
            let controls: Widget = if compact {
                Column::new([field, inline_controls])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .spacing(8.0)
                    .into()
            } else {
                Row::new([Expanded::new(field).into(), inline_controls])
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .spacing(8.0)
                    .into()
            };
            let controls = Container::new()
                .padding(EdgeInsets::symmetric(pane_inset, 12.0))
                .child(controls);
            let mut sections = vec![
                section("Keybindings", vec![controls.into()], pane_inset),
                label(
                    "Connect an environment to change keybindings.",
                    12.0,
                    16.0,
                    FontWeight::W400,
                    MUTED,
                ),
            ];
            let mut grouped = Vec::new();
            let mut title = "";
            for row in catalog(&search.query.get()) {
                if !title.is_empty() && title != row.group {
                    sections.push(section(title, std::mem::take(&mut grouped), pane_inset));
                }
                title = row.group;
                grouped.push(catalog_row(row, pane_inset, compact));
            }
            if grouped.is_empty() {
                sections.push(group(vec![
                    Container::new()
                        .height(116.0)
                        .alignment(Alignment::CENTER)
                        .child(label(
                            "No keybindings match your search.",
                            14.0,
                            20.0,
                            FontWeight::W400,
                            MUTED,
                        ))
                        .into(),
                ]));
            } else {
                sections.push(section(title, grouped, pane_inset));
            }
            Column::new(sections)
                .spacing(32.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
        })
        .into()
    }
}

fn label(
    text: impl Into<String>,
    size: f32,
    line: f32,
    weight: FontWeight,
    color: Color,
) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(line)
                .font_weight(weight)
                .color(color),
        )
        .into()
}

fn search_field(search: &Keybindings, compact: bool) -> Widget {
    let height = if compact { 36.0 } else { 32.0 };
    let edit = search.clone();
    let input = EditableText::new(search.input.clone())
        .focus_node(search.focus.clone())
        .placeholder("Search keybindings")
        .placeholder_color(MUTED)
        .content_padding(EdgeInsets::from_ltrb(35.0, 0.0, 8.0, 0.0))
        .style(
            typography::interface()
                .font_size(14.0)
                .line_height_absolute(height)
                .color(INK),
        )
        .on_changed(move |query| {
            edit.query.set(query.to_owned());
        });
    let esc = search.clone();
    let input =
        KeyboardListener::new(Widget::from(input).accessibility_label("Search keybindings"))
            .include_semantics(false)
            .on_key(move |event| {
                if event.code != Code::Escape
                    || !event.state.is_down()
                    || !esc.focus.has_primary_focus()
                {
                    return false;
                }
                if esc.query.get().is_empty() {
                    esc.focus.unfocus();
                } else {
                    esc.reset();
                }
                true
            });
    Container::new()
        .height(height)
        .decoration(
            BoxDecoration::new()
                .color(Color::WHITE)
                .border(Border::new(1.0, INPUT))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(
            Stack::new([
                Widget::from(Positioned::fill(input)),
                Positioned::new(IgnorePointer::new(icon("search", 14.0, MUTED)))
                    .left(10.0)
                    .top((height - 16.0) * 0.5)
                    .into(),
            ])
            .fit(StackFit::Expand),
        )
        .into()
}

fn action_buttons(compact: bool) -> Widget {
    let height = if compact { 36.0 } else { 32.0 };
    let add = Row::new([
        icon("plus", 16.0, INK),
        label(
            "Add keybinding",
            if compact { 16.0 } else { 14.0 },
            20.0,
            FontWeight::W500,
            INK,
        ),
    ])
    .spacing(8.0)
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Center);
    Row::new([
        Widget::from(
            Button::with_child("Add keybinding", add.into())
                .style(
                    ButtonStyle::new()
                        .height(height)
                        .padding(EdgeInsets::symmetric(11.0, 0.0)),
                )
                .enabled(false),
        ),
        Widget::from(
            Button::with_child("Open keybindings.json", artwork::file_json(INK))
                .style(
                    ButtonStyle::new()
                        .fixed_size(Size::new(height, height))
                        .padding(EdgeInsets::ZERO),
                )
                .enabled(false),
        ),
    ])
    .main_axis_size(MainAxisSize::Min)
    .spacing(8.0)
    .into()
}

fn section(title: &str, rows: Vec<Widget>, inset: f32) -> Widget {
    Column::new([
        Widget::from(
            Container::new()
                .height(28.0)
                .padding(EdgeInsets::symmetric(inset, 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(label(title, 16.0, 24.0, FontWeight::W600, INK)),
        ),
        group(rows),
    ])
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .spacing(10.0)
    .into()
}

fn group(rows: Vec<Widget>) -> Widget {
    let mut items = Vec::new();
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            items.push(Container::new().height(1.0).color(RULE).into());
        }
        items.push(row);
    }
    Container::new()
        .decoration(
            BoxDecoration::new()
                .color(Color::rgba(255, 255, 255, 102))
                .border(Border::new(1.0, RULE))
                .border_radius(BorderRadius::circular(12.0)),
        )
        .child(
            Column::new(items)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn catalog_row(row: &RowData, inset: f32, compact: bool) -> Widget {
    let title = Wrap::new([
        label(row.title, 14.0, 20.0, FontWeight::W500, INK),
        Container::new()
            .padding(EdgeInsets::symmetric(6.0, 1.0))
            .decoration(
                BoxDecoration::new()
                    .color(Color::rgba(24, 24, 27, 15))
                    .border_radius(BorderRadius::circular(4.0)),
            )
            .child(label("Default", 11.0, 16.0, FontWeight::W500, MUTED))
            .into(),
    ])
    .spacing(8.0);
    let details: Widget = Column::new([
        title.into(),
        label(
            format!(
                "When  {}",
                if row.when.is_empty() {
                    "Always"
                } else {
                    row.when
                }
            ),
            12.0,
            24.0,
            FontWeight::W400,
            MUTED,
        ),
    ])
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Start)
    .into();
    let keys = badges(row.key);
    let content: Widget = if compact {
        Column::new([details, keys])
            .spacing(8.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .into()
    } else {
        Row::new([Expanded::new(details).into(), keys])
            .spacing(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into()
    };
    Container::new()
        .padding(EdgeInsets::symmetric(inset, 12.0))
        .child(content)
        .into()
}

fn badges(value: &str) -> Widget {
    let parts = value
        .split('+')
        .map(|part| {
            let caption = match part {
                "mod" => {
                    if cfg!(target_os = "macos") {
                        "⌘".to_owned()
                    } else {
                        "Ctrl".to_owned()
                    }
                }
                "alt" => {
                    if cfg!(target_os = "macos") {
                        "⌥".to_owned()
                    } else {
                        "Alt".to_owned()
                    }
                }
                "shift" => "⇧".to_owned(),
                "ctrl" => "⌃".to_owned(),
                one if one.len() == 1 => one.to_uppercase(),
                other => other.to_owned(),
            };
            Container::new()
                .height(20.0)
                .constraints(Constraints::new(20.0, 70.0, 20.0, 20.0))
                .padding(EdgeInsets::symmetric(4.0, 0.0))
                .alignment(Alignment::CENTER)
                .decoration(
                    BoxDecoration::new()
                        .color(Color::rgba(24, 24, 27, 18))
                        .border_radius(BorderRadius::circular(4.0)),
                )
                .child(label(caption, 12.0, 16.0, FontWeight::W500, MUTED))
                .into()
        })
        .collect::<Vec<Widget>>();
    Wrap::new(parts).spacing(4.0).run_spacing(4.0).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_offline_keybindings_filter_command_title_key_when_or_source() {
        assert_eq!(catalog("").count(), 88);
        assert_eq!(
            catalog(" VIEW.reopenClosed ")
                .map(|r| r.title)
                .collect::<Vec<_>>(),
            ["Reopen Closed Tab"]
        );
        assert_eq!(
            catalog("preview: find").map(|r| r.key).collect::<Vec<_>>(),
            ["mod+f"]
        );
        assert_eq!(
            catalog("mod+shift+f")
                .map(|r| r.command)
                .collect::<Vec<_>>(),
            ["projectSearch.toggle", "workspace.focusPrevious"]
        );
        assert_eq!(catalog("usagePageOpen").count(), 7);
        assert_eq!(catalog("Default").count(), 88);
        assert_eq!(catalog("nonexistent").count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn workspace_keybindings_show_and_search_the_disconnected_catalog() {
        use std::{
            fs,
            path::PathBuf,
            thread,
            time::{Duration, Instant},
        };
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp =
            Temp(std::env::temp_dir().join(format!("butler-keybindings-{}", uuid::Uuid::new_v4())));
        fs::create_dir_all(&temp.0).unwrap();
        let profile = temp.0.join("profile");
        butler::profile::Profile::new(&profile)
            .complete_onboarding()
            .unwrap();
        let workspace = temp.0.join("Workspace");
        fs::create_dir_all(&workspace).unwrap();
        butler::projects::LocalProjects::new(&profile)
            .open_named(&workspace, "Keybindings workspace")
            .unwrap();
        let mut app =
            crate::application(Some(profile), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            assert!(
                (0..60).any(|_| {
                    if simulation.click("Open provider settings").is_ok() {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(5));
                        false
                    }
                }),
                "settings launcher must be mounted"
            );
            simulation.click("Keybindings").unwrap();
            simulation.focus("Search keybindings").unwrap();
            assert!(simulation.click("Add keybinding").is_err());
            assert!(simulation.click("Open keybindings.json").is_err());
            simulation
                .type_into("Search keybindings", "file PICKER")
                .unwrap();
            simulation.focus("File Picker: Toggle").unwrap();
            assert!(simulation.focus("Command Palette: Toggle").is_err());
            simulation.focus("Search keybindings").unwrap();
            simulation.press(Code::Escape).unwrap();
            simulation.focus("Command Palette: Toggle").unwrap();
            simulation
                .type_into("Search keybindings", "unmatched-factory-fixture")
                .unwrap();
            simulation
                .focus("No keybindings match your search.")
                .unwrap();
            simulation.click("Providers").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation.focus("Command Palette: Toggle").unwrap();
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
                return;
            }
            thread::park_timeout(Duration::from_millis(4));
        }
        panic!("keybindings UI fixture did not finish");
    }
}
