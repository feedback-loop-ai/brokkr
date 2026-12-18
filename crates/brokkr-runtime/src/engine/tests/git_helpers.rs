//! Test-only readers over the production worktree readers, kept out of the
//! product module (`engine/worktree.rs`). Each matches the production ship
//! rule where a refused reading counts as dirty.

use std::path::Path;

use crate::engine::worktree;

/// Test-only readers over the production worktree readers. They live in this
/// test file (not the product module), and each matches the production ship
/// rule where a refused reading counts as dirty.
pub(crate) fn git_candidate(repo: &Path) -> worktree::GitCandidate {
    worktree::git_candidate_scoped(
        repo,
        worktree::GitTrust::for_boundary_and_excludes(
            brokkr_hands::hands::HandsBoundary::Namespace,
            &[],
        ),
    )
}

pub(crate) fn git_candidate_under(
    repo: &Path,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> worktree::GitCandidate {
    worktree::git_candidate_scoped(
        repo,
        worktree::GitTrust::for_boundary_and_excludes(boundary, &[]),
    )
}

pub(crate) fn git_dirty(repo: &Path) -> bool {
    crate::engine::decide::dirty_reading(worktree::read_tree_under_pinned(
        repo,
        brokkr_hands::hands::HandsBoundary::Namespace,
        None,
    ))
}

pub(crate) fn git_dirty_with_excludes(repo: &Path, excludes: &[String]) -> bool {
    let untracked = if excludes.is_empty() {
        worktree::Untracked::AsConfigured
    } else {
        worktree::Untracked::All
    };
    crate::engine::decide::dirty_reading(worktree::read_tree_with_excludes_under_pinned(
        repo,
        untracked,
        excludes,
        brokkr_hands::hands::HandsBoundary::Namespace,
        None,
    ))
}

pub(crate) fn read_tree_with_excludes(
    repo: &Path,
    untracked: worktree::Untracked,
    excludes: &[String],
) -> worktree::TreeReading {
    worktree::read_tree_with_excludes_under_pinned(
        repo,
        untracked,
        excludes,
        brokkr_hands::hands::HandsBoundary::Namespace,
        None,
    )
}
