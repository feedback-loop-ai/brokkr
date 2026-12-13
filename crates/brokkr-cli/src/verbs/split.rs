//! Local split-backend journal verbs (decision 0128 ruling 4, Slice 2):
//! `journal reindex` rebuilds a disposable SQLite projection database
//! (`index.db`) from an [`FsEventLog`] runs directory, and `journal migrate`
//! migrates all runs from a monolithic `forge.db` into a split layout with
//! canonical NDJSON parity verification.

use std::fmt::Arguments;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use brokkr_core::canonical::ZERO_HASH;
use brokkr_store::ports::{
    normalize_storage_path, reject_symlink, reject_symlink_path, sqlite_sidecar_path, sync_dir,
    EventLog, FsEventLog, ProjectionStore, RunMetadata, SqlitePorts, SqliteProjectionStore,
};
use brokkr_store::{Store, StoreError};
use serde::Serialize;
use serde_json::Value;

use crate::cli_args::JournalArgs;
use crate::store_target::{StoreTarget, StoreTargetError};
use crate::{journal_of, open_journal, Access, Exit};

mod pg;

/// Split-backend journal subcommands dispatched through `GroupedCmd::Split`.
pub(crate) enum SplitCmd {
    Reindex(ReindexArgs),
    Migrate(MigrateArgs),
}

/// Typed failures for `brokkr journal reindex` and `brokkr journal migrate`
/// (decision 0071 ruling 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParityKind {
    Manifest,
    EventStream,
    CanonicalNdjson,
    RunMetadata,
    Listing,
}

impl ParityKind {
    fn as_str(self) -> &'static str {
        match self {
            ParityKind::Manifest => "manifest",
            ParityKind::EventStream => "event stream",
            ParityKind::CanonicalNdjson => "canonical NDJSON",
            ParityKind::RunMetadata => "run metadata",
            ParityKind::Listing => "run listing",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SplitError {
    #[error("runs directory '{}' does not exist", .0.display())]
    RunsDirMissing(PathBuf),
    #[error("refusing symlink at '{}'", .0.display())]
    SymlinkRefused(PathBuf),
    #[error("runs path '{}' is not a directory", .0.display())]
    RunsPathNotDirectory(PathBuf),
    #[error("index path '{}' is a directory", .0.display())]
    IndexPathIsDirectory(PathBuf),
    #[error("invalid path '{}'", .0.display())]
    InvalidPath(PathBuf),
    #[error("migration destination '{}' is not a directory", .0.display())]
    TargetNotDirectory(PathBuf),
    #[error("migration destination '{}' is not empty", .0.display())]
    TargetNotEmpty(PathBuf),
    #[error("migration destination '{}' has no parent directory", .0.display())]
    TargetHasNoParent(PathBuf),
    #[error("failed to remove SQLite sidecar '{}': {source}", path.display())]
    SidecarRemovalFailed {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("migration publish failed ({source}) and rollback failed ({rollback})")]
    PublishRollbackFailed {
        #[source]
        source: std::io::Error,
        rollback: std::io::Error,
    },
    #[error("{} parity mismatch for run '{run_id}'", kind.as_str())]
    ParityMismatch { kind: ParityKind, run_id: String },
    #[error("migration projection mismatch: expected {expected_runs} runs / {expected_events} events, indexed {indexed_runs} / {indexed_events}")]
    ProjectionMismatch {
        expected_runs: usize,
        expected_events: u64,
        indexed_runs: usize,
        indexed_events: u64,
    },
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("migration destination PostgreSQL database '{0}' is not empty")]
    PgTargetNotEmpty(String),
    #[error("postgres store '{target}': {source}")]
    Postgres {
        target: String,
        #[source]
        source: brokkr_store_pg::PgError,
    },
    #[error("{0}")]
    StoreTarget(#[from] StoreTargetError),
    #[error("journal reindex requires a split fs:<dir> or postgres:// target, not sqlite:")]
    UnsupportedReindexTarget,
    #[error("{0}")]
    UnsupportedMigration(&'static str),
    #[error("source journal '{}': {source}", path.display())]
    SourceOpen {
        path: PathBuf,
        #[source]
        source: StoreError,
    },
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

/// `brokkr journal reindex`: rebuild read-model projections from the event log
/// (`index.db` from a filesystem `runs` directory, or PostgreSQL projections
/// via `--store postgres://<user>@<host>/<db>`).
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct ReindexArgs {
    /// The filesystem event-log runs directory to read from (default:
    /// `runs` beside the workspace journal).
    #[arg(long)]
    pub(crate) runs: Option<PathBuf>,
    /// The disposable SQLite projection index database to rebuild (default:
    /// `index.db` beside the workspace journal).
    #[arg(long)]
    pub(crate) index: Option<PathBuf>,
    /// Storage backend target (`fs:<dir>`, `postgres://`, or `https://`).
    /// Falls back to `BROKKR_STORE_URL` when `--store`, `--db`, `--realms`, `--runs`, and
    /// `--index` are all omitted.
    #[arg(long, value_name = "TARGET", conflicts_with_all = ["db", "runs", "index"])]
    pub(crate) store: Option<String>,
    /// Operator-side secrets store for HTTP store tokens (default: workspace
    /// store if it exists, else host store if it exists, else
    /// .brokkr/state/secrets.env or .forge/secrets.env).
    #[arg(long)]
    pub(crate) secrets_file: Option<PathBuf>,
    #[command(flatten)]
    pub(crate) journal: JournalArgs,
}

/// `brokkr journal migrate`: migrate all runs from monolithic SQLite
/// (`forge.db`) or local split `fs:<dir>` into a split layout (`<to>/runs` +
/// `<to>/index.db`) or a PostgreSQL database (`postgres://<user>@<host>/<db>`), verifying
/// canonical NDJSON and projection parity without modifying the source.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct MigrateArgs {
    /// Optional source store (`sqlite:<path>` or `fs:<dir>`). Omit to read the
    /// workspace SQLite journal (`--db` or default).
    #[arg(long, value_name = "SOURCE", conflicts_with = "db")]
    pub(crate) from: Option<String>,
    /// Destination directory / `fs:<dir>` (must be absent or empty) or target
    /// PostgreSQL URL (`postgres://<user>@<host>/<db>`, must be empty).
    #[arg(long)]
    pub(crate) to: String,
    #[command(flatten)]
    pub(crate) journal: JournalArgs,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct ReindexReport {
    runs_dir: String,
    index: String,
    runs: u64,
    events: u64,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct PortReindexReport {
    store: String,
    runs: u64,
    events: u64,
}

impl PortReindexReport {
    fn rebuild(
        store: String,
        log: &dyn EventLog,
        projections: &dyn ProjectionStore,
    ) -> Result<Self, StoreError> {
        let events = projections.rebuild_from(log)?;
        let runs = projections.list_runs()?.len() as u64;
        Ok(Self {
            store,
            runs,
            events,
        })
    }

    fn print(&self) -> Result<ExitCode> {
        print_report(
            self,
            format_args!(
                "reindexed {} runs ({} events) in {}",
                self.runs, self.events, self.store
            ),
        )
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct MigrateReport {
    from: String,
    to: String,
    runs_dir: String,
    index: String,
    runs: u64,
    events: u64,
}

struct StagedDb {
    path: PathBuf,
    keep: bool,
}

impl StagedDb {
    fn new(parent: &Path) -> Result<Self, SplitError> {
        let file = tempfile::Builder::new()
            .prefix(".brokkr-index-rebuild-")
            .suffix(".db")
            .tempfile_in(parent)?;
        let path = file.into_temp_path().keep().map_err(|e| e.error)?;
        Ok(Self { path, keep: false })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.keep = true;
    }
}

impl Drop for StagedDb {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
            let _ = remove_sidecars_checked(&self.path);
        }
    }
}

struct PreparedTarget {
    normalized: PathBuf,
    parent: PathBuf,
    in_place: bool,
}

struct PreparedIndex {
    normalized: PathBuf,
    parent: PathBuf,
}

/// Dispatch `brokkr journal reindex` or `brokkr journal migrate`.
pub(crate) fn run(workspace: &Path, command: SplitCmd) -> Result<ExitCode> {
    match command {
        SplitCmd::Reindex(args) => reindex(workspace, args),
        SplitCmd::Migrate(args) => migrate(workspace, args),
    }
}

/// `brokkr journal reindex [--store <target>] [--runs <dir>] [--index <path>]`.
pub(crate) fn reindex(
    workspace: &Path,
    ReindexArgs {
        runs,
        index,
        store,
        secrets_file,
        journal,
    }: ReindexArgs,
) -> Result<ExitCode> {
    let has_local_flag = [&runs, &index, &journal.db]
        .into_iter()
        .any(Option::is_some);
    let explicit = (!has_local_flag)
        .then(|| StoreTarget::explicit_from_env(store.as_deref(), None, journal.realms.is_some()))
        .flatten();
    match explicit {
        Some(target) => {
            crate::validate_realms(workspace, journal.realms.as_deref())?;
            reindex_explicit(workspace, target?, secrets_file.as_deref())
        }
        None => reindex_local(workspace, runs, index, journal),
    }
}

fn reindex_explicit(
    workspace: &Path,
    target: StoreTarget,
    secrets_file: Option<&Path>,
) -> Result<ExitCode> {
    match target {
        StoreTarget::Postgres(cfg) => pg::reindex_postgres(&cfg)?.print(),
        StoreTarget::Fs(dir) => {
            let paths = crate::store_target::FsStorePaths::of(&dir);
            reindex_split(&paths.runs, &paths.index)
        }
        StoreTarget::Http(endpoint) => {
            let store = crate::store_target::http::connect(workspace, &endpoint, secrets_file)?;
            PortReindexReport::rebuild(crate::store_target::http::label(&endpoint), &store, &store)?
                .print()
        }
        StoreTarget::Sqlite(_) => Err(SplitError::UnsupportedReindexTarget.into()),
    }
}

fn reindex_local(
    workspace: &Path,
    runs: Option<PathBuf>,
    index: Option<PathBuf>,
    journal: JournalArgs,
) -> Result<ExitCode> {
    let (runs_dir, index_path) = resolve_split_paths(workspace, runs, index, journal)?;
    reindex_split(&runs_dir, &index_path)
}

/// Rebuild the split layout's index from its runs directory and report it.
fn reindex_split(runs_dir: &Path, index_path: &Path) -> Result<ExitCode> {
    let report = reindex_report(runs_dir, index_path)?;
    print_report(
        &report,
        format_args!(
            "reindexed {} runs ({} events) from {} into {}",
            report.runs, report.events, report.runs_dir, report.index
        ),
    )
}

/// How a split verb ends: its report as JSON on stdout, then its summary on
/// stderr.
fn print_report(report: &impl Serialize, summary: Arguments<'_>) -> Result<ExitCode> {
    println!("{}", serde_json::to_string_pretty(report)?);
    eprintln!("{summary}");
    Ok(Exit::Completed.into())
}

/// [`print_report`] for a migration, whichever backend it wrote.
fn print_migrated(
    report: &impl Serialize,
    (runs, events): (u64, u64),
    (from, to): (&str, &str),
) -> Result<ExitCode> {
    print_report(
        report,
        format_args!("migrated {runs} runs ({events} events) from {from} to {to}"),
    )
}

fn reindex_report(runs_dir: &Path, index_path: &Path) -> Result<ReindexReport, SplitError> {
    let normalized_runs = ensure_existing_runs_dir(runs_dir)?;
    let target = prepare_index_target(index_path)?;
    let log = FsEventLog::open(&normalized_runs)?;
    let mut staged = StagedDb::new(&target.parent)?;
    let projections = SqliteProjectionStore::open(staged.path())?;
    let events = projections.rebuild_from(&log)?;
    let runs = projections.list_runs()?.len() as u64;
    drop(projections);
    remove_sidecars_checked(staged.path())?;
    publish_staged_index_with(&mut staged, &target, |src, dst| fs::rename(src, dst))?;
    Ok(ReindexReport {
        runs_dir: normalized_runs.display().to_string(),
        index: target.normalized.display().to_string(),
        runs,
        events,
    })
}

fn publish_staged_index_with(
    staged: &mut StagedDb,
    target: &PreparedIndex,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), SplitError> {
    rename(staged.path(), &target.normalized)?;
    staged.disarm();
    remove_sidecars_checked(&target.normalized)?;
    fsync_dir(&target.parent)?;
    Ok(())
}

#[cfg(test)]
fn reindex_paths(runs_dir: &Path, index_path: &Path) -> Result<(u64, u64), SplitError> {
    let report = reindex_report(runs_dir, index_path)?;
    Ok((report.runs, report.events))
}

/// `brokkr journal migrate [--from <source>] --to <dest>`.
pub(crate) fn migrate(
    workspace: &Path,
    MigrateArgs { from, to, journal }: MigrateArgs,
) -> Result<ExitCode> {
    let source = match from {
        Some(raw) => {
            crate::validate_realms(workspace, journal.realms.as_deref())?;
            pg::parse_migrate_source(&raw)?
        }
        None => pg::MigrateSource::Sqlite(journal_of(workspace, journal.realms, journal.db)?),
    };
    match pg::parse_migrate_dest_env(&to)? {
        pg::MigrateDest::Postgres(cfg) => {
            let report = pg::migrate_to_postgres(&source, &cfg)?;
            let (counts, ends) = ((report.runs, report.events), (&*report.from, &*report.to));
            print_migrated(&report, counts, ends)
        }
        pg::MigrateDest::Fs(dest_dir) => {
            let pg::MigrateSource::Sqlite(from_db) = source else {
                return Err(SplitError::UnsupportedMigration(
                    "migrating from fs:<dir> requires a postgres:// destination",
                )
                .into());
            };
            let store = open_journal(&from_db, Access::Read)?;
            let report = migrate_report(&store, &from_db, &dest_dir)?;
            let (counts, ends) = ((report.runs, report.events), (&*report.from, &*report.to));
            print_migrated(&report, counts, ends)
        }
    }
}

fn migrate_report(store: &Store, from: &Path, to: &Path) -> Result<MigrateReport, SplitError> {
    let (normalized_to, runs, events) = migrate_store(store, to)?;
    let runs_dir = normalized_to.join("runs");
    let index_path = normalized_to.join("index.db");
    Ok(MigrateReport {
        from: from.display().to_string(),
        to: normalized_to.display().to_string(),
        runs_dir: runs_dir.display().to_string(),
        index: index_path.display().to_string(),
        runs,
        events,
    })
}

fn migrate_store(store: &Store, to: &Path) -> Result<(PathBuf, u64, u64), SplitError> {
    let target = prepare_migration_target(to)?;
    let staging = tempfile::Builder::new()
        .prefix(".brokkr-migrate-")
        .tempdir_in(&target.parent)?;
    let (runs, events) = stage_migration(store, staging.path())?;
    publish_staged_migration(staging, &target)?;
    Ok((target.normalized, runs, events))
}

fn publish_staged_migration(
    staging: tempfile::TempDir,
    target: &PreparedTarget,
) -> Result<(), SplitError> {
    publish_staged_migration_with(staging, target, |src, dst| fs::rename(src, dst))
}

fn publish_staged_migration_with(
    staging: tempfile::TempDir,
    target: &PreparedTarget,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), SplitError> {
    if !target.in_place {
        rename(staging.path(), &target.normalized)?;
        let _ = staging.keep();
        fsync_dir(&target.parent)?;
        return Ok(());
    }
    let src_runs = staging.path().join("runs");
    let dst_runs = target.normalized.join("runs");
    rename(&src_runs, &dst_runs)?;
    let src_idx = staging.path().join("index.db");
    let dst_idx = target.normalized.join("index.db");
    if let Err(err) = rename(&src_idx, &dst_idx) {
        if let Err(rollback) = rename(&dst_runs, &src_runs) {
            return Err(SplitError::PublishRollbackFailed {
                source: err,
                rollback,
            });
        }
        return Err(err.into());
    }
    fsync_dir(&target.normalized)?;
    fsync_dir(&target.parent)?;
    Ok(())
}

fn resolve_split_paths(
    workspace: &Path,
    runs: Option<PathBuf>,
    index: Option<PathBuf>,
    journal: JournalArgs,
) -> Result<(PathBuf, PathBuf)> {
    match (runs, index) {
        (Some(runs), Some(index)) => {
            crate::validate_realms(workspace, journal.realms.as_deref())?;
            Ok((runs, index))
        }
        (runs, index) => {
            let db = journal_of(workspace, journal.realms, journal.db)?;
            let state_dir = db.parent().unwrap_or(workspace);
            Ok((
                runs.unwrap_or_else(|| state_dir.join("runs")),
                index.unwrap_or_else(|| state_dir.join("index.db")),
            ))
        }
    }
}

fn map_path_err(err: StoreError) -> SplitError {
    match err {
        StoreError::SymlinkRefused(path) => SplitError::SymlinkRefused(path),
        StoreError::InvalidPath(path) => SplitError::InvalidPath(path),
        StoreError::Io(err) => SplitError::Io(err),
        other => SplitError::Store(other),
    }
}

fn ensure_existing_runs_dir(path: &Path) -> Result<PathBuf, SplitError> {
    let normalized = normalize_storage_path(path).map_err(map_path_err)?;
    let Some(meta) = reject_symlink_path(&normalized).map_err(map_path_err)? else {
        return Err(SplitError::RunsDirMissing(normalized));
    };
    if !meta.is_dir() {
        return Err(SplitError::RunsPathNotDirectory(normalized));
    }
    Ok(normalized)
}

fn is_disposable_corrupt(err: &StoreError) -> bool {
    matches!(err, StoreError::Damaged { .. })
}

fn check_sidecar_removable(db_path: &Path, suffix: &str) -> Result<(), SplitError> {
    let sidecar = sqlite_sidecar_path(db_path, suffix);
    if let Some(meta) = reject_symlink(&sidecar).map_err(map_path_err)? {
        if meta.is_dir() {
            return Err(SplitError::SidecarRemovalFailed {
                path: sidecar,
                source: std::io::Error::new(
                    ErrorKind::IsADirectory,
                    "SQLite sidecar path is a directory",
                ),
            });
        }
    }
    Ok(())
}

fn prepare_index_target(index_path: &Path) -> Result<PreparedIndex, SplitError> {
    let normalized = normalize_storage_path(index_path).map_err(map_path_err)?;
    let meta = reject_symlink_path(&normalized).map_err(map_path_err)?;
    check_sidecar_removable(&normalized, "-wal")?;
    check_sidecar_removable(&normalized, "-shm")?;
    if let Some(meta) = meta {
        if meta.is_dir() {
            return Err(SplitError::IndexPathIsDirectory(normalized));
        }
        if let Err(err) = SqliteProjectionStore::inspect_read_only(&normalized) {
            if !is_disposable_corrupt(&err) {
                return Err(err.into());
            }
        }
    }
    let parent = normalized
        .parent()
        .expect("non-directory normalized path has a parent")
        .to_path_buf();
    fs::create_dir_all(&parent)?;
    Ok(PreparedIndex { normalized, parent })
}

fn prepare_migration_target(to: &Path) -> Result<PreparedTarget, SplitError> {
    let normalized = normalize_storage_path(to).map_err(map_path_err)?;
    let meta = reject_symlink_path(&normalized).map_err(map_path_err)?;
    let parent = normalized
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| SplitError::TargetHasNoParent(to.to_path_buf()))?
        .to_path_buf();
    let existed_empty = match meta {
        Some(meta) if !meta.is_dir() => {
            return Err(SplitError::TargetNotDirectory(to.to_path_buf()));
        }
        Some(_) => {
            if fs::read_dir(&normalized)?.next().is_some() {
                return Err(SplitError::TargetNotEmpty(to.to_path_buf()));
            }
            true
        }
        None => false,
    };
    let in_place = existed_empty
        && std::env::current_dir()
            .ok()
            .is_some_and(|cwd| cwd == normalized);
    fs::create_dir_all(&parent)?;
    Ok(PreparedTarget {
        normalized,
        parent,
        in_place,
    })
}

fn migrate_one_run(
    store: &Store,
    source: &SqlitePorts<'_>,
    fs_log: &FsEventLog,
    runs_dir: &Path,
    list_order: u64,
    (run_id, feature, created_at): &(String, String, String),
) -> Result<(u64, (String, String, String)), SplitError> {
    // Keep manifest.json strictly immutable and byte-identical to source.manifest(run_id).
    let manifest = source.manifest(run_id)?;
    let metadata = RunMetadata {
        feature: feature.clone(),
        created_at: created_at.clone(),
        list_order: Some(list_order),
    };
    let events = source.read_stream(run_id, 1)?;
    let source_ndjson = store.export_ndjson(run_id)?;
    fs_log.create_run_with_metadata(run_id, &manifest, &metadata)?;
    if !events.is_empty() {
        fs_log.append_envelopes(run_id, (0, ZERO_HASH), &events)?;
    }
    let expected = (
        &manifest,
        &metadata,
        events.as_slice(),
        source_ndjson.as_str(),
    );
    verify_run_parity(fs_log, runs_dir, run_id, expected)?;
    // Started runs derive `(feature, created_at)` from `RunStarted` / `manifest`
    // (decision 0128 ruling 4), whereas unstarted runs preserve source `runs`
    // row metadata via `run_meta.json`.
    let (exp_feature, exp_created_at) =
        SqliteProjectionStore::resolve_listing(&events, Some(&manifest), Some(&metadata));
    Ok((
        events.len() as u64,
        (
            run_id.clone(),
            exp_feature.to_string(),
            exp_created_at.to_string(),
        ),
    ))
}

fn stage_migration(store: &Store, staging: &Path) -> Result<(u64, u64), SplitError> {
    stage_migration_with(store, staging, || {})
}

fn stage_migration_with(
    store: &Store,
    staging: &Path,
    mut after_list: impl FnMut(),
) -> Result<(u64, u64), SplitError> {
    let source = SqlitePorts::new(store);
    let runs_dir = staging.join("runs");
    let fs_log = FsEventLog::open(&runs_dir)?;
    let (expected_runs, total_events) = store.read_snapshot(|| {
        let source_runs = store.list_runs()?;
        after_list();
        let mut total_events = 0u64;
        let mut expected = Vec::with_capacity(source_runs.len());
        for (order, entry) in source_runs.iter().enumerate() {
            let (events_count, listing) =
                migrate_one_run(store, &source, &fs_log, &runs_dir, order as u64, entry)?;
            total_events += events_count;
            expected.push((order as u64, listing));
        }
        expected.sort_by(|(ord_a, (_, _, ca)), (ord_b, (_, _, cb))| {
            ca.cmp(cb).then_with(|| ord_a.cmp(ord_b))
        });
        let expected_runs: Vec<_> = expected.into_iter().map(|(_, row)| row).collect();
        Ok::<_, SplitError>((expected_runs, total_events))
    })?;

    let index_path = staging.join("index.db");
    let index = SqliteProjectionStore::open(&index_path)?;
    let indexed_events = index.rebuild_from(&fs_log)?;
    let indexed_list = index.list_runs()?;
    let counts = (
        expected_runs.len(),
        total_events,
        indexed_list.len(),
        indexed_events,
    );
    verify_projection_counts(counts)?;
    verify_listing_parity(&expected_runs, &indexed_list)?;
    drop(index);
    remove_sidecars_checked(&index_path)?;
    Ok((expected_runs.len() as u64, total_events))
}

fn verify_projection_counts(
    (expected_runs, expected_events, indexed_runs, indexed_events): (usize, u64, usize, u64),
) -> Result<(), SplitError> {
    if indexed_events != expected_events || indexed_runs != expected_runs {
        return Err(SplitError::ProjectionMismatch {
            expected_runs,
            expected_events,
            indexed_runs,
            indexed_events,
        });
    }
    Ok(())
}

fn verify_listing_parity(
    expected: &[(String, String, String)],
    actual: &[(String, String, String)],
) -> Result<(), SplitError> {
    for (exp, act) in expected.iter().zip(actual.iter()) {
        if exp != act {
            return Err(SplitError::ParityMismatch {
                kind: ParityKind::Listing,
                run_id: exp.0.clone(),
            });
        }
    }
    Ok(())
}

fn verify_run_parity(
    fs_log: &FsEventLog,
    runs_dir: &Path,
    run_id: &str,
    (manifest, metadata, events, source_ndjson): (
        &Value,
        &RunMetadata,
        &[brokkr_core::EventEnvelope],
        &str,
    ),
) -> Result<(), SplitError> {
    let manifest_bytes = fs::read(runs_dir.join(run_id).join("manifest.json"))?;
    let _ = fs_log.manifest(run_id)?;
    if manifest_bytes != serde_json::to_vec(manifest)? {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::Manifest,
            run_id: run_id.to_string(),
        });
    }
    if fs_log.run_metadata(run_id)?.as_ref() != Some(metadata) {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::RunMetadata,
            run_id: run_id.to_string(),
        });
    }
    let migrated_events = fs_log.read_stream(run_id, 1)?;
    if serde_json::to_vec(&migrated_events)? != serde_json::to_vec(events)? {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::EventStream,
            run_id: run_id.to_string(),
        });
    }
    let migrated_ndjson = fs::read_to_string(runs_dir.join(run_id).join("events.ndjson"))?;
    if migrated_ndjson != source_ndjson {
        return Err(SplitError::ParityMismatch {
            kind: ParityKind::CanonicalNdjson,
            run_id: run_id.to_string(),
        });
    }
    Ok(())
}

fn remove_sidecar_if_exists(path: &Path) -> Result<(), SplitError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(SplitError::SidecarRemovalFailed {
            path: path.to_path_buf(),
            source: err,
        }),
    }
}

fn remove_sidecars_checked(db_path: &Path) -> Result<(), SplitError> {
    remove_sidecar_if_exists(&sqlite_sidecar_path(db_path, "-wal"))?;
    remove_sidecar_if_exists(&sqlite_sidecar_path(db_path, "-shm"))?;
    Ok(())
}

fn fsync_dir(dir: &Path) -> Result<(), SplitError> {
    sync_dir(dir)?;
    Ok(())
}

#[cfg(test)]
mod pg_tests;
#[cfg(test)]
mod tests;
