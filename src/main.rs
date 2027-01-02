use butler::RealPath;
mod about_settings;
mod account_settings;
mod action_controls;
mod agent_chat;
mod agent_composer;
mod agent_timeline;
mod archive_notice;
mod archive_settings;
mod assistant_markdown;
mod branch_lookup;
mod branch_menu;
mod chat_markdown_view;
mod checkout;
mod code_colors;
mod composer_drafts;
mod composer_menu;
mod dialogs;
mod diff_base_refs;
mod diff_file_tree;
mod diff_find;
mod diff_panel;
mod diff_panel_lookup;
mod diff_panel_view;
mod diff_test_paths;
mod diffs_page;
mod empty_workspace;
mod explorer_tree;
mod file_breadcrumb_menu;
mod file_editor;
mod file_explorer;
mod file_markdown_view;
mod file_media;
mod file_mentions;
mod file_picker;
mod file_resize;
mod folder_paste;
mod git_commit_dialog;
mod git_commit_session;
mod git_controls;
mod issues_page;
mod large_file_pane;
mod limits_panel;
mod local_keybindings;
mod merge_watch;
mod message_jump;
mod message_search;
mod open_in;
#[cfg(test)]
mod painted_letters;
mod pictures;
mod popover;
mod preferences;
mod project_favicon;
mod project_icon_view;
mod project_identity;
mod project_picker;
mod project_settings;
mod provider_programs;
mod provider_settings;
mod pull_requests_page;
mod question;
mod review_file;
mod review_list;
mod review_word_marks;
mod right_panel_layout;
mod root_palette;
mod saved_composer;
mod saved_view_menu;
mod schedule_settings;
mod server_list;
mod servers;
mod settings_icons;
mod settings_search;
mod shell_keys;
mod sidebar_search;
#[cfg(test)]
mod speed_test;
mod stash_drawer;
mod tab_drag;
mod terminal_close_setting;
mod terminal_panel;
mod theme;
mod thread_commands;
mod thread_details;
mod thread_find;
mod thread_find_bar;
mod thread_list;
mod thread_rows;
mod thread_settings;
mod thread_title;
mod tooltip;
mod trail;
mod typography;
mod ui;
mod usage_page;
mod welcome;
mod workspace;
mod worktree_choice;

use butler::{
    clone_runner,
    clone_stage::{CloneDestination, CloneWorkspace},
    landing::{Landing, resolve_landing},
    managed_projects,
    onboarding::{Route, StartupEvidence},
    places::Move,
    profile::Profile,
    projects::{LocalProject, LocalProjects},
    remote,
    remote_projects::{self, RemoteProject},
    settings::{Choice, ColorScheme, DiffColors},
    threads::{Conversation, ThreadStore, Workspace},
};
use incular::prelude::*;
use project_picker::{LocalBrowse, NewProject, Picker, ProjectRequest, RemoteFlow, ThreadProjects};
use std::{
    cell::{Cell, RefCell},
    env,
    path::{Path, PathBuf},
    rc::Rc,
};
use thread_commands::{Command, Step};

/// The thread's terminals that go on at its server come back to their panels.
fn adopt_terminals(
    cx: &BuildContext,
    chat: &agent_chat::Chat,
    scope: &right_panel_layout::Scope,
    panels: [&terminal_panel::Panel; 2],
) {
    let size = terminal_panel::INITIAL;
    for (place, worker) in chat
        .servers()
        .more_terminals(&scope.root, scope.thread, size)
    {
        let Some(panel) = panels.into_iter().find(|panel| panel.place() == place) else {
            continue;
        };
        let (panel, scope) = (panel.clone(), scope.clone());
        cx.spawn_into(std::future::ready(()), move |_, _| {
            if let Err(error) = panel.adopt(&scope, worker) {
                eprintln!("Butler: could not show a server's terminal: {error}");
            }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    incular::run(application(profile_root(), local_home(), machine_label())?)?;
    Ok(())
}

type CloneTransport = fn(&str, &CloneWorkspace) -> std::io::Result<()>;

/// What can open in place of a thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SidePage {
    PullRequests,
    Issues,
    Diffs,
    Usage,
}

#[derive(Clone, Copy)]
enum ProjectAction {
    Open,
    Create,
    Clone,
}

enum ProjectWork {
    AddFolder(PathBuf),
    Create(String),
    Clone {
        remote: RemoteProject,
        destination: CloneDestination,
    },
}

fn application(
    state: Option<PathBuf>,
    home: Option<PathBuf>,
    device: String,
) -> Result<Application, Box<dyn std::error::Error>> {
    application_with_transport(state, home, device, clone_runner::clone_https)
}

fn application_with_transport(
    state: Option<PathBuf>,
    home: Option<PathBuf>,
    device: String,
    clone_transport: CloneTransport,
) -> Result<Application, Box<dyn std::error::Error>> {
    application_with_services(
        state,
        home,
        device,
        clone_transport,
        branch_lookup::Lookup::default(),
        #[cfg(test)]
        None,
    )
}

fn application_with_services(
    state: Option<PathBuf>,
    home: Option<PathBuf>,
    device: String,
    clone_transport: CloneTransport,
    workspace_branch: branch_lookup::Lookup,
    #[cfg(test)] review_services: Option<diff_panel::ReviewServices>,
) -> Result<Application, Box<dyn std::error::Error>> {
    typography::register();
    let settings_open = Signal::new(false);
    let settings_provider = Signal::new(0_usize);
    let settings_guided = Rc::new(Cell::new(false));
    #[cfg(test)]
    let fixture_enabled = Signal::new(false);
    #[cfg(test)]
    let fixture = offline_fixture::Fixture::new(state.clone());
    let profile = state.as_ref().map(Profile::new);
    let sidebar_open = Signal::new(
        profile
            .as_ref()
            .and_then(|p| p.sidebar_open().ok())
            .unwrap_or(true),
    );
    let provider_names = provider_settings::Names::new(profile.clone());
    let project_base = thread_settings::ProjectBase::new(profile.clone());
    let terminal_close = terminal_close_setting::Preference::new(profile.clone());
    let history_store = state.as_ref().map(ThreadStore::new);
    let archive_undo = archive_notice::Undo::default();
    let details_profile = state.clone();
    let details_clipboard = thread_details::ClipboardWriter::default();
    let clipboard_for_rows = details_clipboard.clone();
    let clipboard_for_chat = details_clipboard.clone();
    let unsent_saved_drafts = composer_drafts::Drafts::new(state.clone());
    let preferences = preferences::Preferences::new(profile.clone());
    let chat = agent_chat::Chat::new(state.clone(), preferences.clone());
    let account_clipboard = chat.programs().clipboard().clone();
    let composer_menus = agent_composer::Menus::new(state.clone(), preferences.clone());
    let shelf = state.clone().map(butler::online::Shelf::new);
    let threads_state = state.clone();
    let projects = state.map(LocalProjects::new);
    let local_keys = local_keybindings::LocalKeybindings::new(profile.as_ref());
    let project_pages = project_settings::Projects::new(projects.clone());
    let thread_history = thread_list::ThreadList::new(history_store.clone(), projects.clone());
    let schedules = schedule_settings::ScheduledTasks::new(
        chat.clone(),
        threads_state.clone(),
        projects.clone(),
        thread_history.clone(),
    );
    let settings_navigation = provider_settings::Navigation::new(
        archive_settings::Archive::new(history_store.clone(), projects.clone()),
        local_keys.clone(),
        terminal_close.clone(),
        preferences.clone(),
        project_pages.clone(),
        schedules.clone(),
        chat.clone(),
    );
    let saved_project = projects.as_ref().map(LocalProjects::list).transpose();
    let active_project = Signal::new(
        saved_project
            .as_ref()
            .ok()
            .and_then(|p| p.as_ref())
            .and_then(|p| p.first())
            .cloned(),
    );
    let history_error = Signal::new(thread_history.refresh());
    let selected_thread = Signal::new(None::<Conversation>);
    let message_jump = Signal::new(None::<message_jump::Jump>);
    let posted_message_jump = Cell::new(None);
    let thread_find_input = TextEditingController::new();
    let thread_title_editor = thread_title::Editor::default();
    let open_checkout = checkout::OpenCheckout::new(&selected_thread, &active_project, {
        let chat = chat.clone();
        move |project| chat.draft_checkout(project)
    });
    let details_visibility = thread_details::Visibility::new(details_profile);
    let picker_error = Signal::new(
        saved_project
            .err()
            .map(|e| format!("Could not load saved projects: {e}")),
    );
    let picker = Signal::new(Picker::Closed);
    let root_palette = root_palette::RootPalette::new();
    let right_layout = right_panel_layout::Layout::default();
    let terminal_clipboard = terminal_panel::ClipboardBridge::default();
    let terminals_close_preference = terminal_close.clone();
    let terminals = terminal_panel::Panel::default()
        .with_close_preference(terminal_close)
        .with_clipboard(terminal_clipboard.clone())
        .with_keybindings(local_keys.clone());
    let drawer_terminals = terminal_panel::Panel::default()
        .with_close_preference(terminals_close_preference.clone())
        .with_clipboard(terminal_clipboard.clone())
        .with_drawer_profile(profile.clone())
        .with_keybindings(local_keys.clone());
    let measured_drawer_thread = Cell::new(None);
    // Tests read no records of the person who runs them, and stay offline.
    let (places, shelf) = if cfg!(test) {
        Default::default()
    } else {
        let shelf = shelf.unwrap_or_default();
        shelf.keep_models_new();
        (butler::usage::Places::of_user(), shelf)
    };
    let usage_page =
        usage_page::UsagePage::new(places, shelf, chat.programs().clone(), preferences.clone());
    // The page that is open in place of a thread. Choosing a thread leaves it.
    let side_page = Signal::new(None::<(SidePage, Option<uuid::Uuid>)>);
    let diffs_from_pull = Rc::new(Cell::new(false));
    let github = {
        use butler::diff_fetch::GitHub;
        let tools = chat.programs().tools();
        if cfg!(test) {
            // Nothing answers there, which leaves the stand-in for gh.
            GitHub::at("http://127.0.0.1:9/", tools)
        } else {
            GitHub::new(tools)
        }
    };
    let diffs_page = diffs_page::DiffsPage::new(
        std::sync::Arc::new(github),
        preferences.clone(),
        details_clipboard.clone(),
    );
    let action_controls =
        action_controls::ActionControls::new(preferences.clone(), drawer_terminals.clone());
    let right_persistence = Rc::new(right_panel_layout::Persistence::new(profile.clone()));
    let diff_panel = diff_panel::Pane::new(
        profile.clone(),
        preferences.clone(),
        details_clipboard.clone(),
    )
    .with_panel_layout(right_layout.clone());
    let git_controls = git_controls::GitControls::for_chat(&chat);
    let merge_watch = merge_watch::MergeWatch::new(git_controls.clone(), threads_state.clone());
    let pull_requests = pull_requests_page::PullRequests::new(
        git_controls.clone(),
        projects.clone(),
        preferences.clone(),
        {
            let watch = merge_watch.clone();
            Rc::new(move || watch.look_soon())
        },
    );
    let issues =
        issues_page::Issues::new(git_controls.clone(), projects.clone(), preferences.clone());
    let branch_menu = branch_menu::BranchMenu::new(git_controls.clone());
    let worktree_choice = worktree_choice::WorktreeChoice::new(
        git_controls.clone(),
        preferences.clone(),
        projects
            .as_ref()
            .map(|projects| projects.data_dir().to_owned()),
    );
    settings_navigation.archive().clean_with({
        let (git, preferences) = (git_controls.clone(), preferences.clone());
        Rc::new(move |root| {
            let clean = preferences.get().delete_unused_worktrees;
            clean.then(|| git.runner(root).ok()).flatten()
        })
    });
    let commit_session = git_commit_session::Session::default();
    #[cfg(test)]
    let commit_session = if let Some(services) = review_services.as_ref() {
        commit_session.with_test_services(services)
    } else {
        commit_session
    };
    #[cfg(test)]
    let diff_panel = if let Some(services) = review_services {
        diff_panel.with_test_services(services)
    } else {
        diff_panel
    };
    let files = file_picker::Files::new(profile.clone(), details_clipboard.clone())
        .with_panel_layout(right_layout.clone())
        .with_mixed_review(diff_panel.clone())
        .with_terminal_panel(terminals.clone());
    let hydrate_right_panel = {
        let persistence = right_persistence.clone();
        let layout = right_layout.clone();
        let files = files.clone();
        Rc::new(move |turn: &Conversation| persistence.prepare(turn, &layout, &files))
    };
    let local_browse = LocalBrowse::new();
    let path = TextEditingController::new();
    let new_project = NewProject::new();
    let remote_flow = RemoteFlow::new();
    let thread_projects = ThreadProjects::new();
    let sidebar_search = sidebar_search::Search::new();
    let shelves = thread_rows::Shelves::default();
    let servers = server_list::Servers::default();
    let thread_question = question::Question::default();
    let trail = trail::Trail::default();
    let open_in = open_in::OpenIn::new(profile.clone());
    let message_lookup = message_search::Lookup::default();
    let palette_message_lookup = message_search::Lookup::default();
    let project_icon_lookup = project_icon_view::Lookup::default();
    let project_icon_revision = Signal::new(0_u64);
    let message_history_revision = Signal::new(0_u64);
    // Show a conversation's latest saved text wherever it is listed or open.
    let conversation_saved: Rc<dyn Fn(Conversation)> = {
        let history = thread_history.clone();
        let error = history_error.clone();
        let revision = message_history_revision.clone();
        let selected = selected_thread.clone();
        let branch = workspace_branch.clone();
        Rc::new(move |turn: Conversation| {
            branch.look_again();
            error.set(history.refresh());
            revision.set(revision.get().wrapping_add(1));
            if selected.get().is_some_and(|open| open.id == turn.id) {
                selected.set(Some(turn));
            }
        })
    };
    chat.on_saved({
        let saved = conversation_saved.clone();
        move |turn| saved(turn)
    });
    chat.servers().on_picked({
        let (chat, active) = (chat.clone(), active_project.clone());
        let error = picker_error.clone();
        move |place| {
            // Without a project here, the server's own one is opened.
            if active.get().is_none() {
                match chat.adopt_project(place) {
                    Ok(project) => {
                        active.set(Some(project));
                    }
                    Err(problem) => {
                        error.set(Some(format!("Could not open the project: {problem}")));
                    }
                }
            }
        }
    });
    // How new each server project's files on screen are.
    let looked_at = RefCell::new(std::collections::HashMap::<PathBuf, u64>::new());
    let project_busy = Signal::new(false);
    let queued_project = Rc::new(RefCell::new(None::<ProjectWork>));
    // Where the computer's own folder chooser should open, once asked for.
    let folder_wanted = Signal::new(None::<Option<PathBuf>>);
    // A folder to open in the editor picked last.
    let favorite_wanted = Signal::new(None::<PathBuf>);
    let completed = profile
        .as_ref()
        .map(Profile::onboarding_completed)
        .transpose();
    if matches!(completed, Ok(Some(true)))
        && let Some(profile) = &profile
    {
        settings_navigation.attach_owned_keybindings(profile.clone());
    }
    let initial_route = StartupEvidence {
        enabled: true,
        hydrated: true,
        previously_completed: matches!(completed, Ok(Some(true))),
        bootstrapped: true,
        authoritative: true,
        workspace_authoritative: true,
        provenance_authoritative: true,
        catalog_ready: true,
        server_config_available: true,
        fresh_workspace: true,
        ..Default::default()
    }
    .resolve()
    .route;
    let route = Signal::new(initial_route);
    let shell_keys = shell_keys::ShellKeys::new(local_keys.clone());
    {
        let files = files.clone();
        shell_keys.set_tab_drag_cancel(Rc::new(move || files.cancel_tab_drag()));
    }
    shell_keys.set_review_find({
        let review = diff_panel.clone();
        let open_checkout = open_checkout.clone();
        let (side_page, diffs) = (side_page.clone(), diffs_page.clone());
        move |code, shift| {
            if let Some((page, _)) = side_page.get_untracked() {
                return page == SidePage::Diffs && diffs.find_shortcut(code, shift);
            }
            open_checkout.thread().is_some_and(|(thread, root)| {
                review.active_in(&right_panel_layout::Scope { root, thread })
                    && review.find_shortcut(code, shift)
            })
        }
    });
    shell_keys.set_modal_dismiss({
        let session = commit_session.clone();
        let terminals = terminals.clone();
        let controls = git_controls.clone();
        move || {
            if terminals.close_is_pending() {
                // The shared alert consumes Escape in the focus route.
                true
            } else if session.is_open() {
                session.close();
                true
            } else if controls.is_asking() {
                controls.cancel();
                true
            } else {
                false
            }
        }
    });
    let error = Signal::new(completed.err().map(|error| error.to_string()));
    let agents_open = Signal::new(true);
    let scratch_open = Signal::new(false);
    project_pages.on_change({
        let (list, error) = (thread_history.clone(), history_error.clone());
        let (active, selected) = (active_project.clone(), selected_thread.clone());
        let scratch = scratch_open.clone();
        let projects = projects.clone();
        move |change| {
            use project_settings::Change;
            let current = active.get();
            match change {
                Change::Renamed(project) => {
                    if current.is_some_and(|current| current.root == project.root) {
                        active.set(Some(project));
                    }
                }
                Change::Removed(root) => {
                    if current.is_some_and(|current| current.root == root) {
                        // The next project takes its place, as at startup.
                        let next = projects
                            .as_ref()
                            .and_then(|projects| projects.list().ok()?.into_iter().next());
                        scratch.set(false);
                        selected.set(None);
                        active.set(next);
                    }
                }
            }
            error.set(list.refresh());
        }
    });
    let options = WindowOptions::new("Butler");
    #[cfg(test)]
    let options = WindowOptions {
        initial_logical_size: Size::new(1280.0, 800.0),
        ..options
    };
    let app = Application::new_with_options(options, move |cx| {
        preferences.paint(cx.brightness());
        theme::set_blue_orange(preferences.get().diff_colors == DiffColors::BlueOrange);
        chat_markdown_view::wrap_code(preferences.get().word_wrap);
        theme::set_clock(preferences.get().time_format.clock());
        let command_route = route.clone();
        let command_settings = settings_open.clone();
        let command_picker = picker.clone();
        let command_busy = project_busy.clone();
        let command_commit = commit_session.clone();
        let command_git = git_controls.clone();
        let command_terminals = terminals.clone();
        let command_drawer = drawer_terminals.clone();
        shell_keys.set_drawer_scope(drawer_terminals.clone(), None, None);
        local_keys.install(cx);
        shell_keys.install(cx, move |code| {
            if command_commit.is_open()
                || command_git.is_asking()
                || command_terminals.close_is_pending()
                || command_drawer.close_is_pending()
            {
                return code == Code::Escape;
            }
            let picker = command_picker.get();
            command_route.get() != Route::Welcome
                && !command_settings.get()
                && (picker == Picker::Closed
                    || (!command_busy.get()
                        && (code == Code::KeyK
                            || (picker == Picker::Files
                                && matches!(code, Code::KeyP | Code::KeyF | Code::Escape)))))
        });
        shell_keys.set_archive_undo(None);
        terminal_panel::listen(cx);
        let root = if route.get() == Route::Welcome {
            let route = route.clone();
            let error_signal = error.clone();
            let profile = profile.clone();
            let attach_settings = settings_navigation.clone();
            let programs = chat.programs();
            programs.check(cx);
            let on = provider_names.enabled();
            let found = std::array::from_fn(|index| {
                match programs.found(butler::profile::Provider::ALL[index]) {
                    None => welcome::Found::Checking,
                    Some(false) => welcome::Found::Missing,
                    Some(true) if on[index] => welcome::Found::Ready,
                    Some(true) => welcome::Found::Off,
                }
            });
            let names = provider_names.clone();
            let agents = welcome::Agents {
                found,
                turn_on: Rc::new(move |provider| names.turn_on(provider)),
            };
            welcome::view(
                &device,
                agents,
                agents_open.clone(),
                error.get(),
                move || {
                    let result = profile
                        .as_ref()
                        .ok_or_else(|| {
                            std::io::Error::other("No local profile directory is available.")
                        })
                        .and_then(Profile::complete_onboarding);
                    match result {
                        Ok(()) => {
                            if let Some(profile) = &profile {
                                attach_settings.attach_owned_keybindings(profile.clone());
                            }
                            error_signal.set(None);
                            route.set(Route::Workspace);
                        }
                        Err(error) => {
                            error_signal.set(Some(format!("Could not save setup: {error}")));
                        }
                    }
                },
            )
        } else {
            let project = active_project.get();
            chat.set_open_project(project.as_ref().map(|project| project.root.as_path()));
            if let Some((thread, root)) = open_checkout.thread()
                && remote::is_remote(&root)
            {
                let epoch = chat.servers().epoch(&root);
                if looked_at.borrow_mut().insert(root.clone(), epoch) != Some(epoch) {
                    let (files, root) = (files.clone(), root.clone());
                    let branch = workspace_branch.clone();
                    cx.spawn_into(std::future::ready(()), move |_, _| {
                        files.look_again(&root);
                        branch.look_again();
                    });
                }
                let scope = right_panel_layout::Scope { root, thread };
                adopt_terminals(cx, &chat, &scope, [&terminals, &drawer_terminals]);
            }
            let commit_target =
                open_checkout
                    .thread()
                    .map(|(thread, root)| git_commit_session::Target {
                        thread,
                        workspace_revision: files.workspace_revision(&root),
                        root,
                    });
            if let Some(target) = commit_target
                .as_ref()
                .filter(|_| selected_thread.get().is_some())
            {
                right_persistence.record(
                    right_panel_layout::Scope {
                        root: target.root.clone(),
                        thread: target.thread,
                    },
                    &right_layout,
                    &files,
                );
            }
            let commit_load = commit_session.poll(cx, commit_target.as_ref());
            let commit_checkout = open_checkout.clone();
            let show_sidebar = sidebar_open.get();
            files.poll(cx, picker.get() == Picker::Files);
            let opened = project.is_some() || scratch_open.get();
            // Agents also work, and scheduled ones start, with nothing open.
            chat.poll(
                cx,
                provider_names.enabled(),
                selected_thread.get().filter(|_| opened).map(|turn| turn.id),
            );
            let workspace = if opened {
                let settings_open = settings_open.clone();
                let settings_navigation = settings_navigation.clone();
                let title = project.as_ref().map(|project| project.title());
                let project_icon = project_icon_lookup.poll(
                    cx,
                    project.as_ref().map(|project| project.root.as_path()),
                    project_icon_revision.get(),
                );
                let add_project = title.as_ref().map(|_| {
                    let picker = picker.clone();
                    let path = path.clone();
                    let error = picker_error.clone();
                    let project_sources = remote_flow.clone();
                    move || {
                        path.clear();
                        error.set(None);
                        project_sources.open_sources(&picker);
                    }
                });
                let selected = selected_thread.clone();
                let new_draft = selected_thread.clone();
                let jump_on_open = message_jump.clone();
                let input_on_open = thread_find_input.clone();
                let jump_on_new = message_jump.clone();
                let here_jump = message_jump.clone();
                let here_draft = selected_thread.clone();
                let rename_on_open = thread_title_editor.clone();
                let rename_on_new = thread_title_editor.clone();
                let rename_here = thread_title_editor.clone();
                let current = selected_thread.get();
                let checkout_root = open_checkout.root();
                let saved_input = current
                    .as_ref()
                    .map(|turn| unsent_saved_drafts.editor(turn.id));

                composer_menus.commands.poll(cx);
                composer_menus.limits.poll(cx, chat.programs());
                let pane = {
                    let view = match &current {
                        Some(turn) => chat.view(turn),
                        None => chat.draft_view(),
                    };
                    composer_menus
                        .pictures
                        .poll(cx, view.turns.iter().flat_map(|turn| &turn.images));
                    let available = chat.available();
                    let usable = !available.is_empty()
                        && (!view.locked || available.contains(&view.options.model.provider));
                    let input = saved_input
                        .as_ref()
                        .map_or(&composer_menus.draft, |editor| &editor.controller)
                        .clone();
                    let follow = composer_menus.follow(
                        current.as_ref().map(|turn| turn.id),
                        message_jump.get().is_some(),
                    );
                    let controls = usable.then(|| {
                        let submit: Rc<dyn Fn(agent_composer::Sending)> = Rc::new({
                            let (chat, input) = (chat.clone(), input.clone());
                            let (editor, current) = (saved_input.clone(), current.clone());
                            let root = project.as_ref().map(|project| project.root.clone());
                            let error = composer_menus.error.clone();
                            let menus = composer_menus.clone();
                            let (saved, selected) =
                                (conversation_saved.clone(), selected_thread.clone());
                            let follow = follow.clone();
                            let asking = view.asked.is_some();
                            let waiting = view
                                .approvals
                                .iter()
                                .map(|approval| approval.request.clone())
                                .collect::<Vec<_>>();
                            let hydrate = hydrate_right_panel.clone();
                            let worktrees = worktree_choice.clone();
                            let naming = open_checkout.clone();
                            // Once the worktree exists, the thread begins in it.
                            let start_apart = {
                                let (chat, input, menus) =
                                    (chat.clone(), input.clone(), menus.clone());
                                let (error, saved) = (error.clone(), saved.clone());
                                let (selected, hydrate) = (selected.clone(), hydrate.clone());
                                let (project, active) = (root.clone(), active_project.clone());
                                let actions = action_controls.clone();
                                let places = worktree_choice.clone();
                                let naming = naming.clone();
                                Rc::new(
                                    move |made: Result<butler::worktrees::Worktree, String>,
                                          text: &str,
                                          images: Vec<PathBuf>,
                                          stay: bool| {
                                        let kept = images.clone();
                                        let begun = made.and_then(|made| {
                                            let id = naming.start(project.as_deref());
                                            let ended = project.as_ref().and_then(|project| {
                                                // An earlier thread set this one up.
                                                if places.reused(project).is_some() {
                                                    return None;
                                                }
                                                let scope = right_panel_layout::Scope {
                                                    root: made.path.clone(),
                                                    thread: id,
                                                };
                                                actions.set_up(project, &scope)
                                            });
                                            chat.begin_after(
                                                ended,
                                                id,
                                                project.clone(),
                                                Some(made.path),
                                                text,
                                                images,
                                            )
                                            .map_err(|error| error.to_string())
                                        });
                                        match begun {
                                            Ok(turn) => {
                                                input.clear();
                                                menus.typed();
                                                // Someone who moved on stays where they are.
                                                if !stay
                                                    && selected.get().is_none()
                                                    && active.get().map(|row| row.root) == project
                                                {
                                                    hydrate(&turn);
                                                    selected.set(Some(turn.clone()));
                                                }
                                                saved(turn);
                                            }
                                            Err(cause) => {
                                                menus.pictures.restore(None, kept);
                                                error.set(Some(format!(
                                                    "Could not make the worktree: {cause}"
                                                )));
                                            }
                                        }
                                    },
                                )
                            };
                            move |sending| {
                                let stay = sending == agent_composer::Sending::AndNew;
                                let opposite = sending == agent_composer::Sending::OtherWay;
                                let text = input.text();
                                let clear = || {
                                    input.clear();
                                    if let Some(editor) = &editor {
                                        editor.changed("");
                                    }
                                    menus.typed();
                                };
                                if asking && let Some(turn) = &current {
                                    chat.next_question(turn.id, Some(text));
                                    clear();
                                    return;
                                }
                                let text = text.trim();
                                let owner = current.as_ref().map(|turn| turn.id);
                                if agent_composer::typed_command(&chat, owner, text) {
                                    clear();
                                    return;
                                }
                                let choice = chat.options(owner).model;
                                if text.eq_ignore_ascii_case(limits_panel::COMMAND)
                                    && limits_panel::offered(choice.provider)
                                {
                                    menus.limits.open(owner, &choice);
                                    clear();
                                    return;
                                }
                                let images = menus.pictures.take(owner);
                                if text.is_empty() && images.is_empty() {
                                    return;
                                }
                                menus.limits.close();
                                let text = if text.is_empty() {
                                    agent_composer::PICTURES_ONLY
                                } else {
                                    text
                                };
                                if current.is_none()
                                    && chat.servers().place().is_none()
                                    && let Some(root) =
                                        root.as_ref().filter(|root| worktrees.wanted(root))
                                {
                                    if worktrees.making() {
                                        menus.pictures.restore(owner, images);
                                        return;
                                    }
                                    error.set(None);
                                    let start = start_apart.clone();
                                    let text = text.to_owned();
                                    worktrees.start(
                                        root.clone(),
                                        Rc::new(move |made| {
                                            start(made, &text, images.clone(), stay)
                                        }),
                                    );
                                    return;
                                }
                                let kept = images.clone();
                                // Feedback on a waiting approval declines it.
                                if let Some(turn) = &current {
                                    for request in &waiting {
                                        chat.decide(
                                            turn.id,
                                            request,
                                            butler::agent::Decision::Decline,
                                        );
                                    }
                                }
                                let sent = match &current {
                                    Some(turn) => chat.send(turn, text, images, opposite),
                                    None => chat.begin(
                                        naming.start(root.as_deref()),
                                        root.clone(),
                                        None,
                                        text,
                                        images,
                                    ),
                                };
                                match sent {
                                    Ok(turn) => {
                                        error.set(None);
                                        clear();
                                        follow.to_end();
                                        if stay {
                                            // Saved first, or the list would open it again.
                                            selected.set(None);
                                        } else if current.is_none() {
                                            hydrate(&turn);
                                            selected.set(Some(turn.clone()));
                                        }
                                        saved(turn);
                                    }
                                    Err(cause) => {
                                        menus.pictures.restore(owner, kept);
                                        error.set(Some(format!("Could not send: {cause}")));
                                    }
                                }
                            }
                        });
                        agent_composer::controls(
                            &chat,
                            &composer_menus,
                            current.as_ref().map(|turn| turn.id),
                            &view,
                            &input,
                            saved_input
                                .as_ref()
                                .map_or(&composer_menus.draft_focus, |editor| &editor.focus),
                            checkout_root.clone(),
                            Rc::new({
                                let editor = saved_input.clone();
                                move |text: &str| {
                                    if let Some(editor) = &editor {
                                        editor.changed(text);
                                    }
                                }
                            }),
                            submit,
                        )
                    });
                    let strip = {
                        git_controls.poll(cx);
                        worktree_choice.poll(cx);
                        let place = chat.place_line(current.as_ref().map(|turn| turn.id));
                        let root = checkout_root
                            .as_deref()
                            .filter(|root| current.is_none() && remote::is_repository(root));
                        let checkout = root
                            .and_then(|root| branch_menu.poll(cx, Some(root)))
                            .map(|branches| branches.strip(&worktree_choice));
                        // Beside something else, a long name gives way.
                        let held = |place: Widget| -> Widget {
                            Container::new()
                                .constraints(Constraints::new(0.0, 280.0, 0.0, f32::INFINITY))
                                .child(place)
                                .into()
                        };
                        match (place, checkout) {
                            (Some(place), Some(checkout)) => Some(
                                Row::new([held(place), Expanded::new(checkout).into()])
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .into(),
                            ),
                            (Some(place), None) if current.is_none() => Some(
                                Row::new([held(place), Spacer::new().into()])
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .into(),
                            ),
                            (place, checkout) => place.or(checkout),
                        }
                    };
                    let history = current.as_ref().map(|turn| {
                        let edit = composer_menus.editing.clone();
                        let (chat, thread) = (chat.clone(), turn.clone());
                        let (saved, selected) =
                            (conversation_saved.clone(), selected_thread.clone());
                        let error = composer_menus.error.clone();
                        let (quoted, field) = (turn.clone(), input.clone());
                        let (editor, menus) = (saved_input.clone(), composer_menus.clone());
                        agent_composer::HistoryActions {
                            edit: Rc::new(move |exchange| {
                                edit.set(Some((thread.id, exchange)));
                            }),
                            fork: {
                                let turn = turn.clone();
                                Rc::new(move |exchange| match chat.fork(&turn, exchange) {
                                    Ok(copy) => {
                                        error.set(None);
                                        selected.set(Some(copy.clone()));
                                        saved(copy);
                                    }
                                    Err(cause) => {
                                        error.set(Some(format!("Could not fork: {cause}")));
                                    }
                                })
                            },
                            reply: Rc::new(move |exchange| {
                                let reply = match exchange.checked_sub(1) {
                                    None => &quoted.reply,
                                    Some(later) => &quoted.follow_ups[later].reply,
                                };
                                let text = agent_composer::quote(reply, &field.text());
                                field.set_text(text.clone());
                                if let Some(editor) = &editor {
                                    editor.changed(&text);
                                    editor.focus.request_focus();
                                }
                                menus.typed();
                            }),
                        }
                    });
                    let reply_files =
                        current
                            .as_ref()
                            .zip(checkout_root.as_ref())
                            .map(|(turn, root)| {
                                let (files, thread, root) = (files.clone(), turn.id, root.clone());
                                chat_markdown_view::FileLinks {
                                    root: remote::real_folder(&root),
                                    folder: PathBuf::new(),
                                    open: Rc::new(move |path, line| {
                                        files.open_path(root.clone(), Some(thread), path, line);
                                    }),
                                    folders: Rc::default(),
                                }
                            });
                    agent_composer::Pane {
                        strip,
                        chat: chat.clone(),
                        menus: composer_menus.clone(),
                        view,
                        controls,
                        error: composer_menus.error.get(),
                        follow,
                        clipboard: clipboard_for_chat.clone(),
                        files: reply_files,
                        history,
                    }
                };
                let viewport = cx.viewport();
                let jump = message_jump
                    .get()
                    .filter(|jump| current.as_ref().is_some_and(|turn| turn.id == jump.thread));
                let local_thread = current
                    .as_ref()
                    .and_then(|turn| Some((turn.id, turn.checkout()?)));
                // A thread that has not started shows where it would run.
                let details_target = local_thread.or_else(|| {
                    checkout_root
                        .as_deref()
                        .filter(|_| current.is_none())
                        .map(|root| (thread_details::DRAFT, root))
                });
                let details_mode = thread_details::mode_for_canvas(
                    viewport.width
                        - if show_sidebar {
                            workspace::SIDEBAR_AND_RULE_WIDTH
                        } else {
                            0.0
                        },
                    (viewport.height - workspace::HEADER_HEIGHT).max(0.0),
                    jump.is_some(),
                );
                let place = open_checkout.thread();
                let place = place.as_ref().map(|(id, root)| (*id, root.as_path()));
                let panel_thread = place.map(|(id, _)| id);
                let presentation = details_visibility
                    .present(details_target.map(|(thread, _)| (thread, details_mode)));
                let details_open =
                    presentation.is_some_and(|presentation| details_visibility.open(presentation));
                let branch = workspace_branch.poll(
                    cx,
                    branch_lookup::visible_target(
                        current.as_ref(),
                        checkout_root.as_deref(),
                        details_open,
                    ),
                );
                let open_review: Option<Rc<dyn Fn()>> = local_thread
                    .filter(|(_, path)| {
                        branch.is_some()
                            && checkout_root.as_deref() == Some(*path)
                            && remote::is_repository(path)
                    })
                    .map(|(thread, path)| {
                        let path = path.to_owned();
                        let next = diff_panel.clone();
                        let open_checkout = open_checkout.clone();
                        let visibility = details_visibility.clone();
                        let action: Rc<dyn Fn()> = Rc::new(move || {
                            if open_checkout.shows(thread, &path) {
                                if let Some(presentation) = presentation
                                    && presentation.mode != thread_details::Mode::Inline
                                {
                                    visibility.close_popover(presentation);
                                }
                                next.open(thread, path.clone());
                            }
                        });
                        action
                    });
                let changes = diff_panel.details_totals(
                    cx,
                    local_thread.filter(|_| details_open && open_review.is_some()),
                    local_thread.map_or(0, |(_, root)| {
                        files
                            .workspace_revision(root)
                            .wrapping_add(git_controls.revision())
                    }),
                );
                let git = {
                    let target = commit_target
                        .clone()
                        .filter(|_| details_open && open_review.is_some());
                    let owner = target
                        .clone()
                        .map(|target| (target, git_controls.revision()));
                    let facts = diff_panel.action_facts(cx, owner);
                    target.zip(facts).map(|(target, facts)| {
                        // Only a branch that was pushed can have a pull request.
                        let key = facts
                            .branch
                            .clone()
                            .filter(|_| facts.upstream.is_some() && !facts.default_ref)
                            .map(|branch| (target.root.clone(), branch, facts.head.clone()));
                        let runner = key
                            .as_ref()
                            .and_then(|(root, ..)| git_controls.runner(root).ok());
                        let request =
                            diff_panel.pull_request(cx, key, move || runner?.pull_request());
                        let review = {
                            let target = target.clone();
                            let session = commit_session.clone();
                            let open_checkout = open_checkout.clone();
                            let visibility = details_visibility.clone();
                            Rc::new(move || {
                                if !open_checkout.shows(target.thread, &target.root) {
                                    return;
                                }
                                if let Some(presentation) = presentation
                                    && presentation.mode != thread_details::Mode::Inline
                                {
                                    visibility.close_popover(presentation);
                                }
                                session.open(target.clone());
                            })
                        };
                        git_controls.row(&target, facts, request.as_deref().cloned(), review)
                    })
                };
                let branch = git.as_ref().map_or(branch, |row| row.branch.clone());
                let branches = branch
                    .as_ref()
                    .filter(|_| details_open && open_review.is_some())
                    .and(commit_target.as_ref())
                    .and_then(|target| branch_menu.poll(cx, Some(&target.root)));
                let initialize_git = local_thread
                    .filter(|(_, path)| {
                        details_open
                            && !remote::is_repository(path)
                            && checkout_root.as_deref() == Some(*path)
                    })
                    .map(|(_, path)| {
                        let (controls, path) = (git_controls.clone(), path.to_owned());
                        let action: Rc<dyn Fn()> = Rc::new(move || controls.initialize(&path));
                        action
                    });
                let editors = open_in.poll(
                    cx,
                    details_target
                        .filter(|_| details_open)
                        .map(|(_, root)| root),
                );
                shell_keys.set_scripts(project.as_ref().map(|project| {
                    let (controls, root) = (action_controls.clone(), project.root.clone());
                    let scope = place.map(|(thread, root)| right_panel_layout::Scope {
                        root: root.to_owned(),
                        thread,
                    });
                    let press: Rc<dyn Fn(&KeyboardEvent) -> bool> =
                        Rc::new(move |event| controls.press(&root, scope.as_ref(), event));
                    press
                }));
                let actions = action_controls.poll(
                    cx,
                    project
                        .as_ref()
                        .filter(|_| details_open)
                        .map(|project| project.root.as_path()),
                    place.map(|(thread, root)| right_panel_layout::Scope {
                        root: root.to_owned(),
                        thread,
                    }),
                );
                // A draft's terminals are marked with the thread it will become.
                let servers =
                    servers.poll(cx, place.filter(|_| details_open).map(|(thread, _)| thread));
                let details =
                    details_target
                        .zip(presentation)
                        .map(
                            |((thread, path), presentation)| thread_details::LocalDetails {
                                thread,
                                machine: chat
                                    .servers()
                                    .name_of(path)
                                    .unwrap_or_else(|| device.clone()),
                                path: remote::real_folder(path),
                                on_server: remote::is_remote(path),
                                presentation,
                                inline_open: details_visibility.open(presentation),
                                popover_open: details_visibility.popover_open(presentation),
                                visibility: details_visibility.clone(),
                                clipboard: clipboard_for_rows.clone(),
                                branch,
                                open_review,
                                changes,
                                git,
                                branches,
                                editors,
                                actions,
                                servers,
                                initialize_git,
                            },
                        );
                // The pinned T3 keyboard command is scoped to the active
                // thread, not to whether the Details pane is currently shown.
                shell_keys.set_diff_toggle(place.and_then(|(thread, root)| {
                    if checkout_root.as_deref() != Some(root) {
                        return None;
                    }
                    let root = root.to_owned();
                    let review = diff_panel.clone();
                    let open_checkout = open_checkout.clone();
                    let visibility = details_visibility.clone();
                    let action: Rc<dyn Fn() -> bool> = Rc::new(move || {
                        if !open_checkout.shows(thread, &root) || !remote::is_repository(&root) {
                            return false;
                        }
                        if let Some(presentation) = presentation
                            && presentation.mode != thread_details::Mode::Inline
                        {
                            visibility.close_popover(presentation);
                        }
                        review.toggle(thread, &root);
                        true
                    });
                    Some(action)
                }));
                let shortcut_details = details.clone();
                if let Some(jump) = &jump {
                    jump.reveal(cx, &posted_message_jump);
                }
                let choose_project = thread_projects.clone();
                let choose_step = picker.clone();
                let choose_store = projects.clone();
                let choose_error = picker_error.clone();
                let store = history_store.clone();
                let show_error = history_error.clone();
                #[cfg(test)]
                let saved = selected_thread.clone();
                #[cfg(test)]
                let after_send_history = thread_history.clone();
                #[cfg(test)]
                let after_send_error = history_error.clone();
                let target = project
                    .as_ref()
                    .map_or(Workspace::Scratch, |p| Workspace::Local(p.root.clone()));
                let rename_store = history_store.clone();
                let open_projects = projects.clone();
                let open_active = active_project.clone();
                let open_scratch = scratch_open.clone();
                let open_icon = project_icon_revision.clone();
                let rename_error = history_error.clone();
                let rename_history = thread_history.clone();
                let history = thread_history.get();
                let messages = message_lookup.poll(
                    cx,
                    history_store.as_ref(),
                    &history,
                    sidebar_search.observed_query(),
                    message_history_revision.get(),
                );
                #[cfg(test)]
                let message_history_after_send = message_history_revision.clone();
                let find_settings = settings_open.clone();
                let find_picker = picker.clone();
                let shortcut_thread = current.as_ref().map(|turn| turn.id);
                let find_selection = selected_thread.clone();
                let find_jump = message_jump.clone();
                let find_input = thread_find_input.clone();
                let open_find: Rc<dyn Fn()> = Rc::new(move || {
                    let Some(thread) = shortcut_thread else {
                        return;
                    };
                    if find_settings.get()
                        || find_picker.get() != Picker::Closed
                        || find_input.preedit().is_some()
                        || find_jump.get().is_some_and(|open| open.thread == thread)
                    {
                        return;
                    }
                    if let Some(turn) = find_selection.get().filter(|turn| turn.id == thread) {
                        find_input.clear();
                        find_jump.set(Some(message_jump::Jump::new(&turn, String::new(), None)));
                    }
                });
                let menu_find = open_find.clone();
                let panel_settings = settings_open.clone();
                let can_start_local = project.is_some();
                let choose_new = move || {
                    let choices = choose_store
                        .as_ref()
                        .and_then(|store| store.list().ok())
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|project| project.root.is_dir())
                        .collect::<Vec<_>>();
                    if choices.len() > 1 {
                        choose_project.begin(choices);
                        choose_error.set(None);
                        choose_step.set(Picker::ThreadProjects);
                        choose_project.request_focus();
                    } else {
                        rename_on_new.clear();
                        jump_on_new.set(None);
                        new_draft.set(None);
                    }
                };
                let leave_page = side_page.clone();
                let start_here = move || {
                    leave_page.set(None);
                    rename_here.clear();
                    here_jump.set(None);
                    here_draft.set(None);
                };

                shell_keys.set_threads(
                    choose_new.clone(),
                    can_start_local.then(|| start_here.clone()),
                );
                let right_control = open_checkout.thread().map(|(thread, root)| {
                    right_layout.control(
                        right_panel_layout::Scope { root, thread },
                        viewport.width,
                        show_sidebar,
                    )
                });
                let file_panel =
                    project
                        .as_ref()
                        .zip(checkout_root.as_ref())
                        .and_then(|(row, root)| {
                            files.panel_shell(
                                root,
                                &row.title(),
                                panel_thread,
                                viewport.width,
                                show_sidebar,
                                saved_input.clone(),
                                right_control.clone(),
                            )
                        });
                let file_panel = {
                    let registered = checkout_root.clone();
                    let open_root = registered.clone();
                    let open_thread = panel_thread;
                    let open_files = files.clone();
                    let close_review = diff_panel.clone();
                    let open_path = Rc::new(move |path: &[u8]| {
                        if let Some(root) = &open_root {
                            open_files.open_path(
                                root.clone(),
                                open_thread,
                                butler::folder::git_path(path)
                                    .unwrap_or(std::path::Path::new(""))
                                    .to_owned(),
                                None,
                            );
                            if let Some(thread) = open_thread
                                && close_review.mixed_tab_in(thread, root).is_some()
                            {
                                close_review.switch_mixed_tab(thread, root, false);
                            } else if let Some(thread) = open_thread {
                                close_review.close_for(thread, root);
                            }
                        }
                    });
                    let width = (viewport.width * 0.42).clamp(360.0, 560.0);
                    let mixed_title = registered
                        .as_ref()
                        .zip(panel_thread)
                        .and_then(|(root, thread)| files.mixed_review_title(root, thread));
                    diff_panel
                        .widget_with_tabs(
                            cx,
                            open_checkout.conversation().as_ref(),
                            registered.as_deref(),
                            right_control
                                .as_ref()
                                .map_or(width, |control| control.width(width)),
                            registered
                                .as_deref()
                                .map_or(0, |root| files.workspace_revision(root)),
                            open_path,
                            right_control.as_ref(),
                            mixed_title,
                        )
                        .or(file_panel)
                };
                let has_right_surface = file_panel.is_some();
                let has_file_surface = has_right_surface;
                let file_panel = {
                    let show_terminal = |control: &right_panel_layout::Control| {
                        if !terminals.has_tab(&control.scope) {
                            return None;
                        }
                        let tabs = files.terminal_title(&control.scope.root, control.scope.thread);
                        let open = files.clone();
                        let open_scope = control.scope.clone();
                        terminals.widget(control, tabs, move || {
                            open.open_terminal_surface(open_scope.clone());
                        })
                    };
                    if let Some(control) = right_control
                        .as_ref()
                        .filter(|control| terminals.is_active(&control.scope))
                    {
                        show_terminal(control).or(file_panel)
                    } else {
                        file_panel.or_else(|| right_control.as_ref().and_then(show_terminal))
                    }
                };
                let has_right_surface = file_panel.is_some();
                if has_file_surface {
                    files.measure_drag_strip(cx);
                }
                let right_hidden = right_control
                    .as_ref()
                    .is_some_and(|control| control.hidden());
                shell_keys.set_right_panel_toggle(right_control.clone().map(|control| {
                    let open_checkout = open_checkout.clone();
                    let run: Rc<dyn Fn() -> bool> = Rc::new(move || {
                        if !open_checkout.shows(control.scope.thread, &control.scope.root) {
                            return false;
                        }
                        control.toggle_for_surfaces(has_right_surface);
                        true
                    });
                    run
                }));
                let file_panel = file_panel.filter(|_| !right_hidden).or_else(|| {
                    let control = right_control
                        .as_ref()
                        .filter(|control| control.empty_open())?;
                    let scope = control.scope.clone();
                    let open_checkout = open_checkout.clone();
                    let intended = scope.clone();
                    let current = move || open_checkout.shows(intended.thread, &intended.root);
                    let file_check = current.clone();
                    let file_scope = scope.clone();
                    let files = files.clone();
                    let open_files: Rc<dyn Fn()> = Rc::new(move || {
                        if file_check() {
                            files.open_root_folder(file_scope.root.clone(), file_scope.thread);
                        }
                    });
                    let terminal_check = current.clone();
                    let terminal_scope = scope.clone();
                    let terminal_layout = right_layout.clone();
                    let terminal_pane = terminals.clone();
                    let terminal_error = picker_error.clone();
                    let open_terminal: Rc<dyn Fn()> = Rc::new(move || {
                        if terminal_check() {
                            match terminal_pane.open(terminal_scope.clone()) {
                                Ok(()) => terminal_layout.show(&terminal_scope),
                                Err(_) => {
                                    terminal_error.set(Some(
                                        "Could not open a terminal for this project.".into(),
                                    ));
                                }
                            }
                        }
                    });
                    let diff_panel = diff_panel.clone();
                    let git_available = remote::is_repository(&scope.root);
                    let open_diff: Rc<dyn Fn()> = Rc::new(move || {
                        if current() {
                            diff_panel.open(scope.thread, scope.root.clone());
                        }
                    });
                    Some(control.launcher(
                        540.0,
                        open_files,
                        git_available.then_some(open_diff),
                        open_terminal,
                    ))
                });
                let file_panel = file_panel.map(typography::own_size);
                let right_control = right_control.filter(|_| file_panel.is_some());
                shell_keys.set_terminal_scope(
                    terminals.clone(),
                    right_control.as_ref().map(|c| c.scope.clone()),
                    {
                        let files = files.clone();
                        Rc::new(move |scope| files.open_terminal_surface(scope))
                    },
                );
                let right_maximized = right_control
                    .as_ref()
                    .is_some_and(|control| control.maximized());
                let file_panel = file_panel.map(|panel| {
                    if let Some(control) = &right_control {
                        control.panel_focus(panel)
                    } else {
                        panel
                    }
                });
                let panel_area = right_control
                    .as_ref()
                    .map(right_panel_layout::Control::area);
                shell_keys.set_right_panel_maximize(right_control.map(|control| {
                    let open_checkout = open_checkout.clone();
                    let run: Rc<dyn Fn() -> bool> = Rc::new(move || {
                        if !open_checkout.shows(control.scope.thread, &control.scope.root) {
                            return false;
                        }
                        control.toggle();
                        true
                    });
                    run
                }));
                shell_keys.set_right_panel_close(checkout_root.clone().map(|expected_root| {
                    let current_thread = panel_thread;
                    let open_checkout = open_checkout.clone();
                    let review = diff_panel.clone();
                    let file_views = files.clone();
                    let layout = right_layout.clone();
                    let close_terminal = terminals.clone();
                    let close: Rc<dyn Fn() -> bool> = Rc::new(move || {
                        if open_checkout.root().as_ref() != Some(&expected_root) {
                            return false;
                        }
                        let selection = open_checkout.thread().map(|(id, _)| id);
                        if selection != current_thread {
                            return false;
                        }
                        if let Some(thread) = selection
                            && layout.hidden(&right_panel_layout::Scope {
                                root: expected_root.clone(),
                                thread,
                            })
                        {
                            return false;
                        }
                        if let Some(thread) = selection {
                            if close_terminal.request_close_active_tab(&right_panel_layout::Scope {
                                root: expected_root.clone(),
                                thread,
                            }) {
                                return true;
                            }
                            match review.mixed_tab_in(thread, &expected_root) {
                                Some(true) => {
                                    return file_views.close_mixed_diff(&expected_root, thread);
                                }
                                Some(false) => {}
                                None if review.close_for(thread, &expected_root) => return true,
                                None => {}
                            }
                        }
                        file_views.close_selected(&expected_root, current_thread)
                    });
                    close
                }));
                let archive_store = history_store.clone();
                let archive_history = thread_history.clone();
                let archive_error = history_error.clone();
                let archive_revision = message_history_revision.clone();
                let archive_current = selected_thread.clone();
                let archive_jump = message_jump.clone();
                let archive_title = thread_title_editor.clone();
                let archive_offer = archive_undo.clone();
                let archive_chat = chat.clone();
                let archive_thread = move |id: uuid::Uuid| {
                    let Some(archive_workspace) = archive_history.workspace(id) else {
                        return;
                    };
                    if archive_chat.running(id) {
                        archive_error
                            .set(Some("Cannot archive while the provider is active.".into()));
                        return;
                    }
                    archive_chat.close(id);
                    let receipt = match archive_store
                        .as_ref()
                        .ok_or_else(|| std::io::Error::other("No local profile."))
                        .and_then(|store| store.archive_with_undo(id, &archive_workspace))
                    {
                        Ok(Some(receipt)) => receipt,
                        Ok(None) => return,
                        Err(error) => {
                            archive_error.set(Some(format!("Failed to archive thread: {error}")));
                            return;
                        }
                    };
                    let reopen_after_undo =
                        archive_current.get().is_some_and(|thread| thread.id == id);
                    if reopen_after_undo {
                        archive_title.clear();
                        archive_jump.set(None);
                        archive_current.set(None);
                    }
                    archive_offer.offer(butler::archive_undo::Entry {
                        receipt,
                        reopen_after_undo,
                    });
                    archive_history.remove(id);
                    archive_revision.set(archive_revision.get().wrapping_add(1));
                    archive_error.set(None);
                };
                let archive_thread: Rc<dyn Fn(uuid::Uuid)> = Rc::new(archive_thread);
                let ask_archive: Rc<dyn Fn(uuid::Uuid)> = {
                    let (question, list) = (thread_question.clone(), thread_history.clone());
                    let (settings, archive) = (preferences.clone(), archive_thread.clone());
                    Rc::new(move |id| {
                        if !settings.get().confirm_archive {
                            return archive(id);
                        }
                        let archive = archive.clone();
                        question.ask(
                            format!("Archive thread \"{}\"?", list.title(id)),
                            "You can restore it from Settings > Archive.",
                            move || archive(id),
                        );
                    })
                };
                let ask_delete: Rc<dyn Fn(uuid::Uuid)> = {
                    let (question, list) = (thread_question.clone(), thread_history.clone());
                    let (settings, error) = (preferences.clone(), history_error.clone());
                    let (chat, archive) = (chat.clone(), archive_thread.clone());
                    let (undo, bin) = (archive_undo.clone(), settings_navigation.archive().clone());
                    Rc::new(move |id| {
                        let Some(workspace) = list.workspace(id) else {
                            return;
                        };
                        let title = list.title(id);
                        let (chat, archive) = (chat.clone(), archive.clone());
                        let (undo, bin, error) = (undo.clone(), bin.clone(), error.clone());
                        let delete = move || {
                            // Its agent stops first. What the archive already
                            // does then takes it out of the window.
                            chat.close(id);
                            archive(id);
                            if error.get().is_some() {
                                return;
                            }
                            undo.invalidate(id, &workspace);
                            if let Err(cause) = bin.delete(id, &workspace) {
                                error.set(Some(format!("Failed to delete thread: {cause}")));
                            }
                        };
                        if settings.get().confirm_delete {
                            question.ask(
                                format!("Delete thread \"{title}\"?"),
                                "This permanently clears conversation history for this thread.",
                                delete,
                            );
                        } else {
                            delete();
                        }
                    })
                };
                {
                    let (actions, state) = (action_controls.clone(), threads_state.clone());
                    thread_history.set_on_settle(Rc::new(move |id| {
                        let found = state
                            .as_ref()
                            .and_then(|state| ThreadStore::new(state).load_active(id).ok()?);
                        if let Some(found) = found {
                            let project = match &found.workspace {
                                butler::threads::Workspace::Local(root) => Some(root.as_path()),
                                butler::threads::Workspace::Scratch => None,
                            };
                            actions.settled(project, id, found.worktree.as_deref());
                        }
                    }));
                    if preferences.get().settle_on_merge {
                        let now = butler::places::now_millis();
                        let idle = preferences.get().auto_settle.millis();
                        let resting = history
                            .iter()
                            .filter(|row| {
                                let section = row.thread.place.section(
                                    row.thread.changed_at_millis,
                                    now,
                                    idle,
                                );
                                let open = matches!(
                                    section,
                                    butler::places::Section::Active
                                        | butler::places::Section::Pinned
                                );
                                // One that the user took back stays open.
                                open && !row.thread.place.stays
                                    && row.thread.place.kept_at.is_none()
                                    && !chat.running(row.id())
                            })
                            .map(thread_list::Row::id)
                            .collect();
                        let list = thread_history.clone();
                        merge_watch.poll(cx, resting, move |id| {
                            let _ = list.arrange(id, Move::Settle);
                        });
                    }
                }
                let shown_threads = shelves.poll(
                    cx,
                    &history,
                    current.as_ref().map(|turn| turn.id),
                    thread_rows::Actions {
                        arrange: {
                            let (list, error) = (thread_history.clone(), history_error.clone());
                            Rc::new(move |id, change| {
                                error.set(list.arrange(id, change));
                            })
                        },
                        archive: ask_archive,
                        delete: ask_delete,
                        retitle: {
                            let (store, chat) = (history_store.clone(), chat.clone());
                            Rc::new(move |id| {
                                let turn =
                                    store.as_ref().and_then(|store| store.load_active(id).ok()?);
                                if let Some(turn) = turn {
                                    chat.write_title(&turn, true);
                                }
                            })
                        },
                        folder: {
                            let store = history_store.clone();
                            Rc::new(move |id| {
                                let store = store.as_ref()?;
                                store
                                    .workspace_directory(&store.load_active(id).ok()??)
                                    .ok()
                            })
                        },
                        copy: {
                            let clipboard = clipboard_for_rows.clone();
                            Rc::new(move |words| clipboard.write(words))
                        },
                        project_settings: {
                            let (open, pages) =
                                (settings_open.clone(), settings_navigation.clone());
                            Rc::new(move || {
                                pages.open_projects();
                                open.set(true);
                            })
                        },
                        rename: {
                            let titles = thread_title_editor.clone();
                            Rc::new(move |id, title| titles.rename_in_sidebar(id, title))
                        },
                    },
                    preferences.get().auto_settle.millis(),
                );
                let undo_activation: Rc<dyn Fn()> = {
                    let state = archive_undo.clone();
                    let store = history_store.clone();
                    let active = active_project.clone();
                    let scratch = scratch_open.clone();
                    let history = thread_history.clone();
                    let candidates = message_history_revision.clone();
                    let selected = selected_thread.clone();
                    let error = history_error.clone();
                    let hydrate_from_undo = hydrate_right_panel.clone();
                    Rc::new(move || {
                        let Some(store) = store.as_ref() else { return };
                        let scope = active
                            .get()
                            .map(|project| Workspace::Local(project.root))
                            .or_else(|| scratch.get().then_some(Workspace::Scratch));
                        let entries = state.take();
                        if entries.is_empty() {
                            return;
                        }
                        let mut fail = None;
                        for entry in entries {
                            if let Err(cause) = store.undo_archive(&entry.receipt) {
                                fail = Some(format!("Failed to undo archive: {cause}"));
                                continue;
                            }
                            if entry.reopen_after_undo
                                && scope.as_ref() == Some(&entry.receipt.workspace)
                                && selected.get().is_none()
                            {
                                if let Ok(Some(thread)) = store.load_active(entry.receipt.id)
                                    && store.workspace_directory(&thread).is_ok()
                                {
                                    hydrate_from_undo(&thread);
                                    selected.set(Some(thread));
                                }
                            }
                        }
                        fail = history.refresh().or(fail);
                        error.set(fail);
                        candidates.set(candidates.get().wrapping_add(1));
                    })
                };
                let archive_notice = archive_undo.view(cx, undo_activation.clone());
                let shortcut_state = archive_undo.clone();
                shell_keys.set_archive_undo(Some(Rc::new(move |is_undo| {
                    if show_sidebar && shortcut_state.shortcut(is_undo) {
                        undo_activation();
                        true
                    } else {
                        false
                    }
                })));
                let hydrate_from_history = hydrate_right_panel.clone();
                let terminal_drawer = {
                    let drawer_scope = open_checkout
                        .thread()
                        .map(|(thread, root)| right_panel_layout::Scope { root, thread });
                    shell_keys.set_drawer_scope(
                        drawer_terminals.clone(),
                        drawer_scope.clone(),
                        drawer_scope.as_ref().map(|scope| {
                            let drawer = drawer_terminals.clone();
                            let scope = scope.clone();
                            let open_checkout = open_checkout.clone();
                            let action: Rc<dyn Fn() -> bool> = Rc::new(move || {
                                if !open_checkout.shows(scope.thread, &scope.root) {
                                    return false;
                                }
                                drawer.toggle_drawer(&scope).is_ok()
                            });
                            action
                        }),
                    );
                    let visible_scope =
                        drawer_scope.filter(|scope| drawer_terminals.is_active(scope));
                    let previous = measured_drawer_thread
                        .replace(visible_scope.as_ref().map(|scope| scope.thread));
                    visible_scope.and_then(|scope| {
                        if let Some(editor) = &saved_input {
                            editor
                                .geometry
                                .request_initial(cx, previous != Some(scope.thread));
                        }
                        let composer_height = saved_input
                            .as_ref()
                            .map_or(saved_composer::MIN_RESERVATION, |editor| {
                                editor.geometry.height()
                            });
                        drawer_terminals.drawer_widget(&scope, viewport.height, composer_height)
                    })
                };
                let leave_page = side_page.clone();
                let seen_threads = thread_history.clone();
                let open_thread = Rc::new(
                    move |id: uuid::Uuid, seed: Option<(message_search::MessageHit, String)>| {
                        leave_page.set(None);
                        let outcome = (|| {
                            let store = store
                                .as_ref()
                                .ok_or_else(|| std::io::Error::other("No local profile."))?;
                            let turn = store.load_active(id)?.ok_or_else(|| {
                                std::io::Error::other("Thread is no longer available.")
                            })?;
                            store.workspace_directory(&turn)?;
                            let elsewhere = match &turn.workspace {
                                same if same == &target => None,
                                Workspace::Scratch => Some(None),
                                Workspace::Local(root) => Some(Some(
                                    open_projects
                                        .as_ref()
                                        .ok_or_else(|| std::io::Error::other("No local projects."))?
                                        .open(root)?,
                                )),
                            };
                            Ok::<_, std::io::Error>((turn, elsewhere))
                        })();
                        match outcome {
                            Ok((turn, elsewhere)) => {
                                show_error.set(None);
                                rename_on_open.clear();
                                if let Some(project) = elsewhere {
                                    open_scratch.set(project.is_none());
                                    open_active.set(project);
                                    open_icon.set(open_icon.get().wrapping_add(1));
                                }
                                let jump = seed.and_then(|(hit, query)| {
                                    message_jump::Jump::from_result(&turn, hit, &query)
                                });
                                if let Some(jump) = jump {
                                    input_on_open.set_text(jump.query.clone());
                                    jump_on_open.set(Some(jump));
                                } else if jump_on_open
                                    .get()
                                    .is_some_and(|prior| prior.thread != turn.id)
                                {
                                    jump_on_open.set(None);
                                }
                                if selected.get().is_none_or(|current| current.id != turn.id)
                                    && let Some(store) = &store
                                {
                                    let _ = store.mark_opened(turn.id);
                                    let place = seen_threads.place(turn.id);
                                    let now = butler::places::now_millis();
                                    if place.is_some_and(|place| place.unread || place.woke(now)) {
                                        let _ = seen_threads.arrange(turn.id, Move::Seen);
                                    }
                                }
                                hydrate_from_history(&turn);
                                selected.set(Some(turn));
                            }
                            Err(error) => {
                                show_error.set(Some(format!("Could not open thread: {error}")));
                            }
                        }
                    },
                );
                trail.observe(match &current {
                    Some(turn) => trail::Stop::Thread(turn.id),
                    None => trail::Stop::New(project.as_ref().map(|project| project.root.clone())),
                });
                let visit = {
                    let trail = trail.clone();
                    let list = thread_history.clone();
                    let open_thread = open_thread.clone();
                    let (projects, active) = (projects.clone(), active_project.clone());
                    let (scratch, selected) = (scratch_open.clone(), selected_thread.clone());
                    let icons = project_icon_revision.clone();
                    let error = history_error.clone();
                    let reachable = move |stop: &trail::Stop| match stop {
                        trail::Stop::Thread(id) => list.workspace(*id).is_some(),
                        trail::Stop::New(_) => true,
                    };
                    move |direction| -> Option<Rc<dyn Fn()>> {
                        if !trail.can(direction, &reachable) {
                            return None;
                        }
                        let (trail, reachable) = (trail.clone(), reachable.clone());
                        let open_thread = open_thread.clone();
                        let (projects, active) = (projects.clone(), active.clone());
                        let (scratch, selected) = (scratch.clone(), selected.clone());
                        let (icons, error) = (icons.clone(), error.clone());
                        Some(Rc::new(move || match trail.step(direction, &reachable) {
                            Some(trail::Stop::Thread(id)) => open_thread(id, None),
                            Some(trail::Stop::New(root)) => {
                                let project = root
                                    .zip(projects.as_ref())
                                    .map(|(root, projects)| projects.open(&root))
                                    .transpose();
                                match project {
                                    Ok(project) => {
                                        scratch.set(project.is_none());
                                        active.set(project);
                                        icons.set(icons.get().wrapping_add(1));
                                        selected.set(None);
                                    }
                                    Err(cause) => {
                                        error.set(Some(format!("Could not open project: {cause}")));
                                    }
                                }
                            }
                            None => {}
                        }))
                    }
                };
                let here = current.as_ref().map(|turn| turn.id);
                let open_page = side_page
                    .get()
                    .filter(|(_, from)| *from == here)
                    .map(|(page, _)| page);
                let page_button = |label, glyph, page| {
                    let (side_page, from) = (side_page.clone(), diffs_from_pull.clone());
                    empty_workspace::PageButton {
                        label,
                        glyph,
                        open: Rc::new(move || {
                            from.set(false);
                            side_page.set(Some((page, here)));
                        }),
                    }
                };
                let visits = empty_workspace::Visits {
                    back: visit(trail::Direction::Back),
                    forward: visit(trail::Direction::Forward),
                    pages: vec![
                        page_button("Pull requests", "git-pull-request", SidePage::PullRequests),
                        page_button("Issues", "circle-dot", SidePage::Issues),
                        page_button("Diffs", "file-diff", SidePage::Diffs),
                        page_button("Usage", "chart-no-axes-column", SidePage::Usage),
                    ],
                    leave: open_page.map(|page| {
                        // A diff opened from its pull request leads back there.
                        let back = (page == SidePage::Diffs && diffs_from_pull.get())
                            .then_some((SidePage::PullRequests, here));
                        let label = match back {
                            Some(_) => "Back to pull requests",
                            None => "Back to threads",
                        };
                        let side_page = side_page.clone();
                        let leave: Rc<dyn Fn()> = Rc::new(move || {
                            side_page.set(back);
                        });
                        (label, leave)
                    }),
                };
                let start_with: issues_page::StartThread = {
                    let (projects, active) = (projects.clone(), active_project.clone());
                    let (scratch, selected) = (scratch_open.clone(), selected_thread.clone());
                    let (icons, error) = (project_icon_revision.clone(), history_error.clone());
                    let (draft, side_page) = (composer_menus.draft.clone(), side_page.clone());
                    Rc::new(move |root, prompt| {
                        let Some(projects) = &projects else { return };
                        match projects.open(&root) {
                            Ok(project) => {
                                side_page.set(None);
                                scratch.set(false);
                                active.set(Some(project));
                                icons.set(icons.get().wrapping_add(1));
                                selected.set(None);
                                draft.set_text(prompt);
                            }
                            Err(cause) => {
                                error.set(Some(format!("Could not open project: {cause}")));
                            }
                        }
                    })
                };
                let read_diff: pull_requests_page::ReadDiff = {
                    let (side_page, diffs) = (side_page.clone(), diffs_page.clone());
                    let from = diffs_from_pull.clone();
                    Rc::new(move |link| {
                        from.set(true);
                        diffs.open(link);
                        side_page.set(Some((SidePage::Diffs, here)));
                    })
                };
                let page = open_page.map(|page| match page {
                    SidePage::PullRequests => pull_requests.view(
                        cx,
                        if show_sidebar { 16.0 } else { 52.0 },
                        &clipboard_for_rows,
                        &start_with,
                        &read_diff,
                    ),
                    SidePage::Issues => {
                        let start = start_with.clone();
                        issues.view(
                            cx,
                            if show_sidebar { 16.0 } else { 52.0 },
                            &clipboard_for_rows,
                            &start,
                        )
                    }
                    SidePage::Diffs => diffs_page.view(cx, if show_sidebar { 16.0 } else { 52.0 }),
                    SidePage::Usage => usage_page.view(cx, if show_sidebar { 16.0 } else { 52.0 }),
                });
                let run_command: Rc<dyn Fn(Command) -> bool> = {
                    let order = shown_threads.order(&history);
                    let current = current.as_ref().map(|turn| turn.id);
                    let list = thread_history.clone();
                    let error = history_error.clone();
                    let (chat, menus) = (chat.clone(), composer_menus.clone());
                    let preferences = preferences.clone();
                    let open_thread = open_thread.clone();
                    let (usage, side_page) = (usage_page.clone(), side_page.clone());
                    let (retitle, store) = (chat.clone(), history_store.clone());
                    let clipboard = clipboard_for_rows.clone();
                    let (route, settings) = (settings_navigation.clone(), settings_open.clone());
                    let (favorite, root) = (favorite_wanted.clone(), checkout_root.clone());
                    let (requests, files) = (pull_requests.clone(), files.clone());
                    let (places, branches) = (worktree_choice.clone(), branch_menu.clone());
                    let chooses_place = pane.strip.is_some();
                    let sidebar_area = show_sidebar.then(|| sidebar_search.area.clone());
                    let panel_area = panel_area.clone();
                    let drawer = open_checkout
                        .thread()
                        .map(|(thread, root)| right_panel_layout::Scope { root, thread })
                        .filter(|scope| drawer_terminals.is_active(scope))
                        .map(|scope| (drawer_terminals.clone(), scope));
                    Rc::new(move |command| {
                        let arrange = |change: fn(butler::places::Place) -> Move| {
                            let Some((id, place)) =
                                current.and_then(|id| Some((id, list.place(id)?)))
                            else {
                                return false;
                            };
                            error.set(list.arrange(id, change(place)));
                            true
                        };
                        let open = |id: Option<uuid::Uuid>| {
                            id.is_some_and(|id| {
                                open_thread(id, None);
                                true
                            })
                        };
                        match command {
                            Command::Visit(direction) => visit(direction).is_some_and(|go| {
                                go();
                                true
                            }),
                            Command::Jump(index) => open(order.get(index).copied()),
                            Command::Thread(step) => open(step.from(&order, current)),
                            Command::Pin => arrange(|place| match place.pinned_at {
                                Some(_) => Move::Unpin,
                                None => Move::Pin,
                            }),
                            Command::Settle => arrange(|place| match place.settled_at {
                                Some(_) => Move::Unsettle,
                                None => Move::Settle,
                            }),
                            Command::Area(step) => {
                                type Area = (bool, Box<dyn Fn()>);
                                let part = |node: FocusNode| -> Area {
                                    (node.has_focus(), Box::new(move || node.request_focus()))
                                };
                                let mut areas = Vec::new();
                                areas.extend(sidebar_area.clone().map(part));
                                if open_page.is_none() {
                                    areas.extend(menus.field_focus().map(part));
                                }
                                if let Some((terminals, scope)) = drawer.clone() {
                                    areas.push((
                                        terminals.has_focus(&scope),
                                        Box::new(move || {
                                            terminals.activate(&scope);
                                        }),
                                    ));
                                }
                                areas.extend(panel_area.clone().map(part));
                                let at = areas.iter().position(|(here, _)| *here);
                                let count = areas.len();
                                let next = match (step, at) {
                                    (_, _) if count == 0 => return false,
                                    (Step::Next, None) => 0,
                                    (Step::Next, Some(at)) => (at + 1) % count,
                                    (Step::Previous, None) => count - 1,
                                    (Step::Previous, Some(at)) => (at + count - 1) % count,
                                };
                                areas[next].1();
                                true
                            }
                            Command::Stop => current.is_some_and(|id| {
                                let running = chat.running(id);
                                if running {
                                    chat.stop(id);
                                }
                                running
                            }),
                            Command::Appearance => {
                                preferences.update(|settings| {
                                    let all = ColorScheme::ALL;
                                    let at = all
                                        .iter()
                                        .position(|scheme| *scheme == settings.color_scheme)
                                        .unwrap_or_default();
                                    settings.color_scheme = all[(at + 1) % all.len()];
                                });
                                true
                            }
                            Command::Usage => {
                                side_page.set(Some((SidePage::Usage, current)));
                                true
                            }
                            Command::UsageMetric(metric) => {
                                usage.show(metric);
                                true
                            }
                            Command::UsagePeriod(period) => {
                                usage.show_period(period);
                                true
                            }
                            Command::Themes => {
                                route.open_from_palette(provider_settings::PaletteTarget::Themes);
                                settings.set(true);
                                true
                            }
                            Command::Retitle => {
                                let turn =
                                    current.and_then(|id| store.as_ref()?.load_active(id).ok()?);
                                turn.is_some_and(|turn| {
                                    retitle.write_title(&turn, true);
                                    true
                                })
                            }
                            Command::Favorite => root.clone().is_some_and(|root| {
                                favorite.set(Some(root));
                                true
                            }),
                            Command::CopyReference | Command::CopyNumber
                                if open_page == Some(SidePage::PullRequests) =>
                            {
                                requests
                                    .reference(command == Command::CopyNumber)
                                    .is_some_and(|words| {
                                        clipboard.write(words);
                                        true
                                    })
                            }
                            Command::CopyReference => current.is_some_and(|id| {
                                clipboard.write(id.to_string());
                                true
                            }),
                            Command::Reopen => root
                                .as_deref()
                                .is_some_and(|root| files.reopen_closed(root, panel_thread)),
                            Command::AddPanel => {
                                root.as_deref()
                                    .zip(panel_thread)
                                    .is_some_and(|(root, thread)| {
                                        files.open_add_menu(root, thread);
                                        true
                                    })
                            }
                            Command::Place if chooses_place => {
                                if let Some(root) = &root {
                                    places.toggle(root);
                                }
                                true
                            }
                            Command::PreviousTree if chooses_place => root
                                .as_ref()
                                .is_some_and(|root| places.reuse_previous(root)),
                            Command::Branch if chooses_place || details_open => {
                                branches.toggle();
                                true
                            }
                            // The message box is out of sight behind a page.
                            _ if open_page.is_some() => false,
                            command => menus.run(command, &chat, current),
                        }
                    })
                };
                shell_keys.set_commands(
                    run_command,
                    {
                        let menus = composer_menus.clone();
                        move || menus.model.is_open()
                    },
                    {
                        let (menus, usage) = (composer_menus.clone(), usage_page.clone());
                        let new = current.is_none();
                        let running = pane.view.running;
                        let panel_open = file_panel.is_some();
                        move |condition| match condition {
                            "usagePageOpen" => {
                                open_page == Some(SidePage::Usage) && !usage.typing()
                            }
                            "rightPanelOpen" => panel_open,
                            "draftThreadRoute" => new,
                            "turnRunning" => running,
                            "composerFocus" => open_page.is_none() && menus.typing().is_some(),
                            "composerRequiresModifier" => menus.typing() == Some(true),
                            _ => false,
                        }
                    },
                );
                if let Some(root) = favorite_wanted.get() {
                    let wanted = favorite_wanted.clone();
                    let _ = cx.spawn_blocking(
                        || (),
                        move |_, _| {
                            wanted.set(None);
                        },
                    );
                    open_in.open_favorite(cx, root);
                }
                let panel_toggles = if place.is_some() {
                    let (drawer, panel) = (shell_keys.clone(), shell_keys.clone());
                    vec![
                        workspace::PanelToggle {
                            label: "Toggle terminal drawer",
                            glyph: "panel-bottom",
                            open: terminal_drawer.is_some(),
                            run: Rc::new(move || drawer.run_drawer_toggle()),
                        },
                        workspace::PanelToggle {
                            label: "Toggle right panel",
                            glyph: "panel-right",
                            open: file_panel.is_some(),
                            run: Rc::new(move || panel.run_right_panel_toggle()),
                        },
                    ]
                } else {
                    Vec::new()
                };
                let workspace = workspace::draft(
                    show_sidebar,
                    title,
                    project_icon,
                    history,
                    shown_threads,
                    messages,
                    current,
                    jump,
                    message_jump.clone(),
                    thread_find_input.clone(),
                    thread_title_editor.clone(),
                    details,
                    panel_toggles,
                    file_panel,
                    terminal_drawer,
                    right_maximized,
                    saved_input,
                    pane,
                    move |id, title| {
                        let Some(workspace) = rename_history.workspace(id) else {
                            return;
                        };
                        let result = rename_store
                            .as_ref()
                            .ok_or_else(|| std::io::Error::other("No local profile."))
                            .and_then(|store| store.rename(id, &workspace, title));
                        rename_error.set(match result {
                            Ok(()) => rename_history.refresh(),
                            Err(error) => Some(error.to_string()),
                        });
                    },
                    move || menu_find(),
                    history_error.get(),
                    sidebar_search.clone(),
                    archive_notice,
                    add_project,
                    {
                        let open_thread = open_thread.clone();
                        move |id, seed| open_thread(id, seed)
                    },
                    choose_new.clone(),
                    start_here.clone(),
                    {
                        let (route, open) = (settings_navigation.clone(), settings_open.clone());
                        move || {
                            route.open_providers();
                            open.set(true);
                        }
                    },
                    {
                        let (names, provider) = (provider_names.clone(), settings_provider.clone());
                        let guided = settings_guided.clone();
                        move || {
                            // With no agent to talk to, start at one to turn on.
                            if !guided.replace(true) {
                                let off = names.enabled().iter().position(|on| !on);
                                provider.set(off.unwrap_or(0));
                            }
                            settings_navigation.open_providers();
                            settings_open.set(true);
                        }
                    },
                    visits,
                    page,
                    #[cfg(test)]
                    fixture_enabled.get().then(|| {
                        let hydrate_from_fixture = hydrate_right_panel.clone();
                        fixture.composer(
                            project.map(|p| p.root),
                            selected_thread.get(),
                            move |turn| {
                                after_send_error.set(after_send_history.refresh());
                                message_history_after_send
                                    .set(message_history_after_send.get().wrapping_add(1));
                                hydrate_from_fixture(&turn);
                                saved.set(Some(turn));
                            },
                        )
                    }),
                );
                shell_keys.set_thread_view(
                    shortcut_thread.map(|_| open_find),
                    shortcut_details.map(|detail| {
                        let picker = picker.clone();
                        let selection = selected_thread.clone();
                        let toggle: Rc<dyn Fn()> = Rc::new(move || {
                            if !panel_settings.get()
                                && picker.get() == Picker::Closed
                                && selection
                                    .get()
                                    .map_or(thread_details::DRAFT, |turn| turn.id)
                                    == detail.thread
                            {
                                detail.toggle();
                            }
                        });
                        toggle
                    }),
                );
                workspace
            } else {
                shell_keys.clear_threads();
                details_visibility.present(None);
                workspace_branch.poll(cx, None);
                let _ = diff_panel.widget(cx, None, None, 360.0, 0, Rc::new(|_| {}), None);
                match resolve_landing(&[], true, profile.is_some()) {
                    Landing::Empty {
                        can_start_without_project,
                    } => {
                        let scratch_open = scratch_open.clone();
                        let picker = picker.clone();
                        let project_sources = remote_flow.clone();
                        let path = path.clone();
                        let settings_open = settings_open.clone();
                        let settings_navigation = settings_navigation.clone();
                        empty_workspace::view(
                            show_sidebar,
                            can_start_without_project,
                            move || {
                                scratch_open.set(true);
                            },
                            move || {
                                path.clear();
                                project_sources.open_sources(&picker);
                            },
                            move || {
                                settings_navigation.open_providers();
                                settings_open.set(true);
                            },
                        )
                    }
                    _ => unreachable!("no projects are loaded in the current local workspace"),
                }
            };
            // The control belongs to the shell, so it remains available when
            // the sidebar itself is collapsed (AppSidebarLayout.tsx).
            let toggle = {
                let profile = profile.clone();
                let sidebar_open = sidebar_open.clone();
                let modal = settings_open.clone();
                let picker = picker.clone();
                move || {
                    if modal.get() || picker.get() != Picker::Closed {
                        return;
                    }
                    let next = !sidebar_open.get();
                    sidebar_open.set(next);
                    if let Some(profile) = &profile {
                        let _ = profile.save_sidebar_open(next);
                    }
                }
            };
            shell_keys.set_palette({
                let picker = picker.clone();
                let palette = root_palette.clone();
                move || {
                    if picker.get() != Picker::Closed {
                        picker.set(Picker::Closed);
                    } else {
                        picker.set(Picker::Root);
                        palette.open();
                    }
                }
            });
            shell_keys.set_sidebar(toggle.clone());
            shell_keys.set_settings({
                let route = settings_navigation.clone();
                let open = settings_open.clone();
                move || {
                    route.open_providers();
                    open.set(true);
                }
            });
            let button = ui::Button::with_child(
                "Toggle main sidebar",
                settings_icons::icon(
                    if show_sidebar {
                        "panel-left-close"
                    } else {
                        "panel-left"
                    },
                    16.0,
                    empty_workspace::muted_color(),
                ),
            )
            .style(
                ui::ButtonStyle::new()
                    .variant(ui::ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(toggle.clone());
            let button = Widget::from(button).semantics(
                incular::widgets::internal::ExplicitSemantics::new(SemanticRole::Button)
                    .label("Toggle main sidebar")
                    .state(SemanticState {
                        enabled: true,
                        focusable: true,
                        expanded: Some(show_sidebar),
                        ..SemanticState::default()
                    })
                    .actions([SemanticActionKind::Focus, SemanticActionKind::Activate]),
            );
            let workspace = Stack::new(vec![
                workspace,
                Positioned::new(button).left(13.0).top(6.0).into(),
            ]);
            let workspace: Widget = workspace.into();
            let active_name = active_project.get().map(|project| project.title());
            let active_root = active_project.get().map(|project| project.root.clone());
            let file_thread = open_checkout.thread().map(|(id, _)| id);
            let begin_files = {
                let state = files.clone();
                let picker = picker.clone();
                let root = open_checkout.root();
                let controls = root_palette.clone();
                move |from_root, mode| {
                    if picker.get() == Picker::Files && state.mode() == mode {
                        if state.returns_to_root() {
                            controls.focus.request_focus();
                            picker.set(Picker::Root);
                        } else {
                            picker.set(Picker::Closed);
                        }
                    } else {
                        state.begin(root.clone(), from_root, mode);
                        picker.set(Picker::Files);
                    }
                }
            };
            shell_keys.set_file_picker({
                let begin_files = begin_files.clone();
                move || begin_files(false, file_picker::Mode::Names)
            });
            shell_keys.set_content_search({
                let begin_files = begin_files.clone();
                move || begin_files(false, file_picker::Mode::Contents)
            });
            shell_keys.set_file_back((picker.get() == Picker::Files).then({
                let begin_files = begin_files.clone();
                let state = files.clone();
                move || {
                    move || {
                        if !state.can_dismiss() {
                            return false;
                        }
                        begin_files(false, state.mode());
                        true
                    }
                }
            }));
            let archive_history = thread_history.clone();
            let archive_error = history_error.clone();
            let archive_revision = message_history_revision.clone();
            let invalidate_undo = archive_undo.clone();
            let refresh_archived_history = move |id, workspace: &Workspace| {
                invalidate_undo.invalidate(id, workspace);
                archive_error.set(archive_history.refresh());
                archive_revision.set(archive_revision.get().wrapping_add(1));
            };
            let active_project = active_project.clone();
            let menu_active_project = active_project.clone();
            let menu_selection = selected_thread.clone();
            let menu_thread_history = thread_history.clone();
            let menu_history_store = history_store.clone();
            let menu_history_error = history_error.clone();
            let step = picker.clone();
            let error = picker_error.clone();
            let projects = projects.clone();
            let thread_history = thread_history.clone();
            let history_error = history_error.clone();
            let selected_thread = selected_thread.clone();
            let editing_thread = selected_thread.clone();
            let search_for_project = sidebar_search.clone();
            let jump_for_project = message_jump.clone();
            let rename_for_project = thread_title_editor.clone();
            let icon_for_project = project_icon_revision.clone();
            #[cfg(test)]
            let fixture_for_project = fixture.clone();
            let finish_project = move |result: std::io::Result<(LocalProject, Option<String>)>,
                                       action: ProjectAction| {
                match result {
                    Ok((project, warning)) => {
                        error.set(None);
                        history_error.set(thread_history.refresh().or_else(|| {
                            warning.map(|message| {
                                format!("Project created without an initial commit: {message}")
                            })
                        }));
                        #[cfg(test)]
                        fixture_for_project.reset();
                        jump_for_project.set(None);
                        rename_for_project.clear();
                        selected_thread.set(None);
                        search_for_project.reset();
                        active_project.set(Some(project));
                        icon_for_project.set(icon_for_project.get().wrapping_add(1));
                        step.set(Picker::Closed);
                    }
                    Err(e) => {
                        let label = match action {
                            ProjectAction::Open => "Could not open folder",
                            ProjectAction::Create => "Could not create project",
                            ProjectAction::Clone => "Could not clone project",
                        };
                        error.set(Some(format!("{label}: {e}")));
                    }
                }
            };
            if let Some(start) = folder_wanted.get() {
                let (wanted, work) = (folder_wanted.clone(), queued_project.clone());
                let (busy, error) = (project_busy.clone(), picker_error.clone());
                // A build cannot change a signal, so the ask ends after it.
                let _ = cx.spawn_blocking(
                    || (),
                    move |_, _| {
                        wanted.set(None);
                    },
                );
                dialogs::folder(cx, "Open a project", start, move |chosen| match chosen {
                    Ok(Some(folder)) => {
                        error.set(None);
                        *work.borrow_mut() = Some(ProjectWork::AddFolder(folder));
                        busy.set(true);
                    }
                    Ok(None) => {}
                    Err(cause) => {
                        error.set(Some(format!("Could not ask for a folder: {cause}")));
                    }
                });
            }
            let creating = project_busy.get();
            if creating && let Some(job) = queued_project.borrow_mut().take() {
                let store = projects.clone();
                let busy = project_busy.clone();
                let finish = finish_project.clone();
                let action = match &job {
                    ProjectWork::AddFolder(_) => ProjectAction::Open,
                    ProjectWork::Create(_) => ProjectAction::Create,
                    ProjectWork::Clone { .. } => ProjectAction::Clone,
                };
                cx.spawn_blocking(
                    move || match job {
                        ProjectWork::AddFolder(path) => store
                            .as_ref()
                            .ok_or_else(|| {
                                std::io::Error::other("No local profile directory is available.")
                            })
                            .and_then(|store| store.add_folder(&path, true))
                            .map(|project| (project, None)),
                        ProjectWork::Create(name) => {
                            register_managed_project(store.as_ref(), &name)
                        }
                        ProjectWork::Clone {
                            remote,
                            destination,
                        } => register_cloned_project(
                            store.as_ref(),
                            &remote,
                            destination,
                            clone_transport,
                        ),
                    },
                    move |result, _| {
                        busy.set(false);
                        finish(
                            result.unwrap_or_else(|error| {
                                Err(std::io::Error::other(format!("{error:?}")))
                            }),
                            action,
                        );
                    },
                );
            }
            let pending = project_busy.clone();
            let work = queued_project.clone();
            let clear_error = picker_error.clone();
            let home_for_clone = home.clone();
            let active_for_clone = active_root.clone();
            let menu = root_palette.clone();
            let menu_step = picker.clone();
            let menu_sources = remote_flow.clone();
            let menu_threads = thread_projects.clone();
            let menu_scratch = scratch_open.clone();
            let menu_new = new_project.clone();
            let menu_shell = shell_keys.clone();
            let menu_can_scratch = projects.is_some();
            let menu_can_find = menu_selection.get().is_some();
            let start_scratch: Rc<dyn Fn()> = {
                let scratch = scratch_open.clone();
                let project = menu_active_project.clone();
                let selected = menu_selection.clone();
                let jump = message_jump.clone();
                let rename = thread_title_editor.clone();
                let rows = menu_thread_history.clone();
                let error = menu_history_error.clone();
                let sidebar = sidebar_search.clone();
                Rc::new(move || {
                    error.set(rows.refresh());
                    sidebar.reset();
                    rename.clear();
                    jump.set(None);
                    selected.set(None);
                    project.set(None);
                    scratch.set(true);
                })
            };
            shell_keys.set_scratch(menu_can_scratch.then(|| start_scratch.clone()));
            if picker.get() == Picker::Root
                && let Some(generation) = root_palette.take_recent_request()
                && let Some(thread_store) = menu_history_store.clone()
            {
                let registry = projects.clone();
                let current = menu_selection.get().map(|turn| turn.id);
                let palette = root_palette.clone();
                let visible = picker.clone();
                let palette_device = device.clone();
                cx.spawn_blocking(
                    move || {
                        let registered = registry
                            .as_ref()
                            .and_then(|registry| registry.list().ok())
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|row| row.root.is_dir())
                            .collect::<Vec<_>>();
                        let mut workspaces = vec![Workspace::Scratch];
                        workspaces.extend(
                            registered
                                .iter()
                                .map(|row| Workspace::Local(row.root.clone())),
                        );
                        let rows = thread_store
                            .recent(&workspaces, None, usize::MAX)
                            .unwrap_or_default()
                            .into_iter()
                            .filter_map(|row| {
                                let subtitle = match &row.workspace {
                                    Workspace::Scratch => "No project".into(),
                                    Workspace::Local(path) => registered
                                        .iter()
                                        .find(|project| &project.root == path)?
                                        .title(),
                                };
                                Some(root_palette::RecentChoice {
                                    id: row.summary.id,
                                    active: current == Some(row.summary.id),
                                    workspace: row.workspace,
                                    title: row.summary.title,
                                    subtitle,
                                })
                            })
                            .collect();
                        let project_choices = registered
                            .into_iter()
                            .map(|project| root_palette::ProjectChoice {
                                subtitle: format!("{palette_device} · {}", project.root.display()),
                                project,
                            })
                            .collect();
                        (rows, project_choices)
                    },
                    move |result, _runtime| {
                        if visible.get() != Picker::Closed
                            && let Ok((rows, projects)) = result
                        {
                            palette.show_results(generation, rows, projects);
                        }
                    },
                );
            }
            let menu_store = menu_history_store.clone();
            let menu_project = menu_active_project.clone();
            let menu_history = menu_thread_history.clone();
            let menu_error = menu_history_error.clone();
            let menu_jump = message_jump.clone();
            let menu_rename = thread_title_editor.clone();
            let menu_sidebar_search = sidebar_search.clone();
            let menu_icon = project_icon_revision.clone();
            let menu_root = active_root.clone();
            let palette_query = if picker.get() == Picker::Root {
                root_palette.query.get()
            } else {
                String::new()
            };
            let candidates =
                if !palette_query.starts_with('>') && message_search::qualifies(&palette_query) {
                    root_palette
                        .recent
                        .get()
                        .into_iter()
                        .take(message_search::PALETTE_MESSAGE_SCAN_LIMIT)
                        .map(|row| message_search::Candidate {
                            id: row.id,
                            workspace: row.workspace,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
            let palette_messages = palette_message_lookup.poll_palette(
                cx,
                menu_history_store.as_ref(),
                candidates,
                palette_query.clone(),
                message_history_revision.get(),
            );
            let menu_hits = match &palette_messages {
                message_search::Results::Ready(hits) => hits.clone(),
                _ => Vec::new(),
            };
            let menu_find_input = thread_find_input.clone();
            let menu_settings_route = settings_navigation.clone();
            let menu_settings_open = settings_open.clone();
            let menu_folder_wanted = folder_wanted.clone();
            let desktop = project_picker::overlay(
                workspace,
                picker.clone(),
                path.clone(),
                new_project.clone(),
                remote_flow.clone(),
                thread_projects.clone(),
                root_palette.clone(),
                palette_messages,
                &device,
                active_name.as_deref(),
                cx.viewport().height,
                menu_can_scratch,
                menu_can_find,
                active_root.as_deref(),
                projects.as_ref().map(|store| store.data_dir().to_owned()),
                creating,
                home.clone(),
                project_base.value(),
                project_base.use_host_folders(),
                local_browse.clone(),
                picker_error.get(),
                move |request| {
                    if pending.get() {
                        return;
                    }
                    match request {
                        ProjectRequest::PickFolder(start) => {
                            clear_error.set(None);
                            menu_folder_wanted.set(Some(start));
                        }
                        ProjectRequest::RootAction(action) => {
                            if menu_step.get() != Picker::Root {
                                return;
                            }
                            clear_error.set(None);
                            match action {
                                root_palette::Action::ThreadHere => {
                                    menu_step.set(Picker::Closed);
                                    menu_shell.run_current_project_draft();
                                }
                                root_palette::Action::ChooseThread => {
                                    let choices = projects
                                        .as_ref()
                                        .and_then(|store| store.list().ok())
                                        .unwrap_or_default()
                                        .into_iter()
                                        .filter(|row| row.root.is_dir())
                                        .collect();
                                    menu_threads.begin(choices);
                                    menu.remember_root(true);
                                    menu_step.set(Picker::ThreadProjects);
                                    menu_threads.request_focus();
                                }
                                root_palette::Action::Scratch if menu_can_scratch => {
                                    menu_step.set(Picker::Closed);
                                    start_scratch();
                                }
                                root_palette::Action::GoToFile => {
                                    begin_files(true, file_picker::Mode::Names);
                                }
                                root_palette::Action::SearchContents => {
                                    begin_files(true, file_picker::Mode::Contents);
                                }
                                root_palette::Action::OpenSetting(target) => {
                                    menu_step.set(Picker::Closed);
                                    menu_settings_route.open_from_palette(target);
                                    menu_settings_open.set(true);
                                }
                                root_palette::Action::FindCurrent if menu_can_find => {
                                    menu_step.set(Picker::Closed);
                                    menu_shell.run_thread_find();
                                }
                                root_palette::Action::NewProject if projects.is_some() => {
                                    menu_new.reset();
                                    menu.remember_root(true);
                                    menu_step.set(Picker::New);
                                }
                                root_palette::Action::AddProject if projects.is_some() => {
                                    menu.remember_root(true);
                                    menu_sources.open_sources(&menu_step);
                                }
                                action @ (root_palette::Action::OpenRecent(_)
                                | root_palette::Action::OpenMessage(_)
                                | root_palette::Action::OpenProject(_)) => {
                                    let opened = (|| {
                                        let store = menu_store.as_ref().ok_or_else(|| {
                                            std::io::Error::other("No local profile.")
                                        })?;
                                        let (workspace, turn) = match action {
                                            root_palette::Action::OpenRecent(id)
                                            | root_palette::Action::OpenMessage(id) => {
                                                let thread =
                                                    store.load_active(id)?.ok_or_else(|| {
                                                        std::io::Error::other(
                                                            "Thread is no longer available.",
                                                        )
                                                    })?;
                                                (thread.workspace.clone(), Some(thread))
                                            }
                                            root_palette::Action::OpenProject(index) => {
                                                let path = menu.projects.get().get(index).ok_or_else(|| std::io::Error::other("Project result is no longer available."))?.project.root.clone();
                                                let workspace = Workspace::Local(path);
                                                let thread = match store
                                                    .recent(
                                                        std::slice::from_ref(&workspace),
                                                        None,
                                                        1,
                                                    )?
                                                    .first()
                                                {
                                                    Some(row) => {
                                                        store.load_active(row.summary.id)?.filter(
                                                            |thread| thread.workspace == workspace,
                                                        )
                                                    }
                                                    None => None,
                                                };
                                                (workspace, thread)
                                            }
                                            _ => unreachable!(),
                                        };
                                        if let Some(thread) = &turn {
                                            store.workspace_directory(thread)?;
                                        }
                                        let project = match &workspace {
                                            Workspace::Scratch => None,
                                            Workspace::Local(path) => {
                                                let registry =
                                                    projects.as_ref().ok_or_else(|| {
                                                        std::io::Error::other("No local projects.")
                                                    })?;
                                                if path.real_path()? != *path
                                                    || !registry
                                                        .list()?
                                                        .iter()
                                                        .any(|row| &row.root == path)
                                                {
                                                    return Err(std::io::Error::other(
                                                        "This project is no longer registered.",
                                                    ));
                                                }
                                                if menu_root.as_ref() == Some(path) {
                                                    menu_project.get()
                                                } else {
                                                    Some(registry.open(path)?)
                                                }
                                            }
                                        };
                                        if let Some(thread) = &turn {
                                            let _ = store.mark_opened(thread.id);
                                        }
                                        Ok::<_, std::io::Error>((turn, project, workspace))
                                    })();
                                    match opened {
                                        Ok((turn, project, workspace)) => {
                                            if menu_root.as_ref()
                                                != project.as_ref().map(|row| &row.root)
                                            {
                                                menu_sidebar_search.reset();
                                                menu_icon.set(menu_icon.get().wrapping_add(1));
                                            }
                                            let jump = if let (
                                                root_palette::Action::OpenMessage(id),
                                                Some(thread),
                                            ) = (action, &turn)
                                            {
                                                menu_hits
                                                    .iter()
                                                    .find(|hit| hit.thread_id == id)
                                                    .cloned()
                                                    .and_then(|hit| {
                                                        message_jump::Jump::from_result(
                                                            thread,
                                                            hit,
                                                            &palette_query,
                                                        )
                                                    })
                                            } else {
                                                None
                                            };
                                            if let Some(jump) = &jump {
                                                menu_find_input.set_text(jump.query.clone());
                                            }
                                            menu_jump.set(jump);
                                            menu_rename.clear();
                                            menu_error.set(menu_history.refresh());
                                            menu_scratch
                                                .set(matches!(workspace, Workspace::Scratch));
                                            menu_project.set(project);
                                            menu_selection.set(turn);
                                            menu_step.set(Picker::Closed);
                                        }
                                        Err(error) => {
                                            clear_error.set(Some(format!(
                                                "Could not open the selected result: {error}"
                                            )));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        ProjectRequest::Create(name) => {
                            clear_error.set(None);
                            *work.borrow_mut() = Some(ProjectWork::Create(name));
                            pending.set(true);
                        }
                        ProjectRequest::Clone {
                            remote,
                            destination,
                        } => {
                            let result = confirm_clone_destination(
                                projects.as_ref(),
                                &destination,
                                home_for_clone.as_deref(),
                                active_for_clone.as_deref(),
                            );
                            match result {
                                Ok(destination) => {
                                    clear_error.set(None);
                                    *work.borrow_mut() = Some(ProjectWork::Clone {
                                        remote,
                                        destination,
                                    });
                                    pending.set(true);
                                }
                                Err(error) => {
                                    finish_project(Err(error), ProjectAction::Clone);
                                }
                            }
                        }
                        ProjectRequest::StartThread(path) => {
                            let result = projects
                                .as_ref()
                                .ok_or_else(|| {
                                    std::io::Error::other(
                                        "No local profile directory is available.",
                                    )
                                })
                                .and_then(|store| {
                                    if path.real_path()? != path
                                        || !store.list()?.iter().any(|saved| saved.root == path)
                                    {
                                        return Err(std::io::Error::new(
                                            std::io::ErrorKind::NotFound,
                                            "The saved project is no longer available.",
                                        ));
                                    }
                                    store.open(&path)
                                })
                                .map(|project| (project, None));
                            finish_project(result, ProjectAction::Open);
                        }
                        ProjectRequest::Open {
                            input,
                            create_if_missing,
                        } => {
                            if create_if_missing && projects.is_some() {
                                clear_error.set(None);
                                *work.borrow_mut() = Some(ProjectWork::AddFolder(input));
                                pending.set(true);
                                return;
                            }
                            let result = projects
                                .as_ref()
                                .ok_or_else(|| {
                                    std::io::Error::other(
                                        "No local profile directory is available.",
                                    )
                                })
                                .and_then(|store| store.open(&input))
                                .map(|project| (project, None));
                            finish_project(result, ProjectAction::Open);
                        }
                    }
                },
            );
            let desktop = if picker.get() == Picker::Files {
                let current = open_checkout.root();
                let thread = file_thread;
                let file_state = files.clone();
                let selection = picker.clone();
                let close_route = picker.clone();
                let restore = root_palette.clone();
                let return_to_root = files.returns_to_root();
                let viewport = cx.viewport();
                files.overlay(
                    desktop,
                    active_name.as_deref(),
                    Size::new(viewport.width, viewport.height),
                    move || {
                        if return_to_root {
                            restore.focus.request_focus();
                            close_route.set(Picker::Root);
                        } else {
                            close_route.set(Picker::Closed);
                        }
                    },
                    move |relative, line| {
                        if let Some(root) = &current {
                            file_state.open_path(root.clone(), thread, relative, line);
                            selection.set(Picker::Closed);
                        }
                    },
                )
            } else {
                desktop
            };
            let desktop = {
                let close = commit_session.clone();
                let dismiss = commit_session.clone();
                let file_picker = files.clone();
                let source = commit_target.clone();
                let latest = commit_checkout;
                let submit_session = commit_session.clone();
                let submit_target = commit_target.clone();
                let submit_controls = git_controls.clone();
                let desktop = git_controls.overlay(desktop, commit_target.as_ref());
                let desktop = action_controls.overlay(desktop);
                let desktop = pull_requests.overlay(desktop);
                git_commit_dialog::overlay(
                    desktop,
                    commit_load,
                    Rc::new(move |path| {
                        let Some(target) = &source else { return };
                        if !latest.shows(target.thread, &target.root) {
                            return;
                        }
                        file_picker.open_path(
                            target.root.clone(),
                            Some(target.thread),
                            butler::folder::git_path(path)
                                .unwrap_or(Path::new(""))
                                .to_owned(),
                            None,
                        );
                        close.close();
                    }),
                    Rc::new(move || dismiss.close()),
                    Rc::new(move |intent| {
                        submit_session.close();
                        if let Some(target) = &submit_target {
                            submit_controls.commit(target.root.clone(), intent);
                        }
                    }),
                )
            };
            let desktop = match (composer_menus.editing.get(), editing_thread.get()) {
                (Some((thread, exchange)), Some(turn)) if turn.id == thread => {
                    let (cancel, done) = (
                        composer_menus.editing.clone(),
                        composer_menus.editing.clone(),
                    );
                    let (chat, menus) = (chat.clone(), composer_menus.clone());
                    let (saved, drafts) = (conversation_saved.clone(), unsent_saved_drafts.clone());
                    archive_settings::destructive_confirmation_overlay(
                        desktop,
                        "Edit from here?".into(),
                        "Rewind the chat to before this message. Your prompt returns to the message box. Files keep their changes.".into(),
                        composer_menus.edit_focus.0.clone(),
                        composer_menus.edit_focus.1.clone(),
                        Rc::new(move || {
                            cancel.set(None);
                        }),
                        Rc::new(move || {
                            done.set(None);
                            let Some(message) = exchange
                                .checked_sub(1)
                                .and_then(|later| turn.follow_ups.get(later))
                            else {
                                return;
                            };
                            match chat.rewind(&turn, exchange) {
                                Ok(kept) => {
                                    let editor = drafts.editor(kept.id);
                                    editor.controller.set_text(message.prompt.clone());
                                    editor.changed(&message.prompt);
                                    editor.focus.request_focus();
                                    menus.error.set(None);
                                    menus.typed();
                                    saved(kept);
                                }
                                Err(cause) => {
                                    menus.error.set(Some(format!("Could not rewind: {cause}")));
                                }
                            }
                        }),
                    )
                }
                _ => desktop,
            };
            let desktop = thread_question.overlay(desktop);
            let show_settings = settings_open.get();
            schedules.poll(cx);
            preferences.poll(cx);
            settings_navigation.poll(cx, show_settings, refresh_archived_history);
            if show_settings {
                let close = {
                    let (settings_open, chat) = (settings_open.clone(), chat.clone());
                    move || {
                        settings_open.set(false);
                        // An agent may have been installed meanwhile.
                        chat.programs().forget();
                        chat.refresh_providers();
                    }
                };
                shell_keys.set_settings_close(Some(close.clone()));
                chat.programs().check(cx);
                provider_settings::overlay(
                    desktop,
                    &device,
                    settings_navigation.clone(),
                    settings_provider.clone(),
                    provider_names.clone(),
                    chat.programs().clone(),
                    project_base.clone(),
                    close,
                    #[cfg(test)]
                    fixture_enabled.clone(),
                )
            } else {
                shell_keys.set_settings_close(None::<fn()>);
                desktop
            }
        };
        let root = {
            let close = files.clone();
            terminals.confirmation_overlay(cx, root, move |scope, key| {
                close.close_terminal_surface(scope, key)
            })
        };
        let root = {
            let close = drawer_terminals.clone();
            drawer_terminals.confirmation_overlay(cx, root, move |scope, key| {
                close.close_drawer_group(scope, key);
            })
        };
        typography::scaled(Directionality::new(TextDirection::Ltr, root).into())
    })?;
    app.dispatch(move |runtime| {
        details_clipboard.bind(runtime.dispatcher());
        account_clipboard.bind(runtime.dispatcher());
        terminal_clipboard.bind(runtime.dispatcher());
    });
    Ok(app)
}

fn register_managed_project(
    store: Option<&LocalProjects>,
    name: &str,
) -> std::io::Result<(LocalProject, Option<String>)> {
    let store =
        store.ok_or_else(|| std::io::Error::other("No local profile directory is available."))?;
    let created = managed_projects::create(store.data_dir(), name)?;
    let project = store
        .open_named(&created.root, &created.title)
        .map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!(
                    "Git folder created at {} but could not be registered: {error}",
                    created.root.display()
                ),
            )
        })?;
    Ok((project, created.warning))
}

fn confirm_clone_destination(
    store: Option<&LocalProjects>,
    input: &str,
    home: Option<&Path>,
    active: Option<&Path>,
) -> std::io::Result<CloneDestination> {
    let store =
        store.ok_or_else(|| std::io::Error::other("No local profile directory is available."))?;
    let target = remote_projects::resolve_destination(input, home, active)?;
    let parent = target
        .parent()
        .ok_or_else(|| std::io::Error::other("Choose a project directory."))?;
    let name = target
        .file_name()
        .ok_or_else(|| std::io::Error::other("Choose a project folder name."))?;
    CloneDestination::confirmable_creating_parents(parent, name, store.data_dir())
}

fn register_cloned_project(
    store: Option<&LocalProjects>,
    remote: &RemoteProject,
    destination: CloneDestination,
    clone_transport: CloneTransport,
) -> std::io::Result<(LocalProject, Option<String>)> {
    let store =
        store.ok_or_else(|| std::io::Error::other("No local profile directory is available."))?;
    let root = destination.commit(|workspace| clone_transport(&remote.url, workspace))?;
    let project = store.open(&root).map_err(|error| {
        std::io::Error::new(
            error.kind(),
            "The checkout is on disk, but Butler could not register the project.",
        )
    })?;
    Ok((project, None))
}

fn local_home() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn profile_root() -> Option<PathBuf> {
    env::var_os("XDG_STATE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("LOCALAPPDATA")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            env::var_os("HOME")
                .filter(|path| !path.is_empty())
                .map(|home| PathBuf::from(home).join(".local/state"))
        })
        .map(|base| base.join("butler"))
}

fn machine_label() -> String {
    env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this computer".to_owned())
}

#[cfg(test)]
mod offline_fixture {
    use super::*;
    use butler::{
        scratch::ScratchWorkspaces,
        threads::{Conversation, Exchange, ThreadStore, Workspace},
    };
    use std::{cell::RefCell, collections::HashMap, io, rc::Rc};
    use uuid::Uuid;

    #[derive(Clone)]
    pub struct Fixture {
        state: Option<PathBuf>,
        thread: Signal<Uuid>,
        input: TextEditingController,
        error: Signal<Option<String>>,
        follow_ups: Rc<RefCell<HashMap<Uuid, FollowUp>>>,
    }

    #[derive(Clone)]
    struct FollowUp {
        input: TextEditingController,
        error: Signal<Option<String>>,
    }

    impl Fixture {
        pub fn new(state: Option<PathBuf>) -> Self {
            Self {
                state,
                thread: Signal::new(Uuid::new_v4()),
                input: TextEditingController::new(),
                error: Signal::new(None),
                follow_ups: Rc::default(),
            }
        }

        pub fn reset(&self) {
            self.thread.set(Uuid::new_v4());
            self.input.clear();
            self.error.set(None);
        }

        pub fn composer(
            &self,
            project: Option<PathBuf>,
            current: Option<Conversation>,
            on_saved: impl Fn(Conversation) + 'static,
        ) -> workspace::OfflineDraft {
            if let Some(current) = current {
                let follow_up = self
                    .follow_ups
                    .borrow_mut()
                    .entry(current.id)
                    .or_insert_with(|| FollowUp {
                        input: TextEditingController::new(),
                        error: Signal::new(None),
                    })
                    .clone();
                let state = self.state.clone();
                return workspace::OfflineDraft {
                    input: follow_up.input.clone(),
                    error: follow_up.error.get(),
                    send: Rc::new(move |prompt| {
                        if prompt.trim().is_empty() {
                            return;
                        }
                        let result = state
                            .as_ref()
                            .ok_or_else(|| io::Error::other("No local profile."))
                            .and_then(|state| {
                                ThreadStore::new(state).append(
                                    &current,
                                    Exchange {
                                        prompt,
                                        reply: format!(
                                            "Offline follow-up {} received.",
                                            current.follow_ups.len() + 1
                                        ),
                                    },
                                )
                            });
                        match result {
                            Ok(turn) => {
                                follow_up.error.set(None);
                                follow_up.input.clear();
                                on_saved(turn);
                            }
                            Err(problem) => {
                                follow_up.error.set(Some(problem.to_string()));
                            }
                        }
                    }),
                };
            }
            let fixture = self.clone();
            let state = self.state.clone();
            let thread = self.thread.get();
            workspace::OfflineDraft {
                input: self.input.clone(),
                error: self.error.get(),
                send: Rc::new(move |prompt| {
                    if prompt.trim().is_empty() || fixture.thread.get() != thread {
                        return;
                    }
                    let result = (|| {
                        let state = state
                            .as_ref()
                            .ok_or_else(|| io::Error::other("No local profile."))?;
                        let target = match &project {
                            Some(project) => Workspace::Local(project.clone()),
                            None => {
                                ScratchWorkspaces::new(state).prepare(
                                    thread,
                                    "2026-11-24",
                                    &prompt,
                                )?;
                                Workspace::Scratch
                            }
                        };
                        let turn = Conversation {
                            id: thread,
                            workspace: target,
                            prompt,
                            reply: "Offline test reply received.".into(),
                            follow_ups: vec![],
                            worktree: None,
                        };
                        ThreadStore::new(state).save(&turn)?;
                        Ok::<_, io::Error>(turn)
                    })();
                    match result {
                        Ok(turn) => {
                            fixture.reset();
                            on_saved(turn);
                        }
                        Err(problem) => {
                            fixture.error.set(Some(problem.to_string()));
                        }
                    }
                }),
            }
        }
    }
}

#[cfg(test)]
mod ui_tests {
    include!("archive_scope_ui_test.rs");
    include!("agent_chat_ui_test.rs");
    use super::*;
    use incular::testing::Simulation;
    use std::{fs, thread, time::Duration};

    const PRIMARY: Code = if cfg!(target_os = "macos") {
        Code::MetaLeft
    } else {
        Code::ControlLeft
    };

    fn interact<R: Send + 'static>(
        app: &mut Application,
        test: impl FnOnce(Simulation) -> R + Send + 'static,
    ) -> R {
        let simulation = app.simulation();
        let worker = thread::spawn(move || test(simulation));
        for _ in 0..2500 {
            app.process_simulation_requests();
            app.process_runtime_work_at(std::time::Instant::now());
            if worker.is_finished() {
                return worker.join().unwrap();
            }
            thread::park_timeout(Duration::from_millis(1));
        }
        panic!("simulation request was not serviced");
    }

    /// Pump a complete window frame for assertions that do not inject new
    /// input. The ordinary input driving helper only drains runtime work.
    fn interact_with_frames(
        app: &mut Application,
        size: Size,
        test: impl FnOnce(Simulation) + Send + 'static,
    ) {
        interact_with_observed_frames(app, size, move |sim, _| test(sim));
    }

    fn interact_with_observed_frames(
        app: &mut Application,
        size: Size,
        test: impl FnOnce(Simulation, std::sync::Arc<std::sync::atomic::AtomicU64>) + Send + 'static,
    ) {
        interact_with_frame_phases(app, size, &["single scenario"], move |sim, frames, _| {
            test(sim, frames);
        });
    }

    fn interact_with_frame_phases(
        app: &mut Application,
        size: Size,
        names: &[&str],
        test: impl FnOnce(
            Simulation,
            std::sync::Arc<std::sync::atomic::AtomicU64>,
            std::sync::Arc<std::sync::atomic::AtomicUsize>,
        ) + Send
        + 'static,
    ) {
        use std::sync::{
            Arc,
            atomic::{AtomicU64, AtomicUsize, Ordering},
        };
        const IDLE_BUDGET: Duration = Duration::from_secs(12);
        let simulation = app.simulation();
        let window = app.primary_window();
        let frames = Arc::new(AtomicU64::new(0));
        let phase = Arc::new(AtomicUsize::new(0));
        let worker_frames = frames.clone();
        let worker_phase = phase.clone();
        let worker = thread::spawn(move || test(simulation, worker_frames, worker_phase));
        let started = std::time::Instant::now();
        let total_deadline = started + IDLE_BUDGET * names.len() as u32;
        let mut idle_deadline = started + IDLE_BUDGET;
        let mut current = 0;
        loop {
            let frame = std::time::Instant::now();
            let entered = phase.load(Ordering::Acquire);
            assert!(
                entered >= current && entered < names.len(),
                "invalid test phase"
            );
            if entered != current {
                current = entered;
                idle_deadline = frame + IDLE_BUDGET;
            }
            if worker.is_finished() {
                worker.join().unwrap();
                return;
            }
            assert!(
                frame < idle_deadline && frame < total_deadline,
                "simulation did not finish while pumping desktop frames (phase: {}; {} frames)",
                names[current],
                frames.load(Ordering::Relaxed),
            );
            app.process_simulation_requests();
            app.process_runtime_work_at(frame);
            app.run_window_frame_at(window, Constraints::tight(size), frame)
                .unwrap();
            frames.fetch_add(1, Ordering::Release);
            thread::park_timeout(Duration::from_millis(4));
        }
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let tmp = env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-ui-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&tmp).unwrap();
            Self(tmp)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn welcome_agent_disclosure_remains_a_full_width_pointer_keyboard_and_semantic_action() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let mut app = application(
            Some(profile.clone()),
            Some(tmp.0.clone()),
            "Local device".into(),
        )
        .unwrap();
        let window = app.active_window_ids()[0];
        let observe = |app: &mut Application| {
            app.process_runtime_work();
            app.run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let semantics = runtime.tree().semantics();
                let mut ids = semantics.roots().to_vec();
                let mut trigger = None;
                let mut body_visible = false;
                while let Some(id) = ids.pop() {
                    let Some(node) = semantics.node(id) else {
                        continue;
                    };
                    if node.label.as_deref() == Some("Set up an agent")
                        && node.role == SemanticRole::Button
                    {
                        assert!(trigger.is_none());
                        trigger = Some((id, node.bounds, node.state.expanded));
                    }
                    body_visible |= node.label.as_deref() == Some("Antigravity");
                    ids.extend(node.children.iter().copied());
                }
                send.send((trigger.unwrap(), body_visible)).unwrap();
            });
            app.process_runtime_work();
            receive.try_recv().unwrap()
        };
        let ((_, bounds, open), visible) = observe(&mut app);
        assert_eq!(open, Some(true));
        assert!(visible);
        assert_eq!(bounds.origin.x, 416.0);
        assert_eq!(bounds.size, Size::new(584.0, 40.0));
        let right = Offset::new(
            bounds.origin.x + bounds.size.width - 3.0,
            bounds.origin.y + 20.0,
        );
        interact(&mut app, move |sim| sim.click_at(right).unwrap());
        let ((_, collapsed_bounds, open), visible) = observe(&mut app);
        assert_eq!(open, Some(false));
        assert_eq!(collapsed_bounds, bounds);
        assert!(!visible);
        interact(&mut app, |sim| {
            sim.focus("Set up an agent").unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let ((id, reopened, open), visible) = observe(&mut app);
        assert_eq!(open, Some(true));
        assert_eq!(reopened, bounds);
        assert!(visible);
        app.dispatch(move |runtime| {
            assert!(runtime.dispatch_semantic_action(id, SemanticAction::Activate))
        });
        let ((_, _, open), visible) = observe(&mut app);
        assert_eq!(open, Some(false));
        assert!(!visible);
        assert!(!Profile::new(&profile).onboarding_completed().unwrap());
    }

    #[test]
    fn welcome_turns_on_an_installed_agent_and_starts() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        fs::create_dir_all(&state).unwrap();
        let program = std::env::current_exe().unwrap();
        fs::write(
            state.join("settings.json"),
            serde_json::json!({ "providerBinaries": { "grok": program } }).to_string(),
        )
        .unwrap();
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            for _ in 0..200 {
                if sim.click("Turn on Grok").is_ok() {
                    sim.click("Start").unwrap();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("Grok was never found");
        });
        let profile = Profile::new(&state);
        assert!(profile.onboarding_completed().unwrap());
        assert!(
            profile
                .provider_enabled(butler::profile::Provider::Grok)
                .unwrap()
        );
    }

    #[test]
    fn creates_a_managed_project_and_reopens_its_original_title() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("New project").unwrap();
            sim.focus("Project name").unwrap();
            sim.type_text("Café Build").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            for _ in 0..100 {
                if sim.focus("Open provider settings").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("created project did not activate");
        });
        let projects = LocalProjects::new(&state).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].title(), "Café Build");
        assert_eq!(projects[0].root.file_name().unwrap(), "cafe-build");
        assert!(projects[0].root.join(".git").is_dir());
        assert!(projects[0].root.join("assets/icon.svg").is_file());
        assert!(
            fs::read_to_string(projects[0].root.join("README.md"))
                .unwrap()
                .contains("# Café Build")
        );
        drop(app);
        let mut reopened = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            sim.focus("Open provider settings").unwrap();
        });
    }

    #[test]
    fn new_project_keeps_reference_summary_list_and_footer_spacing() {
        use incular::core::Transform;
        use incular::rendering::{Brush, PaintCommand};

        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("New project").unwrap();
        });

        let window = app.active_window_ids()[0];
        let observe = |app: &mut Application, title: &'static str| {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut separators = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                let rect = match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                        continue;
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                        continue;
                    }
                    PaintCommand::Rect { rect, color }
                        if *color == empty_workspace::rule_color() =>
                    {
                        rect
                    }
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == empty_workspace::rule_color() => &rrect.rect,
                    _ => continue,
                };
                if rect.size == Size::new(574.0, 1.0) {
                    separators.push(transforms.last().unwrap().transform_point(rect.origin));
                }
            }
            assert_eq!(separators, [Offset::new(353.0, 249.0)]);

            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let semantics = runtime.tree().semantics();
                let mut ids = semantics.roots().to_vec();
                let mut summary = None;
                let mut existing = None;
                while let Some(id) = ids.pop() {
                    let Some(node) = semantics.node(id) else {
                        continue;
                    };
                    match node.label.as_deref() {
                        Some(text) if text == title => summary = Some(node.bounds),
                        Some("Add existing project") if node.role == SemanticRole::Button => {
                            existing = Some(node.bounds)
                        }
                        _ => {}
                    }
                    ids.extend(node.children.iter().copied());
                }
                send.send((summary.unwrap(), existing.unwrap())).unwrap();
            });
            app.process_runtime_work();
            let (summary, existing) = receive.try_recv().unwrap();
            assert!(summary.origin.y >= 137.0 && summary.origin.y < 161.0);
            assert_eq!(existing.origin, Offset::new(353.0, 193.0));
            assert_eq!(existing.size, Size::new(574.0, 48.0));
        };
        observe(&mut app, "New project");
        interact(&mut app, |sim| {
            sim.type_into("Project name", "Case Review").unwrap();
        });
        observe(&mut app, "Case Review");
        interact(&mut app, |sim| {
            sim.click("Add existing project").unwrap();
            sim.focus("Local folder").unwrap();
        });
        assert!(LocalProjects::new(state).list().unwrap().is_empty());
    }

    #[test]
    fn project_sources_are_searched_and_escape_or_a_press_outside_closes_them() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app = application_with_transport(
            Some(state),
            Some(tmp.0.clone()),
            "Fixture".into(),
            |_, _| panic!("nothing is cloned here"),
        )
        .unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.focus("Search...").unwrap();
            sim.type_text("github").unwrap();
            assert!(sim.focus("Local folder").is_err());
            sim.click("GitHub repository").unwrap();
            sim.focus("Enter GitHub repository (owner/repo)").unwrap();
            sim.type_text("acme/web-app").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
            sim.press(Code::Escape).unwrap();
            sim.click("Add project").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Local folder").is_err());
            sim.click("Add project").unwrap();
            sim.focus("Local folder").unwrap();
            sim.click_at(Offset::new(30.0, 700.0)).unwrap();
            assert!(sim.focus("Local folder").is_err());
        });
    }

    #[test]
    fn git_url_requires_second_confirmation_and_registers_only_completed_checkout() {
        fn offline_checkout(url: &str, workspace: &CloneWorkspace) -> std::io::Result<()> {
            assert_eq!(url, "https://github.com/ButlerFixture/CaseRepo.git");
            let checkout = workspace.path();
            fs::create_dir(checkout.join(".git"))?;
            fs::write(checkout.join(".git/HEAD"), "ref: refs/heads/main\n")?;
            fs::write(checkout.join("README.md"), "Offline checkout fixture\n")
        }
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let selected_parent = tmp.0.join("Choose here");
        fs::create_dir(&selected_parent).unwrap();
        let repo = selected_parent.join("CaseRepo");
        let repo_before_confirm = repo.clone();
        let state_before_confirm = state.clone();
        let mut app = application_with_transport(
            Some(state.clone()),
            Some(tmp.0.clone()),
            "Fixture".into(),
            offline_checkout,
        )
        .unwrap();
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.focus("Enter Git clone URL").unwrap();
            sim.type_text("ButlerFixture/CaseRepo").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
            sim.click("Choose here").unwrap();
            assert!(!repo_before_confirm.exists());
            assert!(
                LocalProjects::new(&state_before_confirm)
                    .list()
                    .unwrap()
                    .is_empty()
            );
            sim.click("Create & Clone").unwrap();
            for _ in 0..100 {
                if sim.focus("Open provider settings").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("checkout did not activate");
        });
        let projects = LocalProjects::new(&state).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].title(), "CaseRepo");
        assert_eq!(projects[0].root, repo.real_path().unwrap());
        assert_eq!(
            fs::read_to_string(repo.join("README.md")).unwrap(),
            "Offline checkout fixture\n"
        );
        assert!(repo.join(".git/HEAD").is_file());
    }

    #[test]
    fn git_url_reviews_and_clones_under_the_configured_local_base() {
        fn checkout(_: &str, workspace: &CloneWorkspace) -> std::io::Result<()> {
            fs::create_dir(workspace.path().join(".git"))?;
            fs::write(workspace.path().join(".git/HEAD"), "ref: refs/heads/main\n")
        }
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let base = home.join("Sources");
        let repo = base.join("ReviewClone");
        fs::create_dir_all(base.join("Configured proof")).unwrap();
        fs::create_dir_all(home.join("Home decoy")).unwrap();
        let preferences = Profile::new(&profile);
        preferences.complete_onboarding().unwrap();
        preferences
            .save_add_project_base_directory("Sources")
            .unwrap();
        let mut app = application_with_transport(
            Some(profile.clone()),
            Some(home.clone()),
            "Fixture".into(),
            checkout,
        )
        .unwrap();
        let expected_before = repo.clone();
        let registry = profile.join("local-projects");
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "Fixture/ReviewClone")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Configured proof").unwrap();
            assert!(sim.focus("Home decoy").is_err());
            assert!(!expected_before.exists() && !registry.exists());
            sim.click("Create & Clone").unwrap();
            for _ in 0..100 {
                if sim.focus("Open provider settings").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("configured checkout did not activate");
        });
        let projects = LocalProjects::new(profile).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].root, repo.real_path().unwrap());
        assert!(!home.join("ReviewClone").exists());
    }

    #[test]
    fn git_url_host_folders_setting_creates_only_confirmed_nested_destination_and_can_reset() {
        fn checkout(url: &str, workspace: &CloneWorkspace) -> std::io::Result<()> {
            assert_eq!(url, "https://github.com/Fixture/HostLayout.git");
            fs::create_dir(workspace.path().join(".git"))?;
            fs::write(workspace.path().join(".git/HEAD"), "ref: refs/heads/main\n")
        }
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let base = home.join("Sources");
        let host = base.join("github.com");
        let target = host.join("Fixture").join("HostLayout");
        fs::create_dir_all(&base).unwrap();
        let preferences = Profile::new(&profile);
        preferences.complete_onboarding().unwrap();
        preferences
            .save_add_project_base_directory("Sources")
            .unwrap();
        let mut app = application_with_transport(
            Some(profile.clone()),
            Some(home.clone()),
            "Fixture".into(),
            checkout,
        )
        .unwrap();
        let prefs = preferences.clone();
        let host_before = host.clone();
        let registry = profile.join("local-projects");
        interact(&mut app, move |sim| {
            sim.click("Settings").unwrap();
            sim.click("Threads").unwrap();
            assert!(!prefs.clone_into_host_folders().unwrap());
            sim.click("Clone into host folders").unwrap();
            assert!(prefs.clone_into_host_folders().unwrap());
            sim.click("Back to workspace").unwrap();
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "Fixture/HostLayout")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            // The destination takes focus on entering review. The first
            // Enter only navigates; this separate confirmation starts clone.
            assert!(!host_before.exists() && !registry.exists());
            sim.press(Code::Enter).unwrap();
            for _ in 0..100 {
                if sim.focus("Open provider settings").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("nested checkout did not activate");
        });
        let projects = LocalProjects::new(&profile).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].root, target.real_path().unwrap());
        assert!(!base.join("HostLayout").exists());
        drop(app);
        let mut reopened = application(Some(profile), Some(home), "Fixture".into()).unwrap();
        interact(&mut reopened, move |sim| {
            sim.click("Open provider settings").unwrap();
            sim.click("Threads").unwrap();
            sim.click("Reset clone into host folders to default")
                .unwrap();
            assert!(!preferences.clone_into_host_folders().unwrap());
        });
    }

    #[test]
    fn git_url_destination_typeahead_updates_rows_without_starting_checkout() {
        fn no_checkout(_: &str, _: &CloneWorkspace) -> std::io::Result<()> {
            panic!("browsing must not clone");
        }
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let base = home.join("Sources");
        let selected = base.join("Alpine");
        fs::create_dir_all(selected.join("Browse Proof")).unwrap();
        fs::create_dir_all(base.join("Alpha")).unwrap();
        fs::create_dir_all(base.join(".Alpine hidden")).unwrap();
        fs::create_dir_all(home.join("Home Decoy")).unwrap();
        fs::write(base.join("Alpine File"), b"not a directory").unwrap();
        let preferences = Profile::new(&profile);
        preferences.complete_onboarding().unwrap();
        preferences
            .save_add_project_base_directory("Sources")
            .unwrap();
        let mut app = application_with_transport(
            Some(profile.clone()),
            Some(home),
            "Fixture".into(),
            no_checkout,
        )
        .unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "Fixture/CaseRepo")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Alpha").unwrap(); // The pinned leaf is not a row filter.
            sim.focus("Alpine").unwrap();
            assert!(sim.focus("Home Decoy").is_err());
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.type_text("~/Sources/alpi").unwrap();
            sim.focus("Alpine").unwrap();
            assert!(sim.focus("Alpha").is_err());
            assert!(sim.focus(".Alpine hidden").is_err());
            assert!(sim.focus("Alpine File").is_err());
            sim.click("Alpine").unwrap(); // Picks a base, not an installation.
            sim.focus("Browse Proof").unwrap();
            sim.focus("Create & Clone").unwrap();
            sim.press(Code::Escape).unwrap();
        });
        assert!(!selected.join("CaseRepo").exists());
        assert!(!profile.join("local-projects").exists());
        assert_eq!(
            fs::read(base.join("Alpine File")).unwrap(),
            b"not a directory"
        );
    }

    #[test]
    fn git_url_review_arrows_enter_tab_navigate_and_primary_enter_confirms() {
        fn checkout(_: &str, workspace: &CloneWorkspace) -> std::io::Result<()> {
            fs::create_dir(workspace.path().join(".git"))?;
            fs::write(workspace.path().join(".git/HEAD"), "ref: refs/heads/main\n")
        }
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let pick = home.join("Choose Destination");
        let child = pick.join("Proof Child");
        fs::create_dir_all(child.join("Deep Proof")).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application_with_transport(
            Some(profile.clone()),
            Some(home.clone()),
            "Fixture".into(),
            checkout,
        )
        .unwrap();
        let unchecked = pick.clone();
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "Fixture/CaseRepo")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            sim.press(Code::ArrowDown).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Proof Child").unwrap();
            assert!(!unchecked.join("CaseRepo").exists());
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
            sim.press(Code::Tab).unwrap();
            sim.focus("Deep Proof").unwrap();
            assert!(!unchecked.join("Proof Child").join("CaseRepo").exists());
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
            sim.press(Code::ArrowUp).unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.key_up(modifier).unwrap();
            for _ in 0..100 {
                if sim.focus("Open provider settings").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("explicit primary confirmation did not activate");
        });
        let saved = LocalProjects::new(profile).list().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].root, child.join("CaseRepo").real_path().unwrap());
        assert!(!pick.join("CaseRepo").exists());
        assert!(!home.join("CaseRepo").exists());
    }

    #[test]
    fn git_url_review_empty_backspace_returns_to_sources_without_checkout() {
        fn no_checkout(_: &str, _: &CloneWorkspace) -> std::io::Result<()> {
            panic!("closing a preview must not clone");
        }
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application_with_transport(
            Some(profile.clone()),
            Some(tmp.0.clone()),
            "Fixture".into(),
            no_checkout,
        )
        .unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "Fixture/CaseRepo")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.press(Code::Delete).unwrap();
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
            sim.press(Code::Backspace).unwrap();
            sim.focus("Git URL").unwrap();
            assert!(sim.focus("Create & Clone").is_err());
        });
        assert!(!profile.join("local-projects").exists());
        assert!(!tmp.0.join("CaseRepo").exists());
    }

    #[test]
    fn git_url_review_resolves_parent_relative_selection_against_the_active_project() {
        fn checkout(_: &str, workspace: &CloneWorkspace) -> std::io::Result<()> {
            fs::create_dir(workspace.path().join(".git"))?;
            fs::write(workspace.path().join(".git/HEAD"), "ref: refs/heads/main\n")
        }
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let root = tmp.0.join("workspace");
        let active = root.join("Active");
        let sibling = root.join("other");
        for folder in [
            &home,
            &active,
            &sibling.join("Relative Proof"),
            &home.join("other").join("Home Proof"),
        ] {
            fs::create_dir_all(folder).unwrap();
        }
        let target = sibling.join("CaseRepo");
        Profile::new(&profile).complete_onboarding().unwrap();
        let projects = LocalProjects::new(&profile);
        projects.open(&active).unwrap();
        let before = fs::read(profile.join("local-projects")).unwrap();
        let registry = profile.join("local-projects");
        let target_before = target.clone();
        let mut app = application_with_transport(
            Some(profile.clone()),
            Some(home.clone()),
            "Fixture".into(),
            checkout,
        )
        .unwrap();
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "Fixture/CaseRepo")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.type_text("../other/CaseRepo").unwrap();
            sim.focus("Relative Proof").unwrap();
            assert!(sim.focus("Home Proof").is_err());
            assert_eq!(fs::read(registry).unwrap(), before);
            assert!(!target_before.exists());
            sim.click("Create & Clone").unwrap();
            // The previous project's identical provider button can remain
            // visible during the worker. Require the newly active project.
            for _ in 0..100 {
                if sim.focus("New thread in CaseRepo").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("confirmed relative checkout did not activate");
        });
        let saved = projects.list().unwrap();
        assert_eq!(saved[0].root, target.real_path().unwrap());
        assert_eq!(saved[1].root, active.real_path().unwrap());
        assert!(!home.join("other").join("CaseRepo").exists());
    }

    #[test]
    fn git_url_footer_hints_only_working_actions_and_keyboard_keeps_clone_explicit() {
        fn never_clone(_: &str, _: &CloneWorkspace) -> std::io::Result<()> {
            panic!("the Git URL keyboard test must not reach the clone transport")
        }
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let home_before = fs::read_dir(&tmp.0).unwrap().count();
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app = application_with_transport(
            Some(state.clone()),
            Some(tmp.0.clone()),
            "Fixture".into(),
            never_clone,
        )
        .unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
        });

        use incular::core::Transform;
        use incular::rendering::{Brush, PaintCommand};
        let window = app.active_window_ids()[0];
        let assert_footer = |app: &mut Application| {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut footer = None;
            let mut keys = Vec::new();
            let mut rules = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::Rect { rect, color } if *color == Color::rgba(24, 24, 27, 18) => {
                        rules.push((
                            transforms.last().unwrap().transform_point(rect.origin),
                            rect.size,
                        ));
                    }
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } => {
                        let top_left = transforms
                            .last()
                            .unwrap()
                            .transform_point(rrect.rect.origin);
                        if *color == Color::rgba(24, 24, 27, 6) {
                            footer = Some((top_left, rrect.rect.size));
                        } else if *color == Color::rgba(24, 24, 27, 18) {
                            rules.push((top_left, rrect.rect.size));
                        } else if *color == Color::rgba(24, 24, 27, 20) {
                            keys.push((top_left, rrect.rect.size));
                        }
                    }
                    _ => {}
                }
            }
            let (origin, size) = footer.expect("Git URL footer drawn");
            assert_eq!(origin, Offset::new(353.0, 229.0));
            assert_eq!(size, Size::new(574.0, 41.0));
            assert!(rules.contains(&(origin, Size::new(574.0, 1.0))));
            // Include footer descendants only; the application can paint the
            // same alpha elsewhere (e.g. in the header or background).
            keys.retain(|(point, _)| point.y == origin.y + 11.0);
            keys.sort_by(|left, right| left.0.x.total_cmp(&right.0.x));
            assert_eq!(keys.len(), 3, "Continue, Back and Close keycaps only");
            assert_eq!(keys[0].0.x, origin.x + 16.0);
            assert!(keys.iter().all(|(_, size)| size.height == 20.0));
            assert!(keys[1].1.width > keys[0].1.width);
            assert!(keys[2].1.width < keys[0].1.width);
        };
        assert_footer(&mut app);

        interact(&mut app, |sim| {
            sim.focus("Enter Git clone URL").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Enter Git clone URL").unwrap();
            sim.type_text("x").unwrap();
            sim.press(Code::Backspace).unwrap();
            sim.focus("Enter Git clone URL").unwrap(); // deletion did not back out
            sim.press(Code::Backspace).unwrap();
            sim.focus("Git URL").unwrap();
            assert!(sim.focus("Enter Git clone URL").is_err());

            sim.click("Git URL").unwrap();
            sim.focus("Enter Git clone URL").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Git URL").is_err()); // direct Close, not Back
            assert!(sim.focus("Enter Git clone URL").is_err());

            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.click("Close").unwrap(); // preserve the pointer path
            assert!(sim.focus("Enter Git clone URL").is_err());

            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.type_into("Enter Git clone URL", "ButlerFixture/CaseRepo")
                .unwrap();
        });
        assert_footer(&mut app);
        interact(&mut app, |sim| {
            sim.press(Code::Enter).unwrap();
            sim.focus("Enter path (e.g. ~/projects/my-app)").unwrap();
        });
        assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), home_before + 1);
        assert!(!tmp.0.join("CaseRepo").exists());
        assert!(LocalProjects::new(state).list().unwrap().is_empty());
    }

    #[test]
    fn failed_git_url_checkout_leaves_destination_and_registry_untouched() {
        fn offline_failure(_: &str, workspace: &CloneWorkspace) -> std::io::Result<()> {
            fs::write(workspace.path().join("partial"), b"incomplete")?;
            Err(std::io::Error::other("Offline fixture checkout failed."))
        }
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app = application_with_transport(
            Some(state.clone()),
            Some(tmp.0.clone()),
            "Fixture".into(),
            offline_failure,
        )
        .unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Git URL").unwrap();
            sim.focus("Enter Git clone URL").unwrap();
            sim.type_text("ButlerFixture/Failure").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("Create & Clone").unwrap();
            for _ in 0..100 {
                if sim
                    .click("Could not clone project: Offline fixture checkout failed.")
                    .is_ok()
                {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("checkout failure was not reported");
        });
        assert!(!tmp.0.join("Failure").exists());
        assert!(LocalProjects::new(state).list().unwrap().is_empty());
        assert!(fs::read_dir(&tmp.0).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".butler-clone-")
        }));
    }

    #[test]
    fn new_project_keyboard_back_requires_empty_name_and_escape_closes_picker() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("New project").unwrap();
            sim.focus("Project name").unwrap();
            sim.type_text("A").unwrap();
            sim.press("Backspace".parse().unwrap()).unwrap();
            sim.focus("Project name").unwrap();
            sim.press("Backspace".parse().unwrap()).unwrap();
            sim.focus("New project").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Project name").unwrap();
            sim.press("Escape".parse().unwrap()).unwrap();
            assert!(sim.focus("Project name").is_err());
            sim.focus("Add project").unwrap();
        });
    }

    #[test]
    fn new_project_arrows_select_existing_without_creating() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let proposed = butler::managed_projects::preview_root(&state, "Do not create").unwrap();
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("New project").unwrap();
            sim.type_into("Project name", "Do not create").unwrap();
            sim.press(Code::ArrowDown).unwrap();
            sim.focus(if cfg!(target_os = "macos") {
                "Create (⌘ Enter)"
            } else {
                "Create (Ctrl Enter)"
            })
            .unwrap();
            sim.focus("Project name").unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.focus("Project name").unwrap();
            sim.key_down(Code::Enter).unwrap();
            sim.key_down(Code::Enter).unwrap();
            sim.key_up(Code::Enter).unwrap();
            sim.focus("Local folder").unwrap();
            assert!(sim.focus("Project name").is_err());
            sim.click("New project").unwrap();
            assert!(sim.focus("Create (Ctrl Enter)").is_err());
            assert!(sim.focus("Create (⌘ Enter)").is_err());
        });
        assert!(!proposed.exists());
        assert!(LocalProjects::new(state).list().unwrap().is_empty());
    }

    #[test]
    fn new_project_normal_and_selected_primary_enter_each_create_once() {
        for (name, selected) in [("Ordinary Name", false), ("Modified Name", true)] {
            let tmp = Fixture::new();
            let state = tmp.0.join("profile");
            Profile::new(&state).complete_onboarding().unwrap();
            let expected = butler::managed_projects::preview_root(&state, name).unwrap();
            let mut app =
                application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
            interact(&mut app, move |sim| {
                sim.click("Add project").unwrap();
                sim.click("New project").unwrap();
                sim.type_into("Project name", name).unwrap();
                let modifier = if cfg!(target_os = "macos") {
                    Code::MetaLeft
                } else {
                    Code::ControlLeft
                };
                if selected {
                    sim.press(Code::ArrowUp).unwrap();
                    sim.key_down(modifier).unwrap();
                }
                sim.key_down(Code::Enter).unwrap();
                sim.key_down(Code::Enter).unwrap();
                sim.key_up(Code::Enter).unwrap();
                if selected {
                    sim.key_up(modifier).unwrap();
                }
            });
            for _ in 0..1000 {
                app.process_runtime_work();
                if LocalProjects::new(&state).list().unwrap().len() == 1 {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let list = LocalProjects::new(state).list().unwrap();
            assert_eq!(list.len(), 1, "{list:?}");
            assert_eq!(list[0].root, expected);
            assert_eq!(fs::read_dir(expected.parent().unwrap()).unwrap().count(), 1);
        }
    }

    #[test]
    fn sidebar_search_filters_persisted_titles_and_wraps_keyboard_selection() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let project = tmp.0.join("Project");
        fs::create_dir(&project).unwrap();
        let project = LocalProjects::new(&state).open(&project).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        let store = ThreadStore::new(&state);
        let workspace = Workspace::Local(project.root);
        for title in ["Logger alpha", "Logger beta", "Other"] {
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: workspace.clone(),
                    prompt: title.into(),
                    reply: format!("{title} reply"),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let first = store
            .history(&workspace)
            .unwrap()
            .into_iter()
            .find(|thread| thread.title.starts_with("Logger"))
            .unwrap()
            .title;
        let expected = format!("{first} reply");
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            sim.focus("Search threads").unwrap();
            sim.type_text("absent").unwrap();
            for _ in 0..70 {
                if sim.click("No threads found").is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            sim.click("No threads found").unwrap();
            sim.focus("Search threads").unwrap();
            sim.press("Escape".parse().unwrap()).unwrap();
            sim.focus("Open thread: Other").unwrap();
            sim.focus("Search threads").unwrap();
            sim.type_text("LOGGER").unwrap();
            assert!(sim.focus("Open thread: Other").is_err());
            sim.press("ArrowDown".parse().unwrap()).unwrap();
            sim.press("ArrowDown".parse().unwrap()).unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click(expected).unwrap();
            sim.focus("Open thread: Other").unwrap();
        });
    }

    #[test]
    fn sidebar_lists_every_project_and_moves_threads_between_shelves() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let projects = LocalProjects::new(&state);
        let store = ThreadStore::new(&state);
        for name in ["Alpha", "Beta"] {
            fs::create_dir(tmp.0.join(name)).unwrap();
            let project = projects.open(&tmp.0.join(name)).unwrap();
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root),
                    prompt: format!("{name} work"),
                    reply: format!("{name} reply"),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        Profile::new(&state).complete_onboarding().unwrap();
        let open =
            || application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        fn open_menu(sim: &Simulation, row: &str) {
            sim.focus(row).unwrap();
            sim.press(Code::ContextMenu).unwrap();
        }
        fn menu(sim: &Simulation, row: &str, action: &str) {
            open_menu(sim, row);
            sim.click(action).unwrap();
        }
        let mut app = open();
        interact(&mut app, move |sim| {
            // Opening a row of another project switches to that project.
            sim.focus("New thread in Beta").unwrap();
            sim.click("Open thread: Alpha work").unwrap();
            sim.focus("New thread in Alpha").unwrap();
            sim.focus("Alpha reply").unwrap();

            sim.click("Go back").unwrap();
            sim.focus("New thread in Beta").unwrap();
            sim.click("Go forward").unwrap();
            sim.focus("Alpha reply").unwrap();
            let shortcut = |modifiers: &[Code], key: &str, code| {
                for &modifier in modifiers {
                    sim.key_down(modifier).unwrap();
                }
                sim.press_key(KeyboardKey::Character(key.into()), code)
                    .unwrap();
                for &modifier in modifiers.iter().rev() {
                    sim.key_up(modifier).unwrap();
                }
            };
            // The newest thread is first.
            shortcut(&[PRIMARY], "1", Code::Digit1);
            sim.focus("Beta reply").unwrap();
            shortcut(&[PRIMARY, Code::ShiftLeft], "}", Code::BracketRight);
            sim.focus("Alpha reply").unwrap();

            // The header buttons do what their shortcuts do.
            sim.click("Toggle right panel").unwrap();
            sim.focus("Maximize panel").unwrap();
            sim.click("Toggle right panel").unwrap();
            assert!(sim.focus("Maximize panel").is_err());

            menu(&sim, "Open thread: Alpha work", "Settle thread");
            assert!(sim.focus("Open thread: Alpha work").is_err());
            sim.click("Settled threads: 1").unwrap();
            menu(&sim, "Open thread: Alpha work", "Un-settle thread");
            sim.focus("Settled threads: 0").unwrap();

            open_menu(&sim, "Open thread: Beta work");
            sim.click("Snooze").unwrap();
            sim.click("Tomorrow").unwrap();
            assert!(sim.focus("Open thread: Beta work").is_err());
            sim.click("Snoozed threads: 1").unwrap();
            menu(&sim, "Open thread: Beta work", "Wake thread");
            assert!(sim.focus("Snoozed threads: 1").is_err());

            // A length can be typed. What cannot be one is said.
            open_menu(&sim, "Open thread: Beta work");
            sim.click("Snooze").unwrap();
            sim.click("Custom…").unwrap();
            sim.click("Duration").unwrap();
            sim.focus("Snooze length").unwrap();
            sim.press(Code::Delete).unwrap();
            sim.press(Code::Backspace).unwrap();
            sim.click("Snooze until then").unwrap();
            sim.focus("Snooze length").unwrap();
            sim.type_text("3").unwrap();
            sim.click("days").unwrap();
            sim.click("Snooze until then").unwrap();
            sim.focus("Snoozed threads: 1").unwrap();
            menu(&sim, "Open thread: Beta work", "Wake thread");

            menu(&sim, "Open thread: Beta work", "Pin thread");
            menu(&sim, "Open thread: Beta work", "Filter by Beta");
            assert!(sim.focus("Open thread: Alpha work").is_err());
            sim.click("Filter threads by project: Beta").unwrap();
            sim.click("Show All projects").unwrap();
            sim.focus("Open thread: Alpha work").unwrap();
        });
        drop(app);
        let kept = store.places().unwrap();
        assert_eq!(
            kept.values()
                .filter(|place| place.pinned_at.is_some())
                .count(),
            1
        );
        assert!(
            kept.values()
                .all(|place| { place.settled_at.is_none() && place.snoozed_until.is_none() })
        );
        let mut app = open();
        interact(&mut app, |sim| {
            open_menu(&sim, "Open thread: Beta work");
            sim.focus("Unpin thread").unwrap();
        });
    }

    #[test]
    fn settings_rename_and_remove_a_project_without_touching_its_folder() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let projects = LocalProjects::new(&state);
        let store = ThreadStore::new(&state);
        for name in ["Alpha", "Beta"] {
            fs::create_dir(tmp.0.join(name)).unwrap();
            let project = projects.open(&tmp.0.join(name)).unwrap();
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root),
                    prompt: format!("{name} work"),
                    reply: "Done".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        Profile::new(&state).complete_onboarding().unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Settings").unwrap();
            sim.click("Projects").unwrap();
            sim.click("Manage Beta").unwrap();
            sim.focus("Project name").unwrap();
            sim.key_down(PRIMARY).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(PRIMARY).unwrap();
            sim.type_text("Gamma").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.click("All projects").unwrap();
            sim.click("Manage Gamma").unwrap();
            sim.click("Remove project").unwrap();
            sim.click("Cancel").unwrap();
            sim.focus("Remove project").unwrap();
            sim.click("Remove project").unwrap();
            sim.click("Confirm").unwrap();
            assert!(sim.focus("Manage Gamma").is_err());
            sim.focus("Manage Alpha").unwrap();
            sim.press(Code::Escape).unwrap();
            // The project that is left is open, and only its thread is listed.
            sim.focus("New thread in Alpha").unwrap();
            assert!(sim.focus("Open thread: Beta work").is_err());
        });
        assert!(tmp.0.join("Beta").is_dir());
        assert_eq!(projects.list().unwrap().len(), 1);
    }

    #[test]
    fn sidebar_search_finds_body_only_in_the_active_workspace() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let project = tmp.0.join("Current");
        let other = tmp.0.join("Foreign");
        for path in [&project, &other] {
            fs::create_dir(path).unwrap();
        }
        let project = LocalProjects::new(&state).open(&project).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        let store = ThreadStore::new(&state);
        for (root, title, reply) in [
            (
                project.root.clone(),
                "Saved answer",
                "The graphite ledger shows a balance.",
            ),
            (
                project.root,
                "Graphite ledger outline",
                "Graphite ledger notes",
            ),
            (
                other.real_path().unwrap(),
                "Foreign thread",
                "Graphite ledger is private there.",
            ),
        ] {
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(root),
                    prompt: title.into(),
                    reply: reply.into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.focus("Search threads").unwrap();
            sim.type_text("graphite ledger").unwrap();
            sim.focus("Open thread: Graphite ledger outline").unwrap();
            for _ in 0..70 {
                if sim.focus("Open thread: Saved answer").is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            sim.focus("Open thread: Saved answer").unwrap();
            assert!(sim.focus("Open thread: Foreign thread").is_err());
            sim.focus("Search threads").unwrap();
            sim.press("ArrowDown".parse().unwrap()).unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("The graphite ledger shows a balance.").unwrap();
            sim.focus("Close thread find").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            assert!(sim.focus("Close thread find").is_err());
        });
    }

    #[test]
    fn sidebar_message_hit_reveals_and_marks_a_follow_up_below_the_viewport() {
        use butler::threads::Exchange;
        use incular::rendering::PaintCommand;

        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let project_path = tmp.0.join("Test project");
        fs::create_dir(&project_path).unwrap();
        let project = LocalProjects::new(&profile).open(&project_path).unwrap();
        let store = ThreadStore::new(&profile);
        let follow_ups = (0..40)
            .map(|index| Exchange {
                prompt: format!("Follow-up {index}"),
                reply: if index == 36 {
                    "The Café lantern is lit.".into()
                } else {
                    format!("Earlier or later reply {index}")
                },
            })
            .collect();
        for (title, follow_ups) in [
            ("Saved history", follow_ups),
            ("Unrelated history", Vec::new()),
        ] {
            let mut turn = Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root.clone()),
                prompt: title.into(),
                reply: "Initial reply".into(),
                follow_ups: Vec::new(),
                worktree: None,
            };
            store.save(&turn).unwrap();
            for exchange in follow_ups {
                turn = store.append(&turn, exchange).unwrap();
            }
        }
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.focus("Search threads").unwrap();
            sim.type_text("cafe lantern").unwrap();
            for _ in 0..70 {
                if sim.focus("Open thread: Saved history").is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            sim.click("Open thread: Saved history").unwrap();
            sim.focus("Close thread find").unwrap();
        });
        let window = app.active_window_ids()[0];
        let size = Size::new(1280.0, 800.0);
        let mut visible_marker = false;
        for _ in 0..5 {
            app.process_runtime_work();
            let (list, _) = app
                .run_window_frame_at(window, Constraints::tight(size), std::time::Instant::now())
                .unwrap()
                .unwrap();
            let mut transforms = vec![incular::core::Transform::IDENTITY];
            for command in incular::rendering::expand_pictures(list.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::GlyphRun { run, color }
                        if *color == Color::rgba(33, 24, 10, 255) =>
                    {
                        // The target occurrence's own glyphs, not its query label or a preceding reply.
                        if let Some(first) = run.glyphs.first() {
                            let origin = transforms
                                .last()
                                .unwrap()
                                .transform_point(run.origin + first.offset);
                            visible_marker |= origin.x > 255.0 && (40.0..800.0).contains(&origin.y);
                        }
                    }
                    _ => {}
                }
            }
        }
        assert!(
            visible_marker,
            "the measured transcript must display the marked follow-up"
        );
        interact(&mut app, |sim| {
            sim.click("Open thread: Unrelated history").unwrap();
            assert!(sim.focus("Close thread find").is_err());
        });
    }

    #[test]
    fn sidebar_f2_renames_another_thread_without_opening_it_and_ignores_search_rows() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project");
        fs::create_dir(&folder).unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        for (prompt, reply) in [
            ("Keep me open", "The active transcript remains here."),
            ("Change this title", "This is not the active transcript."),
        ] {
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: prompt.into(),
                    reply: reply.into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Open thread: Keep me open").unwrap();
            sim.focus("Open thread: Change this title").unwrap();
            sim.press_key(KeyboardKey::Named(NamedKey::F2), Code::F2)
                .unwrap();
            sim.focus("Thread title").unwrap();
            sim.type_text("Clean title").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Open thread: Clean title").unwrap();
            sim.press_key(KeyboardKey::Named(NamedKey::F2), Code::F2)
                .unwrap();
            sim.focus("Thread title").unwrap();
            sim.type_text("Saved on blur").unwrap();
            sim.focus("Search threads").unwrap();
            sim.focus("Open thread: Saved on blur").unwrap();
            sim.focus("Thread actions for Keep me open").unwrap();
            sim.type_into("Search threads", "saved on blur").unwrap();
            sim.focus("Open thread: Saved on blur").unwrap();
            sim.press_key(KeyboardKey::Named(NamedKey::F2), Code::F2)
                .unwrap();
            assert!(sim.focus("Thread title").is_err());
            sim.focus("The active transcript remains here.").unwrap();
        });
        let titles = store
            .history(&Workspace::Local(project.root))
            .unwrap()
            .into_iter()
            .map(|row| row.title)
            .collect::<Vec<_>>();
        assert!(titles.iter().any(|title| title == "Saved on blur"));
        assert!(titles.iter().any(|title| title == "Keep me open"));
    }

    #[test]
    fn saved_thread_rename_updates_search_and_survives_restart_without_editing_messages() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project");
        fs::create_dir(&folder).unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let original = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "Original saved question".into(),
            reply: "The saved response is unchanged.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&original).unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let replace = |value: &str| {
                sim.focus("Thread title").unwrap();
                sim.key_down(modifier).unwrap();
                sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                    .unwrap();
                sim.key_up(modifier).unwrap();
                sim.type_text(value).unwrap();
            };
            sim.click("Open thread: Original saved question").unwrap();
            sim.click("Thread actions for Original saved question")
                .unwrap();
            sim.click("Rename thread").unwrap();
            replace("Do not save");
            sim.press(Code::Escape).unwrap();
            sim.click("Thread actions for Original saved question")
                .unwrap();
            sim.click("Rename thread").unwrap();
            replace("   ");
            sim.press(Code::Enter).unwrap();
            sim.focus("Thread title cannot be empty").unwrap();
            sim.click("Thread actions for Original saved question")
                .unwrap();
            sim.click("Rename thread").unwrap();
            replace("  Café notes  ");
            sim.press(Code::Enter).unwrap();
            sim.focus("Thread actions for Café notes").unwrap();
            sim.focus("The saved response is unchanged.").unwrap();
            sim.type_into("Search threads", "cafe notes").unwrap();
            sim.focus("Open thread: Café notes").unwrap();
        });
        assert_eq!(store.load(original.id).unwrap().unwrap(), original);
        drop(app);
        let mut reopened =
            application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            sim.click("Open thread: Café notes").unwrap();
            sim.focus("Thread actions for Café notes").unwrap();
            sim.focus("Original saved question").unwrap();
        });
    }

    #[test]
    fn thread_find_edits_counts_steps_and_wraps_from_keyboard_or_buttons() {
        use butler::threads::Exchange;
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project");
        fs::create_dir(&folder).unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let turn = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "Needle first. needle twice.".into(),
            reply: "Café first.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&turn).unwrap();
        store
            .append(
                &turn,
                Exchange {
                    prompt: "Needle last.".into(),
                    reply: "cafe only".into(),
                },
            )
            .unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.click("Open thread: Needle first. needle twice.")
                .unwrap();
            // Native clicks and restored focus can land on the title bar,
            // outside the workspace shortcut scope.
            sim.focus("Toggle main sidebar").unwrap();
            assert!(sim.focus("Find in thread").is_err());
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.type_into("Find in thread", " needle ").unwrap();
            sim.focus("1/3").unwrap();
            sim.focus("Find in thread").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("3/3").unwrap();
            sim.click("Previous match").unwrap();
            sim.focus("2/3").unwrap();
            sim.click("Next match").unwrap();
            sim.click("Next match").unwrap();
            sim.focus("1/3").unwrap();
            sim.focus("Find in thread").unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.focus("3/3").unwrap();
            sim.focus("Find in thread").unwrap();
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.type_text("absent").unwrap();
            sim.focus("0/0").unwrap();
            sim.focus("Find in thread").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Find in thread").is_err());
            sim.click("Thread actions for Needle first. needle twice.")
                .unwrap();
            sim.click("Find in thread").unwrap();
            sim.focus("Close thread find").unwrap();
            sim.type_into("Find in thread", "Café").unwrap();
            sim.focus("1/1").unwrap();
            sim.focus("Find in thread").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Close thread find").is_err());
            sim.click("Thread actions for Needle first. needle twice.")
                .unwrap();
            sim.click("Find in thread").unwrap();
            sim.focus("Close thread find").unwrap();
        });
        // Inspect actual painted bounds, not the width requested of the lane.
        // The saved user bubble must never sit behind the Find bar.
        use incular::core::Transform;
        use incular::rendering::{Brush, PaintCommand};
        let window = app.active_window_ids()[0];
        for width in [1280.0, 920.0] {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(width, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut bubble = None;
            let mut bar = None;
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
                    } => {
                        let top_left = transforms
                            .last()
                            .unwrap()
                            .transform_point(rrect.rect.origin);
                        if *color == Color::rgba(235, 235, 237, 255) && bubble.is_none() {
                            bubble = Some((top_left, rrect.rect.size));
                        }
                        if *color == Color::rgba(255, 255, 255, 213) {
                            bar = Some((top_left, rrect.rect.size));
                        }
                    }
                    _ => {}
                }
            }
            let (message, message_size) = bubble.expect("saved user bubble painted");
            let (find, find_size) = bar.expect("Find bar painted");
            if width == 1280.0 {
                assert!((message.x + message_size.width - 956.0).abs() < 1.0);
                assert!(message.x + message_size.width <= find.x);
            } else {
                assert!(message.y >= find.y + find_size.height);
            }
        }
    }

    #[test]
    fn saved_assistant_find_follows_visible_paragraphs_without_modifying_the_reply() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let folder = tmp.0.join("Paragraph project");
        fs::create_dir(&folder).unwrap();
        let project = LocalProjects::new(&state).open(&folder).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        let turn = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "Paragraph fixture".into(),
            reply: "First soft\ncontinuation.\n\nSecond paragraph.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        let store = ThreadStore::new(&state);
        store.save(&turn).unwrap();
        let mut app =
            application(Some(state), Some(tmp.0.clone()), "Local fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Open thread: Paragraph fixture").unwrap();
            for (query, count) in [
                ("soft continuation", "1/1"),
                ("continuation. Second", "0/0"),
                ("Second paragraph", "1/1"),
            ] {
                sim.click("Thread actions for Paragraph fixture").unwrap();
                sim.click("Find in thread").unwrap();
                sim.type_into("Find in thread", query).unwrap();
                sim.focus(count).unwrap();
                sim.click("Close thread find").unwrap();
            }
        });
        assert_eq!(store.load(turn.id).unwrap(), Some(turn));
        assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
    }

    #[test]
    fn new_thread_chooser_filters_projects_and_only_switches_when_chosen() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let first = tmp.0.join("Project Alpha");
        let second = tmp.0.join("Project Beta");
        let missing = tmp.0.join("Project Removed");
        for path in [&first, &second, &missing] {
            fs::create_dir(path).unwrap();
        }
        Profile::new(&state).complete_onboarding().unwrap();
        let store = LocalProjects::new(&state);
        store.open(&missing).unwrap();
        let alpha = store.open(&first).unwrap();
        let beta = store.open(&second).unwrap();
        let history = ThreadStore::new(&state);
        for (project, subject) in [(alpha, "Alpha memory"), (beta, "Beta memory")] {
            history
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root),
                    prompt: subject.into(),
                    reply: format!("{subject} reply"),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        fs::remove_dir(&missing).unwrap();
        let before = store.clone();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            sim.click("Open thread: Beta memory").unwrap();
            sim.focus("New thread in Project Beta").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Open provider settings").unwrap();
            assert_eq!(before.list().unwrap()[0].title(), "Project Beta");
            sim.click("Open thread: Beta memory").unwrap();
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("N".into()), Code::KeyN)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open provider settings").unwrap();
            assert_eq!(before.list().unwrap()[0].title(), "Project Beta");

            sim.click("Open thread: Beta memory").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("n".into()), Code::KeyN)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("ALPHA").unwrap(); // The new chooser focuses its editor.
            sim.focus("New thread in Project Alpha").unwrap();
            assert!(sim.focus("New thread in Project Removed").is_err());
            assert_eq!(before.list().unwrap()[0].title(), "Project Beta");
            sim.focus("New thread in...").unwrap();
            sim.press("Escape".parse().unwrap()).unwrap();
            assert_eq!(before.list().unwrap()[0].title(), "Project Beta");
            sim.click("Beta memory reply").unwrap();
            sim.click("New thread").unwrap();
            sim.focus("New thread in...").unwrap();
            sim.type_text("alpha").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Open provider settings").unwrap();
            sim.focus("New thread in Project Alpha").unwrap();
            // Every project's threads stay listed.
            sim.focus("Open thread: Alpha memory").unwrap();
            sim.focus("Open thread: Beta memory").unwrap();
        });
        assert_eq!(
            store
                .list()
                .unwrap()
                .iter()
                .map(LocalProject::title)
                .collect::<Vec<_>>(),
            ["Project Alpha", "Project Beta", "Project Removed"]
        );
    }

    #[test]
    fn active_project_uses_local_icon_in_sidebar_and_breadcrumb_then_clears_it() {
        use incular::rendering::PaintCommand;
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let with = tmp.0.join("With icon");
        let without = tmp.0.join("Without icon");
        fs::create_dir(&with).unwrap();
        fs::create_dir(&without).unwrap();
        let mut source = Vec::new();
        let pixel = [21, 88, 177, 255];
        {
            let mut encoder = png::Encoder::new(&mut source, 4, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&pixel.repeat(8))
                .unwrap();
        }
        fs::write(with.join("favicon.png"), &source).unwrap();
        let store = LocalProjects::new(&profile);
        store.open(&without).unwrap();
        let project = store.open(&with).unwrap();
        ThreadStore::new(&profile)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Listed thread".into(),
                reply: "A saved reply.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let window = app.active_window_ids()[0];
        let frame = |app: &mut Application| {
            app.process_runtime_work();
            let (list, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![incular::core::Transform::IDENTITY];
            let mut draws = Vec::new();
            for command in incular::rendering::expand_pictures(list.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::Image {
                        image, destination, ..
                    } if image.decoded().pixels().as_ref() == pixel.repeat(8).as_slice() => {
                        draws.push((
                            destination.size,
                            transforms
                                .last()
                                .unwrap()
                                .transform_point(destination.origin),
                        ));
                    }
                    _ => {}
                }
            }
            draws
        };
        let mut draws = Vec::new();
        for _ in 0..80 {
            draws = frame(&mut app);
            if draws.len() == 2 {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            draws.iter().any(|(size, _)| *size == Size::new(16.0, 8.0)),
            "sidebar preserves 2:1 icon: {draws:?}"
        );
        assert!(
            draws
                .iter()
                .any(|(size, origin)| *size == Size::new(14.0, 7.0)
                    && (270.0..310.0).contains(&origin.x)),
            "breadcrumb uses a 2:1 icon near the leading edge: {draws:?}"
        );
        interact(&mut app, |sim| {
            sim.click("New thread").unwrap();
            sim.type_into("New thread in...", "Without icon").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("New thread in Without icon").unwrap();
        });
        assert_eq!(
            frame(&mut app)
                .into_iter()
                .map(|(size, _)| size)
                .collect::<Vec<_>>(),
            [Size::new(16.0, 8.0)],
            "only the thread's own row still shows its project's icon"
        );
        assert_eq!(fs::read(with.join("favicon.png")).unwrap(), source);
        assert_eq!(fs::read_dir(without).unwrap().count(), 0);
    }

    #[test]
    fn saved_composer_keeps_unsent_text_in_its_own_thread_across_restart() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project");
        fs::create_dir(&folder).unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let make = |title: &str| Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root.clone()),
            prompt: title.into(),
            reply: "A saved reply.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        let first = make("First thread");
        let second = make("Second thread");
        store.save(&first).unwrap();
        store.save(&second).unwrap();
        let mut app = application(
            Some(profile.clone()),
            Some(tmp.0.clone()),
            "Local fixture".into(),
        )
        .unwrap();

        let read_editor = |app: &mut Application, label: &'static str| {
            let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
            let output = observed.clone();
            app.dispatch(move |runtime| {
                let semantics = runtime.tree().semantics();
                let mut pending = semantics.roots().to_vec();
                while let Some(id) = pending.pop() {
                    let Some(node) = semantics.node(id) else {
                        continue;
                    };
                    if node.label.as_deref() == Some(label) {
                        *output.lock().unwrap() = Some(node.value.clone().unwrap_or_default());
                        return;
                    }
                    pending.extend(node.children.iter().copied());
                }
            });
            app.process_runtime_work();
            observed.lock().unwrap().take().expect("saved editor")
        };
        interact(&mut app, |sim| {
            sim.click("Open thread: First thread").unwrap();
            sim.type_into("Message First thread", "Unsent first")
                .unwrap();
            sim.press(Code::Enter).unwrap();
            sim.type_text("second line").unwrap();
            sim.click("Open thread: Second thread").unwrap();
            sim.focus("Message Second thread").unwrap();
        });
        assert_eq!(read_editor(&mut app, "Message Second thread"), "");
        interact(&mut app, |sim| {
            sim.type_into("Message Second thread", "Separate draft")
                .unwrap();
            sim.click("Open thread: First thread").unwrap();
            sim.focus("Message First thread").unwrap();
        });
        assert_eq!(
            read_editor(&mut app, "Message First thread"),
            "Unsent first\nsecond line"
        );
        drop(app); // clean shutdown flushes the latest edits without waiting for debounce
        let mut reopened = application(
            Some(profile.clone()),
            Some(tmp.0.clone()),
            "Local fixture".into(),
        )
        .unwrap();
        interact(&mut reopened, |sim| {
            sim.click("Open thread: First thread").unwrap();
            sim.focus("Message First thread").unwrap();
        });
        assert_eq!(
            read_editor(&mut reopened, "Message First thread"),
            "Unsent first\nsecond line"
        );
        interact(&mut reopened, |sim| {
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.press(Code::Backspace).unwrap();
            sim.click("Open thread: Second thread").unwrap();
            sim.focus("Message Second thread").unwrap();
        });
        assert_eq!(
            read_editor(&mut reopened, "Message Second thread"),
            "Separate draft"
        );
        drop(reopened);
        let mut reopened =
            application(Some(profile), Some(tmp.0.clone()), "Local fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            sim.click("Open thread: First thread").unwrap();
            sim.focus("Message First thread").unwrap();
        });
        assert_eq!(read_editor(&mut reopened, "Message First thread"), "");
        assert_eq!(store.load(first.id).unwrap(), Some(first));
        assert_eq!(store.load(second.id).unwrap(), Some(second));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[test]
    fn archive_context_hides_the_active_thread_and_settings_can_restore_it_after_relaunch() {
        use incular::{
            core::{
                InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata,
                SECONDARY_POINTER_BUTTON,
            },
            platform::PlatformEvent,
        };
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let folder = tmp.0.join("Archive fixture project");
        fs::create_dir(&folder).unwrap();
        let project = LocalProjects::new(&state).open(&folder).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        let store = ThreadStore::new(&state);
        let first = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "An archive candidate".into(),
            reply: "This transcript stays intact.".into(),
            follow_ups: vec![],
            worktree: None,
        };
        let other = Conversation {
            id: uuid::Uuid::new_v4(),
            prompt: "The other thread".into(),
            ..first.clone()
        };
        store.save(&first).unwrap();
        store.save(&other).unwrap();
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Open thread: An archive candidate").unwrap();
            sim.focus("Thread actions for An archive candidate")
                .unwrap();
        });
        let window = app.primary_window();
        let frames = |app: &mut Application| {
            for _ in 0..3 {
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            }
        };
        frames(&mut app);
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            while let Some(id) = ids.pop() {
                if let Some(node) = tree.node(id) {
                    if node.label.as_deref() == Some("Open thread: An archive candidate") {
                        let rect = node.bounds;
                        send.send(Offset::new(
                            rect.origin.x + 65.0,
                            rect.origin.y + rect.size.height / 2.0,
                        ))
                        .unwrap();
                        break;
                    }
                    ids.extend(node.children.iter().copied());
                }
            }
        });
        app.process_runtime_work();
        let position = receive.try_recv().unwrap();
        let right_click = |app: &mut Application| {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::PointerWithMetadata {
                        pointer: 0,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        buttons: if phase == PointerPhase::Down {
                            SECONDARY_POINTER_BUTTON
                        } else {
                            0
                        },
                        button: Some(SECONDARY_POINTER_BUTTON),
                        sample: PointerSampleMetadata::default(),
                        phase,
                        position,
                    }),
                ));
            }
            frames(app);
        };
        right_click(&mut app);
        interact(&mut app, |sim| {
            sim.focus("Archive").unwrap();
            sim.press(Code::Escape).unwrap();
        });
        assert_eq!(store.load_active(first.id).unwrap(), Some(first.clone()));
        right_click(&mut app);
        interact(&mut app, |sim| {
            sim.click("Archive").unwrap();
            assert!(sim.focus("Open thread: An archive candidate").is_err());
            sim.focus("Open thread: The other thread").unwrap();
            assert!(
                sim.focus("Thread actions for An archive candidate")
                    .is_err()
            );
        });
        interact(&mut app, |sim| {
            sim.click("Undo archive").unwrap();
            sim.focus("Open thread: An archive candidate").unwrap();
            sim.focus("Thread actions for An archive candidate")
                .unwrap();
            assert!(sim.focus("Undo archive").is_err());
        });
        assert_eq!(store.load_active(first.id).unwrap(), Some(first.clone()));
        right_click(&mut app);
        interact(&mut app, |sim| {
            sim.click("Archive").unwrap();
            assert!(sim.focus("Open thread: An archive candidate").is_err());
        });
        interact(&mut app, |sim| {
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("z".into()), Code::KeyZ)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.focus("Open thread: An archive candidate").unwrap();
            sim.focus("Thread actions for An archive candidate")
                .unwrap();
        });
        assert_eq!(store.load_active(first.id).unwrap(), Some(first.clone()));
        right_click(&mut app);
        interact(&mut app, |sim| {
            sim.click("Archive").unwrap();
            assert!(sim.focus("Open thread: An archive candidate").is_err());
        });
        interact(&mut app, |sim| {
            sim.press(Code::F9).unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("z".into()), Code::KeyZ)
                .unwrap();
            sim.key_up(modifier).unwrap();
            assert!(sim.focus("Open thread: An archive candidate").is_err());
            sim.focus("Undo archive").unwrap();
        });
        assert_eq!(store.load_active(first.id).unwrap(), None);
        assert_eq!(store.load(first.id).unwrap(), Some(first.clone()));
        drop(app);

        let mut reopened = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            assert!(sim.focus("Open thread: An archive candidate").is_err());
            sim.click("Open provider settings").unwrap();
            sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
            sim.scroll(Offset::new(0.0, 320.0)).unwrap();
            sim.focus("Archive").unwrap();
            sim.press(Code::Enter).unwrap();
            assert!(
                (0..120).any(|_| {
                    if sim.focus("Unarchive An archive candidate").is_ok() {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(5));
                        false
                    }
                }),
                "the asynchronous archive snapshot did not deliver the archived record"
            );
            sim.click("Unarchive An archive candidate").unwrap();
            assert!(sim.focus("Unarchive An archive candidate").is_err());
            sim.click("Back to workspace").unwrap();
            assert!(
                (0..400).any(|_| {
                    let back = sim.click("Open thread: An archive candidate").is_ok();
                    if !back {
                        thread::sleep(Duration::from_millis(5));
                    }
                    back
                }),
                "the restored thread did not come back to the list"
            );
            sim.focus("Thread actions for An archive candidate")
                .unwrap();
        });
        assert_eq!(store.load_active(first.id).unwrap(), Some(first.clone()));
        assert_eq!(store.load_active(other.id).unwrap(), Some(other));
        assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
    }

    #[test]
    fn saved_local_context_menu_only_copies_on_explicit_action() {
        use incular::{
            core::{
                InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata,
                SECONDARY_POINTER_BUTTON,
            },
            platform::{PhysicalSize, PlatformEvent, WindowMetrics},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project • in use");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("untouched.txt"), b"keep me").unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let thread = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root.clone()),
            prompt: "A needle".into(),
            reply: "The second needle".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&thread).unwrap();
        let mut app =
            application(Some(profile), Some(tmp.0.clone()), "Local fixture".into()).unwrap();
        let window = app.active_window_ids()[0];
        let clipboard = |app: &mut Application| {
            use incular::platform::{TransferFormat, TransferReadRequest};
            let (sender, receiver) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let transfer = runtime
                    .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                    .unwrap();
                sender
                    .send(transfer.plain_text_value().unwrap().unwrap().to_string())
                    .unwrap();
            });
            app.process_runtime_work();
            receiver.try_recv().unwrap()
        };
        app.dispatch(|runtime| runtime.set_clipboard_text("existing clipboard"));
        assert_eq!(clipboard(&mut app), "existing clipboard");
        let frames = |app: &mut Application, width: f32| {
            for _ in 0..3 {
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(width, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            }
        };
        let secondary_click = |app: &mut Application, position, width| {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::PointerWithMetadata {
                        pointer: 0,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        buttons: if phase == PointerPhase::Down {
                            SECONDARY_POINTER_BUTTON
                        } else {
                            0
                        },
                        button: Some(SECONDARY_POINTER_BUTTON),
                        sample: PointerSampleMetadata::default(),
                        phase,
                        position,
                    }),
                ));
            }
            frames(app, width);
        };
        interact(&mut app, |sim| sim.click("Open thread: A needle").unwrap());
        frames(&mut app, 1280.0);
        interact(&mut app, |sim| {
            sim.click_at(Offset::new(1060.0, 75.0)).unwrap()
        });
        assert_eq!(clipboard(&mut app), "existing clipboard");
        secondary_click(&mut app, Offset::new(1060.0, 75.0), 1280.0);
        let transient_roles = |app: &Application| {
            app.transient_surfaces(window)
                .into_iter()
                .map(|s| s.role)
                .collect::<Vec<_>>()
        };
        assert!(transient_roles(&app).contains(&TransientRole::Menu));
        interact(&mut app, |sim| sim.press(Code::Escape).unwrap());
        frames(&mut app, 1280.0);
        assert!(!transient_roles(&app).contains(&TransientRole::Menu));
        assert_eq!(clipboard(&mut app), "existing clipboard");
        secondary_click(&mut app, Offset::new(1060.0, 75.0), 1280.0);
        interact(&mut app, |sim| {
            sim.click_at(Offset::new(401.0, 320.0)).unwrap()
        });
        frames(&mut app, 1280.0);
        assert!(!transient_roles(&app).contains(&TransientRole::Menu));
        assert_eq!(clipboard(&mut app), "existing clipboard");
        secondary_click(&mut app, Offset::new(1060.0, 75.0), 1280.0);
        assert_eq!(clipboard(&mut app), "existing clipboard");
        interact(&mut app, |sim| sim.click("Copy full path").unwrap());
        assert_eq!(clipboard(&mut app), project.root.to_str().unwrap());

        app.dispatch(|runtime| runtime.set_clipboard_text("another clipboard"));
        app.handle_window_event(WindowEvent::platform(
            window,
            PlatformEvent::Metrics(WindowMetrics::new(PhysicalSize::new(1000, 800), 1.0)),
        ));
        frames(&mut app, 1000.0);
        interact(&mut app, |sim| {
            sim.click("Thread actions for A needle").unwrap();
            sim.click("Find in thread").unwrap();
            sim.click(thread_details::TOGGLE).unwrap();
            sim.click("Find in thread").unwrap();
            sim.type_text("needle").unwrap();
            sim.focus("1/2").unwrap();
        });
        frames(&mut app, 1000.0);
        secondary_click(&mut app, Offset::new(780.0, 120.0), 1000.0);
        assert_eq!(transient_roles(&app), vec![TransientRole::Popover]);
        assert_eq!(clipboard(&mut app), "another clipboard");
        interact(&mut app, |sim| {
            sim.focus("1/2").unwrap();
            sim.press(Code::Escape).unwrap();
        });
        frames(&mut app, 1000.0);
        assert!(transient_roles(&app).is_empty());
        interact(&mut app, |sim| sim.focus("1/2").unwrap());
        assert_eq!(fs::read(folder.join("untouched.txt")).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
        assert_eq!(store.load(thread.id).unwrap(), Some(thread));
    }

    // Accessibility bounds clip against the viewport independently of the
    // retained text transform. Scroll regression checks use the paint origin.
    fn painted_text_runs(display: &incular::rendering::DisplayList) -> Vec<(Offset, Vec<u16>)> {
        use incular::{core::Transform, rendering::PaintCommand};
        let mut transforms = vec![Transform::IDENTITY];
        let mut positions = Vec::new();
        for command in incular::rendering::expand_pictures(display.commands()) {
            match command {
                PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                }
                PaintCommand::PopTransform => {
                    transforms.pop();
                }
                PaintCommand::GlyphRun { run, .. } => {
                    positions.push((
                        transforms.last().unwrap().transform_point(run.origin),
                        run.glyphs.iter().map(|glyph| glyph.id).collect(),
                    ));
                }
                _ => {}
            }
        }
        positions
    }

    #[test]
    fn unwrapped_split_review_scrolls_each_code_lane_without_moving_either_gutter() {
        let old = format!("LEFT_MARKER {}", "a".repeat(140));
        let new = format!("RIGHT_MARKER {}", "b".repeat(140));
        let diff = format!(
            "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-{old}\n+{new}\n"
        );
        let mut app = Application::new(move |_| {
            let look = diff_panel_view::Look {
                style: butler_diffs::Style::Split,
                wrap: false,
            };
            Directionality::new(
                TextDirection::Ltr,
                Align::new(
                    Alignment::TOP_LEFT,
                    SizedBox::new()
                        .width(520.0)
                        .height(60.0)
                        .child(diff_panel_view::whole_patch(
                            diff.as_bytes(),
                            look,
                            520.0,
                            diff_panel_view::FileFind::new(),
                        )),
                ),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        let measure = |app: &mut Application| {
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(520.0, 180.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let runs = painted_text_runs(&display);
            let lanes: Vec<_> = runs
                .iter()
                .filter(|(_, glyphs)| glyphs.len() > 100)
                .map(|(origin, _)| origin.x)
                .collect();
            // A digit with the spaces that put it to the right.
            let gutters: Vec<_> = runs
                .iter()
                .filter(|(_, glyphs)| glyphs.len() == 3)
                .map(|(origin, _)| origin.x)
                .collect();
            assert_eq!(lanes.len(), 2, "exactly two long fixture code lines");
            assert_eq!(gutters.len(), 2, "exactly two single-digit fixture gutters");
            (lanes, gutters)
        };
        let (before, gutters) = measure(&mut app);
        let (old_start, new_start) = (before[0], before[1]);
        assert!(old_start < 100.0 && new_start > 260.0);
        interact(&mut app, |sim| {
            sim.move_mouse_to(Offset::new(125.0, 10.0)).unwrap();
            sim.scroll(Offset::new(120.0, 0.0)).unwrap();
        });
        let (after, same_gutters) = measure(&mut app);
        let (old_after, new_after) = (after[0], after[1]);
        assert!(old_after + 50.0 < old_start, "{before:?} -> {after:?}");
        assert!((new_after - new_start).abs() <= 1.0);
        assert_eq!(same_gutters, gutters);
    }

    #[test]
    fn diff_rename_header_keeps_both_labels_and_copies_only_the_new_relative_path() {
        use butler::diff_metadata::{ChangeType, DiffFileStat};
        use incular::platform::{TransferFormat, TransferReadRequest};
        let writer = thread_details::ClipboardWriter::default();
        let controls = diff_panel_view::PathCopy::new(writer.clone());
        let open = Rc::new(Cell::new(0));
        let toggled = Rc::new(Cell::new(0));
        let observed_open = open.clone();
        let observed_toggle = toggled.clone();
        let mut app = Application::new(move |cx| {
            controls.observe(cx);
            let open = observed_open.clone();
            let toggled = observed_toggle.clone();
            Directionality::new(
                TextDirection::Ltr,
                diff_panel_view::file_header(
                    &DiffFileStat {
                        path: b"src/new name.rs",
                        previous_path: Some(b"src/old name.rs"),
                        change: Some(ChangeType::RenamePure),
                        additions: 0,
                        deletions: 0,
                        binary: false,
                    },
                    false,
                    move || toggled.set(toggled.get() + 1),
                    move || open.set(open.get() + 1),
                    Some(&controls),
                ),
            )
            .into()
        })
        .unwrap();
        app.dispatch(move |runtime| {
            writer.bind(runtime.dispatcher());
            runtime.set_clipboard_text("previous clipboard");
        });
        app.process_runtime_work();
        interact(&mut app, |sim| {
            sim.focus("Open src/new name.rs").unwrap();
            sim.click("Copy file path").unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            let mut old = false;
            let mut collapsed = false;
            while let Some(id) = ids.pop() {
                if let Some(node) = tree.node(id) {
                    let label = node.label.as_deref().or(node.value.as_deref());
                    old |= label == Some("src/old name.rs");
                    collapsed |= label == Some("Expand src/new name.rs")
                        && node.state.expanded == Some(false);
                    ids.extend(node.children.iter().copied());
                }
            }
            let copied = runtime
                .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                .unwrap()
                .plain_text_value()
                .unwrap()
                .unwrap()
                .to_string();
            send.send((old, collapsed, copied)).unwrap();
        });
        app.process_runtime_work();
        assert_eq!(
            receive.try_recv().unwrap(),
            (true, true, "src/new name.rs".to_string())
        );
        assert_eq!(open.get(), 0);
        assert_eq!(toggled.get(), 0);
    }

    #[test]
    fn pinned_diff_shortcut_and_custom_rebind_toggle_the_active_local_review() {
        for customized in [false, true] {
            let tmp = Fixture::new();
            let state = tmp.0.join("profile");
            let folder = tmp.0.join("Review Shortcut Fixture");
            fs::create_dir_all(folder.join(".git")).unwrap();
            fs::write(folder.join(".git/HEAD"), b"ref: refs/heads/fixture\n").unwrap();
            let project = LocalProjects::new(&state).open(&folder).unwrap();
            let profile = Profile::new(&state);
            profile.complete_onboarding().unwrap();
            if customized {
                fs::write(
                    profile.keybinding_config_path(),
                    br#"[{"command":"diff.toggle","key":"mod+f8","when":"isDesktop"}]"#,
                )
                .unwrap();
            }
            ThreadStore::new(&state)
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root),
                    prompt: "Review shortcut fixture".into(),
                    reply: "Local only".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
            let mut app = application_with_services(
                Some(state),
                Some(tmp.0.clone()),
                "Offline fixture".into(),
                clone_runner::clone_https,
                branch_lookup::Lookup::with_probe(|_| None),
                Some(diff_panel::ReviewServices::default()),
            )
            .unwrap();
            interact(&mut app, move |sim| {
                let modifier = if cfg!(target_os = "macos") {
                    Code::MetaLeft
                } else {
                    Code::ControlLeft
                };
                let chord = |key, code| {
                    sim.key_down(modifier).unwrap();
                    sim.press_key(key, code).unwrap();
                    sim.key_up(modifier).unwrap();
                };
                let trigger = || {
                    if customized {
                        chord(KeyboardKey::Named(NamedKey::F8), Code::F8);
                    } else {
                        chord(KeyboardKey::Character("d".into()), Code::KeyD);
                    }
                };
                // A thread that has not started has its own diff panel.
                trigger();
                sim.focus("Close diff").unwrap();
                trigger();
                assert!(sim.focus("Close diff").is_err());
                sim.click("Open thread: Review shortcut fixture").unwrap();
                if customized {
                    chord(KeyboardKey::Character("d".into()), Code::KeyD);
                    assert!(
                        sim.focus("Close diff").is_err(),
                        "custom replaces the factory chord"
                    );
                }
                trigger();
                assert!((0..100).any(|_| {
                    if sim.focus("Close diff").is_ok() {
                        true
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(8));
                        false
                    }
                }));
                trigger();
                assert!(sim.focus("Close diff").is_err());
                sim.click("Settings").unwrap();
                trigger();
                sim.focus("Back to workspace").unwrap();
                assert!(sim.focus("Close diff").is_err());
            });
        }
    }

    #[test]
    fn saved_git_thread_can_open_and_close_its_committed_review_surface() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let folder = tmp.0.join("Review Fixture");
        fs::create_dir_all(folder.join(".git")).unwrap();
        fs::write(folder.join(".git/HEAD"), b"ref: refs/heads/review\n").unwrap();
        let project = LocalProjects::new(&state).open(&folder).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Committed review fixture".into(),
                reply: "Local only".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application_with_services(
            Some(state.clone()),
            Some(tmp.0.clone()),
            "Offline fixture".into(),
            clone_runner::clone_https,
            branch_lookup::Lookup::with_probe(|root| {
                root.ends_with("Review Fixture").then(|| "review".into())
            }),
            Some(diff_panel::ReviewServices {
                history: std::sync::Arc::new(|_, _| {
                    Some(butler::workspace_branch::ReviewCommitList {
                        commits: vec![butler::workspace_branch::ReviewCommit {
                            sha: "1".repeat(40),
                            subject: "Amber scope fixture".into(),
                            committed_at: "2026-11-29T06:06:00+00:00".into(),
                            committed_unix_seconds: 1795932360,
                        }],
                        truncated: false,
                    })
                }),
                comparison_refs: std::sync::Arc::new(|_| {
                    use butler::workspace_branch::{ComparisonRef, ComparisonRefs};
                    Some(ComparisonRefs {
                        head: "review".into(),
                        automatic: Some("main".into()),
                        local: vec![
                            ComparisonRef {
                                name: "main".into(),
                                full: "refs/heads/main".into(),
                                remote: None,
                            },
                            ComparisonRef {
                                name: "stable".into(),
                                full: "refs/heads/stable".into(),
                                remote: None,
                            },
                        ],
                        remote: vec![ComparisonRef {
                            name: "origin/stable".into(),
                            full: "refs/remotes/origin/stable".into(),
                            remote: Some("origin".into()),
                        }],
                    })
                }),
                ..Default::default()
            }),
        )
        .unwrap();
        interact(&mut app, |sim| {
            sim.click("Open thread: Committed review fixture").unwrap();
            let ready = (0..100).any(|_| {
                if sim.focus("Changes").is_ok() {
                    true
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    false
                }
            });
            assert!(ready);
            sim.click("Changes").unwrap();
            sim.focus("Close diff").unwrap();
        });
        let window = app.primary_window();
        let (display, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        use incular::rendering::PaintCommand;
        let mut engine = incular::text::TextEngine::new();
        let expected = engine
            .layout(
                "Changes",
                &crate::typography::interface()
                    .font_size(12.0)
                    .font_weight(FontWeight::W500)
                    .line_height_absolute(16.0),
                None,
                TextAlign::Start,
            )
            .lines[0]
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
            .collect::<Vec<_>>();
        let mut anchors = vec![Offset::ZERO];
        let mut complete = false;
        let mut observed = Vec::new();
        for command in incular::rendering::expand_pictures(display.commands()) {
            match command {
                PaintCommand::PushTransform { transform } => {
                    anchors.push(*anchors.last().unwrap() + transform.transform_point(Offset::ZERO))
                }
                PaintCommand::PopTransform => {
                    anchors.pop();
                }
                PaintCommand::GlyphRun { run, .. } if run.font_size == 12.0 => {
                    let p = run.origin + *anchors.last().unwrap();
                    if (745.0..830.0).contains(&p.x) && (40.0..69.0).contains(&p.y) {
                        let glyphs: Vec<_> = run.glyphs.iter().map(|glyph| glyph.id).collect();
                        complete |= glyphs == expected;
                        observed.push((p, glyphs));
                    }
                }
                _ => {}
            }
        }
        assert!(
            complete,
            "scope paints the full title (expected {expected:?}, observed {observed:?})"
        );
        let (send, recv) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut todo = tree.roots().to_vec();
            let mut centers = [None, None];
            while let Some(id) = todo.pop() {
                if let Some(node) = tree.node(id) {
                    let slot = match node.label.as_deref() {
                        Some("Close diff") => Some(0),
                        Some("Diff scope: Changes") => Some(1),
                        _ => None,
                    };
                    if let Some(slot) = slot {
                        centers[slot] = Some(node.bounds.origin.y + node.bounds.size.height * 0.5);
                    }
                    todo.extend(node.children.iter().copied());
                }
            }
            send.send(centers).unwrap();
        });
        app.process_runtime_work();
        let [Some(tab), Some(actions)] = recv.try_recv().unwrap() else {
            panic!("native diff controls missing");
        };
        assert!(
            (tab - 20.0).abs() < 1.0 && (actions - 54.0).abs() < 1.0,
            "{tab}, {actions}"
        );
        interact(&mut app, |sim| {
            assert!((0..100).any(|_| {
                if sim
                    .focus("Change comparison target. Currently main")
                    .is_ok()
                {
                    true
                } else {
                    thread::sleep(Duration::from_millis(6));
                    false
                }
            }));
            sim.click("Change comparison target. Currently main")
                .unwrap();
            sim.type_into("Search refs...", "STAB").unwrap();
            assert!(sim.focus("Compare with main").is_err());
            sim.press(Code::Enter).unwrap();
            sim.focus("Change comparison target. Currently stable")
                .unwrap();
            sim.click("Change comparison target. Currently stable")
                .unwrap();
            sim.click("Use remote version of stable").unwrap();
            sim.focus("Compare with stable").unwrap();
            sim.press(Code::Escape).unwrap();
            sim.focus("Change comparison target. Currently origin/stable")
                .unwrap();
            assert!(sim.focus("Commits").is_err());
            sim.click_at(Offset::new(785.0, 53.0)).unwrap();
            sim.move_mouse_to(Offset::new(786.0, 203.0)).unwrap();
            assert!(
                (0..90).any(|_| {
                    if sim.focus("Amber scope fixture 1111111").is_ok() {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(6));
                        false
                    }
                }),
                "real pointer hover must open the Commits submenu"
            );
            sim.move_mouse_to(Offset::new(783.0, 116.0)).unwrap();
            assert!(sim.focus("Amber scope fixture 1111111").is_err());
            sim.click_at(Offset::new(785.0, 117.0)).unwrap();
            sim.focus("Refresh diff").unwrap();
            sim.click("Split diff view").unwrap();
            sim.click("Diff scope: Uncommitted").unwrap();
            sim.focus("Commits").unwrap();
            sim.press(Code::ArrowRight).unwrap();
            let exact_commit = "Amber scope fixture 1111111";
            assert!(
                (0..100).any(|_| {
                    if sim.focus(exact_commit).is_ok() {
                        true
                    } else {
                        std::thread::sleep(Duration::from_millis(5));
                        false
                    }
                }),
                "exact verified-subject row never reached the commit submenu"
            );
            sim.click(exact_commit).unwrap();
            sim.focus("Diff scope: Commit").unwrap();
            assert!(sim.focus(exact_commit).is_err());
            sim.click("Diff scope: Commit").unwrap();
            sim.click("Uncommitted").unwrap();
            sim.click("Close diff").unwrap();
            assert!(sim.focus("Commits").is_err());
        });
        assert_eq!(
            fs::read(folder.join(".git/HEAD")).unwrap(),
            b"ref: refs/heads/review\n"
        );
        assert!(!folder.join(".git/index").exists());
        let thread = ThreadStore::new(&state)
            .history(&Workspace::Local(folder.real_path().unwrap()))
            .unwrap();
        assert_eq!(
            Profile::new(&state)
                .diff_selections()
                .unwrap()
                .selected(thread[0].id),
            butler::diff_selection::DiffSelection::Uncommitted
        );
        assert_eq!(
            Profile::new(&state)
                .diff_selections()
                .unwrap()
                .base_ref(thread[0].id),
            Some("refs/remotes/origin/stable")
        );
        assert_eq!(
            Profile::new(&state).settings().unwrap().diff_layout,
            butler::review_patch::DiffLayout::Split
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn commit_dialog_edit_selection_sends_one_explicit_disposable_intent() {
        use butler::{
            diff_metadata::ChangeType,
            git_commit_selection::Selection,
            review_index::WorktreeSummary,
            workspace_branch::{WorkingFileRow, WorkingReview},
        };
        let review = WorkingReview {
            head: "fixture".into(),
            baseline: "fixture".into(),
            omitted: 0,
            files: [b"alpha".as_slice(), b"bravo"]
                .into_iter()
                .map(|path| WorkingFileRow {
                    untracked: false,
                    path: path.to_vec(),
                    previous_path: None,
                    summary: WorktreeSummary::Text {
                        added: 1,
                        removed: 0,
                    },
                    change: ChangeType::Change,
                })
                .collect(),
        };
        let dialog = git_commit_dialog::Dialog::new(
            Selection::from_review(&review).unwrap(),
            Some("main".into()),
            true,
        );
        let (send, receive) = std::sync::mpsc::channel();
        let mut app = Application::new(move |_| {
            let send = send.clone();
            Directionality::new(
                TextDirection::Ltr,
                dialog.view(
                    Rc::new(|_| {}),
                    Rc::new(|| {}),
                    Some(Rc::new(move |intent| send.send(intent).unwrap())),
                    true,
                    false,
                ),
            )
            .into()
        })
        .unwrap();
        interact_with_frames(&mut app, Size::new(600.0, 620.0), move |sim| {
            sim.click("Edit").unwrap();
            sim.click("Include alpha").unwrap();
            sim.click("Done").unwrap();
            sim.focus("(1 of 2)").unwrap();
            sim.type_into("Leave empty to auto-generate", "Explicit test message")
                .unwrap();
            assert!(receive.try_recv().is_err());
            sim.click("Commit").unwrap();
            let intent = receive.recv_timeout(Duration::from_millis(300)).unwrap();
            assert_eq!(intent.files, [b"bravo".to_vec()]);
            assert_eq!(intent.message.as_deref(), Some("Explicit test message"));
            assert!(!intent.on_new_branch);
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn diff_keeps_two_file_bodies_open_and_supports_the_bulk_toggle() {
        let git = std::path::Path::new("/usr/bin/git");
        if !git.is_file() {
            return;
        }
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let folder = tmp.0.join("Review multiple files");
        fs::create_dir(&folder).unwrap();
        let exec = |args: &[&str]| {
            let output = std::process::Command::new(git)
                .current_dir(&folder)
                .env_clear()
                .envs([
                    ("GIT_CONFIG_NOSYSTEM", "1"),
                    ("GIT_CONFIG_GLOBAL", "/dev/null"),
                    ("GIT_ALLOW_PROTOCOL", ""),
                ])
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {:?}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        exec(&["init", "--initial-branch=main", "--template="]);
        fs::write(folder.join("foundation"), b"fixture context\n").unwrap();
        fs::write(folder.join("spaced.txt"), b"left  right\n").unwrap();
        exec(&["add", "foundation", "spaced.txt"]);
        exec(&["commit", "-m", "Root review fixture"]);
        fs::write(folder.join("spaced.txt"), b"left right\n").unwrap();
        fs::write(folder.join("alpha.txt"), b"Exact amber patch body\n").unwrap();
        fs::write(folder.join("bravo.txt"), b"Exact cerulean patch body\n").unwrap();
        let index = fs::read(folder.join(".git/index")).unwrap();
        let project = LocalProjects::new(&state).open(&folder).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Several diff rows".into(),
                reply: "Review the two unchanged fixtures safely".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let saved = Profile::new(&state);
        saved
            .update_settings(|settings| settings.hide_whitespace_changes = false)
            .unwrap();
        let mut app = application_with_services(
            Some(state),
            Some(tmp.0.clone()),
            "Offline fixture".into(),
            clone_runner::clone_https,
            branch_lookup::Lookup::with_probe(|_| Some("main".into())),
            Some(diff_panel::ReviewServices {
                action_facts: std::sync::Arc::new(|_| {
                    use butler::workspace_branch::{GitActionFacts, WorkingTreeState};
                    Some(GitActionFacts {
                        head: "fixture-head".into(), branch: Some("main".into()),
                        primary_remote: None, upstream: None, default_ref: true,
                        ahead: 0, behind: 0, ahead_of_default: 0, worktree: WorkingTreeState::Dirty,
                    })
                }),
                // The test container remaps trusted system binary ownership.
                // Exercise UI/worker state with a fixed provider; separate
                // Rust Git fixtures verify the real filesystem behavior.
                worktree: std::sync::Arc::new(|_, scope, _, hide_whitespace| {
                    use butler::workspace_branch::{WorkingFileRow, WorkingReview, WorkingScope};
                    (scope == WorkingScope::Uncommitted).then(|| WorkingReview {
                        head: "fixture-head".into(), baseline: "fixture-base".into(), omitted: 0,
                        files: [b"alpha.txt".as_slice(), b"bravo.txt", b"spaced.txt", b"tree/young.txt", b"tree/zulu.txt", b"tests/helper.fixture.txt"].into_iter()
                            .filter(|path| !hide_whitespace || *path != b"spaced.txt")
                            .map(|path| WorkingFileRow {
                            untracked: path != b"spaced.txt",
                            path: path.to_vec(), previous_path: None,
                            summary: butler::review_index::WorktreeSummary::Text { added: 1, removed: usize::from(path == b"spaced.txt") },
                            change: if path == b"spaced.txt" { butler::diff_metadata::ChangeType::Change } else { butler::diff_metadata::ChangeType::New },
                        }).collect(),
                    })
                }),
                working_patch: std::sync::Arc::new(|_, head, base, path, previous, _| {
                    assert_eq!((head, base, previous), ("fixture-head", "fixture-base", None));
                    if path == b"spaced.txt" {
                        return Some(b"diff --git a/working-file b/working-file\n--- a/working-file\n+++ b/working-file\n@@ -1 +1 @@\n-left  right\n+left right\n".to_vec());
                    }
                    let text = match path {
                        b"alpha.txt" => "Exact amber patch body",
                        b"bravo.txt" => "Exact cerulean patch body",
                        b"tree/young.txt" => "Exact leaf patch body",
                        b"tree/zulu.txt" => "Different leaf patch body",
                        b"tests/helper.fixture.txt" => "Exact test-only patch body",
                        _ => return None,
                    };
                    Some(format!("diff --git a/working-file b/working-file\nnew file mode 100644\n--- /dev/null\n+++ b/working-file\n@@ -0,0 +1,1 @@\n+{text}\n").into_bytes())
                }),
                working_context: std::sync::Arc::new(|_, head, base, path, previous, hide_whitespace| {
                    assert_eq!((head, base, previous, hide_whitespace), ("fixture-head", "fixture-base", None, false));
                    assert_eq!(path, b"spaced.txt");
                    Some(b"diff --git a/working-file b/working-file\n--- a/working-file\n+++ b/working-file\n@@ -1,3 +1,3 @@\n-left  right\n+left right\n First stable context line\n Second stable context line\n".to_vec())
                }),
                ..Default::default()
            }),
        )
        .unwrap();
        app.run_window_frame_at(
            app.primary_window(),
            Constraints::tight(Size::new(1280.0, 800.0)),
            std::time::Instant::now(),
        )
        .unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| send.send(runtime.dispatcher()).unwrap());
        app.process_runtime_work();
        let dispatcher = receive.try_recv().unwrap();
        type PhaseMarker = std::sync::Arc<std::sync::atomic::AtomicUsize>;
        let scenario = move |sim: Simulation, _, phase: PhaseMarker| {
            let enter_phase = |step| phase.store(step, std::sync::atomic::Ordering::Release);
            sim.click("Open thread: Several diff rows").unwrap();
            let wait_for = |label: &str| {
                assert!(
                    (0..100).any(|_| {
                        if sim.focus(label).is_ok() {
                            true
                        } else {
                            std::thread::sleep(Duration::from_millis(5));
                            false
                        }
                    }),
                    "missing {label}"
                );
            };
            let present = |wants: &[&'static str]| {
                let wants = wants.to_vec();
                let (send, receive) = std::sync::mpsc::channel();
                dispatcher.dispatch(move |runtime| {
                    let tree = runtime.tree().semantics();
                    let mut ids = tree.roots().to_vec();
                    let mut hits = vec![false; wants.len()];
                    for (index, want) in wants.iter().enumerate() {
                        if *want == "focused search input" {
                            hits[index] = runtime.focused_element().is_some_and(|node| {
                                runtime.tree().text_field_placeholder(node) == Some("Search")
                            });
                        }
                    }
                    while let Some(id) = ids.pop() {
                        if let Some(node) = tree.node(id) {
                            for (i, want) in wants.iter().enumerate() {
                                if *want != "focused search input" {
                                    hits[i] |= node.value.as_deref() == Some(want)
                                        || node.label.as_deref() == Some(want);
                                }
                            }
                            ids.extend(node.children.iter().copied());
                        }
                    }
                    send.send(hits).unwrap();
                });
                receive.recv_timeout(Duration::from_millis(800)).unwrap()
            };
            assert!(
                (0..90).any(|_| {
                    let counts = present(&["Uncommitted, 6 lines added, 1 line removed"]) == [true];
                    if !counts {
                        thread::sleep(Duration::from_millis(5));
                    }
                    counts
                }),
                "Details must show the exact independent working-tree totals before opening review"
            );
            let (bounds, take_bounds) = std::sync::mpsc::channel();
            dispatcher.dispatch(move |runtime| {
                let tree = runtime.tree().semantics();
                let mut pending = tree.roots().to_vec();
                let mut result = None;
                while let Some(id) = pending.pop() {
                    if let Some(node) = tree.node(id) {
                        if node.label.as_deref() == Some("Changes")
                            && node.value.as_deref()
                                == Some("Uncommitted, 6 lines added, 1 line removed")
                            && node.description.as_deref()
                                == Some("Mocks: 1 added, 0 removed; Docs: 5 added, 1 removed")
                        {
                            result = Some(Offset::new(
                                node.bounds.origin.x + node.bounds.size.width - 24.0,
                                node.bounds.origin.y + node.bounds.size.height / 2.0,
                            ));
                        }
                        pending.extend(node.children.iter().copied());
                    }
                }
                bounds.send(result).unwrap();
            });
            let p = take_bounds
                .recv_timeout(Duration::from_millis(500))
                .unwrap()
                .unwrap();
            let breakdown_rows = || {
                let (send, receive) = std::sync::mpsc::channel();
                dispatcher.dispatch(move |runtime| {
                    let tree = runtime.tree();
                    let rows =
                        ["Mocks", "Docs", "Total", "Code", "Generated", "Tests"].map(|group| {
                            let key = format!("details-breakdown-{group}");
                            tree.element_with_key(&key.as_str().into())
                                .and_then(|element| tree.element_bounds(element))
                                .filter(|bounds| {
                                    bounds.size.width > 0.0 && bounds.size.height > 0.0
                                })
                        });
                    send.send(rows).unwrap();
                });
                receive.recv_timeout(Duration::from_millis(800)).unwrap()
            };
            assert_eq!(breakdown_rows(), [None; 6]);
            sim.move_mouse_to(p).unwrap();
            assert!(
                (0..180).any(|_| {
                    let shown = match breakdown_rows() {
                        [Some(mocks), Some(docs), Some(total), None, None, None] => {
                            mocks.origin.y >= p.y + 20.0
                                && mocks.origin.x == docs.origin.x
                                && docs.origin.x == total.origin.x
                                && (docs.origin.y - mocks.origin.y - 20.0).abs() < 0.5
                                && (total.origin.y - docs.origin.y - 25.0).abs() < 0.5
                        }
                        _ => false,
                    };
                    if !shown {
                        thread::sleep(Duration::from_millis(5));
                    }
                    shown
                }),
                "the hovered breakdown must lay out exactly the nonempty categories and Total at {p:?}"
            );
            sim.move_mouse_to(Offset::new(780.0, 460.0)).unwrap();
            assert!(
                (0..100).any(|_| {
                    let gone = breakdown_rows() == [None; 6];
                    if !gone {
                        thread::sleep(Duration::from_millis(5));
                    }
                    gone
                }),
                "the breakdown must disappear when leaving Details"
            );
            enter_phase(1);
            wait_for("Git action options");
            sim.click("Git action options").unwrap();
            wait_for("Git action: Commit");
            sim.click("Git action: Commit").unwrap();
            assert!(
                (0..90).any(|_| {
                    let loaded = present(&[
                        "Commit changes",
                        "Open alpha.txt in editor",
                        "Commit message (optional)",
                        "Commit on new branch",
                        "Changes",
                    ]) == [true, true, true, true, false];
                    if !loaded {
                        thread::sleep(Duration::from_millis(5));
                    }
                    loaded
                }),
                "the real Details menu must mount the reviewed local Commit dialog"
            );
            sim.press_key(KeyboardKey::Named(NamedKey::Escape), Code::Escape)
                .unwrap();
            assert!((0..60).any(|_| {
                let closed = present(&["Commit changes"]) == [false];
                if !closed {
                    thread::sleep(Duration::from_millis(5));
                }
                closed
            }));
            sim.click("Git action options").unwrap();
            wait_for("Git action: Commit");
            sim.click("Git action: Commit").unwrap();
            wait_for("Close");
            sim.click("Close").unwrap();
            assert!((0..60).any(|_| {
                let closed = present(&["Commit changes"]) == [false];
                if !closed {
                    thread::sleep(Duration::from_millis(5));
                }
                closed
            }));
            enter_phase(2);
            sim.click("Changes").unwrap();
            sim.click("Diff scope: Changes").unwrap();
            sim.click("Uncommitted").unwrap();
            wait_for("Expand alpha.txt");
            sim.click("Expand alpha.txt").unwrap();
            sim.click("Expand bravo.txt").unwrap();
            sim.focus("Collapse alpha.txt").unwrap();
            sim.focus("Collapse bravo.txt").unwrap();
            let exact = &["Exact amber patch body", "Exact cerulean patch body"];
            assert!(
                (0..100).any(|_| {
                    let yes = present(exact) == [true, true];
                    if !yes {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    yes
                }),
                "both independently opened paths must show their exact text"
            );
            let open_review_find = || {
                sim.key_down(Code::ControlLeft).unwrap();
                sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                    .unwrap();
                sim.key_up(Code::ControlLeft).unwrap();
                assert!((0..50).any(|_| {
                    let shown = present(&["Search diff", "Find in thread", "focused search input"])
                        == [true, false, true];
                    if !shown {
                        thread::sleep(Duration::from_millis(5));
                    }
                    shown
                }));
            };
            let expect_review_count = |label: &'static str, phase: &str| {
                for _ in 0..50 {
                    if present(&[label]) == [true] {
                        return;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                panic!(
                    "Changes search did not show {label} during {phase}; input/result: {:?}",
                    present(&[
                        "Exact",
                        "stable context",
                        "No results",
                        "1 of 2",
                        "2 of 2",
                        "1 of 4",
                        "Search diff"
                    ])
                );
            };
            let enter = || {
                sim.press_key(KeyboardKey::Named(NamedKey::Enter), Code::Enter)
                    .unwrap()
            };
            let close_review_find = || {
                sim.press_key(KeyboardKey::Named(NamedKey::Escape), Code::Escape)
                    .unwrap();
                assert!((0..50).any(|_| {
                    let gone = present(&["Search diff"]) == [false];
                    if !gone {
                        thread::sleep(Duration::from_millis(5));
                    }
                    gone
                }));
            };
            sim.focus("Collapse bravo.txt").unwrap();
            open_review_find();
            sim.type_text("exact").unwrap();
            expect_review_count("1 of 2", "typing");
            enter();
            expect_review_count("2 of 2", "next match");
            enter();
            expect_review_count("1 of 2", "wrapping");
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("G".into()), Code::KeyG)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            expect_review_count("2 of 2", "previous match");
            sim.click("Match Case").unwrap();
            expect_review_count("No results", "case sensitivity");
            sim.click("Match Case").unwrap();
            expect_review_count("1 of 2", "restoring case-insensitive search");
            close_review_find();
            sim.click("Collapse alpha.txt").unwrap();
            wait_for("Expand alpha.txt");
            assert_eq!(present(exact), [false, true]);
            sim.click("Collapse all files").unwrap();
            wait_for("Expand all files");
            assert_eq!(present(exact), [false, false]);
            sim.click("Expand all files").unwrap();
            wait_for("Collapse alpha.txt");
            wait_for("Collapse bravo.txt");
            assert!(
                (0..100).any(|_| {
                    let yes = present(exact) == [true, true];
                    if !yes {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    yes
                }),
                "the bulk toggle must schedule and render both patches"
            );
            sim.click("Disable diff line wrapping").unwrap();
            wait_for("Enable diff line wrapping");
            assert_eq!(present(exact), [true, true]);
            sim.click("Enable diff line wrapping").unwrap();
            wait_for("Disable diff line wrapping");
            assert_eq!(present(exact), [true, true]);
            enter_phase(3);
            wait_for("Open spaced.txt");
            sim.click("Hide whitespace changes").unwrap();
            wait_for("Show whitespace changes");
            wait_for("Open alpha.txt");
            assert!(sim.focus("Open spaced.txt").is_err());
            sim.click("Show whitespace changes").unwrap();
            wait_for("Open spaced.txt");
            if sim.focus("Collapse spaced.txt").is_err() {
                wait_for("Expand spaced.txt");
                sim.click("Expand spaced.txt").unwrap();
            }
            wait_for("Expand later context");
            let context = &["First stable context line", "Second stable context line"];
            assert_eq!(present(context), [false, false]);
            sim.focus("Collapse spaced.txt").unwrap();
            open_review_find();
            sim.type_text("stable context").unwrap();
            expect_review_count("No results", "before context reveal");
            close_review_find();
            sim.click("Expand later context").unwrap();
            assert!(
                (0..100).any(|_| {
                    let _ = sim.focus("Collapse spaced.txt");
                    if present(context) == [true, true] {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(5));
                        false
                    }
                }),
                "the scope-safe loader must reveal both exact unchanged lines"
            );
            assert!(sim.focus("Expand later context").is_err());
            sim.focus("Collapse spaced.txt").unwrap();
            open_review_find();
            sim.type_text("stable context").unwrap();
            expect_review_count("1 of 2", "after context reveal");
            close_review_find();
            sim.click("Disable diff line wrapping").unwrap();
            wait_for("Enable diff line wrapping");
            assert_eq!(present(context), [true, true]);
            sim.click("Split diff view").unwrap();
            assert_eq!(present(context), [true, true]);
            sim.click("Stacked diff view").unwrap();
            sim.click("Enable diff line wrapping").unwrap();
            wait_for("Disable diff line wrapping");
            sim.click("Collapse all files").unwrap();
            wait_for("Expand all files");
            enter_phase(4);
            sim.click("Show file tree").unwrap();
            wait_for("Reveal bravo.txt in diff");
            assert!(saved.diff_file_tree_open().unwrap());
            wait_for("Reveal tests/helper.fixture.txt in diff");
            sim.click("Reveal tests/helper.fixture.txt in diff")
                .unwrap();
            wait_for("Collapse tests/helper.fixture.txt");
            sim.click("Hide test files").unwrap();
            assert!(saved.diff_hide_test_files().unwrap());
            assert!(
                sim.focus("Reveal tests/helper.fixture.txt in diff")
                    .is_err()
            );
            assert!(sim.focus("Open tests/helper.fixture.txt").is_err());
            assert!(sim.focus("Reveal alpha.txt in diff").is_ok());
            sim.click("Expand all files").unwrap();
            wait_for("Collapse all files");
            sim.click("Collapse all files").unwrap();
            wait_for("Expand all files");
            sim.click("Hide test files").unwrap();
            assert!(!saved.diff_hide_test_files().unwrap());
            wait_for("Collapse tests/helper.fixture.txt");
            wait_for("Reveal tests/helper.fixture.txt in diff");
            sim.focus("Collapse diff folder tree").unwrap();
            sim.press(Code::ArrowLeft).unwrap();
            wait_for("Expand diff folder tree");
            assert!(sim.focus("Reveal tree/young.txt in diff").is_err());
            sim.press(Code::ArrowRight).unwrap();
            wait_for("Collapse diff folder tree");
            sim.press(Code::ArrowRight).unwrap();
            sim.press(Code::Enter).unwrap();
            wait_for("Collapse tree/young.txt");
            assert!(sim.focus("Expand tree/zulu.txt").is_ok());
            sim.click("Collapse all files").unwrap();
            wait_for("Expand all files");
            sim.click("Reveal bravo.txt in diff").unwrap();
            wait_for("Collapse bravo.txt");
            assert!(sim.focus("Expand alpha.txt").is_ok());
            assert!(
                (0..100).any(|_| {
                    let seen = present(exact) == [false, true];
                    if !seen {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    seen
                }),
                "file-tree selection must reveal the exact patch, not open or expand another file"
            );
            assert_eq!(saved.diff_file_tree_width().unwrap(), None);
            // Pressing on the four-pixel divider focuses it. The live drag
            // changes the width without touching the independent preview pane.
            let start = Offset::new(1067.0, 460.0);
            sim.click_at(start).unwrap();
            sim.press(Code::Home).unwrap();
            assert_eq!(saved.diff_file_tree_width().unwrap(), Some(160.0));
            sim.press(Code::ArrowLeft).unwrap();
            assert_eq!(saved.diff_file_tree_width().unwrap(), Some(176.0));
            let start = Offset::new(1106.0, 460.0);
            let end = Offset::new(1074.0, 460.0);
            sim.mouse().down(start).unwrap();
            sim.mouse().move_to(Offset::new(1090.0, 460.0)).unwrap();
            sim.mouse().move_to(end).unwrap();
            assert_eq!(saved.diff_file_tree_width().unwrap(), Some(176.0));
            sim.mouse().up(end).unwrap();
            assert_eq!(saved.diff_file_tree_width().unwrap(), Some(208.0));
            assert_eq!(saved.file_pane_widths().unwrap().explorer, None);
            sim.click("Hide file tree").unwrap();
            wait_for("Show file tree");
            assert!(sim.focus("Reveal bravo.txt in diff").is_err());
            assert!(!saved.diff_file_tree_open().unwrap());
        };
        interact_with_frame_phases(
            &mut app,
            Size::new(1280.0, 800.0),
            &[
                "Details hover and counts",
                "Commit dialog",
                "Uncommitted search and bulk expand",
                "Whitespace, context and wrapping",
                "File-tree reveal and resize",
            ],
            scenario,
        );
        assert_eq!(fs::read(folder.join(".git/index")).unwrap(), index);
        assert_eq!(
            fs::read(folder.join("spaced.txt")).unwrap(),
            b"left right\n"
        );
        assert_eq!(
            fs::read(folder.join("alpha.txt")).unwrap(),
            b"Exact amber patch body\n"
        );
        assert_eq!(
            fs::read(folder.join("bravo.txt")).unwrap(),
            b"Exact cerulean patch body\n"
        );
    }

    #[test]
    fn a_completed_workspace_editor_save_refreshes_its_open_review_only() {
        use butler::workspace_branch::{WorkingFileRow, WorkingReview, WorkingScope};
        let tmp = Fixture::new();
        let root = tmp.0.join("refresh-project");
        let other = tmp.0.join("untouched-project");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(root.join("review.txt"), "Before editor save").unwrap();
        let state = Profile::new(tmp.0.join("profile"));
        let thread = uuid::Uuid::new_v4();
        let mut selection = state.diff_selections().unwrap();
        selection.select_uncommitted(thread);
        state.save_diff_selections(&selection).unwrap();
        let clipboard = thread_details::ClipboardWriter::default();
        let files = file_picker::Files::new(Some(state.clone()), clipboard.clone());
        let pane = diff_panel::Pane::new(
            Some(state.clone()),
            preferences::Preferences::new(Some(state.clone())),
            clipboard,
        ).with_test_services(
            diff_panel::ReviewServices {
                worktree: std::sync::Arc::new(|root, scope, _, _| {
                    assert!(root.ends_with("refresh-project"));
                    assert_eq!(scope, WorkingScope::Uncommitted);
                    Some(WorkingReview {
                        head: "constant-fixture-head".into(),
                        baseline: "constant-fixture-base".into(),
                        omitted: 0,
                        files: vec![WorkingFileRow {
                            untracked: false,
                            path: b"review.txt".to_vec(),
                            previous_path: None,
                            summary: butler::review_index::WorktreeSummary::Text { added: 1, removed: 0 },
                            change: butler::diff_metadata::ChangeType::New,
                        }],
                    })
                }),
                working_patch: std::sync::Arc::new(|root, _, _, path, _, _| {
                    assert_eq!(path, b"review.txt");
                    let body = fs::read_to_string(root.join("review.txt")).ok()?;
                    Some(format!("diff --git a/review.txt b/review.txt\nnew file mode 100644\n--- /dev/null\n+++ b/review.txt\n@@ -0,0 +1 @@\n+{body}\n").into_bytes())
                }),
                ..Default::default()
            },
        );
        pane.open(thread, root.clone());
        files.open_path(
            root.clone(),
            Some(thread),
            PathBuf::from("review.txt"),
            None,
        );
        let conversation = Conversation {
            id: thread,
            workspace: Workspace::Local(root.clone()),
            prompt: "Local review".into(),
            reply: String::new(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        typography::register();
        let mut app = Application::new({
            let root = root.clone();
            let files = files.clone();
            move |cx| {
                files.poll(cx, false);
                let editor = files
                    .panel_shell(&root, "Fixture", Some(thread), 1280.0, false, None, None)
                    .unwrap_or_else(|| SizedBox::shrink().into());
                let review = pane
                    .widget(
                        cx,
                        Some(&conversation),
                        Some(&root),
                        530.0,
                        files.workspace_revision(&root),
                        Rc::new(|_| {}),
                        None,
                    )
                    .unwrap();
                let review = Semantics::new(review)
                    .label("Fixture review region")
                    .role(SemanticRole::Region)
                    .container(true)
                    .explicit_child_nodes(true);
                Directionality::new(
                    TextDirection::Ltr,
                    Row::new([editor, review.into()])
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into()
            }
        })
        .unwrap();
        app.run_window_frame_at(
            app.primary_window(),
            Constraints::tight(Size::new(1280.0, 800.0)),
            std::time::Instant::now(),
        )
        .unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| send.send(runtime.dispatcher()).unwrap());
        app.process_runtime_work();
        let dispatcher = receive.try_recv().unwrap();
        let watched = root.join("review.txt");
        let seen_review_text = move |target: &'static str| {
            let (send, receive) = std::sync::mpsc::channel();
            dispatcher.dispatch(move |runtime| {
                let tree = runtime.tree().semantics();
                let mut ids: Vec<_> = tree.roots().iter().map(|id| (*id, false)).collect();
                let mut seen = false;
                while let Some((id, inside)) = ids.pop() {
                    if let Some(node) = tree.node(id) {
                        let inside =
                            inside || node.label.as_deref() == Some("Fixture review region");
                        seen |= (inside || node.bounds.origin.x > 550.0)
                            && (node.label.as_deref() == Some(target)
                                || node.value.as_deref() == Some(target));
                        ids.extend(node.children.iter().map(|id| (*id, inside)));
                    }
                }
                send.send(seen).unwrap();
            });
            receive.recv_timeout(Duration::from_millis(200)).unwrap()
        };
        let before = seen_review_text.clone();
        interact(&mut app, move |sim| {
            let wait = |label: &str| {
                assert!(
                    (0..120).any(|_| {
                        if sim.focus(label).is_ok() {
                            true
                        } else {
                            thread::sleep(Duration::from_millis(8));
                            false
                        }
                    }),
                    "no accessible {label}"
                );
            };
            wait("Expand review.txt");
            sim.press(Code::Enter).unwrap();
            wait("Collapse review.txt");
            assert!(
                (0..100).any(|_| {
                    if before("Before editor save") {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(8));
                        false
                    }
                }),
                "first patch did not mount"
            );
            wait("Edit file: review.txt");
        });
        let editor = files
            .editable_file(&root, std::path::Path::new("review.txt"))
            .unwrap();
        editor.set_contents("After editor save");
        assert_eq!(fs::read_to_string(&watched).unwrap(), "Before editor save");
        assert_eq!(files.workspace_revision(&root), 0);
        interact(&mut app, move |sim| {
            assert!(
                seen_review_text("Before editor save"),
                "do not refetch an unsaved draft"
            );
            assert!(
                (0..150).any(|_| {
                    let _ = sim.focus("Diff scope: Uncommitted");
                    if seen_review_text("After editor save") {
                        true
                    } else {
                        thread::sleep(Duration::from_millis(8));
                        false
                    }
                }),
                "the persisted save must invalidate the open patch even with the same Git SHAs; disk={:?}",
                fs::read_to_string(&watched)
            );
            assert!(!seen_review_text("Before editor save"));
            assert!(sim.focus("Collapse review.txt").is_ok());
            assert!(sim.focus("Diff scope: Uncommitted").is_ok());
        });
        assert_eq!(
            fs::read_to_string(root.join("review.txt")).unwrap(),
            "After editor save"
        );
        assert_eq!(files.workspace_revision(&root), 1);
        assert_eq!(files.workspace_revision(&other), 0);
        assert_eq!(
            state.diff_selections().unwrap().selected(thread),
            butler::diff_selection::DiffSelection::Uncommitted
        );
    }

    #[test]
    fn selected_named_branch_is_read_only_text_in_wide_and_compact_details() {
        use incular::{
            core::{
                InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata,
                SECONDARY_POINTER_BUTTON,
            },
            platform::{
                PhysicalSize, PlatformEvent, TransferFormat, TransferReadRequest, WindowMetrics,
            },
        };
        const BRANCH: &str = "topic/café-和-e\u{301}";
        const COPY_BRANCH: &str = "Copy branch name";
        const COPY_PATH: &str = "Copy full path";
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let folder = tmp.0.join("Branch Fixture");
        let plain_folder = tmp.0.join("Plain Fixture");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&plain_folder).unwrap();
        let projects = LocalProjects::new(&state);
        let plain = projects.open(&plain_folder).unwrap();
        let project = projects.open(&folder).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        let thread = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root.clone()),
            prompt: "Branch details fixture".into(),
            reply: "Local only".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        let plain_thread = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(plain.root),
            prompt: "Other saved workspace".into(),
            reply: "Local only".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        let store = ThreadStore::new(&state);
        store.save(&plain_thread).unwrap();
        store.save(&thread).unwrap();
        let mut app = application_with_services(
            Some(state),
            Some(tmp.0.clone()),
            "Local fixture".into(),
            clone_runner::clone_https,
            // The fixed Git built-ins are separately verified against real
            // repositories; the test container remaps system binary ownership.
            branch_lookup::Lookup::with_probe(|root| {
                (root.file_name().and_then(|name| name.to_str()) == Some("Branch Fixture"))
                    .then(|| BRANCH.to_owned())
            }),
            None,
        )
        .unwrap();
        let window = app.active_window_ids()[0];
        let branch_role = |app: &mut Application, width| {
            app.process_runtime_work();
            app.run_window_frame_at(
                window,
                Constraints::tight(Size::new(width, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let semantics = runtime.tree().semantics();
                let mut pending = semantics.roots().to_vec();
                while let Some(id) = pending.pop() {
                    let Some(node) = semantics.node(id) else {
                        continue;
                    };
                    if node.label.as_deref() == Some(concat!("Branch: ", "topic/café-和-e\u{301}"))
                    {
                        send.send(Some(node.role)).unwrap();
                        return;
                    }
                    pending.extend(node.children.iter().copied());
                }
                send.send(None).unwrap();
            });
            app.process_runtime_work();
            receive.try_recv().unwrap()
        };
        let right_click = |app: &mut Application, position, width| {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::PointerWithMetadata {
                        pointer: 0,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        buttons: if phase == PointerPhase::Down {
                            SECONDARY_POINTER_BUTTON
                        } else {
                            0
                        },
                        button: Some(SECONDARY_POINTER_BUTTON),
                        sample: PointerSampleMetadata::default(),
                        phase,
                        position,
                    }),
                ));
            }
            for _ in 0..3 {
                branch_role(app, width);
            }
        };
        let clipboard = |app: &mut Application| {
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let data = runtime
                    .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                    .unwrap();
                send.send(data.plain_text_value().unwrap().unwrap().to_string())
                    .unwrap();
            });
            app.process_runtime_work();
            receive.try_recv().unwrap()
        };
        let menu_count = |app: &Application| {
            app.transient_surfaces(window)
                .iter()
                .filter(|s| s.role == TransientRole::Menu)
                .count()
        };
        let wide_branch = Offset::new(1060.0, 188.0);
        let wide_path = Offset::new(1060.0, 75.0);
        let wait_for_branch = |app: &mut Application, width| {
            // Git answers in its own time, more slowly on a busy computer.
            let asked = std::time::Instant::now();
            while asked.elapsed() < Duration::from_secs(10) {
                if let Some(role) = branch_role(app, width) {
                    assert_eq!(role, SemanticRole::Text);
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            }
            panic!("named branch did not reach its visible details row");
        };
        // A thread that has not started shows the branch it would use.
        wait_for_branch(&mut app, 1280.0);
        app.dispatch(|runtime| runtime.set_clipboard_text("keep this"));
        assert_eq!(menu_count(&app), 0);
        interact(&mut app, |sim| {
            sim.click("Open thread: Branch details fixture").unwrap()
        });
        wait_for_branch(&mut app, 1280.0);
        interact(&mut app, move |sim| sim.click_at(wide_branch).unwrap());
        assert_eq!(clipboard(&mut app), "keep this");
        right_click(&mut app, wide_branch, 1280.0);
        assert_eq!(menu_count(&app), 1);
        assert_eq!(clipboard(&mut app), "keep this");
        interact(&mut app, |sim| {
            sim.focus(COPY_BRANCH).unwrap();
            assert!(sim.focus(COPY_PATH).is_err());
            sim.press(Code::Escape).unwrap();
        });
        branch_role(&mut app, 1280.0);
        assert_eq!(menu_count(&app), 0);
        assert_eq!(clipboard(&mut app), "keep this");
        right_click(&mut app, wide_branch, 1280.0);
        interact(&mut app, |sim| {
            sim.click_at(Offset::new(400.0, 310.0)).unwrap()
        });
        branch_role(&mut app, 1280.0);
        assert_eq!(menu_count(&app), 0);
        assert_eq!(clipboard(&mut app), "keep this");
        right_click(&mut app, wide_branch, 1280.0);
        right_click(&mut app, wide_path, 1280.0);
        assert_eq!(menu_count(&app), 1);
        interact(&mut app, |sim| {
            assert!(sim.focus(COPY_BRANCH).is_err());
            sim.click(COPY_PATH).unwrap();
        });
        assert_eq!(clipboard(&mut app), project.root.to_str().unwrap());
        right_click(&mut app, wide_branch, 1280.0);
        interact(&mut app, |sim| sim.click(COPY_BRANCH).unwrap());
        assert_eq!(clipboard(&mut app), BRANCH);
        app.handle_window_event(WindowEvent::platform(
            window,
            PlatformEvent::Metrics(WindowMetrics::new(PhysicalSize::new(1000, 800), 1.0)),
        ));
        assert_eq!(branch_role(&mut app, 1000.0), None);
        interact(&mut app, |sim| sim.click(thread_details::TOGGLE).unwrap());
        wait_for_branch(&mut app, 1000.0);
        right_click(&mut app, Offset::new(780.0, 120.0), 1000.0);
        assert_eq!(menu_count(&app), 0);
        assert_eq!(clipboard(&mut app), BRANCH);
        app.handle_window_event(WindowEvent::platform(
            window,
            PlatformEvent::Metrics(WindowMetrics::new(PhysicalSize::new(1280, 800), 1.0)),
        ));
        wait_for_branch(&mut app, 1280.0);
        right_click(&mut app, wide_branch, 1280.0);
        assert_eq!(menu_count(&app), 1);
        interact(&mut app, |sim| {
            sim.click("New thread").unwrap();
            sim.click("New thread in Plain Fixture").unwrap();
            sim.click("Open thread: Other saved workspace").unwrap();
        });
        right_click(&mut app, wide_branch, 1280.0);
        assert_eq!(menu_count(&app), 0);
        assert_eq!(branch_role(&mut app, 1280.0), None);
        assert_eq!(clipboard(&mut app), BRANCH);
        assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
        assert_eq!(fs::read_dir(plain_folder).unwrap().count(), 0);
        assert_eq!(store.load(thread.id).unwrap(), Some(thread));
        assert_eq!(store.load(plain_thread.id).unwrap(), Some(plain_thread));
    }

    #[test]
    fn saved_scratch_has_no_branch_probe_or_copy_menu() {
        use incular::{
            core::{
                InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata,
                SECONDARY_POINTER_BUTTON,
            },
            platform::PlatformEvent,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        Profile::new(&state).complete_onboarding().unwrap();
        let turn = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Scratch,
            prompt: "Saved scratch fixture".into(),
            reply: "Local only".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        let checkout = butler::scratch::ScratchWorkspaces::new(&state)
            .prepare(turn.id, "2026-11-24", &turn.prompt)
            .unwrap();
        let store = ThreadStore::new(&state);
        store.save(&turn).unwrap();
        let mut app = application_with_services(
            Some(state),
            Some(tmp.0.clone()),
            "Local fixture".into(),
            clone_runner::clone_https,
            branch_lookup::Lookup::with_probe(|_| {
                CALLS.fetch_add(1, Ordering::Relaxed);
                Some("never-shown".into())
            }),
            None,
        )
        .unwrap();
        let window = app.active_window_ids()[0];
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open thread: Saved scratch fixture").unwrap();
            assert!(sim.focus(thread_details::TOGGLE).is_err());
        });
        let position = Offset::new(1060.0, 124.0);
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 1,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Down {
                        SECONDARY_POINTER_BUTTON
                    } else {
                        0
                    },
                    button: Some(SECONDARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position,
                }),
            ));
        }
        interact(&mut app, |sim| {
            assert!(sim.focus("Copy branch name").is_err())
        });
        assert_eq!(CALLS.load(Ordering::Relaxed), 0);
        assert_eq!(fs::read_dir(checkout).unwrap().count(), 0);
        assert_eq!(store.load(turn.id).unwrap(), Some(turn));
    }

    #[test]
    fn narrow_thread_details_popover_closes_on_resize_and_keeps_find() {
        use incular::{
            platform::{PhysicalSize, PlatformEvent, WindowMetrics},
            rendering::PaintCommand,
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project in use");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("untouched.txt"), b"keep me").unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        for prompt in ["Alpha needle", "Beta needle"] {
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: prompt.into(),
                    reply: "The second needle".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let mut app = application(
            Some(profile.clone()),
            Some(tmp.0.clone()),
            "Local fixture".into(),
        )
        .unwrap();
        let window = app.active_window_ids()[0];
        let geometry = |app: &mut Application, width: f32| {
            let size = Constraints::tight(Size::new(width, 800.0));
            // Give the ordinary overlay-layout publication its next frame.
            let mut answer = None;
            for _ in 0..3 {
                app.process_runtime_work();
                let (list, _) = app
                    .run_window_frame_at(window, size, std::time::Instant::now())
                    .unwrap()
                    .unwrap();
                let mut transforms = vec![AffineTransform::IDENTITY];
                answer = None;
                for command in incular::rendering::expand_pictures(list.commands()) {
                    match command {
                        PaintCommand::PushTransform { transform } => {
                            transforms.push(transform.then(*transforms.last().unwrap()));
                        }
                        PaintCommand::PopTransform => {
                            transforms.pop();
                        }
                        PaintCommand::RRect {
                            rrect,
                            brush: Brush::Solid(color),
                        } if *color == Color::rgba(255, 255, 255, 213)
                            && rrect.rect.size.width == 280.0
                            && rrect.rect.size.height >= 50.0 =>
                        {
                            answer = Some(
                                transforms
                                    .last()
                                    .unwrap()
                                    .transform_point(rrect.rect.origin),
                            );
                            break;
                        }
                        _ => {}
                    }
                }
            }
            answer
        };
        let resize = |app: &mut Application, width: u32| {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Metrics(WindowMetrics::new(PhysicalSize::new(width, 800), 1.0)),
            ));
            geometry(app, width as f32)
        };
        assert_eq!(resize(&mut app, 1000), None);
        interact(&mut app, |sim| {
            sim.click("Open thread: Alpha needle").unwrap()
        });
        assert_eq!(geometry(&mut app, 1000.0), None);
        interact(&mut app, |sim| sim.click(thread_details::TOGGLE).unwrap());
        assert_eq!(geometry(&mut app, 1000.0), Some(Offset::new(708.0, 48.0)));
        assert_eq!(resize(&mut app, 1280), Some(Offset::new(988.0, 52.0)));
        assert_eq!(resize(&mut app, 1000), None);

        interact(&mut app, |sim| {
            sim.click("Thread actions for Alpha needle").unwrap();
            sim.click("Find in thread").unwrap();
            sim.focus(thread_details::TOGGLE).unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("B".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(modifier).unwrap();
            sim.click("Find in thread").unwrap();
            sim.type_text("needle").unwrap();
            sim.focus("1/2").unwrap();
        });
        assert_eq!(geometry(&mut app, 1000.0), Some(Offset::new(708.0, 96.0)));
        interact(&mut app, |sim| {
            sim.click_at(Offset::new(401.0, 320.0)).unwrap();
            sim.focus("Find in thread").unwrap();
        });
        assert_eq!(geometry(&mut app, 1000.0), None);
        interact(&mut app, |sim| {
            sim.click(thread_details::TOGGLE).unwrap();
            sim.click("Close thread find").unwrap();
        });
        assert_eq!(geometry(&mut app, 1000.0), Some(Offset::new(708.0, 48.0)));
        // With no hint in the way, Escape reaches the card.
        interact(&mut app, |sim| {
            sim.move_mouse_to(Offset::new(500.0, 500.0)).unwrap();
        });
        std::thread::sleep(std::time::Duration::from_millis(650));
        interact(&mut app, |sim| sim.focus(thread_details::TOGGLE).unwrap());
        assert!(
            !app.transient_surfaces(window)
                .iter()
                .any(|surface| { surface.role == incular::widgets::TransientRole::Tooltip })
        );
        interact(&mut app, |sim| sim.press(Code::Escape).unwrap());
        assert_eq!(geometry(&mut app, 1000.0), None);
        interact(&mut app, |sim| {
            sim.click(thread_details::TOGGLE).unwrap();
            sim.click("Open thread: Beta needle").unwrap();
            sim.focus("Thread actions for Beta needle").unwrap();
        });
        assert_eq!(geometry(&mut app, 1000.0), None);
        assert!(!fs::read_dir(&profile).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("thread-details-inline-closed-")
        }));
        assert_eq!(fs::read(folder.join("untouched.txt")).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    }

    #[test]
    fn local_thread_details_move_below_find_and_persist_per_thread() {
        use incular::rendering::PaintCommand;

        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let folder = tmp.0.join("Project in use");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("untouched.txt"), b"keep me").unwrap();
        let project = LocalProjects::new(&profile).open(&folder).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        for prompt in ["First saved discussion", "Second saved discussion"] {
            store
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: prompt.into(),
                    reply: "An ordinary saved reply.".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let open_profile = || {
            application(
                Some(profile.clone()),
                Some(tmp.0.clone()),
                "Local fixture".into(),
            )
            .unwrap()
        };
        let mut app = open_profile();
        let card = |app: &mut Application| {
            let window = app.active_window_ids()[0];
            app.process_runtime_work();
            let (list, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![AffineTransform::IDENTITY];
            for command in incular::rendering::expand_pictures(list.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transform.then(*transforms.last().unwrap()));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == Color::rgba(255, 255, 255, 213)
                        && rrect.rect.size.width == 280.0
                        && rrect.rect.size.height >= 50.0 =>
                    {
                        assert_eq!(rrect.radii.top_left, 16.0);
                        return Some(
                            transforms
                                .last()
                                .unwrap()
                                .transform_point(rrect.rect.origin),
                        );
                    }
                    _ => {}
                }
            }
            None
        };
        interact(&mut app, |sim| {
            sim.click("Open thread: First saved discussion").unwrap();
            sim.focus(thread_details::TOGGLE).unwrap();
        });
        assert_eq!(card(&mut app), Some(Offset::new(988.0, 52.0)));
        let details_semantics = std::sync::Arc::new(std::sync::Mutex::new((false, false)));
        let observed = details_semantics.clone();
        let expected_path = project.root.to_string_lossy().into_owned();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut pending = semantics.roots().to_vec();
            while let Some(id) = pending.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                let mut observed = observed.lock().unwrap();
                if node.label.as_deref() == Some("Run context: Local fixture, Local workspace") {
                    observed.0 = node.state.tooltip.as_deref() == Some(expected_path.as_str());
                }
                if node.label.as_deref() == Some(thread_details::TOGGLE) {
                    observed.1 = node.state.toggled == Some(true);
                }
                pending.extend(node.children.iter().copied());
            }
        });
        app.process_runtime_work();
        assert_eq!(*details_semantics.lock().unwrap(), (true, true));

        interact(&mut app, |sim| {
            sim.click("Thread actions for First saved discussion")
                .unwrap();
            sim.click("Find in thread").unwrap();
            sim.focus("Find in thread").unwrap();
        });
        assert_eq!(card(&mut app), Some(Offset::new(988.0, 100.0)));
        interact(&mut app, |sim| {
            sim.click("Close thread find").unwrap();
            sim.focus(thread_details::TOGGLE).unwrap();
            let modi = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modi).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("B".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(modi).unwrap();
        });
        assert_eq!(card(&mut app), None);
        interact(&mut app, |sim| {
            sim.click("Open thread: Second saved discussion").unwrap()
        });
        assert_eq!(card(&mut app), Some(Offset::new(988.0, 52.0)));
        interact(&mut app, |sim| {
            sim.click("Open thread: First saved discussion").unwrap()
        });
        assert_eq!(card(&mut app), None);
        drop(app);
        let mut app = open_profile();
        interact(&mut app, |sim| {
            sim.click("Open thread: Second saved discussion").unwrap();
            sim.focus("Thread actions for Second saved discussion")
                .unwrap();
        });
        assert_eq!(card(&mut app), Some(Offset::new(988.0, 52.0)));
        interact(&mut app, |sim| {
            sim.click("Open thread: First saved discussion").unwrap();
            sim.focus("Thread actions for First saved discussion")
                .unwrap();
        });
        assert_eq!(card(&mut app), None);
        interact(&mut app, |sim| sim.click(thread_details::TOGGLE).unwrap());
        assert_eq!(card(&mut app), Some(Offset::new(988.0, 52.0)));
        drop(app);
        let mut app = open_profile();
        interact(&mut app, |sim| {
            sim.click("Open thread: First saved discussion").unwrap();
            sim.focus("Thread actions for First saved discussion")
                .unwrap();
        });
        assert_eq!(card(&mut app), Some(Offset::new(988.0, 52.0)));
        assert_eq!(fs::read(folder.join("untouched.txt")).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    }

    #[test]
    fn active_project_sidebar_can_open_a_second_folder_without_touching_the_first() {
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        let first = tmp.0.join("First Project");
        let second = tmp.0.join("Second Project");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        Profile::new(&root).complete_onboarding().unwrap();
        LocalProjects::new(&root).open(&first).unwrap();
        let second_path = second.to_string_lossy().into_owned();
        let mut app =
            application(Some(root.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            sim.focus("Add project").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("Local folder").unwrap();
            sim.focus("Absolute folder path").unwrap();
            sim.type_text(second_path).unwrap();
            sim.click("Add folder").unwrap();
            sim.focus("Add project").unwrap();
        });
        let list = LocalProjects::new(root).list().unwrap();
        assert_eq!(
            list.iter().map(LocalProject::title).collect::<Vec<_>>(),
            ["Second Project", "First Project"]
        );
        assert!(fs::read_dir(first).unwrap().next().is_none());
        assert!(fs::read_dir(second).unwrap().next().is_none());
    }

    #[test]
    fn local_folder_browses_and_adds_relative_to_the_active_project() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let active = tmp.0.join("workspace").join("Project Root");
        let sibling = active.parent().unwrap().join("other");
        for directory in [
            active.join("src").join("Project child"),
            home.join("src").join("Home child"),
            tmp.0.join("src").join("Unrelated child"),
            sibling.join("Sibling child"),
        ] {
            fs::create_dir_all(directory).unwrap();
        }
        Profile::new(&profile).complete_onboarding().unwrap();
        let projects = LocalProjects::new(&profile);
        projects.open(&active).unwrap();
        let original = fs::read(profile.join("local-projects")).unwrap();
        let mut app =
            application(Some(profile.clone()), Some(home.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let replace_query = |query: &str| {
                sim.key_down(modifier).unwrap();
                sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                    .unwrap();
                sim.key_up(modifier).unwrap();
                sim.type_text(query).unwrap();
            };
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            replace_query("./src/");
            sim.focus("Project child").unwrap();
            assert!(sim.focus("Home child").is_err());
            assert!(sim.focus("Unrelated child").is_err());
            sim.click("Project child").unwrap(); // Navigates, but does not add.
            sim.click("Parent directory").unwrap();
            sim.focus("Project child").unwrap();
            assert_eq!(fs::read(profile.join("local-projects")).unwrap(), original);
            sim.focus("Absolute folder path").unwrap();
            replace_query("../other/");
            sim.focus("Sibling child").unwrap();
            assert!(sim.focus("Project child").is_err());
            sim.click("Add folder").unwrap();
        });
        assert_eq!(
            projects
                .list()
                .unwrap()
                .iter()
                .map(|p| p.root.clone())
                .collect::<Vec<_>>(),
            [sibling.real_path().unwrap(), active.real_path().unwrap()]
        );
        drop(app);
        let empty_profile = tmp.0.join("empty-profile");
        Profile::new(&empty_profile).complete_onboarding().unwrap();
        let mut standalone =
            application(Some(empty_profile.clone()), Some(home), "Fixture".into()).unwrap();
        interact(&mut standalone, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.focus("src").unwrap(); // Verify old rows are actually present before replacing.
            sim.focus("Absolute folder path").unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.type_text("./src/").unwrap();
            sim.focus("Relative paths require an active project.")
                .unwrap();
            assert!(sim.focus("src").is_err());
            assert!(sim.focus("Project child").is_err());
            assert!(sim.focus("Home child").is_err());
            sim.press(Code::Enter).unwrap();
            sim.focus("Absolute folder path").unwrap(); // No registration or dismissal.
        });
        assert!(LocalProjects::new(empty_profile).list().unwrap().is_empty());
    }

    #[test]
    fn imports_a_folder_through_the_picker_then_reopens_the_project() {
        let tmp = Fixture::new();
        let root = tmp.0.join("Native test folder");
        let profile = tmp.0.join("profile");
        fs::create_dir(&root).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let canonical = root.real_path().unwrap();
        let path = root.to_str().unwrap().to_owned();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            sim.click("Add project").expect("open source picker");
            sim.click("Local folder")
                .expect("choose existing local folder");
            sim.type_into("Absolute folder path", path)
                .expect("enter real folder path");
            sim.click("Add folder").expect("submit local folder");
        });
        let saved = LocalProjects::new(&profile).list().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].root, canonical);
        assert!(fs::read_dir(&root).unwrap().next().is_none());
        drop(app);
        let mut reopened =
            application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            sim.click("Native test folder")
                .expect("reopened UI displays the imported project");
            assert!(
                sim.click("Start without a project").is_err(),
                "reopened application must not show the empty workspace"
            );
        });
    }
    #[test]
    fn threads_setting_saves_the_local_start_directory_and_restores_the_default() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        fs::create_dir_all(home.join("Desktop").join("dev").join("Configured project")).unwrap();
        fs::create_dir_all(home.join("Home project")).unwrap();
        let audit = Profile::new(&profile);
        audit.complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(home.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            sim.click("Settings").unwrap();
            sim.click("Threads").unwrap();
            sim.type_into("Add project base directory", " Desktop/dev ")
                .unwrap();
            assert_eq!(audit.add_project_base_directory().unwrap(), "");
            sim.press(Code::Enter).unwrap();
            assert_eq!(audit.add_project_base_directory().unwrap(), "Desktop/dev");
            sim.click("Back to workspace").unwrap();
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.focus("Configured project").unwrap();
            assert!(sim.focus("Home project").is_err());
        });
        assert!(!profile.join("local-projects").exists());
        drop(app);
        let mut reopened =
            application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.focus("Configured project").unwrap();
            sim.press(Code::Escape).unwrap();
            sim.click("Settings").unwrap();
            sim.click("Threads").unwrap();
            sim.click("Reset add project base directory to default")
                .unwrap();
            sim.click("Back to workspace").unwrap();
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.focus("Home project").unwrap();
            assert!(sim.focus("Configured project").is_err());
        });
        assert_eq!(
            Profile::new(&profile).add_project_base_directory().unwrap(),
            ""
        );
        assert!(!profile.join("local-projects").exists());
    }

    #[test]
    fn sidebar_toggle_hides_only_the_navigation_and_survives_restart() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let prefs = Profile::new(&profile);
        prefs.complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.focus("Settings").unwrap();
            sim.focus("Toggle main sidebar").unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(modifier).unwrap();
            assert!(sim.focus("Settings").is_err());
            sim.focus("Add project").unwrap();
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character(",".into()), Code::Comma)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.focus("Back to workspace").unwrap();
            sim.click("Back to workspace").unwrap();
            assert!(sim.focus("Settings").is_err());
        });
        assert!(!prefs.sidebar_open().unwrap());
        drop(app);
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            assert!(sim.focus("Settings").is_err());
            sim.click("Toggle main sidebar").unwrap();
            sim.focus("Settings").unwrap();
            sim.focus("Add project").unwrap();
        });
        assert!(prefs.sidebar_open().unwrap());
    }

    #[test]
    fn empty_workspace_does_not_clip_its_sidebar_add_project_label() {
        use incular::rendering::{Brush, PaintCommand, TileMode};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let window = app.primary_window();
        let (display, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        assert!(
            !incular::rendering::expand_pictures(display.commands()).any(
                |command| matches!(command,
                PaintCommand::RRect { brush: Brush::LinearGradient(gradient), .. }
                  if gradient.tile_mode == TileMode::Repeated)
            ),
            "empty workspace paints Incular's repeating yellow/black overflow stripe"
        );
        interact(&mut app, |sim| {
            sim.click_at(Offset::new(127.0, 148.0)).unwrap();
            sim.focus("Local folder").unwrap();
        });
    }

    #[test]
    fn command_palette_shortcut_focuses_search_and_returns_from_a_real_submenu() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let toggle = || {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                    .unwrap();
                sim.key_up(primary).unwrap();
            };
            toggle();
            sim.type_text("clone remote").unwrap();
            assert!(sim.focus("New thread without a project").is_err());
            sim.press(Code::Enter).unwrap();
            sim.focus("Local folder").unwrap();
            sim.click("Back").unwrap();
            sim.focus("Search commands, projects, and threads...")
                .unwrap();
            assert!(sim.focus("New thread without a project").is_err());
            toggle();
            assert!(
                sim.focus("Search commands, projects, and threads...")
                    .is_err()
            );
        });
        assert!(!profile.join("local-projects").exists());
        assert!(!profile.join("projects").exists());
    }

    #[test]
    fn command_palette_recent_thread_opens_its_actual_project_and_keeps_transcript() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let registry = LocalProjects::new(&profile);
        let other = tmp.0.join("secondary");
        let first = tmp.0.join("primary");
        fs::create_dir_all(&other).unwrap();
        fs::create_dir_all(&first).unwrap();
        let other = registry.open_named(&other, "Secondary Project").unwrap();
        let first = registry.open_named(&first, "Primary Project").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let saved = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(other.root.clone()),
            prompt: "Secondary integration notes".into(),
            reply: "Original secondary transcript.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&saved).unwrap();
        fs::write(first.root.join("sample.txt"), b"untouched").unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            assert!(sim.focus("Original secondary transcript.").is_err());
            let main = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let open = || {
                sim.key_down(main).unwrap();
                sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                    .unwrap();
                sim.key_up(main).unwrap();
            };
            open();
            sim.type_text("secondary integration").unwrap();
            let found = (0..50).any(|_| {
                if sim
                    .focus("Open recent thread: Secondary integration notes")
                    .is_ok()
                {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            });
            assert!(
                found,
                "Recent thread search must include another registered project"
            );
            sim.click("Open recent thread: Secondary integration notes")
                .unwrap();
            sim.focus("Original secondary transcript.").unwrap();
            sim.focus("New thread in Secondary Project").unwrap();
            open();
            assert!(
                sim.focus("Open recent thread: Secondary integration notes")
                    .is_err()
            );
        });
        assert_eq!(registry.list().unwrap()[0].root, other.root);
        assert_eq!(store.load(saved.id).unwrap().unwrap(), saved);
        assert_eq!(
            fs::read(first.root.join("sample.txt")).unwrap(),
            b"untouched"
        );
    }

    #[test]
    fn content_search_invalid_regex_recovers_to_a_current_match() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("sample.txt"), "The quartz lens is visible.").unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Content Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("grep").unwrap();
            sim.focus("Search project contents").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.click("Use regular expression").unwrap();
            sim.type_text("[").unwrap();
            let wait_for = |label| {
                (0..80).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait_for("Invalid regular expression."));
            assert!(sim.focus("Open matching line 1 in sample.txt").is_err());
            sim.focus("Search project contents…").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("quartz.*visible").unwrap();
            assert!(wait_for("Open matching line 1 in sample.txt"));
            assert!(sim.focus("Invalid regular expression.").is_err());
        });
    }

    #[test]
    fn selecting_a_file_gives_its_new_editor_a_caret_without_clicking_it() {
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let entry = root.join("focus-note.txt");
        fs::write(&entry, "original first line\n").unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Focus Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("focus").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open file: focus-note.txt").is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }));
            sim.press(Code::Enter).unwrap();
        });
        // Pump real app tasks without moving focus to an accessibility label.
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(1280.0, 800.0));
        let frame = |app: &mut Application| {
            app.process_runtime_work();
            app.run_window_frame_at(window, bounds, Instant::now())
                .unwrap()
                .unwrap();
        };
        for _ in 0..25 {
            frame(&mut app);
            thread::sleep(Duration::from_millis(5));
        }
        let (display, _) = app
            .run_window_frame_at(window, bounds, Instant::now())
            .unwrap()
            .unwrap();
        use incular::rendering::{Brush, PaintCommand};
        let mut transforms = vec![AffineTransform::IDENTITY];
        let mut active = None;
        let mut white = Vec::new();
        for command in incular::rendering::expand_pictures(display.commands()) {
            match command {
                PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                }
                PaintCommand::PopTransform => {
                    transforms.pop();
                }
                PaintCommand::RRect {
                    brush: Brush::Solid(color),
                    rrect,
                } => {
                    let rect = Rect::from_origin_size(
                        transforms
                            .last()
                            .unwrap()
                            .transform_point(rrect.rect.origin),
                        rrect.rect.size,
                    );
                    if *color == Color::rgba(230, 240, 255, 255) && rect.size.height == 20.0 {
                        active = Some(rect);
                    }
                    if *color == Color::WHITE {
                        white.push(rect);
                    }
                }
                _ => {}
            }
        }
        let active = active.expect("the focus must paint the reference active-line tint");
        assert!(
            white
                .iter()
                .any(|file| (file.origin.x - active.origin.x).abs() < 0.01
                    && (file.origin.y + 8.0 - active.origin.y).abs() < 0.01
                    && (file.size.width - active.size.width).abs() < 0.01
                    && file.size.height == 56.0),
            "two source lines plus 8px vertical edges must own the white surface, not the whole pane; active={active:?}, white={white:?}"
        );
        interact(&mut app, |sim| sim.type_text("At start: ").unwrap());
        assert!(
            (0..100).any(|_| {
                frame(&mut app);
                if fs::read_to_string(&entry).unwrap() == "At start: original first line\n" {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }),
            "typing after file selection must go to the first line without clicking the editor"
        );
    }

    #[test]
    fn opening_large_source_by_name_finishes_prefix_loading_and_keeps_it_read_only() {
        use std::{io::Write, thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let source = root.join("lantern.txt");
        let mut file = fs::File::create(&source).unwrap();
        file.write_all(b"Pale lantern on the first source row\r\n")
            .unwrap();
        let mut line = [b'F'; 128];
        line[127] = b'\n';
        for _ in 0..8192 {
            file.write_all(&line).unwrap();
        }
        drop(file);
        let original = fs::read(&source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Full source fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("lantern").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open file: lantern.txt").is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }));
            sim.press(Code::Enter).unwrap();
            assert!(
                (0..120).any(|_| {
                    if sim.focus("Copy contents").is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                }),
                "only the completely indexed pane has the full-file copy control"
            );
            assert!(sim.focus("Edit file: lantern.txt").is_err());
        });
        assert_eq!(fs::read(&source).unwrap(), original);
    }

    // It looks for glyphs of the code font that Linux has.
    #[cfg(not(windows))]
    #[test]
    fn content_palette_exposes_a_real_match_past_the_editable_preview_limit() {
        use std::{io::Write, thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        let entry = root.join("src/beyond-limit.txt");
        let mut file = fs::File::create(&entry).unwrap();
        let prefix = format!("{}\n", "A".repeat(127));
        for _ in 0..8192 {
            file.write_all(prefix.as_bytes()).unwrap();
        }
        file.write_all(b"Obsidian needle beyond the preview boundary\n")
            .unwrap();
        for _ in 0..31 {
            file.write_all(b"Ordinary trailing content\n").unwrap();
        }
        file.write_all(b"Lazily paged sentinel\n").unwrap();
        for _ in 0..38 {
            file.write_all(b"More trailing content\n").unwrap();
        }
        drop(file);
        let initial = fs::read(&entry).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Boundary Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Search project contents…").unwrap();
            sim.type_text("Obsidian needle").unwrap();
            assert!((0..100).any(|_| {
                if sim
                    .focus("Open matching line 8193 in src/beyond-limit.txt")
                    .is_ok()
                {
                    true
                } else {
                    thread::sleep(Duration::from_millis(10));
                    false
                }
            }));
            sim.press(Code::Enter).unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Close file preview").is_ok() {
                    true
                } else {
                    thread::sleep(Duration::from_millis(10));
                    false
                }
            }));
            assert!(sim.focus("Edit file: src/beyond-limit.txt").is_err());
        });
        let font = TextStyle::new()
            .font_family("Liberation Mono")
            .font_size(12.0);
        let shape = |text| -> Vec<u16> {
            incular::text::TextEngine::with_shared(|engine| {
                engine.layout(text, &font, None, TextAlign::Start).lines[0]
                    .runs
                    .iter()
                    .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
                    .collect()
            })
        };
        let expected = shape("Obsidian needle");
        let lazy_line = shape("Lazily paged sentinel");
        use incular::rendering::{Brush, PaintCommand};
        let window = app.primary_window();
        let target_visible = |commands: &[PaintCommand], wrapped: bool| {
            let mut translations = vec![Offset::ZERO];
            let mut highlighted = None;
            let mut visible = false;
            let mut lazy_visible = false;
            for command in commands {
                match command {
                    PaintCommand::PushTransform { transform } => translations.push(
                        *translations.last().unwrap() + transform.transform_point(Offset::ZERO),
                    ),
                    PaintCommand::PopTransform => {
                        translations.pop();
                    }
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == Color::rgba(229, 234, 248, 255) => {
                        let at = rrect.rect.origin + *translations.last().unwrap();
                        let height = rrect.rect.size.height;
                        if at.y >= 100.0
                            && at.y + height <= 1200.0
                            && if wrapped {
                                height >= 40.0
                            } else {
                                height == 29.0
                            }
                        {
                            highlighted = Some((at.y, at.y + rrect.rect.size.height));
                        }
                    }
                    PaintCommand::GlyphRun { run, .. } if run.font_size == 12.0 => {
                        let at = run.origin + *translations.last().unwrap();
                        let has_prefix = |prefix: &[u16]| {
                            run.glyphs
                                .iter()
                                .map(|g| g.id)
                                .take(prefix.len())
                                .eq(prefix.iter().copied())
                        };
                        visible |= highlighted.is_some_and(|(top, end)| (top..end).contains(&at.y))
                            && has_prefix(&expected);
                        lazy_visible |= (100.0..1196.0).contains(&at.y)
                            && at.x > 740.0
                            && has_prefix(&lazy_line);
                    }
                    _ => {}
                }
            }
            visible && lazy_visible
        };
        let wait_for_layout = |app: &mut Application, wrapped| {
            (0..100).any(|_| {
                app.process_runtime_work();
                let (paint, _) = app
                    .run_window_frame_at(
                        window,
                        Constraints::tight(Size::new(1280.0, 1200.0)),
                        std::time::Instant::now(),
                    )
                    .unwrap()
                    .unwrap();
                let hit = target_visible(paint.expanded().commands(), wrapped);
                if !hit {
                    thread::sleep(Duration::from_millis(10));
                }
                hit
            })
        };
        assert!(
            wait_for_layout(&mut app, true),
            "the initially wrapped target and a row from the following uncached page must paint in view"
        );
        interact(&mut app, |sim| {
            sim.click("Disable word wrap").unwrap();
            sim.focus("Enable word wrap").unwrap();
        });
        assert!(
            wait_for_layout(&mut app, false),
            "the same target must remain in view on a single source row after disabling word wrap"
        );
        let digit_shape = shape("8193");
        let lane_positions = |app: &mut Application| {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 1200.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Offset::ZERO];
            let mut source = None;
            let mut gutter = None;
            for command in incular::rendering::expand_pictures(display.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => transforms.push(
                        *transforms.last().unwrap() + transform.transform_point(Offset::ZERO),
                    ),
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::GlyphRun { run, .. } if run.font_size == 12.0 => {
                        let point = run.origin + *transforms.last().unwrap();
                        let starts = |ids: &[u16]| {
                            run.glyphs
                                .iter()
                                .map(|g| g.id)
                                .take(ids.len())
                                .eq(ids.iter().copied())
                        };
                        if (130.0..250.0).contains(&point.y) && starts(&expected) {
                            source = Some(point.x);
                        }
                        if (130.0..250.0).contains(&point.y)
                            && (740.0..796.0).contains(&point.x)
                            && starts(&digit_shape)
                        {
                            gutter = Some(point.x);
                        }
                    }
                    _ => {}
                }
            }
            source.zip(gutter)
        };
        let before = lane_positions(&mut app).expect("large source and gutter before scroll");
        interact(&mut app, |sim| {
            sim.move_mouse_to(Offset::new(920.0, 220.0)).unwrap();
            sim.scroll(Offset::new(72.0, 0.0)).unwrap();
        });
        assert!(
            (0..45).any(|_| {
                if let Some((source, gutter)) = lane_positions(&mut app)
                    && source <= before.0 - 40.0
                    && (gutter - before.1).abs() < 0.1
                {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }),
            "horizontal input must move source text but not its sticky line number"
        );
        use incular::platform::{TransferFormat, TransferReadRequest};
        let read_clipboard = |app: &mut Application| {
            let (sender, receiver) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let result = runtime
                    .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                    .unwrap();
                sender
                    .send(result.plain_text_value().unwrap().unwrap().to_string())
                    .unwrap();
            });
            app.process_runtime_work();
            receiver.try_recv().unwrap()
        };
        app.dispatch(|runtime| runtime.set_clipboard_text("Existing transfer"));
        assert_eq!(read_clipboard(&mut app), "Existing transfer");
        interact(&mut app, |sim| {
            sim.click("Copy contents").unwrap();
            assert!(
                (0..120).any(|_| {
                    if sim.focus("Copied").is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                }),
                "Copied requires the actual platform receipt"
            );
        });
        assert!(
            read_clipboard(&mut app).as_bytes() == initial,
            "the explicit copy must include the entire source beyond the visible page"
        );
        let number_in_view = |app: &mut Application, number| {
            let target_shape = shape(number);
            (0..90).any(|_| {
                app.process_runtime_work();
                let (paint, _) = app
                    .run_window_frame_at(
                        window,
                        Constraints::tight(Size::new(1280.0, 1200.0)),
                        std::time::Instant::now(),
                    )
                    .unwrap()
                    .unwrap();
                let mut transforms = vec![Offset::ZERO];
                let visible =
                    incular::rendering::expand_pictures(paint.commands()).any(|command| {
                        match command {
                            PaintCommand::PushTransform { transform } => {
                                transforms.push(
                                    *transforms.last().unwrap()
                                        + transform.transform_point(Offset::ZERO),
                                );
                                false
                            }
                            PaintCommand::PopTransform => {
                                transforms.pop();
                                false
                            }
                            PaintCommand::GlyphRun { run, .. } if run.font_size == 12.0 => {
                                let at = run.origin + *transforms.last().unwrap();
                                (740.0..796.0).contains(&at.x)
                                    && (151.0..1198.0).contains(&at.y)
                                    && run
                                        .glyphs
                                        .iter()
                                        .map(|g| g.id)
                                        .eq(target_shape.iter().copied())
                            }
                            _ => false,
                        }
                    });
                if !visible {
                    thread::sleep(Duration::from_millis(10));
                }
                visible
            })
        };
        interact(&mut app, |sim| {
            sim.focus("src/beyond-limit.txt").unwrap();
            sim.press(Code::End).unwrap();
        });
        let last_number = initial
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
            .to_string();
        assert!(
            number_in_view(&mut app, &last_number),
            "the last actual indexed row must appear after End"
        );
        interact(&mut app, |sim| sim.press(Code::Home).unwrap());
        assert!(
            number_in_view(&mut app, "1"),
            "the first actual source row must appear after Home"
        );
        assert_eq!(fs::read(&entry).unwrap(), initial);
    }

    // It looks for glyphs of the code font that Linux has.
    #[cfg(not(windows))]
    #[test]
    fn content_search_opens_the_exact_match_below_the_file_viewport() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        let path = root.join("src/search-notes.txt");
        let mut lines = (1..=90)
            .map(|index| format!("Ordinary search fixture line {index}"))
            .collect::<Vec<_>>();
        lines[63] = "The Prism Needle is stored on this line.".into();
        lines[67] = "A prism needlefish is not a whole-word hit.".into();
        let original = lines.join("\n");
        fs::write(&path, &original).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Content Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Search project contents…").unwrap();
            sim.click("Match whole word").unwrap();
            sim.type_text("prism needle").unwrap();
            let wait_for = |label| {
                (0..85).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(
                wait_for("Open matching line 64 in src/search-notes.txt"),
                "real matched line must be selectable"
            );
            assert!(
                sim.focus("Open matching line 68 in src/search-notes.txt")
                    .is_err()
            );
            sim.press(Code::Enter).unwrap();
            assert!(
                wait_for("Edit file: src/search-notes.txt"),
                "file pane must open the real match"
            );
        });
        let window = app.active_window_ids()[0];
        let (paint, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        let yellow = Color::rgba(254, 249, 195, 255);
        use incular::rendering::{Brush, PaintCommand};
        let highlighted = |commands: &[PaintCommand]| {
            commands.windows(2).find_map(|pair| match pair {
                [
                    PaintCommand::PushTransform { transform },
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    },
                ] if *color == yellow => {
                    Some((transform.transform_point(Offset::ZERO), rrect.rect.size))
                }
                _ => None,
            })
        };
        let (point, wrapped) =
            highlighted(paint.expanded().commands()).expect("highlight is painted");
        let font = TextStyle::new()
            .font_family("Liberation Mono")
            .font_size(13.0)
            .line_height_absolute(20.0);
        let expected: Vec<u16> = incular::text::TextEngine::with_shared(|engine| {
            engine
                .layout("The Prism Needle", &font, None, TextAlign::Start)
                .lines[0]
                .runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
                .collect()
        });
        let actual_row = |commands: &[PaintCommand], highlight: Offset, size: Size| {
            let mut translations = vec![Offset::ZERO];
            for command in commands {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        translations.push(
                            *translations.last().unwrap() + transform.transform_point(Offset::ZERO),
                        );
                    }
                    PaintCommand::PopTransform => {
                        translations.pop();
                    }
                    PaintCommand::GlyphRun { run, .. } if run.font_size == 13.0 => {
                        let position = run.origin + *translations.last().unwrap();
                        if (highlight.x..highlight.x + size.width).contains(&position.x)
                            && (highlight.y..highlight.y + size.height).contains(&position.y)
                            && run
                                .glyphs
                                .iter()
                                .map(|glyph| glyph.id)
                                .take(expected.len())
                                .eq(expected.iter().copied())
                        {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            false
        };
        assert!(
            (80.0..760.0).contains(&point.y),
            "highlight {point:?} must be in view"
        );
        assert!(
            actual_row(paint.expanded().commands(), point, wrapped),
            "wrapped highlight must cover the actual matched glyphs, not just a guessed row"
        );
        assert_eq!(
            wrapped,
            Size::new(277.0, 40.0),
            "source uses the 540px pane minus its 1px border, 256px explorer, and 6px scroll lane"
        );
        interact(&mut app, |sim| {
            sim.click("Disable word wrap").unwrap();
            sim.focus("Enable word wrap").unwrap();
        });
        let (paint, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        let (point, unwrapped) =
            highlighted(paint.expanded().commands()).expect("unwrapped match is painted");
        assert!((80.0..760.0).contains(&point.y));
        assert_eq!(unwrapped, Size::new(277.0, 20.0));
        assert!(
            actual_row(paint.expanded().commands(), point, unwrapped),
            "unwrapped highlight must still cover the actual matched glyphs"
        );
        interact(&mut app, |sim| {
            sim.click("Close file preview").unwrap();
            assert!(sim.focus("Edit file: src/search-notes.txt").is_err());
        });
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn png_file_preview_renders_real_pixels_and_keeps_its_zoom_controls() {
        use incular::rendering::PaintCommand;
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let mut bytes = Vec::new();
        let pixels = [181, 29, 89, 255].repeat(32 * 16);
        {
            let mut png = png::Encoder::new(&mut bytes, 32, 16);
            png.set_color(png::ColorType::Rgba);
            png.set_depth(png::BitDepth::Eight);
            png.write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        let path = root.join("letterbox.png");
        fs::write(&path, &bytes).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Picture Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("letterbox").unwrap();
            let wait_for = |label| {
                (0..70).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait_for("Open file: letterbox.png"));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for("Image preview: letterbox.png"));
            sim.focus("32 × 16").unwrap();
            sim.focus("100%").unwrap();
            sim.click("Zoom in").unwrap();
            sim.focus("125%").unwrap();
            sim.click("Zoom out").unwrap();
            sim.focus("100%").unwrap();
            sim.click("Fit image").unwrap();
            sim.focus("100%").unwrap();
        });
        let window = app.active_window_ids()[0];
        let (list, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                Instant::now(),
            )
            .unwrap()
            .unwrap();
        assert!(
            incular::rendering::expand_pictures(list.commands()).any(|command| matches!(
                command, PaintCommand::Image { image, destination, .. }
                    if image.decoded().pixels().as_ref() == pixels.as_slice()
                    && destination.size == Size::new(32.0, 16.0)
            ))
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn local_media_pane_paints_jpeg_and_plays_distinct_gif_and_webp_frames() {
        use incular::rendering::PaintCommand;
        use std::time::Instant;
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let bytes = include_bytes!("../assets/test-media/fixture.jpg");
        let motion = include_bytes!("../assets/test-media/fixture-motion.webp");
        fs::write(root.join("picture.jpeg"), bytes).unwrap();
        fs::write(root.join("motion.webp"), motion).unwrap();
        let gif = include_bytes!("../assets/test-media/fixture-motion.gif");
        fs::write(root.join("motion.gif"), gif).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Media Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        fn open(sim: Simulation, name: &'static str) {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text(name).unwrap();
            let wait = |label: String| {
                (0..90).any(|_| {
                    if sim.focus(label.as_str()).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait(format!("Open file: {name}")));
            sim.press(Code::Enter).unwrap();
            assert!(wait(format!("Image preview: {name}")));
            sim.focus("12 × 8").unwrap();
        }

        let window = app.primary_window();
        let viewport = Constraints::tight(Size::new(1280.0, 800.0));
        let colors = |app: &mut Application| -> Vec<[u8; 4]> {
            app.process_runtime_work_at(Instant::now());
            let frame = app
                .run_window_frame_at(window, viewport, Instant::now())
                .unwrap()
                .unwrap()
                .0;
            incular::rendering::expand_pictures(frame.commands())
                .filter_map(|command| match command {
                    PaintCommand::Image {
                        image, destination, ..
                    } if destination.size == Size::new(12.0, 8.0) => {
                        Some(image.decoded().pixels()[..4].try_into().unwrap())
                    }
                    _ => None,
                })
                .collect()
        };
        interact(&mut app, |sim| open(sim, "picture.jpeg"));
        assert!(colors(&mut app).iter().any(|sample| {
            sample
                .iter()
                .zip([180u8, 32, 90, 255])
                .all(|(&actual, reference)| actual.abs_diff(reference) <= 5)
        }));
        for name in ["motion.webp", "motion.gif"] {
            interact(&mut app, |sim| open(sim, name));
            let start = Instant::now();
            let mut frames = std::collections::BTreeSet::new();
            while start.elapsed() < Duration::from_millis(1200) {
                frames.extend(colors(&mut app));
                if frames.contains(&[180, 32, 90, 255]) && frames.contains(&[40, 118, 210, 255]) {
                    break;
                }
                thread::sleep(Duration::from_millis(11));
            }
            assert!(frames.contains(&[180, 32, 90, 255]), "{name}: {frames:?}");
            assert!(frames.contains(&[40, 118, 210, 255]), "{name}: {frames:?}");
        }
        assert_eq!(fs::read(root.join("picture.jpeg")).unwrap(), bytes);
        assert_eq!(fs::read(root.join("motion.webp")).unwrap(), motion);
        assert_eq!(fs::read(root.join("motion.gif")).unwrap(), gif);
    }

    #[test]
    fn right_panel_close_shortcut_closes_remapped_review_without_closing_the_thread() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("Tabbed Review Fixture");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), b"ref: refs/heads/fixture\n").unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        fs::write(
            profile.keybinding_config_path(),
            br#"[{"command":"rightPanel.close","key":"mod+f8","when":"isDesktop"}]"#,
        )
        .unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Right panel shortcut fixture".into(),
                reply: "Keep this conversation.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application_with_services(
            Some(state),
            Some(tmp.0.clone()),
            "Fixture".into(),
            clone_runner::clone_https,
            branch_lookup::Lookup::with_probe(|_| None),
            Some(diff_panel::ReviewServices::default()),
        )
        .unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let chord = |key, code| {
                sim.key_down(primary).unwrap();
                sim.press_key(key, code).unwrap();
                sim.key_up(primary).unwrap();
            };
            let close = || chord(KeyboardKey::Named(NamedKey::F8), Code::F8);
            let wait_for = |label: &str| {
                assert!(
                    (0..100).any(|_| {
                        if sim.focus(label).is_ok() {
                            true
                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(8));
                            false
                        }
                    }),
                    "surface not ready: {label}"
                );
            };
            close();
            sim.click("Open thread: Right panel shortcut fixture")
                .unwrap();
            chord(KeyboardKey::Character("d".into()), Code::KeyD);
            wait_for("Close diff");
            chord(KeyboardKey::Character("w".into()), Code::KeyW);
            wait_for("Close diff");
            close();
            assert!(sim.focus("Close diff").is_err());
            close();
            wait_for("Keep this conversation.");
        });
    }

    #[test]
    fn review_maximize_takes_the_chat_column_and_restores_it_from_the_bound_command() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("Review maximize fixture");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), b"ref: refs/heads/fixture\n").unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        fs::write(
            profile.keybinding_config_path(),
            br#"[{"command":"rightPanel.toggleMaximized","key":"mod+f8","when":"isDesktop"}]"#,
        )
        .unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Review expands".into(),
                reply: "Preserve this chat body.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application_with_services(
            Some(state),
            Some(tmp.0.clone()),
            "Fixture".into(),
            clone_runner::clone_https,
            branch_lookup::Lookup::with_probe(|_| None),
            Some(diff_panel::ReviewServices::default()),
        )
        .unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let chord = |key, code| {
                sim.key_down(primary).unwrap();
                sim.press_key(key, code).unwrap();
                sim.key_up(primary).unwrap();
            };
            let restore = || chord(KeyboardKey::Named(NamedKey::F8), Code::F8);
            let wait_for = |label: &str| {
                assert!(
                    (0..100).any(|_| {
                        if sim.focus(label).is_ok() {
                            true
                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(8));
                            false
                        }
                    }),
                    "surface not ready: {label}"
                );
            };
            wait_for("Open thread: Review expands");
            sim.click("Open thread: Review expands").unwrap();
            wait_for("Preserve this chat body.");
            restore();
            assert!(sim.focus("Restore panel size").is_err());
            chord(KeyboardKey::Character("d".into()), Code::KeyD);
            wait_for("Maximize panel");
            sim.click("Maximize panel").unwrap();
            wait_for("Restore panel size");
            assert!(sim.focus("Preserve this chat body.").is_err());
            restore();
            wait_for("Maximize panel");
            wait_for("Preserve this chat body.");

            restore();
            wait_for("Restore panel size");
            chord(KeyboardKey::Character("f".into()), Code::KeyF);
            wait_for("Search diff");
            let toggle = || {
                sim.key_down(Code::AltLeft).unwrap();
                chord(KeyboardKey::Character("b".into()), Code::KeyB);
                sim.key_up(Code::AltLeft).unwrap();
            };
            toggle();
            wait_for("Preserve this chat body.");
            assert!(sim.focus("Search diff").is_err());
            chord(KeyboardKey::Character("w".into()), Code::KeyW);
            chord(KeyboardKey::Character("f".into()), Code::KeyF);
            wait_for("Find in thread");
            sim.press_key(KeyboardKey::Named(NamedKey::Escape), Code::Escape)
                .unwrap();
            toggle();
            wait_for("Maximize panel");
            wait_for("Search diff");
            restore();
            wait_for("Restore panel size");
            sim.click("Close diff").unwrap();
            wait_for("Preserve this chat body.");
            assert!(sim.focus("Restore panel size").is_err());
            chord(KeyboardKey::Character("d".into()), Code::KeyD);
            wait_for("Restore panel size");
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mounted_empty_launcher_paints_the_reference_split_background() {
        use incular::core::Transform;
        use incular::rendering::{Brush, PaintCommand};

        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("launcher-project");
        fs::create_dir(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Painted launcher fixture".into(),
                reply: "A saved chat beside the launcher.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Open thread: Painted launcher fixture").unwrap();
            sim.focus("A saved chat beside the launcher.").unwrap();
        });
        let window = app.primary_window();
        let fills = |app: &mut Application| {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut pane = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                let (rect, color) = match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                        continue;
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                        continue;
                    }
                    PaintCommand::Rect { rect, color } => (*rect, *color),
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } => (rrect.rect, *color),
                    _ => continue,
                };
                let origin = transforms.last().unwrap().transform_point(rect.origin);
                if origin.x >= 739.0 && rect.size.width == 540.0 && rect.size.height >= 740.0 {
                    pane.push((origin, color));
                }
            }
            pane
        };
        assert!(
            fills(&mut app).is_empty(),
            "closed launcher has no split fill"
        );
        let toggle = |sim: Simulation| {
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
        };
        interact(&mut app, toggle);
        let painted = fills(&mut app);
        assert_eq!(
            painted.len(),
            1,
            "open launcher fills the whole split: {painted:?}"
        );
        assert_eq!(painted[0].0.x, 740.0);
        assert_eq!(painted[0].1, Color::rgba(252, 252, 252, 255));

        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            const REASON: &str = "Available for Git repositories.";
            let semantics = runtime.tree().semantics();
            let mut pending = semantics.roots().to_vec();
            let mut disabled_row = None;
            let mut reason = None;
            while let Some(id) = pending.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if node.role == SemanticRole::Button && node.label.as_deref() == Some("Diff") {
                    assert!(!node.state.enabled);
                    disabled_row = Some(node.bounds);
                }
                if node.state.tooltip.as_deref() == Some(REASON) {
                    reason = Some(node.bounds);
                }
                pending.extend(node.children.iter().copied());
            }
            send.send((disabled_row, reason)).unwrap();
        });
        app.process_runtime_work();
        let (disabled_row, reason) = receive.try_recv().unwrap();
        let row = disabled_row.expect("disabled Diff remains available to assistive technology");
        assert_eq!(
            reason,
            Some(row),
            "the explanation is attached to the Diff row"
        );
        let viewport = Size::new(1280.0, 800.0);
        let started = std::time::Instant::now();
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.move_mouse_to(Offset::new(
                row.origin.x + row.size.width * 0.5,
                row.origin.y + row.size.height * 0.5,
            ))
            .unwrap();
        });
        let tooltip = loop {
            let now = std::time::Instant::now();
            app.process_runtime_work_at(now);
            app.run_window_frame_at(window, Constraints::tight(viewport), now)
                .unwrap();
            if let Some(surface) = app
                .transient_surfaces(window)
                .into_iter()
                .find(|surface| surface.role == incular::widgets::TransientRole::Tooltip)
            {
                break surface;
            }
            assert!(
                now.duration_since(started) < Duration::from_secs(2),
                "pointer hover did not present the disabled Diff explanation"
            );
            thread::park_timeout(Duration::from_millis(4));
        };
        assert_eq!(tooltip.anchor_rect, row);
        // The transient snapshot covers the overlay. Inspect the actual
        // painted popup, rather than treating that viewport as its bounds.
        let (display, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now() + Duration::from_millis(180),
            )
            .unwrap()
            .unwrap();
        let mut transforms = vec![Transform::IDENTITY];
        let mut popup = None;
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
                } if *color == Color::rgba(255, 255, 255, 255)
                    && rrect.radii.top_left == 6.0
                    && rrect.rect.size.height >= 17.0
                    && rrect.rect.size.height <= 29.0
                    && rrect.rect.size.width > 100.0 =>
                {
                    let origin = transforms
                        .last()
                        .unwrap()
                        .transform_point(rrect.rect.origin);
                    if origin.x > row.origin.x && origin.x < row.origin.x + row.size.width {
                        popup = Some((origin, rrect.rect.size));
                    }
                }
                _ => {}
            }
        }
        let (origin, size) = popup.expect("the hover hint painted a white rounded popup");
        assert!(
            // The native display list can snap a half-pixel paint edge.
            (origin.y + size.height - (row.origin.y - 4.0)).abs() <= 0.5,
            "paint popup origin {origin:?} size {size:?}; row {row:?}"
        );
        assert!((origin.x + size.width * 0.5 - (row.origin.x + row.size.width * 0.5)).abs() < 0.2);

        interact(&mut app, toggle);
        assert!(
            fills(&mut app).is_empty(),
            "hidden launcher has no split fill"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn launcher_root_files_puts_search_and_tree_directly_below_the_split_header() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("Launcher files fixture");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("root-entry.txt"), "root file control").unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Launcher geometry fixture".into(),
                reply: "Saved chat next to Files.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Open thread: Launcher geometry fixture").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open workspace file: root-entry.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
        });
        let search_ink = |app: &mut Application| {
            let (display, _) = app
                .run_window_frame_at(
                    app.primary_window(),
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut borders = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::Border { rrect, border }
                        if matches!(
                            border.color,
                            Color {
                                red: 27,
                                green: 78,
                                blue: 216,
                                ..
                            }
                        ) =>
                    {
                        let origin = transforms
                            .last()
                            .unwrap()
                            .transform_point(rrect.rect.origin);
                        if origin.x >= 740.0 && origin.y >= 40.0 && origin.y < 75.0 {
                            borders.push((
                                origin,
                                rrect.rect.size.height,
                                border.width,
                                border.color.alpha,
                            ));
                        }
                    }
                    _ => {}
                }
            }
            borders
        };
        assert!(search_ink(&mut app).is_empty());
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click_at(Offset::new(815.0, 58.0)).unwrap();
        });
        let ring = search_ink(&mut app);
        assert_eq!(ring.len(), 2, "{ring:?}");
        assert!(
            ring.iter()
                .any(|(_, height, width, alpha)| (*height, *width, *alpha) == (28.0, 1.0, 255)),
            "{ring:?}"
        );
        assert!(
            ring.iter()
                .any(|(_, height, width, alpha)| (*height, *width, *alpha) == (26.0, 3.0, 61)),
            "{ring:?}"
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press(Code::Escape).unwrap();
        });
        assert!(search_ink(&mut app).is_empty());
        // Native screenshot probe uses this coordinate in the same root-only
        // tab strip. Calibrate it against actual hit testing, not just labels.
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Files").is_err());
            sim.click_at(Offset::new(823.0, 20.0)).unwrap();
            sim.focus("Files").unwrap();
        });
        use incular::rendering::{ColorFilter, ImageFilter};
        let reference_filter = ImageFilter::compose(
            ImageFilter::color(ColorFilter::saturation(1.14)),
            ImageFilter::blur(12.0, 12.0),
        );
        let add_glass = |app: &mut Application| {
            let (display, _) = app
                .run_window_frame_at(
                    app.primary_window(),
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            incular::rendering::expand_pictures(display.commands())
                .filter_map(|command| match command {
                    PaintCommand::PushBackdropFilter {
                        enabled: true,
                        bounds,
                        effect,
                        ..
                    } if effect.image_filter.as_deref() == Some(&reference_filter) => {
                        Some(bounds.size)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(add_glass(&mut app), vec![Size::new(160.0, 94.0)]);
        // The popup's action is also exposed where it paints, not at the
        // trigger or in its original pre-overlay local coordinates.
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let rows: Vec<_> = semantics
                .iter()
                .filter(|(_, node)| {
                    node.role == SemanticRole::Button && node.label.as_deref() == Some("Files")
                })
                .map(|(_, node)| node.bounds)
                .collect();
            send.send(rows).unwrap();
        });
        app.process_runtime_work();
        let accessible_rows = receive.try_recv().unwrap();
        assert_eq!(accessible_rows.len(), 1, "{accessible_rows:?}");
        assert!(
            accessible_rows[0].contains(Offset::new(900.0, 85.0)),
            "{accessible_rows:?}"
        );
        assert!(!accessible_rows[0].contains(Offset::new(823.0, 20.0)));
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let disabled = semantics
                .iter()
                .find(|(_, node)| {
                    node.label.as_deref() == Some("Diff")
                        && !node.state.enabled
                        && !node
                            .actions
                            .contains(&incular::semantics::SemanticActionKind::Activate)
                })
                .map(|(_, node)| node.bounds);
            let reason = semantics
                .iter()
                .find(|(_, node)| {
                    node.state.tooltip.as_deref()
                        == Some("Diff is only available for server threads in Git repositories.")
                })
                .map(|(_, node)| node.bounds);
            send.send((disabled, reason)).unwrap();
        });
        app.process_runtime_work();
        let (disabled, reason) = receive.try_recv().unwrap();
        let disabled = disabled.expect("non-Git Diff row is disabled");
        assert_eq!(reason, Some(disabled));
        assert!(disabled.contains(Offset::new(900.0, 114.0)));
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press_key(KeyboardKey::Character("d".into()), Code::KeyD)
                .unwrap();
            sim.move_mouse_to(Offset::new(900.0, 114.0)).unwrap();
        });
        let started = std::time::Instant::now();
        let window = app.primary_window();
        loop {
            let now = std::time::Instant::now();
            app.process_runtime_work_at(now);
            app.run_window_frame_at(window, Constraints::tight(viewport), now)
                .unwrap();
            if let Some(tooltip) = app
                .transient_surfaces(window)
                .into_iter()
                .find(|surface| surface.role == incular::widgets::TransientRole::Tooltip)
            {
                assert_eq!(tooltip.anchor_rect, disabled);
                break;
            }
            assert!(
                now.duration_since(started) < Duration::from_secs(2),
                "hovering the disabled Add Diff row did not display its reason"
            );
            thread::park_timeout(Duration::from_millis(4));
        }
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click_at(Offset::new(900.0, 114.0)).unwrap();
        });
        assert_eq!(add_glass(&mut app), vec![Size::new(160.0, 94.0)]);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Files").is_err());
            sim.move_mouse_to(Offset::new(690.0, 310.0)).unwrap();
        });
        assert!(add_glass(&mut app).is_empty());
        let trigger_ring = |app: &mut Application| {
            let (display, _) = app
                .run_window_frame_at(
                    app.primary_window(),
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            incular::rendering::expand_pictures(display.commands()).any(|command| match command {
                PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                    false
                }
                PaintCommand::PopTransform => {
                    transforms.pop();
                    false
                }
                PaintCommand::Border { rrect, border }
                    if rrect.rect.size == Size::new(20.0, 20.0)
                        && border.width == 2.0
                        && border.color == Color::rgba(27, 78, 216, 255) =>
                {
                    let origin = transforms
                        .last()
                        .unwrap()
                        .transform_point(rrect.rect.origin);
                    origin.x >= 811.0 && origin.x <= 823.0 && origin.y == 10.0
                }
                _ => false,
            })
        };
        assert!(
            trigger_ring(&mut app),
            "Escape restores visible focus to plus"
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press(Code::Enter).unwrap();
        });
        assert_eq!(add_glass(&mut app), vec![Size::new(160.0, 94.0)]);
        assert!(
            !trigger_ring(&mut app),
            "focused popup does not leave the plus ring on"
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press(Code::Escape).unwrap();
        });
        assert!(trigger_ring(&mut app));
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click_at(Offset::new(815.0, 58.0)).unwrap();
        });
        assert!(
            !trigger_ring(&mut app),
            "clicking search releases plus focus"
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.press(Code::Escape).unwrap();
        });

        let window = app.primary_window();
        let (display, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        use incular::{
            core::Transform,
            rendering::{Brush, PaintCommand},
        };
        let mut transforms = vec![Transform::IDENTITY];
        let mut tab_paint = Vec::new();
        for command in incular::rendering::expand_pictures(display.commands()) {
            match command {
                PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform))
                }
                PaintCommand::PopTransform => {
                    transforms.pop();
                }
                PaintCommand::RRect {
                    rrect,
                    brush: Brush::Solid(color),
                } if *color == Color::rgba(244, 244, 245, 255)
                    && rrect.rect.size.height >= 23.5
                    && rrect.rect.size.height <= 24.5 =>
                {
                    let origin = transforms
                        .last()
                        .unwrap()
                        .transform_point(rrect.rect.origin);
                    if origin.x >= 740.0 && origin.y < 40.0 {
                        tab_paint.push((origin, rrect.rect.size));
                    }
                }
                _ => {}
            }
        }
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut pending = tree.roots().to_vec();
            let mut search = None;
            let mut refresh = None;
            let mut first_file = None;
            let mut files_tab = None;
            let mut crumb = false;
            while let Some(id) = pending.pop() {
                let Some(node) = tree.node(id) else { continue };
                if node.bounds.origin.x >= 740.0 {
                    match node.label.as_deref() {
                        Some("Search Launcher files fixture files") => search = Some(node.bounds),
                        Some("Refresh workspace files") => refresh = Some(node.bounds),
                        Some("Open workspace file: root-entry.txt") => {
                            first_file = Some(node.bounds)
                        }
                        Some("Files tab") => files_tab = Some(node.bounds),
                        Some("Launcher files fixture") => crumb = true,
                        _ => {}
                    }
                    crumb |= node.state.tooltip.as_deref() == Some("Launcher files fixture");
                }
                pending.extend(node.children.iter().copied());
            }
            send.send((search, refresh, first_file, files_tab, crumb))
                .unwrap();
        });
        app.process_runtime_work();
        let (search, refresh, first_file, files_tab, crumb) = receive.try_recv().unwrap();
        let tab = files_tab.expect("the root Files tab remains operable");
        assert_eq!(tab_paint, vec![(tab.origin, tab.size)]);
        assert_eq!(tab.origin, Offset::new(749.0, 8.0));
        assert_eq!(tab.size.height, 24.0);
        assert!(
            (55.0..=61.0).contains(&tab.size.width),
            "Files tab: {tab:?}"
        );
        assert!(
            !crumb,
            "the root Files surface should not have a preview breadcrumb"
        );
        let search = search.unwrap();
        let refresh = refresh.unwrap();
        let first_file = first_file.unwrap();
        assert!(
            (search.origin.y + search.size.height * 0.5 - 58.0).abs() <= 2.0,
            "Files search: {search:?}"
        );
        assert!(
            (refresh.origin.y + refresh.size.height * 0.5 - 58.0).abs() <= 2.0,
            "Files refresh: {refresh:?}"
        );
        assert!(
            (first_file.origin.y + first_file.size.height * 0.5 - 92.0).abs() <= 4.0,
            "first explorer entry: {first_file:?}"
        );

        let close_glyph = |app: &mut Application| {
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut icons = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::StrokePath { path, .. } => {
                        if let Some(bounds) = path.bounds() {
                            let center = transforms.last().unwrap().transform_point(
                                bounds.origin
                                    + Offset::new(
                                        bounds.size.width * 0.5,
                                        bounds.size.height * 0.5,
                                    ),
                            );
                            if (755.0..771.0).contains(&center.x)
                                && (12.0..28.0).contains(&center.y)
                            {
                                icons.push(path.bez_path().clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(
                icons.len(),
                1,
                "only the root tab icon occupies its close slot"
            );
            icons.pop().unwrap()
        };
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(690.0, 310.0)).unwrap();
        });
        let normal_glyph = close_glyph(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            // Hover over the label, outside the distinct icon slot.
            sim.move_mouse_to(Offset::new(777.0, 20.0)).unwrap();
        });
        let close_mark = close_glyph(&mut app);
        assert_ne!(
            close_mark, normal_glyph,
            "title hover changes the close slot glyph"
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(690.0, 310.0)).unwrap();
        });
        assert_eq!(close_glyph(&mut app), normal_glyph);

        // The icon slot closes Files without touching the chat. Opening a
        // regular file afterwards follows T3's rule: replace the standalone explorer.
        interact_with_frames(&mut app, viewport, |sim| {
            sim.focus("Show files").unwrap();
            sim.move_mouse_to(Offset::new(777.0, 20.0)).unwrap();
            sim.click("Close Files").unwrap();
            assert!(sim.focus("Show files").is_err());
            sim.focus("Saved chat next to Files.").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            assert!((0..100).any(|_| {
                if sim.click("Open workspace file: root-entry.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
            sim.focus("Show file: root-entry.txt").unwrap();
            assert!(sim.focus("Show files").is_err());
            sim.click("Add panel surface").unwrap();
            sim.click("Files").unwrap();
            sim.focus("Show files").unwrap();
            sim.focus("Show file: root-entry.txt").unwrap();
            assert!(sim.focus("Files").is_err());
            // Close only the inactive root, leaving the regular file selected.
            sim.click("Show file: root-entry.txt").unwrap();
            sim.click("Close Files").unwrap();
            assert!(sim.focus("Show files").is_err());
            sim.focus("Show file: root-entry.txt").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.focus("Files").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Files").is_err());
            assert!(sim.focus("Show files").is_err());
            sim.click("Add panel surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.focus("Show files").unwrap();
            sim.focus("Show file: root-entry.txt").unwrap();
        });
        // The root Files tab is selected and the regular file remains to
        // its left. A genuine middle-button tap on that inactive tab must
        // close only it; right click is not the same input.
        use incular::core::{
            InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata,
            SECONDARY_POINTER_BUTTON, TERTIARY_POINTER_BUTTON,
        };
        use incular::platform::PlatformEvent;
        let position = |app: &mut Application, label: &'static str| {
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let tab = runtime.tree().semantics().iter().find_map(|(_, node)| {
                    (node.label.as_deref() == Some(label)).then_some(node.bounds)
                });
                send.send(tab.unwrap()).unwrap();
            });
            app.process_runtime_work();
            let tab = receive.try_recv().unwrap();
            Offset::new(
                tab.origin.x + tab.size.width * 0.5,
                tab.origin.y + tab.size.height * 0.5,
            )
        };
        let window = app.primary_window();
        let click = |app: &mut Application, position, button| {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::PointerWithMetadata {
                        pointer: 0,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        buttons: if phase == PointerPhase::Down {
                            button
                        } else {
                            0
                        },
                        button: Some(button),
                        sample: PointerSampleMetadata::default(),
                        phase,
                        position,
                    }),
                ));
            }
        };
        let root_tab = position(&mut app, "Show files");
        click(&mut app, root_tab, TERTIARY_POINTER_BUTTON);
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Show files").is_err());
            sim.focus("Edit file: root-entry.txt").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.click("Files").unwrap();
        });
        let file_tab = position(&mut app, "Show file: root-entry.txt");
        // The regular file is the left tab and Files is now selected.
        // Hovering its title must still reveal the separate X.
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.move_mouse_to(file_tab).unwrap();
        });
        assert_eq!(close_glyph(&mut app), close_mark);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Close file tab: root-entry.txt").unwrap();
            assert!(sim.focus("Show file: root-entry.txt").is_err());
            sim.focus("Show files").unwrap();
            sim.focus("Saved chat next to Files.").unwrap();
            sim.click("Open workspace file: root-entry.txt").unwrap();
            sim.focus("Show file: root-entry.txt").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.click("Files").unwrap();
        });
        let file_tab = position(&mut app, "Show file: root-entry.txt");
        click(&mut app, file_tab, SECONDARY_POINTER_BUTTON);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.focus("Show file: root-entry.txt").unwrap();
            sim.click("Copy path").unwrap();
            assert!(sim.focus("Copy path").is_err());
            sim.focus("Show files").unwrap();
        });
        use incular::platform::{TransferFormat, TransferReadRequest};
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let data = runtime
                .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                .unwrap();
            send.send(data.plain_text_value().unwrap().unwrap().to_string())
                .unwrap();
        });
        app.process_runtime_work();
        assert_eq!(receive.try_recv().unwrap(), "root-entry.txt");
        click(&mut app, file_tab, SECONDARY_POINTER_BUTTON);
        interact_with_frames(&mut app, viewport, |sim| {
            // Actual keyboard selection, not the simulation's semantic
            // click helper. The fourth enabled entry is Close to the right.
            sim.press(Code::Home).unwrap();
            for _ in 0..3 {
                sim.press(Code::ArrowDown).unwrap();
            }
            sim.press(Code::Enter).unwrap();
            assert!(sim.focus("Show files").is_err());
            sim.focus("Edit file: root-entry.txt").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.click("Files").unwrap();
        });
        let root_tab = position(&mut app, "Show files");
        click(&mut app, root_tab, SECONDARY_POINTER_BUTTON);
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Copy path").is_err());
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Close all").is_err());
        });
        let file_tab = position(&mut app, "Show file: root-entry.txt");
        click(&mut app, file_tab, TERTIARY_POINTER_BUTTON);
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Show file: root-entry.txt").is_err());
            sim.focus("Show files").unwrap();
            sim.focus("Saved chat next to Files.").unwrap();
        });
        assert_eq!(
            fs::read(root.join("root-entry.txt")).unwrap(),
            b"root file control"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn git_add_diff_restores_the_remembered_base_and_keeps_the_file_tab() {
        use butler::diff_selection::DiffSelection;
        use butler::workspace_branch::{ComparisonRef, ComparisonRefs};
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("mixed-project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("review-note.txt"), b"The original file").unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(&root)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args([
                    "-c",
                    "user.name=Butler Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        fs::write(root.join("workspace-note.txt"), "A second unmodified file").unwrap();
        git(&["init", "-q", "-b", "current"]);
        git(&["add", "--", "review-note.txt", "workspace-note.txt"]);
        git(&["commit", "-qm", "Disposable review seed"]);
        git(&["branch", "stable"]);
        git(&["branch", "main"]);
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        let thread = uuid::Uuid::new_v4();
        let mut selection = profile.diff_selections().unwrap();
        selection.select_base_ref(thread, Some("refs/heads/stable"));
        selection.select_uncommitted(thread);
        profile.save_diff_selections(&selection).unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: thread,
                workspace: Workspace::Local(project.root),
                prompt: "Mixed review fixture".into(),
                reply: "Saved chat next to the file.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let second_thread = uuid::Uuid::new_v4();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: second_thread,
                workspace: Workspace::Local(root.clone()),
                prompt: "Independent review fixture".into(),
                reply: "Independent saved conversation.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application_with_services(
            Some(state.clone()),
            Some(tmp.0.clone()),
            "Offline mixed review".into(),
            clone_runner::clone_https,
            branch_lookup::Lookup::with_probe(|root| {
                root.ends_with("mixed-project").then(|| "current".into())
            }),
            Some(diff_panel::ReviewServices {
                comparison_refs: std::sync::Arc::new(|_| {
                    Some(ComparisonRefs {
                        head: "current".into(),
                        automatic: Some("main".into()),
                        local: vec![
                            ComparisonRef {
                                name: "main".into(),
                                full: "refs/heads/main".into(),
                                remote: None,
                            },
                            ComparisonRef {
                                name: "stable".into(),
                                full: "refs/heads/stable".into(),
                                remote: None,
                            },
                        ],
                        remote: vec![],
                    })
                }),
                ..Default::default()
            }),
        )
        .unwrap();
        // File bytes arrive from the real workspace loader independently
        // of tab insertion. Await the editor rather than racing pending I/O.
        fn await_editor(sim: &Simulation, label: &str) {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if sim.focus(label).is_ok() {
                    return;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "file editor never appeared: {label}"
                );
                thread::park_timeout(Duration::from_millis(8));
            }
        }
        fn choose_from_add(
            sim: &Simulation,
            frames: &std::sync::atomic::AtomicU64,
            letter: &str,
            key: Code,
        ) {
            use std::sync::atomic::Ordering;
            sim.click("Add panel surface").unwrap();
            // The headless fixture can send its key in the same UI wake as
            // the synthetic click. Observe a completed mount first so the
            // popup owns keyboard focus; do not focus a row or retry input.
            let after_click = frames.load(Ordering::Acquire);
            let deadline = std::time::Instant::now() + Duration::from_secs(1);
            while frames.load(Ordering::Acquire) <= after_click {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Add menu did not get a fixture frame"
                );
                thread::park_timeout(Duration::from_millis(2));
            }
            sim.press_key(KeyboardKey::Character(letter.into()), key)
                .unwrap();
        }
        let viewport = Size::new(1280.0, 800.0);
        let first_profile = profile.clone();
        interact_with_observed_frames(&mut app, viewport, move |sim, frames| {
            sim.click("Open thread: Mixed review fixture").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            assert!((0..100).any(|_| {
                if sim.click("Open workspace file: review-note.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
            sim.focus("Show file: review-note.txt").unwrap();
            choose_from_add(&sim, &frames, "d", Code::KeyD);
            sim.focus("Show Diff tab").unwrap();
            sim.focus("Show file: review-note.txt").unwrap();
            assert_eq!(
                first_profile.diff_selections().unwrap().selected(thread),
                DiffSelection::Changes {
                    base_ref: Some("refs/heads/stable".into())
                }
            );
            sim.click("Show file: review-note.txt").unwrap();
            assert!(sim.focus("Close diff").is_err());
            sim.focus("Show Diff tab").unwrap();
            await_editor(&sim, "Edit file: review-note.txt");
            sim.click("Close Diff tab").unwrap();
            assert!(sim.focus("Show Diff tab").is_err());
            await_editor(&sim, "Edit file: review-note.txt");
            choose_from_add(&sim, &frames, "d", Code::KeyD);
            sim.focus("Show Diff tab").unwrap();
            assert!(sim.focus("Close diff").is_err());
            sim.focus("Close Diff tab").unwrap();
            sim.press(Code::Enter).unwrap();
            assert!(sim.focus("Show Diff tab").is_err());
            await_editor(&sim, "Edit file: review-note.txt");
            sim.focus("Saved chat next to the file.").unwrap();
            choose_from_add(&sim, &frames, "d", Code::KeyD);
            sim.focus("Show Diff tab")
                .expect("third Add/D opens Diff before selecting the file");
            sim.click("Show file: review-note.txt").unwrap();
        });
        use incular::platform::PlatformEvent;
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let bounds = runtime.tree().semantics().iter().find_map(|(_, node)| {
                (node.label.as_deref() == Some("Show Diff tab")).then_some(node.bounds)
            });
            send.send(bounds.unwrap()).unwrap();
        });
        app.process_runtime_work();
        let bounds = receive.try_recv().unwrap();
        let position = Offset::new(
            bounds.origin.x + bounds.size.width * 0.5,
            bounds.origin.y + bounds.size.height * 0.5,
        );
        let window = app.primary_window();
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 1,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Down {
                        TERTIARY_POINTER_BUTTON
                    } else {
                        0
                    },
                    button: Some(TERTIARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position,
                }),
            ));
        }
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Show Diff tab").is_err());
            await_editor(&sim, "Edit file: review-note.txt");
            sim.focus("Saved chat next to the file.").unwrap();
        });
        interact_with_observed_frames(&mut app, viewport, move |sim, frames| {
            choose_from_add(&sim, &frames, "d", Code::KeyD);
            sim.click("Diff scope: Changes").unwrap();
            sim.click("Uncommitted").unwrap();
            choose_from_add(&sim, &frames, "f", Code::KeyF);
            assert!((0..100).any(|_| {
                if sim.click("Open workspace file: workspace-note.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
            await_editor(&sim, "Edit file: workspace-note.txt");
            assert_eq!(
                profile.diff_selections().unwrap().selected(thread),
                DiffSelection::Uncommitted
            );
            sim.click("Show Diff tab").unwrap();
            assert_eq!(
                profile.diff_selections().unwrap().selected(thread),
                DiffSelection::Uncommitted
            );
            sim.click("Show file: workspace-note.txt").unwrap();
            choose_from_add(&sim, &frames, "d", Code::KeyD);
            assert_eq!(
                profile.diff_selections().unwrap().selected(thread),
                DiffSelection::Changes {
                    base_ref: Some("refs/heads/stable".into())
                }
            );
            // The fallback must come from the tab to the right, not whichever
            // preview happened to be foremost before activating Diff.
            sim.click("Show file: review-note.txt").unwrap();
            sim.click("Show Diff tab").unwrap();
            sim.click("Diff scope: Changes").unwrap();
            sim.click("Uncommitted").unwrap();

            sim.click("Open thread: Independent review fixture")
                .unwrap();
            assert!(sim.focus("Show Diff tab").is_err());
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.focus("Show files").unwrap();
            choose_from_add(&sim, &frames, "d", Code::KeyD);
            sim.focus("Diff scope: Changes").unwrap();
            sim.focus("Independent saved conversation.").unwrap();
            assert!(sim.focus("Show file: review-note.txt").is_err());

            // Return through history, not Add Diff: the previous branch
            // scope and tab slot must already be there.
            sim.click("Open thread: Mixed review fixture").unwrap();
            sim.focus("Diff scope: Uncommitted").unwrap();
            sim.focus("Show Diff tab").unwrap();
            sim.focus("Saved chat next to the file.").unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let labels = [
                "Show file: review-note.txt",
                "Show Diff tab",
                "Show file: workspace-note.txt",
            ];
            let positions = labels.map(|label| {
                runtime
                    .tree()
                    .semantics()
                    .iter()
                    .find_map(|(_, node)| {
                        (node.label.as_deref() == Some(label)).then_some(node.bounds)
                    })
                    .unwrap()
            });
            send.send(positions).unwrap();
        });
        app.process_runtime_work();
        let [first, diff, last] = receive.try_recv().unwrap();
        assert!(first.origin.x < diff.origin.x && diff.origin.x < last.origin.x);
        let position = Offset::new(
            diff.origin.x + diff.size.width * 0.5,
            diff.origin.y + diff.size.height * 0.5,
        );
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 1,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Down {
                        SECONDARY_POINTER_BUTTON
                    } else {
                        0
                    },
                    button: Some(SECONDARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position,
                }),
            ));
        }
        interact_with_frames(&mut app, viewport, |sim| {
            sim.focus("Close others").unwrap();
            sim.focus("Close to the right").unwrap();
            sim.focus("Close all").unwrap();
            assert!(sim.focus("Copy path").is_err());
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Close all").is_err());
            sim.focus("Show file: review-note.txt").unwrap();
            sim.focus("Show file: workspace-note.txt").unwrap();
            sim.focus("Show Diff tab").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.press_key(KeyboardKey::Character("w".into()), Code::KeyW)
                .unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            assert!(sim.focus("Show Diff tab").is_err());
            await_editor(&sim, "Edit file: workspace-note.txt");
            sim.focus("Saved chat next to the file.").unwrap();
            sim.click("Open thread: Independent review fixture")
                .unwrap();
            sim.focus("Show Diff tab").unwrap();
            sim.focus("Diff scope: Changes").unwrap();
            sim.focus("Independent saved conversation.").unwrap();
            sim.click("Diff scope: Changes").unwrap();
            sim.click("Uncommitted").unwrap();
            sim.click("Open thread: Mixed review fixture").unwrap();
            assert!(sim.focus("Show Diff tab").is_err());
            await_editor(&sim, "Edit file: workspace-note.txt");
        });
        drop(app);
        let mut cold = application(
            Some(state.clone()),
            Some(tmp.0.clone()),
            "Reopened offline review".into(),
        )
        .unwrap();
        interact_with_frames(&mut cold, viewport, |sim| {
            sim.click("Open thread: Independent review fixture")
                .unwrap();
            sim.focus("Show files").unwrap();
            sim.focus("Show Diff tab").unwrap();
            sim.focus("Diff scope: Uncommitted").unwrap();
            sim.focus("Independent saved conversation.").unwrap();
            assert!(sim.focus("Show file: review-note.txt").is_err());
            sim.click("Open thread: Mixed review fixture").unwrap();
            assert!(sim.focus("Show Diff tab").is_err());
            sim.focus("Show file: workspace-note.txt").unwrap();
            await_editor(&sim, "Edit file: workspace-note.txt");
        });
        assert_eq!(
            fs::read(root.join("review-note.txt")).unwrap(),
            b"The original file"
        );
        assert_eq!(
            fs::read(root.join("workspace-note.txt")).unwrap(),
            b"A second unmodified file"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cold_local_thread_right_panels_restore_distinct_files_and_visibility() {
        let temp = Fixture::new();
        let state = temp.0.join("profile");
        let root = temp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("north-note.txt"), "A north file").unwrap();
        fs::write(root.join("south-note.txt"), "A south file").unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        let north = uuid::Uuid::new_v4();
        let south = uuid::Uuid::new_v4();
        for (id, label) in [(north, "North"), (south, "South")] {
            ThreadStore::new(&state)
                .save(&Conversation {
                    id,
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: format!("{label} thread"),
                    reply: format!("{label} saved conversation."),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let viewport = Size::new(1280.0, 800.0);
        let spawn =
            || application(Some(state.clone()), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let mut first = spawn();
        interact_with_frames(&mut first, viewport, |sim| {
            for (label, file) in [("North", "north-note.txt"), ("South", "south-note.txt")] {
                sim.click(&format!("Open thread: {label} thread")).unwrap();
                sim.key_down(Code::ControlLeft).unwrap();
                sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                    .unwrap();
                sim.key_up(Code::ControlLeft).unwrap();
                sim.type_text(file).unwrap();
                assert!((0..100).any(|_| {
                    if sim.focus(&format!("Open file: {file}")).is_ok() {
                        return true;
                    }
                    thread::park_timeout(Duration::from_millis(8));
                    false
                }));
                sim.press(Code::Enter).unwrap();
                sim.focus(&format!("Show file: {file}")).unwrap();
                if label == "North" {
                    sim.click("Maximize panel").unwrap();
                    sim.focus("Restore panel size").unwrap();
                } else {
                    sim.key_down(Code::ControlLeft).unwrap();
                    sim.key_down(Code::AltLeft).unwrap();
                    sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                        .unwrap();
                    sim.key_up(Code::AltLeft).unwrap();
                    sim.key_up(Code::ControlLeft).unwrap();
                    sim.focus("South saved conversation.").unwrap();
                    assert!(sim.focus("Show file: south-note.txt").is_err());
                }
            }
        });
        let saved = profile.saved_right_panels().unwrap();
        assert!(saved.get(&project.root, north).unwrap().maximized);
        assert!(saved.get(&project.root, south).unwrap().hidden);
        drop(first);

        let mut cold = spawn();
        interact_with_frames(&mut cold, viewport, |sim| {
            sim.click("Open thread: North thread").unwrap();
            sim.focus("Show file: north-note.txt").unwrap();
            sim.focus("Restore panel size").unwrap();
            assert!(sim.focus("Show file: south-note.txt").is_err());
            sim.click("Open thread: South thread").unwrap();
            sim.focus("South saved conversation.").unwrap();
            assert!(sim.focus("Show file: south-note.txt").is_err());
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Show file: south-note.txt").unwrap();
            sim.focus("Maximize panel").unwrap();
            assert!(sim.focus("Show file: north-note.txt").is_err());
        });
        drop(cold);
        let outside = temp.0.join("outside.txt");
        fs::write(&outside, "Outside the project").unwrap();
        let pathname = root.join("north-note.txt");
        let original = root.join("removed-north-note.txt");
        fs::rename(&pathname, &original).unwrap();
        std::os::unix::fs::symlink(&outside, &pathname).unwrap();
        let mut after_path_change = spawn();
        interact_with_frames(&mut after_path_change, viewport, |sim| {
            sim.click("Open thread: North thread").unwrap();
            sim.focus("North saved conversation.").unwrap();
            assert!(sim.focus("Show file: north-note.txt").is_err());
        });
        assert_eq!(fs::read(&outside).unwrap(), b"Outside the project");
        fs::remove_file(&pathname).unwrap();
        fs::rename(&original, &pathname).unwrap();
        assert_eq!(
            fs::read(root.join("north-note.txt")).unwrap(),
            b"A north file"
        );
        assert_eq!(
            fs::read(root.join("south-note.txt")).unwrap(),
            b"A south file"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cold_root_files_restores_a_populated_explorer_without_another_open() {
        let temp = Fixture::new();
        let state = temp.0.join("profile");
        let root = temp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("restart-decoy.txt"), "Untouched explorer entry").unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Cold Files explorer".into(),
                reply: "Saved conversation next to Files.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let spawn =
            || application(Some(state.clone()), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let await_explorer = |sim: &Simulation| {
            sim.focus("Show files").unwrap();
            assert!(
                (0..100).any(|_| {
                    if sim.focus("Open workspace file: restart-decoy.txt").is_ok() {
                        return true;
                    }
                    thread::park_timeout(Duration::from_millis(8));
                    false
                }),
                "the Files tab must contain the actual workspace explorer"
            );
            sim.focus("Saved conversation next to Files.").unwrap();
        };
        let mut initial = spawn();
        interact_with_frames(&mut initial, viewport, move |sim| {
            sim.click("Open thread: Cold Files explorer").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            await_explorer(&sim);
        });
        drop(initial);

        let mut cold = spawn();
        interact_with_frames(&mut cold, viewport, move |sim| {
            // Only clicking the thread rehydrates the explorer.
            sim.click("Open thread: Cold Files explorer").unwrap();
            await_explorer(&sim);
            assert!(sim.focus("Open a surface").is_err());
        });
        assert_eq!(
            fs::read(root.join("restart-decoy.txt")).unwrap(),
            b"Untouched explorer entry"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cold_saved_thread_remembers_an_open_empty_surface_launcher() {
        let temp = Fixture::new();
        let state = temp.0.join("profile");
        let root = temp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        let opened = uuid::Uuid::new_v4();
        for (id, label) in [
            (opened, "Open launcher"),
            (uuid::Uuid::new_v4(), "Closed sibling"),
        ] {
            ThreadStore::new(&state)
                .save(&Conversation {
                    id,
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: label.into(),
                    reply: format!("{label} saved conversation."),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let viewport = Size::new(1280.0, 800.0);
        let spawn =
            || application(Some(state.clone()), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let toggle = |sim: &Simulation| {
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
        };
        let mut first = spawn();
        interact_with_frames(&mut first, viewport, move |sim| {
            sim.click("Open thread: Open launcher").unwrap();
            assert!(sim.focus("Open a surface").is_err());
            toggle(&sim);
            sim.focus("Open a surface").unwrap();
            sim.click("Open thread: Closed sibling").unwrap();
            assert!(sim.focus("Open a surface").is_err());
        });
        let saved = profile.saved_right_panels().unwrap();
        let saved = saved.get(&project.root, opened).unwrap();
        assert!(saved.launcher_open && saved.surfaces.is_empty() && saved.active.is_none());
        drop(first);

        let mut second = spawn();
        interact_with_frames(&mut second, viewport, move |sim| {
            sim.click("Open thread: Closed sibling").unwrap();
            assert!(sim.focus("Open a surface").is_err());
            sim.click("Open thread: Open launcher").unwrap();
            sim.focus("Open a surface").unwrap();
            assert!(sim.focus("Show files").is_err());
            toggle(&sim);
            assert!(sim.focus("Open a surface").is_err());
        });
        drop(second);

        let mut third = spawn();
        interact_with_frames(&mut third, viewport, |sim| {
            sim.click("Open thread: Open launcher").unwrap();
            assert!(sim.focus("Open a surface").is_err());
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mixed_files_drag_preview_escape_drop_and_keyboard_close_use_real_tabs() {
        use incular::core::{
            InputEvent, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
            PointerSampleMetadata,
        };
        use incular::platform::PlatformEvent;
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/project-note.txt"),
            "Pocket compass from the saved file",
        )
        .unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Drag fixture".into(),
                reply: "Saved chat next to the tab strip.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let title = "Show file: src/project-note.txt";
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Open thread: Drag fixture").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.type_text("project-note").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open file: src/project-note.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
            sim.press(Code::Enter).unwrap();
            sim.focus("Show file: src/project-note.txt").unwrap();
        });
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Add panel surface").unwrap();
            sim.click("Files").unwrap();
            sim.focus("Show files").unwrap();
        });
        let window = app.primary_window();
        let settle = |app: &mut Application| {
            for _ in 0..3 {
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
            }
            app.process_runtime_work();
        };
        let positions = |app: &mut Application| {
            settle(app);
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let find = |title| {
                    runtime
                        .tree()
                        .semantics()
                        .iter()
                        .find_map(|(_, n)| (n.label.as_deref() == Some(title)).then_some(n.bounds))
                        .unwrap()
                };
                send.send([find(title), find("Show files")]).unwrap();
            });
            app.process_runtime_work();
            receive.try_recv().unwrap()
        };
        let pointer = |app: &mut Application, phase, point| {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 0,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Up {
                        0
                    } else {
                        PRIMARY_POINTER_BUTTON
                    },
                    button: (phase != PointerPhase::Move).then_some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position: point,
                }),
            ));
            settle(app);
        };
        let [old_file, old_files] = positions(&mut app);
        assert!(old_file.origin.x < old_files.origin.x);
        let center = |r: Rect| r.origin + Offset::new(r.size.width * 0.5, r.size.height * 0.5);
        let start = center(old_file);
        let end = center(old_files);
        pointer(&mut app, PointerPhase::Down, start);
        pointer(&mut app, PointerPhase::Move, start + Offset::new(4.0, 0.0));
        pointer(&mut app, PointerPhase::Up, start + Offset::new(4.0, 0.0));
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(
                (0..100).any(|_| {
                    if sim.focus("Edit file: src/project-note.txt").is_ok() {
                        return true;
                    }
                    thread::park_timeout(Duration::from_millis(8));
                    false
                }),
                "short pointer motion must still activate the file"
            );
            sim.focus("Show files").unwrap();
            sim.press(Code::Enter).unwrap();
            assert!(
                sim.focus("Edit file: src/project-note.txt").is_err(),
                "Files must be selected before starting the drag"
            );
        });
        let [before_file, before_files] = positions(&mut app);
        assert!(before_file.origin.x < before_files.origin.x);
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let add = runtime
                .tree()
                .semantics()
                .iter()
                .find_map(|(_, node)| {
                    (node.label.as_deref() == Some("Add panel surface")).then_some(node.bounds)
                })
                .unwrap();
            send.send(add).unwrap();
        });
        app.process_runtime_work();
        let before_add = receive.try_recv().unwrap();

        pointer(&mut app, PointerPhase::Down, start);
        pointer(&mut app, PointerPhase::Move, end);
        let [lifted_file, slid_files] = positions(&mut app);
        assert!(
            slid_files.origin.x < lifted_file.origin.x,
            "show a moved layout before cancelling"
        );
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree();
            let labelled = |label| {
                tree.semantics()
                    .iter()
                    .filter(|(_, n)| n.label.as_deref() == Some(label))
                    .map(|(_, n)| n.bounds)
                    .collect::<Vec<_>>()
            };
            send.send((labelled(title), labelled("Add panel surface")))
                .unwrap();
        });
        app.process_runtime_work();
        let (titles, additions) = receive.try_recv().unwrap();
        assert_eq!(
            titles,
            [lifted_file],
            "the paint proxy must not duplicate the tab action"
        );
        assert_eq!(
            additions,
            [before_add],
            "the drag must not move the Add control"
        );
        let add_center = center(additions[0]);
        let (display, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        let mut transform = vec![incular::core::Transform::IDENTITY];
        let mut plus = None;
        let mut lift = None;
        for (i, command) in incular::rendering::expand_pictures(display.commands()).enumerate() {
            use incular::rendering::{Brush, PaintCommand};
            match command {
                PaintCommand::PushTransform { transform: next } => {
                    transform.push(transform.last().unwrap().then(*next));
                }
                PaintCommand::PopTransform => {
                    transform.pop();
                }
                PaintCommand::StrokePath { path, .. } => {
                    if let Some(bounds) = path.bounds() {
                        let midpoint = transform.last().unwrap().transform_point(center(bounds));
                        if (midpoint.x - add_center.x).abs() < 1.0
                            && (midpoint.y - add_center.y).abs() < 1.0
                        {
                            plus = Some(i);
                        }
                    }
                }
                PaintCommand::RRect {
                    rrect,
                    brush: Brush::Solid(color),
                } if *color == Color::rgba(244, 244, 245, 153)
                    && rrect.rect.size.height == 24.0
                    && rrect.rect.size.width > 70.0 =>
                {
                    let origin = transform.last().unwrap().transform_point(rrect.rect.origin);
                    let bounds = Rect::from_origin_size(origin, rrect.rect.size);
                    if bounds.contains(add_center) {
                        lift = Some(i);
                    }
                }
                _ => {}
            }
        }
        assert!(
            matches!((plus, lift), (Some(plus), Some(lift)) if lift > plus),
            "the lifted file paints above Add without moving the button: {plus:?}, {lift:?}",
        );
        interact_with_frames(&mut app, viewport, |sim| sim.press(Code::Escape).unwrap());
        let [cancelled_file, cancelled_files] = positions(&mut app);
        assert!(cancelled_file.origin.x < cancelled_files.origin.x);
        pointer(&mut app, PointerPhase::Up, end);
        let [released_file, released_files] = positions(&mut app);
        assert!(released_file.origin.x < released_files.origin.x);

        pointer(&mut app, PointerPhase::Down, start);
        pointer(&mut app, PointerPhase::Move, end);
        pointer(&mut app, PointerPhase::Up, end);
        let [committed_file, committed_files] = positions(&mut app);
        assert!(committed_files.origin.x < committed_file.origin.x);
        interact_with_frames(&mut app, viewport, |sim| {
            assert!(sim.focus("Edit file: src/project-note.txt").is_err());
            sim.focus("Show files").unwrap();
            sim.focus("Saved chat next to the tab strip.").unwrap();
            sim.focus("Close file tab: src/project-note.txt").unwrap();
            sim.press(Code::Enter).unwrap();
            assert!(sim.focus("Show file: src/project-note.txt").is_err());
            sim.focus("Show files").unwrap();
        });
        assert_eq!(
            fs::read(root.join("src/project-note.txt")).unwrap(),
            b"Pocket compass from the saved file"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mixed_drag_persists_a_real_file_diff_file_strip_without_changing_selection() {
        use butler::profile::SavedRightSurface::{Diff, File};
        use incular::core::{
            InputEvent, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
            PointerSampleMetadata,
        };
        use incular::platform::PlatformEvent;
        let temp = Fixture::new();
        let state = temp.0.join("profile");
        let root = temp.0.join("repo");
        fs::create_dir_all(&root).unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["init", "-q", "-b", "main"])
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.join("alpha.txt"), "Original alpha").unwrap();
        fs::write(root.join("beta.txt"), "Original beta").unwrap();
        let git = |args: &[&str]| {
            let run = std::process::Command::new("git")
                .current_dir(&root)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args([
                    "-c",
                    "user.name=Butler Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{:?}: {}",
                args,
                String::from_utf8_lossy(&run.stderr)
            );
        };
        git(&["add", "--", "alpha.txt", "beta.txt"]);
        git(&["commit", "-qm", "Disposable mixed reorder fixture"]);
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        let thread = uuid::Uuid::new_v4();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: thread,
                workspace: Workspace::Local(project.root.clone()),
                prompt: "Mixed reorder persistence".into(),
                reply: "Saved chat next to both files and review.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let new_app =
            || application(Some(state.clone()), Some(temp.0.clone()), "Fixture".into()).unwrap();
        let open_in_explorer = |sim: &Simulation, name: &str| {
            assert!(
                (0..100).any(|_| {
                    if sim.click(&format!("Open workspace file: {name}")).is_ok() {
                        return true;
                    }
                    thread::park_timeout(Duration::from_millis(8));
                    false
                }),
                "explorer did not list {name}"
            );
            sim.focus(&format!("Show file: {name}")).unwrap();
        };
        let mut app = new_app();
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Mixed reorder persistence").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            open_in_explorer(&sim, "alpha.txt");
        });
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Add panel surface").unwrap();
            sim.click("Diff").unwrap();
            sim.focus("Show Diff tab").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.click("Files").unwrap();
            open_in_explorer(&sim, "beta.txt");
        });
        let positions = |app: &mut Application| {
            for _ in 0..3 {
                app.process_runtime_work();
                app.run_window_frame_at(
                    app.primary_window(),
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
            }
            app.process_runtime_work();
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let tab = |title| {
                    runtime
                        .tree()
                        .semantics()
                        .iter()
                        .find_map(|(_, node)| {
                            (node.label.as_deref() == Some(title)).then_some(node.bounds)
                        })
                        .unwrap()
                };
                send.send([
                    tab("Show file: alpha.txt"),
                    tab("Show Diff tab"),
                    tab("Show file: beta.txt"),
                ])
                .unwrap();
            });
            app.process_runtime_work();
            receive.try_recv().unwrap()
        };
        let [alpha, diff, beta] = positions(&mut app);
        assert!(alpha.origin.x < diff.origin.x && diff.origin.x < beta.origin.x);
        let center = |r: Rect| r.origin + Offset::new(r.size.width * 0.5, r.size.height * 0.5);
        let end = center(beta) + Offset::new(12.0, 0.0);
        for (phase, point) in [
            (PointerPhase::Down, center(diff)),
            (PointerPhase::Move, end),
            (PointerPhase::Up, end),
        ] {
            app.handle_window_event(WindowEvent::platform(
                app.primary_window(),
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 0,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Up {
                        0
                    } else {
                        PRIMARY_POINTER_BUTTON
                    },
                    button: (phase != PointerPhase::Move).then_some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position: point,
                }),
            ));
            app.run_window_frame_at(
                app.primary_window(),
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap();
        }
        let [alpha, diff, beta] = positions(&mut app);
        assert!(alpha.origin.x < beta.origin.x && beta.origin.x < diff.origin.x);
        let saved = profile.saved_right_panels().unwrap();
        let panel = saved.get(&project.root, thread).unwrap();
        assert_eq!(
            panel.surfaces,
            vec![
                File {
                    path: "alpha.txt".into()
                },
                File {
                    path: "beta.txt".into()
                },
                Diff
            ]
        );
        assert_eq!(panel.active, Some(1));
        drop(app);
        let mut reopened = new_app();
        interact_with_frames(&mut reopened, viewport, |sim| {
            sim.click("Open thread: Mixed reorder persistence").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Edit file: beta.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
            sim.focus("Saved chat next to both files and review.")
                .unwrap();
        });
        let [alpha, diff, beta] = positions(&mut reopened);
        assert!(alpha.origin.x < beta.origin.x && beta.origin.x < diff.origin.x);
        assert_eq!(fs::read(root.join("alpha.txt")).unwrap(), b"Original alpha");
        assert_eq!(fs::read(root.join("beta.txt")).unwrap(), b"Original beta");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn regular_file_add_target_stays_inside_native_copy_path_fixture() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/project-note.txt"),
            "Pocket compass from the saved file",
        )
        .unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Copy path fixture".into(),
                reply: "Saved chat next to the file.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Open thread: Copy path fixture").unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
            sim.type_text("project-note").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open file: src/project-note.txt").is_ok() {
                    return true;
                }
                thread::park_timeout(Duration::from_millis(8));
                false
            }));
            sim.press(Code::Enter).unwrap();
            sim.focus("Show file: src/project-note.txt").unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let add = runtime.tree().semantics().iter().find_map(|(_, node)| {
                (node.label.as_deref() == Some("Add panel surface")).then_some(node.bounds)
            });
            send.send(add.unwrap()).unwrap();
        });
        app.process_runtime_work();
        let bounds = receive.try_recv().unwrap();
        assert!(bounds.contains(Offset::new(893.0, 20.0)), "{bounds:?}");
        let add_background = |app: &mut Application| {
            use incular::rendering::{Brush, CornerRadii, PaintCommand};
            let (frame, _) = app
                .run_window_frame_at(
                    app.primary_window(),
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![incular::core::Transform::IDENTITY];
            let mut fills: Vec<(CornerRadii, Color)> = Vec::new();
            for command in incular::rendering::expand_pictures(frame.commands()) {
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
                    } if rrect.rect.size == Size::new(24.0, 24.0) && color.alpha > 0 => {
                        let center = transforms
                            .last()
                            .unwrap()
                            .transform_point(rrect.rect.origin + Offset::new(12.0, 12.0));
                        if bounds.contains(center) {
                            fills.push((rrect.radii, *color));
                        }
                    }
                    _ => {}
                }
            }
            fills
        };
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(700.0, 350.0)).unwrap();
        });
        assert!(
            add_background(&mut app).is_empty(),
            "idle Add inherits its toolbar background"
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(893.0, 20.0)).unwrap();
        });
        assert_eq!(
            add_background(&mut app),
            vec![(
                incular::rendering::CornerRadii::uniform(8.0),
                Color::rgba(244, 244, 245, 255)
            )],
            "hover Add uses the reference surface size, radius and accent",
        );
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click_at(Offset::new(893.0, 20.0)).unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let visible = |label| {
                runtime
                    .tree()
                    .semantics()
                    .iter()
                    .any(|(_, node)| node.label.as_deref() == Some(label))
            };
            send.send((
                visible("Show files"),
                visible("Show file: src/project-note.txt"),
                visible("Files"),
            ))
            .unwrap();
        });
        app.process_runtime_work();
        assert_eq!(receive.try_recv().unwrap(), (true, true, false));
        let (display, _) = app
            .run_window_frame_at(
                app.primary_window(),
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        use incular::rendering::PaintCommand;
        assert!(incular::rendering::expand_pictures(display.commands()).any(|command| matches!(
            command, PaintCommand::Border { rrect, border } if rrect.rect.size == Size::new(20.0, 20.0)
                && border.width == 2.0 && border.color == Color::rgba(27, 78, 216, 255)
        )), "using F to add Files gives the plus its keyboard ring");
        interact_with_frames(&mut app, viewport, |sim| {
            // No extra click or focus dispatch should be needed to reopen.
            sim.press(Code::Enter).unwrap();
            sim.focus("Files").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("Files").is_err());
        });
        interact_with_frames(&mut app, viewport, |sim| {
            // Pointer short-click after keyboard Add should move away
            // from the trigger's retained keyboard-focus presentation.
            sim.click_at(Offset::new(805.0, 20.0)).unwrap();
        });
        let (display, _) = app
            .run_window_frame_at(
                app.primary_window(),
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        assert!(!incular::rendering::expand_pictures(display.commands()).any(|command| matches!(
            command, PaintCommand::Border { rrect, border } if rrect.rect.size == Size::new(20.0, 20.0)
                && border.width == 2.0 && border.color == Color::rgba(27, 78, 216, 255)
        )), "the Add focus ring clears when the real file tab is clicked");
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click_at(Offset::new(904.0, 20.0)).unwrap();
        });
        use incular::core::Transform;
        let window = app.primary_window();
        let close_glyph = |app: &mut Application| {
            let (display, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap()
                .unwrap();
            let mut transforms = vec![Transform::IDENTITY];
            let mut icons = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::StrokePath { path, .. } => {
                        if let Some(bounds) = path.bounds() {
                            let center = transforms.last().unwrap().transform_point(
                                bounds.origin
                                    + Offset::new(
                                        bounds.size.width * 0.5,
                                        bounds.size.height * 0.5,
                                    ),
                            );
                            if (755.0..771.0).contains(&center.x)
                                && (12.0..28.0).contains(&center.y)
                            {
                                icons.push(path.bez_path().clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(
                icons.len(),
                1,
                "only the root tab icon occupies its close slot"
            );
            icons.pop().unwrap()
        };
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(763.0, 20.0)).unwrap();
            // Match native xdotool movement then a primary click of the inactive file's close slot.
            sim.click_at(Offset::new(763.0, 20.0)).unwrap();
            assert!(sim.focus("Show file: src/project-note.txt").is_err());
        });
        let stationary = close_glyph(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(700.0, 350.0)).unwrap();
        });
        let normal = close_glyph(&mut app);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.move_mouse_to(Offset::new(785.0, 20.0)).unwrap();
        });
        let entered = close_glyph(&mut app);
        assert_ne!(
            normal, entered,
            "local controls must distinguish Files and X"
        );
        assert_eq!(
            stationary, entered,
            "stationary pointer leaves the root Files tab hovered"
        );
    }

    #[test]
    fn terminal_launcher_t_opens_real_scoped_shell_and_routes_input_and_close() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        fs::write(
            root.join("terminal-fixture.txt"),
            "Keep this file unchanged.",
        )
        .unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        for prompt in ["Terminal north", "Terminal south"] {
            ThreadStore::new(&state)
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: prompt.into(),
                    reply: "A saved thread.".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        interact_with_frames(&mut app, viewport, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let toggle = || {
                sim.key_down(primary).unwrap();
                sim.key_down(Code::AltLeft).unwrap();
                sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                    .unwrap();
                sim.key_up(Code::AltLeft).unwrap();
                sim.key_up(primary).unwrap();
            };
            sim.click("Open thread: Terminal north").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "nothing launches on opening a thread"
            );
            toggle();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            sim.press_key(KeyboardKey::Character("x".into()), Code::KeyX)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let window = app.primary_window();
        let mut visible = false;
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(8));
            app.process_runtime_work();
            app.run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap();
            let (send, recv) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                send.send(
                    runtime
                        .tree()
                        .semantics()
                        .iter()
                        .any(|(_, n)| n.label.as_deref() == Some("FixtureReply:x")),
                )
                .unwrap();
            });
            app.process_runtime_work();
            if recv.try_recv().unwrap() {
                visible = true;
                break;
            }
        }
        assert!(visible, "PTY reply should reach the mounted cell grid");
        let expect_cursor = |app: &mut Application, focused: bool| {
            use incular::rendering::{Brush, PaintCommand};
            let cursor = butler::terminal_view::Theme::default_for(false).cursor;
            for _ in 0..24 {
                app.process_runtime_work();
                if let Some((list, _)) = app
                    .run_window_frame_at(
                        window,
                        Constraints::tight(viewport),
                        std::time::Instant::now(),
                    )
                    .unwrap()
                {
                    let fill =
                        incular::rendering::expand_pictures(list.commands()).any(|command| {
                            matches!(
                                command, PaintCommand::RRect { brush: Brush::Solid(color), .. }
                                    if *color == cursor
                            )
                        });
                    let outline = incular::rendering::expand_pictures(list.commands()).any(|command| matches!(
                        command, PaintCommand::Border { border, .. } if border.color == cursor
                    ));
                    if (fill, outline) == (focused, !focused) {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            panic!("Mounted cursor did not follow terminal focus: {focused}");
        };
        expect_cursor(&mut app, true);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.focus("Message Terminal north").unwrap();
        });
        expect_cursor(&mut app, false);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.focus("Terminal input").unwrap();
        });
        expect_cursor(&mut app, true);
        interact_with_frames(&mut app, viewport, |sim| {
            sim.click("Open thread: Terminal south").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "the session is scoped to its thread"
            );
            sim.click("Open thread: Terminal north").unwrap();
            sim.focus("Terminal input").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.focus("Show files").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "Files deactivates the terminal body"
            );
            sim.click("Show Terminal 1").unwrap();
            sim.focus("FixtureReply:x").unwrap();
            sim.click("Close Terminal 1").unwrap();
            sim.click("Confirm").unwrap();
            sim.focus("Show files").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.press_key(KeyboardKey::Character("d".into()), Code::KeyD)
                .unwrap();
            sim.focus("Show Diff tab").unwrap();
            // On existing mixed Files/Diff, Add/T opens a new shell.
            sim.click("Add panel surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            assert!(
                sim.focus("FixtureReply:x").is_err(),
                "closed session must not be reused"
            );
            sim.click("Show Diff tab").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "Diff deactivates Terminal"
            );
            sim.click("Show Terminal 1").unwrap();
            sim.focus("Terminal input").unwrap();
            sim.click("Close Terminal 1").unwrap();
            sim.click("Confirm").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "Close removes the scoped surface"
            );
        });
    }

    #[test]
    fn terminal_split_keeps_the_existing_shell_output_and_resizes_both_kernel_views() {
        probe_terminal_split_shortcuts(false);
        probe_terminal_split_shortcuts(true);
    }

    fn probe_terminal_split_shortcuts(custom: bool) {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        if custom {
            fs::write(
                state.join("keybindings.json"),
                r#"[{"command":"terminal.splitVertical","key":"mod+e","when":"terminalFocus"}]"#,
            )
            .unwrap();
        }
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Split terminal fixture".into(),
                reply: "A saved thread.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let window = app.primary_window();
        let output = |app: &mut Application, prefix: &'static str| -> String {
            for _ in 0..120 {
                std::thread::sleep(std::time::Duration::from_millis(8));
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
                let (send, recv) = std::sync::mpsc::channel();
                app.dispatch(move |runtime| {
                    let hit = runtime.tree().semantics().iter().find_map(|(_, n)| {
                        n.label.as_ref().filter(|s| s.starts_with(prefix)).cloned()
                    });
                    send.send(hit).unwrap();
                });
                app.process_runtime_work();
                if let Some(hit) = recv.try_recv().unwrap() {
                    return hit;
                }
            }
            let (send, recv) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let labels: Vec<_> = runtime
                    .tree()
                    .semantics()
                    .iter()
                    .filter_map(|(_, n)| n.label.as_ref())
                    .filter(|s| s.starts_with("Fixture") || s.contains("Terminal"))
                    .cloned()
                    .collect();
                send.send(labels).unwrap();
            });
            app.process_runtime_work();
            panic!(
                "Terminal output never appeared: {prefix}; current fixture labels {:?}",
                recv.try_recv().unwrap()
            );
        };
        let send = |sim: &Simulation, label, key: &'static str, code| {
            sim.focus(label).unwrap();
            sim.press_key(KeyboardKey::Character(key.into()), code)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        };
        let dims = |line: String| -> (u16, u16) {
            let (_, dimensions) = line.split_once(':').unwrap();
            let (r, c) = dimensions.split_once('x').unwrap();
            (r.parse().unwrap(), c.parse().unwrap())
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.click("Open thread: Split terminal fixture").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
        });
        output(&mut app, "FixtureReady");
        interact_with_frames(&mut app, viewport, move |sim| {
            send(&sim, "Terminal input", "q", Code::KeyQ);
        });
        let unsplit = dims(output(&mut app, "FixtureSizeq:"));
        interact_with_frames(&mut app, viewport, move |sim| {
            send(&sim, "Terminal input", "p", Code::KeyP);
        });
        output(&mut app, "FixtureLine:33");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            let mod_key = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(mod_key).unwrap();
            if custom {
                sim.press_key(KeyboardKey::Character("e".into()), Code::KeyE)
                    .unwrap();
            } else {
                sim.key_down(Code::ShiftLeft).unwrap();
                sim.press_key(KeyboardKey::Character("D".into()), Code::KeyD)
                    .unwrap();
                sim.key_up(Code::ShiftLeft).unwrap();
            }
            sim.key_up(mod_key).unwrap();
            sim.focus("Terminal 2 input").unwrap();
            sim.focus("Show Terminal 2").unwrap();
        });
        output(&mut app, "FixtureLine:33");
        interact_with_frames(&mut app, viewport, move |sim| {
            send(&sim, "Terminal input", "h", Code::KeyH);
            send(&sim, "Terminal 2 input", "j", Code::KeyJ);
        });
        let first = dims(output(&mut app, "FixtureSizeh:"));
        let second = dims(output(&mut app, "FixtureSizej:"));
        assert!(
            first.0 < unsplit.0 && second.0 < unsplit.0,
            "{first:?}, {second:?}, {unsplit:?}"
        );
        assert!(first.0.abs_diff(second.0) <= 1);
        assert_eq!((first.1, second.1), (unsplit.1, unsplit.1));
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal 2 input").unwrap();
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("w".into()), Code::KeyW)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Close terminal \"Terminal 2\"?").unwrap();
            sim.press(Code::Escape).unwrap();
            sim.focus("Terminal 2 input").unwrap();
            sim.click("Close active terminal").unwrap();
            // The destructive button is not the initial focus target.
            sim.press(Code::Enter).unwrap();
            sim.focus("Terminal 2 input").unwrap();
            sim.click("Close active terminal").unwrap();
            sim.click("Confirm").unwrap();
            assert!(sim.focus("Terminal 2 input").is_err());
            sim.focus("Terminal input").unwrap();
        });
        output(&mut app, "FixtureLine:33");
        interact_with_frames(&mut app, viewport, move |sim| {
            send(&sim, "Terminal input", "r", Code::KeyR);
        });
        assert_eq!(dims(output(&mut app, "FixtureSizer:")), unsplit);
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            let mod_key = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(mod_key).unwrap();
            sim.press_key(KeyboardKey::Character("d".into()), Code::KeyD)
                .unwrap();
            sim.key_up(mod_key).unwrap();
            sim.focus("Terminal 2 input").unwrap();
        });
        interact_with_frames(&mut app, viewport, move |sim| {
            send(&sim, "Terminal input", "u", Code::KeyU);
            send(&sim, "Terminal 2 input", "v", Code::KeyV);
        });
        let left = dims(output(&mut app, "FixtureSizeu:"));
        let right = dims(output(&mut app, "FixtureSizev:"));
        assert_eq!((left.0, right.0), (unsplit.0, unsplit.0));
        assert!(
            left.1 < unsplit.1 && right.1 < unsplit.1,
            "{left:?}, {right:?}, {unsplit:?}"
        );
        assert!(left.1.abs_diff(right.1) <= 1);
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Close Terminal 2").unwrap();
            sim.focus("Close 2 terminals?").unwrap();
            sim.click("Cancel").unwrap();
            sim.focus("Terminal 2 input").unwrap();
            sim.click("Close Terminal 2").unwrap();
            sim.click("Confirm").unwrap();
            assert!(sim.focus("Terminal 2 input").is_err());
            assert!(sim.focus("Terminal input").is_err());
        });
    }

    #[test]
    fn terminal_new_menu_and_shortcut_keep_independent_groups_in_one_right_panel() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Terminal groups fixture".into(),
                reply: "A saved thread.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let window = app.primary_window();
        let output = |app: &mut Application, prefix: &'static str, stage: &'static str| {
            for _ in 0..400 {
                std::thread::sleep(std::time::Duration::from_millis(8));
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
                let (send, recv) = std::sync::mpsc::channel();
                app.dispatch(move |runtime| {
                    let present = runtime
                        .tree()
                        .semantics()
                        .iter()
                        .any(|(_, n)| n.label.as_ref().is_some_and(|s| s.starts_with(prefix)));
                    send.send(present).unwrap();
                });
                app.process_runtime_work();
                if recv.try_recv().unwrap() {
                    return;
                }
            }
            panic!("Missing output in active terminal ({stage}): {prefix}");
        };
        let primary = if cfg!(target_os = "macos") {
            Code::MetaLeft
        } else {
            Code::ControlLeft
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Terminal groups fixture").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
        });
        output(&mut app, "FixtureReady", "launch");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        output(&mut app, "FixtureReply:a", "first shell input");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Add panel surface").unwrap();
            sim.click("Terminal").unwrap();
            sim.focus("Terminal 2 input").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "the first group is retained but not shown"
            );
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        output(&mut app, "FixtureReply:b", "second shell input");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal 2 input").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("n".into()), Code::KeyN)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Terminal 3 input").unwrap();
            sim.press_key(KeyboardKey::Character("c".into()), Code::KeyC)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        output(&mut app, "FixtureReply:c", "third shell input");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("New Terminal").unwrap();
            sim.focus("Terminal 4 input").unwrap();
            sim.click("Close Terminal 4").unwrap();
            sim.click("Confirm").unwrap();
            sim.focus("Terminal 3 input").unwrap();
        });
        output(&mut app, "FixtureReply:c", "after fourth shell close");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Close Terminal 2").unwrap();
            sim.click("Confirm").unwrap();
            assert!(sim.focus("Show Terminal 2").is_err());
            sim.focus("Terminal 3 input").unwrap();
            sim.click("Show Terminal 1").unwrap();
            sim.focus("Terminal input").unwrap();
        });
        output(&mut app, "FixtureReply:a", "after returning to first shell");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Close Terminal 1").unwrap();
            sim.click("Confirm").unwrap();
            sim.focus("Terminal 3 input").unwrap();
        });
        output(
            &mut app,
            "FixtureReply:c",
            "after closing active first shell",
        );
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Add panel surface").unwrap();
            sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                .unwrap();
            sim.focus("Search project files").unwrap();
            sim.click("Add panel surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            sim.click("Show Terminal 3").unwrap();
            sim.focus("Terminal 3 input").unwrap();
            sim.click("Close active terminal").unwrap();
            sim.click("Confirm").unwrap();
            assert!(
                sim.focus("Terminal input").is_err(),
                "Files is the immediate next tab, not the other terminal"
            );
            sim.focus("Search project files").unwrap();
            sim.click("Show Terminal 1").unwrap();
            sim.focus("Terminal input").unwrap();
        });
    }

    #[test]
    fn terminal_close_confirmation_setting_gates_real_shell_closure_and_persists() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        assert!(profile.confirm_terminal_close().unwrap());
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Terminal close preference fixture".into(),
                reply: "A saved thread.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let open_terminal = |sim: &Simulation| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.click("Open thread: Terminal close preference fixture")
                .unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Settings").unwrap();
            sim.click("General").unwrap();
            assert!(
                sim.focus("Reset terminal close confirmation to default")
                    .is_err()
            );
            sim.click("Confirm terminal closing").unwrap();
            sim.focus("Reset terminal close confirmation to default")
                .unwrap();
            sim.click("Back to workspace").unwrap();
            open_terminal(&sim);
            sim.click("Close Terminal 1").unwrap();
            assert!(
                sim.focus("Confirm").is_err(),
                "a disabled preference presents no alert"
            );
        });
        assert!(!profile.confirm_terminal_close().unwrap());
        interact_with_frames(&mut app, viewport, move |sim| {
            assert!(
                sim.focus("Show Terminal 1").is_err(),
                "the shell tab is gone"
            );
        });
        drop(app);
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Settings").unwrap();
            sim.click("General").unwrap();
            sim.click("Reset terminal close confirmation to default")
                .unwrap();
            sim.click("Back to workspace").unwrap();
            open_terminal(&sim);
            sim.click("Close Terminal 1").unwrap();
            sim.click("Cancel").unwrap();
            sim.focus("Terminal input").unwrap();
        });
        assert!(profile.confirm_terminal_close().unwrap());
    }

    #[test]
    fn terminal_scrollback_routes_wheel_and_history_keys_to_the_mounted_grid() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Terminal history fixture".into(),
                reply: "A saved thread.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let primary = if cfg!(target_os = "macos") {
            Code::MetaLeft
        } else {
            Code::ControlLeft
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Terminal history fixture").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            sim.press_key(KeyboardKey::Character("s".into()), Code::KeyS)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let window = app.primary_window();
        let wait_output = |app: &mut Application, expected: &'static str| {
            let mut shown = Vec::new();
            for _ in 0..180 {
                std::thread::sleep(std::time::Duration::from_millis(8));
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
                let (send, recv) = std::sync::mpsc::channel();
                app.dispatch(move |runtime| {
                    send.send(
                        runtime
                            .tree()
                            .semantics()
                            .iter()
                            .filter_map(|(_, n)| n.label.clone())
                            .filter(|label| label.starts_with("Fixture"))
                            .collect::<Vec<_>>(),
                    )
                    .unwrap()
                });
                app.process_runtime_work();
                shown = recv.try_recv().unwrap();
                if shown.iter().any(|label| label == expected) {
                    return;
                }
            }
            panic!("terminal output never appeared: {expected} in {shown:?}");
        };
        wait_output(&mut app, "FixtureScroll:80");
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let label = runtime
                .tree()
                .semantics()
                .iter()
                .find(|(_, node)| node.label.as_deref() == Some("Show Terminal 1"))
                .map(|(_, node)| node.bounds);
            send.send(label).unwrap();
        });
        app.process_runtime_work();
        let bounds = receive.try_recv().unwrap().unwrap();
        assert!(
            (bounds.origin.y + bounds.size.height / 2.0 - 20.0).abs() <= 1.0,
            "terminal tab bounds were {bounds:?}"
        );

        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal scrollback").unwrap();
            sim.press(Code::Home).unwrap();
            sim.focus("FixtureScroll:01").unwrap();
            sim.focus("Terminal scrollback").unwrap();
            sim.press(Code::End).unwrap();
            sim.focus("FixtureScroll:80").unwrap();
        });
        let drag = |app: &mut Application, from, to| {
            use incular::core::{
                InputEvent, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
                PointerSampleMetadata,
            };
            app.dispatch(move |rt| {
                for (phase, position, buttons, button) in [
                    (
                        PointerPhase::Down,
                        from,
                        PRIMARY_POINTER_BUTTON,
                        Some(PRIMARY_POINTER_BUTTON),
                    ),
                    (PointerPhase::Move, to, PRIMARY_POINTER_BUTTON, None),
                    (PointerPhase::Up, to, 0, Some(PRIMARY_POINTER_BUTTON)),
                ] {
                    let _ = rt.handle_input(InputEvent::PointerWithMetadata {
                        pointer: 1,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        position,
                        phase,
                        buttons,
                        button,
                        sample: PointerSampleMetadata::default(),
                    });
                }
            });
            app.process_runtime_work();
        };
        let low = Offset::new(1276.0, 740.0);
        let high = Offset::new(1276.0, 48.0);
        drag(&mut app, low, high);
        wait_output(&mut app, "FixtureScroll:01");
        drag(&mut app, high, low);
        wait_output(&mut app, "FixtureScroll:80");

        drag(&mut app, low, high);
        wait_output(&mut app, "FixtureScroll:01");
        wait_output(&mut app, "FixtureScroll:35");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Split Terminal Vertically").unwrap();
            sim.focus("Terminal 2 input").unwrap();
        });
        let mut physically_shorter = false;
        for _ in 0..180 {
            std::thread::sleep(std::time::Duration::from_millis(8));
            app.process_runtime_work();
            app.run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap();
            let (send, recv) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let has = |label| {
                    runtime
                        .tree()
                        .semantics()
                        .iter()
                        .any(|(_, node)| node.label.as_deref() == Some(label))
                };
                send.send((
                    has("FixtureScroll:01"),
                    has("FixtureScroll:35"),
                    has("FixtureScroll:80"),
                ))
                .unwrap();
            });
            app.process_runtime_work();
            let (first, middle, last) = recv.try_recv().unwrap();
            if !middle {
                assert!(
                    first && !last,
                    "the view should remain anchored after the real PTY resize"
                );
                physically_shorter = true;
                break;
            }
        }
        assert!(
            physically_shorter,
            "the terminal grid actually changed height"
        );
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Close active terminal").unwrap();
            sim.click("Confirm").unwrap();
            sim.focus("Terminal scrollback").unwrap();
            sim.press(Code::End).unwrap();
        });
        wait_output(&mut app, "FixtureScroll:80");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.mouse().move_to(Offset::new(920.0, 370.0)).unwrap();
            sim.scroll(Offset::new(0.0, -2500.0)).unwrap();
            sim.focus("FixtureScroll:01").unwrap();
            assert!(sim.focus("FixtureScroll:80").is_err());
            assert!(sim.focus("FixtureScroll:55").is_err());
            sim.focus("Terminal input").unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press(Code::PageDown).unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
        });
        // A one-page transition reaches this interior sentinel without
        // requiring the last row to fit at either PTY resize boundary.
        wait_output(&mut app, "FixtureScroll:55");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press(Code::Home).unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("FixtureScroll:01").unwrap();
            sim.focus("Terminal input").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press(Code::End).unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("FixtureScroll:80").unwrap();
            assert!(sim.focus("FixtureScroll:30").is_err());
            sim.focus("Terminal input").unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press(Code::PageUp).unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.focus("FixtureScroll:30").unwrap();
            sim.focus("Terminal input").unwrap();
            sim.press_key(KeyboardKey::Character("z".into()), Code::KeyZ)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        wait_output(&mut app, "FixtureAlternate");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.mouse().move_to(Offset::new(920.0, 370.0)).unwrap();
            sim.scroll(Offset::new(0.0, -18.0)).unwrap();
        });
        wait_output(&mut app, "FixtureArrow:27-79-65");
    }

    #[test]
    fn bottom_terminal_drawer_keeps_its_own_shell_across_hiding_and_thread_switches() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        let north = uuid::Uuid::new_v4();
        let south = uuid::Uuid::new_v4();
        for (name, id) in [("Drawer north", north), ("Drawer south", south)] {
            ThreadStore::new(&state)
                .save(&Conversation {
                    id,
                    workspace: Workspace::Local(project.root.clone()),
                    prompt: name.into(),
                    reply: "A saved thread.".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
        }
        let mut app =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let primary = if cfg!(target_os = "macos") {
            Code::MetaLeft
        } else {
            Code::ControlLeft
        };
        let press_toggle = move |sim: &Simulation| {
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("j".into()), Code::KeyJ)
                .unwrap();
            sim.key_up(primary).unwrap();
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Drawer north").unwrap();
            assert!(sim.focus("Terminal drawer input").is_err());
            press_toggle(&sim);
            sim.focus("Terminal drawer input").unwrap();
            assert!(sim.focus("Terminal input").is_err());
            sim.press_key(KeyboardKey::Character("x".into()), Code::KeyX)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let window = app.primary_window();
        let mut verified = false;
        for _ in 0..180 {
            std::thread::sleep(std::time::Duration::from_millis(8));
            app.process_runtime_work();
            app.run_window_frame_at(
                window,
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap();
            let (send, recv) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let nodes = runtime.tree().semantics();
                let drawer = nodes.iter().find_map(|(_, node)| {
                    (node.label.as_deref() == Some("Terminal drawer")).then_some(node.bounds)
                });
                send.send((
                    drawer,
                    nodes
                        .iter()
                        .any(|(_, node)| node.label.as_deref() == Some("FixtureReply:x")),
                ))
                .unwrap();
            });
            app.process_runtime_work();
            let (drawer, has_reply) = recv.try_recv().unwrap();
            if has_reply {
                let drawer = drawer.unwrap();
                assert!((drawer.size.height - 280.0).abs() < 1.0, "{drawer:?}");
                assert!(
                    (drawer.origin.y + drawer.size.height - 800.0).abs() < 1.0,
                    "{drawer:?}"
                );
                verified = true;
                break;
            }
        }
        assert!(verified, "drawer shell did not return the fixture reply");
        let drag_height = |app: &mut Application, from_y, to_y| {
            app.dispatch(move |rt| {
                use incular::core::{
                    InputEvent, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
                    PointerSampleMetadata,
                };
                for (phase, position, buttons, button) in [
                    (
                        PointerPhase::Down,
                        Offset::new(500.0, from_y),
                        PRIMARY_POINTER_BUTTON,
                        Some(PRIMARY_POINTER_BUTTON),
                    ),
                    (
                        PointerPhase::Move,
                        Offset::new(500.0, to_y),
                        PRIMARY_POINTER_BUTTON,
                        None,
                    ),
                    (
                        PointerPhase::Up,
                        Offset::new(500.0, to_y),
                        0,
                        Some(PRIMARY_POINTER_BUTTON),
                    ),
                ] {
                    if from_y == to_y && phase == PointerPhase::Move {
                        continue;
                    }
                    let _ = rt.handle_input(InputEvent::PointerWithMetadata {
                        pointer: 1,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        position,
                        phase,
                        buttons,
                        button,
                        sample: PointerSampleMetadata::default(),
                    });
                }
            });
            app.process_runtime_work();
        };
        drag_height(&mut app, 522.0, 422.0);
        assert_eq!(
            Profile::new(&state)
                .terminal_drawer_heights()
                .unwrap()
                .get(&north),
            Some(&380.0)
        );
        let drawer_height_now = |app: &mut Application, viewport: Size| {
            app.run_window_frame_at(
                app.primary_window(),
                Constraints::tight(viewport),
                std::time::Instant::now(),
            )
            .unwrap();
            let (send, recv) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let drawer = runtime.tree().semantics().iter().find_map(|(_, node)| {
                    (node.label.as_deref() == Some("Terminal drawer")).then_some(node.bounds)
                });
                send.send(drawer.unwrap().size.height).unwrap();
            });
            app.process_runtime_work();
            recv.try_recv().unwrap()
        };
        let check_view_height = |app: &mut Application, viewport: Size, target: f32| {
            let found = drawer_height_now(app, viewport);
            assert!(
                (found - target).abs() < 1.0,
                "terminal drawer height should be {target}, got {found}"
            );
        };
        let check_height =
            |app: &mut Application, target: f32| check_view_height(app, viewport, target);
        check_height(&mut app, 380.0);
        interact_with_frames(&mut app, viewport, move |sim| {
            press_toggle(&sim);
            assert!(sim.focus("Terminal drawer input").is_err());
            press_toggle(&sim);
            sim.focus("FixtureReply:x").unwrap();
            sim.click("Open thread: Drawer south").unwrap();
            assert!(sim.focus("Terminal drawer input").is_err());
            press_toggle(&sim);
            sim.focus("Terminal drawer input").unwrap();
            assert!(sim.focus("FixtureReply:x").is_err());
            sim.click("Open thread: Drawer north").unwrap();
            sim.focus("FixtureReply:x").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            sim.focus("FixtureReply:x").unwrap();
        });
        check_height(&mut app, 380.0);
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal drawer input").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::ShiftLeft).unwrap();
            sim.press_key(KeyboardKey::Character("d".into()), Code::KeyD)
                .unwrap();
            sim.key_up(Code::ShiftLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Terminal 2 drawer input").unwrap();
            assert!(sim.focus("Terminal 2 input").is_err());
            let close = |sim: &Simulation| {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("w".into()), Code::KeyW)
                    .unwrap();
                sim.key_up(primary).unwrap();
            };
            close(&sim);
            sim.click("Cancel").unwrap();
            sim.focus("Terminal 2 drawer input").unwrap();
            close(&sim);
            sim.click("Confirm").unwrap();
            assert!(sim.focus("Terminal 2 drawer input").is_err());
            sim.focus("Terminal drawer input").unwrap();
            close(&sim);
            sim.click("Confirm").unwrap();
            assert!(sim.focus("Terminal drawer input").is_err());
            sim.focus("Terminal input").unwrap();
            press_toggle(&sim);
            sim.focus("Terminal drawer input").unwrap();
            assert!(sim.focus("FixtureReply:x").is_err());
        });
        check_height(&mut app, 280.0);
        assert!(
            !Profile::new(&state)
                .terminal_drawer_heights()
                .unwrap()
                .contains_key(&north)
        );
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal drawer input").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("n".into()), Code::KeyN)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Terminal 2 drawer input").unwrap();
            sim.click("Close Terminal 1 in drawer").unwrap();
            sim.click("Cancel").unwrap();
            sim.focus("Terminal 2 drawer input").unwrap();
            sim.click("Close Terminal 1 in drawer").unwrap();
            sim.click("Confirm").unwrap();
            sim.focus("Terminal 2 drawer input").unwrap();
            assert!(sim.focus("Terminal drawer input").is_err());
            // The equally numbered right-panel process still exists.
            sim.focus("Terminal input").unwrap();
        });

        drag_height(&mut app, 522.0, 422.0);
        check_height(&mut app, 380.0);
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Drawer south").unwrap();
            sim.focus("Terminal drawer input").unwrap();
        });
        drag_height(&mut app, 522.0, 487.0);
        check_height(&mut app, 315.0);
        let profile = Profile::new(&state);
        let expected = std::collections::BTreeMap::from([(north, 380.0), (south, 315.0)]);
        assert_eq!(profile.terminal_drawer_heights().unwrap(), expected);
        drop(app);
        let mut reopened =
            application(Some(state.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let set_size = |app: &mut Application, viewport: Size| {
            use incular::platform::{PhysicalSize, PlatformEvent, WindowMetrics};
            app.handle_window_event(WindowEvent::platform(
                app.primary_window(),
                PlatformEvent::Metrics(WindowMetrics::new(
                    PhysicalSize::new(viewport.width as u32, viewport.height as u32),
                    1.0,
                )),
            ));
        };
        let short = Size::new(1280.0, 500.0);
        set_size(&mut reopened, short);
        interact_with_frames(&mut reopened, short, move |sim| {
            sim.click("Open thread: Drawer north").unwrap();
            assert!(sim.focus("Terminal drawer input").is_err());
            press_toggle(&sim);
            sim.focus("Terminal drawer input").unwrap();
            assert!(sim.focus("FixtureReply:x").is_err());
        });
        let short_cap = drawer_height_now(&mut reopened, short);
        assert!(
            (300.0..350.0).contains(&short_cap),
            "short-window drawer cap: {short_cap}"
        );
        let grip = short.height - short_cap + 2.0;
        drag_height(&mut reopened, grip, grip);
        check_view_height(&mut reopened, short, short_cap);
        assert_eq!(profile.terminal_drawer_heights().unwrap(), expected);
        set_size(&mut reopened, viewport);
        check_height(&mut reopened, 380.0);
        interact_with_frames(&mut reopened, viewport, move |sim| {
            sim.click("Open thread: Drawer south").unwrap();
            press_toggle(&sim);
            sim.focus("Terminal drawer input").unwrap();
        });
        check_height(&mut reopened, 315.0);
        set_size(&mut reopened, short);
        interact_with_frames(&mut reopened, short, move |sim| {
            sim.click("Open thread: Drawer north").unwrap();
            sim.focus("Message Drawer north").unwrap();
            for (index, line) in [
                "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth",
            ]
            .into_iter()
            .enumerate()
            {
                if index != 0 {
                    sim.press(Code::Enter).unwrap();
                }
                sim.type_text(line).unwrap();
            }
        });
        let tall_composer_cap = drawer_height_now(&mut reopened, short);
        assert!(
            short_cap - tall_composer_cap >= 90.0,
            "drawer didn't make room for the multiline editor: {short_cap} → {tall_composer_cap}"
        );
        assert_eq!(profile.terminal_drawer_heights().unwrap(), expected);
        drop(reopened);
        let mut reopened = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        set_size(&mut reopened, short);
        interact_with_frames(&mut reopened, short, move |sim| {
            sim.click("Open thread: Drawer north").unwrap();
            press_toggle(&sim);
            sim.focus("Terminal drawer input").unwrap();
        });
        check_view_height(&mut reopened, short, tall_composer_cap);
        let (send, receive) = std::sync::mpsc::channel();
        reopened.dispatch(move |runtime| {
            let nodes = runtime.tree().semantics();
            let rect = |label| {
                nodes
                    .iter()
                    .find_map(|(_, node)| {
                        (node.label.as_deref() == Some(label)).then_some(node.bounds)
                    })
                    .unwrap()
            };
            send.send((rect("Send message"), rect("Terminal drawer")))
                .unwrap();
        });
        reopened.process_runtime_work();
        let (send, drawer) = receive.try_recv().unwrap();
        assert!(
            send.origin.y + send.size.height <= drawer.origin.y,
            "compose controls must not overlap the drawer: {send:?}, {drawer:?}"
        );
        interact_with_frames(&mut reopened, short, move |sim| {
            sim.focus("Message Drawer north").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.press(Code::Backspace).unwrap();
        });
        check_view_height(&mut reopened, short, short_cap);
        let hint = if cfg!(target_os = "macos") {
            "New Terminal (⌘N)"
        } else {
            "New Terminal (Ctrl+N)"
        };
        let (send, recv) = std::sync::mpsc::channel();
        reopened.dispatch(move |runtime| {
            let nodes = runtime.tree().semantics();
            let target = nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.label.as_deref() == Some("New Terminal")).then_some(node.bounds)
                })
                .unwrap();
            let described = nodes
                .iter()
                .any(|(_, node)| node.state.tooltip.as_deref() == Some(hint));
            send.send((target, described)).unwrap();
        });
        reopened.process_runtime_work();
        let (target, described) = recv.try_recv().unwrap();
        assert!(described);
        let point = target.origin + Offset::new(target.size.width / 2.0, target.size.height / 2.0);
        interact_with_frames(&mut reopened, short, move |sim| {
            sim.move_mouse_to(point).unwrap()
        });
        let window = reopened.primary_window();
        assert!(
            !reopened
                .transient_surfaces(window)
                .iter()
                .any(|s| s.role == TransientRole::Tooltip),
            "hover delay must not be skipped"
        );
        let hint_style = crate::typography::interface()
            .font_size(12.0)
            .line_height_absolute(16.0);
        let expected_glyphs = incular::text::TextEngine::with_shared(|engine| {
            engine
                .layout(hint, &hint_style, None, TextAlign::Start)
                .lines
                .iter()
                // On macOS the shortcut's sign comes from another font.
                .find_map(|line| line.runs.first())
                .unwrap()
                .glyphs
                .iter()
                .map(|glyph| glyph.id)
                .collect::<Vec<_>>()
        });
        let mut painted = None;
        for _ in 0..110 {
            std::thread::sleep(std::time::Duration::from_millis(8));
            reopened.process_runtime_work();
            let frame = reopened
                .run_window_frame_at(window, Constraints::tight(short), std::time::Instant::now())
                .unwrap();
            let Some((draw, _)) = frame else { continue };
            if !reopened
                .transient_surfaces(window)
                .iter()
                .any(|s| s.role == TransientRole::Tooltip)
            {
                continue;
            }
            // CustomSingleChildLayout owns the whole overlay, so its
            // transient bounding box does not locate the actual popup.
            let mut transforms = vec![incular::core::Transform::IDENTITY];
            for command in incular::rendering::expand_pictures(draw.commands()) {
                match command {
                    incular::rendering::PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    incular::rendering::PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    incular::rendering::PaintCommand::GlyphRun { run, .. }
                        if run.font_size == 12.0
                            && run
                                .glyphs
                                .iter()
                                .map(|g| g.id)
                                .eq(expected_glyphs.iter().copied()) =>
                    {
                        painted = Some(transforms.last().unwrap().transform_point(run.origin));
                    }
                    _ => {}
                }
            }
            if painted.is_some() {
                break;
            }
        }
        let painted = painted.expect("mounted hover should paint the resolved action caption");
        let gap = painted.y - (target.origin.y + target.size.height);
        assert!((6.0..28.0).contains(&gap), "{painted:?} for {target:?}");
    }

    // The Windows console turns keys into its own events for a program.
    #[cfg(unix)]
    #[test]
    fn terminal_named_keys_route_application_modes_to_the_real_pty() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Terminal named key fixture".into(),
                reply: "A saved thread.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let primary = if cfg!(target_os = "macos") {
            Code::MetaLeft
        } else {
            Code::ControlLeft
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Terminal named key fixture")
                .unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let window = app.primary_window();
        let wait_output = |app: &mut Application, expected: &'static str| {
            for _ in 0..180 {
                std::thread::sleep(std::time::Duration::from_millis(8));
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
                let (send, recv) = std::sync::mpsc::channel();
                app.dispatch(move |runtime| {
                    let nodes = runtime.tree().semantics();
                    send.send(
                        nodes
                            .iter()
                            .any(|(_, n)| n.label.as_deref() == Some(expected)),
                    )
                    .unwrap()
                });
                app.process_runtime_work();
                if recv.try_recv().unwrap() {
                    return;
                }
            }
            let (send, recv) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                send.send(
                    runtime
                        .tree()
                        .semantics()
                        .iter()
                        .filter_map(|(_, n)| n.label.clone())
                        .filter(|s| s.starts_with("Named"))
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            });
            app.process_runtime_work();
            panic!(
                "terminal output never appeared: {expected}; visible fixture rows: {:?}",
                recv.try_recv().unwrap()
            );
        };
        wait_output(&mut app, "NamedNormalReady");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            sim.press(Code::ArrowUp).unwrap();
            sim.press(Code::Delete).unwrap();
        });
        wait_output(&mut app, "NamedApplicationReady");
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            sim.press(Code::Home).unwrap();
            sim.key_down(Code::ControlLeft).unwrap();
            sim.press_key(KeyboardKey::Named(NamedKey::F3), Code::F3)
                .unwrap();
            sim.press(Code::ArrowLeft).unwrap();
            sim.key_up(Code::ControlLeft).unwrap();
        });
        wait_output(&mut app, "NamedNormal:1b5b411b5b337e");
        wait_output(&mut app, "NamedApplication:1b4f481b5b313b35521b5b313b3544");
    }

    // The Windows console turns keys into its own events for a program.
    #[cfg(unix)]
    #[test]
    fn terminal_clipboard_chords_reach_the_real_pty_with_ghostty_encoding() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        Profile::new(&state).complete_onboarding().unwrap();
        ThreadStore::new(&state)
            .save(&Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root),
                prompt: "Terminal paste fixture".into(),
                reply: "A saved thread.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let viewport = Size::new(1280.0, 800.0);
        let primary = if cfg!(target_os = "macos") {
            Code::MetaLeft
        } else {
            Code::ControlLeft
        };
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.click("Open thread: Terminal paste fixture").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Open a surface").unwrap();
            sim.press_key(KeyboardKey::Character("t".into()), Code::KeyT)
                .unwrap();
            sim.focus("Terminal input").unwrap();
            sim.press_key(KeyboardKey::Character("m".into()), Code::KeyM)
                .unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let window = app.primary_window();
        let wait_output = |app: &mut Application, expected: &'static str| {
            for _ in 0..180 {
                std::thread::sleep(std::time::Duration::from_millis(8));
                app.process_runtime_work();
                app.run_window_frame_at(
                    window,
                    Constraints::tight(viewport),
                    std::time::Instant::now(),
                )
                .unwrap();
                let (send, recv) = std::sync::mpsc::channel();
                app.dispatch(move |runtime| {
                    let nodes = runtime.tree().semantics();
                    send.send(
                        nodes
                            .iter()
                            .any(|(_, n)| n.label.as_deref() == Some(expected)),
                    )
                    .unwrap()
                });
                app.process_runtime_work();
                if recv.try_recv().unwrap() {
                    return;
                }
            }
            panic!("terminal output never appeared: {expected}");
        };
        wait_output(&mut app, "FixturePasteBracketed");
        app.dispatch(|runtime| runtime.set_clipboard_text("A\nB\x1b"));
        app.process_runtime_work();
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            sim.key_down(primary).unwrap();
            if !cfg!(target_os = "macos") {
                sim.key_down(Code::ShiftLeft).unwrap();
            }
            sim.press_key(KeyboardKey::Character("v".into()), Code::KeyV)
                .unwrap();
            if !cfg!(target_os = "macos") {
                sim.key_up(Code::ShiftLeft).unwrap();
            }
            sim.key_up(primary).unwrap();
        });
        wait_output(&mut app, "FixturePastePlain");
        app.dispatch(|runtime| runtime.set_clipboard_text("C\nD\x7f"));
        app.process_runtime_work();
        interact_with_frames(&mut app, viewport, move |sim| {
            sim.focus("Terminal input").unwrap();
            if cfg!(target_os = "macos") {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("v".into()), Code::KeyV)
                    .unwrap();
                sim.key_up(primary).unwrap();
            } else {
                sim.key_down(Code::ShiftLeft).unwrap();
                sim.press(Code::Insert).unwrap();
                sim.key_up(Code::ShiftLeft).unwrap();
            }
        });
        wait_output(&mut app, "FixturePlain:43 0d 44 20");
        wait_output(
            &mut app,
            "FixtureBracketed:1b5b3230307e410a42201b5b3230317e",
        );
    }

    #[test]
    fn empty_right_panel_launcher_routes_only_available_actions() {
        for git in [false, true] {
            let tmp = Fixture::new();
            let state = tmp.0.join("profile");
            let root = tmp.0.join("project");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("launcher-control.txt"), "untouched").unwrap();
            if git {
                fs::create_dir_all(root.join(".git")).unwrap();
                fs::write(root.join(".git/HEAD"), b"ref: refs/heads/fixture\n").unwrap();
            }
            let project = LocalProjects::new(&state).open(&root).unwrap();
            Profile::new(&state).complete_onboarding().unwrap();
            ThreadStore::new(&state)
                .save(&Conversation {
                    id: uuid::Uuid::new_v4(),
                    workspace: Workspace::Local(project.root),
                    prompt: "Launcher fixture".into(),
                    reply: "Fresh saved chat.".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
            let mut app = application_with_services(
                Some(state),
                Some(tmp.0.clone()),
                "Fixture".into(),
                clone_runner::clone_https,
                branch_lookup::Lookup::with_probe(|_| None),
                Some(diff_panel::ReviewServices::default()),
            )
            .unwrap();
            interact(&mut app, move |sim| {
                let primary = if cfg!(target_os = "macos") {
                    Code::MetaLeft
                } else {
                    Code::ControlLeft
                };
                let wait_for = |label: &str| {
                    assert!(
                        (0..100).any(|_| {
                            if sim.focus(label).is_ok() {
                                true
                            } else {
                                std::thread::sleep(std::time::Duration::from_millis(8));
                                false
                            }
                        }),
                        "surface not ready: {label}"
                    )
                };
                let toggle = || {
                    sim.key_down(primary).unwrap();
                    sim.key_down(Code::AltLeft).unwrap();
                    sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                        .unwrap();
                    sim.key_up(Code::AltLeft).unwrap();
                    sim.key_up(primary).unwrap();
                };
                wait_for("Open thread: Launcher fixture");
                sim.click("Open thread: Launcher fixture").unwrap();
                wait_for("Fresh saved chat.");
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character(",".into()), Code::Comma)
                    .unwrap();
                sim.key_up(primary).unwrap();
                sim.click("Select Claude").unwrap();
                sim.click("Claude keeps its own sign-in. To sign in, run this in a terminal:")
                    .unwrap();
                sim.click("Enable offline test provider").unwrap();
                sim.click("Back to workspace").unwrap();
                wait_for("Fresh saved chat.");
                assert!(sim.focus("Open a surface").is_err());
                toggle();
                wait_for("Open a surface");
                wait_for("Follow up");
                sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                    .unwrap();
                sim.press_key(KeyboardKey::Character("d".into()), Code::KeyD)
                    .unwrap();
                assert!(sim.focus("Close diff").is_err());
                assert!(sim.focus("Refresh workspace files").is_err());
                // The simulator separates logical key input from committed text.
                sim.type_text("fd").unwrap();
                sim.click("Send follow-up").unwrap();
                wait_for("fd");
                wait_for("Offline follow-up 1 received.");
                wait_for("Open a surface");
                toggle();
                assert!(sim.focus("Open a surface").is_err());
                toggle();
                wait_for("Open a surface");
                if git {
                    sim.press(Code::ArrowUp).unwrap();
                    sim.press(Code::Enter).unwrap();
                    wait_for("Close diff");
                    sim.click("Close diff").unwrap();
                    assert!(sim.focus("Close diff").is_err());
                    toggle();
                    wait_for("Open a surface");
                    // Latin D wins over physical F on a remapped layout.
                    sim.press_key(KeyboardKey::Character("D".into()), Code::KeyF)
                        .unwrap();
                    wait_for("Close diff");
                } else {
                    sim.press_key(KeyboardKey::Character("d".into()), Code::KeyD)
                        .unwrap();
                    assert!(sim.focus("Close diff").is_err());
                    wait_for("Open a surface");
                    // A Cyrillic letter falls back to the physical F key.
                    sim.press_key(KeyboardKey::Character("ф".into()), Code::KeyF)
                        .unwrap();
                    wait_for("Refresh workspace files");
                    assert!(
                        sim.focus(
                            "Could not preview file: Select a regular file in the open project."
                        )
                        .is_err()
                    );
                    assert!(sim.focus("Show file explorer").is_err());
                    assert!(sim.focus("Hide file explorer").is_err());
                }
                assert!(sim.focus("Open a surface").is_err());
            });
            assert_eq!(
                fs::read_to_string(root.join("launcher-control.txt")).unwrap(),
                "untouched"
            );
        }
    }

    #[test]
    fn file_maximize_preserves_the_file_and_restores_the_split_resize_handle() {
        let tmp = Fixture::new();
        let state = tmp.0.join("profile");
        let root = tmp.0.join("File maximize fixture");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("max-pane.txt");
        fs::write(&file, "Unchanged fixture file.").unwrap();
        let project = LocalProjects::new(&state).open(&root).unwrap();
        let profile = Profile::new(&state);
        profile.complete_onboarding().unwrap();
        let id = uuid::Uuid::new_v4();
        let scope_root = project.root.clone();
        ThreadStore::new(&state)
            .save(&Conversation {
                id,
                workspace: Workspace::Local(project.root),
                prompt: "File expands".into(),
                reply: "Preserve this other chat.".into(),
                follow_ups: Vec::new(),
                worktree: None,
            })
            .unwrap();
        let mut app = application(Some(state), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let wait_for = |label: &str| {
                assert!(
                    (0..100).any(|_| {
                        if sim.focus(label).is_ok() {
                            true
                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(8));
                            false
                        }
                    }),
                    "surface not ready: {label}"
                );
            };
            wait_for("Open thread: File expands");
            sim.click("Open thread: File expands").unwrap();
            wait_for("Preserve this other chat.");
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("max-pane").unwrap();
            wait_for("Open file: max-pane.txt");
            sim.press(Code::Enter).unwrap();
            wait_for("Edit file: max-pane.txt");
            sim.click_at(Offset::new(742.0, 320.0)).unwrap();
            sim.press(Code::ArrowLeft).unwrap();
            assert_eq!(
                profile
                    .file_pane_widths()
                    .unwrap()
                    .get_panel(&scope_root, Some(id)),
                Some(556.0)
            );
            sim.click("Maximize panel").unwrap();
            wait_for("Restore panel size");
            wait_for("Edit file: max-pane.txt");
            assert!(sim.focus("Preserve this other chat.").is_err());
            assert_eq!(
                profile
                    .file_pane_widths()
                    .unwrap()
                    .get_panel(&scope_root, Some(id)),
                Some(556.0)
            );
            let toggle = || {
                sim.key_down(primary).unwrap();
                sim.key_down(Code::AltLeft).unwrap();
                sim.press_key(KeyboardKey::Character("b".into()), Code::KeyB)
                    .unwrap();
                sim.key_up(Code::AltLeft).unwrap();
                sim.key_up(primary).unwrap();
            };
            toggle();
            wait_for("Preserve this other chat.");
            assert!(sim.focus("Edit file: max-pane.txt").is_err());
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("w".into()), Code::KeyW)
                .unwrap();
            sim.key_up(primary).unwrap();
            toggle();
            wait_for("Maximize panel");
            wait_for("Edit file: max-pane.txt");
            assert!(sim.focus("Restore panel size").is_err());
            sim.click_at(Offset::new(726.0, 320.0)).unwrap();
            sim.press(Code::ArrowRight).unwrap();
            assert_eq!(
                profile
                    .file_pane_widths()
                    .unwrap()
                    .get_panel(&scope_root, Some(id)),
                Some(540.0)
            );
            wait_for("Edit file: max-pane.txt");
            wait_for("Preserve this other chat.");
        });
        assert_eq!(fs::read_to_string(file).unwrap(), "Unchanged fixture file.");
    }

    #[test]
    fn workspace_file_tabs_switch_and_close_without_losing_the_other_file() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let alpha = root.join("alpha.txt");
        let beta = root.join("beta.txt");
        fs::write(&alpha, "Alpha preview body.").unwrap();
        fs::write(&beta, "Beta preview body.").unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Tabs Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let wait_for = |label| {
                (0..75).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            let open = |query, label, body| {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                    .unwrap();
                sim.key_up(primary).unwrap();
                sim.type_text(query).unwrap();
                assert!(wait_for(label));
                sim.press(Code::Enter).unwrap();
                assert!(wait_for(body));
            };
            open("alpha", "Open file: alpha.txt", "Edit file: alpha.txt");
            open("beta", "Open file: beta.txt", "Edit file: beta.txt");
            sim.focus("Show file: alpha.txt").unwrap();
            sim.focus("Show file: beta.txt").unwrap();
            sim.click("Show file: alpha.txt").unwrap();
            sim.focus("Edit file: alpha.txt").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("w".into()), Code::KeyW)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("Edit file: beta.txt").unwrap();
            assert!(sim.focus("Show file: alpha.txt").is_err());
            sim.click("Close file preview").unwrap();
            assert!(sim.focus("Show file: beta.txt").is_err());
        });
        assert_eq!(fs::read_to_string(alpha).unwrap(), "Alpha preview body.");
        assert_eq!(fs::read_to_string(beta).unwrap(), "Beta preview body.");
    }

    #[test]
    fn file_explorer_opens_real_children_filters_paths_and_remembers_a_closed_section() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src/deeper")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("src/note.txt"), "Explorer note file").unwrap();
        fs::write(root.join("src/deeper/needle.txt"), "Nested needle file").unwrap();
        fs::write(root.join("root-decoy.txt"), "Should not match the filter").unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Explorer Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let waits = |label| {
                (0..100).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("note").unwrap();
            assert!(waits("Open file: src/note.txt"));
            sim.press(Code::Enter).unwrap();
            assert!(waits("Edit file: src/note.txt"));
            assert!(waits("Collapse folder: src"));
            assert!(waits("Expand folder: src/deeper"));
            assert!(waits("Expand folder: empty"));
            assert!(
                sim.focus("Open workspace file: src/deeper/needle.txt")
                    .is_err()
            );
            sim.click("Expand folder: src/deeper").unwrap();
            assert!(waits("Open workspace file: src/deeper/needle.txt"));
            sim.click("Collapse folder: src/deeper").unwrap();
            assert!(
                sim.focus("Open workspace file: src/deeper/needle.txt")
                    .is_err()
            );
            sim.click("Expand all folders").unwrap();
            assert!(waits("Open workspace file: src/deeper/needle.txt"));
            sim.click("Collapse all folders").unwrap();
            assert!(waits("Expand folder: src"));
            assert!(
                sim.focus("Open workspace file: src/deeper/needle.txt")
                    .is_err()
            );
            sim.click("Expand folder: src").unwrap();
            sim.focus("Search Explorer Fixture files").unwrap();
            sim.type_text("needle").unwrap();
            assert!(waits("Open workspace file: src/deeper/needle.txt"));
            assert!(sim.focus("Open workspace file: root-decoy.txt").is_err());
            sim.click("Open workspace file: src/deeper/needle.txt")
                .unwrap();
            assert!(waits("Edit file: src/deeper/needle.txt"));
            sim.click("Hide file explorer").unwrap();
            assert!(sim.focus("Search Explorer Fixture files").is_err());
            assert!(sim.focus("Edit file: src/deeper/needle.txt").is_ok());
            sim.click("Show file explorer").unwrap();
            assert!(waits("Open workspace file: src/deeper/needle.txt"));
            sim.focus("Search Explorer Fixture files").unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(waits("Open workspace file: root-decoy.txt"));
            sim.click("Hide file explorer").unwrap();
        });
        assert!(!Profile::new(&profile).file_explorer_open().unwrap());
        drop(app);
        let mut reopened =
            application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("note").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open file: src/note.txt").is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }));
            sim.press(Code::Enter).unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Edit file: src/note.txt").is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }));
            assert!(sim.focus("Show file explorer").is_ok());
            assert!(sim.focus("Search Explorer Fixture files").is_err());
            sim.click("Show file explorer").unwrap();
            assert!(
                (0..100).any(|_| {
                    if sim
                        .focus("Open workspace file: src/deeper/needle.txt")
                        .is_ok()
                    {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                }),
                "a previously opened deep folder is restored independently of the active src/note.txt"
            );
        });
        assert_eq!(
            fs::read_to_string(root.join("src/note.txt")).unwrap(),
            "Explorer note file"
        );
        assert_eq!(
            fs::read_to_string(root.join("src/deeper/needle.txt")).unwrap(),
            "Nested needle file"
        );
        assert_eq!(
            fs::read_to_string(root.join("root-decoy.txt")).unwrap(),
            "Should not match the filter"
        );
    }

    #[test]
    fn explorer_mention_actions_copy_or_append_only_when_explicitly_activated() {
        use incular::{
            core::{
                InputEvent, PointerDeviceKind, PointerPhase, PointerSampleMetadata,
                SECONDARY_POINTER_BUTTON,
            },
            platform::{PlatformEvent, TransferFormat, TransferReadRequest},
        };
        let fixture = Fixture::new();
        let profile = fixture.0.join("profile");
        let root = fixture.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/__init__.py"),
            "workspace bytes stay untouched",
        )
        .unwrap();
        let project = LocalProjects::new(&profile)
            .open_named(&root, "Mentions Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let thread = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "Mention fixture".into(),
            reply: "A saved local reply.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&thread).unwrap();
        let mut app = application(
            Some(profile.clone()),
            Some(fixture.0.clone()),
            "Fixture".into(),
        )
        .unwrap();
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(1280.0, 800.0));
        let frame = |app: &mut Application| {
            for _ in 0..3 {
                app.process_runtime_work();
                app.run_window_frame_at(window, bounds, std::time::Instant::now())
                    .unwrap()
                    .unwrap();
            }
        };
        let copy = |app: &mut Application| {
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let transfer = runtime
                    .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                    .unwrap();
                send.send(transfer.plain_text_value().unwrap().unwrap().to_string())
                    .unwrap();
            });
            app.process_runtime_work();
            receive.try_recv().unwrap()
        };
        let menu = |app: &mut Application| {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                app.handle_window_event(WindowEvent::platform(
                    window,
                    PlatformEvent::Input(InputEvent::PointerWithMetadata {
                        pointer: 0,
                        device: 1,
                        kind: PointerDeviceKind::Mouse,
                        buttons: if phase == PointerPhase::Down {
                            SECONDARY_POINTER_BUTTON
                        } else {
                            0
                        },
                        button: Some(SECONDARY_POINTER_BUTTON),
                        sample: PointerSampleMetadata::default(),
                        phase,
                        position: Offset::new(1074.0, 153.0),
                    }),
                ));
            }
            frame(app);
            assert!(
                app.transient_surfaces(window)
                    .iter()
                    .any(|surface| surface.role == TransientRole::Menu)
            );
            use incular::rendering::{Brush, PaintCommand, TileMode};
            let (display, _) = app
                .run_window_frame_at(window, bounds, std::time::Instant::now())
                .unwrap()
                .unwrap();
            assert!(
                !incular::rendering::expand_pictures(display.commands()).any(
                    |command| matches!(command,
                    PaintCommand::RRect { brush: Brush::LinearGradient(gradient), .. }
                        if gradient.tile_mode == TileMode::Repeated)
                ),
                "file context menu must not paint a yellow/black overflow stripe"
            );
        };
        frame(&mut app);
        app.dispatch(|runtime| runtime.set_clipboard_text("existing clipboard"));
        interact(&mut app, |sim| {
            sim.click("Open thread: Mention fixture").unwrap();
            sim.focus("Message Mention fixture").unwrap();
            sim.type_text("Please read").unwrap();
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("init").unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open file: src/__init__.py").is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }));
            sim.press(Code::Enter).unwrap();
            assert!((0..100).any(|_| {
                if sim.focus("Open workspace file: src/__init__.py").is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            }));
        });
        frame(&mut app);
        menu(&mut app);
        interact(&mut app, |sim| sim.press(Code::Escape).unwrap());
        frame(&mut app);
        assert_eq!(copy(&mut app), "existing clipboard");
        let mention = r"[\_\_init\_\_.py](src/__init__.py)";
        menu(&mut app);
        interact(&mut app, |sim| sim.click("Copy mention").unwrap());
        frame(&mut app);
        assert_eq!(copy(&mut app), mention);
        menu(&mut app);
        interact(&mut app, |sim| {
            sim.click("Add to chat").unwrap();
            sim.type_text("and check the tests").unwrap();
        });
        let thread_id = thread.id;
        drop(app);
        let disk =
            fs::read_to_string(profile.join(format!("unsent-thread-text-{thread_id}.draft")))
                .unwrap();
        assert_eq!(
            disk,
            format!("butler-unsent-thread-text-v1\nPlease read {mention} and check the tests")
        );
        assert_eq!(store.load(thread_id).unwrap(), Some(thread));
        assert_eq!(
            fs::read_to_string(root.join("src/__init__.py")).unwrap(),
            "workspace bytes stay untouched"
        );
    }

    #[test]
    fn file_panes_resize_by_keyboard_and_pointer_and_keep_separate_preferences() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("viewport.txt");
        fs::write(&path, "Resize fixture stays unchanged.").unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Resize Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let open = |sim: Simulation| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("viewport").unwrap();
            let wait = |label| {
                (0..100).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait("Open file: viewport.txt"));
            sim.press(Code::Enter).unwrap();
            assert!(wait("Edit file: viewport.txt"));
        };
        let viewport = Constraints::tight(Size::new(1280.0, 800.0));
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        app.run_window_frame_at(app.primary_window(), viewport, std::time::Instant::now())
            .unwrap();
        let live_profile = Profile::new(&profile);
        let saved = live_profile.clone();
        let scope = root.clone();
        interact(&mut app, move |sim| {
            open(sim.clone());
            sim.click_at(Offset::new(1026.0, 320.0)).unwrap();
            sim.press(Code::ArrowLeft).unwrap();
            let changed = saved.file_pane_widths().unwrap();
            assert_eq!(changed.explorer, Some(272.0));
            assert_eq!(changed.get_panel(&scope, None), None);

            sim.move_mouse_to(Offset::new(742.0, 320.0)).unwrap();
            sim.mouse().down(Offset::new(742.0, 320.0)).unwrap();
            sim.mouse().move_to(Offset::new(725.0, 320.0)).unwrap();
            sim.mouse().move_to(Offset::new(710.0, 320.0)).unwrap();
            assert_eq!(
                saved.file_pane_widths().unwrap().get_panel(&scope, None),
                None
            );
            sim.mouse().up(Offset::new(710.0, 320.0)).unwrap();
            let changed = saved.file_pane_widths().unwrap();
            assert_eq!(changed.get_panel(&scope, None), Some(572.0));
            assert_eq!(changed.get_panel(&scope, Some(uuid::Uuid::new_v4())), None);
            assert_eq!(changed.explorer, Some(272.0));
        });
        drop(app);
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        app.run_window_frame_at(app.primary_window(), viewport, std::time::Instant::now())
            .unwrap();
        let saved = live_profile.clone();
        interact(&mut app, move |sim| {
            open(sim.clone());
            sim.click_at(Offset::new(1010.0, 320.0)).unwrap();
            sim.press(Code::ArrowRight).unwrap();
            assert_eq!(saved.file_pane_widths().unwrap().explorer, Some(256.0));
        });
        assert_eq!(
            live_profile
                .file_pane_widths()
                .unwrap()
                .get_panel(&root, None),
            Some(572.0)
        );
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "Resize fixture stays unchanged."
        );
    }

    #[test]
    fn local_file_editor_saves_actual_typing_after_t3_debounce_and_refuses_a_stale_revision() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("revision.txt");
        let original = b"\xef\xbb\xbfOld line\r\n";
        fs::write(&path, original).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Editor Fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let target = path.clone();
        interact(&mut app, move |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let chord = |character: &str, key| {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character(character.into()), key)
                    .unwrap();
                sim.key_up(primary).unwrap();
            };
            let wait_for = |predicate: &dyn Fn() -> bool| {
                (0..110).any(|_| {
                    if predicate() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            chord("p", Code::KeyP);
            sim.type_text("revision").unwrap();
            assert!(wait_for(&|| sim.focus("Open file: revision.txt").is_ok()));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for(&|| sim.focus("Edit file: revision.txt").is_ok()));
            assert_eq!(fs::read(&target).unwrap(), original);
            chord("a", Code::KeyA);
            sim.type_text("Actual edited text").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.type_text("Another line").unwrap();
            sim.press(Code::Enter).unwrap();
            assert_eq!(
                fs::read(&target).unwrap(),
                original,
                "an input event does not save immediately"
            );
            let changed = b"\xef\xbb\xbfActual edited text\r\nAnother line\r\n";
            assert!(
                wait_for(&|| {
                    let _ = sim.focus("Edit file: revision.txt");
                    fs::read(&target).unwrap() == changed
                }),
                "500 ms autosave must persist typed contents; disk now contains {:?}",
                String::from_utf8_lossy(&fs::read(&target).unwrap())
            );
            fs::write(&target, b"External change.\n").unwrap();
            chord("a", Code::KeyA);
            sim.type_text("Unsaved local change").unwrap();
            chord("s", Code::KeyS);
            assert!(wait_for(&|| sim
                .focus("The file changed on disk. Reopen it before saving.")
                .is_ok()));
            assert_eq!(fs::read(&target).unwrap(), b"External change.\n");
            sim.click("Reload from disk…").unwrap();
            sim.click("Keep draft").unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"External change.\n");
            sim.click("Reload from disk…").unwrap();
            sim.click("Discard draft and reload").unwrap();
            assert!(wait_for(&|| sim.focus("Reload from disk…").is_err()
                && sim.focus("Discard draft and reload").is_err()));
            assert!(wait_for(&|| sim
                .focus("The file changed on disk. Reopen it before saving.")
                .is_err()));
            sim.focus("Edit file: revision.txt").unwrap();
            chord("a", Code::KeyA);
            sim.type_text("Typed after explicit reload").unwrap();
            sim.click("Close file preview").unwrap();
            assert!(wait_for(&|| {
                let _ = sim.focus("Editor Fixture");
                fs::read(&target).unwrap() == b"Typed after explicit reload"
            }));
        });
    }

    #[test]
    fn file_breadcrumb_dropdown_reads_only_the_selected_folder_and_opens_a_sibling() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src/nested")).unwrap();
        fs::write(
            root.join("src/original-source.txt"),
            "Original workspace fixture.",
        )
        .unwrap();
        fs::write(
            root.join("src/neighbor-source.txt"),
            "Neighbor workspace fixture.",
        )
        .unwrap();
        fs::write(
            root.join("src/nested/child-source.txt"),
            "Nested workspace fixture.",
        )
        .unwrap();
        fs::write(root.join("outside-folder.txt"), "Outside the menu folder.").unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Breadcrumb fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let has = |label: &str| {
                (0..95).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("original-source").unwrap();
            assert!(has("Open file: src/original-source.txt"));
            sim.press(Code::Enter).unwrap();
            assert!(has("Edit file: src/original-source.txt"));
            sim.click("Browse src").unwrap();
            assert!(has("neighbor-source.txt"));
            assert!(sim.focus("outside-folder.txt").is_err());
            assert!(has("nested"));
            sim.press(Code::Enter).unwrap();
            assert!(has("child-source.txt"));
            assert!(sim.focus("neighbor-source.txt").is_err());
            sim.press(Code::ArrowLeft).unwrap();
            assert!(has("neighbor-source.txt"));
            sim.press(Code::End).unwrap();
            sim.press(Code::Escape).unwrap();
            assert!(sim.focus("neighbor-source.txt").is_err());
            sim.click("Browse src").unwrap();
            assert!(has("neighbor-source.txt"));
            sim.click("neighbor-source.txt").unwrap();
            assert!(has("Edit file: src/neighbor-source.txt"));
        });
        let window = app.primary_window();
        app.run_window_frame_at(
            window,
            Constraints::tight(Size::new(1280.0, 800.0)),
            std::time::Instant::now(),
        )
        .unwrap()
        .unwrap();
        assert!(
            !app.transient_surfaces(window)
                .iter()
                .any(|surface| surface.role == TransientRole::Menu)
        );
        assert_eq!(
            fs::read_to_string(root.join("src/neighbor-source.txt")).unwrap(),
            "Neighbor workspace fixture."
        );
    }

    #[test]
    fn folder_breadcrumb_labels_keep_file_tabs_and_preserve_the_descendant_trail() {
        use std::{thread, time::Duration};

        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src/sub")).unwrap();
        fs::write(
            root.join("src/sub/folder-trail-source.txt"),
            "Scoped trail text.",
        )
        .unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Trail fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let has = |label: &str| {
                (0..95).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("folder-trail-source").unwrap();
            assert!(has("Open file: src/sub/folder-trail-source.txt"));
            sim.press(Code::Enter).unwrap();
            assert!(has("Edit file: src/sub/folder-trail-source.txt"));
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            let mut ancestor_bounds = std::collections::BTreeMap::new();
            while let Some(id) = ids.pop() {
                if let Some(node) = tree.node(id) {
                    if matches!(
                        node.label.as_deref(),
                        Some("Navigate to Trail fixture" | "Navigate to src")
                    ) {
                        ancestor_bounds
                            .insert(node.label.as_ref().unwrap().to_string(), node.bounds);
                    }
                    ids.extend(node.children.iter().copied());
                }
            }
            send.send(ancestor_bounds).unwrap();
        });
        app.process_runtime_work();
        let ancestor_bounds = receive.try_recv().unwrap();
        let project_crumb = ancestor_bounds["Navigate to Trail fixture"];
        let src_crumb = ancestor_bounds["Navigate to src"];
        assert!(
            (40.0..90.0).contains(&project_crumb.size.width),
            "project takes its label width, not 160px"
        );
        assert!(
            (15.0..32.0).contains(&src_crumb.size.width),
            "short ancestor takes its label width, not 160px"
        );
        let chevron_lane = src_crumb.origin.x - project_crumb.origin.x - project_crumb.size.width;
        assert!(
            (19.5..20.5).contains(&chevron_lane),
            "16px button and 2px margins on each side"
        );
        interact(&mut app, |sim| {
            let has = |label: &str| {
                (0..95).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            sim.click("Navigate to src").unwrap();
            assert!(has("Show folder: src"));
            assert!(has("Collapse folder: src"));
            assert!(has("Show file: src/sub/folder-trail-source.txt"));
            assert!(has("Navigate to folder-trail-source.txt"));
            assert!(sim.focus("Resize file explorer").is_err());
            sim.click("Navigate to Trail fixture").unwrap();
            assert!(has("Show files"));
            assert!(sim.focus("Show folder: src").is_err());
            sim.click("Navigate to folder-trail-source.txt").unwrap();
            assert!(has("Edit file: src/sub/folder-trail-source.txt"));
            assert!(sim.focus("Show files").is_err());
        });
    }

    #[test]
    fn breadcrumb_tooltip_paints_the_full_path_when_the_label_is_truncated() {
        use std::{
            thread,
            time::{Duration, Instant},
        };

        let fixture = Fixture::new();
        let root = fixture.0.join("project");
        let profile = fixture.0.join("profile");
        let folder = "long-breadcrumb-folder-part-with-distinctive-ending";
        let alpha = "long-shared-breadcrumb-filename-with-tail-alpha.txt";
        let bravo = "long-shared-breadcrumb-filename-with-tail-bravo.txt";
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join(alpha), "First tooltip fixture.").unwrap();
        fs::write(root.join(folder).join(bravo), "Second tooltip fixture.").unwrap();
        let relative = format!("{folder}/{alpha}");
        LocalProjects::new(&profile)
            .open_named(&root, "Tooltip fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile), Some(fixture.0.clone()), "Fixture".into()).unwrap();
        let edit_name = format!("Edit file: {relative}");
        let result_name = format!("Open file: {relative}");
        interact(&mut app, move |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("tail-alpha").unwrap();
            let wait_for = |name: &str| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait_for(&result_name));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for(&edit_name));
        });
        let (send, receive) = std::sync::mpsc::channel();
        let ancestor = format!("Navigate to {folder}");
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            let mut bounds = [None, None];
            while let Some(id) = ids.pop() {
                if let Some(node) = tree.node(id) {
                    if node.label.as_deref() == Some(ancestor.as_str()) {
                        bounds[0] = Some(node.bounds);
                    }
                    if node.label.as_deref() == Some(alpha)
                        && (33.0..75.0).contains(&node.bounds.origin.y)
                    {
                        bounds[1] = Some(node.bounds);
                    }
                    ids.extend(node.children.iter().copied());
                }
            }
            send.send(bounds).unwrap();
        });
        app.process_runtime_work();
        let targets = receive.try_recv().unwrap();
        let window = app.primary_window();
        for (index, (target, path)) in targets
            .into_iter()
            .zip([folder, relative.as_str()])
            .enumerate()
        {
            let target = target.expect("visible breadcrumb");
            // The actionable ancestor describes the whole 160px control;
            // the static current label reports its 156px inner text box.
            let minimum = if index == 0 { 159.5 } else { 155.5 };
            assert!(
                (minimum..160.5).contains(&target.size.width),
                "long label is clipped at 160px: {target:?}"
            );
            let row_center = target.origin.y + target.size.height * 0.5;
            assert!(
                (row_center - 53.5).abs() <= 1.0,
                "breadcrumb toolbar centers its labels at the reference height: {target:?}"
            );
            let point = target.origin + Offset::new(70.0, target.size.height * 0.5);
            interact(&mut app, move |sim| sim.move_mouse_to(point).unwrap());
            thread::sleep(Duration::from_millis(680));
            app.process_runtime_work();
            let (draw, _) = app
                .run_window_frame_at(
                    window,
                    Constraints::tight(Size::new(1280.0, 800.0)),
                    Instant::now(),
                )
                .unwrap()
                .unwrap();
            let popup = app
                .transient_surfaces(window)
                .into_iter()
                .find(|surface| surface.role == TransientRole::Tooltip)
                .expect("hovered path tooltip");
            let rect = popup.content_rect;
            let expected = incular::text::TextEngine::with_shared(|engine| {
                engine
                    .layout(
                        path,
                        &crate::typography::interface().font_size(12.0),
                        None,
                        TextAlign::Start,
                    )
                    .lines
                    .iter()
                    .flat_map(|line| line.runs.iter())
                    .flat_map(|run| run.glyphs.iter())
                    .map(|glyph| glyph.id)
                    .collect::<Vec<_>>()
            });
            let mut transforms = vec![incular::core::Transform::IDENTITY];
            let mut actual = Vec::new();
            for command in incular::rendering::expand_pictures(draw.commands()) {
                match command {
                    incular::rendering::PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    incular::rendering::PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    incular::rendering::PaintCommand::GlyphRun { run, .. }
                        if run.font_size == 12.0 =>
                    {
                        let point = transforms.last().unwrap().transform_point(run.origin);
                        if rect.contains(point) {
                            actual.extend(run.glyphs.iter().map(|glyph| glyph.id));
                        }
                    }
                    _ => {}
                }
            }
            assert!(
                actual
                    .windows(expected.len())
                    .any(|window| window == expected),
                "tooltip paints complete relative path {path}"
            );
            interact(&mut app, |sim| {
                sim.move_mouse_to(Offset::new(690.0, 230.0)).unwrap()
            });
            thread::sleep(Duration::from_millis(180));
        }
    }

    #[test]
    fn settings_are_searched_and_escape_closes_them() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact_with_frames(&mut app, Size::new(1200.0, 800.0), move |sim| {
            let wait_for = |name: &str| {
                (0..100).any(|_| {
                    thread::sleep(Duration::from_millis(10));
                    sim.focus(name).is_ok()
                })
            };
            sim.key_down(PRIMARY).unwrap();
            sim.press_key(KeyboardKey::Character(",".into()), Code::Comma)
                .unwrap();
            sim.key_up(PRIMARY).unwrap();
            assert!(wait_for("Search settings"));
            sim.click("Search settings").unwrap();
            sim.type_text("prefix").unwrap();
            assert!(wait_for("Branch prefix, Worktrees"));
            assert!(sim.focus("Scheduled tasks").is_err());
            sim.focus("Search settings").unwrap();
            sim.press(Code::Enter).unwrap();
            assert!(wait_for("Worktree location"));
            sim.click("Scheduled tasks").unwrap();
            assert!(wait_for(
                "A scheduled task sends its prompt to an agent. Tasks run only while Butler is open."
            ));
            sim.press(Code::Escape).unwrap();
            assert!((0..100).any(|_| {
                thread::sleep(Duration::from_millis(10));
                sim.focus("Search settings").is_err()
            }));
        });
    }

    #[test]
    fn a_readme_with_colored_code_and_web_links_renders_and_its_tasks_can_be_checked() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
        let readme = root.join("docs").join("readme.md");
        let source = "---\ntitle: hidden\n---\n# App\n\nSee https://example.com and/or this.\n\n```rust\nlet a = 1;\n```\n\nStarts in [the entry](../main.rs).\n\n- [x] First\n";
        fs::write(&readme, source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Readme")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact_with_frames(&mut app, Size::new(1200.0, 800.0), move |sim| {
            let wait_for = |name: &str| {
                (0..150).any(|_| {
                    thread::sleep(Duration::from_millis(10));
                    sim.focus(name).is_ok()
                })
            };
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("readme").unwrap();
            assert!(wait_for("Open file: docs/readme.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for("Show rendered markdown"));
            sim.click("Show rendered markdown").unwrap();
            assert!(wait_for("App"));
            assert!(sim.focus("title: hidden").is_err());
            sim.click("Toggle task").unwrap();
            assert!((0..150).any(|_| {
                thread::sleep(Duration::from_millis(10));
                fs::read_to_string(&readme).unwrap() == source.replace("[x]", "[ ]")
            }));
            sim.click("main.rs").unwrap();
            assert!(wait_for("Edit file: main.rs"));
        });
    }

    #[test]
    fn file_markdown_renders_opt_in_and_persists_without_editing_source() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let sample = root.join("sample.md");
        let source = "---\r\nprivate-label: /manual/start/\r\n---\r\n## Rendered heading\r\n\r\nFolded\r\nparagraph text.\r\n\r\n> Quoted preview.\r\n\r\n***\r\n\r\nStyled **bold** and _italic_ beside ~~strike~~.\r\n\r\nRun `cargo test` with ``a`b``.\r\n\r\n> [!NOTE]\r\n> A colored callout.\r\n";
        fs::write(&sample, source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Markdown fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        for reopen in [false, true] {
            let mut app =
                application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
            interact(&mut app, move |sim| {
                let primary = if cfg!(target_os = "macos") {
                    Code::MetaLeft
                } else {
                    Code::ControlLeft
                };
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                    .unwrap();
                sim.key_up(primary).unwrap();
                sim.type_text("sample").unwrap();
                let wait_for = |name| {
                    (0..95).any(|_| {
                        if sim.focus(name).is_ok() {
                            return true;
                        }
                        thread::sleep(Duration::from_millis(10));
                        false
                    })
                };
                assert!(wait_for("Open file: sample.md"));
                sim.press(Code::Enter).unwrap();
                if !reopen {
                    assert!(wait_for("Show rendered markdown"));
                    assert!(sim.focus("Edit file: sample.md").is_ok());
                    sim.click("Show rendered markdown").unwrap();
                }
                assert!(wait_for("Show markdown source"));
                assert!(wait_for("Folded paragraph text."));
                assert!(wait_for("Quoted preview."));
                assert!(wait_for("Styled bold and italic beside strike."));
                assert!(wait_for("Run cargo test with a`b."));
                assert!(wait_for("Note"));
                assert!(wait_for("A colored callout."));
                assert!(sim.focus("Edit file: sample.md").is_err());
                if !reopen {
                    sim.click("Folded paragraph text.").unwrap();
                    sim.key_down(primary).unwrap();
                    sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                        .unwrap();
                    sim.press_key(KeyboardKey::Character("c".into()), Code::KeyC)
                        .unwrap();
                    sim.key_up(primary).unwrap();
                }
                if reopen {
                    sim.key_down(primary).unwrap();
                    sim.key_down(Code::ShiftLeft).unwrap();
                    sim.press_key(KeyboardKey::Character("f".into()), Code::KeyF)
                        .unwrap();
                    sim.key_up(Code::ShiftLeft).unwrap();
                    sim.key_up(primary).unwrap();
                    assert!(wait_for("Search project contents…"));
                    sim.type_text("paragraph text.").unwrap();
                    assert!(wait_for("Open matching line 7 in sample.md"));
                    sim.press(Code::Enter).unwrap();
                    assert!(wait_for("Edit file: sample.md"));
                    assert!(wait_for("Show rendered markdown"));
                    sim.click("Show rendered markdown").unwrap();
                    assert!(wait_for("Folded paragraph text."));
                    sim.click("Show markdown source").unwrap();
                    assert!(wait_for("Edit file: sample.md"));
                }
            });
            if !reopen {
                let (send, receive) = std::sync::mpsc::channel();
                app.dispatch(move |runtime| {
                    let copied = runtime
                        .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                        .ok()
                        .and_then(|transfer| transfer.plain_text_value().ok().flatten());
                    let html = runtime
                        .read_clipboard(TransferReadRequest::format(TransferFormat::Html))
                        .ok()
                        .and_then(|transfer| {
                            transfer.materialize(&TransferFormat::Html).ok().flatten()
                        })
                        .and_then(|data| {
                            if let incular::platform::TransferData::Text(text) = data {
                                Some(text)
                            } else {
                                None
                            }
                        });
                    let semantics = runtime.tree().semantics();
                    let mut nodes = semantics.roots().to_vec();
                    let mut positions = [None; 2];
                    while let Some(id) = nodes.pop() {
                        let Some(node) = semantics.node(id) else {
                            continue;
                        };
                        match node.label.as_deref() {
                            Some("Folded paragraph text.") => {
                                positions[0] = Some(node.bounds.origin.x)
                            }
                            Some("Quoted preview.") => positions[1] = Some(node.bounds.origin.x),
                            _ => {}
                        }
                        nodes.extend(node.children.iter().copied());
                    }
                    send.send((copied, html, positions)).unwrap();
                });
                app.process_runtime_work();
                let (copied, html, [ordinary, quoted]) = receive.try_recv().unwrap();
                let copied = copied.expect("rendered selection copied");
                let html = html.expect("rendered HTML clipboard flavor");
                assert!(html.starts_with("<meta charset=\"utf-8\"><h2>Rendered heading</h2>"));
                assert!(html.contains("<blockquote><p>Quoted preview.</p></blockquote><hr>"));
                assert!(html.contains("<strong>bold</strong> and <em>italic</em>"));
                assert!(html.contains("<p>Run <code>cargo test</code> with <code>a`b</code>.</p>"));
                assert!(html.contains(r#"<div role="note" data-markdown-alert="note">"#));
                assert!(!html.contains("/manual/start/"));
                let inset = quoted.unwrap() - ordinary.unwrap();
                assert!((inset - 14.8).abs() < 0.25, "quote inset: {inset}");
                assert_eq!(
                    copied.as_ref(),
                    "## Rendered heading\n\nFolded\r\nparagraph text.\n\n> Quoted preview.\n\n---\n\nStyled **bold** and *italic* beside ~~strike~~.\n\nRun `cargo test` with ``a`b``.\n\n> [!NOTE]\n> A colored callout.",
                );
            }
            assert_eq!(fs::read_to_string(&sample).unwrap(), source);
            assert_eq!(
                Profile::new(&profile).rendered_file_markdown().unwrap(),
                !reopen
            );
        }
    }

    #[test]
    fn file_markdown_mixed_list_keeps_numbering_and_replaces_only_the_task_marker() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("order.md");
        let source = "98. Early item\n99. [x] Completed choice\n1. Final item\n";
        fs::write(&path, source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Ordered fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("order").unwrap();
            let wait_for = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait_for("Open file: order.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for("Show markdown source"));
            assert!(wait_for("Early item"));
            assert!(wait_for("Completed choice"));
            assert!(wait_for("Final item"));
            assert!(wait_for("Toggle task"));
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            let mut labels = Vec::new();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if let Some(label) = &node.label {
                    labels.push((node.role, label.clone()));
                }
                ids.extend(node.children.iter().copied());
            }
            send.send(labels).unwrap();
        });
        app.process_runtime_work();
        let labels = receive.try_recv().unwrap();
        let includes = |needle: &str| labels.iter().any(|(_, label)| label.contains(needle));
        assert!(
            includes("98.") && includes("100.") && !includes("99."),
            "{labels:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }

    #[test]
    fn rendered_gfm_table_has_real_markdown_and_csv_copy_actions() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("measure.md");
        let source = "| Name | Count |\n| --- | ---: |\n| **a,b** | 12 |\n| \"Q\" | |\n";
        fs::write(&path, source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Table fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("measure").unwrap();
            let wait = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait("Open file: measure.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait("Show markdown source"));
            assert!(wait("Copy table"));
            assert!(wait("a,b"));
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            let mut headers = std::collections::BTreeMap::new();
            let mut copy_button = None;
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if node.role == SemanticRole::ColumnHeader
                    && let Some(label) = &node.label
                {
                    headers.insert(label.clone(), node.bounds.origin);
                }
                if node.role == SemanticRole::Button && node.label.as_deref() == Some("Copy table")
                {
                    copy_button = Some(node.bounds);
                }
                ids.extend(node.children.iter().copied());
            }
            send.send((headers, copy_button)).unwrap();
        });
        app.process_runtime_work();
        let (headers, copy_button) = receive.try_recv().unwrap();
        let copy_button = copy_button.expect("visible table copy button");
        let hover_point = Offset::new(
            copy_button.origin.x + copy_button.size.width * 0.5,
            copy_button.origin.y + copy_button.size.height * 0.5,
        );
        assert!((headers["Count"].y - headers["Name"].y).abs() < 0.5);
        assert!(headers["Count"].x - headers["Name"].x >= 65.0);
        for (keyboard, action, expected) in [
            (
                false,
                "Copy as Markdown",
                "| Name | Count |\n| --- | ---: |\n| **a,b** | 12 |\n| \"Q\" |  |",
            ),
            (
                true,
                "Copy as CSV",
                "Name,Count\n\"a,b\",12\n\"\"\"Q\"\"\",",
            ),
        ] {
            interact(&mut app, move |sim| {
                if keyboard {
                    sim.focus("Copied")
                        .or_else(|_| sim.focus("Copy table"))
                        .unwrap();
                    sim.press(Code::ArrowDown).unwrap();
                    sim.press(Code::ArrowDown).unwrap();
                    sim.press(Code::Enter).unwrap();
                } else {
                    sim.click("Copy table").unwrap();
                    sim.click(action).unwrap();
                }
            });
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let copied = runtime
                    .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                    .unwrap()
                    .plain_text_value()
                    .unwrap()
                    .unwrap();
                send.send(copied).unwrap();
            });
            app.process_runtime_work();
            assert_eq!(receive.try_recv().unwrap().as_ref(), expected);
            let window = app.primary_window();
            app.run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
            assert!(
                !app.transient_surfaces(window)
                    .iter()
                    .any(|surface| surface.role == TransientRole::Menu)
            );
        }
        interact(&mut app, |sim| {
            sim.move_mouse_to(Offset::new(700.0, 220.0)).unwrap();
            sim.focus("Copied")
                .or_else(|_| sim.focus("Copy table"))
                .unwrap();
            sim.press(Code::ArrowUp).unwrap();
            sim.press(Code::Escape).unwrap();
            // After dismissal, the trigger regains focus without a synthetic
            // semantic focus request or another pointer click.
            sim.press(Code::ArrowDown).unwrap();
            sim.press(Code::Home).unwrap();
            sim.press(Code::Enter).unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let copied = runtime
                .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                .unwrap()
                .plain_text_value()
                .unwrap()
                .unwrap();
            send.send(copied).unwrap();
        });
        app.process_runtime_work();
        assert_eq!(
            receive.try_recv().unwrap().as_ref(),
            "| Name | Count |\n| --- | ---: |\n| **a,b** | 12 |\n| \"Q\" |  |",
        );
        interact(&mut app, |sim| {
            assert!(
                (0..30).any(|_| {
                    if sim.focus("Copied").is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(15));
                    false
                }),
                "successful clipboard write should display Copied"
            );
        });
        interact(&mut app, move |sim| sim.move_mouse_to(hover_point).unwrap());
        thread::sleep(Duration::from_millis(680));
        let window = app.primary_window();
        app.process_runtime_work();
        let (paint, _) = app
            .run_window_frame_at(
                window,
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        assert!(
            app.transient_surfaces(window)
                .iter()
                .any(|surface| surface.role == TransientRole::Tooltip),
            "the approved hover interval must present the Copied tooltip, not just update the button label"
        );

        let expected = incular::text::TextEngine::with_shared(|engine| {
            engine
                .layout(
                    "Copied",
                    &crate::typography::interface().font_size(12.0),
                    None,
                    TextAlign::Start,
                )
                .lines[0]
                .runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
                .collect::<Vec<_>>()
        });
        let mut transforms = vec![incular::core::Transform::IDENTITY];
        assert!(
            incular::rendering::expand_pictures(paint.commands()).any(|command| match command {
                incular::rendering::PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                    false
                }
                incular::rendering::PaintCommand::PopTransform => {
                    transforms.pop();
                    false
                }
                incular::rendering::PaintCommand::GlyphRun { run, .. } if run.font_size == 12.0 => {
                    let at = transforms.last().unwrap().transform_point(run.origin);
                    (hover_point.x - 70.0..hover_point.x + 20.0).contains(&at.x)
                        && (hover_point.y - 56.0..hover_point.y).contains(&at.y)
                        && run
                            .glyphs
                            .iter()
                            .map(|glyph| glyph.id)
                            .eq(expected.iter().copied())
                }
                _ => false,
            }),
            "the temporary message must actually paint the expected Copied caption above the trigger"
        );
        interact(&mut app, |sim| {
            sim.move_mouse_to(Offset::new(700.0, 220.0)).unwrap()
        });
        thread::sleep(Duration::from_millis(580));
        interact(&mut app, |sim| {
            assert!(
                sim.focus("Copy table").is_ok(),
                "Copied should reset to Copy table"
            );
            assert!(sim.focus("Copied").is_err());
        });
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }

    #[test]
    fn markdown_file_chip_copies_authored_link_and_opens_the_exact_relative_line() {
        verify_markdown_chip("See [notes.txt](../notes.txt#L75) today.\n", "notes.txt");
    }

    #[test]
    fn markdown_code_chip_copies_its_backticks_and_opens_a_workspace_root_path() {
        verify_markdown_chip(
            "See `src/many_monospace_path_components_for_the_fixture/more_long_folder_names_for_testing/a_third_long_folder_name_for_rendering/some_other_long_directory_component/notes.txt:75` today.\n",
            "src/many_monospace_path_components_for_the_fixture/more_long_folder_names_for_testing/a_third_long_folder_name_for_rendering/some_other_long_directory_component/notes.txt",
        );
    }

    fn verify_markdown_chip(source: &'static str, target_file: &'static str) {
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("docs")).unwrap();
        let markdown = root.join("docs/guide.md");
        fs::write(&markdown, source).unwrap();
        let file = root.join(target_file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let note = (1..=130)
            .map(|i| format!("Note line {i}\n"))
            .collect::<String>();
        fs::write(&file, &note).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Link fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("guide").unwrap();
            let wait = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait("Open file: docs/guide.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait("Show markdown source"));
            assert!(wait("notes.txt · L75"));
        });
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(1280.0, 800.0));
        let flush = |app: &mut Application| {
            app.process_runtime_work();
            app.run_window_frame_at(window, bounds, Instant::now())
                .unwrap()
                .unwrap();
        };
        flush(&mut app);
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if node.role == SemanticRole::Link
                    && node.label.as_deref() == Some("notes.txt · L75")
                {
                    send.send(node.bounds).unwrap();
                    return;
                }
                ids.extend(node.children.iter().copied());
            }
        });
        app.process_runtime_work();
        let bounds_chip = receive.try_recv().unwrap();
        let (list, _) = app
            .run_window_frame_at(window, bounds, Instant::now())
            .unwrap()
            .unwrap();
        let mut transforms = vec![incular::core::Transform::IDENTITY];
        let mut leading_ink = false;
        let mut trailing_ink = false;
        let mut nearby = Vec::new();
        let chip_left = bounds_chip.origin.x;
        let chip_right = chip_left + bounds_chip.size.width;
        for command in incular::rendering::expand_pictures(list.commands()) {
            match command {
                incular::rendering::PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                }
                incular::rendering::PaintCommand::PopTransform => {
                    transforms.pop();
                }
                incular::rendering::PaintCommand::GlyphRun { run, color } => {
                    for glyph in run.glyphs.iter() {
                        let at = transforms.last().unwrap().transform_point(Offset::new(
                            run.origin.x + glyph.offset.x,
                            run.origin.y - glyph.offset.y,
                        ));
                        if (chip_left - 70.0..chip_right + 70.0).contains(&at.x)
                            && (bounds_chip.origin.y - 20.0..bounds_chip.origin.y + 45.0)
                                .contains(&at.y)
                        {
                            nearby.push((at, *color, run.font_size));
                        }
                        if *color == crate::file_markdown_view::markdown_ink_color()
                            && run.font_size == 14.0
                            && (bounds_chip.origin.y - 3.0
                                ..bounds_chip.origin.y + bounds_chip.size.height + 3.0)
                                .contains(&at.y)
                        {
                            leading_ink |= (chip_left - 70.0..chip_left - 1.0).contains(&at.x);
                            trailing_ink |= (chip_right..chip_right + 70.0).contains(&at.x);
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(
            leading_ink && trailing_ink,
            "ordinary dark prose must paint on both sides of a file chip, rect {bounds_chip:?}, leading {leading_ink}, trailing {trailing_ink}, glyphs {nearby:?}"
        );
        let has_hover_underline = |app: &mut Application| {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(window, bounds, Instant::now())
                .unwrap()
                .unwrap();
            let mut transforms = vec![incular::core::Transform::IDENTITY];
            incular::rendering::expand_pictures(display.commands()).any(|command| match command {
                incular::rendering::PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                    false
                }
                incular::rendering::PaintCommand::PopTransform => {
                    transforms.pop();
                    false
                }
                incular::rendering::PaintCommand::RRect {
                    rrect,
                    brush: incular::rendering::Brush::Solid(color),
                } if *color == Color::rgba(0, 109, 128, 255) => {
                    let at = transforms
                        .last()
                        .unwrap()
                        .transform_point(rrect.rect.origin);
                    rrect.rect.size.height == 1.0
                        && rrect.rect.size.width > 50.0
                        && (chip_left + 10.0..chip_right).contains(&at.x)
                        && (bounds_chip.origin.y..bounds_chip.origin.y + 24.0).contains(&at.y)
                }
                _ => false,
            })
        };
        assert!(
            !has_hover_underline(&mut app),
            "resting chip is not visibly underlined"
        );
        interact(&mut app, move |sim| {
            sim.move_mouse_to(Offset::new(
                bounds_chip.origin.x + bounds_chip.size.width / 2.0,
                bounds_chip.origin.y + bounds_chip.size.height / 2.0,
            ))
            .unwrap()
        });
        assert!(
            has_hover_underline(&mut app),
            "actual pointer hover underlines the label, not the icon"
        );
        interact(&mut app, |sim| {
            sim.move_mouse_to(Offset::new(700.0, 220.0)).unwrap()
        });
        assert!(
            !has_hover_underline(&mut app),
            "underline leaves with the pointer"
        );
        let point = Offset::new(
            bounds_chip.origin.x - 12.0,
            bounds_chip.origin.y + bounds_chip.size.height / 2.0,
        );
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            app.handle_window_event(WindowEvent::platform(
                window,
                incular::platform::PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 1,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Down {
                        PRIMARY_POINTER_BUTTON
                    } else {
                        0
                    },
                    button: Some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position: point,
                }),
            ));
        }
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.press_key(KeyboardKey::Character("c".into()), Code::KeyC)
                .unwrap();
            sim.key_up(primary).unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let copied = runtime
                .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                .unwrap()
                .plain_text_value()
                .unwrap()
                .unwrap();
            send.send(copied).unwrap();
        });
        app.process_runtime_work();
        assert_eq!(receive.try_recv().unwrap().as_ref(), source.trim_end());
        interact(&mut app, move |sim| {
            sim.click("notes.txt · L75").unwrap();
            let editor = format!("Edit file: {target_file}");
            for _ in 0..95 {
                if sim.focus(&editor).is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("the chip did not open its workspace-relative file");
        });
        let (paint, _) = app
            .run_window_frame_at(window, bounds, Instant::now())
            .unwrap()
            .unwrap();
        let mut transforms = vec![incular::core::Transform::IDENTITY];
        let mut reveal_bands = Vec::new();
        let leaf_crumb = incular::text::TextEngine::with_shared(|engine| {
            let style = crate::typography::interface()
                .font_size(12.0)
                .font_weight(FontWeight::W500);
            engine
                .layout("notes.txt", &style, None, TextAlign::Start)
                .lines[0]
                .runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
                .collect::<Vec<_>>()
        });
        let mut current_crumb_is_visible = false;
        for command in incular::rendering::expand_pictures(paint.commands()) {
            match command {
                incular::rendering::PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform));
                }
                incular::rendering::PaintCommand::PopTransform => {
                    transforms.pop();
                }
                incular::rendering::PaintCommand::RRect {
                    rrect,
                    brush: incular::rendering::Brush::Solid(color),
                } if *color == Color::rgba(225, 237, 255, 255)
                    || *color == Color::rgba(213, 230, 255, 255) =>
                {
                    let at = transforms
                        .last()
                        .unwrap()
                        .transform_point(rrect.rect.origin);
                    reveal_bands.push((at.y, rrect.rect.size.width));
                }
                incular::rendering::PaintCommand::GlyphRun { run, color }
                    if *color == Color::rgba(24, 24, 27, 255) && run.font_size == 12.0 =>
                {
                    let origin = transforms.last().unwrap().transform_point(run.origin);
                    current_crumb_is_visible |= (740.0..1160.0).contains(&origin.x)
                        && (38.0..72.0).contains(&origin.y)
                        && run
                            .glyphs
                            .iter()
                            .map(|glyph| glyph.id)
                            .eq(leaf_crumb.iter().copied());
                }
                _ => {}
            }
        }
        assert!(
            current_crumb_is_visible,
            "the exact active filename should paint in the visible breadcrumb lane"
        );
        assert_eq!(reveal_bands.len(), 2, "expected line and gutter bands");
        assert!(
            (340.0..515.0).contains(&reveal_bands[0].0),
            "{reveal_bands:?}"
        );
        assert!(
            (reveal_bands[0].0 - reveal_bands[1].0).abs() < 0.1,
            "{reveal_bands:?}"
        );
        assert!(reveal_bands[0].1 > 200.0 && reveal_bands[1].1 < 60.0);
        interact(&mut app, |sim| sim.type_text("Checked ").unwrap());
        let expected = note.replacen("Note line 75\n", "Checked Note line 75\n", 1);
        let start = Instant::now();
        loop {
            flush(&mut app);
            if fs::read_to_string(&file).unwrap() == expected {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "the file link did not focus its exact line"
            );
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(fs::read_to_string(markdown).unwrap(), source);
    }

    #[test]
    fn wide_markdown_table_responds_to_real_horizontal_wheel_without_editing() {
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("wide-table.md");
        let source = format!(
            "| First header | Second header |\n| --- | --- |\n| {} | {} |\n",
            "M".repeat(105),
            "W".repeat(105)
        );
        fs::write(&file, &source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Wide table fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("wide-table").unwrap();
            let wait = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait("Open file: wide-table.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait("Show markdown source"));
            assert!(wait("Copy table"));
        });
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(1280.0, 800.0));
        let snapshot = |app: &mut Application| {
            app.process_runtime_work();
            let (display, _) = app
                .run_window_frame_at(window, bounds, Instant::now())
                .unwrap()
                .unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let semantics = runtime.tree().semantics();
                let mut ids = semantics.roots().to_vec();
                let mut found = None;
                while let Some(id) = ids.pop() {
                    let Some(node) = semantics.node(id) else {
                        continue;
                    };
                    if node.role == SemanticRole::ColumnHeader
                        && node.label.as_deref() == Some("First header")
                    {
                        found = Some(node.bounds);
                        break;
                    }
                    ids.extend(node.children.iter().copied());
                }
                send.send(found).unwrap();
            });
            app.process_runtime_work();
            (receive.try_recv().unwrap(), painted_text_runs(&display))
        };
        let (initial, initial_runs) = snapshot(&mut app);
        let initial = initial.expect("first column is accessible before scrolling");
        let (before, header_glyphs) = initial_runs
            .iter()
            .find(|(origin, _)| {
                (origin.x - initial.origin.x).abs() < 1.0
                    && origin.y >= initial.origin.y
                    && origin.y < initial.origin.y + initial.size.height
            })
            .expect("identify the first header's real paint run using initial accessible bounds");
        let point = Offset::new(840.0, initial.origin.y + 22.0);
        let mut after = *before;
        for dx in [-150.0, 150.0] {
            app.handle_window_event(WindowEvent::platform(
                window,
                incular::platform::PlatformEvent::Input(InputEvent::ScrollAt {
                    position: point,
                    delta: Offset::new(dx, 0.0),
                }),
            ));
            let (_, runs) = snapshot(&mut app);
            after = runs
                .iter()
                .find(|(origin, glyphs)| {
                    glyphs == header_glyphs && (origin.y - before.y).abs() < 0.5
                })
                .expect("the same header is retained and painted under the horizontal clip")
                .0;
            if after.x < before.x - 20.0 {
                break;
            }
        }
        assert!(
            after.x < before.x - 20.0,
            "horizontal paint position did not move: {before:?} -> {after:?}"
        );
        assert!((after.y - before.y).abs() < 0.5);
        assert_eq!(fs::read_to_string(file).unwrap(), source);
    }

    #[test]
    fn nested_file_markdown_shows_reference_marker_families_and_copies_the_tree() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("nested.md");
        let source = "1. Parent item\n   1. Child item\n      1. Leaf item\n   2. [ ] Next task\n2. Peer item\n";
        fs::write(&path, source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Nested fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("nested").unwrap();
            let wait = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait("Open file: nested.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait("Show markdown source"));
            assert!(wait("Parent item"));
            assert!(wait("Child item"));
            assert!(wait("Leaf item"));
            assert!(wait("Next task"));
            sim.click("Child item").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.press_key(KeyboardKey::Character("c".into()), Code::KeyC)
                .unwrap();
            sim.key_up(primary).unwrap();
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            let mut labels = std::collections::BTreeMap::new();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if let Some(label) = &node.label {
                    labels.insert(label.clone(), node.bounds.origin);
                }
                ids.extend(node.children.iter().copied());
            }
            let clipboard = runtime
                .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                .unwrap()
                .plain_text_value()
                .unwrap()
                .unwrap();
            send.send((labels, clipboard)).unwrap();
        });
        app.process_runtime_work();
        let (labels, clipboard) = receive.try_recv().unwrap();
        assert!(
            labels.contains_key("a.") && labels.contains_key("i."),
            "{labels:?}"
        );
        assert!(!labels.contains_key("b."));
        assert!((labels["Child item"].x - labels["Parent item"].x - 20.0).abs() < 0.5);
        assert!((labels["Leaf item"].x - labels["Child item"].x - 20.0).abs() < 0.5);
        for [first, second] in [
            ("Parent item", "Child item"),
            ("Child item", "Leaf item"),
            ("Leaf item", "Next task"),
            ("Next task", "Peer item"),
        ]
        .map(|(a, b)| [a, b])
        {
            let difference = labels[second].y - labels[first].y;
            assert!(
                (32.0..=35.0).contains(&difference),
                "{first} -> {second}: {difference}"
            );
        }
        assert_eq!(clipboard.as_ref(), source.trim_end_matches('\n'));
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }

    #[test]
    fn rendered_plain_code_copies_literal_bytes_and_uses_its_own_wrap_control() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("literal.md");
        let code = "  $ literal /local/@value\nline with trailing spaces  \n";
        let source = format!("# Example\n\n```text\n{code}\n```\n");
        fs::write(&path, &source).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Literal fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("literal").unwrap();
            let wait_for = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait_for("Open file: literal.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for("Show markdown source"));
            assert!(wait_for("Disable line wrap"));
            sim.click("Disable line wrap").unwrap();
            assert!(wait_for("Wrap lines"));
            sim.click("Wrap lines").unwrap();
            assert!(wait_for("Disable line wrap"));
            sim.click("Copy code").unwrap();
            assert!(sim.focus("Run in terminal").is_err());
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let copied = runtime
                .read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
                .unwrap()
                .plain_text_value()
                .unwrap()
                .unwrap();
            send.send(copied).unwrap();
        });
        app.process_runtime_work();
        assert_eq!(receive.try_recv().unwrap().as_ref(), code);
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }

    #[test]
    fn rendered_file_task_click_and_keyboard_save_only_the_marker() {
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("tasks.md");
        let unchecked = "\u{feff}---\r\nprivate: 🧪\r\n---\r\n# Résumé\r\n\r\n- [ ] **Review pull requests**\r\n";
        let checked = unchecked.replacen("[ ]", "[x]", 1);
        fs::write(&path, unchecked).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Task fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();

        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("tasks").unwrap();
            let wait_for = |name| {
                (0..95).any(|_| {
                    if sim.focus(name).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(wait_for("Open file: tasks.md"));
            sim.press(Code::Enter).unwrap();
            assert!(wait_for("Show markdown source"));
            assert!(wait_for("Review pull requests"));
        });
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(1280.0, 800.0));
        let flush = |app: &mut Application| {
            app.process_runtime_work();
            app.run_window_frame_at(window, bounds, Instant::now())
                .unwrap()
                .unwrap();
        };
        flush(&mut app);
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if node.role == SemanticRole::Checkbox
                    && node.label.as_deref() == Some("Toggle task")
                {
                    send.send(node.bounds).unwrap();
                    return;
                }
                ids.extend(node.children.iter().copied());
            }
        });
        app.process_runtime_work();
        let target = receive.try_recv().unwrap();
        let position = Offset::new(
            target.origin.x + target.size.width / 2.0,
            target.origin.y + target.size.height / 2.0,
        );
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            app.handle_window_event(WindowEvent::platform(
                window,
                incular::platform::PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 1,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Down {
                        PRIMARY_POINTER_BUTTON
                    } else {
                        0
                    },
                    button: Some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position,
                }),
            ));
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            unchecked,
            "not a synchronous overwrite"
        );
        let wait_disk = |app: &mut Application, expected: &str| {
            let start = Instant::now();
            loop {
                flush(app);
                if fs::read_to_string(&path).unwrap() == expected {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(4),
                    "task edit did not reach the owner-scoped saver"
                );
                thread::sleep(Duration::from_millis(16));
            }
        };
        wait_disk(&mut app, &checked);
        // No synthetic focus call after the click or the checked-state rebuild.
        interact(&mut app, |sim| sim.press(Code::Space).unwrap());
        wait_disk(&mut app, unchecked);
    }

    #[test]
    fn rendered_file_tasks_respect_the_read_only_path_and_stale_source() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let source = "# Shared fixture\r\n\r\n- [X] Approved\r\n";
        let shared = root.join("shared.md");
        fs::write(&shared, source).unwrap();
        fs::hard_link(&shared, tmp.0.join("outside-link.md")).unwrap();
        let local = root.join("owned.md");
        fs::write(&local, source).unwrap();
        let snapshot =
            butler::project_file_edit::open_edit(&root, std::path::Path::new("owned.md")).unwrap();
        let editor = crate::file_editor::Editor::new(snapshot);
        let draft = editor.draft_text();
        assert_eq!(draft, source.replace("\r\n", "\n"));
        let marker = butler::file_markdown_source::task_markers(&draft)[0];
        editor.toggle_rendered_task("# Previous view\r\n- [X] Different item", marker);
        assert_eq!(editor.draft_text(), draft);
        assert_eq!(editor.phase(), butler::project_file_edit::SavePhase::Clean);
        LocalProjects::new(&profile)
            .open_named(&root, "Task fixture")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        Profile::new(&profile)
            .save_rendered_file_markdown(true)
            .unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("shared").unwrap();
            for _ in 0..95 {
                if sim.focus("Open file: shared.md").is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            sim.press(Code::Enter).unwrap();
            for _ in 0..95 {
                if sim.focus("Approved").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("read-only task text not displayed");
        });
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let semantics = runtime.tree().semantics();
            let mut ids = semantics.roots().to_vec();
            while let Some(id) = ids.pop() {
                let Some(node) = semantics.node(id) else {
                    continue;
                };
                if node.role == SemanticRole::Checkbox
                    && node.label.as_deref() == Some("Toggle task")
                {
                    send.send((node.state.enabled, node.state.checked)).unwrap();
                    return;
                }
                ids.extend(node.children.iter().copied());
            }
        });
        app.process_runtime_work();
        assert_eq!(receive.try_recv().unwrap(), (false, Some(true.into())));
        assert_eq!(fs::read_to_string(&shared).unwrap(), source);
        assert_eq!(
            fs::read_to_string(tmp.0.join("outside-link.md")).unwrap(),
            source
        );
    }

    #[test]
    fn file_picker_opens_real_read_only_project_text_and_closes_without_writing() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        let sample = root.join("src/fixture.rs");
        let original = "// File preview fixture
let preview_anchor = 73;
";
        fs::write(&sample, original).unwrap();
        std::fs::hard_link(&sample, root.join("linked-copy.rs")).unwrap();
        LocalProjects::new(&profile)
            .open_named(&root, "Preview Project")
            .unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.focus("Toggle main sidebar").unwrap();
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("p".into()), Code::KeyP)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("srcf").unwrap();
            let wait_for = |label| {
                (0..75).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            assert!(
                wait_for("Open file: src/fixture.rs"),
                "real relative path result"
            );
            sim.press(Code::Enter).unwrap();
            assert!(
                wait_for("let preview_anchor = 73;"),
                "real file contents preview"
            );
            sim.focus("Show file: src/fixture.rs").unwrap();
            sim.click("Close file preview").unwrap();
            assert!(sim.focus("let preview_anchor = 73;").is_err());
            sim.focus("Preview Project").unwrap();
        });
        assert_eq!(fs::read_to_string(sample).unwrap(), original);
    }

    #[test]
    fn go_to_file_on_empty_landing_can_return_to_the_same_palette_query() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("quick open").unwrap();
            sim.focus("Go to file").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Open a project to search its files.").unwrap();
            sim.press(Code::Escape).unwrap();
            sim.focus("Go to file").unwrap();
            assert!(sim.focus("New project").is_err());
        });
        assert!(!profile.join("local-projects").exists());
    }

    #[test]
    fn command_palette_matches_only_working_settings_routes_and_preserves_values() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let saved = Profile::new(&profile);
        saved.complete_onboarding().unwrap();
        saved
            .save_add_project_base_directory("Configured Folder")
            .unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let open = || {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                    .unwrap();
                sim.key_up(primary).unwrap();
            };
            open();
            assert!(sim.focus("Open setting: Clone into host folders").is_err());
            sim.type_text("ghq").unwrap();
            sim.focus("Open setting: Clone into host folders").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Add project base directory").unwrap();
            sim.focus("Clone into host folders").unwrap();
            sim.click("Back to workspace").unwrap();
            open();
            sim.type_text("third-party notices").unwrap();
            sim.focus("Open setting: Open source licenses").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.click("View licenses").unwrap();
            sim.focus("Third-party notices").unwrap();
        });
        assert_eq!(
            saved.add_project_base_directory().unwrap(),
            "Configured Folder"
        );
        assert!(!profile.join("local-projects").exists());
    }

    #[test]
    fn command_palette_finds_the_rank_51_message_across_two_projects() {
        use std::{
            thread,
            time::{Duration, UNIX_EPOCH},
        };
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let registry = LocalProjects::new(&profile);
        let secondary = tmp.0.join("secondary");
        let primary = tmp.0.join("primary");
        fs::create_dir_all(&secondary).unwrap();
        fs::create_dir_all(&primary).unwrap();
        let secondary = registry.open_named(&secondary, "Archive Project").unwrap();
        let primary = registry.open_named(&primary, "Current Project").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let mut created = Vec::new();
        for index in 0..51 {
            let (project, reply) = match index {
                49 => (&primary, "The ivory compass points east."),
                50 => (&secondary, "The sandstone prism casts a shadow."),
                _ => (&primary, "A routine response with no unique phrases."),
            };
            let saved = Conversation {
                id: uuid::Uuid::new_v4(),
                workspace: Workspace::Local(project.root.clone()),
                prompt: format!("Saved thread {}", index + 1),
                reply: reply.into(),
                follow_ups: Vec::new(),
                worktree: None,
            };
            store.save(&saved).unwrap();
            let record = profile.join("threads").join(format!("{}.json", saved.id));
            fs::File::options()
                .write(true)
                .open(record)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(10_000 - index as u64))
                .unwrap();
            created.push(saved);
        }
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let main = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let toggle = || {
                sim.key_down(main).unwrap();
                sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                    .unwrap();
                sim.key_up(main).unwrap();
            };
            let wait_for = |label| {
                (0..85).any(|_| {
                    if sim.focus(label).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                })
            };
            toggle();
            sim.type_text("ivory compass").unwrap();
            assert!(
                wait_for("Open matching message in Saved thread 50"),
                "rank-50 positive control"
            );
            toggle();
            toggle();
            sim.type_text("sandstone prism").unwrap();
            assert!(
                wait_for("Open matching message in Saved thread 51"),
                "rank-51 saved message must not be lost merely due to recency"
            );
            sim.press(Code::Enter).unwrap();
            sim.focus("New thread in Archive Project").unwrap();
            sim.focus("1/1").unwrap();
        });
        assert_eq!(
            store.load(created[50].id).unwrap(),
            Some(created[50].clone())
        );
        assert_eq!(fs::read_dir(primary.root).unwrap().count(), 0);
        assert_eq!(fs::read_dir(secondary.root).unwrap().count(), 0);
    }

    #[test]
    fn command_palette_can_jump_to_a_matching_saved_message_in_another_project() {
        use butler::threads::Exchange;
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let other = tmp.0.join("secondary");
        let first = tmp.0.join("primary");
        for root in [&other, &first] {
            fs::create_dir_all(root).unwrap();
        }
        let registry = LocalProjects::new(&profile);
        let other = registry.open_named(&other, "Secondary Project").unwrap();
        registry.open_named(&first, "Primary Project").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let saved = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(other.root.clone()),
            prompt: "Release checklist".into(),
            reply: "Open the ordinary notes.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&saved).unwrap();
        let stored = store
            .append(
                &saved,
                Exchange {
                    prompt: "Continue the checklist".into(),
                    reply: "The sandstone prism matches this step.".into(),
                },
            )
            .unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(primary).unwrap();
            sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                .unwrap();
            sim.key_up(primary).unwrap();
            sim.type_text("sandstone prism").unwrap();
            let label = "Open matching message in Release checklist";
            let found = (0..80).any(|_| {
                if sim.focus(label).is_ok() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
                false
            });
            assert!(
                found,
                "qualified local query should search saved messages in the second project"
            );
            sim.click(label).unwrap();
            sim.focus("New thread in Secondary Project").unwrap();
            sim.focus("1/1").unwrap();
            sim.focus("The sandstone prism matches this step.").unwrap();
        });
        assert_eq!(store.load(saved.id).unwrap().unwrap(), stored);
        assert_eq!(fs::read_dir(first).unwrap().count(), 0);
        assert_eq!(fs::read_dir(other.root).unwrap().count(), 0);
    }

    #[test]
    fn command_palette_projects_use_registered_paths_and_open_latest_thread_or_fresh_draft() {
        use std::{thread, time::Duration};
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let first = tmp.0.join("blank-workspace-path");
        let second = tmp.0.join("external-workspace-path");
        for root in [&first, &second] {
            fs::create_dir_all(root).unwrap();
        }
        let registry = LocalProjects::new(&profile);
        let second = registry.open_named(&second, "Secondary Project").unwrap();
        let first = registry.open_named(&first, "Primary Project").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let saved = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(second.root),
            prompt: "Project planning".into(),
            reply: "This is the most recently used saved thread.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&saved).unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let search_project = |query, result| {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                    .unwrap();
                sim.key_up(primary).unwrap();
                sim.type_text(query).unwrap();
                let found = (0..50).any(|_| {
                    if sim.focus(result).is_ok() {
                        return true;
                    }
                    thread::sleep(Duration::from_millis(10));
                    false
                });
                assert!(found);
                sim.click(result).unwrap();
            };
            search_project("external-workspace-path", "Open project: Secondary Project");
            sim.focus("This is the most recently used saved thread.")
                .unwrap();
            search_project("blank-workspace-path", "Open project: Primary Project");
            sim.focus("What should we work on?").unwrap();
            sim.focus("Primary Project").unwrap();
            assert!(
                sim.focus("This is the most recently used saved thread.")
                    .is_err()
            );
        });
        assert_eq!(registry.list().unwrap()[0], first);
        assert_eq!(store.load(saved.id).unwrap().unwrap(), saved);
        assert_eq!(fs::read_dir(first.root).unwrap().count(), 0);
    }

    #[test]
    fn command_palette_find_and_scratch_share_the_real_workspace_routes() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("workspace");
        fs::create_dir_all(&root).unwrap();
        let registry = LocalProjects::new(&profile);
        let project = registry.open_named(&root, "Project Working").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let store = ThreadStore::new(&profile);
        let saved = Conversation {
            id: uuid::Uuid::new_v4(),
            workspace: Workspace::Local(project.root.clone()),
            prompt: "Needle search route".into(),
            reply: "Needle appears again.".into(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        store.save(&saved).unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            let open = || {
                sim.key_down(primary).unwrap();
                sim.press_key(KeyboardKey::Character("k".into()), Code::KeyK)
                    .unwrap();
                sim.key_up(primary).unwrap();
            };
            sim.click("Open thread: Needle search route").unwrap();
            open();
            sim.type_text("find in current").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.type_into("Find in thread", "Needle").unwrap();
            sim.focus("1/2").unwrap();
            sim.press(Code::Escape).unwrap();
            open();
            sim.type_text("without a project").unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("No project").unwrap();
            sim.focus("Enable a provider in Settings to send a message")
                .unwrap();
            assert!(sim.focus("Needle appears again.").is_err());
        });
        assert_eq!(registry.list().unwrap()[0], project);
        assert_eq!(store.load(saved.id).unwrap().unwrap(), saved);
        assert!(!profile.join("scratch").exists());
    }

    #[test]
    fn new_without_project_accelerator_works_from_the_title_bar() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let root = tmp.0.join("workspace");
        fs::create_dir_all(&root).unwrap();
        let registry = LocalProjects::new(&profile);
        let project = registry.open_named(&root, "Project Working").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            let primary = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.focus("Toggle main sidebar").unwrap();
            sim.key_down(primary).unwrap();
            sim.key_down(Code::AltLeft).unwrap();
            sim.press_key(KeyboardKey::Character("n".into()), Code::KeyN)
                .unwrap();
            sim.key_up(Code::AltLeft).unwrap();
            sim.key_up(primary).unwrap();
            sim.focus("No project").unwrap();
        });
        assert_eq!(registry.list().unwrap()[0], project);
        assert!(!profile.join("scratch").exists());
    }

    #[test]
    fn opens_settings_from_the_empty_workspace_footer() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.focus("Settings").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Enable Cursor").unwrap();
            sim.click("Back to workspace").unwrap();
            sim.focus("Start without a project").unwrap();
        });
    }

    #[test]
    fn traverses_children_and_imports_the_displayed_directory() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let root = home.join("Category").join("Browsable project");
        let profile = tmp.0.join("profile");
        fs::create_dir_all(&root).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.click("Category").unwrap();
            sim.click("Browsable project").unwrap();
            sim.click("Add folder").unwrap();
        });
        let projects = LocalProjects::new(profile).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].root, root.real_path().unwrap());
    }

    #[test]
    fn local_folder_typing_filters_and_browsing_does_not_register() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let alpha = home.join("Alpha");
        let nested = alpha.join("Nested");
        let profile = tmp.0.join("profile");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir(home.join("Alpine")).unwrap();
        fs::create_dir(home.join(".hidden")).unwrap();
        fs::write(home.join("Alphanumeric"), "not a directory").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(home.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            let edit = |text: &str| {
                sim.focus("Absolute folder path").unwrap();
                let modifier = if cfg!(target_os = "macos") {
                    Code::MetaLeft
                } else {
                    Code::ControlLeft
                };
                sim.key_down(modifier).unwrap();
                sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                    .unwrap();
                sim.key_up(modifier).unwrap();
                sim.type_text(text).unwrap();
            };
            let root = format!("{}{}", home.display(), std::path::MAIN_SEPARATOR);
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            assert!(sim.focus(".hidden").is_err());
            assert!(sim.focus("Alphanumeric").is_err());
            edit(&format!("{root}alpi"));
            sim.focus("Alpine").unwrap();
            assert!(sim.focus("Alpha").is_err());
            edit(&format!("{root}.h"));
            sim.focus(".hidden").unwrap();
            assert!(sim.focus("Alpha").is_err());
            edit(&root);
            sim.focus("Alpha").unwrap();
            sim.focus("Alpine").unwrap();
            assert!(sim.focus(".hidden").is_err());
            edit(&format!("{root}missing{}", std::path::MAIN_SEPARATOR));
            assert!(sim.focus("Alpha").is_err());
            edit(&format!("{root}alph"));
            sim.click("Alpha").unwrap();
            sim.focus("Nested").unwrap();
            assert!(sim.focus("Alpine").is_err());
            sim.focus("Add folder").unwrap();
        });
        assert!(LocalProjects::new(profile).list().unwrap().is_empty());
        assert!(nested.is_dir());
    }

    #[test]
    fn local_folder_tab_extends_the_prefix_then_descends_without_opening() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let profile = tmp.0.join("profile");
        fs::create_dir_all(home.join("Alpha")).unwrap();
        fs::create_dir_all(home.join("Alpine").join("Nested")).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(home.clone()), "Fixture".into()).unwrap();
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            // The picker takes edit focus without clicking the field.
            sim.type_text(format!("{}{}a", home.display(), std::path::MAIN_SEPARATOR))
                .unwrap();
            sim.press("Tab".parse().unwrap()).unwrap();
            // Tab completes "a" to "Alp" and keeps the text input focused;
            // otherwise this appended "i" could not select Alpine.
            sim.type_text("i").unwrap();
            sim.press("Tab".parse().unwrap()).unwrap();
            assert!(sim.focus("Alpha").is_err());
            sim.focus("Nested").unwrap();
            sim.focus("Add folder").unwrap();
            sim.click("Close").unwrap();
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            // Reopening creates a new edit route. The old path must not
            // survive and the first keystrokes still reach the new editor.
            sim.type_text("alpha").unwrap();
            assert!(sim.focus("Alpine").is_err());
            sim.focus("Alpha").unwrap();
        });
        assert!(LocalProjects::new(profile).list().unwrap().is_empty());
    }

    #[test]
    fn local_folder_arrows_enter_and_tab_browse_without_registering() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let profile = tmp.0.join("profile");
        fs::create_dir_all(home.join("Alpha").join("Alpha child")).unwrap();
        fs::create_dir_all(home.join("Alpine").join("Alpine child")).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            // Down chooses Parent. Up clears at the first row;
            // the next Up enters the list at its last row, Alpine.
            sim.press(Code::ArrowDown).unwrap();
            sim.press(Code::ArrowUp).unwrap();
            sim.press(Code::ArrowUp).unwrap();
            sim.press(Code::Enter).unwrap();
            assert!(sim.focus("Alpha child").is_err());
            sim.focus("Alpine child").unwrap();

            // Restore the editor focus for this test because checking the
            // accessible row above moved it. Select the parent with Tab.
            sim.focus("Absolute folder path").unwrap();
            sim.press(Code::ArrowDown).unwrap();
            sim.press(Code::Tab).unwrap();
            assert!(sim.focus("Alpine child").is_err());
            sim.focus("Alpha").unwrap();
            sim.focus("Alpine").unwrap();
        });
        assert!(LocalProjects::new(profile).list().unwrap().is_empty());
    }

    #[test]
    fn local_folder_create_add_is_explicit_and_reopens_the_exact_empty_folder() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        let home = tmp.0.join("Home");
        let target = home.join("Parent").join("Typed Folder");
        fs::create_dir_all(home.join("Sibling navigation")).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        let forbidden_during_browse = target.clone();
        let registry = profile.join("local-projects");
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.type_text(forbidden_during_browse.to_str().unwrap())
                .unwrap();
            sim.focus("Create and add folder").unwrap();
            assert!(!forbidden_during_browse.exists());
            assert!(!registry.exists());
            sim.click("Create and add folder").unwrap();
            for _ in 0..100 {
                if sim.focus("Open provider settings").is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("created folder did not activate");
        });
        let saved = LocalProjects::new(&profile).list().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].root, target.real_path().unwrap());
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        drop(app);
        let mut reopened = application(Some(profile), None, "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| sim.focus("Typed Folder").unwrap());
    }

    #[test]
    fn local_folder_enter_adds_the_typed_existing_directory_with_the_right_modifier() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let root = home.join("Import me");
        let other = tmp.0.join("Other");
        let profile = tmp.0.join("profile");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(root.join("keep.txt"), b"unchanged").unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        let typed = root.to_string_lossy().into_owned();
        let other_path = other.to_string_lossy().into_owned();
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            // Backspace on an empty browse query goes back to Sources.
            sim.press(Code::Backspace).unwrap();
            sim.click("Local folder").unwrap();
            sim.type_text(format!("{typed}/keep.txt")).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Absolute folder path").unwrap();
            let modifier = if cfg!(target_os = "macos") {
                Code::MetaLeft
            } else {
                Code::ControlLeft
            };
            sim.key_down(modifier).unwrap();
            sim.press_key(KeyboardKey::Character("a".into()), Code::KeyA)
                .unwrap();
            sim.key_up(modifier).unwrap();
            sim.type_text(typed).unwrap();
            sim.press(Code::ArrowDown).unwrap(); // Highlights parent, not the typed target.
            sim.key_down(modifier).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.key_up(modifier).unwrap();
            sim.focus("Import me").unwrap();
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.type_text(other_path).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Other").unwrap();
        });
        let projects = LocalProjects::new(profile).list().unwrap();
        let roots: Vec<_> = projects.into_iter().map(|project| project.root).collect();
        assert_eq!(
            roots,
            [other.real_path().unwrap(), root.real_path().unwrap()]
        );
        assert!(!root.with_file_name("Import me-missing").exists());
        assert_eq!(fs::read(root.join("keep.txt")).unwrap(), b"unchanged");
    }

    #[test]
    fn local_folder_accepts_home_paths_and_uses_the_real_directory_name() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let root = home.join("Alpha");
        let profile = tmp.0.join("profile");
        fs::create_dir_all(root.join("Nested")).unwrap();
        fs::create_dir(home.join("Beta")).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            sim.type_text("~/al").unwrap();
            assert!(sim.focus("Beta").is_err());
            assert!(sim.focus("Parent directory").is_err());
            sim.press(Code::Tab).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Alpha").unwrap();
        });
        let projects = LocalProjects::new(profile).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].root, root.real_path().unwrap());
    }

    #[test]
    fn local_folder_pasted_path_replaces_the_prefilled_home_query() {
        let tmp = Fixture::new();
        let home = tmp.0.join("Home");
        let path = tmp.0.join("Pasted Folder");
        let profile = tmp.0.join("profile");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&path).unwrap();
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app = application(Some(profile.clone()), Some(home), "Fixture".into()).unwrap();
        let quoted = format!("\"{}\"", path.display());
        interact(&mut app, move |sim| {
            sim.click("Add project").unwrap();
            sim.click("Local folder").unwrap();
            // Home should start at its logical root, without a parent result.
            assert!(sim.focus("Parent directory").is_err());
            sim.type_text(quoted).unwrap();
            sim.press(Code::Enter).unwrap();
            sim.focus("Pasted Folder").unwrap();
        });
        let projects = LocalProjects::new(profile).list().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].root, path.real_path().unwrap());
    }

    #[test]
    fn saves_provider_display_name_locally_and_reopens_it() {
        use butler::profile::Provider;
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        let profile = Profile::new(&root);
        profile.complete_onboarding().unwrap();
        let mut app =
            application(Some(root.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.focus("Open provider settings").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Provider display name").unwrap();
            sim.key_down(PRIMARY).unwrap();
            sim.press("KeyA".parse().unwrap()).unwrap();
            sim.key_up(PRIMARY).unwrap();
            sim.type_text("Cursor Local").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("Select Cursor Local").unwrap();
        });
        assert_eq!(
            profile.provider_name(Provider::Cursor).unwrap(),
            "Cursor Local"
        );
        assert_eq!(profile.provider_name(Provider::Claude).unwrap(), "Claude");
        drop(app);
        let mut app = application(Some(root), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.click("Select Cursor Local").unwrap();
        });
    }

    #[test]
    fn commits_changed_provider_name_on_focus_loss_without_writing_on_type() {
        use butler::profile::Provider;
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        let profile = Profile::new(&root);
        profile.complete_onboarding().unwrap();
        let mut app =
            application(Some(root.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        let check_before_blur = profile.clone();
        interact(&mut app, move |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.focus("Provider display name").unwrap();
            sim.key_down(PRIMARY).unwrap();
            sim.press("KeyA".parse().unwrap()).unwrap();
            sim.key_up(PRIMARY).unwrap();
            sim.type_text("Alternate Cursor").unwrap();
            assert_eq!(
                check_before_blur.provider_name(Provider::Cursor).unwrap(),
                "Cursor"
            );
            sim.click("Select Claude").unwrap();
            sim.click("Select Alternate Cursor").unwrap();
        });
        assert_eq!(
            profile.provider_name(Provider::Cursor).unwrap(),
            "Alternate Cursor"
        );
        assert_eq!(profile.provider_name(Provider::Claude).unwrap(), "Claude");
    }

    #[test]
    fn dismisses_settings_only_after_a_click_on_the_backdrop() {
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        Profile::new(&root).complete_onboarding().unwrap();
        let mut app = application(Some(root), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.click_at(Offset::new(1000.0, 685.0)).unwrap();
            assert!(sim.focus("Back to workspace").is_ok());
            sim.mouse().down(Offset::new(41.0, 100.0)).unwrap();
            sim.mouse().up(Offset::new(39.0, 100.0)).unwrap();
            assert!(sim.focus("Back to workspace").is_ok());
            sim.mouse().down(Offset::new(39.0, 100.0)).unwrap();
            sim.mouse().up(Offset::new(41.0, 100.0)).unwrap();
            assert!(sim.focus("Back to workspace").is_ok());
            sim.click_at(Offset::new(25.0, 100.0)).unwrap();
            assert!(sim.focus("Back to workspace").is_err());
            sim.focus("Open provider settings").unwrap();
        });
    }

    #[test]
    fn opens_bundled_licenses_and_returns_to_the_same_provider() {
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        Profile::new(&root).complete_onboarding().unwrap();
        let mut app = application(Some(root), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.click("Select Claude").unwrap();
            sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
            sim.scroll(Offset::new(0.0, 320.0)).unwrap();
            sim.focus("About").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("View licenses").unwrap();
            assert!(
                sim.focus("About").is_ok(),
                "sidebar stays at the clicked row"
            );
            sim.focus("Inter").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Inter").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Lucide and Feather").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.focus("Providers").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("Claude keeps its own sign-in. To sign in, run this in a terminal:")
                .unwrap();
            sim.click("Back to workspace").unwrap();
            sim.focus("Open provider settings").unwrap();
        });
    }

    #[test]
    fn filters_bundled_licenses_and_escape_leaves_settings_open() {
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        Profile::new(&root).complete_onboarding().unwrap();
        let mut app = application(Some(root), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.move_mouse_to(Offset::new(135.0, 600.0)).unwrap();
            sim.scroll(Offset::new(0.0, 320.0)).unwrap();
            sim.focus("About").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("View licenses").unwrap();
            sim.click("Search open-source licenses").unwrap();
            sim.focus("Search licenses").unwrap();
            sim.type_text("mit").unwrap();
            assert!(sim.focus("Inter").is_err());
            sim.press("Escape".parse().unwrap()).unwrap();
            sim.focus("Inter").unwrap();
            sim.focus("Back to workspace").unwrap();
        });
    }

    #[test]
    fn toggles_a_provider_preference_without_changing_selection_or_connecting() {
        use butler::profile::Provider;
        let tmp = Fixture::new();
        let root = tmp.0.join("profile");
        let profile = Profile::new(&root);
        profile.complete_onboarding().unwrap();
        assert!(!profile.provider_enabled(Provider::Cursor).unwrap());
        assert!(profile.provider_enabled(Provider::Claude).unwrap());
        let mut app =
            application(Some(root.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.click("Enable Claude").unwrap();
            sim.click("Cursor keeps its own sign-in. To sign in, run this in a terminal:")
                .unwrap();
            sim.focus("Enable Cursor").unwrap();
            sim.press("Space".parse().unwrap()).unwrap();
            sim.click("Back to workspace").unwrap();
            sim.click("Enable a provider in Settings to send a message")
                .unwrap();
        });
        assert!(profile.provider_enabled(Provider::Cursor).unwrap());
        assert!(!profile.provider_enabled(Provider::Claude).unwrap());
        drop(app);
        let mut app = application(Some(root), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.click("Enable Cursor").unwrap();
        });
        assert!(!profile.provider_enabled(Provider::Cursor).unwrap());
    }

    #[test]
    fn opens_provider_settings_then_tests_first_send_offline() {
        let tmp = Fixture::new();
        let profile = tmp.0.join("profile");
        Profile::new(&profile).complete_onboarding().unwrap();
        let mut app =
            application(Some(profile.clone()), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut app, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open provider settings").unwrap();
            sim.focus("Select Claude").unwrap();
            sim.press("Enter".parse().unwrap()).unwrap();
            sim.click("Claude keeps its own sign-in. To sign in, run this in a terminal:")
                .unwrap();
            sim.click("Enable offline test provider").unwrap();
            sim.click("Back to workspace").unwrap();
            assert!(sim.focus("Ask anything").is_ok());
        });
        assert!(!profile.join("scratch").exists());
        interact(&mut app, |sim| {
            sim.type_into("Ask anything", "Check my draft").unwrap();
            sim.click("Send").unwrap();
            sim.click("Offline test reply received.").unwrap();
        });
        let mut entries = fs::read_dir(profile.join("scratch")).unwrap();
        let claimed = entries.next().unwrap().unwrap();
        assert!(
            claimed
                .file_name()
                .to_string_lossy()
                .starts_with("2026-11-24-check-my-draft-")
        );
        assert!(entries.next().is_none());
        let records = fs::read_dir(profile.join("threads"))
            .unwrap()
            .map(Result::unwrap)
            .map(|entry| entry.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
            .collect::<Vec<_>>();
        assert_eq!(records.len(), 1);
        interact(&mut app, |sim| {
            sim.click("New thread").unwrap();
            sim.type_into("Ask anything", "Check another draft")
                .unwrap();
            sim.click("Open thread: Check my draft").unwrap();
            sim.click("Check my draft").unwrap();
            sim.click("New thread").unwrap();
        });
        let store = ThreadStore::new(&profile);
        assert_eq!(store.history(&Workspace::Scratch).unwrap().len(), 1);
        assert_eq!(fs::read_dir(profile.join("scratch")).unwrap().count(), 1);
        interact(&mut app, |sim| {
            sim.click("Send").unwrap();
            sim.click("Check another draft").unwrap();
            sim.click("Open thread: Check my draft").unwrap();
            sim.click("Check my draft").unwrap();
            sim.click("Open thread: Check another draft").unwrap();
            sim.click("Check another draft").unwrap();
        });
        let history = store.history(&Workspace::Scratch).unwrap();
        assert_eq!(history.len(), 2);
        assert_ne!(history[0].id, history[1].id);
        assert_eq!(fs::read_dir(profile.join("scratch")).unwrap().count(), 2);
        interact(&mut app, |sim| {
            sim.type_into("Follow up", "More about the second draft")
                .unwrap();
            sim.click("Open thread: Check my draft").unwrap();
            sim.click("Send follow-up").unwrap(); // another thread must not receive unsent text
            sim.click("Open thread: Check another draft").unwrap();
            sim.click("Send follow-up").unwrap();
            sim.click("More about the second draft").unwrap();
            sim.click("Offline follow-up 1 received.").unwrap();
        });
        let threads = history
            .iter()
            .map(|item| store.load(item.id).unwrap().unwrap())
            .collect::<Vec<_>>();
        assert!(
            threads
                .iter()
                .find(|t| t.prompt == "Check my draft")
                .unwrap()
                .follow_ups
                .is_empty()
        );
        assert_eq!(
            threads
                .iter()
                .find(|t| t.prompt == "Check another draft")
                .unwrap()
                .follow_ups
                .len(),
            1
        );
        assert_eq!(fs::read_dir(profile.join("scratch")).unwrap().count(), 2);
        drop(app);
        let mut reopened =
            application(Some(profile), Some(tmp.0.clone()), "Fixture".into()).unwrap();
        interact(&mut reopened, |sim| {
            sim.click("Start without a project").unwrap();
            sim.click("Open thread: Check my draft").unwrap();
            sim.click("Check my draft").unwrap();
            sim.click("Offline test reply received.").unwrap();
            sim.click("Open thread: Check another draft").unwrap();
            sim.click("Check another draft").unwrap();
            sim.click("More about the second draft").unwrap();
            sim.click("Offline follow-up 1 received.").unwrap();
        });
    }
}
