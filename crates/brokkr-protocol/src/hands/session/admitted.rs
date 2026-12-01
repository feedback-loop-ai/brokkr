//! A run state's session root, admitted before any reap touches it (#1091
//! ar11, R2): the run state, its session root and its seat scratch root,
//! each reached by no link and judged through the descriptor it was opened
//! by, owner and mode, before anything below them is listed, unsealed or
//! removed. A chain the engine would refuse to place a session in is never
//! cleaned: what stands there is kept, and the reap says why. Split from
//! `session.rs` so that file stays within its ceiling (decision 0071
//! ruling 4).

use std::ffi::{OsStr, OsString};
use std::os::{
    fd::{AsFd, BorrowedFd, OwnedFd},
    unix::ffi::OsStrExt,
};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;
use thiserror::Error;

use super::unprivate::{engine_uid, mode, owned_only, stood_as};
use super::{said, Part, Unprivate, DESCEND, SEAT_SCRATCH, SESSIONS};

/// Why a run state's session root is not reaped: a link, an entry that is
/// no directory or one that cannot be opened in the chain, or a directory
/// the engine would not place a session below.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum Unadmitted {
    /// What stands in the chain is not the engine's alone.
    #[error("{0}")]
    Refused(Unprivate),
    /// A name in the chain could not be opened as a directory, following
    /// no link, or observed.
    #[error("{}: {}", .0.display(), said(*.1))]
    Unopened(std::path::PathBuf, Errno),
    /// The chain could not be reached by the one opener: a link on it, or
    /// a name on it that does not resolve (#1091 ar13, O1).
    #[error("{0}")]
    Misplaced(super::Misplaced),
    /// The run state's root under the engine's protected per-user root
    /// could not be reached by the protected walk (#1091 ar14, W2).
    #[error("{0}")]
    Unprotected(crate::protected::Unprotected),
    /// A seat tree's root is no run state's seat scratch root under the
    /// protected per-user root (#1091 ar14, L1); one at an old layout
    /// position is listed, never removed or counted (#1091 ar15, H1).
    #[error(
        "'{}' is no run state's seat scratch root under the protected per-user root, so no \
         tree in it is removed or counted",
        .0.display()
    )]
    Unlaid(std::path::PathBuf),
    /// The engine's temporary directory stands at an old layout position,
    /// a run state's `hands` or `scratch` in a worktree: never reaped or
    /// counted, only listed (#1091 ar15, H1).
    #[error(
        "'{}' stands at an old layout position in a worktree, so nothing in it is removed or \
         counted: remove it by hand",
        .0.display()
    )]
    Legacy(std::path::PathBuf),
}

/// Remove the seat tree `tree` a seat_trees row names, whole, only from its
/// seat scratch root's held descriptor once that root's chain is admitted
/// (#1091 ar14, L1): a root under the protected per-user root reached by
/// the protected walk, following no link at any component, and the root
/// the engine's and writable by no one else. A root at an old layout
/// position in a worktree is never removed or counted (#1091 ar15, H1:
/// [`super::legacy_trees`] lists it for the operator); it, any other root,
/// or one not admitted, is the walk's refusal at the root, carrying the
/// typed [`Unadmitted`]; nothing is touched. An absent root holds no tree.
pub fn remove_seat_tree(tree: &Path) -> Result<Option<u64>, crate::tree::TreeError> {
    match seat_root(tree)? {
        Some((root, name)) => crate::tree::remove_tree_in(root.held.as_fd(), name, tree),
        None => Ok(None),
    }
}

/// What [`remove_seat_tree`] would free, counted from the same held root.
pub fn count_seat_tree(
    tree: &Path,
) -> Result<Option<crate::tree::Counted>, crate::tree::TreeError> {
    match seat_root(tree)? {
        Some((root, name)) => root.count_at(name, tree),
        None => Ok(None),
    }
}

/// A seat scratch root admitted through the protected walk. Readers use
/// this same directory for enumeration, entry checks and counts.
#[derive(Debug)]
pub struct SeatScratch {
    held: OwnedFd,
    path: PathBuf,
}

impl SeatScratch {
    /// Open only a keyed seat scratch root, without creating anything.
    pub fn open(root: &Path) -> Result<Option<SeatScratch>, crate::tree::TreeError> {
        let held = match super::Keyed::of_scratch(root) {
            Some(keyed) => keyed_scratch(&keyed),
            None => Err(Unadmitted::Unlaid(root.to_path_buf())),
        };
        let held = held.map_err(|why| refused_at(root, why))?;
        Ok(held.map(|held| SeatScratch {
            held,
            path: root.to_path_buf(),
        }))
    }

    /// The names in the held directory. An individual unreadable entry
    /// is skipped, as in doctor's previous directory listing.
    pub fn names(&self) -> std::io::Result<impl Iterator<Item = OsString>> {
        let readable = listable(self.held.try_clone()?)?;
        let dir = rustix::fs::Dir::read_from(&readable)?;
        Ok(dir.flatten().filter_map(|entry| {
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            crate::protected::plain(name).then(|| name.to_os_string())
        }))
    }

    /// Whether the plain entry name describes a directory, without
    /// following a link and using the descriptor that listed it.
    pub fn is_directory(&self, name: &OsStr) -> bool {
        crate::protected::plain(name)
            && rustix::fs::statat(&self.held, name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::Directory)
    }

    /// Count a plain entry by the held root, without removing anything.
    pub fn count(
        &self,
        name: &OsStr,
    ) -> Result<Option<crate::tree::Counted>, crate::tree::TreeError> {
        let path = self.path.join(name);
        if !crate::protected::plain(name) {
            return Err(crate::tree::TreeError::Io {
                path,
                cause: said(Errno::INVAL),
            });
        }
        self.count_at(name, &path)
    }

    fn count_at(
        &self,
        name: &OsStr,
        path: &Path,
    ) -> Result<Option<crate::tree::Counted>, crate::tree::TreeError> {
        crate::tree::count_tree_in(self.held.as_fd(), name, path)
    }
}

/// The admitted seat scratch root holding `tree`, held, and the tree's
/// name in it: `None` where the root does not stand.
fn seat_root(tree: &Path) -> Result<Option<(SeatScratch, &OsStr)>, crate::tree::TreeError> {
    let (root, name) = match (tree.parent(), tree.file_name()) {
        (Some(root), Some(name)) => (root, name),
        _ => return Err(refused_at(tree, Unadmitted::Unlaid(tree.to_path_buf()))),
    };
    Ok(SeatScratch::open(root)?.map(|held| (held, name)))
}

/// The refusal of a seat tree's root at `root`: the walk's own, carrying
/// `why`.
fn refused_at(root: &Path, why: Unadmitted) -> crate::tree::TreeError {
    crate::tree::TreeError::Io {
        path: root.to_path_buf(),
        cause: std::io::Error::other(why),
    }
}

/// The seat scratch root of `keyed`, its root reached by the protected
/// walk making nothing.
fn keyed_scratch(keyed: &super::Keyed) -> Result<Option<OwnedFd>, Unadmitted> {
    match keyed.standing().map_err(Unadmitted::Unprotected)? {
        Some(held) => scratch_in(held.as_fd(), &keyed.path()),
        None => Ok(None),
    }
}

/// The seat scratch root in the run state `held` holds, at `state`, opened
/// following no link and the engine's and writable by no one else.
fn scratch_in(held: BorrowedFd<'_>, state: &Path) -> Result<Option<OwnedFd>, Unadmitted> {
    let scratch = state.join(SEAT_SCRATCH);
    let (root, stat) = match looked(held, OsStr::new(SEAT_SCRATCH), scratch.clone()) {
        Err(Unadmitted::Unopened(_, Errno::NOENT)) => return Ok(None),
        found => found?,
    };
    stood_as(&stat, &scratch, Part::Parent).map_err(Unadmitted::Refused)?;
    Ok(Some(root))
}

/// Remove every session tree under the temporary directory whose owner
/// is dead, and keep, saying why, each one whose lock cannot be probed.
/// The directory is admitted by the descriptors the reap holds before
/// anything in it is touched (#1091 ar12, H3: [`temporary`]); one at an
/// old layout position in a worktree is never reaped (#1091 ar15, H1).
pub fn reap_dead_sessions() -> super::Reaped {
    reap_dead_sessions_in(&std::env::temp_dir(), super::flock)
}

/// [`reap_dead_sessions`] under `tmp`: the engine's HOME directories of agy
/// launches, each a session under their own parent, whose dead owners the
/// next launch reaps (#1200).
pub(crate) fn reap_dead_sessions_under(tmp: &Path) -> super::Reaped {
    reap_dead_sessions_in(tmp, super::flock)
}

/// What the reaping would do under `tmp`, in the directory's order, admitted
/// as the reaping admits it: the trees it would remove, and the trees it
/// would keep with its reason. Nothing is removed. A tree whose count failed
/// is listed with the walk's refusal, and one gone before the count is listed
/// as gone; neither is dropped, and a count that met an unreadable directory
/// names its lower bound and that directory. A directory that is not admitted
/// is listed as itself, its count the refusal.
pub fn list_reapable_under(tmp: &Path) -> super::Listing {
    list_reapable_in(tmp, super::flock)
}

/// The listing of the temporary directory `tmp`, once admitted, with the
/// lock a test fails.
pub(super) fn list_reapable_in(tmp: &Path, lock: super::Flock) -> super::Listing {
    listing(temporary(tmp), tmp, lock)
}

/// The reaping of the temporary directory `tmp`, once admitted, with the
/// lock a test fails.
pub(super) fn reap_dead_sessions_in(tmp: &Path, lock: super::Flock) -> super::Reaped {
    reaping(temporary(tmp), tmp, lock)
}

/// The session root an admission answered `admitted` with, reopened for
/// listing ([`listable`]): a reopen that fails is the typed refusal
/// [`super::Kept::Unlisted`], never an absent root (#1091 ar12, M2).
fn reopened(
    admitted: Result<Option<OwnedFd>, super::Kept>,
) -> Result<Option<OwnedFd>, super::Kept> {
    let reopen = |root| listable(root).map_err(super::Kept::Unlisted);
    admitted?.map(reopen).transpose()
}

/// The reaping of the session root at `root`, once its admission
/// answered `admitted`: nothing where nothing stands to reap, the root
/// reopened for listing and reaped through that descriptor, or the root
/// kept whole and said with the refusal, every tree in it as it stood.
pub(super) fn reaping(
    admitted: Result<Option<OwnedFd>, super::Kept>,
    root: &Path,
    lock: super::Flock,
) -> super::Reaped {
    match reopened(admitted) {
        Ok(None) => super::Reaped::default(),
        Ok(Some(listed)) => super::reap_in(listed.as_fd(), root, lock),
        Err(why) => kept_whole(root, why),
    }
}

/// A reaping that kept the root at `root` whole, saying `why`, and touched
/// nothing in it.
pub(super) fn kept_whole(root: &Path, why: super::Kept) -> super::Reaped {
    super::Reaped {
        kept: vec![(root.to_path_buf(), why)],
        ..super::Reaped::default()
    }
}

/// The listing of the session root at `root`, once its admission
/// answered `admitted`, as [`reaping`] reaps it: a refused root is listed
/// as itself, its count the refusal, never dropped.
pub(super) fn listing(
    admitted: Result<Option<OwnedFd>, super::Kept>,
    root: &Path,
    lock: super::Flock,
) -> super::Listing {
    match reopened(admitted) {
        Ok(found) => found.map_or_else(super::Listing::default, |listed| {
            super::list_in(listed.as_fd(), root, lock)
        }),
        Err(why) => super::Listing {
            reapable: vec![super::Listed {
                count: Err(crate::tree::TreeError::Io {
                    path: root.to_path_buf(),
                    cause: std::io::Error::other(why),
                }),
                tree: root.to_path_buf(),
            }],
            kept: Vec::new(),
        },
    }
}

/// The engine's temporary directory `tmp`, admitted and handed back, held,
/// before any reap or listing touches it (#1091 ar12, H3), as a
/// run state's session root is ([`entered`]): the directory above it is
/// reached from `/` by the one opener, following no link at any name
/// (#1091 ar13, O1), so a link anywhere on its path refuses, macOS's own
/// links in `/` excepted ([`super::opener::unlinked_from_root`], #1504);
/// `tmp` itself is opened in it as a directory following no link, and both
/// are judged through their descriptors ([`shared`]) before anything is
/// listed. An absent directory holds no
/// tree to reap (`None`). One at an old layout position, any run state's
/// `hands` or `scratch` in a worktree, is never reaped or counted, whoever
/// calls ([`laid_out`], #1091 ar15, H1): it is kept whole, and the sweep
/// and doctor list such trees for the operator ([`super::legacy_trees`]).
pub(super) fn temporary(tmp: &Path) -> Result<Option<OwnedFd>, super::Kept> {
    laid_out(tmp).map_err(super::Kept::Unadmitted)?;
    let untrusted = super::Kept::Untrusted;
    let Some((held, stat, up_stat)) = reached(tmp).map_err(untrusted)? else {
        return Ok(None);
    };
    let up = tmp.parent().unwrap_or(tmp);
    shared_above(&up_stat, up).map_err(untrusted)?;
    shared(&stat, tmp).map_err(untrusted)?;
    Ok(Some(held))
}

/// What [`reached`] holds: the temporary directory and its observation,
/// and the observation of the directory above it.
type Reached = (OwnedFd, Stat, Stat);

/// The temporary directory `tmp`, held, as observed, and the directory
/// above it as observed, that directory reached from `/` by the one
/// opener (#1091 ar13, O1) and `tmp` opened in it following no link; `None`
/// where either is absent.
fn reached(tmp: &Path) -> Result<Option<Reached>, Unadmitted> {
    let reached = super::opener::unlinked_from_root(tmp);
    let reached = reached.map_err(|(at, errno)| match errno {
        Errno::LOOP => linked_at(at),
        errno => Unadmitted::Unopened(at, errno),
    })?;
    let Some((parent, name)) = reached else {
        return Ok(None);
    };
    let (held, stat) = match looked(parent.as_fd(), &name, tmp.to_path_buf()) {
        Err(Unadmitted::Unopened(_, Errno::NOENT)) => return Ok(None),
        found => found?,
    };
    let up = tmp.parent().unwrap_or(tmp);
    let up_stat = rustix::fs::fstat(&parent).map_err(unopened(up))?;
    Ok(Some((held, stat, up_stat)))
}

/// Refuse TMPDIR at or below a legacy tree before reaching any component.
fn laid_out(tmp: &Path) -> Result<(), Unadmitted> {
    let legacy = tmp.ancestors().find(|at| {
        let state = at.parent().unwrap_or(at);
        let named = |name: &OsStr| name == SESSIONS || name == SEAT_SCRATCH;
        at.file_name().is_some_and(named) && super::opener::layout_of(state).is_some()
    });
    match legacy {
        Some(root) => Err(Unadmitted::Legacy(root.to_path_buf())),
        None => Ok(()),
    }
}

/// A typed reason from the hands reaper, kept whole until display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReapCause(std::sync::Arc<super::Kept>);

impl ReapCause {
    /// The old worktree layout root when that is why the reaper refused.
    pub fn legacy_root(&self) -> Option<&Path> {
        if let super::Kept::Unadmitted(Unadmitted::Legacy(root)) = self.0.as_ref() {
            return Some(root);
        }
        None
    }
}

impl std::fmt::Display for ReapCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Wrap kept causes in [`ReapCause`] without flattening them to strings.
fn kept_causes(kept: Vec<(PathBuf, super::Kept)>) -> impl Iterator<Item = (PathBuf, ReapCause)> {
    kept.into_iter()
        .map(|(path, why)| (path, ReapCause(std::sync::Arc::new(why))))
}

impl super::Reaped {
    /// Consume this report to keep the causes typed for the caller.
    pub fn into_kept(self) -> impl Iterator<Item = (PathBuf, ReapCause)> {
        kept_causes(self.kept)
    }
}

impl super::Listing {
    /// Consume this listing's kept half to keep the causes typed for the caller.
    pub fn into_kept(self) -> impl Iterator<Item = (PathBuf, ReapCause)> {
        kept_causes(self.kept)
    }
}

/// The directory above a temporary directory, judged as `stat` observes it
/// by the protected walk's one rule (#1091 ar13, M2; ar14, M4:
/// [`crate::protected::owned`]): the engine's or root's and writable by no
/// one else, as the usual root-owned, not sticky `/` above Linux's default
/// `/tmp` is, or root-owned and sticky. A sticky parent the engine owns,
/// group- or other-writable, is refused ([`Unprivate::Writable`]), and one
/// another user owns as [`Unprivate::Foreign`].
fn shared_above(stat: &Stat, at: &Path) -> Result<(), Unadmitted> {
    let (owner, engine) = (stat.st_uid, engine_uid());
    if crate::protected::owned(stat, engine, false) {
        return Ok(());
    }
    let path = at.to_path_buf();
    let refused = match owner == engine || owner == 0 {
        true => Unprivate::Writable {
            path,
            mode: mode(stat),
        },
        false => Unprivate::Foreign {
            path,
            owner,
            engine,
        },
    };
    Err(Unadmitted::Refused(refused))
}

/// A temporary directory, or the directory above it, judged as `stat`
/// observes it through its descriptor (#1091 ar12, H3): owned by the
/// engine's uid, or by root where it is sticky, as a shared `/tmp` is
/// ([`Unprivate::Foreign`]); and writable by neither group nor other
/// ([`Unprivate::Writable`]) unless it is sticky, where no other uid can
/// rename or remove what the engine made in it. So no defended writer, no
/// other uid, can replace a tree between its probe and its removal (#1091
/// ar8, T1). A run state's own roots, which must be exactly 0700, are
/// judged by that run state's admission instead ([`temporary`]).
pub(super) fn shared(stat: &rustix::fs::Stat, at: &Path) -> Result<(), Unadmitted> {
    let (owner, engine, path) = (stat.st_uid, engine_uid(), at.to_path_buf());
    let mode = mode(stat);
    let sticky = mode & 0o1000 != 0;
    let refused = match mode {
        _ if owner != engine && !(sticky && owner == 0) => Unprivate::Foreign {
            path,
            owner,
            engine,
        },
        _ if sticky => return Ok(()),
        _ if mode & 0o022 != 0 => Unprivate::Writable { path, mode },
        _ => return Ok(()),
    };
    Err(Unadmitted::Refused(refused))
}

/// The session root of the run state `held` holds, at `state`, handed back
/// once it and the seat scratch root are admitted (#1091 ar11, R2), to be
/// reopened for listing by its caller ([`reaping`], [`listing`]): each
/// opened in `held` as a directory without following a link, observed
/// through its own descriptor, owned by the engine's uid and exactly 0700
/// ([`owned_only`]), as every placed session leaves it. Nothing is changed
/// before or by the judgement. An absent session root holds no tree
/// (`None`). What a run state's root under the protected root (#1091 ar14,
/// W2: [`reap_keyed`], [`super::Placement::reap`]) judges below it.
pub(super) fn roots(held: BorrowedFd<'_>, state: &Path) -> Result<Option<OwnedFd>, Unadmitted> {
    let (sessions, scratch) = (state.join(SESSIONS), state.join(SEAT_SCRATCH));
    let (root, root_stat) = match looked(held, OsStr::new(SESSIONS), sessions.clone()) {
        Err(Unadmitted::Unopened(_, Errno::NOENT)) => return Ok(None),
        found => found?,
    };
    let (_, scratch_stat) = looked(held, OsStr::new(SEAT_SCRATCH), scratch.clone())?;
    owned_only(&root_stat, &sessions).map_err(Unadmitted::Refused)?;
    owned_only(&scratch_stat, &scratch).map_err(Unadmitted::Refused)?;
    Ok(Some(root))
}

/// Remove every dead owner's session tree in the session root of the run
/// state's root `keyed` under the engine's protected per-user root, once
/// its chain is admitted, and keep, saying why, each one the reap cannot
/// answer for (#1091 ar14, W2): what a run's start and the sweep reap
/// beside the temporary directory. The root is
/// reached by the protected walk from `/`, making nothing and following no
/// link, every component judged, and its roots admitted from its
/// descriptor ([`roots`]). An absent root reaps nothing.
pub fn reap_keyed(keyed: &super::Keyed) -> super::Reaped {
    let admitted = keyed_roots(keyed).map_err(super::Kept::Unadmitted);
    reaping(admitted, &keyed.path().join(SESSIONS), super::flock)
}

/// The trees [`reap_keyed`] would remove, with what each would free;
/// nothing is removed, and a chain that is not admitted is listed as its
/// session root, its count the refusal.
pub fn list_reapable_keyed(keyed: &super::Keyed) -> super::Listing {
    let admitted = keyed_roots(keyed).map_err(super::Kept::Unadmitted);
    listing(admitted, &keyed.path().join(SESSIONS), super::flock)
}

/// The session root of `keyed`, reached by the protected walk and
/// admitted ([`held_roots`]).
fn keyed_roots(keyed: &super::Keyed) -> Result<Option<OwnedFd>, Unadmitted> {
    match keyed.standing().map_err(Unadmitted::Unprotected)? {
        Some(held) => held_roots(held.as_fd(), &keyed.path()),
        None => Ok(None),
    }
}

/// The session root of the run state's root `held` holds, at `state`, once
/// the root, as its descriptor observes it now, is the engine's and
/// writable by no one else ([`stood_as`]) and its roots are admitted
/// ([`roots`]): the judgement a reap makes of a root it holds, so one
/// changed since the walk reached it is kept whole.
pub(super) fn held_roots(
    held: BorrowedFd<'_>,
    state: &Path,
) -> Result<Option<OwnedFd>, Unadmitted> {
    let stat = rustix::fs::fstat(held).map_err(unopened(state))?;
    stood_as(&stat, state, Part::Parent).map_err(Unadmitted::Refused)?;
    roots(held, state)
}

/// `name` in `held`, at `at`, opened as a directory without following a
/// link, and observed through that descriptor.
pub(super) fn looked(
    held: BorrowedFd<'_>,
    name: &OsStr,
    at: std::path::PathBuf,
) -> Result<(OwnedFd, rustix::fs::Stat), Unadmitted> {
    let flags = DESCEND | OFlags::NOFOLLOW;
    let fd = match rustix::fs::openat(held, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::LOOP | Errno::NOTDIR) if linked(held, name) => return Err(linked_at(at)),
        Err(errno) => return Err(unopened(&at)(errno)),
    };
    let stat = rustix::fs::fstat(&fd).map_err(unopened(&at))?;
    Ok((fd, stat))
}

/// Build the `Unadmitted::Unopened` mapper shared by `reached`, `held_roots`,
/// and `looked` (decision 0071 ruling 5).
fn unopened(at: &Path) -> impl FnOnce(Errno) -> Unadmitted + '_ {
    move |errno| Unadmitted::Unopened(at.to_path_buf(), errno)
}

/// Whether `name` in `held` is a link, observed without following it.
fn linked(held: BorrowedFd<'_>, name: &OsStr) -> bool {
    let found = rustix::fs::statat(held, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW);
    let kind = found.map(|found| rustix::fs::FileType::from_raw_mode(found.st_mode));
    kind == Ok(rustix::fs::FileType::Symlink)
}

/// The refusal of a link met at `at`, on a run state's chain or at a root
/// a reap would enter: [`super::Misplaced::Linked`] at every entry point
/// (#1091 ar14, M5), its run state the directory holding it.
fn linked_at(at: std::path::PathBuf) -> Unadmitted {
    let state = at.parent().unwrap_or(&at).to_path_buf();
    Unadmitted::Misplaced(super::Misplaced::Linked { state, at })
}

/// The session root `fd` holds, opened for listing. Linux's `O_PATH`
/// descriptor lists nothing: the very directory it holds is reopened for
/// reading through its own `/proc/self/fd` name, never by a name in its
/// parent again.
#[cfg(target_os = "linux")]
pub(super) fn listable(fd: OwnedFd) -> Result<OwnedFd, Errno> {
    let named = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&fd));
    let listed = super::LISTED.difference(OFlags::NOFOLLOW);
    rustix::fs::open(named.as_str(), listed, Mode::empty())
}

/// Elsewhere the walk's descriptor is opened for reading already.
#[cfg(not(target_os = "linux"))]
pub(super) fn listable(fd: OwnedFd) -> Result<OwnedFd, Errno> {
    Ok(fd)
}
