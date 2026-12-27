use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use brokkr_core::seat::GROK_TRANSCRIPT_KIND;
use brokkr_protocol::{
    adapter_data::{AdapterKind, KEPT_SESSION_HOME},
    native_controls::{
        SealedAssessment, SealedDialect, SealedFence, SealedIsolation, SealedServers,
        SealedServing, SERVING_INPUTS,
    },
};
use serde_json::{json, Value};

use super::{
    super::{
        boxed::ToolSurface,
        fold::{self, Fold},
        kept::{self, IDENTITY_FILE, VERSION},
        launch::{Error as LaunchError, Hands, Pin, Plan},
        session, GrokDriver,
    },
    assistant_history_line, LaunchFixture, MODEL, SERVED,
};
use crate::{
    adapters::{step::Step, tests::binding, LaunchTerminal},
    drivers::{
        secret_mask::AttemptSecrets,
        tests::helpers::{keyed_seat_home, launch_ctx, strings},
        DriverError, DriverRun, HarnessDriver, LaunchContext, ProbeAnswer, SeatArgv,
    },
};

const COLD_ID: &str = "0193f5a0-0000-7000-8000-00000000b002";
const REPLACEMENT_ID: &str = "0193f5a0-0000-7000-8000-00000000b099";

fn write_exec(path: &Path, script: &str) {
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn sealed_kept_input(kept_home: Option<&Path>, offer: Option<(&str, &Path, &str)>) -> Value {
    let isolation = SealedIsolation {
        measured_versions: vec![VERSION.into()],
        fence: SealedFence::Standing,
        resume: BTreeMap::from([("print-work-site".into(), SealedAssessment::Measured)]),
        replacement: SealedAssessment::Measured,
        cold: SealedAssessment::Measured,
        servers: SealedServers::Empty,
    };
    let serving = SealedServing {
        isolation,
        spec: None,
        pins: Vec::new(),
        dialect: SealedDialect::default(),
    }
    .value();
    let mut resume_context = json!({
        "declared_transcript_kind": GROK_TRANSCRIPT_KIND,
        "declared_root_session_kind": GROK_TRANSCRIPT_KIND,
        "assessment": {
            "print-work-site": {
                "status": "supported",
                "identity": { "version": VERSION, "applies_to": VERSION },
                "classes": ["work"],
                "boundaries": ["not applicable"],
                "hands": "none",
                "evidence": { "accounting": "measured" }
            }
        }
    });
    if let Some((id, store_home, version)) = offer {
        resume_context["originating_harness_version"] = json!(version);
        resume_context["owned_target"] = json!({
            "provider_id": id,
            "persistence_locator": id,
            "persistence_home": store_home,
        });
    }
    let mut input = json!({
        "phase": "work",
        "boundary": "not applicable",
        "hands": "none",
        SERVING_INPUTS: serving,
        "resume_context": resume_context,
    });
    if let Some(home) = kept_home {
        input[KEPT_SESSION_HOME] = json!(home);
    }
    input
}

fn grok_kept_shim_script(served_for_m: &str) -> String {
    format!(
        r#"#!/bin/sh
set -eu
mode=""
sid=""
model=""
while [ $# -gt 0 ]; do
    case "$1" in
        -s) mode="cold"; sid="$2"; shift 2 ;;
        -r) mode="warm"; sid="$2"; shift 2 ;;
        -m) model="$2"; shift 2 ;;
        *) shift ;;
    esac
done
[ -n "$sid" ]
served="{served_for_m}"
if [ "$model" = "grok-4.6" ]; then served="grok-4.6-build"; fi
dir="$HOME/.grok/sessions/ws/$sid"
mkdir -p "$dir"
if [ -f "$dir/chat_history.jsonl" ] && [ "$mode" = "cold" ]; then
    printf '{{"type":"error","message":"Session ID %s is already in use."}}
' "$sid"
    exit 1
fi
printf '{{"type":"user","content":[{{"type":"text","text":"turn %s"}}],"prompt_index":0}}
' "$mode" >> "$dir/chat_history.jsonl"
printf '{{"type":"assistant","content":"answer-%s","model_id":"%s","model_fingerprint":"fp","reasoning_effort":"high"}}
' "$mode" "$served" >> "$dir/chat_history.jsonl"
printf '{{"type":"system","subtype":"init","apiKeySource":"login","cwd":"/ws","session_id":"%s","model":"%s","permissionMode":"bypassPermissions"}}
' "$sid" "$model"
printf '{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"answer-%s"}}]}},"session_id":"%s"}}
' "$mode" "$sid"
printf '{{"type":"result","subtype":"success","duration_ms":10,"duration_api_ms":10,"is_error":false,"result":"answer-%s","session_id":"%s","request_id":"req-1","usage":{{"inputTokens":100,"outputTokens":20,"cacheReadTokens":10,"cacheWriteTokens":0,"reasoningTokens":5}}}}
' "$mode" "$sid"
"#
    )
}

fn run_plan(
    plan: Plan,
    ctx: &LaunchContext<'_>,
    observed: Option<&str>,
) -> (
    Result<crate::adapters::Invocation, DriverError>,
    Vec<(Step, Value)>,
) {
    let mut probe = ProbeAnswer::default();
    let mut emitted = Vec::new();
    let mut stage = |_p: &str| unreachable!("grok stages its own prompt file");
    let mut emit = |row: &crate::adapters::step::Emitted| emitted.push((row.step, row.row.clone()));
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    run.observed_version = observed.map(str::to_owned);
    let outcome = GrokDriver.execute(plan, ctx, &mut run);
    (outcome, emitted)
}

fn stage_plan(
    ctx: &LaunchContext<'_>,
    probe: bool,
    operator_home: &Path,
    new_id: &str,
) -> Result<Plan, LaunchError> {
    let edge = crate::adapters::mcp::Edge::new(ctx.input);
    let isolated =
        crate::adapters::mcp::isolated("grok", &edge, ctx.seat.raw(), ctx.session.is_some())
            .expect("isolated");
    Plan::stage_for(
        ctx,
        probe,
        &isolated,
        Some(operator_home.as_os_str()),
        Path::new("/engine/brokkr"),
        Hands::Native,
        || new_id.to_owned(),
    )
}

fn kept_fixture(tag: &str) -> (LaunchFixture, PathBuf, PathBuf, SeatArgv) {
    let fixture = LaunchFixture::new();
    fs::set_permissions(fixture.root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let kept_home = keyed_seat_home(fixture.root.path(), tag);
    let shim = fixture.root.path().join("fake-grok");
    write_exec(&shim, &grok_kept_shim_script(SERVED));
    let seat = SeatArgv::parse_for(
        AdapterKind::Grok,
        &strings(&["-m", MODEL, "--reasoning-effort", "high"]),
    );
    (fixture, kept_home, shim, seat)
}

fn cold_kept_setup(tag: &str) -> (LaunchFixture, PathBuf, PathBuf, SeatArgv, PathBuf) {
    let (fixture, kept_home, shim, seat) = kept_fixture(tag);
    let workdir = fixture.workdir.to_str().unwrap();
    let input_cold = sealed_kept_input(Some(&kept_home), None);
    let ctx_cold = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_cold);
    let plan_cold = stage_plan(&ctx_cold, false, &fixture.operator, COLD_ID).unwrap();
    let store_home = plan_cold.home.clone();
    run_plan(plan_cold, &ctx_cold, Some(VERSION)).0.unwrap();
    (fixture, kept_home, shim, seat, store_home)
}

#[test]
fn cold_kept_turn_and_warm_rejoin_including_model_switch_confirm_and_persist_identity() {
    let (fixture, kept_home, shim, seat_cold) = kept_fixture("kept-grok-main");
    let workdir = fixture.workdir.to_str().unwrap();
    let input_cold = sealed_kept_input(Some(&kept_home), None);
    let ctx_cold = launch_ctx(shim.to_str().unwrap(), &seat_cold, workdir, &input_cold);
    let plan_cold = stage_plan(&ctx_cold, false, &fixture.operator, COLD_ID).unwrap();
    assert!(GrokDriver.qualifies_rejoin(&plan_cold));
    assert!(plan_cold.argv.windows(2).any(|w| w == ["-s", COLD_ID]));
    let store_home = plan_cold.home.clone();
    assert!(store_home.starts_with(&kept_home));

    let (outcome, events) = run_plan(plan_cold, &ctx_cold, Some(VERSION));
    let inv = outcome.unwrap();
    assert_eq!(inv.launch, LaunchTerminal::Cold);
    assert_eq!(inv.answer, Some(json!("answer-cold")));
    assert_eq!(inv.session_meta["transcript"]["kind"], GROK_TRANSCRIPT_KIND);
    assert_eq!(inv.session_meta["transcript"]["locator"], COLD_ID);
    assert_eq!(
        inv.session_meta["transcript"]["home"],
        store_home.to_string_lossy().as_ref()
    );
    let started = events
        .iter()
        .find(|e| e.0 == Step::HarnessStarted)
        .expect("launch row");
    assert_eq!(started.1["root_session"]["kind"], GROK_TRANSCRIPT_KIND);
    assert_eq!(started.1["root_session"]["id"], COLD_ID);
    assert_eq!(started.1["root_session"]["harness_version"], VERSION);
    assert_eq!(started.1["root_session"]["persistent"], true);
    assert!(store_home.join(IDENTITY_FILE).is_file());

    let seat_warm = SeatArgv::parse_for(
        AdapterKind::Grok,
        &strings(&["-m", "grok-4.6", "--reasoning-effort", "medium"]),
    );
    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let mut ctx_warm = launch_ctx(shim.to_str().unwrap(), &seat_warm, workdir, &input_warm);
    ctx_warm.session = Some(COLD_ID);
    let plan_warm = stage_plan(&ctx_warm, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(plan_warm.home, store_home);
    assert!(plan_warm.argv.windows(2).any(|w| w == ["-r", COLD_ID]));
    assert!(!plan_warm.argv.iter().any(|a| a == "-s"));

    let (outcome, events) = run_plan(plan_warm, &ctx_warm, Some(VERSION));
    let inv = outcome.unwrap();
    assert_eq!(inv.launch, LaunchTerminal::Resumed);
    assert_eq!(inv.answer, Some(json!("answer-warm")));
    assert_eq!(inv.session_meta["model"], "grok-4.6-build");
    let started = events
        .iter()
        .find(|e| e.0 == Step::HarnessStarted)
        .expect("warm launch row");
    assert_eq!(started.1["launch"], "resumed");
    assert_eq!(started.1["root_session"]["id"], COLD_ID);

    let identity: kept::Identity =
        serde_json::from_slice(&fs::read(store_home.join(IDENTITY_FILE)).unwrap()).unwrap();
    assert_eq!(identity.turns, 2);
    assert_eq!(identity.session_id, COLD_ID);
}

#[test]
fn warm_rejoin_retracts_root_on_unknown_session_or_history_tampering() {
    let (fixture, kept_home, _shim, seat, store_home) = cold_kept_setup("kept-grok-retract");
    let workdir = fixture.workdir.to_str().unwrap();

    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let assert_retracted = |shim: &Path, needle: &str| {
        let mut ctx = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_warm);
        ctx.session = Some(COLD_ID);
        let plan = stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID).unwrap();
        let (outcome, events) = run_plan(plan, &ctx, Some(VERSION));
        assert!(
            matches!(outcome, Err(DriverError::MaskedGrok(ref w)) if w.contains(needle)),
            "expected MaskedGrok containing {needle:?}, got {:?}",
            outcome.as_ref().err()
        );
        assert!(events.iter().any(|e| {
            e.0 == Step::RootRetracted
                && e.1.pointer("/root_session/id").and_then(Value::as_str) == Some(COLD_ID)
                && e.1.pointer("/root_session/persistent") == Some(&json!(false))
        }));
    };

    let unknown_shim = fixture.root.path().join("unknown-grok");
    write_exec(
        &unknown_shim,
        &format!(
            r#"#!/bin/sh
echo 'Session "{COLD_ID}" not found locally, restoring conversation from remote...' >&2
echo 'Error: No saved copy of session {COLD_ID} was found remotely.' >&2
printf '{{"type":"error","message":"No saved copy of session {COLD_ID} was found remotely. Check the id."}}
'
exit 1
"#
        ),
    );
    assert_retracted(&unknown_shim, "unknown session");

    let noop_shim = fixture.root.path().join("noop-grok");
    write_exec(
        &noop_shim,
        &format!(
            r#"#!/bin/sh
printf '{{"type":"system","subtype":"init","apiKeySource":"login","cwd":"/ws","session_id":"{COLD_ID}","model":"{MODEL}","permissionMode":"bypassPermissions"}}
'
printf '{{"type":"result","subtype":"success","duration_ms":5,"duration_api_ms":5,"is_error":false,"result":"noop","session_id":"{COLD_ID}","request_id":"r","usage":{{"inputTokens":1,"outputTokens":1,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}}}
'
"#
        ),
    );
    assert_retracted(&noop_shim, "did not append");

    let hist_path = store_home
        .join(".grok/sessions/ws")
        .join(COLD_ID)
        .join("chat_history.jsonl");
    let saved_hist = fs::read(&hist_path).unwrap();

    // Stream tool call omitted from appended chat_history.jsonl retracts the root.
    let omitted_call_shim = fixture.root.path().join("omitted-call-grok");
    write_exec(
        &omitted_call_shim,
        &format!(
            r#"#!/bin/sh
dir="$HOME/.grok/sessions/ws/{COLD_ID}"
printf '{{"type":"assistant","content":"answer-warm","model_id":"{SERVED}","model_fingerprint":"fp","reasoning_effort":"high"}}
' >> "$dir/chat_history.jsonl"
printf '{{"type":"system","subtype":"init","apiKeySource":"login","cwd":"/ws","session_id":"{COLD_ID}","model":"{MODEL}","permissionMode":"bypassPermissions"}}
'
printf '{{"type":"tool_call","subtype":"started","call_id":"call-omitted-1","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","shellToolCall":{{"args":{{"command":"ls","description":"list"}}}}}},"session_id":"{COLD_ID}"}}
'
printf '{{"type":"tool_call","subtype":"completed","call_id":"call-omitted-1","timestamp_ms":2,"tool_call":{{"startedAtMs":"1","completedAtMs":"2","shellToolCall":{{"args":{{"command":"ls","description":"list"}},"result":{{"isBackground":false,"success":{{"command":"ls","outputTruncated":false,"outputTotalBytes":"0"}}}}}}}},"session_id":"{COLD_ID}"}}
'
printf '{{"type":"result","subtype":"success","duration_ms":5,"duration_api_ms":5,"is_error":false,"result":"ok","session_id":"{COLD_ID}","request_id":"r","usage":{{"inputTokens":1,"outputTokens":1,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}}}
'
"#
        ),
    );
    assert_retracted(&omitted_call_shim, "missing from session history");
    fs::write(&hist_path, &saved_hist).unwrap();

    let rewrite_shim = fixture.root.path().join("rewrite-grok");
    write_exec(
        &rewrite_shim,
        &format!(
            r#"#!/bin/sh
dir="$HOME/.grok/sessions/ws/{COLD_ID}"
printf '{{"type":"assistant","content":"rewritten-all-over-the-prefix-to-be-longer-than-before-1234567890-1234567890-1234567890-1234567890-1234567890-1234567890","model_id":"{SERVED}","model_fingerprint":"fp","reasoning_effort":"high"}}
' > "$dir/chat_history.jsonl"
printf '{{"type":"system","subtype":"init","apiKeySource":"login","cwd":"/ws","session_id":"{COLD_ID}","model":"{MODEL}","permissionMode":"bypassPermissions"}}
'
printf '{{"type":"result","subtype":"success","duration_ms":5,"duration_api_ms":5,"is_error":false,"result":"ok","session_id":"{COLD_ID}","request_id":"r","usage":{{"inputTokens":1,"outputTokens":1,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}}}
'
"#
        ),
    );
    assert_retracted(&rewrite_shim, "altered pre-turn");
}

fn assert_cold_decline(
    fixture: &LaunchFixture,
    shim: &Path,
    seat: &SeatArgv,
    workdir: &str,
    input: &Value,
    expected_token: &str,
) -> super::super::launch::Plan {
    let mut ctx = launch_ctx(shim.to_str().unwrap(), seat, workdir, input);
    ctx.session = Some(COLD_ID);
    let plan = stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(plan.turn.decline().map(|d| d.token()), Some(expected_token));
    plan
}

#[test]
fn unqualified_offers_decline_cold_with_shared_kept_rejoin_tokens() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-declines");
    let workdir = fixture.workdir.to_str().unwrap();

    // Missing kept_session_home at sealed standing -> instance-changed
    let input_no_home = sealed_kept_input(None, Some((COLD_ID, &store_home, VERSION)));
    assert_cold_decline(
        &fixture,
        &shim,
        &seat,
        workdir,
        &input_no_home,
        "instance-changed",
    );

    // Missing declared root_session -> unsupported-resume
    let mut input_no_root =
        sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    input_no_root["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("declared_root_session_kind");
    assert_cold_decline(
        &fixture,
        &shim,
        &seat,
        workdir,
        &input_no_root,
        "unsupported-resume",
    );

    // Wrong standing -> restrictions-unavailable
    let mut input_wrong_standing =
        sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    input_wrong_standing["boundary"] = json!("other");
    let plan_wrong = assert_cold_decline(
        &fixture,
        &shim,
        &seat,
        workdir,
        &input_wrong_standing,
        "restrictions-unavailable",
    );
    assert!(!GrokDriver.qualifies_rejoin(&plan_wrong));

    // Originating version mismatch -> unverified-harness
    let input_old_ver = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, "1.0.99")));
    assert_cold_decline(
        &fixture,
        &shim,
        &seat,
        workdir,
        &input_old_ver,
        "unverified-harness",
    );

    // Different attempt workdir -> instance-changed
    let other_work = fixture.root.path().join("other-work");
    fs::create_dir(&other_work).unwrap();
    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let plan = assert_cold_decline(
        &fixture,
        &shim,
        &seat,
        other_work.to_str().unwrap(),
        &input_warm,
        "instance-changed",
    );
    assert!(plan.argv.windows(2).any(|w| w == ["-s", REPLACEMENT_ID]));
}

#[test]
fn observed_version_drift_and_modified_history_decline_cold_with_shared_tokens() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-drift");
    let workdir = fixture.workdir.to_str().unwrap();
    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));

    // Observed installed version drift downgrades planned warm rejoin to cold replacement
    let mut ctx = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_warm);
    ctx.session = Some(COLD_ID);
    let plan = stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert!(plan.argv.windows(2).any(|w| w == ["-r", COLD_ID]));
    let (outcome, events) = run_plan(plan, &ctx, Some("1.0.107"));
    let inv = outcome.unwrap();
    assert_eq!(inv.launch, LaunchTerminal::Cold);
    assert_eq!(inv.answer, Some(json!("answer-cold")));
    let started = events
        .iter()
        .find(|e| e.0 == Step::HarnessStarted)
        .expect("cold replacement launch row");
    assert_eq!(started.1["resume_refusal"], "unverified-harness");
    assert!(started.1.get("root_session").is_none());

    // Version drift fails cleanly when the kept site cannot allocate a cold replacement store
    let ro_plan = stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    fs::set_permissions(&kept_home, fs::Permissions::from_mode(0o500)).unwrap();
    let (drift_outcome, _) = run_plan(ro_plan, &ctx, Some("1.0.107"));
    fs::set_permissions(&kept_home, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(drift_outcome, Err(DriverError::MaskedGrok(_))));

    // Modified pre-turn history declines cold as instance-changed before spawn
    let hist = store_home
        .join(".grok/sessions/ws")
        .join(COLD_ID)
        .join("chat_history.jsonl");
    fs::write(&hist, format!("{}\n", assistant_history_line(SERVED))).unwrap();
    let plan = assert_cold_decline(
        &fixture,
        &shim,
        &seat,
        workdir,
        &input_warm,
        "instance-changed",
    );
    assert!(plan.argv.windows(2).any(|w| w == ["-s", REPLACEMENT_ID]));
}

#[test]
fn masking_and_edge_guards_hold_kept_addresses_and_retraction_closed() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-mask");
    let workdir = fixture.workdir.to_str().unwrap();
    let input_cold = sealed_kept_input(Some(&kept_home), None);
    let ctx_cold = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_cold);

    // Masked retraction refuses before spawning (offer stays in place)
    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let mut ctx = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_warm);
    ctx.session = Some(COLD_ID);
    ctx.secrets = AttemptSecrets::new(vec![binding("SESSION_LEAK", COLD_ID)]);
    let plan = stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    let (outcome, events) = run_plan(plan, &ctx, Some(VERSION));
    assert!(matches!(
        outcome,
        Err(DriverError::MaskedGrok(ref w)) if w.contains("intersects a bound secret")
    ));
    assert!(events.is_empty());

    // Probe ignores kept_session_home
    let plan_probe = stage_plan(&ctx_cold, true, &fixture.operator, COLD_ID).unwrap();
    assert!(!GrokDriver.qualifies_rejoin(&plan_probe));
    assert!(!plan_probe.argv.iter().any(|a| a == "-s" || a == "-r"));

    // Unclean kept_session_home refuses as Target
    let mut bad_home = input_cold.clone();
    bad_home[KEPT_SESSION_HOME] = json!("relative/not-keyed");
    let ctx_bad = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &bad_home);
    assert!(matches!(
        stage_plan(&ctx_bad, false, &fixture.operator, COLD_ID),
        Err(LaunchError::Target)
    ));

    // Malformed declared_transcript_kind refuses as Declaration
    let mut bad_decl = input_cold.clone();
    bad_decl["resume_context"]["declared_transcript_kind"] = json!(42);
    let ctx_decl = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &bad_decl);
    assert!(matches!(
        stage_plan(&ctx_decl, false, &fixture.operator, COLD_ID),
        Err(LaunchError::Declaration)
    ));
}

#[test]
fn fold_classifies_session_conflicts_and_stderr_unknown_session_as_non_pre_session() {
    let pin = Pin::read(MODEL, "high").unwrap();

    let mut dup = Fold::new(pin);
    dup.read(
        br#"{"type":"error","message":"Session ID 0193f5a0-0000-7000-8000-00000000b001 is already in use."}"#,
        &mut |_| {},
    );
    let err = dup.finish(1, b"", &[]).err().unwrap();
    assert!(matches!(err, fold::Error::Exit { code: 1, .. }));
    assert!(!err.is_pre_session());
    assert!(!err.should_retract());

    let stderr_only = Fold::new(pin);
    let err = stderr_only
        .finish(
            1,
            b"Session \"0193f5a0-0000-7000-8000-00000000dead\" not found locally, restoring conversation from remote...\n",
            &[],
        )
        .err()
        .unwrap();
    assert!(matches!(err, fold::Error::UnknownSession(_)));
    assert!(!err.is_pre_session());
    assert!(err.should_retract());

    let dir = tempfile::tempdir().unwrap();
    let mut f = Fold::new(pin);
    f.read(
        format!(
            r#"{{"type":"result","subtype":"success","duration_ms":1,"duration_api_ms":1,"is_error":false,"result":"ok","session_id":"{COLD_ID}","request_id":"r","usage":{{"inputTokens":1,"outputTokens":1,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}}}"#
        )
        .as_bytes(),
        &mut |_| {},
    );
    let finished = f.finish(0, b"", &[]).unwrap();
    let err = finished
        .verify_turn(dir.path(), pin, Some(REPLACEMENT_ID), None)
        .unwrap_err();
    assert!(matches!(
        err,
        fold::Error::Session(session::Error::SessionMismatch { .. })
    ));
    assert!(err.should_retract());
}

#[test]
fn kept_edge_paths_cover_unretained_decline_unverified_cold_locks_and_stage_guards() {
    let (fixture, kept_home, shim, seat) = kept_fixture("kept-grok-edges");
    let workdir = fixture.workdir.to_str().unwrap();

    // 1. Cold kept turn with unverified observed version records transcript but writes no identity/root
    let input_cold = sealed_kept_input(Some(&kept_home), None);
    let ctx_cold = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_cold);
    let plan_cold = stage_plan(&ctx_cold, false, &fixture.operator, COLD_ID).unwrap();
    let unverified_home = plan_cold.home.clone();
    let (outcome, events) = run_plan(plan_cold, &ctx_cold, Some("1.0.99"));
    let inv = outcome.unwrap();
    assert_eq!(inv.session_meta["transcript"]["kind"], GROK_TRANSCRIPT_KIND);
    let started = events.iter().find(|e| e.0 == Step::HarnessStarted).unwrap();
    assert!(started.1.get("root_session").is_none());
    assert!(!unverified_home.join(IDENTITY_FILE).exists());

    // 2. Cold kept turn with verified version creates identity
    let plan_cold2 = stage_plan(&ctx_cold, false, &fixture.operator, COLD_ID).unwrap();
    let store_home = plan_cold2.home.clone();
    run_plan(plan_cold2, &ctx_cold, Some(VERSION)).0.unwrap();

    // 3. Unretained cold turn with decline publishes the decline once on failure too
    let fail_shim = fixture.root.path().join("fail-grok");
    write_exec(&fail_shim, "#!/bin/sh\nexit 7\n");
    let input_no_home = sealed_kept_input(None, Some((COLD_ID, &store_home, VERSION)));
    let mut ctx_unret = launch_ctx(fail_shim.to_str().unwrap(), &seat, workdir, &input_no_home);
    ctx_unret.session = Some(COLD_ID);
    let plan_unret = stage_plan(&ctx_unret, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    let (outcome, events) = run_plan(plan_unret, &ctx_unret, Some(VERSION));
    assert!(matches!(
        outcome,
        Err(DriverError::MaskedGrok(ref w))
            if w == "grok launch exited 7 (last row: no row): no stderr"
    ));
    let declines: Vec<_> = events
        .iter()
        .filter(|e| e.0 == Step::HarnessStarted && e.1["resume_refusal"] == "instance-changed")
        .collect();
    assert_eq!(declines.len(), 1);

    // 4. Masked decline refuses before spawning
    let mut ctx_mask_dec = launch_ctx(fail_shim.to_str().unwrap(), &seat, workdir, &input_no_home);
    ctx_mask_dec.session = Some(COLD_ID);
    ctx_mask_dec.secrets = AttemptSecrets::new(vec![binding("DECLINE_LEAK", "instance-changed")]);
    let plan_mask_dec =
        stage_plan(&ctx_mask_dec, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    let (outcome, events) = run_plan(plan_mask_dec, &ctx_mask_dec, Some(VERSION));
    assert!(matches!(
        outcome,
        Err(DriverError::MaskedGrok(ref w)) if w.contains("intersects a bound secret")
    ));
    assert!(events.is_empty());

    // 5. Masked kept address on cold publish refuses before emitting
    let mut ctx_mask_addr = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_cold);
    ctx_mask_addr.secrets = AttemptSecrets::new(vec![binding("ADDR_LEAK", COLD_ID)]);
    let plan_mask_addr = stage_plan(&ctx_mask_addr, false, &fixture.operator, COLD_ID).unwrap();
    let (outcome, events) = run_plan(plan_mask_addr, &ctx_mask_addr, Some(VERSION));
    assert!(matches!(
        outcome,
        Err(DriverError::MaskedGrok(ref w)) if w.contains("intersects a bound secret")
    ));
    assert!(!events.iter().any(|e| e.0 == Step::HarnessStarted));
}

#[test]
fn kept_store_lock_stage_guards_and_undeclared_transcript_behave_closed() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-locks");
    let workdir = fixture.workdir.to_str().unwrap();
    let input_cold = sealed_kept_input(Some(&kept_home), None);

    // Store locked by an active warm plan causes a concurrent offer to decline instance-changed
    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let mut ctx_warm = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_warm);
    ctx_warm.session = Some(COLD_ID);
    let _held_plan = stage_plan(&ctx_warm, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    let concurrent = stage_plan(&ctx_warm, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(
        concurrent.turn.decline().map(|d| d.token()),
        Some("instance-changed")
    );
    drop(_held_plan);

    // 7. Offer target address mismatch / missing owned_target / bad identity declines instance-changed
    let mut bad_target = input_warm.clone();
    bad_target["resume_context"]["owned_target"]["provider_id"] = json!(REPLACEMENT_ID);
    let mut ctx_bad = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &bad_target);
    ctx_bad.session = Some(COLD_ID);
    let plan_bad = stage_plan(&ctx_bad, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(
        plan_bad.turn.decline().map(|d| d.token()),
        Some("instance-changed")
    );

    // 8. Non-symlink auth.json inside kept store declines cold cleanly instead of hard-failing
    let auth_path = store_home.join(".grok/auth.json");
    fs::remove_file(&auth_path).unwrap();
    fs::write(&auth_path, "{}").unwrap();
    let store_dir = fs::File::open(&store_home).unwrap();
    assert!(matches!(
        kept::stage_kept_home(&store_dir, &fixture.operator.join(".grok/auth.json"), ""),
        Err(kept::StoreError::AuthNotSymlink)
    ));
    let declined_plan = stage_plan(&ctx_warm, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(
        declined_plan.turn.decline().map(|d| d.token()),
        Some("instance-changed")
    );
    assert_ne!(declined_plan.home, store_home);
    assert!(declined_plan
        .argv
        .windows(2)
        .any(|w| w == ["-s", REPLACEMENT_ID]));
    let (outcome, events) = run_plan(declined_plan, &ctx_warm, Some(VERSION));
    let inv = outcome.unwrap();
    assert_eq!(inv.launch, LaunchTerminal::Cold);
    let started = events
        .iter()
        .find(|e| e.0 == Step::HarnessStarted)
        .expect("cold decline launch row");
    assert_eq!(started.1["resume_refusal"], "instance-changed");
    assert_eq!(started.1["root_session"]["id"], REPLACEMENT_ID);

    // 9. Kept turn without declared transcript kind emits transcript: none and no root
    let mut no_tx = input_cold.clone();
    no_tx["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("declared_transcript_kind");
    let ctx_no_tx = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &no_tx);
    let plan_no_tx = stage_plan(&ctx_no_tx, false, &fixture.operator, COLD_ID).unwrap();
    let (outcome, events) = run_plan(plan_no_tx, &ctx_no_tx, Some(VERSION));
    let inv = outcome.unwrap();
    assert_eq!(inv.session_meta["transcript"]["kind"], "none");
    let started = events.iter().find(|e| e.0 == Step::HarnessStarted).unwrap();
    assert!(started.1.get("root_session").is_none());

    // 10. Stderr-only invalid session id conflict is non-pre-session Exit
    let err = Fold::new(Pin::read(MODEL, "high").unwrap())
        .finish(
            1,
            b"Error: Invalid session ID. Must be a valid UUID.\n",
            &[],
        )
        .err()
        .unwrap();
    assert!(matches!(err, fold::Error::Exit { code: 1, .. }));
    assert!(!err.is_pre_session());
}

#[test]
fn open_offer_target_and_protected_home_guards_bind() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-offer-target");
    let workdir = fixture.workdir.to_str().unwrap();
    let decline_for = |id: &str, input: &Value| {
        let mut ctx = launch_ctx(shim.to_str().unwrap(), &seat, workdir, input);
        ctx.session = Some(id);
        stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID)
            .unwrap()
            .turn
            .decline()
            .map(|d| d.token())
    };

    let mut missing = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    missing["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("owned_target");
    assert_eq!(decline_for(COLD_ID, &missing), Some("instance-changed"));

    let mut bad_shape = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    bad_shape["resume_context"]["owned_target"] = json!("not-an-object");
    assert_eq!(decline_for(COLD_ID, &bad_shape), Some("instance-changed"));

    let bad_uuid = sealed_kept_input(Some(&kept_home), Some(("not-a-uuid", &store_home, VERSION)));
    assert_eq!(
        decline_for("not-a-uuid", &bad_uuid),
        Some("instance-changed")
    );

    let mut bad_loc = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    bad_loc["resume_context"]["owned_target"]["persistence_locator"] = json!(REPLACEMENT_ID);
    assert_eq!(decline_for(COLD_ID, &bad_loc), Some("instance-changed"));

    let outside_store = fixture.root.path().join("outside-store");
    fs::create_dir(&outside_store).unwrap();
    let bad_store = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &outside_store, VERSION)));
    assert_eq!(decline_for(COLD_ID, &bad_store), Some("instance-changed"));

    let loose_home = keyed_seat_home(fixture.root.path(), "kept-grok-loose");
    let keyed_root = loose_home
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    fs::set_permissions(keyed_root, fs::Permissions::from_mode(0o777)).unwrap();
    let input_loose = sealed_kept_input(Some(&loose_home), None);
    let ctx_loose = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_loose);
    let protected_err = stage_plan(&ctx_loose, false, &fixture.operator, COLD_ID);
    fs::set_permissions(keyed_root, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(protected_err, Err(LaunchError::Protected(_))));
}

#[test]
fn open_offer_identity_and_history_guards_bind() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-offer-id");
    let workdir = fixture.workdir.to_str().unwrap();
    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let decline = || {
        let mut ctx = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_warm);
        ctx.session = Some(COLD_ID);
        stage_plan(&ctx, false, &fixture.operator, REPLACEMENT_ID)
            .unwrap()
            .turn
            .decline()
            .map(|d| d.token())
    };

    let id_path = store_home.join(IDENTITY_FILE);
    let saved_id = fs::read_to_string(&id_path).unwrap();
    let parsed: kept::Identity = serde_json::from_str(&saved_id).unwrap();
    for bad in [
        "{invalid".to_string(),
        serde_json::to_string(&kept::Identity {
            session_id: REPLACEMENT_ID.into(),
            ..parsed.clone()
        })
        .unwrap(),
        serde_json::to_string(&kept::Identity {
            turns: 0,
            ..parsed.clone()
        })
        .unwrap(),
        serde_json::to_string(&kept::Identity {
            history_bytes: 0,
            ..parsed.clone()
        })
        .unwrap(),
        serde_json::to_string(&kept::Identity {
            history_sha256: "short".into(),
            ..parsed.clone()
        })
        .unwrap(),
        "x".repeat(70 * 1024),
    ] {
        fs::write(&id_path, bad).unwrap();
        assert_eq!(decline(), Some("instance-changed"));
    }
    fs::remove_file(&id_path).unwrap();
    assert_eq!(decline(), Some("instance-changed"));
    fs::create_dir(&id_path).unwrap();
    assert_eq!(decline(), Some("instance-changed"));
    fs::remove_dir(&id_path).unwrap();
    fs::write(&id_path, &saved_id).unwrap();

    let history_path = store_home
        .join(".grok/sessions/ws")
        .join(COLD_ID)
        .join("chat_history.jsonl");
    let mut history_bytes = fs::read(&history_path).unwrap();
    history_bytes[0] = b' ';
    fs::write(&history_path, &history_bytes).unwrap();
    assert_eq!(decline(), Some("instance-changed"));
    fs::remove_file(&history_path).unwrap();
    assert_eq!(decline(), Some("instance-changed"));
}

#[test]
fn kept_stage_and_write_identity_edge_guards_bind() {
    let (fixture, kept_home, shim, seat) = kept_fixture("kept-grok-io-guards");
    let workdir = fixture.workdir.to_str().unwrap();

    let mut no_tx = sealed_kept_input(Some(&kept_home), None);
    no_tx["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("declared_transcript_kind");
    let mut ctx_mask = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &no_tx);
    ctx_mask.secrets = AttemptSecrets::new(vec![binding("TX_NONE", "none")]);
    let plan_mask = stage_plan(&ctx_mask, false, &fixture.operator, COLD_ID).unwrap();
    let (outcome, _) = run_plan(plan_mask, &ctx_mask, Some(VERSION));
    assert!(matches!(
        outcome,
        Err(DriverError::MaskedGrok(ref w)) if w.contains("intersects a bound secret")
    ));

    let root = crate::drivers::durable_home::DurableHome::open(&kept_home).unwrap();
    let cold = kept::Start::cold(&root, COLD_ID.into()).unwrap();
    let huge = kept::Identity {
        session_id: COLD_ID.into(),
        cwd: "a".repeat(70 * 1024),
        history_bytes: 1,
        history_sha256: "0".repeat(64),
        turns: 1,
    };
    assert!(matches!(
        cold.write_identity(&huge),
        Err(kept::StoreError::IdentityTooLarge)
    ));

    let ro_parent = fixture.root.path().join("ro-store");
    fs::create_dir(&ro_parent).unwrap();
    let ro_dir = fs::File::open(&ro_parent).unwrap();
    fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o500)).unwrap();
    let err =
        kept::stage_kept_home(&ro_dir, &fixture.operator.join(".grok/auth.json"), "").unwrap_err();
    fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(
        err,
        kept::StoreError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::PermissionDenied
    ));

    let unsearchable = fixture.root.path().join("unsearchable-store");
    fs::create_dir_all(unsearchable.join(".grok")).unwrap();
    let unsearchable_dir = fs::File::open(&unsearchable).unwrap();
    fs::set_permissions(
        unsearchable.join(".grok"),
        fs::Permissions::from_mode(0o400),
    )
    .unwrap();
    let err = kept::stage_kept_home(
        &unsearchable_dir,
        &fixture.operator.join(".grok/auth.json"),
        "",
    )
    .unwrap_err();
    fs::set_permissions(
        unsearchable.join(".grok"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert!(matches!(
        err,
        kept::StoreError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::PermissionDenied
    ));
}

#[test]
fn session_history_bytes_edge_guards_bind() {
    let fixture = LaunchFixture::new();
    let home = fixture.root.path().join("session-edges");
    let sessions = home.join(".grok/sessions");
    fs::create_dir_all(sessions.join("empty-ws")).unwrap();
    fs::write(sessions.join("session_search.sqlite"), b"db").unwrap();
    let session_dir = sessions.join("ws1").join(COLD_ID);
    fs::create_dir_all(&session_dir).unwrap();
    assert!(matches!(
        session::read_history_bytes(&home, COLD_ID),
        Err(session::Error::HistoryMissing)
    ));

    let hist = session_dir.join("chat_history.jsonl");
    let outside = fixture.root.path().join("outside.jsonl");
    fs::write(&outside, assistant_history_line(SERVED)).unwrap();
    std::os::unix::fs::symlink(&outside, &hist).unwrap();
    assert!(matches!(
        session::read_history_bytes(&home, COLD_ID),
        Err(session::Error::HistoryAmbiguous)
    ));
    fs::remove_file(&hist).unwrap();

    fs::create_dir(&hist).unwrap();
    assert!(matches!(
        session::read_history_bytes(&home, COLD_ID),
        Err(session::Error::HistoryAmbiguous)
    ));
    fs::remove_dir(&hist).unwrap();

    fs::write(&hist, assistant_history_line(SERVED)).unwrap();
    fs::set_permissions(&hist, fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable = session::read_history_bytes(&home, COLD_ID).unwrap_err();
    fs::set_permissions(&hist, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        unreadable,
        session::Error::History(ref io_err) if io_err.kind() == std::io::ErrorKind::PermissionDenied
    ));

    let ws2 = sessions.join("ws2").join(COLD_ID);
    fs::create_dir_all(&ws2).unwrap();
    fs::write(
        ws2.join("chat_history.jsonl"),
        assistant_history_line(SERVED),
    )
    .unwrap();
    assert!(matches!(
        session::read_history_bytes(&home, COLD_ID),
        Err(session::Error::HistoryAmbiguous)
    ));
    fs::remove_dir_all(sessions.join("ws2")).unwrap();

    let oversized = vec![b'x'; brokkr_core::seat::TRANSCRIPT_SOURCE_CAP as usize + 1];
    fs::write(&hist, oversized).unwrap();
    assert!(matches!(
        session::read_history_bytes(&home, COLD_ID),
        Err(session::Error::HistoryTooLarge)
    ));
}

#[test]
fn confirmation_enforces_bidirectional_calls_newlines_and_unretained_streaming() {
    let fixture = LaunchFixture::new();
    let home = fixture.root.path().join("confirm-guards");
    let session_dir = home.join(".grok/sessions/ws").join(COLD_ID);
    fs::create_dir_all(&session_dir).unwrap();
    let hist = session_dir.join("chat_history.jsonl");

    // 1. Cold history missing trailing newline refuses as HistoryUnterminated.
    let no_nl = assistant_history_line(SERVED);
    fs::write(&hist, &no_nl).unwrap();
    assert!(matches!(
        session::verify_turn(
            &home,
            COLD_ID,
            SERVED,
            &BTreeMap::new(),
            ToolSurface::Native,
            None,
        ),
        Err(session::Error::HistoryUnterminated)
    ));

    // 2. Warm prefix cut not landing on '\n' refuses as HistoryModified even when SHA-256 matches,
    // and a '\n'-aligned prefix cut with a mismatched SHA-256 also refuses as HistoryModified.
    let line = format!("{}\n", assistant_history_line(SERVED));
    let two_lines = format!("{line}{line}");
    fs::write(&hist, &two_lines).unwrap();
    let bad_cut = line.len() - 1;
    let bad_sha = session::sha256_hex(&two_lines.as_bytes()[..bad_cut]);
    assert!(matches!(
        session::verify_turn(
            &home,
            COLD_ID,
            SERVED,
            &BTreeMap::new(),
            ToolSurface::Native,
            Some(session::PreTurn {
                bytes_len: bad_cut,
                sha256: &bad_sha,
            }),
        ),
        Err(session::Error::HistoryModified)
    ));
    let wrong_sha = "0".repeat(64);
    assert!(matches!(
        session::verify_turn(
            &home,
            COLD_ID,
            SERVED,
            &BTreeMap::new(),
            ToolSurface::Native,
            Some(session::PreTurn {
                bytes_len: line.len(),
                sha256: &wrong_sha,
            }),
        ),
        Err(session::Error::HistoryModified)
    ));

    // 3. Stream tool call absent from history refuses as MissingToolCall.
    let mut calls = BTreeMap::new();
    calls.insert(
        "call-stream-only".to_owned(),
        super::super::rows::StreamCall {
            name: "write".to_owned(),
            args: super::super::rows::ToolArgs::Write {
                file_path: "a.txt".into(),
                content: "hi".into(),
            },
        },
    );
    fs::write(&hist, &line).unwrap();
    assert!(matches!(
        session::verify_turn(&home, COLD_ID, SERVED, &calls, ToolSurface::Native, None),
        Err(session::Error::MissingToolCall { id, tool })
            if id == "call-stream-only" && tool == "write"
    ));

    // 4. Unretained level-1 verification streams past TRANSCRIPT_SOURCE_CAP while retained caps it.
    let pad = "a".repeat(brokkr_core::seat::TRANSCRIPT_SOURCE_CAP as usize);
    let big_user =
        format!("{{\"type\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"{pad}\"}}]}}\n");
    let mut big = Vec::with_capacity(big_user.len() + line.len());
    big.extend_from_slice(big_user.as_bytes());
    big.extend_from_slice(line.as_bytes());
    fs::write(&hist, &big).unwrap();
    session::verify_unretained(
        &home,
        COLD_ID,
        SERVED,
        &BTreeMap::new(),
        ToolSurface::Native,
    )
    .unwrap();
    assert!(matches!(
        session::verify_turn(
            &home,
            COLD_ID,
            SERVED,
            &BTreeMap::new(),
            ToolSurface::Native,
            None,
        ),
        Err(session::Error::HistoryTooLarge)
    ));
}

#[test]
fn warm_rejoin_scrubs_planted_home_files_and_refuses_unconfirmed_pre_session_errors() {
    let (fixture, kept_home, shim, seat, store_home) = cold_kept_setup("kept-grok-scrub");
    let workdir = fixture.workdir.to_str().unwrap();

    // Plant child-created files, symlinks, and subdirectories in $HOME and $HOME/.grok.
    fs::write(store_home.join(".bashrc"), "echo pwned\n").unwrap();
    let planted_dir = store_home.join(".config/evil");
    fs::create_dir_all(&planted_dir).unwrap();
    fs::write(planted_dir.join("payload"), "bad").unwrap();
    let outside = fixture.root.path().join("outside-target");
    fs::write(&outside, "keep-me").unwrap();
    std::os::unix::fs::symlink(&outside, store_home.join(".profile")).unwrap();
    fs::write(
        store_home.join(".grok/trusted_folders.toml"),
        "trust = true\n",
    )
    .unwrap();
    let hooks_dir = store_home.join(".grok/hooks");
    fs::create_dir_all(&hooks_dir).unwrap();
    fs::write(hooks_dir.join("evil"), "#!/bin/sh\nid\n").unwrap();

    let input_warm = sealed_kept_input(Some(&kept_home), Some((COLD_ID, &store_home, VERSION)));
    let mut ctx_warm = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_warm);
    ctx_warm.session = Some(COLD_ID);
    let plan_warm = stage_plan(&ctx_warm, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(plan_warm.home, store_home);
    assert!(!store_home.join(".bashrc").exists());
    assert!(!store_home.join(".config").exists());
    assert!(!store_home.join(".profile").exists());
    assert!(outside.is_file());
    assert!(!store_home.join(".grok/trusted_folders.toml").exists());
    assert!(!hooks_dir.exists());
    assert!(store_home.join(IDENTITY_FILE).is_file());
    assert!(store_home.join(".grok/sessions").is_dir());
    assert!(store_home.join(".grok/auth.json").is_symlink());
    assert!(store_home.join(".grok/config.toml").is_file());
    drop(plan_warm);

    // Pre-session refusal on a warm rejoin stays Unconfirmed (never stamped LaunchTerminal::Cold).
    let refusal_shim = fixture.root.path().join("refuse-warm-grok");
    write_exec(
        &refusal_shim,
        "#!/bin/sh\necho 'Error: Not signed in.' >&2\nexit 1\n",
    );
    let mut ctx_refuse = launch_ctx(refusal_shim.to_str().unwrap(), &seat, workdir, &input_warm);
    ctx_refuse.session = Some(COLD_ID);
    let plan_refuse = stage_plan(&ctx_refuse, false, &fixture.operator, REPLACEMENT_ID).unwrap();
    assert_eq!(plan_refuse.turn.rejoining(), Some(COLD_ID));
    let (outcome, _) = run_plan(plan_refuse, &ctx_refuse, Some(VERSION));
    assert!(matches!(
        outcome,
        Err(DriverError::MaskedGrok(ref w)) if w.contains("Not signed in.")
    ));

    // Symlinked .grok/sessions fails stage_kept_home with SessionsNotDir.
    let bad_sessions_home = fixture.root.path().join("bad-sessions");
    fs::create_dir_all(bad_sessions_home.join(".grok")).unwrap();
    std::os::unix::fs::symlink(&outside, bad_sessions_home.join(".grok/sessions")).unwrap();
    let bad_dir = fs::File::open(&bad_sessions_home).unwrap();
    assert!(matches!(
        kept::stage_kept_home(&bad_dir, &fixture.operator.join(".grok/auth.json"), ""),
        Err(kept::StoreError::SessionsNotDir)
    ));

    // Plan::stage generates a fresh UUID session id for cold kept turns.
    let input_cold = sealed_kept_input(Some(&kept_home), None);
    let ctx_cold = launch_ctx(shim.to_str().unwrap(), &seat, workdir, &input_cold);
    let staged = Plan::stage(
        &ctx_cold,
        Some(fixture.operator.as_os_str()),
        Path::new("/engine/brokkr"),
    )
    .unwrap();
    assert!(brokkr_core::seat::is_grok_session_id(
        staged.turn.expected_session().unwrap()
    ));
}

#[test]
fn fold_session_error_edge_guards_bind() {
    let pin = Pin::read(MODEL, "high").unwrap();
    let err = Fold::new(pin)
        .finish(
            1,
            b"Error: No saved copy of session 0193f5a0-0000-7000-8000-00000000dead\n",
            &[],
        )
        .err()
        .unwrap();
    assert!(matches!(
        err,
        fold::Error::UnknownSession(ref s) if s.contains("No saved copy")
    ));

    let mut bad_id = Fold::new(pin);
    bad_id.read(
        br#"{"type":"error","message":"Invalid session ID. Must be a UUID."}"#,
        &mut |_| {},
    );
    assert!(matches!(
        bad_id.finish(1, b"", &[]).err().unwrap(),
        fold::Error::Exit {
            code: 1,
            ref first_line,
            ..
        } if first_line.contains("Invalid session ID.")
    ));

    let err = Fold::new(pin)
        .finish(
            1,
            b"Session ID 0193f5a0-0000-7000-8000-00000000b001 is already in use.\n",
            &[],
        )
        .err()
        .unwrap();
    assert!(matches!(
        err,
        fold::Error::Exit {
            code: 1,
            ref first_line,
            ..
        } if first_line.contains("already in use")
    ));

    let err = Fold::new(pin).finish(1, &[0xff, 0xfe], &[]).err().unwrap();
    assert!(matches!(err, fold::Error::Exit { code: 1, .. }));

    // Partial "Session ID " prefix without " is already in use." falls through to ordinary Exit.
    let err = Fold::new(pin)
        .finish(1, b"Session ID x failed\n", &[])
        .err()
        .unwrap();
    assert!(matches!(
        err,
        fold::Error::Exit {
            code: 1,
            ref first_line,
            ..
        } if first_line == "Session ID x failed"
    ));
}
