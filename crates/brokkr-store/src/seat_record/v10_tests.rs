//! Seat-record v10 (decision 0179): additive credits, billed requests and
//! the context usage ratio on checkpoints and results, and credits inside a
//! `model_usage` entry.

use super::*;
use serde_json::{json, Value};

fn judged(record: &Value, version: SeatRecordVersion) -> Result<(), SeatRecordError> {
    validate_seat_record(record, 7, version)
}

fn refused(version: SeatRecordVersion, path: &str) -> Result<(), SeatRecordError> {
    Err(SeatRecordError {
        seq: 7,
        path: path.into(),
        contract: version.contract(),
        settled_member: None,
    })
}

/// A billed turn, the session record after it and the result beside it, as
/// a harness that bills in credits writes them.
fn credited() -> [Value; 3] {
    [
        json!({
            "step": "seat-turn", "turn": 1, "model": "Fast", "effort": "not reported",
            "credits": 0.018, "original_credits": 0.02, "billed_requests": 1,
            "context_usage_ratio": 0.103_575
        }),
        json!({
            "step": "qoder-cli-session-finished", "model": "Fast", "num_turns": 1,
            "total_credits": 0.018, "billed_requests": 1, "context_usage_ratio": 1,
            "model_usage": {"fast": {"credits": 0.018}}
        }),
        json!({
            "result": "complete", "total_credits": 0.018, "billed_requests": 1,
            "context_usage_ratio": 0.103_575,
            "model_usage": {"fast": {"credits": 0.018, "cost_usd": 0.5, "input_tokens": 4}}
        }),
    ]
}

fn assert_v10_only(record: &serde_json::Value) {
    assert_eq!(judged(record, SeatRecordVersion::V10), Ok(()), "{record}");
    assert_eq!(
        judged(record, SeatRecordVersion::V9),
        refused(SeatRecordVersion::V9, "/"),
        "{record}"
    );
}

#[test]
fn v10_admits_credits_requests_and_the_context_ratio_and_v9_refuses_each() {
    for record in credited() {
        assert_v10_only(&record);
    }
    for (field, value) in [
        ("credits", json!(0.5)),
        ("original_credits", json!(0.5)),
        ("total_credits", json!(0.5)),
        ("billed_requests", json!(2)),
        ("context_usage_ratio", json!(0.5)),
        ("model_usage", json!({"fast": {"credits": 0.5}})),
    ] {
        let mut record = json!({"step": "seat-turn", "turn": 1});
        record[field] = value;
        assert_v10_only(&record);
    }
}

/// Zero is absence, never a measurement, and each figure keeps its bounds:
/// a record that writes 0 for an unknown is refused.
#[test]
fn v10_refuses_zero_negative_overfull_and_untyped_figures() {
    for (field, values) in [
        ("credits", vec![json!(0), json!(0.0), json!(-1), json!("1")]),
        ("original_credits", vec![json!(0), json!(-0.5)]),
        ("total_credits", vec![json!(0), json!(-0.5), json!(null)]),
        ("billed_requests", vec![json!(0), json!(-1), json!(1.5)]),
        (
            "context_usage_ratio",
            vec![json!(0), json!(1.000_001), json!(-0.1)],
        ),
        (
            "model_usage",
            vec![
                json!({"fast": {"credits": 0}}),
                json!({"fast": {"credits": 1, "total_credits": 1}}),
            ],
        ),
    ] {
        for value in values {
            let mut record = json!({"step": "seat-turn", "turn": 1});
            record[field] = value;
            assert_eq!(
                judged(&record, SeatRecordVersion::V10),
                refused(SeatRecordVersion::V10, "/"),
                "{record}"
            );
        }
    }
}

/// A turn's own credits belong to a turn: a checkpoint naming none, and a
/// result, which has none, are refused.
#[test]
fn v10_refuses_a_turns_credits_without_the_turn() {
    for field in ["credits", "original_credits"] {
        for mut record in [
            json!({"step": "qoder-cli-session-finished"}),
            json!({"result": "complete"}),
        ] {
            record[field] = json!(0.5);
            assert_eq!(
                judged(&record, SeatRecordVersion::V10),
                refused(SeatRecordVersion::V10, "/"),
                "{record}"
            );
        }
    }
}

/// v10 keeps v9's strict count decoding, for its own count and for v9's.
#[test]
fn v10_decodes_every_count_strictly() {
    for field in ["billed_requests", "num_turns", "output_tokens"] {
        let mut record = json!({"step": "qoder-cli-session-finished"});
        record[field] = json!(2);
        assert_eq!(judged(&record, SeatRecordVersion::V10), Ok(()), "{record}");
        record[field] = json!(2.0);
        assert_eq!(
            judged(&record, SeatRecordVersion::V10),
            refused(SeatRecordVersion::V10, &format!("/{field}")),
            "{record}"
        );
    }
}

/// The 0.20 line writes v10 and the lines before it keep v9, so one row is
/// admitted in a 0.20 journal and refused, as v9's violation, in a 0.19 one,
/// and the row v9 wrote reads under both.
#[test]
fn the_zero_twenty_line_writes_v10_and_the_nineteen_line_still_reads_v9() {
    for (engine, want) in [
        ("0.17.0", SeatRecordVersion::V9),
        ("0.19.9", SeatRecordVersion::V9),
        ("0.20.0-rc.1", SeatRecordVersion::V10),
        ("0.20.0", SeatRecordVersion::V10),
        ("0.21.0", SeatRecordVersion::V10),
        ("1.0.0", SeatRecordVersion::V10),
    ] {
        assert_eq!(SeatRecordVersion::of_engine(engine), want, "{engine}");
    }
    let (_dir, mut store) = crate::tests::store();
    let row = |checkpoint: Value| json!({"effect_id": "fx", "attempt_id": "attempt-1", "checkpoint": checkpoint});
    let checkpointed = brokkr_core::EventType::EffectCheckpointed;
    let [turn, ..] = credited();
    let v9 = json!({"step": "seat-turn", "turn": 1, "output_tokens": 5});
    super::tests::started_run(&mut store, "twenty", "0.20.0");
    for written in [v9.clone(), turn.clone()] {
        (store.append_next("twenty", checkpointed, row(written), None, None)).unwrap();
    }
    let exported = store.export_ndjson("twenty").unwrap();
    assert_eq!(crate::verify_export(&exported).unwrap().seq, 6);
    super::tests::started_run(&mut store, "nineteen", "0.19.0");
    (store.append_next("nineteen", checkpointed, row(v9), None, None)).unwrap();
    let crate::StoreError::SeatRecord(old) = store
        .append_next("nineteen", checkpointed, row(turn), None, None)
        .unwrap_err()
    else {
        panic!("a v10 figure in a 0.19 run is a seat-record refusal");
    };
    assert_eq!((old.contract, old.path.as_str()), (CONTRACT_V9, "/"));
}
