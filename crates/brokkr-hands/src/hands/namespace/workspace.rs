//! The workspace box's own mounts and environment, in order (decision 0043;
//! U8a, U8a2c, U8h, U8k): the namespace, its toolchain and its identity are
//! [`Namespace`]'s; the private home and tmp, the worktree, the bundle, the
//! Git directories, the declared binds and the artifact root are ordered
//! here. Each sealed source is mounted from the handle opened at the box's
//! last observation, and the box carries those handles, and no other, into
//! bubblewrap ([`Boxed::launch`]).

use std::ffi::OsString;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::super::cpu::{CpuBudget, CpuBudgetError};
use super::super::environment::box_environment;
use super::super::private_common::{
    same_path, worktree_name, ScopeRefusal, ALTERNATES_FILE, COMMONDIR_FILE, CONFIG_FILE,
    HEAD_FILE, MASK_FILE,
};
use super::super::sealed::SealedExt;
use super::super::{evidence, sealed, session, HandsSpec, OverlayWrites, Sealed, SANDBOX_BUNDLE};
use super::{namespace_join, namespace_path, Mount, Namespace, Profile, SANDBOX_HOME};
use crate::hands_data::{Git, PrivateCommon};

mod git_binds;
use git_binds::{git_direction_mounts, self_bind_parent_chain_parts, BindScope};

/// What one workspace box is built from. `artifacts` is the engine's
/// run-local artifact root, which the box never writes (U8a). `scratch`,
/// the call's scratch held by its descriptor, holds this call's generated
/// identity files and private home and tmp, each made relative to that
/// descriptor and never reached by a name through the session above it
/// (#1091 ar7, B1; ar10, P3); `writes` says where the upper layers
/// of overlay binds live: a session's are the seat's to remove when it
/// ends. `sealed` is the reach the box is built from (U8a2c), its `~/` the
/// sealed HOME; `identity` who the seat commits as; `bundle_root` the
/// bundle an exec box binds read-only. `masks` says where the run state's
/// seat scratch roots are taken from: a production box's from where its
/// session was placed (#1091 ar10, M1), never from the artifact root.
pub(in crate::hands) struct Workspace<'a> {
    pub(in crate::hands) spec: &'a HandsSpec,
    pub(in crate::hands) workdir: &'a Path,
    pub(in crate::hands) artifacts: &'a Path,
    pub(in crate::hands) sealed: &'a Sealed,
    pub(in crate::hands) scratch: &'a session::Anchor,
    pub(in crate::hands) writes: OverlayWrites<'a>,
    pub(in crate::hands) identity: &'a [(String, String)],
    pub(in crate::hands) bundle_root: Option<&'a Path>,
    pub(in crate::hands) masks: sealed::Masks<'a>,
}

/// The call's own: its private home and tmp, each by its name below the
/// call's scratch, its host path and the descriptor the walk returned for
/// it (#1091 ar3), and the identity's files by their paths and the handles
/// they were written through (#1091 ar7).
struct Private {
    dirs: [(&'static str, PathBuf, OwnedFd); 2],
    files: Vec<(PathBuf, OwnedFd)>,
}

/// A test's step handed a path.
#[cfg(test)]
type Step = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    /// A test's step at the box's last look, before its private home and
    /// tmp are admitted the last time, handed the call's scratch: the
    /// window where a mode changed in place would reach bubblewrap
    /// (#1091 ar7, B3).
    pub(in crate::hands) static FINISHING: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
    /// A test's step once the box holds its call's scratch and before it
    /// makes anything in it, handed the scratch: the window where a make by
    /// a name through the session would reach whatever stands at the
    /// scratch's name by then (#1091 ar10, P3).
    pub(in crate::hands) static SCRATCHED: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
}

/// A workspace box ready to enter: its argv, and the handle of each source
/// the argv mounts by descriptor, by its host path, held until bubblewrap
/// takes them (U8k).
#[derive(Debug)]
pub(in crate::hands) struct Boxed {
    argv: Vec<String>,
    held: Vec<(PathBuf, OwnedFd)>,
    budget: CpuBudget,
    /// Every destination the one check admitted after the private `/tmp`.
    #[cfg(test)]
    checked: Vec<PathBuf>,
}

impl Workspace<'_> {
    /// The box that runs `command`: the namespace, the binds, the
    /// environment, then `--` and the command.
    #[cfg(test)]
    pub(in crate::hands) fn boxed(&self, command: &[String]) -> std::io::Result<Boxed> {
        self.boxed_with(command, CpuBudget::detect)
    }

    #[cfg(test)]
    pub(in crate::hands) fn boxed_with(
        &self,
        command: &[String],
        detect_budget: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    ) -> std::io::Result<Boxed> {
        refuse_git_at_build(self.sealed)?;
        self.boxed_preflighted_with(command, detect_budget)
    }

    /// [`Workspace::boxed_with`] after [`refuse_git_at_build`] has already
    /// checked the sealed reach, so a call can compute its Git identity only
    /// after the decision-0164 listings answered.
    pub(in crate::hands) fn boxed_preflighted(&self, command: &[String]) -> std::io::Result<Boxed> {
        self.boxed_preflighted_with(command, CpuBudget::detect)
    }

    fn boxed_preflighted_with(
        &self,
        command: &[String],
        detect_budget: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    ) -> std::io::Result<Boxed> {
        let Workspace {
            spec,
            sealed,
            bundle_root,
            ..
        } = *self;
        let ((workdir, home), mut namespace, mut protected, private) = self.opened()?;
        let worktree = sealed.worktree_path();
        namespace.mount(Mount::Bind, worktree, &namespace_path(&workdir));
        if let Some(bundle_root) = bundle_root {
            let target = namespace_path(Path::new(SANDBOX_BUNDLE));
            namespace.mount(Mount::RoBind, bundle_root, &target);
        }
        let git_retained = git_checked(&mut namespace, &mut protected, sealed, &workdir)?;
        // U8a, U8h: each directory between the worktree and an artifact root
        // or a secrets store it holds is a mount of its own, so no write in the
        // box renames it, both chains pinned together, outermost first; the
        // binds follow, and the store is hidden after every writable mount.
        let seen = (workdir.as_path(), bundle_root);
        let writes = self.writes;
        // #1091 ar8, P1: the run state's seat scratch roots, masked wherever
        // a writable mount shows them, as the session's placement names
        // them (#1091 ar10, M1).
        let masked = self.masks.masked(self.artifacts)?;
        let held = (&mut protected, &masked);
        let reach = (sealed, home.as_path());
        let views = sealed::mount_binds(&mut namespace, held, spec, reach, seen, writes)?;
        // U8a: a root the worktree holds read-only, after every writable
        // mount; one outside every writable mount is never mounted at all.
        if let Some(root) = protected.held() {
            namespace.mount_in_place(Mount::RoBind, root);
        }
        let budget = detect_budget(spec.max_cpus).map_err(std::io::Error::other)?;
        for (key, value) in box_environment(spec, views.home(), &budget) {
            namespace.setenv(key, &value);
        }
        for (key, value) in self.identity {
            namespace.setenv(key, value);
        }
        namespace.egress(spec, sealed)?;
        self.finished(
            (namespace, git_retained),
            &protected,
            &views,
            (&workdir, private),
            command,
            budget,
        )
    }

    /// The box as it opens: its workdir as an absolute path beside the
    /// absolute HOME its reach was confirmed under (#1091 ar17, L4), its namespace
    /// with the identity and the private home and tmp mounted first, the
    /// evidence it protects observed before any other mount (U8a, U8a2c),
    /// and the private home and tmp the walk opened, each by its host path,
    /// for the box to mount from those very descriptors (#1091 ar3).
    fn opened(
        &self,
    ) -> std::io::Result<((PathBuf, PathBuf), Namespace, evidence::Protected, Private)> {
        let Workspace {
            spec,
            sealed,
            scratch,
            ..
        } = *self;
        // The workdir is bound at its own path, and that path must be
        // absolute: `--repo .` is the common spelling, and a relative
        // destination is resolved by bwrap against the box's root, so the
        // worktree lands over `/` and shadows `/runtime` before the bundle
        // mounts there — the first weekly research sweep parked on exactly
        // that, "Can't mkdir parents for /runtime/bundle". Symlinks stay as
        // the host spells them; only the relative prefix is resolved.
        let workdir = std::path::absolute(self.workdir)?;
        // The worktree is mounted after the private /tmp: a workdir at /tmp
        // or above it would cover it, so it refuses before anything is made
        // (#1091 ar3). One below /tmp is mounted on top, as before.
        sealed::workdir(&workdir).map_err(std::io::Error::other)?;
        let at = scratch.path();
        let (private_home, private_tmp) = (at.join("home"), at.join("tmp"));
        #[cfg(test)]
        if let Some(step) = SCRATCHED.with_borrow_mut(Option::take) {
            step(at);
        }
        // The anchor is the call's scratch, held: each leaf is made in the
        // descriptor the scratch was made and opened by, following no link,
        // and both before anything else is written there. Nothing is made
        // by a name through the session above it (#1091 ar7, B1; ar10, P3).
        let narrow = session::Existing::Narrow;
        let home = session::private_dir(scratch, Path::new("home"), narrow)?;
        let tmp = session::private_dir(scratch, Path::new("tmp"), narrow)?;
        let mut namespace = Namespace::open(Profile::Workspace, spec.network);
        let etc = namespace.identity(scratch, Path::new("etc"))?;
        // U8a: the engine's own facts of the evidence, observed before any
        // mount and never authored; no writable mount may alias it.
        let mut protected = evidence::Protected::observe(self.artifacts, &workdir)?;
        // U8a2c: the reach sealed for the box, observed again before any mount.
        let sealed_home = sealed.confirm(spec, &workdir)?.to_path_buf();
        for private in [&private_home, &private_tmp] {
            protected.exclude(private)?;
        }
        // The private home and tmp go in BEFORE the worktree, so a worktree
        // that itself lives under /tmp is mounted on top of the private /tmp
        // rather than hidden beneath it. Every mount after the private /tmp,
        // authored or the box's own, passes the one destination check
        // (#1091 ar4).
        namespace.mount(Mount::Bind, &private_home, SANDBOX_HOME);
        namespace.private_tmp(&private_tmp);
        let dirs = [("home", private_home, home), ("tmp", private_tmp, tmp)];
        let private = Private { dirs, files: etc };
        Ok(((workdir, sealed_home), namespace, protected, private))
    }

    /// The box made final: what was observed is observed again as the argv
    /// is, the evidence, the sealed reach and its hidden store alike (U8a
    /// L1, U8a2c, U8h); then each sealed source is opened once, at that last
    /// observation, and mounted from its handle, so bubblewrap never names it
    /// again, and what the box mounts from inside one, Git's config, the pins
    /// and the artifact root, opened beneath that handle as it was observed
    /// (U8k). The private home and tmp join those handles, so bubblewrap
    /// mounts the directories the walk opened and checked, by descriptor,
    /// whatever stands at their paths by then (#1091 ar3), and only once
    /// they pass, on those very descriptors, the one final admission the
    /// unboxed seat's pass before its spawn ([`session::unchanged`], #1091
    /// ar7, B3): owned by the engine's uid, exactly 0700, and reached from
    /// the held scratch by their names, following no link, as the same
    /// device and inode. A mode changed in place since the walk refuses
    /// here. What follows is the argv's close and `Boxed::launch`, which
    /// hands the descriptors to bubblewrap.
    fn finished(
        &self,
        (mut namespace, git_retained): (Namespace, Vec<sealed::Beneath>),
        protected: &evidence::Protected,
        views: &sealed::MountedViews,
        (workdir, private): (&Path, Private),
        command: &[String],
        budget: CpuBudget,
    ) -> std::io::Result<Boxed> {
        let Workspace { spec, sealed, .. } = *self;
        protected.confirm(views.home())?;
        views.store.confirm(sealed, spec, workdir)?;
        // An overlay's layers go to bubblewrap by name: each name is held
        // to the directory the walk made there, at this last look (#1091
        // ar7, B1).
        if let OverlayWrites::Session(anchor) = self.writes {
            for (below, held) in &namespace.layers {
                session::unchanged(anchor, below, held.as_fd())?;
            }
        }
        let mut opened = views.opened(sealed)?;
        let inner = sealed
            .retained()
            .into_iter()
            .chain(git_retained)
            .chain(views.store.beneath(sealed, workdir))
            .collect();
        opened.extend(sealed::beneath(&opened, inner)?);
        #[cfg(test)]
        if let Some(step) = FINISHING.with_borrow_mut(Option::take) {
            step(self.scratch.path());
        }
        let Private { dirs, files } = private;
        for (name, _, held) in &dirs {
            session::unchanged(self.scratch, Path::new(name), held.as_fd())?;
        }
        let private = dirs
            .into_iter()
            .map(|(_, path, fd)| (path, fd))
            .chain(files);
        opened.extend(private.map(|(path, fd)| (path, Some(fd))));
        refuse_stores_not_shown(&namespace, sealed, workdir, &opened)?;
        let held = namespace.held(opened)?;
        #[cfg(test)]
        let checked = namespace.checked();
        let argv = namespace.enter(workdir, command);
        Ok(Boxed {
            argv,
            held,
            budget,
            #[cfg(test)]
            checked,
        })
    }
}

fn real_directory_without_symlinks(path: &Path) -> bool {
    let mut at = PathBuf::new();
    for component in path.components() {
        at.push(component);
        if matches!(component, std::path::Component::CurDir) {
            continue;
        }
        if !std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_dir()) {
            return false;
        }
    }
    !path.as_os_str().is_empty()
}

fn mount_hooks_if_real(namespace: &mut Namespace, host: &Path, target: &str) {
    if host.is_absolute() && real_directory_without_symlinks(host) {
        namespace.tmpfs(target);
    }
}

/// Decision 0164's build preflight, before either store path and before the
/// drift observation that would ask plain Git, which reads a config include
/// (design DD12): a primary `commondir` without Git, and the host common
/// `config`'s own and include-aware listings at the canonical file.
pub(in crate::hands) fn refuse_git_at_build(sealed: &Sealed) -> std::io::Result<()> {
    let worktree = sealed.worktree_path();
    refuse_commondir_in_primary(&worktree.join(".git"))?;
    if let Some(git) = sealed.git() {
        refuse_unsafe_git_at_arm(git)?;
    }
    Ok(())
}

#[cfg(test)]
fn git(
    namespace: &mut Namespace,
    protected: &mut evidence::Protected,
    sealed: &Sealed,
    workdir: &Path,
) -> std::io::Result<Vec<sealed::Beneath>> {
    refuse_git_at_build(sealed)?;
    git_checked(namespace, protected, sealed, workdir)
}

impl Namespace {
    /// Egress is a last, descriptor-backed mount after all authored binds.
    /// No environment variable or recipe can supply the host path.
    fn egress(&mut self, spec: &HandsSpec, sealed: &Sealed) -> std::io::Result<()> {
        use crate::egress::{SANDBOX_EGRESS_SOCKET, SOCKET_ENV};
        use crate::secret;
        use std::os::unix::fs::FileTypeExt;

        let invalid = || std::io::Error::other("missing or inconsistent sealed egress socket");
        let (policy, mount) = match (&spec.egress, sealed.egress()) {
            (None, None) => return Ok(()),
            (Some(policy), Some(mount)) if !spec.network => (policy, mount),
            _ => return Err(invalid()),
        };
        let socket = &mount.socket;
        let names = policy.credential_names();
        if policy.validate().is_err()
            || socket.identity().is_none()
            || !socket.path().metadata()?.file_type().is_socket()
            || !names
                .into_iter()
                .eq(mount.placeholders.keys().map(String::as_str))
        {
            return Err(invalid());
        }
        self.mount(Mount::Bind, socket.path(), SANDBOX_EGRESS_SOCKET);
        self.setenv(SOCKET_ENV, SANDBOX_EGRESS_SOCKET);
        for (key, token) in &mount.placeholders {
            if secret::denylisted(key) {
                return Err(invalid());
            }
            self.setenv(key, token);
        }
        Ok(())
    }
}
/// Ruling 6: the git directory. A `git worktree`'s lives outside the
/// worktree and is bound so git works at all; either way its `.git` entry is
/// a mountpoint, its `hooks` are an empty tmpfs, its `config` is read-only,
/// and its direction paths (`info`, `commondir`, `config.worktree`,
/// `worktrees/**`, `modules/**/config`) are read-only self binds with their
/// parent chains self-bound, so a boxed command cannot rename, replace or
/// rewrite `.git` or a direction entry. That is what the box prevents. Git
/// still needs the rest of `.git` writable for its lock/rename protocol, so
/// the box does not claim nothing a boxed command writes there can matter:
/// a new or changed direction file under `.git` (for example a created
/// `commondir`, `config.worktree`, `hooks/*`, `info/*` or a nested worktree
/// administration file) is caught at close by the arm-time direction
/// manifest, which parks naming the path for the operator to delete before
/// running Git (`GitPinError::DirectionChanged`, `GitPinError::NearerGit`).
/// The per-worktree directory lies under the shared one for a linked
/// worktree, so binding the common directory covers both.
///
/// For linked Git worktrees, decision 0138 ruling 7 (closing #851) closes
/// the shared-common-directory write set via [`git_private`]: the seat gets
/// a private common directory and isolated `worktrees/<name>/` copy while
/// the shared repository's `objects/` is mounted read-only and sibling
/// worktrees, shared refs, and shared config remain unreachable. The
/// fallback path below serves primary checkouts (whose `.git` sits inside
/// the worktree) and non-linked layouts (primary subdirectories, submodules,
/// and `--separate-git-dir` checkouts).
///
/// U8a2c: both directories are the sealed reach's, never Git's answer now;
/// one inside the worktree is where the box sees the worktree. U8k: the
/// `config` is mounted from a handle opened beneath the common directory's
/// own, and one inside the worktree is held to the very directory sealed
/// ([`Sealed::retained`]), so the protection lands on the directory the
/// box retains, or the box refuses; the `hooks` tmpfs is made inside the
/// box, on that directory as the box mounts it.
fn git_checked(
    namespace: &mut Namespace,
    protected: &mut evidence::Protected,
    sealed: &Sealed,
    workdir: &Path,
) -> std::io::Result<Vec<sealed::Beneath>> {
    refuse_commondir_at_arm(sealed)?;
    let mut extra = Vec::new();
    let worktree = sealed.worktree_path();
    let git = sealed.git();
    if let Some(private) = sealed.private_common() {
        let git = git.ok_or_else(|| {
            std::io::Error::other(ScopeRefusal::MissingGitMetadata {
                workspace: worktree.to_path_buf(),
            })
        })?;
        // The `.git` self bind and an in-worktree git dir's self bind are the
        // base the private common store's mounts sit on (commission 1088b16
        // item 1).
        git_entry_mounts(namespace, sealed, workdir, &mut extra)?;
        git_private(namespace, protected, git, private)?;
        return Ok(extra);
    }
    let Some(git) = git else {
        git_entry_mounts(namespace, sealed, workdir, &mut extra)?;
        return Ok(extra);
    };
    let common = git.common().path();
    // The common directory outside the worktree is the base the `.git` entry
    // binds sit on: a later mount shadows an earlier one, so when the
    // worktree sits inside its bare repository this bind must precede the
    // gitfile self-bind, or it would cover it (commission 1088b16 review
    // common-bind-shadows-gitfile-when-nested).
    // #1091 ar12, H2: mounted read-write, it is one of the box's generated
    // writable views, scanned and masked as the worktree is.
    if let Some(outside) = sealed.common_outside() {
        protected.exclude(outside)?;
        namespace.mount_in_place(Mount::Bind, outside);
    }
    // The `.git` self bind and an in-worktree git dir's self bind must be
    // emitted BEFORE the hooks tmpfs, config, info and git_direction_mounts
    // below (commission 1088b16 item 1).
    git_entry_mounts(namespace, sealed, workdir, &mut extra)?;
    let inside = common
        .strip_prefix(worktree)
        .ok()
        .map(|rest| workdir.join(rest));
    let seen = inside.unwrap_or_else(|| common.to_path_buf());
    mount_hooks_if_real(
        namespace,
        &common.join("hooks"),
        &namespace_join(&namespace_path(&seen), Path::new("hooks")),
    );
    let config = namespace_path(&seen.join("config"));
    namespace.mount(Mount::RoBind, &common.join("config"), &config);
    git_direction_mounts(namespace, common, &seen, &mut extra)?;
    Ok(extra)
}

/// Make the checkout's physical `.git` entry a mountpoint so the seat
/// cannot rename, remove or replace it (commission 1088b15 item 1):
/// - a `.git` directory is bound read-write onto itself, so Git keeps its
///   `*.lock` + rename protocol inside it while `rename(2)`, `rmdir(2)` and
///   `unlink(2)` of the `.git` dentry itself return `EBUSY`;
/// - a `.git` gitfile (linked worktree or `--separate-git-dir`) is bound
///   read-only onto itself, so rewriting or replacing it fails (read-only
///   bind writes return `EROFS`; replacing the mountpoint returns `EBUSY`),
///   and any git directory or common directory the gitfile names that lies
///   inside the seat-writable worktree is likewise bound onto itself so it
///   cannot be renamed or replaced.
///
/// The in-box tests
/// `a_box_cannot_rename_or_rmdir_dot_git_directory` and
/// `a_box_cannot_rewrite_or_replace_dot_git_gitfile` measure `EBUSY` for
/// rename/rmdir of a mountpoint and `EROFS` for a read-only bind; this seat
/// cannot create nested namespaces to measure here, so the errnos are
/// recorded from Linux mount semantics and asserted by those tests in CI.
///
/// The targets use `workdir`, the path the box mounts the worktree at, while
/// the sources and [`sealed::Beneath`] rest paths use the canonical sealed
/// worktree: a workdir reached through a symlink is still the box's worktree
/// (commission 1088b16 item 2).
fn git_entry_mounts(
    namespace: &mut Namespace,
    sealed: &Sealed,
    workdir: &Path,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    let worktree = sealed.worktree_path();
    let dot_git = worktree.join(".git");
    let meta = match std::fs::symlink_metadata(&dot_git) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if meta.file_type().is_dir() {
        namespace.mount(
            Mount::Bind,
            &dot_git,
            &namespace_path(&workdir.join(".git")),
        );
        return Ok(());
    }
    if !meta.file_type().is_file() {
        return Ok(());
    }
    namespace.mount(
        Mount::RoBind,
        &dot_git,
        &namespace_path(&workdir.join(".git")),
    );
    extra.push(sealed::Beneath {
        host: dot_git.clone(),
        within: worktree.to_path_buf(),
        rest: PathBuf::from(".git"),
        expected: sealed::Expected::File,
    });
    let Some(git) = sealed.git() else {
        return Ok(());
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut bound_parents = std::collections::BTreeSet::new();
    for dir in [git.dir().path(), git.common().path()] {
        let Ok(rest) = dir.strip_prefix(worktree) else {
            continue;
        };
        if !seen.insert(dir.to_path_buf())
            || !std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir())
        {
            continue;
        }
        // Self-bind each parent directory inside the worktree, shallowest
        // first and before the git directory bind, so renaming a parent of
        // an in-worktree git dir returns EBUSY in the box.
        let scope = BindScope {
            host: worktree.to_path_buf(),
            shown: workdir.to_path_buf(),
            within: worktree.to_path_buf(),
            rest_base: PathBuf::new(),
        };
        self_bind_parent_chain_parts(namespace, &scope, rest, &mut bound_parents, extra);
        namespace.mount(Mount::Bind, dir, &namespace_path(&workdir.join(rest)));
        extra.push(sealed::Beneath {
            host: dir.to_path_buf(),
            within: worktree.to_path_buf(),
            rest: rest.to_path_buf(),
            expected: sealed::Expected::Dir,
        });
    }
    Ok(())
}

/// Why the workspace box refused to arm against a Git repository's metadata
/// (decision 0164 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(in crate::hands) enum GitArmRefusal {
    #[error("git config could not read '{}': {listing}: {cause}", .path.display())]
    ConfigUnanswered {
        path: PathBuf,
        listing: super::super::git::Listing,
        cause: super::super::git::Unanswered,
    },
    #[error(
        "workspace box refused because primary Git directory carries a commondir file at '{}'",
        path.display()
    )]
    PrimaryCommonDir { path: PathBuf },
    #[error(
        "workspace box refused because extensions.worktreeConfig is enabled in '{}'",
        path.display()
    )]
    WorktreeConfigEnabled { path: PathBuf },
    #[error(
        "workspace box refused because the operated repository's store link '{}' is not shown in the box",
        path.display()
    )]
    StoreNotShown { path: PathBuf },
    #[error(
        "workspace box refused because the alternate object directory '{}' is not shown in the box",
        path.display()
    )]
    AlternateNotShown { path: PathBuf },
    #[error(transparent)]
    NestedGitPin(#[from] super::super::git::GitPinError),
}

fn path_exists(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn refuse_commondir_in_primary(dir: &Path) -> std::io::Result<()> {
    super::super::git::refuse_primary_commondir(dir).map_err(|err| match err {
        super::super::git::GitPinError::PrimaryCommonDir { path } => {
            std::io::Error::other(GitArmRefusal::PrimaryCommonDir {
                path: path.into_path(),
            })
        }
        other => std::io::Error::other(other),
    })
}

/// The primary `commondir` refusal rechecked when the box arms, after the
/// sealed reach is confirmed and before any mount is built (decision 0164
/// ruling 4; design DD12). A `commondir` redirected between the build
/// preflight and that confirmation refuses here, naming the canonical file.
/// No Git question is asked, so the build's two configuration listings are
/// unchanged.
fn refuse_commondir_at_arm(sealed: &Sealed) -> std::io::Result<()> {
    let worktree = sealed.worktree_path();
    refuse_commondir_in_primary(&worktree.join(".git"))?;
    if let Some(git) = sealed.git() {
        refuse_commondir_in_primary(git.dir().path())?;
        refuse_commondir_in_primary(git.common().path())?;
    }
    Ok(())
}

fn refuse_unsafe_git_at_arm(git: &Git) -> std::io::Result<()> {
    let git_dir = git.dir().path();
    let common = git.common().path();
    refuse_commondir_in_primary(git_dir)?;
    refuse_commondir_in_primary(common)?;
    let config = common.join("config");
    if super::super::git::config_file_enables_worktree_config(&config)? {
        let path = std::fs::canonicalize(&config).unwrap_or(config);
        return Err(std::io::Error::other(
            GitArmRefusal::WorktreeConfigEnabled { path },
        ));
    }
    Ok(())
}

fn present_in(opened: &[(PathBuf, Option<OwnedFd>)], host: &Path) -> bool {
    match opened.iter().find(|(path, _)| path == host) {
        Some((_, fd)) => fd.is_some(),
        None => true,
    }
}

fn box_path_of(sealed: &Sealed, workdir: &Path, host: &Path) -> PathBuf {
    let worktree = sealed.worktree_path();
    match host.strip_prefix(worktree) {
        Ok(rest) => workdir.join(rest),
        Err(_) => host.to_path_buf(),
    }
}

fn canonical_link_path(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => std::fs::canonicalize(parent)
            .map(|parent| parent.join(name))
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    }
}

fn refuse_stores_not_shown(
    namespace: &Namespace,
    sealed: &Sealed,
    workdir: &Path,
    opened: &[(PathBuf, Option<OwnedFd>)],
) -> std::io::Result<()> {
    let Some(git) = sealed.git() else {
        return Ok(());
    };
    let mut dirs: Vec<&Path> = vec![git.dir().path()];
    if !same_path(git.dir().path(), git.common().path()) {
        dirs.push(git.common().path());
    }
    refuse_store_links(&dirs, namespace, sealed, workdir, opened)?;
    let mut roots: Vec<PathBuf> = dirs.iter().map(|dir| dir.join("objects")).collect();
    if let Some(private) = sealed.private_common() {
        roots.push(private.store().path().join("objects"));
    }
    refuse_alternates_not_shown(roots, namespace, sealed, workdir, opened)
}

fn refuse_store_links(
    dirs: &[&Path],
    namespace: &Namespace,
    sealed: &Sealed,
    workdir: &Path,
    opened: &[(PathBuf, Option<OwnedFd>)],
) -> std::io::Result<()> {
    let present = |host: &Path| present_in(opened, host);
    for dir in dirs {
        for name in ["objects", "refs"] {
            let link = dir.join(name);
            let meta = match std::fs::symlink_metadata(&link) {
                Ok(meta) => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if !meta.file_type().is_symlink() {
                continue;
            }
            let Ok(target) = std::fs::canonicalize(&link) else {
                continue;
            };
            if !std::fs::metadata(&target).is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            let box_path = box_path_of(sealed, workdir, &target);
            let shown = namespace
                .shows(&box_path, present)
                .is_some_and(|mapped| same_path(&mapped, &target));
            if !shown {
                return Err(std::io::Error::other(GitArmRefusal::StoreNotShown {
                    path: canonical_link_path(&link),
                }));
            }
        }
    }
    Ok(())
}

fn refuse_alternates_not_shown(
    mut stack: Vec<PathBuf>,
    namespace: &Namespace,
    sealed: &Sealed,
    workdir: &Path,
    opened: &[(PathBuf, Option<OwnedFd>)],
) -> std::io::Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    let present = |host: &Path| present_in(opened, host);
    while let Some(objects) = stack.pop() {
        let key = std::fs::canonicalize(&objects).unwrap_or_else(|_| objects.clone());
        if !seen.insert(key) {
            continue;
        }
        let file = objects.join("info/alternates");
        let bytes = match super::super::git::route::read_regular_bounded(&file) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(error) => return Err(std::io::Error::other(error)),
        };
        for line in bytes.split(|&byte| byte == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let Ok(raw) = super::super::git::answers_unquote(line) else {
                continue;
            };
            if raw.is_empty() {
                continue;
            }
            let spelling = super::super::git::route::NextStepFile::Alternates.target(&file, &raw);
            let Ok(canonical) = std::fs::canonicalize(&spelling) else {
                continue;
            };
            if !canonical.is_dir() {
                continue;
            }
            let box_path = box_path_of(sealed, workdir, &canonical);
            let shown = namespace
                .shows(&box_path, present)
                .is_some_and(|mapped| same_path(&mapped, &canonical));
            if !shown {
                return Err(std::io::Error::other(GitArmRefusal::AlternateNotShown {
                    path: canonical,
                }));
            }
            stack.push(spelling);
        }
    }
    Ok(())
}

/// Decision 0138 ruling 7: bind a linked worktree's Git metadata through a
/// private common directory. The shared repository's `objects/` is mounted
/// read-only; refs, HEAD, config, packed-refs, and `worktrees/<name>/` live
/// inside the private store so a seat cannot see, prune, lock, or mutate any
/// sibling worktree or shared object.
fn git_private(
    namespace: &mut Namespace,
    protected: &mut evidence::Protected,
    git: &Git,
    private: &PrivateCommon,
) -> std::io::Result<()> {
    let common = git.common().path();
    let git_dir = git.dir().path();
    let administrative = common.join("worktrees");
    let name = git_dir
        .parent()
        .filter(|parent| same_path(parent, &administrative))
        .and_then(|_| worktree_name(git_dir))
        .ok_or_else(|| {
            std::io::Error::other(ScopeRefusal::NotAdministrative {
                git_dir: git_dir.to_path_buf(),
                administrative,
            })
        })?;
    let store = private.store().path();
    let trusted = private.trusted().path();
    protected.exclude(store)?;
    // Shared object store is read-only; nothing else in `common` is mounted.
    namespace.mount_in_place(Mount::RoBind, &common.join("objects"));
    // The `config` and `HEAD` mounted below are the staged copies, never the
    // live files: git replaces those while the box runs.
    // Private common directory for the seat's new objects, refs, and reflogs.
    namespace.mount_in_place(Mount::Bind, store);
    namespace.mount(
        Mount::RoBind,
        &trusted.join(CONFIG_FILE),
        &namespace_path(&store.join("config")),
    );
    namespace.mount(
        Mount::RoBind,
        &trusted.join(MASK_FILE),
        &namespace_path(&store.join("config.worktree")),
    );
    namespace.mount(
        Mount::RoBind,
        &trusted.join(HEAD_FILE),
        &namespace_path(&store.join("HEAD")),
    );
    namespace.mount(
        Mount::RoBind,
        &trusted.join(ALTERNATES_FILE),
        &namespace_path(&store.join("objects/info/alternates")),
    );
    mount_hooks_if_real(
        namespace,
        &common.join("hooks"),
        &namespace_join(&namespace_path(store), Path::new("hooks")),
    );
    // Private per-worktree admin directory bound over `<common>/worktrees/<name>`:
    // host `<git_dir>` is never written while the seat runs.
    let wt_store = store.join("worktrees").join(name);
    namespace.mount(Mount::Bind, &wt_store, &namespace_path(git_dir));
    namespace.mount(
        Mount::RoBind,
        &git_dir.join("HEAD"),
        &namespace_path(&git_dir.join("HEAD")),
    );
    namespace.mount(
        Mount::RoBind,
        &git_dir.join("gitdir"),
        &namespace_path(&git_dir.join("gitdir")),
    );
    namespace.mount(
        Mount::RoBind,
        &trusted.join(COMMONDIR_FILE),
        &namespace_path(&git_dir.join("commondir")),
    );
    namespace.mount(
        Mount::RoBind,
        &trusted.join(MASK_FILE),
        &namespace_path(&git_dir.join("config")),
    );
    namespace.mount(
        Mount::RoBind,
        &trusted.join(MASK_FILE),
        &namespace_path(&git_dir.join("config.worktree")),
    );
    Ok(())
}

impl Boxed {
    /// The argv alone. Its descriptors close with the box's handles, so it
    /// names every mount the box makes and can enter none of them.
    #[cfg(test)]
    pub(in crate::hands) fn into_argv(self) -> Vec<String> {
        self.argv
    }

    /// What `start` makes of `bwrap` set to enter the box, its arguments
    /// the argv's after its name: on Linux each handle the argv mounts is
    /// left open across the exec in the started process alone, every other
    /// descriptor closed by it (`entry::inheritor`), and the handles stay
    /// open until `start` returns, so no number the argv names is another
    /// file's by then. Off Linux no bubblewrap runs, and none is carried.
    pub(in crate::hands) fn launch<T>(
        &self,
        bwrap: &Path,
        start: impl FnOnce(&mut Command) -> T,
    ) -> T {
        let mut command = Command::new(bwrap);
        command.args(&self.argv[1..]);
        let fds: Vec<RawFd> = self.held.iter().map(|(_, fd)| fd.as_raw_fd()).collect();
        // SAFETY: the hook runs between fork and exec and makes system calls
        // on descriptors alone, which `self` holds open meanwhile, and on
        // the stack value its `getrlimit` and `setrlimit` share.
        #[cfg(target_os = "linux")]
        unsafe {
            command.pre_exec(super::entry::inheritor(fds))
        };
        #[cfg(not(target_os = "linux"))]
        drop(fds);
        start(&mut command)
    }

    /// Launch bubblewrap under the same [`CpuBudget`] whose concurrency hints
    /// were baked into the box environment, failing closed if CPU affinity
    /// narrowing fails.
    pub(in crate::hands) fn launch_io<T>(
        &self,
        bwrap: &Path,
        start: impl FnOnce(&mut Command) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        self.budget
            .with_affinity(|| self.launch(bwrap, start))
            .map_err(std::io::Error::other)?
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::hands) fn with_budget_for_test(mut self, budget: CpuBudget) -> Self {
        self.budget = budget;
        self
    }

    /// Each handle the argv mounts, by the host path it was opened at.
    #[cfg(test)]
    pub(in crate::hands) fn held(&self) -> &[(PathBuf, OwnedFd)] {
        &self.held
    }

    /// The argv, its descriptors numbered as the box holds them.
    #[cfg(test)]
    pub(in crate::hands) fn argv(&self) -> &[String] {
        &self.argv
    }

    /// Every destination the one check admitted after the private `/tmp`,
    /// in order (#1091 ar4).
    #[cfg(test)]
    pub(in crate::hands) fn checked(&self) -> &[PathBuf] {
        &self.checked
    }
}

#[cfg(all(test, target_os = "linux"))]
mod coverage_c_tests;
#[cfg(all(test, target_os = "linux"))]
mod direction_box_tests;
/// Linux only: on macOS `/tmp` is a link to `/private/tmp`, so a sealed
/// common directory there is mounted at its canonical path, which no
/// workspace box builds on that host anyway (`seatbelt` is unbuilt).
#[cfg(all(test, target_os = "linux"))]
mod private_common_tests;
#[cfg(all(test, target_os = "linux"))]
mod tests;
