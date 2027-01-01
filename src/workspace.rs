//! Draft immediately after "Start without a project" on a profile with no provider.
//! Reference: T3 Code v0.1.11 desktop, native fixture 45329928604.

use crate::agent_chat::Activity;
use crate::agent_composer::Pane;
use crate::message_jump::{Jump, Message};
use crate::message_search::{MessageHit, MessageSource, Results};
use crate::settings_icons::icon;
use crate::sidebar_search::{self, Search};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use crate::{thread_list, thread_rows};
use butler::threads::Conversation;
use incular::prelude::*;
use std::{cell::RefCell, rc::Rc};

use crate::empty_workspace::{
    icon_label, ink_color, label, muted_color, page_color, rule_color, sidebar, sidebar_control,
    space, white_color,
};

pub const SIDEBAR_AND_RULE_WIDTH: f32 = 256.0;
pub const HEADER_HEIGHT: f32 = 40.0;

/// A header button that shows or hides a panel of the open thread.
pub struct PanelToggle {
    pub label: &'static str,
    pub glyph: &'static str,
    pub open: bool,
    pub run: Rc<dyn Fn()>,
}

impl PanelToggle {
    fn view(&self) -> Widget {
        let run = self.run.clone();
        Widget::from(
            Button::with_child(
                self.label,
                icon(self.glyph, 16.0, crate::theme::rgba(24, 24, 27, 204)),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if self.open {
                        crate::theme::rgba(244, 244, 245, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || run()),
        )
        .semantics(
            incular::widgets::internal::ExplicitSemantics::new(SemanticRole::Button)
                .label(self.label)
                .state(SemanticState {
                    toggled: Some(self.open),
                    ..SemanticState::default()
                }),
        )
    }
}

pub fn draft(
    sidebar_open: bool,
    project: Option<String>,
    project_icon: Option<incular::image::ImageHandle>,
    history: Rc<[thread_list::Row]>,
    shelves: thread_rows::Shown,
    messages: Results,
    selected: Option<Conversation>,
    jump: Option<Jump>,
    jump_state: Signal<Option<Jump>>,
    find_input: TextEditingController,
    title_editor: crate::thread_title::Editor,
    details: Option<crate::thread_details::LocalDetails>,
    panel_toggles: Vec<PanelToggle>,
    file_panel: Option<Widget>,
    terminal_drawer: Option<Widget>,
    right_maximized: bool,
    saved_input: Option<crate::composer_drafts::Editor>,
    pane: Pane,
    rename: impl Fn(uuid::Uuid, &str) + 'static,
    open_find: impl Fn() + 'static,
    history_error: Option<String>,
    search: Search,
    archive_notice: Option<Widget>,
    add_project: Option<impl Fn() + Clone + 'static>,
    open_thread: impl Fn(uuid::Uuid, Option<(MessageHit, String)>) + Clone + 'static,
    new_thread: impl Fn() + Clone + 'static,
    start_here: impl Fn() + 'static,
    open_settings: impl Fn() + Clone + 'static,
    choose_agent: impl Fn() + Clone + 'static,
    visits: crate::empty_workspace::Visits,
    page: Option<Widget>,
    #[cfg(test)] offline: Option<OfflineDraft>,
) -> Widget {
    let title = project.clone().unwrap_or_else(|| "No project".into());
    let project_title = title.clone();
    let has_project = project.is_some();
    let header_icon = project_icon.clone();
    let start_here = Rc::new(start_here);
    let selected = selected.map(Rc::new);
    let rename = Rc::new(rename);
    let header_rename = rename.clone();
    let saved_title = selected.as_ref().map(|turn| {
        history
            .iter()
            .find(|row| row.id() == turn.id)
            .map(|row| row.title().to_owned())
            .unwrap_or_else(|| {
                turn.prompt
                    .trim()
                    .lines()
                    .next()
                    .unwrap_or("New thread")
                    .chars()
                    .take(72)
                    .collect()
            })
    });
    let active_header =
        if let Some((turn, saved_title)) = selected.as_ref().zip(saved_title.as_ref()) {
            title_editor.view(
                turn.id,
                saved_title,
                move |id, title| header_rename(id, title),
                open_find,
            )
        } else {
            breadcrumb_text("New thread", ink_color())
        };
    let details_header = details.clone();
    let find_open = jump.is_some();
    let rendered_query = search.query();
    let sidebar_settings = open_settings.clone();
    let agents = pane.chat.clone();
    let selected_id = selected.as_ref().map(|turn| turn.id);
    let sidebar = Widget::stateful_builder(search.revision(), move |_| {
        let active = search.active();
        let mut rows = if active {
            sidebar_search::matching_threads(&history, thread_list::Row::title, &search.query())
        } else {
            Vec::new()
        }
        .into_iter()
        .map(|row| (row, None))
        .collect::<Vec<_>>();
        let lookup = if rendered_query == search.query() {
            &messages
        } else {
            &Results::Idle
        };
        let mut ids = rows.iter().map(|(row, _)| row.id()).collect::<Vec<_>>();
        if active && let Results::Ready(hits) = lookup {
            for hit in hits {
                if !ids.contains(&hit.thread_id)
                    && let Some(row) = history.iter().find(|row| row.id() == hit.thread_id)
                {
                    ids.push(row.id());
                    rows.push((row, Some(hit)));
                }
            }
        }
        let highlighted = if active {
            search.highlighted(&ids)
        } else {
            None
        };
        let message_rows = rows
            .iter()
            .filter_map(|(row, hit)| hit.map(|hit| (row.id(), hit.clone())))
            .collect::<std::collections::HashMap<_, _>>();
        let body = if active {
            search_results(
                rows,
                lookup,
                highlighted,
                &search,
                &open_thread,
                history_error.as_deref(),
            )
        } else {
            let list = shelves.list(
                &history,
                |id| agents.activity(id),
                |thread, content, height| {
                    let id = thread.id();
                    let commit = rename.clone();
                    if let Some(input) =
                        title_editor.sidebar_editor(id, move |id, title| commit(id, title))
                    {
                        return input;
                    }
                    let open_thread = open_thread.clone();
                    let status = agents.activity(id).map(|it| activity_style(it).0);
                    let current = selected_id == Some(id);
                    let button = Widget::from(
                        Button::with_child(format!("Open thread: {}", thread.title()), content)
                            .style(row_style(height, current))
                            .on_click(move || open_thread(id, None)),
                    );
                    let button = match status {
                        Some(status) => button.accessibility_description(status),
                        None => button,
                    };
                    title_editor.sidebar_action(id, thread.title(), button)
                },
            );
            match &history_error {
                Some(error) => Column::new([
                    Widget::from(
                        Container::new()
                            .padding(EdgeInsets::symmetric(18.0, 4.0))
                            .child(crate::git_commit_dialog::paragraph(error, 12.0, false)),
                    ),
                    Expanded::new(list).into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into(),
                None => list,
            }
        };
        let choose_thread = open_thread.clone();
        let search_title_editor = title_editor.clone();
        let query = search.query();
        let area = search.area.clone();
        let mut controls = vec![shelves.filter_control(&history)];
        controls.extend(
            add_project
                .clone()
                .map(|add| sidebar_control("Add project", "folder-plus", add)),
        );
        controls.push(sidebar_control(
            "New thread",
            "square-pen",
            new_thread.clone(),
        ));
        let bar = sidebar(
            controls,
            Some(sidebar_search::field(
                search.clone(),
                ids,
                move || search_title_editor.clear_sidebar(),
                move |id| {
                    choose_thread(
                        id,
                        message_rows
                            .get(&id)
                            .cloned()
                            .map(|hit| (hit, query.clone())),
                    );
                },
            )),
            body,
            sidebar_settings.clone(),
            archive_notice.clone(),
            Some(&visits),
        );
        Focus::new(bar).node(area).include_semantics(false).into()
    });
    let header = Container::new()
        .height(HEADER_HEIGHT)
        .padding(EdgeInsets::from_ltrb(
            if sidebar_open { 20.0 } else { 52.0 },
            0.0,
            12.0,
            0.0,
        ))
        .alignment(Alignment::CENTER_LEFT)
        .child(LayoutBuilder::new(move |_, constraints| {
            // Leave room for both gaps, a 40px title, and the optional toggle.
            let reserved = 72.0
                + if details_header.is_some() { 40.0 } else { 0.0 }
                + 32.0 * panel_toggles.len() as f32;
            let maximum = (constraints.max_width() - reserved).max(0.0);
            let width = (20.0 + word_advance(&project_title)).min(maximum);
            let action = start_here.clone();
            let mut parts = vec![
                workspace_project(
                    &project_title,
                    header_icon.as_ref(),
                    has_project,
                    width,
                    move || action(),
                ),
                breadcrumb_text("/", muted_color()),
                Expanded::new(active_header.clone()).into(),
            ];
            let mut toggles = Vec::new();
            toggles.extend(details_header.as_ref().map(|detail| detail.toggle_button()));
            toggles.extend(panel_toggles.iter().map(PanelToggle::view));
            if !toggles.is_empty() {
                parts.push(
                    Row::new(toggles)
                        .spacing(4.0)
                        .main_axis_size(MainAxisSize::Min)
                        .into(),
                );
            }
            Row::new(parts)
                .spacing(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into()
        }));
    let header = match &details {
        Some(detail) => detail.header(header.into(), find_open),
        None => header.into(),
    };
    let measure_composer = terminal_drawer.is_some();
    let chat: Widget = Container::new()
        .color(page_color())
        .child(
            Column::new(
                vec![
                    header,
                    Expanded::new(LayoutBuilder::new(move |_, constraints| {
                        let width = constraints.max_width();
                        let height = constraints.max_height();
                        let margin = if width >= 720.0 { 48.0 } else { 16.0 };
                        let limit = pane.menus.preferences.get().chat_width.limit();
                        let composer_width = (width - 2.0 * margin).clamp(1.0, limit);
                        let details_layout = details
                            .as_ref()
                            .filter(|detail| {
                                detail.presentation.mode != crate::thread_details::Mode::Popover
                            })
                            .and_then(|detail| {
                                crate::thread_details::inline_layout(
                                    width, height, margin, find_open,
                                )
                                .map(|placement| (detail, placement))
                            });
                        let (left, lane_width) = if let Some((detail, placement)) = details_layout {
                            let right = if detail.inline_open {
                                placement.lane_right
                            } else {
                                width - margin
                            };
                            let lane_width = (right - margin).clamp(1.0, limit);
                            let left = ((width - lane_width) / 2.0)
                                .min(right - lane_width)
                                .max(margin);
                            (left, lane_width)
                        } else {
                            ((width - composer_width) / 2.0, composer_width)
                        };
                        if let Some(turn) = selected.as_ref() {
                            let composer_width = lane_width;
                            let find_width = (width - 24.0).clamp(1.0, 280.0);
                            let top = if jump.is_some()
                                && left + composer_width > width - 12.0 - find_width
                            {
                                52.0_f32.min(height)
                            } else {
                                0.0
                            };
                            // Fix the lane's actual width rather than nesting a
                            // width request inside the tight full-pane Stack child.
                            let body = transcript(
                                turn,
                                jump.as_ref(),
                                composer_width,
                                &pane,
                                #[cfg(test)]
                                offline.clone(),
                            );
                            let body = if let Some(detail) = &details {
                                detail.visibility.content(body)
                            } else {
                                body
                            };
                            let dock = saved_input.as_ref().zip(saved_title.as_ref());
                            #[cfg(test)]
                            let dock = dock.filter(|_| offline.is_none());
                            let body = if let Some((input, title)) = dock {
                                let input = input.clone();
                                let geometry = input.geometry.clone();
                                let composer = crate::saved_composer::view(
                                    title,
                                    input.controller.clone(),
                                    Some(input.focus.clone()),
                                    pane.controls.clone(),
                                    move |text| input.changed(text),
                                );
                                let composer = if measure_composer {
                                    geometry.observe(composer)
                                } else {
                                    composer
                                };
                                let mut parts = vec![Expanded::new(body).into()];
                                if let Some(error) = &pane.error {
                                    parts.push(send_error(error));
                                }
                                // Only a server's thread says where it runs.
                                parts.extend(pane.strip.clone());
                                parts
                                    .extend([composer, space(crate::saved_composer::BOTTOM_INSET)]);
                                Column::new(parts)
                                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                                    .into()
                            } else {
                                body
                            };
                            let mut layers = vec![
                                Positioned::new(body)
                                    .left(left)
                                    .top(top)
                                    .bottom(0.0)
                                    .width(composer_width),
                            ];
                            if let Some((detail, placement)) =
                                details_layout.filter(|(detail, _)| detail.inline_open)
                            {
                                layers.push(
                                    Positioned::new(detail.card())
                                        .top(placement.top)
                                        .right(placement.right)
                                        .width(placement.width),
                                );
                            }
                            if let Some(jump) = &jump {
                                let bar = find_bar(
                                    turn,
                                    jump,
                                    jump_state.clone(),
                                    find_input.clone(),
                                    find_width,
                                );
                                let bar = match &details {
                                    Some(detail) => detail.popover_region(bar),
                                    None => bar,
                                };
                                layers.push(Positioned::new(bar).top(12.0).right(12.0));
                            }
                            return Stack::new(layers).into();
                        }
                        let top = (height * 0.28).max(28.0);
                        let draft = Column::new(vec![
                            space(top),
                            composer(
                                &title,
                                choose_agent.clone(),
                                &pane,
                                #[cfg(test)]
                                offline.clone(),
                            ),
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Stretch);
                        let mut layers = vec![Widget::from(
                            Positioned::new(draft)
                                .left(left)
                                .top(0.0)
                                .bottom(0.0)
                                .width(lane_width),
                        )];
                        if let Some((detail, placement)) =
                            details_layout.filter(|(detail, _)| detail.inline_open)
                        {
                            layers.push(
                                Positioned::new(detail.card())
                                    .top(placement.top)
                                    .right(placement.right)
                                    .width(placement.width)
                                    .into(),
                            );
                        }
                        Stack::new(layers).into()
                    }))
                    .into(),
                ]
                .into_iter()
                .chain(terminal_drawer)
                .collect::<Vec<_>>(),
            )
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into();
    // Another page takes the place of the thread and its panel.
    let (chat, file_panel) = match page {
        Some(page) => (
            Container::new().color(page_color()).child(page).into(),
            None,
        ),
        None => (chat, file_panel),
    };
    let right_maximized = right_maximized && file_panel.is_some();
    let chat = incular::widgets::Offstage::new(
        incular::widgets::ExcludeFocus::new(chat).excluding(right_maximized),
    )
    .offstage(right_maximized);
    let mut panes = vec![
        if sidebar_open {
            sidebar
        } else {
            SizedBox::new().width(0.0).into()
        },
        Container::new()
            .width(if sidebar_open { 1.0 } else { 0.0 })
            .color(rule_color())
            .into(),
        if right_maximized {
            SizedBox::new().width(0.0).child(chat).into()
        } else {
            Expanded::new(SizedBox::new().child(chat)).into()
        },
    ];
    if let Some(panel) = file_panel {
        panes.push(Container::new().width(1.0).color(rule_color()).into());
        panes.push(panel);
    }
    let workspace = Row::new(panes).cross_axis_alignment(CrossAxisAlignment::Stretch);
    incular::widgets::TapRegionSurface::new(workspace).into()
}

fn breadcrumb_style(color: Color) -> TextStyle {
    crate::typography::interface()
        .font_size(14.0)
        .font_weight(FontWeight::W500)
        .color(color)
}

fn breadcrumb_text(text: &str, color: Color) -> Widget {
    Text::new(text)
        .style(breadcrumb_style(color))
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

thread_local! {
    static CRUMB_TEXT: RefCell<incular::text::TextEngine> = RefCell::new(incular::text::TextEngine::new());
}

fn word_advance(text: &str) -> f32 {
    CRUMB_TEXT.with_borrow_mut(|engine| {
        engine
            .layout(
                text,
                &breadcrumb_style(muted_color()),
                None,
                TextAlign::Start,
            )
            .lines
            .first()
            .map_or(0.0, |line| line.width.ceil())
    })
}

fn workspace_project(
    title: &str,
    project_icon: Option<&incular::image::ImageHandle>,
    has_project: bool,
    width: f32,
    start_here: impl Fn() + 'static,
) -> Widget {
    let mark = if has_project {
        crate::project_icon_view::project_mark(title, project_icon, 14.0)
    } else {
        icon("message-square-dashed", 14.0, muted_color())
    };
    let contents = Row::new(vec![
        mark,
        Expanded::new(breadcrumb_text(title, muted_color())).into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .spacing(6.0);
    let contents = SizedBox::new().width(width).child(contents);
    incular::widgets::internal::ActionSurface::with_child(contents)
        .label(format!("New thread in {title}"))
        .size(Size::new(width, 28.0))
        .mouse_cursor(incular::widgets::MouseCursor::Click)
        .on_press(start_here)
        .into()
}

fn composer(
    title: &str,
    open_settings: impl Fn() + 'static,
    pane: &Pane,
    #[cfg(test)] offline: Option<OfflineDraft>,
) -> Widget {
    #[cfg(test)]
    if let Some(offline) = offline {
        return offline_composer(title, offline);
    }
    if let Some(controls) = &pane.controls {
        let menus = pane.menus.clone();
        let mut parts = vec![
            centered("What should we work on?", 30.0, FontWeight::W400),
            space(10.0),
            centered(title, 14.0, FontWeight::W500),
            space(20.0),
        ];
        if let Some(error) = &pane.error {
            parts.push(send_error(error));
        }
        parts.push(crate::saved_composer::view(
            "New thread",
            menus.draft.clone(),
            Some(menus.draft_focus.clone()),
            Some(controls.clone()),
            |_| {},
        ));
        // Permissions stay beside the branch until the thread starts.
        let access = crate::agent_composer::access_picker(&pane.chat, &menus, &pane.view.options);
        parts.push(
            Container::new()
                .padding(EdgeInsets::symmetric(8.0, 6.0))
                .child(
                    Row::new([
                        Widget::from(Expanded::new(
                            pane.strip
                                .clone()
                                .unwrap_or_else(|| SizedBox::shrink().into()),
                        )),
                        access,
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Start),
                )
                .into(),
        );
        return Column::new(parts)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into();
    }
    Column::new(vec![
        centered("What should we work on?", 32.0, FontWeight::W400),
        space(10.0),
        centered(title, 14.0, FontWeight::W500),
        space(20.0),
        Container::new()
            .height(112.0)
            .padding(EdgeInsets::all(16.0))
            .decoration(
                BoxDecoration::new()
                    .color(white_color())
                    .border_radius(BorderRadius::all(Radius::circular(18.0))),
            )
            .child(
                Column::new(vec![
                    label(
                        "Enable a provider in Settings to send a message",
                        14.0,
                        FontWeight::W400,
                        muted_color(),
                    ),
                    Spacer::new().into(),
                    Row::new(vec![
                        icon("paperclip", 16.0, muted_color()),
                        Spacer::new().into(),
                        crate::provider_settings::action("Open provider settings", open_settings),
                        icon("mic", 16.0, muted_color()),
                        SizedBox::new().width(10.0).into(),
                        crate::settings_icons::compose_send(muted_color()),
                    ])
                    .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Start),
            )
            .into(),
        space(10.0),
        // A server can have an agent when this computer has none.
        Row::new([
            Widget::from(Expanded::new(
                pane.strip
                    .clone()
                    .unwrap_or_else(|| SizedBox::shrink().into()),
            )),
            icon_label("shield-off", 14.0, "Full access", 12.0, muted_color()),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn send_error(message: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::only(4.0, 0.0, 4.0, 8.0))
        .child(
            Text::new(message).style(
                crate::typography::interface()
                    .font_size(13.0)
                    .color(crate::ui::destructive_color()),
            ),
        )
        .into()
}

fn row_style(height: f32, current: bool) -> ButtonStyle {
    let style = ButtonStyle::new()
        .variant(ButtonVariant::Ghost)
        .height(height)
        .border_radius(8.0)
        .padding(EdgeInsets::symmetric(10.0, 0.0))
        .alignment(Alignment::CENTER_LEFT);
    if current {
        style.background(white_color()).border_color(rule_color())
    } else {
        style.background(Color::TRANSPARENT)
    }
}

/// Titles that match, then threads whose messages do.
fn search_results(
    rows: Vec<(&thread_list::Row, Option<&MessageHit>)>,
    lookup: &Results,
    highlighted: Option<uuid::Uuid>,
    search: &Search,
    open: &(impl Fn(uuid::Uuid, Option<(MessageHit, String)>) + Clone + 'static),
    error: Option<&str>,
) -> Widget {
    let line = |words: String, size: f32, color: Color| {
        Widget::from(
            Text::new(words)
                .style(crate::typography::interface().font_size(size).color(color))
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis),
        )
    };
    let mut list = rows
        .into_iter()
        .map(|(row, hit)| {
            let id = row.id();
            let title = Row::new([
                Widget::from(Expanded::new(line(
                    row.title().to_owned(),
                    14.0,
                    ink_color(),
                ))),
                line(row.project.clone(), 12.0, muted_color()),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center);
            let content = match hit {
                Some(hit) => {
                    let speaker = match hit.source {
                        MessageSource::User => "You",
                        MessageSource::Assistant => "Agent",
                    };
                    Column::new([
                        Widget::from(title),
                        line(format!("{speaker}: {}", hit.snippet), 12.0, muted_color()),
                    ])
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into()
                }
                None => title.into(),
            };
            let seed = hit.cloned().map(|hit| (hit, search.query()));
            let (open, clear, hover) = (open.clone(), search.clone(), search.clone());
            let button = Button::with_child(format!("Open thread: {}", row.title()), content)
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .height(if hit.is_some() { 48.0 } else { 36.0 })
                        .border_radius(8.0)
                        .background(if highlighted == Some(id) {
                            crate::theme::rgba(236, 236, 239, 255)
                        } else {
                            Color::TRANSPARENT
                        })
                        .padding(EdgeInsets::symmetric(10.0, 0.0))
                        .alignment(Alignment::CENTER_LEFT),
                )
                .on_click(move || {
                    clear.reset();
                    open(id, seed.clone());
                });
            incular::widgets::MouseRegion::new(button)
                .opaque(false)
                .on_enter(move |_| hover.highlight(id))
                .into()
        })
        .collect::<Vec<Widget>>();
    if list.is_empty() {
        list.push(
            Container::new()
                .padding(EdgeInsets::symmetric(8.0, 24.0))
                .alignment(Alignment::CENTER)
                .child(label(
                    match lookup {
                        Results::Pending => "Searching thread messages…",
                        Results::Failed => "Couldn't search thread messages",
                        _ => "No threads found",
                    },
                    12.0,
                    FontWeight::W400,
                    muted_color(),
                ))
                .into(),
        );
    }
    list.extend(error.map(|error| crate::git_commit_dialog::paragraph(error, 12.0, false)));
    SingleChildScrollView::new(
        Container::new()
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .child(
                Column::new(list)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            ),
    )
    .into()
}

fn activity_style(activity: Activity) -> (&'static str, Color, Color) {
    match activity {
        Activity::PendingApproval => (
            "Pending Approval",
            crate::theme::rgba(225, 113, 0, 255),
            crate::theme::rgba(254, 154, 0, 255),
        ),
        Activity::AwaitingInput => (
            "Awaiting Input",
            crate::theme::rgba(79, 57, 246, 255),
            crate::theme::rgba(97, 95, 255, 255),
        ),
        Activity::Working => (
            "Working",
            crate::theme::rgba(0, 132, 209, 255),
            crate::theme::rgba(0, 166, 244, 255),
        ),
        Activity::Completed => (
            "Completed",
            crate::theme::rgba(0, 153, 102, 255),
            crate::theme::rgba(0, 188, 125, 255),
        ),
        Activity::Failed => (
            "Failed",
            crate::theme::rgba(231, 0, 11, 255),
            crate::theme::rgba(251, 44, 54, 255),
        ),
    }
}

fn centered(text: &str, size: f32, weight: FontWeight) -> Widget {
    Container::new()
        .alignment(Alignment::CENTER)
        .child(label(text, size, weight, ink_color()))
        .into()
}

#[cfg(test)]
#[derive(Clone)]
pub struct OfflineDraft {
    pub input: TextEditingController,
    pub error: Option<String>,
    pub send: std::rc::Rc<dyn Fn(String)>,
}

#[cfg(test)]
fn offline_composer(title: &str, draft: OfflineDraft) -> Widget {
    let mut rows = vec![
        centered("What should we work on?", 32.0, FontWeight::W400),
        centered(title, 14.0, FontWeight::W500),
        space(20.0),
    ];
    let control = draft.input.clone();
    rows.extend([
        EditableText::new(draft.input)
            .center_single_line_vertically(true)
            .placeholder("Ask anything")
            .style(
                crate::typography::interface()
                    .font_size(14.0)
                    .color(ink_color()),
            )
            .into(),
        crate::provider_settings::action("Send", move || (draft.send)(control.text())),
    ]);
    if let Some(error) = draft.error {
        rows.push(label(&error, 14.0, FontWeight::W400, muted_color()));
    }
    Column::new(rows)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn transcript(
    turn: &Conversation,
    jump: Option<&Jump>,
    lane_width: f32,
    pane: &Pane,
    #[cfg(test)] offline: Option<OfflineDraft>,
) -> Widget {
    let mut messages = Vec::new();
    let last = turn.follow_ups.len();
    // An agent on a server writes the server's own paths.
    let root = turn.checkout().map(butler::remote::real_folder);
    let root = root.as_deref();
    let pairs = std::iter::once((&turn.prompt, &turn.reply)).chain(
        turn.follow_ups
            .iter()
            .map(|exchange| (&exchange.prompt, &exchange.reply)),
    );
    for (index, (prompt, reply)) in pairs.enumerate() {
        let row = |body: &str, role| {
            let active = jump.filter(|jump| {
                jump.target()
                    == Some(Message {
                        exchange: index,
                        source: role,
                    })
            });
            if role == MessageSource::User {
                user_message(body, lane_width, active)
            } else if active.is_none() && crate::assistant_markdown::project(body).is_none() {
                Container::new()
                    .padding(EdgeInsets::symmetric(4.0, 2.0))
                    .child(crate::chat_markdown_view::view(
                        body,
                        false,
                        &crate::chat_markdown_view::Page {
                            clipboard: &pane.clipboard,
                            files: pane.files.as_ref(),
                            tasks: None,
                        },
                    ))
                    .into()
            } else {
                assistant_message(body, active)
            }
        };
        let activity = index
            .checked_sub(pane.view.first_exchange)
            .and_then(|index| pane.view.turns.get(index));
        messages.push(space(16.0));
        if let Some(pictures) = activity.and_then(|turn| pane.menus.pictures.sent(&turn.images)) {
            messages.extend([pictures, space(8.0)]);
        }
        let meta = |at, text: &str, mine| {
            let key = (turn.id, index, mine);
            let action = |label, glyph, run: &Rc<dyn Fn(usize)>| {
                let run = run.clone();
                crate::agent_timeline::MessageAction {
                    label,
                    glyph,
                    run: Rc::new(move || run(index)),
                }
            };
            let working = pane.view.running && index == last;
            let actions = match &pane.history {
                // The first message is the thread; there is nothing before it.
                Some(history) if mine && index > 0 && !pane.view.running => {
                    vec![action("Edit from here", "pencil", &history.edit)]
                }
                Some(history) if !mine && !working => vec![
                    action("Fork from this response", "git-fork", &history.fork),
                    action("Reply to this response", "reply", &history.reply),
                ],
                _ => Vec::new(),
            };
            let (hovered, clipboard, text) = (
                pane.menus.hovered.clone(),
                pane.clipboard.clone(),
                text.to_owned(),
            );
            Widget::from(Builder::new(move |_| {
                let shown = hovered.get() == Some(key);
                crate::agent_timeline::message_meta(at, &text, mine, shown, &clipboard, &actions)
            }))
        };
        let hoverable = |parts: Vec<Widget>, mine| {
            let key = (turn.id, index, mine);
            let (enter, exit) = (pane.menus.hovered.clone(), pane.menus.hovered.clone());
            let parts = Column::new(parts)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch);
            Widget::from(
                incular::widgets::MouseRegion::new(parts)
                    .opaque(false)
                    .on_enter(move |_| {
                        enter.set(Some(key));
                    })
                    .on_exit(move |_| {
                        if exit.get() == Some(key) {
                            exit.set(None);
                        }
                    }),
            )
        };
        messages.push(hoverable(
            vec![
                row(prompt.as_str(), MessageSource::User),
                space(4.0),
                meta(
                    activity.map(|activity| activity.started_at_millis),
                    prompt,
                    true,
                ),
            ],
            true,
        ));
        // Find marks text in the saved reply, so its target is shown plain.
        let found = jump.is_some_and(|jump| {
            jump.target()
                == Some(Message {
                    exchange: index,
                    source: MessageSource::Assistant,
                })
        });
        match activity {
            Some(activity) if !found => {
                let context = crate::agent_timeline::Context {
                    chat: &pane.chat,
                    thread: turn.id,
                    exchange: index,
                    root,
                    clipboard: &pane.clipboard,
                    files: pane.files.as_ref(),
                    tools: pane.menus.preferences.get().tool_call_visibility,
                };
                let rows =
                    crate::agent_timeline::rows(&context, activity, &pane.view, index == last);
                let mut parts = Vec::new();
                for row in rows {
                    parts.extend([
                        space(12.0),
                        Container::new()
                            .padding(EdgeInsets::symmetric(4.0, 0.0))
                            .child(row)
                            .into(),
                    ]);
                }
                if !activity.is_running() && !reply.trim().is_empty() {
                    parts.extend([space(4.0), meta(activity.finished_at_millis, reply, false)]);
                }
                messages.push(hoverable(parts, false));
            }
            _ => messages.push(hoverable(
                vec![
                    space(12.0),
                    row(reply.as_str(), MessageSource::Assistant),
                    space(4.0),
                    meta(None, reply, false),
                ],
                false,
            )),
        }
    }
    messages.extend(
        pane.view
            .queued
            .iter()
            .enumerate()
            .map(|(index, text)| queued_message(pane, turn.id, index, text, lane_width)),
    );
    if pane.controls.is_some() || !pane.view.turns.is_empty() {
        messages.push(space(24.0));
    }
    let mut scroll = SingleChildScrollView::new(
        Column::new(messages)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
    );
    // A thread that nothing can write to has no newest message to follow.
    if pane.controls.is_some() {
        scroll = scroll.controller(pane.follow.scroll.clone());
    }
    let scroll: Widget = if pane.controls.is_some() {
        Stack::new([
            Widget::from(scroll),
            Positioned::new(
                Row::new([pane.follow.button()])
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .left(0.0)
            .right(0.0)
            .bottom(8.0)
            .height(32.0)
            .into(),
        ])
        .fit(incular::widgets::StackFit::Expand)
        .into()
    } else {
        scroll.into()
    };
    let scroll = Expanded::new(scroll);
    let rows = vec![Widget::from(scroll)];
    #[cfg(test)]
    let rows = if let Some(draft) = offline {
        let mut rows = rows;
        let control = draft.input.clone();
        if let Some(error) = draft.error {
            rows.push(label(&error, 14.0, FontWeight::W400, muted_color()));
        }
        rows.extend([
            EditableText::new(draft.input)
                .center_single_line_vertically(true)
                .placeholder("Follow up")
                .style(
                    crate::typography::interface()
                        .font_size(14.0)
                        .color(ink_color()),
                )
                .into(),
            crate::provider_settings::action("Send follow-up", move || {
                (draft.send)(control.text())
            }),
            space(12.0),
        ]);
        rows
    } else {
        rows
    };
    Column::new(rows)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn queued_message(
    pane: &Pane,
    thread: uuid::Uuid,
    index: usize,
    text: &str,
    lane_width: f32,
) -> Widget {
    let action = |label: &str, glyph, press: Rc<dyn Fn()>| {
        Widget::from(
            Button::with_child(label, icon(glyph, 14.0, muted_color()))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .background(Color::TRANSPARENT)
                        .fixed_size(Size::new(24.0, 24.0))
                        .padding(EdgeInsets::ZERO)
                        .border_radius(6.0),
                )
                .on_click(move || press()),
        )
    };
    let (chat, menus) = (pane.chat.clone(), pane.menus.clone());
    let edit = action(
        "Edit queued message",
        "pencil",
        Rc::new(move || {
            menus.edit_queued(&chat, thread, index);
        }),
    );
    // Only Codex takes a message into a turn that is already running.
    let steer = (pane.view.options.model.provider == butler::profile::Provider::Codex).then(|| {
        let chat = pane.chat.clone();
        action(
            "Send queued message now",
            "corner-up-right",
            Rc::new(move || {
                chat.steer_queued(thread, index);
            }),
        )
    });
    let (chat, menus) = (pane.chat.clone(), pane.menus.clone());
    let remove = action(
        "Remove queued message",
        "x",
        Rc::new(move || {
            if let Some((_, images)) = chat.unqueue(thread, index) {
                menus.pictures.discard(&images);
            }
        }),
    );
    let mut line = vec![
        Widget::from(Spacer::new()),
        label("Queued", 12.0, FontWeight::W400, muted_color()),
    ];
    line.extend(steer);
    line.extend([edit, remove]);
    Container::new()
        .padding(EdgeInsets::only(0.0, 12.0, 0.0, 0.0))
        .child(
            Column::new([
                user_message(text, lane_width, None),
                Row::new(line)
                    .spacing(4.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
            ])
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn user_message_surface_color() -> Color {
    crate::theme::rgba(235, 235, 237, 255)
}
fn assistant_message_ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 230)
}
const ASSISTANT_PARAGRAPH_GAP: f32 = 10.4;

fn message_style(color: Color) -> TextStyle {
    crate::typography::interface()
        .font_size(14.0)
        .line_height_absolute(22.75)
        .font_weight(FontWeight::W400)
        .color(color)
}

fn assistant_message(body: &str, active: Option<&Jump>) -> Widget {
    // TimelineAssistantRows.tsx: px-1 py-0.5. The plain ChatMarkdown root
    // uses the interface font, text-sm / leading-relaxed and 90% foreground
    // at default contrast. No background on the assistant's message.
    let style = message_style(assistant_message_ink_color());
    let child = match (crate::assistant_markdown::project(body), active) {
        (Some(paragraphs), jump) => {
            let occurrence = jump.and_then(Jump::occurrence);
            Column::new(
                paragraphs
                    .into_iter()
                    .enumerate()
                    .map(|(index, text)| {
                        let range = occurrence
                            .filter(|hit| hit.paragraph == Some(index))
                            .map(|hit| &hit.range);
                        marked_range(&text, style.clone(), range)
                    })
                    .collect::<Vec<_>>(),
            )
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            // Ordinary .chat-markdown paragraphs have collapsed 0.65rem
            // margins between them, with no extra leading/trailing space.
            .spacing(ASSISTANT_PARAGRAPH_GAP)
            .into()
        }
        (None, Some(jump)) => marked_message(body, style, jump),
        (None, None) => Text::new(body).style(style).soft_wrap(true).into(),
    };
    let row: Widget = Container::new()
        .padding(EdgeInsets::symmetric(4.0, 2.0))
        .alignment(Alignment::CENTER_LEFT)
        .child(child)
        .into();
    match active {
        Some(jump) => row.with_key(jump.key),
        None => row,
    }
}

fn user_message(body: &str, lane_width: f32, active: Option<&Jump>) -> Widget {
    // Pinned TimelineUserMessageRow.tsx plain text path: max-w-[80%],
    // rounded-2xl, p-3 and bg-message. Folded/attachment variants are separate.
    let style = message_style(crate::theme::rgba(24, 24, 27, 255));
    let child = match active {
        Some(jump) => marked_message(body, style, jump),
        None => Text::new(body).style(style).soft_wrap(true).into(),
    };
    let bubble: Widget = Container::new()
        .padding(EdgeInsets::all(12.0))
        .decoration(
            BoxDecoration::new()
                .color(user_message_surface_color())
                .border_radius(BorderRadius::circular(16.0)),
        )
        .child(child)
        .into();
    let bubble = match active {
        Some(jump) => bubble.with_key(jump.key),
        None => bubble,
    };
    Align::new(
        Alignment::CENTER_RIGHT,
        ConstrainedBox::new(
            Constraints::new(0.0, lane_width * 0.8, 0.0, f32::INFINITY),
            bubble,
        ),
    )
    .into()
}

fn marked_message(body: &str, base: TextStyle, jump: &Jump) -> Widget {
    marked_range(body, base, jump.occurrence().map(|hit| &hit.range))
}

fn marked_range(body: &str, base: TextStyle, range: Option<&std::ops::Range<usize>>) -> Widget {
    let Some((range, matched)) =
        range.and_then(|range| body.get(range.clone()).map(|matched| (range, matched)))
    else {
        return Text::new(body).style(base).into();
    };
    let active = base
        .clone()
        .color(Color::rgba(33, 24, 10, 255))
        .background_color(Color::rgba(238, 165, 43, 255));
    crate::typography::rich(TextSpan::empty().style(base).children([
        TextSpan::new(&body[..range.start]),
        TextSpan::new(matched).style(active),
        TextSpan::new(&body[range.end..]),
    ]))
    .into()
}

#[cfg(test)]
#[test]
fn saved_user_bubbles_fit_content_and_wrap_at_the_source_width() {
    use incular::core::Transform;
    use incular::rendering::{Brush, PaintCommand};
    use incular::runtime::Runtime;

    let lane = 400.0;
    let widget = Directionality::new(
        TextDirection::Ltr,
        Column::new([
            user_message("Short prompt", lane, None),
            user_message(&"A saved prompt with spaces. ".repeat(8), lane, None),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch),
    );
    let mut runtime = Runtime::new(widget.into()).unwrap();
    let (display, _) = runtime
        .run_frame(Constraints::tight(Size::new(lane, 320.0)))
        .unwrap();
    let mut transforms = vec![Transform::IDENTITY];
    let mut boxes = Vec::new();
    for command in incular::rendering::expand_pictures(display.commands()) {
        match command {
            PaintCommand::PushTransform { transform } => {
                transforms.push(transforms.last().unwrap().then(*transform));
            }
            PaintCommand::PopTransform => {
                transforms.pop();
            }
            PaintCommand::RRect {
                rrect,
                brush: Brush::Solid(color),
            } if *color == user_message_surface_color() => {
                let pos = transforms
                    .last()
                    .unwrap()
                    .transform_point(rrect.rect.origin);
                assert_eq!(rrect.radii.top_right, 16.0);
                boxes.push((pos, rrect.rect.size));
            }
            _ => {}
        }
    }
    assert_eq!(boxes.len(), 2);
    let [(short_position, short), (long_position, long)] = boxes[..] else {
        unreachable!()
    };
    assert!(short.width < 160.0 && short.height >= 46.0, "{short:?}");
    assert!((310.0..=320.0).contains(&long.width), "{long:?}");
    assert!(long.height > short.height + 20.0, "{long:?}");
    assert!((short_position.x + short.width - lane).abs() < 1.0);
    assert!((long_position.x + long.width - lane).abs() < 1.0);
}

#[cfg(test)]
#[test]
fn saved_assistant_reply_paints_left_inset_and_relaxed_lines_without_a_bubble() {
    use incular::core::Transform;
    use incular::rendering::PaintCommand;
    use incular::runtime::Runtime;

    let row = assistant_message(&"Plain saved assistant response. ".repeat(5), None);
    let root = Directionality::new(TextDirection::Ltr, Column::new([row]));
    let mut runtime = Runtime::new(root.into()).unwrap();
    let (display, _) = runtime
        .run_frame(Constraints::tight(Size::new(150.0, 280.0)))
        .unwrap();
    let mut transforms = vec![Transform::IDENTITY];
    let mut baselines = Vec::<f32>::new();
    for command in incular::rendering::expand_pictures(display.commands()) {
        match command {
            PaintCommand::PushTransform { transform } => {
                transforms.push(transforms.last().unwrap().then(*transform));
            }
            PaintCommand::PopTransform => {
                transforms.pop();
            }
            PaintCommand::RRect { .. } => panic!("assistant text must not paint a bubble"),
            PaintCommand::GlyphRun { run, color } if *color == assistant_message_ink_color() => {
                let origin = transforms.last().unwrap().transform_point(run.origin);
                assert!((origin.x - 4.0).abs() < 1.0);
                for glyph in run.glyphs.iter() {
                    let y = transforms
                        .last()
                        .unwrap()
                        .transform_point(run.origin + glyph.offset)
                        .y;
                    if !baselines.iter().any(|last| (*last - y).abs() < 0.1) {
                        baselines.push(y);
                    }
                }
            }
            _ => {}
        }
    }
    assert!(baselines.len() > 3, "{baselines:?}");
    baselines.sort_by(f32::total_cmp);
    for pair in baselines.windows(2) {
        assert!((pair[1] - pair[0] - 22.75).abs() < 0.4, "{pair:?}");
    }
}

#[cfg(test)]
#[test]
fn saved_assistant_paragraphs_paint_the_reference_gap_and_keep_it_during_find() {
    use butler::threads::Workspace;
    use incular::{core::Transform, rendering::PaintCommand, runtime::Runtime};

    let turn = Conversation {
        id: uuid::Uuid::new_v4(),
        workspace: Workspace::Scratch,
        prompt: "question".into(),
        reply: "Lead\ncontinuation.\n\nSecond paragraph.".into(),
        follow_ups: Vec::new(),
        worktree: None,
    };
    let measure = |jump: Option<&Jump>| {
        let row = assistant_message(&turn.reply, jump);
        let root = Directionality::new(TextDirection::Ltr, Column::new([row]));
        let mut runtime = Runtime::new(root.into()).unwrap();
        let (display, _) = runtime
            .run_frame(Constraints::tight(Size::new(360.0, 280.0)))
            .unwrap();
        let mut transforms = vec![Transform::IDENTITY];
        let mut baselines = Vec::<f32>::new();
        let mut selected = Vec::<f32>::new();
        for command in incular::rendering::expand_pictures(display.commands()) {
            match command {
                PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                }
                PaintCommand::PopTransform => {
                    transforms.pop();
                }
                PaintCommand::GlyphRun { run, color } => {
                    assert_eq!(run.font_size, 14.0);
                    let at = transforms
                        .last()
                        .unwrap()
                        .transform_point(run.origin + run.glyphs[0].offset);
                    if !baselines.iter().any(|y| (*y - at.y).abs() < 0.1) {
                        assert!((at.x - 4.0).abs() < 1.0);
                        baselines.push(at.y);
                    }
                    if *color == Color::rgba(33, 24, 10, 255) {
                        selected.push(at.y);
                    }
                }
                _ => {}
            }
        }
        assert_eq!(baselines.len(), 2, "{baselines:?}");
        assert!(
            (baselines[1] - baselines[0] - 33.15).abs() < 0.4,
            "{baselines:?}"
        );
        (baselines, selected)
    };
    let (before, _) = measure(None);
    let find = Jump::new(&turn, "Second paragraph".into(), None);
    let (during, marked) = measure(Some(&find));
    assert_eq!(before, during);
    // IG-008 still limits inline background painting. The selected foreground
    // should only occur on the actual second paragraph, not a raw-source offset.
    assert_eq!(marked, [during[1]]);
}

fn find_bar(
    turn: &Rc<Conversation>,
    jump: &Jump,
    state: Signal<Option<Jump>>,
    input: TextEditingController,
    width: f32,
) -> Widget {
    let turn = turn.clone();
    let thread = turn.id;
    let on_query = state.clone();
    let on_step = state.clone();
    crate::thread_find_bar::view(
        input,
        jump.count(),
        jump.occurrence().is_some(),
        width,
        move |text| {
            if let Some(open) = on_query
                .get()
                .filter(|open| open.thread == thread && open.query != text)
            {
                on_query.set(Some(open.edited(&turn, text)));
            }
        },
        move |forward| {
            if let Some(next) = on_step
                .get()
                .filter(|open| open.thread == thread)
                .and_then(|open| open.stepped(forward))
            {
                on_step.set(Some(next));
            }
        },
        move || {
            if state.get().is_some_and(|open| open.thread == thread) {
                state.set(None);
            }
        },
    )
}
