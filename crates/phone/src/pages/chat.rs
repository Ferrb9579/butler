//! One chat: what was said and done, and the message box under it.

use super::{Views, alerts, asks, bar, options, strip, trouble};
use crate::{
    conversation::{Conversation, Exchange},
    look::{Look, line, named, stack},
    markdown,
    phone::{Chat, Page, Phone},
    shelf::Desk,
};
use butler_agent::{Item, NoticeLevel, Todo, TodoState, ToolCall, ToolKind, ToolStatus, TurnState};
use butler_protocol::client::Status;
use incular::{
    material::{
        CircularProgressIndicator, FloatingActionButton, IconButton, Icons, InkWell, InputBorder,
        InputDecoration, Scaffold, SelectionArea, TextField, TextInputAction, TextInputType,
    },
    prelude::*,
    widgets::BuildContext,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// Further up than this, the reader is not following the newest words.
const AWAY: f32 = 24.0;

/// How one chat is being read.
#[derive(Clone)]
pub struct View {
    scroll: ScrollController,
    away: Signal<bool>,
    /// What is on the screen. It holds still while the user reads further up,
    /// or the rows would move under their eyes.
    shown: Rc<RefCell<Option<Conversation>>>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            scroll: ScrollController::new(),
            away: Signal::new(false),
            shown: Rc::default(),
        }
    }
}

impl View {
    /// Back to the newest words.
    fn follow(&self) {
        self.away.set(false);
        let quarter = Duration::from_millis(250);
        let _ = self.scroll.animate_to(0.0, quarter, Curves::EASE_OUT_CUBIC);
    }

    /// The list is held at its bottom. What opens further up has to push that
    /// down, and not the line that was tapped up.
    fn fold_or_unfold(&self, phone: &Phone, key: &str) {
        let (place, height) = (self.scroll.offset(), self.scroll.content_extent());
        phone.fold_or_unfold(key);
        let scroll = self.scroll.clone();
        add_post_frame_callback(move |_| {
            let _ = scroll.jump_to(place + scroll.content_extent() - height);
        });
    }
}

/// One row of the list.
#[derive(Clone)]
enum Part {
    Prompt(Rc<Exchange>),
    /// Folds and unfolds the work before the answer.
    Work(Rc<Exchange>),
    Item(Rc<Exchange>, usize),
    Busy,
    End(Rc<Exchange>),
    /// A message on its way to the server.
    Sending(String),
}

fn parts(phone: &Phone, chat: Chat, conversation: Option<&Conversation>) -> Vec<Part> {
    let mut parts = Vec::new();
    let empty = Conversation::default();
    let conversation = conversation.unwrap_or(&empty);
    for exchange in &conversation.exchanges {
        let turn = &exchange.turn;
        parts.push(Part::Prompt(exchange.clone()));
        let answer = if turn.is_running() {
            0
        } else {
            turn.answer_start()
        };
        if answer > 0 {
            parts.push(Part::Work(exchange.clone()));
        }
        let first = if phone.is_unfolded(&exchange.id.to_string()) {
            0
        } else {
            answer
        };
        for index in first..turn.items.len() {
            parts.push(Part::Item(exchange.clone(), index));
        }
        match turn.state {
            TurnState::Running if conversation.asks.is_empty() => parts.push(Part::Busy),
            TurnState::Interrupted | TurnState::Failed { .. } => {
                parts.push(Part::End(exchange.clone()));
            }
            _ => {}
        }
    }
    for message in phone.outgoing(chat.thread) {
        parts.push(Part::Sending(message.new.text));
    }
    parts
}

pub fn view(
    context: &BuildContext<'_>,
    look: &Look,
    phone: &Phone,
    views: &Views,
    chat: Chat,
) -> Widget {
    let view = views.borrow_mut().entry(chat.thread).or_default().clone();
    let conversation = phone.conversation(chat);
    let away = view.away.get();
    if !away || view.shown.borrow().is_none() {
        view.shown.borrow_mut().clone_from(&conversation);
    }
    let shown = view.shown.borrow().clone();
    let behind = shown.as_ref().map(|it| it.last) != conversation.as_ref().map(|it| it.last);
    let shown = Rc::new(parts(phone, chat, shown.as_ref()));

    let (name, place, status, trouble) = phone
        .with(chat.server, |known| {
            let project = known.project(chat.project);
            (
                known.thread(chat.thread).map(|it| it.title.clone()),
                format!(
                    "{} · {}",
                    project.map_or("Removed project", |it| &it.name),
                    known.saved.name
                ),
                known.status.clone(),
                trouble(known),
            )
        })
        .unwrap_or_else(|| (None, "Removed server".into(), Status::Connecting, None));
    let started = name.is_some() || !shown.is_empty();
    let waiting = name.is_some() && conversation.as_ref().is_none_or(|it| it.last.0 == 0);
    let head = stack(
        [
            line(
                Text::new(name.unwrap_or_else(|| "New chat".into())).style(look.style(
                    17.0,
                    FontWeight::W600,
                    look.colors.on_surface,
                )),
            )
            .into(),
            line(look.muted(place)).into(),
        ],
        0.0,
    );

    let mut column: Vec<Widget> = Vec::new();
    if let Some(words) = trouble {
        column.push(strip(look, &words, matches!(status, Status::Refused(_))));
    }
    // A message that waits to be sent shows even then.
    let content: Widget = if waiting && shown.is_empty() {
        let words = "The messages show as soon as the server can be reached.";
        Center::new(match status {
            Status::Connected | Status::Connecting => CircularProgressIndicator::new().into(),
            Status::Lost { .. } | Status::Refused(_) => Widget::from(Padding::new(
                EdgeInsets::all(32.0),
                look.muted(words).align(TextAlign::Center),
            )),
        })
        .into()
    } else if started {
        transcript(look, phone, chat, &view, shown, behind)
    } else {
        options::place(look, phone, chat)
    };
    column.push(Expanded::new(content).into());

    let room = context.viewport().height - context.view_insets().bottom;
    let asked = conversation
        .as_ref()
        .and_then(|it| Some((it.asks.first()?.clone(), it.asks.len())));
    let works = conversation
        .as_ref()
        .is_some_and(|it| it.running().is_some());
    if works && asked.is_none() && phone.offers_alerts() {
        column.push(alerts::offer(look, phone));
    }
    column.push(match asked {
        Some((ask, count)) => asks::panel(look, phone, chat, &ask, count, room * 0.6),
        None => composer(look, phone, chat, &view, conversation.as_ref(), &status),
    });
    let body = Column::new(column).cross_axis_alignment(CrossAxisAlignment::Stretch);
    let there = phone.with(chat.server, |known| known.project(chat.project).is_some());
    let mut actions = Vec::new();
    if there == Some(true) {
        let phone = phone.clone();
        let desk = Desk {
            server: chat.server,
            project: chat.project,
            thread: Some(chat.thread),
        };
        let icon = look.icon(Icons::FOLDER_OPEN, 24.0, look.colors.on_surface_variant);
        actions.push(named(
            IconButton::new(icon).on_click(move || phone.show(Page::Project(desk))),
            "Files, changes and terminals",
        ));
    }
    Scaffold::new(body)
        .app_bar(bar(look, phone, head, actions))
        .background_color(look.colors.surface)
        .into()
}

fn transcript(
    look: &Look,
    phone: &Phone,
    chat: Chat,
    view: &View,
    parts: Rc<Vec<Part>>,
    behind: bool,
) -> Widget {
    let (rows, phone, reading) = (look.clone(), phone.clone(), view.clone());
    let count = parts.len();
    // The list grows from the bottom, so the newest words stay in view.
    let list = ListView::builder(count, move |index| {
        let at = count - 1 - index;
        let gap = match &parts[at] {
            Part::Prompt(_) | Part::Sending(_) if at > 0 => 28.0,
            _ => 12.0,
        };
        Padding::new(
            EdgeInsets::only(16.0, gap, 16.0, if index == 0 { 16.0 } else { 0.0 }),
            part(&rows, &phone, chat, &reading, &parts[at]),
        )
    })
    .reverse(true)
    .controller(view.scroll.clone())
    .keyboard_dismiss_behavior(ScrollViewKeyboardDismissBehavior::OnDrag);
    let away = view.away.clone();
    let list = NotificationListener::new(list).on_notification(move |scroll| {
        // Code and tables scroll too, sideways.
        if scroll.metrics.axis == Axis::Vertical {
            away.set(scroll.metrics.pixels > AWAY);
        }
        false
    });
    // The list keeps its place in the tree, or it would lose its own place.
    let list = Widget::from(Positioned::fill(list));
    if !view.away.get() {
        return Stack::new([list]).into();
    }
    let view = view.clone();
    let down = FloatingActionButton::small(look.icon(
        Icons::KEYBOARD_ARROW_DOWN,
        24.0,
        if behind {
            look.colors.primary
        } else {
            look.colors.on_surface_variant
        },
    ))
    .on_click(move || view.follow());
    Stack::new([
        list,
        Positioned::new(named(down, "To the newest"))
            .right(16.0)
            .bottom(16.0)
            .into(),
    ])
    .into()
}

fn part(look: &Look, phone: &Phone, chat: Chat, view: &View, part: &Part) -> Widget {
    match part {
        Part::Prompt(exchange) => {
            let mut words = exchange.prompt.clone();
            if exchange.pictures > 0 {
                let plural = if exchange.pictures == 1 { "" } else { "s" };
                words = format!("{words}\n[{} picture{plural}]", exchange.pictures);
            }
            bubble(look, &words, false)
        }
        Part::Sending(words) => stack(
            [
                bubble(look, words, true),
                Align::new(Alignment::CENTER_RIGHT, look.muted("Sending…"))
                    .height_factor(1.0)
                    .into(),
            ],
            4.0,
        ),
        Part::Work(exchange) => work(look, phone, view, exchange),
        Part::Item(exchange, index) => {
            let key = format!("{}-{index}", exchange.id);
            item(look, phone, chat, view, &exchange.turn.items[*index], key)
        }
        Part::Busy => Row::new([
            SizedBox::square(16.0)
                .child(CircularProgressIndicator::new().stroke_width(2.0))
                .into(),
            Widget::from(look.muted("Working…")),
        ])
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
        Part::End(exchange) => match &exchange.turn.state {
            TurnState::Failed { message } => notice(look, NoticeLevel::Error, message),
            _ => look.muted("You stopped this.").into(),
        },
    }
}

fn bubble(look: &Look, words: &str, faint: bool) -> Widget {
    let (fill, ink) = if faint {
        (
            look.colors.surface_container_high,
            look.colors.on_surface_variant,
        )
    } else {
        (
            look.colors.primary_container,
            look.colors.on_primary_container,
        )
    };
    let text = SelectionArea::new(Text::new(words).style(look.style(16.0, FontWeight::W400, ink)));
    let bubble = Container::new()
        .padding(EdgeInsets::symmetric(16.0, 10.0))
        .decoration(
            BoxDecoration::new()
                .color(fill)
                .border_radius(BorderRadius::circular(20.0)),
        )
        .child(text);
    Padding::new(
        EdgeInsets::only(40.0, 0.0, 0.0, 0.0),
        Align::new(Alignment::CENTER_RIGHT, bubble).height_factor(1.0),
    )
    .into()
}

/// For example `12 s` or `3 min 5 s`.
fn length(millis: u64) -> String {
    match millis.div_ceil(1000) {
        seconds @ ..60 => format!("{seconds} s"),
        seconds => format!("{} min {} s", seconds / 60, seconds % 60),
    }
}

fn work(look: &Look, phone: &Phone, view: &View, exchange: &Exchange) -> Widget {
    let key = exchange.id.to_string();
    let open = phone.is_unfolded(&key);
    let muted = look.colors.on_surface_variant;
    let words = format!("Worked for {}", length(exchange.turn.elapsed_millis(0)));
    let arrow = if open {
        Icons::EXPAND_LESS
    } else {
        Icons::EXPAND_MORE
    };
    let (phone, view, spoken) = (phone.clone(), view.clone(), words.clone());
    named(
        InkWell::new(Padding::new(
            EdgeInsets::symmetric(0.0, 8.0),
            Row::new([look.muted(words).into(), look.icon(arrow, 20.0, muted)])
                .spacing(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
        ))
        .border_radius(BorderRadius::circular(8.0))
        .on_tap(move || view.fold_or_unfold(&phone, &key)),
        spoken,
    )
}

fn item(look: &Look, phone: &Phone, chat: Chat, view: &View, item: &Item, key: String) -> Widget {
    match item {
        Item::Assistant { text, .. } => {
            SelectionArea::new(markdown::view(look, phone, text)).into()
        }
        Item::Reasoning { text, .. } => {
            let thought = SelectionArea::new(look.muted(text.trim()));
            folding(
                look,
                phone,
                view,
                key,
                (Icons::PSYCHOLOGY, look.colors.on_surface_variant),
                ("Thought", ""),
                (!text.trim().is_empty()).then(|| thought.into()),
            )
        }
        Item::Tool(call) => tool(look, phone, chat, view, call, key),
        Item::Plan { markdown, .. } => card(
            look,
            stack(
                [
                    look.strong("Plan").into(),
                    SelectionArea::new(markdown::view(look, phone, markdown)).into(),
                ],
                10.0,
            ),
        ),
        Item::Todos { steps } => todos(look, steps),
        Item::Steer { text } => bubble(look, text, false),
        Item::Notice { level, text } => notice(look, *level, text),
    }
}

fn card(look: &Look, child: Widget) -> Widget {
    Container::new()
        .padding(EdgeInsets::all(16.0))
        .decoration(
            BoxDecoration::new()
                .color(look.colors.surface_container_low)
                .border(Border::new(1.0, look.colors.outline_variant))
                .border_radius(BorderRadius::circular(16.0)),
        )
        .child(child)
        .into()
}

fn todos(look: &Look, steps: &[Todo]) -> Widget {
    let done = steps
        .iter()
        .filter(|step| step.state == TodoState::Completed)
        .count();
    let muted = look.colors.on_surface_variant;
    let mut rows: Vec<Widget> = vec![
        look.strong(format!("Steps · {done} of {}", steps.len()))
            .into(),
    ];
    rows.extend(steps.iter().map(|step| {
        let (icon, color, ink) = match step.state {
            TodoState::Completed => (Icons::CHECK_CIRCLE, look.green(), muted),
            TodoState::InProgress => (
                Icons::TIMELAPSE,
                look.colors.primary,
                look.colors.on_surface,
            ),
            TodoState::Pending => (Icons::RADIO_BUTTON_UNCHECKED, muted, look.colors.on_surface),
        };
        Row::new([
            Padding::new(
                EdgeInsets::only(0.0, 2.0, 0.0, 0.0),
                look.icon(icon, 18.0, color),
            )
            .into(),
            Widget::from(Expanded::new(Text::new(&step.text).style(look.style(
                15.0,
                FontWeight::W400,
                ink,
            )))),
        ])
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into()
    }));
    card(look, stack(rows, 8.0))
}

fn notice(look: &Look, level: NoticeLevel, words: &str) -> Widget {
    let (icon, color) = match level {
        NoticeLevel::Info => (Icons::INFO_OUTLINE, look.colors.on_surface_variant),
        NoticeLevel::Warning => (Icons::WARNING_AMBER, look.amber()),
        NoticeLevel::Error => (Icons::ERROR_OUTLINE, look.colors.error),
    };
    Row::new([
        Padding::new(
            EdgeInsets::only(0.0, 1.0, 0.0, 0.0),
            look.icon(icon, 18.0, color),
        )
        .into(),
        Widget::from(Expanded::new(Text::new(words).style(look.style(
            14.0,
            FontWeight::W400,
            color,
        )))),
    ])
    .spacing(10.0)
    .cross_axis_alignment(CrossAxisAlignment::Start)
    .into()
}

fn tool(
    look: &Look,
    phone: &Phone,
    chat: Chat,
    view: &View,
    call: &ToolCall,
    key: String,
) -> Widget {
    let muted = look.colors.on_surface_variant;
    let (icon, doing, did) = match call.kind {
        ToolKind::Command => (Icons::TERMINAL, "Run", "Ran"),
        ToolKind::Edit => (Icons::EDIT, "Edit", "Edited"),
        ToolKind::Read => (Icons::DESCRIPTION, "Read", "Read"),
        ToolKind::CodeSearch => (Icons::SEARCH, "Search", "Searched"),
        ToolKind::WebSearch => (Icons::PUBLIC, "Search the web", "Searched the web"),
        ToolKind::Agent => (Icons::SMART_TOY, "Ask an agent", "Asked an agent"),
        ToolKind::Mcp | ToolKind::Other => (Icons::BUILD, call.name.as_str(), call.name.as_str()),
    };
    let (did, color) = match call.status {
        ToolStatus::Failed => (format!("{did}, failed"), look.colors.error),
        ToolStatus::Declined => (format!("{doing}: declined"), muted),
        ToolStatus::Stopped => (format!("{did}, stopped"), muted),
        ToolStatus::Running => (doing.to_owned(), muted),
        ToolStatus::Completed => (did.to_owned(), muted),
    };
    let detail = if call.detail.is_empty() {
        call.files.join(", ")
    } else {
        call.detail.clone()
    };
    // The project's folder is the same in every line.
    let detail = phone
        .with(chat.server, |known| {
            let folder = &known.project(chat.project)?.folder;
            Some(detail.replace(&format!("{}/", folder.trim_end_matches('/')), ""))
        })
        .flatten()
        .unwrap_or(detail);
    let mut inside = Vec::new();
    if detail.contains('\n') || detail.chars().count() > 30 {
        inside.push(detail.clone());
    }
    if !call.output.trim().is_empty() {
        inside.push(call.output.trim_end().to_owned());
    }
    let opened = (!inside.is_empty()).then(|| {
        Container::new()
            .padding(EdgeInsets::all(12.0))
            .decoration(
                BoxDecoration::new()
                    .color(look.colors.surface_container)
                    .border_radius(BorderRadius::circular(12.0)),
            )
            .child(SelectionArea::new(
                Text::new(inside.join("\n\n")).style(look.mono(12.5)),
            ))
            .into()
    });
    let one_line = detail.lines().next().unwrap_or_default();
    folding(
        look,
        phone,
        view,
        key,
        (icon, color),
        (&did, one_line),
        opened,
    )
}

/// A round button in the message box.
fn round(
    look: &Look,
    icon: incular::material::MaterialIcon,
    fill: Color,
    ink: Color,
) -> IconButton {
    IconButton::new(look.icon(icon, 22.0, ink)).style(
        incular::material::ButtonStyle::new()
            .background(fill)
            .fixed_size(Size::new(44.0, 44.0))
            .border_radius(22.0),
    )
}

/// A line that opens to show more, if there is more.
fn folding(
    look: &Look,
    phone: &Phone,
    view: &View,
    key: String,
    (icon, color): (incular::material::MaterialIcon, Color),
    (name, detail): (&str, &str),
    opened: Option<Widget>,
) -> Widget {
    let muted = look.colors.on_surface_variant;
    let open = opened.is_some() && phone.is_unfolded(&key);
    let mut row: Vec<Widget> = vec![
        look.icon(icon, 18.0, color),
        Text::new(name)
            .style(look.style(14.0, FontWeight::W500, color))
            .into(),
        Expanded::new(line(Text::new(detail).style(look.mono(13.0).color(muted)))).into(),
    ];
    if opened.is_some() {
        let arrow = if open {
            Icons::EXPAND_LESS
        } else {
            Icons::EXPAND_MORE
        };
        row.push(look.icon(arrow, 20.0, muted));
    }
    let row = Padding::new(
        EdgeInsets::symmetric(0.0, 8.0),
        Row::new(row)
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
    );
    let Some(more) = opened else {
        return row.into();
    };
    let (phone, view) = (phone.clone(), view.clone());
    let spoken = format!("{name} {detail}");
    let row = named(
        InkWell::new(row)
            .border_radius(BorderRadius::circular(8.0))
            .on_tap(move || view.fold_or_unfold(&phone, &key)),
        spoken,
    );
    if open { stack([row, more], 4.0) } else { row }
}

fn composer(
    look: &Look,
    phone: &Phone,
    chat: Chat,
    view: &View,
    conversation: Option<&Conversation>,
    status: &Status,
) -> Widget {
    let running = conversation.is_some_and(|it| it.running().is_some());
    let takes = phone.takes_message(chat);
    let typed = phone.composer(chat.thread).typed;
    let (stopping, sending, view) = (phone.clone(), phone.clone(), view.clone());
    let no_agent = phone.options(chat).is_none();
    let hint = if *status == Status::Connected && no_agent {
        "The server has no agent installed"
    } else if running && !takes {
        "You can write when it is done"
    } else if conversation.is_some() {
        "Reply"
    } else {
        "What should the agent do?"
    };
    let field = TextField::new(typed.text.clone())
        .focus_node(typed.focus.clone())
        .input_decoration(
            InputDecoration::new()
                .hint_text(hint)
                .is_dense(true)
                .content_padding(EdgeInsets::symmetric(4.0, 10.0))
                .border(InputBorder::None)
                .enabled_border(InputBorder::None)
                .focused_border(InputBorder::None),
        )
        .style(look.body())
        .min_lines(Some(1))
        .max_lines(Some(6))
        .keyboard_type(TextInputType::Multiline)
        .text_input_action(TextInputAction::Newline)
        .semantic_label("Message");
    let mut under: Vec<Widget> = vec![
        Expanded::new(Align::new(
            Alignment::CENTER_LEFT,
            options::summary(look, phone, chat),
        ))
        .into(),
    ];
    if running {
        under.push(named(
            round(
                look,
                Icons::STOP,
                look.colors.surface_container_highest,
                look.colors.on_surface,
            )
            .on_click(move || stopping.stop(chat)),
            "Stop",
        ));
    }
    if takes {
        let look = look.clone();
        // Only the button follows each letter.
        under.push(
            Builder::new(move |_| {
                let ready = !typed.read().trim().is_empty() && !no_agent;
                let (fill, ink) = if ready {
                    (look.colors.primary, look.colors.on_primary)
                } else {
                    (look.colors.surface_container_highest, look.colors.outline)
                };
                let (sending, view) = (sending.clone(), view.clone());
                let button = round(&look, Icons::ARROW_UPWARD, fill, ink)
                    .enabled(ready)
                    .on_click(move || {
                        if sending.send(chat) {
                            view.follow();
                        }
                    });
                named(button, "Send")
            })
            .into(),
        );
    }
    let content = Container::new()
        .padding(EdgeInsets::only(14.0, 4.0, 8.0, 8.0))
        .decoration(
            BoxDecoration::new()
                .color(look.colors.surface_container)
                .border_radius(BorderRadius::circular(26.0)),
        )
        .child(stack(
            [
                field.into(),
                Row::new(under)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
            ],
            2.0,
        ));
    SafeArea::new(Padding::new(
        EdgeInsets::only(10.0, 6.0, 10.0, 10.0),
        content,
    ))
    .top(false)
    .into()
}
