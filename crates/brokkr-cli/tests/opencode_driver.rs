//! The real stdio driver over a fake opencode and the controller's recordings.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use brokkr_protocol::hands_data::HandsSpec;
use brokkr_protocol::native_controls::{
    SealedAssessment, SealedBoundary, SealedDialect, SealedIsolation, SealedServers, SealedServing,
    SERVING_INPUTS,
};
use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde_json::{json, Value};

use crate::qoder_driver::write_mode;

const PIN: &str = "alibaba-token-plan/qwen4-max";
const STREAM: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/pin-qwen4max-high.ndjson");
const EXPORT: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/pin-export-qwen4max.ndjson");
const EXPORT_SESSION: &str = "ses_d9fd5b642ffexUjTKfosNJTGQB";
const BOXED_STREAM: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/l3-hands-qwen4max.ndjson");
const FAILED_STREAM: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/l3-mcp-start-failure.ndjson");
const FAILED_STDERR: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/l3-mcp-start-failure.stderr");

fn fake(root: &Path) {
    std::fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    std::fs::write(root.join("stream.ndjson"), STREAM).unwrap();
    std::fs::write(root.join("export.json"), EXPORT).unwrap();
    std::fs::write(root.join("expected-session"), EXPORT_SESSION).unwrap();
    write_mode(
        &root.join("fake-opencode"),
        br#"#!/bin/sh
set -eu
if [ "$1" = export ]; then
    [ "$2" = "$(cat expected-session)" ]
    [ "$HOME" = "$(cat engine-home)" ]
    touch did-export
    if [ -f refused-export ]; then exit 7; fi
    cat export.json
    exit 0
fi
[ "$1" = run ]
[ -z "${OPENCODE_CONFIG+x}${OPENCODE_PERMISSION+x}${OPENCODE_DB+x}" ]
printf '%s' "$HOME" > engine-home
cat > prompt
if [ -f run.stderr ] && [ "$3" = --print-logs ]; then
    cat run.stderr >&2
fi
if [ -f fork ]; then
    setsid sh -c 'echo $$ > child.pid; exec sleep 20' </dev/null >/dev/null 2>&1 &
    while [ ! -s child.pid ]; do sleep 0.02; done
fi
if [ -f wait ]; then
    head -1 stream.ndjson
    exec sleep 20
fi
printf '{"result":"complete"}' > result.json
cat stream.ndjson
"#,
        0o755,
    );
}

fn driver(root: &Path, effort: &str, deadline: Duration) -> DriverProcess {
    let binary = root.join("fake-opencode").to_string_lossy().into_owned();
    DriverProcess::spawn(
        &crate::built_argv!(["driver", "opencode", "--", "-m", PIN, "--variant", effort]),
        root,
        Some(deadline),
        &SpawnEnv::InheritWith(BTreeMap::from([
            ("BROKKR_OPENCODE_BIN".into(), binary),
            ("OPENCODE_CONFIG".into(), "foreign.json".into()),
            ("OPENCODE_PERMISSION".into(), "{}".into()),
            ("OPENCODE_DB".into(), "foreign.db".into()),
            ("HOME".into(), root.to_string_lossy().into_owned()),
        ])),
    )
    .unwrap()
}

fn run(driver: DriverProcess, root: &Path, checkpoint: impl FnMut(&Value)) -> AttemptReport {
    driver.run_attempt("test", "effect", "attempt", "work", start(root), checkpoint)
}

fn start(root: &Path) -> Value {
    json!({
        "feature": "test turn", "phase": "work", "workdir": root,
        "result_path": root.join("result.json"), "allowed_results": ["complete"],
        "scratch_dir": root.join("scratch"), "role_path": root.join("charter.md"),
    })
}

#[test]
fn fake_opencode_answers_only_after_the_export_agrees() {
    let name = "opencode_driver::fake_opencode_answers_only_after_the_export_agrees";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    for (effort, failed_export) in [("high", false), ("low", false), ("high", true)] {
        let (_temp, root) = crate::qoder_driver::root();
        fake(&root);
        if failed_export {
            std::fs::write(root.join("refused-export"), "").unwrap();
        }
        let report = run(driver(&root, effort, Duration::from_secs(8)), &root, |_| {});
        assert_eq!(report.cleanup, Cleanup::Settled);
        assert!(root.join("did-export").exists(), "{report:?}");
        let prompt = std::fs::read_to_string(root.join("prompt")).unwrap();
        assert!(prompt.contains("test turn"), "{prompt:?}");
        let home = std::fs::read_to_string(root.join("engine-home")).unwrap();
        assert_eq!(
            Path::new(&home).parent(),
            Some(root.join("scratch").as_path())
        );
        match (effort, failed_export, report.outcome) {
            ("high", false, AttemptOutcome::Succeeded { result }) => {
                assert_eq!(result["result"], "complete");
                assert_eq!(
                    result["transcript"],
                    json!({"kind":"none","home":"","locator":""})
                );
                assert_eq!(result.get("total_cost_usd"), None);
                let final_row = report
                    .checkpoints
                    .iter()
                    .find(|row| row["step"] == "opencode-cli-session-finished")
                    .unwrap();
                assert_eq!(final_row["model"], PIN);
                assert_eq!(final_row["effort"], "high");
                for key in ["capture", "root_session", "session_id"] {
                    assert_eq!(final_row.get(key), None);
                }
            }
            ("low", false, AttemptOutcome::Indeterminate { .. }) => {
                let error = report.stderr;
                assert!(error.contains("opencode export disagrees with the pin 'alibaba-token-plan/qwen4-max (low)' and names 'alibaba-token-plan/qwen4-max (high)'"), "{error}");
            }
            ("high", true, AttemptOutcome::Indeterminate { .. }) => {
                let error = report.stderr;
                assert!(
                    error.contains("opencode export could not be read for the turn"),
                    "{error}"
                );
            }
            outcome => panic!("unexpected outcome {outcome:?}"),
        }
    }
}

fn boxed_start(root: &Path) -> Value {
    let sealed = SealedServing {
        dialect: SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..Default::default()
        },
        spec: Some(HandsSpec::default()),
        isolation: SealedIsolation {
            cold: SealedAssessment::Measured,
            servers: SealedServers::Hands,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut input = start(root);
    input["hands"] = json!("boxed");
    input["boundary"] = json!("namespace");
    input["artifact_root"] = json!(root.join("artifacts"));
    input[SERVING_INPUTS] = sealed.value();
    input
}

fn fake_boxed(root: &Path, stream: &str, stderr: &str) {
    fake(root);
    let first: Value = serde_json::from_str(stream.lines().next().unwrap()).unwrap();
    let session = first["sessionID"].as_str().unwrap();
    // The boxed recordings have no export. Pair them with the level 1
    // export, retargeted to the session and effort this fake serves.
    let export = EXPORT
        .replace(EXPORT_SESSION, session)
        .replace(r#""high""#, r#""low""#);
    std::fs::write(root.join("stream.ndjson"), stream).unwrap();
    std::fs::write(root.join("run.stderr"), stderr).unwrap();
    std::fs::write(root.join("expected-session"), session).unwrap();
    std::fs::write(root.join("export.json"), export).unwrap();
}

#[test]
fn boxed_opencode_checks_startup_before_exporting_the_answer() {
    let name = "opencode_driver::boxed_opencode_checks_startup_before_exporting_the_answer";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let failure = FAILED_STDERR.replace("key=brokkr-hands ", "key=brokkr ");
    for (stream, stderr, tool, refused) in [
        (BOXED_STREAM, "", Some("brokkr-hands_workspace_exec"), false),
        (FAILED_STREAM, FAILED_STDERR, None, false),
        (FAILED_STREAM, failure.as_str(), None, true),
    ] {
        let (_temp, root) = crate::qoder_driver::root();
        fake_boxed(&root, stream, stderr);
        let report = driver(&root, "low", Duration::from_secs(8)).run_attempt(
            "test",
            "effect",
            "attempt",
            "work",
            boxed_start(&root),
            |_| {},
        );
        assert_eq!(report.cleanup, Cleanup::Settled);
        assert_eq!(root.join("did-export").exists(), !refused, "{report:?}");
        let prompt = std::fs::read_to_string(root.join("prompt")).unwrap();
        assert!(prompt.contains("Your hands are boxed: write the worktree, and this result file, through the `brokkr_workspace` tool."), "{prompt:?}");
        let call = report
            .checkpoints
            .iter()
            .find(|row| row["step"] == "seat-turn");
        assert_eq!(call.and_then(|row| row["tool"].as_str()), tool);
        if refused {
            assert!(
                matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
                "{report:?}"
            );
            assert!(
                report
                    .stderr
                    .contains("opencode's workspace hands server did not start"),
                "{report:?}"
            );
        } else {
            let AttemptOutcome::Succeeded { result } = report.outcome else {
                panic!("boxed turn did not succeed: {report:?}");
            };
            assert_eq!(result["result"], "complete");
        }
        assert!(!report.stderr.contains("timestamp="), "{}", report.stderr);
        assert!(
            !report.stderr.contains("server unavailable"),
            "{}",
            report.stderr
        );
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Complete,
    Kill,
    Deadline,
}

#[cfg(target_os = "linux")]
fn end_with_setsid_child(end: End) {
    use rustix::process::{kill_process, test_kill_process, Pid, Signal};

    let (_temp, root) = crate::qoder_driver::root();
    fake(&root);
    std::fs::write(root.join("fork"), "").unwrap();
    if end != End::Complete {
        std::fs::write(root.join("wait"), "").unwrap();
    }
    let duration = if end == End::Deadline { 2 } else { 8 };
    let driver = driver(&root, "high", Duration::from_secs(duration));
    let leader = Pid::from_raw(i32::try_from(driver.group()).unwrap()).unwrap();
    let mut killed = false;
    let report = run(driver, &root, |row| {
        if end == End::Kill && row["step"] == "turn-started" {
            kill_process(leader, Signal::KILL).unwrap();
            killed = true;
        }
    });
    let child = std::fs::read_to_string(root.join("child.pid")).unwrap();
    let child = Pid::from_raw(child.trim().parse().unwrap()).unwrap();
    assert_eq!(killed, end == End::Kill);
    assert_eq!(report.cleanup, Cleanup::Settled, "{end:?}: {report:?}");
    assert_eq!(
        report.deadline_killed,
        end == End::Deadline,
        "{end:?}: {report:?}"
    );
    assert_eq!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        end == End::Complete,
        "{end:?}: {report:?}"
    );
    assert_eq!(
        test_kill_process(child),
        Err(rustix::io::Errno::SRCH),
        "{end:?}: child {child:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn opencode_attempt_reaps_setsid_children_on_end_kill_and_deadline() {
    let name = "opencode_driver::opencode_attempt_reaps_setsid_children_on_end_kill_and_deadline";
    if brokkr_protocol::process::in_its_own_engine(name) {
        for end in [End::Complete, End::Kill, End::Deadline] {
            end_with_setsid_child(end);
        }
    }
}
