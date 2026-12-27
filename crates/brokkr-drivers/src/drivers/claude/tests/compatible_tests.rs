//! A boxed Claude rejoin across releases of one major version (#1240): which
//! versions the plan admits, and what the driver retracts when it stops one.

use serde_json::{json, Value};

use super::super::{ClaudeDriver, CLAUDE_SHAPE};
use super::{fake_versioned_cli, plan_via_driver, seal_claude_boxed_launch};
use crate::adapter_data::AdapterKind;
use crate::adapters::{Emitted, LaunchHold, LaunchPlan, Step};
use crate::drivers::tests::helpers::{resume_input_standing, strings};
use crate::native_controls::{SealedAssessment, SealedBoundary};

const MEASURED: &str = "2.1.336";
const SESSION: &str = "019c4b7e-0000-7000-8000-000000001240";

/// The plan of a boxed rejoin of a root `root` opened, by a CLI reporting
/// `installed`, under a shape measured at [`MEASURED`].
fn plan(installed: &str, root: Value, semver_compatible: bool) -> LaunchPlan {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", &format!("{installed} (Claude Code)"));
    let mut input = resume_input_standing(CLAUDE_SHAPE, MEASURED, "namespace", "boxed", "/work");
    let context = &mut input["resume_context"];
    context["originating_harness_version"] = root;
    context["assessment"][CLAUDE_SHAPE]["identity"]["semver_compatible"] = json!(semver_compatible);
    let (extra, input) = seal_claude_boxed_launch(
        input,
        "/work",
        SealedBoundary::Namespace,
        &strings(&["--permission-mode", "acceptEdits"]),
        Vec::new(),
        &[(CLAUDE_SHAPE, SealedAssessment::Measured)],
    );
    plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        &bin,
        &extra,
        Some(SESSION),
        &input,
    )
    .expect("plan succeeds")
}

#[test]
fn a_declared_range_rejoins_later_releases_and_the_plan_names_them() {
    let measured = plan(MEASURED, json!(MEASURED), true);
    assert_eq!(measured.rejoining.as_deref(), Some(SESSION));
    assert_eq!(measured.unmeasured, None);

    for (installed, root) in [("2.1.356", MEASURED), ("2.2.0", "2.1.356")] {
        let warm = plan(installed, json!(root), true);
        assert_eq!(warm.rejoining.as_deref(), Some(SESSION), "{installed}");
        assert_eq!(warm.refusal, None, "{installed}");
        assert_eq!(warm.harness_version.as_deref(), Some(installed));
        assert_eq!(
            warm.unmeasured.map(|versions| versions.to_string()),
            Some(format!(
                "unmeasured harness {installed} (measured 2.1.336, root {root})"
            ))
        );
        assert_eq!(
            warm.command[1..],
            measured.command[1..],
            "{installed}: the restrictions are re-passed as on the measured release"
        );
    }
}

#[test]
fn a_version_outside_the_declared_range_starts_cold() {
    for (installed, root, semver_compatible) in [
        ("2.1.356", json!(MEASURED), false),
        (MEASURED, json!("2.1.356"), false),
        ("2.1.335", json!(MEASURED), true),
        ("3.0.0", json!(MEASURED), true),
        ("2.2.0-rc.1", json!(MEASURED), true),
        ("2.1.356", json!("2.1.335"), true),
        ("2.1.356", json!("3.0.0"), true),
        ("2.1.356", json!("0.9.0"), true),
        ("2.1.356", json!("latest"), true),
        ("2.1.356", Value::Null, true),
    ] {
        let cold = plan(installed, root.clone(), semver_compatible);
        let label = format!("{installed} over {root}, declared {semver_compatible}");
        assert_eq!(cold.rejoining, None, "{label}");
        assert_eq!(cold.refusal, Some("unverified-harness"), "{label}");
        assert_eq!(cold.unmeasured, None, "{label}");
        assert!(!cold.command.iter().any(|arg| arg == "--resume"), "{label}");
    }
}

#[test]
fn only_an_offered_root_of_a_known_version_is_retracted() {
    let retracted = |rejoining: Option<&str>, version: Option<&str>| {
        let hold = LaunchHold::new(
            "claude",
            LaunchPlan {
                rejoining: rejoining.map(str::to_string),
                harness_version: version.map(str::to_string),
                ..LaunchPlan::cold(Vec::new(), "claude-session", None)
            },
        );
        let mut rows = Vec::new();
        hold.retract_offer(&mut |data: &Emitted| rows.push((data.step, data.row.clone())));
        rows
    };
    let row = retracted(Some(SESSION), Some("2.1.356"));
    assert_eq!(row.len(), 1, "{row:?}");
    assert_eq!(row[0].0, Step::RootRetracted);
    assert_eq!(
        row[0].1["root_session"],
        json!({
            "kind": "claude-session",
            "id": SESSION,
            "harness_version": "2.1.356",
            "persistent": false,
        })
    );
    assert_eq!(retracted(None, Some("2.1.356")), []);
    assert_eq!(retracted(Some(SESSION), None), []);
}
