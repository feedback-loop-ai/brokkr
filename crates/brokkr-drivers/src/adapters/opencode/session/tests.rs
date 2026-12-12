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
fn opencode_refuses_to_publish_a_masked_session_address() {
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
        export["info"]["directory"] = json!(invalid);
        plan.store
            .publish(&serde_json::to_vec(&export).unwrap())
            .unwrap();
        assert!(
            matches!(kept_directory(&plan.store, &id), Err(LaunchError::Target)),
            "{invalid:?}"
        );
    }
    export["info"]["directory"] = json!(root);
    plan.store
        .publish(&serde_json::to_vec(&export).unwrap())
        .unwrap();
    assert_eq!(kept_directory(&plan.store, &id).unwrap(), root);
}

#[test]
fn opencode_refuses_to_emit_a_masked_decline() {
    use crate::adapters::opencode::tests::QWEN;
    use crate::drivers::opencode::launch::tests::plan_in;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut plan = plan_in(
        root,
        root.to_str().unwrap(),
        &["-m", QWEN, "--variant", "high"],
        &json!({}),
        None,
    )
    .unwrap();
    plan.decline = Some(Decline::Unsupported);
    let mut rows = Vec::new();
    let bindings = [binding("REFUSAL", "unsupported-resume")];
    let refusal = publish_decline(&plan, &bindings, |row| rows.push(row.row.clone()));
    assert!(matches!(refusal, Err(TurnError::MaskedAddress)));
    assert!(rows.is_empty());
    publish_decline(&plan, &[], |row| rows.push(row.row.clone())).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["resume_refusal"], "unsupported-resume");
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
