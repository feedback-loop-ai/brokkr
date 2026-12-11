use std::os::unix::ffi::OsStrExt;

use serde_json::{json, Value};

use super::*;
use crate::adapter_data::AdapterKind;
use crate::adapters::step::Emitted;
use crate::adapters::stream_turn::Turn;
use crate::drivers::tests::helpers::{executable, invoke_kind, launch_ctx, strings};

macro_rules! recording {
    ($name:literal, $suffix:literal) => {
        include_str!(concat!(
            "../../../../../docs/evidence/adapters/pi-cli-1-9/",
            $name,
            ".",
            $suffix
        ))
    };
}

pub(crate) const FLASH: &str = "deepseek/deepseek-flash";
pub(crate) const READY: &str = recording!("tool-less-turn", "ndjson");

struct Replay<'a> {
    stdout: &'a str,
    stderr: &'a str,
    exit: &'a str,
}

impl Replay<'_> {
    fn drive(
        &self,
        (pin, effort): (&str, &str),
        bindings: &[secret::BoundSecret],
    ) -> (Result<Invocation, DriverError>, Vec<Value>) {
        let dir = tempfile::tempdir().unwrap();
        let launch = executable(
            dir.path(),
            "replay",
            "#!/bin/sh\ncat >/dev/null\ncat stdout\ncat stderr >&2\nexit \"$1\"\n",
        );
        std::fs::write(dir.path().join("stdout"), self.stdout).unwrap();
        std::fs::write(dir.path().join("stderr"), self.stderr).unwrap();
        let command = strings(&[&launch, self.exit.trim()]);
        let child = spawn_fed_in(
            &command,
            "prompt",
            (dir.path().to_str().unwrap(), &[]),
            bindings,
        )
        .unwrap();
        let mut rows = Vec::new();
        let mut fold = fold::Fold::new(pin, effort);
        let turn = streamed_lines(
            child,
            &mut fold,
            |fold, bytes| {
                fold.read(bytes, bindings, &mut |row: &Emitted| {
                    rows.push(row.row.clone())
                })
            },
            fold::Fold::observed,
        )
        .unwrap();
        (fold.finish(turn, bindings), rows)
    }
}

macro_rules! replay {
    ($name:literal) => {
        Replay {
            stdout: recording!($name, "ndjson"),
            stderr: recording!($name, "stderr"),
            exit: recording!($name, "exit"),
        }
    };
}

fn answer(invocation: &Invocation) -> &str {
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.refusal, None);
    invocation.answer.as_ref().unwrap()["text"]
        .as_str()
        .unwrap()
}

fn words(invocation: &Invocation) -> &str {
    assert_ne!(invocation.exit_code, 0);
    assert_eq!(invocation.answer, None);
    invocation.refusal.as_ref().unwrap().words()
}

#[test]
fn recorded_ready_turns_confirm_model_and_effort() {
    for (recording, pin, effort) in [
        (replay!("tool-less-turn"), FLASH, "high"),
        (replay!("stdin-prompt-turn"), FLASH, "high"),
        (
            replay!("named-model-token-plan-default-host-team"),
            "qwen-token-plan/qwen4-max",
            "low",
        ),
        (
            replay!("named-model-token-plan-default-host-individual"),
            "qwen-token-plan-individual/qwen4-max",
            "low",
        ),
        (
            replay!("named-model-token-plan-default-host-glm54"),
            "qwen-token-plan/glm-5.4",
            "high",
        ),
    ] {
        let (invocation, rows) = recording.drive((pin, effort), &[]);
        let invocation = invocation.unwrap();
        assert_eq!(answer(&invocation), "READY");
        assert_eq!(invocation.session_meta["model"], pin);
        assert_eq!(invocation.session_meta["effort"], effort);
        assert!(rows.is_empty());
    }
}

#[test]
fn tool_turns_preserve_calls_failures_and_the_last_answer() {
    for (recording, tools, errors, ending) in [
        (
            replay!("tools-turn"),
            &["write", "bash"][..],
            &[false, false][..],
            "DONE",
        ),
        (
            replay!("denied-command-ext-gate"),
            &["bash", "bash", "bash"],
            &[false, true, true],
            "DONE",
        ),
        (
            replay!("comma-allow-list"),
            &["bash", "bash"],
            &[false, true],
            "DONE",
        ),
    ] {
        let (invocation, rows) = recording.drive((FLASH, "high"), &[]);
        assert!(answer(&invocation.unwrap()).ends_with(ending));
        assert_eq!(rows.len(), 2 * tools.len());
        for ((pair, tool), error) in rows.as_chunks::<2>().0.iter().zip(tools).zip(errors) {
            assert_eq!(pair[0]["step"], "item-started");
            assert_eq!(pair[1]["step"], "item-completed");
            assert_eq!(pair[0]["tool"], *tool);
            assert_eq!(pair[1]["tool"], *tool);
            assert_eq!(pair[0]["tool_use_id"], pair[1]["tool_use_id"]);
            assert_eq!(pair[1]["is_error"], *error);
        }
    }
}

#[test]
fn summed_tokens_exclude_pi_catalog_costs() {
    let (invocation, _) = replay!("tools-turn").drive((FLASH, "high"), &[]);
    let meta = invocation.unwrap().session_meta;
    assert_eq!(meta["num_turns"], 3);
    assert_eq!(meta["input_tokens"], 2040);
    assert_eq!(meta["output_tokens"], 128);
    assert_eq!(meta["cache_read_tokens"], 2944);
    assert_eq!(meta["cache_write_tokens"], 0);
    assert_eq!(meta["reasoning_output_tokens"], 0);
    assert_eq!(meta.get("total_cost_usd"), None);
    let (invocation, _) = replay!("named-model-token-plan-default-host-team")
        .drive(("qwen-token-plan/qwen4-max", "low"), &[]);
    let meta = invocation.unwrap().session_meta;
    assert_eq!(meta["reasoning_output_tokens"], 9);
    assert_eq!(meta.get("total_cost_usd"), None);
}

#[test]
fn exit_zero_provider_errors_are_refused_with_the_provider_message() {
    for (recording, pin, message) in [
        (
            replay!("unknown-model"),
            "deepseek/no-such-model",
            "you passed no-such-model",
        ),
        (replay!("bad-key"), FLASH, "Authentication Fails"),
        (
            replay!("bad-thinking-suffix"),
            "deepseek/deepseek-flash:bogus",
            "you passed deepseek-flash:bogus",
        ),
    ] {
        assert_eq!(recording.exit.trim(), "0");
        let (invocation, _) = recording.drive((pin, "high"), &[]);
        let invocation = invocation.unwrap();
        assert!(words(&invocation).starts_with("api_error: pi refused the turn: "));
        assert!(
            words(&invocation).contains(message),
            "{}",
            words(&invocation)
        );
    }
}

#[test]
fn model_and_effort_substitution_are_refused() {
    let (invocation, _) =
        replay!("tool-less-turn").drive(("deepseek/deepseek-v4-pro", "high"), &[]);
    assert_eq!(words(&invocation.unwrap()), "model_substituted: the seat pinned 'deepseek/deepseek-v4-pro' and pi served 'deepseek/deepseek-flash'");
    for (recording, pin, asked, served) in [
        (
            replay!("thinking-unmapped-low"),
            "deepseek/deepseek-v4-pro",
            "low",
            "high",
        ),
        (replay!("thinking-xhigh-flash"), FLASH, "xhigh", "max"),
    ] {
        let (invocation, _) = recording.drive((pin, asked), &[]);
        assert_eq!(
            words(&invocation.unwrap()),
            format!("effort_substituted: the seat requested '{asked}' and pi served '{served}'")
        );
    }
}

#[test]
fn stderr_refusals_use_fixed_masked_words() {
    for (recording, pin, expected) in [
        (
            replay!("signed-out"),
            FLASH,
            "not_logged_in: pi found no API key; set DEEPSEEK_API_KEY",
        ),
        (
            replay!("signed-out"),
            "qwen-token-plan/glm-5.4",
            "not_logged_in: pi found no API key; set QWEN_TOKEN_PLAN_TEAM_API_KEY",
        ),
        (
            replay!("bad-flag"),
            FLASH,
            "launch_refused: pi reported Unknown option",
        ),
        (
            replay!("bad-thinking"),
            FLASH,
            "effort_refused: pi reported Invalid thinking level",
        ),
    ] {
        let binding = crate::adapters::tests::binding("PI_TEST", "private-refusal-value");
        let stderr = format!("{}\nprivate-refusal-value\n", recording.stderr);
        let input = Replay {
            stderr: &stderr,
            ..recording
        };
        let (invocation, _) = input.drive((pin, "high"), &[binding]);
        let invocation = invocation.unwrap();
        assert_eq!(words(&invocation), expected);
        assert!(invocation.stderr.contains("[secret:PI_TEST]"));
        assert!(!invocation.stderr.contains("private-refusal-value"));
    }
}

fn synthetic(text: &str) -> Replay<'_> {
    Replay {
        stdout: text,
        stderr: "",
        exit: "0",
    }
}

#[test]
fn aborted_malformed_or_unconfirmed_streams_never_answer() {
    for (stdout, expected) in [
        (READY.replace("\"stopReason\":\"stop\"", "\"stopReason\":\"aborted\",\"errorMessage\":\"private-abort-reason\""), "api_error: pi refused the turn: [secret:PI_TEST]"),
        (READY.replace("\"model\":\"deepseek-flash\"", "\"model\":\"deepseek-flash\",\"responseModel\":\"other\""), "model_substituted: the seat pinned 'deepseek/deepseek-flash' and pi served 'deepseek/other'"),
        (READY.replace("\"aborted\":false", "\"aborted\":true"), "aborted: pi aborted the turn"),
        ("{\"type\":\"session\"}\n{\"type\":\"agent_settled\",\"aborted\":false}\n".to_owned(), "answer_missing: pi completed no assistant answer"),
        ("junk\n".to_owned(), "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"),
        (READY.lines().next().unwrap().to_owned(), "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"),
    ] {
        let binding = crate::adapters::tests::binding("PI_TEST", "private-abort-reason");
        let (invocation, _) = synthetic(&stdout).drive((FLASH, "high"), &[binding]);
        assert_eq!(words(&invocation.unwrap()), expected);
    }
    let duplicate = format!("{{\"type\":\"session\"}}\n{READY}");
    let (invocation, _) = synthetic(&duplicate).drive((FLASH, "high"), &[]);
    assert_eq!(
        words(&invocation.unwrap()),
        "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"
    );
    let non_zero = Replay {
        exit: "3",
        ..synthetic(READY)
    };
    let (invocation, _) = non_zero.drive((FLASH, "high"), &[]);
    assert_eq!(words(&invocation.unwrap()), "launch_refused: pi exited 3");

    let ready_without_answer = READY.replace("\"READY\"", "\"\"");
    let (invocation, _) = synthetic(&ready_without_answer).drive((FLASH, "high"), &[]);
    assert_eq!(
        words(&invocation.unwrap()),
        "answer_missing: pi completed no assistant answer"
    );

    let unknown = READY.replace(
        "{\"type\":\"agent_start\"}",
        "{\"type\":\"future-informational-event\"}",
    );
    let (invocation, _) = synthetic(&unknown).drive((FLASH, "high"), &[]);
    assert_eq!(answer(&invocation.unwrap()), "READY");
}

#[test]
fn a_refusal_after_tool_work_supersedes_delivered_work() {
    let recorded = replay!("tools-turn");
    let (head, end) = recorded
        .stdout
        .rsplit_once("{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\"")
        .unwrap();
    let stdout = format!(
        "{head}{{\"type\":\"message_end\",\"message\":{{\"role\":\"assistant\"{}",
        end.replace("\"stopReason\":\"stop\"", "\"stopReason\":\"error\"")
    );
    let (result, rows) = synthetic(&stdout).drive((FLASH, "high"), &[]);
    assert_eq!(rows.len(), 4);
    assert!(
        matches!(result, Err(DriverError::PiTurn(refusal)) if refusal.words() == "api_error: pi refused the turn: provider error")
    );
}

#[test]
fn launch_argv_always_loads_the_gate_and_uses_a_fresh_agent_dir() {
    use crate::drivers::Driver;
    let driver = Driver::of(AdapterKind::Pi);
    assert_eq!(driver.binary_override(), Override::PiBin);
    assert_eq!(driver.driver_name(), "pi");
    assert_eq!(driver.provider_name(), "pi");
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"scratch_dir": dir.path().join("scratch")});
    let mut previous = None;
    for (extra, effort, grants) in [
        (
            vec![
                MODEL_FLAG,
                FLASH,
                THINKING_FLAG,
                "low",
                ALLOW_FLAG,
                "cargo,gh pr view",
            ],
            "low",
            "cargo,gh pr view",
        ),
        (vec![MODEL_FLAG, FLASH], "high", ""),
    ] {
        let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&extra));
        let ctx = launch_ctx("pi", &seat, workdir, &input);
        let plan = PiDriver.plan_launch(&ctx, false).unwrap();
        let agent_dir = plan._engine_dir.path();
        assert_eq!(agent_dir.parent().unwrap(), dir.path().join("scratch"));
        assert_ne!(previous.as_deref(), Some(agent_dir));
        previous = Some(agent_dir.to_path_buf());
        let gate = agent_dir.join(GATE_FILE);
        assert_eq!(std::fs::read_to_string(&gate).unwrap(), GATE);
        assert_eq!(agent_dir.read_dir().unwrap().count(), 1);
        assert_eq!(
            plan.command,
            [
                "pi",
                "-p",
                "--mode",
                "json",
                "--no-session",
                "--agent-dir",
                agent_dir.to_str().unwrap(),
                "--no-approve",
                "--no-extensions",
                "--no-mcp",
                "--no-skills",
                "--no-prompt-templates",
                "--no-themes",
                "--offline",
                "--model",
                FLASH,
                "--thinking",
                effort,
                "--tools",
                "read,bash,edit,write",
                "-e",
                gate.to_str().unwrap(),
                "--allow-bash",
                grants,
            ]
        );
        drop(plan);
        assert!(!gate.exists());
    }
}

#[test]
fn launch_rejects_unpinned_or_caller_controlled_isolation() {
    let seat = |args: &[&str]| SeatArgv::parse_for(AdapterKind::Pi, &strings(args));
    for args in [
        vec![],
        vec![MODEL_FLAG, "deepseek/model:high"],
        vec![MODEL_FLAG, "deepseek"],
        vec![MODEL_FLAG, "a/b/c"],
        vec![MODEL_FLAG, "/model"],
    ] {
        assert!(matches!(
            Controls::read(&seat(&args)),
            Err(LaunchError::Pin)
        ));
    }
    for args in [
        vec![MODEL_FLAG, FLASH, "--approve"],
        vec![MODEL_FLAG, FLASH, MODEL_FLAG, FLASH],
        vec![MODEL_FLAG, FLASH, ALLOW_FLAG, "--approve"],
    ] {
        assert!(matches!(
            Controls::read(&seat(&args)),
            Err(LaunchError::Arguments)
        ));
    }
    let too_long = format!("deepseek/{}", "a".repeat(75));
    assert!(matches!(
        Controls::read(&seat(&[MODEL_FLAG, &too_long])),
        Err(LaunchError::Pin)
    ));
    let pin = seat(&[MODEL_FLAG, FLASH]);
    let invalid_path = std::ffi::OsStr::from_bytes(b"\xff");
    assert!(matches!(
        Controls::read(&pin)
            .unwrap()
            .command("unused", Path::new(invalid_path)),
        Err(LaunchError::Unnamed)
    ));
    let input = json!({});
    let seat = seat(&[MODEL_FLAG, FLASH]);
    let mut ctx = launch_ctx("unused", &seat, "", &input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Scratch))
    ));
    ctx.session = Some("previous");
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Resume))
    ));
}

#[test]
fn fake_pi_receives_the_prompt_on_stdin_and_a_readable_gate() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"result_path": dir.path().join("result.json")});
    std::fs::write(dir.path().join("stdout"), READY).unwrap();
    let binary = executable(
        dir.path(),
        "fake-pi",
        r#"#!/bin/sh
[ "$#" -eq 23 ] || exit 31
[ "${22}" = --allow-bash ] && [ -z "${23}" ] || exit 32
[ -r "${21}" ] || exit 33
cat >prompt
cat stdout
"#,
    );
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    let mut ctx = launch_ctx(&binary, &seat, workdir, &input);
    ctx.prompt = "sent once, on stdin";
    let (invocation, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    assert_eq!(answer(&invocation), "READY");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("prompt")).unwrap(),
        ctx.prompt
    );
}

#[test]
fn incomplete_pipes_or_a_failed_prompt_cannot_answer() {
    use crate::adapters::spawn::Unstarted;
    use crate::adapters::stderr::{CapturedStderr, StderrEnd};

    for (unread, end, reason) in [
        (
            true,
            StderrEnd::Eof,
            "stream_unmeasured: pi's stdout did not carry a complete JSONL turn",
        ),
        (
            false,
            StderrEnd::Incomplete,
            "stream_unconfirmed: pi's stderr did not reach EOF",
        ),
    ] {
        let turn = Turn {
            exit_code: 0,
            clean: true,
            unread,
            captured: CapturedStderr::for_test(end),
        };
        let mut fold = fold::Fold::new(FLASH, "high");
        for line in READY.lines() {
            fold.read(line.as_bytes(), &[], &mut |_| {});
        }
        let invocation = fold.finish(turn, &[]).unwrap();
        assert_eq!(words(&invocation), reason);
    }

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"scratch_dir": dir.path()});
    let binary = executable(dir.path(), "dropped-prompt", "#!/bin/sh\nexit 0\n");
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    let mut ctx = launch_ctx(&binary, &seat, workdir, &input);
    let prompt = "a".repeat(2 * 1024 * 1024);
    ctx.prompt = &prompt;
    assert!(matches!(
        invoke_kind(AdapterKind::Pi, &ctx, false),
        Err(DriverError::Unstarted(Unstarted::Prompt(error))) if error.kind() == io::ErrorKind::BrokenPipe
    ));
}

#[test]
fn sealed_hands_or_extra_native_flags_cannot_reach_pi() {
    use crate::adapter_data::ServingShape;
    use crate::native_controls::{
        RebuildRefusal, SealedAssessment, SealedBoundary, SealedServing, Serving, SERVING_INPUTS,
    };

    let dir = tempfile::tempdir().unwrap();
    let pin = strings(&[MODEL_FLAG, FLASH]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &pin);
    let mut input = json!({"scratch_dir": dir.path()});
    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    input[SERVING_INPUTS] = sealed.value();
    let ctx = launch_ctx("unused", &seat, "", &input);
    assert!(PiDriver.plan_launch(&ctx, false).is_ok());

    sealed.dialect.stands = Some(SealedBoundary::Namespace);
    sealed.spec = Some(crate::hands::HandsSpec::default());
    sealed.isolation.servers = SealedServers::Hands;
    input[SERVING_INPUTS] = sealed.value();
    let ctx = launch_ctx("unused", &seat, "", &input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::Mcp(McpRefusal::NotSealed { provider: "pi" }))
    ));

    let mut input = json!({"native_controls": null});
    let ctx = launch_ctx("unused", &seat, "", &input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::LaunchComposition(_))
    ));
    input["native_controls"] = json!({
        "inventory": "known", "provider": "pi", "harness": "pi",
        "on": [], "off": [], "argv": ["--approve"], "guards": [],
    });
    input["launch_arguments"] = json!({"authored": pin, "managed": []});
    let ctx = launch_ctx("unused", &seat, "", &input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Arguments))
    ));

    let composed = crate::adapters::composed_launch(PROVIDER, &pin, &input).unwrap();
    assert_eq!(composed.extra, pin);
    assert_eq!(composed.managed, strings(&["--approve"]));
    assert_eq!(
        crate::adapters::serving_command(ServingShape::Pi, &Serving::default(), &composed, None),
        Err(RebuildRefusal::UnmodelledPi)
    );
}

#[test]
fn allow_gate_checks_all_literal_command_prefixes() {
    let dir = tempfile::tempdir().unwrap();
    let module = dir.path().join("allow-gate.mjs");
    std::fs::write(&module, GATE).unwrap();
    let probe = dir.path().join("check.mjs");
    std::fs::write(&probe, include_str!("tests/allow-gate.mjs")).unwrap();
    let result = std::process::Command::new("node").arg(probe).output();
    match result {
        Err(err) if err.kind() == io::ErrorKind::NotFound && std::env::var_os("CI").is_none() => {
            eprintln!("node not installed; skipping pi allow-gate test");
        }
        other => {
            let output = other.expect("node is required to exercise the pi gate in CI");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
