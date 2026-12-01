//! The one opener of a run state's folders in a worktree (#1091 ar13, O1):
//! its anchor, the library's `.forge` or an adopter's `.brokkr/state`, and
//! every component from the repository's root down to it. A run state's
//! `hands` and `scratch` stand under the engine's protected per-user root
//! now (#1091 ar14, W2), so what reaches a worktree here is: the listing
//! of the trees at the old layout positions ([`legacy_trees`], #1091 ar15,
//! H1), which the sweep and doctor show and nothing counts or removes; the
//! by-path anchor a test seam names ([`RunState::anchor`]); the engine's
//! temporary directory, reached from `/` ([`unlinked_from_root`]); and a
//! server box's identity tree's directory ([`resolved`]). From the
//! repository's root down, each component is opened in the descriptor
//! above it with `openat` and made with `mkdirat`, never through a link: a
//! link at any refuses ([`Misplaced::Linked`]), or is listed as linked.
//! crates/brokkr-cli's `machine_proof` holds every other open or make in
//! the hands, sweep and doctor sources to its listed reason (O2). Split
//! from `placement.rs` so that file stays within its ceiling (decision
//! 0071 ruling 4).

use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use thiserror::Error;

use super::placement::{Misplaced, RUN_STATE_ANCHORS, SEAT_SCRATCH, SESSIONS};
use super::{said, Anchor, DESCEND};

/// A run state as its layout names it (#1091 ar13, O1): the repository's
/// root, trusted as named, the names from it down to the run state's
/// parent, and the run state's own name. A run state at a layout position
/// ([`RUN_STATE_ANCHORS`]) is rooted at its repository's root; one at none,
/// which no production caller names (brokkr-runtime's `places::run_local`
/// names only the layouts), is rooted at its own parent, so only the run
/// state itself is entered below what is trusted. Only [`RunState::of`]
/// makes one, and every folder of a run state is opened from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RunState {
    path: PathBuf,
    root: PathBuf,
    between: Vec<OsString>,
    name: OsString,
}

/// Why a run state's anchor could not be opened for a walk: it would be
/// reached through a link, or does not resolve ([`Misplaced`]), or a
/// directory of its chain could not be made or entered.
#[derive(Debug, Error)]
pub(super) enum Unanchored {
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
    pub(super) fn of(state: &Path) -> Result<RunState, Misplaced> {
        let (above, name) = parted(state)?;
        let (root, between) = rooted(&above, &name);
        Ok(RunState {
            path: above.join(&name),
            root,
            between,
            name,
        })
    }

    /// The run state entered as a walk's anchor, for the unboxed seat
    /// scratch (#1091 ar13, O1): its chain reached from the repository's
    /// root following no link ([`RunState::chain`]), each name not
    /// standing yet made there at 0700 by the walk, which follows none
    /// either, and the run state made or entered and checked as every
    /// anchor is ([`Anchor`]). The anchor's last look before a spawn
    /// reaches it the same way again ([`RunState::looked_now`]).
    pub(super) fn anchor(&self) -> Result<Anchor, Unanchored> {
        let (held, standing, rest) = self.chain()?;
        let parent = super::walk::parents(held.as_fd(), &standing, &rest)?;
        // A link at the run state's own name is `Linked` too (#1091 ar14,
        // M5), never the walk's untyped refusal.
        if let Err(Errno::LOOP) = descended(parent.as_fd(), &self.name) {
            return Err(refused(&self.path, &self.path, Errno::LOOP).into());
        }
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

    /// The run state's parent, held, reached by [`RunState::chain`]: what
    /// an anchor's last look enters the run state from. `None` where a
    /// name on the chain is absent.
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
/// absent. A link at any refuses, as the name it stands at and `ELOOP`,
/// but for one of macOS's own links in `/`, which that host passes
/// (`system_link`, #1504), every name still reported as `path` spells it;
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
    let mut held = rustix::fs::open("/", DESCEND, Mode::empty()).map_err(at_err(&at))?;
    for component in up.components() {
        let part = match component {
            Component::RootDir => continue,
            Component::Normal(part) => part,
            _ => return Err(invalid()),
        };
        at.push(part);
        let below = descended(held.as_fd(), part);
        #[cfg(target_os = "macos")]
        let below = below.or_else(|errno| passed((held.as_fd(), &at), part, errno));
        match below.map_err(at_err(&at))? {
            Some(below) => held = below,
            None => return Ok(None),
        }
    }
    Ok(Some((held, name.to_os_string())))
}

/// Build the `(PathBuf, Errno)` error mapper shared by `unlinked_from_root`.
fn at_err(at: &Path) -> impl FnOnce(Errno) -> (PathBuf, Errno) + '_ {
    move |errno| (at.to_path_buf(), errno)
}

/// A link met on the way to the temporary directory, as observed without
/// following it: what [`system_link`] judges.
#[cfg(any(test, target_os = "macos"))]
#[derive(Debug, Clone, Copy)]
pub(super) struct Met<'a> {
    /// The directory it stands in.
    pub(super) holder: &'a Path,
    /// Its owner's uid.
    pub(super) owner: u32,
    /// Its holder's owner's uid.
    pub(super) holder_owner: u32,
    /// Its holder's permission bits.
    pub(super) holder_mode: u32,
    /// Its target's bytes.
    pub(super) target: &'a [u8],
    /// Its own name.
    pub(super) name: &'a OsStr,
}

/// Whether `link` is a system link as macOS ships `/var`, `/tmp` and `/etc`
/// (#1504; decision 0043's addendum): it stands directly in `/`, root owns
/// it and `/`, neither group nor other may write `/`, and it reads exactly
/// `private/` and its own name. So only root can have made it, and only root
/// can replace it.
#[cfg(any(test, target_os = "macos"))]
pub(super) fn system_link(link: &Met<'_>) -> bool {
    use std::os::unix::ffi::OsStrExt;
    link.holder == Path::new("/")
        && link.owner == 0
        && link.holder_owner == 0
        && link.holder_mode & 0o022 == 0
        && link.target.strip_prefix(b"private/") == Some(link.name.as_bytes())
}

/// The walk's step where `name`, at `at` in the directory `holder` holds,
/// refused with `errno`: for a link [`system_link`] admits, the directory
/// `private/<name>` it stands for, `private` and then `name` each entered
/// from `holder` by [`descended`], never through the link. Anything else
/// refuses as it did.
#[cfg(target_os = "macos")]
fn passed(
    (holder, at): (BorrowedFd<'_>, &Path),
    name: &OsStr,
    errno: Errno,
) -> Result<Option<OwnedFd>, Errno> {
    let (Errno::LOOP, Some(above)) = (errno, at.parent()) else {
        return Err(errno);
    };
    let holding = rustix::fs::fstat(holder)?;
    let link = rustix::fs::statat(holder, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)?;
    let target = rustix::fs::readlinkat(holder, name, Vec::new())?;
    let met = Met {
        holder: above,
        owner: link.st_uid,
        holder_owner: holding.st_uid,
        holder_mode: super::unprivate::mode(&holding),
        target: target.as_bytes(),
        name,
    };
    if !system_link(&met) {
        return Err(errno);
    }
    match descended(holder, OsStr::new("private"))? {
        Some(private) => descended(private.as_fd(), name),
        None => Ok(None),
    }
}

/// What stands at one of a run state's old layout positions in its
/// worktree (#1091 ar15, H1): the engine never counts, removes or reads
/// through a tree there, and lists it for the operator to remove by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Legacy {
    /// A directory stands at the run state's `hands` or `scratch`.
    Standing(PathBuf),
    /// A link stands at this component, from the repository's root down:
    /// nothing through it is read.
    Linked(PathBuf),
    /// This component could not be observed, with the kernel's errno.
    Unread(PathBuf, Errno),
}

/// The trees at the old layout positions of the run state `state`, its
/// `hands` and `scratch` in a library's `.forge` or an adopter's
/// `.brokkr/state`, listed read-only (#1091 ar15, H1). No component is
/// opened by path or through a link: what stands above the repository's
/// root is trusted as named (#1091 ar8, T1) and opened, the root opened in
/// it following no link, and each component from it down to the run state
/// in the one above, following none; the trees themselves are only
/// observed, never opened. A link at any component is listed as linked,
/// and nothing below it is read. A run state at no layout position, or one
/// a name of whose chain is absent or no directory, lists nothing.
pub fn legacy_trees(state: &Path) -> Vec<Legacy> {
    let Some((root, anchor)) = layout_of(state) else {
        return Vec::new();
    };
    let (Some(above), Some(name)) = (root.parent(), root.file_name()) else {
        return Vec::new();
    };
    let mut held = match rustix::fs::open(above, DESCEND, Mode::empty()) {
        Ok(held) => held,
        Err(errno) => return vec![Legacy::Unread(above.to_path_buf(), errno)],
    };
    let mut at = above.to_path_buf();
    for part in std::iter::once(name).chain(anchor.iter().map(OsStr::new)) {
        at.push(part);
        match descended(held.as_fd(), part) {
            Ok(Some(below)) => held = below,
            Ok(None) | Err(Errno::NOTDIR) => return Vec::new(),
            Err(Errno::LOOP) => return vec![Legacy::Linked(at)],
            Err(errno) => return vec![Legacy::Unread(at, errno)],
        }
    }
    let trees = [SESSIONS, SEAT_SCRATCH].into_iter();
    trees
        .filter_map(|tree| observed(held.as_fd(), &at, tree))
        .collect()
}

/// Whether `root`, a seat_trees row's root, is a seat scratch root at an
/// old layout position, `scratch` in a library's `.forge` or an adopter's
/// `.brokkr/state`, by its names alone (#1091 ar15, H1): nothing is opened.
/// The sweep keeps and lists every tree such a row names.
pub fn legacy_seat_root(root: &Path) -> bool {
    let laid = |state: &Path| layout_of(state).is_some();
    root.file_name() == Some(OsStr::new(SEAT_SCRATCH)) && root.parent().is_some_and(laid)
}

/// The tree `name` in the run state `held` holds, at `state`, observed
/// following no link and never opened.
fn observed(held: BorrowedFd<'_>, state: &Path, name: &str) -> Option<Legacy> {
    use rustix::fs::FileType;
    let at = state.join(name);
    match rustix::fs::statat(held, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
        Ok(found) => match FileType::from_raw_mode(found.st_mode) {
            FileType::Directory => Some(Legacy::Standing(at)),
            FileType::Symlink => Some(Legacy::Linked(at)),
            _ => None,
        },
        Err(Errno::NOENT) => None,
        Err(errno) => Some(Legacy::Unread(at, errno)),
    }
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
pub(crate) fn layout_of(state: &Path) -> Option<(&Path, &'static [&'static str])> {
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
