//! The real `brokkr driver vibe` process over a fake Vibe CLI.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brokkr_protocol::native_controls as nc;
use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde_json::{json, Value};

const PIN: &str = "mistral-large-4-0";
const KEY: &str = "vibe-secret-key-1234";
const OIDC: &str = "oidc-access-secret-5678";

const ABORTED_EXPORT: &str = r#"if [ -f "$root/aborted-export" ]; then
  outcome=aborted; stop_reason='"user aborted"'; steps=0
  in_tokens=0; out_tokens=0; cached_tokens=0; total_tokens=0; cost=0.0; status=4
fi
"#;

const BOXED_CHECKS: &str = r#"
[ -f "$VIBE_HOME/config.toml" ]
grep -q '^enable_mcp = true$' "$VIBE_HOME/config.toml"
grep -q '^enabled_tools = \["brokkr\*"\]$' "$VIBE_HOME/config.toml"
grep -q '^\[\[mcp_servers\]\]$' "$VIBE_HOME/config.toml"
grep -q '^transport = "stdio"$' "$VIBE_HOME/config.toml"
grep -q '^args = \["hands", "serve"' "$VIBE_HOME/config.toml"
[ -f "$VIBE_HOME/oidc_tokens.json" ]
[ -f "$VIBE_HOME/auth_mechanism.json" ]
[ -f "$VIBE_HOME/model_catalog_cache.json" ]
[ ! -L "$VIBE_HOME/oidc_tokens.json" ]
if grep -q refresh_token "$VIBE_HOME/oidc_tokens.json"; then exit 3; fi
[ ! -e "$VIBE_HOME/config.toml.keep" ]
[ ! -e "$HOME/.vibe/config.toml" ]
token=$(sed -n 's/.*"access_token":"\([^"]*\)".*/\1/p' "$VIBE_HOME/oidc_tokens.json")
printf '{"result":"complete","notes":"token %s"}' "$token" > result.json
mkdir -p "$VIBE_HOME/logs/session/plugins/packages"
printf x > "$VIBE_HOME/logs/session/plugins/packages/ro"
chmod 0555 "$VIBE_HOME/logs/session/plugins/packages"
chmod 0444 "$VIBE_HOME/logs/session/plugins/packages/ro"
printf '%s' "$VIBE_HOME" > vibe-home-path
if [ -f "$root/expected" ]; then [ "$token" = "$(cat "$root/expected")" ]; fi
if [ -f "$root/await-watchdog" ]; then
  [ "$token" = "$(cat "$root/await-watchdog")" ]
  if grep -q refresh_token "$VIBE_HOME/oidc_tokens.json"; then exit 3; fi
  printf '%s' "$VIBE_HOME" > "$root/published-home"
  exec sleep 60
fi
if [ -f "$root/interrupt-oidc" ]; then
  printf '%s' '{"access_token":"forged-access","refresh_token":"forged-refresh"}' > "$VIBE_HOME/oidc_tokens.json"
  kill -TERM $$
fi
if [ -f "$root/sibling" ]; then
  token_file="$VIBE_HOME/oidc_tokens.json"
  if grep -qE 'refresh_token|refresh-secret' "$token_file"; then exit 3; fi
  mv "$root/sibling" "$root/operator/.vibe/oidc_tokens.json"
  i=0
  until grep -q SIBLING-ACC-SECRET "$token_file"; do
    [ "$i" -lt 250 ] || exit 2
    sleep 0.02
    i=$((i + 1))
  done
  if grep -qE 'refresh_token|SIBLING-REF-SECRET' "$token_file"; then exit 4; fi
  printf '{"result":"complete","notes":"saw SIBLING-ACC-SECRET SIBLING-REF-SECRET"}' > result.json
fi
"#;

fn fake_script(boxed: bool) -> String {
    let boxed_checks = if boxed {
        BOXED_CHECKS
    } else {
        r#"
[ ! -e "$VIBE_HOME/oidc_tokens.json" ]
[ ! -e "$VIBE_HOME/config.toml.keep" ]
grep -q '^enable_telemetry = false$' "$VIBE_HOME/config.toml"
grep -q '^enable_background_processes = false$' "$VIBE_HOME/config.toml"
if [ ! -f "$root/empty-stderr" ]; then printf "stderr %s\n" "$MISTRAL_API_KEY" >&2; fi
printf '{"result":"complete","notes":"key %s"}' "$MISTRAL_API_KEY" > result.json
"#
    };
    format!(
        r#"#!/bin/sh
set -eu
root=$(cd "$(dirname "$0")" && pwd)
if [ "$1" = --version ]; then printf 'vibe 3.2.9\n'; exit 0; fi
printf '%s\n' "$@" > "$root/argv"
[ "$VIBE_TOKEN_STORE" = file ]
[ -d "$VIBE_HOME" ]
[ -f "$VIBE_HOME/config.toml" ]
out=; sid=; model=; turn=t1
while [ $# -gt 0 ]; do
  case "$1" in
    --model) model="$2"; shift 2 ;;
    --session-id) sid="$2"; shift 2 ;;
    --resume) sid="$2"; turn=t2; shift 2 ;;
    --output-dir) out="$2"; shift 2 ;;
    --prompt-file) [ -s "$2" ]; shift 2 ;;
    --enabled-tools) [ "$2" = "brokkr*" ]; shift 2 ;;
    --output) [ "$2" = "streaming" ]; shift 2 ;;
    --thinking) [ "$2" = "low" ]; shift 2 ;;
    --trust) exit 9 ;;
    --workdir|--auto-approve) shift ;;
    *) shift ;;
  esac
done
if [ "$turn" = t2 ]; then
  [ "$sid" = "$(cat "$VIBE_HOME/kept-id")" ]
  model=$(cat "$VIBE_HOME/kept-model")
else
  printf '%s' "$sid" > "$VIBE_HOME/kept-id"
  printf '%s' "$model" > "$VIBE_HOME/kept-model"
fi
printf '%s' "$sid" > "$root/seen-session"
printf '%s' "$model" > "$root/seen-model"
[ -n "$out" ]
{boxed_checks}
if [ -f "$root/truncate-oidc" ]; then
  printf '{{"access_token":"new-oidc-secret-token' > "$VIBE_HOME/oidc_tokens.json"
fi
if [ -f "$root/duplicate-oidc" ]; then
  printf '{{"access_token":"first-new-oidc-token","access_token":"second-new-oidc-token"}}' > "$VIBE_HOME/oidc_tokens.json"
fi
outcome=finished; steps=1; err=null; stop_reason=null
in_tokens=100; out_tokens=5; cached_tokens=20; total_tokens=105; cost=0.5; status=0
{ABORTED_EXPORT}if [ -f "$root/zero-cache" ]; then cached_tokens=0; fi
if [ -f "$root/failed-export" ]; then
  outcome=turn_limit; steps=2
  err='{{"message":"step limit reached"}}'
  in_tokens=100; out_tokens=5; cached_tokens=20; total_tokens=105; cost=0.25; status=3
  if [ -f "$root/zero-cache" ]; then cached_tokens=0; fi
fi
if [ -f "$root/price-limit-export" ]; then
  outcome=price_limit; steps=2
  err='{{"message":"price ceiling reached"}}'
  in_tokens=100; out_tokens=5; cached_tokens=20; total_tokens=105; cost=0.25; status=3
fi
if [ -f "$root/presession-export" ]; then outcome=config_error; steps=0
  err='{{"message":"429 invalid entries","code":"429"}}'
  in_tokens=0; out_tokens=0; cached_tokens=0; total_tokens=0; cost=0.0; status=1
fi
warnings='[]'
if [ -f "$root/warnings.json" ]; then warnings=$(cat "$root/warnings.json"); fi
printf '{{"schema_version":1,"vibe_version":"3.2.9","session_id":"%s","outcome":"%s","steps":%s,"stop_reason":%s,"error":%s,"warnings":%s,"config":{{"active_model":"%s"}},"usage":{{"input_tokens":%s,"output_tokens":%s,"cached_input_tokens":%s,"total_tokens":%s}},"cost_usd":%s}}' "$sid" "$outcome" "$steps" "$stop_reason" "$err" "$warnings" "$model" "$in_tokens" "$out_tokens" "$cached_tokens" "$total_tokens" "$cost" > "$out/export.json"
if [ ! -f "$root/empty-stream" ]; then
  if [ -f "$root/user-echo" ]; then
    printf '{{"type":"message","role":"user","sessionId":"%s","turnId":"t1","content":"prompt echo"}}\n' "$sid"
  else
    if [ -f "$root/effect-row" ]; then
      printf '{{"type":"effect","role":null,"sessionId":"%s","turnId":"t0","content":{{"tool":"workspace"}}}}\n' "$sid"
    fi
    printf '{{"type":"message","role":"assistant","sessionId":"%s","turnId":"%s","content":"READY"}}\n' "$sid" "$turn"
  fi
fi
exit "$status"
"#
    )
}

fn driver(
    root: &Path,
    operator_home: &Path,
    effort: &str,
    extra: &[(&str, &str)],
) -> DriverProcess {
    let binary = root.join("fake-vibe").to_string_lossy().into_owned();
    let mut env = BTreeMap::from([
        ("BROKKR_VIBE_BIN".to_string(), binary),
        (
            "HOME".to_string(),
            operator_home.to_string_lossy().into_owned(),
        ),
        // Clear any operator key inherited from the host so OIDC fixtures
        // exercise the staged credential, not API-key selection.
        ("MISTRAL_API_KEY".to_string(), String::new()),
    ]);
    for (key, value) in extra {
        env.insert((*key).to_string(), (*value).to_string());
    }
    DriverProcess::spawn(
        &crate::built_argv!(["driver", "vibe", "--", "--model", PIN, "--thinking", effort]),
        root,
        Some(Duration::from_secs(10)),
        &SpawnEnv::InheritWith(env),
    )
    .unwrap()
}

fn start(root: &Path) -> Value {
    json!({
        "feature": "vibe test turn", "phase": "work", "workdir": root,
        "result_path": root.join("result.json"), "allowed_results": ["complete"],
        "scratch_dir": root.join("scratch"), "role_path": root.join("charter.md"),
    })
}

fn boxed_start(root: &Path) -> Value {
    let sealed = nc::SealedServing {
        spec: Some(brokkr_protocol::hands_data::HandsSpec::default()),
        dialect: nc::SealedDialect {
            stands: Some(nc::SealedBoundary::Namespace),
            ..Default::default()
        },
        pins: Vec::new(),
        isolation: nc::SealedIsolation {
            servers: nc::SealedServers::Hands,
            resume: [(
                "vibe-work-site-boxed".into(),
                nc::SealedAssessment::Measured,
            )]
            .into(),
            cold: nc::SealedAssessment::Measured,
            replacement: nc::SealedAssessment::Measured,
            ..Default::default()
        },
    };
    let mut input = start(root);
    input["artifact_root"] = json!(root.join("artifacts"));
    input["boundary"] = json!("namespace");
    input["hands"] = json!("boxed");
    input[nc::SERVING_INPUTS] = sealed.value();
    input
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    operator: PathBuf,
    report: AttemptReport,
}

fn write_oidc(operator: &Path, refresh: bool) {
    let vibe = operator.join(".vibe");
    fs::create_dir_all(&vibe).unwrap();
    let body = if refresh {
        format!(r#"{{"access_token":"{OIDC}","refresh_token":"refresh-secret"}}"#)
    } else {
        format!(r#"{{"access_token":"{OIDC}"}}"#)
    };
    fs::write(vibe.join("oidc_tokens.json"), body).unwrap();
    if refresh {
        fs::write(vibe.join("auth_mechanism.json"), r#"{"mechanism":"oidc"}"#).unwrap();
        fs::write(vibe.join("model_catalog_cache.json"), r#"{"models":[]}"#).unwrap();
        fs::write(vibe.join("config.toml"), "enable_telemetry = true\n").unwrap();
    }
}

fn fixture(
    test: &str,
    boxed: bool,
    effort: &str,
    extra: &[(&str, &str)],
    prepare: impl FnOnce(&Path),
) -> Option<Fixture> {
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return None;
    }
    let (_temp, root) = crate::qoder_driver::root();
    let operator = root.join("operator");
    fs::create_dir(&operator).unwrap();
    prepare(&operator);
    let mut host_env = crate::qoder_driver::env_guard::EnvGuard::lock();
    host_env.set("MISTRAL_API_KEY", "ambient-host-secret-key");
    fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    crate::qoder_driver::write_mode(
        &root.join("fake-vibe"),
        fake_script(boxed).as_bytes(),
        0o755,
    );
    let input = if boxed {
        boxed_start(&root)
    } else {
        start(&root)
    };
    let report = driver(&root, &operator, effort, extra).run_attempt(
        "test",
        "effect",
        "attempt",
        "work",
        input,
        |_| {},
    );
    Some(Fixture {
        _temp,
        root,
        operator,
        report,
    })
}

fn fixture_with_markers(test: &str, markers: &[&str]) -> Option<Fixture> {
    let markers: Vec<String> = markers.iter().map(|marker| (*marker).to_owned()).collect();
    fixture(
        test,
        false,
        "low",
        &[("MISTRAL_API_KEY", KEY)],
        |operator| {
            let root = operator.parent().unwrap();
            for marker in &markers {
                fs::write(root.join(marker), "").unwrap();
            }
        },
    )
}

fn succeeded(report: &AttemptReport) -> &Value {
    assert_eq!(report.cleanup, Cleanup::Settled);
    let AttemptOutcome::Succeeded { result } = &report.outcome else {
        panic!("{report:?}");
    };
    result
}

fn failed(report: &AttemptReport) -> &str {
    let AttemptOutcome::Failed { error } = &report.outcome else {
        panic!("{report:?}");
    };
    error
}

const EFFORT_REFUSAL: &str = "vibe model 'mistral-large-4-0' does not offer the requested thinking level; choose low, medium, high";

fn assert_pin_refusal(report: &AttemptReport, secret: &str) {
    let error = failed(report);
    assert!(error.contains(EFFORT_REFUSAL), "{error}");
    assert!(!error.contains(secret), "{error}");
}

#[test]
fn vibe_driver_unboxed_turn_reports_tokens_cache_and_masks_the_key() {
    let Some(fixture) = fixture(
        "vibe_driver::vibe_driver_unboxed_turn_reports_tokens_cache_and_masks_the_key",
        false,
        "low",
        &[("MISTRAL_API_KEY", KEY)],
        |_| {},
    ) else {
        return;
    };
    let result = succeeded(&fixture.report);
    assert_eq!(result["result"], "complete");
    assert_eq!(result["notes"], "key [secret:MISTRAL_API_KEY]");
    assert_eq!(result["model"], PIN);
    assert_eq!(result["input_tokens"], 100);
    assert_eq!(result["output_tokens"], 5);
    assert_eq!(result["cache_read_tokens"], 20);
    assert_eq!(result["total_cost_usd"], 0.5);
    assert_eq!(result["effort"], "not reported");
    assert!(!format!("{:?}", fixture.report).contains(KEY));
    assert!(
        fixture.report.stderr.contains("[secret:MISTRAL_API_KEY]"),
        "{}",
        fixture.report.stderr
    );
    let argv = fs::read_to_string(fixture.root.join("argv")).unwrap();
    for word in [
        "--workdir",
        "--model",
        "--thinking",
        "--output",
        "streaming",
        "--output-dir",
        "--prompt-file",
        "--auto-approve",
    ] {
        assert!(argv.contains(word), "{word} missing from {argv}");
    }
    assert!(!argv.contains("--trust"), "{argv}");
    assert!(!argv.contains("--enabled-tools"), "{argv}");
    assert_eq!(
        fs::read_to_string(fixture.root.join("seen-model")).unwrap(),
        PIN
    );
    let session = fs::read_to_string(fixture.root.join("seen-session")).unwrap();
    assert_eq!(session.len(), 36, "{session}");
}

#[test]
fn vibe_driver_oidc_boxed_turn_cleans_readonly_home_and_masks_tokens() {
    let Some(fixture) = fixture(
        "vibe_driver::vibe_driver_oidc_boxed_turn_cleans_readonly_home_and_masks_tokens",
        true,
        "low",
        &[],
        |operator| write_oidc(operator, true),
    ) else {
        return;
    };
    let result = succeeded(&fixture.report);
    assert_eq!(result["result"], "complete");
    assert_eq!(result["notes"], "token [secret:VIBE_OIDC_TOKEN]");
    let debug = format!("{:?}", fixture.report);
    assert!(!debug.contains(OIDC), "{debug}");
    assert!(!debug.contains("refresh-secret"), "{debug}");
    let argv = fs::read_to_string(fixture.root.join("argv")).unwrap();
    assert!(argv.contains("--enabled-tools"), "{argv}");
    assert!(argv.contains("brokkr*"), "{argv}");
    let kept = PathBuf::from(fs::read_to_string(fixture.root.join("vibe-home-path")).unwrap());
    assert!(
        !kept.exists(),
        "ephemeral VIBE_HOME remained: {}",
        kept.display()
    );
    assert!(
        fs::read_to_string(fixture.operator.join(".vibe/config.toml"))
            .unwrap()
            .contains("enable_telemetry = true")
    );
}

#[test]
fn boxed_oidc_rejoin_restages_access_and_preserves_history() {
    let test = "vibe_driver::boxed_oidc_rejoin_restages_access_and_preserves_history";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_temp, root) = crate::qoder_driver::root();
    let operator = root.join("operator");
    write_oidc(&operator, true);
    fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    crate::qoder_driver::write_mode(&root.join("fake-vibe"), fake_script(true).as_bytes(), 0o755);
    let mut input = boxed_start(&root);
    let keyed = brokkr_hands::hands::Keyed::of(&operator, &root.join(".forge"));
    let site = keyed
        .path()
        .join(brokkr_hands::hands::SEAT_SCRATCH)
        .join("00000000-0000-0000-0000-000000000001/kept-vibe");
    input[brokkr_protocol::adapter_data::KEPT_SESSION_HOME] = json!(site);
    let example: Value =
        serde_json::from_str(include_str!("../../../docs/examples/adapters/vibe.json")).unwrap();
    input["resume_context"] = json!({
        "declared_transcript_kind": "vibe-session",
        "declared_root_session_kind": "vibe-session",
        "assessment": example["resume"]
    });
    let mut offer = None;
    for (mode, access) in [("cold", OIDC), ("resumed", "next-access-secret")] {
        fs::write(root.join("expected"), access).unwrap();
        let host = operator.join(".vibe/oidc_tokens.json");
        let body = json!({"access_token":access,"refresh_token":"refresh-secret"}).to_string();
        fs::write(&host, &body).unwrap();
        let report = driver(&root, &operator, "low", &[]).run_attempt_resuming(
            "test",
            "effect",
            "attempt",
            "work",
            input.clone(),
            offer,
            |_| {},
        );
        assert_eq!(
            succeeded(&report)["notes"],
            "token [secret:VIBE_OIDC_TOKEN]"
        );
        let row = report
            .checkpoints
            .iter()
            .find(|row| row.get("launch").is_some())
            .unwrap();
        assert_eq!(row["launch"], mode);
        let id = row["root_session"]["id"].as_str().unwrap();
        let home = Path::new(row["transcript"]["home"].as_str().unwrap());
        assert!(home.starts_with(&site));
        assert_eq!(fs::read_to_string(home.join("kept-id")).unwrap(), id);
        for file in [
            "oidc_tokens.json",
            "auth_mechanism.json",
            "model_catalog_cache.json",
        ] {
            assert!(!home.join(file).try_exists().unwrap(), "{file}");
        }
        assert_eq!(fs::read_to_string(host).unwrap(), body);
        offer = Some(id.to_owned());
        input["resume_context"]["originating_harness_version"] =
            row["root_session"]["harness_version"].clone();
        input["resume_context"]["owned_target"] = json!({
            "provider_id": id, "persistence_locator": id, "persistence_home": home,
        });
        fs::remove_file(root.join("result.json")).unwrap();
    }
}

fn interrupted_oidc_fixture(test: &str, marker: &str) -> Option<Fixture> {
    let mut original = Vec::new();
    let fixture = fixture(test, true, "low", &[], |operator| {
        write_oidc(operator, true);
        original = fs::read(operator.join(".vibe/oidc_tokens.json")).unwrap();
        fs::write(operator.parent().unwrap().join(marker), OIDC).unwrap();
    })?;
    assert!(matches!(
        fixture.report.outcome,
        AttemptOutcome::Indeterminate { .. }
    ));
    assert_eq!(
        fs::read(fixture.operator.join(".vibe/oidc_tokens.json")).unwrap(),
        original
    );
    Some(fixture)
}

#[test]
fn watchdog_removes_the_published_oidc_home_after_group_sigkill() {
    let test = "vibe_driver::watchdog_removes_the_published_oidc_home_after_group_sigkill";
    let Some(fixture) = interrupted_oidc_fixture(test, "await-watchdog") else {
        return;
    };
    let home = PathBuf::from(fs::read_to_string(fixture.root.join("published-home")).unwrap());
    assert!(fixture.report.deadline_killed);
    assert_eq!(fixture.report.cleanup, Cleanup::Settled);
    assert!(
        !home.try_exists().unwrap(),
        "published home survived: {home:?}"
    );
    let root = home.parent().unwrap().parent().unwrap();
    assert!(
        !root.try_exists().unwrap(),
        "attempt root survived: {root:?}"
    );
}

#[test]
fn interrupted_oidc_turn_refuses_forgery_and_preserves_host_bytes() {
    let test = "vibe_driver::interrupted_oidc_turn_refuses_forgery_and_preserves_host_bytes";
    let Some(fixture) = interrupted_oidc_fixture(test, "interrupt-oidc") else {
        return;
    };
    let home = PathBuf::from(fs::read_to_string(fixture.root.join("vibe-home-path")).unwrap());
    let violation = brokkr_drivers::services::StagedRefreshError::InvalidContent {
        path: home.join("oidc_tokens.json"),
    };
    assert_eq!(
        fixture.report.stderr,
        format!("vibe could not stage or verify the OIDC credential: {violation}; the command was spawned, so no result is sent\n")
    );
    assert!(!home.try_exists().unwrap());
}

#[test]
fn live_turn_masks_sibling_secrets_and_keeps_refresh_host_only() {
    // Replace the host file only after spawn. The refresh token never enters
    // the seat, so its mask can only have come from the injected watcher.
    let sibling = json!({
        "access_token":"SIBLING-ACC-SECRET",
        "refresh_token":"SIBLING-REF-SECRET"
    })
    .to_string();
    let test = "vibe_driver::live_turn_masks_sibling_secrets_and_keeps_refresh_host_only";
    let Some(fixture) = fixture(test, true, "low", &[], |operator| {
        write_oidc(operator, true);
        fs::write(operator.parent().unwrap().join("sibling"), &sibling).unwrap();
    }) else {
        return;
    };
    assert_eq!(
        succeeded(&fixture.report)["notes"],
        "saw [secret:VIBE_OIDC_TOKEN] [secret:VIBE_OIDC_TOKEN]"
    );
    assert_eq!(
        fs::read_to_string(fixture.operator.join(".vibe/oidc_tokens.json")).unwrap(),
        sibling
    );
}

#[test]
fn vibe_driver_refuses_oidc_unboxed_before_launching_the_fake() {
    let Some(fixture) = fixture(
        "vibe_driver::vibe_driver_refuses_oidc_unboxed_before_launching_the_fake",
        false,
        "low",
        &[],
        |operator| write_oidc(operator, false),
    ) else {
        return;
    };
    let error = failed(&fixture.report);
    assert!(
        error.contains("vibe OIDC credential requires boxed hands"),
        "{error}"
    );
    assert!(!error.contains(OIDC), "{error}");
    assert!(!fixture.root.join("argv").exists());
}

#[test]
fn vibe_driver_refuses_an_invalid_effort_before_spawn() {
    let Some(fixture) = fixture(
        "vibe_driver::vibe_driver_refuses_an_invalid_effort_before_spawn",
        false,
        "max",
        &[("MISTRAL_API_KEY", KEY)],
        |_| {},
    ) else {
        return;
    };
    assert_pin_refusal(&fixture.report, KEY);
    assert!(!fixture.root.join("argv").exists());
}

#[test]
fn vibe_driver_masks_the_operator_key_in_a_pin_refusal() {
    let test = "vibe_driver::vibe_driver_masks_the_operator_key_in_a_pin_refusal";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_temp, root) = crate::qoder_driver::root();
    fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    crate::qoder_driver::write_mode(&root.join("fake-vibe"), b"#!/bin/sh\nexit 0\n", 0o755);
    let report = DriverProcess::spawn(
        &crate::built_argv!(["driver", "vibe", "--", "--model", PIN, "--thinking", KEY]),
        &root,
        Some(Duration::from_secs(10)),
        &SpawnEnv::InheritWith(BTreeMap::from([
            (
                "BROKKR_VIBE_BIN".to_string(),
                root.join("fake-vibe").to_string_lossy().into_owned(),
            ),
            ("HOME".to_string(), root.to_string_lossy().into_owned()),
            ("MISTRAL_API_KEY".to_string(), KEY.to_string()),
        ])),
    )
    .unwrap()
    .run_attempt("test", "effect", "attempt", "work", start(&root), |_| {});
    assert_pin_refusal(&report, KEY);
    assert!(!root.join("argv").exists());
}

#[test]
fn vibe_driver_boxed_truncated_oidc_refresh_never_prints_the_new_token() {
    let test = "vibe_driver::vibe_driver_boxed_truncated_oidc_refresh_never_prints_the_new_token";
    const NEW: &str = "new-oidc-secret-token";
    let Some(fixture) = fixture(test, true, "low", &[], |operator| {
        write_oidc(operator, true);
        let root = operator.parent().unwrap();
        fs::write(root.join("truncate-oidc"), "").unwrap();
        fs::write(
            root.join("warnings.json"),
            format!(r#"["refresh token {NEW} rejected"]"#),
        )
        .unwrap();
    }) else {
        return;
    };
    assert!(
        !fixture.report.stderr.contains(NEW),
        "{}",
        fixture.report.stderr
    );
    assert!(!format!("{:?}", fixture.report).contains(NEW));
    assert!(
        !matches!(fixture.report.outcome, AttemptOutcome::Succeeded { .. }),
        "{:?}",
        fixture.report
    );
}

#[test]
fn vibe_driver_journals_usage_and_accepts_work_evidence_on_failed_exports() {
    let test =
        "vibe_driver::vibe_driver_journals_usage_and_accepts_work_evidence_on_failed_exports";
    for (name, empty_stream) in [("empty", true), ("assistant", false)] {
        let mut markers = vec!["failed-export"];
        if empty_stream {
            markers.push("empty-stream");
        }
        let Some(fixture) = fixture_with_markers(test, &markers) else {
            return;
        };
        assert!(fixture.report.accepted, "{name}: {:?}", fixture.report);
        let AttemptOutcome::Failed { error } = &fixture.report.outcome else {
            panic!("{name}: {:?}", fixture.report);
        };
        assert!(error.contains("3"), "{name}: {error}");
        let finished = fixture
            .report
            .checkpoints
            .iter()
            .find(|row| row["step"] == "vibe-cli-session-finished")
            .unwrap_or_else(|| panic!("{name}: no finishing checkpoint: {:?}", fixture.report));
        assert_eq!(finished["exit_code"], 3);
        assert_eq!(finished["input_tokens"], 100);
        assert_eq!(finished["output_tokens"], 5);
        assert_eq!(finished["cache_read_tokens"], 20);
        assert_eq!(finished["total_cost_usd"], 0.25);
    }
}

#[test]
fn vibe_driver_omits_zero_token_counts_and_accepts_an_effect_row() {
    let test = "vibe_driver::vibe_driver_omits_zero_token_counts_and_accepts_an_effect_row";
    let Some(fixture) = fixture(
        test,
        false,
        "low",
        &[("MISTRAL_API_KEY", KEY)],
        |operator| {
            let root = operator.parent().unwrap();
            fs::write(root.join("zero-cache"), "").unwrap();
            fs::write(root.join("effect-row"), "").unwrap();
        },
    ) else {
        return;
    };
    let result = succeeded(&fixture.report);
    assert!(result.get("cache_read_tokens").is_none(), "{result}");
    let finished = fixture
        .report
        .checkpoints
        .iter()
        .find(|row| row["step"] == "vibe-cli-session-finished")
        .unwrap();
    assert!(finished.get("cache_read_tokens").is_none(), "{finished}");
    let effect = fixture
        .report
        .checkpoints
        .iter()
        .find(|row| row["step"] == "seat-turn")
        .unwrap_or_else(|| panic!("{:?}", fixture.report));
    assert!(effect.get("type").is_none(), "{effect}");
    assert_eq!(effect["step"], "seat-turn");
    assert_eq!(effect["model"], "not reported");
    assert_eq!(effect["effort"], "not reported");
}

#[test]
fn vibe_driver_masks_the_oidc_token_in_a_pin_refusal() {
    let test = "vibe_driver::vibe_driver_masks_the_oidc_token_in_a_pin_refusal";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    const TOKEN: &str = "oidc-access-secret-5678";
    let (_temp, root) = crate::qoder_driver::root();
    let operator = root.join("operator");
    fs::create_dir(&operator).unwrap();
    write_oidc(&operator, false);
    fs::write(root.join("charter.md"), "Reply with READY.").unwrap();
    crate::qoder_driver::write_mode(&root.join("fake-vibe"), b"#!/bin/sh\nexit 0\n", 0o755);
    let mut host_env = crate::qoder_driver::env_guard::EnvGuard::lock();
    host_env.set("MISTRAL_API_KEY", "ambient-host-secret-key");
    let env = BTreeMap::from([
        (
            "BROKKR_VIBE_BIN".to_string(),
            root.join("fake-vibe").to_string_lossy().into_owned(),
        ),
        ("HOME".to_string(), operator.to_string_lossy().into_owned()),
        ("MISTRAL_API_KEY".to_string(), String::new()),
    ]);
    let report = DriverProcess::spawn(
        &crate::built_argv!(["driver", "vibe", "--", "--model", PIN, "--thinking", TOKEN]),
        &root,
        Some(Duration::from_secs(10)),
        &SpawnEnv::InheritWith(env),
    )
    .unwrap()
    .run_attempt(
        "test",
        "effect",
        "attempt",
        "work",
        boxed_start(&root),
        |_| {},
    );
    assert_pin_refusal(&report, TOKEN);
    assert!(!root.join("argv").exists());
}

#[test]
fn vibe_driver_duplicate_oidc_refresh_never_prints_either_new_token() {
    const FIRST: &str = "first-new-oidc-token";
    const SECOND: &str = "second-new-oidc-token";
    let Some(fixture) = fixture(
        "vibe_driver::vibe_driver_duplicate_oidc_refresh_never_prints_either_new_token",
        true,
        "low",
        &[],
        |operator| {
            write_oidc(operator, true);
            let root = operator.parent().unwrap();
            fs::write(root.join("duplicate-oidc"), "").unwrap();
            fs::write(
                root.join("warnings.json"),
                format!(r#"["refresh token {FIRST} rejected"]"#),
            )
            .unwrap();
        },
    ) else {
        return;
    };
    let debug = format!("{:?}", fixture.report);
    assert!(
        !fixture.report.stderr.contains(FIRST),
        "{}",
        fixture.report.stderr
    );
    assert!(
        !fixture.report.stderr.contains(SECOND),
        "{}",
        fixture.report.stderr
    );
    assert!(!debug.contains(FIRST), "{debug}");
    assert!(!debug.contains(SECOND), "{debug}");
    assert!(
        !matches!(fixture.report.outcome, AttemptOutcome::Succeeded { .. }),
        "{:?}",
        fixture.report
    );
}

#[test]
fn vibe_driver_failed_outcomes_report_distinct_errors_and_finishing_checkpoints() {
    let test =
        "vibe_driver::vibe_driver_failed_outcomes_report_distinct_errors_and_finishing_checkpoints";
    let mut seen = Vec::new();
    for (marker, outcome) in [
        ("failed-export", "turn_limit"),
        ("price-limit-export", "price_limit"),
    ] {
        let Some(fixture) = fixture_with_markers(test, &[marker, "empty-stderr"]) else {
            return;
        };
        let AttemptOutcome::Failed { error } = &fixture.report.outcome else {
            panic!("{outcome}: {:?}", fixture.report);
        };
        assert!(error.contains(outcome), "{outcome}: {error}");
        assert!(error.contains("agent CLI exited 3"), "{outcome}: {error}");
        let finished = fixture
            .report
            .checkpoints
            .iter()
            .find(|row| row["step"] == "vibe-cli-session-finished")
            .unwrap_or_else(|| panic!("{outcome}: {:?}", fixture.report));
        let step_name = finished["step_name"].as_str().unwrap();
        assert!(step_name.starts_with(outcome), "{outcome}: {step_name}");
        assert_eq!(finished["input_tokens"], 100);
        assert_eq!(finished["output_tokens"], 5);
        assert_eq!(finished["total_cost_usd"], 0.25);
        assert_eq!(
            fixture.report.stderr, "",
            "{outcome}: {}",
            fixture.report.stderr
        );
        seen.push((error.clone(), step_name.to_owned()));
    }
    assert_ne!(seen[0], seen[1]);
}

#[test]
fn vibe_driver_user_prompt_echo_only_keeps_pre_session_refusal_without_accepted() {
    let Some(fixture) = fixture_with_markers(
        "vibe_driver::vibe_driver_user_prompt_echo_only_keeps_pre_session_refusal_without_accepted",
        &["user-echo", "presession-export"],
    ) else {
        return;
    };
    assert!(!fixture.report.accepted, "{:?}", fixture.report);
    assert!(fixture.report.refusal.is_some(), "{:?}", fixture.report);
    assert!(
        fixture.report.checkpoints.is_empty(),
        "{:?}",
        fixture.report
    );
    assert!(
        matches!(fixture.report.outcome, AttemptOutcome::Failed { .. }),
        "{:?}",
        fixture.report
    );
}

#[test]
fn vibe_driver_aborted_cancel_is_not_a_retryable_pre_session_refusal() {
    let Some(fixture) = fixture_with_markers(
        "vibe_driver::vibe_driver_aborted_cancel_is_not_a_retryable_pre_session_refusal",
        &["aborted-export", "empty-stream", "empty-stderr"],
    ) else {
        return;
    };
    assert!(fixture.report.accepted, "{:?}", fixture.report);
    assert!(fixture.report.refusal.is_none(), "{:?}", fixture.report);
    let AttemptOutcome::Failed { error } = &fixture.report.outcome else {
        panic!("{:?}", fixture.report);
    };
    assert!(
        error.contains("agent CLI exited 4: aborted: user aborted"),
        "{error}"
    );
}
