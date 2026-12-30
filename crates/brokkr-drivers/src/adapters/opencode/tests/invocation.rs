use std::collections::BTreeMap;
use std::fs;
use std::io::{self, empty};
use std::path::Path;

use super::*;
use crate::adapter_data::AdapterKind;
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::stderr::{capture_reader, capture_reader_ready, WaitReady};
use crate::adapters::tests::{binding, executable};
use crate::adapters::HarnessCommandRefusal;
use crate::drivers::opencode::OpencodeDriver;
use crate::drivers::{DriverError, DriverRun, HarnessDriver, SeatArgv};
use crate::hands::SERVER_NAME;

pub(super) fn with_context<T>(
    root: &Path,
    bin: &Path,
    prompt: &str,
    run: impl FnOnce(LaunchContext<'_>) -> T,
) -> T {
    let input = json!({"scratch_dir": root.join("scratch")});
    let extra = ["-m", QWEN, "--variant", "high"].map(str::to_string);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    run(LaunchContext {
        services: crate::DriverServices::default(),
        bin: bin.to_str().unwrap(),
        seat: &seat,
        prompt,
        workdir: root.to_str().unwrap(),
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    })
}

fn invoke_at(root: &Path, bin: &Path, prompt: &str) -> Result<Invocation, TurnError> {
    with_context(root, bin, prompt, |ctx| {
        let plan = Plan::build(&ctx, &root.join("managed"))?;
        invoke(plan, &ctx, None, None, &mut |_| {})
    })
}

fn run_stream(rows: &str, body: &str) -> Result<Invocation, TurnError> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fake = executable(
        root,
        "fake-opencode",
        &format!("#!/bin/sh\nset -eu\n{body}\n"),
    );
    with_context(root, &fake, "Reply READY", |ctx| {
        let plan = Plan::build(&ctx, &root.join("managed"))?;
        let rows = rows
            .lines()
            .map(|line| {
                if let Ok(mut row) = serde_json::from_str::<Value>(line) {
                    row["sessionID"] = json!(plan.session);
                    row.to_string()
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(root.join("stream.ndjson"), rows).unwrap();
        fs::write(
            root.join("export.json"),
            exported().replace(SESSION, &plan.session),
        )
        .unwrap();
        invoke(plan, &ctx, None, None, &mut |_| {})
    })
}

#[test]
fn opencode_records_a_decline_if_the_late_launch_check_refuses() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bin = root.join("unused-opencode");
    with_context(root, &bin, "", |mut ctx| {
        ctx.session = Some("previous");
        let managed = root.join("opencode.json");
        let plan = Plan::build(&ctx, root).unwrap();
        fs::write(&managed, "{}").unwrap();
        let (outcome, rows) = invoke_collecting(plan, &ctx);
        assert!(
            matches!(outcome, Err(TurnError::Launch(LaunchError::Managed(path))) if path == managed)
        );
        assert_eq!(
            rows,
            [
                json!({"step":"harness-started","harness":"opencode","launch":"cold","resume_refusal":"unsupported-resume"})
            ]
        );
    });
}

#[test]
fn opencode_publishes_an_addressless_decline_with_none_bound() {
    let (outcome, rows) = cold_decline_with_secret("none");
    assert!(matches!(outcome, Err(TurnError::Row)));
    assert_eq!(
        rows,
        [
            json!({"step":"harness-started","harness":"opencode","launch":"cold","resume_refusal":"unsupported-resume"})
        ]
    );
}

#[test]
fn opencode_refuses_to_publish_a_masked_cold_decline() {
    let (outcome, rows) = cold_decline_with_secret("unsupported-resume");
    assert!(matches!(outcome, Err(TurnError::MaskedAddress)));
    assert!(rows.is_empty());
}

fn invoke_collecting(
    plan: Plan,
    ctx: &LaunchContext<'_>,
) -> (Result<Invocation, TurnError>, Vec<Value>) {
    let mut rows = Vec::new();
    let outcome = invoke(plan, ctx, None, None, &mut |event| {
        rows.push(event.row.clone())
    });
    (outcome, rows)
}

fn cold_decline_with_secret(secret: &str) -> (Result<Invocation, TurnError>, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fake = executable(root, "bad-stream", "#!/bin/sh\nprintf 'invalid JSON\\n'\n");
    with_context(root, &fake, "", |ctx| {
        let bindings = [binding("REFUSAL", secret)];
        let ctx = LaunchContext {
            session: Some(SESSION),
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
            ..ctx.clone()
        };
        let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        invoke_collecting(plan, &ctx)
    })
}

#[test]
fn opencode_pre_session_refusals_keep_their_class_and_mask() {
    let rate_limited = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": {"type": "provider.auth", "message": "refused", "status": 429}
    });
    for (rows, class, status, words) in [
        (
            rate_limited.to_string(),
            RefusalClass::RateLimit,
            Some(429),
            "opencode reported provider.auth (HTTP 429)",
        ),
        (
            record!("no-key-named", "ndjson").into(),
            RefusalClass::Other,
            None,
            "opencode reported provider.no-route: model 'alibaba-token-plan/qwen4-max' is unavailable or ALIBABA_TOKEN_PLAN_API_KEY is unset",
        ),
    ] {
        let invocation = run_stream(&rows, "cat stream.ndjson").unwrap();
        assert_eq!(invocation.exit_code, 1);
        assert_eq!(invocation.answer, None);
        let refusal = invocation.refusal.unwrap();
        assert_eq!(refusal.class(), class);
        assert_eq!(refusal.status(), status);
        assert_eq!(refusal.words(), words);
    }

    let bindings = [binding("EXAMPLE_KEY", "APIError")];
    let invocation = refused_row(
        TurnError::Provider {
            name: "APIError".into(),
            status: Some(401),
        },
        false,
        &bindings,
    )
    .unwrap();
    assert_eq!(
        invocation.refusal.unwrap().words(),
        "opencode reported [secret:EXAMPLE_KEY] (HTTP 401)"
    );
}

#[test]
fn opencode_rejects_bad_rows_and_provider_errors_after_work() {
    assert!(matches!(
        run_stream("invalid JSON", "cat stream.ndjson"),
        Err(TurnError::Row)
    ));
    let started = stream().lines().next().unwrap();
    let provider_error = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": {"type": "provider.auth", "message": "refused", "status": 429}
    });
    let rows = format!("{started}\n{provider_error}");
    assert!(matches!(
        run_stream(&rows, "cat stream.ndjson"),
        Err(TurnError::Provider {
            status: Some(429),
            ..
        })
    ));
    let unavailable = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": {"type": "provider.no-route", "message": "Model unavailable"}
    });
    let rows = format!("{started}\n{unavailable}");
    assert!(matches!(
        run_stream(&rows, "cat stream.ndjson"),
        Err(TurnError::Unavailable { model, .. }) if model == QWEN
    ));
}

#[test]
fn opencode_launch_and_export_failures_cannot_answer() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        invoke_at(dir.path(), &dir.path().join("missing-opencode"), ""),
        Err(TurnError::Spawn(Unstarted::Spawn(error))) if error.kind() == io::ErrorKind::NotFound
    ));

    let closed = executable(dir.path(), "closed-stdin", "#!/bin/sh\nexec 0<&-\n");
    assert!(matches!(
        invoke_at(dir.path(), &closed, &"P".repeat(262_144)),
        Err(TurnError::Conclude(ConcludeError::Unstarted(Unstarted::Prompt(error))))
            if error.kind() == io::ErrorKind::BrokenPipe
    ));

    let invocation = run_stream(stream(), "cat stream.ndjson; exit 7").unwrap();
    assert_eq!(invocation.exit_code, 7);
    assert_eq!(invocation.answer, None);
    assert_eq!(invocation.refusal, None);

    let body = r#"if [ "$1" = session ]; then
    [ "$2" = export ] && [ "$3" = --standalone ] && [ "$4" = --print-logs ] || exit 8
    cat export.json
    exit 7
fi
cat stream.ndjson"#;
    assert!(matches!(run_stream(stream(), body), Err(TurnError::Export)));
    assert!(matches!(
        run_stream(stream(), r#"cat stream.ndjson; rm -f "$0""#),
        Err(TurnError::Spawn(Unstarted::Spawn(error))) if error.kind() == io::ErrorKind::NotFound
    ));
    let answered = run_stream(stream(), &body.replace("exit 7", "exit 0")).unwrap();
    assert_eq!(answered.answer, Some(json!("READY")));
    let noted = run_stream(
        stream(),
        &body.replace("exit 7", "exit 0").replace(
            "cat stream.ndjson",
            "printf '! permission requested: shell (ls)\\n' >&2; cat stream.ndjson",
        ),
    )
    .unwrap();
    assert_eq!(noted.answer, Some(json!("READY")));
    assert!(matches!(
        run_stream("", "cat >/dev/null; exit 0"),
        Err(TurnError::Incomplete)
    ));
    assert!(matches!(
        run_stream(
            stream(),
            "cat stream.ndjson; printf 'permission requested: bash; auto-rejecting\\n' >&2"
        ),
        Err(TurnError::SoftDenial)
    ));
}

#[test]
fn opencode_requires_complete_stdout_and_stderr() {
    let mut turn = Turn {
        exit_code: 0,
        clean: true,
        unread: true,
        captured: capture_reader(empty()).take(false),
    };
    assert!(matches!(complete_stream(&turn), Err(TurnError::Row)));

    turn.unread = false;
    turn.captured = capture_reader_ready(empty(), || {
        WaitReady::Error(io::Error::other("stderr read failed"))
    })
    .take(false);
    assert!(matches!(complete_stream(&turn), Err(TurnError::Stderr)));
}

#[test]
fn opencode_bindings_cannot_replace_configuration() {
    let key = "DEEPSEEK_API_KEY";
    let env = BTreeMap::from([
        (key.into(), "inherited".into()),
        ("HOME".into(), "owned".into()),
    ]);
    for name in ["OPENCODE_TEST_MODE", "XDG_DATA_HOME", "HOME"] {
        assert_eq!(
            check_bindings(&[binding(name, "value")], &env, Some(key))
                .unwrap_err()
                .to_string(),
            format!("opencode cannot bind the configuration variable {name}")
        );
    }
    check_bindings(
        &[binding(key, "value"), binding("TOKEN", "value")],
        &env,
        Some(key),
    )
    .unwrap();
    // A measured provider credential name is refused unless it is the
    // driver's own declared auth name for the pinned model.
    assert_eq!(
        check_bindings(&[binding("OPENAI_API_KEY", "value")], &env, Some(key))
            .unwrap_err()
            .to_string(),
        "opencode cannot bind the configuration variable OPENAI_API_KEY"
    );
    let openai = BTreeMap::from([("OPENAI_API_KEY".into(), "inherited".into())]);
    check_bindings(
        &[binding("OPENAI_API_KEY", "value")],
        &openai,
        Some("OPENAI_API_KEY"),
    )
    .unwrap();
}

#[test]
fn the_clean_spawn_path_requires_an_executable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        spawn_fed_clean(
            &[],
            "",
            dir.path(),
            &BTreeMap::new(),
            &[],
            crate::adapters::spawn::Hints::Apply,
            None,
        ),
        Err(Unstarted::Command(HarnessCommandRefusal::Empty))
    ));
}

#[test]
fn the_opencode_driver_masks_launch_and_turn_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fake = executable(root, "bad-stream", "#!/bin/sh\nprintf 'invalid JSON\\n'\n");
    with_context(root, &fake, "Reply READY", |ctx| {
        let bindings = [binding("REDACT", QWEN)];
        let extra = ["-m", QWEN, "--variant", "unverified"].map(str::to_string);
        let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
        let unverified = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
            seat: &seat,
            ..ctx.clone()
        };
        assert!(matches!(
            OpencodeDriver.plan_launch(&unverified, false),
            Err(DriverError::MaskedOpencode(words))
                if words == "opencode model '[secret:REDACT]' does not offer the requested effort"
        ));

        let ctx = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
                "REDACT",
                "unreadable",
            )]),
            ..ctx.clone()
        };
        let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        assert!(matches!(
            execute_opencode(plan, &ctx, None),
            Err(DriverError::MaskedOpencode(words))
                if words == "opencode wrote an [secret:REDACT] stream row"
        ));

        let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        OpencodeDriver.pre_spawn_check(&plan, &ctx).unwrap();
        let state = Path::new(&plan.env["XDG_STATE_HOME"]).join("opencode/service.json");
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        fs::write(&state, "{}").unwrap();
        let state_bindings = [binding("REDACT", "service.json")];
        let masked_ctx = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(state_bindings.into()),
            ..ctx.clone()
        };
        assert!(matches!(
            OpencodeDriver.pre_spawn_check(&plan, &masked_ctx),
            Err(DriverError::MaskedOpencode(words))
                if words.contains("opencode refuses background service state")
                    && words.contains("[secret:REDACT]")
                    && !words.contains("service.json")
        ));
        fs::remove_file(&state).unwrap();
        let bad_bindings = [binding("OPENCODE_DB", "secret")];
        let bad_ctx = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bad_bindings.into()),
            ..ctx
        };
        assert!(matches!(
            OpencodeDriver.pre_spawn_check(&plan, &bad_ctx),
            Err(DriverError::MaskedOpencode(words))
                if words == "opencode cannot bind the configuration variable OPENCODE_DB"
        ));
    });
}

#[test]
fn opencode_refuses_a_service_state_file_before_invocation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    with_context(root, &root.join("unused"), "", |ctx| {
        let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        let state = Path::new(&plan.env["XDG_STATE_HOME"]).join("opencode/service.json");
        fs::create_dir(state.parent().unwrap()).unwrap();
        fs::write(&state, "{}").unwrap();
        assert!(matches!(
            invoke(plan, &ctx, None, None, &mut |_| {}),
            Err(TurnError::Launch(LaunchError::Service(path))) if path == state
        ));
    });
}

pub(super) fn kept_rejoin_input(root: &Path) -> Value {
    use crate::adapter_data::KEPT_SESSION_HOME;
    use crate::drivers::opencode::launch::tests::durable_attempt;
    use crate::drivers::opencode::launch::REJOIN;
    use crate::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};

    let ((boundary, hands), shape) = REJOIN.standing;
    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed
        .isolation
        .resume
        .insert(shape.into(), SealedAssessment::Measured);
    let mut input = json!({
        KEPT_SESSION_HOME: durable_attempt(root),
        "boundary": boundary, "hands": hands,
        "resume_context": {
            "originating_harness_version": REJOIN.version,
            "assessment": {
                (shape): {
                    "status": "supported", "identity": {"applies_to": REJOIN.version},
                    "classes": ["work"], "boundaries": [boundary], "hands": hands,
                    "evidence": {"accounting": "resume-warm"}
                }
            }
        },
        (SERVING_INPUTS): sealed.value(),
    });
    let context = input["resume_context"].as_object_mut().unwrap();
    REJOIN.kind.write_into(context);
    REJOIN.kind.write_root_session_into(context);
    input
}

#[test]
fn opencode_refuses_to_answer_on_a_recorded_config_warning() {
    for stderr in [
        record!("cap-invalid-json-deny", "stderr"),
        record!("cap-invalid-value-deny", "stderr"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("warning");
        fs::write(&log, stderr).unwrap();
        let body = format!(
            r#"if [ "$1" = session ]; then cat export.json; exit 0; fi
[ "$3" = --print-logs ]
cat '{}' >&2
cat stream.ndjson"#,
            log.display(),
        );
        assert!(matches!(
            run_stream(record!("invalid-config-content", "ndjson"), &body),
            Err(TurnError::ConfigWarning)
        ));
    }
}

#[test]
fn opencode_boxed_refuses_the_recorded_mcp_failure_and_unexpected_tool() {
    let stderr = record!("l3-mcp-start-failure", "stderr");
    let hands = stderr.replace("server=brokkr-hands ", &format!("server={SERVER_NAME} "));
    let hands_err = check_logs(hands.as_bytes(), true).unwrap_err();
    assert!(matches!(
        &hands_err,
        TurnError::HandsUnavailable(server) if server == SERVER_NAME
    ));
    assert_eq!(
        hands_err.to_string(),
        format!("opencode's workspace hands server did not start: {SERVER_NAME}")
    );
    assert!(matches!(
        check_logs(stderr.as_bytes(), true),
        Err(TurnError::HandsUnavailable(server)) if server == "brokkr-hands"
    ));
    assert!(matches!(
        check_logs(
            b"level=WARN message=\"mcp connect failed\" server=bad/name\n",
            true
        ),
        Err(TurnError::HandsUnavailable(server)) if server == "unknown"
    ));
    assert!(matches!(
        check_logs(b"level=WARN message=\"mcp connect failed\"\n", true),
        Err(TurnError::HandsUnavailable(server)) if server == "unknown"
    ));
    check_logs(hands.as_bytes(), false).unwrap();

    // ConfigWarning takes precedence over SoftDenial and HandsUnavailable regardless of line order.
    let cfg_warn = record!("cap-invalid-json-deny", "stderr");
    let soft_then_cfg = format!("permission requested: bash; auto-rejecting\n{cfg_warn}");
    assert!(matches!(
        check_logs(soft_then_cfg.as_bytes(), false),
        Err(TurnError::ConfigWarning)
    ));
    let mcp_then_cfg = format!("{hands}\n{cfg_warn}");
    assert!(matches!(
        check_logs(mcp_then_cfg.as_bytes(), true),
        Err(TurnError::ConfigWarning)
    ));

    let mut fold = Fold {
        boxed: true,
        ..Fold::default()
    };
    let pin = pin(FLASH, "high");
    let rows = record!("l3-scripted-hands-call", "ndjson")
        .replace("brokkr-hands_workspace_exec", &workspace_tool());
    for row in rows.lines() {
        fold.read(row.as_bytes(), &pin, &mut |_| {}).unwrap();
    }
    fold.ended(0).unwrap();
    let mut fold = Fold {
        boxed: true,
        ..Fold::default()
    };
    let unexpected = rows.replace(&workspace_tool(), "shell");
    let read = unexpected
        .lines()
        .try_for_each(|row| fold.read(row.as_bytes(), &pin, &mut |_| {}));
    assert!(matches!(read, Err(TurnError::BoxedTool)));

    let mut fold = Fold {
        boxed: true,
        ..Fold::default()
    };
    for row in record!("l3-scripted-native-slip", "ndjson").lines() {
        fold.read(row.as_bytes(), &pin, &mut |_| {}).unwrap();
    }
    fold.ended(0).unwrap();
}

#[test]
fn opencode_refuses_preexisting_result_files_before_spawning() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let existing = root.join("result.json");
    let missing = root.join("absent.json");
    std::fs::write(&existing, r#"{"result":"complete","notes":"stale"}"#).unwrap();

    require_absent(None).unwrap();
    require_absent(Some(&missing)).unwrap();
    assert!(matches!(
        require_absent(Some(&existing)),
        Err(TurnError::StaleResult)
    ));
    assert!(matches!(
        require_absent(Some(&existing.join("child"))),
        Err(TurnError::StaleResult)
    ));

    // A pre-existing result_path refuses before spawning any child.
    let marker = root.join("spawned");
    let bin = executable(
        root,
        "must-not-run",
        &format!("#!/bin/sh\n: > {}\n", marker.display()),
    );
    let input = json!({"result_path": existing});
    let extra = ["-m", QWEN, "--variant", "high"].map(str::to_string);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: bin.to_str().unwrap(),
        seat: &seat,
        workdir: root.to_str().unwrap(),
        input: &input,
        prompt: "Reply READY",
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    };
    let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
    assert!(matches!(
        invoke(plan, &ctx, None, None, &mut |_| {}),
        Err(TurnError::StaleResult)
    ));
    assert!(!marker.exists(), "child must not spawn with a stale result");
}

#[test]
fn opencode_require_absent_refuses_non_files_with_typed_reasons() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let existing = root.join("result.json");
    let subdir = root.join("dir");
    let link = root.join("link.json");
    let sock = root.join("result.sock");
    std::fs::write(&existing, "{}").unwrap();
    std::fs::create_dir(&subdir).unwrap();
    symlink(&existing, &link).unwrap();
    let _listener = UnixListener::bind(&sock).unwrap();

    for (path, kind, label) in [
        (&subdir, ResultEntryKind::Directory, "directory"),
        (&link, ResultEntryKind::Symlink, "symbolic link"),
        (&sock, ResultEntryKind::Other, "special file"),
    ] {
        let err = require_absent(Some(path)).unwrap_err();
        assert!(matches!(
            err,
            TurnError::NonFileResult {
                kind: got,
                after: None
            } if got == kind
        ));
        assert_eq!(
            err.to_string(),
            format!("opencode result path holds a {label}, not a regular file")
        );
    }
    assert!(
        link.symlink_metadata().is_ok(),
        "symlink must not be removed"
    );
}

#[test]
fn opencode_boxed_reads_quoted_mcp_server_name_whole() {
    for (line, expected) in [
        (
            r#"level=WARN message="mcp connect failed" server="office tools" status=failed"#,
            "unknown",
        ),
        (
            r#"level=WARN message="mcp connect failed" server="brokkr-hands" status=failed"#,
            "brokkr-hands",
        ),
        (
            r#"level=WARN message="mcp connect failed" server="unterminated"#,
            "unknown",
        ),
        (
            r#"level=WARN message="mcp connect failed" server="" status=failed"#,
            "unknown",
        ),
        (
            r#"level=WARN message="mcp connect failed" note="server=fake" server=real"#,
            "real",
        ),
        (r#"level=WARN message="mcp connect failed"   "#, "unknown"),
    ] {
        let err = check_logs(line.as_bytes(), true).unwrap_err();
        assert!(
            matches!(&err, TurnError::HandsUnavailable(server) if server == expected),
            "line={line:?} got={err:?}"
        );
    }
}

struct PostTurnDeclineFixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    bin: std::path::PathBuf,
    run_log: std::path::PathBuf,
    before: String,
    input: Value,
    seat: SeatArgv,
}

impl Drop for PostTurnDeclineFixture {
    fn drop(&mut self) {
        if let Ok(text) = fs::read_to_string(self.root.join("held.pids")) {
            for line in text.lines() {
                if let Some(pid) = line
                    .trim()
                    .parse::<i32>()
                    .ok()
                    .and_then(rustix::process::Pid::from_raw)
                {
                    let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
                }
            }
        }
    }
}

impl PostTurnDeclineFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let run_log = root.join("run-calls");
        let before = {
            let mut export = history_export(3);
            export["info"]["location"]["directory"] = json!(root);
            export.to_string()
        };
        let lost = {
            let mut export = history_export(6);
            export["info"]["location"]["directory"] = json!(root);
            export["messages"] = json!([]);
            export.to_string()
        };
        let moved_dir = {
            let mut export = history_export(6);
            export["info"]["location"]["directory"] = json!(root.join("other-dir"));
            export.to_string()
        };
        let other_session = {
            let mut export = history_export(6);
            export["info"]["id"] = json!("ses_other00000000000000000000");
            export["info"]["location"]["directory"] = json!(root);
            export.to_string()
        };
        fs::write(root.join("cold.json"), &before).unwrap();
        fs::write(root.join("cold.ndjson"), record!("resume-cold", "ndjson")).unwrap();
        fs::write(root.join("lost.json"), &lost).unwrap();
        fs::write(root.join("moved-dir.json"), &moved_dir).unwrap();
        fs::write(root.join("other-session.json"), &other_session).unwrap();
        fs::write(root.join("warm.ndjson"), record!("resume-warm", "ndjson")).unwrap();
        fs::write(
            root.join("config-warn.stderr"),
            record!("cap-invalid-json-deny", "stderr"),
        )
        .unwrap();
        let bin = Self::write_fake(&root);
        let kept = crate::drivers::opencode::launch::tests::durable_attempt(&root);
        let extra = ["-m", FLASH, "--variant", "low"].map(str::to_string);
        Self {
            _dir: dir,
            input: json!({
                "scratch_dir": root.join("scratch"),
                "result_path": root.join("result.json"),
                "resume_context": {"declared_transcript_kind": OPENCODE_TRANSCRIPT_KIND},
                brokkr_protocol::adapter_data::KEPT_SESSION_HOME: kept,
            }),
            root,
            bin,
            run_log,
            before,
            seat: SeatArgv::parse_for(AdapterKind::Opencode, &extra),
        }
    }

    const FAKE_OPENCODE_TEMPLATE: &str = r#"#!/bin/sh
set -eu
ROOT="{root}"
case "$1" in
--version)
    if [ -f "$ROOT/version-warn" ]; then
        cat "$ROOT/config-warn.stderr" >&2
    fi
    if [ -f "$ROOT/version-held-stderr" ]; then
        sleep 30 </dev/null >/dev/null &
        printf '%s\n' "$!" >> "$ROOT/held.pids"
    fi
    if [ -f "$ROOT/version-hang" ]; then
        exec sleep 6
    fi
    if [ -f "$ROOT/version-over-cap" ]; then
        while true; do printf 'opencode v2.6.4-padding-padding-padding-padding\n'; done
    fi
    if [ -f "$ROOT/version-sigterm-held-stdout" ]; then
        sleep 30 </dev/null 2>/dev/null &
        printf '%s\n' "$!" >> "$ROOT/held.pids"
        kill -TERM $$
    fi
    [ -f "$ROOT/version-sigkill" ] && kill -KILL $$
    [ -f "$ROOT/version-sigterm" ] && kill -TERM $$
    if [ -f "$ROOT/version-slow-stderr" ]; then
        (sleep 0.25; cat "$ROOT/config-warn.stderr" >&2) </dev/null >/dev/null &
    fi
    printf 'opencode v2.6.4\n'
    ;;
session)
    if [ -f "$ROOT/pre-export-warn" ] && [ ! -f "$ROOT/run-calls" ]; then
        cat "$ROOT/config-warn.stderr" >&2
    fi
    if [ -f "$ROOT/pre-export-fail" ] && [ ! -f "$ROOT/run-calls" ]; then
        printf 'sqlite failure opening /db/Session not found: %s\n' "$5" >&2
        exit 7
    fi
    if [ -f "$ROOT/pre-export-missing" ] && [ ! -f "$ROOT/run-calls" ]; then
        printf 'Session not found: %s\n' "$5" >&2
        exit 1
    fi
    if [ -f "$ROOT/post-export-warn" ] && [ -f "$ROOT/run-calls" ]; then
        cat "$ROOT/config-warn.stderr" >&2
    fi
    if [ -f "$ROOT/post-export-missing" ] && [ -f "$ROOT/run-calls" ]; then
        printf 'Session not found: %s\n' "$5" >&2
        exit 1
    fi
    if [ -f "$ROOT/post-export-held-stderr" ] && [ -f "$ROOT/run-calls" ]; then
        sleep 30 </dev/null >/dev/null &
        printf '%s\n' "$!" >> "$ROOT/held.pids"
    fi
    if [ -f "$ROOT/post-export-held-stdout" ] && [ -f "$ROOT/run-calls" ]; then
        sleep 30 </dev/null 2>/dev/null &
        printf '%s\n' "$!" >> "$ROOT/held.pids"
    fi
    if [ -f "$ROOT/post-export-slow-stderr" ] && [ -f "$ROOT/run-calls" ]; then
        (sleep 0.25; printf 'slow trailing export stderr\n' >&2) </dev/null >/dev/null &
    fi
    if [ -f "$ROOT/post-export-bad-json" ] && [ -f "$ROOT/run-calls" ]; then
        printf '{{not json\n'
        exit 0
    fi
    cat "$OPENCODE_DB"
    ;;
run)
    id="${{11}}"
    printf '%s\n' "$id" >> "$ROOT/run-calls"
    cat >/dev/null
    if [ "$id" != "{resume_id}" ]; then
        if [ -f "$ROOT/cold-run-warn" ]; then
            cat "$ROOT/config-warn.stderr" >&2
        fi
        sed "s/{resume_id}/$id/g" "$ROOT/cold.json" > "$OPENCODE_DB"
        sed "s/{resume_id}/$id/g" "$ROOT/cold.ndjson"
        exit 0
    fi
    if [ -f "$ROOT/warm-result-dir" ]; then
        mkdir "$ROOT/result.json"
    fi
    if [ -f "$ROOT/moved-dir" ]; then
        cat "$ROOT/moved-dir.json" > "$OPENCODE_DB"
    elif [ -f "$ROOT/other-session" ]; then
        cat "$ROOT/other-session.json" > "$OPENCODE_DB"
    elif [ -f "$ROOT/post-export-unchanged" ]; then
        :
    else
        cat "$ROOT/lost.json" > "$OPENCODE_DB"
    fi
    if [ -f "$ROOT/post-export-unspawnable" ]; then
        rm -f "$0"
    fi
    cat "$ROOT/warm.ndjson"
    ;;
esac
"#;

    fn write_fake(root: &Path) -> std::path::PathBuf {
        let script = Self::FAKE_OPENCODE_TEMPLATE
            .replace("{root}", &root.display().to_string())
            .replace("{resume_id}", RESUME_ID)
            .replace("{{", "{")
            .replace("}}", "}");
        executable(root, "fake-opencode", &script)
    }

    fn context<'a>(&'a self, bindings: &[(&str, &str)]) -> LaunchContext<'a> {
        let bound = bindings.iter().map(|&(k, v)| binding(k, v)).collect();
        LaunchContext {
            services: crate::DriverServices::default(),
            bin: self.bin.to_str().unwrap(),
            seat: &self.seat,
            prompt: "Reply PELICAN",
            workdir: self.root.to_str().unwrap(),
            input: &self.input,
            session: None,
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bound),
            idempotency_key: None,
        }
    }

    fn stage_warm(&self, bindings: &[(&str, &str)]) -> Plan {
        let _ = fs::remove_file(&self.run_log);
        let ctx = self.context(bindings);
        let mut plan = Plan::build(&ctx, &self.root.join("managed")).unwrap();
        plan.offered = Some(RESUME_ID.into());
        plan.session = RESUME_ID.into();
        *plan.argv.last_mut().unwrap() = RESUME_ID.into();
        plan.transcript = true;
        plan.qualify = true;
        plan.store.publish(self.before.as_bytes()).unwrap();
        fs::write(&plan.env["OPENCODE_DB"], &self.before).unwrap();
        plan
    }
}

#[test]
fn opencode_post_turn_history_decline_journals_immediately_and_never_reruns() {
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);

    // Direct `invoke_turn` journals the decline and retraction before returning.
    let mut plan = fixture.stage_warm(&[]);
    let mut rows = Vec::new();
    assert!(matches!(
        invoke_turn(&mut plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
            rows.push((row.step, row.row.clone()));
        }),
        Err(TurnError::ExportHistory)
    ));
    assert_eq!(
        fs::read_to_string(&fixture.run_log).unwrap(),
        format!("{RESUME_ID}\n")
    );
    let expected_decline = json!({
        "step": "harness-started",
        "harness": "opencode",
        "launch": "cold",
        "resume_refusal": "instance-changed",
    });
    let expected_retraction = json!({
        "step": "root-retracted",
        "root_session": {
            "id": RESUME_ID,
            "kind": "opencode-session",
            "harness_version": "2.6.4",
            "persistent": false,
        },
    });
    let tail = &rows[rows.len() - 2..];
    assert_eq!(tail[0], (Step::RootRetracted, expected_retraction));
    assert_eq!(tail[1], (Step::HarnessStarted, expected_decline));

    // Going through `invoke` emits the decline once (not duplicated at return).
    let plan = fixture.stage_warm(&[]);
    let mut invoked_rows = Vec::new();
    assert!(matches!(
        invoke(plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
            invoked_rows.push(row.step);
        }),
        Err(TurnError::ExportHistory)
    ));
    assert_eq!(
        invoked_rows
            .iter()
            .filter(|step| **step == Step::HarnessStarted)
            .count(),
        1
    );
    assert_eq!(
        invoked_rows
            .iter()
            .filter(|step| **step == Step::RootRetracted)
            .count(),
        1
    );
}

#[test]
fn opencode_post_turn_decline_refuses_masked_retraction_or_decline_token() {
    let fixture = PostTurnDeclineFixture::new();

    // A secret binding masking either the retraction row (offered id) or the
    // post-turn decline token starts cold before spawn and records why.
    for (name, value) in [("OFFERED", RESUME_ID), ("TOKEN", "instance-changed")] {
        let bindings = [(name, value)];
        let mut plan = fixture.stage_warm(&bindings);
        let masked_ctx = fixture.context(&bindings);
        let mut rows = Vec::new();
        let invocation = invoke_turn(
            &mut plan,
            &masked_ctx,
            Some("2.6.4".into()),
            None,
            &mut |row| {
                rows.push((row.step, row.row.clone()));
            },
        )
        .expect("masked pre-spawn warm offer must start cold and answer");
        assert_eq!(invocation.exit_code, 0);
        let ran = fs::read_to_string(&fixture.run_log).unwrap();
        let ran_id = ran.trim();
        assert_ne!(
            ran_id, RESUME_ID,
            "{name}: masked pre-spawn check must not spawn a warm turn"
        );
        assert_cold_decline(&rows, "restrictions-unavailable");
        assert!(
            !rows.iter().any(|(step, _)| *step == Step::RootRetracted),
            "{name}: pre-turn cold start must not retract"
        );
    }
}

#[test]
fn opencode_config_warning_in_version_probe_or_export_refuses_without_spawning_run() {
    use crate::drivers::{opencode::OpencodeDriver, version_check, DriverError, HarnessDriver};

    let fixture = PostTurnDeclineFixture::new();

    // Pre-turn export config warning refuses with ConfigWarning and spawns no run.
    fs::write(fixture.root.join("pre-export-warn"), "").unwrap();
    let mut plan = fixture.stage_warm(&[]);
    let ctx = fixture.context(&[]);
    let mut rows = Vec::new();
    assert!(matches!(
        invoke_turn(&mut plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
            rows.push(row.step);
        }),
        Err(TurnError::ConfigWarning)
    ));
    assert!(
        !fixture.run_log.exists(),
        "pre-turn export config warning must not spawn run"
    );
    assert!(rows.is_empty(), "config warning must never emit a decline");
    fs::remove_file(fixture.root.join("pre-export-warn")).unwrap();

    // Post-turn export config warning refuses with ConfigWarning, never a decline.
    fs::write(fixture.root.join("post-export-warn"), "").unwrap();
    let mut plan = fixture.stage_warm(&[]);
    let mut post_rows = Vec::new();
    assert!(matches!(
        invoke_turn(&mut plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
            post_rows.push(row.step);
        }),
        Err(TurnError::ConfigWarning)
    ));
    assert!(!post_rows.contains(&Step::RootRetracted));
    assert!(!post_rows.contains(&Step::HarnessStarted));
    fs::remove_file(fixture.root.join("post-export-warn")).unwrap();

    // A verified live probe must still refuse a configuration warning before execute.
    fs::write(fixture.root.join("version-warn"), "").unwrap();
    let plan = fixture.stage_warm(&[]);
    let target = OpencodeDriver.version_probe_target(&plan, &ctx);
    let err = version_check::check_launch_version_with_secrets(
        &OpencodeDriver,
        target.as_ref(),
        &ctx,
        false,
        true,
        crate::adapters::spawn::observed_version_clean,
    )
    .unwrap_err();
    assert!(
        matches!(err, DriverError::OpencodeConfigWarning),
        "unexpected version probe error: {err:?}"
    );
    assert_eq!(err.to_string(), "opencode warned about configuration");
    assert!(
        !fixture.run_log.exists(),
        "version probe config warning must not spawn run"
    );
    fs::remove_file(fixture.root.join("version-warn")).unwrap();

    // OpencodeDriver::execute also preserves DriverError::OpencodeConfigWarning.
    fs::write(fixture.root.join("pre-export-warn"), "").unwrap();
    let plan = fixture.stage_warm(&[]);
    let exec_err = execute_opencode(plan, &ctx, Some("2.6.4".into()))
        .err()
        .expect("config warning must refuse");
    assert!(
        matches!(exec_err, DriverError::OpencodeConfigWarning),
        "unexpected execute error: {exec_err:?}"
    );
    assert!(!fixture.run_log.exists());
    fs::remove_file(fixture.root.join("pre-export-warn")).unwrap();

    // Unclassified pre-turn export failure propagates as Export and spawns no run.
    fs::write(fixture.root.join("pre-export-fail"), "").unwrap();
    let mut plan = fixture.stage_warm(&[]);
    let mut fail_rows = Vec::new();
    assert!(matches!(
        invoke_turn(&mut plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
            fail_rows.push(row.step);
        }),
        Err(TurnError::Export)
    ));
    assert!(!fixture.run_log.exists());
    assert!(fail_rows.is_empty());
    fs::remove_file(fixture.root.join("pre-export-fail")).unwrap();

    // Recorded Session-not-found on pre-turn export declines cold with instance-changed.
    fs::write(fixture.root.join("pre-export-missing"), "").unwrap();
    let mut plan = fixture.stage_warm(&[]);
    let mut missing_rows = Vec::new();
    let inv = invoke_turn(&mut plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
        missing_rows.push((row.step, row.row.clone()));
    })
    .expect("pre-turn Session not found must decline cold and answer");
    assert_eq!(inv.exit_code, 0);
    let launch = missing_rows
        .iter()
        .find(|(step, _)| *step == Step::HarnessStarted)
        .map(|(_, row)| row)
        .unwrap();
    assert_eq!(launch["launch"], "cold");
    assert_eq!(launch["resume_refusal"], "instance-changed");
    fs::remove_file(fixture.root.join("pre-export-missing")).unwrap();
}

#[test]
fn opencode_incomplete_version_stderr_refuses_before_launch() {
    use crate::drivers::version_check;

    let fixture = PostTurnDeclineFixture::new();
    fs::write(fixture.root.join("version-held-stderr"), "").unwrap();
    let plan = fixture.stage_warm(&[]);
    let ctx = fixture.context(&[]);
    let target = OpencodeDriver.version_probe_target(&plan, &ctx);
    let result = version_check::check_launch_version(
        "opencode",
        target.as_ref(),
        ctx.input,
        false,
        &ctx.secrets.current(),
        true,
    );
    let error = result.unwrap_err();
    assert!(matches!(error, DriverError::OpencodeVersionStderr));
    assert_eq!(
        error.to_string(),
        "opencode version probe's stderr could not be read to EOF"
    );
    assert!(!fixture.run_log.exists());
}

#[test]
fn opencode_cold_config_warning_survives_a_masked_preflight_decline() {
    let fixture = PostTurnDeclineFixture::new();
    fs::write(fixture.root.join("pre-export-missing"), "").unwrap();
    fs::write(fixture.root.join("cold-run-warn"), "").unwrap();
    for bindings in [vec![], vec![("TOKEN", "instance-changed")]] {
        let plan = fixture.stage_warm(&bindings);
        let ctx = fixture.context(&bindings);
        let mut launches = Vec::new();
        let refusal = invoke(plan, &ctx, Some("2.6.4".into()), None, &mut |row| {
            if row.step == Step::HarnessStarted {
                launches.push(row.row["resume_refusal"].clone());
            }
        });
        assert!(matches!(refusal, Err(TurnError::ConfigWarning)));
        let ran = fs::read_to_string(&fixture.run_log).unwrap();
        assert_eq!(ran.lines().count(), 1);
        assert_ne!(ran.trim(), RESUME_ID);
        let expected = if bindings.is_empty() {
            vec![json!("instance-changed")]
        } else {
            vec![]
        };
        assert_eq!(launches, expected);
    }
}

#[test]
fn opencode_post_turn_export_with_held_stderr_declines_as_unreadable() {
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);
    let deadline = brokkr_protocol::process::MonoInstant::now()
        .saturating_add(std::time::Duration::from_millis(500));
    let error = fixture.invoke_declined_until(&ctx, "post-export-held-stderr", Some(deadline));
    assert!(matches!(error, TurnError::Export), "{error:?}");
}

impl PostTurnDeclineFixture {
    fn invoke_declined(&self, ctx: &LaunchContext<'_>, flag: &str) -> TurnError {
        self.invoke_declined_until(ctx, flag, None)
    }

    fn invoke_declined_until(
        &self,
        ctx: &LaunchContext<'_>,
        flag: &str,
        attempt_deadline: Option<brokkr_protocol::process::MonoInstant>,
    ) -> TurnError {
        let marker = self.root.join(flag);
        fs::write(&marker, "").unwrap();
        let mut plan = self.stage_warm(&[]);
        let mut rows = Vec::new();
        let Err(err) = invoke_turn(
            &mut plan,
            ctx,
            Some("2.6.4".into()),
            attempt_deadline,
            &mut |row| {
                rows.push((row.step, row.row.clone()));
            },
        ) else {
            panic!("{flag}: expected post-turn refusal");
        };
        fs::remove_file(&marker).unwrap();
        assert_eq!(
            fs::read_to_string(&self.run_log).unwrap(),
            format!("{RESUME_ID}\n")
        );
        let tail = &rows[rows.len() - 2..];
        assert_eq!(tail[0].0, Step::RootRetracted);
        assert_eq!(tail[1].0, Step::HarnessStarted);
        assert_eq!(tail[1].1["resume_refusal"], "instance-changed");
        err
    }

    fn check_version(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
    ) -> Result<Option<String>, crate::drivers::DriverError> {
        let target = OpencodeDriver.version_probe_target(plan, ctx);
        crate::drivers::version_check::check_launch_version(
            "opencode",
            target.as_ref(),
            ctx.input,
            false,
            &ctx.secrets.current(),
            true,
        )
    }

    fn preflight_with(&self, ctx: &LaunchContext<'_>, db_export: &Value) -> Result<(), TurnError> {
        let plan = self.stage_warm(&[]);
        fs::write(&plan.env["OPENCODE_DB"], db_export.to_string()).unwrap();
        session::preflight(&plan, ctx, RESUME_ID, None).map(|_| ())
    }

    fn invoke_pre_turn_cold_decline(&self, ctx: &LaunchContext<'_>, db_export: &Value) {
        let mut plan = self.stage_warm(&[]);
        fs::write(&plan.env["OPENCODE_DB"], db_export.to_string()).unwrap();
        let mut rows = Vec::new();
        let inv = invoke_turn(&mut plan, ctx, Some("2.6.4".into()), None, &mut |row| {
            rows.push((row.step, row.row.clone()));
        })
        .expect("pre-turn mismatch must decline cold and answer");
        assert_eq!(inv.exit_code, 0);
        assert_cold_decline(&rows, "instance-changed");
    }
}

fn assert_cold_decline(rows: &[(Step, Value)], refusal: &str) {
    let launch = rows
        .iter()
        .find(|(step, _)| *step == Step::HarnessStarted)
        .map(|(_, row)| row)
        .expect("cold decline must publish harness-started");
    assert_eq!(launch["launch"], "cold");
    assert_eq!(launch["resume_refusal"], refusal);
}

#[test]
fn opencode_post_turn_directory_or_session_mismatch_declines_and_retracts() {
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);

    let dir_err = fixture.invoke_declined(&ctx, "moved-dir");
    assert!(matches!(dir_err, TurnError::ExportDirectory), "{dir_err:?}");
    assert_eq!(
        dir_err.to_string(),
        "opencode export names a different session directory"
    );

    let session_err = fixture.invoke_declined(&ctx, "other-session");
    assert!(
        matches!(session_err, TurnError::ExportSession),
        "{session_err:?}"
    );
    assert_eq!(
        session_err.to_string(),
        "opencode export names a different session"
    );

    let missing_err = fixture.invoke_declined(&ctx, "post-export-missing");
    assert!(
        matches!(missing_err, TurnError::ExportMissing),
        "{missing_err:?}"
    );
    assert_eq!(
        missing_err.to_string(),
        "opencode export did not find the offered session"
    );

    let bad_json_err = fixture.invoke_declined(&ctx, "post-export-bad-json");
    assert!(
        matches!(bad_json_err, TurnError::Export),
        "{bad_json_err:?}"
    );
    assert_eq!(
        bad_json_err.to_string(),
        "opencode export could not be read for the turn"
    );

    let unchanged_err = fixture.invoke_declined(&ctx, "post-export-unchanged");
    assert!(
        matches!(unchanged_err, TurnError::ExportTurn),
        "{unchanged_err:?}"
    );
    assert_eq!(
        unchanged_err.to_string(),
        "opencode export does not show the current turn appended"
    );
}

#[test]
fn opencode_post_turn_export_spawn_failure_declines_and_retracts() {
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);
    let err = fixture.invoke_declined(&ctx, "post-export-unspawnable");
    assert!(matches!(err, TurnError::ExportSpawn), "{err:?}");
    assert_eq!(
        err.to_string(),
        "opencode export could not be spawned for the turn"
    );
}

#[test]
fn opencode_post_turn_decline_with_directory_at_result_path_names_both_causes() {
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);
    let err = fixture.invoke_declined(&ctx, "warm-result-dir");
    assert!(
        matches!(
            &err,
            TurnError::NonFileResult {
                kind: ResultEntryKind::Directory,
                after: Some(WarmMismatch::History),
            }
        ),
        "unexpected error: {err:?}"
    );
    let text = err.to_string();
    assert!(
        text.contains("opencode result path holds a directory, not a regular file"),
        "{text}"
    );
    assert!(
        text.contains("opencode export does not contain the recorded pre-turn history"),
        "{text}"
    );
}

fn execute_opencode(
    plan: Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
) -> Result<Invocation, DriverError> {
    let mut probe = ProbeAnswer::new(false);
    let mut emit = |_: &Emitted| {};
    let mut stage = |_: &str| unreachable!();
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    run.observed_version = observed_version;
    OpencodeDriver.execute(plan, ctx, &mut run)
}

#[test]
fn opencode_version_probe_stderr_capture_failure_refuses_retryably_without_run() {
    use crate::adapters::spawn::{observed_version_clean_with, VersionProbeLimits};
    use crate::drivers::DriverError;

    let err = refused_version_probe_with_invalid_config(
        Some("version-warn"),
        |cmd, wd, env, bindings, attempt_deadline| {
            observed_version_clean_with(
                cmd,
                wd,
                env,
                bindings,
                VersionProbeLimits::DEFAULT,
                attempt_deadline,
                |_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "stderr thread unavailable",
                    ))
                },
            )
        },
        "could not capture opencode version probe stderr: stderr thread unavailable",
    );
    assert!(
        matches!(&err, DriverError::OpencodeVersionStderrCapture(io) if io.kind() == std::io::ErrorKind::WouldBlock),
        "unexpected error: {err:?}"
    );

    // Contrast (decision 0149 ruling 4): when the probe child never spawns, check_launch_version proceeds.
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);
    let mut missing_plan = fixture.stage_warm(&[]);
    missing_plan.argv[0] = fixture.root.join("missing-opencode").display().to_string();
    assert_eq!(fixture.check_version(&missing_plan, &ctx).unwrap(), None);
}

#[test]
fn opencode_post_turn_export_with_held_stdout_declines_and_retracts_promptly() {
    use crate::drivers::tests::helpers::run_bounded;
    use brokkr_protocol::process::MonoInstant;
    use std::time::Duration;

    run_bounded(
        Duration::from_secs(5),
        "held-stdout post-turn export must decline promptly within the remaining attempt deadline",
        || {
            let fixture = PostTurnDeclineFixture::new();
            let ctx = fixture.context(&[]);
            let started = MonoInstant::now();
            let attempt_deadline = started.saturating_add(Duration::from_millis(500));
            let err = fixture.invoke_declined_until(
                &ctx,
                "post-export-held-stdout",
                Some(attempt_deadline),
            );
            assert!(
                matches!(err, TurnError::ExportTimedOut),
                "expected ExportTimedOut, got {err:?}"
            );
            assert_eq!(
                err.to_string(),
                "opencode export timed out before finishing"
            );
            assert!(
                MonoInstant::now().saturating_duration_since(started) < Duration::from_secs(3),
                "post-turn decline and retraction must finish promptly at attempt_deadline"
            );
        },
    );
}

#[test]
fn opencode_no_model_export_declines_cold_pre_turn_and_directory_post_turn() {
    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);
    let recorded: Value = serde_json::from_str(record!("export-key-no-model", "json")).unwrap();
    assert!(
        recorded["info"]["model"].is_null() && recorded["info"]["directory"].is_null(),
        "recorded export-key-no-model.json must omit both info.model and info.directory"
    );

    // Pre-turn ordering (K3): classify session id, directory and history before model.
    let mut pre_wrong_id = recorded.clone();
    pre_wrong_id["info"]["id"] = json!("ses_other");
    pre_wrong_id["info"]["location"]["directory"] = json!(fixture.root.join("other-dir"));
    assert!(matches!(
        fixture.preflight_with(&ctx, &pre_wrong_id),
        Err(TurnError::ExportSession)
    ));

    // Pre-turn: offered id matches, directory mismatched -> ExportDirectory, then cold decline.
    let mut pre_moved = recorded.clone();
    pre_moved["info"]["id"] = json!(RESUME_ID);
    pre_moved["info"]["location"]["directory"] = json!(fixture.root.join("other-dir"));
    assert!(matches!(
        fixture.preflight_with(&ctx, &pre_moved),
        Err(TurnError::ExportDirectory)
    ));
    fixture.invoke_pre_turn_cold_decline(&ctx, &pre_moved);

    // Pre-turn: offered id and directory match, history missing -> ExportHistory before ExportModel.
    let mut pre = recorded.clone();
    pre["info"]["id"] = json!(RESUME_ID);
    pre["info"]["location"]["directory"] = json!(fixture.root);
    assert!(matches!(
        fixture.preflight_with(&ctx, &pre),
        Err(TurnError::ExportHistory)
    ));
    fixture.invoke_pre_turn_cold_decline(&ctx, &pre);

    // Pre-turn: id, directory and history match, info.model still null -> ExportModel.
    let before_json: Value = serde_json::from_str(&fixture.before).unwrap();
    let mut pre_no_model = pre;
    pre_no_model["messages"] = before_json["messages"].clone();
    assert!(matches!(
        fixture.preflight_with(&ctx, &pre_no_model),
        Err(TurnError::ExportModel)
    ));
    fixture.invoke_pre_turn_cold_decline(&ctx, &pre_no_model);

    // Post-turn: offered id matches, directory mismatched -> Declined(Directory) with retraction first.
    let mut post = recorded;
    post["info"]["id"] = json!(RESUME_ID);
    post["info"]["location"]["directory"] = json!(fixture.root.join("other-dir"));
    fs::write(fixture.root.join("moved-dir.json"), post.to_string()).unwrap();
    let dir_err = fixture.invoke_declined(&ctx, "moved-dir");
    assert!(
        matches!(dir_err, TurnError::ExportDirectory),
        "expected ExportDirectory, got {dir_err:?}"
    );
    assert_eq!(
        dir_err.to_string(),
        "opencode export names a different session directory"
    );
}

#[test]
fn opencode_slow_draining_stderr_on_normal_exit_is_read_whole() {
    use crate::drivers::DriverError;

    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);

    // Export normal exit with 250ms-delayed stderr (> 100ms settle, < deadline) succeeds cleanly.
    fs::write(fixture.root.join("post-export-slow-stderr"), "").unwrap();
    let mut plan = fixture.stage_warm(&[]);
    plan.offered = None;
    let cold_id = "ses_d93c7d09dffeMItcDPT6eIL1Pz";
    plan.session = cold_id.into();
    *plan.argv.last_mut().unwrap() = cold_id.into();
    let inv = invoke_turn(&mut plan, &ctx, Some("2.6.4".into()), None, &mut |_| {})
        .expect("slow-draining export stderr on normal exit must be read to EOF");
    assert_eq!(inv.exit_code, 0);
    fs::remove_file(fixture.root.join("post-export-slow-stderr")).unwrap();

    // Version probe normal exit with 250ms-delayed config warning reads it whole and refuses.
    fs::write(fixture.root.join("version-slow-stderr"), "").unwrap();
    let plan = fixture.stage_warm(&[]);
    let err = fixture.check_version(&plan, &ctx).unwrap_err();
    assert!(
        matches!(err, DriverError::OpencodeConfigWarning),
        "expected OpencodeConfigWarning, got {err:?}"
    );
}

fn refused_version_probe_with_invalid_config(
    flag: Option<&str>,
    probe_clean: crate::adapters::spawn::CleanVersionProbeFn,
    expected_msg: &str,
) -> DriverError {
    use crate::adapters::lost;
    use crate::drivers::invoke_planned_with;
    use crate::{Body, ResultStatus};

    let cmd_record = record!("cap-invalid-json-deny", "cmd");
    let raw_cfg = cmd_record
        .split("OPENCODE_CONFIG_CONTENT=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .replace('\\', "");
    assert!(serde_json::from_str::<Value>(&raw_cfg).is_err());

    let fixture = PostTurnDeclineFixture::new();
    let ctx = fixture.context(&[]);
    if let Some(flag) = flag {
        fs::write(fixture.root.join(flag), "").unwrap();
    }
    let mut plan = fixture.stage_warm(&[]);
    plan.env
        .insert("OPENCODE_CONFIG_CONTENT".into(), raw_cfg.into());

    lost::invoking();
    let mut probe = ProbeAnswer::new(false);
    let mut rows = Vec::new();
    let mut emit = |row: &Emitted| rows.push(row.step);
    let mut stage = |_: &str| unreachable!();
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);

    let err = invoke_planned_with(&OpencodeDriver, plan, &ctx, &mut run, probe_clean)
        .err()
        .unwrap_or_else(|| panic!("{flag:?}: unverified version probe must refuse launch"));
    assert_eq!(err.to_string(), expected_msg, "{flag:?}");
    assert!(
        !fixture.run_log.exists(),
        "{flag:?}: unverified version probe must never spawn run"
    );
    assert!(
        rows.is_empty(),
        "{flag:?}: launch refusal must not emit a decline"
    );

    // Because no turn child spawned, lost::invocation_failed sends retryable ResultStatus::Failed.
    let mut sent = Vec::new();
    lost::invocation_failed(
        &mut |body| sent.push(body),
        "eff-1".into(),
        "att-1".into(),
        err.to_string(),
    );
    assert!(matches!(
        sent.as_slice(),
        [Body::Result {
            status: ResultStatus::Failed,
            refusal: None,
            result: None,
            error: Some(msg),
            ..
        }] if msg == expected_msg
    ));
    err
}

#[test]
fn opencode_halted_version_probe_refuses_retryably_without_spawning_run() {
    use crate::adapters::spawn::{observed_version_clean, CleanVersionProbe, VersionProbeHalt};

    // 1. Deadline halt: fake `--version` runs `exec sleep 6` past VERSION_PROBE_DEADLINE (5 s).
    // 2. Stdout-cap halt: fake `--version` floods stdout past VERSION_PROBE_OUTPUT_CAP (8 KiB).
    for (flag, expected_reason, expected_msg) in [
        (
            "version-hang",
            VersionProbeHalt::TimedOut,
            "opencode version probe halted before exiting: deadline elapsed",
        ),
        (
            "version-over-cap",
            VersionProbeHalt::StdoutCap,
            "opencode version probe halted before exiting: stdout exceeded 8192-byte cap",
        ),
    ] {
        let err = refused_version_probe_with_invalid_config(
            Some(flag),
            observed_version_clean,
            expected_msg,
        );
        assert!(
            matches!(err, DriverError::OpencodeVersionProbeHalted(reason) if reason == expected_reason),
            "{flag}: unexpected error: {err:?}"
        );
    }

    // 3. Stdout-read halt through `check_launch_version_with` also refuses before spawning run.
    let err = refused_version_probe_with_invalid_config(
        None,
        |_, _, _, _, _| CleanVersionProbe::Halted(VersionProbeHalt::StdoutRead),
        "opencode version probe halted before exiting: stdout read failed",
    );
    assert!(matches!(
        err,
        DriverError::OpencodeVersionProbeHalted(VersionProbeHalt::StdoutRead)
    ));
}

#[test]
fn opencode_signalled_version_probe_refuses_retryably_without_spawning_run() {
    use crate::adapters::spawn::{observed_version_clean, VersionProbeHalt};

    // Signal death (SIGKILL or SIGTERM) during `--version` must never clear
    // OPENCODE_CONFIG_CONTENT: refuse retryably naming the signal and spawn no run.
    for (flag, sig) in [
        ("version-sigkill", libc::SIGKILL),
        ("version-sigterm", libc::SIGTERM),
        ("version-sigterm-held-stdout", libc::SIGTERM),
    ] {
        let started = brokkr_protocol::process::MonoInstant::now();
        let expected_msg =
            format!("opencode version probe halted before exiting: terminated by signal {sig}");
        let err = refused_version_probe_with_invalid_config(
            Some(flag),
            observed_version_clean,
            &expected_msg,
        );
        let elapsed =
            brokkr_protocol::process::MonoInstant::now().saturating_duration_since(started);
        assert!(
            matches!(
                err,
                DriverError::OpencodeVersionProbeHalted(VersionProbeHalt::Signalled(seen))
                    if seen == sig
            ),
            "{flag}: unexpected error: {err:?}"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "{flag}: signalled probe must refuse well before the 5 s deadline (took {elapsed:?})"
        );
    }
}

#[test]
fn opencode_ultra_invocation_masks_initial_and_refreshed_secrets_and_cleans_up() {
    use crate::drivers::opencode::auth::tests::{update_credential, ACCESS_SECRET, REFRESH_SECRET};

    let (_guard, _dir, root) = ultra_env_root();
    let op_db = root.join("operator-data/opencode/opencode.db");

    let refreshed_token = "refreshed-ultra-access-secret-9999";
    let db_path_record = root.join("observed-db-path");
    let fake = executable(
        &root,
        "fake-opencode",
        &format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = session ]; then
    session="$5"
    cat <<JSON
{{"info":{{"id":"$session","model":{{"id":"gemini-helium","providerID":"google-ai-plan","variant":"xhigh"}},"location":{{"directory":"$(pwd)"}}}},"messages":[{{"id":"m1","type":"user","text":"hi"}},{{"id":"m2","type":"assistant","model":{{"id":"gemini-helium","providerID":"google-ai-plan","variant":"xhigh"}},"finish":"stop"}},{{"id":"m3","type":"idle","outcome":"succeeded"}}]}}
JSON
    exit 0
fi
printf '%s' "$OPENCODE_DB" > "{db_record}"
session="${{11}}"
cat >/dev/null
printf '{{"type":"step_start","sessionID":"%s"}}\n' "$session"
printf '{{"type":"text","sessionID":"%s","part":{{"text":"saw {initial_refresh} and {initial_access} and {refreshed}"}}}}\n' "$session"
printf '{{"type":"step_finish","sessionID":"%s","part":{{"reason":"stop","messageID":"m2","cost":0,"tokens":{{"input":100,"output":20,"reasoning":5,"cache":{{"read":0,"write":0}}}}}}}}\n' "$session"
"#,
            db_record = db_path_record.display(),
            refreshed = refreshed_token,
            initial_refresh = REFRESH_SECRET,
            initial_access = ACCESS_SECRET,
        ),
    );

    let workdir = root.join("work");
    fs::create_dir(&workdir).unwrap();
    let external_scratch = tempfile::tempdir().unwrap();
    let mut input = crate::drivers::opencode::launch::tests::boxed_input(&workdir);
    input["scratch_dir"] = json!(external_scratch.path());
    let seat = ultra_seat();
    let (ctx, plan) = ultra_plan(
        &root,
        "managed",
        fake.to_str().unwrap(),
        &seat,
        &workdir,
        &input,
    );
    {
        let staged_db = std::path::PathBuf::from(&plan.env["OPENCODE_DB"]);
        update_credential(&staged_db, refreshed_token);
    }
    OpencodeDriver.pre_spawn_check(&plan, &ctx).unwrap();
    let result = invoke(plan, &ctx, None, None, &mut |_| {}).unwrap();

    assert_eq!(result.exit_code, 0);
    let text = result.answer.as_ref().unwrap().as_str().unwrap();
    assert!(
        !text.contains(REFRESH_SECRET),
        "initial refresh leaked: {text}"
    );
    assert!(
        !text.contains(ACCESS_SECRET),
        "initial access leaked: {text}"
    );
    assert!(
        !text.contains(refreshed_token),
        "refreshed access leaked: {text}"
    );
    assert_eq!(result.session_meta["model"], ULTRA_HELIUM);
    assert_eq!(result.session_meta["effort"], "xhigh");
    assert_eq!(result.session_meta.get("total_cost_usd"), None);

    // The private OPENCODE_DB was distinct from the operator's DB and deleted on drop.
    let staged_db = std::path::PathBuf::from(fs::read_to_string(&db_path_record).unwrap());
    assert_ne!(staged_db, op_db);
    assert!(!staged_db.exists());
}

fn ultra_operator_xdg(root: &Path) -> std::path::PathBuf {
    let xdg_data = root.join("operator-data");
    crate::drivers::opencode::auth::tests::create_operator_db(
        &xdg_data.join("opencode/opencode.db"),
    );
    xdg_data
}

pub(super) fn ultra_env_root() -> (
    crate::env_guard::EnvGuard,
    tempfile::TempDir,
    std::path::PathBuf,
) {
    let mut guard = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let xdg_data = ultra_operator_xdg(&root);
    guard.set("XDG_DATA_HOME", xdg_data.to_str().unwrap());
    (guard, dir, root)
}

pub(super) fn ultra_args() -> Vec<String> {
    ["-m", ULTRA_HELIUM, "--variant", "xhigh"]
        .map(str::to_string)
        .to_vec()
}

fn ultra_seat() -> SeatArgv {
    SeatArgv::parse_for(AdapterKind::Opencode, &ultra_args())
}

fn ultra_context<'a>(
    bin: &'a str,
    seat: &'a SeatArgv,
    workdir: &'a Path,
    input: &'a Value,
) -> LaunchContext<'a> {
    LaunchContext {
        services: crate::drivers::opencode::auth::tests::services(),
        bin,
        seat,
        prompt: "Reply READY",
        workdir: workdir.to_str().unwrap(),
        input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    }
}

fn ultra_plan<'a>(
    root: &Path,
    managed: &str,
    bin: &'a str,
    seat: &'a SeatArgv,
    workdir: &'a Path,
    input: &'a Value,
) -> (LaunchContext<'a>, Plan) {
    let ctx = ultra_context(bin, seat, workdir, input);
    let plan = Plan::build(&ctx, &root.join(managed)).unwrap();
    (ctx, plan)
}

fn succeeded_body_result(bodies: &[crate::Body]) -> &Value {
    for body in bodies {
        if let crate::Body::Result {
            status: crate::ResultStatus::Succeeded,
            result: Some(value),
            ..
        } = body
        {
            return value;
        }
    }
    panic!("successful turn must send its result");
}

pub(super) fn ultra_export_body() -> &'static str {
    r#"if [ "$1" = session ]; then
    session="$5"
    cat <<JSON
{"info":{"id":"$session","model":{"id":"gemini-helium","providerID":"google-ai-plan","variant":"xhigh"},"location":{"directory":"$(pwd)"}},"messages":[{"id":"m1","type":"user","text":"hi"},{"id":"m2","type":"assistant","model":{"id":"gemini-helium","providerID":"google-ai-plan","variant":"xhigh"},"finish":"stop"},{"id":"m3","type":"idle","outcome":"succeeded"}]}
JSON
    exit 0
fi
"#
}

#[test]
fn opencode_ultra_live_tool_error_checkpoint_masks_refreshed_secret() {
    use crate::drivers::opencode::auth::tests::update_credential;

    let (mut guard, _dir, root) = ultra_env_root();
    let token_a = "live-tool-error-secret-aaaa";
    let token_b = "live-tool-error-secret-bbbb";
    let token_c = "live-tool-error-secret-cccc";
    let workdir = root.join("work");
    fs::create_dir_all(&workdir).unwrap();
    let result = root.join("result.json");
    let ready = root.join("db-ready");
    let go = root.join("db-go");
    let db_record = root.join("staged-db-path");
    let script = format!(
        "#!/bin/sh\nset -eu\n{}\nsession=\"${{11}}\"\ncat >/dev/null\nprintf '%s' \"$OPENCODE_DB\" > '{}'\ntouch '{}'\nwhile [ ! -f '{}' ]; do sleep 0.02; done\nprintf '{{\"type\":\"step_start\",\"sessionID\":\"%s\"}}\n' \"$session\"\nprintf '{{\"type\":\"text\",\"sessionID\":\"%s\",\"part\":{{\"text\":\"seen {transient}\"}}}}\n' \"$session\"\nprintf '{{\"type\":\"tool_use\",\"sessionID\":\"%s\",\"part\":{{\"tool\":\"{transient}\",\"state\":{{\"status\":\"error\"}}}}}}\n' \"$session\"\nprintf '{{\"type\":\"step_finish\",\"sessionID\":\"%s\",\"part\":{{\"reason\":\"stop\",\"messageID\":\"m2\",\"cost\":0,\"tokens\":{{\"input\":10,\"output\":2,\"reasoning\":0,\"cache\":{{\"read\":0,\"write\":0}}}}}}}}\n' \"$session\"\nprintf '{{\"result\":\"complete\",\"notes\":\"{transient}\"}}\n' > '{}'\n",
        ultra_export_body(),
        db_record.display(),
        ready.display(),
        go.display(),
        result.display(),
        transient = token_b,
    );
    let fake = executable(&root, "fake-opencode", &script);
    guard.set("BROKKR_OPENCODE_BIN", fake.to_str().unwrap());

    let updater = std::thread::spawn({
        let ready = ready.clone();
        let go = go.clone();
        let db_record = db_record.clone();
        move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !ready.exists() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "child never staged the DB"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let db = std::path::PathBuf::from(fs::read_to_string(&db_record).unwrap());
            for token in [token_a, token_b, token_c] {
                update_credential(&db, token);
            }
            fs::write(&go, b"go").unwrap();
        }
    });
    let scratch = tempfile::tempdir().unwrap();
    let start = ultra_seat_start(&root, &workdir, &result, scratch.path());
    let extra = ultra_args();
    let mut bodies = Vec::new();
    let complete = crate::adapters::start::run_seat_unread_with(
        &crate::drivers::opencode::auth::tests::services(),
        AdapterKind::Opencode,
        &extra,
        &start,
        None,
        &mut |body| bodies.push(body),
    );
    updater.join().unwrap();
    assert!(complete, "turn must complete: {bodies:?}");
    let wire = serde_json::to_string(&bodies).unwrap();
    for token in [token_a, token_b, token_c] {
        assert!(!wire.contains(token), "checkpoint leaked {token}: {wire}");
    }
    let tool_row = bodies
        .iter()
        .find_map(|body| match body {
            crate::Body::Checkpoint { data, .. } if data["step"] == "seat-turn" => Some(data),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected seat-turn checkpoint: {wire}"));
    assert_eq!(tool_row["tool"], "[secret:GOOGLE_AI_PLAN_CREDENTIAL]");
    assert_eq!(tool_row["turn"], 1);
    assert!(tool_row.get("status").is_none());
    let result_value = succeeded_body_result(&bodies);
    assert_eq!(result_value["notes"], "[secret:GOOGLE_AI_PLAN_CREDENTIAL]");
    let artifact = fs::read_to_string(&result).unwrap();
    for token in [token_a, token_b, token_c] {
        assert!(
            !artifact.contains(token),
            "workspace result artifact leaked {token}: {artifact}"
        );
    }
}

pub(super) fn ultra_seat_start(
    root: &Path,
    workdir: &Path,
    result: &Path,
    scratch: &Path,
) -> Value {
    let mut input = crate::drivers::opencode::launch::tests::boxed_input(workdir);
    input["feature"] = json!("test turn");
    input["phase"] = json!("work");
    input["workdir"] = json!(workdir);
    input["result_path"] = json!(result);
    input["allowed_results"] = json!(["complete"]);
    input["scratch_dir"] = json!(scratch);
    input["role_path"] = json!(root.join("role.md"));
    fs::write(root.join("role.md"), "# role\n").unwrap();
    json!({"effect_id": "effect", "attempt_id": "attempt", "input": input})
}

#[test]
fn opencode_ultra_final_invalid_or_missing_db_refuses_the_turn() {
    use crate::drivers::opencode::auth::tests::ACCESS_SECRET;
    use crate::drivers::secret_mask::StagedRefreshError;

    let (_guard, _dir, root) = ultra_env_root();
    let invalid = root.join("invalid.db");
    fs::write(&invalid, b"invalid").unwrap();
    let workdir = root.join("work");
    fs::create_dir(&workdir).unwrap();
    let external_scratch = tempfile::tempdir().unwrap();
    let exported = root.join("exported");
    for (name, action) in [
        (
            "symlink",
            format!(
                "rm \"$OPENCODE_DB\" && ln -s '{}' \"$OPENCODE_DB\"",
                invalid.display()
            ),
        ),
        (
            "invalid",
            format!("cat '{}' > \"$OPENCODE_DB\"", invalid.display()),
        ),
        ("missing", "rm -f \"$OPENCODE_DB\"".to_owned()),
    ] {
        let db_path_record = root.join(format!("db-path-{name}"));
        let result_file = root.join(format!("result-{name}.json"));
        let script = format!(
            "#!/bin/sh\nset -eu\nif [ \"$1\" = session ]; then touch '{exported}'; exit 1; fi\nsession=\"${{11}}\"\ncat >/dev/null\nprintf '{{\"type\":\"step_start\",\"sessionID\":\"%s\"}}\\n' \"$session\"\nprintf '{{\"type\":\"text\",\"sessionID\":\"%s\",\"part\":{{\"text\":\"notes {secret}\"}}}}\\n' \"$session\"\nprintf '{{\"type\":\"step_finish\",\"sessionID\":\"%s\",\"part\":{{\"reason\":\"stop\",\"messageID\":\"m2\",\"cost\":0,\"tokens\":{{\"input\":10,\"output\":2,\"reasoning\":0,\"cache\":{{\"read\":0,\"write\":0}}}}}}}}\\n' \"$session\"\nprintf '{{\"result\":\"complete\",\"notes\":\"{secret}\"}}\\n' > '{result}'\nprintf '%s' \"$OPENCODE_DB\" > '{record}'\n{action}\n",
            exported = exported.display(),
            secret = ACCESS_SECRET,
            result = result_file.display(),
            record = db_path_record.display(),
        );
        let fake = executable(&root, &format!("fake-{name}"), &script);
        let mut input = crate::drivers::opencode::launch::tests::boxed_input(&workdir);
        input["result_path"] = json!(result_file);
        input["scratch_dir"] = json!(external_scratch.path());
        let seat = ultra_seat();
        let (ctx, plan) = ultra_plan(
            &root,
            &format!("managed-{name}"),
            fake.to_str().unwrap(),
            &seat,
            &workdir,
            &input,
        );
        let db = plan.store.database();
        let error = match invoke(plan, &ctx, None, None, &mut |_| {}) {
            Err(TurnError::StagedRefresh(error)) => error,
            Err(other) => panic!("{name}: unexpected error: {other}"),
            Ok(_) => panic!("{name}: expected staged refresh refusal"),
        };
        assert_eq!(error, StagedRefreshError::InvalidContent { path: db });
        assert!(
            !exported.exists(),
            "{name}: session export ran after tampering"
        );
        assert!(!error.to_string().contains(ACCESS_SECRET));
    }
}

#[test]
fn opencode_ultra_launch_refusals_keep_their_typed_driver_errors() {
    use crate::drivers::opencode::auth::StageError;
    let mut guard = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let empty_xdg = root.join("empty-xdg");
    fs::create_dir(&empty_xdg).unwrap();
    guard.set("XDG_DATA_HOME", empty_xdg.to_str().unwrap());
    let seat = ultra_seat();
    let unboxed_input = json!({"scratch_dir": root.join("scratch")});
    let unboxed = ultra_context("opencode", &seat, root, &unboxed_input);
    let Err(DriverError::OpencodeUltraUnboxed) = OpencodeDriver.plan_launch(&unboxed, false) else {
        panic!("unboxed Ultra launch must keep its typed refusal");
    };
    let external_scratch = tempfile::tempdir().unwrap();
    let mut boxed = crate::drivers::opencode::launch::tests::boxed_input(root);
    boxed["scratch_dir"] = json!(external_scratch.path());
    let boxed_ctx = ultra_context("opencode", &seat, root, &boxed);
    let missing = LaunchContext {
        services: crate::DriverServices::default(),
        ..boxed_ctx.clone()
    };
    for probe in [false, true] {
        let Err(error @ DriverError::OpencodeUltraCredential(StageError::MissingService)) =
            OpencodeDriver.plan_launch(&missing, probe)
        else {
            panic!("an Ultra seat without its service must refuse before credential lookup");
        };
        assert_eq!(
            error.to_string(),
            "opencode google-ai-plan requires an OpenCode seat state service"
        );
    }
    let error = match OpencodeDriver.plan_launch(&boxed_ctx, false) {
        Ok(_) => panic!("missing operator DB must refuse"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        DriverError::OpencodeUltraCredential(StageError::SignIn)
    ));
    assert!(error.to_string().contains("not_logged_in"));
}

fn assert_staged_probe_refusal(
    plan: Plan,
    ctx: &LaunchContext<'_>,
    probe_clean: crate::adapters::spawn::CleanVersionProbeFn,
) {
    use crate::drivers::secret_mask::StagedRefreshError;

    let db = plan.store.database();
    let result = crate::drivers::invoke_planned_with(
        &OpencodeDriver,
        plan,
        ctx,
        &mut DriverRun::new(
            &mut ProbeAnswer::new(false),
            &mut |_| {},
            &mut |_| unreachable!(),
        ),
        probe_clean,
    );
    assert!(matches!(
        result,
        Err(DriverError::OpencodeStagedRefresh(StagedRefreshError::InvalidContent { path }))
            if path == db
    ));
    assert!(!db.exists());
}

mod staged;

#[test]
fn opencode_ultra_staged_refresh_refusals_stay_typed_at_driver_boundary() {
    use crate::drivers::secret_mask::StagedRefreshError;

    let (_guard, _dir, root) = ultra_env_root();
    let workdir = root.join("work");
    fs::create_dir(&workdir).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let seat = ultra_seat();

    let turn_script = format!(
        "#!/bin/sh\nset -eu\n{}\nsession=\"${{11}}\"\ncat >/dev/null\nrm -f \"$OPENCODE_DB\"\n",
        ultra_export_body()
    );
    let fake = executable(&root, "fake-turn-refresh", &turn_script);
    let mut input = crate::drivers::opencode::launch::tests::boxed_input(&workdir);
    input["scratch_dir"] = json!(scratch.path());
    let (ctx, plan) = ultra_plan(
        &root,
        "managed-turn",
        fake.to_str().unwrap(),
        &seat,
        &workdir,
        &input,
    );
    let turn_path = Path::new(&plan.env["OPENCODE_DB"]).to_path_buf();
    let err = match execute_opencode(plan, &ctx, Some("2.6.4".into())) {
        Err(error) => error,
        Ok(_) => panic!("staged database loss must refuse the turn"),
    };
    assert!(
        matches!(
            &err,
            DriverError::OpencodeStagedRefresh(StagedRefreshError::InvalidContent { path })
                if path == &turn_path
        ),
        "turn loss must keep the typed opencode staged-refresh refusal: {err:?}"
    );

    let probe_script = "#!/bin/sh\nset -eu\nif [ \"$1\" = --version ]; then\n  rm -f \"$OPENCODE_DB\"\n  printf 'opencode v2.6.4\\n'\n  exit 0\nfi\nexit 9\n";
    let probe = executable(&root, "fake-probe-refresh", probe_script);
    input[brokkr_protocol::native_controls::SERVING_INPUTS]["isolation"]["measured_versions"] =
        json!(["2.6.4"]);
    let (ctx, plan) = ultra_plan(
        &root,
        "managed-probe",
        probe.to_str().unwrap(),
        &seat,
        &workdir,
        &input,
    );
    let probe_path = Path::new(&plan.env["OPENCODE_DB"]).to_path_buf();
    assert_staged_probe_refusal(plan, &ctx, crate::adapters::spawn::observed_version_clean);
    assert_ne!(turn_path, probe_path);
}
