//! The operator's 2026-09-15 ruling, at the composition it has to hold in:
//! “keep decision 0030's rejoin live, do not regress codex.”
//!
//! Main rejoins the Codex work seats the shipped recipes INLINE, through a
//! raw `driver.command` rather than the agent library. `Bundle::compile_with`
//! reads the adapter each inline built-in driver names and carries that
//! adapter's measured resume assessment on the compiled bundle, so the
//! engine can place it in the driver's private start context exactly as it
//! does for an agent-resolved site. Before this, an inline seat carried no
//! assessment, the gate read `unsupported-resume` and main's shipping retry
//! spawned cold — the regression this test names.
//!
//! The shipped Claude 2.1.336 `boxed-workspace` and `work-site` assessments
//! are carried on the inline gate seat in `recipes/preflight`.
//! `classes: ["work"]` excludes that gate from resume offers.
//! The shipped DSH 0.2.2-rc.5 `headless-work` assessment is carried on
//! `recipes/research-dsh`'s inline `researcher` seat.

use std::path::PathBuf;

use brokkr_runtime::Bundle;

/// The workspace root: this file lives at `crates/brokkr-runtime/tests/`.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn compile(relative: &str) -> Bundle {
    let root = workspace();
    Bundle::compile_with(
        &root.join(relative),
        &root.join("agents"),
        &root.join("adapters"),
    )
    .unwrap_or_else(|e| panic!("{relative} must compile: {e}"))
}

/// The shipped inline Codex work seats main rejoins carry the preserved
/// `work-site` assessment, scoped to the author-written coordinate
/// (`boundary: not applicable`) beside the engine-composed `harness` one.
#[test]
fn the_shipped_inline_codex_work_seats_carry_the_preserved_assessment() {
    for relative in ["recipes/standby", "recipes/wager-harness"] {
        let bundle = compile(relative);
        let assessment = bundle
            .inline_resume
            .get("implement")
            .unwrap_or_else(|| panic!("{relative} implements inline through codex"));
        assert_eq!(
            assessment["work-site"]["status"], "supported",
            "{relative} must preserve main's inline Codex rejoin: {assessment}"
        );
        let boundaries = assessment["work-site"]["boundaries"]
            .as_array()
            .unwrap_or_else(|| panic!("{relative}: boundaries must be an array"));
        assert!(
            boundaries.iter().any(|word| word == "not applicable"),
            "{relative}: the inline coordinate's boundary must be declared: {boundaries:?}"
        );
        assert_eq!(
            assessment["work-site"]["hands"], "none",
            "{relative}: an inline seat carries no hands"
        );
    }
}

/// Preflight's inline judge carries Claude's Linux-qualified 2.1.336 shapes
/// (where `classes: ["work"]` never covers a gate-class seat), and
/// Research DSH's inline researcher carries DSH's Linux-qualified 0.2.2-rc.5
/// `headless-work` shape.
#[test]
fn the_other_shipped_shapes_carry_their_measured_status_at_inline_sites() {
    let preflight = compile("recipes/preflight");
    let claude_assessment = preflight
        .inline_resume
        .get("review")
        .expect("recipes/preflight: seat 'review' is inline");
    for (shape, boundary, hands) in [
        ("boxed-workspace", "namespace", "boxed"),
        ("work-site", "not applicable", "none"),
    ] {
        assert_eq!(
            claude_assessment[shape]["status"], "supported",
            "recipes/preflight claude {shape}: {claude_assessment}"
        );
        assert_eq!(
            claude_assessment[shape]["identity"]["applies_to"], "2.1.336",
            "recipes/preflight claude {shape}: {claude_assessment}"
        );
        assert_eq!(
            claude_assessment[shape]["boundaries"],
            serde_json::json!([boundary]),
            "recipes/preflight claude {shape}: {claude_assessment}"
        );
        assert_eq!(
            claude_assessment[shape]["hands"], hands,
            "recipes/preflight claude {shape}: {claude_assessment}"
        );
    }

    let dsh = compile("recipes/research-dsh");
    let dsh_assessment = dsh
        .inline_resume
        .get("researcher")
        .expect("recipes/research-dsh: seat 'researcher' is inline");
    assert_eq!(
        dsh_assessment["headless-work"]["status"], "supported",
        "recipes/research-dsh must carry DSH's qualified headless-work shape: {dsh_assessment}"
    );
    assert_eq!(
        dsh_assessment["headless-work"]["identity"]["applies_to"], "0.2.2-rc.5",
        "recipes/research-dsh headless-work identity: {dsh_assessment}"
    );
}
