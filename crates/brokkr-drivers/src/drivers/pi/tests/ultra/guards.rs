use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;

use super::*;

struct InvalidFinalCase<'a> {
    name: &'a str,
    payload: &'a str,
    forbidden: &'a str,
    printed_token: &'a str,
    check_seat: bool,
}

fn assert_trace(path: &Path, expected: &str, label: &str) {
    let actual = fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("{label}: missing fixture transition trace: {err}"));
    assert_eq!(
        actual, expected,
        "{label}: fixture exited prematurely or skipped transitions"
    );
}

fn assert_invalid_final_auth_refuses(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    case: &InvalidFinalCase<'_>,
) {
    let (session, declared, settled) = stream_frame();
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", case.printed_token);
    let observed_name = format!("observed-{}", case.name);
    let payload_name = format!("payload-{}", case.name);
    let trace_name = format!("trace-{}", case.name);
    let observed_path = fx.dir.path().join(&observed_name);
    let payload_file = fx.dir.path().join(&payload_name);
    let trace_file = fx.dir.path().join(&trace_name);
    fs::write(&payload_file, case.payload).unwrap();
    let bin = executable(
        fx.dir.path(),
        &format!("fake-pi-invalid-{}", case.name),
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
printf '%s' \"$auth\" > \"$dir/{observed_name}\"
cat \"$dir/{payload_name}\" > \"$auth\"
printf 'wrote-payload\\n' > \"$dir/{trace_name}\"
cat <<'EOF_ROWS'
{session}
{declared}
{answer_row}
{settled}
EOF_ROWS
printf 'emitted-rows\\ndone\\n' >> \"$dir/{trace_name}\"
",
        ),
    );
    let _ = fs::remove_file(&trace_file);
    let Err(err) = fx.invoke_boxed(&bin) else {
        panic!("{}: invalid post-exit auth.json must refuse", case.name);
    };
    assert_trace(
        &trace_file,
        "wrote-payload\nemitted-rows\ndone\n",
        case.name,
    );
    let expected_path: PathBuf = fs::read_to_string(&observed_path).unwrap().into();
    let expected = StagedRefreshError::InvalidContent {
        path: expected_path,
    };
    assert!(
        matches!(&err, DriverError::PiLaunch(LaunchError::StagedRefresh(actual)) if *actual == expected),
        "{}: expected InvalidContent, got {err:?}",
        case.name
    );
    let text = err.to_string();
    assert_eq!(text, expected.to_string());
    for secret in ULTRA_SECRETS
        .into_iter()
        .chain([case.forbidden, case.printed_token])
    {
        assert!(
            !text.contains(secret),
            "{}: leaked secret in {text}",
            case.name
        );
    }
    if case.check_seat {
        let _ = fs::remove_file(&trace_file);
        assert_seat_refuses_without_token(env, fx, &bin, case.printed_token);
        assert_trace(
            &trace_file,
            "wrote-payload\nemitted-rows\ndone\n",
            case.name,
        );
    }
}

#[test]
fn ultra_post_exit_refuses_empty_truncated_unparseable_and_entryless_staged_auth() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let printed_token = "post-exit-unmasked-token";
    for (name, payload, forbidden) in [
        ("empty", "", "empty-unused-sentinel"),
        (
            "truncated",
            r#"{"google-ai-ultra":{"access":"trunc-secret-bytes"#,
            "trunc-secret-bytes",
        ),
        (
            "unparseable",
            "not-json-unparseable-secret",
            "not-json-unparseable-secret",
        ),
        (
            "missing-entry",
            r#"{"other":{"access":"other-provider-secret"}}"#,
            "other-provider-secret",
        ),
    ] {
        assert_invalid_final_auth_refuses(
            &mut env,
            &fx,
            &InvalidFinalCase {
                name,
                payload,
                forbidden,
                printed_token,
                check_seat: name == "empty",
            },
        );
    }
}

fn boxed_result_start(fx: &UltraFixture, result_file: &Path) -> Value {
    ultra_seat_start(
        fx.dir.path(),
        &fx.workdir,
        Some(result_file),
        None,
        &[],
        false,
    )
}

fn assert_wire_hides_secrets(bodies: &[crate::Body], extra: &[&str]) {
    let wire = bodies_text(bodies);
    for secret in ULTRA_SECRETS.into_iter().chain(extra.iter().copied()) {
        assert!(!wire.contains(secret), "wire leaked {secret}: {wire}");
    }
}

fn assert_refused_without_checkpoints(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    bin: &str,
    result_file: &Path,
    extra_secrets: &[&str],
) {
    let start = boxed_result_start(fx, result_file);
    let (complete, bodies) = capture_seat(env, bin, &fx.args, &start);
    assert!(!complete, "stale or exceeded checkpoint hold must refuse");
    assert!(!bodies.iter().any(|body| matches!(
        body,
        crate::Body::Checkpoint { .. } | crate::Body::Result { .. }
    )));
    assert_wire_hides_secrets(&bodies, extra_secrets);
}

fn write_refreshed_ultra_auth(path: &Path, access: &str) {
    let payload = json!({
        "google-ai-ultra": {
            "type": "oauth",
            "refresh": "fixture-refresh-token",
            "access": access,
            "expires": 1720003600000_u64,
            "dpopKey": {
                "kty": "EC",
                "crv": "P-256",
                "x": "fixture-dpop-x-coord",
                "y": "fixture-dpop-y-coord",
                "d": "fixture-private-key"
            }
        }
    });
    fs::write(path, payload.to_string()).unwrap();
}

/// Write a torn byte prefix shared by every valid `sources` file, so a
/// mid-turn unparseable read is a genuine half-written version that its
/// completion can extend.
fn write_torn_prefix(dest: &Path, sources: &[&Path]) {
    let bytes: Vec<Vec<u8>> = sources.iter().map(|path| fs::read(path).unwrap()).collect();
    let mut common = bytes.iter().map(Vec::len).min().unwrap();
    for index in 0..common {
        if bytes.iter().any(|source| source[index] != bytes[0][index]) {
            common = index;
            break;
        }
    }
    let len = common / 2;
    assert!(len > 0, "torn prefix must be non-empty");
    let prefix = &bytes[0][..len];
    assert!(
        matches!(
            auth::read_refreshed_secrets(prefix),
            crate::drivers::secret_mask::StagedRead::Unparseable
        ),
        "torn prefix must not parse"
    );
    fs::write(dest, prefix).unwrap();
}

/// `cat` can grow the stdout pipe to 1 MiB. Fill it and the driver's
/// buffered reader with ignored rows so the fake cannot replace auth.json
/// until the preceding tool rows have passed through `live_checkpoint`.
fn write_pipe_barrier(path: &Path) {
    let line = format!(
        "{{\"type\":\"agent_start\",\"pad\":\"{}\"}}\n",
        "p".repeat(1024)
    );
    fs::write(path, line.repeat(1024)).unwrap();
}

fn stage_mid_turn_half_written_fake(
    fx: &UltraFixture,
    recovered_first: &str,
    recovered_second: &str,
    result_file: &Path,
) -> String {
    let (session, declared, settled) = stream_frame();
    let (held_1_start, held_1_end) = tool_pair(
        &format!("call-1-{recovered_first}"),
        &format!("dir/{recovered_first}-1.txt"),
    );
    let (live_2_start, live_2_end) = tool_pair(
        &format!("call-2-{recovered_first}"),
        &format!("dir/{recovered_first}-2.txt"),
    );
    let (held_3_start, held_3_end) = tool_pair(
        &format!("call-3-{recovered_second}"),
        &format!("dir/{recovered_second}-3.txt"),
    );
    let answer_row = assistant_answer_row(
        "google-ai-ultra",
        "gemini-4-neon",
        &format!("{recovered_first} {recovered_second}"),
    );
    let half_file = fx.dir.path().join("half-auth.json");
    let valid_first = fx.dir.path().join("valid-auth-1.json");
    let valid_second = fx.dir.path().join("valid-auth-2.json");
    let barrier = fx.dir.path().join("pipe-barrier.ndjson");
    write_refreshed_ultra_auth(&valid_first, recovered_first);
    write_refreshed_ultra_auth(&valid_second, recovered_second);
    write_torn_prefix(&half_file, &[&valid_first, &valid_second]);
    write_pipe_barrier(&barrier);
    let result_name = result_file.file_name().unwrap().to_str().unwrap();
    let result_payload = json!({
        "result": "complete",
        "notes": format!("{recovered_first} {recovered_second}"),
    });
    executable(
        fx.dir.path(),
        "fake-pi-mid-turn-half",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat \"$dir/half-auth.json\" > \"$auth\"
cat <<'EOF_HELD_1'
{session}
{declared}
{held_1_start}
{held_1_end}
EOF_HELD_1
cat \"$dir/pipe-barrier.ndjson\"
cat \"$dir/valid-auth-1.json\" > \"$auth\"
cat <<'EOF_LIVE_2'
{live_2_start}
{live_2_end}
EOF_LIVE_2
cat \"$dir/pipe-barrier.ndjson\"
cat \"$dir/half-auth.json\" > \"$auth\"
cat <<'EOF_HELD_3'
{held_3_start}
{held_3_end}
EOF_HELD_3
cat \"$dir/pipe-barrier.ndjson\"
cat \"$dir/valid-auth-2.json\" > \"$auth\"
printf '%s' '{result_payload}' > \"$dir/{result_name}\"
cat <<'EOF_END'
{answer_row}
{settled}
EOF_END
",
        ),
    )
}

fn assert_recovered_half_written_wire(bodies: &[crate::Body]) {
    let checkpoints = checkpoint_rows(bodies);
    assert_eq!(
        checkpoints.len(),
        7,
        "expected 6 tool + 1 finish: {checkpoints:?}"
    );
    let expected_steps = [
        "item-started",
        "item-completed",
        "item-started",
        "item-completed",
        "item-started",
        "item-completed",
    ];
    for (row, step) in checkpoints.iter().zip(expected_steps) {
        assert_eq!(row["step"], step, "{row}");
        assert_eq!(
            row["tool"],
            crate::adapters::DEFAULT_WORKSPACE_TOOL,
            "{row}"
        );
        assert_eq!(row["turn"], 1, "{row}");
        assert_eq!(row.get("tool_use_id"), None, "{row}");
    }
    assert_eq!(
        checkpoints[0]["target"],
        "dir/[secret:GOOGLE_AI_ULTRA_CREDENTIAL]-1.txt"
    );
    assert_eq!(
        checkpoints[2]["target"],
        "dir/[secret:GOOGLE_AI_ULTRA_CREDENTIAL]-2.txt"
    );
    assert_eq!(
        checkpoints[4]["target"],
        "dir/[secret:GOOGLE_AI_ULTRA_CREDENTIAL]-3.txt"
    );
    assert_eq!(checkpoints[6]["step"], "pi-session-finished");
    assert_eq!(checkpoints[6]["exit_code"], 0);
    let result_body = bodies
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                status: crate::ResultStatus::Succeeded,
                result: Some(value),
                ..
            } => Some(value),
            _ => None,
        })
        .expect("recovered half-written turn must succeed");
    assert_eq!(
        result_body["notes"],
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
}

fn assert_half_written_recovery_recovers(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    recovered_first: &str,
    recovered_second: &str,
    result_name: &str,
) {
    let result_file = fx.dir.path().join(result_name);
    let bin = stage_mid_turn_half_written_fake(fx, recovered_first, recovered_second, &result_file);
    let start = boxed_result_start(fx, &result_file);
    let bodies = drive_seat(env, &bin, &fx.args, &start);
    assert_wire_hides_secrets(&bodies, &[recovered_first, recovered_second]);
    assert_recovered_half_written_wire(&bodies);
}

#[test]
fn ultra_mid_turn_half_written_auth_still_succeeds_after_refresh() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    assert_half_written_recovery_recovers(
        &mut env,
        &fx,
        "mid-turn-recovered-first",
        "mid-turn-recovered-second",
        "half-result.json",
    );
}

#[test]
fn ultra_true_torn_prefix_completion_recovers_cleanly() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    assert_half_written_recovery_recovers(
        &mut env,
        &fx,
        "torn-prefix-recovered-first",
        "torn-prefix-recovered-second",
        "torn-prefix-result.json",
    );
}

#[test]
fn ultra_truncated_auth_holds_live_checkpoint_and_refuses_without_leaking_token() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let leaked_token = "truncated-live-leak-token";
    let (tool_start, tool_end) = tool_pair(
        &format!("call-{leaked_token}"),
        &format!("dir/{leaked_token}.txt"),
    );
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", leaked_token);
    let refreshed_file = fx.dir.path().join("refreshed-before-trunc.json");
    let result_file = fx.dir.path().join("trunc-result.json");
    let trace_file = fx.dir.path().join("trunc-trace");
    write_refreshed_ultra_auth(&refreshed_file, leaked_token);
    let bin = executable(
        fx.dir.path(),
        "fake-pi-write-trunc-print",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat \"$dir/refreshed-before-trunc.json\" > \"$auth\"
: > \"$auth\"
printf 'truncated\\n' > \"$dir/trunc-trace\"
printf '{{\"result\":\"complete\",\"notes\":\"{leaked_token}\"}}' > \"$dir/trunc-result.json\"
cat <<'EOF_ROWS'
{session}
{declared}
{tool_start}
{tool_end}
{answer_row}
{settled}
EOF_ROWS
printf 'done\\n' >> \"$dir/trunc-trace\"
",
        ),
    );
    assert_refused_without_checkpoints(&mut env, &fx, &bin, &result_file, &[leaked_token]);
    assert_trace(&trace_file, "truncated\ndone\n", "truncated-auth");
}

#[test]
fn ultra_stale_checkpoint_hold_limit_refuses_even_after_later_valid_refresh() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let unseen_token = "hold-limit-unseen-token";
    let half_file = fx.dir.path().join("limit-half.json");
    let valid_file = fx.dir.path().join("limit-valid.json");
    let flood_file = fx.dir.path().join("limit-flood.ndjson");
    let barrier = fx.dir.path().join("limit-barrier.ndjson");
    let result_file = fx.dir.path().join("limit-result.json");
    write_refreshed_ultra_auth(&valid_file, unseen_token);
    write_torn_prefix(&half_file, &[&valid_file]);
    write_pipe_barrier(&barrier);
    let mut flood = String::new();
    let pairs = (crate::adapters::step::MAX_HELD_CHECKPOINT_ROWS / 2) + 2;
    for index in 0..pairs {
        let (start_row, end_row) = tool_pair(
            &format!("call-flood-{index}-{unseen_token}"),
            &format!("dir/{unseen_token}-{index}.txt"),
        );
        flood.push_str(&start_row.to_string());
        flood.push('\n');
        flood.push_str(&end_row.to_string());
        flood.push('\n');
    }
    fs::write(&flood_file, flood).unwrap();
    let (after_start, after_end) = tool_pair("call-after-limit", "dir/after.txt");
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", unseen_token);
    let trace_file = fx.dir.path().join("limit-trace");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-hold-limit",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat \"$dir/limit-half.json\" > \"$auth\"
cat <<'EOF_HEAD'
{session}
{declared}
EOF_HEAD
cat \"$dir/limit-flood.ndjson\"
cat \"$dir/limit-barrier.ndjson\"
printf 'flooded\\n' > \"$dir/limit-trace\"
cat \"$dir/limit-valid.json\" > \"$auth\"
printf '{{\"result\":\"complete\",\"notes\":\"{unseen_token}\"}}' > \"$dir/limit-result.json\"
cat <<'EOF_TAIL'
{after_start}
{after_end}
{answer_row}
{settled}
EOF_TAIL
printf 'recovered\\ndone\\n' >> \"$dir/limit-trace\"
",
        ),
    );
    assert_refused_without_checkpoints(&mut env, &fx, &bin, &result_file, &[unseen_token]);
    assert_trace(&trace_file, "flooded\nrecovered\ndone\n", "hold-limit");
}

fn plan_boxed_ultra<'a>(
    bin: &'a str,
    fx: &'a UltraFixture,
    input: &'a Value,
) -> (LaunchContext<'a>, PiPlan) {
    let ctx = launch_ctx(bin, &fx.seat, fx.workdir_str(), input);
    let plan = PiDriver.plan_launch(&ctx, false).unwrap();
    (ctx, plan)
}

fn replace_auth_with_fifo(dir: &Path) {
    let auth = dir.join("auth.json");
    fs::remove_file(&auth).unwrap();
    let c_auth = CString::new(auth.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_auth` is a valid NUL-terminated path for `mkfifo`.
    assert_eq!(unsafe { libc::mkfifo(c_auth.as_ptr(), 0o600) }, 0);
}

#[test]
fn ultra_fifo_planted_after_probe_check_and_before_spawn_refuses_without_spawning() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let started = fx.dir.path().join("turn-started");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-pre-spawn-fifo",
        "#!/bin/sh\ndir=\"${0%/*}\"\ntouch \"$dir/turn-started\"\nexit 63\n",
    );
    let input = boxed_ultra_input(fx.dir.path(), None);
    let (ctx, mut plan) = plan_boxed_ultra(&bin, &fx, &input);
    // The post-probe check passes before the FIFO is planted.
    ctx.secrets.verify_staged().unwrap();
    let expected_auth = plan._engine_dir.path().join("auth.json");
    let Err(err) = plan.run_turn_with(&ctx, &mut |_| {}, &mut replace_auth_with_fifo, &mut |_| {})
    else {
        panic!("FIFO planted before spawn must refuse");
    };
    assert!(!started.exists(), "turn child must not spawn after FIFO");
    assert!(matches!(
        &err,
        DriverError::PiLaunch(LaunchError::StagedRefresh(
            StagedRefreshError::NotRegularFile { path }
        )) if path == &expected_auth
    ));
    let text = err.to_string();
    assert!(text.contains(&expected_auth.display().to_string()));
    for secret in ULTRA_SECRETS {
        assert!(!text.contains(secret), "{text}");
    }
}

#[test]
fn ultra_spawn_site_does_not_refresh_after_pre_spawn_check() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", "spawn-clean");
    let restore_file = fx.dir.path().join("restore-auth.json");
    fs::write(
        &restore_file,
        format!(r#"{{"google-ai-ultra":{ULTRA_ENTRY}}}"#),
    )
    .unwrap();
    let bin = executable(
        fx.dir.path(),
        "fake-pi-after-check-fifo",
        &format!(
            "#!/bin/sh
set -e
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
rm -f \"$auth\"
cp \"$dir/restore-auth.json\" \"$auth\"
cat <<'EOF_ROWS'
{session}
{declared}
{answer_row}
{settled}
EOF_ROWS
",
        ),
    );
    let input = boxed_ultra_input(fx.dir.path(), None);
    let (ctx, mut plan) = plan_boxed_ultra(&bin, &fx, &input);
    // Plant a FIFO strictly AFTER verify_staged() and BEFORE spawn_fed_in:
    // the spawn site must borrow bindings without refreshing, so no violation latches.
    let inv = plan
        .run_turn_with(&ctx, &mut |_| {}, &mut |_| {}, &mut replace_auth_with_fifo)
        .expect("spawn site must not refresh between pre-spawn check and spawn_fed_in");
    assert_eq!(answer(&inv), "spawn-clean");
    assert_eq!(
        ctx.secrets.violation(),
        None,
        "a spawn-site refresh would have latched NotRegularFile on the post-check FIFO"
    );
    ctx.secrets.verify_staged().unwrap();
}

#[test]
fn ultra_stage_cleanup_unwatches_file_without_latching_violation_or_dropping_secrets() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", "done");
    let staged_path_log = fx.dir.path().join("staged-path");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-clean-unwatch",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
printf '%s' \"$PI_CODING_AGENT_DIR/auth.json\" > \"$dir/staged-path\"
cat <<'EOF_ROWS'
{session}
{declared}
{answer_row}
{settled}
EOF_ROWS
",
        ),
    );
    let input = boxed_ultra_input(fx.dir.path(), None);
    let ctx = launch_ctx(&bin, &fx.seat, fx.workdir_str(), &input);
    let (inv, _) = invoke_kind(AdapterKind::Pi, &ctx, false).unwrap();
    assert_eq!(answer(&inv), "done");
    let staged_auth: PathBuf = fs::read_to_string(&staged_path_log).unwrap().into();
    assert!(
        !staged_auth.exists(),
        "stage dir must be cleaned up when invoke returns"
    );
    // Outer result masking calls secrets.current() after PiPlan has dropped.
    let bindings = ctx.secrets.current();
    for secret in ULTRA_SECRETS {
        assert_eq!(
            crate::secret::mask_projected(secret, &bindings),
            "[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
        );
    }
    drop(bindings);
    assert_eq!(
        ctx.secrets.violation(),
        None,
        "post-cleanup secrets.current() must not latch a missing-file violation"
    );
}

#[test]
fn pi_driver_does_not_advertise_probe_so_rate_limit_429_parks_rather_than_retrying() {
    assert!(!PiDriver.advertises_probe());
    assert_provider_error(
        NEON,
        "429 Per-minute request limit reached.",
        RefusalClass::RateLimit,
        Some(429),
        "rate_limit: ",
    );
}

#[test]
fn ultra_429_after_turn_emitted_work_is_a_lost_attempt() {
    let session = ready().lines().next().unwrap();
    let (tool_call, tool_result) = tool_pair("call-before-429", "ok");
    let error = assistant_error_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "429 Per-minute request limit reached.",
    );
    let stdout = format!("{session}\n{tool_call}\n{tool_result}\n{error}\n");
    let (result, rows) = synthetic(&stdout).drive((NEON, "high"), Vec::new());
    assert!(!rows.is_empty(), "work must have been emitted before 429");
    let Err(DriverError::PiTurn(refusal)) = result else {
        panic!("429 after emitted work must fail as a lost attempt");
    };
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(refusal.status(), Some(429));
}

#[test]
fn ultra_skipped_metadata_fields_require_their_recorded_types() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, EXACT_EIGHT_ULTRA_ENTRY);
    // Skipped metadata fields require their recorded JSON type; other types are walked as secrets.
    let base: Value = serde_json::from_str(EXACT_EIGHT_ULTRA_ENTRY).unwrap();
    let stage_patched = |patch: &Value| {
        let mut entry = base.clone();
        for (k, v) in patch.as_object().unwrap() {
            if k == "dpopKey" {
                for (dk, dv) in v.as_object().unwrap() {
                    entry["dpopKey"][dk] = dv.clone();
                }
            } else {
                entry[k] = v.clone();
            }
        }
        write_ultra_auth(&fx.op_agent, &entry.to_string());
        let stage_dir = tempfile::tempdir().unwrap();
        auth::stage(&test_ultra_stage_dir(stage_dir.path()))
    };
    for (patch, expected_secret) in [
        (
            json!({"expires": "1720000000000"}),
            b"1720000000000".as_slice(),
        ),
        (
            json!({"type": ["type-secret-val"]}),
            b"type-secret-val".as_slice(),
        ),
        (
            json!({"dpopKey": {"kty": ["kty-secret-val"]}}),
            b"kty-secret-val".as_slice(),
        ),
        (
            json!({"dpopKey": {"crv": {"inner": "crv-secret-val"}}}),
            b"crv-secret-val".as_slice(),
        ),
    ] {
        let staged = stage_patched(&patch).expect("long secret in non-recorded type stages");
        assert!(
            staged
                .secrets
                .iter()
                .any(|(_, v)| v.as_slice() == expected_secret),
            "expected secret for {patch}"
        );
    }
    for (patch, field_name, short) in [
        (json!({"expires": "123"}), "expires", true),
        (json!({"expires": true}), "expires", false),
        (json!({"type": 42}), "type", false),
        (json!({"type": ["tiny"]}), "type[0]", true),
        (json!({"dpopKey": {"kty": 42}}), "dpopKey.kty", false),
        (
            json!({"dpopKey": {"kty": ["tiny"]}}),
            "dpopKey.kty[0]",
            true,
        ),
        (json!({"dpopKey": {"crv": false}}), "dpopKey.crv", false),
    ] {
        let err = stage_patched(&patch)
            .err()
            .unwrap_or_else(|| panic!("{patch} must refuse"));
        if short {
            assert!(
                matches!(err, auth::StageError::Walk(auth::SecretWalkError::ShortSecret { field, .. }) if field == field_name)
            );
        } else {
            assert!(
                matches!(err, auth::StageError::Walk(auth::SecretWalkError::NonStringSecret { field, .. }) if field == field_name)
            );
        }
    }
}

#[test]
fn ultra_restore_original_after_truncation_refuses_without_publishing_held_rows() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let leaked_token = "restored-original-unseen-token";
    let (tool_start, tool_end) = tool_pair(
        &format!("call-{leaked_token}"),
        &format!("dir/{leaked_token}.txt"),
    );
    let (after_start, after_end) = tool_pair("call-after-restore", "dir/after-restore.txt");
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", leaked_token);
    let refreshed_file = fx.dir.path().join("refreshed-before-restore.json");
    let barrier = fx.dir.path().join("restore-barrier.ndjson");
    let result_file = fx.dir.path().join("restore-result.json");
    write_refreshed_ultra_auth(&refreshed_file, leaked_token);
    write_pipe_barrier(&barrier);
    let trace_file = fx.dir.path().join("restore-trace");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-write-trunc-restore-print",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
orig=\"$PI_CODING_AGENT_DIR/orig.bak\"
cp \"$auth\" \"$orig\"
cat \"$dir/refreshed-before-restore.json\" > \"$auth\"
: > \"$auth\"
cat <<'EOF_HELD'
{session}
{declared}
{tool_start}
{tool_end}
EOF_HELD
cat \"$dir/restore-barrier.ndjson\"
printf 'truncated\\n' > \"$dir/restore-trace\"
cat \"$orig\" > \"$auth\"
rm -f \"$orig\"
printf '{{\"result\":\"complete\",\"notes\":\"{leaked_token}\"}}' > \"$dir/restore-result.json\"
cat <<'EOF_AFTER'
{after_start}
{after_end}
{answer_row}
{settled}
EOF_AFTER
printf 'restored\\ndone\\n' >> \"$dir/restore-trace\"
",
        ),
    );
    assert_refused_without_checkpoints(&mut env, &fx, &bin, &result_file, &[leaked_token]);
    assert_trace(
        &trace_file,
        "truncated\nrestored\ndone\n",
        "restore-original",
    );
}

#[test]
fn ultra_late_429_after_recovered_refresh_publishes_held_rows_masked() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let recovered_token = "late-429-recovered-token";
    let (held_start, held_end) = tool_pair(
        &format!("call-{recovered_token}"),
        &format!("dir/{recovered_token}.txt"),
    );
    let error_row = assistant_error_row(
        "google-ai-ultra",
        "gemini-4-neon",
        "429 Per-minute request limit reached.",
    );
    let half_file = fx.dir.path().join("late-429-half.json");
    let valid_file = fx.dir.path().join("late-429-valid.json");
    let barrier = fx.dir.path().join("late-429-barrier.ndjson");
    let result_file = fx.dir.path().join("late-429-result.json");
    write_refreshed_ultra_auth(&valid_file, recovered_token);
    write_torn_prefix(&half_file, &[&valid_file]);
    write_pipe_barrier(&barrier);
    let bin = executable(
        fx.dir.path(),
        "fake-pi-late-429-recovered",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat \"$dir/late-429-half.json\" > \"$auth\"
cat <<'EOF_HELD'
{session}
{declared}
{held_start}
{held_end}
EOF_HELD
cat \"$dir/late-429-barrier.ndjson\"
cat \"$dir/late-429-valid.json\" > \"$auth\"
cat <<'EOF_ERR'
{error_row}
{settled}
EOF_ERR
",
        ),
    );
    let start = boxed_result_start(&fx, &result_file);
    let (complete, bodies) = capture_seat(&mut env, &bin, &fx.args, &start);
    assert!(!complete, "late 429 after emitted work is a lost attempt");
    assert_wire_hides_secrets(&bodies, &[recovered_token]);
    assert!(
        !bodies
            .iter()
            .any(|body| matches!(body, crate::Body::Result { .. })),
        "lost attempt must emit no result: {bodies:?}"
    );
    let checkpoints = checkpoint_rows(&bodies);
    assert_eq!(
        checkpoints.len(),
        2,
        "held work rows must publish masked: {checkpoints:?}"
    );
    assert_eq!(checkpoints[0]["step"], "item-started");
    assert_eq!(
        checkpoints[0]["tool"],
        crate::adapters::DEFAULT_WORKSPACE_TOOL
    );
    assert_eq!(checkpoints[0]["turn"], 1);
    assert_eq!(
        checkpoints[0]["target"],
        "dir/[secret:GOOGLE_AI_ULTRA_CREDENTIAL].txt"
    );
    assert_eq!(checkpoints[1]["step"], "item-completed");
    assert_eq!(
        checkpoints[1]["tool"],
        crate::adapters::DEFAULT_WORKSPACE_TOOL
    );
    assert_eq!(checkpoints[1]["turn"], 1);
    assert_eq!(checkpoints[0].get("tool_use_id"), None);
    assert_eq!(checkpoints[1].get("is_error"), None);
}

#[test]
fn ultra_final_auth_with_numeric_dpop_kty_refuses() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let printed_token = "numeric-kty-final-token";
    let bad_final = json!({
        "google-ai-ultra": {
            "type": "oauth",
            "refresh": "fixture-refresh-token",
            "access": printed_token,
            "expires": 1720003600000_u64,
            "dpopKey": {
                "kty": 42,
                "crv": "P-256",
                "x": "fixture-dpop-x-coord",
                "y": "fixture-dpop-y-coord",
                "d": "fixture-private-key"
            }
        }
    });
    let payload = bad_final.to_string();
    assert_invalid_final_auth_refuses(
        &mut env,
        &fx,
        &InvalidFinalCase {
            name: "numeric-kty",
            payload: &payload,
            forbidden: "fixture-private-key",
            printed_token,
            check_seat: true,
        },
    );
}

fn invalid_numeric_kty_payload(access: &str, nonce: &str) -> String {
    json!({
        "google-ai-ultra": {
            "type": "oauth",
            "refresh": "fixture-refresh-token",
            "access": access,
            "expires": 1720003600000_u64,
            "dpopKey": {
                "kty": 42,
                "crv": "P-256",
                "x": "fixture-dpop-x-coord",
                "y": "fixture-dpop-y-coord",
                "d": "fixture-private-key"
            },
            "dpopNonce": nonce
        }
    })
    .to_string()
}

fn stage_invalid_then_valid_fake(
    fx: &UltraFixture,
    version_b_payload: &str,
    token_b: &str,
    nonce_b: &str,
    token_c: &str,
    result_file: &Path,
) -> (String, PathBuf) {
    let (session, declared, settled) = stream_frame();
    let (held_start, held_end) = tool_pair(
        &format!("call-held-{token_b}"),
        &format!("dir/{nonce_b}.txt"),
    );
    let (mid_start, mid_end) = tool_pair(&format!("call-mid-{token_b}"), "dir/mid.txt");
    let (after_start, after_end) = tool_pair(&format!("call-after-{token_c}"), "dir/after.txt");
    let answer_row = assistant_answer_row(
        "google-ai-ultra",
        "gemini-4-neon",
        &format!("{token_b} {nonce_b} {token_c}"),
    );
    let version_b_file = fx.dir.path().join("version-b-invalid.json");
    let version_c_file = fx.dir.path().join("version-c-valid.json");
    let barrier = fx.dir.path().join("c1-barrier.ndjson");
    let trace_file = fx.dir.path().join("c1-trace");
    let result_name = result_file.file_name().unwrap().to_str().unwrap();
    fs::write(&version_b_file, version_b_payload).unwrap();
    write_refreshed_ultra_auth(&version_c_file, token_c);
    write_pipe_barrier(&barrier);
    let notes = format!("{token_b} {nonce_b} {token_c}");
    let bin = executable(
        fx.dir.path(),
        "fake-pi-invalid-b-then-valid-c",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
dir=\"${{0%/*}}\"
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
: > \"$auth\"
cat <<'EOF_HELD'
{session}
{declared}
{held_start}
{held_end}
EOF_HELD
cat \"$dir/c1-barrier.ndjson\"
printf 'truncated\\n' > \"$dir/c1-trace\"
cat \"$dir/version-b-invalid.json\" > \"$auth\"
cat <<'EOF_MID'
{mid_start}
{mid_end}
EOF_MID
cat \"$dir/c1-barrier.ndjson\"
printf 'version-b\\n' >> \"$dir/c1-trace\"
cat \"$dir/version-c-valid.json\" > \"$auth\"
printf '{{\"result\":\"complete\",\"notes\":\"{notes}\"}}' > \"$dir/{result_name}\"
cat <<'EOF_END'
{after_start}
{after_end}
{answer_row}
{settled}
EOF_END
printf 'version-c\\ndone\\n' >> \"$dir/c1-trace\"
",
        ),
    );
    (bin, trace_file)
}

#[test]
fn ultra_invalid_refresh_still_learns_secrets_and_refuses_even_after_later_valid_version() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open_with_prefix(&mut env, ULTRA_ENTRY, "ultra'c1-");
    let token_b = "version-b-secret-token";
    let nonce_b = "version-b-nonce-after-kty";
    let token_c = "version-c-valid-token";
    let version_b_payload = invalid_numeric_kty_payload(token_b, nonce_b);

    // Direct AttemptSecrets proof: observe state through `bindings()` (no relearn via `current()`).
    let stage_dir = tempfile::Builder::new()
        .prefix("stage'c1-")
        .tempdir()
        .unwrap();
    let (_held_stage, staged_path, secrets) = watch_staged_auth(stage_dir.path());
    assert_eq!(
        crate::secret::mask_projected(
            &format!("{token_b} {nonce_b} {token_c}"),
            &secrets.bindings()
        ),
        format!("{token_b} {nonce_b} {token_c}")
    );
    fs::write(&staged_path, &version_b_payload).unwrap();
    assert!(matches!(
        secrets.live_mask(),
        crate::drivers::secret_mask::LiveMaskState::Violated
    ));
    let expected = StagedRefreshError::InvalidContent {
        path: staged_path.clone(),
    };
    assert_eq!(secrets.violation(), Some(expected.clone()));
    assert_eq!(
        crate::secret::mask_projected(
            &format!("{token_b} {nonce_b} {token_c}"),
            &secrets.bindings()
        ),
        format!(
            "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] {token_c}"
        )
    );
    write_refreshed_ultra_auth(&staged_path, token_c);
    assert!(matches!(
        secrets.live_mask(),
        crate::drivers::secret_mask::LiveMaskState::Violated
    ));
    assert_eq!(secrets.verify_staged(), Err(expected));
    // Overwrite disk bytes before reading `bindings()` so the assertion cannot relearn anything.
    fs::write(&staged_path, b"corrupted").unwrap();
    assert_eq!(
        crate::secret::mask_projected(
            &format!("{token_b} {nonce_b} {token_c}"),
            &secrets.bindings()
        ),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );

    // Full production seat proof in an apostrophe-bearing tempdir with positive transition witness.
    let result_file = fx.dir.path().join("c1-result.json");
    let (bin, trace_file) = stage_invalid_then_valid_fake(
        &fx,
        &version_b_payload,
        token_b,
        nonce_b,
        token_c,
        &result_file,
    );
    assert_refused_without_checkpoints(
        &mut env,
        &fx,
        &bin,
        &result_file,
        &[token_b, nonce_b, token_c],
    );
    assert_trace(
        &trace_file,
        "truncated\nversion-b\nversion-c\ndone\n",
        "c1-invalid-then-valid",
    );
    assert!(
        result_file.exists(),
        "fixture must complete every transition"
    );
}

fn assert_stale_recovery_payload_refuses(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    label: &str,
    version_b_payload: &str,
    token_b: &str,
    nonce_b: &str,
    token_c: &str,
) {
    let result_file = fx.dir.path().join(format!("{label}-result.json"));
    let (bin, trace_file) = stage_invalid_then_valid_fake(
        fx,
        version_b_payload,
        token_b,
        nonce_b,
        token_c,
        &result_file,
    );
    assert_refused_without_checkpoints(env, fx, &bin, &result_file, &[token_b, nonce_b, token_c]);
    assert_trace(
        &trace_file,
        "truncated\nversion-b\nversion-c\ndone\n",
        label,
    );
    assert!(
        result_file.exists(),
        "{label}: fixture must complete every transition"
    );
}

#[test]
fn ultra_missing_key_object_then_valid_version_refuses_without_leaking() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let token_b = "missing-key-token-b";
    let nonce_b = "missing-key-nonce-b";
    let payload =
        format!(r#"{{"google-ai-ultra-old":{{"access":"{token_b}","refresh":"{nonce_b}"}}}}"#);
    assert_stale_recovery_payload_refuses(
        &mut env,
        &fx,
        "missing-key",
        &payload,
        token_b,
        nonce_b,
        "missing-key-token-c",
    );
}

#[test]
fn ultra_non_object_root_then_valid_version_refuses_without_leaking() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let token_b = "non-object-root-token-b";
    let payload = format!(r#"["{token_b}"]"#);
    assert_stale_recovery_payload_refuses(
        &mut env,
        &fx,
        "non-object-root",
        &payload,
        token_b,
        token_b,
        "non-object-root-token-c",
    );
}

#[test]
fn ultra_deep_json_then_valid_version_refuses_without_leaking() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let token_b = "deep-json-observed-token-b";
    let depth = 256;
    let payload = format!("{}[\"{token_b}\"]{}", "[".repeat(depth), "]".repeat(depth));
    assert_stale_recovery_payload_refuses(
        &mut env,
        &fx,
        "deep-json",
        &payload,
        token_b,
        token_b,
        "deep-json-token-c",
    );
}

#[test]
fn ultra_torn_prefix_then_unrelated_valid_version_refuses_without_leaking() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let token_b = "torn-prefix-observed-token-b";
    let payload =
        format!(r#"{{"google-ai-ultra":{{"type":"oauth","access":"{token_b}","refresh":"#);
    assert_stale_recovery_payload_refuses(
        &mut env,
        &fx,
        "torn-prefix",
        &payload,
        token_b,
        token_b,
        "torn-prefix-unrelated-token-c",
    );
}

#[test]
fn ultra_final_auth_with_short_string_expires_refuses_and_still_masks_collected_secrets() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open_with_prefix(&mut env, ULTRA_ENTRY, "ultra'c2-");
    let printed_token = "short-expires-final-token";
    let bad_final = json!({
        "google-ai-ultra": {
            "type": "oauth",
            "refresh": "fixture-refresh-token",
            "access": printed_token,
            "expires": "123",
            "dpopKey": {
                "kty": "EC",
                "crv": "P-256",
                "x": "fixture-dpop-x-coord",
                "y": "fixture-dpop-y-coord",
                "d": "fixture-private-key"
            }
        }
    });
    let payload = bad_final.to_string();

    // Direct proof: `verify_staged()` refuses the short string `expires: "123"` AND collects both
    // `"123"` and sibling secrets. Observe via `bindings()` after erasing disk bytes (no relearn).
    let stage_dir = tempfile::Builder::new()
        .prefix("stage'c2-")
        .tempdir()
        .unwrap();
    let (_held_stage, staged_path, secrets) = watch_staged_auth(stage_dir.path());
    assert_eq!(
        crate::secret::mask_projected(&format!("123 {printed_token}"), &secrets.bindings()),
        format!("123 {printed_token}")
    );
    fs::write(&staged_path, &payload).unwrap();
    assert_eq!(
        secrets.verify_staged(),
        Err(StagedRefreshError::InvalidContent {
            path: staged_path.clone(),
        })
    );
    fs::write(&staged_path, b"erased-before-assert").unwrap();
    assert_eq!(
        crate::secret::mask_projected(&format!("123 {printed_token}"), &secrets.bindings()),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );

    assert_invalid_final_auth_refuses(
        &mut env,
        &fx,
        &InvalidFinalCase {
            name: "short-string-expires",
            payload: &payload,
            forbidden: "fixture-private-key",
            printed_token,
            check_seat: true,
        },
    );
}

fn assert_dup_refresh_learns_all_and_refuses(
    stage_root: &Path,
    payload: &str,
    expected_secrets: &[&str],
    label: &str,
) {
    let sub = stage_root.join(label);
    fs::create_dir_all(&sub).unwrap();
    let (_held_stage, staged_path, secrets) = watch_staged_auth(&sub);
    fs::write(&staged_path, payload).unwrap();
    assert!(
        matches!(
            secrets.live_mask(),
            crate::drivers::secret_mask::LiveMaskState::Violated
        ),
        "{label}: duplicate member must latch Violated on live refresh"
    );
    assert_eq!(
        secrets.violation(),
        Some(StagedRefreshError::InvalidContent {
            path: staged_path.clone(),
        }),
        "{label}"
    );
    fs::write(&staged_path, b"erased-before-assert").unwrap();
    let bindings = secrets.bindings();
    for secret in expected_secrets {
        assert_eq!(
            crate::secret::mask_projected(secret, &bindings),
            "[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
            "{label}: failed to learn observed string {secret}"
        );
    }

    // Final-read path (`verify_staged` directly without a prior `live_mask`) also refuses and
    // preserves all observed strings without relearning during the assertion.
    let final_sub = stage_root.join(format!("{label}-final"));
    fs::create_dir_all(&final_sub).unwrap();
    let (_held_final, final_path, final_secrets) = watch_staged_auth(&final_sub);
    fs::write(&final_path, payload).unwrap();
    assert_eq!(
        final_secrets.verify_staged(),
        Err(StagedRefreshError::InvalidContent {
            path: final_path.clone(),
        }),
        "{label}: final read must refuse duplicate member"
    );
    fs::write(&final_path, b"erased-before-final-assert").unwrap();
    let final_bindings = final_secrets.bindings();
    for secret in expected_secrets {
        assert_eq!(
            crate::secret::mask_projected(secret, &final_bindings),
            "[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
            "{label}: final read failed to learn {secret}"
        );
    }
}

fn assert_dup_stage_refuses_cleanly(
    op_agent: &Path,
    payload: &str,
    forbidden: &[&str],
    label: &str,
) {
    fs::write(op_agent.join("auth.json"), payload).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let stage = test_ultra_stage_dir(dir.path());
    let staged_auth = stage.path().join("auth.json");
    let err = auth::stage(&stage)
        .err()
        .unwrap_or_else(|| panic!("{label}: stage must refuse duplicate JSON member"));
    assert!(
        matches!(
            err,
            auth::StageError::Walk(auth::SecretWalkError::DuplicateMember { .. })
        ),
        "{label}: expected DuplicateMember, got {err:?}"
    );
    let text = err.to_string();
    for needle in forbidden {
        assert!(!text.contains(needle), "{label}: leaked {needle} in {text}");
    }
    assert!(
        !staged_auth.exists(),
        "{label}: refusing stage must not write auth.json into its stage directory"
    );
    drop(stage);
    assert!(
        fs::read_dir(dir.path()).unwrap().next().is_none(),
        "{label}: refusing stage must not leave a brokkr-pi-* child"
    );
}

#[test]
fn ultra_repeated_json_members_are_rejected_and_preserve_all_observed_strings() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open_with_prefix(&mut env, ULTRA_ENTRY, "ultra'dup-");
    let stage_root = fx.dir.path().join("dup-stage");
    fs::create_dir_all(&stage_root).unwrap();

    let cases: &[(&str, &str, &[&str])] = &[
        (
            "top-level-ultra-objects",
            r#"{"google-ai-ultra":{"type":"first-type-smuggle","access":"top-dup-first-access"},"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"top-dup-second-access","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}}"#,
            &[
                "first-type-smuggle",
                "top-dup-first-access",
                "top-dup-second-access",
            ],
        ),
        (
            "top-level-ultra-non-object-and-object",
            r#"{"google-ai-ultra":"top-non-obj-secret","google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"top-obj-second-access","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}}"#,
            &["top-non-obj-secret", "top-obj-second-access"],
        ),
        (
            "top-level-other-duplicate",
            r#"{"raw-other-provider":{},"raw-other-provider":{},"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"top-other-dup-access","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}}"#,
            &["top-other-dup-access"],
        ),
        (
            "entry-level-access",
            r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"entry-dup-first-access","access":"entry-dup-second-access","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}}"#,
            &["entry-dup-first-access", "entry-dup-second-access"],
        ),
        (
            "entry-level-metadata-smuggle",
            r#"{"google-ai-ultra":{"type":"oauth","type":"smuggled-type-secret","expires":"smuggled-expires-secret","expires":1720000000000,"refresh":"fixture-refresh-token","access":"meta-dup-access-token","dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"}}}"#,
            &[
                "smuggled-type-secret",
                "smuggled-expires-secret",
                "meta-dup-access-token",
            ],
        ),
        (
            "nested-dpop-key-and-kty",
            r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"nested-dup-access-tok","expires":1720000000000,"dpopKey":{"kty":"EC","kty":"smuggled-kty-secret","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"nested-first-d-secret","d":"nested-second-d-secret"}}}"#,
            &[
                "smuggled-kty-secret",
                "nested-first-d-secret",
                "nested-second-d-secret",
            ],
        ),
        (
            "nested-object-inside-array",
            r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"arr-obj-dup-access-tok","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":[{"raw-arr-key":"arr-obj-first-secret","raw-arr-key":"arr-obj-second-secret"}]}}}"#,
            &["arr-obj-first-secret", "arr-obj-second-secret"],
        ),
    ];

    for (label, payload, expected_secrets) in cases {
        let mut forbidden: Vec<&str> = expected_secrets.to_vec();
        forbidden.extend(["raw-other-provider", "raw-arr-key"]);
        assert_dup_stage_refuses_cleanly(&fx.op_agent, payload, &forbidden, label);
        write_ultra_auth(&fx.op_agent, ULTRA_ENTRY);
        assert_dup_refresh_learns_all_and_refuses(&stage_root, payload, expected_secrets, label);
    }

    // Production seat proof: duplicate-member version B followed by valid version C refuses and
    // publishes no checkpoint carrying any duplicated secret.
    write_ultra_auth(&fx.op_agent, ULTRA_ENTRY);
    let token_b = "dup-seat-first-access";
    let nonce_b = "dup-seat-nested-d-key";
    let token_c = "dup-seat-version-c-tok";
    let dup_version_b = format!(
        r#"{{"google-ai-ultra":{{"type":"oauth","refresh":"fixture-refresh-token","access":"{token_b}","access":"dup-seat-second-access","expires":1720000000000,"dpopKey":{{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"{nonce_b}","d":"dup-seat-second-d-key"}}}}}}"#
    );
    let result_file = fx.dir.path().join("dup-result.json");
    let (bin, trace_file) =
        stage_invalid_then_valid_fake(&fx, &dup_version_b, token_b, nonce_b, token_c, &result_file);
    assert_refused_without_checkpoints(
        &mut env,
        &fx,
        &bin,
        &result_file,
        &[
            token_b,
            nonce_b,
            token_c,
            "dup-seat-second-access",
            "dup-seat-second-d-key",
        ],
    );
    assert_trace(
        &trace_file,
        "truncated\nversion-b\nversion-c\ndone\n",
        "dup-member-seat",
    );
    assert!(result_file.exists());
}

#[test]
fn ultra_initial_validation_errors_hide_raw_sensitive_field_names_and_values() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open_with_prefix(&mut env, ULTRA_ENTRY, "ultra'err-");
    let bin = executable(fx.dir.path(), "fake-pi-unused", "#!/bin/sh\nexit 99\n");

    let cases = [
        (
            "raw-short-field",
            r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"sensitive-key-alpha":"tiny"}}"#,
            "sensitive-key-alpha",
            "tiny",
        ),
        (
            "raw-non-string-nested-field",
            r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key","sensitive-key-beta":424242}}}"#,
            "sensitive-key-beta",
            "424242",
        ),
        (
            "raw-duplicate-field",
            r#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"sensitive-key-gamma":"secret-gamma-one","sensitive-key-gamma":"secret-gamma-two"}}"#,
            "sensitive-key-gamma",
            "secret-gamma-one",
        ),
        (
            "non-object-ultra-entry",
            r#"{"google-ai-ultra":"sensitive-non-object-token"}"#,
            "sensitive-non-object-token",
            "sensitive-non-object-token",
        ),
        (
            "non-object-json-root",
            r#"["sensitive-root-array-token"]"#,
            "sensitive-root-array-token",
            "sensitive-root-array-token",
        ),
    ];

    for (label, payload, raw_key, raw_val) in cases {
        fs::write(fx.op_agent.join("auth.json"), payload).unwrap();
        let Err(err) = fx.invoke_boxed(&bin) else {
            panic!("{label}: initial validation must refuse before spawn");
        };
        let text = err.to_string();
        assert!(
            !text.contains(raw_key),
            "{label}: leaked raw field name in {text}"
        );
        assert!(
            !text.contains(raw_val),
            "{label}: leaked raw value in {text}"
        );
        let start = ultra_seat_start(fx.dir.path(), &fx.workdir, None, None, &[], false);
        let (complete, bodies) = capture_seat(&mut env, &bin, &fx.args, &start);
        assert!(
            complete,
            "{label}: pre-spawn refusal must send determinate Failed result"
        );
        assert!(
            bodies.iter().any(|body| matches!(
                body,
                crate::Body::Result {
                    status: crate::ResultStatus::Failed,
                    error: Some(_),
                    ..
                }
            )),
            "{label}: expected Failed result on wire: {bodies:?}"
        );
        let wire = bodies_text(&bodies);
        assert!(
            !wire.contains(raw_key),
            "{label}: wire leaked raw field name: {wire}"
        );
        assert!(
            !wire.contains(raw_val),
            "{label}: wire leaked raw value: {wire}"
        );
    }
}

#[test]
fn ultra_raw_json_visitor_covers_scalar_shapes_and_non_object_entries() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open_with_prefix(&mut env, ULTRA_ENTRY, "ultra'raw-");
    for (payload, expected_secret) in [
        (
            br#"["root-array-token"]"#.as_slice(),
            b"root-array-token".as_slice(),
        ),
        (
            br#"{"google-ai-ultra-old":{"access":"missing-key-token"}}"#.as_slice(),
            b"missing-key-token".as_slice(),
        ),
        (
            br#"{"google-ai-ultra":"non-object-refresh-secret"}"#.as_slice(),
            b"non-object-refresh-secret".as_slice(),
        ),
        (
            br#"{"google-ai-ultra":{"access":"valid-access-token"},"google-ai-ultra-old":{"access":"extra-member-token"}}"#.as_slice(),
            b"extra-member-token".as_slice(),
        ),
    ] {
        match auth::read_refreshed_secrets(payload) {
            crate::drivers::secret_mask::StagedRead::Invalid { secrets } => {
                assert!(
                    secrets.iter().any(|(_, v)| v == expected_secret),
                    "parseable document must collect {expected_secret:?}: {secrets:?}"
                );
            }
            _ => panic!("parseable document must return Invalid, not Unparseable"),
        }
    }
    assert!(matches!(
        auth::read_refreshed_secrets(br#"["truncated"#),
        crate::drivers::secret_mask::StagedRead::Unparseable
    ));
    for (num_case, num_literal) in [("neg-int", "-42"), ("float", "1.5")] {
        let payload = format!(
            r#"{{"google-ai-ultra":{{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":{num_literal}}}}}}}"#
        );
        fs::write(fx.op_agent.join("auth.json"), &payload).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let err = auth::stage(&test_ultra_stage_dir(dir.path()))
            .err()
            .unwrap_or_else(|| panic!("{num_case} must refuse"));
        assert!(
            matches!(err, auth::StageError::Walk(auth::SecretWalkError::NonStringSecret { ref field, .. }) if field == "dpopKey.d"),
            "{num_case}: got {err:?}"
        );
    }

    struct Expecting;
    impl std::fmt::Display for Expecting {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            serde::de::Visitor::expecting(&auth::RawJsonVisitor, formatter)
        }
    }
    assert_eq!(Expecting.to_string(), "a JSON value");
}
