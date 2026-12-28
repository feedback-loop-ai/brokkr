//! Shared checkout discovery (design DD11, DD13): walk from the operated
//! directory to the first local `.git` entry, refusing a nearer bare shape.

use std::path::{Path, PathBuf};

use super::refusal::ArmRefusal;
use super::route::{entry_io, CanonicalPath};
use super::GitPinError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckoutDiscovery {
    Found {
        toplevel: PathBuf,
    },
    /// The directory is absent, or neither it nor any ancestor holds a
    /// `.git` entry or a bare shape.
    NoRepository,
}

/// The bare-repository shape in a directory that holds no `.git` entry:
/// `HEAD` with both `objects` and `refs`, or with `commondir`, whatever
/// their kinds (design DD13, refusal 3).
pub(super) fn is_bare_shape(dir: &Path) -> bool {
    if super::has_git_entry(dir) {
        return false;
    }
    let exists = |name: &str| std::fs::symlink_metadata(dir.join(name)).is_ok();
    exists("HEAD") && ((exists("objects") && exists("refs")) || exists("commondir"))
}

/// Walk from `repo` to the first directory holding a local `.git` entry.
/// A nearer bare shape refuses with refusal 3 (design DD11).
pub fn expected_checkout(repo: &Path) -> Result<CheckoutDiscovery, GitPinError> {
    let canonical = match std::fs::canonicalize(repo) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CheckoutDiscovery::NoRepository);
        }
        Err(error) => return Err(entry_io(repo, error)),
    };
    for dir in canonical.ancestors() {
        if super::has_local_git(dir) {
            return Ok(CheckoutDiscovery::Found {
                toplevel: dir.to_path_buf(),
            });
        }
        if is_bare_shape(dir) {
            return Err(ArmRefusal::BareRepository {
                path: CanonicalPath::of(dir)?,
            }
            .into());
        }
    }
    Ok(CheckoutDiscovery::NoRepository)
}

#[cfg(test)]
#[path = "checkout_tests.rs"]
mod tests;
