//! The typed checkpoint reads every field a published seat-record contract
//! lets a checkpoint carry, and writes each back as it read it.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::error::Category;
use serde_json::{json, Value};

use super::{Checkpoint, Outcome, SessionRef};

/// The checkpoint properties `seat-record/v<version>` declares.
fn declared(version: u8) -> BTreeSet<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../contracts/seat-record.v{version}.schema.json"
    ));
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let properties = schema["$defs"]["checkpoint"]["properties"]
        .as_object()
        .or_else(|| schema["definitions"]["checkpoint"]["properties"].as_object())
        .unwrap();
    properties.keys().cloned().collect()
}

/// A checkpoint naming every field `seat-record/v10` declares.
fn every_field() -> Value {
    let sha = "a".repeat(64);
    let mut record = json!({
        "step": "seat-turn", "member": "judge", "model": "claude-opus",
        "boundary": "not applicable", "effort": "high", "turn": 2, "num_turns": 3,
        "input_tokens": 40, "output_tokens": 30, "cache_read_tokens": 20,
        "cache_write_tokens": 10, "cache_write_5m_tokens": 4, "cache_write_1h_tokens": 6,
        "reasoning_output_tokens": 12, "total_cost_usd": 0.5,
        "credits": 1.25, "original_credits": 2.5, "total_credits": 3.75,
        "billed_requests": 3, "context_usage_ratio": 0.103575,
        "model_usage": {"claude-opus": {"input_tokens": 40, "output_tokens": 30,
            "cache_read_tokens": 20, "cache_write_tokens": 10,
            "reasoning_output_tokens": 12, "cost_usd": 0.5, "credits": 3.75}},
        "session_id": "session-1",
        "transcript": {"kind": "claude-code", "locator": "s.jsonl", "home": "/home/h"},
        "root_session": {"kind": "claude-code", "id": "s1", "harness_version": "2.1.0",
            "wrapper_digest": sha, "persistent": true},
    });
    let rest = json!({
        "site_ref": sha, "instance_ref": sha, "tool": "Read", "capability": "web-fetch",
        "dialect": "claude-native", "call_id": "a1:c1", "call_state": "succeeded",
        "response_sha256": sha, "target": "src/lib.rs", "harness": "claude",
        "profile": "seat", "provider": "anthropic", "capture": "lanetally",
        "launch": "resumed", "resume_refusal": "nonpersistent-session",
        "sandbox": "workspace-write", "exit_code": -1, "outcome": "indeterminate",
        "session_ref": "session-1", "inner_checkpoints": 0, "step_name": "draft",
        "authored": "engine", "result": {"result": "pass"},
    });
    let object = record.as_object_mut().unwrap();
    object.extend(rest.as_object().unwrap().clone());
    record
}

#[test]
fn every_field_a_published_contract_declares_is_read_and_written_back() {
    let latest = declared(10);
    for version in 1..10 {
        let older = declared(version);
        assert!(
            older.is_subset(&latest),
            "v{version}: {:?}",
            &older - &latest
        );
    }
    let record = every_field();
    let named: BTreeSet<String> = record.as_object().unwrap().keys().cloned().collect();
    assert_eq!(named, latest);
    let read: Checkpoint = serde_json::from_value(record.clone()).unwrap();
    assert_eq!(read.effort.as_deref(), Some("high"));
    assert_eq!(read.reasoning_output_tokens, Some(12));
    assert_eq!(read.outcome, Some(Outcome::Indeterminate));
    assert_eq!(serde_json::to_value(&read).unwrap(), record);
}

#[test]
fn a_present_null_session_ref_is_kept_and_an_absent_one_is_none() {
    let named: Checkpoint = serde_json::from_value(json!({"session_ref": null})).unwrap();
    assert_eq!(named.session_ref, Some(SessionRef(None)));
    assert_eq!(
        serde_json::to_value(&named).unwrap(),
        json!({"session_ref": null})
    );
    let absent: Checkpoint = serde_json::from_value(json!({"step": "x"})).unwrap();
    assert_eq!(absent.session_ref, None);
}

#[test]
fn a_key_no_contract_declares_is_not_read_and_a_foreign_word_refuses_the_record() {
    let legacy: Checkpoint =
        serde_json::from_value(json!({"step": "x", "command": "print-secret"})).unwrap();
    assert_eq!(serde_json::to_value(&legacy).unwrap(), json!({"step": "x"}));
    for (field, word) in [
        ("outcome", "maybe"),
        ("boundary", "nowhere"),
        ("launch", "warm"),
    ] {
        let refused = serde_json::from_value::<Checkpoint>(json!({ field: word })).unwrap_err();
        assert_eq!(refused.classify(), Category::Data, "{field}");
    }
}
