//! [`HttpStore`]'s event log and projection ports, the judged claim, and
//! the request forms its coordination port shares: each method one call of
//! the `/v1` contract, its arguments and result in their wire forms.

use std::collections::BTreeSet;
use std::time::Instant;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::page::Kept;
use brokkr_store::ports::{
    read_verified_log_checked, CallbackCheckUnsupported, ClaimCheck, ClaimLease, ClaimOutcome,
    ClaimRequest, EventLog, Judge, Judgement, KeptAsk, ListedRun, PortLockOutcome, ProjectionStore,
    RebuildCheck, RunMetadata, RunStarter,
};
use brokkr_store::{Attribution, EntryId, Generation, Seen, StoreError};
use serde::Serialize;
use serde_json::Value;

use super::{http_store_error, HttpStore, Locked};
use crate::body::{
    AppendReq, ApplyReq, AskReq, BesideReq, ClaimReply, ClaimReq, Empty, EntryReq, FencedCreateReq,
    FromReq, LeaseReq, LinkReq, LockSubject, ManifestReq, PendingReadReq, ReadReq, RebuildReq,
    RunReq, ShippedRun, StepReq, StreamReq,
};
use crate::op::{ClaimOp, LogOp, Op, OriginOp, ProjectionOp};
use crate::wire::{OwnedCandidate, PortRefusal, Text, WireCandidate, WireJudgement};
use crate::HttpStoreError;
/// Whether the server answered that it has no such operation, which it does
/// before reading a body or writing anything: a server that predates the
/// operation.
pub(crate) fn unknown_to_server(refused: &StoreError) -> bool {
    matches!(
        http_store_error(refused),
        Some(HttpStoreError::Status { status: 404, .. })
    )
}

/// How many times a judged claim is offered a queue that moved before it
/// ends as contended.
const CLAIM_ROUNDS: u32 = 8;

/// How many times a served rebuild retries after a restarted server's
/// identity moves before ending as contended.
const REBUILD_ROUNDS: u32 = 8;

fn stream(run_id: &str, manifest: &Value, envelopes: &[EventEnvelope]) -> StreamReq {
    StreamReq {
        run_id: run_id.to_string(),
        manifest: manifest.clone(),
        envelopes: envelopes.to_vec(),
    }
}

pub(super) fn run(run_id: &str) -> RunReq {
    RunReq {
        run_id: run_id.to_string(),
    }
}

pub(super) fn lease(entry: EntryId, worker: &str, generation: Generation) -> LeaseReq {
    LeaseReq {
        entry: entry.0,
        worker: worker.to_string(),
        generation: generation.0,
    }
}

pub(super) fn step(entry: EntryId, worker: &str, generation: Generation, reason: &str) -> StepReq {
    StepReq {
        lease: lease(entry, worker, generation),
        reason: reason.to_string(),
    }
}

pub(super) fn beside(entry: EntryId, text: &str, seen: Seen, by: Attribution<'_>) -> BesideReq {
    BesideReq {
        entry: entry.0,
        text: text.to_string(),
        seen: seen.into(),
        operator: by.operator.to_string(),
        reason: by.reason.to_string(),
    }
}

pub(super) fn entry(id: EntryId) -> EntryReq {
    EntryReq { entry: id.0 }
}

pub(super) fn port_lock(locked: Locked) -> PortLockOutcome {
    match locked {
        Locked::Acquired(lock) => PortLockOutcome::Acquired(lock),
        Locked::Contended => PortLockOutcome::Contended,
        Locked::Unneeded => PortLockOutcome::LocalFilesystem,
    }
}

impl HttpStore {
    /// Create a run over `create`, the body its creation takes with no
    /// origin, stating `origin` at `placed` when there is one (decision
    /// 0183 ruling 4). A server that predates `placed` wrote nothing, so the
    /// run is created at `plain` with no origin recorded and is offered no
    /// session: the creation never fails for want of a place to record
    /// where it came from.
    fn create_from<Q: Serialize>(
        &self,
        plain: LogOp,
        placed: OriginOp,
        create: &Q,
        origin: Option<&str>,
    ) -> Result<(), StoreError> {
        let Some(origin) = origin else {
            return self.call(Op::Log(plain), create);
        };
        let req = FromReq {
            create,
            origin_host: origin.to_string(),
        };
        match self.call(Op::Origin(placed), &req) {
            Err(err) if unknown_to_server(&err) => self.call(Op::Log(plain), create),
            answered => answered,
        }
    }
}

impl EventLog for HttpStore {
    fn remote_log_id(&self) -> Result<Option<uuid::Uuid>, StoreError> {
        let id: Text<uuid::Uuid> = self.call(Op::Log(LogOp::Identity), &Empty {})?;
        Ok(Some(id.0))
    }

    fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
        let req = ManifestReq {
            run_id: run_id.to_string(),
            manifest: manifest.clone(),
        };
        self.call(Op::Log(LogOp::CreateRun), &req)
    }

    fn create_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let starter = RunStarter {
            lease: None,
            origin: None,
        };
        self.create_run_from(run_id, manifest, envelopes, starter)
    }

    fn create_run_with_events_fenced(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        claim: ClaimLease<'_>,
    ) -> Result<(), StoreError> {
        let starter = RunStarter {
            lease: Some(claim),
            origin: None,
        };
        self.create_run_from(run_id, manifest, envelopes, starter)
    }

    fn create_run_from(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        starter: RunStarter<'_>,
    ) -> Result<(), StoreError> {
        let RunStarter {
            lease: claim,
            origin,
        } = starter;
        let stream = stream(run_id, manifest, envelopes);
        let Some(claim) = claim else {
            let (plain, placed) = (LogOp::CreateRunWithEvents, OriginOp::CreateRunFrom);
            return self.create_from(plain, placed, &stream, origin);
        };
        let req = FencedCreateReq {
            stream,
            lease: lease(claim.entry, claim.worker, claim.generation),
        };
        let (plain, placed) = (
            LogOp::CreateRunWithEventsFenced,
            OriginOp::CreateRunFencedFrom,
        );
        self.create_from(plain, placed, &req, origin)
    }

    /// The origin the served log recorded. A server that predates the
    /// operation records none, so its answer is read as none: the run is
    /// offered no session, and nothing else about it fails.
    fn run_origin_host(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        match self.call(Op::Origin(OriginOp::RunOriginHost), &run(run_id)) {
            Err(err) if unknown_to_server(&err) => Ok(None),
            answered => answered,
        }
    }

    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let req = AppendReq {
            run_id: run_id.to_string(),
            head_seq: expected_head.0,
            head_hash: expected_head.1.to_string(),
            envelopes: envelopes.to_vec(),
            fence: self.fence_for(run_id),
        };
        self.call(Op::Log(LogOp::AppendEnvelopes), &req)
    }

    fn import_run_stream(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.call(
            Op::Log(LogOp::ImportRunStream),
            &stream(run_id, manifest, envelopes),
        )
    }

    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        self.call(Op::Log(LogOp::Head), &run(run_id))
    }

    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        let req = ReadReq {
            run_id: run_id.to_string(),
            from_seq,
        };
        self.call(Op::Log(LogOp::ReadStream), &req)
    }

    fn read_pending_cooldown_stream(
        &self,
        run_id: &str,
        abandoned_target: Option<u64>,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let req = PendingReadReq {
            run_id: run_id.to_string(),
            abandoned_target,
        };
        self.call(Op::Log(LogOp::ReadPendingCooldownStream), &req)
    }

    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        self.call(Op::Log(LogOp::Manifest), &run(run_id))
    }

    fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
        self.call(Op::Log(LogOp::RunMetadata), &run(run_id))
    }

    fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        self.call(Op::Log(LogOp::RunClaimLease), &run(run_id))
    }

    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        self.call(Op::Log(LogOp::ListRunIds), &Empty {})
    }
}

impl ProjectionStore for HttpStore {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let req = ApplyReq {
            run_id: run_id.to_string(),
            manifest: manifest.cloned(),
            envelopes: envelopes.to_vec(),
        };
        self.call(Op::Projection(ProjectionOp::ApplyEnvelopes), &req)
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.call(Op::Projection(ProjectionOp::ListRuns), &Empty {})
    }

    /// `None` from a server that does not know the operation: an older one
    /// answers 404, and the caller reads the runs' events as it did.
    fn kept_runs(&self, ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
        let listed = self.call(Op::Projection(ProjectionOp::KeptRuns), ask);
        listed.or_else(|refused| match unknown_to_server(&refused) {
            true => Ok(None),
            false => Err(refused),
        })
    }

    /// The server folds and keeps it, one run a request.
    fn catch_up_run(&self, run_id: &str) -> Result<Option<Kept>, StoreError> {
        let req = RunReq {
            run_id: run_id.to_string(),
        };
        self.call(Op::Projection(ProjectionOp::CatchUpRun), &req)
    }

    /// Rebuild over the served log in its projection transaction. A local log
    /// ships its verified runs whole; a remote log with a mismatched
    /// per-instance serving identity is refused.
    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        self.rebuild_with_lost_runs(log, &BTreeSet::new())
    }

    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        let RebuildCheck::LostRuns(runs) = check else {
            // The caller's closure cannot run inside a remote write transaction.
            return Err(CallbackCheckUnsupported.into());
        };
        self.rebuild_with_lost_runs(log, runs)
    }
}

fn shipped_runs(
    log: &dyn EventLog,
    mut check: RebuildCheck<'_>,
) -> Result<Vec<ShippedRun>, StoreError> {
    Ok(read_verified_log_checked(log, &mut check)?
        .into_iter()
        .map(|run| ShippedRun {
            run_id: run.run_id,
            manifest: run.manifest,
            metadata: run.metadata,
            events: run.events,
        })
        .collect())
}

/// Each candidate the server offered, in its order, judged by `judge`
/// until one is admitted.
fn judge_all(
    candidates: Vec<WireCandidate>,
    judge: Judge<'_>,
) -> Vec<(WireCandidate, WireJudgement)> {
    let mut judged = Vec::new();
    for wire in candidates {
        let owned = OwnedCandidate::from(wire.clone());
        let judgement = judge(&owned.candidate());
        let admitted = judgement == Judgement::Admit;
        judged.push((wire, judgement.into()));
        if admitted {
            break;
        }
    }
    judged
}

impl HttpStore {
    fn rebuild_with_lost_runs(
        &self,
        log: &dyn EventLog,
        runs: &BTreeSet<String>,
    ) -> Result<u64, StoreError> {
        self.with_lost_proofs(runs.iter().cloned().map(LockSubject::Run), || {
            let op = Op::Projection(ProjectionOp::RebuildFrom);
            if let Some(id) = super::served_log_id() {
                return self.call(op, &RebuildReq::Served { id: Text(id) });
            }
            let started = Instant::now();
            let mut previous = None;
            for _ in 0..REBUILD_ROUNDS {
                let Some(id) = log.remote_log_id()? else {
                    return self.ship_rebuild(op, log, RebuildCheck::LostRuns(runs));
                };
                if previous == Some(id) {
                    return Err(PortRefusal::DifferentLog.into_store());
                }
                match self.call(op, &RebuildReq::Served { id: Text(id) }) {
                    Err(err) if PortRefusal::DifferentLog.matches(&err) => previous = Some(id),
                    result => return result,
                }
            }
            Err(StoreError::Contended {
                operation: "rebuild_from",
                waited_ms: started.elapsed().as_millis(),
            })
        })
    }

    fn ship_rebuild(
        &self,
        op: Op,
        log: &dyn EventLog,
        check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        let runs = shipped_runs(log, check)?;
        self.call(op, &RebuildReq::Shipped { runs })
    }

    /// A judged claim over HTTP (decision 0156 ruling 4): the server
    /// offers the queue as a claim would read it, the client judges it,
    /// and the server claims only while what it offers inside the claim's
    /// own transaction is, entry for entry, what was judged. A queue that
    /// moved between the two is offered again, and one that moves under
    /// every round ends as [`StoreError::Contended`].
    /// One step on a claimed entry under its lease.
    pub(super) fn claim_step(&self, op: ClaimOp, step: StepReq) -> Result<(), StoreError> {
        self.call(Op::Claim(op), &step)
    }

    /// A claimed entry's link to its run, as `op` writes it.
    pub(super) fn link(&self, op: ClaimOp, step: StepReq, run_id: &str) -> Result<(), StoreError> {
        let req = LinkReq {
            step,
            run_id: run_id.to_string(),
        };
        self.call(Op::Claim(op), &req)
    }

    pub(super) fn claim_judged(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        let started = Instant::now();
        for _ in 0..CLAIM_ROUNDS {
            match self.claim_judged_once(ask, &mut *judge, &mut |_| Ok(())) {
                Err(err) if PortRefusal::OfferMoved.matches(&err) => {}
                result => return result,
            }
        }
        Err(StoreError::Contended {
            operation: "claim_next",
            waited_ms: started.elapsed().as_millis(),
        })
    }

    /// Screen once so callers composing claims can own the retry and keep
    /// their judge and check scoped to a single offer.
    pub(super) fn claim_judged_once(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
        check: ClaimCheck<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        let ask = AskReq::of(ask);
        let candidates: Vec<WireCandidate> =
            self.call(Op::Claim(ClaimOp::ClaimCandidates), &ask)?;
        if candidates.is_empty() {
            check(0)?;
            return Ok(ClaimOutcome::Empty);
        }
        let judged = judge_all(candidates, judge);
        check(judged.len() as u32)?;
        let reply: ClaimReply =
            self.call(Op::Claim(ClaimOp::ClaimNext), &ClaimReq { ask, judged })?;
        if reply.settled {
            Ok(reply.outcome.into())
        } else {
            Err(PortRefusal::OfferMoved.into_store())
        }
    }
}

/// The refusal of a probe hold, which no HTTP store takes: the one a
/// PostgreSQL store gives, so the probe is not dispatched.
pub(super) fn unstorable(hold: &brokkr_store::ProbeHold<'_>) -> StoreError {
    let unwritten = brokkr_store::UnwrittenHold {
        run_id: hold.run_id.to_string(),
        provider: hold.provider.to_string(),
        route: hold.route.to_string(),
    };
    StoreError::Queue(brokkr_store::QueueRefusal::ProbeHoldUnstorable(Box::new(
        unwritten,
    )))
}
