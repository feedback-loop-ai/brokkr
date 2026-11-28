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

use std::path::{Path, PathBuf};

use super::super::evidence::options::{whole, written_layers};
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
        mount_at: impl FnMut(&Path) -> Contained,
    ) -> Result<Mounted, Bound> {
        let records = load_records(root, table)?;
        refuse_interior_mount(&records, root)?;
        let places = place_and_check_overlays(&records, root, standing, mount_at)?;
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
    mount_at: impl FnMut(&Path) -> Contained,
) -> Result<Places, Bound> {
    let places =
        Places::of(root, standing, records, mount_at).map_err(|cause| Bound::Unmapped {
            at: root.to_path_buf(),
            cause,
        })?;
    refuse_overlay_layer(records, root, &places)?;
    Ok(places)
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
/// it, when its spelling overlaps `root`, or when its placement shows `root`
/// or its chain (#1091 ar21, H4a). Where placement decides, the refusal names
/// the spelled layer as the table shows it.
fn judge_overlay_layer(
    records: &[Record],
    point: &Path,
    layer: PathBuf,
    root: &Path,
    places: &Places,
) -> Result<(), Bound> {
    let Some(at) = place_at(records, &layer) else {
        return Err(Bound::Unmapped {
            at: layer,
            cause: Unmapped::Unrecorded,
        });
    };
    if overlapping(&layer, root) || places.shows(at.dev, &at.within) {
        return Err(Bound::OverlayWrite {
            point: point.to_path_buf(),
            layer,
            root: root.to_path_buf(),
        });
    }
    Ok(())
}

/// Place an absolute path `at` purely from the mount table: the record whose
/// mount point is `at`'s deepest ancestor by component (where several records
/// share that point, the last in table order, which is on top), giving that
/// record's device and its root joined with the way below its mount point
/// (#1091 ar21, H4).
pub(in crate::hands) fn place_at(records: &[Record], at: &Path) -> Option<Place> {
    let (record, below) = records
        .iter()
        .filter_map(|record| Some((record, at.strip_prefix(&record.point).ok()?)))
        .max_by_key(|(record, _)| record.point.components().count())?;
    Some(Place {
        dev: record.dev,
        within: record.root.join(below),
    })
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

fn placed_id(records: &[Record], mount: Contained, at: &Path) -> Result<(u64, Place), Unmapped> {
    let Contained::Mount(id) = mount else {
        return Err(Unmapped::Unnamed);
    };
    let record = records.iter().find(|record| record.id == id);
    let held = record.and_then(|record| Some((record, at.strip_prefix(&record.point).ok()?)));
    let (record, below) = held.ok_or(Unmapped::Unrecorded)?;
    Ok((
        id,
        Place {
            dev: record.dev,
            within: record.root.join(below),
        },
    ))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::Path;

    use super::{Bound, Mounted};
    use crate::hands::evidence::contained;

    impl Mounted {
        /// The mount table as `/proc/self/mountinfo` shows it now, and the
        /// root and its chain up to `/` placed in it. For each standing
        /// directory the kernel identifies the deepest visible mount, even
        /// where another record's mount point is shadowed.
        pub(in crate::hands) fn of(home: &Path) -> Result<Mounted, Bound> {
            let root = super::super::kept_root(home);
            let standing = (root.ancestors()).find(|at| at.symlink_metadata().is_ok());
            let standing = standing.unwrap_or(Path::new("/"));
            Mounted::of_table(&root, standing, table(), contained)
        }
    }

    #[cfg(test)]
    thread_local! {
        /// A test's mount table, read in place of `/proc/self/mountinfo`
        /// once: the seam an unreadable table is planted through.
        pub(in crate::hands) static TABLE: std::cell::RefCell<Option<std::io::Result<Vec<u8>>>> =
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
pub(in crate::hands) use linux::TABLE;

#[cfg(test)]
mod tests;
