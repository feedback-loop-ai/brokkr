//! Private Git common directory for boxed seats in linked Git worktrees
//! (decision 0054; decision 0138 ruling 7 and decision 0153, closing #851).
//!
//! Shared across `brokkr-hands` (workspace boxes), `brokkr-runtime` (attempt
//! staging and post-attempt promotion), and `brokkr-drivers` (`dsh_sandbox`)
//! so one validated implementation owns scope checking, staging, reclaim,
//! atomic compare-and-swap promotion, and inode-checked cleanup.

mod errors;
mod fs_ops;
mod git;
mod promote;
mod scope;
mod store;

pub use errors::{CleanupReason, KeptStore, ScopeRefusal, ScopeRole, StagedRefusal, StoreError};
pub use promote::{promote_seat_commits, Promotion};
pub(crate) use scope::worktree_name;
pub use scope::{
    detect_linked_scope, same_path, scope_refusal, staged_file_refusal, validate_linked_scope,
    within, GitScope,
};
#[cfg(any(test, feature = "test-support"))]
pub use store::stage_seat_store_in;
pub use store::{
    keep_store, keep_store_unsettled, stage_seat_store, stage_seat_store_for_box, BranchPolicy,
    SeatGitStore, ALTERNATES_FILE, COMMONDIR_FILE, MASK_FILE,
};
pub(in crate::hands) use store::{CONFIG_FILE, HEAD_FILE};

#[cfg(test)]
pub(crate) mod slice2_tests;
#[cfg(test)]
mod tests;
