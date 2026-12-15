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

use brokkr_store::ports::{ClearAppend, CooldownLockCheck, PendingEvents, RebuildCheck};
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
    CoordinationStore, DynJournal, EventLog, Journal, Judge, PortLockOutcome, ProjectionParity,
    ProjectionStore, RunMetadata, VerifiedRun,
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
mod locks;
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
mod fence_split_tests;
#[cfg(test)]
mod fence_tests;
#[cfg(test)]
mod mock_sql_tests;
#[cfg(test)]
mod ports_tests;
#[cfg(test)]
mod slice2b_tests;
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
use fence::{PgHandleIdentity, PgSessionContext};
pub use migrate::{PgMigrationRun, PgMigrationView};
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
    Ok((Mutex::new(client), PgHandleIdentity::new(session)))
}

macro_rules! impl_pg_event_log {
    ($ty:ty, $field:ident, $id:ident, $colocated:expr) => {
        impl EventLog for $ty {
            fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
                event_log::create_run(&mut lock_client(&self.$field), run_id, manifest)
            }

            fn create_run_with_events(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                event_log::create_run_with_events(
                    &mut lock_client(&self.$field),
                    run_id,
                    manifest,
                    envelopes,
                )
            }

            fn create_run_with_events_fenced(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
                lease: ClaimLease<'_>,
            ) -> Result<(), StoreError> {
                event_log::create_run_with_events_fenced(
                    &mut lock_client(&self.$field),
                    run_id,
                    manifest,
                    envelopes,
                    lease,
                )
            }

            fn append_envelopes(
                &self,
                run_id: &str,
                expected_head: (u64, &str),
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                event_log::append_envelopes(
                    &self.$field,
                    self.pg_config(),
                    &self.$id,
                    run_id,
                    expected_head,
                    envelopes,
                    $colocated(self),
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
                event_log::head(&self.$field, &self.$id, run_id)
            }

            fn read_stream(
                &self,
                run_id: &str,
                from_seq: u64,
            ) -> Result<Vec<EventEnvelope>, StoreError> {
                event_log::read_stream(&self.$field, &self.$id, run_id, from_seq)
            }

            fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
                event_log::manifest_port(&self.$field, &self.$id, run_id)
            }

            fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
                event_log::run_metadata_port(&self.$field, &self.$id, run_id)
            }

            fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
                event_log::run_claim_lease(&mut lock_client(&self.$field), run_id)
            }

            fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
                event_log::list_run_ids(&mut lock_client(&self.$field))
            }

            fn prepare_route_fence(
                &self,
                run_id: &str,
                routes: &[(&str, &str)],
            ) -> Result<(), StoreError> {
                fence::prepare_route_fence_for_handle(&self.$field, &self.$id, run_id, routes)
            }

            fn in_shared_fence_tx(&self, run_id: &str) -> bool {
                fence::in_shared_fence_tx_for_handle(&self.$id, run_id)
            }

            fn poison_shared_fence(&self, run_id: &str) {
                fence::poison_shared_fence_for_handle(&self.$id, run_id);
            }

            fn bump_route_epochs(&self, routes: &[(&str, &str)]) -> Result<(), StoreError> {
                fence::bump_split_route_epochs(&self.$field, $colocated(self), routes)
            }
        }
    };
}

macro_rules! impl_pg_projection_store {
    ($ty:ty, $field:ident, $id:ident) => {
        impl ProjectionStore for $ty {
            fn apply_envelopes(
                &self,
                run_id: &str,
                manifest: Option<&Value>,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                projection::apply_envelopes(&self.$field, &self.$id, run_id, manifest, envelopes)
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

            fn rebuild_from_checked(
                &self,
                log: &dyn EventLog,
                check: RebuildCheck<'_>,
            ) -> Result<u64, StoreError> {
                projection::rebuild_from_checked(&mut lock_client(&self.$field), log, check)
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
                <Self as CoordinationStore>::apply_cooldowns(self, run_id, envelopes)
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

macro_rules! impl_pg_queue_link {
    ($method:ident, $field:ident, $mode:ident) => {
        fn $method(
            &self,
            entry: EntryId,
            worker: &str,
            generation: Generation,
            run_id: &str,
            _reason: &str,
        ) -> Result<(), StoreError> {
            coordination::queue_link_port(
                &mut *self.$field.lock()?,
                entry,
                worker,
                generation,
                run_id,
                coordination::QueueLink::$mode,
            )
        }
    };
}

macro_rules! impl_pg_coordination_store {
    ($ty:ty, $field:ident, $id:ident, $prepare:expr) => {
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
                self.claim_next_checked(ask, judge, &mut |_| Ok(()))
            }

            fn claim_next_checked(
                &self,
                ask: &ClaimRequest<'_>,
                judge: Judge<'_>,
                check: ClaimCheck<'_>,
            ) -> Result<ClaimOutcome, StoreError> {
                self.$field.claim_next(ask, judge, check)
            }

            fn apply_cooldowns(
                &self,
                run_id: &str,
                envelopes: &[EventEnvelope],
            ) -> Result<u64, StoreError> {
                coordination::apply_cooldowns(&mut *self.$field.lock()?, run_id, envelopes)
            }

            fn dispatch_hold(&self, pid: u32) -> Result<Generation, StoreError> {
                coordination::dispatch_hold(&mut *self.$field.lock()?, pid)
            }

            fn dispatch_holder(&self) -> Result<Option<(Generation, u32, String)>, StoreError> {
                coordination::dispatch_holder(&mut *self.$field.lock()?)
            }

            fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError> {
                coordination::queue_entry(&mut *self.$field.lock()?, id)
            }

            impl_pg_queue_link!(queue_link_port, $field, StandingClaim);

            fn queue_reclaim_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                _reason: &str,
            ) -> Result<(), StoreError> {
                coordination::queue_reclaim_port(
                    &mut *self.$field.lock()?,
                    entry,
                    worker,
                    generation,
                )
            }

            fn claim_lease_stands(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
            ) -> Result<bool, StoreError> {
                coordination::claim_lease_stands(
                    &mut *self.$field.lock()?,
                    entry,
                    worker,
                    generation,
                )
            }

            impl_pg_queue_link!(queue_reconcile_link, $field, Reconcile);

            fn queue_reconcile_reclaim(
                &self,
                entry: EntryId,
                _worker: &str,
                generation: Generation,
                _reason: &str,
            ) -> Result<(), StoreError> {
                coordination::queue_reconcile_reclaim(&mut *self.$field.lock()?, entry, generation)
            }

            fn queue_fail_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                refused: Option<StartRefusal>,
                bound: NonZeroU32,
                _reason: &str,
            ) -> Result<Disposal, StoreError> {
                coordination::queue_fail_port(
                    &mut *self.$field.lock()?,
                    entry,
                    worker,
                    generation,
                    refused,
                    bound,
                )
            }

            fn try_lock_run(&self, run_id: &str) -> Result<PortLockOutcome, StoreError> {
                locks::try_acquire_session_lock(self.$field.config(), "run", run_id)
            }

            fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError> {
                locks::try_acquire_session_lock(self.$field.config(), "dispatch", "store")
            }

            fn cooldown_rounds(
                &self,
                run_id: &str,
                event_seq: u64,
                site: &str,
            ) -> Result<Vec<Cooldown>, StoreError> {
                coordination::cooldown_rounds(&mut *self.$field.lock()?, run_id, event_seq, site)
            }

            fn cooldown_held_rounds(
                &self,
                run_id: &str,
                event_seq: u64,
                site: &str,
            ) -> Result<BTreeMap<u64, Held>, StoreError> {
                coordination::cooldown_held_rounds(
                    &mut *self.$field.lock()?,
                    run_id,
                    event_seq,
                    site,
                )
            }

            fn effect_lifts(
                &self,
                _run_id: &str,
                _effect_id: &str,
            ) -> Result<EffectLifts, StoreError> {
                Ok(EffectLifts::default())
            }

            fn lift_high_water(&self) -> Result<Option<i64>, StoreError> {
                Ok(None)
            }

            fn append_round(
                &self,
                _row: CooldownRound<'_>,
                _held: Option<Held>,
            ) -> Result<RoundAppend, StoreError> {
                Ok(RoundAppend::NoTable)
            }

            fn hold_probe(
                &self,
                hold: &ProbeHold<'_>,
                _grant: Option<&LiftGrant>,
                _now: OffsetDateTime,
            ) -> Result<HeldProbe, StoreError> {
                Err(QueueRefusal::ProbeHoldUnstorable(Box::new(UnwrittenHold {
                    run_id: hold.run_id.to_string(),
                    provider: hold.provider.to_string(),
                    route: hold.route.to_string(),
                }))
                .into())
            }

            fn end_probe(
                &self,
                _held: Option<HeldProbe>,
                _answered: bool,
                _now: OffsetDateTime,
            ) -> Result<(), StoreError> {
                Ok(())
            }

            fn settle_probe_holds(
                &self,
                _run_id: &str,
                _settled: &[String],
                _now: OffsetDateTime,
            ) -> Result<(), StoreError> {
                Ok(())
            }

            fn check_probe_holds(
                &self,
                _run_id: &str,
                _settled: &[String],
            ) -> Result<(), StoreError> {
                Ok(())
            }

            fn append_clear_fenced(
                &self,
                run_id: &str,
                routes: &[(&str, &str)],
                now: OffsetDateTime,
                _load_pending: PendingEvents<'_>,
                append: ClearAppend<'_>,
            ) -> Result<EventEnvelope, StoreError> {
                let mut prepared = || {
                    ($prepare)(self, run_id, routes)?;
                    append()
                };
                coordination::append_clear_fenced(
                    &mut *self.$field.lock()?,
                    &self.$id,
                    run_id,
                    routes,
                    now,
                    &mut prepared,
                )
            }

            // PostgreSQL fences route locks and has no cool-down append lock.
            fn append_clear_fenced_checked(
                &self,
                fenced_run: &str,
                routes: &[(&str, &str)],
                now: OffsetDateTime,
                pending_events: PendingEvents<'_>,
                _check_lock: CooldownLockCheck<'_>,
                write_events: ClearAppend<'_>,
            ) -> Result<EventEnvelope, StoreError> {
                self.append_clear_fenced(fenced_run, routes, now, pending_events, write_events)
            }

            fn fenced_append_handles_cooldown_lock(&self) -> bool {
                true
            }

            fn queue_latch(
                &self,
                entry: EntryId,
                finding: &str,
                seen: Seen,
                by: Attribution<'_>,
            ) -> Result<(), StoreError> {
                coordination::queue_latch(&mut *self.$field.lock()?, entry, finding, seen, by)
            }

            fn queue_repin(
                &self,
                entry: EntryId,
                payload: &str,
                seen: Seen,
                by: Attribution<'_>,
            ) -> Result<(), StoreError> {
                coordination::queue_repin(&mut *self.$field.lock()?, entry, payload, seen, by)
            }

            fn queue_entry_claim_generation(
                &self,
                entry: EntryId,
            ) -> Result<Option<Generation>, StoreError> {
                coordination::queue_entry_claim_generation(&mut *self.$field.lock()?, entry)
            }

            fn queue_entry_claim_lease(
                &self,
                entry: EntryId,
            ) -> Result<Option<(String, Generation)>, StoreError> {
                coordination::queue_entry_claim_lease(&mut *self.$field.lock()?, entry)
            }

            fn queue_adopt_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                expected_lease: &str,
                _reason: &str,
            ) -> Result<(), StoreError> {
                coordination::queue_adopt_port(
                    &mut *self.$field.lock()?,
                    entry,
                    worker,
                    generation,
                    expected_lease,
                )
            }

            fn queue_spawn_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                _reason: &str,
            ) -> Result<(), StoreError> {
                coordination::queue_spawn_port(&mut *self.$field.lock()?, entry, worker, generation)
            }

            fn queue_entry_spawned(&self, entry: EntryId) -> Result<bool, StoreError> {
                coordination::queue_entry_spawned(&mut *self.$field.lock()?, entry)
            }

            fn apply_cooldowns_counted(
                &self,
                run_id: &str,
                envelopes: &[EventEnvelope],
            ) -> Result<CooldownApply, StoreError> {
                coordination::apply_cooldowns_counted(&mut *self.$field.lock()?, run_id, envelopes)
            }

            fn sync_pending_cooldowns_checked(
                &self,
                load_pending: PendingEvents<'_>,
                _check_lock: CooldownLockCheck<'_>,
            ) -> Result<u64, StoreError> {
                self.sync_pending_cooldowns(load_pending)
            }

            fn clear_cooldown_pending(
                &self,
                _run_id: &str,
                _through_seq: u64,
            ) -> Result<(), StoreError> {
                Ok(())
            }

            fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
                Ok(Vec::new())
            }

            fn grant_lifts(
                &self,
                _grants: &[NewLiftGrant<'_>],
                _now: OffsetDateTime,
            ) -> Result<Vec<LiftId>, StoreError> {
                Err(QueueRefusal::LiftUnstorable.into())
            }

            fn mark_lift_handled(
                &self,
                _run_id: &str,
                _command_id: &str,
            ) -> Result<(), StoreError> {
                Err(QueueRefusal::LiftUnstorable.into())
            }

            fn is_lift_handled(
                &self,
                _run_id: &str,
                _command_id: &str,
            ) -> Result<bool, StoreError> {
                Ok(false)
            }
        }
    };
}

/// PostgreSQL [`EventLog`] backend over `brokkr_runs` and `brokkr_events`.
pub struct PgEventLog {
    client: Mutex<PgClient>,
    config: PgConfig,
    identity: Arc<PgHandleIdentity>,
    colocated_coordination: bool,
}

impl PgEventLog {
    /// Connect to PostgreSQL and initialize the event-log tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::EventLog)?;
        Ok(Self {
            client,
            config: config.clone(),
            identity,
            colocated_coordination: false,
        })
    }
}

impl PgEventLog {
    fn pg_config(&self) -> &PgConfig {
        &self.config
    }
}

impl_pg_event_log!(PgEventLog, client, identity, |this: &PgEventLog| this
    .colocated_coordination);

/// PostgreSQL [`ProjectionStore`] backend over `brokkr_projected_runs` and
/// `brokkr_projected_events`.
pub struct PgProjectionStore {
    client: Arc<Mutex<PgClient>>,
    identity: Arc<PgHandleIdentity>,
}

impl PgProjectionStore {
    /// Connect to PostgreSQL and initialize the projection tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::Projection)?;
        Ok(Self {
            client: Arc::new(client),
            identity,
        })
    }
}

impl_pg_projection_store!(PgProjectionStore, client, identity);

/// PostgreSQL [`CoordinationStore`] backend over `brokkr_queue_entries`,
/// `brokkr_queue_waits`, and `brokkr_provider_cooldowns`.
pub struct PgCoordinationStore {
    client: CoordinationClient,
    identity: Arc<PgHandleIdentity>,
}

impl PgCoordinationStore {
    /// Connect to PostgreSQL and initialize the coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::Coordination)?;
        Ok(Self {
            client: CoordinationClient::new(client, config.clone()),
            identity,
        })
    }
}

impl_pg_coordination_inherent!(PgCoordinationStore, client);
impl_pg_coordination_store!(
    PgCoordinationStore,
    client,
    identity,
    |_: &PgCoordinationStore, _, _| Ok::<(), StoreError>(())
);

/// Unified PostgreSQL backend implementing [`EventLog`], [`ProjectionStore`],
/// and [`CoordinationStore`] over a single PostgreSQL database.
pub struct PgStore {
    event_log: Mutex<PgClient>,
    projections: Arc<Mutex<PgClient>>,
    coordination: CoordinationClient,
    event_identity: Arc<PgHandleIdentity>,
    proj_identity: Arc<PgHandleIdentity>,
    coord_identity: Arc<PgHandleIdentity>,
    colocated_coordination: bool,
}

impl PgStore {
    fn connect_trio(
        config: &PgConfig,
        mode: ConnectMode,
    ) -> Result<[(PgClient, PgSessionContext); 3], PgError> {
        Ok([
            connect_store_client(config, schema::SchemaKind::EventLog, mode)?,
            connect_store_client(config, schema::SchemaKind::Projection, mode)?,
            connect_store_client(config, schema::SchemaKind::Coordination, mode)?,
        ])
    }

    fn assemble(
        config: &PgConfig,
        clients: [PgClient; 3],
        identities: [Arc<PgHandleIdentity>; 3],
        colocated_coordination: bool,
    ) -> Self {
        let [event_log, projections, coordination] = clients;
        let [event_identity, proj_identity, coord_identity] = identities;
        Self {
            event_log: Mutex::new(event_log),
            projections: Arc::new(Mutex::new(projections)),
            coordination: CoordinationClient::new(Mutex::new(coordination), config.clone()),
            event_identity,
            proj_identity,
            coord_identity,
            colocated_coordination,
        }
    }

    /// Connect to PostgreSQL and initialize all event-log, projection, and
    /// coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let [(mut event_log, event_session), (mut projections, proj_session), (mut coordination, coord_session)] =
            Self::connect_trio(config, ConnectMode::Initialize)?;
        let coord_identity = PgHandleIdentity::new(coord_session);
        let (event_identity, colocated_coordination) = fence::link_live_identity(
            &mut event_log,
            event_session,
            &mut coordination,
            &coord_identity,
        )?;
        let (proj_identity, _) = fence::link_live_identity(
            &mut projections,
            proj_session,
            &mut coordination,
            &coord_identity,
        )?;
        Ok(Self::assemble(
            config,
            [event_log, projections, coordination],
            [event_identity, proj_identity, coord_identity],
            colocated_coordination,
        ))
    }

    /// Connect to an already-initialized PostgreSQL store strictly read-only,
    /// verifying schema compatibility without running any DDL or write queries.
    pub fn connect_read_only(config: &PgConfig) -> Result<Self, PgError> {
        let [(event_log, event_session), (projections, proj_session), (coordination, coord_session)] =
            Self::connect_trio(config, ConnectMode::ReadOnly)?;
        Ok(Self::assemble(
            config,
            [event_log, projections, coordination],
            [
                PgHandleIdentity::new(event_session),
                PgHandleIdentity::new(proj_session),
                PgHandleIdentity::new(coord_session),
            ],
            false,
        ))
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
        let log = PgEventLog {
            client: self.event_log,
            config: self.coordination.config().clone(),
            identity: self.event_identity,
            colocated_coordination: self.colocated_coordination,
        };
        let proj = PgProjectionStore {
            client: self.projections,
            identity: self.proj_identity,
        };
        let coord = PgCoordinationStore {
            client: self.coordination,
            identity: self.coord_identity,
        };
        Journal::new(Box::new(log), Box::new(proj), Box::new(coord))
    }
}

impl PgStore {
    fn pg_config(&self) -> &PgConfig {
        self.coordination.config()
    }
}

impl_pg_event_log!(PgStore, event_log, event_identity, |this: &PgStore| this
    .colocated_coordination);
impl_pg_projection_store!(PgStore, projections, proj_identity);
impl_pg_coordination_inherent!(PgStore, coordination);
impl_pg_coordination_store!(
    PgStore,
    coordination,
    coord_identity,
    |this: &PgStore, run_id, routes| this.prepare_route_fence(run_id, routes)
);
