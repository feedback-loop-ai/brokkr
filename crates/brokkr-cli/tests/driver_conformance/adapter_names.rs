//! Journal step names are independent of the capability label.

use brokkr_protocol::adapter_data::AdapterKind;
use serde_json::json;

use super::{
    drive, drive_with_secrets, make_shim, write_store, CLAUDE_STREAM_SHIM, CODEX_JSON_SHIM,
};

#[test]
fn exec_finish_step_is_stable_under_the_host_label() {
    let dir = tempfile::tempdir().unwrap();
    let store = write_store(dir.path(), "");
    let (rows, _) = drive_with_secrets(
        &["exec", "--", "true"],
        dir.path(),
        &store,
        &[],
        &[("BROKKR_EXEC_NAME", "site-local-exec")],
    );
    assert_eq!(rows[0]["driver"], json!("site-local-exec"));
    let steps: Vec<_> = rows
        .iter()
        .filter_map(|row| row["data"]["step"].as_str())
        .collect();
    assert_eq!(
        steps,
        ["transcript", "exec-started", "exec-session-finished"]
    );
}

#[test]
fn lanetally_checkpoint_harness_matches_its_launch() {
    let dir = tempfile::tempdir().unwrap();
    let shim = make_shim(dir.path(), CLAUDE_STREAM_SHIM);
    let rows = drive(
        &["lanetally", "--", "--model", "claude-fable-5-1"],
        &shim,
        dir.path(),
    );
    let harness = AdapterKind::Lanetally.checkpoint_harness();
    assert_eq!(harness, "claude");
    assert_eq!(rows[3]["data"]["step"], "harness-started");
    assert_eq!(rows[3]["data"]["harness"], harness);
}

#[test]
fn codex_checkpoints_share_the_harness_name() {
    let dir = tempfile::tempdir().unwrap();
    let shim = make_shim(dir.path(), CODEX_JSON_SHIM);
    let rows = drive(
        &["codex", "--", "--model", "gpt-5.6-sol"],
        &shim,
        dir.path(),
    );
    let checkpoints: Vec<_> = rows[3..8]
        .iter()
        .map(|row| {
            let data = &row["data"];
            (
                data["step"].as_str().unwrap(),
                data["harness"].as_str().unwrap(),
            )
        })
        .collect();
    let harness = AdapterKind::Codex.checkpoint_harness();
    assert_eq!(
        checkpoints,
        [
            ("harness-started", harness),
            ("turn-started", harness),
            ("item-started", harness),
            ("item-completed", harness),
            ("turn-completed", harness),
        ]
    );
}

#[test]
fn exec_named_vibe_cli_receives_no_vibe_stage() {
    use brokkr_protocol::process::{in_its_own_engine, DriverProcess, SpawnEnv};
    use std::time::Duration;

    if !in_its_own_engine("adapter_names::exec_named_vibe_cli_receives_no_vibe_stage") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Record both directions of the real ExecDriver exchange.
    let shim = make_shim(
        root,
        "#!/bin/sh\ntee requests | \"$ENGINE\" \"$@\" | tee replies\n",
    );
    let script = super::make_named_shim(root, "script", super::OBEDIENT_SHIM);
    let mut argv = crate::built_argv!(["driver", "exec", "--", script.to_str().unwrap()]);
    let engine = std::mem::replace(&mut argv[0], shim.to_str().unwrap().into());
    let env = SpawnEnv::InheritWith(
        [
            ("ENGINE".into(), engine),
            ("BROKKR_EXEC_NAME".into(), "vibe-cli".into()),
        ]
        .into(),
    );
    let input = json!({
        "feature": "exec", "phase": "intake", "workdir": root,
        "role_path": super::charter(root), "result_path": root.join("result.json"),
        "allowed_results": ["resolved"]
    });
    let report = DriverProcess::spawn(&argv, root, Some(Duration::from_secs(10)), &env)
        .unwrap()
        .run_attempt("test", "fx", "a1", "intake", input.clone(), |_| {});
    let row = |file, index| {
        let wire = std::fs::read_to_string(root.join(file)).unwrap();
        serde_json::from_str::<serde_json::Value>(wire.lines().nth(index).unwrap()).unwrap()
    };
    assert_eq!(row("replies", 0)["driver"], "vibe-cli");
    let start = row("requests", 1);
    assert_eq!(start["type"], "start");
    assert_eq!(start["input"], input);
    assert!(
        matches!(
            report.outcome,
            brokkr_protocol::AttemptOutcome::Succeeded { .. }
        ),
        "{report:?}"
    );
}
