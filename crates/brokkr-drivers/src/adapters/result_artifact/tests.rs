use super::super::{send_terminal_result, TerminalResult};
use super::*;
use serde_json::{json, Map};
use std::os::unix::fs::{symlink, PermissionsExt};

fn binding(name: &str, value: &str) -> BoundSecret {
    BoundSecret::mask_only(
        name.to_owned(),
        secret::Secret::new(value.as_bytes().to_vec()),
    )
}

#[test]
fn open_result_refuses_symlinks_special_paths_and_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let missing = root.join("missing.json");
    assert_eq!(
        open_result(&missing).err().unwrap().kind(),
        io::ErrorKind::NotFound
    );

    let target = root.join("target.json");
    std::fs::write(&target, b"target").unwrap();
    let link = root.join("link.json");
    symlink(&target, &link).unwrap();
    assert_eq!(
        open_result(&link).err().unwrap().raw_os_error(),
        Some(libc::ELOOP)
    );

    let directory = root.join("dir.json");
    std::fs::create_dir(&directory).unwrap();
    assert_eq!(
        open_result(&directory).err().unwrap().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn write_masked_rewrites_a_read_only_owner_file_without_following_links() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.json");
    std::fs::write(&path, b"old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    let mut file = open_result(&path).unwrap();
    assert_eq!(file.read().unwrap(), b"old");
    assert_eq!(
        file.write_masked(br#"{"masked":true}"#).unwrap(),
        ScrubOutcome::Rewritten
    );
    assert_eq!(std::fs::read(&path).unwrap(), br#"{"masked":true}"#);

    let plain = dir.path().join("plain.json");
    std::fs::write(&plain, b"old").unwrap();
    let file = open_result(&plain).unwrap();
    assert_eq!(file.write_masked(b"new").unwrap(), ScrubOutcome::Rewritten);
    assert_eq!(std::fs::read(&plain).unwrap(), b"new");
}

#[test]
fn open_result_refuses_a_hard_linked_file_before_any_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("target.json");
    std::fs::write(&target, b"target-secret-value").unwrap();
    let linked = root.join("linked.json");
    std::fs::hard_link(&target, &linked).unwrap();
    let error = open_result(&linked).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read(&target).unwrap(), b"target-secret-value");
    assert_eq!(std::fs::read(&linked).unwrap(), b"target-secret-value");
}

#[test]
fn write_masked_refuses_a_hard_link_added_after_open_without_truncating() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.json");
    let linked = dir.path().join("linked.json");
    std::fs::write(&path, b"staged-secret-value").unwrap();
    let file = open_result(&path).unwrap();
    std::fs::hard_link(&path, &linked).unwrap();
    let error = file.write_masked(b"masked").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read(&path).unwrap(), b"staged-secret-value");
    assert_eq!(std::fs::read(&linked).unwrap(), b"staged-secret-value");
}

#[test]
fn scrub_refuses_a_hard_linked_result_file_instead_of_absent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("target.json");
    let linked = root.join("linked.json");
    std::fs::write(&target, b"staged-secret-value").unwrap();
    std::fs::hard_link(&target, &linked).unwrap();
    let error = scrub(&linked, &[binding("STAGED", "staged-secret-value")]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("multiple hard links"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), b"staged-secret-value");
    assert_eq!(std::fs::read(&linked).unwrap(), b"staged-secret-value");
}

fn unreadable_result(root: &Path, name: &str, mode: u32, linked: bool) -> (PathBuf, PathBuf) {
    let target = root.join(format!("{name}-target-{mode:o}.json"));
    let path = root.join(format!("{name}-{mode:o}.json"));
    std::fs::write(&target, b"staged-secret-value-1234").unwrap();
    if linked {
        std::fs::hard_link(&target, &path).unwrap();
    } else {
        std::fs::copy(&target, &path).unwrap();
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    (target, path)
}

#[test]
fn scrub_refuses_an_unreadable_hard_linked_result_file_instead_of_removing_it() {
    let dir = tempfile::tempdir().unwrap();
    let bindings = [binding("STAGED", "staged-secret-value-1234")];
    for mode in [0o000, 0o200] {
        let (target, linked) = unreadable_result(dir.path(), "linked", mode, true);
        let error = scrub(&linked, &bindings).unwrap_err();
        assert!(is_hard_link_refusal(&error), "{error}");
        assert_eq!(std::fs::symlink_metadata(&linked).unwrap().nlink(), 2);
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"staged-secret-value-1234");
        assert_eq!(std::fs::read(&linked).unwrap(), b"staged-secret-value-1234");
    }
}

#[test]
fn scrub_removes_a_permission_denied_unreadable_result_file() {
    let dir = tempfile::tempdir().unwrap();
    let bindings = [binding("STAGED", "staged-secret-value-1234")];
    for mode in [0o000, 0o200] {
        let (_, path) = unreadable_result(dir.path(), "unreadable", mode, false);
        assert_eq!(scrub(&path, &bindings).unwrap(), ScrubOutcome::Removed);
        assert_eq!(
            std::fs::symlink_metadata(&path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
}

#[test]
fn remove_fail_closed_truncates_a_writable_file_when_unlink_is_denied() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let locked = root.join("locked");
    std::fs::create_dir(&locked).unwrap();
    let path = locked.join("result.json");
    std::fs::write(&path, b"staged-secret-value-1234").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let outcome = remove_fail_closed(&path).unwrap();
    assert_eq!(outcome, ScrubOutcome::Rewritten);
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn remove_fail_closed_propagates_a_denied_unlink_of_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("target.json");
    std::fs::write(&target, b"keep").unwrap();
    let locked = root.join("locked");
    std::fs::create_dir(&locked).unwrap();
    let link = locked.join("link.json");
    symlink(&target, &link).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let error = remove_fail_closed(&link).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

fn opened_result(dir: &tempfile::TempDir, contents: &[u8]) -> (PathBuf, ResultFile) {
    let path = dir.path().join("result.json");
    std::fs::write(&path, contents).unwrap();
    let file = open_result(&path).unwrap();
    (path, file)
}

#[test]
fn write_masked_refuses_a_swapped_path_and_leaves_the_replacement_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (path, file) = opened_result(&dir, b"original");
    std::fs::rename(&path, dir.path().join("moved.json")).unwrap();
    std::fs::write(&path, b"other-artifact").unwrap();
    let error = file.write_masked(b"masked").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read(&path).unwrap(), b"other-artifact");
    assert_eq!(
        std::fs::read(dir.path().join("moved.json")).unwrap(),
        b"original"
    );
}

#[test]
fn write_masked_refuses_a_path_removed_after_open() {
    let dir = tempfile::tempdir().unwrap();
    let (path, file) = opened_result(&dir, b"original");
    std::fs::remove_file(&path).unwrap();
    let error = file.write_masked(b"masked").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

#[test]
fn write_or_remove_with_returns_removed_only_when_removal_succeeds() {
    assert_eq!(
        ResultFile::write_or_remove_with(|| Ok(()), || panic!("must not remove")).unwrap(),
        ScrubOutcome::Rewritten
    );
    assert_eq!(
        ResultFile::write_or_remove_with(
            || Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied")),
            || Ok(()),
        )
        .unwrap(),
        ScrubOutcome::Removed
    );
    let error = ResultFile::write_or_remove_with(
        || Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied")),
        || Err(io::Error::new(io::ErrorKind::NotFound, "gone")),
    )
    .err()
    .unwrap();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn scrub_masks_valid_json_and_removes_unparseable_or_linked_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bindings = [binding("STAGED", "staged-secret-value-1234")];
    let missing = root.join("missing.json");
    assert_eq!(scrub(&missing, &bindings).unwrap(), ScrubOutcome::Absent);

    let directory = root.join("dir.json");
    std::fs::create_dir(&directory).unwrap();
    assert_eq!(scrub(&directory, &bindings).unwrap(), ScrubOutcome::Absent);

    let file = root.join("plain");
    std::fs::write(&file, b"x").unwrap();
    assert_eq!(
        scrub(&file.join("child.json"), &bindings).unwrap(),
        ScrubOutcome::Absent
    );

    let target = root.join("target.json");
    std::fs::write(&target, b"target-secret-value-1234").unwrap();
    let link = root.join("link.json");
    symlink(&target, &link).unwrap();
    assert_eq!(scrub(&link, &bindings).unwrap(), ScrubOutcome::Removed);
    assert!(!link.exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"target-secret-value-1234");

    let valid = root.join("valid.json");
    std::fs::write(
        &valid,
        serde_json::json!({
            "result": "complete",
            "notes": "saw staged-secret-value-1234",
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(scrub(&valid, &bindings).unwrap(), ScrubOutcome::Rewritten);
    let rewritten = std::fs::read_to_string(&valid).unwrap();
    assert!(rewritten.contains("[secret:STAGED]"), "{rewritten}");
    assert!(
        !rewritten.contains("staged-secret-value-1234"),
        "{rewritten}"
    );

    let raw = root.join("raw.json");
    std::fs::write(&raw, b"not-json-revealing-staged-secret-value-1234").unwrap();
    assert_eq!(scrub(&raw, &bindings).unwrap(), ScrubOutcome::Removed);
    assert!(!raw.exists());
}

#[test]
fn remove_fail_closed_unlinks_regular_and_linked_paths_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(
        remove_fail_closed(&root.join("absent.json")).unwrap(),
        ScrubOutcome::Absent
    );
    let directory = root.join("dir");
    std::fs::create_dir(&directory).unwrap();
    assert_eq!(
        remove_fail_closed(&directory).unwrap(),
        ScrubOutcome::Absent
    );
    let target = root.join("target.json");
    std::fs::write(&target, b"keep").unwrap();
    let link = root.join("link.json");
    symlink(&target, &link).unwrap();
    assert_eq!(remove_fail_closed(&link).unwrap(), ScrubOutcome::Removed);
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    let regular = root.join("regular");
    std::fs::write(&regular, b"file").unwrap();
    assert!(remove_fail_closed(&regular.join("child")).is_err());
    let file = root.join("file.json");
    std::fs::write(&file, b"remove").unwrap();
    assert_eq!(remove_fail_closed(&file).unwrap(), ScrubOutcome::Removed);
    assert!(!file.exists());
}

#[test]
fn terminal_result_refuses_to_succeed_when_the_artifact_cannot_be_sanitized() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.json");
    std::fs::write(&path, b"original").unwrap();
    let artifact = open_result(&path).unwrap();
    std::fs::rename(&path, dir.path().join("moved.json")).unwrap();
    std::fs::write(&path, b"other-artifact").unwrap();
    let mut bodies = Vec::new();
    send_terminal_result(
        TerminalResult {
            kind: crate::adapter_data::AdapterKind::Opencode,
            effect_id: "effect".into(),
            attempt_id: "attempt".into(),
            staged_artifact: Some(&artifact),
            served_model: "model".into(),
            applied_effort: "high".into(),
            result_record: Map::new(),
            seat_result: json!({"result": "complete"}),
        },
        &mut |body| bodies.push(body),
    );
    assert!(
        matches!(
            bodies.as_slice(),
            [crate::Body::Result {
                status: crate::ResultStatus::Failed,
                result: None,
                error: Some(error),
                ..
            }] if error.contains("could not redact the staged-credential result file")
        ),
        "{bodies:?}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"other-artifact");
}
