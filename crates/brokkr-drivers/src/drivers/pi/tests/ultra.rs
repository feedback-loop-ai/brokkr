use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::*;
use crate::{
    env_guard::EnvGuard,
    native_controls::{ARTIFACT_ROOT, SERVING_INPUTS},
    RefusalClass,
};

const NEON: &str = "google-ai-ultra/gemini-4-neon";
const CARBON: &str = "google-ai-ultra/gemini-4-carbon";
const HYDROGEN: &str = "google-ai-ultra/gemini-4-hydrogen";
const UNKNOWN: &str = "google-ai-ultra/gemini-4-nosuch";

#[test]
fn ultra_l1_answers_confirm_served_pin_cost_and_usage() {
    for (recording, pin, output, reasoning) in [
        (replay!("ultra-l1-neon"), NEON, 19, 17),
        (replay!("ultra-l1-carbon"), CARBON, 22, 20),
        (replay!("ultra-l1-hydrogen"), HYDROGEN, 21, 19),
    ] {
        let (invocation, rows) = recording.drive((pin, "high"), &[]);
        let invocation = invocation.unwrap();
        assert_eq!(answer(&invocation), "READY");
        let meta = invocation.session_meta;
        assert_eq!(meta["model"], pin);
        assert_eq!(meta["effort"], "high");
        assert_eq!(meta["num_turns"], 1);
        assert_eq!(meta["input_tokens"], 1302);
        assert_eq!(meta["output_tokens"], output);
        assert_eq!(meta["reasoning_output_tokens"], reasoning);
        assert_eq!(meta["cache_read_tokens"], 0);
        assert_eq!(meta["cache_write_tokens"], 0);
        assert_eq!(meta.get("total_cost_usd"), None);
        assert!(rows.is_empty());
    }
    let (invocation, _) = replay!("ultra-l1-neon").drive((CARBON, "high"), &[]);
    assert_eq!(
        words(&invocation.unwrap()),
        format!("model_substituted: the seat pinned '{CARBON}' and pi served '{NEON}'")
    );
}

#[test]
fn ultra_tools_neon_preserves_the_gate_decisions() {
    let (invocation, rows) = replay!("ultra-tools-neon").drive((NEON, "high"), &[]);
    assert_eq!(answer(&invocation.unwrap()), "DONE");
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["target"], "probe.txt");
    let (calls, _) = rows.as_chunks::<2>();
    for ([start, end], (tool, error)) in
        calls
            .iter()
            .zip([("write", false), ("bash", false), ("bash", true)])
    {
        assert_eq!(start["tool"], tool);
        assert_eq!(end["tool"], tool);
        assert_eq!(end["tool_use_id"], start["tool_use_id"]);
        assert_eq!(end["is_error"], error);
    }
}

#[test]
fn ultra_l3_carbon_confirms_the_boxed_shape() {
    // The lab supplied its own server, so pi declared the lab's tool names.
    let workspace = "mcp__engine_hands__workspace_exec";
    let (invocation, rows) = replay!("ultra-l3-carbon").drive_with_tools(
        (CARBON, "high"),
        &[],
        Some(&["mcp__engine_hands__engine_ping", workspace]),
    );
    let invocation = invocation.unwrap();
    assert_eq!(answer(&invocation), "3");
    assert_eq!(invocation.session_meta["model"], CARBON);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["tool"], workspace);
    assert_eq!(rows[1]["tool"], workspace);
    assert_eq!(rows[1]["is_error"], false);

    let (refusal, rows) =
        replay!("ultra-l3-carbon").drive_with_tools((CARBON, "high"), &[], Some(&[workspace]));
    assert_eq!(
        words(&refusal.unwrap()),
        format!("hands_unconfirmed: pi declared tools [mcp__engine_hands__engine_ping, {workspace}], expected [{workspace}]")
    );
    assert!(rows.is_empty());
}

#[test]
fn ultra_effort_recordings_refuse_every_served_clamp() {
    for (recording, pin, asked, served) in [
        (replay!("ultra-effort-neon-off"), NEON, "off", "low"),
        (replay!("ultra-effort-neon-low"), NEON, "low", "low"),
        (
            replay!("ultra-effort-neon-medium"),
            NEON,
            "medium",
            "medium",
        ),
        (replay!("ultra-effort-neon-xhigh"), NEON, "xhigh", "xhigh"),
        (replay!("ultra-effort-neon-max"), NEON, "max", "xhigh"),
        (replay!("ultra-effort-carbon-off"), CARBON, "off", "low"),
        (replay!("ultra-effort-carbon-low"), CARBON, "low", "low"),
        (
            replay!("ultra-effort-carbon-medium"),
            CARBON,
            "medium",
            "medium",
        ),
        (
            replay!("ultra-effort-carbon-xhigh"),
            CARBON,
            "xhigh",
            "high",
        ),
        (replay!("ultra-effort-carbon-max"), CARBON, "max", "high"),
        (replay!("ultra-effort-hydrogen-off"), HYDROGEN, "off", "low"),
        (replay!("ultra-effort-hydrogen-low"), HYDROGEN, "low", "low"),
        (
            replay!("ultra-effort-hydrogen-medium"),
            HYDROGEN,
            "medium",
            "medium",
        ),
        (
            replay!("ultra-effort-hydrogen-xhigh"),
            HYDROGEN,
            "xhigh",
            "xhigh",
        ),
        (
            replay!("ultra-effort-hydrogen-max"),
            HYDROGEN,
            "max",
            "xhigh",
        ),
    ] {
        let (invocation, _) = recording.drive((pin, asked), &[]);
        let invocation = invocation.unwrap();
        if asked == served {
            assert_eq!(answer(&invocation), "READY");
            assert_eq!(invocation.session_meta["effort"], served);
        } else {
            assert_eq!(
                words(&invocation),
                format!(
                    "effort_substituted: the seat requested '{asked}' and pi served '{served}'"
                )
            );
        }
    }
}

#[test]
fn ultra_recorded_errors_refuse_with_pi_provider_words() {
    for (recording, pin, expected) in [
        (replay!("ultra-err-unknown-model"), UNKNOWN,
            "api_error: pi refused the turn: 400 Model gemini-4-nosuch is not supported for per-user quota requests. gemini-4-nosuch is not available on the Google AI Ultra plan. Choose another model."),
        (replay!("ultra-err-bad-access-token"), NEON,
            "api_error: pi refused the turn: 401 Request had invalid authentication credentials. Expected OAuth 2 access token, login cookie or other valid authentication credential. See https://developers.google.com/identity/sign-in/web/devconsole-project. Run /login to sign in again."),
        (replay!("ultra-err-dead-refresh"), NEON,
            "api_error: pi refused the turn: OAuth refresh failed for google-ai-ultra: Your Google AI Ultra plan sign-in is no longer valid. Run /login to sign in again."),
        (replay!("ultra-err-missing-credential"), NEON,
            "not_logged_in: pi found no google-ai-ultra credential; run `pi auth login google-ai-ultra`"),
        (replay!("ultra-err-truncated-auth"), NEON, "launch_refused: pi exited 1"),
        (replay!("signed-out"), FLASH,
            "not_logged_in: pi found no API key; set DEEPSEEK_API_KEY"),
        (replay!("signed-out"), "qwen-token-plan-cn/qwen4-max",
            "not_logged_in: pi found no API key; set QWEN_TOKEN_PLAN_TEAM_CN_API_KEY"),
        (replay!("signed-out"), "qwen-token-plan-individual/qwen4-max",
            "not_logged_in: pi found no API key; set QWEN_TOKEN_PLAN_INDIVIDUAL_API_KEY"),
        (replay!("signed-out"), "qwen-token-plan-individual-cn/qwen4-max",
            "not_logged_in: pi found no API key; set QWEN_TOKEN_PLAN_INDIVIDUAL_CN_API_KEY"),
        (replay!("signed-out"), "dashscope/glm-5.4",
            "not_logged_in: pi found no API key for dashscope"),
    ] {
        let (invocation, rows) = recording.drive((pin, "high"), &[]);
        let invocation = invocation.unwrap();
        assert_eq!(words(&invocation), expected);
        assert_eq!(invocation.refusal.unwrap().class(), RefusalClass::Other);
        assert!(rows.is_empty());
    }
}

#[test]
fn ultra_allowance_429_is_distinct_from_other_provider_errors() {
    for (pin, error, class, status, prefix) in [
        (
            NEON,
            "429 You reached your monthly Google AI Ultra allowance.",
            RefusalClass::RateLimit,
            Some(429),
            "quota_exhausted: pi's Google AI Ultra plan allowance was reached: ",
        ),
        (
            NEON,
            "429: You reached today's Google AI Ultra limit.",
            RefusalClass::RateLimit,
            Some(429),
            "quota_exhausted: pi's Google AI Ultra plan allowance was reached: ",
        ),
        (
            NEON,
            "429\nYou reached your monthly Google AI Ultra allowance.",
            RefusalClass::RateLimit,
            Some(429),
            "quota_exhausted: pi's Google AI Ultra plan allowance was reached: ",
        ),
        (
            NEON,
            "429 You reached today's maximum.",
            RefusalClass::Other,
            None,
            "api_error: pi refused the turn: ",
        ),
        (
            NEON,
            "429 Per-minute request limit reached.",
            RefusalClass::Other,
            None,
            "api_error: pi refused the turn: ",
        ),
        (
            NEON,
            "4290 You reached your monthly allowance.",
            RefusalClass::Other,
            None,
            "api_error: pi refused the turn: ",
        ),
        (
            NEON,
            "400 You reached your monthly allowance.",
            RefusalClass::Other,
            None,
            "api_error: pi refused the turn: ",
        ),
        (
            FLASH,
            "429 You reached your monthly allowance.",
            RefusalClass::Other,
            None,
            "api_error: pi refused the turn: ",
        ),
    ] {
        let (provider, model) = pin.split_once('/').unwrap();
        let row = json!({
            "type": "message_end",
            "message": {
                "role": "assistant", "provider": provider, "model": model, "thinkingLevel": "high",
                "stopReason": "error", "errorMessage": error, "content": [],
                "usage": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            }
        });
        let stdout = format!("{}\n{row}\n", ready().lines().next().unwrap());
        let (invocation, rows) = synthetic(&stdout).drive((pin, "high"), &[]);
        let invocation = invocation.unwrap();
        assert_eq!(
            words(&invocation),
            format!("{prefix}{}", error.replace('\n', " "))
        );
        let refusal = invocation.refusal.unwrap();
        assert_eq!((refusal.class(), refusal.status()), (class, status));
        assert!(rows.is_empty());
    }
}

fn launch(dir: &Path, pin: &str, effort: &str, boxed: bool) -> Result<PiPlan, DriverError> {
    let input = match boxed {
        true => {
            json!({ (SERVING_INPUTS): boxed_serving().value(), (ARTIFACT_ROOT): dir.join("artifacts") })
        }
        false => json!({}),
    };
    let args = strings(&[MODEL_FLAG, pin, THINKING_FLAG, effort]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let ctx = launch_ctx("pi", &seat, dir.to_str().unwrap(), &input);
    PiDriver.plan_launch(&ctx, false)
}

#[test]
fn ultra_launch_refuses_unboxed_seats_before_reading_credentials() {
    let dir = tempfile::tempdir().unwrap();
    for pin in [NEON, CARBON, HYDROGEN, UNKNOWN] {
        let Err(DriverError::PiLaunch(error @ LaunchError::UltraUnboxed)) =
            launch(dir.path(), pin, "high", false)
        else {
            panic!("expected unboxed Ultra refusal for {pin}");
        };
        assert_eq!(error.to_string(), PI_ULTRA_BOXING);
    }
}

#[test]
fn ultra_launch_rejects_unsupported_efforts_before_staging() {
    let dir = tempfile::tempdir().unwrap();
    for (pin, allowed, unsupported) in [
        (NEON, "low, medium, high, xhigh", &["off", "max"][..]),
        (CARBON, "low, medium, high", &["off", "max", "xhigh"][..]),
        (HYDROGEN, "low, medium, high, xhigh", &["off", "max"][..]),
    ] {
        for effort in unsupported {
            let Err(DriverError::PiLaunch(error @ LaunchError::UltraEffort(_))) =
                launch(dir.path(), pin, effort, true)
            else {
                panic!("expected effort refusal for {pin} {effort}");
            };
            assert_eq!(
                error.to_string(),
                format!("pi's '{pin}' cannot serve thinking level '{effort}'; choose {allowed}")
            );
        }
    }
}

const ULTRA_ENTRY: &str = r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"dpopNonce":"fixture-dpop-nonce"}"#;

#[test]
fn ultra_launch_copies_only_its_entry_and_leaves_the_operator_file_unchanged() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let fixture = format!(
        r#"{{"deepseek":{{"key":"fixture-deepseek"}},"google-ai-ultra":{ULTRA_ENTRY},"qwen-token-plan":{{"key":"fixture-qwen"}}}}"#
    );
    let overridden = dir.path().join("configured-agent-dir");
    let default = dir.path().join(".pi/agent");
    fs::create_dir_all(&overridden).unwrap();
    fs::create_dir_all(&default).unwrap();
    env.set("HOME", dir.path());

    for (operator_dir, agent_override) in [
        (&overridden, Some(overridden.as_os_str())),
        (&default, Some(std::ffi::OsStr::new(""))),
        (&default, None),
    ] {
        let source = operator_dir.join("auth.json");
        fs::write(&source, &fixture).unwrap();
        match agent_override {
            Some(value) => env.set(AGENT_DIR_ENV, value),
            None => env.remove(AGENT_DIR_ENV),
        }
        for (pin, effort) in [
            (NEON, "xhigh"),
            (CARBON, "medium"),
            (HYDROGEN, "low"),
            (UNKNOWN, "high"),
        ] {
            let plan = launch(dir.path(), pin, effort, true).unwrap();
            let target = plan._engine_dir.path().join("auth.json");
            let metadata = target.symlink_metadata().unwrap();
            assert!(metadata.is_file());
            assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
            let actual: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
            let entry: Value = serde_json::from_str(ULTRA_ENTRY).unwrap();
            assert_eq!(actual, json!({ "google-ai-ultra": entry }));
            fs::write(target, b"simulated pi refresh").unwrap();
            assert_eq!(fs::read(&source).unwrap(), fixture.as_bytes());
        }
    }
    let different = launch(dir.path(), FLASH, "high", false).unwrap();
    assert_eq!(
        different
            ._engine_dir
            .path()
            .join("auth.json")
            .symlink_metadata()
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn ultra_launch_refuses_missing_or_malformed_credentials_without_echoing_them() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    env.remove("HOME");
    env.remove(AGENT_DIR_ENV);
    assert_sign_in(dir.path());
    env.set("HOME", "");
    assert!(matches!(
        auth::operator_file(),
        Err(auth::StageError::SignIn)
    ));
    assert_sign_in(dir.path());
    env.set(AGENT_DIR_ENV, dir.path());
    assert_sign_in(dir.path());
    for bytes in [
        r#"{"deepseek":{"key":"fixture-deepseek"}}"#,
        r#"{"google-ai-ultra":{"refresh":"fixture-incomplete"#,
    ] {
        fs::write(dir.path().join("auth.json"), bytes).unwrap();
        assert_sign_in(dir.path());
    }
}

fn assert_sign_in(dir: &Path) {
    let Err(DriverError::PiLaunch(LaunchError::UltraCredential(error @ auth::StageError::SignIn))) =
        launch(dir, NEON, "high", true)
    else {
        panic!("expected the Ultra credential refusal");
    };
    assert_eq!(
        error.to_string(),
        "not_logged_in: pi could not read a google-ai-ultra credential; run `pi auth login google-ai-ultra`"
    );
}

#[test]
fn ultra_staging_refuses_an_existing_destination_at_the_write_edge() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    env.set(AGENT_DIR_ENV, dir.path());
    let file = dir.path().join("auth.json");
    let original = format!(r#"{{"google-ai-ultra":{ULTRA_ENTRY}}}"#);
    fs::write(&file, &original).unwrap();
    let error = auth::stage(dir.path()).unwrap_err();
    let auth::StageError::Write(ref inner) = error else {
        panic!("expected a private credential write refusal");
    };
    assert_eq!(inner.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        error.to_string(),
        format!(
            "could not write pi's private {PI_ULTRA_ROUTE} credential file: {}",
            inner.kind()
        )
    );
    assert_eq!(fs::read(file).unwrap(), original.as_bytes());
}

fn boxed_ultra_input(dir: &Path, scratch: Option<&Path>) -> Value {
    let mut input = json!({
        (SERVING_INPUTS): boxed_serving().value(),
        (ARTIFACT_ROOT): dir.join("artifacts"),
    });
    if let Some(scratch) = scratch {
        input["scratch_dir"] = json!(scratch);
    }
    input
}

fn boxed_declared_row() -> Value {
    json!({
        "type": "message_end",
        "message": {
            "role": "system",
            "toolsAdded": [{"name": crate::adapters::DEFAULT_WORKSPACE_TOOL}]
        }
    })
}

fn assistant_answer_row(provider: &str, model: &str, text: &str) -> Value {
    json!({
        "type": "message_end",
        "message": {
            "role": "assistant", "provider": provider, "model": model,
            "thinkingLevel": "high", "stopReason": "stop",
            "usage": {"input": 10, "output": 5, "cacheRead": 0, "cacheWrite": 0},
            "content": [{"type": "text", "text": text}]
        }
    })
}

fn assistant_error_row(provider: &str, model: &str, error_message: &str) -> Value {
    json!({
        "type": "message_end",
        "message": {
            "role": "assistant", "provider": provider, "model": model,
            "thinkingLevel": "high", "stopReason": "error",
            "errorMessage": error_message,
            "usage": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            "content": []
        }
    })
}

const ULTRA_SECRETS: [&str; 6] = [
    "fixture-refresh-token",
    "fixture-access-token",
    "fixture-private-key",
    "fixture-dpop-x-coord",
    "fixture-dpop-y-coord",
    "fixture-dpop-nonce",
];
const ULTRA_STDERR_LEAK: &str =
    "warn fixture-refresh-token fixture-access-token fixture-private-key\n";

fn assert_masked_ultra_answer_and_result(
    dir: &Path,
    workdir: &Path,
    seat: &SeatArgv,
    input: &Value,
) {
    let session = ready().lines().next().unwrap().to_owned();
    let ws = crate::adapters::DEFAULT_WORKSPACE_TOOL;
    let declared = boxed_declared_row();
    let tool_start = json!({
        "type": "tool_execution_start",
        "toolCallId": "call-fixture-access-token",
        "toolName": ws,
        "args": {"path": "dir/fixture-refresh-token.txt"}
    });
    let tool_end = json!({
        "type": "tool_execution_end",
        "toolCallId": "call-fixture-access-token",
        "toolName": ws,
        "isError": false
    });
    let answer_row = assistant_answer_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "oauth P-256 ok fixture-refresh-token fixture-access-token fixture-private-key fixture-dpop-x-coord fixture-dpop-y-coord fixture-dpop-nonce",
    );
    let settled = json!({"type": "agent_settled", "aborted": false});
    let bin = executable(
        dir,
        "fake-pi-ultra-answer",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\nenv | grep -q 'fixture-refresh-token' && exit 61\ncat <<'EOF'\n{session}\n{declared}\n{tool_start}\n{tool_end}\n{answer_row}\n{settled}\nEOF\nprintf '%s' '{ULTRA_STDERR_LEAK}' >&2\n"
        ),
    );
    let ctx = launch_ctx(&bin, seat, workdir.to_str().unwrap(), input);
    let (inv, rows) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    let text = answer(&inv);
    assert!(text.contains("oauth P-256 ok"), "{text}");
    assert!(
        text.contains("[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"),
        "{text}"
    );
    for needle in ULTRA_SECRETS {
        assert!(!text.contains(needle), "answer leaked {needle}: {text}");
        assert!(!inv.stderr.contains(needle), "stderr leaked {needle}");
        for (_, row) in &rows {
            assert!(!row.to_string().contains(needle), "row leaked {needle}");
        }
    }
    assert!(inv.stderr.contains("[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"));
    let result_file = dir.join("result.json");
    fs::write(
        &result_file,
        r#"{"result":"pass","notes":"fixture-refresh-token fixture-access-token fixture-private-key"}"#,
    )
    .unwrap();
    let role_file = dir.join("role.md");
    fs::write(&role_file, "# role\n").unwrap();
    let start_msg = json!({
        "effect_id": "eff-1",
        "attempt_id": "att-1",
        "input": {
            "workdir": workdir,
            "result_path": result_file,
            "role_path": role_file,
            "allowed_results": ["pass"],
        }
    });
    let mut bodies = Vec::new();
    crate::adapters::start::settle_invocation(AdapterKind::Pi, &start_msg, inv, &mut |b| {
        bodies.push(b);
    });
    let result_body = bodies
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                result: Some(value),
                ..
            } => Some(value),
            _ => None,
        })
        .expect("run_seat_with must emit masked Body::Result");
    assert_eq!(
        result_body["notes"],
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
}

fn assert_masked_ultra_refusal(dir: &Path, workdir: &Path, seat: &SeatArgv, input: &Value) {
    let session = ready().lines().next().unwrap().to_owned();
    let declared = boxed_declared_row();
    let err_row = assistant_error_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "401 fixture-refresh-token fixture-access-token fixture-private-key",
    );
    let bin = executable(
        dir,
        "fake-pi-ultra-err",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\ncat <<'EOF'\n{session}\n{declared}\n{err_row}\nEOF\nprintf '%s' '{ULTRA_STDERR_LEAK}' >&2\n"
        ),
    );
    let ctx = launch_ctx(&bin, seat, workdir.to_str().unwrap(), input);
    let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    let refusal = words(&inv);
    assert_eq!(
        refusal,
        "api_error: pi refused the turn: 401 [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    for needle in ULTRA_SECRETS {
        assert!(!refusal.contains(needle), "refusal leaked {needle}");
        assert!(!inv.stderr.contains(needle), "stderr leaked {needle}");
    }
}

fn assert_other_provider_unchanged(dir: &Path, workdir: &Path) {
    let session = ready().lines().next().unwrap().to_owned();
    let other_row = assistant_answer_row(
        "deepseek",
        "deepseek-flash",
        "fixture-refresh-token fixture-access-token fixture-private-key",
    );
    let settled = json!({"type": "agent_settled", "aborted": false});
    let bin = executable(
        dir,
        "fake-pi-deepseek",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\n[ ! -e \"$PI_CODING_AGENT_DIR/auth.json\" ] || exit 62\ncat <<'EOF'\n{session}\n{other_row}\n{settled}\nEOF\nprintf '%s' '{ULTRA_STDERR_LEAK}' >&2\n"
        ),
    );
    let args = strings(&[MODEL_FLAG, FLASH, THINKING_FLAG, "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let input = json!({});
    let ctx = launch_ctx(&bin, &seat, workdir.to_str().unwrap(), &input);
    let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    assert!(inv.staged_secrets.is_empty());
    assert_eq!(
        answer(&inv),
        "fixture-refresh-token fixture-access-token fixture-private-key"
    );
    assert_eq!(inv.stderr, ULTRA_STDERR_LEAK);
}

#[test]
fn ultra_staged_credential_secrets_are_masked_on_every_path() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let op_agent = dir.path().join("operator-agent");
    fs::create_dir_all(&workdir).unwrap();
    fs::create_dir_all(&op_agent).unwrap();
    let entry_with_short = r#"{"type":"oauth","tag":"ok","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"dpopNonce":"fixture-dpop-nonce"}"#;
    fs::write(
        op_agent.join("auth.json"),
        format!(r#"{{"google-ai-ultra":{entry_with_short}}}"#),
    )
    .unwrap();
    env.set(AGENT_DIR_ENV, &op_agent);
    let input = boxed_ultra_input(dir.path(), None);
    let args = strings(&[MODEL_FLAG, NEON, THINKING_FLAG, "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    assert_masked_ultra_answer_and_result(dir.path(), &workdir, &seat, &input);
    assert_masked_ultra_refusal(dir.path(), &workdir, &seat, &input);
    assert_other_provider_unchanged(dir.path(), &workdir);
}

#[test]
fn ultra_staging_uses_scratch_dir_and_removes_auth_after_answer_and_refusal() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external_scratch = dir.path().join("external-scratch");
    let in_work_scratch = workdir.join(".brokkr/work/scratch");
    let op_agent = dir.path().join("operator-agent");
    for path in [&workdir, &external_scratch, &in_work_scratch, &op_agent] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(
        op_agent.join("auth.json"),
        format!(r#"{{"google-ai-ultra":{ULTRA_ENTRY}}}"#),
    )
    .unwrap();
    env.set(AGENT_DIR_ENV, &op_agent);

    let in_work_input = boxed_ultra_input(dir.path(), Some(&in_work_scratch));
    let args = strings(&[MODEL_FLAG, NEON, THINKING_FLAG, "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let in_work_ctx = launch_ctx("pi", &seat, workdir.to_str().unwrap(), &in_work_input);
    let in_work_plan = PiDriver.plan_launch(&in_work_ctx, false).unwrap();
    assert!(
        !in_work_plan
            ._engine_dir
            .path()
            .canonicalize()
            .unwrap()
            .starts_with(workdir.canonicalize().unwrap()),
        "in-workspace scratch_dir must not place auth.json inside the boxed worktree"
    );
    drop(in_work_plan);

    let session = ready().lines().next().unwrap().to_owned();
    let declared = boxed_declared_row();
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", "READY");
    let err_row = assistant_error_row("google-ai-ultra", "gemini-4-neon", "401 invalid token");
    let settled = json!({"type": "agent_settled", "aborted": false});
    let recorded = dir.path().join("staged-dir.txt");
    let canonical_scratch = external_scratch.canonicalize().unwrap();
    let input = boxed_ultra_input(dir.path(), Some(&external_scratch));

    for (name, body, expect_answer) in [
        (
            "fake-pi-cleanup-answer",
            format!("{session}\n{declared}\n{answer_row}\n{settled}\n"),
            true,
        ),
        (
            "fake-pi-cleanup-refusal",
            format!("{session}\n{declared}\n{err_row}\n"),
            false,
        ),
    ] {
        let bin = executable(
            dir.path(),
            name,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\n[ -f \"$PI_CODING_AGENT_DIR/auth.json\" ] || exit 71\nprintf '%s' \"$PI_CODING_AGENT_DIR\" > '{}'\ncat <<'EOF'\n{body}EOF\n",
                recorded.display()
            ),
        );
        let ctx = launch_ctx(&bin, &seat, workdir.to_str().unwrap(), &input);
        let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
        if expect_answer {
            assert_eq!(answer(&inv), "READY");
        } else {
            assert_eq!(
                words(&inv),
                "api_error: pi refused the turn: 401 invalid token"
            );
        }
        let staged_dir = PathBuf::from(fs::read_to_string(&recorded).unwrap());
        assert!(
            staged_dir.starts_with(&canonical_scratch),
            "{staged_dir:?} was not staged inside {canonical_scratch:?}"
        );
        assert!(
            !staged_dir.join("auth.json").exists(),
            "staged auth.json survived {name}"
        );
        assert!(!staged_dir.exists(), "staged agent dir survived {name}");
    }
}
