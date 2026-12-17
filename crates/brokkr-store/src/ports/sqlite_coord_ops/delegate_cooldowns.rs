//! Forwarding of the SQLite coordination store's cool-down, probe, lift and
//! pending-sync operations onto [`super::SqliteCoordOps`].

pub(in crate::ports) fn apply_cooldowns(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    envelopes: &[brokkr_core::envelope::EventEnvelope],
) -> Result<u64, crate::StoreError> {
    ops.apply_cooldowns(run_id, envelopes)
}

pub(in crate::ports) fn cooldown_rounds(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    event_seq: u64,
    site: &str,
) -> Result<Vec<crate::Cooldown>, crate::StoreError> {
    ops.cooldown_rounds(run_id, event_seq, site)
}

pub(in crate::ports) fn cooldown_held_rounds(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    event_seq: u64,
    site: &str,
) -> Result<std::collections::BTreeMap<u64, brokkr_core::Held>, crate::StoreError> {
    ops.cooldown_held_rounds(run_id, event_seq, site)
}

pub(in crate::ports) fn effect_lifts(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    effect_id: &str,
) -> Result<crate::EffectLifts, crate::StoreError> {
    ops.effect_lifts(run_id, effect_id)
}

pub(in crate::ports) fn lift_high_water(
    ops: super::SqliteCoordOps<'_>,
) -> Result<Option<i64>, crate::StoreError> {
    ops.lift_high_water()
}

pub(in crate::ports) fn append_round(
    ops: super::SqliteCoordOps<'_>,
    row: crate::CooldownRound<'_>,
    held: Option<brokkr_core::Held>,
) -> Result<crate::RoundAppend, crate::StoreError> {
    ops.append_round(row, held)
}

pub(in crate::ports) fn hold_probe(
    ops: super::SqliteCoordOps<'_>,
    hold: &crate::ProbeHold<'_>,
    grant: Option<&crate::LiftGrant>,
    now: time::OffsetDateTime,
) -> Result<crate::HeldProbe, crate::StoreError> {
    ops.hold_probe(hold, grant, now)
}

pub(in crate::ports) fn end_probe(
    ops: super::SqliteCoordOps<'_>,
    held: Option<crate::HeldProbe>,
    answered: bool,
    now: time::OffsetDateTime,
) -> Result<(), crate::StoreError> {
    ops.end_probe(held, answered, now)
}

pub(in crate::ports) fn settle_probe_holds(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    settled: &[String],
    now: time::OffsetDateTime,
) -> Result<(), crate::StoreError> {
    ops.settle_probe_holds(run_id, settled, now)
}

pub(in crate::ports) fn check_probe_holds(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    settled: &[String],
) -> Result<(), crate::StoreError> {
    ops.check_probe_holds(run_id, settled)
}

pub(in crate::ports) fn append_clear_fenced(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    routes: &[(&str, &str)],
    now: time::OffsetDateTime,
    load_pending: crate::ports::PendingEvents<'_>,
    append: crate::ports::ClearAppend<'_>,
) -> Result<brokkr_core::envelope::EventEnvelope, crate::StoreError> {
    ops.append_clear_fenced(run_id, routes, now, load_pending, append)
}

pub(in crate::ports) fn append_clear_fenced_checked(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    routes: &[(&str, &str)],
    now: time::OffsetDateTime,
    load_pending: crate::ports::PendingEvents<'_>,
    check_lock: crate::ports::CooldownLockCheck<'_>,
    append: crate::ports::ClearAppend<'_>,
) -> Result<brokkr_core::envelope::EventEnvelope, crate::StoreError> {
    ops.append_clear_fenced_checked((run_id, routes, now), load_pending, check_lock, append)
}

pub(in crate::ports) fn fenced_append_handles_cooldown_lock() -> bool {
    true
}

pub(in crate::ports) fn apply_cooldowns_counted(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    envelopes: &[brokkr_core::envelope::EventEnvelope],
) -> Result<crate::ports::CooldownApply, crate::StoreError> {
    ops.apply_cooldowns_counted(run_id, envelopes)
}

pub(in crate::ports) fn mark_cooldown_pending(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    target_seq: u64,
) -> Result<(), crate::StoreError> {
    ops.mark_cooldown_pending(run_id, target_seq)
}

pub(in crate::ports) fn mark_cooldown_pending_writer(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    target_seq: u64,
    writer_id: &str,
) -> Result<(), crate::StoreError> {
    ops.mark_cooldown_pending_writer(run_id, target_seq, writer_id)
}

pub(in crate::ports) fn clear_cooldown_pending_writer(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    writer_id: &str,
) -> Result<(), crate::StoreError> {
    ops.clear_cooldown_pending_writer(run_id, writer_id)
}

pub(in crate::ports) fn lock_cooldown_append(
    ops: super::SqliteCoordOps<'_>,
) -> Result<Option<crate::ports::PortLock>, crate::StoreError> {
    ops.lock_cooldown_append()
}

pub(in crate::ports) fn sync_pending_cooldowns_for(
    ops: super::SqliteCoordOps<'_>,
    runs: Option<&[String]>,
    load_pending: crate::ports::PendingEvents<'_>,
) -> Result<u64, crate::StoreError> {
    ops.sync_pending_cooldowns(runs, load_pending)
}

pub(in crate::ports) fn sync_pending_cooldowns_checked(
    ops: super::SqliteCoordOps<'_>,
    runs: Option<&[String]>,
    load_pending: crate::ports::PendingEvents<'_>,
    check_lock: crate::ports::CooldownLockCheck<'_>,
) -> Result<u64, crate::StoreError> {
    ops.sync_pending_cooldowns_checked(runs, load_pending, check_lock)
}

pub(in crate::ports) fn clear_cooldown_pending(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    through_seq: u64,
) -> Result<(), crate::StoreError> {
    ops.clear_cooldown_pending(run_id, through_seq)
}

pub(in crate::ports) fn pending_cooldown_runs(
    ops: super::SqliteCoordOps<'_>,
) -> Result<Vec<(String, u64)>, crate::StoreError> {
    ops.pending_cooldown_runs()
}

pub(in crate::ports) fn grant_lifts(
    ops: super::SqliteCoordOps<'_>,
    grants: &[crate::NewLiftGrant<'_>],
    now: time::OffsetDateTime,
) -> Result<Vec<crate::LiftId>, crate::StoreError> {
    ops.grant_lifts(grants, now)
}

pub(in crate::ports) fn mark_lift_handled(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    command_id: &str,
) -> Result<(), crate::StoreError> {
    ops.mark_lift_handled(run_id, command_id)
}

pub(in crate::ports) fn is_lift_handled(
    ops: super::SqliteCoordOps<'_>,
    run_id: &str,
    command_id: &str,
) -> Result<bool, crate::StoreError> {
    ops.is_lift_handled(run_id, command_id)
}
