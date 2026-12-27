//! Staging, reclaiming, and inode-checked cleanup of a seat's private Git
//! common directory (decision 0054; decision 0138 ruling 7).
//!
//! The shared repository is never writable while a seat runs. What the seat
//! gets is a private common directory containing only its own branch ref (and,
//! when scoped to a run, that run's `refs/forge/*` anchors), read copies of
//! the default branch and its remote-tracking refs, an `objects`
//! directory whose `info/alternates` names the real object store read-only,
//! empty reflogs, and (for workspace-boxed seats) a private copy of its own
//! `worktrees/<name>/` directory.

use std::collections::BTreeMap;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::errors::{staging_failed, KeptStore, StoreError};
use super::fs_ops::{
    check_removable_dir, clear_dir_at, copy_file_nofollow, copy_loose_ref_checked,
    copy_rel_tree_checked, copy_tree_checked, read_optional_file_nofollow,
    read_private_detached_head, read_private_ref, read_private_worktree_index, reclaim_store_dir,
    rel_dir_names_checked, safe_remove_dir, valid_oid, verify_and_open_dir,
    verify_private_objects_dir,
};
use super::git::{git, git_with_env, run_git};
use super::scope::{same_path, worktree_name, GitScope};
use crate::hands_data::{PrivateCommon, Source};

/// The empty file that stands in for the per-worktree `config` and
/// `config.worktree`.
pub const MASK_FILE: &str = "config-mask";
/// The `commondir` the box's git reads: the private store's path, so
/// every shared write the seat makes lands there.
pub const COMMONDIR_FILE: &str = "commondir";
/// The private store's `objects/info/alternates`: the real object store,
/// read-only, so the seat reads the whole repository and writes none of it.
pub const ALTERNATES_FILE: &str = "alternates";
/// The box's read-only copy of the shared `config`, taken at staging. Git
/// rewrites `config` by renaming a new file over it (a `git config` write, a
/// new tracking branch, a deleted branch), and a box that mounted the live
/// file then holds a mount whose root is `//deleted`, which no nested box
/// accepts.
pub(in crate::hands) const CONFIG_FILE: &str = "config";
/// The box's read-only copy of the shared `HEAD`, taken at staging for the
/// same reason: switching the primary checkout's branch replaces the file.
pub(in crate::hands) const HEAD_FILE: &str = "HEAD";

/// Where the runner parks a seat's commits while it moves the branch.
/// Not a branch, so `git fetch` has no checked-out ref to refuse. The
/// seat's own name follows, because the anchor is PER SEAT: two seats in
/// two worktrees of one repository promote into one shared directory,
/// and a name they shared would have each force-update and then delete
/// the other's anchor, leaving the second seat's objects unreferenced
/// between its fetch and its branch move.
pub(super) const PROMOTION_REF_PREFIX: &str = "refs/brokkr/promotion-";

/// Maximum symbolic-ref indirection hops followed when checking sibling
/// worktree checkouts so a cycle cannot loop forever.
const MAX_SYMREF_DEPTH: usize = 16;

/// Administrative names inside `<git_dir>` never copied into the private
/// worktree admin copy (they are freshly authored or mounted read-only).
const SKIPPED_WORKTREE_ADMIN: [&str; 6] = [
    "hooks",
    "config",
    "config.worktree",
    "commondir",
    "index",
    "index.lock",
];

/// Whether a linked worktree must have a named branch checked out before
/// staging, or may run read-only on a detached `HEAD` (decision 0138
/// ruling 7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BranchPolicy {
    /// Work seats and dsh seats own one checked-out branch `refs/heads/<name>`
    /// that commits promote back to; detached `HEAD` is refused fail-closed.
    #[default]
    RequireBranch,
    /// Read-only gate seats may run in a detached-HEAD linked worktree:
    /// no branch ref is owned or ever promoted.
    AllowDetached,
}

/// What `HEAD` in the linked worktree resolves to when staged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum OwnedHead {
    /// Linked worktree on an owned branch `refs/heads/<name>`.
    Branch {
        reference: String,
        baseline: Option<String>,
    },
    /// Read-only gate seat in a detached-HEAD linked worktree.
    Detached { head: String },
}

impl OwnedHead {
    fn baseline(&self) -> Option<&str> {
        match self {
            Self::Branch { baseline, .. } => baseline.as_deref(),
            Self::Detached { head } => Some(head),
        }
    }
}

/// Options controlling how [`SeatGitStore`] is staged for a seat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StageOptions<'a> {
    /// Stage `<store>/worktrees/<name>` and refresh host index on promotion.
    pub(crate) isolate_worktree: bool,
    /// Optional run id whose `refs/forge/<run_id>` and
    /// `refs/forge/keep/<run_id>/*` anchors are promoted alongside the branch.
    pub(crate) run_id: Option<&'a str>,
    /// Whether detached `HEAD` is accepted (read-only gate seats only).
    pub(crate) branch_policy: BranchPolicy,
}

/// Everything staged on the host for one seat's life: the private common
/// directory, the directory of read-only control files, the owned branch
/// (or detached commit) and its pre-seat baseline, plus optional scoped
/// run-anchor baselines. Both staged directories drop with this value
/// unless kept via [`keep_store`] or [`keep_store_unsettled`].
#[derive(Debug)]
pub struct SeatGitStore {
    pub(super) store: Option<PathBuf>,
    pub(super) trusted: Option<PathBuf>,
    pub(super) store_identity: (u64, u64),
    pub(super) trusted_identity: (u64, u64),
    /// The shared repository common directory; kept for `reclaim` and
    /// disjointness checks during cleanup.
    pub(super) common_dir: PathBuf,
    pub(super) wt_name: Option<String>,
    /// The branch this worktree had checked out (and its pre-seat baseline),
    /// or the detached commit for a read-only gate seat.
    pub(super) owned_head: OwnedHead,
    pub(super) promotion_ref: String,
    pub(super) run_id: Option<String>,
    pub(super) anchor_baselines: BTreeMap<String, String>,
    pub(super) refresh_index: bool,
    /// Whether a resync cleared the store and has not staged it again: it
    /// then holds nothing a seat wrote, only part of the host's new state.
    pub(super) cleared: bool,
}

impl SeatGitStore {
    /// The private common directory, bound read-write for the seat.
    pub fn store_path(&self) -> &Path {
        self.store
            .as_deref()
            .expect("SeatGitStore holds store until consumed")
    }

    /// The staged read-only files, reachable from no writable path inside the
    /// box.
    pub fn trusted_path(&self) -> &Path {
        self.trusted
            .as_deref()
            .expect("SeatGitStore holds trusted until consumed")
    }

    /// The branch this worktree had checked out when the seat started, or
    /// `"HEAD"` when staged for a read-only gate on a detached `HEAD`.
    pub fn reference(&self) -> &str {
        match &self.owned_head {
            OwnedHead::Branch { reference, .. } => reference,
            OwnedHead::Detached { .. } => "HEAD",
        }
    }

    /// Where the host's branch (or detached `HEAD`) stood when this seat
    /// started.
    pub fn baseline(&self) -> Option<&str> {
        self.owned_head.baseline()
    }

    /// True when staged for a read-only gate seat in a detached-HEAD linked
    /// worktree (no branch ref is owned or promoted).
    pub fn is_detached(&self) -> bool {
        matches!(self.owned_head, OwnedHead::Detached { .. })
    }

    /// Safely read the current `HEAD` commit OID inside the private store
    /// without invoking `git` against unreclaimed box-writable metadata.
    /// Used by sequence and gate head checks between steps.
    pub fn read_head(&self) -> Option<String> {
        let store = self.store_path();
        match &self.owned_head {
            OwnedHead::Branch { reference, .. } => {
                read_private_ref(store, self.store_identity, &self.common_dir, reference)
            }
            OwnedHead::Detached { .. } => {
                let wt_name = self.wt_name.as_deref()?;
                read_private_detached_head(store, self.store_identity, &self.common_dir, wt_name)
            }
        }
    }

    /// True when the private store's `HEAD` differs from the baseline recorded
    /// before the seat ran. A store a failed resync left cleared holds no
    /// seat's work, so its branch never reads as moved.
    pub fn branch_moved(&self) -> bool {
        !self.cleared && self.read_head().as_deref() != self.baseline()
    }

    /// Safely read the private worktree's `index` bytes without invoking `git`
    /// against unreclaimed box-writable metadata. Used by gate tree checks so
    /// files added and committed by earlier sequence work steps are tracked.
    pub fn read_worktree_index(&self) -> Option<Vec<u8>> {
        let wt_name = self.wt_name.as_deref()?;
        read_private_worktree_index(
            self.store_path(),
            self.store_identity,
            &self.common_dir,
            wt_name,
        )
    }

    /// Verify `<store>/objects` is a real directory under the verified private
    /// store and return its path for read-only alternate object lookups.
    pub fn verified_objects_dir(&self) -> Option<PathBuf> {
        verify_private_objects_dir(self.store_path(), self.store_identity, &self.common_dir)
    }

    /// Refresh staged refs, worktree admin copy, and baselines in-place inside
    /// the SAME `(dev, ino)` private store after an engine-side host commit
    /// such as `verify`'s `snapshot: true` (decision 0139). Preserves the
    /// directory identities sealed at admission. A resync that fails once it
    /// has begun clearing the store leaves it [`Self::branch_moved`] false:
    /// no seat ran in it, so it holds no commits to recover.
    pub fn resync_from_host(&mut self, scope: &GitScope) -> Result<(), StoreError> {
        let common = scope.common_dir.to_string_lossy().into_owned();
        let policy = if self.is_detached() {
            BranchPolicy::AllowDetached
        } else {
            BranchPolicy::RequireBranch
        };
        let owned_head = checked_out_head("git", scope, policy)?;
        let anchor_baselines = match self.run_id.as_deref() {
            Some(id) => list_run_anchors("git", &common, id)?,
            None => BTreeMap::new(),
        };
        let store = self.store_path().to_path_buf();
        let trusted = self.trusted_path().to_path_buf();
        let dir_fd = verify_and_open_dir(&store, self.store_identity, &self.common_dir).map_err(
            |reason| StoreError::UnsafeReclaim {
                path: store.clone(),
                reason,
            },
        )?;
        self.cleared = true;
        clear_dir_at(dir_fd.as_fd()).map_err(staging_failed)?;
        drop(dir_fd);
        stage_files(
            "git",
            scope,
            &store,
            &trusted,
            &owned_head,
            self.run_id.as_deref(),
            self.refresh_index,
        )?;
        self.owned_head = owned_head;
        self.anchor_baselines = anchor_baselines;
        self.cleared = false;
        Ok(())
    }

    /// The per-seat temporary promotion ref name.
    #[cfg(test)]
    pub(super) fn promotion_ref(&self) -> &str {
        &self.promotion_ref
    }

    /// Build the sealed [`PrivateCommon`] descriptor for attaching to
    /// [`crate::hands::Sealed`].
    pub fn private_common(&self) -> PrivateCommon {
        let store = Source::new(self.store_path().to_path_buf(), Some(self.store_identity));
        let trusted = Source::new(
            self.trusted_path().to_path_buf(),
            Some(self.trusted_identity),
        );
        PrivateCommon::new(store, trusted)
    }

    /// Keep the private store rather than deleting it, returning its path.
    /// `trusted` is still safely cleaned up when `self` drops.
    pub(super) fn kept(mut self) -> PathBuf {
        self.store
            .take()
            .expect("SeatGitStore holds store until kept")
    }

    /// Explicitly remove both staged directories after verifying their
    /// identities `(dev, ino)` and disjointness from `common_dir`. Both
    /// directories are checked before either is removed so a refusal on
    /// `trusted` never leaves `store` already gone.
    pub(crate) fn cleanup(mut self) -> Result<(), StoreError> {
        check_removable_dir(self.store_path(), self.store_identity, &self.common_dir)?;
        let trusted =
            check_removable_dir(self.trusted_path(), self.trusted_identity, &self.common_dir);
        if let Err(problem) = trusted {
            self.store.take();
            return Err(problem);
        }
        let store = self
            .store
            .take()
            .map(|p| safe_remove_dir(&p, self.store_identity, &self.common_dir))
            .transpose();
        let trusted = self
            .trusted
            .take()
            .map(|p| safe_remove_dir(&p, self.trusted_identity, &self.common_dir))
            .transpose();
        store.and(trusted).map(|_| ())
    }

    /// Take the private store back from the box, before any TRUSTED git
    /// reads it as a repository.
    ///
    /// The box held this directory read-write for the seat's whole life,
    /// and the promotion then runs `git --git-dir=<store>` and
    /// `git fetch <store>` over it — which spawns `upload-pack` there —
    /// outside every box. Git resolves a git directory's COMMON
    /// directory from `<dir>/commondir` whatever way that directory was
    /// named, `--git-dir` included, and reads the repository-level
    /// configuration from the common directory it lands on: measured,
    /// with a planted `commondir` making `git --git-dir=<store>` report
    /// another directory as the common one, read a `core.hooksPath` out
    /// of it, resolve the branch to the value it held, and serve that
    /// value from `upload-pack`. `shallow` and `info/grafts` are the same
    /// class one step down — a history boundary the seat chose, which a
    /// fetch would record in the SHARED repository.
    ///
    /// Before reading or deleting any entry, the store's `(dev, ino)` is
    /// verified via `O_NOFOLLOW | O_DIRECTORY` + `fstat` and all removals
    /// stay anchored on that descriptor so replacing the staging path with
    /// a symlink to the real common directory refuses fail-closed without
    /// touching the shared repository.
    pub(crate) fn reclaim(&self) -> Result<(), StoreError> {
        let store = self.store_path();
        let alternates = alternates_line(&self.common_dir);
        let head_contents = match &self.owned_head {
            OwnedHead::Branch { reference, .. } => format!("ref: {reference}\n"),
            OwnedHead::Detached { head } => format!("{head}\n"),
        };
        reclaim_store_dir(
            store,
            self.store_identity,
            &self.common_dir,
            &alternates,
            &head_contents,
        )
    }
}

impl Drop for SeatGitStore {
    fn drop(&mut self) {
        if let Some(path) = self.store.take() {
            let _ = safe_remove_dir(&path, self.store_identity, &self.common_dir);
        }
        if let Some(path) = self.trusted.take() {
            let _ = safe_remove_dir(&path, self.trusted_identity, &self.common_dir);
        }
    }
}

/// The `objects/info/alternates` line that makes the shared object store
/// readable from the private one, and writable nowhere.
pub(crate) fn alternates_line(common_dir: &Path) -> String {
    format!("{}\n", common_dir.join("objects").display())
}

/// The ref this seat's objects travel through: the prefix and the seat's
/// own store directory name, with everything outside `[A-Za-z0-9]`
/// spelled `-` so the result is a name git will take.
fn promotion_ref(store: &Path) -> String {
    let seat: String = store
        .file_name()
        .map(|name| {
            name.to_string_lossy()
                .chars()
                .map(|glyph| {
                    if glyph.is_ascii_alphanumeric() {
                        glyph
                    } else {
                        '-'
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    format!("{PROMOTION_REF_PREFIX}{seat}")
}

/// The refusal that KEEPS a seat's private store rather than discarding
/// it, and names where the seat's commits are and how to read them.
///
/// Every failure that happens while the store holds the only copy of what
/// the seat committed travels through here. It says how to read the
/// commits only when the reclaim SUCCEEDED. A store the runner could not
/// take back is still named — the commits are in it and nowhere else —
/// but no `git --git-dir` command is offered against an unreclaimed
/// directory whose `commondir` or config the box could have authored.
pub fn keep_store<P: std::fmt::Display>(store: SeatGitStore, problem: P) -> KeptStore<P> {
    let reference = store.reference().to_string();
    let alternates = alternates_line(&store.common_dir).trim_end().to_string();
    // The store is about to outlive the seat and be read by a human's own
    // `git`, so it is reclaimed here too: the path in this message must
    // name a repository the RUNNER authored, not one the box did.
    let reclaimed = store.reclaim();
    let path = store.kept();
    match reclaimed {
        Ok(()) => KeptStore::Reclaimed {
            problem,
            path,
            reference,
        },
        Err(error) => KeptStore::Unreclaimed {
            problem,
            path,
            reference,
            alternates,
            cause: error.to_string(),
        },
    }
}

/// Keep a seat's private store intact WITHOUT running [`SeatGitStore::reclaim`]
/// when the attempt's child processes are not proven settled.
///
/// Leaving `worktrees/<name>` and the private index untouched avoids racing
/// against a still-running child process that may hold open handles in the
/// private store; because the store is NOT reclaimed, the returned
/// [`KeptStore::Unreclaimed`] does not invite `git --git-dir` against it.
pub fn keep_store_unsettled<P: std::fmt::Display>(store: SeatGitStore, problem: P) -> KeptStore<P> {
    let reference = store.reference().to_string();
    let alternates = alternates_line(&store.common_dir).trim_end().to_string();
    let path = store.kept();
    KeptStore::Unreclaimed {
        problem,
        path,
        reference,
        alternates,
        cause: "the attempt's processes were not proven settled, so reclaim was skipped to avoid \
                mutating a store a live child may still hold open"
            .into(),
    }
}

/// Stage the private common directory and the read-only files one dsh seat
/// needs, or say why this worktree cannot be served.
pub fn stage_seat_store(scope: &GitScope) -> Result<SeatGitStore, StoreError> {
    stage_seat_store_with("git", scope, StageOptions::default(), || {
        tempfile::Builder::new().prefix("brokkr-dsh-git-").tempdir()
    })
}

/// Stage the private common directory and read-only files under `base`.
#[cfg(any(test, feature = "test-support"))]
pub fn stage_seat_store_in(scope: &GitScope, base: &Path) -> Result<SeatGitStore, StoreError> {
    stage_seat_store_with("git", scope, StageOptions::default(), || {
        tempfile::Builder::new()
            .prefix("brokkr-dsh-git-")
            .tempdir_in(base)
    })
}

/// Stage the private common directory (including an isolated per-worktree
/// admin directory and optional run-anchor baselines) for a boxed seat
/// (decision 0138 ruling 7).
pub fn stage_seat_store_for_box(
    scope: &GitScope,
    run_id: Option<&str>,
    branch_policy: BranchPolicy,
) -> Result<SeatGitStore, StoreError> {
    let options = StageOptions {
        isolate_worktree: true,
        run_id,
        branch_policy,
    };
    stage_seat_store_with("git", scope, options, || {
        tempfile::Builder::new().prefix("brokkr-box-git-").tempdir()
    })
}

/// The staging over an injected `git` and an injected directory maker, so
/// the ways it can fail on a full or read-only disk are reachable from a
/// test.
pub(crate) fn stage_seat_store_with(
    program: &str,
    scope: &GitScope,
    options: StageOptions<'_>,
    mut make: impl FnMut() -> std::io::Result<tempfile::TempDir>,
) -> Result<SeatGitStore, StoreError> {
    stage_seat_store_dyn(program, scope, options, &mut make)
}

fn stage_seat_store_dyn(
    program: &str,
    scope: &GitScope,
    options: StageOptions<'_>,
    make: &mut dyn FnMut() -> std::io::Result<tempfile::TempDir>,
) -> Result<SeatGitStore, StoreError> {
    reproducible_ref_backend(program, scope)?;
    if let Some(id) = options.run_id {
        if !is_valid_run_id(id) {
            return Err(StoreError::InvalidRunId {
                run_id: id.to_string(),
            });
        }
    }
    // Where the branch (or detached HEAD) stands NOW, on the host, before
    // the seat has run a single command. The promotion compares the host
    // against THIS value: a value read after the seat exits would only ever
    // compare the host with itself, and a branch something else moved
    // meanwhile would be overwritten by a compare-and-swap that could not
    // see it.
    let owned_head = checked_out_head(program, scope, options.branch_policy)?;
    let common = scope.common_dir.to_string_lossy().into_owned();
    let anchor_baselines = match options.run_id {
        Some(id) => list_run_anchors(program, &common, id)?,
        None => BTreeMap::new(),
    };
    let store_dir = make().map_err(staging_failed)?;
    let trusted_dir = make().map_err(staging_failed)?;
    let store_path = std::fs::canonicalize(store_dir.path()).map_err(staging_failed)?;
    let trusted_path = std::fs::canonicalize(trusted_dir.path()).map_err(staging_failed)?;
    let store_identity = dir_identity(&store_path).map_err(staging_failed)?;
    let trusted_identity = dir_identity(&trusted_path).map_err(staging_failed)?;
    stage_files(
        program,
        scope,
        &store_path,
        &trusted_path,
        &owned_head,
        options.run_id,
        options.isolate_worktree,
    )?;
    let promotion_ref = promotion_ref(&store_path);
    let _ = store_dir.keep();
    let _ = trusted_dir.keep();
    Ok(SeatGitStore {
        store: Some(store_path),
        trusted: Some(trusted_path),
        store_identity,
        trusted_identity,
        common_dir: scope.common_dir.clone(),
        wt_name: worktree_name(&scope.git_dir),
        owned_head,
        promotion_ref,
        run_id: options.run_id.map(str::to_string),
        anchor_baselines,
        refresh_index: options.isolate_worktree,
        cleared: false,
    })
}

fn dir_identity(path: &Path) -> std::io::Result<(u64, u64)> {
    let meta = std::fs::symlink_metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

/// Whether `run_id` is safe to interpolate into `refs/forge/<run_id>` and
/// `refs/forge/keep/<run_id>/*` under Git's `check-ref-format` rules.
pub(super) fn is_valid_run_id(run_id: &str) -> bool {
    !run_id.is_empty()
        && !run_id.starts_with('.')
        && !run_id.ends_with('.')
        && !run_id.ends_with(".lock")
        && !run_id.contains("..")
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Whether `refname` belongs exclusively to `run_id`'s anchor namespaces.
pub(super) fn is_run_anchor_ref(refname: &str, run_id: &str) -> bool {
    refname == format!("refs/forge/{run_id}")
        || refname
            .strip_prefix(&format!("refs/forge/keep/{run_id}/"))
            .is_some_and(|rest| !rest.is_empty())
}

/// The refs a private common directory is staged with: this worktree's own
/// checked-out branch, this run's scoped anchors, and read copies of the
/// repository's default branch and its remote-tracking refs, so a seat can
/// name its base (`git log main..HEAD`, `git merge-base HEAD origin/main`).
/// Promotion moves only the owned branch and the anchors, so whatever the
/// seat does to a default copy is discarded with the store. Sibling branches
/// are NEVER copied into the private store.
struct StagedRefs<'a> {
    owned_branch: Option<&'a str>,
    run_id: Option<&'a str>,
    /// The default branch's short name: the branch the shared `HEAD`, the
    /// main checkout's, names.
    default_branch: Option<String>,
}

impl StagedRefs<'_> {
    /// Whether `refname` is staged into the private common directory.
    fn holds(&self, refname: &str) -> bool {
        self.owned_branch.is_some_and(|branch| refname == branch)
            || self.run_id.is_some_and(|id| is_run_anchor_ref(refname, id))
            || self.is_default(refname)
    }

    /// Whether `refname` is the default branch or one remote's copy of it.
    fn is_default(&self, refname: &str) -> bool {
        let Some(name) = self.default_branch.as_deref() else {
            return false;
        };
        refname.strip_prefix("refs/heads/") == Some(name)
            || refname
                .strip_prefix("refs/remotes/")
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(_, rest)| rest == name)
    }
}

/// List every ref under `refs/forge/<run_id>` and `refs/forge/keep/<run_id>/`.
pub(super) fn list_run_anchors(
    program: &str,
    git_dir: &str,
    run_id: &str,
) -> Result<BTreeMap<String, String>, StoreError> {
    let exact = format!("refs/forge/{run_id}");
    let keep = format!("refs/forge/keep/{run_id}");
    let out = git(
        program,
        &[
            "--git-dir",
            git_dir,
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            &exact,
            &keep,
        ],
    )?;
    let anchors = out
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(name, _)| is_run_anchor_ref(name, run_id))
        .map(|(name, oid)| (name.to_string(), oid.to_string()))
        .collect();
    Ok(anchors)
}

/// Why this repository's refs cannot be reproduced in a private common
/// directory, or `Ok`. [`stage_files`] builds the store by copying only
/// the worktree's own branch and run-scoped anchors from git's `files`
/// backend (`refs/` and filtered `packed-refs`).
///
/// A `reftable` repository keeps its refs in `<common>/reftable` instead,
/// and writes the placeholder `ref: refs/heads/.invalid` into every `HEAD`
/// file (measured on git 2.51). Copying it would give the seat a store
/// with no branch at all, on a `HEAD` naming a branch that does not
/// exist — an unborn branch, whose first commit is a ROOT commit — and
/// the runner would then be asked to promote an unrelated history onto
/// the host's branch. A backend the staging cannot reproduce refuses
/// before the seat starts.
///
/// The backend is read from the repository's own config rather than from
/// `git rev-parse --show-ref-format`, which older gits do not have; a
/// repository with no `extensions.refstorage` at all is a `files` one.
fn reproducible_ref_backend(program: &str, scope: &GitScope) -> Result<(), StoreError> {
    let common = scope.common_dir.to_string_lossy().into_owned();
    let backend = run_git(
        program,
        &[
            "--git-dir",
            &common,
            "config",
            "--get",
            "extensions.refstorage",
        ],
    )?;
    if !backend.ok || backend.stdout == "files" {
        return Ok(());
    }
    Err(StoreError::RefBackend {
        common_dir: scope.common_dir.clone(),
        backend: backend.stdout,
    })
}

/// If `reference` is itself a symbolic ref in `common`, return its immediate
/// target ref name; otherwise `Ok(None)`.
pub(super) fn resolve_symbolic_ref(
    program: &str,
    common: &str,
    reference: &str,
) -> Result<Option<String>, StoreError> {
    let run = run_git(
        program,
        &["--git-dir", common, "symbolic-ref", "--quiet", reference],
    )?;
    Ok((run.ok && !run.stdout.is_empty()).then_some(run.stdout))
}

/// The branch (or, for read-only gate seats, detached commit) this worktree
/// has checked out, read from the host's `<git_dir>/HEAD` before the seat
/// starts. The runner mounts `<git_dir>/HEAD` read-only so it stays a value
/// only the host ever wrote — otherwise a seat could point it at a
/// sibling's branch and have the NEXT seat's commits promoted there.
///
/// Also refuses if the target branch ref is itself a symbolic ref (which
/// could redirect updates onto a sibling worktree's branch), or if any
/// sibling worktree or non-bare primary checkout claims the branch directly
/// or transitively through a symbolic ref chain.
fn checked_out_head(
    program: &str,
    scope: &GitScope,
    policy: BranchPolicy,
) -> Result<OwnedHead, StoreError> {
    let workspace = scope.workspace.clone();
    let common = scope.common_dir.to_string_lossy().into_owned();
    if let Some(reference) = head_branch(&scope.git_dir) {
        if let Some(target) = resolve_symbolic_ref(program, &common, &reference)? {
            return Err(StoreError::SymbolicBranch {
                workspace,
                reference,
                target,
            });
        }
        // That git refuses one branch in two worktrees is the whole reason
        // this ref can be called this seat's, so it is VERIFIED rather than
        // assumed. The main checkout's `HEAD` and every sibling's lie
        // outside the seat's write set, so what they say is the host's
        // answer.
        if let Some(other) = other_checkout_on(program, scope, &reference)? {
            return Err(StoreError::BranchTaken {
                workspace,
                reference,
                other,
            });
        }
        let baseline = ref_value(program, &common, &reference)?;
        return Ok(OwnedHead::Branch {
            reference,
            baseline,
        });
    }
    if policy == BranchPolicy::AllowDetached {
        if let Some(head) = detached_head_oid(&scope.git_dir) {
            return Ok(OwnedHead::Detached { head });
        }
    }
    Err(StoreError::NoBranch { workspace })
}

/// The branch one git directory's `HEAD` names. `None` for a detached
/// HEAD, an unreadable file, or a symbolic ref outside `refs/heads/`.
pub(super) fn head_branch(git_dir: &Path) -> Option<String> {
    let reference = head_symref_target(git_dir)?;
    reference.starts_with("refs/heads/").then_some(reference)
}

pub(super) fn head_symref_target(git_dir: &Path) -> Option<String> {
    let head_path = git_dir.join("HEAD");
    let meta = std::fs::symlink_metadata(&head_path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let head = std::fs::read_to_string(&head_path).ok()?;
    let reference = head.trim().strip_prefix("ref:")?.trim();
    (!reference.is_empty()).then(|| reference.to_string())
}

fn detached_head_oid(git_dir: &Path) -> Option<String> {
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let trimmed = head.trim();
    valid_oid(trimmed).then(|| trimmed.to_string())
}

/// True when `checkout_git_dir`'s `HEAD` names `target_ref` directly OR
/// transitively through symbolic refs in `common`.
fn checkout_targets_ref(
    program: &str,
    common: &str,
    checkout_git_dir: &Path,
    target_ref: &str,
) -> Result<bool, StoreError> {
    let Some(mut current) = head_symref_target(checkout_git_dir) else {
        return Ok(false);
    };
    for _ in 0..MAX_SYMREF_DEPTH {
        if current == target_ref {
            return Ok(true);
        }
        let Some(next) = resolve_symbolic_ref(program, common, &current)? else {
            return Ok(false);
        };
        current = next;
    }
    Ok(current == target_ref)
}

/// The main checkout or the sibling worktree that also has this branch
/// checked out (directly or through a symbolic ref chain), if any. Both
/// are read from the shared directory, which no seat can write.
///
/// A BARE repository's own `HEAD` is not a checkout — it is the branch a
/// clone would follow — and `git worktree add` serves a bare parent, so
/// `<common>/HEAD` naming this branch is the normal state of that layout
/// rather than a second claim on it. Reading `HEAD` cannot tell the two
/// apart, so git is asked; a git that cannot answer leaves the shared
/// directory counted as a checkout, which is the fail-closed direction.
pub(super) fn other_checkout_on(
    program: &str,
    scope: &GitScope,
    reference: &str,
) -> Result<Option<PathBuf>, StoreError> {
    let common = scope.common_dir.to_string_lossy().into_owned();
    let path = scope.common_dir.join("worktrees");
    let refused = |err: std::io::Error| StoreError::WorktreeInventory {
        path: path.clone(),
        cause: err.to_string(),
    };
    let entries = match std::fs::read_dir(&path) {
        Ok(entries) => Some(entries),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && std::fs::symlink_metadata(&path)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
        {
            None
        }
        Err(error) => return Err(refused(error)),
    };
    for entry in entries.into_iter().flatten() {
        let other = entry.map_err(&refused)?.path();
        if !same_path(&other, &scope.git_dir)
            && checkout_targets_ref(program, &common, &other, reference)?
        {
            return Ok(Some(other));
        }
    }
    if !checkout_targets_ref(program, &common, &scope.common_dir, reference)?
        || bare_repository(program, &scope.common_dir)
    {
        return Ok(None);
    }
    Ok(Some(scope.common_dir.clone()))
}

/// True when git calls this shared directory a bare repository, which is
/// what `core.bare` says and nothing on disk shows. A git that cannot
/// answer at all leaves the directory counted as a checkout.
fn bare_repository(program: &str, common_dir: &Path) -> bool {
    let common = common_dir.to_string_lossy().into_owned();
    git(
        program,
        &["--git-dir", &common, "rev-parse", "--is-bare-repository"],
    )
    .is_ok_and(|answer| answer == "true")
}

/// Write the private common directory and the three read-only control files.
///
/// This function lays the store out itself: the trusted mask, `commondir`
/// pointer and alternates line, and the store's `objects/info`, `logs`,
/// `refs/heads`, `refs/tags` and `objects/info/alternates`. It then stages
/// the refs this worktree may see, the checked copies and, when asked, the
/// isolated worktree, in that order.
fn stage_files(
    program: &str,
    scope: &GitScope,
    store: &Path,
    trusted: &Path,
    owned_head: &OwnedHead,
    run_id: Option<&str>,
    isolate_worktree: bool,
) -> Result<(), StoreError> {
    let commondir = format!("{}\n", store.display());
    let alternates = alternates_line(&scope.common_dir);
    std::fs::write(trusted.join(MASK_FILE), "").map_err(staging_failed)?;
    std::fs::write(trusted.join(COMMONDIR_FILE), commondir).map_err(staging_failed)?;
    std::fs::write(trusted.join(ALTERNATES_FILE), &alternates).map_err(staging_failed)?;
    std::fs::create_dir_all(store.join("objects/info")).map_err(staging_failed)?;
    std::fs::create_dir_all(store.join("logs")).map_err(staging_failed)?;
    std::fs::create_dir_all(store.join("refs/heads")).map_err(staging_failed)?;
    std::fs::create_dir_all(store.join("refs/tags")).map_err(staging_failed)?;
    std::fs::write(store.join("objects/info/alternates"), &alternates).map_err(staging_failed)?;
    stage_visible_refs(scope, store, owned_head, run_id)?;
    stage_checked_copies(&scope.common_dir, store)?;
    // From the private copies, so what the box mounts read-only and what the
    // store holds are the same bytes.
    for name in [CONFIG_FILE, HEAD_FILE] {
        copy_tree_checked(&store.join(name), &trusted.join(name))?;
    }
    if isolate_worktree {
        stage_isolated_worktree(program, scope, store, owned_head.baseline())?;
    }
    Ok(())
}

/// Copy only the [`StagedRefs`] (both loose refs and filtered
/// `packed-refs`): this worktree's own branch, this run's scoped anchors and
/// the default branch's read copies, so sibling branch names and tips are
/// never exposed in the private store.
fn stage_visible_refs(
    scope: &GitScope,
    store: &Path,
    owned_head: &OwnedHead,
    run_id: Option<&str>,
) -> Result<(), StoreError> {
    let staged = StagedRefs {
        owned_branch: match owned_head {
            OwnedHead::Branch { reference, .. } => Some(reference.as_str()),
            OwnedHead::Detached { .. } => None,
        },
        run_id,
        default_branch: head_branch(&scope.common_dir)
            .and_then(|branch| branch.strip_prefix("refs/heads/").map(str::to_string)),
    };
    stage_scoped_refs(&scope.common_dir, store, &staged)?;
    stage_filtered_packed_refs(&scope.common_dir, store, &staged)
}

/// Copy `HEAD`, `config`, `shallow` and `info` through symlink-refusing
/// helpers so a symlink under `common/info` cannot exfiltrate an external
/// file into the writable private store.
fn stage_checked_copies(common_dir: &Path, store: &Path) -> Result<(), StoreError> {
    for name in ["HEAD", "config", "shallow"] {
        copy_tree_checked(&common_dir.join(name), &store.join(name))?;
    }
    // Skip `info/refs` (generated by `git update-server-info`) because it
    // lists sibling branch names and tip OIDs across the shared repository.
    copy_rel_tree_checked(
        common_dir,
        Path::new("info"),
        &store.join("info"),
        &["refs"],
    )
}

/// Copy ONLY the `staged` loose refs: this worktree's own branch, the
/// default branch copies, and this run's scoped `refs/forge/<run_id>` +
/// `refs/forge/keep/<run_id>/*` anchors.
fn stage_scoped_refs(
    common_dir: &Path,
    store: &Path,
    staged: &StagedRefs<'_>,
) -> Result<(), StoreError> {
    if let Some(branch) = staged.owned_branch {
        copy_loose_ref_checked(common_dir, store, branch)?;
    }
    if let Some(name) = staged.default_branch.as_deref() {
        copy_loose_ref_checked(common_dir, store, &format!("refs/heads/{name}"))?;
        for remote in rel_dir_names_checked(common_dir, Path::new("refs/remotes"))? {
            // A remote whose name is no UTF-8 is spelled lossily, which
            // names no file, so its copy is not staged.
            let reference = format!("refs/remotes/{}/{name}", remote.to_string_lossy());
            copy_loose_ref_checked(common_dir, store, &reference)?;
        }
    }
    if let Some(id) = staged.run_id {
        copy_loose_ref_checked(common_dir, store, &format!("refs/forge/{id}"))?;
        let keep_rel = format!("refs/forge/keep/{id}");
        copy_rel_tree_checked(
            common_dir,
            Path::new(&keep_rel),
            &store.join(&keep_rel),
            &[],
        )?;
    }
    Ok(())
}

/// Copy `packed-refs` filtered to ONLY header comments and the `staged`
/// refs (plus peeled `^` lines for kept refs). Refuses if `packed-refs` is a
/// symlink.
fn stage_filtered_packed_refs(
    common_dir: &Path,
    store: &Path,
    staged: &StagedRefs<'_>,
) -> Result<(), StoreError> {
    let src = common_dir.join("packed-refs");
    let Some(bytes) = read_optional_file_nofollow(&src)? else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut out = String::new();
    let mut keep_peeled = false;
    for line in text.lines() {
        if line.starts_with('#') {
            out.push_str(line);
            out.push('\n');
            keep_peeled = false;
        } else if line.starts_with('^') {
            if keep_peeled {
                out.push_str(line);
                out.push('\n');
            }
        } else if let Some((_, refname)) = line.split_once(' ') {
            keep_peeled = staged.holds(refname);
            if keep_peeled {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            keep_peeled = false;
        }
    }
    std::fs::write(store.join("packed-refs"), out).map_err(staging_failed)
}

pub(super) fn stage_isolated_worktree(
    program: &str,
    scope: &GitScope,
    store: &Path,
    baseline: Option<&str>,
) -> Result<(), StoreError> {
    let name = worktree_name(&scope.git_dir).ok_or_else(|| {
        StoreError::Staging("linked worktree git_dir has no directory name".into())
    })?;
    std::fs::create_dir_all(store.join("hooks")).map_err(staging_failed)?;
    std::fs::write(store.join("config.worktree"), "").map_err(staging_failed)?;
    let wt_dest = store.join("worktrees").join(name);
    std::fs::create_dir_all(&wt_dest).map_err(staging_failed)?;
    copy_worktree_admin(&scope.git_dir, &wt_dest)?;
    std::fs::create_dir_all(wt_dest.join("hooks")).map_err(staging_failed)?;
    std::fs::write(wt_dest.join("config"), "").map_err(staging_failed)?;
    std::fs::write(wt_dest.join("config.worktree"), "").map_err(staging_failed)?;
    std::fs::write(wt_dest.join("commondir"), "../..\n").map_err(staging_failed)?;
    // A seat starts from the committed tree. The host's staged changes
    // remain in its own index and are merged only if promotion succeeds.
    let index = wt_dest.join("index");
    git_with_env(
        program,
        &[
            "--git-dir",
            &wt_dest.to_string_lossy(),
            "-c",
            "core.sparseCheckout=false",
            "-c",
            "core.splitIndex=false",
            "-c",
            "core.hooksPath=/dev/null",
            "read-tree",
            baseline.unwrap_or("--empty"),
        ],
        &[("GIT_INDEX_FILE", index.as_os_str())],
    )?;
    Ok(())
}

fn copy_worktree_admin(from: &Path, to: &Path) -> Result<(), StoreError> {
    for entry in std::fs::read_dir(from).map_err(staging_failed)? {
        let entry = entry.map_err(staging_failed)?;
        if entry.file_type().map_err(staging_failed)?.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if SKIPPED_WORKTREE_ADMIN.contains(&name.to_string_lossy().as_ref()) {
            continue;
        }
        let path = entry.path();
        if entry.file_type().map_err(staging_failed)?.is_file() {
            copy_file_nofollow(&path, &to.join(name))?;
        } else {
            copy_tree_checked(&path, &to.join(name))?;
        }
    }
    Ok(())
}

/// The commit one ref names in one git directory, or `None` when that
/// directory has no such ref — an unborn branch on the host, or a branch
/// the seat deleted in its private store. `rev-parse --verify --quiet`
/// answers a missing ref with a non-zero exit and no output, which is an
/// ANSWER; a git that could not be run at all is a failure, and travels
/// as one rather than being read as "no such ref".
pub(super) fn ref_value(
    program: &str,
    git_dir: &str,
    reference: &str,
) -> Result<Option<String>, StoreError> {
    let peeled = format!("{reference}^{{commit}}");
    ref_object_value(program, git_dir, &peeled)
}

pub(super) fn ref_object_value(
    program: &str,
    git_dir: &str,
    rev: &str,
) -> Result<Option<String>, StoreError> {
    let run = run_git(
        program,
        &[
            "--git-dir",
            git_dir,
            "rev-parse",
            "--verify",
            "--quiet",
            rev,
        ],
    )?;
    Ok(run.ok.then_some(run.stdout))
}

#[cfg(test)]
mod tests;
