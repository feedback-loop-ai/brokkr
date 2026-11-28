//! What the edge observes for the mount verdict (decision 0065 slice two,
//! U8a; H4, H5, SC4): once, before [`super::verdict::reached`] reads it,
//! the mount each writable source lies on, each layer a judged overlay
//! names, and the source of each judged mount of an unknown type. Every
//! failure is kept as the fact it is, its error kind whole, and the
//! verdict refuses on it; the verdict itself makes no filesystem call.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{identity, Identity, Record};
pub(in crate::hands) use crate::hands::namespace::mountinfo::Contained;

/// The artifact root as the verdict reads it: its canonical path, the
/// mount the kernel names for it, and the identity of every directory on
/// that path that holds it, its own included.
pub(in crate::hands) struct Root<'r> {
    pub(in crate::hands) canonical: &'r Path,
    pub(in crate::hands) own: u64,
    pub(in crate::hands) holders: &'r BTreeSet<Identity>,
}

/// The engine's protected per-user root (`run-states`) as the verdict reads
/// it: its canonical path, the identity of every standing directory on that
/// path that holds it (its own included when it stands), and its placed
/// filesystem locations up to `/` (#1091 ar20 H2b, ar21 H4b).
pub(in crate::hands) struct RunStates<'r> {
    pub(in crate::hands) canonical: &'r Path,
    pub(in crate::hands) own: u64,
    pub(in crate::hands) holders: &'r BTreeSet<Identity>,
    pub(in crate::hands) places: &'r crate::hands::sealed::bound::Places,
}

/// A writable source by its canonical path, and the mount it lies on as
/// observed.
#[derive(Debug, Clone)]
pub(in crate::hands) struct Source {
    pub(in crate::hands) path: PathBuf,
    pub(in crate::hands) mount: Contained,
}

/// A layer as observed: the directory it resolves to, canonical, and its
/// identity, or why it does not resolve to one.
pub(in crate::hands) type Seen = Result<(PathBuf, Identity), ErrorKind>;

/// The Linux major device number for loop devices.
pub(super) const LOOP_MAJOR: u32 = 7;

/// The Linux extended block major device number shared by NVMe and loop
/// partitions.
pub(super) const BLOCK_EXT_MAJOR: u32 = 259;

/// What a mount's source is, observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hands) enum Block {
    /// A block device of this major and minor number.
    Device((u32, u32)),
    /// Something other than a block device.
    Other,
    /// Nothing observed, and why.
    Unobserved(ErrorKind),
}

/// Whether a judged major-259 block device is backed by a loop device,
/// observed through `/sys/dev/block/<major>:<minor>` (#1091 ar20, H3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hands) enum BlockExt {
    /// Not backed by a loop device (for example, an NVMe disk or partition).
    Plain,
    /// A partition of a loop device (its parent in sysfs holds `loop/`).
    Loop,
    /// Sysfs could not be read or resolved for this device.
    Unobserved(ErrorKind),
}

/// Everything the verdict reads beside the table: each writable source,
/// each layer, each unknown-type source, and each major-259 device backing
/// the edge observed for it.
#[derive(Debug, Default)]
pub(in crate::hands) struct Facts {
    pub(in crate::hands) sources: Vec<Source>,
    pub(in crate::hands) layers: BTreeMap<PathBuf, Seen>,
    pub(in crate::hands) blocks: BTreeMap<PathBuf, Block>,
    pub(in crate::hands) block_exts: BTreeMap<(u32, u32), BlockExt>,
}

impl Facts {
    /// What was observed of `layer`: a layer the edge never observed is
    /// one it never found.
    pub(super) fn layer(&self, layer: &Path) -> Seen {
        let seen = self.layers.get(layer).cloned();
        seen.unwrap_or(Err(ErrorKind::NotFound))
    }

    /// What was observed of major-259 device `dev`: one the edge never
    /// observed is unobserved.
    pub(super) fn block_ext(&self, dev: (u32, u32)) -> BlockExt {
        self.block_exts
            .get(&dev)
            .copied()
            .unwrap_or(BlockExt::Unobserved(ErrorKind::NotFound))
    }
}

/// Observe, for the verdict on `records` beside the `root`, the mount each
/// of the canonical writable `sources` lies on, then each layer and
/// source the judged mounts need ([`super::verdict::wanted`]).
pub(in crate::hands) fn observed(
    records: &[Record],
    root: &Root<'_>,
    run_states_own: u64,
    sources: &[PathBuf],
) -> Facts {
    let sources: Vec<Source> = (sources.iter())
        .map(|path| Source {
            path: path.clone(),
            mount: contained(path),
        })
        .collect();
    let wanted = super::verdict::wanted(records, root, run_states_own, &sources);
    let layers = wanted.layers.into_iter().map(|at| (seen(&at), at));
    let blocks = wanted.blocks.into_iter().map(|at| (block(&at), at));
    let block_exts = wanted
        .block_exts
        .into_iter()
        .map(|dev| (dev, block_ext(dev)));
    Facts {
        layers: layers.map(|(seen, at)| (at, seen)).collect(),
        blocks: blocks.map(|(block, at)| (at, block)).collect(),
        block_exts: block_exts.collect(),
        sources,
    }
}

/// The mount the object at `at` lies on, by its own entry, as `statx`
/// names it.
pub(in crate::hands) fn contained(at: &Path) -> Contained {
    use rustix::fs::{statx, AtFlags, StatxFlags, CWD};
    answered(statx(
        CWD,
        at,
        AtFlags::SYMLINK_NOFOLLOW,
        StatxFlags::MNT_ID,
    ))
}

/// The mount the kernel names for the sealed handle itself.
pub(in crate::hands) fn contained_in(fd: std::os::fd::BorrowedFd<'_>) -> Contained {
    use rustix::fs::{statx, AtFlags, StatxFlags};
    answered(statx(fd, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID))
}

fn answered(found: rustix::io::Result<rustix::fs::Statx>) -> Contained {
    use rustix::fs::StatxFlags;
    match found {
        Err(errno) => Contained::Unobserved(kind(errno.into())),
        Ok(held) => named(held.stx_mask & StatxFlags::MNT_ID.bits(), held.stx_mnt_id),
    }
}

/// The mount a `statx` answer names: its id where the answer's `mask`
/// carries one, which every kernel since 5.8 sets, and none otherwise.
pub(in crate::hands) fn named(mask: u32, id: u64) -> Contained {
    (mask != 0)
        .then_some(id)
        .map_or(Contained::Unnamed, Contained::Mount)
}

/// The directory `layer` resolves to here, or why it does not resolve to
/// one.
fn seen(layer: &Path) -> Seen {
    let canonical = std::fs::canonicalize(layer).map_err(kind)?;
    let found = std::fs::metadata(&canonical).map_err(kind)?;
    match found.is_dir() {
        true => Ok((canonical, identity(&found))),
        false => Err(ErrorKind::NotADirectory),
    }
}

/// What `source` is, followed through any link as `/dev/mapper` names are
/// ([`numbered`]), or why it cannot be observed.
fn block(source: &Path) -> Block {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    match std::fs::metadata(source) {
        Err(error) => Block::Unobserved(kind(error)),
        Ok(found) => numbered(found.file_type().is_block_device(), found.rdev()),
    }
}

/// A source by what it is: a block device by its `number`, split into its
/// major and minor, or something else.
pub(in crate::hands) fn numbered(device: bool, number: u64) -> Block {
    match device {
        true => Block::Device((rustix::fs::major(number), rustix::fs::minor(number))),
        false => Block::Other,
    }
}

/// Observe whether a major-259 device is backed by a loop device through
/// `/sys/dev/block/<major>:<minor>`.
fn block_ext(dev: (u32, u32)) -> BlockExt {
    block_ext_in(Path::new("/sys/dev/block"), dev)
}

/// Observe whether a major-259 device `dev` under `sysfs` (in production,
/// `/sys/dev/block`) is a loop partition: resolve `<sysfs>/<major>:<minor>`
/// and check whether its parent device directory holds a `loop/` entry.
/// Any unreadable or unresolvable sysfs entry returns [`BlockExt::Unobserved`]
/// so the verdict refuses fail-closed (#1091 ar20, H3).
pub(in crate::hands) fn block_ext_in(sysfs: &Path, dev: (u32, u32)) -> BlockExt {
    let entry = sysfs.join(format!("{}:{}", dev.0, dev.1));
    let canonical = match std::fs::canonicalize(&entry) {
        Ok(path) => path,
        Err(error) => return BlockExt::Unobserved(kind(error)),
    };
    let Some(parent) = canonical.parent() else {
        return BlockExt::Unobserved(ErrorKind::NotFound);
    };
    match std::fs::metadata(parent.join("loop")) {
        Ok(_) => BlockExt::Loop,
        Err(error) if error.kind() == ErrorKind::NotFound => BlockExt::Plain,
        Err(error) => BlockExt::Unobserved(kind(error)),
    }
}

/// Why an observation failed, kept whole.
fn kind(error: std::io::Error) -> ErrorKind {
    error.kind()
}
