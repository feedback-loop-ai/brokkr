//! Concrete forwarding of [`crate::ports::CoordinationStore`] methods onto
//! [`super::SqliteCoordOps`], shared by the three SQLite stores.

pub(in crate::ports) fn claim_next(
    ops: super::SqliteCoordOps<'_>,
    ask: &crate::ports::ClaimRequest<'_>,
    judge: crate::ports::Judge<'_>,
) -> Result<crate::ports::ClaimOutcome, crate::StoreError> {
    ops.claim_next_checked(ask, judge, &mut |_| Ok(()))
}

pub(in crate::ports) fn claim_next_checked(
    ops: super::SqliteCoordOps<'_>,
    ask: &crate::ports::ClaimRequest<'_>,
    judge: crate::ports::Judge<'_>,
    check: crate::ports::ClaimCheck<'_>,
) -> Result<crate::ports::ClaimOutcome, crate::StoreError> {
    ops.claim_next_checked(ask, judge, check)
}

pub(in crate::ports) fn enqueue(
    ops: super::SqliteCoordOps<'_>,
    entry: &crate::NewEntry<'_>,
    now: &str,
) -> Result<crate::EntryId, crate::StoreError> {
    ops.enqueue(entry, now)
}

pub(in crate::ports) fn dispatch_hold(
    ops: super::SqliteCoordOps<'_>,
    pid: u32,
) -> Result<crate::Generation, crate::StoreError> {
    ops.dispatch_hold(pid)
}

pub(in crate::ports) fn dispatch_holder(
    ops: super::SqliteCoordOps<'_>,
) -> Result<Option<(crate::Generation, u32, String)>, crate::StoreError> {
    ops.dispatch_holder()
}

pub(in crate::ports) fn queue_entry(
    ops: super::SqliteCoordOps<'_>,
    id: crate::EntryId,
) -> Result<crate::QueueEntry, crate::StoreError> {
    ops.queue_entry(id)
}

pub(in crate::ports) fn queue_link(
    ops: super::SqliteCoordOps<'_>,
    reconcile: bool,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
    run_id: &str,
    reason: &str,
) -> Result<(), crate::StoreError> {
    if reconcile {
        ops.queue_reconcile_link(entry, worker, generation, run_id, reason)
    } else {
        ops.queue_link_port(entry, worker, generation, run_id, reason)
    }
}

pub(in crate::ports) fn queue_reclaim_port(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
    reason: &str,
) -> Result<(), crate::StoreError> {
    ops.queue_reclaim_port(entry, worker, generation, reason)
}

pub(in crate::ports) fn queue_reconcile_reclaim(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
    reason: &str,
) -> Result<(), crate::StoreError> {
    ops.queue_reconcile_reclaim(entry, worker, generation, reason)
}

pub(in crate::ports) fn claim_lease_stands(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
) -> Result<bool, crate::StoreError> {
    ops.claim_lease_stands(entry, worker, generation)
}

pub(in crate::ports) fn queue_fail_port(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
    refused: Option<crate::StartRefusal>,
    bound: std::num::NonZeroU32,
    reason: &str,
) -> Result<crate::Disposal, crate::StoreError> {
    ops.queue_fail_port(entry, worker, generation, refused, bound, reason)
}

pub(in crate::ports) fn try_lock_run(
    _run_id: &str,
) -> Result<crate::ports::PortLockOutcome, crate::StoreError> {
    Ok(crate::ports::PortLockOutcome::LocalFilesystem)
}

pub(in crate::ports) fn try_lock_dispatch(
) -> Result<crate::ports::PortLockOutcome, crate::StoreError> {
    Ok(crate::ports::PortLockOutcome::LocalFilesystem)
}

pub(in crate::ports) fn queue_latch(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    finding: &str,
    seen: crate::Seen,
    by: crate::Attribution<'_>,
) -> Result<(), crate::StoreError> {
    ops.queue_latch(entry, finding, seen, by)
}

pub(in crate::ports) fn queue_repin(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    payload: &str,
    seen: crate::Seen,
    by: crate::Attribution<'_>,
) -> Result<(), crate::StoreError> {
    ops.queue_repin(entry, payload, seen, by)
}

pub(in crate::ports) fn queue_entry_claim_generation(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
) -> Result<Option<crate::Generation>, crate::StoreError> {
    ops.queue_entry_claim_generation(entry)
}

pub(in crate::ports) fn queue_entry_claim_lease(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
) -> Result<Option<(String, crate::Generation)>, crate::StoreError> {
    ops.queue_entry_claim_lease(entry)
}

pub(in crate::ports) fn queue_adopt_port_pinned(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
    expected_lease: &str,
    reason: &str,
    pin: Option<&crate::ports::EntryPin>,
) -> Result<(), crate::StoreError> {
    ops.queue_adopt_port(entry, worker, generation, expected_lease, reason, pin)
}

pub(in crate::ports) fn queue_spawn_port_pinned(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
    worker: &str,
    generation: crate::Generation,
    reason: &str,
    pin: Option<&crate::ports::EntryPin>,
) -> Result<(), crate::StoreError> {
    ops.queue_spawn_port(entry, worker, generation, reason, pin)
}

pub(in crate::ports) fn queue_entry_spawned(
    ops: super::SqliteCoordOps<'_>,
    entry: crate::EntryId,
) -> Result<bool, crate::StoreError> {
    ops.queue_entry_spawned(entry)
}

macro_rules! delegate_port_ops {
    ($method:ident, links; $( $name:ident => $reconcile:literal ( $( $arg:ident : $ty:ty ),* ) -> $ret:ty ),+ $(,)?) => {
        $(fn $name(&self, $( $arg: $ty ),*) -> Result<$ret, crate::StoreError> {
            $crate::ports::sqlite_coord_ops::delegate::queue_link(self.$method(), $reconcile $(, $arg )*)
        })+
    };
    ($method:ident, core; $( $name:ident ( $( $arg:ident : $ty:ty ),* ) -> $ret:ty ),+ $(,)?) => {
        $(fn $name(&self, $( $arg: $ty ),*) -> Result<$ret, crate::StoreError> {
            $crate::ports::sqlite_coord_ops::delegate::$name(self.$method() $(, $arg )*)
        })+
    };
    ($method:ident, cooldowns; $( $name:ident ( $( $arg:ident : $ty:ty ),* ) -> $ret:ty ),+ $(,)?) => {
        $(fn $name(&self, $( $arg: $ty ),*) -> Result<$ret, crate::StoreError> {
            $crate::ports::sqlite_coord_ops::delegate_cooldowns::$name(self.$method() $(, $arg )*)
        })+
    };
}

macro_rules! delegate_sqlite_coordination_common {
    ($method:ident) => {
        $crate::ports::sqlite_coord_ops::delegate_port_ops!($method, core;
            claim_next(ask: &crate::ports::ClaimRequest<'_>, judge: crate::ports::Judge<'_>) -> crate::ports::ClaimOutcome,
            claim_next_checked(ask: &crate::ports::ClaimRequest<'_>, judge: crate::ports::Judge<'_>, check: crate::ports::ClaimCheck<'_>) -> crate::ports::ClaimOutcome,
            enqueue(entry: &crate::NewEntry<'_>, now: &str) -> crate::EntryId,
            dispatch_hold(pid: u32) -> crate::Generation,
            dispatch_holder() -> Option<(crate::Generation, u32, String)>,
            queue_entry(id: crate::EntryId) -> crate::QueueEntry,
            queue_reclaim_port(entry: crate::EntryId, worker: &str, generation: crate::Generation, reason: &str) -> (),
            queue_reconcile_reclaim(entry: crate::EntryId, worker: &str, generation: crate::Generation, reason: &str) -> (),
            claim_lease_stands(entry: crate::EntryId, worker: &str, generation: crate::Generation) -> bool,
            queue_fail_port(entry: crate::EntryId, worker: &str, generation: crate::Generation, refused: Option<crate::StartRefusal>, bound: std::num::NonZeroU32, reason: &str) -> crate::Disposal,
            queue_latch(entry: crate::EntryId, finding: &str, seen: crate::Seen, by: crate::Attribution<'_>) -> (),
            queue_repin(entry: crate::EntryId, payload: &str, seen: crate::Seen, by: crate::Attribution<'_>) -> (),
            queue_entry_claim_generation(entry: crate::EntryId) -> Option<crate::Generation>,
            queue_entry_claim_lease(entry: crate::EntryId) -> Option<(String, crate::Generation)>,
            queue_adopt_port_pinned(entry: crate::EntryId, worker: &str, generation: crate::Generation, expected_lease: &str, reason: &str, pin: Option<&crate::ports::EntryPin>) -> (),
            queue_spawn_port_pinned(entry: crate::EntryId, worker: &str, generation: crate::Generation, reason: &str, pin: Option<&crate::ports::EntryPin>) -> (),
            queue_entry_spawned(entry: crate::EntryId) -> bool,
        );
        $crate::ports::sqlite_coord_ops::delegate_port_ops!($method, links;
            queue_link_port => false(entry: crate::EntryId, worker: &str, generation: crate::Generation, run_id: &str, reason: &str) -> (),
            queue_reconcile_link => true(entry: crate::EntryId, worker: &str, generation: crate::Generation, run_id: &str, reason: &str) -> (),
        );
        $crate::ports::sqlite_coord_ops::delegate_port_ops!($method, cooldowns;
            apply_cooldowns(run_id: &str, envelopes: &[brokkr_core::envelope::EventEnvelope]) -> u64,
            cooldown_rounds(run_id: &str, event_seq: u64, site: &str) -> Vec<crate::Cooldown>,
            cooldown_held_rounds(run_id: &str, event_seq: u64, site: &str) -> std::collections::BTreeMap<u64, brokkr_core::Held>,
            effect_lifts(run_id: &str, effect_id: &str) -> crate::EffectLifts,
            lift_high_water() -> Option<i64>,
            append_round(row: crate::CooldownRound<'_>, held: Option<brokkr_core::Held>) -> crate::RoundAppend,
            hold_probe(hold: &crate::ProbeHold<'_>, grant: Option<&crate::LiftGrant>, now: time::OffsetDateTime) -> crate::HeldProbe,
            end_probe(held: Option<crate::HeldProbe>, answered: bool, now: time::OffsetDateTime) -> (),
            settle_probe_holds(run_id: &str, settled: &[String], now: time::OffsetDateTime) -> (),
            check_probe_holds(run_id: &str, settled: &[String]) -> (),
            append_clear_fenced(run_id: &str, routes: &[(&str, &str)], now: time::OffsetDateTime, load_pending: crate::ports::PendingEvents<'_>, append: crate::ports::ClearAppend<'_>) -> brokkr_core::envelope::EventEnvelope,
            append_clear_fenced_checked(run_id: &str, routes: &[(&str, &str)], now: time::OffsetDateTime, load_pending: crate::ports::PendingEvents<'_>, check_lock: crate::ports::CooldownLockCheck<'_>, append: crate::ports::ClearAppend<'_>) -> brokkr_core::envelope::EventEnvelope,
            apply_cooldowns_counted(run_id: &str, envelopes: &[brokkr_core::envelope::EventEnvelope]) -> crate::ports::CooldownApply,
            mark_cooldown_pending(run_id: &str, target_seq: u64) -> (),
            mark_cooldown_pending_writer(run_id: &str, target_seq: u64, writer_id: &str) -> (),
            clear_cooldown_pending_writer(run_id: &str, writer_id: &str) -> (),
            lock_cooldown_append() -> Option<crate::ports::PortLock>,
            sync_pending_cooldowns_for(runs: Option<&[String]>, load_pending: crate::ports::PendingEvents<'_>) -> u64,
            sync_pending_cooldowns_checked(runs: Option<&[String]>, load_pending: crate::ports::PendingEvents<'_>, check_lock: crate::ports::CooldownLockCheck<'_>) -> u64,
            clear_cooldown_pending(run_id: &str, through_seq: u64) -> (),
            pending_cooldown_runs() -> Vec<(String, u64)>,
            grant_lifts(grants: &[crate::NewLiftGrant<'_>], now: time::OffsetDateTime) -> Vec<crate::LiftId>,
            mark_lift_handled(run_id: &str, command_id: &str) -> (),
            is_lift_handled(run_id: &str, command_id: &str) -> bool,
        );
        fn try_lock_run(&self, _run_id: &str) -> Result<super::PortLockOutcome, crate::StoreError> {
            $crate::ports::sqlite_coord_ops::delegate::try_lock_run(_run_id)
        }
        fn try_lock_dispatch(&self) -> Result<super::PortLockOutcome, crate::StoreError> {
            $crate::ports::sqlite_coord_ops::delegate::try_lock_dispatch()
        }
        fn fenced_append_handles_cooldown_lock(&self) -> bool {
            $crate::ports::sqlite_coord_ops::delegate_cooldowns::fenced_append_handles_cooldown_lock()
        }
    };
}
pub(in crate::ports) use delegate_port_ops;
pub(in crate::ports) use delegate_sqlite_coordination_common;
