//! A turn's activity in the transcript: the work log, plans, to-dos,
//! approvals and errors around the reply. Reference: T3 Code v0.1.11
//! TimelineWorkGroupRows.tsx, WorkLog.tsx, ProposedPlanCard.tsx and
//! TimelinePendingApprovalRow.tsx.

use crate::{
    agent_chat::{Chat, ThreadView, now},
    chat_markdown_view::{self, FileLinks, Page, checkbox},
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    file_markdown_view::css_text,
    settings_icons::icon,
    thread_details::ClipboardWriter,
    ui::{Button, ButtonStyle, ButtonVariant, destructive_color},
};
use butler::agent::{
    Approval, ApprovalKind, Decision, Item, NoticeLevel, Todo, TodoState, ToolCall, ToolKind,
    ToolStatus, Turn, TurnState,
};
use butler::settings::ToolCallVisibility;
use incular::{
    prelude::*,
    widgets::{
        MenuController,
        internal::{ActionInteractionController, ActionPolicy, ActionSurface},
    },
};
use std::{path::Path, rc::Rc};
use uuid::Uuid;

/// text-secondary-label
fn secondary_color() -> Color {
    crate::theme::rgba(82, 82, 92, 255)
}
fn warning_color() -> Color {
    crate::theme::rgba(187, 77, 0, 255)
}

pub struct Context<'a> {
    pub chat: &'a Chat,
    pub thread: Uuid,
    pub exchange: usize,
    pub root: Option<&'a Path>,
    pub clipboard: &'a ClipboardWriter,
    pub files: Option<&'a FileLinks>,
    pub tools: ToolCallVisibility,
}

impl<'a> Context<'a> {
    fn page(&self) -> Page<'a> {
        Page {
            clipboard: self.clipboard,
            files: self.files,
            tasks: None,
        }
    }
}

/// The rows between the user's message and the reply, and after it. `None`
/// for the answer means the caller draws the saved reply itself.
pub fn rows(cx: &Context<'_>, turn: &Turn, view: &ThreadView, last: bool) -> Vec<Widget> {
    let mut rows = Vec::new();
    let split = turn.answer_start();
    let running = turn.is_running();
    let elapsed = duration(turn.elapsed_millis(now()));
    if running {
        rows.push(status_line(&format!("Working for {elapsed}")));
        // A tool that waits for approval is shown by its approval row.
        let waits = |item: &Item| {
            matches!(item, Item::Tool(call) if call.status == ToolStatus::Running
                && view.approvals.iter().any(|approval| approval.detail == call.detail))
        };
        let shown = turn.items.iter().rposition(|item| !waits(item));
        rows.extend(items(
            cx,
            &turn.items[..shown.map_or(0, |last| last + 1)],
            true,
        ));
        if turn.items.is_empty() || !busy(turn.items.last()) {
            rows.push(log_row("brain", "Thinking", muted_color(), None));
        }
    } else {
        let work = turn.items[..split]
            .iter()
            .any(|item| !hidden(cx, item, false));
        if work && cx.tools != ToolCallVisibility::Zen {
            let label = match (&turn.state, last) {
                (TurnState::Interrupted, true) => format!("You stopped after {elapsed}"),
                _ => format!("Worked for {elapsed}"),
            };
            let open = cx.chat.toggled(cx.thread, cx.exchange, "work");
            rows.push(fold(cx, &label, open));
            if open {
                rows.extend(items(cx, &turn.items[..split], false));
            }
        } else if turn.state == TurnState::Interrupted {
            rows.push(status_line("You stopped this response"));
        }
        let answer = &turn.items[split..];
        match &turn.state {
            TurnState::Failed { message } => {
                // Some agents also send the error as their reply.
                let told = matches!(answer, [Item::Assistant { text, .. }] if text.trim() == message.trim());
                if !told {
                    rows.extend(items(cx, answer, false));
                }
                rows.push(error_banner(message));
            }
            _ => rows.extend(items(cx, answer, false)),
        }
    }
    if last {
        rows.extend(
            view.approvals
                .iter()
                .map(|approval| approval_row(cx, approval)),
        );
    }
    rows
}

/// A button under a message, beside the one that copies it.
#[derive(Clone)]
pub struct MessageAction {
    pub label: &'static str,
    pub glyph: &'static str,
    pub run: Rc<dyn Fn()>,
}

/// What a message shows under it while the pointer is over it: when it was
/// sent and a way to copy it. The room is kept, so nothing moves.
pub fn message_meta(
    at: Option<u64>,
    text: &str,
    mine: bool,
    shown: bool,
    clipboard: &ClipboardWriter,
    actions: &[MessageAction],
) -> Widget {
    let (clipboard, text) = (clipboard.clone(), text.to_owned());
    let button = |label: &str, glyph: &str| {
        Button::with_child(label, icon(glyph, 12.0, muted_color())).style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .fixed_size(Size::new(24.0, 24.0))
                .padding(EdgeInsets::ZERO)
                .border_radius(8.0),
        )
    };
    let copy = button("Copy message", "copy").on_click(move || clipboard.write(text.clone()));
    let time = at
        .and_then(|at| butler::places::message_time(at, &jiff::Zoned::now(), crate::theme::clock()))
        .map(|time| Widget::from(Text::new(time).style(css_text(12.0, 16.0).color(muted_color()))));
    let mut line = vec![Widget::from(copy)];
    line.extend(actions.iter().map(|action| {
        let run = action.run.clone();
        button(action.label, action.glyph)
            .on_click(move || run())
            .into()
    }));
    line.extend(time);
    if mine {
        line.reverse();
    }
    let line = Row::new(line)
        .spacing(4.0)
        .main_axis_alignment(if mine {
            MainAxisAlignment::End
        } else {
            MainAxisAlignment::Start
        })
        .cross_axis_alignment(CrossAxisAlignment::Center);
    Container::new()
        .height(24.0)
        .padding(EdgeInsets::symmetric(4.0, 0.0))
        .child(Opacity::new(if shown { 1.0 } else { 0.0 }, line))
        .into()
}

/// Whether the last item already shows that something is happening.
fn busy(item: Option<&Item>) -> bool {
    match item {
        Some(Item::Assistant { text, .. } | Item::Reasoning { text, .. }) => !text.is_empty(),
        Some(Item::Tool(call)) => call.status == ToolStatus::Running,
        _ => false,
    }
}

/// Whether the Tool calls in chat setting leaves an entry out. Work that is
/// still running shows, so a long command does not look like a stall.
fn hidden(cx: &Context<'_>, item: &Item, live: bool) -> bool {
    match (item, cx.tools) {
        (_, ToolCallVisibility::ShowAll) => false,
        (Item::Tool(call), ToolCallVisibility::HideSuccessful) => {
            call.status == ToolStatus::Completed
        }
        (Item::Reasoning { .. }, ToolCallVisibility::HideSuccessful) => !live,
        (Item::Tool(_) | Item::Reasoning { .. }, _) => true,
        // Zen keeps the answer, which is drawn apart from the work before it.
        (Item::Assistant { .. }, ToolCallVisibility::Zen) => live,
        _ => false,
    }
}

fn items(cx: &Context<'_>, items: &[Item], live: bool) -> Vec<Widget> {
    if cx.tools == ToolCallVisibility::ShowAll {
        return visible_items(cx, items, live);
    }
    let shown = items
        .iter()
        .filter(|item| !hidden(cx, item, live))
        .cloned()
        .collect::<Vec<_>>();
    visible_items(cx, &shown, live)
}

fn visible_items(cx: &Context<'_>, items: &[Item], live: bool) -> Vec<Widget> {
    let mut rows = Vec::new();
    let mut index = 0;
    while index < items.len() {
        let end = index
            + items[index..]
                .iter()
                .take_while(|item| matches!(item, Item::Tool(_) | Item::Reasoning { .. }))
                .count();
        if end > index {
            rows.extend(group(cx, &items[index..end], live && end == items.len()));
            index = end;
            continue;
        }
        match &items[index] {
            Item::Assistant { text, .. } => {
                let live = live && index + 1 == items.len();
                rows.push(chat_markdown_view::view(text, live, &cx.page()));
            }
            Item::Plan { id, markdown } => rows.push(plan(cx, id.as_str(), markdown)),
            Item::Todos { steps } => rows.push(todos(cx, index, steps)),
            Item::Steer { text } => rows.push(steer(text)),
            Item::Notice { level, text } => rows.push(notice(*level, text)),
            Item::Tool(_) | Item::Reasoning { .. } => unreachable!("grouped above"),
        }
        index += 1;
    }
    rows
}

/// Consecutive tool calls and thoughts read as one line until opened.
fn group(cx: &Context<'_>, entries: &[Item], live: bool) -> Vec<Widget> {
    let id = match &entries[0] {
        Item::Tool(call) => call.id.as_str(),
        Item::Reasoning { id, .. } => id.as_str(),
        _ => unreachable!("a group holds tools and thoughts"),
    };
    // A tool that ran alone needs no summary.
    if let [Item::Tool(call)] = entries
        && !live
    {
        return vec![tool_row(cx, call)];
    }
    let key = format!("group:{id}");
    let open = cx.chat.toggled(cx.thread, cx.exchange, &key);
    let failed = entries
        .iter()
        .any(|item| matches!(item, Item::Tool(call) if call.status == ToolStatus::Failed));
    let (glyph, label) = match entries.last() {
        Some(Item::Tool(call)) if live => (tool_icon(call.kind), live_label(call, cx.root)),
        Some(Item::Reasoning { text, .. }) if live => ("brain", one_line(text, "Thinking")),
        _ => (summary_icon(entries), summary(entries)),
    };
    let mut rows = vec![disclosure(cx, &key, glyph, &label, failed, open)];
    if open {
        rows.extend(entries.iter().map(|entry| {
            let row = match entry {
                Item::Tool(call) => tool_row(cx, call),
                Item::Reasoning { text, .. } => Text::new(text.trim())
                    .style(css_text(13.0, 20.0).color(muted_color()))
                    .into(),
                _ => unreachable!("a group holds tools and thoughts"),
            };
            Container::new()
                .padding(EdgeInsets::only(30.0, 0.0, 0.0, 0.0))
                .child(row)
                .into()
        }));
    }
    rows
}

fn tool_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Command => "terminal",
        ToolKind::Edit => "square-pen",
        ToolKind::Read => "eye",
        ToolKind::CodeSearch => "search",
        ToolKind::WebSearch => "globe",
        ToolKind::Agent => "bot",
        ToolKind::Mcp | ToolKind::Other => "wrench",
    }
}

fn tools(entries: &[Item]) -> impl Iterator<Item = &ToolCall> {
    entries.iter().filter_map(|item| match item {
        Item::Tool(call) => Some(call),
        _ => None,
    })
}

fn summary_icon(entries: &[Item]) -> &'static str {
    let mut kinds = tools(entries).map(|call| tool_icon(call.kind));
    match kinds.next() {
        None => "brain",
        Some(first) if kinds.all(|kind| kind == first) => first,
        Some(_) => "hammer",
    }
}

/// "Ran 2 commands and read 1 file": at most two clauses, commands and
/// edits first, then a count of the rest (summarizeToolGroup).
fn summary(entries: &[Item]) -> String {
    let mut groups: Vec<(ToolKind, Vec<&ToolCall>)> = Vec::new();
    for call in tools(entries) {
        let kind = match call.kind {
            ToolKind::Mcp | ToolKind::Agent => ToolKind::Other,
            kind => kind,
        };
        match groups.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, calls)) => calls.push(call),
            None => groups.push((kind, vec![call])),
        }
    }
    if groups.is_empty() {
        return match entries.len() {
            1 => "Thought".into(),
            count => format!("Thought (×{count})"),
        };
    }
    let priority = |kind: ToolKind| match kind {
        ToolKind::Command | ToolKind::Edit => 0,
        ToolKind::Other => 2,
        _ => 1,
    };
    let mut order = (0..groups.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| (priority(groups[index].0), index));
    order.truncate(2);
    order.sort_unstable();
    let total = groups.iter().map(|(_, calls)| calls.len()).sum::<usize>();
    let shown = order
        .iter()
        .map(|&index| groups[index].1.len())
        .sum::<usize>();
    let mut clauses = order
        .iter()
        .map(|&index| clause(groups[index].0, &groups[index].1))
        .collect::<Vec<_>>();
    match total - shown {
        0 => {}
        1 => clauses.push("Performed 1 other action".into()),
        rest => clauses.push(format!("Performed {rest} other actions")),
    }
    for clause in clauses.iter_mut().skip(1) {
        clause[..1].make_ascii_lowercase();
    }
    match clauses.as_slice() {
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [most @ .., last] => format!("{}, and {last}", most.join(", ")),
        [] => String::new(),
    }
}

fn clause(kind: ToolKind, calls: &[&ToolCall]) -> String {
    let count = if kind == ToolKind::Edit {
        let files = calls
            .iter()
            .flat_map(|call| &call.files)
            .collect::<std::collections::BTreeSet<_>>();
        files.len() + calls.iter().filter(|call| call.files.is_empty()).count()
    } else {
        calls.len()
    };
    let plural = if count == 1 { "" } else { "s" };
    match kind {
        ToolKind::Command => format!("Ran {count} command{plural}"),
        ToolKind::Edit => format!("Changed {count} file{plural}"),
        ToolKind::Read => format!("Read {count} file{plural}"),
        ToolKind::CodeSearch => format!("Searched code {count} time{plural}"),
        ToolKind::WebSearch => format!("Searched the web {count} time{plural}"),
        ToolKind::Agent | ToolKind::Mcp | ToolKind::Other => {
            format!("Used {count} tool{plural}")
        }
    }
}

fn relative(path: &str, root: Option<&Path>) -> String {
    root.and_then(|root| Path::new(path).strip_prefix(root).ok())
        .map_or_else(|| path.to_owned(), |path| path.display().to_string())
}

fn one_line(text: &str, empty: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return empty.into();
    }
    // One visible line never needs more, and shaping a long one is slow.
    line.chars().take(400).collect()
}

fn live_label(call: &ToolCall, root: Option<&Path>) -> String {
    if call.kind == ToolKind::Command {
        let program = call
            .detail
            .split_whitespace()
            .find(|word| !word.contains('=') && !["sudo", "env"].contains(word))
            .map(|word| word.rsplit('/').next().unwrap_or(word));
        let verb = match call.status {
            ToolStatus::Running => "Running",
            ToolStatus::Completed => "Ran",
            ToolStatus::Failed => "Failed",
            ToolStatus::Declined => "Declined",
            ToolStatus::Stopped => "Stopped",
        };
        return format!("{verb} {}", program.unwrap_or("command"));
    }
    entry_label(call, root)
}

fn entry_label(call: &ToolCall, root: Option<&Path>) -> String {
    let detail = one_line(&call.detail, "");
    match call.kind {
        ToolKind::Read if detail.is_empty() => "Read file".into(),
        ToolKind::Read => format!("Read {}", relative(&detail, root)),
        ToolKind::Edit => match call.files.as_slice() {
            [] => call.name.clone(),
            [one] => relative(one, root),
            [first, rest @ ..] => format!("{} +{} more", relative(first, root), rest.len()),
        },
        ToolKind::CodeSearch if !detail.is_empty() => format!("Searched for {detail}"),
        _ if detail.is_empty() => call.name.clone(),
        _ => detail,
    }
}

fn row_text(label: &str, color: Color) -> Widget {
    Text::new(label)
        .style(css_text(14.0, 22.75).color(color))
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

fn log_row(glyph: &str, label: &str, color: Color, trailing: Option<Widget>) -> Widget {
    let mut line = vec![
        SizedBox::new()
            .width(24.0)
            .height(24.0)
            .child(Center::new(icon(glyph, 16.0, muted_color())))
            .into(),
        Flexible::new(row_text(label, color)).into(),
    ];
    line.extend(trailing);
    Container::new()
        .height(24.0)
        .child(
            Row::new(line)
                .spacing(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

fn pressable(label: &str, expanded: bool, child: Widget, press: impl Fn() + 'static) -> Widget {
    let surface = ActionSurface::with_child(child)
        .label(label)
        .mouse_cursor(incular::widgets::MouseCursor::Click)
        .interaction_controller(ActionInteractionController::new())
        .policy(ActionPolicy {
            feedback_enabled: false,
            ..ActionPolicy::default()
        })
        .on_press(press);
    Widget::from(surface).semantics(
        incular::widgets::internal::ExplicitSemantics::new(SemanticRole::Button)
            .label(label)
            .state(SemanticState {
                enabled: true,
                focusable: true,
                expanded: Some(expanded),
                ..SemanticState::default()
            })
            .actions([SemanticActionKind::Focus, SemanticActionKind::Activate]),
    )
}

fn disclosure(
    cx: &Context<'_>,
    key: &str,
    glyph: &str,
    label: &str,
    failed: bool,
    open: bool,
) -> Widget {
    let mut trailing = Vec::new();
    if failed {
        trailing.push(icon("x", 12.0, destructive_color()));
    }
    trailing.push(icon(
        if open {
            "chevron-down"
        } else {
            "chevron-right"
        },
        14.0,
        muted_color(),
    ));
    let row = log_row(
        glyph,
        label,
        secondary_color(),
        Some(
            Row::new(trailing)
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .into(),
        ),
    );
    let (chat, thread, exchange, key) = (cx.chat.clone(), cx.thread, cx.exchange, key.to_owned());
    let label = if failed {
        format!("{label}, tool call failed")
    } else {
        label.to_owned()
    };
    pressable(&label, open, row, move || {
        chat.toggle(thread, exchange, &key)
    })
}

fn tool_row(cx: &Context<'_>, call: &ToolCall) -> Widget {
    let key = format!("tool:{}", call.id.as_str());
    let open = cx.chat.toggled(cx.thread, cx.exchange, &key);
    let row = disclosure(
        cx,
        &key,
        tool_icon(call.kind),
        &entry_label(call, cx.root),
        matches!(call.status, ToolStatus::Failed | ToolStatus::Declined),
        open,
    );
    if !open {
        return row;
    }
    let mut body = call.detail.trim().to_owned();
    if !call.output.trim().is_empty() {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(call.output.trim_end());
    }
    if body.is_empty() {
        body = match call.status {
            ToolStatus::Running => "Still running",
            ToolStatus::Declined => "Declined",
            ToolStatus::Stopped => "Stopped",
            _ => "No output",
        }
        .into();
    }
    let detail = Container::new()
        .padding(EdgeInsets::only(30.0, 4.0, 0.0, 6.0))
        .child(
            Container::new()
                .constraints(Constraints::new(0.0, f32::INFINITY, 0.0, 288.0))
                .padding(EdgeInsets::all(10.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(244, 244, 245, 255))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(SingleChildScrollView::new(
                    Text::new(body).style(
                        css_text(12.0, 18.0)
                            .font_family(crate::typography::code_family())
                            .color(ink_color()),
                    ),
                )),
        );
    Column::new([row, detail.into()])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn ruled(child: Widget) -> Widget {
    Container::new()
        .padding(EdgeInsets::from_ltrb(4.0, 4.0, 4.0, 8.0))
        .decoration(
            BoxDecoration::new().directional_border(BorderDirectional::only(
                BorderSide::NONE,
                BorderSide::NONE,
                BorderSide::NONE,
                BorderSide::solid(
                    Color {
                        alpha: 153,
                        ..rule_color()
                    },
                    1.0,
                ),
            )),
        )
        .child(child)
        .into()
}

fn status_line(label: &str) -> Widget {
    ruled(row_text(label, muted_color()))
}

fn fold(cx: &Context<'_>, label: &str, open: bool) -> Widget {
    let row = Row::new([
        row_text(label, muted_color()),
        icon(
            if open {
                "chevron-down"
            } else {
                "chevron-right"
            },
            14.0,
            muted_color(),
        ),
    ])
    .spacing(4.0)
    .cross_axis_alignment(CrossAxisAlignment::Center);
    let (chat, thread, exchange) = (cx.chat.clone(), cx.thread, cx.exchange);
    pressable(label, open, ruled(row.into()), move || {
        chat.toggle(thread, exchange, "work");
    })
}

pub fn duration(millis: u64) -> String {
    let seconds = millis / 1000;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds}s"),
        (0, minutes, seconds) => format!("{minutes}m {seconds}s"),
        (hours, minutes, _) => format!("{hours}h {minutes}m"),
    }
}

fn notice(level: NoticeLevel, text: &str) -> Widget {
    let (glyph, color) = match level {
        NoticeLevel::Info => ("zap", muted_color()),
        NoticeLevel::Warning => ("circle-alert", warning_color()),
        NoticeLevel::Error => ("circle-alert", destructive_color()),
    };
    log_row(glyph, &one_line(text, ""), color, None)
}

fn error_banner(message: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::symmetric(12.0, 10.0))
        .decoration(
            BoxDecoration::new()
                .color(Color {
                    alpha: 10,
                    ..destructive_color()
                })
                .border(Border::new(
                    1.0,
                    Color {
                        alpha: 82,
                        ..destructive_color()
                    },
                ))
                .border_radius(BorderRadius::circular(10.0)),
        )
        .child(
            Row::new([
                icon("circle-alert", 16.0, destructive_color()),
                Expanded::new(Text::new(message).style(css_text(14.0, 20.0).color(ink_color())))
                    .into(),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Start),
        )
        .into()
}

fn steer(text: &str) -> Widget {
    Align::new(
        Alignment::CENTER_RIGHT,
        Container::new()
            .padding(EdgeInsets::symmetric(12.0, 8.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(244, 244, 245, 255))
                    .border_radius(BorderRadius::circular(16.0)),
            )
            .child(Text::new(text).style(css_text(14.0, 22.75).color(ink_color()))),
    )
    .height_factor(1.0)
    .into()
}

/// One quiet row that opens to every step.
fn todos(cx: &Context<'_>, index: usize, steps: &[Todo]) -> Widget {
    let key = format!("todos:{index}");
    let open = cx.chat.toggled(cx.thread, cx.exchange, &key);
    let row = disclosure(cx, &key, "list-todo", &todo_label(steps), false, open);
    if !open {
        return row;
    }
    Column::new([row, space_above(todo_card(steps))])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn todo_label(steps: &[Todo]) -> String {
    let done = steps
        .iter()
        .filter(|step| step.state == TodoState::Completed)
        .count();
    let current = [TodoState::InProgress, TodoState::Pending]
        .iter()
        .find_map(|state| steps.iter().find(|step| step.state == *state));
    match current {
        Some(step) => format!("Tasks {done}/{} · {}", steps.len(), step.text),
        None => format!("Tasks {done}/{}", steps.len()),
    }
}

fn space_above(child: Widget) -> Widget {
    Container::new()
        .padding(EdgeInsets::only(30.0, 6.0, 0.0, 4.0))
        .child(child)
        .into()
}

fn todo_card(steps: &[Todo]) -> Widget {
    let rows = steps
        .iter()
        .map(|step| {
            let mut style = css_text(14.0, 20.0).color(match step.state {
                TodoState::Completed => muted_color(),
                _ => ink_color(),
            });
            if step.state == TodoState::InProgress {
                style = style.font_weight(FontWeight::W500);
            }
            if step.state == TodoState::Completed {
                style = style.decoration(TextDecoration::LINE_THROUGH);
            }
            Row::new([
                Container::new()
                    .padding(EdgeInsets::only(0.0, 3.0, 0.0, 0.0))
                    .child(checkbox(step.state == TodoState::Completed))
                    .into(),
                Widget::from(Expanded::new(Text::new(&step.text).style(style))),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .into()
        })
        .collect();
    card(rows, 12.0)
}

fn card(rows: Vec<Widget>, padding: f32) -> Widget {
    Container::new()
        .padding(EdgeInsets::all(padding))
        .decoration(
            BoxDecoration::new()
                .color(white_color())
                .border(Border::new(
                    1.0,
                    Color {
                        alpha: 204,
                        ..rule_color()
                    },
                ))
                .border_radius(BorderRadius::circular(16.0)),
        )
        .child(
            Column::new(rows)
                .spacing(8.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

/// The first heading names the plan and is not repeated in its body.
fn plan_parts(markdown: &str) -> (&str, &str) {
    let text = markdown.trim_start();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    match first.trim_start_matches('#') {
        title if title.len() < first.len() && title.starts_with(' ') => {
            (title.trim(), rest.trim_start())
        }
        _ => ("Proposed plan", text),
    }
}

fn plan(cx: &Context<'_>, id: &str, markdown: &str) -> Widget {
    const COLLAPSED_LINES: usize = 20;
    let (title, body) = plan_parts(markdown);
    let key = format!("plan:{id}");
    let expanded = cx.chat.toggled(cx.thread, cx.exchange, &key);
    let long = body.lines().count() > COLLAPSED_LINES;
    let shown = if long && !expanded {
        body.lines()
            .take(COLLAPSED_LINES)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        body.to_owned()
    };
    let badge = Container::new()
        .padding(EdgeInsets::symmetric(6.0, 1.0))
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(244, 244, 245, 255))
                .border_radius(BorderRadius::circular(4.0)),
        )
        .child(
            Text::new("Plan").style(
                css_text(12.0, 16.0)
                    .font_weight(FontWeight::W500)
                    .color(ink_color()),
            ),
        );
    let (clipboard, copied) = (cx.clipboard.clone(), markdown.to_owned());
    let mut rows = vec![
        Row::new([
            badge.into(),
            Expanded::new(
                Text::new(title)
                    .style(
                        css_text(14.0, 20.0)
                            .font_weight(FontWeight::W500)
                            .color(ink_color()),
                    )
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis),
            )
            .into(),
            Widget::from(
                Button::with_child("Copy to clipboard", icon("copy", 14.0, muted_color()))
                    .style(
                        ButtonStyle::new()
                            .fixed_size(Size::new(24.0, 24.0))
                            .padding(EdgeInsets::ZERO)
                            .border_radius(6.0),
                    )
                    .on_click(move || clipboard.write(copied.clone())),
            ),
        ])
        .spacing(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
        chat_markdown_view::view(&shown, false, &cx.page()),
    ];
    if long {
        let (chat, thread, exchange) = (cx.chat.clone(), cx.thread, cx.exchange);
        rows.push(
            Center::new(
                Button::new(if expanded {
                    "Collapse plan"
                } else {
                    "Expand plan"
                })
                .style(ButtonStyle::new().height(28.0))
                .on_click(move || chat.toggle(thread, exchange, &key)),
            )
            .height_factor(1.0)
            .into(),
        );
    }
    card(rows, 20.0)
}

/// The less common answers to an approval, in a small menu.
fn more(cx: &Context<'_>, approval: &Approval) -> Widget {
    let menu = MenuController::new();
    let open = Button::with_child(
        "More approval options",
        Text::new("More")
            .style(
                css_text(12.0, 16.0)
                    .font_weight(FontWeight::W500)
                    .color(muted_color()),
            )
            .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .background(Color::TRANSPARENT)
            .height(24.0)
            .padding(EdgeInsets::symmetric(6.0, 0.0))
            .border_radius(6.0),
    )
    .on_click(crate::popover::toggle(&menu));
    let (chat, thread, request) = (cx.chat.clone(), cx.thread, approval.request.clone());
    crate::popover::panel(
        &menu.clone(),
        Size::new(200.0, 66.0),
        open.into(),
        move || {
            let choice = |label: &str, decision: Decision| -> Widget {
                let (chat, request, menu) = (chat.clone(), request.clone(), menu.clone());
                Button::new(label)
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(Color::TRANSPARENT)
                            .height(28.0)
                            .padding(EdgeInsets::symmetric(8.0, 0.0))
                            .alignment(Alignment::CENTER_LEFT)
                            .text_style(css_text(13.0, 18.0)),
                    )
                    .on_click(move || {
                        menu.close();
                        chat.decide(thread, &request, decision);
                    })
                    .into()
            };
            Container::new()
                .padding(EdgeInsets::all(4.0))
                .child(
                    Column::new([
                        choice("Cancel", Decision::Cancel),
                        choice("Always allow this session", Decision::ApproveForSession),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into()
        },
    )
}

fn approval_row(cx: &Context<'_>, approval: &Approval) -> Widget {
    let glyph = match approval.kind {
        ApprovalKind::Command => "terminal",
        ApprovalKind::FileChange => "square-pen",
        ApprovalKind::FileRead => "eye",
        ApprovalKind::Permission => "wrench",
    };
    let detail = if approval.detail.trim().is_empty() {
        approval.kind.label()
    } else {
        approval.detail.trim()
    };
    let mut body: Vec<Widget> = vec![
        Text::new(detail)
            .style(
                css_text(12.0, 20.0)
                    .font_family(crate::typography::code_family())
                    .color(ink_color()),
            )
            .max_lines(Some(8))
            .overflow(TextOverflow::Ellipsis)
            .into(),
    ];
    if let Some(reason) = &approval.reason {
        body.push(
            Text::new(reason)
                .style(css_text(12.0, 18.0).color(muted_color()))
                .into(),
        );
    }
    let action = |label: &str, decision: Decision, strong: bool| -> Widget {
        let (chat, thread, request) = (cx.chat.clone(), cx.thread, approval.request.clone());
        Button::new(label)
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .height(24.0)
                    .padding(EdgeInsets::symmetric(6.0, 0.0))
                    .border_radius(6.0)
                    .foreground(if strong { ink_color() } else { muted_color() })
                    .text_style(css_text(12.0, 16.0).font_weight(if strong {
                        FontWeight::W600
                    } else {
                        FontWeight::W500
                    })),
            )
            .on_click(move || chat.decide(thread, &request, decision))
            .into()
    };
    body.push(
        Row::new([
            Container::new()
                .height(24.0)
                .child(
                    Row::new([
                        icon("shield", 12.0, warning_color()),
                        Text::new("Waiting for approval")
                            .style(css_text(12.0, 16.0).color(warning_color()))
                            .into(),
                    ])
                    .spacing(4.0)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into(),
            Text::new("·")
                .style(css_text(12.0, 24.0).color(muted_color()))
                .into(),
            action("Decline", Decision::Decline, false),
            action("Approve", Decision::Approve, true),
            more(cx, approval),
        ])
        .spacing(4.0)
        .main_axis_size(MainAxisSize::Min)
        .into(),
    );
    Row::new([
        SizedBox::new()
            .width(24.0)
            .height(20.0)
            .child(Center::new(icon(glyph, 16.0, muted_color())))
            .into(),
        Widget::from(Expanded::new(
            Column::new(body)
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Start),
        )),
    ])
    .spacing(6.0)
    .cross_axis_alignment(CrossAxisAlignment::Start)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler::agent::ItemId;

    fn call(kind: ToolKind, detail: &str, files: &[&str]) -> Item {
        Item::Tool(ToolCall {
            id: ItemId::new(detail),
            kind,
            name: "Tool".into(),
            detail: detail.into(),
            files: files.iter().map(|file| (*file).to_owned()).collect(),
            output: String::new(),
            status: ToolStatus::Completed,
        })
    }

    #[test]
    fn groups_are_summarized_with_the_reference_wording() {
        let command = || call(ToolKind::Command, "ls", &[]);
        let read = || call(ToolKind::Read, "a", &[]);
        let thought = Item::Reasoning {
            id: ItemId::new("r"),
            text: "Hmm".into(),
        };
        assert_eq!(summary(&[command()]), "Ran 1 command");
        assert_eq!(
            summary(&[read(), thought.clone(), command(), command()]),
            "Read 1 file and ran 2 commands"
        );
        assert_eq!(
            summary(&[
                call(ToolKind::Edit, "a", &["a", "b"]),
                call(ToolKind::Edit, "a", &["a"]),
                read(),
                call(ToolKind::WebSearch, "q", &[]),
                command(),
            ]),
            "Changed 2 files, ran 1 command, and performed 2 other actions"
        );
        assert_eq!(summary(std::slice::from_ref(&thought)), "Thought");
        assert_eq!(summary(&[thought.clone(), thought]), "Thought (×2)");
    }

    #[test]
    fn labels_shorten_paths_and_name_the_running_program() {
        let root = Some(Path::new("/work"));
        let Item::Tool(read) = call(ToolKind::Read, "/work/src/a.rs", &[]) else {
            unreachable!()
        };
        assert_eq!(entry_label(&read, root), "Read src/a.rs");
        let Item::Tool(mut run) = call(ToolKind::Command, "RUST_LOG=1 /usr/bin/cargo test", &[])
        else {
            unreachable!()
        };
        run.status = ToolStatus::Running;
        assert_eq!(live_label(&run, root), "Running cargo");
        assert_eq!(duration(61_500), "1m 1s");
        assert_eq!(duration(3_720_000), "1h 2m");
    }

    #[test]
    fn a_plan_heading_becomes_its_title() {
        assert_eq!(plan_parts("# Fix it\n\n1. a"), ("Fix it", "1. a"));
        assert_eq!(plan_parts("#hashtag"), ("Proposed plan", "#hashtag"));
    }
}
