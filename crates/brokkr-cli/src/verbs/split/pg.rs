//! PostgreSQL `journal migrate` and `journal reindex` handlers (decision 0128
//! ruling 5, #1455 Slice 1).

use std::path::{Path, PathBuf};

use brokkr_core::EventEnvelope;
use brokkr_store::ports::{
    export_canonical_ndjson, normalize_storage_path, reject_symlink_path, EventLog, FsEventLog,
    ProjectionStore, RunMetadata, SqlitePorts, SqliteProjectionStore,
};
use brokkr_store::Store;
use brokkr_store_pg::{PgConfig, PgStore};
use serde::Serialize;
use serde_json::Value;

use super::{verify_listing_parity, verify_projection_counts, ParityKind, SplitError};
use crate::store_target::{
    env_non_empty, parse_pg_with_password, FsStorePaths, StoreTarget, StoreTargetError,
    PGPASSWORD_ENV,
};
use crate::{open_journal, Access};

/// Typed source for `brokkr journal migrate`.
pub(super) enum MigrateSource {
    Sqlite(PathBuf),
    Fs(PathBuf),
}

/// Typed destination for `brokkr journal migrate`.
pub(super) enum MigrateDest {
    Fs(PathBuf),
    Postgres(PgConfig),
}

/// JSON report emitted by `brokkr journal migrate --to postgres://<user>@<host>/<db>`.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct PgMigrateReport {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) runs: u64,
    pub(super) events: u64,
}

/// JSON report emitted by `brokkr journal reindex --store postgres://<user>@<host>/<db>`.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct PgReindexReport {
    pub(super) store: String,
    pub(super) runs: u64,
    pub(super) events: u64,
}

pub(super) struct SourceRun {
    pub(super) run_id: String,
    pub(super) manifest: Value,
    pub(super) metadata: RunMetadata,
    pub(super) events: Vec<EventEnvelope>,
    pub(super) ndjson: String,
    pub(super) expected_listing: (String, String, String),
}

/// Parse `--from <SOURCE>` into a typed [`MigrateSource`].
pub(super) fn parse_migrate_source(raw: &str) -> Result<MigrateSource, SplitError> {
    match StoreTarget::parse(raw, None)? {
        StoreTarget::Sqlite(path) => Ok(MigrateSource::Sqlite(path)),
        StoreTarget::Fs(dir) => Ok(MigrateSource::Fs(dir)),
        StoreTarget::Postgres(_) => Err(SplitError::UnsupportedMigration(
            "migrating from postgres:// is not supported in this release",
        )),
    }
}

/// Parse `--to <DEST>` into a typed [`MigrateDest`], resolving `PGPASSWORD`
/// when a PostgreSQL URL omits an embedded password.
pub(super) fn parse_migrate_dest(
    raw: &str,
    pgpassword: Option<&str>,
) -> Result<MigrateDest, SplitError> {
    if raw.starts_with("postgres://") || raw.starts_with("postgresql://") {
        let cfg = parse_pg_with_password(raw, pgpassword).map_err(StoreTargetError::from)?;
        return Ok(MigrateDest::Postgres(cfg));
    }
    if let Some(dir) = raw.strip_prefix("fs:") {
        if dir.is_empty() {
            return Err(StoreTargetError::EmptyPath("fs:").into());
        }
        return Ok(MigrateDest::Fs(PathBuf::from(dir)));
    }
    if raw.starts_with("sqlite:") {
        return Err(SplitError::UnsupportedMigration(
            "migrating into sqlite: is not supported; pass a directory, fs:<dir>, or postgres://",
        ));
    }
    Ok(MigrateDest::Fs(PathBuf::from(raw)))
}

/// Resolve `--to` using the process `PGPASSWORD` environment variable.
pub(super) fn parse_migrate_dest_env(raw: &str) -> Result<MigrateDest, SplitError> {
    let pw = env_non_empty(PGPASSWORD_ENV);
    parse_migrate_dest(raw, pw.as_deref())
}

/// Migrate all runs from monolithic SQLite or local split `fs:<dir>` into an
/// empty target PostgreSQL database with full manifest, stream, canonical
/// NDJSON, count, and listing parity verification.
pub(super) fn migrate_to_postgres(
    source: &MigrateSource,
    cfg: &PgConfig,
) -> Result<PgMigrateReport, SplitError> {
    let (from_label, runs) = collect_source_runs(source)?;
    let (pg, redacted) = connect_pg(cfg)?;
    if !pg.list_run_ids()?.is_empty() || !pg.list_runs()?.is_empty() {
        return Err(SplitError::PgTargetNotEmpty(redacted));
    }
    let total_events = import_source_runs(&pg, &runs)?;
    let indexed_events = pg.rebuild_from(&pg)?;
    let _ = pg.sync_cooldowns_from(&pg)?;
    verify_pg_parity(&pg, &runs, total_events, indexed_events)?;
    Ok(PgMigrateReport {
        from: from_label,
        to: redacted,
        runs: runs.len() as u64,
        events: total_events,
    })
}

fn collect_source_runs(source: &MigrateSource) -> Result<(String, Vec<SourceRun>), SplitError> {
    match source {
        MigrateSource::Sqlite(path) => {
            let store = open_journal(path, Access::Read)
                .map_err(|err| SplitError::SourceOpen(err.to_string()))?;
            Ok((path.display().to_string(), collect_sqlite_runs(&store)?))
        }
        MigrateSource::Fs(dir) => {
            let (normalized, collected) = collect_fs_runs(dir)?;
            Ok((format!("fs:{}", normalized.display()), collected))
        }
    }
}

fn import_source_runs(pg: &PgStore, runs: &[SourceRun]) -> Result<u64, SplitError> {
    let mut total_events = 0u64;
    for run in runs {
        if run.events.is_empty() {
            pg.create_run_with_metadata(&run.run_id, &run.manifest, &run.metadata)?;
        } else {
            pg.import_run_stream(&run.run_id, &run.manifest, &run.events)?;
        }
        total_events += run.events.len() as u64;
    }
    Ok(total_events)
}

fn connect_pg(cfg: &PgConfig) -> Result<(PgStore, String), SplitError> {
    let redacted = cfg.redacted_url();
    let pg = PgStore::connect(cfg).map_err(|source| SplitError::Postgres {
        target: redacted.clone(),
        source,
    })?;
    Ok((pg, redacted))
}

/// Rebuild PostgreSQL projections (`PgProjectionStore`) from `PgEventLog`.
pub(super) fn reindex_postgres(cfg: &PgConfig) -> Result<PgReindexReport, SplitError> {
    let (pg, redacted) = connect_pg(cfg)?;
    let events = pg.rebuild_from(&pg)?;
    let runs = pg.list_runs()?.len() as u64;
    Ok(PgReindexReport {
        store: redacted,
        runs,
        events,
    })
}

fn collect_sqlite_runs(store: &Store) -> Result<Vec<SourceRun>, SplitError> {
    let ports = SqlitePorts::new(store);
    store.read_snapshot(|| {
        let listed = store.list_runs()?;
        let mut out = Vec::with_capacity(listed.len());
        for (order, (run_id, feature, created_at)) in listed.into_iter().enumerate() {
            let manifest = ports.manifest(&run_id)?;
            let metadata = RunMetadata {
                feature,
                created_at,
                list_order: Some(order as u64),
            };
            let events = ports.read_stream(&run_id, 1)?;
            let ndjson = store.export_ndjson(&run_id)?;
            let (exp_feature, exp_created) =
                SqliteProjectionStore::resolve_listing(&events, Some(&manifest), Some(&metadata));
            let expected_listing = (
                run_id.clone(),
                exp_feature.to_string(),
                exp_created.to_string(),
            );
            out.push(SourceRun {
                run_id,
                manifest,
                metadata,
                events,
                ndjson,
                expected_listing,
            });
        }
        Ok(out)
    })
}

fn collect_fs_runs(dir: &Path) -> Result<(PathBuf, Vec<SourceRun>), SplitError> {
    let root = normalize_storage_path(dir).map_err(super::map_path_err)?;
    let Some(meta) = reject_symlink_path(&root).map_err(super::map_path_err)? else {
        return Err(SplitError::RunsDirMissing(root));
    };
    if !meta.is_dir() {
        return Err(SplitError::RunsPathNotDirectory(root));
    }
    let paths = FsStorePaths::of(&root);
    let log = FsEventLog::open_read_only(&paths.runs)?;
    let mut out = Vec::new();
    for (order, run_id) in log.list_run_ids()?.into_iter().enumerate() {
        let manifest = log.manifest(&run_id)?;
        let stored_meta = log.run_metadata(&run_id)?;
        let events = log.read_stream(&run_id, 1)?;
        let ndjson = export_canonical_ndjson(&events)?;
        let (exp_feature, exp_created) = {
            let (f, c) = SqliteProjectionStore::resolve_listing(
                &events,
                Some(&manifest),
                stored_meta.as_ref(),
            );
            (f.to_string(), c.to_string())
        };
        let metadata = stored_meta.unwrap_or_else(|| RunMetadata {
            feature: exp_feature.clone(),
            created_at: exp_created.clone(),
            list_order: Some(order as u64),
        });
        let expected_listing = (run_id.clone(), exp_feature, exp_created);
        out.push(SourceRun {
            run_id,
            manifest,
            metadata,
            events,
            ndjson,
            expected_listing,
        });
    }
    Ok((root, out))
}

pub(super) fn verify_pg_parity(
    pg: &PgStore,
    runs: &[SourceRun],
    total_events: u64,
    indexed_events: u64,
) -> Result<(), SplitError> {
    for run in runs {
        verify_single_pg_run(pg, run)?;
    }
    let mut expected_list: Vec<(String, String, String)> =
        runs.iter().map(|r| r.expected_listing.clone()).collect();
    expected_list.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
    let indexed_list = pg.list_runs()?;
    verify_projection_counts((
        expected_list.len(),
        total_events,
        indexed_list.len(),
        indexed_events,
    ))?;
    verify_listing_parity(&expected_list, &indexed_list)
}

fn verify_single_pg_run(pg: &PgStore, run: &SourceRun) -> Result<(), SplitError> {
    let pg_manifest = pg.manifest(&run.run_id)?;
    if serde_json::to_vec(&pg_manifest)? != serde_json::to_vec(&run.manifest)? {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::Manifest,
            run_id: run.run_id.clone(),
        });
    }
    let pg_events = pg.read_stream(&run.run_id, 1)?;
    if serde_json::to_vec(&pg_events)? != serde_json::to_vec(&run.events)? {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::EventStream,
            run_id: run.run_id.clone(),
        });
    }
    let pg_ndjson = export_canonical_ndjson(&pg_events)?;
    if pg_ndjson != run.ndjson {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::CanonicalNdjson,
            run_id: run.run_id.clone(),
        });
    }
    Ok(())
}
