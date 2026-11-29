//! The verdict on every mount a workspace box reaches, holds a writable
//! source in, or keeps its evidence on (decision 0065 slice two, U8a; CR2,
//! MB3), over the recorded mount table and the facts the edge observed
//! for it ([`super::observed`]). It makes no filesystem call: what it does
//! not hold as a fact refuses.

use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::observed::{
    Backing, BackingTarget, Block, Contained, Facts, ObservedLayer, Root, RunStates, Source,
    LOOP_MAJOR,
};
use super::options::{dotted, path, whole, written};
use super::{Record, Unprotected};
use crate::hands::namespace::mountinfo::{is_overlay, overlapping};
use crate::hands::sealed::bound::{placed_id, resolve_record, Place};

/// How a judged mount's filesystem is judged.
enum Kind {
    /// One host.rs proves local, whose device and inode name one object.
    Local,
    Overlay,
    /// A stacking or remote filesystem, whose backing is never proved.
    Stacked,
    /// Any other, proved only by a block device of its own number.
    Unknown,
}

/// Stacking and remote filesystems, whose backing a device and inode do
/// not prove apart from the root; every `fuse.` subtype is one too.
const STACKED: [&str; 12] = [
    "fuse",
    "fuseblk",
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "9p",
    "virtiofs",
    "ceph",
    "glusterfs",
    "aufs",
    "unionfs",
];

/// How `record`'s filesystem is judged.
fn kind(record: &Record) -> Kind {
    let filesystem = record.filesystem.as_os_str();
    let stacked = STACKED.iter().any(|name| filesystem == *name);
    let fused = filesystem.as_bytes().starts_with(b"fuse.");
    match (record.local, is_overlay(record), stacked | fused) {
        (true, _, _) => Kind::Local,
        (false, true, _) => Kind::Overlay,
        (false, false, true) => Kind::Stacked,
        (false, false, false) => Kind::Unknown,
    }
}

/// Whether a `Kind::Local` `record` is a block-backed local filesystem (every
/// member of `mountinfo::LOCAL` except `tmpfs`, #1091 ar21 H5). Callers match
/// `Kind::Local` first, which already establishes `record.local`.
fn is_block_local(record: &Record) -> bool {
    record.filesystem != "tmpfs"
}

/// Whether `record` is a btrfs mount.
fn is_btrfs(record: &Record) -> bool {
    record.filesystem == "btrfs"
}

/// Every mount of `records` the verdict judges: (1) one whose point lies
/// at or under a writable source, which the box binds whole with every
/// mount below it; (2) the one each source lies on, as the edge observed
/// it (H4); (3) the root's own mount, and any at or inside the root. A
/// source whose mount was not observed, or names no record, refuses, and
/// so does a record whose point has a `.` or `..` component, which the
/// kernel never writes and no prefix places.
pub(super) fn judged<'r>(
    records: &'r [Record],
    root: &Root<'_>,
    sources: &[Source],
) -> Result<Vec<&'r Record>, Unprotected> {
    let dotted = records
        .iter()
        .find(|record| dotted(record.point.as_os_str().as_bytes()));
    if let Some(record) = dotted {
        return Err(Unprotected::Unparsed(record.point.clone()));
    }
    let holding = (sources.iter())
        .map(|source| contained(records, source))
        .collect::<Result<BTreeSet<u64>, _>>()?;
    let judged = records.iter().filter(|record| {
        let backs = (record.id == root.own) | record.point.starts_with(root.canonical);
        let under = (sources.iter()).any(|source| record.point.starts_with(&source.path));
        backs | under | holding.contains(&record.id)
    });
    Ok(judged.collect())
}

/// The record the mount `source` lies on is, by the id the edge observed.
fn contained(records: &[Record], source: &Source) -> Result<u64, Unprotected> {
    let at = || source.path.clone();
    match source.mount {
        Contained::Unobserved(kind) => Err(Unprotected::Unobserved(at(), kind)),
        Contained::Mount(id) if records.iter().any(|record| record.id == id) => Ok(id),
        Contained::Mount(_) | Contained::Unnamed => Err(Unprotected::Unmapped(at())),
    }
}

/// What the edge must observe for the verdict: written layers of judged
/// overlays, sources of judged block-backed local and unknown mounts, and
/// non-zero mount device numbers whose sysfs backing must be proved free of
/// loop devices (#1091 ar21, H5).
#[derive(Debug, Default)]
pub(in crate::hands) struct Wanted {
    pub(in crate::hands) layers: BTreeSet<PathBuf>,
    pub(in crate::hands) blocks: BTreeSet<PathBuf>,
    pub(in crate::hands) block_sources: BTreeSet<PathBuf>,
    pub(in crate::hands) btrfs_sources: BTreeSet<PathBuf>,
    pub(in crate::hands) backing_devs: BTreeSet<(u32, u32)>,
}

/// What the edge must observe for the verdict on `records`: the upper and
/// work directories each judged overlay names, and the source and backing
/// devices of each judged block-backed mount. Nothing is wanted where the
/// judged set or a record's options refuse, which [`reached`] reports.
pub(in crate::hands) fn wanted(
    records: &[Record],
    root: &Root<'_>,
    run_states_own: u64,
    sources: &[Source],
) -> Wanted {
    let mut wanted = Wanted::default();
    for record in judged(records, root, sources).unwrap_or_default() {
        collect_wanted(&mut wanted, record, own_mount(record, root, run_states_own));
    }
    wanted
}

fn collect_wanted(wanted: &mut Wanted, record: &Record, own: bool) {
    match kind(record) {
        Kind::Overlay => wanted
            .layers
            .extend(written(&record.supers).unwrap_or_default()),
        Kind::Local => collect_local_backing(wanted, record, own),
        Kind::Unknown => collect_unknown_backing(wanted, record, own),
        Kind::Stacked => {}
    }
}

fn collect_local_backing(wanted: &mut Wanted, record: &Record, own: bool) {
    if own || !is_block_local(record) {
        return;
    }
    let btrfs = is_btrfs(record);
    if let Some(source) = path(record.source.as_bytes()) {
        wanted.blocks.insert(source.clone());
        match btrfs {
            true => wanted.btrfs_sources.insert(source),
            false => wanted.block_sources.insert(source),
        };
    }
    if !btrfs && record.dev.0 != 0 {
        wanted.backing_devs.insert(record.dev);
    }
}

fn collect_unknown_backing(wanted: &mut Wanted, record: &Record, own: bool) {
    if let Some(source) = path(record.source.as_bytes()) {
        wanted.blocks.insert(source.clone());
        if !own {
            wanted.block_sources.insert(source);
        }
    }
    if !own && record.dev.0 != 0 {
        wanted.backing_devs.insert(record.dev);
    }
}

/// Whether `record` is one of the two own mounts exempted from the loop rule:
/// the evidence root's own mount or the mount holding `run-states` (#1091
/// ar21, M3).
fn own_mount(record: &Record, root: &Root<'_>, run_states_own: u64) -> bool {
    record.id == root.own || record.id == run_states_own
}

/// The verdict on every mount of `records` the box reaches, that holds a
/// writable source, or that backs the `root` ([`judged`]), by what backs
/// each ([`one`]), over the `facts` the edge observed. A same-device
/// alias was refused, wherever it is, by [`super::shown_elsewhere`].
pub(in crate::hands) fn reached(
    records: &[Record],
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    for record in judged(records, root, &facts.sources)? {
        one(records, record, root, run_states, facts)?;
    }
    Ok(())
}

/// What backs one judged mount: its point, its root and every super
/// option must read strictly. A mount strictly inside the root refuses
/// whatever its type, so the root's region is one region of one
/// filesystem (H7). A local filesystem passes only when it is `tmpfs`, an
/// own mount, or a block-backed mount proved free of loop backing; an
/// overlay is judged by what it writes ([`overlay`]), except as the root's
/// own mount, which refuses like a stacking or remote one; an unknown one
/// passes only where the edge observed its source to be a block device of
/// the mount's own number and (unless an own mount) free of loop backing.
fn one(
    records: &[Record],
    record: &Record,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    let at = || record.point.clone();
    let spelled = [&record.point, &record.root].map(|at| path(at.as_os_str().as_bytes()));
    if spelled.contains(&None) | !whole(&record.supers) {
        return Err(Unprotected::Unparsed(at()));
    }
    if (record.point != root.canonical) & record.point.starts_with(root.canonical) {
        return Err(Unprotected::Nested(at()));
    }
    match (kind(record), record.id == root.own) {
        (Kind::Local, _) => judge_local(record, root, run_states, facts),
        (Kind::Overlay, false) => overlay(records, record, root, run_states, facts),
        (Kind::Overlay, true) | (Kind::Stacked, _) => Err(Unprotected::Stacked(at())),
        (Kind::Unknown, _) => judge_unknown(record, root, run_states, facts),
    }
}

/// Apply the loop-backing rule to a judged local mount unless it is `tmpfs`
/// or one of the two own mounts (`root.own` or `run_states.own`, #1091 ar21
/// M3, H5).
fn judge_local(
    record: &Record,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    match is_block_local(record) && !own_mount(record, root, run_states.own) {
        true => refuse_loop(record, facts),
        false => Ok(()),
    }
}

/// Apply the loop-backing rule to a judged non-own mount (#1091 ar21 M3, H5).
fn judge_non_own_loop(
    record: &Record,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    match own_mount(record, root, run_states.own) {
        true => Ok(()),
        false => refuse_loop(record, facts),
    }
}

/// Refuse a judged block-backed mount whose device or backing device tree
/// includes a loop device, whose source is not observed as a block device,
/// or whose sysfs backing cannot be proved plain (#1091 ar20 H3, ar21 H5).
fn refuse_loop(record: &Record, facts: &Facts) -> Result<(), Unprotected> {
    if record.dev.0 == LOOP_MAJOR {
        return Err(Unprotected::Stacked(record.point.clone()));
    }
    let source_dev = source_device(record, facts)?;
    let btrfs = is_btrfs(record);
    judge_backing(
        record,
        BackingTarget {
            dev: source_dev,
            btrfs,
        },
        facts,
    )?;
    judge_record_dev(record, source_dev, btrfs, facts)
}

/// Observe `record.source` as a block device number, refusing as
/// [`Unprotected::Stacked`] if unparsed or not a block device (#1091 ar21
/// H5, L3).
fn source_device(record: &Record, facts: &Facts) -> Result<(u32, u32), Unprotected> {
    let stacked = || Err(Unprotected::Stacked(record.point.clone()));
    let Some(source) = path(record.source.as_bytes()) else {
        return stacked();
    };
    match facts.block(&source) {
        Block::Device(dev) => Ok(dev),
        Block::Other | Block::Unobserved(_) => stacked(),
    }
}

/// For non-btrfs mounts with a non-zero mount device number differing from
/// the source node's device, verify `record.dev`'s sysfs backing as well so
/// a post-mount `/dev` rename cannot mask a loop-backed device.
fn judge_record_dev(
    record: &Record,
    source_dev: (u32, u32),
    btrfs: bool,
    facts: &Facts,
) -> Result<(), Unprotected> {
    match !btrfs && record.dev.0 != 0 && record.dev != source_dev {
        true => judge_backing(
            record,
            BackingTarget {
                dev: record.dev,
                btrfs: false,
            },
            facts,
        ),
        false => Ok(()),
    }
}

/// Refuse `record` as [`Unprotected::Stacked`] unless `target` is non-loop
/// and observed as [`Backing::Plain`]; every [`Backing`] arm is named
/// explicitly (#1091 ar21 L3, H5).
fn judge_backing(record: &Record, target: BackingTarget, facts: &Facts) -> Result<(), Unprotected> {
    let stacked = || Err(Unprotected::Stacked(record.point.clone()));
    if target.dev.0 == LOOP_MAJOR {
        return stacked();
    }
    match facts.backing(target) {
        Backing::Plain => Ok(()),
        Backing::Loop | Backing::TooDeep | Backing::Unobserved(_) => stacked(),
    }
}

/// Judge a mount of an unknown filesystem type: it may not be loop-backed
/// (unless it is one of the two own mounts, #1091 ar21 M3), and its source
/// must be observed as a block device of the mount's own number (H5, #1091
/// ar20 H3, ar21 H5).
fn judge_unknown(
    record: &Record,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    judge_non_own_loop(record, root, run_states, facts)?;
    let source_dev = source_device(record, facts)?;
    if source_dev != record.dev {
        return Err(Unprotected::Stacked(record.point.clone()));
    }
    Ok(())
}

/// A judged overlay the root does not stand on, by what it writes: its
/// upper and work directories must each be observed and none be the root,
/// lie inside it or hold it. It only reads its lower and data layers: a
/// write through it copies the file up into its upper directory first, so
/// one inside the root, or one this namespace cannot see, is never
/// written.
fn overlay(
    records: &[Record],
    record: &Record,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    let written =
        written(&record.supers).ok_or_else(|| Unprotected::Unparsed(record.point.clone()))?;
    for layer in &written {
        judge_layer(records, record, layer, root, run_states, facts)?;
    }
    Ok(())
}

/// Judge one observed written layer of `record` against both the artifact
/// root and the engine's protected per-user root (`run-states`, #1091 ar20 H2b,
/// ar21 H4b).
fn judge_layer(
    records: &[Record],
    record: &Record,
    layer: &Path,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    let observed = seen(record, layer, facts)?;
    if root.holders.contains(&observed.identity) | overlapping(&observed.canonical, root.canonical)
    {
        return Err(Unprotected::Overlaid(record.point.clone()));
    }
    judge_run_states_layer(records, &record.point, layer, &observed, run_states)
}

/// Judge one observed written layer against `run-states` by holder identity,
/// canonical spelling, and observed-mount placement cross-checked against the
/// mount-table walk (#1091 ar20 H2b, ar21 H4b, ar22 H6). Where placement
/// decides rather than spelling, the refusal names the spelled layer as the
/// table shows it.
fn judge_run_states_layer(
    records: &[Record],
    point: &Path,
    spelled: &Path,
    observed: &ObservedLayer,
    run_states: &RunStates<'_>,
) -> Result<(), Unprotected> {
    if run_states.holders.contains(&observed.identity)
        | overlapping(&observed.canonical, run_states.canonical)
    {
        return Err(Unprotected::OverlaidRunStates {
            point: point.to_path_buf(),
            layer: observed.canonical.clone(),
            root: run_states.canonical.to_path_buf(),
        });
    }
    place_observed_layer(records, observed).and_then(|at| {
        if run_states.places.shows(at.dev, &at.within) {
            return Err(Unprotected::OverlaidRunStates {
                point: point.to_path_buf(),
                layer: spelled.to_path_buf(),
                root: run_states.canonical.to_path_buf(),
            });
        }
        Ok(())
    })
}

/// Place an observed overlay layer by its observed mount id through
/// [`placed_id`], refusing when its mount could not be observed, does not
/// place the layer, or disagrees with the mount-table walk
/// ([`resolve_record`], #1091 ar22 H6).
fn place_observed_layer(
    records: &[Record],
    observed: &ObservedLayer,
) -> Result<Place, Unprotected> {
    if let Contained::Unobserved(kind) = observed.mount {
        return Err(Unprotected::Unobserved(observed.canonical.clone(), kind));
    }
    let unmapped = || Unprotected::Unmapped(observed.canonical.clone());
    let (id, at) =
        placed_id(records, observed.mount, &observed.canonical).map_err(|_| unmapped())?;
    let walked = resolve_record(records, &observed.canonical).ok_or_else(unmapped)?;
    (walked.id == id).then_some(at).ok_or_else(unmapped)
}

/// The directory `layer` of the overlay `record` was observed to be,
/// refused by why it was not.
fn seen(record: &Record, layer: &Path, facts: &Facts) -> Result<ObservedLayer, Unprotected> {
    let unfollowed = |kind| Unprotected::Unfollowed(record.point.clone(), layer.into(), kind);
    facts.layer(layer).map_err(unfollowed)
}
