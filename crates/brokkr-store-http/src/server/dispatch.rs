//! Each operation of the contract, decoded closed and called on the
//! backend (decision 0156 ruling 2). Every arm is one call: its body is
//! decoded or answered 400, and its result answered 200 or, as a typed
//! store refusal, 409.

use std::cell::Cell;
use std::collections::BTreeMap;

use super::lock::LostLocks;
use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_core::page::Kept;
use brokkr_store::ports::{
    folded_run, has_wait_event, verify_chain_checked, ClaimLease, ClaimOutcome, CooldownPorts,
    CooldownStore, CoordinationLocks, CoordinationStore, EntryPin, EventLog, Judgement, KeptAsk,
    KeptRow, ProbeHolds, ProviderLifts, QueueClaims, QueuePorts, QueueRead, QueueWrite, RunStarter,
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
    AppendReq, ApplyReq, AskReq, BesideReq, ClaimLeaseLookup, ClaimReply, ClaimReq, CommandReq,
    EffectReq, Empty, EndProbeReq, EnqueueReq, EntryReq, EnvelopesReq, FailReq, FencedCreateReq,
    FromReq, GrantReq, LeaseReq, LinkReq, ManifestReq, MarkReq, NowReq, PendingReadReq, PidReq,
    ReadReq, RebuildReq, RoundReq, RunReq, SettleReq, StepReq, StreamReq, WriterMarkReq, WriterReq,
};
use crate::lock_subject::{DecodedAdopt, DecodedSpawn};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LogOp, OriginOp, ProjectionOp};
use crate::wire::{
    cooldowns_of, waits_from, PortRefusal, Text, WireCandidate, WireCooldownApply, WireDisposal,
    WireEffectLifts, WireError, WireHeld, WireQueueEntry, WireRoundAppend,
};
use crate::HttpStoreError;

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

/// Check the serving instance at every hop. An HTTP-backed log carries
/// the same expected identity on the subsequent operation.
pub(super) fn checked_remote_log(
    ports: Ports<'_>,
    log_id: uuid::Uuid,
    expected: uuid::Uuid,
) -> Result<Option<uuid::Uuid>, StoreError> {
    let remote = ports.event_log.remote_log_id()?;
    if expected != remote.unwrap_or(log_id) {
        return Err(PortRefusal::DifferentLog.into_store());
    }
    Ok(remote)
}

/// Every `/v1` operation other than lock acquisition (`Op::Lock`), carrying
/// payloads already decoded at the edge so resolution and dispatch decode once.
#[derive(Debug)]
pub(crate) enum WorkOp {
    Log(LogOp),
    Origin(OriginOp),
    Projection(ProjectionOp),
    Claim(ClaimOp),
    AdoptPort(DecodedAdopt),
    SpawnPort(DecodedSpawn),
    Entry(EntryOp),
    Cooldown(CooldownOp),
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
    lost: &LostLocks,
) -> DispatchReply {
    let entry_pin = subjects.and_then(|s| s.entry_pin.as_ref());
    match op {
        WorkOp::Log(op) => log(ports, op, body, log_id, lost),
        WorkOp::Origin(op) => origin(ports.event_log, op, body),
        WorkOp::Projection(op) => projection(ports, op, body, log_id, lost),
        WorkOp::Claim(op) => claim(ports.coordination, op, body),
        WorkOp::AdoptPort(req) => adopt_port(&QueuePorts::new(ports.coordination), req, entry_pin),
        WorkOp::SpawnPort(req) => spawn_port(&QueuePorts::new(ports.coordination), req, entry_pin),
        WorkOp::Entry(op) => entry(ports.coordination, op, body),
        WorkOp::Cooldown(op) => cooldown(ports.coordination, op, body),
        WorkOp::SyncPending => {
            let mut load =
                |run: &str, abandoned| load_pending(ports.event_log, lost, run, abandoned);
            store_reply(ports.coordination.sync_pending_cooldowns_checked(
                subjects.map(|s| s.runs.as_slice()),
                &mut load,
                lost.cooldown_check(),
            ))
        }
        WorkOp::Lift(op) => lift(&CooldownPorts::new(ports.coordination), op, body),
    }
}

/// A new stream's chain, verified from the start before the backend sees
/// it.
fn verified_stream<M>(req: &StreamReq<M>) -> Result<(), StoreError> {
    verify_chain_checked(&req.run_id, (0, ZERO_HASH), &req.envelopes)
}

/// A run created over its verified stream, under `lease` when one is given,
/// with the origin its caller stated and never this server's own: an
/// operation that carries none records none (decision 0183 ruling 1).
fn create_run(
    log: &dyn EventLog,
    stream: &StreamReq,
    lease: Option<&LeaseReq>,
    origin: Option<&str>,
) -> Result<(), StoreError> {
    verified_stream(stream)?;
    let lease = lease.map(|lease| ClaimLease {
        entry: lease.entry(),
        worker: &lease.worker,
        generation: lease.generation(),
    });
    let starter = RunStarter { lease, origin };
    log.create_run_from(&stream.run_id, &stream.manifest, &stream.envelopes, starter)
}

fn load_pending(
    log: &dyn EventLog,
    lost: &LostLocks,
    run_id: &str,
    abandoned_target: Option<u64>,
) -> Result<Vec<EventEnvelope>, StoreError> {
    lost.check_run(run_id)?;
    let events = log.read_pending_cooldown_stream(run_id, abandoned_target)?;
    verify_chain_checked(run_id, (0, ZERO_HASH), &events)?;
    Ok(events)
}

/// Append over the expected head, its chain verified against that head
/// before the backend sees it; a fenced append is checked clear and
/// written inside the backend's route fence, in one step.
pub(crate) fn append(ports: Ports<'_>, req: AppendReq, lost: &LostLocks) -> Result<(), StoreError> {
    lost.check_run(&req.run_id)?;
    if req.fence.is_none() && has_wait_event(&req.envelopes) {
        lost.check_cooldown_append()?;
    }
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
    let mut load = |peer: &str, abandoned| load_pending(ports.event_log, lost, peer, abandoned);
    let mut write = || {
        ports
            .event_log
            .append_envelopes(&req.run_id, head, &req.envelopes)
            .map(|()| last.clone())
    };
    ports
        .coordination
        .append_fenced_checked(
            ports.event_log,
            (&req.run_id, &routes, fence.now),
            &mut load,
            lost.cooldown_check(),
            &mut write,
        )
        .map(drop)
}

fn run_ids(
    log: &dyn EventLog,
    request: crate::body::RunIdsReq,
) -> Result<crate::body::RunIdsReply, StoreError> {
    use crate::body::{RunIdsReply, RunIdsReq};
    match request {
        RunIdsReq::All {} => log.list_run_ids().map(RunIdsReply::All),
        RunIdsReq::After { after, limit } => {
            log.run_ids_after(&after, limit).map(RunIdsReply::Batch)
        }
    }
}

fn adopt_stream(log: &dyn EventLog, r: crate::body::AdoptionReq) -> Result<(), StoreError> {
    let stream = r.stream;
    verified_stream(&stream)?;
    brokkr_store::ports::validate_adoption_manifest(
        &stream.run_id,
        &stream.manifest,
        &stream.envelopes,
    )?;
    log.adopt_run_stream(
        &stream.run_id,
        &stream.manifest,
        &stream.envelopes,
        &r.arrival,
    )
}

fn log_arrival(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: RunReq| log.arrival(&r.run_id))
}

fn log_head(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: RunReq| log.head(&r.run_id))
}

fn log_read_stream(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: ReadReq| log.read_stream(&r.run_id, r.from_seq))
}

fn log_read_pending(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: PendingReadReq| {
        log.read_pending_cooldown_stream(&r.run_id, r.abandoned_target)
    })
}

fn log_manifest(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: RunReq| log.manifest(&r.run_id))
}

fn log_run_metadata(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: RunReq| log.run_metadata(&r.run_id))
}

fn log_run_claim_lease(log: &dyn EventLog, body: &[u8]) -> DispatchReply {
    answer(body, |r: RunReq| log.run_claim_lease(&r.run_id))
}

pub(super) type LogRunRead = fn(&dyn EventLog, &[u8]) -> DispatchReply;

pub(super) const LOG_RUN_READS: [(LogOp, LogRunRead); 7] = [
    (LogOp::Arrival, log_arrival),
    (LogOp::Head, log_head),
    (LogOp::ReadStream, log_read_stream),
    (LogOp::ReadPendingCooldownStream, log_read_pending),
    (LogOp::Manifest, log_manifest),
    (LogOp::RunMetadata, log_run_metadata),
    (LogOp::RunClaimLease, log_run_claim_lease),
];

fn log(
    ports: Ports<'_>,
    op: LogOp,
    body: &[u8],
    log_id: uuid::Uuid,
    lost: &LostLocks,
) -> DispatchReply {
    let log = ports.event_log;
    match op {
        LogOp::CreateRun => answer(body, |r: ManifestReq| {
            log.create_run(&r.run_id, &r.manifest)
        }),
        LogOp::CreateRunWithEvents => answer(body, |r: StreamReq| create_run(log, &r, None, None)),
        LogOp::CreateRunWithEventsFenced => answer(body, |r: FencedCreateReq| {
            create_run(log, &r.stream, Some(&r.lease), None)
        }),
        LogOp::AppendEnvelopes => answer(body, |r: AppendReq| append(ports, r, lost)),
        LogOp::ImportRunStream => answer(body, |r: StreamReq| {
            verified_stream(&r)
                .and_then(|()| log.import_run_stream(&r.run_id, &r.manifest, &r.envelopes))
        }),
        LogOp::AdoptRunStream => answer(body, |r| adopt_stream(log, r)),
        LogOp::Arrival
        | LogOp::Head
        | LogOp::ReadStream
        | LogOp::ReadPendingCooldownStream
        | LogOp::Manifest
        | LogOp::RunMetadata
        | LogOp::RunClaimLease => LOG_RUN_READS[op as usize - LogOp::Arrival as usize].1(log, body),
        LogOp::ListRunIds => answer(body, |r| run_ids(log, r)),
        LogOp::ListActiveRunIds => answer(body, |_: Empty| log.list_active_run_ids()),
        LogOp::FindRunByClaimLease => answer(body, |r: ClaimLeaseLookup| {
            log.find_run_by_claim_lease(&r.lease)
        }),
        LogOp::Identity => answer(body, |_: Empty| {
            Ok(Text(log.remote_log_id()?.unwrap_or(log_id)))
        }),
    }
}

/// A run created with the origin its caller stated, and that origin read
/// back as the backend recorded it (decision 0183 ruling 4).
fn origin(log: &dyn EventLog, op: OriginOp, body: &[u8]) -> DispatchReply {
    match op {
        OriginOp::CreateRunFrom => answer(body, |r: FromReq<StreamReq>| {
            create_run(log, &r.create, None, Some(&r.origin_host))
        }),
        OriginOp::CreateRunFencedFrom => answer(body, |r: FromReq<FencedCreateReq>| {
            let FencedCreateReq { stream, lease } = &r.create;
            create_run(log, stream, Some(lease), Some(&r.origin_host))
        }),
        OriginOp::RunOriginHost => answer(body, |r: RunReq| log.run_origin_host(&r.run_id)),
    }
}

fn projection(
    ports: Ports<'_>,
    op: ProjectionOp,
    body: &[u8],
    log_id: uuid::Uuid,
    lost: &LostLocks,
) -> DispatchReply {
    let projection = ports.projections;
    match op {
        ProjectionOp::ApplyEnvelopes => answer(body, |r: ApplyReq| {
            projection.apply_envelopes(&r.run_id, r.manifest.as_ref(), &r.envelopes)
        }),
        ProjectionOp::ListRuns => answer(body, |_: Empty| projection.list_runs()),
        ProjectionOp::KeptRuns => answer(body, |ask: KeptAsk| projection.kept_runs(&ask)),
        ProjectionOp::CatchUpRun => answer(body, |r: RunReq| caught_up(ports, &r.run_id).map(Some)),
        ProjectionOp::RebuildFrom => answer(body, |r: RebuildReq| match r {
            RebuildReq::Served { id } => {
                let rebuild =
                    || projection.rebuild_from_checked(ports.event_log, lost.rebuild_check());
                match checked_remote_log(ports, log_id, id.0)? {
                    Some(remote) => crate::client::with_served_log_id(remote, rebuild),
                    None => rebuild(),
                }
            }
            RebuildReq::Shipped { runs } => {
                projection.rebuild_from_checked(&ShippedLog::new(runs), lost.rebuild_check())
            }
        }),
    }
}

/// `run_id` folded at its head: what is kept of it, or, where that is
/// behind, its events folded here and kept for the next reader. One run a
/// request, so a reader of many runs behind never holds the backend from
/// the others for longer than one of them takes. A reader's token suffices:
/// what is written is this server's own fold of its own log.
fn caught_up(ports: Ports<'_>, run_id: &str) -> Result<Kept, StoreError> {
    let named = KeptAsk::WholeOf(vec![run_id.to_string()]);
    let listed = ports.projections.kept_runs(&named)?.unwrap_or_default();
    if let Some(KeptRow::Whole(kept)) = listed.into_iter().find_map(|run| run.kept) {
        return Ok(*kept);
    }
    let kept = folded_run(ports.event_log, run_id)?;
    ports.projections.keep_run(&kept)?;
    Ok(kept)
}

/// The queue as a claim at `ask` offers it, judged by no one: every
/// candidate deferred, so nothing is written.
fn candidates(
    coordination: &dyn QueueClaims,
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

fn claim_judged(coordination: &dyn QueueClaims, req: ClaimReq) -> Result<ClaimReply, StoreError> {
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

fn adopt_port(c: &dyn QueueWrite, r: DecodedAdopt, entry_pin: Option<&EntryPin>) -> DispatchReply {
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

fn spawn_port(c: &dyn QueueWrite, r: DecodedSpawn, entry_pin: Option<&EntryPin>) -> DispatchReply {
    let lease = &r.step.lease;
    let gen = lease.generation();
    pinned_step(gen, r.pin, entry_pin, |pin| {
        c.queue_spawn_port_pinned(lease.entry(), &lease.worker, gen, &r.step.reason, pin)
    })
}

fn claim(coordination: &dyn CoordinationStore, op: ClaimOp, body: &[u8]) -> DispatchReply {
    let c = QueuePorts::new(coordination);
    match op {
        ClaimOp::ClaimCandidates => answer(body, |r: AskReq| candidates(&c, &r)),
        ClaimOp::ClaimNext => answer(body, |r: ClaimReq| claim_judged(&c, r)),
        ClaimOp::DispatchHold => answer(body, |r: PidReq| c.dispatch_hold(r.pid).map(|g| g.0)),
        ClaimOp::DispatchHolder => answer(body, |_: Empty| {
            c.dispatch_holder()
                .map(|holder| holder.map(|(generation, pid, at)| (generation.0, pid, at)))
        }),
        ClaimOp::ClaimLeaseStands => answer(body, |r: LeaseReq| {
            c.claim_lease_stands(r.entry(), &r.worker, r.generation())
        }),
        ClaimOp::LinkPort => answer(body, |r: LinkReq| {
            let lease = &r.step.lease;
            c.queue_link_port(
                lease.entry(),
                &lease.worker,
                lease.generation(),
                &r.run_id,
                &r.step.reason,
            )
        }),
        ClaimOp::ReclaimPort => answer(body, |r: StepReq| {
            c.queue_reclaim_port(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
        ClaimOp::FailPort => answer(body, |r: FailReq| {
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
        ClaimOp::ReconcileLink => answer(body, |r: LinkReq| {
            let lease = &r.step.lease;
            c.queue_reconcile_link(
                lease.entry(),
                &lease.worker,
                lease.generation(),
                &r.run_id,
                &r.step.reason,
            )
        }),
        ClaimOp::ReconcileReclaim => answer(body, |r: StepReq| {
            c.queue_reconcile_reclaim(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
    }
}

pub(crate) fn list_queue(queue: &dyn QueueRead) -> Result<Vec<WireQueueEntry>, StoreError> {
    let rows = queue.list_queue()?;
    Ok(rows.iter().map(WireQueueEntry::from).collect())
}

fn entry(coordination: &dyn CoordinationStore, op: EntryOp, body: &[u8]) -> DispatchReply {
    let c = QueuePorts::new(coordination);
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
        EntryOp::ListQueue => answer(body, |_: Empty| list_queue(&c)),
        EntryOp::ListActiveQueue => answer(body, |_: Empty| {
            let rows = c.list_active_queue()?;
            Ok(rows.iter().map(WireQueueEntry::from).collect::<Vec<_>>())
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

fn cooldown(coordination: &dyn CoordinationStore, op: CooldownOp, body: &[u8]) -> DispatchReply {
    let c = CooldownPorts::new(coordination);
    match op {
        CooldownOp::ActiveCooldowns => answer(body, |r: NowReq| {
            c.active_cooldowns(&r.now).map(|rows| cooldowns_of(&rows))
        }),
        CooldownOp::ApplyCooldowns => answer(body, |r: EnvelopesReq| {
            c.apply_cooldowns(&r.run_id, &r.envelopes)
        }),
        CooldownOp::ApplyCooldownsCounted => answer(body, |r: EnvelopesReq| {
            c.apply_cooldowns_counted(&r.run_id, &r.envelopes)
                .map(WireCooldownApply::from)
        }),
        CooldownOp::CooldownRounds => answer(body, |r: crate::body::SiteReq| {
            c.cooldown_rounds(&r.run_id, r.event_seq, &r.site)
                .map(|rows| cooldowns_of(&rows))
        }),
        CooldownOp::CooldownHeldRounds => answer(body, |r: crate::body::SiteReq| {
            c.cooldown_held_rounds(&r.run_id, r.event_seq, &r.site)
                .map(|rounds| {
                    rounds
                        .into_iter()
                        .map(|(round, held)| (round, WireHeld::from(held)))
                        .collect::<BTreeMap<_, _>>()
                })
        }),
        CooldownOp::AppendRound => answer(body, |r: RoundReq| {
            c.append_round(round(&r), r.held.map(Into::into))
                .map(WireRoundAppend::from)
        }),
        CooldownOp::EndProbe => answer(body, |r: EndProbeReq| c.end_probe(None, r.answered, r.now)),
        CooldownOp::SettleProbeHolds => answer(body, |r: SettleReq| {
            c.check_probe_holds(&r.run_id, &r.settled)
        }),
        CooldownOp::MarkPending => answer(body, |r: MarkReq| {
            coordination.mark_cooldown_pending(&r.run_id, r.seq)
        }),
        CooldownOp::MarkPendingWriter => answer(body, |r: WriterMarkReq| {
            coordination.mark_cooldown_pending_writer(&r.mark.run_id, r.mark.seq, &r.writer_id)
        }),
        CooldownOp::ClearPendingWriter => answer(body, |r: WriterReq| {
            coordination.clear_cooldown_pending_writer(&r.run_id, &r.writer_id)
        }),
        CooldownOp::ClearPending => answer(body, |r: MarkReq| {
            coordination.clear_cooldown_pending(&r.run_id, r.seq)
        }),
        CooldownOp::PendingRuns => answer(body, |_: Empty| coordination.pending_cooldown_runs()),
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

fn lift(c: &dyn ProviderLifts, op: LiftOp, body: &[u8]) -> DispatchReply {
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
