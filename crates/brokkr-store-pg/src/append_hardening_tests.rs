//! Security-hold and review-residual regression tests for PostgreSQL bounded
//! head verification, canonical terminal/index enforcement, first `run/started`
//! resolution, per-attempt checkpoint filtering, and split-projection catch-up
//! (`#1515`).

use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use brokkr_core::fold::Status;
use brokkr_store::ports::{EventLog, Journal, NewEvent, ProjectionStore};
use brokkr_store::{SeatRecordVersion, StoreError};
use serde_json::{json, Value};

use crate::test_support::{sample_manifest, sealed_env, MockPgServer};
use crate::PgStore;

fn new_event(event_type: EventType, payload: Value, ts: &'static str) -> NewEvent<'static> {
    NewEvent {
        event_type,
        payload,
        causation_id: None,
        attempt_id: None,
        ts,
    }
}

fn v8_only_result_payload() -> Value {
    let root_session = json!({
        "kind": "custom-harness",
        "id": "019c4b7e",
        "harness_version": "1.2.3",
        "persistent": true,
    });
    json!({
        "effect_id": "eff-1",
        "attempt_id": "att-1",
        "result": { "step": "seat-turn", "model": "m", "root_session": root_session },
    })
}

fn start_mock_pg() -> (MockPgServer, PgStore) {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    (srv, store)
}

fn v8_starts_manifest() -> Value {
    json!({"engine": "0.18.0", "feature": "pg-starts", "bundle_name": "self"})
}

fn member_marker_checkpoint(attempt_id: &str, member: &str) -> Value {
    json!({
        "effect_id": "eff-1",
        "attempt_id": attempt_id,
        "checkpoint": {
            "step": "panel-member-finished",
            "outcome": "succeeded",
            "member": member,
            "authored": "engine",
        }
    })
}

fn invalid_settled_failed(attempt_id: &str, member: &str) -> Value {
    json!({
        "effect_id": "eff-1",
        "attempt_id": attempt_id,
        "reason": "member failed",
        "settled_members": { member: {"not_a_result": true} }
    })
}

#[test]
fn pg_head_and_append_refuse_missing_interior_row_and_broken_head_link() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = sample_manifest("pg-gap");
    journal.create_run("pg-gap-1", &manifest).unwrap();
    let e1 = journal
        .append_event(
            "pg-gap-1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-gap", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-gap-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "plan"}),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-gap-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "impl"}),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    let e4 = journal
        .append_event(
            "pg-gap-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                "2026-11-27T10:00:03Z",
            ),
        )
        .unwrap();

    // Delete interior row seq 2 while seq 3 and seq 4 stay intact at head -> row_count catches gap.
    {
        let mut db = srv.db.lock().unwrap();
        db.events.remove(&("pg-gap-1".into(), 2));
        db.events_jsonb.remove(&("pg-gap-1".into(), 2));
    }
    assert!(matches!(
        store.head("pg-gap-1"),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 4,
            expected: 3
        }))
    ));
    assert!(matches!(
        journal.append_if_head(
            "pg-gap-1",
            (4, &e4.event_hash),
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "review"}),
                "2026-11-27T10:00:04Z"
            ),
        ),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 4,
            expected: 3
        }))
    ));

    assert_pg_broken_head_link(&srv, &store, "pg-gap-1", &e1.event_hash);
}

fn insert_stored_event(db: &mut crate::test_support::MockDb, ev: &EventEnvelope) {
    let raw = serde_json::to_string(ev).unwrap();
    let key = (ev.run_id.clone(), ev.seq as i64);
    db.events_jsonb.insert(key.clone(), Some(raw.clone()));
    db.events.insert(
        key,
        (
            ev.event_type.as_str().into(),
            ev.event_hash.clone(),
            ev.previous_hash.clone(),
            ev.recorded_at.clone(),
            raw,
        ),
    );
}

fn assert_pg_broken_head_link(srv: &MockPgServer, store: &PgStore, run_id: &str, e1_hash: &str) {
    let e2 = sealed_env(
        run_id,
        2,
        e1_hash,
        EventType::PhaseEntered,
        json!({"phase": "plan"}),
        "2026-11-27T10:00:01Z",
    );
    let bad_e3 = sealed_env(
        run_id,
        3,
        e1_hash,
        EventType::PhaseEntered,
        json!({"phase": "tampered"}),
        "2026-11-27T10:00:02Z",
    );
    {
        let mut db = srv.db.lock().unwrap();
        db.events.remove(&(run_id.into(), 4));
        db.events_jsonb.remove(&(run_id.into(), 4));
        for ev in [&e2, &bad_e3] {
            insert_stored_event(&mut db, ev);
        }
    }
    assert!(matches!(
        store.head(run_id),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 3,
            prev_seq: 2
        }))
    ));
}

#[test]
fn pg_terminal_check_uses_canonical_envelope_and_creates_partial_index() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();

    assert_pg_canonical_schema_ddl(&srv);

    // Live run with NUL-bearing phase/entered events never matches terminal index or blocks appends.
    let manifest = sample_manifest("pg-term");
    journal.create_run("pg-term-1", &manifest).unwrap();
    journal
        .append_event(
            "pg-term-1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-term", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-term-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "live\u{0000}nul"}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-term-1",
            new_event(EventType::RunCompleted, json!({}), "2026-11-27T10:00:01Z"),
        )
        .unwrap();
    // Spoofed event_type + JSONB on live phase/entered (seq 2) never falsely blocks appends.
    {
        let mut db = srv.db.lock().unwrap();
        db.events.get_mut(&("pg-term-1".into(), 2)).unwrap().0 = "run/completed".into();
        db.events_jsonb.insert(
            ("pg-term-1".into(), 2),
            Some(r#"{"type":"run/completed"}"#.into()),
        );
    }
    // Tamper event_type alone, envelope alone, and both (with envelope = NULL):
    // canonical envelope_json still refuses post-terminal appends in every case.
    let orig_jsonb = srv
        .db
        .lock()
        .unwrap()
        .events_jsonb
        .get(&("pg-term-1".into(), 3))
        .cloned()
        .unwrap();
    for (tamper_type, tamper_jsonb) in [
        ("phase/entered", orig_jsonb),
        ("run/completed", Some(r#"{"type":"phase/entered"}"#.into())),
        ("phase/entered", None),
    ] {
        {
            let mut db = srv.db.lock().unwrap();
            db.events.get_mut(&("pg-term-1".into(), 3)).unwrap().0 = tamper_type.into();
            db.events_jsonb
                .insert(("pg-term-1".into(), 3), tamper_jsonb);
        }
        assert!(matches!(
            journal.append_event(
                "pg-term-1",
                new_event(
                    EventType::PhaseEntered,
                    json!({"phase": "illegal"}),
                    "2026-11-27T10:00:02Z"
                ),
            ),
            Err(StoreError::AfterTerminal {
                status: Status::Completed,
                event_type: EventType::PhaseEntered,
                ..
            })
        ));
    }

    assert_pg_nul_terminal_refusal(&srv, &journal, &manifest);
}

fn assert_pg_nul_terminal_refusal(
    srv: &MockPgServer,
    journal: &Journal<&PgStore, &PgStore, &PgStore>,
    manifest: &Value,
) {
    // NUL-containing run/stopped (JSONB envelope IS NULL) with tampered event_type also refuses.
    journal.create_run("pg-term-nul", manifest).unwrap();
    journal
        .append_event(
            "pg-term-nul",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-term", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-term-nul",
            new_event(
                EventType::RunStopped,
                json!({"reason": "halt\u{0000}now"}),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    // A lawful post-terminal NUL annotation at higher seq must not mask the earlier terminal event.
    journal
        .append_event(
            "pg-term-nul",
            new_event(
                EventType::OperatorRejected,
                json!({"command": "resume", "reason": "after\u{0000}term"}),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    {
        let mut db = srv.db.lock().unwrap();
        assert_eq!(db.events_jsonb.get(&("pg-term-nul".into(), 2)), Some(&None));
        assert_eq!(db.events_jsonb.get(&("pg-term-nul".into(), 3)), Some(&None));
        db.events.get_mut(&("pg-term-nul".into(), 2)).unwrap().0 = "phase/entered".into();
    }
    assert!(matches!(
        journal.append_event(
            "pg-term-nul",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "illegal"}),
                "2026-11-27T10:00:02Z"
            ),
        ),
        Err(StoreError::AfterTerminal {
            status: Status::Stopped,
            event_type: EventType::PhaseEntered,
            ..
        })
    ));
}

#[test]
fn pg_first_run_started_rule_never_skips_empty_initial_manifest() {
    let (_srv, store) = start_mock_pg();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let v8_manifest = v8_starts_manifest();

    // Seq 1 RunStarted({}) followed by batch [RunStarted(0.18.0), EffectSucceeded(v8)] -> refused under V1.
    journal.create_run("pg-s1", &v8_manifest).unwrap();
    let s1 = journal
        .append_event(
            "pg-s1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-starts", "manifest": {}}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    let s2 = sealed_env(
        "pg-s1",
        2,
        &s1.event_hash,
        EventType::RunStarted,
        json!({"feature": "pg-starts", "manifest": {"engine": "0.18.0"}}),
        "2026-11-27T10:00:01Z",
    );
    let s3 = sealed_env(
        "pg-s1",
        3,
        &s2.event_hash,
        EventType::EffectSucceeded,
        v8_only_result_payload(),
        "2026-11-27T10:00:02Z",
    );
    let err = store
        .append_envelopes("pg-s1", (1, &s1.event_hash), &[s2, s3])
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::SeatRecord(ref e) if e.contract == SeatRecordVersion::V1.contract()
    ));

    // Non-RunStarted at seq 1, RunStarted({}) at seq 2, RunStarted(0.18.0) at seq 3 -> still V1.
    journal.create_run("pg-s2", &v8_manifest).unwrap();
    journal
        .append_event(
            "pg-s2",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "pre"}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-s2",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-starts", "manifest": {}}),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-s2",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-starts", "manifest": {"engine": "0.18.0"}}),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    let err2 = journal
        .append_event(
            "pg-s2",
            new_event(
                EventType::EffectSucceeded,
                v8_only_result_payload(),
                "2026-11-27T10:00:03Z",
            ),
        )
        .unwrap_err();
    assert!(matches!(
        err2,
        StoreError::SeatRecord(ref e) if e.contract == SeatRecordVersion::V1.contract()
    ));
}

fn active_run_fixture() -> (MockPgServer, PgStore) {
    active_run_fixture_with_phase("implement\0")
}

fn active_run_fixture_with_phase(phase: &str) -> (MockPgServer, PgStore) {
    let (srv, store) = start_mock_pg();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = sample_manifest("active");
    journal.create_run("bare", &manifest).unwrap();
    for (run, end) in [
        ("open", None),
        ("done", Some(EventType::RunCompleted)),
        ("stopped", Some(EventType::RunStopped)),
    ] {
        journal
            .start_run(
                run,
                &manifest,
                new_event(
                    EventType::RunStarted,
                    json!({"manifest": manifest}),
                    "2026-11-27T10:00:00Z",
                ),
            )
            .unwrap();
        if let Some(kind) = end {
            journal
                .append_event(
                    run,
                    new_event(kind, json!({"summary": "end\0"}), "2026-11-27T10:00:01Z"),
                )
                .unwrap();
        }
    }
    journal
        .append_event(
            "open",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": phase}),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    {
        let mut db = srv.db.lock().unwrap();
        // Both candidate columns can misidentify the event.
        db.events.get_mut(&("open".into(), 1)).unwrap().0 = "run/stopped".into();
        db.events_jsonb.insert(("open".into(), 1), None);
        db.queries.clear();
    }
    (srv, store)
}

#[test]
fn pg_active_runs_use_canonical_index_candidates() {
    let (srv, store) = active_run_fixture();
    assert_eq!(store.list_active_run_ids().unwrap(), ["open"]);
    let mut db = srv.db.lock().unwrap();
    assert_eq!(db.queries.len(), 1);
    let query = &db.queries[0];
    assert!(query.contains(
        "SELECT DISTINCT ON (run_id) run_id, seq FROM brokkr_events ORDER BY run_id, seq ASC"
    ));
    assert!(query.ends_with("ORDER BY run_id, seq"));
    assert!(query.contains(&crate::schema::terminal_predicate()));
    db.events.get_mut(&("open".into(), 1)).unwrap().4 = "{".into();
    drop(db);
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Unparsed { seq: 1, .. })
    ));
}

#[test]
fn pg_active_runs_find_start_when_both_derived_types_lie() {
    let (srv, store) = active_run_fixture();
    let key = ("open".into(), 1);
    let mut db = srv.db.lock().unwrap();
    db.events.get_mut(&key).unwrap().0 = "phase/entered".into();
    db.events_jsonb
        .insert(key, Some(json!({"type": "phase/entered"}).to_string()));
    drop(db);
    assert_eq!(store.list_active_run_ids().unwrap(), ["open"]);
}

#[test]
fn pg_active_runs_preserve_database_order() {
    let (srv, store) = active_run_fixture();
    let journal = Journal::new(&store, &store, &store).unwrap();
    journal
        .start_run(
            "alpha",
            &sample_manifest("active"),
            new_event(
                EventType::RunStarted,
                json!({"manifest": sample_manifest("active")}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    srv.db.lock().unwrap().run_collation = crate::test_support::RunCollation::ReverseByteOrder;
    assert_eq!(
        store.list_run_ids().unwrap(),
        ["stopped", "open", "done", "bare", "alpha"]
    );
    assert_eq!(store.list_active_run_ids().unwrap(), ["open", "alpha"]);
}

fn append_stored_terminal(srv: &MockPgServer, run: &str) {
    let mut db = srv.db.lock().unwrap();
    let terminal = sealed_env(
        run,
        3,
        &db.events[&(run.into(), 2)].1,
        EventType::RunCompleted,
        json!({"summary": "end"}),
        "2026-11-27T10:00:02Z",
    );
    insert_stored_event(&mut db, &terminal);
}

fn missing_start_fixture() -> (MockPgServer, PgStore) {
    // A null JSONB envelope would also qualify under the terminal predicate.
    let (srv, store) = active_run_fixture_with_phase("implement");
    srv.db
        .lock()
        .unwrap()
        .events
        .remove(&("open".into(), 1))
        .unwrap();
    (srv, store)
}

fn assert_missing_start(store: &PgStore) {
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 2,
            expected: 1
        }))
    ));
}

#[test]
fn pg_active_runs_refuse_lone_second_row() {
    let (_srv, store) = missing_start_fixture();
    assert_missing_start(&store);
}

#[test]
fn pg_active_runs_refuse_missing_start_before_terminal() {
    let (srv, store) = missing_start_fixture();
    append_stored_terminal(&srv, "open");
    assert_missing_start(&store);
}

#[test]
fn pg_active_runs_keep_live_run_before_two_linked_terminals() {
    let (srv, store) = active_run_fixture();
    append_stored_terminal(&srv, "stopped");
    assert_eq!(store.list_active_run_ids().unwrap(), ["open"]);
    srv.db
        .lock()
        .unwrap()
        .events
        .remove(&("stopped".into(), 2))
        .unwrap();
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 3,
            prev_seq: 2
        }))
    ));
}

#[test]
fn pg_active_runs_require_genesis_predecessor() {
    let (srv, store) = active_run_fixture();
    {
        let mut db = srv.db.lock().unwrap();
        let row = db.events.get_mut(&("open".into(), 1)).unwrap();
        let mut start: EventEnvelope = serde_json::from_str(&row.4).unwrap();
        start.previous_hash = start.event_hash.clone();
        let start = start.sealed();
        row.1 = start.event_hash.clone();
        row.4 = serde_json::to_string(&start).unwrap();
    }
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 1,
            prev_seq: 0
        }))
    ));
}

#[test]
fn pg_active_runs_refuse_unsealed_terminal_candidates() {
    let (srv, store) = active_run_fixture();
    let key = ("done".to_owned(), 2);
    let terminal: EventEnvelope =
        serde_json::from_str(&srv.db.lock().unwrap().events[&key].4).unwrap();
    let missing = ("done".to_owned(), 1);
    let first = srv.db.lock().unwrap().events.remove(&missing).unwrap();
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 2,
            expected: 1
        }))
    ));
    srv.db.lock().unwrap().events.insert(missing, first);

    let mut broken = terminal.clone();
    broken.previous_hash = brokkr_core::canonical::ZERO_HASH.into();
    let mut bad_hash = terminal.clone();
    bad_hash.event_hash = "tampered".into();
    let mut foreign = terminal.clone();
    foreign.run_id = "open".into();
    let mut gap = terminal.clone();
    gap.seq = 3;
    let mut wrong_schema = terminal.clone();
    wrong_schema.event_schema_version = 2;

    for (event, sql_hash, expected) in [
        (
            broken.sealed(),
            None,
            ChainError::BrokenChain {
                seq: 2,
                prev_seq: 1,
            },
        ),
        (bad_hash, None, ChainError::BadHash { seq: 2 }),
        (
            terminal,
            Some("wrong SQL hash"),
            ChainError::BadHash { seq: 2 },
        ),
        (foreign.sealed(), None, ChainError::ForeignRun { seq: 2 }),
        (
            gap.sealed(),
            None,
            ChainError::SeqGap {
                seq: 3,
                expected: 2,
            },
        ),
        (
            wrong_schema.sealed(),
            None,
            ChainError::BadSchemaVersion { seq: 2, found: 2 },
        ),
    ] {
        {
            let mut db = srv.db.lock().unwrap();
            let row = db.events.get_mut(&key).unwrap();
            row.1 = sql_hash.unwrap_or(&event.event_hash).into();
            row.4 = serde_json::to_string(&event).unwrap();
        }
        let err = store.list_active_run_ids().unwrap_err();
        assert!(
            matches!(err, StoreError::Chain(ref actual) if *actual == expected),
            "{err:?}"
        );
    }
    let mut db = srv.db.lock().unwrap();
    let row = db.events.remove(&key).unwrap();
    db.events.insert(("done".into(), 0), row);
    drop(db);
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 0,
            expected: 1
        }))
    ));
}

#[test]
fn pg_first_run_started_returns_none_when_run_has_no_run_started() {
    let (_srv, store) = start_mock_pg();
    let journal = Journal::new(&store, &store, &store).unwrap();
    journal.create_run("pg-s3", &v8_starts_manifest()).unwrap();
    journal
        .append_event(
            "pg-s3",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "pre\u{0000}x"}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    assert!(matches!(
        store.list_active_run_ids(),
        Err(StoreError::Import(err)) if matches!(*err, brokkr_store::ImportError::Verify(
            brokkr_store::VerifyError::Fold(brokkr_core::FoldError::FirstEventNotRunStarted { seq: 1 })
        ))
    ));
    let err3 = journal
        .append_event(
            "pg-s3",
            new_event(
                EventType::EffectSucceeded,
                v8_only_result_payload(),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap_err();
    assert!(matches!(
        err3,
        StoreError::SeatRecord(ref e) if e.contract == SeatRecordVersion::V1.contract()
    ));
}

const SEAT_PROBE_PREDICATE: &str = "envelope IS NULL OR (envelope->>'type') IN ('effect/checkpointed', 'effect/succeeded', 'effect/failed', 'effect/indeterminate') OR event_type IN ('effect/checkpointed', 'effect/succeeded', 'effect/failed', 'effect/indeterminate')";

#[test]
fn pg_late_start_filters_candidates_and_checks_prior_records() {
    let (srv, store) = start_mock_pg();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let earlier = json!({"engine": "0.16.0"});
    let started = json!({"manifest": {"engine": "0.18.0"}});
    for (run, count, note, damaged) in [
        ("pg-late-valid", json!(5), "m", false),
        ("pg-late-invalid", json!(5.0), "m", false),
        ("pg-late-nul", json!(5.0), "m\0", false),
        ("pg-late-damaged", json!(5), "m", true),
    ] {
        journal.create_run(run, &earlier).unwrap();
        let phase = || (EventType::PhaseEntered, json!({"phase": "implement"}));
        let checkpoint = json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "note": note,
            "checkpoint": {"step": "seat-turn", "turn": 1, "output_tokens": count}
        });
        for (kind, payload) in [
            phase(),
            (EventType::EffectCheckpointed, checkpoint),
            phase(),
            phase(),
        ] {
            journal
                .append_event(run, new_event(kind, payload, "2026-11-27T10:00:00Z"))
                .unwrap();
        }
        let (seq, hash) = store.head(run).unwrap();
        let before = {
            let mut db = srv.db.lock().unwrap();
            let key = (run.into(), 2);
            if damaged {
                // Leave the stored hash intact but break the interior candidate's seal.
                let raw = &mut db.events.get_mut(&key).unwrap().4;
                let mut envelope: Value = serde_json::from_str(raw).unwrap();
                envelope["payload"]["checkpoint"]["output_tokens"] = json!(6);
                *raw = envelope.to_string();
            }
            if note.contains('\0') {
                // A missing JSONB representation must qualify even with a non-seat type tag.
                assert_eq!(db.events_jsonb[&key], None);
                db.events.get_mut(&key).unwrap().0 = "phase/entered".into();
            }
            db.queries.len()
        };
        let start = sealed_env(
            run,
            seq + 1,
            &hash,
            EventType::RunStarted,
            started.clone(),
            "2026-11-27T10:00:01Z",
        );
        let appended = store.append_envelopes(run, (seq, &hash), &[start]);
        let db = srv.db.lock().unwrap();
        let stream_queries: Vec<_> = db.queries[before..]
            .iter()
            .filter(|query| {
                query.starts_with("SELECT seq, event_hash, envelope_json")
                    || query.starts_with("SELECT run_id, seq, event_hash, envelope_json")
            })
            .collect();
        assert_eq!(
            stream_queries,
            [&format!("SELECT run_id, seq, event_hash, envelope_json, (SELECT p.event_hash FROM brokkr_events p WHERE p.run_id = e.run_id AND p.seq = e.seq - 1) FROM brokkr_events e WHERE run_id = $1 AND ({SEAT_PROBE_PREDICATE}) ORDER BY seq ASC")]
        );
        drop(db);
        if damaged {
            assert!(matches!(
                appended,
                Err(StoreError::Chain(ChainError::BadHash { seq: 2 }))
            ));
        } else if count.is_f64() {
            assert!(matches!(appended, Err(StoreError::SeatRecord(e))
                if e.seq == 2 && e.path == "/output_tokens" && e.contract == SeatRecordVersion::V9.contract()));
        } else {
            appended.unwrap();
            assert_eq!(store.head(run).unwrap().0, seq + 1);
            continue;
        }
        assert_eq!(store.head(run).unwrap(), (seq, hash));
    }
}

#[test]
fn pg_checkpoint_lookup_filters_by_target_attempt_id() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = json!({"engine": "0.18.0", "feature": "pg-cp", "bundle_name": "self"});
    journal.create_run("pg-cp-1", &manifest).unwrap();
    journal
        .append_event(
            "pg-cp-1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-cp", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-cp-1",
            new_event(
                EventType::EffectCheckpointed,
                member_marker_checkpoint("att-other", "m1"),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-cp-1",
            new_event(
                EventType::EffectCheckpointed,
                member_marker_checkpoint("att-target", "m2"),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    // Tamper redundant event_type on att-target checkpoint; JSONB index + canonical envelope_json still enforce m2.
    {
        let mut db = srv.db.lock().unwrap();
        db.events.get_mut(&("pg-cp-1".into(), 3)).unwrap().0 = "phase/entered".into();
    }

    assert_non_checkpoint_row_never_spoofs_mark(&srv, &journal, "pg-cp-1", "att-target");

    // m1 was marked only on att-other -> unmarked/admitted for att-target.
    journal
        .append_event(
            "pg-cp-1",
            new_event(
                EventType::EffectFailed,
                invalid_settled_failed("att-target", "m1"),
                "2026-11-27T10:00:03Z",
            ),
        )
        .unwrap();

    {
        let db = srv.db.lock().unwrap();
        assert!(db
            .queries
            .iter()
            .all(|q| !q.contains("envelope_json::json")));
        assert!(db.queries.iter().any(|q| {
            q.contains("envelope IS NOT NULL")
                && q.contains("attempt_id")
                && q.contains("= md5($2)")
        }));
        assert!(db.queries.iter().any(|q| {
            q == "SELECT seq, envelope_json FROM brokkr_events WHERE run_id = $1 AND envelope IS NULL ORDER BY seq ASC"
        }));
    }

    // m2 was marked on att-target -> refused with tampered event_type and also when envelope is NULL.
    for clear_jsonb in [false, true] {
        if clear_jsonb {
            srv.db
                .lock()
                .unwrap()
                .events_jsonb
                .insert(("pg-cp-1".into(), 3), None);
        }
        let err = journal
            .append_event(
                "pg-cp-1",
                new_event(
                    EventType::EffectFailed,
                    invalid_settled_failed("att-target", "m2"),
                    "2026-11-27T10:00:04Z",
                ),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            StoreError::SeatRecord(ref e) if e.settled_member.as_deref().map(String::as_str) == Some("m2")
        ));
    }
}

#[test]
fn pg_split_projection_catches_up_lag_and_repairs_missing_projected_row() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = sample_manifest("pg-cu");
    journal.create_run("pg-cu-1", &manifest).unwrap();
    let e1 = journal
        .append_event(
            "pg-cu-1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-cu", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();

    // Simulate crash between event_log commit (seq 2) and projection apply.
    let e2 = sealed_env(
        "pg-cu-1",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "plan"}),
        "2026-11-27T10:00:01Z",
    );
    store
        .append_envelopes("pg-cu-1", (1, &e1.event_hash), std::slice::from_ref(&e2))
        .unwrap();

    // Next Journal append (seq 3) catches up [2, 3] instead of returning ProjectionLag.
    let e3 = journal
        .append_event(
            "pg-cu-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "impl"}),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    assert_eq!(e3.seq, 3);
    let (_, parity) = store.inspect_doctor_snapshot().unwrap();
    let parity = parity.unwrap();
    assert_eq!((parity.lagging_runs, parity.divergent_runs), (0, 0));

    // Delete interior projected row seq 2 while projected head_seq = 3.
    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("pg-cu-1".into(), 2));
    let synthetic_e4 = sealed_env(
        "pg-cu-1",
        4,
        &e3.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "verify"}),
        "2026-11-27T10:00:03Z",
    );
    assert!(matches!(
        store.apply_envelopes("pg-cu-1", Some(&manifest), std::slice::from_ref(&synthetic_e4)),
        Err(StoreError::DivergentEventLog { ref run_id }) if run_id == "pg-cu-1"
    ));

    // Journal append (seq 4) heals the missing interior row and advances cleanly.
    let e4 = journal
        .append_event(
            "pg-cu-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                "2026-11-27T10:00:03Z",
            ),
        )
        .unwrap();
    assert_eq!(e4.seq, 4);
    let (_, parity) = store.inspect_doctor_snapshot().unwrap();
    let parity = parity.unwrap();
    assert_eq!((parity.lagging_runs, parity.divergent_runs), (0, 0));
}

#[test]
fn pg_checkpoint_handles_oversized_16kib_and_nul_attempt_ids() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = json!({"engine": "0.18.0", "feature": "pg-cp-big", "bundle_name": "self"});
    journal.create_run("pg-cp-big", &manifest).unwrap();
    journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-cp-big", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();

    let big_attempt = "a".repeat(16 * 1024);
    journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::EffectCheckpointed,
                member_marker_checkpoint(&big_attempt, "m-big"),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    let err_big = journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::EffectFailed,
                invalid_settled_failed(&big_attempt, "m-big"),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap_err();
    assert!(matches!(
        err_big,
        StoreError::SeatRecord(ref e) if e.settled_member.as_deref().map(String::as_str) == Some("m-big")
    ));

    let nul_attempt = "att\u{0000}nul";
    journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::EffectCheckpointed,
                member_marker_checkpoint(nul_attempt, "m-nul"),
                "2026-11-27T10:00:03Z",
            ),
        )
        .unwrap();
    let err_nul = journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::EffectFailed,
                invalid_settled_failed(nul_attempt, "m-nul"),
                "2026-11-27T10:00:04Z",
            ),
        )
        .unwrap_err();
    assert!(matches!(
        err_nul,
        StoreError::SeatRecord(ref e) if e.settled_member.as_deref().map(String::as_str) == Some("m-nul")
    ));

    // Clean attempt_id with NUL in a sibling checkpoint field (envelope IS NULL) is also enforced.
    let mut nul_sibling = member_marker_checkpoint("att-nul-sib", "m-sib");
    nul_sibling["note"] = json!("sib\u{0000}nul");
    journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::EffectCheckpointed,
                nul_sibling,
                "2026-11-27T10:00:05Z",
            ),
        )
        .unwrap();
    let err_sib = journal
        .append_event(
            "pg-cp-big",
            new_event(
                EventType::EffectFailed,
                invalid_settled_failed("att-nul-sib", "m-sib"),
                "2026-11-27T10:00:06Z",
            ),
        )
        .unwrap_err();
    assert!(matches!(
        err_sib,
        StoreError::SeatRecord(ref e) if e.settled_member.as_deref().map(String::as_str) == Some("m-sib")
    ));
}

#[test]
fn pg_head_snapshot_is_single_atomic_query_and_schema_matches_v3() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = sample_manifest("pg-atomic");
    journal.create_run("pg-atom-1", &manifest).unwrap();
    journal
        .append_event(
            "pg-atom-1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-atomic", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-atom-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "plan"}),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-atom-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "impl"}),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    let e4 = journal
        .append_event(
            "pg-atom-1",
            new_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                "2026-11-27T10:00:03Z",
            ),
        )
        .unwrap();

    // Measure exact SQL statements executed by store.head(): ONE atomic SELECT using live COUNT(*).
    let before = srv.db.lock().unwrap().queries.len();
    assert_eq!(store.head("pg-atom-1").unwrap(), (4, e4.event_hash.clone()));
    let head_queries: Vec<String> = srv.db.lock().unwrap().queries[before..]
        .iter()
        .filter(|q| q.starts_with("SELECT "))
        .cloned()
        .collect();
    assert_eq!(
        head_queries.len(),
        1,
        "head() must read live COUNT(*) + MIN(seq) + tip in a single atomic SELECT: {head_queries:?}"
    );
    assert!(
        head_queries[0].contains("COUNT(*)") && head_queries[0].contains("MIN(seq)"),
        "head() must compute live COUNT(*) and MIN(seq) from brokkr_events: {}",
        head_queries[0]
    );
    assert!(
        !head_queries[0].contains("event_count"),
        "head() must not read a writable brokkr_runs.event_count copy"
    );

    // Deleting an interior row fails closed immediately with SeqGap (no stale count copy).
    let removed = srv
        .db
        .lock()
        .unwrap()
        .events
        .remove(&("pg-atom-1".into(), 2))
        .unwrap();
    assert!(matches!(
        store.head("pg-atom-1"),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 4,
            expected: 3
        }))
    ));
    srv.db
        .lock()
        .unwrap()
        .events
        .insert(("pg-atom-1".into(), 2), removed);

    // Read-only connect succeeds on v0.17.0-compatible v3 schema without DDL or triggers.
    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert_eq!(ro.head("pg-atom-1").unwrap(), (4, e4.event_hash));

    assert_pg_extra_index_reconnect_and_repair(&srv);
}

fn assert_pg_extra_index_reconnect_and_repair(srv: &MockPgServer) {
    // Reconnecting with valid index definitions does not drop or recreate extra indexes.
    let before_reconnect = srv.db.lock().unwrap().queries.len();
    let _again = PgStore::connect(&srv.config()).unwrap();
    let reconnect_queries = srv.db.lock().unwrap().queries[before_reconnect..].to_vec();
    assert!(reconnect_queries.iter().all(|q| {
        !q.starts_with("DROP INDEX")
            && !q.contains("brokkr_events_checkpoint_attempt_idx")
            && !q.contains("brokkr_events_seat_candidates_idx")
    }));

    // A stale index definition (e.g. referencing envelope_json) is dropped and rebuilt.
    srv.db.lock().unwrap().index_defs.insert(
        ("public".into(), "brokkr_events_checkpoint_attempt_idx".into()),
        "CREATE INDEX brokkr_events_checkpoint_attempt_idx ON public.brokkr_events (run_id, (envelope_json::json ->> 'type'), seq)".into(),
    );
    let before_repair = srv.db.lock().unwrap().queries.len();
    let _repaired = PgStore::connect(&srv.config()).unwrap();
    let repair_queries = srv.db.lock().unwrap().queries[before_repair..].to_vec();
    assert!(repair_queries.iter().any(|q| {
        q == "DROP INDEX IF EXISTS \"public\".\"brokkr_events_checkpoint_attempt_idx\""
    }));
    assert!(repair_queries.iter().any(|q| {
        q.starts_with("CREATE INDEX IF NOT EXISTS brokkr_events_checkpoint_attempt_idx")
            && q.contains("md5(")
    }));
}

fn assert_pg_canonical_schema_ddl(srv: &MockPgServer) {
    let db = srv.db.lock().unwrap();
    let create_runs = db
        .queries
        .iter()
        .find(|q| q.starts_with("CREATE TABLE IF NOT EXISTS brokkr_runs"))
        .expect("brokkr_runs DDL must run");
    assert!(!create_runs.contains("event_count"));
    assert!(!create_runs.contains("brokkr_runs_event_count_chk"));
    let create_events = db
        .queries
        .iter()
        .find(|q| q.starts_with("CREATE TABLE IF NOT EXISTS brokkr_events"))
        .expect("brokkr_events DDL must run");
    assert!(create_events.contains("event_type TEXT NOT NULL,"));
    assert!(create_events.contains("envelope JSONB,"));
    assert!(!create_events.contains("GENERATED ALWAYS"));
    assert!(db.queries.iter().all(|q| !(q.contains("CREATE TRIGGER")
        && !q.contains("ON brokkr_worktrees"))
        && !q.contains("envelope_json::json")));
    let seat_index = format!(
        "CREATE INDEX IF NOT EXISTS brokkr_events_seat_candidates_idx ON brokkr_events (run_id, seq) WHERE {SEAT_PROBE_PREDICATE}"
    );
    assert!(db.queries.contains(&seat_index));
    let term_idx = db
        .queries
        .iter()
        .find(|q| q.starts_with("CREATE INDEX IF NOT EXISTS brokkr_events_terminal_idx"))
        .expect("terminal partial index must be created");
    assert!(term_idx.contains("envelope IS NULL"));
    assert!(term_idx.contains("(envelope->>'type') IN ("));
    assert!(db.queries.iter().any(|q| {
        q.starts_with("CREATE INDEX IF NOT EXISTS brokkr_events_started_idx")
            && q.contains("envelope IS NULL")
            && q.contains("(envelope->>'type') = 'run/started'")
    }));
    assert!(db.queries.iter().any(|q| {
        q.starts_with("CREATE INDEX IF NOT EXISTS brokkr_events_checkpoint_attempt_idx")
            && q.contains("md5(")
            && q.contains("(envelope->>'type') = 'effect/checkpointed'")
    }));
    assert!(db.queries.iter().any(|q| {
        q.starts_with("CREATE INDEX IF NOT EXISTS brokkr_events_nul_envelope_idx")
            && q.contains("WHERE envelope IS NULL")
    }));
}

fn assert_non_checkpoint_row_never_spoofs_mark(
    srv: &MockPgServer,
    journal: &Journal<&PgStore, &PgStore, &PgStore>,
    run_id: &str,
    attempt_id: &str,
) {
    let spoof_phase = journal
        .append_event(
            run_id,
            new_event(
                EventType::PhaseEntered,
                json!({
                    "phase": "spoof\u{0000}nul",
                    "attempt_id": attempt_id,
                    "checkpoint": {
                        "step": "panel-member-finished",
                        "outcome": "succeeded",
                        "member": "m-spoof",
                        "authored": "engine"
                    }
                }),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    srv.db.lock().unwrap().force_checkpoint_extra_rows.push((
        spoof_phase.seq as i64,
        serde_json::to_string(&spoof_phase).unwrap(),
    ));
    journal
        .append_event(
            run_id,
            new_event(
                EventType::EffectFailed,
                invalid_settled_failed(attempt_id, "m-spoof"),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();
    srv.db.lock().unwrap().force_checkpoint_extra_rows.clear();
}

#[test]
fn pg_read_stream_refuses_corrupt_rows_and_checkpoint_handles_missing_attempt_id() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = json!({"engine": "0.18.0", "feature": "pg-rs", "bundle_name": "self"});
    journal.create_run("pg-rs-1", &manifest).unwrap();
    let e1 = journal
        .append_event(
            "pg-rs-1",
            new_event(
                EventType::RunStarted,
                json!({"feature": "pg-rs", "manifest": manifest}),
                "2026-11-27T10:00:00Z",
            ),
        )
        .unwrap();
    // Checkpoint without attempt_id maps to empty attempt key and never matches "att-x".
    journal
        .append_event(
            "pg-rs-1",
            new_event(
                EventType::EffectCheckpointed,
                json!({"effect_id": "eff-1", "checkpoint": {"step": "other"}}),
                "2026-11-27T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "pg-rs-1",
            new_event(
                EventType::EffectFailed,
                invalid_settled_failed("att-x", "m1"),
                "2026-11-27T10:00:02Z",
            ),
        )
        .unwrap();

    // Corrupt rows refused by read_stream: RowBeforeChain, Unparsed, SeqGap, BadHash.
    srv.db.lock().unwrap().events.insert(
        ("pg-rs-1".into(), 0),
        (
            "run/started".into(),
            "h".into(),
            "p".into(),
            "t".into(),
            "{}".into(),
        ),
    );
    assert!(matches!(
        store.read_stream("pg-rs-1", 1),
        Err(StoreError::RowBeforeChain { seq: 0, .. })
    ));
    srv.db.lock().unwrap().events.remove(&("pg-rs-1".into(), 0));
    srv.db
        .lock()
        .unwrap()
        .events
        .get_mut(&("pg-rs-1".into(), 1))
        .unwrap()
        .4 = "not-json".into();
    assert!(matches!(
        store.read_stream("pg-rs-1", 1),
        Err(StoreError::Unparsed { seq: 1, .. })
    ));
    let mut wrong_seq = e1.clone();
    wrong_seq.seq = 9;
    srv.db
        .lock()
        .unwrap()
        .events
        .get_mut(&("pg-rs-1".into(), 1))
        .unwrap()
        .4 = serde_json::to_string(&wrong_seq).unwrap();
    assert!(matches!(
        store.read_stream("pg-rs-1", 1),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 9,
            expected: 1
        }))
    ));
    srv.db
        .lock()
        .unwrap()
        .events
        .get_mut(&("pg-rs-1".into(), 1))
        .unwrap()
        .4 = serde_json::to_string(&e1).unwrap();
    srv.db
        .lock()
        .unwrap()
        .events
        .get_mut(&("pg-rs-1".into(), 1))
        .unwrap()
        .1 = "tampered-hash".into();
    assert!(matches!(
        store.read_stream("pg-rs-1", 1),
        Err(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    ));
}

#[test]
fn pg_projection_refuses_seq_zero_schema_repairs_bad_indexes_and_mock_rejects_nul_jsonb() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = json!({"run_id": "pg-cov-1", "feature": "f"});
    journal.create_run("pg-cov-1", &manifest).unwrap();
    let e1 = journal
        .append_event(
            "pg-cov-1",
            new_event(
                EventType::RunStarted,
                json!({"manifest": manifest}),
                "2026-11-28T10:00:00Z",
            ),
        )
        .unwrap();

    // Projection refuses a stored projected_events row with seq < 1.
    srv.db.lock().unwrap().proj_events.insert(
        ("pg-cov-1".into(), 0),
        (
            e1.event_id.clone(),
            "run/started".into(),
            None,
            None,
            e1.event_hash.clone(),
            e1.recorded_at.clone(),
            "{}".into(),
        ),
    );
    assert!(matches!(
        store.apply_envelopes("pg-cov-1", Some(&manifest), std::slice::from_ref(&e1)),
        Err(StoreError::DivergentEventLog { .. })
    ));

    // Schema init drops and recreates an index with a forbidden token or wrong key order.
    for bad_def in [
        "CREATE INDEX brokkr_events_started_idx ON public.brokkr_events USING btree (run_id, seq) WHERE envelope IS NULL OR envelope_json IS NOT NULL OR event_type = 'run/started'",
        "CREATE INDEX brokkr_events_started_idx ON public.brokkr_events USING btree (seq, run_id) WHERE envelope IS NULL OR event_type = 'run/started'",
    ] {
        {
            let mut db = srv.db.lock().unwrap();
            db.queries.clear();
            db.index_defs.insert(
                ("public".into(), "brokkr_events_started_idx".into()),
                bad_def.into(),
            );
        }
        let _reopened = PgStore::connect(&srv.config()).unwrap();
        let db = srv.db.lock().unwrap();
        assert!(
            db.queries
                .iter()
                .any(|q| q.contains("DROP INDEX IF EXISTS \"public\".\"brokkr_events_started_idx\"")),
            "expected drop for bad index def: {bad_def}"
        );
    }

    // Mock JSONB column refuses \u0000 with SQLSTATE 22P05 if passed directly.
    let mut client = crate::wire::PgClient::connect(&srv.config()).unwrap();
    let err = client
        .query(
            "INSERT INTO brokkr_events (run_id, seq, event_type, event_hash, prev_hash, recorded_at, envelope, envelope_json) VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb, $8)",
            &[
                Some("pg-cov-1"),
                Some("2"),
                Some("run/started"),
                Some("h"),
                Some(&e1.event_hash),
                Some("2026-11-28T10:00:01Z"),
                Some(r#"{"k":"\u0000"}"#),
                Some(r#"{"k":"\u0000"}"#),
            ],
        )
        .unwrap_err();
    assert_eq!(err.sqlstate(), Some("22P05"));
}
