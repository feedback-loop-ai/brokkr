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

fn assert_invalid_final_auth_refuses(
    env: &mut EnvGuard,
    fx: &UltraFixture,
    case: &InvalidFinalCase<'_>,
) {
    let (session, declared, settled) = stream_frame();
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", case.printed_token);
    let observed_path = fx.dir.path().join(format!("observed-{}", case.name));
    let payload_file = fx.dir.path().join(format!("payload-{}", case.name));
    fs::write(&payload_file, case.payload).unwrap();
    let bin = executable(
        fx.dir.path(),
        &format!("fake-pi-invalid-{}", case.name),
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
printf '%s' \"$auth\" > '{}'
cat '{}' > \"$auth\"
cat <<'EOF_ROWS'
{session}
{declared}
{answer_row}
{settled}
EOF_ROWS
",
            observed_path.display(),
            payload_file.display(),
        ),
    );
    let Err(err) = fx.invoke_boxed(&bin) else {
        panic!("{}: invalid post-exit auth.json must refuse", case.name);
    };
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
        assert_seat_refuses_without_token(env, fx, &bin, case.printed_token);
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

/// Write >128 KiB of ignored informational NDJSON lines so a shell fake that
/// prints this file blocks on stdout until the parent driver has drained the
/// preceding stream rows through `live_checkpoint`.
fn write_pipe_barrier(path: &Path) {
    let line = format!(
        "{{\"type\":\"agent_start\",\"pad\":\"{}\"}}\n",
        "p".repeat(1024)
    );
    fs::write(path, line.repeat(140)).unwrap();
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
    fs::write(&half_file, r#"{"google-ai-ultra":{"access":"half"#).unwrap();
    write_refreshed_ultra_auth(&valid_first, recovered_first);
    write_refreshed_ultra_auth(&valid_second, recovered_second);
    write_pipe_barrier(&barrier);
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
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat '{half}' > \"$auth\"
cat <<'EOF_HELD_1'
{session}
{declared}
{held_1_start}
{held_1_end}
EOF_HELD_1
cat '{barrier}'
cat '{valid_1}' > \"$auth\"
cat <<'EOF_LIVE_2'
{live_2_start}
{live_2_end}
EOF_LIVE_2
cat '{barrier}'
cat '{half}' > \"$auth\"
cat <<'EOF_HELD_3'
{held_3_start}
{held_3_end}
EOF_HELD_3
cat '{barrier}'
cat '{valid_2}' > \"$auth\"
printf '%s' '{result_payload}' > '{result}'
cat <<'EOF_END'
{answer_row}
{settled}
EOF_END
",
            half = half_file.display(),
            barrier = barrier.display(),
            valid_1 = valid_first.display(),
            valid_2 = valid_second.display(),
            result = result_file.display(),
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
    let expected_tool_ids = [
        ("item-started", "call-1-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"),
        (
            "item-completed",
            "call-1-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
        ),
        ("item-started", "call-2-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"),
        (
            "item-completed",
            "call-2-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
        ),
        ("item-started", "call-3-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"),
        (
            "item-completed",
            "call-3-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]",
        ),
    ];
    for (row, (step, tool_id)) in checkpoints.iter().zip(expected_tool_ids) {
        assert_eq!(row["step"], step, "{row}");
        assert_eq!(row["tool_use_id"], tool_id, "{row}");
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

#[test]
fn ultra_mid_turn_half_written_auth_still_succeeds_after_refresh() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let recovered_first = "mid-turn-recovered-first";
    let recovered_second = "mid-turn-recovered-second";
    let result_file = fx.dir.path().join("half-result.json");
    let bin =
        stage_mid_turn_half_written_fake(&fx, recovered_first, recovered_second, &result_file);
    let start = boxed_result_start(&fx, &result_file);
    let bodies = drive_seat(&mut env, &bin, &fx.args, &start);
    assert_wire_hides_secrets(&bodies, &[recovered_first, recovered_second]);
    assert_recovered_half_written_wire(&bodies);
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
    write_refreshed_ultra_auth(&refreshed_file, leaked_token);
    let bin = executable(
        fx.dir.path(),
        "fake-pi-write-trunc-print",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat '{refreshed}' > \"$auth\"
: > \"$auth\"
printf '{{\"result\":\"complete\",\"notes\":\"{leaked_token}\"}}' > '{result}'
cat <<'EOF_ROWS'
{session}
{declared}
{tool_start}
{tool_end}
{answer_row}
{settled}
EOF_ROWS
",
            refreshed = refreshed_file.display(),
            result = result_file.display(),
        ),
    );
    assert_refused_without_checkpoints(&mut env, &fx, &bin, &result_file, &[leaked_token]);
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
    fs::write(&half_file, r#"{"google-ai-ultra":{"access":"half"#).unwrap();
    write_refreshed_ultra_auth(&valid_file, unseen_token);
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
    let bin = executable(
        fx.dir.path(),
        "fake-pi-hold-limit",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat '{half}' > \"$auth\"
cat <<'EOF_HEAD'
{session}
{declared}
EOF_HEAD
cat '{flood}'
cat '{barrier}'
cat '{valid}' > \"$auth\"
printf '{{\"result\":\"complete\",\"notes\":\"{unseen_token}\"}}' > '{result}'
cat <<'EOF_TAIL'
{after_start}
{after_end}
{answer_row}
{settled}
EOF_TAIL
",
            half = half_file.display(),
            flood = flood_file.display(),
            barrier = barrier.display(),
            valid = valid_file.display(),
            result = result_file.display(),
        ),
    );
    assert_refused_without_checkpoints(&mut env, &fx, &bin, &result_file, &[unseen_token]);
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
        &format!("#!/bin/sh\ntouch '{}'\nexit 63\n", started.display()),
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
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
rm -f \"$auth\"
cp '{}' \"$auth\"
cat <<'EOF_ROWS'
{session}
{declared}
{answer_row}
{settled}
EOF_ROWS
",
            restore_file.display(),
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
printf '%s' \"$PI_CODING_AGENT_DIR/auth.json\" > '{}'
cat <<'EOF_ROWS'
{session}
{declared}
{answer_row}
{settled}
EOF_ROWS
",
            staged_path_log.display(),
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
            assert!(matches!(err, auth::StageError::ShortSecret { field } if field == field_name));
        } else {
            assert!(
                matches!(err, auth::StageError::NonStringSecret { field } if field == field_name)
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
    let bin = executable(
        fx.dir.path(),
        "fake-pi-write-trunc-restore-print",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
orig=\"$PI_CODING_AGENT_DIR/orig.bak\"
cp \"$auth\" \"$orig\"
cat '{refreshed}' > \"$auth\"
: > \"$auth\"
cat <<'EOF_HELD'
{session}
{declared}
{tool_start}
{tool_end}
EOF_HELD
cat '{barrier}'
cat \"$orig\" > \"$auth\"
rm -f \"$orig\"
printf '{{\"result\":\"complete\",\"notes\":\"{leaked_token}\"}}' > '{result}'
cat <<'EOF_AFTER'
{after_start}
{after_end}
{answer_row}
{settled}
EOF_AFTER
",
            refreshed = refreshed_file.display(),
            barrier = barrier.display(),
            result = result_file.display(),
        ),
    );
    assert_refused_without_checkpoints(&mut env, &fx, &bin, &result_file, &[leaked_token]);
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
    fs::write(&half_file, r#"{"google-ai-ultra":{"access":"half"#).unwrap();
    write_refreshed_ultra_auth(&valid_file, recovered_token);
    write_pipe_barrier(&barrier);
    let bin = executable(
        fx.dir.path(),
        "fake-pi-late-429-recovered",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat '{half}' > \"$auth\"
cat <<'EOF_HELD'
{session}
{declared}
{held_start}
{held_end}
EOF_HELD
cat '{barrier}'
cat '{valid}' > \"$auth\"
cat <<'EOF_ERR'
{error_row}
{settled}
EOF_ERR
",
            half = half_file.display(),
            barrier = barrier.display(),
            valid = valid_file.display(),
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
        checkpoints[0]["tool_use_id"],
        "call-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    assert_eq!(
        checkpoints[0]["target"],
        "dir/[secret:GOOGLE_AI_ULTRA_CREDENTIAL].txt"
    );
    assert_eq!(checkpoints[1]["step"], "item-completed");
    assert_eq!(
        checkpoints[1]["tool_use_id"],
        "call-[secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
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
) -> String {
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
    fs::write(&version_b_file, version_b_payload).unwrap();
    write_refreshed_ultra_auth(&version_c_file, token_c);
    write_pipe_barrier(&barrier);
    let notes = format!("{token_b} {nonce_b} {token_c}");
    executable(
        fx.dir.path(),
        "fake-pi-invalid-b-then-valid-c",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
: > \"$auth\"
cat <<'EOF_HELD'
{session}
{declared}
{held_start}
{held_end}
EOF_HELD
cat '{barrier}'
cat '{ver_b}' > \"$auth\"
cat <<'EOF_MID'
{mid_start}
{mid_end}
EOF_MID
cat '{barrier}'
cat '{ver_c}' > \"$auth\"
printf '{{\"result\":\"complete\",\"notes\":\"{notes}\"}}' > '{result}'
cat <<'EOF_END'
{after_start}
{after_end}
{answer_row}
{settled}
EOF_END
",
            barrier = barrier.display(),
            ver_b = version_b_file.display(),
            ver_c = version_c_file.display(),
            result = result_file.display(),
        ),
    )
}

#[test]
fn ultra_invalid_refresh_still_learns_secrets_and_refuses_even_after_later_valid_version() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let token_b = "version-b-secret-token";
    let nonce_b = "version-b-nonce-after-kty";
    let token_c = "version-c-valid-token";
    let version_b_payload = invalid_numeric_kty_payload(token_b, nonce_b);

    // Direct AttemptSecrets proof: walking version B learns BOTH strings before and after
    // the invalid numeric `dpopKey.kty` AND latches InvalidContent, even after valid version C.
    let stage_dir = tempfile::tempdir().unwrap();
    let (_held_stage, staged_path, secrets) = watch_staged_auth(stage_dir.path());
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
        crate::secret::mask_projected(&format!("{token_b} {nonce_b}"), &secrets.current()),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );
    write_refreshed_ultra_auth(&staged_path, token_c);
    assert!(matches!(
        secrets.live_mask(),
        crate::drivers::secret_mask::LiveMaskState::Violated
    ));
    assert_eq!(secrets.verify_staged(), Err(expected));
    assert_eq!(
        crate::secret::mask_projected(
            &format!("{token_b} {nonce_b} {token_c}"),
            &secrets.current()
        ),
        "[secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL] [secret:GOOGLE_AI_ULTRA_CREDENTIAL]"
    );

    // Full production seat proof: version B's token printed on a held row is never published
    // even when valid version C follows, and the turn refuses.
    let result_file = fx.dir.path().join("c1-result.json");
    let bin = stage_invalid_then_valid_fake(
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
}

#[test]
fn ultra_final_auth_with_short_string_expires_refuses_and_still_masks_collected_secrets() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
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

    // Direct proof: final read refuses the short string `expires: "123"` AND still collects
    // both the short string (< 4 bytes) and sibling secrets into the mask (C1 + C2).
    let stage_dir = tempfile::tempdir().unwrap();
    let (_held_stage, staged_path, secrets) = watch_staged_auth(stage_dir.path());
    fs::write(&staged_path, &payload).unwrap();
    assert_eq!(
        secrets.verify_staged(),
        Err(StagedRefreshError::InvalidContent { path: staged_path })
    );
    assert_eq!(
        crate::secret::mask_projected(&format!("123 {printed_token}"), &secrets.current()),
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
