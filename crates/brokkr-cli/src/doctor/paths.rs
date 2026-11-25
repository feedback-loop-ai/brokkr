//! What a `brokkr doctor` report reads from disk, and its database line
//! (#374): the journal every other verb opens, or `none` where that
//! journal has no place (decision 0083 ruling 5).

use std::path::Path;

use brokkr_store::Store;

use super::Report;
use crate::folder::FolderError;

mod trees;

/// The paths a report reads, one parameter (decision 0071 ruling 10):
/// the journal, or why it has none, the agent library, the adapters and
/// the secrets store.
pub(super) struct Paths<'a> {
    pub(super) db: Result<&'a Path, &'a FolderError>,
    pub(super) workspace: Option<&'a Path>,
    pub(super) library_root: &'a Path,
    pub(super) adapters_root: &'a Path,
    pub(super) secrets_store: &'a Path,
}

/// Deliberately read-write, unlike every reading verb (#375): the probe
/// asks whether a run could write here, so it opens the way `brokkr run`
/// opens, creating, enabling WAL and migrating. A journal with no place
/// is a warning naming the refusal a run would give, and nothing is
/// created: doctor reports and never refuses (decision 0046's Addendum).
pub(super) fn report_database(
    report: &mut Report,
    db: Result<&Path, &FolderError>,
    workspace: Option<&Path>,
) {
    match db.map(|db| (db, Store::open(db))) {
        Ok((db, Ok(store))) => {
            report.ok(
                "database",
                format!("{} opens (WAL, append-only triggers)", db.display()),
            );
            report_summaries(report, &store);
            let local = workspace
                .and_then(|path| crate::verbs::sweep::workspace_state(path).ok().flatten());
            let state = local
                .as_ref()
                .map(|(state, keyed)| (state.as_path(), keyed));
            trees::report(report, &store, state);
        }
        Ok((db, Err(e))) => report.missing("database", format!("{}: {e}", db.display())),
        Err(none) => report.warn("database", format!("none: {none}")),
    }
}

/// The trees at the old layout positions of the run state a launch from
/// `workspace` writes in, listed read-only and never counted or removed
/// (#1091 ar15, H1). A workspace whose layout cannot be read lists none:
/// the folder lines already say why.
pub(super) fn report_legacy(report: &mut Report, workspace: &Path) {
    let state = brokkr_runtime::places::run_state(workspace)
        .or_else(|refused| crate::verbs::sweep::refused_legacy_state(&refused).ok_or(refused));
    trees::report_legacy(report, state.as_deref().unwrap_or(workspace));
}

/// Every run whose summary row stands at its head and is not its fold's
/// (decision 0089 ruling 4), and every run that does not load wherever
/// its row stands (ruling 7: the sweep reads every run whole), read one
/// run at a time after the open has caught up what fell behind: each a
/// failure, since such a row is a bug or an edit and never a lag, and
/// such a run is corrupt. So is every run whose event index is not what
/// its events project to, wherever its summary row stands, since the
/// trigger keeps an index row and it never lags, and every run the index
/// holds rows of that the journal does not. So is every run whose seat
/// rows stand at its head and are not its fold's, and every run the seat
/// summary holds rows or a seat head of that the journal does not; seat
/// rows behind their head are a lag, as a summary row behind its head is.
/// A summary the journal cannot be read for at all is one too. A journal
/// whose every row agrees adds no line.
fn report_summaries(report: &mut Report, store: &Store) {
    match store.summary_disagreements() {
        Ok(found) => {
            for disagreement in found {
                report.missing("summary", disagreement.to_string());
            }
        }
        Err(error) => report.missing("summary", format!("not read: {error}")),
    }
}

#[cfg(test)]
mod tests;
