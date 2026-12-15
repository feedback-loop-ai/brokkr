//! [`HttpStore`]'s coordination port: the queue, its claims and their
//! steps, cool-downs, probe rounds, lifts and locks, each one call of the
//! `/v1` contract.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::Held;
use brokkr_store::ports::{
    ClaimCheck, ClaimOutcome, ClaimRequest, ClearAppend, CooldownApply, CoordinationStore, Judge,
    OffsetDateTime, PendingEvents, PortLock, PortLockOutcome,
};
use brokkr_store::{
    Attribution, Cooldown, CooldownRound, Disposal, EffectLifts, EntryId, Generation, HeldProbe,
    LiftId, NewEntry, NewLiftGrant, QueueEntry, RoundAppend, Seen, StartRefusal, StoreError,
};

use super::ports::{beside, entry, lease, port_lock, run, step, unstorable};
use super::{CallOutcome, HttpStore, Locked};
use crate::body::{
    AdoptReq, CommandReq, EffectReq, Empty, EndProbeReq, EnqueueReq, EnvelopesReq, FailReq,
    FenceReq, GrantReq, MarkReq, NewGrantReq, NowReq, PidReq, RoundReq, SettleReq, SiteReq,
    SpawnReq, SyncPendingReq, SyncPendingScope, WriterMarkReq, WriterReq,
};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LockOp, Op};
use crate::wire::{
    cooldowns_from, waits_of, WireCooldownApply, WireDisposal, WireEffectLifts, WireEntryPin,
    WireHeld, WireQueueEntry, WireRoundAppend,
};
use crate::HttpStoreError;

impl CoordinationStore for HttpStore {
    fn enqueue(&self, new: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
        let req = EnqueueReq {
            payload: new.payload.to_string(),
            priority: new.priority,
            waits: waits_of(new.waits),
            now: now.to_string(),
        };
        self.call(Op::Entry(EntryOp::Enqueue), &req).map(EntryId)
    }

    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        let rows: Vec<WireQueueEntry> = self.call(Op::Entry(EntryOp::ListQueue), &Empty {})?;
        Ok(rows.into_iter().map(QueueEntry::from).collect())
    }

    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        let req = NowReq {
            now: now.to_string(),
        };
        self.call(Op::Cooldown(CooldownOp::ActiveCooldowns), &req)
            .map(cooldowns_from)
    }

    fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        self.claim_judged(ask, judge)
    }

    fn claim_next_checked(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
        check: ClaimCheck<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        self.claim_judged_once(ask, judge, check)
    }

    fn apply_cooldowns(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<u64, StoreError> {
        let req = EnvelopesReq {
            run_id: run_id.to_string(),
            envelopes: envelopes.to_vec(),
        };
        self.call(Op::Cooldown(CooldownOp::ApplyCooldowns), &req)
    }

    fn dispatch_hold(&self, pid: u32) -> Result<Generation, StoreError> {
        self.call(Op::Claim(ClaimOp::DispatchHold), &PidReq { pid })
            .map(Generation)
    }

    fn dispatch_holder(&self) -> Result<Option<(Generation, u32, String)>, StoreError> {
        let holder: Option<(i64, u32, String)> =
            self.call(Op::Claim(ClaimOp::DispatchHolder), &Empty {})?;
        Ok(holder.map(|(generation, pid, at)| (Generation(generation), pid, at)))
    }

    fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError> {
        let row: WireQueueEntry = self.call(Op::Entry(EntryOp::QueueEntry), &entry(id))?;
        Ok(row.into())
    }

    fn queue_link_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        run_id: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.link(
            ClaimOp::LinkPort,
            step(entry, worker, generation, reason),
            run_id,
        )
    }

    fn queue_reclaim_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.claim_step(
            ClaimOp::ReclaimPort,
            step(entry, worker, generation, reason),
        )
    }

    fn claim_lease_stands(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
    ) -> Result<bool, StoreError> {
        let req = lease(entry, worker, generation);
        self.call(Op::Claim(ClaimOp::ClaimLeaseStands), &req)
    }

    fn queue_reconcile_link(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        run_id: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.link(
            ClaimOp::ReconcileLink,
            step(entry, worker, generation, reason),
            run_id,
        )
    }

    fn queue_reconcile_reclaim(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.claim_step(
            ClaimOp::ReconcileReclaim,
            step(entry, worker, generation, reason),
        )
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
        let req = FailReq {
            step: step(entry, worker, generation, reason),
            refused: refused.map(Into::into),
            bound,
        };
        let disposal: WireDisposal = self.call(Op::Claim(ClaimOp::FailPort), &req)?;
        Ok(disposal.into())
    }

    fn try_lock_run(&self, run_id: &str) -> Result<PortLockOutcome, StoreError> {
        self.lock(LockOp::Run, &run(run_id)).map(port_lock)
    }

    fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError> {
        self.lock(LockOp::Dispatch, &Empty {}).map(port_lock)
    }

    fn cooldown_rounds(
        &self,
        run_id: &str,
        event_seq: u64,
        site: &str,
    ) -> Result<Vec<Cooldown>, StoreError> {
        let req = SiteReq {
            run_id: run_id.to_string(),
            event_seq,
            site: site.to_string(),
        };
        self.call(Op::Cooldown(CooldownOp::CooldownRounds), &req)
            .map(cooldowns_from)
    }

    fn cooldown_held_rounds(
        &self,
        run_id: &str,
        event_seq: u64,
        site: &str,
    ) -> Result<BTreeMap<u64, Held>, StoreError> {
        let req = SiteReq {
            run_id: run_id.to_string(),
            event_seq,
            site: site.to_string(),
        };
        let rounds: BTreeMap<u64, WireHeld> =
            self.call(Op::Cooldown(CooldownOp::CooldownHeldRounds), &req)?;
        Ok(rounds
            .into_iter()
            .map(|(round, held)| (round, held.into()))
            .collect())
    }

    fn effect_lifts(&self, run_id: &str, effect_id: &str) -> Result<EffectLifts, StoreError> {
        let req = EffectReq {
            run_id: run_id.to_string(),
            effect_id: effect_id.to_string(),
        };
        let lifts: WireEffectLifts = self.call(Op::Lift(LiftOp::EffectLifts), &req)?;
        Ok(lifts.into())
    }

    fn lift_high_water(&self) -> Result<Option<i64>, StoreError> {
        self.call(Op::Lift(LiftOp::LiftHighWater), &Empty {})
    }

    /// A round that ends a probe hold is refused: no probe hold is taken
    /// over HTTP, so there is none to end.
    fn append_round(
        &self,
        row: CooldownRound<'_>,
        held: Option<Held>,
    ) -> Result<RoundAppend, StoreError> {
        if row.ends.is_some() {
            return Err(HttpStoreError::ProbeHoldUnserved.into());
        }
        let req = RoundReq {
            site: SiteReq {
                run_id: row.run_id.to_string(),
                event_seq: row.event_seq,
                site: row.site.to_string(),
            },
            provider: row.provider.to_string(),
            route: row.route.to_string(),
            until_at: row.until_at,
            reason: row.reason.to_string(),
            retry_after_seconds: row.retry_after_seconds,
            rounds: row.rounds,
            seconds: row.seconds,
            held: held.map(Into::into),
        };
        let append: WireRoundAppend = self.call(Op::Cooldown(CooldownOp::AppendRound), &req)?;
        Ok(append.into())
    }

    /// Refused as a PostgreSQL store refuses it: this store takes no probe
    /// hold, so the probe is not dispatched (decision 0156 ruling 4).
    fn hold_probe(
        &self,
        hold: &brokkr_store::ProbeHold<'_>,
        _lift: Option<&brokkr_store::LiftGrant>,
        _at: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        Err(unstorable(hold))
    }

    fn end_probe(
        &self,
        held: Option<HeldProbe>,
        answered: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        if held.is_some() {
            return Err(HttpStoreError::ProbeHoldUnserved.into());
        }
        self.call(
            Op::Cooldown(CooldownOp::EndProbe),
            &EndProbeReq { answered, now },
        )
    }

    fn settle_probe_holds(
        &self,
        run_id: &str,
        settled: &[String],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let req = SettleReq {
            run_id: run_id.to_string(),
            settled: settled.to_vec(),
            now,
        };
        self.call(Op::Cooldown(CooldownOp::SettleProbeHolds), &req)
    }

    fn check_probe_holds(&self, run_id: &str, settled: &[String]) -> Result<(), StoreError> {
        self.settle_probe_holds(run_id, settled, OffsetDateTime::UNIX_EPOCH)
    }

    /// The route fence travels with the closure's own append: while
    /// `append` runs on this thread, each append it makes to `run_id`
    /// through this store is checked clear and written by the server in
    /// one step, and peers' pending cool-downs are read from the server's
    /// own event log, so `load_pending` is not called.
    fn append_clear_fenced(
        &self,
        run_id: &str,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
        _load_pending: PendingEvents<'_>,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        let routes = FenceReq {
            routes: routes
                .iter()
                .map(|(provider, route)| (provider.to_string(), route.to_string()))
                .collect(),
            now,
        };
        self.fenced(run_id, routes, append)
    }

    fn queue_latch(
        &self,
        entry: EntryId,
        finding: &str,
        seen: Seen,
        by: Attribution<'_>,
    ) -> Result<(), StoreError> {
        let req = beside(entry, finding, seen, by);
        self.call(Op::Entry(EntryOp::Latch), &req)
    }

    fn queue_repin(
        &self,
        entry: EntryId,
        payload: &str,
        seen: Seen,
        by: Attribution<'_>,
    ) -> Result<(), StoreError> {
        let req = beside(entry, payload, seen, by);
        self.call(Op::Entry(EntryOp::Repin), &req)
    }

    fn queue_entry_claim_generation(&self, id: EntryId) -> Result<Option<Generation>, StoreError> {
        let generation: Option<i64> = self.call(Op::Entry(EntryOp::ClaimGeneration), &entry(id))?;
        Ok(generation.map(Generation))
    }

    fn queue_entry_claim_lease(
        &self,
        id: EntryId,
    ) -> Result<Option<(String, Generation)>, StoreError> {
        let lease: Option<(String, i64)> = self.call(Op::Entry(EntryOp::ClaimLease), &entry(id))?;
        Ok(lease.map(|(text, generation)| (text, Generation(generation))))
    }

    fn queue_adopt_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        expected_lease: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.queue_adopt_port_pinned(entry, worker, generation, expected_lease, reason, None)
    }

    fn queue_adopt_port_pinned(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        expected_lease: &str,
        reason: &str,
        pin: Option<&brokkr_store::ports::EntryPin>,
    ) -> Result<(), StoreError> {
        let req = AdoptReq {
            step: step(entry, worker, generation, reason),
            expected_lease: expected_lease.to_string(),
            pin: pin.map(WireEntryPin::from),
        };
        self.call(Op::AdoptPort, &req)
    }

    fn queue_spawn_port(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.queue_spawn_port_pinned(entry, worker, generation, reason, None)
    }

    fn queue_spawn_port_pinned(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
        pin: Option<&brokkr_store::ports::EntryPin>,
    ) -> Result<(), StoreError> {
        let req = SpawnReq {
            step: step(entry, worker, generation, reason),
            pin: pin.map(WireEntryPin::from),
        };
        self.call(Op::SpawnPort, &req)
    }

    fn queue_entry_spawned(&self, id: EntryId) -> Result<bool, StoreError> {
        self.call(Op::Entry(EntryOp::Spawned), &entry(id))
    }

    fn apply_cooldowns_counted(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<CooldownApply, StoreError> {
        let req = EnvelopesReq {
            run_id: run_id.to_string(),
            envelopes: envelopes.to_vec(),
        };
        let apply: WireCooldownApply =
            self.call(Op::Cooldown(CooldownOp::ApplyCooldownsCounted), &req)?;
        Ok(apply.into())
    }

    fn mark_cooldown_pending(&self, run_id: &str, target_seq: u64) -> Result<(), StoreError> {
        let req = MarkReq {
            run_id: run_id.to_string(),
            seq: target_seq,
        };
        self.call(Op::Cooldown(CooldownOp::MarkPending), &req)
    }

    fn mark_cooldown_pending_writer(
        &self,
        run_id: &str,
        target_seq: u64,
        writer_id: &str,
    ) -> Result<(), StoreError> {
        let req = WriterMarkReq {
            mark: MarkReq {
                run_id: run_id.to_string(),
                seq: target_seq,
            },
            writer_id: writer_id.to_string(),
        };
        self.call(Op::Cooldown(CooldownOp::MarkPendingWriter), &req)
    }

    fn clear_cooldown_pending_writer(
        &self,
        run_id: &str,
        writer_id: &str,
    ) -> Result<(), StoreError> {
        let req = WriterReq {
            run_id: run_id.to_string(),
            writer_id: writer_id.to_string(),
        };
        self.call(Op::Cooldown(CooldownOp::ClearPendingWriter), &req)
    }

    /// A shared lock a contended answer cannot stand for, so one is
    /// refused as contention rather than read as no lock needed.
    fn lock_cooldown_append(&self) -> Result<Option<PortLock>, StoreError> {
        match self.lock(LockOp::CooldownAppend, &Empty {})? {
            Locked::Acquired(lock) => Ok(Some(lock)),
            Locked::Unneeded => Ok(None),
            Locked::Contended => Err(StoreError::Contended {
                operation: "lock_cooldown_append",
                waited_ms: 0,
            }),
        }
    }

    /// Peers' streams are read from the server's own event log, so
    /// `load_pending` is not called.
    fn sync_pending_cooldowns(&self, load_pending: PendingEvents<'_>) -> Result<u64, StoreError> {
        self.sync_pending_cooldowns_for(None, load_pending)
    }

    /// Delegate cool-down sync upstream, carrying the exact checked run set on
    /// the wire so the upstream server syncs only those runs and checks them
    /// against the proofs it receives (decision 0156 ruling 4). Multi-run sets
    /// that exceed the upstream `body_max` are chunked to fit.
    fn sync_pending_cooldowns_for(
        &self,
        runs: Option<&[String]>,
        _load_pending: PendingEvents<'_>,
    ) -> Result<u64, StoreError> {
        match runs {
            Some([]) => Ok(0),
            Some(runs) => self.sync_pending_runs(runs),
            None => self.call(
                Op::SyncPending,
                &SyncPendingReq {
                    scope: SyncPendingScope::All,
                },
            ),
        }
    }

    fn clear_cooldown_pending(&self, run_id: &str, through_seq: u64) -> Result<(), StoreError> {
        let req = MarkReq {
            run_id: run_id.to_string(),
            seq: through_seq,
        };
        self.call(Op::Cooldown(CooldownOp::ClearPending), &req)
    }

    fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
        self.call(Op::Cooldown(CooldownOp::PendingRuns), &Empty {})
    }

    fn grant_lifts(
        &self,
        grants: &[NewLiftGrant<'_>],
        now: OffsetDateTime,
    ) -> Result<Vec<LiftId>, StoreError> {
        let grants = grants
            .iter()
            .map(|grant| NewGrantReq {
                command_id: grant.command_id.to_string(),
                run_id: grant.run_id.to_string(),
                effect_id: grant.effect_id.to_string(),
                site: grant.site.to_string(),
                rounds: grant.rounds,
                probe: grant.probe.to_string(),
                provider: grant.provider.to_string(),
                route: grant.route.to_string(),
                until_at: grant.until_at,
                operator: grant.operator.to_string(),
                reason: grant.reason.to_string(),
            })
            .collect();
        let ids: Vec<i64> = self.call(Op::Lift(LiftOp::GrantLifts), &GrantReq { grants, now })?;
        Ok(ids.into_iter().map(LiftId).collect())
    }

    fn mark_lift_handled(&self, run_id: &str, command_id: &str) -> Result<(), StoreError> {
        let req = CommandReq {
            run_id: run_id.to_string(),
            command_id: command_id.to_string(),
        };
        self.call(Op::Lift(LiftOp::MarkLiftHandled), &req)
    }

    fn is_lift_handled(&self, run_id: &str, command_id: &str) -> Result<bool, StoreError> {
        let req = CommandReq {
            run_id: run_id.to_string(),
            command_id: command_id.to_string(),
        };
        self.call(Op::Lift(LiftOp::IsLiftHandled), &req)
    }
}

/// Payloads above this threshold probe the upstream `body_max` before
/// uploading so a huge checked run set never hits a transport reset while the
/// server drains at most 64 KiB on a pre-body 413 refusal (decision 0156
/// ruling 5).
const SYNC_PROBE_THRESHOLD: usize = 32 * 1024;

fn sync_runs_wrapper_len() -> usize {
    let runs = serde_json::to_vec(&SyncPendingReq {
        scope: SyncPendingScope::Runs(Vec::new()),
    })
    .expect("an empty sync scope is plain JSON")
    .len();
    let check = serde_json::to_vec(&SyncPendingReq {
        scope: SyncPendingScope::CheckLocks(Vec::new()),
    })
    .expect("an empty sync scope is plain JSON")
    .len();
    runs.max(check)
}

fn sync_item_len(run: &str) -> usize {
    serde_json::to_string(run)
        .expect("a run id is plain JSON")
        .len()
}

fn sync_batch_len(runs: &[String], wrapper_len: usize) -> usize {
    let items: usize = runs.iter().map(|run| sync_item_len(run)).sum();
    wrapper_len + items + runs.len().saturating_sub(1)
}

fn body_too_large(bytes: usize, body_max: usize) -> StoreError {
    HttpStoreError::BodyTooLarge {
        op: Op::SyncPending.name(),
        bytes,
        body_max,
    }
    .into()
}

/// Partition non-empty `runs` into chunks that each serialize within `body_max`,
/// returning `Err(singleton_len)` up front if any run cannot fit on its own.
fn plan_sync_chunks(runs: &[String], body_max: usize) -> Result<Vec<Vec<String>>, usize> {
    let wrapper = sync_runs_wrapper_len();
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut used = wrapper;
    for run in runs {
        let item_len = sync_item_len(run);
        let singleton_len = wrapper + item_len;
        if singleton_len > body_max {
            return Err(singleton_len);
        }
        let added = item_len + usize::from(!current.is_empty());
        if !current.is_empty() && used + added > body_max {
            chunks.push(std::mem::take(&mut current));
            used = wrapper;
        }
        used += item_len + usize::from(!current.is_empty());
        current.push(run.clone());
    }
    chunks.push(current);
    Ok(chunks)
}

/// Number of leading runs from non-empty `runs` that serialize within `cap`
/// bytes, always at least one so a singleton exceeding `cap` is still tried.
fn sync_prefix_len(runs: &[String], cap: usize) -> usize {
    let mut used = sync_runs_wrapper_len() + sync_item_len(&runs[0]);
    let mut count = 1;
    for run in &runs[1..] {
        let added = 1 + sync_item_len(run);
        if used + added > cap {
            break;
        }
        used += added;
        count += 1;
    }
    count
}

impl HttpStore {
    fn probe_body_max(&self) -> Result<Option<usize>, StoreError> {
        let probe = SyncPendingReq {
            scope: SyncPendingScope::Runs(Vec::new()),
        };
        match self.call_sized::<_, u64>(Op::SyncPending, &probe)? {
            CallOutcome::Ok(_, Some(limit)) => Ok(Some(limit)),
            CallOutcome::Ok(_, None) => {
                self.clear_body_max();
                Ok(None)
            }
            CallOutcome::TooLarge(err, advertised) => advertised.map(Some).ok_or(err),
        }
    }

    fn send_sync_chunks(&self, chunks: Vec<Vec<String>>) -> Result<u64, StoreError> {
        if chunks.len() > 1 && self.has_locks() {
            for chunk in &chunks {
                let check = SyncPendingReq {
                    scope: SyncPendingScope::CheckLocks(chunk.clone()),
                };
                let _: u64 = self.call(Op::SyncPending, &check)?;
            }
        }
        let mut total = 0u64;
        for chunk in chunks {
            let req = SyncPendingReq {
                scope: SyncPendingScope::Runs(chunk),
            };
            total += self.call::<_, u64>(Op::SyncPending, &req)?;
        }
        Ok(total)
    }

    fn sync_pending_runs_bounded(
        &self,
        runs: &[String],
        body_max: usize,
    ) -> Result<u64, StoreError> {
        let chunks =
            plan_sync_chunks(runs, body_max).map_err(|bytes| body_too_large(bytes, body_max))?;
        self.send_sync_chunks(chunks)
    }

    fn sync_pending_runs_adaptive(
        &self,
        mut runs: &[String],
        initial_cap: usize,
    ) -> Result<u64, StoreError> {
        let mut cap = initial_cap;
        let mut total = 0u64;
        while !runs.is_empty() {
            let count = sync_prefix_len(runs, cap);
            let chunk = &runs[..count];
            let req = SyncPendingReq {
                scope: SyncPendingScope::Runs(chunk.to_vec()),
            };
            match self.call_sized::<_, u64>(Op::SyncPending, &req)? {
                CallOutcome::Ok(synced, _) => {
                    total += synced;
                    runs = &runs[count..];
                }
                CallOutcome::TooLarge(err, _) => {
                    if count == 1 {
                        return Err(err);
                    }
                    cap = sync_batch_len(&chunk[..count / 2], sync_runs_wrapper_len());
                }
            }
        }
        Ok(total)
    }

    fn sync_pending_runs_probed(&self, runs: &[String]) -> Result<u64, StoreError> {
        match self.probe_body_max()? {
            Some(limit) => self.sync_pending_runs_bounded(runs, limit),
            None => self.sync_pending_runs_adaptive(runs, SYNC_PROBE_THRESHOLD),
        }
    }

    fn sync_pending_runs_fresh(&self, runs: &[String]) -> Result<u64, StoreError> {
        let full_len = sync_batch_len(runs, sync_runs_wrapper_len());
        if full_len > SYNC_PROBE_THRESHOLD {
            return self.sync_pending_runs_probed(runs);
        }
        let req = SyncPendingReq {
            scope: SyncPendingScope::Runs(runs.to_vec()),
        };
        match self.call_sized::<_, u64>(Op::SyncPending, &req)? {
            CallOutcome::Ok(synced, _) => Ok(synced),
            CallOutcome::TooLarge(_, Some(limit)) => self.sync_pending_runs_bounded(runs, limit),
            CallOutcome::TooLarge(err, None) if runs.len() == 1 => Err(err),
            CallOutcome::TooLarge(_, None) => {
                let half = sync_batch_len(&runs[..runs.len() / 2], sync_runs_wrapper_len());
                self.sync_pending_runs_adaptive(runs, half)
            }
        }
    }

    fn sync_pending_runs(&self, runs: &[String]) -> Result<u64, StoreError> {
        let Some(cached) = self.body_max() else {
            return self.sync_pending_runs_fresh(runs);
        };
        match plan_sync_chunks(runs, cached) {
            Ok(chunks) => self.send_sync_chunks(chunks),
            Err(_) => self.sync_pending_runs_probed(runs),
        }
    }
}
