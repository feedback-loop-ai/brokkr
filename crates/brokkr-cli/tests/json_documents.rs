//! Byte-level fixtures taken from the previous runs documents.

use super::transcript_command::{run, seat_json, world};

#[test]
fn transcript_json_document_bytes() {
    let w = world();
    let output = seat_json(&w.db, &w.home, w.path());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        include_str!("fixtures/runs-transcript.json")
    );
}

#[test]
fn replay_json_document_bytes() {
    let output = run(&world(), &["replay", "--run", "r222"]);
    assert_eq!(output.status.code(), Some(0), "{:?}", output.stderr);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        include_str!("fixtures/runs-replay.json")
    );
}

#[test]
fn legacy_exec_finish_step_still_accounts_for_a_journaled_session() {
    use brokkr_core::EventType;
    use brokkr_store::Store;
    use serde_json::json;

    let world = world();
    let mut store = Store::open(&world.db).unwrap();
    store
        .append_next(
            "r222",
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "site-local-exec-session-finished",
                                  "total_cost_usd": 0.25, "session_id": "legacy"}}),
            None,
            None,
        )
        .unwrap();
    let view = brokkr_view::run_view(&store.load("r222").unwrap(), None);
    assert_eq!(view.participants[0].cost, Some(0.25));
    assert_eq!(view.participants[0].session_id.as_deref(), Some("legacy"));
}
