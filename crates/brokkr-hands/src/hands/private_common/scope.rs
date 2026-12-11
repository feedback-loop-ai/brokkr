//! Linked-worktree topology and fail-closed scope checks shared by the
//! workspace box (`brokkr-hands`), the engine (`brokkr-runtime`), and the
//! dsh sandbox runner (`brokkr-drivers`) (decision 0054; decision 0138
//! ruling 7).
//!
//! Supported repository layouts for boxed attempts:
//!
//! - **Non-Git directories, primary checkouts (at root or subdirectory),
//!   submodules, and `--separate-git-dir` checkouts** return `Ok(None)` from
//!   [`detect_linked_scope`] and run without a linked-worktree private common
//!   directory (unless `.git` is a symlink or malformed gitfile, which always
//!   refuses fail-closed).
//! - **Genuine linked `git worktree` checkouts** (`<common>/worktrees/<name>`
//!   with non-symlink `.git`, `gitdir` back-pointer, and `commondir`) are
//!   validated fail-closed by [`validate_linked_scope`] and served through a
//!   private Git common directory (`files` ref backend only; `reftable` refuses
//!   fail-closed before the seat starts).

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use super::errors::{ScopeRefusal, ScopeRole, StagedRefusal};
use crate::hands::GitFacts;

/// The three git paths resolved for a seat before it starts: the workspace
/// root, the per-worktree git directory, and the shared git common directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitScope {
    /// The seat's workspace root.
    pub workspace: PathBuf,
    /// The per-worktree git directory (`git rev-parse --git-dir`).
    pub git_dir: PathBuf,
    /// The shared git directory (`git rev-parse --git-common-dir`).
    pub common_dir: PathBuf,
}

/// Path identity for scope checks: resolved where both resolve, so a
/// symlinked spelling agrees with a canonical workspace.
pub fn same_path(left: &Path, right: &Path) -> bool {
    resolve(left) == resolve(right)
}

/// A path with every symlink and `..` component resolved where the host
/// can resolve it. A path that does not exist keeps its literal spelling:
/// canonicalize only fails when a component is missing or unreadable, in
/// which case literal equality is the only comparison available.
pub(super) fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// True when `inner` lies at or under `outer`, both resolved.
pub fn within(inner: &Path, outer: &Path) -> bool {
    resolve(inner).starts_with(resolve(outer))
}

/// Detect whether `workdir` is a linked Git worktree or carries a broken
/// `.git` gitfile / symlink, failing closed with typed [`ScopeRefusal`] on
/// any malformed or symlinked layout even when `git rev-parse` failed.
///
/// Returns `Ok(None)` for non-Git directories, primary checkouts (at root
/// or reached through a subdirectory), submodules, and `--separate-git-dir`
/// checkouts whose `.git` pointer is valid and standalone (no `commondir`).
pub fn detect_linked_scope(
    workdir: &Path,
    git: &GitFacts,
) -> Result<Option<GitScope>, ScopeRefusal> {
    let resolved = resolve(workdir);
    for root in resolved.ancestors() {
        let dot_git = root.join(".git");
        match std::fs::symlink_metadata(&dot_git) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(ScopeRefusal::SymlinkedGit {
                    workspace_git: dot_git,
                });
            }
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => {
                return scope_from_gitfile(root, &dot_git, git).map(|scope| {
                    scope.map(|mut scope| {
                        scope.workspace = workdir.to_path_buf();
                        scope
                    })
                });
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(_) => {
                return Err(ScopeRefusal::NonCanonical {
                    role: ScopeRole::WorkspaceGit,
                    path: dot_git,
                });
            }
        }
    }
    Ok(linked_from_facts(workdir, git))
}

/// Return a linked-worktree candidate from `GitFacts` only when `git_dir`
/// and `common_dir` are distinct (as in a linked worktree or a subdirectory
/// of one). A primary checkout (root or subdirectory) has `git_dir ==
/// common_dir` and returns `None`.
fn linked_from_facts(workdir: &Path, git: &GitFacts) -> Option<GitScope> {
    let (git_dir, common_dir) = git.git_dir.as_ref().zip(git.common_dir.as_ref())?;
    if same_path(git_dir, common_dir) {
        return None;
    }
    Some(GitScope {
        workspace: workdir.to_path_buf(),
        git_dir: git_dir.clone(),
        common_dir: common_dir.clone(),
    })
}

fn scope_from_gitfile(
    workdir: &Path,
    dot_git: &Path,
    git: &GitFacts,
) -> Result<Option<GitScope>, ScopeRefusal> {
    let raw_target = parse_gitfile_raw(dot_git)?;
    let parsed_git_dir = resolve_relative(workdir, &raw_target);
    check_gitfile_target_no_symlinks(workdir, &raw_target, &parsed_git_dir)?;
    let commondir_path = parsed_git_dir.join("commondir");
    match std::fs::symlink_metadata(&commondir_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ScopeRefusal::MissingCommonDir {
                commondir: commondir_path,
            });
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            // A `.git` file pointing directly at a repository's shared common
            // directory (carrying `worktrees/` or naming another checkout's
            // `.git` directory) MUST NEVER fall through to the unisolated
            // writable common-dir path.
            let has_worktrees = std::fs::symlink_metadata(parsed_git_dir.join("worktrees")).is_ok();
            let foreign_dot_git = parsed_git_dir.file_name() == Some(std::ffi::OsStr::new(".git"))
                && parsed_git_dir
                    .parent()
                    .is_none_or(|parent| !same_path(parent, workdir));
            if has_worktrees || foreign_dot_git {
                return Err(ScopeRefusal::SharedGitDir {
                    git_dir: parsed_git_dir,
                });
            }
            // A submodule (`gitdir: ../.git/modules/<name>`) or
            // `--separate-git-dir` checkout has a plain `.git` gitfile
            // pointing to a standalone non-symlink git directory with no
            // `commondir`, and Git reports `git_dir == common_dir == parsed_git_dir`.
            let standalone = git
                .git_dir
                .as_ref()
                .zip(git.common_dir.as_ref())
                .is_some_and(|(gd, cd)| {
                    same_path(gd, cd) && same_path(gd, &parsed_git_dir) && parsed_git_dir.is_dir()
                });
            if standalone {
                return Ok(None);
            }
            if !parsed_git_dir.is_dir() {
                return Err(ScopeRefusal::MalformedGitFile {
                    workspace_git: dot_git.to_path_buf(),
                });
            }
            return Err(ScopeRefusal::MissingCommonDir {
                commondir: commondir_path,
            });
        }
        Err(_) => {
            return Err(ScopeRefusal::MissingCommonDir {
                commondir: commondir_path,
            });
        }
    }
    if let (Some(git_dir), Some(common_dir)) = (&git.git_dir, &git.common_dir) {
        return Ok(Some(GitScope {
            workspace: workdir.to_path_buf(),
            git_dir: git_dir.clone(),
            common_dir: common_dir.clone(),
        }));
    }
    let git_dir = resolve(&parsed_git_dir);
    let common_dir = resolve(&parse_commondir(&git_dir)?);
    Ok(Some(GitScope {
        workspace: workdir.to_path_buf(),
        git_dir,
        common_dir,
    }))
}

/// Why this scope cannot be served under the declared boundary, or
/// `None`. The driver calls it before the seat starts so an unsupported
/// layout refuses early, naming the remedy; the runner calls it again on
/// every command, because its argv is the last gate before bubblewrap.
///
/// A scope whose common directory already sits inside the workspace
/// needs nothing and is never refused: the box's own workspace bind covers
/// it. Every other scope must be a genuine linked worktree, proved
/// against the host and not against anything the model could have
/// written, because Git resolves both directories by FOLLOWING the
/// workspace's own `.git` file:
///
/// 1. **The git directory is not the shared repository.** A commit needs
///    `index.lock` and `HEAD.lock` inside it, so serving `git_dir ==
///    common_dir` means mounting the whole shared `.git` writable — every
///    sibling worktree and every submodule config and hook with it. A
///    primary checkout reached through a subdirectory, a
///    `--separate-git-dir` checkout and a worktree `.git` file redirected
///    at the parent all resolve here.
/// 2. **The git directory sits where Git itself would have put it**, at
///    `<common_dir>/worktrees/<name>`. Without this, a seat that writes
///    `<workspace>/.git` -> `gitdir: <workspace>/fake` and fills
///    `<workspace>/fake/commondir` with an unrelated repository's path
///    makes Git report that repository as the common directory, and the
///    runner would then bind a directory under it read-write.
/// 3. **The `gitdir` back-pointer exists and names a `.git` INSIDE this
///    seat's workspace directory.** The topology check alone is not
///    enough: a workspace `.git` file may name a REAL administrative
///    directory belonging to another worktree of another repository. The
///    back-pointer lives inside `git_dir`, outside the workspace and
///    therefore outside anything a seat can write, so it is the
///    trustworthy end of the pair. A directory with no back-pointer is
///    refused, not excused.
///
///    What is compared is the back-pointer's PARENT against the
///    workspace, never the back-pointer against `<workspace>/.git`.
///    `<workspace>/.git` is a path the seat OWNS, and the comparison
///    resolves symlinks: a seat that replaces its own `.git` with a
///    symlink to another worktree's `.git` file makes both sides resolve
///    to the victim's path, and the two ends of the pair then agree
///    about a repository this seat does not own. The parent is the one
///    end no workspace write can move — the victim's worktree root is
///    not this seat's workspace however the seat spells it. A symlink at
///    `<workspace>/.git` is refused outright as well: `git worktree`
///    never writes one, so its presence is evidence rather than a
///    spelling.
pub fn scope_refusal(scope: &GitScope) -> Option<ScopeRefusal> {
    if scope.common_dir.starts_with(&scope.workspace) {
        return None;
    }
    let git_dir = scope.git_dir.clone();
    if same_path(&scope.git_dir, &scope.common_dir) {
        return Some(ScopeRefusal::SharedGitDir { git_dir });
    }
    let administrative = scope.common_dir.join("worktrees");
    if !scope
        .git_dir
        .parent()
        .is_some_and(|parent| same_path(parent, &administrative))
    {
        return Some(ScopeRefusal::NotAdministrative {
            git_dir,
            administrative,
        });
    }
    // A seat can write its own `.git`, and `git worktree` writes a plain
    // file there. A SYMLINK is a second name for a `.git` this seat does
    // not own, and it exists only to make a resolving comparison agree
    // with the wrong repository, so it is refused before anything is
    // compared.
    let workspace_git = scope.workspace.join(".git");
    if std::fs::symlink_metadata(&workspace_git).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Some(ScopeRefusal::SymlinkedGit { workspace_git });
    }
    let workspace = scope.workspace.clone();
    let Some(recorded) = recorded_worktree(scope) else {
        return Some(ScopeRefusal::NoBackPointer { git_dir, workspace });
    };
    // The DIRECTORY the back-pointer names is what must be this seat's
    // workspace. Comparing the pointer itself against `<workspace>/.git`
    // would compare against a path the seat owns, and a symlink there
    // would make both sides resolve to the victim's `.git`; the worktree
    // root the pointer names is the end no workspace write can move.
    let recorded_root = recorded.parent();
    if recorded_root.is_some_and(|root| same_path(root, &scope.workspace)) {
        return None;
    }
    // The back-pointer names a real worktree that CONTAINS this seat's
    // workspace: the seat was started in a subdirectory of its worktree.
    // Nothing is pointing at another worktree here, and saying so would
    // misname the cause; the remedy is the worktree's own root.
    if let Some(root) = recorded_root {
        if within(&scope.workspace, root) {
            return Some(ScopeRefusal::Subdirectory {
                workspace,
                root: root.to_path_buf(),
            });
        }
    }
    Some(ScopeRefusal::OtherWorktree {
        git_dir,
        recorded,
        workspace,
    })
}

/// Strict fail-closed validation for a boxed seat's linked worktree
/// (decision 0138 ruling 7). Returns `Ok(None)` for a primary checkout
/// whose `.git` directory lives directly inside `workspace`, or
/// `Ok(Some(name))` carrying the linked worktree's single-component
/// administrative name under `<common_dir>/worktrees/<name>`.
pub fn validate_linked_scope(scope: &GitScope) -> Result<Option<String>, ScopeRefusal> {
    let workspace_git = scope.workspace.join(".git");
    let git_meta = std::fs::symlink_metadata(&workspace_git).ok();
    if git_meta
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_symlink())
    {
        return Err(ScopeRefusal::SymlinkedGit { workspace_git });
    }
    if scope.common_dir.starts_with(&scope.workspace)
        && same_path(&scope.git_dir, &scope.common_dir)
        && git_meta.as_ref().is_some_and(std::fs::Metadata::is_dir)
    {
        return Ok(None);
    }
    require_canonical_dir(ScopeRole::Workspace, &scope.workspace)?;
    require_canonical_dir(ScopeRole::GitDir, &scope.git_dir)?;
    require_canonical_dir(ScopeRole::CommonDir, &scope.common_dir)?;
    validate_back_pointer(&scope.git_dir)?;
    if let Some(refusal) = scope_refusal(scope) {
        return Err(refusal);
    }
    let gitfile_target = parse_gitfile(&scope.workspace, &workspace_git)?;
    if !same_path(&gitfile_target, &scope.git_dir) {
        return Err(ScopeRefusal::MalformedGitFile { workspace_git });
    }
    let commondir_target = parse_commondir(&scope.git_dir)?;
    if !same_path(&commondir_target, &scope.common_dir) {
        return Err(ScopeRefusal::MissingCommonDir {
            commondir: scope.git_dir.join("commondir"),
        });
    }
    // `scope_refusal` proved `git_dir` sits directly under `<common>/worktrees`,
    // and `require_canonical_dir` proved `git_dir` is a canonical directory, so
    // `worktree_name` is always present (verified by `validate_linked_scope` tests).
    Ok(worktree_name(&scope.git_dir))
}

/// Require `path` to be an existing, canonical, non-symlink, readable directory.
fn require_canonical_dir(role: ScopeRole, path: &Path) -> Result<(), ScopeRefusal> {
    is_canonical_readable_dir(path)
        .then_some(())
        .ok_or_else(|| ScopeRefusal::NonCanonical {
            role,
            path: path.to_path_buf(),
        })
}

fn is_canonical_readable_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    std::fs::canonicalize(path).is_ok_and(|canon| canon == path) && std::fs::read_dir(path).is_ok()
}

/// Read a non-symlink regular file containing one non-empty single-line string.
fn read_single_line_file(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }
    Some(trimmed.to_string())
}

/// Parse `<workspace>/.git` as a plain regular file holding a single
/// `gitdir: <target>` line, returning the raw target path before resolution.
fn parse_gitfile_raw(workspace_git: &Path) -> Result<PathBuf, ScopeRefusal> {
    read_single_line_file(workspace_git)
        .and_then(|line| {
            line.strip_prefix("gitdir:")
                .map(str::trim)
                .map(str::to_string)
        })
        .filter(|target| !target.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| ScopeRefusal::MalformedGitFile {
            workspace_git: workspace_git.to_path_buf(),
        })
}

/// Parse `<workspace>/.git` as a plain regular file holding a single
/// `gitdir: <target>` line, returning the target resolved against `workspace`.
fn parse_gitfile(workspace: &Path, workspace_git: &Path) -> Result<PathBuf, ScopeRefusal> {
    parse_gitfile_raw(workspace_git).map(|target| resolve_relative(workspace, &target))
}

/// Refuse a `.git` gitfile target reached through any symlink component
/// (intermediate or leaf) before canonicalization so a symlinked
/// `--separate-git-dir` or redirected gitfile never bypasses isolation.
fn check_gitfile_target_no_symlinks(
    workdir: &Path,
    raw_target: &Path,
    parsed_git_dir: &Path,
) -> Result<(), ScopeRefusal> {
    if std::fs::symlink_metadata(parsed_git_dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(ScopeRefusal::NonCanonical {
            role: ScopeRole::GitDir,
            path: parsed_git_dir.to_path_buf(),
        });
    }
    let (mut cur, components): (PathBuf, Vec<Component<'_>>) = if raw_target.is_relative() {
        (resolve(workdir), raw_target.components().collect())
    } else {
        let mut wd_comps = workdir.components().peekable();
        let mut tgt_comps = raw_target.components().peekable();
        let mut prefix = PathBuf::new();
        while let (Some(a), Some(b)) = (wd_comps.peek(), tgt_comps.peek()) {
            if a == b {
                prefix.push(a.as_os_str());
                wd_comps.next();
                tgt_comps.next();
            } else {
                break;
            }
        }
        (prefix, tgt_comps.collect())
    };
    for comp in components {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                cur.pop();
            }
            // A root (reached only from a workdir that is not absolute)
            // replaces `cur`, and is checked like any other component.
            Component::Normal(_) | Component::RootDir | Component::Prefix(_) => {
                cur.push(comp.as_os_str());
                if std::fs::symlink_metadata(&cur).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    return Err(ScopeRefusal::NonCanonical {
                        role: ScopeRole::GitDir,
                        path: cur,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Refuse a symlinked `<git_dir>/gitdir` back-pointer.
fn validate_back_pointer(git_dir: &Path) -> Result<(), ScopeRefusal> {
    let gitdir_file = git_dir.join("gitdir");
    let meta = std::fs::symlink_metadata(&gitdir_file).ok();
    if meta.is_some_and(|m| m.file_type().is_symlink()) {
        return Err(ScopeRefusal::SymlinkedBackPointer { gitdir_file });
    }
    Ok(())
}

/// Parse `<git_dir>/commondir` as a regular non-symlink file holding a single
/// non-empty path, returning it resolved against `git_dir`.
fn parse_commondir(git_dir: &Path) -> Result<PathBuf, ScopeRefusal> {
    let commondir = git_dir.join("commondir");
    read_single_line_file(&commondir)
        .map(|line| resolve_relative(git_dir, Path::new(&line)))
        .ok_or(ScopeRefusal::MissingCommonDir { commondir })
}

/// Resolve `target` against `base` when `target` is relative.
fn resolve_relative(base: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        target.to_path_buf()
    } else {
        base.join(target)
    }
}

/// Extract the single normal directory name of a linked worktree's
/// administrative directory `<common>/worktrees/<name>`.
pub(crate) fn worktree_name(git_dir: &Path) -> Option<String> {
    let mut comps = git_dir.components();
    match comps.next_back()? {
        Component::Normal(name) => name.to_str().map(str::to_string),
        _ => None,
    }
}

/// The worktree `.git` file a linked worktree's `gitdir` pointer names.
/// `None` when the host has no readable, non-empty pointer — which for a
/// directory Git itself created never happens, and which the caller
/// therefore treats as a refusal rather than as an excuse.
fn recorded_worktree(scope: &GitScope) -> Option<PathBuf> {
    let recorded = std::fs::read_to_string(scope.git_dir.join("gitdir")).ok()?;
    let recorded = recorded.trim();
    if recorded.is_empty() {
        return None;
    }
    Some(resolve_relative(&scope.git_dir, Path::new(recorded)))
}

/// Why one staged file is not what the runner mounts, or `None`.
/// Uses `symlink_metadata` so a symlink to an empty regular file is still
/// refused, and requires a regular file so bubblewrap's `MS_NODEV` bind
/// cannot mask a config path with an unreadable device node.
pub fn staged_file_refusal(path: &Path, empty: bool) -> Option<StagedRefusal> {
    let path = path.to_path_buf();
    Some(match std::fs::symlink_metadata(&path) {
        Err(error) => StagedRefusal::Unreadable {
            path,
            cause: error.to_string(),
        },
        // A regular file, not a symlink, FIFO or device node: bubblewrap
        // mounts a bind source with `MS_NODEV`, so a device node masks the
        // path with something the box cannot open and git calls an
        // unreadable config file fatal.
        Ok(meta) if !meta.file_type().is_file() => StagedRefusal::NotAFile { path },
        Ok(meta) if empty && meta.len() != 0 => StagedRefusal::NotEmpty {
            path,
            bytes: meta.len(),
        },
        Ok(meta) if !empty && meta.len() == 0 => StagedRefusal::Empty { path },
        Ok(_) => return None,
    })
}

#[cfg(test)]
mod tests;
