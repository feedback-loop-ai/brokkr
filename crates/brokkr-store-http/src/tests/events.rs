//! The event log and the projections over HTTP, each step beside the same
//! step on a journal reached directly.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{ChainError, EventType};
use brokkr_core::fold::Status;
use brokkr_store::ports::{ClaimLease, EventLog, Journal, ProjectionStore, RunMetadata};
use brokkr_store::{ManifestRefusal, NewEntry, StoreError};
use serde_json::json;

use crate::body::ShippedRun;
use crate::op::{LogOp, Op};
use crate::server::dispatch::dispatch;
use crate::server::http::Status as Http;
use crate::server::shipped::ShippedLog;
use crate::server::Reply;
use crate::wire::{PortRefusal, WireError};
use crate::HttpStoreError;

use super::{
    http_refusal, journal, manifest, next, parity, sealed, start, started, Dyn, Local, Served,
};
use crate::Scope;

#[test]
fn a_run_is_created_appended_and_read_back_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let first = start(j, "run-a");
        let second = next(
            &first,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
        );
        let log = j.event_log();
        log.append_envelopes(
            "run-a",
            (1, &first.event_hash),
            std::slice::from_ref(&second),
        )
        .unwrap();
        j.projections()
            .apply_envelopes(
                "run-a",
                Some(&manifest("feat")),
                &[first.clone(), second.clone()],
            )
            .unwrap();
        (
            log.head("run-a").unwrap(),
            log.read_stream("run-a", 2).unwrap().len(),
            log.read_pending_cooldown_stream("run-a", None)
                .unwrap()
                .len(),
            log.manifest("run-a").unwrap(),
            log.run_metadata("run-a").unwrap(),
            log.run_claim_lease("run-a").unwrap(),
            log.list_run_ids().unwrap(),
            j.projections().list_runs().unwrap().len(),
            second.event_hash,
        )
    });
    assert_eq!(read.0, (2, read.8.clone()));
    assert_eq!((read.1, read.2), (1, 2));
    assert_eq!(read.6, vec!["run-a".to_string()]);
}

#[test]
fn an_append_over_a_moved_head_is_refused_as_head_moved() {
    parity(|j: &Dyn<'_>| {
        let first = start(j, "run-h");
        let second = next(&first, EventType::PhaseEntered, json!({"phase": "a"}));
        let log = j.event_log();
        log.append_envelopes(
            "run-h",
            (1, &first.event_hash),
            std::slice::from_ref(&second),
        )
        .unwrap();
        let again = next(&first, EventType::PhaseEntered, json!({"phase": "b"}));
        let refusal = log
            .append_envelopes("run-h", (1, &first.event_hash), &[again])
            .unwrap_err();
        assert!(matches!(
            refusal,
            StoreError::HeadMoved {
                expected_seq: 1,
                found_seq: 2
            }
        ));
        assert_eq!(refusal.to_string(), "head moved: expected seq 1, found 2");
    });
}

fn append_after_terminal(j: &Dyn<'_>) -> StoreError {
    let first = start(j, "run-t");
    let done = next(&first, EventType::RunCompleted, json!({}));
    let log = j.event_log();
    log.append_envelopes("run-t", (1, &first.event_hash), std::slice::from_ref(&done))
        .unwrap();
    let late = next(&done, EventType::PhaseEntered, json!({"phase": "a"}));
    log.append_envelopes("run-t", (2, &done.event_hash), &[late])
        .unwrap_err()
}

#[test]
fn an_append_after_a_terminal_event_is_refused_as_after_terminal() {
    parity(|j| {
        let refused = append_after_terminal(j);
        assert!(matches!(
            refused,
            StoreError::AfterTerminal {
                run_id,
                status: Status::Completed,
                event_type: EventType::PhaseEntered,
            } if run_id == "run-t"
        ));
    });
}

#[test]
fn a_broken_chain_is_refused_by_the_server_before_the_backend_sees_it() {
    let served = Served::start();
    let http = served.client(Scope::Admin);
    let j = journal(&http);
    let first = start(&j, "run-c");
    let mut forged = next(&first, EventType::PhaseEntered, json!({"phase": "a"}));
    forged.payload = json!({"phase": "forged"});
    let err = j
        .event_log()
        .append_envelopes("run-c", (1, &first.event_hash), &[forged])
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Chain(ChainError::BadHash { seq: 2 })
    ));
    let gap = sealed("run-g", 2, ZERO_HASH, EventType::RunStarted, json!({}));
    let err = j
        .event_log()
        .create_run_with_events("run-g", &manifest("f"), std::slice::from_ref(&gap))
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Chain(ChainError::SeqGap {
            seq: 2,
            expected: 1
        })
    ));
    let err = j
        .event_log()
        .import_run_stream("run-g", &manifest("f"), &[gap])
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Chain(ChainError::SeqGap {
            seq: 2,
            expected: 1
        })
    ));
    assert_eq!(
        j.event_log().list_run_ids().unwrap(),
        vec!["run-c".to_string()]
    );
}

#[test]
fn the_log_refuses_what_it_refuses_directly() {
    parity(|j| {
        let log = j.event_log();
        let first = start(j, "run-x");
        for refused in [
            log.create_run("run-x", &manifest("f")).unwrap_err(),
            log.create_run_with_events("run-x", &manifest("f"), &[first])
                .unwrap_err(),
        ] {
            assert_eq!(refused.to_string(), "run 'run-x' already exists");
            assert!(matches!(refused, StoreError::RunExists(run) if run == "run-x"));
        }
        let missing = [
            log.head("absent").unwrap_err(),
            log.manifest("absent").unwrap_err(),
        ];
        for refused in missing {
            assert_eq!(refused.to_string(), "run 'absent' not found");
            assert!(matches!(refused, StoreError::RunNotFound(run) if run == "absent"));
        }
        let err = log.create_run("run-m", &json!({"engine": 7})).unwrap_err();
        assert!(matches!(
            err,
            StoreError::InvalidManifest {
                run_id,
                reason: ManifestRefusal::EngineNotString,
            } if run_id == "run-m"
        ));
    });
}

#[test]
fn single_export_persists_arrival_over_http_and_on_sqlite_and_split_logs() {
    let adopt = |j: &Dyn<'_>| {
        let first = started("adopted", &manifest("incoming"));
        let stream = brokkr_store::ports::export_canonical_ndjson(&[first]).unwrap();
        let receipt = j
            .import_run(
                &stream,
                &Default::default(),
                std::path::Path::new("incoming.ndjson"),
            )
            .unwrap();
        assert_eq!(
            j.event_log().arrival("adopted").unwrap(),
            Some(receipt.arrival)
        );
    };
    parity(adopt);
    super::split_parity(adopt);
}

#[test]
fn a_run_is_imported_and_a_bare_run_created_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let log = j.event_log();
        let m = manifest("imported");
        let first = started("run-i", &m);
        let done = next(&first, EventType::RunCompleted, json!({}));
        log.import_run_stream("run-i", &m, &[first, done]).unwrap();
        log.create_run("run-bare", &manifest("bare")).unwrap();
        assert_eq!(
            log.run_ids_after("", std::num::NonZeroU32::MIN).unwrap(),
            (vec!["run-bare".into()], 1)
        );
        assert_eq!(
            log.run_ids_after("run-bare", std::num::NonZeroU32::MIN)
                .unwrap(),
            (vec!["run-i".into()], 0)
        );
        (
            log.head("run-i").unwrap().0,
            log.head("run-bare").unwrap(),
            log.run_metadata("run-bare")
                .unwrap()
                .map(|meta: RunMetadata| meta.feature),
        )
    });
    assert_eq!(read.0, 2);
    assert_eq!(read.1, (0, ZERO_HASH.to_string()));
}

pub(super) fn claim_one<'a>(j: &Dyn<'_>, worker: &'a str, ts: &str) -> ClaimLease<'a> {
    let c = j.coordination();
    let generation = c.dispatch_hold(7).unwrap();
    let new = NewEntry {
        payload: "{}",
        priority: 0,
        waits: &[],
    };
    let entry = c.enqueue(&new, ts).unwrap();
    let ask = brokkr_store::ports::ClaimRequest {
        worker,
        generation,
        now: ts,
    };
    c.claim_next(&ask, &mut |_| brokkr_store::ports::Judgement::Admit)
        .unwrap();
    ClaimLease {
        entry,
        worker,
        generation,
    }
}

/// One unspawned claim and a concluded import, for the current and legacy reads.
pub(super) fn linked_dispatch_run(admin: &crate::HttpStore) -> ClaimLease<'static> {
    use brokkr_store::ports::CoordinationStore;
    let j = journal(admin);
    let lease = claim_one(&j, "worker", "2026-12-10T00:00:00Z");
    let m = manifest("active");
    let first = started("run-a", &m);
    admin
        .create_run_with_events_fenced("run-a", &m, &[first], lease)
        .unwrap();
    admin
        .queue_link_port(
            lease.entry,
            lease.worker,
            lease.generation,
            "run-a",
            "linked",
        )
        .unwrap();
    let historical = started("run-old", &m);
    let done = next(&historical, EventType::RunCompleted, json!({}));
    admin
        .import_run_stream("run-old", &m, &[historical, done])
        .unwrap();
    lease
}

#[test]
fn a_run_created_under_a_claim_lease_records_the_lease() {
    let lease = parity(|j: &Dyn<'_>| {
        let lease = claim_one(j, "w", "2026-12-10T00:00:00Z");
        let m = manifest("fenced");
        j.event_log()
            .create_run_with_events_fenced("run-f", &m, &[started("run-f", &m)], lease)
            .unwrap();
        j.event_log().run_claim_lease("run-f").unwrap()
    });
    assert_eq!(lease, Some("1:w".to_string()));
}

/// Rebuilding from a local event log ships its verified runs whole as directly;
/// rebuilding from a remote event log with a different serving identity is refused.
#[test]
fn a_projection_rebuilds_from_a_local_shipped_log_and_refuses_a_different_remote_log() {
    let rebuild = |j: &Dyn<'_>, source: &dyn EventLog| {
        let event = start(j, "run-served");
        j.projections()
            .apply_envelopes("run-served", Some(&manifest("feat")), &[event])
            .unwrap();
        let events = j.projections().rebuild_from(source).unwrap();
        assert_eq!(events, 1);
        assert_eq!(
            j.projections().list_runs().unwrap(),
            vec![(
                "run-shipped".into(),
                "feat".into(),
                "2026-12-10T00:00:01Z".into()
            )]
        );
        assert_eq!(j.event_log().list_run_ids().unwrap(), ["run-served"]);
    };
    let local = Local::new();
    start(&journal(&local.ports), "run-shipped");
    assert_eq!(local.ports.remote_log_id().unwrap(), None);
    super::split_parity(|j| rebuild(j, &local.ports));

    let remote = Served::start();
    let source = remote.client(Scope::Worker);
    start(&journal(&source), "run-shipped");
    let target = Served::split();
    let admin = target.client(Scope::Admin);
    let event = start(&journal(&admin), "run-served");
    admin
        .apply_envelopes("run-served", Some(&manifest("feat")), &[event])
        .unwrap();
    let source = Box::new(source);
    assert!(EventLog::remote_log_id(&source).unwrap().is_some());
    let err = admin.rebuild_from(&source).unwrap_err();
    assert!(PortRefusal::DifferentLog.matches(&err), "{err:?}");
    assert_eq!(
        admin.list_runs().unwrap(),
        vec![(
            "run-served".into(),
            "feat".into(),
            "2026-12-10T00:00:01Z".into()
        )]
    );
}

/// The server's own refusal of `body` at `op` over `ports`.
fn refused_at(ports: crate::Ports<'_>, op: LogOp, body: serde_json::Value) -> WireError {
    let reply = dispatch(
        ports,
        uuid::Uuid::nil(),
        crate::server::dispatch::WorkOp::Log(op),
        body.to_string().as_bytes(),
        None,
        &Default::default(),
    );
    let crate::server::dispatch::DispatchReply::Store(err) = reply else {
        panic!("not a store refusal");
    };
    WireError::from(err)
}

#[test]
fn the_server_verifies_a_chain_before_any_backend_sees_it() {
    let local = Local::new();
    let shipped = ShippedLog::new(Vec::new());
    let ports = crate::Ports {
        event_log: &shipped,
        projections: &local.ports,
        coordination: &local.ports,
    };
    let m = manifest("f");
    let first = started("run-v", &m);
    let mut forged = next(&first, EventType::PhaseEntered, json!({"phase": "a"}));
    forged.payload = json!({"phase": "forged"});
    let append = |envelope: &brokkr_core::envelope::EventEnvelope| {
        json!({"run_id": "run-v", "head_seq": 1, "head_hash": first.event_hash,
               "envelopes": [envelope], "fence": null})
    };
    let bad = refused_at(ports, LogOp::AppendEnvelopes, append(&forged));
    assert_eq!(
        bad,
        WireError::from(StoreError::Chain(ChainError::BadHash { seq: 2 }))
    );
    let shipped_write = WireError::from(StoreError::from(HttpStoreError::ShippedLogWrite));
    let good = next(&first, EventType::PhaseEntered, json!({"phase": "a"}));
    assert_eq!(
        refused_at(ports, LogOp::AppendEnvelopes, append(&good)),
        shipped_write
    );
    let gap = sealed("run-v", 2, ZERO_HASH, EventType::RunStarted, json!({}));
    for op in [LogOp::CreateRunWithEvents, LogOp::ImportRunStream] {
        let body = json!({"run_id": "run-v", "manifest": m, "envelopes": [gap]});
        let refused = refused_at(ports, op, body);
        let gap = ChainError::SeqGap {
            seq: 2,
            expected: 1,
        };
        assert_eq!(refused, WireError::from(StoreError::Chain(gap)));
    }
    let fenced = json!({"stream": {"run_id": "run-v", "manifest": m, "envelopes": [gap]},
                        "lease": {"entry": 1, "worker": "w", "generation": 1}});
    let refused = refused_at(ports, LogOp::CreateRunWithEventsFenced, fenced);
    let gap = ChainError::SeqGap {
        seq: 2,
        expected: 1,
    };
    assert_eq!(refused, WireError::from(StoreError::Chain(gap)));
}

fn arrival() -> brokkr_store::Arrival {
    brokkr_store::Arrival {
        imported_at: "2026-12-10T00:00:01Z".into(),
        imported_from: "a.ndjson".into(),
    }
}

#[test]
fn shared_store_http_listing_survives_one_damaged_stream() {
    let served = Served::split();
    let client = served.client(Scope::Worker);
    let journal = journal(&client);
    for id in ["bad", "good", "other"] {
        start(&journal, id);
    }
    let runs = served.path.parent().unwrap().join("runs");
    std::fs::write(runs.join("bad/events.ndjson"), b"broken\n").unwrap();
    let reader = served.client(Scope::Read);
    assert_eq!(
        reader
            .run_ids_after("", std::num::NonZeroU32::new(2).unwrap())
            .unwrap(),
        (vec!["bad".into(), "good".into()], 1)
    );
    assert_eq!(
        reader
            .run_ids_after("good", std::num::NonZeroU32::new(2).unwrap())
            .unwrap(),
        (vec!["other".into()], 0)
    );
    assert!(matches!(
        reader.read_stream("bad", 1),
        Err(StoreError::Damaged {
            damage: brokkr_store::Damage::Envelope {run_id, seq: 1},
            ..
        }) if run_id == "bad"
    ));
    assert_eq!(reader.read_stream("good", 1).unwrap().len(), 1);
}

#[test]
fn adoption_requires_a_sealed_feature_directly_and_over_http() {
    let refuses = |journal: &Dyn<'_>| {
        let log = journal.event_log();
        for m in [json!({"engine":"0.18.0"}), manifest(""), manifest("  ")] {
            let first = sealed(
                "blank",
                1,
                ZERO_HASH,
                EventType::RunStarted,
                json!({"manifest":m}),
            );
            let manifest = m.try_into().unwrap();
            assert!(matches!(
                log.adopt_run_stream("blank", &manifest, &[first], &arrival()),
                Err(StoreError::Import(error)) if matches!(*error, brokkr_store::ImportError::Unattested { field: "feature" })
            ));
            assert!(matches!(log.head("blank"), Err(StoreError::RunNotFound(id)) if id == "blank"));
        }
    };
    parity(refuses);
    super::split_parity(refuses);
}

#[test]
fn adoption_refuses_a_manifest_outside_the_attestation() {
    let refuses = |journal: &Dyn<'_>| {
        let client = journal.event_log();
        let mut m = manifest("f");
        let first = started("run-a", &m);
        m["bundle_name"] = json!("foreign");
        let error = client
            .adopt_run_stream("run-a", &m.try_into().unwrap(), &[first], &arrival())
            .unwrap_err();
        assert_eq!(
            ManifestRefusal::Unattested.to_string(),
            "adoption manifest must match the verified run/started event"
        );
        assert!(
            matches!(error, StoreError::InvalidManifest { run_id, reason: ManifestRefusal::Unattested } if run_id == "run-a")
        );
        assert!(matches!(client.head("run-a"), Err(StoreError::RunNotFound(id)) if id == "run-a"));
    };
    parity(refuses);
    super::split_parity(refuses);
}

#[test]
fn the_shipped_log_reads_its_runs_and_refuses_every_write() {
    let m = manifest("f");
    let first = started("run-s", &m);
    let second = next(&first, EventType::PhaseEntered, json!({"phase": "a"}));
    let shipped = ShippedLog::new(vec![
        ShippedRun {
            run_id: "run-s".into(),
            manifest: m.clone(),
            metadata: None,
            events: vec![first.clone(), second.clone()],
        },
        ShippedRun {
            run_id: "run-e".into(),
            manifest: m.clone(),
            metadata: None,
            events: Vec::new(),
        },
    ]);
    assert_eq!(
        shipped.head("run-s").unwrap(),
        (2, second.event_hash.clone())
    );
    assert_eq!(shipped.head("run-e").unwrap(), (0, ZERO_HASH.to_string()));
    assert_eq!(shipped.read_stream("run-s", 2).unwrap().len(), 1);
    assert!(
        matches!(shipped.manifest("absent"), Err(StoreError::RunNotFound(run)) if run == "absent")
    );
    assert_eq!(shipped.arrival("run-s").unwrap(), None);
    assert!(
        matches!(shipped.arrival("absent"), Err(StoreError::RunNotFound(id)) if id == "absent")
    );
    let writes = [
        shipped.create_run("x", &m),
        shipped.create_run_with_events("x", &m, &[]),
        shipped.append_envelopes("run-s", (2, &second.event_hash), &[]),
        shipped.import_run_stream("x", &m, &[]),
        shipped.adopt_run_stream("x", &m.try_into().unwrap(), &[], &arrival()),
    ];
    for write in writes {
        let err = write.unwrap_err();
        assert!(matches!(
            http_refusal(&err),
            Some(HttpStoreError::ShippedLogWrite)
        ));
    }
}

fn assert_null_manifest_refused(j: &Dyn<'_>, run_id: &str) {
    let err = j
        .projections()
        .apply_envelopes(run_id, Some(&serde_json::Value::Null), &[])
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::InvalidManifest { run_id: refused, reason: ManifestRefusal::NotAnObject }
            if refused == run_id
    ));
}

#[test]
fn a_null_projection_manifest_is_refused_without_creating_a_listing() {
    super::split_parity(|j| {
        assert_null_manifest_refused(j, "run-null");
        assert_eq!(j.projections().list_runs().unwrap(), Vec::new());
    });
}

#[test]
fn an_absent_projection_manifest_applies_a_first_event() {
    super::split_parity(|j| {
        let event = started("run-absent", &manifest("feat"));
        let projections = j.projections();
        projections
            .apply_envelopes("run-absent", None, &[event])
            .unwrap();
        let runs = projections.list_runs().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].0, "run-absent");
    });
}

fn seat_refusal(error: StoreError) -> brokkr_store::SeatRecordError {
    let StoreError::SeatRecord(record) = error else {
        panic!("expected a seat record refusal, got {error:?}");
    };
    record
}

#[test]
fn a_sealed_malformed_checkpoint_returns_the_typed_seat_record_refusal() {
    parity(|j| {
        let first = start(j, "run-record");
        let bad = next(
            &first,
            EventType::EffectCheckpointed,
            json!({"checkpoint": {"step": "seat-turn", "turn": 1, "content": "private prose"}}),
        );
        let log = j.event_log();
        let err = log
            .append_envelopes("run-record", (1, &first.event_hash), &[bad])
            .unwrap_err();
        let record = seat_refusal(err);
        assert_eq!(record.seq, 2);
        assert_eq!(record.path, "/");
        assert_eq!(
            record.contract,
            brokkr_store::SeatRecordVersion::V9.contract()
        );
        assert_eq!(record.settled_member, None);
        assert_eq!(log.head("run-record").unwrap().0, 1);
        record
    });
}

#[test]
fn reindex_retains_a_run_projected_by_a_peer_during_the_request() {
    use std::sync::mpsc;
    use std::thread;

    let (received, first_request) = mpsc::channel();
    let (projected, peer_done) = mpsc::channel();
    let served = Served::split_after(Some((
        1,
        Box::new(move |server, stream| {
            hold_snapshot_request(server, stream, received, peer_done);
        }),
    )));
    let reindexing = served.client(Scope::Admin);
    let alias = served.url().replace("127.0.0.1", "localhost");
    let source = crate::HttpStore::connect(&alias, super::token(Scope::Read)).unwrap();
    assert_ne!(alias, served.url());
    let rebuilding = thread::spawn(move || {
        Journal::new(&source, &reindexing, &reindexing)
            .unwrap()
            .reindex()
            .unwrap()
    });
    first_request.recv().unwrap();
    let peer = served.client(Scope::Worker);
    let event = start(&journal(&peer), "run-peer");
    peer.apply_envelopes("run-peer", Some(&manifest("feat")), &[event])
        .unwrap();
    projected.send(()).unwrap();
    assert_eq!(rebuilding.join().unwrap(), 1);
    assert_eq!(peer.list_runs().unwrap()[0].0, "run-peer");
}

#[test]
fn a_settled_member_refusal_preserves_the_tag_the_caller_can_retry() {
    parity(|j| {
        let first = start(j, "run-panel");
        let marker = next(
            &first,
            EventType::EffectCheckpointed,
            json!({
                "attempt_id": "panel",
                "checkpoint": {"step": "panel-member-finished", "member": "alpha",
                    "outcome": "succeeded", "model": "m", "authored": "engine"}
            }),
        );
        let log = j.event_log();
        log.append_envelopes(
            "run-panel",
            (first.seq, &first.event_hash),
            std::slice::from_ref(&marker),
        )
        .unwrap();
        let event = next(
            &marker,
            EventType::EffectFailed,
            json!({
                "attempt_id": "panel",
                "settled_members": {"alpha": {"not_a_result": true}}
            }),
        );
        let err = log
            .append_envelopes("run-panel", (marker.seq, &marker.event_hash), &[event])
            .unwrap_err();
        let record = seat_refusal(err);
        assert_eq!(record.seq, 3);
        assert_eq!(
            record.settled_member.as_deref().map(String::as_str),
            Some("alpha")
        );
        assert_eq!(
            log.head("run-panel").unwrap(),
            (marker.seq, marker.event_hash)
        );
        record
    });
}

fn answer_after_pause(
    server: &crate::Server<super::Split>,
    request: &crate::server::http::Request,
    received: std::sync::mpsc::Sender<RebuildSignal>,
    peer_done: std::sync::mpsc::Receiver<()>,
) -> Reply {
    let answer = || server.answer(request, uuid::Uuid::new_v4());
    let old_snapshot = (request.path == Op::Log(LogOp::ListRunIds).path()).then(answer);
    let _ = received.send(RebuildSignal::Paused);
    let _ = peer_done.recv_timeout(HARNESS_WAIT);
    old_snapshot.unwrap_or_else(answer)
}

fn hold_snapshot_request(
    server: &crate::Server<super::Split>,
    mut stream: std::net::TcpStream,
    received: std::sync::mpsc::Sender<RebuildSignal>,
    peer_done: std::sync::mpsc::Receiver<()>,
) {
    let Ok(request) = crate::server::http::read_request(&mut stream, 1 << 20, |_| true) else {
        return;
    };
    let Reply::Whole(status, body) = answer_after_pause(server, &request, received, peer_done)
    else {
        panic!("expected a whole response");
    };
    let _ = crate::server::http::write_answer(&mut stream, status, &body, None);
}

fn accept_while_running(
    listener: &std::net::TcpListener,
    stopping: &std::sync::atomic::AtomicBool,
) -> Option<std::net::TcpStream> {
    let (stream, _) = listener.accept().ok()?;
    (!stopping.load(std::sync::atomic::Ordering::SeqCst)).then_some(stream)
}

fn wait_for_rebuild_pause(signal_rx: &std::sync::mpsc::Receiver<RebuildSignal>) {
    match signal_rx.recv_timeout(HARNESS_WAIT) {
        Ok(RebuildSignal::Paused) => {}
        Ok(RebuildSignal::Finished(result)) => {
            panic!("rebuild finished before reaching gate: {result:?}");
        }
        Err(err) => panic!("timed out waiting for rebuild gate: {err}"),
    }
}

fn wait_for_rebuild_finish(signal_rx: &std::sync::mpsc::Receiver<RebuildSignal>) -> u64 {
    match signal_rx.recv_timeout(HARNESS_WAIT) {
        Ok(RebuildSignal::Finished(result)) => result.unwrap(),
        Ok(RebuildSignal::Paused) => panic!("unexpected second pause"),
        Err(err) => panic!("timed out waiting for rebuild completion: {err}"),
    }
}

#[test]
fn reindex_after_a_server_restart_rebuilds_inside_the_projection_transaction() {
    use std::sync::{mpsc, Arc};
    use std::thread;

    let dir = tempfile::tempdir().unwrap();
    let (listener, addr, url, stop) = bind_loopback_stop();
    let stopping = Arc::clone(&stop);
    let (signal_tx, signal_rx) = mpsc::channel();
    let (peer_projected, peer_done) = mpsc::channel();
    let pause_tx = signal_tx.clone();
    let path = dir.path().to_path_buf();

    let serving = thread::spawn(move || {
        let first = super::split_server(super::Split::open(&path));
        let Some(stream) = accept_while_running(&listener, &stopping) else {
            return;
        };
        first.connection(stream);
        drop(first);

        let restarted = super::split_server(super::Split::open(&path));
        let Some(stream) = accept_while_running(&listener, &stopping) else {
            return;
        };
        restarted.connection(stream);

        thread::scope(|scope| {
            let restarted = &restarted;
            let Some(third) = accept_while_running(&listener, &stopping) else {
                return;
            };
            scope.spawn(move || hold_snapshot_request(restarted, third, pause_tx, peer_done));
            restarted.serve(&listener, &stopping);
        });
    });
    let _stop_server = StopOnDrop::new(stop, addr, serving);

    let client = crate::HttpStore::connect(&url, super::token(Scope::Admin)).unwrap();
    let rebuilding = thread::spawn(move || {
        let _ = signal_tx.send(RebuildSignal::Finished(journal(&client).reindex()));
    });
    wait_for_rebuild_pause(&signal_rx);

    let peer = crate::HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let event = start(&journal(&peer), "run-after-restart");
    peer.apply_envelopes("run-after-restart", Some(&manifest("feat")), &[event])
        .unwrap();
    peer_projected.send(()).unwrap();

    let rebuilt = wait_for_rebuild_finish(&signal_rx);
    rebuilding.join().unwrap();
    let listed = peer.list_runs().unwrap();

    assert_eq!(rebuilt, 1);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, "run-after-restart");
}

struct RotatingIdentityLog;

impl EventLog for RotatingIdentityLog {
    fn remote_log_id(&self) -> Result<Option<uuid::Uuid>, StoreError> {
        Ok(Some(uuid::Uuid::new_v4()))
    }

    fn create_run(&self, _: &str, _: &serde_json::Value) -> Result<(), StoreError> {
        unreachable!("rotating log must not be written")
    }

    fn create_run_with_events(
        &self,
        _: &str,
        _: &serde_json::Value,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        unreachable!("rotating log must not be written")
    }

    fn append_envelopes(
        &self,
        _: &str,
        _: (u64, &str),
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        unreachable!("rotating log must not be written")
    }

    fn import_run_stream(
        &self,
        _: &str,
        _: &serde_json::Value,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        unreachable!("rotating log must not be written")
    }

    fn head(&self, _: &str) -> Result<(u64, String), StoreError> {
        unreachable!("rotating log must not be shipped")
    }

    fn read_stream(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Vec<brokkr_core::envelope::EventEnvelope>, StoreError> {
        unreachable!("rotating log must not be shipped")
    }

    fn manifest(&self, _: &str) -> Result<serde_json::Value, StoreError> {
        unreachable!("rotating log must not be shipped")
    }

    fn run_metadata(
        &self,
        _: &str,
    ) -> Result<Option<brokkr_store::ports::RunMetadata>, StoreError> {
        unreachable!("rotating log must not be shipped")
    }

    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        unreachable!("rotating log must not be shipped")
    }
}

#[test]
fn reindex_ends_contended_if_the_remote_log_identity_keeps_rotating() {
    let target = Served::split();
    let admin = target.client(Scope::Admin);
    let err = admin.rebuild_from(&RotatingIdentityLog).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Contended {
            operation: "rebuild_from",
            ..
        }
    ));
}

#[test]
fn a_null_projection_manifest_is_refused_on_owned_sqlite_ports() {
    parity(|j| {
        assert_null_manifest_refused(j, "run-null");
        assert_eq!(j.projections().list_runs().unwrap(), Vec::new());
        start(j, "run-existing");
        assert_null_manifest_refused(j, "run-existing");
    });
}

fn server_identity(server: &crate::Server<super::Split>) -> uuid::Uuid {
    let req = crate::server::http::Request {
        last_event_id: Default::default(),
        path: Op::Log(LogOp::Identity).path(),
        token: Some(super::secret(Scope::Read).into_bytes()),
        body: br#"{"body":{}}"#.to_vec(),
    };
    let Reply::Whole(Http::Ok, body) = server.answer(&req, uuid::Uuid::new_v4()) else {
        panic!("expected an identity reply");
    };
    serde_json::from_slice::<crate::wire::Text<uuid::Uuid>>(&body)
        .unwrap()
        .0
}

fn should_pause_rebuild(request: &crate::server::http::Request, own_id: uuid::Uuid) -> bool {
    if request.path == Op::Log(LogOp::ListRunIds).path() {
        return true;
    }
    request.path == Op::Projection(crate::op::ProjectionOp::RebuildFrom).path()
        && matches!(
            serde_json::from_slice::<crate::body::RequestBody<crate::body::RebuildReq>>(
                &request.body
            ),
            Ok(req) if matches!(req.body, crate::body::RebuildReq::Served { id } if id.0 == own_id)
        )
}

const HARNESS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

fn bind_loopback_stop() -> (
    std::net::TcpListener,
    std::net::SocketAddr,
    String,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}", addr.port());
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    (listener, addr, url, stop)
}

struct StopOnDrop {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    addr: std::net::SocketAddr,
    serving: Option<std::thread::JoinHandle<()>>,
}

impl StopOnDrop {
    fn new(
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        addr: std::net::SocketAddr,
        serving: std::thread::JoinHandle<()>,
    ) -> Self {
        Self {
            stop,
            addr,
            serving: Some(serving),
        }
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.addr);
        if let Some(serving) = self.serving.take() {
            let _ = serving.join();
        }
    }
}

enum RebuildSignal {
    Paused,
    Finished(Result<u64, StoreError>),
}

fn serve_pausing_rebuild(
    listener: std::net::TcpListener,
    stopping: std::sync::Arc<std::sync::atomic::AtomicBool>,
    received: std::sync::mpsc::Sender<RebuildSignal>,
    peer_done: std::sync::mpsc::Receiver<()>,
) {
    let server = super::split_server(super::Split::new());
    let own_id = server_identity(&server);
    let pause = std::sync::Mutex::new(Some((received, peer_done)));
    std::thread::scope(|scope| {
        let server = &server;
        let pause = &pause;
        for stream in listener.incoming().flatten() {
            if stopping.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            scope.spawn(move || {
                let mut stream = stream;
                let Ok(request) = crate::server::http::read_request(&mut stream, 1 << 20, |_| true)
                else {
                    return;
                };
                let gate = should_pause_rebuild(&request, own_id)
                    .then(|| pause.lock().unwrap().take())
                    .flatten();
                let reply = match gate {
                    Some((tx, rx)) => answer_after_pause(server, &request, tx, rx),
                    None => server.answer(&request, uuid::Uuid::new_v4()),
                };
                let Reply::Whole(status, body) = reply else {
                    panic!("expected a whole response");
                };
                let _ = crate::server::http::write_answer(&mut stream, status, &body, None);
            });
        }
    });
}

fn proxy_for(upstream: crate::HttpStore) -> Served {
    Served::serving(
        crate::Server::new(upstream, super::config()).unwrap(),
        (),
        std::path::PathBuf::new(),
        None,
    )
}

fn assert_proxied_reindex(target_is_proxy: bool) {
    let (listener, addr, url, stop) = bind_loopback_stop();
    let stopping = std::sync::Arc::clone(&stop);
    let (signal_tx, signal_rx) = std::sync::mpsc::channel();
    let (projected, peer_done) = std::sync::mpsc::channel();
    let pause_tx = signal_tx.clone();
    let serving = std::thread::spawn(move || {
        serve_pausing_rebuild(listener, stopping, pause_tx, peer_done);
    });
    let _stop_server = StopOnDrop::new(stop, addr, serving);

    let upstream = crate::HttpStore::connect(&url, super::token(Scope::Admin)).unwrap();
    let proxy = proxy_for(upstream.clone());
    let (target, source) = if target_is_proxy {
        (
            proxy.client(Scope::Admin),
            crate::HttpStore::connect(&url, super::token(Scope::Read)).unwrap(),
        )
    } else {
        (upstream, proxy.client(Scope::Read))
    };

    let rebuilding = std::thread::spawn(move || {
        let _ = signal_tx.send(RebuildSignal::Finished(target.rebuild_from(&source)));
    });
    wait_for_rebuild_pause(&signal_rx);
    let peer = crate::HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let ev = start(&journal(&peer), "run-peer");
    peer.apply_envelopes("run-peer", Some(&manifest("feat")), &[ev])
        .unwrap();
    projected.send(()).unwrap();

    let count = wait_for_rebuild_finish(&signal_rx);
    rebuilding.join().unwrap();
    let rows = peer.list_runs().unwrap();
    drop(proxy);

    assert_eq!(count, 1);
    assert_eq!(
        rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        vec!["run-peer"]
    );
}

#[test]
fn reindex_from_a_proxy_source_rebuilds_inside_the_projection_transaction() {
    assert_proxied_reindex(false);
}

#[test]
fn reindex_into_a_proxy_target_rebuilds_inside_the_projection_transaction() {
    assert_proxied_reindex(true);
}

fn assert_remote_op(err: &StoreError, expected_op: &str) {
    assert!(
        matches!(http_refusal(err), Some(HttpStoreError::Remote { op, .. }) if *op == expected_op),
        "expected Remote({expected_op:?}), got {err:?}"
    );
}

#[test]
fn a_proxy_refuses_identity_and_rebuild_when_its_upstream_is_unreachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    drop(listener);
    let dead = crate::HttpStore::connect(&dead_url, super::token(Scope::Admin)).unwrap();
    let proxy = proxy_for(dead);
    let admin = proxy.client(Scope::Admin);
    assert_remote_op(&admin.remote_log_id().unwrap_err(), "identity");

    let live = Served::split();
    assert_remote_op(
        &admin.rebuild_from(&live.client(Scope::Read)).unwrap_err(),
        "rebuild-from",
    );
}

#[test]
fn a_proxy_keeps_the_accepted_log_identity_when_upstream_restarts_on_another_log() {
    let source_a = Served::split();
    start(&journal(&source_a.client(Scope::Worker)), "run-a");
    let id_a = source_a
        .client(Scope::Read)
        .remote_log_id()
        .unwrap()
        .unwrap();
    let source_a_admin = source_a.client(Scope::Admin);

    let (listener, addr, url, stop) = bind_loopback_stop();
    let stopping = std::sync::Arc::clone(&stop);
    let seen_b = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Vec<u8>)>::new()));
    let seen_b_writer = std::sync::Arc::clone(&seen_b);

    let serving = std::thread::spawn(move || {
        let first = crate::Server::new(source_a_admin, super::config()).unwrap();
        if let Ok((stream, _)) = listener.accept() {
            if !stopping.load(std::sync::atomic::Ordering::SeqCst) {
                first.connection(stream);
            }
        }
        drop(first);

        let log_b = super::split_server(super::Split::new());
        for stream in listener.incoming().flatten() {
            if stopping.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let mut stream = stream;
            let Ok(request) = crate::server::http::read_request(&mut stream, 1 << 20, |_| true)
            else {
                continue;
            };
            seen_b_writer
                .lock()
                .unwrap()
                .push((request.path.clone(), request.body.clone()));
            let Reply::Whole(status, body) = log_b.answer(&request, uuid::Uuid::new_v4()) else {
                panic!("expected a whole response");
            };
            let _ = crate::server::http::write_answer(&mut stream, status, &body, None);
        }
    });
    let _stop_server = StopOnDrop::new(stop, addr, serving);

    let upstream = crate::HttpStore::connect(&url, super::token(Scope::Admin)).unwrap();
    let proxy = proxy_for(upstream);
    let err = proxy
        .client(Scope::Admin)
        .rebuild_from(&source_a.client(Scope::Read))
        .unwrap_err();
    assert!(PortRefusal::DifferentLog.matches(&err), "{err:?}");

    let rebuild_path = Op::Projection(crate::op::ProjectionOp::RebuildFrom).path();
    let seen = seen_b.lock().unwrap();
    let rebuild_req = seen
        .iter()
        .find(|(path, _)| path == &rebuild_path)
        .expect("log B should receive the forwarded served rebuild");
    assert!(
        matches!(
            serde_json::from_slice::<crate::body::RequestBody<crate::body::RebuildReq>>(
                &rebuild_req.1
            ),
            Ok(req) if matches!(req.body, crate::body::RebuildReq::Served { id } if id.0 == id_a)
        ),
        "expected Served(id_a), got {:?}",
        String::from_utf8_lossy(&rebuild_req.1)
    );
    drop(proxy);
}

#[test]
fn a_cross_server_rebuild_on_one_database_with_mismatched_identities_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        let server = crate::Server::with_ports(
            super::Split::open(dir.path()),
            super::split_ports,
            super::config(),
        )
        .unwrap();
        Served::serving(server, (), dir.path().join("queue.db"), None)
    };
    let (s1, s2) = (open(), open());
    let target = s1.client(Scope::Admin);
    let ev = start(&journal(&target), "run-shared");
    target
        .apply_envelopes("run-shared", Some(&manifest("feat")), &[ev])
        .unwrap();

    let err = target.rebuild_from(&s2.client(Scope::Read)).unwrap_err();
    assert!(PortRefusal::DifferentLog.matches(&err), "{err:?}");
    assert_eq!(target.list_runs().unwrap().len(), 1);
}

struct HttpLogSplit {
    log: crate::HttpStore,
    projections: brokkr_store::ports::SqliteProjectionStore,
    coordination: brokkr_store::ports::SqliteCoordinationStore,
    _dir: tempfile::TempDir,
}

fn http_log_split_ports(split: &HttpLogSplit) -> crate::Ports<'_> {
    crate::Ports {
        event_log: &split.log,
        projections: &split.projections,
        coordination: &split.coordination,
    }
}

fn serve_http_log_target(log: crate::HttpStore) -> Served {
    let dir = tempfile::tempdir().unwrap();
    let projections =
        brokkr_store::ports::SqliteProjectionStore::open(dir.path().join("index.db")).unwrap();
    let coordination =
        brokkr_store::ports::SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let split = HttpLogSplit {
        log,
        projections,
        coordination,
        _dir: dir,
    };
    Served::serving(
        crate::Server::with_ports(split, http_log_split_ports, super::config()).unwrap(),
        (),
        std::path::PathBuf::new(),
        None,
    )
}

#[test]
fn a_split_http_log_target_refuses_rebuild_if_its_log_endpoint_switches_before_reads() {
    let source_a = Served::split();
    let ev_a = start(&journal(&source_a.client(Scope::Worker)), "run-a");
    let source_a_admin = source_a.client(Scope::Admin);

    let (listener, addr, url, stop) = bind_loopback_stop();
    let stopping = std::sync::Arc::clone(&stop);
    let serving = std::thread::spawn(move || {
        let first = crate::Server::new(source_a_admin, super::config()).unwrap();
        if let Some(stream) = accept_while_running(&listener, &stopping) {
            first.connection(stream);
        }
        drop(first);

        let log_b = super::split_server(super::Split::new());
        log_b.serve(&listener, &stopping);
    });
    let _stop_server = StopOnDrop::new(stop, addr, serving);

    let target =
        serve_http_log_target(crate::HttpStore::connect(&url, super::token(Scope::Admin)).unwrap());
    let admin = target.client(Scope::Admin);
    admin
        .apply_envelopes("run-a", Some(&manifest("feat")), &[ev_a])
        .unwrap();
    assert_eq!(admin.list_runs().unwrap().len(), 1);

    let err = admin
        .rebuild_from(&source_a.client(Scope::Read))
        .unwrap_err();
    assert!(PortRefusal::DifferentLog.matches(&err), "{err:?}");
    assert_eq!(
        admin.list_runs().unwrap(),
        vec![("run-a".into(), "feat".into(), "2026-12-10T00:00:01Z".into())]
    );
    drop(target);

    // Same split HTTP-log shape without a switch rebuilds cleanly against A.
    let target_ok = serve_http_log_target(source_a.client(Scope::Admin));
    assert_eq!(
        target_ok
            .client(Scope::Admin)
            .rebuild_from(&source_a.client(Scope::Read))
            .unwrap(),
        1
    );
    assert_eq!(target_ok.client(Scope::Read).list_runs().unwrap().len(), 1);
}

fn projected_ids(served: &Served) -> Vec<String> {
    served
        .client(Scope::Read)
        .list_runs()
        .unwrap()
        .into_iter()
        .map(|row| row.0)
        .collect()
}

fn raw_post(path: &str, scope: Scope, json_body: &str) -> Vec<u8> {
    format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json_body}",
        super::secret(scope),
        json_body.len()
    )
    .into_bytes()
}

/// Send the original v1 body without optional proof or identity fields,
/// disconnect before reading the reply, then retry exactly those bytes.
fn retry_legacy_fence<B: Send + 'static>(server: crate::Server<B>) {
    use brokkr_store::ports::CoordinationStore;
    use std::io::Write;

    let (done, finished) = std::sync::mpsc::channel();
    let served = Served::serving(
        server,
        (),
        Default::default(),
        Some((
            1,
            Box::new(move |server, stream| {
                server.connection(stream);
                done.send(()).unwrap();
            }),
        )),
    );
    let worker = served.client(Scope::Worker);
    let first = start(&journal(&worker), "legacy");
    let phase = next(&first, EventType::PhaseEntered, json!({"phase": "once"}));
    let body = json!({"body": {
        "run_id": "legacy", "head_seq": 1, "head_hash": first.event_hash,
        "envelopes": [phase], "fence": {"routes": [["openai", "responses"]], "now": 0}
    }});
    let request = raw_post(
        "/v1/event-log/append-envelopes",
        Scope::Worker,
        &body.to_string(),
    );
    let mut socket = std::net::TcpStream::connect(served.addr).unwrap();
    socket.write_all(&request).unwrap();
    drop(socket);
    finished
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let snapshot = || {
        assert_eq!(
            worker.head("legacy").unwrap(),
            (2, phase.event_hash.clone())
        );
        assert_eq!(worker.read_stream("legacy", 2).unwrap().len(), 1);
        assert!(worker.list_runs().unwrap().is_empty());
        assert_eq!(worker.pending_cooldown_runs().unwrap(), Vec::new());
    };
    snapshot();
    let reply = served.raw(&request);
    assert!(reply.starts_with("HTTP/1.1 409 "), "{reply}");
    let refusal: WireError = serde_json::from_str(reply.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert!(matches!(
        refusal.into_store("append-envelopes"),
        StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 2
        }
    ));
    snapshot();
}

#[test]
fn legacy_fenced_retry_after_disconnect_appends_once_on_shared_and_split_stores() {
    let pg = brokkr_store_pg::test_support::MockPgServer::start();
    let store = brokkr_store_pg::PgStore::connect(&pg.config()).unwrap();
    retry_legacy_fence(crate::Server::new(store, super::config()).unwrap());
    retry_legacy_fence(super::split_server(super::Split::new()));
}

#[test]
fn a_shipped_rebuild_carrying_expected_log_id_is_refused_without_touching_projections() {
    use crate::body::{RebuildReq, RequestBody, ShippedRun};
    use crate::wire::Text;

    let upstream = Served::split();
    let ev_up = start(&journal(&upstream.client(Scope::Worker)), "run-upstream");
    upstream
        .client(Scope::Worker)
        .apply_envelopes("run-upstream", Some(&manifest("feat")), &[ev_up])
        .unwrap();
    let upstream_id = upstream
        .client(Scope::Read)
        .remote_log_id()
        .unwrap()
        .unwrap();

    let proxy_server = crate::Server::new(upstream.client(Scope::Admin), super::config()).unwrap();
    let proxy = Served::serving(proxy_server, (), std::path::PathBuf::new(), None);

    let mf = manifest("shipped");
    let make_shipped = |expected_log_id| {
        serde_json::to_string(&RequestBody {
            locks: Vec::new(),
            expected_log_id,
            body: RebuildReq::Shipped {
                runs: vec![ShippedRun {
                    run_id: "run-shipped".into(),
                    manifest: mf.clone(),
                    metadata: None,
                    events: vec![started("run-shipped", &mf)],
                }],
            },
        })
        .unwrap()
    };

    let refused = proxy.raw(&raw_post(
        "/v1/projection/rebuild-from",
        Scope::Admin,
        &make_shipped(Some(Text(upstream_id))),
    ));
    assert!(refused.starts_with("HTTP/1.1 400 "), "{refused}");
    assert!(refused.contains("expected_log_id"), "{refused}");
    assert_eq!(projected_ids(&upstream), vec!["run-upstream"]);

    // Without expected_log_id, the shipped rebuild projects exactly the runs shipped.
    let ok = proxy.raw(&raw_post(
        "/v1/projection/rebuild-from",
        Scope::Admin,
        &make_shipped(None),
    ));
    assert!(ok.starts_with("HTTP/1.1 200 "), "{ok}");
    assert_eq!(projected_ids(&upstream), vec!["run-shipped"]);
    drop(proxy);
}

#[test]
fn a_local_log_with_remote_projection_ships_runs_through_an_outer_proxy() {
    use brokkr_store::ports::{FsEventLog, SqliteCoordinationStore};

    struct LocalLogRemoteProj {
        log: FsEventLog,
        projections: crate::HttpStore,
        coordination: SqliteCoordinationStore,
    }

    let remote_proj = Served::split();
    let dir = tempfile::tempdir().unwrap();
    let middle_backend = LocalLogRemoteProj {
        log: FsEventLog::open(dir.path().join("runs")).unwrap(),
        projections: remote_proj.client(Scope::Admin),
        coordination: SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap(),
    };
    let middle_server = crate::Server::with_ports(
        middle_backend,
        |b| crate::Ports {
            event_log: &b.log,
            projections: &b.projections,
            coordination: &b.coordination,
        },
        super::config(),
    )
    .unwrap();
    let middle = Served::serving(middle_server, dir, std::path::PathBuf::new(), None);

    let outer_server = crate::Server::new(middle.client(Scope::Admin), super::config()).unwrap();
    let outer = Served::serving(outer_server, (), std::path::PathBuf::new(), None);

    // Seed a run in middle's local event log without projecting it remotely yet.
    let mf = manifest("local-feat");
    let ev = started("run-local", &mf);
    middle
        .client(Scope::Worker)
        .create_run_with_events("run-local", &mf, &[ev])
        .unwrap();
    assert!(remote_proj
        .client(Scope::Read)
        .list_runs()
        .unwrap()
        .is_empty());

    // Rebuilding through the outer proxy carries middle's expected_log_id;
    // middle verifies it against its local identity and does NOT set
    // SERVED_LOG_ID, so its remote HttpStore projection ships the local run.
    assert_eq!(journal(&outer.client(Scope::Admin)).reindex().unwrap(), 1);
    assert_eq!(projected_ids(&remote_proj), vec!["run-local"]);

    // A mismatched expected_log_id against middle's local log is still refused.
    let wrong_id = serde_json::json!({
        "expected_log_id": uuid::Uuid::nil().to_string(),
        "body": {}
    })
    .to_string();
    let refused = middle.raw(&raw_post(
        "/v1/event-log/list-run-ids",
        Scope::Read,
        &wrong_id,
    ));
    assert!(refused.starts_with("HTTP/1.1 409 "), "{refused}");
    assert!(refused.contains("different_log"), "{refused}");
    drop((outer, middle));
}

#[test]
fn http_checked_rebuild_refuses_callbacks_for_served_and_shipped_runs() {
    use brokkr_store::ports::RebuildCheck;

    let served = Served::split();
    let admin = served.client(Scope::Admin);
    let local = Local::new();
    let event = start(&journal(&admin), "run-a");
    admin.apply_envelopes("run-a", None, &[event]).unwrap();
    let destination = admin.list_runs().unwrap();
    assert_eq!(destination[0].0, "run-a");
    start(&journal(&local.ports), "run-b");

    let mut reject_run_a = |run_id: &str| {
        if run_id == "run-a" {
            Err(StoreError::UnknownHead { seq: 47 })
        } else {
            Ok(())
        }
    };
    for log in [&admin as &dyn EventLog, &local.ports] {
        let err = admin
            .rebuild_from_checked(log, RebuildCheck::Callback(&mut reject_run_a))
            .unwrap_err();
        super::assert_callback_unsupported(err);
        assert_eq!(admin.list_runs().unwrap(), destination);
    }
}

#[test]
fn a_request_carrying_the_upstream_log_id_is_served_under_that_id() {
    let upstream = Served::split();
    let source = upstream.client(Scope::Worker);
    let id = EventLog::remote_log_id(&source).unwrap().unwrap();
    start(&journal(&source), "run-carried");
    let proxy = proxy_for(upstream.client(Scope::Read));
    let listed =
        crate::client::with_served_log_id(id, || proxy.client(Scope::Read).list_run_ids()).unwrap();
    assert_eq!(listed, vec!["run-carried".to_string()]);
}
