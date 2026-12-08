//! Multi-standing Claude resume and fail-closed standing-to-hands binding
//! matrix (`CLAUDE_REJOIN_STANDINGS`; decision 0056 addendum; decision 0075 R6;
//! #226).

use serde_json::{json, Value};

use super::super::{ClaudeDriver, CLAUDE_SHAPE, CLAUDE_WORK_SITE_SHAPE};
use super::{
    fake_versioned_cli, plan_via_driver, seal_claude_boxed_launch, seal_claude_unboxed_launch,
};
use crate::adapter_data::{AdapterKind, ClaudeRejoinStanding, CLAUDE_REJOIN_STANDINGS};
use crate::drivers::tests::helpers::{resume_input_standing, strings};
use crate::drivers::DriverError;
use crate::native_controls::{SealedAssessment, SealedBoundary};

const VERSION: &str = "2.1.280";
const SESSION: &str = "019c4b7e-0000-7000-8000-000000000226";

fn supported_entry(boundary: &str, hands: &str) -> Value {
    json!({
        "status": "supported",
        "identity": { "version": VERSION, "applies_to": VERSION },
        "classes": ["work"],
        "boundaries": [boundary],
        "hands": hands,
        "evidence": { "interface": "i", "restrictions": "r", "root": "o", "accounting": "a" },
        "limitations": [],
        "reason": null
    })
}

fn assert_declined(bin: &str, extra: &[String], input: &Value, refusal: &str, label: &str) {
    let declined = plan(bin, extra, Some(SESSION), input);
    assert_eq!(declined.rejoining, None, "{label}");
    assert_eq!(declined.refusal, Some(refusal), "{label}");
    assert!(
        !declined.command.iter().any(|arg| arg == "--resume"),
        "{label}: declined launch must never emit --resume: {:?}",
        declined.command
    );
}

fn with_sealed_boundary(mut input: Value, boundary: SealedBoundary, with_spec: bool) -> Value {
    let mut serving = crate::native_controls::SealedServing::decode(Some(
        &input[crate::native_controls::SERVING_INPUTS],
    ))
    .unwrap();
    if with_spec {
        serving.spec = Some(crate::hands::HandsSpec::default());
    }
    serving.dialect.stands = Some(boundary);
    input[crate::native_controls::SERVING_INPUTS] = serving.value();
    input
}

fn standing_input(standing: ClaudeRejoinStanding) -> Value {
    resume_input_standing(
        standing.resume_shape(),
        VERSION,
        standing.boundary_word(),
        standing.hands_word(),
        "/work/repo",
    )
}

fn plan(
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    input: &Value,
) -> crate::adapters::LaunchPlan {
    plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        bin,
        extra,
        session,
        input,
    )
    .expect("plan succeeds")
}

#[test]
fn every_listed_claude_standing_rejoins_its_paired_shape_and_probes_version_cold() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let prefix = strings(&[
        "--permission-mode",
        "acceptEdits",
        "--model",
        "claude-opus-5-5",
    ]);
    let pins = strings(&["--model", "claude-opus-5-5"]);

    for standing in CLAUDE_REJOIN_STANDINGS {
        let (boundary, hands, shape) = (
            standing.boundary_word(),
            standing.hands_word(),
            standing.resume_shape(),
        );
        let raw = standing_input(standing);
        let boxed = match standing {
            ClaudeRejoinStanding::BoxedNamespace => Some(SealedBoundary::Namespace),
            ClaudeRejoinStanding::BoxedSeatbelt => Some(SealedBoundary::Seatbelt),
            ClaudeRejoinStanding::BoxedContainer => Some(SealedBoundary::Container),
            ClaudeRejoinStanding::Unboxed => None,
        };
        let (extra, input) = match boxed {
            Some(sealed_boundary) => seal_claude_boxed_launch(
                raw,
                "/work/repo",
                sealed_boundary,
                &prefix,
                pins.clone(),
                &[(shape, SealedAssessment::Measured)],
            ),
            None => (
                prefix.clone(),
                seal_claude_unboxed_launch(
                    raw,
                    &prefix,
                    pins.clone(),
                    &[(shape, SealedAssessment::Measured)],
                ),
            ),
        };

        let cold = plan(&bin, &extra, None, &input);
        assert_eq!(cold.rejoining, None, "{boundary}/{hands}");
        assert_eq!(cold.refusal, None, "{boundary}/{hands}");
        assert_eq!(
            cold.harness_version.as_deref(),
            Some(VERSION),
            "{boundary}/{hands}: cold launch must probe and record originating version"
        );

        let warm = plan(&bin, &extra, Some(SESSION), &input);
        assert_eq!(
            warm.rejoining.as_deref(),
            Some(SESSION),
            "{boundary}/{hands}"
        );
        assert_eq!(warm.refusal, None, "{boundary}/{hands}");
        assert_eq!(warm.harness_version.as_deref(), Some(VERSION));
        assert_eq!(
            warm.command.windows(2).find(|w| w[0] == "--resume"),
            Some(&["--resume".to_string(), SESSION.to_string()][..]),
            "{boundary}/{hands}"
        );
        if boxed.is_some() {
            let mcp_json = warm
                .command
                .windows(2)
                .find(|w| w[0] == "--mcp-config")
                .map(|w| &w[1])
                .expect("boxed launch carries --mcp-config");
            let doc: Value = serde_json::from_str(mcp_json).expect("valid MCP JSON");
            let args = doc["mcpServers"]["brokkr"]["args"]
                .as_array()
                .expect("brokkr server args");
            let has_container_flag = args
                .windows(2)
                .any(|w| w == [json!("--boundary"), json!("container")]);
            assert_eq!(
                has_container_flag,
                standing == ClaudeRejoinStanding::BoxedContainer,
                "{boundary}/{hands}: --boundary container must match BoxedContainer"
            );
        }
    }
}

#[test]
fn cross_standing_and_standing_to_hands_mismatches_decline_cold() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let prefix = strings(&["--permission-mode", "acceptEdits"]);
    let both_measured = [
        (CLAUDE_SHAPE, SealedAssessment::Measured),
        (CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured),
    ];

    // 1. Boxed standing with only `work-site` supported (even hand-edited to
    //    cover `namespace/boxed`) declines `unsupported-resume`.
    let raw = resume_input_standing(
        CLAUDE_WORK_SITE_SHAPE,
        VERSION,
        "namespace",
        "boxed",
        "/work/repo",
    );
    let (boxed_extra, boxed_only_work_site) = seal_claude_boxed_launch(
        raw,
        "/work/repo",
        SealedBoundary::Namespace,
        &prefix,
        Vec::new(),
        &both_measured,
    );
    let declined = plan(&bin, &boxed_extra, Some(SESSION), &boxed_only_work_site);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("unsupported-resume"));
    assert_eq!(declined.harness_version, None);

    // 2. Unboxed standing with only `boxed-workspace` supported declines
    //    `unsupported-resume`.
    let raw = resume_input_standing(
        CLAUDE_SHAPE,
        VERSION,
        "not applicable",
        "none",
        "/work/repo",
    );
    let unboxed_only_boxed = seal_claude_unboxed_launch(raw, &prefix, Vec::new(), &both_measured);
    let declined = plan(&bin, &prefix, Some(SESSION), &unboxed_only_boxed);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("unsupported-resume"));

    // 3. Boxed standing where `work-site` covers `namespace/boxed` while
    //    `boxed-workspace` has `classes: ["gate"]` declines `restrictions-unavailable`.
    let mut gate_only_boxed = boxed_only_work_site;
    let mut gate_shape = supported_entry("namespace", "boxed");
    gate_shape["classes"] = json!(["gate"]);
    gate_only_boxed["resume_context"]["assessment"][CLAUDE_SHAPE] = gate_shape;
    let declined = plan(&bin, &boxed_extra, Some(SESSION), &gate_only_boxed);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("restrictions-unavailable"));

    // 4. Unboxed launch (unsealed OR empty sealed set) claiming `boxed-workspace`
    //    declines `restrictions-unavailable`.
    let raw_boxed =
        resume_input_standing(CLAUDE_SHAPE, VERSION, "namespace", "boxed", "/work/repo");
    let declined_unsealed = plan(&bin, &prefix, Some(SESSION), &raw_boxed);
    assert_eq!(declined_unsealed.rejoining, None);
    assert_eq!(declined_unsealed.refusal, Some("restrictions-unavailable"));
    assert_eq!(declined_unsealed.harness_version, None);

    let sealed_empty = seal_claude_unboxed_launch(raw_boxed, &prefix, Vec::new(), &both_measured);
    let declined_empty = plan(&bin, &prefix, Some(SESSION), &sealed_empty);
    assert_eq!(declined_empty.rejoining, None);
    assert_eq!(declined_empty.refusal, Some("restrictions-unavailable"));

    // 5. Boxed `namespace` launch claiming `work-site` (`not applicable/none`)
    //    or another boxed boundary (`container/boxed`, `seatbelt/boxed`)
    //    declines `restrictions-unavailable`.
    for standing in CLAUDE_REJOIN_STANDINGS
        .into_iter()
        .filter(|&standing| standing != ClaudeRejoinStanding::BoxedNamespace)
    {
        let (extra, input) = seal_claude_boxed_launch(
            standing_input(standing),
            "/work/repo",
            SealedBoundary::Namespace,
            &prefix,
            Vec::new(),
            &both_measured,
        );
        assert_declined(
            &bin,
            &extra,
            &input,
            "restrictions-unavailable",
            &format!("{}/{}", standing.boundary_word(), standing.hands_word()),
        );
    }
}

#[test]
fn unlisted_missing_and_empty_assessment_standings_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let extra = strings(&["--permission-mode", "acceptEdits"]);

    for assessment in [None, Some(json!({}))] {
        let mut input = json!({"workdir": "/work/repo", "boundary": "harness", "hands": "none"});
        if let Some(map) = assessment {
            input["resume_context"] = json!({"assessment": map});
        }
        let declined = plan(&bin, &extra, Some(SESSION), &input);
        assert_eq!(declined.rejoining, None);
        assert_eq!(declined.refusal, Some("unsupported-resume"));
    }

    let both_measured = [
        (CLAUDE_SHAPE, SealedAssessment::Measured),
        (CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured),
    ];

    for (boundary, hands) in [
        ("container", "none"),
        ("harness", "none"),
        ("open", "none"),
        ("namespace", "none"),
        ("seatbelt", "none"),
        ("not applicable", "boxed"),
        ("harness", "boxed"),
        ("open", "boxed"),
    ] {
        let boxed_boundary = SealedBoundary::named(boundary).filter(|b| b.boxes());
        let shape = if boxed_boundary.is_some() {
            CLAUDE_SHAPE
        } else {
            CLAUDE_WORK_SITE_SHAPE
        };
        let raw = resume_input_standing(shape, VERSION, boundary, hands, "/work/repo");
        let (launch_extra, sealed) = match boxed_boundary {
            Some(b) => {
                seal_claude_boxed_launch(raw, "/work/repo", b, &extra, vec![], &both_measured)
            }
            None => (
                extra.clone(),
                seal_claude_unboxed_launch(raw, &extra, vec![], &both_measured),
            ),
        };
        assert_declined(
            &bin,
            &launch_extra,
            &sealed,
            "restrictions-unavailable",
            &format!("{boundary}/{hands}"),
        );
    }

    for key in ["boundary", "hands"] {
        let mut raw = resume_input_standing(
            CLAUDE_WORK_SITE_SHAPE,
            VERSION,
            "not applicable",
            "none",
            "/work/repo",
        );
        raw.as_object_mut().unwrap().remove(key);
        let sealed = seal_claude_unboxed_launch(raw, &extra, vec![], &both_measured);
        assert_declined(&bin, &extra, &sealed, "restrictions-unavailable", key);
    }
}

#[test]
fn mcp_version_persistence_and_selector_guards_hold_for_both_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let prefix = strings(&["--permission-mode", "acceptEdits"]);

    // Missing MCP resume row for the paired shape (while the OTHER shape IS
    // measured) declines `restrictions-unavailable`.
    let raw = resume_input_standing(CLAUDE_SHAPE, VERSION, "namespace", "boxed", "/work/repo");
    let (boxed_extra, boxed_missing_mcp) = seal_claude_boxed_launch(
        raw,
        "/work/repo",
        SealedBoundary::Namespace,
        &prefix,
        Vec::new(),
        &[(CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured)],
    );
    let declined = plan(&bin, &boxed_extra, Some(SESSION), &boxed_missing_mcp);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("restrictions-unavailable"));

    // Version mismatch declines `unverified-harness`.
    let wrong_version = seal_claude_unboxed_launch(
        resume_input_standing(
            CLAUDE_WORK_SITE_SHAPE,
            "2.1.279",
            "not applicable",
            "none",
            "/work/repo",
        ),
        &prefix,
        Vec::new(),
        &[(CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured)],
    );
    let declined = plan(&bin, &prefix, Some(SESSION), &wrong_version);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("unverified-harness"));

    // `--no-session-persistence` declines `nonpersistent-session`.
    let nonpersistent = strings(&[
        "--no-session-persistence",
        "--permission-mode",
        "acceptEdits",
    ]);
    let ok_unboxed = resume_input_standing(
        CLAUDE_WORK_SITE_SHAPE,
        VERSION,
        "not applicable",
        "none",
        "/work/repo",
    );
    let sealed_nonpersistent = seal_claude_unboxed_launch(
        ok_unboxed.clone(),
        &nonpersistent,
        Vec::new(),
        &[(CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured)],
    );
    let declined = plan(&bin, &nonpersistent, Some(SESSION), &sealed_nonpersistent);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("nonpersistent-session"));
    assert!(!declined.persistent);

    // Unmeasured gate declines `unsupported-resume`.
    let mut unmeasured = ok_unboxed.clone();
    unmeasured["resume_context"]["assessment"][CLAUDE_WORK_SITE_SHAPE]["status"] =
        json!("unmeasured");
    let declined = plan(&bin, &prefix, Some(SESSION), &unmeasured);
    assert_eq!(declined.rejoining, None);
    assert_eq!(declined.refusal, Some("unsupported-resume"));

    // Authored selector conflicts refuse before planning on both cold & resume.
    for selector in ["--fork-session", "--bg", "-c"] {
        let bad = strings(&["--permission-mode", "acceptEdits", selector]);
        let err = plan_via_driver(
            ClaudeDriver::plain(),
            AdapterKind::Claude,
            &bin,
            &bad,
            Some(SESSION),
            &ok_unboxed,
        )
        .err()
        .expect("selector refused");
        assert!(
            matches!(err, DriverError::ClaudeSessionSelector { selector: s } if s == selector),
            "expected selector {selector}, got {err:?}"
        );
    }
}

/// Security regression (#226; decision 0075 R6): an unsealed `work-site` input
/// (missing `serving_inputs`), or a sealed `work-site` input whose MCP
/// isolation fell back unbuilt under `SealedFence::Standing` (no
/// `--strict-mcp-config`), MUST fail closed with `restrictions-unavailable`
/// and NEVER emit `--resume` with ambient MCP configuration.
#[test]
fn unsealed_and_unisolated_work_site_inputs_decline_cold_without_resume() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let prefix = strings(&["--permission-mode", "acceptEdits"]);

    // 1. Hand-invoked unsealed `work-site` input (matching version, supported
    //    `work-site` assessment, NO `serving_inputs`): declines cold, NO `--resume`.
    let unsealed = resume_input_standing(
        CLAUDE_WORK_SITE_SHAPE,
        VERSION,
        "not applicable",
        "none",
        "/work/repo",
    );
    assert_eq!(
        super::super::claude_launch_standing(&crate::adapters::mcp::Edge::new(&unsealed)),
        None
    );
    assert_declined(
        &bin,
        &prefix,
        &unsealed,
        "restrictions-unavailable",
        "unsealed work-site",
    );

    // 2. Sealed `work-site` input whose `isolation` fell back unbuilt under
    //    `SealedFence::Standing` (e.g. cold/replacement unmeasured -> no
    //    `--strict-mcp-config`): declines cold, NO `--resume`.
    let mut standing_fallback = seal_claude_unboxed_launch(
        unsealed,
        &prefix,
        Vec::new(),
        &[(CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured)],
    );
    standing_fallback[crate::native_controls::SERVING_INPUTS]["isolation"]["cold"] =
        json!("unmeasured");
    standing_fallback[crate::native_controls::SERVING_INPUTS]["isolation"]["replacement"] =
        json!("unmeasured");
    standing_fallback[crate::native_controls::SERVING_INPUTS]["isolation"]["fence"] =
        json!("standing");
    assert_declined(
        &bin,
        &prefix,
        &standing_fallback,
        "restrictions-unavailable",
        "unisolated standing-fence fallback",
    );
}

/// Security regression (#226; decision 0075 R6): under a non-boxing boundary
/// (`harness`, `boxes() == false`), a sealed launch classifies as `Unboxed`
/// and is planned through `ClaudeDriver`: it rejoins `work-site` only with
/// strict empty MCP isolation, declines cold (`restrictions-unavailable`, no
/// `--resume`) when claiming a boxed standing, and is refused with
/// `DriverError::ServingCheck` if tampered with an unrequired hands `spec`.
#[test]
fn non_boxing_harness_boundary_classifies_unboxed_and_never_rejoins_boxed() {
    use super::super::claude_launch_standing;
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let prefix = strings(&["--permission-mode", "acceptEdits"]);
    let standing_of = |v: &Value| claude_launch_standing(&crate::adapters::mcp::Edge::new(v));
    let work_site_raw = resume_input_standing(
        CLAUDE_WORK_SITE_SHAPE,
        VERSION,
        "not applicable",
        "none",
        "/work/repo",
    );
    let seal = |raw, shape, with_spec| {
        let sealed = seal_claude_unboxed_launch(
            raw,
            &prefix,
            Vec::new(),
            &[(shape, SealedAssessment::Measured)],
        );
        with_sealed_boundary(sealed, SealedBoundary::Harness, with_spec)
    };

    let harness_work_site = seal(work_site_raw.clone(), CLAUDE_WORK_SITE_SHAPE, false);
    assert_eq!(
        standing_of(&harness_work_site),
        Some(ClaudeRejoinStanding::Unboxed)
    );
    let warm = plan(&bin, &prefix, Some(SESSION), &harness_work_site);
    assert_eq!(warm.rejoining.as_deref(), Some(SESSION));
    assert_eq!(warm.refusal, None);
    assert!(
        warm.command.iter().any(|a| a == "--strict-mcp-config")
            && warm
                .command
                .windows(2)
                .any(|w| w == ["--mcp-config", r#"{"mcpServers":{}}"#])
            && warm.command.windows(2).any(|w| w == ["--resume", SESSION]),
        "harness work-site must rejoin only with strict empty MCP: {:?}",
        warm.command
    );

    let boxed_raw =
        resume_input_standing(CLAUDE_SHAPE, VERSION, "namespace", "boxed", "/work/repo");
    let harness_claiming_boxed = seal(boxed_raw, CLAUDE_SHAPE, false);
    assert_eq!(
        standing_of(&harness_claiming_boxed),
        Some(ClaudeRejoinStanding::Unboxed)
    );
    assert_declined(
        &bin,
        &prefix,
        &harness_claiming_boxed,
        "restrictions-unavailable",
        "non-boxing harness claiming boxed standing",
    );

    let tampered_spec = seal(work_site_raw, CLAUDE_WORK_SITE_SHAPE, true);
    assert_eq!(
        standing_of(&tampered_spec),
        Some(ClaudeRejoinStanding::Unboxed)
    );
    let err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        &bin,
        &prefix,
        Some(SESSION),
        &tampered_spec,
    )
    .err()
    .expect("unrequired hands spec must be refused by serving check");
    assert!(
        matches!(err, DriverError::ServingCheck(_)),
        "expected ServingCheck for unrequired hands spec, got {err:?}"
    );
}

#[test]
fn boxed_container_launch_with_namespace_hands_refuses_at_serving_check() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), "claude", "2.1.280 (Claude Code)");
    let prefix = strings(&["--permission-mode", "acceptEdits"]);
    let (ns_extra, input) = seal_claude_boxed_launch(
        standing_input(ClaudeRejoinStanding::BoxedContainer),
        "/work/repo",
        SealedBoundary::Namespace,
        &prefix,
        Vec::new(),
        &[(CLAUDE_SHAPE, SealedAssessment::Measured)],
    );
    let input = with_sealed_boundary(input, SealedBoundary::Container, false);
    let err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        &bin,
        &ns_extra,
        Some(SESSION),
        &input,
    )
    .err()
    .expect("namespace-expanded hands under container boundary must fail closed");
    let DriverError::ServingCheck(msg) = err else {
        panic!("expected ServingCheck for namespace hands under container boundary, got {err:?}");
    };
    assert_eq!(
        msg,
        "refusing to invoke the agent CLI: provider 'claude' final MCP configuration is not \
         the engine's sealed server set"
    );
}
