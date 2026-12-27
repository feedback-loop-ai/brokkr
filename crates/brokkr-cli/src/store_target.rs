//! Typed storage backend target selection (`sqlite:<path>`, `fs:<dir>`, and
//! `postgres://` / `postgresql://`), `BROKKR_STORE_URL` / `PGPASSWORD`
//! resolution, and credential redaction (decision 0128, #1455 Slice 1).
//!
//! `brokkr-cli` is the composition root owning [`StoreTarget`] and the concrete
//! `brokkr-store-pg` dependency so `brokkr-runtime` stays backend-agnostic
//! against `brokkr_store::ports` traits (Slice 2 wires `Engine`, `launch`, and
//! `dispatch` generically against those ports).

use std::path::{Path, PathBuf};

use anyhow::Result;
use brokkr_store::ports::reject_symlink_path;
use brokkr_store::StoreError;
use brokkr_store_http::{Endpoint, HttpStoreError};
use brokkr_store_pg::{PgConfig, PgError, PgStore};
use thiserror::Error;

use self::read::PortReadError;
use crate::render::Safe;

mod doctor;
pub(crate) mod http;
pub(crate) mod journal;
pub(crate) mod read;

#[cfg(test)]
mod read_parity_tests;
#[cfg(test)]
pub(crate) mod read_tests;
#[cfg(test)]
mod tests;

/// Environment variable selecting a storage backend when neither `--store` nor
/// `--db` is passed on the command line.
pub(crate) const STORE_URL_ENV: &str = "BROKKR_STORE_URL";
/// Standard PostgreSQL password environment fallback when a URL omits one.
pub(crate) const PGPASSWORD_ENV: &str = "PGPASSWORD";

/// Typed failures when parsing or resolving a storage backend target
/// (decision 0071 ruling 8). Never echoes raw URL credentials.
#[derive(Debug, Error)]
pub(crate) enum StoreTargetError {
    #[error("--store and --db are mutually exclusive; pass one or the other")]
    ConflictingFlags,
    #[error("store target '{0}' requires a non-empty path")]
    EmptyPath(&'static str),
    #[error(
        "unsupported store target scheme; expected sqlite:<path>, fs:<dir>, postgres://, postgresql://, or https:// (http:// on loopback)"
    )]
    UnsupportedScheme,
    #[error("{0}")]
    PostgresUrl(#[from] PgError),
    #[error(transparent)]
    HttpUrl(#[from] HttpStoreError),
}

/// Filesystem paths belonging to a local split `fs:<dir>` store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FsStorePaths {
    pub(crate) root: PathBuf,
    pub(crate) runs: PathBuf,
    pub(crate) index: PathBuf,
    pub(crate) queue: PathBuf,
}

impl FsStorePaths {
    pub(crate) fn of(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            runs: root.join("runs"),
            index: root.join("index.db"),
            queue: root.join("queue.db"),
        }
    }

    /// The target as the operator types it, `fs:<dir>`.
    pub(crate) fn target(&self) -> String {
        format!("fs:{}", self.root.display())
    }

    /// [`Self::target`] as it is printed, safe for a terminal.
    pub(crate) fn label(&self) -> String {
        printable(&self.target())
    }

    /// Read rows from the store's `queue.db` without writing: a store with
    /// no queue yet holds none, and a symlinked one is refused.
    pub(crate) fn read_queue<'a, T>(
        &'a self,
        read: impl FnOnce(&'a Path) -> Result<Vec<T>, StoreError>,
    ) -> Result<Vec<T>, StoreError> {
        match reject_symlink_path(&self.queue)? {
            None => Ok(Vec::new()),
            Some(_) => read(&self.queue),
        }
    }
}

/// A PostgreSQL target as it is printed: its password redacted, and safe
/// for a terminal since the operator typed it.
pub(crate) fn pg_label(cfg: &PgConfig) -> String {
    printable(&cfg.redacted_url())
}

fn printable(target: &str) -> String {
    Safe::new(target).as_str().to_string()
}

/// `connect` to `cfg`, naming it by its [`pg_label`] in a refusal.
pub(crate) fn connect_pg(
    cfg: &PgConfig,
    connect: fn(&PgConfig) -> Result<PgStore, PgError>,
) -> Result<PgStore, PortReadError> {
    connect(cfg).map_err(|source| PortReadError::PostgresConnect {
        target: pg_label(cfg),
        source,
    })
}

/// Unified storage backend target parsed from `--store` or `BROKKR_STORE_URL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoreTarget {
    Sqlite(PathBuf),
    Fs(PathBuf),
    Postgres(PgConfig),
    Http(Endpoint),
}

impl StoreTarget {
    /// Parse a target string, falling back to `pgpassword` when a PostgreSQL
    /// URL omits an embedded password.
    pub(crate) fn parse(raw: &str, pgpassword: Option<&str>) -> Result<Self, StoreTargetError> {
        if let Some(path) = raw.strip_prefix("sqlite:") {
            if path.is_empty() {
                return Err(StoreTargetError::EmptyPath("sqlite:"));
            }
            return Ok(Self::Sqlite(PathBuf::from(path)));
        }
        if let Some(dir) = raw.strip_prefix("fs:") {
            if dir.is_empty() {
                return Err(StoreTargetError::EmptyPath("fs:"));
            }
            return Ok(Self::Fs(PathBuf::from(dir)));
        }
        if raw.starts_with("postgres://") || raw.starts_with("postgresql://") {
            let cfg = parse_pg_with_password(raw, pgpassword)?;
            return Ok(Self::Postgres(cfg));
        }
        if raw.starts_with("https://") || raw.starts_with("http://") {
            return Ok(Self::Http(Endpoint::parse(raw)?));
        }
        Err(StoreTargetError::UnsupportedScheme)
    }

    /// Resolve an explicit target from `--store`, `--db`, or (when no explicit
    /// `--realms` flag was supplied) `BROKKR_STORE_URL`. Explicit CLI flags
    /// always supersede `BROKKR_STORE_URL`; `None` means no backend is named
    /// and the journal is the world's (`journal_of`).
    pub(crate) fn explicit_with(
        store: Option<&str>,
        db: Option<&Path>,
        has_realms: bool,
        env_url: Option<&str>,
        pgpassword: Option<&str>,
    ) -> Option<Result<Self, StoreTargetError>> {
        if store.is_some() && db.is_some() {
            return Some(Err(StoreTargetError::ConflictingFlags));
        }
        if let Some(raw) = store {
            return Some(Self::parse(raw, pgpassword));
        }
        if let Some(db_path) = db {
            return Some(Ok(Self::Sqlite(db_path.to_path_buf())));
        }
        if has_realms {
            return None;
        }
        let raw = env_url.filter(|s| !s.trim().is_empty())?;
        Some(Self::parse(raw, pgpassword))
    }

    /// [`Self::explicit_with`] over the process environment
    /// (`BROKKR_STORE_URL`, `PGPASSWORD`).
    pub(crate) fn explicit_from_env(
        store: Option<&str>,
        db: Option<&Path>,
        has_realms: bool,
    ) -> Option<Result<Self, StoreTargetError>> {
        let env_url = env_non_empty(STORE_URL_ENV);
        let pgpassword = env_non_empty(PGPASSWORD_ENV);
        Self::explicit_with(
            store,
            db,
            has_realms,
            env_url.as_deref(),
            pgpassword.as_deref(),
        )
    }
}

/// Parse a `postgres://` or `postgresql://` URL, applying `pgpassword` when
/// the URL carries no embedded password.
pub(crate) fn parse_pg_with_password(
    raw: &str,
    pgpassword: Option<&str>,
) -> Result<PgConfig, PgError> {
    let cfg = PgConfig::parse(raw)?;
    if cfg.password.is_none() {
        if let Some(pw) = pgpassword.filter(|p| !p.is_empty()) {
            return cfg.with_password(Some(pw.to_string()));
        }
    }
    Ok(cfg)
}

/// Read an environment variable as `Some(val)` when present and non-empty.
pub(crate) fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.is_empty())
}
