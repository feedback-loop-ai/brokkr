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

fn with_context<T>(
    root: &Path,
    bin: &Path,
    prompt: &str,
    run: impl FnOnce(LaunchContext<'_>) -> T,
) -> T {
    let input = json!({"scratch_dir": root.join("scratch")});
    let extra = ["-m", QWEN, "--variant", "high"].map(str::to_string);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    run(LaunchContext {
        bin: bin.to_str().unwrap(),
        seat: &seat,
        prompt,
        workdir: root.to_str().unwrap(),
        input: &input,
        session: None,
        bindings: &[],
        idempotency_key: None,
    })
}

fn invoke_at(root: &Path, bin: &Path, prompt: &str) -> Result<Invocation, TurnError> {
    with_context(root, bin, prompt, |ctx| {
        let plan = Plan::build(&ctx, &root.join("managed"))?;
        invoke(plan, &ctx, None, &mut |_| {})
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
        invoke(plan, &ctx, None, &mut |_| {})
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
        let mut rows = Vec::new();
        let outcome = invoke(plan, &ctx, None, &mut |event| rows.push(event.row.clone()));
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

fn cold_decline_with_secret(secret: &str) -> (Result<Invocation, TurnError>, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fake = executable(root, "bad-stream", "#!/bin/sh\nprintf 'invalid JSON\\n'\n");
    with_context(root, &fake, "", |ctx| {
        let bindings = [binding("REFUSAL", secret)];
        let ctx = LaunchContext {
            session: Some(SESSION),
            bindings: &bindings,
            ..ctx
        };
        let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        let mut rows = Vec::new();
        let outcome = invoke(plan, &ctx, None, &mut |event| rows.push(event.row.clone()));
        (outcome, rows)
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
        assert!(matches!(
            check_bindings(&[binding(name, "value")], &env, key),
            Err(TurnError::Binding(found)) if found == name
        ));
    }
    check_bindings(
        &[binding(key, "value"), binding("TOKEN", "value")],
        &env,
        key,
    )
    .unwrap();
}

#[test]
fn the_clean_spawn_path_requires_an_executable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        spawn_fed_clean(&[], "", dir.path(), &BTreeMap::new(), &[]),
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
            bindings: &bindings,
            seat: &seat,
            ..ctx
        };
        assert!(matches!(
            OpencodeDriver.plan_launch(&unverified, false),
            Err(DriverError::MaskedOpencode(words))
                if words == "opencode model '[secret:REDACT]' does not offer effort 'unverified'"
        ));

        let bindings = [binding("REDACT", "unreadable")];
        let ctx = LaunchContext {
            bindings: &bindings,
            ..ctx
        };
        let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        let mut probe = ProbeAnswer::new(false);
        let mut emit = |_: &Emitted| {};
        let mut stage = |_: &str| unreachable!();
        let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
        assert!(matches!(
            OpencodeDriver.execute(plan, &ctx, &mut run),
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
            bindings: &state_bindings,
            ..ctx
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
            bindings: &bad_bindings,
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
            invoke(plan, &ctx, None, &mut |_| {}),
            Err(TurnError::Launch(LaunchError::Service(path))) if path == state
        ));
    });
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
fn opencode_refuses_preexisting_result_files_and_clears_warm_results() {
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

    clear_result(None).unwrap();
    clear_result(Some(&missing)).unwrap();
    clear_result(Some(&existing)).unwrap();
    assert!(!existing.exists());

    // A pre-existing result_path refuses before spawning any child.
    std::fs::write(&existing, r#"{"result":"complete","notes":"stale"}"#).unwrap();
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
        bin: bin.to_str().unwrap(),
        seat: &seat,
        workdir: root.to_str().unwrap(),
        input: &input,
        prompt: "Reply READY",
        session: None,
        bindings: &[],
        idempotency_key: None,
    };
    let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
    assert!(matches!(
        invoke(plan, &ctx, None, &mut |_| {}),
        Err(TurnError::StaleResult)
    ));
    assert!(!marker.exists(), "child must not spawn with a stale result");
}

#[test]
fn opencode_clear_result_refuses_non_files_with_typed_reasons() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let existing = root.join("result.json");
    let subdir = root.join("dir");
    let link = root.join("link.json");
    let sock = root.join("result.sock");
    let locked = root.join("locked");
    let locked_file = locked.join("result.json");
    std::fs::write(&existing, "{}").unwrap();
    std::fs::create_dir(&subdir).unwrap();
    symlink(&existing, &link).unwrap();
    let _listener = UnixListener::bind(&sock).unwrap();
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(&locked_file, "{}").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();

    for (path, kind, label) in [
        (&subdir, ResultEntryKind::Directory, "directory"),
        (&link, ResultEntryKind::Symlink, "symbolic link"),
        (&sock, ResultEntryKind::Other, "special file"),
    ] {
        assert!(matches!(
            require_absent(Some(path)),
            Err(TurnError::NonFileResult(got)) if got == kind
        ));
        let err = clear_result(Some(path)).unwrap_err();
        assert!(matches!(err, TurnError::NonFileResult(got) if got == kind));
        assert_eq!(
            err.to_string(),
            format!("opencode result path holds a {label}, not a regular file")
        );
    }
    assert!(
        link.symlink_metadata().is_ok(),
        "symlink must not be removed"
    );
    assert!(matches!(
        clear_result(Some(&existing.join("child"))),
        Err(TurnError::ClearResult(_))
    ));
    let locked_err = clear_result(Some(&locked_file)).unwrap_err();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(locked_err, TurnError::ClearResult(_)));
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

#[test]
fn opencode_tracked_warm_turn_refuses_unsettled_tree_and_cleans_up_errors() {
    use crate::adapters::spawn::{
        feed_tracked_builder, harness_command_clean, spawn_fed_tracked, FoldDisposition,
        TrackedConcludeError,
    };
    use crate::process::Unsettled;

    const TEST: &str = "adapters::opencode::tests::invocation::opencode_tracked_warm_turn_refuses_unsettled_tree_and_cleans_up_errors";
    if !crate::process::in_its_own_engine(TEST) {
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tracked = |args: &[&str]| {
        let argv: Vec<String> = args.iter().map(|s| (*s).into()).collect();
        let builder = harness_command_clean(&argv, root, &BTreeMap::new(), &[]).unwrap();
        spawn_fed_tracked(builder, "").unwrap()
    };

    assert!(matches!(
        harness_command_clean(&[], root, &BTreeMap::new(), &[]),
        Err(HarnessCommandRefusal::Empty)
    ));

    let refuse_thread = |_| Err(io::Error::other("no thread"));
    assert!(matches!(
        feed_tracked_builder(
            std::process::Command::new("true"),
            "",
            refuse_thread,
            |_| unreachable!(),
        ),
        Err(Unstarted::Stderr(_))
    ));
    assert!(matches!(
        feed_tracked_builder(
            std::process::Command::new("true"),
            "",
            |job| std::thread::Builder::new().spawn(job),
            refuse_thread,
        ),
        Err(Unstarted::Prompt(_))
    ));

    // Dropping an unconcluded TrackedFedChild ends and reaps its child cleanly.
    drop(tracked(&["sh", "-c", "exec sleep 30"]));

    // Stopped disposition ends the child tree immediately.
    let (code, stderr) = tracked(&["sh", "-c", "exec sleep 30"])
        .conclude(FoldDisposition::Stopped)
        .unwrap();
    assert_eq!(code, None);
    let _ = stderr.take(true);

    // An unsettled process tree refuses the turn with a typed error.
    let err = tracked(&["true"])
        .conclude_with(FoldDisposition::ObservedOutcome, |launched| {
            let _ = launched.end();
            Err(Unsettled::Descendants { pids: vec![42] })
        })
        .err()
        .unwrap();
    let turn_err = TurnError::from(err);
    assert!(matches!(
        &turn_err,
        TurnError::Tracked(TrackedConcludeError::Unsettled(Unsettled::Descendants { pids }))
            if pids == &[42]
    ));
    assert!(
        turn_err.to_string().contains("descendants 42"),
        "{turn_err}"
    );

    // Warm-turn stream_turn paths: missing binary, success, and prompt BrokenPipe.
    let run_warm = |bin: &Path, prompt: &str| {
        with_context(root, bin, prompt, |ctx| {
            let mut plan = Plan::build(&ctx, &root.join("managed")).unwrap();
            plan.offered = Some(SESSION.into());
            let mut fold = Fold::default();
            stream_turn(&plan, &ctx, &mut fold, &mut |_| {})
        })
    };
    with_context(root, &root.join("unused"), "", |ctx| {
        let mut plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        plan.offered = Some(SESSION.into());
        plan.argv.clear();
        let mut fold = Fold::default();
        assert!(matches!(
            stream_turn(&plan, &ctx, &mut fold, &mut |_| {}),
            Err(TurnError::Spawn(Unstarted::Command(
                HarnessCommandRefusal::Empty
            )))
        ));
    });
    assert!(matches!(
        run_warm(&root.join("missing-opencode"), ""),
        Err(TurnError::Spawn(Unstarted::Spawn(error))) if error.kind() == io::ErrorKind::NotFound
    ));
    let ok_warm = executable(root, "ok-warm", "#!/bin/sh\ncat >/dev/null\n");
    let turn = run_warm(&ok_warm, "hi").unwrap();
    assert_eq!(turn.exit_code, 0);
    assert!(turn.clean);
    let closed = executable(root, "closed-stdin-warm", "#!/bin/sh\nexec 0<&-\n");
    let big = "P".repeat(262_144);
    assert!(matches!(
        run_warm(&closed, &big),
        Err(TurnError::Tracked(TrackedConcludeError::Conclude(
            ConcludeError::Unstarted(Unstarted::Prompt(error))
        ))) if error.kind() == io::ErrorKind::BrokenPipe
    ));
}
