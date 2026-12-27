use serde_json::{json, Value};

use super::{resume_gate, standing_markers, ResumeGate};

fn boxed_work_input() -> Value {
    json!({
        "boundary": "namespace",
        "hands": "boxed",
        "resume_context": {
            "assessment": {
                "stream-work-site-boxed": {
                    "status": "supported",
                    "identity": {"version": "1.5.20", "applies_to": "1.5.20"},
                    "classes": ["work"],
                    "boundaries": ["namespace"],
                    "hands": "boxed",
                    "evidence": {
                        "interface": "l4-04",
                        "restrictions": "l4-14",
                        "root": "l4-04",
                        "accounting": "l4-box-facts.log"
                    },
                    "limitations": [],
                    "reason": null
                }
            }
        }
    })
}

/// H3 (#1492): `resume_gate` shares `resume_shape_covers` with the engine's
/// offer. A shape covering `("work", boundary, hands)` enables; omitting or
/// mismatching any one of the three members alone declines with
/// `restrictions-unavailable`.
#[test]
fn resume_gate_refuses_each_covering_member_alone() {
    const SHAPE: &str = "stream-work-site-boxed";
    let baseline = boxed_work_input();
    assert!(matches!(
        resume_gate(&baseline, SHAPE),
        ResumeGate::Enabled { ref pin } if pin.applies_to == "1.5.20"
    ));

    let mut wrong_class = baseline.clone();
    wrong_class["resume_context"]["assessment"][SHAPE]["classes"] = json!(["gate"]);

    let mut missing_class = baseline.clone();
    missing_class["resume_context"]["assessment"][SHAPE]
        .as_object_mut()
        .unwrap()
        .remove("classes");

    let mut wrong_boundary = baseline.clone();
    wrong_boundary["resume_context"]["assessment"][SHAPE]["boundaries"] = json!(["not applicable"]);

    let mut wrong_hands = baseline.clone();
    wrong_hands["resume_context"]["assessment"][SHAPE]["hands"] = json!("none");

    let mut missing_hands = baseline.clone();
    missing_hands["resume_context"]["assessment"][SHAPE]
        .as_object_mut()
        .unwrap()
        .remove("hands");

    for (label, case) in [
        ("class gate-only", wrong_class),
        ("class absent", missing_class),
        ("boundary mismatch", wrong_boundary),
        ("hands mismatch", wrong_hands),
        ("shape hands absent", missing_hands),
    ] {
        match resume_gate(&case, SHAPE) {
            ResumeGate::Disabled(token) => {
                assert_eq!(token, "restrictions-unavailable", "{label}");
            }
            ResumeGate::Enabled { .. } => panic!("{label}: must decline"),
        }
    }
}

/// Only the literal `true` opens the semver range; anything else is exact.
#[test]
fn resume_gate_reads_the_declared_range_and_nothing_else_as_one() {
    const SHAPE: &str = "stream-work-site-boxed";
    for (declared, compatible) in [
        (json!(true), true),
        (json!(false), false),
        (json!("true"), false),
        (Value::Null, false),
    ] {
        let mut input = boxed_work_input();
        input["resume_context"]["assessment"][SHAPE]["identity"]["semver_compatible"] =
            declared.clone();
        let ResumeGate::Enabled { pin } = resume_gate(&input, SHAPE) else {
            panic!("{declared}: the shape is supported");
        };
        assert_eq!(pin.semver_compatible, compatible, "{declared}");
    }
}

#[test]
fn standing_markers_extracts_string_pair_and_rejects_missing_or_non_string() {
    assert_eq!(
        standing_markers(&json!({"boundary": "namespace", "hands": "boxed"})),
        Some(("namespace", "boxed"))
    );
    assert_eq!(
        standing_markers(&json!({"boundary": "not applicable", "hands": "none"})),
        Some(("not applicable", "none"))
    );
    for malformed in [
        json!({"boundary": "namespace"}),
        json!({"hands": "boxed"}),
        json!({"boundary": 1, "hands": "boxed"}),
        json!({"boundary": "namespace", "hands": false}),
    ] {
        assert_eq!(standing_markers(&malformed), None, "{malformed}");
    }
}
