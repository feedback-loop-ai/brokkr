use super::*;
use crate::{scan_participants, tests::ev, EventType};
use serde_json::json;

#[test]
fn unnamed_checkpoints_keep_the_opener_id_then_use_finishing_cost_and_usage() {
    let at = "2026-01-01T00:00:00Z";
    let checkpoint = |seq, record| {
        ev(
            seq,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "checkpoint": record}),
            at,
        )
    };
    let events = [
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "worker"}),
            at,
        ),
        ev(2, EventType::EffectStarted, json!({"effect_id": "fx"}), at),
        checkpoint(
            3,
            json!({"step": "session-started", "session_id": "working"}),
        ),
        checkpoint(4, json!({"step": "session-started"})),
        checkpoint(
            5,
            json!({
                "step": "claude-code-session-finished", "session_id": "closed",
                "total_cost_usd": 0.5, "input_tokens": 13, "output_tokens": 7
            }),
        ),
    ];
    let scan = scan_participants(&events[..4]);
    assert_eq!(scan.parts[0].told.session_id.as_deref(), Some("working"));

    let scan = scan_participants(&events);
    let told = &scan.parts[0].told;
    assert_eq!(told.session_id.as_deref(), Some("closed"));
    assert_eq!(told.last_cost, Some(0.5));
    assert_eq!(
        told.usage,
        Some(TokenUsage {
            input_tokens: Some(13),
            output_tokens: Some(7),
            total_tokens: Some(20),
            ..TokenUsage::default()
        })
    );
}
