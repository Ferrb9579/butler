//! Files, Git and terminals of a project. The app uses this for folders on its
//! own computer, and the server for its own.

pub mod branches;
pub mod calls;
pub mod changed_file_kind;
pub mod clone_runner;
pub mod clone_stage;
pub mod diff_metadata;
pub mod folder;
pub mod git_action_state;
pub mod git_actions;
pub mod git_commit_selection;
pub mod git_partial_commit;
pub mod issues;
pub mod large_text;
mod line_edits;
pub mod local_pty;
#[cfg(test)]
mod patch_lines;
pub mod project_file_edit;
pub mod project_file_views;
pub mod pull_request_host;
pub mod pull_request_list;
pub mod pull_request_query;
pub mod pull_requests;
pub mod remote;
pub mod remote_projects;
pub mod repository;
pub mod review_index;
pub mod review_patch;
pub mod review_search;
pub mod review_worktree_candidates;
pub mod review_worktree_patch;
mod review_worktree_renames;
pub mod stacks;
pub mod terminal_grid;
pub mod terminal_worker;
mod text_search;
pub mod workspace_branch;
pub mod worktrees;

use butler_agent as agent;
pub use butler_agent::RealPath;
