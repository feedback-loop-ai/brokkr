//! The one destination check every mount a workspace box adds after its
//! private `/tmp` passes (#1091 ar4): authored binds and masks, the
//! workdir, and every mount the box emits for itself, the Git common
//! directory, its hooks and config, the evidence pins and the artifact root
//! among them. The check lives where every mount is recorded, so no mount
//! reaches bubblewrap's argument list without it.

use std::path::{Path, PathBuf};

use super::super::sealed::{self, BindRefused};
use super::{Layer, Mount, Namespace};

/// What the box's mounts after its private `/tmp` met: whether that `/tmp`
/// is mounted yet, the first destination refused, and, for a test, every
/// destination admitted, in order.
#[derive(Debug, Default)]
pub(super) struct Covered {
    armed: bool,
    refused: Option<BindRefused>,
    /// Every masking mount's `(argv position, target)`, recorded after
    /// admission (design DD12). A directory creation (`--dir`) hides nothing
    /// and is omitted.
    masks: Vec<(usize, String)>,
    #[cfg(test)]
    checked: Vec<PathBuf>,
}

fn component_prefix(root: &Path, path: &Path) -> bool {
    path.starts_with(root)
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
        if flag != "--dir" {
            self.covered
                .masks
                .push((self.argv.len(), target.to_string()));
        }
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
        self.covered
            .masks
            .push((self.argv.len(), target.to_string()));
        self.argv
            .extend(["--perms", "0700", "--tmpfs", target].map(String::from));
    }

    /// Where the box shows the host object at `box_path`, under the final
    /// mount plan: the last effective covering bind maps its suffix onto the
    /// bind's host source, unless a later covering mask hides it or no bind
    /// covers the path. A bind `present` reports absent (an optional source
    /// sealed where nothing stood) has no effect; a directory creation does
    /// not hide anything. The caller compares the mapped host path with the
    /// intended object (design DD12).
    pub(in crate::hands) fn shows(
        &self,
        box_path: &Path,
        present: impl Fn(&Path) -> bool,
    ) -> Option<PathBuf> {
        let covering = |target: &str| component_prefix(Path::new(target), box_path);
        let bind = self
            .binds
            .iter()
            .filter(|bind| covering(&bind.target))
            .filter(|bind| match bind.layer {
                Layer::Mounted(mount) => {
                    present(&bind.host)
                        && (matches!(mount, Mount::Bind)
                            || matches!(mount, Mount::RoBind)
                            || std::fs::metadata(&bind.host).is_ok())
                }
                Layer::Lower => present(&bind.host),
            })
            .max_by_key(|bind| bind.at);
        let mask = self
            .covered
            .masks
            .iter()
            .filter(|(_, target)| covering(target))
            .map(|(at, _)| *at)
            .max();
        let bind = match (bind, mask) {
            (Some(bind), Some(mask_at)) if mask_at > bind.at => return None,
            (Some(bind), _) => bind,
            (None, _) => return None,
        };
        let target = Path::new(&bind.target);
        let suffix = box_path.strip_prefix(target).ok()?;
        Some(if suffix.as_os_str().is_empty() {
            bind.host.clone()
        } else {
            bind.host.join(suffix)
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_maps_the_last_effective_bind_under_masks_and_rebinds() {
        let mut namespace = Namespace::open(super::super::Profile::Workspace, false);
        namespace.mount(
            Mount::RoBind,
            Path::new("/mirror/objects"),
            "/mirror/objects",
        );
        assert_eq!(
            namespace.shows(Path::new("/mirror/objects/pack"), |_| true),
            Some(PathBuf::from("/mirror/objects/pack"))
        );
        // A later covering mask hides the mirror.
        namespace.mask("/mirror");
        assert_eq!(
            namespace.shows(Path::new("/mirror/objects/pack"), |_| true),
            None
        );
        // A still later visible rebind restores it.
        namespace.mount(
            Mount::RoBind,
            Path::new("/mirror/objects"),
            "/mirror/objects",
        );
        assert_eq!(
            namespace.shows(Path::new("/mirror/objects/pack"), |_| true),
            Some(PathBuf::from("/mirror/objects/pack"))
        );
        // A dropped optional rebind has no effect; the earlier bind remains.
        namespace.mount(Mount::BindTry, Path::new("/absent"), "/mirror/objects");
        assert_eq!(
            namespace.shows(Path::new("/mirror/objects/pack"), |host| {
                host != Path::new("/absent")
            }),
            Some(PathBuf::from("/mirror/objects/pack"))
        );
        // An intervening directory creation hides nothing.
        namespace.mount(Mount::Bind, Path::new("/view"), "/view");
        namespace.made("--dir", "/view/dir");
        assert_eq!(
            namespace.shows(Path::new("/view/dir/file"), |_| true),
            Some(PathBuf::from("/view/dir/file"))
        );
        // An unrelated destination supplies nothing.
        assert_eq!(
            namespace.shows(Path::new("/unmapped/objects"), |_| true),
            None
        );
        // A lower overlay layer is visible when its host path is present.
        namespace.overlay(
            Path::new("/overlay/lower"),
            "/overlay/target",
            Vec::new(),
            Default::default(),
        );
        assert_eq!(
            namespace.shows(Path::new("/overlay/target/sub"), |_| true),
            Some(PathBuf::from("/overlay/lower/sub"))
        );
        assert_eq!(
            namespace.shows(Path::new("/overlay/target/sub"), |_| false),
            None
        );
    }
}
