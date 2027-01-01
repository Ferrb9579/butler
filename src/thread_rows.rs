//! The sidebar's thread rows, shelves, row menu and project filter.
//! Pinned T3 SidebarThreadRow.tsx, SidebarListMarkers.tsx, Sidebar.tsx and
//! threadActionMenu.logic.ts.

use crate::{
    agent_chat::Activity,
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    popover, project_icon_view,
    settings_icons::icon,
    thread_list::Row as Thread,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::places::{self, Move, Section, Span};
use incular::{
    core::SECONDARY_POINTER_BUTTON,
    prelude::*,
    runtime::BuildContext,
    widgets::{
        HitTestBehavior, KeyboardListener, Listener, MenuController, MouseRegion, RawMenuAnchor,
    },
};
use jiff::Zoned;
use std::{cell::Cell, collections::HashMap, path::PathBuf, rc::Rc};
use uuid::Uuid;

const MENU_ROW: f32 = 28.0;
const MENU_WIDTH: f32 = 208.0;

/// What a row can ask for.
#[derive(Clone)]
pub struct Actions {
    pub arrange: Rc<dyn Fn(Uuid, Move)>,
    pub archive: Rc<dyn Fn(Uuid)>,
    /// Asks first, unless the user turned that off.
    pub delete: Rc<dyn Fn(Uuid)>,
    pub retitle: Rc<dyn Fn(Uuid)>,
    /// Its folder, for copying.
    pub folder: Rc<dyn Fn(Uuid) -> Option<PathBuf>>,
    pub copy: Rc<dyn Fn(String)>,
    pub project_settings: Rc<dyn Fn()>,
    pub rename: Rc<dyn Fn(Uuid, &str)>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Page {
    Main,
    Snooze,
    Settling,
    Copy,
    /// A date and time, or a length, that the user types.
    Custom,
}

/// Sidebar state that outlives a rebuild.
#[derive(Clone)]
pub struct Shelves {
    hovered: Signal<Option<Uuid>>,
    /// The page shown by the open row menu.
    page: Signal<Page>,
    snoozed_open: Signal<bool>,
    settled_open: Signal<bool>,
    filter: Signal<Option<Filter>>,
    filter_menu: MenuController,
    minute: Signal<u64>,
    ticking: Rc<Cell<bool>>,
    icons: project_icon_view::Icons,
    custom: Custom,
}

/// The form behind "Custom…" in the snooze menu.
#[derive(Clone)]
struct Custom {
    /// A length instead of a date and time.
    length: Signal<bool>,
    date: TextEditingController,
    time: TextEditingController,
    amount: TextEditingController,
    span: Signal<Span>,
    wrong: Signal<bool>,
}

impl Default for Custom {
    fn default() -> Self {
        Self {
            length: Signal::new(false),
            date: TextEditingController::new(),
            time: TextEditingController::new(),
            amount: TextEditingController::new(),
            span: Signal::new(Span::default()),
            wrong: Signal::new(false),
        }
    }
}

/// The one project whose threads are listed. `None` inside is "No project".
type Filter = Option<PathBuf>;

impl Default for Shelves {
    fn default() -> Self {
        Self {
            hovered: Signal::new(None),
            page: Signal::new(Page::Main),
            snoozed_open: Signal::new(false),
            settled_open: Signal::new(false),
            filter: Signal::new(None),
            custom: Custom::default(),
            filter_menu: MenuController::new(),
            minute: Signal::new(0),
            ticking: Rc::new(Cell::new(false)),
            icons: project_icon_view::Icons::default(),
        }
    }
}

/// One frame's view of the shelves.
#[derive(Clone)]
pub struct Shown {
    shelves: Shelves,
    icons: HashMap<PathBuf, incular::image::ImageHandle>,
    actions: Actions,
    current: Option<Uuid>,
    now: u64,
    /// Without anything new for this long, threads settle themselves.
    idle: Option<u64>,
}

impl Shelves {
    /// Ages and snoozes are read against the clock, once a minute.
    pub fn poll(
        &self,
        cx: &BuildContext,
        threads: &[Thread],
        current: Option<Uuid>,
        actions: Actions,
        idle: Option<u64>,
    ) -> Shown {
        self.minute.get();
        if !threads.is_empty() && !self.ticking.replace(true) {
            let shelves = self.clone();
            let wait = places::until_next_minute(&Zoned::now());
            cx.spawn_into(incular::runtime::sleep(wait), move |_, _| {
                shelves.ticking.set(false);
                shelves.minute.set(shelves.minute.get().wrapping_add(1));
            });
        }
        Shown {
            shelves: self.clone(),
            icons: self.icons.poll(cx, threads.iter().filter_map(Thread::root)),
            actions,
            current,
            now: places::now_millis(),
            idle,
        }
    }
}

impl Shown {
    /// The cards above the shelves, in the order shown.
    pub fn order(&self, threads: &[Thread]) -> Vec<Uuid> {
        let filter = self.shelves.filter.get();
        let (mut pinned, mut active) = (Vec::new(), Vec::new());
        for thread in threads.iter().filter(|thread| {
            filter
                .as_ref()
                .is_none_or(|root| thread.root() == root.as_ref())
        }) {
            let place = thread.thread.place;
            match place.section(thread.thread.changed_at_millis, self.now, self.idle) {
                Section::Pinned => pinned.push((place.pinned_at, thread.id())),
                Section::Active => active.push(thread.id()),
                Section::Snoozed { .. } | Section::Settled { .. } => {}
            }
        }
        pinned.sort_by_key(|(at, _)| *at);
        pinned.into_iter().map(|(_, id)| id).chain(active).collect()
    }

    /// Rows in T3's order: pinned and active above, the shelves at the foot.
    /// `row` turns a thread's content into its finished control.
    pub fn list(
        &self,
        threads: &[Thread],
        activity: impl Fn(Uuid) -> Option<Activity>,
        row: impl Fn(&Thread, Widget, f32) -> Widget,
    ) -> Widget {
        let filter = self.shelves.filter.get();
        let threads = threads
            .iter()
            .filter(|thread| {
                filter
                    .as_ref()
                    .is_none_or(|root| thread.root() == root.as_ref())
            })
            .collect::<Vec<_>>();
        let (mut pinned, mut active, mut snoozed, mut settled) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for thread in threads {
            let section =
                thread
                    .thread
                    .place
                    .section(thread.thread.changed_at_millis, self.now, self.idle);
            match section {
                Section::Pinned => pinned.push(thread),
                Section::Active => active.push(thread),
                Section::Snoozed { until } => snoozed.push((until, thread)),
                Section::Settled { at } => settled.push((at, thread)),
            }
        }
        pinned.sort_by_key(|thread| thread.thread.place.pinned_at);
        snoozed.sort_by_key(|(until, _)| *until);
        settled.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut top = pinned
            .iter()
            .chain(&active)
            .map(|thread| {
                let card = self.card(thread, activity(thread.id()));
                self.finish(thread, row(thread, card, 60.0), 60.0)
            })
            .collect::<Vec<Widget>>();
        if top.is_empty() && snoozed.is_empty() {
            top.push(
                Container::new()
                    .padding(EdgeInsets::symmetric(8.0, 24.0))
                    .alignment(Alignment::CENTER)
                    .child(text(
                        "No threads yet",
                        12.0,
                        FontWeight::W400,
                        muted_color(),
                    ))
                    .into(),
            );
        }
        let mut foot = Vec::new();
        if !snoozed.is_empty() {
            let open = self.shelves.snoozed_open.clone();
            foot.push(shelf("Snoozed", snoozed.len(), &open));
            if open.get() {
                foot.extend(snoozed.iter().map(|(until, thread)| {
                    let card = self.slim(thread, &places::wakes_in(*until, self.now));
                    self.finish(thread, row(thread, card, 36.0), 36.0)
                }));
            }
        }
        let open = self.shelves.settled_open.clone();
        foot.push(shelf("Settled", settled.len(), &open));
        if open.get() {
            foot.extend(settled.iter().map(|(at, thread)| {
                let card = self.slim(thread, &places::age(*at, self.now));
                self.finish(thread, row(thread, card, 36.0), 36.0)
            }));
        }
        LayoutBuilder::new(move |_, constraints| {
            let column = |rows: &[Widget]| {
                Column::new(rows.to_vec())
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
            };
            // The shelves sit at the foot of a short list and follow a long one.
            SingleChildScrollView::new(ConstrainedBox::new(
                Constraints::new(
                    0.0,
                    constraints.max_width(),
                    constraints.max_height(),
                    f32::INFINITY,
                ),
                Container::new()
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .child(
                        Column::new([Widget::from(column(&top)), column(&foot).into()])
                            .main_axis_alignment(MainAxisAlignment::SpaceBetween)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    ),
            ))
            .into()
        })
        .into()
    }

    /// Two lines: the project with a time or status, then the title.
    fn card(&self, thread: &Thread, activity: Option<Activity>) -> Widget {
        let woke = thread.thread.place.woke(self.now) && self.current != Some(thread.id());
        let activity = activity.or(thread.thread.place.unread.then_some(Activity::Completed));
        let status = match (activity, woke) {
            (Some(activity), _) => {
                let (words, mark, ink) = status(activity);
                status_mark(words, mark, ink)
            }
            (None, true) => status_mark("Woke", "alarm-clock", warning()),
            (None, false) => text(
                &places::age(thread.thread.changed_at_millis, self.now),
                12.0,
                FontWeight::W400,
                muted_color(),
            ),
        };
        let recedes = matches!(
            activity,
            Some(Activity::Working | Activity::PendingApproval)
        );
        let mut first = vec![
            self.mark(thread),
            Expanded::new(text(&thread.project, 12.0, FontWeight::W400, muted_color())).into(),
        ];
        if thread.thread.place.pinned_at.is_some() {
            first.insert(1, icon("pin", 12.0, muted_color()));
        }
        // The hover controls take the status's place.
        let (hovered, id) = (self.shelves.hovered.clone(), thread.id());
        first.push(
            Builder::new(move |_| {
                Opacity::new(
                    if hovered.get() == Some(id) { 0.0 } else { 1.0 },
                    status.clone(),
                )
                .into()
            })
            .into(),
        );
        Column::new([
            Widget::from(
                SizedBox::new().height(20.0).child(
                    Row::new(first)
                        .spacing(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
            ),
            SizedBox::new().height(4.0).into(),
            text(
                thread.title(),
                14.0,
                FontWeight::W500,
                if recedes && self.current != Some(id) {
                    muted_color()
                } else {
                    ink_color()
                },
            ),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    /// One line, for a thread on a shelf.
    fn slim(&self, thread: &Thread, when: &str) -> Widget {
        let (hovered, id) = (self.shelves.hovered.clone(), thread.id());
        let when = text(when, 12.0, FontWeight::W400, muted_color());
        Row::new([
            self.mark(thread),
            Expanded::new(text(thread.title(), 14.0, FontWeight::W400, muted_color())).into(),
            Builder::new(move |_| {
                Opacity::new(
                    if hovered.get() == Some(id) { 0.0 } else { 1.0 },
                    when.clone(),
                )
                .into()
            })
            .into(),
        ])
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into()
    }

    fn mark(&self, thread: &Thread) -> Widget {
        match thread.root() {
            Some(root) => {
                project_icon_view::project_mark(&thread.project, self.icons.get(root), 16.0)
            }
            None => icon("message-square-dashed", 16.0, muted_color()),
        }
    }

    /// Add the hover controls and the row menu.
    fn finish(&self, thread: &Thread, row: Widget, height: f32) -> Widget {
        let id = thread.id();
        let menu = MenuController::new();
        let controls = {
            let (shown, menu, hovered) = (self.clone(), menu.clone(), self.shelves.hovered.clone());
            let section =
                thread
                    .thread
                    .place
                    .section(thread.thread.changed_at_millis, self.now, self.idle);
            Builder::new(move |_| {
                if hovered.get() == Some(id) {
                    shown.controls(id, section, &menu)
                } else {
                    SizedBox::shrink().into()
                }
            })
        };
        let layers = Stack::new([
            Positioned::fill(row),
            Positioned::new(controls)
                .right(6.0)
                .top(if height > 40.0 { 8.0 } else { 6.0 }),
        ]);
        let (enter, exit) = (self.shelves.hovered.clone(), self.shelves.hovered.clone());
        let hover = MouseRegion::new(SizedBox::new().height(height).child(layers))
            .opaque(false)
            .on_enter(move |_| {
                enter.set(Some(id));
            })
            .on_exit(move |_| {
                if exit.get() == Some(id) {
                    exit.set(None);
                }
            });
        Container::new()
            .padding(EdgeInsets::symmetric(0.0, 2.0))
            .child(self.menu(thread, menu, hover.into()))
            .into()
    }

    fn controls(&self, id: Uuid, section: Section, menu: &MenuController) -> Widget {
        let arrange = self.actions.arrange.clone();
        let act = move |label: &str, mark: &str, words: Option<&str>, change: Move| {
            let arrange = arrange.clone();
            let mut line = vec![icon(mark, 14.0, muted_color())];
            line.extend(words.map(|words| text(words, 12.0, FontWeight::W400, muted_color())));
            control(label, line).on_click(move || arrange(id, change))
        };
        let last = match section {
            Section::Snoozed { .. } => act("Wake thread now", "alarm-clock-off", None, Move::Wake),
            Section::Settled { .. } => act("Un-settle thread", "undo-2", None, Move::Unsettle),
            Section::Pinned | Section::Active => {
                act("Settle thread", "check", Some("Settle"), Move::Settle)
            }
        };
        let mut row: Vec<Widget> = Vec::new();
        if matches!(section, Section::Pinned | Section::Active) {
            let (menu, page) = (menu.clone(), self.shelves.page.clone());
            row.push(
                control("Snooze thread", vec![icon("clock", 12.0, muted_color())])
                    .on_click(move || {
                        page.set(Page::Snooze);
                        menu.open(None);
                    })
                    .into(),
            );
        }
        row.push(last.into());
        Row::new(row).main_axis_size(MainAxisSize::Min).into()
    }

    fn menu(&self, thread: &Thread, menu: MenuController, row: Widget) -> Widget {
        let id = thread.id();
        let focus = FocusNode::new();
        let (by_key, keyed_page) = (menu.clone(), self.shelves.page.clone());
        let row = KeyboardListener::new(row)
            .include_semantics(false)
            .on_key(move |event| {
                let asked = event.state.is_down()
                    && (event.code == Code::ContextMenu
                        || event.code == Code::F10 && event.modifiers.shift());
                if asked {
                    keyed_page.set(Page::Main);
                    by_key.open(None);
                }
                asked
            });
        let (shown, item) = (self.clone(), thread.clone());
        let close = menu.clone();
        let page = self.shelves.page.clone();
        let popup = RawMenuAnchor::new(menu, move |_, layout| {
            let (shown, item, dismiss) = (shown.clone(), item.clone(), close.clone());
            let lines = match page.get() {
                Page::Main => shown.main_page(&item, &dismiss),
                Page::Snooze => shown.snooze_page(id, &dismiss),
                Page::Settling => shown.settling_page(&item, &dismiss),
                Page::Copy => shown.copy_page(id, &dismiss),
                Page::Custom => shown.custom_page(id, &dismiss),
            };
            let height = lines.iter().map(|(height, _)| height).sum::<f32>() + 10.0;
            let margin = 4.0;
            let position = layout.position.unwrap_or(Offset::new(
                layout.anchor_rect.size.width - MENU_WIDTH,
                30.0,
            ));
            let place = |start: f32, room: f32, size: f32| {
                start.clamp(margin, (room - size - margin).max(margin))
            };
            let x = place(
                layout.anchor_rect.origin.x + position.x,
                layout.overlay_size.width,
                MENU_WIDTH,
            );
            let y = place(
                layout.anchor_rect.origin.y + position.y,
                layout.overlay_size.height,
                height,
            );
            let outside = close.clone();
            let panel = Container::new()
                .width(MENU_WIDTH)
                .height(height)
                .padding(EdgeInsets::all(4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(white_color())
                        .border(Border::new(1.0, rule_color()))
                        .border_radius(BorderRadius::circular(8.0))
                        .box_shadow([BoxShadow::new(
                            Color::rgba(0, 0, 0, 26),
                            Offset::new(0.0, 8.0),
                            24.0,
                            -4.0,
                        )]),
                )
                .child(
                    Column::new(lines.into_iter().map(|(_, line)| line).collect::<Vec<_>>())
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                );
            let panel = TapRegion::new(panel)
                .group_id(layout.tap_region_group_id.clone())
                .on_tap_outside(move |_| outside.close());
            Stack::new([Positioned::new(panel).left(x).top(y).width(MENU_WIDTH)]).into()
        })
        .child(Focus::new(row).node(focus.clone()))
        .child_focus_node(focus)
        .builder({
            let page = self.shelves.page.clone();
            move |_, menu, row| {
                let (menu, page) = (menu.clone(), page.clone());
                Listener::new(row.expect("thread row"))
                    .behavior(HitTestBehavior::Opaque)
                    .on_pointer_down(move |event| {
                        if event.button == Some(SECONDARY_POINTER_BUTTON) {
                            page.set(Page::Main);
                            menu.open(Some(event.local_position));
                        }
                    })
                    .into()
            }
        });
        Widget::from(popup).with_key(format!("thread-context-{id}").as_str())
    }

    fn main_page(&self, thread: &Thread, menu: &MenuController) -> Vec<(f32, Widget)> {
        let id = thread.id();
        let section =
            thread
                .thread
                .place
                .section(thread.thread.changed_at_millis, self.now, self.idle);
        let arrange = |label: &str, mark: &str, change: Move| {
            let (arrange, close) = (self.actions.arrange.clone(), menu.clone());
            entry(label, mark, None, move || {
                close.close();
                arrange(id, change);
            })
        };
        let mut lines = vec![
            if thread.thread.place.pinned_at.is_some() {
                arrange("Unpin thread", "pin-off", Move::Unpin)
            } else {
                arrange("Pin thread", "pin", Move::Pin)
            },
            if matches!(section, Section::Settled { .. }) {
                arrange("Un-settle thread", "circle-check", Move::Unsettle)
            } else {
                arrange("Settle thread", "circle-check", Move::Settle)
            },
            if matches!(section, Section::Snoozed { .. }) {
                arrange("Wake thread", "clock", Move::Wake)
            } else {
                let page = self.shelves.page.clone();
                entry("Snooze", "clock", Some("chevron-right"), move || {
                    page.set(Page::Snooze);
                })
            },
            divider(),
        ];
        let (rename, close, title) = (
            self.actions.rename.clone(),
            menu.clone(),
            thread.title().to_owned(),
        );
        lines.push(entry("Rename thread", "pencil", None, move || {
            close.close();
            rename(id, &title);
        }));
        let (retitle, close) = (self.actions.retitle.clone(), menu.clone());
        lines.push(entry("Regenerate title", "refresh-cw", None, move || {
            close.close();
            retitle(id);
        }));
        lines.push(arrange("Mark unread", "mail-open", Move::Unread));
        let filter = self.shelves.filter.clone();
        let root = thread.root().cloned();
        let (label, next) = if filter.get().is_some() {
            ("Show all projects".to_owned(), None)
        } else {
            (format!("Filter by {}", thread.project), Some(root))
        };
        let close = menu.clone();
        lines.push(entry(&label, "folder-tree", None, move || {
            close.close();
            filter.set(next.clone());
        }));
        let more = |label: &str, mark: &str, next: Page| {
            let page = self.shelves.page.clone();
            entry(label, mark, Some("chevron-right"), move || {
                page.set(next);
            })
        };
        lines.push(more("Auto-settle behavior", "timer", Page::Settling));
        lines.push(divider());
        lines.push(more("Copy", "copy", Page::Copy));
        let (settings, close) = (self.actions.project_settings.clone(), menu.clone());
        lines.push(entry("Project settings", "settings", None, move || {
            close.close();
            settings();
        }));
        lines.push(divider());
        let (archive, close) = (self.actions.archive.clone(), menu.clone());
        lines.push(entry("Archive", "archive", None, move || {
            close.close();
            archive(id);
        }));
        let (delete, close) = (self.actions.delete.clone(), menu.clone());
        lines.push(entry("Delete thread", "trash-2", None, move || {
            close.close();
            delete(id);
        }));
        lines
    }

    fn settling_page(&self, thread: &Thread, menu: &MenuController) -> Vec<(f32, Widget)> {
        let (id, stays) = (thread.id(), thread.thread.place.stays);
        [("Follow settings", true), ("Never", false)]
            .map(|(label, on)| {
                let (arrange, close) = (self.actions.arrange.clone(), menu.clone());
                let mark = (on != stays).then_some("check");
                entry(label, "timer", mark, move || {
                    close.close();
                    arrange(id, Move::AutoSettle(on));
                })
            })
            .into()
    }

    fn copy_page(&self, id: Uuid, menu: &MenuController) -> Vec<(f32, Widget)> {
        let folder = (self.actions.folder)(id);
        let branch = folder
            .as_deref()
            // A server would keep the menu waiting.
            .filter(|folder| !butler::remote::is_remote(folder))
            .and_then(butler::workspace_branch::named);
        [
            (
                "Copy path",
                "folder",
                folder.map(|folder| {
                    let folder = butler::remote::real_folder(&folder);
                    folder.display().to_string()
                }),
            ),
            ("Copy branch", "git-branch", branch),
            ("Copy thread ID", "hash", Some(id.to_string())),
        ]
        .into_iter()
        .filter_map(|(label, mark, words)| {
            let (copy, close, words) = (self.actions.copy.clone(), menu.clone(), words?);
            Some(entry(label, mark, None, move || {
                close.close();
                copy(words.clone());
            }))
        })
        .collect()
    }

    fn snooze_page(&self, id: Uuid, menu: &MenuController) -> Vec<(f32, Widget)> {
        let mut lines = self.snooze_choices(id, menu);
        lines.push(divider());
        let (page, form) = (self.shelves.page.clone(), self.shelves.custom.clone());
        lines.push(entry("Custom…", "calendar-clock", None, move || {
            // An hour from now is where the form starts.
            let soon = Zoned::now().saturating_add(jiff::Span::new().hours(1));
            form.date.set_text(soon.strftime("%Y-%m-%d").to_string());
            form.time.set_text(soon.strftime("%H:%M").to_string());
            form.amount.set_text("2");
            form.wrong.set(false);
            page.set(Page::Custom);
        }));
        lines
    }

    fn custom_page(&self, id: Uuid, menu: &MenuController) -> Vec<(f32, Widget)> {
        let form = self.shelves.custom.clone();
        let length = form.length.get();
        let tab = |label: &str, value: bool| {
            let (kind, wrong) = (form.length.clone(), form.wrong.clone());
            Widget::from(Expanded::new(choice_button(
                label,
                length == value,
                move || {
                    kind.set(value);
                    wrong.set(false);
                },
            )))
        };
        let mut lines = vec![(
            32.0,
            Row::new([tab("Date and time", false), tab("Duration", true)])
                .spacing(4.0)
                .into(),
        )];
        let box_line = |input: &TextEditingController, label: &str, hint: &str| {
            let field = crate::pull_requests_page::field(input, label, hint, 28.0, None);
            (
                34.0,
                Container::new()
                    .height(34.0)
                    .padding(EdgeInsets::only(0.0, 3.0, 0.0, 3.0))
                    .child(field)
                    .into(),
            )
        };
        if length {
            lines.push(box_line(&form.amount, "Snooze length", "2"));
            let span = form.span.get();
            let spans = Span::ALL.map(|choice| {
                let picked = form.span.clone();
                Widget::from(Expanded::new(choice_button(
                    choice.label(),
                    choice == span,
                    move || {
                        picked.set(choice);
                    },
                )))
            });
            lines.push((32.0, Row::new(spans).spacing(4.0).into()));
        } else {
            lines.push(box_line(&form.date, "Snooze date", "2026-12-31"));
            lines.push(box_line(&form.time, "Snooze time", "09:00"));
        }
        if form.wrong.get() {
            let words = if length {
                "Enter a positive duration."
            } else {
                "Choose a valid time in the future."
            };
            lines.push((
                20.0,
                text(
                    words,
                    11.0,
                    FontWeight::W400,
                    crate::ui::destructive_color(),
                ),
            ));
        }
        let (arrange, close) = (self.actions.arrange.clone(), menu.clone());
        lines.push((
            36.0,
            Container::new()
                .height(36.0)
                .padding(EdgeInsets::only(0.0, 6.0, 0.0, 0.0))
                .child(
                    Button::new("Snooze until then")
                        .style(ButtonStyle::new().height(28.0))
                        .on_click(move || {
                            let now = Zoned::now();
                            let until = if form.length.get() {
                                places::snooze_for(&form.amount.text(), form.span.get(), &now)
                            } else {
                                places::snooze_at(&form.date.text(), &form.time.text(), &now)
                            };
                            match until {
                                Some(until) => {
                                    close.close();
                                    arrange(id, Move::Snooze { until });
                                }
                                None => {
                                    form.wrong.set(true);
                                }
                            }
                        }),
                )
                .into(),
        ));
        lines
    }

    fn snooze_choices(&self, id: Uuid, menu: &MenuController) -> Vec<(f32, Widget)> {
        places::snoozes(&Zoned::now())
            .into_iter()
            .map(|choice| {
                let (arrange, close) = (self.actions.arrange.clone(), menu.clone());
                let line = Row::new([
                    Widget::from(Expanded::new(text(
                        choice.label,
                        13.0,
                        FontWeight::W400,
                        ink_color(),
                    ))),
                    text(&choice.detail, 12.0, FontWeight::W400, muted_color()),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Center);
                let until = choice.until;
                let button = menu_button(choice.label, line.into(), move || {
                    close.close();
                    arrange(id, Move::Snooze { until });
                });
                (MENU_ROW, button)
            })
            .collect()
    }

    /// The header control that narrows the list to one project.
    pub fn filter_control(&self, threads: &[Thread]) -> Widget {
        let mut choices: Vec<(Option<Filter>, String)> = vec![(None, "All projects".into())];
        for thread in threads {
            let choice = Some(thread.root().cloned());
            if !choices.iter().any(|(known, _)| *known == choice) {
                choices.push((choice, thread.project.clone()));
            }
        }
        let filter = self.shelves.filter.clone();
        let chosen = filter.get();
        let label = match choices.iter().find(|(choice, _)| *choice == chosen) {
            Some((Some(_), name)) => format!("Filter threads by project: {name}"),
            _ => "Filter threads by project".into(),
        };
        let glyph = match &chosen {
            Some(Some(root)) => project_icon_view::project_mark(
                choices
                    .iter()
                    .find(|(choice, _)| *choice == chosen)
                    .map_or("", |(_, name)| name),
                self.icons.get(root),
                16.0,
            ),
            Some(None) => icon("message-square-dashed", 16.0, ink_color()),
            None => icon("folder", 16.0, muted_color()),
        };
        let menu = self.shelves.filter_menu.clone();
        let anchor = Button::with_child(label, glyph)
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .background(Color::TRANSPARENT),
            )
            .on_click(popover::toggle(&menu));
        let size = Size::new(240.0, choices.len().min(9) as f32 * MENU_ROW + 10.0);
        let icons = self.icons.clone();
        popover::panel(&menu.clone(), size, anchor.into(), move || {
            let rows = choices
                .iter()
                .map(|(choice, name)| {
                    let (filter, menu, next) = (filter.clone(), menu.clone(), choice.clone());
                    let glyph = match choice {
                        Some(Some(root)) => {
                            project_icon_view::project_mark(name, icons.get(root), 16.0)
                        }
                        Some(None) => icon("message-square-dashed", 16.0, muted_color()),
                        None => icon("folder", 16.0, muted_color()),
                    };
                    let mut line = vec![
                        glyph,
                        Expanded::new(text(name, 13.0, FontWeight::W400, ink_color())).into(),
                    ];
                    if *choice == chosen {
                        line.push(icon("check", 14.0, ink_color()));
                    }
                    let line = Row::new(line)
                        .spacing(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center);
                    menu_button(&format!("Show {name}"), line.into(), move || {
                        menu.close();
                        filter.set(next.clone());
                    })
                })
                .collect::<Vec<_>>();
            Container::new()
                .padding(EdgeInsets::all(4.0))
                .child(SingleChildScrollView::new(
                    Column::new(rows)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                ))
                .into()
        })
    }
}

fn shelf(name: &str, count: usize, open: &Signal<bool>) -> Widget {
    let opened = open.get();
    let open = open.clone();
    let line = Row::new([
        Widget::from(Expanded::new(text(
            name,
            12.0,
            FontWeight::W500,
            muted_color(),
        ))),
        text(&count.to_string(), 12.0, FontWeight::W400, muted_color()),
        icon(
            if opened {
                "chevron-down"
            } else {
                "chevron-right"
            },
            12.0,
            muted_color(),
        ),
    ])
    .spacing(8.0)
    .cross_axis_alignment(CrossAxisAlignment::Center);
    Button::with_child(format!("{name} threads: {count}"), line.into())
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(32.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0)),
        )
        .on_click(move || {
            open.set(!opened);
        })
        .into()
}

fn control(label: &str, line: Vec<Widget>) -> Button {
    Button::with_child(
        label,
        Row::new(line)
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .background(Color::TRANSPARENT)
            .height(20.0)
            .border_radius(6.0)
            .padding(EdgeInsets::symmetric(6.0, 0.0)),
    )
}

fn entry(
    label: &str,
    mark: &str,
    trailing: Option<&str>,
    click: impl Fn() + 'static,
) -> (f32, Widget) {
    let mut line = vec![
        icon(mark, 14.0, muted_color()),
        Expanded::new(text(label, 13.0, FontWeight::W400, ink_color())).into(),
    ];
    line.extend(trailing.map(|mark| icon(mark, 14.0, muted_color())));
    let line = Row::new(line)
        .spacing(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center);
    (MENU_ROW, menu_button(label, line.into(), click))
}

fn choice_button(label: &str, on: bool, click: impl Fn() + 'static) -> Widget {
    Button::with_child(
        label,
        text(
            label,
            12.0,
            FontWeight::W500,
            if on { ink_color() } else { muted_color() },
        ),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .height(28.0)
            .padding(EdgeInsets::ZERO)
            .background(if on {
                crate::theme::rgba(244, 244, 245, 255)
            } else {
                Color::TRANSPARENT
            }),
    )
    .on_click(click)
    .into()
}

fn divider() -> (f32, Widget) {
    let line = Container::new()
        .padding(EdgeInsets::symmetric(4.0, 4.0))
        .child(Container::new().height(1.0).color(rule_color()));
    (9.0, line.into())
}

fn menu_button(label: &str, line: Widget, click: impl Fn() + 'static) -> Widget {
    Button::with_child(label, line)
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(MENU_ROW)
                .border_radius(4.0)
                .padding(EdgeInsets::symmetric(8.0, 0.0)),
        )
        .on_click(click)
        .into()
}

fn warning() -> Color {
    crate::theme::rgba(187, 77, 0, 255)
}

/// The sidebar's short word, icon and color for a thread's state.
pub fn status(activity: Activity) -> (&'static str, &'static str, Color) {
    match activity {
        Activity::PendingApproval => ("Approval", "shield-question-mark", warning()),
        Activity::AwaitingInput => (
            "Input",
            "message-circle-question-mark",
            crate::theme::rgba(79, 57, 246, 255),
        ),
        Activity::Working => (
            "Working",
            "circle-dashed",
            crate::theme::rgba(20, 71, 230, 255),
        ),
        Activity::Completed => ("Done", "circle-check", crate::theme::rgba(0, 122, 85, 255)),
        Activity::Failed => ("Failed", "circle-alert", crate::theme::rgba(193, 0, 7, 255)),
    }
}

fn status_mark(words: &str, mark: &str, ink: Color) -> Widget {
    Row::new([
        icon(mark, 16.0, ink),
        text(words, 12.0, FontWeight::W500, ink),
    ])
    .spacing(4.0)
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}

fn text(words: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(words)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(if size > 13.0 { 20.0 } else { 16.0 })
                .font_weight(weight)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}
