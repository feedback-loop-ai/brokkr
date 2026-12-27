//! Tests for pre-launch harness major-version enforcement and single-probe
//! caching across every built-in model harness (#1240).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rustix::process::{test_kill_process, Pid};
use serde_json::{json, Value};

use crate::adapter_data::AdapterKind;
use crate::adapters::agy::tests::FLASH;
use crate::adapters::agy::tests::{operator_home, workspace_tempdir};
use crate::adapters::opencode::tests as opencode_fixture;
use crate::adapters::spawn::{observed_version_in, VersionCacheGuard};
use crate::adapters::tests::binding;
use crate::drivers::claude::seal_claude_unboxed_launch;
use crate::drivers::pi::tests as pi_fixture;
use crate::drivers::tests::helpers::{
    executable, invoke_kind, launch_ctx, resume_input, run_bounded, shell_quote, strings,
};
use crate::drivers::{DriverError, LaunchContext, SeatArgv};
use crate::hands::{HandsSpec, Sealed, SEALED_REACH};
use crate::native_controls::{
    AllowIntent, Application, Expected, HandsIntent, Identity, LaunchRecord, LocalExpectation,
    NativeExpectation, Origin, SandboxIntent, SealedAssessment, SealedBoundary, SealedDialect,
    SealedFence, SealedIsolation, SealedServers, SealedServing, Segment, TemplateExpectation,
    ARTIFACT_ROOT, ROLE_TEXT, SERVING_INPUTS,
};
use crate::transcript::{DshHomeError, Kind as TranscriptKind, TranscriptRefusal};

fn version_counting_stub(
    dir: &Path,
    name: &str,
    version_output: Option<&str>,
    version_log: &Path,
    session_marker: &Path,
    stdout_body: &str,
) -> String {
    let stdout_file = dir.join(format!("{name}.stdout"));
    std::fs::write(&stdout_file, stdout_body).unwrap();
    let v_log_q = shell_quote(&version_log.to_string_lossy());
    let marker_q = shell_quote(&session_marker.to_string_lossy());
    let out_q = shell_quote(&stdout_file.to_string_lossy());
    let version_branch = match version_output {
        Some(line) => format!(
            "if [ \"$1\" = \"--version\" ]; then printf 'v\\n' >> {v_log_q}; printf '%s\\n' {}; exit 0; fi\n",
            shell_quote(line)
        ),
        None => format!(
            "if [ \"$1\" = \"--version\" ]; then printf 'v\\n' >> {v_log_q}; exit 1; fi\n"
        ),
    };
    executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\nset -e\n{version_branch}: > {marker_q}\ncat >/dev/null\ncat {out_q}\n"
        ),
    )
}

fn version_call_count(version_log: &Path) -> usize {
    std::fs::read_to_string(version_log)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

fn sealed_isolation(servers: SealedServers, measured_versions: &[&str]) -> SealedIsolation {
    SealedIsolation {
        servers,
        cold: SealedAssessment::Measured,
        replacement: SealedAssessment::Measured,
        resume: Default::default(),
        fence: SealedFence::Standing,
        measured_versions: measured_versions.iter().map(|v| (*v).to_string()).collect(),
    }
}

fn sealed_unboxed(measured_versions: &[&str]) -> Value {
    SealedServing {
        dialect: SealedDialect::default(),
        pins: Vec::new(),
        spec: None,
        isolation: sealed_isolation(SealedServers::Empty, measured_versions),
    }
    .value()
}

fn record_for(
    provider: &str,
    denied: &[&str],
    model: Option<&str>,
    sandbox: SandboxIntent,
    hands: HandsIntent,
    segments: Vec<Segment>,
) -> Value {
    LaunchRecord {
        segments,
        expected: Expected {
            identity: Identity {
                provider: provider.into(),
                harness: provider.into(),
                model: model.map(str::to_string),
            },
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: strings(denied),
            },
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox,
                application: Application::Unrestricted,
            },
            hands,
            template: TemplateExpectation::None,
        },
    }
    .value()
}

fn empty_record(provider: &str, denied: &[&str], hands: HandsIntent) -> Value {
    record_for(
        provider,
        denied,
        None,
        SandboxIntent::Unspecified,
        hands,
        Vec::new(),
    )
}

fn harness_stdout(kind: AdapterKind) -> &'static str {
    match kind {
        AdapterKind::Claude | AdapterKind::Lanetally => {
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n\
             {\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":1}\n"
        }
        AdapterKind::Codex => {
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ok\"}}\n"
        }
        AdapterKind::Dsh => "{\"type\":\"assistant/message\",\"text\":\"ok\"}\n",
        AdapterKind::Agy => {
            "{\"type\":\"init\",\"session_id\":\"conv-1\"}\n\
             {\"type\":\"result\",\"status\":\"success\",\"stats\":{\"models\":{\"gemini-4-flash\":{}}}}\n"
        }
        AdapterKind::Qoder => {
            "{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"qwen-4\",\"session_id\":\"s-1\"}\n\
             {\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n\
             {\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":1}\n"
        }
        AdapterKind::Opencode => opencode_fixture::stream(),
        AdapterKind::Pi => pi_fixture::ready(),
        AdapterKind::Exec | AdapterKind::Grok | AdapterKind::Muse | AdapterKind::Vibe => "",
    }
}

fn seal_claude_family(
    input: Value,
    provider: &str,
    measured_versions: &[&str],
) -> (SeatArgv, Value) {
    let extra = strings(&["--permission-mode", "acceptEdits"]);
    let mut sealed = seal_claude_unboxed_launch(input, &extra, Vec::new(), &[]);
    if provider == "lanetally" {
        sealed["native_controls"]["provider"] = json!("lanetally");
        sealed["native_controls"]["harness"] = json!("lanetally");
        sealed["launch_record"]["expected"]["identity"]["provider"] = json!("lanetally");
        sealed["launch_record"]["expected"]["identity"]["harness"] = json!("lanetally");
    }
    sealed[SERVING_INPUTS] = sealed_unboxed(measured_versions);
    let kind = match provider {
        "lanetally" => AdapterKind::Lanetally,
        _ => AdapterKind::Claude,
    };
    (SeatArgv::parse_for(kind, &extra), sealed)
}

fn seal_codex(mut input: Value, measured_versions: &[&str]) -> (SeatArgv, Value) {
    input["secrets_file"] = json!("/s/secrets.env");
    input["native_controls"] = json!({
        "inventory": "known",
        "provider": "codex",
        "harness": "codex",
        "on": [],
        "off": ["web-search"],
        "admits": {},
        "argv": ["-c", "web_search=\"disabled\""],
        "local": [],
        "guards": []
    });
    input["launch_arguments"] = json!({"authored": [], "managed": []});
    input["launch_record"] = empty_record("codex", &["web-search"], HandsIntent::None);
    input[ROLE_TEXT] = json!("");
    input[SERVING_INPUTS] = sealed_unboxed(measured_versions);
    (SeatArgv::parse_for(AdapterKind::Codex, &[]), input)
}

fn seal_dsh_with_model(
    mut input: Value,
    measured_versions: &[&str],
    model: Option<&str>,
) -> (SeatArgv, Value) {
    let extra = model.map_or_else(Vec::new, |m| strings(&["--model", m]));
    input["native_controls"] = json!({
        "inventory": "known",
        "provider": "dsh",
        "harness": "dsh",
        "on": [],
        "off": ["web-search", "web-fetch"],
        "admits": {},
        "argv": [],
        "local": [],
        "overlay": [{"dsh-web-search": false}, {"dsh-web-fetch": false}],
        "guards": []
    });
    input["launch_arguments"] = json!({"authored": extra, "managed": []});
    let segments = if extra.is_empty() {
        Vec::new()
    } else {
        vec![Segment {
            origin: Origin::Authored,
            argv: extra.clone(),
        }]
    };
    input["launch_record"] = record_for(
        "dsh",
        &["web-search", "web-fetch"],
        model,
        SandboxIntent::Unspecified,
        HandsIntent::None,
        segments,
    );
    input[ROLE_TEXT] = json!("");
    input[SERVING_INPUTS] = sealed_unboxed(measured_versions);
    (SeatArgv::parse_for(AdapterKind::Dsh, &extra), input)
}

fn seal_dsh_engine_home(input: Value, measured_versions: &[&str]) -> (SeatArgv, Value) {
    seal_dsh_with_model(
        input,
        measured_versions,
        Some("deepseek-official/deepseek-chat"),
    )
}

fn seal_dsh_unboxed(input: Value, measured_versions: &[&str]) -> (SeatArgv, Value) {
    seal_dsh_with_model(input, measured_versions, None)
}

fn harness_seat_and_input(
    kind: AdapterKind,
    workdir: &str,
    measured_versions: &[&str],
) -> (SeatArgv, Value) {
    let base = json!({"workdir": workdir});
    match kind {
        AdapterKind::Claude => seal_claude_family(base, "claude", measured_versions),
        AdapterKind::Lanetally => seal_claude_family(base, "lanetally", measured_versions),
        AdapterKind::Codex => seal_codex(base, measured_versions),
        AdapterKind::Dsh => seal_dsh_unboxed(base, measured_versions),
        AdapterKind::Agy => {
            let mut input = base;
            input[SERVING_INPUTS] = sealed_unboxed(measured_versions);
            (
                SeatArgv::parse_for(kind, &strings(&["--model", FLASH])),
                input,
            )
        }
        AdapterKind::Qoder => {
            let mut input = base;
            input[SERVING_INPUTS] = sealed_unboxed(measured_versions);
            (
                SeatArgv::parse_for(kind, &strings(&["-m", "qwen-4"])),
                input,
            )
        }
        AdapterKind::Opencode => provisional_seat(
            kind,
            workdir,
            measured_versions,
            &["-m", opencode_fixture::QWEN, "--variant", "high"],
        ),
        AdapterKind::Pi => provisional_seat(
            kind,
            workdir,
            measured_versions,
            &["--model", pi_fixture::FLASH],
        ),
        AdapterKind::Exec | AdapterKind::Grok | AdapterKind::Muse | AdapterKind::Vibe => {
            unreachable!("exec, grok, muse and vibe are tested separately")
        }
    }
}

fn provisional_seat(
    kind: AdapterKind,
    workdir: &str,
    measured_versions: &[&str],
    args: &[&str],
) -> (SeatArgv, Value) {
    let input = json!({
        "workdir": workdir,
        "scratch_dir": Path::new(workdir).join("scratch"),
        SERVING_INPUTS: sealed_unboxed(measured_versions),
    });
    (SeatArgv::parse_for(kind, &strings(args)), input)
}

struct AllowedCase<'a> {
    kind: AdapterKind,
    label: &'a str,
    version_out: Option<&'a str>,
    measured: &'a [&'a str],
    probe: bool,
    expected_version_calls: usize,
}

fn run_allowed_case(dir: &Path, workdir: &str, case: &AllowedCase<'_>) {
    let label = case.label;
    let v_log = dir.join(format!("{label}.v"));
    let marker = dir.join(format!("{label}.ran"));
    let bin = version_counting_stub(
        dir,
        label,
        case.version_out,
        &v_log,
        &marker,
        harness_stdout(case.kind),
    );
    let bin = if case.kind == AdapterKind::Opencode {
        let export = dir.join(format!("{label}.export.json"));
        std::fs::write(&export, opencode_fixture::exported()).unwrap();
        executable(
            dir,
            &format!("{label}-with-export"),
            &format!(
                r#"#!/bin/sh
case "$1" in
--version) [ "$2" = --standalone ] && [ "$3" = --print-logs ] || exit 8
    exec {bin} "$@" ;;
session) [ "$2" = export ] && [ "$3" = --standalone ] && [ "$4" = --print-logs ] || exit 8
    sed "s/{session}/$5/g" {export} ;;
run) sed_command="s/{session}/${{11}}/g"
    {bin} "$@" | sed "$sed_command" ;;
esac
"#,
                export = shell_quote(&export.to_string_lossy()),
                bin = shell_quote(&bin),
                session = opencode_fixture::SESSION,
            ),
        )
    } else {
        bin
    };
    let (seat, input) = harness_seat_and_input(case.kind, workdir, case.measured);
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    let (invocation, _) = invoke_kind(case.kind, &ctx, case.probe)
        .unwrap_or_else(|e| panic!("{label}: must launch, got {e}"));
    match case.kind {
        AdapterKind::Opencode => assert_eq!(invocation.answer, Some(json!("READY")), "{label}"),
        AdapterKind::Pi => assert_eq!(invocation.answer, Some(json!({"text": "READY"})), "{label}"),
        _ => {}
    }
    assert!(marker.exists(), "{label}: session must run");
    assert_eq!(
        version_call_count(&v_log),
        case.expected_version_calls,
        "{label}"
    );
}

fn version_test_env() -> (tempfile::TempDir, PathBuf, crate::env_guard::EnvGuard) {
    let dir = tempfile::tempdir().unwrap();
    let op_home = operator_home(dir.path());
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let dsh_home = dir.path().join("dsh-home");
    std::fs::create_dir(&dsh_home).unwrap();
    let mut env = crate::env_guard::EnvGuard::lock();
    env.set("HOME", &op_home);
    env.set("DSH_HOME", &dsh_home);
    (dir, work, env)
}

fn agy_version_workdir() -> (tempfile::TempDir, PathBuf) {
    let dir = workspace_tempdir();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    (dir, work)
}

#[test]
fn every_harness_enforces_major_version_and_respects_probe_and_unmeasured_plans() {
    let (dir, work, _env) = version_test_env();
    let (_agy_dir, agy_work) = agy_version_workdir();

    let kinds = [
        (AdapterKind::Claude, "claude"),
        (AdapterKind::Lanetally, "lanetally"),
        (AdapterKind::Codex, "codex"),
        (AdapterKind::Dsh, "dsh"),
        (AdapterKind::Agy, "agy"),
        (AdapterKind::Qoder, "qoder"),
        (AdapterKind::Opencode, "opencode"),
        (AdapterKind::Pi, "pi"),
    ];

    for (kind, harness_name) in kinds {
        let workdir = if kind == AdapterKind::Agy {
            agy_work.to_str().unwrap()
        } else {
            work.to_str().unwrap()
        };
        // 1. Another major (with free-text sibling) refuses before spawn.
        let v_log = dir.path().join(format!("{harness_name}_incompat.v"));
        let marker = dir.path().join(format!("{harness_name}_incompat.ran"));
        let bin = version_counting_stub(
            dir.path(),
            &format!("{harness_name}-incompat"),
            Some("3.0.0"),
            &v_log,
            &marker,
            harness_stdout(kind),
        );
        let (seat, input) =
            harness_seat_and_input(kind, workdir, &["wrapper free text", "2.1.308", "2.1.287"]);
        let ctx = launch_ctx(&bin, &seat, workdir, &input);
        let err = invoke_kind(kind, &ctx, false)
            .err()
            .unwrap_or_else(|| panic!("{harness_name}: expected major-version refusal"));
        assert_incompatible_refusal(&err, harness_name, "3.0.0", "2.1.287, 2.1.308");
        let rendered = err.to_string();
        assert!(rendered.contains(harness_name), "{rendered}");
        assert!(rendered.contains("3.0.0"), "{rendered}");
        assert!(rendered.contains("2.1.287, 2.1.308"), "{rendered}");
        assert!(
            !marker.exists(),
            "{harness_name}: session stub must never run"
        );
        assert_eq!(version_call_count(&v_log), 1, "{harness_name}");

        // 2-5. Same major unmeasured, unreadable version, probe start, empty measured.
        let cases = [
            (
                format!("{harness_name}-compat"),
                Some("2.9.9"),
                &["2.1.287"][..],
                false,
                1,
            ),
            (
                format!("{harness_name}-unreadable"),
                Some("banner-with-no-version"),
                &["2.1.287"][..],
                false,
                1,
            ),
            (
                format!("{harness_name}-probe"),
                Some("9.0.0"),
                &["2.1.287"][..],
                true,
                0,
            ),
            (
                format!("{harness_name}-none"),
                Some("9.0.0"),
                &[][..],
                false,
                0,
            ),
        ];
        for (label, version_out, measured, probe, expected_version_calls) in cases {
            run_allowed_case(
                dir.path(),
                workdir,
                &AllowedCase {
                    kind,
                    label: &label,
                    version_out,
                    measured,
                    probe,
                    expected_version_calls,
                },
            );
        }
    }
}

/// Qoder's measured 1.1.95 admits an installed 1.1.101 under the drift
/// ruling: the same-major patch change lets the launch and its session run,
/// never refusing it (#1235).
#[test]
fn qoder_1_1_101_against_1_1_95_launches_without_refusal() {
    let (dir, work, _env) = version_test_env();
    let workdir = work.to_str().unwrap();
    run_allowed_case(
        dir.path(),
        workdir,
        &AllowedCase {
            kind: AdapterKind::Qoder,
            label: "qoder-1-1-101",
            version_out: Some("1.1.101"),
            measured: &["1.1.95"],
            probe: false,
            expected_version_calls: 1,
        },
    );
}

fn dsh_hands_input(dir: &Path, workdir: &str, measured_versions: &[&str]) -> Value {
    let (_, mut input) = seal_dsh_unboxed(json!({"workdir": workdir}), measured_versions);
    let reach = Sealed::new(
        PathBuf::from(workdir),
        brokkr_protocol::hands_data::Source::new(PathBuf::from(workdir), None),
        None,
        Vec::new(),
        None,
    );
    input[ARTIFACT_ROOT] = json!(dir.join("artifacts").to_string_lossy());
    input[SEALED_REACH] = serde_json::to_value(reach).unwrap();
    input[crate::adapter_data::ACCESS] = json!("writes");
    input["launch_record"] =
        empty_record("dsh", &["web-search", "web-fetch"], HandsIntent::Required);
    input[SERVING_INPUTS] = sealed_hands(measured_versions);
    input
}

fn sealed_hands(measured_versions: &[&str]) -> Value {
    SealedServing {
        dialect: SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..Default::default()
        },
        pins: Vec::new(),
        spec: Some(HandsSpec::default()),
        isolation: sealed_isolation(SealedServers::Hands, measured_versions),
    }
    .value()
}

fn git_scope_version_stub(dir: &Path, name: &str, record: &Path, version: &str) -> String {
    let path = shell_quote(record.to_str().unwrap());
    executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then\n             printf '%s' \"$GIT_CONFIG_PARAMETERS\" > {path}\n             echo {}\nfi\n",
            shell_quote(version),
        ),
    )
}

#[test]
fn opencode_clean_version_probe_keeps_exact_container_git_scope() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().canonicalize().unwrap();
    let workdir = work.to_str().unwrap();
    let kind = AdapterKind::Opencode;
    let (seat, mut input) = harness_seat_and_input(kind, workdir, &["1.19.6"]);
    let record = work.join("version-git");
    for (name, expected) in [
        ("open", String::new()),
        (
            "container",
            format!("'commit.gpgsign'='false' 'safe.directory'='{workdir}'"),
        ),
    ] {
        if name == "container" {
            input[crate::hands::CONTAINER_SERVE] = json!({});
        }
        let bin = git_scope_version_stub(&work, name, &record, "2.0.0");
        let ctx = launch_ctx(&bin, &seat, workdir, &input);
        let refusal = invoke_kind(kind, &ctx, false).err().unwrap();
        assert_incompatible_refusal(&refusal, "opencode", "2.0.0", "1.19.6");
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            expected,
            "{name}"
        );
    }
}

#[test]
fn dsh_version_probe_inherits_exact_container_git_scope() {
    let (dir, work, _env) = version_test_env();
    let work = work.canonicalize().unwrap();
    let workdir = work.to_str().unwrap();
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &[]);
    for container in [false, true] {
        for boxed in [false, true] {
            let name = format!("dsh-version-scope-{container}-{boxed}");
            let record = dir.path().join(format!("{name}.git"));
            let bin = git_scope_version_stub(dir.path(), &name, &record, "9.2.2");
            let mut input = if boxed {
                dsh_hands_input(dir.path(), workdir, &["0.2.2-rc.1"])
            } else {
                seal_dsh_unboxed(json!({"workdir": workdir}), &["0.2.2-rc.1"]).1
            };
            let expected = if container {
                input[crate::hands::CONTAINER_SERVE] = json!({});
                if boxed {
                    let mut serving = SealedServing::decode(input.get(SERVING_INPUTS)).unwrap();
                    serving.dialect.stands = Some(SealedBoundary::Container);
                    input[SERVING_INPUTS] = serving.value();
                }
                format!("'commit.gpgsign'='false' 'safe.directory'='{workdir}'")
            } else {
                "'commit.gpgsign'='false'".to_string()
            };
            let ctx = launch_ctx(&bin, &seat, workdir, &input);
            let refusal = invoke_kind(AdapterKind::Dsh, &ctx, false).err().unwrap();
            assert_incompatible_refusal(&refusal, "dsh", "9.2.2", "0.2.2-rc.1");
            assert_eq!(std::fs::read_to_string(record).unwrap(), expected, "{name}");
        }
    }
}

#[test]
fn dsh_hands_and_agy_cold_probe_version_once_not_twice() {
    let (dir, work, _env) = version_test_env();
    let workdir = work.to_str().unwrap();

    // 1. agy cold with declared_root = true: must probe --version ONCE.
    let (_agy_dir, agy_work) = agy_version_workdir();
    let agy_workdir = agy_work.to_str().unwrap();
    let agy_v_log = dir.path().join("agy_cold.v");
    let agy_marker = dir.path().join("agy_cold.ran");
    let agy_bin = version_counting_stub(
        dir.path(),
        "agy-cold-once",
        Some("1.5.25"),
        &agy_v_log,
        &agy_marker,
        harness_stdout(AdapterKind::Agy),
    );
    let agy_seat = SeatArgv::parse_for(AdapterKind::Agy, &strings(&["--model", FLASH]));
    let agy_input = json!({
        "workdir": agy_workdir,
        "resume_context": {
            "declared_root_session_kind": "agy-conversation",
        },
        SERVING_INPUTS: sealed_unboxed(&["1.5.20"]),
    });
    let agy_ctx = launch_ctx(&agy_bin, &agy_seat, agy_workdir, &agy_input);
    invoke_kind(AdapterKind::Agy, &agy_ctx, false).expect("agy cold same major launches");
    assert!(agy_marker.exists(), "agy cold session must run");
    assert_eq!(
        version_call_count(&agy_v_log),
        1,
        "agy cold launch must call --version once, not twice"
    );

    // 2. dsh hands seat: compatible major, incompatible adapter major, and
    //    dsh's own exact-version hands refusal each probe --version ONCE.
    let dsh_seat = SeatArgv::parse_for(AdapterKind::Dsh, &[]);
    let run_dsh_hands = |name: &str, ver: &str, measured: &[&str]| {
        let v_log = dir.path().join(format!("{name}.v"));
        let marker = dir.path().join(format!("{name}.ran"));
        let bin = version_counting_stub(dir.path(), name, Some(ver), &v_log, &marker, "");
        let input = dsh_hands_input(dir.path(), workdir, measured);
        let ctx = launch_ctx(&bin, &dsh_seat, workdir, &input);
        let res = invoke_kind(AdapterKind::Dsh, &ctx, false);
        (res, marker.exists(), version_call_count(&v_log))
    };

    let (ok_res, ok_ran, ok_calls) = run_dsh_hands("dsh-hands-once", "0.2.2-rc.1", &["0.2.1-rc.2"]);
    assert!(
        ok_ran,
        "dsh hands compatible major must reach execution; err={:?}",
        ok_res.err()
    );
    assert_eq!(
        ok_calls, 1,
        "dsh hands launch must call --version once, not twice"
    );

    let (incompat_res, incompat_ran, incompat_calls) =
        run_dsh_hands("dsh-hands-incompat", "0.2.2-rc.1", &["1.0.0"]);
    assert!(
        matches!(
            incompat_res.err(),
            Some(DriverError::IncompatibleHarnessVersion { harness: "dsh", .. })
        ),
        "dsh hands incompatible adapter major must refuse"
    );
    assert!(!incompat_ran);
    assert_eq!(incompat_calls, 1);

    // M3: another major outside dsh's exact-version allowlist gets the shared
    // masked major-version refusal, not the allowlist diagnostic, in one probe.
    let (major_outside_res, major_outside_ran, major_outside_calls) =
        run_dsh_hands("dsh-hands-other-major", "1.0.0", &["0.2.1-rc.2"]);
    assert!(
        matches!(
            major_outside_res.err(),
            Some(DriverError::IncompatibleHarnessVersion {
                harness: "dsh",
                ref observed,
                ref measured,
            }) if observed == "1.0.0" && measured == "0.2.1-rc.2"
        ),
        "dsh hands another major must produce the shared refusal, not the allowlist refusal"
    );
    assert!(!major_outside_ran);
    assert_eq!(major_outside_calls, 1);

    // M3: same major outside the allowlist still gets dsh's exact-version refusal.
    let (exact_res, exact_ran, exact_calls) =
        run_dsh_hands("dsh-hands-exact", "0.2.9", &["0.2.1-rc.2"]);
    assert!(
        matches!(
            exact_res.err(),
            Some(DriverError::LaunchComposition(ref msg)) if msg.contains("0.2.9")
        ),
        "dsh hands exact-version refusal must stay in force for same major"
    );
    assert!(!exact_ran);
    assert_eq!(exact_calls, 1);
}

fn sealed_unboxed_resuming(shape: &str, measured_versions: &[&str]) -> Value {
    let mut isolation = sealed_isolation(SealedServers::Empty, measured_versions);
    isolation.resume = BTreeMap::from([(shape.to_string(), SealedAssessment::Measured)]);
    SealedServing {
        dialect: SealedDialect::default(),
        pins: Vec::new(),
        spec: None,
        isolation,
    }
    .value()
}

fn argv_recording_stub(
    dir: &Path,
    name: &str,
    version_output: &str,
    version_log: &Path,
    argv_log: &Path,
    stdout_body: &str,
) -> String {
    let base = version_counting_stub(
        dir,
        &format!("{name}-inner"),
        Some(version_output),
        version_log,
        &dir.join(format!("{name}.ran")),
        stdout_body,
    );
    let argv_q = shell_quote(&argv_log.to_string_lossy());
    executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\nif [ \"$1\" != \"--version\" ]; then printf '%s\\n' \"$*\" > {argv_q}; fi\nexec {} \"$@\"\n",
            shell_quote(&base),
        ),
    )
}

#[test]
fn claude_and_codex_live_resumes_probe_version_once_not_twice() {
    let _env = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();

    // 1. Claude live resume (with work-site sealed in isolation.resume):
    //    must actually rejoin (--resume session-abc-123) and probe --version ONCE.
    let claude_v_log = dir.path().join("claude_resume.v");
    let claude_argv_log = dir.path().join("claude_resume.argv");
    let claude_bin = argv_recording_stub(
        dir.path(),
        "claude-resume-once",
        "2.1.287 (Claude Code)",
        &claude_v_log,
        &claude_argv_log,
        harness_stdout(AdapterKind::Claude),
    );
    let (claude_seat, mut claude_input) = seal_claude_family(
        resume_input("work-site", "2.1.287", workdir),
        "claude",
        &["2.1.287"],
    );
    claude_input[SERVING_INPUTS] = sealed_unboxed_resuming("work-site", &["2.1.287"]);
    let claude_ctx = LaunchContext {
        session: Some("session-abc-123"),
        ..launch_ctx(&claude_bin, &claude_seat, workdir, &claude_input)
    };
    invoke_kind(AdapterKind::Claude, &claude_ctx, false).expect("claude resume launches");
    let claude_argv = std::fs::read_to_string(&claude_argv_log).unwrap();
    assert!(
        claude_argv.contains("--resume session-abc-123"),
        "claude must actually take the live-resume path, got argv: {claude_argv}"
    );
    assert_eq!(
        version_call_count(&claude_v_log),
        1,
        "claude live resume must probe --version once, not twice"
    );

    // 2. Codex live resume (with work-site sealed in isolation.resume and
    //    --sandbox workspace-write so codex_rejoin admits the rejoin):
    //    must actually rejoin (`exec resume ... thread-123`) and probe --version ONCE.
    let codex_v_log = dir.path().join("codex_resume.v");
    let codex_argv_log = dir.path().join("codex_resume.argv");
    let codex_bin = argv_recording_stub(
        dir.path(),
        "codex-resume-once",
        "codex-cli 0.164.0",
        &codex_v_log,
        &codex_argv_log,
        harness_stdout(AdapterKind::Codex),
    );
    let (_, mut codex_input) =
        seal_codex(resume_input("work-site", "0.164.0", workdir), &["0.164.0"]);
    let codex_extra = strings(&["--sandbox", "workspace-write"]);
    let mut codex_isolation = sealed_isolation(SealedServers::Empty, &["0.164.0"]);
    codex_isolation.resume =
        BTreeMap::from([("work-site".to_string(), SealedAssessment::Measured)]);
    codex_input[SERVING_INPUTS] = SealedServing {
        dialect: SealedDialect {
            sandbox: codex_extra.clone(),
            ..Default::default()
        },
        pins: Vec::new(),
        spec: None,
        isolation: codex_isolation,
    }
    .value();
    codex_input["launch_arguments"] = json!({"authored": [], "managed": codex_extra});
    codex_input["launch_record"] = record_for(
        "codex",
        &["web-search"],
        None,
        SandboxIntent::WorkspaceWrite,
        HandsIntent::None,
        vec![Segment {
            origin: Origin::Local,
            argv: codex_extra.clone(),
        }],
    );
    let codex_seat = SeatArgv::parse_for(AdapterKind::Codex, &codex_extra);
    let codex_ctx = LaunchContext {
        session: Some("thread-123"),
        ..launch_ctx(&codex_bin, &codex_seat, workdir, &codex_input)
    };
    invoke_kind(AdapterKind::Codex, &codex_ctx, false).expect("codex resume launches");
    let codex_argv = std::fs::read_to_string(&codex_argv_log).unwrap();
    assert!(
        codex_argv.contains("exec resume") && codex_argv.contains("thread-123"),
        "codex must actually take the live-resume path, got argv: {codex_argv}"
    );
    assert_eq!(
        version_call_count(&codex_v_log),
        1,
        "codex live resume must probe --version once, not twice"
    );
}

#[test]
fn refusal_masks_bound_secrets_exec_never_probes_and_cache_isolates_scopes() {
    let _env = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();

    // 1. Bound secret appearing in observed/measured version is masked.
    let secret_val = "s3cr3tval";
    let bindings = [binding("HARNESS_TOKEN", secret_val)];
    let v_log = dir.path().join("masked.v");
    let marker = dir.path().join("masked.ran");
    let bin = version_counting_stub(
        dir.path(),
        "claude-masked",
        Some("3.0.0-s3cr3tval"),
        &v_log,
        &marker,
        "",
    );
    let (seat, input) =
        seal_claude_family(json!({"workdir": workdir}), "claude", &["2.1.0-s3cr3tval"]);
    let ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
        ..launch_ctx(&bin, &seat, workdir, &input)
    };
    let err = invoke_kind(AdapterKind::Claude, &ctx, false)
        .err()
        .expect("incompatible major must refuse");
    let rendered = err.to_string();
    assert!(!rendered.contains(secret_val), "secret leaked: {rendered}");
    assert!(rendered.contains("[secret:HARNESS_TOKEN]"), "{rendered}");
    assert!(!marker.exists());

    // 2. Unsealed input (no serving_inputs) spawns no probe.
    let v_log = dir.path().join("unsealed.v");
    let marker = dir.path().join("unsealed.ran");
    let bin = version_counting_stub(
        dir.path(),
        "claude-unsealed",
        Some("9.0.0"),
        &v_log,
        &marker,
        harness_stdout(AdapterKind::Claude),
    );
    let bare_seat = SeatArgv::parse_for(AdapterKind::Claude, &[]);
    let unsealed_input = json!({"workdir": workdir});
    let ctx = launch_ctx(&bin, &bare_seat, workdir, &unsealed_input);
    invoke_kind(AdapterKind::Claude, &ctx, false).expect("unsealed launch proceeds");
    assert!(marker.exists());
    assert_eq!(version_call_count(&v_log), 0);

    // 3. Exec driver never probes --version even with measured_versions sealed.
    let exec_v_log = dir.path().join("exec.v");
    let exec_marker = dir.path().join("exec.ran");
    let exec_bin = version_counting_stub(
        dir.path(),
        "exec-stub",
        Some("9.0.0"),
        &exec_v_log,
        &exec_marker,
        "",
    );
    let exec_seat = SeatArgv::parse_for(AdapterKind::Exec, &strings(&[&exec_bin, "run"]));
    let exec_input = json!({
        "workdir": workdir,
        SERVING_INPUTS: sealed_unboxed(&["1.0.0"]),
    });
    let exec_ctx = launch_ctx("exec", &exec_seat, workdir, &exec_input);
    invoke_kind(AdapterKind::Exec, &exec_ctx, false).expect("exec launches");
    assert!(exec_marker.exists());
    assert_eq!(version_call_count(&exec_v_log), 0);

    // 4. VersionCacheGuard caches repeated probes and restores on drop.
    let cache_log = dir.path().join("cache.v");
    let cache_marker = PathBuf::from(dir.path()).join("cache.ran");
    let cache_bin = version_counting_stub(
        dir.path(),
        "cache-stub",
        Some("1.2.3"),
        &cache_log,
        &cache_marker,
        "",
    );
    let cmd = vec![cache_bin, "--version".to_string()];
    {
        let _guard = VersionCacheGuard::enter();
        assert_eq!(
            observed_version_in(&cmd, "", &[], &[]),
            Some("1.2.3".into())
        );
        assert_eq!(
            observed_version_in(&cmd, "", &[], &[]),
            Some("1.2.3".into())
        );
        assert_eq!(version_call_count(&cache_log), 1);
    }
    assert_eq!(
        observed_version_in(&cmd, "", &[], &[]),
        Some("1.2.3".into())
    );
    assert_eq!(version_call_count(&cache_log), 2);
}

fn assert_incompatible_refusal(
    err: &DriverError,
    expected_harness: &str,
    expected_observed: &str,
    expected_measured: &str,
) {
    assert!(
        matches!(
            err,
            DriverError::IncompatibleHarnessVersion {
                harness,
                observed,
                measured,
            } if *harness == expected_harness
                && observed == expected_observed
                && measured == expected_measured
        ),
        "{expected_harness}: unexpected error: {err}"
    );
}

#[test]
fn relative_override_probes_seat_workdir_binary_not_driver_cwd_for_every_harness() {
    let (_base_dir, _base_work, _env) = version_test_env();
    let driver_cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let depth = driver_cwd
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();

    let dir = tempfile::tempdir().unwrap();
    let canon_dir = dir.path().canonicalize().unwrap();
    let agy_dir = workspace_tempdir();
    let agy_canon_dir = agy_dir.path().canonicalize().unwrap();

    let cases = [
        (AdapterKind::Claude, "claude", "2.1.287", "3.0.0"),
        (AdapterKind::Lanetally, "lanetally", "2.1.287", "3.0.0"),
        (AdapterKind::Codex, "codex", "0.164.0", "1.0.0"),
        (AdapterKind::Dsh, "dsh", "0.2.1-rc.2", "1.0.0"),
        (AdapterKind::Agy, "agy", "1.5.20", "2.0.0"),
        (AdapterKind::Qoder, "qoder", "1.1.92", "2.0.0"),
        (AdapterKind::Opencode, "opencode", "2.5.1", "1.19.6"),
        (AdapterKind::Pi, "pi", "1.9.0", "2.0.0"),
    ];

    for (kind, name, compat, incompat) in cases {
        let good_dir = canon_dir.join(format!("good-{name}"));
        std::fs::create_dir_all(&good_dir).unwrap();
        let good_v_log = canon_dir.join(format!("good-{name}.v"));
        let good_marker = canon_dir.join(format!("good-{name}.ran"));
        let good_bin = version_counting_stub(
            &good_dir,
            name,
            Some(compat),
            &good_v_log,
            &good_marker,
            harness_stdout(kind),
        );
        let good_rel_from_root = Path::new(&good_bin).strip_prefix("/").unwrap();
        let rel_override = format!("{}{}", "../".repeat(depth), good_rel_from_root.display());

        // Construct a seat workdir `depth` components below `fake_root` so the
        // exact same relative override resolves to `bad_bin` (incompatible major)
        // from the seat workdir while resolving to `good_bin` (compatible major)
        // from `driver_cwd`.
        let fake_base = if kind == AdapterKind::Agy {
            &agy_canon_dir
        } else {
            &canon_dir
        };
        let fake_root = fake_base.join(format!("fake-{name}"));
        let mut seat_workdir = fake_root.clone();
        for _ in 0..depth {
            seat_workdir.push("s");
        }
        std::fs::create_dir_all(&seat_workdir).unwrap();
        let bad_bin_path = fake_root.join(good_rel_from_root);
        let bad_parent = bad_bin_path.parent().unwrap();
        std::fs::create_dir_all(bad_parent).unwrap();
        let bad_v_log = canon_dir.join(format!("bad-{name}.v"));
        let bad_marker = canon_dir.join(format!("bad-{name}.ran"));
        let _bad_bin = version_counting_stub(
            bad_parent,
            name,
            Some(incompat),
            &bad_v_log,
            &bad_marker,
            harness_stdout(kind),
        );

        let seat_wd_str = seat_workdir.to_str().unwrap();
        let (seat, input) = harness_seat_and_input(kind, seat_wd_str, &[compat]);
        let ctx = launch_ctx(&rel_override, &seat, seat_wd_str, &input);
        let err = invoke_kind(kind, &ctx, false)
            .err()
            .unwrap_or_else(|| panic!("{name}: relative seat binary of another major must refuse"));
        assert_incompatible_refusal(&err, name, incompat, compat);
        assert!(
            !bad_marker.exists(),
            "{name}: incompatible session must not spawn"
        );
        assert!(
            !good_marker.exists(),
            "{name}: driver-cwd binary must not spawn"
        );
        assert_eq!(
            version_call_count(&bad_v_log),
            1,
            "{name}: seat-workdir binary must be probed once"
        );
        assert_eq!(
            version_call_count(&good_v_log),
            0,
            "{name}: driver-cwd binary must not be probed"
        );
    }
}

struct EnvProbeCase {
    kind: AdapterKind,
    name: &'static str,
    compat: &'static str,
    incompat: &'static str,
    condition: String,
    use_binding: bool,
}

fn environment_probe_cases(op_dsh_home: &Path) -> [EnvProbeCase; 8] {
    let case = |kind, name, compat, incompat, condition, use_binding| EnvProbeCase {
        kind,
        name,
        compat,
        incompat,
        condition,
        use_binding,
    };
    [
        case(
            AdapterKind::Claude,
            "claude",
            "2.1.287",
            "3.0.0",
            "[ \"${WRAPPER_CHANNEL:-}\" = \"next-major\" ]".to_string(),
            true,
        ),
        case(
            AdapterKind::Lanetally,
            "lanetally",
            "2.1.287",
            "3.0.0",
            "[ \"${WRAPPER_CHANNEL:-}\" = \"next-major\" ]".to_string(),
            true,
        ),
        case(
            AdapterKind::Codex,
            "codex",
            "0.164.0",
            "1.0.0",
            "[ \"${WRAPPER_CHANNEL:-}\" = \"next-major\" ]".to_string(),
            true,
        ),
        case(
            AdapterKind::Qoder,
            "qoder",
            "1.1.92",
            "2.0.0",
            "[ \"${WRAPPER_CHANNEL:-}\" = \"next-major\" ]".to_string(),
            true,
        ),
        case(
            AdapterKind::Dsh,
            "dsh",
            "0.2.1-rc.2",
            "1.0.0",
            format!(
                "[ -n \"${{DSH_HOME:-}}\" ] && [ \"$DSH_HOME\" != {} ]",
                shell_quote(&op_dsh_home.to_string_lossy())
            ),
            false,
        ),
        case(
            AdapterKind::Agy,
            "agy",
            "1.5.20",
            "2.0.0",
            "[ \"${AGY_CLI_DISABLE_AUTO_UPDATE:-}\" = \"true\" ]".to_string(),
            false,
        ),
        case(
            AdapterKind::Opencode,
            "opencode",
            "2.5.1",
            "1.19.6",
            concat!(
                r#"[ -n "${OPENCODE_CONFIG_CONTENT:-}" ] && "#,
                r#"[ -r "${OPENCODE_MODELS_PATH:-}" ] && "#,
                r#"[ -z "${BROKKR_TEST_INHERITED:-}" ] && "#,
                r#"[ "${WRAPPER_CHANNEL:-}" = next-major ]"#,
            )
            .to_string(),
            true,
        ),
        case(
            AdapterKind::Pi,
            "pi",
            "1.9.0",
            "2.0.0",
            concat!(
                r#"[ "$6" = --agent-dir ] && [ "$7" = "$PI_CODING_AGENT_DIR" ] && [ -r "$7/allow-gate.js" ] && "#,
                r#"[ "${BROKKR_TEST_INHERITED:-}" = inherited ] && "#,
                r#"[ "${WRAPPER_CHANNEL:-}" = next-major ]"#,
            )
            .to_string(),
            true,
        ),
    ]
}

#[test]
fn environment_selecting_wrapper_sees_session_env_for_every_harness() {
    let (dir, work, mut env) = version_test_env();
    let (_agy_dir, agy_work) = agy_version_workdir();
    env.set("BROKKR_TEST_INHERITED", "inherited");
    std::fs::write(work.join("version-probe-workdir"), "").unwrap();
    std::fs::write(agy_work.join("version-probe-workdir"), "").unwrap();
    let cases = environment_probe_cases(&dir.path().join("dsh-home"));
    for EnvProbeCase {
        kind,
        name,
        compat,
        incompat,
        condition,
        use_binding,
    } in cases
    {
        let v_log = dir.path().join(format!("env-{name}.v"));
        let marker = dir.path().join(format!("env-{name}.ran"));
        let wrapper = executable(
            dir.path(),
            &format!("env-wrapper-{name}"),
            &format!(
                "#!/bin/sh\nset -e\n\
                 if [ \"$1\" = \"--version\" ]; then\n\
                   printf 'v\\n' >> {}\n\
                   if [ -f version-probe-workdir ] && {condition}; then printf '%s\\n' {}; else printf '%s\\n' {}; fi\n\
                   exit 0\n\
                 fi\n\
                 : > {}\n\
                 cat >/dev/null\n",
                shell_quote(&v_log.to_string_lossy()),
                shell_quote(incompat),
                shell_quote(compat),
                shell_quote(&marker.to_string_lossy()),
            ),
        );

        let workdir = if kind == AdapterKind::Agy {
            agy_work.to_str().unwrap()
        } else {
            work.to_str().unwrap()
        };
        let (seat, input) = if kind == AdapterKind::Dsh {
            seal_dsh_engine_home(json!({"workdir": workdir}), &[compat])
        } else {
            harness_seat_and_input(kind, workdir, &[compat])
        };
        let bound = if use_binding {
            vec![binding("WRAPPER_CHANNEL", "next-major")]
        } else {
            Vec::new()
        };
        let ctx = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bound),
            ..launch_ctx(&wrapper, &seat, workdir, &input)
        };
        let err = invoke_kind(kind, &ctx, false).err().unwrap_or_else(|| {
            panic!("{name}: env-selecting wrapper of another major must refuse")
        });
        assert_incompatible_refusal(&err, name, incompat, compat);
        assert!(
            !marker.exists(),
            "{name}: incompatible session must not spawn"
        );
        assert_eq!(version_call_count(&v_log), 1, "{name}: must probe once");
    }
}

#[test]
fn opencode_and_pi_pre_spawn_refusals_spawn_no_version_probe_child() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let v_log = dir.path().join("refusal.v");
    let marker = dir.path().join("refusal.ran");
    let bin = version_counting_stub(dir.path(), "refused", Some("2.0.0"), &v_log, &marker, "");
    let (seat, input) = harness_seat_and_input(AdapterKind::Opencode, workdir, &["2.5.1"]);
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    let bindings = [binding("OPENCODE_CONFIG_CONTENT", "replacement")];
    let collision = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
        ..ctx
    };
    assert!(matches!(
        invoke_kind(AdapterKind::Opencode, &collision, false),
        Err(DriverError::MaskedOpencode(words))
            if words == "opencode cannot bind the configuration variable OPENCODE_CONFIG_CONTENT"
    ));
    let (seat, mut input) = harness_seat_and_input(AdapterKind::Pi, workdir, &["1.9.0"]);
    input["hands"] = json!("boxed");
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    assert!(matches!(
        invoke_kind(AdapterKind::Pi, &ctx, false),
        Err(DriverError::Mcp(
            crate::adapters::mcp::McpRefusal::NotSealed { provider: "pi" }
        ))
    ));
    assert_eq!(version_call_count(&v_log), 0);
    assert!(!marker.exists());
}

#[test]
fn agy_and_dsh_pre_spawn_refusals_spawn_no_version_probe_child() {
    let (dir, work, _env) = version_test_env();
    let workdir = work.to_str().unwrap();

    // 1. H2: agy unconfigured-workspace refusal with measured versions sealed
    //    refuses exactly as main does and invokes the agy binary 0 times.
    let (_agy_dir, agy_base) = agy_version_workdir();
    let agy_work = agy_base.join("agy-configured-work");
    std::fs::create_dir_all(agy_work.join(".agents")).unwrap();
    std::fs::write(agy_work.join(".agents/mcp_config.json"), "{}").unwrap();
    let agy_v_log = dir.path().join("agy-h2.v");
    let agy_marker = dir.path().join("agy-h2.ran");
    let agy_bin = version_counting_stub(
        dir.path(),
        "agy-h2",
        Some("2.0.0"),
        &agy_v_log,
        &agy_marker,
        "",
    );
    let agy_wd = agy_work.to_str().unwrap();
    let (agy_seat, agy_input) = harness_seat_and_input(AdapterKind::Agy, agy_wd, &["1.5.20"]);
    let agy_ctx = launch_ctx(&agy_bin, &agy_seat, agy_wd, &agy_input);
    let agy_err = invoke_kind(AdapterKind::Agy, &agy_ctx, false)
        .err()
        .expect("configured agy workspace must refuse");
    assert!(
        matches!(agy_err, DriverError::MaskedAgy(ref msg) if msg.contains(".agents/")),
        "expected main's workspace-configured refusal, got: {agy_err}"
    );
    assert_eq!(
        version_call_count(&agy_v_log),
        0,
        "agy pre-spawn refusal must spawn no --version child"
    );
    assert!(!agy_marker.exists());

    // 2. H2: dsh FixedBinding (DSH_HOME bound) with measured versions sealed
    //    refuses before any --version child spawns.
    let dsh_v_log = dir.path().join("dsh-h2.v");
    let dsh_marker = dir.path().join("dsh-h2.ran");
    let dsh_bin = version_counting_stub(
        dir.path(),
        "dsh-h2",
        Some("1.0.0"),
        &dsh_v_log,
        &dsh_marker,
        "",
    );
    let (dsh_seat, dsh_input) = seal_dsh_engine_home(json!({"workdir": workdir}), &["0.2.1-rc.2"]);
    let fixed_binding = [binding("DSH_HOME", "elsewhere")];
    let dsh_ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(fixed_binding.into()),
        ..launch_ctx(&dsh_bin, &dsh_seat, workdir, &dsh_input)
    };
    let dsh_err = invoke_kind(AdapterKind::Dsh, &dsh_ctx, false)
        .err()
        .expect("dsh fixed binding must refuse");
    assert_eq!(
        dsh_err.to_string(),
        DshHomeError::FixedBinding("DSH_HOME".into()).to_string()
    );
    assert_eq!(
        version_call_count(&dsh_v_log),
        0,
        "dsh FixedBinding refusal must spawn no --version child"
    );
    assert!(!dsh_marker.exists());
}

#[test]
fn claude_and_codex_missing_home_refusal_spawns_no_version_probe_child() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let prepared: Vec<_> = [
        (
            AdapterKind::Claude,
            "claude",
            "2.1.287",
            TranscriptKind::ClaudeSession,
        ),
        (
            AdapterKind::Codex,
            "codex",
            "0.164.0",
            TranscriptKind::CodexThread,
        ),
    ]
    .into_iter()
    .map(|(kind, name, measured, expected_kind)| {
        let v_log = dir.path().join(format!("{name}-h2.v"));
        let marker = dir.path().join(format!("{name}-h2.ran"));
        let bin = version_counting_stub(
            dir.path(),
            &format!("{name}-h2"),
            Some("9.0.0"),
            &v_log,
            &marker,
            "",
        );
        let (seat, input) = harness_seat_and_input(kind, workdir, &[measured]);
        (kind, name, expected_kind, bin, seat, input, v_log, marker)
    })
    .collect();

    // H2: claude and codex with unset HOME/CODEX_HOME refuse via
    // Transcript::resolve before spawning any --version child.
    let results: Vec<_> = {
        let mut env = crate::env_guard::EnvGuard::lock();
        env.remove("HOME");
        env.remove("CODEX_HOME");
        prepared
            .iter()
            .map(|(kind, _, _, bin, seat, input, _, _)| {
                let ctx = launch_ctx(bin, seat, workdir, input);
                invoke_kind(*kind, &ctx, false)
            })
            .collect()
    };

    for ((_, name, expected_kind, _, _, _, v_log, marker), res) in prepared.iter().zip(results) {
        let err = res
            .err()
            .unwrap_or_else(|| panic!("{name}: missing HOME must refuse"));
        assert!(
            matches!(
                err,
                DriverError::Transcript(TranscriptRefusal::NoHome { kind: k }) if k == *expected_kind
            ),
            "{name}: expected TranscriptRefusal::NoHome, got: {err}"
        );
        assert_eq!(
            version_call_count(v_log),
            0,
            "{name}: transcript refusal must spawn no --version child"
        );
        assert!(!marker.exists());
    }
}

#[test]
fn hung_and_over_cap_version_probes_do_not_hang_launch() {
    let _env = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let stdout_file = dir.path().join("claude.stdout");
    std::fs::write(&stdout_file, harness_stdout(AdapterKind::Claude)).unwrap();

    // 1. Over-cap --version output is treated as unreadable; launch proceeds.
    let cap_marker = dir.path().join("over_cap.ran");
    let cap_bin = executable(
        dir.path(),
        "claude-over-cap",
        &format!(
            "#!/bin/sh\nset -e\n\
             if [ \"$1\" = \"--version\" ]; then\n\
               while true; do printf '3.0.0-padding-padding-padding\\n'; done\n\
             fi\n\
             : > {}\ncat >/dev/null\ncat {}\n",
            shell_quote(&cap_marker.to_string_lossy()),
            shell_quote(&stdout_file.to_string_lossy()),
        ),
    );
    let (seat, input) = harness_seat_and_input(AdapterKind::Claude, workdir, &["2.1.287"]);
    let ctx = launch_ctx(&cap_bin, &seat, workdir, &input);
    invoke_kind(AdapterKind::Claude, &ctx, false)
        .expect("over-cap --version must be treated as unreadable and launch");
    assert!(cap_marker.exists(), "session must run after over-cap probe");

    // 2. Hung --version hits the wall-clock deadline, reaps the child, and
    //    lets the launch proceed (binds mutation removing the deadline).
    let hung_pid_file = dir.path().join("hung_launch.pid");
    let hung_marker = dir.path().join("hung_launch.ran");
    let hung_bin = executable(
        dir.path(),
        "claude-hung-version",
        &format!(
            "#!/bin/sh\nset -e\n\
             if [ \"$1\" = \"--version\" ]; then\n\
               printf '%s\\n' \"$$\" > {}\n\
               sleep 30\n\
               printf '3.0.0\\n'\n\
               exit 0\n\
             fi\n\
             : > {}\ncat >/dev/null\ncat {}\n",
            shell_quote(&hung_pid_file.to_string_lossy()),
            shell_quote(&hung_marker.to_string_lossy()),
            shell_quote(&stdout_file.to_string_lossy()),
        ),
    );
    let wd_owned = workdir.to_string();
    let pid_file_owned = hung_pid_file.clone();
    let marker_owned = hung_marker.clone();
    run_bounded(
        Duration::from_secs(12),
        "launch with hung --version must not wait past the probe deadline",
        move || {
            let (seat, input) =
                harness_seat_and_input(AdapterKind::Claude, &wd_owned, &["2.1.287"]);
            let ctx = launch_ctx(&hung_bin, &seat, &wd_owned, &input);
            invoke_kind(AdapterKind::Claude, &ctx, false)
                .expect("hung --version must time out as unreadable and launch");
            assert!(marker_owned.exists(), "session must run after hung probe");
            let pid: i32 = std::fs::read_to_string(&pid_file_owned)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            assert!(
                test_kill_process(Pid::from_raw(pid).unwrap()).is_err(),
                "hung probe pid {pid} must be reaped"
            );
        },
    );
}

#[test]
fn clean_version_probe_target_observed_reads_version_and_handles_missing_binary() {
    use super::VersionProbeTarget;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = executable(
        root,
        "opencode-clean",
        "#!/bin/sh
printf 'opencode v2.5.1\n'
",
    );
    let env = BTreeMap::new();
    let target = VersionProbeTarget::Clean {
        bin: &bin,
        workdir: root,
        env: &env,
        args: &["--standalone"],
        attempt_deadline: None,
    };
    assert_eq!(target.observed(&[]).as_deref(), Some("2.5.1"));

    let missing = root.join("missing-opencode").display().to_string();
    let missing_target = VersionProbeTarget::Clean {
        bin: &missing,
        workdir: root,
        env: &env,
        args: &["--standalone"],
        attempt_deadline: None,
    };
    assert_eq!(missing_target.observed(&[]), None);
}
