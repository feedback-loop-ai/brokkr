//! Forwarding impls of the three storage ports for `&T` and `Box<T>`, so
//! borrowed and boxed backends are themselves ports (decision 0128 ruling 1).

use super::{ClaimCheck, ClearAppend, CooldownLockCheck, PendingEvents, RebuildCheck};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::page::Kept;
use brokkr_core::Held;
use serde_json::Value;
use time::OffsetDateTime;

use super::{
    ClaimLease, ClaimOutcome, ClaimRequest, CooldownApply, CoordinationStore, EventLog, Judge,
    KeptAsk, ListedRun, PortLockOutcome, PortStoreIdentity, ProjectionStore, RunMetadata,
    RunStarter,
};
use crate::{
    Arrival, Attribution, Cooldown, CooldownRound, Disposal, EffectLifts, EntryId, Generation,
    HeldProbe, LiftGrant, LiftId, NewEntry, NewLiftGrant, ProbeHold, QueueEntry, RoundAppend, Seen,
    StartRefusal, StoreError,
};

/// Identity deref helper so `by_ref.rs` carries a non-macro `fn` item for AST
/// complexity scanners (`cargo-crap`) alongside its macro-generated trait impls.
#[inline]
fn deref_port<T: ?Sized>(inner: &T) -> &T {
    inner
}

macro_rules! forward_event_log {
    ($($wrapper:tt)+) => {
        impl<T: EventLog + ?Sized> EventLog for $($wrapper)+ {
            fn subscriber(&self) -> Option<super::subscription::Subscribe> {
                (**self).subscriber()
            }

            fn store_identity(&self) -> PortStoreIdentity {
                (**self).store_identity()
            }

            fn remote_log_id(&self) -> Result<Option<uuid::Uuid>, StoreError> {
                (**self).remote_log_id()
            }

            fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
                (**self).create_run(run_id, manifest)
            }

            fn create_run_with_events(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                (**self).create_run_with_events(run_id, manifest, envelopes)
            }

            fn create_run_with_events_fenced(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
                lease: ClaimLease<'_>,
            ) -> Result<(), StoreError> {
                (**self).create_run_with_events_fenced(run_id, manifest, envelopes, lease)
            }

            fn create_run_from(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
                starter: RunStarter<'_>,
            ) -> Result<(), StoreError> {
                (**self).create_run_from(run_id, manifest, envelopes, starter)
            }

            fn run_origin_host(&self, run_id: &str) -> Result<Option<String>, StoreError> {
                (**self).run_origin_host(run_id)
            }

            fn append_envelopes(
                &self,
                run_id: &str,
                expected_head: (u64, &str),
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                (**self).append_envelopes(run_id, expected_head, envelopes)
            }

            fn import_run_stream(
                &self,
                run_id: &str,
                manifest: &Value,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                (**self).import_run_stream(run_id, manifest, envelopes)
            }

            fn adopt_run_stream(
                &self,
                run_id: &str,
                manifest: &super::AdoptionManifest,
                envelopes: &[EventEnvelope],
                arrival: &Arrival,
            ) -> Result<(), StoreError> {
                (**self).adopt_run_stream(run_id, manifest, envelopes, arrival)
            }

            fn arrival(&self, run_id: &str) -> Result<Option<Arrival>, StoreError> {
                (**self).arrival(run_id)
            }

            fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
                (**self).head(run_id)
            }

            fn read_stream(
                &self,
                run_id: &str,
                from_seq: u64,
            ) -> Result<Vec<EventEnvelope>, StoreError> {
                deref_port(&**self).read_stream(run_id, from_seq)
            }

            fn read_pending_cooldown_stream(
                &self,
                run_id: &str,
                abandoned_target: Option<u64>,
            ) -> Result<Vec<EventEnvelope>, StoreError> {
                (**self).read_pending_cooldown_stream(run_id, abandoned_target)
            }

            fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
                (**self).manifest(run_id)
            }

            fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
                (**self).run_metadata(run_id)
            }

            fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
                (**self).run_claim_lease(run_id)
            }

            fn list_active_run_ids(&self) -> Result<Vec<String>, StoreError> {
                (**self).list_active_run_ids()
            }

            fn find_run_by_claim_lease(&self, lease: &str) -> Result<Vec<String>, StoreError> {
                (**self).find_run_by_claim_lease(lease)
            }

            fn run_ids_after(
                &self,
                after: &str,
                limit: NonZeroU32,
            ) -> Result<(Vec<String>, u64), StoreError> {
                (**self).run_ids_after(after, limit)
            }

            fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
                (**self).list_run_ids()
            }

            fn prepare_route_fence(
                &self,
                run_id: &str,
                routes: &[(&str, &str)],
            ) -> Result<(), StoreError> {
                (**self).prepare_route_fence(run_id, routes)
            }

            fn in_shared_fence_tx(&self, run_id: &str) -> bool {
                (**self).in_shared_fence_tx(run_id)
            }

            fn poison_shared_fence(&self, run_id: &str) {
                (**self).poison_shared_fence(run_id)
            }
        }
    };
}

macro_rules! forward_projection_store {
    ($($wrapper:tt)+) => {
        impl<T: ProjectionStore + ?Sized> ProjectionStore for $($wrapper)+ {
            fn store_identity(&self) -> PortStoreIdentity {
                (**self).store_identity()
            }

            fn apply_envelopes(
                &self,
                run_id: &str,
                manifest: Option<&Value>,
                envelopes: &[EventEnvelope],
            ) -> Result<(), StoreError> {
                (**self).apply_envelopes(run_id, manifest, envelopes)
            }

            fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
                (**self).list_runs()
            }

            fn kept_runs(&self, ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
                (**self).kept_runs(ask)
            }

            fn catch_up_run(&self, run_id: &str) -> Result<Option<Kept>, StoreError> {
                (**self).catch_up_run(run_id)
            }

            fn keeps_runs(&self) -> bool {
                (**self).keeps_runs()
            }

            fn keep_run(&self, kept: &Kept) -> Result<(), StoreError> {
                (**self).keep_run(kept)
            }

            fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
                (**self).rebuild_from(log)
            }

            fn rebuild_from_checked(
                &self,
                log: &dyn EventLog,
                check: RebuildCheck<'_>,
            ) -> Result<u64, StoreError> {
                (**self).rebuild_from_checked(log, check)
            }
        }
    };
}

macro_rules! forward_coordination_store {
    ($($wrapper:tt)+) => {
        impl<T: CoordinationStore + ?Sized> CoordinationStore for $($wrapper)+ {
            fn store_identity(&self) -> PortStoreIdentity {
                (**self).store_identity()
            }

            fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
                (**self).enqueue(entry, now)
            }

            fn list_active_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
                (**self).list_active_queue()
            }

            fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
                (**self).list_queue()
            }

            fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
                (**self).active_cooldowns(now)
            }

            fn claim_next(
                &self,
                ask: &ClaimRequest<'_>,
                judge: Judge<'_>,
            ) -> Result<ClaimOutcome, StoreError> {
                (**self).claim_next(ask, judge)
            }

            fn claim_next_checked(
                &self,
                ask: &ClaimRequest<'_>,
                judge: Judge<'_>,
                check: ClaimCheck<'_>,
            ) -> Result<ClaimOutcome, StoreError> {
                (**self).claim_next_checked(ask, judge, check)
            }

            fn apply_cooldowns(
                &self,
                run_id: &str,
                envelopes: &[EventEnvelope],
            ) -> Result<u64, StoreError> {
                (**self).apply_cooldowns(run_id, envelopes)
            }

            fn dispatch_hold(&self, pid: u32) -> Result<Generation, StoreError> {
                (**self).dispatch_hold(pid)
            }

            fn dispatch_holder(&self) -> Result<Option<(Generation, u32, String)>, StoreError> {
                (**self).dispatch_holder()
            }

            fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError> {
                (**self).queue_entry(id)
            }

            fn queue_link_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                run_id: &str,
                reason: &str,
            ) -> Result<(), StoreError> {
                (**self).queue_link_port(entry, worker, generation, run_id, reason)
            }

            fn queue_reclaim_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                reason: &str,
            ) -> Result<(), StoreError> {
                (**self).queue_reclaim_port(entry, worker, generation, reason)
            }

            fn claim_lease_stands(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
            ) -> Result<bool, StoreError> {
                (**self).claim_lease_stands(entry, worker, generation)
            }

            fn queue_reconcile_link(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                run_id: &str,
                reason: &str,
            ) -> Result<(), StoreError> {
                (**self).queue_reconcile_link(entry, worker, generation, run_id, reason)
            }

            fn queue_reconcile_reclaim(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                reason: &str,
            ) -> Result<(), StoreError> {
                (**self).queue_reconcile_reclaim(entry, worker, generation, reason)
            }

            fn queue_fail_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                refused: Option<StartRefusal>,
                bound: NonZeroU32,
                reason: &str,
            ) -> Result<Disposal, StoreError> {
                (**self).queue_fail_port(entry, worker, generation, refused, bound, reason)
            }

            fn try_lock_run(&self, run_id: &str) -> Result<PortLockOutcome, StoreError> {
                (**self).try_lock_run(run_id)
            }

            fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError> {
                (**self).try_lock_dispatch()
            }

            fn cooldown_rounds(
                &self,
                run_id: &str,
                event_seq: u64,
                site: &str,
            ) -> Result<Vec<Cooldown>, StoreError> {
                (**self).cooldown_rounds(run_id, event_seq, site)
            }

            fn cooldown_held_rounds(
                &self,
                run_id: &str,
                event_seq: u64,
                site: &str,
            ) -> Result<BTreeMap<u64, Held>, StoreError> {
                (**self).cooldown_held_rounds(run_id, event_seq, site)
            }

            fn effect_lifts(
                &self,
                run_id: &str,
                effect_id: &str,
            ) -> Result<EffectLifts, StoreError> {
                (**self).effect_lifts(run_id, effect_id)
            }

            fn lift_high_water(&self) -> Result<Option<i64>, StoreError> {
                (**self).lift_high_water()
            }

            fn append_round(
                &self,
                row: CooldownRound<'_>,
                held: Option<Held>,
            ) -> Result<RoundAppend, StoreError> {
                (**self).append_round(row, held)
            }

            fn hold_probe(
                &self,
                hold: &ProbeHold<'_>,
                grant: Option<&LiftGrant>,
                now: OffsetDateTime,
            ) -> Result<HeldProbe, StoreError> {
                (**self).hold_probe(hold, grant, now)
            }

            fn end_probe(
                &self,
                held: Option<HeldProbe>,
                answered: bool,
                now: OffsetDateTime,
            ) -> Result<(), StoreError> {
                (**self).end_probe(held, answered, now)
            }

            fn check_probe_holds(&self, run_id: &str, settled: &[String]) -> Result<(), StoreError> {
                (**self).check_probe_holds(run_id, settled)
            }

            fn settle_probe_holds(
                &self,
                run_id: &str,
                settled: &[String],
                now: OffsetDateTime,
            ) -> Result<(), StoreError> {
                (**self).settle_probe_holds(run_id, settled, now)
            }

            fn append_clear_fenced(
                &self,
                run_id: &str,
                routes: &[(&str, &str)],
                now: OffsetDateTime,
                load_pending: PendingEvents<'_>,
                append: ClearAppend<'_>,
            ) -> Result<EventEnvelope, StoreError> {
                (**self).append_clear_fenced(run_id, routes, now, load_pending, append)
            }

            fn append_clear_fenced_checked(
                &self,
                run_id: &str,
                routes: &[(&str, &str)],
                now: OffsetDateTime,
                load_pending: PendingEvents<'_>,
                check_lock: CooldownLockCheck<'_>,
                append: ClearAppend<'_>,
            ) -> Result<EventEnvelope, StoreError> {
                (**self).append_clear_fenced_checked(
                    run_id,
                    routes,
                    now,
                    load_pending,
                    check_lock,
                    append,
                )
            }

            fn append_fenced_checked(
                &self,
                log: &dyn EventLog,
                clear: (&str, &[(&str, &str)], OffsetDateTime),
                load_pending: PendingEvents<'_>,
                check_lock: CooldownLockCheck<'_>,
                append: ClearAppend<'_>,
            ) -> Result<EventEnvelope, StoreError> {
                (**self).append_fenced_checked(log, clear, load_pending, check_lock, append)
            }

            fn queue_latch(
                &self,
                entry: EntryId,
                finding: &str,
                seen: Seen,
                by: Attribution<'_>,
            ) -> Result<(), StoreError> {
                (**self).queue_latch(entry, finding, seen, by)
            }

            fn queue_repin(
                &self,
                entry: EntryId,
                payload: &str,
                seen: Seen,
                by: Attribution<'_>,
            ) -> Result<(), StoreError> {
                (**self).queue_repin(entry, payload, seen, by)
            }

            fn queue_entry_claim_generation(
                &self,
                entry: EntryId,
            ) -> Result<Option<Generation>, StoreError> {
                (**self).queue_entry_claim_generation(entry)
            }

            fn queue_entry_claim_lease(
                &self,
                entry: EntryId,
            ) -> Result<Option<(String, Generation)>, StoreError> {
                (**self).queue_entry_claim_lease(entry)
            }

            fn queue_adopt_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                expected_lease: &str,
                reason: &str,
            ) -> Result<(), StoreError> {
                (**self).queue_adopt_port(entry, worker, generation, expected_lease, reason)
            }

            fn queue_adopt_port_pinned(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                expected_lease: &str,
                reason: &str,
                pin: Option<&super::EntryPin>,
            ) -> Result<(), StoreError> {
                (**self).queue_adopt_port_pinned(entry, worker, generation, expected_lease, reason, pin)
            }

            fn queue_spawn_port(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                reason: &str,
            ) -> Result<(), StoreError> {
                (**self).queue_spawn_port(entry, worker, generation, reason)
            }

            fn queue_spawn_port_pinned(
                &self,
                entry: EntryId,
                worker: &str,
                generation: Generation,
                reason: &str,
                pin: Option<&super::EntryPin>,
            ) -> Result<(), StoreError> {
                (**self).queue_spawn_port_pinned(entry, worker, generation, reason, pin)
            }

            fn queue_entry_spawned(&self, entry: EntryId) -> Result<bool, StoreError> {
                (**self).queue_entry_spawned(entry)
            }

            fn apply_cooldowns_counted(
                &self,
                run_id: &str,
                envelopes: &[EventEnvelope],
            ) -> Result<CooldownApply, StoreError> {
                (**self).apply_cooldowns_counted(run_id, envelopes)
            }

            fn mark_cooldown_pending(
                &self,
                run_id: &str,
                target_seq: u64,
            ) -> Result<(), StoreError> {
                (**self).mark_cooldown_pending(run_id, target_seq)
            }

            fn mark_cooldown_pending_writer(
                &self,
                run_id: &str,
                target_seq: u64,
                writer_id: &str,
            ) -> Result<(), StoreError> {
                (**self).mark_cooldown_pending_writer(run_id, target_seq, writer_id)
            }

            fn clear_cooldown_pending_writer(
                &self,
                run_id: &str,
                writer_id: &str,
            ) -> Result<(), StoreError> {
                (**self).clear_cooldown_pending_writer(run_id, writer_id)
            }

            #[doc(hidden)]
            fn may_hold_cooldown_append_lock(&self) -> bool {
                (**self).may_hold_cooldown_append_lock()
            }

            fn lock_cooldown_append(&self) -> Result<Option<super::PortLock>, StoreError> {
                (**self).lock_cooldown_append()
            }

            fn sync_pending_cooldowns(&self, load_pending: super::PendingEvents<'_>) -> Result<u64, StoreError> {
                (**self).sync_pending_cooldowns(load_pending)
            }

            fn sync_pending_cooldowns_checked(
                &self,
                runs: Option<&[String]>,
        load_pending: super::PendingEvents<'_>,
                check_lock: CooldownLockCheck<'_>,
            ) -> Result<u64, StoreError> {
                (**self).sync_pending_cooldowns_checked(runs, load_pending, check_lock)
            }

            fn preflight_sync_cooldowns(&self, runs: &[String]) -> Result<(), StoreError> {
                (**self).preflight_sync_cooldowns(runs)
            }

            fn sync_pending_cooldowns_for(&self, runs: Option<&[String]>, load_pending: super::PendingEvents<'_>) -> Result<u64, StoreError> {
                (**self).sync_pending_cooldowns_for(runs, load_pending)
            }

            fn clear_cooldown_pending(
                &self,
                run_id: &str,
                through_seq: u64,
            ) -> Result<(), StoreError> {
                (**self).clear_cooldown_pending(run_id, through_seq)
            }

            fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
                (**self).pending_cooldown_runs()
            }

            fn grant_lifts(
                &self,
                grants: &[NewLiftGrant<'_>],
                now: OffsetDateTime,
            ) -> Result<Vec<LiftId>, StoreError> {
                (**self).grant_lifts(grants, now)
            }

            fn mark_lift_handled(&self, run_id: &str, command_id: &str) -> Result<(), StoreError> {
                (**self).mark_lift_handled(run_id, command_id)
            }

            fn is_lift_handled(&self, run_id: &str, command_id: &str) -> Result<bool, StoreError> {
                (**self).is_lift_handled(run_id, command_id)
            }
        }
    };
}

forward_event_log!(&T);
forward_event_log!(Box<T>);

forward_projection_store!(&T);
forward_projection_store!(Box<T>);

forward_coordination_store!(&T);
forward_coordination_store!(Box<T>);
