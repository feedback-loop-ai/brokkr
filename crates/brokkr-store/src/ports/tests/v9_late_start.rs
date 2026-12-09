use super::*;
use crate::ports::{sqlite_probes::read_prior_seat_events, validate_seat_records};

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
