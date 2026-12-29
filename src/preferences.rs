//! The settings pages whose values live in `settings.json`: Appearance, Chat
//! and notifications. Reference: T3 Code v0.1.11 SettingsPanels.tsx,
//! AppearanceSettingsPanel.tsx and settingsLayout.tsx.

mod theme_panel;

#[cfg(all(test, unix))]
pub(crate) use theme_panel::TEST_STORE;

use crate::{
    empty_workspace::{muted_color, rule_color},
    popover,
    provider_settings::settings_switch,
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    agent::catalog::{self, ExtraModel},
    profile::{Profile, Provider},
    settings::{Choice, ColorScheme, Settings, WritingStyle},
    themes::{self, BadTheme, Library, Theme},
};
use incular::{
    gestures::GestureCallbacks,
    prelude::*,
    widgets::{GestureDetector, MenuController},
};
use std::{borrow::Cow, cell::RefCell, collections::HashMap, path::Path, rc::Rc};

fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}

/// The settings that are typed keep their fields while the app runs.
const LOCATION: &str = "Worktree location";
const PREFIX: &str = "Branch prefix";
const THEME_FILE: &str = "Add a theme";
const THEME_NAME: &str = "New theme's name";
const THEME_BACKGROUND: &str = "New theme's background";
const THEME_ACCENT: &str = "New theme's accent";
const INTERFACE_FONT: &str = "Interface font";
const PROMPT_FONT: &str = "Prompt font";
const TERMINAL_FONT: &str = "Terminal font";
const CODE_FONT: &str = "Monospace font";
const INSTRUCTIONS: &str = "Custom instructions";

#[derive(Clone)]
pub struct Preferences {
    profile: Option<Profile>,
    current: Signal<Rc<Settings>>,
    error: Signal<Option<String>>,
    menus: Rc<RefCell<HashMap<&'static str, MenuController>>>,
    fields: Rc<HashMap<&'static str, TextEditingController>>,
    themes: Rc<RefCell<Library>>,
    panel: Rc<theme_panel::ThemePanel>,
}

impl Preferences {
    pub fn new(profile: Option<Profile>) -> Self {
        let mut error = None;
        let mut current = match profile.as_ref().map(Profile::settings) {
            Some(Ok(settings)) => settings,
            Some(Err(cause)) => {
                error = Some(format!("Could not load settings: {cause}"));
                Settings::default()
            }
            None => Settings::default(),
        };
        if let Some(profile) = &profile {
            butler::online::Shelf::new(profile.directory().into()).use_saved_models();
        }
        for model in &current.reported_models {
            catalog::offer(model);
        }
        for (provider, ids) in &current.custom_models {
            for id in ids {
                catalog::offer(&ExtraModel::typed(*provider, id));
            }
        }
        if let Some(profile) = &profile
            && let Ok(Some(layout)) = profile.take_diff_layout()
            && let Ok(moved) = profile.update_settings(|settings| settings.diff_layout = layout)
        {
            current = moved;
        }
        let field = |title, text: &str| {
            let input = TextEditingController::new();
            input.set_text(text);
            (title, input)
        };
        let fields = HashMap::from([
            field(THEME_FILE, ""),
            field(THEME_NAME, ""),
            field(THEME_BACKGROUND, ""),
            field(THEME_ACCENT, ""),
            field(INTERFACE_FONT, &current.interface_font),
            field(CODE_FONT, &current.code_font),
            field(PROMPT_FONT, &current.prompt_font),
            field(TERMINAL_FONT, &current.terminal_font),
            field(LOCATION, &current.worktree_location),
            field(PREFIX, &current.branch_prefix),
            field(INSTRUCTIONS, &current.writing_instructions),
        ]);
        let themes = Library::open(profile.as_ref().map(Profile::directory));
        Self {
            themes: Rc::new(RefCell::new(themes)),
            panel: Rc::new(theme_panel::ThemePanel::new()),
            profile,
            current: Signal::new(Rc::new(current)),
            error: Signal::new(error),
            menus: Rc::default(),
            fields: Rc::new(fields),
        }
    }

    pub fn directory(&self) -> Option<std::path::PathBuf> {
        Some(self.profile.as_ref()?.directory().to_owned())
    }

    pub fn get(&self) -> Rc<Settings> {
        self.current.get()
    }

    /// Change the settings on disk first, then what is on screen.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) {
        let result = match &self.profile {
            Some(profile) => profile.update_settings(change),
            None => {
                let mut settings = (*self.current.get()).clone();
                change(&mut settings);
                Ok(settings)
            }
        };
        match result {
            Ok(settings) => {
                self.error.set(None);
                self.current.set(Rc::new(settings));
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Could not save settings: {error}")));
            }
        }
    }

    /// Keep models that an installed agent offers beyond the listed ones.
    pub fn report_models(&self, models: Vec<ExtraModel>) {
        let fresh = models
            .into_iter()
            .filter(catalog::offer)
            .collect::<Vec<_>>();
        if !fresh.is_empty() {
            self.update(|settings| settings.reported_models.extend(fresh));
        }
    }

    /// One id on each line or between commas.
    pub fn save_custom_models(&self, provider: Provider, typed: &str) {
        let ids = typed
            .split([',', '\n'])
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if self
            .get()
            .custom_models
            .get(&provider)
            .unwrap_or(&Vec::new())
            == &ids
        {
            return;
        }
        for id in &ids {
            catalog::offer(&ExtraModel::typed(provider, id));
        }
        self.update(|settings| {
            if ids.is_empty() {
                settings.custom_models.remove(&provider);
            } else {
                settings.custom_models.insert(provider, ids);
            }
        });
    }

    pub fn dark(&self, system: Brightness) -> bool {
        match self.get().color_scheme {
            ColorScheme::System => system == Brightness::Dark,
            ColorScheme::Light => false,
            ColorScheme::Dark => true,
        }
    }

    /// Set the colors and fonts that the build which follows paints with.
    pub fn paint(&self, system: Brightness) {
        let settings = self.get();
        let dark = self.dark(system);
        let theme = if dark {
            &settings.dark_theme
        } else {
            &settings.light_theme
        };
        crate::theme::set_dark(dark);
        self.panel.painted(dark);
        crate::theme::set_colors(self.themes.borrow().colors(theme, dark));
        crate::theme::set_contrast(settings.contrast);
        typography::choose(&settings);
    }

    /// The themes that have colors for this scheme.
    fn theme(&self, title: &'static str, dark: bool) -> SettingsRow {
        let options = self
            .themes
            .borrow()
            .all()
            .filter(|theme| theme.colors(dark).is_some())
            .map(|theme| {
                let id = if theme.id == themes::STANDARD {
                    String::new()
                } else {
                    theme.id.clone()
                };
                (id, theme.name.clone().into())
            })
            .collect();
        let (description, field): (_, fn(&mut Settings) -> &mut String) = if dark {
            ("The colors while Butler is dark.", |settings| {
                &mut settings.dark_theme
            })
        } else {
            ("The colors while Butler is light.", |settings| {
                &mut settings.light_theme
            })
        };
        self.pick(title, description, field, options)
    }

    fn theme_file(&self) -> SettingsRow {
        let input = self.fields[THEME_FILE].clone();
        let commit: Rc<dyn Fn()> = {
            let (preferences, input) = (self.clone(), input.clone());
            Rc::new(move || {
                let typed = input.text().trim().to_owned();
                if typed.is_empty() {
                    return;
                }
                let added = preferences.themes.borrow_mut().add(Path::new(&typed));
                if preferences.wear(added) {
                    input.clear();
                }
            })
        };
        SettingsRow {
            title: THEME_FILE.into(),
            description: "Type the path of a T3 Code or VS Code theme file and press Enter.".into(),
            reset: None,
            control: text_field(&input, "/path/to/theme.json", commit),
        }
    }

    /// Choose a theme that was just added, for each scheme it has.
    fn wear(&self, added: Result<Theme, BadTheme>) -> bool {
        match added {
            Ok(theme) => {
                self.update(|settings| {
                    if theme.colors(false).is_some() {
                        settings.light_theme.clone_from(&theme.id);
                    }
                    if theme.colors(true).is_some() {
                        settings.dark_theme.clone_from(&theme.id);
                    }
                });
                true
            }
            Err(error) => {
                self.error.set(Some(error.to_string()));
                false
            }
        }
    }

    fn new_theme(&self) -> SettingsRow {
        let part = |title: &'static str, example: &str| {
            text_field(&self.fields[title], example, Rc::new(|| {}))
        };
        let preferences = self.clone();
        let make = Button::new("Make theme")
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Outline)
                    .height(30.0),
            )
            .on_click(move || {
                let typed = |title| preferences.fields[title].text();
                let made = preferences.themes.borrow_mut().make(
                    &typed(THEME_NAME),
                    &typed(THEME_BACKGROUND),
                    &typed(THEME_ACCENT),
                );
                preferences.wear(made);
            });
        SettingsRow {
            title: "Make a theme".into(),
            description:
                "Its other colors follow from these two. The same name again changes the theme."
                    .into(),
            reset: None,
            control: Column::new([
                part(THEME_NAME, "Theme name"),
                part(THEME_BACKGROUND, "Background, like #101418"),
                part(THEME_ACCENT, "Accent, like #ff8800"),
                make.into(),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::End)
            .into(),
        }
    }

    fn sizes(
        &self,
        title: &'static str,
        description: &'static str,
        sizes: std::ops::RangeInclusive<u8>,
        field: fn(&mut Settings) -> &mut u8,
    ) -> SettingsRow {
        let options = sizes.map(|size| (size, format!("{size} px").into()));
        self.pick(title, description, field, options.collect())
    }

    pub fn appearance(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![
                (
                    "Colors & themes",
                    vec![
                        self.select(
                            "Color scheme",
                            "Follow the system, or always use light or dark colors.",
                            |settings| &mut settings.color_scheme,
                        ),
                        self.theme("Light theme", false),
                        self.theme("Dark theme", true),
                        self.theme_file(),
                        self.search_themes(),
                        self.new_theme(),
                        self.edit_colors(),
                    ],
                ),
                (
                    "Interface",
                    vec![
                        self.pick(
                            "Contrast",
                            "Adjust the contrast of colors and borders across the interface.",
                            |settings| &mut settings.contrast,
                            (50..=200)
                                .step_by(10)
                                .map(|percent| (percent, format!("{percent}%").into()))
                                .collect(),
                        ),
                        self.select(
                            "Chat width",
                            "Set how wide messages and the composer can grow on large screens.",
                            |settings| &mut settings.chat_width,
                        ),
                    ],
                ),
                (
                    "Typography",
                    vec![
                        self.text(
                            INTERFACE_FONT,
                            "Everything outside code blocks and the terminal.",
                            "Inter",
                            |settings| &mut settings.interface_font,
                        ),
                        self.sizes(
                            "Interface font size",
                            "Everything outside code, prompts and the terminal.",
                            12..=20,
                            |settings| &mut settings.interface_font_size,
                        ),
                        self.text(
                            PROMPT_FONT,
                            "Only the box you write prompts in. Mono works well here.",
                            "Inter",
                            |settings| &mut settings.prompt_font,
                        ),
                        self.sizes(
                            "Prompt font size",
                            "Only the box you write prompts in.",
                            12..=20,
                            |settings| &mut settings.prompt_font_size,
                        ),
                        self.text(
                            CODE_FONT,
                            "Code blocks, diffs, and file previews.",
                            "Liberation Mono",
                            |settings| &mut settings.code_font,
                        ),
                        self.sizes(
                            "Monospace font size",
                            "Code blocks, diffs, and file previews.",
                            10..=18,
                            |settings| &mut settings.code_font_size,
                        ),
                        self.text(
                            TERMINAL_FONT,
                            "The terminal. Empty uses the monospace font.",
                            "Same as code",
                            |settings| &mut settings.terminal_font,
                        ),
                        self.sizes(
                            "Terminal font size",
                            "Only the terminal.",
                            8..=20,
                            |settings| &mut settings.terminal_font_size,
                        ),
                        self.switch(
                            "Word wrap",
                            "Wrap long lines in code blocks by default.",
                            |settings| &mut settings.word_wrap,
                        ),
                    ],
                ),
            ],
        )
    }

    pub fn chat(&self, compact: bool) -> Widget {
        const FOLLOW_UPS: &str = if cfg!(target_os = "macos") {
            "Queue follow-ups while the agent runs or steer the current run. Press ⌘ + Enter to do the opposite for one message."
        } else {
            "Queue follow-ups while the agent runs or steer the current run. Press Ctrl + Enter to do the opposite for one message."
        };
        self.page(
            compact,
            vec![
                (
                    "Composer",
                    vec![
                        self.select(
                            "Send shortcut",
                            "Choose when Enter sends a prompt or inserts a new line",
                            |settings| &mut settings.send_shortcut,
                        ),
                        self.switch(
                            "Show skills in slash menu",
                            "Also include skills in the / command menu. Skills always appear when you type $.",
                            |settings| &mut settings.show_skills_in_slash_menu,
                        ),
                    ],
                ),
                (
                    "Follow-ups",
                    vec![self.select("Follow-up behavior", FOLLOW_UPS, |settings| {
                        &mut settings.follow_up_behavior
                    })],
                ),
                (
                    "Activity",
                    vec![self.select(
                        "Tool calls in chat",
                        "Hide the commands, edits, and searches agents run. Hide successful keeps failures. Zen shows only final answers. Approvals, questions, and errors always show.",
                        |settings| &mut settings.tool_call_visibility,
                    )],
                ),
            ],
        )
    }

    pub fn new_threads(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![(
                "New threads",
                vec![self.select(
                    "Workspace",
                    "Where new threads start. A new worktree keeps the thread's changes in a folder and branch of its own.",
                    |settings| &mut settings.new_thread_place,
                )],
            )],
        )
    }

    pub fn diffs(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![(
                "Diffs",
                vec![
                    self.select(
                        "Diff layout",
                        "Show diffs stacked or side by side.",
                        |settings| &mut settings.diff_layout,
                    ),
                    self.switch(
                        "Hide whitespace changes",
                        "Set whether the diff panel ignores whitespace-only edits by default.",
                        |settings| &mut settings.hide_whitespace_changes,
                    ),
                    self.select(
                        "Default diff file state",
                        "Start with files expanded or collapsed in the diff panel.",
                        |settings| &mut settings.diff_files,
                    ),
                    self.select(
                        "Diff colors",
                        "Choose colors for additions and deletions, including change counts.",
                        |settings| &mut settings.diff_colors,
                    ),
                ],
            )],
        )
    }

    pub fn worktrees(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![
                (
                    "Creation",
                    vec![
                        self.text(
                            LOCATION,
                            "Folder where new worktrees are created, on any drive, such as ~/worktrees. Existing worktrees stay where they are. Leave empty to use Butler's own folder.",
                            "Butler's own folder",
                            |settings| &mut settings.worktree_location,
                        ),
                        self.switch(
                            "Start from remote",
                            "Uses the latest commit of the base branch's remote branch. Uses your local branch if that remote branch is missing.",
                            |settings| &mut settings.worktrees_from_remote,
                        ),
                    ],
                ),
                (
                    "Branches",
                    vec![self.text(
                        PREFIX,
                        "For example, butler or butler/ produces butler/add-search. Leave empty for no prefix.",
                        "No prefix",
                        |settings| &mut settings.branch_prefix,
                    )],
                ),
                (
                    "Cleanup",
                    vec![self.switch(
                        "Delete worktrees with deleted threads",
                        "Remove unused worktrees when archived threads are deleted. Worktrees with local changes are kept.",
                        |settings| &mut settings.delete_unused_worktrees,
                    )],
                ),
            ],
        )
    }

    pub fn notifications(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![(
                "Notifications",
                vec![self.select(
                    "Thread notifications",
                    "System alerts when a thread finishes, fails, or needs input or approval. Applies while Butler is open.",
                    |settings| &mut settings.notification_mode,
                )],
            )],
        )
    }

    pub fn display(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![(
                "Display",
                vec![self.select(
                    "Time format",
                    "System default follows your language's usual clock.",
                    |settings| &mut settings.time_format,
                )],
            )],
        )
    }

    pub fn background(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![(
                "Background activity",
                vec![self.switch(
                    "Keep awake while agents work",
                    "Stop the computer from going to sleep while agents are working, and let it sleep once they finish. Closing a laptop lid still puts it to sleep.",
                    |settings| &mut settings.keep_awake,
                )],
            )],
        )
    }

    pub fn auto_settle(&self, compact: bool) -> Widget {
        self.page(
            compact,
            vec![(
                "Auto-settle",
                vec![self.switch(
                    "Settle threads when their pull request merges",
                    "For threads with their own worktree and no newer commits. Un-settle one to keep it open.",
                    |settings| &mut settings.settle_on_merge,
                ), self.select(
                    "Auto-settle inactive threads",
                    "Sidebar threads with no activity for this long settle automatically. Any new activity un-settles a thread.",
                    |settings| &mut settings.auto_settle,
                )],
            )],
        )
    }

    pub fn confirmations(&self, compact: bool) -> Widget {
        page(
            compact,
            None,
            vec![(
                "Confirmations",
                vec![
                    self.switch(
                        "Archive confirmation",
                        "Ask before a thread is archived.",
                        |settings| &mut settings.confirm_archive,
                    ),
                    self.switch(
                        "Delete confirmation",
                        "Ask before deleting a thread and its chat history.",
                        |settings| &mut settings.confirm_delete,
                    ),
                ],
            )],
        )
    }

    pub fn source_control(&self, compact: bool) -> Widget {
        let style = self.get().writing_style;
        let mut rows = vec![self.select(
            "Commit and pull request writing",
            match style {
                WritingStyle::Repository => {
                    "Commit messages and pull request titles and descriptions match each project's history."
                }
                WritingStyle::Conventional => {
                    "Conventional Commit prefixes, with short pull request titles and descriptions."
                }
                WritingStyle::Custom => {
                    "Your instructions shape commit messages and pull request titles and descriptions."
                }
            },
            |settings| &mut settings.writing_style,
        )];
        if style == WritingStyle::Custom {
            rows.push(self.text(
                INSTRUCTIONS,
                "Told to the agent that writes them.",
                "Keep subjects under 50 characters",
                |settings| &mut settings.writing_instructions,
            ));
        }
        self.page(compact, vec![("Commits & pull requests", rows)])
    }

    fn page(&self, compact: bool, sections: Vec<(&str, Vec<SettingsRow>)>) -> Widget {
        page(compact, self.error.get(), sections)
    }

    /// Saved when the field loses focus or on Enter.
    fn text(
        &self,
        title: &'static str,
        description: &'static str,
        placeholder: &'static str,
        field: fn(&mut Settings) -> &mut String,
    ) -> SettingsRow {
        let input = self.fields[title].clone();
        let commit: Rc<dyn Fn()> = {
            let (preferences, input) = (self.clone(), input.clone());
            Rc::new(move || {
                let typed = input.text().trim().to_owned();
                if *field(&mut (*preferences.get()).clone()) != typed {
                    preferences.update(|settings| *field(settings) = typed);
                }
            })
        };
        let control = text_field(&input, placeholder, commit);
        let standard = field(&mut Settings::default()).clone();
        let changed = *field(&mut (*self.get()).clone()) != standard;
        let preferences = self.clone();
        SettingsRow {
            title: title.into(),
            description: description.into(),
            reset: changed.then(|| {
                let reset: Rc<dyn Fn()> = Rc::new(move || {
                    input.set_text(standard.clone());
                    preferences.update(|settings| *field(settings) = standard.clone());
                });
                reset
            }),
            control,
        }
    }

    fn row<T: PartialEq + Clone + 'static>(
        &self,
        title: &'static str,
        description: &'static str,
        field: fn(&mut Settings) -> &mut T,
        control: Widget,
    ) -> SettingsRow {
        let standard = field(&mut Settings::default()).clone();
        let changed = *field(&mut (*self.get()).clone()) != standard;
        let preferences = self.clone();
        SettingsRow {
            title: title.into(),
            description: description.into(),
            reset: changed.then(|| {
                let reset: Rc<dyn Fn()> = Rc::new(move || {
                    preferences.update(|settings| *field(settings) = standard.clone());
                });
                reset
            }),
            control,
        }
    }

    fn switch(
        &self,
        title: &'static str,
        description: &'static str,
        field: fn(&mut Settings) -> &mut bool,
    ) -> SettingsRow {
        let on = *field(&mut (*self.get()).clone());
        let preferences = self.clone();
        let control = settings_switch(title.to_owned(), on, false, true, move || {
            preferences.update(|settings| *field(settings) = !on);
        });
        self.row(title, description, field, control)
    }

    fn select<T: Choice>(
        &self,
        title: &'static str,
        description: &'static str,
        field: fn(&mut Settings) -> &mut T,
    ) -> SettingsRow {
        let options = T::ALL.iter().map(|&option| (option, option.label().into()));
        self.pick(title, description, field, options.collect())
    }

    /// One of a list that is only known now. A choice that is gone reads as
    /// the first.
    fn pick<T: PartialEq + Clone + 'static>(
        &self,
        title: &'static str,
        description: &'static str,
        field: fn(&mut Settings) -> &mut T,
        options: Vec<(T, Cow<'static, str>)>,
    ) -> SettingsRow {
        let current = field(&mut (*self.get()).clone()).clone();
        let at = options
            .iter()
            .position(|(option, _)| *option == current)
            .unwrap_or(0);
        let shown = options[at].1.clone();
        let menu = self.menus.borrow_mut().entry(title).or_default().clone();
        let trigger = Button::with_child(
            format!("{title}: {shown}"),
            Row::new([
                words(&shown, 14.0, FontWeight::W400, ink_color()),
                icon("chevron-down", 14.0, muted_color()),
            ])
            .spacing(8.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .height(28.0)
                .border_radius(8.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0)),
        )
        .on_click(popover::toggle(&menu));
        let close = menu.clone();
        let preferences = self.clone();
        let control = popover::panel(
            &menu,
            Size::new(260.0, 8.0 + 32.0 * options.len() as f32),
            trigger.into(),
            move || {
                let rows = options.iter().enumerate().map(|(index, (option, label))| {
                    let option = option.clone();
                    let (close, preferences) = (close.clone(), preferences.clone());
                    let mut line = vec![Widget::from(Expanded::new(words(
                        label,
                        14.0,
                        FontWeight::W400,
                        ink_color(),
                    )))];
                    if index == at {
                        line.push(icon("check", 14.0, ink_color()));
                    }
                    Button::with_child(
                        label.as_ref(),
                        Row::new(line)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .into(),
                    )
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(Color::TRANSPARENT)
                            .height(32.0)
                            .border_radius(6.0)
                            .padding(EdgeInsets::symmetric(8.0, 0.0)),
                    )
                    .on_click(move || {
                        close.close();
                        preferences.update(|settings| *field(settings) = option.clone());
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
        self.row(title, description, field, control)
    }
}

/// A field that commits on Enter and when it loses focus.
pub(crate) fn text_field(
    input: &TextEditingController,
    placeholder: &str,
    commit: Rc<dyn Fn()>,
) -> Widget {
    let entered = commit.clone();
    let editor = EditableText::new(input.clone())
        .center_single_line_vertically(true)
        .placeholder(placeholder)
        .placeholder_color(muted_color())
        .size(Size::new(0.0, 30.0))
        .content_padding(EdgeInsets::symmetric(10.0, 0.0))
        .style(typography::interface().font_size(14.0).color(ink_color()))
        .on_editing_complete(move || entered());
    GestureDetector::new(
        Container::new()
            .width(232.0)
            .height(30.0)
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(editor),
    )
    .callbacks(GestureCallbacks {
        on_focus_within: Some(Rc::new(move |focused| {
            if !focused {
                commit();
            }
        })),
        ..GestureCallbacks::default()
    })
    .into()
}

/// One page of Settings: titled cards of rows, under any error.
pub(crate) fn page(
    compact: bool,
    error: Option<String>,
    sections: Vec<(&str, Vec<SettingsRow>)>,
) -> Widget {
    let inset = if compact { 12.0 } else { 16.0 };
    let mut parts: Vec<Widget> = error
        .map(|error| {
            words(
                &error,
                13.0,
                FontWeight::W400,
                crate::ui::destructive_color(),
            )
        })
        .into_iter()
        .collect();
    parts.extend(sections.into_iter().map(|(title, rows)| {
        let mut card: Vec<Widget> = Vec::new();
        for row in rows {
            if !card.is_empty() {
                card.push(
                    Container::new()
                        .height(1.0)
                        .color(Color {
                            alpha: 128,
                            ..rule_color()
                        })
                        .into(),
                );
            }
            card.push(row.view(inset));
        }
        Column::new([
            Widget::from(
                Container::new()
                    .height(28.0)
                    .padding(EdgeInsets::symmetric(inset, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .child(words(title, 16.0, FontWeight::W600, ink_color())),
            ),
            Container::new()
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::white())
                        .border(Border::new(1.0, rule_color()))
                        .border_radius(BorderRadius::circular(12.0)),
                )
                .child(
                    Column::new(card)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into(),
        ])
        .spacing(8.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }));
    Column::new(parts)
        .spacing(32.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

pub(crate) struct SettingsRow {
    pub title: Cow<'static, str>,
    pub description: Cow<'static, str>,
    pub reset: Option<Rc<dyn Fn()>>,
    pub control: Widget,
}

impl SettingsRow {
    fn view(self, inset: f32) -> Widget {
        let mut heading = vec![words(&self.title, 14.0, FontWeight::W500, ink_color())];
        if let Some(reset) = self.reset {
            heading.push(
                Button::with_child(
                    format!("Reset {} to default", self.title.to_lowercase()),
                    icon("undo-2", 12.0, muted_color()),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .background(Color::TRANSPARENT)
                        .fixed_size(Size::new(20.0, 20.0))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || reset())
                .into(),
            );
        }
        let copy = Column::new([
            Row::new(heading)
                .spacing(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            words(&self.description, 12.0, FontWeight::W400, muted_color()),
        ])
        .spacing(4.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Start);
        let control = self.control;
        Container::new()
            .padding(EdgeInsets::symmetric(inset, 12.0))
            .child(LayoutBuilder::new(move |_, constraints| {
                if constraints.max_width() >= 512.0 {
                    Row::new([Widget::from(Expanded::new(copy.clone())), control.clone()])
                        .spacing(32.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .into()
                } else {
                    Column::new([Widget::from(copy.clone()), control.clone()])
                        .spacing(12.0)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Start)
                        .into()
                }
            }))
            .into()
    }
}

fn words(value: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(size * 1.45)
                .font_weight(weight)
                .color(color),
        )
        .into()
}
