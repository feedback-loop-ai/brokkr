//! Worktree root resolution, safety validation, base-commit resolution, and
//! branch-ownership guards (decision 0138 rulings 2 and 3).

mod git;
mod roots;

pub use git::{
    check_branch_available, check_branch_available_with, refuse_active_content_filters,
    resolve_base_commit, BaseCommitError, ContentFilterError, WorktreeBranchError,
};
#[cfg(test)]
pub(crate) use roots::{default_worktree_base, resolve_worktree_root_with};
pub use roots::{
    default_worktree_root, probe_fs_kind, resolve_worktree_root, validate_worktree_root,
    validate_worktree_root_with, worktree_path_for, FsKind, WorktreeRootRefusal,
};

#[cfg(test)]
mod tests;
