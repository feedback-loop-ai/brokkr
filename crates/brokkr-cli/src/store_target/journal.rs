//! Composition root opening owned [`DynJournal`] handles for `fs:<dir>` and
//! `postgres://` targets (`#1455` Slice 2B, decision 0131 R5–R6, decision 0148).
//!
//! `brokkr-cli` remains the sole crate naming `brokkr-store-pg`; `brokkr-runtime`
//! sees only `DynJournal`.

use std::path::{Path, PathBuf};

use anyhow::Result;
use brokkr_store::ports::{
    normalize_storage_path, reject_symlink_path, DynJournal, FsEventLog, Journal,
    SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{Store, StoreError};
use brokkr_store_pg::{PgConfig, PgError, PgStore};

use super::http::{self, RemoteJournal};
use super::{connect_pg, FsStorePaths, StoreTarget};
use crate::selector::{self, RunRef};

/// What a verb does to the journal it names, declared at the verb rather
/// than remembered by it (#375).
pub(crate) enum Access {
    /// A look: the journal must already exist and is opened
    /// `SQLITE_OPEN_READ_ONLY` — no file, WAL, migration or guard repair.
    Read,
    /// A writer: the journal is created if absent and brought to the
    /// current schema, as [`Store::open`] does.
    Append,
}

/// Open the journal a verb names, the way its [`Access`] declares.
pub(crate) fn open_journal(db: &std::path::Path, access: Access) -> Result<Store> {
    match access {
        Access::Read => {
            anyhow::ensure!(
                db.is_file(),
                "journal does not exist: {}; a read never creates one",
                db.display()
            );
            Ok(Store::open_read_only(db)?)
        }
        Access::Append => Ok(Store::open(db)?),
    }
}

/// Decoupled storage-port target (`fs:<dir>` or `postgres://`), excluding
/// monolithic SQLite so port openers have no unreachable branches.
#[derive(Clone)]
pub(crate) enum PortTarget {
    Fs(PathBuf),
    Postgres(PgConfig),
    Http(RemoteJournal),
}

impl PortTarget {
    /// Redacted target string safe to print in operator instructions (`--store <target>`).
    pub(crate) fn display_flag(&self) -> String {
        match self {
            PortTarget::Fs(root) => {
                let shown = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
                FsStorePaths::of(&shown).target()
            }
            PortTarget::Postgres(cfg) => crate::render::Safe::new(&cfg.hint_url())
                .as_str()
                .to_string(),
            PortTarget::Http(remote) => http::label(&remote.endpoint),
        }
    }
}

/// Result of resolving `--store` / `--db` / `BROKKR_STORE_URL` for a runtime
/// delivery or dispatch verb.
pub(crate) enum RunBackend {
    /// Default or explicit monolithic SQLite (`--db`, `--store sqlite:<path>`,
    /// or realms/workspace default).
    Sqlite(Option<PathBuf>),
    /// Decoupled storage-port backend (`fs:<dir>` or `postgres://`).
    Port(PortTarget),
}

/// Resolve `--store`, `--db`, and `BROKKR_STORE_URL` into either the
/// monolithic SQLite path or a decoupled [`PortTarget`].
pub(crate) fn resolve_run_backend(
    workspace: &Path,
    store: Option<&str>,
    db: Option<PathBuf>,
    has_realms: bool,
    secrets_file: Option<&Path>,
) -> Result<RunBackend> {
    match StoreTarget::explicit_from_env(store, db.as_deref(), has_realms).transpose()? {
        None => Ok(RunBackend::Sqlite(None)),
        Some(StoreTarget::Sqlite(path)) => Ok(RunBackend::Sqlite(Some(path))),
        Some(StoreTarget::Fs(root)) => Ok(RunBackend::Port(PortTarget::Fs(root))),
        Some(StoreTarget::Postgres(cfg)) => Ok(RunBackend::Port(PortTarget::Postgres(cfg))),
        Some(StoreTarget::Http(endpoint)) => Ok(RunBackend::Port(PortTarget::Http(
            RemoteJournal::open(workspace, endpoint, secrets_file)?,
        ))),
    }
}

fn open_fs_journal(root: &Path) -> Result<(DynJournal, PathBuf), StoreError> {
    let normalized = normalize_storage_path(root)?;
    let _ = reject_symlink_path(&normalized)?;
    std::fs::create_dir_all(&normalized)?;
    let canonical = std::fs::canonicalize(&normalized)?;
    let paths = FsStorePaths::of(&canonical);
    let log = FsEventLog::open(&paths.runs)?;
    let proj = SqliteProjectionStore::open(&paths.index)?;
    let coord = SqliteCoordinationStore::open(&paths.queue)?;
    Ok((
        Journal::new(Box::new(log), Box::new(proj), Box::new(coord)),
        paths.root,
    ))
}

/// Open a writable [`DynJournal`] (and optional canonical local filesystem root)
/// for an `fs:<dir>` or `postgres://` target.
pub(crate) fn open_port_journal(target: &PortTarget) -> Result<(DynJournal, Option<PathBuf>)> {
    match target {
        PortTarget::Fs(root) => {
            let (journal, local_root) = open_fs_journal(root)?;
            Ok((journal, Some(local_root)))
        }
        PortTarget::Postgres(cfg) => {
            let pg = connect_pg(cfg, PgStore::connect)?;
            Ok((pg.into_dyn_journal(), None))
        }
        PortTarget::Http(remote) => Ok((remote.journal(), None)),
    }
}

/// Open a writable [`DynJournal`] returning [`StoreError`] for runtime
/// dispatch pass callbacks, preserving typed [`PgError`] wrapping.
pub(crate) fn open_port_journal_store(target: &PortTarget) -> Result<DynJournal, StoreError> {
    match target {
        PortTarget::Fs(root) => open_fs_journal(root).map(|(journal, _)| journal),
        PortTarget::Postgres(cfg) => PgStore::connect(cfg)
            .map(PgStore::into_dyn_journal)
            .map_err(PgError::into_store_error),
        PortTarget::Http(remote) => Ok(remote.journal()),
    }
}

/// Resolve a run selector (exact id, unique prefix, or `latest`) against
/// `journal`'s projections using the shared [`selector::resolve`] rules
/// (decision 0015; rejects blank `--run ""` as [`selector::Refusal::Blank`]).
pub(crate) fn resolve_run_in_journal(journal: &DynJournal, selector: &str) -> Result<String> {
    let runs = journal.list_runs()?;
    let refs: Vec<RunRef<'_>> = runs
        .iter()
        .map(|(id, _, created_at)| RunRef {
            run_id: id.as_str(),
            created_at: created_at.as_str(),
        })
        .collect();
    selector::resolve(&refs, selector)
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
