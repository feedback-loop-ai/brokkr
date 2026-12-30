use super::*;
use crate::drivers::opencode::auth::tests::FakeState;
use crate::drivers::secret_mask::StagedRefreshError;

fn with_staged_state(state: FakeState, check: impl FnOnce(Plan, &LaunchContext<'_>)) {
    let (_guard, _dir, root) = ultra_env_root();
    let scratch = tempfile::tempdir().unwrap();
    let seat = ultra_seat();
    let mut input = boxed_input(&root);
    input["scratch_dir"] = json!(scratch.path());
    input[brokkr_protocol::native_controls::SERVING_INPUTS]["isolation"]["measured_versions"] =
        json!(["2.6.4"]);
    let marker = root.join("spawned");
    let script = format!("#!/bin/sh\necho \"$1\" > '{}'\n", marker.display());
    let bin = executable(&root, "fake-opencode", &script);
    let mut ctx = ultra_context(bin.to_str().unwrap(), &seat, &root, &input);
    ctx.services.opencode = Some(std::rc::Rc::new(state));
    let plan = Plan::build(&ctx, &root.join("managed")).unwrap();
    let db = plan.store.database();
    check(plan, &ctx);
    assert!(
        !marker.exists(),
        "OpenCode ran with compromised staged state"
    );
    assert!(!db.exists());
}

#[test]
fn opencode_ultra_refuses_an_empty_database_before_the_version_probe() {
    with_staged_state(FakeState::EmptyDatabase, |plan, ctx| {
        assert_staged_probe_refusal(plan, ctx, |_, _, _, _, _| {
            panic!("version probe ran with an invalid staged database")
        });
    });
}

#[test]
fn opencode_ultra_blocks_version_spawn_on_refresh_failure() {
    with_staged_state(FakeState::FailAfterCheck(false.into()), |plan, ctx| {
        assert_staged_probe_refusal(plan, ctx, crate::adapters::spawn::observed_version_clean);
    });
}

#[test]
fn opencode_ultra_blocks_turn_spawn_on_refresh_failure() {
    with_staged_state(FakeState::FailAfterCheck(false.into()), |plan, ctx| {
        OpencodeDriver.pre_spawn_check(&plan, ctx).unwrap();
        let db = plan.store.database();
        let result = execute_opencode(plan, ctx, Some("2.6.4".into()));
        assert!(matches!(
            result,
            Err(DriverError::OpencodeStagedRefresh(StagedRefreshError::InvalidContent { path }))
                if path == db
        ));
    });
}

fn with_kept_ultra(check: impl FnOnce(&LaunchContext<'_>, &Path)) {
    use crate::drivers::opencode::auth::tests::ACCESS_SECRET;
    let (_guard, _dir, root) = ultra_env_root();
    let scratch = tempfile::tempdir().unwrap();
    let seat = ultra_seat();
    let mut input = boxed_kept_input(&root);
    input["scratch_dir"] = json!(scratch.path());
    input["result_path"] = json!(root.join("result.json"));
    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "$1" = session ]; then
    if [ -f before ]; then cat before; exit 0; fi
    echo "Session not found: $5" >&2
    exit 1
fi
cat >/dev/null
echo '{{"result":"complete","notes":"{ACCESS_SECRET}"}}' > result.json
if [ -f before ]; then cat stream; else echo 'message="mcp connect failed" server=brokkr' >&2; fi
"#
    );
    let bin = executable(&root, "fake-opencode", &script);
    let bin = bin.to_str().unwrap();
    let (_, cold) = ultra_plan(&root, "managed", bin, &seat, &root, &input);
    let model = json!({"providerID":"google-ai-plan","id":"gemini-helium","variant":"xhigh"});
    let before = json!({
        "info":{"id":SESSION,"model":model,"location":{"directory":root}},
        "messages":[{"id":"previous","type":"assistant","model":model,"finish":"stop"}]
    })
    .to_string();
    fs::write(root.join("before"), &before).unwrap();
    fs::write(root.join("stream"), stream()).unwrap();
    cold.store.publish(before.as_bytes()).unwrap();
    offer_session(&cold, &mut input);
    let db = cold.store.database();
    drop(cold);
    let mut ctx = ultra_context(bin, &seat, &root, &input);
    ctx.session = Some(SESSION);
    check(&ctx, &db);
}

#[test]
fn ultra_build_refuses_damaged_kept_files_before_staging() {
    use crate::services::StageError;
    use std::os::unix::fs::PermissionsExt;
    with_kept_ultra(|ctx, db| {
        for (contents, mode) in [("unsafe", 0o640), ("", 0o600)] {
            fs::write(db, contents).unwrap();
            fs::set_permissions(db, fs::Permissions::from_mode(mode)).unwrap();
            assert!(matches!(
                Plan::build(ctx, Path::new(ctx.workdir)),
                Err(LaunchError::UltraCredential(StageError::Write(message)))
                    if message == "invalid kept credential history"
            ));
            assert_eq!(fs::read(db).unwrap(), contents.as_bytes());
        }
    });
}

fn warm_plan(ctx: &LaunchContext<'_>) -> Plan {
    let plan = Plan::build(ctx, Path::new(ctx.workdir)).unwrap();
    assert_eq!(plan.offered.as_deref(), Some(SESSION));
    plan
}

#[test]
fn watched_ultra_declines_refresh_at_each_checkpoint() {
    for preflight in [false, true] {
        with_kept_ultra(|ctx, _| {
            let plan = warm_plan(ctx);
            if preflight {
                fs::remove_file(plan.directory.join("before")).unwrap();
            }
            let mut rows = Vec::new();
            let result = invoke(plan, ctx, Some("2.6.4".into()), None, &mut |event| {
                ctx.secrets.verify_staged().unwrap();
                rows.push((event.step, event.row.clone()));
            });
            assert_cold_decline(&rows, "instance-changed");
            if preflight {
                assert!(
                    matches!(result, Err(TurnError::HandsUnavailable(server)) if server == "brokkr")
                );
                assert_eq!(rows.len(), 1);
            } else {
                assert!(matches!(result, Err(TurnError::ExportTurn)));
                let tail = &rows[rows.len() - 2..];
                assert_eq!(tail[0].0, Step::RootRetracted);
                assert_eq!(tail[0].1["root_session"]["id"], SESSION);
                assert_eq!(tail[1].0, Step::HarnessStarted);
            }
            let path = result_path(ctx.input).unwrap();
            crate::adapters::scrub_staged_result(AdapterKind::Opencode, &ctx.secrets, Some(path))
                .unwrap();
            let artifact: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(artifact["notes"], "[secret:GOOGLE_AI_PLAN_CREDENTIAL]");
        });
    }
}

#[test]
fn ultra_replacement_failure_preserves_offer_and_typed_error_without_declining() {
    use crate::services::StageError;
    with_kept_ultra(|ctx, db| {
        let mut plan = warm_plan(ctx);
        fs::remove_file(plan.directory.join("operator-data/opencode/opencode.db")).unwrap();
        assert!(matches!(
            plan.decline_rejoin(ctx, Decline::Version),
            Err(LaunchError::UltraCredential(StageError::SignIn))
        ));
        assert_eq!(plan.store.database(), db);
        assert_eq!(plan.offered.as_deref(), Some(SESSION));
        assert!(plan.decline.is_none());
        let mut probe = ProbeAnswer::new(false);
        let mut rows = Vec::new();
        let mut emit = |event: &Emitted| rows.push(event.step);
        let mut stage = |_: &str| unreachable!();
        let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
        assert!(matches!(
            OpencodeDriver.execute(plan, ctx, &mut run),
            Err(DriverError::OpencodeUltraCredential(StageError::SignIn))
        ));
        assert!(rows.is_empty());
    });
}
