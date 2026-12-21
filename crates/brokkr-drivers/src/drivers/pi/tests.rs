use std::os::unix::ffi::OsStrExt;

use serde_json::{json, Value};

use super::*;
use crate::adapter_data::AdapterKind;
use crate::adapters::mcp::McpRefusal;
use crate::adapters::step::Emitted;
use crate::adapters::stream_turn::Turn;
use crate::drivers::tests::helpers::{executable, invoke_kind, launch_ctx, strings};

macro_rules! recording {
    ($name:literal, $suffix:literal) => {
        crate::drivers::tests::helpers::cached_adapter_recording!(
            "../../docs/evidence/adapters/pi-cli-1-9",
            concat!($name, ".", $suffix)
        )
    };
}

pub(crate) const FLASH: &str = "deepseek/deepseek-flash";

pub(crate) fn ready() -> &'static str {
    recording!("tool-less-turn", "ndjson")
}

struct Replay<'a> {
    stdout: &'a str,
    stderr: &'a str,
    exit: &'a str,
}

impl Replay<'_> {
    fn drive(
        &self,
        (pin, effort): (&str, &str),
        bindings: Vec<secret::BoundSecret>,
    ) -> (Result<Invocation, DriverError>, Vec<Value>) {
        self.drive_with_tools((pin, effort), bindings, None)
    }

    fn drive_with_tools(
        &self,
        (pin, effort): (&str, &str),
        bindings: Vec<secret::BoundSecret>,
        expected_tools: Option<&[&str]>,
    ) -> (Result<Invocation, DriverError>, Vec<Value>) {
        let secrets = crate::drivers::secret_mask::AttemptSecrets::new(bindings);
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
            &secrets.current(),
        )
        .unwrap();
        let mut rows = Vec::new();
        let shape = expected_tools.map_or(fold::Shape::Unchecked, fold::Shape::boxed);
        let mut fold = fold::Fold::new(pin, effort, shape, &secrets);
        let turn = streamed_lines(
            child,
            &mut fold,
            |fold, bytes| fold.read(bytes, &mut |_, row: &Emitted| rows.push(row.row.clone())),
            fold::Fold::observed,
        )
        .unwrap();
        (fold.finish(turn, || {}), rows)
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

mod ultra;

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

/// A pi tool pair carries a positive shared turn and only admitted
/// checkpoint fields: `toolCallId` and `isError` stay on the wire.
fn assert_tool_pairs(rows: &[Value], tools: &[&str]) {
    assert_eq!(rows.len(), 2 * tools.len());
    for (pair, tool) in rows.as_chunks::<2>().0.iter().zip(tools) {
        assert_eq!(pair[0]["step"], "item-started");
        assert_eq!(pair[1]["step"], "item-completed");
        assert_eq!(pair[0]["tool"], *tool);
        assert_eq!(pair[1]["tool"], *tool);
        assert_eq!(pair[0]["turn"], pair[1]["turn"]);
        assert!(pair[0]["turn"].as_u64().is_some_and(|turn| turn >= 1));
        assert_eq!(pair[0].get("tool_use_id"), None);
        assert_eq!(pair[1].get("is_error"), None);
    }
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
        let (invocation, rows) = recording.drive((pin, effort), Vec::new());
        let invocation = invocation.unwrap();
        assert_eq!(answer(&invocation), "READY");
        assert_eq!(invocation.session_meta["model"], pin);
        assert_eq!(invocation.session_meta["effort"], effort);
        assert!(rows.is_empty());
    }
}

#[test]
fn tool_turns_preserve_calls_turns_and_the_last_answer() {
    for (recording, tools, ending) in [
        (replay!("tools-turn"), &["write", "bash"][..], "DONE"),
        (
            replay!("denied-command-ext-gate"),
            &["bash", "bash", "bash"][..],
            "DONE",
        ),
        (replay!("comma-allow-list"), &["bash", "bash"][..], "DONE"),
    ] {
        let (invocation, rows) = recording.drive((FLASH, "high"), Vec::new());
        assert!(answer(&invocation.unwrap()).ends_with(ending));
        assert_tool_pairs(&rows, tools);
    }
}

#[test]
fn tool_events_require_wire_fields_and_valid_tool_names_or_refuse_the_stream() {
    let session = ready().lines().next().unwrap();
    let rest = ready().lines().skip(1).collect::<Vec<_>>().join("\n");
    let start = json!({
        "type": "tool_execution_start", "toolCallId": "call-1",
        "toolName": "bash", "args": {}
    });
    let end = json!({
        "type": "tool_execution_end", "toolCallId": "call-1",
        "toolName": "bash", "isError": false
    });
    let without = |mut row: Value, key: &str| {
        row.as_object_mut().unwrap().remove(key);
        row
    };
    let with_null = |mut row: Value, key: &str| {
        row[key] = Value::Null;
        row
    };
    let replacing = |mut row: Value, key: &str, value: Value| {
        row[key] = value;
        row
    };
    let stream_refusal = "stream_unmeasured: pi's stdout did not carry a complete JSONL turn";
    let complete = format!("{session}\n{start}\n{end}\n{rest}\n");
    let (invocation, rows) = synthetic(&complete).drive((FLASH, "high"), Vec::new());
    assert_eq!(answer(&invocation.unwrap()), "READY");
    assert_eq!(rows.len(), 2);
    let cases = [
        (without(start.clone(), "toolCallId"), false),
        (with_null(start.clone(), "toolCallId"), false),
        (without(start.clone(), "toolName"), false),
        (replacing(start.clone(), "toolName", json!("")), false),
        (replacing(start.clone(), "toolName", json!("-bad")), false),
        (
            replacing(start.clone(), "toolName", json!("bad name")),
            false,
        ),
        (
            replacing(start.clone(), "toolName", json!("a".repeat(81))),
            false,
        ),
        (without(end.clone(), "toolCallId"), true),
        (with_null(end.clone(), "toolCallId"), true),
        (without(end.clone(), "isError"), true),
        (with_null(end.clone(), "isError"), true),
        (without(end.clone(), "toolName"), true),
        (replacing(end.clone(), "toolName", json!("")), true),
        (replacing(end.clone(), "toolName", json!("bad name")), true),
        (
            replacing(end.clone(), "toolName", json!("a".repeat(81))),
            true,
        ),
    ];
    for (row, has_start) in cases {
        let stdout = if has_start {
            format!("{session}\n{start}\n{row}\n{rest}\n")
        } else {
            format!("{session}\n{row}\n{rest}\n")
        };
        let secrets = crate::drivers::secret_mask::AttemptSecrets::new(Vec::new());
        let mut fold = fold::Fold::new(FLASH, "high", fold::Shape::Unchecked, &secrets);
        let mut unsettled = false;
        for line in stdout.lines() {
            if matches!(
                fold.read(line.as_bytes(), &mut |_, _| {}),
                crate::adapters::stream_turn::Line::Unsettled
            ) {
                unsettled = true;
                break;
            }
        }
        assert!(unsettled, "malformed row must unsettle the fold: {row}");
        assert_eq!(fold.pending_refusal(), Some(&fold::Refusal::Stream));
        let (invocation, rows) = synthetic(&stdout).drive((FLASH, "high"), Vec::new());
        match (has_start, invocation) {
            (false, Ok(invocation)) => assert_eq!(words(&invocation), stream_refusal),
            (true, Err(DriverError::PiTurn(refusal))) => {
                assert_eq!(refusal.words(), stream_refusal)
            }
            (_, Ok(invocation)) => panic!(
                "expected late pi refusal, got early refusal {:?}",
                invocation.refusal
            ),
            (_, Err(error)) => panic!("expected early invocation refusal, got {error:?}"),
        }
        assert_eq!(rows.len(), usize::from(has_start));
    }
}

#[test]
fn summed_tokens_exclude_pi_catalog_costs() {
    let (invocation, _) = replay!("tools-turn").drive((FLASH, "high"), Vec::new());
    let meta = invocation.unwrap().session_meta;
    assert_eq!(meta["num_turns"], 3);
    // Inclusive input: pi's 2040 uncached input plus 2944 cache-read tokens.
    assert_eq!(meta["input_tokens"], 2040 + 2944);
    assert_eq!(meta["output_tokens"], 128);
    assert_eq!(meta["cache_read_tokens"], 2944);
    assert_eq!(meta.get("cache_write_tokens"), None);
    assert_eq!(meta.get("reasoning_output_tokens"), None);
    assert_eq!(meta.get("total_cost_usd"), None);
    let (invocation, _) = replay!("named-model-token-plan-default-host-team")
        .drive(("qwen-token-plan/qwen4-max", "low"), Vec::new());
    let meta = invocation.unwrap().session_meta;
    assert_eq!(meta["reasoning_output_tokens"], 9);
    assert_eq!(meta.get("total_cost_usd"), None);
}

#[test]
fn reasoning_above_output_is_omitted_from_pi_usage() {
    let stdout = ready()
        .replace("\"output\":3", "\"output\":19")
        .replace("\"reasoning\":0", "\"reasoning\":20");
    let (invocation, _) = synthetic(&stdout).drive((FLASH, "high"), Vec::new());
    let invocation = invocation.unwrap();
    assert_eq!(answer(&invocation), "READY");
    assert_eq!(invocation.session_meta["output_tokens"], 19);
    assert_eq!(invocation.session_meta.get("reasoning_output_tokens"), None);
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
        let (invocation, _) = recording.drive((pin, "high"), Vec::new());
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
        replay!("tool-less-turn").drive(("deepseek/deepseek-v4-pro", "high"), Vec::new());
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
        let (invocation, _) = recording.drive((pin, asked), Vec::new());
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
        let (invocation, _) = input.drive((pin, "high"), vec![binding]);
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
        (ready().replace("\"stopReason\":\"stop\"", "\"stopReason\":\"aborted\",\"errorMessage\":\"private-abort-reason\""), "api_error: pi refused the turn: [secret:PI_TEST]"),
        (ready().replace("\"model\":\"deepseek-flash\"", "\"model\":\"deepseek-flash\",\"responseModel\":\"other\""), "model_substituted: the seat pinned 'deepseek/deepseek-flash' and pi served 'deepseek/other'"),
        (ready().replace("\"aborted\":false", "\"aborted\":true"), "aborted: pi aborted the turn"),
        (format!("{}\n{{\"type\":\"agent_settled\",\"aborted\":false}}\n", ready().lines().next().unwrap()), "answer_missing: pi completed no assistant answer"),
        ("junk\n".to_owned(), "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"),
        (ready().lines().next().unwrap().to_owned(), "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"),
    ] {
        let binding = crate::adapters::tests::binding("PI_TEST", "private-abort-reason");
        let (invocation, _) = synthetic(&stdout).drive((FLASH, "high"), vec![binding]);
        assert_eq!(words(&invocation.unwrap()), expected);
    }
    let duplicate = format!("{}\n{}", ready().lines().next().unwrap(), ready());
    let (invocation, _) = synthetic(&duplicate).drive((FLASH, "high"), Vec::new());
    assert_eq!(
        words(&invocation.unwrap()),
        "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"
    );
    let non_zero = Replay {
        exit: "3",
        ..synthetic(ready())
    };
    let (invocation, _) = non_zero.drive((FLASH, "high"), Vec::new());
    assert_eq!(words(&invocation.unwrap()), "launch_refused: pi exited 3");

    let ready_without_answer = ready().replace("\"READY\"", "\"\"");
    let (invocation, _) = synthetic(&ready_without_answer).drive((FLASH, "high"), Vec::new());
    assert_eq!(
        words(&invocation.unwrap()),
        "answer_missing: pi completed no assistant answer"
    );

    let unknown = ready().replace(
        "{\"type\":\"agent_start\"}",
        "{\"type\":\"future-informational-event\"}",
    );
    let (invocation, _) = synthetic(&unknown).drive((FLASH, "high"), Vec::new());
    assert_eq!(answer(&invocation.unwrap()), "READY");
}

#[test]
fn only_boxed_turns_require_system_tool_declarations_to_decode() {
    let (header, turn) = ready().split_once('\n').unwrap();
    for declaration in [
        r#""toolsAdded":[{}]"#,
        r#""toolsAdded":null"#,
        r#""toolsAdded":[],"toolsAdded":[]"#,
    ] {
        let stdout = format!(
            "{header}\n{{\"type\":\"message_end\",\"message\":{{\"role\":\"system\",{declaration}}}}}\n{turn}"
        );
        let replay = synthetic(&stdout);
        let (unboxed, _) = replay.drive((FLASH, "high"), Vec::new());
        assert_eq!(answer(&unboxed.unwrap()), "READY");
        let (boxed, rows) =
            replay.drive_with_tools((FLASH, "high"), Vec::new(), Some(&[SENTINEL_WORKSPACE]));
        assert_eq!(
            words(&boxed.unwrap()),
            "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"
        );
        assert!(rows.is_empty());
    }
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
    let (result, rows) = synthetic(&stdout).drive((FLASH, "high"), Vec::new());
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
    assert!(driver.supports_resume());
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({KEPT_SESSION_HOME: keyed_pi_home(dir.path())});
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
        assert!(matches!(plan.turn, TurnPlan::Kept(_)));
        let agent_dir = plan._engine_dir.path();
        assert_eq!(
            agent_dir.parent().unwrap(),
            mcp::host_config_root(workdir, &input).unwrap()
        );
        assert_ne!(previous.as_deref(), Some(agent_dir));
        previous = Some(agent_dir.to_path_buf());
        let gate = agent_dir.join(GATE_FILE);
        assert_eq!(std::fs::read_to_string(&gate).unwrap(), GATE);
        assert_eq!(agent_dir.read_dir().unwrap().count(), 1);
        let session::Start::Cold { id, .. } = &kept_turn(&plan).start else {
            panic!("expected a cold plan");
        };
        assert_argv(&plan, ["--session-id", id], [effort, grants]);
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
    let invalid_path = std::ffi::OsStr::from_bytes(b"\xff");
    assert!(matches!(
        agent_dir_name(Path::new(invalid_path)),
        Err(LaunchError::Unnamed)
    ));
    let input = json!({KEPT_SESSION_HOME: "relative"});
    let seat = seat(&[MODEL_FLAG, FLASH]);
    let ctx = launch_ctx("unused", &seat, "", &input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Target))
    ));
}

#[test]
fn launch_reports_why_it_cannot_stage_the_engine_directory() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let Err(error @ LaunchError::Stage(_)) = stage(&file, &Hands::Native) else {
        panic!("expected an engine-directory staging error");
    };
    assert_eq!(
        error.to_string(),
        format!(
            "could not stage pi's private engine directory and launch configuration: {}",
            io::ErrorKind::NotADirectory
        )
    );
}

#[test]
fn boxed_and_standalone_agent_directories_are_private_and_outside_seat_paths() {
    use crate::native_controls::{ARTIFACT_ROOT, SERVING_INPUTS};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let scratch = workdir.join("scratch");
    let results = workdir.join("results");
    let sessions = keyed_pi_home(dir.path());
    DurableHome::open(&sessions)
        .unwrap()
        .check_site_for_launch(LaunchError::KeptSite)
        .unwrap();
    for path in [&scratch, &results] {
        std::fs::create_dir_all(path).unwrap();
    }
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    for input in [
        json!({"scratch_dir": scratch, "result_path": results.join("result.json")}),
        json!({KEPT_SESSION_HOME: sessions, "result_path": results.join("result.json")}),
        json!({
            "scratch_dir": scratch, "result_path": results.join("result.json"),
            KEPT_SESSION_HOME: sessions,
            (ARTIFACT_ROOT): dir.path().join("artifacts"),
            (SERVING_INPUTS): boxed_serving().value(),
        }),
        json!({
            KEPT_SESSION_HOME: sessions,
            (ARTIFACT_ROOT): dir.path().join("artifacts"),
            (SERVING_INPUTS): boxed_serving().value(),
        }),
    ] {
        let ctx = launch_ctx("pi", &seat, workdir.to_str().unwrap(), &input);
        let plan = PiDriver.plan_launch(&ctx, false).unwrap();
        let agent_dir = plan._engine_dir.path().canonicalize().unwrap();
        for occupied in [&scratch, &results, &workdir, &sessions] {
            assert!(
                !agent_dir.starts_with(occupied.canonicalize().unwrap()),
                "{agent_dir:?} is inside {occupied:?} for {input}"
            );
        }
        assert_eq!(
            agent_dir.metadata().unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(plan);
        assert!(!agent_dir.exists());
    }
}

#[test]
fn fake_pi_receives_the_prompt_on_stdin_and_a_readable_gate() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({KEPT_SESSION_HOME: keyed_pi_home(dir.path())});
    std::fs::write(dir.path().join("stdout"), ready()).unwrap();
    let binary = executable(
        dir.path(),
        "fake-pi",
        r#"#!/bin/sh
[ "$#" -eq 26 ] || exit 31
[ "${25}" = --allow-bash ] && [ -z "${26}" ] || exit 32
[ -r "${24}" ] || exit 33
cat >prompt
sed "1s/\"id\":\"[^\"]*\"/\"id\":\"$7\"/" stdout > "$5/ready_$7.jsonl"
cat "$5/ready_$7.jsonl"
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
        let secrets = crate::drivers::secret_mask::AttemptSecrets::new(Vec::new());
        let mut fold = fold::Fold::new(FLASH, "high", fold::Shape::Unchecked, &secrets);
        for line in ready().lines() {
            fold.read(line.as_bytes(), &mut |_, _| {});
        }
        let invocation = fold.finish(turn, || {}).unwrap();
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
fn unadmitted_hands_or_extra_native_flags_cannot_reach_pi() {
    use crate::adapter_data::ServingShape;
    use crate::native_controls::{
        RebuildRefusal, SealedAssessment, SealedServers, SealedServing, Serving, SERVING_INPUTS,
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

    let mut unmeasured = boxed_serving();
    unmeasured.isolation.cold = SealedAssessment::Unmeasured;
    let mut missing_spec = boxed_serving();
    missing_spec.spec = None;
    missing_spec.isolation.servers = SealedServers::Empty;
    let mut mismatched = boxed_serving();
    mismatched.dialect.stands = None;
    let mut unsealed = input.clone();
    unsealed.as_object_mut().unwrap().remove(SERVING_INPUTS);
    unsealed["hands"] = json!("boxed");
    for boxed in [unmeasured, missing_spec, mismatched] {
        let mut input = input.clone();
        input[SERVING_INPUTS] = boxed.value();
        assert_boxing_refused(&seat, &input);
    }
    assert_boxing_refused(&seat, &unsealed);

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

fn assert_boxing_refused(seat: &SeatArgv, input: &Value) {
    let ctx = launch_ctx("unused", seat, "", input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::Mcp(McpRefusal::NotSealed { provider: "pi" }))
    ));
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

fn kept_turn(plan: &PiPlan) -> &KeptTurn {
    let TurnPlan::Kept(kept) = &plan.turn else {
        panic!("expected an unboxed turn");
    };
    kept
}

fn assert_argv(plan: &PiPlan, session: [&str; 2], [effort, grants]: [&str; 2]) {
    let dir = plan._engine_dir.path();
    assert_eq!(
        &plan.command[1..],
        [
            "-p",
            "--mode",
            "json",
            "--session-dir",
            kept_turn(plan).start.home().to_str().unwrap(),
            session[0],
            session[1],
            "--agent-dir",
            dir.to_str().unwrap(),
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
            dir.join(GATE_FILE).to_str().unwrap(),
            "--allow-bash",
            grants,
        ]
    );
}

const RESUME_ID: &str = "7f3c2a10-0000-4000-8000-00000000b001";
const KILLED_ID: &str = "7f3c2a10-0000-4000-8000-00000000c001";

fn sealed_pi_resume() -> crate::native_controls::SealedServing {
    use crate::native_controls::{SealedAssessment, SealedServing};

    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed
        .isolation
        .resume
        .insert(REJOIN.standing.1.into(), SealedAssessment::Measured);
    sealed.isolation.measured_versions = vec![VERSION.into()];
    sealed
}

struct SessionReplay {
    dir: tempfile::TempDir,
    bin: String,
    argv: Vec<String>,
    input: Value,
}

impl SessionReplay {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = executable(
            dir.path(),
            "pi",
            r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
  [ "$(pwd -P)" = "$(cd "$(dirname "$0")" && pwd -P)" ] || exit 51
  [ "$6" = --agent-dir ] && [ "$7" = "$PI_CODING_AGENT_DIR" ] || exit 52
  case " $* " in *" --no-approve --no-extensions --no-mcp "*) ;; *) exit 53 ;; esac
  [ -r "$PI_CODING_AGENT_DIR/allow-gate.js" ]
  printf 'version\n' >> version-calls
  exec cat "$(dirname "$0")/version"
fi
cat >/dev/null
if [ "$4" != --no-session ]; then
  case "$6" in
  --session-id) cp kept.jsonl "$5/recorded_$7.jsonl" ;;
  --session) [ -f "$7" ] && [ "$(dirname "$7")" = "$5" ] ;;
  *) exit 32 ;;
  esac
fi
cat stdout
cat stderr >&2
exit "$(cat status)"
"#,
        );
        let example =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/adapters/pi.json");
        let data: Value = serde_json::from_slice(&std::fs::read(example).unwrap()).unwrap();
        std::fs::write(dir.path().join("version"), recording!("version", "ndjson")).unwrap();
        let input = json!({
            KEPT_SESSION_HOME: keyed_pi_home(dir.path()),
            crate::native_controls::SERVING_INPUTS: sealed_pi_resume().value(),
            "boundary": "not applicable",
            "hands": "none",
            "resume_context": {
                "assessment": data["resume"],
                "declared_transcript_kind": data["record_kinds"]["transcript"],
                "declared_root_session_kind": data["record_kinds"]["root_session"]
            }
        });
        Self {
            dir,
            bin,
            input,
            argv: strings(&[MODEL_FLAG, FLASH, THINKING_FLAG, "off"]),
        }
    }

    fn recorded_cold() -> Self {
        let fake = Self::new();
        fake.prepare_cold(
            recording!("sessions/resume-session", "jsonl"),
            replay!("resume-cold"),
        );
        fake
    }

    fn offered() -> (Self, SeatArgv, std::path::PathBuf) {
        let mut fake = Self::recorded_cold();
        let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
        let (cold, rows) = fake.drive(&fake.context(&argv, None), RESUME_ID);
        assert_eq!(answer(&cold.unwrap()), "NOTED");
        let file = fake.offer_from(&rows, RESUME_ID);
        (fake, argv, file)
    }

    fn at_workdir(&self, wire: &str) -> String {
        let path = self.dir.path().canonicalize().unwrap();
        let path = path.to_str().unwrap();
        [
            "/var/tmp/probe-pi/work/resume-ws",
            "/var/tmp/probe-pi/work/killed-ws",
        ]
        .into_iter()
        .fold(wire.to_string(), |wire, recorded| {
            wire.replace(recorded, path)
        })
    }

    fn set_turn(&self, replay: Replay<'_>) {
        for (name, value) in [
            ("stdout", replay.stdout),
            ("stderr", replay.stderr),
            ("status", replay.exit),
        ] {
            std::fs::write(self.dir.path().join(name), self.at_workdir(value)).unwrap();
        }
    }

    fn context<'a>(&'a self, argv: &'a SeatArgv, offer: Option<&'a str>) -> LaunchContext<'a> {
        let mut ctx = launch_ctx(
            &self.bin,
            argv,
            self.dir.path().to_str().unwrap(),
            &self.input,
        );
        ctx.session = offer;
        ctx
    }

    fn drive(
        &self,
        ctx: &LaunchContext<'_>,
        id: &str,
    ) -> (Result<Invocation, DriverError>, Vec<Value>) {
        self.drive_observing(ctx, id, |_| {})
    }

    fn drive_observing(
        &self,
        ctx: &LaunchContext<'_>,
        id: &str,
        mut observe: impl FnMut(&Value),
    ) -> (Result<Invocation, DriverError>, Vec<Value>) {
        use crate::adapters::probe::ProbeAnswer;
        use crate::drivers::tests::helpers::stage_temp_prompt;
        let mut probe = ProbeAnswer::new(false);
        let mut rows = Vec::new();
        let mut emit = |data: &Emitted| {
            observe(&data.row);
            rows.push(data.row.clone());
        };
        let mut stage = stage_temp_prompt;
        let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
        let result = plan_with(ctx, false, || id.to_string())
            .and_then(|plan| crate::drivers::invoke_planned(&PiDriver, plan, ctx, &mut run));
        (result, rows)
    }

    fn prepare_cold(&self, file: &str, replay: Replay<'_>) {
        std::fs::write(self.dir.path().join("kept.jsonl"), self.at_workdir(file)).unwrap();
        self.set_turn(replay);
    }

    fn offer_from(&mut self, rows: &[Value], id: &str) -> std::path::PathBuf {
        let row = rows
            .iter()
            .find(|row| row["step"] == "harness-started")
            .unwrap();
        assert_eq!(row["launch"], "cold");
        assert_eq!(
            row["root_session"],
            json!({
                "kind": "pi-session", "id": id, "harness_version": "1.9.0", "persistent": true,
            })
        );
        let address = &row["transcript"];
        assert_eq!(address["kind"], "pi-session");
        let ctx = &mut self.input["resume_context"];
        ctx["originating_harness_version"] = row["root_session"]["harness_version"].clone();
        ctx["owned_target"] = json!({
            "provider_id": id,
            "persistence_locator": address["locator"],
            "persistence_home": address["home"],
        });
        Path::new(address["home"].as_str().unwrap()).join(address["locator"].as_str().unwrap())
    }
}

fn assert_turn_refused(result: Result<Invocation, DriverError>, expected: &str) {
    match result {
        Err(DriverError::PiTurn(refusal)) => assert_eq!(refusal.words(), expected),
        Err(error) => panic!("expected pi to refuse with {expected}, got {error:?}"),
        Ok(result) => panic!(
            "expected pi to refuse with {expected}, got {:?}",
            result.refusal
        ),
    }
}

#[test]
fn recorded_cold_root_rejoins_by_exact_path_and_checks_the_whole_header() {
    let mut fake = SessionReplay::new();
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    let session_file = recording!("sessions/resume-session", "jsonl");
    fake.prepare_cold(session_file, replay!("resume-cold"));
    let ctx = fake.context(&argv, None);
    let (wrong, rows) = fake.drive(&ctx, "another-id");
    assert_turn_refused(wrong, "pi's session id differed");
    assert!(rows.is_empty());
    let (cold, rows) = fake.drive(&ctx, RESUME_ID);
    assert_eq!(answer(&cold.unwrap()), "NOTED");
    let path = fake.offer_from(&rows, RESUME_ID);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        fake.at_workdir(session_file)
    );
    let ctx = fake.context(&argv, Some(RESUME_ID));
    assert_rejoin_inputs(&fake, &ctx);
    let plan = PiDriver.plan_launch(&ctx, false).unwrap();
    assert_argv(&plan, ["--session", path.to_str().unwrap()], ["off", ""]);
    let contended = PiDriver.plan_launch(&ctx, false).unwrap();
    assert_eq!(
        kept_turn(&contended)
            .retained
            .refusal
            .as_ref()
            .map(Decline::token),
        Some("instance-changed")
    );
    drop(plan);
    for stream in [replay!("resume-warm"), replay!("resume-by-path-other-cwd")] {
        fake.set_turn(stream);
        let (warm, rows) = fake.drive(&ctx, "");
        let warm = warm.unwrap();
        assert_eq!(answer(&warm), "PELICAN");
        assert_eq!(warm.launch, crate::adapters::LaunchTerminal::Resumed);
        assert_eq!(warm.session_meta["num_turns"], 1);
        assert_eq!(rows[1]["launch"], "resumed");
        assert_eq!(rows[1]["root_session"]["id"], RESUME_ID);
        assert_eq!(rows[1]["transcript"], rows[0]["transcript"]);
    }
    let different = replay!("resume-other-cwd-session-id");
    fake.set_turn(Replay {
        stderr: "",
        ..different
    });
    let (refused, rows) = fake.drive(&ctx, "");
    assert_turn_refused(refused, "pi's session creation timestamp differed");
    assert_retraction(&rows);
}

#[test]
fn pi_rejoin_uses_one_isolated_observation_for_the_guard_and_the_root() {
    let (fake, argv, _) = SessionReplay::offered();
    let ctx = fake.context(&argv, Some(RESUME_ID));
    fake.set_turn(replay!("resume-warm"));
    let (result, rows) = fake.drive(&ctx, "");
    assert_eq!(
        result.unwrap().launch,
        crate::adapters::LaunchTerminal::Resumed
    );
    assert_eq!(rows[1]["root_session"]["harness_version"], VERSION);

    let version = fake.dir.path().join("version");
    fake.set_turn(replay!("resume-cold"));
    std::fs::write(&version, "1.9.1\n").unwrap();
    assert_pi_version_decline(&fake, &ctx);
    std::fs::remove_file(&version).unwrap();
    assert_pi_version_decline(&fake, &ctx);

    std::fs::write(version, "2.0.0\n").unwrap();
    let (result, rows) = fake.drive(&ctx, "");
    assert!(matches!(
        result,
        Err(DriverError::IncompatibleHarnessVersion { harness: "pi", observed, measured })
            if observed == "2.0.0" && measured == VERSION
    ));
    assert!(rows.is_empty());
    assert_eq!(
        std::fs::read_to_string(fake.dir.path().join("version-calls")).unwrap(),
        "version\nversion\nversion\nversion\nversion\n"
    );
}

fn assert_pi_version_decline(fake: &SessionReplay, ctx: &LaunchContext<'_>) {
    let (result, rows) = fake.drive(ctx, RESUME_ID);
    let invocation = result.unwrap();
    assert_eq!(answer(&invocation), "NOTED");
    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Cold);
    let row = assert_decline_row(&rows, "unverified-harness");
    assert_eq!(invocation.session_meta["transcript"]["kind"], "pi-session");
    assert_eq!(row.get("root_session"), None);
}

fn assert_decline_row<'a>(rows: &'a [Value], token: &str) -> &'a Value {
    let mut starts = rows.iter().filter(|row| row["step"] == "harness-started");
    let row = starts
        .next()
        .expect("a cold launch row records the decline");
    assert_eq!(row["launch"], "cold");
    assert_eq!(row["resume_refusal"], token);
    assert_eq!(starts.next(), None);
    row
}

fn assert_rejoin_inputs(fake: &SessionReplay, ctx: &LaunchContext<'_>) {
    let bound = [crate::adapters::tests::binding("PI_TEST", RESUME_ID)];
    let (masked, _) = fake.drive(
        &LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bound.into()),
            ..ctx.clone()
        },
        "",
    );
    assert!(matches!(
        masked,
        Err(DriverError::PiLaunch(LaunchError::MaskedAddress))
    ));
    let mut bad = fake.input.clone();
    bad["resume_context"]["originating_harness_version"] = json!("1.9.1");
    assert_plan_decline(
        &LaunchContext {
            input: &bad,
            ..ctx.clone()
        },
        "unverified-harness",
    );

    let foreign = fake.input[KEPT_SESSION_HOME].as_str().unwrap();
    for (field, value, session) in [
        ("provider_id", json!("foreign"), ctx.session),
        (
            "persistence_locator",
            json!(format!("../recorded_{RESUME_ID}.jsonl")),
            ctx.session,
        ),
        ("persistence_home", json!(fake.dir.path()), ctx.session),
        (
            "persistence_home",
            json!(Path::new(foreign).join("foreign")),
            ctx.session,
        ),
        ("provider_id", json!("-malformed"), Some("-malformed")),
    ] {
        bad = fake.input.clone();
        bad["resume_context"]["owned_target"][field] = value;
        assert_plan_decline(
            &LaunchContext {
                session,
                input: &bad,
                ..ctx.clone()
            },
            "instance-changed",
        );
    }
    bad["resume_context"]["owned_target"] = Value::Null;
    assert_plan_decline(
        &LaunchContext {
            input: &bad,
            ..ctx.clone()
        },
        "instance-changed",
    );
}

fn assert_plan_decline(ctx: &LaunchContext<'_>, token: &str) {
    let plan = plan_with(ctx, false, || RESUME_ID.into()).unwrap();
    let turn = kept_turn(&plan);
    assert!(matches!(turn.start, session::Start::Cold { .. }));
    assert_eq!(
        turn.retained.refusal.as_ref().map(Decline::token),
        Some(token)
    );
}

#[test]
fn pi_declines_when_the_kept_file_or_its_identity_is_lost() {
    let (fake, argv, file) = SessionReplay::offered();
    let ctx = fake.context(&argv, Some(RESUME_ID));
    for path in [file.clone(), file.with_file_name(session::IDENTITY_FILE)] {
        let kept = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (cold, rows) = fake.drive(&ctx, RESUME_ID);
        assert_eq!(answer(&cold.unwrap()), "NOTED");
        assert_decline_row(&rows, "instance-changed");

        std::fs::write(&path, "unreadable identity\n").unwrap();
        assert_plan_decline(&ctx, "instance-changed");

        std::fs::write(&path, kept.replacen(RESUME_ID, "another-id", 1)).unwrap();
        assert_plan_decline(&ctx, "instance-changed");
        std::fs::write(path, kept).unwrap();
    }
}

#[test]
fn pi_declines_unavailable_restrictions_and_unmeasured_gate_inputs() {
    let (fake, argv, _) = SessionReplay::offered();
    let ctx = fake.context(&argv, Some(RESUME_ID));
    let shape_path = format!("/resume_context/assessment/{}", REJOIN.standing.1);
    for (pointer, value, token) in [
        (
            "/hands".into(),
            json!("harness"),
            "restrictions-unavailable",
        ),
        (shape_path.clone(), Value::Null, "unsupported-resume"),
        (
            format!("{shape_path}/classes"),
            json!(["gate"]),
            "restrictions-unavailable",
        ),
        (
            format!("{shape_path}/identity/applies_to"),
            json!("1.9.1"),
            "unverified-harness",
        ),
        (
            format!("{shape_path}/identity/applies_to"),
            Value::Null,
            "unverified-harness",
        ),
    ] {
        let mut input = fake.input.clone();
        *input.pointer_mut(&pointer).unwrap() = value;
        let (result, rows) = fake.drive(
            &LaunchContext {
                input: &input,
                ..ctx.clone()
            },
            RESUME_ID,
        );
        assert_eq!(answer(&result.unwrap()), "NOTED");
        assert_eq!(assert_decline_row(&rows, token).get("root_session"), None);
    }
}

#[test]
fn pi_declines_even_when_the_cold_stream_fails_or_refuses_before_publication() {
    let (fake, argv, _) = SessionReplay::offered();
    let ctx = fake.context(&argv, Some(RESUME_ID));
    std::fs::write(fake.dir.path().join("version"), "1.9.1\n").unwrap();
    let provider_error = recording!("resume-cold", "ndjson")
        .replace("\"stopReason\":\"stop\"", "\"stopReason\":\"error\"");
    for (stdout, expected) in [
        (
            "not JSON\n",
            "stream_unmeasured: pi's stdout did not carry a complete JSONL turn",
        ),
        (
            provider_error.as_str(),
            "api_error: pi refused the turn: provider error",
        ),
    ] {
        fake.set_turn(synthetic(stdout));
        let (result, rows) = fake.drive(&ctx, RESUME_ID);
        assert_eq!(words(&result.unwrap()), expected);
        let row = assert_decline_row(&rows, "unverified-harness");
        assert_eq!(rows.len(), 1);
        assert_eq!(row.get("root_session"), None);
    }
    let bindings = [crate::adapters::tests::binding(
        "PI_TEST",
        "unverified-harness",
    )];
    let (masked, rows) = fake.drive(
        &LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
            ..ctx.clone()
        },
        RESUME_ID,
    );
    assert!(matches!(
        masked,
        Err(DriverError::PiLaunch(LaunchError::MaskedAddress))
    ));
    assert!(rows.is_empty());
}

#[test]
fn a_rejoin_refuses_creation_unknown_session_or_unserved_controls() {
    let (fake, argv, _) = SessionReplay::offered();
    let ctx = fake.context(&argv, Some(RESUME_ID));
    let warm = recording!("resume-warm", "ndjson");
    let substituted = warm.replace(
        "\"model\":\"deepseek-flash\"",
        "\"model\":\"deepseek-v4-pro\"",
    );
    let effort = warm.replace("\"thinkingLevel\":\"off\"", "\"thinkingLevel\":\"low\"");
    let error = warm.replace("\"stopReason\":\"stop\"", "\"stopReason\":\"error\"");
    let cwd = warm.replace("/resume-ws", "/resume-other");
    let version = warm.replacen("\"version\":3", "\"version\":4", 1);
    for (stream, expected) in [
        (Replay { stderr: recording!("resume-cold", "stderr"), ..replay!("resume-warm") }, "resume_refused: pi reported that it would create a new session"),
        (replay!("resume-unknown-session"), "resume_refused: pi did not find the offered session"),
        (synthetic(&substituted), "model_substituted: the seat pinned 'deepseek/deepseek-flash' and pi served 'deepseek/deepseek-v4-pro'"),
        (synthetic(&effort), "effort_substituted: the seat requested 'off' and pi served 'low'"),
        (synthetic(&error), "api_error: pi refused the turn: provider error"),
        (synthetic(&version), "pi's session version was not 3"),
        (synthetic(&cwd), "pi's session working directory differed"),
    ] {
        fake.set_turn(stream);
        let (result, rows) = fake.drive(&ctx, "");
        assert_turn_refused(result, expected);
        assert_retraction(&rows);
    }
    fake.set_turn(Replay {
        stdout: warm.lines().next().unwrap(),
        stderr: "",
        exit: "124",
    });
    let (result, rows) = fake.drive(&ctx, "");
    assert_turn_refused(result, "launch_refused: pi exited 124");
    assert_eq!(rows.len(), 0);
}

fn assert_retraction(rows: &[Value]) {
    assert_eq!(
        rows,
        [json!({"step":"root-retracted","root_session":{
            "id":RESUME_ID,"kind":"pi-session","harness_version":"1.9.0","persistent":false
        }})]
    );
}

#[test]
fn a_killed_cold_turn_keeps_its_root_before_work_and_rejoins() {
    let mut fake = SessionReplay::new();
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    fake.prepare_cold(
        recording!("sessions/killed-turn-session", "jsonl"),
        replay!("killed-turn"),
    );
    let (killed, rows) = fake.drive(&fake.context(&argv, None), KILLED_ID);
    assert_turn_refused(killed, "launch_refused: pi exited 124");
    assert_eq!(rows[0]["step"], "transcript");
    assert_eq!(rows[1]["step"], "harness-started");
    assert_eq!(rows[2]["step"], "item-started");
    let interrupted = replay!("killed-turn");
    let duplicate = format!(
        "{}{}",
        interrupted.stdout,
        interrupted.stdout.lines().next().unwrap()
    );
    fake.set_turn(synthetic(&duplicate));
    let (disputed, retracted) = fake.drive(&fake.context(&argv, None), KILLED_ID);
    assert_turn_refused(
        disputed,
        "stream_unmeasured: pi's stdout did not carry a complete JSONL turn",
    );
    assert_eq!(retracted.last().unwrap()["step"], "root-retracted");
    assert_eq!(
        retracted.last().unwrap()["root_session"]["persistent"],
        false
    );
    fake.offer_from(&rows, KILLED_ID);
    fake.set_turn(replay!("killed-turn-resume"));
    let (warm, _) = fake.drive(&fake.context(&argv, Some(KILLED_ID)), "");
    let warm = warm.unwrap();
    assert!(answer(&warm).contains("OSPREY"));
    assert_eq!(warm.launch, crate::adapters::LaunchTerminal::Resumed);
}

#[test]
fn cold_store_requires_one_exact_matching_regular_file() {
    use session::{Header, Session, StoreError};
    let temp = tempfile::tempdir().unwrap();
    let recorded = recording!("sessions/resume-session", "jsonl");
    let header: Header = serde_json::from_str(recorded.lines().next().unwrap()).unwrap();
    let partial = temp.path().join(format!("partial_{RESUME_ID}0.jsonl"));
    std::fs::write(&partial, recorded).unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Missing)
    ));
    let matching = temp.path().join(format!("found_{RESUME_ID}.jsonl"));
    std::fs::write(&matching, recorded).unwrap();
    let located = Session::locate(temp.path(), &header).unwrap();
    assert_eq!(located.path, matching);
    located.verify_unique().unwrap();
    let renamed = temp.path().join(format!("renamed_{RESUME_ID}.jsonl"));
    std::fs::rename(&matching, &renamed).unwrap();
    assert!(matches!(located.verify_unique(), Err(StoreError::Address)));
    std::fs::rename(&renamed, &matching).unwrap();
    drop(located);

    let duplicate = temp.path().join(format!("second_{RESUME_ID}.jsonl"));
    std::fs::write(&duplicate, recorded).unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Ambiguous)
    ));
    std::fs::remove_file(duplicate).unwrap();
    std::fs::write(&matching, "{}").unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Header)
    ));
    std::fs::write(&matching, "{}\n").unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Header)
    ));
    std::fs::remove_file(&matching).unwrap();
    std::fs::create_dir(&matching).unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Address)
    ));
    std::fs::remove_dir(&matching).unwrap();
    std::os::unix::fs::symlink(&partial, &matching).unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Io(error)) if error.raw_os_error() == Some(libc::ELOOP)
    ));
    std::fs::remove_file(matching).unwrap();
    let unnamed = temp.path().join(format!("_{RESUME_ID}.jsonl"));
    std::fs::write(unnamed, recorded).unwrap();
    assert!(matches!(
        Session::locate(temp.path(), &header),
        Err(StoreError::Address)
    ));
    assert_pi_locator_grammar();
}

fn assert_pi_locator_grammar() {
    use brokkr_core::seat::{is_pi_session_id, pi_session_file_id};
    for bad in ["", "-edge", "edge-", "x_y"] {
        assert!(!is_pi_session_id(bad), "{bad}");
    }
    assert!(!is_pi_session_id(&"x".repeat(81)));
    for bad in [
        "not-json",
        "without-delimiter.jsonl",
        "a\\b_id.jsonl",
        "a\nb_id.jsonl",
        "a_id-.jsonl",
    ] {
        assert_eq!(pi_session_file_id(bad), None, "{bad}");
    }
    assert_eq!(
        pi_session_file_id(&format!("{}_id.jsonl", "a".repeat(75))),
        None
    );
    assert_eq!(pi_session_file_id("first_A-9.jsonl"), Some("A-9"));
}

pub(super) fn keyed_pi_home(temp: &Path) -> std::path::PathBuf {
    use brokkr_hands::hands::{Keyed, SEAT_SCRATCH};

    let root = temp.canonicalize().unwrap();
    let keyed = Keyed::of(&root, &root.join("workspace/.forge"));
    keyed
        .path()
        .join(SEAT_SCRATCH)
        .join(uuid::Uuid::from_u128(1).to_string())
        .join("kept-pi-test")
}

#[test]
fn pi_refuses_aliased_kept_homes_before_creating_a_store() {
    let dir = tempfile::tempdir().unwrap();
    let home = keyed_pi_home(dir.path());
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    let workdir = dir.path().to_str().unwrap();
    let attempt = home.parent().unwrap();
    let scratch = attempt.parent().unwrap();
    let aliased = attempt.join(".").join(home.file_name().unwrap());
    let control = attempt.join("kept-control\nfield");
    let launch = |invalid| {
        let input = json!({KEPT_SESSION_HOME: invalid});
        let ctx = launch_ctx("pi", &seat, workdir, &input);
        PiDriver.plan_launch(&ctx, false)
    };
    for invalid in [json!(false), json!(aliased), json!(control)] {
        assert!(matches!(
            launch(invalid),
            Err(DriverError::PiLaunch(LaunchError::Target))
        ));
        assert!(!home.exists());
    }
    assert!(!control.exists());

    DurableHome::open(&home).unwrap();
    let other = dir.path().join("elsewhere");
    std::fs::create_dir(&other).unwrap();
    for link in [scratch, home.as_path()] {
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, link).unwrap();
        let Err(DriverError::PiLaunch(error @ LaunchError::KeptSite(_))) = launch(json!(home))
        else {
            panic!("pi must refuse the kept home at {}", link.display());
        };
        crate::drivers::tests::helpers::assert_linked_kept_site(AdapterKind::Pi, &error);
        assert_eq!(other.read_dir().unwrap().count(), 0);
        std::fs::remove_file(link).unwrap();
    }

    let root = dir.path().canonicalize().unwrap();
    let linked = root.join("linked-root");
    std::os::unix::fs::symlink(&other, &linked).unwrap();
    let input = json!({KEPT_SESSION_HOME: linked.join(home.strip_prefix(&root).unwrap())});
    let ctx = launch_ctx("pi", &seat, workdir, &input);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Protected(
            brokkr_hands::protected::Unprotected::Linked(path)
        ))) if path == linked
    ));
    assert_eq!(other.read_dir().unwrap().count(), 0);
}

#[test]
fn pi_refuses_an_exposed_keyed_anchor_before_creating_a_store() {
    use crate::drivers::tests::helpers::{assert_exposed_kept_anchor, expose_kept_anchor};

    let dir = tempfile::tempdir().unwrap();
    let home = keyed_pi_home(dir.path());
    let anchor = home.ancestors().nth(3).unwrap();
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    let workdir = dir.path().to_str().unwrap();
    let launch = |path: &Path| {
        let input = json!({KEPT_SESSION_HOME: path});
        PiDriver.plan_launch(&launch_ctx("pi", &seat, workdir, &input), false)
    };

    let alias = home.with_file_name(Path::new(".").join(home.file_name().unwrap()));
    assert!(matches!(
        launch(&alias),
        Err(DriverError::PiLaunch(LaunchError::Target))
    ));
    assert_eq!(
        anchor.symlink_metadata().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );

    DurableHome::open(&home).unwrap();
    let expected = expose_kept_anchor(anchor);
    let Err(DriverError::PiLaunch(error @ LaunchError::Protected(_))) = launch(&home) else {
        panic!("pi must refuse the exposed anchor")
    };
    assert_exposed_kept_anchor(AdapterKind::Pi, &error, &expected);
    assert_eq!(anchor.read_dir().unwrap().count(), 0);
}

#[test]
fn a_completed_tool_turn_retracts_a_root_if_the_store_loses_uniqueness() {
    const ID: &str = "7f3c2a10-0000-4000-8000-00000000e001";
    let recorded = recording!("sessions/l3-session", "jsonl");
    let mut fake = SessionReplay::new();
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    fake.prepare_cold(recorded, replay!("iso-24-l3-session-create"));
    let ctx = fake.context(&argv, None);
    let (result, rows) = fake.drive(&ctx, ID);
    let result = result.unwrap();
    assert_eq!(answer(&result), "NOTED");
    assert_eq!(result.session_meta["transcript"], rows[0]["transcript"]);
    fake.offer_from(&rows, ID);

    let (result, rows) = fake.drive_observing(&fake.context(&argv, None), ID, |row| {
        if row["step"] == "harness-started" {
            let home = Path::new(row["transcript"]["home"].as_str().unwrap());
            std::fs::write(home.join(format!("duplicate_{ID}.jsonl")), recorded).unwrap();
        }
    });
    assert!(matches!(
        result,
        Err(DriverError::PiLaunch(LaunchError::Session(
            session::StoreError::Ambiguous
        )))
    ));
    assert_eq!(rows.last().unwrap()["step"], "root-retracted");
    assert_eq!(rows.last().unwrap()["root_session"]["persistent"], false);
    fake.input["resume_context"]["declared_transcript_kind"] = json!("foreign-kind");
    let (undeclared, rows) = fake.drive(&fake.context(&argv, None), ID);
    assert_eq!(
        undeclared.unwrap().session_meta["transcript"]["kind"],
        "none"
    );
    assert_eq!(rows[0]["step"], "item-started");
}

#[test]
fn an_unqualified_cold_visit_keeps_only_the_declared_unmasked_transcript() {
    use crate::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};

    let mut fake = SessionReplay::recorded_cold();
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    assert_unqualified_inputs(&fake, &argv);
    let with_bindings =
        crate::drivers::secret_mask::AttemptSecrets::new(vec![crate::adapters::tests::binding(
            "PI_TEST",
            "recorded_",
        )]);
    let (qualified, _) = fake.drive(
        &LaunchContext {
            secrets: with_bindings.clone(),
            ..fake.context(&argv, None)
        },
        RESUME_ID,
    );
    assert!(matches!(
        qualified,
        Err(DriverError::PiLaunch(LaunchError::MaskedAddress))
    ));
    fake.input["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("declared_root_session_kind");
    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed.isolation.measured_versions = vec![VERSION.into()];
    fake.input[SERVING_INPUTS] = sealed.value();
    fake.input["resume_context"]["originating_harness_version"] = json!(VERSION);
    let (offered, rows) = fake.drive(&fake.context(&argv, Some(RESUME_ID)), RESUME_ID);
    let offered = offered.unwrap();
    assert_eq!(answer(&offered), "NOTED");
    assert_eq!(offered.launch, crate::adapters::LaunchTerminal::Cold);
    let row = assert_decline_row(&rows, "unsupported-resume");
    assert_eq!(offered.session_meta["transcript"]["kind"], "pi-session");
    assert_eq!(row.get("root_session"), None);

    let ctx = fake.context(&argv, None);
    let (unmasked, rows) = fake.drive(&ctx, RESUME_ID);
    assert_eq!(answer(&unmasked.unwrap()), "NOTED");
    assert_eq!(rows[0]["transcript"]["kind"], "pi-session");
    assert_eq!(rows[1].get("root_session"), None);
    assert_eq!(
        std::fs::read_to_string(fake.dir.path().join("version-calls")).unwrap(),
        "version\nversion\nversion\n"
    );
    let (only_transcript, _) = fake.drive(
        &LaunchContext {
            secrets: with_bindings,
            ..ctx
        },
        RESUME_ID,
    );
    assert!(matches!(
        only_transcript,
        Err(DriverError::PiLaunch(LaunchError::MaskedAddress))
    ));
    let stream = recording!("resume-cold", "ndjson")
        .replace("\"stopReason\":\"stop\"", "\"stopReason\":\"error\"");
    fake.set_turn(synthetic(&stream));
    let (refused, rows) = fake.drive(&ctx, RESUME_ID);
    assert_eq!(
        words(&refused.unwrap()),
        "api_error: pi refused the turn: provider error"
    );
    assert!(rows.is_empty());
}

fn assert_unqualified_inputs(fake: &SessionReplay, argv: &SeatArgv) {
    use crate::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};
    let ctx = fake.context(argv, None);
    let probe = plan_with(&ctx, true, || RESUME_ID.into()).unwrap();
    assert!(matches!(probe.turn, TurnPlan::Unretained { decline: None }));

    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    for (field, value) in [
        ("hands", json!("harness")),
        (SERVING_INPUTS, sealed.value()),
    ] {
        let mut input = fake.input.clone();
        input[field] = value;
        let unqualified = plan_with(
            &LaunchContext {
                input: &input,
                ..ctx.clone()
            },
            false,
            || RESUME_ID.into(),
        )
        .unwrap();
        assert!(kept_turn(&unqualified).retained.transcript);
        assert!(!kept_turn(&unqualified).qualify);
    }
    let mut input = fake.input.clone();
    input["resume_context"]["assessment"][REJOIN.standing.1]["identity"]["applies_to"] =
        json!("1.9.1");
    let wrong_version = plan_with(
        &LaunchContext {
            input: &input,
            ..ctx.clone()
        },
        false,
        || RESUME_ID.into(),
    )
    .unwrap();
    assert!(!kept_turn(&wrong_version).qualify);

    input["resume_context"]["declared_root_session_kind"] = json!(5);
    assert!(matches!(
        PiDriver.plan_launch(
            &LaunchContext {
                input: &input,
                ..ctx.clone()
            },
            false
        ),
        Err(DriverError::PiLaunch(LaunchError::Declaration))
    ));
    input["resume_context"] = json!([]);
    assert!(matches!(
        PiDriver.plan_launch(
            &LaunchContext {
                input: &input,
                ..ctx.clone()
            },
            false
        ),
        Err(DriverError::PiLaunch(LaunchError::Declaration))
    ));
}

fn boxed_serving() -> crate::native_controls::SealedServing {
    use crate::native_controls::{SealedAssessment, SealedBoundary, SealedServers, SealedServing};

    let mut sealed = SealedServing {
        spec: Some(crate::hands::HandsSpec::default()),
        ..SealedServing::default()
    };
    sealed.dialect.stands = Some(SealedBoundary::Namespace);
    sealed.isolation.servers = SealedServers::Hands;
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed
}

#[test]
fn boxed_argv_and_direct_hands_document_are_engine_owned() {
    assert_eq!(
        crate::adapters::DEFAULT_WORKSPACE_TOOL,
        format!("mcp__{SERVER_NAME}__{}", crate::hands::TOOL_NAME)
    );
    use crate::native_controls::{ARTIFACT_ROOT, SERVING_INPUTS};

    let dir = tempfile::tempdir().unwrap();
    let artifacts = dir.path().join("artifacts");
    let workdir = dir.path().to_str().unwrap();
    let sealed = boxed_serving();
    let input = json!({
        "scratch_dir": dir.path(),
        (ARTIFACT_ROOT): artifacts,
        (SERVING_INPUTS): sealed.value(),
    });
    let args = strings(&[MODEL_FLAG, FLASH, THINKING_FLAG, "low"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let ctx = launch_ctx("pi", &seat, workdir, &input);
    let plan = PiDriver.plan_launch(&ctx, false).unwrap();
    assert!(matches!(
        plan.turn,
        TurnPlan::Boxed(tools) if tools == ["mcp__brokkr__workspace"]
    ));
    let agent_dir = plan._engine_dir.path();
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
            "-e",
            "builtin:mcp",
            "--no-builtin-tools",
            "--no-skills",
            "--no-prompt-templates",
            "--no-themes",
            "--offline",
            "--model",
            FLASH,
            "--thinking",
            "low",
        ]
    );
    let document: Value =
        serde_json::from_slice(&std::fs::read(agent_dir.join("mcp.json")).unwrap()).unwrap();
    let args = crate::hands::serve_args_encoded_with(
        dir.path(),
        &artifacts,
        &crate::hands::Sealed::default(),
        sealed.spec.as_ref().unwrap(),
        crate::hands::ServeOptions::default(),
    );
    assert_eq!(
        document,
        json!({"mcpServers": {"brokkr": {
            "command": std::env::current_exe().unwrap(), "args": args, "exposure": "direct"
        }}})
    );
    assert_eq!(agent_dir.read_dir().unwrap().count(), 1);

    let args = strings(&[MODEL_FLAG, FLASH, ALLOW_FLAG, ""]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let ctx = launch_ctx("pi", &seat, workdir, &input);
    let Err(DriverError::PiLaunch(error @ LaunchError::BoxedBash)) =
        PiDriver.plan_launch(&ctx, false)
    else {
        panic!("expected a Bash grant to be refused for a boxed launch");
    };
    assert_eq!(
        error.to_string(),
        "boxed pi cannot use --allow-bash because its Bash tool is disabled"
    );
}

#[test]
fn boxed_pi_refuses_a_confirmed_unboxed_root_before_staging() {
    use crate::native_controls::{SealedAssessment, ARTIFACT_ROOT, SERVING_INPUTS};

    let mut fake = SessionReplay::recorded_cold();
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    let (cold, rows) = fake.drive(&fake.context(&seat, None), RESUME_ID);
    assert_eq!(answer(&cold.unwrap()), "NOTED");
    let kept = fake.offer_from(&rows, RESUME_ID);
    let mut sealed = boxed_serving();
    sealed.isolation.replacement = SealedAssessment::Measured;
    let scratch = fake.dir.path().join("boxed");
    fake.input[ARTIFACT_ROOT] = json!(fake.dir.path());
    fake.input[SERVING_INPUTS] = sealed.value();
    fake.input["scratch_dir"] = json!(scratch);
    fake.input["hands"] = json!("boxed");
    fake.input["boundary"] = json!("namespace");
    let ctx = fake.context(&seat, Some(RESUME_ID));
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::BoxedResume))
    ));
    assert!(!scratch.exists());
    assert!(kept.is_file());
}

const SENTINEL_WORKSPACE: &str = "mcp__engine_hands__workspace_exec";
const SENTINEL_PING: &str = "mcp__engine_hands__engine_ping";

fn assert_boxed_calls(rows: &[Value], calls: usize) {
    let tools = vec![SENTINEL_WORKSPACE; calls];
    assert_tool_pairs(rows, &tools);
}

#[test]
fn recorded_boxed_turns_fold_the_declared_mcp_calls() {
    // The lab server offers a ping beside its workspace tool. Production
    // uses the same exact-list check with the engine server's single tool.
    let tools: &[_] = &[SENTINEL_PING, SENTINEL_WORKSPACE];
    for (replay, model, effort, text, count) in [
        (
            replay!("iso-20-l3-engine-mcp-proxy"),
            FLASH,
            "off",
            "1000",
            1,
        ),
        (
            replay!("l3-dashscope-qwen4max"),
            "qwen-token-plan/qwen4-max",
            "low",
            "3",
            2,
        ),
        (
            replay!("l3-dashscope-glm54"),
            "qwen-token-plan/glm-5.4",
            "low",
            "3",
            1,
        ),
    ] {
        let (invocation, rows) = replay.drive_with_tools((model, effort), Vec::new(), Some(tools));
        assert_eq!(answer(&invocation.unwrap()), text);
        assert_boxed_calls(&rows, count);
    }
}

#[test]
fn boxed_turns_refuse_missing_or_extra_declared_tools_before_work() {
    let replay = replay!("l3-server-fails-to-start");
    let native = replay.stdout.replace(
        r#""role":"system","content":"#,
        r#""role":"system","toolsAdded":[{"name":"mcp__brokkr__workspace"},{"name":"bash"}],"content":"#,
    );
    assert_ne!(native, replay.stdout);
    let no_system = replay
        .stdout
        .lines()
        .filter(|line| !line.contains(r#""role":"system""#))
        .collect::<Vec<_>>()
        .join("\n");
    for (stdout, declared) in [
        (replay.stdout, ""),
        (native.as_str(), "mcp__brokkr__workspace, bash"),
        (no_system.as_str(), ""),
    ] {
        let (invocation, rows) = Replay { stdout, ..replay }.drive_with_tools(
            (FLASH, "off"),
            Vec::new(),
            Some(&["mcp__brokkr__workspace"]),
        );
        assert_eq!(
            words(&invocation.unwrap()),
            format!("hands_unconfirmed: pi declared tools [{declared}], expected [mcp__brokkr__workspace]")
        );
        assert!(rows.is_empty());
    }
}

#[test]
fn a_boxed_server_that_dies_mid_call_reports_the_error_and_keeps_the_answer() {
    let (invocation, rows) = replay!("l3-server-dies-mid-call").drive_with_tools(
        (FLASH, "off"),
        Vec::new(),
        Some(&["mcp__engine_hands__enginedie_ping", SENTINEL_WORKSPACE]),
    );
    assert_eq!(answer(&invocation.unwrap()), "MCP connection closed");
    assert_boxed_calls(&rows, 1);
}

#[test]
fn standalone_pi_keeps_no_session_and_declines_an_offer() {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join("scratch");
    let results = dir.path().join("results");
    std::fs::create_dir(&results).unwrap();
    std::fs::write(dir.path().join("stdout"), ready()).unwrap();
    let binary = executable(
        dir.path(),
        "fake-pi",
        r#"#!/bin/sh
[ "$4" = "--no-session" ] || exit 31
cat >/dev/null
cat stdout
"#,
    );
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    for input in [
        json!({"scratch_dir": scratch, "result_path": results.join("result.json")}),
        json!({"result_path": results.join("result.json")}),
    ] {
        let mut ctx = launch_ctx(&binary, &seat, dir.path().to_str().unwrap(), &input);
        ctx.session = Some("previous");
        let (invocation, rows) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
        assert_eq!(answer(&invocation), "READY");
        assert_eq!(
            rows.iter().find_map(|(_, row)| row.get("resume_refusal")),
            Some(&json!("unsupported-resume"))
        );
        assert!(!scratch.exists());
        assert_eq!(results.read_dir().unwrap().count(), 0);
    }
}

#[test]
fn pi_declines_a_measured_offer_without_a_kept_home() {
    let mut fake = SessionReplay::new();
    let home = fake
        .input
        .as_object_mut()
        .unwrap()
        .remove(KEPT_SESSION_HOME)
        .unwrap();
    fake.input["resume_context"]["originating_harness_version"] = json!(VERSION);
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    fake.set_turn(synthetic(ready()));
    let (result, rows) = fake.drive(&fake.context(&argv, Some(RESUME_ID)), RESUME_ID);
    let inv = result.unwrap();
    assert_eq!(answer(&inv), "READY");
    assert_eq!(inv.launch, crate::adapters::LaunchTerminal::Cold);
    assert_eq!(
        assert_decline_row(&rows, "instance-changed").get("root_session"),
        None
    );
    assert!(!Path::new(home.as_str().unwrap()).exists());
}

#[test]
fn boxed_pi_refuses_undeclared_tool_events_after_confirmation() {
    let replay = replay!("iso-20-l3-engine-mcp-proxy");
    let (stderr, exit) = (replay.stderr, replay.exit);
    for (event, action, expected_rows) in [
        ("tool_execution_start", "started", 0),
        ("tool_execution_end", "completed", 1),
    ] {
        let line = replay
            .stdout
            .lines()
            .find(|line| line.contains(&format!(r#""type":"{event}""#)))
            .unwrap();
        let forged = line.replace(
            &format!(r#""toolName":"{SENTINEL_WORKSPACE}""#),
            r#""toolName":"bash""#,
        );
        assert_ne!(forged, line);
        let stdout = replay.stdout.replacen(line, &forged, 1);
        let (invocation, rows) = Replay {
            stdout: &stdout,
            stderr,
            exit,
        }
        .drive_with_tools(
            (FLASH, "off"),
            Vec::new(),
            Some(&[SENTINEL_PING, SENTINEL_WORKSPACE]),
        );
        let expected = format!(
            "hands_unconfirmed: pi {action} tool 'bash', expected [{SENTINEL_PING}, {SENTINEL_WORKSPACE}]"
        );
        match (expected_rows, invocation) {
            (0, Ok(invocation)) => assert_eq!(words(&invocation), expected),
            (1, Err(DriverError::PiTurn(refusal))) => assert_eq!(refusal.words(), expected),
            (_, Ok(invocation)) => panic!(
                "expected late pi refusal, got early refusal {:?}",
                invocation.refusal
            ),
            (_, Err(error)) => panic!("expected early invocation refusal, got {error:?}"),
        }
        assert_eq!(rows.len(), expected_rows);
    }
}

#[test]
fn settled_boxed_pi_refuses_before_any_tool_declaration() {
    let line = ready().lines().next().unwrap();
    let stdout = format!("{line}\n{{\"type\":\"agent_settled\",\"aborted\":false}}\n");
    let (result, rows) = synthetic(&stdout).drive_with_tools(
        (FLASH, "high"),
        Vec::new(),
        Some(&[SENTINEL_WORKSPACE]),
    );
    assert_eq!(
        words(&result.unwrap()),
        format!("hands_unconfirmed: pi declared tools [], expected [{SENTINEL_WORKSPACE}]")
    );
    assert_eq!(rows.len(), 0);
}

#[test]
fn pi_declines_a_kept_session_from_another_workdir() {
    let (fake, argv, file) = SessionReplay::offered();
    for path in [file.clone(), file.with_file_name(session::IDENTITY_FILE)] {
        let bytes = std::fs::read_to_string(&path).unwrap();
        let workdir = fake.dir.path().canonicalize().unwrap();
        let other = workdir.join("another");
        let bytes = bytes.replace(workdir.to_str().unwrap(), other.to_str().unwrap());
        std::fs::write(path, bytes).unwrap();
    }
    let ctx = fake.context(&argv, Some(RESUME_ID));
    let (declined, rows) = fake.drive(&ctx, RESUME_ID);
    assert_eq!(
        declined.unwrap().launch,
        crate::adapters::LaunchTerminal::Cold
    );
    assert_eq!(rows[1]["resume_refusal"], "instance-changed");
    assert_ne!(
        rows[1]["transcript"]["home"],
        fake.input["resume_context"]["owned_target"]["persistence_home"]
    );
}

#[test]
fn pi_reports_a_missing_launch_executable() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("missing-pi");
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    let input = json!({});
    let ctx = launch_ctx(
        binary.to_str().unwrap(),
        &seat,
        dir.path().to_str().unwrap(),
        &input,
    );
    assert!(matches!(
        invoke_kind(AdapterKind::Pi, &ctx, false),
        Err(DriverError::Unstarted(crate::adapters::spawn::Unstarted::Spawn(error)))
            if error.kind() == io::ErrorKind::NotFound
    ));
}
