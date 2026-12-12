//! `refusal.rs`'s own unit tests: every check across capability-plan decoding,
//! launch-argument provenance, private launch records, sealed serving inputs,
//! reassembly, verified roles, and declared values names its own typed variant,
//! and every variant's `Display` is pinned once as today's exact bytes (#353).

use serde_json::json;

use super::*;
use crate::native_controls::{
    declared_values, grammar, launch_arguments, managed, reassemble, verified_role, LaunchRecord,
    Origin, SealedServing, Segment, ROLE_TEXT,
};

#[test]
fn each_managed_and_decode_check_refuses_in_its_own_variant() {
    assert_eq!(managed(&json!({})), Ok(None));
    assert_eq!(
        managed(&json!({"native_controls": null})),
        Err(ManagedRefusal::NoAuthority)
    );
    assert_eq!(
        managed(&json!({"native_controls": []})),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::NotObject))
    );
    assert_eq!(
        managed(&json!({"native_controls": {"inventory": 7}})),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::NotString {
            path: "inventory".to_string()
        }))
    );
    assert_eq!(
        managed(&json!({"native_controls": {"inventory": "bogus"}})),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::InvalidInventory))
    );
    assert_eq!(
        managed(&json!({"native_controls": {"inventory": "known"}})),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::Missing {
            path: "guards".to_string()
        }))
    );
    assert_eq!(
        managed(&json!({"native_controls": {"inventory": "known", "guards": {}}})),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::GuardsNotArray))
    );
    assert_eq!(
        managed(&json!({
        "native_controls": {
        "inventory": "known",
        "guards": [{"capability": "web_search", "flags": "not-array"}]
        }
        })),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::NotStringArray {
            path: "guards[0].flags".to_string()
        }))
    );
    assert_eq!(
        managed(&json!({
        "native_controls": {
        "inventory": "known",
        "guards": [],
        "admits": []
        }
        })),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::AdmitsNotObject))
    );
    assert_eq!(
        managed(&json!({
        "native_controls": {
        "inventory": "unmeasured",
        "provider": "p",
        "harness": "h",
        "reason": "r",
        "hands": -1
        }
        })),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::InvalidHandsCount))
    );
    assert_eq!(
        managed(&json!({
        "native_controls": {
        "inventory": "known",
        "provider": "dsh",
        "harness": "dsh",
        "guards": [],
        "on": [],
        "off": [],
        "argv": [],
        "overlay": "bad"
        }
        })),
        Err(ManagedRefusal::Unreadable(DecodeRefusal::Overlay))
    );
}

#[test]
fn each_launch_arguments_and_reassemble_and_role_check_refuses_in_its_own_variant() {
    assert_eq!(
        launch_arguments(&json!({}), &[]),
        Err(LaunchArgumentsRefusal::Missing)
    );
    assert_eq!(
        launch_arguments(&json!({"launch_arguments": {"authored": []}}), &[]),
        Err(LaunchArgumentsRefusal::Unreadable)
    );
    assert_eq!(
        launch_arguments(
            &json!({"launch_arguments": {"authored": ["--a"], "managed": []}}),
            &["--b".to_string()]
        ),
        Err(LaunchArgumentsRefusal::Mismatch)
    );
    assert_eq!(
        reassemble(
            &[Segment::new(Origin::Authored, &["--a".to_string()])],
            &["--a".to_string(), "--b".to_string()]
        ),
        Err(ReassembleRefusal {
            first: 1,
            recorded: 1,
            supplied: 2
        })
    );
    assert_eq!(
        verified_role(&json!({"role_path": "roles/work.md"})),
        Err(VerifiedRoleRefusal::MissingRoleText)
    );
    assert_eq!(
        verified_role(&json!({"role_path": "roles/work.md", ROLE_TEXT: "ok"})),
        Ok(())
    );
}

#[test]
fn each_record_and_serving_fault_kind_refuses_in_its_own_variant() {
    assert_eq!(
        LaunchRecord::decode(None),
        Err(RecordRefusal(FieldFault::new("record", FaultKind::Missing)))
    );
    assert_eq!(
        LaunchRecord::decode(Some(&json!(null))),
        Err(RecordRefusal(FieldFault::new("record", FaultKind::Null)))
    );
    assert_eq!(
        LaunchRecord::decode(Some(&json!([]))),
        Err(RecordRefusal(FieldFault::new(
            "record",
            FaultKind::NotObject
        )))
    );
    assert_eq!(
        LaunchRecord::decode(Some(&json!({"segments": [], "expected": {}, "extra": 1}))),
        Err(RecordRefusal(FieldFault::new(
            "record",
            FaultKind::UnknownMember
        )))
    );
    assert_eq!(
        LaunchRecord::decode(Some(&json!({"segments": "bad", "expected": {}}))),
        Err(RecordRefusal(FieldFault::new(
            "record.segments",
            FaultKind::NotArray
        )))
    );
    assert_eq!(
        LaunchRecord::decode(Some(&json!({
        "segments": [{"origin": 7, "argv": []}],
        "expected": {}
        }))),
        Err(RecordRefusal(FieldFault::new(
            "record.segments[0].origin",
            FaultKind::NotString
        )))
    );
    assert_eq!(
        LaunchRecord::decode(Some(&json!({
        "segments": [{"origin": "alien", "argv": []}],
        "expected": {}
        }))),
        Err(RecordRefusal(FieldFault::new(
            "record.segments[0].origin",
            FaultKind::InvalidOrigin
        )))
    );
}

#[test]
fn each_serving_fault_kind_refuses_in_its_own_variant() {
    assert_eq!(
        SealedServing::decode(None),
        Err(ServingRefusal(FieldFault::new(
            "serving",
            FaultKind::Missing
        )))
    );
    assert_eq!(
        SealedServing::decode(Some(&json!(null))),
        Err(ServingRefusal(FieldFault::new("serving", FaultKind::Null)))
    );
    assert_eq!(
        SealedServing::decode(Some(&json!({
        "dialect": {},
        "pins": [],
        "spec": {"kind": "none"},
        "isolation": "bad"
        }))),
        Err(ServingRefusal(FieldFault::new(
            "serving.isolation",
            FaultKind::NotIsolationIntent
        )))
    );
    let mut serving = SealedServing::default().value();
    serving["dialect"]["stands"] = json!({"kind": "bogus"});
    assert_eq!(
        SealedServing::decode(Some(&serving)),
        Err(ServingRefusal(FieldFault::new(
            "serving.dialect.stands.kind",
            FaultKind::UnknownKind
        )))
    );
    let mut serving = SealedServing::default().value();
    serving["spec"] = json!({"kind": "typed", "declaration": "bogus"});
    assert_eq!(
        SealedServing::decode(Some(&serving)),
        Err(ServingRefusal(FieldFault::new(
            "serving.spec.declaration",
            FaultKind::NotHandsDeclaration
        )))
    );
    let mut serving = SealedServing::default().value();
    serving["spec"] = json!({"kind": "typed", "declaration": "workspace"});
    assert_eq!(
        SealedServing::decode(Some(&serving)),
        Err(ServingRefusal(FieldFault::new(
            "serving.spec.declaration",
            FaultKind::NonCanonicalHandsDeclaration
        )))
    );
}

#[test]
fn each_declared_value_check_refuses_in_its_own_variant() {
    let parse_one = |harness: &str, argv: &[&str]| {
        let owned: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
        grammar::parse(harness, &owned)
            .unwrap()
            .unwrap()
            .nodes
            .remove(0)
    };
    let empty_pattern = parse_one("claude", &["--allowedTools", "Read,,Edit"]);
    assert_eq!(
        declared_values("claude", &empty_pattern),
        Err(DeclaredValueRefusal::ListValue {
            position: 1,
            refusal: grammar::ManagedPatternRefusal::EmptyPattern
        })
    );
    let bad_name = parse_one("claude", &["--allowedTools", "9Bad"]);
    assert_eq!(
        declared_values("claude", &bad_name),
        Err(DeclaredValueRefusal::ListValue {
            position: 1,
            refusal: grammar::ManagedPatternRefusal::InvalidName
        })
    );
    let bad_specifier = parse_one("claude", &["--allowedTools", "Bash()"]);
    assert_eq!(
        declared_values("claude", &bad_specifier),
        Err(DeclaredValueRefusal::ListValue {
            position: 1,
            refusal: grammar::ManagedPatternRefusal::InvalidSpecifier
        })
    );
    let too_many = vec!["Read"; 65].join(",");
    let over_count = parse_one("claude", &["--allowedTools", &too_many]);
    assert_eq!(
        declared_values("claude", &over_count),
        Err(DeclaredValueRefusal::ListValue {
            position: 1,
            refusal: grammar::ManagedPatternRefusal::TooManyPatterns
        })
    );
    let bad_cfg = parse_one("codex", &["-c", "model=\"gpt-5\""]);
    assert_eq!(
        declared_values("codex", &bad_cfg),
        Err(DeclaredValueRefusal::ConfigValue {
            position: 1,
            refusal: grammar::LaunchSettingRefusal::UnknownKey
        })
    );
    let bad_sandbox = parse_one("codex", &["--sandbox", "unrestricted"]);
    assert_eq!(
        declared_values("codex", &bad_sandbox),
        Err(DeclaredValueRefusal::SandboxOutOfBounds)
    );
    let unbounded = parse_one("claude", &["--permission-mode", "plan"]);
    assert_eq!(
        declared_values("claude", &unbounded),
        Err(DeclaredValueRefusal::UnboundedPermissionControl)
    );
}

#[test]
fn every_native_control_refusal_reads_as_it_always_has() {
    assert_eq!(DecodeRefusal::NotObject.to_string(), "it is not an object");
    assert_eq!(
        DecodeRefusal::NotString {
            path: "provider".to_string()
        }
        .to_string(),
        "'provider' is not a string"
    );
    assert_eq!(
        DecodeRefusal::NotStringArray {
            path: "argv".to_string()
        }
        .to_string(),
        "'argv' is not an array of strings"
    );
    assert_eq!(
        DecodeRefusal::Missing {
            path: "guards".to_string()
        }
        .to_string(),
        "'guards' is missing"
    );
    assert_eq!(
        DecodeRefusal::InvalidInventory.to_string(),
        "'inventory' is not known or unmeasured"
    );
    assert_eq!(
        DecodeRefusal::GuardsNotArray.to_string(),
        "'guards' is not an array"
    );
    assert_eq!(
        DecodeRefusal::AdmitsNotObject.to_string(),
        "'admits' is not an object"
    );
    assert_eq!(
        DecodeRefusal::InvalidHandsCount.to_string(),
        "'hands' is not a count of arguments"
    );
    assert_eq!(
        DecodeRefusal::Overlay.to_string(),
        "'overlay' is not a list of DSH web keys"
    );
    assert_eq!(
        ManagedRefusal::NoAuthority.to_string(),
        "refusing to invoke the agent CLI: the engine computed no capability authority for \
 this site, and a harness is never launched on its own defaults — everything is off \
 until the realm lists it (decision 0065 ruling 4)"
    );
    assert_eq!(
        ManagedRefusal::Unreadable(DecodeRefusal::NotObject).to_string(),
        "refusing to invoke the agent CLI: the engine's capability plan for this site \
 cannot be read (it is not an object). A plan is never repaired into an empty one: a \
 harness launched on a guess is launched on its own defaults (decision 0066 ruling 2)"
    );
    assert_eq!(
        LaunchArgumentsRefusal::Missing.to_string(),
        "refusing to invoke the agent CLI: the engine recorded no provenance for this site's \
 arguments. What a recipe authored and what the engine composed are judged apart, and an \
 argv whose provenance is unknown is never trusted by its bytes (decision 0066 ruling 4)"
    );
    assert_eq!(
        LaunchArgumentsRefusal::Unreadable.to_string(),
        "refusing to invoke the agent CLI: the engine's record of this site's arguments cannot be \
 read. What a recipe authored and what the engine composed are judged apart, and an argv \
 whose provenance is unknown is never trusted by its bytes (decision 0066 ruling 4)"
    );
    assert_eq!(
        LaunchArgumentsRefusal::Mismatch.to_string(),
        "refusing to invoke the agent CLI: the engine's record of this site's arguments does not \
 reassemble the arguments the driver was handed. What a recipe authored and what the \
 engine composed are judged apart, and an argv whose provenance is unknown is never \
 trusted by its bytes (decision 0066 ruling 4)"
    );
}

#[test]
fn every_record_serving_and_declared_refusal_reads_as_it_always_has() {
    for (kind, text) in [
        (FaultKind::Missing, "is missing"),
        (FaultKind::Null, "is null"),
        (FaultKind::NotObject, "is not an object"),
        (FaultKind::UnknownMember, "carries an unknown member"),
        (FaultKind::NotString, "is not a string"),
        (FaultKind::NotArray, "is not an array"),
        (FaultKind::UnknownKind, "names no known kind"),
        (
            FaultKind::InvalidOrigin,
            "is not one of authored, template, local, hands or native",
        ),
        (FaultKind::Empty, "is empty"),
        (
            FaultKind::NotIsolationIntent,
            "is not an MCP isolation intent",
        ),
        (FaultKind::NotHandsDeclaration, "is not a hands declaration"),
        (
            FaultKind::NonCanonicalHandsDeclaration,
            "is not a hands declaration's canonical form",
        ),
    ] {
        assert_eq!(kind.to_string(), text);
    }
    assert_eq!(
        RecordRefusal(FieldFault::new(
            "record.expected.template.argv",
            FaultKind::Empty
        ))
        .to_string(),
        "refusing the private launch record: 'record.expected.template.argv' is empty; a record \
 is never repaired into an empty or default one (decision 0065 slice one, design D5.7)"
    );
    assert_eq!(
        ServingRefusal(FieldFault::new("serving", FaultKind::Missing)).to_string(),
        "refusing the sealed serving inputs: 'serving' is missing; the inputs a final command is \
 rebuilt from are never repaired into empty or default ones, nor recovered from its argv \
 (rebuild unit 14a2; design D5.7, D6)"
    );
    assert_eq!(
        ReassembleRefusal {
            first: 2,
            recorded: 3,
            supplied: 4,
        }
        .to_string(),
        "refusing the private launch record: its segments do not reassemble the arguments \
 supplied; they first differ at argument 2 (3 recorded, 4 supplied), and an argument \
 whose origin is not recorded is never trusted by its bytes (decision 0065 slice one, \
 design D5.7)"
    );
    assert_eq!(
        VerifiedRoleRefusal::MissingRoleText.to_string(),
        "refusing to invoke the agent CLI: the engine named a charter for this site but \
 handed over none of its text. What a seat is told is read once, where the pin is \
 compared; a driver that opened the path itself would read whatever it said by \
 then (decision 0066 ruling 5)"
    );
    assert_eq!(
        DeclaredValueRefusal::ListValue {
            position: 1,
            refusal: grammar::ManagedPatternRefusal::TooManyPatterns
        }
        .to_string(),
        "value 1 joins more than 64 patterns"
    );
    assert_eq!(
        DeclaredValueRefusal::ConfigValue {
            position: 2,
            refusal: grammar::LaunchSettingRefusal::UnknownKey
        }
        .to_string(),
        "value 2 assigns a key outside the closed set an inline Codex launch admits"
    );
    assert_eq!(
        DeclaredValueRefusal::SandboxOutOfBounds.to_string(),
        "names a value outside its bounded set: read-only, workspace-write, danger-full-access"
    );
    assert_eq!(
        DeclaredValueRefusal::UnboundedPermissionControl.to_string(),
        "is a permission control whose values the engine records no bounded set for, so no \
 declared value of it can be read"
    );
}

#[test]
fn every_rebuild_refusal_variant_reads_as_it_always_has() {
    use super::RebuildRefusal;
    for (refusal, expected) in [
 (
 RebuildRefusal::DshOnlyOnStdinHarness,
 "a staged overlay, a stream shape or a prompt argument, which only a dsh command carries, while this harness reads its prompt on stdin",
 ),
 (
 RebuildRefusal::CodexRejoinSandboxUnavailable,
 "a rejoin its driver declines, no class to re-impose",
 ),
 (
 RebuildRefusal::CodexRejoinUnsupportedSandbox,
 "a rejoin its driver declines, an unsupported class",
 ),
 (
 RebuildRefusal::CodexRejoinUncarriableArgument,
 "a rejoin its driver declines, an argument a rejoin cannot carry",
 ),
 (
 RebuildRefusal::CodexRejoinRestrictionsUnavailable,
 "a rejoin its driver declines, restrictions unavailable",
 ),
 (
 RebuildRefusal::DshMissingOverlayOrPrompt,
 "no staged overlay or no prompt, which every dsh command carries",
 ),
 (
 RebuildRefusal::DshRejoinWithoutStream,
 "a rejoin without the stream reading a dsh rejoin is spawned under",
 ),
 (
 RebuildRefusal::UnmodelledQoder,
 "a qoder command, which no modelled grammar reads back",
 ),
 (
 RebuildRefusal::UnmodelledAgy,
 "an agy command, which no modelled grammar reads back",
 ),
    ] {
 assert_eq!(refusal.to_string(), expected);
    }
}
