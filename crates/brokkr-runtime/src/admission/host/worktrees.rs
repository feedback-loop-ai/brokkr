//! Decision 0138 ruling 2: `forge.host/v6` adds an optional `worktrees` block
//! declaring per-realm worktree roots (`worktrees.roots.<realm>` = absolute
//! path). Earlier host file versions refuse `worktrees` by name, and read
//! with no declared overrides.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

use super::{read as read_host, HostError, Hosting, Schema};

/// Per-realm worktree root overrides declared by a `forge.host/v6` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Worktrees {
    pub(crate) roots: BTreeMap<String, PathBuf>,
}

/// Wire form of the optional `worktrees` block in `forge.host/v6`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WrittenWorktrees {
    #[serde(default)]
    roots: BTreeMap<String, PathBuf>,
}

/// Why a file's `worktrees` block is not one the loader can obey.
#[derive(Debug, Error)]
pub enum Problem {
    #[error("{0} declares no worktrees; only forge.host/v6 does")]
    NotV6(&'static str),
    #[error("worktrees.roots names an empty realm")]
    BlankRealm,
    #[error("worktrees.roots['{realm}'] path '{}' is not absolute", .path.display())]
    Relative { realm: String, path: PathBuf },
}

impl Problem {
    /// The contract the refusal names: the file's own version for a key it
    /// may not write, and v6 for a value out of shape.
    pub(super) fn contract(&self) -> &'static str {
        match self {
            Problem::NotV6(declared) => declared,
            Problem::BlankRealm | Problem::Relative { .. } => Schema::V6.contract(),
        }
    }
}

/// Parse and validate the `worktrees` block for a host file of `schema`.
pub(super) fn read(
    schema: Schema,
    written: Option<WrittenWorktrees>,
) -> Result<Worktrees, Problem> {
    let written = match (schema, written) {
        (Schema::V6, written) => written.unwrap_or_default(),
        (Schema::V1 | Schema::V2 | Schema::V3 | Schema::V4 | Schema::V5, None) => {
            return Ok(Worktrees::default());
        }
        (older @ (Schema::V1 | Schema::V2 | Schema::V3 | Schema::V4 | Schema::V5), Some(_)) => {
            return Err(Problem::NotV6(older.contract()));
        }
    };
    for (realm, path) in &written.roots {
        if realm.trim().is_empty() {
            return Err(Problem::BlankRealm);
        }
        if !path.is_absolute() {
            return Err(Problem::Relative {
                realm: realm.clone(),
                path: path.clone(),
            });
        }
    }
    Ok(Worktrees {
        roots: written.roots,
    })
}

/// What a host file at a given path declares for per-realm worktree roots,
/// preserving the three-way absent / unreadable / declared distinction of
/// decision 0068's addendum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostWorktreeRoots {
    /// No host file exists at the path.
    Absent,
    /// Something stands at the path that cannot be read.
    Unreadable(ErrorKind),
    /// A valid host file was read; map of realm name to declared root path.
    Declared(BTreeMap<String, PathBuf>),
}

/// Read the declared per-realm worktree roots from the host configuration at
/// `file` (decision 0138 ruling 2).
pub fn declared_worktree_roots(file: &Path) -> Result<HostWorktreeRoots, HostError> {
    match read_host(file)? {
        Hosting::Absent => Ok(HostWorktreeRoots::Absent),
        Hosting::Unreadable(kind) => Ok(HostWorktreeRoots::Unreadable(kind)),
        Hosting::Declared(config) => Ok(HostWorktreeRoots::Declared(config.worktrees.roots)),
    }
}

#[cfg(test)]
mod tests;
