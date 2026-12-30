//! Byte-identical launch argv proofs for shipped `claude` and `lanetally`
//! recipes routed through [`ClaudeDriver`] (decision 0133), including
//! engine-planned capability composition, sealed `check_final` serving, and
//! qualified session resume.

use std::path::Path;

use serde_json::{json, Value};

use super::{
    claude_command, claude_held_fold, lanetally_command, open_claude_stream, ClaudeDriver,
    CLAUDE_SHAPE, CLAUDE_WORK_SITE_SHAPE, LANETALLY_SHAPE,
};

mod compatible_tests;
mod resume_tests;
use crate::adapter_data::AdapterKind;
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::step::Emitted;
use crate::adapters::{Invocation, LaunchHold, LaunchPlan};
use crate::drivers::tests::helpers::{executable, launch_ctx, resume_input, strings};
use crate::drivers::{run_held_on, DriverError, HarnessDriver, LaunchContext, SeatArgv};
use std::collections::BTreeMap;

use crate::hands::{HandsBoundary, HandsSpec, ServeOptions};
use crate::native_controls::{
    AllowIntent, Application, Expected, HandsIntent, Identity, LaunchRecord, LocalExpectation,
    NativeExpectation, Origin, SandboxIntent, SealedAssessment, SealedBoundary, SealedDialect,
    SealedFence, SealedIsolation, SealedServers, SealedServing, Segment, TemplateExpectation,
    Transport, ARTIFACT_ROOT, SERVING_INPUTS,
};

fn plan_via_driver(
    driver: ClaudeDriver,
    kind: AdapterKind,
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    input: &Value,
) -> Result<crate::adapters::LaunchPlan, DriverError> {
    let seat = SeatArgv::parse_for(kind, extra);
    let ctx = LaunchContext {
        prompt: "",
        session,
        ..launch_ctx(bin, &seat, "/work/repo", input)
    };
    driver.plan_launch(&ctx, false)
}

fn fake_versioned_cli(dir: &Path, name: &str, version_line: &str) -> String {
    executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then printf '%s\\n' '{version_line}'; exit 0; fi\nexit 1\n"
        ),
    )
}

pub(crate) const CLAUDE_HANDS_FRAGMENT: [&str; 7] = [
    "--tools",
    "",
    "--strict-mcp-config",
    "--mcp-config",
    "{hands_mcp_json}",
    "--allowedTools",
    "mcp__brokkr__workspace",
];

/// Seal a boxed Claude launch for `workdir` under `boundary` with `resume`
/// MCP isolation assessments, returning `(extra, input)` ready for `ClaudeDriver`.
pub(crate) fn seal_claude_boxed_launch(
    mut input: Value,
    workdir: &str,
    boundary: SealedBoundary,
    prefix: &[String],
    pins: Vec<String>,
    resume: &[(&str, SealedAssessment)],
) -> (Vec<String>, Value) {
    let spec = HandsSpec::default();
    let reach = crate::hands::seal(
        &Default::default(),
        Path::new("/h"),
        Path::new(workdir),
        &Default::default(),
        None,
    );
    let exe = std::env::current_exe().unwrap();
    let fragment = strings(&CLAUDE_HANDS_FRAGMENT);
    let transport = Transport {
        brokkr: &exe,
        workdir: Path::new(workdir),
        artifacts: Path::new("/a"),
        sealed: &reach,
        spec: &spec,
    };
    let hands_boundary = match boundary {
        SealedBoundary::Container => HandsBoundary::Container,
        _ => HandsBoundary::Namespace,
    };
    let options = ServeOptions::for_container(hands_boundary, None);
    let expanded_hands = transport
        .expand_beside_with(&fragment, &[], options)
        .expect("hands fragment expands");
    let extra = [prefix.to_vec(), expanded_hands.clone()].concat();
    let mut sealed = seal_claude_engine_input(input.clone(), "claude", prefix, pins.clone());
    sealed["native_controls"]["hands"] = json!(expanded_hands.len());
    sealed["launch_arguments"] = json!({"authored": prefix, "managed": expanded_hands});
    let mut segments = vec![Segment::new(Origin::Template, &prefix[..2])];
    if prefix.len() > 2 {
        segments.push(Segment::new(Origin::Template, &prefix[2..]));
    }
    segments.push(Segment::new(Origin::Hands, &expanded_hands));
    let record = LaunchRecord {
        segments,
        expected: claude_expected("claude", HandsIntent::Required, prefix[..2].to_vec()),
    };
    sealed["launch_record"] = record.value();
    sealed[crate::hands::SEALED_REACH] = serde_json::to_value(reach).unwrap();
    sealed[SERVING_INPUTS] = SealedServing {
        dialect: SealedDialect {
            hands: fragment,
            stands: Some(boundary),
            ..Default::default()
        },
        pins,
        spec: Some(spec),
        isolation: lifted_isolation(SealedServers::Hands, resume),
    }
    .value();
    input = sealed;
    (extra, input)
}

fn claude_expected(provider: &str, hands: HandsIntent, template: Vec<String>) -> Expected {
    Expected {
        identity: Identity {
            provider: provider.into(),
            harness: provider.into(),
            model: None,
        },
        native: NativeExpectation::Known {
            held: Vec::new(),
            denied: strings(&["web-search", "web-fetch"]),
        },
        local: LocalExpectation {
            allow: AllowIntent::Unspecified,
            sandbox: SandboxIntent::Unspecified,
            application: Application::Unrestricted,
        },
        hands,
        template: TemplateExpectation::Declared(template),
    }
}

fn lifted_isolation(
    servers: SealedServers,
    resume: &[(&str, SealedAssessment)],
) -> SealedIsolation {
    let resume: BTreeMap<String, SealedAssessment> = resume
        .iter()
        .map(|(shape, status)| ((*shape).to_string(), status.clone()))
        .collect();
    SealedIsolation {
        servers,
        cold: SealedAssessment::Measured,
        replacement: SealedAssessment::Measured,
        resume,
        fence: SealedFence::Lifted,
        measured_versions: Vec::new(),
    }
}

/// Seal an unboxed Claude launch under the lifted MCP fence with `resume`
/// isolation assessments.
pub(crate) fn seal_claude_unboxed_launch(
    input: Value,
    extra: &[String],
    pins: Vec<String>,
    resume: &[(&str, SealedAssessment)],
) -> Value {
    let mut sealed = seal_claude_engine_input(input, "claude", extra, pins.clone());
    sealed[SERVING_INPUTS] = SealedServing {
        dialect: SealedDialect::default(),
        pins,
        spec: None,
        isolation: lifted_isolation(SealedServers::Empty, resume),
    }
    .value();
    sealed
}

/// Sealed `work-site` input with measured MCP isolation under the lifted fence.
pub(crate) fn seal_claude_work_site(
    version: &str,
    workdir: &str,
    extra: &[String],
    pins: &[&str],
) -> Value {
    let raw = crate::drivers::tests::helpers::resume_input_standing(
        CLAUDE_WORK_SITE_SHAPE,
        version,
        "not applicable",
        "none",
        workdir,
    );
    seal_claude_unboxed_launch(
        raw,
        extra,
        strings(pins),
        &[(CLAUDE_WORK_SITE_SHAPE, SealedAssessment::Measured)],
    )
}

/// Proves a Claude `work-site` measurement enables on `claude` (when sealed)
/// and declines `unsupported-resume` on the LaneTally wrapper shape.
pub(crate) fn assert_claude_measurement_does_not_enable_wrapper(
    wrapper: &str,
    version: &str,
    restrictions: &[String],
    session: &str,
) {
    let unboxed_args = &restrictions[..6];
    let claude_only = seal_claude_work_site(
        version,
        "/w",
        unboxed_args,
        &["--model", "claude-opus-5", "--effort", "high"],
    );
    let on_claude = claude_launch(
        wrapper,
        unboxed_args,
        Some(session),
        &claude_only,
        CLAUDE_SHAPE,
        None,
    )
    .unwrap();
    assert!(on_claude.refusal.is_none());
    let claude_raw = crate::drivers::tests::helpers::resume_input_standing(
        CLAUDE_WORK_SITE_SHAPE,
        version,
        "not applicable",
        "none",
        "/w",
    );
    let borrowed = claude_launch(
        wrapper,
        restrictions,
        Some(session),
        &claude_raw,
        LANETALLY_SHAPE,
        None,
    )
    .unwrap();
    assert_eq!(borrowed.refusal, Some("unsupported-resume"));
    assert!(borrowed.rejoining.is_none());
}

/// Compiled Claude managed read-limit plan fixture shared with `adapters::tests`.
pub(crate) fn compiled_claude_read_limit_plan(off: &[&str]) -> Value {
    let mut plan = crate::adapters::tests::claude_plan(&[], &[], &["WebFetch"]);
    let empty = [
        "config_flags",
        "config_keys",
        "feature_flags",
        "features",
        "flags",
    ];
    let list_flags = ["--tools", "--allowedTools", "--allowed-tools"];
    let val_flags = ["--model", "--effort", "--permission-mode", "--mcp-config"];
    let guards: Vec<Value> = [("web-fetch", "WebFetch"), ("web-search", "WebSearch")]
        .into_iter()
        .map(|(cap, tool)| {
            let mut e: serde_json::Map<_, _> =
                empty.into_iter().map(|k| (k.into(), json!([]))).collect();
            for (k, v) in [
                ("capability", json!(cap)),
                ("list_flags", json!(list_flags)),
                ("tools", json!([tool])),
                ("value_flags", json!(val_flags)),
            ] {
                e.insert(k.into(), v);
            }
            Value::Object(e)
        })
        .collect();
    for (k, v) in [
        ("argv", json!(off)),
        ("guards", Value::Array(guards)),
        ("hands", json!(0)),
        ("local", json!([])),
        ("off", json!(["web-fetch", "web-search"])),
        ("on", json!([])),
    ] {
        plan[k] = v;
    }
    plan
}

/// Lifted empty-set MCP isolation JSON with `work-site` resume measured.
pub(crate) fn lifted_work_site_isolation() -> Value {
    json!({
        "servers": "empty",
        "cold": "measured",
        "replacement": "measured",
        "resume": { CLAUDE_WORK_SITE_SHAPE: "measured" },
        "fence": "lifted"
    })
}

fn seal_claude_engine_input(
    mut input: Value,
    provider: &str,
    extra: &[String],
    pins: Vec<String>,
) -> Value {
    let list_flags = ["--tools", "--allowedTools", "--allowed-tools"];
    let flag_spec = |flag: &str| json!({"flag": flag, "separator": ","});
    let guard = |capability: &str, tool: &str| json!({"capability": capability, "tools": [tool], "list_flags": list_flags});
    input["native_controls"] = json!({
        "inventory": "known",
        "provider": provider,
        "harness": provider,
        "on": [],
        "off": ["web-search", "web-fetch"],
        "admits": {},
        "argv": [],
        "local": [],
        "selection": {
            "include": [],
            "allow": [],
            "deny": ["WebSearch", "WebFetch"],
            "flags": {
                "include": flag_spec("--tools"),
                "allow": flag_spec("--allowedTools"),
                "deny": flag_spec("--disallowedTools"),
            }
        },
        "guards": [
            guard("web-search", "WebSearch"),
            guard("web-fetch", "WebFetch"),
        ]
    });
    let template_start = extra
        .iter()
        .position(|arg| arg == "--permission-mode")
        .unwrap_or(0);
    let authored = &extra[..template_start];
    let managed = &extra[template_start..];
    input["launch_arguments"] = json!({
        "authored": authored,
        "managed": managed
    });
    let mut segments = Vec::new();
    if !authored.is_empty() {
        segments.push(Segment::new(Origin::Authored, authored));
    }
    segments.push(Segment::new(Origin::Template, &managed[..2]));
    if managed.len() > 2 {
        segments.push(Segment::new(Origin::Template, &managed[2..]));
    }
    let record = LaunchRecord {
        segments,
        expected: claude_expected(provider, HandsIntent::None, managed[..2].to_vec()),
    };
    input["launch_record"] = record.value();
    input[crate::native_controls::ROLE_TEXT] = json!("");
    input[ARTIFACT_ROOT] = json!("/a");
    let reach = crate::hands::seal(
        &Default::default(),
        Path::new("/h"),
        Path::new("/work/repo"),
        &Default::default(),
        None,
    );
    input[crate::hands::SEALED_REACH] = serde_json::to_value(reach).unwrap();
    input[SERVING_INPUTS] = SealedServing {
        dialect: SealedDialect::default(),
        pins,
        spec: None,
        isolation: SealedIsolation::default(),
    }
    .value();
    input
}

type CommandFn = fn(&str, &[String], Option<&str>, &Value) -> Result<Vec<String>, String>;

struct ShippedClaudeCase<'a> {
    driver: ClaudeDriver,
    kind: AdapterKind,
    bin_name: &'a str,
    shape: &'a str,
    provider: &'a str,
    model: &'a str,
    effort: &'a str,
    session: &'a str,
    command_fn: CommandFn,
}

fn assert_shipped_claude_recipe_argv(case: ShippedClaudeCase<'_>) {
    const VERSION: &str = "2.1.266";
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_versioned_cli(dir.path(), case.bin_name, "2.1.266 (Claude Code)");
    let extra = strings(&[
        "--permission-mode",
        "acceptEdits",
        "--model",
        case.model,
        "--effort",
        case.effort,
    ]);
    let pins = strings(&["--model", case.model, "--effort", case.effort]);
    let raw = resume_input(case.shape, VERSION, "/work/repo");
    let input = match case.kind {
        AdapterKind::Claude => seal_claude_unboxed_launch(
            raw,
            &extra,
            pins,
            &[(case.shape, SealedAssessment::Measured)],
        ),
        _ => seal_claude_engine_input(raw, case.provider, &extra, pins),
    };

    let mut expected_cold = strings(&[&bin, "-p", "--output-format", "stream-json", "--verbose"]);
    expected_cold.extend(extra.iter().cloned());
    expected_cold.extend(strings(&["--disallowedTools", "WebSearch,WebFetch"]));
    if case.kind == AdapterKind::Claude {
        expected_cold.extend(strings(&[
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
        ]));
    }

    let cold = plan_via_driver(case.driver, case.kind, &bin, &extra, None, &input).unwrap();
    assert_eq!(cold.command, expected_cold);
    assert_eq!(cold.rejoining, None);
    assert_eq!(cold.refusal, None);
    assert_eq!(cold.kind, "claude-session");
    assert_eq!(
        (case.command_fn)(&bin, &extra, None, &input).unwrap(),
        expected_cold
    );

    let mut expected_resumed = expected_cold;
    expected_resumed.extend(strings(&["--resume", case.session]));
    let warm = plan_via_driver(
        case.driver,
        case.kind,
        &bin,
        &extra,
        Some(case.session),
        &input,
    )
    .unwrap();
    assert_eq!(warm.command, expected_resumed);
    assert_eq!(warm.rejoining.as_deref(), Some(case.session));
    assert_eq!(warm.refusal, None);
    assert_eq!(warm.kind, "claude-session");
}

#[test]
fn claude_shipped_recipe_launch_argv_is_byte_identical_cold_and_resumed() {
    assert_shipped_claude_recipe_argv(ShippedClaudeCase {
        driver: ClaudeDriver::plain(),
        kind: AdapterKind::Claude,
        bin_name: "claude",
        shape: CLAUDE_WORK_SITE_SHAPE,
        provider: "claude",
        model: "claude-opus-5-5",
        effort: "high",
        session: "019c4b7e-0000-7000-8000-000000000001",
        command_fn: claude_command,
    });
    assert_eq!(CLAUDE_WORK_SITE_SHAPE, "work-site");
}

#[test]
fn lanetally_shipped_recipe_launch_argv_is_byte_identical_cold_and_resumed() {
    assert_shipped_claude_recipe_argv(ShippedClaudeCase {
        driver: ClaudeDriver::lanetally(),
        kind: AdapterKind::Lanetally,
        bin_name: "claude-lanetally",
        shape: LANETALLY_SHAPE,
        provider: "lanetally",
        model: "claude-fable-5-2",
        effort: "max",
        session: "sess_0192abc",
        command_fn: lanetally_command,
    });
    assert_eq!(CLAUDE_SHAPE, "boxed-workspace");
    assert_eq!(LANETALLY_SHAPE, "wrapper-work-site");
}

#[test]
fn claude_driver_refuses_authored_session_selector_duplicate_and_valueless_restriction() {
    let input = json!({"workdir": "/work/repo"});
    let selector_err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        "claude",
        &strings(&["--continue"]),
        None,
        &input,
    )
    .err()
    .unwrap();
    assert!(matches!(
        selector_err,
        DriverError::ClaudeSessionSelector {
            selector: "--continue"
        }
    ));
    assert_eq!(
        selector_err.to_string(),
        "refusing to invoke the agent CLI: the seat's arguments carry '--continue', which \
         selects, copies or relocates a conversation. The engine decides which session an \
         attempt rejoins (proposed decision 0056 ruling 4); an argument that decides it \
         instead is refused before any provider work rather than dropped in silence"
    );

    let dup_err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        "claude",
        &strings(&["--model", "claude-opus-5-5", "--model", "claude-haiku-4-5"]),
        None,
        &input,
    )
    .err()
    .unwrap();
    assert!(matches!(
        dup_err,
        DriverError::ClaudeDuplicateRestriction { control: "--model" }
    ));
    assert_eq!(
        dup_err.to_string(),
        "refusing to invoke the agent CLI: the seat's arguments carry '--model' more than \
         once, and the CLI resolves a duplicate last-wins against the current restriction \
         plan the engine composed (proposed decision 0056 ruling 6)"
    );

    let valueless_err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        "claude",
        &strings(&["--model", "--effort", "high"]),
        None,
        &input,
    )
    .err()
    .unwrap();
    assert!(matches!(
        valueless_err,
        DriverError::ClaudeValuelessRestriction { control: "--model" }
    ));
    assert_eq!(
        valueless_err.to_string(),
        "refusing to invoke the agent CLI: the seat's arguments carry '--model' with no \
         value, which the measured grammar requires"
    );
}

#[test]
fn claude_driver_returns_typed_composition_serving_and_mcp_errors() {
    // Malformed `native_controls` fails in `LaunchComposition`.
    let comp_err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        "claude",
        &[],
        None,
        &json!({"workdir": "/work/repo", "native_controls": "invalid"}),
    )
    .err()
    .unwrap();
    assert!(matches!(comp_err, DriverError::LaunchComposition(_)));
    assert!(!comp_err.to_string().is_empty());

    // Unsealed `native_controls` (without `launch_record`) fails in `ServingCheck`.
    let extra = strings(&[
        "--permission-mode",
        "acceptEdits",
        "--model",
        "claude-opus-5-5",
    ]);
    let mut unsealed = seal_claude_engine_input(
        json!({"workdir": "/work/repo"}),
        "claude",
        &extra,
        strings(&["--model", "claude-opus-5-5"]),
    );
    unsealed.as_object_mut().unwrap().remove("launch_record");
    unsealed.as_object_mut().unwrap().remove(SERVING_INPUTS);
    let serving_err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        "claude",
        &extra,
        None,
        &unsealed,
    )
    .err()
    .unwrap();
    assert!(matches!(serving_err, DriverError::ServingCheck(_)));
    assert!(!serving_err.to_string().is_empty());

    // Malformed `serving_inputs` fails in MCP isolation with typed `DriverError::Mcp`.
    let mcp_err = plan_via_driver(
        ClaudeDriver::plain(),
        AdapterKind::Claude,
        "claude",
        &[],
        None,
        &json!({"workdir": "/work/repo", SERVING_INPUTS: "malformed"}),
    )
    .err()
    .unwrap();
    assert!(matches!(mcp_err, DriverError::Mcp(_)));
    assert!(mcp_err.to_string().contains("refusing to invoke"));
}

/// Run Claude's stream fold against an existing [`LaunchHold`] (used by
/// decision 0114 suites alongside [`ClaudeDriver::execute`]).
pub(crate) fn run_claude_on_hold(
    prompt: &str,
    workdir: &str,
    secrets: crate::drivers::secret_mask::AttemptSecrets,
    hold: &mut LaunchHold,
    probe: &mut ProbeAnswer,
    emit: &mut impl FnMut(&Emitted),
) -> Result<Invocation, String> {
    let driver = ClaudeDriver::plain();
    let seat = SeatArgv::default();
    let input = Value::Null;
    let session = hold.plan.rejoining.clone();
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: "",
        seat: &seat,
        prompt,
        workdir,
        input: &input,
        session: session.as_deref(),
        secrets,
        idempotency_key: None,
    };
    let state = open_claude_stream(driver.transcript_kind(), session.as_deref())
        .map_err(|error| error.to_string())?;
    run_held_on(&driver, hold, &ctx, probe, emit, claude_held_fold(state))
        .map_err(|error| error.to_string())
}

/// Legacy shape-based test helper preserved for existing `adapters::tests` and
/// `adapters::mcp::tests` suites.
pub(crate) fn claude_launch(
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    input: &Value,
    shape: &str,
    wrapper_digest: Option<String>,
) -> Result<LaunchPlan, String> {
    let driver = match shape {
        CLAUDE_SHAPE | CLAUDE_WORK_SITE_SHAPE => ClaudeDriver::plain(),
        LANETALLY_SHAPE => ClaudeDriver::lanetally(),
        other => panic!("unexpected claude launch shape in test: {other}"),
    };
    let seat = SeatArgv::parse_for(driver.kind(), extra);
    driver
        .launch(bin, &seat, session, input, &[], wrapper_digest)
        .map_err(|error| error.to_string())
}
