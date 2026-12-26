//! Unit tests for [`AgyDriver`]: byte-identical Level 1 unboxed and Level 3
//! boxed launch argv, masked `DriverError::MaskedAgy` refusals, single-source
//! `session + probe` MCP isolation admission, and end-to-end execution through
//! `Driver::of(AdapterKind::Agy)`.

use serde_json::json;

use super::*;
use crate::adapter_data::{AdapterKind, StrictCause, TranscriptKind};
use crate::adapters::agy::tests::rejoin_launch::support::{
    enabled_assessment, owned_target_for, seed_kept,
};
use crate::adapters::agy::tests::{operator_home, sealed, FLASH, TOOL_LESS};
use crate::adapters::mcp::McpRefusal;
use crate::adapters::step::Step;
use crate::adapters::tests::binding;
use crate::adapters::LaunchTerminal;
use crate::drivers::tests::helpers::{
    argv_recorder_with_version, executable, invoke_kind, launch_ctx, read_logged_argv, shell_quote,
    strings,
};
use crate::drivers::SeatArgv;
use crate::native_controls::{SealedBoundary::Open, SERVING_INPUTS};

pub(crate) fn agy_work_env() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    crate::env_guard::EnvGuard,
) {
    let tmp = crate::adapters::agy::tests::workspace_tempdir();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let home_dir = operator_home(tmp.path());
    let mut guard = crate::env_guard::EnvGuard::lock();
    guard.set("HOME", &home_dir);
    (tmp, home_dir, work, guard)
}

#[test]
fn agy_shipped_recipe_launch_argv_is_byte_identical_unboxed() {
    let (_dir, _op_home, work, _env) = agy_work_env();
    let workdir = work.to_str().unwrap();

    let extra = strings(&[
        "--model",
        FLASH,
        "--effort",
        "high",
        "--allow",
        "command(git status)",
    ]);
    let seat = SeatArgv::parse_for(AdapterKind::Agy, &extra);
    assert_eq!(seat.model.as_deref(), Some(FLASH));
    assert_eq!(seat.effort.as_deref(), Some("high"));

    let input = json!({"workdir": workdir});
    let ctx = launch_ctx("agy", &seat, workdir, &input);
    let plan = AgyDriver.plan_launch(&ctx, false).unwrap();
    assert_eq!(
        plan.prepared.launch.command,
        strings(&[
            "agy",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--mode",
            "accept-edits",
            "--model",
            FLASH,
            "--effort",
            "high",
            "--settings",
            r#"{"permissions":{"allow":["command(git status)"]}}"#,
        ])
    );
}

#[test]
fn agy_driver_masks_bound_secrets_in_launch_errors_and_executes_clean_turn() {
    let (dir, _op_home, work, _env) = agy_work_env();
    let workdir = work.to_str().unwrap();

    // Owned env binding refusal returns DriverError::MaskedAgy.
    let home_binding = [binding("HOME", "secret-home")];
    let seat = SeatArgv::parse_for(AdapterKind::Agy, &strings(&["--model", FLASH]));
    let input = json!({"workdir": workdir, "result_path": work.join("result.json")});
    let refused_ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(home_binding.into()),
        ..launch_ctx("agy", &seat, workdir, &input)
    };
    let err = AgyDriver.plan_launch(&refused_ctx, false).err().unwrap();
    assert!(
        matches!(err, DriverError::MaskedAgy(ref msg) if msg.contains("secret named HOME")),
        "{err:?}"
    );

    // Clean end-to-end execution through Driver::of(AdapterKind::Agy).
    let rows_path = dir.path().join("rows.jsonl");
    std::fs::write(&rows_path, TOOL_LESS).unwrap();
    let bin = executable(
        dir.path(),
        "agy",
        &format!(
            "#!/bin/sh\ncat >/dev/null\ncat {}\n",
            shell_quote(&rows_path.to_string_lossy())
        ),
    );
    let ok_ctx = LaunchContext {
        bin: &bin,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        ..refused_ctx
    };
    let (invocation, _) = invoke_kind(AdapterKind::Agy, &ok_ctx, false).unwrap();
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.refusal, None);
    assert_eq!(AgyDriver.transcript_kind(), TranscriptKind::None);
}

#[test]
fn agy_driver_execute_masks_bound_secrets_in_turn_error_text() {
    let dir = crate::adapters::agy::tests::workspace_tempdir();
    let op_home = operator_home(dir.path());
    // Put the bound secret in the workdir path and plant `.agents/hooks.json`:
    // `plan_launch` succeeds, then `AgyDriver::execute` -> `agy::invoke_prepared`
    // -> `home::unconfigured` returns `Ended::Launch(Configured(path))` carrying
    // the raw secret, which ONLY `drivers/agy.rs` (`agy::rendered`) masks.
    let work = dir.path().join("work-agy-turn-secret-99");
    let planted = work.join(".agents/hooks.json");
    std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
    std::fs::write(&planted, b"{}").unwrap();
    let workdir = work.to_str().unwrap();
    let mut env = crate::env_guard::EnvGuard::lock();
    env.set("HOME", &op_home);

    let secret = [binding("AGY_TURN_SECRET", "agy-turn-secret-99")];
    let seat = SeatArgv::parse_for(AdapterKind::Agy, &strings(&["--model", FLASH]));
    let input = json!({"workdir": workdir, "result_path": work.join("result.json")});
    let ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(secret.into()),
        ..launch_ctx("agy", &seat, workdir, &input)
    };
    let err = invoke_kind(AdapterKind::Agy, &ctx, false)
        .err()
        .expect("configured workdir during execute must return masked turn error");
    assert!(
        matches!(
            err,
            DriverError::MaskedAgy(ref msg)
                if msg.contains("[secret:AGY_TURN_SECRET]")
                    && !msg.contains("agy-turn-secret-99")
        ),
        "{err:?}"
    );
}

fn restorable_probe_input(
    work: &std::path::Path,
    op_home: &std::path::Path,
    session_uuid: &str,
) -> serde_json::Value {
    let mut serving = sealed(Open, "empty", json!("measured"), "lifted");
    serving["isolation"]["replacement"] = json!("unmeasured");
    serving["isolation"]["resume"] =
        json!({ crate::adapter_data::AGY_REJOIN_STANDINGS[0].1: "measured" });
    json!({
        "workdir": work.to_str().unwrap(),
        "result_path": work.join("result.json"),
        "boundary": "not applicable",
        "hands": "none",
        "resume_context": {
            "assessment": enabled_assessment("1.5.18", "not applicable", "none"),
            "declared_transcript_kind": "agy-conversation",
            "declared_root_session_kind": "agy-conversation",
            "originating_harness_version": "1.5.18",
            "owned_target": owned_target_for(op_home, session_uuid),
        },
        SERVING_INPUTS: serving,
    })
}

fn assert_unmeasured_agy_refusal(err: DriverError, shape: &str) {
    let expected = McpRefusal::Strict(StrictCause::Unmeasured {
        provider: "agy".into(),
        shape: shape.into(),
    })
    .at_launch();
    assert!(
        matches!(err, DriverError::MaskedAgy(ref msg) if msg == &expected),
        "expected MaskedAgy({expected:?}), got {err:?}"
    );
}

#[test]
fn agy_driver_session_with_probe_admits_and_runs_cold_consistently() {
    // Matches `TOOL_LESS`'s conversation_id so a buggy `execute` that drops
    // `probe = true` genuinely restores and rejoins `--conversation` instead
    // of falling back cold via an empty resume fixture.
    const SESSION_UUID: &str = "6bed7c60-9c64-42d8-82af-68e59c71cd32";
    let (dir, op_home, work, _env) = agy_work_env();
    let workdir = work.to_str().unwrap();

    seed_kept(
        &op_home,
        SESSION_UUID,
        b"db-turn-1",
        &[("note.txt", b"brain-turn-1")],
    );

    let argv_log = dir.path().join("argv.log");
    let bin = argv_recorder_with_version(
        dir.path(),
        "agy-probe",
        Some("1.5.18"),
        &argv_log,
        TOOL_LESS,
    );
    let seat = SeatArgv::parse_for(AdapterKind::Agy, &strings(&["--model", FLASH]));

    // Corner 1: cold = Measured, replacement = Unmeasured, resume = Measured,
    // with a fully restorable kept conversation, session = Some(uuid), and
    // probe = true. Because a probe runs cold, `plan_launch` must admit `cold`
    // (not refuse `replacement`) AND `execute` must stay cold without
    // `--conversation`, without probing `--version`, and without emitting a
    // resume/decline row.
    let cold_ok_input = restorable_probe_input(&work, &op_home, SESSION_UUID);
    let cold_ok_ctx = LaunchContext {
        session: Some(SESSION_UUID),
        ..launch_ctx(&bin, &seat, workdir, &cold_ok_input)
    };
    let (invocation, emitted) = invoke_kind(AdapterKind::Agy, &cold_ok_ctx, true)
        .expect("probe with measured cold and unmeasured replacement must be admitted cold");
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.launch, LaunchTerminal::Cold);
    let logged_argv = read_logged_argv(&argv_log);
    assert!(
        !logged_argv.iter().any(|arg| arg == "--conversation"),
        "probe must launch cold without --conversation, got: {logged_argv:?}"
    );
    assert!(
        !emitted
            .iter()
            .any(|(step, _)| *step == Step::HarnessStarted),
        "probe must not publish a resume or decline HarnessStarted row, got: {emitted:?}"
    );

    // Contrast: the same `cold = Measured, replacement = Unmeasured` input with
    // `probe = false` genuinely offers a rejoin and refuses `replacement`.
    let non_probe_err = invoke_kind(AdapterKind::Agy, &cold_ok_ctx, false)
        .err()
        .expect("non-probe rejoin with unmeasured replacement must refuse");
    assert_unmeasured_agy_refusal(non_probe_err, "replacement");

    // Corner 2: cold = Unmeasured, replacement = Measured with session = Some(uuid)
    // and probe = true. Must refuse `Strict(Unmeasured agy 'cold')` before any
    // provider work (never admit `replacement` and then launch `cold`).
    let refused_marker = dir.path().join("must-not-run");
    let refused_bin = executable(
        dir.path(),
        "agy-refused",
        &format!(
            "#!/bin/sh\ntouch {}\nexit 0\n",
            shell_quote(&refused_marker.to_string_lossy())
        ),
    );
    let mut cold_unmeasured_serving = sealed(Open, "empty", json!("unmeasured"), "lifted");
    cold_unmeasured_serving["isolation"]["replacement"] = json!("measured");
    let cold_unmeasured_input = json!({
        "workdir": workdir,
        "result_path": work.join("result.json"),
        SERVING_INPUTS: cold_unmeasured_serving,
    });
    let cold_unmeasured_ctx = LaunchContext {
        session: Some(SESSION_UUID),
        ..launch_ctx(&refused_bin, &seat, workdir, &cold_unmeasured_input)
    };
    let err = invoke_kind(AdapterKind::Agy, &cold_unmeasured_ctx, true)
        .err()
        .expect("probe with unmeasured cold must refuse before spawning");
    assert_unmeasured_agy_refusal(err, "cold");
    assert!(
        !refused_marker.exists(),
        "provider binary must not execute when cold MCP isolation is unmeasured"
    );
}
