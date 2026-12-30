use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::invocation::{ultra_args, ultra_env_root, ultra_export_body, ultra_seat_start};
use crate::adapter_data::AdapterKind;
use crate::adapters::tests::executable;
use crate::drivers::opencode::auth::tests::ACCESS_SECRET;

fn run_script(
    name: &str,
    action: impl FnOnce(&Path) -> String,
) -> (tempfile::TempDir, PathBuf, Vec<crate::Body>) {
    run_script_with(name, action, |_| {})
}

fn fixture(
    name: &str,
) -> (
    crate::env_guard::EnvGuard,
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let (guard, dir, root) = ultra_env_root();
    let workdir = root.join("work");
    fs::create_dir_all(&workdir).unwrap();
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let result = out.join(format!("result-{name}.json"));
    (guard, dir, workdir, out, result)
}

fn run_script_with(
    name: &str,
    action: impl FnOnce(&Path) -> String,
    configure: impl FnOnce(&mut serde_json::Value),
) -> (tempfile::TempDir, PathBuf, Vec<crate::Body>) {
    let (mut guard, dir, workdir, _out, result) = fixture(name);
    let root = workdir.parent().unwrap().to_path_buf();
    let proof = root.join(format!("proof-{name}.json"));
    let scratch = tempfile::tempdir().unwrap();
    let action = action(&result);
    let script = format!(
        "#!/bin/sh\nset -eu\n{}\nsession=\"${{11}}\"\ncat >/dev/null\nprintf '{{\"type\":\"step_start\",\"sessionID\":\"%s\"}}\n' \"$session\"\nprintf '{{\"type\":\"text\",\"sessionID\":\"%s\",\"part\":{{\"text\":\"{ACCESS_SECRET}\"}}}}\n' \"$session\"\nprintf '{{\"type\":\"step_finish\",\"sessionID\":\"%s\",\"part\":{{\"reason\":\"stop\",\"messageID\":\"m2\",\"cost\":0,\"tokens\":{{\"input\":1,\"output\":1,\"reasoning\":0,\"cache\":{{\"read\":0,\"write\":0}}}}}}}}\n' \"$session\"\nprintf '{{\"result\":\"complete\",\"notes\":\"{ACCESS_SECRET} notes\"}}\n' > '{result}'\ncp '{result}' '{proof}'\n{action}\n",
        ultra_export_body(),
        result = result.display(),
        proof = proof.display(),
    );
    let fake = executable(&root, &format!("fake-{name}"), &script);
    guard.set("BROKKR_OPENCODE_BIN", fake.to_str().unwrap());
    let mut start = ultra_seat_start(&root, &workdir, &result, scratch.path());
    configure(&mut start);
    let bodies = run_unread(&start);
    let written = fs::read_to_string(&proof)
        .unwrap_or_else(|error| panic!("child must write the result file before cleanup: {error}"));
    assert!(
        written.contains(ACCESS_SECRET),
        "proof that the child wrote plaintext before cleanup: {written}"
    );
    fs::remove_file(&proof).unwrap();
    (dir, result, bodies)
}

fn run_unread(start: &serde_json::Value) -> Vec<crate::Body> {
    let mut bodies = Vec::new();
    crate::adapters::start::run_seat_unread_with(
        &crate::drivers::opencode::auth::tests::services(),
        AdapterKind::Opencode,
        &ultra_args(),
        start,
        None,
        &mut |body| bodies.push(body),
    );
    bodies
}

fn wire_without_secret(bodies: &[crate::Body]) -> String {
    let wire = serde_json::to_string(bodies).unwrap();
    assert!(!wire.contains(ACCESS_SECRET), "wire leaked secret: {wire}");
    wire
}

fn failed_error(bodies: &[crate::Body]) -> Option<&str> {
    bodies.iter().find_map(|body| match body {
        crate::Body::Result {
            status: crate::ResultStatus::Failed,
            error: Some(error),
            ..
        } => Some(error.as_str()),
        _ => None,
    })
}

fn assert_cleanup_failure_surfaced(bodies: &[crate::Body]) {
    let wire = wire_without_secret(bodies);
    assert!(
        failed_error(bodies).is_some_and(
            |error| error.contains("could not clean the staged-credential result file")
        ),
        "cleanup failure must be surfaced: {wire}"
    );
}

fn assert_no_result(bodies: &[crate::Body]) {
    assert!(
        !bodies
            .iter()
            .any(|body| matches!(body, crate::Body::Result { .. })),
        "a signalled turn sends no result: {bodies:?}"
    );
}

fn restore_parent_permissions(result: &Path) {
    let parent = result.parent().unwrap();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).unwrap();
}

fn lock_result_as_symlink(result: &Path) -> (PathBuf, PathBuf, String) {
    let parent = result.parent().unwrap().to_path_buf();
    let sibling = parent.join("keep.txt");
    let action = format!(
        "printf keep > '{}'; rm -f '{}'; ln -s '{}' '{}'; chmod 500 '{}'",
        sibling.display(),
        result.display(),
        sibling.display(),
        result.display(),
        parent.display(),
    );
    (parent, sibling, action)
}

fn assert_artifact_masked_or_gone(path: &Path) {
    match fs::read_to_string(path) {
        Ok(text) => {
            if text.is_empty() {
                return;
            }
            assert!(
                !text.contains(ACCESS_SECRET),
                "artifact leaked secret: {text}"
            );
            assert!(
                text.contains("[secret:GOOGLE_AI_PLAN_CREDENTIAL]"),
                "{text}"
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("artifact still present and unreadable: {error}"),
    }
}

#[test]
fn staged_refresh_error_masks_the_written_result_artifact() {
    let (_dir, result, bodies) =
        run_script("staged-refresh", |_| "rm -f \"$OPENCODE_DB\"".to_owned());
    wire_without_secret(&bodies);
    assert_artifact_masked_or_gone(&result);
}

#[test]
fn nonzero_exit_masks_the_written_result_artifact() {
    let (_dir, result, bodies) = run_script("nonzero-exit", |_| "exit 7".to_owned());
    wire_without_secret(&bodies);
    assert!(failed_error(&bodies).is_some_and(|error| error.contains('7')));
    assert_artifact_masked_or_gone(&result);
}

#[test]
fn read_only_owned_result_artifact_is_masked_before_the_turn_succeeds() {
    let (_dir, result, bodies) = run_script("read-only", |result| {
        format!("chmod 400 '{}'", result.display())
    });
    let wire = wire_without_secret(&bodies);
    let Some(crate::Body::Result {
        status: crate::ResultStatus::Succeeded,
        result: Some(value),
        ..
    }) = bodies
        .iter()
        .rev()
        .find(|body| matches!(body, crate::Body::Result { .. }))
    else {
        panic!("read-only artifact turn must still report its masked result: {wire}");
    };
    assert_eq!(value["notes"], "[secret:GOOGLE_AI_PLAN_CREDENTIAL] notes");
    assert_eq!(
        fs::metadata(&result).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let artifact = fs::read_to_string(&result).unwrap();
    assert!(
        !artifact.contains(ACCESS_SECRET),
        "artifact leaked secret: {artifact}"
    );
    assert!(
        artifact.contains("[secret:GOOGLE_AI_PLAN_CREDENTIAL]"),
        "{artifact}"
    );
}

#[test]
fn post_turn_result_symlink_never_overwrites_its_target() {
    let (_dir, result, bodies) = run_script("symlink", |result| {
        fs::create_dir_all(result.parent().unwrap()).unwrap();
        let target = result.with_file_name("other-artifact.txt");
        fs::write(&target, "other artifact content").unwrap();
        format!(
            "rm -f '{result}'; ln -s '{target}' '{result}'",
            result = result.display(),
            target = target.display(),
        )
    });
    let target = result.with_file_name("other-artifact.txt");
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "other artifact content"
    );
    assert!(
        !bodies.iter().any(|body| matches!(
            body,
            crate::Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "a symlinked result path must not succeed: {bodies:?}"
    );
    assert!(
        !result.exists(),
        "the symlink itself is scrubbed fail-closed"
    );
}

#[test]
fn signal_exit_masks_the_written_result_artifact() {
    let (_dir, result, bodies) = run_script("signal", |_| "kill -KILL $$".to_owned());
    assert_no_result(&bodies);
    assert_artifact_masked_or_gone(&result);
}

#[test]
fn staged_refresh_error_truncates_a_result_in_an_unwritable_parent() {
    let (dir, result, bodies) = run_script("locked-parent", |result| {
        format!(
            "chmod 500 '{}'; rm -f \"$OPENCODE_DB\"",
            result.parent().unwrap().display()
        )
    });
    assert!(
        !bodies.iter().any(|body| matches!(
            body,
            crate::Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "the turn must not succeed: {bodies:?}"
    );
    let parent = result.parent().unwrap().to_path_buf();
    assert_eq!(fs::read(&result).unwrap(), b"");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert_artifact_masked_or_gone(&result);
    drop(dir);
}

#[test]
fn cleanup_failure_is_surfaced_and_never_reports_success() {
    let (dir, result, bodies) = run_script_with(
        "cleanup-failure",
        |result| format!("{}; exit 7", lock_result_as_symlink(result).2),
        |_| {},
    );
    assert_cleanup_failure_surfaced(&bodies);
    let (_, sibling, _) = lock_result_as_symlink(&result);
    assert_eq!(fs::read_to_string(&sibling).unwrap(), "keep");
    restore_parent_permissions(&result);
    drop(dir);
}

#[test]
fn stale_preexisting_result_is_never_deleted_or_rewritten_before_spawn() {
    let (mut guard, dir, workdir, _out, result) = fixture("stale");
    let root = workdir.parent().unwrap().to_path_buf();
    let stale = r#"{"result":"complete","notes":"pre-existing stale result"}"#;
    fs::write(&result, stale).unwrap();
    let marker = root.join("child-ran");
    let script = format!("#!/bin/sh\nset -eu\n: > '{}'\n", marker.display());
    let fake = executable(&root, "fake-stale", &script);
    guard.set("BROKKR_OPENCODE_BIN", fake.to_str().unwrap());
    let scratch = tempfile::tempdir().unwrap();
    let start = ultra_seat_start(&root, &workdir, &result, scratch.path());
    let bodies = run_unread(&start);
    assert!(!marker.exists(), "child must not spawn with a stale result");
    assert_eq!(fs::read_to_string(&result).unwrap(), stale);
    assert!(
        failed_error(&bodies)
            .is_some_and(|error| error.contains("already existed before the turn started")),
        "stale result must still refuse: {bodies:?}"
    );
    drop(dir);
}

const SIGNAL_CLEANUP_ROLE: &str = "BROKKR_OPENCODE_SIGNAL_CLEANUP_PROBE";

#[test]
fn signal_cleanup_failure_is_surfaced_without_touching_the_symlink_target() {
    for probe in [false, true] {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "adapters::opencode::tests::artifacts::signal_cleanup_failure_scenario",
                "--ignored",
                "--nocapture",
            ])
            .env(SIGNAL_CLEANUP_ROLE, if probe { "probe" } else { "turn" })
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "probe={probe}: scenario failed: {stderr}{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(
            stderr.contains("could not clean the staged-credential result file"),
            "probe={probe}: cleanup diagnostic must reach stderr: {stderr}"
        );
    }
}

#[test]
#[ignore = "played only when a test re-executes this binary"]
fn signal_cleanup_failure_scenario() {
    let Some(mode) = std::env::var_os(SIGNAL_CLEANUP_ROLE) else {
        return;
    };
    let probe = mode == "probe";
    let name = if probe {
        "probe-signal-cleanup-failure"
    } else {
        "signal-cleanup-failure"
    };
    let (dir, result, bodies) = run_script_with(
        name,
        |result| {
            let (_, _, action) = lock_result_as_symlink(result);
            format!("{action}; kill -KILL $$")
        },
        |start| {
            if probe {
                start["probe"] = serde_json::json!(true);
            }
        },
    );
    assert_no_result(&bodies);
    let (_, sibling, _) = lock_result_as_symlink(&result);
    assert_eq!(fs::read_to_string(&sibling).unwrap(), "keep");
    assert!(fs::symlink_metadata(&result)
        .unwrap()
        .file_type()
        .is_symlink());
    restore_parent_permissions(&result);
    drop(dir);
}

#[test]
fn dialect_turn_with_a_hard_linked_result_never_reports_success() {
    let (dir, _result, bodies) = run_script_with(
        "dialect-hard-link",
        |result| {
            format!(
                "ln '{}' '{}'",
                result.display(),
                result.with_file_name("linked-result.json").display()
            )
        },
        |start| {
            start["input"]["dialect_exec"] = serde_json::json!({
                "success_result": "drafted",
                "failure_result": "fail",
                "change": {}
            });
        },
    );
    assert!(
        !bodies.iter().any(|body| matches!(
            body,
            crate::Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "hard-linked plaintext result must never report success: {bodies:?}"
    );
    assert_cleanup_failure_surfaced(&bodies);
    drop(dir);
}

#[test]
fn probe_and_dialect_cleanup_failures_are_surfaced() {
    for (name, probe) in [
        ("probe-cleanup-failure", true),
        ("dialect-cleanup-failure", false),
    ] {
        let (dir, result, bodies) = run_script_with(
            name,
            |result| format!("{}; exit 7", lock_result_as_symlink(result).2),
            |start| {
                if probe {
                    start["probe"] = serde_json::json!(true);
                } else {
                    start["input"]["dialect_exec"] = serde_json::json!({"success_result": "drafted", "failure_result": "fail", "change": {}});
                }
            },
        );
        assert_cleanup_failure_surfaced(&bodies);
        restore_parent_permissions(&result);
        drop(dir);
    }
}

#[test]
fn staged_cleanup_without_a_result_path_is_a_noop_on_exit_error() {
    let (_dir, _result, bodies) = run_script_with(
        "no-result-path",
        |_| "exit 7".to_owned(),
        |start| {
            start["input"]
                .as_object_mut()
                .unwrap()
                .remove("result_path");
        },
    );
    wire_without_secret(&bodies);
    assert!(
        failed_error(&bodies).is_some_and(|error| error.contains('7')),
        "nonzero exit must still be reported: {bodies:?}"
    );
}
