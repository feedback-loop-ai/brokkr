//! L5 at the engine dispatch boundary: a boxed Pi Ultra seat serving the
//! production Pi adapter with a configured cooldown host.
//!
//! 1. An unmarked per-minute 429 before the turn emits work produces a typed
//!    `rate_limit` refusal on `pi/google-ai-ultra`. Because Pi does not
//!    advertise the one-turn probe, the engine parks for the operator with no
//!    automatic retry and no probe attempt.
//! 2. The same 429 after the turn has emitted work is a lost attempt (decision
//!    0103: typed refusals are pre-session only): no typed refusal or cooldown
//!    wait is sent, the cooldown/probe-park path is not entered, and the engine
//!    parks the attempt as indeterminate with only the first attempt having
//!    reached Pi (`pi.count == 1`, no automatic retry).

use super::quota::{bind_served_seat, executable, HARNESS_LINE};
use super::*;
use crate::agents::{McpHands, McpHost, McpInvocation, McpShape};

#[cfg(unix)]
const SERVE_PI: &str = "BROKKR_COOLDOWN_TESTS_SERVE_PI";

#[cfg(unix)]
const ULTRA_MODEL: &str = "google-ai-ultra/gemini-4-neon";

#[cfg(unix)]
fn serve_pi_when_spawned() {
    if std::env::var_os(SERVE_PI).is_none() {
        return;
    }
    let extra = std::env::var(format!("{SERVE_PI}_EXTRA")).unwrap_or_default();
    let extra = extra.split_whitespace().map(str::to_string).collect();
    let served = brokkr_drivers::adapters::serve(
        brokkr_drivers::adapters::AdapterKind::Pi,
        extra,
        || Ok(()),
    );
    std::process::exit(if served.is_ok() { 0 } else { 70 });
}

#[cfg(unix)]
fn write_synthetic_ultra_auth(dir: &Path) -> PathBuf {
    let agent_dir = dir.join("op-agent");
    std::fs::create_dir_all(&agent_dir).unwrap();
    let auth = json!({
        "google-ai-ultra": {
            "type": "oauth",
            "refresh": "synthetic-refresh-token",
            "access": "synthetic-access-token",
            "expires": 1720000000000_u64,
            "dpopKey": {
                "kty": "EC",
                "crv": "P-256",
                "x": "synthetic-dpop-x-coord",
                "y": "synthetic-dpop-y-coord",
                "d": "synthetic-dpop-private"
            }
        }
    });
    std::fs::write(agent_dir.join("auth.json"), auth.to_string()).unwrap();
    agent_dir
}

#[cfg(unix)]
fn pi_cooldown_host(dir: &Path) -> PathBuf {
    let path = dir.join("pi-host.json");
    std::fs::write(
        &path,
        json!({
            "schema": "forge.host/v2",
            "providers": {
                "pi": {
                    "ceiling": 4,
                    "routes": {
                        "google-ai-ultra": {"ceiling": 4, "class": "cloud"}
                    }
                }
            },
            "floors": [{"floor_bytes": 1, "path": "/"}],
            "boxed_builds": {"ceiling": 1},
            "cooldowns": {"default_seconds": 1, "max_seconds": 60}
        })
        .to_string(),
    )
    .unwrap();
    path
}

#[cfg(unix)]
fn fake_pi_script(dir: &Path, emit_work_before_429: bool) -> PathBuf {
    let ws = brokkr_drivers::adapters::DEFAULT_WORKSPACE_TOOL;
    let session = json!({"type": "session", "version": 3, "id": "pi-l5-test", "timestamp": "2026-12-15T00:00:00Z", "cwd": "/work"});
    let declared = json!({
        "type": "message_end",
        "message": {"role": "system", "toolsAdded": [{"name": ws}]}
    });
    let tool_start = json!({
        "type": "tool_execution_start",
        "toolCallId": "call-work-1",
        "toolName": ws,
        "args": {"path": "work.txt"}
    });
    let tool_end = json!({
        "type": "tool_execution_end",
        "toolCallId": "call-work-1",
        "toolName": ws,
        "isError": false
    });
    let err_429 = json!({
        "type": "message_end",
        "message": {
            "role": "assistant",
            "provider": "google-ai-ultra",
            "model": "gemini-4-neon",
            "thinkingLevel": "high",
            "stopReason": "error",
            "errorMessage": "429 Per-minute request limit reached.",
            "usage": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            "content": []
        }
    });
    let answer = json!({
        "type": "message_end",
        "message": {
            "role": "assistant",
            "provider": "google-ai-ultra",
            "model": "gemini-4-neon",
            "thinkingLevel": "high",
            "stopReason": "stop",
            "usage": {"input": 10, "output": 5, "cacheRead": 0, "cacheWrite": 0},
            "content": [{"type": "text", "text": "READY"}]
        }
    });
    let settled = json!({"type": "agent_settled", "aborted": false});
    let (attempt1_tag, work_rows) = if emit_work_before_429 {
        (
            "attempt:work-then-429",
            format!("{tool_start}\n{tool_end}\n"),
        )
    } else {
        ("attempt:429", String::new())
    };
    let script = format!(
        r#"#!/bin/sh
set -e
if [ "$1" = --version ]; then printf '1.9.0\n'; exit 0; fi
dir="${{0%/*}}"
n=$(cat "$dir/pi.count" 2>/dev/null || echo 0)
n=$((n+1))
printf '%s' "$n" > "$dir/pi.count"
prompt=$(cat)
if [ "$n" -eq 1 ]; then
  printf '%s\n' '{attempt1_tag}' >> "$dir/work.log"
  cat <<'EOF_429'
{session}
{declared}
{work_rows}{err_429}
{settled}
EOF_429
  exit 0
fi
printf '%s\n' 'attempt:succeed' >> "$dir/work.log"
result=$(printf '%s\n' "$prompt" | grep '/.forge/results/' | head -n 1 | sed 's/^[[:space:]]*//')
printf '%s' '{{"result":"complete","notes":"recovered"}}' > "$result"
cat <<'EOF_OK'
{session}
{declared}
{answer}
{settled}
EOF_OK
"#
    );
    executable(&dir.join("fake-pi"), &script)
}

#[cfg(unix)]
fn serve_pi_driver(dir: &Path, test_name: &str) -> PathBuf {
    let this = format!(
        "{}::{test_name}",
        module_path!().split_once("::").unwrap().1
    );
    let body = format!(
        r#"#!/bin/sh
shift 3
dir="${{0%/*}}"
mkdir -p "$dir/home"
{SERVE_PI}=1 {SERVE_PI}_EXTRA="$*" PI_CODING_AGENT_DIR="$dir/op-agent" \
BROKKR_PI_BIN="$dir/fake-pi" HOME="$dir/home" '{exe}' '{this}' --exact --nocapture \
--test-threads=1 -q | grep --line-buffered -v -x '{HARNESS_LINE}'
"#,
        exe = std::env::current_exe().unwrap().display(),
    );
    executable(&dir.join("serve-pi"), &body)
}

#[cfg(unix)]
fn pi_boxed_served(bundle: &mut crate::bundle::Bundle, label: &str, link: &Candidate) {
    let (pi, asks, outcome) = bind_served_seat(bundle, label, "docs/examples/adapters", "pi", link);
    let spec = HandsSpec {
        network: false,
        binds: Vec::new(),
        max_cpus: None,
        egress: None,
    };
    bundle.hands.insert(label.into(), spec.clone());
    crate::engine::effect_replay::tests::pin_worktree_reach(&mut bundle.manifest, &[label]);
    let strict = [McpInvocation::Cold, McpInvocation::Replacement]
        .into_iter()
        .map(|invocation| {
            let shape = McpShape {
                invocation,
                hands: McpHands::Boxed,
                host: McpHost::Linux,
            };
            let ambient = pi.mcp.isolation(&shape).ambient;
            (shape, ambient)
        })
        .collect();
    let measured_versions = pi
        .mcp
        .measured_versions()
        .into_iter()
        .map(str::to_string)
        .collect();
    let site = bundle.sites.entry(label.into()).or_default();
    site.hands = crate::bundle::HandsState::Hands(spec);
    site.capabilities = Some(crate::capabilities::SiteCapabilities {
        asks,
        outcomes: vec![outcome],
        strict: vec![strict],
        measured_versions: vec![measured_versions],
    });
}

#[cfg(unix)]
fn setup_pi_ultra_engine(
    test_name: &str,
    emit_work_before_429: bool,
) -> (tempfile::TempDir, PathBuf, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let _op_agent = write_synthetic_ultra_auth(&root);
    let _fake = fake_pi_script(&root, emit_work_before_429);
    let driver = serve_pi_driver(&root, test_name);
    let argv = vec![
        driver.to_string_lossy().into_owned(),
        "driver".into(),
        "pi".into(),
        "--".into(),
        "--model".into(),
        ULTRA_MODEL.into(),
        "--thinking".into(),
        "high".into(),
    ];
    let mut limits = work(2);
    limits.timeout_seconds = 20;
    let mut link = candidate("pi", ULTRA_MODEL, argv);
    let spec = HandsSpec {
        network: false,
        binds: Vec::new(),
        max_cpus: None,
        egress: None,
    };
    if let Lowering::Composed(ref mut composition) = link.lowering {
        composition.mcp = crate::bundle::McpIntent::Hands;
        composition.serving.spec = Some(spec);
    }
    std::fs::create_dir_all(root.join("work")).unwrap();
    let mut compiled = bundle(&root, chain(vec![link.clone()]));
    compiled.seats.get_mut("work").unwrap().limits = limits;
    pi_boxed_served(&mut compiled, "work", &link);
    let store = brokkr_store::Store::open(&root.join("forge.db")).unwrap();
    let mut engine = Engine::start(store, compiled, "Feature", Some(root.join("work"))).unwrap();
    let seat_home = root.join("seat-home");
    std::fs::create_dir_all(&seat_home).unwrap();
    crate::engine::seat_tree::HOME.set(Some(seat_home));
    engine.boundary = brokkr_core::realms::Boundary::Namespace;
    engine.cooldown.host = Some(pi_cooldown_host(&root));
    let (engine, _clock) = with_clock_at(engine, ahead_of(OffsetDateTime::now_utc()));
    (dir, root, engine)
}

#[cfg(unix)]
#[test]
fn pi_per_minute_429_with_configured_cooldown_parks_without_retry_or_probe() {
    serve_pi_when_spawned();
    own_engine!();

    let (_dir, root, mut engine) = setup_pi_ultra_engine(
        "pi_per_minute_429_with_configured_cooldown_parks_without_retry_or_probe",
        false,
    );
    engine.drive().unwrap();

    // Only attempt 1 reached the fake Pi binary: no probe and no automatic retry.
    assert_eq!(logs(&root, "work"), ["attempt:429"]);
    assert_eq!(std::fs::read_to_string(root.join("pi.count")).unwrap(), "1");
    let started = starts(&engine);
    assert_eq!(started.len(), 1, "{started:?}");
    let reason = park_reason(&engine);
    assert!(reason.contains("does not advertise the probe"), "{reason}");

    let events = engine.store.load(&engine.run_id).unwrap();
    assert!(
        !events
            .iter()
            .any(|event| event.event_type == EventType::EffectIndeterminate),
        "pre-work 429 must be a typed refusal, not a lost attempt"
    );
    let failed_events = failed(&engine);
    assert_eq!(failed_events.len(), 1, "{failed_events:?}");
    let refused = &failed_events[0].payload;
    assert_eq!(refused["replay"]["basis"], "pre_session_refusal");
    assert_eq!(refused["start_failure"], true);
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|text| text.contains("rate_limit: 429 Per-minute request limit reached.")),
        "{refused}"
    );
    let waits = &refused["waits"];
    assert_eq!(waits[0]["provider"], "pi");
    assert_eq!(waits[0]["route"], "google-ai-ultra");
    assert_eq!(waits[0]["seconds"], 1);
    assert_eq!(
        waits[0]["words"],
        "rate_limit: 429 Per-minute request limit reached."
    );
}

#[cfg(unix)]
#[test]
fn pi_per_minute_429_after_emitted_work_is_a_lost_attempt_without_cooldown_park() {
    serve_pi_when_spawned();
    own_engine!();

    let (_dir, root, mut engine) = setup_pi_ultra_engine(
        "pi_per_minute_429_after_emitted_work_is_a_lost_attempt_without_cooldown_park",
        true,
    );
    engine.drive().unwrap();

    // Post-work 429 is a lost attempt (decision 0103: typed refusals are pre-session only),
    // so the driver sends no Result after accepting, no cooldown wait or probe park runs, and
    // the engine parks the attempt as indeterminate rather than entering the rate-limit path.
    assert_eq!(logs(&root, "work"), ["attempt:work-then-429"]);
    assert_eq!(std::fs::read_to_string(root.join("pi.count")).unwrap(), "1");
    let started = starts(&engine);
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        failed(&engine).is_empty(),
        "lost attempt emits no pre-session EffectFailed"
    );
    let reason = park_reason(&engine);
    assert!(
        reason.contains("indeterminate: driver exited after accepting, before a result"),
        "{reason}"
    );
    assert!(
        !reason.contains("does not advertise the probe"),
        "post-work 429 must not enter the cooldown probe-park path: {reason}"
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let indeterminate = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .expect("post-work 429 must record EffectIndeterminate (lost attempt)");
    assert_eq!(
        indeterminate.payload["replay"]["basis"],
        "uncertain_outcome_undeclared"
    );
    assert!(
        indeterminate.payload["reason"]
            .as_str()
            .is_some_and(|text| text.contains("driver exited after accepting, before a result")),
        "{}",
        indeterminate.payload
    );
    assert!(
        events
            .iter()
            .all(|event| event.payload.get("waits").is_none()),
        "post-work 429 must record no cooldown wait: {events:?}"
    );
}
