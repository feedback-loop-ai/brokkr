use std::fs;
use std::os::unix::fs::PermissionsExt;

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
        (replay!("signed-out"), "qwen-token-plan-individual/qwen4-max",
            "not_logged_in: pi found no API key; set QWEN_TOKEN_PLAN_API_KEY"),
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
        assert_eq!(words(&invocation), format!("{prefix}{error}"));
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

const ULTRA_ENTRY: &str = r#"{"type":"oauth","refresh":"fixture-refresh","access":"fixture-access","expires":1720000000000,"dpopKey":{"d":"fixture-private-key"},"dpopNonce":"fixture-nonce"}"#;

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
