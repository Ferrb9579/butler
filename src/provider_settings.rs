//! Local provider settings overlay. The canned provider is available to tests only.

use crate::about_settings;
use crate::empty_workspace::{space, white_color};
use crate::provider_programs::ProviderPrograms;
use crate::settings_icons::{icon, provider_brand};
use crate::typography;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::profile::{Profile, Provider};
use incular::{
    gestures::GestureCallbacks,
    prelude::*,
    widgets::{
        BackdropFilter, GestureDetector, HitTestBehavior, StackFit,
        internal::{ActionSurface, ExplicitSemantics},
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

// 8-bit sRGB conversions of the light OKLCH tokens in the pinned release CSS.
#[path = "keybinding_settings.rs"]
mod keybinding_settings;

fn page_color() -> Color {
    crate::theme::rgba(252, 252, 252, 255)
} // zinc-25
fn sidebar_color() -> Color {
    crate::theme::rgba(250, 250, 250, 255)
} // zinc-50
fn rule_color() -> Color {
    crate::theme::rgba(228, 228, 231, 255)
} // zinc-200
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 123, 255)
} // zinc-500
fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
} // zinc-900
fn selected_color() -> Color {
    crate::theme::rgba(24, 24, 27, 15)
} // foreground/6
fn list_hover_color() -> Color {
    crate::theme::rgba(250, 250, 250, 64)
} // muted/25
fn row_rule_color() -> Color {
    crate::theme::rgba(228, 228, 231, 128)
} // border/50
fn input_color() -> Color {
    crate::theme::rgba(212, 212, 216, 255)
} // zinc-300
fn primary_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}
fn sidebar_icon_color() -> Color {
    crate::theme::rgba(113, 113, 123, 217)
}
fn sidebar_muted_color() -> Color {
    crate::theme::rgba(113, 113, 123, 204)
}

#[derive(Debug, PartialEq)]
struct ProviderGeometry {
    sidebar: f32,
    page: f32,
    gutter: f32,
    card_height: Option<f32>,
}

// WorkspacePageContainer, SettingsSidebarNav, and @container/providers.
fn provider_geometry(
    viewport_width: f32,
    viewport_height: f32,
    modal_width: f32,
) -> ProviderGeometry {
    let sidebar = if viewport_width < 768.0 { 56.0 } else { 240.0 };
    let page = (modal_width - sidebar).clamp(0.0, 896.0);
    let gutter = if viewport_width < 640.0 { 20.0 } else { 24.0 };
    let card_height =
        (page - 2.0 * gutter >= 768.0).then(|| (viewport_height - 176.0).clamp(512.0, 704.0));
    ProviderGeometry {
        sidebar,
        page,
        gutter,
        card_height,
    }
}

// T3 Code v0.1.11 AppRouteModal.tsx:68–104. Current native window exposes
// no caption/safe-area insets to this layout; these dimensions are for zero inset.
#[derive(Debug, PartialEq)]
struct ModalGeometry {
    width: f32,
    height: f32,
    radius: f32,
    framed: bool,
}

fn modal_geometry(width: f32, height: f32) -> ModalGeometry {
    let framed = width >= 640.0;
    let inset = if width >= 1024.0 {
        40.0
    } else if framed {
        24.0
    } else {
        0.0
    };
    ModalGeometry {
        width: if framed {
            (width - 2.0 * inset).min(1280.0)
        } else {
            width
        },
        height: if framed {
            (height - 2.0 * inset).clamp(0.0, 960.0)
        } else {
            height
        },
        radius: if framed { 16.0 } else { 0.0 },
        framed,
    }
}

#[derive(Clone)]
pub struct Names {
    profile: Option<Profile>,
    committed: Signal<[String; Provider::COUNT]>,
    enabled: Signal<[bool; Provider::COUNT]>,
    inputs: [TextEditingController; Provider::COUNT],
    names_on_focus: Rc<RefCell<[Option<String>; Provider::COUNT]>>,
    error: Signal<Option<String>>,
}

impl Names {
    /// Whether each provider is enabled, in `Provider::ALL` order.
    pub fn enabled(&self) -> [bool; Provider::COUNT] {
        self.enabled.get()
    }

    pub fn new(profile: Option<Profile>) -> Self {
        let mut error = None;
        let committed = Provider::ALL.map(|provider| {
            if let Some(profile) = &profile {
                match profile.provider_name(provider) {
                    Ok(name) => return name,
                    Err(e) => error = Some(format!("Could not load a provider name: {e}")),
                }
            }
            provider.label().into()
        });
        let inputs = std::array::from_fn(|index| {
            let controller = TextEditingController::new();
            controller.set_text(committed[index].clone());
            controller
        });
        let enabled = Provider::ALL.map(|provider| match &profile {
            Some(profile) => match profile.provider_enabled(provider) {
                Ok(value) => value,
                Err(e) => {
                    error = Some(format!("Could not load provider enablement: {e}"));
                    false
                }
            },
            None => provider.enabled_by_default(),
        });
        Self {
            profile,
            committed: Signal::new(committed),
            enabled: Signal::new(enabled),
            inputs,
            names_on_focus: Rc::default(),
            error: Signal::new(error),
        }
    }

    pub fn turn_on(&self, provider: Provider) {
        if let Some(index) = Provider::ALL.iter().position(|each| *each == provider)
            && !self.enabled.get()[index]
        {
            self.toggle(index);
        }
    }

    fn toggle(&self, index: usize) {
        let mut enabled = self.enabled.get();
        let next = !enabled[index];
        let result = self
            .profile
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No local profile."))
            .and_then(|profile| profile.save_provider_enabled(Provider::ALL[index], next));
        match result {
            Ok(()) => {
                enabled[index] = next;
                self.enabled.set(enabled);
                self.error.set(None);
            }
            Err(error) => {
                self.error
                    .set(Some(format!("Could not change provider settings: {error}")));
            }
        }
    }

    // Mirrors DraftInput/useCommitOnBlur: a draft is private to the focused
    // field, and only a changed value is committed at focus loss. A
    // single-line EditableText already releases focus on non-IME Enter.
    fn editing_focus(&self, index: usize, focused: bool) {
        let saved = self.committed.get()[index].clone();
        if focused {
            self.names_on_focus.borrow_mut()[index] = Some(saved.clone());
            if self.inputs[index].text() != saved {
                self.inputs[index].set_text(saved);
            }
            return;
        }
        let Some(at_focus) = self.names_on_focus.borrow_mut()[index].take() else {
            return;
        };
        let next = self.inputs[index].text();
        if next != at_focus && next != saved {
            self.save(index, &next);
        } else if next != saved {
            self.inputs[index].set_text(saved);
        }
    }

    fn save(&self, index: usize, next: &str) {
        let result = self
            .profile
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No local profile."))
            .and_then(|profile| profile.save_provider_name(Provider::ALL[index], next));
        match result {
            Ok(name) => {
                self.inputs[index].set_text(name.clone());
                let mut saved = self.committed.get();
                saved[index] = name;
                self.committed.set(saved);
                self.error.set(None);
            }
            Err(e) => {
                self.error
                    .set(Some(format!("Could not save display name: {e}")));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Appearance,
    Chat,
    Providers,
    Threads,
    Scheduled,
    Worktrees,
    Projects,
    Diffs,
    SourceControl,
    Environments,
    About,
    Archive,
    Keybindings,
    Licenses,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Chat => "Chat",
            Self::Providers => "Providers",
            Self::Threads => "Threads",
            Self::Scheduled => "Scheduled tasks",
            Self::Worktrees => "Worktrees",
            Self::Projects => "Projects",
            Self::Diffs => "Diffs & pull requests",
            Self::SourceControl => "Source control & issues",
            Self::Environments => "Environments",
            Self::About => "About",
            Self::Archive => "Archive",
            Self::Keybindings => "Keybindings",
            Self::Licenses => "Open source licenses",
        }
    }

    fn sidebar(self) -> Self {
        match self {
            Self::Licenses => Self::About,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteTarget {
    AddProjectStartsIn,
    CloneHostFolders,
    OpenSourceLicenses,
    Providers,
    Keybindings,
    Themes,
}

#[derive(Clone)]
pub struct Navigation {
    preferences: crate::preferences::Preferences,
    section: Signal<Section>,
    expanded: Signal<Option<usize>>,
    search: crate::settings_search::Search,
    /// Has the keys while nothing in Settings asks for them.
    keys: FocusNode,
    shown: Rc<Cell<bool>>,
    sidebar_scroll: ScrollController,
    /// Kept here, or each change on a page would send it back to its top.
    page_scroll: ScrollController,
    card_scroll: ScrollController,
    license_search: about_settings::LicenseSearch,
    keybindings: keybinding_settings::Keybindings,
    archive: crate::archive_settings::Archive,
    terminal_close: crate::terminal_close_setting::Preference,
    projects: crate::project_settings::Projects,
    schedules: crate::schedule_settings::ScheduledTasks,
    chat: crate::agent_chat::Chat,
}

impl Navigation {
    pub fn archive(&self) -> &crate::archive_settings::Archive {
        &self.archive
    }

    pub fn new(
        archive: crate::archive_settings::Archive,
        local_keys: crate::local_keybindings::LocalKeybindings,
        terminal_close: crate::terminal_close_setting::Preference,
        preferences: crate::preferences::Preferences,
        projects: crate::project_settings::Projects,
        schedules: crate::schedule_settings::ScheduledTasks,
        chat: crate::agent_chat::Chat,
    ) -> Self {
        Self {
            chat,
            schedules,
            projects,
            preferences,
            archive,
            terminal_close,
            section: Signal::new(Section::Providers),
            expanded: Signal::new(None),
            search: crate::settings_search::Search::new(),
            keys: FocusNode::new(),
            shown: Rc::default(),
            sidebar_scroll: ScrollController::default(),
            page_scroll: ScrollController::default(),
            card_scroll: ScrollController::default(),
            license_search: about_settings::LicenseSearch::new(),
            keybindings: keybinding_settings::Keybindings::new(local_keys),
        }
    }

    /// Called only by the local application's successful desktop bootstrap.
    pub(crate) fn attach_owned_keybindings(&self, profile: butler::profile::Profile) {
        self.keybindings.attach_owned_desktop(profile);
    }

    pub fn open_providers(&self) {
        self.sidebar_scroll.jump_to(0.0);
        self.navigate(Section::Providers);
    }

    pub fn open_from_palette(&self, target: PaletteTarget) {
        self.sidebar_scroll.jump_to(0.0);
        let section = match target {
            PaletteTarget::AddProjectStartsIn | PaletteTarget::CloneHostFolders => Section::Threads,
            PaletteTarget::OpenSourceLicenses => Section::About,
            PaletteTarget::Providers => Section::Providers,
            PaletteTarget::Keybindings => Section::Keybindings,
            PaletteTarget::Themes => Section::Appearance,
        };
        self.navigate(section);
    }

    pub fn poll(
        &self,
        cx: &incular::runtime::BuildContext,
        visible: bool,
        archive_restored: impl Fn(uuid::Uuid, &butler::threads::Workspace) + Clone + 'static,
    ) {
        if self.shown.replace(visible) != visible {
            if visible {
                // Once it is on the screen it takes the keys from the page
                // behind it.
                let keys = self.keys.clone();
                cx.spawn_into(async {}, move |_, _| {
                    if !keys.has_focus() {
                        keys.request_focus();
                    }
                });
            } else {
                self.search.clear();
            }
        }
        // Explicit Archive actions still settle if Settings is closed.
        self.archive.poll_mutations(cx, archive_restored);
        self.keybindings.poll(cx);
        if visible && self.section.get() == Section::Archive {
            self.archive.poll(cx);
        } else {
            self.archive.pause_clock();
            if visible && self.section.get() == Section::Keybindings {
                self.archive.poll_keybinding_scope(cx);
            }
        }
    }

    pub fn open_projects(&self) {
        self.navigate(Section::Projects);
    }

    fn navigate(&self, section: Section) {
        if self.section.get() != section {
            self.page_scroll.jump_to(0.0);
            self.archive.dismiss_delete();
            self.projects.close();
            if section == Section::Projects {
                self.projects.refresh();
            }
            if section == Section::Archive {
                self.archive.refresh();
            } else if section == Section::Keybindings {
                self.archive.refresh_keybinding_scope();
            }
            self.expanded.set(None);
            self.license_search.reset();
            self.keybindings.reset();
            self.section.set(section);
        }
    }
}

pub fn overlay(
    workspace: Widget,
    device: &str,
    navigation: Navigation,
    provider_selection: Signal<usize>,
    names: Names,
    programs: ProviderPrograms,
    project_base: crate::thread_settings::ProjectBase,
    go_back: impl Fn() + Clone + 'static,
    #[cfg(test)] fixture_enabled: Signal<bool>,
) -> Widget {
    let section = navigation.section.get();
    let expanded = navigation.expanded.get();
    let selected = provider_selection.get();
    let saved = names.committed.get();
    let enabled = names.enabled.get();
    let name_error = names.error.get();
    let device = device.to_owned();
    let archive = navigation.archive.clone();
    let projects = navigation.projects.clone();
    let (find, keys) = (navigation.search.focus.clone(), navigation.keys.clone());
    let modal = LayoutBuilder::new(move |_, constraints| {
        let width = constraints.max_width();
        let height = constraints.max_height();
        let g = modal_geometry(width, height);
        let layout = provider_geometry(width, height, g.width);
        let compact = width < 640.0;
        let first = Container::new()
            .width(layout.sidebar - 1.0)
            .color(sidebar_color())
            .child(
                SingleChildScrollView::new(sidebar(
                    layout.sidebar == 56.0,
                    section,
                    navigation.clone(),
                ))
                .controller(navigation.sidebar_scroll.clone()),
            );
        let body: Widget = match section {
            Section::General => Column::new([
                navigation.preferences.notifications(compact),
                navigation.terminal_close.section(compact),
                navigation.preferences.display(compact),
                navigation.preferences.background(compact),
            ])
            .spacing(32.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .main_axis_size(MainAxisSize::Min)
            .into(),
            Section::Appearance => navigation.preferences.appearance(compact),
            Section::Chat => navigation.preferences.chat(compact),
            Section::Providers => details(
                &device,
                &layout,
                compact,
                selected,
                provider_selection.clone(),
                navigation.card_scroll.clone(),
                names.clone(),
                &programs,
                &saved,
                enabled,
                name_error.as_deref(),
                #[cfg(test)]
                fixture_enabled.clone(),
            ),
            Section::Threads => Column::new([
                crate::thread_settings::view(project_base.clone(), compact),
                navigation.preferences.new_threads(compact),
                navigation.preferences.auto_settle(compact),
                navigation.preferences.confirmations(compact),
            ])
            .spacing(32.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .main_axis_size(MainAxisSize::Min)
            .into(),
            Section::Scheduled => navigation.schedules.view(),
            Section::Projects => navigation.projects.view(compact),
            Section::Worktrees => navigation.preferences.worktrees(compact),
            Section::Diffs => navigation.preferences.diffs(compact),
            Section::SourceControl => navigation.preferences.source_control(compact),
            Section::Environments => navigation.chat.servers().view(&navigation.chat, &device),
            Section::Archive => navigation.archive.view(device.clone(), compact),
            Section::Keybindings => Column::new([
                navigation
                    .archive
                    .keybinding_scope_header(device.clone(), compact),
                navigation.keybindings.view(compact),
            ])
            .spacing(32.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .main_axis_size(MainAxisSize::Min)
            .into(),
            Section::About => {
                let nav = navigation.clone();
                about_settings::about(compact, move || nav.navigate(Section::Licenses))
            }
            Section::Licenses => {
                let nav = navigation.clone();
                about_settings::licenses(
                    compact,
                    expanded,
                    move |value| {
                        nav.expanded.set(value);
                    },
                    navigation.license_search.clone(),
                )
            }
        };
        // Each page has rows of its own. One that took over another page's row
        // could paint a control where that row had it (INCULAR-GAPS.md, IG-028).
        let body = body.with_key(ValueKey::new(section as u64));
        let detail = settings_page(
            &layout,
            section,
            compact,
            body,
            navigation.page_scroll.clone(),
            go_back.clone(),
        );
        let row = Row::new(vec![
            Widget::from(first),
            Container::new().width(1.0).color(rule_color()).into(),
            Expanded::new(detail).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
        let radius = BorderRadius::all(Radius::circular(g.radius));
        let mut decoration = BoxDecoration::new()
            .color(page_color())
            .border_radius(radius);
        if g.framed {
            // Tailwind shadow-2xl/40: 0px 25px 50px -12px, black at 40%.
            decoration = decoration
                .border(Border::new(1.0, rule_color()))
                .box_shadow([BoxShadow::new(
                    Color::rgba(0, 0, 0, 102),
                    Offset::new(0.0, 25.0),
                    50.0,
                    -12.0,
                )]);
        }
        let box_position = Rect::from_origin_size(
            Offset::new((width - g.width) / 2.0, (height - g.height) / 2.0),
            Size::new(g.width, g.height),
        );
        let close_from_backdrop = go_back.clone();
        let backdrop = GestureDetector::new(BackdropFilter::new(
            GaussianBlur::uniform(4.0),
            // index.css dialog-backdrop: background at 60% opacity, blur 4px.
            Container::new().color(crate::theme::rgba(252, 252, 252, 153)),
        ))
        .behavior(HitTestBehavior::Opaque)
        // A tap has to start on the backdrop. A release over the card does not close it.
        .on_tap_up(move |tap| {
            if !box_position.contains(tap.global_position) {
                close_from_backdrop();
            }
        });
        let panel = GestureDetector::new(
            Container::new()
                .width(g.width)
                .height(g.height)
                .decoration(decoration)
                .child(ClipRRect::new(radius, row)),
        )
        .behavior(HitTestBehavior::Opaque);
        Stack::new(vec![
            workspace.clone(),
            backdrop.into(),
            Container::new()
                .alignment(Alignment::CENTER)
                .child(panel)
                .into(),
        ])
        .fit(StackFit::Expand)
        .into()
    });
    let modal = projects.confirmation_overlay(archive.confirmation_overlay(modal.into()));
    Focus::new(modal)
        .node(keys)
        .include_semantics(false)
        .skip_traversal(true)
        .on_key_event(move |node, event| {
            if !event.state.is_down() || event.is_composing {
                return KeyEventResult::Ignored;
            }
            if event.code == Code::Slash && node.has_primary_focus() {
                find.request_focus();
                return KeyEventResult::Handled;
            }
            KeyEventResult::Ignored
        })
        .into()
}

fn sidebar(compact: bool, active: Section, navigation: Navigation) -> Widget {
    let query = navigation.search.query();
    let mut rows = vec![
        if compact {
            nav("Search", false, true)
        } else {
            search_row(&navigation)
        },
        space(8.0),
    ];
    if !compact && !query.is_empty() {
        rows.extend(search_results(&query, &navigation));
        return Container::new()
            .padding(EdgeInsets::symmetric(8.0, 8.0))
            .child(
                Column::new(rows)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into();
    }
    for (heading, section) in [
        (
            "",
            &[
                "General",
                "Appearance",
                "Chat",
                "Diffs & pull requests",
                "Keybindings",
                "Voice",
                "SnapShots",
            ][..],
        ),
        (
            "Agents",
            &[
                "Providers",
                "Threads",
                "Browser",
                "Devices",
                "Scheduled tasks",
            ][..],
        ),
        (
            "Code",
            &["Projects", "Source control & issues", "Worktrees"][..],
        ),
        ("Connections", &["Environments", "Sharing & access"][..]),
        ("More", &["Maintenance", "Labs", "About", "Archive"][..]),
    ] {
        if !heading.is_empty() {
            rows.push(space(16.0));
            if compact {
                rows.extend([
                    Container::new().height(1.0).color(rule_color()).into(),
                    space(16.0),
                ]);
            } else if heading != "More" {
                rows.push(
                    Container::new()
                        .height(16.0)
                        .padding(EdgeInsets::symmetric(8.0, 0.0))
                        .alignment(Alignment::CENTER_LEFT)
                        .child(styled(
                            heading,
                            12.0,
                            16.0,
                            FontWeight::W500,
                            sidebar_muted_color(),
                        ))
                        .into(),
                );
                rows.push(space(4.0));
            }
        }
        for (index, item) in section.iter().enumerate() {
            if index > 0 {
                rows.push(space(4.0));
            }
            let destination = match *item {
                "General" => Some(Section::General),
                "Appearance" => Some(Section::Appearance),
                "Chat" => Some(Section::Chat),
                "Providers" => Some(Section::Providers),
                "Threads" => Some(Section::Threads),
                "Scheduled tasks" => Some(Section::Scheduled),
                "Worktrees" => Some(Section::Worktrees),
                "Projects" => Some(Section::Projects),
                "Diffs & pull requests" => Some(Section::Diffs),
                "Source control & issues" => Some(Section::SourceControl),
                "Environments" => Some(Section::Environments),
                "About" => Some(Section::About),
                "Archive" => Some(Section::Archive),
                "Keybindings" => Some(Section::Keybindings),
                _ => None,
            };
            let selected = destination.is_some_and(|section| section == active.sidebar());
            let content = nav(item, selected, compact);
            if let Some(destination) = destination {
                let nav = navigation.clone();
                rows.push(
                    Widget::from(
                        ActionSurface::with_child(content)
                            .label(*item)
                            .size(Size::new(0.0, 32.0))
                            .mouse_cursor(incular::widgets::MouseCursor::Click)
                            .hover_color(if selected {
                                Color::TRANSPARENT
                            } else {
                                list_hover_color()
                            })
                            .on_press(move || nav.navigate(destination)),
                    )
                    .semantics(
                        ExplicitSemantics::new(SemanticRole::Button)
                            .label(*item)
                            .state(SemanticState {
                                enabled: true,
                                focusable: true,
                                selected,
                                ..SemanticState::default()
                            })
                            .actions([SemanticActionKind::Focus, SemanticActionKind::Activate]),
                    ),
                );
            } else {
                rows.push(content);
            }
        }
    }
    Container::new()
        .padding(EdgeInsets::symmetric(8.0, 8.0))
        .child(
            Column::new(rows)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn search_row(navigation: &Navigation) -> Widget {
    let open = navigation.clone();
    let field = navigation
        .search
        .field(move |section| open.navigate(section));
    let end = if navigation.search.query().is_empty() {
        Container::new()
            .width(20.0)
            .height(20.0)
            .alignment(Alignment::CENTER)
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(24, 24, 27, 18))
                    .border_radius(BorderRadius::all(Radius::circular(4.0))),
            )
            .child(styled("/", 12.0, 16.0, FontWeight::W400, muted_color()))
            .into()
    } else {
        let search = navigation.search.clone();
        ActionSurface::with_child(icon("x", 12.0, muted_color()))
            .label("Clear settings search")
            .size(Size::new(20.0, 20.0))
            .on_press(move || {
                search.clear();
                search.focus.request_focus();
            })
            .into()
    };
    Container::new()
        .height(32.0)
        .padding(EdgeInsets::symmetric(8.0, 0.0))
        .child(
            Row::new([
                icon("Search", 16.0, sidebar_icon_color()),
                Expanded::new(field).into(),
                end,
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

fn search_results(query: &str, navigation: &Navigation) -> Vec<Widget> {
    let found = crate::settings_search::matches(query);
    if found.is_empty() {
        return vec![
            Container::new()
                .padding(EdgeInsets::symmetric(8.0, 24.0))
                .alignment(Alignment::CENTER)
                .child(styled(
                    "No settings found",
                    12.0,
                    16.0,
                    FontWeight::W400,
                    sidebar_muted_color(),
                ))
                .into(),
        ];
    }
    let chosen = navigation.search.chosen();
    found
        .into_iter()
        .enumerate()
        .map(|(index, (title, section))| {
            let open = navigation.clone();
            let line = |text: &str, size: f32, color| -> Widget {
                Text::new(text)
                    .style(
                        typography::interface()
                            .font_size(size)
                            .line_height_absolute(size + 6.0)
                            .color(color),
                    )
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis)
                    .into()
            };
            let words = Column::new([
                line(title, 14.0, ink_color()),
                line(section.title(), 11.0, sidebar_muted_color()),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Start);
            let row = Container::new()
                .padding(EdgeInsets::symmetric(10.0, 4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(if index == chosen {
                            white_color()
                        } else {
                            Color::TRANSPARENT
                        })
                        .border_radius(BorderRadius::all(Radius::circular(8.0))),
                )
                .child(
                    Row::new([
                        icon(section.title(), 16.0, sidebar_icon_color()),
                        Expanded::new(words).into(),
                    ])
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                );
            ActionSurface::with_child(row)
                .label(format!("{title}, {}", section.title()))
                .size(Size::new(0.0, 45.0))
                .mouse_cursor(incular::widgets::MouseCursor::Click)
                .on_press(move || {
                    open.search.clear();
                    open.navigate(section);
                })
                .into()
        })
        .collect()
}

fn nav(text: &str, selected: bool, compact: bool) -> Widget {
    let search = text == "Search";
    let mut items = vec![icon(
        text,
        16.0,
        if selected {
            ink_color()
        } else {
            sidebar_icon_color()
        },
    )];
    if !compact {
        let color = if selected {
            ink_color()
        } else {
            sidebar_muted_color()
        };
        let words = Text::new(text)
            .style(
                typography::interface()
                    .font_size(14.0)
                    .line_height_absolute(20.0)
                    .font_weight(FontWeight::W500)
                    .color(color),
            )
            .max_lines(Some(1))
            .overflow(TextOverflow::Ellipsis);
        items.push(Expanded::new(words).into());
    }
    Container::new()
        .height(32.0)
        .padding(EdgeInsets::symmetric(if search { 8.0 } else { 10.0 }, 0.0))
        .alignment(if compact {
            Alignment::CENTER
        } else {
            Alignment::CENTER_LEFT
        })
        .decoration(
            BoxDecoration::new()
                .color(if selected {
                    white_color()
                } else {
                    Color::TRANSPARENT
                })
                .border_radius(BorderRadius::all(Radius::circular(8.0))),
        )
        .child(
            Row::new(items)
                .spacing(8.0)
                .main_axis_size(if search && !compact {
                    MainAxisSize::Max
                } else {
                    MainAxisSize::Min
                })
                .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

fn provider_mark(provider: Provider) -> Widget {
    Container::new()
        .width(20.0)
        .height(20.0)
        .alignment(Alignment::CENTER)
        .child(provider_brand(
            provider.label(),
            16.0,
            crate::theme::rgba(24, 24, 27, 204),
            crate::theme::is_dark(),
        ))
        .into()
}

fn provider_name_label(name: &str, size: f32, height: f32, weight: FontWeight) -> Widget {
    Text::new(name)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(height)
                .font_weight(weight)
                .color(ink_color()),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

// Setting rows use their own CSS container's content box, not the window
// width or the breakpoint for splitting the provider list from its editor.
fn display_name_control_width(content_width: f32) -> Option<f32> {
    (content_width >= 512.0).then_some(224.0)
}

fn display_name_row(compact: bool, selected: usize, names: Names) -> Widget {
    let layout = LayoutBuilder::new(move |_, constraints| {
        let width = display_name_control_width(constraints.max_width());
        let rename = names.clone();
        let mut field = Container::new()
            .height(if compact { 32.0 } else { 28.0 })
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, input_color()))
                    .border_radius(BorderRadius::all(Radius::circular(8.0))),
            )
            .child(
                GestureDetector::new(
                    EditableText::new(names.inputs[selected].clone())
                        .center_single_line_vertically(true)
                        .placeholder("Provider display name")
                        .content_padding(EdgeInsets::symmetric(9.0, 0.0))
                        .style(
                            typography::interface()
                                .font_size(if compact { 16.0 } else { 14.0 })
                                .color(ink_color()),
                        ),
                )
                .callbacks(GestureCallbacks {
                    on_focus_within: Some(Rc::new(move |focused| {
                        rename.editing_focus(selected, focused);
                    })),
                    ..GestureCallbacks::default()
                }),
            );
        let title = styled("Display name", 14.0, 20.0, FontWeight::W500, ink_color());
        if let Some(width) = width {
            field = field.width(width);
            Row::new(vec![Widget::from(Expanded::new(title)), field.into()])
                .spacing(32.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into()
        } else {
            Column::new(vec![title, field.into()])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .spacing(12.0)
                .into()
        }
    });
    Container::new()
        .padding(EdgeInsets::symmetric(
            if compact { 12.0 } else { 16.0 },
            12.0,
        ))
        .child(layout)
        .into()
}

fn binary_path_row(compact: bool, provider: Provider, programs: ProviderPrograms) -> Widget {
    let input = programs.input(provider);
    typed_row(
        compact,
        "Binary path",
        "Leave empty to find the program on PATH.",
        provider.program(),
        input,
        Rc::new(move || programs.save(provider)),
    )
}

fn models_row(compact: bool, provider: Provider, programs: ProviderPrograms) -> Widget {
    let input = programs.models_input(provider);
    typed_row(
        compact,
        "Custom models",
        "Ids of models that the picker does not list yet, separated by commas.",
        "model-id, another-id",
        input,
        Rc::new(move || programs.save_models(provider)),
    )
}

fn typed_row(
    compact: bool,
    title: &'static str,
    description: &'static str,
    placeholder: &'static str,
    input: TextEditingController,
    save: Rc<dyn Fn()>,
) -> Widget {
    let copy = Column::new([
        styled(title, 14.0, 20.0, FontWeight::W500, ink_color()),
        styled(description, 12.0, 16.0, FontWeight::W400, muted_color()),
    ])
    .spacing(4.0)
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Start);
    let layout = LayoutBuilder::new(move |_, constraints| {
        let save = save.clone();
        let mut field = Container::new()
            .height(if compact { 32.0 } else { 28.0 })
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, input_color()))
                    .border_radius(BorderRadius::all(Radius::circular(8.0))),
            )
            .child(
                GestureDetector::new(
                    EditableText::new(input.clone())
                        .center_single_line_vertically(true)
                        .placeholder(placeholder)
                        .content_padding(EdgeInsets::symmetric(9.0, 0.0))
                        .style(
                            typography::interface()
                                .font_size(if compact { 16.0 } else { 14.0 })
                                .color(ink_color()),
                        ),
                )
                .callbacks(GestureCallbacks {
                    on_focus_within: Some(Rc::new(move |focused| {
                        if !focused {
                            save();
                        }
                    })),
                    ..GestureCallbacks::default()
                }),
            );
        match display_name_control_width(constraints.max_width()) {
            Some(width) => {
                field = field.width(width);
                Row::new([Widget::from(Expanded::new(copy.clone())), field.into()])
                    .spacing(32.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into()
            }
            None => Column::new([Widget::from(copy.clone()), field.into()])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .spacing(12.0)
                .into(),
        }
    });
    Container::new()
        .padding(EdgeInsets::symmetric(
            if compact { 12.0 } else { 16.0 },
            12.0,
        ))
        .child(layout)
        .into()
}

fn details(
    device: &str,
    layout: &ProviderGeometry,
    compact: bool,
    selected: usize,
    selection: Signal<usize>,
    card_scroll: ScrollController,
    names: Names,
    programs: &ProviderPrograms,
    saved: &[String; Provider::COUNT],
    enabled: [bool; Provider::COUNT],
    name_error: Option<&str>,
    #[cfg(test)] fixture_enabled: Signal<bool>,
) -> Widget {
    let choice_buttons: Vec<Widget> = saved
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let (selection, scroll) = (selection.clone(), card_scroll.clone());
            let checked = enabled[index];
            let row_status = if checked {
                programs.status(Provider::ALL[index])
            } else {
                "Disabled".into()
            };
            let select_label = format!("Select {name}");
            let row_selected = selected == index;
            let text = Column::new(vec![
                provider_name_label(name, 14.0, 20.0, FontWeight::W500),
                space(2.0),
                styled(
                    &row_status,
                    12.0,
                    18.0,
                    FontWeight::W400,
                    sidebar_muted_color(),
                ),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Start);
            let inner = Widget::from(
                ActionSurface::with_child(
                    Container::new()
                        .padding(EdgeInsets::symmetric(
                            if compact { 12.0 } else { 16.0 },
                            12.0,
                        ))
                        .alignment(Alignment::CENTER_LEFT)
                        .child(
                            Row::new(vec![
                                provider_mark(Provider::ALL[index]),
                                Expanded::new(text).into(),
                            ])
                            .spacing(12.0)
                            .cross_axis_alignment(CrossAxisAlignment::Start),
                        ),
                )
                .label(select_label.clone())
                .size(Size::new(0.0, 71.0))
                .mouse_cursor(incular::widgets::MouseCursor::Click)
                .hover_color(if row_selected {
                    Color::TRANSPARENT
                } else {
                    list_hover_color()
                })
                .on_press(move || {
                    scroll.jump_to(0.0);
                    selection.set(index);
                }),
            )
            .semantics(
                ExplicitSemantics::new(SemanticRole::Button)
                    .label(select_label)
                    .state(SemanticState {
                        enabled: true,
                        focusable: true,
                        toggled: Some(row_selected),
                        ..SemanticState::default()
                    })
                    .actions([SemanticActionKind::Focus, SemanticActionKind::Activate]),
            );
            let toggle = names.clone();
            Container::new()
                .height(71.0)
                .padding(EdgeInsets::from_ltrb(
                    0.0,
                    0.0,
                    if compact { 12.0 } else { 16.0 },
                    0.0,
                ))
                .color(if selected == index {
                    selected_color()
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    Row::new(vec![
                        Widget::from(Expanded::new(inner)),
                        provider_switch(format!("Enable {name}"), checked, compact, move || {
                            toggle.toggle(index)
                        }),
                    ])
                    .spacing(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into()
        })
        .collect();
    let mut choices: Vec<Widget> = choice_buttons
        .into_iter()
        .flat_map(|row| {
            [
                row,
                Container::new().height(1.0).color(row_rule_color()).into(),
            ]
        })
        .collect();
    choices.push(
        Container::new()
            .height(44.0)
            .padding(EdgeInsets::symmetric(
                if compact { 12.0 } else { 16.0 },
                0.0,
            ))
            .alignment(Alignment::CENTER_LEFT)
            .child(
                Row::new(vec![
                    icon("plus", 16.0, muted_color()),
                    styled("Add provider", 14.0, 20.0, FontWeight::W400, muted_color()),
                ])
                .spacing(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into(),
    );
    let account_rows =
        programs
            .account_settings()
            .view(Provider::ALL[selected], &programs, programs.clipboard());
    let detail_state = if enabled[selected] {
        programs.status(Provider::ALL[selected])
    } else {
        "Disabled".into()
    };
    let inset = if compact { 12.0 } else { 16.0 };
    let inset_content = |child: Widget| {
        Widget::from(
            Container::new()
                .padding(EdgeInsets::symmetric(inset, 0.0))
                .child(child),
        )
    };
    let section_title = |text| {
        inset_content(
            Container::new()
                .height(28.0)
                .alignment(Alignment::CENTER_LEFT)
                .child(styled(text, 16.0, 24.0, FontWeight::W600, ink_color()))
                .into(),
        )
    };
    let mut property_rows = vec![
        inset_content(
            Container::new()
                .height(28.0)
                .child(
                    Row::new(vec![
                        provider_mark(Provider::ALL[selected]),
                        Expanded::new(provider_name_label(
                            &saved[selected],
                            16.0,
                            24.0,
                            FontWeight::W600,
                        ))
                        .into(),
                    ])
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into(),
        ),
        space(10.0),
        Container::new()
            .padding(EdgeInsets::symmetric(inset, 12.0))
            .child(
                Column::new(vec![
                    styled("Status", 14.0, 20.0, FontWeight::W500, ink_color()),
                    space(6.0),
                    styled(&detail_state, 12.0, 16.0, FontWeight::W400, muted_color()),
                ])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Start),
            )
            .into(),
        Container::new().height(1.0).color(row_rule_color()).into(),
        display_name_row(compact, selected, names.clone()),
        Container::new().height(1.0).color(row_rule_color()).into(),
        binary_path_row(compact, Provider::ALL[selected], programs.clone()),
        Container::new().height(1.0).color(row_rule_color()).into(),
        models_row(compact, Provider::ALL[selected], programs.clone()),
    ];
    if let Some(error) = name_error {
        property_rows.push(inset_content(label(
            error,
            13.0,
            FontWeight::W400,
            muted_color(),
        )));
    }
    property_rows.extend([
        space(24.0),
        section_title("Setup"),
        space(10.0),
        inset_content(
            Column::new(account_rows)
                .spacing(10.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into(),
        ),
    ]);
    let properties = Column::new(property_rows)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
    let choices = Column::new(choices)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
    let properties = Container::new()
        .padding(EdgeInsets::symmetric(0.0, 16.0))
        .child(properties);
    let card: Widget = if let Some(height) = layout.card_height {
        Container::new()
            .height(height)
            .child(
                Row::new(vec![
                    Widget::from(
                        Container::new()
                            .width(271.0)
                            .child(SingleChildScrollView::new(choices)),
                    ),
                    Container::new()
                        .width(1.0)
                        .color(crate::theme::rgba(228, 228, 231, 153))
                        .into(),
                    Expanded::new(SingleChildScrollView::new(properties).controller(card_scroll))
                        .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    } else {
        Column::new(vec![
            Widget::from(choices),
            Container::new()
                .height(1.0)
                .color(crate::theme::rgba(228, 228, 231, 153))
                .into(),
            properties.into(),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    };
    let radius = BorderRadius::all(Radius::circular(12.0));
    let provider_box: Widget = Container::new()
        .decoration(
            BoxDecoration::new()
                .color(page_color())
                .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 153)))
                .border_radius(radius),
        )
        .child(ClipRRect::new(radius, card))
        .into();
    let scope_pair = |prefix, value, device_icon| {
        Row::new(vec![
            styled(prefix, 14.0, 20.0, FontWeight::W400, muted_color()),
            chip(value, compact, device_icon),
        ])
        .spacing(6.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
    };
    let mut content = vec![
        Widget::from(
            Container::new()
                .padding(EdgeInsets::symmetric(inset, 0.0))
                .child(
                    Wrap::new(vec![
                        Widget::from(scope_pair("Applying settings for", "All projects", false)),
                        scope_pair("on", device, true).into(),
                    ])
                    .spacing(6.0)
                    .run_spacing(4.0),
                ),
        ),
        space(32.0),
        Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(inset, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(styled(
                "Providers",
                16.0,
                24.0,
                FontWeight::W600,
                ink_color(),
            ))
            .into(),
        space(10.0),
    ];
    #[cfg(test)]
    if fixture_enabled.get() {
        content.push(label(
            "Offline test provider enabled",
            14.0,
            FontWeight::W500,
            ink_color(),
        ));
    } else {
        content.push(action("Enable offline test provider", move || {
            fixture_enabled.set(true);
        }));
    }
    content.push(provider_box);
    Column::new(content)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn settings_page(
    layout: &ProviderGeometry,
    section: Section,
    compact: bool,
    content: Widget,
    scroll: ScrollController,
    go_back: impl Fn() + 'static,
) -> Widget {
    let gap = if compact { 8.0 } else { 12.0 };
    let close_size = if compact { 32.0 } else { 28.0 };
    let heading = Container::new()
        .height(48.0)
        .padding(EdgeInsets::from_ltrb(20.0, 0.0, 8.0, 0.0))
        .child(
            Row::new(vec![
                breadcrumb_label("Settings", muted_color()),
                SizedBox::new().width(gap).into(),
                breadcrumb_label("/", muted_color()),
                SizedBox::new().width(gap).into(),
                breadcrumb_label(section.title(), ink_color()),
                Spacer::new().into(),
                Button::with_child(
                    "Back to workspace",
                    icon("close", if compact { 18.0 } else { 16.0 }, muted_color()),
                )
                .style(
                    ButtonStyle::new()
                        .fixed_size(Size::new(close_size, close_size))
                        .variant(ButtonVariant::Ghost)
                        .background(Color::TRANSPARENT)
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(go_back)
                .into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center),
        );

    Column::new(vec![
        Widget::from(heading),
        Container::new().height(1.0).color(rule_color()).into(),
        Expanded::new(
            SingleChildScrollView::new(
                Container::new().alignment(Alignment::TOP_CENTER).child(
                    Container::new()
                        .width(layout.page)
                        .padding(EdgeInsets::from_ltrb(
                            layout.gutter,
                            24.0,
                            layout.gutter,
                            48.0,
                        ))
                        .child(content),
                ),
            )
            .controller(scroll),
        )
        .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn chip(text: &str, compact: bool, device_icon: bool) -> Widget {
    let mut items = Vec::new();
    if device_icon {
        items.push(icon("cloud", 14.0, muted_color()));
    }
    items.push(styled(
        text,
        if compact { 16.0 } else { 14.0 },
        20.0,
        FontWeight::W500,
        ink_color(),
    ));
    items.push(icon(
        "chevron-down",
        14.0,
        crate::theme::rgba(113, 113, 123, 179),
    ));
    Container::new()
        .height(if compact { 32.0 } else { 28.0 })
        .padding(EdgeInsets::symmetric(10.0, 0.0))
        .alignment(Alignment::CENTER)
        .decoration(
            BoxDecoration::new()
                .color(white_color())
                .border(Border::new(1.0, input_color()))
                .border_radius(BorderRadius::all(Radius::circular(8.0))),
        )
        .child(
            Row::new(items)
                .spacing(6.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

fn breadcrumb_label(text: &str, color: Color) -> Widget {
    styled(text, 14.0, 20.0, FontWeight::W500, color)
}

// T3 components/ui/switch.tsx default size and light theme, using a low-level action.
fn provider_switch(
    label: String,
    checked: bool,
    compact: bool,
    click: impl Fn() + 'static,
) -> Widget {
    settings_switch(label, checked, compact, true, click)
}

pub(crate) fn settings_switch(
    label: String,
    checked: bool,
    compact: bool,
    enabled: bool,
    click: impl Fn() + 'static,
) -> Widget {
    let unit = if compact { 20.0 } else { 16.0 };
    let size = Size::new(unit * 2.0 - 2.0, unit + 2.0);
    let thumb = unit - 2.0;
    let surface = Container::new()
        .width(size.width)
        .height(size.height)
        .padding(EdgeInsets::all(2.0))
        .alignment(if checked {
            Alignment::CENTER_RIGHT
        } else {
            Alignment::CENTER_LEFT
        })
        .decoration(
            BoxDecoration::new()
                .color(if checked {
                    primary_color()
                } else {
                    input_color()
                })
                .border_radius(BorderRadius::all(Radius::circular(size.height / 2.0))),
        )
        .child(
            Container::new().width(thumb).height(thumb).decoration(
                BoxDecoration::new()
                    .color(page_color())
                    .border_radius(BorderRadius::all(Radius::circular(thumb / 2.0))),
            ),
        );
    Widget::from(
        ActionSurface::with_child(surface)
            .label(label.clone())
            .size(size)
            .enabled(enabled)
            .mouse_cursor(incular::widgets::MouseCursor::Click)
            .on_press(click),
    )
    .semantics(
        ExplicitSemantics::new(SemanticRole::Switch)
            .label(label)
            .state(SemanticState {
                enabled,
                focusable: enabled,
                checked: Some(checked.into()),
                ..SemanticState::default()
            })
            .actions([SemanticActionKind::Focus, SemanticActionKind::Activate]),
    )
}

fn label(text: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    let height = match size {
        12.0 | 13.0 => 16.0,
        14.0 => 20.0,
        _ => 24.0,
    };
    styled(text, size, height, weight, color)
}

fn styled(text: &str, size: f32, height: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(height)
                .font_weight(weight)
                .color(color),
        )
        .into()
}

pub fn action(text: &str, click: impl Fn() + 'static) -> Widget {
    Button::new(text)
        .style(
            ButtonStyle::new()
                .height(28.0)
                .background(page_color())
                .foreground(ink_color())
                .variant(ButtonVariant::Ghost)
                .text_style(typography::interface().font_size(14.0)),
        )
        .on_click(click)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_display_name_stacks_below_its_own_content_breakpoint() {
        assert_eq!(display_name_control_width(0.0), None);
        assert_eq!(display_name_control_width(511.99), None);
        assert_eq!(display_name_control_width(512.0), Some(224.0));
        assert_eq!(display_name_control_width(620.0), Some(224.0));
    }

    #[test]
    fn t3_modal_breakpoints_and_caps_at_zero_native_inset() {
        for (width, height, expected) in [
            (639.0, 800.0, (639.0, 800.0, 0.0, false)),
            (640.0, 800.0, (592.0, 752.0, 16.0, true)),
            (1023.0, 800.0, (975.0, 752.0, 16.0, true)),
            (1024.0, 800.0, (944.0, 720.0, 16.0, true)),
            (1280.0, 800.0, (1200.0, 720.0, 16.0, true)),
            (1920.0, 1200.0, (1280.0, 960.0, 16.0, true)),
        ] {
            let g = modal_geometry(width, height);
            assert_eq!((g.width, g.height, g.radius, g.framed), expected);
        }
    }

    #[test]
    fn providers_uses_viewport_and_container_breakpoints_separately() {
        let geometry = |w, h| provider_geometry(w, h, modal_geometry(w, h).width);
        assert_eq!(
            geometry(639.0, 800.0),
            ProviderGeometry {
                sidebar: 56.0,
                page: 583.0,
                gutter: 20.0,
                card_height: None
            }
        );
        assert_eq!(geometry(767.0, 800.0).sidebar, 56.0);
        assert_eq!(geometry(768.0, 800.0).sidebar, 240.0);
        assert_eq!(geometry(1135.0, 800.0).card_height, None);
        assert_eq!(geometry(1136.0, 800.0).card_height, Some(624.0));
        assert_eq!(
            geometry(1280.0, 800.0),
            ProviderGeometry {
                sidebar: 240.0,
                page: 896.0,
                gutter: 24.0,
                card_height: Some(624.0)
            }
        );
        assert_eq!(geometry(1280.0, 640.0).card_height, Some(512.0));
        assert_eq!(geometry(1280.0, 1100.0).card_height, Some(704.0));
    }
}
