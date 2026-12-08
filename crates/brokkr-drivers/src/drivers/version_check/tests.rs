//! Tests for pre-launch harness major-version enforcement and single-probe
//! caching across every built-in model harness (#1240).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::adapter_data::AdapterKind;
use crate::adapters::agy::tests::FLASH;
use crate::adapters::spawn::{observed_version_in, VersionCacheGuard};
use crate::adapters::tests::binding;
use crate::drivers::agy::tests::agy_work_env;
use crate::drivers::claude::seal_claude_unboxed_launch;
use crate::drivers::tests::helpers::{
    executable, invoke_kind, launch_ctx, resume_input, shell_quote, strings,
};
use crate::drivers::{DriverError, LaunchContext, SeatArgv};
use crate::hands::{HandsSpec, Sealed, SEALED_REACH};
use crate::native_controls::{
    AllowIntent, Application, Expected, HandsIntent, Identity, LaunchRecord, LocalExpectation,
    NativeExpectation, SandboxIntent, SealedAssessment, SealedBoundary, SealedDialect, SealedFence,
    SealedIsolation, SealedServers, SealedServing, TemplateExpectation, ARTIFACT_ROOT, ROLE_TEXT,
    SERVING_INPUTS,
};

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

fn empty_record(provider: &str, denied: &[&str], hands: HandsIntent) -> Value {
    let identity = Identity {
        provider: provider.into(),
        harness: provider.into(),
        model: None,
    };
    let native = NativeExpectation::Known {
        held: Vec::new(),
        denied: strings(denied),
    };
    let local = LocalExpectation {
        allow: AllowIntent::Unspecified,
        sandbox: SandboxIntent::Unspecified,
        application: Application::Unrestricted,
    };
    LaunchRecord {
        segments: Vec::new(),
        expected: Expected {
            identity,
            native,
            local,
            hands,
            template: TemplateExpectation::None,
        },
    }
    .value()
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
        AdapterKind::Exec => "",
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

fn seal_dsh_unboxed(mut input: Value, measured_versions: &[&str]) -> (SeatArgv, Value) {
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
    input["launch_arguments"] = json!({"authored": [], "managed": []});
    input["launch_record"] = empty_record("dsh", &["web-search", "web-fetch"], HandsIntent::None);
    input[ROLE_TEXT] = json!("");
    input[SERVING_INPUTS] = sealed_unboxed(measured_versions);
    (SeatArgv::parse_for(AdapterKind::Dsh, &[]), input)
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
        AdapterKind::Exec => unreachable!("exec is tested separately"),
    }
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
    let (seat, input) = harness_seat_and_input(case.kind, workdir, case.measured);
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    invoke_kind(case.kind, &ctx, case.probe)
        .unwrap_or_else(|e| panic!("{label}: must launch, got {e}"));
    assert!(marker.exists(), "{label}: session must run");
    assert_eq!(
        version_call_count(&v_log),
        case.expected_version_calls,
        "{label}"
    );
}

fn version_test_env() -> (tempfile::TempDir, PathBuf, crate::env_guard::EnvGuard) {
    let (dir, _op_home, work, mut env) = agy_work_env();
    let dsh_home = dir.path().join("dsh-home");
    std::fs::create_dir(&dsh_home).unwrap();
    env.set("DSH_HOME", &dsh_home);
    (dir, work, env)
}

#[test]
fn every_harness_enforces_major_version_and_respects_probe_and_unmeasured_plans() {
    let (dir, work, _env) = version_test_env();
    let workdir = work.to_str().unwrap();

    let kinds = [
        (AdapterKind::Claude, "claude"),
        (AdapterKind::Lanetally, "lanetally"),
        (AdapterKind::Codex, "codex"),
        (AdapterKind::Dsh, "dsh"),
        (AdapterKind::Agy, "agy"),
        (AdapterKind::Qoder, "qoder"),
    ];

    for (kind, harness_name) in kinds {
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
        match &err {
            DriverError::IncompatibleHarnessVersion {
                harness,
                observed,
                measured,
            } => {
                assert_eq!(*harness, harness_name);
                assert_eq!(observed, "3.0.0");
                assert_eq!(measured, "2.1.287, 2.1.308");
            }
            other => panic!("{harness_name}: expected IncompatibleHarnessVersion, got {other:?}"),
        }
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
    input[SERVING_INPUTS] = SealedServing {
        dialect: SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..Default::default()
        },
        pins: Vec::new(),
        spec: Some(HandsSpec::default()),
        isolation: sealed_isolation(SealedServers::Hands, measured_versions),
    }
    .value();
    input
}

#[test]
fn dsh_hands_and_agy_cold_probe_version_once_not_twice() {
    let (dir, work, _env) = version_test_env();
    let workdir = work.to_str().unwrap();

    // 1. agy cold with declared_root = true: must probe --version ONCE.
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
        "workdir": workdir,
        "root_session_kind": "agy-conversation",
        SERVING_INPUTS: sealed_unboxed(&["1.5.20"]),
    });
    let agy_ctx = launch_ctx(&agy_bin, &agy_seat, workdir, &agy_input);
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

    let (exact_res, exact_ran, exact_calls) =
        run_dsh_hands("dsh-hands-exact", "0.2.9", &["0.2.1-rc.2"]);
    assert!(
        matches!(
            exact_res.err(),
            Some(DriverError::LaunchComposition(ref msg)) if msg.contains("0.2.9")
        ),
        "dsh hands exact-version refusal must stay in force"
    );
    assert!(!exact_ran);
    assert_eq!(exact_calls, 1);
}

#[test]
fn claude_and_codex_live_resumes_probe_version_once_not_twice() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();

    // Claude and Codex live resumes each probe --version ONCE.
    let claude_v_log = dir.path().join("claude_resume.v");
    let claude_marker = dir.path().join("claude_resume.ran");
    let claude_bin = version_counting_stub(
        dir.path(),
        "claude-resume-once",
        Some("2.1.287 (Claude Code)"),
        &claude_v_log,
        &claude_marker,
        harness_stdout(AdapterKind::Claude),
    );
    let (claude_seat, claude_input) = seal_claude_family(
        resume_input("work-site", "2.1.287", workdir),
        "claude",
        &["2.1.287"],
    );
    let claude_ctx = LaunchContext {
        session: Some("session-abc-123"),
        ..launch_ctx(&claude_bin, &claude_seat, workdir, &claude_input)
    };
    invoke_kind(AdapterKind::Claude, &claude_ctx, false).expect("claude resume launches");
    assert!(claude_marker.exists());
    assert_eq!(version_call_count(&claude_v_log), 1);

    let codex_v_log = dir.path().join("codex_resume.v");
    let codex_marker = dir.path().join("codex_resume.ran");
    let codex_bin = version_counting_stub(
        dir.path(),
        "codex-resume-once",
        Some("codex-cli 0.164.0"),
        &codex_v_log,
        &codex_marker,
        harness_stdout(AdapterKind::Codex),
    );
    let (codex_seat, codex_input) =
        seal_codex(resume_input("work-site", "0.164.0", workdir), &["0.164.0"]);
    let codex_ctx = LaunchContext {
        session: Some("thread-123"),
        ..launch_ctx(&codex_bin, &codex_seat, workdir, &codex_input)
    };
    invoke_kind(AdapterKind::Codex, &codex_ctx, false).expect("codex resume launches");
    assert!(codex_marker.exists());
    assert_eq!(version_call_count(&codex_v_log), 1);
}

#[test]
fn refusal_masks_bound_secrets_exec_never_probes_and_cache_isolates_scopes() {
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
        bindings: &bindings,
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
        assert_eq!(observed_version_in(&cmd, "", &[]), Some("1.2.3".into()));
        assert_eq!(observed_version_in(&cmd, "", &[]), Some("1.2.3".into()));
        assert_eq!(version_call_count(&cache_log), 1);
    }
    assert_eq!(observed_version_in(&cmd, "", &[]), Some("1.2.3".into()));
    assert_eq!(version_call_count(&cache_log), 2);
}
