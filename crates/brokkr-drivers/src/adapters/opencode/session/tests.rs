use super::*;
use crate::adapters::tests::binding;
use crate::adapters::Step;

fn spawn_quiet(bin: &str) -> Spawned {
    let mut cmd = std::process::Command::new(bin);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::process::spawned::spawn(&mut cmd).unwrap()
}

#[test]
fn finish_export_classifies_stdout_bounds_exit_timeout_and_stderr_end() {
    use crate::adapters::spawn::{capture_reader, capture_settled_probe};
    use crate::drivers::tests::helpers::executable;

    let dir = tempfile::tempdir().unwrap();
    let ok_bin = executable(
        dir.path(),
        "ok",
        "#!/bin/sh
exit 0
",
    );
    let hang_bin = executable(
        dir.path(),
        "hang",
        "#!/bin/sh
exec sleep 30
",
    );
    let far = MonoInstant::now().saturating_add(Duration::from_secs(5));
    let spawn = spawn_quiet;

    // Normal exit with complete stdout and EOF stderr succeeds.
    let mut child = spawn(&ok_bin);
    let out = finish_export(
        &mut child,
        capture_reader(std::io::empty()),
        BoundedStdout::Complete(b"ok".to_vec()),
        far,
        false,
        "ses_1",
    )
    .unwrap();
    assert_eq!(out, b"ok");

    // Normal exit whose stderr never reaches EOF within the bound returns Export.
    let mut child = spawn(&ok_bin);
    let (stderr, probe) = capture_settled_probe();
    let err = finish_export(
        &mut child,
        stderr,
        BoundedStdout::Complete(b"ok".to_vec()),
        MonoInstant::now().saturating_add(Duration::from_millis(20)),
        false,
        "ses_1",
    )
    .unwrap_err();
    probe.assert_settled();
    assert!(matches!(err, TurnError::Export), "{err:?}");

    // Closed stdout followed by a child that hangs past the deadline returns ExportTimedOut.
    let mut child = spawn(&hang_bin);
    let err = finish_export(
        &mut child,
        capture_reader(std::io::empty()),
        BoundedStdout::Complete(b"ok".to_vec()),
        MonoInstant::now().saturating_add(Duration::from_millis(50)),
        false,
        "ses_1",
    )
    .unwrap_err();
    assert!(matches!(err, TurnError::ExportTimedOut), "{err:?}");

    // TimedOut, ExceededCap and ReadError each kill the child and return their typed error.
    let run_bound = |read| {
        let mut child = spawn(&hang_bin);
        finish_export(
            &mut child,
            capture_reader(std::io::empty()),
            read,
            far,
            false,
            "ses_1",
        )
        .unwrap_err()
    };
    let err = run_bound(BoundedStdout::TimedOut);
    assert!(matches!(err, TurnError::ExportTimedOut), "{err:?}");
    assert_eq!(
        err.to_string(),
        "opencode export timed out before finishing"
    );

    let err = run_bound(BoundedStdout::ExceededCap);
    assert!(matches!(err, TurnError::ExportTooLarge), "{err:?}");
    assert_eq!(
        err.to_string(),
        format!("opencode export exceeded the {TRANSCRIPT_SOURCE_CAP}-byte size bound")
    );

    let err = run_bound(BoundedStdout::ReadError);
    assert!(matches!(err, TurnError::Export), "{err:?}");
    assert_eq!(
        err.to_string(),
        "opencode export could not be read for the turn"
    );
}

#[test]
fn opencode_refuses_to_publish_a_masked_launch_row_with_a_clean_address() {
    let transcript = Transcript::none();
    let launch = Emitted::new(Step::HarnessStarted, serde_json::json!({"launch": "cold"}));
    assert!(matches!(
        check_address(&launch, &transcript, &[binding("LAUNCH", "cold")]),
        Err(TurnError::MaskedAddress)
    ));
}

#[test]
fn opencode_refuses_to_publish_a_masked_session_address_with_a_clean_launch_row() {
    let home = PathBuf::from("/owned/open-code");
    let id = "ses_d9fec988dffegkFyftU7NRmQvj";
    let transcript = Transcript::opencode(home, id.into());
    let launch = Emitted::new(Step::HarnessStarted, serde_json::json!({"launch": "cold"}));
    assert!(matches!(
        check_address(&launch, &transcript, &[binding("SESSION", id)]),
        Err(TurnError::MaskedAddress)
    ));
}

#[test]
fn the_kept_export_directory_must_be_absolute_and_clean() {
    use crate::adapters::opencode::tests::{exported, QWEN};
    use crate::drivers::opencode::launch::tests::plan_in;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let plan = plan_in(
        root,
        root.to_str().unwrap(),
        &["-m", QWEN, "--variant", "high"],
        &json!({}),
        None,
    )
    .unwrap();
    let mut export: serde_json::Value = serde_json::from_str(exported()).unwrap();
    let id = export["info"]["id"].as_str().unwrap().to_owned();
    for invalid in [
        json!({"directory": "relative"}),
        json!({"directory": "/control\ncharacter"}),
        json!({}),
    ] {
        export["info"]["location"] = invalid.clone();
        plan.store
            .publish(&serde_json::to_vec(&export).unwrap())
            .unwrap();
        assert!(
            matches!(kept_directory(&plan.store, &id), Err(LaunchError::Target)),
            "{invalid:?}"
        );
    }
    export["info"]["location"] = json!({"directory": root});
    plan.store
        .publish(&serde_json::to_vec(&export).unwrap())
        .unwrap();
    assert_eq!(kept_directory(&plan.store, &id).unwrap(), root);
}

#[test]
fn opencode_refuses_to_emit_a_masked_decline() {
    let mut rows = Vec::new();
    let refusal = emit_decline(&[binding("REFUSAL", "unsupported-resume")], &mut rows);
    assert!(matches!(refusal, Err(TurnError::MaskedAddress)));
    assert!(rows.is_empty());
    emit_decline(&[], &mut rows).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["resume_refusal"], "unsupported-resume");
}

fn empty_ctx<'a>(
    bin: &'a str,
    seat: &'a crate::drivers::SeatArgv,
    workdir: &'a str,
    input: &'a serde_json::Value,
) -> LaunchContext<'a> {
    LaunchContext {
        services: crate::DriverServices::default(),
        bin,
        seat,
        prompt: "p",
        workdir,
        input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    }
}

fn emit_decline(
    bindings: &[secret::BoundSecret],
    rows: &mut Vec<serde_json::Value>,
) -> Result<(), TurnError> {
    crate::drivers::kept_rejoin::publish_decline(
        super::super::AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        Some(&Decline::Unsupported),
        bindings,
        |row| rows.push(row.row.clone()),
        TurnError::MaskedAddress,
    )
}

fn qwen_test_plan() -> (tempfile::TempDir, PathBuf, Plan, crate::drivers::SeatArgv) {
    use crate::adapters::opencode::tests::QWEN;
    use crate::drivers::opencode::launch::tests::plan_in;
    use crate::drivers::SeatArgv;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let plan = plan_in(
        &root,
        root.to_str().unwrap(),
        &["-m", QWEN, "--variant", "high"],
        &serde_json::json!({}),
        None,
    )
    .unwrap();
    let extra = ["-m", QWEN, "--variant", "high"].map(str::to_string);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    (dir, root, plan, seat)
}

#[test]
fn export_bytes_with_bounds_stdout_size_and_time() {
    use crate::drivers::tests::helpers::executable;
    use serde_json::json;

    let (_dir, root, plan, seat) = qwen_test_plan();
    let input = json!({});

    // Size cap breach returns ExportTooLarge.
    let big = executable(
        &root,
        "big-export",
        "#!/bin/sh
printf '0123456789abcdef'
",
    );
    let ctx = empty_ctx(&big, &seat, root.to_str().unwrap(), &input);
    let err = export_bytes_with(
        &plan,
        &ctx,
        "ses_1",
        None,
        ExportLimits {
            deadline: Duration::from_secs(5),
            output_cap: 8,
        },
    )
    .unwrap_err();
    assert!(matches!(err, TurnError::ExportTooLarge), "{err:?}");
    assert_eq!(
        err.to_string(),
        format!("opencode export exceeded the {TRANSCRIPT_SOURCE_CAP}-byte size bound")
    );

    // Wall-clock breach returns ExportTimedOut promptly.
    let hung = executable(
        &root,
        "hung-export",
        "#!/bin/sh
exec sleep 30
",
    );
    let hung_ctx = LaunchContext { bin: &hung, ..ctx };
    let err = export_bytes_with(
        &plan,
        &hung_ctx,
        "ses_1",
        None,
        ExportLimits {
            deadline: Duration::from_millis(120),
            output_cap: EXPORT_OUTPUT_CAP,
        },
    )
    .unwrap_err();
    assert!(matches!(err, TurnError::ExportTimedOut), "{err:?}");
    assert_eq!(
        err.to_string(),
        "opencode export timed out before finishing"
    );
}

#[test]
fn preflight_decline_classifies_only_history_and_store_mismatches() {
    let declines = [
        TurnError::ExportMissing,
        TurnError::ExportSession,
        TurnError::ExportDirectory,
        TurnError::ExportHistory,
        TurnError::ExportModel,
        TurnError::Substitution {
            expected: "a".into(),
            served: "b".into(),
        },
        TurnError::Keep(std::io::Error::new(std::io::ErrorKind::NotFound, "gone")),
    ];
    for error in &declines {
        assert!(is_preflight_decline(error), "{error:?}");
    }
    let refusals = [
        TurnError::Export,
        TurnError::ExportSpawn,
        TurnError::ExportTimedOut,
        TurnError::ExportTooLarge,
        TurnError::Spawn(crate::adapters::spawn::Unstarted::Stderr(
            std::io::Error::new(std::io::ErrorKind::WouldBlock, "eagain"),
        )),
        TurnError::ConfigWarning,
        TurnError::HandsUnavailable("brokkr".into()),
        TurnError::SoftDenial,
        TurnError::Launch(LaunchError::Service(PathBuf::from("/state/service.json"))),
    ];
    for error in &refusals {
        assert!(!is_preflight_decline(error), "{error:?}");
    }
}

#[test]
fn failed_export_classifies_recorded_session_not_found_and_other_stderr() {
    let recorded = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../docs/evidence/adapters/opencode-cli-2-5/export-no-standalone-autostart.stderr",
    ))
    .unwrap();
    let id = "ses_d94c7d995ffezWxu98z45EtZ3X";
    assert!(matches!(
        failed_export(&recorded, id),
        TurnError::ExportMissing
    ));
    assert!(matches!(
        failed_export(b"\x1b[31mSession not found: ses_abc\x1b[0m\n", "ses_abc"),
        TurnError::ExportMissing
    ));
    for stderr in [
        &b""[..],
        b"sqlite error: database is locked\n",
        b"Session not found: ses_abcd\n",
        b"Session not found: ses_abc (sqlite open failed)\n",
        b"sqlite failed opening /db/Session not found: ses_abc\n",
    ] {
        assert!(
            matches!(failed_export(stderr, "ses_abc"), TurnError::Export),
            "{stderr:?}"
        );
    }
}

fn warm_export_fixture() -> (String, PathBuf, String, Export, Vec<u8>, serde_json::Value) {
    use crate::adapters::opencode::tests::{history_export, RESUME_ID};

    let before_val = history_export(3);
    let after_val = history_export(6);
    let id = RESUME_ID.to_owned();
    let dir = PathBuf::from(
        before_val["info"]["location"]["directory"]
            .as_str()
            .unwrap(),
    );
    let msg_id = after_val["messages"][4]["id"].as_str().unwrap().to_owned();
    let before_bytes = serde_json::to_vec(&before_val).unwrap();
    let before = Export::read(&before_bytes, &id).unwrap();
    (id, dir, msg_id, before, before_bytes, after_val)
}

#[test]
fn check_warm_declines_every_export_mismatch_and_propagates_non_export_errors() {
    use serde_json::json;

    let (id, dir, msg_id, before, before_bytes, after_val) = warm_export_fixture();
    let after_bytes = serde_json::to_vec(&after_val).unwrap();

    assert!(matches!(
        Export::check_warm(
            Err(TurnError::ConfigWarning),
            &id,
            &dir,
            &before,
            Some(&msg_id),
        ),
        Err(TurnError::ConfigWarning)
    ));
    assert!(matches!(
        Export::check_warm(Ok(after_bytes.clone()), &id, &dir, &before, Some(&msg_id)),
        Ok(WarmExport::Confirmed(_, _))
    ));

    let mut wrong_id = after_val.clone();
    wrong_id["info"]["id"] = json!("ses_other");
    let mut wrong_dir = after_val.clone();
    wrong_dir["info"]["location"]["directory"] = json!("/elsewhere");
    let mut empty_history = after_val.clone();
    empty_history["messages"] = json!([]);

    use super::super::WarmMismatch;
    use crate::adapters::spawn::Unstarted;
    let msg = Some(msg_id.as_str());
    let cases = [
        (Err(TurnError::ExportMissing), msg, WarmMismatch::Missing),
        (
            Err(TurnError::Spawn(Unstarted::Stderr(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "eagain",
            )))),
            msg,
            WarmMismatch::Spawn,
        ),
        (
            Err(TurnError::Spawn(Unstarted::Spawn(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "missing",
            )))),
            msg,
            WarmMismatch::Spawn,
        ),
        (Err(TurnError::ExportTimedOut), msg, WarmMismatch::TimedOut),
        (Err(TurnError::ExportTooLarge), msg, WarmMismatch::TooLarge),
        (Err(TurnError::Export), msg, WarmMismatch::Unreadable),
        (Ok(b"{not json".to_vec()), msg, WarmMismatch::Unreadable),
        (
            Ok(serde_json::to_vec(&wrong_id).unwrap()),
            msg,
            WarmMismatch::Session,
        ),
        (
            Ok(serde_json::to_vec(&wrong_dir).unwrap()),
            msg,
            WarmMismatch::Directory,
        ),
        (
            Ok(serde_json::to_vec(&empty_history).unwrap()),
            msg,
            WarmMismatch::History,
        ),
        (Ok(before_bytes), msg, WarmMismatch::Turn),
        (Ok(after_bytes), None, WarmMismatch::Turn),
    ];
    for (input, message, expected) in cases {
        let res = Export::check_warm(input, &id, &dir, &before, message);
        assert!(
            matches!(res, Ok(WarmExport::Declined(got)) if got == expected),
            "expected {expected:?}"
        );
    }
}

#[test]
fn check_warm_declines_rewritten_history_with_same_prefix_length() {
    use super::super::WarmMismatch;
    use serde_json::json;

    let (id, dir, msg_id, before, _, after_val) = warm_export_fixture();
    let mut rewritten = after_val.clone();
    rewritten["messages"][0]["text"] = json!("The code word is FALCON. Reply only OK.");
    assert_eq!(
        rewritten["messages"].as_array().unwrap().len(),
        after_val["messages"].as_array().unwrap().len()
    );
    assert!(matches!(
        Export::check_warm(
            Ok(serde_json::to_vec(&rewritten).unwrap()),
            &id,
            &dir,
            &before,
            Some(&msg_id),
        ),
        Ok(WarmExport::Declined(WarmMismatch::History))
    ));
}

#[test]
fn check_warm_declines_missing_location_or_no_model_directory_mismatch() {
    use super::super::WarmMismatch;
    use crate::adapters::opencode::tests::{history_export, RESUME_ID};
    use serde_json::json;

    let before_val = history_export(3);
    let mut no_loc = history_export(6);
    let id = RESUME_ID.to_owned();
    let dir = PathBuf::from(
        before_val["info"]["location"]["directory"]
            .as_str()
            .unwrap(),
    );
    let msg_id = no_loc["messages"][4]["id"].as_str().unwrap().to_owned();
    let before = Export::read(&serde_json::to_vec(&before_val).unwrap(), &id).unwrap();

    no_loc["info"].as_object_mut().unwrap().remove("location");
    assert!(matches!(
        Export::check_warm(
            Ok(serde_json::to_vec(&no_loc).unwrap()),
            &id,
            &dir,
            &before,
            Some(&msg_id),
        ),
        Ok(WarmExport::Declined(WarmMismatch::Directory))
    ));
    let no_model_raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evidence/adapters/opencode-cli-2-5/export-key-no-model.json"),
    )
    .unwrap();
    let mut no_model: serde_json::Value = serde_json::from_str(&no_model_raw).unwrap();
    assert!(no_model["info"].get("model").is_none());
    assert!(no_model["info"].get("directory").is_none());
    no_model["info"]["id"] = json!(id);
    no_model["info"]["location"]["directory"] = json!("/elsewhere");
    assert!(matches!(
        Export::check_warm(
            Ok(serde_json::to_vec(&no_model).unwrap()),
            &id,
            &dir,
            &before,
            Some(&msg_id),
        ),
        Ok(WarmExport::Declined(WarmMismatch::Directory))
    ));
}

#[test]
fn decline_after_turn_emits_retraction_before_a_masked_decline_fails() {
    let retraction = checked_retraction(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        "ses_d93c7d09dffeMItcDPT6eIL1Pc",
        "2.6.4",
        &[],
        TurnError::MaskedAddress,
    )
    .unwrap();
    let decline = Decline::instance_changed(TurnError::ExportHistory);
    let mut emitted = Vec::new();
    let result = decline_after_turn(
        &retraction,
        &decline,
        &crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
            "TOKEN",
            "instance-changed",
        )]),
        &mut |row| emitted.push(row.step),
    );
    assert!(matches!(result, Err(TurnError::MaskedAddress)));
    assert_eq!(emitted, vec![Step::RootRetracted]);
}

#[test]
fn non_file_result_after_warm_mismatch_names_every_cause() {
    use super::super::{post_turn_result_error, ResultEntryKind, WarmMismatch};

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("result.json");
    let subdir = dir.path().join("result-dir");
    std::fs::write(&file, "{}").unwrap();
    std::fs::create_dir(&subdir).unwrap();

    assert!(matches!(
        post_turn_result_error(None, WarmMismatch::History),
        TurnError::ExportHistory
    ));
    assert!(matches!(
        post_turn_result_error(Some(&dir.path().join("absent")), WarmMismatch::History),
        TurnError::ExportHistory
    ));
    assert!(matches!(
        post_turn_result_error(Some(&file), WarmMismatch::History),
        TurnError::ExportHistory
    ));

    for mismatch in [
        WarmMismatch::Missing,
        WarmMismatch::Spawn,
        WarmMismatch::TimedOut,
        WarmMismatch::TooLarge,
        WarmMismatch::Unreadable,
        WarmMismatch::Session,
        WarmMismatch::Directory,
        WarmMismatch::History,
        WarmMismatch::Turn,
    ] {
        let err = post_turn_result_error(Some(&subdir), mismatch);
        assert!(matches!(
            err,
            TurnError::NonFileResult {
                kind: ResultEntryKind::Directory,
                after: Some(got),
            } if got == mismatch
        ));
        assert_eq!(
            err.to_string(),
            format!(
                "opencode result path holds a directory, not a regular file (after {})",
                mismatch.error()
            )
        );
    }
}

#[test]
fn verify_post_turn_retracts_even_if_decline_row_fails_to_publish() {
    use crate::adapters::opencode::tests::exported;
    use serde_json::json;

    let (_dir, root, plan, seat) = qwen_test_plan();
    let mut base: serde_json::Value = serde_json::from_str(exported()).unwrap();
    let id = base["info"]["id"].as_str().unwrap().to_owned();
    base["info"]["location"]["directory"] = json!(root);
    let before = Export::read(&serde_json::to_vec(&base).unwrap(), &id).unwrap();
    base["messages"] = json!([]);
    let lost = serde_json::to_vec(&base).unwrap();

    let retraction = checked_retraction(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        &id,
        "2.6.4",
        &[],
        TurnError::MaskedAddress,
    )
    .unwrap();
    let proof = TurnProof {
        mode: TurnMode::Warm(Box::new(RejoinProof {
            version: "2.6.4".into(),
            before,
            retraction,
        })),
        attempt_deadline: None,
    };
    let input = json!({});
    let bindings = [binding("TOKEN", "instance-changed")];
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: "/bin/true",
        seat: &seat,
        prompt: "p",
        workdir: root.to_str().unwrap(),
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
        idempotency_key: None,
    };
    let fold = Fold {
        session: id,
        ..Fold::default()
    };
    let mut emitted = Vec::new();
    let result = proof.verify_post_turn(Ok(lost), &plan, &ctx, &fold, &mut |row| {
        emitted.push(row.step);
    });
    assert!(matches!(result, Err(TurnError::MaskedAddress)));
    assert_eq!(emitted, vec![Step::RootRetracted]);
}

#[test]
fn export_deadline_clears_recorded_exports_and_clamps_to_attempt_budget() {
    use crate::drivers::tests::helpers::executable;
    use serde_json::json;

    // EXPORT_DEADLINE must clear the slowest recorded 2.5.1 export with margin.
    let cmd_file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/evidence/adapters/opencode-cli-2-5/export-thinking-turn.cmd");
    let cmd_text = std::fs::read_to_string(&cmd_file).unwrap();
    let recorded_s: f64 = cmd_text
        .lines()
        .find_map(|line| line.strip_prefix("elapsed_s:"))
        .expect("recorded export-thinking-turn.cmd must carry elapsed_s")
        .trim()
        .parse()
        .unwrap();
    assert!(
        EXPORT_DEADLINE > Duration::from_secs_f64(recorded_s * 2.0),
        "EXPORT_DEADLINE ({EXPORT_DEADLINE:?}) must clear recorded export-thinking-turn ({recorded_s}s) with margin"
    );

    let (_dir, root, plan, seat) = qwen_test_plan();
    let input = json!({});

    // A tight attempt_deadline clamps the default 30s local bound and leaves the watchdog reserve.
    let hung = executable(
        &root,
        "hung-attempt-export",
        "#!/bin/sh
exec sleep 30
",
    );
    let ctx = empty_ctx(&hung, &seat, root.to_str().unwrap(), &input);
    let started = MonoInstant::now();
    let attempt_end = started.saturating_add(Duration::from_millis(200));
    let err = export_bytes(&plan, &ctx, "ses_1", Some(attempt_end)).unwrap_err();
    assert!(matches!(err, TurnError::ExportTimedOut), "{err:?}");
    assert!(
        MonoInstant::now().saturating_duration_since(started) < Duration::from_secs(2),
        "export must time out promptly at attempt_deadline, not wait 30s"
    );

    // When attempt_deadline is already reached, ExportTimedOut returns before spawn_draining_clean
    // is called (so a nonexistent binary yields ExportTimedOut, never TurnError::Spawn).
    let missing_bin = root.join("missing-export").display().to_string();
    let missing_ctx = LaunchContext {
        bin: &missing_bin,
        ..ctx
    };
    let expired = MonoInstant::now();
    let err = export_bytes(&plan, &missing_ctx, "ses_1", Some(expired)).unwrap_err();
    assert!(matches!(err, TurnError::ExportTimedOut), "{err:?}");
}

#[test]
fn ten_second_attempt_spawns_export_within_remaining_budget_minus_reserve() {
    use crate::drivers::opencode::{usable_deadline, WATCHDOG_RESERVE};
    use crate::drivers::tests::helpers::executable;
    use serde_json::json;

    let (_dir, root, plan, seat) = qwen_test_plan();
    let spawned_marker = root.join("export.spawned");
    let export_json = root.join("export.json");
    std::fs::write(&export_json, crate::adapters::opencode::tests::exported()).unwrap();
    let fast_export = executable(
        &root,
        "fast-export",
        &format!(
            "#!/bin/sh\n: > '{}'\nsleep 0.15\ncat '{}'\n",
            spawned_marker.display(),
            export_json.display(),
        ),
    );
    let input = json!({});
    let ctx = empty_ctx(&fast_export, &seat, root.to_str().unwrap(), &input);

    // Simulate a 10 s attempt with 8.8 s already spent in the turn (1.2 s left
    // before the watchdog). With the fixed 500 ms reserve (not a 2 s reserve),
    // the export gets the remaining 700 ms, is spawned, and finishes cleanly.
    let attempt_length = Duration::from_secs(10);
    let turn_elapsed = Duration::from_millis(8_800);
    let now = MonoInstant::now();
    let watchdog = now.saturating_add(attempt_length - turn_elapsed);
    let usable = usable_deadline(watchdog);
    assert_eq!(
        usable.saturating_duration_since(now),
        Duration::from_millis(1_200) - WATCHDOG_RESERVE
    );

    let bytes = export_bytes(&plan, &ctx, "ses_1", Some(usable)).expect(
        "export finishing within remaining budget minus reserve must be spawned and succeed",
    );
    assert!(spawned_marker.exists(), "export must have been spawned");
    assert!(!bytes.is_empty());
}

#[test]
fn finish_export_stops_stderr_wait_at_common_monotonic_deadline_after_stall() {
    use std::cell::Cell;

    use crate::adapters::spawn::capture_settled_probe;
    use crate::drivers::opencode::{usable_deadline, WATCHDOG_RESERVE};
    use crate::drivers::tests::helpers::executable;

    let dir = tempfile::tempdir().unwrap();
    let ok_bin = executable(dir.path(), "ok", "#!/bin/sh\nexit 0\n");
    let mut child = spawn_quiet(&ok_bin);

    let started = MonoInstant::now();
    let watchdog = started.saturating_add(Duration::from_secs(5));
    let cutoff = usable_deadline(watchdog);
    assert_eq!(watchdog.saturating_duration_since(cutoff), WATCHDOG_RESERVE);

    let (stderr, probe) = capture_settled_probe();
    let clock = Cell::new(started.saturating_add(Duration::from_millis(200)));
    let mut waits = Vec::new();
    let mut seen_deadline = None;
    let err = finish_export_with(
        &mut child,
        stderr,
        BoundedStdout::Complete(b"ok".to_vec()),
        cutoff,
        false,
        "ses_1",
        |stderr, passed_deadline| {
            seen_deadline = Some(passed_deadline);
            stderr.take_until_on_clock(
                passed_deadline,
                || clock.get(),
                |slice| {
                    waits.push(slice);
                    clock.set(passed_deadline.saturating_add(Duration::from_millis(15)));
                },
            )
        },
    )
    .unwrap_err();

    assert_eq!(seen_deadline, Some(cutoff));
    assert_eq!(
        waits,
        vec![Duration::from_millis(10)],
        "stalled stderr wait must re-check CLOCK_MONOTONIC after one slice instead of waiting out 4.3 s"
    );
    assert!(
        watchdog.saturating_duration_since(clock.get()) > Duration::from_millis(400),
        "watchdog reserve must remain intact for retraction and checkpoint flush"
    );
    probe.assert_settled();
    assert!(matches!(err, TurnError::Export), "{err:?}");
}

#[test]
fn export_deadline_distinguishes_armed_over_30s_and_unarmed_regimes() {
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::io::{self, ErrorKind, Read};

    use crate::adapters::spawn::read_bounded_stdout_on;
    use crate::drivers::opencode::{usable_deadline, WATCHDOG_RESERVE};

    struct SteppedReader(VecDeque<Result<Vec<u8>, ErrorKind>>);
    impl Read for SteppedReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.pop_front() {
                None => Ok(0),
                Some(Ok(bytes)) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    Ok(n)
                }
                Some(Err(kind)) => Err(io::Error::new(kind, "step")),
            }
        }
    }

    let started = MonoInstant::from_millis(100_000);

    let watchdog_60s = started.saturating_add(Duration::from_secs(60));
    let usable_60s = usable_deadline(watchdog_60s);
    let armed_60s = export_deadline(started, EXPORT_DEADLINE, Some(usable_60s));
    assert_eq!(armed_60s, usable_60s);
    assert_eq!(
        armed_60s.saturating_duration_since(started),
        Duration::from_secs(60) - WATCHDOG_RESERVE
    );

    let eight_days = Duration::from_secs(8 * 24 * 60 * 60);
    let usable_8d = usable_deadline(started.saturating_add(eight_days));
    assert_eq!(
        export_deadline(started, EXPORT_DEADLINE, Some(usable_8d)),
        usable_8d
    );

    let clock = Cell::new(started);
    let mut slow_armed = SteppedReader(VecDeque::from([
        Err(ErrorKind::WouldBlock),
        Ok(b"{\"ok\":true}".to_vec()),
    ]));
    let out = read_bounded_stdout_on(
        &mut slow_armed,
        |_| {
            clock.set(started.saturating_add(Duration::from_secs(45)));
            true
        },
        || clock.get(),
        armed_60s,
        EXPORT_OUTPUT_CAP,
    );
    assert_eq!(out, BoundedStdout::Complete(b"{\"ok\":true}".to_vec()));

    let mut stalled_armed = SteppedReader(VecDeque::from([Err(ErrorKind::WouldBlock)]));
    let timed_out = read_bounded_stdout_on(
        &mut stalled_armed,
        |_| panic!("must not poll once armed cutoff is reached"),
        || armed_60s,
        armed_60s,
        EXPORT_OUTPUT_CAP,
    );
    assert_eq!(timed_out, BoundedStdout::TimedOut);
    assert_eq!(
        watchdog_60s.saturating_duration_since(armed_60s),
        WATCHDOG_RESERVE
    );

    let usable_short = usable_deadline(started.saturating_add(Duration::from_millis(1_200)));
    assert_eq!(
        export_deadline(started, EXPORT_DEADLINE, Some(usable_short)),
        usable_short
    );
}

#[test]
fn export_deadline_keeps_independent_30s_bound_when_unarmed() {
    use std::collections::VecDeque;
    use std::io::{self, Read};

    use crate::adapters::spawn::read_bounded_stdout_on;

    struct OneChunk(VecDeque<Vec<u8>>);
    impl Read for OneChunk {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.pop_front() {
                None => Ok(0),
                Some(bytes) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    Ok(n)
                }
            }
        }
    }

    let started = MonoInstant::from_millis(100_000);
    let unarmed = export_deadline(started, EXPORT_DEADLINE, None);
    assert_eq!(unarmed, started.saturating_add(EXPORT_DEADLINE));

    let mut just_in_time = OneChunk(VecDeque::from([b"ok".to_vec()]));
    assert_eq!(
        read_bounded_stdout_on(
            &mut just_in_time,
            |_| true,
            || started.saturating_add(Duration::from_millis(29_999)),
            unarmed,
            EXPORT_OUTPUT_CAP,
        ),
        BoundedStdout::Complete(b"ok".to_vec())
    );
    let mut past_unarmed = OneChunk(VecDeque::from([b"late".to_vec()]));
    assert_eq!(
        read_bounded_stdout_on(
            &mut past_unarmed,
            |_| panic!("must not poll past unarmed 30 s bound"),
            || started.saturating_add(EXPORT_DEADLINE),
            unarmed,
            EXPORT_OUTPUT_CAP,
        ),
        BoundedStdout::TimedOut
    );
}

#[test]
fn opencode_settled_publish_emits_the_exact_checked_row_for_cold_and_resumed_turns() {
    use crate::adapters::LaunchTerminal;
    use serde_json::json;

    let (_dir, root, mut plan, seat) = qwen_test_plan();
    plan.transcript = true;
    let id = "ses_d9fec988dffegkFyftU7NRmQvj";
    let turn = ConfirmedTurn {
        version: Some("2.6.4".into()),
    };
    let input = json!({});
    let blank_invocation = || super::super::invocation(0, None, serde_json::Map::new(), None);

    for (offered, expected_launch, expected_terminal) in [
        (None, "cold", LaunchTerminal::Cold),
        (Some(id.to_owned()), "resumed", LaunchTerminal::Resumed),
        (
            Some("ses_other0000000000000000000".to_owned()),
            "cold",
            LaunchTerminal::Mismatch,
        ),
    ] {
        plan.offered = offered;
        let ctx = empty_ctx("opencode", &seat, root.to_str().unwrap(), &input);
        let mut invocation = blank_invocation();
        let mut checked = None;
        let mut emitted = Vec::new();
        turn.publish_with(
            &plan,
            &ctx,
            id.to_owned(),
            &mut invocation,
            &mut |row| emitted.push((row.step, row.row.clone())),
            &mut |row, transcript, bindings| {
                checked = Some((row.step, row.row.clone()));
                check_address(row, transcript, bindings)
            },
        )
        .unwrap();
        let checked = checked.expect("settled publish checks the launch row");
        assert_eq!(emitted[0], checked);
        assert_eq!(checked.0, Step::HarnessStarted);
        assert_eq!(checked.1["launch"], expected_launch);
        assert_eq!(checked.1["root_session"]["id"], id);
        assert_eq!(checked.1["transcript"]["locator"], id);
        assert_eq!(invocation.launch, expected_terminal);
    }

    // A mismatched offer settles as `cold` before masking runs, so binding
    // `"cold"` refuses publication rather than checking `"resumed"` and
    // emitting `"cold"`.
    plan.offered = Some("ses_other0000000000000000000".to_owned());
    let mut masked_ctx = empty_ctx("opencode", &seat, root.to_str().unwrap(), &input);
    masked_ctx.secrets =
        crate::drivers::secret_mask::AttemptSecrets::new(vec![binding("LAUNCH", "cold")]);
    let mut invocation = blank_invocation();
    let mut emitted = Vec::new();
    let refused = turn.publish(
        &plan,
        &masked_ctx,
        id.to_owned(),
        &mut invocation,
        &mut |row| emitted.push(row.row.clone()),
    );
    assert!(matches!(refused, Err(TurnError::MaskedAddress)));
    assert!(emitted.is_empty());
}
