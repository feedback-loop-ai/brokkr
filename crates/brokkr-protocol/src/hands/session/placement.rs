//! Where a box call's session tree may stand (#1091 ar3): the one
//! placement check, run before any session entry is made, which serve,
//! exec and every call they make share. The engine's temporary directory
//! is resolved, never compared as spelled: outside the worktree it is
//! admitted; inside it, only beneath a path Git reports ignored in that
//! repository, asked of the caller's asker (brokkr-runtime's
//! `places::git_ignored`, which this crate cannot reach); anything else
//! refuses. No path is admitted by its name.

use std::fmt::Display;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

/// The proof that a temporary directory is placed where no seat's change
/// can include a session tree made in it: the directory as it resolved,
/// which the session is made under ([`super::Session::placed`]). Only
/// [`Placement::of`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    root: PathBuf,
}

/// Why a temporary directory is refused as a session tree's place, before
/// anything is made in it (#1091 ar3).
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
}

impl Placement {
    /// Prove where a session tree under the temporary directory `tmp` may
    /// stand for a box over `workdir`. Each is resolved by canonicalizing
    /// its longest existing ancestor and appending the rest as names; a
    /// rest naming `..`, or an ancestor that does not resolve, refuses.
    /// Resolved outside the worktree, it is admitted. Inside, it is
    /// admitted only where `ignored` answers that Git ignores its path
    /// relative to the worktree, asked in the resolved worktree; any other
    /// answer refuses.
    pub fn of<E: Display>(
        tmp: &Path,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
    ) -> Result<Placement, Misplaced> {
        let (root, workdir) = (resolved(tmp)?, resolved(workdir)?);
        let Ok(rel) = root.strip_prefix(&workdir) else {
            return Ok(Placement { root });
        };
        let unignored = || Misplaced::Unignored {
            root: root.clone(),
            workdir: workdir.clone(),
        };
        let rel = rel.to_str().ok_or_else(unignored)?;
        match ignored(&workdir, rel) {
            Ok(true) => Ok(Placement { root }),
            Ok(false) => Err(unignored()),
            Err(detail) => Err(Misplaced::Unasked {
                detail: detail.to_string(),
                root,
                workdir,
            }),
        }
    }

    /// The temporary directory as it resolved.
    pub(super) fn root(&self) -> &Path {
        &self.root
    }
}

/// `path` resolved: its longest existing ancestor (a link there counts as
/// existing) canonicalized, and the rest appended as names. A rest that
/// names `..` refuses ([`Misplaced::Parent`]), and an ancestor that does
/// not resolve refuses ([`Misplaced::Unresolved`]).
fn resolved(path: &Path) -> Result<PathBuf, Misplaced> {
    let unresolved = |cause: std::io::Error| Misplaced::Unresolved {
        path: path.to_path_buf(),
        cause: cause.to_string(),
    };
    let absolute = std::path::absolute(path).map_err(unresolved)?;
    // The root always stands, so the search always ends.
    let standing = (absolute.ancestors())
        .find(|at| at.symlink_metadata().is_ok())
        .unwrap_or(Path::new("/"));
    let mut resolved = std::fs::canonicalize(standing).map_err(unresolved)?;
    for component in absolute
        .strip_prefix(standing)
        .unwrap_or(Path::new(""))
        .components()
    {
        match component {
            Component::Normal(name) => resolved.push(name),
            _ => {
                let path = path.to_path_buf();
                return Err(Misplaced::Parent { path });
            }
        }
    }
    Ok(resolved)
}
