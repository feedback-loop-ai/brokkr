//! Each operation of the contract, decoded closed and called on the
//! backend (decision 0156 ruling 2). Every arm is one call: its body is
//! decoded or answered 400, and its result answered 200 or, as a typed
//! store refusal, 409.

use std::cell::Cell;
use std::collections::BTreeMap;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_store::ports::{
    verify_chain_checked, ClaimLease, ClaimOutcome, CoordinationStore, EntryPin, Journal, Judgement,
};
use brokkr_store::{
    Attribution, CooldownRound, EntryId, Generation, NewEntry, NewLiftGrant, QueueRefusal,
    StoreError,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::http::Status;

use super::shipped::ShippedLog;
use super::{Ports, Reply};
use crate::body::{
    AppendReq, ApplyReq, AskReq, BesideReq, ClaimReply, ClaimReq, CommandReq, EffectReq, Empty,
    EndProbeReq, EnqueueReq, EntryReq, EnvelopesReq, FailReq, FencedCreateReq, GrantReq, LeaseReq,
    LinkReq, ManifestReq, MarkReq, NowReq, PendingReadReq, PidReq, ReadReq, RebuildReq, RoundReq,
    RunReq, SettleReq, StepReq, StreamReq, WriterMarkReq, WriterReq,
};
use crate::lock_subject::{DecodedAdopt, DecodedSpawn, RawClaimOp, RawCooldownOp};
use crate::op::{EntryOp, LiftOp, LogOp, ProjectionOp};
use crate::wire::{
    cooldowns_of, waits_from, PortRefusal, Text, WireCandidate, WireCooldownApply, WireDisposal,
    WireEffectLifts, WireError, WireHeld, WireQueueEntry, WireRoundAppend,
};
use crate::HttpStoreError;

/// Decode `body` as `Q` and answer with what `call` makes of it.
pub(super) fn answer_with<Q: DeserializeOwned>(
    body: &[u8],
    call: impl FnOnce(Q) -> Result<Reply, StoreError>,
) -> Reply {
    match serde_json::from_slice::<Q>(body) {
        Ok(req) => call(req).unwrap_or_else(refused),
        Err(err) => Reply::refusal(
            Status::BadRequest,
            &format!("the request body is not this operation's: {err}"),
        ),
    }
}

/// Outcome of dispatching one non-lock `/v1` operation: either a finished HTTP
/// reply (`200 OK` / `400 Bad Request`) or the typed [`StoreError`] from the
/// backend so the server can inspect session faults without comparing wire
/// bytes (decision 0071 rulings 3 and 8).
pub(crate) enum DispatchReply {
    Ready(Reply),
    Store(StoreError),
}

/// Decode `body` as `Q` and answer with `call`'s result as JSON or its typed
/// store refusal.
fn answer<Q: DeserializeOwned, R: Serialize>(
    body: &[u8],
    call: impl FnOnce(Q) -> Result<R, StoreError>,
) -> DispatchReply {
    match serde_json::from_slice::<Q>(body) {
        Ok(req) => store_reply(call(req)),
        Err(err) => DispatchReply::Ready(Reply::refusal(
            Status::BadRequest,
            &format!("the request body is not this operation's: {err}"),
        )),
    }
}

fn store_reply<R: Serialize>(result: Result<R, StoreError>) -> DispatchReply {
    match result {
        Ok(value) => DispatchReply::Ready(Reply::json(Status::Ok, &value)),
        Err(err) => DispatchReply::Store(err),
    }
}

/// A store refusal, typed on the wire.
pub(super) fn refused(err: StoreError) -> Reply {
    Reply::json(Status::Conflict, &WireError::from(err))
}

fn journal(
    ports: Ports<'_>,
) -> Journal<
    &dyn brokkr_store::ports::EventLog,
    &dyn brokkr_store::ports::ProjectionStore,
    &dyn CoordinationStore,
> {
    Journal::new(ports.event_log, ports.projections, ports.coordination)
}

/// Every `/v1` operation other than lock acquisition (`Op::Lock`), carrying
/// payloads already decoded at the edge so resolution and dispatch decode once.
#[derive(Debug)]
pub(crate) enum WorkOp {
    Log(LogOp),
    Projection(ProjectionOp),
    Claim(RawClaimOp),
    AdoptPort(DecodedAdopt),
    SpawnPort(DecodedSpawn),
    Entry(EntryOp),
    Cooldown(RawCooldownOp),
    SyncPending,
    Lift(LiftOp),
}

/// Answer a non-lock `op` over `ports`.
pub(crate) fn dispatch(
    ports: Ports<'_>,
    log_id: uuid::Uuid,
    op: WorkOp,
    body: &[u8],
    subjects: Option<&crate::lock_subject::RequestSubjects>,
) -> DispatchReply {
    let entry_pin = subjects.and_then(|s| s.entry_pin.as_ref());
    match op {
        WorkOp::Log(op) => log(ports, op, body, log_id),
        WorkOp::Projection(op) => projection(ports, op, body, log_id),
        WorkOp::Claim(op) => claim(ports.coordination, op, body),
        WorkOp::AdoptPort(req) => adopt_port(ports.coordination, req, entry_pin),
        WorkOp::SpawnPort(req) => spawn_port(ports.coordination, req, entry_pin),
        WorkOp::Entry(op) => entry(ports.coordination, op, body),
        WorkOp::Cooldown(op) => cooldown(ports.coordination, op, body),
        WorkOp::SyncPending => store_reply(match subjects {
            Some(subjects) => journal(ports).sync_pending_cooldowns_for(&subjects.runs),
            None => journal(ports).sync_pending_cooldowns(),
        }),
        WorkOp::Lift(op) => lift(ports.coordination, op, body),
    }
}

/// A new stream's chain, verified from the start before the backend sees
/// it.
fn verified_stream(req: &StreamReq) -> Result<(), StoreError> {
    verify_chain_checked(&req.run_id, (0, ZERO_HASH), &req.envelopes)
}

fn create_fenced(ports: Ports<'_>, req: &FencedCreateReq) -> Result<(), StoreError> {
    verified_stream(&req.stream)?;
    let lease = ClaimLease {
        entry: req.lease.entry(),
        worker: &req.lease.worker,
        generation: req.lease.generation(),
    };
    let stream = &req.stream;
    ports.event_log.create_run_with_events_fenced(
        &stream.run_id,
        &stream.manifest,
        &stream.envelopes,
        lease,
    )
}

/// Append over the expected head, its chain verified against that head
/// before the backend sees it; a fenced append is checked clear and
/// written inside the backend's route fence, in one step.
pub(crate) fn append(ports: Ports<'_>, req: AppendReq) -> Result<(), StoreError> {
    let head = (req.head_seq, req.head_hash.as_str());
    verify_chain_checked(&req.run_id, head, &req.envelopes)?;
    let Some(fence) = req.fence else {
        return ports
            .event_log
            .append_envelopes(&req.run_id, head, &req.envelopes);
    };
    let last = req
        .envelopes
        .last()
        .cloned()
        .ok_or(HttpStoreError::EmptyFence)?;
    let routes: Vec<(&str, &str)> = fence
        .routes
        .iter()
        .map(|(provider, route)| (provider.as_str(), route.as_str()))
        .collect();
    let mut write = || {
        ports
            .event_log
            .append_envelopes(&req.run_id, head, &req.envelopes)
            .map(|()| last.clone())
    };
    journal(ports)
        .append_clear_fenced(&req.run_id, &routes, fence.now, &mut write)
        .map(drop)
}

fn log(ports: Ports<'_>, op: LogOp, body: &[u8], log_id: uuid::Uuid) -> DispatchReply {
    let log = ports.event_log;
    match op {
        LogOp::CreateRun => answer(body, |r: ManifestReq| {
            log.create_run(&r.run_id, &r.manifest)
        }),
        LogOp::CreateRunWithEvents => answer(body, |r: StreamReq| {
            verified_stream(&r)
                .and_then(|()| log.create_run_with_events(&r.run_id, &r.manifest, &r.envelopes))
        }),
        LogOp::CreateRunWithEventsFenced => {
            answer(body, |r: FencedCreateReq| create_fenced(ports, &r))
        }
        LogOp::AppendEnvelopes => answer(body, |r: AppendReq| append(ports, r)),
        LogOp::ImportRunStream => answer(body, |r: StreamReq| {
            verified_stream(&r)
                .and_then(|()| log.import_run_stream(&r.run_id, &r.manifest, &r.envelopes))
        }),
        LogOp::Head => answer(body, |r: RunReq| log.head(&r.run_id)),
        LogOp::ReadStream => answer(body, |r: ReadReq| log.read_stream(&r.run_id, r.from_seq)),
        LogOp::ReadPendingCooldownStream => answer(body, |r: PendingReadReq| {
            log.read_pending_cooldown_stream(&r.run_id, r.abandoned_target)
        }),
        LogOp::Manifest => answer(body, |r: RunReq| log.manifest(&r.run_id)),
        LogOp::RunMetadata => answer(body, |r: RunReq| log.run_metadata(&r.run_id)),
        LogOp::RunClaimLease => answer(body, |r: RunReq| log.run_claim_lease(&r.run_id)),
        LogOp::ListRunIds => answer(body, |_: Empty| log.list_run_ids()),
        LogOp::Identity => answer(body, |_: Empty| Ok(Text(log_id))),
    }
}

fn projection(
    ports: Ports<'_>,
    op: ProjectionOp,
    body: &[u8],
    log_id: uuid::Uuid,
) -> DispatchReply {
    let projection = ports.projections;
    match op {
        ProjectionOp::ApplyEnvelopes => answer(body, |r: ApplyReq| {
            projection.apply_envelopes(&r.run_id, r.manifest.as_ref(), &r.envelopes)
        }),
        ProjectionOp::ListRuns => answer(body, |_: Empty| projection.list_runs()),
        ProjectionOp::RebuildFrom => answer(body, |r: RebuildReq| match r {
            RebuildReq::Served { id } if id.0 == log_id => projection.rebuild_from(ports.event_log),
            RebuildReq::Served { .. } => Err(PortRefusal::DifferentLog.into_store()),
            RebuildReq::Shipped { runs } => projection.rebuild_from(&ShippedLog::new(runs)),
        }),
    }
}

/// The queue as a claim at `ask` offers it, judged by no one: every
/// candidate deferred, so nothing is written.
fn candidates(
    coordination: &dyn CoordinationStore,
    ask: &AskReq,
) -> Result<Vec<WireCandidate>, StoreError> {
    let mut offered = Vec::new();
    let _deferred = coordination.claim_next_checked(
        &ask.ask(),
        &mut |candidate| {
            offered.push(WireCandidate::from(candidate));
            Judgement::Defer
        },
        &mut |_| Ok(()),
    )?;
    Ok(offered)
}

fn claim_judged(
    coordination: &dyn CoordinationStore,
    req: ClaimReq,
) -> Result<ClaimReply, StoreError> {
    let judged_count = req.judged.len();
    let mut judged = req.judged.into_iter();
    let matched = Cell::new(true);
    let mut judge = |candidate: &brokkr_store::ports::ClaimCandidate<'_>| {
        let snapshot = WireCandidate::from(candidate);
        match judged.next() {
            Some((seen, judgement)) if matched.get() && seen == snapshot => judgement.into(),
            _ => {
                matched.set(false);
                Judgement::Defer
            }
        }
    };
    let mut check = |offered| {
        if matched.get() && offered as usize == judged_count {
            Ok(())
        } else {
            Err(PortRefusal::OfferMoved.into_store())
        }
    };
    claim_reply(coordination.claim_next_checked(&req.ask.ask(), &mut judge, &mut check))
}

pub(crate) fn claim_reply(
    result: Result<ClaimOutcome, StoreError>,
) -> Result<ClaimReply, StoreError> {
    match result {
        Ok(outcome) => Ok(ClaimReply {
            outcome: outcome.into(),
            settled: true,
        }),
        Err(err) if PortRefusal::OfferMoved.matches(&err) => Ok(ClaimReply {
            outcome: ClaimOutcome::Empty.into(),
            settled: false,
        }),
        Err(err) => Err(err),
    }
}

fn effective_pin(
    request_pin: Option<EntryPin>,
    resolved_pin: Option<&EntryPin>,
    generation: Generation,
) -> Result<Option<EntryPin>, StoreError> {
    match (request_pin, resolved_pin) {
        (Some(req), Some(res)) if &req != res => Err(QueueRefusal::Superseded(generation).into()),
        (Some(req), _) => Ok(Some(req)),
        (None, Some(res)) => Ok(Some(res.clone())),
        (None, None) => Ok(None),
    }
}

fn pinned_step(
    generation: Generation,
    request_pin: Option<EntryPin>,
    entry_pin: Option<&EntryPin>,
    apply: impl FnOnce(Option<&EntryPin>) -> Result<(), StoreError>,
) -> DispatchReply {
    store_reply(
        effective_pin(request_pin, entry_pin, generation).and_then(|pin| apply(pin.as_ref())),
    )
}

fn adopt_port(
    c: &dyn CoordinationStore,
    r: DecodedAdopt,
    entry_pin: Option<&EntryPin>,
) -> DispatchReply {
    let lease = &r.step.lease;
    let gen = lease.generation();
    pinned_step(gen, r.pin, entry_pin, |pin| {
        c.queue_adopt_port_pinned(
            lease.entry(),
            &lease.worker,
            gen,
            &r.expected_lease,
            &r.step.reason,
            pin,
        )
    })
}

fn spawn_port(
    c: &dyn CoordinationStore,
    r: DecodedSpawn,
    entry_pin: Option<&EntryPin>,
) -> DispatchReply {
    let lease = &r.step.lease;
    let gen = lease.generation();
    pinned_step(gen, r.pin, entry_pin, |pin| {
        c.queue_spawn_port_pinned(lease.entry(), &lease.worker, gen, &r.step.reason, pin)
    })
}

fn claim(coordination: &dyn CoordinationStore, op: RawClaimOp, body: &[u8]) -> DispatchReply {
    let c = coordination;
    match op {
        RawClaimOp::ClaimCandidates => answer(body, |r: AskReq| candidates(c, &r)),
        RawClaimOp::ClaimNext => answer(body, |r: ClaimReq| claim_judged(c, r)),
        RawClaimOp::DispatchHold => answer(body, |r: PidReq| c.dispatch_hold(r.pid).map(|g| g.0)),
        RawClaimOp::DispatchHolder => answer(body, |_: Empty| {
            c.dispatch_holder()
                .map(|holder| holder.map(|(generation, pid, at)| (generation.0, pid, at)))
        }),
        RawClaimOp::ClaimLeaseStands => answer(body, |r: LeaseReq| {
            c.claim_lease_stands(r.entry(), &r.worker, r.generation())
        }),
        RawClaimOp::LinkPort => answer(body, |r: LinkReq| {
            let lease = &r.step.lease;
            c.queue_link_port(
                lease.entry(),
                &lease.worker,
                lease.generation(),
                &r.run_id,
                &r.step.reason,
            )
        }),
        RawClaimOp::ReclaimPort => answer(body, |r: StepReq| {
            c.queue_reclaim_port(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
        RawClaimOp::FailPort => answer(body, |r: FailReq| {
            let lease = &r.step.lease;
            let refused = r.refused.map(Into::into);
            c.queue_fail_port(
                lease.entry(),
                &lease.worker,
                lease.generation(),
                refused,
                r.bound,
                &r.step.reason,
            )
            .map(WireDisposal::from)
        }),
        RawClaimOp::ReconcileLink => answer(body, |r: LinkReq| {
            let lease = &r.step.lease;
            c.queue_reconcile_link(
                lease.entry(),
                &lease.worker,
                lease.generation(),
                &r.run_id,
                &r.step.reason,
            )
        }),
        RawClaimOp::ReconcileReclaim => answer(body, |r: StepReq| {
            c.queue_reconcile_reclaim(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
    }
}

fn entry(coordination: &dyn CoordinationStore, op: EntryOp, body: &[u8]) -> DispatchReply {
    let c = coordination;
    match op {
        EntryOp::Enqueue => answer(body, |r: EnqueueReq| {
            let waits = waits_from(r.waits);
            let new = NewEntry {
                payload: &r.payload,
                priority: r.priority,
                waits: &waits,
            };
            c.enqueue(&new, &r.now).map(|id| id.0)
        }),
        EntryOp::ListQueue => answer(body, |_: Empty| {
            c.list_queue()
                .map(|rows| rows.iter().map(WireQueueEntry::from).collect::<Vec<_>>())
        }),
        EntryOp::QueueEntry => answer(body, |r: EntryReq| {
            c.queue_entry(EntryId(r.entry))
                .map(|row| WireQueueEntry::from(&row))
        }),
        EntryOp::Latch => answer(body, |r: BesideReq| {
            let by = Attribution {
                operator: &r.operator,
                reason: &r.reason,
            };
            c.queue_latch(EntryId(r.entry), &r.text, r.seen.into(), by)
        }),
        EntryOp::Repin => answer(body, |r: BesideReq| {
            let by = Attribution {
                operator: &r.operator,
                reason: &r.reason,
            };
            c.queue_repin(EntryId(r.entry), &r.text, r.seen.into(), by)
        }),
        EntryOp::ClaimGeneration => answer(body, |r: EntryReq| {
            c.queue_entry_claim_generation(EntryId(r.entry))
                .map(|generation| generation.map(|generation| generation.0))
        }),
        EntryOp::ClaimLease => answer(body, |r: EntryReq| {
            c.queue_entry_claim_lease(EntryId(r.entry))
                .map(|lease| lease.map(|(text, generation)| (text, generation.0)))
        }),
        EntryOp::Spawned => answer(body, |r: EntryReq| c.queue_entry_spawned(EntryId(r.entry))),
    }
}

fn round(req: &RoundReq) -> CooldownRound<'_> {
    CooldownRound {
        run_id: &req.site.run_id,
        event_seq: req.site.event_seq,
        site: &req.site.site,
        provider: &req.provider,
        route: &req.route,
        until_at: req.until_at,
        reason: &req.reason,
        retry_after_seconds: req.retry_after_seconds,
        rounds: req.rounds,
        seconds: req.seconds,
        ends: None,
    }
}

fn cooldown(coordination: &dyn CoordinationStore, op: RawCooldownOp, body: &[u8]) -> DispatchReply {
    let c = coordination;
    match op {
        RawCooldownOp::ActiveCooldowns => answer(body, |r: NowReq| {
            c.active_cooldowns(&r.now).map(|rows| cooldowns_of(&rows))
        }),
        RawCooldownOp::ApplyCooldowns => answer(body, |r: EnvelopesReq| {
            c.apply_cooldowns(&r.run_id, &r.envelopes)
        }),
        RawCooldownOp::ApplyCooldownsCounted => answer(body, |r: EnvelopesReq| {
            c.apply_cooldowns_counted(&r.run_id, &r.envelopes)
                .map(WireCooldownApply::from)
        }),
        RawCooldownOp::CooldownRounds => answer(body, |r: crate::body::SiteReq| {
            c.cooldown_rounds(&r.run_id, r.event_seq, &r.site)
                .map(|rows| cooldowns_of(&rows))
        }),
        RawCooldownOp::CooldownHeldRounds => answer(body, |r: crate::body::SiteReq| {
            c.cooldown_held_rounds(&r.run_id, r.event_seq, &r.site)
                .map(|rounds| {
                    rounds
                        .into_iter()
                        .map(|(round, held)| (round, WireHeld::from(held)))
                        .collect::<BTreeMap<_, _>>()
                })
        }),
        RawCooldownOp::AppendRound => answer(body, |r: RoundReq| {
            c.append_round(round(&r), r.held.map(Into::into))
                .map(WireRoundAppend::from)
        }),
        RawCooldownOp::EndProbe => {
            answer(body, |r: EndProbeReq| c.end_probe(None, r.answered, r.now))
        }
        RawCooldownOp::SettleProbeHolds => answer(body, |r: SettleReq| {
            c.check_probe_holds(&r.run_id, &r.settled)
        }),
        RawCooldownOp::MarkPending => {
            answer(body, |r: MarkReq| c.mark_cooldown_pending(&r.run_id, r.seq))
        }
        RawCooldownOp::MarkPendingWriter => answer(body, |r: WriterMarkReq| {
            c.mark_cooldown_pending_writer(&r.mark.run_id, r.mark.seq, &r.writer_id)
        }),
        RawCooldownOp::ClearPendingWriter => answer(body, |r: WriterReq| {
            c.clear_cooldown_pending_writer(&r.run_id, &r.writer_id)
        }),
        RawCooldownOp::ClearPending => answer(body, |r: MarkReq| {
            c.clear_cooldown_pending(&r.run_id, r.seq)
        }),
        RawCooldownOp::PendingRuns => answer(body, |_: Empty| c.pending_cooldown_runs()),
    }
}

fn grants(req: &GrantReq) -> Vec<NewLiftGrant<'_>> {
    req.grants
        .iter()
        .map(|grant| NewLiftGrant {
            command_id: &grant.command_id,
            run_id: &grant.run_id,
            effect_id: &grant.effect_id,
            site: &grant.site,
            rounds: grant.rounds,
            probe: &grant.probe,
            provider: &grant.provider,
            route: &grant.route,
            until_at: grant.until_at,
            operator: &grant.operator,
            reason: &grant.reason,
        })
        .collect()
}

fn lift(coordination: &dyn CoordinationStore, op: LiftOp, body: &[u8]) -> DispatchReply {
    let c = coordination;
    match op {
        LiftOp::EffectLifts => answer(body, |r: EffectReq| {
            c.effect_lifts(&r.run_id, &r.effect_id)
                .map(|lifts| WireEffectLifts::from(&lifts))
        }),
        LiftOp::LiftHighWater => answer(body, |_: Empty| c.lift_high_water()),
        LiftOp::GrantLifts => answer(body, |r: GrantReq| {
            c.grant_lifts(&grants(&r), r.now)
                .map(|ids| ids.into_iter().map(|id| id.0).collect::<Vec<_>>())
        }),
        LiftOp::MarkLiftHandled => answer(body, |r: CommandReq| {
            c.mark_lift_handled(&r.run_id, &r.command_id)
        }),
        LiftOp::IsLiftHandled => answer(body, |r: CommandReq| {
            c.is_lift_handled(&r.run_id, &r.command_id)
        }),
    }
}
