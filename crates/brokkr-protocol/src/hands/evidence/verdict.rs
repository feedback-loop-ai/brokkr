//! The verdict on every mount a workspace box reaches, holds a writable
//! source in, or keeps its evidence on (decision 0065 slice two, U8a; CR2,
//! MB3), over the recorded mount table and the facts the edge observed
//! for it ([`super::observed`]). It makes no filesystem call: what it does
//! not hold as a fact refuses.

use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::observed::{
    Block, BlockExt, Contained, Facts, Root, RunStates, Source, BLOCK_EXT_MAJOR, LOOP_MAJOR,
};
use super::options::{dotted, path, whole, written};
use super::{Record, Unprotected};
use crate::hands::namespace::mountinfo::{is_overlay, overlapping};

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
/// overlays, sources of judged mounts of unknown type, and major-259 devices
/// whose sysfs backing distinguishes NVMe from loop partitions (#1091 ar20,
/// H3).
#[derive(Debug, Default)]
pub(in crate::hands) struct Wanted {
    pub(in crate::hands) layers: BTreeSet<PathBuf>,
    pub(in crate::hands) blocks: BTreeSet<PathBuf>,
    pub(in crate::hands) block_exts: BTreeSet<(u32, u32)>,
}

/// What the edge must observe for the verdict on `records`: the upper and
/// work directories each judged overlay names, the source of each judged
/// mount of an unknown type, and each judged mount's major-259 device.
/// Nothing is wanted where the judged set or a record's options refuse,
/// which [`reached`] reports.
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
    collect_block_ext(wanted, record, own);
    match kind(record) {
        Kind::Overlay => wanted
            .layers
            .extend(written(&record.supers).unwrap_or_default()),
        Kind::Unknown => wanted.blocks.extend(path(record.source.as_bytes())),
        Kind::Local | Kind::Stacked => {}
    }
}

fn collect_block_ext(wanted: &mut Wanted, record: &Record, own: bool) {
    if !own && record.dev.0 == BLOCK_EXT_MAJOR {
        wanted.block_exts.insert(record.dev);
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
/// filesystem (H7). A local filesystem passes; an overlay is judged by
/// what it writes ([`overlay`]), except as the root's own mount, which
/// refuses like a stacking or remote one; an unknown one passes only where
/// the edge observed its source to be a block device of the mount's own
/// number (H5).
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

/// Apply the loop rule to a judged mount unless it is one of the two own
/// mounts (the evidence root's own mount or the mount holding `run-states`,
/// #1091 ar21 M3).
fn judge_local(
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

/// Refuse a judged mount whose device is a loop device (major 7) or a
/// partition of one (major 259 whose sysfs entry does not prove it
/// non-loop), as [`Unprotected::Stacked`] (#1091 ar20, H3).
fn refuse_loop(record: &Record, facts: &Facts) -> Result<(), Unprotected> {
    let stacked = || Err(Unprotected::Stacked(record.point.clone()));
    match record.dev.0 {
        LOOP_MAJOR => stacked(),
        BLOCK_EXT_MAJOR => match facts.block_ext(record.dev) {
            BlockExt::Plain => Ok(()),
            BlockExt::Loop | BlockExt::Unobserved(_) => stacked(),
        },
        _ => Ok(()),
    }
}

/// Judge a mount of an unknown filesystem type: it may not be loop-backed
/// (unless it is one of the two own mounts, #1091 ar21 M3), and its source
/// must be observed as a block device of the mount's own number (H5, #1091
/// ar20 H3).
fn judge_unknown(
    record: &Record,
    root: &Root<'_>,
    run_states: &RunStates<'_>,
    facts: &Facts,
) -> Result<(), Unprotected> {
    judge_local(record, root, run_states, facts)?;
    let source = path(record.source.as_bytes());
    let block = source.and_then(|source| facts.blocks.get(&source));
    match block {
        Some(Block::Device(number)) if *number == record.dev => Ok(()),
        _ => Err(Unprotected::Stacked(record.point.clone())),
    }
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
    let (canonical, identity) = seen(record, layer, facts)?;
    if root.holders.contains(&identity) | overlapping(&canonical, root.canonical) {
        return Err(Unprotected::Overlaid(record.point.clone()));
    }
    judge_run_states_layer(
        records,
        &record.point,
        layer,
        &canonical,
        identity,
        run_states,
    )
}

/// Judge one observed written layer against `run-states` by holder identity,
/// canonical spelling, and placement in `records` (#1091 ar20 H2b, ar21 H4b).
/// Where placement decides rather than spelling, the refusal names the spelled
/// layer as the table shows it.
fn judge_run_states_layer(
    records: &[Record],
    point: &Path,
    spelled: &Path,
    canonical: &Path,
    identity: super::Identity,
    run_states: &RunStates<'_>,
) -> Result<(), Unprotected> {
    if run_states.holders.contains(&identity) | overlapping(canonical, run_states.canonical) {
        return Err(Unprotected::OverlaidRunStates {
            point: point.to_path_buf(),
            layer: canonical.to_path_buf(),
            root: run_states.canonical.to_path_buf(),
        });
    }
    let Some(at) = crate::hands::sealed::bound::place_at(records, canonical) else {
        return Err(Unprotected::Unmapped(canonical.to_path_buf()));
    };
    if run_states.places.shows(at.dev, &at.within) {
        return Err(Unprotected::OverlaidRunStates {
            point: point.to_path_buf(),
            layer: spelled.to_path_buf(),
            root: run_states.canonical.to_path_buf(),
        });
    }
    Ok(())
}

/// The directory `layer` of the overlay `record` was observed to be,
/// refused by why it was not.
fn seen(
    record: &Record,
    layer: &Path,
    facts: &Facts,
) -> Result<(PathBuf, super::Identity), Unprotected> {
    let unfollowed = |kind| Unprotected::Unfollowed(record.point.clone(), layer.into(), kind);
    facts.layer(layer).map_err(unfollowed)
}
