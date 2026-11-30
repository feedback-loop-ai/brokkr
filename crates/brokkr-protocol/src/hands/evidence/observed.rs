//! What the edge observes for the mount verdict (decision 0065 slice two,
//! U8a; H4, H5, SC4): once, before [`super::verdict::reached`] reads it,
//! the mount each writable source lies on, each layer a judged overlay
//! names, each judged mount source's block device, and each backing block
//! device tree under `/sys`. Every failure is kept as the fact it is, its
//! error kind whole, and the verdict refuses on it; the verdict itself
//! makes no filesystem call.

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
/// it: its canonical path, its own mount id, the identity of every standing
/// directory on that path that holds it (its own included when it stands),
/// and its placed filesystem locations up to `/` (#1091 ar20 H2b, ar21 H4b,
/// M3).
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

/// A layer directory observed on the host: its canonical path, its device and
/// inode identity, and the mount the kernel names for it (#1091 ar22, H6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct ObservedLayer {
    pub(in crate::hands) canonical: PathBuf,
    pub(in crate::hands) identity: Identity,
    pub(in crate::hands) mount: Contained,
}

/// A layer as observed, or why it does not resolve to a directory.
pub(in crate::hands) type Seen = Result<ObservedLayer, ErrorKind>;

/// The Linux major device number for loop devices.
pub(super) const LOOP_MAJOR: u32 = 7;

/// Maximum number of block-device sysfs directories inspected while tracing
/// one mount's backing before refusing fail-closed (#1091 ar21, H5).
pub(in crate::hands) const BACKING_LIMIT: usize = 64;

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

/// A block device whose sysfs backing the edge observes: either the device
/// itself (with its parents and slaves) or every member of the btrfs
/// filesystem containing it (#1091 ar21, H5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::hands) struct BackingTarget {
    pub(in crate::hands) dev: (u32, u32),
    pub(in crate::hands) btrfs: bool,
}

/// Whether a judged block device (and for btrfs, every member of its
/// filesystem) is backed by a loop device, observed through `/sys/dev/block`
/// and `/sys/fs/btrfs` (#1091 ar21, H5; folds ar20's `BlockExt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hands) enum Backing {
    /// Every backing block device was followed to its base without finding a
    /// loop device.
    Plain,
    /// At least one backing block device (itself, a partition parent, a slave,
    /// or a btrfs member) is a loop device.
    Loop,
    /// The sysfs device walk exceeded [`BACKING_LIMIT`].
    TooDeep,
    /// A sysfs entry could not be read or resolved.
    Unobserved(ErrorKind),
}

/// Everything the verdict reads beside the table: each writable source,
/// each layer, each mount source's block device, and each block device's
/// sysfs backing.
#[derive(Debug, Default)]
pub(in crate::hands) struct Facts {
    pub(in crate::hands) sources: Vec<Source>,
    pub(in crate::hands) layers: BTreeMap<PathBuf, Seen>,
    pub(in crate::hands) blocks: BTreeMap<PathBuf, Block>,
    pub(in crate::hands) backings: BTreeMap<BackingTarget, Backing>,
}

impl Facts {
    /// What was observed of `layer`: a layer the edge never observed is
    /// one it never found.
    pub(super) fn layer(&self, layer: &Path) -> Seen {
        let seen = self.layers.get(layer).cloned();
        seen.unwrap_or(Err(ErrorKind::NotFound))
    }

    /// What was observed of mount source `source`: one the edge never
    /// observed is unobserved.
    pub(super) fn block(&self, source: &Path) -> Block {
        self.blocks
            .get(source)
            .copied()
            .unwrap_or(Block::Unobserved(ErrorKind::NotFound))
    }

    /// What backing was observed of `target`: one the edge never observed is
    /// unobserved.
    pub(super) fn backing(&self, target: BackingTarget) -> Backing {
        self.backings
            .get(&target)
            .copied()
            .unwrap_or(Backing::Unobserved(ErrorKind::NotFound))
    }
}

/// Backing targets to walk through sysfs from `wanted` and the observed
/// source `blocks` (#1091 ar21, H5).
pub(in crate::hands) fn backing_targets(
    wanted: &super::verdict::Wanted,
    blocks: &BTreeMap<PathBuf, Block>,
) -> BTreeSet<BackingTarget> {
    let mut targets: BTreeSet<BackingTarget> = wanted
        .backing_devs
        .iter()
        .map(|&dev| BackingTarget { dev, btrfs: false })
        .collect();
    for source in &wanted.block_sources {
        if let Some(Block::Device(dev)) = blocks.get(source) {
            targets.insert(BackingTarget {
                dev: *dev,
                btrfs: false,
            });
        }
    }
    for source in &wanted.btrfs_sources {
        if let Some(Block::Device(dev)) = blocks.get(source) {
            targets.insert(BackingTarget {
                dev: *dev,
                btrfs: true,
            });
        }
    }
    targets
}

/// Observe, for the verdict on `records` beside the `root`, the mount each
/// of the canonical writable `sources` lies on, then each layer, mount
/// source block device, and sysfs backing tree the judged mounts need
/// ([`super::verdict::wanted`]).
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
    let layers = wanted
        .layers
        .iter()
        .map(|at| (at.clone(), seen(at)))
        .collect();
    let blocks: BTreeMap<PathBuf, Block> = wanted
        .blocks
        .iter()
        .map(|at| (at.clone(), block(at)))
        .collect();
    let backings = backing_targets(&wanted, &blocks)
        .into_iter()
        .map(|target| (target, backing(target)))
        .collect();
    Facts {
        layers,
        blocks,
        backings,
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
        true => Ok(ObservedLayer {
            mount: contained(&canonical),
            canonical,
            identity: identity(&found),
        }),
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

/// Observe whether `target` is backed by a loop device under `/sys`.
fn backing(target: BackingTarget) -> Backing {
    backing_in(Path::new("/sys"), target)
}

/// Observe whether `target` is backed by a loop device under `sysfs` (in
/// production, `/sys`): resolve `<sysfs>/dev/block/<major>:<minor>`, for btrfs
/// collect every member in `<sysfs>/fs/btrfs/<fsid>/devices/`, and walk each
/// block device directory through its partition parent (`partition`) and
/// `slaves/`, returning [`Backing::Loop`] if any device has major 7 or holds
/// `loop/`, [`Backing::TooDeep`] past [`BACKING_LIMIT`], or
/// [`Backing::Unobserved`] on any unreadable sysfs entry (#1091 ar21, H5).
pub(in crate::hands) fn backing_in(sysfs: &Path, target: BackingTarget) -> Backing {
    if target.dev.0 == LOOP_MAJOR {
        return Backing::Loop;
    }
    let entry = sysfs
        .join("dev/block")
        .join(format!("{}:{}", target.dev.0, target.dev.1));
    let start = match std::fs::canonicalize(&entry) {
        Ok(path) => path,
        Err(error) => return Backing::Unobserved(kind(error)),
    };
    let seeds = match target.btrfs {
        true => match btrfs_members(sysfs, &start) {
            Ok(members) => members,
            Err(error) => return Backing::Unobserved(error),
        },
        false => vec![start],
    };
    walk_backing(seeds)
}

/// Every member block device's canonical sysfs directory for the btrfs
/// filesystem under `<sysfs>/fs/btrfs/<fsid>/devices/` that includes `start`.
fn btrfs_members(sysfs: &Path, start: &Path) -> Result<Vec<PathBuf>, ErrorKind> {
    let paths: Vec<PathBuf> = std::fs::read_dir(sysfs.join("fs/btrfs"))
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect()
        })
        .map_err(kind)?;
    for path in paths {
        let Some(members) = read_sysfs_links(&path.join("devices"))? else {
            continue;
        };
        if members.iter().any(|member| member == start) {
            return Ok(members);
        }
    }
    Err(ErrorKind::NotFound)
}

/// Follow each canonical sysfs block-device directory in `queue` through its
/// partition parent and `slaves/`, bounded by [`BACKING_LIMIT`].
fn walk_backing(mut queue: Vec<PathBuf>) -> Backing {
    let mut visited = BTreeSet::new();
    while let Some(dir) = queue.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        if visited.len() > BACKING_LIMIT {
            return Backing::TooDeep;
        }
        match inspect_device(&dir, &mut queue) {
            Ok(true) => return Backing::Loop,
            Ok(false) => {}
            Err(error) => return Backing::Unobserved(error),
        }
    }
    Backing::Plain
}

/// Inspect one canonical block-device sysfs directory `dir`: return `Ok(true)`
/// if `dir/loop` exists, otherwise enqueue its partition parent (when
/// `dir/partition` exists) and every entry of `dir/slaves/`.
fn inspect_device(dir: &Path, queue: &mut Vec<PathBuf>) -> Result<bool, ErrorKind> {
    let parent = dir.parent().ok_or(ErrorKind::NotFound)?;
    if sysfs_exists(&dir.join("loop"))? {
        return Ok(true);
    }
    if sysfs_exists(&dir.join("partition"))? {
        queue.push(parent.to_path_buf());
    }
    if let Some(slaves) = read_sysfs_links(&dir.join("slaves"))? {
        queue.extend(slaves);
    }
    Ok(false)
}

/// Canonical target of every entry in a sysfs link directory (`slaves/` or
/// `devices/`): `Ok(None)` when the directory itself is absent (`NotFound`),
/// `Err` on any other read or resolution failure.
fn read_sysfs_links(dir: &Path) -> Result<Option<Vec<PathBuf>>, ErrorKind> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(kind(error)),
    };
    let targets: std::io::Result<Vec<PathBuf>> = entries
        .map(|entry| entry.and_then(|entry| std::fs::canonicalize(entry.path())))
        .collect();
    targets.map(Some).map_err(kind)
}

/// Whether a sysfs attribute or subdirectory exists: `Ok(false)` only on
/// `NotFound`, `Err` on any other error.
fn sysfs_exists(path: &Path) -> Result<bool, ErrorKind> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(kind(error)),
    }
}

/// Observe every bound loop device's backing file under `/sys/block`
/// (#1091 ar22, H7).
pub(in crate::hands) fn loop_backings() -> crate::hands::sealed::bound::LoopBackings {
    loop_backings_in(Path::new("/sys"))
}

/// Read every bound loop device's backing file under
/// `<sysfs>/block/*/loop/backing_file` (#1091 ar22, H7). Entries without
/// `loop/backing_file` (`NotFound`, including non-loop block devices and loop
/// devices detached between listing and reading) are skipped; an unreadable
/// `<sysfs>/block` or any other read failure returns the failing path and its
/// [`ErrorKind`].
pub(in crate::hands) fn loop_backings_in(
    sysfs: &Path,
) -> crate::hands::sealed::bound::LoopBackings {
    let block_dir = sysfs.join("block");
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(&block_dir)
        .and_then(Iterator::collect)
        .map_err(|err| (block_dir.clone(), kind(err)))?;
    let mut found = Vec::new();
    for entry in entries {
        let backing_path = entry.path().join("loop/backing_file");
        if let Some(backing) = read_loop_backing(&backing_path)? {
            found.push(crate::hands::sealed::bound::LoopBacking {
                device: PathBuf::from(entry.file_name()),
                backing,
            });
        }
    }
    Ok(found)
}

/// Read one sysfs `loop/backing_file`, stripping a single trailing newline.
/// Returns `Ok(None)` when absent (`NotFound`), `Err` on any other failure.
fn read_loop_backing(path: &Path) -> Result<Option<PathBuf>, (PathBuf, ErrorKind)> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    match std::fs::read(path) {
        Ok(mut bytes) => {
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            Ok(Some(PathBuf::from(OsString::from_vec(bytes))))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err((path.to_path_buf(), kind(error))),
    }
}

/// Why an observation failed, kept whole.
fn kind(error: std::io::Error) -> ErrorKind {
    error.kind()
}
