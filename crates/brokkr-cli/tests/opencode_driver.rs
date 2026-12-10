//! The real stdio driver over a fake opencode and the controller's recordings.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde_json::{json, Value};

use crate::qoder_driver::write_mode;

const PIN: &str = "alibaba-token-plan/qwen4-max";
const STREAM: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/pin-qwen4max-high.ndjson");
const EXPORT: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/pin-export-qwen4max.ndjson");

fn fake(root: &Path) {
    std::fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    std::fs::write(root.join("stream.ndjson"), STREAM).unwrap();
    std::fs::write(root.join("export.json"), EXPORT).unwrap();
    write_mode(
        &root.join("fake-opencode"),
        br#"#!/bin/sh
set -eu
if [ "$1" = export ]; then
    [ "$2" = ses_d9fd5b642ffexUjTKfosNJTGQB ]
    [ "$HOME" = "$(cat engine-home)" ]
    touch did-export
    if [ -f refused-export ]; then exit 7; fi
    cat export.json
    exit 0
fi
[ "$1" = run ]
[ -z "${OPENCODE_CONFIG+x}${OPENCODE_PERMISSION+x}" ]
[ "$OPENCODE_DB" != foreign.db ]
[ -d "$(dirname "$OPENCODE_DB")" ]
printf '%s' "$HOME" > engine-home
cat > prompt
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
    driver.run_attempt(
        "test",
        "effect",
        "attempt",
        "work",
        json!({
            "feature": "test turn", "phase": "work", "workdir": root,
            "result_path": root.join("result.json"), "allowed_results": ["complete"],
            "scratch_dir": root.join("scratch"), "role_path": root.join("charter.md"),
        }),
        checkpoint,
    )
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

const RESUME_SESSION: &str = "ses_d9fec988dffegkFyftU7NRmQvj";
const COLD: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/resume-cold.ndjson");
const WARM: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/resume-warm.ndjson");
const HISTORY: &str =
    include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/session-export-resumed.ndjson");

fn history(root: &Path) {
    std::fs::write(root.join("charter.md"), "Use the code word.").unwrap();
    std::fs::write(root.join("cold.ndjson"), COLD).unwrap();
    std::fs::write(root.join("warm.ndjson"), WARM).unwrap();
    std::fs::write(
        root.join("unknown.stderr"),
        include_str!("../../../docs/evidence/adapters/opencode-cli-1-19/resume-unknown-id.stderr"),
    )
    .unwrap();
    let mut history: Value = serde_json::from_str(HISTORY).unwrap();
    // The recorded run used default effort. The fake's export states the
    // explicit high pin required by production while replaying the raw stream.
    history["info"]["directory"] = json!(root);
    history["info"]["model"]["variant"] = json!("high");
    let messages = history["messages"].as_array_mut().unwrap();
    messages.truncate(4);
    messages[1]["info"]["variant"] = json!("high");
    messages[3]["info"]["variant"] = json!("high");
    let mut cold = history.clone();
    cold["messages"].as_array_mut().unwrap().truncate(2);
    std::fs::write(root.join("cold.json"), cold.to_string()).unwrap();
    std::fs::write(root.join("warm.json"), history.to_string()).unwrap();
    history["messages"][3]["info"]["variant"] = json!("low");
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
    if [ -f drift ]; then printf '1.19.7\n'; else printf '1.19.6\n'; fi
    ;;
export)
    [ "$2" = ses_d9fec988dffegkFyftU7NRmQvj ]
    cat "$OPENCODE_DB"
    ;;
run)
    printf '%s\n' "$@" > argv
    cat >/dev/null
    if [ "$#" = 10 ]; then
        printf '%s' "$HOME" > cold-home
        printf '%s' "$OPENCODE_DB" > kept-db
        cp cold.json "$OPENCODE_DB"
        cat cold.ndjson
    else
        [ "$HOME" != "$(cat cold-home)" ]
        [ "$OPENCODE_DB" = "$(cat kept-db)" ]
        if [ -f unknown ]; then cat unknown.stderr >&2; exit 1; fi
        if [ -f wrong-pin ]; then cp wrong-pin.json "$OPENCODE_DB"; fi
        if [ -f append ]; then cp warm.json "$OPENCODE_DB"; fi
        cat warm.ndjson
    fi
    printf '{"result":"complete"}' > result.json
    ;;
esac
"#,
        0o755,
    );
}

fn resume_attempt(
    root: &Path,
    offer: Option<&Value>,
    mut checkpoint: impl FnMut(&Value),
) -> AttemptReport {
    use brokkr_protocol::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};

    let binary = root.join("fake-opencode").to_string_lossy().into_owned();
    let process = DriverProcess::spawn(
        &crate::built_argv!([
            "driver",
            "opencode",
            "--",
            "-m",
            "deepseek/deepseek-flash",
            "--variant",
            "high"
        ]),
        root,
        Some(Duration::from_secs(8)),
        &SpawnEnv::InheritWith(BTreeMap::from([("BROKKR_OPENCODE_BIN".into(), binary)])),
    )
    .unwrap();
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
                "status": "supported", "identity": {"applies_to": "1.19.6"},
                "classes": ["work"], "boundaries": ["not applicable"], "hands": "none",
                "evidence": {"accounting": "resume-warm"}
            }
        }
    });
    let offered = offer.map(|launch| {
        let id = launch["root_session"]["id"].as_str().unwrap();
        context["originating_harness_version"] = launch["root_session"]["harness_version"].clone();
        context["owned_target"] = json!({
            "provider_id": id,
            "persistence_locator": launch["transcript"]["locator"],
            "persistence_home": launch["transcript"]["home"],
        });
        id.to_string()
    });
    process.run_attempt_resuming(
        "test",
        "effect",
        "attempt",
        "work",
        json!({
            "feature": "session replay", "phase": "work",
            "workdir": if offered.is_some() { root.join("elsewhere") } else { root.to_path_buf() },
            "result_path": root.join("result.json"), "allowed_results": ["complete"],
            "scratch_dir": root.join("scratch"), "role_path": root.join("charter.md"),
            "boundary": "not applicable", "hands": "none", "resume_context": context,
            (SERVING_INPUTS): sealed.value(),
        }),
        offered,
        &mut checkpoint,
    )
}

#[test]
fn fake_opencode_keeps_cold_root_and_confirms_only_an_appended_rejoin() {
    let name =
        "opencode_driver::fake_opencode_keeps_cold_root_and_confirms_only_an_appended_rejoin";
    if !brokkr_protocol::process::in_its_own_engine(name) {
        return;
    }
    let (_temp, root) = crate::qoder_driver::root();
    let root = root.canonicalize().unwrap();
    history(&root);
    fake_resume(&root);
    let mut cold = Value::Null;
    let report = resume_attempt(&root, None, |row| {
        if row.get("root_session").is_some() {
            cold = row.clone();
        }
    });
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    assert_eq!(cold["launch"], "cold");
    assert_eq!(
        cold["root_session"],
        json!({
            "id": RESUME_SESSION, "kind": "opencode-session", "harness_version": "1.19.6", "persistent": true,
        })
    );
    assert_eq!(cold["transcript"]["locator"], RESUME_SESSION);
    let home = Path::new(cold["transcript"]["home"].as_str().unwrap());
    assert_eq!(home.parent(), Some(root.join("scratch").as_path()));
    assert_eq!(
        std::fs::read_to_string(home.join("session-export.json")).unwrap(),
        std::fs::read_to_string(root.join("cold.json")).unwrap()
    );

    for (mode, words) in [
        ("unknown", "Session not found"),
        ("wrong-pin", "names 'deepseek/deepseek-flash (low)'"),
        ("no-append", "does not show the current turn appended"),
        ("drift", "unverified-harness"),
    ] {
        std::fs::write(root.join(mode), "").unwrap();
        std::fs::copy(root.join("cold.json"), home.join("sessions.db")).unwrap();
        let report = resume_attempt(&root, Some(&cold), |row| {
            assert_ne!(row["launch"], "resumed");
            assert!(row.get("root_session").is_none());
        });
        match &report.outcome {
            AttemptOutcome::Failed { error } if mode == "drift" => {
                assert!(error.contains(words), "{report:?}")
            }
            AttemptOutcome::Indeterminate { .. } if mode != "drift" => {
                assert!(report.stderr.contains(words), "{report:?}")
            }
            outcome => panic!("{mode}: unexpected {outcome:?}, stderr {}", report.stderr),
        }
        std::fs::remove_file(root.join(mode)).unwrap();
    }

    std::fs::write(root.join("append"), "").unwrap();
    let mut warm = Value::Null;
    let report = resume_attempt(&root, Some(&cold), |row| {
        if row.get("root_session").is_some() {
            warm = row.clone();
        }
    });
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    assert_eq!(warm["launch"], "resumed");
    assert_eq!(warm["root_session"], cold["root_session"]);
    assert_eq!(warm["transcript"], cold["transcript"]);
    let argv = std::fs::read_to_string(root.join("argv")).unwrap();
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        [
            "run",
            "--pure",
            "--format",
            "json",
            "--title",
            "Brokkr",
            "-m",
            "deepseek/deepseek-flash",
            "--variant",
            "high",
            "-s",
            RESUME_SESSION,
            "--dir",
            root.to_str().unwrap()
        ]
    );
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
    std::fs::write(&outside, HISTORY).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    let refused = brokkr_cli::read_local(&subject, None);
    assert_eq!(refused.unavailable, Some(Unavailable::UnsafePath));
    assert_eq!(refused.turns.len(), 0);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, HISTORY).unwrap();

    let read = brokkr_cli::read_local(&subject, None);
    assert_eq!(read.unavailable, None);
    assert_eq!(read.kind, Some(TranscriptKind::OpencodeSession));
    assert_eq!(read.path.as_deref(), path.to_str());
    assert_eq!(read.turns[3].blocks[2].text, "PELICAN");
    assert_eq!(std::fs::read_to_string(path).unwrap(), HISTORY);
}
