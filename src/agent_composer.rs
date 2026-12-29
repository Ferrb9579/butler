//! The composer's controls: model and reasoning, permissions, send and stop.
//! Reference: T3 Code v0.1.11 ComposerControlsBar.tsx, ProviderModelPicker.tsx,
//! ComposerModelEffort.tsx, ComposerPrimaryActions.tsx and
//! ComposerPendingUserInputPanel.tsx.

use crate::{
    agent_chat::{Asked, Chat, ThreadView},
    composer_menu::{CommandMenu, Scope},
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    limits_panel::LimitsPanel,
    pictures::Pictures,
    popover,
    preferences::Preferences,
    settings_icons::{compose_send, icon, provider_brand},
    stash_drawer::{Choice, StashDrawer},
    thread_commands::Command,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant, destructive_color},
};
use butler::{
    accounts::Accounts,
    agent::{InteractionMode, Model, RuntimeMode, TurnOptions, catalog},
    profile::Provider,
    settings::FavoriteModel,
    settings::SendShortcut,
};
use incular::{
    prelude::*,
    widgets::{MenuController, internal::ActionSurface},
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};
use uuid::Uuid;

fn primary_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}
fn hover_color() -> Color {
    crate::theme::rgba(244, 244, 245, 255)
}
fn secondary_color() -> Color {
    crate::theme::rgba(24, 24, 27, 204)
}

/// How one message goes out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sending {
    Plain,
    /// Queued where it would steer the running turn, or the reverse.
    OtherWay,
    /// In the background, with an empty new thread on screen.
    AndNew,
}

/// The message box on screen, for shortcuts that act on it.
#[derive(Clone)]
struct Field {
    owner: Option<Uuid>,
    input: TextEditingController,
    focus: FocusNode,
    changed: Rc<dyn Fn(&str)>,
    submit: Rc<dyn Fn(Sending)>,
}

impl Field {
    /// Puts text under what is already written.
    fn append(&self, text: &str) {
        let written = self.input.text();
        let whole = match (written.trim_end(), text) {
            (_, "") => return,
            ("", text) => text.to_owned(),
            (written, text) => format!("{written}\n\n{text}"),
        };
        self.input.set_text(whole.clone());
        (self.changed)(&whole);
        self.focus.request_focus();
    }
}

/// Menu state outlives rebuilds, so an open menu survives streamed updates.
#[derive(Clone)]
pub struct Menus {
    pub model: MenuController,
    access: MenuController,
    provider: Signal<Option<Provider>>,
    older: Signal<bool>,
    search: TextEditingController,
    choosing_access: Signal<bool>,
    /// Counts edits, so only what depends on the text is rebuilt.
    typed: Signal<u64>,
    /// The message of a thread that does not exist yet.
    pub draft: TextEditingController,
    pub draft_focus: FocusNode,
    pub error: Signal<Option<String>>,
    pub pictures: Pictures,
    pub commands: CommandMenu,
    stash: StashDrawer,
    pub limits: LimitsPanel,
    field: Rc<RefCell<Option<Field>>>,
    /// A shortcut used this key press, which the message box sees as well.
    claimed: Rc<Cell<bool>>,
    pub preferences: Preferences,
    /// The message under the pointer: thread, exchange, and whether it is
    /// the user's own.
    pub hovered: Signal<Option<(Uuid, usize, bool)>>,
    /// The thread and exchange that "Edit from here" asks about.
    pub editing: Signal<Option<(Uuid, usize)>>,
    /// Cancel and Confirm of that question.
    pub edit_focus: (FocusNode, FocusNode),
    follow: Rc<RefCell<Option<(Uuid, Follow)>>>,
}

/// Keeps the newest activity in view until the user scrolls away from it.
#[derive(Clone)]
pub struct Follow {
    pub scroll: ScrollController,
    released: Rc<Cell<bool>>,
    /// The same for the button, which alone redraws when it changes.
    away: Signal<bool>,
    _watch: Rc<ScrollNotificationSubscription>,
}

impl Default for Follow {
    fn default() -> Self {
        let scroll = ScrollController::new();
        let released = Rc::new(Cell::new(false));
        let away = Signal::new(false);
        // Watched rather than read while building, so scrolling does not
        // rebuild the window. Growing content is not a scroll update.
        let watch = scroll.add_listener({
            let (released, away) = (released.clone(), away.clone());
            move |notification| {
                if notification.kind == ScrollNotificationType::Update {
                    let metrics = &notification.metrics;
                    let left = metrics.max_scroll_extent - metrics.pixels;
                    released.set(left > 4.0);
                    if away.get() != (left > 40.0) {
                        away.set(left > 40.0);
                    }
                }
                false
            }
        });
        Self {
            scroll,
            released,
            away,
            _watch: Rc::new(watch),
        }
    }
}

impl Follow {
    fn before_layout(&self) {
        if !self.released.get() {
            self.to_end();
        }
    }

    /// Returns to the newest message once the user has scrolled away from it.
    pub fn button(&self) -> Widget {
        let follow = self.clone();
        Builder::new(move |_| {
            if !follow.away.get() {
                return SizedBox::shrink().into();
            }
            let press = follow.clone();
            Button::with_child(
                "Scroll to end",
                Row::new([
                    icon("chevron-down", 14.0, muted_color()),
                    text("Scroll to end", 12.0, FontWeight::W500, ink_color()),
                ])
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Outline)
                    .background(white_color())
                    .height(28.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .border_radius(8.0),
            )
            .on_click(move || {
                press.away.set(false);
                press.to_end();
            })
            .into()
        })
        .into()
    }

    pub fn to_end(&self) {
        self.released.set(false);
        let scroll = self.scroll.clone();
        incular::animation::add_post_frame_callback(move |_| {
            if scroll.has_clients() && scroll.max_offset() - scroll.offset() > 0.5 {
                scroll.jump_to(scroll.max_offset());
            }
        });
    }
}

/// The chat parts of the workspace for the thread on screen.
#[derive(Clone)]
pub struct Pane {
    pub chat: Chat,
    pub view: ThreadView,
    /// `None` while no provider can take a message.
    pub controls: Option<Controls>,
    pub menus: Menus,
    pub error: Option<String>,
    /// Under a new thread's message box.
    pub strip: Option<Widget>,
    pub follow: Follow,
    pub clipboard: crate::thread_details::ClipboardWriter,
    /// Files that replies name; `None` where they cannot be opened.
    pub files: Option<crate::chat_markdown_view::FileLinks>,
    /// What the messages of the open thread offer.
    pub history: Option<HistoryActions>,
}

/// Each takes the exchange's place in the conversation.
#[derive(Clone)]
pub struct HistoryActions {
    pub edit: Rc<dyn Fn(usize)>,
    pub fork: Rc<dyn Fn(usize)>,
    pub reply: Rc<dyn Fn(usize)>,
}

impl Menus {
    pub fn new(profile: Option<PathBuf>, preferences: Preferences) -> Self {
        let error = Signal::new(None);
        Self {
            model: MenuController::new(),
            access: MenuController::new(),
            provider: Signal::new(None),
            older: Signal::new(false),
            search: TextEditingController::new(),
            choosing_access: Signal::new(false),
            typed: Signal::new(0),
            draft: TextEditingController::new(),
            draft_focus: FocusNode::new(),
            stash: StashDrawer::new(profile.as_deref()),
            limits: LimitsPanel::default(),
            field: Rc::default(),
            claimed: Rc::default(),
            pictures: Pictures::new(profile, error.clone()),
            commands: CommandMenu::default(),
            preferences,
            hovered: Signal::new(None),
            editing: Signal::new(None),
            edit_focus: (FocusNode::new(), FocusNode::new()),
            error,
            follow: Rc::default(),
        }
    }

    fn open_models(&self) {
        self.provider.set(None);
        self.older.set(false);
        self.search.clear();
        self.choosing_access.set(false);
        self.typed();
        self.model.open(None);
    }

    /// Runs a shortcut that belongs to the message box. `false` leaves the
    /// key alone.
    pub fn run(&self, command: Command, chat: &Chat, thread: Option<Uuid>) -> bool {
        let mut options = chat.options(thread);
        match command {
            Command::Models if self.model.is_open() => self.model.close(),
            Command::Models => self.open_models(),
            Command::Mode => {
                options.interaction = match options.interaction {
                    InteractionMode::Default => InteractionMode::Plan,
                    InteractionMode::Plan => InteractionMode::Default,
                };
                chat.set_options(thread, options);
            }
            Command::Effort(step) => {
                let Some(effort) = catalog::find(&options.model)
                    .and_then(|model| step.from(model.efforts, options.model.effort))
                else {
                    return false;
                };
                options.model.effort = Some(effort);
                chat.set_options(thread, options);
            }
            Command::Model(index) if self.model.is_open() => {
                let provider = self.provider.get().unwrap_or(options.model.provider);
                let Some(model) = self.offered(provider).into_iter().nth(index) else {
                    return false;
                };
                chat.set_options(thread, picked(&options, model));
            }
            Command::Provider(step) if self.model.is_open() => {
                let shown = self.provider.get().unwrap_or(options.model.provider);
                let started = thread.is_some_and(|thread| chat.has_session(thread));
                let Some(next) = step
                    .from(&chat.available(), Some(shown))
                    .filter(|_| !started)
                else {
                    return false;
                };
                self.provider.set(Some(next));
            }
            Command::Stash => self.put_aside(),
            Command::EditQueued => {
                let at_start = self.field.borrow().as_ref().is_some_and(|field| {
                    let caret = field.input.selection();
                    caret.is_collapsed() && caret.start() == 0
                });
                return at_start
                    && thread.is_some_and(|thread| {
                        let last = chat.queued(thread).checked_sub(1);
                        last.is_some_and(|last| self.edit_queued(chat, thread, last))
                    });
            }
            Command::SteerQueued => {
                let used = thread.is_some_and(|thread| chat.steer_queued(thread, 0));
                self.claimed.set(used);
                return used;
            }
            Command::SendOther | Command::SendAndNew => {
                let Some(field) = self.field.borrow().clone() else {
                    return false;
                };
                self.claimed.set(true);
                (field.submit)(if command == Command::SendOther {
                    Sending::OtherWay
                } else {
                    Sending::AndNew
                });
            }
            _ => return false,
        }
        true
    }

    /// Whether the message box on screen has the keyboard, and whether its
    /// shortcut for sending needs Ctrl for what is written now.
    pub fn typing(&self) -> Option<bool> {
        let field = self.field.borrow();
        let field = field.as_ref().filter(|field| field.focus.has_focus())?;
        Some(
            self.preferences
                .get()
                .send_shortcut
                .needs_command(&field.input.text()),
        )
    }

    pub fn field_focus(&self) -> Option<FocusNode> {
        self.field
            .borrow()
            .as_ref()
            .map(|field| field.focus.clone())
    }

    /// Takes a waiting message back into the message box.
    pub fn edit_queued(&self, chat: &Chat, thread: Uuid, index: usize) -> bool {
        let field = self.field.borrow().clone();
        let Some(field) = field.filter(|field| field.owner == Some(thread)) else {
            return false;
        };
        let Some((text, images)) = chat.unqueue(thread, index) else {
            return false;
        };
        let mut attached = self.pictures.take(Some(thread));
        attached.extend(images);
        self.pictures.restore(Some(thread), attached);
        field.append(if text == PICTURES_ONLY { "" } else { &text });
        true
    }

    /// T3's stash shortcut: sets the message aside. With nothing written it
    /// brings the only stashed one back, or opens the list.
    fn put_aside(&self) {
        let Some(field) = self.field.borrow().clone() else {
            return;
        };
        let text = field.input.text().trim().to_owned();
        let images = self.pictures.take(field.owner);
        if text.is_empty() && images.is_empty() {
            match self.stash.only() {
                Some(id) => self.choose_stashed(Choice::Restore(id)),
                None => self.stash.toggle(),
            }
            return;
        }
        match self.stash.add(text, images.clone()) {
            Ok(dropped) => {
                field.input.clear();
                (field.changed)("");
                self.error.set(None);
                self.pictures.discard(&dropped);
            }
            Err(cause) => {
                self.pictures.restore(field.owner, images);
                self.error
                    .set(Some(format!("Could not stash this prompt: {cause}")));
            }
        }
    }

    fn choose_stashed(&self, choice: Choice) {
        let (Choice::Restore(id) | Choice::Delete(id)) = choice;
        let taken = match self.stash.take(id) {
            Ok(taken) => taken,
            Err(cause) => {
                self.error
                    .set(Some(format!("Could not change the stash: {cause}")));
                return;
            }
        };
        let Some(prompt) = taken else { return };
        if matches!(choice, Choice::Delete(_)) {
            self.pictures.discard(&prompt.images);
            return;
        }
        self.stash.close();
        if let Some(field) = self.field.borrow().clone() {
            let mut attached = self.pictures.take(field.owner);
            attached.extend(prompt.images);
            self.pictures.restore(field.owner, attached);
            field.append(&prompt.text);
        }
    }

    /// The models listed for a provider now, favorites first.
    fn offered(&self, provider: Provider) -> Vec<&'static Model> {
        let query = self.search.text();
        let all = self.older.get() || !query.trim().is_empty();
        let liked = self.preferences.get().favorite_models.clone();
        let mut shown = catalog::models(provider)
            .filter(|model| matches(model, &query) && (all || !model.legacy))
            .collect::<Vec<_>>();
        shown.sort_by_key(|model| (model.legacy, !is_liked(&liked, model)));
        shown
    }

    /// The scroll position belongs to one thread; another starts at its end.
    pub fn follow(&self, thread: Option<Uuid>, jumping: bool) -> Follow {
        let Some(thread) = thread else {
            return Follow::default();
        };
        let mut slot = self.follow.borrow_mut();
        let follow = match &*slot {
            Some((current, follow)) if *current == thread => follow.clone(),
            _ => {
                let follow = Follow::default();
                *slot = Some((thread, follow.clone()));
                follow
            }
        };
        if jumping {
            follow.released.set(true);
        } else {
            follow.before_layout();
        }
        follow
    }

    pub fn typed(&self) {
        self.typed.update(|count| *count = count.wrapping_add(1));
    }
}

/// What `saved_composer::view` needs to become a working composer.
#[derive(Clone)]
pub struct Controls {
    pub placeholder: &'static str,
    /// Suggestions, questions and pictures over the message.
    pub banner: Vec<Widget>,
    /// Floats above the message box, attached to its top edge.
    pub drawer: Widget,
    /// Before the send button.
    pub trailing: Vec<Widget>,
    pub leading: Vec<Widget>,
    pub primary: Widget,
    pub submit: Rc<dyn Fn(Sending)>,
    pub shortcut: SendShortcut,
    /// Sees each key first; `true` means that it was used.
    pub keys: Rc<dyn Fn(&KeyboardEvent) -> bool>,
    /// Runs after each edit of the text.
    pub edited: Rc<dyn Fn()>,
    pub pictures: Pictures,
    pub owner: Option<Uuid>,
}

/// Sent in place of text when a message holds only pictures.
pub const PICTURES_ONLY: &str = "Please look at the attached picture.";

/// `/plan`, `/default` and `/clear` as the whole message change the thread
/// instead of being sent.
pub fn typed_command(chat: &Chat, thread: Option<Uuid>, text: &str) -> bool {
    let interaction = match text {
        "/plan" => InteractionMode::Plan,
        "/default" => InteractionMode::Default,
        "/clear" => {
            return match thread {
                Some(thread) if !chat.running(thread) => {
                    chat.fresh_session(thread);
                    true
                }
                _ => false,
            };
        }
        _ => return false,
    };
    let mut options = chat.options(thread);
    options.interaction = interaction;
    chat.set_options(thread, options);
    true
}

pub fn brand(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "codex",
        Provider::Claude => "claudeAgent",
        Provider::Cursor => "cursor",
        Provider::Grok => "grok",
        Provider::OpenCode => "opencode",
        Provider::Kiro => "kiro",
    }
}

fn text(value: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(size)
                .font_weight(weight)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

fn chip(label: &str, children: Vec<Widget>, press: impl Fn() + 'static) -> Widget {
    Button::with_child(
        label,
        Row::new(children)
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .background(Color::TRANSPARENT)
            .height(28.0)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .border_radius(8.0),
    )
    .on_click(press)
    .into()
}

pub fn controls(
    chat: &Chat,
    menus: &Menus,
    thread: Option<Uuid>,
    view: &ThreadView,
    input: &TextEditingController,
    focus: &FocusNode,
    root: Option<PathBuf>,
    changed: Rc<dyn Fn(&str)>,
    submit: Rc<dyn Fn(Sending)>,
) -> Controls {
    let change: Rc<dyn Fn(TurnOptions)> = {
        let chat = chat.clone();
        Rc::new(move |options| chat.set_options(thread, options))
    };
    let scope = Scope {
        input: input.clone(),
        provider: view.options.model.provider,
        root,
        skills_in_slash: menus.preferences.get().show_skills_in_slash_menu,
        started: thread.is_some_and(|thread| !view.running && chat.has_session(thread)),
        changed: {
            let menus = menus.clone();
            Rc::new(move |text| {
                changed(text);
                menus.typed();
            })
        },
        pick_model: {
            let menus = menus.clone();
            Rc::new(move || menus.open_models())
        },
        show_limits: crate::limits_panel::offered(view.options.model.provider).then(|| {
            let (limits, choice) = (menus.limits.clone(), view.options.model.clone());
            Rc::new(move || limits.open(thread, &choice)) as Rc<dyn Fn()>
        }),
        fresh_session: {
            let chat = chat.clone();
            Rc::new(move || {
                if let Some(thread) = thread {
                    chat.fresh_session(thread);
                }
            })
        },
    };
    *menus.field.borrow_mut() = Some(Field {
        owner: thread,
        input: input.clone(),
        focus: focus.clone(),
        changed: scope.changed.clone(),
        submit: submit.clone(),
    });
    let suggestions = {
        let (menus, scope) = (menus.clone(), scope.clone());
        let choose: Rc<dyn Fn(Choice)> = {
            let menus = menus.clone();
            Rc::new(move |choice| menus.choose_stashed(choice))
        };
        let focus = focus.clone();
        let shortcut = if cfg!(target_os = "macos") {
            "⌘S"
        } else {
            "Ctrl+S"
        };
        let (choice, programs) = (view.options.model.clone(), chat.programs().clone());
        Builder::new(move |_| {
            menus.typed.get();
            let suggested = menus.commands.view(&scope);
            suggested
                .or_else(|| menus.stash.view(&choose, shortcut, &focus))
                .or_else(|| menus.limits.view(thread, &choice, &programs))
                .unwrap_or_else(|| SizedBox::shrink().into())
        })
    };
    let mut banner: Vec<Widget> = Vec::new();
    banner.extend(
        view.asked
            .as_ref()
            .zip(thread)
            .map(|(asked, thread)| questions(chat, thread, asked)),
    );
    banner.extend(menus.pictures.strip(thread));
    let edited = {
        let (menus, scope) = (menus.clone(), scope.clone());
        Rc::new(move || {
            menus.commands.edited(&scope);
            menus.typed();
        })
    };
    let keys = {
        let menus = menus.clone();
        Rc::new(move |event: &KeyboardEvent| {
            if menus.claimed.replace(false) {
                return true;
            }
            if !event.state.is_down() {
                return false;
            }
            if let Some(choice) = menus.stash.key(event) {
                if let Some(choice) = choice {
                    menus.choose_stashed(choice);
                }
                return true;
            }
            let command = if cfg!(target_os = "macos") {
                event.modifiers.meta()
            } else {
                event.modifiers.ctrl()
            };
            if command && event.code == Code::KeyV {
                menus.pictures.paste(thread);
                return false;
            }
            menus.commands.key(&scope, &event.key)
        })
    };
    let attach = {
        let pictures = menus.pictures.clone();
        chip(
            "Attach pictures",
            vec![icon("paperclip", 16.0, muted_color())],
            move || {
                pictures.pick(thread);
            },
        )
    };
    Controls {
        placeholder: if view.asked.is_some() {
            "Type your own answer, or leave this blank to use the selected option"
        } else if !view.approvals.is_empty() {
            "Send feedback to decline this request"
        } else {
            "Ask anything. @ files, $ skills, / commands"
        },
        banner,
        drawer: suggestions.into(),
        leading: vec![attach],
        trailing: vec![model_picker(chat, menus, view, change)],
        primary: primary(chat, menus, thread, view, input, submit.clone()),
        submit,
        shortcut: menus.preferences.get().send_shortcut,
        keys,
        edited,
        pictures: menus.pictures.clone(),
        owner: thread,
    }
}

fn model_picker(
    chat: &Chat,
    menus: &Menus,
    view: &ThreadView,
    change: Rc<dyn Fn(TurnOptions)>,
) -> Widget {
    let choice = &view.options.model;
    let name = catalog::find(choice).map_or(choice.model.as_str(), |model| model.name);
    let effort = choice.effort.map(|effort| effort.label());
    let mut trigger = vec![
        provider_brand(
            brand(choice.provider),
            16.0,
            ink_color(),
            crate::theme::is_dark(),
        ),
        // The mark already says whose model it is.
        text(
            name.strip_prefix("Claude ").unwrap_or(name),
            14.0,
            FontWeight::W500,
            secondary_color(),
        ),
    ];
    if let Some(effort) = effort {
        trigger.push(text(effort, 14.0, FontWeight::W400, muted_color()));
    }
    if choice.fast {
        trigger.push(icon("zap", 14.0, muted_color()));
    }
    let label = [Some(name), effort, choice.fast.then_some("Fast mode")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    let anchor = {
        let menus = menus.clone();
        chip(&label, trigger, move || {
            if menus.model.is_open() {
                menus.model.close();
            } else {
                menus.open_models();
            }
        })
    };
    let accounts = chat.programs().accounts();
    let locked = view.locked;
    let options = view.options.clone();
    let providers = if view.locked {
        vec![choice.provider]
    } else {
        chat.available()
    };
    let state = menus.clone();
    popover::panel(&menus.model, Size::new(554.0, 393.0), anchor, move || {
        let options = options.clone();
        let accounts = accounts.clone();
        let providers = providers.clone();
        let change = change.clone();
        let state = state.clone();
        Builder::new(move |_| {
            let shown = state.provider.get().unwrap_or(options.model.provider);
            let choosing_access = state.choosing_access.get();
            let body: Widget = if choosing_access {
                let done = state.choosing_access.clone();
                access_list(
                    &options,
                    &change,
                    Rc::new(move || {
                        done.set(false);
                    }),
                )
            } else {
                Row::new([
                    provider_rail(&providers, shown, &state),
                    Container::new().width(1.0).color(rule_color()).into(),
                    Expanded::new(model_list(
                        shown, &options, &state, &change, &accounts, locked,
                    ))
                    .into(),
                    Container::new().width(1.0).color(rule_color()).into(),
                    SizedBox::new()
                        .width(192.0)
                        .child(traits(&options, &change))
                        .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
            };
            let toggle = state.choosing_access.clone();
            let access = access_chip(options.runtime, move || {
                toggle.update(|open| *open = !*open);
            });
            let footer = Container::new()
                .height(36.0)
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .child(
                    Row::new([Widget::from(Spacer::new()), access])
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                );
            Column::new([
                Widget::from(Expanded::new(body)),
                Container::new().height(1.0).color(rule_color()).into(),
                footer.into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
        })
        .into()
    })
}

fn provider_rail(providers: &[Provider], shown: Provider, menus: &Menus) -> Widget {
    let buttons = providers.iter().map(|&provider| {
        let select = menus.provider.clone();
        let mark = Container::new()
            .width(36.0)
            .height(36.0)
            .alignment(Alignment::CENTER)
            .child(provider_brand(
                brand(provider),
                18.0,
                ink_color(),
                crate::theme::is_dark(),
            ));
        Button::with_child(provider.label(), mark.into())
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(36.0, 36.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if provider == shown {
                        hover_color()
                    } else {
                        white_color()
                    }),
            )
            .on_click(move || {
                select.set(Some(provider));
            })
            .into()
    });
    Container::new()
        .width(48.0)
        .padding(EdgeInsets::symmetric(6.0, 8.0))
        .child(
            Column::new(buttons.collect::<Vec<Widget>>())
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min),
        )
        .into()
}

/// What was typed, after the start of the reply it answers.
pub fn quote(reply: &str, typed: &str) -> String {
    const LINES: usize = 3;
    let mut lines = reply.lines().filter(|line| !line.trim().is_empty());
    let mut quoted = String::new();
    for line in lines.by_ref().take(LINES) {
        quoted.push_str("> ");
        quoted.push_str(line.trim());
        quoted.push('\n');
    }
    if lines.next().is_some() {
        quoted.push_str("> …\n");
    }
    format!("{quoted}\n{typed}")
}

fn star_color() -> Color {
    crate::theme::rgba(234, 179, 8, 255)
}

fn is_liked(liked: &[FavoriteModel], model: &Model) -> bool {
    liked
        .iter()
        .any(|liked| liked.provider == model.provider && liked.id == model.id)
}

/// Keeps the chosen effort where the new model also offers it.
fn picked(options: &TurnOptions, model: &'static Model) -> TurnOptions {
    let mut next = options.clone();
    let kept = next.model.effort;
    next.model = model.choice();
    if options.model.provider == model.provider {
        next.model.account = options.model.account.clone();
    }
    if let Some(effort) = kept.filter(|effort| model.efforts.contains(effort)) {
        next.model.effort = Some(effort);
    }
    next
}

/// Every word typed must appear in the model's name.
fn matches(model: &Model, query: &str) -> bool {
    let name = format!("{} {}", model.name, model.id).to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| name.contains(word))
}

fn model_list(
    provider: Provider,
    options: &TurnOptions,
    menus: &Menus,
    change: &Rc<dyn Fn(TurnOptions)>,
    accounts: &Accounts,
    locked: bool,
) -> Widget {
    menus.typed.get();
    let query = menus.search.text();
    let searching = !query.trim().is_empty();
    let older = menus.older.get();
    let liked = menus.preferences.get().favorite_models.clone();
    let shown = menus.offered(provider);
    let has_older = catalog::models(provider).any(|model| model.legacy);
    let row = |index: usize, model: &'static Model| -> Widget {
        let selected = options.model.provider == model.provider && options.model.model == model.id;
        let (options, change) = (options.clone(), change.clone());
        let mut line =
            vec![Expanded::new(text(model.name, 14.0, FontWeight::W400, ink_color())).into()];
        if selected {
            line.push(icon("check", 14.0, ink_color()));
        }
        // The star floats over the row here.
        line.push(SizedBox::new().width(24.0).into());
        if index < 9 {
            line.push(
                Container::new()
                    .height(20.0)
                    .padding(EdgeInsets::symmetric(6.0, 0.0))
                    .alignment(Alignment::CENTER)
                    .decoration(
                        BoxDecoration::new()
                            .color(hover_color())
                            .border_radius(BorderRadius::all(Radius::circular(4.0))),
                    )
                    .child(text(
                        &format!(
                            "{}{}",
                            if cfg!(target_os = "macos") {
                                "⌘"
                            } else {
                                "Ctrl+"
                            },
                            index + 1
                        ),
                        12.0,
                        FontWeight::W500,
                        muted_color(),
                    ))
                    .into(),
            );
        }
        let star = is_liked(&liked, model);
        let preferences = menus.preferences.clone();
        let favorite = Button::with_child(
            format!(
                "{} {}",
                if star {
                    "Remove from favorites:"
                } else {
                    "Add to favorites:"
                },
                model.name
            ),
            icon(
                "star",
                14.0,
                if star { star_color() } else { muted_color() },
            ),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .fixed_size(Size::new(24.0, 24.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(move || {
            preferences.update(|settings| {
                let before = settings.favorite_models.len();
                settings
                    .favorite_models
                    .retain(|liked| liked.provider != model.provider || liked.id != model.id);
                if settings.favorite_models.len() == before {
                    settings.favorite_models.push(FavoriteModel {
                        provider: model.provider,
                        id: model.id.into(),
                    });
                }
            });
        });
        let choose = Button::with_child(
            model.name,
            Row::new(line)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(34.0)
                .border_radius(6.0)
                .background(if selected {
                    hover_color()
                } else {
                    white_color()
                })
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || change(picked(&options, model)));
        Stack::new([
            Widget::from(choose),
            Positioned::new(favorite)
                .right(if index < 9 { 58.0 } else { 8.0 })
                .top(5.0)
                .into(),
        ])
        .into()
    };
    let mut rows = shown
        .into_iter()
        .enumerate()
        .map(|(index, model)| row(index, model))
        .collect::<Vec<_>>();
    if has_older {
        let open = older;
        if !searching {
            let toggle = menus.older.clone();
            rows.push(
                Button::with_child(
                    if open { "Show less" } else { "Show more" },
                    text(
                        if open { "Show less" } else { "Show more" },
                        14.0,
                        FontWeight::W400,
                        muted_color(),
                    ),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .height(34.0)
                        .border_radius(6.0)
                        .padding(EdgeInsets::symmetric(8.0, 0.0))
                        .alignment(Alignment::CENTER_LEFT),
                )
                .on_click(move || toggle.update(|open| *open = !*open))
                .into(),
            );
        }
    }
    if rows.is_empty() {
        rows.push(
            Container::new()
                .padding(EdgeInsets::all(16.0))
                .alignment(Alignment::CENTER)
                .child(text(
                    "No models found",
                    13.0,
                    FontWeight::W400,
                    muted_color(),
                ))
                .into(),
        );
    }
    let edited = menus.clone();
    let field = EditableText::new(menus.search.clone())
        .center_single_line_vertically(true)
        .placeholder("Search models...")
        .placeholder_color(muted_color())
        .on_changed(move |_| edited.typed())
        .max_lines(Some(1))
        .style(typography::interface().font_size(14.0).color(ink_color()));
    // A started thread stays in the account that holds its session.
    let accounts = accounts.of(provider);
    let choices = if accounts.len() > 1 && !locked {
        let chips = accounts.into_iter().map(|account| {
            let used = options.model.account.as_deref().unwrap_or_default();
            let on = options.model.provider == provider && used == account.id;
            let (options, change) = (options.clone(), change.clone());
            Button::with_child(
                format!("Account: {}", account.name),
                text(
                    &account.name,
                    12.0,
                    FontWeight::W500,
                    if on { ink_color() } else { muted_color() },
                ),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(24.0)
                    .border_radius(6.0)
                    .background(if on { hover_color() } else { white_color() })
                    .padding(EdgeInsets::symmetric(8.0, 0.0)),
            )
            .on_click(move || {
                let mut next = options.clone();
                if next.model.provider != provider {
                    next.model = catalog::default_choice(provider);
                }
                next.model.account = Some(account.id.clone()).filter(|id| !id.is_empty());
                change(next);
            })
            .into()
        });
        Container::new()
            .padding(EdgeInsets::from_ltrb(8.0, 6.0, 8.0, 0.0))
            .child(
                SingleChildScrollView::new(
                    Row::new(chips.collect::<Vec<Widget>>())
                        .spacing(4.0)
                        .main_axis_size(MainAxisSize::Min),
                )
                .scroll_direction(Axis::Horizontal),
            )
            .into()
    } else {
        SizedBox::shrink().into()
    };
    Column::new([
        choices,
        Container::new()
            .height(40.0)
            .padding(EdgeInsets::symmetric(12.0, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(
                Row::new([
                    icon("search", 14.0, muted_color()),
                    Expanded::new(field).into(),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into(),
        Widget::from(Container::new().height(1.0).color(rule_color())),
        Expanded::new(SingleChildScrollView::new(
            Container::new().padding(EdgeInsets::all(4.0)).child(
                Column::new(rows)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            ),
        ))
        .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn traits(options: &TurnOptions, change: &Rc<dyn Fn(TurnOptions)>) -> Widget {
    let Some(model) = catalog::find(&options.model) else {
        return SizedBox::new().into();
    };
    let heading = |label: &str| -> Widget {
        Container::new()
            .padding(EdgeInsets::from_ltrb(8.0, 6.0, 8.0, 4.0))
            .child(text(label, 14.0, FontWeight::W400, muted_color()))
            .into()
    };
    let row = |label: &str, detail: Option<&str>, selected: bool, next: TurnOptions| -> Widget {
        let change = change.clone();
        let mut line = vec![Expanded::new(text(label, 14.0, FontWeight::W400, ink_color())).into()];
        if selected {
            line.push(icon("check", 14.0, ink_color()));
        } else if let Some(detail) = detail {
            line.push(text(detail, 12.0, FontWeight::W400, muted_color()));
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
                .height(34.0)
                .border_radius(6.0)
                .background(if selected {
                    hover_color()
                } else {
                    white_color()
                })
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || change(next.clone()))
        .into()
    };
    let mut rows = Vec::new();
    if !model.efforts.is_empty() {
        rows.push(heading("Reasoning"));
        rows.extend(model.efforts.iter().map(|&effort| {
            let mut next = options.clone();
            next.model.effort = Some(effort);
            row(
                effort.label(),
                (model.default_effort == Some(effort)).then_some("Default"),
                options.model.effort == Some(effort),
                next,
            )
        }));
    }
    if model.fast {
        rows.push(heading("Fast Mode"));
        for on in [false, true] {
            let mut next = options.clone();
            next.model.fast = on;
            rows.push(row(
                if on { "On" } else { "Off" },
                (!on).then_some("Default"),
                options.model.fast == on,
                next,
            ));
        }
    }
    rows.push(heading("Mode"));
    for (label, mode) in [
        ("Build", InteractionMode::Default),
        ("Plan", InteractionMode::Plan),
    ] {
        let mut next = options.clone();
        next.interaction = mode;
        rows.push(row(label, None, options.interaction == mode, next));
    }
    SingleChildScrollView::new(
        Container::new().padding(EdgeInsets::all(4.0)).child(
            Column::new(rows)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        ),
    )
    .into()
}

fn access_chip(mode: RuntimeMode, open: impl Fn() + 'static) -> Widget {
    Button::with_child(
        format!("Permissions: {}", mode.label()),
        Row::new([
            icon(mode.icon(), 12.0, muted_color()),
            text(mode.label(), 12.0, FontWeight::W400, secondary_color()),
        ])
        .spacing(5.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .background(Color::TRANSPARENT)
            .height(24.0)
            .padding(EdgeInsets::symmetric(7.0, 0.0)),
    )
    .on_click(open)
    .into()
}

/// The permissions of a thread that has not started, under its message box.
pub fn access_picker(chat: &Chat, menus: &Menus, options: &TurnOptions) -> Widget {
    let anchor = access_chip(options.runtime, popover::toggle(&menus.access));
    let change: Rc<dyn Fn(TurnOptions)> = {
        let chat = chat.clone();
        Rc::new(move |options| chat.set_options(None, options))
    };
    let (options, menu) = (options.clone(), menus.access.clone());
    popover::panel(
        &menus.access,
        Size::new(288.0, 4.0 * 48.0 + 38.0),
        anchor,
        move || {
            let menu = menu.clone();
            access_list(&options, &change, Rc::new(move || menu.close()))
        },
    )
}

fn access_list(
    options: &TurnOptions,
    change: &Rc<dyn Fn(TurnOptions)>,
    done: Rc<dyn Fn()>,
) -> Widget {
    let mut rows: Vec<Widget> = vec![
        Container::new()
            .padding(EdgeInsets::from_ltrb(8.0, 4.0, 8.0, 4.0))
            .child(text("Permissions", 12.0, FontWeight::W500, muted_color()))
            .into(),
    ];
    rows.extend(RuntimeMode::ALL.map(|mode| {
        let (done, change) = (done.clone(), change.clone());
        let mut next = options.clone();
        next.runtime = mode;
        let mut line = vec![
            icon(mode.icon(), 16.0, muted_color()),
            Expanded::new(
                Column::new([
                    text(mode.label(), 14.0, FontWeight::W500, ink_color()),
                    text(mode.description(), 12.0, FontWeight::W400, muted_color()),
                ])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Start),
            )
            .into(),
        ];
        if options.runtime == mode {
            line.push(icon("check", 14.0, ink_color()));
        }
        Button::with_child(
            mode.label(),
            Row::new(line)
                .spacing(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(48.0)
                .border_radius(6.0)
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || {
            done();
            change(next.clone());
        })
        .into()
    }));
    Container::new()
        .padding(EdgeInsets::all(4.0))
        .child(
            Column::new(rows)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn round(label: &str, fill: Color, child: Widget, press: Option<Rc<dyn Fn()>>) -> Widget {
    let face = Container::new()
        .width(32.0)
        .height(32.0)
        .alignment(Alignment::CENTER)
        .decoration(
            BoxDecoration::new()
                .color(fill)
                .border_radius(BorderRadius::circular(16.0)),
        )
        .child(child);
    let mut surface = ActionSurface::with_child(face)
        .label(label)
        .size(Size::new(32.0, 32.0))
        .enabled(press.is_some());
    if let Some(press) = press {
        surface = surface
            .mouse_cursor(incular::widgets::MouseCursor::Click)
            .on_press(move || press());
    }
    surface.into()
}

fn stop(chat: &Chat, thread: Uuid, stopping: bool) -> Widget {
    let square = Container::new().width(9.0).height(9.0).decoration(
        BoxDecoration::new()
            .color(Color::WHITE)
            .border_radius(BorderRadius::circular(1.5)),
    );
    let chat = chat.clone();
    let press: Rc<dyn Fn()> = Rc::new(move || chat.stop(thread));
    round(
        if stopping {
            "Stopping"
        } else {
            "Stop generation"
        },
        Color {
            alpha: if stopping { 147 } else { 230 },
            ..destructive_color()
        },
        square.into(),
        (!stopping).then_some(press),
    )
}

/// The input is watched here alone, so typing does not rebuild the window.
fn primary(
    chat: &Chat,
    menus: &Menus,
    thread: Option<Uuid>,
    view: &ThreadView,
    input: &TextEditingController,
    submit: Rc<dyn Fn(Sending)>,
) -> Widget {
    if let (Some(asked), Some(thread)) = (&view.asked, thread) {
        let mut buttons = Vec::new();
        if asked.index > 0 {
            let chat = chat.clone();
            buttons.push(
                Button::new("Previous")
                    .style(ButtonStyle::new().height(28.0))
                    .on_click(move || chat.previous_question(thread))
                    .into(),
            );
        }
        let label = match (asked.is_last(), asked.index) {
            (false, _) => "Next question",
            (true, 0) => "Submit answer",
            (true, _) => "Submit answers",
        };
        buttons.push(
            Button::new(label)
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Primary)
                        .background(primary_color())
                        .foreground(Color::WHITE)
                        .height(28.0)
                        .border_radius(14.0)
                        .padding(EdgeInsets::symmetric(16.0, 0.0)),
                )
                .on_click(move || submit(Sending::Plain))
                .into(),
        );
        buttons.push(stop(chat, thread, view.stopping));
        return Row::new(buttons)
            .spacing(8.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into();
    }
    let (chat, input) = (chat.clone(), input.clone());
    let (running, stopping) = (view.running, view.stopping);
    let pictures = menus.pictures.clone();
    let steers = chat.steers(view.options.model.provider);
    let typed = menus.typed.clone();
    Builder::new(move |_| {
        typed.get();
        let filled = !input.text().trim().is_empty() || !pictures.attached(thread).is_empty();
        if running
            && !filled
            && let Some(thread) = thread
        {
            return stop(&chat, thread, stopping);
        }
        let (label, glyph) = match (running, steers) {
            (false, _) => ("Submit message", None),
            (true, true) => ("Steer message", Some("corner-up-right")),
            (true, false) => ("Queue message", Some("list-plus")),
        };
        let ink = if filled { Color::WHITE } else { muted_color() };
        round(
            label,
            if filled {
                primary_color()
            } else {
                crate::theme::rgba(24, 24, 27, 31)
            },
            glyph.map_or_else(|| compose_send(ink), |name| icon(name, 16.0, ink)),
            filled.then(|| {
                let submit = submit.clone();
                let press: Rc<dyn Fn()> = Rc::new(move || submit(Sending::Plain));
                press
            }),
        )
    })
    .into()
}

fn questions(chat: &Chat, thread: Uuid, asked: &Asked) -> Widget {
    let question = &asked.request.questions[asked.index];
    let total = asked.request.questions.len();
    let picks = asked.picks.get(&question.id);
    let mut rows: Vec<Widget> = vec![
        Row::new([
            text(&question.header, 12.0, FontWeight::W500, muted_color()),
            Spacer::new().into(),
            text(
                &if total > 1 {
                    format!("{} of {total}", asked.index + 1)
                } else {
                    String::new()
                },
                12.0,
                FontWeight::W400,
                muted_color(),
            ),
        ])
        .into(),
        Text::new(&question.text)
            .style(
                typography::interface()
                    .font_size(14.0)
                    .font_weight(FontWeight::W500)
                    .color(ink_color()),
            )
            .into(),
    ];
    if question.multiple {
        rows.push(text(
            "Select one or more options.",
            12.0,
            FontWeight::W400,
            muted_color(),
        ));
    }
    rows.extend(question.options.iter().map(|option| {
        let selected = picks.is_some_and(|picks| picks.contains(&option.label));
        let (chat, label) = (chat.clone(), option.label.clone());
        let mark: Widget = if question.multiple {
            crate::chat_markdown_view::checkbox(selected)
        } else {
            Container::new()
                .width(14.0)
                .height(14.0)
                .decoration(
                    BoxDecoration::new()
                        .border(Border::new(
                            if selected { 4.0 } else { 1.0 },
                            if selected {
                                primary_color()
                            } else {
                                crate::theme::rgba(212, 212, 216, 255)
                            },
                        ))
                        .border_radius(BorderRadius::circular(7.0)),
                )
                .into()
        };
        let mut words = vec![text(&option.label, 14.0, FontWeight::W500, ink_color())];
        if !option.description.is_empty() {
            words.push(
                Text::new(&option.description)
                    .style(typography::interface().font_size(12.0).color(muted_color()))
                    .max_lines(Some(2))
                    .overflow(TextOverflow::Ellipsis)
                    .into(),
            );
        }
        let tall = !option.description.is_empty();
        Button::with_child(
            &option.label,
            Row::new([
                mark,
                Expanded::new(
                    Column::new(words)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Start),
                )
                .into(),
            ])
            .spacing(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(if tall { 52.0 } else { 32.0 })
                .border_radius(8.0)
                .background(if selected {
                    hover_color()
                } else {
                    Color::TRANSPARENT
                })
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || chat.pick(thread, &label))
        .into()
    }));
    Container::new()
        .padding(EdgeInsets::from_ltrb(16.0, 12.0, 16.0, 4.0))
        .decoration(
            BoxDecoration::new().directional_border(BorderDirectional::only(
                BorderSide::NONE,
                BorderSide::NONE,
                BorderSide::NONE,
                BorderSide::solid(rule_color(), 1.0),
            )),
        )
        .child(
            Column::new(rows)
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_search_needs_every_word_in_any_order() {
        let opus = catalog::MODELS
            .iter()
            .find(|model| model.id == "claude-opus-5-5")
            .unwrap();
        assert!(matches(opus, "5.5 opus"));
        assert!(matches(opus, ""));
        assert!(!matches(opus, "opus gpt"));
    }
}
