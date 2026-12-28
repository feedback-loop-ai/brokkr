//! Repository directory pinning for every engine Git invocation (decision
//! 0164 ruling 4): resolve a checkout's Git directories once into [`GitPins`],
//! refuse a primary Git directory that carries a `commondir` file, and hide
//! the directory-pin step inside the one shared command builder in
//! [`super::git_command_for`].

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::ask::{DiscoveryAnswers, RouteQuestion, Routes};
use super::checkout::{expected_checkout as discover_checkout, CheckoutDiscovery};
use super::direction::DirectionManifest;
use super::env::{EngineReadEnv, GitEnvironment, ObservedEnv};
use super::refusal::{EntryCause, GitPinError};
use super::route::{
    canonical_target, destination, entry_io, entry_io_context, gitfile_target, read_small_line,
    refuse_irregular, CanonicalPath, NextStepFile,
};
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

/// Resolved repository coordinates pinned onto an engine Git command.
///
/// Construct one through [`GitPins::resolve`] (or [`GitPins::from_dirs`] for
/// an arm-time pin), so callers cannot build an unpinned engine read by
/// accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPins {
    /// The Git program these pins invoke (the engine's supplied program;
    /// `git` for ordinary readers).
    program: OsString,
    cwd: PathBuf,
    worktree: Option<PathBuf>,
    dirs: Option<(PathBuf, PathBuf)>,
    /// For an unresolved pin, the directory `GIT_CEILING_DIRECTORIES` stops
    /// Git before entering; `None` when the pin resolved the repository.
    ceiling: Option<PathBuf>,
    /// The physical `.git` entry observed when this pin was resolved;
    /// [`GitPins::verify_entry`] refuses a later engine read if it changed.
    entry: Option<GitEntryIdentity>,
    /// Every direction-bearing entry observed when this pin was armed;
    /// [`GitPins::verify_entry`] refuses any change at close.
    direction: Option<DirectionManifest>,
    /// The ownership trust this pin was resolved under, used by the arm-time
    /// direction observation's Git index query.
    trust: GitPinTrust,
    /// The directory answers already asked while resolving this pin, reused by
    /// the arm's typed Git report instead of asking Git again (design DD7).
    discovery: Option<DiscoveryAnswers>,
}

/// The device, inode and (for a gitfile or symlink) bytes of the
/// checkout's physical `.git` entry when the repository pin was resolved,
/// plus the device and inode of the git and common directories it names
/// (decision 0164 ruling 4; commission 1088b15 item 1; commission 1088b16
/// item 3 `gitfile-target-swap-unseen`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct GitEntryIdentity {
    path: PathBuf,
    device: u64,
    inode: u64,
    bytes: Option<Vec<u8>>,
    link: Option<Vec<u8>>,
    target_dirs: Vec<(PathBuf, u64, u64)>,
}

struct ExpectedCheckout {
    toplevel: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    entry: GitEntryIdentity,
}

impl GitPins {
    /// Resolve `repo`'s Git directories under `trust`, refusing a primary
    /// Git directory that carries a `commondir` file instead of following it.
    /// A path outside any Git repository resolves to an unpinned command
    /// wrapper so Git itself still answers "not a repository".
    pub fn resolve(repo: &Path, trust: GitPinTrust) -> Result<Self, GitPinError> {
        let git = GitEnvironment::capture();
        Self::resolve_with(repo, trust, &git, None)
    }

    /// Judge inherited direction before inspecting any checkout entry. The
    /// caller has met a checkout at `repo`, so finding none here is an entry
    /// that disappeared, and refuses.
    pub fn arm_in(
        repo: &Path,
        trust: GitPinTrust,
        git: &GitEnvironment,
    ) -> Result<Self, GitPinError> {
        let observed = ObservedEnv::judge(&git.inherited)?;
        let mut pins = Self::resolve_with(repo, trust, git, Some(&observed))?;
        if pins.toplevel().is_none() {
            let gone = std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "checkout entry resolved to no repository",
            );
            return Err(entry_io(&repo.join(".git"), gone));
        }
        pins.arm_direction_observed(git, &observed)?;
        Ok(pins)
    }

    fn resolve_with(
        repo: &Path,
        trust: GitPinTrust,
        git: &GitEnvironment,
        observed: Option<&ObservedEnv<'_>>,
    ) -> Result<Self, GitPinError> {
        let git_observed = observed.is_some();
        let Some(expected) = expected_checkout(repo, git_observed)? else {
            return Ok(Self::unresolved(repo, trust, git.program.clone()));
        };
        let routes = observed.map(|observed| Routes {
            git,
            observed,
            entry: &expected.toplevel,
            trust,
        });
        let ceiling = expected.toplevel.parent().map(Path::to_path_buf);
        let ask = |question: RouteQuestion, flag: &str| {
            if let Some(routes) = &routes {
                return routes.directory(question).map(Some);
            }
            let command = EngineReadEnv(&git.inherited).command(&git.program);
            let answer = discovery_answer(
                command,
                repo,
                trust,
                &["rev-parse", "--path-format=absolute", flag],
            )?;
            Ok(answer.and_then(|stdout| super::parse_git_directory(&stdout)))
        };
        refuse_irregular_alternates(&expected.common_dir)?;
        let git_answer = ask(RouteQuestion::GitDir, "--git-dir")?;
        let common_answer = ask(RouteQuestion::CommonDir, "--git-common-dir")?;
        let (Some(git_dir), Some(common_dir)) = (&git_answer, &common_answer) else {
            return Ok(Self::unresolved_with_ceiling(
                repo,
                ceiling,
                trust,
                git.program.clone(),
            ));
        };
        if !same_canonical(git_dir, &expected.git_dir)
            || !same_canonical(common_dir, &expected.common_dir)
        {
            return Err(GitPinError::entry(repo, EntryCause::DirectoryMismatch));
        }
        let top_answer = ask(RouteQuestion::Toplevel, "--show-toplevel")?;
        let worktree = match &top_answer {
            Some(top) if same_canonical(top, &expected.toplevel) => Some(expected.toplevel.clone()),
            Some(_) => return Err(GitPinError::entry(repo, EntryCause::WorktreeMismatch)),
            None => None,
        };
        let discovery = DiscoveryAnswers {
            git_dir: git_dir.clone(),
            common_dir: common_dir.clone(),
            toplevel: top_answer,
        };
        let dirs = (canonical_target(git_dir), canonical_target(common_dir));
        Ok(Self {
            program: git.program.clone(),
            cwd: repo.to_path_buf(),
            worktree,
            dirs: Some(dirs),
            ceiling: None,
            entry: Some(expected.entry),
            direction: None,
            trust,
            discovery: Some(discovery),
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
            program: "git".into(),
            cwd: cwd.to_path_buf(),
            worktree: worktree.map(Path::to_path_buf),
            dirs: Some((git_dir.to_path_buf(), common_dir.to_path_buf())),
            ceiling: None,
            entry: None,
            direction: None,
            trust: GitPinTrust::Namespace,
            discovery: None,
        }
    }

    fn unresolved(repo: &Path, trust: GitPinTrust, program: OsString) -> Self {
        Self::unresolved_with_ceiling(repo, unresolved_ceiling(repo), trust, program)
    }

    fn unresolved_with_ceiling(
        repo: &Path,
        ceiling: Option<PathBuf>,
        trust: GitPinTrust,
        program: OsString,
    ) -> Self {
        Self {
            program,
            cwd: repo.to_path_buf(),
            worktree: None,
            dirs: None,
            ceiling,
            entry: None,
            direction: None,
            trust,
            discovery: None,
        }
    }

    /// Record the arm-time direction manifest on this pin: the pinned git and
    /// common directories, every nested `.git` entry in the worktree, and the
    /// index's gitlinks. Only a span's arm calls this; ordinary readers do not
    /// walk or hash the manifest, so a manifest over its cap never blocks
    /// them.
    pub fn arm_direction(&mut self) -> Result<(), GitPinError> {
        self.arm_direction_in(&GitEnvironment::capture())
    }

    fn arm_direction_in(&mut self, git: &GitEnvironment) -> Result<(), GitPinError> {
        let observed = ObservedEnv::judge(&git.inherited)?;
        self.arm_direction_observed(git, &observed)
    }

    fn ask_discovery_in(
        &self,
        git: &GitEnvironment,
        observed: &ObservedEnv<'_>,
    ) -> Result<DiscoveryAnswers, GitPinError> {
        ask_discovery(
            &self.cwd,
            self.worktree.as_deref(),
            self.trust,
            git,
            observed,
        )
    }

    fn arm_direction_observed(
        &mut self,
        git: &GitEnvironment,
        observed: &ObservedEnv<'_>,
    ) -> Result<(), GitPinError> {
        let Some((git_dir, common_dir)) = &self.dirs else {
            return Ok(());
        };
        let discovery = match &self.discovery {
            Some(answers) => answers.clone(),
            None => self.ask_discovery_in(git, observed)?,
        };
        self.direction = Some(DirectionManifest::observe_for_pin(
            git_dir,
            common_dir,
            self.worktree.as_deref(),
            self.trust,
            git,
            observed,
            &discovery,
        )?);
        Ok(())
    }

    /// A copy of this pin invoked from `cwd`, keeping the pinned
    /// directories and the arm-time `.git` entry identity.
    pub fn with_cwd(&self, cwd: &Path) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            ..self.clone()
        }
    }

    /// A copy of this pin invoking `program` for Git, for a caller that
    /// holds the engine's supplied program apart from the pin.
    pub fn with_program(&self, program: OsString) -> Self {
        Self {
            program,
            ..self.clone()
        }
    }

    /// The Git program these pins invoke.
    pub fn program(&self) -> &OsStr {
        &self.program
    }

    /// Revalidate that the checkout's physical `.git` entry is still the
    /// directory, gitfile or symlink observed when this pin was resolved:
    /// the same device and inode, and for a gitfile the same bytes. An entry
    /// a seat renamed, replaced or re-pointed refuses with a typed reason
    /// before any engine read of the worktree (commission 1088b15 item 1).
    pub fn verify_entry(&self) -> Result<(), GitPinError> {
        if let Some(entry) = &self.entry {
            if let Some(path) = entry.changed_path()? {
                return Err(GitPinError::EntryChanged { path });
            }
        }
        if let Some(path) = self.nearer_git()? {
            return Err(GitPinError::NearerGit { path });
        }
        if let Some(direction) = &self.direction {
            direction.verify()?;
        }
        Ok(())
    }

    /// A `.git` entry that appeared between the operated directory and the
    /// pinned toplevel after arming, which would capture later discovery.
    fn nearer_git(&self) -> Result<Option<PathBuf>, GitPinError> {
        let Some(toplevel) = &self.worktree else {
            return Ok(None);
        };
        let top = canonical_target(toplevel);
        let cwd = canonical_target(&self.cwd);
        let Ok(relative) = cwd.strip_prefix(&top) else {
            return Ok(None);
        };
        let mut at = top;
        for component in relative.components() {
            at.push(component);
            if super::has_local_git(&at) {
                return Ok(Some(at.join(".git")));
            }
        }
        Ok(None)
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

    #[cfg(test)]
    pub(super) fn direction_manifest(&self) -> Option<&DirectionManifest> {
        self.direction.as_ref()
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
        .ok()?;
    absolute.parent().map(Path::to_path_buf)
}

/// Fence an unresolved invocation so Git cannot discover upward past its
/// boundary if the layout changes after resolution. `GIT_CEILING_DIRECTORIES`
/// splits on ':', so a path containing one cannot be spelled losslessly; no
/// truncated ceiling is set there.
pub(super) fn pin_unresolved_ceiling(cmd: &mut Command, ceiling: &Path) {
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

/// Git from 2.56 opens the object store's alternates in every `rev-parse`,
/// so one that is no regular file is refused before Git can wait on it. A
/// file further along the chain it names is left to the question's deadline.
fn refuse_irregular_alternates(common_dir: &Path) -> Result<(), GitPinError> {
    refuse_irregular(&common_dir.join("objects/info/alternates"))
}

/// [`refuse_irregular_alternates`] at the checkout `workdir` lies in. An
/// entry that cannot be classified is Git's to answer for.
pub(super) fn refuse_irregular_alternates_at(workdir: &Path) -> Result<(), GitPinError> {
    let workdir = canonical_target(workdir);
    let toplevel = workdir.ancestors().find(|dir| super::has_local_git(dir));
    match toplevel.map(|toplevel| classify_git_dirs(toplevel, true)) {
        Some(Ok((_, common_dir))) => refuse_irregular_alternates(&common_dir),
        Some(Err(_)) | None => Ok(()),
    }
}

fn discovery_answer(
    mut cmd: Command,
    repo: &Path,
    trust: GitPinTrust,
    args: &[&str],
) -> Result<Option<Vec<u8>>, GitPinError> {
    super::apply_trust(&mut cmd, repo, trust);
    super::git_answer(repo, cmd.args(args))
}

fn resolve_bare(repo: &Path, trust: GitPinTrust) -> Result<Option<GitPins>, GitPinError> {
    resolve_bare_with(repo, trust, OsStr::new("git"))
}

fn resolve_bare_with(
    repo: &Path,
    trust: GitPinTrust,
    program: &OsStr,
) -> Result<Option<GitPins>, GitPinError> {
    refuse_irregular_alternates(repo)?;
    let discover =
        |args: &[&str]| discovery_answer(super::scrubbed_git_command(program), repo, trust, args);
    let probe = ["-c", "safe.bareRepository=all"];
    let mut git_args = probe.to_vec();
    git_args.extend(["rev-parse", "--path-format=absolute", "--git-dir"]);
    let Some(out) = discover(&git_args)? else {
        return Ok(None);
    };
    let Some(reported) = super::parse_git_directory(&out) else {
        return Ok(None);
    };
    let canonical_repo = canonical_target(repo);
    if canonical_target(&reported) != canonical_repo {
        return Ok(None);
    }
    let mut bare_args = probe.to_vec();
    bare_args.extend(["rev-parse", "--is-bare-repository"]);
    let Some(bare) = discover(&bare_args)? else {
        return Ok(None);
    };
    if bare.trim_ascii() != b"true" {
        return Ok(None);
    }
    refuse_commondir_entry(&canonical_repo)?;
    Ok(Some(GitPins {
        program: program.to_os_string(),
        cwd: repo.to_path_buf(),
        worktree: None,
        dirs: Some((canonical_repo.clone(), canonical_repo)),
        ceiling: None,
        entry: None,
        direction: None,
        trust,
        discovery: None,
    }))
}

fn ask_discovery(
    repo: &Path,
    worktree: Option<&Path>,
    trust: GitPinTrust,
    git: &GitEnvironment,
    observed: &ObservedEnv<'_>,
) -> Result<DiscoveryAnswers, GitPinError> {
    let entry = worktree.unwrap_or(repo);
    let routes = Routes {
        git,
        observed,
        entry,
        trust,
    };
    Ok(DiscoveryAnswers {
        git_dir: routes.directory(RouteQuestion::GitDir)?,
        common_dir: routes.directory(RouteQuestion::CommonDir)?,
        toplevel: Some(routes.directory(RouteQuestion::Toplevel)?),
    })
}

fn expected_checkout(
    repo: &Path,
    refuse_bare: bool,
) -> Result<Option<ExpectedCheckout>, GitPinError> {
    let toplevel = if refuse_bare {
        match discover_checkout(repo)? {
            CheckoutDiscovery::Found { toplevel } => toplevel,
            CheckoutDiscovery::NoRepository => return Ok(None),
        }
    } else {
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
        toplevel
    };
    // A regular gitfile that cannot be classified must refuse. Git
    // follows the path before an embedded NUL even when Rust rejects it.
    let (git_dir, common_dir) = classify_git_dirs(&toplevel, true)?;
    let entry = GitEntryIdentity::observe(&toplevel.join(".git"), &git_dir, &common_dir)?;
    Ok(Some(ExpectedCheckout {
        toplevel,
        git_dir,
        common_dir,
        entry,
    }))
}

/// The canonical `(git_dir, common_dir)` named by the physical `.git` entry
/// at `toplevel`, without asking Git: the one `.git` directory/gitfile
/// classifier shared by [`GitPins::resolve`] and the read-only guard's
/// expected-directory check. Refuses an entry it cannot classify (dangling
/// symlink, FIFO, socket, other non-regular file) and a primary git directory
/// that carries a `commondir` file.
pub fn expected_git_dirs(toplevel: &Path) -> Result<(PathBuf, PathBuf), GitPinError> {
    classify_git_dirs(toplevel, false)
}

/// Open the physical `.git` entry once with `O_NONBLOCK` (and
/// `O_NOFOLLOW` unless `follow` is asked): a FIFO never blocks the open
/// and a gitfile or symlink is classified through the same descriptor that
/// is read (commission 1088b15 item 4).
fn open_git_entry(
    entry: &Path,
    follow: bool,
) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    let mut flags = libc::O_NONBLOCK | libc::O_CLOEXEC;
    if !follow {
        flags |= libc::O_NOFOLLOW;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(entry)?;
    let meta = file.metadata()?;
    Ok((file, meta))
}

fn open_git_entry_following(entry: &Path) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    match open_git_entry(entry, false) {
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => open_git_entry(entry, true),
        other => other,
    }
}

fn classify_git_dirs(
    toplevel: &Path,
    follow_symlinks: bool,
) -> Result<(PathBuf, PathBuf), GitPinError> {
    let entry = toplevel.join(".git");
    // `has_local_git` already bounded discovery at this entry. An entry it
    // bounds that Git would skip and discover past (FIFO, socket, dangling
    // symlink, any other non-regular file) must refuse here: falling through
    // to an unpinned command would let Git discover upward into an enclosing
    // repository (commission 1088b14 finding 2).
    let opened = if follow_symlinks {
        open_git_entry_following(&entry)
    } else {
        open_git_entry(&entry, false)
    };
    let refuse = |cause| GitPinError::entry(&entry, cause);
    let (file, meta) = opened.map_err(|error| {
        refuse(EntryCause::Classify {
            kind: error.kind(),
            errno: error.raw_os_error(),
            detail: error.to_string(),
        })
    })?;
    if meta.is_dir() {
        let dir = canonical_dir(&entry)?;
        refuse_commondir_entry(&dir)?;
        return Ok((dir.clone(), dir));
    }
    if !meta.is_file() {
        return Err(refuse(EntryCause::WrongKind));
    }
    let bytes = read_gitfile_bytes(&entry, &mut { file })?;
    let target_dir = resolve_gitfile_target(&entry, &bytes)
        .ok_or_else(|| refuse(EntryCause::MalformedGitfile))?;
    if !target_dir.is_dir() {
        return Err(refuse(EntryCause::TargetNotDirectory));
    }
    if let Some(common) = linked_worktree_common(&target_dir, &entry)? {
        return Ok((target_dir, common));
    }
    refuse_commondir_entry(&target_dir)?;
    Ok((target_dir.clone(), target_dir))
}

fn read_gitfile_bytes(entry: &Path, reader: &mut dyn Read) -> Result<Vec<u8>, GitPinError> {
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|_| GitPinError::entry(entry, EntryCause::MalformedGitfile))?;
    Ok(bytes)
}

fn canonical_dir(path: &Path) -> Result<PathBuf, GitPinError> {
    std::fs::canonicalize(path).map_err(|error| entry_io(path, error))
}

fn same_canonical(left: &Path, right: &Path) -> bool {
    canonical_target(left) == canonical_target(right)
}

fn refuse_commondir_entry(git_dir: &Path) -> Result<(), GitPinError> {
    let commondir = git_dir.join("commondir");
    match std::fs::symlink_metadata(&commondir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&commondir)?,
        }),
        Err(error) => Err(entry_io(&commondir, error)),
    }
}

fn read_regular_single_line(path: &Path) -> Option<Vec<u8>> {
    let (resolved, kind) = destination(path).ok()??;
    if !kind.is_file() {
        return None;
    }
    let line = read_small_line(&resolved).ok()??;
    (!line.contains(&b'\n') && !line.contains(&b'\r')).then_some(line)
}

/// The common directory of a directory laid out as Git's linked-worktree
/// administrative git dir (`<common>/worktrees/<name>`), or `None`.
fn linked_common_dir(git_dir: &Path) -> Option<PathBuf> {
    linked_common_dir_with(git_dir, directory_identity)
}

/// [`linked_common_dir`] over how a directory's identity is read, so a test
/// can stand for the mount that shows one directory at two paths.
pub(super) fn linked_common_dir_with(
    git_dir: &Path,
    identity: impl Fn(&Path) -> Option<(u64, u64)>,
) -> Option<PathBuf> {
    let path = git_dir.join("commondir");
    let commondir_bytes = read_regular_single_line(&path)?;
    let resolved = NextStepFile::Commondir.target(&path, &commondir_bytes);
    let common = std::fs::canonicalize(&resolved).ok()?;
    let name = git_dir.file_name()?;
    let admin = common.join("worktrees").join(name);
    // A box with a private common store (decision 0138) shows the store's own
    // `worktrees/<name>` over the worktree's administrative directory, so the
    // two canonical paths name one directory. Only a mount does that: a
    // symlink on the way is no canonical path, and Git's files cannot say it.
    let mounted = || {
        std::fs::canonicalize(&admin).is_ok_and(|canonical| canonical == admin)
            && identity(git_dir).is_some_and(|this| identity(&admin) == Some(this))
    };
    (git_dir == admin || mounted()).then_some(common)
}

/// A directory's device and inode, read without following a symlink.
fn directory_identity(dir: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    meta.is_dir().then(|| (meta.dev(), meta.ino()))
}

/// The canonical git directory a `.git` gitfile's bytes name, or `None` when
/// they cannot be parsed or resolve to no directory. This is the one parse
/// and canonicalization shared by [`classify_git_dirs`] and
/// [`gitfile_target_dir`].
fn resolve_gitfile_target(entry: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let target = gitfile_target(entry, bytes)?;
    std::fs::canonicalize(target).ok()
}

/// The canonical git directory a `.git` gitfile points at, or `None` when it
/// cannot be read, parsed, or resolves to no directory.
fn gitfile_target_dir(git_entry: &Path) -> Option<PathBuf> {
    let (mut file, meta) = open_git_entry_following(git_entry).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    resolve_gitfile_target(git_entry, &bytes)
}

fn read_entry_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let (mut file, _) = open_git_entry(path, false)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn observe_link_bytes(path: &Path) -> Result<Vec<u8>, GitPinError> {
    let target =
        std::fs::read_link(path).map_err(|e| entry_io_context(path, "cannot read link", e))?;
    Ok(target.as_os_str().as_encoded_bytes().to_vec())
}

/// The physical `.git` entry's identity, observed once without following
/// symlinks so [`GitPins::verify_entry`] can compare it at close, together
/// with the git and common directories it names.
impl GitEntryIdentity {
    fn observe(path: &Path, git_dir: &Path, common_dir: &Path) -> Result<Self, GitPinError> {
        let meta = std::fs::symlink_metadata(path)
            .map_err(|e| entry_io_context(path, "cannot inspect", e))?;
        let bytes = if meta.file_type().is_file() {
            Some(read_entry_bytes(path).map_err(|e| entry_io_context(path, "cannot read", e))?)
        } else {
            None
        };
        let link = if meta.file_type().is_symlink() {
            Some(observe_link_bytes(path)?)
        } else {
            None
        };
        let mut target_dirs = Vec::new();
        for dir in [git_dir, common_dir] {
            if target_dirs.iter().any(|(seen, _, _)| seen == dir) {
                continue;
            }
            let meta = std::fs::symlink_metadata(dir)
                .map_err(|e| entry_io_context(dir, "cannot inspect git directory", e))?;
            if !meta.is_dir() {
                return Err(GitPinError::entry(dir, EntryCause::PinNotDirectory));
            }
            target_dirs.push((dir.to_path_buf(), meta.dev(), meta.ino()));
        }
        Ok(Self {
            path: path.to_path_buf(),
            device: meta.dev(),
            inode: meta.ino(),
            bytes,
            link,
            target_dirs,
        })
    }

    /// The first path whose entry identity changed, or `None` while every
    /// recorded identity still matches.
    fn changed_path(&self) -> Result<Option<PathBuf>, GitPinError> {
        let Some(meta) = self.entry_metadata()? else {
            return Ok(Some(self.path.clone()));
        };
        if meta.dev() != self.device || meta.ino() != self.inode {
            return Ok(Some(self.path.clone()));
        }
        if let Some(changed) = self.changed_content()? {
            return Ok(Some(changed));
        }
        self.changed_target_dirs()
    }

    fn entry_metadata(&self) -> Result<Option<std::fs::Metadata>, GitPinError> {
        present(&self.path, std::fs::symlink_metadata(&self.path))
    }

    fn changed_content(&self) -> Result<Option<PathBuf>, GitPinError> {
        if let Some(bytes) = &self.bytes {
            let Some(now) = present(&self.path, read_entry_bytes(&self.path))? else {
                return Ok(Some(self.path.clone()));
            };
            return Ok((&now != bytes).then(|| self.path.clone()));
        }
        let Some(link) = &self.link else {
            return Ok(None);
        };
        let Some(target) = present(&self.path, std::fs::read_link(&self.path))? else {
            return Ok(Some(self.path.clone()));
        };
        Ok((target.as_os_str().as_encoded_bytes() != link.as_slice()).then(|| self.path.clone()))
    }

    fn changed_target_dirs(&self) -> Result<Option<PathBuf>, GitPinError> {
        for (dir, device, inode) in &self.target_dirs {
            let Some(meta) = present(dir, std::fs::symlink_metadata(dir))? else {
                return Ok(Some(dir.clone()));
            };
            if !meta.is_dir() || meta.dev() != *device || meta.ino() != *inode {
                return Ok(Some(dir.clone()));
            }
        }
        Ok(None)
    }
}

/// `Ok(None)` when the entry is absent, keeping the path the I/O error names.
fn present<T>(path: &Path, result: std::io::Result<T>) -> Result<Option<T>, GitPinError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(entry_io(path, error)),
    }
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
    let target = NextStepFile::AdminGitdir.target(&git_dir.join("gitdir"), &gitdir_bytes);
    let Ok(entry_canonical) = std::fs::canonicalize(entry) else {
        return Ok(None);
    };
    if canonical_target(&target) != entry_canonical {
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
        Err(error) => return Err(entry_io(git_entry, error)),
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
    let target = NextStepFile::AdminGitdir.target(&git_dir.join("gitdir"), &gitdir_bytes);
    Ok(target.file_name() == Some(std::ffi::OsStr::new(".git")))
}

#[cfg(test)]
#[path = "tests/pins_slice_b.rs"]
mod tests_pins_slice_b;
