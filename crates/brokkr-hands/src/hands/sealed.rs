//! The reach a workspace box is built from, sealed once (decision 0065
//! slice two, U8a2c; CR2, MB3): the worktree, its Git directory and Git
//! common directory as Git names them, and each bind's source, each by its
//! canonical path and by device and inode, beside the HOME a bind's `~/`
//! names. Admission seals it in a writer's reservation ([`seal`]) and the
//! engine carries it to hands as a typed fact, as it carries the artifact
//! root (U8a); a probe that admits nothing seals its own as it starts.
//!
//! Every box of that writer is built from it: each bind from its sealed
//! canonical source, at the path its authored spelling names under the
//! sealed HOME, and the Git directories from the sealed reach, Git never
//! asked again where they are. Before each box starts, and again once its
//! argv is final, the reach is observed again exactly as it was sealed
//! ([`drifted`]): a source, an ancestor of one or the worktree's Git pointer
//! that no longer resolves to its sealed identity refuses with MB3's
//! identity cause before anything spawns, so nothing a writer changes inside
//! its reach after admission changes what a later box of its own mounts. A
//! reach that seals no worktree, or not each bind the box declares, refuses
//! the same way: nothing derives it again. At that second observation each
//! source is opened once and its handle held to its sealed identity, and
//! the box mounts it from that handle ([`Sealed::opened`], U8k), so
//! bubblewrap never resolves its path again.
//!
//! The reach seals the operator's secrets store by its canonical path, each
//! symbolic link on the way the engine spells it at resolved once for the
//! run, which the engine keeps ([`store_place`]), beside that configured
//! spelling, or none where
//! nothing serves one (U8h): every box built from it refuses a spelling
//! that no longer leads there (ruling 17), pins the store's folders and
//! hides the store behind `/dev/null` wherever it mounts it ([`hidden`]). A
//! reach sealed before the store was sealed in it does not read.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::evidence::{Exclusion, Protected};
use super::git::{git_dirs_for, GitPinError};
use super::namespace::{namespace_path, Mount, Namespace};
use super::overlay::overlay_argv;
use super::private_common::{
    worktree_name, ALTERNATES_FILE, COMMONDIR_FILE, CONFIG_FILE, HEAD_FILE, MASK_FILE,
};
use super::session::Keyed;
use super::{expand_home, Bind, BindMode, GitFacts, HandsBoundary, HandsSpec, OverlayWrites};
use crate::broker::Refusal;
use crate::hands_data::{Git, PrivateCommon, Sealed, Source, Store};

/// Linux mount aliases of the protected run-state root (#1091 ar15, H2).
#[cfg(any(target_os = "linux", test))]
pub(super) mod bound;
#[cfg(target_os = "linux")]
use bound::confirm as confirm_mounts;
#[cfg(all(test, target_os = "linux"))]
pub(in crate::hands) use bound::{
    Bound, LoopBacking, Unmapped, LOOPS as LOOP_BACKINGS, TABLE as MOUNT_TABLE,
};
/// The secrets store each box hides, observed twice (U8h).
mod hidden;
pub(super) use hidden::Hidden;
#[cfg(all(test, target_os = "linux"))]
pub(super) use hidden::{placed, Held, Mounted, Unhidden, TABLE};
pub use hidden::{store_place, UNHIDDEN_STORE};
/// Each source opened at the box's last observation, to mount (U8k).
pub(super) mod opened;
pub(super) use opened::Expected;
/// The run state's seat scratch roots, masked from every workspace box.
mod masked;
pub(in crate::hands) use masked::{Masked, Masks};
#[cfg(test)]
pub(in crate::hands) use masked::{Unmasked, WALK_BOUND};
#[cfg(test)]
pub(super) use opened::OPENED;
pub(super) use opened::{beneath, Beneath};

/// The driver-input key the box's sealed reach rides under, beside the
/// artifact root and written with it (U8a2c): the final check binds the
/// box's hands to it as the engine sealed it, never derived.
pub const SEALED_REACH: &str = "sealed_reach";

/// A non-empty relative path sealed as HOME: never empty and never absolute
/// (#1091 ar18, L3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelativeHome(PathBuf);

impl RelativeHome {
    /// `path` where it is neither empty nor absolute, or `None` otherwise.
    pub(crate) fn new(path: PathBuf) -> Option<Self> {
        (!path.as_os_str().is_empty() && !path.is_absolute()).then_some(Self(path))
    }
}

/// Why a reach names no run state's root to place a session in, so no
/// server or exec box is placed from it (#1091 ar14, W3): MB3's identity
/// cause.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Rootless {
    #[error(
        "{}: the box's reach seals no run state's key, so no session of it is placed",
        Refusal::Identity
    )]
    Keyless,
    /// The reach seals no HOME at all.
    #[error(
        "{}: the box's reach seals no absolute HOME (''), so no run state's root stands under it",
        Refusal::Identity
    )]
    Homeless,
    /// The reach seals a HOME that is not absolute.
    #[error(
        "{}: the box's reach seals no absolute HOME ('{}'), so no run state's root stands \
         under it",
        Refusal::Identity,
        .0.0.display()
    )]
    Relative(RelativeHome),
}

/// Why a box is not built from its sealed reach: MB3's identity cause.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum Drifted {
    #[error(
        "{}: the box's reach was never sealed for the hands it declares",
        Refusal::Identity
    )]
    Unsealed,
    #[error(
        "{}: '{}', which the box is built from, no longer resolves as it was sealed",
        Refusal::Identity,
        .0.display()
    )]
    Moved(PathBuf),
    #[error(
        "{}: '{}', which the box is built from, cannot be opened to be mounted: {}",
        Refusal::Identity,
        .0.display(),
        .1
    )]
    Unopened(PathBuf, std::io::ErrorKind),
    #[error(
        "{}: '{}', which the box holds read-only, is not one regular file",
        Refusal::Identity,
        .0.display()
    )]
    Unheld(PathBuf),
    #[error(
        "{}: '{}', which the box holds, is not one directory",
        Refusal::Identity,
        .0.display()
    )]
    UnheldDir(PathBuf),
    /// Git gave no answer of the directories it names in the worktree, so
    /// whether they resolve as sealed is unknown.
    #[error("{}: the box's Git directories went unobserved: {}", Refusal::Identity, .0)]
    Unobserved(#[from] GitPinError),
    /// The reach seals no absolute HOME its binds' `~/` and the protected
    /// run-state root stand under (#1091 ar17, L4).
    #[error(transparent)]
    Rootless(#[from] Rootless),
}

#[cfg(test)]
thread_local! {
    /// A test's step once [`Sealed::confirm`] observed the reach as sealed:
    /// the window between that observation and the box's mounts, where a
    /// box built from what Git says now would differ from one built from
    /// the reach sealed.
    pub(super) static CONFIRMED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

impl From<Drifted> for std::io::Error {
    fn from(drifted: Drifted) -> Self {
        std::io::Error::other(drifted)
    }
}

/// The reach a box of `spec` in `workdir` is built from, observed now: the
/// worktree, the Git directories `git` names, and each bind's source, its
/// `~/` the host `home`; and `store`, the secrets store its boxes hide, as
/// `(place, spelling)`: the canonical place the engine resolved once for
/// the run and keeps ([`store_place`]), beside the absolute spelling it was
/// configured at, sealed as handed and never resolved again here (U8h).
pub fn seal(
    spec: &HandsSpec,
    home: &Path,
    workdir: &Path,
    git: &GitFacts,
    store: Option<(&Path, &Path)>,
) -> Sealed {
    let dirs = git.git_dir.as_deref().zip(git.common_dir.as_deref());
    Sealed::new(
        home.to_path_buf(),
        source(workdir),
        dirs.map(|(dir, common)| Git::new(source(dir), source(common))),
        (spec.binds.iter())
            .map(|bind| source(&expand_home(&bind.path, home)))
            .collect(),
        store.map(|(place, spelling)| Store::new(place.to_path_buf(), spelling.to_path_buf())),
    )
}

/// The first path `sealed` was built from that, observed again now as it
/// was sealed (`spec`'s binds under its HOME, the Git directories Git names
/// in `workdir`), no longer resolves as sealed: the one sealed in its
/// place, or, where only the observation names a path there, that one;
/// none where every one resolves as sealed. A reach that seals no absolute
/// HOME cannot be observed again under it, so it never rechecks clean: its
/// worktree is the one named (#1091 ar17, L4). Where Git gives no answer
/// the reach is neither: that refuses, with its cause.
pub fn drifted(
    sealed: &Sealed,
    spec: &HandsSpec,
    workdir: &Path,
) -> Result<Option<PathBuf>, GitPinError> {
    drifted_for(sealed, spec, workdir, HandsBoundary::Namespace)
}

/// Re-observe the reach with the same Git ownership policy used to seal it.
pub fn drifted_for(
    sealed: &Sealed,
    spec: &HandsSpec,
    workdir: &Path,
    boundary: HandsBoundary,
) -> Result<Option<PathBuf>, GitPinError> {
    match sealed.absolute_home() {
        Ok(home) => drifted_under(sealed, home, spec, workdir, boundary),
        Err(_) => Ok(Some(sealed.worktree().path().to_path_buf())),
    }
}

/// [`drifted_for`] for a reach whose sealed HOME is `home`.
fn drifted_under(
    sealed: &Sealed,
    home: &Path,
    spec: &HandsSpec,
    workdir: &Path,
    boundary: HandsBoundary,
) -> Result<Option<PathBuf>, GitPinError> {
    let (git_dir, common_dir) = git_dirs_for(workdir, boundary)?;
    let git = GitFacts {
        git_dir,
        common_dir,
        identity: Vec::new(),
    };
    let mut now = seal(spec, home, workdir, &git, None);
    if let Some(private) = sealed.private_common() {
        now = now.with_private_common(PrivateCommon::new(
            source(private.store().path()),
            source(private.trusted().path()),
        ));
    }
    let (was, now) = (sealed.sources(), now.sources());
    let at = (0..was.len().max(now.len())).find(|&at| was.get(at) != now.get(at));
    let moved = at.and_then(|at| was.get(at).or(now.get(at)));
    Ok(moved.map(|source| source.path().to_path_buf()))
}

/// The canonical place of the secrets store `sealed` seals, where it seals
/// one (U8h): where the engine makes the store and names it to a seat, or
/// refuses the launch where its configured spelling now leads elsewhere
/// (ruling 17).
pub fn sealed_store(sealed: &Sealed) -> Option<&Path> {
    sealed.store().map(Store::place)
}

/// The run state's root under the engine's protected per-user root
/// `sealed` names: its sealed key under its sealed HOME (#1091 ar14, W3).
pub fn keyed_reach(sealed: &Sealed) -> Result<Keyed, Rootless> {
    sealed.keyed()
}

/// Every path sealed, in order: the worktree, the Git directory and
/// Git common directory, and each bind's source.
pub(super) fn sources(sealed: &Sealed) -> Vec<&Source> {
    sealed.sources()
}

pub(super) trait SealedExt {
    fn confirm(&self, spec: &HandsSpec, workdir: &Path) -> Result<&Path, Drifted>;
    fn absolute_home(&self) -> Result<&Path, Rootless>;
    fn keyed(&self) -> Result<Keyed, Rootless>;
    fn worktree_path(&self) -> &Path;
    fn common(&self) -> Option<&Path>;
    fn common_outside(&self) -> Option<&Path>;
    fn generated(&self, workdir: &Path) -> Vec<(PathBuf, PathBuf)>;
    fn retained(&self) -> Vec<Beneath>;
    fn store_path(&self) -> Option<&Path>;
    fn beside(&self, host: &Path) -> Sealed;
    fn sources(&self) -> Vec<&Source>;
}

impl SealedExt for Sealed {
    /// Refuse a box of `spec` in `workdir` this reach does not seal, or
    /// whose reach no longer resolves as sealed ([`drifted`]), or that
    /// seals no absolute HOME ([`Drifted::Rootless`]); the HOME it is
    /// confirmed under, the one every later step of the box reads.
    fn confirm(&self, spec: &HandsSpec, workdir: &Path) -> Result<&Path, Drifted> {
        let private_ok = self.private_common().is_none_or(|private| {
            self.git().is_some()
                && private.store().identity().is_some()
                && private.trusted().identity().is_some()
        });
        let covered = self.worktree().identity().is_some()
            & (self.binds().len() == spec.binds.len())
            & private_ok;
        covered.then_some(()).ok_or(Drifted::Unsealed)?;
        let home = self.absolute_home()?;
        if let Some(moved) = drifted_under(self, home, spec, workdir, HandsBoundary::Namespace)? {
            return Err(Drifted::Moved(moved));
        }
        #[cfg(test)]
        if let Some(step) = CONFIRMED.with_borrow_mut(Option::take) {
            step();
        }
        Ok(home)
    }

    /// The sealed HOME where it is absolute, or why none is: the one
    /// refusal every reader of the HOME takes it through (#1091 ar17, L4).
    fn absolute_home(&self) -> Result<&Path, Rootless> {
        match self.home() {
            Some(home) if home.is_absolute() => Ok(home),
            other => Err(other
                .and_then(|home| RelativeHome::new(home.to_path_buf()))
                .map_or(Rootless::Homeless, Rootless::Relative)),
        }
    }

    /// The run state's root under the engine's protected per-user root
    /// this reach names: its sealed key under its sealed HOME, the HOME
    /// the broker resolved for the engine (#1091 ar14, W3). A reach with no
    /// key, or a HOME that is not absolute, refuses, typed: a server or an
    /// exec box never takes its run state from its artifact root.
    fn keyed(&self) -> Result<Keyed, Rootless> {
        let key = self.run_state().cloned().ok_or(Rootless::Keyless)?;
        self.absolute_home().map(|home| Keyed::new(home, key))
    }

    /// The worktree's canonical path.
    fn worktree_path(&self) -> &Path {
        self.worktree().path()
    }

    /// The Git common directory's canonical path, where there is one.
    fn common(&self) -> Option<&Path> {
        self.git().map(|git| git.common().path())
    }

    /// The Git common directory, where there is one outside the worktree:
    /// the box mounts it read-write at its own path. One inside the
    /// worktree is shown through the worktree's own mount.
    fn common_outside(&self) -> Option<&Path> {
        (self.common()).filter(|common| !common.starts_with(self.worktree_path()))
    }

    /// Every writable view the box generates itself, each its host source
    /// and where the box shows it (#1091 ar12, H2): the worktree, at the
    /// workdir `workdir`, and a Git common directory outside it, at its
    /// own path ([`SealedExt::common_outside`]). The one inventory the scan
    /// and the masks read beside the authored writable binds
    /// ([`mount_binds`]), so no generated writable mount is left out of
    /// either.
    fn generated(&self, workdir: &Path) -> Vec<(PathBuf, PathBuf)> {
        let worktree = (self.worktree_path().to_path_buf(), workdir.to_path_buf());
        let git_write = match self.private_common() {
            Some(private) => {
                let store = private.store().path().to_path_buf();
                Some((store.clone(), store))
            }
            None => {
                (self.common_outside()).map(|common| (common.to_path_buf(), common.to_path_buf()))
            }
        };
        std::iter::once(worktree).chain(git_write).collect()
    }

    /// What the box holds of the Git common directory it retains (decision
    /// 0043 ruling 6, U8k): its `config`, opened beneath that directory's
    /// own handle and one regular file; and, where the worktree holds the
    /// directory, the directory beneath the worktree's handle, the very one
    /// sealed, so the hooks and config the box hides there are its own.
    fn retained(&self) -> Vec<Beneath> {
        let Some(git) = self.git() else {
            return Vec::new();
        };
        if let Some(private) = self.private_common() {
            return retained_private(git, private);
        }
        let common = git.common();
        let config = Beneath {
            host: common.path().join("config"),
            within: common.path().to_path_buf(),
            rest: PathBuf::from("config"),
            expected: Expected::File,
        };
        let inside = common.path().strip_prefix(self.worktree_path()).ok();
        let inside = inside.map(|rest| Beneath {
            host: common.path().to_path_buf(),
            within: self.worktree_path().to_path_buf(),
            rest: rest.to_path_buf(),
            expected: Expected::Seen(common.identity()),
        });
        std::iter::once(config).chain(inside).collect()
    }

    /// The canonical place of the secrets store its boxes hide, where one
    /// is sealed (U8h).
    fn store_path(&self) -> Option<&Path> {
        self.store().map(Store::place)
    }

    /// This reach with `host` sealed now beside its binds: the engine's own
    /// executable an exec box binds read-only, which is no writer's reach.
    fn beside(&self, host: &Path) -> Sealed {
        self.with_extra_bind(source(host))
    }

    /// Every path sealed, in order: the worktree, the Git directory and
    /// Git common directory, and each bind's source.
    fn sources(&self) -> Vec<&Source> {
        let git = self
            .git()
            .into_iter()
            .flat_map(|git| [git.dir(), git.common()]);
        let private = self
            .private_common()
            .into_iter()
            .flat_map(|private| [private.store(), private.trusted()]);
        (std::iter::once(self.worktree()))
            .chain(git)
            .chain(private)
            .chain(self.binds())
            .collect()
    }
}

/// Every file and directory opened beneath the sealed handles when a box
/// binds a linked worktree's private Git common directory (decision 0138
/// ruling 7): every mount source opens through `openat2` following no links.
fn retained_private(git: &Git, private: &PrivateCommon) -> Vec<Beneath> {
    let common = git.common().path();
    let git_dir = git.dir().path();
    let store = private.store().path();
    let trusted = private.trusted().path();
    let entry = |within: &Path, rest: &str, expected| Beneath {
        host: within.join(rest),
        within: within.to_path_buf(),
        rest: PathBuf::from(rest),
        expected,
    };
    // `git_private` has already verified `git_dir` sits under `<common>/worktrees/<name>`
    // before `finished()` calls `retained()`, so `worktree_name` is always present
    // (proven by `git_private_refuses_missing_git_or_non_administrative_git_dir`).
    let mut items = vec![
        entry(common, "objects", Expected::Dir),
        entry(trusted, CONFIG_FILE, Expected::File),
        entry(trusted, HEAD_FILE, Expected::File),
        entry(git_dir, "HEAD", Expected::File),
        entry(git_dir, "gitdir", Expected::File),
        entry(trusted, MASK_FILE, Expected::File),
        entry(trusted, COMMONDIR_FILE, Expected::File),
        entry(trusted, ALTERNATES_FILE, Expected::File),
    ];
    items.extend(
        worktree_name(git_dir)
            .map(|name| entry(store, &format!("worktrees/{name}"), Expected::Dir)),
    );
    items
}

/// `path` as a box's sealed source: canonical where it resolves, and its
/// device and inode where it stands.
fn source(path: &Path) -> Source {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let found = std::fs::metadata(&path).ok();
    let identity = found.map(|found| (found.dev(), found.ino()));
    Source::new(path, identity)
}

/// The secrets store and writable views prepared for a workspace box.
pub(super) struct MountedViews {
    pub(super) store: hidden::Hidden,
    shown: Vec<(PathBuf, PathBuf)>,
    /// The absolute HOME the reach was confirmed under ([`Sealed::confirm`]).
    home: PathBuf,
}

impl MountedViews {
    /// Open the sealed sources once and judge the writable handles before
    /// the namespace uses them.
    pub(super) fn opened(
        &self,
        sealed: &Sealed,
    ) -> std::io::Result<Vec<(PathBuf, Option<std::os::fd::OwnedFd>)>> {
        let opened = opened::open_sources(sealed)?;
        confirm_mounts(&self.home, &self.shown, &opened)?;
        Ok(opened)
    }

    /// The absolute HOME the box's binds and environment stand under.
    pub(super) fn home(&self) -> &Path {
        &self.home
    }
}

/// Mount each of `spec`'s binds into `namespace` from the source `sealed`
/// holds for it, at the path its authored spelling names under the sealed
/// HOME: read-only, read-write or as an overlay whose upper layer lives
/// where `writes` says, every writable one excluded from the evidence
/// `protected` keeps (U8a) by that spelling, which [`Sealed::confirm`] has
/// just held to its sealed source, and each masked file the source holds
/// hidden behind `/dev/null`. A mask over a file that is not there would
/// make bwrap create it on the host to mount over, so only what exists is
/// hidden. The sealed secrets store is observed first, for a box seen at
/// `workdir` and handed `bundle`, with every mount the box makes
/// ([`Hidden::observe`]); each folder above it or above the artifact root
/// in the worktree is pinned from that one description, outermost first,
/// before any bind ([`Hidden::pin_worktree`]), and each above it in
/// a writable bind as that bind is mounted, before anything below it
/// ([`Hidden::pin`]). Last, after every writable mount, the store is hidden
/// wherever the box shows it ([`Hidden::hide`]); what was observed is
/// returned, to be observed again once the argv is final
/// ([`Hidden::confirm`]). Each bind's destination is its spelling expanded
/// under the sealed HOME, computed once ([`destination`]) and refused
/// before anything is mounted where it is not one the box may mount
/// ([`BindRefused`], #1091). A writable bind lying in a run state's seat
/// scratch root refuses, and once every writable mount and pin is made,
/// each such root a writable view shows is masked ([`Masked`], #1091 ar8,
/// P1); a writable view showing any other run state's seat scratch root
/// refuses first ([`Masked::alone`], #1091 ar11, R1). The writable views
/// are every one the box generates ([`Sealed::generated`]: the worktree
/// and an outside Git common directory, #1091 ar12, H2) and every
/// read-write bind. `home` is the absolute HOME [`Sealed::confirm`]
/// confirmed `sealed` under (#1091 ar17, L4).
pub(super) fn mount_binds(
    namespace: &mut Namespace,
    (protected, masked): (&mut Protected, &Masked),
    spec: &HandsSpec,
    (sealed, home): (&Sealed, &Path),
    seen: (&Path, Option<&Path>),
    writes: OverlayWrites<'_>,
) -> std::io::Result<MountedViews> {
    let hosts = (spec.binds.iter())
        .map(|bind| destinations(bind, home))
        .collect::<Result<Vec<_>, BindRefused>>()
        .map_err(std::io::Error::other)?;
    let root = (protected.held(), protected.ancestors());
    let store = Hidden::observe(spec, (sealed, home), seen, root)?;
    store.pin_worktree(namespace);
    let binds = spec.binds.iter().zip(sealed.binds()).zip(hosts);
    let mut shown = sealed.generated(seen.0);
    for (index, ((bind, source), (host, masks))) in binds.enumerate() {
        let from = source.path();
        if bind.mode != BindMode::Ro {
            protected.exclude(&host)?;
            (masked.outside(&bind.path, [from, &host])).map_err(std::io::Error::other)?;
        }
        if bind.mode == BindMode::Rw {
            shown.push((from.to_path_buf(), host.clone()));
        }
        let target = namespace_path(&host);
        match bind.mode {
            BindMode::Ro => namespace.mount(Mount::RoBindTry, from, &target),
            BindMode::Rw => namespace.mount(Mount::BindTry, from, &target),
            BindMode::Overlay => {
                let (argv, layers) = overlay_argv(from, &host, index, writes)?;
                namespace.overlay(from, &target, argv, layers);
            }
        }
        store.pin(namespace, index);
        let masked = bind.mask.iter().zip(&masks);
        for (_, at) in masked.filter(|(name, _)| from.join(name).exists()) {
            namespace.mount(Mount::RoBind, Path::new("/dev/null"), &namespace_path(at));
        }
    }
    shown_views(namespace, masked, home, &shown)?;
    store.hide(namespace);
    let home = home.to_path_buf();
    Ok(MountedViews { store, shown, home })
}

/// Judge and mask each writable view by its host path. Linux mount aliases
/// are checked separately from the descriptors used by the box.
fn shown_views(
    namespace: &mut Namespace,
    masked: &Masked,
    home: &Path,
    shown: &[(PathBuf, PathBuf)],
) -> std::io::Result<()> {
    let kept = unkept(home)?;
    for (source, at) in shown {
        kept.refuse(source)?;
        masked.alone(source).map_err(std::io::Error::other)?;
        masked.mask(namespace, source, at);
    }
    Ok(())
}

/// macOS has no Linux bind mounts. The identity exclusion in
/// `shown_views` applies, and the Seatbelt box remains deferred (T2).
#[cfg(not(target_os = "linux"))]
fn confirm_mounts(
    _: &Path,
    _: &[(PathBuf, PathBuf)],
    _: &[(PathBuf, Option<std::os::fd::OwnedFd>)],
) -> std::io::Result<()> {
    Ok(())
}

/// The engine's protected per-user root under `home`, where every run
/// state's hands and scratch stand, as no writable view may hold it
/// (#1091 ar14, W4): `HOME/.local/state/brokkr/run-states`, by the
/// exclusion a protected evidence root gets ([`Exclusion`], which
/// [`Protected::exclude`] judges by too). Its holders are HOME and every
/// directory above it, `.local`, `.local/state` and `.local/state/brokkr`.
pub(crate) struct Kept {
    root: PathBuf,
    exclusion: Exclusion,
}

/// The protected run-state root under the engine's sealed HOME.
pub(super) fn kept_root(home: &Path) -> PathBuf {
    let names = crate::protected::STATE
        .iter()
        .chain(&[super::session::RUN_STATES]);
    names.fold(home.to_path_buf(), |at, name| at.join(name))
}

/// The [`Kept`] root under the sealed `home`, observed, or the refusal.
pub(super) fn unkept(home: &Path) -> Result<Kept, Unkept> {
    let root = kept_root(home);
    let unobserved = |cause: super::evidence::Unprotected| Unkept::Unobserved {
        root: root.clone(),
        cause: cause.to_string(),
    };
    let exclusion = Exclusion::of(&root).map_err(unobserved)?;
    Ok(Kept { root, exclusion })
}

impl Kept {
    /// Refuse the writable view `view`, a source the box mounts read-write,
    /// where it is the root or holds it, HOME among its holders, or lies
    /// inside it ([`Unkept::Held`]). A box's own session binds, which the
    /// engine makes from held descriptors below the root, are no writable
    /// view here.
    pub(super) fn refuse(&self, view: &Path) -> Result<(), Unkept> {
        let unobserved = |cause: super::evidence::Unprotected| Unkept::Unobserved {
            root: self.root.clone(),
            cause: cause.to_string(),
        };
        match self.exclusion.holds_or_lies_in(view).map_err(unobserved)? {
            true => Err(Unkept::Held {
                view: view.to_path_buf(),
                root: self.root.clone(),
            }),
            false => Ok(()),
        }
    }
}

/// Why a box is refused before anything spawns: a writable view holds the
/// engine's protected per-user root, one of its ancestors or HOME, or lies
/// inside it, where a seat could change a run state's hands or scratch, or
/// that root cannot be observed (#1091 ar14, W4).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Unkept {
    #[error(
        "hands box: the writable view '{}' holds the engine's protected per-user root '{}', one \
         of its ancestors or HOME, or lies inside it; no box is built with it writable",
        view.display(),
        root.display()
    )]
    Held { view: PathBuf, root: PathBuf },
    #[error(
        "hands box: the engine's protected per-user root '{}' cannot be observed: {cause}; no box \
         is built",
        root.display()
    )]
    Unobserved { root: PathBuf, cause: String },
}

impl From<Unkept> for std::io::Error {
    fn from(unkept: Unkept) -> Self {
        std::io::Error::other(unkept)
    }
}

/// Why a bind's destination is refused before anything is mounted (#1091).
/// It is carried inside the `std::io::Error` the box's build returns.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum BindRefused {
    /// Mounted after the call's private `/tmp`, a bind at `/tmp` or above
    /// it would cover it, and the seat's `TMPDIR` would be the bind's.
    #[error("hands.binds entry '{0}' covers the call's private /tmp")]
    CoversTmp(String),
    /// A `..` is not resolved for the seat: its authored path gets no
    /// repair (0001).
    #[error("hands.binds entry '{bind}' names its destination '{}' through '..'", .at.display())]
    Parent { bind: String, at: PathBuf },
    /// What the spelling expands to is empty or relative: no destination
    /// inside the box.
    #[error("hands.binds entry '{bind}' expands to '{}', which is not an absolute path", .at.display())]
    Relative { bind: String, at: PathBuf },
    /// The worktree is mounted after the call's private `/tmp`, so a
    /// workdir at `/tmp` or above it, or one reaching it through `..`,
    /// would cover it (#1091 ar3).
    #[error(
        "the box's workdir '{}' would be mounted over the call's private /tmp: it is /tmp or \
         above it, or names its way through '..'",
        .0.display()
    )]
    Workdir(PathBuf),
    /// A mount the box emits for itself after the call's private `/tmp`,
    /// the Git common directory, its hooks and config, the evidence pins
    /// and the artifact root among them, would land at `/tmp` or above it,
    /// or names its way there through `..` (#1091 ar4).
    #[error(
        "the box's own mount at '{}' would cover the call's private /tmp: it is /tmp or above \
         it, or names its way through '..'",
        .0.display()
    )]
    Emitted(PathBuf),
    /// A writable bind that lies in a run state's seat scratch root, which
    /// every box masks: through it a seat could change a session's tree or
    /// an unboxed seat's (#1091 ar8, P1).
    #[error(
        "hands.binds entry '{bind}' lies in the run state's seat scratch root '{}', which no box \
         may write",
        .root.display()
    )]
    Masked { bind: String, root: PathBuf },
}

/// A destination the box emits for itself after its private `/tmp`,
/// admitted only where the one destination check admits it
/// ([`mountable`], #1091 ar4).
pub(super) fn emitted(at: &Path) -> Result<(), BindRefused> {
    mountable("", at.to_path_buf())
        .map(drop)
        .map_err(|_| BindRefused::Emitted(at.to_path_buf()))
}

/// The workdir the box mounts after its private `/tmp`, admitted only
/// where the one destination check admits it ([`mountable`]).
pub(super) fn workdir(at: &Path) -> Result<(), BindRefused> {
    mountable("", at.to_path_buf())
        .map(drop)
        .map_err(|_| BindRefused::Workdir(at.to_path_buf()))
}

/// The host paths a bind mounts at: its own ([`destination`]) and each of
/// its masks' below it, each through the one destination check before
/// anything is mounted, and each the value that is mounted (#1091 ar3).
fn destinations(bind: &Bind, home: &Path) -> Result<(PathBuf, Vec<PathBuf>), BindRefused> {
    let host = destination(&bind.path, home)?;
    let masks = (bind.mask.iter())
        .map(|name| mountable(&bind.path, host.join(name)))
        .collect::<Result<_, _>>()?;
    Ok((host, masks))
}

/// The host path a bind authored as `bind` mounts at, its `~/` expanded
/// under the sealed `home`: the one value both checked and mounted
/// ([`mountable`]).
fn destination(bind: &str, home: &Path) -> Result<PathBuf, BindRefused> {
    mountable(bind, expand_home(bind, home))
}

/// `at`, where a mount the box adds after its private `/tmp` lands, as
/// authored in `bind`: the one destination check. A destination through
/// `..`, one that is not absolute, or one at `/tmp` or above it is
/// refused, so nothing mounted after the private `/tmp` covers it.
fn mountable(bind: &str, at: PathBuf) -> Result<PathBuf, BindRefused> {
    let (bind, parent) = (bind.to_string(), std::path::Component::ParentDir);
    if at.components().any(|component| component == parent) {
        Err(BindRefused::Parent { bind, at })
    } else if !at.is_absolute() {
        Err(BindRefused::Relative { bind, at })
    } else if Path::new("/tmp").starts_with(&at) {
        Err(BindRefused::CoversTmp(bind))
    } else {
        Ok(at)
    }
}
