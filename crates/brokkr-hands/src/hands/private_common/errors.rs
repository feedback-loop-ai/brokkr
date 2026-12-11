//! Typed refusals for private Git common-directory validation, staging,
//! promotion, and cleanup (decision 0054; decision 0138 ruling 7).
//!
//! Each failure mode is a distinct enum variant carrying its structured
//! fields; operator text lives on the `#[error(...)]` attributes so tests
//! match variants and pin display text once (decision 0071 ruling 8).

use std::fmt;
use std::path::PathBuf;

use thiserror::Error;

/// A staging step's I/O failure, kept as the operator's text.
pub(super) fn staging_failed(error: impl fmt::Display) -> StoreError {
    StoreError::Staging(error.to_string())
}

/// One end of a branch move, for a line an operator reads: the commit, or
/// the words for a branch that had none.
pub(crate) fn oid_or_absent(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or("no commit")
}

/// Which path of a linked worktree failed canonical-directory validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeRole {
    /// The seat's workspace root.
    Workspace,
    /// The workspace's `.git` entry.
    WorkspaceGit,
    /// The per-worktree administrative git directory (`<common>/worktrees/<name>`).
    GitDir,
    /// The shared repository common directory.
    CommonDir,
}

impl fmt::Display for ScopeRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Workspace => f.write_str("workspace"),
            Self::WorkspaceGit => f.write_str("workspace .git"),
            Self::GitDir => f.write_str("git_dir"),
            Self::CommonDir => f.write_str("common_dir"),
        }
    }
}

/// Why a staged directory failed identity or disjointness verification before
/// reclaim or cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CleanupReason {
    #[error("staging path is not a real directory")]
    NotADirectory,
    #[error("staging directory identity changed (expected {expected:?}, found {found:?})")]
    IdentityChanged {
        expected: (u64, u64),
        found: (u64, u64),
    },
    #[error("staging directory overlaps the repository common directory")]
    OverlapsCommonDir,
    #[error("{0}")]
    Io(String),
}

/// Why a git scope cannot be served under the declared boundary
/// (decision 0054's threat model; decision 0138 ruling 7): each layout
/// that is not a genuine linked worktree Git itself created, by its own
/// cause.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ScopeRefusal {
    #[error(
        "the seat's git directory {} is the shared repository's own git directory, so a commit \
         would need the whole shared .git writable; the scoped runner refuses that (a primary \
         checkout reached through a subdirectory, a `--separate-git-dir` checkout, or a `.git` \
         file redirected at the parent). Run the seat from the repository root, or from a \
         linked `git worktree`",
        .git_dir.display()
    )]
    SharedGitDir { git_dir: PathBuf },
    /// `administrative` is `<common>/worktrees`, the parent Git would have
    /// placed the git directory under.
    #[error(
        "the seat's git directory {} is not one of the linked-worktree administrative \
         directories {} that its shared repository owns, so Git reached it through a `.git` \
         file rather than through `git worktree`; the scoped runner refuses to bind a \
         repository a workspace file pointed it at. Run the seat from the repository root, or \
         from a linked `git worktree`",
        .git_dir.display(),
        .administrative.join("<name>").display()
    )]
    NotAdministrative {
        git_dir: PathBuf,
        administrative: PathBuf,
    },
    #[error(
        "this seat's workspace has a symbolic link at {}, and `git worktree` writes a plain file \
         there; the scoped runner refuses a `.git` that is a second name for another worktree's \
         metadata. Run the seat from a linked `git worktree` git itself created",
        .workspace_git.display()
    )]
    SymlinkedGit { workspace_git: PathBuf },
    #[error(
        "the per-worktree git directory {} carries no `gitdir` back-pointer, so nothing outside \
         this seat's workspace ties it to {}; the scoped runner refuses to write git metadata it \
         cannot tie to the seat. Run the seat from a linked `git worktree` git itself created",
        .git_dir.display(),
        .workspace.display()
    )]
    NoBackPointer {
        git_dir: PathBuf,
        workspace: PathBuf,
    },
    #[error(
        "this seat's workspace {} is a subdirectory of the linked worktree at {}, and the scoped \
         runner serves a worktree at its own root: the writable root the box gives the seat would \
         not cover the rest of the worktree. Run the seat from {}",
        .workspace.display(),
        .root.display(),
        .root.display()
    )]
    Subdirectory { workspace: PathBuf, root: PathBuf },
    #[error(
        "the per-worktree git directory {} records {} as its worktree, not this seat's workspace \
         {}; refusing to bind another worktree's metadata",
        .git_dir.display(),
        .recorded.display(),
        .workspace.display()
    )]
    OtherWorktree {
        git_dir: PathBuf,
        recorded: PathBuf,
        workspace: PathBuf,
    },
    #[error(
        "the linked worktree's {role} path {} is not a canonical, readable directory; refusing \
         to stage a private Git common directory",
        .path.display()
    )]
    NonCanonical { role: ScopeRole, path: PathBuf },
    #[error(
        "this seat's workspace has a malformed `.git` gitfile at {}; refusing to stage a \
         private Git common directory",
        .workspace_git.display()
    )]
    MalformedGitFile { workspace_git: PathBuf },
    #[error(
        "the per-worktree `commondir` file at {} is missing, a symlink, or does not resolve to \
         the repository's common directory; refusing to stage a private Git common directory",
        .commondir.display()
    )]
    MissingCommonDir { commondir: PathBuf },
    #[error(
        "the per-worktree `gitdir` back-pointer at {} is a symbolic link; refusing to stage a \
         private Git common directory",
        .gitdir_file.display()
    )]
    SymlinkedBackPointer { gitdir_file: PathBuf },
    #[error(
        "the sealed workspace at {} carries a private common directory without sealed git \
         metadata; refusing to mount an unverified repository",
        .workspace.display()
    )]
    MissingGitMetadata { workspace: PathBuf },
}

/// Why the files staged for a private common directory cannot be mounted read-only.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StagedRefusal {
    /// `root` is a path the box can write that holds the staged directory.
    #[error(
        "the files the scoped runner mounts read-only are staged in {}, which lies under {} — a \
         path this seat's box can write, so a boxed command could rewrite the very files the \
         mounts stand for",
        .trusted.display(),
        .root.display()
    )]
    Writable { trusted: PathBuf, root: PathBuf },
    #[error("the staged file {} cannot be read ({cause})", .path.display())]
    Unreadable { path: PathBuf, cause: String },
    #[error(
        "the staged file {} is not a regular file; bubblewrap mounts a bind source with \
         MS_NODEV, so a device node masks the path with something the box cannot open and git \
         calls an unreadable config file fatal",
        .path.display()
    )]
    NotAFile { path: PathBuf },
    #[error("the staged file {} is not empty ({bytes} bytes)", .path.display())]
    NotEmpty { path: PathBuf, bytes: u64 },
    #[error(
        "the staged file {} is empty, and git reads it as a path rather than as an absence",
        .path.display()
    )]
    Empty { path: PathBuf },
}

/// Why a seat's private git store cannot be staged, reclaimed, promoted, or
/// safely cleaned up.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StoreError {
    #[error(
        "the repository at {} stores its refs with git's `{backend}` backend, and the scoped \
         runner builds the seat's private common directory by copying the `files` backend's ref \
         tree; it will not hand a seat a store whose branches are missing. Run the seat from a \
         standalone checkout, or convert the repository with `git refs migrate \
         --ref-format=files`",
        .common_dir.display()
    )]
    RefBackend {
        common_dir: PathBuf,
        backend: String,
    },
    #[error("brokkr seat: could not stage the seat's private git store: {0}")]
    Staging(String),
    #[error(
        "refused to stage symlink {} out of the shared git directory into the writable private \
         git store",
        .path.display()
    )]
    SymlinkInSource { path: PathBuf },
    #[error(
        "refused to stage a private git store for invalid run id `{run_id}`; run anchor \
         scoping requires an identifier without path traversal or separators"
    )]
    InvalidRunId { run_id: String },
    #[error(
        "the worktree at {} has no branch checked out, so there is no ref the seat owns and \
         nothing a commit could be promoted to; the scoped runner promotes exactly the branch a \
         worktree has checked out, because git refuses to check one branch out in two \
         worktrees. Run `git switch -c <branch>` in the worktree before the seat starts",
        .workspace.display()
    )]
    NoBranch { workspace: PathBuf },
    /// `target` is what the symbolic branch ref points to.
    #[error(
        "the worktree at {} targets symbolic ref {reference} -> {target}; the scoped runner \
         refuses to stage or promote a symbolic branch ref that could redirect updates onto \
         another worktree's branch",
        .workspace.display()
    )]
    SymbolicBranch {
        workspace: PathBuf,
        reference: String,
        target: String,
    },
    /// `other` is the main checkout or sibling worktree on the same branch.
    #[error(
        "the worktree at {} has {reference} checked out, and so does {}; the scoped runner \
         promotes the branch a worktree OWNS, and a branch two checkouts claim is owned by \
         neither. Run `git worktree repair`, or give this seat a branch of its own",
        .workspace.display(),
        .other.display()
    )]
    BranchTaken {
        workspace: PathBuf,
        reference: String,
        other: PathBuf,
    },
    /// The worktree's `HEAD` no longer symbolically names `reference` at
    /// promotion time (for example because the host switched or detached it
    /// while the seat ran).
    #[error(
        "the worktree at {} no longer has {reference} checked out at promotion time (HEAD is now \
         {}); refusing to promote or rewrite a switched-away worktree's index",
        .workspace.display(),
        .current.as_deref().unwrap_or("detached")
    )]
    HeadSwitched {
        workspace: PathBuf,
        reference: String,
        current: Option<String>,
    },
    /// The shared worktree inventory could not be enumerated.
    #[error("could not verify branch ownership in {}: {cause}", .path.display())]
    WorktreeInventory { path: PathBuf, cause: String },
    /// The host index could not be locked before merging it.
    #[error("could not lock the host worktree index at {}: {cause}", .path.display())]
    HostIndexLock { path: PathBuf, cause: String },
    /// The merged host index could not replace the old one.
    #[error("could not install the merged host worktree index at {}: {cause}", .path.display())]
    InstallHostIndex { path: PathBuf, cause: String },
    /// Merging the host worktree index from `from` to `to` conflicted with
    /// host-staged entries before any host ref moved.
    #[error(
        "could not merge the host worktree index at {} onto {reference} without overwriting \
         host-staged changes ({stderr}); refusing before moving any host ref",
        .workspace.display()
    )]
    IndexConflict {
        workspace: PathBuf,
        reference: String,
        stderr: String,
    },
    #[error(
        "could not take the seat's private git store back from the box before reading it as a \
         repository: {0}"
    )]
    Reclaim(String),
    #[error(
        "refused to reclaim private git staging directory {}: {reason}",
        .path.display()
    )]
    UnsafeReclaim {
        path: PathBuf,
        reason: CleanupReason,
    },
    #[error("the attempt's processes were not proven settled before promotion")]
    UnsettledAttempt,
    /// The ref stood at `baseline` when the seat started and stands at
    /// `now`; `None` is a ref with no commit yet.
    #[error(
        "{reference} moved on the host while the seat ran: it stood at {} when the seat started \
         and stands at {} now. The runner promotes the seat's commits onto the value the ref had \
         then, and will not overwrite work something else did meanwhile",
        oid_or_absent(.baseline),
        oid_or_absent(.now)
    )]
    Moved {
        reference: String,
        baseline: Option<String>,
        now: Option<String>,
    },
    #[error("`{program} {}` could not run: {cause}", .args.join(" "))]
    CouldNotRun {
        program: String,
        args: Vec<String>,
        cause: String,
    },
    #[error("`git {}` failed: {stderr}", .args.join(" "))]
    GitFailed { args: Vec<String>, stderr: String },
    #[error(
        "refused to remove private git staging directory {}: {reason}",
        .path.display()
    )]
    UnsafeCleanup {
        path: PathBuf,
        reason: CleanupReason,
    },
}

/// The refusal that KEEPS a seat's private store, naming where
/// its commits are: `problem` is the failure that kept it.
///
/// Reclaimed vs. unreclaimed are distinct variants so the operator's copy
/// only invites `git --git-dir=<path>` when the store was reclaimed back
/// from the box and re-authored from the shared repository.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeptStore<P> {
    /// The reclaim succeeded, so the refusal says how to read the commits.
    #[error(
        "brokkr seat: {problem}. The seat's commits are not lost: its private git store is kept \
         at {}, and `git --git-dir={} log {reference}` still reads them. Nothing removes that \
         directory afterwards; it is the operator's to delete once the commits are safe",
        .path.display(),
        .path.display()
    )]
    Reclaimed {
        problem: P,
        path: PathBuf,
        reference: String,
    },
    /// The reclaim failed (or was skipped because the child remained
    /// unsettled), so the refusal hands reclaim over in words, ending in
    /// the `alternates` line the runner would have written.
    #[error(
        "brokkr seat: {problem}. The seat's commits are not lost: its private git store is kept \
         at {}. But the runner could not take that directory back from the box ({cause}), so it \
         is NOT a repository the runner authored and this refusal will not invite git to read \
         it: a `commondir` the seat left redirects any `--git-dir` at a repository the seat \
         built, whose configuration names the commands git then runs. Take the directory back \
         by hand before reading it — delete every name in it except `objects`, `refs` and \
         `packed-refs`; remove `objects/info` too and recreate it with only `alternates`, then \
         write `{alternates}` into its `objects/info/alternates` and `ref: {reference}` into its \
         `HEAD` — and it is a repository again, with {reference} at the seat's commit. Nothing \
         removes that directory afterwards; it is the operator's to delete once the commits are \
         safe",
        .path.display()
    )]
    Unreclaimed {
        problem: P,
        path: PathBuf,
        reference: String,
        alternates: String,
        cause: String,
    },
    /// The host ref transaction committed, but post-promotion settlement failed.
    #[error(
        "brokkr seat: the host ref transaction for {reference} already committed, but \
         post-promotion settlement failed: {problem}. The private git store is kept at {}",
        .path.display()
    )]
    SettlementAfterPromotion {
        problem: P,
        path: PathBuf,
        reference: String,
    },
    /// Promotion succeeded, so the seat's commits are already on the host
    /// branch, but removing the staged private directory afterwards failed.
    #[error(
        "brokkr seat: promoted commits to {reference}, but could not remove the staged private \
         git store at {}: {problem}. The commits are already on {reference}; the leftover staging \
         directory is safe to remove once investigated",
        .path.display()
    )]
    CleanupAfterPromotion {
        problem: P,
        path: PathBuf,
        reference: String,
    },
}

/// Adapters and runtime boundaries format typed refusals into attempt error
/// strings at the edge.
impl From<StoreError> for String {
    fn from(error: StoreError) -> Self {
        error.to_string()
    }
}

impl From<Box<KeptStore<StoreError>>> for String {
    fn from(kept: Box<KeptStore<StoreError>>) -> Self {
        kept.to_string()
    }
}
