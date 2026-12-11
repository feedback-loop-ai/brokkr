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
