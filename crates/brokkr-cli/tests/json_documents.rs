//! Byte-level fixtures taken from the previous runs documents.

use brokkr_core::EventType;
use brokkr_store::Store;
use serde_json::json;

use super::transcript_command::{claude_reference, record, run, seat_json, world, write_claude};

#[test]
fn transcript_json_document_bytes() {
    let w = world();
    let id = "abcd-1234";
    record(&w, claude_reference(&w, id));
    write_claude(
        &w,
        id,
        concat!(
            r#"{"type":"assistant","message":{"role":"assistant","content":"hello"},"timestamp":"2026-01-01T00:00:01Z"}"#,
            "\n",
        ),
    );
    let output = seat_json(&w.db, &w.home, w.path());
    assert_eq!(output.status.code(), Some(0), "{:?}", output.stderr);
    let canonical = w.path().canonicalize().unwrap();
    // Normalize only the temp directory. The document's ordering, path
    // suffixes and escaping still come from the CLI.
    let bytes = [canonical.as_path(), w.path()].into_iter().fold(
        String::from_utf8(output.stdout).unwrap(),
        |bytes, path| {
            let quoted = serde_json::to_string(path.to_str().unwrap()).unwrap();
            bytes.replace(&quoted[1..quoted.len() - 1], "<world>")
        },
    );
    assert_eq!(bytes, include_str!("fixtures/runs-transcript.json"));
}

#[test]
fn replay_json_document_bytes() {
    let w = world();
    let mut store = Store::open(&w.db).unwrap();
    store
        .create_run("crew-run", "feat", "self", &json!({}))
        .unwrap();
    store
        .append_next(
            "crew-run",
            EventType::RunStarted,
            json!({"feature": "feat", "manifest": {
                "crew": {"base_recipe_digest": "base", "name": "reviewers", "bindings": {}}
            }}),
            None,
            None,
        )
        .unwrap();
    let output = run(&w, &["replay", "--run", "crew-run"]);
    assert_eq!(output.status.code(), Some(0), "{:?}", output.stderr);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        include_str!("fixtures/runs-replay.json")
    );
}

#[test]
fn legacy_exec_finish_step_still_accounts_for_a_journaled_session() {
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
