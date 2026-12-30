//! Single-port PostgreSQL wrappers ([`PgEventLog`], [`PgProjectionStore`],
//! [`PgCoordinationStore`]) and the port-trait delegation macros shared with
//! [`crate::PgStore`].

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{ClaimLease, EventLog, PortStoreIdentity, RunMetadata, RunStarter};
use brokkr_store::StoreError;
use serde_json::Value;

use crate::config::PgConfig;
use crate::error::PgError;
use crate::fence::PgHandleIdentity;
use crate::wire::PgClient;
use crate::{connect_initialized, event_log, fence, schema};

macro_rules! impl_pg_event_log {
    ($ty:ty, $field:ident, $id:ident, $colocated:expr) => {
        impl EventLog for $ty {
            fn subscriber(&self) -> Option<brokkr_store::ports::subscription::Subscribe> {
                Some(crate::subscription::subscribe(
                    self.pg_config().clone(),
                    self.$id.session.clone(),
                    Arc::clone(&self.$field),
                ))
            }

            fn store_identity(&self) -> PortStoreIdentity {
                self.$id.port_store_identity()
            }

            fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
                event_log::create_run(
                    &mut *fence::lock_new_run(&self.$field, &self.$id)?,
                    run_id,
                    manifest,
                )
            }

            fn create_run_with_events(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                event_log::create_run_with_events(
                    &mut *fence::lock_new_run(&self.$field, &self.$id)?,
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
                    &mut *fence::lock_new_run(&self.$field, &self.$id)?,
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
                    &mut *fence::lock_new_run(&self.$field, &self.$id)?,
                    run_id,
                    manifest,
                    envelopes,
                    starter.lease,
                    starter.origin,
                )
            }

            fn run_origin_host(&self, run_id: &str) -> Result<Option<String>, StoreError> {
                fence::read_log(&self.$field, &self.$id, |tx| {
                    event_log::run_origin_host(tx, run_id)
                })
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
                    &mut *fence::lock_new_run(&self.$field, &self.$id)?,
                    run_id,
                    manifest,
                    envelopes,
                    None,
                )
            }

            fn adopt_run_stream(
                &self,
                run_id: &str,
                manifest: &brokkr_store::ports::AdoptionManifest,
                envelopes: &[EventEnvelope],
                arrival: &brokkr_store::Arrival,
            ) -> Result<(), StoreError> {
                brokkr_store::ports::validate_adoption_manifest(run_id, manifest, envelopes)?;
                event_log::import_run_stream(
                    &mut *fence::lock_new_run(&self.$field, &self.$id)?,
                    run_id,
                    &serde_json::to_value(manifest)?,
                    envelopes,
                    Some(arrival),
                )
            }

            fn arrival(&self, run_id: &str) -> Result<Option<brokkr_store::Arrival>, StoreError> {
                fence::read_log(&self.$field, &self.$id, |tx| event_log::arrival(tx, run_id))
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
                fence::read_log(&self.$field, &self.$id, |tx| {
                    event_log::run_claim_lease(tx, run_id)
                })
            }

            fn list_active_run_ids(&self) -> Result<Vec<String>, StoreError> {
                fence::read_log(&self.$field, &self.$id, event_log::list_active_run_ids)
            }

            fn find_run_by_claim_lease(&self, lease: &str) -> Result<Vec<String>, StoreError> {
                fence::read_log(&self.$field, &self.$id, |tx| {
                    event_log::find_run_by_claim_lease(tx, lease)
                })
            }

            fn run_ids_after(
                &self,
                after: &str,
                limit: NonZeroU32,
            ) -> Result<(Vec<String>, u64), StoreError> {
                fence::read_log(&self.$field, &self.$id, |tx| {
                    crate::kept_runs::run_ids_after(tx, after, limit.get())
                })
            }

            fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
                fence::read_log(&self.$field, &self.$id, event_log::list_run_ids)
            }

            fn prepare_route_fence(
                &self,
                run_id: &str,
                _routes: &[(&str, &str)],
            ) -> Result<(), StoreError> {
                fence::prepare_route_fence_for_handle(&self.$id, run_id)
            }

            fn in_shared_fence_tx(&self, run_id: &str) -> bool {
                fence::in_shared_log_transaction(&self.$id, run_id)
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
                fence::ProjectionClient::execute(
                    &self.$field,
                    &self.$id,
                    fence::ProjectionOp::Read,
                    |target| target.with(projection::list_runs),
                )
            }

            fn kept_runs(&self, ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
                fence::ProjectionClient::execute(
                    &self.$field,
                    &self.$id,
                    fence::ProjectionOp::Read,
                    |target| target.with(|db| kept_runs::listed(db, ask)),
                )
            }

            fn keeps_runs(&self) -> bool {
                fence::ProjectionClient::for_handle(&self.$field, &self.$id).keeps_runs()
            }

            fn keep_run(&self, kept: &Kept) -> Result<(), StoreError> {
                fence::ProjectionClient::execute(
                    &self.$field,
                    &self.$id,
                    fence::ProjectionOp::Keep(&kept.row.run_id),
                    |target| target.keep(kept),
                )
            }

            fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
                self.rebuild_from_checked(log, RebuildCheck::LostRuns(&Default::default()))
            }

            fn rebuild_from_checked(
                &self,
                log: &dyn EventLog,
                check: RebuildCheck<'_>,
            ) -> Result<u64, StoreError> {
                fence::ProjectionClient::execute(
                    &self.$field,
                    &self.$id,
                    fence::ProjectionOp::rebuild(log),
                    |target| projection::rebuild_from_checked(target, &self.$id, log, check),
                )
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
                self.$field.check_unfenced()?;
                if fence::reads_shared_log(log) {
                    return Err(brokkr_store::TopologyRefusal::NestedRouteFence.into());
                }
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
                worktrees::worktree(&self.$field, realm, key)
            }

            /// Look up one worktree record by exact stored path.
            pub fn worktree_by_path(&self, path: &Path) -> Result<Option<TreeRecord>, StoreError> {
                worktrees::worktree_by_path(&self.$field, path)
            }

            /// List all journaled worktree records in creation order.
            pub fn list_worktrees(&self) -> Result<Vec<TreeRecord>, StoreError> {
                worktrees::list_worktrees(&self.$field)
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

            fn list_active_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
                coordination::list_active_queue(&self.$field)
            }

            fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
                coordination::list_queue(&self.$field)
            }

            fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
                self.$field
                    .read(None, |tx| coordination::active_cooldowns(tx, now))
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
                self.$field.read(None, coordination::dispatch_holder)
            }

            fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError> {
                coordination::queue_entry(&self.$field, id)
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
                self.$field.read(None, |tx| {
                    coordination::claim_lease_stands(tx, entry, worker, generation)
                })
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

            #[doc(hidden)]
            fn may_hold_cooldown_append_lock(&self) -> bool {
                false
            }

            fn cooldown_rounds(
                &self,
                run_id: &str,
                event_seq: u64,
                site: &str,
            ) -> Result<Vec<Cooldown>, StoreError> {
                self.$field.read(None, |tx| {
                    coordination::cooldown_rounds(tx, run_id, event_seq, site)
                })
            }

            fn cooldown_held_rounds(
                &self,
                run_id: &str,
                event_seq: u64,
                site: &str,
            ) -> Result<BTreeMap<u64, Held>, StoreError> {
                self.$field.read(None, |tx| {
                    coordination::cooldown_held_rounds(tx, run_id, event_seq, site)
                })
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
                self.$field.check_unfenced()?;
                Ok(RoundAppend::NoTable)
            }

            fn hold_probe(
                &self,
                hold: &ProbeHold<'_>,
                _grant: Option<&LiftGrant>,
                _now: OffsetDateTime,
            ) -> Result<HeldProbe, StoreError> {
                self.$field.check_unfenced()?;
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
                self.$field.check_unfenced()?;
                Ok(())
            }

            fn settle_probe_holds(
                &self,
                _run_id: &str,
                _settled: &[String],
                _now: OffsetDateTime,
            ) -> Result<(), StoreError> {
                self.$field.check_unfenced()?;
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

            fn append_fenced_checked(
                &self,
                event_log: &dyn EventLog,
                clear: (&str, &[(&str, &str)], OffsetDateTime),
                pending_events: PendingEvents<'_>,
                _check_lock: CooldownLockCheck<'_>,
                write_events: ClearAppend<'_>,
            ) -> Result<EventEnvelope, StoreError> {
                // The common entry checks both owners before we acquire route
                // epochs. PostgreSQL uses route locks alone, even for waits.
                brokkr_store::ports::append_under_fence(
                    self,
                    event_log,
                    clear,
                    pending_events,
                    CooldownLockCheck::Available,
                    write_events,
                )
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
                self.$field.read(None, |tx| {
                    coordination::queue_entry_claim_generation(tx, entry)
                })
            }

            fn queue_entry_claim_lease(
                &self,
                entry: EntryId,
            ) -> Result<Option<(String, Generation)>, StoreError> {
                self.$field
                    .read(None, |tx| coordination::queue_entry_claim_lease(tx, entry))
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
                self.$field
                    .read(None, |tx| coordination::queue_entry_spawned(tx, entry))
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
                self.$field.check_unfenced()?;
                self.sync_pending_cooldowns_for(runs, load_pending)
            }

            fn clear_cooldown_pending(
                &self,
                _run_id: &str,
                _through_seq: u64,
            ) -> Result<(), StoreError> {
                self.$field.check_unfenced()?;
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
                self.$field.check_unfenced()?;
                Err(QueueRefusal::LiftUnstorable.into())
            }

            fn mark_lift_handled(
                &self,
                _run_id: &str,
                _command_id: &str,
            ) -> Result<(), StoreError> {
                self.$field.check_unfenced()?;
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

mod standalone;
pub use standalone::{PgCoordinationStore, PgProjectionStore};
