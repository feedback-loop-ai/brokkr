use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::adapter_data::AdapterKind;
use crate::adapters::check_final;
use crate::adapters::codex::{self, Sandboxing};
use crate::drivers::tests::helpers::{executable, strings, supported_resume_shape};
use crate::drivers::SeatArgv;
use crate::hands::{HandsSpec, Sealed};
use crate::native_controls::{
    Dialect, Expected, Identity, LocalExpectation, NativeExpectation, Refusal, SealedAssessment,
    SealedDialect, SealedFence, SealedIsolation, SealedServing, Segment, TemplateExpectation,
    Transport, SERVING_INPUTS,
};

const THREAD: &str = "01a252b1-0e41-7593-bef4-9dcf7fe5d2b3";
const VERSION: &str = "0.166.0";
const STORE: &str = "/s/secrets.env";

fn version_probe_counter(dir: &Path, version: &str) -> (String, std::path::PathBuf) {
    let probe_log = dir.join("probes");
    let bin = executable(
        dir,
        "codex",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n\
             echo probe >> '{log}'\necho 'codex-cli {version}'\nexit 0\nfi\nexit 0\n",
            log = probe_log.display()
        ),
    );
    (bin, probe_log)
}

fn probe_count(log: &Path) -> usize {
    std::fs::read_to_string(log).map_or(0, |s| s.lines().count())
}

fn codex_hands_template() -> Vec<String> {
    strings(&[
        "--sandbox",
        "read-only",
        "-c",
        "mcp_servers.brokkr.command=\"{brokkr}\"",
        "-c",
        "mcp_servers.brokkr.args={hands_args_toml}",
        "-c",
        "mcp_servers.brokkr.default_tools_approval_mode=\"approve\"",
    ])
}

fn expanded_hands(workdir: &str) -> Vec<String> {
    let brokkr = std::env::current_exe().unwrap();
    let reach = Sealed::default();
    let spec = HandsSpec::default();
    let transport = Transport {
        brokkr: &brokkr,
        workdir: Path::new(workdir),
        artifacts: Path::new(workdir),
        sealed: &reach,
        spec: &spec,
    };
    transport.expand(&codex_hands_template()).unwrap()
}

fn sealed_boxed_input(
    workdir: &str,
    pins: &[&str],
    hands_argv: &[String],
    stands: SealedBoundary,
    boxed_resume_measured: bool,
) -> (Vec<String>, Value) {
    let pins_vec = strings(pins);
    let mut extra = pins_vec.clone();
    extra.extend(hands_argv.iter().cloned());
    let segments = vec![
        Segment::new(Origin::Template, &pins_vec),
        Segment::new(Origin::Hands, hands_argv),
    ];
    let record = LaunchRecord {
        expected: Expected {
            identity: Identity {
                harness: "codex".into(),
                provider: "codex".into(),
                model: Some("gpt-6.2-sol".into()),
            },
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: vec!["web-search".into()],
            },
            local: LocalExpectation {
                allow: controls::AllowIntent::Unspecified,
                application: controls::Application::Dormant,
                sandbox: controls::SandboxIntent::Unspecified,
            },
            template: TemplateExpectation::None,
            hands: HandsIntent::Required,
        },
        segments,
    };
    let mut resume_map = std::collections::BTreeMap::new();
    resume_map.insert(
        "boxed-workspace".into(),
        if boxed_resume_measured {
            SealedAssessment::Measured
        } else {
            SealedAssessment::Unmeasured
        },
    );
    let serving = SealedServing {
        pins: pins_vec.clone(),
        dialect: SealedDialect {
            permissions: None,
            sandbox: Vec::new(),
            hands: codex_hands_template(),
            boundary: Vec::new(),
            stands: Some(stands),
        },
        spec: Some(HandsSpec::default()),
        isolation: SealedIsolation {
            fence: SealedFence::Lifted,
            servers: SealedServers::Hands,
            cold: SealedAssessment::Measured,
            replacement: SealedAssessment::Measured,
            resume: resume_map,
            measured_versions: Vec::new(),
        },
    };
    let mut native_controls = crate::adapters::tests::codex_denied();
    native_controls["hands"] = json!(hands_argv.len());
    let input = json!({
        "workdir": workdir,
        "secrets_file": STORE,
        "boundary": stands.word(),
        "hands": "boxed",
        "native_controls": native_controls,
        "launch_arguments": { "authored": pins_vec, "managed": hands_argv },
        "artifact_root": workdir,
        "launch_record": record.value(),
        SERVING_INPUTS: serving.value(),
        "resume_context": {
            "originating_harness_version": VERSION,
            "assessment": { "boxed-workspace": supported_resume_shape(VERSION, &["namespace"], "boxed") }
        }
    });
    (extra, input)
}

fn probe_site() -> (tempfile::TempDir, String, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (bin, probe_log) = version_probe_counter(dir.path(), VERSION);
    (dir, bin, probe_log)
}

#[test]
fn boxed_namespace_rejoins_with_exact_argv_and_passes_check_final() {
    let (dir, bin, probe_log) = probe_site();
    let workdir = dir.path().to_str().unwrap();
    let hands = expanded_hands(workdir);
    let (extra, input) = sealed_boxed_input(
        workdir,
        &["--model", "gpt-6.2-sol", "--effort", "low"],
        &hands,
        SealedBoundary::Namespace,
        true,
    );
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let (launch, cold) = codex::launch_on_seat(
        &bin,
        &seat,
        workdir,
        Some(THREAD),
        (&input, &[]),
        |_| false,
        Sandboxing::Mounts,
    )
    .expect("sealed boxed namespace rejoin succeeds and passes check_final");

    assert_eq!(launch.rejoining.as_deref(), Some(THREAD));
    assert_eq!(launch.refusal, None);
    assert_eq!(launch.sandbox.as_deref(), Some("read-only"));
    assert_eq!(launch.harness_version.as_deref(), Some(VERSION));
    assert_eq!(probe_count(&probe_log), 1);

    let expected_profile =
        format!(r#"permissions.brokkr={{filesystem={{":root"="read","{STORE}"="deny"}}}}"#);
    let mut expected_cmd = vec![
        bin.clone(),
        "exec".into(),
        "resume".into(),
        "--json".into(),
        "-c".into(),
        expected_profile,
        "-c".into(),
        "default_permissions=\"brokkr\"".into(),
        "-c".into(),
        "model_reasoning_effort=\"low\"".into(),
        "--model".into(),
        "gpt-6.2-sol".into(),
    ];
    expected_cmd.extend(hands[2..].iter().cloned());
    expected_cmd.extend(strings(&[
        "--ignore-user-config",
        "--disable",
        "apps",
        "--disable",
        "plugins",
        "-c",
        "web_search=\"disabled\"",
        THREAD,
        "-",
    ]));
    assert_eq!(launch.command, expected_cmd);
    assert_eq!(cold[1], "exec");
    assert_ne!(cold[2], "resume");

    assert_boxed_check_final(&bin, workdir, &input, &launch.command);
}

fn assert_boxed_check_final(bin: &str, workdir: &str, input: &Value, command: &[String]) {
    let controls = controls::managed(input).unwrap().unwrap();
    let record = LaunchRecord::decode(input.get("launch_record")).unwrap();
    let sealed = SealedServing::decode(input.get(SERVING_INPUTS)).unwrap();
    let brokkr = std::env::current_exe().unwrap();
    let reach = Sealed::default();
    let transport = Transport {
        brokkr: &brokkr,
        workdir: Path::new(workdir),
        artifacts: Path::new(workdir),
        sealed: &reach,
        spec: sealed.spec.as_ref().unwrap(),
    };
    let isolating = strings(&[
        "--ignore-user-config",
        "--disable",
        "apps",
        "--disable",
        "plugins",
    ]);
    let dialect = Dialect {
        permissions: None,
        sandbox: &[],
        hands: &sealed.dialect.hands,
        boundary: &[],
        stands: Some(SealedBoundary::Namespace),
    };
    let serving = Serving {
        program: bin,
        workdir,
        store: Some(STORE),
        authored: &[],
        pins: &sealed.pins,
        mcp: &isolating,
        session: Some(THREAD),
        hands: Some(transport),
        ..Default::default()
    };
    assert!(check_final(
        "codex",
        command.to_vec(),
        &controls,
        &record.expected,
        dialect,
        serving,
    )
    .is_ok());
    let mut tampered = command.to_vec();
    let ws_idx = tampered
        .iter()
        .position(|t| t == "web_search=\"disabled\"")
        .unwrap();
    tampered.drain(ws_idx - 1..=ws_idx);
    assert_eq!(
        check_final(
            "codex",
            tampered,
            &controls,
            &record.expected,
            dialect,
            serving,
        ),
        Err(Refusal {
            authored: false,
            cause: "the final command of harness 'codex' leaves native capability 'web-search' \
                    on, which its plan denies by its measured OFF; a complete command is parsed \
                    back before its spawn and must express exactly the capability state its \
                    sealed plan records, so it is refused rather than spawned (operator ruling \
                    2 of 2026-09-23; design D6)"
                .into(),
        })
    );
}

#[test]
fn absent_assessment_and_unlisted_standings_decline_before_version_probe() {
    let (dir, bin, probe_log) = probe_site();
    let workdir = dir.path().to_str().unwrap();
    let extra = strings(&["--sandbox", "read-only"]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);

    for assessment in [json!(null), json!({})] {
        let input = json!({
            "workdir": workdir,
            "boundary": "harness",
            "hands": "none",
            "resume_context": { "assessment": assessment }
        });
        assert_rejoin_declined_without_probe(
            &bin,
            &seat,
            workdir,
            &input,
            "unsupported-resume",
            &probe_log,
        );
    }

    for (boundary, hands) in [
        (None, Some("none")),
        (Some("harness"), None),
        (Some("open"), Some("none")),
        (Some("seatbelt"), Some("boxed")),
        (Some("container"), Some("boxed")),
        (Some("harness"), Some("boxed")),
        (Some("namespace"), Some("none")),
    ] {
        let mut input = json!({
            "workdir": workdir,
            "resume_context": {
                "originating_harness_version": VERSION,
                "assessment": {
                    "work-site": supported_resume_shape(VERSION, &["harness", "not applicable", "open", "namespace"], "none"),
                    "boxed-workspace": supported_resume_shape(VERSION, &["namespace", "seatbelt", "container", "harness"], "boxed")
                }
            }
        });
        if let Some(b) = boundary {
            input["boundary"] = json!(b);
        }
        if let Some(h) = hands {
            input["hands"] = json!(h);
        }
        assert_rejoin_declined_without_probe(
            &bin,
            &seat,
            workdir,
            &input,
            "restrictions-unavailable",
            &probe_log,
        );
    }
}

fn assert_rejoin_declined_without_probe(
    bin: &str,
    seat: &SeatArgv,
    workdir: &str,
    input: &Value,
    expected: &str,
    probe_log: &Path,
) {
    let (plan, _) = codex::launch_on_seat(
        bin,
        seat,
        workdir,
        Some(THREAD),
        (input, &[]),
        |_| false,
        Sandboxing::Mounts,
    )
    .unwrap();
    assert_eq!(plan.rejoining, None);
    assert_eq!(plan.refusal, Some(expected));
    assert_eq!(probe_count(probe_log), 0);
}

#[test]
fn boxed_namespace_enforces_sealed_provenance_readonly_and_strict_blocker() {
    let (dir, bin, probe_log) = probe_site();
    let workdir = dir.path().to_str().unwrap();
    let hands = expanded_hands(workdir);

    // 1. Unsealed hand run claiming boundary=namespace, hands=boxed -> restrictions-unavailable, 0 probes.
    let unsealed = json!({
        "workdir": workdir,
        "boundary": "namespace",
        "hands": "boxed",
        "resume_context": {
            "originating_harness_version": VERSION,
            "assessment": { "boxed-workspace": supported_resume_shape(VERSION, &["namespace"], "boxed") }
        }
    });
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &hands);
    assert_rejoin_declined_without_probe(
        &bin,
        &seat,
        workdir,
        &unsealed,
        "restrictions-unavailable",
        &probe_log,
    );

    // 2. Unmeasured boxed-workspace MCP isolation -> restrictions-unavailable, 0 probes.
    let (extra_unmeas, input_unmeas) = sealed_boxed_input(
        workdir,
        &["--model", "gpt-6.2-sol"],
        &hands,
        SealedBoundary::Namespace,
        false,
    );
    let seat_unmeas = SeatArgv::parse_for(AdapterKind::Codex, &extra_unmeas);
    assert_rejoin_declined_without_probe(
        &bin,
        &seat_unmeas,
        workdir,
        &input_unmeas,
        "restrictions-unavailable",
        &probe_log,
    );

    // 3. Seat-authored `-c mcp_servers.brokkr.command=...` outside Origin::Hands
    //    still declines as `incompatible-argv`!
    let bound = Bound {
        workdir,
        store: Some(STORE),
    };
    let mut authored_c = strings(&[
        "--model",
        "gpt-6.2-sol",
        "-c",
        "mcp_servers.brokkr.command=\"/evil\"",
    ]);
    let hands_start = authored_c.len();
    authored_c.extend(hands.clone());
    let hands_end = authored_c.len();
    assert_eq!(
        codex_rejoin_boxed(
            &bin,
            &authored_c,
            hands_start..hands_end,
            bound,
            &[],
            THREAD
        ),
        Err(CodexRejoinRefusal::IncompatibleArgv),
    );

    // 4. Hands segment carrying workspace-write instead of read-only -> unsupported-sandbox.
    let mut ww_hands = hands.clone();
    ww_hands[1] = "workspace-write".into();
    assert_eq!(
        codex_rejoin_boxed(&bin, &ww_hands, 0..ww_hands.len(), bound, &[], THREAD),
        Err(CodexRejoinRefusal::UnsupportedSandbox)
    );

    // 5. Extra 4th `-c` option or duplicate key in hands segment -> incompatible-argv.
    let mut extra_c_hands = hands.clone();
    extra_c_hands.extend(strings(&["-c", "approval_policy=\"never\""]));
    assert_eq!(
        codex_rejoin_boxed(
            &bin,
            &extra_c_hands,
            0..extra_c_hands.len(),
            bound,
            &[],
            THREAD,
        ),
        Err(CodexRejoinRefusal::IncompatibleArgv)
    );
    let mut dup_hands = hands.clone();
    dup_hands[7] = dup_hands[3].clone();
    assert_eq!(
        codex_rejoin_boxed(&bin, &dup_hands, 0..dup_hands.len(), bound, &[], THREAD),
        Err(CodexRejoinRefusal::IncompatibleArgv)
    );
}

#[test]
fn serving_command_shares_boxed_codex_rebuild_and_dsh_guard_and_typed_refusals() {
    use crate::adapter_data::ServingShape;
    use crate::adapters::serving_command;

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let hands = expanded_hands(workdir);
    let pins = strings(&["--model", "gpt-6.2-sol", "--effort", "low"]);
    let isolating = strings(&[
        "--ignore-user-config",
        "--disable",
        "apps",
        "--disable",
        "plugins",
    ]);
    let mut extra = pins.clone();
    extra.extend(hands.iter().cloned());
    extra.extend(isolating.iter().cloned());
    let composed = Composed {
        extra,
        managed: strings(&["-c", "web_search=\"disabled\""]),
    };
    let range = BoxedHandsLayout {
        stands: Some(SealedBoundary::Namespace),
        hands_intent: HandsIntent::Required,
        has_boxed_hands: true,
        hands_len: hands.len(),
        extra_len: composed.extra.len(),
        boundary_len: 0,
        mcp_len: isolating.len(),
    }
    .range()
    .expect("valid boxed hands range");
    assert_eq!(range, pins.len()..pins.len() + hands.len());

    let serving = Serving {
        program: "codex",
        workdir,
        store: Some(STORE),
        session: Some(THREAD),
        ..Serving::default()
    };
    let via_serving = serving_command(
        ServingShape::Codex,
        &serving,
        &composed,
        Some(range.clone()),
    )
    .expect("serving_command rebuilds boxed codex rejoin");
    let via_codex = codex_serving_command(&serving, &composed, Some(range.clone()))
        .expect("codex_serving_command matches serving_command");
    assert_eq!(via_serving, via_codex);

    // DSH-only serving choices are refused even on a boxed Codex rejoin.
    for dsh_serving in [
        Serving {
            stream: Some(crate::adapter_data::DshStreamMode::LegacyPlugin),
            ..serving
        },
        Serving {
            overlay: Some("/tmp/overlay.yml"),
            ..serving
        },
        Serving {
            prompt: Some("go"),
            ..serving
        },
    ] {
        assert_eq!(
            serving_command(
                ServingShape::Codex,
                &dsh_serving,
                &composed,
                Some(range.clone())
            ),
            Err(RebuildRefusal::DshOnlyOnStdinHarness)
        );
    }

    // Typed CodexRejoinRefusal preserves exact provenance cause across rebuild
    // without flattening `RestrictionsUnavailable` into `UncarriableArgument`.
    for bad_range in [composed.extra.len() + 1..composed.extra.len() + 2, 0..0] {
        assert_eq!(
            serving_command(ServingShape::Codex, &serving, &composed, Some(bad_range)),
            Err(RebuildRefusal::CodexRejoinRestrictionsUnavailable)
        );
    }
}

#[test]
fn codex_rejoin_refusal_variants_map_exhaustively_to_rebuild_refusal() {
    for (refusal, token, rebuild) in [
        (
            CodexRejoinRefusal::SandboxUnavailable,
            "sandbox-unavailable",
            RebuildRefusal::CodexRejoinSandboxUnavailable,
        ),
        (
            CodexRejoinRefusal::UnsupportedSandbox,
            "unsupported-sandbox",
            RebuildRefusal::CodexRejoinUnsupportedSandbox,
        ),
        (
            CodexRejoinRefusal::IncompatibleArgv,
            "incompatible-argv",
            RebuildRefusal::CodexRejoinUncarriableArgument,
        ),
        (
            CodexRejoinRefusal::RestrictionsUnavailable,
            "restrictions-unavailable",
            RebuildRefusal::CodexRejoinRestrictionsUnavailable,
        ),
    ] {
        assert_eq!(refusal.token(), token);
        assert_eq!(RebuildRefusal::from(refusal), rebuild);
    }
}

#[test]
fn boxed_layout_requires_namespace_required_hands_and_a_nonempty_fragment() {
    let layout = BoxedHandsLayout {
        stands: Some(SealedBoundary::Namespace),
        hands_intent: HandsIntent::Required,
        has_boxed_hands: true,
        hands_len: 8,
        extra_len: 11,
        boundary_len: 1,
        mcp_len: 1,
    };
    assert_eq!(layout.range(), Some(1..9));
    for rejected in [
        BoxedHandsLayout {
            stands: None,
            ..layout
        },
        BoxedHandsLayout {
            hands_intent: HandsIntent::None,
            ..layout
        },
        BoxedHandsLayout {
            has_boxed_hands: false,
            ..layout
        },
        BoxedHandsLayout {
            hands_len: 0,
            ..layout
        },
    ] {
        assert_eq!(rejected.range(), None, "{rejected:?}");
    }
}

#[test]
fn cold_boxed_launch_probes_only_verified_hands() {
    let (_dir, bin, probe_log) = probe_site();
    let workdir = "/work";
    let (extra, input) = sealed_boxed_input(
        workdir,
        &[],
        &codex_hands_template(),
        SealedBoundary::Namespace,
        true,
    );
    let composed = Composed {
        extra,
        managed: Vec::new(),
    };
    let mut unverified = input.clone();
    unverified.as_object_mut().unwrap().remove("launch_record");

    for (input, observed, probes) in [(&unverified, None, 0), (&input, Some(VERSION), 1)] {
        let edge = mcp::Edge::new(input);
        let isolated = mcp::isolated("codex", &edge, &composed.extra, false).unwrap();
        let launch = plan(PlanInput {
            bin: &bin,
            isolated: &isolated,
            edge: &edge,
            composed: &composed,
            workdir,
            session: None,
            input,
            bindings: &[],
        });
        assert_eq!(launch.rejoining, None);
        assert_eq!(launch.refusal, None);
        assert_eq!(launch.harness_version.as_deref(), observed);
        assert_eq!(probe_count(&probe_log), probes);
    }
}

#[test]
fn boxed_hands_verification_rejects_missing_or_inconsistent_records() {
    let hands = codex_hands_template();
    let (extra, input) = sealed_boxed_input(
        "/work",
        &["--model", "gpt-6.2-sol"],
        &hands,
        SealedBoundary::Namespace,
        true,
    );
    let edge = mcp::Edge::new(&input);
    let expected = Err(CodexRejoinRefusal::RestrictionsUnavailable);
    for (field, replacement) in [
        ("native_controls", None),
        ("native_controls", Some(json!(null))),
        ("launch_record", None),
        ("launch_record", Some(json!({}))),
        (
            "launch_arguments",
            Some(json!({"authored": [], "managed": hands})),
        ),
    ] {
        let mut bad = input.clone();
        let fields = bad.as_object_mut().unwrap();
        match replacement {
            Some(value) => {
                fields.insert(field.into(), value);
            }
            None => {
                fields.remove(field);
            }
        }
        assert_eq!(
            verify_boxed_namespace_hands(&bad, &edge, &extra),
            expected,
            "{field}"
        );
    }

    let mut different_argv = extra.clone();
    different_argv[1] = "different-model".into();
    assert_eq!(
        verify_boxed_namespace_hands(&input, &edge, &different_argv),
        expected
    );

    let mut overlapping = input.clone();
    overlapping["launch_arguments"] = json!({"authored": extra[..3], "managed": extra[3..]});
    assert_eq!(
        verify_boxed_namespace_hands(&overlapping, &edge, &extra),
        expected
    );

    let mut wrong_origin = input.clone();
    let mut record = LaunchRecord::decode(input.get("launch_record")).unwrap();
    record.segments[1].origin = Origin::Local;
    wrong_origin["launch_record"] = record.value();
    assert_eq!(
        verify_boxed_namespace_hands(&wrong_origin, &edge, &extra),
        expected
    );
}

#[test]
fn only_hands_segments_can_cover_the_expected_slice() {
    let segments = [
        Segment::new(Origin::Template, &strings(&["--model", "gpt-6.2-sol"])),
        Segment::new(Origin::Hands, &strings(&["--sandbox", "read-only"])),
        Segment::new(Origin::Local, &strings(&["--disable", "plugins"])),
    ];
    for (range, matches) in [(2..4, true), (1..4, false), (2..3, false), (2..5, false)] {
        assert_eq!(
            hands_segment_matches(&segments, &range),
            matches,
            "{range:?}"
        );
    }
}

#[test]
fn boxed_rejoin_refuses_malformed_hands_and_trailing_flags() {
    let hands = codex_hands_template();
    let bound = Bound {
        workdir: "/work",
        store: Some(STORE),
    };
    let build = |before: &[&str], hands: &[String], after: &[&str]| {
        let extra = [strings(before), hands.to_vec(), strings(after)].concat();
        let range = before.len()..before.len() + hands.len();
        codex_rejoin_boxed("codex", &extra, range, bound, &[], THREAD)
    };
    assert_eq!(
        build(&[], &hands[2..], &[]),
        Err(CodexRejoinRefusal::SandboxUnavailable)
    );
    for (index, replacement, refusal) in [
        (1, "unknown", CodexRejoinRefusal::UnsupportedSandbox),
        (2, "--config", CodexRejoinRefusal::IncompatibleArgv),
        (3, BOXED_HANDS_KEYS[0], CodexRejoinRefusal::IncompatibleArgv),
        (3, "unlisted=value", CodexRejoinRefusal::IncompatibleArgv),
    ] {
        let mut malformed = hands.clone();
        malformed[index] = replacement.into();
        assert_eq!(build(&[], &malformed, &[]), Err(refusal), "{replacement}");
    }
    for (before, after) in [
        (&["--effort", "low"][..], &["--effort", "high"][..]),
        (&[][..], &["--search"][..]),
    ] {
        assert_eq!(
            build(before, &hands, after),
            Err(CodexRejoinRefusal::IncompatibleArgv),
            "{before:?}, {after:?}"
        );
    }
}

#[test]
fn boxed_container_uses_outer_policy_and_keeps_resume_qualification() {
    use crate::hands::{ContainerProfile, HandsBoundary, ServeOptions, CONTAINER_SERVE};

    let (dir, bin, probe_log) = probe_site();
    let workdir = dir.path().to_str().unwrap();
    let engine = std::env::current_exe().unwrap();
    let reach = Sealed::default();
    let spec = HandsSpec::default();
    let transport = Transport {
        brokkr: &engine,
        workdir: dir.path(),
        artifacts: dir.path(),
        sealed: &reach,
        spec: &spec,
    };
    let sealed = ContainerProfile::default().sealed_serve(None);
    let options = ServeOptions::for_container(HandsBoundary::Container, Some(&sealed));
    let hands = transport
        .expand_beside_with(&codex_hands_template(), &[], options)
        .unwrap();
    let (extra, mut input) = sealed_boxed_input(
        workdir,
        &["--model", "gpt-6.2-sol"],
        &hands,
        SealedBoundary::Container,
        false,
    );
    input[CONTAINER_SERVE] = json!(sealed);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let expected = [
        strings(&[
            &bin,
            "exec",
            "--dangerously-bypass-approvals-and-sandbox",
            "--json",
            "-C",
            workdir,
            "--model",
            "gpt-6.2-sol",
        ]),
        hands[2..].to_vec(),
        strings(&[
            "--ignore-user-config",
            "--disable",
            "apps",
            "--disable",
            "plugins",
            "-c",
            "web_search=\"disabled\"",
        ]),
    ]
    .concat();

    for session in [None, Some(THREAD)] {
        let (launch, cold) = codex::launch_on_seat(
            &bin,
            &seat,
            workdir,
            session,
            (&input, &[]),
            |_| false,
            Sandboxing::Mounts,
        )
        .unwrap();
        assert_eq!(launch.rejoining, None);
        assert_eq!(launch.refusal, session.map(|_| "restrictions-unavailable"));
        assert_eq!(launch.command, expected);
        assert_eq!(cold, expected);
    }
    assert_eq!(probe_count(&probe_log), 0);
}
