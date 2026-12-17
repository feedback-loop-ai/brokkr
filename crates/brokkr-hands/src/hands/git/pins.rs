//! Repository directory pinning for every engine Git invocation (decision
//! 0164 ruling 4): resolve a checkout's Git directories once into [`GitPins`],
//! refuse a primary Git directory that carries a `commondir` file, and hide
//! the directory-pin step inside the one shared command builder in
//! [`super::git_command_for`].

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::hands::HandsBoundary;

/// Which deployment boundary's ownership and `safe.directory` rules apply
/// when resolving a checkout or building an engine Git invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitPinTrust {
    /// `namespace`: Git's ownership checks stay on.
    Namespace,
    /// Opt-in verify snapshot: `namespace` discovery with an exact
    /// `safe.directory` scoped to the checkout (#1571).
    VerifySnapshot,
    /// `container`: exact `safe.directory` scoping to the checkout (#1570).
    Container,
}

impl From<HandsBoundary> for GitPinTrust {
    fn from(boundary: HandsBoundary) -> Self {
        match boundary {
            HandsBoundary::Namespace => Self::Namespace,
            HandsBoundary::Container => Self::Container,
        }
    }
}

/// Why an engine Git invocation was refused before running.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitPinError {
    #[error("primary git directory carries a commondir file at '{}'", .path.display())]
    PrimaryCommonDir { path: PathBuf },
    #[error("git repository pin refused at '{}': {detail}", .path.display())]
    Refused { path: PathBuf, detail: String },
    #[error("git repository pin I/O failure at '{}': {detail}", .path.display())]
    Io {
        path: PathBuf,
        kind: std::io::ErrorKind,
        detail: String,
    },
}

/// Resolved repository coordinates pinned onto an engine Git command.
///
/// Construct one through [`GitPins::resolve`] (or [`GitPins::from_dirs`] for
/// an arm-time pin), so callers cannot build an unpinned engine read by
/// accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPins {
    cwd: PathBuf,
    worktree: Option<PathBuf>,
    dirs: Option<(PathBuf, PathBuf)>,
    /// For an unresolved pin, the directory `GIT_CEILING_DIRECTORIES` stops
    /// Git before entering; `None` when the pin resolved the repository.
    ceiling: Option<PathBuf>,
}

struct ExpectedCheckout {
    toplevel: PathBuf,
    dirs: Option<(PathBuf, PathBuf)>,
}

/// What a physical `.git` entry names: usable directories, or a regular
/// gitfile whose content Git itself will refuse.
enum ClassifiedGitDirs {
    Dirs(PathBuf, PathBuf),
    UnusableGitFile(&'static str),
}

impl GitPins {
    /// Resolve `repo`'s Git directories under `trust`, refusing a primary
    /// Git directory that carries a `commondir` file instead of following it.
    /// A path outside any Git repository resolves to an unpinned command
    /// wrapper so Git itself still answers "not a repository".
    pub fn resolve(repo: &Path, trust: GitPinTrust) -> Result<Self, GitPinError> {
        let Some(expected) = expected_checkout(repo)? else {
            return Ok(Self::unresolved(repo));
        };
        // Discover up to the enclosing checkout so Git can report its own
        // refusal (for example dubious ownership), but never past it into an
        // enclosing repository.
        let ceiling = expected.toplevel.parent().map(Path::to_path_buf);
        let Some((expected_git_dir, expected_common_dir)) = expected.dirs else {
            // A regular `.git` file that names no usable directory is a
            // gitfile Git itself treats as fatal (`invalid gitfile format` or
            // `not a git repository`), never skipping upward past it. Left
            // unresolved, the caller gets Git's own words; the ceiling still
            // fences discovery at the enclosing checkout boundary.
            return Ok(Self::unresolved_with_ceiling(repo, ceiling));
        };
        let trust_repo = repo;
        let ask = |question: &str| ask_absolute(trust_repo, trust, question);
        let git_dir = ask("--git-dir")?;
        let common_dir = ask("--git-common-dir")?;
        let (Some(git_dir), Some(common_dir)) = (git_dir, common_dir) else {
            return Ok(Self::unresolved_with_ceiling(repo, ceiling));
        };
        if !same_canonical(&git_dir, &expected_git_dir)
            || !same_canonical(&common_dir, &expected_common_dir)
        {
            return Err(GitPinError::Refused {
                path: repo.to_path_buf(),
                detail: "Git resolved a directory other than the enclosing checkout's".into(),
            });
        }
        let worktree = match ask("--show-toplevel")? {
            Some(top) if same_canonical(&top, &expected.toplevel) => Some(expected.toplevel),
            Some(_) => {
                return Err(GitPinError::Refused {
                    path: repo.to_path_buf(),
                    detail: "Git discovery escaped its checkout boundary".into(),
                })
            }
            None => None,
        };
        Ok(Self {
            cwd: repo.to_path_buf(),
            worktree,
            dirs: Some((canonical_or(&git_dir), canonical_or(&common_dir))),
            ceiling: None,
        })
    }

    /// Resolve an explicit bare repository only when `repo` itself is the
    /// exact bare Git directory and passes `trust`'s ownership check,
    /// refusing a bare git directory that carries a `commondir` file. Any
    /// other path (including a planted `core.bare=false` directory or a
    /// subdirectory inside a bare repository) resolves to `None`.
    pub fn resolve_explicit_bare(
        repo: &Path,
        trust: GitPinTrust,
    ) -> Result<Option<Self>, GitPinError> {
        resolve_bare(repo, trust)
    }

    /// Pin already resolved directories (arm-time coordinates, or a trusted
    /// private Git scope).
    pub fn from_dirs(
        cwd: &Path,
        worktree: Option<&Path>,
        git_dir: &Path,
        common_dir: &Path,
    ) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            worktree: worktree.map(Path::to_path_buf),
            dirs: Some((git_dir.to_path_buf(), common_dir.to_path_buf())),
            ceiling: None,
        }
    }

    fn unresolved(repo: &Path) -> Self {
        Self::unresolved_with_ceiling(repo, unresolved_ceiling(repo))
    }

    fn unresolved_with_ceiling(repo: &Path, ceiling: Option<PathBuf>) -> Self {
        Self {
            cwd: repo.to_path_buf(),
            worktree: None,
            dirs: None,
            ceiling,
        }
    }

    pub fn is_repository(&self) -> bool {
        self.dirs.is_some()
    }

    pub fn toplevel(&self) -> Option<&Path> {
        self.worktree.as_deref()
    }

    pub fn git_dir(&self) -> Option<&Path> {
        self.dirs.as_ref().map(|(git, _)| git.as_path())
    }

    pub fn common_dir(&self) -> Option<&Path> {
        self.dirs.as_ref().map(|(_, common)| common.as_path())
    }

    pub(super) fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub(super) fn pin(&self, cmd: &mut Command) {
        if let Some((git_dir, common_dir)) = &self.dirs {
            pin_git_dirs(cmd, self.worktree.as_deref(), git_dir, common_dir);
        } else if let Some(ceiling) = &self.ceiling {
            pin_unresolved_ceiling(cmd, ceiling);
        }
    }
}

/// The parent of `cwd` that an unresolved invocation may not ascend into.
fn unresolved_ceiling(cwd: &Path) -> Option<PathBuf> {
    let absolute = std::fs::canonicalize(cwd)
        .or_else(|_| std::path::absolute(cwd))
        .unwrap_or_else(|_| cwd.to_path_buf());
    absolute.parent().map(Path::to_path_buf)
}

/// Fence an unresolved invocation so Git cannot discover upward past its
/// boundary if the layout changes after resolution. `GIT_CEILING_DIRECTORIES`
/// splits on ':', so a path containing one cannot be spelled losslessly; no
/// truncated ceiling is set there.
fn pin_unresolved_ceiling(cmd: &mut Command, ceiling: &Path) {
    if !ceiling.as_os_str().as_encoded_bytes().contains(&b':') {
        cmd.env("GIT_CEILING_DIRECTORIES", ceiling);
    }
}

/// Pin an engine Git invocation to resolved `git_dir` and `common_dir`, with
/// `worktree` when the repository has a work tree (decision 0164 ruling 4).
///
/// Measured on Git 2.53.0: with `.git/commondir` pointing to `evil` (carrying
/// `evil/objects -> ../objects`, `evil/refs -> ../refs`, and `evil/config`
/// with `[core] fsmonitor` or `[log] showSignature` + `[gpg] program`),
/// passing `--git-dir <git_dir> --work-tree <worktree>` and
/// `GIT_COMMON_DIR=<common_dir>` causes `git rev-parse --path-format=absolute
/// --git-common-dir` to report `<common_dir>`, omits `evil/config` from
/// `git config --show-scope --list`, and runs no `evil/config` program.
///
/// This is the shared invocation's own step, called only through
/// [`super::git_command_for`]; no caller pins separately.
fn pin_git_dirs(cmd: &mut Command, worktree: Option<&Path>, git_dir: &Path, common_dir: &Path) {
    cmd.arg("--git-dir").arg(git_dir);
    if let Some(worktree) = worktree {
        cmd.arg("--work-tree").arg(worktree);
    }
    cmd.env("GIT_COMMON_DIR", common_dir);
}

fn discovery_command(repo: &Path, trust: GitPinTrust, extra: &[&str]) -> Command {
    let mut cmd = super::scrubbed_git_command("git");
    cmd.current_dir(repo);
    match trust {
        GitPinTrust::Namespace => {}
        GitPinTrust::Container => super::apply_safe_directory(&mut cmd, repo),
        GitPinTrust::VerifySnapshot => super::apply_verify_safe_directories(&mut cmd, repo),
    }
    cmd.args(extra);
    cmd
}

fn discovery_output(
    repo: &Path,
    trust: GitPinTrust,
    args: &[&str],
) -> Option<std::process::Output> {
    let mut command = discovery_command(repo, trust, args);
    let out = crate::process::spawned::output(&mut command).ok()?;
    out.status.success().then_some(out)
}

fn ask_absolute(
    repo: &Path,
    trust: GitPinTrust,
    question: &str,
) -> Result<Option<PathBuf>, GitPinError> {
    let out = discovery_output(
        repo,
        trust,
        &["rev-parse", "--path-format=absolute", question],
    );
    Ok(out.and_then(|out| super::parse_git_directory(&out.stdout)))
}

fn resolve_bare(repo: &Path, trust: GitPinTrust) -> Result<Option<GitPins>, GitPinError> {
    let probe = ["-c", "safe.bareRepository=all"];
    let mut git_args = probe.to_vec();
    git_args.extend(["rev-parse", "--path-format=absolute", "--git-dir"]);
    let Some(out) = discovery_output(repo, trust, &git_args) else {
        return Ok(None);
    };
    let Some(reported) = super::parse_git_directory(&out.stdout) else {
        return Ok(None);
    };
    let Some(canonical_repo) = std::fs::canonicalize(repo).ok() else {
        return Ok(None);
    };
    if canonical_or(&reported) != canonical_repo {
        return Ok(None);
    }
    let mut bare_args = probe.to_vec();
    bare_args.extend(["rev-parse", "--is-bare-repository"]);
    let Some(bare) = discovery_output(repo, trust, &bare_args) else {
        return Ok(None);
    };
    if bare.stdout.trim_ascii() != b"true" {
        return Ok(None);
    }
    refuse_commondir_entry(&canonical_repo)?;
    Ok(Some(GitPins {
        cwd: repo.to_path_buf(),
        worktree: None,
        dirs: Some((canonical_repo.clone(), canonical_repo)),
        ceiling: None,
    }))
}

fn expected_checkout(repo: &Path) -> Result<Option<ExpectedCheckout>, GitPinError> {
    let Ok(canonical) = std::fs::canonicalize(repo) else {
        return Ok(None);
    };
    let Some(toplevel) = canonical
        .ancestors()
        .find(|dir| super::has_local_git(dir))
        .map(Path::to_path_buf)
    else {
        return Ok(None);
    };
    let dirs = match classify_git_dirs(&toplevel)? {
        ClassifiedGitDirs::Dirs(git_dir, common_dir) => Some((git_dir, common_dir)),
        ClassifiedGitDirs::UnusableGitFile(_) => None,
    };
    Ok(Some(ExpectedCheckout { toplevel, dirs }))
}

/// The canonical `(git_dir, common_dir)` named by the physical `.git` entry
/// at `toplevel`, without asking Git: the one `.git` directory/gitfile
/// classifier shared by [`GitPins::resolve`] and the read-only guard's
/// expected-directory check. Refuses an entry it cannot classify (dangling
/// symlink, FIFO, socket, other non-regular file) and a primary git directory
/// that carries a `commondir` file.
pub fn expected_git_dirs(toplevel: &Path) -> Result<(PathBuf, PathBuf), GitPinError> {
    match classify_git_dirs(toplevel)? {
        ClassifiedGitDirs::Dirs(git_dir, common_dir) => Ok((git_dir, common_dir)),
        ClassifiedGitDirs::UnusableGitFile(detail) => Err(GitPinError::Refused {
            path: toplevel.join(".git"),
            detail: detail.into(),
        }),
    }
}

fn classify_git_dirs(toplevel: &Path) -> Result<ClassifiedGitDirs, GitPinError> {
    let entry = toplevel.join(".git");
    // `has_local_git` already bounded discovery at this entry. An entry it
    // bounds that Git would skip and discover past (FIFO, socket, dangling
    // symlink, any other non-regular file) must refuse here: falling through
    // to an unpinned command would let Git discover upward into an enclosing
    // repository (commission 1088b14 finding 2).
    let meta = match std::fs::metadata(&entry) {
        Ok(meta) => meta,
        Err(error) => {
            return Err(GitPinError::Refused {
                path: entry,
                detail: format!("cannot classify .git entry: {error}"),
            })
        }
    };
    if meta.is_dir() {
        let dir = canonical_dir(&entry)?;
        refuse_commondir_entry(&dir)?;
        return Ok(ClassifiedGitDirs::Dirs(dir.clone(), dir));
    }
    if !meta.is_file() {
        return Err(GitPinError::Refused {
            path: entry,
            detail: "'.git' entry is neither a directory nor a regular gitfile".into(),
        });
    }
    let Some(target_dir) = gitfile_target_dir(&entry) else {
        return Ok(ClassifiedGitDirs::UnusableGitFile(
            "malformed or unreadable .git gitfile",
        ));
    };
    if !target_dir.is_dir() {
        return Ok(ClassifiedGitDirs::UnusableGitFile(
            "gitfile target is not a directory",
        ));
    }
    if let Some(common) = linked_worktree_common(&target_dir, &entry)? {
        return Ok(ClassifiedGitDirs::Dirs(target_dir, common));
    }
    refuse_commondir_entry(&target_dir)?;
    Ok(ClassifiedGitDirs::Dirs(target_dir.clone(), target_dir))
}

fn canonical_dir(path: &Path) -> Result<PathBuf, GitPinError> {
    std::fs::canonicalize(path).map_err(|error| GitPinError::Io {
        path: path.to_path_buf(),
        kind: error.kind(),
        detail: error.to_string(),
    })
}

fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_canonical(left: &Path, right: &Path) -> bool {
    canonical_or(left) == canonical_or(right)
}

fn refuse_commondir_entry(git_dir: &Path) -> Result<(), GitPinError> {
    let commondir = git_dir.join("commondir");
    match std::fs::symlink_metadata(&commondir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(GitPinError::PrimaryCommonDir { path: commondir }),
        Err(error) => Err(GitPinError::Io {
            path: commondir,
            kind: error.kind(),
            detail: error.to_string(),
        }),
    }
}

fn read_regular_single_line(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let trimmed = bytes.trim_ascii();
    let line = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
    if line.is_empty() || line.contains(&b'\n') || line.contains(&b'\r') {
        return None;
    }
    Some(line.to_vec())
}

fn parse_backpointer(git_dir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let text = std::str::from_utf8(bytes).ok()?;
    let path = PathBuf::from(text);
    Some(if path.is_absolute() {
        path
    } else {
        git_dir.join(path)
    })
}

/// The common directory of a directory laid out as Git's linked-worktree
/// administrative git dir (`<common>/worktrees/<name>`), or `None`.
fn linked_common_dir(git_dir: &Path) -> Option<PathBuf> {
    let commondir_bytes = read_regular_single_line(&git_dir.join("commondir"))?;
    let commondir = PathBuf::from(std::str::from_utf8(&commondir_bytes).ok()?);
    let resolved = if commondir.is_absolute() {
        commondir
    } else {
        git_dir.join(commondir)
    };
    let common = std::fs::canonicalize(&resolved).ok()?;
    let name = git_dir.file_name()?;
    (git_dir == common.join("worktrees").join(name)).then_some(common)
}

/// The canonical git directory a `.git` gitfile points at, or `None` when it
/// cannot be read, parsed, or resolves to no directory.
fn gitfile_target_dir(git_entry: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(git_entry).ok()?;
    let base = git_entry.parent().unwrap_or(git_entry);
    let target = crate::hands::snapshot::parse_gitfile_target(base, &bytes)?;
    std::fs::canonicalize(target).ok()
}

/// The legitimate common directory of a linked-worktree administrative git
/// directory (`<common>/worktrees/<name>` with a matching `gitdir`
/// back-pointer); `None` for a primary git directory or any malformed layout.
fn linked_worktree_common(git_dir: &Path, entry: &Path) -> Result<Option<PathBuf>, GitPinError> {
    let Some(common) = linked_common_dir(git_dir) else {
        return Ok(None);
    };
    let Some(gitdir_bytes) = read_regular_single_line(&git_dir.join("gitdir")) else {
        return Ok(None);
    };
    let Some(target) = parse_backpointer(git_dir, &gitdir_bytes) else {
        return Ok(None);
    };
    let Ok(entry_canonical) = std::fs::canonicalize(entry) else {
        return Ok(None);
    };
    if canonical_or(&target) != entry_canonical {
        return Ok(None);
    }
    Ok(Some(common))
}

/// Refuse a primary Git directory reached from `git_entry` (a checkout's
/// `.git` directory, a `.git` gitfile, or a standalone git directory) when it
/// carries a `commondir` file. A linked worktree's administrative directory
/// is not primary: its `commondir` is part of Git's topology.
pub fn refuse_primary_commondir(git_entry: &Path) -> Result<(), GitPinError> {
    let meta = match std::fs::metadata(git_entry) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(GitPinError::Io {
                path: git_entry.to_path_buf(),
                kind: error.kind(),
                detail: error.to_string(),
            })
        }
    };
    if meta.is_dir() {
        let dir = canonical_dir(git_entry)?;
        if linked_direct_admin(&dir)? {
            return Ok(());
        }
        return refuse_commondir_entry(&dir);
    }
    if !meta.is_file() {
        return Ok(());
    }
    let Some(target_dir) = gitfile_target_dir(git_entry) else {
        return Ok(());
    };
    if linked_worktree_common(&target_dir, git_entry)?.is_some() {
        return Ok(());
    }
    refuse_commondir_entry(&target_dir)
}

/// Whether a directly supplied git directory is a linked worktree's
/// administrative directory (topology and back-pointer only).
fn linked_direct_admin(git_dir: &Path) -> Result<bool, GitPinError> {
    if linked_common_dir(git_dir).is_none() {
        return Ok(false);
    }
    let Some(gitdir_bytes) = read_regular_single_line(&git_dir.join("gitdir")) else {
        return Ok(false);
    };
    let Some(target) = parse_backpointer(git_dir, &gitdir_bytes) else {
        return Ok(false);
    };
    Ok(target.file_name() == Some(std::ffi::OsStr::new(".git")))
}
