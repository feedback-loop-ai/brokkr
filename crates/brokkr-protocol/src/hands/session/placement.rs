//! Where a box call's session tree may stand (#1091 ar3, ar4, ar8): the
//! one placement check, run before any session entry is made, which serve,
//! exec, doctor's probe and every call they make share. Every session tree
//! stands in one place, below the engine's run-state anchor, whatever the
//! engine's `TMPDIR` (#1091 ar8, P1): `<state>/hands`, the library's
//! `.forge` or an adopter's `.brokkr/state` as `state`, which the engine
//! owns and every workspace box masks ([`SESSIONS`]). The
//! run state is resolved, never compared as spelled, against the Git
//! worktree that contains the box's workdir: outside it, it is admitted;
//! inside it, only beneath a path Git reports ignored in that repository,
//! asked of the caller's asker (brokkr-runtime's `places::git_ignored`,
//! which this crate cannot reach); anything else refuses. No path is
//! admitted by its name. The proof holds the directory it resolved by
//! descriptor and the workdir it proved by identity, so the session is
//! made in the parent it proved and runs no box over another.

use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::Mode;
use thiserror::Error;

/// The proof that a run state's session root is placed where no seat's
/// change can include a session tree made in it, for one workdir: the
/// root as it resolved, the longest existing ancestor of the run state's
/// parent held open and the names below it not made yet, the run state's
/// own name, and the workdir it was proved for, by device and inode. A
/// session is made from the held ancestor by the walk, the run state
/// entered as its anchor ([`super::Session::placed`]), never by name. Only
/// [`Placement::of`] makes one.
#[derive(Debug)]
pub struct Placement {
    root: PathBuf,
    held: OwnedFd,
    standing: PathBuf,
    rest: Vec<OsString>,
    state: OsString,
    workdir: Proved,
    /// The worktree Git named for the workdir (#1091 ar7, B2), and whether
    /// a repository holds it at all (#1091 ar8).
    worktree: (Proved, bool),
    /// Where the session's tree is made: below a run state, or in a
    /// temporary directory as before #1091 ar8 ([`Placement::temporary`]).
    kind: Kind,
}

/// What a placement's directory is to the session made under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// A run state: entered as the walk's anchor, checked and narrowed,
    /// its [`SEAT_SCRATCH`] and [`SESSIONS`] made or narrowed to 0700, and
    /// the tree made in its session root (#1091 ar8, P1).
    State,
    /// The engine's temporary directory, held itself as #1091 ar7 held it
    /// and the tree made in it: a server box's identity tree, which the broker's sealed
    /// sources pin there (#1091 ar8: its move below a run state is blocked
    /// outside this unit).
    Temporary,
}

/// The workdir a placement or a placed session was proved for: its path as
/// it resolved, and its device and inode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Proved {
    path: PathBuf,
    object: (u64, u64),
}

/// What a placed session keeps of its placement (#1091 ar10, M1): the
/// workdir it was proved for and, where it was placed below a run state,
/// that run state as the placement resolved it, the one place every box in
/// the session takes its masks from ([`crate::hands::sealed::Masked::of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(super) workdir: Proved,
    state: Option<PathBuf>,
}

impl Placed {
    /// The run state the session was placed in, as its placement resolved
    /// it: `None` for a session made in a temporary directory.
    pub(crate) fn state(&self) -> Option<&Path> {
        self.state.as_deref()
    }
}

/// Why a temporary directory is refused as a session tree's place, before
/// anything is made in it (#1091 ar3), or a placement or a session is
/// refused for the box it was handed (#1091 ar4).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Misplaced {
    /// It, or the worktree, has an existing ancestor that does not
    /// resolve: a dangling link, or one the engine cannot read.
    #[error("hands run state '{}' cannot be resolved: {cause}", path.display())]
    Unresolved { path: PathBuf, cause: String },
    /// What does not stand yet names its way through `..`: where it would
    /// land is not known until it is made, so it is not admitted.
    #[error(
        "hands run state '{}' names its way through '..' below what stands, so where \
         it lands cannot be proved before it is made",
        path.display()
    )]
    Parent { path: PathBuf },
    /// It resolves inside the worktree, beneath no path Git reports
    /// ignored there, so a seat's change could include the session tree.
    #[error(
        "hands session root '{}' resolves inside the worktree '{}' beneath no path Git ignores \
         there, where a seat's change could include a session tree; keep the engine's run state \
         outside the worktree or beneath an ignored path",
        root.display(),
        workdir.display()
    )]
    Unignored { root: PathBuf, workdir: PathBuf },
    /// It resolves inside the worktree, and Git could not say whether it
    /// is ignored there.
    #[error(
        "hands session root '{}' resolves inside the worktree '{}', and Git could not say \
         whether it is ignored there: {detail}",
        root.display(),
        workdir.display()
    )]
    Unasked {
        root: PathBuf,
        workdir: PathBuf,
        detail: String,
    },
    /// The placement, or the session made under it, was proved for
    /// another workdir than the box it is handed (#1091 ar4).
    #[error(
        "hands placement was proved for the workdir '{}', not for '{}'; no box runs over a \
         workdir its session's placement did not prove",
        proved.display(),
        workdir.display()
    )]
    Elsewhere { proved: PathBuf, workdir: PathBuf },
    /// A box call was handed a session made without a placement proof
    /// (#1091 ar4).
    #[error(
        "hands session '{}' was made without a placement proof, so no box call runs in it",
        session.display()
    )]
    Unplaced { session: PathBuf },
    /// A `.git` entry stands at the workdir or above it, and Git could not
    /// name the worktree that contains it (#1091 ar7, B2).
    #[error(
        "hands workdir '{}' stands in a Git checkout, and Git could not name its worktree: \
         {detail}",
        workdir.display()
    )]
    Ungitted { workdir: PathBuf, detail: String },
    /// The worktree a placement proved against is no longer the one Git
    /// names for its workdir (#1091 ar7, B2).
    #[error(
        "hands placement was proved against the worktree '{}', but Git now names '{}' for its \
         workdir; no box runs on a placement whose worktree is not its workdir's",
        proved.display(),
        worktree.display()
    )]
    Rerooted { proved: PathBuf, worktree: PathBuf },
    /// The artifact root a box was handed is not `artifacts` in a run
    /// state, the one place its sessions are anchored (#1091 ar8, P1).
    #[error(
        "hands artifact root '{}' is not the '{ARTIFACTS}' directory of a run state, so no run \
         state anchors the box's session tree",
        artifacts.display()
    )]
    Unanchored { artifacts: PathBuf },
    /// A link stands between the run state's repository root and its
    /// anchor, at the anchor, or at one of its seat scratch roots: no run
    /// state is placed through one, so its sessions and seat scratch stand
    /// only where it is named (#1091 ar12, H1).
    #[error(
        "hands run state '{}' would be placed through '{}', which is a link; no run state is \
         placed through one, so its sessions and seat scratch stand only where it is named",
        state.display(),
        at.display()
    )]
    Linked { state: PathBuf, at: PathBuf },
}

/// The run-state anchors, as the layouts name them from the repository's
/// root down: a library's `.forge`, and an adopter's `.brokkr/state`
/// (decision 0083). brokkr-runtime's `places::LIBRARY_STATE`, `FOLDER` and
/// `STATE`, which this crate cannot reach: copies held to their sources by
/// brokkr-runtime's `seat_tree` parity test (0071 ruling 5; #1091 ar12,
/// L1), which is this item's consumer outside the crate.
pub const RUN_STATE_ANCHORS: [&[&str]; 2] = [&[".forge"], &[".brokkr", "state"]];

/// The run state's directory every box call's session tree stands in
/// (#1091 ar8, P1), whatever the engine's `TMPDIR`: engine-owned and 0700,
/// and masked from every workspace box.
pub(crate) const SESSIONS: &str = "hands";

/// The run state's directory the unboxed seat trees stand in, brokkr-
/// runtime's `engine::SEAT_SCRATCH`, which this crate cannot reach: a copy
/// held to its source by brokkr-runtime's `seat_tree` tests (0071 ruling
/// 5). Every workspace box masks it beside [`SESSIONS`] (#1091 ar8, P1).
pub const SEAT_SCRATCH: &str = "scratch";

/// The artifact root's name in the run state (decision 0083), which the
/// engine's `engine::boxed::artifact_root` makes and hands every box.
const ARTIFACTS: &str = "artifacts";

/// The run state the artifact root `artifacts` stands in: its parent, where
/// it is the run state's [`ARTIFACTS`] directory, as the engine hands every
/// box ([`Misplaced::Unanchored`] otherwise). A box's session is anchored
/// there (#1091 ar8, P1).
pub fn run_state(artifacts: &Path) -> Result<&Path, Misplaced> {
    let unanchored = || Misplaced::Unanchored {
        artifacts: artifacts.to_path_buf(),
    };
    match (artifacts.file_name(), artifacts.parent()) {
        (Some(name), Some(state)) if name == ARTIFACTS && artifacts.is_absolute() => Ok(state),
        _ => Err(unanchored()),
    }
}

impl Placement {
    /// Prove where a session tree below the run state `state` may stand
    /// for a box over `workdir`, inside the Git worktree that contains it
    /// as Git itself answers from the workdir (`git rev-parse
    /// --show-toplevel`, #1091 ar7, B2); no caller names it, and the proof
    /// binds it by device and inode. The session root is `state`'s
    /// [`SESSIONS`], whatever the engine's `TMPDIR` (#1091
    /// ar8, P1). The run state's parent is resolved by opening its longest
    /// existing ancestor and judging where what that open holds stands
    /// (#1091 ar10, P3), and the rest is appended as names; a rest
    /// naming `..`, or an ancestor that does not resolve or cannot be opened
    /// as a directory, refuses. Resolved outside the worktree, it is
    /// admitted. Inside, it is admitted only where `ignored` answers that
    /// Git ignores the session root relative to the worktree, asked as the
    /// directory it will be (a trailing `/`), in the resolved worktree; any
    /// other answer refuses. Nothing is made.
    pub fn of<E: Display>(
        state: &Path,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
    ) -> Result<Placement, Misplaced> {
        Placement::proved_as(state, workdir, ignored, Kind::State)
    }

    /// The one check [`Placement::of`] and [`Placement::temporary`] share,
    /// the root Git is asked of `dir`'s session root or `dir` itself, as
    /// `kind` says.
    fn proved_as<E: Display>(
        dir: &Path,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
        kind: Kind,
    ) -> Result<Placement, Misplaced> {
        // A run state is entered as the walk's anchor, so its parent is
        // what is held; a temporary directory is held itself, as #1091 ar7
        // held it, and its session made directly in it.
        let (above, name) = match kind {
            Kind::State => parted(dir)?,
            Kind::Temporary => (dir.to_path_buf(), OsString::new()),
        };
        let (held, standing, rest) = match kind {
            Kind::State => unlinked(&above, &name, dir)?,
            Kind::Temporary => resolved(&above, dir)?,
        };
        let at = rest.iter().fold(standing.clone(), |at, part| at.join(part));
        let root = match kind {
            Kind::State => at.join(&name).join(SESSIONS),
            Kind::Temporary => at,
        };
        let workdir = Proved::of(workdir)?;
        let (named, gitted) = worktree_of(&workdir.path)?;
        let worktree = Proved::of(&named)?;
        // A workdir no repository holds has no change set: nothing a tree
        // in it could be included in (#1091 ar8, P1).
        if let (Ok(rel), true) = (root.strip_prefix(&worktree.path), gitted) {
            beneath_ignored(&root, rel, &worktree.path, ignored)?;
        }
        Ok(Placement {
            root,
            held,
            standing,
            rest,
            state: name,
            workdir,
            worktree: (worktree, gitted),
            kind,
        })
    }

    /// Prove where a session tree made directly in the temporary directory
    /// `tmp` may stand for a box over `workdir`, by [`Placement::of`]'s one
    /// check, `tmp` itself the root Git is asked of: the server box's
    /// identity tree, as #1091 ar7 placed it.
    pub(crate) fn temporary<E: Display>(
        tmp: &Path,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
    ) -> Result<Placement, Misplaced> {
        Placement::proved_as(tmp, workdir, ignored, Kind::Temporary)
    }

    /// What its directory is to the session made under it.
    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    /// The session root as it resolved: `<state>/hands`.
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// The run state as it resolved, the session root's parent.
    pub(super) fn state(&self) -> &Path {
        self.root.parent().unwrap_or(&self.root)
    }

    /// The longest existing ancestor of the run state's parent as it was
    /// resolved, held open, its path, the names below it, which the
    /// session's walk makes or enters, and the run state's own name, which
    /// it enters as its anchor.
    pub(super) fn held(&self) -> (BorrowedFd<'_>, &Path, &[OsString], &OsStr) {
        (self.held.as_fd(), &self.standing, &self.rest, &self.state)
    }

    /// Remove every dead owner's session tree in the session root, and keep,
    /// saying why, each one whose lock cannot be probed: the next start's
    /// reap, now that no session stands under `TMPDIR` (#1091 ar8, P1).
    /// Nothing is made; an absent root reaps nothing. The run state is
    /// reached from the ancestor the proof holds, one name at a time and
    /// following no link (#1091 ar10, P3), and its chain is admitted before
    /// anything in it is touched (#1091 ar11, R2): the run state, its
    /// session root and its seat scratch root, each by its descriptor,
    /// owned by the engine's uid, the run state writable by no one else and
    /// each root exactly 0700. A chain the session made next would refuse,
    /// or a link in it, is kept whole and said, every tree in it as it
    /// stood. A temporary directory's placement reaps the directory it
    /// resolved to, admitted as the engine's temporary directory is
    /// (#1091 ar12, H3).
    pub fn reap(&self) -> super::Reaped {
        let (flock, root) = (super::flock, &self.root);
        match (self.kind, self.parent()) {
            (_, None) => super::Reaped::default(),
            (Kind::State, Some(at)) => {
                super::admitted::reaped(at.as_fd(), &self.state, self.state(), flock)
            }
            (Kind::Temporary, Some(_)) => super::reaped_beside(root, None, flock),
        }
    }

    /// The run state's parent, or a temporary directory itself, opened
    /// from the held ancestor through the names below it, none followed
    /// through a link; `None` where any is absent or no directory.
    fn parent(&self) -> Option<OwnedFd> {
        let mut at = self.held.try_clone().ok()?;
        for name in &self.rest {
            let flags = super::DESCEND | rustix::fs::OFlags::NOFOLLOW;
            at = rustix::fs::openat(&at, name, flags, Mode::empty()).ok()?;
        }
        Some(at)
    }

    /// What a session made under it keeps: the workdir it was proved for
    /// and, for a run state, the run state as it resolved (#1091 ar10, M1).
    pub(super) fn placed(&self) -> Placed {
        let state = match self.kind {
            Kind::State => Some(self.state().to_path_buf()),
            Kind::Temporary => None,
        };
        Placed {
            workdir: self.workdir.clone(),
            state,
        }
    }

    /// This placement, for a box over `workdir`: the workdir it was proved
    /// for, by device and inode, or refused ([`Misplaced::Elsewhere`]); and
    /// the worktree it proved against still Git's answer for that workdir,
    /// by device and inode, or refused ([`Misplaced::Rerooted`], #1091 ar7).
    pub fn proves(&self, workdir: &Path) -> Result<(), Misplaced> {
        self.workdir.proves(workdir)?;
        let (proved, gitted) = &self.worktree;
        let (now, named) = worktree_of(&self.workdir.path)?;
        match identity(&now) {
            Ok(object) if object == proved.object && named == *gitted => Ok(()),
            _ => Err(Misplaced::Rerooted {
                proved: proved.path.clone(),
                worktree: now,
            }),
        }
    }
}

/// The Git worktree that contains `workdir`, as Git answers it
/// ([`crate::hands::git::toplevel`]), and whether a repository holds it:
/// the workdir itself, `false`, where none does; refused in Git's words
/// where one stands and Git cannot name it ([`Misplaced::Ungitted`]).
fn worktree_of(workdir: &Path) -> Result<(PathBuf, bool), Misplaced> {
    match crate::hands::git::toplevel(workdir) {
        Ok(Some(found)) => Ok((found, true)),
        Ok(None) => Ok((workdir.to_path_buf(), false)),
        Err(detail) => Err(Misplaced::Ungitted {
            workdir: workdir.to_path_buf(),
            detail,
        }),
    }
}

/// `root`, at `rel` inside `worktree`, admitted only where `ignored`
/// answers that Git ignores it there, asked as the directory it will be.
fn beneath_ignored<E: Display>(
    root: &Path,
    rel: &Path,
    worktree: &Path,
    ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
) -> Result<(), Misplaced> {
    let unignored = || Misplaced::Unignored {
        root: root.to_path_buf(),
        workdir: worktree.to_path_buf(),
    };
    let rel = rel.to_str().ok_or_else(unignored)?;
    match ignored(worktree, &format!("{rel}/")) {
        Ok(true) => Ok(()),
        Ok(false) => Err(unignored()),
        Err(detail) => Err(Misplaced::Unasked {
            detail: detail.to_string(),
            root: root.to_path_buf(),
            workdir: worktree.to_path_buf(),
        }),
    }
}

impl Proved {
    /// `workdir` as it resolves, with its device and inode.
    fn of(workdir: &Path) -> Result<Proved, Misplaced> {
        let path = std::fs::canonicalize(workdir).map_err(|cause| unresolved(workdir, cause))?;
        let object = identity(&path).map_err(|cause| unresolved(workdir, cause))?;
        Ok(Proved { path, object })
    }

    /// Whether `workdir` is the one proved, by device and inode, or the
    /// refusal that names both.
    pub(super) fn proves(&self, workdir: &Path) -> Result<(), Misplaced> {
        let elsewhere = || Misplaced::Elsewhere {
            proved: self.path.clone(),
            workdir: workdir.to_path_buf(),
        };
        match identity(workdir) {
            Ok(object) if object == self.object => Ok(()),
            _ => Err(elsewhere()),
        }
    }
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

/// The device and inode `path` resolves to.
fn identity(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let found = std::fs::metadata(path)?;
    Ok((found.dev(), found.ino()))
}

/// The refusal for `path`, whose ancestor does not resolve.
fn unresolved(path: &Path, cause: std::io::Error) -> Misplaced {
    Misplaced::Unresolved {
        path: path.to_path_buf(),
        cause: cause.to_string(),
    }
}

/// `path` resolved, refusals naming `named`: its longest existing ancestor
/// (a link there counts as existing) opened, and named as the open holds
/// it ([`opened_at`]), and the rest as names below it. A rest that names `..` refuses
/// ([`Misplaced::Parent`]), and an ancestor that does not resolve or cannot
/// be opened as a directory refuses ([`Misplaced::Unresolved`]).
fn resolved(path: &Path, named: &Path) -> Result<(OwnedFd, PathBuf, Vec<OsString>), Misplaced> {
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

/// The run state `name` in `above`, `named` for the words, resolved
/// following no link below its repository's root (#1091 ar12, H1): the
/// root its layout names ([`rooted`]) resolved and held as [`resolved`]
/// holds an ancestor, trusted as named (#1091 ar8, T1); then every name
/// from it down to the run state's parent opened in the descriptor above
/// it without following a link, the first absent one and those below it
/// left for the walk to make, which follows none either; and, where the
/// parent stands, the run state and its seat scratch roots each looked at
/// as they stand at their own names ([`anchored`]). A link anywhere on that
/// chain refuses ([`Misplaced::Linked`]), so the run state's resolved path
/// is always its named path below the root.
fn unlinked(
    above: &Path,
    name: &OsStr,
    named: &Path,
) -> Result<(OwnedFd, PathBuf, Vec<OsString>), Misplaced> {
    let (base, between) = rooted(above, name);
    let (mut held, mut standing, mut rest) = resolved(&base, named)?;
    let mut between = between.into_iter();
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
    if rest.is_empty() {
        anchored(held.as_fd(), name, &standing.join(name), named)?;
    }
    Ok((held, standing, rest))
}

/// The repository root the run state `name` in `above` stands below, as
/// its layout names it ([`RUN_STATE_ANCHORS`]), and the names from that root down to
/// `above`: a library's `.forge` stands in its root, an adopter's `state`
/// in the root's `.brokkr`. A run state at no layout position is rooted at
/// its own parent, so only the run state and its roots are looked at.
fn rooted(above: &Path, name: &OsStr) -> (PathBuf, Vec<OsString>) {
    let state = above.join(name);
    for anchor in RUN_STATE_ANCHORS {
        let tail = state.iter().rev().take(anchor.len());
        let at = tail.eq(anchor.iter().rev().map(OsStr::new));
        if let (true, Some(root)) = (at, state.ancestors().nth(anchor.len())) {
            let between = anchor[..anchor.len() - 1].iter().map(OsString::from);
            return (root.to_path_buf(), between.collect());
        }
    }
    (above.to_path_buf(), Vec::new())
}

/// `name` in `at`, opened as a directory without following a link: `None`
/// where nothing stands there, `LOOP` for a link, `NOTDIR` for anything
/// else that is no directory.
fn descended(at: BorrowedFd<'_>, name: &OsStr) -> Result<Option<OwnedFd>, rustix::io::Errno> {
    use rustix::{fs::FileType, io::Errno};
    match rustix::fs::statat(at, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(errno),
        Ok(found) => match FileType::from_raw_mode(found.st_mode) {
            FileType::Directory => {}
            FileType::Symlink => return Err(Errno::LOOP),
            _ => return Err(Errno::NOTDIR),
        },
    }
    let flags = super::DESCEND | rustix::fs::OFlags::NOFOLLOW;
    rustix::fs::openat(at, name, flags, Mode::empty()).map(Some)
}

/// The run state `name` in its held parent `at`, at `state`, and its two
/// seat scratch roots, each looked at where it stands, following no link:
/// a link at any refuses ([`Misplaced::Linked`]). What is absent is the
/// walk's to make, and what is no directory its to refuse.
fn anchored(at: BorrowedFd<'_>, name: &OsStr, state: &Path, named: &Path) -> Result<(), Misplaced> {
    let held = match descended(at, name) {
        Ok(Some(held)) => held,
        Ok(None) | Err(rustix::io::Errno::NOTDIR) => return Ok(()),
        Err(errno) => return Err(refused(named, state, errno)),
    };
    for root in [SESSIONS, SEAT_SCRATCH] {
        let found = rustix::fs::statat(&held, root, rustix::fs::AtFlags::SYMLINK_NOFOLLOW);
        if found.is_ok_and(|found| {
            rustix::fs::FileType::from_raw_mode(found.st_mode) == rustix::fs::FileType::Symlink
        }) {
            return Err(refused(named, &state.join(root), rustix::io::Errno::LOOP));
        }
    }
    Ok(())
}

/// The refusal for the run state `named`, met at `at` with `errno`: a link
/// there is [`Misplaced::Linked`]; anything else does not resolve.
fn refused(named: &Path, at: &Path, errno: rustix::io::Errno) -> Misplaced {
    match errno {
        rustix::io::Errno::LOOP => Misplaced::Linked {
            state: named.to_path_buf(),
            at: at.to_path_buf(),
        },
        _ => Misplaced::Unresolved {
            path: named.to_path_buf(),
            cause: format!("{}: {}", at.display(), super::said(errno)),
        },
    }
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
    let held = rustix::fs::open(standing, super::DESCEND, Mode::empty()).map_err(super::said)?;
    let named = std::fs::read_link(format!("/proc/self/fd/{}", held.as_raw_fd()))?;
    #[cfg(test)]
    if let Some(step) = NAMED.with_borrow_mut(Option::take) {
        step(&named);
    }
    let object = super::held::object(&held)?;
    match identity(&named) {
        Ok(found) if found == object => Ok((held, named)),
        _ => Err(std::io::Error::from_raw_os_error(
            rustix::io::Errno::NOENT.raw_os_error(),
        )),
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
    let mut held = rustix::fs::open("/", super::DESCEND, Mode::empty()).map_err(super::said)?;
    for component in canonical.components() {
        if let Component::Normal(name) = component {
            let flags = super::DESCEND | rustix::fs::OFlags::NOFOLLOW;
            held = rustix::fs::openat(&held, name, flags, Mode::empty()).map_err(super::said)?;
        }
    }
    Ok(held)
}
