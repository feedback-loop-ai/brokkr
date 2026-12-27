//! Single-port PostgreSQL wrappers ([`PgEventLog`], [`PgProjectionStore`],
//! [`PgCoordinationStore`]) and the port-trait delegation macros shared with
//! [`crate::PgStore`].

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::page::Kept;
use brokkr_core::worktree::{TreeKey, TreeState};
use brokkr_core::Held;
use brokkr_store::ports::{
    read_verified_log, ClaimCheck, ClaimLease, ClaimOutcome, ClaimRequest, ClearAppend,
    CooldownApply, CooldownLockCheck, CoordinationStore, EventLog, Judge, KeptAsk, ListedRun,
    OffsetDateTime, PendingEvents, PortLockOutcome, PortStoreIdentity, ProjectionStore,
    RebuildCheck, RunMetadata, RunStarter,
};
use brokkr_store::{
    Attribution, Cooldown, CooldownRound, Disposal, EffectLifts, EntryId, Generation, HeldProbe,
    LiftGrant, LiftId, NewEntry, NewLiftGrant, NewTreeRecord, ProbeHold, QueueEntry, QueueRefusal,
    RoundAppend, Seen, StartRefusal, StoreError, TreeRecord, UnwrittenHold,
};
use serde_json::Value;

use crate::claim::CoordinationClient;
use crate::config::PgConfig;
use crate::error::PgError;
use crate::fence::{OwnedEventLogLink, PgHandleIdentity};
use crate::wire::PgClient;
use crate::{
    connect_initialized, coordination, event_log, fence, kept_runs, lock_client, locks, projection,
    schema, worktrees,
};

macro_rules! impl_pg_event_log {
    ($ty:ty, $field:ident, $id:ident, $colocated:expr) => {
        impl EventLog for $ty {
            fn store_identity(&self) -> PortStoreIdentity {
                self.$id.port_store_identity()
            }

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

            fn create_run_from(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
                starter: RunStarter<'_>,
            ) -> Result<(), StoreError> {
                event_log::create_run_from(
                    &mut lock_client(&self.$field),
                    run_id,
                    manifest,
                    envelopes,
                    starter.lease,
                    starter.origin,
                )
            }

            fn run_origin_host(&self, run_id: &str) -> Result<Option<String>, StoreError> {
                event_log::run_origin_host(&mut lock_client(&self.$field), run_id)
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
                _routes: &[(&str, &str)],
            ) -> Result<(), StoreError> {
                fence::prepare_route_fence_for_handle(&self.$id, run_id)
            }

            fn in_shared_fence_tx(&self, run_id: &str) -> bool {
                fence::in_shared_fence_tx_for_handle(&self.$id, run_id)
            }

            fn poison_shared_fence(&self, run_id: &str) {
                fence::poison_shared_fence_for_handle(&self.$id, run_id);
            }
        }
    };
}

macro_rules! impl_pg_projection_store {
    ($ty:ty, $field:ident, $id:ident) => {
        impl ProjectionStore for $ty {
            fn store_identity(&self) -> PortStoreIdentity {
                self.$id.port_store_identity()
            }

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

            fn kept_runs(&self, ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
                kept_runs::listed(&mut lock_client(&self.$field), ask)
            }

            fn keeps_runs(&self) -> bool {
                true
            }

            fn keep_run(&self, kept: &Kept) -> Result<(), StoreError> {
                kept_runs::keep(&mut lock_client(&self.$field), kept)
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
                coordination::sync_verified_cooldowns(
                    &mut *self.$field.lock()?,
                    self.event_link(),
                    &verified,
                )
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
    ($ty:ty, $field:ident, $id:ident) => {
        impl CoordinationStore for $ty {
            fn store_identity(&self) -> PortStoreIdentity {
                self.$id.port_store_identity()
            }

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
                coordination::apply_cooldowns(
                    &mut *self.$field.lock()?,
                    self.event_link(),
                    run_id,
                    envelopes,
                )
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
                locks::try_acquire_session_lock(
                    &self.$field,
                    &self.$id,
                    self.event_link(),
                    "run",
                    run_id,
                )
            }

            fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError> {
                locks::try_acquire_session_lock(
                    &self.$field,
                    &self.$id,
                    self.event_link(),
                    "dispatch",
                    "store",
                )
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
                coordination::append_clear_fenced(
                    &self.$field,
                    &self.$id,
                    self.event_link(),
                    run_id,
                    routes,
                    now,
                    append,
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

            fn queue_adopt_port_pinned(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                expected_lease: &str,
                _reason: &str,
                pin: Option<&brokkr_store::ports::EntryPin>,
            ) -> Result<(), StoreError> {
                coordination::queue_adopt_port(
                    &mut *self.$field.lock()?,
                    entry,
                    worker,
                    generation,
                    expected_lease,
                    pin,
                )
            }

            fn queue_spawn_port_pinned(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                _reason: &str,
                pin: Option<&brokkr_store::ports::EntryPin>,
            ) -> Result<(), StoreError> {
                coordination::queue_spawn_port(
                    &mut *self.$field.lock()?,
                    entry,
                    worker,
                    generation,
                    pin,
                )
            }

            fn queue_entry_spawned(&self, entry: EntryId) -> Result<bool, StoreError> {
                coordination::queue_entry_spawned(&mut *self.$field.lock()?, entry)
            }

            fn apply_cooldowns_counted(
                &self,
                run_id: &str,
                envelopes: &[EventEnvelope],
            ) -> Result<CooldownApply, StoreError> {
                coordination::apply_cooldowns_counted(
                    &mut *self.$field.lock()?,
                    self.event_link(),
                    run_id,
                    envelopes,
                )
            }

            fn sync_pending_cooldowns_checked(
                &self,
                runs: Option<&[String]>,
                load_pending: PendingEvents<'_>,
                _check_lock: CooldownLockCheck<'_>,
            ) -> Result<u64, StoreError> {
                self.sync_pending_cooldowns_for(runs, load_pending)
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
    client: Arc<Mutex<PgClient>>,
    config: Box<PgConfig>,
    identity: Arc<PgHandleIdentity>,
    colocated_coordination: bool,
}

impl PgEventLog {
    /// Connect to PostgreSQL and initialize the event-log tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::EventLog)?;
        Ok(Self {
            client: Arc::new(client),
            config: Box::new(config.clone()),
            identity,
            colocated_coordination: false,
        })
    }
}

impl PgEventLog {
    pub(crate) fn from_store(
        client: Arc<Mutex<PgClient>>,
        config: Box<PgConfig>,
        identity: Arc<PgHandleIdentity>,
        colocated_coordination: bool,
    ) -> Self {
        Self {
            client,
            config,
            identity,
            colocated_coordination,
        }
    }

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

    pub(crate) fn from_store(
        client: Arc<Mutex<PgClient>>,
        identity: Arc<PgHandleIdentity>,
    ) -> Self {
        Self { client, identity }
    }
}

impl_pg_projection_store!(PgProjectionStore, client, identity);

/// PostgreSQL [`CoordinationStore`] backend over `brokkr_queue_entries`,
/// `brokkr_queue_waits`, and `brokkr_provider_cooldowns`.
pub struct PgCoordinationStore {
    client: CoordinationClient,
    identity: Arc<PgHandleIdentity>,
    event_link: Option<OwnedEventLogLink>,
}

impl PgCoordinationStore {
    /// Connect to PostgreSQL and initialize the coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::Coordination)?;
        Ok(Self {
            client: CoordinationClient::new(Arc::new(client), config.clone(), Default::default()),
            identity,
            event_link: None,
        })
    }
}

impl PgCoordinationStore {
    pub(crate) fn from_store(
        client: CoordinationClient,
        identity: Arc<PgHandleIdentity>,
        event_link: Option<OwnedEventLogLink>,
    ) -> Self {
        Self {
            client,
            identity,
            event_link,
        }
    }

    fn event_link(&self) -> Option<&OwnedEventLogLink> {
        self.event_link.as_ref()
    }
}

impl_pg_coordination_inherent!(PgCoordinationStore, client);
impl_pg_coordination_store!(PgCoordinationStore, client, identity);
