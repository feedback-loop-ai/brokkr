//! Shared SQLite [`CoordinationStore`] operations used by monolithic
//! [`super::SqlitePorts`], [`super::OwnedSqlitePorts`], and split
//! [`super::SqliteCoordinationStore`] (decision 0071 ruling 5).

use super::{ClearAppend, CooldownLockCheck, PendingEvents};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Duration;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::Held;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use time::OffsetDateTime;

use crate::{
    origin, patiently, queue, Attribution, Cooldown, CooldownRound, Disposal, EffectLifts, EntryId,
    Generation, HeldProbe, LiftGrant, LiftId, NewEntry, NewLiftGrant, ProbeHold, QueueEntry,
    RoundAppend, Seen, StartRefusal, StoreError,
};

use super::pending_cooldown::{
    clear_pending_through, clear_pending_writer, lock_cooldown_append_file, mark_pending_default,
    mark_pending_writer, read_pending_cooldowns, sync_pending_in_tx, try_lock_cooldown_append_file,
};
use super::{
    extract_cooldowns, parse_clock, validate_cooldown_envelopes, ClaimCheck, ClaimOutcome,
    ClaimRequest, CooldownApply, CooldownBatch, Judge, PortLock, PortLockOutcome,
};

mod delegate;
mod target;

pub(super) use delegate::{delegate_port_ops, delegate_sqlite_coordination_common};
pub(super) use target::SqliteCoordTarget;

pub(super) struct SqliteCoordOps<'a> {
    pub(super) target: SqliteCoordTarget<'a>,
    pub(super) patience: Duration,
    pub(super) path: &'a Path,
}

impl<'a> SqliteCoordOps<'a> {
    fn conn(&self) -> &'a Connection {
        self.target.conn()
    }
}

pub(super) fn apply_derived_counted(
    tx: &Connection,
    run_id: &str,
    derived: &[CooldownBatch<'_>],
) -> Result<CooldownApply, StoreError> {
    let mut total = CooldownApply::default();
    for (seq, recorded_at, rows) in derived {
        let one = queue::insert_cooldowns_idempotent_counted(tx, run_id, *seq, recorded_at, rows)?;
        total.inserted += one.inserted;
        total.active_held += one.active_held;
        total.newly_inserted_held += one.newly_inserted_held;
    }
    Ok(total)
}

pub(super) fn apply_derived(
    tx: &Connection,
    run_id: &str,
    derived: &[CooldownBatch<'_>],
) -> Result<u64, StoreError> {
    apply_derived_counted(tx, run_id, derived).map(|a| a.inserted)
}

impl SqliteCoordOps<'_> {
    pub(super) fn claim_next_checked(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
        check: ClaimCheck<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        patiently("queue_claim", self.patience, self.path, || {
            self.target.claim_next(ask, &mut *judge, &mut *check)
        })
    }

    pub(super) fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
        let _ = parse_clock(now)?;
        let by = Attribution {
            operator: "port",
            reason: "enqueue",
        };
        patiently("queue_add", self.patience, self.path, || {
            queue::add_at(self.conn(), *entry, by, now)
        })
    }

    pub(super) fn apply_cooldowns(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<u64, StoreError> {
        self.apply_cooldowns_counted(run_id, envelopes)
            .map(|applied| applied.inserted)
    }

    pub(super) fn dispatch_hold(&self, pid: u32) -> Result<Generation, StoreError> {
        let host = origin::local_host();
        patiently("dispatch_hold", self.patience, self.path, || {
            queue::hold_conn(self.conn(), host.as_deref(), pid)
        })
    }

    pub(super) fn dispatch_holder(&self) -> Result<Option<(Generation, u32, String)>, StoreError> {
        patiently("dispatch_holder", self.patience, self.path, || {
            queue::holder_now(self.conn())
        })
    }

    pub(super) fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError> {
        patiently("queue_entry", self.patience, self.path, || {
            queue::entry_in_conn(self.conn(), id)
        })
    }

    pub(super) fn queue_link_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        run_id: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        patiently("queue_link", self.patience, self.path, || {
            queue::link_port_claim_mode(
                self.conn(),
                entry,
                worker,
                generation,
                run_id,
                reason,
                false,
            )
        })
    }

    pub(super) fn queue_reclaim_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
    ) -> Result<(), StoreError> {
        patiently("queue_reclaim", self.patience, self.path, || {
            queue::reclaim_port_claim(self.conn(), entry, worker, generation, reason)
        })
    }

    pub(super) fn claim_lease_stands(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
    ) -> Result<bool, StoreError> {
        patiently("claim_lease_stands", self.patience, self.path, || {
            queue::claim_lease_stands_conn(self.conn(), entry, worker, generation)
        })
    }

    pub(super) fn queue_reconcile_link(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        run_id: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        patiently("queue_reconcile_link", self.patience, self.path, || {
            queue::link_port_claim_mode(
                self.conn(),
                entry,
                worker,
                generation,
                run_id,
                reason,
                true,
            )
        })
    }

    pub(super) fn queue_reconcile_reclaim(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
    ) -> Result<(), StoreError> {
        patiently("queue_reconcile_reclaim", self.patience, self.path, || {
            queue::reconcile_reclaim_port_claim(self.conn(), entry, worker, generation, reason)
        })
    }

    pub(super) fn queue_fail_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        refused: Option<StartRefusal>,
        bound: NonZeroU32,
        reason: &str,
    ) -> Result<Disposal, StoreError> {
        patiently("queue_fail", self.patience, self.path, || {
            queue::fail_port_claim(
                self.conn(),
                entry,
                worker,
                generation,
                refused,
                bound,
                reason,
            )
        })
    }

    pub(super) fn cooldown_rounds(
        &self,
        run_id: &str,
        event_seq: u64,
        site: &str,
    ) -> Result<Vec<Cooldown>, StoreError> {
        patiently("cooldown_rounds", self.patience, self.path, || {
            queue::cooldown_rounds_conn(self.conn(), run_id, event_seq, site)
        })
    }

    pub(super) fn cooldown_held_rounds(
        &self,
        run_id: &str,
        event_seq: u64,
        site: &str,
    ) -> Result<BTreeMap<u64, Held>, StoreError> {
        patiently("cooldown_held_rounds", self.patience, self.path, || {
            queue::cooldown_held_rounds_conn(self.conn(), run_id, event_seq, site)
        })
    }

    pub(super) fn effect_lifts(
        &self,
        run_id: &str,
        effect_id: &str,
    ) -> Result<EffectLifts, StoreError> {
        patiently("effect_lifts", self.patience, self.path, || {
            match self.target {
                SqliteCoordTarget::Journal(conn) => {
                    queue::effect_lifts_journal(conn, run_id, effect_id)
                }
                SqliteCoordTarget::Coordination(store) => {
                    queue::effect_lifts_coordination(store, run_id, effect_id)
                }
            }
        })
    }

    pub(super) fn lift_high_water(&self) -> Result<Option<i64>, StoreError> {
        patiently("lift_high_water", self.patience, self.path, || {
            queue::lift_high_water_conn(self.conn()).map(Some)
        })
    }

    pub(super) fn append_round(
        &self,
        row: CooldownRound<'_>,
        held: Option<Held>,
    ) -> Result<RoundAppend, StoreError> {
        patiently("append_cooldown_round", self.patience, self.path, || {
            queue::append_round_coordination_conn(self.conn(), &row, held)
        })
    }

    pub(super) fn hold_probe(
        &self,
        hold: &ProbeHold<'_>,
        grant: Option<&LiftGrant>,
        now: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        patiently("hold_probe", self.patience, self.path, || {
            match self.target {
                SqliteCoordTarget::Journal(conn) => {
                    queue::hold_probe_journal(conn, hold, grant, now)
                }
                SqliteCoordTarget::Coordination(store) => {
                    queue::hold_probe_coordination(store, hold, grant, now)
                }
            }
        })
    }

    pub(super) fn end_probe(
        &self,
        held: Option<HeldProbe>,
        answered: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        patiently("end_probe", self.patience, self.path, || {
            match self.target {
                SqliteCoordTarget::Journal(conn) => {
                    queue::end_probe_journal(conn, held, answered, now)
                }
                SqliteCoordTarget::Coordination(store) => {
                    queue::end_probe_coordination(store, held, answered, now)
                }
            }
        })
    }

    pub(super) fn settle_probe_holds(
        &self,
        run_id: &str,
        settled: &[String],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        patiently("settle_probe_holds", self.patience, self.path, || {
            queue::settle_probe_holds_conn(self.conn(), run_id, settled, now)
        })
    }

    pub(super) fn check_probe_holds(
        &self,
        run_id: &str,
        settled: &[String],
    ) -> Result<(), StoreError> {
        patiently("check_probe_holds", self.patience, self.path, || {
            queue::check_probe_holds_conn(self.conn(), run_id, settled)
        })
    }

    pub(super) fn append_clear_fenced(
        &self,
        run_id: &str,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
        load_pending: PendingEvents<'_>,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        self.append_clear_fenced_checked(
            run_id,
            routes,
            now,
            load_pending,
            CooldownLockCheck::Available,
            append,
        )
    }

    pub(super) fn append_clear_fenced_checked(
        &self,
        run_id: &str,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
        load_pending: PendingEvents<'_>,
        mut check_lock: CooldownLockCheck<'_>,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        check_lock.check()?;
        let append_guard = try_lock_cooldown_append_file(self.path)?;
        let writers_active = matches!(append_guard, PortLockOutcome::Contended);
        let result = patiently("append_clear_fenced", self.patience, self.path, || {
            let is_journal = matches!(self.target, SqliteCoordTarget::Journal(_));
            let mut sync_pending =
                |tx: &Transaction<'_>| sync_pending_in_tx(tx, load_pending, writers_active, None);
            queue::append_clear_fenced_conn(
                self.conn(),
                is_journal,
                (run_id, routes, now),
                &mut sync_pending,
                append,
            )
        });
        drop(append_guard);
        result
    }

    pub(super) fn queue_latch(
        &self,
        entry: EntryId,
        finding: &str,
        seen: Seen,
        by: Attribution<'_>,
    ) -> Result<(), StoreError> {
        patiently("queue_latch", self.patience, self.path, || {
            queue::latch_conn(self.conn(), entry, finding, seen, by)
        })
    }

    pub(super) fn queue_repin(
        &self,
        entry: EntryId,
        payload: &str,
        seen: Seen,
        by: Attribution<'_>,
    ) -> Result<(), StoreError> {
        patiently("queue_repin", self.patience, self.path, || {
            queue::repin_conn(self.conn(), entry, payload, seen, by)
        })
    }

    pub(super) fn queue_entry_claim_generation(
        &self,
        entry: EntryId,
    ) -> Result<Option<Generation>, StoreError> {
        patiently(
            "queue_entry_claim_generation",
            self.patience,
            self.path,
            || queue::entry_claim_generation_conn(self.conn(), entry),
        )
    }

    pub(super) fn queue_entry_claim_lease(
        &self,
        entry: EntryId,
    ) -> Result<Option<(String, Generation)>, StoreError> {
        patiently("queue_entry_claim_lease", self.patience, self.path, || {
            queue::entry_claim_lease_conn(self.conn(), entry)
        })
    }

    pub(super) fn queue_adopt_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        expected_lease: &str,
        reason: &str,
        pin: Option<&super::EntryPin>,
    ) -> Result<(), StoreError> {
        patiently("queue_adopt_port", self.patience, self.path, || {
            queue::advance_linked_port_claim(
                self.conn(),
                entry,
                worker,
                generation,
                reason,
                queue::LinkedStep::Adopt(expected_lease),
                pin,
            )
        })
    }

    pub(super) fn queue_spawn_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
        pin: Option<&super::EntryPin>,
    ) -> Result<(), StoreError> {
        patiently("queue_spawn_port", self.patience, self.path, || {
            queue::advance_linked_port_claim(
                self.conn(),
                entry,
                worker,
                generation,
                reason,
                queue::LinkedStep::Spawn,
                pin,
            )
        })
    }

    pub(super) fn queue_entry_spawned(&self, entry: EntryId) -> Result<bool, StoreError> {
        patiently("queue_entry_spawned", self.patience, self.path, || {
            queue::entry_spawned_conn(self.conn(), entry)
        })
    }

    pub(super) fn apply_cooldowns_counted(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<CooldownApply, StoreError> {
        crate::import::recordable(run_id)?;
        validate_cooldown_envelopes(run_id, envelopes)?;
        let derived = extract_cooldowns(envelopes)?;
        patiently("apply_cooldowns", self.patience, self.path, || {
            let tx = Transaction::new_unchecked(self.conn(), TransactionBehavior::Immediate)?;
            let applied = apply_derived_counted(&tx, run_id, &derived)?;
            tx.commit()?;
            Ok(applied)
        })
    }

    pub(super) fn mark_cooldown_pending(
        &self,
        run_id: &str,
        target_seq: u64,
    ) -> Result<(), StoreError> {
        patiently("mark_cooldown_pending", self.patience, self.path, || {
            mark_pending_default(self.conn(), run_id, target_seq)
        })
    }

    pub(super) fn mark_cooldown_pending_writer(
        &self,
        run_id: &str,
        target_seq: u64,
        writer_id: &str,
    ) -> Result<(), StoreError> {
        patiently(
            "mark_cooldown_pending_writer",
            self.patience,
            self.path,
            || mark_pending_writer(self.conn(), run_id, target_seq, writer_id),
        )
    }

    pub(super) fn clear_cooldown_pending_writer(
        &self,
        run_id: &str,
        writer_id: &str,
    ) -> Result<(), StoreError> {
        patiently(
            "clear_cooldown_pending_writer",
            self.patience,
            self.path,
            || clear_pending_writer(self.conn(), run_id, writer_id),
        )
    }

    pub(super) fn lock_cooldown_append(&self) -> Result<Option<PortLock>, StoreError> {
        lock_cooldown_append_file(self.path)
    }

    pub(super) fn sync_pending_cooldowns(
        &self,
        runs: Option<&[String]>,
        load_pending: PendingEvents<'_>,
    ) -> Result<u64, StoreError> {
        self.sync_pending_cooldowns_checked(runs, load_pending, CooldownLockCheck::Available)
    }

    pub(super) fn sync_pending_cooldowns_checked(
        &self,
        runs: Option<&[String]>,
        load_pending: PendingEvents<'_>,
        check_lock: CooldownLockCheck<'_>,
    ) -> Result<u64, StoreError> {
        self.sync_pending_cooldowns_checked_with(runs, load_pending, check_lock, || {})
    }

    pub(super) fn sync_pending_cooldowns_checked_with(
        &self,
        runs: Option<&[String]>,
        load_pending: PendingEvents<'_>,
        mut check_lock: CooldownLockCheck<'_>,
        before_tx: impl FnOnce(),
    ) -> Result<u64, StoreError> {
        if self.pending_cooldown_runs()?.is_empty() {
            return Ok(0);
        }
        before_tx();
        check_lock.check()?;
        let append_guard = try_lock_cooldown_append_file(self.path)?;
        let writers_active = matches!(append_guard, PortLockOutcome::Contended);
        patiently("sync_pending_cooldowns", self.patience, self.path, || {
            let tx =
                Transaction::new_unchecked(self.conn(), rusqlite::TransactionBehavior::Immediate)?;
            let synced = sync_pending_in_tx(&tx, load_pending, writers_active, runs)?;
            tx.commit()?;
            Ok(synced.inserted)
        })
    }

    pub(super) fn clear_cooldown_pending(
        &self,
        run_id: &str,
        through_seq: u64,
    ) -> Result<(), StoreError> {
        patiently("clear_cooldown_pending", self.patience, self.path, || {
            clear_pending_through(self.conn(), run_id, through_seq)
        })
    }

    pub(super) fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
        patiently("pending_cooldown_runs", self.patience, self.path, || {
            read_pending_cooldowns(self.conn())
        })
    }

    pub(super) fn grant_lifts(
        &self,
        grants: &[NewLiftGrant<'_>],
        now: OffsetDateTime,
    ) -> Result<Vec<LiftId>, StoreError> {
        patiently("grant_lifts", self.patience, self.path, || {
            queue::grant_lifts_conn(self.conn(), grants, now)
        })
    }

    pub(super) fn mark_lift_handled(
        &self,
        run_id: &str,
        command_id: &str,
    ) -> Result<(), StoreError> {
        patiently("mark_lift_handled", self.patience, self.path, || {
            queue::mark_lift_handled_conn(self.conn(), run_id, command_id)
        })
    }

    pub(super) fn is_lift_handled(
        &self,
        run_id: &str,
        command_id: &str,
    ) -> Result<bool, StoreError> {
        patiently("is_lift_handled", self.patience, self.path, || {
            queue::is_lift_handled_conn(self.conn(), run_id, command_id)
        })
    }
}
