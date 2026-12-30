//! Where a run is driven from, over HTTP (decision 0183 ruling 4): the
//! served journal records the origin its caller states and never the
//! server's own, a journal over HTTP answers `started_here` as one reached
//! directly, and a server that predates the origin operations costs the
//! run its session and nothing else.

use std::io::Write;
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use brokkr_core::envelope::EventType;
use brokkr_store::ports::{CoordinationStore, EventLog, NewEvent, RunStarter};
use brokkr_store::StoreError;
use serde_json::json;

use super::events::claim_one;
use super::sync_pending::spawn_tcp_loop;
use super::{
    config, http_refusal, journal, manifest, parity, split_parity, started, token, Dyn, Served,
};
use crate::body::{FromReq, StreamReq};
use crate::op::{EntryOp, LogOp, Op, OriginOp};
use crate::{HttpStore, HttpStoreError, Scope, Server};

fn run_started(feature: &str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": feature, "manifest": manifest(feature)}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-26T10:00:00Z",
    }
}

/// Create `run_id` through `log`, stating `origin`.
fn create_from(log: &dyn EventLog, run_id: &str, origin: Option<&str>) -> Result<(), StoreError> {
    let m = manifest("origin");
    let starter = RunStarter {
        lease: None,
        origin,
    };
    log.create_run_from(run_id, &m, &[started(run_id, &m)], starter)
}

#[test]
fn the_served_journal_records_its_callers_origin_and_never_its_own() {
    let served = Served::start();
    let worker = served.client(Scope::Worker);
    let read = served.client(Scope::Read);
    let m = manifest("origin");

    create_from(&worker, "run-far", Some("a-far-host")).unwrap();
    create_from(&worker, "run-unplaced", None).unwrap();
    worker
        .create_run_with_events("run-plain", &m, &[started("run-plain", &m)])
        .unwrap();

    assert_eq!(
        read.run_origin_host("run-far").unwrap(),
        Some("a-far-host".to_string())
    );
    assert_eq!(read.run_origin_host("run-unplaced").unwrap(), None);
    assert_eq!(read.run_origin_host("run-plain").unwrap(), None);
    // The server runs on this very host, and none of these is a run this
    // host started: the server is not where they are driven from.
    let beside = served.beside();
    for run in ["run-far", "run-unplaced", "run-plain"] {
        assert!(!beside.store().started_here(run).unwrap(), "{run}");
    }

    // A refusal is the store's own, never read as an older server's.
    assert!(matches!(
        read.run_origin_host("run-absent"),
        Err(StoreError::RunNotFound(run)) if run == "run-absent"
    ));
    assert!(matches!(
        create_from(&worker, "run-far", Some("a-far-host")),
        Err(StoreError::RunExists(run)) if run == "run-far"
    ));
    let err = create_from(&read, "run-read", Some("a-far-host")).unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Forbidden("create-run-from"))
    ));
    assert!(matches!(
        read.run_origin_host("run-read"),
        Err(StoreError::RunNotFound(run)) if run == "run-read"
    ));
}

#[test]
fn a_journal_over_http_is_started_here_as_one_reached_directly() {
    let placed = |j: &Dyn<'_>| {
        j.start_run("run-j", &manifest("placed"), run_started("placed"))
            .unwrap();
        (
            j.started_here("run-j").unwrap(),
            j.event_log().run_origin_host("run-j").unwrap().is_some(),
        )
    };
    // A journal that keeps the origin answers for the host that drives the
    // run; split stores keep none, over HTTP as directly.
    assert_eq!(parity(placed), (true, true));
    assert_eq!(split_parity(placed), (false, false));
}

#[test]
fn a_fenced_start_over_http_records_the_lease_and_the_origin() {
    let fenced = parity(|j: &Dyn<'_>| {
        let lease = claim_one(j, "w", "2026-12-26T10:00:00Z");
        j.start_run_fenced("run-f", &manifest("fenced"), run_started("fenced"), lease)
            .unwrap();
        (
            j.event_log().run_claim_lease("run-f").unwrap(),
            j.started_here("run-f").unwrap(),
        )
    });
    assert_eq!(fenced, (Some("1:w".to_string()), true));
}

#[test]
fn a_proxy_forwards_its_callers_origin_and_states_none_of_its_own() {
    let upstream = Served::start();
    let proxy = Served::serving(
        Server::new(upstream.client(Scope::Admin), config()).unwrap(),
        (),
        PathBuf::new(),
        None,
    );

    create_from(&proxy.client(Scope::Worker), "run-p", Some("the-caller")).unwrap();
    create_from(&proxy.client(Scope::Worker), "run-q", None).unwrap();

    for served in [&proxy, &upstream] {
        let read = served.client(Scope::Read);
        assert_eq!(
            read.run_origin_host("run-p").unwrap(),
            Some("the-caller".to_string())
        );
        assert_eq!(read.run_origin_host("run-q").unwrap(), None);
    }
}

#[test]
fn the_origin_request_is_the_plain_creation_and_the_callers_host() {
    let m = manifest("wire");
    let stream = StreamReq {
        run_id: "run-w".into(),
        manifest: m.clone(),
        envelopes: Vec::new(),
    };
    let req = FromReq {
        create: &stream,
        origin_host: "the-caller".to_string(),
    };
    assert_eq!(
        serde_json::to_value(&req).unwrap(),
        json!({
            "create": {"run_id": "run-w", "manifest": m, "envelopes": []},
            "origin_host": "the-caller",
        })
    );
    assert_eq!(
        [
            OriginOp::CreateRunFrom,
            OriginOp::CreateRunFencedFrom,
            OriginOp::RunOriginHost
        ]
        .map(|op| Op::Origin(op).path()),
        [
            "/v1/event-log/create-run-from",
            "/v1/event-log/create-run-fenced-from",
            "/v1/event-log/run-origin-host",
        ]
    );
}

/// The paths a server predating the newer reads and origin operations lacks.
fn missing_path(head: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(head);
    let path = head.split(' ').nth(1)?;
    Op::all()
        .filter(|op| {
            matches!(
                op,
                Op::Origin(_)
                    | Op::Log(LogOp::ListActiveRunIds | LogOp::FindRunByClaimLease)
                    | Op::Entry(EntryOp::ListActiveQueue)
            )
        })
        .map(Op::path)
        .find(|origin| origin == path)
}

/// One request of a client, answered as a server that predates the origin
/// operations answers it: 404 at their paths, written before anything is
/// done, and `upstream`'s own answer everywhere else.
fn answer_as_predating(mut client: TcpStream, upstream: SocketAddr, refused: &Mutex<Vec<String>>) {
    let Some((head, body)) = super::read_request(&mut client) else {
        return;
    };
    let answer = match missing_path(&head) {
        Some(path) => {
            refused.lock().unwrap().push(path);
            let body = r#"{"refusal":"no operation of the contract is at that path"}"#;
            let length = body.len();
            format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\n\
                 Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
            .into_bytes()
        }
        None => {
            let mut up = TcpStream::connect(upstream).unwrap();
            up.write_all(&head).unwrap();
            up.write_all(&body).unwrap();
            up.shutdown(Shutdown::Write).unwrap();
            let mut answer = Vec::new();
            std::io::copy(&mut up, &mut answer).unwrap();
            answer
        }
    };
    let _ = client.write_all(&answer);
}

/// A relay that records the paths it refused before forwarding older operations.
struct Predating {
    addr: SocketAddr,
    refused: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    serving: Option<JoinHandle<()>>,
}

impl Predating {
    fn before(upstream: SocketAddr) -> Predating {
        let refused = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&refused);
        let (addr, stop, serving) =
            spawn_tcp_loop(move |client| answer_as_predating(client, upstream, &seen));
        Predating {
            addr,
            refused,
            stop,
            serving: Some(serving),
        }
    }

    fn client(&self) -> HttpStore {
        let url = format!("http://127.0.0.1:{}", self.addr.port());
        HttpStore::connect(&url, token(Scope::Worker)).unwrap()
    }
}

impl Drop for Predating {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // One more connection wakes the accept loop to read the stop flag.
        let _ = TcpStream::connect(self.addr);
        self.serving.take().unwrap().join().unwrap();
    }
}

#[test]
fn dispatch_reads_fall_back_on_an_older_server() {
    let served = Served::start();
    let admin = served.client(Scope::Admin);
    let lease = super::events::linked_dispatch_run(&admin);
    let read = served.client(Scope::Read);
    let waiting = admin
        .enqueue(
            &brokkr_store::NewEntry {
                payload: "{}",
                priority: 1,
                waits: &[],
            },
            "2026-12-10T00:00:01Z",
        )
        .unwrap();
    let pending = admin.queue_entry(waiting).unwrap();
    assert_eq!(
        read.list_active_queue().unwrap(),
        [pending.clone(), admin.queue_entry(lease.entry).unwrap()]
    );
    admin
        .queue_spawn_port(lease.entry, lease.worker, lease.generation, "spawned")
        .unwrap();
    let relay = Predating::before(served.addr);
    let old = relay.client();
    assert_eq!(old.list_active_run_ids().unwrap(), ["run-a"]);
    assert_eq!(old.find_run_by_claim_lease("1:worker").unwrap(), ["run-a"]);
    assert_eq!(old.list_active_queue().unwrap(), [pending]);
    assert_eq!(
        *relay.refused.lock().unwrap(),
        [
            Op::Log(LogOp::ListActiveRunIds).path(),
            Op::Log(LogOp::FindRunByClaimLease).path(),
            Op::Entry(EntryOp::ListActiveQueue).path(),
        ]
    );
}

#[test]
fn a_server_that_predates_the_origin_operations_starts_the_run_unplaced() {
    let served = Served::start();
    let relay = Predating::before(served.addr);
    let old = relay.client();

    // The start is never lost for want of a place to record its origin.
    journal(&old)
        .start_run("run-old", &manifest("old"), run_started("old"))
        .unwrap();
    assert_eq!(old.head("run-old").unwrap().0, 1);
    // And an unplaced run is offered no session, here or upstream.
    assert_eq!(old.run_origin_host("run-old").unwrap(), None);
    assert!(!journal(&old).started_here("run-old").unwrap());
    let direct = served.client(Scope::Read);
    assert_eq!(direct.run_origin_host("run-old").unwrap(), None);
    assert!(!served.beside().store().started_here("run-old").unwrap());

    let create = Op::Origin(OriginOp::CreateRunFrom).path();
    let origin = Op::Origin(OriginOp::RunOriginHost).path();
    assert_eq!(
        *relay.refused.lock().unwrap(),
        [create, origin.clone(), origin],
        "each origin operation was asked first and answered 404"
    );
}
