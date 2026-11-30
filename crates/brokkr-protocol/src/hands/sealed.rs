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

use serde::{Deserialize, Deserializer, Serialize};

use super::evidence::{Exclusion, Protected};
use super::namespace::{namespace_path, Mount, Namespace};
use super::overlay::overlay_argv;
use super::session::{Keyed, StateKey};
use super::{expand_home, git_dirs, Bind, BindMode, GitFacts, HandsSpec, OverlayWrites};
use crate::broker::Refusal;
use crate::object;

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
use hidden::Store;
#[cfg(all(test, target_os = "linux"))]
pub(super) use hidden::{placed, Held, Mounted, Unhidden, TABLE};
pub use hidden::{store_place, UNHIDDEN_STORE};
/// Each source opened at the box's last observation, to mount (U8k).
mod opened;
use opened::Expected;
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

/// Decode an empty HOME in an older reach as absence.
fn read_home<'de, D: Deserializer<'de>>(read: D) -> Result<Option<PathBuf>, D::Error> {
    PathBuf::deserialize(read).map(present_home)
}

/// Keep the original wire spelling of an unsealed HOME for checked commands.
fn write_home<S: serde::Serializer>(home: &Option<PathBuf>, write: S) -> Result<S::Ok, S::Error> {
    home.as_deref().unwrap_or(Path::new("")).serialize(write)
}

/// The empty HOME spelling carries no path.
fn present_home(home: PathBuf) -> Option<PathBuf> {
    (!home.as_os_str().is_empty()).then_some(home)
}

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

// Declare the fields once. Direct deserialization keeps the CLI's reach
// grammar (decision 0127), while the driver reads objects at every depth.
macro_rules! reach_record {
    (
        $(#[$record_attr:meta])*
        $visibility:vis struct $record:ident, $driver:ident {
            $(
                $(#[$direct:meta])*
                $field:ident: $ty:ty $(=> [$driver_attr:meta])?
            ),+ $(,)?
        }
    ) => {
        $(#[$record_attr])*
        #[serde(deny_unknown_fields)]
        $visibility struct $record {
            $($(#[$direct])* $field: $ty,)+
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct $driver {
            $($(#[$driver_attr])? $field: $ty,)+
        }

        impl $driver {
            fn into_record(self) -> $record {
                $record { $($field: self.$field,)+ }
            }
        }
    };
}

reach_record! {
    /// What one writer's boxes are built from, as it was sealed: the HOME its
    /// binds' `~/` named, the worktree, its two Git directories where it is a
    /// repository, each bind's source in the order the hands declare them, and
    /// the secrets store its boxes hide, by its canonical place and the
    /// absolute path the engine spells it at, or none. The store must be
    /// written, `null` where none is sealed: a reach without it does not read.
    /// The default seals nothing, and no box is built from it.
    #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Sealed, DriverReach {
        #[serde(default, deserialize_with = "read_home", serialize_with = "write_home")]
        home: Option<PathBuf> => [serde(default, deserialize_with = "read_home")],
        worktree: Source => [serde(deserialize_with = "object::one")],
        git: Option<Git> => [serde(default, deserialize_with = "driver_git")],
        binds: Vec<Source> => [serde(deserialize_with = "object::list")],
        #[serde(deserialize_with = "Option::deserialize")]
        store: Option<Store> => [serde(deserialize_with = "object::optional")],
        /// The key of the run state whose root under `home` a server's and an
        /// exec box's session stands in (#1091 ar14, W3), sealed by admission
        /// beside the HOME; never read from the artifact root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_state: Option<StateKey> => [serde(default)],
    }
}

reach_record! {
    /// The worktree's Git directory and Git common directory, as sealed.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Git, DriverGit {
        dir: Source => [serde(deserialize_with = "object::one")],
        common: Source => [serde(deserialize_with = "object::one")],
    }
}

fn driver_git<'de, D: Deserializer<'de>>(reader: D) -> Result<Option<Git>, D::Error> {
    object::optional::<_, DriverGit>(reader).map(|git| git.map(DriverGit::into_record))
}

/// One path a box is built from: canonical where it resolves, as spelled
/// where it does not, and its device and inode where it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    path: PathBuf,
    identity: Option<(u64, u64)>,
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
    Sealed {
        home: present_home(home.to_path_buf()),
        worktree: source(workdir),
        git: dirs.map(|(dir, common)| Git {
            dir: source(dir),
            common: source(common),
        }),
        binds: (spec.binds.iter())
            .map(|bind| source(&expand_home(&bind.path, home)))
            .collect(),
        store: store.map(Store::sealed),
        run_state: None,
    }
}

/// The first path `sealed` was built from that, observed again now as it
/// was sealed (`spec`'s binds under its HOME, the Git directories Git names
/// in `workdir`), no longer resolves as sealed: the one sealed in its
/// place, or, where only the observation names a path there, that one;
/// none where every one resolves as sealed. A reach that seals no absolute
/// HOME cannot be observed again under it, so it never rechecks clean: its
/// worktree is the one named (#1091 ar17, L4).
pub fn drifted(sealed: &Sealed, spec: &HandsSpec, workdir: &Path) -> Option<PathBuf> {
    match sealed.absolute_home() {
        Ok(home) => drifted_under(sealed, home, spec, workdir),
        Err(_) => Some(sealed.worktree().to_path_buf()),
    }
}

/// [`drifted`] for a reach whose sealed HOME is `home`.
fn drifted_under(
    sealed: &Sealed,
    home: &Path,
    spec: &HandsSpec,
    workdir: &Path,
) -> Option<PathBuf> {
    let (git_dir, common_dir) = git_dirs(workdir);
    let git = GitFacts {
        git_dir,
        common_dir,
        identity: Vec::new(),
    };
    let now = seal(spec, home, workdir, &git, None);
    let (was, now) = (sealed.sources(), now.sources());
    let at = (0..was.len().max(now.len())).find(|&at| was.get(at) != now.get(at))?;
    let moved = was.get(at).or(now.get(at));
    moved.map(|source| source.path.clone())
}

/// The canonical place of the secrets store `sealed` seals, where it seals
/// one (U8h): where the engine makes the store and names it to a seat, or
/// refuses the launch where its configured spelling now leads elsewhere
/// (ruling 17).
pub fn sealed_store(sealed: &Sealed) -> Option<&Path> {
    sealed.store()
}

impl Sealed {
    /// Read the start input's reach, including one carried by its MCP command.
    pub(crate) fn read_driver<'de, D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        object::one(reader).map(DriverReach::into_record)
    }

    /// Refuse a box of `spec` in `workdir` this reach does not seal, or
    /// whose reach no longer resolves as sealed ([`drifted`]), or that
    /// seals no absolute HOME ([`Drifted::Rootless`]); the HOME it is
    /// confirmed under, the one every later step of the box reads.
    pub(super) fn confirm(&self, spec: &HandsSpec, workdir: &Path) -> Result<&Path, Drifted> {
        let covered = self.worktree.identity.is_some() & (self.binds.len() == spec.binds.len());
        covered.then_some(()).ok_or(Drifted::Unsealed)?;
        let home = self.absolute_home()?;
        if let Some(moved) = drifted_under(self, home, spec, workdir) {
            return Err(Drifted::Moved(moved));
        }
        #[cfg(test)]
        if let Some(step) = CONFIRMED.with_borrow_mut(Option::take) {
            step();
        }
        Ok(home)
    }

    /// The HOME the binds' `~/` named, the engine's, where one is sealed.
    pub(super) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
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

    /// This reach, sealing beside its HOME the key of the run state `key`
    /// names: what admission hands a server and an exec box, so each places
    /// its session in that run state's root (#1091 ar14, W3).
    pub fn for_run_state(self, key: StateKey) -> Sealed {
        Sealed {
            run_state: Some(key),
            ..self
        }
    }

    /// The run state's root under the engine's protected per-user root
    /// this reach names: its sealed key under its sealed HOME, the HOME
    /// the broker resolved for the engine (#1091 ar14, W3). A reach with no
    /// key, or a HOME that is not absolute, refuses, typed: a server or an
    /// exec box never takes its run state from its artifact root.
    pub fn keyed(&self) -> Result<Keyed, Rootless> {
        let key = self.run_state.clone().ok_or(Rootless::Keyless)?;
        self.absolute_home().map(|home| Keyed::new(home, key))
    }

    /// The worktree's canonical path.
    pub(super) fn worktree(&self) -> &Path {
        &self.worktree.path
    }

    /// The Git common directory's canonical path, where there is one.
    pub(super) fn common(&self) -> Option<&Path> {
        self.git.as_ref().map(|git| git.common.path.as_path())
    }

    /// The Git common directory, where there is one outside the worktree:
    /// the box mounts it read-write at its own path. One inside the
    /// worktree is shown through the worktree's own mount.
    pub(super) fn common_outside(&self) -> Option<&Path> {
        (self.common()).filter(|common| !common.starts_with(self.worktree()))
    }

    /// Every writable view the box generates itself, each its host source
    /// and where the box shows it (#1091 ar12, H2): the worktree, at the
    /// workdir `workdir`, and a Git common directory outside it, at its
    /// own path ([`Sealed::common_outside`]). The one inventory the scan
    /// and the masks read beside the authored writable binds
    /// ([`mount_binds`]), so no generated writable mount is left out of
    /// either.
    pub(super) fn generated(&self, workdir: &Path) -> Vec<(PathBuf, PathBuf)> {
        let worktree = (self.worktree().to_path_buf(), workdir.to_path_buf());
        let common =
            (self.common_outside()).map(|common| (common.to_path_buf(), common.to_path_buf()));
        std::iter::once(worktree).chain(common).collect()
    }

    /// What the box holds of the Git common directory it retains (decision
    /// 0043 ruling 6, U8k): its `config`, opened beneath that directory's
    /// own handle and one regular file; and, where the worktree holds the
    /// directory, the directory beneath the worktree's handle, the very one
    /// sealed, so the hooks and config the box hides there are its own.
    pub(super) fn retained(&self) -> Vec<Beneath> {
        let Some(Git { common, .. }) = &self.git else {
            return Vec::new();
        };
        let config = Beneath {
            host: common.path.join("config"),
            within: common.path.clone(),
            rest: PathBuf::from("config"),
            expected: Expected::File,
        };
        let inside = common.path.strip_prefix(&self.worktree.path).ok();
        let inside = inside.map(|rest| Beneath {
            host: common.path.clone(),
            within: self.worktree.path.clone(),
            rest: rest.to_path_buf(),
            expected: Expected::Seen(common.identity),
        });
        std::iter::once(config).chain(inside).collect()
    }

    /// The canonical place of the secrets store its boxes hide, where one
    /// is sealed (U8h).
    fn store(&self) -> Option<&Path> {
        self.store.as_ref().map(Store::place)
    }

    /// This reach with `host` sealed now beside its binds: the engine's own
    /// executable an exec box binds read-only, which is no writer's reach.
    pub(super) fn beside(&self, host: &Path) -> Sealed {
        let mut sealed = self.clone();
        sealed.binds.push(source(host));
        sealed
    }

    /// Every path sealed, in order: the worktree, the Git directory and
    /// Git common directory, and each bind's source.
    fn sources(&self) -> Vec<&Source> {
        let git = self.git.iter().flat_map(|git| [&git.dir, &git.common]);
        (std::iter::once(&self.worktree))
            .chain(git)
            .chain(&self.binds)
            .collect()
    }
}

/// `path` as a box's sealed source: canonical where it resolves, and its
/// device and inode where it stands.
fn source(path: &Path) -> Source {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let found = std::fs::metadata(&path).ok();
    let identity = found.map(|found| (found.dev(), found.ino()));
    Source { path, identity }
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
        let opened = sealed.opened()?;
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
    let binds = spec.binds.iter().zip(&sealed.binds).zip(hosts);
    let mut shown = sealed.generated(seen.0);
    for (index, ((bind, source), (host, masks))) in binds.enumerate() {
        let from = &source.path;
        if bind.mode != BindMode::Ro {
            protected.exclude(&host)?;
            (masked.outside(&bind.path, [from, &host])).map_err(std::io::Error::other)?;
        }
        if bind.mode == BindMode::Rw {
            shown.push((from.clone(), host.clone()));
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

/// Whether `name` is one file's name a mask may hide: one normal path
/// component, not empty, `.` or `..`, and holding no `/` (#1091 ar3).
/// A name holding no `/` has at most one component, so its first is all.
pub(super) fn one_name(name: &str) -> bool {
    let first = Path::new(name).components().next();
    !name.contains('/') && matches!(first, Some(std::path::Component::Normal(_)))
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
