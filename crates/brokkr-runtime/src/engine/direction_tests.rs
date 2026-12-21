//! Structured arm and close evidence at the engine's serialization boundary.

use super::{pin_error_evidence, ObservationStage};
use brokkr_hands::hands::{CanonicalPath, DataQuestion, ExitStatusKind, GitPinError, Unanswered};

#[test]
fn close_question_evidence_carries_the_outcome_and_only_a_present_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let repository = CanonicalPath::of(dir.path()).unwrap();
    let prefix = format!(
        r#"GATE-CHANGED-TREE {{"close_question":"{}","cause":"#,
        repository.as_path().display()
    );
    for (question, cause, diagnostic, expected) in [
        (
            DataQuestion::Ignored,
            Unanswered::Deadline,
            None,
            r#"{"question":"ignored","outcome":"deadline"}}"#,
        ),
        (
            DataQuestion::IndexStage,
            Unanswered::Failed(ExitStatusKind::Code(128)),
            Some("fatal: invalid index".into()),
            r#"{"question":"index-stage","outcome":{"failed":{"code":128}},"diagnostic":"fatal: invalid index"}}"#,
        ),
    ] {
        let error = GitPinError::CloseQuestion {
            repository: repository.clone(),
            question,
            cause,
            diagnostic,
        };
        assert_eq!(
            pin_error_evidence(error, ObservationStage::Close),
            format!("{prefix}{expected}")
        );
    }
}

#[test]
fn arm_question_evidence_names_the_region_without_the_config_argument() {
    use brokkr_hands::hands::{ArmRefusal, Question, RouteQuestion};
    let dir = tempfile::tempdir().unwrap();
    let repository = CanonicalPath::of(dir.path()).unwrap();
    let path = CanonicalPath::of(&dir.path().join("config")).unwrap();
    let error = GitPinError::Arm(ArmRefusal::Question {
        repository: repository.clone(),
        question: Question::Route(RouteQuestion::ConfigFile(path)),
        cause: Unanswered::Failed(ExitStatusKind::Signal(9)),
        diagnostic: None,
    });
    let expected = format!(
        r#"GATE-CHANGED-TREE {{"arm_refused":"{}","cause":{{"refusal":10,"question":"config-file","outcome":{{"failed":{{"signal":9}}}}}}}}"#,
        repository.as_path().display()
    );
    assert_eq!(pin_error_evidence(error, ObservationStage::Arm), expected);
}
