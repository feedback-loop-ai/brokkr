//! Journal step names are independent of the capability label.

use brokkr_protocol::adapter_data::AdapterKind;
use serde_json::json;

use super::{
    drive, drive_with_secrets, make_shim, write_store, CLAUDE_STREAM_SHIM, CODEX_JSON_SHIM,
};

#[test]
#[cfg_attr(target_os = "macos", ignore = "fails on macOS until #1659 is fixed")]
fn exec_finish_step_is_stable_under_the_host_label() {
    let dir = tempfile::tempdir().unwrap();
    let store = write_store(dir.path(), "");
    let (rows, _) = drive_with_secrets(
        &["exec", "--", "/bin/true"],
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
