//! A run state's session root, admitted before any reap touches it (#1091
//! ar11, R2): the run state, its session root and its seat scratch root,
//! each reached by no link and judged through the descriptor it was opened
//! by, owner and mode, before anything below them is listed, unsealed or
//! removed. A chain the engine would refuse to place a session in is never
//! cleaned: what stands there is kept, and the reap says why. Split from
//! `session.rs` so that file stays within its ceiling (decision 0071
//! ruling 4).

use std::ffi::OsStr;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use rustix::fs::{Mode, OFlags, Stat};
use rustix::io::Errno;
use thiserror::Error;

use super::unprivate::{engine_uid, mode, owned_only, stood_as};
use super::{said, Part, RunState, Unprivate, DESCEND, SEAT_SCRATCH, SESSIONS};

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
    /// A seat tree's root is no run state's seat scratch root: not
    /// `scratch` at a layout position, nor under the protected per-user
    /// root (#1091 ar14, L1).
    #[error(
        "'{}' is no run state's seat scratch root, at a layout position or under the protected \
         per-user root, so no tree in it is removed or counted",
        .0.display()
    )]
    Unlaid(std::path::PathBuf),
}

/// Remove the seat tree `tree` a seat_trees row names, whole, only from its
/// seat scratch root's held descriptor once that root's chain is admitted
/// (#1091 ar14, L1): a root under the protected per-user root reached by
/// the protected walk, a legacy root at a layout position by the one
/// opener, following no link at any component, and the run state and the
/// root each the engine's and writable by no one else. Any other root, or
/// one not admitted, is the walk's refusal at the root, carrying the typed
/// [`Unadmitted`]; nothing is touched. An absent root holds no tree.
pub fn remove_seat_tree(tree: &Path) -> Result<Option<u64>, crate::tree::TreeError> {
    match seat_root(tree)? {
        Some((root, name)) => crate::tree::remove_tree_in(root.as_fd(), name, tree),
        None => Ok(None),
    }
}

/// What [`remove_seat_tree`] would free, counted from the same held root.
pub fn count_seat_tree(
    tree: &Path,
) -> Result<Option<crate::tree::Counted>, crate::tree::TreeError> {
    match seat_root(tree)? {
        Some((root, name)) => crate::tree::count_tree_in(root.as_fd(), name, tree),
        None => Ok(None),
    }
}

/// The admitted seat scratch root holding `tree`, held, and the tree's
/// name in it: `None` where the root does not stand.
fn seat_root(tree: &Path) -> Result<Option<(OwnedFd, &OsStr)>, crate::tree::TreeError> {
    let (root, name) = match (tree.parent(), tree.file_name()) {
        (Some(root), Some(name)) => (root, name),
        _ => return Err(refused_at(tree, Unadmitted::Unlaid(tree.to_path_buf()))),
    };
    let held = match super::Keyed::of_scratch(root) {
        Some(keyed) => keyed_scratch(&keyed),
        None => legacy_scratch(root),
    };
    let held = held.map_err(|why| refused_at(root, why))?;
    Ok(held.map(|held| (held, name)))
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

/// The legacy seat scratch root `root`, `scratch` at a layout position, its
/// run state's parent reached by the one opener ([`RunState::parent`]), the
/// run state entered following no link and judged as a parent is.
fn legacy_scratch(root: &Path) -> Result<Option<OwnedFd>, Unadmitted> {
    let state = root
        .parent()
        .filter(|state| super::opener::layout_of(state).is_some());
    let state = state.filter(|_| root.file_name() == Some(OsStr::new(SEAT_SCRATCH)));
    let state = state.ok_or_else(|| Unadmitted::Unlaid(root.to_path_buf()))?;
    let run = RunState::of(state).map_err(Unadmitted::Misplaced)?;
    let Some(parent) = run.parent().map_err(Unadmitted::Misplaced)? else {
        return Ok(None);
    };
    match judged(parent.as_fd(), run.name(), state)? {
        Some(held) => scratch_in(held.as_fd(), state),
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

/// Remove every dead owner's session tree in the run state `state`'s
/// session root, once its chain is admitted, and keep, saying why, each
/// one the reap cannot answer for (#1091 ar11, R3): what an ordinary run's
/// start and the sweep reap beside the engine's temporary directory, now
/// that every box's session stands below the run state (#1091 ar8, P1).
/// The run state is reached from its repository's root by the one opener,
/// following no link (#1091 ar13, O1: [`named`]); the run state and
/// the chain below it are reached and judged as a placed start's reap
/// reaches and judges them ([`super::Placement::reap`]). An absent run
/// state, or one with no session root, reaps nothing.
pub fn reap_run_state(state: &Path) -> super::Reaped {
    let admitted = named(state).map_err(super::Kept::Unadmitted);
    reaping(admitted, &state.join(SESSIONS), super::flock)
}

/// The run state at `state`, its parent reached from its repository's root
/// by the one opener, following no link (#1091 ar13, O1:
/// [`RunState::parent`]), its session root admitted ([`entered`]). A link
/// on the chain, or a name on it that cannot be opened, a want of
/// descriptors included, is the typed refusal, never an absent root.
fn named(state: &Path) -> Result<Option<OwnedFd>, Unadmitted> {
    let run = RunState::of(state).map_err(Unadmitted::Misplaced)?;
    match run.parent().map_err(Unadmitted::Misplaced)? {
        Some(parent) => entered(parent.as_fd(), run.name(), state),
        None => Ok(None),
    }
}

/// Remove every session tree under the temporary directory whose owner
/// is dead, and keep, saying why, each one whose lock cannot be probed.
/// The directory is admitted by the descriptors the reap holds before
/// anything in it is touched (#1091 ar12, H3: [`temporary`]), and one that
/// is the session root or seat scratch root of the run state `beside`,
/// which its own admitted reap answers for, is left to it.
pub fn reap_dead_sessions(beside: Option<&Path>) -> super::Reaped {
    reaped_beside(&std::env::temp_dir(), beside, super::flock)
}

/// The trees the reaping would remove under `tmp`, in the directory's order,
/// admitted as the reaping admits it, `beside` as it takes it. Nothing is
/// removed. A tree whose count failed is listed with the walk's refusal,
/// and one gone before the count is listed as gone; neither is dropped,
/// and a count that met an unreadable directory names its lower bound and
/// that directory. A directory that is not admitted is listed as itself,
/// its count the refusal.
pub fn list_reapable_under(tmp: &Path, beside: Option<&Path>) -> Vec<super::Listed> {
    listed_beside(tmp, beside, super::flock)
}

/// [`list_reapable_under`], beside no run state, with the lock a test fails.
#[cfg(test)]
pub(super) fn list_reapable_in(tmp: &Path, lock: super::Flock) -> Vec<super::Listed> {
    listed_beside(tmp, None, lock)
}

/// [`reap_dead_sessions`] in `tmp`, beside no run state, with the lock a
/// test fails.
#[cfg(test)]
pub(super) fn reap_dead_sessions_in(tmp: &Path, lock: super::Flock) -> super::Reaped {
    reaped_beside(tmp, None, lock)
}

/// The listing of the temporary directory `tmp`, once admitted.
pub(super) fn listed_beside(
    tmp: &Path,
    beside: Option<&Path>,
    lock: super::Flock,
) -> Vec<super::Listed> {
    listing(temporary(tmp, beside), tmp, lock)
}

/// The reaping of the temporary directory `tmp`, once admitted.
pub(super) fn reaped_beside(
    tmp: &Path,
    beside: Option<&Path>,
    lock: super::Flock,
) -> super::Reaped {
    reaping(temporary(tmp, beside), tmp, lock)
}

/// The trees [`reap_run_state`] would remove in the run state `state`'s
/// session root, with what each would free; nothing is removed. A chain
/// that is not admitted is listed as its session root, its count the
/// refusal ([`super::Kept::Unadmitted`]'s words), never dropped.
pub fn list_reapable_in_state(state: &Path) -> Vec<super::Listed> {
    let admitted = named(state).map_err(super::Kept::Unadmitted);
    listing(admitted, &state.join(SESSIONS), super::flock)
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
) -> Vec<super::Listed> {
    match reopened(admitted) {
        Ok(found) => found.map_or_else(Vec::new, |listed| {
            super::list_in(listed.as_fd(), root, lock)
        }),
        Err(why) => vec![super::Listed {
            count: Err(crate::tree::TreeError::Io {
                path: root.to_path_buf(),
                cause: std::io::Error::other(why),
            }),
            tree: root.to_path_buf(),
        }],
    }
}

/// The engine's temporary directory `tmp`, admitted and handed back, held,
/// before any reap or listing touches it (#1091 ar12, H3), as a
/// run state's session root is ([`entered`]): the directory above it is
/// reached from `/` by the one opener, following no link at any name
/// (#1091 ar13, O1), so a link anywhere on its path refuses; `tmp` itself
/// is opened in it as a directory following no link, and both are judged
/// through their descriptors
/// ([`shared`]) before anything is listed. An absent directory holds no
/// tree to reap (`None`). Nor does the session root or the seat scratch
/// root of the run state `beside`, which this run reaps through that run
/// state's own admission ([`reap_run_state`]): a temporary directory that
/// is one of them, by device and inode, is left to it, so no reap of the
/// temporary directory touches a tree the run state's chain refuses. And
/// one at a layout position, any run state's `hands` or `scratch`, is
/// judged as that run state's admission judges it ([`laid_out`], #1091
/// ar13, M1), whoever calls: the dispatcher's sweep has no `beside`.
pub(super) fn temporary(tmp: &Path, beside: Option<&Path>) -> Result<Option<OwnedFd>, super::Kept> {
    let untrusted = super::Kept::Untrusted;
    let Some((held, stat, (parent, up_stat))) = reached(tmp).map_err(untrusted)? else {
        return Ok(None);
    };
    let up = tmp.parent().unwrap_or(tmp);
    shared_above(&up_stat, up).map_err(untrusted)?;
    shared(&stat, tmp).map_err(untrusted)?;
    let object = crate::tree::identity_of(&stat);
    let theirs = |state: &Path| {
        [SESSIONS, SEAT_SCRATCH].into_iter().any(|root| {
            std::fs::symlink_metadata(state.join(root)).is_ok_and(|found| {
                use std::os::unix::fs::MetadataExt;
                (found.dev(), found.ino()) == object
            })
        })
    };
    if beside.is_some_and(theirs) {
        return Ok(None);
    }
    let up = (parent.as_fd(), &up_stat);
    laid_out(tmp, up, &stat).map_err(super::Kept::Unadmitted)?;
    Ok(Some(held))
}

/// What [`reached`] holds: the temporary directory and its observation,
/// and the directory above it, held, and its observation.
type Reached = (OwnedFd, Stat, (OwnedFd, Stat));

/// The temporary directory `tmp`, held, as observed, and the directory
/// above it, held, as observed, that directory reached from `/` by the one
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
    let up_stat =
        rustix::fs::fstat(&parent).map_err(|errno| Unadmitted::Unopened(up.into(), errno))?;
    Ok(Some((held, stat, (parent, up_stat))))
}

/// A temporary directory `tmp` at a layout position, a run state's
/// [`SESSIONS`] or [`SEAT_SCRATCH`] below a library's `.forge` or an
/// adopter's `.brokkr/state` ([`super::opener::layout_of`]), judged as
/// that run state's own admission judges it ([`entered`], #1091 ar13, M1;
/// ar14, M3): the run state above it, held as `up`, the engine's and
/// writable by no one else, and both its roots, `tmp` and its sibling, each
/// opened in it following no link, the engine's and exactly 0700; a
/// sibling missing, a link or wider refuses. Anywhere else it is no run
/// state's root, and [`shared`]'s judgement is the whole.
fn laid_out(
    tmp: &Path,
    (up, up_stat): (BorrowedFd<'_>, &Stat),
    stat: &Stat,
) -> Result<(), Unadmitted> {
    let state = tmp.parent().unwrap_or(tmp);
    let named = |name: &OsStr| name == SESSIONS || name == SEAT_SCRATCH;
    if !tmp.file_name().is_some_and(named) || super::opener::layout_of(state).is_none() {
        return Ok(());
    }
    stood_as(up_stat, state, Part::Parent).map_err(Unadmitted::Refused)?;
    owned_only(stat, tmp).map_err(Unadmitted::Refused)?;
    for root in [SESSIONS, SEAT_SCRATCH] {
        let at = state.join(root);
        let (_, stat) = looked(up, OsStr::new(root), at.clone())?;
        owned_only(&stat, &at).map_err(Unadmitted::Refused)?;
    }
    Ok(())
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
fn shared(stat: &rustix::fs::Stat, at: &Path) -> Result<(), Unadmitted> {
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

/// The run state `name` in `parent`, at `state`, its session root admitted
/// and handed back once the chain is (#1091 ar11, R2), to be reopened for
/// listing by its caller ([`reaping`], [`listing`]): the run
/// state, its session root and its seat scratch root each opened as a
/// directory without following a link, the latter two in the run state's
/// descriptor, and each observed through its own; the run state owned by
/// the engine's uid and writable by neither group nor other ([`stood_as`],
/// as a walk's parent is judged); each root owned by the engine's uid and
/// exactly 0700 ([`owned_only`]), as every placed session leaves it.
/// Nothing is changed before or by the judgement. An absent run state, or
/// one with no session root, holds no tree to reap (`None`), and is judged
/// no further.
pub(super) fn entered(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    state: &Path,
) -> Result<Option<OwnedFd>, Unadmitted> {
    match judged(parent, name, state)? {
        Some(held) => roots(held.as_fd(), state),
        None => Ok(None),
    }
}

/// The run state `name` in `parent`, at `state`, entered following no link
/// and the engine's and writable by no one else ([`stood_as`], as a walk's
/// parent is judged), held; `None` where it is absent. What [`entered`] and
/// a legacy seat scratch root's admission both enter a run state by.
fn judged(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    state: &Path,
) -> Result<Option<OwnedFd>, Unadmitted> {
    let (held, stat) = match looked(parent, name, state.to_path_buf()) {
        Err(Unadmitted::Unopened(_, Errno::NOENT)) => return Ok(None),
        found => found?,
    };
    stood_as(&stat, state, Part::Parent).map_err(Unadmitted::Refused)?;
    Ok(Some(held))
}

/// The session root of the run state `held` holds, at `state`, handed back
/// once it and the seat scratch root are admitted: each opened in `held`
/// as a directory without following a link, observed through its own
/// descriptor, owned by the engine's uid and exactly 0700
/// ([`owned_only`]). An absent session root holds no tree (`None`). What
/// a legacy run state's admission ([`entered`]) and a run state's root
/// under the protected root (#1091 ar14, W2: [`reap_keyed`],
/// [`super::Placement::reap`]) both judge below the directory they hold.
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
/// beside the legacy run state and the temporary directory. The root is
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
pub fn list_reapable_keyed(keyed: &super::Keyed) -> Vec<super::Listed> {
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
    let unopened = |errno| Unadmitted::Unopened(state.to_path_buf(), errno);
    let stat = rustix::fs::fstat(held).map_err(unopened)?;
    stood_as(&stat, state, Part::Parent).map_err(Unadmitted::Refused)?;
    roots(held, state)
}

/// `name` in `held`, at `at`, opened as a directory without following a
/// link, and observed through that descriptor.
fn looked(
    held: BorrowedFd<'_>,
    name: &OsStr,
    at: std::path::PathBuf,
) -> Result<(OwnedFd, rustix::fs::Stat), Unadmitted> {
    let flags = DESCEND | OFlags::NOFOLLOW;
    let opened = rustix::fs::openat(held, name, flags, Mode::empty());
    let looked = opened.and_then(|fd| Ok((rustix::fs::fstat(&fd)?, fd)));
    match looked {
        Ok((stat, fd)) => Ok((fd, stat)),
        Err(Errno::LOOP | Errno::NOTDIR) if linked(held, name) => Err(linked_at(at)),
        Err(errno) => Err(Unadmitted::Unopened(at, errno)),
    }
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
