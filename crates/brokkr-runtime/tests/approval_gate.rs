//! Integration tests for opt-in bundle approval gates, runtime enforcement,
//! and fenced operator approve/reject commands (decision 0147, #1608).

#[path = "../../../tests/support/approval_policy.rs"]
mod approval_policy;

#[path = "support/cooldown_host.rs"]
mod cooldown_host;

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use brokkr_core::approval::{
    manifest_approvals, policy_digest_from_manifest, ApprovalAction, ApprovalConsumption,
    ApprovalGateProblemCode, ApprovalGateProblemEvidence, ApprovalId, ApprovalLedger,
    ApprovalRecord, ApprovalRefusal, ApprovalScope, EntryLifecycle, RiskTier, APPROVAL_COMMAND,
};
use brokkr_core::fold::{OperatorCommand, Run, Status};
use brokkr_core::EventType;
use brokkr_runtime::{
    operator_approve, operator_command, operator_reject, ApprovalCompileError, ApprovalOpRefusal,
    ApproveAsk, Bundle, CompileError, Engine, EngineError, RejectAsk,
};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::git;
use crate::in_own_home::own_home;

fn commit_file(repo: &Path, name: &str, body: &str, msg: &str) -> (String, String) {
    fs::write(repo.join(name), body).unwrap();
    assert!(git::run(repo, &["add", name]).status.success());
    let commit = git::run(
        repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    );
    assert!(
        commit.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&commit.stderr)
    );
    let head = String::from_utf8(git::run(repo, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    let tree = String::from_utf8(git::run(repo, &["rev-parse", "HEAD^{tree}"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    (head, tree)
}

fn write_bundle(
    dir: &Path,
    marker: &Path,
    approvals: Option<Value>,
    with_verify: bool,
) -> (std::path::PathBuf, std::path::PathBuf) {
    fs::create_dir_all(dir).unwrap();
    let agents_root = dir.join("agents");
    let adapters_root = dir.join("adapters");
    let lib_root = dir;
    let pass_drv = crate::office::answering("", "pass");
    let clean_drv = crate::office::answering("", "clean");
    let ship_before = format!("echo shipped >> '{}'", marker.display());
    let ship_drv = crate::office::answering(&ship_before, "shipped");
    let pass_refs: Vec<&str> = pass_drv.iter().map(String::as_str).collect();
    let clean_refs: Vec<&str> = clean_drv.iter().map(String::as_str).collect();
    let ship_refs: Vec<&str> = ship_drv.iter().map(String::as_str).collect();
    crate::office::hire(lib_root, "pass-office", &pass_refs, None);
    crate::office::hire(lib_root, "clean-office", &clean_refs, None);
    crate::office::hire(lib_root, "ship-office", &ship_refs, None);

    let first = if with_verify { "verify" } else { "implement" };
    let seats = json!({
        first: {"results": ["pass"], "agent": "pass-office"},
        "review": {"results": ["clean"], "agent": "clean-office"},
        "ship": {"results": ["shipped"], "agent": "ship-office"}
    });
    fs::write(
        dir.join("policy.json"),
        serde_json::to_string_pretty(&approval_policy::approval_policy(first, "pass")).unwrap(),
    )
    .unwrap();
    let mut bundle_doc = json!({
        "name": "approval-test",
        "policy": "policy.json",
        "protected_phase": "review",
        "seats": seats
    });
    if let Some(app) = approvals {
        bundle_doc["approvals"] = app;
    }
    fs::write(
        dir.join("bundle.json"),
        serde_json::to_string_pretty(&bundle_doc).unwrap(),
    )
    .unwrap();
    (agents_root, adapters_root)
}

fn ship_gate(required: u32) -> Value {
    json!({"ship": {"action": "ship", "risk_tier": "high", "required_approvals": required}})
}

fn ship_bundle(dir: &Path, marker: &Path, required: u32, with_verify: bool) -> Bundle {
    compile_bundle(
        &dir.join("bundle"),
        marker,
        Some(ship_gate(required)),
        with_verify,
    )
    .unwrap()
}

fn ship_fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = init_git_repo(&dir.path().join("repo"));
    let marker = dir.path().join("ship.ran");
    (dir, repo, marker)
}

fn candidate_fixture() -> (tempfile::TempDir, std::path::PathBuf, (String, String)) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    initialize_git(&repo);
    let candidate = commit_file(&repo, "app.txt", "v1\n", "commit A");
    (dir, repo, candidate)
}

fn start_parked_run(db: &Path, bundle: Bundle, feature: &str, repo: &Path) -> String {
    let mut engine = start_run(db, bundle, feature, repo);
    assert_parks(&mut engine);
    engine.run_id
}

fn start_run(db: &Path, bundle: Bundle, feature: &str, repo: &Path) -> Engine {
    crate::own_home::required();
    Engine::start(
        Store::open(db).unwrap(),
        bundle,
        feature,
        Some(repo.to_path_buf()),
    )
    .unwrap()
}

fn resume_run(db: &Path, bundle: Bundle, run_id: &str, repo: &Path) -> Engine {
    crate::own_home::required();
    Engine::resume(
        Store::open(db).unwrap(),
        bundle,
        run_id,
        Some(repo.to_path_buf()),
    )
    .unwrap()
}

fn assert_parks(engine: &mut Engine) {
    crate::own_home::required();
    assert_eq!(
        engine.drive().unwrap().state.run.status(),
        Status::AwaitingOperator
    );
}

fn assert_completes(engine: &mut Engine) {
    crate::own_home::required();
    assert_eq!(
        engine.drive().unwrap().state.run.status(),
        Status::Completed
    );
}

fn last_event(
    events: &[brokkr_core::EventEnvelope],
    kind: EventType,
) -> &brokkr_core::EventEnvelope {
    events
        .iter()
        .rev()
        .find(|event| event.event_type == kind)
        .unwrap()
}

fn initialize_git(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    assert!(git::run(repo, &["init", "-q"]).status.success());
}

fn compile_bundle(
    dir: &Path,
    marker: &Path,
    approvals: Option<Value>,
    with_verify: bool,
) -> Result<Bundle, brokkr_runtime::CompileError> {
    let (agents, adapters) = write_bundle(dir, marker, approvals, with_verify);
    Bundle::compile_with(dir, &agents, &adapters)
}

#[test]
fn bundle_approvals_validation_and_non_adopting_byte_identity() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");

    let plain_dir = dir.path().join("plain");
    let plain = compile_bundle(&plain_dir, &marker, None, false).unwrap();
    assert!(plain.manifest.get("approvals").is_none());

    let gated_dir = dir.path().join("gated");
    let gated = compile_bundle(&gated_dir, &marker, Some(ship_gate(2)), false).unwrap();
    assert_eq!(
        manifest_approvals(&gated.manifest)
            .unwrap()
            .unwrap()
            .gates
            .len(),
        1
    );
    assert_eq!(
        policy_digest_from_manifest(&gated.manifest).unwrap().len(),
        64
    );

    assert!(matches!(
        compile_bundle(&dir.path().join("not-obj"), &marker, Some(json!([])), false),
        Err(CompileError::Approval(
            ApprovalCompileError::NotNonEmptyObject
        ))
    ));
    assert!(matches!(
        compile_bundle(
            &dir.path().join("empty-obj"),
            &marker,
            Some(json!({})),
            false
        ),
        Err(CompileError::Approval(
            ApprovalCompileError::NotNonEmptyObject
        ))
    ));
    assert!(matches!(
        compile_bundle(
            &dir.path().join("unknown-phase"),
            &marker,
            Some(json!({"ghost": {"action": "ship", "risk_tier": "high", "required_approvals": 1}})),
            false,
        ),
        Err(CompileError::Approval(ApprovalCompileError::UnknownPhase { ref phase })) if phase == "ghost"
    ));
    assert!(matches!(
        compile_bundle(
            &dir.path().join("terminal-phase"),
            &marker,
            Some(json!({"done": {"action": "ship", "risk_tier": "high", "required_approvals": 1}})),
            false,
        ),
        Err(CompileError::Approval(ApprovalCompileError::TerminalPhase { ref phase })) if phase == "done"
    ));
    assert!(matches!(
        compile_bundle(
            &dir.path().join("zero-quorum"),
            &marker,
            Some(json!({"ship": {"action": "ship", "risk_tier": "high", "required_approvals": 0}})),
            false,
        ),
        Err(CompileError::Approval(ApprovalCompileError::InvalidRule { ref phase, .. })) if phase == "ship"
    ));
    assert!(matches!(
        compile_bundle(
            &dir.path().join("bad-action"),
            &marker,
            Some(json!({"ship": {"action": "launch", "risk_tier": "high", "required_approvals": 1}})),
            false,
        ),
        Err(CompileError::Approval(ApprovalCompileError::InvalidRule { ref phase, .. })) if phase == "ship"
    ));
}

fn ask_approve<'a>(
    who: &'a str,
    note: &'a str,
    approval_id: Option<&'a str>,
    commit: Option<&'a str>,
    tree: Option<&'a str>,
    bundle_digest: Option<&'a str>,
    policy_digest: Option<&'a str>,
) -> ApproveAsk<'a> {
    ApproveAsk {
        approver_id: who,
        source: Some("local-cli"),
        note,
        approval_id,
        action: None,
        risk_tier: None,
        expected_commit: commit,
        expected_tree: tree,
        expected_bundle_digest: bundle_digest,
        expected_policy_digest: policy_digest,
        expires_at: None,
    }
}

fn reject_ask<'a>(
    who: &'a str,
    reason: &'a str,
    approval_id: Option<&'a str>,
    commit: Option<&'a str>,
    tree: Option<&'a str>,
) -> RejectAsk<'a> {
    RejectAsk {
        approver_id: who,
        source: None,
        reason,
        approval_id,
        action: None,
        risk_tier: None,
        expected_commit: commit,
        expected_tree: tree,
        expected_bundle_digest: None,
        expected_policy_digest: None,
    }
}

fn approve_and_retry(
    db: &Path,
    run_id: &str,
    id: &str,
    note: &str,
    commit_tree: Option<(&str, &str)>,
    at: &str,
) {
    let (commit, tree) = match commit_tree {
        Some((c, t)) => (Some(c), Some(t)),
        None => (None, None),
    };
    let mut store = Store::open(db).unwrap();
    operator_approve(
        &mut store,
        run_id,
        &ask_approve("alice", note, Some(id), commit, tree, None, None),
        at,
    )
    .unwrap();
    operator_command(&mut store, run_id, OperatorCommand::Retry, "alice", note).unwrap();
}

fn retry_and_drive(
    db: &Path,
    bundle: &Bundle,
    run_id: &str,
    repo: &Path,
    reason: &str,
) -> brokkr_core::RunState {
    crate::own_home::required();
    let mut store = Store::open(db).unwrap();
    operator_command(&mut store, run_id, OperatorCommand::Retry, "alice", reason).unwrap();
    let mut engine =
        Engine::resume(store, bundle.clone(), run_id, Some(repo.to_path_buf())).unwrap();
    engine.drive().unwrap().state
}

fn park_reason(state: &brokkr_core::RunState) -> &str {
    match &state.run {
        Run::AwaitingOperator { reason } => reason.as_str(),
        other => panic!("expected AwaitingOperator, found {other:?}"),
    }
}

const SHIP_QUORUM: &str =
    "approval_gate::ship_approval_gate_enforces_quorum_commit_mutation_and_single_use";

/// A foreign entry would refuse admission if the approval fixture inventoried
/// its parent's HOME. Run the real ship quorum case against that sentinel.
#[test]
fn approval_dispatch_leaves_the_parent_inventory_untouched() {
    let parent = tempfile::tempdir().unwrap();
    let inventory = parent
        .path()
        .join(brokkr_hands::protected::STATE.join("/"))
        .join("capabilities");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&inventory)
        .unwrap();
    let sentinel = inventory.join("sentinel");
    fs::write(&sentinel, b"parent").unwrap();

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", SHIP_QUORUM])
        .env("HOME", parent.path())
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(printed.contains("test result: ok. 1 passed;"), "{printed}");
    assert_eq!(fs::read(&sentinel).unwrap(), b"parent");
    assert_eq!(fs::read_dir(inventory).unwrap().count(), 1);
}

#[test]
fn ship_approval_gate_enforces_quorum_commit_mutation_and_single_use() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    git::test_repository(&repo);
    let (commit_a, tree_a) = commit_file(&repo, "app.txt", "v1\n", "commit A");

    let marker = dir.path().join("ship-marker");
    let bundle_dir = dir.path().join("bundle");
    let bundle = compile_bundle(&bundle_dir, &marker, Some(ship_gate(2)), false).unwrap();
    let bundle_digest = bundle.manifest_digest();
    let policy_digest = policy_digest_from_manifest(&bundle.manifest).unwrap();
    let db = dir.path().join("forge.db");

    let mut engine = start_run(&db, bundle.clone(), "feat-1608", &repo);
    let run_id = engine.run_id.clone();
    let state = engine.drive().unwrap().state;
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    assert!(!marker.exists(), "ship must not run before approval");
    assert!(park_reason(&state).contains(&commit_a));

    assert_refuses_bad_commit_and_expired(
        &db,
        &run_id,
        (&commit_a, &tree_a),
        (&bundle_digest, &policy_digest),
    );
    assert_quorum_dedup_revoke_and_commit_mutation(
        &db,
        &bundle,
        &run_id,
        &repo,
        &marker,
        (&commit_a, &tree_a),
        (&bundle_digest, &policy_digest),
    );
}

fn assert_refuses_bad_commit_and_expired(
    db: &Path,
    run_id: &str,
    (commit_a, tree_a): (&str, &str),
    (bundle_digest, policy_digest): (&str, &str),
) {
    let mut store = Store::open(db).unwrap();
    let before_len = store.load(run_id).unwrap().len();
    let wrong = operator_approve(
        &mut store,
        run_id,
        &ask_approve(
            "alice",
            "wrong",
            Some("appr-wrong"),
            Some(&"0".repeat(40)),
            Some(tree_a),
            Some(bundle_digest),
            Some(policy_digest),
        ),
        "2026-12-08T10:00:00Z",
    );
    assert!(matches!(
        wrong,
        Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::AssertedDigestMismatch {
                field: "commit",
                ..
            }
        ))
    ));
    assert_eq!(store.load(run_id).unwrap().len(), before_len);

    let mut exp_ask = ask_approve(
        "alice",
        "exp",
        Some("appr-exp"),
        Some(commit_a),
        Some(tree_a),
        None,
        None,
    );
    exp_ask.expires_at = Some("2026-12-08T10:00:00Z");
    assert!(matches!(
        operator_approve(&mut store, run_id, &exp_ask, "2026-12-08T10:00:00Z"),
        Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::AlreadyExpired { .. }
        ))
    ));
}

fn assert_quorum_dedup_revoke_and_commit_mutation(
    db: &Path,
    bundle: &Bundle,
    run_id: &str,
    repo: &Path,
    marker: &Path,
    (commit_a, tree_a): (&str, &str),
    (bundle_digest, policy_digest): (&str, &str),
) {
    let mut store = Store::open(db).unwrap();
    for aid in ["appr-a1", "appr-a2"] {
        let mut ask = ask_approve(
            "alice",
            "approved A",
            Some(aid),
            Some(commit_a),
            Some(tree_a),
            Some(bundle_digest),
            Some(policy_digest),
        );
        ask.expires_at = Some("2030-01-01T00:00:00Z");
        operator_approve(&mut store, run_id, &ask, "2026-12-08T10:00:00Z").unwrap();
    }
    drop(store);
    let state = retry_and_drive(db, bundle, run_id, repo, "retry");
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    assert!(park_reason(&state).contains("1 of 2"));
    assert!(!marker.exists());

    let mut store = Store::open(db).unwrap();
    operator_approve(
        &mut store,
        run_id,
        &ask_approve(
            "bob",
            "bob A",
            Some("appr-bob-a"),
            Some(commit_a),
            Some(tree_a),
            None,
            None,
        ),
        "2026-12-08T10:00:00Z",
    )
    .unwrap();
    operator_reject(
        &mut store,
        run_id,
        &reject_ask("bob", "revoking bob A", Some("appr-bob-a"), None, None),
    )
    .unwrap();
    drop(store);

    let (commit_b, tree_b) = commit_file(repo, "app.txt", "v2\n", "commit B");
    let state = retry_and_drive(db, bundle, run_id, repo, "retry B");
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    assert!(park_reason(&state).contains(&commit_b));
    assert!(park_reason(&state).contains("0 of 2"));
    assert!(!marker.exists());

    let mut store = Store::open(db).unwrap();
    for (who, aid) in [("alice", "appr-b-alice"), ("bob", "appr-b-bob")] {
        let mut ask = ask_approve(
            who,
            "approved B",
            Some(aid),
            Some(&commit_b),
            Some(&tree_b),
            Some(bundle_digest),
            Some(policy_digest),
        );
        ask.action = Some(ApprovalAction::Ship);
        ask.risk_tier = Some(RiskTier::High);
        operator_approve(&mut store, run_id, &ask, "2026-12-08T10:00:00Z").unwrap();
    }
    drop(store);
    let state = retry_and_drive(db, bundle, run_id, repo, "ship B");
    assert_eq!(state.run.status(), Status::Completed);
    assert_eq!(fs::read_to_string(marker).unwrap().lines().count(), 1);

    assert_terminal_and_single_use_refusal(
        db,
        run_id,
        (&commit_b, &tree_b),
        (bundle_digest, policy_digest),
    );
}

fn assert_terminal_and_single_use_refusal(
    db: &Path,
    run_id: &str,
    (commit_b, tree_b): (&str, &str),
    (bundle_digest, policy_digest): (&str, &str),
) {
    let mut store = Store::open(db).unwrap();
    assert!(matches!(
        operator_approve(
            &mut store,
            run_id,
            &ask_approve("alice", "late", Some("appr-late"), None, None, None, None),
            "2026-12-08T10:00:00Z"
        ),
        Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::TerminalRun { .. }
        ))
    ));
    let events = store.load(run_id).unwrap();
    let mut ledger = ApprovalLedger::fold_events(&events).unwrap();
    let scope_b = ApprovalScope {
        run_id: run_id.to_string(),
        action: ApprovalAction::Ship,
        candidate_commit: commit_b.to_string(),
        candidate_tree: tree_b.to_string(),
        bundle_digest: bundle_digest.to_string(),
        policy_digest: policy_digest.to_string(),
        risk_tier: RiskTier::High,
    };
    assert_eq!(
        ledger.evaluate_quorum(&scope_b, 1, "2026-12-08T10:05:00Z"),
        Err(ApprovalRefusal::QuorumNotMet {
            required: 1,
            valid_distinct: 0,
            expected: Box::new(scope_b.clone()),
        })
    );
    let replay = ledger.record_consume(
        ApprovalConsumption {
            approval_id: ApprovalId::new("appr-b-alice").unwrap(),
            scope: scope_b,
            consumed_at: "2026-12-08T10:05:00Z".into(),
            phase: "ship".into(),
            note: None,
        },
        0,
    );
    assert!(matches!(
        replay,
        Err(ApprovalRefusal::AlreadyConsumed { .. })
    ));
}

#[test]
fn gate_refuses_unborn_repo_and_scope_rejection_dirty_tree_and_verified_drift() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");

    let empty_repo = dir.path().join("empty");
    git::test_repository(&empty_repo);
    let init_gate_bundle = compile_bundle(
        &dir.path().join("init-gate"),
        &marker,
        Some(json!({"implement": {"action": "capability-activation", "risk_tier": "low", "required_approvals": 1}})),
        false,
    )
    .unwrap();
    let mut eng = Engine::start(
        Store::open(&dir.path().join("db1.db")).unwrap(),
        init_gate_bundle,
        "empty",
        Some(empty_repo),
    )
    .unwrap();
    let st = eng.drive().unwrap().state;
    assert_eq!(st.run.status(), Status::AwaitingOperator);
    assert!(park_reason(&st).contains("no git commit"));

    let bundle = compile_bundle(
        &dir.path().join("bundle"),
        &marker,
        Some(json!({"ship": {"action": "ship", "risk_tier": "medium", "required_approvals": 1}})),
        true,
    )
    .unwrap();
    let repo = dir.path().join("repo");
    git::test_repository(&repo);
    let (commit_a, tree_a) = commit_file(&repo, "f.txt", "1\n", "A");
    let db2 = dir.path().join("db2.db");
    let mut eng = start_run(&db2, bundle.clone(), "dirty", &repo);
    let run_id = eng.run_id.clone();
    assert_parks(&mut eng);

    let mut store = Store::open(&db2).unwrap();
    operator_reject(
        &mut store,
        &run_id,
        &reject_ask("carol", "stop ship", None, Some(&commit_a), Some(&tree_a)),
    )
    .unwrap();
    operator_approve(
        &mut store,
        &run_id,
        &ask_approve(
            "alice",
            "try approve",
            Some("a1"),
            Some(&commit_a),
            Some(&tree_a),
            None,
            None,
        ),
        "2026-12-08T10:00:00Z",
    )
    .unwrap();
    drop(store);
    let st = retry_and_drive(&db2, &bundle, &run_id, &repo, "retry");
    assert!(park_reason(&st).contains("rejected by 'carol'"));

    fs::write(repo.join("untracked.txt"), "dirty").unwrap();
    let st = retry_and_drive(&db2, &bundle, &run_id, &repo, "retry dirty");
    assert!(park_reason(&st).contains("worktree is dirty"));
    fs::remove_file(repo.join("untracked.txt")).unwrap();

    let _ = commit_file(&repo, "f.txt", "2\n", "B");
    let st = retry_and_drive(&db2, &bundle, &run_id, &repo, "retry drift");
    assert!(park_reason(&st).contains("differs from the journaled verified HEAD/tree"));
    assert!(!marker.exists());

    let events = Store::open(&db2).unwrap().load(&run_id).unwrap();
    assert!(events.iter().any(|ev| {
        ev.event_type == EventType::OperatorCommanded
            && ev.payload["command"] == APPROVAL_COMMAND
            && matches!(
                brokkr_core::approval::read_event(ev),
                Some(Ok(ApprovalRecord::Reject(_)))
            )
    }));
}

#[test]
fn approval_gate_parks_on_corrupted_ledger_and_missing_verify_witness() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    git::test_repository(&repo);
    let _ = commit_file(&repo, "f.txt", "1\n", "A");
    let marker = dir.path().join("marker");
    let bundle = ship_bundle(dir.path(), &marker, 1, true);

    // 1. Corrupted approval event in journal parks fail-closed.
    let db1 = dir.path().join("db1.db");
    let mut eng = start_run(&db1, bundle.clone(), "corrupt", &repo);
    let run_id = eng.run_id.clone();
    assert_parks(&mut eng);
    let mut store = Store::open(&db1).unwrap();
    store
        .append_next(
            &run_id,
            EventType::OperatorCommanded,
            json!({"command_id": "bad", "command": APPROVAL_COMMAND, "operator": "x", "args": {"kind": "bogus"}}),
            None,
            None,
        )
        .unwrap();
    drop(store);
    let st = retry_and_drive(&db1, &bundle, &run_id, &repo, "retry corrupt");
    assert!(park_reason(&st).contains("journal approval ledger invalid"));

    // 2. Verify phase decided without verified_candidate witness parks MissingWitness.
    let db2 = dir.path().join("db2.db");
    let eng2 = start_run(&db2, bundle.clone(), "no-witness", &repo);
    let run_id2 = eng2.run_id.clone();
    drop(eng2);
    let mut store = Store::open(&db2).unwrap();
    for (kind, payload) in [
        (EventType::PhaseEntered, json!({"phase": "verify"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e1", "seat": "verify"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e1", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e1", "attempt_id": "a1", "result": {"result": "pass"}}),
        ),
        (
            EventType::TransitionDecided,
            json!({"from": "verify", "result": "pass", "rule_id": "f-pass", "next": "review", "severity": "normal", "inputs": {}}),
        ),
        (EventType::PhaseEntered, json!({"phase": "review"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e2", "seat": "review"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e2", "attempt_id": "a2"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e2", "attempt_id": "a2", "result": {"result": "clean"}}),
        ),
        (
            EventType::TransitionDecided,
            json!({"from": "review", "result": "clean", "rule_id": "r-clean", "next": "ship", "severity": "normal", "inputs": {}}),
        ),
        (EventType::PhaseEntered, json!({"phase": "ship"})),
    ] {
        store
            .append_next(&run_id2, kind, payload, None, None)
            .unwrap();
    }
    let mut eng = Engine::resume(store, bundle, &run_id2, Some(repo)).unwrap();
    let st = eng.drive().unwrap().state;
    assert_eq!(st.run.status(), Status::AwaitingOperator);
    assert!(park_reason(&st).contains("verified candidate witness is missing or unreadable"));
}

#[test]
fn operator_approve_edge_cases_auto_id_missing_candidate_and_unreadable_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let bundle = compile_bundle(&dir.path().join("bundle"), &marker, None, false).unwrap();

    // Fresh live run with no recorded candidate yet.
    let db1 = dir.path().join("db1.db");
    let mut store = Store::open(&db1).unwrap();
    store
        .create_run("fresh", "f", &bundle.name, &bundle.manifest)
        .unwrap();
    store
        .append_next(
            "fresh",
            EventType::RunStarted,
            json!({"feature": "f", "bundle": bundle.name, "manifest_digest": bundle.manifest_digest(), "initial_phase": "implement"}),
            None,
            None,
        )
        .unwrap();

    // Missing candidate without --commit/--tree fails closed.
    assert!(matches!(
        operator_approve(
            &mut store,
            "fresh",
            &ask_approve("alice", "no cand", None, None, None, None, None),
            "2026-12-08T10:00:00Z"
        ),
        Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::MissingCandidate { .. }
        ))
    ));

    // operator_reject with missing candidate fails closed via resolve_scope.
    assert!(matches!(
        operator_reject(
            &mut store,
            "fresh",
            &reject_ask("alice", "no cand", None, None, None)
        ),
        Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::MissingCandidate { .. }
        ))
    ));

    // Invalid approval_id triggers Ledger refusal.
    let commit = "a".repeat(40);
    let tree = "1".repeat(40);
    assert!(matches!(
        operator_approve(
            &mut store,
            "fresh",
            &ask_approve(
                "alice",
                "bad id",
                Some("-bad"),
                Some(&commit),
                Some(&tree),
                None,
                None
            ),
            "2026-12-08T10:00:00Z"
        ),
        Err(EngineError::ApprovalRefused(ApprovalOpRefusal::Ledger(
            ApprovalRefusal::InvalidApprovalId { .. }
        )))
    ));

    // Auto-generated approval_id succeeds when both --commit and --tree are supplied.
    let written = operator_approve(
        &mut store,
        "fresh",
        &ask_approve("alice", "ok", None, Some(&commit), Some(&tree), None, None),
        "2026-12-08T10:00:00Z",
    )
    .unwrap();
    assert!(written.payload["args"]["approval_id"]
        .as_str()
        .unwrap()
        .starts_with("appr-"));

    // Malformed run-manifest/v2 returns UnreadableManifest.
    let db2 = dir.path().join("db2.db");
    let mut store2 = Store::open(&db2).unwrap();
    store2
        .create_run(
            "bad-m",
            "f",
            "b",
            &json!({"schema": brokkr_core::dispatch::RUN_MANIFEST_SCHEMA_V2}),
        )
        .unwrap();
    store2
        .append_next(
            "bad-m",
            EventType::RunStarted,
            json!({"feature": "f", "bundle": "b", "manifest_digest": "a".repeat(64), "initial_phase": "implement"}),
            None,
            None,
        )
        .unwrap();
    assert!(matches!(
        operator_approve(
            &mut store2,
            "bad-m",
            &ask_approve("alice", "bad", None, Some(&commit), Some(&tree), None, None),
            "2026-12-08T10:00:00Z"
        ),
        Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::UnreadableManifest { .. }
        ))
    ));
}

fn write_stage_recipe(
    recipes: &Path,
    name: &str,
    policy: Value,
    seats: Value,
    approvals: Option<Value>,
) {
    let dir = recipes.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("policy.json"),
        serde_json::to_string_pretty(&policy).unwrap(),
    )
    .unwrap();
    let mut doc = json!({
        "name": name,
        "policy": "policy.json",
        "protected_phase": "review",
        "seats": seats
    });
    if let Some(app) = approvals {
        doc["approvals"] = app;
    }
    fs::write(
        dir.join("bundle.json"),
        serde_json::to_string_pretty(&doc).unwrap(),
    )
    .unwrap();
}

fn write_chain_recipe(recipes: &Path, name: &str, stages: Value) -> std::path::PathBuf {
    let dir = recipes.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({ "name": name, "stages": stages })).unwrap(),
    )
    .unwrap();
    dir
}

fn build_chain_fixtures(dir: &Path, build_marker: &Path, ship_marker: &Path) -> (Bundle, Bundle) {
    let lib = dir.join("lib");
    let recipes = lib.join("recipes");
    let (agents, adapters) = (lib.join("agents"), lib.join("adapters"));
    fs::create_dir_all(&recipes).unwrap();
    fs::create_dir_all(&adapters).unwrap();

    let build_drv = crate::office::answering(
        &format!("echo built >> '{}'", build_marker.display()),
        "pass",
    );
    let ship_drv = crate::office::answering(
        &format!("echo shipped >> '{}'", ship_marker.display()),
        "shipped",
    );
    let build_refs: Vec<&str> = build_drv.iter().map(String::as_str).collect();
    let ship_refs: Vec<&str> = ship_drv.iter().map(String::as_str).collect();
    crate::office::hire(&lib, "build-office", &build_refs, None);
    crate::office::hire(&lib, "ship-office", &ship_refs, None);

    write_stage_recipe(
        &recipes,
        "build-stage",
        json!({
            "schema": "forge.phase-machine/v1",
            "phases": ["work", "review", "done"],
            "initial": "work",
            "terminal": ["done"],
            "rules": [
                {"id": "b-rev", "from": "work", "result": "pass", "next": "review", "severity": "normal", "reason": "ok"},
                {"id": "b-done", "from": "review", "result": "pass", "next": "done", "severity": "normal", "reason": "ok"}
            ]
        }),
        json!({
            "work": {"results": ["pass"], "agent": "build-office"},
            "review": {"results": ["pass"], "agent": "build-office"}
        }),
        None,
    );
    let rel_policy = json!({
        "schema": "forge.phase-machine/v1",
        "phases": ["prep", "review", "ship", "done"],
        "initial": "prep",
        "terminal": ["done"],
        "shippable_from": ["ship"],
        "rules": [
            {"id": "p-rev", "from": "prep", "result": "pass", "next": "review", "severity": "normal", "reason": "ok"},
            {"id": "r-ship", "from": "review", "result": "pass", "next": "ship", "severity": "normal", "reason": "ok"},
            {"id": "s-done", "from": "ship", "result": "shipped", "next": "done", "severity": "normal", "reason": "ok"}
        ]
    });
    let rel_seats = json!({
        "prep": {"results": ["pass"], "agent": "build-office"},
        "review": {"results": ["pass"], "agent": "build-office"},
        "ship": {"results": ["shipped"], "agent": "ship-office"}
    });
    write_stage_recipe(
        &recipes,
        "plain-release",
        rel_policy.clone(),
        rel_seats.clone(),
        None,
    );
    write_stage_recipe(
        &recipes,
        "gated-release",
        rel_policy,
        rel_seats,
        Some(ship_gate(2)),
    );

    let plain_dir = write_chain_recipe(
        &recipes,
        "plain-chain",
        json!([{"id": "build", "recipe": "build-stage"}, {"id": "release", "recipe": "plain-release"}]),
    );
    let gated_dir = write_chain_recipe(
        &recipes,
        "gated-chain",
        json!([{"id": "build", "recipe": "build-stage"}, {"id": "release", "recipe": "gated-release"}]),
    );
    (
        Bundle::compile_with(&plain_dir, &agents, &adapters).unwrap(),
        Bundle::compile_with(&gated_dir, &agents, &adapters).unwrap(),
    )
}

#[test]
fn multi_stage_chain_preserves_stage_approvals_and_parks_before_gated_stage() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let (build_marker, ship_marker) = (dir.path().join("build.ran"), dir.path().join("ship.ran"));
    let (plain_chain, gated_chain) = build_chain_fixtures(dir.path(), &build_marker, &ship_marker);
    assert!(manifest_approvals(&plain_chain.manifest).unwrap().is_none());
    assert!(plain_chain.manifest.get("approvals").is_none());
    assert_eq!(
        manifest_approvals(&gated_chain.manifest)
            .unwrap()
            .unwrap()
            .gates["release__ship"]
            .required_approvals,
        2
    );
    assert_eq!(
        gated_chain.manifest["approvals"]["gates"]["release__ship"]["required_approvals"],
        json!(2)
    );

    let repo = init_git_repo(&dir.path().join("repo"));
    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, gated_chain.clone(), "chain approval test", &repo);
    assert!(build_marker.exists(), "stage 1 build should have executed");
    assert!(
        !ship_marker.exists(),
        "stage 2 release__ship must NOT run with zero grants"
    );

    let events = Store::open(&db).unwrap().load(&run_id).unwrap();
    let park = last_event(&events, EventType::RunParked);
    assert_eq!(
        park.payload["evidence"]["approval_gate"]["phase"],
        json!("release__ship")
    );
    assert_eq!(
        park.payload["evidence"]["approval_gate"]["required_approvals"],
        json!(2)
    );

    let mut store = Store::open(&db).unwrap();
    for (who, id, ts) in [
        ("alice", "c1", "2026-12-08T10:00:00Z"),
        ("bob", "c2", "2026-12-08T10:00:01Z"),
    ] {
        operator_approve(
            &mut store,
            &run_id,
            &ask_approve(who, "ok", Some(id), None, None, None, None),
            ts,
        )
        .unwrap();
    }
    let done = retry_and_drive(&db, &gated_chain, &run_id, &repo, "quorum met");
    assert_eq!(done.run.status(), Status::Completed);
    assert!(ship_marker.exists());
}

fn init_git_repo(repo: &Path) -> std::path::PathBuf {
    initialize_git(repo);
    let _ = commit_file(repo, "app.txt", "v1\n", "init");
    repo.to_path_buf()
}

fn revoke_ask<'a>(id: &'a str, reason: &'a str) -> RejectAsk<'a> {
    RejectAsk {
        source: Some("local-cli"),
        ..reject_ask("bob", reason, Some(id), None, None)
    }
}

fn assert_revoke_mismatches(store: &mut Store, run_id: &str, commit_a: &str) {
    let wrong_oid = "ffffffffffffffffffffffffffffffffffffffff";
    let wrong_sha = "f".repeat(64);
    let cases: [(&str, RejectAsk<'_>); 6] = [
        (
            "commit",
            RejectAsk {
                expected_commit: Some(wrong_oid),
                ..revoke_ask("g-target", "wrong commit")
            },
        ),
        (
            "tree",
            RejectAsk {
                expected_commit: Some(commit_a),
                expected_tree: Some(wrong_oid),
                ..revoke_ask("g-target", "wrong tree")
            },
        ),
        (
            "bundle_digest",
            RejectAsk {
                expected_bundle_digest: Some(&wrong_sha),
                ..revoke_ask("g-target", "wrong bundle")
            },
        ),
        (
            "policy_digest",
            RejectAsk {
                expected_policy_digest: Some(&wrong_sha),
                ..revoke_ask("g-target", "wrong policy")
            },
        ),
        (
            "action",
            RejectAsk {
                action: Some(ApprovalAction::GateClearance),
                ..revoke_ask("g-target", "wrong action")
            },
        ),
        (
            "risk_tier",
            RejectAsk {
                risk_tier: Some(RiskTier::Low),
                ..revoke_ask("g-target", "wrong tier")
            },
        ),
    ];
    for (field, ask) in cases {
        let err = operator_reject(store, run_id, &ask).unwrap_err();
        assert!(
            matches!(err, EngineError::ApprovalRefused(ApprovalOpRefusal::AssertedDigestMismatch { field: got, .. }) if got == field),
            "expected mismatch on {field}, got {err:?}"
        );
    }
}

#[test]
fn reject_by_approval_id_enforces_every_supplied_scope_and_digest_assertion() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let bundle = ship_bundle(dir.path(), &marker, 1, false);
    let repo = dir.path().join("repo");
    initialize_git(&repo);
    let (commit_a, tree_a) = commit_file(&repo, "a.txt", "a\n", "commit a");

    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, bundle.clone(), "reject assertions", &repo);

    let mut store = Store::open(&db).unwrap();
    operator_approve(
        &mut store,
        &run_id,
        &ask_approve("alice", "ship it", Some("g-target"), None, None, None, None),
        "2026-12-08T10:00:00Z",
    )
    .unwrap();
    let count_before = store.load(&run_id).unwrap().len();

    assert_revoke_mismatches(&mut store, &run_id, &commit_a);

    let events_after = store.load(&run_id).unwrap();
    assert_eq!(events_after.len(), count_before);
    let ledger = ApprovalLedger::fold_events(&events_after).unwrap();
    assert!(matches!(
        ledger
            .get(&ApprovalId::new("g-target").unwrap())
            .unwrap()
            .lifecycle,
        EntryLifecycle::Granted
    ));

    let bundle_digest = bundle.manifest_digest();
    let policy_digest = policy_digest_from_manifest(&bundle.manifest).unwrap();
    operator_reject(
        &mut store,
        &run_id,
        &RejectAsk {
            action: Some(ApprovalAction::Ship),
            risk_tier: Some(RiskTier::High),
            expected_commit: Some(&commit_a),
            expected_tree: Some(&tree_a),
            expected_bundle_digest: Some(&bundle_digest),
            expected_policy_digest: Some(&policy_digest),
            ..revoke_ask("g-target", "verified revoke")
        },
    )
    .unwrap();
    let ledger2 = ApprovalLedger::fold_events(&store.load(&run_id).unwrap()).unwrap();
    assert!(matches!(
        ledger2
            .get(&ApprovalId::new("g-target").unwrap())
            .unwrap()
            .lifecycle,
        EntryLifecycle::Revoked { .. }
    ));
}

fn write_cooldown_driver(driver: &Path, count_file: &Path, probe_file: &Path, marker: &Path) {
    let script = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
read -r _hello
printf '%s\n' '{{"proto":"forge-driver/v1","msg_id":"c","type":"capabilities","driver":"test","version":"1","supports":[],"probe":true}}'
read -r start
eid=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
aid=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
case "$start" in
  *'"probe":true'*)
    echo probed > '{probe}'
    printf '{{"proto":"forge-driver/v1","msg_id":"p1","type":"accepted","effect_id":"%s","attempt_id":"%s"}}\n' "$eid" "$aid"
    printf '{{"proto":"forge-driver/v1","msg_id":"p2","type":"checkpoint","effect_id":"%s","attempt_id":"%s","data":{{"step":"answer"}}}}\n' "$eid" "$aid"
    printf '{{"proto":"forge-driver/v1","msg_id":"p3","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"shipped"}}}}\n' "$eid" "$aid"
    ;;
  *)
    n=$(cat '{count}' 2>/dev/null || echo 0)
    n=$((n+1))
    printf '%s' "$n" > '{count}'
    if [ "$n" -eq 1 ]; then
      printf '{{"proto":"forge-driver/v1","msg_id":"r1","type":"result","effect_id":"%s","attempt_id":"%s","status":"failed","error":"provider refused","refusal":{{"class":"rate_limit","provider":"claude","route":"first","words":"rate_limit: slow down","retry_after_seconds":1}}}}\n' "$eid" "$aid"
    else
      echo shipped > '{marker}'
      printf '{{"proto":"forge-driver/v1","msg_id":"s1","type":"accepted","effect_id":"%s","attempt_id":"%s"}}\n' "$eid" "$aid"
      printf '{{"proto":"forge-driver/v1","msg_id":"s2","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"shipped"}}}}\n' "$eid" "$aid"
    fi
    ;;
esac
"#,
        count = count_file.display(),
        probe = probe_file.display(),
        marker = marker.display()
    );
    fs::write(driver, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(driver, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn compile_cooldown_ship_bundle(
    dir: &Path,
    count_file: &Path,
    probe_file: &Path,
    marker: &Path,
) -> (Bundle, std::path::PathBuf) {
    let bundle_dir = dir.join("bundle");
    fs::create_dir_all(&bundle_dir).unwrap();
    let host_file = dir.join("host.json");
    let mut host = cooldown_host::claude_first_host("forge.host/v2");
    host["cooldowns"] = json!({"default_seconds": 1, "max_seconds": 2});
    fs::write(&host_file, host.to_string()).unwrap();
    let driver = bundle_dir.join("cooldown_ship.sh");
    write_cooldown_driver(&driver, count_file, probe_file, marker);
    let impl_drv = crate::office::answering("", "pass");
    let review_drv = crate::office::answering("", "clean");
    let impl_refs: Vec<&str> = impl_drv.iter().map(String::as_str).collect();
    let review_refs: Vec<&str> = review_drv.iter().map(String::as_str).collect();
    let ship_drv_str = driver.to_string_lossy().into_owned();
    crate::office::hire(&bundle_dir, "cd-impl", &impl_refs, None);
    crate::office::hire(&bundle_dir, "cd-review", &review_refs, None);
    crate::office::hire(&bundle_dir, "cd-ship", &[ship_drv_str.as_str()], None);
    fs::write(
        bundle_dir.join("policy.json"),
        serde_json::to_string_pretty(&approval_policy::approval_policy("implement", "pass"))
            .unwrap(),
    )
    .unwrap();
    fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({
            "name": "cooldown-gated-ship",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "implement": {"agent": "cd-impl", "results": ["pass"]},
                "review": {"agent": "cd-review", "results": ["clean"]},
                "ship": {"agent": "cd-ship", "results": ["shipped"], "limits": {"max_attempts": 3}}
            },
            "approvals": {
                "ship": {"action": "ship", "risk_tier": "high", "required_approvals": 1}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let bundle = Bundle::compile_with(
        &bundle_dir,
        &bundle_dir.join("agents"),
        &bundle_dir.join("adapters"),
    )
    .unwrap();
    (bundle, host_file)
}

#[test]
fn post_cooldown_retry_still_enforces_approval_gate_and_requires_fresh_approval() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let count_file = dir.path().join("attempts.count");
    let probe_file = dir.path().join("probe.ran");
    let marker = dir.path().join("ship.ran");
    let (bundle, host_file) =
        compile_cooldown_ship_bundle(dir.path(), &count_file, &probe_file, &marker);
    let repo = init_git_repo(&dir.path().join("repo"));

    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, bundle.clone(), "cooldown gate test", &repo);

    approve_and_retry(
        &db,
        &run_id,
        "g-first",
        "attempt 1",
        None,
        "2026-12-08T10:00:00Z",
    );

    let mut cd_engine =
        resume_run(&db, bundle.clone(), &run_id, &repo).with_cooldown_host(host_file);
    let state_after_cooldown = cd_engine.drive().unwrap().state;
    assert_eq!(state_after_cooldown.run.status(), Status::AwaitingOperator);
    assert!(
        probe_file.exists(),
        "cooldown wait + probe (Waited::Proceed -> cursor.rs:122) must have run"
    );
    assert_eq!(fs::read_to_string(&count_file).unwrap().trim(), "1");
    assert!(
        !marker.exists(),
        "attempt 2 must NOT execute after cooldown without fresh approval"
    );

    let mut store = Store::open(&db).unwrap();
    operator_approve(
        &mut store,
        &run_id,
        &ask_approve(
            "alice",
            "attempt 2",
            Some("g-second"),
            None,
            None,
            None,
            None,
        ),
        "2026-12-08T10:01:00Z",
    )
    .unwrap();
    let done = retry_and_drive(
        &db,
        &bundle,
        &run_id,
        &repo,
        "fresh approval after cooldown",
    );
    assert_eq!(done.run.status(), Status::Completed);
    assert_eq!(fs::read_to_string(&count_file).unwrap().trim(), "2");
    assert!(marker.exists());
}

#[test]
fn docs_only_commit_after_verify_is_admitted_by_gated_ship_per_decision_0122() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ship.ran");
    let bundle = ship_bundle(dir.path(), &marker, 1, true);
    let repo = dir.path().join("repo");
    fs::create_dir_all(repo.join(".github")).unwrap();
    assert!(git::run(&repo, &["init", "-q"]).status.success());
    let _ = commit_file(
        &repo,
        ".github/delivery-classes.json",
        r#"{"classes":{"docs":{"paths":["(^|/)[^/]+\\.md$"]}}}"#,
        "delivery classes",
    );
    let _ = commit_file(&repo, "src.rs", "fn main() {}\n", "code");

    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, bundle.clone(), "docs only", &repo);

    let (docs_commit, docs_tree) = commit_file(&repo, "README.md", "# Docs\n", "docs polish");
    let state = retry_and_drive(&db, &bundle, &run_id, &repo, "after docs commit");
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    let events = Store::open(&db).unwrap().load(&run_id).unwrap();
    let last_park = last_event(&events, EventType::RunParked);
    assert_eq!(
        last_park.payload["evidence"]["approval_gate"]["scope"]["candidate_commit"],
        json!(docs_commit)
    );
    assert_eq!(
        last_park.payload["evidence"]["approval_gate"]["scope"]["candidate_tree"],
        json!(docs_tree)
    );

    let mut store = Store::open(&db).unwrap();
    operator_approve(
        &mut store,
        &run_id,
        &ask_approve(
            "alice",
            "docs ok",
            Some("g-docs"),
            Some(&docs_commit),
            Some(&docs_tree),
            None,
            None,
        ),
        "2026-12-08T10:00:00Z",
    )
    .unwrap();
    let done = retry_and_drive(&db, &bundle, &run_id, &repo, "ship docs commit");
    assert_eq!(done.run.status(), Status::Completed);
    assert!(marker.exists());
}

#[test]
fn pre_park_approve_defaults_from_single_manifest_gate_and_refuses_ambiguous_multi_gate() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let (commit, tree) = (
        "1111111111111111111111111111111111111111",
        "2222222222222222222222222222222222222222",
    );

    let single = compile_bundle(
        &dir.path().join("single"),
        &marker,
        Some(json!({"review": {"action": "gate-clearance", "risk_tier": "medium", "required_approvals": 1}})),
        false,
    )
    .unwrap();
    let mut store1 = Store::open(&dir.path().join("single.db")).unwrap();
    store1
        .create_run("r-single", "f", &single.name, &single.manifest)
        .unwrap();
    store1
        .append_next("r-single", EventType::RunStarted, json!({"feature": "f", "bundle": single.name, "manifest_digest": single.manifest_digest(), "initial_phase": "implement"}), None, None)
        .unwrap();
    let ev = operator_approve(
        &mut store1,
        "r-single",
        &ask_approve(
            "alice",
            "pre-approve",
            Some("g-single"),
            Some(commit),
            Some(tree),
            None,
            None,
        ),
        "2026-12-08T10:00:00Z",
    )
    .unwrap();
    assert_eq!(
        ev.payload["args"]["scope"]["action"],
        json!("gate-clearance")
    );
    assert_eq!(ev.payload["args"]["scope"]["risk_tier"], json!("medium"));

    let multi = compile_bundle(
        &dir.path().join("multi"),
        &marker,
        Some(json!({
            "review": {"action": "gate-clearance", "risk_tier": "medium", "required_approvals": 1},
            "ship": {"action": "ship", "risk_tier": "high", "required_approvals": 1}
        })),
        false,
    )
    .unwrap();
    let mut store2 = Store::open(&dir.path().join("multi.db")).unwrap();
    store2
        .create_run("r-multi", "f", &multi.name, &multi.manifest)
        .unwrap();
    store2
        .append_next("r-multi", EventType::RunStarted, json!({"feature": "f", "bundle": multi.name, "manifest_digest": multi.manifest_digest(), "initial_phase": "implement"}), None, None)
        .unwrap();
    let err = operator_approve(
        &mut store2,
        "r-multi",
        &ask_approve(
            "alice",
            "ambiguous",
            Some("g-amb"),
            Some(commit),
            Some(tree),
            None,
            None,
        ),
        "2026-12-08T10:00:00Z",
    )
    .unwrap_err();
    assert!(
        matches!(err, EngineError::ApprovalRefused(ApprovalOpRefusal::AmbiguousGate { ref gates, .. }) if gates.len() == 2)
    );
}

#[test]
fn gate_problem_parks_emit_typed_approval_gate_problem_evidence() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let bundle = ship_bundle(dir.path(), &marker, 1, false);
    let repo = init_git_repo(&dir.path().join("repo"));
    fs::write(repo.join("app.txt"), "dirty\n").unwrap();

    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, bundle, "dirty problem", &repo);
    let events = Store::open(&db).unwrap().load(&run_id).unwrap();
    let park = last_event(&events, EventType::RunParked);
    let problem: ApprovalGateProblemEvidence =
        serde_json::from_value(park.payload["evidence"]["approval_gate_problem"].clone()).unwrap();
    assert_eq!(problem.code, ApprovalGateProblemCode::DirtyWorktree);
    assert_eq!(problem.phase, "ship");
}

fn park_ship_case(
    dir: &Path,
    repo: &Path,
    label: &str,
) -> (std::path::PathBuf, Bundle, std::path::PathBuf, String) {
    let marker = dir.join("ship.ran");
    let bundle = ship_bundle(dir, &marker, 1, false);
    let db = dir.join("forge.db");
    let run_id = start_parked_run(&db, bundle.clone(), label, repo);
    (marker, bundle, db, run_id)
}

#[test]
fn handoff_reverification_refuses_launch_when_head_moves_after_consumption() {
    own_home!();
    let (dir, repo, (head_a, tree_a)) = candidate_fixture();
    let (marker, bundle, db, run_id) = park_ship_case(dir.path(), &repo, "handoff drift");

    approve_and_retry(
        &db,
        &run_id,
        "g1",
        "approve A",
        None,
        "2026-12-08T10:00:00Z",
    );

    let moved = std::sync::Arc::new(std::sync::Mutex::new(None::<(String, String)>));
    let moved_hook = std::sync::Arc::clone(&moved);
    let mut resumed = resume_run(&db, bundle, &run_id, &repo);
    let end = resumed
        .drive_with_before_handoff(move |repo_path: &Path| {
            *moved_hook.lock().unwrap() = Some(commit_file(repo_path, "app.txt", "v2\n", "move B"));
        })
        .unwrap();
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    assert!(
        !marker.exists(),
        "driver must NEVER launch on moved commit B"
    );

    let (head_b, tree_b) = moved.lock().unwrap().clone().expect("handoff hook fired");
    let events = Store::open(&db).unwrap().load(&run_id).unwrap();
    let indet = events
        .iter()
        .find(|ev| ev.event_type == EventType::EffectIndeterminate)
        .unwrap();
    let problem: ApprovalGateProblemEvidence =
        serde_json::from_value(indet.payload["approval_gate_problem"].clone()).unwrap();
    assert_eq!(problem.code, ApprovalGateProblemCode::HandoffCandidateDrift);
    assert_eq!(problem.verified_commit.as_deref(), Some(head_a.as_str()));
    assert_eq!(problem.verified_tree.as_deref(), Some(tree_a.as_str()));
    assert_eq!(problem.observed_commit.as_deref(), Some(head_b.as_str()));
    assert_eq!(problem.observed_tree.as_deref(), Some(tree_b.as_str()));
    let parked = events.last().unwrap();
    assert_eq!(parked.event_type, EventType::RunParked);
    let parked_problem: ApprovalGateProblemEvidence =
        serde_json::from_value(parked.payload["evidence"]["approval_gate_problem"].clone())
            .unwrap();
    assert_eq!(parked_problem, problem);
}

fn drive_with_peer_head_conflict(
    db: &Path,
    bundle: &Bundle,
    run_id: &str,
    repo: &Path,
) -> EngineError {
    let (db_peer, run_peer) = (db.to_path_buf(), run_id.to_string());
    let mut conflicted = Engine::resume(
        Store::open(db).unwrap(),
        bundle.clone(),
        run_id,
        Some(repo.to_path_buf()),
    )
    .unwrap();
    conflicted
        .drive_with_before_consume(move || {
            let mut peer = Store::open(&db_peer).unwrap();
            operator_approve(
                &mut peer,
                &run_peer,
                &ask_approve(
                    "carol",
                    "concurrent peer",
                    Some("q-peer"),
                    None,
                    None,
                    None,
                    None,
                ),
                "2026-12-08T10:00:02Z",
            )
            .unwrap();
        })
        .unwrap_err()
}

struct QuorumFixture {
    _dir: tempfile::TempDir,
    repo: std::path::PathBuf,
    marker: std::path::PathBuf,
    db: std::path::PathBuf,
    bundle: Bundle,
    run_id: String,
}

fn setup_two_grant_retry(label: &str, ids: [&str; 2]) -> QuorumFixture {
    let (dir, repo, marker) = ship_fixture();
    let bundle = ship_bundle(dir.path(), &marker, 2, false);
    let db = dir.path().join("forge.db");
    let run_id = start_parked_run(&db, bundle.clone(), label, &repo);
    let mut store = Store::open(&db).unwrap();
    for ((who, at), id) in [
        ("alice", "2026-12-08T10:00:00Z"),
        ("bob", "2026-12-08T10:00:01Z"),
    ]
    .into_iter()
    .zip(ids)
    {
        operator_approve(
            &mut store,
            &run_id,
            &ask_approve(who, "ok", Some(id), None, None, None, None),
            at,
        )
        .unwrap();
    }
    operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "alice",
        "retry",
    )
    .unwrap();
    QuorumFixture {
        _dir: dir,
        repo,
        marker,
        db,
        bundle,
        run_id,
    }
}

#[test]
fn quorum_consumption_commits_atomically_and_head_conflict_consumes_neither_grant() {
    own_home!();
    let QuorumFixture {
        _dir,
        repo,
        marker,
        db,
        bundle,
        run_id,
    } = setup_two_grant_retry("atomic quorum", ["q1", "q2"]);

    let err = drive_with_peer_head_conflict(&db, &bundle, &run_id, &repo);
    assert!(matches!(err, EngineError::JournalMoved { .. }));
    assert!(!marker.exists());

    let events_after = Store::open(&db).unwrap().load(&run_id).unwrap();
    let ledger = ApprovalLedger::fold_events(&events_after).unwrap();
    assert!(matches!(
        ledger.entries()[0].lifecycle,
        EntryLifecycle::Granted
    ));
    assert!(matches!(
        ledger.entries()[1].lifecycle,
        EntryLifecycle::Granted
    ));
    assert_eq!(
        events_after
            .iter()
            .filter(|ev| matches!(
                brokkr_core::approval::read_event(ev),
                Some(Ok(ApprovalRecord::Consume(_)))
            ))
            .count(),
        0
    );

    let mut resumed = resume_run(&db, bundle, &run_id, &repo);
    assert_completes(&mut resumed);
    assert!(marker.exists());

    let events_done = Store::open(&db).unwrap().load(&run_id).unwrap();
    let consumes: Vec<_> = events_done
        .iter()
        .filter(|ev| {
            matches!(
                brokkr_core::approval::read_event(ev),
                Some(Ok(ApprovalRecord::Consume(_)))
            )
        })
        .collect();
    assert_eq!(consumes.len(), 2);
    assert_eq!(consumes[1].seq, consumes[0].seq + 1);
    assert_eq!(
        consumes[1].causation_id.as_deref(),
        Some(consumes[0].event_id.as_str())
    );
}

mod rev3;
mod rev4;
