//! Worktrees, and which of them threads still use.

pub use butler_workspace::worktrees::*;

use std::path::PathBuf;

/// The worktree of a deleted thread that no other thread uses.
pub fn unused(
    store: &crate::threads::ThreadStore,
    deleted: &crate::threads::Conversation,
) -> std::io::Result<Option<PathBuf>> {
    let Some(path) = deleted.worktree.clone() else {
        return Ok(None);
    };
    // A server's own checkout is not this thread's to delete.
    if crate::remote::is_remote(&path) {
        return Ok(None);
    }
    Ok((!store.uses_worktree(&path)?).then_some(path))
}
