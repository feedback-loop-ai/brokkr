use brokkr_core::agents_md::{AgentsMdStatus, SITES_FIELD};
use brokkr_core::canonical::sha256_bytes;
use brokkr_core::{EventEnvelope, EventType};
use serde_json::{json, Value};

use super::{AgentsMdCell, Index};
use crate::{run_view, SeatStatus};

fn envelope(seq: u64, kind: EventType, payload: Value) -> EventEnvelope {
    EventEnvelope {
        seq,
        event_type: kind,
        payload,
        run_id: "view-r1".into(),
        event_id: format!("view-ev-{seq}"),
        event_schema_version: 1,
        causation_id: None,
        correlation_id: "view-r1".into(),
        attempt_id: None,
        recorded_at: "2026-12-25T00:00:00Z".into(),
        previous_hash: "0".repeat(64),
        event_hash: "1".repeat(64),
    }
}

fn req_start(
    seq: u64,
    effect_id: &str,
    phase: &str,
    attempt_id: &str,
    driver: &str,
    agents_md: Value,
) -> [EventEnvelope; 2] {
    [
        envelope(
            seq,
            EventType::EffectRequested,
            json!({"effect_id": effect_id, "phase": phase, "seat": phase}),
        ),
        envelope(
            seq + 1,
            EventType::EffectStarted,
            json!({"effect_id": effect_id, "attempt_id": attempt_id, "driver": driver, "agents_md": agents_md}),
        ),
    ]
}

fn present_cell(digest: &str, bytes: usize) -> AgentsMdCell {
    AgentsMdCell {
        status: AgentsMdStatus::Present,
        sha256: Some(digest.to_string()),
        bytes: Some(bytes),
        text: format!("AGENTS.md {} ({bytes} B)", &digest[..12]),
    }
}

#[test]
fn index_derives_present_absent_and_latest_retry_per_effect() {
    let d1 = sha256_bytes(b"first rules");
    let d2 = sha256_bytes(b"updated rules");
    let events = vec![
        envelope(
            1,
            EventType::RunStarted,
            json!({"feature": "f", "manifest": {}}),
        ),
        envelope(2, EventType::PhaseEntered, json!({"phase": "work"})),
        envelope(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "e1", "phase": "work", "seat": "work"}),
        ),
        envelope(
            4,
            EventType::EffectStarted,
            json!({
                "effect_id": "e1", "attempt_id": "a1", "driver": "claude",
                "agents_md": {"status": "present", "sha256": d1, "bytes": 11}
            }),
        ),
        envelope(
            5,
            EventType::EffectStarted,
            json!({
                "effect_id": "e1", "attempt_id": "a2", "driver": "claude",
                "agents_md": {"status": "present", "sha256": d2, "bytes": 13}
            }),
        ),
        envelope(
            6,
            EventType::EffectRequested,
            json!({"effect_id": "e2", "phase": "review", "seat": "review"}),
        ),
        envelope(
            7,
            EventType::EffectStarted,
            json!({
                "effect_id": "e2", "attempt_id": "a3", "driver": "codex",
                "agents_md": {"status": "absent"}
            }),
        ),
    ];

    let index = Index::of(&events);
    assert_eq!(index.cell_for(0, None, None), Some(present_cell(&d2, 13)));
    assert_eq!(
        index.cell_for(0, Some("m"), Some("a1")),
        Some(present_cell(&d1, 11))
    );
    assert_eq!(
        index.cell_for(1, None, None),
        Some(AgentsMdCell {
            status: AgentsMdStatus::Absent,
            sha256: None,
            bytes: None,
            text: "none".to_string(),
        })
    );
    assert_eq!(index.cell_for(99, None, None), None);
    assert_eq!(index.cell_for(0, Some("m"), Some("missing")), None);
}

#[test]
fn index_ignores_pre_0187_orphan_and_malformed_starts() {
    let events = vec![
        envelope(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "e3", "phase": "verify", "seat": "verify"}),
        ),
        envelope(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "e3", "attempt_id": "a4", "driver": "dsh"}),
        ),
        envelope(3, EventType::EffectRequested, json!({"phase": "ignored"})),
        envelope(
            4,
            EventType::EffectStarted,
            json!({"attempt_id": "orphan-1"}),
        ),
        envelope(
            5,
            EventType::EffectStarted,
            json!({"effect_id": "unknown", "agents_md": {"status": "absent"}}),
        ),
        envelope(
            6,
            EventType::EffectStarted,
            json!({"effect_id": "e3", "attempt_id": "a5", "agents_md": {"status": "bogus"}}),
        ),
    ];
    let index = Index::of(&events);
    assert_eq!(index.cell_for(0, None, None), None);
    assert_eq!(index.cell_for(0, None, Some("a4")), None);
    assert_eq!(index.cell_for(0, None, Some("a5")), None);
}

#[test]
fn index_clears_prior_digest_when_retry_start_omits_or_malforms_agents_md() {
    let d1 = sha256_bytes(b"first attempt rules");
    let present = json!({"status": "present", "sha256": d1, "bytes": 19});
    let mut events = Vec::new();
    events.extend(req_start(1, "e1", "work", "a1", "claude", present.clone()));
    // Retry refused before spawn (start_refusal writes driver: "none" with no agents_md).
    events.push(envelope(
        3,
        EventType::EffectStarted,
        json!({"effect_id": "e1", "attempt_id": "a2", "driver": "none"}),
    ));
    events.extend(req_start(4, "e2", "review", "a3", "codex", present));
    // Retry with malformed agents_md also clears the prior cell rather than leaving stale data.
    events.push(envelope(
        6,
        EventType::EffectStarted,
        json!({"effect_id": "e2", "attempt_id": "a4", "driver": "codex", "agents_md": {"status": "bogus"}}),
    ));
    let index = Index::of(&events);
    assert_eq!(index.cell_for(0, None, None), None);
    assert_eq!(index.cell_for(1, None, None), None);
}

#[test]
fn carried_panel_member_shows_its_own_source_attempt_digest_and_mixed_exec_member_is_none() {
    let d1 = sha256_bytes(b"rules v1");
    let d2 = sha256_bytes(b"rules v2 updated");
    let events = vec![
        envelope(
            1,
            EventType::RunStarted,
            json!({"feature": "f", "manifest": {}}),
        ),
        envelope(2, EventType::PhaseEntered, json!({"phase": "review"})),
        envelope(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "e1", "phase": "review", "seat": "review"}),
        ),
        // Attempt 1: mixed panel with model_a, model_b, and exec_c.
        // Only model_a and model_b received AGENTS.md (digest d1).
        envelope(
            4,
            EventType::EffectStarted,
            json!({
                "effect_id": "e1",
                "attempt_id": "a1",
                "driver": "panel[3]:gate",
                "agents_md": {"status": "present", "sha256": d1, "bytes": 8},
                SITES_FIELD: ["model_a", "model_b"],
                "provenance": [
                    {"member": "model_a", "agent": "a", "model": "m1", "provider": "claude", "chain_index": 0},
                    {"member": "model_b", "agent": "b", "model": "m2", "provider": "codex", "chain_index": 0},
                ]
            }),
        ),
        envelope(
            5,
            EventType::EffectFailed,
            json!({"effect_id": "e1", "attempt_id": "a1", "error": "model_b timed out"}),
        ),
        // Attempt 2: model_a and exec_c are carried from a1; only model_b re-runs
        // with updated AGENTS.md (digest d2).
        envelope(
            6,
            EventType::EffectStarted,
            json!({
                "effect_id": "e1",
                "attempt_id": "a2",
                "driver": "panel[1]:gate",
                "agents_md": {"status": "present", "sha256": d2, "bytes": 16},
                "carried": [
                    {"member": "model_a", "attempt_id": "a1"},
                    {"member": "exec_c", "attempt_id": "a1"},
                ],
                "provenance": [
                    {"member": "model_b", "agent": "b", "model": "m2", "provider": "codex", "chain_index": 0},
                ]
            }),
        ),
        envelope(
            7,
            EventType::EffectSucceeded,
            json!({"effect_id": "e1", "attempt_id": "a2", "result": {"result": "clean"}}),
        ),
    ];

    let view = run_view(&events, None);
    let find = |member: Option<&str>| {
        view.participants
            .iter()
            .find(|p| p.member.as_deref() == member)
            .unwrap()
    };

    let parent = find(None);
    assert_eq!(parent.agents_md, Some(present_cell(&d2, 16)));

    let model_a = find(Some("model_a"));
    assert_eq!(model_a.status, SeatStatus::Carried);
    assert_eq!(model_a.agents_md, Some(present_cell(&d1, 8)));

    let model_b = find(Some("model_b"));
    assert_eq!(model_b.agents_md, Some(present_cell(&d2, 16)));

    let exec_c = find(Some("exec_c"));
    assert_eq!(exec_c.status, SeatStatus::Carried);
    assert_eq!(exec_c.agents_md, None);
}
