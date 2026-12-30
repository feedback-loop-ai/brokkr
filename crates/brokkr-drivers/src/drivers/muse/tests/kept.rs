use super::*;
use crate::adapter_data::KEPT_SESSION_HOME;
use crate::drivers::tests::helpers::{keyed_seat_home, resume_input};

fn input(path: &std::path::Path) -> Value {
    let mut input = resume_input("work-site", "1.4.28", path.to_str().unwrap());
    input[KEPT_SESSION_HOME] = json!(keyed_seat_home(path, "kept-muse"));
    let context = &mut input["resume_context"];
    context["declared_transcript_kind"] = json!("muse-session");
    context["declared_root_session_kind"] = json!("muse-session");
    input
}

#[test]
fn muse_qualification_declines_before_passing_an_unqualified_id() {
    let (dir, _) = temp_home();
    let seat = pinned_seat();
    let root = dir.path();
    let input = input(root);
    let ctx = launch_ctx("muse", &seat, root.to_str().unwrap(), &input);
    let mut plan = stage_test_plan(&ctx, root, Vec::new());
    plan.resume_isolated = true;
    let prepare = |input: &Value, version: &str, probe| {
        let mut ctx = launch_ctx("muse", &seat, root.to_str().unwrap(), input);
        ctx.session = Some(LIVE_SESSION);
        keep::Prepared::new(&plan, &ctx, probe, Some(version.into()))
    };
    let mut changed = input.clone();
    let mut no_target = input.clone();
    no_target["resume_context"]["owned_target"] =
        json!({"provider_id":LIVE_SESSION,"persistence_locator":"","persistence_home":root});
    changed["resume_context"]["originating_harness_version"] = json!("1.4.27");
    let mut missing = input.clone();
    missing.as_object_mut().unwrap().remove(KEPT_SESSION_HOME);
    let mut undeclared = input.clone();
    undeclared["resume_context"]["declared_transcript_kind"] = json!("other");
    let mut restrictions = input.clone();
    restrictions["boundary"] = json!("namespace");
    for (input, version, token, retained) in [
        (&no_target, "1.4.28", "instance-changed", true),
        (&changed, "1.4.28", "unverified-harness", true),
        (&input, "1.4.29", "unverified-harness", true),
        (&missing, "1.4.28", "instance-changed", false),
        (&undeclared, "1.4.28", "unsupported-resume", false),
        (&restrictions, "1.4.28", "restrictions-unavailable", true),
    ] {
        let prepared = prepare(input, version, false).unwrap();
        assert_eq!(prepared.decline_token(), Some(token));
        assert_eq!(prepared.kept(), retained);
        assert!(!prepared.argv.iter().any(|arg| arg == LIVE_SESSION));
        assert_eq!(
            prepared.argv.iter().any(|arg| arg == "--session-id"),
            retained
        );
    }
    let probe = prepare(&input, "1.4.28", true).unwrap();
    assert_eq!(probe.argv, plan.argv);
    assert!(!probe.kept());
    let mut bad = input.clone();
    bad["resume_context"]["declared_root_session_kind"] = json!(false);
    assert!(matches!(
        prepare(&bad, "1.4.28", false),
        Err(Error::Declaration)
    ));
    bad[KEPT_SESSION_HOME] = json!("relative");
    assert!(matches!(prepare(&bad, "1.4.28", false), Err(Error::Target)));
    bad["resume_context"]["declared_transcript_kind"] = json!(false);
    assert!(matches!(
        prepare(&bad, "1.4.28", false),
        Err(Error::Declaration)
    ));
}

#[test]
fn muse_decline_survives_failed_cold_spawn_and_masks_before_spawn() {
    let (dir, _) = temp_home();
    let root = dir.path();
    let seat = pinned_seat();
    let input = input(root);
    let mut ctx = launch_ctx("/missing/muse", &seat, root.to_str().unwrap(), &input);
    ctx.session = Some(LIVE_SESSION);
    let plan = stage_test_plan(&ctx, root, Vec::new());
    let prepared = keep::Prepared::new(&plan, &ctx, false, Some("1.4.28".into())).unwrap();
    let login = plan.lock().unwrap();
    let mut rows = Vec::new();
    let mut emit = |event: &Emitted| rows.push(event.row.clone());
    let mut probe = ProbeAnswer::new(false);
    let mut stage = |_: &str| unreachable!();
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    let bindings = [binding("TOKEN", "restrictions-unavailable")];
    assert!(matches!(
        prepared.run(&mut run, &bindings, login.as_fd()),
        Err(Error::MaskedAddress)
    ));
    assert!(matches!(
        prepared.run(&mut run, &[], login.as_fd()),
        Err(Error::Spawn(_))
    ));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["resume_refusal"], "restrictions-unavailable");
    drop(login);
    let mut invalid = input.clone();
    invalid[KEPT_SESSION_HOME] = json!("relative");
    let bad = launch_ctx("muse", &seat, root.to_str().unwrap(), &invalid);
    let error = with_driver_run(|run| execute_with(&plan, &bad, run, &mut || plan.lock()));
    assert!(
        matches!(error, Err(DriverError::MaskedMuse(text)) if text == Error::Target.to_string())
    );
}

#[test]
fn muse_declined_launch_precedes_completion_with_or_without_a_store() {
    let (dir, _) = temp_home();
    let root = dir.path();
    let fake = stage_muse_fixture(root);
    let seat = pinned_seat();
    for kept in [false, true] {
        let mut input = input(root);
        if !kept {
            input.as_object_mut().unwrap().remove(KEPT_SESSION_HOME);
        }
        let mut ctx = launch_ctx(
            fake.to_str().unwrap(),
            &seat,
            root.to_str().unwrap(),
            &input,
        );
        ctx.session = Some(LIVE_SESSION);
        let plan = stage_test_plan(&ctx, root, vec![gate::Grant::parse("ls").unwrap()]);
        let prepared = keep::Prepared::new(&plan, &ctx, false, Some("1.4.28".into())).unwrap();
        assert_eq!(prepared.kept(), kept);
        if kept {
            let id = prepared.argv.last().unwrap();
            for name in [
                "fake-muse",
                "stream.ndjson",
                "session.jsonl",
                "export.json",
                "decisions.jsonl",
            ] {
                let path = root.join(name);
                let bytes = fs::read_to_string(&path)
                    .unwrap()
                    .replace(UPDATED_SESSION, id);
                fs::write(path, bytes).unwrap();
            }
        }
        let login = plan.lock().unwrap();
        let mut steps = Vec::new();
        let mut emit = |event: &Emitted| steps.push(event.step);
        let mut probe = ProbeAnswer::new(false);
        let mut stage = |_: &str| unreachable!();
        let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
        prepared.run(&mut run, &[], login.as_fd()).unwrap();
        assert_eq!(steps.first(), Some(&Step::HarnessStarted));
        assert_eq!(steps.last(), Some(&Step::TurnCompleted));
        assert_eq!(
            steps
                .iter()
                .filter(|step| **step == Step::HarnessStarted)
                .count(),
            1
        );
    }
}

fn audited_cold(plan: &Plan, ctx: &LaunchContext<'_>) -> (Value, String) {
    let prepared = keep::Prepared::new(plan, ctx, false, Some("1.4.28".into())).unwrap();
    let id = prepared.argv.last().unwrap().to_owned();
    let session = id.parse().unwrap();
    let data = std::path::Path::new(&prepared.env["XDG_DATA_HOME"]);
    let path = data.join(format!("muse/sessions/2026/12/13/{id}/session.jsonl"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let doc: Value =
        serde_json::from_str(&first_export().to_string().replace(LIVE_SESSION, &id)).unwrap();
    let log: String = doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| format!("{}\n", event["envelope"]))
        .collect();
    fs::write(&path, &log).unwrap();
    let stream = recording("live-08-l2-cold.ndjson").replace(LIVE_SESSION, &id);
    let mut fold = Fold::default();
    fold.stream_responses = stream_response_ids(&stream);
    let export = proof::verify_export(&mut doc.to_string().as_bytes(), session, PIN, 1).unwrap();
    let mut invocation =
        crate::drivers::success_invocation(Default::default(), String::new(), None);
    let mut rows = Vec::new();
    let mut emit = |event: &Emitted| rows.push(event.row.clone());
    let day = path.parent().unwrap().parent().unwrap();
    let bad_day = day.with_file_name("1");
    fs::rename(day, &bad_day).unwrap();
    assert!(matches!(
        proof::audit(&prepared, session, &fold, &export),
        Err(Error::SessionLog)
    ));
    fs::rename(bad_day, day).unwrap();
    let audit = || proof::audit(&prepared, session, &fold, &export).unwrap();
    assert!(matches!(
        prepared.check_session(Uuid::nil()),
        Err(Error::Session)
    ));
    for secret in [&id, "harness-started"] {
        let bindings = [binding("TOKEN", secret)];
        assert!(matches!(
            prepared.publish(session, audit(), &mut invocation, &bindings, &mut emit),
            Err(Error::MaskedAddress)
        ));
    }
    prepared
        .publish(session, audit(), &mut invocation, &[], &mut emit)
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["root_session"]["id"], id);
    (rows.remove(0), log)
}

#[test]
fn muse_kept_store_checks_the_address_directory_and_log_before_rejoin() {
    let (dir, _) = temp_home();
    let root = dir.path();
    let seat = pinned_seat();
    let mut input = input(root);
    let ctx = launch_ctx("muse", &seat, root.to_str().unwrap(), &input);
    let mut plan = stage_test_plan(&ctx, root, Vec::new());
    plan.resume_isolated = true;
    let (cold, log) = audited_cold(&plan, &ctx);
    let id = cold["root_session"]["id"].as_str().unwrap();
    let address = &cold["transcript"];
    let path = std::path::Path::new(address["home"].as_str().unwrap())
        .join(address["locator"].as_str().unwrap());
    input["resume_context"]["owned_target"] = json!({
        "provider_id": id, "persistence_locator": address["locator"], "persistence_home": address["home"],
    });
    let prepare = |input: &Value, plan: &Plan| {
        let mut ctx = launch_ctx("muse", &seat, root.to_str().unwrap(), input);
        ctx.session = Some(id);
        keep::Prepared::new(plan, &ctx, false, Some("1.4.28".into()))
            .unwrap()
            .decline_token()
    };
    assert_eq!(prepare(&input, &plan), None);
    check_receipt(address, || prepare(&input, &plan));
    let mut positional = input.clone();
    positional["resume_context"]["owned_target"] = json!([id, address["locator"], address["home"]]);
    assert_eq!(prepare(&positional, &plan), Some("instance-changed"));
    let mut ctx = launch_ctx("muse", &seat, root.to_str().unwrap(), &input);
    ctx.session = Some(id);
    check_boxed_receipt(&mut plan, &ctx, address);
    let warm = keep::Prepared::new(&plan, &ctx, false, Some("1.4.28".into())).unwrap();
    assert_eq!(warm.argv.last().unwrap(), id);
    let fold = Fold::default();
    let export = proof::SessionLog::default();
    fs::write(&path, "replaced").unwrap();
    assert!(matches!(
        proof::audit(&warm, id.parse().unwrap(), &fold, &export),
        Err(Error::Continuity)
    ));
    drop(warm);
    let mut foreign = input.clone();
    foreign["resume_context"]["owned_target"]["provider_id"] = json!(LIVE_SESSION);
    assert_eq!(prepare(&foreign, &plan), Some("instance-changed"));
    foreign["resume_context"]["owned_target"]["provider_id"] = json!(id);
    foreign["resume_context"]["owned_target"]["persistence_locator"] =
        json!(address["locator"].as_str().unwrap().replace("2026", "2025"));
    assert_eq!(prepare(&foreign, &plan), Some("instance-changed"));
    for bytes in ["", "changed", &log[..log.len() - 1]] {
        fs::write(&path, bytes).unwrap();
        assert_eq!(prepare(&input, &plan), Some("instance-changed"));
    }
    fs::write(&path, "x".repeat(log.len())).unwrap();
    assert_eq!(prepare(&input, &plan), Some("instance-changed"));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(prepare(&input, &plan), Some("instance-changed"));
    fs::remove_dir(&path).unwrap();
    fs::write(&path, log).unwrap();
    plan.workdir = root.join("different");
    assert_eq!(prepare(&input, &plan), Some("instance-changed"));
}

fn check_boxed_receipt(plan: &mut Plan, ctx: &LaunchContext<'_>, address: &Value) {
    let id = ctx.session.unwrap();
    let home = address["home"].as_str().unwrap();
    let path = std::path::Path::new(home).join(".brokkr-receipt.json");
    let saved = fs::read(&path).unwrap();
    let mut receipt: Value = serde_json::from_slice(&saved).unwrap();
    let cold = |plan: &Plan, case: &str| {
        let replacement = keep::Prepared::new(plan, ctx, false, Some("1.4.28".into())).unwrap();
        assert_eq!(
            replacement.decline_token(),
            Some("instance-changed"),
            "{case}"
        );
        assert!(replacement.prior().is_none());
        assert_ne!(replacement.stored_id().unwrap().to_string(), id);
        assert_ne!(replacement.env["XDG_DATA_HOME"], home);
    };
    plan.server = Some(msp::Server::new("brokkr".into(), vec![], "work"));
    cold(plan, "boxed plan with unboxed receipt");
    let visit = msp::tests::projection(|_| {}).unwrap().visit(None);
    receipt["boxed"] = json!(visit);
    fs::write(&path, receipt.to_string()).unwrap();
    let warm = keep::Prepared::new(plan, ctx, false, Some("1.4.28".into())).unwrap();
    assert_eq!(warm.decline_token(), None);
    assert_eq!(warm.stored_id().unwrap().to_string(), id);
    drop(warm);
    let server = plan.server.take();
    cold(plan, "unboxed plan with boxed receipt");
    plan.server = server;
    for positional in [
        json!(["", "", "first_appearance"]),
        json!([visit.turn_id, visit.history, "first_appearance"]),
    ] {
        receipt["boxed"] = positional;
        fs::write(&path, receipt.to_string()).unwrap();
        cold(plan, "positional visit");
    }
    for (key, value) in [
        ("turn_id", ""),
        ("turn_id", "invalid"),
        ("turn_id", &visit.turn_id.to_uppercase()),
        ("turn_id", "01a2be0b-2739-4a90-8ff9-40aa68ef1a90"),
        ("turn_id", "01a2be0b-2739-7a90-0ff9-40aa68ef1a90"),
        ("history", ""),
        ("history", &"G".repeat(64)),
        ("history", &visit.history.to_uppercase()),
        ("history_format", ""),
        ("extra", "unknown"),
    ] {
        receipt["boxed"] = json!(visit);
        receipt["boxed"][key] = json!(value);
        fs::write(&path, receipt.to_string()).unwrap();
        cold(plan, key);
    }
    receipt["boxed"] = json!(visit);
    receipt["boxed"]["history_format"] = json!({"first_appearance":null});
    fs::write(&path, receipt.to_string()).unwrap();
    cold(plan, "non-string history format");
    receipt["boxed"] = json!(visit);
    let format = receipt["boxed"]
        .as_object_mut()
        .unwrap()
        .remove("history_format");
    assert_eq!(format, Some(json!("first_appearance")));
    fs::write(&path, receipt.to_string()).unwrap();
    cold(plan, "unmarked history");
    plan.server = None;
    fs::write(path, saved).unwrap();
}

fn check_receipt(address: &Value, prepare: impl Fn() -> Option<&'static str>) {
    let receipt =
        std::path::Path::new(address["home"].as_str().unwrap()).join(".brokkr-receipt.json");
    let saved = fs::read_to_string(&receipt).unwrap();
    let mut padded = saved.clone();
    padded.extend(std::iter::repeat_n(' ', 64 * 1024 - saved.len()));
    fs::write(&receipt, &padded).unwrap();
    assert_eq!(prepare(), None);
    padded.push(' ');
    fs::write(&receipt, padded).unwrap();
    assert_eq!(prepare(), Some("instance-changed"), "oversized receipt");

    let fields: Value = serde_json::from_str(&saved).unwrap();
    let array = json!([
        fields["locator"],
        fields["workdir"],
        fields["bytes"],
        fields["log_digest"],
        fields["export"],
        fields["terminal"],
        fields["turns"],
        fields["model"],
        fields["creation_model"]
    ]);
    fs::write(&receipt, array.to_string()).unwrap();
    assert_eq!(prepare(), Some("instance-changed"), "positional receipt");
    for (field, array) in [
        (
            "export",
            json!([
                fields["export"]["events"],
                fields["export"]["digest"],
                fields["export"]["gaps"]
            ]),
        ),
        (
            "terminal",
            json!([fields["terminal"]["id"], fields["terminal"]["sequence"]]),
        ),
    ] {
        let mut positional = fields.clone();
        positional[field] = array;
        fs::write(&receipt, positional.to_string()).unwrap();
        assert_eq!(prepare(), Some("instance-changed"), "{field}");
    }
    fs::write(&receipt, saved).unwrap();
}
