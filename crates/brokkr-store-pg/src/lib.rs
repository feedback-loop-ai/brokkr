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

use brokkr_core::page::Kept;
use brokkr_store::ports::{
    ClearAppend, CooldownLockCheck, KeptAsk, ListedRun, PendingEvents, RebuildCheck,
};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::worktree::{TreeKey, TreeState};
use brokkr_core::Held;
use brokkr_store::ports::OffsetDateTime;
#[cfg(test)]
use brokkr_store::ports::StoredProjectionRun;
use brokkr_store::ports::{
    read_verified_log, ClaimCheck, ClaimLease, ClaimOutcome, ClaimRequest, CooldownApply,
    CoordinationStore, DynJournal, EventLog, Judge, PortLockOutcome, PortStoreIdentity,
    ProjectionParity, ProjectionStore, RunMetadata, RunStarter, VerifiedRun,
};
use brokkr_store::{
    Attribution, Cooldown, CooldownRound, Disposal, EffectLifts, EntryId, Generation, HeldProbe,
    LiftGrant, LiftId, NewEntry, NewLiftGrant, ProbeHold, QueueEntry, QueueRefusal, RoundAppend,
    Seen, StartRefusal, StoreError, UnwrittenHold,
};
use brokkr_store::{NewTreeRecord, TreeRecord};
use serde_json::Value;

mod claim;
mod config;
mod coordination;
mod error;
mod event_log;
mod fence;
mod fence_epochs;
mod kept_runs;
mod locks;
mod migrate;
mod projection;
mod schema;
mod scram;
#[macro_use]
mod store_ports;
mod subscription;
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
mod fence_r17_tests;
#[cfg(test)]
mod fence_split_tests;
#[cfg(test)]
mod fence_tests;
#[cfg(test)]
mod kept_runs_tests;
#[cfg(test)]
mod mock_sql_tests;
#[cfg(test)]
mod origin_tests;
#[cfg(test)]
mod ports_tests;
#[cfg(test)]
mod realm_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod slice2b_tests;
#[cfg(test)]
mod subscription_tests;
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
use fence::{OwnedEventLogLink, PgHandleIdentity, PgSessionContext};
pub use locks::advisory_key;
pub use migrate::{PgMigrationRun, PgMigrationView};
pub use store_ports::{PgCoordinationStore, PgEventLog, PgProjectionStore};
pub use wire::{PgClient, PgRow, QueryResult};

fn lock_client(mutex: &Mutex<PgClient>) -> MutexGuard<'_, PgClient> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy)]
enum ConnectMode {
    Initialize,
    ReadOnly,
}

fn connect_store_client(
    config: &PgConfig,
    kind: schema::SchemaKind,
    mode: ConnectMode,
) -> Result<(PgClient, PgSessionContext), PgError> {
    let mut client = PgClient::connect(config)?;
    match mode {
        ConnectMode::Initialize => schema::init_schema(&mut client, kind)?,
        ConnectMode::ReadOnly => schema::verify_schema_read_only(&mut client, kind)?,
    }
    let session = fence::read_session_context(&mut client)?;
    Ok((client, session))
}

fn connect_initialized(
    config: &PgConfig,
    kind: schema::SchemaKind,
) -> Result<(Mutex<PgClient>, Arc<PgHandleIdentity>), PgError> {
    let (client, session) = connect_store_client(config, kind, ConnectMode::Initialize)?;
    Ok((Mutex::new(client), PgHandleIdentity::standalone(session)))
}

/// Unified PostgreSQL backend implementing [`EventLog`], [`ProjectionStore`],
/// and [`CoordinationStore`] over a single PostgreSQL store whose ports may
/// target one database or split schemas, roles, or servers.
pub struct PgStore {
    event_config: Box<PgConfig>,
    event_log: Arc<Mutex<PgClient>>,
    projections: Arc<Mutex<PgClient>>,
    coordination: CoordinationClient,
    event_identity: Arc<PgHandleIdentity>,
    proj_identity: Arc<PgHandleIdentity>,
    coord_identity: Arc<PgHandleIdentity>,
    event_link: OwnedEventLogLink,
    colocated_coordination: bool,
}

impl PgStore {
    fn connect_trio(
        event_cfg: &PgConfig,
        proj_cfg: &PgConfig,
        coord_cfg: &PgConfig,
        mode: ConnectMode,
    ) -> Result<[(PgClient, PgSessionContext); 3], PgError> {
        Ok([
            connect_store_client(event_cfg, schema::SchemaKind::EventLog, mode)?,
            connect_store_client(proj_cfg, schema::SchemaKind::Projection, mode)?,
            connect_store_client(coord_cfg, schema::SchemaKind::Coordination, mode)?,
        ])
    }

    fn assemble(
        store_id: uuid::Uuid,
        event_cfg: &PgConfig,
        coord_cfg: &PgConfig,
        clients: [PgClient; 3],
        identities: [Arc<PgHandleIdentity>; 3],
        colocated_coordination: bool,
        same_epoch_table: bool,
    ) -> Self {
        let [event_log, projections, coordination] = clients;
        let [event_identity, proj_identity, coord_identity] = identities;
        let event_log = Arc::new(Mutex::new(event_log));
        let event_link = OwnedEventLogLink {
            store_id,
            client: Arc::clone(&event_log),
            same_epoch_table,
        };
        Self {
            event_config: Box::new(event_cfg.clone()),
            event_log,
            projections: Arc::new(Mutex::new(projections)),
            coordination: CoordinationClient::new(
                Arc::new(Mutex::new(coordination)),
                coord_cfg.clone(),
                claim::ColocatedPorts {
                    event_log: colocated_coordination,
                    projections: proj_identity.is_same_database_as(&coord_identity),
                },
            ),
            event_identity,
            proj_identity,
            coord_identity,
            event_link,
            colocated_coordination,
        }
    }

    /// Connect to PostgreSQL and initialize all event-log, projection, and
    /// coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        Self::connect_split(config, config, config)
    }

    /// Connect one PostgreSQL store whose event log, projection, and
    /// coordination ports may target different schemas, roles, or servers
    /// (decision 0156, 2026-12-14 and 2026-12-15 rulings).
    pub fn connect_split(
        event_log_cfg: &PgConfig,
        projections_cfg: &PgConfig,
        coordination_cfg: &PgConfig,
    ) -> Result<Self, PgError> {
        let [(mut event_log, event_session), (mut projections, proj_session), (mut coordination, coord_session)] =
            Self::connect_trio(
                event_log_cfg,
                projections_cfg,
                coordination_cfg,
                ConnectMode::Initialize,
            )?;
        let same_live_server = fence::prove_same_live_server(&mut event_log, &mut coordination)?;
        fence::bind_or_verify_event_log(
            &mut event_log,
            &event_session,
            &mut coordination,
            same_live_server,
        )?;
        let store_id = uuid::Uuid::new_v4();
        let same_epoch_table = same_live_server
            && event_session.database == coord_session.database
            && event_session.schema == coord_session.schema;
        let colocated_coordination = same_epoch_table && event_session.user == coord_session.user;
        let coord_identity = PgHandleIdentity::for_store(store_id, coord_session);
        let event_identity = if colocated_coordination {
            PgHandleIdentity::in_group_for_store(store_id, coord_identity.live_group, event_session)
        } else {
            PgHandleIdentity::for_store(store_id, event_session)
        };
        let (proj_identity, _) = fence::link_live_identity(
            store_id,
            &mut projections,
            proj_session,
            &mut coordination,
            &coord_identity,
        )?;
        Ok(Self::assemble(
            store_id,
            event_log_cfg,
            coordination_cfg,
            [event_log, projections, coordination],
            [event_identity, proj_identity, coord_identity],
            colocated_coordination,
            same_epoch_table,
        ))
    }

    /// Connect to an already-initialized PostgreSQL store strictly read-only,
    /// verifying schema compatibility without running any DDL or write queries.
    pub fn connect_read_only(config: &PgConfig) -> Result<Self, PgError> {
        let [(event_log, event_session), (projections, proj_session), (coordination, coord_session)] =
            Self::connect_trio(config, config, config, ConnectMode::ReadOnly)?;
        let store_id = uuid::Uuid::new_v4();
        Ok(Self::assemble(
            store_id,
            config,
            config,
            [event_log, projections, coordination],
            [
                PgHandleIdentity::for_store(store_id, event_session),
                PgHandleIdentity::for_store(store_id, proj_session),
                PgHandleIdentity::for_store(store_id, coord_session),
            ],
            false,
            false,
        ))
    }

    /// Record that the work of a queue entry that started a run has merged.
    pub fn queue_merge(&self, entry: EntryId, by: Attribution<'_>) -> Result<(), StoreError> {
        coordination::queue_merge(&mut *self.coordination.lock()?, entry, by)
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
        projection::inspect_doctor_snapshot(&self.event_log)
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

    /// Split this unified PostgreSQL store into a type-erased [`DynJournal`]
    /// for runtime execution (`Engine`, `launch`, `dispatch`).
    pub fn into_dyn_journal(self) -> DynJournal {
        let log = PgEventLog::from_store(
            self.event_log,
            self.event_config,
            self.event_identity,
            self.colocated_coordination,
        );
        let proj = PgProjectionStore::from_store(self.projections, self.proj_identity);
        let coord = PgCoordinationStore::from_store(
            self.coordination,
            self.coord_identity,
            Some(self.event_link),
        );
        DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord))
            .expect("PgStore components share one store identity")
    }
}

impl PgStore {
    fn pg_config(&self) -> &PgConfig {
        &self.event_config
    }

    fn event_link(&self) -> Option<&OwnedEventLogLink> {
        Some(&self.event_link)
    }
}

impl_pg_event_log!(PgStore, event_log, event_identity, |this: &PgStore| this
    .colocated_coordination);
impl_pg_projection_store!(PgStore, projections, proj_identity);
impl_pg_coordination_inherent!(PgStore, coordination);
impl_pg_coordination_store!(PgStore, coordination, coord_identity);
