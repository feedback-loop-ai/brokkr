//! Round 16 tests: every Muse row carrying `response_id` must name the
//! currently open or just-completed step, never a reused or unopened id.

use std::io::Cursor;

use serde_json::{json, Value};
use uuid::Uuid;

use super::*;

const OLD_ID: &str = "resp_6b1ddf8798c52b1dee8d4bc6";
const HIDDEN_ID: &str = "resp_hidden_never_created";

fn export_event_indices(doc: &Value, kind: &str) -> Vec<usize> {
    doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(index, event)| {
            (event["kind"] == "record"
                && event["envelope"]["payload_type"] == "runtime.session"
                && event["envelope"]["payload"]["event"]["kind"] == kind)
                .then_some(index)
        })
        .collect()
}

fn exported_response_id(doc: &Value, kind: &str, ordinal: usize) -> String {
    let indices = export_event_indices(doc, kind);
    doc["events"][indices[ordinal]]["envelope"]["payload"]["event"]["response_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn verify_mutated_export(kind: &str, ordinal: usize, response_id: &str) -> Result<(), Error> {
    let mut doc: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let indices = export_event_indices(&doc, kind);
    doc["events"][indices[ordinal]]["envelope"]["payload"]["event"]["response_id"] =
        json!(response_id);
    let bytes = serde_json::to_vec(&doc).unwrap();
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    proof::verify_export(&mut bytes.as_slice(), session, PIN, 7).map(|_| ())
}

fn rewrite_session_rows(mut rewrite: impl FnMut(&mut Value) -> bool) -> (String, usize) {
    let raw = recording("seat-hook-gate-updated.session.jsonl");
    let mut matched = 0usize;
    let mutated = raw
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if rewrite(&mut row) {
                matched += 1;
                return row.to_string();
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (mutated, matched)
}

fn mutate_session_response_id(kind: &str, ordinal: usize, response_id: &str) -> String {
    let mut seen = 0usize;
    let (mutated, _) = rewrite_session_rows(|row| {
        if row["payload_type"] == "runtime.session" && row["payload"]["event"]["kind"] == kind {
            let current = seen;
            seen += 1;
            if current == ordinal {
                row["payload"]["event"]["response_id"] = json!(response_id);
                return true;
            }
        }
        false
    });
    assert!(seen > ordinal, "recording has no {kind} row {ordinal}");
    mutated
}

fn read_mutated_session(kind: &str, ordinal: usize, response_id: &str) -> Result<(), Error> {
    let mutated = mutate_session_response_id(kind, ordinal, response_id);
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    proof::read_session_log(&mut Cursor::new(mutated.as_bytes()), session, PIN).map(|_| ())
}

fn synthetic_observe(event: Value) -> Result<(), Error> {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let row: Value = serde_json::from_str(&envelope(
        session,
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": "s1",
            "source_run_record_sequence": 1,
            "event": event,
        }),
    ))
    .unwrap();
    let mut steps = super::super::steps::Steps::default();
    steps.observe(&row, PIN, super::super::wire::JsonSource::SessionLog)
}

fn producer_facet_index(event: &Value) -> usize {
    event["payload"]["event"]["details"]["facets"]
        .as_array()
        .unwrap()
        .iter()
        .position(|facet| facet["kind"] == "producer")
        .unwrap()
}

fn recorded_status_sequences() -> (u64, u64) {
    let raw = recording("seat-hook-gate-updated.session.jsonl");
    let mut first_created = None;
    let mut first_completed = None;
    for line in raw.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["payload_type"] != "runtime.session" {
            continue;
        }
        let sequence = row["sequence"].as_u64().unwrap();
        match row["payload"]["event"]["kind"].as_str() {
            Some("model_response_created") if first_created.is_none() => {
                first_created = Some(sequence);
            }
            Some("model_completed") if first_completed.is_none() => {
                first_completed = Some(sequence);
            }
            _ => {}
        }
    }
    (first_created.unwrap(), first_completed.unwrap())
}

fn status_row_indices(doc: &Value, early: bool) -> Vec<usize> {
    let (first_created, first_completed) = recorded_status_sequences();
    doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(index, event)| {
            if event["kind"] != "record"
                || event["envelope"]["payload_type"] != "runtime.session"
                || event["envelope"]["payload"]["event"]["kind"] != "status"
                || event["envelope"]["payload"]["event"]["details"]["phase"] == "stream_succeeded"
            {
                return None;
            }
            let sequence = event["envelope"]["sequence"].as_u64()?;
            let matches = if early {
                sequence < first_created
            } else {
                sequence > first_completed
            };
            matches.then_some(index)
        })
        .collect()
}

fn mutate_status_export(index: usize, response_id: &str) -> Vec<u8> {
    let mut doc: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    doc["events"][index]["envelope"]["payload"]["event"]["details"]["facets"][0]["detail"]
        ["response_id"] = json!(response_id);
    serde_json::to_vec(&doc).unwrap()
}

fn mutate_status_session(sequence: u64, response_id: &str) -> String {
    let (mutated, matched) = rewrite_session_rows(|row| {
        if row["payload_type"] == "runtime.session"
            && row["payload"]["event"]["kind"] == "status"
            && row["sequence"] == json!(sequence)
        {
            let facet = producer_facet_index(row);
            row["payload"]["event"]["details"]["facets"][facet]["detail"]["response_id"] =
                json!(response_id);
            true
        } else {
            false
        }
    });
    assert_eq!(matched, 1, "no recorded status row at sequence {sequence}");
    mutated
}

#[test]
fn round16_status_producer_response_id_is_checked_in_every_phase() {
    let doc: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let early = status_row_indices(&doc, true);
    let between = status_row_indices(&doc, false);
    assert_eq!(early.len(), 1);
    assert!(!between.is_empty());
    let (_, first_completed) = recorded_status_sequences();

    // A non-succeeded status row carrying the active step's response id passes
    // in both durable sources.
    let between_index = between[0];
    let between_seq = doc["events"][between_index]["envelope"]["sequence"]
        .as_u64()
        .unwrap();
    let valid_export = mutate_status_export(between_index, OLD_ID);
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    proof::verify_export(&mut valid_export.as_slice(), session, PIN, 7).unwrap();
    let valid_session = mutate_status_session(between_seq, OLD_ID);
    proof::read_session_log(&mut Cursor::new(valid_session.as_bytes()), session, PIN).unwrap();

    // An unopened placeholder is refused in both sources, before and after
    // the first step completes.
    let early_index = early[0];
    let early_seq = doc["events"][early_index]["envelope"]["sequence"]
        .as_u64()
        .unwrap();
    assert!(early_seq < first_completed);
    for (index, sequence) in [(early_index, early_seq), (between_index, between_seq)] {
        let bad_export = mutate_status_export(index, HIDDEN_ID);
        assert!(matches!(
            proof::verify_export(&mut bad_export.as_slice(), session, PIN, 7),
            Err(Error::Export)
        ));
        let bad_session = mutate_status_session(sequence, HIDDEN_ID);
        assert!(matches!(
            proof::read_session_log(&mut Cursor::new(bad_session.as_bytes()), session, PIN),
            Err(Error::SessionLog)
        ));
    }
}

#[test]
fn round16_all_recorded_valid_turns_still_pass() {
    for name in [
        "seat-hook-gate-updated.session.jsonl",
        "seat-hook-gate.session.jsonl",
        "seat-hook-missing.session.jsonl",
    ] {
        let raw = recording(name);
        let session: Uuid = raw
            .lines()
            .find_map(|line| {
                serde_json::from_str::<Value>(line)
                    .ok()
                    .and_then(|row| row["stream"]["id"].as_str().map(str::to_owned))
            })
            .unwrap()
            .parse()
            .unwrap();
        proof::read_session_log(&mut Cursor::new(raw.as_bytes()), session, PIN)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    let export = recording("seat-hook-gate-updated.export.json");
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    proof::verify_export(&mut export.as_bytes(), session, PIN, 7).unwrap();

    let first = first_export().to_string();
    let live: Uuid = LIVE_SESSION.parse().unwrap();
    proof::verify_export(&mut first.as_bytes(), live, PIN, 1).unwrap();
}

#[test]
fn round16_tool_calls_committed_response_id_must_match_its_step() {
    let doc: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let first_id = exported_response_id(&doc, "assistant_tool_calls_committed", 0);
    let second_id = exported_response_id(&doc, "assistant_tool_calls_committed", 1);
    assert_eq!(first_id, OLD_ID);
    assert_ne!(first_id, second_id);

    // (a) Step 2's assistant_tool_calls_committed rewritten to step 1's id.
    assert!(matches!(
        verify_mutated_export("assistant_tool_calls_committed", 1, OLD_ID),
        Err(Error::Export)
    ));
    assert!(matches!(
        read_mutated_session("assistant_tool_calls_committed", 1, OLD_ID),
        Err(Error::SessionLog)
    ));

    // (b) Step 3's assistant_tool_calls_committed naming a never-created id.
    assert!(matches!(
        verify_mutated_export("assistant_tool_calls_committed", 2, HIDDEN_ID),
        Err(Error::Export)
    ));
    assert!(matches!(
        read_mutated_session("assistant_tool_calls_committed", 2, HIDDEN_ID),
        Err(Error::SessionLog)
    ));

    // An assistant_tool_calls_committed before any response is opened, or
    // without a response id at all, refuses too.
    assert!(matches!(
        synthetic_observe(json!({
            "kind": "assistant_tool_calls_committed",
            "response_id": OLD_ID
        })),
        Err(Error::SessionLog)
    ));
    assert!(matches!(
        synthetic_observe(json!({"kind": "assistant_tool_calls_committed"})),
        Err(Error::SessionLog)
    ));
}

#[test]
fn round16_reasoning_response_ids_must_match_their_step() {
    let doc: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let first_reasoning = exported_response_id(&doc, "reasoning_committed", 0);
    let second_reasoning = exported_response_id(&doc, "reasoning_committed", 1);
    let first_summary = exported_response_id(&doc, "reasoning_summary_committed", 0);
    assert_eq!(first_reasoning, OLD_ID);
    assert_ne!(first_reasoning, second_reasoning);
    assert_eq!(first_summary, first_reasoning);

    // (c) Step 2's reasoning_committed reusing step 1's id.
    assert!(matches!(
        verify_mutated_export("reasoning_committed", 1, OLD_ID),
        Err(Error::Export)
    ));
    assert!(matches!(
        read_mutated_session("reasoning_committed", 1, OLD_ID),
        Err(Error::SessionLog)
    ));

    // (d) The recorded reasoning_summary_committed reusing a later step's id
    // and naming an id no model_response_created ever opened.
    assert!(matches!(
        verify_mutated_export("reasoning_summary_committed", 0, &second_reasoning),
        Err(Error::Export)
    ));
    assert!(matches!(
        read_mutated_session("reasoning_summary_committed", 0, &second_reasoning),
        Err(Error::SessionLog)
    ));
    assert!(matches!(
        verify_mutated_export("reasoning_summary_committed", 0, HIDDEN_ID),
        Err(Error::Export)
    ));
    assert!(matches!(
        read_mutated_session("reasoning_summary_committed", 0, HIDDEN_ID),
        Err(Error::SessionLog)
    ));
    assert!(matches!(
        synthetic_observe(json!({"kind": "reasoning_summary_committed"})),
        Err(Error::SessionLog)
    ));
}

#[test]
fn round16_export_with_run_completed_but_zero_steps_is_refused() {
    let mut doc = first_export();
    let events = doc["events"].as_array_mut().unwrap();
    events.retain(|ev| {
        let kind = ev["envelope"]["payload"]["event"]["kind"]
            .as_str()
            .unwrap_or("");
        !matches!(
            kind,
            "status"
                | "model_response_created"
                | "model_completed"
                | "assistant_message_committed"
                | "assistant_tool_calls_committed"
                | "reasoning_committed"
                | "reasoning_summary_committed"
        )
    });
    let live: Uuid = LIVE_SESSION.parse().unwrap();
    let bytes = doc.to_string();
    assert!(matches!(
        proof::verify_export(&mut bytes.as_bytes(), live, PIN, 0),
        Err(Error::Export)
    ));
}
