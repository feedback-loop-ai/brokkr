//! Read-only Git base-commit resolution and branch-ownership guards for
//! managed worktrees (decision 0138 ruling 3). Never rebases, merges into, or
//! force-moves any branch.

use std::io;
use std::path::{Path, PathBuf};

use brokkr_core::worktree::{CommitOid, TreeKey};
use brokkr_hands::hands::{GitPinError, GitPinTrust, GitPins, HandsBoundary};
use brokkr_store::TreeRecord;
use thiserror::Error;

/// Why the shared content-filter preflight refused a Git read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ContentFilterError {
    #[error(transparent)]
    Pin(#[from] GitPinError),
    #[error("git content filter '{key}' is configured")]
    Configured { key: String },
    #[error("extensions.worktreeConfig is enabled")]
    WorktreeConfigEnabled,
    #[error("git content filter preflight refused: {detail}")]
    Unreadable { detail: String },
}

/// Refuse a worktree-reading Git command before Git can run a configured
/// clean, smudge or process filter (decision 0139 ruling 1; commission
/// 1088b15 item 2). This is the one shared refusal in
/// `snapshot::refuse_active_content_filters`, exposed for the folder
/// readout that asks Git without the engine crate.
pub fn refuse_active_content_filters(
    repo: &Path,
    boundary: HandsBoundary,
) -> Result<(), ContentFilterError> {
    use crate::snapshot::{refuse_active_content_filters as refuse_shared, SnapshotError};
    let trust = GitPinTrust::from(boundary);
    let pins = GitPins::resolve(repo, trust)?;
    let command = || {
        let mut cmd = brokkr_hands::hands::git_command_for(&pins, trust);
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        cmd
    };
    match refuse_shared(command) {
        Ok(()) => Ok(()),
        Err(SnapshotError::ContentFilterConfigured { key }) => {
            Err(ContentFilterError::Configured { key })
        }
        Err(SnapshotError::WorktreeConfigEnabled) => Err(ContentFilterError::WorktreeConfigEnabled),
        Err(SnapshotError::Pin(error)) => Err(ContentFilterError::Pin(error)),
        Err(
            SnapshotError::NotRepository { .. }
            | SnapshotError::NotRepositoryRoot { .. }
            | SnapshotError::HostConfigUnreadable { .. }
            | SnapshotError::InProgressOperation { .. }
            | SnapshotError::UnbornHead { .. }
            | SnapshotError::Spawn { .. }
            | SnapshotError::GitFailed { .. }
            | SnapshotError::TempIndex { .. }
            | SnapshotError::IndexLocked { .. }
            | SnapshotError::IndexModified { .. }
            | SnapshotError::HeadMoved { .. },
        ) => Err(ContentFilterError::Unreadable {
            detail: "content-filter preflight could not read repository config".into(),
        }),
    }
}

/// Why resolving a queued entry's base Git commit failed (decision 0138 ruling 3).
#[derive(Debug, Error)]
pub enum BaseCommitError {
    #[error(
        "base revision '{0}' is invalid; provide a non-empty Git revision not starting with '-'"
    )]
    InvalidRevision(String),
    #[error("cannot resolve base revision '{rev}' in '{}': {detail}", repo.display())]
    Unresolvable {
        repo: PathBuf,
        rev: String,
        detail: String,
    },
    #[error("git returned invalid commit OID '{raw}' for base revision '{rev}'")]
    InvalidOid { rev: String, raw: String },
    #[error(
        "declared default branch '{branch}' has neither refs/heads/{branch} nor refs/remotes/origin/{branch} in '{}'; pass --base <rev> explicitly or fetch the default branch",
        repo.display()
    )]
    DefaultBranchMissing { repo: PathBuf, branch: String },
    #[error("failed to invoke git in '{}' to resolve base revision: {source}", repo.display())]
    GitIo {
        repo: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Why a managed worktree branch cannot be used for a tree key (decision 0138 ruling 3).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorktreeBranchError {
    #[error(
        "branch '{branch}' already exists in '{}' and does not belong to a journaled tree record \
         for '{key}' (decision 0138 ruling 3)",
        repo.display()
    )]
    ForeignBranchExists {
        branch: String,
        repo: PathBuf,
        key: TreeKey,
    },
    #[error(
        "tree record belongs to '{found}', which does not match expected tree key '{expected}'"
    )]
    RecordKeyMismatch { expected: TreeKey, found: TreeKey },
    #[error("cannot inspect Git branches in '{}': {detail}", repo.display())]
    GitCheckFailed { repo: PathBuf, detail: String },
}

pub(super) struct GitOutput {
    pub(super) code: Option<i32>,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

fn run_git(repo: &Path, args: &[&str]) -> io::Result<GitOutput> {
    let trust = brokkr_hands::hands::GitPinTrust::Namespace;
    let pins = brokkr_hands::hands::GitPins::resolve(repo, trust)
        .map_err(|err| io::Error::new(io::ErrorKind::PermissionDenied, err))?;
    let output = brokkr_hands::hands::git_command_for(&pins, trust)
        .args(args)
        .output()?;
    Ok(GitOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    })
}

fn resolve_explicit_with(
    repo: &Path,
    rev: &str,
    git: &impl Fn(&Path, &[&str]) -> io::Result<GitOutput>,
) -> Result<CommitOid, BaseCommitError> {
    if rev.trim().is_empty() || rev.starts_with('-') {
        return Err(BaseCommitError::InvalidRevision(rev.to_string()));
    }
    let spec = format!("{rev}^{{commit}}");
    let out = git(repo, &["rev-parse", "--verify", "--quiet", &spec]).map_err(|source| {
        BaseCommitError::GitIo {
            repo: repo.to_path_buf(),
            source,
        }
    })?;
    if out.code != Some(0) {
        let detail = if out.stderr.is_empty() {
            format!("revision '{rev}' does not name a commit")
        } else {
            out.stderr
        };
        return Err(BaseCommitError::Unresolvable {
            repo: repo.to_path_buf(),
            rev: rev.to_string(),
            detail,
        });
    }
    CommitOid::parse(&out.stdout).map_err(|_| BaseCommitError::InvalidOid {
        rev: rev.to_string(),
        raw: out.stdout,
    })
}

fn repo_has_no_commits(
    repo: &Path,
    git: &impl Fn(&Path, &[&str]) -> io::Result<GitOutput>,
) -> bool {
    git(repo, &["rev-list", "--all", "--max-count=1"])
        .ok()
        .is_some_and(|out| out.code == Some(0) && out.stdout.is_empty())
}

fn try_rev_parse_commit(
    repo: &Path,
    spec: &str,
    git: &impl Fn(&Path, &[&str]) -> io::Result<GitOutput>,
) -> Option<CommitOid> {
    let target = format!("{spec}^{{commit}}");
    let out = git(repo, &["rev-parse", "--verify", "--quiet", &target]).ok()?;
    (out.code == Some(0))
        .then(|| CommitOid::parse(&out.stdout).ok())
        .flatten()
}

pub(super) fn resolve_base_commit_with(
    repo: &Path,
    explicit_base: Option<&str>,
    default_branch: Option<&str>,
    git: impl Fn(&Path, &[&str]) -> io::Result<GitOutput>,
) -> Result<Option<CommitOid>, BaseCommitError> {
    if let Some(rev) = explicit_base {
        return resolve_explicit_with(repo, rev, &git).map(Some);
    }
    let inside = git(repo, &["rev-parse", "--is-inside-work-tree"])
        .ok()
        .is_some_and(|out| out.code == Some(0) && out.stdout == "true");
    if !inside {
        return Ok(None);
    }
    if let Some(branch) = default_branch {
        let local_ref = format!("refs/heads/{branch}");
        if let Some(oid) = try_rev_parse_commit(repo, &local_ref, &git) {
            return Ok(Some(oid));
        }
        let remote_ref = format!("refs/remotes/origin/{branch}");
        if let Some(oid) = try_rev_parse_commit(repo, &remote_ref, &git) {
            return Ok(Some(oid));
        }
        if try_rev_parse_commit(repo, "HEAD", &git).is_none() && repo_has_no_commits(repo, &git) {
            return Ok(None);
        }
        return Err(BaseCommitError::DefaultBranchMissing {
            repo: repo.to_path_buf(),
            branch: branch.to_string(),
        });
    }
    Ok(try_rev_parse_commit(repo, "HEAD", &git))
}

/// Resolve the base commit OID for `brokkr queue add` (decision 0138 ruling 3):
///
/// - When `explicit_base` (`--base <rev>`) is provided, `<rev>` MUST resolve
///   to a commit in `repo` or a typed [`BaseCommitError`] is returned.
/// - When `explicit_base` is omitted and `repo` is a Git repository, resolves
///   the head of the realm's `default_branch` at that moment (checking
///   `refs/heads/<branch>` then `refs/remotes/origin/<branch>`, returning
///   [`BaseCommitError::DefaultBranchMissing`] when neither exists on a
///   non-empty repository; falling back to `HEAD` only when no
///   `default_branch` is declared; and returning `Ok(None)` when the repo has
///   no commits yet or is not a Git repository).
pub fn resolve_base_commit(
    repo: &Path,
    explicit_base: Option<&str>,
    default_branch: Option<&str>,
) -> Result<Option<CommitOid>, BaseCommitError> {
    resolve_base_commit_with(repo, explicit_base, default_branch, run_git)
}

pub(super) fn local_branch_exists_with(
    repo: &Path,
    branch: &str,
    git: impl Fn(&Path, &[&str]) -> io::Result<GitOutput>,
) -> Result<bool, WorktreeBranchError> {
    let ref_name = format!("refs/heads/{branch}");
    let out = git(repo, &["show-ref", "--verify", "--quiet", &ref_name]).map_err(|err| {
        WorktreeBranchError::GitCheckFailed {
            repo: repo.to_path_buf(),
            detail: err.to_string(),
        }
    })?;
    match out.code {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        other => Err(WorktreeBranchError::GitCheckFailed {
            repo: repo.to_path_buf(),
            detail: format!("git show-ref exited {other:?}: {}", out.stderr),
        }),
    }
}

fn local_branch_exists(repo: &Path, branch: &str) -> Result<bool, WorktreeBranchError> {
    local_branch_exists_with(repo, branch, run_git)
}

/// Check that the deterministic branch for `key` in `realm` can be used in
/// `repo` (decision 0138 ruling 3):
/// - If `existing_record` owns `(realm, key)`, reuse its recorded branch (a
///   work order's later entries keep its tree's branch).
/// - If `existing_record` belongs to another realm or no record exists for
///   `(realm, key)` and `refs/heads/<branch>` already exists in `repo`, refuse
///   by name with [`WorktreeBranchError::ForeignBranchExists`].
pub fn check_branch_available(
    repo: &Path,
    realm: &str,
    key: &TreeKey,
    existing_record: Option<&TreeRecord>,
) -> Result<String, WorktreeBranchError> {
    check_branch_available_with(repo, realm, key, existing_record, local_branch_exists)
}

/// [`check_branch_available`] with an injectable branch-existence probe
/// (decision 0071 ruling 2).
pub fn check_branch_available_with(
    repo: &Path,
    realm: &str,
    key: &TreeKey,
    existing_record: Option<&TreeRecord>,
    branch_exists: impl Fn(&Path, &str) -> Result<bool, WorktreeBranchError>,
) -> Result<String, WorktreeBranchError> {
    if let Some(record) = existing_record {
        if record.key != *key {
            return Err(WorktreeBranchError::RecordKeyMismatch {
                expected: key.clone(),
                found: record.key.clone(),
            });
        }
        if record.realm == realm {
            return Ok(record.branch.clone());
        }
    }
    let branch = key.branch();
    if branch_exists(repo, &branch)? {
        return Err(WorktreeBranchError::ForeignBranchExists {
            branch,
            repo: repo.to_path_buf(),
            key: key.clone(),
        });
    }
    Ok(branch)
}
