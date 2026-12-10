use super::*;
use crate::ports::{
    sqlite_probes::read_prior_seat_events, validate_append_batch, validate_seat_records, FsEventLog,
};
use tempfile::TempDir;

#[test]
fn only_the_first_run_start_revalidates_earlier_seat_records() {
    let manifest = json!({"engine": "0.17.0"});
    let prior = |tokens: Value| {
        sealed_event(
            "late-start",
            1,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "checkpoint": {"step": "seat-turn",
                "cache_write_tokens": 5, "cache_write_5m_tokens": 5, "output_tokens": tokens}}),
            ZERO_HASH,
            "2026-11-25T10:00:00Z",
        )
    };
    let valid = prior(json!(5));
    let invalid = prior(json!(5.0));
    let next = |prior: &EventEnvelope, kind, payload| {
        sealed_event(
            "late-start",
            2,
            kind,
            payload,
            &prior.event_hash,
            "2026-11-25T10:00:01Z",
        )
    };
    let phase = next(&invalid, EventType::PhaseEntered, json!({"phase": "work"}));
    assert!(matches!(
        validate_seat_records(&manifest, std::slice::from_ref(&invalid), &[phase]),
        Ok(())
    ));

    let started = |prior| next(prior, EventType::RunStarted, json!({"manifest": manifest}));
    assert!(matches!(
        validate_seat_records(&manifest, std::slice::from_ref(&valid), &[started(&valid)]),
        Ok(())
    ));
    assert!(matches!(
        validate_seat_records(&manifest, std::slice::from_ref(&invalid), &[started(&invalid)]),
        Err(StoreError::SeatRecord(error)) if error.seq == 1
            && error.path == "/output_tokens"
            && error.contract == SeatRecordVersion::V9.contract()
    ));
}

#[test]
fn a_prior_seat_candidate_with_a_tampered_sql_hash_is_refused() {
    let (_dir, mut store) = crate::tests::store();
    let run = "late-start";
    crate::test_support::opened(&mut store, run, "work", &[]);
    let checkpoint = crate::test_support::append(
        &mut store,
        run,
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "checkpoint": {"step": "seat-turn"}}),
    );
    store
        .conn
        .execute_batch("DROP TRIGGER events_append_only_update")
        .unwrap();
    assert_eq!(
        store
            .conn
            .execute(
                "UPDATE events SET event_hash = ?1 WHERE run_id = ?2 AND seq = ?3",
                rusqlite::params![ZERO_HASH, run, checkpoint.seq],
            )
            .unwrap(),
        1
    );
    assert!(matches!(
        read_prior_seat_events(&store.conn, run),
        Err(StoreError::Chain(ChainError::BadHash { seq })) if seq == checkpoint.seq
    ));
}

#[test]
fn validate_append_batch_checks_non_empty_existing_head_and_terminal_fence() {
    let manifest = json!({"engine": "0.17.0"});
    let started = sealed_event(
        "batch-run",
        1,
        EventType::RunStarted,
        json!({"manifest": manifest}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    let phase = sealed_event(
        "batch-run",
        2,
        EventType::PhaseEntered,
        json!({"phase": "work"}),
        &started.event_hash,
        "2026-11-25T10:00:01Z",
    );
    validate_append_batch(
        "batch-run",
        &manifest,
        std::slice::from_ref(&started),
        (1, &started.event_hash),
        std::slice::from_ref(&phase),
    )
    .expect("matching head on non-empty existing batch succeeds");
    assert!(matches!(
        validate_append_batch(
            "batch-run",
            &manifest,
            std::slice::from_ref(&started),
            (0, &started.event_hash),
            std::slice::from_ref(&phase),
        ),
        Err(StoreError::HeadMoved {
            expected_seq: 0,
            found_seq: 1
        })
    ));
    assert!(matches!(
        validate_append_batch(
            "batch-run",
            &manifest,
            std::slice::from_ref(&started),
            (1, ZERO_HASH),
            std::slice::from_ref(&phase),
        ),
        Err(StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 1
        })
    ));
}

#[test]
fn fs_event_log_revalidates_late_run_started_and_refuses_missing_events_file() {
    let dir = TempDir::new().unwrap();
    let log = FsEventLog::open(dir.path()).unwrap();
    let manifest = json!({"engine": "0.17.0"});
    log.create_run("fs-late", &manifest).unwrap();

    let first = sealed_event(
        "fs-late",
        1,
        EventType::PhaseEntered,
        json!({"phase": "work"}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    log.append_envelopes("fs-late", (0, ZERO_HASH), std::slice::from_ref(&first))
        .unwrap();

    let started = sealed_event(
        "fs-late",
        2,
        EventType::RunStarted,
        json!({"manifest": manifest}),
        &first.event_hash,
        "2026-11-25T10:00:01Z",
    );
    log.append_envelopes(
        "fs-late",
        (1, &first.event_hash),
        std::slice::from_ref(&started),
    )
    .unwrap();

    let run_dir = dir.path().join("fs-late");
    std::fs::remove_file(run_dir.join("events.ndjson")).unwrap();
    let _ = std::fs::remove_file(run_dir.join("tip.json"));
    assert!(log.read_stream("fs-late", 1).is_err());
}
