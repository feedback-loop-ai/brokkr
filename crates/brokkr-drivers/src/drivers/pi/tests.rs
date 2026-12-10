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
        let mut fold = fold::Fold::new(pin, effort, None);
        let turn = streamed_lines(
            child,
            &mut fold,
            |fold, bytes| fold.read(bytes, &mut |_, row: &Emitted| rows.push(row.row.clone())),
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
        (format!("{}\n{{\"type\":\"agent_settled\",\"aborted\":false}}\n", READY.lines().next().unwrap()), "answer_missing: pi completed no assistant answer"),
        ("junk\n".to_owned(), "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"),
        (READY.lines().next().unwrap().to_owned(), "stream_unmeasured: pi's stdout did not carry a complete JSONL turn"),
    ] {
        let binding = crate::adapters::tests::binding("PI_TEST", "private-abort-reason");
        let (invocation, _) = synthetic(&stdout).drive((FLASH, "high"), &[binding]);
        assert_eq!(words(&invocation.unwrap()), expected);
    }
    let duplicate = format!("{}\n{READY}", READY.lines().next().unwrap());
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
    assert!(driver.supports_resume());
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
        assert_eq!(
            agent_dir.parent().unwrap(),
            dir.path().join("scratch").canonicalize().unwrap()
        );
        assert_ne!(previous.as_deref(), Some(agent_dir));
        previous = Some(agent_dir.to_path_buf());
        let gate = agent_dir.join(GATE_FILE);
        assert_eq!(std::fs::read_to_string(&gate).unwrap(), GATE);
        assert_eq!(agent_dir.read_dir().unwrap().count(), 1);
        let session::Start::Cold { id, .. } = &plan.start else {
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
    let pin = seat(&[MODEL_FLAG, FLASH]);
    let invalid_path = std::ffi::OsStr::from_bytes(b"\xff");
    let store = tempfile::tempdir().unwrap();
    let start = session::Start::cold(store.path(), "id".into()).unwrap();
    assert!(matches!(
        Controls::read(&pin)
            .unwrap()
            .command("unused", Path::new(invalid_path), &start),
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
        let mut fold = fold::Fold::new(FLASH, "high", None);
        for line in READY.lines() {
            fold.read(line.as_bytes(), &mut |_, _| {});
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

fn assert_argv(plan: &PiPlan, session: [&str; 2], [effort, grants]: [&str; 2]) {
    let dir = plan._engine_dir.path();
    assert_eq!(
        &plan.command[1..],
        [
            "-p",
            "--mode",
            "json",
            "--session-dir",
            plan.start.home().to_str().unwrap(),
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
[ "$1" != --version ] || exec cat "$(dirname "$0")/version"
cat >/dev/null
case "$6" in
--session-id) cp kept.jsonl "$5/recorded_$7.jsonl" ;;
--session) [ -f "$7" ] && [ "$(dirname "$7")" = "$5" ] ;;
*) exit 32 ;;
esac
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
            PI_SESSION_ROOT: dir.path().join("scratch"),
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

    fn set_turn(&self, replay: Replay<'_>) {
        for (name, value) in [
            ("stdout", replay.stdout),
            ("stderr", replay.stderr),
            ("status", replay.exit),
        ] {
            std::fs::write(self.dir.path().join(name), value).unwrap();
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
            .and_then(|plan| PiDriver.execute(plan, ctx, &mut run));
        (result, rows)
    }

    fn prepare_cold(&self, file: &str, replay: Replay<'_>) {
        std::fs::write(self.dir.path().join("kept.jsonl"), file).unwrap();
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
        _ => panic!("expected pi to refuse with {expected}"),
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
    assert_eq!(std::fs::read_to_string(&path).unwrap(), session_file);
    let ctx = fake.context(&argv, Some(RESUME_ID));
    assert_rejoin_inputs(&fake, &ctx);
    let plan = PiDriver.plan_launch(&ctx, false).unwrap();
    assert_argv(&plan, ["--session", path.to_str().unwrap()], ["off", ""]);
    assert!(matches!(
        PiDriver.plan_launch(&ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Session(
            session::StoreError::Locked(_)
        )))
    ));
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
    assert!(rows.is_empty());
}

fn assert_rejoin_inputs(fake: &SessionReplay, ctx: &LaunchContext<'_>) {
    assert_bad_store_identity(fake, ctx);
    let mut bad = fake.input.clone();
    bad["resume_context"]["originating_harness_version"] = json!("1.9.1");
    assert!(matches!(
        PiDriver.plan_launch(
            &LaunchContext {
                input: &bad,
                ..*ctx
            },
            false
        ),
        Err(DriverError::PiLaunch(LaunchError::Resume))
    ));
    let foreign = fake
        .dir
        .path()
        .join("scratch")
        .canonicalize()
        .unwrap()
        .join("foreign");
    for (field, value, session) in [
        ("provider_id", json!("foreign"), ctx.session),
        (
            "persistence_locator",
            json!(format!("../recorded_{RESUME_ID}.jsonl")),
            ctx.session,
        ),
        ("persistence_home", json!(fake.dir.path()), ctx.session),
        ("persistence_home", json!(foreign), ctx.session),
        ("provider_id", json!("-malformed"), Some("-malformed")),
    ] {
        bad = fake.input.clone();
        bad["resume_context"]["owned_target"][field] = value;
        assert!(matches!(
            PiDriver.plan_launch(
                &LaunchContext {
                    session,
                    input: &bad,
                    ..*ctx
                },
                false
            ),
            Err(DriverError::PiLaunch(LaunchError::Session(
                session::StoreError::Address
            )))
        ));
    }
    bad["resume_context"]["owned_target"] = Value::Null;
    assert!(matches!(
        PiDriver.plan_launch(
            &LaunchContext {
                input: &bad,
                ..*ctx
            },
            false
        ),
        Err(DriverError::PiLaunch(LaunchError::Target))
    ));
}

fn assert_bad_store_identity(fake: &SessionReplay, ctx: &LaunchContext<'_>) {
    let owned = &fake.input["resume_context"]["owned_target"];
    let sidecar =
        Path::new(owned["persistence_home"].as_str().unwrap()).join(session::IDENTITY_FILE);
    let kept = std::fs::read_to_string(&sidecar).unwrap();
    std::fs::write(&sidecar, kept.trim_end()).unwrap();
    assert!(matches!(
        PiDriver.plan_launch(ctx, false),
        Err(DriverError::PiLaunch(LaunchError::Session(
            session::StoreError::Header
        )))
    ));
    std::fs::write(sidecar, kept).unwrap();
}

#[test]
fn a_rejoin_refuses_creation_unknown_session_or_unserved_controls() {
    let mut fake = SessionReplay::recorded_cold();
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    let (cold, rows) = fake.drive(&fake.context(&argv, None), RESUME_ID);
    assert_eq!(answer(&cold.unwrap()), "NOTED");
    fake.offer_from(&rows, RESUME_ID);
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
        assert!(rows.is_empty());
    }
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
    assert_store_root_refusals(temp.path());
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

fn assert_store_root_refusals(temp: &Path) {
    use session::{root, StoreError};
    let file = temp.join("file");
    std::fs::write(&file, "").unwrap();
    let link = temp.join("link");
    std::os::unix::fs::symlink(temp, &link).unwrap();
    for bad in [file, link.join("child"), link, temp.join("bad\nname")] {
        assert!(matches!(root(&bad), Err(StoreError::Address)));
    }
    assert!(matches!(
        root(&temp.join("x".repeat(300))),
        Err(StoreError::Io(error)) if error.raw_os_error() == Some(libc::ENAMETOOLONG)
    ));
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
    let mut fake = SessionReplay::recorded_cold();
    let argv = SeatArgv::parse_for(AdapterKind::Pi, &fake.argv);
    assert_unqualified_inputs(&fake, &argv);
    let masked = crate::adapters::tests::binding("PI_TEST", "recorded_");
    let with_bindings = [masked];
    let (qualified, _) = fake.drive(
        &LaunchContext {
            bindings: &with_bindings,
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
    let ctx = fake.context(&argv, None);
    let (unmasked, rows) = fake.drive(&ctx, RESUME_ID);
    assert_eq!(answer(&unmasked.unwrap()), "NOTED");
    assert_eq!(rows[0]["transcript"]["kind"], "pi-session");
    assert_eq!(rows[1].get("root_session"), None);
    let (only_transcript, _) = fake.drive(
        &LaunchContext {
            bindings: &with_bindings,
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
    assert!(!probe.retained.transcript);
    assert_eq!(probe.retained.version, None);

    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    for (field, value) in [("hands", json!("boxed")), (SERVING_INPUTS, sealed.value())] {
        let mut input = fake.input.clone();
        input[field] = value;
        let unqualified = plan_with(
            &LaunchContext {
                input: &input,
                ..ctx
            },
            false,
            || RESUME_ID.into(),
        )
        .unwrap();
        assert!(unqualified.retained.transcript);
        assert_eq!(unqualified.retained.version, None);
    }
    let mut input = fake.input.clone();
    input["resume_context"]["assessment"][PI_REJOIN_SHAPE]["identity"]["applies_to"] =
        json!("1.9.1");
    let wrong_version = plan_with(
        &LaunchContext {
            input: &input,
            ..ctx
        },
        false,
        || RESUME_ID.into(),
    )
    .unwrap();
    assert_eq!(wrong_version.retained.version, None);

    input["resume_context"]["declared_root_session_kind"] = json!(5);
    assert!(matches!(
        PiDriver.plan_launch(
            &LaunchContext {
                input: &input,
                ..ctx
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
                ..ctx
            },
            false
        ),
        Err(DriverError::PiLaunch(LaunchError::Declaration))
    ));
}
