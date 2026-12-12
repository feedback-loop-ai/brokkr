use super::*;
use serde_json::json;

#[test]
fn thread_error_keeps_an_explicit_null() {
    let mut raw = json!({"type":"event_msg","payload":{"type":"task_complete","error":null}});
    let null_error = thread_error(Row::new(&raw, &[])).unwrap();
    assert!(!null_error.present(""));
    assert!(null_error.has(""));
    raw["payload"].as_object_mut().unwrap().remove("error");
    assert!(thread_error(Row::new(&raw, &[])).is_none());
}

#[test]
fn rollout_refusal_masks_before_clamping() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("bindings");
    let crossing = "crossing-the-clamp";
    let spaced = "private   words";
    crate::secret::store_set(&store, "CUT", crossing).unwrap();
    crate::secret::store_set(&store, "SPACE", spaced).unwrap();
    let bindings =
        crate::secret::resolve_bindings(&store, &["CUT".into(), "SPACE".into()]).unwrap();
    let padding = "x".repeat(130);
    let message = format!("{spaced} {padding} {crossing}");
    let raw = json!({"type":"error","status":429,"message":message});
    let refusal = codex_thread_refusal(&raw.to_string(), None, None, &bindings).unwrap();
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(
        refusal.words(),
        format!("rate_limit (HTTP 429): [secret:SPACE] {padding} [secret:CUT]")
    );
    let guard = crate::secret::Guard::new(&bindings);
    assert!(guard.json(serde_json::to_string(&refusal).unwrap().as_bytes()));
}

#[test]
fn codex_thread_refusal_since_fails_closed_when_directory_budget_exceeded() {
    let dir = tempfile::tempdir().unwrap();
    let thread_id = "01a252ba-e109-7fd2-b3be-e79a55932d9c";
    let dir_a = dir.path().join("a");
    let dir_b = dir.path().join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let header = json!({
        "type": "session_meta",
        "payload": {
            "id": thread_id,
            "cwd": "/work",
            "timestamp": "2026-12-08T00:00:00Z"
        }
    });
    let err = json!({"type": "error", "status": 429, "message": "rate limit exceeded"});
    std::fs::write(
        dir_a.join(format!("rollout-2026-12-08T00-00-00-{thread_id}.jsonl")),
        format!("{header}\n{err}\n"),
    )
    .unwrap();

    // Budget covers root + a + b: singleton refusal classifies as RateLimit.
    let refusal = codex_thread_refusal_since_with(dir.path(), 0, "/work", None, 4, 3, &[]).unwrap();
    assert_eq!(refusal.class(), RefusalClass::RateLimit);

    // Budget stops after root + a (finding the refusal) on entering b: must
    // fail closed (None), never truncating the census into a retryable singleton.
    assert_eq!(find_codex_threads_since_with(dir.path(), 0, 4, 2), None);
    assert!(codex_thread_refusal_since_with(dir.path(), 0, "/work", None, 4, 2, &[]).is_none());
}

#[test]
fn refusal_census_skips_symlinked_rollouts() {
    let dir = tempfile::tempdir().unwrap();
    let rollout = dir.path().join("rollout.jsonl");
    std::fs::write(&rollout, "{}\n").unwrap();
    std::os::unix::fs::symlink(&rollout, dir.path().join("alias.jsonl")).unwrap();

    assert_eq!(
        find_codex_threads_since_with(dir.path(), 0, 4, 10),
        Some(vec![rollout])
    );
}

#[test]
fn unreadable_jsonl_entry_fails_closed_on_refusal_census_and_thread_lookup() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let thread_id = "01a252ba-e109-7fd2-b3be-e79a55932d9c";
    let dir_a = dir.path().join("a");
    std::fs::create_dir_all(&dir_a).unwrap();
    let rollout = dir_a.join(format!("rollout-2026-12-08T00-00-00-{thread_id}.jsonl"));
    std::fs::write(&rollout, "{}\n").unwrap();
    std::fs::write(dir_a.join("note.txt"), "ignored\n").unwrap();
    // 0o400: read_dir lists filenames, symlink_metadata fails with EACCES.
    std::fs::set_permissions(&dir_a, std::fs::Permissions::from_mode(0o400)).unwrap();
    let _guard = crate::adapters::codex_fold::usage::tests::RestoreMode(dir_a);

    assert_eq!(find_codex_threads_since_with(dir.path(), 0, 4, 10), None);
    assert_eq!(
        find_codex_thread(dir.path(), &Ident::from_offered(thread_id), 4),
        None
    );
}
