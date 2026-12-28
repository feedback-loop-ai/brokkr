//! Boxed engine-level direction-route checks on Linux (design DD12, DD15;
//! task 6.5). Each case drives `Engine::drive` with an actual namespace
//! seat, observes the typed refusal, its settled journal and replay, and
//! requires boundary evidence in CI where the namespace is unavailable.

#[path = "boxed_boxes_tests.rs"]
mod boxed_boxes;
#[path = "boxed_cases_tests.rs"]
mod boxed_cases;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use brokkr_core::envelope::EventType;
use brokkr_core::realms::Boundary;
use brokkr_hands::hands::corpus::{
    Fixture, Held, Hooks, Include, Intermediate, Launcher, Layout, ModuleRoute, NestedKind,
    Ordinary, Route,
};
use brokkr_hands::hands::{Bind, BindMode, HandsSpec};
use serde_json::json;

use super::{driver, single_body};
use crate::bundle::{GateAssessment, SeatBody, WorkSite};
use crate::engine::arm_refusal_tests::engine_for_fixture;
use crate::engine::Engine;

/// The seat's body harness, run on the host like a model harness: it starts
/// the engine's `brokkr hands serve` MCP server from the expanded
/// `{hands_mcp_json}` document, runs each `pre` command on the host once the
/// server answers, and makes one boxed `workspace` call per command, in
/// order. Then it speaks the driver protocol through `execv`.
const HARNESS: &str = r#"import json, os, subprocess, sys
mcp = json.loads(sys.argv[1])
trace = sys.argv[2]
driver_script = sys.argv[3]
commands = json.loads(sys.argv[4])
pre = json.loads(sys.argv[5])
entry = mcp["mcpServers"]["brokkr"]
server = subprocess.Popen(
    [entry["command"]] + entry["args"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
    text=True,
)
def send(message):
    server.stdin.write(json.dumps(message) + "\n")
    server.stdin.flush()
    return json.loads(server.stdout.readline())
with open(trace, "a") as log:
    init = send({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "boxed-harness", "version": "1"},
        },
    })
    log.write("init " + ("ok" if "result" in init else "error") + "\n")
    for command in pre:
        subprocess.run(command, shell=True, check=True)
        log.write("pre ok\n")
    for index, command in enumerate(commands):
        reply = send({
            "jsonrpc": "2.0",
            "id": index + 2,
            "method": "tools/call",
            "params": {
                "name": "workspace",
                "arguments": {"command": command, "timeoutMs": 120000},
            },
        })
        if "error" in reply:
            first = reply["error"].get("message", "error")
            line = "error"
        elif reply.get("result", {}).get("isError"):
            first = reply["result"]["content"][0]["text"]
            line = "failed"
        else:
            first = ""
            line = "ok"
        log.write("call %d %s %s\n" % (index, line, first.splitlines()[0] if first else ""))
server.stdin.close()
server.wait()
os.execv("/bin/sh", ["sh", "-c", driver_script])
"#;

fn check_boxed_ready(probe: Option<PathBuf>, required: bool, reason: &str) -> Option<PathBuf> {
    if probe.is_none() {
        brokkr_hands::hands::skip_boundary_proof(required, reason);
    }
    probe
}

fn namespace_bwrap() -> Option<PathBuf> {
    let probe = brokkr_hands::hands::require_bwrap().ok().filter(|bwrap| {
        Command::new(bwrap)
            .args(["--ro-bind", "/", "/", "--", "true"])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    });
    let found = probe.filter(|_| std::env::var_os(brokkr_hands::hands::HANDS_BOX_ENV).is_none());
    check_boxed_ready(
        found,
        brokkr_hands::hands::boundary_evidence_required(),
        "this environment cannot create a bubblewrap namespace",
    )
}

fn brokkr_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).find_map(|dir| {
        let candidate = dir.join("brokkr");
        candidate.is_file().then_some(candidate)
    })
}

fn boxed_ready() -> Option<PathBuf> {
    namespace_bwrap()?;
    check_boxed_ready(
        brokkr_binary(),
        brokkr_hands::hands::boundary_evidence_required(),
        "the brokkr binary is not built beside the runtime test executable",
    )
}

fn with_boxed_ready(run: impl FnOnce(PathBuf)) {
    with_boxed_ready_using(boxed_ready(), run);
}

fn with_boxed_ready_using(brokkr: Option<PathBuf>, run: impl FnOnce(PathBuf)) {
    if let Some(brokkr) = brokkr {
        run(brokkr);
    }
}

#[test]
fn boxed_ready_helpers_handle_absent_probe_and_missing_path() {
    assert_eq!(check_boxed_ready(None, false, "absent"), None);
    let mut ran = false;
    with_boxed_ready_using(None, |_| ran = true);
    assert!(!ran);
    let missing = Path::new("/nonexistent-slice-d-boxed");
    assert_eq!(maybe_canonical(missing), missing.to_path_buf());
}

/// A marker the boxed body writes inside the bound worktree, so its host
/// path is visible both in and out of the box.
fn ran_marker(fixture: &Fixture) -> PathBuf {
    fixture.repo.join(".boxed-seat-ran")
}

fn boxed_body(brokkr: &Path, script: &str, marker: &Path) -> SeatBody {
    // The exec driver's contract: the result goes to the path its prompt
    // file names on a line of its own.
    let body = format!(
        "set -e\n{script}\ntouch '{}'\n\
         result=$(sed -n 's/^    \\(\\/.*\\)$/\\1/p' \"$1\" | head -n 1)\n\
         printf '{{\"result\":\"complete\"}}' > \"$result\"\n",
        marker.display(),
    );
    let command = vec![
        brokkr.display().to_string(),
        "driver".into(),
        "exec".into(),
        "--".into(),
        "sh".into(),
        "-c".into(),
        body,
        "sh".into(),
        "{prompt_file}".into(),
    ];
    single_body(command)
}

fn engine_for_boxed(
    fixture: &Fixture,
    body: SeatBody,
    spec: HandsSpec,
    brokkr: &Path,
) -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = engine_for_fixture(
        fixture,
        Boundary::Namespace,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body,
    );
    engine.bundle.executable = crate::argv::Executable(Some(brokkr.to_path_buf()));
    crate::engine::tests::set_site_hands(&mut engine.bundle, "work", spec.clone());
    let home = fixture.root.join("home");
    let _ = std::fs::set_permissions(
        fixture.root.as_path(),
        std::fs::Permissions::from_mode(0o700),
    );
    let _ = std::fs::set_permissions(home.as_path(), std::fs::Permissions::from_mode(0o700));
    engine.sealed_for(&home, &spec);
    (dir, engine)
}

fn boxed_engine(fixture: &Fixture, brokkr: &Path, script: &str) -> (tempfile::TempDir, Engine) {
    let body = boxed_body(brokkr, script, &ran_marker(fixture));
    engine_for_boxed(fixture, body, HandsSpec::default(), brokkr)
}

struct Harness {
    _probe: tempfile::TempDir,
    _dir: tempfile::TempDir,
    engine: Engine,
    trace: PathBuf,
}

fn boxed_harness(
    fixture: &Fixture,
    brokkr: &Path,
    commands: &[String],
    pre: &[String],
    spec: HandsSpec,
) -> Harness {
    let probe = tempfile::tempdir().unwrap();
    let script = probe.path().join("harness.py");
    std::fs::write(&script, HARNESS).unwrap();
    let trace = probe.path().join("trace.log");
    let driver_script = driver(&json!({"result": "complete"}))[2].clone();
    let body = single_body(vec![
        "python3".into(),
        script.display().to_string(),
        "{hands_mcp_json}".into(),
        trace.display().to_string(),
        driver_script,
        serde_json::to_string(commands).unwrap(),
        serde_json::to_string(pre).unwrap(),
    ]);
    let (dir, engine) = engine_for_boxed(fixture, body, spec, brokkr);
    Harness {
        _probe: probe,
        _dir: dir,
        engine,
        trace,
    }
}

fn drive_parked(engine: &mut Engine) -> (Vec<brokkr_core::EventEnvelope>, serde_json::Value) {
    let run = engine.drive().unwrap().state.run;
    assert_eq!(
        run.park_reason(),
        Some(&brokkr_core::fold::ParkReason::GateChangedTree)
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .map(|event| event.payload.clone())
        .expect("a refused close parks the run");
    (events, parked)
}

/// The entry's own path under its canonical parent: a changed link is
/// refused at the link, never at what it names.
fn canonical(path: &Path) -> String {
    let parent = maybe_canonical(path.parent().unwrap());
    parent.join(path.file_name().unwrap()).display().to_string()
}

fn maybe_canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn assert_settled(
    events: &[brokkr_core::EventEnvelope],
    parked: &serde_json::Value,
    expected: &Path,
) {
    let evidence = &parked["evidence"];
    assert_eq!(
        *evidence,
        json!({"direction_changed": canonical(expected)}),
        "{evidence}"
    );
    assert_eq!(parked["reason"], "GATE-CHANGED-TREE");
    assert_eq!(parked["cause"]["kind"], "ruled");
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::EffectIndeterminate)
            .count(),
        1,
        "one indeterminate settlement"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::EffectSucceeded)
            .count(),
        0,
        "a refused close settles no success"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::RunParked)
            .count(),
        1,
        "one ruled park"
    );
    let terminal = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    let reason = terminal.payload["reason"].as_str().unwrap();
    let compact = reason.strip_prefix("GATE-CHANGED-TREE ").unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(compact).unwrap(),
        parked["evidence"]
    );
}

fn replay_same_park(
    engine: &mut Engine,
    events: &[brokkr_core::EventEnvelope],
    launcher: Option<&Launcher>,
) {
    let before = launcher.map(|l| l.decode().unwrap().len());
    let replay = engine.drive().unwrap();
    assert_eq!(
        replay.state.run.park_reason(),
        Some(&brokkr_core::fold::ParkReason::GateChangedTree)
    );
    let after = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(after.len(), events.len(), "replay appends nothing");
    if let (Some(launcher), Some(before)) = (launcher, before) {
        assert_eq!(
            launcher.decode().unwrap().len(),
            before,
            "replay runs no Git"
        );
    }
}

fn data_question_starts(starts: &[brokkr_hands::hands::corpus::LaunchStart]) -> usize {
    starts
        .iter()
        .filter(|start| {
            let argv = start.argv_strings();
            argv.iter().any(|arg| arg == "ls-files")
                && argv
                    .iter()
                    .any(|arg| arg == "--stage" || arg == "--ignored")
        })
        .count()
}
