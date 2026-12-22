//! Revision 3 regression tests closing remaining security and correctness
//! residuals for digest-bound, single-use operator approvals (decision 0147).

use super::*;

fn assert_handoff_drift(
    db: &Path,
    run_id: &str,
    expected_head: &str,
    expected_tree: &str,
    reason_needle: &str,
) {
    let events = Store::open(db).unwrap().load(run_id).unwrap();
    let indet = last_event(&events, EventType::EffectIndeterminate);
    assert!(indet.payload["reason"]
        .as_str()
        .unwrap()
        .contains(reason_needle));
    let problem: ApprovalGateProblemEvidence =
        serde_json::from_value(indet.payload["approval_gate_problem"].clone()).unwrap();
    assert_eq!(problem.code, ApprovalGateProblemCode::HandoffCandidateDrift);
    assert_eq!(problem.verified_commit.as_deref(), Some(expected_head));
    assert_eq!(problem.verified_tree.as_deref(), Some(expected_tree));
    assert_eq!(problem.observed_commit, None);
    assert_eq!(problem.observed_tree, None);
}

#[test]
fn engine_enforces_pinned_manifest_approval_gates_after_bundle_mutation() {
    own_home!();
    let (dir, repo, marker) = ship_fixture();

    let mut plain = compile_bundle(&dir.path().join("plain"), &marker, None, false).unwrap();
    let gated = compile_bundle(
        &dir.path().join("gated"),
        &marker,
        Some(ship_gate(2)),
        false,
    )
    .unwrap();
    plain.manifest["approvals"] = gated.manifest["approvals"].clone();

    let db = dir.path().join("forge.db");
    let mut engine = start_run(&db, plain, "manifest gate boundary", &repo);
    engine
        .bundle
        .manifest
        .as_object_mut()
        .unwrap()
        .remove("approvals");
    let end = engine.drive().unwrap();
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    assert!(
        !marker.exists(),
        "Engine must enforce pinned manifest approval gates across the boundary"
    );

    let events = Store::open(&db).unwrap().load(&engine.run_id).unwrap();
    let park = events.last().unwrap();
    assert_eq!(park.event_type, EventType::RunParked);
    assert_eq!(
        park.payload["evidence"]["approval_gate"]["required_approvals"],
        json!(2)
    );
    let scope = &park.payload["evidence"]["approval_gate"]["scope"];
    assert_eq!(
        scope["bundle_digest"],
        brokkr_core::canonical::sha256_hex(&events[0].payload["manifest"])
    );
    assert_eq!(
        scope["policy_digest"],
        events[0].payload["manifest"]["approvals"]["policy_digest"]
    );
}

#[test]
fn handoff_reverification_refuses_dirty_worktree_and_no_commit_and_recovers() {
    own_home!();
    let (dir, repo, (head_a, tree_a)) = candidate_fixture();
    let default_branch = String::from_utf8(git::run(&repo, &["symbolic-ref", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    let (marker, bundle, db, run_id) =
        park_ship_case(dir.path(), &repo, "handoff dirty and no-commit");

    let drive_drift = |id: &str, at: &str, needle: &str, mutate: fn(&Path)| {
        approve_and_retry(&db, &run_id, id, needle, None, at);
        let mut eng = resume_run(&db, bundle.clone(), &run_id, &repo);
        let end = eng.drive_with_before_handoff(mutate).unwrap();
        assert_eq!(end.state.run.status(), Status::AwaitingOperator);
        assert!(!marker.exists());
        assert_handoff_drift(&db, &run_id, &head_a, &tree_a, needle);
    };

    // (a) Dirty tracked edit between consumption and handoff -> refuses launch.
    drive_drift("g-dirty", "2026-12-08T10:00:00Z", "dirty worktree", |r| {
        fs::write(r.join("app.txt"), "uncommitted dirty edit\n").unwrap();
    });

    // (b) Restore clean checkout at A, then trigger NoCommit at handoff.
    fs::write(repo.join("app.txt"), "v1\n").unwrap();
    drive_drift("g-nc", "2026-12-08T10:01:00Z", "no git commit", |r| {
        assert!(git::run(r, &["symbolic-ref", "HEAD", "refs/heads/unborn"])
            .status
            .success());
    });

    // (c) Recovery flow: restore branch, commit B, park on B, approve B, ship B.
    assert!(git::run(&repo, &["symbolic-ref", "HEAD", &default_branch])
        .status
        .success());
    let (head_b, tree_b) = commit_file(&repo, "app.txt", "v2\n", "commit B");
    let mut store = Store::open(&db).unwrap();
    operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "alice",
        "park B",
    )
    .unwrap();
    drop(store);
    let mut park_b = resume_run(&db, bundle.clone(), &run_id, &repo);
    assert_parks(&mut park_b);

    approve_and_retry(
        &db,
        &run_id,
        "g-b",
        "approve B",
        Some((&head_b, &tree_b)),
        "2026-12-08T10:02:00Z",
    );
    let mut final_run = resume_run(&db, bundle, &run_id, &repo);
    assert_completes(&mut final_run);
    assert!(marker.exists());
}

fn compile_verify_loop_bundle(dir: &Path, repo: &Path, verify_log: &Path) -> Bundle {
    let bundle_dir = dir.join("bundle");
    fs::create_dir_all(&bundle_dir).unwrap();
    let review_flag = dir.join("reviewed-once");

    let verify_before = format!(
        "git -C '{}' rev-parse HEAD >> '{}'",
        repo.display(),
        verify_log.display()
    );
    let verify_drv = crate::office::answering(&verify_before, "pass");
    let review_script = format!(
        r#"read -r hello
printf '%s\n' '{{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"test","version":"1","supports":[]}}'
read -r start
effect_id=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
attempt_id=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
if [ ! -f '{flag}' ]; then touch '{flag}'; word=revise; else word=clean; fi
printf '{{"proto":"forge-driver/v1","msg_id":"accepted","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}}\n' "$effect_id" "$attempt_id"
printf '{{"proto":"forge-driver/v1","msg_id":"result","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"%s"}},"error":null}}\n' "$effect_id" "$attempt_id" "$word"
read -r done
"#,
        flag = review_flag.display()
    );
    let review_drv = ["sh".to_string(), "-c".to_string(), review_script];
    let impl_before = format!(
        "printf 'v2\\n' > '{repo}/app.txt' && git -C '{repo}' add app.txt && git -C '{repo}' -c user.name=Test -c user.email=test@example.com -c commit.gpgsign=false commit -q -m 'commit B'",
        repo = repo.display()
    );
    let impl_drv = crate::office::answering(&impl_before, "done");
    let verify_refs: Vec<&str> = verify_drv.iter().map(String::as_str).collect();
    let review_refs: Vec<&str> = review_drv.iter().map(String::as_str).collect();
    let impl_refs: Vec<&str> = impl_drv.iter().map(String::as_str).collect();
    crate::office::hire(&bundle_dir, "verify-office", &verify_refs, None);
    crate::office::hire(&bundle_dir, "review-office", &review_refs, None);
    crate::office::hire(&bundle_dir, "impl-office", &impl_refs, None);

    let policy = json!({
        "schema": "forge.phase-machine/v1",
        "phases": ["verify", "review", "implement", "done"],
        "initial": "verify",
        "terminal": ["done"],
        "shippable_from": ["review"],
        "rules": [
            {"id": "v-rev", "from": "verify", "result": "pass", "next": "review", "severity": "normal", "reason": "ok"},
            {"id": "r-revise", "from": "review", "result": "revise", "next": "implement", "severity": "normal", "reason": "needs changes"},
            {"id": "r-clean", "from": "review", "result": "clean", "next": "done", "severity": "normal", "reason": "clean"},
            {"id": "i-ver", "from": "implement", "result": "done", "next": "verify", "severity": "normal", "reason": "re-verify"}
        ]
    });
    fs::write(
        bundle_dir.join("policy.json"),
        serde_json::to_string_pretty(&policy).unwrap(),
    )
    .unwrap();
    let bundle_doc = json!({
        "name": "verify-gated-loop",
        "policy": "policy.json",
        "protected_phase": "review",
        "approvals": {
            "verify": {
                "action": "gate-clearance",
                "risk_tier": "medium",
                "required_approvals": 1
            }
        },
        "seats": {
            "verify": {"results": ["pass"], "agent": "verify-office"},
            "review": {"results": ["revise", "clean"], "agent": "review-office"},
            "implement": {"results": ["done"], "agent": "impl-office"}
        }
    });
    fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string_pretty(&bundle_doc).unwrap(),
    )
    .unwrap();
    Bundle::compile_with(
        &bundle_dir,
        &bundle_dir.join("agents"),
        &bundle_dir.join("adapters"),
    )
    .unwrap()
}

#[test]
fn gating_verify_phase_succeeds_across_verify_review_implement_verify_loop() {
    own_home!();
    let (dir, repo, (head_a, tree_a)) = candidate_fixture();
    let verify_log = dir.path().join("verify.log");
    let bundle = compile_verify_loop_bundle(dir.path(), &repo, &verify_log);

    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, bundle.clone(), "verify gate loop", &repo);
    approve_and_retry(
        &db,
        &run_id,
        "g-ver-a",
        "verify A",
        Some((&head_a, &tree_a)),
        "2026-12-08T10:00:00Z",
    );

    let mut leg2 = resume_run(&db, bundle.clone(), &run_id, &repo);
    let end2 = leg2.drive().unwrap();
    assert_eq!(end2.state.run.status(), Status::AwaitingOperator);
    assert_eq!(end2.state.phase.as_deref(), Some("verify"));

    let head_b = String::from_utf8(git::run(&repo, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    let tree_b = String::from_utf8(git::run(&repo, &["rev-parse", "HEAD^{tree}"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    assert_ne!(head_b, head_a);

    let events2 = Store::open(&db).unwrap().load(&run_id).unwrap();
    let last_park = events2.last().unwrap();
    assert_eq!(last_park.event_type, EventType::RunParked);
    assert!(last_park.payload["evidence"]
        .get("approval_gate_problem")
        .is_none());
    assert_eq!(
        last_park.payload["evidence"]["approval_gate"]["scope"]["candidate_commit"],
        json!(head_b)
    );
    assert_eq!(
        last_park.payload["evidence"]["approval_gate"]["scope"]["candidate_tree"],
        json!(tree_b)
    );

    approve_and_retry(
        &db,
        &run_id,
        "g-ver-b",
        "verify B",
        Some((&head_b, &tree_b)),
        "2026-12-08T10:01:00Z",
    );
    let mut leg3 = resume_run(&db, bundle, &run_id, &repo);
    assert_eq!(leg3.drive().unwrap().state.run.status(), Status::Completed);
    let logged = fs::read_to_string(&verify_log).unwrap();
    let heads: Vec<&str> = logged.lines().collect();
    assert_eq!(heads, vec![head_a.as_str(), head_b.as_str()]);
}

fn write_long_stage_fixtures(
    root: &Path,
) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let recipes = root.join("recipes");
    let agents = root.join("agents");
    let adapters = root.join("adapters");
    let build_drv = crate::office::answering("", "pass");
    let build_refs: Vec<&str> = build_drv.iter().map(String::as_str).collect();
    crate::office::hire(root, "stage-office", &build_refs, None);

    write_stage_recipe(
        &recipes,
        "prep-stage",
        json!({
            "schema": "forge.phase-machine/v1",
            "phases": ["work", "review", "done"],
            "initial": "work",
            "terminal": ["done"],
            "shippable_from": ["review"],
            "rules": [
                {"id": "w-r", "from": "work", "result": "pass", "next": "review", "severity": "normal", "reason": "ok"},
                {"id": "r-d", "from": "review", "result": "pass", "next": "done", "severity": "normal", "reason": "ok"}
            ]
        }),
        json!({
            "work": {"results": ["pass"], "agent": "stage-office"},
            "review": {"results": ["pass"], "agent": "stage-office"}
        }),
        None,
    );
    write_stage_recipe(
        &recipes,
        "gated-stage",
        json!({
            "schema": "forge.phase-machine/v1",
            "phases": ["prep", "review", "ship", "done"],
            "initial": "prep",
            "terminal": ["done"],
            "shippable_from": ["ship"],
            "rules": [
                {"id": "p-r", "from": "prep", "result": "pass", "next": "review", "severity": "normal", "reason": "ok"},
                {"id": "r-s", "from": "review", "result": "pass", "next": "ship", "severity": "normal", "reason": "ok"},
                {"id": "s-d", "from": "ship", "result": "pass", "next": "done", "severity": "normal", "reason": "ok"}
            ]
        }),
        json!({
            "prep": {"results": ["pass"], "agent": "stage-office"},
            "review": {"results": ["pass"], "agent": "stage-office"},
            "ship": {"results": ["pass"], "agent": "stage-office"}
        }),
        Some(ship_gate(1)),
    );
    (recipes, agents, adapters)
}

#[test]
fn flattened_chain_and_standalone_refuse_overlong_approval_phase_name_at_compile_time() {
    let dir = tempfile::tempdir().unwrap();
    let (recipes, agents, adapters) = write_long_stage_fixtures(dir.path());

    let too_long_id = "s".repeat(123);
    let expected_flat = format!("{too_long_id}__ship");
    assert_eq!(expected_flat.len(), 129);
    let bad_chain = write_chain_recipe(
        &recipes,
        "too-long-chain",
        json!([{"id": "prep", "recipe": "prep-stage"}, {"id": too_long_id, "recipe": "gated-stage"}]),
    );
    let err = Bundle::compile_with(&bad_chain, &agents, &adapters).unwrap_err();
    assert!(matches!(
        err,
        CompileError::Approval(ApprovalCompileError::PhaseNameTooLong { ref phase, max_bytes: 128 })
            if phase == &expected_flat
    ));

    let exact_id = "s".repeat(122);
    let exact_flat = format!("{exact_id}__ship");
    assert_eq!(exact_flat.len(), 128);
    let ok_chain = write_chain_recipe(
        &recipes,
        "exact-chain",
        json!([{"id": "prep", "recipe": "prep-stage"}, {"id": exact_id, "recipe": "gated-stage"}]),
    );
    let compiled = Bundle::compile_with(&ok_chain, &agents, &adapters).unwrap();
    assert!(manifest_approvals(&compiled.manifest)
        .unwrap()
        .unwrap()
        .gates
        .contains_key(&exact_flat));

    let long_phase = "p".repeat(129);
    let mut seats = serde_json::Map::new();
    seats.insert(
        "work".into(),
        json!({"results": ["pass"], "agent": "stage-office"}),
    );
    seats.insert(
        long_phase.clone(),
        json!({"results": ["pass"], "agent": "stage-office"}),
    );
    let mut approvals = serde_json::Map::new();
    approvals.insert(
        long_phase.clone(),
        json!({"action": "ship", "risk_tier": "high", "required_approvals": 1}),
    );
    write_stage_recipe(
        &recipes,
        "standalone-long",
        json!({
            "schema": "forge.phase-machine/v1",
            "phases": ["work", long_phase, "done"],
            "initial": "work",
            "terminal": ["done"],
            "shippable_from": [long_phase],
            "rules": [
                {"id": "w-p", "from": "work", "result": "pass", "next": long_phase, "severity": "normal", "reason": "ok"},
                {"id": "p-d", "from": long_phase, "result": "pass", "next": "done", "severity": "normal", "reason": "ok"}
            ]
        }),
        Value::Object(seats),
        Some(Value::Object(approvals)),
    );
    let standalone_dir = recipes.join("standalone-long");
    let mut doc: Value =
        serde_json::from_str(&fs::read_to_string(standalone_dir.join("bundle.json")).unwrap())
            .unwrap();
    doc["protected_phase"] = Value::String(long_phase.clone());
    fs::write(
        standalone_dir.join("bundle.json"),
        serde_json::to_string_pretty(&doc).unwrap(),
    )
    .unwrap();
    let standalone_err = Bundle::compile_with(&standalone_dir, &agents, &adapters).unwrap_err();
    assert!(matches!(
        standalone_err,
        CompileError::Approval(ApprovalCompileError::PhaseNameTooLong { ref phase, max_bytes: 128 })
            if phase == &long_phase
    ));
}

fn assert_revoke_stale_mismatch(
    store: &mut Store,
    run_id: &str,
    ask: RejectAsk<'_>,
    expected_field: &str,
    expected_asserted: &str,
    expected_current: &str,
) {
    let err = operator_reject(store, run_id, &ask).unwrap_err();
    assert!(matches!(
        err,
        EngineError::ApprovalRefused(ApprovalOpRefusal::AssertedDigestMismatch {
            field,
            ref asserted,
            ref current,
        }) if field == expected_field && asserted == expected_asserted && current == expected_current
    ));
}

#[test]
fn reject_by_approval_id_with_commit_or_tree_refuses_when_current_candidate_moved() {
    own_home!();
    let (dir, repo, (head_a, tree_a)) = candidate_fixture();
    let marker = dir.path().join("ship.ran");
    let bundle = ship_bundle(dir.path(), &marker, 2, false);

    let db = dir.path().join("forge.db");
    let mut engine = start_run(&db, bundle.clone(), "reject stale candidate", &repo);
    let run_id = engine.run_id.clone();

    {
        let mut store = Store::open(&db).unwrap();
        let ask = ask_approve(
            "alice",
            "early",
            Some("g-early"),
            Some(&head_a),
            Some(&tree_a),
            None,
            None,
        );
        operator_approve(&mut store, &run_id, &ask, "2026-12-08T09:59:00Z").unwrap();
        let revoke = RejectAsk {
            expected_commit: Some(&head_a),
            expected_tree: Some(&tree_a),
            ..revoke_ask("g-early", "revoke before park")
        };
        operator_reject(&mut store, &run_id, &revoke).unwrap();
    }

    assert_parks(&mut engine);
    let (head_b, tree_b) = commit_file(&repo, "app.txt", "v2\n", "commit B");
    assert_ne!(head_b, head_a);
    approve_and_retry(
        &db,
        &run_id,
        "G",
        "approve A",
        Some((&head_a, &tree_a)),
        "2026-12-08T10:00:00Z",
    );

    let mut resumed = resume_run(&db, bundle, &run_id, &repo);
    assert_parks(&mut resumed);

    let mut store = Store::open(&db).unwrap();
    assert_revoke_stale_mismatch(
        &mut store,
        &run_id,
        RejectAsk {
            expected_commit: Some(&head_a),
            ..revoke_ask("G", "stale commit")
        },
        "commit",
        &head_a,
        &head_b,
    );
    assert_revoke_stale_mismatch(
        &mut store,
        &run_id,
        RejectAsk {
            expected_tree: Some(&tree_a),
            ..revoke_ask("G", "stale tree")
        },
        "tree",
        &tree_a,
        &tree_b,
    );

    let gid = ApprovalId::new("G").unwrap();
    let before = ApprovalLedger::fold_events(&store.load(&run_id).unwrap()).unwrap();
    assert!(matches!(
        before.get(&gid).unwrap().lifecycle,
        EntryLifecycle::Granted
    ));
    operator_reject(&mut store, &run_id, &revoke_ask("G", "revoke stale grant")).unwrap();
    let after = ApprovalLedger::fold_events(&store.load(&run_id).unwrap()).unwrap();
    assert!(matches!(
        after.get(&gid).unwrap().lifecycle,
        EntryLifecycle::Revoked { .. }
    ));
}

fn assert_grants_unconsumed(db: &Path, run_id: &str, ids: [&str; 2]) {
    let events = Store::open(db).unwrap().load(run_id).unwrap();
    let consumes = events
        .iter()
        .filter(|ev| {
            matches!(
                brokkr_core::approval::read_event(ev),
                Some(Ok(ApprovalRecord::Consume(_)))
            )
        })
        .count();
    assert_eq!(consumes, 0);
    let ledger = ApprovalLedger::fold_events(&events).unwrap();
    for id in ids {
        assert!(matches!(
            ledger.get(&ApprovalId::new(id).unwrap()).unwrap().lifecycle,
            EntryLifecycle::Granted
        ));
    }
}

#[test]
fn quorum_consumption_second_row_fault_rolls_back_first_row_atomically() {
    own_home!();
    let fx = setup_two_grant_retry("second row fault rollback", ["q1", "q2"]);
    let conn = rusqlite::Connection::open(&fx.db).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER poison_second_consume BEFORE INSERT ON events
         WHEN json_extract(NEW.envelope, '$.payload.args.kind') = 'consume'
          AND json_extract(NEW.envelope, '$.payload.args.approval_id') = 'q2'
         BEGIN SELECT RAISE(ABORT, 'second consume row faulted'); END;",
    )
    .unwrap();

    let mut faulted = Engine::resume(
        Store::open(&fx.db).unwrap(),
        fx.bundle.clone(),
        &fx.run_id,
        Some(fx.repo.clone()),
    )
    .unwrap();
    let err = faulted.drive().unwrap_err();
    assert!(matches!(
        err,
        EngineError::Store(brokkr_store::StoreError::Sqlite(_))
    ));
    assert!(!fx.marker.exists());
    assert_grants_unconsumed(&fx.db, &fx.run_id, ["q1", "q2"]);

    conn.execute_batch("DROP TRIGGER poison_second_consume")
        .unwrap();
    drop(conn);
    let mut recovered = Engine::resume(
        Store::open(&fx.db).unwrap(),
        fx.bundle,
        &fx.run_id,
        Some(fx.repo),
    )
    .unwrap();
    assert_eq!(
        recovered.drive().unwrap().state.run.status(),
        Status::Completed
    );
    assert!(fx.marker.exists());
}

#[test]
fn quorum_consumption_contention_consumes_neither_grant_and_returns_contended() {
    own_home!();
    let fx = setup_two_grant_retry("quorum contention", ["c1", "c2"]);
    let holder: std::sync::Arc<std::sync::Mutex<Option<rusqlite::Connection>>> =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    let holder_hook = std::sync::Arc::clone(&holder);
    let db_hook = fx.db.clone();
    let mut short_store = Store::open(&fx.db).unwrap();
    short_store
        .set_patience(std::time::Duration::from_millis(1))
        .unwrap();
    let mut contended = Engine::resume(short_store, fx.bundle, &fx.run_id, Some(fx.repo)).unwrap();
    let err = contended
        .drive_with_before_consume(move || {
            let conn = rusqlite::Connection::open(&db_hook).unwrap();
            conn.execute_batch("BEGIN IMMEDIATE").unwrap();
            *holder_hook.lock().unwrap() = Some(conn);
        })
        .unwrap_err();
    if let Some(conn) = holder.lock().unwrap().take() {
        let _ = conn.execute_batch("ROLLBACK");
    }

    assert!(matches!(
        err,
        EngineError::Store(brokkr_store::StoreError::Contended { .. })
    ));
    assert!(!fx.marker.exists());
    assert_grants_unconsumed(&fx.db, &fx.run_id, ["c1", "c2"]);
}
