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
use std::path::{Path, PathBuf};

use thiserror::Error;

use rustix::io::Errno;

use super::admitted::Unadmitted;
use super::opener::{self, identity, unresolved, RunState};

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
        // what is held, reached by the one opener (#1091 ar13, O1); a
        // temporary directory is held itself, as #1091 ar7 held it, and its
        // session made directly in it.
        let ((held, standing, rest), name) = match kind {
            Kind::State => {
                let state = RunState::of(dir)?;
                (state.reached()?, state.name().to_os_string())
            }
            Kind::Temporary => (opener::resolved(dir, dir)?, OsString::new()),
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
        let refused = match self.kind {
            Kind::State => super::Kept::Unadmitted,
            Kind::Temporary => super::Kept::Untrusted,
        };
        match (self.kind, self.parent()) {
            (_, Ok(None)) => super::Reaped::default(),
            (_, Err(why)) => super::admitted::kept_whole(root, refused(why)),
            (Kind::State, Ok(Some(at))) => {
                super::admitted::reaped(at.as_fd(), &self.state, self.state(), flock)
            }
            (Kind::Temporary, Ok(Some(_))) => super::reaped_beside(root, None, flock),
        }
    }

    /// The run state's parent, or a temporary directory itself, opened
    /// from the held ancestor through the names below it, none followed
    /// through a link ([`opener::descended`]); `None` only where a name is
    /// absent. A held ancestor that cannot be cloned, a want of descriptors
    /// included, or a name that cannot be opened as a directory is the
    /// typed refusal at that name, never absence (#1091 ar13, M4).
    fn parent(&self) -> Result<Option<OwnedFd>, Unadmitted> {
        let mut at = self.standing.clone();
        let unopened = |at: &Path, errno| Unadmitted::Unopened(at.to_path_buf(), errno);
        let errno = |cause: std::io::Error| Errno::from_io_error(&cause).unwrap_or(Errno::IO);
        let mut held = (self.held.try_clone()).map_err(|cause| unopened(&at, errno(cause)))?;
        for name in &self.rest {
            at.push(name);
            match opener::descended(held.as_fd(), name) {
                Ok(Some(below)) => held = below,
                Ok(None) => return Ok(None),
                Err(errno) => return Err(unopened(&at, errno)),
            }
        }
        Ok(Some(held))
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
