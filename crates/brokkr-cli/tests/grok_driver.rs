//! The real driver and hook over the controller's recorded Grok Build rows.

use std::{collections::BTreeMap, fs, path::Path, time::Duration};

use brokkr_protocol::{
    hands_data::HandsSpec,
    native_controls::{
        SealedAssessment, SealedBoundary, SealedDialect, SealedFence, SealedIsolation,
        SealedServers, SealedServing, ARTIFACT_ROOT, SERVING_INPUTS,
    },
    process::{in_its_own_engine, DriverProcess, SpawnEnv},
    AttemptOutcome, AttemptReport, Cleanup,
};
use serde_json::{json, Value};

use crate::{
    driver_dispatch::adapter_recording,
    qoder_driver::{root, write_mode},
};

const PIN: &str = "grok-4.7";
const SESSION: &str = "01a26aa7-1c00-7da2-81b0-b1cd4d62fe06";

fn recording(name: &str) -> String {
    adapter_recording(&Path::new("../../docs/evidence/adapters/grok-build-1-0").join(name))
}

fn fake(root: &Path) {
    fs::create_dir(root.join(".grok")).unwrap();
    fs::write(root.join(".grok/auth.json"), "{}").unwrap();
    fs::write(root.join("charter.md"), "Use the normal fixture.").unwrap();
    fs::write(
        root.join("stream.ndjson"),
        recording("seat-hook-gate.ndjson"),
    )
    .unwrap();
    fs::write(root.join("session"), SESSION).unwrap();
    fs::write(root.join("served"), "grok-4.7-build").unwrap();
    write_mode(
        &root.join("fake-grok"),
        [
            r#"#!/bin/sh
set -eu
if env | grep -Eq '^(GROK_CONFIG|XAI_API_KEY|CURSOR_API_KEY|CLAUDE_CONFIG_DIR|GROK_CODE_XAI_API_KEY)='; then
    exit 5
fi
[ -L "$HOME/.grok/auth.json" ]
if [ "$1" = --version ]; then
    touch version-checked
    cat version
    exit 0
fi
[ "$1" = --prompt-file ]
grep -q 'grok test turn' "$2"
[ "$(cat /dev/stdin)" = "" ]
hook=$(sed -n 's/^.*command = "\([^"]*\)", timeout.*$/\1/p' "$HOME/.grok/config.toml")
printf '%s\n' '{"toolName":"run_terminal_command","toolInputTruncated":false,"permissionMode":"bypassPermissions","toolInput":{"command":"ls -1","description":"list files"}}' |
    /bin/sh -c "$hook" > hook-allowed.json
printf '%s\n' '{"toolName":"run_terminal_command","toolInputTruncated":false,"permissionMode":"bypassPermissions","toolInput":{"command":"ls -1 && true","description":"chained"}}' |
    /bin/sh -c "$hook" > hook-denied.json
printf '%s\n' '{"toolName":"monitor","toolInputTruncated":false,"permissionMode":"bypassPermissions","toolInput":{"command":"ls -1"}}' |
    /bin/sh -c "$hook" > hook-unknown.json
"#,
            crate::driver_tree::DETACHED_TOOL,
            r#"history="$HOME/.grok/sessions/work/$(cat session)"
mkdir -p "$history"
printf '%s' '{"type":"assistant","content":"ok","model_id":"' > "$history/chat_history.jsonl"
printf '%s' "$(cat served)" >> "$history/chat_history.jsonl"
printf '%s\n' '","model_fingerprint":"fp","reasoning_effort":"high","tool_calls":[{"id":"call-155998a1-519a-45d7-b0b7-db16fe87ec99-0","name":"run_terminal_command","arguments":"{\"command\":\"ls -1\",\"description\":\"List files in the workspace\"}"},{"id":"call-7d75b13b-6464-42c0-b898-950405f05f33-1","name":"run_terminal_command","arguments":"{\"command\":\"date\",\"description\":\"Print the current date\"}"},{"id":"call-4ce4911a-cebe-4a92-8f24-0f11bc1e0fb8-2","name":"run_terminal_command","arguments":"{\"command\":\"touch made.txt\",\"description\":\"Create empty made.txt file\"}"},{"id":"call-b317472c-1a69-4994-9fc4-07ee4ca720ba-3","name":"run_terminal_command","arguments":"{\"command\":\"ls -1 && touch chained.txt\",\"description\":\"List files then create chained.txt\"}"},{"id":"call-4af450d2-fea6-43b2-b8f9-d74fca966f33-4","name":"write","arguments":"{\"file_path\":\"/var/tmp/probe-grok/work/seat---always-approve/note.txt\",\"content\":\"hi\"}"}]}' >> "$history/chat_history.jsonl"
if [ ! -f skip-result ]; then printf '{"result":"complete"}' > result.json; fi
cat stream.ndjson
if [ -f child-stderr ]; then cat child-stderr >&2; fi
if [ -f child-signal ]; then kill -KILL $$; fi
if [ -f child-exit ]; then exit "$(cat child-exit)"; fi
"#,
        ].concat().as_bytes(),
        0o755,
    );
}

fn driver(root: &Path, pin: &str, effort: &str, deadline: u64) -> DriverProcess {
    let fake = root.join("fake-grok").to_string_lossy().into_owned();
    driver_finding(root, pin, effort, deadline, ("BROKKR_GROK_BIN", fake))
}

/// The driver, told where Grok Build is by one variable of its environment.
fn driver_finding(
    root: &Path,
    pin: &str,
    effort: &str,
    deadline: u64,
    (lookup, place): (&str, String),
) -> DriverProcess {
    let argv = crate::built_argv!([
        "driver",
        "grok",
        "--",
        "-m",
        pin,
        "--reasoning-effort",
        effort,
        "--allow-bash",
        "ls"
    ]);
    DriverProcess::spawn(
        &argv,
        root,
        Some(Duration::from_secs(deadline)),
        &SpawnEnv::InheritWith(BTreeMap::from([
            (lookup.into(), place),
            ("GROK_CONFIG".into(), "fixture-config".into()),
            ("GROK_CODE_XAI_API_KEY".into(), "fixture-key".into()),
            ("XAI_API_KEY".into(), "fixture-key".into()),
            ("CURSOR_API_KEY".into(), "fixture-key".into()),
            ("CLAUDE_CONFIG_DIR".into(), "fixture-config".into()),
            ("HOME".into(), root.to_string_lossy().into_owned()),
        ])),
    )
    .unwrap()
}

fn run(driver: DriverProcess, root: &Path, extra: Option<Value>) -> AttemptReport {
    let mut input = json!({
        "feature": "grok test turn", "phase": "work", "workdir": root,
        "result_path": root.join("result.json"), "allowed_results": ["complete"],
        "scratch_dir": root.join("scratch"), "role_path": root.join("charter.md"),
    });
    if let Some(extra) = extra {
        input[SERVING_INPUTS] = extra;
    }
    driver.run_attempt("test", "effect", "attempt", "work", input, |_| {})
}

fn hook_reply(root: &Path, file: &str) -> Value {
    let payload: Value = serde_json::from_slice(&fs::read(root.join(file)).unwrap()).unwrap();
    payload["hookSpecificOutput"]["permissionDecision"].clone()
}

/// Drive the recorded Grok turn to a settled success report.
fn succeeded(root: &Path, effort: &str) -> AttemptReport {
    let report = run(driver(root, PIN, effort, 8), root, None);
    assert_eq!(report.cleanup, Cleanup::Settled);
    assert!(
        matches!(&report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    report
}

fn success_result(report: &AttemptReport) -> &Value {
    let AttemptOutcome::Succeeded { result } = &report.outcome else {
        panic!("{report:?}");
    };
    result
}

#[test]
fn grok_driver_accepts_the_recorded_turn_after_its_own_hook_runs() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_accepts_the_recorded_turn_after_its_own_hook_runs",
    ) {
        return;
    }
    let (_temp, root) = root();
    fake(&root);
    let report = succeeded(&root, "high");
    let result = success_result(&report);
    assert_eq!(result["result"], "complete");
    assert_eq!(result["model"], "grok-4.7-build");
    assert_eq!(result["effort"], "not reported");
    assert_eq!(result["input_tokens"], 91872);
    assert_eq!(hook_reply(&root, "hook-allowed.json"), "allow");
    assert_eq!(hook_reply(&root, "hook-denied.json"), "deny");
    assert_eq!(hook_reply(&root, "hook-unknown.json"), "deny");
    assert_eq!(
        report
            .checkpoints
            .iter()
            .filter(|row| row["step"] == "item-completed")
            .count(),
        5
    );
    assert!(result.get("session_id").is_none());
}

#[test]
fn grok_driver_finds_a_per_user_install_and_keeps_the_child_path_strict() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_finds_a_per_user_install_and_keeps_the_child_path_strict",
    ) {
        return;
    }
    let (_temp, root) = root();
    fake(&root);
    let bin = root.join("local/bin");
    fs::create_dir_all(&bin).unwrap();
    write_mode(
        &bin.join("grok"),
        format!(
            "#!/bin/sh\nprintf '%s' \"$PATH\" > child-path\nexec '{}' \"$@\"\n",
            root.join("fake-grok").display()
        )
        .as_bytes(),
        0o755,
    );
    let search = format!("{}:/usr/bin:/bin", bin.display());
    let driver = driver_finding(&root, PIN, "high", 8, ("PATH", search));
    let report = run(driver, &root, None);
    assert!(
        matches!(&report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("child-path")).unwrap(),
        "/usr/bin:/bin"
    );
}

#[test]
fn grok_turn_omits_zero_counters_and_validates_under_v9() {
    if !in_its_own_engine("grok_driver::grok_turn_omits_zero_counters_and_validates_under_v9") {
        return;
    }
    let (_temp, root) = root();
    fake(&root);
    let recorded = recording("seat-hook-gate.ndjson");
    let mut lines: Vec<&str> = recorded.lines().collect();
    let last = lines.pop().unwrap();
    let mut result_row: Value = serde_json::from_str(last).unwrap();
    result_row["usage"]["cacheReadTokens"] = json!(0);
    result_row["usage"]["cacheWriteTokens"] = json!(0);
    result_row["usage"]["reasoningTokens"] = json!(0);
    let mut stream = lines.join("\n");
    stream.push('\n');
    stream.push_str(&result_row.to_string());
    stream.push('\n');
    fs::write(root.join("stream.ndjson"), stream).unwrap();

    let report = succeeded(&root, "high");
    let result = success_result(&report);
    assert_eq!(result["result"], "complete");
    assert_eq!(result["input_tokens"], 14816);
    assert_eq!(result["output_tokens"], 945);
    assert_eq!(result.get("cache_read_tokens"), None);
    assert_eq!(result.get("cache_write_tokens"), None);
    assert_eq!(result.get("reasoning_output_tokens"), None);
    assert!(!report.checkpoints.is_empty());
    assert!(report
        .checkpoints
        .iter()
        .any(|row| row["step"] == "item-completed" && row["turn"] == 1));
    for checkpoint in &report.checkpoints {
        crate::driver_dispatch::assert_v10_checkpoint(checkpoint);
    }
    crate::driver_dispatch::assert_v10_result(result);
}

#[test]
fn grok_driver_refuses_a_substitute_or_unfinished_stream_despite_written_result() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_refuses_a_substitute_or_unfinished_stream_despite_written_result",
    ) {
        return;
    }
    for (stream, served, error) in [
        (
            "seat-hook-gate.ndjson",
            "grok-4.6-build",
            "served model 'grok-4.6-build', expected 'grok-4.7-build'",
        ),
        (
            "l1-perm-default.ndjson",
            "grok-4.7-build",
            "last row: tool_call/completed",
        ),
    ] {
        let (_temp, root) = root();
        fake(&root);
        fs::write(root.join("stream.ndjson"), recording(stream)).unwrap();
        fs::write(root.join("served"), served).unwrap();
        let report = run(driver(&root, PIN, "high", 8), &root, None);
        assert!(root.join("result.json").is_file(), "{report:?}");
        assert!(
            matches!(&report.outcome, AttemptOutcome::Indeterminate { .. }),
            "{report:?}"
        );
        assert!(report.accepted && report.refusal.is_none(), "{report:?}");
        assert!(report.stderr.contains(error), "{report:?}");
    }
}

#[test]
fn grok_driver_refuses_an_invalid_effort_and_another_measured_major_before_the_turn() {
    if !in_its_own_engine("grok_driver::grok_driver_refuses_an_invalid_effort_and_another_measured_major_before_the_turn") {
        return;
    }
    let (_temp, root) = root();
    fake(&root);
    fs::write(root.join("version"), "grok 2.0.0").unwrap();
    let sealed = SealedServing {
        dialect: SealedDialect::default(),
        pins: Vec::new(),
        spec: None,
        isolation: SealedIsolation {
            servers: SealedServers::Empty,
            cold: SealedAssessment::Measured,
            replacement: SealedAssessment::Measured,
            resume: BTreeMap::new(),
            fence: SealedFence::Standing,
            measured_versions: vec!["1.0.106".into()],
        },
    }
    .value();
    for (pin, effort, version_runs, expected) in [
        (
            "grok-4.5",
            "xhigh",
            false,
            "seat 'work': grok seat refuses effort 'xhigh' for model 'grok-4.5'",
        ),
        (
            PIN,
            "max",
            false,
            "seat 'work': grok seat refuses effort 'max' for model 'grok-4.7'",
        ),
        (
            PIN,
            "high",
            true,
            "version 2.0.0 differs from measured 1.0.106",
        ),
    ] {
        let report = run(driver(&root, pin, effort, 8), &root, Some(sealed.clone()));
        assert!(
            matches!(&report.outcome, AttemptOutcome::Failed { error } if error.contains(expected)),
            "{report:?}"
        );
        assert_eq!(root.join("version-checked").exists(), version_runs);
        assert!(!root.join("hook-allowed.json").exists(), "{report:?}");
    }
}

#[test]
fn grok_driver_gate_answers_deny_for_unreadable_and_unknown_inputs() {
    use std::io::Write;
    let argv = crate::built_argv!(["driver", "grok", "--", "--gate", "ls"]);
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for (payload, expected_reason) in [
        ("", "brokkr gate: unreadable hook event"),
        ("{not json", "brokkr gate: unreadable hook event"),
        (
            r#"{"toolName":"web_search","toolInput":{"query":"x"},"toolInputTruncated":false,"permissionMode":"bypassPermissions"}"#,
            "brokkr gate: tool 'web_search' is not admitted",
        ),
        (
            r#"{"toolName":"glob","toolInput":{"pattern":"fn"},"toolInputTruncated":false,"permissionMode":"bypassPermissions"}"#,
            "brokkr gate: tool 'glob' is not admitted",
        ),
    ] {
        let mut proc = cmd.spawn().unwrap();
        proc.stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        let out = proc.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{payload}: {out:?}");
        let hook = &serde_json::from_slice::<Value>(&out.stdout).unwrap()["hookSpecificOutput"];
        assert_eq!(hook["permissionDecision"], "deny", "{payload}");
        assert_eq!(
            hook["permissionDecisionReason"], expected_reason,
            "{payload}"
        );
    }
}

#[test]
fn grok_driver_delivers_typed_provider_refusals_for_fallback() {
    if !in_its_own_engine("grok_driver::grok_driver_delivers_typed_provider_refusals_for_fallback")
    {
        return;
    }
    let rec_403 = recording("ctx-extraction-prompt-refused-403.ndjson");
    let rec_403_err = recording("ctx-extraction-prompt-refused-403.stderr");
    let cases = [
        (
            rec_403.clone(),
            Some(rec_403_err.clone()),
            Some("1"),
            brokkr_protocol::RefusalClass::Other,
            Some(403),
            "permission-denied",
        ),
        (
            rec_403.replace("403", "429"),
            Some(rec_403_err.replace("403", "429")),
            Some("1"),
            brokkr_protocol::RefusalClass::RateLimit,
            Some(429),
            "status 429",
        ),
        (
            rec_403.replace("403", "500"),
            Some(rec_403_err.replace("403", "500")),
            Some("1"),
            brokkr_protocol::RefusalClass::Other,
            Some(500),
            "status 500",
        ),
        (
            String::new(),
            Some(rec_403_err.clone()),
            Some("1"),
            brokkr_protocol::RefusalClass::Other,
            Some(403),
            "permission-denied",
        ),
        (
            String::new(),
            Some(rec_403_err.replace("403", "429")),
            Some("1"),
            brokkr_protocol::RefusalClass::RateLimit,
            Some(429),
            "status 429",
        ),
        (
            String::new(),
            Some(rec_403_err.replace("403", "500")),
            Some("1"),
            brokkr_protocol::RefusalClass::Other,
            Some(500),
            "status 500",
        ),
        (
            rec_403,
            None,
            None,
            brokkr_protocol::RefusalClass::Other,
            Some(403),
            "permission-denied",
        ),
    ];
    for (stream, stderr, exit, class, status, snippet) in cases {
        let (_temp, root) = root();
        fake(&root);
        fs::write(root.join("skip-result"), "").unwrap();
        fs::write(root.join("stream.ndjson"), stream).unwrap();
        if let Some(err) = stderr {
            fs::write(root.join("child-stderr"), err).unwrap();
        }
        if let Some(code) = exit {
            fs::write(root.join("child-exit"), code).unwrap();
        }
        let report = run(driver(&root, PIN, "high", 8), &root, None);
        assert!(
            matches!(report.outcome, AttemptOutcome::Failed { .. }),
            "{report:?}"
        );
        assert!(
            !report.accepted && report.checkpoints.is_empty(),
            "{report:?}"
        );
        let refusal = report.refusal.expect("typed provider refusal");
        assert_eq!((refusal.class(), refusal.status()), (class, status));
        assert!(refusal.words().contains(snippet), "{refusal:?}");
    }
}

#[cfg(target_os = "linux")]
use crate::driver_tree::End;

#[cfg(target_os = "linux")]
fn kill_after_child_reports(root: &Path, driver: rustix::process::Pid) {
    use rustix::process::{kill_process, Signal};
    let limit = std::time::Instant::now() + Duration::from_secs(5);
    while !fs::metadata(root.join("child.pid")).is_ok_and(|entry| entry.len() > 0) {
        assert!(
            std::time::Instant::now() < limit,
            "fake grok did not start its detached child"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    kill_process(driver, Signal::KILL).unwrap();
}

#[cfg(target_os = "linux")]
fn check_cleanup(end: End) {
    use rustix::process::Pid;

    let (_temp, root) = root();
    fake(&root);
    let deadline = end.stage(&root);
    let driver = driver(&root, PIN, "high", deadline);
    let leader = Pid::from_raw(i32::try_from(driver.group()).unwrap()).unwrap();
    let report = std::thread::scope(|scope| {
        if end == End::Kill {
            scope.spawn(|| kill_after_child_reports(&root, leader));
        }
        run(driver, &root, None)
    });
    end.assert_cleanup(&root, &report);
}

#[cfg(target_os = "linux")]
#[test]
fn grok_driver_reaps_setsid_children_on_end_kill_and_deadline() {
    if in_its_own_engine("grok_driver::grok_driver_reaps_setsid_children_on_end_kill_and_deadline")
    {
        for end in [End::Complete, End::Kill, End::Deadline] {
            check_cleanup(end);
        }
    }
}

#[test]
fn grok_driver_marks_worked_turn_post_session_and_launch_errors_pre_session() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_marks_worked_turn_post_session_and_launch_errors_pre_session",
    ) {
        return;
    }
    let seat_cut = recording("seat-hook-gate.ndjson")
        .lines()
        .take(12)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    // E1 (l1-max-turns-1 omits stdout) and P4 (seat-shaped completed shell call then exit 1)
    // both stay post-session after work with checkpoints kept.
    for (stream, expected_stderr, expected_step) in [
        (recording("l1-max-turns-1.ndjson"), None, "item-started"),
        (seat_cut, Some("Error: max turns reached"), "item-completed"),
    ] {
        let (_temp, work) = root();
        fake(&work);
        fs::write(work.join("skip-result"), "").unwrap();
        fs::write(work.join("stream.ndjson"), stream).unwrap();
        fs::write(
            work.join("child-stderr"),
            recording("l1-max-turns-1.stderr"),
        )
        .unwrap();
        fs::write(work.join("child-exit"), "1").unwrap();
        let report = run(driver(&work, PIN, "high", 8), &work, None);
        assert!(
            matches!(&report.outcome, AttemptOutcome::Indeterminate { .. }),
            "{report:?}"
        );
        if let Some(snippet) = expected_stderr {
            assert!(report.stderr.contains(snippet), "{report:?}");
        }
        assert!(report.accepted, "{report:?}");
        assert!(report.refusal.is_none(), "{report:?}");
        assert!(
            report
                .checkpoints
                .iter()
                .any(|row| row["step"] == expected_step && row["tool"] == "run_terminal_command"),
            "{report:?}"
        );
    }

    // P4: l1-err-* had no model output: pre-session refusal, not accepted, no checkpoints.
    for (label, exit_code, snippet) in [
        ("l1-err-unknown-model", "1", "unknown model id"),
        ("l1-err-no-credential", "1", "Not signed in"),
    ] {
        assert_recorded_pre_session(label, exit_code, snippet);
    }
}

fn run_case(
    stream: &str,
    stderr: Option<&str>,
    marker: Option<(&str, &str)>,
    skip_result: bool,
) -> AttemptReport {
    let (_temp, dir) = root();
    fake(&dir);
    if skip_result {
        fs::write(dir.join("skip-result"), "").unwrap();
    }
    fs::write(dir.join("stream.ndjson"), stream).unwrap();
    if let Some(err) = stderr {
        fs::write(dir.join("child-stderr"), err).unwrap();
    }
    if let Some((name, val)) = marker {
        fs::write(dir.join(name), val).unwrap();
    }
    run(driver(&dir, PIN, "high", 8), &dir, None)
}

fn assert_parked_case(report: &AttemptReport, expected: &str) {
    assert!(
        matches!(&report.outcome, AttemptOutcome::Indeterminate { .. }),
        "{expected}: {report:?}"
    );
    assert!(report.refusal.is_none(), "{expected}: {report:?}");
    assert!(report.stderr.contains(expected), "{expected}: {report:?}");
}

fn assert_recorded_pre_session(label: &str, exit_code: &str, snippet: &str) {
    let stream = recording(&format!("{label}.ndjson"));
    let stderr = recording(&format!("{label}.stderr"));
    let report = run_case(
        &stream,
        Some(&stderr),
        Some(("child-exit", exit_code)),
        true,
    );
    assert!(
        matches!(report.outcome, AttemptOutcome::Failed { .. }),
        "{label}: {report:?}"
    );
    assert!(
        !report.accepted && report.checkpoints.is_empty(),
        "{label}: {report:?}"
    );
    let refusal = report.refusal.expect("pre-session refusal");
    assert!(refusal.words().contains(snippet), "{label}: {refusal:?}");
}

#[test]
fn grok_driver_parks_signalled_launch_and_cut_thinking_turn() {
    if !in_its_own_engine("grok_driver::grok_driver_parks_signalled_launch_and_cut_thinking_turn") {
        return;
    }
    let raw = recording("l1-prompt-stdin-and-arg.ndjson");
    let cut: Vec<&str> = raw
        .lines()
        .take_while(|line| !line.contains(r#""type":"assistant""#))
        .collect();
    let signalled = run_case(
        &recording("l1-err-unknown-model.ndjson"),
        Some(&recording("l1-err-unknown-model.stderr")),
        Some(("child-signal", "")),
        true,
    );
    assert_parked_case(&signalled, "ended by a signal");

    let cut_turn = run_case(
        &format!("{}\n", cut.join("\n")),
        None,
        Some(("child-exit", "1")),
        true,
    );
    assert_parked_case(&cut_turn, "thinking/completed");
}

#[test]
fn grok_driver_parks_bare_nonzero_exits_and_preserves_provider_refusal() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_parks_bare_nonzero_exits_and_preserves_provider_refusal",
    ) {
        return;
    }
    let init = recording("t1.ndjson").lines().next().unwrap().to_owned();
    let ok_result = recording("t1.ndjson").lines().last().unwrap().to_owned();
    let rec_429 = recording("ctx-extraction-prompt-refused-403.ndjson").replace("403", "429");

    // M1 & N1: bare exit 1 with empty stdout+stderr, only system/init, or a marker outside the
    // recorded first-line shape parks as lost.
    for (stream, stderr, expected) in [
        (String::new(), None, "no stderr"),
        (format!("{init}\n"), None, "system/init"),
        (
            String::new(),
            Some("warning: startup\nError: Not signed in.\n"),
            "warning: startup",
        ),
        (String::new(), Some("Not signed in.\n"), "Not signed in."),
        (
            String::new(),
            Some("thread 'main' panicked at 'status 500'\n"),
            "status 500",
        ),
        (
            String::new(),
            Some("warning: config: retry {\"http_status\": 503}\n"),
            "http_status",
        ),
        (
            format!("{init}\n"),
            Some("warning: help mentions API error (status 429)\n"),
            "status 429",
        ),
    ] {
        let report = run_case(&stream, stderr, Some(("child-exit", "1")), true);
        assert_parked_case(&report, expected);
    }

    // M1: all recorded l1-err-* stay pre-session refusals.
    for (label, exit_code, snippet) in [
        ("l1-err-bad-flag", "2", "unexpected argument"),
        ("l1-err-bad-format", "2", "invalid value"),
        ("l1-err-corrupt-credential", "1", "Not signed in"),
        ("l1-err-no-credential", "1", "Not signed in"),
        ("l1-err-unknown-model", "1", "unknown model id"),
        ("l1-err-unknown-model-json", "1", "unknown model id"),
    ] {
        assert_recorded_pre_session(label, exit_code, snippet);
    }

    // M4: 429 error row followed by plain error row on exit 1 stays typed RateLimit 429.
    let m4_stream = format!(
        "{}\n{{\"type\":\"error\",\"message\":\"stream closed\",\"cwd\":\"/tmp\"}}\n",
        rec_429.trim()
    );
    let m4 = run_case(&m4_stream, None, Some(("child-exit", "1")), true);
    assert!(
        matches!(m4.outcome, AttemptOutcome::Failed { .. }),
        "{m4:?}"
    );
    let refusal = m4.refusal.expect("typed 429 refusal");
    assert_eq!(
        (refusal.class(), refusal.status()),
        (brokkr_protocol::RefusalClass::RateLimit, Some(429))
    );

    // M5: 429 error row followed by success result on exit 0 never answers.
    let m5 = run_case(
        &format!("{}\n{ok_result}\n", rec_429.trim()),
        None,
        None,
        false,
    );
    assert_parked_case(&m5, "status 429");

    // R3: counterless success result row followed by recorded error row on exit 1 parks as lost.
    let mut counterless: Value = serde_json::from_str(&ok_result).unwrap();
    counterless["usage"]["outputTokens"] = serde_json::json!(0);
    let r3 = run_case(
        &format!("{init}\n{counterless}\n{}\n", rec_429.trim()),
        None,
        Some(("child-exit", "1")),
        true,
    );
    assert_parked_case(&r3, "status 429");
}

#[test]
fn grok_driver_parks_delivered_refusal_and_refuses_session_switch() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_parks_delivered_refusal_and_refuses_session_switch",
    ) {
        return;
    }
    // B2: recorded 403 error row, exit 0, delivered result file -> parks as lost, not pre-session.
    let rec_403 = recording("ctx-extraction-prompt-refused-403.ndjson");
    let delivered = run_case(&rec_403, None, None, false);
    assert_parked_case(&delivered, "permission-denied");

    // B2: same stream, exit 0, no result file -> stays pre-session refusal.
    let absent = run_case(&rec_403, None, None, true);
    assert!(
        matches!(absent.outcome, AttemptOutcome::Failed { .. }),
        "{absent:?}"
    );
    assert!(
        !absent.accepted && absent.checkpoints.is_empty(),
        "{absent:?}"
    );
    assert_eq!(absent.refusal.as_ref().and_then(|r| r.status()), Some(403));

    // B3: init/assistant on session A and result on session B -> refused.
    let t1 = recording("t1.ndjson");
    let mut lines: Vec<String> = t1.lines().map(str::to_owned).collect();
    let mut switched: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    switched["session_id"] = json!(SESSION);
    *lines.last_mut().unwrap() = switched.to_string();
    let switched_stream = format!("{}\n", lines.join("\n"));
    let b3 = run_case(&switched_stream, None, None, false);
    assert_parked_case(&b3, "changed session id");

    // D1: recorded 403 error row with an unrecorded extra field parks as lost even with exit 1.
    let mut rec_403_extra: Value = serde_json::from_str(rec_403.trim()).unwrap();
    rec_403_extra["unexpected"] = json!(true);
    let d1 = run_case(
        &format!("{rec_403_extra}\n"),
        None,
        Some(("child-exit", "1")),
        true,
    );
    assert_parked_case(&d1, "has unexpected key 'unexpected'");

    // D2: search_tool start refuses at that row with no checkpoint, even on exit 1.
    let iso = recording("iso-08-engine-agent-call.ndjson");
    let search_start = iso
        .lines()
        .find(|l| l.contains("\"search_tool\"") && l.contains("\"started\""))
        .unwrap();
    let d2 = run_case(
        &format!("{search_start}\n"),
        None,
        Some(("child-exit", "1")),
        true,
    );
    assert_parked_case(&d2, "unadmitted tool 'search_tool'");
    assert!(d2.checkpoints.is_empty(), "{d2:?}");
}

fn stage_boxed_fixture(root: &Path, events: &str, tool_defs: &str) {
    fs::create_dir(root.join(".grok")).unwrap();
    fs::write(root.join(".grok/auth.json"), "{}").unwrap();
    fs::write(root.join("charter.md"), "Use the boxed hands fixture.").unwrap();
    fs::create_dir(root.join("artifacts")).unwrap();
    fs::write(root.join("events.jsonl"), events).unwrap();
    fs::write(root.join("tool_definitions.json"), tool_defs).unwrap();
    let stream = [
        format!(r#"{{"type":"system","subtype":"init","apiKeySource":"login","cwd":"/work","session_id":"{SESSION}","model":"{PIN}","permissionMode":"default"}}"#),
        format!(r#"{{"type":"tool_call","subtype":"started","call_id":"call-s","tool_call":{{"function":{{"name":"search_tool","arguments":"{{\"query\":\"brokkr workspace\"}}"}},"startedAtMs":"1"}},"session_id":"{SESSION}","timestamp_ms":1}}"#),
        format!(r#"{{"type":"tool_call","subtype":"completed","call_id":"call-s","tool_call":{{"function":{{"name":"search_tool","arguments":"{{\"query\":\"brokkr workspace\"}}","result":{{"success":{{"type":"SearchTool","result_count":1,"content":"[]"}}}}}},"startedAtMs":"1","completedAtMs":"2"}},"session_id":"{SESSION}","timestamp_ms":2}}"#),
        format!(r#"{{"type":"tool_call","subtype":"started","call_id":"call-u","tool_call":{{"function":{{"name":"use_tool","arguments":"{{\"tool_name\":\"brokkr__workspace\",\"tool_input\":{{\"command\":\"echo ok\"}}}}"}},"startedAtMs":"3"}},"session_id":"{SESSION}","timestamp_ms":3}}"#),
        format!(r#"{{"type":"tool_call","subtype":"completed","call_id":"call-u","tool_call":{{"function":{{"name":"use_tool","arguments":"{{\"tool_name\":\"brokkr__workspace\",\"tool_input\":{{\"command\":\"echo ok\"}}}}","result":{{"success":{{"type":"MCP","tool_name":"workspace","server_name":"brokkr","output":{{"OkayOutput":"ok"}}}}}}}},"startedAtMs":"3","completedAtMs":"4"}},"session_id":"{SESSION}","timestamp_ms":4}}"#),
        format!(r#"{{"type":"result","subtype":"success","duration_ms":10,"duration_api_ms":10,"is_error":false,"result":"boxed ok","session_id":"{SESSION}","request_id":"req-1","usage":{{"inputTokens":12,"outputTokens":4,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}}}"#),
    ]
    .join("\n")
        + "\n";
    fs::write(root.join("stream.ndjson"), stream).unwrap();
    write_mode(
        &root.join("fake-grok"),
        format!(
            r#"#!/bin/sh
set -eu
[ -L "$HOME/.grok/auth.json" ]
[ ! -e "$HOME/.grok/config.toml" ]
if [ "$1" = --version ]; then
    printf 'grok 1.0.106\n'
    exit 0
fi
agent=""
tools=""
allow=""
prompt=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --always-approve) exit 11 ;;
        --prompt-file) prompt="$2"; shift 2 ;;
        --agent) agent="$2"; shift 2 ;;
        --tools) tools="$2"; shift 2 ;;
        --allow) allow="$2"; shift 2 ;;
        *) shift ;;
    esac
done
[ "$tools" = "search_tool,use_tool" ]
[ "$allow" = "MCPTool(brokkr__*)" ]
grep -q 'brokkr__workspace' "$prompt"
grep -q 'search_tool' "$prompt"
grep -q 'use_tool' "$prompt"
grep -q 'name: brokkr' "$agent"
grep -q '"hands","serve"' "$agent"
session="$HOME/.grok/sessions/work/{SESSION}"
mkdir -p "$session"
cp events.jsonl "$session/events.jsonl"
cp tool_definitions.json "$session/tool_definitions.json"
printf '%s\n' '{{"type":"assistant","content":"boxed ok","model_id":"grok-4.7-build","model_fingerprint":"fp","reasoning_effort":"high","tool_calls":[{{"id":"call-s","name":"search_tool","arguments":"{{\"query\":\"brokkr workspace\"}}"}},{{"id":"call-u","name":"use_tool","arguments":"{{\"tool_name\":\"brokkr__workspace\",\"tool_input\":{{\"command\":\"echo ok\"}}}}"}}]}}' > "$session/chat_history.jsonl"
printf '{{"result":"complete"}}' > result.json
cat stream.ndjson
"#
        )
        .as_bytes(),
        0o755,
    );
}

fn run_boxed_case(events: &str, tool_defs: &str) -> AttemptReport {
    let (_temp, root) = root();
    let root = root.as_path();
    stage_boxed_fixture(root, events, tool_defs);
    let argv = crate::built_argv!([
        "driver",
        "grok",
        "--",
        "-m",
        PIN,
        "--reasoning-effort",
        "high"
    ]);
    let driver = DriverProcess::spawn(
        &argv,
        root,
        Some(Duration::from_secs(30)),
        &SpawnEnv::InheritWith(BTreeMap::from([
            (
                "BROKKR_GROK_BIN".into(),
                root.join("fake-grok").to_string_lossy().into_owned(),
            ),
            ("HOME".into(), root.to_string_lossy().into_owned()),
        ])),
    )
    .unwrap();
    let mut sealed = SealedServing {
        dialect: SealedDialect::default(),
        pins: Vec::new(),
        spec: Some(HandsSpec::default()),
        isolation: SealedIsolation {
            servers: SealedServers::Hands,
            cold: SealedAssessment::Measured,
            replacement: SealedAssessment::Measured,
            resume: BTreeMap::new(),
            fence: SealedFence::Standing,
            measured_versions: Vec::new(),
        },
    };
    sealed.dialect.stands = Some(SealedBoundary::Namespace);
    let mut input = json!({
        "feature": "grok boxed test turn",
        "phase": "work",
        "workdir": root,
        "result_path": root.join("result.json"),
        "allowed_results": ["complete"],
        "scratch_dir": root.join("scratch"),
        "role_path": root.join("charter.md"),
        "hands": "boxed",
    });
    input[ARTIFACT_ROOT] = json!(root.join("artifacts"));
    input[SERVING_INPUTS] = sealed.value();
    driver.run_attempt("test", "effect", "attempt", "work", input, |_| {})
}

#[test]
fn grok_driver_runs_boxed_hands_and_refuses_mcp_failure_or_extra_tools() {
    if !in_its_own_engine(
        "grok_driver::grok_driver_runs_boxed_hands_and_refuses_mcp_failure_or_extra_tools",
    ) {
        return;
    }
    let clean_events = recording("session-store-l3-hands-only/events.jsonl")
        .replace("engine_sentinel", "brokkr")
        .replace("sentinel_ping", "workspace");
    let two_tools = recording("session-store-l3-hands-only/tool_definitions.json");

    let ok = run_boxed_case(&clean_events, &two_tools);
    let result = success_result(&ok);
    assert_eq!(result["result"], "complete");
    assert_eq!(result["model"], "grok-4.7-build");

    let failed_events = [
        r#"{"type":"mcp_config_resolved","servers":[{"name":"brokkr","transport":"stdio"}]}"#,
        r#"{"type":"mcp_server_failed","server_name":"brokkr","error_type":"spawn_failed"}"#,
        r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":0,"failed":1,"auth_required":0,"failed_servers":["brokkr"]}"#,
    ]
    .join("\n")
        + "\n";
    let mcp_fail = run_boxed_case(&failed_events, &two_tools);
    assert_parked_case(&mcp_fail, "failed to start");

    let three_tools = r#"[{"type":"function","function":{"name":"search_tool"}},{"type":"function","function":{"name":"use_tool"}},{"type":"function","function":{"name":"read_file"}}]"#;
    let extra_tools = run_boxed_case(&clean_events, three_tools);
    assert_parked_case(&extra_tools, "must be exactly [search_tool, use_tool]");
}

#[test]
fn grok_driver_transcript_discovery_reads_kept_chat_history_and_refuses_symlinks_or_ambiguity() {
    use brokkr_core::seat::{GROK_TRANSCRIPT_FILE, GROK_TRANSCRIPT_KIND};
    use brokkr_view::transcript::{LegacyProvenance, TranscriptKind, Unavailable};
    use brokkr_view::{Subject, Transcript};

    let (_temp, root) = root();
    let home = root.join("grok-home");
    let uuid = "0193f5a0-0000-7000-8000-00000000b002";
    let subject = Subject {
        key: "work".into(),
        run: "recorded-grok".into(),
        reference: Some(Transcript {
            kind: GROK_TRANSCRIPT_KIND.to_string(),
            locator: uuid.to_string(),
            home: home.to_string_lossy().into_owned(),
        }),
        provenance: LegacyProvenance::Other,
        legacy_id: None,
        tab: 0,
        realm: None,
        working: false,
    };

    // Absent home, home without .grok, and .grok without sessions -> NotFound
    assert_eq!(
        brokkr_cli::read_local(&subject, None).unavailable,
        Some(Unavailable::NotFound)
    );
    fs::create_dir_all(&home).unwrap();
    assert_eq!(
        brokkr_cli::read_local(&subject, None).unavailable,
        Some(Unavailable::NotFound)
    );
    fs::create_dir_all(home.join(".grok")).unwrap();
    assert_eq!(
        brokkr_cli::read_local(&subject, None).unavailable,
        Some(Unavailable::NotFound)
    );

    let sessions = home.join(".grok/sessions");
    let session_dir = sessions.join("%2Fwork").join(uuid);
    fs::create_dir_all(&session_dir).unwrap();
    // Sibling workspace without this uuid and sibling SQLite file must be ignored safely.
    fs::create_dir_all(sessions.join("%2Fempty-other")).unwrap();
    fs::write(sessions.join("session_search.sqlite"), b"sqlite").unwrap();
    let history_bytes = recording("session-store-l2-colour/chat_history.jsonl");
    fs::write(session_dir.join(GROK_TRANSCRIPT_FILE), &history_bytes).unwrap();

    let read = brokkr_cli::read_local(&subject, None);
    assert_eq!(read.kind, Some(TranscriptKind::GrokSession));
    assert_eq!(read.unavailable, None);
    assert_eq!(read.turns.len(), 6);
    assert_eq!(read.turns[5].blocks[1].text, "Teal.");

    // Duplicate session in a second workspace directory refuses as AmbiguousSource.
    let second_dir = sessions.join("%2Fother").join(uuid);
    fs::create_dir_all(&second_dir).unwrap();
    fs::write(second_dir.join(GROK_TRANSCRIPT_FILE), &history_bytes).unwrap();
    let ambiguous = brokkr_cli::read_local(&subject, None);
    assert_eq!(ambiguous.unavailable, Some(Unavailable::AmbiguousSource));
    fs::remove_dir_all(sessions.join("%2Fother")).unwrap();

    // Symlinked chat_history.jsonl refuses as UnsafePath.
    let outside = root.join("outside.jsonl");
    fs::write(&outside, &history_bytes).unwrap();
    fs::remove_file(session_dir.join(GROK_TRANSCRIPT_FILE)).unwrap();
    std::os::unix::fs::symlink(&outside, session_dir.join(GROK_TRANSCRIPT_FILE)).unwrap();
    let symlinked = brokkr_cli::read_local(&subject, None);
    assert_eq!(symlinked.unavailable, Some(Unavailable::UnsafePath));
}
