//! Scoped post-attempt promotion out of a seat's private Git common
//! directory into the real shared repository (decision 0054; decision 0138
//! ruling 7).
//!
//! Only objects reachable from the worktree's own checked-out branch — and,
//! when scoped to a run id, that run's own anchors under `refs/forge/<run>`
//! and `refs/forge/keep/<run>/*` that the seat actually modified — are
//! fetched with `fetch.fsckObjects=true` and applied atomically in a single
//! `git update-ref --no-deref -z --stdin` compare-and-swap transaction.

use std::path::{Path, PathBuf};

use rustix::fs::{open, Mode, OFlags};

use super::errors::{oid_or_absent, staging_failed, KeptStore, StoreError};
use super::fs_ops::copy_file_nofollow;
use super::git::{git, git_bytes, git_with_env, git_with_stdin, run_git_with_env};
use super::scope::GitScope;
use super::store::{
    head_branch, head_symref_target, keep_store, list_run_anchors, other_checkout_on,
    ref_object_value, ref_value, resolve_symbolic_ref, OwnedHead, SeatGitStore,
};

/// The reflog message the promoted branch carries, so the host's
/// `git reflog` says who moved it.
const PROMOTION_MESSAGE: &str = "brokkr: the seat's commits, promoted from its private git store";

/// What a promotion moved, for the line left in the seat's stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promotion {
    /// The branch the worktree owns.
    pub reference: String,
    /// Where the host's branch stood before, or `None` for a branch with
    /// no commit yet.
    pub from: Option<String>,
    /// The commit the seat left.
    pub to: String,
}

impl Promotion {
    /// The one line appended to a seat's stderr, so the journal's tail says
    /// which ref moved and between which commits.
    pub fn summary(&self) -> String {
        format!(
            "brokkr seat: promoted the seat's commits to {} ({} -> {})",
            self.reference,
            oid_or_absent(&self.from),
            self.to
        )
    }
}

/// One ref the seat actually changed relative to its pre-seat baseline.
struct PlannedUpdate {
    reference: String,
    baseline: Option<String>,
    to: String,
    is_branch: bool,
    temp_ref: String,
}

/// RAII cleanup guard for temporary per-seat promotion refs
/// (`refs/brokkr/promotion-*`) so a fetch or CAS conflict never leaks refs
/// in the shared repository.
struct TempRefCleanup<'a> {
    program: &'a str,
    common: &'a str,
    refs: Vec<String>,
}

impl TempRefCleanup<'_> {
    fn delete(&self, reference: &str) -> Result<String, StoreError> {
        git(
            self.program,
            &[
                "--git-dir",
                self.common,
                "update-ref",
                "-d",
                "--no-deref",
                reference,
            ],
        )
    }

    /// Delete every temporary promotion ref explicitly, returning the first
    /// git failure if any delete fails.
    fn finish(mut self) -> Result<(), StoreError> {
        let refs = std::mem::take(&mut self.refs);
        let mut first_err = None;
        for reference in refs {
            if let Err(err) = self.delete(&reference) {
                first_err.get_or_insert(err);
            }
        }
        first_err.map_or(Ok(()), Err)
    }
}

impl Drop for TempRefCleanup<'_> {
    fn drop(&mut self) {
        for reference in std::mem::take(&mut self.refs) {
            let _ = self.delete(&reference);
        }
    }
}

/// Move the seat's work out of the private store and into the shared
/// repository: the worktree's own branch, plus any run-scoped `refs/forge/*`
/// anchors the seat modified when staged for a run.
///
/// The store is RECLAIMED first ([`SeatGitStore::reclaim`]): the box held
/// it, and everything below reads it as a repository outside every box.
///
/// The objects travel through git's own local transport into per-seat
/// temporary refs no worktree can have checked out, and all changed refs
/// then move atomically in ONE `git update-ref --no-deref -z --stdin`
/// compare-and-swap transaction against the BASELINES recorded before the
/// seat started. A ref the seat never modified (including a host-updated
/// run anchor) is skipped; a ref the host moved meanwhile refuses atomically
/// with the store kept and every temporary promotion ref cleaned up.
///
/// The fetch disables the shared repository's automatic maintenance: a
/// promotion ADDS objects and moves refs, and repacking the operator's
/// object store is neither. `None` means the worktree's branch did not move
/// (or the store was staged for a read-only detached-HEAD gate). Everything
/// else the seat wrote — a sibling's branch, a tag, a remote-tracking ref,
/// an object nothing reaches — stays in the private store and is discarded
/// with it. The refusal is boxed: it carries the failure, the kept path and
/// the reclaim's own words.
pub fn promote_seat_commits(
    store: SeatGitStore,
    scope: &GitScope,
) -> Result<Option<Promotion>, Box<KeptStore<StoreError>>> {
    promote_seat_commits_with("git", store, scope)
}

/// The promotion over an injected `git`, so each way it can fail is
/// reachable from a test without breaking a real repository.
pub(crate) fn promote_seat_commits_with(
    program: &str,
    store: SeatGitStore,
    scope: &GitScope,
) -> Result<Option<Promotion>, Box<KeptStore<StoreError>>> {
    match promote(program, &store, scope) {
        Ok(promotion) => {
            let path = store.store_path().to_path_buf();
            let reference = store.reference().to_string();
            match store.cleanup() {
                Ok(()) => Ok(promotion),
                Err(problem) => Err(Box::new(KeptStore::CleanupAfterPromotion {
                    problem,
                    path,
                    reference,
                })),
            }
        }
        Err(PromotionFailure::BeforeCommit(problem)) => Err(Box::new(keep_store(store, problem))),
        Err(PromotionFailure::AfterCommit(problem)) => {
            let reference = store.reference().to_string();
            Err(Box::new(KeptStore::SettlementAfterPromotion {
                problem,
                path: store.kept(),
                reference,
            }))
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum PromotionFailure {
    #[error(transparent)]
    BeforeCommit(#[from] StoreError),
    #[error(transparent)]
    AfterCommit(StoreError),
}

fn promote(
    program: &str,
    store: &SeatGitStore,
    scope: &GitScope,
) -> Result<Option<Promotion>, PromotionFailure> {
    // Before ANY trusted git touches the store. Everything below reads it
    // as a repository — `rev-parse` here, `upload-pack` inside the fetch —
    // and until this runs, what git resolves the store WITH is whatever
    // the box left there.
    store.reclaim()?;
    let private = store.store_path().to_string_lossy().into_owned();
    let common = scope.common_dir.to_string_lossy().into_owned();
    let planned = plan_updates(program, store, &private)?;
    if planned.is_empty() {
        return Ok(None);
    }
    // Refuse existing conflicts before fetching. Check branch ownership
    // again after the fetch and index preparation, just before committing.
    let branch = planned.iter().find(|update| update.is_branch);
    validate_branch_owner(program, scope, branch)?;
    validate_planned_updates(program, scope, &common, &planned)?;
    fetch_and_commit(program, store, scope, &private, &common, &planned, branch)?;
    let branch = planned
        .into_iter()
        .find(|u| u.is_branch)
        .map(|u| Promotion {
            reference: u.reference,
            from: u.baseline,
            to: u.to,
        });
    Ok(branch)
}

fn fetch_and_commit(
    program: &str,
    store: &SeatGitStore,
    scope: &GitScope,
    private: &str,
    common: &str,
    planned: &[PlannedUpdate],
    branch: Option<&PlannedUpdate>,
) -> Result<(), PromotionFailure> {
    let refresh = match branch {
        Some(_) if store.refresh_index => !refresh_blocked_by_content_filter(program, scope)?,
        _ => false,
    };
    let guard = fetch_to_temp_refs(program, private, common, planned)?;
    let prepared_index = match branch {
        Some(update) if store.refresh_index => Some(prepare_merged_index(
            program, scope, common, update, refresh,
        )?),
        _ => None,
    };
    validate_branch_owner(program, scope, branch)?;
    commit_ref_transaction(program, common, planned)?;
    if let Some(prepared) = prepared_index {
        prepared.install().map_err(PromotionFailure::AfterCommit)?;
    }
    guard.finish().map_err(PromotionFailure::AfterCommit)?;
    Ok(())
}

/// Compute the delta set of refs the seat actually changed relative to its
/// pre-seat baselines. Untouched anchors are skipped even if the host moved
/// them mid-attempt.
fn plan_updates(
    program: &str,
    store: &SeatGitStore,
    private: &str,
) -> Result<Vec<PlannedUpdate>, StoreError> {
    let mut planned = Vec::new();
    if let OwnedHead::Branch {
        reference,
        baseline,
    } = &store.owned_head
    {
        if let Some(to) = ref_value(program, private, reference)? {
            if baseline.as_deref() != Some(to.as_str()) {
                planned.push(PlannedUpdate {
                    reference: reference.clone(),
                    baseline: baseline.clone(),
                    to,
                    is_branch: true,
                    temp_ref: store.promotion_ref.clone(),
                });
            }
        }
    }
    if let Some(run_id) = store.run_id.as_deref() {
        let private_anchors = list_run_anchors(program, private, run_id)?;
        for (idx, (anchor_ref, to)) in private_anchors.into_iter().enumerate() {
            let baseline = store.anchor_baselines.get(&anchor_ref).cloned();
            if baseline.as_deref() == Some(to.as_str()) {
                continue;
            }
            // The first update planned takes the seat's own promotion ref;
            // every later anchor takes a name of its own.
            let temp_ref = if planned.is_empty() {
                store.promotion_ref.clone()
            } else {
                format!("{}-anchor-{idx}", store.promotion_ref)
            };
            planned.push(PlannedUpdate {
                reference: anchor_ref,
                baseline,
                to,
                is_branch: false,
                temp_ref,
            });
        }
    }
    Ok(planned)
}

/// Refuse when either a sibling or a changed HEAD has taken this branch
/// out of the promoting worktree's exclusive ownership.
fn validate_branch_owner(
    program: &str,
    scope: &GitScope,
    branch: Option<&PlannedUpdate>,
) -> Result<(), StoreError> {
    let Some(update) = branch else {
        return Ok(());
    };
    if let Some(other) = other_checkout_on(program, scope, &update.reference)? {
        return Err(StoreError::BranchTaken {
            workspace: scope.workspace.clone(),
            reference: update.reference.clone(),
            other,
        });
    }
    if head_branch(&scope.git_dir).as_deref() != Some(update.reference.as_str()) {
        return Err(StoreError::HeadSwitched {
            workspace: scope.workspace.clone(),
            reference: update.reference.clone(),
            current: head_symref_target(&scope.git_dir),
        });
    }
    Ok(())
}

/// Verify every target ref on the host is NOT a symbolic ref and still
/// stands at its pre-seat baseline before any host ref is mutated.
fn validate_planned_updates(
    program: &str,
    scope: &GitScope,
    common: &str,
    planned: &[PlannedUpdate],
) -> Result<(), StoreError> {
    // The compare-and-swap below is only as good as what it compares
    // AGAINST. Reading the host here and swapping against what was just
    // read would close a window a few milliseconds wide; the window that
    // matters is the seat's whole life. So every changed ref is compared
    // with the baseline recorded before the seat started, and any symbolic
    // ref or concurrent host move refuses atomically before mutating.
    for update in planned {
        if let Some(target) = resolve_symbolic_ref(program, common, &update.reference)? {
            return Err(StoreError::SymbolicBranch {
                workspace: scope.workspace.clone(),
                reference: update.reference.clone(),
                target,
            });
        }
        let now = if update.is_branch {
            ref_value(program, common, &update.reference)?
        } else {
            ref_object_value(program, common, &update.reference)?
        };
        if now != update.baseline {
            return Err(StoreError::Moved {
                reference: update.reference.clone(),
                baseline: update.baseline.clone(),
                now,
            });
        }
    }
    Ok(())
}

/// Fetch all objects reachable from `planned` into per-seat temporary refs
/// (with `fetch.fsckObjects=true` and automatic maintenance disabled),
/// returning a [`TempRefCleanup`] guard that deletes every temporary ref even
/// if index preparation or the ref transaction fails.
fn fetch_to_temp_refs<'a>(
    program: &'a str,
    private: &str,
    common: &'a str,
    planned: &[PlannedUpdate],
) -> Result<TempRefCleanup<'a>, StoreError> {
    let temp_refs: Vec<String> = planned.iter().map(|u| u.temp_ref.clone()).collect();
    let guard = TempRefCleanup {
        program,
        common,
        refs: temp_refs,
    };
    let refspecs: Vec<String> = planned
        .iter()
        .map(|u| format!("+{}:{}", u.reference, u.temp_ref))
        .collect();
    // The one write path into the shared object store, so it is the one
    // place to check what travels: `fetch.fsckObjects` makes git validate
    // every object in the received pack before it lands, rather than
    // accepting whatever the seat's pack says. Set on the command line,
    // because a value read from the repository's own config is one this
    // run did not choose.
    //
    // And no automatic maintenance, by any of the paths a git version
    // reaches it through. A promotion moves refs and adds the objects
    // behind them; `git fetch` otherwise ends by running the RECEIVING
    // repository's maintenance, and that repacks. Rewriting the operator's
    // object store is not what promoting a branch is for, it runs under a
    // configuration this run did not choose, and it is detached by default.
    // Given as CONFIG rather than as `--no-auto-maintenance`: an unknown
    // config key is ignored by every git, while a flag an older git does
    // not know is fatal to the whole fetch.
    let mut fetch_args: Vec<&str> = vec![
        "--git-dir",
        common,
        // The shared invocation denies every transport by default through
        // `GIT_ALLOW_PROTOCOL=`; the promotion fetch reads this run's own
        // engine-created private store over the local file transport only,
        // never a repository-configured remote. The environment variable
        // outranks repository config, so the single allowed protocol is
        // passed as environment beside the config pin.
        "-c",
        "protocol.file.allow=always",
        "-c",
        "fetch.fsckObjects=true",
        "-c",
        "maintenance.auto=false",
        "-c",
        "gc.auto=0",
        "-c",
        "gc.autoPackLimit=0",
        "fetch",
        "--no-tags",
        "--no-write-fetch-head",
        "--quiet",
        private,
    ];
    fetch_args.extend(refspecs.iter().map(String::as_str));
    git_with_env(
        program,
        &fetch_args,
        &[("GIT_ALLOW_PROTOCOL", std::ffi::OsStr::new("file"))],
    )?;
    Ok(guard)
}

/// Apply every ref update atomically in one `git update-ref --no-deref -z
/// --stdin` transaction. Absent baselines emit `create <ref>\0<new>\0` (not
/// `update <ref>\0<new>\0\0`, which would perform an unchecked overwrite) so
/// concurrent host creation between validation and commit fails atomically.
fn commit_ref_transaction(
    program: &str,
    common: &str,
    planned: &[PlannedUpdate],
) -> Result<(), StoreError> {
    let mut tx = Vec::new();
    tx.extend_from_slice(b"start\0");
    for update in planned {
        if let Some(old) = update.baseline.as_deref() {
            tx.extend_from_slice(b"update ");
            tx.extend_from_slice(update.reference.as_bytes());
            tx.push(0);
            tx.extend_from_slice(update.to.as_bytes());
            tx.push(0);
            tx.extend_from_slice(old.as_bytes());
            tx.push(0);
        } else {
            tx.extend_from_slice(b"create ");
            tx.extend_from_slice(update.reference.as_bytes());
            tx.push(0);
            tx.extend_from_slice(update.to.as_bytes());
            tx.push(0);
        }
    }
    tx.extend_from_slice(b"commit\0");

    git_with_stdin(
        program,
        &[
            "--git-dir",
            common,
            "update-ref",
            "-m",
            PROMOTION_MESSAGE,
            "--no-deref",
            "-z",
            "--stdin",
        ],
        &tx,
    )?;
    Ok(())
}

/// The lock name Git uses for all host worktree index writers.
struct HostIndexLock(PathBuf);

impl HostIndexLock {
    fn acquire(git_dir: &Path) -> Result<Self, StoreError> {
        let path = git_dir.join("index.lock");
        open(
            &path,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o666),
        )
        .map_err(|err| StoreError::HostIndexLock {
            path: path.clone(),
            cause: err.to_string(),
        })?;
        Ok(Self(path))
    }
}

impl Drop for HostIndexLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A merged host worktree index staged in a temporary directory inside
/// `<git_dir>` (same filesystem as `<git_dir>/index`) ready for atomic
/// replacement once the ref transaction commits.
struct PreparedIndex {
    _lock: HostIndexLock,
    _temp_dir: tempfile::TempDir,
    staged_index: PathBuf,
    host_index: PathBuf,
}

impl PreparedIndex {
    /// Atomically replace the host worktree's index with the prepared merged
    /// index.
    fn install(self) -> Result<(), StoreError> {
        std::fs::rename(&self.staged_index, &self.host_index).map_err(|err| {
            StoreError::InstallHostIndex {
                path: self.host_index.clone(),
                cause: err.to_string(),
            }
        })
    }
}

/// Whether the promotion's `update-index --refresh` must be skipped: a
/// worktree-scoped config or an active content filter in the exact
/// configuration the refresh invocation (`--git-dir <git_dir> --work-tree
/// <work_tree>`) reads. The check uses the same directories, working tree
/// and shared classifier as the runtime preflight, so `includeIf.gitdir` and
/// `extensions.worktreeConfig` cannot make the check and the refresh see
/// different filters (commission 1088b16 item 2).
fn refresh_blocked_by_content_filter(program: &str, scope: &GitScope) -> Result<bool, StoreError> {
    let git_dir = scope.git_dir.to_string_lossy().into_owned();
    let work_tree = scope.workspace.to_string_lossy().into_owned();
    let args = [
        "--git-dir",
        &git_dir,
        "--work-tree",
        &work_tree,
        "config",
        "--show-scope",
        "--null",
        "--list",
    ];
    let listed = git_bytes(program, &args)?;
    let listed =
        crate::hands::ConfigListing::guard(&listed).map_err(|shape| StoreError::GitFailed {
            args: vec!["config".into()],
            stderr: shape.to_string(),
        })?;
    if listed.refuses_worktree_config() {
        return Ok(true);
    }
    Ok(!matches!(
        crate::hands::classify_content_filters(&listed),
        crate::hands::ContentFilterCheck::Clear
    ))
}

/// Stage the merged host worktree index into a temporary copy of the host
/// index using `git read-tree -i -m <from> <to>` BEFORE committing the ref
/// transaction.
///
/// `-i` ignores working-tree stat comparison (needed because the seat already
/// wrote `<to>`'s edits to existing tracked files in the worktree while the
/// host index still stood at `<from>`) while preserving unrelated host-staged
/// entries and still refusing cleanly when BOTH host index and seat commit
/// modified the same path to different contents.
fn prepare_merged_index(
    program: &str,
    scope: &GitScope,
    common: &str,
    update: &PlannedUpdate,
    refresh: bool,
) -> Result<PreparedIndex, StoreError> {
    let git_dir = scope.git_dir.to_string_lossy().into_owned();
    let work_tree = scope.workspace.to_string_lossy().into_owned();
    let lock = HostIndexLock::acquire(&scope.git_dir)?;
    let host_index = scope.git_dir.join("index");
    let temp_dir = tempfile::Builder::new()
        .prefix(".brokkr-index-")
        .tempdir_in(&scope.git_dir)
        .map_err(staging_failed)?;
    let staged_index = temp_dir.path().join("index");
    copy_file_nofollow(&host_index, &staged_index)?;
    let old_tree = match update.baseline.as_deref() {
        Some(oid) => oid.to_string(),
        None => git(
            program,
            &[
                "--git-dir",
                common,
                "hash-object",
                "-t",
                "tree",
                "/dev/null",
            ],
        )?,
    };
    let index_env = [("GIT_INDEX_FILE", staged_index.as_os_str())];
    let merge = run_git_with_env(
        program,
        &[
            "--git-dir",
            &git_dir,
            "--work-tree",
            &work_tree,
            "read-tree",
            "-i",
            "-m",
            &old_tree,
            &update.to,
        ],
        &index_env,
    )?;
    if !merge.ok {
        return Err(StoreError::IndexConflict {
            workspace: scope.workspace.clone(),
            reference: update.reference.clone(),
            stderr: merge.stderr,
        });
    }
    // Refresh stat cache for worktree files matching the updated index;
    // exit status 1 merely indicates dirty worktree entries (expected when
    // the host has unrelated unstaged changes), while preserving unrelated
    // host-staged index entries. Never refresh through an active content
    // filter: `update-index --refresh` compares worktree content and runs a
    // configured clean filter on the host (commission 1088b16 item 2).
    if refresh {
        let _ = run_git_with_env(
            program,
            &[
                "--git-dir",
                &git_dir,
                "--work-tree",
                &work_tree,
                "update-index",
                "--refresh",
                "-q",
            ],
            &index_env,
        )?;
    }
    Ok(PreparedIndex {
        _lock: lock,
        _temp_dir: temp_dir,
        staged_index,
        host_index,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod coverage_c_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn refresh_blocked_surfaces_git_and_malformed_config_errors() {
        let dir = tempfile::tempdir().unwrap();
        let scope = GitScope {
            git_dir: dir.path().join(".git"),
            common_dir: dir.path().join(".git"),
            workspace: dir.path().to_path_buf(),
        };
        assert!(matches!(
            refresh_blocked_by_content_filter("false", &scope),
            Err(StoreError::GitFailed { .. })
        ));

        let fake_git = dir.path().join("fake-git.sh");
        std::fs::write(&fake_git, "#!/bin/sh\nprintf 'malformed-without-nul'\n").unwrap();
        std::fs::set_permissions(&fake_git, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err =
            refresh_blocked_by_content_filter(fake_git.to_str().unwrap(), &scope).unwrap_err();
        assert!(matches!(err, StoreError::GitFailed { .. }));
    }
}
