//! `brokkr queue` over a decoupled storage backend (decision 0130 ruling
//! 4): `--store fs:<dir>` and `--store postgres://…` (or `BROKKR_STORE_URL`)
//! route `add`, `list` and `cooldowns` through [`CoordinationStore`], while
//! `sqlite:<path>` and no target at all keep the SQLite journal's own path.
//! `brokkr-cli` is the one crate that names `brokkr-store-pg`.

use std::path::{Path, PathBuf};

use anyhow::Result;
use brokkr_store::ports::{reject_symlink_path, CoordinationStore, SqliteCoordinationStore};
use brokkr_store::{Cooldown, EntryId, NewEntry, QueueEntry, StoreError};
use brokkr_store_pg::{PgConfig, PgStore};

use crate::render::Safe;
use crate::store_target::read::{existing_fs_store, PortReadError};
use crate::store_target::{FsStorePaths, StoreTarget};

/// Where a queue verb goes: the SQLite journal (the path `--db` or a
/// `sqlite:` target named, if any), or a storage backend.
pub(super) enum Route {
    Journal(Option<PathBuf>),
    Port(Coordination),
}

/// A storage backend's coordination store, opened afresh by each verb.
pub(super) enum Coordination {
    Fs(FsStorePaths),
    Postgres(PgConfig),
}

/// Resolve where `--store`, `--db`, `--realms` and `BROKKR_STORE_URL`
/// send a queue verb, as `brokkr runs` resolves them: an explicit flag
/// outranks the environment, and the environment is read only when no
/// `--realms` was given. A backend target still validates `--realms`.
pub(super) fn route(
    workspace: &Path,
    realms: Option<&Path>,
    store: Option<&str>,
    db: Option<PathBuf>,
) -> Result<Route> {
    let named = StoreTarget::explicit_from_env(store, db.as_deref(), realms.is_some());
    let coordination = match named.transpose()? {
        None => return Ok(Route::Journal(db)),
        Some(StoreTarget::Sqlite(path)) => return Ok(Route::Journal(Some(path))),
        Some(StoreTarget::Fs(dir)) => Coordination::Fs(existing_fs_store(&dir)?),
        Some(StoreTarget::Postgres(cfg)) => Coordination::Postgres(cfg),
    };
    crate::validate_realms(workspace, realms)?;
    Ok(Route::Port(coordination))
}

impl Coordination {
    /// How the backend is named to the operator: the `fs:` directory, or
    /// the PostgreSQL URL with its password redacted, passed through
    /// [`Safe`] since the operator typed it.
    pub(super) fn label(&self) -> String {
        let named = match self {
            Self::Fs(paths) => format!("fs:{}", paths.root.display()),
            Self::Postgres(cfg) => cfg.redacted_url(),
        };
        Safe::new(&named).as_str().to_string()
    }

    /// Queue `entry` at `now`, creating the store's `queue.db` where an
    /// `fs:` store has none yet.
    pub(super) fn enqueue(
        &self,
        entry: &NewEntry<'_>,
        now: &str,
    ) -> Result<EntryId, PortReadError> {
        match self {
            Self::Fs(paths) => {
                let queue = SqliteCoordinationStore::open(&paths.queue)?;
                Ok(queue.enqueue(entry, now)?)
            }
            Self::Postgres(cfg) => with_pg(cfg, false, |store| store.enqueue(entry, now)),
        }
    }

    /// The queue in dispatch order, read without writing: an `fs:` store
    /// with no `queue.db` has an empty queue.
    pub(super) fn list(&self) -> Result<Vec<QueueEntry>, PortReadError> {
        match self {
            Self::Fs(paths) => match reject_symlink_path(&paths.queue)? {
                None => Ok(Vec::new()),
                Some(_) => Ok(SqliteCoordinationStore::list_queue_read_only(&paths.queue)?),
            },
            Self::Postgres(cfg) => with_pg(cfg, true, |store| store.list_queue()),
        }
    }

    /// The provider cool-downs in force at `now`, read without writing.
    pub(super) fn cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, PortReadError> {
        match self {
            Self::Fs(paths) => match reject_symlink_path(&paths.queue)? {
                None => Ok(Vec::new()),
                Some(_) => Ok(SqliteCoordinationStore::active_cooldowns_read_only(
                    &paths.queue,
                    now,
                )?),
            },
            Self::Postgres(cfg) => with_pg(cfg, true, |store| store.active_cooldowns(now)),
        }
    }
}

/// Connect to `cfg` and `act`, naming the target by its redacted URL in
/// every refusal, never by its password.
fn with_pg<T>(
    cfg: &PgConfig,
    read_only: bool,
    act: impl FnOnce(&PgStore) -> Result<T, StoreError>,
) -> Result<T, PortReadError> {
    let target = cfg.redacted_url();
    let connect = if read_only {
        PgStore::connect_read_only
    } else {
        PgStore::connect
    };
    let store = connect(cfg).map_err(|source| PortReadError::PostgresConnect {
        target: target.clone(),
        source,
    })?;
    act(&store).map_err(|source| PortReadError::PostgresStore { target, source })
}
