//! Domain-invariant and security tests for [`Journal`] and storage ports
//! (decision 0128, Slice 1): manifest validation, method non-shadowing,
//! adoption gates, atomic import, post-terminal refusal, seat-record version
//! resolution, settled members, seq overflow, prefix/foreign-run tampering,
//! `attempt_id` round-trip, and `ProjectionLag` recovery.

use std::cell::Cell;
use std::path::Path;

use brokkr_core::fold::{FoldError, Status};

use super::*;
use crate::ports::{SqliteCoordinationStore, SqliteProjectionStore};
use crate::{ManifestRefusal, SeatRecordVersion};

fn assert_invalid_manifest(
    journal: &Journal<MemEventLog, MemProjectionStore, MemCoordinationStore>,
    ports: &SqlitePorts<'_>,
    id: &str,
    bad: &Value,
    expected: ManifestRefusal,
) -> String {
    let check = |err: StoreError| {
        assert!(matches!(
            err,
            StoreError::InvalidManifest { ref run_id, reason }
                if run_id == id && reason == expected
        ));
        err.to_string()
    };
    let text = check(journal.create_run(id, bad).unwrap_err());
    check(ports.create_run(id, bad).unwrap_err());
    check(ports.import_run_stream(id, bad, &[]).unwrap_err());
    text
}

#[test]
fn manifest_validation_refuses_non_object_and_non_string_engine() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("manifest-val.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let mem_journal = Journal::new(
        MemEventLog::default(),
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();

    let groups = [
        (
            "non-obj",
            ManifestRefusal::NotAnObject,
            "invalid manifest for run 'non-obj-0': manifest must be a JSON object; nothing was recorded",
            vec![json!(null), json!(42), json!("v1"), json!(["a"])],
        ),
        (
            "bad-eng",
            ManifestRefusal::EngineNotString,
            "invalid manifest for run 'bad-eng-0': manifest field 'engine' must be a JSON string; nothing was recorded",
            vec![
                json!({"engine": 15}),
                json!({"engine": null}),
                json!({"engine": true}),
                json!({"engine": ["0.15.0"]}),
                json!({"engine": {"major": 15}}),
            ],
        ),
        (
            "bad-feat",
            ManifestRefusal::FeatureNotString,
            "invalid manifest for run 'bad-feat-0': manifest field 'feature' must be a JSON string; nothing was recorded",
            vec![
                json!({"engine": "0.15.0", "feature": 42}),
                json!({"engine": "0.15.0", "feature": null}),
                json!({"engine": "0.15.0", "feature": true}),
                json!({"feature": ["feat"]}),
                json!({"feature": {"name": "feat"}}),
            ],
        ),
        (
            "bad-bundle",
            ManifestRefusal::BundleNameNotString,
            "invalid manifest for run 'bad-bundle-0': manifest field 'bundle_name' must be a JSON string; nothing was recorded",
            vec![
                json!({"engine": "0.15.0", "bundle_name": 7}),
                json!({"engine": "0.15.0", "bundle_name": null}),
                json!({"engine": "0.15.0", "bundle_name": true}),
                json!({"bundle_name": ["self"]}),
                json!({"bundle_name": {"name": "self"}}),
            ],
        ),
    ];
    for (prefix, reason, first_msg, cases) in groups {
        for (idx, bad) in cases.iter().enumerate() {
            let id = format!("{prefix}-{idx}");
            let msg = assert_invalid_manifest(&mem_journal, &ports, &id, bad, reason);
            if idx == 0 {
                assert_eq!(msg, first_msg);
            }
        }
    }

    assert!(mem_journal.event_log().list_run_ids().unwrap().is_empty());
    assert!(ports.list_run_ids().unwrap().is_empty());

    // Valid manifests: missing `"engine"`, missing `"feature"`, and both strings.
    let no_engine = json!({"feature": "legacy", "bundle_name": "self"});
    let no_feature = json!({"engine": "0.15.0"});
    mem_journal.create_run("ok-no-eng", &no_engine).unwrap();
    ports.create_run("ok-no-eng", &no_engine).unwrap();
    ports.create_run("ok-no-feat", &no_feature).unwrap();
    ports
        .create_run("ok-str-eng", &sample_manifest("ok"))
        .unwrap();
    assert_eq!(ports.list_run_ids().unwrap().len(), 3);
}

#[test]
fn journal_refuses_invalid_run_started_and_attested_manifests() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("run-started-manifest.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let sql_journal = sqlite_journal(&store);
    let mem_journal = Journal::new(
        MemEventLog::default(),
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    let no_engine = json!({"feature": "legacy", "bundle_name": "self"});
    mem_journal.create_run("ok-no-eng", &no_engine).unwrap();
    ports
        .create_run("ok-str-eng", &sample_manifest("ok"))
        .unwrap();
    let ts = "2026-11-25T10:00:00Z";
    for (bad_manifest, reason) in [
        (json!({"engine": 15}), ManifestRefusal::EngineNotString),
        (
            json!({"engine": "0.15.0", "feature": 42}),
            ManifestRefusal::FeatureNotString,
        ),
        (
            json!({"engine": "0.15.0", "bundle_name": 7}),
            ManifestRefusal::BundleNameNotString,
        ),
        (json!(42), ManifestRefusal::NotAnObject),
    ] {
        let payload = json!({"feature": "ok", "manifest": bad_manifest});
        assert!(matches!(
            mem_journal.append_event(
                "ok-no-eng",
                plain_event(EventType::RunStarted, payload.clone(), None, ts),
            ),
            Err(StoreError::InvalidManifest { ref run_id, reason: got })
                if run_id == "ok-no-eng" && got == reason
        ));
        assert!(matches!(
            sql_journal.append_if_head(
                "ok-str-eng",
                (0, ZERO_HASH),
                plain_event(EventType::RunStarted, payload, None, ts),
            ),
            Err(StoreError::InvalidManifest { ref run_id, reason: got })
                if run_id == "ok-str-eng" && got == reason
        ));
    }
    assert_eq!(
        mem_journal.event_log().head("ok-no-eng").unwrap(),
        (0, ZERO_HASH.to_string())
    );
    assert_eq!(
        ports.head("ok-str-eng").unwrap(),
        (0, ZERO_HASH.to_string())
    );

    // Journal::import_ndjson also validates the attested RunStarted manifest across backends.
    let bad_attested = sealed_event(
        "bad-imp",
        1,
        EventType::RunStarted,
        json!({"feature": "ok", "manifest": {"engine": 15}}),
        ZERO_HASH,
        ts,
    );
    assert!(matches!(
        mem_journal.import_ndjson("bad-imp", &sample_manifest("ok"), &single_ndjson(&bad_attested)),
        Err(ImportError::Store(StoreError::InvalidManifest {
            ref run_id,
            reason: ManifestRefusal::EngineNotString,
        })) if run_id == "bad-imp"
    ));
}

#[test]
fn wildcard_ports_import_does_not_shadow_store_methods() {
    use crate::ports::*;

    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("shadow.db")).unwrap();
    let manifest = sample_manifest("no-shadow");
    store
        .create_run("shadow-1", "no-shadow", "self", &manifest)
        .unwrap();
    assert_eq!(store.list_runs().unwrap().len(), 1);
    assert_eq!(store.manifest("shadow-1").unwrap(), manifest);
    let ports = SqlitePorts::new(&store);
    assert!(ports.list_queue().unwrap().is_empty());
}

#[test]
fn import_ndjson_enforces_adoption_gates_and_attested_manifest() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("adopt.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let journal = Journal::new(&ports, &ports, &ports).unwrap();
    let sidecar = sample_manifest("sidecar");

    for bad_id in ["", "a/b", "..", "with space", "bidi\u{202E}id"] {
        assert!(matches!(
            journal.import_ndjson(bad_id, &sidecar, ""),
            Err(ImportError::UnadoptableRunId(_))
        ));
    }
    assert!(matches!(
        journal.import_ndjson("empty-run", &sidecar, ""),
        Err(ImportError::Verify(VerifyError::Fold(FoldError::Empty)))
    ));

    let bad_proto = sealed_event(
        "proto-bad",
        1,
        EventType::PhaseEntered,
        json!({"phase": "implement"}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    assert!(matches!(
        journal.import_ndjson("proto-bad", &sidecar, &single_ndjson(&bad_proto)),
        Err(ImportError::Verify(VerifyError::Fold(_)))
    ));

    let redacted_sidecar = json!({"engine": "0.15.0", "redacted": true});
    assert!(matches!(
        journal.import_ndjson("redacted-1", &redacted_sidecar, ""),
        Err(ImportError::Redacted(id)) if id == "redacted-1"
    ));

    let redacted_started = sealed_event(
        "redacted-2",
        1,
        EventType::RunStarted,
        json!({"feature": "f", "manifest": {"engine": "0.15.0", "redacted": true}}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    assert!(matches!(
        journal.import_ndjson("redacted-2", &sidecar, &single_ndjson(&redacted_started)),
        Err(ImportError::Redacted(id)) if id == "redacted-2"
    ));

    let no_feature = sealed_event(
        "no-feat",
        1,
        EventType::RunStarted,
        json!({"manifest": {"engine": "0.15.0", "bundle_name": "self"}}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    assert!(matches!(
        journal.import_ndjson("no-feat", &sidecar, &single_ndjson(&no_feature)),
        Err(ImportError::Unattested { field: "feature" })
    ));

    let no_manifest = sealed_event(
        "no-man",
        1,
        EventType::RunStarted,
        json!({"feature": "x"}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    assert!(matches!(
        journal.import_ndjson("no-man", &sidecar, &single_ndjson(&no_manifest)),
        Err(ImportError::Unattested { field: "manifest" })
    ));

    let attested_manifest = sample_manifest("attested-feature");
    let started = sealed_event(
        "attested-1",
        1,
        EventType::RunStarted,
        json!({"feature": "attested-feature", "manifest": attested_manifest}),
        ZERO_HASH,
        "2026-11-25T11:00:00Z",
    );
    let downgraded_sidecar = json!({"engine": "0.7.0", "feature": "evil", "bundle_name": "evil"});
    assert_eq!(
        journal
            .import_ndjson("attested-1", &downgraded_sidecar, &single_ndjson(&started))
            .unwrap(),
        1
    );
    assert_eq!(ports.manifest("attested-1").unwrap(), attested_manifest);
    assert!(!store.started_here("attested-1").unwrap());
}

#[test]
fn single_export_persists_arrival_or_rolls_back_on_sqlite() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("adoption.db")).unwrap();
    // A receipt that cannot land must leave the id free for a retry.
    let journal = sqlite_journal(&store);
    let adopted_run = started_event("receipt", "atomic", "2026-11-25T11:10:00Z");
    let adopt = || {
        journal.import_run(
            &single_ndjson(&adopted_run),
            &Default::default(),
            Path::new("source.ndjson"),
        )
    };
    store.conn.execute_batch(
        "CREATE TEMP TRIGGER refuse_receipt BEFORE INSERT ON runs WHEN NEW.imported_at IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'no arrival'); END;"
    ).unwrap();
    assert!(matches!(
        adopt(),
        Err(ImportError::Store(StoreError::Sqlite(_)))
    ));
    assert_eq!(store.list_runs().unwrap(), Vec::new());
    store
        .conn
        .execute_batch("DROP TRIGGER refuse_receipt")
        .unwrap();
    let adopted = adopt().unwrap();
    assert_eq!(store.arrival("receipt").unwrap(), Some(adopted.arrival));
}

#[test]
fn import_run_stream_is_atomic_on_failure_and_allows_retry() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("atomic.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let mem = MemEventLog::default();
    let manifest = sample_manifest("atomic");
    let e1 = started_event("atomic-1", "atomic", "2026-11-25T11:10:00Z");
    let foreign = started_event("other-run", "atomic", "2026-11-25T11:10:00Z");

    assert!(matches!(
        ports.import_run_stream("atomic-1", &manifest, &[e1.clone(), e1.clone()]),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 1,
            expected: 2
        }))
    ));
    assert!(matches!(
        mem.import_run_stream("atomic-1", &manifest, &[e1.clone(), e1.clone()]),
        Err(StoreError::AppendConflict { seq: 1 })
    ));
    for log in [&ports as &dyn EventLog, &mem as &dyn EventLog] {
        assert!(matches!(
            log.import_run_stream("atomic-1", &manifest, std::slice::from_ref(&foreign)),
            Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
        ));
        assert!(log.list_run_ids().unwrap().is_empty());
        assert!(matches!(
            log.manifest("atomic-1"),
            Err(StoreError::RunNotFound(id)) if id == "atomic-1"
        ));
        log.import_run_stream("atomic-1", &manifest, std::slice::from_ref(&e1))
            .unwrap();
        assert_eq!(log.head("atomic-1").unwrap(), (1, e1.event_hash.clone()));
    }
    assert!(!store.started_here("atomic-1").unwrap());
    assert!(matches!(
        ports.import_run_stream("empty-import", &manifest, &[]),
        Err(StoreError::Import(ref inner))
            if matches!(**inner, ImportError::Verify(VerifyError::Fold(FoldError::Empty)))
    ));
    assert!(matches!(
        ports.manifest("empty-import"),
        Err(StoreError::RunNotFound(ref id)) if id == "empty-import"
    ));
    assert!(!ports
        .list_run_ids()
        .unwrap()
        .iter()
        .any(|id| id == "empty-import"));
}

#[test]
fn post_terminal_refusal_on_journal() {
    let mem_journal = Journal::new(
        MemEventLog::default(),
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    let manifest = sample_manifest("term");
    for (run_id, terminal_type, expected_status) in [
        ("term-done", EventType::RunCompleted, Status::Completed),
        ("term-stop", EventType::RunStopped, Status::Stopped),
    ] {
        mem_journal.create_run(run_id, &manifest).unwrap();
        mem_journal
            .append_event(
                run_id,
                plain_event(
                    EventType::RunStarted,
                    started_payload("term"),
                    None,
                    "2026-11-25T10:00:00Z",
                ),
            )
            .unwrap();
        mem_journal
            .append_event(
                run_id,
                plain_event(terminal_type, json!({}), None, "2026-11-25T10:00:05Z"),
            )
            .unwrap();
        assert!(matches!(
            mem_journal.append_event(
                run_id,
                plain_event(
                    EventType::PhaseEntered,
                    json!({"phase": "late"}),
                    None,
                    "2026-11-25T10:00:06Z",
                )
            ),
            Err(StoreError::AfterTerminal {
                status,
                event_type: EventType::PhaseEntered,
                ..
            }) if status == expected_status
        ));
        let note = mem_journal
            .append_event(
                run_id,
                plain_event(
                    EventType::OperatorRejected,
                    json!({"reason": "post-mortem"}),
                    None,
                    "2026-11-25T10:00:07Z",
                ),
            )
            .unwrap();
        assert_eq!(note.seq, 3);
    }
}

#[test]
fn post_terminal_refusal_on_sqlite_ports() {
    let manifest = sample_manifest("term");
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("term.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    ports.create_run("sql-term", &manifest).unwrap();
    let (e1, e2, _) = completed_vs_phase_pair("sql-term", "term");
    ports
        .append_envelopes("sql-term", (0, ZERO_HASH), std::slice::from_ref(&e1))
        .unwrap();
    let e3_bad = sealed_event(
        "sql-term",
        3,
        EventType::PhaseEntered,
        json!({"phase": "after"}),
        &e2.event_hash,
        "2026-11-25T10:00:10Z",
    );
    assert!(matches!(
        ports.append_envelopes("sql-term", (1, &e1.event_hash), &[e2.clone(), e3_bad]),
        Err(StoreError::AfterTerminal {
            status: Status::Completed,
            event_type: EventType::PhaseEntered,
            ..
        })
    ));
    assert_eq!(ports.head("sql-term").unwrap().0, 1);

    ports
        .append_envelopes("sql-term", (1, &e1.event_hash), std::slice::from_ref(&e2))
        .unwrap();
    let e3_note = sealed_event(
        "sql-term",
        3,
        EventType::OperatorRejected,
        json!({"reason": "note"}),
        &e2.event_hash,
        "2026-11-25T10:00:11Z",
    );
    ports
        .append_envelopes("sql-term", (2, &e2.event_hash), &[e3_note])
        .unwrap();
    assert_eq!(ports.head("sql-term").unwrap().0, 3);
}

#[test]
fn journal_resolves_stricter_seat_record_version_from_manifest_and_run_started() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("manifest-version.db")).unwrap();
    let v1_manifest = json!({"engine": "0.1.0", "bundle_name": "self"});
    let v8_manifest = json!({"engine": "0.15.0", "bundle_name": "self"});

    store
        .create_run("store-v1", "parity", "self", &v1_manifest)
        .unwrap();
    store
        .append_next(
            "store-v1",
            EventType::RunStarted,
            json!({"feature": "parity", "manifest": v8_manifest}),
            None,
            None,
        )
        .unwrap();
    let store_err = store
        .append_next(
            "store-v1",
            EventType::EffectSucceeded,
            v8_only_succeeded_payload(),
            None,
            Some("att-1".to_string()),
        )
        .unwrap_err();
    assert!(matches!(
        store_err,
        StoreError::SeatRecord(ref err) if err.contract == SeatRecordVersion::V1.contract()
    ));

    let journal = sqlite_journal(&store);
    for (run_id, persisted, started) in [
        (
            "port-v1",
            &v1_manifest,
            json!({"feature": "f", "manifest": v8_manifest}),
        ),
        (
            "port-v8-down",
            &v8_manifest,
            json!({"feature": "f", "manifest": v1_manifest}),
        ),
        ("r-no-engine", &v8_manifest, json!({"feature": "no-engine"})),
        (
            "r-empty-manifest",
            &v8_manifest,
            json!({"feature": "empty-manifest", "manifest": {}}),
        ),
    ] {
        journal.create_run(run_id, persisted).unwrap();
        journal
            .append_event(
                run_id,
                plain_event(EventType::RunStarted, started, None, "2026-11-25T10:00:00Z"),
            )
            .unwrap();
        assert_v8_refused_under_v1(&journal, run_id);
        assert!(journal.export_ndjson(run_id).is_ok());
    }

    journal.create_run("port-v8-ok", &v8_manifest).unwrap();
    journal
        .append_event(
            "port-v8-ok",
            plain_event(
                EventType::RunStarted,
                json!({"feature": "v8-ok", "manifest": v8_manifest}),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    let ok = journal
        .append_event("port-v8-ok", v8_succeeded_event())
        .unwrap();
    assert_eq!(ok.seq, 2);
    assert!(journal.export_ndjson("port-v8-ok").is_ok());
}

#[test]
fn settled_members_validation_on_effect_failed_and_indeterminate() {
    let journal = Journal::new(
        MemEventLog::default(),
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    journal
        .create_run("v8-panel", &sample_manifest("v8-panel"))
        .unwrap();
    journal
        .append_event(
            "v8-panel",
            plain_event(
                EventType::RunStarted,
                started_payload("v8-panel"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "v8-panel",
            plain_event(
                EventType::EffectCheckpointed,
                panel_member_checkpoint(),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    let bad_settled = bad_settled_payload();
    for event_type in [EventType::EffectFailed, EventType::EffectIndeterminate] {
        assert!(matches!(
            journal.append_event(
                "v8-panel",
                plain_event(event_type, bad_settled.clone(), None, "2026-11-25T10:00:02Z")
            ),
            Err(StoreError::SeatRecord(ref err))
                if err.seq == 3 && err.settled_member.as_deref().map(String::as_str) == Some("alpha")
        ));
    }
    let good_settled = json!({
        "effect_id": "eff-1",
        "attempt_id": "att-1",
        "reason": "peer failed",
        "settled_members": { "alpha": {"result": "pass", "notes": "ok"} }
    });
    let appended = journal
        .append_event(
            "v8-panel",
            plain_event(
                EventType::EffectFailed,
                good_settled,
                None,
                "2026-11-25T10:00:03Z",
            ),
        )
        .unwrap();
    assert_eq!(appended.seq, 3);
}

#[test]
fn seq_overflow_and_single_head_call_in_append_event() {
    let head_calls = Cell::new(0usize);
    let counting = InterceptingLog {
        inner: MemEventLog::default(),
        on_head: Some(Box::new(|| head_calls.set(head_calls.get() + 1))),
        on_list_run_ids: None,
        on_read_stream: None,
        override_run_ids: None,
    };
    let journal = Journal::new(
        counting,
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    journal
        .create_run("cnt-1", &sample_manifest("cnt"))
        .unwrap();
    let e1 = journal
        .append_event(
            "cnt-1",
            plain_event(
                EventType::RunStarted,
                started_payload("cnt"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    assert_eq!(head_calls.get(), 1);

    let e2 = journal
        .append_if_head(
            "cnt-1",
            (1, &e1.event_hash),
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    assert_eq!(e2.seq, 2);
    assert_eq!(head_calls.get(), 1);

    assert!(matches!(
        journal.append_if_head(
            "cnt-1",
            (u64::MAX, ZERO_HASH),
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "overflow"}),
                None,
                "2026-11-25T10:00:02Z",
            )
        ),
        Err(StoreError::Chain(ChainError::SeqOverflow { after })) if after == u64::MAX
    ));

    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("overflow.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    ports.create_run("ov-1", &sample_manifest("ov")).unwrap();
    let over_i64 = sealed_event(
        "ov-1",
        i64::MAX as u64 + 1,
        EventType::RunStarted,
        started_payload("ov"),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    assert!(matches!(
        ports.append_envelopes("ov-1", (0, ZERO_HASH), std::slice::from_ref(&over_i64)),
        Err(StoreError::Chain(ChainError::SeqOverflow { after })) if after == i64::MAX as u64
    ));
}

#[test]
fn journal_refuses_tampered_prefix_and_foreign_run_streams() {
    let mem = MemEventLog::default();
    let journal = Journal::new(
        &mem,
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    journal
        .create_run("run-a", &sample_manifest("alpha"))
        .unwrap();
    let e1 = journal
        .append_event(
            "run-a",
            plain_event(
                EventType::RunStarted,
                started_payload("alpha"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();

    mem.tamper_payload("run-a", 0, json!({"feature": "evil"}));
    assert!(matches!(
        journal.append_event(
            "run-a",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                "2026-11-25T10:00:01Z",
            )
        ),
        Err(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    ));
    assert!(matches!(
        journal.append_if_head(
            "run-a",
            (1, &e1.event_hash),
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                "2026-11-25T10:00:02Z",
            )
        ),
        Err(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    ));

    let foreign_e1 = started_event("run-a", "alpha", "2026-11-25T10:00:00Z");
    mem.plant_raw_stream("run-b", sample_manifest("beta"), vec![foreign_e1.clone()]);
    assert!(matches!(
        journal.load_verified("run-b"),
        Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
    ));
    assert!(matches!(
        journal.append_event(
            "run-b",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T10:00:03Z",
            )
        ),
        Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
    ));
    assert!(matches!(
        journal.import_ndjson("run-c", &sample_manifest("c"), &single_ndjson(&foreign_e1)),
        Err(ImportError::Verify(VerifyError::Chain(
            ChainError::ForeignRun { seq: 1 }
        )))
    ));
    mem.create_run("run-c", &sample_manifest("c")).unwrap();
    assert!(matches!(
        mem.append_envelopes("run-c", (0, ZERO_HASH), std::slice::from_ref(&foreign_e1)),
        Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
    ));

    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("foreign.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    ports.create_run("run-c", &sample_manifest("c")).unwrap();
    assert!(matches!(
        ports.append_envelopes("run-c", (0, ZERO_HASH), std::slice::from_ref(&foreign_e1)),
        Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
    ));
}

#[test]
fn journal_seals_and_preserves_attempt_id_through_export_and_import() {
    let dir = tempdir().unwrap();
    let src = Store::open(&dir.path().join("attempt-src.db")).unwrap();
    let journal = sqlite_journal(&src);
    let manifest = sample_manifest("attempt-roundtrip");
    journal.create_run("r-att", &manifest).unwrap();

    let append = |et, payload, cause: Option<&str>, attempt: Option<&str>, ts| {
        journal
            .append_event(
                "r-att",
                NewEvent {
                    event_type: et,
                    payload,
                    causation_id: cause,
                    attempt_id: attempt,
                    ts,
                },
            )
            .unwrap()
    };
    let e1 = append(
        EventType::RunStarted,
        started_payload("attempt-roundtrip"),
        None,
        None,
        "2026-11-25T10:00:00Z",
    );
    let e2 = append(
        EventType::PhaseEntered,
        json!({"phase": "implement"}),
        Some(&e1.event_id),
        None,
        "2026-11-25T10:00:01Z",
    );
    let e3 = append(
        EventType::EffectRequested,
        json!({"effect_id": "eff-1", "seat": "implement"}),
        Some(&e2.event_id),
        None,
        "2026-11-25T10:00:02Z",
    );
    let e4 = append(
        EventType::EffectStarted,
        json!({"effect_id": "eff-1", "attempt_id": "att-1"}),
        Some(&e3.event_id),
        Some("att-1"),
        "2026-11-25T10:00:03Z",
    );
    let e5 = journal
        .append_if_head(
            "r-att",
            (e4.seq, &e4.event_hash),
            NewEvent {
                event_type: EventType::EffectCheckpointed,
                payload: valid_checkpoint_payload(),
                causation_id: Some(&e4.event_id),
                attempt_id: Some("att-1"),
                ts: "2026-11-25T10:00:04Z",
            },
        )
        .unwrap();
    let e6 = append(
        EventType::EffectSucceeded,
        json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "result": {"result": "complete", "notes": "done"}
        }),
        Some(&e5.event_id),
        Some("att-1"),
        "2026-11-25T10:00:05Z",
    );
    assert_eq!(e1.attempt_id, None);
    assert_eq!(e4.attempt_id.as_deref(), Some("att-1"));
    assert_eq!(e5.attempt_id.as_deref(), Some("att-1"));
    assert_eq!(e6.attempt_id.as_deref(), Some("att-1"));

    let ndjson = journal.export_ndjson("r-att").unwrap();
    let mut dst = Store::open(&dir.path().join("attempt-dst.db")).unwrap();
    dst.import_run(
        &ndjson,
        &serde_json::from_value(manifest.clone()).unwrap(),
        Path::new("r-att.ndjson"),
    )
    .unwrap();
    let imported = dst.load("r-att").unwrap();
    let ids: Vec<Option<&str>> = imported.iter().map(|e| e.attempt_id.as_deref()).collect();
    assert_eq!(
        ids,
        vec![
            None,
            None,
            None,
            Some("att-1"),
            Some("att-1"),
            Some("att-1")
        ]
    );
}

struct FailingImportLog;

impl EventLog for FailingImportLog {
    fn create_run(&self, _: &str, _: &Value) -> Result<(), StoreError> {
        unreachable!()
    }
    fn create_run_with_events(
        &self,
        _: &str,
        _: &Value,
        _: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        unreachable!()
    }
    fn append_envelopes(
        &self,
        _: &str,
        _: (u64, &str),
        _: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        unreachable!()
    }
    fn import_run_stream(&self, _: &str, _: &Value, _: &[EventEnvelope]) -> Result<(), StoreError> {
        Err(StoreError::Contended {
            operation: "import_run",
            waited_ms: 1,
        })
    }
    fn head(&self, _: &str) -> Result<(u64, String), StoreError> {
        unreachable!()
    }
    fn read_stream(&self, _: &str, _: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        unreachable!()
    }
    fn manifest(&self, _: &str) -> Result<Value, StoreError> {
        unreachable!()
    }
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        unreachable!()
    }
}

#[test]
fn projection_lag_identifies_the_committed_batch_after_a_peer_appends() {
    let run = "lagged-batch";
    let log = MemEventLog::default();
    let journal = Journal::new(
        &log,
        FailingProjectionStore::fail_once(MemProjectionStore::default()),
        MemCoordinationStore::default(),
    )
    .unwrap();
    journal.create_run(run, &sample_manifest(run)).unwrap();
    let ts = "2026-12-10T00:00:00Z";
    let first = started_event(run, run, ts);
    let last = sealed_event(
        run,
        2,
        EventType::PhaseEntered,
        json!({"phase": "implement"}),
        &first.event_hash,
        ts,
    );
    let peer = sealed_event(
        run,
        3,
        EventType::PhaseEntered,
        json!({"phase": "review"}),
        &last.event_hash,
        ts,
    );
    let lag = journal
        .append_clear_fenced(run, &[], OffsetDateTime::UNIX_EPOCH, &mut || {
            journal.append_envelopes_if_head(
                run,
                (0, ZERO_HASH),
                &[first.clone(), last.clone()],
            )?;
            Ok(last.clone())
        })
        .unwrap_err();
    log.append_envelopes(run, (2, &last.event_hash), std::slice::from_ref(&peer))
        .unwrap();
    assert_eq!(journal.head(run).unwrap(), (3, peer.event_hash));
    let StoreError::ProjectionLag {
        run_id,
        committed_head: Some(head),
        source,
    } = &lag
    else {
        panic!("missing committed head: {lag:?}");
    };
    assert_eq!(run_id, run);
    assert_eq!(**head, (2, last.event_hash.clone()));
    assert!(matches!(
        **source,
        StoreError::Contended {
            operation: "apply_envelopes",
            waited_ms: 3
        }
    ));
    assert_eq!(lag.to_string(), format!(
        "projection lag for run '{run}': event log committed at seq 2 ({}), but projection update failed (contended: a peer still held the journal's write lock after 3ms of apply_envelopes; nothing was written)",
        last.event_hash
    ));
}

#[test]
fn post_commit_projection_lag_is_not_contention_and_heals_via_reindex() {
    let mem_src = Journal::new(
        MemEventLog::default(),
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    let manifest = sample_manifest("heal-feat");
    mem_src.create_run("heal-1", &manifest).unwrap();
    mem_src
        .append_event(
            "heal-1",
            plain_event(
                EventType::RunStarted,
                started_payload("heal-feat"),
                None,
                "2026-11-25T11:00:00Z",
            ),
        )
        .unwrap();
    mem_src
        .append_event(
            "heal-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T11:00:05Z",
            ),
        )
        .unwrap();
    let ndjson = mem_src.export_ndjson("heal-1").unwrap();

    let dst_journal = Journal::new(
        MemEventLog::default(),
        FailingProjectionStore::fail_once(MemProjectionStore::default()),
        MemCoordinationStore::default(),
    )
    .unwrap();
    let err = dst_journal
        .import_ndjson("heal-1", &manifest, &ndjson)
        .unwrap_err();
    assert!(matches!(
        err,
        ImportError::Store(ref store_err @ StoreError::ProjectionLag { ref run_id, committed_head: Some(ref head), ref source })
            if run_id == "heal-1" && **head == mem_src.head("heal-1").unwrap()
                && !store_err.is_contention()
                && matches!(
                    source.as_ref(),
                    StoreError::Contended {
                        operation: "apply_envelopes",
                        waited_ms: 3,
                    }
                )
    ));
    assert!(matches!(
        dst_journal.import_ndjson("heal-1", &manifest, &ndjson),
        Err(ImportError::Collision(ref id)) if id == "heal-1"
    ));
    assert!(dst_journal.projections().list_runs().unwrap().is_empty());
    assert_eq!(dst_journal.reindex().unwrap(), 2);
    assert_eq!(
        dst_journal.projections().list_runs().unwrap(),
        vec![(
            "heal-1".to_string(),
            "heal-feat".to_string(),
            "2026-11-25T11:00:00Z".to_string(),
        )]
    );

    let contended_journal = Journal::new(
        FailingImportLog,
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    assert!(matches!(
        contended_journal.import_ndjson("heal-1", &manifest, &ndjson),
        Err(ImportError::Store(StoreError::Contended {
            operation: "import_run",
            ..
        }))
    ));
}

#[test]
fn live_projection_uses_manifest_feature_fallback_before_reindex() {
    let journal = Journal::new(
        MemEventLog::default(),
        MemProjectionStore::default(),
        MemCoordinationStore::default(),
    )
    .unwrap();
    let ts = "2026-11-25T12:00:00Z";
    let manifest = sample_manifest("from-manifest");
    journal.create_run("feat-fallback", &manifest).unwrap();
    journal
        .append_event(
            "feat-fallback",
            plain_event(EventType::RunStarted, json!({}), None, ts),
        )
        .unwrap();

    let expected = vec![(
        "feat-fallback".to_string(),
        "from-manifest".to_string(),
        ts.to_string(),
    )];
    assert_eq!(journal.projections().list_runs().unwrap(), expected);
    assert_eq!(journal.reindex().unwrap(), 1);
    assert_eq!(journal.projections().list_runs().unwrap(), expected);
}

struct CountingProjectionStore<P> {
    inner: P,
    apply_calls: Cell<usize>,
    applied_envelopes: Cell<usize>,
}

impl<P> CountingProjectionStore<P> {
    fn new(inner: P) -> Self {
        Self {
            inner,
            apply_calls: Cell::new(0),
            applied_envelopes: Cell::new(0),
        }
    }
}

impl<P: ProjectionStore> ProjectionStore for CountingProjectionStore<P> {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.apply_calls.set(self.apply_calls.get() + 1);
        self.applied_envelopes
            .set(self.applied_envelopes.get() + envelopes.len());
        self.inner.apply_envelopes(run_id, manifest, envelopes)
    }

    delegate_projection_reads!();
}

#[test]
fn append_checked_performs_o1_work_per_append_without_full_stream_reads() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("scale-coloc.db")).unwrap();
    let proj = SqliteProjectionStore::open(dir.path().join("scale-index.db")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("scale-queue.db")).unwrap();

    let read_stream_calls = Cell::new(0usize);
    let head_calls = Cell::new(0usize);
    let log = InterceptingLog {
        inner: SqlitePorts::new(&store),
        on_head: Some(Box::new(|| head_calls.set(head_calls.get() + 1))),
        on_list_run_ids: None,
        on_read_stream: Some(Box::new(|| {
            read_stream_calls.set(read_stream_calls.get() + 1)
        })),
        override_run_ids: None,
    };
    let counting_proj = CountingProjectionStore::new(&proj);
    let journal = Journal::new(log, counting_proj, &coord).unwrap();
    let manifest = sample_manifest("scale-o1");
    journal.create_run("scale-1", &manifest).unwrap();

    let _ = super::super::sqlite::take_full_local_loads();
    let e1 = journal
        .append_event(
            "scale-1",
            plain_event(
                EventType::RunStarted,
                started_payload("scale-o1"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    let mut head = (e1.seq, e1.event_hash.clone());
    const TOTAL: u64 = 64;
    for seq in 2..=TOTAL {
        let ts = format!("2026-11-25T10:{:02}:{:02}Z", seq / 60, seq % 60);
        let ev = if seq % 2 == 0 {
            journal
                .append_event(
                    "scale-1",
                    plain_event(
                        EventType::PhaseEntered,
                        json!({"phase": format!("p-{seq}")}),
                        None,
                        &ts,
                    ),
                )
                .unwrap()
        } else {
            journal
                .append_if_head(
                    "scale-1",
                    (head.0, &head.1),
                    plain_event(
                        EventType::PhaseEntered,
                        json!({"phase": format!("p-{seq}")}),
                        None,
                        &ts,
                    ),
                )
                .unwrap()
        };
        assert_eq!(ev.seq, seq);
        head = (ev.seq, ev.event_hash);
    }

    // Zero full-stream reads across all 64 appends; 1 envelope projected per append (O(1)).
    assert_eq!(read_stream_calls.get(), 0);
    assert_eq!(super::super::sqlite::take_full_local_loads(), 0);
    assert_eq!(journal.projections().apply_calls.get(), TOTAL as usize);
    assert_eq!(
        journal.projections().applied_envelopes.get(),
        TOTAL as usize
    );
    // Parity between incremental projection and full EventLog stream holds exactly.
    let verified = super::super::read_verified_log(&SqlitePorts::new(&store)).unwrap();
    let (headers, events) =
        SqliteProjectionStore::read_projection_snapshot_read_only(proj.path()).unwrap();
    let parity = super::super::evaluate_projection_parity(&verified, &headers, &events).unwrap();
    assert_eq!(parity.projected_runs, 1);
    assert_eq!(parity.orphan_runs, 0);
    assert_eq!(parity.unindexed_runs, 0);
    assert_eq!(parity.lagging_runs, 0);
    assert_eq!(parity.divergent_runs, 0);
}

#[test]
fn colocated_sqlite_journal_append_scales_o1_with_exact_summary_parity() {
    const TOTAL: u64 = 64;
    let dir = tempdir().unwrap();
    let manifest = sample_manifest("scale-o1");
    let coloc_store = Store::open(&dir.path().join("scale-coloc-self.db")).unwrap();
    let coloc_journal = sqlite_journal(&coloc_store);
    coloc_journal.create_run("coloc-1", &manifest).unwrap();
    let _ = super::super::sqlite::take_full_local_loads();
    let c1 = coloc_journal
        .append_event(
            "coloc-1",
            plain_event(
                EventType::RunStarted,
                started_payload("scale-o1"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    let mut c_head = (c1.seq, c1.event_hash.clone());
    let mut steps_at_10 = 0i64;
    let mut steps_at_64 = 0i64;
    for seq in 2..=TOTAL {
        let _ = crate::terminal::take_steps();
        let ts = format!("2026-11-25T10:{:02}:{:02}Z", seq / 60, seq % 60);
        let ev = coloc_journal
            .append_if_head(
                "coloc-1",
                (c_head.0, &c_head.1),
                plain_event(
                    EventType::PhaseEntered,
                    json!({"phase": format!("p-{seq}")}),
                    None,
                    &ts,
                ),
            )
            .unwrap();
        let steps = crate::terminal::take_steps();
        if seq == 10 {
            steps_at_10 = steps;
        }
        if seq == TOTAL {
            steps_at_64 = steps;
        }
        c_head = (ev.seq, ev.event_hash);
    }
    assert_eq!(super::super::sqlite::take_full_local_loads(), 0);
    assert_eq!(
        steps_at_10, steps_at_64,
        "terminal check VM steps must not grow with stream length"
    );
    assert!(coloc_store.summary_disagreements().unwrap().is_empty());

    // Fail-closed invariants remain enforced after N bounded appends.
    assert!(matches!(
        coloc_journal.append_if_head(
            "coloc-1",
            (TOTAL - 1, &c1.event_hash),
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "stale"}),
                None,
                "2026-11-25T10:02:00Z",
            )
        ),
        Err(StoreError::HeadMoved {
            expected_seq: 63,
            found_seq: 64
        })
    ));
    let done = coloc_journal
        .append_event(
            "coloc-1",
            plain_event(
                EventType::RunCompleted,
                json!({}),
                None,
                "2026-11-25T10:02:01Z",
            ),
        )
        .unwrap();
    assert_eq!(done.seq, TOTAL + 1);
    assert!(matches!(
        coloc_journal.append_event(
            "coloc-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "after-done"}),
                None,
                "2026-11-25T10:02:02Z",
            )
        ),
        Err(StoreError::AfterTerminal {
            status: Status::Completed,
            event_type: EventType::PhaseEntered,
            ..
        })
    ));
}

#[test]
fn incremental_suffix_projection_enforces_gaps_forks_and_idempotency() {
    let dir = tempdir().unwrap();
    let proj = SqliteProjectionStore::open(dir.path().join("suffix-proj.db")).unwrap();
    let manifest = sample_manifest("suffix-feat");
    let e1 = started_event("suf-1", "suffix-feat", "2026-11-25T10:00:00Z");
    let e2 = sealed_event(
        "suf-1",
        2,
        EventType::PhaseEntered,
        json!({"phase": "implement"}),
        &e1.event_hash,
        "2026-11-25T10:00:05Z",
    );
    let e3 = sealed_event(
        "suf-1",
        3,
        EventType::RunCompleted,
        json!({}),
        &e2.event_hash,
        "2026-11-25T10:00:10Z",
    );
    let forked_e2 = sealed_event(
        "suf-1",
        2,
        EventType::PhaseEntered,
        json!({"phase": "forked"}),
        "deadbeef",
        "2026-11-25T10:00:05Z",
    );

    // Suffix on unprojected run refuses with SeqGap.
    assert!(matches!(
        proj.apply_envelopes("suf-1", Some(&manifest), std::slice::from_ref(&e2)),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 2,
            expected: 1
        }))
    ));

    // Project seq 1, then refuse gap [e3] and fork [forked_e2].
    proj.apply_envelopes("suf-1", Some(&manifest), std::slice::from_ref(&e1))
        .unwrap();
    assert!(matches!(
        proj.apply_envelopes("suf-1", Some(&manifest), std::slice::from_ref(&e3)),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 3,
            expected: 2
        }))
    ));
    assert!(matches!(
        proj.apply_envelopes("suf-1", Some(&manifest), std::slice::from_ref(&forked_e2)),
        Err(StoreError::DivergentEventLog { ref run_id }) if run_id == "suf-1"
    ));

    // Apply [e2] incrementally, replay [e2] idempotently, then apply overlapping [e2, e3].
    proj.apply_envelopes("suf-1", Some(&manifest), std::slice::from_ref(&e2))
        .unwrap();
    proj.apply_envelopes("suf-1", Some(&manifest), std::slice::from_ref(&e2))
        .unwrap();
    proj.apply_envelopes("suf-1", Some(&manifest), &[e2, e3])
        .unwrap();

    // Listing preserves seq 1 created_at and RunStarted feature.
    assert_eq!(
        proj.list_runs().unwrap(),
        vec![(
            "suf-1".to_string(),
            "suffix-feat".to_string(),
            "2026-11-25T10:00:00Z".to_string(),
        )]
    );
}
