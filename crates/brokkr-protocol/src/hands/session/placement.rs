//! Where a box call's session tree may stand (#1091 ar3, ar4): the one
//! placement check, run before any session entry is made, which serve,
//! exec, doctor's probe and every call they make share. The engine's
//! temporary directory is resolved, never compared as spelled, against the
//! Git worktree that contains the box's workdir: outside it, it is
//! admitted; inside it, only beneath a path Git reports ignored in that
//! repository, asked of the caller's asker (brokkr-runtime's
//! `places::git_ignored`, which this crate cannot reach); anything else
//! refuses. No path is admitted by its name. The proof holds the directory
//! it resolved by descriptor and the workdir it proved by identity, so the
//! session is made in the parent it proved and runs no box over another.

use std::ffi::OsString;
use std::fmt::Display;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use thiserror::Error;

/// The proof that a temporary directory is placed where no seat's change
/// can include a session tree made in it, for one workdir: the directory as
/// it resolved, its longest existing ancestor held open, the names below
/// that ancestor not made yet, and the workdir it was proved for, by
/// device and inode. A session is made from the held ancestor by the walk
/// ([`super::Session::placed`]), never by name. Only [`Placement::of`]
/// makes one.
#[derive(Debug)]
pub struct Placement {
    root: PathBuf,
    held: OwnedFd,
    rest: Vec<OsString>,
    workdir: Proved,
    /// The worktree Git named for the workdir (#1091 ar7, B2).
    worktree: Proved,
}

/// The workdir a placement or a placed session was proved for: its path as
/// it resolved, and its device and inode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Proved {
    path: PathBuf,
    object: (u64, u64),
}

/// Why a temporary directory is refused as a session tree's place, before
/// anything is made in it (#1091 ar3), or a placement or a session is
/// refused for the box it was handed (#1091 ar4).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Misplaced {
    /// It, or the worktree, has an existing ancestor that does not
    /// resolve: a dangling link, or one the engine cannot read.
    #[error("hands temporary directory '{}' cannot be resolved: {cause}", path.display())]
    Unresolved { path: PathBuf, cause: String },
    /// What does not stand yet names its way through `..`: where it would
    /// land is not known until it is made, so it is not admitted.
    #[error(
        "hands temporary directory '{}' names its way through '..' below what stands, so where \
         it lands cannot be proved before it is made",
        path.display()
    )]
    Parent { path: PathBuf },
    /// It resolves inside the worktree, beneath no path Git reports
    /// ignored there, so a seat's change could include the session tree.
    #[error(
        "hands temporary directory '{}' resolves inside the worktree '{}' beneath no path Git \
         ignores there, where a seat's change could include a session tree; give the engine a \
         TMPDIR outside the worktree or beneath an ignored path",
        root.display(),
        workdir.display()
    )]
    Unignored { root: PathBuf, workdir: PathBuf },
    /// It resolves inside the worktree, and Git could not say whether it
    /// is ignored there.
    #[error(
        "hands temporary directory '{}' resolves inside the worktree '{}', and Git could not say \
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
}

impl Placement {
    /// Prove where a session tree under the temporary directory `tmp` may
    /// stand for a box over `workdir`, inside the Git worktree that
    /// contains it as Git itself answers from the workdir (`git rev-parse
    /// --show-toplevel`, #1091 ar7, B2); no caller names it, and the proof
    /// binds it by device and inode. The temporary directory is resolved by
    /// canonicalizing its longest existing ancestor and appending the rest
    /// as names; a rest naming `..`, or an ancestor that does not resolve or
    /// cannot be opened as a directory, refuses. Resolved outside the
    /// worktree, it is admitted. Inside, it is admitted only where `ignored`
    /// answers that Git ignores its path relative to the worktree, asked as
    /// the directory it will be (a trailing `/`), in the resolved worktree;
    /// any other answer refuses.
    pub fn of<E: Display>(
        tmp: &Path,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
    ) -> Result<Placement, Misplaced> {
        let (standing, rest) = resolved(tmp)?;
        #[cfg(test)]
        if let Some(step) = RESOLVED.with_borrow_mut(Option::take) {
            step(&standing);
        }
        // Held before it is judged (#1091 ar7, B1): what is judged is the
        // directory this descriptor reached, by the names it was reached by,
        // no link among them, and what the session is made in.
        let held = opened(&standing).map_err(|cause| unresolved(tmp, cause))?;
        let root = rest.iter().fold(standing.clone(), |at, name| at.join(name));
        let workdir = Proved::of(workdir)?;
        let worktree = Proved::of(&worktree_of(&workdir.path)?)?;
        if let Ok(rel) = root.strip_prefix(&worktree.path) {
            beneath_ignored(&root, rel, &worktree.path, ignored)?;
        }
        Ok(Placement {
            root,
            held,
            rest,
            workdir,
            worktree,
        })
    }

    /// The temporary directory as it resolved.
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// Its longest existing ancestor as it was resolved, held open, and the
    /// names below it, which the session's walk makes or enters.
    pub(super) fn held(&self) -> (BorrowedFd<'_>, &[OsString]) {
        (self.held.as_fd(), &self.rest)
    }

    /// The workdir it was proved for.
    pub(super) fn proved(&self) -> &Proved {
        &self.workdir
    }

    /// This placement, for a box over `workdir`: the workdir it was proved
    /// for, by device and inode, or refused ([`Misplaced::Elsewhere`]); and
    /// the worktree it proved against still Git's answer for that workdir,
    /// by device and inode, or refused ([`Misplaced::Rerooted`], #1091 ar7).
    pub fn proves(&self, workdir: &Path) -> Result<(), Misplaced> {
        self.workdir.proves(workdir)?;
        let now = worktree_of(&self.workdir.path)?;
        match identity(&now) {
            Ok(object) if object == self.worktree.object => Ok(()),
            _ => Err(Misplaced::Rerooted {
                proved: self.worktree.path.clone(),
                worktree: now,
            }),
        }
    }
}

/// The Git worktree that contains `workdir`, as Git answers it
/// ([`crate::hands::git::toplevel`]): the workdir itself where no
/// repository holds it, refused in Git's words where one stands and Git
/// cannot name it ([`Misplaced::Ungitted`]).
fn worktree_of(workdir: &Path) -> Result<PathBuf, Misplaced> {
    match crate::hands::git::toplevel(workdir) {
        Ok(found) => Ok(found.unwrap_or_else(|| workdir.to_path_buf())),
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
#[cfg(test)]
type Step = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    /// A test's step between the resolution of the longest existing
    /// ancestor and its open, handed its resolved path: the window where an
    /// open by name would reach whatever was put there since (#1091 ar7).
    pub(in crate::hands) static RESOLVED: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
}

/// `canonical`, the ancestor as it resolved, opened from `/` one name at a
/// time, each in the descriptor of the one above and without following a
/// link (#1091 ar7, B1): a link or anything not a directory put at any of
/// its names since it resolved refuses, and the descriptor returned is the
/// directory those names reach now.
fn opened(canonical: &Path) -> std::io::Result<OwnedFd> {
    let mut held = rustix::fs::open("/", super::DESCEND, Mode::empty()).map_err(super::said)?;
    for component in canonical.components() {
        if let Component::Normal(name) = component {
            let flags = super::DESCEND | OFlags::NOFOLLOW;
            held = rustix::fs::openat(&held, name, flags, Mode::empty()).map_err(super::said)?;
        }
    }
    Ok(held)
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

/// `path` resolved: its longest existing ancestor (a link there counts as
/// existing) canonicalized, and the rest as names below it. A rest that
/// names `..` refuses ([`Misplaced::Parent`]), and an ancestor that does
/// not resolve refuses ([`Misplaced::Unresolved`]).
fn resolved(path: &Path) -> Result<(PathBuf, Vec<OsString>), Misplaced> {
    let absolute = std::path::absolute(path).map_err(|cause| unresolved(path, cause))?;
    // The root always stands, so the search always ends.
    let standing = (absolute.ancestors())
        .find(|at| at.symlink_metadata().is_ok())
        .unwrap_or(Path::new("/"));
    let canonical = std::fs::canonicalize(standing).map_err(|cause| unresolved(path, cause))?;
    let rest = absolute.strip_prefix(standing).unwrap_or(Path::new(""));
    let names = rest.components().map(|component| match component {
        Component::Normal(name) => Ok(name.to_os_string()),
        _ => Err(Misplaced::Parent {
            path: path.to_path_buf(),
        }),
    });
    Ok((canonical, names.collect::<Result<_, _>>()?))
}
