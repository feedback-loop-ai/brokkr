//! Decision 0138 Ruling 7 (Slice 2 / #851) runtime tests: attempt staging,
//! fail-closed linked-worktree admission, parallel sibling worktree admission
//! without shared `common_dir` conflict, post-attempt promotion, concurrent
//! host-move refusal, unsettled-cleanup refusal, and rollback cleanup.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use brokkr_core::worktree::{CommitOid, TreeEntryId, TreeKey, TreeState};
use brokkr_hands::hands::{git_facts, HandsSpec, ScopeRefusal, StoreError};
use brokkr_protocol::process::Unsettled;
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use brokkr_store::{NewTreeRecord, Store};
use serde_json::json;

use super::*;
use crate::bundle::SeatClass;
use crate::bundle::{HandsState, SiteFacts};
use crate::engine::broker::admission::tests::{Coordinated, Host};
use crate::engine::broker::{admission::Target, observed, Attempt};
use crate::engine::sequence::SequenceAt;
use crate::engine::tests::{bundle, driver_command, own_engine, run_sequence, single_body};
use crate::engine::{DriverRun, Engine, Selection};
use brokkr_core::realms::Boundary;

fn run_git_env(cwd: &Path, extra_env: &[(&str, &Path)], args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    for pair in [
        "commit.gpgsign=false",
        "maintenance.auto=false",
        "tag.gpgsign=false",
        "user.name=Host",
        "user.email=host@example.invalid",
    ] {
        cmd.args(["-c", pair]);
    }
    cmd.args(args).current_dir(cwd);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn git");
    if !out.status.success() {
        panic!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    String::from_utf8(out.stdout)
        .expect("utf8 stdout")
        .trim()
        .to_owned()
}

fn prepare_req(
    workdir: &Path,
    run_id: &str,
) -> Result<
    Option<(
        brokkr_hands::hands::GitScope,
        brokkr_hands::hands::SeatGitStore,
    )>,
    PrivateGitError,
> {
    prepare_for_attempt(
        workdir,
        &git_facts(workdir).unwrap(),
        run_id,
        BranchPolicy::RequireBranch,
    )
}

fn git_ok(cwd: &Path, args: &[&str]) -> String {
    run_git_env(cwd, &[], args)
}

fn commit_in_wt_store(wt: &Path, wt_store: &Path, file: &str, msg: &str) {
    std::fs::write(wt.join(file), format!("{msg}\n")).unwrap();
    let envs = [("GIT_DIR", wt_store), ("GIT_WORK_TREE", wt)];
    run_git_env(wt, &envs, &["add", file]);
    run_git_env(wt, &envs, &["commit", "-q", "-m", msg]);
}

fn advance_host_branch(main: &Path, branch: &str, parent: &str, msg: &str) -> String {
    let tree = git_ok(main, &["rev-parse", "HEAD^{tree}"]);
    let tip = git_ok(main, &["commit-tree", &tree, "-p", parent, "-m", msg]);
    git_ok(main, &["update-ref", branch, &tip]);
    tip
}

fn expect_ran(run: DriverRun) -> AttemptReport {
    match run {
        DriverRun::Ran(report) => report,
        DriverRun::SpawnFailed(err) => panic!("expected Ran, got SpawnFailed({err})"),
    }
}

fn succeeded_report() -> AttemptReport {
    let outcome = AttemptOutcome::Succeeded {
        result: json!({"result": "complete"}),
    };
    AttemptReport {
        accepted: true,
        cleanup: Cleanup::Settled,
        outcome,
        refused: None,
        refusal: None,
        session_ref: None,
        checkpoints: vec![],
        stderr: "".into(),
        accepted_idempotency_key: None,
        transport_limit_exceeded: false,
        deadline_killed: false,
        usage: None,
    }
}

struct LinkedFixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    main: PathBuf,
    wt_a: PathBuf,
    wt_b: PathBuf,
    base_oid: String,
}

impl LinkedFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("canonicalize tempdir");
        let main = root.join("origin");
        std::fs::create_dir(&main).expect("create origin dir");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "Host"],
            &["config", "user.email", "host@example.invalid"],
            &["config", "commit.gpgsign", "false"],
        ] {
            git_ok(&main, args);
        }
        std::fs::write(main.join("base.txt"), "base\n").unwrap();
        git_ok(&main, &["add", "base.txt"]);
        git_ok(&main, &["commit", "-q", "-m", "base"]);
        let base_oid = git_ok(&main, &["rev-parse", "HEAD"]);

        let wt_a = root.join("wt-a");
        let wt_b = root.join("wt-b");
        for (branch, path) in [("brokkr/entry-1", &wt_a), ("brokkr/entry-2", &wt_b)] {
            git_ok(
                &main,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    branch,
                    path.to_str().unwrap(),
                ],
            );
        }
        Self {
            _dir: dir,
            root,
            main,
            wt_a,
            wt_b,
            base_oid,
        }
    }

    fn stage_engine(&self, label: &str, run_id: &str, policy: BranchPolicy) -> (Engine, PathBuf) {
        let mut engine =
            self.boxed_engine(&self.wt_a, &self.root.join(format!("{label}.db")), label);
        let staged =
            prepare_for_attempt(&self.wt_a, &git_facts(&self.wt_a).unwrap(), run_id, policy)
                .unwrap()
                .unwrap();
        let path = staged.1.store_path().to_path_buf();
        engine.attempt.private_git = Some(staged);
        (engine, path)
    }

    fn boxed_engine(&self, workdir: &Path, db: &Path, label: &str) -> Engine {
        let store = Store::open(db).unwrap();
        let bdir = self.root.join(format!("bundle-{label}"));
        std::fs::create_dir_all(&bdir).unwrap();
        let mut built = bundle(&bdir, single_body(vec!["true".into()]));
        built.boundary = Boundary::Namespace;
        built.sites.insert(
            "work".into(),
            SiteFacts {
                hands: HandsState::Hands(HandsSpec::default()),
                ..SiteFacts::default()
            },
        );
        let mut eng =
            Engine::start(store, built, "Feature: slice2", Some(workdir.to_path_buf())).unwrap();
        let secrets = self.root.join(format!("secrets-{label}.env"));
        std::fs::write(&secrets, "").unwrap();
        eng.pin_kept_store(secrets.clone(), secrets, false);
        eng
    }
}

#[test]
fn prepare_for_attempt_handles_primary_non_git_valid_linked_and_fail_closed_cases() {
    let fx = LinkedFixture::new();

    let plain = fx.root.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(prepare_req(&plain, "run-1").unwrap().is_none());

    assert!(prepare_req(&fx.main, "run-1").unwrap().is_none());

    let (scope, store) = prepare_req(&fx.wt_a, "run-1")
        .unwrap()
        .expect("linked worktree stages private store");
    assert_eq!(scope.workspace, fx.wt_a);
    assert!(store.store_path().join("worktrees/wt-a").is_dir());
    assert!(!store.store_path().join("worktrees/wt-b").exists());
    let staged_path = store.store_path().to_path_buf();
    let sp = store.store_path().to_path_buf();
    drop(store);
    assert!(!sp.exists());
    assert!(!staged_path.exists());

    let sym_ws = fx.root.join("sym-ws");
    std::fs::create_dir_all(&sym_ws).unwrap();
    symlink(fx.wt_a.join(".git"), sym_ws.join(".git")).unwrap();
    let err = prepare_req(&sym_ws, "run-1").unwrap_err();
    assert!(matches!(
        err,
        PrivateGitError::Scope(ScopeRefusal::SymlinkedGit { .. })
    ));

    let bad_ws = fx.root.join("bad-ws");
    std::fs::create_dir_all(&bad_ws).unwrap();
    for bad in ["garbage\n", "gitdir: \n", "gitdir: a\nb\n"] {
        std::fs::write(bad_ws.join(".git"), bad).unwrap();
        let err = prepare_req(&bad_ws, "run-1").unwrap_err();
        assert!(matches!(
            err,
            PrivateGitError::Scope(ScopeRefusal::MalformedGitFile { .. })
        ));
    }

    let broken_admin = fx.root.join("broken-admin");
    std::fs::create_dir_all(&broken_admin).unwrap();
    let missing_ws = fx.root.join("missing-common-ws");
    std::fs::create_dir_all(&missing_ws).unwrap();
    std::fs::write(
        missing_ws.join(".git"),
        format!("gitdir: {}\n", broken_admin.display()),
    )
    .unwrap();
    let assert_missing_common = || {
        let err = prepare_req(&missing_ws, "run-1").unwrap_err();
        assert!(matches!(
            err,
            PrivateGitError::Scope(ScopeRefusal::MissingCommonDir { .. })
        ));
    };
    assert_missing_common();

    let dummy_common = fx.root.join("dummy-common");
    std::fs::write(&dummy_common, "../..\n").unwrap();
    symlink(&dummy_common, broken_admin.join("commondir")).unwrap();
    assert_missing_common();
    std::fs::remove_file(broken_admin.join("commondir")).unwrap();
    std::fs::write(broken_admin.join("commondir"), "\n").unwrap();
    assert_missing_common();

    let sub = fx.wt_a.join("subdir");
    std::fs::create_dir_all(&sub).unwrap();
    let err = prepare_req(&sub, "run-1").unwrap_err();
    assert!(matches!(
        err,
        PrivateGitError::Scope(ScopeRefusal::Subdirectory { .. })
    ));

    let det = fx.root.join("detached");
    git_ok(
        &fx.main,
        &["worktree", "add", "-q", "--detach", det.to_str().unwrap()],
    );
    let err = prepare_req(&det, "run-1").unwrap_err();
    assert!(matches!(
        err,
        PrivateGitError::Store(StoreError::NoBranch { .. })
    ));
}

#[test]
fn apply_to_single_promotes_commits_refuses_concurrent_move_and_unsettled_cleanup() {
    let fx = LinkedFixture::new();

    let staged = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-s",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let store_path = staged.1.store_path().to_path_buf();
    let mut spawn_failed = DriverRun::SpawnFailed("boom".into());
    apply_to_single(Some(staged), &mut spawn_failed);
    assert!(!store_path.exists());
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid
    );

    let staged = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-ok",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let wt_store = staged.1.store_path().join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, "ok.txt", "ok");
    let seat_tip = git_ok(
        staged.1.store_path(),
        &["rev-parse", "refs/heads/brokkr/entry-1"],
    );
    git_ok(
        staged.1.store_path(),
        &["update-ref", "refs/forge/run-ok", &seat_tip],
    );
    let mut run = DriverRun::Ran(succeeded_report());
    apply_to_single(Some(staged), &mut run);
    let report = expect_ran(run);
    assert!(report.refused.is_none());
    assert!(report.stderr.contains("promoted the seat's commits"));
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        seat_tip
    );
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/forge/run-ok"]),
        seat_tip
    );
    assert_eq!(git_ok(&fx.wt_a, &["status", "--porcelain"]), "");
}

#[test]
fn apply_to_single_refuses_concurrent_move_and_unsettled_cleanup() {
    let fx = LinkedFixture::new();
    let seat_tip = fx.base_oid.clone();
    let staged = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-race",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let wt_store = staged.1.store_path().join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, "race.txt", "race");
    let host_tip = advance_host_branch(
        &fx.main,
        "refs/heads/brokkr/entry-1",
        &seat_tip,
        "host raced",
    );
    let kept_path = staged.1.store_path().to_path_buf();
    let mut run = DriverRun::Ran(succeeded_report());
    apply_to_single(Some(staged), &mut run);
    let report = expect_ran(run);
    assert!(matches!(
        report.refused,
        Some(AttemptOutcome::Failed { ref error }) if error.contains("moved on the host")
    ));
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        host_tip
    );
    let _ = std::fs::remove_dir_all(kept_path);

    let staged = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-live",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let kept_path = staged.1.store_path().to_path_buf();
    let mut report = succeeded_report();
    report.cleanup = Cleanup::Unresolved {
        reason: Unsettled::Group { group: 42 },
    };
    let mut run = DriverRun::Ran(report);
    apply_to_single(Some(staged), &mut run);
    let report = expect_ran(run);
    assert!(matches!(
        report.refused,
        Some(AttemptOutcome::Failed { ref error }) if error.contains("not proven settled")
    ));
    let _ = std::fs::remove_dir_all(kept_path);

    let mut none_run = DriverRun::Ran(succeeded_report());
    apply_to_single(None, &mut none_run);
    let report = expect_ran(none_run);
    assert!(report.refused.is_none());
    assert!(report.stderr.is_empty());
}

/// The engine's startup deadline, which admission gets in full so a loaded
/// host cannot expire these direct admissions before they seal.
const ADMISSION_BOUND: Duration = Duration::from_secs(30);

fn admit_fixture_work(engine: &mut Engine, effect: &str, attempt: &str) -> bool {
    let body = engine.bundle.seats["work"].body.clone();
    let (execution, _) = body.selected(None).unwrap();
    engine
        .admit(
            &Attempt {
                effect,
                attempt,
                site: "work",
            },
            Target {
                body: execution,
                gate: false,
            },
            &Selection::default(),
            Instant::now(),
            ADMISSION_BOUND,
            &observed(),
        )
        .unwrap()
}

#[test]
fn engine_admits_parallel_slice1_sibling_worktrees_with_private_common_and_cleans_up_on_settle() {
    own_engine!();
    let fx = LinkedFixture::new();
    let host = Host::new();
    let _coord = Coordinated::at(host.home());
    let db_a = fx.root.join("a.db");
    let db_b = fx.root.join("b.db");

    for (db, id, wt, branch) in [
        (&db_a, 1_i64, &fx.wt_a, "brokkr/entry-1"),
        (&db_b, 2_i64, &fx.wt_b, "brokkr/entry-2"),
    ] {
        let mut store = Store::open(db).unwrap();
        let key = TreeKey::Entry(TreeEntryId::new(id).unwrap());
        let oid = CommitOid::parse(&fx.base_oid).unwrap();
        store
            .record_worktree(&NewTreeRecord {
                key: &key,
                path: wt,
                realm: "brokkr",
                branch,
                base: &oid,
                state: TreeState::Active,
            })
            .unwrap();
    }

    let mut eng_a = fx.boxed_engine(&fx.wt_a, &db_a, "a");
    let mut eng_b = fx.boxed_engine(&fx.wt_b, &db_b, "b");
    assert!(admit_fixture_work(&mut eng_a, "e1", "a1"));
    assert!(admit_fixture_work(&mut eng_b, "e2", "b1"));

    let common = fx.main.join(".git");
    for eng in [&eng_a, &eng_b] {
        assert!(eng.attempt.private_git.is_some());
        let sealed = eng.attempt.reach.sealed(&HandsSpec::default()).unwrap();
        assert!(sealed.private_common().is_some());
    }

    let store_a = eng_a
        .attempt
        .private_git
        .as_ref()
        .unwrap()
        .1
        .store_path()
        .to_path_buf();
    let store_b = eng_b
        .attempt
        .private_git
        .as_ref()
        .unwrap()
        .1
        .store_path()
        .to_path_buf();
    eng_a.settle("a1", Ok(())).unwrap();
    eng_b.settle("b1", Ok(())).unwrap();
    assert!(!store_a.exists());
    assert!(!store_b.exists());
    assert!(common.is_dir());
}

/// A boxed engine over a workspace whose `.git` is no gitfile, and its
/// journal's path.
fn malformed_gitfile_engine(fx: &LinkedFixture, label: &str) -> (Engine, PathBuf) {
    let bad_ws = fx.root.join("malformed-ws");
    std::fs::create_dir_all(&bad_ws).unwrap();
    std::fs::write(bad_ws.join(".git"), "not-a-gitfile\n").unwrap();
    let db = fx.root.join(format!("{label}.db"));
    (fx.boxed_engine(&bad_ws, &db, label), db)
}

#[test]
fn engine_refuses_malformed_gitfile_before_starting_boxed_driver() {
    own_engine!();
    let fx = LinkedFixture::new();
    let host = Host::new();
    let _coord = Coordinated::at(host.home());
    let (mut eng_bad, _) = malformed_gitfile_engine(&fx, "bad");
    let admitted = admit_fixture_work(&mut eng_bad, "e3", "c1");
    assert!(!admitted, "malformed .git must fail closed at admission");
    assert!(eng_bad.attempt.private_git.is_none());
    let events = eng_bad.store.load(&eng_bad.run_id).unwrap();
    let failed = events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectFailed)
        .expect("admission refusal journals EffectFailed");
    assert!(failed.payload["error"]
        .as_str()
        .unwrap()
        .contains("malformed `.git` gitfile"));
}

fn stage_raced_commit(
    fx: &LinkedFixture,
    run_id: &str,
    file: &str,
) -> (
    brokkr_hands::hands::GitScope,
    brokkr_hands::hands::SeatGitStore,
    String,
) {
    let (scope, store) = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        run_id,
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let wt_store = store.store_path().join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, file, file);
    let parent = git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]);
    let raced = advance_host_branch(
        &fx.main,
        "refs/heads/brokkr/entry-1",
        &parent,
        &format!("host raced {file}"),
    );
    (scope, store, raced)
}

fn assert_failed_without_success(engine: &Engine, cause: &str) {
    use brokkr_core::EventType::{EffectFailed, EffectIndeterminate, EffectSucceeded};

    let events = engine.store.load(&engine.run_id).unwrap();
    assert!(
        events.iter().any(
            |e| matches!(e.event_type, EffectFailed | EffectIndeterminate)
                && e.payload["error"]
                    .as_str()
                    .or_else(|| e.payload["reason"].as_str())
                    .is_some_and(|reason| reason.contains(cause))
        ),
        "expected the attempted run to fail with {cause:?}: {events:?}"
    );
    assert!(!events.iter().any(|e| e.event_type == EffectSucceeded));
}

fn indeterminate_event(engine: &Engine) -> brokkr_core::envelope::EventEnvelope {
    let events = engine.store.load(&engine.run_id).unwrap();
    events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectIndeterminate)
        .cloned()
        .unwrap_or_else(|| panic!("expected an indeterminate attempt: {events:?}"))
}

fn moved_heads(engine: &Engine) -> MovedHead {
    let event = indeterminate_event(engine);
    let reason = event.payload["reason"].as_str().unwrap();
    gate_moved_head::decode(reason)
        .unwrap_or_else(|| panic!("expected GATE-MOVED-HEAD, got {reason}"))
        .unwrap()
}

#[test]
fn sequence_refuses_completion_on_concurrent_host_branch_move() {
    let fx = LinkedFixture::new();
    let outcome = AttemptOutcome::Succeeded {
        result: json!({"result": "complete", "notes": "ok"}),
    };
    let db_seq = fx.root.join("seq.db");
    let mut eng_seq = fx.boxed_engine(&fx.wt_a, &db_seq, "seq");
    let (scope_s, store_s, raced_s) = stage_raced_commit(&fx, "run-seq", "seq.txt");
    let kept_s = store_s.store_path().to_path_buf();
    eng_seq.attempt.private_git = Some((scope_s, store_s));
    let cmd_s = driver_command("eff-s", "att-s", outcome.clone());
    let (step, seq_input) =
        single_seq_fixture(&fx.root, "do", SeatClass::Work, cmd_s, "seq-result.json");
    run_private_sequence(&mut eng_seq, ["eff-s", "att-s"], &[step], &seq_input);
    assert_failed_without_success(&eng_seq, "moved on the host");
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        raced_s
    );
    let _ = std::fs::remove_dir_all(kept_s);
}

fn try_private_panel(
    engine: &mut Engine,
    root: &Path,
    [effect, attempt]: [&str; 2],
    class: SeatClass,
    command: Vec<String>,
) -> Result<(), crate::engine::EngineError> {
    use crate::bundle::{Aggregate, MemberLaw, PanelMember};
    use crate::engine::panel::PanelAt;
    use crate::engine::tests::run_panel;

    let role = PathBuf::from("role.md");
    let member = PanelMember {
        name: "m1".into(),
        role_path: role.clone(),
        command,
        candidates: Vec::new(),
        written: Vec::new(),
        class,
        law: MemberLaw::open(),
    };
    let input = json!({
        "phase": "work",
        "context": {},
        "members": {
            "m1": {
                "role_path": role,
                "result_path": root.join(format!("{attempt}-result.json"))
            }
        }
    });
    run_panel(
        engine,
        &PanelAt::new(effect, attempt, "work", class == SeatClass::Gate),
        &[member],
        Aggregate::UnanimousPass,
        &input,
        10,
        &Selection::default(),
    )
}

fn run_private_panel(
    engine: &mut Engine,
    root: &Path,
    ids: [&str; 2],
    class: SeatClass,
    command: Vec<String>,
) {
    try_private_panel(engine, root, ids, class, command).unwrap();
}

#[test]
fn gate_panel_refuses_a_private_head_move_before_aggregation() {
    use brokkr_core::EventType::EffectSucceeded;

    let fx = LinkedFixture::new();
    for (label, moved) in [("panel-clean", false), ("panel-moved", true)] {
        let (mut eng, path) = fx.stage_engine(label, label, BranchPolicy::AllowDetached);
        let _ = eng.begin_effect_span(true, true, false);
        let mut command = driver_command(
            label,
            label,
            AttemptOutcome::Succeeded {
                result: json!({"result": "pass"}),
            },
        );
        let admin = path.join("worktrees/wt-a");
        let tip_file = fx.root.join("gate-tip");
        if moved {
            let commit = private_commit_prelude(&fx.wt_a, &admin, "base.txt", label);
            command = with_driver_prelude(
                command,
                &format!("{commit}; git rev-parse HEAD > '{}'", tip_file.display()),
            );
        }
        run_private_panel(&mut eng, &fx.root, [label, label], SeatClass::Gate, command);

        if moved {
            assert_eq!(
                moved_heads(&eng),
                MovedHead {
                    head_at_start: Some(fx.base_oid.clone()),
                    head_at_end: Some(std::fs::read_to_string(&tip_file).unwrap().trim().into()),
                }
            );
        } else {
            let events = eng.store.load(&eng.run_id).unwrap();
            let success = events
                .iter()
                .find(|e| e.event_type == EffectSucceeded)
                .unwrap_or_else(|| panic!("expected panel success: {events:#?}"));
            assert_eq!(success.payload["result"]["result"], "pass");
        }
        assert_eq!(git_ok(&fx.wt_a, &["rev-parse", "HEAD"]), fx.base_oid,);
        assert_eq!(
            path.symlink_metadata().unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }
}

#[test]
fn panel_refuses_completion_on_concurrent_host_branch_move() {
    use brokkr_core::EventType::{EffectFailed, EffectIndeterminate};

    let started = [
        AttemptOutcome::Failed {
            error: "member failed".into(),
        },
        AttemptOutcome::Succeeded {
            result: json!({"result": "pass", "notes": "ok"}),
        },
    ];
    for outcome in started {
        assert_panel_refuses_concurrent_host_move(
            driver_command("eff-p", "att-p", outcome),
            EffectIndeterminate,
            "reason",
            "partial_side_effect_beyond_worktree",
        );
    }
    assert_panel_refuses_concurrent_host_move(
        vec!["/brokkr-test-missing-panel-driver".into()],
        EffectFailed,
        "error",
        "pre_session_refusal",
    );
}

fn assert_panel_refuses_concurrent_host_move(
    command: Vec<String>,
    terminal: brokkr_core::EventType,
    problem_key: &str,
    replay_basis: &str,
) {
    let fx = LinkedFixture::new();
    let db_pan = fx.root.join("pan.db");
    let mut eng_pan = fx.boxed_engine(&fx.wt_a, &db_pan, "pan");
    let (scope_p, store_p, raced_p) = stage_raced_commit(&fx, "run-pan", "pan.txt");
    let kept_p = store_p.store_path().to_path_buf();
    eng_pan.attempt.private_git = Some((scope_p, store_p));
    run_private_panel(
        &mut eng_pan,
        &fx.root,
        ["eff-p", "att-p"],
        SeatClass::Work,
        command,
    );
    let pan_events = eng_pan.store.load(&eng_pan.run_id).unwrap();
    let failed_pan = pan_events
        .iter()
        .find(|e| e.event_type == terminal)
        .unwrap_or_else(|| {
            panic!("expected panel to refuse on concurrent host move: {pan_events:#?}")
        });
    assert!(
        failed_pan.payload[problem_key]
            .as_str()
            .unwrap()
            .contains("moved on the host"),
        "unexpected error: {failed_pan:?}"
    );
    assert_eq!(failed_pan.payload["replay"]["basis"], replay_basis);
    assert!(
        failed_pan.payload.get("head").is_some() && failed_pan.payload.get("tree").is_some(),
        "panel promotion failure must close and stamp head/tree span: {failed_pan:?}"
    );
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        raced_p
    );
    let _ = std::fs::remove_dir_all(kept_p);
}

#[test]
fn sequence_promotes_work_step_and_refuses_gate_step_that_commits() {
    let fx = LinkedFixture::new();
    let run_one = |tag: &str, class: SeatClass, file: &str| {
        let db = fx.root.join(format!("{tag}.db"));
        let mut eng = fx.boxed_engine(&fx.wt_a, &db, tag);
        let (scope, store) = prepare_for_attempt(
            &fx.wt_a,
            &git_facts(&fx.wt_a).unwrap(),
            tag,
            BranchPolicy::RequireBranch,
        )
        .unwrap()
        .unwrap();
        let wt_store = store.store_path().join("worktrees/wt-a");
        commit_in_wt_store(&fx.wt_a, &wt_store, file, tag);
        let tip = git_ok(
            store.store_path(),
            &["rev-parse", "refs/heads/brokkr/entry-1"],
        );
        eng.attempt.private_git = Some((scope, store));
        let outcome = AttemptOutcome::Succeeded {
            result: json!({"result": "complete", "notes": "ok"}),
        };
        let cmd = driver_command(&format!("eff-{tag}"), &format!("att-{tag}"), outcome);
        let (step, seq_input) =
            single_seq_fixture(&fx.root, "step", class, cmd, &format!("{tag}-res.json"));
        run_sequence(
            &mut eng,
            &SequenceAt::new(&format!("eff-{tag}"), &format!("att-{tag}"), "work"),
            &[step],
            &seq_input,
            10,
            &Selection::default(),
        )
        .unwrap();
        (eng.store.load(&eng.run_id).unwrap(), tip)
    };

    // A work-class sequence promotes cleanly and succeeds.
    let (work_events, work_tip) = run_one("work-seq", SeatClass::Work, "seq-work.txt");
    assert!(work_events
        .iter()
        .any(|e| e.event_type == brokkr_core::EventType::EffectSucceeded));
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        work_tip
    );

    // A gate-only sequence that commits in the private common dir is refused BEFORE promotion
    // with structured `GATE-MOVED-HEAD` evidence (via `gate_moved_head::encode`),
    // leaving the host branch at baseline (`work_tip`).
    let (gate_events, gate_tip) = run_one("gate-seq", SeatClass::Gate, "seq-gate.txt");
    assert!(!gate_events
        .iter()
        .any(|e| e.event_type == brokkr_core::EventType::EffectSucceeded));
    let gate_indet = gate_events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectIndeterminate)
        .expect("gate-only sequence HEAD move must journal EffectIndeterminate");
    let gate_reason = gate_indet.payload["reason"].as_str().unwrap();
    let decoded: brokkr_core::gate_moved_head::MovedHead =
        brokkr_core::gate_moved_head::decode(gate_reason)
            .expect("reason must carry GATE-MOVED-HEAD marker")
            .expect("evidence must decode cleanly");
    assert_eq!(decoded.head_at_start.as_deref(), Some(work_tip.as_str()));
    assert_eq!(decoded.head_at_end.as_deref(), Some(gate_tip.as_str()));
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        work_tip,
        "gate-only sequence must NEVER advance the host branch before refusing"
    );
}

#[test]
fn panel_unsettled_member_preserves_store_without_promoting_and_lets_caller_park() {
    let fx = LinkedFixture::new();
    let db = fx.root.join("pan-unsettled.db");
    let mut eng = fx.boxed_engine(&fx.wt_a, &db, "pan-unsettled");
    let (scope, store) = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-pan-u",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let wt_store = store.store_path().join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, "unsettled.txt", "unsettled");
    let kept_path = store.store_path().to_path_buf();
    eng.attempt.private_git = Some((scope, store));
    let mut report = succeeded_report();
    report.cleanup = Cleanup::Unresolved {
        reason: Unsettled::Group { group: 77 },
    };
    let kept = *eng
        .promote_panel_private_git(&[("m1".into(), report)])
        .expect("unsettled panel must surface KeptStore notice instead of discarding it");
    assert!(
        matches!(
            kept,
            brokkr_hands::hands::KeptStore::Unreclaimed {
                problem: brokkr_hands::hands::StoreError::UnsettledAttempt,
                ref path,
                ..
            } if path == &kept_path
        ),
        "expected Unreclaimed(UnsettledAttempt) at {}, got: {kept:?}",
        kept_path.display()
    );
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid,
        "unsettled panel must not promote commits to host"
    );
    assert!(
        kept_path.join("worktrees/wt-a").is_dir(),
        "unsettled panel must keep worktrees/<name> intact without calling reclaim (Finding 9)"
    );
    let _ = std::fs::remove_dir_all(kept_path);
}

fn single_seq_fixture(
    root: &Path,
    name: &str,
    class: crate::bundle::SeatClass,
    command: Vec<String>,
    result_file: &str,
) -> (crate::bundle::SequenceStep, serde_json::Value) {
    let body = crate::bundle::StepBody::Invocation(crate::bundle::Invocation::Single {
        command,
        role_path: root.join("role.md"),
        candidates: vec![],
        written: vec![],
        class: (),
    });
    let step = crate::bundle::SequenceStep {
        class,
        body,
        declares_change: false,
        ends_on: vec![],
        hard_results: vec![],
        name: name.to_owned(),
        residual: brokkr_core::findings::ResidualPair::declared_in::<&str>(&[]),
        results: vec!["complete".to_owned()],
    };
    let seq_input = json!({
        "phase": "work",
        "context": {},
        "steps": {
            name: {
                "role_path": root.join("role.md"),
                "result_path": root.join(result_file)
            }
        }
    });
    (step, seq_input)
}

/// Wrap a `driver_command` so it runs `prelude` in `/bin/sh` before emitting
/// its protocol frames (e.g. committing inside the private worktree store
/// during step execution).
fn with_driver_prelude(mut cmd: Vec<String>, prelude: &str) -> Vec<String> {
    assert_eq!(cmd[0], "sh");
    assert_eq!(cmd[1], "-c");
    cmd[2] = format!("{prelude}\n{}", cmd[2]);
    cmd
}

fn run_private_sequence(
    engine: &mut Engine,
    ids: [&str; 2],
    steps: &[crate::bundle::SequenceStep],
    input: &serde_json::Value,
) {
    run_sequence(
        engine,
        &SequenceAt::new(ids[0], ids[1], "work"),
        steps,
        input,
        10,
        &Selection::default(),
    )
    .unwrap();
}

fn private_commit_prelude(worktree: &Path, admin: &Path, file: &str, message: &str) -> String {
    format!(
        "set -e; printf '%s\\n' '{message}' > '{worktree}/{file}'; \
         export GIT_DIR='{admin}' GIT_WORK_TREE='{worktree}'; \
         git add '{file}'; git -c user.name=Seat -c user.email=seat@e \
         -c commit.gpgsign=false commit -q -m '{message}'",
        worktree = worktree.display(),
        admin = admin.display(),
    )
}

fn two_step_seq_fixture(
    root: &Path,
    s0: (&str, SeatClass, Vec<String>),
    s1: (&str, SeatClass, Vec<String>),
    tag: &str,
) -> (Vec<crate::bundle::SequenceStep>, serde_json::Value) {
    let role = root.join("role.md");
    std::fs::write(&role, "role").unwrap();
    let (step0, _) = single_seq_fixture(root, s0.0, s0.1, s0.2, &format!("{tag}-0.json"));
    let (step1, _) = single_seq_fixture(root, s1.0, s1.1, s1.2, &format!("{tag}-1.json"));
    let input = json!({
        "phase": "work",
        "context": {},
        "steps": {
            s0.0: {
                "role_path": role,
                "result_path": root.join(format!("{tag}-0.json"))
            },
            s1.0: {
                "role_path": role,
                "result_path": root.join(format!("{tag}-1.json"))
            }
        }
    });
    (vec![step0, step1], input)
}

/// Finding 2 (HIGH): Mixed two-step sequence `[work(no commit), gate(commits)]`
/// must catch the gate's commit inside the private store as `EffectIndeterminate`
/// (`GateMovedHead`) BEFORE any promotion, leaving the host branch unchanged.
#[test]
fn mixed_sequence_catches_gate_commit_before_promotion_and_preserves_host_branch() {
    let fx = LinkedFixture::new();
    let db = fx.root.join("mixed-gate-commit.db");
    let mut eng = fx.boxed_engine(&fx.wt_a, &db, "mixed-gate-commit");
    let (scope, store) = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-mgc",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let wt_store = store.store_path().join("worktrees/wt-a");
    eng.attempt.private_git = Some((scope, store));

    let work_cmd = driver_command(
        "eff-mgc",
        "att-mgc",
        AttemptOutcome::Succeeded {
            result: json!({"result": "complete", "notes": "work clean"}),
        },
    );
    let gate_commit_prelude = format!(
        "GIT_DIR='{}' GIT_WORK_TREE='{}' git -c user.name=Gate -c user.email=g@e \
         -c commit.gpgsign=false commit --allow-empty -q -m 'illegal gate commit'",
        wt_store.display(),
        fx.wt_a.display()
    );
    let gate_cmd = with_driver_prelude(
        driver_command(
            "eff-mgc",
            "att-mgc",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "gate done"}),
            },
        ),
        &gate_commit_prelude,
    );
    let (steps, seq_input) = two_step_seq_fixture(
        &fx.root,
        ("positions", SeatClass::Work, work_cmd),
        ("chief", SeatClass::Gate, gate_cmd),
        "mgc",
    );
    run_private_sequence(&mut eng, ["eff-mgc", "att-mgc"], &steps, &seq_input);

    let events = eng.store.load(&eng.run_id).unwrap();
    assert!(
        !events
            .iter()
            .any(|e| e.event_type == brokkr_core::EventType::EffectSucceeded),
        "gate commit in mixed sequence must never succeed: {events:?}"
    );
    let indet = events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectIndeterminate)
        .expect("gate commit must end EffectIndeterminate (GateMovedHead)");
    let reason = indet.payload["reason"].as_str().unwrap_or("");
    let moved: brokkr_core::gate_moved_head::MovedHead =
        brokkr_core::gate_moved_head::decode(reason)
            .expect("reason must encode structured GateMovedHead")
            .expect("GateMovedHead JSON must decode cleanly");
    assert_eq!(moved.head_at_start.as_deref(), Some(fx.base_oid.as_str()));
    assert_ne!(moved.head_at_end.as_deref(), Some(fx.base_oid.as_str()));
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid,
        "host branch must remain at baseline when gate moves HEAD"
    );
}

/// Finding 2 (HIGH): Mixed two-step sequence `[work(commits C), gate(clean)]`
/// must observe `C` (NOT stale host `B`) during the gate step, stamp `C` as
/// `checked_head` and `covered`, and promote `C` onto the host branch.
#[test]
fn mixed_sequence_records_work_commit_as_checked_head_and_promotes_it() {
    let fx = LinkedFixture::new();
    let (mut eng, kept_path) =
        fx.stage_engine("mixed-work-gate", "run-mwg", BranchPolicy::RequireBranch);
    eng.attempt.spans.protected = true;
    eng.attempt.covering = Some(crate::engine::verdict::Covering::Head);
    let wt_store = kept_path.join("worktrees/wt-a");
    let work_commit_prelude =
        private_commit_prelude(&fx.wt_a, &wt_store, "deliverable.txt", "work commit C");
    let tip_file = fx.root.join("work-commit-oid.txt");
    let work_commit_prelude = format!(
        "{work_commit_prelude}; git rev-parse HEAD > '{}'",
        tip_file.display()
    );
    let work_cmd = with_driver_prelude(
        driver_command(
            "eff-mwg",
            "att-mwg",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "committed C"}),
            },
        ),
        &work_commit_prelude,
    );
    let gate_cmd = driver_command(
        "eff-mwg",
        "att-mwg",
        AttemptOutcome::Succeeded {
            result: json!({"result": "complete", "notes": "reviewed C"}),
        },
    );
    let (steps, seq_input) = two_step_seq_fixture(
        &fx.root,
        ("author", SeatClass::Work, work_cmd),
        ("chief", SeatClass::Gate, gate_cmd),
        "mwg",
    );
    run_private_sequence(&mut eng, ["eff-mwg", "att-mwg"], &steps, &seq_input);

    let commit_c = std::fs::read_to_string(&tip_file)
        .unwrap()
        .trim()
        .to_string();
    assert_ne!(commit_c, fx.base_oid);
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        commit_c,
        "host branch must be promoted to work commit C"
    );
    let events = eng.store.load(&eng.run_id).unwrap();
    let succeeded = events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectSucceeded)
        .expect("clean mixed sequence must succeed");
    assert_eq!(
        succeeded.payload["result"]["checked_head"].as_str(),
        Some(commit_c.as_str()),
        "gate step must record work commit C (not stale host B) as checked_head: {succeeded:?}"
    );
    assert_eq!(
        succeeded.payload["result"]["covered"]["head"].as_str(),
        Some(commit_c.as_str()),
        "gate step must record work commit C as covered.head: {succeeded:?}"
    );
}

/// Finding 11 (MEDIUM): In a mixed sequence `[work(commits C), validate(fails)]`,
/// the settled work-step commit `C` is promoted cleanly rather than silently
/// destroyed on `Drop`, while the sequence attempt still records `EffectFailed`.
#[test]
fn sequence_promotes_settled_work_commit_when_later_validate_step_fails() {
    let fx = LinkedFixture::new();
    let (mut eng, kept_path) =
        fx.stage_engine("seq-work-then-fail", "run-swf", BranchPolicy::RequireBranch);
    let wt_store = kept_path.join("worktrees/wt-a");
    let work_prelude = private_commit_prelude(&fx.wt_a, &wt_store, "partial.txt", "settled work");
    let tip_file = fx.root.join("swf-commit.txt");
    let work_prelude = format!(
        "{work_prelude}; git rev-parse HEAD > '{}'",
        tip_file.display()
    );
    let work_cmd = with_driver_prelude(
        driver_command(
            "eff-swf",
            "att-swf",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "committed"}),
            },
        ),
        &work_prelude,
    );
    let fail_cmd = driver_command(
        "eff-swf",
        "att-swf",
        AttemptOutcome::Failed {
            error: "validate step failed".into(),
        },
    );
    let (steps, seq_input) = two_step_seq_fixture(
        &fx.root,
        ("work", SeatClass::Work, work_cmd),
        ("validate", SeatClass::Gate, fail_cmd),
        "swf",
    );
    run_private_sequence(&mut eng, ["eff-swf", "att-swf"], &steps, &seq_input);

    let commit_c = std::fs::read_to_string(&tip_file)
        .unwrap()
        .trim()
        .to_string();
    assert_failed_without_success(&eng, "validate step failed");
    assert_ne!(commit_c, fx.base_oid);
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        commit_c,
        "settled work commit must be promoted even when a later validate step fails"
    );
}

/// Finding 12 (L7): Promotion failure on a seat whose outcome is ALREADY
/// `AttemptOutcome::Indeterminate` must preserve `Indeterminate` (never
/// downgrade it to `Failed`).
#[test]
fn apply_to_single_does_not_overwrite_indeterminate_outcome_with_failed() {
    let fx = LinkedFixture::new();
    let staged = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-ind",
        BranchPolicy::RequireBranch,
    )
    .unwrap()
    .unwrap();
    let wt_store = staged.1.store_path().join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, "ind.txt", "ind");
    let _host_tip =
        advance_host_branch(&fx.main, "refs/heads/brokkr/entry-1", &fx.base_oid, "race");
    let kept_path = staged.1.store_path().to_path_buf();

    let mut report = succeeded_report();
    report.outcome = AttemptOutcome::Indeterminate {
        reason: "seat returned ambiguous outcome".into(),
    };
    let mut run = DriverRun::Ran(report);
    apply_to_single(Some(staged), &mut run);
    let report = expect_ran(run);
    match report.settled_outcome() {
        AttemptOutcome::Indeterminate { reason } => {
            assert!(
                reason.contains("seat returned ambiguous outcome"),
                "{reason}"
            );
            assert!(reason.contains("moved on the host"), "{reason}");
        }
        other => panic!("Indeterminate must not be downgraded to {other:?}"),
    }
    let _ = std::fs::remove_dir_all(kept_path);
}

/// Finding 10 (MEDIUM): A linked-worktree boxed `verify` seat with
/// `snapshot: true` on a dirty tree runs `snapshot::run`, resyncs the private
/// store to post-snapshot HEAD `S`, and completes cleanly without spurious
/// `StoreError::Moved`.
#[test]
fn linked_worktree_verify_snapshot_resyncs_private_store_to_post_snapshot_head() {
    let fx = LinkedFixture::new();
    // Make `wt_a` dirty with an untracked deliverable file before verify runs.
    std::fs::write(fx.wt_a.join("deliverable.rs"), "pub fn ready() {}\n").unwrap();

    let (scope, mut store) = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-snap",
        BranchPolicy::AllowDetached,
    )
    .unwrap()
    .unwrap();
    let orig_identity = store.private_common();
    assert_eq!(store.baseline(), Some(fx.base_oid.as_str()));

    // Run Decision 0139 snapshot::run on the dirty linked worktree, then resync.
    let cfg = crate::snapshot::SnapshotConfig::default();
    crate::snapshot::run(&fx.wt_a, &cfg).expect("snapshot commits dirty file");
    let snap_oid = git_ok(&fx.wt_a, &["rev-parse", "HEAD"]);
    assert_ne!(snap_oid, fx.base_oid);

    store
        .resync_from_host(&scope)
        .expect("resync after snapshot succeeds");
    // Sealed directory identity stays identical for admission recheck.
    assert_eq!(store.private_common(), orig_identity);
    assert_eq!(store.baseline(), Some(snap_oid.as_str()));
    assert_eq!(store.read_head().as_deref(), Some(snap_oid.as_str()));
    assert!(!store.branch_moved());

    // Post-attempt promotion sees no drift and succeeds with Ok(None) (no StoreError::Moved!).
    let promoted = promote_after_run(Some((scope, store)), true)
        .expect("post-snapshot verify promotion must not fail with StoreError::Moved");
    assert_eq!(promoted, None);
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        snap_oid
    );
}

/// Finding 13 (MEDIUM): Detached-HEAD linked worktree admits read-only gate
/// seats cleanly under `BranchPolicy::AllowDetached` while refusing work seats.
#[test]
fn detached_head_linked_worktree_admits_gate_seat_and_refuses_work_seat() {
    let fx = LinkedFixture::new();
    git_ok(&fx.wt_a, &["checkout", "-q", "--detach", &fx.base_oid]);

    // Work seat (RequireBranch) refuses with NoBranch.
    let err = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-det-work",
        BranchPolicy::RequireBranch,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        PrivateGitError::Store(StoreError::NoBranch { .. })
    ));

    // Read-only gate seat (AllowDetached) stages cleanly and promotes Ok(None).
    let (scope, store) = prepare_for_attempt(
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        "run-det-gate",
        BranchPolicy::AllowDetached,
    )
    .unwrap()
    .expect("detached gate seat must stage private common dir");
    assert!(store.is_detached());
    assert_eq!(store.read_head().as_deref(), Some(fx.base_oid.as_str()));
    assert_eq!(promote_after_run(Some((scope, store)), true).unwrap(), None);
}

/// Item 2 (HIGH): Gate tree-change check MUST read the private store's index
/// (not the stale host index), so `[work adds deliverable.txt & commits C;
/// gate appends to deliverable.txt]` triggers `GATE-CHANGED-TREE` naming
/// `deliverable.txt` while keeping `C` intact!
#[test]
fn mixed_sequence_gate_edit_to_work_added_file_triggers_gate_changed_tree() {
    let fx = LinkedFixture::new();
    let (mut eng, kept_path) =
        fx.stage_engine("gate-changed-tree", "run-gct", BranchPolicy::RequireBranch);
    let watch = crate::engine::tests::driver_stderr::Watch::on_db(
        fx.root.join("gate-changed-tree.db"),
        &mut eng,
    );
    let wt_store = kept_path.join("worktrees/wt-a");
    let work_prelude =
        private_commit_prelude(&fx.wt_a, &wt_store, "deliverable.txt", "add deliverable");
    let work_cmd = with_driver_prelude(
        driver_command(
            "eff-gct",
            "att-gct",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "work committed deliverable"}),
            },
        ),
        &work_prelude,
    );
    let gate_edit_prelude = format!(
        "printf 'illegal gate edit\\n' >> '{wt}/deliverable.txt'",
        wt = fx.wt_a.display(),
    );
    let gate_cmd = with_driver_prelude(
        driver_command(
            "eff-gct",
            "att-gct",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "gate done"}),
            },
        ),
        &gate_edit_prelude,
    );
    let (steps, seq_input) = two_step_seq_fixture(
        &fx.root,
        ("implement", SeatClass::Work, work_cmd),
        ("review", SeatClass::Gate, gate_cmd),
        "gct",
    );
    run_private_sequence(&mut eng, ["eff-gct", "att-gct"], &steps, &seq_input);
    eng.stderr.tell(&mut eng.told);

    let indet = indeterminate_event(&eng);
    let reason = indet.payload["reason"].as_str().unwrap_or("");
    let evidence: serde_json::Value = brokkr_core::gate_moved_head::decode_tree(reason)
        .expect("reason must carry GATE-CHANGED-TREE marker")
        .expect("GATE-CHANGED-TREE JSON must decode cleanly");
    let paths: Vec<&str> = evidence["paths"]
        .as_array()
        .expect("changed paths array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        paths.contains(&"deliverable.txt"),
        "expected deliverable.txt in GATE-CHANGED-TREE paths, got {paths:?}"
    );
    assert!(
        kept_path.is_dir(),
        "private store holding prior work commit C must be kept on disk"
    );
    let (told, _) = watch.told_and_held();
    assert!(
        told.contains(&kept_path.display().to_string()),
        "kept store path must be surfaced to operator: {told}"
    );
    let _ = std::fs::remove_dir_all(kept_path);
}

#[test]
fn gate_commit_after_work_commit_keeps_the_private_store() {
    let fx = LinkedFixture::new();
    let (mut eng, kept_path) =
        fx.stage_engine("work-c-gate-d", "run-wcd", BranchPolicy::RequireBranch);
    let watch = crate::engine::tests::driver_stderr::Watch::on_db(
        fx.root.join("work-c-gate-d.db"),
        &mut eng,
    );
    let wt_store = kept_path.join("worktrees/wt-a");
    let work_prelude = private_commit_prelude(&fx.wt_a, &wt_store, "base.txt", "work C");
    let work_cmd = with_driver_prelude(
        driver_command(
            "eff-wcd",
            "att-wcd",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "work C"}),
            },
        ),
        &work_prelude,
    );
    let gate_prelude = private_commit_prelude(&fx.wt_a, &wt_store, "gate-d.txt", "gate D");
    let gate_cmd = with_driver_prelude(
        driver_command(
            "eff-wcd",
            "att-wcd",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "gate D"}),
            },
        ),
        &gate_prelude,
    );
    let (steps, seq_input) = two_step_seq_fixture(
        &fx.root,
        ("implement", SeatClass::Work, work_cmd),
        ("review", SeatClass::Gate, gate_cmd),
        "wcd",
    );
    run_private_sequence(&mut eng, ["eff-wcd", "att-wcd"], &steps, &seq_input);
    eng.stderr.tell(&mut eng.told);

    let moved = moved_heads(&eng);
    let commit_c = moved.head_at_start.expect("work commit C at gate start");
    let commit_d = moved.head_at_end.expect("gate commit D at gate end");
    assert_ne!(commit_c, fx.base_oid);
    assert_ne!(commit_d, commit_c);
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid,
        "host branch must stay at baseline"
    );
    assert!(kept_path.is_dir(), "kept store must survive on disk");
    assert_eq!(
        git_ok(&kept_path, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        commit_d
    );
    assert_eq!(
        git_ok(&kept_path, &["rev-parse", "refs/heads/brokkr/entry-1^"]),
        commit_c,
        "prior work commit C must be preserved in the kept store"
    );
    let (told, _) = watch.told_and_held();
    assert!(
        told.contains(&kept_path.display().to_string()),
        "KeptStore path must be surfaced: {told}"
    );
    let _ = std::fs::remove_dir_all(&kept_path);
}

#[test]
fn unsettled_gate_defect_keeps_admin_without_reclaiming() {
    let fx = LinkedFixture::new();
    let (mut eng2, kept2_path) =
        fx.stage_engine("unsettled-gate", "run-ug", BranchPolicy::RequireBranch);
    let kept2 = *eng2
        .settle_gate_defect_private_git(None, false)
        .expect("unsettled gate defect must keep store");
    assert!(matches!(
        kept2,
        brokkr_hands::hands::KeptStore::Unreclaimed {
            problem: GateDefectKeep::UnsettledGateDefect,
            ref path,
            ..
        } if path == &kept2_path
    ));
    assert!(
        kept2_path.join("worktrees/wt-a").is_dir(),
        "unsettled gate failure must preserve worktrees/<name> untouched"
    );
    let _ = std::fs::remove_dir_all(&kept2_path);
}

#[test]
fn settled_engine_error_with_commits_keeps_the_reclaimed_store() {
    assert_leftover_reclaimed(Some("disk full"));
}

/// Item 9 (MEDIUM): Cased `Select` seat `{ feature: gate, chore: work }` on a
/// detached-HEAD linked worktree admits `review:feature` (`gate == true`) and
/// refuses `review:chore` (`gate == false`) via `Dispatch.gate` (0071 R3/R5).
#[test]
fn cased_select_seat_on_detached_head_admits_gate_case_and_refuses_work_case() {
    own_engine!();
    let fx = LinkedFixture::new();
    git_ok(&fx.wt_a, &["checkout", "-q", "--detach", &fx.base_oid]);
    let db = fx.root.join("select-detached.db");
    let mut eng = fx.boxed_engine(&fx.wt_a, &db, "select-detached");

    let gate_body = crate::bundle::SeatBody::Invocation(crate::bundle::Invocation::Single {
        class: SeatClass::Gate,
        command: vec!["true".into()],
        role_path: fx.root.join("role.md"),
        candidates: vec![],
        written: vec![],
    });
    let work_body = crate::bundle::SeatBody::Invocation(crate::bundle::Invocation::Single {
        class: SeatClass::Work,
        command: vec!["true".into()],
        role_path: fx.root.join("role.md"),
        candidates: vec![],
        written: vec![],
    });
    let mut cases = std::collections::BTreeMap::new();
    cases.insert("feature".to_string(), gate_body);
    cases.insert("chore".to_string(), work_body);
    let select_body = crate::bundle::SeatBody::Select {
        cases,
        default: None,
    };
    let mut review_seat = eng.bundle.seats["work"].clone();
    review_seat.body = select_body;
    review_seat.gate = eng.bundle.seats["work"].gate.clone();
    eng.bundle
        .seats
        .insert("review".into(), review_seat.clone());
    let work_hands = eng.bundle.sites["work"].hands.clone();
    for label in ["review:feature", "review:chore"] {
        let mut site = eng.bundle.sites["work"].clone();
        site.hands = work_hands.clone();
        eng.bundle.sites.insert(label.into(), site);
    }

    let obs = observed();
    let sel = Selection::default();
    let now = Instant::now();
    let bound = ADMISSION_BOUND;

    let admit = |eng: &mut Engine, case: &str, ids: Attempt<'_>, expected_gate| {
        let (body, selected) = review_seat.body.selected(Some(case)).unwrap();
        let gate = review_seat
            .body
            .selected_is_gate(selected, review_seat.has_gate());
        assert_eq!(gate, expected_gate, "gate status of {}", ids.site);
        eng.admit(&ids, Target { body, gate }, &sel, now, bound, &obs)
            .unwrap()
    };
    let admitted_feat = admit(
        &mut eng,
        "feature",
        Attempt {
            effect: "e-feat",
            attempt: "a-feat",
            site: "review:feature",
        },
        true,
    );
    assert!(
        admitted_feat,
        "cased Select gate seat `review:feature` must be admitted on detached HEAD"
    );
    assert!(eng.attempt.private_git.as_ref().unwrap().1.is_detached());
    eng.settle("a-feat", Ok(())).unwrap();

    let admitted_chore = admit(
        &mut eng,
        "chore",
        Attempt {
            effect: "e-chore",
            attempt: "a-chore",
            site: "review:chore",
        },
        false,
    );
    assert!(
        !admitted_chore,
        "cased Select work seat `review:chore` must be refused on detached HEAD"
    );
    assert!(eng.attempt.private_git.is_none());
    let events = eng.store.load(&eng.run_id).unwrap();
    let failed = events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectFailed)
        .expect("refused work case must journal EffectFailed");
    assert!(
        failed.payload["error"]
            .as_str()
            .unwrap()
            .contains("has no branch checked out"),
        "{}",
        failed.payload["error"]
    );
}

#[test]
fn single_gate_moved_head_stamps_usage() {
    let fx = LinkedFixture::new();
    let (mut eng, path) =
        fx.stage_engine("single-gate-usage", "run-sgu", BranchPolicy::AllowDetached);
    let wt_store = path.join("worktrees/wt-a");
    let _ = eng.begin_effect_span(true, true, false);

    commit_in_wt_store(&fx.wt_a, &wt_store, "base.txt", "illegal-single-gate");
    let mut report = succeeded_report();
    report.usage = Some(Box::new(brokkr_protocol::AttemptUsage {
        wall_ms: 123,
        peak_memory_bytes: 4096,
        mean_memory_bytes: 2048,
        peak_load_millicores: 100,
        mean_load_millicores: 50,
        cpu_ms: 45,
    }));
    let body = eng.bundle.seats["work"].body.clone();
    let (exec, _) = body.selected(None).unwrap();
    let at = crate::engine::dispatch::Dispatch {
        effect_id: "eff-sgu",
        attempt_id: "att-sgu",
        seat_name: "work",
        case: None,
        site_name: "work",
        body: exec,
        gate: true,
        events: &[],
    };
    let moved = eng
        .check_single_gate_private_head(&at, &DriverRun::Ran(report))
        .unwrap();
    assert!(moved, "single-gate commit must trip GATE-MOVED-HEAD");
    let indet = indeterminate_event(&eng);
    assert_eq!(
        indet.payload["usage"]["wall_ms"], 123,
        "single-gate GATE-MOVED-HEAD must stamp usage (Decision 0112 R3): {}",
        indet.payload
    );
    assert!(
        brokkr_core::gate_moved_head::decode::<brokkr_core::gate_moved_head::MovedHead>(
            indet.payload["reason"].as_str().unwrap()
        )
        .and_then(Result::ok)
        .is_some()
    );
}

#[test]
fn sequence_promotion_returns_typed_gate_moved_head() {
    let fx = LinkedFixture::new();
    let (mut eng, path) =
        fx.stage_engine("typed-gate-move", "run-sgu-2", BranchPolicy::AllowDetached);
    let wt_store = path.join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, "base.txt", "typed-gate-move");
    let tip2 = git_ok(&wt_store, &["rev-parse", "HEAD"]);
    let err = eng.promote_sequence_private_git(true, true).unwrap_err();
    assert_eq!(
        err,
        SequencePrivateGitError::GateMovedHead {
            moved: brokkr_core::gate_moved_head::MovedHead {
                head_at_start: Some(fx.base_oid.clone()),
                head_at_end: Some(tip2),
            }
        }
    );
}

#[test]
fn gate_only_sequence_detects_commit_during_step() {
    let fx = LinkedFixture::new();
    let (mut eng3, path) =
        fx.stage_engine("gate-seq-during", "run-gsd", BranchPolicy::AllowDetached);
    let wt_store = path.join("worktrees/wt-a");
    let gate_prelude = private_commit_prelude(&fx.wt_a, &wt_store, "base.txt", "during gate");
    let gate_cmd = with_driver_prelude(
        driver_command(
            "eff-gsd",
            "att-gsd",
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete", "notes": "done"}),
            },
        ),
        &gate_prelude,
    );
    std::fs::write(fx.root.join("role.md"), "# gate\n").unwrap();
    let (step, seq_input) =
        single_seq_fixture(&fx.root, "review", SeatClass::Gate, gate_cmd, "gsd.json");
    run_private_sequence(&mut eng3, ["eff-gsd", "att-gsd"], &[step], &seq_input);
    let moved = moved_heads(&eng3);
    assert_eq!(moved.head_at_start, Some(fx.base_oid.clone()));
    assert_ne!(moved.head_at_end, moved.head_at_start);
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid
    );
}

#[test]
fn gate_rollback_to_baseline_preserves_the_prior_work_commit_for_recovery() {
    let fx = LinkedFixture::new();
    let label = "gate-rollback";
    let (mut eng, path) = fx.stage_engine(label, "run-rollback", BranchPolicy::RequireBranch);
    let watch = crate::engine::tests::driver_stderr::Watch::on_db(
        fx.root.join("gate-rollback.db"),
        &mut eng,
    );
    let admin = path.join("worktrees/wt-a");
    let ids = ["eff-rollback", "att-rollback"];
    let result = |notes| AttemptOutcome::Succeeded {
        result: json!({"result": "complete", "notes": notes}),
    };
    let work = with_driver_prelude(
        driver_command(ids[0], ids[1], result("work committed")),
        &private_commit_prelude(&fx.wt_a, &admin, "work.txt", "recover this commit"),
    );
    let gate = with_driver_prelude(
        driver_command(ids[0], ids[1], result("gate done")),
        &format!(
            "git --git-dir '{}' --work-tree '{}' reset -q --hard '{}'",
            admin.display(),
            fx.wt_a.display(),
            fx.base_oid
        ),
    );
    let (steps, input) = two_step_seq_fixture(
        &fx.root,
        ("implement", SeatClass::Work, work),
        ("review", SeatClass::Gate, gate),
        label,
    );
    run_private_sequence(&mut eng, ids, &steps, &input);
    eng.stderr.tell(&mut eng.told);

    let moved = moved_heads(&eng);
    assert_eq!(moved.head_at_end, Some(fx.base_oid.clone()));
    let work = moved.head_at_start.unwrap();
    assert_ne!(work, fx.base_oid);
    assert_eq!(git_ok(&fx.wt_a, &["rev-parse", "HEAD"]), fx.base_oid);

    assert_eq!(
        git_ok(&path, &["log", "-1", "--format=%s", &work]),
        "recover this commit"
    );
    let (told, _) = watch.told_and_held();
    assert!(told.contains(&format!("git --git-dir={} log {work}", path.display())));
    std::fs::remove_dir_all(path).unwrap();
}

fn assert_leftover_reclaimed(engine_error: Option<&str>) {
    let fx = LinkedFixture::new();
    let (mut eng, path) = fx.stage_engine("leftover", "run-leftover", BranchPolicy::RequireBranch);
    let watch =
        crate::engine::tests::driver_stderr::Watch::on_db(fx.root.join("leftover.db"), &mut eng);
    commit_in_wt_store(
        &fx.wt_a,
        &path.join("worktrees/wt-a"),
        "base.txt",
        "leftover work",
    );
    eng.settle_leftover_private_git(false, engine_error);

    let problem = match engine_error {
        Some(cause) => SettlementKeep::EngineErrorWithCommits {
            cause: cause.into(),
        },
        None => SettlementKeep::UnpromotedCommits,
    };
    let expected = KeptStore::Reclaimed {
        problem,
        path: path.clone(),
        reference: "refs/heads/brokkr/entry-1".into(),
    };
    let (told, _) = watch.told_and_held();
    assert!(told.contains(&expected.to_string()), "{told}");
    assert_eq!(
        git_ok(
            &path,
            &["log", "-1", "--format=%s", "refs/heads/brokkr/entry-1"]
        ),
        "leftover work"
    );
    assert!(!path.join("worktrees").exists());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn settled_leftover_commits_are_reclaimed_and_reported() {
    assert_leftover_reclaimed(None);
}

fn assert_leftover_unreclaimed(
    watch: crate::engine::tests::driver_stderr::Watch,
    fx: &LinkedFixture,
    path: PathBuf,
    problem: SettlementKeep,
) {
    let (told, _) = watch.told_and_held();
    let expected = KeptStore::Unreclaimed {
        problem,
        reference: "refs/heads/brokkr/entry-1".into(),
        alternates: fx.main.join(".git/objects").display().to_string(),
        cause: "the attempt's processes were not proven settled, so reclaim was skipped to avoid \
                mutating a store a live child may still hold open"
            .into(),
        path: path.clone(),
    };
    assert!(told.contains(&expected.to_string()), "{told}");
    assert!(path.join("worktrees/wt-a/index").is_file());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn unreserved_panel_checkpoint_error_preserves_private_admin() {
    let fx = LinkedFixture::new();
    let (mut eng, path) =
        fx.stage_engine("panel-checkpoint", "run-panel", BranchPolicy::RequireBranch);
    let watch = crate::engine::tests::driver_stderr::Watch::on_db(
        fx.root.join("panel-checkpoint.db"),
        &mut eng,
    );
    assert!(eng.attempt.held.is_none());
    let cause =
        crate::engine::EngineError::Invariant("simulated checkpoint failure", "disk full".into());
    let error = cause.to_string();
    let ran = eng
        .settle_members(["effect", "attempt"], &[], Vec::new(), Err(cause), "")
        .map(|_| ());
    assert!(
        matches!(eng.settle("attempt", ran), Err(crate::engine::EngineError::Invariant(
        "simulated checkpoint failure", ref cause,
    )) if cause == "disk full")
    );
    assert_leftover_unreclaimed(
        watch,
        &fx,
        path,
        SettlementKeep::UnsettledEngineError { cause: error },
    );
}

#[test]
fn unsettled_leftover_keeps_private_admin_without_reclaiming() {
    let fx = LinkedFixture::new();
    let (mut eng, path) = fx.stage_engine(
        "unsettled-leftover",
        "run-leftover",
        BranchPolicy::RequireBranch,
    );
    let watch = crate::engine::tests::driver_stderr::Watch::on_db(
        fx.root.join("unsettled-leftover.db"),
        &mut eng,
    );
    eng.settle_leftover_private_git(true, None);
    assert_leftover_unreclaimed(watch, &fx, path, SettlementKeep::UnsettledLeftover);
}

#[test]
fn sequence_with_unproven_cleanup_journals_the_kept_store_and_leaves_its_index_intact() {
    let fx = LinkedFixture::new();
    let (mut eng, path) = fx.stage_engine(
        "sequence-unproven",
        "run-unproven",
        BranchPolicy::RequireBranch,
    );
    let worktree_admin = path.join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &worktree_admin, "base.txt", "unsettled work");
    let index = worktree_admin.join("index");
    let before = std::fs::read(&index).unwrap();
    let (step, input) = single_seq_fixture(&fx.root, "write", SeatClass::Work, vec![], "out.json");
    let report = AttemptReport {
        cleanup: Cleanup::Unresolved {
            reason: Unsettled::Stderr,
        },
        ..succeeded_report()
    };

    crate::engine::sequence::settlement_tests::settle_unproven_work_step(
        &mut eng, &step, &input, &report,
    );

    let event = indeterminate_event(&eng);
    assert_eq!(event.payload["replay"]["basis"], "cleanup_unresolved");
    let reason = event.payload["reason"].as_str().unwrap();
    assert!(
        reason.contains(&format!(
            "its private git store is kept at {}.",
            path.display()
        )),
        "{reason}"
    );
    assert_eq!(std::fs::read(index).unwrap(), before);
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid
    );
    std::fs::remove_dir_all(path).unwrap();
}

mod gate_head;
mod settle;
