//! Shared SQLite [`CoordinationStore`] operations used by monolithic
//! [`super::SqlitePorts`], [`super::OwnedSqlitePorts`], and split
//! [`super::SqliteCoordinationStore`] (decision 0071 ruling 5).

use super::{ClearAppend, PendingEvents};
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

mod target;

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
        if self.pending_cooldown_runs()?.is_empty() {
            return Ok(0);
        }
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

macro_rules! delegate_sqlite_coordination_common {
    ($method:ident) => {
        fn claim_next(
            &self,
            ask: &crate::ports::ClaimRequest<'_>,
            judge: crate::ports::Judge<'_>,
        ) -> Result<crate::ports::ClaimOutcome, crate::StoreError> {
            self.claim_next_checked(ask, judge, &mut |_| Ok(()))
        }
        fn claim_next_checked(
            &self,
            ask: &crate::ports::ClaimRequest<'_>,
            judge: crate::ports::Judge<'_>,
            check: crate::ports::ClaimCheck<'_>,
        ) -> Result<crate::ports::ClaimOutcome, crate::StoreError> {
            self.$method().claim_next_checked(ask, judge, check)
        }
        fn enqueue(
            &self,
            entry: &crate::NewEntry<'_>,
            now: &str,
        ) -> Result<crate::EntryId, crate::StoreError> {
            self.$method().enqueue(entry, now)
        }
        fn apply_cooldowns(
            &self,
            run_id: &str,
            envelopes: &[brokkr_core::envelope::EventEnvelope],
        ) -> Result<u64, crate::StoreError> {
            self.$method().apply_cooldowns(run_id, envelopes)
        }
        fn dispatch_hold(&self, pid: u32) -> Result<crate::Generation, crate::StoreError> {
            self.$method().dispatch_hold(pid)
        }
        fn dispatch_holder(
            &self,
        ) -> Result<Option<(crate::Generation, u32, String)>, crate::StoreError> {
            self.$method().dispatch_holder()
        }
        fn queue_entry(&self, id: crate::EntryId) -> Result<crate::QueueEntry, crate::StoreError> {
            self.$method().queue_entry(id)
        }
        crate::ports::sqlite_coord_ops::delegate_port_ops!($method;
            queue_link_port(entry: crate::EntryId, worker: &str, generation: crate::Generation, run_id: &str, reason: &str) -> (),
            queue_reconcile_link(entry: crate::EntryId, worker: &str, generation: crate::Generation, run_id: &str, reason: &str) -> (),
            queue_reclaim_port(entry: crate::EntryId, worker: &str, generation: crate::Generation, reason: &str) -> (),
            queue_reconcile_reclaim(entry: crate::EntryId, worker: &str, generation: crate::Generation, reason: &str) -> (),
            claim_lease_stands(entry: crate::EntryId, worker: &str, generation: crate::Generation) -> bool,
        );

        fn queue_fail_port(
            &self,
            entry: crate::EntryId,
            worker: &str,
            generation: crate::Generation,
            refused: Option<crate::StartRefusal>,
            bound: std::num::NonZeroU32,
            reason: &str,
        ) -> Result<crate::Disposal, crate::StoreError> {
            self.$method()
                .queue_fail_port(entry, worker, generation, refused, bound, reason)
        }
        fn try_lock_run(&self, _run_id: &str) -> Result<super::PortLockOutcome, crate::StoreError> {
            Ok(super::PortLockOutcome::LocalFilesystem)
        }
        fn try_lock_dispatch(&self) -> Result<super::PortLockOutcome, crate::StoreError> {
            Ok(super::PortLockOutcome::LocalFilesystem)
        }
        fn cooldown_rounds(
            &self,
            run_id: &str,
            event_seq: u64,
            site: &str,
        ) -> Result<Vec<crate::Cooldown>, crate::StoreError> {
            self.$method().cooldown_rounds(run_id, event_seq, site)
        }
        fn cooldown_held_rounds(
            &self,
            run_id: &str,
            event_seq: u64,
            site: &str,
        ) -> Result<std::collections::BTreeMap<u64, brokkr_core::Held>, crate::StoreError> {
            self.$method().cooldown_held_rounds(run_id, event_seq, site)
        }
        fn effect_lifts(
            &self,
            run_id: &str,
            effect_id: &str,
        ) -> Result<crate::EffectLifts, crate::StoreError> {
            self.$method().effect_lifts(run_id, effect_id)
        }
        fn lift_high_water(&self) -> Result<Option<i64>, crate::StoreError> {
            self.$method().lift_high_water()
        }
        fn append_round(
            &self,
            row: crate::CooldownRound<'_>,
            held: Option<brokkr_core::Held>,
        ) -> Result<crate::RoundAppend, crate::StoreError> {
            self.$method().append_round(row, held)
        }
        fn hold_probe(
            &self,
            hold: &crate::ProbeHold<'_>,
            grant: Option<&crate::LiftGrant>,
            now: time::OffsetDateTime,
        ) -> Result<crate::HeldProbe, crate::StoreError> {
            self.$method().hold_probe(hold, grant, now)
        }
        fn end_probe(
            &self,
            held: Option<crate::HeldProbe>,
            answered: bool,
            now: time::OffsetDateTime,
        ) -> Result<(), crate::StoreError> {
            self.$method().end_probe(held, answered, now)
        }
        fn settle_probe_holds(
            &self,
            run_id: &str,
            settled: &[String],
            now: time::OffsetDateTime,
        ) -> Result<(), crate::StoreError> {
            self.$method().settle_probe_holds(run_id, settled, now)
        }
        fn check_probe_holds(
            &self,
            run_id: &str,
            settled: &[String],
        ) -> Result<(), crate::StoreError> {
            self.$method().check_probe_holds(run_id, settled)
        }
        fn append_clear_fenced(
            &self,
            run_id: &str,
            routes: &[(&str, &str)],
            now: time::OffsetDateTime,
            load_pending: super::PendingEvents<'_>,
            append: super::ClearAppend<'_>,
        ) -> Result<brokkr_core::envelope::EventEnvelope, crate::StoreError> {
            self.$method()
                .append_clear_fenced(run_id, routes, now, load_pending, append)
        }
        fn queue_latch(
            &self,
            entry: crate::EntryId,
            finding: &str,
            seen: crate::Seen,
            by: crate::Attribution<'_>,
        ) -> Result<(), crate::StoreError> {
            self.$method().queue_latch(entry, finding, seen, by)
        }
        fn queue_repin(
            &self,
            entry: crate::EntryId,
            payload: &str,
            seen: crate::Seen,
            by: crate::Attribution<'_>,
        ) -> Result<(), crate::StoreError> {
            self.$method().queue_repin(entry, payload, seen, by)
        }
        fn queue_entry_claim_generation(
            &self,
            entry: crate::EntryId,
        ) -> Result<Option<crate::Generation>, crate::StoreError> {
            self.$method().queue_entry_claim_generation(entry)
        }
        fn queue_entry_claim_lease(
            &self,
            entry: crate::EntryId,
        ) -> Result<Option<(String, crate::Generation)>, crate::StoreError> {
            self.$method().queue_entry_claim_lease(entry)
        }
        fn queue_adopt_port_pinned(&self, entry: crate::EntryId, worker: &str, generation: crate::Generation, expected_lease: &str, reason: &str, pin: Option<&super::EntryPin>) -> Result<(), crate::StoreError> {
            self.$method().queue_adopt_port(entry, worker, generation, expected_lease, reason, pin)
        }
        fn queue_spawn_port_pinned(&self, entry: crate::EntryId, worker: &str, generation: crate::Generation, reason: &str, pin: Option<&super::EntryPin>) -> Result<(), crate::StoreError> {
            self.$method().queue_spawn_port(entry, worker, generation, reason, pin)
        }
        fn queue_entry_spawned(&self, entry: crate::EntryId) -> Result<bool, crate::StoreError> {
            self.$method().queue_entry_spawned(entry)
        }
        fn apply_cooldowns_counted(
            &self,
            run_id: &str,
            envelopes: &[brokkr_core::envelope::EventEnvelope],
        ) -> Result<super::CooldownApply, crate::StoreError> {
            self.$method().apply_cooldowns_counted(run_id, envelopes)
        }
        fn mark_cooldown_pending(
            &self,
            run_id: &str,
            target_seq: u64,
        ) -> Result<(), crate::StoreError> {
            self.$method().mark_cooldown_pending(run_id, target_seq)
        }
        fn mark_cooldown_pending_writer(
            &self,
            run_id: &str,
            target_seq: u64,
            writer_id: &str,
        ) -> Result<(), crate::StoreError> {
            self.$method()
                .mark_cooldown_pending_writer(run_id, target_seq, writer_id)
        }
        fn clear_cooldown_pending_writer(
            &self,
            run_id: &str,
            writer_id: &str,
        ) -> Result<(), crate::StoreError> {
            self.$method()
                .clear_cooldown_pending_writer(run_id, writer_id)
        }
        fn lock_cooldown_append(&self) -> Result<Option<super::PortLock>, crate::StoreError> {
            self.$method().lock_cooldown_append()
        }
        fn sync_pending_cooldowns_for(&self, runs: Option<&[String]>, load_pending: super::PendingEvents<'_>) -> Result<u64, crate::StoreError> {
            self.$method().sync_pending_cooldowns(runs, load_pending)
        }
        fn clear_cooldown_pending(
            &self,
            run_id: &str,
            through_seq: u64,
        ) -> Result<(), crate::StoreError> {
            self.$method().clear_cooldown_pending(run_id, through_seq)
        }
        fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, crate::StoreError> {
            self.$method().pending_cooldown_runs()
        }
        fn grant_lifts(
            &self,
            grants: &[crate::NewLiftGrant<'_>],
            now: time::OffsetDateTime,
        ) -> Result<Vec<crate::LiftId>, crate::StoreError> {
            self.$method().grant_lifts(grants, now)
        }
        fn mark_lift_handled(
            &self,
            run_id: &str,
            command_id: &str,
        ) -> Result<(), crate::StoreError> {
            self.$method().mark_lift_handled(run_id, command_id)
        }
        fn is_lift_handled(
            &self,
            run_id: &str,
            command_id: &str,
        ) -> Result<bool, crate::StoreError> {
            self.$method().is_lift_handled(run_id, command_id)
        }
    };
}
pub(super) use delegate_sqlite_coordination_common;

macro_rules! delegate_port_ops {
    ($method:ident; $( $name:ident ( $( $arg:ident : $ty:ty ),* ) -> $ret:ty ),+ $(,)?) => {
        $(fn $name(&self, $( $arg: $ty ),*) -> Result<$ret, crate::StoreError> {
            self.$method().$name($( $arg ),*)
        })+
    };
}
pub(super) use delegate_port_ops;
