use brokkr_core::findings::ResidualPair;
use brokkr_core::policy::Severity;
use serde_json::json;

use super::*;
use crate::engine::tests::step_body;

#[test]
fn opted_gate_step_reports_the_typed_understatement_refusal() {
    let mut lint = uncompiled_sequence_step! {
        name: "lint".into(),
        class: SeatClass::Gate,
        results: vec!["pass".into(), "fail".into()],
        body: step_body(vec![]),
    };
    lint.residual = ResidualPair::declared_in(&["max_residual_severity"]);
    let result = json!({
        "result": "fail",
        "inputs": {"max_residual_severity": "low"},
        "findings": [{
            "id": "unhandled-error", "site": "d".repeat(64), "file": "src/lib.rs",
            "line": 1, "summary": "unhandled error", "severity": "high", "security": false,
        }],
    });
    assert_eq!(
        vocabulary_problem(&lint, &result, true),
        Some(StepVocabularyProblem::Binding(
            WordRefusal::UnderstatedSeverity {
                reported: Severity::Low,
                required: Severity::High,
            }
        )),
    );
    assert_eq!(vocabulary_problem(&lint, &result, false), None);
}
