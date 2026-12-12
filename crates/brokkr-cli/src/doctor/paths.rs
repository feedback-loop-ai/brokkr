//! What a `brokkr doctor` report reads from disk, and its database line
//! (#374): the journal every other verb opens, or `none` where that
//! journal has no place (decision 0083 ruling 5).

use std::path::{Path, PathBuf};

use brokkr_store::Store;

use super::Report;
use crate::folder::{DoctorDefaults, FolderError};
use crate::store_target::read::{report_doctor, DoctorTarget};
use crate::store_target::{http, StoreTarget, StoreTargetError};

mod trees;

/// Resolved store backend for `brokkr doctor` before reporting.
pub(super) enum ResolvedStore<'a> {
    /// Legacy `--db` or default workspace/realm journal (read-write probe, #375).
    Sqlite(Result<PathBuf, &'a FolderError>),
    /// Explicit `--store sqlite:<path>` or `BROKKR_STORE_URL=sqlite:<path>`
    /// (strictly read-only probe, #1455).
    SqliteReadOnly(PathBuf),
    Fs(PathBuf),
    Postgres(brokkr_store_pg::PgConfig),
    Http(brokkr_store_http::Endpoint),
    Invalid(StoreTargetError),
}

impl<'a> ResolvedStore<'a> {
    pub(super) fn as_probe(&'a self) -> StoreProbe<'a> {
        match self {
            Self::Sqlite(db) => StoreProbe::Sqlite(db.as_deref().map_err(|err| *err)),
            Self::SqliteReadOnly(db) => StoreProbe::SqliteReadOnly(db),
            Self::Fs(dir) => StoreProbe::Fs(dir),
            Self::Postgres(cfg) => StoreProbe::Postgres(cfg),
            Self::Http(endpoint) => StoreProbe::Http(endpoint),
            Self::Invalid(err) => StoreProbe::Invalid(err),
        }
    }
}

/// Borrowed store backend checked by [`report_store`].
pub(super) enum StoreProbe<'a> {
    Sqlite(Result<&'a Path, &'a FolderError>),
    SqliteReadOnly(&'a Path),
    Fs(&'a Path),
    Postgres(&'a brokkr_store_pg::PgConfig),
    Http(&'a brokkr_store_http::Endpoint),
    Invalid(&'a StoreTargetError),
}

/// Resolve the store backend `brokkr doctor` inspects: explicit `--store`,
/// `--db`, or `--realms`, else ambient `BROKKR_STORE_URL`, else the map's or
/// default SQLite journal.
pub(super) fn resolve_store<'a>(
    db: Option<&Path>,
    store: Option<&str>,
    has_realms: bool,
    world: &Result<Option<brokkr_runtime::realms::World>, brokkr_runtime::realms::WorldError>,
    defaults: &'a DoctorDefaults,
) -> ResolvedStore<'a> {
    let from_db_flag = store.is_none() && db.is_some();
    if let Some(explicit) = StoreTarget::explicit_from_env(store, db, has_realms) {
        return match explicit {
            Ok(StoreTarget::Sqlite(path)) if from_db_flag => ResolvedStore::Sqlite(Ok(path)),
            Ok(StoreTarget::Sqlite(path)) => ResolvedStore::SqliteReadOnly(path),
            Ok(StoreTarget::Fs(dir)) => ResolvedStore::Fs(dir),
            Ok(StoreTarget::Postgres(cfg)) => ResolvedStore::Postgres(cfg),
            Ok(StoreTarget::Http(endpoint)) => ResolvedStore::Http(endpoint),
            Err(err) => ResolvedStore::Invalid(err),
        };
    }
    let default_db = match world {
        Ok(Some(world)) => Ok(world.journal()),
        _ => defaults.journal(),
    };
    ResolvedStore::Sqlite(default_db)
}

/// The paths a report reads, one parameter (decision 0071 ruling 10):
/// the journal or store target, the agent library, the adapters, the
/// secrets store, and the search path a launch here finds its boundary's
/// tool on.
pub(super) struct Paths<'a> {
    pub(super) db: StoreProbe<'a>,
    pub(super) library_root: &'a Path,
    pub(super) adapters_root: &'a Path,
    pub(super) secrets_store:
        &'a Result<brokkr_runtime::places::SecretsStore, brokkr_runtime::places::SecretsStoreError>,
    pub(super) search_path: &'a std::ffi::OsStr,
}

/// Dispatch doctor's store health check across SQLite, `sqlite:`, `fs:<dir>`,
/// and `postgres://` targets without creating files or mutating schema on
/// `--store` / `BROKKR_STORE_URL` probes.
pub(super) fn report_store(
    report: &mut Report,
    store: StoreProbe<'_>,
    secrets: &Result<
        brokkr_runtime::places::SecretsStore,
        brokkr_runtime::places::SecretsStoreError,
    >,
) {
    match store {
        StoreProbe::Sqlite(db) => report_database(report, db),
        StoreProbe::SqliteReadOnly(db) => report_sqlite_read_only(report, db),
        StoreProbe::Fs(dir) => report_doctor(report, DoctorTarget::Fs(dir)),
        StoreProbe::Postgres(cfg) => report_doctor(report, DoctorTarget::Postgres(cfg)),
        StoreProbe::Http(endpoint) => {
            report.ok(
                "database",
                format!("{} (HTTP store target)", http::label(endpoint)),
            );
            let name = brokkr_hands::secret::STORE_TOKEN_NAME;
            match secrets {
                Ok(place) => match http::token(place) {
                    Ok(_) => report.ok(name, format!("resolves from '{}'", place.path.display())),
                    Err(err) => report.missing(name, err.to_string()),
                },
                Err(err) => report.missing(name, err.to_string()),
            }
        }
        StoreProbe::Invalid(err) => report.missing("database", err.to_string()),
    }
}

/// Strictly read-only SQLite probe for `--store sqlite:<path>` and
/// `BROKKR_STORE_URL=sqlite:<path>`: never creates missing files or migrates
/// schema during a read-only doctor check.
fn report_sqlite_read_only(report: &mut Report, db: &Path) {
    match Store::open_read_only(db) {
        Ok(store) => {
            report.ok(
                "database",
                format!("{} opens (read-only verified)", db.display()),
            );
            report_summaries(report, &store);
            trees::report(report, &store);
        }
        Err(e) => report.missing("database", format!("{}: {e}", db.display())),
    }
}

/// Deliberately read-write, unlike every reading verb (#375): the probe
/// asks whether a run could write here, so it opens the way `brokkr run`
/// opens, creating, enabling WAL and migrating. A journal with no place
/// is a warning naming the refusal a run would give, and nothing is
/// created: doctor reports and never refuses (decision 0046's Addendum).
pub(super) fn report_database(report: &mut Report, db: Result<&Path, &FolderError>) {
    match db.map(|db| (db, Store::open(db))) {
        Ok((db, Ok(store))) => {
            report.ok(
                "database",
                format!("{} opens (WAL, append-only triggers)", db.display()),
            );
            report_summaries(report, &store);
            trees::report(report, &store);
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

#[cfg(test)]
mod http_tests {
    use super::*;
    use crate::store_target::http::ClientError;
    use brokkr_hands::secret::{store_set, STORE_TOKEN_NAME};
    use brokkr_runtime::places::{SecretsStore, SecretsStoreSource};
    use brokkr_store_http::Endpoint;

    #[test]
    fn doctor_reports_http_target_and_sealed_token_without_its_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.env");
        let store = SecretsStore {
            path: path.clone(),
            source: SecretsStoreSource::Flag,
        };
        assert!(matches!(http::token(&store), Err(ClientError::MissingToken(at)) if at == path));

        let endpoint = Endpoint::parse("https://journal.example.net/").unwrap();
        let secrets = Ok(store);
        let mut report = Report {
            healthy: true,
            lines: Vec::new(),
        };
        report_store(&mut report, StoreProbe::Http(&endpoint), &secrets);
        assert!(!report.healthy);
        let token = "this-token-must-stay-out-of-doctor";
        assert_eq!(store_set(&path, STORE_TOKEN_NAME, token).unwrap(), None);

        let mut report = Report {
            healthy: true,
            lines: Vec::new(),
        };
        report_store(&mut report, StoreProbe::Http(&endpoint), &secrets);
        assert!(report.healthy);
        let text = format!("{:?}", report.lines);
        assert!(text.contains("https://journal.example.net"));
        assert!(text.contains(&format!("resolves from '{}'", path.display())));
        assert!(!text.contains(token));
    }
}
