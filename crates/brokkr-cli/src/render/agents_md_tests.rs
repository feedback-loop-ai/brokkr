//! Decision 0187: CLI seat readout paints `brokkr-view`'s `agents_md` cell
//! when present and omits it on pre-0187 journals.

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::{EventEnvelope, EventType};
use serde_json::{json, Value};

use super::{seats, Style};

pub(crate) fn seat_journal(rows: &[(&str, &str, &str, &str, Option<Value>)]) -> Vec<EventEnvelope> {
    let mk = |seq: u64, kind: EventType, payload: Value| EventEnvelope {
        run_id: "r1".into(),
        seq,
        event_id: format!("cli-ev-{seq}"),
        event_schema_version: 1,
        event_type: kind,
        payload,
        causation_id: None,
        correlation_id: "r1".into(),
        attempt_id: None,
        recorded_at: "2026-12-25T00:00:00Z".into(),
        previous_hash: "0".repeat(64),
        event_hash: "1".repeat(64),
    };
    let mut seq = 1u64;
    let mut out = vec![mk(
        seq,
        EventType::RunStarted,
        json!({"feature": "f", "manifest": {}}),
    )];
    seq += 1;
    if let Some((_, first_phase, _, _, _)) = rows.first() {
        out.push(mk(
            seq,
            EventType::PhaseEntered,
            json!({"phase": first_phase}),
        ));
        seq += 1;
    }
    for (effect_id, phase, attempt_id, driver, agents_md) in rows {
        out.push(mk(
            seq,
            EventType::EffectRequested,
            json!({"effect_id": effect_id, "phase": phase, "seat": phase}),
        ));
        seq += 1;
        let mut started = json!({
            "effect_id": effect_id,
            "attempt_id": attempt_id,
            "driver": driver
        });
        if let Some(rec) = agents_md {
            started["agents_md"] = rec.clone();
        }
        out.push(mk(seq, EventType::EffectStarted, started));
        seq += 1;
    }
    out
}

#[test]
fn seats_paints_agents_md_digest_and_none_and_omits_when_unrecorded() {
    let sha = sha256_bytes(b"rules");
    let events = seat_journal(&[
        (
            "e1",
            "work",
            "a1",
            "claude",
            Some(json!({"status": "present", "sha256": sha, "bytes": 5})),
        ),
        (
            "e2",
            "review",
            "a2",
            "codex",
            Some(json!({"status": "absent"})),
        ),
        ("e3", "verify", "a3", "dsh", None),
    ]);
    let view = brokkr_view::run_view(&events, None);
    let rendered = seats(&view, &Style::plain(100));
    assert!(
        rendered.contains(&format!("    agents.md  AGENTS.md {} (5 B)\n", &sha[..12])),
        "missing present agents.md line:\n{rendered}"
    );
    assert!(
        rendered.contains("    agents.md  none\n"),
        "missing absent agents.md line:\n{rendered}"
    );
    assert_eq!(
        rendered.matches("    agents.md  ").count(),
        2,
        "pre-0187 seat must omit agents.md line:\n{rendered}"
    );
}
