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
            DSH_STDIN_PROMPT,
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
    let ctx = dsh_test_ctx(&bin, &seat, "hi", workdir, &input);
    let invocation = run_dsh_invoke(&ctx, false).unwrap();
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
    let stream_ctx = dsh_test_ctx(&stream_bin, &stream_seat, "hi", workdir, &input);
    let mut plan = DshDriver.plan_launch(&stream_ctx, false).unwrap();
    plan.launch.stream_mode = Some(crate::adapter_data::DshStreamMode::LegacyPlugin);
    let stream_inv = run_dsh_execute(plan, &stream_ctx).unwrap();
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

#[test]
fn dsh_prompt_delivery_selects_stdin_except_legacy_plugin_and_refuses_legacy_over_limit() {
    use crate::adapter_data::{DshRejoinStanding, DshStreamMode};

    let huge = "p".repeat(DSH_MAX_ARG_STRLEN + 65_536);
    for stream in [
        None,
        Some(DshStreamMode::NativeJson(DshRejoinStanding::HeadlessWork)),
        Some(DshStreamMode::NativeJson(
            DshRejoinStanding::HeadlessBoxedNamespace,
        )),
    ] {
        assert!(dsh_uses_stdin_prompt(stream), "{stream:?}");
        assert_eq!(dsh_argv_prompt(stream, &huge), Ok(DSH_STDIN_PROMPT));
        assert_eq!(dsh_stdin_prompt(stream, &huge), Some(huge.as_str()));
    }

    let legacy = Some(DshStreamMode::LegacyPlugin);
    assert!(!dsh_uses_stdin_prompt(legacy));
    let fits = "a".repeat(DSH_MAX_ARG_STRLEN - 1);
    assert_eq!(dsh_argv_prompt(legacy, &fits), Ok(fits.as_str()));
    assert_eq!(dsh_stdin_prompt(legacy, &fits), None);

    let at_limit = "b".repeat(DSH_MAX_ARG_STRLEN);
    let err = dsh_argv_prompt(legacy, &at_limit).unwrap_err();
    assert_eq!(
        err,
        DshPromptTooLarge {
            bytes: DSH_MAX_ARG_STRLEN,
            limit: DSH_MAX_ARG_STRLEN,
        }
    );
    assert_eq!(
        err.to_string(),
        format!(
            "dsh driver: prompt is {DSH_MAX_ARG_STRLEN} bytes, reaching or exceeding the \
             {DSH_MAX_ARG_STRLEN}-byte per-argument limit (MAX_ARG_STRLEN) on the legacy \
             plugin route, which reads its prompt only from argv"
        )
    );
    assert_eq!(DriverError::from(err).to_string(), err.to_string());
}

fn dsh_test_ctx<'a>(
    bin: &'a str,
    seat: &'a SeatArgv,
    prompt: &'a str,
    workdir: &'a str,
    input: &'a serde_json::Value,
) -> LaunchContext<'a> {
    LaunchContext {
        services: crate::DriverServices::default(),
        bin,
        seat,
        prompt,
        workdir,
        input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    }
}

fn run_dsh_invoke(
    ctx: &LaunchContext<'_>,
    probe_requested: bool,
) -> Result<crate::adapters::Invocation, DriverError> {
    let mut probe = ProbeAnswer::new(probe_requested);
    let mut emit = |_: &crate::adapters::step::Emitted| {};
    let mut stage = |_: &str| Err(PromptStageError::Create(std::io::Error::other("unused")));
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    Driver::of(AdapterKind::Dsh).invoke(ctx, &mut run)
}

fn run_dsh_execute(
    plan: DshPlan,
    ctx: &LaunchContext<'_>,
) -> Result<crate::adapters::Invocation, DriverError> {
    let mut probe = ProbeAnswer::new(false);
    let mut emit = |_: &crate::adapters::step::Emitted| {};
    let mut stage = |_: &str| Err(PromptStageError::Create(std::io::Error::other("unused")));
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    DshDriver.execute(plan, ctx, &mut run)
}

#[test]
fn dsh_legacy_plugin_plan_refuses_oversized_prompt_with_typed_error() {
    let (_env, dir) = dsh_temp_home();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"workdir": workdir});
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &[]);
    let prompt = "z".repeat(DSH_MAX_ARG_STRLEN);
    let ctx = dsh_test_ctx("/nonexistent/dsh", &seat, &prompt, workdir, &input);
    let mut launch = dsh_launch_for_driver(&ctx, false).unwrap();
    launch.stream_mode = Some(DshStreamMode::LegacyPlugin);
    let checked_err =
        dsh_launch_command("/nonexistent/dsh", &launch, &[], &prompt, workdir, &input).unwrap_err();
    let err = plan_dsh_command(launch, &ctx)
        .err()
        .expect("oversized legacy-plugin prompt must refuse at plan time");
    assert_eq!(checked_err, err.to_string());
    assert!(
        matches!(
            err,
            DriverError::DshPromptTooLarge(DshPromptTooLarge {
                bytes,
                limit,
            }) if bytes == DSH_MAX_ARG_STRLEN && limit == DSH_MAX_ARG_STRLEN
        ),
        "unexpected error: {err}"
    );

    // Also exercise the non-stdin (LegacyPlugin) spawn-failure arm and helper refusal.
    let mut missing = dsh_launch_for_driver(&ctx, false).unwrap();
    missing.stream_mode = Some(DshStreamMode::LegacyPlugin);
    let spawn_err = invoke_dsh_launch_observed(
        missing,
        DshCommand::argv_only(vec!["/nonexistent/dsh".into()]),
        &[],
        &mut ProbeAnswer::new(false),
        &mut |_| {},
        |_| panic!("missing binary cannot reach wait"),
        &mut |_| {},
    )
    .err()
    .expect("missing legacy-plugin binary must fail spawn");
    assert!(
        spawn_err.starts_with("could not invoke the agent CLI: "),
        "{spawn_err}"
    );
}

fn dsh_temp_home() -> (crate::env_guard::EnvGuard, tempfile::TempDir) {
    let mut env = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    env.set("DSH_HOME", dir.path());
    (env, dir)
}

#[cfg(unix)]
#[test]
fn dsh_cold_and_native_json_deliver_over_128kib_prompt_on_stdin_without_e2big_or_deadlock() {
    use crate::adapter_data::DshRejoinStanding;

    let (_env, dir) = dsh_temp_home();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"workdir": workdir});
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &[]);

    // 192 KiB prompt — strictly above Linux's 128 KiB MAX_ARG_STRLEN limit,
    // so passing it on argv fails immediately with E2BIG (os error 7).
    let huge_prompt = format!("HEAD-{}TAIL", "x".repeat(DSH_MAX_ARG_STRLEN + 65_536));

    // 1. Cold headless route (stream_mode: None).
    let cold_stdin = dir.path().join("cold.stdin");
    let cold_bin = executable(
        dir.path(),
        "dsh-cold-stdin",
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             [ \"$#\" -eq 5 ]\n\
             [ \"$5\" = '-' ]\n\
             cat > '{stdin}'\n\
             root=$(awk -F\"'\" '/^    root: /{{print $2}}' \"$4\")\n\
             d=\"$root/--w--/s1\"; mkdir -p \"$d\"\n\
             printf '{{\"type\":\"session\",\"version\":4,\"id\":\"session-1\"}}\\n' > \"$d/session.v4.jsonl\"\n\
             printf '{{\"type\":\"assistant/message\",\"seq\":1,\"data\":{{\"turn\":1,\"step\":1}}}}\\n' >> \"$d/session.v4.jsonl\"\n",
            stdin = cold_stdin.display(),
        ),
    );
    let cold_ctx = dsh_test_ctx(&cold_bin, &seat, &huge_prompt, workdir, &input);
    let cold_inv =
        run_dsh_invoke(&cold_ctx, false).expect("192 KiB cold DSH prompt must succeed on stdin");
    assert_eq!(cold_inv.exit_code, 0);
    assert_eq!(std::fs::read_to_string(&cold_stdin).unwrap(), huge_prompt);

    // 2. NativeJson (--json) route: emit >128 KiB of stdout BEFORE reading the
    //    192 KiB stdin so any synchronous stdin write would deadlock on pipe buffers.
    let stream_stdin = dir.path().join("stream.stdin");
    let stream_bin = executable(
        dir.path(),
        "dsh-native-stdin",
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             last=\"\"\n\
             for a in \"$@\"; do last=\"$a\"; done\n\
             [ \"$last\" = '-' ]\n\
             i=0\n\
             pad='0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n\
             while [ \"$i\" -lt 2200 ]; do\n\
               printf '{{\"type\":\"noise\",\"p\":\"%s\"}}\\n' \"$pad\"\n\
               i=$((i + 1))\n\
             done\n\
             cat > '{stdin}'\n\
             printf '{{\"type\":\"session\",\"sessionId\":\"session-1\",\"cwd\":\".\"}}\\n'\n\
             printf '{{\"type\":\"final\",\"sessionId\":\"session-1\",\"reason\":\"end\",\"text\":\"OK\"}}\\n'\n",
            stdin = stream_stdin.display(),
        ),
    );
    let stream_ctx = LaunchContext {
        bin: &stream_bin,
        ..cold_ctx
    };
    let mut plan = DshDriver.plan_launch(&stream_ctx, false).unwrap();
    let overlay = plan.launch.overlay.path().to_string_lossy().into_owned();
    let mode = Some(DshStreamMode::NativeJson(DshRejoinStanding::HeadlessWork));
    plan.launch.stream_mode = mode;
    plan.command = dsh_command(&stream_bin, &overlay, mode, None);
    plan.command.push(DSH_STDIN_PROMPT.to_string());
    let stream_inv = run_dsh_execute(plan, &stream_ctx)
        .expect("192 KiB NativeJson DSH prompt must succeed concurrently with heavy stdout");
    assert_eq!(stream_inv.exit_code, 0);
    assert_eq!(std::fs::read_to_string(&stream_stdin).unwrap(), huge_prompt);
}

#[cfg(unix)]
#[test]
fn dsh_cold_prompt_broken_pipe_refuses_empty_exit_zero_and_absorbs_nonzero_or_probe_stop() {
    let (_env, dir) = dsh_temp_home();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"workdir": workdir});
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &[]);
    // 256 KiB exceeds the kernel pipe buffer so closing stdin unread triggers EPIPE.
    let huge_prompt = "q".repeat(262_144);

    let run_with = |bin: &str, requested: bool| {
        let ctx = dsh_test_ctx(bin, &seat, &huge_prompt, workdir, &input);
        run_dsh_invoke(&ctx, requested)
    };

    // 1. Empty exit 0 with closed stdin refuses with prompt write error.
    let empty_bin = executable(
        dir.path(),
        "dsh-epipe-empty",
        "#!/bin/sh\nexec 0<&-\nexit 0\n",
    );
    let err = run_with(&empty_bin, false)
        .err()
        .expect("empty EPIPE refuses");
    assert!(
        matches!(&err, DriverError::LaunchComposition(msg) if msg.starts_with("could not write the prompt: ")),
        "unexpected error: {err}"
    );

    // 2. Non-zero exit with closed stdin absorbs EPIPE and keeps exit code + stderr.
    let fail_bin = executable(
        dir.path(),
        "dsh-epipe-fail",
        "#!/bin/sh\nexec 0<&-\necho 'boom' >&2\nexit 2\n",
    );
    let fail_inv = run_with(&fail_bin, false).expect("non-zero absorbs EPIPE");
    assert_eq!(fail_inv.exit_code, 2);
    assert!(fail_inv.stderr.contains("boom"), "{}", fail_inv.stderr);

    // 3. Probe stop with closed stdin absorbs EPIPE and returns the probe answer.
    let probe_bin = executable(
        dir.path(),
        "dsh-epipe-probe",
        "#!/bin/sh\n\
         exec 0<&-\n\
         root=$(awk -F\"'\" '/^    root: /{{print $2}}' \"$4\")\n\
         d=\"$root/--w--/s1\"; mkdir -p \"$d\"\n\
         printf '{\"type\":\"session\",\"version\":4,\"id\":\"session-1\"}\\n' > \"$d/session.v4.jsonl\"\n\
         printf '{\"type\":\"assistant/message\",\"seq\":1,\"data\":{\"turn\":1,\"step\":1}}\\n' >> \"$d/session.v4.jsonl\"\n\
         sleep 30\n",
    );
    let probe_inv = run_with(&probe_bin, true).expect("probe stop absorbs EPIPE");
    assert!(probe_inv.answer.is_some());
}
