//! Exercise the Muse verb, hook, lock and export from the real driver process.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use brokkr_protocol::{
    process::{self, DriverProcess, SpawnEnv},
    AttemptOutcome, AttemptReport, Cleanup, RefusalClass,
};
use serde_json::{json, Value};

use crate::{driver_dispatch::adapter_recording, qoder_driver::write_mode};

mod boxed;

const PIN: &str = "muse-spark-1.3";
const SESSION: &str = "01a26cb1-1a67-74b2-a511-eeb987b4fb15";

fn recording(name: &str) -> String {
    adapter_recording(&Path::new("../../docs/evidence/adapters/muse-code-1-4").join(name))
}

struct Fake {
    _temp: tempfile::TempDir,
    pin: &'static str,
    root: PathBuf,
}

impl Fake {
    fn new() -> Self {
        let (_temp, root) = crate::qoder_driver::root();
        let auth = root.join(".config/muse/auth.json");
        fs::create_dir_all(auth.parent().unwrap()).unwrap();
        fs::write(auth, "{}").unwrap();
        for (file, contents) in [
            ("charter.md", "Answer the request.".into()),
            ("stream.ndjson", recording("seat-hook-gate-updated.stdout")),
            ("hooks.ndjson", recording("seat-hook-gate-updated.gate.txt")),
            (
                "session.jsonl",
                recording("seat-hook-gate-updated.session.jsonl"),
            ),
            (
                "export.json",
                recording("seat-hook-gate-updated.export.json"),
            ),
            ("session-id", SESSION.into()),
        ] {
            fs::write(root.join(file), contents).unwrap();
        }
        write_mode(&root.join("fake-muse"), SCRIPT.as_bytes(), 0o755);
        Self {
            _temp,
            root,
            pin: PIN,
        }
    }

    fn driver(&self, deadline: Duration) -> DriverProcess {
        self.driver_with_home(deadline, &self.root)
    }

    fn driver_with_home(&self, deadline: Duration, home: &Path) -> DriverProcess {
        DriverProcess::spawn(
            &crate::built_argv!([
                "driver",
                "muse",
                "--",
                brokkr_protocol::adapter_data::MUSE_BINARY_FLAG,
                "/unavailable/muse-bin-1.4.28",
                "--model",
                self.pin,
                "--reasoning-effort",
                "low",
                "--brokkr-shell-grants",
                "ls,gh pr view"
            ]),
            &self.root,
            Some(deadline),
            &SpawnEnv::InheritWith(BTreeMap::from([
                (
                    "BROKKR_MUSE_BIN".into(),
                    self.root.join("fake-muse").to_str().unwrap().into(),
                ),
                ("HOME".into(), home.to_str().unwrap().into()),
                ("BROKKR_MAX_CPUS".into(), "1".into()),
                ("META_API_KEY".into(), "should-not-arrive".into()),
                ("MUSE_AUTH_PATH".into(), "should-not-arrive".into()),
                ("TBH_USER_SKILLS_HOME".into(), "should-not-arrive".into()),
                ("CLAUDE_CONFIG_DIR".into(), "should-not-arrive".into()),
            ])),
        )
        .unwrap()
    }

    fn input(&self) -> Value {
        json!({
            "feature":"Muse turn", "phase":"work", "workdir":self.root,
            "result_path":self.root.join("result.json"), "allowed_results":["complete"],
            "scratch_dir":self.root.join("scratch"), "role_path":self.root.join("charter.md"),
        })
    }

    fn run(&self, driver: DriverProcess) -> AttemptReport {
        driver.run_attempt("test", "effect", "attempt", "work", self.input(), |_| {})
    }

    fn kept(&self, offer: Option<&Value>, retain: bool) -> AttemptReport {
        self.visit(offer, retain, false)
    }

    fn visit(&self, offer: Option<&Value>, retain: bool, boxed: bool) -> AttemptReport {
        use brokkr_protocol::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};
        let mut serving = SealedServing::default();
        serving.isolation.cold = SealedAssessment::Measured;
        serving.isolation.replacement = SealedAssessment::Measured;
        serving
            .isolation
            .resume
            .insert("work-site".into(), SealedAssessment::Measured);
        let adapter: Value =
            serde_json::from_str(include_str!("../../../docs/examples/adapters/muse.json"))
                .unwrap();
        let mut input = self.input();
        input["boundary"] = json!("not applicable");
        input["hands"] = json!("none");
        let hands_home;
        if boxed {
            use brokkr_hands::hands::{seal, StateKey, SEALED_REACH};
            hands_home = tempfile::tempdir().unwrap();
            let home = crate::engine::home_in(hands_home.path());
            let reach = seal(
                &Default::default(),
                &home,
                &self.root,
                &Default::default(),
                None,
            );
            input[SEALED_REACH] = json!(reach.for_run_state(StateKey::of(&home.join("state"))));
            fs::create_dir_all(self.root.join("artifacts")).unwrap();
            use brokkr_protocol::native_controls::{SealedBoundary, SealedServers};
            serving.dialect.stands = Some(SealedBoundary::Namespace);
            serving.spec = Some(brokkr_protocol::hands_data::HandsSpec::default());
            serving.isolation.servers = SealedServers::Hands;
            serving
                .isolation
                .resume
                .insert("work-site-boxed".into(), SealedAssessment::Measured);
            input["boundary"] = json!("namespace");
            input["hands"] = json!("boxed");
            input["artifact_root"] = json!(self.root.join("artifacts"));
        }
        input[SERVING_INPUTS] = serving.value();
        if retain {
            input[brokkr_protocol::adapter_data::KEPT_SESSION_HOME] =
                json!(crate::opencode_driver::kept_home(&self.root));
        }
        let mut context = json!({
            "assessment": adapter["resume"],
            "declared_transcript_kind": adapter["record_kinds"]["transcript"],
            "declared_root_session_kind": adapter["record_kinds"]["root_session"],
        });
        let offered = crate::opencode_driver::stamp_offer(&mut context, offer);
        input["resume_context"] = context;
        self.driver(Duration::from_secs(8)).run_attempt_resuming(
            "test",
            "effect",
            "attempt",
            "work",
            input,
            offered,
            |_| {},
        )
    }
}

const RECORDED_ID: &str = "0199cccc-0000-7000-8000-000000000001";

fn session_replay(fake: &Fake) {
    const CAPTURE: &str = "cap-si2-hostile-repo-untrusted-l2";
    let log = recording(&format!("{CAPTURE}.session.jsonl"));
    let mut export: Value =
        serde_json::from_str(&recording(&format!("{CAPTURE}-export.json"))).unwrap();
    assert_eq!(export["sessions"][0]["turn_count"], 2);
    fs::write(fake.root.join("warm.log"), &log).unwrap();
    fs::write(fake.root.join("warm.export"), export.to_string()).unwrap();
    // The capture ends after rejoin. Cut both sources at the first session.end
    // for the cold visit, keeping the provider's original retained frames.
    let events = export["events"].as_array_mut().unwrap();
    let end = events
        .iter()
        .position(|event| event["envelope"]["payload_type"] == "session.end")
        .unwrap();
    events.truncate(end + 1);
    let cold_end = log
        .lines()
        .position(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            row["payload_type"] == "session.end"
        })
        .unwrap();
    let cold_log: String = log.split_inclusive('\n').take(cold_end + 1).collect();
    fs::write(fake.root.join("cold.log"), cold_log).unwrap();
    fs::write(fake.root.join("cold.export"), export.to_string()).unwrap();
    for (visit, capture) in [("cold", "cold"), ("warm", "rejoin")] {
        let stream = recording(&format!("{CAPTURE}-{capture}.ndjson"));
        let rows: Vec<Value> = stream
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let event = |tag: &str| rows.iter().find(|row| row["payload_type"] == tag).unwrap();
        let branch = event("session.workspace_branch.observed");
        let source = if visit == "warm" { "replay" } else { "startup" };
        assert_eq!(event("run.model.configured")["payload"]["source"], source);
        assert_eq!(
            branch["payload"]["record"]["probe_degraded_reason"],
            "skipped_untrusted"
        );
        fs::write(fake.root.join(format!("{visit}.stream")), stream).unwrap();
    }
    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'muse 1.4.28'; exit; fi
if [ "$1" = export ]; then
    sed "s/{RECORDED_ID}/$3/g" "$(cat visit).export" > "$5"
    exit
fi
while [ "$#" -gt 0 ] && [ "$1" != --session-id ]; do shift; done
id="{RECORDED_ID}"
if [ "$#" -gt 0 ]; then id="$2"; fi
printf '%s\n' "$id" >> chosen
dir="$XDG_DATA_HOME/muse/sessions/2026/12/13/$id"
visit=cold
if [ -f "$dir/session.jsonl" ]; then visit=warm; fi
mkdir -p "$dir"
echo "$visit" > visit
sed "s/{RECORDED_ID}/$id/g" "$visit.log" > "$dir/session.jsonl"
sed "s/{RECORDED_ID}/$id/g" "$visit.stream"
printf '{{"result":"complete"}}' > result.json
"#
    );
    write_mode(&fake.root.join("fake-muse"), script.as_bytes(), 0o755);
}

#[test]
fn muse_driver_keeps_rejoins_and_declines_a_missing_session() {
    use crate::opencode_driver::launch;
    if !process::in_its_own_engine(
        "muse_driver::muse_driver_keeps_rejoins_and_declines_a_missing_session",
    ) {
        return;
    }
    let mut fake = Fake::new();
    let operator = fake.root.clone();
    fake.root = fake.root.join("workspace");
    fs::create_dir(&fake.root).unwrap();
    symlink(operator.join(".config"), fake.root.join(".config")).unwrap();
    fs::write(fake.root.join("charter.md"), "Answer.").unwrap();
    session_replay(&fake);
    let first = fake.kept(None, true);
    assert!(
        matches!(first.outcome, AttemptOutcome::Succeeded { .. }),
        "{first:?}"
    );
    let cold = launch(&first);
    let id = cold["root_session"]["id"].as_str().unwrap();
    assert_eq!(
        cold["root_session"],
        json!({"kind":"muse-session","id":id,"persistent":true,"harness_version":"1.4.28"})
    );
    let home = Path::new(cold["transcript"]["home"].as_str().unwrap());
    assert_eq!(
        home.parent(),
        Some(crate::opencode_driver::kept_home(&fake.root).as_path())
    );
    let log = home.join(cold["transcript"]["locator"].as_str().unwrap());
    assert!(log.is_file());
    let second = fake.kept(Some(cold), true);
    assert!(
        matches!(second.outcome, AttemptOutcome::Succeeded { .. }),
        "{second:?}"
    );
    let warm = launch(&second);
    assert_eq!(warm["launch"], "resumed");
    assert_eq!(warm["root_session"], cold["root_session"]);
    assert_eq!(warm["transcript"], cold["transcript"]);
    fs::remove_file(log).unwrap();
    let third = fake.kept(Some(warm), true);
    assert!(
        matches!(third.outcome, AttemptOutcome::Succeeded { .. }),
        "{third:?}"
    );
    let replacement = launch(&third);
    assert_eq!(replacement["launch"], "cold");
    assert_eq!(replacement["resume_refusal"], "instance-changed");
    let new_id = replacement["root_session"]["id"].as_str().unwrap();
    assert_ne!(id, new_id);
    assert_eq!(
        fs::read_to_string(fake.root.join("chosen")).unwrap(),
        format!("{id}\n{id}\n{new_id}\n")
    );
    let plain = fake.kept(Some(replacement), false);
    assert!(
        matches!(plain.outcome, AttemptOutcome::Succeeded { .. }),
        "{plain:?}"
    );
    assert_eq!(launch(&plain)["resume_refusal"], "instance-changed");
    assert_eq!(
        plain
            .checkpoints
            .iter()
            .map(|row| row["step"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "harness-started",
            "turn-completed",
            "muse-code-session-finished"
        ]
    );
}

const SCRIPT: &str = r#"#!/bin/sh
set -eu
[ -z "${META_API_KEY+x}${MUSE_AUTH_PATH+x}${TBH_USER_SKILLS_HOME+x}${CLAUDE_CONFIG_DIR+x}" ]
[ -z "${BROKKR_EFFECTIVE_CPUS+x}${CARGO_BUILD_JOBS+x}${RUST_TEST_THREADS+x}" ]
[ "$MUSE_NO_AUTO_UPDATE" = 1 ]
[ -L "$HOME/.config/muse/auth.json" ]
if [ "$1" = --version ]; then
    if [ -f slow-version ]; then
        echo $$ > version.pid
        exec sleep 20
    fi
    printf 'muse 1.4.28\n'
    exit 0
fi
session="$(cat session-id)"
if [ "$1" = export ]; then
    [ "$2" = --session ] && [ "$3" = "$session" ] && [ "$4" = --out ]
    [ "$HOME" = "$(cat engine-home)" ]
    [ "$XDG_RUNTIME_DIR" = "$(cat runtime-dir)" ]
    if [ -f hold-export-lock ]; then
        echo $$ > muse.pid
        exec sleep 20
    fi
    touch did-export
    if [ -f unreadable-export ]; then
        printf '{' >"$5"
    elif [ -f wrong-model ]; then
        sed 's/muse-spark-1\.3/muse-spark-1.3-contributor/g' export.json >"$5"
    else
        cp export.json "$5"
    fi
    exit 0
fi
[ "$1" = exec ]
printf '%s' "$HOME" > engine-home
[ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ]
printf '%s' "$XDG_RUNTIME_DIR" > runtime-dir
mkdir -p "$XDG_RUNTIME_DIR/muse"
printf 'attach' >"$XDG_RUNTIME_DIR/muse/attach"
if [ -f fail400 ]; then
    cat err400.stderr >&2
    cat err400.ndjson
    exit 1
fi
if [ -f fail400-exit0 ]; then
    printf '{"result":"complete","total_cost_usd":0}' >result.json
    cat err400.stderr >&2
    cat err400.ndjson
    exit 0
fi
if [ -f signal400 ]; then
    cat err400.stderr >&2
    cat err400.ndjson
    kill -TERM $$
fi
if [ -f corrupt-cred ]; then
    cat corrupt.stderr >&2
    exit 1
fi
if [ -f hold-lock ]; then
    echo $$ > muse.pid
    exec sleep 20
fi
[ ! -f fork ] || {
    setsid sh -c 'echo $$ > child.pid; exec sleep 20' </dev/null >/dev/null 2>&1 &
    until [ -s child.pid ]; do sleep 0.02; done
}
[ ! -f wait ] || exec sleep 20
if [ ! -f missing-hook ]; then
    hook="$(sed -n 's/.*"command":"\([^"]*\)".*/\1/p' "$XDG_CONFIG_HOME/muse/settings.json")"
    while IFS= read -r event; do
        printf '%s\n' "$event" | /bin/sh -c "$hook"
    done <hooks.ndjson >hook-replies
fi
d="$XDG_DATA_HOME/muse/sessions/2026/12/13/$session"
mkdir -p "$d"
cp session.jsonl "$d/session.jsonl"
[ -f no-result-file ] || printf '{"result":"complete","total_cost_usd":0}' >result.json
cat stream.ndjson
"#;

#[test]
fn muse_driver_checks_export_before_accepting() {
    let name = "muse_driver::muse_driver_checks_export_before_accepting";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    let report = fake.run(fake.driver(Duration::from_secs(8)));
    assert_eq!(report.cleanup, Cleanup::Settled);
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { ref result }
        if result["model"] == PIN && result["input_tokens"] == 231_615
        && result.get("total_cost_usd").is_none() && result["transcript"]["kind"] == "none"
        && result.get("session_id").is_none()
        && result["effort"] == brokkr_drivers::adapters::EFFORT_NOT_REPORTED),
        "{report:?}"
    );
    let engine_home = PathBuf::from(fs::read_to_string(fake.root.join("engine-home")).unwrap());
    let runtime_dir = PathBuf::from(fs::read_to_string(fake.root.join("runtime-dir")).unwrap());
    let scratch = fake.root.join("scratch").canonicalize().unwrap();
    assert!(
        engine_home.starts_with(&scratch),
        "staged home {engine_home:?} escaped scratch {scratch:?}"
    );
    assert!(
        runtime_dir.starts_with(&scratch),
        "XDG_RUNTIME_DIR {runtime_dir:?} escaped scratch {scratch:?}"
    );
    assert!(
        !runtime_dir.exists(),
        "cleaned scratch should leave no staged runtime files behind"
    );

    let hooks: Vec<Value> = fs::read_to_string(fake.root.join("hooks.ndjson"))
        .unwrap()
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let replies: Vec<Value> = fs::read_to_string(fake.root.join("hook-replies"))
        .unwrap()
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(
        replies
            .iter()
            .map(|row| row["hookSpecificOutput"]["permissionDecision"]
                .as_str()
                .unwrap())
            .collect::<Vec<_>>(),
        ["allow", "deny", "deny", "allow", "deny", "allow"]
    );
    for (hook, reply) in hooks.iter().zip(&replies) {
        let specific = &reply["hookSpecificOutput"];
        if specific["permissionDecision"] == "allow" {
            assert_eq!(specific["updatedInput"], hook["tool_input"]);
        } else {
            assert!(specific.get("updatedInput").is_none());
        }
    }
    assert!(fake.root.join("did-export").is_file());
    assert_refusal(
        "wrong-model",
        "muse pin 'muse-spark-1.3' differs from reported model 'muse-spark-1.3-contributor'",
    );
    assert_refusal(
        "unreadable-export",
        "muse export could not be read or verified for the turn",
    );

    // Replacing run.terminal.completed's text with nothing refuses on the normal-seat path (N8).
    let empty_fake = Fake::new();
    clear_completed_text(&empty_fake);
    let refused = empty_fake.run(empty_fake.driver(Duration::from_secs(8)));
    assert!(
        matches!(refused.outcome, AttemptOutcome::Indeterminate { .. }),
        "{refused:?}"
    );
    assert!(
        refused.stderr.contains("muse completed without an answer"),
        "{refused:?}"
    );
}

fn assert_refusal(marker: &str, reason: &str) {
    let fake = Fake::new();
    fs::write(fake.root.join(marker), "").unwrap();
    let refused = fake.run(fake.driver(Duration::from_secs(8)));
    assert!(
        matches!(refused.outcome, AttemptOutcome::Indeterminate { .. }),
        "{refused:?}"
    );
    assert!(refused.stderr.contains(reason), "{refused:?}");
}

#[test]
fn muse_driver_refuses_a_shell_call_that_ran_without_the_hook() {
    let name = "muse_driver::muse_driver_refuses_a_shell_call_that_ran_without_the_hook";
    if process::in_its_own_engine(name) {
        assert_refusal(
            "missing-hook",
            "muse tool call lacks a matching allow decision: ls -1",
        );
    }
}

fn clear_completed_text(fake: &Fake) {
    let stream = fs::read_to_string(fake.root.join("stream.ndjson")).unwrap();
    let mut lines: Vec<String> = stream.lines().map(str::to_owned).collect();
    let mut last: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    last["payload"]["text"] = json!("");
    *lines.last_mut().unwrap() = last.to_string();
    fs::write(fake.root.join("stream.ndjson"), lines.join("\n") + "\n").unwrap();
}

fn stage_400_recording(fake: &Fake, marker: &str) {
    fs::write(
        fake.root.join("err400.ndjson"),
        recording("cap-provider-error-400.ndjson"),
    )
    .unwrap();
    fs::write(
        fake.root.join("err400.stderr"),
        recording("cap-provider-error-400.stderr"),
    )
    .unwrap();
    fs::write(fake.root.join(marker), "").unwrap();
}

fn assert_400_provider_refusal(report: &AttemptReport) {
    assert_eq!(report.cleanup, Cleanup::Settled, "{report:?}");
    assert!(!report.accepted, "{report:?}");
    assert!(
        matches!(report.outcome, AttemptOutcome::Failed { .. }),
        "{report:?}"
    );
    let refusal = report
        .refusal
        .as_deref()
        .unwrap_or_else(|| panic!("expected typed provider refusal, got {report:?}"));
    assert_eq!(refusal.class(), RefusalClass::Other);
    assert_eq!(refusal.status(), Some(400));
    assert!(
        refusal.words().contains("API error 400"),
        "{}",
        refusal.words()
    );
}

#[test]
fn muse_driver_delivers_recorded_400_as_typed_provider_refusal() {
    let name = "muse_driver::muse_driver_delivers_recorded_400_as_typed_provider_refusal";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    stage_400_recording(&fake, "fail400");
    let report = fake.run(fake.driver(Duration::from_secs(8)));
    assert_400_provider_refusal(&report);
}

fn spawn_direct_driver(fake: &Fake, home: &Path) -> std::process::Child {
    crate::built::brokkr([
        "driver",
        "muse",
        "--",
        "--model",
        PIN,
        "--reasoning-effort",
        "low",
        "--brokkr-shell-grants",
        "ls",
    ])
    .current_dir(&fake.root)
    .env("BROKKR_MUSE_BIN", fake.root.join("fake-muse"))
    .env("HOME", home)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap()
}

fn direct_start_msg(fake: &Fake, scratch_name: &str, probe: bool) -> Value {
    let mut msg = json!({
        "proto": "forge-driver/v1", "msg_id": "m1", "type": "start",
        "effect_id": "e1", "attempt_id": "a1", "seat": "work",
        "input": {
            "feature": "direct turn", "phase": "work", "workdir": fake.root,
            "result_path": fake.root.join("result.json"), "allowed_results": ["complete"],
            "scratch_dir": fake.root.join(scratch_name), "role_path": fake.root.join("charter.md"),
        }
    });
    if probe {
        msg["probe"] = json!(true);
    }
    msg
}

fn shared_login_homes(fake: &Fake) -> [PathBuf; 2] {
    let shared = fake.root.join("shared-login/auth.json");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, "{}").unwrap();
    ["home-a", "home-b"].map(|dir| {
        let home = fake.root.join(dir);
        let cfg = home.join(".config/muse");
        fs::create_dir_all(&cfg).unwrap();
        symlink(&shared, cfg.join("auth.json")).unwrap();
        home
    })
}

fn kill_and_wait_pid(pid: rustix::process::Pid, label: &str) {
    use rustix::process::{kill_process, test_kill_process, waitpid, Signal, WaitOptions};
    kill_process(pid, Signal::KILL).unwrap();
    let release_end = std::time::Instant::now() + Duration::from_secs(5);
    while test_kill_process(pid).is_ok() {
        let _ = waitpid(Some(pid), WaitOptions::NOHANG);
        assert!(
            std::time::Instant::now() < release_end,
            "{label} did not exit"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn spawn_lock_holder(fake: &Fake, home: &Path) -> (std::process::Child, rustix::process::Pid) {
    let mut driver1 = spawn_direct_driver(fake, home);
    let start_msg = direct_start_msg(fake, "scratch-1", false);
    let mut stdin1 = driver1.stdin.take().unwrap();
    writeln!(stdin1, "{start_msg}").unwrap();
    stdin1.flush().unwrap();
    let muse_pid_file = fake.root.join("muse.pid");
    let wait_end = std::time::Instant::now() + Duration::from_secs(5);
    while !fs::metadata(&muse_pid_file).is_ok_and(|info| info.len() > 0) {
        assert!(
            std::time::Instant::now() < wait_end,
            "fake muse child did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let raw = fs::read_to_string(&muse_pid_file)
        .unwrap()
        .trim()
        .parse::<i32>()
        .unwrap();
    (driver1, rustix::process::Pid::from_raw(raw).unwrap())
}

fn assert_lock_busy(fake: &Fake, home: &Path) {
    let refused = fake.run(fake.driver_with_home(Duration::from_secs(8), home));
    assert!(
        matches!(
            &refused.outcome,
            AttemptOutcome::Failed { error }
                if error.contains("shared-login/.brokkr-seat.lock")
                    && error.contains("held by another Muse seat")
        ),
        "{refused:?}"
    );
}

fn assert_lock_outlives_killed_driver(marker: &str) {
    let fake = Fake::new();
    let [home_a, home_b] = shared_login_homes(&fake);
    fs::write(fake.root.join(marker), "").unwrap();

    let (mut driver1, child_pid) = spawn_lock_holder(&fake, &home_a);
    assert_lock_busy(&fake, &home_b);

    // SIGKILL driver 1 alone; its live child (`muse exec` or `muse export`) still holds the lock.
    driver1.kill().unwrap();
    let _ = driver1.wait();
    assert_lock_busy(&fake, &home_b);

    release_and_assert_next_seat_succeeds(&fake, child_pid, marker, &home_b);
}

fn release_and_assert_next_seat_succeeds(
    fake: &Fake,
    child_pid: rustix::process::Pid,
    marker: &str,
    home: &Path,
) {
    kill_and_wait_pid(child_pid, marker);
    fs::remove_file(fake.root.join(marker)).unwrap();
    let ok = fake.run(fake.driver_with_home(Duration::from_secs(8), home));
    assert!(
        matches!(ok.outcome, AttemptOutcome::Succeeded { .. }),
        "{ok:?}"
    );
}

#[test]
fn muse_driver_lock_without_deadline_refuses_at_once_and_outlives_killed_driver() {
    let name =
        "muse_driver::muse_driver_lock_without_deadline_refuses_at_once_and_outlives_killed_driver";
    if !process::in_its_own_engine(name) {
        return;
    }
    assert_lock_outlives_killed_driver("hold-lock");
}

#[test]
fn muse_driver_export_child_holds_login_lock_after_driver_kill() {
    let name = "muse_driver::muse_driver_export_child_holds_login_lock_after_driver_kill";
    if !process::in_its_own_engine(name) {
        return;
    }
    assert_lock_outlives_killed_driver("hold-export-lock");
}

#[test]
fn muse_driver_slow_version_probe_holds_login_lock_after_driver_kill() {
    use brokkr_protocol::native_controls::{
        SealedAssessment, SealedIsolation, SealedServers, SealedServing, SERVING_INPUTS,
    };
    let name = "muse_driver::muse_driver_slow_version_probe_holds_login_lock_after_driver_kill";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    let [home_a, home_b] = shared_login_homes(&fake);
    fs::write(fake.root.join("slow-version"), "").unwrap();
    let sealed = SealedServing {
        pins: Vec::new(),
        spec: None,
        isolation: SealedIsolation {
            servers: SealedServers::Empty,
            cold: SealedAssessment::Measured,
            replacement: SealedAssessment::Measured,
            measured_versions: vec!["1.4.28".into()],
            ..SealedIsolation::default()
        },
        ..SealedServing::default()
    };
    let mut start = direct_start_msg(&fake, "scratch-slow-version", false);
    start["input"][SERVING_INPUTS] = sealed.value();
    let mut driver1 = spawn_direct_driver(&fake, &home_a);
    {
        let mut stdin1 = driver1.stdin.take().unwrap();
        writeln!(stdin1, "{start}").unwrap();
        stdin1.flush().unwrap();
    }
    let pid_file = fake.root.join("version.pid");
    let wait_end = std::time::Instant::now() + Duration::from_secs(5);
    while !fs::metadata(&pid_file).is_ok_and(|info| info.len() > 0) {
        assert!(
            std::time::Instant::now() < wait_end,
            "slow --version child did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let version_pid = rustix::process::Pid::from_raw(
        fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap(),
    )
    .unwrap();
    assert_lock_busy(&fake, &home_b);
    driver1.kill().unwrap();
    let _ = driver1.wait();
    // The driver is dead, but its --version child inherited the login lock.
    assert_lock_busy(&fake, &home_b);
    kill_and_wait_pid(version_pid, "slow-version-probe");
    fs::remove_file(fake.root.join("slow-version")).unwrap();
    let ok = fake.run(fake.driver_with_home(Duration::from_secs(8), &home_b));
    assert!(
        matches!(ok.outcome, AttemptOutcome::Succeeded { .. }),
        "{ok:?}"
    );
}

#[test]
fn muse_gate_without_decision_log_replies_deny() {
    let output = crate::built::brokkr(["driver", "muse", "--", "--gate"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(
        reply["hookSpecificOutput"]["permissionDecisionReason"],
        "brokkr gate: missing decision log"
    );
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Complete,
    Kill,
    Deadline,
}

#[cfg(target_os = "linux")]
#[test]
fn muse_driver_reaps_a_detached_tool_on_end_kill_and_deadline() {
    use rustix::process::{test_kill_process, Pid};
    let name = "muse_driver::muse_driver_reaps_a_detached_tool_on_end_kill_and_deadline";
    if !process::in_its_own_engine(name) {
        return;
    }
    for end in [End::Complete, End::Kill, End::Deadline] {
        let fake = Fake::new();
        fs::write(fake.root.join("fork"), "").unwrap();
        if end != End::Complete {
            fs::write(fake.root.join("wait"), "").unwrap();
        }
        let seconds = if end == End::Deadline { 2 } else { 8 };
        let driver = fake.driver(Duration::from_secs(seconds));
        let leader = Pid::from_raw(i32::try_from(driver.group()).unwrap()).unwrap();
        let marker = fake.root.join("child.pid");
        let report = std::thread::scope(|scope| {
            if end == End::Kill {
                scope.spawn(|| kill_after_child_starts(leader, &marker));
            }
            fake.run(driver)
        });
        let child = fs::read_to_string(marker).unwrap();
        let pid = Pid::from_raw(child.trim().parse().unwrap()).unwrap();
        let settled = (
            &report.cleanup,
            report.deadline_killed,
            matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        );
        assert_eq!(
            settled,
            (
                &Cleanup::Settled,
                end == End::Deadline,
                end == End::Complete
            ),
            "{end:?}: {report:?}"
        );
        assert_eq!(
            test_kill_process(pid),
            Err(rustix::io::Errno::SRCH),
            "{end:?}"
        );
    }
}

#[cfg(target_os = "linux")]
fn kill_after_child_starts(leader: rustix::process::Pid, marker: &Path) {
    use rustix::process::{kill_process, Signal};
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !fs::metadata(marker).is_ok_and(|info| info.len() > 0) {
        assert!(
            std::time::Instant::now() < end,
            "Muse tool child did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    kill_process(leader, Signal::KILL).unwrap();
}

#[test]
fn muse_driver_signalled_400_is_typed_provider_refusal() {
    let name = "muse_driver::muse_driver_signalled_400_is_typed_provider_refusal";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    stage_400_recording(&fake, "signal400");
    let report = fake.run(fake.driver(Duration::from_secs(8)));
    assert_400_provider_refusal(&report);
}

#[test]
fn muse_driver_delivers_corrupt_credentials_as_typed_launch_refusals() {
    let name = "muse_driver::muse_driver_delivers_corrupt_credentials_as_typed_launch_refusals";
    if !process::in_its_own_engine(name) {
        return;
    }
    for case in ["err-corrupt-credential", "err-corrupt-credential-2"] {
        let fake = Fake::new();
        fs::write(
            fake.root.join("corrupt.stderr"),
            recording(&format!("{case}.stderr")),
        )
        .unwrap();
        fs::write(fake.root.join("corrupt-cred"), "").unwrap();
        let report = fake.run(fake.driver(Duration::from_secs(8)));
        assert_eq!(report.cleanup, Cleanup::Settled, "{case}: {report:?}");
        assert!(!report.accepted, "{case}: {report:?}");
        assert!(
            matches!(report.outcome, AttemptOutcome::Failed { .. }),
            "{case}: {report:?}"
        );
        let refusal = report
            .refusal
            .as_deref()
            .unwrap_or_else(|| panic!("{case}: expected typed refusal, got {report:?}"));
        assert_eq!(refusal.class(), RefusalClass::Other, "{case}");
        assert_eq!(refusal.status(), None, "{case}");
        assert!(
            refusal.words().contains("run muse login"),
            "{case}: {}",
            refusal.words()
        );
        for forbidden in ["auth.json", "/var/tmp", "expected ident"] {
            assert!(
                !refusal.words().contains(forbidden),
                "{case}: leaked {forbidden} in {}",
                refusal.words()
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn muse_driver_normal_end_keeps_lock_while_detached_child_lives() {
    use rustix::process::{getpid, set_child_subreaper, test_kill_process, Pid};
    let name = "muse_driver::muse_driver_normal_end_keeps_lock_while_detached_child_lives";
    if !process::in_its_own_engine(name) {
        return;
    }
    set_child_subreaper(Some(getpid())).unwrap();
    let fake = Fake::new();
    let [home_a, home_b] = shared_login_homes(&fake);
    fs::write(fake.root.join("fork"), "").unwrap();

    let mut driver1 = spawn_direct_driver(&fake, &home_a);
    let start_msg = direct_start_msg(&fake, "scratch-1", false);
    {
        let mut stdin1 = driver1.stdin.take().unwrap();
        writeln!(stdin1, "{start_msg}").unwrap();
        stdin1.flush().unwrap();
    }
    let output1 = driver1.wait_with_output().unwrap();
    assert!(output1.status.success(), "{output1:?}");
    let succeeded = String::from_utf8_lossy(&output1.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|msg| msg["type"] == "result" && msg["status"] == "succeeded");
    assert!(succeeded, "first driver should end normally: {output1:?}");

    let child_pid = Pid::from_raw(
        fs::read_to_string(fake.root.join("child.pid"))
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap(),
    )
    .unwrap();
    assert!(test_kill_process(child_pid).is_ok());

    // While the detached child lives after driver 1 exited normally, a second seat is refused.
    assert_lock_busy(&fake, &home_b);

    release_and_assert_next_seat_succeeds(&fake, child_pid, "fork", &home_b);
}

fn run_probe_messages(fake: &Fake, scratch: &str) -> (Vec<Value>, String) {
    let mut child = spawn_direct_driver(fake, &fake.root);
    let start_msg = direct_start_msg(fake, scratch, true);
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{start_msg}").unwrap();
        stdin.flush().unwrap();
    }
    let output = child.wait_with_output().unwrap();
    let messages: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (
        messages,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn muse_driver_delivers_completed_text_without_result_file_on_probe() {
    let fake = Fake::new();
    fs::write(fake.root.join("no-result-file"), "").unwrap();
    let (messages, stderr) = run_probe_messages(&fake, "scratch");
    assert!(!fake.root.join("result.json").exists());
    let result = messages
        .iter()
        .find(|msg| msg["type"] == "result")
        .unwrap_or_else(|| panic!("expected result frame, got {messages:?}; stderr={stderr}"));
    assert_eq!(result["status"], "succeeded", "{result}");
    let text = result["result"]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("expected completed text, got {result}"));
    assert!(text.starts_with("Done. Created [note.txt]"), "{text}");

    // Replacing run.terminal.completed text with nothing refuses the turn.
    let empty_fake = Fake::new();
    fs::write(empty_fake.root.join("no-result-file"), "").unwrap();
    clear_completed_text(&empty_fake);
    let (messages, stderr) = run_probe_messages(&empty_fake, "scratch");
    assert!(
        !messages.iter().any(|msg| msg["type"] == "result"),
        "empty completed text must not deliver a result: {messages:?}"
    );
    assert!(
        stderr.contains("muse completed without an answer"),
        "{stderr}"
    );
}

#[test]
fn muse_driver_probe_signalled_400_is_typed_provider_refusal() {
    let fake = Fake::new();
    stage_400_recording(&fake, "signal400");
    let (messages, _stderr) = run_probe_messages(&fake, "scratch-probe-signal");
    let result = messages
        .iter()
        .find(|msg| msg["type"] == "result")
        .unwrap_or_else(|| panic!("expected typed refusal result frame: {messages:?}"));
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["refusal"]["status"], 400, "{result}");
    assert!(
        result["refusal"]["words"]
            .as_str()
            .unwrap_or_default()
            .contains("API error 400"),
        "{result}"
    );
}

#[test]
fn muse_driver_delivers_missing_credential_as_typed_launch_refusal() {
    let name = "muse_driver::muse_driver_delivers_missing_credential_as_typed_launch_refusal";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    let empty_home = fake.root.join("no-auth-home");
    fs::create_dir_all(&empty_home).unwrap();
    let report = fake.run(fake.driver_with_home(Duration::from_secs(8), &empty_home));
    assert_eq!(report.cleanup, Cleanup::Settled, "{report:?}");
    assert!(
        !report.accepted,
        "missing credential refuses before acceptance: {report:?}"
    );
    assert!(
        matches!(report.outcome, AttemptOutcome::Failed { .. }),
        "{report:?}"
    );
    let refusal = report
        .refusal
        .as_deref()
        .unwrap_or_else(|| panic!("expected typed refusal, got {report:?}"));
    assert_eq!(refusal.class(), RefusalClass::Other);
    assert_eq!(refusal.status(), None);
    assert!(
        refusal.words().contains("run muse login"),
        "{}",
        refusal.words()
    );
    for forbidden in ["auth.json", "/var/tmp", "no-auth-home"] {
        assert!(
            !refusal.words().contains(forbidden),
            "leaked {forbidden} in {}",
            refusal.words()
        );
    }
}

#[test]
fn muse_driver_400_at_exit_zero_with_valid_result_file_is_provider_refusal() {
    let name =
        "muse_driver::muse_driver_400_at_exit_zero_with_valid_result_file_is_provider_refusal";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    stage_400_recording(&fake, "fail400-exit0");
    let report = fake.run(fake.driver(Duration::from_secs(8)));
    assert!(fake.root.join("result.json").is_file());
    assert_400_provider_refusal(&report);
}

fn stage_registered_muse_office(root: &Path) -> (PathBuf, PathBuf) {
    let auth = root.join(".config/muse/auth.json");
    fs::create_dir_all(auth.parent().unwrap()).unwrap();
    fs::write(&auth, "{}").unwrap();

    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let recipe = root.join("recipe");
    for (rel, content) in [
        ("adapters/muse.json", fs::read(repo.join("../../docs/examples/adapters/muse.json")).unwrap()),
        ("adapters/exec.json", fs::read(repo.join("../../adapters/exec.json")).unwrap()),
        ("agents/charters/muse-office.md", b"# muse-office\n".to_vec()),
        (
            "agents/muse-office.json",
            serde_json::to_vec(&json!({
                "description": "unboxed provisional muse office",
                "charter": "charters/muse-office.md",
                "models": ["muse-spark-1-3"],
                "efforts": {"muse-spark-1-3": "low"},
                "tools": {"allow": ["ls"]},
                "limits": {"max_attempts": 1, "timeout_seconds": 20},
            }))
            .unwrap(),
        ),
        (
            "recipe/policy.json",
            serde_json::to_vec(&json!({
                "phases": ["work", "review", "done"],
                "initial": "work",
                "terminal": ["done"],
                "rules": [
                    {"id": "to-review", "from": "work", "result": "complete", "next": "review", "reason": "worked"},
                    {"id": "to-done", "from": "review", "result": "complete", "next": "done", "reason": "reviewed"},
                ],
            }))
            .unwrap(),
        ),
        (
            "recipe/bundle.json",
            serde_json::to_vec(&json!({
                "name": "muse-unboxed",
                "policy": "policy.json",
                "seats": {
                    "work": {"results": ["complete"], "agent": "muse-office"},
                    "review": {"results": ["complete"], "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}},
                },
            }))
            .unwrap(),
        ),
    ] {
        crate::qoder_driver::write(&root.join(rel), &content);
    }

    let fixtures = root.join("fixtures");
    fs::create_dir_all(&fixtures).unwrap();
    for (file, contents) in [
        ("stream.ndjson", recording("seat-hook-gate-updated.stdout")),
        (
            "session.jsonl",
            recording("seat-hook-gate-updated.session.jsonl"),
        ),
        (
            "export.json",
            recording("seat-hook-gate-updated.export.json"),
        ),
        ("hooks.ndjson", recording("seat-hook-gate-updated.gate.txt")),
    ] {
        fs::write(fixtures.join(file), contents).unwrap();
    }
    let fake_bin = root.join("fake-muse");
    let script = r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'muse 1.4.28'; exit; fi
if [ "$1" = export ]; then
    sed "s/__SESSION__/$3/g" '__FIX__/export.json' > "$5"
    exit 0
fi
[ "$1" = exec ]
prompt_file=
session=
prev=
for a in "$@"; do
    if [ "$prev" = --prompt-file ]; then prompt_file="$a"; fi
    if [ "$prev" = --session-id ]; then session="$a"; fi
    prev="$a"
done
printf '%s' "$HOME" > staged-home
target=$(sed -n 's/^    \(.*\.json\)$/\1/p' "$prompt_file" | head -1)
hook=$(sed -n 's/.*"command":"\([^"]*\)".*/\1/p' "$XDG_CONFIG_HOME/muse/settings.json")
while IFS= read -r event; do
    printf '%s\n' "$event" | sed "s/__SESSION__/$session/g" | /bin/sh -c "$hook" >/dev/null
done <'__FIX__/hooks.ndjson'
d="$XDG_DATA_HOME/muse/sessions/2026/12/13/$session"
mkdir -p "$d"
sed "s/__SESSION__/$session/g" '__FIX__/session.jsonl' > "$d/session.jsonl"
printf '{"result":"complete"}' > "$target"
sed "s/__SESSION__/$session/g" '__FIX__/stream.ndjson'
"#
    .replace("__FIX__", fixtures.to_str().unwrap())
    .replace("__SESSION__", SESSION);
    write_mode(&fake_bin, script.as_bytes(), 0o755);
    (recipe, fake_bin)
}

/// The realm the registered office runs in, under `boundary`.
fn stage_world(root: &Path, boundary: &str) -> brokkr_runtime::realms::World {
    fs::write(
        root.join("realms.json"),
        json!({
            "schema": "forge.realms/v9",
            "journal": "forge.db",
            "provisional_offices": ["muse-office"],
            "realms": [{
                "name": "muse",
                "path": "work",
                "default_branch": "main",
                "boundary": boundary
            }]
        })
        .to_string(),
    )
    .unwrap();
    brokkr_runtime::realms::World::load(&root.join("realms.json")).unwrap()
}

fn stage_scratch_profile(work: &Path) -> brokkr_hands::hands::ContainerProfile {
    fs::create_dir_all(work.join(".brokkr")).unwrap();
    fs::write(
        work.join(".brokkr/container.json"),
        r#"{"workspace_scratch":true}"#,
    )
    .unwrap();
    let profile = brokkr_runtime::container::load_container_profile(work, None, None).unwrap();
    assert!(profile.workspace_scratch());
    profile
}

/// Drive the registered office once in `world` and return the run's journal.
fn drive_registered_office(
    root: &Path,
    recipe: &Path,
    world: brokkr_runtime::realms::World,
    profile: Option<brokkr_hands::hands::ContainerProfile>,
) -> Vec<Value> {
    use brokkr_runtime::bundle::RealmLaw;
    use brokkr_runtime::{Bundle, Engine};
    use brokkr_store::Store;

    let work = root.join("work");
    let law = RealmLaw::of(Some(&world), world.realm_for(&work));
    let capabilities = brokkr_runtime::capabilities::CapabilityContext::no_grants("muse", root);
    let mut bundle = Bundle::compile_with_capabilities(
        recipe,
        &root.join("agents"),
        &root.join("adapters"),
        Some("muse"),
        None,
        law,
        &capabilities,
    )
    .expect("a muse seat in a listed office compiles");
    if let Some(profile) = &profile {
        bundle.pin_container_profile(profile.clone());
    }
    crate::qoder_driver::patch(&mut bundle);

    let store = Store::open(&root.join("forge.db")).unwrap();
    let mut engine =
        Engine::start_in_world(store, bundle, "muse", Some(work), Some(world), None).unwrap();
    if let Some(profile) = profile {
        engine.set_container_profile(profile);
    }
    let _ = engine.drive().unwrap();
    engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .collect()
}

fn assert_office_served_and_advanced(events: &[Value]) {
    let work_requested = events
        .iter()
        .find(|event| event["type"] == "effect/requested" && event["payload"]["phase"] == "work")
        .unwrap_or_else(|| panic!("missing work effect/requested: {events:?}"));
    let work_effect = work_requested["payload"]["effect_id"].as_str().unwrap();
    let work_succeeded = events
        .iter()
        .find(|event| {
            event["type"] == "effect/succeeded" && event["payload"]["effect_id"] == work_effect
        })
        .unwrap_or_else(|| panic!("expected work seat to succeed: {events:?}"));
    assert_eq!(work_succeeded["payload"]["result"]["model"], PIN);
    assert_eq!(work_succeeded["payload"]["result"]["result"], "complete");
    assert!(
        events.iter().any(|event| {
            event["type"] == "transition/decided"
                && event["payload"]["from"] == "work"
                && event["payload"]["next"] == "review"
        }),
        "expected work -> review transition: {events:?}"
    );
    assert!(
        crate::qoder_driver::checkpoints(events)
            .iter()
            .any(|cp| cp["model"] == PIN),
        "expected served model {PIN} in checkpoints: {events:?}"
    );
}

fn registered_office_fixture(
    test_name: &str,
) -> Option<(tempfile::TempDir, PathBuf, PathBuf, PathBuf, PathBuf)> {
    if !process::in_its_own_engine(test_name) {
        return None;
    }
    let (temp, root) = crate::qoder_driver::root();
    let (recipe, fake_bin) = stage_registered_muse_office(&root);
    let work = root.join("work");
    Some((temp, root, recipe, fake_bin, work))
}

#[test]
fn muse_registered_office_under_container_stages_inside_the_workspace_scratch() {
    let Some((_temp, root, recipe, fake_bin, work)) = registered_office_fixture(
        "muse_driver::muse_registered_office_under_container_stages_inside_the_workspace_scratch",
    ) else {
        return;
    };
    let profile = stage_scratch_profile(&work);
    let world = stage_world(&root, "container");
    let mut env = crate::qoder_driver::env_guard::EnvGuard::lock();
    env.set("BROKKR_MUSE_BIN", &fake_bin);
    env.set("HOME", &root);
    let events = drive_registered_office(&root, &recipe, world, Some(profile));

    let expected_scratch = work.join(".brokkr/work/scratch");
    assert!(
        expected_scratch.is_dir(),
        "runtime must supply and stage inside workspace scratch_dir {expected_scratch:?}"
    );
    assert!(work.join(".brokkr/work/.gitignore").is_file());
    assert!(
        !work.join(".forge/scratch").exists(),
        "must never stage under legacy .forge/scratch"
    );
    let staged_home = PathBuf::from(fs::read_to_string(work.join("staged-home")).unwrap());
    assert!(
        staged_home.starts_with(expected_scratch.canonicalize().unwrap()),
        "Muse HOME must stage inside scratch_dir: {staged_home:?} vs {expected_scratch:?}"
    );
    assert_office_served_and_advanced(&events);
}

/// The example adapter names its binary `muse`, bare: with no override it is
/// found on the host's `PATH`.
#[test]
fn muse_registered_office_under_namespace_stages_outside_the_worktree() {
    let Some((_temp, root, recipe, fake_bin, work)) = registered_office_fixture(
        "muse_driver::muse_registered_office_under_namespace_stages_outside_the_worktree",
    ) else {
        return;
    };
    fs::create_dir_all(&work).unwrap();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::rename(&fake_bin, bin.join("muse")).unwrap();
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap());
    let world = stage_world(&root, "namespace");
    let mut env = crate::qoder_driver::env_guard::EnvGuard::lock();
    env.remove("BROKKR_MUSE_BIN");
    env.set("PATH", &path);
    env.set("HOME", &root);
    let events = drive_registered_office(&root, &recipe, world, None);

    assert_office_served_and_advanced(&events);
    let staged_home = PathBuf::from(fs::read_to_string(work.join("staged-home")).unwrap());
    assert_eq!(
        staged_home.parent().unwrap(),
        Path::new("/tmp").canonicalize().unwrap()
    );
    assert!(!staged_home.exists(), "the private HOME outlived its turn");
    for scratch in [".forge/scratch", ".brokkr"] {
        assert!(
            !work.join(scratch).exists(),
            "staging dirtied the worktree at {scratch}"
        );
    }
}

fn send_direct_start_refused(fake: &Fake, start: &Value, expected_error: &str) {
    let mut child = spawn_direct_driver(fake, &fake.root);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{start}").unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!fake.root.join("args").exists(), "must refuse before spawn");
    let result = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|msg| msg["type"] == "result")
        .unwrap_or_else(|| {
            panic!("expected driver result frame, stdout={stdout}, stderr={stderr}")
        });
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(
        result["error"].as_str(),
        Some(expected_error),
        "expected exact refusal {expected_error:?}, got {result}; stderr={stderr}"
    );
}

#[test]
fn muse_driver_empty_scratch_dir_refuses_before_spawn() {
    let fake = Fake::new();
    let mut start = direct_start_msg(&fake, "unused", false);
    start["input"]["scratch_dir"] = json!("");
    send_direct_start_refused(
        &fake,
        &start,
        "muse launch refused: scratch_dir is not a non-empty absolute path",
    );
}

#[test]
fn muse_driver_symlinked_scratch_leaf_refuses_before_spawn_with_nothing_written_outside() {
    let fake = Fake::new();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir_all(fake.root.join(".brokkr/work")).unwrap();
    symlink(outside.path(), fake.root.join(".brokkr/work/scratch")).unwrap();

    let start = direct_start_msg(&fake, ".brokkr/work/scratch", false);
    send_direct_start_refused(
        &fake,
        &start,
        "muse launch refused: scratch_dir leaves the workspace or follows a symlink",
    );
    assert!(
        fs::read_dir(outside.path()).unwrap().next().is_none(),
        "nothing may be written outside the workspace"
    );
}

#[test]
fn muse_driver_streamed_output_before_400_is_not_a_pre_session_refusal() {
    let name = "muse_driver::muse_driver_streamed_output_before_400_is_not_a_pre_session_refusal";
    if !process::in_its_own_engine(name) {
        return;
    }
    let fake = Fake::new();
    stage_400_recording(&fake, "fail400");
    let err_path = fake.root.join("err400.ndjson");
    let err_body = fs::read_to_string(&err_path).unwrap();
    let first: Value = serde_json::from_str(err_body.lines().next().unwrap()).unwrap();
    let delta_line = recording("seat-hook-gate-updated.stdout")
        .lines()
        .find(|line| line.contains(r#""payload_type":"run.output.delta""#))
        .unwrap()
        .to_owned();
    let mut delta_row: Value = serde_json::from_str(&delta_line).unwrap();
    delta_row["stream"]["id"] = first["stream"]["id"].clone();
    fs::write(&err_path, format!("{delta_row}\n{err_body}")).unwrap();

    let report = fake.run(fake.driver(Duration::from_secs(30)));
    assert!(
        report.accepted,
        "HTTP 400 after streamed assistant output must park as a post-acceptance lost attempt: {report:?}"
    );
    assert!(
        report.refusal.is_none(),
        "HTTP 400 after streamed assistant output must not be a pre-session refusal: {report:?}"
    );
    assert!(
        matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
        "expected indeterminate lost attempt after streamed output + 400: {report:?}"
    );
}
