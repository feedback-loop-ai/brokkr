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
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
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
    fs::write(root.join("stream.ndjson"), rows).unwrap();
    fs::write(root.join("export.json"), exported()).unwrap();
    let fake = executable(
        root,
        "fake-opencode",
        &format!("#!/bin/sh\nset -eu\n{body}\n"),
    );
    invoke_at(root, &fake, "Reply READY")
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
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
            ..ctx.clone()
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
        "error": {"name": "APIError", "data": {"statusCode": 429}}
    });
    for (rows, class, status, words) in [
        (
            rate_limited.to_string(),
            RefusalClass::RateLimit,
            Some(429),
            "opencode reported APIError (HTTP 429)",
        ),
        (
            record!("bad-key", "ndjson").into(),
            RefusalClass::Other,
            Some(401),
            "opencode reported APIError (HTTP 401)",
        ),
        (
            record!("no-key-named", "ndjson").into(),
            RefusalClass::Other,
            None,
            "opencode reported UnknownError: model 'alibaba-token-plan/qwen4-max' was not found or ALIBABA_TOKEN_PLAN_API_KEY is unset",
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
        "error": {"name": "APIError", "data": {"statusCode": 429}}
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
        "error": {"name": "UnknownError", "data": {"message": "Unexpected server error. Check server logs for details."}}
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

    let body = r#"if [ "$1" = export ]; then cat export.json; exit 7; fi
cat stream.ndjson"#;
    assert!(matches!(run_stream(stream(), body), Err(TurnError::Export)));
    let answered = run_stream(stream(), &body.replace("exit 7", "exit 0")).unwrap();
    assert_eq!(answered.answer, Some(json!("READY")));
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
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
            seat: &seat,
            ..ctx.clone()
        };
        assert!(matches!(
            OpencodeDriver.plan_launch(&unverified, false),
            Err(DriverError::MaskedOpencode(words))
                if words == "opencode model '[secret:REDACT]' does not offer effort 'unverified'"
        ));

        let ctx = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
                "REDACT",
                "unreadable",
            )]),
            ..ctx.clone()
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
    });
}

#[test]
fn opencode_refuses_to_retract_a_masked_unknown_session() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let fake = executable(
        &root,
        "missing-session",
        "#!/bin/sh\n[ \"$1\" = export ] || exit 2\nprintf 'Error: Session not found\\n' >&2\nexit 1\n",
    );
    with_context(&root, &fake, "", |ctx| {
        let mut input = kept_rejoin_input(&root);
        let managed = root.join("managed");
        let cold = Plan::build(
            &LaunchContext {
                input: &input,
                ..ctx.clone()
            },
            &managed,
        )
        .unwrap();
        fs::write(&cold.env["OPENCODE_DB"], "").unwrap();
        let mut export: Value = serde_json::from_str(exported()).unwrap();
        export["info"]["directory"] = json!(root);
        cold.store
            .publish(&serde_json::to_vec(&export).unwrap())
            .unwrap();
        input["resume_context"]["owned_target"] = json!({
            "provider_id": SESSION, "persistence_locator": SESSION, "persistence_home": cold.store.home
        });
        drop(cold);

        let bindings = [binding("SESSION", SESSION)];
        let ctx = LaunchContext {
            input: &input,
            session: Some(SESSION),
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
            ..ctx.clone()
        };
        let plan = Plan::build(&ctx, &managed).unwrap();
        assert_eq!(plan.offered.as_deref(), Some(SESSION), "{:?}", plan.decline);

        let mut rows = Vec::new();
        let outcome = invoke(plan, &ctx, Some(REJOIN.version.into()), &mut |event| {
            rows.push(event.row.clone());
        });
        assert!(matches!(outcome, Err(TurnError::MaskedAddress)));
        assert!(rows.is_empty());
    });
}

fn kept_rejoin_input(root: &Path) -> Value {
    use crate::adapter_data::KEPT_SESSION_HOME;
    use crate::drivers::opencode::launch::tests::durable_attempt;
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
fn opencode_only_classifies_a_missing_session_on_a_rejoin() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fake = executable(
        root,
        "opencode",
        r#"#!/bin/sh
if [ -f report-missing ]; then printf 'Error: Session not found\n' >&2; fi
exit 1
"#,
    );
    let marker = root.join("report-missing");
    fs::write(&marker, "").unwrap();
    with_context(root, &fake, "", |ctx| {
        let mut plan = Plan::build(&ctx, &root.join("managed")).unwrap();
        for offered in [None, Some(SESSION.to_owned())] {
            plan.offered = offered;
            match (plan.offered.as_deref(), run_turn(&plan, &ctx, &mut |_| {})) {
                (None, Ok(TurnOutcome::Refused(invocation))) => {
                    assert_eq!(invocation.exit_code, 1);
                    assert_eq!(invocation.answer, None);
                }
                (Some(SESSION), Err(TurnError::UnknownSession(id))) => assert_eq!(id, SESSION),
                _ => panic!("a missing-session diagnostic was misclassified"),
            }
        }
        fs::remove_file(&marker).unwrap();
        let invocation = match run_turn(&plan, &ctx, &mut |_| {}) {
            Ok(TurnOutcome::Refused(invocation)) => invocation,
            _ => panic!("a plain exit on rejoin must carry its exit code"),
        };
        assert_eq!(invocation.exit_code, 1);
        assert_eq!(invocation.answer, None);
    });
}
