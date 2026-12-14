use super::*;
use crate::adapters::tests::binding;
use crate::adapters::Step;

#[test]
fn opencode_export_capture_requires_unhalted_stdout_and_stderr_eof() {
    for (halted, end) in [(true, StderrEnd::Eof), (false, StderrEnd::Incomplete)] {
        assert!(matches!(
            complete_capture(halted, &end),
            Err(TurnError::Export)
        ));
    }
    complete_capture(false, &StderrEnd::Eof).unwrap();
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
    for invalid in ["relative", "/control\ncharacter"] {
        export["info"]["location"]["directory"] = json!(invalid);
        plan.store
            .publish(&serde_json::to_vec(&export).unwrap())
            .unwrap();
        assert!(
            matches!(kept_directory(&plan.store, &id), Err(LaunchError::Target)),
            "{invalid:?}"
        );
    }
    export["info"]["location"]["directory"] = json!(root);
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

#[test]
fn export_stdout_read_error_and_overflow_each_halt_capture() {
    let dir = tempfile::tempdir().unwrap();
    let unreadable = std::fs::File::open(dir.path()).unwrap();
    assert_eq!(read_export(unreadable), (Vec::new(), true));
    let (bytes, halted) = read_export(std::io::repeat(b'x'));
    assert_eq!(bytes.len() as u64, TRANSCRIPT_SOURCE_CAP + 1);
    assert!(halted);
    assert_eq!(read_export(&b"export"[..]), (b"export".to_vec(), false));
}

#[test]
fn preflight_decline_classifies_only_history_and_store_mismatches() {
    let declines = [
        TurnError::ExportMissing,
        TurnError::ExportSession,
        TurnError::ExportDirectory,
        TurnError::ExportHistory,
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

#[test]
fn check_warm_declines_every_export_mismatch_and_propagates_non_export_errors() {
    use crate::adapters::opencode::tests::exported;
    use serde_json::json;

    let raw = exported();
    let mut base: serde_json::Value = serde_json::from_str(raw).unwrap();
    let id = base["info"]["id"].as_str().unwrap().to_owned();
    let dir = PathBuf::from(base["info"]["location"]["directory"].as_str().unwrap());
    let before = Export::read(raw.as_bytes(), &id).unwrap();

    assert!(matches!(
        Export::check_warm(Err(TurnError::ConfigWarning), &id, &dir, &before),
        Err(TurnError::ConfigWarning)
    ));
    assert!(matches!(
        Export::check_warm(Ok(raw.as_bytes().to_vec()), &id, &dir, &before),
        Ok(WarmExport::Confirmed(_, _))
    ));

    let mut wrong_id = base.clone();
    wrong_id["info"]["id"] = json!("ses_other");
    let mut wrong_dir = base.clone();
    wrong_dir["info"]["location"]["directory"] = json!("/elsewhere");
    base["messages"] = json!([]);

    for (input, expected) in [
        (
            Err(TurnError::ExportMissing),
            super::super::WarmMismatch::Missing,
        ),
        (
            Err(TurnError::Export),
            super::super::WarmMismatch::Unreadable,
        ),
        (
            Ok(b"{not json".to_vec()),
            super::super::WarmMismatch::Unreadable,
        ),
        (
            Ok(serde_json::to_vec(&wrong_id).unwrap()),
            super::super::WarmMismatch::Session,
        ),
        (
            Ok(serde_json::to_vec(&wrong_dir).unwrap()),
            super::super::WarmMismatch::Directory,
        ),
        (
            Ok(serde_json::to_vec(&base).unwrap()),
            super::super::WarmMismatch::History,
        ),
    ] {
        let res = Export::check_warm(input, &id, &dir, &before);
        assert!(
            matches!(res, Ok(WarmExport::Declined(got)) if got == expected),
            "expected {expected:?}"
        );
    }
}

#[test]
fn decline_after_turn_emits_retraction_before_a_masked_decline_fails() {
    let retraction = checked_retraction(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        "ses_d93c7d09dffeMItcDPT6eIL1Pc",
        "2.5.1",
        &[],
        TurnError::MaskedAddress,
    )
    .unwrap();
    let decline = Decline::instance_changed(TurnError::ExportHistory);
    let mut emitted = Vec::new();
    let result = decline_after_turn(
        &retraction,
        &decline,
        &[binding("TOKEN", "instance-changed")],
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
        WarmMismatch::Unreadable,
        WarmMismatch::Session,
        WarmMismatch::Directory,
        WarmMismatch::History,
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
    use crate::adapters::opencode::tests::{exported, QWEN};
    use crate::drivers::opencode::launch::tests::plan_in;
    use crate::drivers::SeatArgv;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let plan = plan_in(
        &root,
        root.to_str().unwrap(),
        &["-m", QWEN, "--variant", "high"],
        &json!({}),
        None,
    )
    .unwrap();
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
        "2.5.1",
        &[],
        TurnError::MaskedAddress,
    )
    .unwrap();
    let proof = TurnProof::Warm(Box::new(RejoinProof {
        version: "2.5.1".into(),
        before,
        retraction,
    }));
    let extra = ["-m", QWEN, "--variant", "high"].map(str::to_string);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    let input = json!({});
    let bindings = [binding("TOKEN", "instance-changed")];
    let ctx = LaunchContext {
        bin: "/bin/true",
        seat: &seat,
        prompt: "p",
        workdir: root.to_str().unwrap(),
        input: &input,
        session: None,
        bindings: &bindings,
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
