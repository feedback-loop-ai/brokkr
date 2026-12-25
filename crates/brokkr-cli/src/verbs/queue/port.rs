//! `brokkr queue` over a decoupled storage backend (decision 0131 R5):
//! `--store fs:<dir>`, `--store postgres://…` and `--store https://…` (or
//! `BROKKR_STORE_URL`) route `add`, `list`, `cooldowns` and `repin` through
//! [`CoordinationStore`], while `sqlite:<path>` and no target at all keep the
//! SQLite journal's own path. PostgreSQL also supports `merged`. `brokkr-cli`
//! is the one crate that names `brokkr-store-pg`.

use std::path::{Path, PathBuf};

use anyhow::Result;
use brokkr_store::ports::{reject_symlink_path, CoordinationStore, SqliteCoordinationStore};
use brokkr_store::{Attribution, Cooldown, EntryId, NewEntry, QueueEntry, StoreError};
use brokkr_store_http::{Endpoint, HttpStore};
use brokkr_store_pg::{PgConfig, PgError, PgStore};
use thiserror::Error;

use crate::cli_args::JournalArgs;
use crate::store_target::read::{existing_fs_store, PortReadError};
use crate::store_target::{connect_pg, http, pg_label, FsStorePaths, StoreTarget, STORE_URL_ENV};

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
    Http(Endpoint, HttpStore),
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
    secrets_file: Option<&Path>,
) -> Result<Route> {
    let named = StoreTarget::explicit_from_env(store, db.as_deref(), realms.is_some());
    let coordination = match named.transpose()? {
        None => return Ok(Route::Journal(db)),
        Some(StoreTarget::Sqlite(path)) => return Ok(Route::Journal(Some(path))),
        Some(StoreTarget::Fs(dir)) => Coordination::Fs(existing_fs_store(&dir)?),
        Some(StoreTarget::Postgres(cfg)) => Coordination::Postgres(cfg),
        Some(StoreTarget::Http(endpoint)) => {
            let store = http::connect(workspace, &endpoint, secrets_file)?;
            Coordination::Http(endpoint, store)
        }
    };
    crate::validate_realms(workspace, realms)?;
    Ok(Route::Port(coordination))
}

/// Where a refused storage backend target came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TargetSource {
    Flag,
    Env,
}

impl TargetSource {
    fn name(self) -> &'static str {
        match self {
            Self::Flag => "--store",
            Self::Env => STORE_URL_ENV,
        }
    }

    fn clear(self) -> &'static str {
        match self {
            Self::Flag => "omit --store",
            Self::Env => "unset BROKKR_STORE_URL",
        }
    }
}

/// A queue command with no backend form, refused because `--store` or
/// `BROKKR_STORE_URL` names a backend: the entry id it was given may be
/// one that backend's listing printed (decision 0131 R5).
#[derive(Debug, Error)]
#[error(
    "{named_by} names {backend}, and this command acts on the SQLite journal only (decision 0131 \
     R5): name the journal with --store sqlite:<path>, --db <path> or --realms <map>, or {clear}",
    named_by = self.from.name(),
    clear = self.from.clear(),
)]
pub(super) struct JournalOnly {
    pub(super) from: TargetSource,
    pub(super) backend: String,
}

/// The journal arguments of a command that changes or judges entries and
/// acts on the SQLite journal only (decision 0131 R5). `--store`, `--db`,
/// `--realms` and `BROKKR_STORE_URL` follow the precedence of `list`: when
/// the caller passes `--store` or sets `BROKKR_STORE_URL`, `sqlite:<path>`
/// is the journal and a non-SQLite backend is refused as [`JournalOnly`]
/// before any journal or backend is opened. When neither `--store` nor
/// `BROKKR_STORE_URL` is given, this command cannot know that an earlier
/// `queue list --store <backend>` named a backend, so it resolves the SQLite
/// journal and the caller names that journal in its output.
pub(super) fn journal_only(journal: JournalArgs, store: Option<&str>) -> Result<JournalArgs> {
    let target = entry_target(&journal, store)?;
    journal_target(journal, store, target)
}

pub(super) fn entry_target(
    journal: &JournalArgs,
    store: Option<&str>,
) -> Result<Option<StoreTarget>> {
    Ok(
        StoreTarget::explicit_from_env(store, journal.db.as_deref(), journal.realms.is_some())
            .transpose()?,
    )
}

pub(super) fn journal_target(
    journal: JournalArgs,
    store: Option<&str>,
    target: Option<StoreTarget>,
) -> Result<JournalArgs> {
    let from = match store {
        Some(_) => TargetSource::Flag,
        None => TargetSource::Env,
    };
    let backend = match target {
        None => return Ok(journal),
        Some(StoreTarget::Sqlite(path)) => {
            return Ok(JournalArgs {
                db: Some(path),
                ..journal
            })
        }
        Some(StoreTarget::Fs(dir)) => FsStorePaths::of(&dir).label(),
        Some(StoreTarget::Postgres(cfg)) => pg_label(&cfg),
        Some(StoreTarget::Http(endpoint)) => http::label(&endpoint),
    };
    Err(JournalOnly { from, backend }.into())
}

/// A queue is started only in an `fs:` store, one that holds an event log
/// or already a queue, or in an empty directory: a mistyped directory is
/// refused rather than made a store.
fn may_hold_a_queue(paths: &FsStorePaths) -> Result<(), PortReadError> {
    let queued = reject_symlink_path(&paths.queue)?.is_some();
    if queued || reject_symlink_path(&paths.runs)?.is_some_and(|log| log.is_dir()) {
        return Ok(());
    }
    let mut held = std::fs::read_dir(&paths.root).map_err(StoreError::from)?;
    match held.next() {
        None => Ok(()),
        Some(_) => Err(PortReadError::NotAnFsStore(paths.label())),
    }
}

impl Coordination {
    /// How the backend is named to the operator.
    pub(super) fn label(&self) -> String {
        match self {
            Self::Fs(paths) => paths.label(),
            Self::Postgres(cfg) => pg_label(cfg),
            Self::Http(endpoint, _) => http::label(endpoint),
        }
    }

    /// The queue subcommands that remain SQLite-journal-only when targeting
    /// this backend (decision 0131 R5; decision 0148).
    pub(super) fn journal_only_commands(&self) -> &'static str {
        match self {
            Self::Fs(_) | Self::Http(_, _) => {
                "`judge`, `move`, `hold`, `release`, `drop` and `merged`"
            }
            Self::Postgres(_) => "`judge`, `move`, `hold`, `release` and `drop`",
        }
    }

    /// Build the queued entry payload — consulting PostgreSQL's
    /// `worktree_by_path` when targeting a PostgreSQL coordination store
    /// (decision 0138 ruling 4) — and enqueue it at `now`.
    pub(super) fn enqueue_built(
        &self,
        priority: i64,
        waits: &[brokkr_store::Wait],
        now: &str,
        build: impl FnOnce(Option<(&PgStore, &str)>) -> Result<String>,
    ) -> Result<EntryId> {
        let push = |store: &dyn CoordinationStore, payload: &str| {
            store.enqueue(
                &NewEntry {
                    payload,
                    priority,
                    waits,
                },
                now,
            )
        };
        match self {
            Self::Fs(paths) => {
                let payload = build(None)?;
                may_hold_a_queue(paths)?;
                let queue = SqliteCoordinationStore::open(&paths.queue)?;
                Ok(push(&queue, &payload)?)
            }
            Self::Postgres(cfg) => {
                let target = pg_label(cfg);
                let store = connect_pg(cfg, PgStore::connect)?;
                let payload = build(Some((&store, target.as_str())))?;
                Ok(push(&store, &payload).map_err(pg_store_err(cfg))?)
            }
            Self::Http(_, store) => Ok(push(store, &build(None)?)?),
        }
    }

    /// The queue in dispatch order, read without writing: an `fs:` store
    /// with no `queue.db` has an empty queue.
    pub(super) fn list(&self) -> Result<Vec<QueueEntry>, PortReadError> {
        match self {
            Self::Fs(paths) => Ok(paths.read_queue(SqliteCoordinationStore::list_queue_read_only)?),
            Self::Postgres(cfg) => {
                with_pg(cfg, PgStore::connect_read_only, |store| store.list_queue())
            }
            Self::Http(_, store) => Ok(store.list_queue()?),
        }
    }

    /// The provider cool-downs in force at `now`, read without writing.
    pub(super) fn cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, PortReadError> {
        match self {
            Self::Fs(paths) => Ok(paths.read_queue(|queue| {
                SqliteCoordinationStore::active_cooldowns_read_only(queue, now)
            })?),
            Self::Postgres(cfg) => with_pg(cfg, PgStore::connect_read_only, |store| {
                store.active_cooldowns(now)
            }),
            Self::Http(_, store) => Ok(store.active_cooldowns(now)?),
        }
    }

    /// Release a latched realm-drift hold on `entry` in this coordination store
    /// (decision 0131 R2; decision 0148).
    pub(super) fn repin(
        &self,
        entry: EntryId,
        by: Attribution<'_>,
    ) -> Result<brokkr_runtime::admission::Released> {
        let release = brokkr_runtime::admission::release_in_coordination;
        match self {
            Self::Fs(paths) => {
                may_hold_a_queue(paths)?;
                let queue = SqliteCoordinationStore::open(&paths.queue)?;
                release(&queue, entry, by).map_err(Into::into)
            }
            Self::Postgres(cfg) => {
                let store = connect_pg(cfg, PgStore::connect)?;
                release(&store, entry, by).map_err(Into::into)
            }
            Self::Http(_, store) => Ok(release(store, entry, by)?),
        }
    }
}

/// How a SQLite journal target is named in queue command output.
pub(super) fn sqlite_label(path: &Path) -> String {
    format!("sqlite:{}", path.display())
}

/// How a PostgreSQL target is named in queue command output (password redacted).
pub(super) fn pg_target_label(cfg: &PgConfig) -> String {
    pg_label(cfg)
}

pub(super) fn record_merge(
    cfg: &PgConfig,
    entry: EntryId,
    by: Attribution<'_>,
) -> Result<(), PortReadError> {
    with_pg(cfg, PgStore::connect, |store| store.queue_merge(entry, by))
}

fn pg_store_err(cfg: &PgConfig) -> impl FnOnce(StoreError) -> PortReadError + '_ {
    move |source| PortReadError::PostgresStore {
        target: pg_label(cfg),
        source,
    }
}

/// Connect to `cfg` and `act`, naming the target by its redacted URL in
/// every refusal, never by its password.
fn with_pg<T>(
    cfg: &PgConfig,
    connect: fn(&PgConfig) -> Result<PgStore, PgError>,
    act: impl FnOnce(&PgStore) -> Result<T, StoreError>,
) -> Result<T, PortReadError> {
    let store = connect_pg(cfg, connect)?;
    act(&store).map_err(pg_store_err(cfg))
}
