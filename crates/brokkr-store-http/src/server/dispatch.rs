//! Each operation of the contract, decoded closed and called on the
//! backend (decision 0156 ruling 2). Every arm is one call: its body is
//! decoded or answered 400, and its result answered 200 or, as a typed
//! store refusal, 409.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{
    has_wait_event, verify_chain_checked, ClaimLease, ClaimOutcome, CoordinationStore, EventLog,
    Judgement,
};
use brokkr_store::{Attribution, CooldownRound, EntryId, NewEntry, NewLiftGrant, StoreError};
use serde::de::DeserializeOwned;
use serde::Serialize;
use uuid::Uuid;

use super::http::Status;
use super::lock::{self, Leases, LostLocks};
use super::shipped::ShippedLog;
use super::{Ports, Reply};
use crate::body::{
    AdoptReq, AppendReq, ApplyReq, AskReq, BesideReq, ClaimReply, ClaimReq, CommandReq, EffectReq,
    Empty, EndProbeReq, EnqueueReq, EntryReq, EnvelopesReq, FailReq, FencedCreateReq, GrantReq,
    LeaseReq, LinkReq, ManifestReq, MarkReq, NowReq, PendingReadReq, PidReq, ReadReq, RebuildReq,
    RequestBody, RoundReq, RunReq, SettleReq, StepReq, StreamReq, WriterMarkReq, WriterReq,
};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LogOp, Op, ProjectionOp};
use crate::wire::{
    cooldowns_of, waits_from, PortRefusal, Text, WireCandidate, WireCooldownApply, WireDisposal,
    WireEffectLifts, WireError, WireHeld, WireQueueEntry, WireRoundAppend,
};
use crate::HttpStoreError;

/// The per-request context passed through dispatch.
pub(crate) struct DispatchCtx<'a> {
    pub(crate) ports: Ports<'a>,
    pub(crate) leases: &'a Leases,
    pub(crate) live_locks: &'a BTreeSet<Uuid>,
    pub(crate) log_id: Uuid,
    pub(crate) issued: Uuid,
}

fn with_served_log<T>(
    ctx: &DispatchCtx<'_>,
    expected: Uuid,
    call: impl FnOnce() -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let remote = ctx.ports.event_log.remote_log_id()?;
    if expected != remote.unwrap_or(ctx.log_id) {
        return Err(PortRefusal::DifferentLog.into_store());
    }
    match remote {
        Some(served) => crate::client::with_served_log_id(served, call),
        None => call(),
    }
}

fn with_expected_log<T>(
    ctx: &DispatchCtx<'_>,
    expected: Option<Uuid>,
    call: impl FnOnce() -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    match expected {
        Some(expected) => with_served_log(ctx, expected, call),
        None => call(),
    }
}

fn answer_request<Q: DeserializeOwned>(
    ctx: &DispatchCtx<'_>,
    body: &[u8],
    reject: impl FnOnce(&RequestBody<Q>) -> Option<&'static str>,
    call: impl FnOnce(Q, &LostLocks) -> Result<Reply, StoreError>,
) -> Reply {
    let req = match serde_json::from_slice::<RequestBody<Q>>(body) {
        Ok(req) => req,
        Err(err) => {
            return Reply::refusal(
                Status::BadRequest,
                &format!("the request body is not this operation's: {err}"),
            );
        }
    };
    if let Some(reason) = reject(&req) {
        return Reply::refusal(Status::BadRequest, reason);
    }
    let (lost, incoming) = LostLocks::from_request(&req.locks, ctx.live_locks);
    let lost_subjects = lost.subjects();
    let result = crate::client::with_lock_scope(&incoming, &lost_subjects, ctx.issued, || {
        with_expected_log(ctx, req.expected_log_id.map(|id| id.0), || {
            call(req.body, &lost)
        })
    });
    result.unwrap_or_else(refused)
}

/// Decode `body` as a closed [`RequestBody`] and answer with what `call` makes
/// of its inner payload and lost lock subjects.
pub(super) fn answer_with<Q: DeserializeOwned>(
    ctx: &DispatchCtx<'_>,
    body: &[u8],
    call: impl FnOnce(Q, &LostLocks) -> Result<Reply, StoreError>,
) -> Reply {
    answer_request(ctx, body, |_| None, call)
}

/// Decode `body` as `Q` and answer with `call`'s result as JSON.
fn answer<Q: DeserializeOwned, R: Serialize>(
    ctx: &DispatchCtx<'_>,
    body: &[u8],
    call: impl FnOnce(Q, &LostLocks) -> Result<R, StoreError>,
) -> Reply {
    answer_with(ctx, body, |req, lost| {
        call(req, lost).map(|value| Reply::json(Status::Ok, &value))
    })
}

enum ExtraLock {
    None,
    Dispatch,
    CooldownAppend,
}

fn answer_run<Q: DeserializeOwned, R: Serialize>(
    ctx: &DispatchCtx<'_>,
    body: &[u8],
    extra: ExtraLock,
    run_id: impl Fn(&Q) -> &str,
    call: impl FnOnce(Q) -> Result<R, StoreError>,
) -> Reply {
    answer(ctx, body, |req, lost| {
        match extra {
            ExtraLock::None => {}
            ExtraLock::Dispatch => lost.check_dispatch()?,
            ExtraLock::CooldownAppend => lost.check_cooldown_append()?,
        }
        lost.check_run(run_id(&req))?;
        call(req)
    })
}

fn answer_dispatch<Q: DeserializeOwned, R: Serialize>(
    ctx: &DispatchCtx<'_>,
    body: &[u8],
    call: impl FnOnce(Q) -> Result<R, StoreError>,
) -> Reply {
    answer(ctx, body, |req, lost| {
        lost.check_dispatch()?;
        call(req)
    })
}

/// A store refusal, typed on the wire.
fn refused(err: StoreError) -> Reply {
    Reply::json(Status::Conflict, &WireError::from(err))
}

/// Answer `op` over `ctx`.
pub(crate) fn dispatch(ctx: &DispatchCtx<'_>, op: Op, body: &[u8]) -> Reply {
    match op {
        Op::Log(op) => log(ctx, op, body),
        Op::Projection(op) => projection(ctx, op, body),
        Op::Claim(op) => claim(ctx, op, body),
        Op::Entry(op) => entry(ctx, op, body),
        Op::Cooldown(op) => cooldown(ctx, op, body),
        Op::Lift(op) => lift(ctx, op, body),
        Op::Lock(op) => lock::lock(ctx, op, body),
    }
}

/// A new stream's chain, verified from the start before the backend sees
/// it.
fn verified_stream(req: &StreamReq) -> Result<(), StoreError> {
    verify_chain_checked(&req.run_id, (0, ZERO_HASH), &req.envelopes)
}

fn create_fenced(
    ports: Ports<'_>,
    req: &FencedCreateReq,
    lost: &LostLocks,
) -> Result<(), StoreError> {
    lost.check_run(&req.stream.run_id)?;
    lost.check_dispatch()?;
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
    let check_cooldown = match req.fence {
        None => has_wait_event(&req.envelopes),
        Some(_) => !ports.coordination.fenced_append_handles_cooldown_lock(),
    };
    if check_cooldown {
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
        ports.event_log.prepare_route_fence(&req.run_id, &routes)?;
        ports
            .event_log
            .append_envelopes(&req.run_id, head, &req.envelopes)
            .map(|()| last.clone())
    };
    ports
        .coordination
        .append_clear_fenced_checked(
            &req.run_id,
            &routes,
            fence.now,
            &mut load,
            lost.cooldown_check(),
            &mut write,
        )
        .map(drop)
}

fn log(ctx: &DispatchCtx<'_>, op: LogOp, body: &[u8]) -> Reply {
    let log = ctx.ports.event_log;
    match op {
        LogOp::CreateRun => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &ManifestReq| &r.run_id,
            |r| log.create_run(&r.run_id, &r.manifest),
        ),
        LogOp::CreateRunWithEvents => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &StreamReq| &r.run_id,
            |r| {
                verified_stream(&r)
                    .and_then(|()| log.create_run_with_events(&r.run_id, &r.manifest, &r.envelopes))
            },
        ),
        LogOp::CreateRunWithEventsFenced => answer(ctx, body, |r: FencedCreateReq, lost| {
            create_fenced(ctx.ports, &r, lost)
        }),
        LogOp::AppendEnvelopes => {
            answer(ctx, body, |r: AppendReq, lost| append(ctx.ports, r, lost))
        }
        LogOp::ImportRunStream => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &StreamReq| &r.run_id,
            |r| {
                verified_stream(&r)
                    .and_then(|()| log.import_run_stream(&r.run_id, &r.manifest, &r.envelopes))
            },
        ),
        LogOp::Head => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &RunReq| &r.run_id,
            |r| log.head(&r.run_id),
        ),
        LogOp::ReadStream => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &ReadReq| &r.run_id,
            |r| log.read_stream(&r.run_id, r.from_seq),
        ),
        LogOp::ReadPendingCooldownStream => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &PendingReadReq| &r.run_id,
            |r| log.read_pending_cooldown_stream(&r.run_id, r.abandoned_target),
        ),
        LogOp::Manifest => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &RunReq| &r.run_id,
            |r| log.manifest(&r.run_id),
        ),
        LogOp::RunMetadata => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &RunReq| &r.run_id,
            |r| log.run_metadata(&r.run_id),
        ),
        LogOp::RunClaimLease => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &RunReq| &r.run_id,
            |r| log.run_claim_lease(&r.run_id),
        ),
        LogOp::ListRunIds => answer(ctx, body, |_: Empty, _| log.list_run_ids()),
        LogOp::Identity => answer(ctx, body, |_: Empty, _| {
            log_identity(ctx.ports, ctx.log_id).map(Text)
        }),
    }
}

/// The serving instance's log identity: an upstream server's identity when
/// proxying another HTTP store, or this server's own per-instance `log_id`
/// for a local backend.
fn log_identity(ports: Ports<'_>, log_id: Uuid) -> Result<Uuid, StoreError> {
    Ok(ports.event_log.remote_log_id()?.unwrap_or(log_id))
}

fn rebuild_served(ctx: &DispatchCtx<'_>, lost: &LostLocks) -> Result<u64, StoreError> {
    ctx.ports
        .projections
        .rebuild_from_checked(ctx.ports.event_log, lost.rebuild_check())
}

fn rebuild(ctx: &DispatchCtx<'_>, req: RebuildReq, lost: &LostLocks) -> Result<u64, StoreError> {
    match req {
        RebuildReq::Served { id } => with_served_log(ctx, id.0, || rebuild_served(ctx, lost)),
        RebuildReq::Shipped { runs } => ctx
            .ports
            .projections
            .rebuild_from_checked(&ShippedLog::new(runs), lost.rebuild_check()),
    }
}

fn reject_shipped_expected_log(req: &RequestBody<RebuildReq>) -> Option<&'static str> {
    (matches!(req.body, RebuildReq::Shipped { .. }) && req.expected_log_id.is_some())
        .then_some("a shipped projection rebuild may not carry expected_log_id")
}

fn projection(ctx: &DispatchCtx<'_>, op: ProjectionOp, body: &[u8]) -> Reply {
    let projection = ctx.ports.projections;
    match op {
        ProjectionOp::ApplyEnvelopes => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &ApplyReq| &r.run_id,
            |r| projection.apply_envelopes(&r.run_id, r.manifest.as_ref(), &r.envelopes),
        ),
        ProjectionOp::ListRuns => answer(ctx, body, |_: Empty, _| projection.list_runs()),
        ProjectionOp::RebuildFrom => {
            answer_request(ctx, body, reject_shipped_expected_log, |r, lost| {
                rebuild(ctx, r, lost).map(|value| Reply::json(Status::Ok, &value))
            })
        }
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

fn claim(ctx: &DispatchCtx<'_>, op: ClaimOp, body: &[u8]) -> Reply {
    let c = ctx.ports.coordination;
    match op {
        ClaimOp::ClaimCandidates => answer_dispatch(ctx, body, |r: AskReq| candidates(c, &r)),
        ClaimOp::ClaimNext => answer_dispatch(ctx, body, |r: ClaimReq| claim_judged(c, r)),
        ClaimOp::DispatchHold => {
            answer_dispatch(ctx, body, |r: PidReq| c.dispatch_hold(r.pid).map(|g| g.0))
        }
        ClaimOp::DispatchHolder => answer_dispatch(ctx, body, |_: Empty| {
            c.dispatch_holder()
                .map(|holder| holder.map(|(generation, pid, at)| (generation.0, pid, at)))
        }),
        ClaimOp::ClaimLeaseStands => answer_dispatch(ctx, body, |r: LeaseReq| {
            c.claim_lease_stands(r.entry(), &r.worker, r.generation())
        }),
        ClaimOp::LinkPort => answer_run(
            ctx,
            body,
            ExtraLock::Dispatch,
            |r: &LinkReq| &r.run_id,
            |r| {
                let lease = &r.step.lease;
                c.queue_link_port(
                    lease.entry(),
                    &lease.worker,
                    lease.generation(),
                    &r.run_id,
                    &r.step.reason,
                )
            },
        ),
        ClaimOp::ReclaimPort => answer_dispatch(ctx, body, |r: StepReq| {
            c.queue_reclaim_port(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
        ClaimOp::FailPort => answer_dispatch(ctx, body, |r: FailReq| {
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
        ClaimOp::ReconcileLink => answer_run(
            ctx,
            body,
            ExtraLock::Dispatch,
            |r: &LinkReq| &r.run_id,
            |r| {
                let lease = &r.step.lease;
                c.queue_reconcile_link(
                    lease.entry(),
                    &lease.worker,
                    lease.generation(),
                    &r.run_id,
                    &r.step.reason,
                )
            },
        ),
        ClaimOp::ReconcileReclaim => answer_dispatch(ctx, body, |r: StepReq| {
            c.queue_reconcile_reclaim(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
        ClaimOp::AdoptPort => answer_dispatch(ctx, body, |r: AdoptReq| {
            let lease = &r.step.lease;
            c.queue_adopt_port(
                lease.entry(),
                &lease.worker,
                lease.generation(),
                &r.expected_lease,
                &r.step.reason,
            )
        }),
        ClaimOp::SpawnPort => answer_dispatch(ctx, body, |r: StepReq| {
            c.queue_spawn_port(
                r.lease.entry(),
                &r.lease.worker,
                r.lease.generation(),
                &r.reason,
            )
        }),
    }
}

fn entry(ctx: &DispatchCtx<'_>, op: EntryOp, body: &[u8]) -> Reply {
    let c = ctx.ports.coordination;
    match op {
        EntryOp::Enqueue => answer(ctx, body, |r: EnqueueReq, _| {
            let waits = waits_from(r.waits);
            let new = NewEntry {
                payload: &r.payload,
                priority: r.priority,
                waits: &waits,
            };
            c.enqueue(&new, &r.now).map(|id| id.0)
        }),
        EntryOp::ListQueue => answer(ctx, body, |_: Empty, _| {
            c.list_queue()
                .map(|rows| rows.iter().map(WireQueueEntry::from).collect::<Vec<_>>())
        }),
        EntryOp::QueueEntry => answer(ctx, body, |r: EntryReq, _| {
            c.queue_entry(EntryId(r.entry))
                .map(|row| WireQueueEntry::from(&row))
        }),
        EntryOp::Latch => answer(ctx, body, |r: BesideReq, _| {
            let by = Attribution {
                operator: &r.operator,
                reason: &r.reason,
            };
            c.queue_latch(EntryId(r.entry), &r.text, r.seen.into(), by)
        }),
        EntryOp::Repin => answer(ctx, body, |r: BesideReq, _| {
            let by = Attribution {
                operator: &r.operator,
                reason: &r.reason,
            };
            c.queue_repin(EntryId(r.entry), &r.text, r.seen.into(), by)
        }),
        EntryOp::ClaimGeneration => answer(ctx, body, |r: EntryReq, _| {
            c.queue_entry_claim_generation(EntryId(r.entry))
                .map(|generation| generation.map(|generation| generation.0))
        }),
        EntryOp::ClaimLease => answer(ctx, body, |r: EntryReq, _| {
            c.queue_entry_claim_lease(EntryId(r.entry))
                .map(|lease| lease.map(|(text, generation)| (text, generation.0)))
        }),
        EntryOp::Spawned => answer(ctx, body, |r: EntryReq, _| {
            c.queue_entry_spawned(EntryId(r.entry))
        }),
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

fn sync_pending(ports: Ports<'_>, lost: &LostLocks) -> Result<u64, StoreError> {
    let mut load = |peer: &str, abandoned| load_pending(ports.event_log, lost, peer, abandoned);
    ports
        .coordination
        .sync_pending_cooldowns_checked(&mut load, lost.cooldown_check())
}

fn cooldown(ctx: &DispatchCtx<'_>, op: CooldownOp, body: &[u8]) -> Reply {
    let c = ctx.ports.coordination;
    match op {
        CooldownOp::ActiveCooldowns => answer(ctx, body, |r: NowReq, _| {
            c.active_cooldowns(&r.now).map(|rows| cooldowns_of(&rows))
        }),
        CooldownOp::ApplyCooldowns => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &EnvelopesReq| &r.run_id,
            |r| c.apply_cooldowns(&r.run_id, &r.envelopes),
        ),
        CooldownOp::ApplyCooldownsCounted => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &EnvelopesReq| &r.run_id,
            |r| {
                c.apply_cooldowns_counted(&r.run_id, &r.envelopes)
                    .map(WireCooldownApply::from)
            },
        ),
        CooldownOp::CooldownRounds => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &crate::body::SiteReq| &r.run_id,
            |r| {
                c.cooldown_rounds(&r.run_id, r.event_seq, &r.site)
                    .map(|rows| cooldowns_of(&rows))
            },
        ),
        CooldownOp::CooldownHeldRounds => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &crate::body::SiteReq| &r.run_id,
            |r| {
                c.cooldown_held_rounds(&r.run_id, r.event_seq, &r.site)
                    .map(|rounds| {
                        rounds
                            .into_iter()
                            .map(|(round, held)| (round, WireHeld::from(held)))
                            .collect::<BTreeMap<_, _>>()
                    })
            },
        ),
        CooldownOp::AppendRound => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &RoundReq| &r.site.run_id,
            |r| {
                c.append_round(round(&r), r.held.map(Into::into))
                    .map(WireRoundAppend::from)
            },
        ),
        CooldownOp::EndProbe => answer(ctx, body, |r: EndProbeReq, _| {
            c.end_probe(None, r.answered, r.now)
        }),
        CooldownOp::SettleProbeHolds => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &SettleReq| &r.run_id,
            |r| c.check_probe_holds(&r.run_id, &r.settled),
        ),
        CooldownOp::MarkPending => answer_run(
            ctx,
            body,
            ExtraLock::CooldownAppend,
            |r: &MarkReq| &r.run_id,
            |r| c.mark_cooldown_pending(&r.run_id, r.seq),
        ),
        CooldownOp::MarkPendingWriter => answer_run(
            ctx,
            body,
            ExtraLock::CooldownAppend,
            |r: &WriterMarkReq| &r.mark.run_id,
            |r| c.mark_cooldown_pending_writer(&r.mark.run_id, r.mark.seq, &r.writer_id),
        ),
        CooldownOp::ClearPendingWriter => answer_run(
            ctx,
            body,
            ExtraLock::CooldownAppend,
            |r: &WriterReq| &r.run_id,
            |r| c.clear_cooldown_pending_writer(&r.run_id, &r.writer_id),
        ),
        CooldownOp::SyncPending => {
            answer(ctx, body, |_: Empty, lost| sync_pending(ctx.ports, lost))
        }
        CooldownOp::ClearPending => answer_run(
            ctx,
            body,
            ExtraLock::CooldownAppend,
            |r: &MarkReq| &r.run_id,
            |r| c.clear_cooldown_pending(&r.run_id, r.seq),
        ),
        CooldownOp::PendingRuns => answer(ctx, body, |_: Empty, _| c.pending_cooldown_runs()),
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

fn grant_lifts(
    coordination: &dyn CoordinationStore,
    req: &GrantReq,
    lost: &LostLocks,
) -> Result<Vec<i64>, StoreError> {
    for grant in &req.grants {
        lost.check_run(&grant.run_id)?;
    }
    coordination
        .grant_lifts(&grants(req), req.now)
        .map(|ids| ids.into_iter().map(|id| id.0).collect())
}

fn lift(ctx: &DispatchCtx<'_>, op: LiftOp, body: &[u8]) -> Reply {
    let c = ctx.ports.coordination;
    match op {
        LiftOp::EffectLifts => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &EffectReq| &r.run_id,
            |r| {
                c.effect_lifts(&r.run_id, &r.effect_id)
                    .map(|lifts| WireEffectLifts::from(&lifts))
            },
        ),
        LiftOp::LiftHighWater => answer(ctx, body, |_: Empty, _| c.lift_high_water()),
        LiftOp::GrantLifts => answer(ctx, body, |r: GrantReq, lost| grant_lifts(c, &r, lost)),
        LiftOp::MarkLiftHandled => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &CommandReq| &r.run_id,
            |r| c.mark_lift_handled(&r.run_id, &r.command_id),
        ),
        LiftOp::IsLiftHandled => answer_run(
            ctx,
            body,
            ExtraLock::None,
            |r: &CommandReq| &r.run_id,
            |r| c.is_lift_handled(&r.run_id, &r.command_id),
        ),
    }
}
