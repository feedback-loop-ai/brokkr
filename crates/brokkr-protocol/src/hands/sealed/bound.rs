//! No writable source is a bind of the engine's protected per-user root's
//! inside (#1091 ar15, H2). A pathname cannot see a mount: a bind of
//! `run-states/<key>/scratch` made before the box at an unrelated path has
//! neither the root's inode nor any of its holders' on its way, so the
//! identity exclusion ([`super::Kept`]) admits it. So before a box spawns,
//! every writable source it would show, each generated view and each
//! read-write bind, is placed within its filesystem by the mount the
//! kernel names for its sealed handle and the mount table's record of that
//! mount: the filesystem's device, and the mount's root joined with the way
//! below its mount point. Each directory from `/` to `run-states` is
//! placed by its own mount. A source that shows any of those directories
//! or anything inside `run-states` is refused ([`Bound::Inside`]). Bubblewrap
//! binds recursively, so the same judgment applies to the filesystem root
//! of every record mounted at or below a writable source. A table that
//! cannot be read or place a source or the protected chain refuses too
//! ([`Bound::Unmapped`]), and any record whose mount point lies strictly
//! inside `run-states` refuses outright before any source is judged
//! ([`Bound::InteriorMount`], #1091 ar19, H1).
//!
//! Off Linux nothing here runs: no box is a bubblewrap namespace built from
//! bind mounts, and the host has no bind mount to alias the root, so the
//! identity exclusion stands alone.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::super::evidence::options::{path as strict_path, whole, written_layers};
use super::super::namespace::mountinfo::{
    is_overlay, mounts_at_or_below, overlapping, records, Contained, Record, MOUNT_RECORDS,
};

/// Where an object stands within its filesystem: the filesystem's device,
/// as the mount table numbers it, and the way from that filesystem's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct Place {
    pub(in crate::hands) dev: (u32, u32),
    pub(in crate::hands) within: PathBuf,
}

/// A bound loop device observed under `/sys/block/<device>/loop/backing_file`
/// (#1091 ar22, H7): the block device name and the backing path sysfs reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct LoopBacking {
    pub(in crate::hands) device: PathBuf,
    pub(in crate::hands) backing: PathBuf,
}

/// The host's bound loop devices, or the path and error kind that prevented
/// reading `/sys/block` or a `loop/backing_file` attribute.
pub(in crate::hands) type LoopBackings = Result<Vec<LoopBacking>, (PathBuf, std::io::ErrorKind)>;

/// Why a box is refused before it spawns: a writable source is a mount of
/// the protected root's inside or of its chain, or the mount table does not
/// place a source or the root (#1091 ar15, H2).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Bound {
    #[error(
        "hands box: the writable source '{}' shows '{}' in its filesystem, inside the engine's \
         protected per-user root '{}' or on the way to it; no box is built with it writable",
        view.display(),
        within.display(),
        root.display()
    )]
    Inside {
        view: PathBuf,
        within: PathBuf,
        root: PathBuf,
    },
    #[error(
        "hands box: a mount stands at '{}', inside '{}'; no box is built while a mount stands \
         inside the engine's protected per-user root",
        point.display(),
        root.display()
    )]
    InteriorMount { point: PathBuf, root: PathBuf },
    #[error(
        "hands box: the overlay at '{}' writes layer '{}', inside or holding \
             '{}'; no box is \
         built while an overlay it reaches writes inside the engine's protected per-user root",
        point.display(),
        layer.display(),
        root.display()
    )]
    OverlayWrite {
        point: PathBuf,
        layer: PathBuf,
        root: PathBuf,
    },
    #[error(
        "hands box: the loop device '{}' is backed by '{}', inside or holding '{}'; no box is \
         built while a loop device is backed by a file inside the engine's protected per-user root",
        device.display(),
        backing.display(),
        root.display()
    )]
    LoopBacking {
        device: PathBuf,
        backing: PathBuf,
        root: PathBuf,
    },
    #[error(
        "hands box: loop backing at '{}' cannot be read ({cause}); no box is built",
        at.display()
    )]
    LoopUnread {
        at: PathBuf,
        cause: std::io::ErrorKind,
    },
    #[error("hands box: the mount table does not place '{}': {cause}; no box is built", at.display())]
    Unmapped { at: PathBuf, cause: Unmapped },
}

/// Why the mount table does not place an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Unmapped {
    #[error("the mount table cannot be read ({0})")]
    Unread(std::io::ErrorKind),
    #[error("the mount table does not parse")]
    Unparsed,
    #[error("the kernel names no mount for it")]
    Unnamed,
    #[error("no record of the mount the kernel names holds it")]
    Unrecorded,
}

impl From<Bound> for std::io::Error {
    fn from(bound: Bound) -> Self {
        std::io::Error::other(bound)
    }
}

/// The run-state root and every ancestor on its chain up to `/`, `/` included.
pub(in crate::hands) struct Places {
    root: Place,
    chain: Vec<Place>,
}

impl Places {
    /// Place the root `root` and every ancestor from it up to `/`, `/`
    /// included, each by its own mount: the one `mount_at` names for it
    /// where it stands above `standing`, the root's deepest standing
    /// ancestor, and `standing`'s mount at or below it. Every place comes
    /// from the one placing helper, [`placed`].
    pub(in crate::hands) fn of(
        root: &Path,
        standing: &Path,
        records: &[Record],
        mount_at: impl FnMut(&Path) -> Contained,
    ) -> Result<Self, Unmapped> {
        Self::of_inner(root, standing, records, mount_at).map(|(_, places)| places)
    }

    /// [`Self::of`], also returning the mount id holding `root` (its deepest
    /// standing ancestor's mount id, #1091 ar21 M3).
    #[cfg(target_os = "linux")]
    pub(in crate::hands) fn of_owned(
        root: &Path,
        standing: &Path,
        records: &[Record],
        mount_at: impl FnMut(&Path) -> Contained,
    ) -> Result<(u64, Self), Unmapped> {
        Self::of_inner(root, standing, records, mount_at)
    }

    fn of_inner(
        root: &Path,
        standing: &Path,
        records: &[Record],
        mut mount_at: impl FnMut(&Path) -> Contained,
    ) -> Result<(u64, Self), Unmapped> {
        let standing_mount = mount_at(standing);
        let (own, root_place) = placed_id(records, standing_mount, root)?;
        let chain = root
            .ancestors()
            .skip(1)
            .map(|at| {
                let mount = if at.starts_with(standing) {
                    standing_mount
                } else {
                    mount_at(at)
                };
                placed(records, mount, at)
            })
            .collect::<Result<_, _>>()?;
        Ok((
            own,
            Self {
                root: root_place,
                chain,
            },
        ))
    }

    /// Whether this filesystem location shows the root's inside or any
    /// directory on its chain. Only run-states also excludes descendants.
    pub(in crate::hands) fn shows(&self, dev: (u32, u32), within: &Path) -> bool {
        self.chain
            .iter()
            .chain([&self.root])
            .any(|at| dev == at.dev && at.within.starts_with(within))
            || (dev == self.root.dev && within.starts_with(&self.root.within))
    }
}

/// Whether the writable source `source`, placed at `at`, may be shown
/// given the protected root and the places on its chain.
fn judged(
    source: &Path,
    (dev, within): ((u32, u32), &Path),
    (root, places): (&Path, &Places),
) -> Result<(), Bound> {
    match places.shows(dev, within) {
        true => Err(Bound::Inside {
            view: source.to_path_buf(),
            within: within.to_path_buf(),
            root: root.to_path_buf(),
        }),
        false => Ok(()),
    }
}

/// The mount table read once, and the protected root and chain placed in it.
pub(in crate::hands) struct Mounted {
    records: Vec<Record>,
    root: PathBuf,
    places: Places,
}

impl Mounted {
    /// Place each directory from `/` through the root using the table
    /// and the mount the observer names for each standing ancestor. Refuses
    /// outright when any record's mount point lies strictly inside `root`
    /// (#1091 ar19, H1).
    fn of_table(
        root: &Path,
        standing: &Path,
        table: std::io::Result<Vec<u8>>,
        loops: LoopBackings,
        mount_at: impl FnMut(&Path) -> Contained,
    ) -> Result<Mounted, Bound> {
        let records = load_records(root, table)?;
        refuse_interior_mount(&records, root)?;
        let places = place_and_check_overlays(&records, root, standing, loops, mount_at)?;
        let root = root.to_path_buf();
        Ok(Mounted {
            records,
            root,
            places,
        })
    }

    /// Refuse the writable source `source`, on the mount `mount`, where
    /// the source or any mount at or below it shows the protected root's
    /// inside or chain. A source the table does not place also refuses.
    pub(in crate::hands) fn refuse(&self, source: &Path, mount: Contained) -> Result<(), Bound> {
        let unmapped = |cause| Bound::Unmapped {
            at: source.to_path_buf(),
            cause,
        };
        let at = placed(&self.records, mount, source).map_err(unmapped)?;
        let root = (self.root.as_path(), &self.places);
        judged(source, (at.dev, &at.within), root).and_then(|()| {
            mounts_at_or_below(&self.records, source)
                .try_for_each(|record| judged(source, (record.dev, &record.root), root))
        })
    }
}

/// Read and parse the mount table for `root`, refusing unreadable or
/// malformed tables as [`Bound::Unmapped`].
fn load_records(root: &Path, table: std::io::Result<Vec<u8>>) -> Result<Vec<Record>, Bound> {
    let unmapped = |cause| Bound::Unmapped {
        at: root.to_path_buf(),
        cause,
    };
    let table = table.map_err(|cause| unmapped(Unmapped::Unread(cause.kind())))?;
    records(&table, MOUNT_RECORDS).map_err(|_| unmapped(Unmapped::Unparsed))
}

/// Place `root` and its chain in `records`, then refuse any overlay record in
/// `records` whose written layers do not parse, cannot be placed in the table,
/// overlap `root`, or stand at a place showing `root` or its chain (#1091 ar20
/// H2a, ar21 H4a).
fn place_and_check_overlays(
    records: &[Record],
    root: &Path,
    standing: &Path,
    loops: LoopBackings,
    mount_at: impl FnMut(&Path) -> Contained,
) -> Result<Places, Bound> {
    let places =
        Places::of(root, standing, records, mount_at).map_err(|cause| Bound::Unmapped {
            at: root.to_path_buf(),
            cause,
        })?;
    check_table_mounts(records, loops, root, &places)?;
    Ok(places)
}

/// Refuse any overlay in `records` writing into `root` or its chain, and any
/// bound loop device whose backing file cannot be read, cannot be placed, or
/// is placed inside or holding `root` or its chain (#1091 ar21 H4, ar22 H7).
fn check_table_mounts(
    records: &[Record],
    loops: LoopBackings,
    root: &Path,
    places: &Places,
) -> Result<(), Bound> {
    refuse_overlay_layer(records, root, places)?;
    refuse_loop_backings(records, loops, root, places)
}

/// Refuse the box when `/sys/block` or any loop `backing_file` cannot be read,
/// or when any bound loop device's backing file is not absolute, cannot be
/// placed, or stands at a place showing `root` or its chain (#1091 ar22, H7).
fn refuse_loop_backings(
    records: &[Record],
    loops: LoopBackings,
    root: &Path,
    places: &Places,
) -> Result<(), Bound> {
    let loops = loops.map_err(|(at, cause)| Bound::LoopUnread { at, cause })?;
    loops
        .into_iter()
        .try_for_each(|entry| judge_loop_backing(records, entry, root, places))
}

/// Judge one bound loop device's backing path (#1091 ar22 H7, ar22l F1): a
/// trailing ` (deleted)` is admitted (unlinked, reachable by no name); a
/// non-absolute or unplaceable path refuses as [`Bound::Unmapped`]; otherwise
/// the path refuses as [`Bound::LoopBacking`] when H6's walk or any prefix
/// record (hidden or not) places it where [`Places::shows`] holds.
fn judge_loop_backing(
    records: &[Record],
    entry: LoopBacking,
    root: &Path,
    places: &Places,
) -> Result<(), Bound> {
    let bytes = entry.backing.as_os_str().as_bytes();
    if bytes.ends_with(b" (deleted)") {
        return Ok(());
    }
    let Some(shown) =
        strict_path(bytes).and_then(|_| shows_by_walk_or_prefix(records, &entry.backing, places))
    else {
        return Err(Bound::Unmapped {
            at: entry.backing,
            cause: Unmapped::Unrecorded,
        });
    };
    if shown {
        return Err(Bound::LoopBacking {
            device: entry.device,
            backing: entry.backing,
            root: root.to_path_buf(),
        });
    }
    Ok(())
}

/// Refuse the mount table when any overlay record has an unparseable written
/// layer or a written layer (upper or work directory) that overlaps `root`,
/// cannot be placed in `records`, or stands at a place showing `root` or its
/// chain (#1091 ar20 H2a, ar21 H4a).
fn refuse_overlay_layer(records: &[Record], root: &Path, places: &Places) -> Result<(), Bound> {
    for record in records.iter().filter(|record| is_overlay(record)) {
        let unparsed = || Bound::Unmapped {
            at: record.point.clone(),
            cause: Unmapped::Unparsed,
        };
        let layers = whole(&record.supers)
            .then(|| written_layers(&record.supers))
            .flatten()
            .ok_or_else(unparsed)?;
        layers.into_iter().try_for_each(|layer| {
            judge_overlay_layer(records, &record.point, layer, root, places)
        })?;
    }
    Ok(())
}

/// Refuse one written overlay layer when no mount record in `records` holds
/// it, when its spelling overlaps `root`, or when H6's walk or any prefix
/// record (hidden or not) places it where [`Places::shows`] holds (#1091 ar21
/// H4a, ar22l F1). Where placement decides, the refusal names the spelled layer
/// as the table shows it.
fn judge_overlay_layer(
    records: &[Record],
    point: &Path,
    layer: PathBuf,
    root: &Path,
    places: &Places,
) -> Result<(), Bound> {
    let Some(shown) = shows_by_walk_or_prefix(records, &layer, places) else {
        return Err(Bound::Unmapped {
            at: layer,
            cause: Unmapped::Unrecorded,
        });
    };
    if overlapping(&layer, root) || shown {
        return Err(Bound::OverlayWrite {
            point: point.to_path_buf(),
            layer,
            root: root.to_path_buf(),
        });
    }
    Ok(())
}

/// Project an absolute path `at` through `record`: its device, and its root
/// joined with the way below `record.point` (#1091 ar22, H6).
fn project(record: &Record, at: &Path) -> Option<Place> {
    let below = at.strip_prefix(&record.point).ok()?;
    Some(Place {
        dev: record.dev,
        within: record.root.join(below),
    })
}

/// The namespace's single root record: the unique record at `/` whose parent
/// id names no record in `records` (#1091 ar22, H6).
fn root_record(records: &[Record]) -> Option<&Record> {
    let mut roots = records.iter().filter(|record| {
        record.point == Path::new("/") && !records.iter().any(|other| other.id == record.parent)
    });
    let root = roots.next()?;
    roots.next().is_none().then_some(root)
}

/// The unique child of `parent` mounted at `point`: `Some(None)` if none
/// exists, `Some(Some(child))` if one exists, or `None` if multiple records
/// claim the same `(parent, point)`.
fn child_at<'r>(records: &'r [Record], parent: u64, point: &Path) -> Option<Option<&'r Record>> {
    let mut children = records
        .iter()
        .filter(|record| record.parent == parent && record.point == point);
    let first = children.next();
    children.next().is_none().then_some(first)
}

/// Resolve an absolute path `at` through `records` the way the kernel does
/// (#1091 ar22, H6): start at the namespace's single root record at `/` whose
/// parent id names no record in `records`, then at each prefix from `/`
/// downward follow the child record whose parent id is the current record's id
/// and whose mount point is that prefix, repeating at the same prefix while
/// stacked mounts exist. Returns `None` when `at` is not absolute, when
/// `records` has no single root or has ambiguous children, or when a parent
/// chain exceeds `records.len()` (loops).
pub(in crate::hands) fn resolve_record<'r>(records: &'r [Record], at: &Path) -> Option<&'r Record> {
    if !at.is_absolute() {
        return None;
    }
    let mut current = root_record(records)?;
    let mut steps = 0usize;
    let mut prefixes: Vec<&Path> = at.ancestors().collect();
    prefixes.reverse();
    for prefix in prefixes {
        while let Some(next) = child_at(records, current.id, prefix)? {
            steps += 1;
            if steps > records.len() {
                return None;
            }
            current = next;
        }
    }
    Some(current)
}

/// Place an absolute path `at` purely from the mount table by walking the
/// mount hierarchy as the kernel does ([`resolve_record`]) and projecting
/// through [`project`] (#1091 ar21 H4, ar22 H6).
pub(in crate::hands) fn place_at(records: &[Record], at: &Path) -> Option<Place> {
    resolve_record(records, at).and_then(|record| project(record, at))
}

/// Whether `at` — an overlay written layer or a loop `backing_file` resolved
/// when the overlay was mounted or the file opened (#1091 ar22l, F1) — places
/// inside or on the chain of `places`: either through H6's walk ([`place_at`])
/// or through any record in `records` whose mount point is a component prefix
/// of `at` (hidden or not), projected through [`project`]. Returns `None` when
/// H6's walk cannot place `at`.
fn shows_by_walk_or_prefix(records: &[Record], at: &Path, places: &Places) -> Option<bool> {
    let walked = place_at(records, at)?;
    let shows = |place: Place| places.shows(place.dev, &place.within);
    Some(
        shows(walked)
            || records
                .iter()
                .filter_map(|record| project(record, at))
                .any(shows),
    )
}

/// Refuse the mount table when any record's mount point lies strictly inside
/// the protected per-user root `root`, compared by path component (#1091 ar19,
/// H1). `root` itself being a mount point is not inside.
fn refuse_interior_mount(records: &[Record], root: &Path) -> Result<(), Bound> {
    match records
        .iter()
        .find(|record| record.point != root && record.point.starts_with(root))
    {
        Some(record) => Err(Bound::InteriorMount {
            point: record.point.clone(),
            root: root.to_path_buf(),
        }),
        None => Ok(()),
    }
}

/// The object at `at`, absolute, on the mount `mount`, placed by that
/// mount's record: its device, and its root joined with the way from
/// its mount point to `at`.
fn placed(records: &[Record], mount: Contained, at: &Path) -> Result<Place, Unmapped> {
    placed_id(records, mount, at).map(|(_, place)| place)
}

pub(in crate::hands) fn placed_id(
    records: &[Record],
    mount: Contained,
    at: &Path,
) -> Result<(u64, Place), Unmapped> {
    let Contained::Mount(id) = mount else {
        return Err(Unmapped::Unnamed);
    };
    let record = records.iter().find(|record| record.id == id);
    let place = record.and_then(|record| project(record, at));
    place.map(|place| (id, place)).ok_or(Unmapped::Unrecorded)
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::Path;

    use super::{Bound, LoopBackings, Mounted};
    use crate::hands::evidence::{contained, loop_backings};

    impl Mounted {
        /// The mount table as `/proc/self/mountinfo` shows it now, the host's
        /// bound loop devices under `/sys/block`, and the root and its chain
        /// up to `/` placed in it. For each standing directory the kernel
        /// identifies the deepest visible mount, even where another record's
        /// mount point is shadowed.
        pub(in crate::hands) fn of(home: &Path) -> Result<Mounted, Bound> {
            let root = super::super::kept_root(home);
            let standing = (root.ancestors()).find(|at| at.symlink_metadata().is_ok());
            let standing = standing.unwrap_or(Path::new("/"));
            Mounted::of_table(&root, standing, table(), loops(), contained)
        }
    }

    #[cfg(test)]
    thread_local! {
        /// A test's mount table, read in place of `/proc/self/mountinfo`
        /// once: the seam an unreadable table is planted through.
        pub(in crate::hands) static TABLE: std::cell::RefCell<Option<std::io::Result<Vec<u8>>>> =
            const { std::cell::RefCell::new(None) };
        /// A test's bound loop device list, read in place of `/sys/block`
        /// once: the seam planted loop backings or an unreadable `/sys/block`
        /// are tested through.
        pub(in crate::hands) static LOOPS: std::cell::RefCell<Option<LoopBackings>> =
            const { std::cell::RefCell::new(None) };
    }

    /// The mount table as `/proc/self/mountinfo` shows this namespace.
    fn table() -> std::io::Result<Vec<u8>> {
        #[cfg(test)]
        if let Some(planted) = TABLE.with_borrow_mut(Option::take) {
            return planted;
        }
        std::fs::read("/proc/self/mountinfo")
    }

    /// Every bound loop device's backing file under `/sys/block`.
    fn loops() -> LoopBackings {
        #[cfg(test)]
        if let Some(planted) = LOOPS.with_borrow_mut(Option::take) {
            return planted;
        }
        loop_backings()
    }
}

/// Check the same descriptors the namespace will bind. A source sealed
/// absent mounts nothing. The lookup order is also the namespace's.
#[cfg(target_os = "linux")]
pub(in crate::hands) fn confirm(
    home: &Path,
    sources: &[(PathBuf, PathBuf)],
    opened: &[(PathBuf, Option<std::os::fd::OwnedFd>)],
) -> Result<(), Bound> {
    use std::os::fd::AsFd;

    let mounted = Mounted::of(home)?;
    for (source, _) in sources {
        let (_, held) = opened
            .iter()
            .find(|(path, _)| path == source)
            .ok_or_else(|| Bound::Unmapped {
                at: source.clone(),
                cause: Unmapped::Unrecorded,
            })?;
        if let Some(held) = held {
            mounted.refuse(source, crate::hands::evidence::contained_in(held.as_fd()))?;
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
pub(in crate::hands) use linux::{LOOPS, TABLE};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod covered_tests;
