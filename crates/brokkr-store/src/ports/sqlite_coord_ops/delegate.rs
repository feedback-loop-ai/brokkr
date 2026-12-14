//! Trait-forwarding macros that delegate common [`CoordinationStore`] methods
//! onto [`super::SqliteCoordOps`].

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
        fn append_clear_fenced_checked(
            &self,
            run_id: &str,
            routes: &[(&str, &str)],
            now: time::OffsetDateTime,
            load_pending: super::PendingEvents<'_>,
            check_lock: super::CooldownLockCheck<'_>,
            append: super::ClearAppend<'_>,
        ) -> Result<brokkr_core::envelope::EventEnvelope, crate::StoreError> {
            self.$method().append_clear_fenced_checked(
                run_id,
                routes,
                now,
                load_pending,
                check_lock,
                append,
            )
        }
        fn fenced_append_handles_cooldown_lock(&self) -> bool {
            true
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
        fn queue_adopt_port(
            &self,
            entry: crate::EntryId,
            worker: &str,
            generation: crate::Generation,
            expected_lease: &str,
            reason: &str,
        ) -> Result<(), crate::StoreError> {
            self.$method()
                .queue_adopt_port(entry, worker, generation, expected_lease, reason)
        }
        fn queue_spawn_port(
            &self,
            entry: crate::EntryId,
            worker: &str,
            generation: crate::Generation,
            reason: &str,
        ) -> Result<(), crate::StoreError> {
            self.$method()
                .queue_spawn_port(entry, worker, generation, reason)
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
        fn sync_pending_cooldowns(&self, load_pending: super::PendingEvents<'_>) -> Result<u64, crate::StoreError> {
            self.$method().sync_pending_cooldowns(load_pending)
        }
        fn sync_pending_cooldowns_checked(
            &self,
            load_pending: super::PendingEvents<'_>,
            check_lock: super::CooldownLockCheck<'_>,
        ) -> Result<u64, crate::StoreError> {
            self.$method()
                .sync_pending_cooldowns_checked(load_pending, check_lock)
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
pub(in crate::ports) use delegate_sqlite_coordination_common;

macro_rules! delegate_port_ops {
    ($method:ident; $( $name:ident ( $( $arg:ident : $ty:ty ),* ) -> $ret:ty ),+ $(,)?) => {
        $(fn $name(&self, $( $arg: $ty ),*) -> Result<$ret, crate::StoreError> {
            self.$method().$name($( $arg ),*)
        })+
    };
}
pub(in crate::ports) use delegate_port_ops;
