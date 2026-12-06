//! End-to-end CLI tests for Slice 2 recipe outlines and ordered chains
//! (decision 0136): `library compile` on chains with per-stage crews and
//! top-level `--seat` overrides, joint refusal diagnostics, and `runs inspect`
//! surfacing chain metadata while leaving standalone runs unchanged.

use std::path::Path;

use brokkr_runtime::bundle::Bundle;
use brokkr_runtime::engine::Engine;
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::built::brokkr;
use crate::workspace_root::workspace;

fn save_json(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().expect("json path has parent")).unwrap();
    let body = serde_json::to_vec_pretty(value).unwrap();
    std::fs::write(path, body).unwrap();
}

struct ChainCliWorkspace {
    dir: tempfile::TempDir,
}

impl ChainCliWorkspace {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        ["adapters", "agents/charters", "crews", "recipes"]
            .into_iter()
            .for_each(|sub| std::fs::create_dir_all(root.join(sub)).unwrap());
        for (rel, body) in [
            ("agents/charters/work.md", "# Work\n"),
            ("agents/charters/rev.md", "# Review\n"),
        ] {
            std::fs::write(root.join(rel), body).unwrap();
        }
        std::fs::copy(
            workspace().join("adapters/claude.json"),
            root.join("adapters/claude.json"),
        )
        .unwrap();
        save_json(
            &root.join("agents/worker.json"),
            &json!({
                "description": "Worker role.",
                "charter": "charters/work.md",
                "models": ["opus"],
                "efforts": {"opus": "high"}
            }),
        );
        save_json(
            &root.join("agents/reviewer.json"),
            &json!({
                "description": "Review gate role.",
                "charter": "charters/rev.md",
                "models": ["fable"],
                "efforts": {"fable": "xhigh"}
            }),
        );
        Self::write_stage(
            root,
            "plan-stage",
            "draft",
            json!({
                "needs": ["brief"],
                "endings": {"done": {"outputs": ["plan_doc"]}, "stop": {}}
            }),
        );
        Self::write_stage(
            root,
            "build-stage",
            "implement",
            json!({
                "needs": ["plan_doc"],
                "endings": {"done": {"outputs": ["artifact"]}, "stop": {}}
            }),
        );
        Self::write_stage(
            root,
            "strict-stage",
            "implement",
            json!({
                "needs": ["plan_doc", "missing_spec"],
                "endings": {"done": {"outputs": ["artifact"]}, "stop": {}}
            }),
        );
        save_json(
            &root.join("crews/plan-crew.json"),
            &json!({
                "name": "plan-crew",
                "seats": {
                    "draft": {"models": ["sonnet"], "efforts": {"sonnet": "medium"}}
                }
            }),
        );
        save_json(
            &root.join("recipes/delivery/bundle.json"),
            &json!({
                "name": "delivery",
                "description": "Plan then build chain.",
                "stages": [
                    {"id": "plan", "recipe": "plan-stage", "crew": "plan-crew"},
                    {"id": "build", "recipe": "build-stage"}
                ]
            }),
        );
        save_json(
            &root.join("recipes/bad-joint/bundle.json"),
            &json!({
                "name": "bad-joint",
                "stages": [
                    {"id": "plan", "recipe": "plan-stage"},
                    {"id": "build", "recipe": "strict-stage"}
                ]
            }),
        );
        Self { dir }
    }

    fn write_stage(root: &Path, name: &str, work: &str, outline: Value) {
        let dir = root.join("recipes").join(name);
        save_json(
            &dir.join("policy.json"),
            &json!({
                "schema": "forge.phase-machine/v2",
                "phases": [work, "review", "done", "stop"],
                "initial": work,
                "terminal": ["done", "stop"],
                "rules": [
                    {"id": "W-OK", "from": work, "result": "complete", "next": "review", "reason": "review"},
                    {"id": "W-FAIL", "from": work, "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
                    {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"},
                    {"id": "R-HOLD", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "hold"}
                ]
            }),
        );
        save_json(
            &dir.join("bundle.json"),
            &json!({
                "name": name,
                "policy": "policy.json",
                "protected_phase": "review",
                "outline": outline,
                "seats": {
                    work: {"class": "work", "results": ["complete", "broken"], "agent": "worker"},
                    "review": {"class": "gate", "results": ["clean", "security-hold"], "agent": "reviewer"}
                }
            }),
        );
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }
}

#[test]
fn library_compile_verifies_chain_with_stage_crew_and_top_level_override() {
    let ws = ChainCliWorkspace::new();
    let ok = brokkr([
        "library",
        "compile",
        "--bundle",
        "recipes/delivery",
        "--seat",
        "build__implement=models=sonnet,effort=high",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(
        ok.status.success(),
        "expected chain compile success; stderr:\n{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let parsed: Value = serde_json::from_slice(&ok.stdout).expect("compiled JSON");
    assert_eq!(parsed["bundle"], "delivery");
    assert_eq!(parsed["chain"]["stages"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["chain"]["stages"][0]["id"], "plan");
    assert_eq!(parsed["chain"]["stages"][0]["crew_name"], "plan-crew");
    assert_eq!(parsed["chain"]["stages"][1]["id"], "build");
    assert_eq!(
        parsed["chain"]["stages"][1]["crew_name"],
        "implement=sonnet"
    );
    assert!(parsed["manifest"]["chain"]["stages"][0]["base_recipe_digest"].is_string());
    assert!(parsed["manifest"]["chain"]["stages"][0]["crew_digest"].is_string());
    assert!(parsed["manifest"]["crew"]["bindings"]["build__implement"].is_object());

    let bad = brokkr(["library", "compile", "--bundle", "recipes/bad-joint"])
        .current_dir(ws.root())
        .env("HOME", ws.root())
        .output()
        .unwrap();
    assert!(!bad.status.success(), "bad joint must refuse");
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("missing_spec") && stderr.contains("joint 'plan'"),
        "expected joint refusal naming missing_spec; stderr:\n{stderr}"
    );
}

#[test]
fn runs_inspect_surfaces_chain_metadata_and_leaves_standalone_unchanged() {
    let ws = ChainCliWorkspace::new();
    let db = ws.root().join(".forge/journal.db");
    let db_str = db.to_str().unwrap();

    let chain_bundle = Bundle::compile_with(
        &ws.root().join("recipes/delivery"),
        &ws.root().join("agents"),
        &ws.root().join("adapters"),
    )
    .unwrap();
    let standalone_bundle = Bundle::compile_with(
        &ws.root().join("recipes/plan-stage"),
        &ws.root().join("agents"),
        &ws.root().join("adapters"),
    )
    .unwrap();

    let chain_id = Engine::start(
        Store::open(&db).unwrap(),
        chain_bundle,
        "chain feature",
        None,
    )
    .unwrap()
    .run_id;
    let standalone_id = Engine::start(
        Store::open(&db).unwrap(),
        standalone_bundle,
        "standalone feature",
        None,
    )
    .unwrap()
    .run_id;

    let chain_text = brokkr(["runs", "inspect", "--run", &chain_id, "--db", db_str])
        .current_dir(ws.root())
        .env("HOME", ws.root())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(chain_text.status.success());
    let text = String::from_utf8_lossy(&chain_text.stdout);
    assert!(
        text.contains("chain  plan(plan-crew) -> build"),
        "expected chain line in inspect output:\n{text}"
    );

    let chain_json = brokkr([
        "runs", "inspect", "--run", &chain_id, "--db", db_str, "--json",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(chain_json.status.success());
    let view: Value = serde_json::from_slice(&chain_json.stdout).unwrap();
    assert_eq!(view["chain"]["label"], "plan(plan-crew) -> build");
    assert_eq!(view["chain"]["stages"].as_array().unwrap().len(), 2);

    let standalone_text = brokkr(["runs", "inspect", "--run", &standalone_id, "--db", db_str])
        .current_dir(ws.root())
        .env("HOME", ws.root())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(standalone_text.status.success());
    assert!(
        !String::from_utf8_lossy(&standalone_text.stdout).contains("chain  "),
        "standalone inspect must not render a chain line"
    );
    let standalone_json = brokkr([
        "runs",
        "inspect",
        "--run",
        &standalone_id,
        "--db",
        db_str,
        "--json",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(standalone_json.status.success());
    let standalone_view: Value = serde_json::from_slice(&standalone_json.stdout).unwrap();
    assert!(
        standalone_view.get("chain").is_none(),
        "standalone RunView must omit 'chain'"
    );
}

fn git_run(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

fn write_fake_brokkr(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let fake = dir.join("fake-brokkr");
    std::fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
    let mut perms = std::fs::metadata(&fake).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fake, perms).unwrap();
    fake
}

fn setup_ship_seat_repo() -> (tempfile::TempDir, std::path::PathBuf) {
    let work = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(work.path().join("scripts")).unwrap();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::copy(
        repo_root.join("recipes/fast/scripts/ship-seat.sh"),
        work.path().join("scripts/ship-seat.sh"),
    )
    .unwrap();
    for args in [
        ["init", "-q"].as_slice(),
        ["config", "user.email", "proof@example.invalid"].as_slice(),
        ["config", "user.name", "Proof"].as_slice(),
    ] {
        git_run(work.path(), args);
    }
    std::fs::write(work.path().join("tracked"), "clean\n").unwrap();
    std::fs::write(
        work.path().join(".gitignore"),
        ".forge/\nprompt.md\nresult.json\nscripts/\nfake-brokkr\n",
    )
    .unwrap();
    git_run(work.path(), &["add", "tracked", ".gitignore"]);
    git_run(
        work.path(),
        &["-c", "commit.gpgsign=false", "commit", "-qm", "base"],
    );
    let head = String::from_utf8(
        std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(work.path())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    std::fs::create_dir_all(work.path().join(".forge/ledger")).unwrap();
    std::fs::write(
        work.path().join(".forge/ledger/known-run.md"),
        format!("Repository head: `{}`\n", head.trim()),
    )
    .unwrap();
    let fake = write_fake_brokkr(work.path());
    (work, fake)
}

fn assert_ship_seat_rule_ids(workdir: &Path, script: &Path, scratch: &Path, fake_brokkr: &Path) {
    for (rule_id, expected_result) in [
        ("SHIP-READY", "shipped"),
        ("a__SHIP-READY", "shipped"),
        ("outer__inner__SHIP-READY", "shipped"),
        ("__SHIP-READY", "ready"),
        ("a__REVIEW-CLEAN", "ready"),
    ] {
        let prompt_path = scratch.join("prompt.md");
        let result_path = scratch.join("result.json");
        let _ = std::fs::remove_file(&result_path);
        std::fs::write(
            &prompt_path,
            format!(
                "Run context (journal-derived, read-only):\n```json\n{{\n  \"journal\": \"journal.db\",\n  \"last_decision\": {{\n    \"rule_id\": \"{rule_id}\"\n  }},\n  \"run_id\": \"known-run\"\n}}\n```\n\n    {}\n",
                result_path.display()
            ),
        )
        .unwrap();
        let output = std::process::Command::new("bash")
            .args([
                script.to_str().unwrap(),
                prompt_path.to_str().unwrap(),
                fake_brokkr.to_str().unwrap(),
            ])
            .current_dir(workdir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "ship-seat failed for rule_id={rule_id}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let parsed: Value = serde_json::from_slice(&std::fs::read(&result_path).unwrap()).unwrap();
        assert_eq!(
            parsed["result"], expected_result,
            "rule_id={rule_id}: {parsed}"
        );
    }
}

#[test]
fn ship_seat_confirms_stage_prefixed_ship_ready_rule_ids() {
    let (work, fake) = setup_ship_seat_repo();
    assert_ship_seat_rule_ids(
        work.path(),
        &work.path().join("scripts/ship-seat.sh"),
        work.path(),
        &fake,
    );
}

#[test]
fn scaffolded_ship_seat_confirms_stage_prefixed_ship_ready_rule_ids() {
    let repo = crate::brokkr_folder::Repo::new();
    let init = repo.init_with_only(&["claude"]);
    assert_eq!(init.code, Some(0), "brokkr init failed: {}", init.stderr);
    let script = repo.root.join(".brokkr/scripts/ship-seat.sh");
    assert!(script.is_file(), "brokkr init must scaffold ship-seat.sh");

    let head = String::from_utf8(
        std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&repo.root)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    std::fs::create_dir_all(repo.root.join(".brokkr/state/ledger")).unwrap();
    std::fs::write(
        repo.root.join(".brokkr/state/ledger/known-run.md"),
        format!("Repository head: `{}`\n", head.trim()),
    )
    .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let fake = write_fake_brokkr(scratch.path());

    assert_ship_seat_rule_ids(&repo.root, &script, scratch.path(), &fake);
}
