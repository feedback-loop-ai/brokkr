//! Doctor's lines for the trees under a recorded root (decision 0104
//! rulings 6 and 7): a directory no open `seat_trees` row names is listed
//! with its size, and every tree the sweep would keep is listed with the
//! sweep's own reason. Both are warnings, never refusals, and neither
//! removes anything: the row is the sweep's only work list.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

// #1091 ar14, L1: a seat tree is counted only from its admitted seat
// scratch root's held descriptor, never through its path.
use brokkr_protocol::hands::{self, count_seat_tree, SeatScratch};
use brokkr_protocol::tree::{Counted, TreeError};
use brokkr_runtime::sweep;
use brokkr_store::{SeatTree, Store, StoreError};

use crate::doctor::Report;
use crate::render::Safe;

/// Report each directory under a root the seat-tree rows name that no open
/// row names, then each tree the sweep would keep with its reason. A
/// journal with no rows adds no line.
pub(super) fn report(report: &mut Report, store: &Store, state: Option<sweep::Workspace<'_>>) {
    let (rows, open) = match rows(store) {
        Ok(rows) => rows,
        Err(error) => {
            report.warn("tree", format!("not read: {error}"));
            return;
        }
    };
    // #1091 ar15, H1: a root at an old layout position is never read; its
    // rows' trees are kept by the sweep and said below, uncounted.
    let roots = by_root(&rows, &open).into_iter();
    for (root, named) in roots.filter(|(root, _)| !hands::legacy_seat_root(root)) {
        list(report, &root, &named);
    }
    report_kept(report, store, state);
}

/// Each tree at an old layout position of the run state `state`, listed
/// read-only following no link, never counted or removed (#1091 ar15, H1:
/// [`hands::legacy_trees`]): a warning naming the path for the operator to
/// remove by hand, or the link that stands on its chain.
pub(super) fn report_legacy(report: &mut Report, state: &Path) {
    for found in hands::legacy_trees(state) {
        let kept = sweep::Kept::legacy(found);
        legacy_line(report, kept.path(), &kept.reason());
    }
}

/// One tree the engine never counts: its path and the sweep's reason.
fn legacy_line(report: &mut Report, path: &Path, reason: &str) {
    let named = safe(&path.display().to_string());
    report.warn("tree", format!("{named}: kept: {}", safe(reason)));
}

/// Each tree the sweep would keep, by the sweep's own derivation, with its
/// reason and the bytes the count gives; one at an old layout position
/// uncounted (#1091 ar15, H1). Doctor only paints the verdict.
fn report_kept(report: &mut Report, store: &Store, state: Option<sweep::Workspace<'_>>) {
    match sweep::kept_in(store, state) {
        Ok(kept) => kept
            .into_iter()
            .for_each(|kept| kept_warning(report, &kept)),
        Err(error) => report.warn("tree", format!("kept trees not read: {error}")),
    }
}

fn kept_warning(report: &mut Report, kept: &sweep::Kept) {
    match kept.is_legacy() {
        true => legacy_line(report, kept.path(), &kept.reason()),
        false => kept_line(report, kept.path(), &kept.reason()),
    }
}

/// Every seat-tree row, across every run, in run-list order, and the seqs
/// of the rows still open: a row a `tree_sweeps` row closed is not one of
/// them, so a tree recreated at its path is visible.
fn rows(store: &Store) -> Result<(Vec<SeatTree>, BTreeSet<i64>), StoreError> {
    let open: BTreeSet<i64> = store
        .open_seat_trees()?
        .into_iter()
        .map(|row| row.seq)
        .collect();
    let mut rows = Vec::new();
    for (run, _, _) in store.list_runs()? {
        rows.extend(store.seat_trees(&run)?);
    }
    Ok((rows, open))
}

/// Each recorded root, and the attempt names its rows give, the open ones
/// apart from those a sweep already closed.
#[derive(Default)]
struct Named {
    open: BTreeSet<OsString>,
    closed: BTreeSet<OsString>,
}

/// Each recorded root, and the attempt names its rows give under it.
fn by_root(rows: &[SeatTree], open: &BTreeSet<i64>) -> BTreeMap<PathBuf, Named> {
    let mut roots: BTreeMap<PathBuf, Named> = BTreeMap::new();
    for row in rows {
        let named = roots.entry(row.root.clone()).or_default();
        let names = match open.contains(&row.seq) {
            true => &mut named.open,
            false => &mut named.closed,
        };
        names.insert(OsString::from(&row.attempt_id));
    }
    roots
}

/// Each directory under `root` no open row names, with the bytes the walk
/// counts. A directory only a closed row names is named as such. A root
/// that is not its own canonical path is named as the sweep sees it,
/// because every row under it is kept; a root that is gone adds no line. A
/// file, a link, an entry that vanished and an unreadable root add no
/// line; nothing is removed.
fn list(report: &mut Report, root: &Path, named: &Named) {
    list_with(report, root, named, || {});
}

/// Admit the scratch root before the seam can change its path. Names,
/// stat and counts after the seam go through the admitted descriptor.
fn list_with(report: &mut Report, root: &Path, named: &Named, admitted: impl FnOnce()) {
    match std::fs::canonicalize(root) {
        Ok(canonical) if canonical.as_os_str() == root.as_os_str() => {}
        Ok(_) => {
            report.warn(
                "tree",
                format!(
                    "{}: not its own canonical path, so the sweep keeps its trees",
                    safe(&root.display().to_string())
                ),
            );
            return;
        }
        Err(_) => return,
    }
    let Ok(Some(held)) = SeatScratch::open(root) else {
        return;
    };
    admitted();
    list_held_with(report, root, named, &held, SeatScratch::is_directory);
}

fn list_held_with(
    report: &mut Report,
    root: &Path,
    named: &Named,
    held: &SeatScratch,
    directory: impl Fn(&SeatScratch, &OsStr) -> bool,
) {
    let Ok(entries) = held.names() else {
        return;
    };
    for name in entries {
        if named.open.contains(&name) || !directory(held, &name) {
            continue;
        }
        let saying = match named.closed.contains(&name) {
            true => "named only by a closed seat tree",
            false => "named by no seat tree",
        };
        line_saying(report, &root.join(&name), saying, held.count(&name));
    }
}

/// One unrecorded tree's warning, through the same paint path as the
/// held listing. A test drives the gone and refused count cases.
#[cfg(test)]
fn line(report: &mut Report, path: &Path) {
    line_saying(report, path, "named by no seat tree", count_seat_tree(path));
}

fn line_saying(
    report: &mut Report,
    path: &Path,
    saying: &str,
    count: Result<Option<Counted>, TreeError>,
) {
    let named = safe(&path.display().to_string());
    match count {
        Ok(Some(counted)) => match counted.unreadable {
            Some(_) => report.warn(
                "tree",
                format!("{named}: at least {} bytes, {saying}", counted.bytes),
            ),
            None => report.warn(
                "tree",
                format!("{named}: {} bytes, {saying}", counted.bytes),
            ),
        },
        Ok(None) => report.warn("tree", format!("{named}: gone before the count, {saying}")),
        Err(error) => report.warn(
            "tree",
            format!("the count failed: {}", safe(&error.to_string())),
        ),
    }
}

/// One kept tree's warning: the path and the sweep's reason through
/// `safe`, then the size. A count that refuses, finds the tree gone or
/// reads only a lower bound still names the tree and its reason.
pub(super) fn kept_line(report: &mut Report, path: &Path, reason: &str) {
    let named = safe(&path.display().to_string());
    let reason = safe(reason);
    match count_seat_tree(path) {
        Ok(Some(counted)) => match counted.unreadable {
            Some(_) => report.warn(
                "tree",
                format!("{named}: at least {} bytes, kept: {reason}", counted.bytes),
            ),
            None => report.warn(
                "tree",
                format!("{named}: {} bytes, kept: {reason}", counted.bytes),
            ),
        },
        Ok(None) => report.warn(
            "tree",
            format!("{named}: gone before the count, kept: {reason}"),
        ),
        Err(error) => report.warn(
            "tree",
            format!(
                "{named}: the count failed: {}, kept: {reason}",
                safe(&error.to_string())
            ),
        ),
    }
}

fn safe(text: &str) -> String {
    Safe::new(text).as_str().to_string()
}

#[cfg(test)]
mod tests;
