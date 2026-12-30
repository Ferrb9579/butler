//! The pinned T3 shortcut catalog and its environment-scoped editing surface.
use crate::{
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle},
};
use butler::{
    keybinding_rows::{self, Row as BindingRow, Source},
    keybindings::{RowData, Rule, catalog as default_rows, command_options, defaults, merge},
};
use incular::{prelude::*, runtime::Memo, widgets::StackFit};
use std::{collections::HashSet, rc::Rc};

#[path = "reference_keybindings_icon.rs"]
mod artwork;
#[path = "keybinding_editor.rs"]
mod editor;
#[path = "keybinding_open_config.rs"]
mod open_config;
#[path = "keybinding_row_menu.rs"]
mod row_menu;
use editor::{Editor, Scope};

fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 123, 255)
}
fn card_border_color() -> Color {
    crate::theme::rgba(228, 228, 231, 153)
}
fn rule_color() -> Color {
    crate::theme::rgba(228, 228, 231, 128)
}
const ROW_GRID_MIN: f32 = 512.0;
fn input_color() -> Color {
    crate::theme::rgba(212, 212, 216, 255)
}

fn catalog(query: &str) -> impl Iterator<Item = &'static RowData> {
    let query = query.trim().to_lowercase();
    default_rows().iter().filter(move |row| {
        query.is_empty()
            || [row.title, row.command, row.key, row.when, "Default"]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
    })
}

#[derive(Clone, PartialEq)]
struct LocalRow {
    group: &'static str,
    title: &'static str,
    binding: BindingRow,
}

fn group_for_command(command: &str) -> (&'static str, usize) {
    const GROUPS: &[&str] = &[
        "Navigation",
        "Threads",
        "Composer",
        "Terminal",
        "Preview & diff",
        "Appearance",
        "Project scripts",
        "Other",
    ];
    let index = match command.split('.').next().unwrap_or_default() {
        "sidebar" | "rightPanel" | "commandPalette" | "filePicker" | "projectSearch" | "editor" => {
            0
        }
        "thread" | "chat" | "pullRequest" => 1,
        "composer" | "modelPicker" => 2,
        "terminal" => 3,
        "preview" | "diff" => 4,
        "theme" | "appearance" | "themeEditor" => 5,
        "script" => 6,
        _ => 7,
    };
    (GROUPS[index], index)
}

fn profile_catalog(custom: &[Rule]) -> Option<Rc<[LocalRow]>> {
    let choices = command_options();

    let defaults = defaults();
    let bindings = keybinding_rows::build(&merge(&defaults, custom), &defaults);
    let mut rows: Vec<_> = bindings
        .into_iter()
        .filter_map(|binding| {
            let command = binding.identity.command.as_str();
            let (rank, (_, title)) = choices
                .iter()
                .enumerate()
                .find(|(_, (id, _))| *id == command)?;
            let (group, index) = group_for_command(command);
            let sort_key = if command.starts_with("usage.") {
                "usage.cost".to_owned()
            } else {
                command.to_lowercase()
            };
            Some((
                index,
                sort_key,
                rank,
                LocalRow {
                    group,
                    title,
                    binding,
                },
            ))
        })
        .collect();
    rows.sort_by(|a, b| {
        (&a.0, &a.1, &a.2, &a.3.binding.identity.key).cmp(&(
            &b.0,
            &b.1,
            &b.2,
            &b.3.binding.identity.key,
        ))
    });
    Some(Rc::from(
        rows.into_iter()
            .map(|(_, _, _, row)| row)
            .collect::<Vec<_>>(),
    ))
}

#[derive(Clone)]
struct DisplayRow {
    title: &'static str,
    key: String,
    when: String,
    source: Source,
    unassigned: bool,
    model: Option<BindingRow>,
}

#[derive(Clone)]
pub(super) struct Keybindings {
    input: TextEditingController,
    query: Signal<String>,
    focus: FocusNode,
    local: Memo<Option<Rc<[LocalRow]>>>,
    factory: Rc<[LocalRow]>,
    editor: Editor,
    open_config: open_config::OpenConfig,
    scope: Signal<Option<Rc<Scope>>>,
    row_menus: row_menu::Menus,
    inline_editors: editor::inline::Sessions,
}

impl Keybindings {
    pub(super) fn new(local_keys: crate::local_keybindings::LocalKeybindings) -> Self {
        Self {
            input: TextEditingController::new(),
            query: Signal::new(String::new()),
            focus: FocusNode::new(),
            local: Memo::new(move || {
                let custom = local_keys.custom();
                (!custom.is_empty())
                    .then(|| profile_catalog(&custom))
                    .flatten()
            }),
            factory: profile_catalog(&[]).unwrap_or_default(),
            editor: Editor::new(),
            open_config: open_config::OpenConfig::new(),
            scope: Signal::new(None),
            row_menus: row_menu::Menus::default(),
            inline_editors: editor::inline::Sessions::default(),
        }
    }

    pub(super) fn attach_owned_desktop(&self, profile: butler::profile::Profile) {
        self.scope.set(Some(Rc::new(Scope::owned_desktop(profile))));
    }

    pub(super) fn poll(&self, cx: &BuildContext) {
        let scope = self.scope.get_untracked();
        self.editor.poll(cx, scope.as_deref());
        self.open_config.poll(cx, scope.as_deref());
    }

    pub(super) fn reset(&self) {
        self.editor.cancel();
        self.open_config.clear_error();
        self.inline_editors.retain(|_| false);
        self.row_menus.retain(|_| false);
        self.input.set_text("");
        self.query.set(String::new());
    }

    pub(super) fn view(&self, compact: bool) -> Widget {
        let search = self.clone();
        Builder::new(move |_| {
            let local = search.local.get();
            let pane_inset = if compact { 12.0 } else { 16.0 };
            let field = search_field(&search, compact);
            let scope = search.scope.get();
            let writable = scope.as_ref().is_some_and(|scope| scope.can_save());
            let local = if local.is_none() && writable {
                Some(search.factory.clone())
            } else {
                local
            };
            let editor_active = search.editor.active.get();
            let begin = search.editor.clone();
            let open = search.open_config.clone();
            let enable_open = open.can_start(scope.as_deref());
            let inline_controls = action_buttons(
                compact,
                writable && !editor_active,
                move || begin.begin(),
                enable_open,
                move || open.request(),
            );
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
            let mut sections = vec![section("Keybindings", vec![controls.into()], pane_inset)];
            if !writable {
                sections.push(label(
                    scope
                        .as_ref()
                        .map_or(keybinding_rows::ReadOnlyReason::Disconnected, |scope| {
                            scope.read_only_reason()
                        })
                        .message(),
                    12.0,
                    16.0,
                    FontWeight::W400,
                    muted_color(),
                ));
            } else if editor_active {
                let rows = if let Some(local) = &local {
                    local.iter().map(|row| row.binding.clone()).collect()
                } else {
                    let defaults = defaults();
                    keybinding_rows::build(&defaults, &defaults)
                };
                sections.push(group(vec![search.editor.view(compact, pane_inset, rows)]));
            }
            if !editor_active && let Some(error) = search.editor.failure() {
                sections.push(label(
                    format!("Unable to change keybinding: {error}"),
                    12.0,
                    18.0,
                    FontWeight::W400,
                    crate::ui::destructive_color(),
                ));
            }
            if let Some(error) = search.open_config.error() {
                sections.push(label(
                    format!("Unable to open keybindings file: {error}"),
                    12.0,
                    18.0,
                    FontWeight::W400,
                    crate::ui::destructive_color(),
                ));
            }
            let query = search.query.get();
            let visible: Vec<_> = local
                .as_ref()
                .into_iter()
                .flat_map(|rows| rows.iter())
                .filter(|row| row.binding.matches(&query, row.title))
                .collect();
            let visible_ids: HashSet<_> = visible
                .iter()
                .filter(|_| writable)
                .map(|row| &row.binding.identity)
                .collect();
            search.inline_editors.retain(|id| visible_ids.contains(id));
            search.row_menus.retain(|id| visible_ids.contains(id));
            let mut grouped = Vec::new();
            let mut title = "";
            let mut append = |group, row| {
                if !title.is_empty() && title != group {
                    sections.push(section(title, std::mem::take(&mut grouped), pane_inset));
                }
                title = group;
                let menu = if writable {
                    row_menu::for_row(&search.row_menus, &search.editor, &row, compact)
                } else {
                    None
                };
                let editable = row
                    .model
                    .as_ref()
                    .filter(|_| writable)
                    .map(|model| (search.inline_editors.for_row(model), search.editor.clone()));
                let stable = row
                    .model
                    .as_ref()
                    .map(|model| format!("{:?}", model.identity));
                let widget = catalog_row_widgets(row, pane_inset, compact, menu, editable);
                grouped.push(if let Some(stable) = stable {
                    widget.with_key(stable.as_str())
                } else {
                    widget
                });
            };
            if local.is_some() {
                for row in visible {
                    append(
                        row.group,
                        DisplayRow {
                            title: row.title,
                            key: row.binding.identity.key.clone(),
                            when: row.binding.identity.when.clone(),
                            source: row.binding.source,
                            unassigned: row.binding.unassigned,
                            model: Some(row.binding.clone()),
                        },
                    );
                }
            } else {
                for row in catalog(&query) {
                    append(row.group, DisplayRow::from(row));
                }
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
                            muted_color(),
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
    // T3 InputGroup surrounds the h-9 / h-8 native input with its own
    // 1px rim. The inset includes the source 14px icon's inline margins
    // and the small input's 6px leading padding, not a second gutter.
    let input_height = if compact { 36.0 } else { 32.0 };
    let height = input_height + 2.0;
    let edit = search.clone();
    let input = EditableText::new(search.input.clone())
        .center_single_line_vertically(true)
        .focus_node(search.focus.clone())
        .placeholder("Search keybindings")
        .placeholder_color(muted_color())
        .content_padding(EdgeInsets::from_ltrb(27.0, 0.0, 9.0, 0.0))
        .style(
            typography::interface()
                .font_size(if compact { 16.0 } else { 14.0 })
                .line_height_absolute(if compact { 30.0 } else { 26.0 })
                .color(ink_color()),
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
                .color(crate::theme::rgba(252, 252, 252, 255))
                .border(Border::new(1.0, input_color()))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(
            Stack::new([
                Widget::from(Positioned::fill(input)),
                Positioned::new(IgnorePointer::new(icon(
                    "search",
                    14.0,
                    crate::theme::rgba(24, 24, 27, 204),
                )))
                .left(9.0)
                .top((input_height - 14.0) * 0.5)
                .into(),
            ])
            .fit(StackFit::Expand),
        )
        .into()
}

#[cfg(test)]
mod search_appearance_tests {
    use super::*;
    use incular::{
        core::{Transform, time::Instant},
        rendering::{Brush, PaintCommand},
        runtime::Runtime,
    };

    #[test]
    fn search_field_paints_reference_light_fill_inset_and_responsive_outer_height() {
        typography::register();
        for (compact, expected_inner, size) in [(false, 33.0, 14.0), (true, 37.0, 16.0)] {
            let state = Keybindings::new(crate::local_keybindings::LocalKeybindings::new(None));
            let mut runtime = Runtime::new(
                Directionality::new(
                    TextDirection::Ltr,
                    Align::new(Alignment::TOP_LEFT, search_field(&state, compact)),
                )
                .into(),
            )
            .unwrap();
            let (paint, _) = runtime
                .run_frame_at(Constraints::tight(Size::new(300.0, 90.0)), Instant::now())
                .unwrap();
            assert!(incular::rendering::expand_pictures(paint.commands()).any(|draw| matches!(draw,
                PaintCommand::RRect { rrect, brush: Brush::Solid(color) }
                if *color == Color::rgba(252, 252, 252, 255) && rrect.rect.size.height == expected_inner
            )));
            let mut transforms = vec![Transform::IDENTITY];
            let mut placeholder = None;
            for command in incular::rendering::expand_pictures(paint.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform))
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::GlyphRun { run, color }
                        if *color == muted_color() && run.font_size == size =>
                    {
                        if let Some(glyph) = run.glyphs.first() {
                            placeholder = Some(
                                transforms
                                    .last()
                                    .unwrap()
                                    .transform_point(run.origin + glyph.offset),
                            );
                        }
                    }
                    _ => {}
                }
            }
            let origin = placeholder.expect("placeholder actually painted");
            assert!((27.75..=29.25).contains(&origin.x), "{origin:?}");
        }
    }
}

fn action_buttons(
    compact: bool,
    enable_add: bool,
    add_keybinding: impl Fn() + 'static,
    enable_open: bool,
    open_config: impl Fn() + 'static,
) -> Widget {
    let height = if compact { 36.0 } else { 32.0 };
    let add = Row::new([
        icon("plus", 16.0, ink_color()),
        label(
            "Add keybinding",
            if compact { 16.0 } else { 14.0 },
            20.0,
            FontWeight::W500,
            ink_color(),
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
                .enabled(enable_add)
                .on_click(add_keybinding),
        ),
        crate::tooltip::tip(
            "Open keybindings.json",
            Button::with_child("Open keybindings.json", artwork::file_json(ink_color()))
                .style(
                    ButtonStyle::new()
                        .fixed_size(Size::new(height, height))
                        .padding(EdgeInsets::ZERO),
                )
                .enabled(enable_open)
                .on_click(open_config),
        )
        .prefer_below(false)
        .into(),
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
                .child(label(title, 16.0, 24.0, FontWeight::W600, ink_color())),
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
            items.push(Container::new().height(1.0).color(rule_color()).into());
        }
        items.push(row);
    }
    Container::new()
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(255, 255, 255, 102))
                .border(Border::new(1.0, card_border_color()))
                .border_radius(BorderRadius::circular(12.0)),
        )
        .child(
            Column::new(items)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn row_uses_grid(content_width: f32) -> bool {
    content_width >= ROW_GRID_MIN
}

impl From<&'static RowData> for DisplayRow {
    fn from(row: &'static RowData) -> Self {
        Self {
            title: row.title,
            key: row.key.to_owned(),
            when: row.when.to_owned(),
            source: Source::Default,
            unassigned: false,
            model: None,
        }
    }
}

fn source_badge(source: Source, compact: bool) -> Widget {
    let height = if compact { 20.0 } else { 16.0 };
    let size = if compact { 12.0 } else { 10.0 };
    Container::new()
        .height(height)
        .padding(EdgeInsets::symmetric(4.0, 0.0))
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(252, 252, 252, 255))
                .border(Border::new(1.0, input_color()))
                .border_radius(BorderRadius::circular(4.0)),
        )
        .child(
            Align::new(
                Alignment::CENTER,
                label(source.label(), size, size, FontWeight::W500, ink_color()),
            )
            .width_factor(1.0),
        )
        .into()
}

#[cfg(test)]
fn catalog_row(row: DisplayRow, inset: f32, compact: bool) -> Widget {
    catalog_row_widgets(row, inset, compact, None, None)
}

fn catalog_row_widgets(
    row: DisplayRow,
    inset: f32,
    compact: bool,
    menu: Option<row_menu::Control>,
    editable: Option<(editor::inline::Inline, Editor)>,
) -> Widget {
    let hovered = menu.as_ref().map(|menu| menu.hovered.clone());
    let menu = menu.map(|menu| menu.widget);
    // SettingsRow's container query uses its content width (after the
    // responsive horizontal padding), not the viewport's sm breakpoint.
    let layout = LayoutBuilder::new(move |_, constraints| {
        let title = label(row.title, 14.0, 20.0, FontWeight::W500, ink_color());
        let title: Widget = if row.source == Source::Default {
            title
        } else {
            Wrap::new([title, source_badge(row.source, compact)])
                .spacing(8.0)
                .cross_axis_alignment(WrapCrossAlignment::Center)
                .into()
        };
        let unassigned_help = || {
            label(
                "No keyboard shortcut assigned. Click Unassigned to set one.",
                12.0,
                18.0,
                FontWeight::W400,
                muted_color(),
            )
        };
        let description = if let Some((edit, _)) = &editable {
            edit.condition_view(row.title, row.unassigned.then(unassigned_help))
        } else if row.unassigned {
            unassigned_help()
        } else {
            when_clause(&row.when)
        };
        let details = Column::new([title, description])
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Start);
        let chip_inset = if row_uses_grid(constraints.max_width()) {
            0.0
        } else {
            6.0
        };
        let pill = if row.unassigned {
            label("Unassigned", 14.0, 20.0, FontWeight::W400, muted_color())
        } else {
            badges(&row.key)
        };
        let keys: Widget =
            if let Some(((edit, shared), model)) = editable.as_ref().zip(row.model.as_ref()) {
                edit.view(shared.clone(), row.title, model.clone(), pill, compact)
            } else {
                Container::new()
                    .padding(EdgeInsets::symmetric(
                        chip_inset,
                        if compact { 6.0 } else { 4.0 },
                    ))
                    .child(pill)
                    .into()
            };
        let key_controls: Widget = if let Some(menu) = &menu {
            Row::new([menu.clone(), keys])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .spacing(6.0)
                .into()
        } else {
            keys
        };
        if row_uses_grid(constraints.max_width()) {
            Row::new([Widget::from(Expanded::new(details)), key_controls])
                .spacing(32.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into()
        } else {
            Column::new([Widget::from(details), key_controls])
                .spacing(12.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Start)
                .into()
        }
    });
    let container = Container::new()
        .padding(EdgeInsets::symmetric(inset, 12.0))
        .child(layout);
    if let Some(hovered) = hovered {
        let entered = hovered.clone();
        incular::widgets::MouseRegion::new(container)
            .opaque(false)
            .on_enter(move |_| {
                entered.set(true);
            })
            .on_exit(move |_| {
                hovered.set(false);
            })
            .into()
    } else {
        container.into()
    }
}

// The disconnected catalog wraps these in an inert region in T3. Render
// the visible trigger without registering a clickable or focusable action.
fn when_clause(expression: &str) -> Widget {
    let always = expression.is_empty();
    let text = Text::new(if always { "Always" } else { expression })
        .style(
            TextStyle::new()
                .font_family(crate::typography::code_family())
                .fallback_family(FontFamily::Monospace)
                .font_size(11.0)
                .line_height_absolute(16.0)
                .font_weight(FontWeight::W500)
                .color(if always { muted_color() } else { ink_color() }),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis);
    let trigger = Container::new()
        .height(20.0)
        .padding(EdgeInsets::symmetric(6.0, 0.0))
        .child(
            Row::new([
                Widget::from(Flexible::new(text)),
                icon("chevron-down", 14.0, crate::theme::rgba(113, 113, 123, 153)),
            ])
            // The Button's svg horizontal margins are -2px on both sides.
            .spacing(2.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        );
    Container::new()
        .height(24.0)
        .child(
            Row::new([
                label(
                    "When",
                    12.0,
                    12.0,
                    FontWeight::W400,
                    crate::theme::rgba(113, 113, 123, 179),
                ),
                Flexible::new(trigger).into(),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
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
                .constraints(Constraints::new(20.0, f32::INFINITY, 20.0, 20.0))
                .padding(EdgeInsets::symmetric(4.0, 0.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(24, 24, 27, 18))
                        .border_radius(BorderRadius::circular(4.0)),
                )
                .child(
                    Align::new(
                        Alignment::CENTER,
                        label(caption, 12.0, 16.0, FontWeight::W500, muted_color()),
                    )
                    .width_factor(1.0),
                )
                .into()
        })
        .collect::<Vec<Widget>>();
    Wrap::new(parts).spacing(4.0).run_spacing(4.0).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use butler::RealPath;

    #[test]
    fn catalog_rows_use_their_content_width_for_the_grid_breakpoint() {
        assert!(!row_uses_grid(511.99));
        assert!(row_uses_grid(512.0));
        assert!(row_uses_grid(640.0));
    }

    #[test]
    fn mounted_default_row_moves_chips_at_the_inner_container_boundary() {
        use incular::runtime::Runtime;

        fn node(runtime: &Runtime, label: &str) -> Rect {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            while let Some(id) = ids.pop() {
                let Some(node) = tree.node(id) else { continue };
                if node.label.as_deref() == Some(label) {
                    return node.bounds;
                }
                ids.extend(node.children.iter().copied());
            }
            panic!("missing semantic text: {label}");
        }

        let row = catalog("commandPalette.toggle").next().unwrap();
        let root = Column::new([catalog_row(DisplayRow::from(row), 16.0, false)])
            .cross_axis_alignment(CrossAxisAlignment::Stretch);
        let mut runtime =
            Runtime::new(Directionality::new(TextDirection::Ltr, root).into()).unwrap();
        let modifier = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        };

        runtime
            .run_frame(Constraints::tight(Size::new(543.0, 160.0)))
            .unwrap();
        let narrow_title = node(&runtime, row.title);
        let narrow_when = node(&runtime, "When");
        let narrow_keys = node(&runtime, modifier);
        assert!(narrow_keys.origin.y > narrow_when.origin.y + narrow_when.size.height);
        assert!(
            narrow_keys.origin.x - narrow_title.origin.x < 20.0,
            "layout: {narrow_title:?}, {narrow_when:?}, {narrow_keys:?}"
        );

        runtime
            .run_frame(Constraints::tight(Size::new(544.0, 160.0)))
            .unwrap();
        let wide_title = node(&runtime, row.title);
        let wide_when = node(&runtime, "When");
        let wide_keys = node(&runtime, modifier);
        assert!(wide_title.origin.y < wide_keys.origin.y);
        assert!(wide_keys.origin.y < wide_when.origin.y);
        assert!(
            wide_keys.origin.x > 470.0,
            "layout: {wide_title:?}, {wide_when:?}, {wide_keys:?}"
        );
    }

    #[test]
    fn all_pinned_default_chords_compile_and_have_no_settings_conflict_warnings() {
        use butler::keybindings::{Rule, conflicts};

        let rows: Vec<_> = default_rows()
            .iter()
            .map(|row| {
                let rule = Rule::compile(
                    row.command,
                    row.key,
                    (!row.when.is_empty()).then_some(row.when),
                )
                .unwrap_or_else(|| panic!("invalid pinned row: {}", row.command));
                assert_eq!(rule.shortcut.input(), row.key);
                (row, rule.shortcut)
            })
            .collect();
        assert_eq!(rows.len(), 88);
        for (i, (a, ak)) in rows.iter().enumerate() {
            for (b, bk) in &rows[i + 1..] {
                for mac in [false, true] {
                    assert!(
                        !conflicts(ak, a.when, bk, b.when, mac),
                        "unexpected built-in conflict: {} vs {} (Mac: {mac})",
                        a.command,
                        b.command
                    );
                }
            }
        }
    }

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
    fn owned_desktop_add_saves_and_dispatches_a_recorded_shortcut_without_restart() {
        use butler::profile::Profile;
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
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-scope-add-{}", uuid::Uuid::new_v4())),
        );
        let profile = Profile::new(&temp.0);
        profile.complete_onboarding().unwrap();
        let mut app =
            crate::application(Some(temp.0.clone()), Some(temp.0.clone()), "Fixture".into())
                .unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            let until = |name: &str| {
                assert!(
                    (0..100).any(|_| {
                        if simulation.focus(name).is_ok() {
                            true
                        } else {
                            thread::sleep(Duration::from_millis(8));
                            false
                        }
                    }),
                    "could not focus {name}"
                );
            };
            until("Settings");
            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            until("Add keybinding");
            simulation.click("Add keybinding").unwrap();
            until("New keybinding");
            assert!(simulation.click("Save").is_err());
            simulation.click("Command").unwrap();
            simulation.press(Code::Home).unwrap();
            simulation
                .press_key(KeyboardKey::Character("s".into()), Code::KeyS)
                .unwrap();
            simulation
                .press_key(KeyboardKey::Character("i".into()), Code::KeyI)
                .unwrap();
            simulation.press(Code::Enter).unwrap();
            let (id, caption) = ("sidebar.toggle", "Sidebar: Toggle");
            let field = format!("Keybinding for {caption}");
            until(&field);
            simulation.click(&field).unwrap();
            simulation.key_down(Code::ControlLeft).unwrap();
            simulation
                .press_key(KeyboardKey::Named(NamedKey::F9), Code::F9)
                .unwrap();
            simulation.key_up(Code::ControlLeft).unwrap();
            simulation
                .click("Edit when clause for new keybinding")
                .unwrap();
            until("When expression");
            simulation
                .type_into("When expression", "isDesktop &&")
                .unwrap();
            until("Use variables with !, &&, ||, and parentheses.");
            assert!(simulation.click("Save").is_err());
            assert!(!profile.keybinding_config_path().exists());
            simulation
                .click("Edit when clause for new keybinding")
                .unwrap();
            assert!(simulation.focus("When expression").is_err());
            simulation
                .click("Edit when clause for new keybinding")
                .unwrap();
            simulation
                .type_into("When expression", "isDesktop")
                .unwrap();
            assert!(
                simulation
                    .focus("Use variables with !, &&, ||, and parentheses.")
                    .is_err()
            );
            simulation
                .click("Edit when clause for new keybinding")
                .unwrap();
            until("Save");
            simulation.click("Save").unwrap();
            until("Add keybinding");
            assert!(simulation.focus("New keybinding").is_err());
            let document = profile.keybinding_config(&|command| command == id).unwrap();
            assert!(
                document.custom_rules().any(|rule| {
                    rule.command == id
                        && rule.shortcut.input() == "mod+f9"
                        && rule
                            .when
                            .as_ref()
                            .map(butler::keybindings::When::input_expression)
                            .as_deref()
                            == Some("isDesktop")
                }),
                "saved synthetic fixture: {}",
                fs::read_to_string(profile.keybinding_config_path()).unwrap()
            );

            simulation.type_into("Search keybindings", "f9").unwrap();
            until("Custom");
            simulation.click("Back to workspace").unwrap();
            simulation.key_down(Code::ControlLeft).unwrap();
            simulation
                .press_key(KeyboardKey::Named(NamedKey::F9), Code::F9)
                .unwrap();
            simulation.key_up(Code::ControlLeft).unwrap();
            assert!(!profile.sidebar_open().unwrap());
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
        panic!("connected add keybinding fixture did not finish");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owned_desktop_row_actions_unassign_and_reset_the_exact_default_binding() {
        use butler::profile::Profile;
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
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-row-actions-{}", uuid::Uuid::new_v4())),
        );
        let profile = Profile::new(&temp.0);
        profile.complete_onboarding().unwrap();
        let mut app =
            crate::application(Some(temp.0.clone()), Some(temp.0.clone()), "Fixture".into())
                .unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            let until = |name: &str| {
                assert!(
                    (0..120).any(|_| {
                        if simulation.focus(name).is_ok() {
                            true
                        } else {
                            thread::sleep(Duration::from_millis(8));
                            false
                        }
                    }),
                    "could not focus {name}"
                );
            };
            until("Settings");
            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation
                .type_into("Search keybindings", "sidebar.toggle")
                .unwrap();
            let row_menu = "Actions for Sidebar: Toggle";
            until(row_menu);
            simulation.click(row_menu).unwrap();
            simulation.click("Unassign").unwrap();
            until("Edit shortcut for Sidebar: Toggle: Unassigned");
            let config = fs::read_to_string(profile.keybinding_config_path()).unwrap();
            assert!(config.contains(r#""when": "false""#));
            simulation.click(row_menu).unwrap();
            assert!(simulation.click("Remove").is_err());
            simulation.click("Reset to default").unwrap();
            until("Sidebar: Toggle");
            assert!((0..120).any(|_| {
                if simulation
                    .focus("Edit shortcut for Sidebar: Toggle: Unassigned")
                    .is_err()
                {
                    true
                } else {
                    thread::sleep(Duration::from_millis(8));
                    false
                }
            }));
            // The row can change on screen a moment before the file does.
            assert!((0..120).any(|_| {
                thread::sleep(Duration::from_millis(8));
                let config = fs::read_to_string(profile.keybinding_config_path()).unwrap();
                !config.contains(r#""when": "false""#)
            }));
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
        panic!("owned desktop shortcut row fixture did not finish");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owned_desktop_edits_cancels_and_removes_an_existing_keybinding() {
        use butler::profile::Profile;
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
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-inline-keybinding-{}", uuid::Uuid::new_v4())),
        );
        let profile = Profile::new(&temp.0);
        profile.complete_onboarding().unwrap();
        let mut app =
            crate::application(Some(temp.0.clone()), Some(temp.0.clone()), "Fixture".into())
                .unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            let until = |name: &str| {
                assert!(
                    (0..120).any(|_| {
                        if simulation.focus(name).is_ok() {
                            true
                        } else {
                            thread::sleep(Duration::from_millis(8));
                            false
                        }
                    }),
                    "could not focus {name}"
                );
            };
            until("Settings");
            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation
                .type_into("Search keybindings", "sidebar.toggle")
                .unwrap();
            let pill = "Edit shortcut for Sidebar: Toggle: Ctrl+B";
            let input = "Keybinding for Sidebar: Toggle";
            until(pill);
            simulation.click(pill).unwrap();
            simulation.press(Code::Escape).unwrap();
            assert!(!profile.keybinding_config_path().exists());
            assert!(simulation.focus(input).is_err());
            // Activation without selecting or focusing the pill again proves
            // that the native Escape path restored its original focus.
            simulation.press(Code::Enter).unwrap();
            until(input);
            let chord = |key, code| {
                simulation.key_down(Code::ControlLeft).unwrap();
                simulation.press_key(key, code).unwrap();
                simulation.key_up(Code::ControlLeft).unwrap();
            };
            chord(KeyboardKey::Named(NamedKey::F10), Code::F10);
            let condition = "Edit when clause for Sidebar: Toggle";
            simulation.click(condition).unwrap();
            simulation
                .type_into("When expression", "isDesktop")
                .unwrap();
            simulation.click(condition).unwrap();
            until("Save");
            simulation.click("Save").unwrap();
            until("Edit shortcut for Sidebar: Toggle: Ctrl+F10");
            let config = fs::read_to_string(profile.keybinding_config_path()).unwrap();
            assert!(config.contains("mod+f10"));
            assert!(config.contains(r#""when": "isDesktop""#));
            simulation.click("Back to workspace").unwrap();
            chord(KeyboardKey::Named(NamedKey::F10), Code::F10);
            assert!(!profile.sidebar_open().unwrap());
            chord(KeyboardKey::Named(NamedKey::F10), Code::F10);
            assert!(profile.sidebar_open().unwrap());
            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation
                .type_into("Search keybindings", "sidebar.toggle")
                .unwrap();
            let menu = "Actions for Sidebar: Toggle";
            until(menu);
            simulation.click(menu).unwrap();
            // Keyboard-based action selects the last of Reset and Remove.
            simulation.press(Code::End).unwrap();
            simulation.press(Code::Enter).unwrap();
            until(pill);
            let config = fs::read_to_string(profile.keybinding_config_path()).unwrap();
            assert!(!config.contains("mod+f10"));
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
        panic!("inline shortcut fixture did not finish");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owned_desktop_when_visual_builder_writes_negate_group_and_operator() {
        use butler::profile::Profile;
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
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-visual-conditions-{}", uuid::Uuid::new_v4())),
        );
        let profile = Profile::new(&temp.0);
        profile.complete_onboarding().unwrap();
        let mut app =
            crate::application(Some(temp.0.clone()), Some(temp.0.clone()), "Fixture".into())
                .unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            let until = |name: &str| {
                assert!(
                    (0..120).any(|_| {
                        if simulation.focus(name).is_ok() {
                            true
                        } else {
                            thread::sleep(Duration::from_millis(8));
                            false
                        }
                    }),
                    "could not focus {name}"
                );
            };
            until("Settings");
            simulation.click("Settings").unwrap();
            simulation.click("Keybindings").unwrap();
            simulation
                .type_into("Search keybindings", "sidebar.toggle")
                .unwrap();
            let condition = "Edit when clause for Sidebar: Toggle";
            simulation.click(condition).unwrap();
            simulation
                .type_into("When expression", "isDesktop")
                .unwrap();
            simulation.click("Not").unwrap();
            simulation.click("Group").unwrap();
            simulation.click("Boolean operator: and").unwrap();
            simulation.click("or").unwrap();
            simulation.click("Condition variable: isDesktop").unwrap();
            simulation.click("previewOpen").unwrap();
            simulation.click(condition).unwrap();
            simulation.click("Save").unwrap();
            let snapshot = (0..120)
                .find_map(|_| {
                    let result = fs::read_to_string(profile.keybinding_config_path()).ok();
                    if result.is_none() {
                        thread::sleep(Duration::from_millis(8));
                    }
                    result
                })
                .expect("visual condition did not persist");
            assert!(
                snapshot.contains(r#""when": "(!previewOpen || terminalFocus) || !terminalFocus""#),
                "{snapshot}"
            );
            until("Custom");
            simulation.click(condition).unwrap();
            simulation.click("Clear all conditions").unwrap();
            simulation.click(condition).unwrap();
            simulation.click("Save").unwrap();
            assert!(
                (0..120).any(|_| {
                    let cleared = fs::read_to_string(profile.keybinding_config_path())
                        .is_ok_and(|snapshot| !snapshot.contains("previewOpen"));
                    if !cleared {
                        thread::sleep(Duration::from_millis(8));
                    }
                    cleared
                }),
                "clear all conditions did not persist"
            );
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
        panic!("visual condition fixture did not finish");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn open_json_needs_editor_permission_not_settings_write_and_surfaces_failure() {
        use butler::{keybinding_rows::EnvironmentAccess, profile::Profile};
        use std::{
            fs,
            path::PathBuf,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            thread,
            time::{Duration, Instant},
        };
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-open-keybindings-{}", uuid::Uuid::new_v4())),
        );
        let profile = Profile::new(&temp.0);
        profile.complete_onboarding().unwrap();
        let mut settings = Keybindings::new(crate::local_keybindings::LocalKeybindings::new(Some(
            &profile,
        )));
        let calls = Arc::new(AtomicUsize::new(0));
        let launched = calls.clone();
        let intended = profile.clone();
        settings.open_config = settings.open_config.with_open(Arc::new(move |profile| {
            assert_eq!(*profile, intended);
            launched.fetch_add(1, Ordering::SeqCst);
            let (_, path) = profile
                .prepare_keybinding_editor_target()
                .map_err(|error| error.to_string())?;
            assert_eq!(path.file_name().unwrap(), "keybindings.json");
            Err("fixture editor could not launch".into())
        }));
        let grant = EnvironmentAccess {
            keybindings_write: false,
            editor_operate: true,
            keybindings_path_known: true,
        };
        let allowed = Scope {
            primary: Some("test".into()),
            targets: vec![editor::Target {
                id: "test".into(),
                profile: profile.clone(),
                grant,
            }],
        };
        let mut revoked = allowed.clone();
        revoked.targets[0].grant.editor_operate = false;
        settings.scope.set(Some(Rc::new(allowed)));
        let revoked = Rc::new(revoked);
        let mut app = Application::new(move |cx| {
            settings.poll(cx);
            let gate = settings.scope.clone();
            let revoked = revoked.clone();
            Directionality::new(
                TextDirection::Ltr,
                Column::new([
                    Widget::from(Button::new("Revoke fixture editor permission").on_click(
                        move || {
                            gate.set(Some(revoked.clone()));
                        },
                    )),
                    Expanded::new(SingleChildScrollView::new(settings.view(false))).into(),
                ]),
            )
            .into()
        })
        .unwrap();
        let simulation = app.simulation();
        let window = app.primary_window();
        let worker = thread::spawn(move || {
            let until = |name: &str| {
                assert!(
                    (0..120).any(|_| {
                        if simulation.focus(name).is_ok() {
                            true
                        } else {
                            thread::sleep(Duration::from_millis(8));
                            false
                        }
                    }),
                    "could not focus {name}"
                );
            };
            until("This connection can view keybindings but cannot change them.");
            assert!(!profile.keybinding_config_path().exists());
            assert!(simulation.click("Add keybinding").is_err());
            simulation.click("Open keybindings.json").unwrap();
            until("Unable to open keybindings file: fixture editor could not launch");
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            let entries: Vec<butler::keybinding_config::Entry> =
                serde_json::from_slice(&fs::read(profile.keybinding_config_path()).unwrap())
                    .unwrap();
            assert_eq!(entries.len(), defaults().len());
            simulation
                .click("Revoke fixture editor permission")
                .unwrap();
            assert!(simulation.click("Open keybindings.json").is_err());
            assert_eq!(calls.load(Ordering::SeqCst), 1);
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
        panic!("Open JSON fixture did not finish");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn workspace_keybindings_show_and_search_the_owned_desktop_catalog() {
        workspace_catalog_fixture(false);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn workspace_keybindings_show_loaded_custom_rows_in_owned_desktop_settings() {
        workspace_catalog_fixture(true);
    }

    #[cfg(target_os = "linux")]
    fn workspace_catalog_fixture(saved_override: bool) {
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
        let temp = Temp(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-keybindings-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(&temp.0).unwrap();
        let profile = temp.0.join("profile");
        butler::profile::Profile::new(&profile)
            .complete_onboarding()
            .unwrap();
        if saved_override {
            fs::write(
                profile.join("keybindings.json"),
                r#"[
                    {"command":"sidebar.toggle","key":"mod+f9","when":"isDesktop"},
                    {"command":"rightPanel.toggleMaximized","key":"mod+f12"}
                ]"#,
            )
            .unwrap();
        }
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
            if !saved_override {
                let project_scope = "Project scope: All projects";
                let environment_scope = "Environment scope: All environments";
                simulation.focus(project_scope).unwrap();
                simulation.focus(environment_scope).unwrap();
                simulation.click(project_scope).unwrap();
                assert!((0..100).any(|_| {
                    if simulation.focus("Keybindings workspace").is_ok() {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(8));
                        false
                    }
                }));
                simulation.click("Keybindings workspace").unwrap();
                simulation
                    .focus("Project scope: Keybindings workspace")
                    .unwrap();
                simulation.click(environment_scope).unwrap();
                simulation.press(Code::End).unwrap();
                simulation.press(Code::Enter).unwrap();
                simulation.focus("Environment scope: Fixture").unwrap();
                assert!(
                    simulation
                        .focus("No keybindings match your search.")
                        .is_err()
                );
            }
            simulation.focus("Search keybindings").unwrap();
            simulation.click("Add keybinding").unwrap();
            simulation.focus("New keybinding").unwrap();
            simulation.click("Cancel new keybinding").unwrap();
            simulation.focus("Open keybindings.json").unwrap();
            if saved_override {
                simulation.type_into("Search keybindings", "f9").unwrap();
                simulation.focus("Sidebar: Toggle").unwrap();
                simulation.focus("Custom").unwrap();
                simulation
                    .focus("Edit shortcut for Sidebar: Toggle: Ctrl+F9")
                    .unwrap();
                assert!(simulation.focus("Command Palette: Toggle").is_err());
                simulation.focus("Search keybindings").unwrap();
                simulation.press(Code::Escape).unwrap();
                simulation.type_into("Search keybindings", "f12").unwrap();
                simulation.focus("Right Panel: Toggle Maximized").unwrap();
                simulation
                    .focus("Edit shortcut for Right Panel: Toggle Maximized: Ctrl+F12")
                    .unwrap();
                return;
            }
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
            simulation
                .focus("Project scope: Keybindings workspace")
                .unwrap();
            simulation.focus("Environment scope: Fixture").unwrap();
            simulation.focus("Command Palette: Toggle").unwrap();

            simulation.click("Back to workspace").unwrap();
            simulation.key_down(Code::ControlLeft).unwrap();
            simulation
                .press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                .unwrap();
            simulation.key_up(Code::ControlLeft).unwrap();
            simulation.type_text("hotkeys").unwrap();
            simulation.focus("Open setting: Keybindings").unwrap();
            simulation.press(Code::Enter).unwrap();
            simulation.focus("Search keybindings").unwrap();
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
