use std::collections::BTreeMap;
use std::path::PathBuf;

use brokkr_core::findings::ResidualPair;
use brokkr_core::gate_read::{GateReadPolicy, GateReadPolicyMode};
use serde_json::json;

use super::GateReadCompileError;
use serde_json::Value;

fn parse_seat_gate_read(
    phase: &str,
    raw: &Value,
    gate: &GateAssessment,
    results: &[String],
    body: &SeatBody,
) -> Result<Option<GateReadPolicy>, CompileError> {
    super::parse_seat_gate_read(phase, raw, gate, results, body, |_| false)
}
use crate::bundle::aggregate::{Aggregate, MemberLaw};
use crate::bundle::gate::{GateAssessment, WorkSite};
use crate::bundle::{
    CompileError, Invocation, PanelMember, SeatBody, SeatClass, SequenceStep, StepBody,
};

use crate::gate_read_invocation_fixture::single_invocation;

fn single_gate() -> SeatBody {
    SeatBody::Invocation(single_invocation(SeatClass::Gate))
}

fn member(name: &str, results: &[&str]) -> PanelMember {
    PanelMember {
        name: name.into(),
        role_path: PathBuf::from("role.md"),
        command: vec!["true".into()],
        candidates: Vec::new(),
        written: Vec::new(),
        class: SeatClass::Gate,
        law: MemberLaw::declaring(results),
    }
}

fn gate_sequence(invocation: Invocation<()>, results: &[&str]) -> SeatBody {
    SeatBody::Sequence {
        steps: vec![SequenceStep {
            name: "check".into(),
            class: SeatClass::Gate,
            results: words(results),
            body: StepBody::Invocation(invocation),
            ends_on: Vec::new(),
            hard_results: Vec::new(),
            residual: ResidualPair::declared_in::<&str>(&[]),
            declares_change: false,
        }],
    }
}

fn single_step() -> Invocation<()> {
    single_invocation(())
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn omitted_or_full_returns_none_and_delta_parses_validated_policy() {
    let body = single_gate();
    let res = words(&["clean", "residual"]);
    assert_eq!(
        parse_seat_gate_read(
            "correctness",
            &json!({}),
            &GateAssessment::AllGate,
            &res,
            &body
        )
        .unwrap(),
        None
    );
    assert_eq!(
        parse_seat_gate_read(
            "review",
            &json!({"gate_read": {"mode": "full"}}),
            &GateAssessment::AllGate,
            &words(&["clean", "residual", "security-hold"]),
            &body,
        )
        .unwrap(),
        None
    );
    let parsed = parse_seat_gate_read(
        "correctness",
        &json!({
            "gate_read": {
                "mode": "delta",
                "delta_files_gt": 15,
                "delta_touches": ["contracts/**", "policy/**"]
            }
        }),
        &GateAssessment::AllGate,
        &res,
        &body,
    )
    .unwrap()
    .expect("delta policy");
    assert_eq!(parsed.mode, GateReadPolicyMode::Delta);
    assert_eq!(parsed.delta_files_gt, Some(15));
    assert_eq!(parsed.delta_touches.len(), 2);

    // Multi-member review panel admitting no security-hold is eligible for delta.
    let two_non_sec = SeatBody::Invocation(Invocation::Panel {
        members: vec![
            member("correctness", &["clean", "residual"]),
            member("spec", &["clean", "residual"]),
        ],
        aggregate: Aggregate::ReviewPanel,
    });
    assert!(parse_seat_gate_read(
        "review",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &res,
        &two_non_sec,
    )
    .unwrap()
    .is_some());
}

#[test]
fn work_seat_security_class_and_invalid_policies_fail_closed_at_compile_time() {
    let body = single_gate();
    let clean_res = words(&["clean", "residual"]);
    let sec_res = words(&["clean", "residual", "security-hold"]);

    let err = parse_seat_gate_read(
        "implement",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::ContainsWork(WorkSite::seat()),
        &words(&["done"]),
        &body,
    )
    .unwrap_err();
    assert!(
        matches!(
            &err,
            CompileError::GateRead(GateReadCompileError::NotGateSeat { phase }) if phase == "implement"
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "bundle: seat 'implement' declares gate_read, which is only valid on a gate seat (decision 0154)"
    );

    // Decision 0109 ruling 11: sole review seat admitting security-hold refuses delta.
    let sole_review_sec = parse_seat_gate_read(
        "review",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &sec_res,
        &body,
    )
    .unwrap_err();
    assert!(
        matches!(
            &sole_review_sec,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "seat admits 'security-hold'",
            }) if phase == "review"
        ),
        "{sole_review_sec:?}"
    );
    assert_eq!(
        sole_review_sec.to_string(),
        "bundle: seat 'review' is security-class (seat admits 'security-hold') and cannot declare gate_read mode 'delta'; security-class seats always read whole (decision 0109 ruling 11)"
    );

    // Sole review seat (even without security-hold) and stage-scoped sole review seat refuse delta.
    let sole_review = parse_seat_gate_read(
        "stage_a__review",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &clean_res,
        &body,
    )
    .unwrap_err();
    assert!(
        matches!(
            &sole_review,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "sole review gate seat",
            }) if phase == "stage_a__review"
        ),
        "{sole_review:?}"
    );

    // Non-review gate seat admitting security-hold refuses delta.
    let non_review_sec = parse_seat_gate_read(
        "analyze",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &sec_res,
        &body,
    )
    .unwrap_err();
    assert!(
        matches!(
            &non_review_sec,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "seat admits 'security-hold'",
            }) if phase == "analyze"
        ),
        "{non_review_sec:?}"
    );
}

#[test]
fn panel_sequence_select_security_class_and_invalid_policies_fail_closed() {
    let clean_res = words(&["clean", "residual"]);

    // Panel containing a member admitting security-hold refuses delta.
    let mixed_panel = SeatBody::Invocation(Invocation::Panel {
        members: vec![
            member("correctness", &["clean", "residual"]),
            member("security", &["clean", "residual", "security-hold"]),
        ],
        aggregate: Aggregate::ReviewPanel,
    });
    let panel_sec = parse_seat_gate_read(
        "review",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &clean_res,
        &mixed_panel,
    )
    .unwrap_err();
    assert!(
        matches!(
            &panel_sec,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "seat admits 'security-hold'",
            }) if phase == "review"
        ),
        "{panel_sec:?}"
    );

    // Sequence step admitting security-hold and select case with sole review gate refuse delta.
    let seq_sec = gate_sequence(single_step(), &["clean", "residual", "security-hold"]);
    let seq_err = parse_seat_gate_read(
        "analyze",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &clean_res,
        &seq_sec,
    )
    .unwrap_err();
    assert!(
        matches!(
            &seq_err,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "seat admits 'security-hold'",
            }) if phase == "analyze"
        ),
        "{seq_err:?}"
    );

    let select_sole_review = SeatBody::Select {
        cases: BTreeMap::from([("chore".to_string(), single_gate())]),
        default: None,
    };
    let select_err = parse_seat_gate_read(
        "review",
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &clean_res,
        &select_sole_review,
    )
    .unwrap_err();
    assert!(
        matches!(
            &select_err,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "sole review gate seat",
            }) if phase == "review"
        ),
        "{select_err:?}"
    );
}

#[test]
fn invalid_glob_and_unknown_policy_key_return_typed_invalid_error() {
    let body = single_gate();
    let clean_res = words(&["clean", "residual"]);
    let bad_glob = parse_seat_gate_read(
        "correctness",
        &json!({"gate_read": {"mode": "delta", "delta_touches": ["src/[unclosed"]}}),
        &GateAssessment::AllGate,
        &clean_res,
        &body,
    )
    .unwrap_err();
    assert!(
        matches!(
            &bad_glob,
            CompileError::GateRead(GateReadCompileError::Invalid { phase, .. }) if phase == "correctness"
        ),
        "{bad_glob:?}"
    );
    assert!(
        bad_glob
            .to_string()
            .starts_with("bundle: seat 'correctness' has invalid gate_read policy: "),
        "{bad_glob}"
    );

    let bad_key = parse_seat_gate_read(
        "correctness",
        &json!({"gate_read": {"mode": "delta", "typo": 1}}),
        &GateAssessment::AllGate,
        &clean_res,
        &body,
    )
    .unwrap_err();
    assert!(
        matches!(
            &bad_key,
            CompileError::GateRead(GateReadCompileError::Invalid { phase, .. }) if phase == "correctness"
        ),
        "{bad_key:?}"
    );
}

fn delta_policy_for(
    phase: &str,
    body: &SeatBody,
) -> Result<Option<brokkr_core::gate_read::GateReadPolicy>, CompileError> {
    parse_seat_gate_read(
        phase,
        &json!({"gate_read": {"mode": "delta"}}),
        &GateAssessment::AllGate,
        &words(&["clean", "residual"]),
        body,
    )
}

#[test]
fn sole_review_sequence_gate_at_step_zero_refuses_delta() {
    let single = gate_sequence(single_step(), &["clean", "residual"]);
    let err = delta_policy_for("review", &single).unwrap_err();
    assert!(matches!(err,
        CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
            phase, reason: "sole review gate seat",
        }) if phase == "review"
    ));

    let SeatBody::Sequence { mut steps } = single else {
        unreachable!()
    };
    steps.push(steps[0].clone());
    steps[1].name = "follow".into();
    let policy = delta_policy_for("review", &SeatBody::Sequence { steps })
        .unwrap()
        .unwrap();
    assert_eq!(policy.mode, GateReadPolicyMode::Delta);
}

#[test]
fn empty_sequence_has_no_sole_review_gate() {
    assert!(!super::body_has_sole_review_gate(&SeatBody::Sequence {
        steps: Vec::new()
    }));
}

#[test]
fn sequence_panel_members_can_make_a_select_default_security_class() {
    let panel_step = |results: &[&str]| {
        gate_sequence(
            Invocation::Panel {
                members: vec![
                    member("correctness", &["clean", "residual"]),
                    member("second", results),
                ],
                aggregate: Aggregate::ReviewPanel,
            },
            &["clean", "residual"],
        )
    };
    let select = |default| SeatBody::Select {
        cases: BTreeMap::from([("other".to_string(), panel_step(&["clean", "residual"]))]),
        default: Some(Box::new(default)),
    };

    let default = panel_step(&["clean", "residual"]);
    let policy = delta_policy_for("review", &select(default))
        .unwrap()
        .unwrap();
    assert_eq!(policy.mode, GateReadPolicyMode::Delta);

    let default = panel_step(&["clean", "residual", "security-hold"]);
    let err = delta_policy_for("analyze", &select(default)).unwrap_err();
    assert!(matches!(err,
        CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
            phase, reason: "seat admits 'security-hold'",
        }) if phase == "analyze"
    ));

    let chosen_security_panel = SeatBody::Select {
        cases: BTreeMap::from([("security".into(), panel_step(&["clean", "security-hold"]))]),
        default: None,
    };
    let err = delta_policy_for("analyze", &chosen_security_panel).unwrap_err();
    assert!(matches!(err,
        CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
            phase, reason: "seat admits 'security-hold'",
        }) if phase == "analyze"
    ));

    let default = gate_sequence(single_step(), &["clean", "residual"]);
    let err = delta_policy_for("review", &select(default)).unwrap_err();
    assert!(matches!(err,
        CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
            phase, reason: "sole review gate seat",
        }) if phase == "review"
    ));

    let dialect_seq = SeatBody::Sequence {
        steps: vec![SequenceStep {
            name: "check".into(),
            class: SeatClass::Work,
            body: StepBody::Dialect {
                execution: crate::bundle::DialectExecution {
                    argv: vec!["true".into()],
                    state: None,
                },
            },
            results: vec!["ok".into()],
            ends_on: Vec::new(),
            hard_results: Vec::new(),
            residual: ResidualPair::declared_in::<&str>(&[]),
            declares_change: false,
        }],
    };
    assert!(!super::body_has_security_agent(&dialect_seq, &|_| true));
}
