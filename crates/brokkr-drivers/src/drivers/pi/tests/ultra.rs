use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::*;
use crate::{
    drivers::secret_mask::{AttemptSecrets, StagedRefreshError},
    env_guard::EnvGuard,
    native_controls::{ARTIFACT_ROOT, SERVING_INPUTS},
    RefusalClass,
};

const NEON: &str = "google-ai-ultra/gemini-4-neon";
const CARBON: &str = "google-ai-ultra/gemini-4-carbon";
const HYDROGEN: &str = "google-ai-ultra/gemini-4-hydrogen";
const HELIUM: &str = "google-ai-ultra/gemini-helium";
const UNKNOWN: &str = "google-ai-ultra/gemini-4-nosuch";

#[test]
fn ultra_l1_answers_confirm_served_pin_cost_and_usage() {
    for (recording, pin, output, reasoning) in [
        (replay!("ultra-l1-neon"), NEON, 19, 17),
        (replay!("ultra-l1-carbon"), CARBON, 22, 20),
        (replay!("ultra-l1-hydrogen"), HYDROGEN, 21, 19),
    ] {
        let (invocation, rows) = recording.drive((pin, "high"), Vec::new());
        let invocation = invocation.unwrap();
        assert_eq!(answer(&invocation), "READY");
        let meta = invocation.session_meta;
        assert_eq!(meta["model"], pin);
        assert_eq!(meta["effort"], "high");
        assert_eq!(meta["num_turns"], 1);
        assert_eq!(meta["input_tokens"], 1302);
        assert_eq!(meta["output_tokens"], output);
        assert_eq!(meta["reasoning_output_tokens"], reasoning);
        assert_eq!(meta.get("cache_read_tokens"), None);
        assert_eq!(meta.get("cache_write_tokens"), None);
        assert_eq!(meta.get("total_cost_usd"), None);
        assert!(rows.is_empty());
    }
    let (invocation, _) = replay!("ultra-l1-neon").drive((CARBON, "high"), Vec::new());
    assert_eq!(
        words(&invocation.unwrap()),
        format!("model_substituted: the seat pinned '{CARBON}' and pi served '{NEON}'")
    );
}

#[test]
fn ultra_tools_neon_preserves_the_gate_decisions() {
    let (invocation, rows) = replay!("ultra-tools-neon").drive((NEON, "high"), Vec::new());
    assert_eq!(answer(&invocation.unwrap()), "DONE");
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["target"], "probe.txt");
    let (calls, _) = rows.as_chunks::<2>();
    for ([start, end], (tool, turn)) in calls.iter().zip([("write", 1), ("bash", 2), ("bash", 3)]) {
        assert_eq!(start["tool"], tool);
        assert_eq!(end["tool"], tool);
        assert_eq!(start["turn"], turn);
        assert_eq!(end["turn"], turn);
        assert_eq!(start.get("tool_use_id"), None);
        assert_eq!(end.get("is_error"), None);
    }
}

#[test]
fn ultra_l3_carbon_confirms_the_boxed_shape() {
    // The lab supplied its own server, so pi declared the lab's tool names.
    let workspace = "mcp__engine_hands__workspace_exec";
    let (invocation, rows) = replay!("ultra-l3-carbon").drive_with_tools(
        (CARBON, "high"),
        Vec::new(),
        Some(&["mcp__engine_hands__engine_ping", workspace]),
    );
    let invocation = invocation.unwrap();
    assert_eq!(answer(&invocation), "3");
    assert_eq!(invocation.session_meta["model"], CARBON);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["tool"], workspace);
    assert_eq!(rows[1]["tool"], workspace);
    assert_eq!(rows[0]["turn"], 1);
    assert_eq!(rows[1]["turn"], 1);
    assert_eq!(rows[1].get("is_error"), None);

    let (refusal, rows) = replay!("ultra-l3-carbon").drive_with_tools(
        (CARBON, "high"),
        Vec::new(),
        Some(&[workspace]),
    );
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
        let (invocation, _) = recording.drive((pin, asked), Vec::new());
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
        let (invocation, rows) = recording.drive((pin, "high"), Vec::new());
        let invocation = invocation.unwrap();
        assert_eq!(words(&invocation), expected);
        assert_eq!(invocation.refusal.unwrap().class(), RefusalClass::Other);
        assert!(rows.is_empty());
    }
}

const QUOTA_PREFIX: &str = "quota_exhausted: pi's Google AI Ultra plan allowance was reached: ";
const PROVIDER_PREFIX: &str = "api_error: pi refused the turn: ";

#[test]
fn boxed_rejoin_preserves_the_first_ultra_error_or_abort() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (fake, _) = boxed_rejoin::offered();
    let ctx = fake.context(&fx.seat, Some(boxed_rejoin::ID));
    let file = fs::read_to_string(fake.dir.path().join("kept.jsonl")).unwrap();
    let header = file.lines().next().unwrap();
    for (reason, message, class, status, prefix) in [
        (
            "error",
            "429 Per-minute request limit reached.",
            RefusalClass::RateLimit,
            Some(429),
            "rate_limit: ",
        ),
        (
            "aborted",
            "request aborted",
            RefusalClass::Other,
            None,
            PROVIDER_PREFIX,
        ),
    ] {
        let mut row = assistant_error_row(PI_ULTRA_ROUTE, "gemini-4-neon", message);
        row["message"]["stopReason"] = json!(reason);
        fake.set_turn(synthetic(&format!("{header}\n{row}\n")));
        let (result, rows) = fake.drive(&ctx, "");
        let Err(DriverError::PiTurn(refusal)) = result else {
            panic!("expected a refused pi rejoin");
        };
        assert_eq!((refusal.class(), refusal.status()), (class, status));
        assert_eq!(refusal.words(), format!("{prefix}{message}"));
        assert_retracted_id(&rows, boxed_rejoin::ID);
    }
}

#[test]
fn ultra_429_classification_uses_pi_appended_hints() {
    let plans = "gemini-4-neon is not available on the Google AI Ultra plan. Choose another model.";
    let learn_more = "Learn more: https://ai.dev/connect";
    let use_key = "Use a Gemini API key until then.";
    let monthly = "Monthly Google AI Ultra allowance reached";
    let allowance = "429 You reached your monthly Google AI Ultra allowance.";
    for error in [
        format!("{allowance} {learn_more}"),
        format!("429: Too many requests. {monthly}. {use_key} {learn_more}"),
        format!("429 Too many requests. {monthly} (resets in 5 minutes). {use_key} {learn_more}"),
        format!(
            "429\nYou reached today's Google AI Ultra limit. Resets in 5 minutes. {learn_more}"
        ),
    ] {
        assert_provider_error(
            NEON,
            &error,
            RefusalClass::RateLimit,
            Some(429),
            QUOTA_PREFIX,
        );
    }
    let not_on_plan = format!("429 Too many requests. {plans}");
    assert_provider_error(
        NEON,
        &not_on_plan,
        RefusalClass::Other,
        None,
        PROVIDER_PREFIX,
    );
    assert_provider_error(FLASH, allowance, RefusalClass::Other, None, PROVIDER_PREFIX);
    assert_provider_error(
        NEON,
        "4290 You reached your monthly allowance.",
        RefusalClass::Other,
        None,
        PROVIDER_PREFIX,
    );
}

#[test]
fn ultra_unmarked_429s_are_retryable_even_with_allowance_words() {
    for error in [
        "429",
        "429 Per-minute request limit reached.",
        "429 The client never reached your monthly Google AI Ultra allowance. Per-minute requests were throttled.",
        "429 You reached your monthly dashboard, but the per-minute request limit was exceeded.",
        "429 You reached your monthly dashboard.\nPer-minute request limit reached.",
        "429 You reached your monthly dashboard. Per-minute request limit reached.",
        "429 Something is not available on the Google AI Ultra plan. Choose another model.",
        "429 Too many requests. gemini-4-carbon is not available on the Google AI Ultra plan. Choose another model.",
        "429 Too many requests. x-gemini-4-neon is not available on the Google AI Ultra plan. Choose another model.",
    ] {
        assert_provider_error(NEON, error, RefusalClass::RateLimit, Some(429), "rate_limit: ");
    }
}

fn assert_provider_error(
    pin: &str,
    error: &str,
    class: RefusalClass,
    status: Option<i64>,
    prefix: &str,
) {
    let (provider, model) = pin.split_once('/').unwrap();
    let row = assistant_error_row(provider, model, error);
    let stdout = format!("{}\n{row}\n", ready().lines().next().unwrap());
    let (invocation, rows) = synthetic(&stdout).drive((pin, "high"), Vec::new());
    let invocation = invocation.unwrap();
    assert_eq!(
        words(&invocation),
        format!("{prefix}{}", error.replace('\n', " "))
    );
    let refusal = invocation.refusal.unwrap();
    assert_eq!((refusal.class(), refusal.status()), (class, status));
    assert!(rows.is_empty());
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
    for pin in [NEON, CARBON, HYDROGEN, HELIUM, UNKNOWN] {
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
        (HELIUM, "low, medium, high, xhigh", &["off", "max"][..]),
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

const EXACT_EIGHT_ULTRA_ENTRY: &str = r#"{"type":"oauth","refresh":"12345678","access":"abcdefgh","expires":1720000000000,"dpopNonce":"nonce123","dpopKey":{"kty":"EC","crv":"P-256","x":"dpopx123","y":"dpopy123","d":"dpopd123"}}"#;
const ULTRA_ENTRY: &str = r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"dpopNonce":"fixture-dpop-nonce"}"#;

#[test]
fn ultra_helium_admits_recorded_efforts() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    for effort in ["low", "medium", "high", "xhigh"] {
        let plan = launch(fx.dir.path(), HELIUM, effort, true).unwrap();
        assert_eq!(plan.controls.pin, HELIUM);
        assert_eq!(plan.controls.effort, effort);
    }
}

#[test]
fn ultra_helium_served_model_must_match_the_pin() {
    let session = ready().lines().next().unwrap();
    let settled = json!({"type": "agent_settled", "aborted": false});
    let stdout = format!(
        "{session}\n{}\n{settled}\n",
        assistant_answer_row("google-ai-ultra", "gemini-helium", "READY")
    );
    let (invocation, rows) = synthetic(&stdout).drive((HELIUM, "high"), Vec::new());
    let invocation = invocation.unwrap();
    assert_eq!(answer(&invocation), "READY");
    assert_eq!(invocation.session_meta["model"], HELIUM);
    assert_eq!(invocation.session_meta["effort"], "high");
    assert_eq!(invocation.session_meta.get("total_cost_usd"), None);
    assert!(rows.is_empty());

    let substituted = format!(
        "{session}\n{}\n{settled}\n",
        assistant_answer_row("google-ai-ultra", "gemini-4-neon", "READY")
    );
    let (invocation, _) = synthetic(&substituted).drive((HELIUM, "high"), Vec::new());
    assert_eq!(
        words(&invocation.unwrap()),
        format!(
            "model_substituted: the seat pinned '{HELIUM}' and pi served 'google-ai-ultra/gemini-4-neon'"
        )
    );
}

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
            (HELIUM, "xhigh"),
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
    let source = dir.path().join("auth.json");
    let original = format!(r#"{{"google-ai-ultra":{ULTRA_ENTRY}}}"#);
    fs::write(&source, &original).unwrap();
    let stage_dir = test_ultra_stage_dir(dir.path());
    let file = stage_dir.path().join("auth.json");
    fs::write(&file, &original).unwrap();
    let Err(error) = auth::stage(&stage_dir) else {
        panic!("expected write refusal");
    };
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

fn write_ultra_auth(op_agent: &Path, entry_json: &str) {
    fs::create_dir_all(op_agent).unwrap();
    fs::write(
        op_agent.join("auth.json"),
        format!(r#"{{"google-ai-ultra":{entry_json}}}"#),
    )
    .unwrap();
}

struct UltraFixture {
    dir: tempfile::TempDir,
    workdir: PathBuf,
    op_agent: PathBuf,
    args: Vec<String>,
    seat: SeatArgv,
}

impl UltraFixture {
    fn open(env: &mut EnvGuard, entry_json: &str) -> Self {
        Self::open_with_prefix(env, entry_json, ".tmp")
    }

    fn open_with_prefix(env: &mut EnvGuard, entry_json: &str, prefix: &str) -> Self {
        let dir = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
        let workdir = dir.path().join("work");
        let op_agent = dir.path().join("operator-agent");
        fs::create_dir_all(&workdir).unwrap();
        write_ultra_auth(&op_agent, entry_json);
        env.set(AGENT_DIR_ENV, &op_agent);
        let args = strings(&[MODEL_FLAG, NEON, THINKING_FLAG, "high"]);
        let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
        Self {
            dir,
            workdir,
            op_agent,
            args,
            seat,
        }
    }

    fn invoke_boxed(&self, bin: &str) -> Result<Invocation, DriverError> {
        let input = boxed_ultra_input(self.dir.path(), None);
        let ctx = launch_ctx(bin, &self.seat, self.workdir_str(), &input);
        invoke_kind(AdapterKind::Pi, &ctx, false).map(|(invocation, _)| invocation)
    }

    fn workdir_str(&self) -> &str {
        self.workdir.to_str().unwrap()
    }
}

fn test_ultra_stage_dir(scratch: &Path) -> mcp::UltraStageDir {
    let work = tempfile::tempdir().unwrap();
    mcp::create_ultra_stage_dir(
        work.path().to_str().unwrap(),
        &json!({"scratch_dir": scratch}),
        "brokkr-pi-",
    )
    .unwrap()
}

fn watch_staged_auth(dir: &Path) -> (mcp::UltraStageDir, PathBuf, AttemptSecrets) {
    let stage_dir = test_ultra_stage_dir(dir);
    let staged = auth::stage(&stage_dir).unwrap();
    let path = staged.path.clone();
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(
        staged.path,
        staged.digest,
        staged.secrets,
        auth::read_refreshed_secrets,
    );
    (stage_dir, path, secrets)
}

fn stream_frame() -> (String, Value, Value) {
    (
        ready().lines().next().unwrap().to_owned(),
        boxed_declared_row(),
        json!({"type": "agent_settled", "aborted": false}),
    )
}

fn tool_pair(call_id: &str, path: &str) -> (Value, Value) {
    let ws = crate::adapters::DEFAULT_WORKSPACE_TOOL;
    (
        json!({
            "type": "tool_execution_start",
            "toolCallId": call_id,
            "toolName": ws,
            "args": {"path": path}
        }),
        json!({
            "type": "tool_execution_end",
            "toolCallId": call_id,
            "toolName": ws,
            "isError": false
        }),
    )
}

fn ultra_seat_start(
    dir: &Path,
    workdir: &Path,
    result_file: Option<&Path>,
    secrets_store: Option<(&Path, &[&str])>,
    measured_versions: &[&str],
    probe: bool,
) -> Value {
    let role_file = dir.join("role.md");
    fs::write(&role_file, "# role\n").unwrap();
    let mut sealed = boxed_serving();
    sealed.isolation.measured_versions = measured_versions.iter().map(|v| (*v).into()).collect();
    let mut input = json!({
        "workdir": workdir,
        "role_path": role_file,
        "allowed_results": ["pass"],
        (SERVING_INPUTS): sealed.value(),
        (ARTIFACT_ROOT): dir.join("artifacts"),
    });
    if let Some(result_file) = result_file {
        input["result_path"] = json!(result_file);
    }
    if let Some((store, names)) = secrets_store {
        input["secrets_file"] = json!(store);
        input["secrets"] = json!(names);
    }
    let mut msg = json!({
        "effect_id": "eff-1",
        "attempt_id": "att-1",
        "input": input,
    });
    if probe {
        msg["probe"] = json!(true);
    }
    msg
}

fn drive_seat(env: &mut EnvGuard, bin: &str, extra: &[String], start: &Value) -> Vec<crate::Body> {
    let (complete, bodies) = capture_seat(env, bin, extra, start);
    assert!(complete);
    bodies
}

fn capture_seat(
    env: &mut EnvGuard,
    bin: &str,
    extra: &[String],
    start: &Value,
) -> (bool, Vec<crate::Body>) {
    env.set("BROKKR_PI_BIN", bin);
    let mut bodies = Vec::new();
    let complete =
        crate::adapters::start::run_seat_unread(AdapterKind::Pi, extra, start, None, &mut |body| {
            bodies.push(body)
        });
    (complete, bodies)
}

struct MaskedTurnExpectation<'a> {
    target: &'a str,
    notes: &'a str,
    needles: &'a [&'a str],
}

fn assert_seat_masked_turn(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    bin: &str,
    result_file: &Path,
    expected: &MaskedTurnExpectation<'_>,
) {
    let start = ultra_seat_start(
        fx.dir.path(),
        &fx.workdir,
        Some(result_file),
        None,
        &[],
        false,
    );
    let bodies = drive_seat(env, bin, &fx.args, &start);
    let wire = bodies_text(&bodies);
    for needle in expected.needles {
        assert!(!wire.contains(needle), "wire leaked {needle}: {wire}");
    }
    let tool_rows: Vec<&Value> = bodies
        .iter()
        .filter_map(|body| match body {
            crate::Body::Checkpoint { data, .. } if data.get("tool").is_some() => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(
        tool_rows.len(),
        2,
        "expected both tool checkpoints (start and end): {wire}"
    );
    assert_eq!(tool_rows[0]["turn"], 1);
    assert_eq!(
        tool_rows[0].get("target").and_then(Value::as_str),
        Some(expected.target)
    );
    assert_eq!(tool_rows[1]["turn"], 1);
    assert_eq!(tool_rows[0].get("tool_use_id"), None);
    assert_eq!(tool_rows[1].get("is_error"), None);
    let result = bodies
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                status: crate::ResultStatus::Succeeded,
                result: Some(value),
                error: None,
                refusal: None,
                ..
            } => Some(value),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected completed Result body: {wire}"));
    assert_eq!(
        result.get("notes").and_then(Value::as_str),
        Some(expected.notes)
    );
}

fn checkpoint_rows(bodies: &[crate::Body]) -> Vec<&Value> {
    bodies
        .iter()
        .filter_map(|body| match body {
            crate::Body::Checkpoint { data, .. } => Some(data),
            _ => None,
        })
        .collect()
}

fn bodies_text(bodies: &[crate::Body]) -> String {
    serde_json::to_string(bodies).unwrap()
}

fn assert_masked_ultra_answer_and_result(
    env: &mut EnvGuard,
    dir: &Path,
    workdir: &Path,
    args: &[String],
    seat: &SeatArgv,
    input: &Value,
) {
    let session = ready().lines().next().unwrap().to_owned();
    let declared = boxed_declared_row();
    let (tool_start, tool_end) =
        tool_pair("call-fixture-access-token", "dir/fixture-refresh-token.txt");
    let answer_row = assistant_answer_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "oauth EC P-256 1720000000000 fixture-refresh-token fixture-access-token fixture-private-key fixture-dpop-x-coord fixture-dpop-y-coord fixture-dpop-nonce",
    );
    let settled = json!({"type": "agent_settled", "aborted": false});
    let result_file = dir.join("result.json");
    let result_payload = r#"{"result":"pass","notes":"fixture-refresh-token fixture-access-token fixture-private-key"}"#;
    let bin = executable(
        dir,
        "fake-pi-ultra-answer",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\nenv | grep -q 'fixture-refresh-token' && exit 61\nprintf '%s' '{result_payload}' > '{}'\ncat <<'EOF'\n{session}\n{declared}\n{tool_start}\n{tool_end}\n{answer_row}\n{settled}\nEOF\nprintf '%s' '{ULTRA_STDERR_LEAK}' >&2\n",
            result_file.display()
        ),
    );
    let ctx = launch_ctx(&bin, seat, workdir.to_str().unwrap(), input);
    let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    let text = answer(&inv);
    assert!(text.contains("oauth EC P-256 1720000000000"), "{text}");
    assert!(
        text.contains("[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"),
        "{text}"
    );
    for needle in ULTRA_SECRETS {
        assert!(!text.contains(needle), "answer leaked {needle}: {text}");
        assert!(!inv.stderr.contains(needle), "stderr leaked {needle}");
    }
    assert!(inv.stderr.contains("[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"));

    let start = ultra_seat_start(dir, workdir, Some(&result_file), None, &[], false);
    let bodies = drive_seat(env, &bin, args, &start);
    let wire = bodies_text(&bodies);
    for needle in ULTRA_SECRETS {
        assert!(!wire.contains(needle), "wire body leaked {needle}: {wire}");
    }
    let checkpoints = checkpoint_rows(&bodies);
    assert!(
        checkpoints.iter().any(|row| {
            row["turn"] == 1
                && row["tool"] == crate::adapters::DEFAULT_WORKSPACE_TOOL
                && row["target"] == "dir/[secret:GOOGLE_AI_ULTRA_CREDENTIAL].txt"
        }),
        "masked tool checkpoint missing: {checkpoints:?}"
    );
    let result_body = bodies
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                result: Some(value),
                ..
            } => Some(value),
            _ => None,
        })
        .expect("run_seat must emit masked Body::Result");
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
    assert_eq!(
        answer(&inv),
        "fixture-refresh-token fixture-access-token fixture-private-key"
    );
    assert_eq!(inv.stderr, ULTRA_STDERR_LEAK);
}

#[test]
fn ultra_staged_credential_secrets_are_masked_on_every_path() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let input = boxed_ultra_input(fx.dir.path(), None);
    assert_masked_ultra_answer_and_result(
        &mut env,
        fx.dir.path(),
        &fx.workdir,
        &fx.args,
        &fx.seat,
        &input,
    );
    assert_masked_ultra_refusal(fx.dir.path(), &fx.workdir, &fx.seat, &input);
    assert_other_provider_unchanged(fx.dir.path(), &fx.workdir);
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

#[test]
fn ultra_version_probe_refusal_and_error_arm_mask_staged_secrets() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let bin = executable(
        fx.dir.path(),
        "fake-pi-bad-version",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '2.0.0-fixture-private-key+fixture-refresh-token\n'; exit 0; fi\nexit 99\n",
    );
    let mut sealed = boxed_serving();
    sealed.isolation.measured_versions = vec![VERSION.into()];
    let input = json!({
        (SERVING_INPUTS): sealed.value(),
        (ARTIFACT_ROOT): fx.dir.path().join("artifacts"),
    });
    let ctx = launch_ctx(&bin, &fx.seat, fx.workdir_str(), &input);
    let text = invoke_kind(AdapterKind::Pi, &ctx, false)
        .err()
        .expect("incompatible major version must refuse")
        .to_string();
    assert!(
        text.contains(
            "2.0.0-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]+[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
        ),
        "{text}"
    );
    assert!(!text.contains("fixture-private-key"), "{text}");
    assert!(!text.contains("fixture-refresh-token"), "{text}");

    let start = ultra_seat_start(fx.dir.path(), &fx.workdir, None, None, &[VERSION], false);
    let bodies = drive_seat(&mut env, &bin, &fx.args, &start);
    let wire = bodies_text(&bodies);
    assert!(!wire.contains("fixture-private-key"), "{wire}");
    assert!(!wire.contains("fixture-refresh-token"), "{wire}");
    let error_msg = bodies
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                error: Some(err), ..
            } => Some(err.as_str()),
            _ => None,
        })
        .expect("version refusal must emit failed Result");
    assert!(
        error_msg.contains("[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"),
        "{error_msg}"
    );
}

#[test]
fn ultra_declared_and_staged_secrets_mask_overlaps_in_one_pass() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared_row, settled) = stream_frame();

    for (case, decl_name, decl_val, staged_access, outer, fragments) in [
        (
            "declared-inside-staged",
            "DECLARED_INNER",
            "inner-declared-val",
            "head-inner-declared-val-tail",
            "head-inner-declared-val-tail",
            ["head-", "-tail", "inner-declared-val"],
        ),
        (
            "staged-inside-declared",
            "DECLARED_OUTER",
            "lead-inner-staged-tok-end",
            "inner-staged-tok",
            "lead-inner-staged-tok-end",
            ["lead-", "-end", "inner-staged-tok"],
        ),
    ] {
        let entry = format!(
            r#"{{"type":"oauth","refresh":"fixture-refresh-token","access":"{staged_access}","expires":1720000000000,"dpopKey":{{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}}}"#
        );
        write_ultra_auth(&fx.op_agent, &entry);
        let store = fx.dir.path().join(format!("{case}.env"));
        crate::secret::store_set(&store, decl_name, decl_val).unwrap();
        let (tool_start, tool_end) = tool_pair(&format!("id:{outer}"), &format!("p/{outer}"));
        let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", outer);
        let result_file = fx.dir.path().join(format!("{case}-result.json"));
        let bin = executable(
            fx.dir.path(),
            &format!("fake-pi-{case}"),
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\nprintf '{{\"result\":\"pass\",\"notes\":\"%s\"}}' '{outer}' > '{}'\ncat <<'EOF'\n{session}\n{declared_row}\n{tool_start}\n{tool_end}\n{answer_row}\n{settled}\nEOF\nprintf 'err:%s\n' '{outer}' >&2\n",
                result_file.display()
            ),
        );
        let start = ultra_seat_start(
            fx.dir.path(),
            &fx.workdir,
            Some(&result_file),
            Some((&store, &[decl_name])),
            &[],
            false,
        );
        let wire = bodies_text(&drive_seat(&mut env, &bin, &fx.args, &start));
        let boxed_input = boxed_ultra_input(fx.dir.path(), None);
        let ctx = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![
                crate::adapters::tests::binding(decl_name, decl_val),
            ]),
            ..launch_ctx(&bin, &fx.seat, fx.workdir_str(), &boxed_input)
        };
        let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
        let ans = answer(&inv);
        let err_row =
            assistant_error_row("google-ai-ultra", "gemini-4-neon", &format!("401 {outer}"));
        let err_bin = executable(
            fx.dir.path(),
            &format!("fake-pi-{case}-err"),
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\ncat <<'EOF'\n{session}\n{declared_row}\n{err_row}\nEOF\n"
            ),
        );
        let err_start = ultra_seat_start(
            fx.dir.path(),
            &fx.workdir,
            None,
            Some((&store, &[decl_name])),
            &[],
            false,
        );
        let err_wire = bodies_text(&drive_seat(&mut env, &err_bin, &fx.args, &err_start));
        for frag in fragments {
            assert!(!wire.contains(frag), "{case} wire leaked {frag}: {wire}");
            assert!(!ans.contains(frag), "{case} answer leaked {frag}: {ans}");
            assert!(!inv.stderr.contains(frag), "{case} stderr leaked {frag}");
            assert!(!err_wire.contains(frag), "{case} refusal leaked {frag}");
        }
    }
}

#[test]
fn ultra_mid_turn_credential_refresh_is_masked_on_rows_answer_stderr_and_refusal() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared_row, settled) = stream_frame();
    let refreshed_json = r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"refreshed-access-tok-2","expires":1720003600000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"dpopNonce":"refreshed-dpop-nonce-2"}}"#;
    let (tool_start, tool_end) = tool_pair(
        "call-refreshed-access-tok-2",
        "nonce/refreshed-dpop-nonce-2",
    );
    let answer_row = assistant_answer_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "oauth refreshed-access-tok-2 refreshed-dpop-nonce-2 fixture-access-token",
    );
    let result_file = fx.dir.path().join("refresh-result.json");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\nprintf '%s' '{refreshed_json}' > \"$PI_CODING_AGENT_DIR/auth.json\"\nprintf '{{\"result\":\"pass\",\"notes\":\"refreshed-access-tok-2 refreshed-dpop-nonce-2\"}}' > '{}'\ncat <<'EOF'\n{session}\n{declared_row}\n{tool_start}\n{tool_end}\n{answer_row}\n{settled}\nEOF\nprintf 'stderr refreshed-access-tok-2 refreshed-dpop-nonce-2\n' >&2\n",
        result_file.display()
    );
    let bin = executable(fx.dir.path(), "fake-pi-refresh", &script);
    assert_seat_masked_turn(
        &mut env,
        &fx,
        &bin,
        &result_file,
        &MaskedTurnExpectation {
            target: "nonce/[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
            notes: "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
            needles: &[
                "refreshed-access-tok-2",
                "refreshed-dpop-nonce-2",
                "fixture-access-token",
            ],
        },
    );
    let boxed_input = boxed_ultra_input(fx.dir.path(), None);
    let ctx = launch_ctx(&bin, &fx.seat, fx.workdir_str(), &boxed_input);
    let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    assert_eq!(
        answer(&inv),
        "oauth [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    assert!(!inv.stderr.contains("refreshed-access-tok-2"));
    assert!(!inv.stderr.contains("refreshed-dpop-nonce-2"));

    let err_row = assistant_error_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "401 refreshed-access-tok-2 refreshed-dpop-nonce-2",
    );
    let err_bin = executable(
        fx.dir.path(),
        "fake-pi-refresh-err",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\nprintf '%s' '{refreshed_json}' > \"$PI_CODING_AGENT_DIR/auth.json\"\ncat <<'EOF'\n{session}\n{declared_row}\n{err_row}\nEOF\n"
        ),
    );
    let err_start = ultra_seat_start(fx.dir.path(), &fx.workdir, None, None, &[], false);
    let err_wire = bodies_text(&drive_seat(&mut env, &err_bin, &fx.args, &err_start));
    assert!(!err_wire.contains("refreshed-access-tok-2"), "{err_wire}");
    assert!(!err_wire.contains("refreshed-dpop-nonce-2"), "{err_wire}");
}

#[test]
fn ultra_half_written_refresh_keeps_prior_secrets_and_recovers_on_next_valid_write() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared_row, settled) = stream_frame();
    let (partial_tool, partial_end) =
        tool_pair("call-fixture-access-token", "keep/fixture-refresh-token");
    let partial_answer = assistant_answer_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "fixture-access-token fixture-refresh-token",
    );
    let result_file = fx.dir.path().join("partial-result.json");
    // Write a torn byte prefix of auth.json mid-turn before emitting tool rows,
    // then complete the rewrite before exit so live refreshes tolerate a
    // genuinely half-written file while the authoritative post-exit check sees
    // a complete entry.
    let valid_after = format!(r#"{{"google-ai-ultra":{ULTRA_ENTRY}}}"#);
    let torn_file = fx.dir.path().join("partial-auth-torn.json");
    fs::write(&torn_file, &valid_after.as_bytes()[..valid_after.len() / 2]).unwrap();
    let bin = executable(
        fx.dir.path(),
        "fake-pi-partial-refresh",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\ndir=\"${{0%/*}}\"\ncat \"$dir/partial-auth-torn.json\" > \"$PI_CODING_AGENT_DIR/auth.json\"\nprintf '{{\"result\":\"pass\",\"notes\":\"fixture-access-token fixture-refresh-token\"}}' > '{}'\ncat <<'EOF_MID'\n{session}\n{declared_row}\n{partial_tool}\n{partial_end}\nEOF_MID\nprintf '%s' '{valid_after}' > \"$PI_CODING_AGENT_DIR/auth.json\"\ncat <<'EOF_END'\n{partial_answer}\n{settled}\nEOF_END\nprintf 'stderr fixture-refresh-token\n' >&2\n",
            result_file.display()
        ),
    );
    assert_seat_masked_turn(
        &mut env,
        &fx,
        &bin,
        &result_file,
        &MaskedTurnExpectation {
            target: "keep/[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
            notes: "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
            needles: &[
                "fixture-access-token",
                "fixture-refresh-token",
                "fixture-private-key",
            ],
        },
    );

    // Deterministically step AttemptSecrets through half-written -> unreadable
    // -> valid refresh -> half-written to prove monotonic retention and recovery.
    let stage_dir = tempfile::tempdir().unwrap();
    let (_held_stage, staged_path, secrets) = watch_staged_auth(stage_dir.path());
    let mask = |text: &str| crate::secret::mask_projected(text, &secrets.current());
    fs::write(&staged_path, r#"{"google-ai-ultra":{"access":"half"#).unwrap();
    assert_eq!(
        mask("fixture-access-token fixture-refresh-token"),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    fs::remove_file(&staged_path).unwrap();
    assert_eq!(
        mask("fixture-access-token fixture-refresh-token"),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    let refreshed_json = r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"post-partial-access-tok","expires":1720003600000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"dpopNonce":"post-partial-nonce"}}"#;
    fs::write(&staged_path, refreshed_json).unwrap();
    assert_eq!(
        mask("fixture-access-token fixture-refresh-token post-partial-access-tok post-partial-nonce"),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    fs::write(&staged_path, r#"{"google-ai-ultra":{"access":"half"#).unwrap();
    assert_eq!(
        mask("fixture-access-token post-partial-access-tok post-partial-nonce"),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
}

#[test]
fn ultra_staging_refuses_short_secret_fields_and_preserves_non_secret_fields() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let op_agent = dir.path().join("operator-agent");
    env.set(AGENT_DIR_ENV, &op_agent);

    for (entry, expected_field, short_val) in [
        (
            r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"abc","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}"#,
            "access",
            "abc",
        ),
        (
            r#"{"type":"oauth","refresh":"short77","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}"#,
            "refresh",
            "short77",
        ),
        (
            r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopNonce":"n12","dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}"#,
            "dpopNonce",
            "n12",
        ),
        (
            r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"x123456","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}"#,
            "dpopKey.x",
            "x123456",
        ),
        (
            r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"y123456","d":"fixture-private-key"}}"#,
            "dpopKey.y",
            "y123456",
        ),
        (
            r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"k123456"}}"#,
            "dpopKey.d",
            "k123456",
        ),
    ] {
        write_ultra_auth(&op_agent, entry);
        let stage_dir = tempfile::tempdir().unwrap();
        let ultra_stage = test_ultra_stage_dir(stage_dir.path());
        let Err(err) = auth::stage(&ultra_stage) else {
            panic!("expected short secret refusal for {expected_field}");
        };
        let auth::StageError::Walk(auth::SecretWalkError::ShortSecret { ref field, .. }) = err
        else {
            panic!("expected ShortSecret for {expected_field}, got {err:?}");
        };
        assert_eq!(field, expected_field);
        let words = err.to_string();
        assert!(words.contains(expected_field), "{words}");
        assert!(!words.contains(short_val), "refusal echoed secret: {words}");
        assert!(!stage_dir.path().join("auth.json").exists());
    }

    write_ultra_auth(&op_agent, EXACT_EIGHT_ULTRA_ENTRY);
    let stage_dir = tempfile::tempdir().unwrap();
    let ultra_stage = test_ultra_stage_dir(stage_dir.path());
    let staged = auth::stage(&ultra_stage).expect("8-byte secrets must stage");
    let values: Vec<&[u8]> = staged.secrets.iter().map(|(_, v)| v.as_slice()).collect();
    for expected in [
        &b"12345678"[..],
        b"abcdefgh",
        b"nonce123",
        b"dpopx123",
        b"dpopy123",
        b"dpopd123",
    ] {
        assert!(values.contains(&expected), "missing {expected:?}");
    }
    for non_secret in [&b"oauth"[..], b"EC", b"P-256", b"1720000000000"] {
        assert!(
            !values.contains(&non_secret),
            "masked non-secret {non_secret:?}"
        );
    }
}

#[test]
fn ultra_dpop_key_metadata_is_skipped_only_at_the_recorded_depth() {
    let mut env = EnvGuard::lock();
    let mut entry: Value = serde_json::from_str(ULTRA_ENTRY).unwrap();
    entry["dpopKey"]["d"] = json!({"kty": "nested-key-type", "crv": "nested-curve"});
    let fx = UltraFixture::open(&mut env, &entry.to_string());
    let stage_dir = tempfile::tempdir().unwrap();
    let (_held_stage, _, secrets) = watch_staged_auth(stage_dir.path());
    assert_eq!(
        crate::secret::mask_projected("nested-key-type nested-curve EC P-256", &secrets.current()),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] EC P-256"
    );

    for key in ["kty", "crv"] {
        let mut short = entry.clone();
        short["dpopKey"]["d"][key] = json!("tiny");
        write_ultra_auth(&fx.op_agent, &short.to_string());
        assert!(matches!(
            auth::stage(&test_ultra_stage_dir(tempfile::tempdir().unwrap().path())),
            Err(auth::StageError::Walk(auth::SecretWalkError::ShortSecret { field, .. })) if field == format!("dpopKey.d.{key}")
        ));
    }
}

// Independent test table keyed by each API-key variable in help.ndjson order
// so deleting any shared-variable provider row from production fails this test.
const RECORDED_PROVIDERS_BY_VAR: &[(&str, &[&str])] = &[
    ("ANTHROPIC_API_KEY", &["anthropic"]),
    ("ANT_LING_API_KEY", &["ant-ling"]),
    ("OPENAI_API_KEY", &["openai"]),
    (
        "AZURE_OPENAI_API_KEY",
        &["azure-openai", "azure-openai-responses"],
    ),
    ("DEEPSEEK_API_KEY", &["deepseek"]),
    ("NVIDIA_API_KEY", &["nvidia"]),
    ("GEMINI_API_KEY", &["google"]),
    ("GROQ_API_KEY", &["groq"]),
    ("CEREBRAS_API_KEY", &["cerebras"]),
    ("XAI_API_KEY", &["xai"]),
    ("FIREWORKS_API_KEY", &["fireworks"]),
    ("TOGETHER_API_KEY", &["together"]),
    ("BASETEN_API_KEY", &["baseten"]),
    ("OPENROUTER_API_KEY", &["openrouter"]),
    ("AI_GATEWAY_API_KEY", &["ai-gateway", "vercel-ai-gateway"]),
    ("ZAI_API_KEY", &["zai"]),
    ("ZAI_CODING_CN_API_KEY", &["zai-coding-cn"]),
    ("MISTRAL_API_KEY", &["mistral"]),
    ("MINIMAX_API_KEY", &["minimax"]),
    ("MOONSHOT_API_KEY", &["moonshot"]),
    ("OPENCODE_API_KEY", &["opencode", "opencode-go"]),
    ("KIMI_API_KEY", &["kimi-coding", "kimi-for-coding"]),
    ("META_API_KEY", &["meta"]),
    (
        "CLOUDFLARE_API_KEY",
        &[
            "cloudflare",
            "cloudflare-ai-gateway",
            "cloudflare-workers-ai",
        ],
    ),
    ("QWEN_TOKEN_PLAN_TEAM_API_KEY", &["qwen-token-plan"]),
    ("QWEN_TOKEN_PLAN_TEAM_CN_API_KEY", &["qwen-token-plan-cn"]),
    (
        "QWEN_TOKEN_PLAN_INDIVIDUAL_API_KEY",
        &["qwen-token-plan-individual"],
    ),
    (
        "QWEN_TOKEN_PLAN_INDIVIDUAL_CN_API_KEY",
        &["qwen-token-plan-individual-cn"],
    ),
    ("XIAOMI_API_KEY", &["xiaomi"]),
    ("XIAOMI_TOKEN_PLAN_CN_API_KEY", &["xiaomi-token-plan-cn"]),
    ("XIAOMI_TOKEN_PLAN_AMS_API_KEY", &["xiaomi-token-plan-ams"]),
    ("XIAOMI_TOKEN_PLAN_SGP_API_KEY", &["xiaomi-token-plan-sgp"]),
    ("AWS_BEARER_TOKEN_BEDROCK", &["amazon-bedrock"]),
];

#[test]
fn signed_out_refusals_cover_every_provider_variable_in_the_help_record() {
    let help = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evidence/adapters/pi-cli-1-9/help.ndjson"),
    )
    .unwrap();
    let mut in_env = false;
    let mut recorded_vars = Vec::new();
    for line in help.lines() {
        if line == "Environment Variables:" {
            in_env = true;
            continue;
        }
        if in_env && line.starts_with("Built-in Tool Names:") {
            break;
        }
        if !in_env {
            continue;
        }
        let Some((var, _)) = line.trim().split_once(" - ") else {
            continue;
        };
        let var = var.trim();
        if var.starts_with("PI_")
            || matches!(
                var,
                "ANTHROPIC_AUTH_TOKEN"
                    | "ANTHROPIC_OAUTH_TOKEN"
                    | "AZURE_OPENAI_BASE_URL"
                    | "AZURE_OPENAI_RESOURCE_NAME"
                    | "AZURE_OPENAI_API_VERSION"
                    | "AZURE_OPENAI_DEPLOYMENT_NAME_MAP"
                    | "CLOUDFLARE_ACCOUNT_ID"
                    | "CLOUDFLARE_GATEWAY_ID"
                    | "AWS_PROFILE"
                    | "AWS_ACCESS_KEY_ID"
                    | "AWS_SECRET_ACCESS_KEY"
                    | "AWS_REGION"
            )
        {
            continue;
        }
        recorded_vars.push(var.to_owned());
    }
    let expected_vars: Vec<&str> = RECORDED_PROVIDERS_BY_VAR
        .iter()
        .map(|&(var, _)| var)
        .collect();
    assert_eq!(recorded_vars, expected_vars);

    let missing = replay!("ultra-err-missing-credential");
    for &(var, providers) in RECORDED_PROVIDERS_BY_VAR {
        for &provider in providers {
            let pin = format!("{provider}/sample-model");
            let (inv, _) = missing.drive((&pin, "high"), Vec::new());
            assert_eq!(
                words(&inv.unwrap()),
                format!("not_logged_in: pi found no API key; set {var}"),
                "provider {provider}"
            );
        }
    }
    let (unlisted, _) = missing.drive(("custom-unlisted/model", "high"), Vec::new());
    assert_eq!(
        words(&unlisted.unwrap()),
        "not_logged_in: pi found no API key for custom-unlisted"
    );
}

#[test]
fn non_ultra_seat_with_external_scratch_dir_stages_under_host_root_as_on_main() {
    use crate::hands::SEALED_REACH;
    use brokkr_protocol::hands_data::{Git, Sealed, Source};

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external_scratch = dir.path().join("ro-scratch");
    fs::create_dir_all(&workdir).unwrap();
    fs::create_dir_all(&external_scratch).unwrap();
    fs::set_permissions(&external_scratch, fs::Permissions::from_mode(0o500)).unwrap();

    let args = strings(&[MODEL_FLAG, FLASH, THINKING_FLAG, "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let host_root = Path::new("/tmp").canonicalize().unwrap();
    let reach = Sealed::new(
        dir.path().to_path_buf(),
        Source::new(workdir.clone(), None),
        Some(Git::new(
            Source::new(host_root.join("git-dir"), None),
            Source::new(host_root.clone(), None),
        )),
        Vec::new(),
        None,
    );
    let input = json!({"scratch_dir": external_scratch, (SEALED_REACH): reach});

    let ctx = launch_ctx("pi", &seat, workdir.to_str().unwrap(), &input);
    let plan = PiDriver
        .plan_launch(&ctx, false)
        .expect("non-Ultra seat must not stage inside read-only scratch_dir");
    let staged_dir = plan._engine_dir.path().canonicalize().unwrap();
    assert!(staged_dir.starts_with(&host_root));
    assert!(!staged_dir.starts_with(external_scratch.canonicalize().unwrap()));
    assert!(!plan._engine_dir.path().join("auth.json").exists());
    let agent_flag = plan
        .command
        .windows(2)
        .find_map(|pair| (pair[0] == "--agent-dir").then_some(pair[1].as_str()))
        .unwrap();
    assert_eq!(Path::new(agent_flag), plan._engine_dir.path());
    drop(plan);

    let session = ready().lines().next().unwrap().to_owned();
    let answer_row = assistant_answer_row("deepseek", "deepseek-flash", "READY");
    let settled = json!({"type": "agent_settled", "aborted": false});
    let bin = executable(
        dir.path(),
        "fake-pi-non-ultra-ro-scratch",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\n'; exit 0; fi\ncat >/dev/null\n[ ! -e \"$PI_CODING_AGENT_DIR/auth.json\" ] || exit 63\ncat <<'EOF'\n{session}\n{answer_row}\n{settled}\nEOF\n"
        ),
    );
    let toolchain = mcp::host_config::tests::present_toolchain_bind_case();
    let mut non_ultra_inputs = vec![input];
    if let Some(ref case) = toolchain {
        non_ultra_inputs.push(json!({"scratch_dir": case.scratch, (SEALED_REACH): reach}));
    } else {
        eprintln!(
            "skipping toolchain-bind scratch case in non-Ultra test: no workspace_host_mounts entry exists as a directory on this host"
        );
    }
    for non_ultra_input in non_ultra_inputs {
        let launch = launch_ctx(&bin, &seat, workdir.to_str().unwrap(), &non_ultra_input);
        let plan = PiDriver
            .plan_launch(&launch, false)
            .expect("non-Ultra seat must stage under host root even with toolchain-bind scratch");
        assert!(plan
            ._engine_dir
            .path()
            .canonicalize()
            .unwrap()
            .starts_with(&host_root));
        drop(plan);
        let (inv, _) = invoke_kind(AdapterKind::Pi, &launch, false).unwrap();
        assert_eq!(answer(&inv), "READY");
    }

    let args = strings(&[MODEL_FLAG, NEON, THINKING_FLAG, "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &args);
    let mut boxed = boxed_ultra_input(dir.path(), None);
    boxed[SEALED_REACH] = json!(reach);
    let mut ultra_cases = vec![(None, host_root.clone(), host_root)];
    if let Some(case) = toolchain {
        ultra_cases.push((Some(case.scratch), case.expected_root, case.expected_bind));
    }
    for (scratch, root, bind) in ultra_cases {
        if let Some(scratch) = scratch {
            boxed["scratch_dir"] = json!(scratch);
        }
        let ctx = launch_ctx(&bin, &seat, workdir.to_str().unwrap(), &boxed);
        assert!(matches!(
            PiDriver.plan_launch(&ctx, false),
            Err(DriverError::PiLaunch(LaunchError::StageRoot(mcp::StageRootError::InsideMount {
                root: actual_root, bind: actual_bind,
            }))) if actual_root == root && actual_bind == bind
        ));
    }
    fs::set_permissions(&external_scratch, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn ultra_stage_root_under_box_toolchain_bind_refuses_launch() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let external = fx.dir.path().join("external-scratch");
    let in_work = fx.workdir.join(".brokkr/work/scratch");
    fs::create_dir_all(&external).unwrap();
    fs::create_dir_all(&in_work).unwrap();
    let cwd = fx.workdir_str();

    // External scratch_dir under a present toolchain bind must refuse naming resolved root and bind.
    if let Some(case) = mcp::host_config::tests::present_toolchain_bind_case() {
        let bad_input = boxed_ultra_input(fx.dir.path(), Some(&case.scratch));
        let bad_ctx = launch_ctx("pi", &fx.seat, cwd, &bad_input);
        let err = match PiDriver.plan_launch(&bad_ctx, false) {
            Err(err) => err,
            Ok(_) => panic!("scratch_dir under {} must refuse", case.raw_bind.display()),
        };
        let text = err.to_string();
        assert!(
            matches!(
                err,
                DriverError::PiLaunch(LaunchError::StageRoot(
                    crate::adapters::mcp::StageRootError::InsideMount { ref root, ref bind }
                )) if root == &case.expected_root && bind == &case.expected_bind
            ),
            "expected StageRoot::InsideMount({}, {}), got: {err:?}",
            case.expected_root.display(),
            case.expected_bind.display()
        );
        assert!(
            text.contains(&case.expected_root.display().to_string()),
            "must name stage root: {text}"
        );
        assert!(
            text.contains(&case.expected_bind.display().to_string()),
            "must name mounted bind: {text}"
        );
    } else {
        eprintln!(
            "skipping toolchain-bind refusal case: no workspace_host_mounts entry exists as a directory on this host"
        );
    }

    // External scratch_dir outside box mounts stages there.
    let ok_input = boxed_ultra_input(fx.dir.path(), Some(&external));
    let ok_ctx = launch_ctx("pi", &fx.seat, cwd, &ok_input);
    let ok_plan = PiDriver.plan_launch(&ok_ctx, false).unwrap();
    assert!(ok_plan
        ._engine_dir
        .path()
        .canonicalize()
        .unwrap()
        .starts_with(external.canonicalize().unwrap()));
    drop(ok_plan);

    // Absent and in-workdir scratch_dir stage under host_config_root as today.
    let host_root = crate::adapters::mcp::host_config_root(cwd, &json!({})).unwrap();
    for scratch in [None, Some(in_work.as_path())] {
        let input = boxed_ultra_input(fx.dir.path(), scratch);
        let ctx = launch_ctx("pi", &fx.seat, cwd, &input);
        let plan = PiDriver.plan_launch(&ctx, false).unwrap();
        assert!(plan
            ._engine_dir
            .path()
            .canonicalize()
            .unwrap()
            .starts_with(&host_root));
    }
}

#[test]
fn ultra_secret_walk_covers_arrays_and_refuses_non_string_secrets() {
    let mut env = EnvGuard::lock();
    let array_entry = r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":["fixture-array-key-one","fixture-array-key-two"]}}"#;
    let fx = UltraFixture::open(&mut env, array_entry);
    let stage_dir = fx.dir.path().join("stage");
    fs::create_dir_all(&stage_dir).unwrap();

    // Array of sufficiently long strings under dpopKey.d is staged, length-checked and masked.
    let ultra_stage = test_ultra_stage_dir(&stage_dir);
    let staged = auth::stage(&ultra_stage).expect("array of >=8-byte strings stages");
    let secrets = crate::drivers::secret_mask::AttemptSecrets::new(Vec::new());
    secrets.watch_staged(
        staged.path.clone(),
        staged.digest,
        staged.secrets,
        auth::read_refreshed_secrets,
    );
    let masked = crate::secret::mask_projected(
        "first=fixture-array-key-one second=fixture-array-key-two",
        &secrets.current(),
    );
    assert_eq!(
        masked,
        "first=[secret:GOOGLE_AI_ULTRA_CREDENTIAL] second=[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );

    // Refresh walk also collects strings inside arrays while enforcing recorded metadata types.
    let refreshed_array = r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":["refreshed-array-secret"]}}}"#;
    fs::write(&staged.path, refreshed_array).unwrap();
    let masked_refreshed =
        crate::secret::mask_projected("new=refreshed-array-secret", &secrets.current());
    assert_eq!(masked_refreshed, "new=[secret:GOOGLE_AI_ULTRA_CREDENTIAL]");

    // Array containing a short string refuses naming the field, never the value.
    write_ultra_auth(
        &fx.op_agent,
        r#"{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":["abc"]}}"#,
    );
    let sub = fx.dir.path().join("stage-short-arr");
    fs::create_dir_all(&sub).unwrap();
    let ultra_sub = test_ultra_stage_dir(&sub);
    let err = auth::stage(&ultra_sub)
        .err()
        .expect("short string inside array must refuse");
    let text = err.to_string();
    assert!(
        matches!(err, auth::StageError::Walk(auth::SecretWalkError::ShortSecret { ref field, .. }) if field == "dpopKey.d[0]"),
        "expected ShortSecret on dpopKey.d[0], got: {err:?}"
    );
    assert!(text.contains("dpopKey.d[0]"), "{text}");
    assert!(!text.contains("abc"), "must not echo secret bytes: {text}");

    // Non-string scalar values (number, bool, null, and number inside array) refuse naming field.
    for (case_name, d_json, expected_field, forbidden) in [
        ("number", "123456789", "dpopKey.d", "123456789"),
        ("bool", "true", "dpopKey.d", "true"),
        ("null", "null", "dpopKey.d", "null"),
        (
            "number-in-array",
            r#"["fixture-array-key-one",987654321]"#,
            "dpopKey.d[1]",
            "987654321",
        ),
    ] {
        write_ultra_auth(
            &fx.op_agent,
            &format!(
                r#"{{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":{d_json}}}}}"#
            ),
        );
        let sub = fx.dir.path().join(format!("stage-{case_name}"));
        fs::create_dir_all(&sub).unwrap();
        let ultra_sub = test_ultra_stage_dir(&sub);
        let err = auth::stage(&ultra_sub)
            .err()
            .unwrap_or_else(|| panic!("{case_name} must refuse"));
        let text = err.to_string();
        assert!(
            matches!(err, auth::StageError::Walk(auth::SecretWalkError::NonStringSecret { ref field, .. }) if field == expected_field),
            "{case_name}: expected NonStringSecret on {expected_field}, got: {err:?}"
        );
        assert!(text.contains(expected_field), "{case_name}: {text}");
        assert!(
            !text.contains(forbidden),
            "{case_name}: must not leak value: {text}"
        );
    }
}

#[test]
fn ultra_turn_refuses_promptly_when_child_replaces_staged_auth_with_fifo_symlink_or_oversize() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", "READY");

    for (name, tamper, check) in [
        (
            "fake-pi-fifo-auth",
            r#"rm -f "$PI_CODING_AGENT_DIR/auth.json" && mkfifo "$PI_CODING_AGENT_DIR/auth.json""#,
            "fifo",
        ),
        (
            "fake-pi-symlink-auth",
            r#"rm -f "$PI_CODING_AGENT_DIR/auth.json" && ln -s /dev/zero "$PI_CODING_AGENT_DIR/auth.json""#,
            "symlink",
        ),
        (
            "fake-pi-oversize-auth",
            r#"{ printf 'OVERSIZE_SENTINEL_BYTES'; dd if=/dev/zero bs=1024 count=1025 2>/dev/null | tr '\0' 'A'; } > "$PI_CODING_AGENT_DIR/auth.json""#,
            "oversize",
        ),
    ] {
        let bin = executable(
            fx.dir.path(),
            name,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi\ncat >/dev/null\n{tamper}\ncat <<'EOF'\n{session}\n{declared}\n{answer_row}\n{settled}\nEOF\n"
            ),
        );
        let began = std::time::Instant::now();
        let err = match fx.invoke_boxed(&bin) {
            Err(err) => err,
            Ok(_) => panic!("{name}: tampered auth.json must refuse the turn"),
        };
        assert!(
            began.elapsed() < std::time::Duration::from_secs(5),
            "{name}: refusal must be prompt, took {:?}",
            began.elapsed()
        );
        let text = err.to_string();
        assert!(text.contains("auth.json"), "{name}: must name path: {text}");
        assert!(
            !text.contains("OVERSIZE_SENTINEL_BYTES"),
            "{name}: must never leak file bytes: {text}"
        );
        match (check, err) {
            (
                "fifo",
                DriverError::PiLaunch(LaunchError::StagedRefresh(
                    StagedRefreshError::NotRegularFile { .. },
                )),
            )
            | (
                "symlink",
                DriverError::PiLaunch(LaunchError::StagedRefresh(StagedRefreshError::Symlink {
                    ..
                })),
            )
            | (
                "oversize",
                DriverError::PiLaunch(LaunchError::StagedRefresh(StagedRefreshError::Oversize {
                    ..
                })),
            ) => {}
            (_, other) => panic!("{name}: unexpected error variant: {other:?}"),
        }
    }
}

#[test]
fn ultra_turn_refuses_when_pi_deletes_the_refreshed_auth_file() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let token = "new-token-from-deleted-auth";
    let refreshed = json!({"google-ai-ultra": {"access": token}});
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", token);
    let (tool_row, _) = tool_pair("call-after-deletion", token);
    let observed_path = fx.dir.path().join("observed-path");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-deletes-auth",
        &format!(
            "#!/bin/sh
set -e
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
printf '%s' \"$auth\" > '{}'
printf '%s' '{refreshed}' > \"$auth\"
rm \"$auth\"
cat <<'EOF_ROWS'
{session}
{declared}
{tool_row}
{answer_row}
{settled}
EOF_ROWS
printf '%s\\n' '{token}' >&2
",
            observed_path.display()
        ),
    );
    let Err(err) = fx.invoke_boxed(&bin) else {
        panic!("deleted auth.json must refuse the turn");
    };
    let expected = StagedRefreshError::Unreadable {
        path: fs::read_to_string(observed_path).unwrap().into(),
        kind: std::io::ErrorKind::NotFound,
    };
    assert!(matches!(
        &err,
        DriverError::PiLaunch(LaunchError::StagedRefresh(actual)) if *actual == expected
    ));
    let text = err.to_string();
    assert_eq!(text, expected.to_string());
    for secret in ULTRA_SECRETS.into_iter().chain([token]) {
        assert!(!text.contains(secret), "{text}");
    }

    assert_seat_refuses_without_token(&mut env, &fx, &bin, token);
}

#[test]
fn ultra_replaced_auth_refuses_before_the_version_probe() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let marker = fx.dir.path().join("probe-started");
    let bin = executable(
        fx.dir.path(),
        "fake-pi",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then touch '{}'; fi\n",
            marker.display()
        ),
    );
    let start = ultra_seat_start(fx.dir.path(), &fx.workdir, None, None, &[VERSION], false);
    let ctx = launch_ctx(&bin, &fx.seat, fx.workdir_str(), &start["input"]);
    let plan = PiDriver.plan_launch(&ctx, false).unwrap();
    let auth = Path::new(&plan.agent_dir).join("auth.json");
    fs::remove_file(&auth).unwrap();
    std::os::unix::fs::symlink(fx.op_agent.join("auth.json"), &auth).unwrap();

    let result = crate::drivers::tests::helpers::run_with(false, |run| {
        crate::drivers::invoke_planned(&PiDriver, plan, &ctx, run)
    });
    assert!(matches!(
        result,
        Err(DriverError::PiLaunch(LaunchError::StagedRefresh(StagedRefreshError::Symlink { path })))
            if path == auth
    ));
    assert!(!marker.exists(), "pi probed with a replaced credential");
}

#[test]
fn ultra_version_probe_fifo_refuses_before_the_turn_spawns() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let started = fx.dir.path().join("turn-started");
    let observed_path = fx.dir.path().join("observed-path");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-probe-fifo",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then
    auth=\"$PI_CODING_AGENT_DIR/auth.json\"
    printf '%s' \"$auth\" > '{}'
    rm \"$auth\"
    mkfifo \"$auth\"
    printf '1.9.0 fixture-private-key fixture-refresh-token\\n'
    exit 0
fi
touch '{}'
exit 63
",
            observed_path.display(),
            started.display(),
        ),
    );
    let start = ultra_seat_start(fx.dir.path(), &fx.workdir, None, None, &["1.9.0"], false);
    let bodies = drive_seat(&mut env, &bin, &fx.args, &start);
    assert!(
        !started.exists(),
        "the turn spawned after the probe left a FIFO"
    );
    let path = fs::read_to_string(observed_path).unwrap();
    let expected =
        format!("staged credential path '{path}' is not a regular file and cannot be read");
    let errors: Vec<_> = bodies
        .iter()
        .filter_map(|body| match body {
            crate::Body::Result {
                status: crate::ResultStatus::Failed,
                error,
                ..
            } => error.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(errors, [expected]);
    let wire = bodies_text(&bodies);
    for secret in ULTRA_SECRETS {
        assert!(!wire.contains(secret), "{wire}");
    }
}

fn assert_seat_refuses_without_token(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    bin: &str,
    token: &str,
) {
    let start = ultra_seat_start(fx.dir.path(), &fx.workdir, None, None, &[], false);
    let (complete, bodies) = capture_seat(env, bin, &fx.args, &start);
    assert!(!complete);
    assert!(!bodies
        .iter()
        .any(|body| matches!(body, crate::Body::Result { .. })));
    let wire = bodies_text(&bodies);
    assert!(!wire.contains(token), "{wire}");
}

mod guards;
