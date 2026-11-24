//! The one opener of a run state's folders (#1091 ar13, O1): its anchor,
//! the library's `.forge` or an adopter's `.brokkr/state`, and every
//! component from the repository's root down to it. No other production
//! code opens or makes one: placement ([`super::Placement::of`] and its
//! reap), the unboxed seat scratch's anchor ([`RunState::anchor`]), a run's
//! start and the sweep reaping a run state or the engine's temporary
//! directory, and their dry run each reach it here. Below the anchor, its
//! `hands` and `scratch` and every folder under them are made or entered
//! from the descriptor this hands back, by the walk, following no link
//! either. The repository's root is trusted as named, and what stands
//! above it, as T1 rules (#1091 ar8); from it down, each component is
//! opened in the descriptor above it with `openat` and made with
//! `mkdirat`, never through a link: a link at any refuses
//! ([`Misplaced::Linked`]). crates/brokkr-cli's `machine_proof` holds every
//! other open or make in the hands, sweep and doctor sources to its listed
//! reason (O2). Split from `placement.rs` so that file stays within its
//! ceiling (decision 0071 ruling 4).

use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use thiserror::Error;

use super::placement::{Misplaced, RUN_STATE_ANCHORS, SESSIONS};
use super::{said, Anchor, DESCEND, SEAT_SCRATCH};

/// A run state as its layout names it (#1091 ar13, O1): the repository's
/// root, trusted as named, the names from it down to the run state's
/// parent, and the run state's own name. A run state at a layout position
/// ([`RUN_STATE_ANCHORS`]) is rooted at its repository's root; one at none,
/// which no production caller names (brokkr-runtime's `places::run_local`
/// names only the layouts), is rooted at its own parent, so only the run
/// state itself is entered below what is trusted. Only [`RunState::of`]
/// makes one, and every folder of a run state is opened from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunState {
    path: PathBuf,
    root: PathBuf,
    between: Vec<OsString>,
    name: OsString,
}

/// Why a run state's anchor could not be opened for a walk: it would be
/// reached through a link, or does not resolve ([`Misplaced`]), or a
/// directory of its chain could not be made or entered.
#[derive(Debug, Error)]
pub enum Unanchored {
    #[error(transparent)]
    Misplaced(#[from] Misplaced),
    #[error(transparent)]
    Unmade(#[from] std::io::Error),
}

/// What [`RunState::chain`] reached: the deepest directory of the chain
/// that stands, held, its path, and the names below it not made yet.
pub(super) type Reached = (OwnedFd, PathBuf, Vec<OsString>);

impl RunState {
    /// The run state `state`, absolute and parted by its layout into its
    /// repository's root and the names below it. Nothing is opened. A
    /// name ending in `..` or `.` names no directory ([`Misplaced::Parent`]).
    pub fn of(state: &Path) -> Result<RunState, Misplaced> {
        let (above, name) = parted(state)?;
        let (root, between) = rooted(&above, &name);
        Ok(RunState {
            path: above.join(&name),
            root,
            between,
            name,
        })
    }

    /// The run state's own name in its parent.
    pub(super) fn name(&self) -> &OsStr {
        &self.name
    }

    /// The run state entered as a walk's anchor, for the unboxed seat
    /// scratch (#1091 ar13, O1): its chain reached from the repository's
    /// root following no link ([`RunState::chain`]), each name not
    /// standing yet made there at 0700 by the walk, which follows none
    /// either, and the run state made or entered and checked as every
    /// anchor is ([`Anchor`]). The anchor's last look before a spawn
    /// reaches it the same way again ([`RunState::looked_now`]).
    pub fn anchor(&self) -> Result<Anchor, Unanchored> {
        let (held, standing, rest) = self.chain()?;
        let parent = super::walk::parents(held.as_fd(), &standing, &rest)?;
        let anchor = Anchor::entered(parent.as_fd(), &self.name, &self.path)?;
        Ok(anchor.reached_by(self.clone()))
    }

    /// The run state's chain, reached from its root (#1091 ar12, H1; ar13,
    /// O1): the root resolved and held as [`resolved`] holds an ancestor,
    /// trusted as named (#1091 ar8, T1); then every name from it down to the
    /// run state's parent opened in the descriptor above it without
    /// following a link, the first absent one and those below it left for
    /// the walk to make, which follows none either. A link anywhere on it
    /// refuses ([`Misplaced::Linked`]), so the run state's resolved path is
    /// always its named path below the root.
    pub(super) fn chain(&self) -> Result<Reached, Misplaced> {
        let named = &self.path;
        let (mut held, mut standing, mut rest) = resolved(&self.root, named)?;
        let mut between = self.between.iter().cloned();
        if rest.is_empty() {
            for part in between.by_ref() {
                let at = standing.join(&part);
                match descended(held.as_fd(), &part).map_err(|errno| refused(named, &at, errno))? {
                    Some(below) => (held, standing) = (below, at),
                    None => {
                        rest.push(part);
                        break;
                    }
                }
            }
        }
        rest.extend(between);
        Ok((held, standing, rest))
    }

    /// [`RunState::chain`], and, where the run state's parent stands, the
    /// run state and its seat scratch roots each looked at as they stand at
    /// their own names ([`anchored`]): what placement holds (#1091 ar12, H1).
    pub(super) fn reached(&self) -> Result<Reached, Misplaced> {
        let (held, standing, rest) = self.chain()?;
        if rest.is_empty() {
            anchored(
                held.as_fd(),
                &self.name,
                &standing.join(&self.name),
                &self.path,
            )?;
        }
        Ok((held, standing, rest))
    }

    /// The run state's parent, held, reached by [`RunState::chain`]: what
    /// a reap and its dry run enter the run state from. `None` where a name
    /// on the chain is absent, which holds no tree to reap.
    pub(super) fn parent(&self) -> Result<Option<OwnedFd>, Misplaced> {
        let (held, _, rest) = self.chain()?;
        Ok(rest.is_empty().then_some(held))
    }

    /// The run state, observed without following it, as its chain reaches
    /// it now: the last look an anchor takes before a seat is handed a path
    /// through it ([`Anchor`]'s `standing`).
    pub(super) fn looked_now(&self) -> std::io::Result<rustix::fs::Stat> {
        let unreached = |refused: Misplaced| std::io::Error::other(refused);
        let parent = self.parent().map_err(unreached)?;
        let parent = parent.ok_or_else(|| said(Errno::NOENT))?;
        let flags = rustix::fs::AtFlags::SYMLINK_NOFOLLOW;
        rustix::fs::statat(&parent, &self.name, flags).map_err(said)
    }
}

/// The directory `path` names, absolute, and its own name, its parent
/// reached from `/` one name at a time without following a link (#1091
/// ar13, O1): how the reap and its dry run reach the engine's temporary
/// directory, which no layout roots. `None` where a name on the way is
/// absent. A link at any refuses, as the name it stands at and `ELOOP`;
/// one at the directory's own name is its caller's to refuse, as it opens
/// that name following none. A path that is not absolute, or names `..`
/// or `.`, refuses as itself and `EINVAL`; any other open that fails, a
/// want of descriptors included, as the name and its errno.
pub(super) fn unlinked_from_root(
    path: &Path,
) -> Result<Option<(OwnedFd, OsString)>, (PathBuf, Errno)> {
    let invalid = || (path.to_path_buf(), Errno::INVAL);
    let (Some(up), Some(name), true) = (path.parent(), path.file_name(), path.is_absolute()) else {
        return Err(invalid());
    };
    let mut at = PathBuf::from("/");
    let mut held =
        rustix::fs::open("/", DESCEND, Mode::empty()).map_err(|errno| (at.clone(), errno))?;
    for component in up.components() {
        let part = match component {
            Component::RootDir => continue,
            Component::Normal(part) => part,
            _ => return Err(invalid()),
        };
        at.push(part);
        match descended(held.as_fd(), part).map_err(|errno| (at.clone(), errno))? {
            Some(below) => held = below,
            None => return Ok(None),
        }
    }
    Ok(Some((held, name.to_os_string())))
}

/// The run state `state`, absolute, parted into its parent and its own
/// name, which must be a name: one ending in `..` or `.` names no directory
/// the walk can enter as an anchor ([`Misplaced::Parent`]).
fn parted(state: &Path) -> Result<(PathBuf, OsString), Misplaced> {
    let absolute = std::path::absolute(state).map_err(|cause| unresolved(state, cause))?;
    let parent = || Misplaced::Parent {
        path: state.to_path_buf(),
    };
    match (absolute.components().next_back(), absolute.parent()) {
        (Some(Component::Normal(name)), Some(above)) => Ok((above.to_path_buf(), name.into())),
        _ => Err(parent()),
    }
}

/// The repository root the run state `name` in `above` stands below, as
/// its layout names it ([`RUN_STATE_ANCHORS`]), and the names from that root down to
/// `above`: a library's `.forge` stands in its root, an adopter's `state`
/// in the root's `.brokkr`. A run state at no layout position is rooted at
/// its own parent, so only the run state and its roots are looked at.
fn rooted(above: &Path, name: &OsStr) -> (PathBuf, Vec<OsString>) {
    let state = above.join(name);
    match layout_of(&state) {
        Some((root, anchor)) => {
            let between = anchor[..anchor.len() - 1].iter().map(OsString::from);
            (root.to_path_buf(), between.collect())
        }
        None => (above.to_path_buf(), Vec::new()),
    }
}

/// The repository root `state` stands below and the layout's anchor names
/// it ends with ([`RUN_STATE_ANCHORS`]), where it is a run state's anchor
/// by its names: the one reading of a layout position, which placement's
/// rooting and the temporary directory's admission share (#1091 ar13, M1).
pub(super) fn layout_of(state: &Path) -> Option<(&Path, &'static [&'static str])> {
    RUN_STATE_ANCHORS.into_iter().find_map(|anchor| {
        let tail = state.iter().rev().take(anchor.len());
        let at = tail.eq(anchor.iter().rev().map(OsStr::new));
        let root = state.ancestors().nth(anchor.len())?;
        at.then_some((root, anchor))
    })
}

/// `name` in `at`, opened as a directory without following a link: `None`
/// where nothing stands there, `LOOP` for a link, `NOTDIR` for anything
/// else that is no directory.
pub(super) fn descended(at: BorrowedFd<'_>, name: &OsStr) -> Result<Option<OwnedFd>, Errno> {
    use rustix::fs::FileType;
    match rustix::fs::statat(at, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(errno),
        Ok(found) => match FileType::from_raw_mode(found.st_mode) {
            FileType::Directory => {}
            FileType::Symlink => return Err(Errno::LOOP),
            _ => return Err(Errno::NOTDIR),
        },
    }
    let flags = DESCEND | OFlags::NOFOLLOW;
    rustix::fs::openat(at, name, flags, Mode::empty()).map(Some)
}

/// The run state `name` in its held parent `at`, at `state`, and its two
/// seat scratch roots, each looked at where it stands, following no link:
/// a link at any refuses ([`Misplaced::Linked`]). What is absent is the
/// walk's to make, and what is no directory its to refuse.
fn anchored(at: BorrowedFd<'_>, name: &OsStr, state: &Path, named: &Path) -> Result<(), Misplaced> {
    let held = match descended(at, name) {
        Ok(Some(held)) => held,
        Ok(None) | Err(Errno::NOTDIR) => return Ok(()),
        Err(errno) => return Err(refused(named, state, errno)),
    };
    for root in [SESSIONS, SEAT_SCRATCH] {
        let found = rustix::fs::statat(&held, root, rustix::fs::AtFlags::SYMLINK_NOFOLLOW);
        if found.is_ok_and(|found| {
            rustix::fs::FileType::from_raw_mode(found.st_mode) == rustix::fs::FileType::Symlink
        }) {
            return Err(refused(named, &state.join(root), Errno::LOOP));
        }
    }
    Ok(())
}

/// The refusal for the run state `named`, met at `at` with `errno`: a link
/// there is [`Misplaced::Linked`]; anything else does not resolve.
pub(super) fn refused(named: &Path, at: &Path, errno: Errno) -> Misplaced {
    match errno {
        Errno::LOOP => Misplaced::Linked {
            state: named.to_path_buf(),
            at: at.to_path_buf(),
        },
        _ => Misplaced::Unresolved {
            path: named.to_path_buf(),
            cause: format!("{}: {}", at.display(), said(errno)),
        },
    }
}

/// The refusal for `path`, whose ancestor does not resolve.
pub(super) fn unresolved(path: &Path, cause: std::io::Error) -> Misplaced {
    Misplaced::Unresolved {
        path: path.to_path_buf(),
        cause: cause.to_string(),
    }
}

/// The device and inode `path` resolves to.
pub(super) fn identity(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let found = std::fs::metadata(path)?;
    Ok((found.dev(), found.ino()))
}

/// `path` resolved, refusals naming `named`: its longest existing ancestor
/// (a link there counts as existing) opened, and named as the open holds
/// it ([`opened_at`]), and the rest as names below it. A rest that names `..` refuses
/// ([`Misplaced::Parent`]), and an ancestor that does not resolve or cannot
/// be opened as a directory refuses ([`Misplaced::Unresolved`]). The
/// trusted root of a run state's chain, and a temporary directory a server
/// box's identity tree is placed in (#1091 ar9, Q5), are held so.
pub(super) fn resolved(path: &Path, named: &Path) -> Result<Reached, Misplaced> {
    let absolute = std::path::absolute(path).map_err(|cause| unresolved(named, cause))?;
    // The root always stands, so the search always ends.
    let standing = (absolute.ancestors())
        .find(|at| at.symlink_metadata().is_ok())
        .unwrap_or(Path::new("/"));
    let rest = absolute.strip_prefix(standing).unwrap_or(Path::new(""));
    let names = rest.components().map(|component| match component {
        Component::Normal(name) => Ok(name.to_os_string()),
        _ => Err(Misplaced::Parent {
            path: named.to_path_buf(),
        }),
    });
    let names = names.collect::<Result<_, _>>()?;
    let (held, canonical) = opened_at(standing).map_err(|cause| unresolved(named, cause))?;
    Ok((held, canonical, names))
}

/// A test's step handed a path.
#[cfg(all(test, target_os = "linux"))]
type Step = Box<dyn FnOnce(&Path)>;

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    /// A test's step before the longest existing ancestor is opened, handed
    /// its path: the window where a judgement made on a resolution taken
    /// before the open would judge another directory than the one held
    /// (#1091 ar7; ar10, P3).
    pub(in crate::hands) static OPENING: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
    /// A test's step once the open is named, before that name is held to
    /// it, handed the name.
    pub(in crate::hands) static NAMED: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
}

/// The ancestor `standing` opened, and where the directory that open holds
/// stands, as the kernel names the descriptor (#1091 ar10, P3): one open,
/// the kernel's own resolution, and every judgement of the placement made
/// on the path of what that open holds, never on a resolution taken before
/// it. The path is held to the descriptor by device and inode, so a
/// directory moved or removed since the open refuses.
#[cfg(target_os = "linux")]
fn opened_at(standing: &Path) -> std::io::Result<(OwnedFd, PathBuf)> {
    use std::os::fd::AsRawFd;
    #[cfg(test)]
    if let Some(step) = OPENING.with_borrow_mut(Option::take) {
        step(standing);
    }
    let held = rustix::fs::open(standing, DESCEND, Mode::empty()).map_err(said)?;
    let named = std::fs::read_link(format!("/proc/self/fd/{}", held.as_raw_fd()))?;
    #[cfg(test)]
    if let Some(step) = NAMED.with_borrow_mut(Option::take) {
        step(&named);
    }
    let object = super::held::object(&held)?;
    match identity(&named) {
        Ok(found) if found == object => Ok((held, named)),
        _ => Err(said(Errno::NOENT)),
    }
}

/// Elsewhere the ancestor is resolved, then opened from `/` one name at a
/// time without following a link (#1091 ar7, B1): the macOS slice's to
/// make descriptor-first, with the Seatbelt box (#1091 ar8, T2).
#[cfg(not(target_os = "linux"))]
fn opened_at(standing: &Path) -> std::io::Result<(OwnedFd, PathBuf)> {
    let canonical = std::fs::canonicalize(standing)?;
    Ok((opened(&canonical)?, canonical))
}

/// `canonical`, the ancestor as it resolved, opened from `/` one name at a
/// time, each in the descriptor of the one above and without following a
/// link (#1091 ar7, B1): a link or anything not a directory put at any of
/// its names since it resolved refuses, and the descriptor returned is the
/// directory those names reach now.
#[cfg(not(target_os = "linux"))]
fn opened(canonical: &Path) -> std::io::Result<OwnedFd> {
    let mut held = rustix::fs::open("/", DESCEND, Mode::empty()).map_err(said)?;
    for component in canonical.components() {
        if let Component::Normal(name) = component {
            let flags = DESCEND | OFlags::NOFOLLOW;
            held = rustix::fs::openat(&held, name, flags, Mode::empty()).map_err(said)?;
        }
    }
    Ok(held)
}
