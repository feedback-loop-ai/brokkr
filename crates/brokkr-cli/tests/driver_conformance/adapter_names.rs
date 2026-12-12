//! Journal step names are independent of the capability label.

use serde_json::json;

use super::{drive_with_secrets, write_store};

#[test]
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
