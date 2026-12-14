use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;

use super::*;

#[test]
fn ultra_post_exit_refuses_empty_truncated_unparseable_and_entryless_staged_auth() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let printed_token = "post-exit-unmasked-token";
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", printed_token);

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
        let observed_path = fx.dir.path().join(format!("observed-{name}"));
        let payload_file = fx.dir.path().join(format!("payload-{name}"));
        fs::write(&payload_file, payload).unwrap();
        let bin = executable(
            fx.dir.path(),
            &format!("fake-pi-invalid-{name}"),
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
            panic!("{name}: invalid post-exit auth.json must refuse");
        };
        let expected_path: PathBuf = fs::read_to_string(&observed_path).unwrap().into();
        let expected = StagedRefreshError::InvalidContent {
            path: expected_path,
        };
        assert!(
            matches!(&err, DriverError::PiLaunch(LaunchError::StagedRefresh(actual)) if *actual == expected),
            "{name}: expected InvalidContent, got {err:?}"
        );
        let text = err.to_string();
        assert_eq!(text, expected.to_string());
        for secret in ULTRA_SECRETS.into_iter().chain([forbidden, printed_token]) {
            assert!(!text.contains(secret), "{name}: leaked secret in {text}");
        }
        if name == "empty" {
            assert_seat_refuses_without_token(&mut env, &fx, &bin, printed_token);
        }
    }
}

#[test]
fn ultra_mid_turn_half_written_auth_still_succeeds_after_refresh() {
    let mut env = EnvGuard::lock();
    let fx = UltraFixture::open(&mut env, ULTRA_ENTRY);
    let (session, declared, settled) = stream_frame();
    let recovered = "mid-turn-recovered-token";
    let (tool_row, tool_result) = tool_pair("call-half-written", "tool-ok");
    let answer_row = assistant_answer_row("google-ai-ultra", "gemini-4-neon", recovered);
    let valid_refreshed = json!({
        "google-ai-ultra": {
            "type": "oauth",
            "refresh": "fixture-refresh-token",
            "access": recovered,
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
    let half_file = fx.dir.path().join("half-auth.json");
    let valid_file = fx.dir.path().join("valid-auth.json");
    fs::write(&half_file, r#"{"google-ai-ultra":{"access":"half"#).unwrap();
    fs::write(&valid_file, valid_refreshed.to_string()).unwrap();
    let bin = executable(
        fx.dir.path(),
        "fake-pi-mid-turn-half",
        &format!(
            "#!/bin/sh
set -e
if [ \"$1\" = --version ]; then printf '1.9.0\\n'; exit 0; fi
cat >/dev/null
auth=\"$PI_CODING_AGENT_DIR/auth.json\"
cat '{}' > \"$auth\"
cat <<'EOF_MID'
{session}
{declared}
{tool_row}
{tool_result}
EOF_MID
cat '{}' > \"$auth\"
cat <<'EOF_END'
{answer_row}
{settled}
EOF_END
",
            half_file.display(),
            valid_file.display(),
        ),
    );
    let inv = fx
        .invoke_boxed(&bin)
        .expect("mid-turn half-written auth.json followed by valid refresh must succeed");
    assert_eq!(answer(&inv), "[secret:GOOGLE_AI_ULTRA_CREDENTIAL]");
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
