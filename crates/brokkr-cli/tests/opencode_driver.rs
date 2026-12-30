//! The real stdio driver over a fake opencode and the controller's recordings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brokkr_protocol::hands_data::HandsSpec;
use brokkr_protocol::native_controls::{
    SealedAssessment, SealedBoundary, SealedDialect, SealedIsolation, SealedServers, SealedServing,
    SERVING_INPUTS,
};
use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde_json::{json, Value};

use crate::driver_dispatch::adapter_recording;
use crate::qoder_driver::write_mode;

mod boxed;

const PIN: &str = "alibaba-token-plan/qwen4-max";
const EXPORT_SESSION: &str = "ses_d93c3792cffeO5ZPwhi5fL97pq";

fn recording(name: &str) -> String {
    adapter_recording(&Path::new("../../docs/evidence/adapters/opencode-cli-2-5").join(name))
}

fn fake(root: &Path) {
    std::fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    std::fs::write(
        root.join("stream.ndjson"),
        recording("pin-qwen4max-high.ndjson"),
    )
    .unwrap();
    std::fs::write(
        root.join("export.json"),
        recording("pin-export-qwen4max.json"),
    )
    .unwrap();
    std::fs::write(root.join("expected-session"), EXPORT_SESSION).unwrap();
    write_mode(
        &root.join("fake-opencode"),
        br#"#!/bin/sh
set -eu
if [ "$1" = session ]; then
    [ "$2" = export ] && [ "$3" = --standalone ] && [ "$4" = --print-logs ]
    [ "$5" = "$(cat launched-session)" ]
    [ "$HOME" = "$(cat engine-home)" ]
    touch did-export
    if [ -f refused-export ]; then exit 7; fi
    sed "s/$(cat expected-session)/$5/g" export.json
    exit 0
fi
[ "$1" = run ] && [ "$2" = --standalone ] && [ "$3" = --print-logs ]
[ "${10}" = -s ]
printf '%s' "${11}" > launched-session
[ "$(cat "$XDG_CONFIG_HOME/opencode/service.json")" = '{"disabled":true}' ]
[ -z "${OPENCODE_CONFIG+x}${OPENCODE_PERMISSION+x}" ]
[ "$OPENCODE_DB" != foreign.db ]
[ -d "$(dirname "$OPENCODE_DB")" ]
printf '%s' "$HOME" > engine-home
cat > prompt
if [ -f run.stderr ] && [ "$3" = --print-logs ]; then
    cat run.stderr >&2
fi
if [ -f fork ]; then
    for generation in serve pty; do
        setsid sh -c 'echo $$ > "$1.pid"; exec sleep 20' child "$generation" </dev/null >/dev/null 2>&1 &
        while [ ! -s "$generation.pid" ]; do sleep 0.02; done
    done
fi
if [ -f wait ]; then
    sed -n "1s/$(cat expected-session)/${11}/gp" stream.ndjson
    exec sleep 20
fi
printf '{"result":"complete"}' > result.json
sed "s/$(cat expected-session)/${11}/g" stream.ndjson
"#,
        0o755,
    );
}

fn finished_session_row(checkpoints: &[Value]) -> &Value {
    checkpoints
        .iter()
        .find(|row| row["step"] == "opencode-cli-session-finished")
        .unwrap()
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
            Some(Path::new("/tmp").canonicalize().unwrap().as_path())
        );
        match (effort, failed_export, report.outcome) {
            ("high", false, AttemptOutcome::Succeeded { result }) => {
                assert_eq!(result["result"], "complete");
                assert_eq!(
                    result["transcript"],
                    json!({"kind":"none","home":"","locator":""})
                );
                assert_eq!(result.get("total_cost_usd"), None);
                let final_row = finished_session_row(&report.checkpoints);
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
    let export = recording("pin-export-qwen4max.json")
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
    let boxed = recording("l3-scripted-hands-call.ndjson")
        .replace("brokkr-hands_workspace_exec", "brokkr_workspace");
    let failed = recording("l3-mcp-start-failure.ndjson");
    let stderr = recording("l3-mcp-start-failure.stderr");
    let failure = stderr.replace("server=brokkr-hands ", "server=brokkr ");
    for (stream, stderr, tool, refused_server) in [
        (boxed.as_str(), "", Some("brokkr_workspace"), None),
        (failed.as_str(), "", None, None),
        (failed.as_str(), stderr.as_str(), None, Some("brokkr-hands")),
        (failed.as_str(), failure.as_str(), None, Some("brokkr")),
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
        for checkpoint in &report.checkpoints {
            crate::driver_dispatch::assert_v10_checkpoint(checkpoint);
        }
        assert_eq!(
            root.join("did-export").exists(),
            refused_server.is_none(),
            "{report:?}"
        );
        let prompt = std::fs::read_to_string(root.join("prompt")).unwrap();
        assert!(prompt.contains("Your hands are boxed: write the worktree, and this result file, through the `brokkr_workspace` tool."), "{prompt:?}");
        let call = report
            .checkpoints
            .iter()
            .find(|row| row["step"] == "seat-turn");
        assert_eq!(call.and_then(|row| row["tool"].as_str()), tool);
        if let Some(server) = refused_server {
            assert!(
                matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
                "{report:?}"
            );
            assert!(
                report.stderr.contains(&format!(
                    "opencode's workspace hands server did not start: {server}"
                )),
                "{report:?}"
            );
        } else {
            let AttemptOutcome::Succeeded { result } = report.outcome else {
                panic!("boxed turn did not succeed: {report:?}");
            };
            assert_eq!(result["result"], "complete");
            crate::driver_dispatch::assert_v10_result(&result);
        }
        assert!(!report.stderr.contains("timestamp="), "{}", report.stderr);
        assert!(
            !report.stderr.contains("mcp connect failed"),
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
    use rustix::process::{kill_process, Pid, Signal};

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
    for generation in ["serve", "pty"] {
        assert_pid_gone(
            &root.join(format!("{generation}.pid")),
            &format!("{end:?}: {generation}"),
        );
    }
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

const RESUME_SESSION: &str = "ses_d93c7d09dffeMItcDPT6eIL1Pc";

fn history(root: &Path) {
    std::fs::write(root.join("charter.md"), "Use the code word.").unwrap();
    std::fs::write(root.join("cold.ndjson"), recording("resume-cold.ndjson")).unwrap();
    std::fs::write(root.join("warm.ndjson"), recording("resume-warm.ndjson")).unwrap();
    let mut history: Value =
        serde_json::from_str(&recording("session-export-resumed.json")).unwrap();
    // Replay the first two turns, which share the low pin.
    history["info"]["location"]["directory"] = json!(root);
    history["info"]["model"] = history["messages"][1]["model"].clone();
    history["messages"].as_array_mut().unwrap().truncate(6);
    let mut cold = history.clone();
    cold["messages"].as_array_mut().unwrap().truncate(3);
    std::fs::write(root.join("cold.json"), cold.to_string()).unwrap();
    std::fs::write(root.join("warm.json"), history.to_string()).unwrap();
    let mut lost = history.clone();
    lost["messages"].as_array_mut().unwrap().drain(..3);
    std::fs::write(root.join("lost-history.json"), lost.to_string()).unwrap();
    let mut moved = history.clone();
    moved["info"]["location"]["directory"] = json!(root.join("other-dir"));
    std::fs::write(root.join("moved-dir.json"), moved.to_string()).unwrap();
    std::fs::write(
        root.join("config-warn.stderr"),
        recording("cap-invalid-json-deny.stderr"),
    )
    .unwrap();
    history["messages"][4]["model"]["variant"] = json!("high");
    std::fs::write(root.join("wrong-pin.json"), history.to_string()).unwrap();
}

fn fake_resume(root: &Path) {
    write_mode(
        &root.join("fake-opencode"),
        br#"#!/bin/sh
set -eu
[ -n "$OPENCODE_DB" ]
[ -z "${OPENCODE_CONFIG+x}${OPENCODE_PERMISSION+x}" ]
case "$1" in
--version)
    [ "$2" = --standalone ] && [ "$3" = --print-logs ]
    [ -r "$OPENCODE_MODELS_PATH" ]
    printf 'version\n' >> version-calls
    if [ -f version-config-warn ]; then cat config-warn.stderr >&2; fi
    if [ -f drift ]; then printf 'opencode v2.5.2\n'; else printf 'opencode v2.6.4\n'; fi
    ;;
session)
    [ "$2" = export ] && [ "$3" = --standalone ] && [ "$4" = --print-logs ]
    if [ -f export-config-warn ]; then cat config-warn.stderr >&2; fi
    if [ -f missing-export ] && [ "$(cat missing-export)" = "$OPENCODE_DB" ]; then
        printf 'Session not found: %s\n' "$5" >&2
        exit 1
    fi
    if [ -f unavailable-export ] && [ "$(cat unavailable-export)" = "$OPENCODE_DB" ]; then exit 7; fi
    if [ -f post-missing-export ] && [ -f run-calls ]; then
        printf 'Session not found: %s\n' "$5" >&2
        exit 1
    fi
    if [ -f post-bad-json ] && [ -f run-calls ]; then
        printf '{not json\n'
        exit 0
    fi
    if [ -f post-held-stdout ] && [ -f run-calls ]; then
        sleep 20 </dev/null 2>/dev/null &
    fi
    if [ -f detached-export ] && [ -f run-calls ]; then
        setsid sh -c 'echo $$ > export-child.pid; exec sleep 30' </dev/null >/dev/null &
        while [ ! -s export-child.pid ]; do sleep 0.01; done
    fi
    cat "$OPENCODE_DB"
    ;;
run)
    [ "$2" = --standalone ] && [ "$3" = --print-logs ] && [ "${10}" = -s ]
    printf '%s\n' "$@" > argv
    cat >/dev/null
    id="${11}"
    printf '%s\n' "$id" >> run-calls
    replay() { sed "s/ses_d93c7d09dffeMItcDPT6eIL1Pc/$id/g" "$1"; }
    if [ -f kept-db ] && [ "$OPENCODE_DB" = "$(cat kept-db)" ]; then
        [ "$HOME" != "$(cat cold-home)" ]
        if [ -f rate-limit ]; then
            printf '%s\n' '{"type":"error","sessionID":"","error":{"type":"provider.auth","message":"rate limited","status":429}}'
            exit 1
        fi
        if [ -f exit-seven ]; then exit 7; fi
        if [ -f wrong-pin ]; then replay wrong-pin.json > "$OPENCODE_DB"; fi
        if [ -f lost-history ]; then replay lost-history.json > "$OPENCODE_DB"; fi
        if [ -f moved-dir ]; then replay moved-dir.json > "$OPENCODE_DB"; fi
        if [ -f append ]; then replay warm.json > "$OPENCODE_DB"; fi
        if [ -f warm-detached ]; then
            setsid sh -c 'echo $$ > warm-child.pid; exec sleep 30' </dev/null >/dev/null 2>&1 &
            while [ ! -s warm-child.pid ]; do sleep 0.01; done
        fi
        replay warm.ndjson
        if [ -f warm-result-dir ]; then
            mkdir result.json
        else
            printf '{"result":"complete","notes":"warm"}' > result.json
        fi
    else
        if [ ! -f kept-db ]; then
            printf '%s' "$HOME" > cold-home
            printf '%s' "$OPENCODE_DB" > kept-db
        else
            : > cold-ran
        fi
        replay cold.json > "$OPENCODE_DB"
        replay cold.ndjson
        if [ ! -f cold-no-result ]; then
            printf '{"result":"complete"}' > result.json
        fi
    fi
    ;;
esac
"#,
        0o755,
    );
}

fn resume_root() -> (tempfile::TempDir, std::path::PathBuf) {
    let (temp, root) = crate::qoder_driver::root();
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    (temp, workspace)
}

pub(super) fn stamp_offer(context: &mut Value, offer: Option<&Value>) -> Option<String> {
    offer.map(|launch| {
        let id = launch["root_session"]["id"].as_str().unwrap();
        context["originating_harness_version"] = launch["root_session"]["harness_version"].clone();
        context["owned_target"] = json!({
            "provider_id": id,
            "persistence_locator": launch["transcript"]["locator"],
            "persistence_home": launch["transcript"]["home"],
        });
        id.to_string()
    })
}

pub(super) fn kept_home(root: &Path) -> std::path::PathBuf {
    let home = root.parent().unwrap().join("engine-user");
    std::fs::create_dir_all(&home).unwrap();
    let keyed = brokkr_hands::hands::Keyed::of(&home, &root.join(".forge"));
    keyed
        .path()
        .join(brokkr_hands::hands::SEAT_SCRATCH)
        .join("00000000-0000-0000-0000-000000000001")
        .join("kept-test-seat")
}

fn resume_attempt(root: &Path, offer: Option<&Value>) -> AttemptReport {
    resume_attempt_at(root, root, offer, |_| {})
}

fn resume_attempt_at(
    root: &Path,
    workdir: &Path,
    offer: Option<&Value>,
    tune: impl FnOnce(&mut Value),
) -> AttemptReport {
    resume_attempt_at_deadline(root, workdir, offer, Duration::from_secs(8), tune)
}

fn resume_attempt_at_deadline(
    root: &Path,
    workdir: &Path,
    offer: Option<&Value>,
    deadline: Duration,
    tune: impl FnOnce(&mut Value),
) -> AttemptReport {
    let argv = crate::built_argv!([
        "driver",
        "opencode",
        "--",
        "-m",
        "deepseek/deepseek-flash",
        "--variant",
        "low"
    ]);
    resume_attempt_with_argv(root, workdir, offer, deadline, &argv, tune)
}

fn resume_attempt_with_argv(
    root: &Path,
    workdir: &Path,
    offer: Option<&Value>,
    deadline: Duration,
    argv: &[String],
    tune: impl FnOnce(&mut Value),
) -> AttemptReport {
    use brokkr_protocol::adapter_data::ATTEMPT_DEADLINE_MONO_MS;
    use brokkr_protocol::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};

    let binary = root.join("fake-opencode").to_string_lossy().into_owned();
    let process = DriverProcess::spawn(
        argv,
        root,
        Some(deadline),
        &SpawnEnv::InheritWith(BTreeMap::from([
            ("BROKKR_OPENCODE_BIN".into(), binary),
            (
                "XDG_DATA_HOME".into(),
                root.join("operator-xdg").to_string_lossy().into_owned(),
            ),
        ])),
    )
    .unwrap();
    let watchdog_deadline_ms = process.deadline_mono_ms().expect("armed watchdog deadline");
    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed
        .isolation
        .resume
        .insert("work-site".into(), SealedAssessment::Measured);
    let mut context = json!({
        "declared_transcript_kind": "opencode-session",
        "declared_root_session_kind": "opencode-session",
        "assessment": {
            "work-site": {
                "status": "supported", "identity": {"applies_to": "2.6.4"},
                "classes": ["work"], "boundaries": ["not applicable"], "hands": "none",
                "evidence": {"accounting": "resume-warm"}
            }
        }
    });
    let offered = stamp_offer(&mut context, offer);
    let result_path = workdir.join("result.json");
    let _ = std::fs::remove_file(&result_path);
    let mut input = json!({
        "feature": "session replay", "phase": "work", "workdir": workdir,
        "result_path": result_path, "allowed_results": ["complete"],
        (brokkr_protocol::adapter_data::KEPT_SESSION_HOME): kept_home(root),
        (ATTEMPT_DEADLINE_MONO_MS): watchdog_deadline_ms,
        "scratch_dir": root.join("scratch"), "role_path": root.join("charter.md"),
        "boundary": "not applicable", "hands": "none", "resume_context": context,
        (SERVING_INPUTS): sealed.value(),
    });
    tune(&mut input);
    process.run_attempt_resuming("test", "effect", "attempt", "work", input, offered, |_| {})
}

fn replay(root: &Path) -> Value {
    history(root);
    fake_resume(root);
    let report = resume_attempt(root, None);
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    launch(&report).clone()
}

pub(super) fn launch(report: &AttemptReport) -> &Value {
    report
        .checkpoints
        .iter()
        .find(|row| row.get("launch").is_some())
        .unwrap()
}

fn store_home(cold: &Value) -> &Path {
    Path::new(cold["transcript"]["home"].as_str().unwrap())
}

fn record_cold_attempt(root: &Path, cold: &Value) -> brokkr_store::Store {
    use brokkr_core::envelope::EventType;

    let mut store = brokkr_store::Store::open(&root.join("sweep.db")).unwrap();
    let run = "run-opencode";
    let effect = "effect";
    let tree = store_home(cold).parent().unwrap().parent().unwrap();
    let attempt = tree.file_name().unwrap().to_str().unwrap();
    let manifest = json!({"engine": brokkr_runtime::bundle::ENGINE_VERSION});
    store.create_run(run, "resume", "test", &manifest).unwrap();
    for (kind, payload, id) in [
        (
            EventType::RunStarted,
            json!({"feature":"resume", "manifest":manifest}),
            None,
        ),
        (EventType::PhaseEntered, json!({"phase":"work"}), None),
        (
            EventType::EffectRequested,
            json!({"effect_id":effect, "seat":"work"}),
            None,
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id":effect, "attempt_id":attempt, "kept_session_sites": ["test-seat"]}),
            Some(attempt),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id":effect, "attempt_id":attempt, "checkpoint":cold}),
            Some(attempt),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id":effect, "result":{"result":"complete"}}),
            Some(attempt),
        ),
    ] {
        store
            .append_next(run, kind, payload, None, id.map(str::to_owned))
            .unwrap();
    }
    store
        .record_seat_tree(run, effect, attempt, tree.parent().unwrap())
        .unwrap();
    store
}

fn sweep_opencode_scratch(root: &Path) {
    let out = crate::built::brokkr(["queue", "sweep", "--db"])
        .arg(root.join("sweep.db"))
        .current_dir(root)
        .env("TMPDIR", root)
        .env("HOME", root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn opencode_store_survives_sweep_until_a_later_rejoin_and_is_reaped_on_run_end() {
    let name = "opencode_driver::opencode_store_survives_sweep_until_a_later_rejoin_and_is_reaped_on_run_end";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let home = store_home(&cold);
    let mut store = record_cold_attempt(&root, &cold);

    sweep_opencode_scratch(&root);
    assert_eq!(
        std::fs::read_to_string(home.join("session-export.json")).unwrap(),
        std::fs::read_to_string(home.join("sessions.db")).unwrap()
    );
    assert_eq!(store.tree_sweeps().unwrap().len(), 0);

    std::fs::write(root.join("append"), "").unwrap();
    let warm = resume_attempt(&root, Some(&cold));
    assert!(
        matches!(warm.outcome, AttemptOutcome::Succeeded { .. }),
        "{warm:?}"
    );
    assert_eq!(launch(&warm)["launch"], "resumed");
    assert_eq!(launch(&warm)["transcript"], cold["transcript"]);

    store
        .append_next(
            "run-opencode",
            brokkr_core::envelope::EventType::RunCompleted,
            json!({}),
            None,
            None,
        )
        .unwrap();
    sweep_opencode_scratch(&root);
    assert_eq!(
        std::fs::metadata(home).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    let swept = store.tree_sweeps().unwrap();
    assert_eq!(swept.len(), 1);
    assert_eq!(swept[0].path, home.parent().unwrap().parent().unwrap());
}

#[test]
fn fake_opencode_keeps_cold_root_and_confirms_only_an_appended_rejoin() {
    let name =
        "opencode_driver::fake_opencode_keeps_cold_root_and_confirms_only_an_appended_rejoin";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    assert_eq!(cold["launch"], "cold");
    let id = cold["root_session"]["id"].as_str().unwrap();
    assert!(brokkr_core::seat::is_opencode_session_id(id));
    assert_ne!(id, RESUME_SESSION);
    assert_eq!(
        cold["root_session"],
        json!({
            "id": id, "kind": "opencode-session", "harness_version": "2.6.4", "persistent": true,
        })
    );
    assert_eq!(cold["transcript"]["locator"], id);
    assert_resume_argv(&root, id);
    let home = store_home(&cold);
    assert_eq!(home.parent(), Some(kept_home(&root).as_path()));
    assert!(!home.starts_with(&root));
    assert_eq!(
        std::fs::read_to_string(home.join("session-export.json")).unwrap(),
        std::fs::read_to_string(home.join("sessions.db")).unwrap()
    );

    let saved = home.join("session-export.json");
    let database = home.join("sessions.db");
    std::fs::write(root.join("wrong-pin"), "").unwrap();
    std::fs::copy(&saved, &database).unwrap();
    let report = resume_attempt(&root, Some(&cold));
    assert!(report
        .checkpoints
        .iter()
        .all(|row| row.get("launch").is_none()));
    assert!(
        matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
        "{report:?}"
    );
    assert!(
        report
            .stderr
            .contains("names 'deepseek/deepseek-flash (high)'"),
        "wrong-pin: {report:?}"
    );
    std::fs::remove_file(root.join("wrong-pin")).unwrap();

    for (mode, words) in [
        ("no-append", "does not show the current turn appended"),
        (
            "lost-history",
            "does not contain the recorded pre-turn history",
        ),
    ] {
        std::fs::copy(&saved, &database).unwrap();
        let _ = std::fs::remove_file(root.join("run-calls"));
        std::fs::write(root.join(mode), "").unwrap();
        let report = resume_attempt(&root, Some(&cold));
        assert_post_turn_decline(&root, &cold, &report);
        assert!(report.stderr.contains(words), "{mode}: {report:?}");
        std::fs::remove_file(root.join(mode)).unwrap();
        let _ = std::fs::remove_file(root.join("result.json"));
    }
    std::fs::copy(&saved, &database).unwrap();

    std::fs::write(root.join("append"), "").unwrap();
    let report = resume_attempt(&root, Some(&cold));
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    let warm = launch(&report);
    assert_eq!(warm["launch"], "resumed");
    assert_eq!(warm["root_session"], cold["root_session"]);
    assert_eq!(warm["transcript"], cold["transcript"]);
    assert_resume_argv(&root, id);
}

fn assert_resume_argv(root: &Path, id: &str) {
    let argv = std::fs::read_to_string(root.join("argv")).unwrap();
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        [
            "run",
            "--standalone",
            "--print-logs",
            "--format",
            "json",
            "--title",
            "Brokkr",
            "-m",
            "deepseek/deepseek-flash#low",
            "-s",
            id
        ]
    );
}

fn assert_cold_decline(root: &Path, offer: &Value, report: &AttemptReport, reason: &str) {
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    let launched = launch(report);
    assert_eq!(launched["launch"], "cold");
    assert_eq!(launched["resume_refusal"], reason);
    assert_ne!(launched["transcript"]["home"], offer["transcript"]["home"]);
    if let Some(id) = launched["transcript"]["locator"].as_str() {
        assert_ne!(id, offer["transcript"]["locator"]);
        assert_resume_argv(root, id);
    }
}

#[test]
fn opencode_declines_unqualified_offers_and_runs_cold() {
    let name = "opencode_driver::opencode_declines_unqualified_offers_and_runs_cold";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let drift = root.join("drift");
    std::fs::write(&drift, "").unwrap();
    let report = resume_attempt_at(&root, &root, Some(&cold), |input| {
        input[brokkr_protocol::native_controls::SERVING_INPUTS]["isolation"]["measured_versions"] =
            json!(["2.6.4"]);
    });
    assert_cold_decline(&root, &cold, &report, "unverified-harness");
    assert_eq!(launch(&report).get("root_session"), None);
    assert_eq!(
        std::fs::read_to_string(root.join("version-calls")).unwrap(),
        "version\nversion\n"
    );
    std::fs::remove_file(drift).unwrap();

    for (field, value, reason) in [
        (
            "/resume_context/originating_harness_version",
            json!("2.5.0"),
            "unverified-harness",
        ),
        (
            "/resume_context/assessment/work-site/identity/applies_to",
            json!("2.5.0"),
            "unverified-harness",
        ),
        (
            "/resume_context/assessment",
            json!({}),
            "unsupported-resume",
        ),
        ("/boundary", json!("namespace"), "restrictions-unavailable"),
        (
            "/resume_context/owned_target/persistence_locator",
            json!("ses_other"),
            "instance-changed",
        ),
    ] {
        let report = resume_attempt_at(&root, &root, Some(&cold), |input| {
            *input.pointer_mut(field).unwrap() = value;
        });
        assert_cold_decline(&root, &cold, &report, reason);
    }

    let report = resume_attempt_at(&root, &root, Some(&cold), |input| {
        input
            .as_object_mut()
            .unwrap()
            .remove(brokkr_protocol::adapter_data::KEPT_SESSION_HOME);
    });
    assert_cold_decline(&root, &cold, &report, "instance-changed");
    assert_eq!(launch(&report).get("root_session"), None);

    let database = store_home(&cold).join("sessions.db");
    let missing = root.join("missing-export");
    std::fs::write(&missing, database.as_os_str().as_encoded_bytes()).unwrap();
    let report = resume_attempt(&root, Some(&cold));
    assert_cold_decline(&root, &cold, &report, "instance-changed");
    assert!(
        report
            .stderr
            .contains("opencode export did not find the offered session"),
        "{report:?}"
    );
    std::fs::remove_file(missing).unwrap();

    let mut changed: Value = serde_json::from_slice(&std::fs::read(&database).unwrap()).unwrap();
    changed["info"]["location"]["directory"] = json!(root.join("moved"));
    std::fs::write(&database, serde_json::to_vec(&changed).unwrap()).unwrap();
    let report = resume_attempt(&root, Some(&cold));
    assert_cold_decline(&root, &cold, &report, "instance-changed");
    assert!(
        report
            .stderr
            .contains("opencode export names a different session directory"),
        "{report:?}"
    );

    std::fs::remove_file(database).unwrap();
    let report = resume_attempt(&root, Some(&cold));
    assert_cold_decline(&root, &cold, &report, "instance-changed");
    assert!(
        report
            .stderr
            .contains("could not open the kept session store"),
        "{report:?}"
    );
}

#[test]
fn opencode_declines_missing_or_foreign_session_history() {
    let name = "opencode_driver::opencode_declines_missing_or_foreign_session_history";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let database = store_home(&cold).join("sessions.db");
    let saved = std::fs::read_to_string(&database).unwrap();
    std::fs::write(root.join("append"), "").unwrap();
    for missing in [true, false] {
        let mut changed: Value = serde_json::from_str(&saved).unwrap();
        if missing {
            changed["messages"] = json!([]);
        } else {
            changed["messages"][0]["text"] = json!("A foreign conversation.");
        }
        std::fs::write(&database, changed.to_string()).unwrap();
        let report = resume_attempt(&root, Some(&cold));
        assert_cold_decline(&root, &cold, &report, "instance-changed");
        assert!(report
            .stderr
            .contains("does not contain the recorded pre-turn history"));
        let argv = std::fs::read_to_string(root.join("argv")).unwrap();
        assert_ne!(argv.lines().last().unwrap(), cold["root_session"]["id"]);
    }
}

#[test]
fn opencode_declines_a_rejoin_from_another_workdir() {
    let name = "opencode_driver::opencode_declines_a_rejoin_from_another_workdir";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    history(&elsewhere);

    let report = resume_attempt_at(&root, &elsewhere, Some(&cold), |_| {});
    assert_cold_decline(&elsewhere, &cold, &report, "instance-changed");
    let words = format!(
        "kept directory '{}' differs from attempt working directory '{}'",
        root.display(),
        elsewhere.display()
    );
    assert!(report.stderr.contains(&words), "{report:?}");
}

#[test]
fn opencode_masks_the_declined_workdir_diagnostic() {
    let name = "opencode_driver::opencode_masks_the_declined_workdir_diagnostic";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let secret = "private-directory-1654";
    let elsewhere = root.join(secret);
    std::fs::create_dir(&elsewhere).unwrap();
    history(&elsewhere);
    let secrets_file = root.join("test-secrets.env");
    brokkr_hands::secret::store_set(&secrets_file, "DECLINE_PATH", secret).unwrap();

    let report = resume_attempt_at(&root, &elsewhere, Some(&cold), |input| {
        input["secrets"] = json!(["DECLINE_PATH"]);
        input["secrets_file"] = json!(secrets_file);
    });
    assert_cold_decline(&elsewhere, &cold, &report, "instance-changed");
    assert_eq!(
        report.stderr.lines().find(|line| line.starts_with("opencode rejoin declined: ")),
        Some(format!(
            "opencode rejoin declined: instance-changed: kept directory '{}' differs from attempt working directory '{}'",
            root.display(),
            root.join("[secret:DECLINE_PATH]").display(),
        ).as_str()),
    );
    assert!(!report.stderr.contains(secret));
}

#[test]
fn opencode_rejoin_classifies_provider_refusal_and_nonzero_exit() {
    let name = "opencode_driver::opencode_rejoin_classifies_provider_refusal_and_nonzero_exit";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let rate_limit = root.join("rate-limit");
    std::fs::write(&rate_limit, "").unwrap();

    let report = resume_attempt(&root, Some(&cold));
    assert!(
        matches!(report.outcome, AttemptOutcome::Failed { .. }),
        "{report:?}"
    );
    assert!(!report.accepted);
    assert_eq!(report.checkpoints, Vec::<Value>::new());
    let refusal = report.refusal.unwrap();
    assert_eq!(refusal.class(), brokkr_protocol::RefusalClass::RateLimit);
    assert_eq!(refusal.status(), Some(429));
    assert_eq!(
        refusal.words(),
        "opencode reported provider.auth (HTTP 429)"
    );
    std::fs::remove_file(rate_limit).unwrap();

    std::fs::write(root.join("exit-seven"), "").unwrap();
    let report = resume_attempt(&root, Some(&cold));
    assert!(
        matches!(&report.outcome, AttemptOutcome::Failed { error } if error.contains("7")),
        "{report:?}"
    );
    assert_eq!(report.refusal, None);
    assert!(report
        .checkpoints
        .iter()
        .all(|row| row.get("launch").is_none()));
}

#[test]
fn opencode_driver_transcript_discovery_keeps_reads_under_home() {
    use brokkr_view::transcript::{LegacyProvenance, TranscriptKind, Unavailable};
    use brokkr_view::{Subject, Transcript};

    let (_temp, root) = crate::qoder_driver::root();
    let home = root.join("kept");
    std::fs::create_dir(&home).unwrap();
    let name = brokkr_core::seat::OPENCODE_TRANSCRIPT_FILE;
    let path = home.join(name);
    let outside = root.join(name);
    let subject = Subject {
        tab: 0,
        realm: None,
        run: "recorded-opencode".into(),
        key: "work".into(),
        reference: Some(Transcript {
            kind: "opencode-session".into(),
            locator: RESUME_SESSION.into(),
            home: home.to_str().unwrap().into(),
        }),
        provenance: LegacyProvenance::Other,
        legacy_id: None,
        working: false,
    };
    let history = recording("session-export-resumed.json");
    std::fs::write(&outside, &history).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    let refused = brokkr_cli::read_local(&subject, None);
    assert_eq!(refused.unavailable, Some(Unavailable::UnsafePath));
    assert_eq!(refused.turns.len(), 0);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, &history).unwrap();

    let read = brokkr_cli::read_local(&subject, None);
    assert_eq!(read.unavailable, None);
    assert_eq!(read.kind, Some(TranscriptKind::OpencodeSession));
    assert_eq!(read.path.as_deref(), path.to_str());
    assert_eq!(read.turns[3].blocks[1].text, "PELICAN");
    assert_eq!(std::fs::read_to_string(path).unwrap(), history);
}

#[cfg(target_os = "linux")]
fn assert_pid_gone(pid_file: &Path, label: &str) {
    use rustix::process::{test_kill_process, Pid};
    let pid = std::fs::read_to_string(pid_file).unwrap();
    let child = Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
    assert_eq!(
        test_kill_process(child),
        Err(rustix::io::Errno::SRCH),
        "{label} pid {child:?}"
    );
}

fn assert_post_turn_decline(root: &Path, offer: &Value, report: &AttemptReport) {
    let id = offer["root_session"]["id"].as_str().unwrap();
    assert!(
        matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
        "post-turn history decline must refuse after work: {report:?}"
    );
    assert_eq!(
        report.refusal, None,
        "post-turn decline must never classify as a pre-session refusal"
    );
    let [.., retracted, launched] = report.checkpoints.as_slice() else {
        panic!(
            "expected retraction and decline checkpoints: {:?}",
            report.checkpoints
        );
    };
    assert_eq!(launched["step"], "harness-started");
    assert_eq!(launched["launch"], "cold");
    assert_eq!(launched["resume_refusal"], "instance-changed");
    assert_eq!(retracted["step"], "root-retracted");
    let mut expected_root = offer["root_session"].clone();
    expected_root["persistent"] = json!(false);
    assert_eq!(retracted["root_session"], expected_root);
    assert_eq!(
        std::fs::read_to_string(root.join("run-calls")).unwrap(),
        format!("{id}\n"),
        "post-turn decline must not spawn a second opencode turn in the same attempt"
    );
    assert!(
        !root.join("cold-ran").exists(),
        "no cold rerun may run inside the declined warm attempt"
    );
}

fn staged_warm_offer(name: &str) -> Option<(tempfile::TempDir, std::path::PathBuf, Value)> {
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return None;
    }
    let (temp, root) = resume_root();
    let cold = replay(&root);
    let home = store_home(&cold);
    std::fs::copy(home.join("session-export.json"), home.join("sessions.db")).unwrap();
    let _ = std::fs::remove_file(root.join("run-calls"));
    let _ = std::fs::remove_file(root.join("result.json"));
    Some((temp, root, cold))
}

fn run_post_turn_decline(
    name: &str,
    flags: &[&str],
    check: impl FnOnce(&Path, &Value, &AttemptReport),
) {
    let Some((_temp, root, cold)) = staged_warm_offer(name) else {
        return;
    };
    for flag in flags {
        std::fs::write(root.join(flag), "").unwrap();
    }
    let report = resume_attempt(&root, Some(&cold));
    assert_post_turn_decline(&root, &cold, &report);
    check(&root, &cold, &report);
}

#[test]
fn post_turn_history_decline_refuses_without_cold_rerun_and_next_offer_is_cold() {
    run_post_turn_decline(
        "opencode_driver::post_turn_history_decline_refuses_without_cold_rerun_and_next_offer_is_cold",
        &["lost-history"],
        |root, cold, _| {
            // Even when the warm turn wrote result.json, it is never accepted;
            // the next attempt starts cold and answers with a replacement root.
            assert!(root.join("result.json").is_file());
            std::fs::remove_file(root.join("result.json")).unwrap();
            std::fs::remove_file(root.join("lost-history")).unwrap();
            std::fs::remove_file(root.join("run-calls")).unwrap();
            let next = resume_attempt(root, Some(cold));
            assert_cold_decline(root, cold, &next, "instance-changed");
            let next_id = launch(&next)["root_session"]["id"].as_str().unwrap();
            assert_eq!(
                std::fs::read_to_string(root.join("run-calls")).unwrap(),
                format!("{next_id}\n")
            );
        },
    );
}

#[cfg(target_os = "linux")]
#[test]
fn post_turn_history_decline_reaps_warm_and_export_detached_descendants() {
    run_post_turn_decline(
        "opencode_driver::post_turn_history_decline_reaps_warm_and_export_detached_descendants",
        &["lost-history", "warm-detached", "detached-export"],
        |root, _, report| {
            assert!(
                report
                    .stderr
                    .contains("opencode export could not be read for the turn"),
                "the held stderr must decline as unreadable: {}",
                report.stderr
            );
            assert_pid_gone(&root.join("warm-child.pid"), "detached warm child");
            assert_pid_gone(&root.join("export-child.pid"), "detached export child");
        },
    );
}

#[test]
fn pre_turn_decline_with_directory_at_result_path_journals_decline_and_refuses_directory() {
    if !brokkr_protocol::process::in_its_own_engine(
        "opencode_driver::pre_turn_decline_with_directory_at_result_path_journals_decline_and_refuses_directory",
    ) {
        return;
    }
    let (_temp, root) = resume_root();
    let cold = replay(&root);
    let result_dir = root.join("result.json");
    let _ = std::fs::remove_file(root.join("run-calls"));
    let _ = std::fs::remove_file(&result_dir);
    std::fs::create_dir(&result_dir).unwrap();
    let db = store_home(&cold).join("sessions.db");
    let mut export: Value = serde_json::from_slice(&std::fs::read(&db).unwrap()).unwrap();
    export["messages"] = json!([]);
    std::fs::write(&db, serde_json::to_vec(&export).unwrap()).unwrap();

    let report = resume_attempt(&root, Some(&cold));
    let AttemptOutcome::Failed { error } = &report.outcome else {
        panic!("pre-spawn directory at result path must refuse pre-session: {report:?}");
    };
    assert!(
        error.contains("opencode result path holds a directory, not a regular file"),
        "refusal must name the directory: {error}"
    );
    let launched = launch(&report);
    assert_eq!(launched["launch"], "cold");
    assert_eq!(launched["resume_refusal"], "instance-changed");
    assert!(root.join("result.json").is_dir());
    assert!(
        !root.join("run-calls").exists(),
        "no opencode run child may spawn when result path holds a directory"
    );
}

#[test]
fn opencode_config_warning_in_version_probe_or_pre_turn_export_refuses_pre_session() {
    let Some((_temp, root, cold)) = staged_warm_offer(
        "opencode_driver::opencode_config_warning_in_version_probe_or_pre_turn_export_refuses_pre_session",
    ) else {
        return;
    };
    for flag in ["export-config-warn", "version-config-warn"] {
        let _ = std::fs::remove_file(root.join("run-calls"));
        let _ = std::fs::remove_file(root.join("result.json"));
        std::fs::write(root.join(flag), "").unwrap();
        let report = resume_attempt(&root, Some(&cold));
        let AttemptOutcome::Failed { error } = &report.outcome else {
            panic!("{flag}: config warning before turn must refuse pre-session: {report:?}");
        };
        assert!(
            error.contains("opencode warned about configuration"),
            "{flag}: {error}"
        );
        assert!(
            !root.join("run-calls").exists(),
            "{flag}: config warning before turn must not spawn opencode run"
        );
        assert!(
            report
                .checkpoints
                .iter()
                .all(|row| row.get("launch").is_none()),
            "{flag}: config warning must never decline: {:?}",
            report.checkpoints
        );
        std::fs::remove_file(root.join(flag)).unwrap();
    }
}

#[test]
fn post_turn_directory_mismatch_declines_retracts_and_names_directory() {
    run_post_turn_decline(
        "opencode_driver::post_turn_directory_mismatch_declines_retracts_and_names_directory",
        &["moved-dir"],
        |_, _, report| {
            assert!(
                report
                    .stderr
                    .contains("opencode export names a different session directory"),
                "refusal must name the directory mismatch: {}",
                report.stderr
            );
        },
    );
}

#[test]
fn unclassified_pre_turn_export_failure_refuses_pre_session() {
    let Some((_temp, root, cold)) = staged_warm_offer(
        "opencode_driver::unclassified_pre_turn_export_failure_refuses_pre_session",
    ) else {
        return;
    };
    let database = store_home(&cold).join("sessions.db");
    let unavailable = root.join("unavailable-export");
    std::fs::write(&unavailable, database.as_os_str().as_encoded_bytes()).unwrap();
    let report = resume_attempt(&root, Some(&cold));
    let AttemptOutcome::Failed { error } = &report.outcome else {
        panic!("unclassified pre-turn export failure must refuse pre-session: {report:?}");
    };
    assert!(
        error.contains("opencode export could not be read for the turn"),
        "{error}"
    );
    assert!(!root.join("run-calls").exists());
    assert!(report
        .checkpoints
        .iter()
        .all(|row| row.get("launch").is_none()));
}

#[test]
fn post_turn_failed_export_declines_and_retracts() {
    for (flag, expected) in [
        (
            "post-missing-export",
            "opencode export did not find the offered session",
        ),
        (
            "post-bad-json",
            "opencode export could not be read for the turn",
        ),
    ] {
        run_post_turn_decline(
            "opencode_driver::post_turn_failed_export_declines_and_retracts",
            &[flag],
            |_, _, report| {
                assert!(
                    report.stderr.contains(expected),
                    "{flag}: refusal must name '{expected}': {}",
                    report.stderr
                );
            },
        );
    }
}

#[test]
fn post_turn_decline_with_directory_at_result_path_journals_and_names_both_causes() {
    run_post_turn_decline(
        "opencode_driver::post_turn_decline_with_directory_at_result_path_journals_and_names_both_causes",
        &["lost-history", "warm-result-dir"],
        |root, _, report| {
            assert!(root.join("result.json").is_dir());
            assert!(
                report
                    .stderr
                    .contains("opencode result path holds a directory, not a regular file"),
                "refusal must name the directory: {}",
                report.stderr
            );
            assert!(
                report
                    .stderr
                    .contains("opencode export does not contain the recorded pre-turn history"),
                "refusal must also name the post-turn decline cause: {}",
                report.stderr
            );
        },
    );
}

#[test]
fn post_turn_held_stdout_declines_and_retracts_before_attempt_watchdog() {
    let Some((_temp, root, cold)) = staged_warm_offer(
        "opencode_driver::post_turn_held_stdout_declines_and_retracts_before_attempt_watchdog",
    ) else {
        return;
    };
    std::fs::write(root.join("post-held-stdout"), "").unwrap();
    let report =
        resume_attempt_at_deadline(&root, &root, Some(&cold), Duration::from_secs(3), |_| {});
    assert_post_turn_decline(&root, &cold, &report);
    assert!(
        report
            .stderr
            .contains("opencode export timed out before finishing"),
        "driver must time out export locally before the watchdog fires: {}",
        report.stderr
    );
}

#[test]
fn post_turn_held_stdout_declines_and_retracts_even_when_driver_starts_late() {
    use std::os::unix::fs::PermissionsExt;

    let Some((_temp, root, cold)) = staged_warm_offer(
        "opencode_driver::post_turn_held_stdout_declines_and_retracts_even_when_driver_starts_late",
    ) else {
        return;
    };
    std::fs::write(root.join("post-held-stdout"), "").unwrap();

    // Delay the driver's serve start by 900 ms after the watchdog arms so a
    // driver counting its own 3 s budget from serve start would overshoot the
    // 3 s watchdog and lose the retraction and instance-changed checkpoint.
    let brokkr = crate::built_argv!(["driver"])[0].clone();
    let delayed = root.join("delayed-brokkr");
    std::fs::write(
        &delayed,
        format!("#!/bin/sh\nsleep 0.9\nexec '{}' \"$@\"\n", brokkr),
    )
    .unwrap();
    std::fs::set_permissions(&delayed, std::fs::Permissions::from_mode(0o755)).unwrap();

    let argv = [
        delayed.to_string_lossy().into_owned(),
        "driver".into(),
        "opencode".into(),
        "--".into(),
        "-m".into(),
        "deepseek/deepseek-flash".into(),
        "--variant".into(),
        "low".into(),
    ];
    let report = resume_attempt_with_argv(
        &root,
        &root,
        Some(&cold),
        Duration::from_secs(3),
        &argv,
        |_| {},
    );
    assert_post_turn_decline(&root, &cold, &report);
    assert!(
        report
            .stderr
            .contains("opencode export timed out before finishing"),
        "late-starting driver must still time out export before the shared watchdog instant: {}",
        report.stderr
    );
}

const ULTRA_REFRESH_SECRET: &str = "cli-test-refresh-secret-token-1234";
const ULTRA_ACCESS_SECRET: &str = "cli-test-access-secret-token-5678";

fn ultra_credential_json(access: &str, expires: u64) -> String {
    json!({
        "type": "oauth",
        "methodID": "google",
        "refresh": ULTRA_REFRESH_SECRET,
        "access": access,
        "expires": expires,
        "metadata": {
            "dpopKey": {
                "kty": "EC",
                "crv": "P-256",
                "x": "cli-dpop-x-value-1111",
                "y": "cli-dpop-y-value-2222",
                "d": "cli-dpop-d-private-3333"
            },
            "dpopNonce": "cli-dpop-nonce-4444"
        }
    })
    .to_string()
}

fn ultra_operator_db(root: &Path) -> (PathBuf, PathBuf) {
    let xdg_data = root.join("operator-xdg");
    let op_db = xdg_data.join("opencode/opencode.db");
    std::fs::create_dir_all(op_db.parent().unwrap()).unwrap();
    let cred_json = ultra_credential_json(ULTRA_ACCESS_SECRET, 1_797_098_967_420_u64);
    let conn = rusqlite::Connection::open(&op_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE credential (id TEXT PRIMARY KEY, integration_id TEXT NOT NULL, value TEXT NOT NULL, active INTEGER NOT NULL);\
         CREATE TABLE session_v2 (id TEXT PRIMARY KEY);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO credential VALUES ('g1', 'google-ai-plan', ?1, 1)",
        [&cred_json],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO credential VALUES ('o1', 'other-plan', '{\"refresh\":\"other-secret-value\"}', 1)",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO session_v2 VALUES ('ses_operator_only')", [])
        .unwrap();
    (xdg_data, op_db)
}

const ULTRA_REFRESHED_ACCESS_SECRET: &str = "cli-refreshed-access-secret-aaaa";

fn assert_no_ultra_secrets(text: &str, label: &str) {
    for leaked in [
        ULTRA_REFRESH_SECRET,
        ULTRA_ACCESS_SECRET,
        ULTRA_REFRESHED_ACCESS_SECRET,
    ] {
        assert!(!text.contains(leaked), "{label} leaked {leaked}: {text}");
    }
}

fn ultra_fake_opencode(
    root: &Path,
    config_record: &Path,
    db_path_record: &Path,
    captured_db: &Path,
    ready: &Path,
    go: &Path,
) {
    write_mode(
        &root.join("fake-opencode"),
        format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
    printf 'opencode v2.6.4\n'
    exit 0
fi
if [ "$1" = session ]; then
    session="$5"
    printf '{{"info":{{"id":"%s","model":{{"id":"gemini-helium","providerID":"google-ai-plan","variant":"xhigh"}},"location":{{"directory":"%s"}}}},"messages":[{{"id":"m1","type":"user","text":"hi"}},{{"id":"m2","type":"assistant","model":{{"id":"gemini-helium","providerID":"google-ai-plan","variant":"xhigh"}},"finish":"stop"}},{{"id":"m3","type":"idle","outcome":"succeeded"}}]}}\n' "$session" "$(pwd)"
    exit 0
fi
printf '%s' "$OPENCODE_CONFIG_CONTENT" > "{config_record}"
printf '%s' "$OPENCODE_DB" > "{db_record}"
cat "$OPENCODE_DB" > "{captured_db}"
touch "{ready}"
while [ ! -f "{go}" ]; do sleep 0.02; done
session="${{11}}"
cat >/dev/null
printf '{{"result":"complete","notes":"{refresh} {access} {refreshed}"}}\n' > result.json
printf '{{"type":"step_start","sessionID":"%s"}}\n' "$session"
printf '{{"type":"text","sessionID":"%s","part":{{"text":"READY {refresh} {access} {refreshed}"}}}}\n' "$session"
printf '{{"type":"tool_use","sessionID":"%s","part":{{"tool":"{refreshed}","state":{{"status":"error"}}}}}}\n' "$session"
printf '{{"type":"step_finish","sessionID":"%s","part":{{"reason":"stop","messageID":"m2","cost":0,"tokens":{{"input":400,"output":12,"reasoning":4,"cache":{{"read":0,"write":0}}}}}}}}\n' "$session"
"#,
            config_record = config_record.display(),
            db_record = db_path_record.display(),
            captured_db = captured_db.display(),
            ready = ready.display(),
            go = go.display(),
            refresh = ULTRA_REFRESH_SECRET,
            access = ULTRA_ACCESS_SECRET,
            refreshed = ULTRA_REFRESHED_ACCESS_SECRET,
        )
        .as_bytes(),
        0o755,
    );
}

fn ultra_driver_fixture(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let workdir = root.join("work");
    std::fs::create_dir(&workdir).unwrap();
    std::fs::write(workdir.join("charter.md"), "Reply with READY.").unwrap();
    let (xdg_data, op_db) = ultra_operator_db(root);
    (workdir, xdg_data, op_db)
}

#[test]
fn unboxed_opencode_google_ai_plan_helium_refuses_before_spawning() {
    let (_temp, root) = crate::qoder_driver::root();
    let (workdir, xdg_data, _op_db) = ultra_driver_fixture(&root);

    let unboxed_driver = DriverProcess::spawn(
        &crate::built_argv!([
            "driver",
            "opencode",
            "--",
            "-m",
            "google-ai-plan/gemini-helium",
            "--variant",
            "xhigh"
        ]),
        &workdir,
        Some(Duration::from_secs(10)),
        &SpawnEnv::InheritWith(BTreeMap::from([(
            "XDG_DATA_HOME".into(),
            xdg_data.to_string_lossy().into_owned(),
        )])),
    )
    .unwrap();
    let unboxed_report = unboxed_driver.run_attempt(
        "test",
        "effect",
        "attempt-unboxed",
        "work",
        start(&workdir),
        |_| {},
    );
    assert!(
        matches!(
            &unboxed_report.outcome,
            AttemptOutcome::Failed { error, .. }
                if error.contains(brokkr_protocol::adapter_data::OPENCODE_ULTRA_BOXING)
        ),
        "{:?}",
        unboxed_report.outcome
    );
}

fn assert_staged_single_ultra_row(db: &Path) {
    let staged = rusqlite::Connection::open(db).unwrap();
    let mut stmt = staged
        .prepare("SELECT integration_id, id FROM credential")
        .unwrap();
    let mapped = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    let rows: Vec<(String, String)> = mapped.map(Result::unwrap).collect();
    assert_eq!(rows, [("google-ai-plan".to_owned(), "g1".to_owned())]);
    let sessions: i64 = staged
        .query_row("SELECT COUNT(*) FROM session_v2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sessions, 0);
}

fn update_ultra_staged_database(
    update: impl FnOnce(&rusqlite::Connection) + Send + 'static,
    ready: PathBuf,
    go: PathBuf,
    db_path_record: PathBuf,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        loop {
            if ready.exists() {
                break;
            }
            if started.elapsed() > std::time::Duration::from_secs(10) {
                panic!("child never created the staged-database ready marker");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let path = std::fs::read_to_string(db_path_record).unwrap();
        let conn = rusqlite::Connection::open(path.trim()).unwrap();
        update(&conn);
        drop(conn);
        std::fs::write(go, b"go").unwrap();
    })
}

fn run_boxed_ultra(
    root: &Path,
    update: impl FnOnce(&rusqlite::Connection) + Send + 'static,
) -> (AttemptReport, PathBuf) {
    let (workdir, xdg_data, op_db) = ultra_driver_fixture(root);
    let config_record = root.join("captured-config.json");
    let db_path_record = root.join("captured-db-path");
    let captured_db = root.join("captured-staged.db");
    let ready = root.join("staged-db-ready");
    let go = root.join("staged-db-go");
    ultra_fake_opencode(
        root,
        &config_record,
        &db_path_record,
        &captured_db,
        &ready,
        &go,
    );

    let external_scratch = tempfile::tempdir().unwrap();
    let mut input = boxed_start(&workdir);
    input["scratch_dir"] = json!(external_scratch.path());
    let boxed_driver = DriverProcess::spawn(
        &crate::built_argv!([
            "driver",
            "opencode",
            "--",
            "-m",
            "google-ai-plan/gemini-helium",
            "--variant",
            "xhigh"
        ]),
        &workdir,
        Some(Duration::from_secs(15)),
        &SpawnEnv::InheritWith(BTreeMap::from([
            (
                "BROKKR_OPENCODE_BIN".into(),
                root.join("fake-opencode").to_string_lossy().into_owned(),
            ),
            (
                "XDG_DATA_HOME".into(),
                xdg_data.to_string_lossy().into_owned(),
            ),
        ])),
    )
    .unwrap();
    let updater = update_ultra_staged_database(update, ready, go, db_path_record.clone());
    let report = boxed_driver.run_attempt("test", "effect", "attempt-boxed", "work", input, |_| {});
    updater.join().unwrap();
    let staged_db = PathBuf::from(std::fs::read_to_string(&db_path_record).unwrap());
    assert_ne!(staged_db, op_db);
    assert!(!staged_db.exists());
    (report, staged_db)
}

#[test]
fn boxed_opencode_refuses_changes_to_either_generation_word() {
    for pragma in ["user_version", "application_id"] {
        let (_temp, root) = crate::qoder_driver::root();
        let (report, staged_db) = run_boxed_ultra(&root, move |conn| {
            let word: i32 = conn
                .pragma_query_value(None, pragma, |row| row.get(0))
                .unwrap();
            assert_ne!(word, 0, "missing {pragma} stamp");
            conn.pragma_update(None, pragma, 0).unwrap();
        });
        // A spawned turn may already have acted, so a staged refusal sends no result.
        assert!(
            matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
            "changed {pragma}: {:?}",
            report.outcome
        );
        assert!(
            report.stderr.contains(&format!(
                "staged credential file '{}' is unreadable or missing its credential entry",
                staged_db.display()
            )),
            "{}",
            report.stderr
        );
    }
}

#[test]
fn boxed_opencode_google_ai_plan_helium_stages_credential_row_and_masks_secrets() {
    let (_temp, root) = crate::qoder_driver::root();
    let (report, _) = run_boxed_ultra(&root, |conn| {
        conn.execute(
            "UPDATE credential SET value = ?1 WHERE id = 'g1'",
            [ultra_credential_json(
                ULTRA_REFRESHED_ACCESS_SECRET,
                1_797_102_567_420_u64,
            )],
        )
        .unwrap();
    });
    let workdir = root.join("work");
    let config_record = root.join("captured-config.json");
    let captured_db = root.join("captured-staged.db");
    let AttemptOutcome::Succeeded { result } = report.outcome else {
        panic!(
            "expected Succeeded, got {:?}\nstderr: {}",
            report.outcome, report.stderr
        );
    };
    assert_eq!(result["result"], "complete");
    assert_eq!(result.get("total_cost_usd"), None);
    let final_row = finished_session_row(&report.checkpoints);
    assert_eq!(final_row["model"], "google-ai-plan/gemini-helium");
    assert_eq!(final_row["effort"], "xhigh");
    assert_eq!(
        result["notes"],
        "[secret:GOOGLE_AI_PLAN_CREDENTIAL] [secret:GOOGLE_AI_PLAN_CREDENTIAL] [secret:GOOGLE_AI_PLAN_CREDENTIAL]"
    );
    let serialized = serde_json::to_string(&result).unwrap();
    assert_no_ultra_secrets(&serialized, "result");
    let artifact = std::fs::read_to_string(workdir.join("result.json")).unwrap();
    assert_no_ultra_secrets(&artifact, "workspace result artifact");
    assert!(
        artifact.contains("[secret:GOOGLE_AI_PLAN_CREDENTIAL]"),
        "workspace result artifact must hold the masked notes: {artifact}"
    );
    let wire = serde_json::to_string(&report.checkpoints).unwrap();
    assert!(
        !wire.contains(ULTRA_REFRESHED_ACCESS_SECRET),
        "checkpoint leaked refreshed access: {wire}"
    );
    assert!(
        !report.stderr.contains(ULTRA_REFRESHED_ACCESS_SECRET),
        "stderr leaked refreshed access: {}",
        report.stderr
    );
    let tool_row = report
        .checkpoints
        .iter()
        .find(|row| row["step"] == "seat-turn")
        .unwrap_or_else(|| panic!("expected seat-turn checkpoint: {wire}"));
    assert_eq!(tool_row["tool"], "[secret:GOOGLE_AI_PLAN_CREDENTIAL]");
    assert_eq!(tool_row["turn"], 1);
    assert!(tool_row.get("status").is_none());

    assert_staged_single_ultra_row(&captured_db);

    let cfg: Value =
        serde_json::from_str(&std::fs::read_to_string(&config_record).unwrap()).unwrap();
    assert_eq!(cfg["enabled_providers"], json!(["google-ai-plan"]));
    assert_eq!(
        cfg["provider"]["google-ai-plan"]["models"]["gemini-helium"]["limit"],
        json!({ "context": 1_000_000, "output": 65_536 })
    );
}
