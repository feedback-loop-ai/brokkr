use super::*;
use crate::adapters::refusal::codex_terminal_refusal;

const START: &str = "2026-11-08T00:00:00Z";
const TURN: &str = "printf '%s\n' '{\"type\":\"turn.started\"}'\n";

#[test]
fn the_codex_terminal_refusal_types_each_measured_kind() {
    for (token, class) in [
        ("cyber_policy", RefusalClass::Other),
        ("model_not_found", RefusalClass::Other),
        ("unauthorized", RefusalClass::Other),
        ("usage_limit_exceeded", RefusalClass::RateLimit),
        ("rate_limit_exceeded", RefusalClass::RateLimit),
    ] {
        let row = task_complete(json!({"codex_error_info": token, "message": "provider said no"}));
        let body = record(&[row]);
        let refusal = codex_terminal_refusal(&body, parse_nanos(START).unwrap(), &[]).unwrap();
        assert_eq!(refusal.class(), class, "{token}");
        assert_eq!(refusal.words(), format!("{token}: provider said no"));
        assert_eq!(refusal.retry_after_seconds(), None);
    }
}

#[test]
fn codex_status_429_with_cyber_policy_is_rate_limit_on_both_paths() {
    let error = json!({
        "codex_error_info": "cyber_policy",
        "status": 429,
        "message": "throttled"
    });
    let stream_row = json!({"type": "error", "error": error});
    let before_start = codex_refusal(&Row::new(&stream_row, &[])).unwrap();
    let body = record(&[task_complete(error)]);
    let after_start = codex_terminal_refusal(&body, parse_nanos(START).unwrap(), &[]).unwrap();
    assert_eq!(before_start.class(), RefusalClass::RateLimit);
    assert_eq!(after_start.class(), RefusalClass::RateLimit);
    assert_eq!(before_start.class(), after_start.class());
    assert_eq!(before_start.status(), Some(429));
    assert_eq!(after_start.status(), Some(429));
    assert_eq!(after_start.words(), "cyber_policy (HTTP 429): throttled");
}

#[test]
fn the_codex_terminal_refusal_requires_the_final_typed_row() {
    let complete = task_complete(json!({"codex_error_info": "cyber_policy"}));
    let mut cases = Vec::new();
    for token in ["server_overloaded", "other", "new_error"] {
        cases.push(vec![task_complete(json!({"codex_error_info": token}))]);
    }
    cases.push(vec![task_complete(json!({"message": "cyber_policy"}))]);
    for (pointer, value) in [
        ("/payload/last_agent_message", json!("answer")),
        ("/payload/type", json!("error")),
        ("/type", json!("response_item")),
        ("/timestamp", json!("2026-11-07T23:59:59Z")),
        ("/timestamp", Value::Null),
    ] {
        let mut row = complete.clone();
        *row.pointer_mut(pointer).unwrap() = value;
        cases.push(vec![row]);
    }
    let mut missing_message = complete.clone();
    missing_message["payload"]
        .as_object_mut()
        .unwrap()
        .remove("last_agent_message");
    cases.push(vec![missing_message]);
    cases.push(vec![complete, token_count(1)]);
    for rows in cases {
        let body = record(&rows);
        assert_eq!(
            codex_terminal_refusal(&body, parse_nanos(START).unwrap(), &[]),
            None,
            "{body}"
        );
    }
}

fn terminal(dir: &Path) -> Vec<Value> {
    let mut complete = task_complete(json!({
        "codex_error_info": "usage_limit_exceeded", "message": "provider said no", "status": 429
    }));
    complete["timestamp"] = json!("9999-12-31T00:00:03Z");
    vec![correlated_header(dir), complete]
}

#[test]
fn codex_reports_terminal_refusal_after_its_finished_checkpoint_only_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let rows = terminal(dir.path());
    let fake = codex_rollout_on(dir.path(), &rows, true, 1, None, TURN);
    let bodies = codex_bodies(dir.path(), &fake);
    assert!(matches!(bodies.first(), Some(Body::Accepted { .. })));
    let checkpoints: Vec<_> = bodies
        .iter()
        .filter_map(|body| match body {
            Body::Checkpoint { data, .. } => data["step"].as_str(),
            _ => None,
        })
        .collect();
    assert!(checkpoints.contains(&"turn-started"), "{checkpoints:?}");
    assert_eq!(checkpoints.last(), Some(&"codex-session-finished"));
    let [.., Body::Checkpoint { data, .. }, Body::Result {
        status: ResultStatus::Failed,
        refusal: Some(refusal),
        error: Some(error),
        ..
    }] = bodies.as_slice()
    else {
        panic!("expected failed result after checkpoints, got {bodies:?}");
    };
    assert_eq!(data["exit_code"], 1);
    assert_eq!(refusal.provider(), "codex");
    assert_eq!(refusal.status(), Some(429));
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(
        refusal.words(),
        "usage_limit_exceeded (HTTP 429): provider said no"
    );
    assert_eq!(
        error,
        "agent CLI exited 1: usage_limit_exceeded (HTTP 429): provider said no"
    );

    let fake = codex_rollout_on(dir.path(), &rows, true, 0, None, TURN);
    assert_no_result(
        &codex_bodies(dir.path(), &fake),
        "clean exit without delivery",
    );
    std::fs::write(dir.path().join("result.json"), r#"{"result":"complete"}"#).unwrap();
    let bodies = codex_bodies(dir.path(), &fake);
    assert!(matches!(
        bodies.last(),
        Some(Body::Result {
            status: ResultStatus::Succeeded,
            refusal: None,
            ..
        })
    ));
}

#[test]
fn codex_keeps_a_notice_and_uncorrelated_rollouts_out_of_started_failures() {
    let dir = tempfile::tempdir().unwrap();
    let current = terminal(dir.path());
    let mut foreign = current.clone();
    foreign[0]["payload"]["cwd"] = json!("another-seat");
    let mut old = current.clone();
    old[0]["payload"]["timestamp"] = json!(START);
    let mut mismatched = current.clone();
    mismatched[0]["payload"]["id"] = json!("different-thread");
    let notice_then_work = format!("printf '%s\n' '{{\"type\":\"error\",\"codex_error_info\":\"usage_limit_exceeded\"}}'\n{TURN}");
    for (rows, announce, stream) in [
        (foreign, true, TURN),
        (old, true, TURN),
        (mismatched, true, TURN),
        (current, false, TURN),
        (Vec::new(), true, notice_then_work.as_str()),
    ] {
        let fake = codex_rollout_on(dir.path(), &rows, announce, 1, None, stream);
        let bodies = codex_bodies(dir.path(), &fake);
        assert!(matches!(bodies.first(), Some(Body::Accepted { .. })));
        assert!(
            matches!(bodies.last(), Some(Body::Result {
            status: ResultStatus::Failed, refusal: None, error: Some(error), ..
        }) if error == "agent CLI exited 1"),
            "{bodies:?}"
        );
    }
}
