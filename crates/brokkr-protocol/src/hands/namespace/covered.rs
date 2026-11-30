//! The one destination check every mount a workspace box adds after its
//! private `/tmp` passes (#1091 ar4): authored binds and masks, the
//! workdir, and every mount the box emits for itself, the Git common
//! directory, its hooks and config, the evidence pins and the artifact root
//! among them. The check lives where every mount is recorded, so no mount
//! reaches bubblewrap's argument list without it.

use std::path::{Path, PathBuf};

use super::super::sealed::{self, BindRefused};
use super::{Mount, Namespace};

/// What the box's mounts after its private `/tmp` met: whether that `/tmp`
/// is mounted yet, the first destination refused, and, for a test, every
/// destination admitted, in order.
#[derive(Debug, Default)]
pub(super) struct Covered {
    armed: bool,
    refused: Option<BindRefused>,
    #[cfg(test)]
    checked: Vec<PathBuf>,
}

impl Namespace {
    /// `flag` making `target` inside the box: a skeleton or a tmpfs. Moved
    /// here from `namespace.rs`, beside the check it passes, so that file
    /// stays within its ceiling (decision 0071 ruling 4).
    pub(super) fn made(&mut self, flag: &str, target: &str) {
        if !self.admits(target) {
            return;
        }
        self.targets.push(PathBuf::from(target));
        self.argv.extend([flag, target].map(String::from));
    }

    /// An empty tmpfs over `target`, hiding what lies beneath it.
    pub(in crate::hands) fn tmpfs(&mut self, target: &str) {
        self.made("--tmpfs", target);
    }

    /// An empty 0700 tmpfs over `target`, a run state's seat scratch root
    /// the box shows: what lies beneath is hidden, and the mount point
    /// cannot be renamed or removed from inside the box (#1091 ar8, P1).
    pub(in crate::hands) fn mask(&mut self, target: &str) {
        if !self.admits(target) {
            return;
        }
        self.targets.push(PathBuf::from(target));
        self.argv
            .extend(["--perms", "0700", "--tmpfs", target].map(String::from));
    }

    /// Mount the call's private tmp, `host`, at `/tmp`; every mount after
    /// it passes the one destination check ([`Namespace::admits`]).
    pub(in crate::hands) fn private_tmp(&mut self, host: &Path) {
        self.mount(Mount::Bind, host, "/tmp");
        self.covered.armed = true;
    }

    /// Whether a mount at `target` may be recorded: always before the
    /// private `/tmp`; after it, only where the one destination check
    /// admits it ([`sealed::emitted`]). A refused one is not recorded; the
    /// first refusal is kept, for the box to refuse by
    /// ([`Namespace::uncovered`]).
    pub(super) fn admits(&mut self, target: &str) -> bool {
        if !self.covered.armed {
            return true;
        }
        match sealed::emitted(Path::new(target)) {
            Ok(()) => {
                #[cfg(test)]
                self.covered.checked.push(PathBuf::from(target));
                true
            }
            Err(refused) => {
                self.covered.refused.get_or_insert(refused);
                false
            }
        }
    }

    /// The box refused, typed, where a mount after its private `/tmp` met
    /// a destination at `/tmp` or above it: before any handle is held or
    /// bubblewrap given an argument.
    pub(in crate::hands) fn uncovered(&self) -> std::io::Result<()> {
        match &self.covered.refused {
            Some(refused) => Err(std::io::Error::other(refused.clone())),
            None => Ok(()),
        }
    }

    /// Every destination admitted after the private `/tmp`, in order.
    #[cfg(test)]
    pub(in crate::hands) fn checked(&self) -> Vec<PathBuf> {
        self.covered.checked.clone()
    }
}
