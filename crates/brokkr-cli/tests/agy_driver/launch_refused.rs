use serde_json::{json, Value};

use super::{checkpoints, drive_recipe, fake_agy, only_effect_failed, root, world, Ending};

/// An engine run of an agy seat whose adapter still maps `agy-argon` to the
/// retired `gemini-4-argon` slug (#1563): `effect/started` provenance records
/// the adapter alias (`agy-argon`) and `effect/failed` carries the driver's
/// `launch_refused` naming the refused pin and effort without quoting agy's
/// raw error prose.
#[test]
fn an_engine_run_of_an_agy_seat_refused_for_unserved_model_names_pin_and_alias() {
    let test = "agy_driver::launch_refused::an_engine_run_of_an_agy_seat_refused_for_unserved_model_names_pin_and_alias";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_home, root) = root();
    let recipe = world(&root);
    let adapter_path = root.join("adapters/agy.json");
    let mut adapter: Value =
        serde_json::from_slice(&std::fs::read(&adapter_path).unwrap()).unwrap();
    adapter["models"]["agy-argon"] = json!("gemini-4-argon");
    std::fs::write(&adapter_path, adapter.to_string()).unwrap();
    let office = json!({
        "description": "the agy scout", "charter": "charters/scout.md",
        "models": ["agy-argon"], "efforts": {"agy-argon": "low"},
        "tools": {"allow": ["git"]},
        "limits": {"max_attempts": 1, "timeout_seconds": 20},
    });
    std::fs::write(root.join("agents/scout.json"), office.to_string()).unwrap();
    let stdout = r#"{"event":"result","result":{"status":"ERROR","error":"--effort is not supported for model \"gemini-4-argon\""}}"#;
    let stderr = "error: invalid model selection (--model \"gemini-4-argon\" --effort \"low\"): \
                  --effort is not supported for model \"gemini-4-argon\"\n";
    let ending = Ending {
        stdout,
        stderr,
        code: 1,
        delivers: false,
    };
    let bin = fake_agy(&root, &ending);
    let (_run_id, _outcome, events) = drive_recipe(&root, &recipe, &bin, "agy-argon-refused");
    assert_eq!(checkpoints(&events), Vec::<&Value>::new());
    let started: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "effect/started")
        .collect();
    let [started] = started[..] else {
        panic!("not one started effect: {started:?}");
    };
    let prov = &started["payload"]["provenance"][0];
    assert_eq!(prov["model"], "agy-argon");
    assert_eq!(prov["effort"], "low");
    assert_eq!(prov["provider"], "agy");
    let failed = only_effect_failed(&events);
    let error = failed["payload"]["error"].as_str().unwrap();
    let expected = "launch_refused: agy's result had status ERROR; agy exited 1 before any turn: \
                    it does not serve \"gemini-4-argon\" with effort \"low\"";
    assert!(error.contains(expected), "{error}");
    assert!(!error.contains("--effort is not supported"), "{error}");
    assert_eq!(failed["payload"]["start_failure"], true);
}
