//! Locks over HTTP, each held for as long as its connection stands.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{CoordinationStore, EventLog, PortLock, PortLockOutcome};
use brokkr_store::StoreError;

use super::{config, http_refusal, Served};
use crate::lock_subject::LockSubject;
use crate::server::http::Status;
use crate::server::lock::{appending, outcome};
use crate::server::{Leases, Reply};
use crate::{HttpStore, HttpStoreError, Scope};

/// Ask `ask` until it acquires, within five seconds.
fn acquired(ask: impl Fn() -> PortLockOutcome) -> PortLock {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match ask() {
            PortLockOutcome::Acquired(lock) => return lock,
            _ if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => panic!("the lock was never released"),
        }
    }
}

fn contended(outcome: PortLockOutcome) -> bool {
    matches!(outcome, PortLockOutcome::Contended)
}

#[test]
fn a_run_lock_is_held_until_its_holder_drops_it() {
    let served = Served::start();
    let (one, two) = (served.client(Scope::Worker), served.client(Scope::Worker));
    let held = acquired(|| one.try_lock_run("run-l").unwrap());
    assert!(contended(two.try_lock_run("run-l").unwrap()));
    let other = acquired(|| two.try_lock_run("run-m").unwrap());
    drop(held);
    let again = acquired(|| two.try_lock_run("run-l").unwrap());
    assert!(contended(one.try_lock_run("run-l").unwrap()));
    drop((other, again));
}

#[test]
fn the_dispatch_lock_is_held_until_its_holder_drops_it() {
    let served = Served::split();
    let (one, two) = (served.client(Scope::Worker), served.client(Scope::Worker));
    let held = acquired(|| one.try_lock_dispatch().unwrap());
    assert!(contended(two.try_lock_dispatch().unwrap()));
    drop(held);
    drop(acquired(|| two.try_lock_dispatch().unwrap()));
}

#[test]
fn a_cool_down_append_lock_is_the_backends_and_held_by_its_connection() {
    let served = Served::start();
    let client = served.client(Scope::Worker);
    let lock = client.lock_cooldown_append().unwrap();
    assert!(lock.is_some());
    drop(lock);
    assert!(client.lock_cooldown_append().unwrap().is_some());
}

#[test]
fn a_lock_needs_a_worker_token() {
    let served = Served::start();
    let err = served
        .client(Scope::Read)
        .try_lock_run("run-l")
        .unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Forbidden("run"))
    ));
}

#[test]
fn a_server_serving_all_its_connections_answers_busy() {
    let mut bounded = config();
    bounded.connections_max = 1;
    let served = Served::with(bounded);
    let client = served.client(Scope::Worker);
    let held = acquired(|| client.try_lock_run("run-l").unwrap());
    let err = client.list_run_ids().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Status { status: 503, refusal, .. })
            if refusal == "the store is serving all the connections it may"
    ));
    drop(held);
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.list_run_ids().is_err() {
        assert!(
            Instant::now() < deadline,
            "the held connection never closed"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn whole(reply: Reply) -> (Status, String) {
    match reply {
        Reply::Whole(status, body) => (status, String::from_utf8(body).unwrap()),
        Reply::Held(_) => panic!("a held reply"),
    }
}

#[test]
fn a_backends_own_lock_is_held_and_its_contention_answered() {
    let leases = Leases::default();
    let released = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&released);
    let lock = PortLock::new(move || flag.store(true, Ordering::SeqCst));
    let reply = outcome(
        &leases,
        Ok(PortLockOutcome::Acquired(lock)),
        LockSubject::Run("a".into()),
        "run:a".into(),
    )
    .unwrap();
    assert!(matches!(reply, Reply::Held(_)));
    drop(reply);
    assert!(released.load(Ordering::SeqCst));
    let reply = outcome(
        &leases,
        Ok(PortLockOutcome::Contended),
        LockSubject::Run("a".into()),
        "run:a".into(),
    )
    .unwrap();
    assert_eq!(whole(reply), (Status::Ok, "\"contended\"".to_string()));
    let err = outcome(
        &leases,
        Err(StoreError::RunNotFound("a".into())),
        LockSubject::Run("a".into()),
        "run:a".into(),
    );
    assert!(matches!(err, Err(StoreError::RunNotFound(_))));
    assert_eq!(
        whole(appending(None).unwrap()),
        (Status::Ok, "\"unneeded\"".to_string())
    );
}

#[test]
fn a_store_unreachable_for_a_lock_is_a_transport_refusal() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let url = format!("http://127.0.0.1:{port}");
    let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let err = client.try_lock_dispatch().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Transport { op: "dispatch", .. })
    ));
}

#[test]
fn a_disconnected_holder_is_fenced_out_after_a_peer_takes_the_lock() {
    let (control, connected) = std::sync::mpsc::channel();
    let served = Served::split_first(Some(Box::new(move |server, stream| {
        control.send(stream.try_clone().unwrap()).unwrap();
        server.connection(stream);
    })));
    let one = served.client(Scope::Worker);
    let held = acquired(|| one.try_lock_run("run-l").unwrap());
    let control = connected.recv().unwrap();
    control.shutdown(std::net::Shutdown::Both).unwrap();
    let two = served.client(Scope::Worker);
    let peer = acquired(|| two.try_lock_run("run-l").unwrap());
    let err = one
        .clone()
        .create_run("run-l", &super::manifest("f"))
        .unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::LockLost("create-run"))
    ));
    drop(held);
    assert_eq!(one.list_run_ids().unwrap(), Vec::<String>::new());
    drop(peer);
}

#[test]
fn for_journal_uses_real_run_lock_hook_and_refuses_lost_dispatch_lock() {
    use std::net::TcpListener;
    use std::sync::Mutex;

    use crate::{Ports, Server, TokenDigests};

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
    let server = Server::for_journal(backend, hook_ports, digests, dispatch_guard, hook_run_lock);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let stop = Arc::new(AtomicBool::new(false));

    struct StopOnDrop<'a>(&'a AtomicBool);
    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    thread::scope(|scope| {
        let stop_ref = &stop;
        let server_ref = &server;
        let listener_ref = &listener;
        scope.spawn(move || server_ref.serve(listener_ref, stop_ref));
        let _stop_guard = StopOnDrop(&stop);

        let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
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

        stop.store(true, Ordering::SeqCst);
    });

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

struct StopOnDrop<'a>(&'a AtomicBool);
impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn live_dispatch_lease_and_run_lock_check_backend_liveness_by_subject() {
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::Mutex;

    use brokkr_store::ports::{ClaimCandidate, ClaimRequest, Judgement};
    use brokkr_store::Generation;

    use crate::{Server, TokenDigests};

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
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let stop = Arc::new(AtomicBool::new(false));

    thread::scope(|scope| {
        scope.spawn(|| server.serve(&listener, &stop));
        let _stop_guard = StopOnDrop(&stop);

        let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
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
        stop.store(true, Ordering::SeqCst);
    });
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

fn sample_body_for(op: crate::op::Op) -> Vec<u8> {
    use crate::body::{
        AdoptReq, AppendReq, ApplyReq, FencedCreateReq, LeaseReq, LinkReq, ManifestReq,
        PendingReadReq, ReadReq, RunReq, SpawnReq, StepReq, StreamReq, SyncPendingReq,
        SyncPendingScope,
    };
    use crate::op::{ClaimOp, CooldownOp, LockOp, LogOp, Op, ProjectionOp};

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
    match op {
        Op::Log(LogOp::CreateRun) => serde_json::to_vec(&ManifestReq {
            run_id: run(),
            manifest: super::manifest("f"),
        })
        .unwrap(),
        Op::Log(LogOp::CreateRunWithEvents | LogOp::ImportRunStream) => {
            serde_json::to_vec(&stream()).unwrap()
        }
        Op::Log(LogOp::CreateRunWithEventsFenced) => serde_json::to_vec(&FencedCreateReq {
            stream: stream(),
            lease: lease(),
        })
        .unwrap(),
        Op::Log(LogOp::AppendEnvelopes) => serde_json::to_vec(&AppendReq {
            run_id: run(),
            head_seq: 0,
            head_hash: "0".repeat(64),
            envelopes: Vec::new(),
            fence: None,
        })
        .unwrap(),
        Op::Log(LogOp::Head | LogOp::Manifest | LogOp::RunMetadata | LogOp::RunClaimLease)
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
            step: StepReq {
                lease: lease(),
                reason: "r".to_owned(),
            },
            run_id: run(),
        })
        .unwrap(),
        Op::Claim(ClaimOp::AdoptPort) => serde_json::to_vec(&AdoptReq {
            step: StepReq {
                lease: lease(),
                reason: "r".to_owned(),
            },
            expected_lease: "1:w".to_owned(),
            pin: None,
        })
        .unwrap(),
        Op::Claim(ClaimOp::SpawnPort) => serde_json::to_vec(&SpawnReq {
            step: StepReq {
                lease: lease(),
                reason: "r".to_owned(),
            },
            pin: None,
        })
        .unwrap(),
        Op::Cooldown(CooldownOp::SyncPending) => serde_json::to_vec(&SyncPendingReq {
            scope: SyncPendingScope::All,
        })
        .unwrap(),
        _ => sample_cooldown_or_lift_body(op),
    }
}

fn expected_subject_flags(op: crate::op::Op) -> (bool, bool, bool, bool) {
    use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LockOp, LogOp, Op, ProjectionOp};
    match op {
        Op::Log(
            LogOp::CreateRun
            | LogOp::CreateRunWithEvents
            | LogOp::AppendEnvelopes
            | LogOp::ImportRunStream
            | LogOp::Head
            | LogOp::ReadStream
            | LogOp::ReadPendingCooldownStream
            | LogOp::Manifest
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
        | Op::Claim(ClaimOp::LinkPort | ClaimOp::ReconcileLink) => (true, false, true, false),
        Op::Projection(ProjectionOp::RebuildFrom) => (false, false, true, true),
        Op::Claim(
            ClaimOp::ClaimCandidates
            | ClaimOp::ClaimNext
            | ClaimOp::DispatchHold
            | ClaimOp::ClaimLeaseStands
            | ClaimOp::ReclaimPort
            | ClaimOp::FailPort
            | ClaimOp::ReconcileReclaim
            | ClaimOp::AdoptPort
            | ClaimOp::SpawnPort,
        )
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
        Op::Log(LogOp::ListRunIds | LogOp::Identity)
        | Op::Projection(ProjectionOp::ListRuns)
        | Op::Claim(ClaimOp::DispatchHolder)
        | Op::Entry(
            EntryOp::Enqueue
            | EntryOp::ListQueue
            | EntryOp::QueueEntry
            | EntryOp::Repin
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        )
        | Op::Cooldown(
            CooldownOp::ActiveCooldowns
            | CooldownOp::PendingRuns
            | CooldownOp::SyncPending
            | CooldownOp::EndProbe,
        )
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
    proof: uuid::Uuid,
) {
    for path in ["/v1/event-log/list-run-ids", "/v1/lift/high-water"] {
        let (status, _) = whole(server.answer(&crate::server::http::Request {
            path: path.into(),
            token: tok.clone(),
            locks: vec![proof],
            body: b"{}".to_vec(),
        }));
        assert_eq!(status, Status::Ok, "proof over-refused {path}");
    }
}

#[test]
fn server_answer_proof_verification_covers_unknown_unrelated_and_direct_dispatch_locks() {
    use crate::server::http::{Request, Status};
    use crate::server::Server;
    use crate::wire::WireError;

    let local = super::Local::new();
    let server = Server::new(local.ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    let alive = Arc::new(AtomicBool::new(true));
    let (disp_proof, disp_closed) = server.insert_checked_dispatch_for_test(Arc::clone(&alive));
    let (status, _) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: br#"{"pid":1}"#.to_vec(),
    }));
    assert_eq!(status, Status::Ok);
    assert!(!disp_closed.load(Ordering::SeqCst));

    alive.store(false, Ordering::SeqCst);
    let (status, body) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: br#"{"pid":2}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::LockLost
    );
    assert!(disp_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(disp_proof));

    let (status, _) = whole(server.answer(&Request {
        path: "/v1/event-log/list-run-ids".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status, Status::Ok);

    // Under touch-only refusal (0156 R4), unknown or evicted proofs must NOT
    // refuse subject-less operations (`ListRunIds`, `LiftHighWater`), while
    // still failing closed on any subject-bearing operation (`DispatchHold`,
    // `CreateRun`).
    let unknown = uuid::Uuid::new_v4();
    assert_subjectless_ok(&server, &tok, unknown);
    let (status, body) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![unknown],
        body: br#"{"pid":3}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::LockLost
    );

    let live = Arc::new(AtomicBool::new(true));
    let (live_proof, _) = server.insert_checked_dispatch_for_test(live);
    let (status, _) = whole(server.answer(&Request {
        path: "/v1/event-log/list-run-ids".into(),
        token: tok.clone(),
        locks: vec![live_proof],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status, Status::Ok);

    // Evicting `disp_proof` past capacity still allows subject-less ops, while
    // failing closed on subject-bearing ops; the newest lost dispatch proof
    // within capacity still allows unrelated subjects (like `create-run`).
    let recent_lost = server.fill_lost_locks_for_test();
    assert_subjectless_ok(&server, &tok, disp_proof);
    let (status, body) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: br#"{"pid":4}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::LockLost
    );
    for (proof, expected) in [
        (disp_proof, WireError::LockLost),
        (recent_lost, WireError::RunNotFound("run-b".into())),
    ] {
        let (status, body) = whole(server.answer(&Request {
            path: "/v1/event-log/head".into(),
            token: tok.clone(),
            locks: vec![proof],
            body: br#"{"run_id":"run-b"}"#.to_vec(),
        }));
        assert_eq!(status, Status::Conflict);
        assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
    }
    let (status, _) = whole(
        server.answer(&Request {
            path: "/v1/event-log/create-run".into(),
            token: tok,
            locks: vec![recent_lost],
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
        _: &str,
        _: &serde_json::Value,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), brokkr_store::StoreError> {
        Err(brokkr_store::StoreError::LockLost)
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
    use std::sync::atomic::AtomicUsize;

    use brokkr_store::ports::{PortLock, SessionPorts};

    use crate::server::http::{Request, Status};
    use crate::server::Server;
    use crate::wire::WireError;

    let local = super::Local::new();
    let server = Server::new(local.ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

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
    let (status, _) = whole(server.answer(&Request {
        path: "/v1/event-log/create-run".into(),
        token: tok.clone(),
        locks: vec![run_proof],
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
    let (status, body) = whole(server.answer(&Request {
        path: "/v1/event-log/create-run".into(),
        token: tok.clone(),
        locks: vec![sess_proof],
        body: req_body,
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::LockLost
    );
    assert!(sess_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(sess_proof));
    let (check_status, check_body) = whole(
        server.answer(&Request {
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
        WireError::RunNotFound("run-lost-session".into())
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
    use crate::server::http::{Request, Status};
    use crate::server::Server;
    use crate::wire::WireError;

    let local = super::Local::new();
    let (gen, entry_a, entry_b) = seed_linked_entries(&local.ports);
    let server = Server::new(local.ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());
    let (disp_proof, _) = server.insert_checked_dispatch_for_test(Arc::new(AtomicBool::new(true)));
    let (run_a_proof, _) =
        server.insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || false);

    let (status_b, _) = whole(server.answer(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![disp_proof, run_a_proof],
        body: step_req_body(entry_b.0, gen.0, "spawn b"),
    }));
    assert_eq!(status_b, Status::Ok);

    let (status_hw, _) = whole(server.answer(&Request {
        path: "/v1/lift/high-water".into(),
        token: tok.clone(),
        locks: vec![run_a_proof],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status_hw, Status::Ok);

    let (status_a, body_a) = whole(server.answer(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![disp_proof, run_a_proof],
        body: step_req_body(entry_a.0, gen.0, "spawn a"),
    }));
    assert_eq!(status_a, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body_a).unwrap(),
        WireError::LockLost
    );

    let (bad_status, _) = whole(server.answer(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: b"{not-json".to_vec(),
    }));
    assert_eq!(bad_status, Status::BadRequest);

    let (unk_status, _) = whole(server.answer(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: step_req_body(999, gen.0, "unknown"),
    }));
    assert_eq!(unk_status, Status::Conflict);

    let (enq_status, _) = whole(
        server.answer(&Request {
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
    let (unl_status, _) = whole(server.answer(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: tok,
        locks: vec![disp_proof],
        body: step_req_body(3, gen.0, "unlinked"),
    }));
    assert_eq!(unl_status, Status::Conflict);
}

pub(super) fn sqlite_session_ports(
    dir: &tempfile::TempDir,
    prefix: &str,
    seed_run: Option<&str>,
) -> brokkr_store::ports::SessionPorts {
    use brokkr_store::ports::{EventLog, OwnedSqlitePorts, SessionPorts};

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
    use brokkr_store::ports::{EventLog, OwnedSqlitePorts, PortLock};

    use crate::server::http::{Request, Status};
    use crate::server::Server;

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
    let (fenced_status, _) = whole(server.answer(&Request {
        path: "/v1/event-log/create-run-with-events-fenced".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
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

    assert_session_proj_and_coord_writes(
        &server, &tok, disp_proof, run_proof, &disp_dir, &run_dir, &base_ro,
    );

    assert_dead_coord_session_refuses_writes(&server, &tok, &base_ro);
}

fn assert_dead_coord_session_refuses_writes(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    base_ro: &brokkr_store::ports::OwnedSqlitePorts,
) {
    use crate::server::http::{Request, Status};

    let dead_coord_alive = Arc::new(AtomicBool::new(true));
    let dead_coord_check = Arc::clone(&dead_coord_alive);
    let (dead_run_proof, dead_run_closed) = server.insert_lock_for_test(
        LockSubject::Run("run-dead-c".into()),
        PortLock::with_session(
            || {},
            move || dead_coord_check.load(Ordering::SeqCst),
            brokkr_store::ports::SessionPorts {
                event_log: None,
                projections: None,
                coordination: Some(Box::new(super::locks_session::FaultCoord::lock_lost(
                    Arc::clone(&dead_coord_alive),
                ))),
            },
        ),
    );
    let (status, body) = whole(
        server.answer(&Request {
            path: "/v1/cooldown/mark-pending".into(),
            token: tok.clone(),
            locks: vec![dead_run_proof],
            body: serde_json::to_vec(&crate::body::MarkReq {
                run_id: "run-dead-c".into(),
                seq: 1,
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<crate::wire::WireError>(&body).unwrap(),
        crate::wire::WireError::LockLost
    );
    assert!(dead_run_closed.load(Ordering::SeqCst));
    assert!(CoordinationStore::pending_cooldown_runs(&base_ro)
        .unwrap()
        .is_empty());

    let dead_disp_alive = Arc::new(AtomicBool::new(true));
    let dead_disp_check = Arc::clone(&dead_disp_alive);
    let (dead_disp_proof, dead_disp_closed) = server.insert_lock_for_test(
        LockSubject::Dispatch,
        PortLock::with_session(
            || {},
            move || dead_disp_check.load(Ordering::SeqCst),
            brokkr_store::ports::SessionPorts {
                event_log: None,
                projections: None,
                coordination: Some(Box::new(super::locks_session::FaultCoord::lock_lost(
                    Arc::clone(&dead_disp_alive),
                ))),
            },
        ),
    );
    let (status, body) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![dead_disp_proof],
        body: br#"{"pid":9}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<crate::wire::WireError>(&body).unwrap(),
        crate::wire::WireError::LockLost
    );
    assert!(dead_disp_closed.load(Ordering::SeqCst));
    assert_eq!(CoordinationStore::dispatch_holder(&base_ro).unwrap(), None);
}

fn assert_session_proj_and_coord_writes(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    disp_proof: uuid::Uuid,
    run_proof: uuid::Uuid,
    disp_dir: &tempfile::TempDir,
    run_dir: &tempfile::TempDir,
    base_ro: &brokkr_store::ports::OwnedSqlitePorts,
) {
    use crate::server::http::{Request, Status};
    use brokkr_store::ports::{OwnedSqlitePorts, ProjectionStore};

    let (proj_status, _) = whole(
        server.answer(&Request {
            path: "/v1/projection/apply-envelopes".into(),
            token: tok.clone(),
            locks: vec![disp_proof, run_proof],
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
        server.answer(&Request {
            path: "/v1/cooldown/mark-pending".into(),
            token: tok.clone(),
            locks: vec![disp_proof, run_proof],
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

    let (hold_status, _) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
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
