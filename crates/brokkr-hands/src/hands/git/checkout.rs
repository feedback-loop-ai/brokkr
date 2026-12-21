//! Shared checkout discovery (design DD11, DD13): walk from the operated
//! directory to the first local `.git` entry, refusing a nearer bare shape.

use std::path::{Path, PathBuf};

use super::refusal::ArmRefusal;
use super::route::{entry_io, CanonicalPath};
use super::GitPinError;

/// Why a directory walk found no repository without meeting a bare shape
/// or an unusable entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NoRepository {
    DirectoryAbsent,
    NoRepositoryInAncestors,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum CheckoutDiscovery {
    Found { toplevel: PathBuf },
    NoRepository(NoRepository),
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
pub(super) fn expected_checkout(repo: &Path) -> Result<CheckoutDiscovery, GitPinError> {
    let canonical = match std::fs::canonicalize(repo) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CheckoutDiscovery::NoRepository(
                NoRepository::DirectoryAbsent,
            ));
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
    Ok(CheckoutDiscovery::NoRepository(
        NoRepository::NoRepositoryInAncestors,
    ))
}
