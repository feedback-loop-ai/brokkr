//! PostgreSQL storage backend implementing [`EventLog`], [`ProjectionStore`],
//! and [`CoordinationStore`] over the synchronous PostgreSQL v3 wire protocol
//! (decision 0128 ruling 5).
//!
//! Zero async runtime and zero new third-party crates: uses `std::net::TcpStream`
//! with `SCRAM-SHA-256` (RFC 5802 / RFC 7677), cleartext, and trust
//! authentication, Extended Query parameterization, and `FOR UPDATE SKIP LOCKED`
//! queue claims.
//!
//! Callers may compose either separate PostgreSQL databases via [`PgEventLog`],
//! [`PgProjectionStore`], and [`PgCoordinationStore`], or a single shared
//! PostgreSQL database via [`PgStore`], directly inside
//! [`brokkr_store::ports::Journal`].

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::worktree::{TreeKey, TreeState};
#[cfg(test)]
use brokkr_store::ports::StoredProjectionRun;
use brokkr_store::ports::{
    read_verified_log, ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Judge,
    ProjectionParity, ProjectionStore, RunMetadata, VerifiedRun,
};
use brokkr_store::{Cooldown, EntryId, NewEntry, QueueEntry, StoreError};
use brokkr_store::{NewTreeRecord, TreeRecord};
use serde_json::Value;

mod claim;
mod config;
mod coordination;
mod error;
mod event_log;
mod migrate;
mod projection;
mod schema;
mod scram;
mod wire;
mod wire_codec;
mod worktrees;

#[cfg(test)]
mod append_hardening_tests;
#[cfg(test)]
mod claim_tests;
#[cfg(test)]
mod coord_tests;
#[cfg(test)]
mod doctor_tests;
#[cfg(test)]
mod ports_tests;
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod wire_tests;
#[cfg(test)]
mod worktree_tests;

use claim::CoordinationClient;
pub use config::{PgConfig, DEFAULT_CONNECT_TIMEOUT, DEFAULT_IO_TIMEOUT, DEFAULT_PORT};
pub use error::PgError;
pub use migrate::{PgMigrationRun, PgMigrationView};
pub use wire::{PgClient, PgRow, QueryResult};

fn lock_client(mutex: &Mutex<PgClient>) -> MutexGuard<'_, PgClient> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn connect_initialized(
    config: &PgConfig,
    kind: schema::SchemaKind,
) -> Result<Mutex<PgClient>, PgError> {
    let mut client = PgClient::connect(config)?;
    schema::init_schema(&mut client, kind)?;
    Ok(Mutex::new(client))
}

fn connect_read_only_checked(
    config: &PgConfig,
    kind: schema::SchemaKind,
) -> Result<Mutex<PgClient>, PgError> {
    let mut client = PgClient::connect(config)?;
    schema::verify_schema_read_only(&mut client, kind)?;
    Ok(Mutex::new(client))
}

macro_rules! impl_pg_event_log {
    ($ty:ty, $field:ident) => {
        impl EventLog for $ty {
            fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
                event_log::create_run(&mut lock_client(&self.$field), run_id, manifest)
            }

            fn append_envelopes(
                &self,
                run_id: &str,
                expected_head: (u64, &str),
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                event_log::append_envelopes(
                    &mut lock_client(&self.$field),
                    run_id,
                    expected_head,
                    envelopes,
                )
            }

            fn import_run_stream(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                event_log::import_run_stream(
                    &mut lock_client(&self.$field),
                    run_id,
                    manifest,
                    envelopes,
                )
            }

            fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
                event_log::head(&mut lock_client(&self.$field), run_id)
            }

            fn read_stream(
                &self,
                run_id: &str,
                from_seq: u64,
            ) -> Result<Vec<EventEnvelope>, StoreError> {
                event_log::read_stream(&mut lock_client(&self.$field), run_id, from_seq)
            }

            fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
                event_log::manifest(&mut lock_client(&self.$field), run_id)
            }

            fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
                event_log::run_metadata(&mut lock_client(&self.$field), run_id)
            }

            fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
                event_log::list_run_ids(&mut lock_client(&self.$field))
            }
        }
    };
}

macro_rules! impl_pg_projection_store {
    ($ty:ty, $field:ident) => {
        impl ProjectionStore for $ty {
            fn apply_envelopes(
                &self,
                run_id: &str,
                manifest: Option<&Value>,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                projection::apply_envelopes(
                    &mut lock_client(&self.$field),
                    run_id,
                    manifest,
                    envelopes,
                )
            }

            /// List projected runs ordered by `(created_at, run_id)` UTF-8 byte
            /// order; equal `created_at` timestamps tie-break deterministically
            /// by `run_id` byte order across both incremental `apply_envelopes`
            /// and `rebuild_from`.
            fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
                projection::list_runs(&mut lock_client(&self.$field))
            }

            fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
                projection::rebuild_from(&mut lock_client(&self.$field), log)
            }
        }
    };
}

macro_rules! impl_pg_coordination_inherent {
    ($ty:ty, $field:ident) => {
        impl $ty {
            /// Derive and idempotently persist provider cooldowns from committed
            /// `envelopes` belonging to `run_id`, returning newly inserted row count.
            pub fn apply_cooldowns(
                &self,
                run_id: &str,
                envelopes: &[EventEnvelope],
            ) -> Result<u64, StoreError> {
                coordination::apply_cooldowns(&mut *self.$field.lock()?, run_id, envelopes)
            }

            /// Scan every verified run in `log` and idempotently catch up provider
            /// cooldowns, returning newly inserted row count.
            pub fn sync_cooldowns_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
                let verified = read_verified_log(log)?;
                coordination::sync_verified_cooldowns(&mut *self.$field.lock()?, &verified)
            }

            /// Insert a new journaled worktree record at RFC 3339 timestamp `now`
            /// (decision 0138 ruling 1).
            pub fn record_worktree_at(
                &self,
                record: &NewTreeRecord<'_>,
                now: &str,
            ) -> Result<TreeRecord, StoreError> {
                worktrees::record_worktree_at(&mut *self.$field.lock()?, record, now)
            }

            /// Look up one worktree record by its `realm` and [`TreeKey`].
            pub fn worktree(
                &self,
                realm: &str,
                key: &TreeKey,
            ) -> Result<Option<TreeRecord>, StoreError> {
                worktrees::worktree(&mut *self.$field.lock()?, realm, key)
            }

            /// Look up one worktree record by exact stored path.
            pub fn worktree_by_path(&self, path: &Path) -> Result<Option<TreeRecord>, StoreError> {
                worktrees::worktree_by_path(&mut *self.$field.lock()?, path)
            }

            /// List all journaled worktree records in creation order.
            pub fn list_worktrees(&self) -> Result<Vec<TreeRecord>, StoreError> {
                worktrees::list_worktrees(&mut *self.$field.lock()?)
            }

            /// Transition the [`TreeState`] of an existing worktree record scoped to `realm`.
            pub fn set_worktree_state(
                &self,
                realm: &str,
                key: &TreeKey,
                state: TreeState,
            ) -> Result<TreeRecord, StoreError> {
                worktrees::set_worktree_state(&mut *self.$field.lock()?, realm, key, state)
            }
        }
    };
}

macro_rules! impl_pg_coordination_store {
    ($ty:ty, $field:ident) => {
        impl CoordinationStore for $ty {
            fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
                coordination::enqueue(&mut *self.$field.lock()?, entry, now)
            }

            fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
                coordination::list_queue(&mut *self.$field.lock()?)
            }

            fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
                coordination::active_cooldowns(&mut *self.$field.lock()?, now)
            }

            fn claim_next(
                &self,
                ask: &ClaimRequest<'_>,
                judge: Judge<'_>,
            ) -> Result<ClaimOutcome, StoreError> {
                self.$field.claim_next(ask, judge)
            }
        }
    };
}

/// PostgreSQL [`EventLog`] backend over `brokkr_runs` and `brokkr_events`.
pub struct PgEventLog {
    client: Mutex<PgClient>,
}

impl PgEventLog {
    /// Connect to PostgreSQL and initialize the event-log tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        Ok(Self {
            client: connect_initialized(config, schema::SchemaKind::EventLog)?,
        })
    }
}

impl_pg_event_log!(PgEventLog, client);

/// PostgreSQL [`ProjectionStore`] backend over `brokkr_projected_runs` and
/// `brokkr_projected_events`.
pub struct PgProjectionStore {
    client: Mutex<PgClient>,
}

impl PgProjectionStore {
    /// Connect to PostgreSQL and initialize the projection tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        Ok(Self {
            client: connect_initialized(config, schema::SchemaKind::Projection)?,
        })
    }
}

impl_pg_projection_store!(PgProjectionStore, client);

/// PostgreSQL [`CoordinationStore`] backend over `brokkr_queue_entries`,
/// `brokkr_queue_waits`, and `brokkr_provider_cooldowns`.
pub struct PgCoordinationStore {
    client: CoordinationClient,
}

impl PgCoordinationStore {
    /// Connect to PostgreSQL and initialize the coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let client = connect_initialized(config, schema::SchemaKind::Coordination)?;
        Ok(Self {
            client: CoordinationClient::new(client),
        })
    }
}

impl_pg_coordination_inherent!(PgCoordinationStore, client);
impl_pg_coordination_store!(PgCoordinationStore, client);

/// Unified PostgreSQL backend implementing [`EventLog`], [`ProjectionStore`],
/// and [`CoordinationStore`] over a single PostgreSQL database.
pub struct PgStore {
    event_log: Mutex<PgClient>,
    projections: Mutex<PgClient>,
    coordination: CoordinationClient,
}

impl PgStore {
    /// Connect to PostgreSQL and initialize all event-log, projection, and
    /// coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let event_log = connect_initialized(config, schema::SchemaKind::EventLog)?;
        let projections = connect_initialized(config, schema::SchemaKind::Projection)?;
        let coordination = connect_initialized(config, schema::SchemaKind::Coordination)?;
        Ok(Self {
            event_log,
            projections,
            coordination: CoordinationClient::new(coordination),
        })
    }

    /// Connect to an already-initialized PostgreSQL store strictly read-only,
    /// verifying schema compatibility without running any DDL or write queries.
    pub fn connect_read_only(config: &PgConfig) -> Result<Self, PgError> {
        let event_log = connect_read_only_checked(config, schema::SchemaKind::EventLog)?;
        let projections = connect_read_only_checked(config, schema::SchemaKind::Projection)?;
        let coordination = connect_read_only_checked(config, schema::SchemaKind::Coordination)?;
        Ok(Self {
            event_log,
            projections,
            coordination: CoordinationClient::new(coordination),
        })
    }

    #[cfg(test)]
    pub(crate) fn list_projected_headers(
        &self,
    ) -> Result<Vec<(String, StoredProjectionRun)>, StoreError> {
        projection::list_run_headers(&mut lock_client(&self.projections))
    }

    /// Read the authoritative event log and full projection parity inside a
    /// single `REPEATABLE READ READ ONLY` snapshot transaction so concurrent
    /// writers cannot expose mixed generations between event log, projected
    /// run headers, and projected events.
    ///
    /// Returns `Err(log_err)` if reading or verifying the event log fails.
    /// Otherwise returns `(verified_runs, projection_parity_result)` so callers
    /// can report verified log health and probe coordination even when
    /// projection decoding fails.
    pub fn inspect_doctor_snapshot(
        &self,
    ) -> Result<(Vec<VerifiedRun>, Result<ProjectionParity, StoreError>), StoreError> {
        enum SnapshotAbort {
            ProjectionFailed,
            Store(StoreError),
        }

        let mut client = lock_client(&self.event_log);
        let mut verified_out = None;
        let mut proj_err_out = None;
        match client.in_transaction_with_begin(
            "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
            |tx| {
                let verified = event_log::read_verified_log_tx(tx).map_err(SnapshotAbort::Store)?;
                match projection::inspect_projection_parity_tx(tx, &verified) {
                    Ok(parity) => Ok((verified, parity)),
                    Err(err) => {
                        verified_out = Some(verified);
                        proj_err_out = Some(err);
                        Err(SnapshotAbort::ProjectionFailed)
                    }
                }
            },
            |pg| SnapshotAbort::Store(pg.into_store_error()),
        ) {
            Ok((verified, parity)) => Ok((verified, Ok(parity))),
            Err(SnapshotAbort::ProjectionFailed) => Ok((
                verified_out.expect("verified set before ProjectionFailed"),
                Err(proj_err_out.expect("proj_err set before ProjectionFailed")),
            )),
            Err(SnapshotAbort::Store(err)) => Err(err),
        }
    }

    /// Atomically migrate `runs` into an empty PostgreSQL database over a raw
    /// `client` inside a single `READ COMMITTED` transaction serialized by an
    /// exclusive advisory lock and table locks (decision 0129): initializes
    /// schemas in-transaction, refuses any non-empty event-log, projection, or
    /// coordination table, imports local runs, rebuilds projections, syncs
    /// cooldowns, and runs `verify` before committing, rolling back all DDL and
    /// data on any refusal or failure.
    pub fn migrate_empty_database<E>(
        client: &mut PgClient,
        runs: &[PgMigrationRun<'_>],
        verify: impl FnOnce(&mut PgMigrationView<'_>) -> Result<(), E>,
    ) -> Result<Result<bool, E>, StoreError> {
        migrate::migrate_empty_database(client, runs, verify)
    }
}

impl_pg_event_log!(PgStore, event_log);
impl_pg_projection_store!(PgStore, projections);
impl_pg_coordination_inherent!(PgStore, coordination);
impl_pg_coordination_store!(PgStore, coordination);
