//! Locks over HTTP, each held for as long as its connection stands.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brokkr_store::ports::{
    CoordinationStore, EventLog, OwnedSqlitePorts, PortLock, PortLockOutcome, SessionPorts,
};
use brokkr_store::StoreError;

use super::locks::{acquired, contended, whole};
use super::proof::Request;
use super::{config, http_refusal};
use crate::lock_subject::LockSubject;
use crate::server::{http::Status, Server};
use crate::wire::WireError;
use crate::{HttpStore, HttpStoreError, Scope};

#[test]
fn for_journal_uses_real_run_lock_hook_and_refuses_lost_dispatch_lock() {
    use crate::{Ports, TokenDigests};

    struct HookBackend {
        local: super::Local,
        held: Mutex<Option<String>>,
        return_local: AtomicBool,
    }

    fn hook_ports(b: &HookBackend) -> Ports<'_> {
        Ports {
            event_log: &b.local.ports,
            projections: &b.local.ports,
            coordination: &b.local.ports,
        }
    }

    fn hook_run_lock(b: &HookBackend, run_id: &str) -> Result<PortLockOutcome, StoreError> {
        if b.return_local.load(Ordering::SeqCst) {
            return Ok(PortLockOutcome::LocalFilesystem);
        }
        let mut guard = b.held.lock().unwrap();
        if guard.as_deref() == Some(run_id) {
            return Ok(PortLockOutcome::Contended);
        }
        *guard = Some(run_id.to_owned());
        Ok(PortLockOutcome::Acquired(PortLock::new(|| {})))
    }

    let alive = Arc::new(AtomicBool::new(true));
    let check = Arc::clone(&alive);
    let dispatch_guard = PortLock::checked(|| {}, move || check.load(Ordering::SeqCst));
    let digests =
        TokenDigests::parse(&super::token(Scope::Worker).digest_line(Scope::Worker)).unwrap();
    let backend = HookBackend {
        local: super::Local::new(),
        held: Mutex::new(Some("pre-held".to_owned())),
        return_local: AtomicBool::new(false),
    };
    let server =
        Server::for_journal(backend, hook_ports, digests, dispatch_guard, hook_run_lock).unwrap();
    {
        let served = super::Served::serving(server, (), std::path::PathBuf::new(), None);
        let client = served.client(Scope::Worker);
        // A run already held outside the HTTP server must contend via the hook.
        assert!(contended(client.try_lock_run("pre-held").unwrap()));
        let run_lock = acquired(|| client.try_lock_run("r1").unwrap());
        assert!(contended(client.try_lock_run("r1").unwrap()));
        drop(run_lock);

        let lease = acquired(|| client.try_lock_dispatch().unwrap());
        assert!(contended(client.try_lock_dispatch().unwrap()));
        drop(lease);

        // Wait until the server releases the previous lease, then drop the
        // underlying dispatch guard session and confirm the server refuses
        // subsequent dispatch leases rather than assuming it still holds it.
        let lease2 = acquired(|| client.try_lock_dispatch().unwrap());
        drop(lease2);
        alive.store(false, Ordering::SeqCst);
        for _ in 0..2 {
            let err = client.try_lock_dispatch().unwrap_err();
            assert!(
                matches!(
                    http_refusal(&err),
                    Some(HttpStoreError::Status { status: 503, refusal, .. })
                        if refusal == "the server lost its journal dispatch lock"
                ),
                "{err:?}"
            );
        }
    }

    // `lock_from_backend` fails closed if a served backend returns LocalFilesystem.
    let err = crate::server::lock::lock_from_backend(
        LockSubject::Run("r".into()),
        Ok(PortLockOutcome::LocalFilesystem),
    )
    .err()
    .expect("LocalFilesystem must fail closed for served journals");
    assert!(err.to_string().contains("does not hold its own run locks"));
}

struct LivenessBackend {
    local: super::Local,
    run_alive: std::sync::Mutex<std::collections::BTreeMap<String, Arc<AtomicBool>>>,
    held: std::sync::Mutex<std::collections::BTreeMap<String, bool>>,
}

fn liveness_ports(b: &LivenessBackend) -> crate::Ports<'_> {
    crate::Ports {
        event_log: &b.local.ports,
        projections: &b.local.ports,
        coordination: &b.local.ports,
    }
}

fn liveness_run_lock(b: &LivenessBackend, run_id: &str) -> Result<PortLockOutcome, StoreError> {
    let mut held = b.held.lock().unwrap();
    if held.get(run_id).copied().unwrap_or(false) {
        return Ok(PortLockOutcome::Contended);
    }
    held.insert(run_id.to_owned(), true);
    let alive = Arc::clone(
        b.run_alive
            .lock()
            .unwrap()
            .entry(run_id.to_owned())
            .or_insert_with(|| Arc::new(AtomicBool::new(true))),
    );
    let release_alive = Arc::clone(&alive);
    Ok(PortLockOutcome::Acquired(PortLock::checked(
        move || release_alive.store(false, Ordering::SeqCst),
        move || alive.load(Ordering::SeqCst),
    )))
}

#[test]
fn live_dispatch_lease_and_run_lock_check_backend_liveness_by_subject() {
    use std::collections::BTreeMap;

    use brokkr_store::ports::{ClaimCandidate, ClaimRequest, Judgement};
    use brokkr_store::Generation;

    use crate::TokenDigests;

    let dispatch_alive = Arc::new(AtomicBool::new(true));
    let dispatch_check = Arc::clone(&dispatch_alive);
    let dispatch_guard = PortLock::checked(|| {}, move || dispatch_check.load(Ordering::SeqCst));
    let digests =
        TokenDigests::parse(&super::token(Scope::Worker).digest_line(Scope::Worker)).unwrap();
    let run_a_alive = Arc::new(AtomicBool::new(true));
    let run_b_alive = Arc::new(AtomicBool::new(true));
    let map = BTreeMap::from([
        ("run-a".to_owned(), Arc::clone(&run_a_alive)),
        ("run-b".to_owned(), Arc::clone(&run_b_alive)),
    ]);
    let backend = LivenessBackend {
        local: super::Local::new(),
        run_alive: Mutex::new(map),
        held: Mutex::new(BTreeMap::new()),
    };
    let server = Server::for_journal(
        backend,
        liveness_ports,
        digests,
        dispatch_guard,
        liveness_run_lock,
    )
    .unwrap();
    {
        let served = super::Served::serving(server, (), std::path::PathBuf::new(), None);
        let client = served.client(Scope::Worker);
        let dispatch_lease = acquired(|| client.try_lock_dispatch().unwrap());
        let run_a_lock = acquired(|| client.try_lock_run("run-a").unwrap());
        let run_b_lock = acquired(|| client.try_lock_run("run-b").unwrap());

        assert_eq!(client.dispatch_hold(1).unwrap(), Generation(1));
        client.create_run("run-b", &super::manifest("b")).unwrap();

        // Drop ONLY the server's dispatch guard while `dispatch_lease` stays OPEN.
        dispatch_alive.store(false, Ordering::SeqCst);
        let ask = ClaimRequest {
            worker: "w1",
            generation: Generation(1),
            now: "2026-12-13T12:00:00Z",
        };
        let err = client
            .claim_next(&ask, &mut |_: &ClaimCandidate<'_>| Judgement::Admit)
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err),
            Some(HttpStoreError::LockLost(_))
        ));
        let err2 = client.dispatch_hold(2).unwrap_err();
        assert!(matches!(
            http_refusal(&err2),
            Some(HttpStoreError::LockLost("dispatch-hold"))
        ));
        // Unrelated subjects still pass.
        assert_eq!(client.list_run_ids().unwrap(), vec!["run-b".to_owned()]);
        assert_eq!(client.head("run-b").unwrap().0, 0);

        // Drop ONLY run-a's backend lock while both run locks stay OPEN.
        run_a_alive.store(false, Ordering::SeqCst);
        let err_a = client
            .create_run("run-a", &super::manifest("a"))
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err_a),
            Some(HttpStoreError::LockLost("create-run"))
        ));
        assert_lost_run_a_subject_refusals(&client);
        assert_eq!(client.head("run-b").unwrap().0, 0);
        let err_still_open = client.try_lock_dispatch().unwrap_err();
        assert!(matches!(
            http_refusal(&err_still_open),
            Some(HttpStoreError::LockLost("dispatch"))
        ));

        drop(dispatch_lease);
        let err_new = client.try_lock_dispatch().unwrap_err();
        assert!(matches!(
            http_refusal(&err_new),
            Some(HttpStoreError::Status { status: 503, refusal, .. })
                if refusal == "the server lost its journal dispatch lock"
        ));

        drop((run_a_lock, run_b_lock));
    }
}

fn assert_lost_run_a_subject_refusals(client: &HttpStore) {
    let err = client.try_lock_run("run-a").unwrap_err();
    assert!(
        matches!(http_refusal(&err), Some(HttpStoreError::LockLost("run"))),
        "expected LockLost(run), got {err:?}"
    );
    // Under touch-only refusal (0156 R4), an empty SyncPending and an EndProbe
    // with None hold touch no runs and must not be refused by a lost run-a proof.
    assert_eq!(
        client
            .sync_pending_cooldowns(&mut |_, _| Ok(Vec::new()))
            .unwrap(),
        0
    );
    client
        .end_probe(None, true, time::OffsetDateTime::UNIX_EPOCH)
        .unwrap();
}

fn sample_cooldown_or_lift_body(op: crate::op::Op) -> Vec<u8> {
    use crate::body::{
        CommandReq, EffectReq, Empty, EndProbeReq, EnvelopesReq, GrantReq, MarkReq, NewGrantReq,
        RoundReq, SettleReq, SiteReq, WriterMarkReq, WriterReq,
    };
    use crate::op::{CooldownOp, LiftOp, Op};

    let run = || "r1".to_owned();
    let site = || SiteReq {
        run_id: run(),
        event_seq: 1,
        site: "s".to_owned(),
    };
    let epoch = time::OffsetDateTime::UNIX_EPOCH;
    match op {
        Op::Cooldown(CooldownOp::ApplyCooldowns | CooldownOp::ApplyCooldownsCounted) => {
            serde_json::to_vec(&EnvelopesReq {
                run_id: run(),
                envelopes: Vec::new(),
            })
            .unwrap()
        }
        Op::Cooldown(CooldownOp::MarkPending | CooldownOp::ClearPending) => {
            serde_json::to_vec(&MarkReq {
                run_id: run(),
                seq: 1,
            })
            .unwrap()
        }
        Op::Cooldown(CooldownOp::MarkPendingWriter) => serde_json::to_vec(&WriterMarkReq {
            mark: MarkReq {
                run_id: run(),
                seq: 1,
            },
            writer_id: "w".to_owned(),
        })
        .unwrap(),
        Op::Cooldown(CooldownOp::ClearPendingWriter) => serde_json::to_vec(&WriterReq {
            run_id: run(),
            writer_id: "w".to_owned(),
        })
        .unwrap(),
        Op::Cooldown(CooldownOp::AppendRound) => serde_json::to_vec(&RoundReq {
            site: site(),
            provider: "p".to_owned(),
            route: "rt".to_owned(),
            until_at: epoch,
            reason: "r".to_owned(),
            retry_after_seconds: None,
            rounds: 1,
            seconds: 1,
            held: None,
        })
        .unwrap(),
        Op::Cooldown(CooldownOp::EndProbe) => serde_json::to_vec(&EndProbeReq {
            answered: true,
            now: epoch,
        })
        .unwrap(),
        Op::Cooldown(CooldownOp::CooldownRounds | CooldownOp::CooldownHeldRounds) => {
            serde_json::to_vec(&site()).unwrap()
        }
        Op::Cooldown(CooldownOp::SettleProbeHolds) => serde_json::to_vec(&SettleReq {
            run_id: run(),
            settled: Vec::new(),
            now: epoch,
        })
        .unwrap(),
        Op::Lift(LiftOp::EffectLifts | LiftOp::LiftHighWater) => serde_json::to_vec(&EffectReq {
            run_id: run(),
            effect_id: "e1".to_owned(),
        })
        .unwrap(),
        Op::Lift(LiftOp::MarkLiftHandled | LiftOp::IsLiftHandled) => {
            serde_json::to_vec(&CommandReq {
                run_id: run(),
                command_id: "c1".to_owned(),
            })
            .unwrap()
        }
        Op::Lift(LiftOp::GrantLifts) => serde_json::to_vec(&GrantReq {
            grants: vec![NewGrantReq {
                command_id: "c1".to_owned(),
                run_id: run(),
                effect_id: "e1".to_owned(),
                site: "s".to_owned(),
                rounds: 1,
                probe: "p".to_owned(),
                provider: "pr".to_owned(),
                route: "rt".to_owned(),
                until_at: epoch,
                operator: "op".to_owned(),
                reason: "why".to_owned(),
            }],
            now: epoch,
        })
        .unwrap(),
        _ => serde_json::to_vec(&Empty {}).unwrap(),
    }
}

/// `create` as an origin operation carries it, from the host `h`.
fn sample_from_body<Q: serde::Serialize>(create: Q) -> Vec<u8> {
    let origin_host = "h".to_owned();
    serde_json::to_vec(&crate::body::FromReq {
        create,
        origin_host,
    })
    .unwrap()
}

fn sample_adoption(stream: crate::body::StreamReq) -> Vec<u8> {
    serde_json::to_vec(&crate::body::AdoptionReq {
        stream: crate::body::StreamReq {
            run_id: stream.run_id,
            manifest: stream.manifest.try_into().unwrap(),
            envelopes: stream.envelopes,
        },
        arrival: brokkr_store::Arrival {
            imported_at: "now".into(),
            imported_from: "r1.ndjson".into(),
        },
    })
    .unwrap()
}

fn sample_body_for(op: crate::op::Op) -> Vec<u8> {
    use crate::body::{
        AdoptReq, AppendReq, ApplyReq, FencedCreateReq, LeaseReq, LinkReq, ManifestReq,
        PendingReadReq, ReadReq, RunReq, SpawnReq, StepReq, StreamReq, SyncPendingReq,
        SyncPendingScope,
    };
    use crate::op::{ClaimOp, LockOp, LogOp, Op, OriginOp, ProjectionOp};

    let run = || "r1".to_owned();
    let stream = || StreamReq {
        run_id: run(),
        manifest: super::manifest("f"),
        envelopes: Vec::new(),
    };
    let lease = || LeaseReq {
        entry: 1,
        worker: "w".to_owned(),
        generation: 1,
    };
    let step = || StepReq {
        lease: lease(),
        reason: "r".into(),
    };
    match op {
        Op::Log(LogOp::CreateRun) => serde_json::to_vec(&ManifestReq {
            run_id: run(),
            manifest: super::manifest("f"),
        })
        .unwrap(),
        Op::Log(LogOp::AdoptRunStream) => sample_adoption(stream()),
        Op::Log(LogOp::CreateRunWithEvents | LogOp::ImportRunStream) => {
            serde_json::to_vec(&stream()).unwrap()
        }
        Op::Log(LogOp::CreateRunWithEventsFenced) => serde_json::to_vec(&FencedCreateReq {
            stream: stream(),
            lease: lease(),
        })
        .unwrap(),
        Op::Origin(OriginOp::CreateRunFrom) => sample_from_body(stream()),
        Op::Origin(OriginOp::CreateRunFencedFrom) => sample_from_body(FencedCreateReq {
            stream: stream(),
            lease: lease(),
        }),
        Op::Log(LogOp::AppendEnvelopes) => serde_json::to_vec(&AppendReq {
            run_id: run(),
            head_seq: 0,
            head_hash: "0".repeat(64),
            envelopes: Vec::new(),
            fence: None,
        })
        .unwrap(),
        Op::Log(
            LogOp::Head
            | LogOp::Manifest
            | LogOp::Arrival
            | LogOp::RunMetadata
            | LogOp::RunClaimLease,
        )
        | Op::Origin(OriginOp::RunOriginHost)
        | Op::Lock(LockOp::Run) => serde_json::to_vec(&RunReq { run_id: run() }).unwrap(),
        Op::Log(LogOp::ReadStream) => serde_json::to_vec(&ReadReq {
            run_id: run(),
            from_seq: 1,
        })
        .unwrap(),
        Op::Log(LogOp::ReadPendingCooldownStream) => serde_json::to_vec(&PendingReadReq {
            run_id: run(),
            abandoned_target: None,
        })
        .unwrap(),
        Op::Projection(ProjectionOp::ApplyEnvelopes) => serde_json::to_vec(&ApplyReq {
            run_id: run(),
            manifest: None,
            envelopes: Vec::new(),
        })
        .unwrap(),
        Op::Claim(ClaimOp::LinkPort | ClaimOp::ReconcileLink) => serde_json::to_vec(&LinkReq {
            step: step(),
            run_id: run(),
        })
        .unwrap(),
        Op::AdoptPort => serde_json::to_vec(&AdoptReq {
            step: step(),
            expected_lease: "1:w".to_owned(),
            pin: None,
        })
        .unwrap(),
        Op::SpawnPort => serde_json::to_vec(&SpawnReq {
            step: step(),
            pin: None,
        })
        .unwrap(),
        Op::SyncPending => serde_json::to_vec(&SyncPendingReq {
            scope: SyncPendingScope::All,
        })
        .unwrap(),
        _ => sample_cooldown_or_lift_body(op),
    }
}

fn expected_subject_flags(op: crate::op::Op) -> (bool, bool, bool, bool) {
    use crate::op::{
        ClaimOp, CooldownOp, EntryOp, LiftOp, LockOp, LogOp, Op, OriginOp, ProjectionOp,
    };
    match op {
        Op::Origin(OriginOp::CreateRunFrom | OriginOp::RunOriginHost)
        | Op::Log(
            LogOp::CreateRun
            | LogOp::CreateRunWithEvents
            | LogOp::AppendEnvelopes
            | LogOp::ImportRunStream
            | LogOp::AdoptRunStream
            | LogOp::Head
            | LogOp::ReadStream
            | LogOp::ReadPendingCooldownStream
            | LogOp::Manifest
            | LogOp::Arrival
            | LogOp::RunMetadata
            | LogOp::RunClaimLease,
        )
        | Op::Projection(ProjectionOp::ApplyEnvelopes)
        | Op::Cooldown(
            CooldownOp::CooldownRounds
            | CooldownOp::CooldownHeldRounds
            | CooldownOp::SettleProbeHolds,
        )
        | Op::Lift(
            LiftOp::EffectLifts
            | LiftOp::MarkLiftHandled
            | LiftOp::IsLiftHandled
            | LiftOp::GrantLifts,
        )
        | Op::Lock(LockOp::Run) => (false, false, true, false),
        Op::Log(LogOp::CreateRunWithEventsFenced)
        | Op::Origin(OriginOp::CreateRunFencedFrom)
        | Op::Claim(ClaimOp::LinkPort | ClaimOp::ReconcileLink) => (true, false, true, false),
        Op::Projection(ProjectionOp::RebuildFrom) => (false, false, true, true),
        Op::Claim(
            ClaimOp::ClaimCandidates
            | ClaimOp::ClaimNext
            | ClaimOp::DispatchHold
            | ClaimOp::ClaimLeaseStands
            | ClaimOp::ReclaimPort
            | ClaimOp::FailPort
            | ClaimOp::ReconcileReclaim,
        )
        | Op::AdoptPort
        | Op::SpawnPort
        | Op::Entry(EntryOp::Latch)
        | Op::Lock(LockOp::Dispatch) => (true, false, false, false),
        Op::Cooldown(
            CooldownOp::ApplyCooldowns
            | CooldownOp::ApplyCooldownsCounted
            | CooldownOp::MarkPending
            | CooldownOp::ClearPending
            | CooldownOp::MarkPendingWriter
            | CooldownOp::ClearPendingWriter
            | CooldownOp::AppendRound,
        ) => (false, true, true, false),

        Op::Lock(LockOp::CooldownAppend) => (false, true, false, false),
        Op::Log(
            LogOp::ListRunIds
            | LogOp::ListActiveRunIds
            | LogOp::FindRunByClaimLease
            | LogOp::Identity,
        )
        | Op::Projection(
            ProjectionOp::ListRuns | ProjectionOp::KeptRuns | ProjectionOp::CatchUpRun,
        )
        | Op::Claim(ClaimOp::DispatchHolder)
        | Op::Entry(
            EntryOp::Enqueue
            | EntryOp::ListQueue
            | EntryOp::ListActiveQueue
            | EntryOp::QueueEntry
            | EntryOp::Repin
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        )
        | Op::Cooldown(
            CooldownOp::ActiveCooldowns | CooldownOp::PendingRuns | CooldownOp::EndProbe,
        )
        | Op::SyncPending
        | Op::Lift(LiftOp::LiftHighWater) => (false, false, false, false),
    }
}

#[test]
fn lock_subjects_classify_every_operation_for_client_and_server() {
    use crate::lock_subject::subjects_of;
    use crate::op::Op;

    for op in Op::all() {
        let body = sample_body_for(op);
        let subjects = subjects_of(op, &body);
        let actual = (
            subjects.covers(&LockSubject::Dispatch),
            subjects.covers(&LockSubject::CooldownAppend),
            subjects.covers(&LockSubject::Run("r1".into())),
            subjects.covers(&LockSubject::Run("other".into())),
        );
        assert_eq!(
            actual,
            expected_subject_flags(op),
            "subject classification mismatch for {op:?}"
        );
    }
}

fn assert_subjectless_ok(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    proof: &crate::body::LockProof,
) {
    for path in ["/v1/event-log/list-run-ids", "/v1/lift/high-water"] {
        let (status, _) = whole(server.answer_proved(&super::proof::Request {
            path: path.into(),
            token: tok.clone(),
            locks: vec![proof],
            body: b"{}".to_vec(),
        }));
        assert_eq!(status, Status::Ok, "proof over-refused {path}");
    }
}

fn worker_server(ports: OwnedSqlitePorts) -> (Server<OwnedSqlitePorts>, Option<Vec<u8>>) {
    let server = Server::new(ports, config()).unwrap();
    (server, Some(super::secret(Scope::Worker).into_bytes()))
}

#[test]
fn server_answer_proof_verification_covers_unknown_unrelated_and_direct_dispatch_locks() {
    let local = super::Local::new();
    let (server, tok) = worker_server(local.ports);

    let alive = Arc::new(AtomicBool::new(true));
    let (disp_proof, disp_closed) = server.insert_checked_dispatch_for_test(Arc::clone(&alive));
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![&disp_proof],
        body: br#"{"pid":1}"#.to_vec(),
    }));
    assert_eq!(status, Status::Ok);
    assert!(!disp_closed.load(Ordering::SeqCst));

    alive.store(false, Ordering::SeqCst);
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![&disp_proof],
        body: br#"{"pid":2}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::lock_lost()
    );
    assert!(disp_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(&disp_proof));

    let (live_proof, _) = server.insert_checked_dispatch_for_test(Arc::new(AtomicBool::new(true)));
    assert_subjectless_ok(&server, &tok, &live_proof);

    // Lost and pre-restart proofs still carry their subjects.
    let unknown = crate::body::LockProof {
        subject: LockSubject::Dispatch,
        proof: crate::wire::Text(uuid::Uuid::new_v4()),
    };
    for proof in [&disp_proof, &unknown] {
        assert_subjectless_ok(&server, &tok, proof);
        for (path, body, expected) in [
            (
                "/v1/queue/dispatch-hold",
                br#"{"pid":3}"#.as_slice(),
                WireError::lock_lost(),
            ),
            (
                "/v1/event-log/head",
                br#"{"run_id":"run-b"}"#.as_slice(),
                StoreError::RunNotFound("run-b".into()).into(),
            ),
        ] {
            let (status, body) = whole(server.answer_proved(&Request {
                path: path.into(),
                token: tok.clone(),
                locks: vec![proof],
                body: body.to_vec(),
            }));
            assert_eq!(status, Status::Conflict);
            assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
        }
    }
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run".into(),
            token: tok,
            locks: vec![&unknown],
            body: serde_json::to_vec(&crate::body::ManifestReq {
                run_id: "unrelated-after-lost".into(),
                manifest: super::manifest("u"),
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Ok);
}

pub(super) struct DeadSessionLog(pub(super) Arc<AtomicBool>);

impl brokkr_store::ports::EventLog for DeadSessionLog {
    fn create_run(&self, _: &str, _: &serde_json::Value) -> Result<(), brokkr_store::StoreError> {
        self.0.store(false, Ordering::SeqCst);
        Err(brokkr_store::StoreError::LockLost)
    }
    fn create_run_with_events(
        &self,
        id: &str,
        manifest: &serde_json::Value,
        events: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        self.import_run_stream(id, manifest, events)
    }
    fn append_envelopes(
        &self,
        _: &str,
        _: (u64, &str),
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
    fn import_run_stream(
        &self,
        _: &str,
        _: &serde_json::Value,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
    fn head(&self, _: &str) -> Result<(u64, String), brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
    fn read_stream(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Vec<brokkr_core::envelope::EventEnvelope>, brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
    fn manifest(&self, _: &str) -> Result<serde_json::Value, brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
    fn run_metadata(
        &self,
        _: &str,
    ) -> Result<Option<brokkr_store::ports::RunMetadata>, brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
    fn list_run_ids(&self) -> Result<Vec<String>, brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
    }
}

#[test]
fn committed_write_is_not_misreported_and_session_lock_loss_commits_nothing() {
    let local = super::Local::new();
    let (server, tok) = worker_server(local.ports);

    let calls = Arc::new(AtomicUsize::new(0));
    let check_calls = Arc::clone(&calls);
    let (run_proof, _) = server
        .insert_checked_lock_for_test(LockSubject::Run("run-committed".into()), move || {
            check_calls.fetch_add(1, Ordering::SeqCst) == 0
        });
    let req_body = serde_json::to_vec(&crate::body::ManifestReq {
        run_id: "run-committed".into(),
        manifest: super::manifest("committed"),
    })
    .unwrap();
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/event-log/create-run".into(),
        token: tok.clone(),
        locks: vec![&run_proof],
        body: req_body,
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(status, Status::Ok);

    let alive = Arc::new(AtomicBool::new(true));
    let alive_check = Arc::clone(&alive);
    let session = SessionPorts {
        event_log: Some(Box::new(DeadSessionLog(Arc::clone(&alive)))),
        projections: None,
        coordination: None,
    };
    let (sess_proof, sess_closed) = server.insert_lock_for_test(
        LockSubject::Run("run-lost-session".into()),
        PortLock::with_session(|| {}, move || alive_check.load(Ordering::SeqCst), session),
    );
    let req_body = serde_json::to_vec(&crate::body::ManifestReq {
        run_id: "run-lost-session".into(),
        manifest: super::manifest("lost"),
    })
    .unwrap();
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/event-log/create-run".into(),
        token: tok.clone(),
        locks: vec![&sess_proof],
        body: req_body,
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::lock_lost()
    );
    assert!(sess_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(&sess_proof));
    let (check_status, check_body) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/head".into(),
            token: tok,
            locks: vec![],
            body: serde_json::to_vec(&crate::body::RunReq {
                run_id: "run-lost-session".into(),
            })
            .unwrap(),
        }),
    );
    assert_eq!(check_status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&check_body).unwrap(),
        WireError::from(brokkr_store::StoreError::RunNotFound(
            "run-lost-session".into()
        ))
    );
}

fn step_req_body(entry: i64, gen: i64, reason: &str) -> Vec<u8> {
    serde_json::to_vec(&crate::body::SpawnReq {
        step: crate::body::StepReq {
            lease: crate::body::LeaseReq {
                entry,
                worker: "w1".into(),
                generation: gen,
            },
            reason: reason.into(),
        },
        pin: None,
    })
    .unwrap()
}

fn seed_linked_entries(
    ports: &brokkr_store::ports::OwnedSqlitePorts,
) -> (
    brokkr_store::Generation,
    brokkr_store::EntryId,
    brokkr_store::EntryId,
) {
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, CoordinationStore, Judgement};
    use brokkr_store::NewEntry;

    ports.create_run("run-a", &super::manifest("a")).unwrap();
    ports.create_run("run-b", &super::manifest("b")).unwrap();
    let gen = ports.dispatch_hold(1).unwrap();
    let entry_a = ports
        .enqueue(
            &NewEntry {
                payload: "job-a",
                priority: 1,
                waits: &[],
            },
            "2026-12-13T00:00:00Z",
        )
        .unwrap();
    let entry_b = ports
        .enqueue(
            &NewEntry {
                payload: "job-b",
                priority: 1,
                waits: &[],
            },
            "2026-12-13T00:00:00Z",
        )
        .unwrap();
    let ask = ClaimRequest {
        worker: "w1",
        generation: gen,
        now: "2026-12-13T00:00:01Z",
    };
    for (entry, run_id) in [(entry_a, "run-a"), (entry_b, "run-b")] {
        let ClaimOutcome::Claimed(c) = ports.claim_next(&ask, &mut |_| Judgement::Admit).unwrap()
        else {
            panic!("expected entry claimed");
        };
        assert_eq!(c.id, entry);
        ports
            .queue_link_port(entry, "w1", gen, run_id, "link")
            .unwrap();
    }
    (gen, entry_a, entry_b)
}

#[test]
fn spawn_port_and_lift_high_water_scope_subjects_accurately_on_server() {
    let local = super::Local::new();
    let (gen, entry_a, entry_b) = seed_linked_entries(&local.ports);
    let (server, tok) = worker_server(local.ports);
    let (disp_proof, _) = server.insert_checked_dispatch_for_test(Arc::new(AtomicBool::new(true)));
    let (run_a_proof, _) =
        server.insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || false);

    let (status_b, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![&disp_proof, &run_a_proof],
        body: step_req_body(entry_b.0, gen.0, "spawn b"),
    }));
    assert_eq!(status_b, Status::Ok);

    let (status_hw, _) = whole(server.answer_proved(&Request {
        path: "/v1/lift/high-water".into(),
        token: tok.clone(),
        locks: vec![&run_a_proof],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status_hw, Status::Ok);

    let (status_a, body_a) = whole(server.answer_proved(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![&disp_proof, &run_a_proof],
        body: step_req_body(entry_a.0, gen.0, "spawn a"),
    }));
    assert_eq!(status_a, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body_a).unwrap(),
        WireError::lock_lost()
    );

    let (bad_status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![&disp_proof],
        body: b"{not-json".to_vec(),
    }));
    assert_eq!(bad_status, Status::BadRequest);

    let (unk_status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![&disp_proof],
        body: step_req_body(999, gen.0, "unknown"),
    }));
    assert_eq!(unk_status, Status::Conflict);

    let (enq_status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/queue/enqueue".into(),
            token: Some(super::secret(Scope::Admin).into_bytes()),
            locks: vec![],
            body: serde_json::to_vec(&crate::body::EnqueueReq {
                payload: "job-c".into(),
                priority: 1,
                waits: vec![],
                now: "2026-12-13T00:00:02Z".into(),
            })
            .unwrap(),
        }),
    );
    assert_eq!(enq_status, Status::Ok);
    let (unl_status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok,
        locks: vec![&disp_proof],
        body: step_req_body(3, gen.0, "unlinked"),
    }));
    assert_eq!(unl_status, Status::Conflict);
}

pub(super) fn sqlite_session_ports(
    dir: &tempfile::TempDir,
    prefix: &str,
    seed_run: Option<&str>,
) -> brokkr_store::ports::SessionPorts {
    let open = |name: &str| {
        OwnedSqlitePorts::new(brokkr_store::Store::open(&dir.path().join(name)).unwrap())
    };
    let proj = open(&format!("{prefix}-p.db"));
    if let Some(run_id) = seed_run {
        EventLog::create_run(&proj, run_id, &super::manifest("proj")).unwrap();
    }
    SessionPorts {
        event_log: Some(Box::new(open(&format!("{prefix}-l.db")))),
        projections: Some(Box::new(proj)),
        coordination: Some(Box::new(open(&format!("{prefix}-c.db")))),
    }
}

#[test]
fn server_routes_fenced_create_projection_and_cooldown_through_session_ports() {
    let base_dir = tempfile::tempdir().unwrap();
    let base_path = base_dir.path().join("forge.db");
    let base_ports = OwnedSqlitePorts::new(brokkr_store::Store::open(&base_path).unwrap());
    let server = Server::new(base_ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    let disp_dir = tempfile::tempdir().unwrap();
    let (disp_proof, _) = server.insert_lock_for_test(
        LockSubject::Dispatch,
        PortLock::with_session(
            || {},
            || true,
            sqlite_session_ports(&disp_dir, "disp", None),
        ),
    );
    let run_dir = tempfile::tempdir().unwrap();
    let (run_proof, _) = server.insert_lock_for_test(
        LockSubject::Run("run-s".into()),
        PortLock::with_session(
            || {},
            || true,
            sqlite_session_ports(&run_dir, "run", Some("run-s")),
        ),
    );

    let fenced_body = serde_json::to_vec(&crate::body::FencedCreateReq {
        stream: crate::body::StreamReq {
            run_id: "run-fenced".into(),
            manifest: super::manifest("fenced"),
            envelopes: vec![],
        },
        lease: crate::body::LeaseReq {
            entry: 1,
            worker: "w1".into(),
            generation: 1,
        },
    })
    .unwrap();
    let (fenced_status, _) = whole(server.answer_proved(&Request {
        path: "/v1/event-log/create-run-with-events-fenced".into(),
        token: tok.clone(),
        locks: vec![&disp_proof],
        body: fenced_body,
    }));
    assert_eq!(fenced_status, Status::Ok);
    let disp_ro = OwnedSqlitePorts::new(
        brokkr_store::Store::open_read_only(&disp_dir.path().join("disp-l.db")).unwrap(),
    );
    assert_eq!(EventLog::head(&disp_ro, "run-fenced").unwrap().0, 0);

    // Base event log did NOT receive `run-fenced`.
    let base_ro = OwnedSqlitePorts::new(brokkr_store::Store::open_read_only(&base_path).unwrap());
    assert!(matches!(
        EventLog::head(&base_ro, "run-fenced"),
        Err(brokkr_store::StoreError::RunNotFound(_))
    ));

    assert_origin_operations_ride_their_lock_sessions(
        &server,
        &tok,
        (&disp_proof, &run_proof),
        (&disp_dir, &run_dir),
        &base_ro,
    );
    assert_session_proj_and_coord_writes(
        &server, &tok, disp_proof, run_proof, &disp_dir, &run_dir, &base_ro,
    );

    assert_dead_coord_session_refuses_writes(&server, &tok, &base_ro);
}

/// The origin operations ride the lock session their siblings without an
/// origin ride (decision 0183 ruling 4): a fenced creation the dispatch
/// session's event log, an unfenced one and the read the run's.
fn assert_origin_operations_ride_their_lock_sessions(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    (disp_proof, run_proof): (&crate::body::LockProof, &crate::body::LockProof),
    (disp_dir, run_dir): (&tempfile::TempDir, &tempfile::TempDir),
    base_ro: &brokkr_store::ports::OwnedSqlitePorts,
) {
    use crate::body::{FencedCreateReq, FromReq, LeaseReq, RunReq, StreamReq};

    let stream = |run: &str| StreamReq {
        run_id: run.into(),
        manifest: super::manifest("origin"),
        envelopes: vec![],
    };
    let session_log = |dir: &tempfile::TempDir, name: &str| {
        OwnedSqlitePorts::new(brokkr_store::Store::open_read_only(&dir.path().join(name)).unwrap())
    };
    let fenced = FromReq {
        create: FencedCreateReq {
            stream: stream("run-fenced-from"),
            lease: LeaseReq {
                entry: 1,
                worker: "w1".into(),
                generation: 1,
            },
        },
        origin_host: "host-f".to_owned(),
    };
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/event-log/create-run-fenced-from".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: serde_json::to_vec(&fenced).unwrap(),
    }));
    assert_eq!(status, Status::Ok);
    assert_eq!(
        EventLog::run_origin_host(&session_log(disp_dir, "disp-l.db"), "run-fenced-from").unwrap(),
        Some("host-f".to_string())
    );

    let unfenced = FromReq {
        create: stream("run-s"),
        origin_host: "host-s".to_owned(),
    };
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/event-log/create-run-from".into(),
        token: tok.clone(),
        locks: vec![run_proof],
        body: serde_json::to_vec(&unfenced).unwrap(),
    }));
    assert_eq!(status, Status::Ok);
    assert_eq!(
        EventLog::run_origin_host(&session_log(run_dir, "run-l.db"), "run-s").unwrap(),
        Some("host-s".to_string())
    );

    let (status, body) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/run-origin-host".into(),
            token: tok.clone(),
            locks: vec![run_proof],
            body: serde_json::to_vec(&RunReq {
                run_id: "run-s".into(),
            })
            .unwrap(),
        }),
    );
    assert_eq!((status, body.as_str()), (Status::Ok, r#""host-s""#));

    // The base event log received neither run.
    for run in ["run-fenced-from", "run-s"] {
        assert!(matches!(
            EventLog::run_origin_host(base_ro, run),
            Err(brokkr_store::StoreError::RunNotFound(_))
        ));
    }
}

fn assert_dead_coord_session_refuses_writes(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    base_ro: &brokkr_store::ports::OwnedSqlitePorts,
) {
    let (dead_run_proof, dead_run_closed) =
        server.insert_lock_for_test(LockSubject::Run("run-dead-c".into()), dead_coord_lock());
    let (status, body) = whole(
        server.answer_proved(&Request {
            path: "/v1/cooldown/mark-pending".into(),
            token: tok.clone(),
            locks: vec![&dead_run_proof],
            body: serde_json::to_vec(&crate::body::MarkReq {
                run_id: "run-dead-c".into(),
                seq: 1,
            })
            .unwrap(),
        }),
    );
    assert_lost_reply(status, &body);
    assert!(dead_run_closed.load(Ordering::SeqCst));
    assert!(CoordinationStore::pending_cooldown_runs(&base_ro)
        .unwrap()
        .is_empty());

    let (dead_disp_proof, dead_disp_closed) =
        server.insert_lock_for_test(LockSubject::Dispatch, dead_coord_lock());
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![&dead_disp_proof],
        body: br#"{"pid":9}"#.to_vec(),
    }));
    assert_lost_reply(status, &body);
    assert!(dead_disp_closed.load(Ordering::SeqCst));
    assert_eq!(CoordinationStore::dispatch_holder(&base_ro).unwrap(), None);
}

fn assert_session_proj_and_coord_writes(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    disp_proof: crate::body::LockProof,
    run_proof: crate::body::LockProof,
    disp_dir: &tempfile::TempDir,
    run_dir: &tempfile::TempDir,
    base_ro: &brokkr_store::ports::OwnedSqlitePorts,
) {
    use brokkr_store::ports::ProjectionStore;

    let (proj_status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/projection/apply-envelopes".into(),
            token: tok.clone(),
            locks: vec![&disp_proof, &run_proof],
            body: serde_json::to_vec(&crate::body::ApplyReq {
                run_id: "run-s".into(),
                manifest: Some(super::manifest("proj")),
                envelopes: vec![],
            })
            .unwrap(),
        }),
    );
    assert_eq!(proj_status, Status::Ok);
    let run_p_ro = OwnedSqlitePorts::new(
        brokkr_store::Store::open_read_only(&run_dir.path().join("run-p.db")).unwrap(),
    );
    assert_eq!(ProjectionStore::list_runs(&run_p_ro).unwrap().len(), 1);
    assert!(ProjectionStore::list_runs(base_ro).unwrap().is_empty());

    let (mark_status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/cooldown/mark-pending".into(),
            token: tok.clone(),
            locks: vec![&disp_proof, &run_proof],
            body: serde_json::to_vec(&crate::body::MarkReq {
                run_id: "run-s".into(),
                seq: 1,
            })
            .unwrap(),
        }),
    );
    assert_eq!(mark_status, Status::Ok);
    let run_c_ro = OwnedSqlitePorts::new(
        brokkr_store::Store::open_read_only(&run_dir.path().join("run-c.db")).unwrap(),
    );
    assert_eq!(
        CoordinationStore::pending_cooldown_runs(&run_c_ro).unwrap(),
        vec![("run-s".to_string(), 1)]
    );
    assert!(CoordinationStore::pending_cooldown_runs(base_ro)
        .unwrap()
        .is_empty());

    let (hold_status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![&disp_proof],
        body: br#"{"pid":7}"#.to_vec(),
    }));
    assert_eq!(hold_status, Status::Ok);
    let disp_c_ro = OwnedSqlitePorts::new(
        brokkr_store::Store::open_read_only(&disp_dir.path().join("disp-c.db")).unwrap(),
    );
    assert_eq!(
        CoordinationStore::dispatch_holder(&disp_c_ro)
            .unwrap()
            .map(|(_, pid, _)| pid),
        Some(7)
    );
    assert_eq!(CoordinationStore::dispatch_holder(base_ro).unwrap(), None);
}

fn dead_coord_lock() -> PortLock {
    let dead_coord_alive = Arc::new(AtomicBool::new(true));
    let dead_coord_check = Arc::clone(&dead_coord_alive);
    PortLock::with_session(
        || {},
        move || dead_coord_check.load(Ordering::SeqCst),
        brokkr_store::ports::SessionPorts {
            event_log: None,
            projections: None,
            coordination: Some(Box::new(super::locks_session::FaultCoord::lock_lost(
                dead_coord_alive,
            ))),
        },
    )
}

fn assert_lost_reply(status: Status, body: &str) {
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(body).unwrap(),
        WireError::lock_lost()
    );
}
