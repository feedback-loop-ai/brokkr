//! `launch_refusal.rs`'s own unit tests: every check across launch-record
//! sealing, expected-state construction, segment supply, serving-input
//! verification, and the inline Codex door names its own typed variant, and
//! every variant's `Display` is pinned once as today's exact bytes (#353).

use std::collections::BTreeMap;

use brokkr_protocol::native_controls::{
    grammar, AllowIntent, Application, Expected, FaultKind, FieldFault, HandsIntent, Identity,
    LocalExpectation, NativeExpectation, Origin, ReassembleRefusal, RecordRefusal, SandboxIntent,
    SealedServing, Segment, ServingRefusal, TemplateExpectation, SERVING_INPUTS,
};
use serde_json::{json, Value};

use super::*;
use crate::agents::{Candidate, Lowering, ResultDoor};
use crate::engine::{expected_state, supplied, verify_record, SiteSpawn, LAUNCH_RECORD};

fn codex_driver_segment() -> Segment {
    Segment::new(
        Origin::Authored,
        &[
            "brokkr".to_string(),
            "driver".to_string(),
            "codex".to_string(),
            "--".to_string(),
        ],
    )
}

fn empty_expected() -> Expected {
    let identity = Identity {
        provider: "codex".to_string(),
        harness: "codex".to_string(),
        model: None,
    };
    let local = LocalExpectation {
        allow: AllowIntent::Unspecified,
        sandbox: SandboxIntent::Unspecified,
        application: Application::Unrestricted,
    };
    Expected {
        hands: HandsIntent::None,
        template: TemplateExpectation::None,
        identity,
        local,
        native: NativeExpectation::Known {
            held: Vec::new(),
            denied: Vec::new(),
        },
    }
}

fn sealed_codex_gate() -> (SiteSpawn, Expected) {
    let mut spawn = bare_spawn(vec![
        codex_driver_segment(),
        Segment::new(
            Origin::Local,
            &["--sandbox".to_string(), "read-only".to_string()],
        ),
    ]);
    let mut expected = empty_expected();
    expected.local.sandbox = SandboxIntent::ReadOnly;
    expected.native = NativeExpectation::Known {
        held: Vec::new(),
        denied: vec!["web-search".to_string()],
    };
    spawn.seal(expected.clone()).unwrap();
    (spawn, expected)
}

fn bare_spawn(segments: Vec<Segment>) -> SiteSpawn {
    let argv: Vec<String> = segments
        .iter()
        .flat_map(|segment| segment.argv.iter().cloned())
        .collect();
    SiteSpawn {
        argv,
        env: brokkr_protocol::process::SpawnEnv::Exactly(BTreeMap::new()),
        rewalk: None,
        refusal: None,
        segments,
        record: None,
        serving: None,
        class: None,
        charter: None,
        egress_reach: None,
        egress_site_count: None,
    }
}

fn unmeasured_outcome() -> crate::capabilities::Outcome {
    crate::capabilities::Outcome {
        provider: "codex".to_string(),
        harness: "codex".to_string(),
        model: None,
        held: BTreeMap::new(),
        not_held: BTreeMap::new(),
        notices: Vec::new(),
        native: crate::capabilities::NativePlan::Unmeasured {
            declaration: None,
            reason: "test".to_string(),
            provenance: Default::default(),
        },
    }
}

#[test]
fn each_seal_check_refuses_in_its_own_variant() {
    let driver = codex_driver_segment();
    let mut spawn = bare_spawn(vec![driver.clone()]);
    let mut exp = empty_expected();
    exp.template = TemplateExpectation::Declared(vec!["--flag".to_string()]);
    assert_eq!(spawn.seal(exp), Err(SealRefusal::TemplateMismatch));

    let secret_token = "--no-such-flag=TOPSECRET_TOKEN_999".to_string();
    let mut unreadable = bare_spawn(vec![
        driver.clone(),
        Segment::new(Origin::Local, std::slice::from_ref(&secret_token)),
    ]);
    let expected_problem = grammar::parse("codex", &[secret_token])
        .unwrap()
        .unwrap_err();
    let err = unreadable.seal(empty_expected()).unwrap_err();
    assert_eq!(
        err,
        SealRefusal::UnreadableLocalSegments {
            harness: expected_problem.harness,
            at: expected_problem.at,
            cause: expected_problem.cause,
        }
    );
    // Neither Display nor Debug may leak the raw token (security finding).
    assert!(!err.to_string().contains("TOPSECRET_TOKEN_999"));
    assert!(!format!("{err:?}").contains("TOPSECRET_TOKEN_999"));

    let mut mismatched = bare_spawn(vec![
        driver.clone(),
        Segment::new(
            Origin::Local,
            &["--sandbox".to_string(), "read-only".to_string()],
        ),
    ]);
    assert_eq!(
        mismatched.seal(empty_expected()),
        Err(SealRefusal::SandboxMismatch)
    );
}

#[test]
fn each_verify_record_and_serving_check_refuses_in_its_own_variant() {
    let driver = codex_driver_segment();
    let unsealed = bare_spawn(vec![driver.clone()]);
    assert_eq!(
        verify_record(&unsealed, &json!({LAUNCH_RECORD: Value::Null})),
        Err(VerifyRecordRefusal::UnexpectedRecord)
    );
    assert_eq!(
        verify_record(&unsealed, &json!({SERVING_INPUTS: Value::Null})),
        Err(VerifyRecordRefusal::Serving(
            VerifyServingRefusal::UnexpectedInputs
        ))
    );

    let mut sealed_spawn = bare_spawn(vec![driver.clone()]);
    sealed_spawn.seal(empty_expected()).unwrap();
    sealed_spawn.serving = Some(SealedServing::default());
    assert_eq!(
        verify_record(&sealed_spawn, &json!({})),
        Err(VerifyRecordRefusal::Decode(RecordRefusal(FieldFault {
            path: "record".to_string(),
            kind: FaultKind::Missing,
        })))
    );
    assert_eq!(
        verify_record(&sealed_spawn, &json!({LAUNCH_RECORD: Value::Null})),
        Err(VerifyRecordRefusal::Decode(RecordRefusal(FieldFault {
            path: "record".to_string(),
            kind: FaultKind::Null,
        })))
    );
    let mut extra_member = sealed_spawn.launch_record();
    extra_member["unexpected"] = json!(true);
    assert_eq!(
        verify_record(&sealed_spawn, &json!({LAUNCH_RECORD: extra_member})),
        Err(VerifyRecordRefusal::Decode(RecordRefusal(FieldFault {
            path: "record".to_string(),
            kind: FaultKind::UnknownMember,
        })))
    );
    let mut different = sealed_spawn.launch_record();
    different["expected"]["identity"]["provider"] = json!("other");
    assert_eq!(
        verify_record(&sealed_spawn, &json!({LAUNCH_RECORD: different})),
        Err(VerifyRecordRefusal::RecordMismatch)
    );
    let valid_record = sealed_spawn.launch_record();
    assert_eq!(
        verify_record(&sealed_spawn, &json!({LAUNCH_RECORD: valid_record})),
        Err(VerifyRecordRefusal::Serving(VerifyServingRefusal::Decode(
            ServingRefusal(FieldFault {
                path: "serving".to_string(),
                kind: FaultKind::Missing,
            })
        )))
    );
    let mut altered_serving = SealedServing::default().value();
    altered_serving["pins"] = json!(["--model", "x"]);
    assert_eq!(
        verify_record(
            &sealed_spawn,
            &json!({
                LAUNCH_RECORD: valid_record,
                SERVING_INPUTS: altered_serving,
            })
        ),
        Err(VerifyRecordRefusal::Serving(VerifyServingRefusal::Mismatch))
    );
    let mut moved = sealed_spawn.clone();
    moved.argv.push("--extra".to_string());
    assert_eq!(
        verify_record(&moved, &json!({LAUNCH_RECORD: valid_record})),
        Err(VerifyRecordRefusal::Reassemble(ReassembleRefusal {
            first: 0,
            recorded: 0,
            supplied: 1,
        }))
    );
}

#[test]
fn each_inline_codex_door_check_refuses_in_its_own_variant() {
    let (codex_gate, _) = sealed_codex_gate();
    let gate_record = codex_gate.launch_record();
    assert_eq!(
        verify_record(
            &codex_gate,
            &json!({
                "seat": "gate",
                LAUNCH_RECORD: gate_record,
                "result_delivery": ResultDoor::File.word(),
            })
        ),
        Err(VerifyRecordRefusal::InlineCodexDoor(
            InlineCodexDoorRefusal::ResultDoorMismatch {
                seat: "'gate'".to_string(),
                class: crate::agents::Sandbox::ReadOnly,
            }
        ))
    );
    assert_eq!(
        verify_record(
            &codex_gate,
            &json!({
                "seat": "gate",
                LAUNCH_RECORD: gate_record,
                "result_delivery": ResultDoor::LastMessage.word(),
                "native_controls": Value::Null,
            })
        ),
        Err(VerifyRecordRefusal::InlineCodexDoor(
            InlineCodexDoorRefusal::UnreadableNativePlan {
                seat: "'gate'".to_string(),
            }
        ))
    );
    assert_eq!(
        verify_record(
            &codex_gate,
            &json!({
                "seat": "gate",
                LAUNCH_RECORD: gate_record,
                "result_delivery": ResultDoor::LastMessage.word(),
            })
        ),
        Err(VerifyRecordRefusal::InlineCodexDoor(
            InlineCodexDoorRefusal::MissingNativePlan {
                seat: "'gate'".to_string(),
                denied: 1,
            }
        ))
    );
    let empty_plan = json!({
        "inventory": "known",
        "harness": "codex",
        "provider": "codex",
        "on": [],
        "off": ["web-search"],
        "argv": [],
        "guards": [],
    });
    assert_eq!(
        verify_record(
            &codex_gate,
            &json!({
                "seat": "gate",
                LAUNCH_RECORD: gate_record,
                "result_delivery": ResultDoor::LastMessage.word(),
                "native_controls": empty_plan,
            })
        ),
        Err(VerifyRecordRefusal::InlineCodexDoor(
            InlineCodexDoorRefusal::EmptyNativePlan {
                seat: "'gate'".to_string(),
                denied: 1,
            }
        ))
    );
}

#[test]
fn each_inline_codex_judgment_check_refuses_in_its_own_variant() {
    let (codex_gate, gate_exp) = sealed_codex_gate();
    let gate_record = codex_gate.launch_record();
    let plan_without_denial = json!({
        "inventory": "known",
        "harness": "codex",
        "provider": "codex",
        "on": [],
        "off": ["web-search"],
        "argv": ["-c", "model_reasoning_effort=\"high\""],
        "guards": [],
    });
    assert!(matches!(
        verify_record(
            &codex_gate,
            &json!({
                "seat": "gate",
                LAUNCH_RECORD: gate_record,
                "result_delivery": ResultDoor::LastMessage.word(),
                "result_path": "/tmp/result.json",
                "native_controls": plan_without_denial,
            })
        ),
        Err(VerifyRecordRefusal::InlineCodexDoor(
            InlineCodexDoorRefusal::LaunchJudgment { seat, .. }
        )) if seat == "'gate'"
    ));
    let mut gate_with_capture = bare_spawn(vec![
        codex_driver_segment(),
        Segment::new(
            Origin::Local,
            &[
                "--sandbox".to_string(),
                "read-only".to_string(),
                "--output-last-message".to_string(),
                "/tmp/result.json".to_string(),
            ],
        ),
    ]);
    gate_with_capture.seal(gate_exp).unwrap();
    let capture_record = gate_with_capture.launch_record();
    assert_eq!(
        verify_record(
            &gate_with_capture,
            &json!({
                "seat": "gate",
                LAUNCH_RECORD: capture_record,
                "result_delivery": ResultDoor::LastMessage.word(),
                "result_path": "/tmp/result.json",
                "native_controls": plan_without_denial,
            })
        ),
        Err(VerifyRecordRefusal::InlineCodexDoor(
            InlineCodexDoorRefusal::UnexpressedDenial {
                seat: "'gate'".to_string(),
                power: "'web-search'".to_string(),
            }
        ))
    );
}

#[test]
fn each_expected_state_and_supplied_check_refuses_in_its_own_variant() {
    let outcome = unmeasured_outcome();
    assert_eq!(
        expected_state(&outcome, None, None),
        Err(ExpectedStateRefusal::LocalDeclarationUnjudged)
    );
    let unavailable = Candidate {
        agent: "work".to_string(),
        model: "m".to_string(),
        effort: None,
        provider: "codex".to_string(),
        argv: Vec::new(),
        hands_fragment: Vec::new(),
        harness: crate::agents::HarnessHands::default(),
        resume: crate::agents::ResumeAssessment::default(),
        hands_notice: None,
        route_overlay: None,
        route_credential: None,
        lowering: Lowering::Unavailable,
    };
    assert_eq!(
        expected_state(&outcome, Some(&unavailable), None),
        Err(ExpectedStateRefusal::CandidateNoComposition)
    );
    assert_eq!(
        supplied(&["cmd".to_string()], Some(&unavailable)),
        Err(SuppliedRefusal::NoComposition)
    );

    let unlowered_facts = crate::bundle::SiteFacts {
        local: Some(crate::agents::LocalTools {
            allow: Some(vec!["read".to_string()]),
            sandbox: None,
        }),
        ..Default::default()
    };
    assert_eq!(
        expected_state(&outcome, None, Some(&unlowered_facts)),
        Err(ExpectedStateRefusal::InlineRestrictionNotLowered)
    );

    let mut missing_template_facts = unlowered_facts;
    missing_template_facts.inline_local = Some(crate::agents::LocalLowering {
        segment: Segment::new(
            Origin::Local,
            &["--allowedTools".to_string(), "Read".to_string()],
        ),
        limits: vec!["Read".to_string()],
    });
    assert_eq!(
        expected_state(&outcome, None, Some(&missing_template_facts)),
        Err(ExpectedStateRefusal::MissingDeclaredTemplate)
    );

    let make_composed = |segments: Vec<Segment>| Candidate {
        lowering: Lowering::Composed(crate::agents::Composition {
            segments,
            effort: None,
            mcp: crate::bundle::McpIntent::Empty,
            intent: crate::agents::Intent {
                allow: AllowIntent::Unspecified,
                hands: HandsIntent::None,
                sandbox: SandboxIntent::Unspecified,
            },
            application: Application::Unrestricted,
            template: TemplateExpectation::None,
            serving: Box::default(),
        }),
        ..unavailable.clone()
    };
    let empty_composed = make_composed(Vec::new());
    assert_eq!(
        supplied(&[], Some(&empty_composed)),
        Err(SuppliedRefusal::ComposedDispatch(
            ComposedDispatchError::Empty
        ))
    );
    let mismatched_composed = make_composed(vec![codex_driver_segment()]);
    assert_eq!(
        supplied(&["other".to_string()], Some(&mismatched_composed)),
        Err(SuppliedRefusal::CommandMismatch)
    );
}

#[test]
fn every_launch_refusal_reads_as_it_always_has() {
    assert_eq!(
        SealRefusal::TemplateMismatch.to_string(),
        "dispatch refused: the permission template this spawn emits is not the one its \
         expected state records from the adapter's declaration; a template omitted, \
         altered or added on its way into the command is never sealed as the engine's \
         (operator ruling of 2026-09-24, the permission template at inline sites; \
         rebuild unit 5c-fix)"
    );
    assert_eq!(
        SealRefusal::UnreadableLocalSegments {
            harness: "codex".to_string(),
            at: 0,
            cause: "is unknown".to_string(),
        }
        .to_string(),
        "dispatch refused: the engine's own `local` segments of this spawn cannot be \
         read under the 'codex' grammar (argument 1: it is unknown), so the sandbox class \
         they express cannot be checked against its expected state; an unreadable \
         contribution is never sealed as the engine's (operator ruling 2 of 2026-09-23; \
         rebuild unit 5d)"
    );
    assert_eq!(
        SealRefusal::SandboxMismatch.to_string(),
        "dispatch refused: the sandbox class this spawn's own `local` segments express \
         is not the one its expected state records from the site's typed declaration; a \
         class omitted, altered or added on its way into the command is never sealed as \
         the engine's (operator ruling 2 of 2026-09-23; ruling of 2026-09-25, inline \
         Codex sandbox classes; rebuild unit 5d)"
    );
    assert_eq!(
        VerifyServingRefusal::UnexpectedInputs.to_string(),
        "dispatch refused: the input carries sealed serving inputs ('serving_inputs') \
         the engine sealed none for, and they are never accepted from anything but the \
         dispatch that sealed them (rebuild unit 14a2; design D5.7)"
    );
    assert_eq!(
        VerifyServingRefusal::Decode(ServingRefusal(FieldFault {
            path: "serving".to_string(),
            kind: FaultKind::Missing,
        }))
        .to_string(),
        "refusing the sealed serving inputs: 'serving' is missing; the inputs a final \
         command is rebuilt from are never repaired into empty or default ones, nor \
         recovered from its argv (rebuild unit 14a2; design D5.7, D6)"
    );
    assert_eq!(
        VerifyServingRefusal::Mismatch.to_string(),
        "dispatch refused: the serving inputs handed over are not the ones the engine sealed \
         beside this spawn's record; a dialect, pin or hands declaration that differs is never \
         trusted by its shape (rebuild unit 14a2; design D5.7, D6)"
    );
}

#[test]
fn every_inline_codex_door_refusal_reads_as_it_always_has() {
    assert_eq!(
        InlineCodexDoorRefusal::ResultDoorMismatch {
            seat: "'gate'".to_string(),
            class: crate::agents::Sandbox::ReadOnly,
        }
        .to_string(),
        "dispatch refused: the inline Codex launch of seat 'gate' is admitted 'read-only', \
         a gate, but its input names the file result door; the door follows the admitted \
         class, a gate's result reaching the engine only through the last-message door and a \
         work seat's only through the file it writes (decision 0046 ruling 4; operator ruling \
         2 of 2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
    assert_eq!(
        InlineCodexDoorRefusal::ResultDoorMismatch {
            seat: "'work'".to_string(),
            class: crate::agents::Sandbox::WorkspaceWrite,
        }
        .to_string(),
        "dispatch refused: the inline Codex launch of seat 'work' is admitted 'workspace-write', \
         a work seat, but its input names the last-message result door; the door follows the \
         admitted class, a gate's result reaching the engine only through the last-message door \
         and a work seat's only through the file it writes (decision 0046 ruling 4; operator \
         ruling 2 of 2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
    assert_eq!(
        InlineCodexDoorRefusal::UnreadableNativePlan {
            seat: "'gate'".to_string(),
        }
        .to_string(),
        "dispatch refused: the native plan of seat 'gate' is null or cannot be read, so the \
         launch has no capability authority; the reader's cause is not echoed, because it can \
         carry the plan's own text (rebuild unit 5d-fix-c1) (decision 0046 ruling 4; operator \
         ruling 2 of 2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
    assert_eq!(
        InlineCodexDoorRefusal::MissingNativePlan {
            seat: "'gate'".to_string(),
            denied: 1,
        }
        .to_string(),
        "dispatch refused: the inline Codex launch of seat 'gate' carries no native plan, \
         while its sealed expectation denies 1 native power(s); only the plan's OFF argv \
         expresses a denial, so without it the harness would run at its own defaults \
         (decision 0065 ruling 4; rebuild unit 5d-fix-c1) (decision 0046 ruling 4; operator \
         ruling 2 of 2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
    assert_eq!(
        InlineCodexDoorRefusal::EmptyNativePlan {
            seat: "'gate'".to_string(),
            denied: 2,
        }
        .to_string(),
        "dispatch refused: the inline Codex launch of seat 'gate' carries a native plan with \
         no argv, while its sealed expectation denies 2 native power(s); only the plan's OFF \
         argv expresses a denial, so without it the harness would run at its own defaults \
         (decision 0065 ruling 4; rebuild unit 5d-fix-c1) (decision 0046 ruling 4; operator \
         ruling 2 of 2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
    let cause = grammar::judge_inline_codex_launch(
        SandboxIntent::ReadOnly,
        &[],
        Some("/tmp/result.json"),
        None,
    )
    .unwrap_err();
    let launch_judgment = InlineCodexDoorRefusal::LaunchJudgment {
        seat: "'gate'".to_string(),
        cause: cause.clone(),
    };
    assert_eq!(
        launch_judgment.to_string(),
        format!(
            "dispatch refused: {} {INLINE_CODEX_DOOR_CITATION}",
            crate::bundle::inline_codex_refusal("gate", &cause)
        )
    );
    assert_eq!(
        launch_judgment.to_string(),
        "dispatch refused: the inline Codex launch of seat 'gate' carries no sandbox fragment of \
         the site's 'read-only' class in the engine's `local` contribution, so the class it was \
         admitted with would not reach the harness (decision 0046 ruling 4; operator ruling 2 of \
         2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
    assert_eq!(
        InlineCodexDoorRefusal::UnexpressedDenial {
            seat: "'gate'".to_string(),
            power: "'web-search'".to_string(),
        }
        .to_string(),
        "dispatch refused: the inline Codex launch of seat 'gate' does not express its sealed \
         native denial of 'web-search'; a denial is something the launch proves, so a plan whose \
         OFF argv was removed or changed is refused, never trusted by its claim (decision \
         0066; rebuild unit 5d-fix-c1) (decision 0046 ruling 4; operator ruling 2 of \
         2026-09-23; ruling of 2026-09-25; rebuild unit 5d-fix-b)"
    );
}

#[test]
fn every_verify_expected_and_supplied_refusal_reads_as_it_always_has() {
    assert_eq!(
        VerifyRecordRefusal::UnexpectedRecord.to_string(),
        "dispatch refused: the input carries a private launch record ('launch_record') \
         the engine sealed no record for, and a record is never accepted from anything \
         but the dispatch that sealed it (decision 0065 slice one, design D5.7)"
    );
    assert_eq!(
        VerifyRecordRefusal::Decode(RecordRefusal(FieldFault {
            path: "record".to_string(),
            kind: FaultKind::Missing,
        }))
        .to_string(),
        "refusing the private launch record: 'record' is missing; a record is never \
         repaired into an empty or default one (decision 0065 slice one, design D5.7)"
    );
    assert_eq!(
        VerifyRecordRefusal::RecordMismatch.to_string(),
        "dispatch refused: the private launch record handed over is not the one the engine \
         sealed for this spawn; a record whose segments, origins or expected state differ is \
         never trusted by its shape (decision 0065 slice one, design D5.7)"
    );
    assert_eq!(
        VerifyRecordRefusal::Reassemble(ReassembleRefusal {
            first: 1,
            recorded: 2,
            supplied: 3,
        })
        .to_string(),
        "refusing the private launch record: its segments do not reassemble the arguments \
         supplied; they first differ at argument 1 (2 recorded, 3 supplied), and an argument \
         whose origin is not recorded is never trusted by its bytes (decision 0065 slice one, \
         design D5.7)"
    );
    for (refusal, expected) in [
        (
            ExpectedStateRefusal::CandidateNoComposition,
            "dispatch refused: the selected candidate carries no composition, so no launch record \
             can be sealed for this site; a record is sealed from typed facts and never repaired \
             into a default one (decision 0065 slice one, design D5.7)",
        ),
        (
            ExpectedStateRefusal::LocalDeclarationUnjudged,
            "dispatch refused: the site's local declaration was never judged, so no launch record \
             can be sealed for this site; a record is sealed from typed facts and never repaired \
             into a default one (decision 0065 slice one, design D5.7)",
        ),
        (
            ExpectedStateRefusal::InlineRestrictionNotLowered,
            "dispatch refused: the inline site declares a typed local restriction no inline \
             command lowers, so no launch record can be sealed for this site; a record is sealed \
             from typed facts and never repaired into a default one (decision 0065 slice one, \
             design D5.7)",
        ),
        (
            ExpectedStateRefusal::MissingDeclaredTemplate,
            "dispatch refused: the inline site's lowered restriction carries no recorded \
             declaration of its adapter's permission template, so no launch record can be sealed \
             for this site; a record is sealed from typed facts and never repaired into a default \
             one (decision 0065 slice one, design D5.7)",
        ),
    ] {
        assert_eq!(refusal.to_string(), expected);
    }
    assert_eq!(
        SuppliedRefusal::ComposedDispatch(ComposedDispatchError::Empty).to_string(),
        "dispatch refused: composed candidate carries no driver template segment \
         to verify its dispatch kind"
    );
    assert_eq!(
        SuppliedRefusal::CommandMismatch.to_string(),
        "dispatch refused: the command handed to composition is not the selected \
         candidate's own composition, and an argument whose origin is not carried is never \
         trusted by its bytes (decision 0065 slice one, design D5.7)"
    );
    assert_eq!(
        SuppliedRefusal::NoComposition.to_string(),
        "dispatch refused: the selected candidate carries no composition, so who supplied \
         its arguments is unknown (decision 0065 slice one, design D5.7)"
    );
}
