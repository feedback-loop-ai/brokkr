//! The exact bytes `import`, `verify-run` and `bridge` print (#346): a
//! value comparison ignores key order, so each document is pinned as the
//! string its verb writes.

use brokkr_core::fold::fold;
use brokkr_core::EventType;
use brokkr_store::Arrival;

use super::*;

#[test]
fn import_prints_the_adoption_in_these_bytes() {
    let adoption = Adoption {
        run_id: "run-1".into(),
        events: 3,
        head_hash: "ab".repeat(32),
        arrival: Arrival {
            imported_at: "2026-10-21T00:00:00Z".into(),
            imported_from: "exported/run-1.ndjson".into(),
        },
    };
    assert_eq!(
        serde_json::to_string_pretty(&adopted(&adoption)).unwrap(),
        r#"{
  "adopted": "byte-identical",
  "chain": "verified",
  "events": 3,
  "imported_at": "2026-10-21T00:00:00Z",
  "imported_from": "exported/run-1.ndjson",
  "journal_head_hash": "abababababababababababababababababababababababababababababababab",
  "run_id": "run-1"
}"#
    );
}

#[test]
fn verify_run_prints_the_chain_and_the_state_in_these_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("verify-run.db");
    let mut store = Store::open(&db_path).unwrap();
    store
        .create_run(
            "run",
            "feature",
            "bundle",
            &json!({"bundle_name": "bundle"}),
        )
        .unwrap();
    store
        .append_next(
            "run",
            EventType::RunStarted,
            json!({"feature": "feature"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            "run",
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    let events = store.load("run").unwrap();
    let state = fold(&events).unwrap();
    assert_eq!(
        serde_json::to_string_pretty(&verified(&state, &events, None)).unwrap(),
        r#"{
  "chain": "verified",
  "state": {
    "consecutive_failures": {},
    "cursor": "RequestEffect",
    "detail": null,
    "ending": null,
    "ending_cited": null,
    "feature": "feature",
    "last_decision": null,
    "late_tail": null,
    "park_reason": null,
    "phase": "work",
    "run_id": "run",
    "seq": 2,
    "standing": "running",
    "status": "running",
    "status_word": "running",
    "strategy": null,
    "wants": null
  },
  "verification": "integrity-only"
}"#
    );
}

#[test]
fn direct_verification_refuses_incompatible_trust_and_source_arguments() {
    for (file, db, key, pin) in [
        (true, false, false, true),
        (false, true, true, false),
        (false, true, false, true),
        (true, true, false, false),
        (false, false, false, false),
    ] {
        let error = verify_run(VerifyRunArgs {
            file: file.then(|| "journal".into()),
            db: db.then(|| "db".into()),
            verify_key: key.then(|| "key".into()),
            key_id: pin.then(|| "pin".into()),
        })
        .unwrap_err();
        assert!(error.is::<InvalidVerification>());
    }
}

#[test]
fn verify_journal_prints_the_verified_counts_in_these_bytes() {
    assert_eq!(
        serde_json::to_string_pretty(&verified_journal(Path::new("salvaged.db"), 2, 4)).unwrap(),
        r#"{
  "chains": "verified",
  "events": 4,
  "integrity": "ok",
  "journal": "salvaged.db",
  "projections": "verified",
  "runs": 2
}"#
    );
}

/// The bridge's line stays compact: one round, one line.
#[test]
fn a_bridge_round_prints_one_compact_line_in_these_bytes() {
    let report = SyncReport {
        registered: true,
        submitted: 4,
        replayed: 1,
        commands: 2,
        last_command_cursor: 9,
        last_forge_sequence: 7,
    };
    assert_eq!(
        serde_json::to_string(&round("run-1", &report)).unwrap(),
        r#"{"commands":2,"last_forge_sequence":7,"registered":true,"replayed":1,"run_id":"run-1","submitted":4}"#
    );
}

#[test]
fn import_refuses_unsupported_store_scheme() {
    let dir = tempfile::tempdir().unwrap();
    let error = import(
        dir.path(),
        ImportArgs {
            from: dir.path().join("run.ndjson"),
            target: crate::TargetArgs {
                store: Some("mysql://bad".into()),
                ..Default::default()
            },
        },
    )
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<crate::store_target::StoreTargetError>(),
        Some(crate::store_target::StoreTargetError::UnsupportedScheme)
    ));
}
