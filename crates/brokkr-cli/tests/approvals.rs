//! End-to-end runtime + CLI tests for digest-bound, single-use operator
//! approvals (proposed decision 0147, #1608):
//! approve commit A -> mutate to commit B -> approval A automatically rejected
//! -> approve commit B -> consume succeeds once -> second consume fails closed.

#[path = "../../../tests/support/approval_policy.rs"]
mod approval_policy;

use std::fs;
use std::path::Path;
use std::process::Command;

use brokkr_core::approval::{
    policy_digest_from_manifest, ApprovalAction, ApprovalConsumption, ApprovalId, ApprovalLedger,
    ApprovalRefusal, ApprovalScope, RiskTier,
};
use brokkr_store::Store;
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q"]);
    git(
        repo,
        &["config", "--local", "core.excludesFile", "/dev/null"],
    );
}

fn commit(repo: &Path, name: &str, body: &str, msg: &str) -> (String, String) {
    fs::write(repo.join(name), body).unwrap();
    git(repo, &["add", name]);
    git(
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
    let head = git(repo, &["rev-parse", "HEAD"]);
    let tree = git(repo, &["rev-parse", "HEAD^{tree}"]);
    (head, tree)
}

fn write_gated_bundle(dir: &Path, marker: &Path) {
    fs::create_dir_all(dir.join("roles")).unwrap();
    fs::write(dir.join("roles/role.md"), "# test role\n").unwrap();
    let seat_script = |before: &str, word: &str| {
        format!(
            "r=$(grep -E '^[[:space:]]*/.*\\.json$' \"$1\" | tail -n 1 | tr -d '[:space:]');              mkdir -p \"$(dirname \"$r\")\"; {before}printf '%s' '{{\"result\":\"{word}\"}}' > \"$r\""
        )
    };
    let ship_script = seat_script(
        &format!("echo shipped >> '{}'; ", marker.display()),
        "shipped",
    );
    let pass_script = seat_script("", "complete");
    let clean_script = seat_script("", "clean");
    fs::write(
        dir.join("policy.json"),
        serde_json::to_string_pretty(&approval_policy::approval_policy("implement", "complete"))
            .unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({
            "name": "cli-approval-test",
            "policy": "policy.json",
            "protected_phase": "review",
            "approvals": {
                "ship": {
                    "action": "ship",
                    "risk_tier": "high",
                    "required_approvals": 1
                }
            },
            "seats": {
                "implement": {
                    "role": "roles/role.md",
                    "results": ["complete"],
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "-c", pass_script, "_", "{prompt_file}"]}
                },
                "review": {
                    "role": "roles/role.md",
                    "results": ["clean"],
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "-c", clean_script, "_", "{prompt_file}"]}
                },
                "ship": {
                    "role": "roles/role.md",
                    "results": ["shipped"],
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "-c", ship_script, "_", "{prompt_file}"]}
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
}

fn run_cli(dir: &Path, args: &[&str]) -> std::process::Output {
    crate::built::brokkr(args)
        .current_dir(dir)
        .output()
        .expect("run brokkr")
}

struct CliFixture {
    dir: tempfile::TempDir,
    repo: std::path::PathBuf,
    bundle_dir: std::path::PathBuf,
    marker: std::path::PathBuf,
    db: std::path::PathBuf,
    run_id: String,
    bundle_digest: String,
    policy_digest: String,
    commit_a: String,
    tree_a: String,
}

fn start_gated_run() -> CliFixture {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".brokkr")).unwrap();
    let repo = dir.path().join("repo");
    init_repo(&repo);
    let (commit_a, tree_a) = commit(&repo, "file.txt", "v1\n", "commit A");
    let bundle_dir = dir.path().join("bundle");
    let marker = dir.path().join("ship.marker");
    write_gated_bundle(&bundle_dir, &marker);
    let db = dir.path().join("forge.db");
    let run_out = run_cli(
        dir.path(),
        &[
            "run",
            "--bundle",
            bundle_dir.to_str().unwrap(),
            "--feature",
            "feat-cli-1608",
            "--repo",
            repo.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ],
    );
    assert_eq!(
        run_out.status.code(),
        Some(2),
        "stderr={}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert!(!marker.exists(), "ship must not run without approval");
    let summary: Value = serde_json::from_slice(&run_out.stdout).unwrap();
    let run_id = summary["run_id"].as_str().unwrap().to_string();
    assert_eq!(summary["phase"], "ship", "summary={summary}");
    assert!(
        summary["park_reason"].as_str().unwrap().contains(&commit_a),
        "summary={summary}"
    );

    let store = Store::open_read_only(&db).unwrap();
    let base_manifest =
        brokkr_core::dispatch::bundle_manifest_from_run(&store.manifest(&run_id).unwrap()).unwrap();
    let bundle_digest = brokkr_core::canonical::sha256_hex(&base_manifest);
    let policy_digest = policy_digest_from_manifest(&base_manifest).unwrap();
    CliFixture {
        dir,
        repo,
        bundle_dir,
        marker,
        db,
        run_id,
        bundle_digest,
        policy_digest,
        commit_a,
        tree_a,
    }
}

fn approve_and_reject_commit_a(fx: &CliFixture) {
    let db_s = fx.db.to_str().unwrap();
    let appr_a = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "approve",
            "--run",
            &fx.run_id,
            "--reason",
            "approve commit A",
            "--commit",
            &fx.commit_a,
            "--tree",
            &fx.tree_a,
            "--bundle-digest",
            &fx.bundle_digest,
            "--policy-digest",
            &fx.policy_digest,
            "--approval-id",
            "appr-a",
            "--approver",
            "alice",
            "--db",
            db_s,
        ],
    );
    assert!(
        appr_a.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&appr_a.stderr)
    );
    assert!(String::from_utf8_lossy(&appr_a.stdout).contains("recorded approval appr-a"));

    let inspect_a = run_cli(
        fx.dir.path(),
        &["runs", "inspect", "--run", &fx.run_id, "--db", db_s],
    );
    assert!(inspect_a.status.success());
    assert!(String::from_utf8_lossy(&inspect_a.stdout).contains("appr  appr-a · active"));

    let rej_a = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "reject",
            "--run",
            &fx.run_id,
            "--reason",
            "hold A",
            "--commit",
            &fx.commit_a,
            "--tree",
            &fx.tree_a,
            "--approver",
            "dave",
            "--db",
            db_s,
        ],
    );
    assert!(
        rej_a.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&rej_a.stderr)
    );
    assert!(String::from_utf8_lossy(&rej_a.stdout).contains("recorded approval rejection rej-"));
}

impl CliFixture {
    fn resume(&self) -> std::process::Output {
        run_cli(
            self.dir.path(),
            &[
                "resume",
                "--run",
                &self.run_id,
                "--bundle",
                self.bundle_dir.to_str().unwrap(),
                "--repo",
                self.repo.to_str().unwrap(),
                "--db",
                self.db.to_str().unwrap(),
            ],
        )
    }

    fn inspect(&self, flags: &[&str]) -> std::process::Output {
        let mut args = vec![
            "runs",
            "inspect",
            "--run",
            &self.run_id,
            "--db",
            self.db.to_str().unwrap(),
        ];
        args.extend_from_slice(flags);
        run_cli(self.dir.path(), &args)
    }
}

fn mutate_to_b_and_confirm_stale_refusal(fx: &CliFixture) -> (String, String) {
    let db_s = fx.db.to_str().unwrap();
    let (commit_b, tree_b) = commit(&fx.repo, "file.txt", "v2\n", "commit B");
    assert!(run_cli(
        fx.dir.path(),
        &["runs", "operator", "retry", "--run", &fx.run_id, "--reason", "retry B", "--db", db_s]
    )
    .status
    .success());
    let resume1 = fx.resume();
    assert_eq!(resume1.status.code(), Some(2), "must re-park on Commit B");
    assert!(
        !fx.marker.exists(),
        "ship must not run with stale Commit A approval"
    );

    let stale = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "approve",
            "--run",
            &fx.run_id,
            "--reason",
            "stale A",
            "--commit",
            &fx.commit_a,
            "--db",
            db_s,
        ],
    );
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("candidate commit moved"));
    (commit_b, tree_b)
}

fn revoke_temp_then_approve_and_ship_b(fx: &CliFixture, commit_b: &str, tree_b: &str) {
    let db_s = fx.db.to_str().unwrap();
    assert!(run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "approve",
            "--run",
            &fx.run_id,
            "--reason",
            "temp B",
            "--commit",
            commit_b,
            "--tree",
            tree_b,
            "--approval-id",
            "appr-temp",
            "--approver",
            "bob",
            "--db",
            db_s,
        ],
    )
    .status
    .success());
    let temp_rev = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "reject",
            "--run",
            &fx.run_id,
            "--reason",
            "withdrawn",
            "--approval-id",
            "appr-temp",
            "--approver",
            "bob",
            "--db",
            db_s,
        ],
    );
    assert!(temp_rev.status.success());
    assert!(String::from_utf8_lossy(&temp_rev.stdout)
        .contains("recorded approval revocation appr-temp"));
}

fn approve_and_ship_b(fx: &CliFixture, commit_b: &str, tree_b: &str) {
    let db_s = fx.db.to_str().unwrap();
    let appr_b = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "approve",
            "--run",
            &fx.run_id,
            "--reason",
            "approve commit B",
            "--action",
            "ship",
            "--risk-tier",
            "high",
            "--commit",
            commit_b,
            "--tree",
            tree_b,
            "--bundle-digest",
            &fx.bundle_digest,
            "--policy-digest",
            &fx.policy_digest,
            "--approval-id",
            "appr-b",
            "--approver",
            "carol",
            "--db",
            db_s,
        ],
    );
    assert!(appr_b.status.success());
    assert!(run_cli(
        fx.dir.path(),
        &["runs", "operator", "retry", "--run", &fx.run_id, "--reason", "ship B", "--db", db_s]
    )
    .status
    .success());
    let resume2 = fx.resume();
    assert!(
        resume2.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&resume2.stderr)
    );
    assert_eq!(fs::read_to_string(&fx.marker).unwrap().lines().count(), 1);
}

fn assert_inspect_replay_and_flag_refusals(fx: &CliFixture, commit_b: &str, tree_b: &str) {
    let inspect = fx.inspect(&[]);
    assert!(inspect.status.success());
    let text = String::from_utf8_lossy(&inspect.stdout);
    assert!(text.contains("appr  appr-a · invalidated"), "{text}");
    assert!(text.contains("      appr-temp · revoked"), "{text}");
    assert!(text.contains("      appr-b · consumed"), "{text}");
    assert!(text.contains("approval consume appr-b"), "{text}");

    let inspect_json = fx.inspect(&["--json"]);
    assert!(inspect_json.status.success());
    let view: Value = serde_json::from_slice(&inspect_json.stdout).unwrap();
    assert!(view["approvals"].get("error").is_none());
    let statuses: Vec<&str> = view["approvals"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        vec!["invalidated", "rejected", "revoked", "consumed"]
    );

    let events = Store::open_read_only(&fx.db)
        .unwrap()
        .load(&fx.run_id)
        .unwrap();
    let mut ledger = ApprovalLedger::fold_events(&events).unwrap();
    let scope_b = ApprovalScope {
        run_id: fx.run_id.clone(),
        action: ApprovalAction::Ship,
        candidate_commit: commit_b.to_string(),
        candidate_tree: tree_b.to_string(),
        bundle_digest: fx.bundle_digest.clone(),
        policy_digest: fx.policy_digest.clone(),
        risk_tier: RiskTier::High,
    };
    assert_eq!(
        ledger.record_consume(
            ApprovalConsumption {
                approval_id: ApprovalId::new("appr-b").unwrap(),
                scope: scope_b,
                consumed_at: "2026-12-08T12:00:00Z".into(),
                phase: "ship".into(),
                note: None,
            },
            0,
        ),
        Err(ApprovalRefusal::AlreadyConsumed {
            approval_id: ApprovalId::new("appr-b").unwrap()
        })
    );
}

fn assert_flag_refusals(fx: &CliFixture) {
    let db_s = fx.db.to_str().unwrap();
    for (args, expected) in [
        (
            vec![
                "runs",
                "operator",
                "stop",
                "--run",
                &fx.run_id,
                "--reason",
                "x",
                "--cause",
                "withdrawn",
                "--commit",
                &fx.commit_a,
                "--db",
                db_s,
            ],
            "belong to 'approve' and 'reject' alone",
        ),
        (
            vec![
                "runs",
                "operator",
                "reject",
                "--run",
                &fx.run_id,
                "--reason",
                "x",
                "--expires-at",
                "2030-01-01T00:00:00Z",
                "--db",
                db_s,
            ],
            "--expires-at belongs to 'approve' alone",
        ),
        (
            vec![
                "runs", "operator", "approve", "--run", &fx.run_id, "--reason", "x", "--action",
                "launch", "--db", db_s,
            ],
            "--action must be",
        ),
        (
            vec![
                "runs",
                "operator",
                "approve",
                "--run",
                &fx.run_id,
                "--reason",
                "x",
                "--risk-tier",
                "extreme",
                "--db",
                db_s,
            ],
            "--risk-tier must be",
        ),
    ] {
        let out = run_cli(fx.dir.path(), &args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(expected));
    }
}

#[test]
fn end_to_end_cli_approve_mutate_reject_consume_once_and_inspect() {
    let fx = start_gated_run();
    approve_and_reject_commit_a(&fx);
    let (commit_b, tree_b) = mutate_to_b_and_confirm_stale_refusal(&fx);
    revoke_temp_then_approve_and_ship_b(&fx, &commit_b, &tree_b);
    approve_and_ship_b(&fx, &commit_b, &tree_b);
    assert_inspect_replay_and_flag_refusals(&fx, &commit_b, &tree_b);
    assert_flag_refusals(&fx);
}

#[test]
fn cli_runs_inspect_surfaces_poisoned_approval_ledger_error_and_preserves_prefix() {
    let fx = start_gated_run();
    let db_s = fx.db.to_str().unwrap();

    let ok = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "approve",
            "--run",
            &fx.run_id,
            "--reason",
            "good grant",
            "--approval-id",
            "appr-good",
            "--approver",
            "alice",
            "--db",
            db_s,
        ],
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );

    // Rejecting --approval-id appr-good with a wrong --commit fails closed and leaves appr-good active.
    let bad_rev = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "reject",
            "--run",
            &fx.run_id,
            "--reason",
            "wrong commit",
            "--approval-id",
            "appr-good",
            "--commit",
            "ffffffffffffffffffffffffffffffffffffffff",
            "--approver",
            "bob",
            "--db",
            db_s,
        ],
    );
    assert!(!bad_rev.status.success());

    // Inject a duplicate approval_id directly into the journal to simulate a poisoned ledger.
    let grant_ev = Store::open(&fx.db)
        .unwrap()
        .load(&fx.run_id)
        .unwrap()
        .into_iter()
        .rev()
        .find(|ev| ev.event_type == brokkr_core::EventType::OperatorCommanded)
        .unwrap();
    append_operator_event(&fx, grant_ev.payload);

    let inspect = fx.inspect(&[]);
    assert!(inspect.status.success());
    let text = String::from_utf8_lossy(&inspect.stdout);
    assert!(text.contains("appr  appr-good · active"), "{text}");
    assert!(
        text.contains("ledger error at seq") && text.contains("duplicate approval_id 'appr-good'"),
        "{text}"
    );

    let inspect_json = fx.inspect(&["--json"]);
    assert!(inspect_json.status.success());
    let view: Value = serde_json::from_slice(&inspect_json.stdout).unwrap();
    assert_eq!(view["approvals"]["entries"].as_array().unwrap().len(), 1);
    assert!(view["approvals"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("duplicate approval_id 'appr-good'"));
}

fn append_operator_event(fx: &CliFixture, payload: Value) {
    Store::open(&fx.db)
        .unwrap()
        .append_next(
            &fx.run_id,
            brokkr_core::EventType::OperatorCommanded,
            payload,
            None,
            None,
        )
        .unwrap();
}

#[test]
fn cli_approvals_refuses_cause_flag_and_paints_first_event_ledger_error() {
    let fx = start_gated_run();
    let db_s = fx.db.to_str().unwrap();

    // Passing --cause to `operator approve` fails closed naming the accepted approval flags.
    let bad_cause = run_cli(
        fx.dir.path(),
        &[
            "runs",
            "operator",
            "approve",
            "--run",
            &fx.run_id,
            "--reason",
            "wrong flag",
            "--cause",
            "external",
            "--db",
            db_s,
        ],
    );
    assert!(!bad_cause.status.success());
    assert!(
        String::from_utf8_lossy(&bad_cause.stderr).contains("--action"),
        "{}",
        String::from_utf8_lossy(&bad_cause.stderr)
    );

    // Poisoning the very first approval event leaves entries empty and paints `appr  ledger error`.
    append_operator_event(
        &fx,
        json!({
            "command_id": "cmd-poison-first",
            "command": "approval",
            "operator": "alice",
            "args": {"kind": "bogus"}
        }),
    );
    let inspect = fx.inspect(&[]);
    assert!(inspect.status.success());
    let text = String::from_utf8_lossy(&inspect.stdout);
    assert!(text.contains("appr  ledger error at seq"), "{text}");
}
