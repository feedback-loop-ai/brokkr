//! End-to-end hermetic integration tests for the opt-in deterministic verify
//! snapshot step and isolated verification `TMPDIR` hygiene (decision
//! 0139, #1571).

use std::path::{Path, PathBuf};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::{fold, RunState, Status};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::bundle::{Bundle, GateAssessment};
use crate::engine::tests::git_commit;
use crate::engine::tests::git_helpers::git_candidate;
use crate::engine::tests::own_engine;
use crate::engine::worktree::GitCandidate;
use crate::engine::{git_head, Engine};
use crate::snapshot::tests::git_ok;
use crate::snapshot::{DEFAULT_AUTHOR_EMAIL, DEFAULT_AUTHOR_NAME};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn new_committed_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let bundle_dir = dir.path().join("bundle");
    let repo = dir.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let base_head = git_commit(&repo, "base");
    (dir, bundle_dir, repo, base_head)
}

fn drive_bundle(
    dir: &Path,
    bundle_dir: &Path,
    repo: &Path,
    verify_body: &str,
    snapshot: Option<Value>,
) -> Engine {
    let bundle = compile_verify_bundle(bundle_dir, verify_body, snapshot);
    drive_started(start_engine(bundle, &dir.join("forge.db"), repo))
}

fn drive_started(mut engine: Engine) -> Engine {
    engine.drive().unwrap();
    engine
}

fn complete_events(engine: &Engine) -> Vec<brokkr_core::envelope::EventEnvelope> {
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        fold(&events).unwrap().run.status(),
        Status::Completed,
        "events: {events:#?}"
    );
    events
}

fn assert_verify_ships_candidate(engine: &Engine, head: &str, tree: &str) {
    let verify_decision = decision_for(engine, "verify");
    assert_eq!(verify_decision["next"], "review");
    assert_eq!(
        verify_decision["inputs"]["verified_candidate"],
        json!({"head": head, "tree": tree})
    );
    let ship_decision = decision_for(engine, "ship");
    assert_eq!(ship_decision["inputs"]["dirty_worktrees"], json!(false));
}

fn decision_for(engine: &Engine, from_phase: &str) -> Value {
    decisions(engine)
        .into_iter()
        .find(|d| d["from"] == from_phase)
        .unwrap()
}

/// Minimal `forge-driver/v1` shell script that runs `body` before reporting
/// `result_word`.
pub(in crate::engine) fn driver_script(body: &str, result_word: &str) -> String {
    format!(
        r#"
read -r hello
printf '%s\n' '{{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"test","version":"1","supports":[]}}'
read -r start
effect_id=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
attempt_id=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '{{"proto":"forge-driver/v1","msg_id":"accepted","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}}\n' "$effect_id" "$attempt_id"
{body}
printf '{{"proto":"forge-driver/v1","msg_id":"result","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"{result_word}"}},"error":null}}\n' "$effect_id" "$attempt_id"
read -r done
"#
    )
}

/// Compile a real bundle (`verify` -> `review` -> `ship` -> `done`) with
/// optional `snapshot` declaration on `verify`.
pub(in crate::engine) fn compile_verify_bundle(
    bundle_dir: &Path,
    verify_body: &str,
    snapshot: Option<Value>,
) -> Bundle {
    std::fs::write(bundle_dir.join("role.md"), "# role\n").unwrap();
    std::fs::write(
        bundle_dir.join("policy.json"),
        json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["verify", "review", "ship", "done", "stop"],
            "initial": "verify",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "VERIFIED", "from": "verify", "result": "pass", "next": "review", "reason": "verified"},
                {"id": "VERIFY_FAIL", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "failed"},
                {"id": "REVIEWED", "from": "review", "result": "clean", "next": "ship", "reason": "clean"},
                {"id": "SHIPPED", "from": "ship", "result": "shipped", "next": "done", "reason": "shipped"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut verify_seat = json!({
        "results": ["pass", "fail"],
        "class": "work",
        "role": "role.md",
        "driver": {"command": ["sh", "-c", driver_script(verify_body, "pass")]}
    });
    if let Some(cfg) = snapshot {
        verify_seat["snapshot"] = cfg;
    }
    let bundle_json = json!({
        "name": "snapshot-test",
        "policy": "policy.json",
        "protected_phase": "review",
        "seats": {
            "verify": verify_seat,
            "review": {
                "results": ["clean"],
                "class": "work",
                "role": "role.md",
                "driver": {"command": ["sh", "-c", driver_script("", "clean")]}
            },
            "ship": {
                "results": ["shipped"],
                "class": "work",
                "role": "role.md",
                "driver": {"command": ["sh", "-c", driver_script("", "shipped")]}
            }
        }
    });
    std::fs::write(bundle_dir.join("bundle.json"), bundle_json.to_string()).unwrap();
    let root = workspace_root();
    let mut compiled =
        Bundle::compile_with(bundle_dir, &root.join("agents"), &root.join("adapters")).unwrap();
    for phase in ["verify", "review", "ship"] {
        compiled.seats.get_mut(phase).unwrap().gate = GateAssessment::AllGate;
    }
    compiled
}

pub(in crate::engine) fn start_engine(bundle: Bundle, db: &Path, repo: &Path) -> Engine {
    let store = Store::open(db).unwrap();
    Engine::start(
        store,
        bundle,
        "snapshot integration",
        Some(repo.to_path_buf()),
    )
    .unwrap()
}

fn folded_state(engine: &Engine) -> RunState {
    let events = engine.store.load(&engine.run_id).unwrap();
    fold(&events).unwrap()
}

fn decisions(engine: &Engine) -> Vec<Value> {
    engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .into_iter()
        .filter(|e| e.event_type == EventType::TransitionDecided)
        .map(|e| e.payload)
        .collect()
}

#[test]
fn dirty_tree_refusal_remains_intact_when_snapshot_is_omitted() {
    own_engine!();
    let (dir, bundle_dir, repo, base_head) = new_committed_fixture();
    std::fs::write(repo.join("uncommitted.txt"), "dirty work\n").unwrap();

    let engine = drive_bundle(dir.path(), &bundle_dir, &repo, "", None);
    let folded = folded_state(&engine);
    assert_eq!(folded.run.status(), Status::AwaitingOperator);
    assert_eq!(folded.phase.as_deref(), Some("verify"));
    let decided = decisions(&engine);
    assert_eq!(decided.len(), 1);
    assert!(decided[0]["next"].is_null());
    assert_eq!(decided[0]["problem"], "verification candidate is dirty");
    assert_eq!(git_head(&repo).as_deref(), Some(base_head.as_str()));
}

#[test]
fn opt_in_snapshot_commits_cleanly_isolates_tmpdir_and_binds_head_through_ship() {
    own_engine!();
    let (dir, bundle_dir, repo, base_head) = new_committed_fixture();
    let tmp_log = dir.path().join("verify-tmpdir.log");
    std::fs::write(repo.join("base.txt"), "updated\n").unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/deliverable.rs"), "pub fn ok() {}\n").unwrap();

    for scratch in [
        ".forge/results/prior.json",
        ".brokkr/state/local.db",
        ".tmp/sparse-dummy.bin",
        ".pytest-tmp/test0/cache.dat",
        "build/.tmp/cache",
        "custom-scratch/ignore.me",
    ] {
        let p = repo.join(scratch);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "scratch\n").unwrap();
    }

    let verify_body = format!(
        r#"
test -n "$TMPDIR" && test -d "$TMPDIR" || exit 11
test "$TMPDIR" = "$TMP" && test "$TMPDIR" = "$TEMP" || exit 12
printf 'transient-payload' > "$TMPDIR/verify-dummy.bin"
printf '%s\n' "$TMPDIR" > '{log}'
"#,
        log = tmp_log.display()
    );
    let engine = drive_bundle(
        dir.path(),
        &bundle_dir,
        &repo,
        &verify_body,
        Some(json!({"ignore": ["custom-scratch/"]})),
    );
    complete_events(&engine);
    let GitCandidate::Present {
        head: new_head,
        tree: new_tree,
    } = git_candidate(&repo)
    else {
        panic!("expected snapshot candidate commit");
    };
    assert_ne!(new_head, base_head);

    assert_verify_ships_candidate(&engine, &new_head, &new_tree);

    let author = git_ok(&repo, &["log", "-1", "--format=%an|%ae"]);
    assert_eq!(
        author,
        format!("{DEFAULT_AUTHOR_NAME}|{DEFAULT_AUTHOR_EMAIL}")
    );

    let tracked: Vec<String> = git_ok(&repo, &["ls-tree", "-r", "--name-only", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(tracked, vec!["base.txt", "src/deliverable.rs"]);

    let recorded_tmp = PathBuf::from(std::fs::read_to_string(&tmp_log).unwrap().trim());
    let canonical_repo = std::fs::canonicalize(&repo).unwrap();
    assert!(
        !recorded_tmp.starts_with(&canonical_repo) && !recorded_tmp.starts_with(&repo),
        "verify TMPDIR must be outside worktree: {}",
        recorded_tmp.display()
    );
    assert!(
        !recorded_tmp.exists(),
        "isolated verify TMPDIR must be cleaned up after the step: {}",
        recorded_tmp.display()
    );
}

#[test]
fn opt_in_snapshot_is_idempotent_noop_when_tree_is_already_clean() {
    own_engine!();
    let (dir, bundle_dir, repo, base_head) = new_committed_fixture();
    let GitCandidate::Present {
        tree: base_tree, ..
    } = git_candidate(&repo)
    else {
        panic!("expected clean base candidate commit");
    };

    let engine = drive_bundle(dir.path(), &bundle_dir, &repo, "", Some(json!(true)));
    complete_events(&engine);
    assert_eq!(git_head(&repo).as_deref(), Some(base_head.as_str()));
    assert_eq!(git_ok(&repo, &["rev-list", "--count", "HEAD"]), "1");
    let verify_decision = decision_for(&engine, "verify");
    assert_eq!(
        verify_decision["inputs"]["verified_candidate"],
        json!({"head": base_head, "tree": base_tree})
    );
}

#[test]
fn transient_tmpdir_files_never_enter_git_tree_while_worktree_leaks_still_park() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let bundle_dir = dir.path().join("bundle-clean");
    let repo = dir.path().join("repo-clean");
    let tmp_log = dir.path().join("clean-tmpdir.log");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    std::fs::create_dir_all(&repo).unwrap();

    let base_head = git_commit(&repo, "base");
    let verify_body = format!(
        r#"
dd if=/dev/zero of="$TMPDIR/sparse.bin" bs=1 count=0 seek=1048576 2>/dev/null || printf 'x' > "$TMPDIR/sparse.bin"
printf '%s\n' "$TMPDIR" > '{log}'
"#,
        log = tmp_log.display()
    );
    // Even WITHOUT snapshot enabled, verify's isolated TMPDIR keeps transient files out of the tree.
    let engine = drive_bundle(dir.path(), &bundle_dir, &repo, &verify_body, None);

    complete_events(&engine);
    assert_eq!(git_head(&repo).as_deref(), Some(base_head.as_str()));
    assert!(git_ok(&repo, &["status", "--porcelain", "--untracked-files=all"]).is_empty());
    let recorded_tmp = PathBuf::from(std::fs::read_to_string(&tmp_log).unwrap().trim());
    assert!(!recorded_tmp.exists());

    // Conversely, a non-scratch file leaked directly into the worktree during verify MUST still park.
    let leak_bundle_dir = dir.path().join("bundle-leak");
    let leak_repo = dir.path().join("repo-leak");
    std::fs::create_dir_all(&leak_bundle_dir).unwrap();
    std::fs::create_dir_all(&leak_repo).unwrap();
    git_commit(&leak_repo, "base");

    let leak_bundle = compile_verify_bundle(
        &leak_bundle_dir,
        "printf 'leaked' > leaked-artifact.txt",
        Some(json!(true)),
    );
    let mut leak_engine = start_engine(leak_bundle, &dir.path().join("leak.db"), &leak_repo);
    leak_engine.drive().unwrap();

    assert_eq!(
        folded_state(&leak_engine).run.status(),
        Status::AwaitingOperator
    );
    let verify_decision = decisions(&leak_engine)
        .into_iter()
        .find(|d| d["from"] == "verify")
        .unwrap();
    assert!(verify_decision["next"].is_null());
    assert_eq!(
        verify_decision["problem"],
        "verification candidate is dirty"
    );
}

#[test]
fn snapshot_failure_on_non_git_workdir_fails_attempt_before_running_verify_driver() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let bundle_dir = dir.path().join("bundle");
    let non_repo = dir.path().join("not-a-repo");
    let marker = dir.path().join("verify-ran.marker");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    std::fs::create_dir_all(&non_repo).unwrap();

    let body = format!("printf 'ran' > '{}'", marker.display());
    let bundle = compile_verify_bundle(&bundle_dir, &body, Some(json!(true)));
    let mut engine = start_engine(bundle, &dir.path().join("forge.db"), &non_repo);
    engine.drive().unwrap();

    assert!(
        !marker.exists(),
        "verify driver must not run when snapshot fails"
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let failed = events
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .expect("snapshot failure records EffectFailed");
    let error = failed.payload["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("snapshot requires a git worktree"),
        "unexpected error: {error}"
    );
}

#[test]
fn head_reads_scope_safe_directory_only_when_snapshot_opted_in() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_ok(&repo, &["init", "-q"]);

    let plain_dir = dir.path().join("bundle-plain");
    let opted_dir = dir.path().join("bundle-opted");
    std::fs::create_dir_all(&plain_dir).unwrap();
    std::fs::create_dir_all(&opted_dir).unwrap();

    let plain_bundle = compile_verify_bundle(&plain_dir, "true", None);
    let opted_bundle = compile_verify_bundle(&opted_dir, "true", Some(json!(true)));

    let plain_engine = start_engine(plain_bundle, &dir.path().join("plain.db"), &repo);
    let opted_engine = start_engine(opted_bundle, &dir.path().join("opted.db"), &repo);

    assert!(matches!(
        plain_engine.heads,
        crate::engine::heads::HeadReads::Git {
            trust: crate::engine::worktree::GitTrust::Ownership
        }
    ));
    assert!(matches!(
        opted_engine.heads,
        crate::engine::heads::HeadReads::Git {
            trust: crate::engine::worktree::GitTrust::VerifySnapshot
        }
    ));
}

#[test]
fn snapshot_preflight_refuses_filter_and_merge_before_arming_span_and_lock_in_stage() {
    own_engine!();
    // 1. Active clean filter on a tracked file whose byte length stays equal
    //    must be refused in `start_dispatch` BEFORE `arm_observation` runs `git diff`.
    let dir = tempfile::tempdir().unwrap();
    let bundle_dir = dir.path().join("bundle-filter");
    let repo = dir.path().join("repo-filter");
    let filter_marker = dir.path().join("filter-executed.marker");
    let driver_marker = dir.path().join("driver-executed.marker");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    std::fs::create_dir_all(&repo).unwrap();

    let base_head = git_commit(&repo, "base");
    let orig = std::fs::read_to_string(repo.join("base.txt")).unwrap();
    let same_len: String = orig
        .chars()
        .map(|c| if c == '\n' { '\n' } else { 'Z' })
        .collect();
    assert_eq!(same_len.len(), orig.len());
    std::fs::write(repo.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
    let clean_cmd = format!("sh -c 'printf ran > \"{}\"; cat'", filter_marker.display());
    git_ok(
        &repo,
        &["config", "--local", "filter.evil.clean", &clean_cmd],
    );
    std::fs::write(repo.join("base.txt"), same_len).unwrap();

    let body = format!("printf ran > '{}'", driver_marker.display());
    let bundle = compile_verify_bundle(&bundle_dir, &body, Some(json!(true)));
    let mut engine = start_engine(bundle, &dir.path().join("filter.db"), &repo);
    engine.drive().unwrap();

    assert!(
        !filter_marker.exists(),
        "clean filter must never execute during start_dispatch arm_observation"
    );
    assert!(
        !driver_marker.exists(),
        "verify driver must not execute when preflight refuses content filter"
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let failed = events
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .expect("preflight filter refusal records EffectFailed");
    assert!(
        failed.payload["error"]
            .as_str()
            .unwrap_or_default()
            .contains("filter.evil.clean"),
        "unexpected error payload: {:?}",
        failed.payload
    );
    assert_eq!(git_head(&repo).as_deref(), Some(base_head.as_str()));

    // 2. In-progress MERGE_HEAD is refused before arming span or launching driver.
    let merge_bundle_dir = dir.path().join("bundle-merge");
    let merge_repo = dir.path().join("repo-merge");
    std::fs::create_dir_all(&merge_bundle_dir).unwrap();
    std::fs::create_dir_all(&merge_repo).unwrap();
    let merge_base = git_commit(&merge_repo, "base");
    std::fs::write(
        merge_repo.join(".git/MERGE_HEAD"),
        format!("{merge_base}\n"),
    )
    .unwrap();
    let merge_bundle = compile_verify_bundle(&merge_bundle_dir, &body, Some(json!(true)));
    let mut merge_engine = start_engine(merge_bundle, &dir.path().join("merge.db"), &merge_repo);
    merge_engine.drive().unwrap();
    assert!(!driver_marker.exists());
    let merge_failed = merge_engine
        .store
        .load(&merge_engine.run_id)
        .unwrap()
        .into_iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .expect("in-progress MERGE_HEAD records EffectFailed");
    assert!(merge_failed.payload["error"]
        .as_str()
        .unwrap_or_default()
        .contains("MERGE_HEAD"));

    // 3. Pre-existing `.git/index.lock` passes preflight and fails inside `run_snapshot_stage`.
    let lock_bundle_dir = dir.path().join("bundle-lock");
    let lock_repo = dir.path().join("repo-lock");
    std::fs::create_dir_all(&lock_bundle_dir).unwrap();
    std::fs::create_dir_all(&lock_repo).unwrap();
    git_commit(&lock_repo, "base");
    let lock_path = lock_repo.join(".git/index.lock");
    std::fs::write(&lock_path, "held").unwrap();
    let lock_bundle = compile_verify_bundle(&lock_bundle_dir, &body, Some(json!(true)));
    let mut lock_engine = start_engine(lock_bundle, &dir.path().join("lock.db"), &lock_repo);
    lock_engine.drive().unwrap();
    assert!(!driver_marker.exists());
    let lock_failed = lock_engine
        .store
        .load(&lock_engine.run_id)
        .unwrap()
        .into_iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .expect("held index.lock records EffectFailed in run_snapshot_stage");
    assert!(lock_failed.payload["error"]
        .as_str()
        .unwrap_or_default()
        .contains("index lock already held"));
}

#[derive(Clone, Copy)]
enum VerifyArm {
    Effect,
    PostSnapshot,
    SecondStep,
}

fn arm_test_sequence(marker: &Path) -> crate::bundle::SeatBody {
    use crate::bundle::{SeatBody, SeatClass};
    use crate::engine::carry::fixture_tests::single_step;

    let mut first = single_step(
        "first",
        brokkr_protocol::AttemptOutcome::Succeeded {
            result: json!({"result": "pass"}),
        },
    );
    first.class = SeatClass::Gate;
    first.results = vec!["pass".into(), "fail".into()];
    let mut second = first.clone();
    second.name = "second".into();
    let crate::bundle::StepBody::Invocation(crate::bundle::Invocation::Single { command, .. }) =
        &mut second.body
    else {
        unreachable!("fixture builds a single step");
    };
    *command = vec![
        "sh".into(),
        "-c".into(),
        driver_script(&format!("touch '{}'", marker.display()), "pass"),
    ];
    SeatBody::Sequence {
        steps: vec![first, second],
    }
}

fn seed_verify_delta(
    engine: &mut Engine,
    base: &str,
    changed: &str,
) -> crate::engine::gate_read::GateReadRequest {
    use brokkr_core::canonical::sha256_hex;
    use brokkr_core::gate_read::GateReadPlan;

    use crate::engine::gate_read::GateReadRequest;

    engine.drive_once().unwrap();
    let state = folded_state(engine);
    let events = engine.store.load(&engine.run_id).unwrap();
    let plan = GateReadPlan::Delta {
        since_head: base.to_string(),
        current_head: changed.to_string(),
        changed_files: vec!["changed.txt".into()],
        changed_files_total: 1,
        standing_findings: Vec::new(),
        carried_findings: Vec::new(),
    };
    let request = GateReadRequest::new(plan, &events, "verify-effect", state.seq + 1);
    let input = engine
        .seat_input_with_gate_read(&state, "verify", "verify-effect", Some(&request))
        .unwrap();
    engine
        .store
        .append_next(
            &engine.run_id,
            EventType::EffectRequested,
            json!({
                "effect_id": "verify-effect",
                "phase": "verify",
                "seat": "verify",
                "idempotency_key": "verify-key",
                "input_digest": sha256_hex(&input),
                "gate_read": request.plan.to_record(),
            }),
            None,
            None,
        )
        .unwrap();
    request
}

/// Seed a durable request, then edit at an actual span's HEAD read. The live
/// dispatch check sees a clean tree and the edit leaves the planned HEAD alone.
fn dirty_at_verify_arm(arm: VerifyArm) {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::engine::heads::HeadReads;

    let (dir, bundle_dir, repo, base) = new_committed_fixture();
    let changed = git_commit(&repo, "changed");
    let driver_marker = dir.path().join("driver-ran");
    let body = format!("touch '{}'", driver_marker.display());
    let mut bundle = compile_verify_bundle(
        &bundle_dir,
        &body,
        matches!(arm, VerifyArm::PostSnapshot).then_some(json!(true)),
    );
    let arm_read = match arm {
        VerifyArm::Effect => 2,
        VerifyArm::PostSnapshot => 3,
        VerifyArm::SecondStep => {
            bundle.seats.get_mut("verify").unwrap().body = arm_test_sequence(&driver_marker);
            4
        }
    };
    let mut engine = start_engine(bundle, &dir.path().join("armed-gate.db"), &repo);
    let request = seed_verify_delta(&mut engine, &base, &changed);

    let reads = AtomicUsize::new(0);
    engine.heads = HeadReads::Scripted(Box::new(move |repo| {
        if reads.fetch_add(1, Ordering::SeqCst) + 1 == arm_read {
            std::fs::write(repo.join("changed.txt"), "edited during arm").unwrap();
        }
        git_head(repo)
    }));
    assert_eq!(
        engine.drive().unwrap().state.run.status(),
        Status::AwaitingOperator
    );
    assert!(!driver_marker.exists());
    assert_eq!(git_head(&repo), Some(changed.clone()));
    let patch = request.patch_path(&engine.run_local(), "verify-effect");
    assert_eq!(patch.exists(), !matches!(arm, VerifyArm::Effect));
    let refusal = engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    assert_eq!(
        refusal.payload["reason"],
        format!("delta gate_read planned for clean HEAD {changed}, but worktree is now dirty or unreadable; refusing stale delta dispatch (decision 0109)")
    );
}

#[test]
fn gate_read_effect_patch_preparation_refuses_worktree_dirtied_while_arming() {
    own_engine!();
    dirty_at_verify_arm(VerifyArm::Effect);
}

#[test]
fn gate_read_post_snapshot_rearm_refuses_worktree_dirtied_while_rearming() {
    own_engine!();
    dirty_at_verify_arm(VerifyArm::PostSnapshot);
}

#[test]
fn gate_read_sequence_refuses_the_next_step_when_the_tree_becomes_dirty() {
    own_engine!();
    dirty_at_verify_arm(VerifyArm::SecondStep);
}

#[test]
fn gate_read_full_fallback_also_preflights_the_armed_tree_diff() {
    own_engine!();
    let (dir, bundle_dir, repo, _) = new_committed_fixture();
    std::fs::write(repo.join(".gitattributes"), "base.txt filter=record\n").unwrap();
    git_ok(&repo, &["add", ".gitattributes"]);
    git_ok(&repo, &["commit", "-qm", "declare clean filter"]);
    let marker = dir.path().join("filter-ran");
    let filter = format!(
        "sh -c 'cat >/dev/null; touch \"{}\"; echo base'",
        marker.display()
    );
    git_ok(&repo, &["config", "filter.record.clean", &filter]);
    std::fs::write(repo.join("base.txt"), "EDIT").unwrap();

    let mut bundle = compile_verify_bundle(&bundle_dir, "", None);
    bundle.seats.get_mut("verify").unwrap().gate_read =
        Some(serde_json::from_value(json!({"mode": "delta"})).unwrap());
    let mut engine = start_engine(bundle, &dir.path().join("full-filter.db"), &repo);
    assert_eq!(
        engine.drive().unwrap().state.run.status(),
        Status::AwaitingOperator
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let request = events
        .iter()
        .find(|event| event.event_type == EventType::EffectRequested)
        .unwrap();
    assert_eq!(request.payload["gate_read"]["mode"], "full");
    assert_eq!(request.payload["gate_read"]["worktree_dirty"], true);
    assert!(!marker.exists(), "an opted-in span ran the clean filter");
}

#[test]
fn gate_read_container_guard_observes_the_tree_after_patch_publication() {
    own_engine!();
    let (dir, bundle_dir, repo, base) = new_committed_fixture();
    let changed = git_commit(&repo, "changed");
    let bundle = compile_verify_bundle(&bundle_dir, "", None);
    let mut engine = start_engine(bundle, &dir.path().join("container-gate.db"), &repo);
    engine.boundary = brokkr_core::realms::Boundary::Container;
    let request = seed_verify_delta(&mut engine, &base, &changed);

    engine.drive().unwrap();
    let patch = request.patch_path(&engine.run_local(), "verify-effect");
    assert!(std::fs::read_to_string(patch).unwrap().contains("+changed"));
    let events = engine.store.load(&engine.run_id).unwrap();
    let terminal = events
        .iter()
        .find(|event| {
            event.payload["effect_id"] == "verify-effect"
                && matches!(
                    event.event_type,
                    EventType::EffectSucceeded
                        | EventType::EffectFailed
                        | EventType::EffectIndeterminate
                )
        })
        .unwrap();
    assert_eq!(
        terminal.event_type,
        EventType::EffectSucceeded,
        "{terminal:?}"
    );
    assert_eq!(terminal.payload["result"]["result"], "pass");
}

/// Finding 10 (MEDIUM): A linked-worktree boxed `verify` seat with
/// `snapshot: true` on a dirty tree runs `snapshot::run`, resyncs its staged
/// private Git store to post-snapshot HEAD `S`, and completes cleanly through
/// `ship` without spuriously failing `StoreError::Moved`.
#[test]
fn linked_worktree_boxed_verify_with_snapshot_sees_post_snapshot_head_and_completes() {
    own_engine!();
    let (dir, bundle_dir, repo, base_head) = new_committed_fixture();
    // Canonical, so the secrets store's configured path leads to itself
    // where the temporary directory is reached through a link (macOS `/var`).
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let wt = root.join("linked-wt");
    git_ok(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "verify-snap-branch",
            wt.to_str().unwrap(),
        ],
    );
    std::fs::write(wt.join("deliverable.txt"), "dirty deliverable\n").unwrap();

    let mut compiled = compile_verify_bundle(&bundle_dir, "true", Some(json!(true)));
    compiled.boundary = brokkr_core::realms::Boundary::Namespace;
    for seat in ["verify", "review", "ship"] {
        compiled.sites.entry(seat.into()).or_default().hands =
            crate::bundle::HandsState::Hands(brokkr_hands::hands::HandsSpec::default());
    }
    let mut engine = start_engine(compiled, &root.join("linked-snap.db"), &wt);
    let secrets = root.join("linked-snap-secrets.env");
    std::fs::write(&secrets, "").unwrap();
    engine.pin_kept_store(secrets.clone(), secrets, false);
    let engine = drive_started(engine);

    let events = complete_events(&engine);
    let GitCandidate::Present {
        head: new_head,
        tree: new_tree,
    } = git_candidate(&wt)
    else {
        panic!("expected linked snapshot candidate commit");
    };
    assert_ne!(new_head, base_head);
    let verify_succeeded = events
        .iter()
        .find(|e| {
            e.event_type == EventType::EffectSucceeded
                && e.payload["result"]["result"] == json!("pass")
        })
        .expect("verify must emit EffectSucceeded");
    assert_eq!(
        verify_succeeded.payload["result"]["covered"]["head"],
        json!(new_head),
        "verify gate span must observe post-snapshot HEAD from the resynced private store, not stale pre-snapshot HEAD"
    );
    assert_verify_ships_candidate(&engine, &new_head, &new_tree);
    assert_eq!(
        git_ok(&repo, &["rev-parse", "refs/heads/verify-snap-branch"]),
        new_head
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Ordinary,
    Protected,
    Gate,
    Container,
}

#[derive(Clone, Copy)]
enum Outcome {
    Plain,
    Checked,
    Covered,
    Refused(&'static str),
}

// Dispatch fixtures from a45595b5cd, before AttemptPlan. A tracked edit
// alone cannot distinguish the gate span from the container's full tree.
#[test]
fn dispatch_observation_preserves_journal_and_replay() {
    use Outcome::{Checked, Covered, Plain, Refused};

    let tracked = Refused("base.txt");
    for (mode, clean, edit, create) in [
        (Mode::Ordinary, Plain, Plain, Plain),
        (Mode::Protected, Checked, tracked, Checked),
        (Mode::Gate, Covered, tracked, Covered),
        (Mode::Container, Plain, tracked, Refused("untracked.txt")),
    ] {
        check_dispatch(mode, "", clean);
        check_dispatch(mode, "echo edit >> base.txt", edit);
        check_dispatch(mode, "echo x > untracked.txt", create);
    }
}

fn check_dispatch(mode: Mode, body: &str, outcome: Outcome) {
    use crate::bundle::WorkSite;
    use brokkr_core::fold::{Cursor, ParkReason, Run};
    use brokkr_core::realms::Boundary;
    use brokkr_protocol::native_controls::Access;

    let (dir, bundle_dir, repo, head) = new_committed_fixture();
    let mut bundle = compile_verify_bundle(&bundle_dir, body, Some(json!(true)));
    if mode != Mode::Gate {
        bundle.seats.get_mut("verify").unwrap().gate =
            GateAssessment::ContainsWork(WorkSite::seat());
    }
    if mode == Mode::Protected {
        bundle.protected_phases.push("verify".into());
    }
    let mut engine = start_engine(bundle, &dir.path().join("dispatch.db"), &repo);
    if mode == Mode::Container {
        engine.boundary = Boundary::Container;
        engine.bundle.sites.get_mut("verify").unwrap().access = Some(Access::ReadOnly);
    }
    // Enter, request, then execute through the post-snapshot rearm.
    for _ in 0..3 {
        engine.drive_once().unwrap();
    }
    let events = engine.store.load(&engine.run_id).unwrap();
    let replay = engine
        .replay
        .caught_up(&mut engine.store, &engine.run_id)
        .unwrap();
    let [_, _, request, start, end] = events.as_slice() else {
        panic!("unexpected dispatch journal for {mode:?} {body}: {events:?}");
    };
    let effect = request.payload["effect_id"].as_str().unwrap();
    let attempt = start.attempt_id.as_deref().unwrap();
    let expected_start = dispatch_event(
        request,
        start,
        attempt,
        EventType::EffectStarted,
        json!({
            "agents_md": {"status": "absent"},
            "effect_id": effect,
            "attempt_id": attempt,
            "driver": "sh"
        }),
    );
    let mut payload = json!({"effect_id": effect, "attempt_id": attempt});
    let (kind, cursor) = match outcome {
        Outcome::Refused(path) => {
            payload["reason"] = json!(format!(
                r#"GATE-CHANGED-TREE {{"omitted":0,"paths":["{path}"]}}; driver stderr: empty"#
            ));
            (
                EventType::EffectIndeterminate,
                Cursor::Park {
                    reason: ParkReason::GateChangedTree,
                },
            )
        }
        Outcome::Plain | Outcome::Checked | Outcome::Covered => {
            let mut result = json!({"result": "pass"});
            if matches!(outcome, Outcome::Checked) {
                result["checked_head"] = json!(head);
            }
            if matches!(outcome, Outcome::Covered) {
                result["covered"] = json!({"kind":"head", "head":head, "dirty":true});
            }
            payload["authored"] = json!("engine");
            payload["result"] = result.clone();
            (
                EventType::EffectSucceeded,
                Cursor::Decide {
                    effect_id: effect.into(),
                    result,
                },
            )
        }
    };
    // A short-lived driver may finish between resource samples (0112).
    if let Some(usage) = end.payload.get("usage") {
        payload["usage"] = usage.clone();
    }
    let expected_end = dispatch_event(&expected_start, end, attempt, kind, payload);
    assert_eq!(
        serde_json::to_string(&events[3..]).unwrap(),
        serde_json::to_string(&[&expected_start, &expected_end]).unwrap(),
        "{mode:?} {body}"
    );
    let expected = RunState {
        seq: expected_end.seq,
        last_hash: expected_end.event_hash,
        run: Run::Running(cursor),
        last_result: expected_end.payload.get("result").cloned(),
        ..fold(&events[..3]).unwrap()
    };
    assert_eq!(replay, expected, "{mode:?} {body}");
    assert_eq!(fold(&events).unwrap(), expected, "{mode:?} {body}");
}

// Bind the fixture to this run's generated IDs and timestamps. Recompute
// both hashes so the byte comparison includes the causal and hash links.
fn dispatch_event(
    previous: &EventEnvelope,
    observed: &EventEnvelope,
    attempt: &str,
    event_type: EventType,
    payload: Value,
) -> EventEnvelope {
    EventEnvelope {
        run_id: previous.run_id.clone(),
        seq: previous.seq + 1,
        event_id: observed.event_id.clone(),
        event_schema_version: 1,
        event_type,
        payload,
        causation_id: Some(previous.event_id.clone()),
        correlation_id: previous.run_id.clone(),
        attempt_id: Some(attempt.into()),
        recorded_at: observed.recorded_at.clone(),
        previous_hash: previous.event_hash.clone(),
        event_hash: String::new(),
    }
    .sealed()
}
