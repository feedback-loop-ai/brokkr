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
mod tests {
    use super::*;

    #[test]
    fn is_bare_shape_and_expected_checkout_edge_cases() {
        let dir = tempfile::tempdir().unwrap();
        let no_head = dir.path().join("no-head");
        std::fs::create_dir(&no_head).unwrap();
        assert!(!is_bare_shape(&no_head));

        let head_and_objects = dir.path().join("head-objects");
        std::fs::create_dir_all(head_and_objects.join("objects")).unwrap();
        std::fs::write(head_and_objects.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert!(!is_bare_shape(&head_and_objects));

        let head_and_commondir = dir.path().join("head-commondir");
        std::fs::create_dir(&head_and_commondir).unwrap();
        std::fs::write(head_and_commondir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(head_and_commondir.join("commondir"), "..\n").unwrap();
        assert!(is_bare_shape(&head_and_commondir));

        assert_eq!(
            expected_checkout(&dir.path().join("does-not-exist")),
            Ok(CheckoutDiscovery::NoRepository)
        );
        let regular = dir.path().join("regular");
        std::fs::write(&regular, "x").unwrap();
        assert!(matches!(
            expected_checkout(&regular.join("child")),
            Err(GitPinError::Io { .. })
        ));
    }
}
