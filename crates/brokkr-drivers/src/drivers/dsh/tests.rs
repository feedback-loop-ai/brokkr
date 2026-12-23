//! Unit tests for [`DshDriver`]: byte-identical shipped-recipe argv, `SeatArgv`
//! slot-residual parity, removal-control invariants, and `HarnessDriver`
//! contract.

use serde_json::json;

use super::*;
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::{dsh_pin::DshPinRefusal, parse_dsh_model};
use crate::drivers::tests::helpers::{executable, strings};
use crate::drivers::{Driver, DriverRun, PromptStageError};
use crate::RefusalClass;

#[test]
fn dsh_shipped_recipe_launch_argv_is_byte_identical_cold_stream_and_rejoin() {
    let extra = strings(&["--model", "dashscope/qwen3.8-max", "--effort", "high"]);
    let input = json!({});
    let cold = dsh_cold_command("dsh", &extra, "/w", "/tmp/seat.yml", "prompt", &input).unwrap();
    assert_eq!(
        cold,
        strings(&[
            "dsh",
            "--profile",
            "headless",
            "--patch",
            "/tmp/seat.yml",
            "prompt",
        ])
    );
    assert_eq!(
        dsh_command(
            "dsh",
            "/tmp/seat.yml",
            Some(crate::adapter_data::DshStreamMode::LegacyPlugin),
            None
        ),
        strings(&[
            "dsh",
            "--profile",
            "headless",
            "--patch",
            "/tmp/seat.yml",
            "--output-format",
            "stream-json",
            "--new",
        ])
    );
    assert_eq!(
        dsh_command(
            "dsh",
            "/tmp/seat.yml",
            Some(crate::adapter_data::DshStreamMode::LegacyPlugin),
            Some("session-123")
        ),
        strings(&[
            "dsh",
            "--profile",
            "headless",
            "--patch",
            "/tmp/seat.yml",
            "--output-format",
            "stream-json",
            "--session",
            "session-123",
        ])
    );
}

/// Removal-control test for the omitted `value.starts_with('-')` guard in
/// [`refuse_dsh_slot`] (decision 0071 ruling 9).
#[test]
fn dsh_boundaries_refuse_flag_shaped_values_before_residuals() {
    assert_eq!(
        dsh_input_boundaries(&strings(&["--model", "-bad"])).unwrap_err(),
        "dsh driver: --model needs a model id after it"
    );
    assert_eq!(
        dsh_input_boundaries(&strings(&["--model", "a", "--model", "--effort", "high"]))
            .unwrap_err(),
        "dsh driver: --model needs a model id after it"
    );
    assert_eq!(
        dsh_input_boundaries(&strings(&["--patch", "--model", "a"])).unwrap_err(),
        "dsh driver: --patch needs an overlay path after it"
    );
    assert_eq!(
        dsh_input_boundaries(&strings(&["--effort", "--model", "a"])).unwrap_err(),
        "dsh driver: --effort needs a level after it"
    );
}

/// Removal-control test for the omitted `already_seen` guard in
/// [`refuse_dsh_slot`] (decision 0071 ruling 9).
#[test]
fn seat_argv_consumes_first_valid_dsh_model_and_patch() {
    let single = SeatArgv::parse_for(
        AdapterKind::Dsh,
        &strings(&["--model", "deepseek-chat", "--patch", "route.yml"]),
    );
    assert_eq!(single.model.as_deref(), Some("deepseek-chat"));
    assert_eq!(single.patch.as_deref(), Some("route.yml"));
    assert!(single.passthrough.is_empty());

    let doubled = SeatArgv::parse_for(
        AdapterKind::Dsh,
        &strings(&[
            "--model", "a", "--model", "b", "--patch", "one.yml", "--patch", "two.yml",
        ]),
    );
    assert_eq!(doubled.model.as_deref(), Some("a"));
    assert_eq!(doubled.patch.as_deref(), Some("one.yml"));
    assert_eq!(
        doubled.passthrough,
        strings(&["--model", "b", "--patch", "two.yml"])
    );
}

#[test]
fn dsh_argv_refuses_malformed_doubled_joined_and_residual_slots_identically() {
    let input = json!({});
    let err = |parts: &[&str]| dsh_argv(&strings(parts), &input, false).err().unwrap();
    assert_eq!(
        err(&["--model"]),
        "dsh driver: --model needs a model id after it"
    );
    assert_eq!(
        err(&["--model", ""]),
        "dsh driver: --model needs a model id after it"
    );
    assert_eq!(
        err(&["--model=deepseek-chat"]),
        "dsh driver: --model needs a model id after it"
    );
    assert_eq!(
        err(&["--model", "a", "--model", "b"]),
        "dsh driver: --model given twice"
    );
    assert_eq!(
        err(&["--patch"]),
        "dsh driver: --patch needs an overlay path after it"
    );
    assert_eq!(
        err(&["--patch", ""]),
        "dsh driver: --patch needs an overlay path after it"
    );
    assert_eq!(
        err(&["--patch=route.yml"]),
        "dsh driver: only the one separate `--patch <overlay>` spelling is admitted"
    );
    assert_eq!(
        err(&["--patch", "a.yml", "--patch", "b.yml"]),
        "dsh driver: --patch given twice"
    );
    assert!(err(&["--effort", "high"]).contains("`--effort` needs a `--model` beside it"));
    assert!(err(&["--session", "s1"]).contains("session or restriction control"));
}

#[test]
fn dsh_driver_executes_and_names_pinned_route_on_nonzero_exit() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let bin = executable(
        dir.path(),
        "dsh",
        "#!/bin/sh\necho 'dsh: boom' >&2\nexit 2\n",
    );
    let mut env = crate::env_guard::EnvGuard::lock();
    env.set("DSH_HOME", dir.path());
    let extra = strings(&["--model", "dashscope/qwen3.8-max"]);
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &extra);
    let input = json!({"workdir": workdir});
    let ctx = LaunchContext {
        bin: &bin,
        seat: &seat,
        prompt: "hi",
        workdir,
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    };
    let mut probe = ProbeAnswer::new(false);
    let mut emit = |_: &crate::adapters::step::Emitted| {};
    let mut stage = |_: &str| Err(PromptStageError::Create(std::io::Error::other("unused")));
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    let invocation = Driver::of(AdapterKind::Dsh).invoke(&ctx, &mut run).unwrap();
    assert_eq!(invocation.exit_code, 2);
    assert!(
        invocation.stderr.contains(
            "dsh exited 2 with the pinned model dashscope/qwen3.8-max on route dashscope"
        ),
        "{}",
        invocation.stderr
    );

    let answer = json!({"type": "assistant/message"});
    assert!(DshDriver.is_probe_answer(&Row::new(&answer, &[])));
    let refusal = json!({
        "type": "turn/end",
        "data": {"reason": {"kind": "error", "error": {"status": 429, "code": "QUOTA"}}}
    });
    assert_eq!(
        DshDriver
            .classify_refusal(&Row::new(&refusal, &[]))
            .map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );
    assert_eq!(DshDriver.transcript_kind(), TranscriptKind::DshSession);

    // Exercise DshDriver::execute on a stream-json launch (covers the stream
    // observation path through DshDriver::execute).
    let stream_bin = executable(
        dir.path(),
        "dsh-stream",
        "#!/bin/sh\nprintf '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"session-1\"}\n'\nexit 0\n",
    );
    let stream_seat = SeatArgv::parse_for(AdapterKind::Dsh, &[]);
    let stream_ctx = LaunchContext {
        bin: &stream_bin,
        seat: &stream_seat,
        prompt: "hi",
        workdir,
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    };
    let mut plan = DshDriver.plan_launch(&stream_ctx, false).unwrap();
    plan.launch.stream_mode = Some(crate::adapter_data::DshStreamMode::LegacyPlugin);
    let mut stream_probe = ProbeAnswer::new(false);
    let mut stream_emit = |_: &crate::adapters::step::Emitted| {};
    let mut stream_stage = |_: &str| Err(PromptStageError::Create(std::io::Error::other("unused")));
    let mut stream_run = DriverRun::new(&mut stream_probe, &mut stream_emit, &mut stream_stage);
    let stream_inv = DshDriver
        .execute(plan, &stream_ctx, &mut stream_run)
        .unwrap();
    assert_eq!(stream_inv.exit_code, 0);
}

#[test]
fn the_dsh_model_and_patch_splitters_refuse_their_malformed_shapes() {
    // The marker rides every rejected value: each splitter's diagnostic is
    // its own fixed field and never the value it refused (AS3; task 8.10).
    const MARK: &str = "zzz-4be20d-splitter";
    let refused_argv = |argv: &[&str]| {
        let owned = strings(argv);
        let error = dsh_argv(&owned, &json!({}), false)
            .err()
            .expect("malformed dsh argv must refuse");
        assert!(!error.contains(MARK), "{argv:?}: {MARK} echoed in {error}");
        error
    };
    let joined_model = format!("--model={MARK}");
    let joined_patch = format!("--patch={MARK}.yml");
    let flag_value = format!("-{MARK}");
    let patch_value = format!("{MARK}.yml");

    // `--model` needs a non-empty, non-flag id, once, in its separate form.
    let model_arity = "dsh driver: --model needs a model id after it";
    assert_eq!(refused_argv(&["--model", ""]), model_arity);
    assert_eq!(refused_argv(&["--model"]), model_arity);
    assert_eq!(refused_argv(&["--model", &flag_value]), model_arity);
    assert_eq!(refused_argv(&[&joined_model]), model_arity);
    assert_eq!(
        refused_argv(&["--model", "a", "--model", MARK]),
        "dsh driver: --model given twice"
    );

    // `--patch` needs a non-empty, non-flag value, once, in its separate
    // form: a single-dash spelling is as flag-shaped as a double-dash one.
    let patch_arity = "dsh driver: --patch needs an overlay path after it";
    let patch_spelling =
        "dsh driver: only the one separate `--patch <overlay>` spelling is admitted";
    assert_eq!(refused_argv(&["--patch", ""]), patch_arity);
    assert_eq!(refused_argv(&["--patch"]), patch_arity);
    assert_eq!(refused_argv(&["--patch", "--x"]), patch_arity);
    assert_eq!(refused_argv(&["--patch", &flag_value]), patch_arity);
    assert_eq!(
        refused_argv(&["--patch", "a.yml", "--patch", &patch_value]),
        "dsh driver: --patch given twice"
    );
    assert_eq!(refused_argv(&[&joined_patch]), patch_spelling);
    assert_eq!(refused_argv(&["--patchy", &patch_value]), patch_spelling);

    // A malformed id names the field, not the id.
    let error = parse_dsh_model(&format!("{MARK} bad"))
        .err()
        .expect("a malformed id must refuse");
    assert_eq!(error, DshPinRefusal::InvalidModel);
    assert!(
        !error.to_string().contains(MARK),
        "{MARK} echoed in {error}"
    );

    // The admitted shapes pass the other arguments through verbatim.
    let parsed_model = SeatArgv::parse_for(AdapterKind::Dsh, &strings(&["--model", "p/m", "--x"]));
    assert_eq!(parsed_model.model.as_deref(), Some("p/m"));
    assert_eq!(parsed_model.passthrough, strings(&["--x"]));
    let parsed_patch = SeatArgv::parse_for(AdapterKind::Dsh, &strings(&["--patch", "a.yml", "b"]));
    assert_eq!(parsed_patch.patch.as_deref(), Some("a.yml"));
    assert_eq!(parsed_patch.passthrough, strings(&["b"]));
}
