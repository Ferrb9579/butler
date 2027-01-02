pub mod accounts;
pub mod archive_undo;
pub mod attachments;
pub mod awake;
pub mod dev_servers;
pub mod diff_fetch;
pub mod diff_selection;
pub mod editor_host;
pub mod editor_launch;
pub mod editor_probe;
pub mod file_markdown_clipboard;
pub mod file_markdown_links;
pub mod file_markdown_source;
pub mod keybinding_conditions;
pub mod keybinding_config;
pub mod keybinding_rows;
pub mod keybindings;
pub mod landing;
pub mod large_scroll;
pub mod managed_projects;
pub mod onboarding;
pub mod online;
pub mod places;
pub mod profile;
pub mod project_actions;
pub mod projects;
pub mod saved_views;
pub mod schedules;
pub mod scratch;
pub mod settings;
pub mod stash;
pub mod terminal_surface;
pub mod theme_maker;
pub mod theme_search;
pub mod themes;
pub mod threads;
pub mod usage;
pub mod usage_limits;
pub mod usage_prices;
pub mod worktrees;

/// Agent sessions, which the server runs too, and what this app keeps of them.
pub mod agent {
    pub use butler_agent::*;
    pub mod store;
}
pub use butler_agent::RealPath;
pub use butler_markdown as chat_markdown;
pub use butler_terminal::view as terminal_view;

// The parts that the server has too.
pub use butler_workspace::{
    branches, changed_file_kind, clone_runner, clone_stage, diff_metadata, folder,
    git_action_state, git_actions, git_commit_selection, git_partial_commit, issues, large_text,
    local_pty, project_file_edit, project_file_views, pull_request_host, pull_request_list,
    pull_request_query, pull_requests, remote, remote_projects, repository, review_index,
    review_patch, review_search, review_worktree_candidates, review_worktree_patch, stacks,
    terminal_grid, terminal_worker, workspace_branch,
};
