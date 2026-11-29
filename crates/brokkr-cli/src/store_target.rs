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
use brokkr_store_pg::{PgConfig, PgError};
use thiserror::Error;

mod doctor;
pub(crate) mod read;

#[cfg(test)]
mod read_parity_tests;
#[cfg(test)]
mod read_tests;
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
        "unsupported store target scheme; expected sqlite:<path>, fs:<dir>, postgres://, or postgresql://"
    )]
    UnsupportedScheme,
    #[error("{0}")]
    PostgresUrl(#[from] PgError),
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
}

/// Unified storage backend target parsed from `--store` or `BROKKR_STORE_URL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoreTarget {
    Sqlite(PathBuf),
    Fs(PathBuf),
    Postgres(PgConfig),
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
        Err(StoreTargetError::UnsupportedScheme)
    }

    /// Resolve a target from explicit CLI flags (`--store`, `--db`,
    /// `--realms`), ambient `BROKKR_STORE_URL`, or the workspace default
    /// SQLite path. Explicit CLI flags always supersede `BROKKR_STORE_URL`.
    pub(crate) fn resolve_with(
        store: Option<&str>,
        db: Option<PathBuf>,
        has_realms: bool,
        env_url: Option<&str>,
        pgpassword: Option<&str>,
        default_sqlite: &mut dyn FnMut() -> Result<PathBuf>,
    ) -> Result<Self> {
        if let Some(explicit) =
            Self::explicit_with(store, db.as_deref(), has_realms, env_url, pgpassword)
        {
            return Ok(explicit?);
        }
        Ok(Self::Sqlite(default_sqlite()?))
    }

    /// Resolve an explicit target from `--store`, `--db`, or (when no explicit
    /// `--realms` flag was supplied) `BROKKR_STORE_URL`.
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

    /// Resolve from process environment (`BROKKR_STORE_URL`, `PGPASSWORD`).
    pub(crate) fn resolve_from_env(
        store: Option<&str>,
        db: Option<PathBuf>,
        has_realms: bool,
        default_sqlite: &mut dyn FnMut() -> Result<PathBuf>,
    ) -> Result<Self> {
        let env_url = env_non_empty(STORE_URL_ENV);
        let pgpassword = env_non_empty(PGPASSWORD_ENV);
        Self::resolve_with(
            store,
            db,
            has_realms,
            env_url.as_deref(),
            pgpassword.as_deref(),
            default_sqlite,
        )
    }

    /// Resolve an explicit target from CLI flags or `BROKKR_STORE_URL` alone.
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
