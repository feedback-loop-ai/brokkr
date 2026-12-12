use brokkr_core::envelope::EventType;
use brokkr_core::gate_read::{GateReadMode, WholeReadTrigger};
use brokkr_core::stamp::parse_millis;
use serde_json::json;

use super::*;
use crate::analytics::Window;
use crate::tests::envelope_builder::EnvelopeBuilder;

const HEAD_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SITE_HEX: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn ev(t: EventType, payload: serde_json::Value, at: &str, seq: u64) -> brokkr_core::EventEnvelope {
    EnvelopeBuilder::new(t, payload)
        .run("r1")
        .seq(seq)
        .at(at)
        .build()
}

#[test]
fn non_adopting_events_return_none_and_empty_cells() {
    let events = vec![
        ev(
            EventType::EffectRequested,
            json!({"effect_id": "e1", "phase": "review", "seat": "review"}),
            "2026-12-01T10:00:00Z",
            1,
        ),
        ev(
            EventType::EffectRequested,
            json!({"phase": "review"}),
            "2026-12-01T10:00:01Z",
            2,
        ),
    ];
    assert_eq!(cells(&events), vec![None]);
    assert!(facts_of(&events, None).is_empty());
    assert_eq!(summarize_run(&events), None);
}

fn req_ev(
    effect_id: &str,
    gate_read: serde_json::Value,
    at: &str,
    seq: u64,
) -> brokkr_core::EventEnvelope {
    ev(
        EventType::EffectRequested,
        json!({"effect_id": effect_id, "phase": "review", "seat": "review", "gate_read": gate_read}),
        at,
        seq,
    )
}

fn sample_gate_read_events(t1: &str, t2: &str, t3: &str) -> Vec<brokkr_core::EventEnvelope> {
    vec![
        req_ev(
            "e1",
            json!({"mode": "full", "trigger": "first_visit", "current_head": HEAD_A}),
            t1,
            1,
        ),
        ev(EventType::EffectStarted, json!({"effect_id": "e1"}), t1, 20),
        ev(
            EventType::EffectStarted,
            json!({"effect_id": "e1", "attempt_id": "a1", "driver": "claude", "provenance": [{"provider": "claude"}]}),
            t1,
            2,
        ),
        ev(
            EventType::EffectCheckpointed,
            json!({"effect_id": "e1", "attempt_id": "a1", "checkpoint": {"step": "status-note"}}),
            t1,
            21,
        ),
        ev(
            EventType::EffectCheckpointed,
            json!({"effect_id": "e1", "attempt_id": "a1", "checkpoint": {"step": "claude-code-session-finished", "total_cost_usd": 0.10, "input_tokens": 8000, "output_tokens": 2000}}),
            t1,
            3,
        ),
        req_ev(
            "e2",
            json!({"mode": "delta", "since_head": HEAD_A, "current_head": HEAD_B, "changed_files": ["src/lib.rs"], "changed_files_total": 1, "standing_findings": [{"site": SITE_HEX, "id": "f1"}]}),
            t2,
            4,
        ),
        ev(
            EventType::EffectStarted,
            json!({"effect_id": "e2", "attempt_id": "a2", "driver": "claude", "provenance": [{"provider": "claude"}]}),
            t2,
            5,
        ),
        ev(
            EventType::EffectCheckpointed,
            json!({"effect_id": "e2", "attempt_id": "a2", "checkpoint": {"step": "seat-turn", "total_cost_usd": 0.02, "input_tokens": 1500, "output_tokens": 500}}),
            t2,
            6,
        ),
        ev(
            EventType::EffectCheckpointed,
            json!({"effect_id": "e2", "attempt_id": "a2", "checkpoint": {"step": "seat-turn", "input_tokens": 1500, "output_tokens": 500}}),
            t2,
            7,
        ),
        ev(
            EventType::EffectCheckpointed,
            json!({"effect_id": "other", "attempt_id": "orphan", "checkpoint": {"step": "seat-turn", "total_cost_usd": 9.99}}),
            t2,
            8,
        ),
        req_ev(
            "e3",
            json!({"mode": "delta", "since_head": HEAD_A, "current_head": HEAD_B, "changed_files": ["a.rs", "b.rs"], "changed_files_total": 2, "standing_findings": []}),
            t3,
            9,
        ),
    ]
}

#[test]
fn separates_full_and_delta_reads_with_triggers_costs_tokens_and_window() {
    let t1 = "2026-12-01T10:00:00Z";
    let t2 = "2026-12-01T11:00:00Z";
    let t3 = "2026-12-01T12:00:00Z";
    let events = sample_gate_read_events(t1, t2, t3);

    let got = cells(&events);
    let c1 = got[0].as_ref().expect("e1 cell");
    let c2 = got[1].as_ref().expect("e2 cell");
    let c3 = got[2].as_ref().expect("e3 cell");
    assert_eq!(c1.mode, GateReadMode::Full);
    assert_eq!(c1.trigger, Some(WholeReadTrigger::FirstVisit));
    assert_eq!(c1.text, "full (first_visit)");
    assert_eq!(c2.mode, GateReadMode::Delta);
    assert_eq!(c2.changed_files_total, Some(1));
    assert_eq!(c2.standing_findings_count, Some(1));
    assert_eq!(c2.text, "delta (1 file)");
    assert_eq!(c3.text, "delta (2 files)");

    let summary = summarize_run(&events).expect("summary");
    assert_eq!(summary.full.count, 1);
    assert_eq!(summary.full.cost_usd, Some(0.10));
    assert_eq!(summary.full.cost_text, "$0.10");
    assert_eq!(
        summary.full.usage.as_ref().and_then(|u| u.total_tokens),
        Some(10_000)
    );
    assert_eq!(summary.delta.count, 2);
    assert_eq!(summary.delta.cost_usd, Some(0.02));
    assert_eq!(
        summary.delta.usage.as_ref().and_then(|u| u.total_tokens),
        Some(2_000)
    );
    assert_eq!(
        summary.triggers.get(&WholeReadTrigger::FirstVisit),
        Some(&1)
    );
    assert!(summary.text.contains("full 1 ($0.10"), "{}", summary.text);
    assert!(summary.text.contains("delta 2 ($0.02"), "{}", summary.text);
    assert!(
        summary.text.contains("triggers: first_visit=1"),
        "{}",
        summary.text
    );

    // Window filter keeps only t2..t3 (e2, delta only, no triggers!)
    let w = Window {
        from: parse_millis(t2).unwrap(),
        to: parse_millis(t3).unwrap(),
    };
    let filtered = facts_of(&events, Some(w));
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].kind, GateReadKind::Delta);
    let delta_only = summarize(filtered).unwrap();
    assert_eq!(delta_only.full.count, 0);
    assert_eq!(delta_only.delta.count, 1);
    assert!(delta_only.triggers.is_empty());
    assert!(
        delta_only.text.starts_with("full 0 · delta 1"),
        "{}",
        delta_only.text
    );
}

#[test]
fn deduplicated_effect_requests_meter_their_own_attempts() {
    let before = "2026-12-01T10:00:00Z";
    let after = "2026-12-01T11:00:00Z";
    let mut events = Vec::new();
    for (seq, at, attempt, usd, tokens) in [(1, before, "a1", 1, 10), (4, after, "a2", 2, 20)] {
        events.extend([
            req_ev(
                "e1",
                json!({"mode": "full", "trigger": "first_visit"}),
                at,
                seq,
            ),
            ev(
                EventType::EffectStarted,
                json!({"effect_id": "e1", "attempt_id": attempt, "provenance": [{"provider": "claude"}]}),
                at,
                seq + 1,
            ),
            ev(
                EventType::EffectCheckpointed,
                json!({"effect_id": "e1", "attempt_id": attempt, "checkpoint": {"step": "seat-turn", "total_cost_usd": usd, "input_tokens": tokens}}),
                at,
                seq + 2,
            ),
        ]);
    }

    events.extend([
        req_ev(
            "e1",
            json!({"mode": "full", "trigger": "first_visit"}),
            "unreadable stamp",
            7,
        ),
        ev(
            EventType::EffectStarted,
            json!({"effect_id": "unrequested", "attempt_id": "a3", "provenance": [{"provider": "claude"}]}),
            after,
            8,
        ),
        ev(
            EventType::EffectCheckpointed,
            json!({"effect_id": "unrequested", "attempt_id": "a3", "checkpoint": {"step": "seat-turn", "total_cost_usd": 99, "input_tokens": 99}}),
            after,
            9,
        ),
    ]);

    let facts = facts_of(&events, None);
    assert_eq!(
        facts.iter().map(|fact| fact.usd).collect::<Vec<_>>(),
        [Some(1.0), Some(2.0)]
    );
    let summary = summarize(facts).unwrap();
    assert_eq!(summary.full.cost_usd, Some(3.0));
    assert_eq!(summary.full.usage.unwrap().total_tokens, Some(30));

    let window = Window {
        from: parse_millis(before).unwrap(),
        to: parse_millis(after).unwrap(),
    };
    let first = facts_of(&events, Some(window));
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].usd, Some(1.0));
    assert_eq!(first[0].usage.as_ref().unwrap().total_tokens, Some(10));
}
