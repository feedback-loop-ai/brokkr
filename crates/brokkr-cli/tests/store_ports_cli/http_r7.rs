//! End-to-end HTTP + PostgreSQL + served `fs:` tests for round 7 (`#1463`):
//! High 1 (PG LinkPort race between resolution and AdoptPort/SpawnPort),
//! High 4 (served `fs:` fenced create with dispatch sidecars removed at `.create.lock`),
//! and Low (`RunLockHeld` / `MultipleRunSessions` over PG HTTP).

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use brokkr_store::ports::{
    ClaimLease, ClaimOutcome, ClaimRequest, CoordinationStore, DynJournal, EventLog, FsEventLog,
    Judgement, OwnedSqlitePorts, PortLock, PortLockOutcome, ProjectionStore,
    SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{NewEntry, QueueRefusal, StoreError};
use brokkr_store_http::{
    HttpStore, HttpStoreError, Ports, Scope, Server, ServerConfig, Token, TokenDigests,
};
use brokkr_store_pg::PgStore;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::start_mock_pg;

const WORKER: &str = "r7-worker-token-value";
const ADMIN: &str = "r7-admin-token-value";

struct StartedServer {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl StartedServer {
    fn start<B: Send + 'static>(server: Server<B>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            server.serve(&listener, &stopping);
        });
        Self {
            url: format!("http://127.0.0.1:{}", addr.port()),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for StartedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.url.trim_start_matches("http://"));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn token_digests() -> TokenDigests {
    let w = sha256_hex(WORKER);
    let a = sha256_hex(ADMIN);
    TokenDigests::parse(&format!("worker {w}\nadmin {a}\n")).unwrap()
}

fn server_config() -> ServerConfig {
    ServerConfig::new(vec![
        (Scope::Worker, Token::new(WORKER.to_owned()).unwrap()),
        (Scope::Admin, Token::new(ADMIN.to_owned()).unwrap()),
    ])
}

#[test]
fn pg_http_adopt_and_spawn_port_refuse_when_link_port_commits_between_resolution_and_write() {
    let (mock_pg, cfg, _pg_url) = start_mock_pg();
    let pg = PgStore::connect(&cfg).unwrap();
    let gen1 = pg.dispatch_hold(21).unwrap();

    let claim_launching = |store: &PgStore, payload: &str, ts: &str| {
        let entry = store
            .enqueue(
                &NewEntry {
                    payload,
                    priority: 0,
                    waits: &[],
                },
                ts,
            )
            .unwrap();
        let claimed = store
            .claim_next(
                &ClaimRequest {
                    worker: "w1",
                    generation: gen1,
                    now: ts,
                },
                &mut |_| Judgement::Admit,
            )
            .unwrap();
        assert!(matches!(claimed, ClaimOutcome::Claimed(c) if c.id == entry));
        entry
    };
    let adopt_entry = claim_launching(&pg, "pg-adopt-race", "2026-12-14T00:00:00Z");

    let link_target: Arc<std::sync::Mutex<Option<(brokkr_store::EntryId, String)>>> =
        Arc::new(std::sync::Mutex::new(Some((adopt_entry, "run-a".into()))));
    let link_target_cb = Arc::clone(&link_target);
    let cfg_cb = cfg.clone();
    let dispatch_guard = PortLock::checked(
        || {},
        move || {
            if let Some((entry, run_id)) = link_target_cb.lock().unwrap().take() {
                let side = PgStore::connect(&cfg_cb).unwrap();
                side.queue_link_port(entry, "w1", gen1, &run_id, "concurrent pg link")
                    .unwrap();
            }
            true
        },
    );

    let server = Server::for_journal(
        PgStore::connect(&cfg).unwrap(),
        |s| Ports {
            event_log: s,
            projections: s,
            coordination: s,
        },
        token_digests(),
        dispatch_guard,
        |s, run_id| s.try_lock_run(run_id),
    );
    let srv = StartedServer::start(server);
    let url = srv.url.clone();
    let worker = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();

    // Acquire run-a lock and kill its PG session so the presented proof for run-a is lost.
    let PortLockOutcome::Acquired(lost_run_a) = worker.try_lock_run("run-a").unwrap() else {
        panic!("expected run-a lock");
    };
    mock_pg.close_advisory_lock_session_for("run", "run-a");

    // AdoptPort resolves Launching -> skips lost run-a proof -> dispatch_guard hook commits
    // LinkPort to run-a with the same lease -> pinned AdoptPort SQL must refuse Superseded.
    let adopt_err = worker
        .queue_adopt_port(adopt_entry, "w2", gen1, &format!("{}:w1", gen1.0), "adopt")
        .unwrap_err();
    assert!(
        matches!(
            adopt_err,
            StoreError::Queue(QueueRefusal::Superseded(g)) if g == gen1
        ),
        "expected Superseded conflict on concurrent LinkPort before AdoptPort, got: {adopt_err:?}"
    );
    assert_eq!(
        pg.queue_entry_claim_lease(adopt_entry).unwrap(),
        Some((format!("{}:w1", gen1.0), gen1))
    );

    // Repeat for SpawnPort on a fresh Launching entry linked to run-b.
    let spawn_entry = claim_launching(&pg, "pg-spawn-race", "2026-12-14T00:00:05Z");
    let PortLockOutcome::Acquired(lost_run_b) = worker.try_lock_run("run-b").unwrap() else {
        panic!("expected run-b lock");
    };
    mock_pg.close_advisory_lock_session_for("run", "run-b");
    *link_target.lock().unwrap() = Some((spawn_entry, "run-b".into()));

    let spawn_err = worker
        .queue_spawn_port(spawn_entry, "w1", gen1, "spawn")
        .unwrap_err();
    assert!(
        matches!(
            spawn_err,
            StoreError::Queue(QueueRefusal::Superseded(g)) if g == gen1
        ),
        "expected Superseded conflict on concurrent LinkPort before SpawnPort, got: {spawn_err:?}"
    );
    assert!(!pg.queue_entry_spawned(spawn_entry).unwrap());

    drop(lost_run_b);
    drop(lost_run_a);
    drop(srv);
}

fn sample_fs_start(run_id: &str) -> (serde_json::Value, brokkr_core::envelope::EventEnvelope) {
    let manifest = json!({
        "schema_version": "run-manifest/v14",
        "engine": "0.18.0",
        "feature": "fs-served",
        "bundle_name": "b",
        "created_at": "2026-12-14T00:00:00Z"
    });
    let ev = brokkr_core::envelope::EventEnvelope {
        event_id: "ev-1".into(),
        run_id: run_id.into(),
        seq: 1,
        event_type: brokkr_core::envelope::EventType::RunStarted,
        event_schema_version: 1,
        payload: json!({}),
        causation_id: None,
        correlation_id: run_id.into(),
        attempt_id: None,
        recorded_at: "2026-12-14T00:00:00Z".into(),
        previous_hash: brokkr_core::canonical::ZERO_HASH.into(),
        event_hash: String::new(),
    }
    .sealed();
    (manifest, ev)
}

#[test]
fn served_fs_fenced_create_refuses_when_both_dispatch_sidecars_removed_at_create_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("split-store");
    let events_dir = root.join("events");
    let proj_path = root.join("index.db");
    let coord_path = root.join("queue.db");
    let log = FsEventLog::open(&events_dir).unwrap();
    let proj = SqliteProjectionStore::open(&proj_path).unwrap();
    let coord = SqliteCoordinationStore::open(&coord_path).unwrap();

    let journal = DynJournal::new(
        Box::new(FsEventLog::open(&events_dir).unwrap()),
        Box::new(SqliteProjectionStore::open(&proj_path).unwrap()),
        Box::new(SqliteCoordinationStore::open(&coord_path).unwrap()),
    );
    let dispatcher = brokkr_runtime::dispatch::take_port_dispatch(&journal, Some(&root))
        .unwrap()
        .unwrap();
    let gen1 = dispatcher.generation;
    let sidecars: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "lock"))
        .collect();
    assert_eq!(sidecars.len(), 2, "expected both dispatch sidecars");

    // Delete both dispatch sidecars deterministically AFTER the server's initial
    // dispatch-guard check and `.create.lock` acquisition, right before the in-lock
    // commit-guard check and `fs::rename` publish.
    let hook_ran = Arc::new(AtomicBool::new(false));
    let hook_ran_for_hook = Arc::clone(&hook_ran);
    let sidecars_for_hook = sidecars.clone();
    let lock_path = events_dir.join(".create.lock");
    log.set_before_publish_hook(move || {
        let probe_fd = std::fs::File::options()
            .write(true)
            .open(&lock_path)
            .unwrap();
        assert!(matches!(
            probe_fd.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        for file in &sidecars_for_hook {
            std::fs::remove_file(file).unwrap();
        }
        hook_ran_for_hook.store(true, Ordering::SeqCst);
    });

    let server = Server::for_journal(
        (log, proj, coord, root.clone()),
        |(log, proj, coord, _)| Ports {
            event_log: log,
            projections: proj,
            coordination: coord,
        },
        token_digests(),
        dispatcher.into_lock(),
        |(_, _, _, root), run_id| brokkr_runtime::dispatch::try_lock_run_file(root, run_id),
    );
    let srv = StartedServer::start(server);

    let (manifest, ev) = sample_fs_start("r-fs-served");
    let client = HttpStore::connect(&srv.url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let lease = ClaimLease {
        entry: brokkr_store::EntryId(1),
        worker: "r7-fs",
        generation: gen1,
    };
    let err = client
        .create_run_with_events_fenced("r-fs-served", &manifest, &[ev], lease)
        .unwrap_err();
    assert!(
        hook_ran.load(Ordering::SeqCst),
        "before_publish hook must execute after `.create.lock` and before rename"
    );
    let is_lock_lost = matches!(err, StoreError::LockLost)
        || matches!(
            &err,
            StoreError::Io(io)
                if matches!(
                    io.get_ref().and_then(|s| s.downcast_ref::<HttpStoreError>()),
                    Some(HttpStoreError::LockLost(_))
                )
        );
    assert!(is_lock_lost, "expected LockLost, got: {err:?}");
    assert!(!events_dir.join("r-fs-served").exists());
    let check_log = FsEventLog::open(&events_dir).unwrap();
    assert!(matches!(
        check_log.head("r-fs-served"),
        Err(StoreError::RunNotFound(_))
    ));

    drop(srv);
}

#[test]
fn pg_http_rebuild_returns_run_lock_held_and_multiple_run_sessions() {
    let (_mock_pg, cfg, _pg_url) = start_mock_pg();
    let server = Server::new(PgStore::connect(&cfg).unwrap(), server_config()).unwrap();
    let srv = StartedServer::start(server);
    let url = srv.url.clone();

    let worker = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let admin = HttpStore::connect(&url, Token::new(ADMIN.to_owned()).unwrap()).unwrap();

    let PortLockOutcome::Acquired(run_b) = worker.try_lock_run("run-b").unwrap() else {
        panic!("expected run-b lock");
    };
    let tmp = tempfile::tempdir().unwrap();
    let empty_log =
        OwnedSqlitePorts::new(brokkr_store::Store::open(&tmp.path().join("empty.db")).unwrap());

    // Another client holds run-b -> proofless admin rebuild gets RunLockHeld (not SplitSessionUnsupported).
    let held_err = admin.rebuild_from(&empty_log).unwrap_err();
    assert!(
        matches!(held_err, StoreError::RunLockHeld),
        "expected RunLockHeld, got: {held_err:?}"
    );

    // Presenting two held run sessions on one client -> MultipleRunSessions.
    let PortLockOutcome::Acquired(run_c) = admin.try_lock_run("run-c").unwrap() else {
        panic!("expected run-c lock");
    };
    drop(run_b);
    let PortLockOutcome::Acquired(run_d) = admin.try_lock_run("run-d").unwrap() else {
        panic!("expected run-d lock");
    };
    let multi_err = admin.rebuild_from(&empty_log).unwrap_err();
    assert!(
        matches!(multi_err, StoreError::MultipleRunSessions),
        "expected MultipleRunSessions, got: {multi_err:?}"
    );

    drop(run_d);
    drop(run_c);
    drop(srv);
}
