//! End-to-end CLI tests for Slice 1 crews (decision 0136):
//! `library compile --crew/--seat`, `runs` and `runs inspect` distinguishing
//! runs of the same recipe under different crews, `resume` crew-drift refusal,
//! and `queue add --crew/--seat`.

use std::path::Path;

use brokkr_runtime::bundle::{Bundle, CrewRequest};
use brokkr_runtime::engine::Engine;
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::built::brokkr;
use crate::workspace_root::workspace;

fn write_two_phase_recipe(recipe_dir: &Path, name: &str, description: &str, implement_agent: &str) {
    std::fs::create_dir_all(recipe_dir).unwrap();
    write_json(
        &recipe_dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["implement", "review", "done", "stop"],
            "initial": "implement",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "I-OK", "from": "implement", "result": "complete", "next": "review", "reason": "review"},
                {"id": "I-BAD", "from": "implement", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"},
                {"id": "R-BACK", "from": "review", "result": "residual", "next": "implement", "reason": "fix"}
            ]
        }),
    );
    write_json(
        &recipe_dir.join("bundle.json"),
        &json!({
            "name": name,
            "description": description,
            "policy": "policy.json",
            "seats": {
                "implement": {"agent": implement_agent, "results": ["complete", "broken"]},
                "review": {"class": "gate", "agent": "rev", "results": ["clean", "residual"]}
            }
        }),
    );
}

struct CrewWorkspace {
    dir: tempfile::TempDir,
}

impl CrewWorkspace {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for sub in ["agents/charters", "adapters", "crews", "recipes/demo"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        std::fs::copy(
            workspace().join("adapters/claude.json"),
            root.join("adapters/claude.json"),
        )
        .unwrap();
        std::fs::write(root.join("agents/charters/imp.md"), "# Implement\n").unwrap();
        std::fs::write(root.join("agents/charters/rev.md"), "# Review\n").unwrap();
        write_json(
            &root.join("agents/imp.json"),
            &json!({
                "description": "Implement role.",
                "charter": "charters/imp.md",
                "models": ["opus"],
                "efforts": {"opus": "high"}
            }),
        );
        write_json(
            &root.join("agents/rev.json"),
            &json!({
                "description": "Review gate role.",
                "charter": "charters/rev.md",
                "models": ["fable"],
                "efforts": {"fable": "xhigh"}
            }),
        );
        write_two_phase_recipe(&root.join("recipes/demo"), "demo", "Demo recipe.", "imp");
        write_json(
            &root.join("crews/fast-crew.json"),
            &json!({
                "name": "fast-crew",
                "seats": {
                    "implement": {"models": ["sonnet"], "efforts": {"sonnet": "low"}}
                }
            }),
        );
        write_json(
            &root.join("crews/frontier-crew.json"),
            &json!({
                "name": "frontier-crew",
                "seats": {
                    "implement": {"models": ["opus"], "efforts": {"opus": "xhigh"}},
                    "review": {"models": ["opus"], "efforts": {"opus": "xhigh"}}
                }
            }),
        );
        Self { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn compile_bundle(&self, crew: Option<&CrewRequest>) -> Bundle {
        Bundle::compile_with_crew(
            &self.root().join("recipes/demo"),
            &self.root().join("agents"),
            &self.root().join("adapters"),
            crew,
        )
        .unwrap()
    }
}

fn write_json(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

#[test]
fn library_compile_accepts_crew_and_seat_flags_and_refuses_invalid_ones() {
    let ws = CrewWorkspace::new();
    let out = brokkr([
        "library",
        "compile",
        "--bundle",
        "recipes/demo",
        "--crew",
        "fast-crew",
        "--seat",
        "review=models=opus,efforts=opus:high",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["manifest"]["crew"]["name"], "fast-crew");
    assert_eq!(
        parsed["manifest"]["crew"]["bindings"]["implement"]["origin"],
        "crew"
    );
    assert_eq!(
        parsed["manifest"]["crew"]["bindings"]["review"]["origin"],
        "cli"
    );
    assert_eq!(parsed["manifest"]["agents"]["implement"]["model"], "sonnet");
    assert_eq!(parsed["manifest"]["agents"]["review"]["model"], "opus");

    // Explicit relative --crew path resolves relative to the typed directory.
    let rel_path = ws.root().join("alt-crew.json");
    write_json(
        &rel_path,
        &json!({
            "name": "alt-crew",
            "seats": {"implement": {"models": ["sonnet"], "efforts": {"sonnet": "low"}}}
        }),
    );
    let by_path = brokkr([
        "library",
        "compile",
        "--bundle",
        "recipes/demo",
        "--crew",
        "./alt-crew.json",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(
        by_path.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&by_path.stderr)
    );
    let by_path_json: Value = serde_json::from_slice(&by_path.stdout).unwrap();
    assert_eq!(by_path_json["manifest"]["crew"]["name"], "alt-crew");
    assert_eq!(by_path_json["manifest"]["crew"]["source"]["kind"], "path");

    // Unknown seat fails closed with non-zero exit.
    let bad = brokkr([
        "library",
        "compile",
        "--bundle",
        "recipes/demo",
        "--seat",
        "nonexistent=imp",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("unknown seat") && stderr.contains("nonexistent"),
        "stderr: {stderr}"
    );
}

#[test]
fn runs_listing_and_inspect_distinguish_two_crews_on_same_recipe() {
    let ws = CrewWorkspace::new();
    let db = ws.root().join(".forge/forge.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let start_with = |crew: &str| {
        let req = CrewRequest::from_cli(Some(crew), &[], &[])
            .unwrap()
            .unwrap();
        Engine::start(
            Store::open(&db).unwrap(),
            ws.compile_bundle(Some(&req)),
            "shared-feature",
            None,
        )
        .unwrap()
    };

    let run_fast = start_with("fast-crew").run_id;
    let run_frontier = start_with("frontier-crew").run_id;
    let run_unbound = Engine::start(
        Store::open(&db).unwrap(),
        ws.compile_bundle(None),
        "shared-feature",
        None,
    )
    .unwrap()
    .run_id;

    // 1. `brokkr runs --json` distinguishes crew-bound runs and omits crew on unbound run.
    let runs_json = brokkr(["runs", "--db", db.to_str().unwrap(), "--json"])
        .current_dir(ws.root())
        .env("HOME", ws.root())
        .output()
        .unwrap();
    assert!(
        runs_json.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&runs_json.stderr)
    );
    let list: Value = serde_json::from_slice(&runs_json.stdout).unwrap();
    let rows = list["runs"].as_array().unwrap();
    let find_row = |id: &str| rows.iter().find(|r| r["run_id"] == id).unwrap();
    assert_eq!(find_row(&run_fast)["crew"], "fast-crew");
    assert_eq!(find_row(&run_frontier)["crew"], "frontier-crew");
    assert!(find_row(&run_unbound).get("crew").is_none());

    // 2. `brokkr runs` text output prints distinct `crew` lines.
    let runs_text = brokkr(["runs", "--db", db.to_str().unwrap()])
        .current_dir(ws.root())
        .env("HOME", ws.root())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(runs_text.status.success());
    let text = String::from_utf8_lossy(&runs_text.stdout);
    assert!(text.contains("crew  fast-crew"), "runs text:\n{text}");
    assert!(text.contains("crew  frontier-crew"), "runs text:\n{text}");

    assert_inspect_crew_views(&ws, &db, &run_fast, &run_frontier, &run_unbound);
    assert_resume_refuses_crew_drift(&ws, &db, &run_fast);
}

fn assert_inspect_crew_views(
    ws: &CrewWorkspace,
    db: &Path,
    run_fast: &str,
    run_frontier: &str,
    run_unbound: &str,
) {
    let inspect_json = brokkr([
        "runs",
        "inspect",
        "--run",
        run_fast,
        "--db",
        db.to_str().unwrap(),
        "--json",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(inspect_json.status.success());
    let view: Value = serde_json::from_slice(&inspect_json.stdout).unwrap();
    assert_eq!(view["recipe"], "demo");
    assert_eq!(view["crew"]["label"], "fast-crew");
    assert_eq!(view["crew"]["name"], "fast-crew");
    assert_eq!(view["summary"]["crew"], "fast-crew");
    assert_eq!(view["crew"]["bindings"]["implement"]["origin"], "crew");

    let inspect_text = brokkr([
        "runs",
        "inspect",
        "--run",
        run_frontier,
        "--db",
        db.to_str().unwrap(),
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .env("NO_COLOR", "1")
    .output()
    .unwrap();
    assert!(inspect_text.status.success());
    let itext = String::from_utf8_lossy(&inspect_text.stdout);
    assert!(
        itext.contains("crew  frontier-crew"),
        "inspect text:\n{itext}"
    );

    // Unbound run inspect omits crew cleanly.
    let unbound_inspect = brokkr([
        "runs",
        "inspect",
        "--run",
        run_unbound,
        "--db",
        db.to_str().unwrap(),
        "--json",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(unbound_inspect.status.success());
    let uview: Value = serde_json::from_slice(&unbound_inspect.stdout).unwrap();
    assert!(uview.get("crew").is_none());
    assert!(uview["summary"].get("crew").is_none());
}

fn assert_resume_refuses_crew_drift(ws: &CrewWorkspace, db: &Path, run_fast: &str) {
    let drift = brokkr([
        "resume",
        "--run",
        run_fast,
        "--bundle",
        "recipes/demo",
        "--crew",
        "frontier-crew",
        "--db",
        db.to_str().unwrap(),
        "--no-view",
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(!drift.status.success());
    let dstderr = String::from_utf8_lossy(&drift.stderr);
    assert!(
        dstderr.contains("crew differs") && dstderr.contains("fast-crew"),
        "expected crew drift refusal, got:\n{dstderr}"
    );
}

#[test]
fn queue_add_accepts_crew_and_seat_flags() {
    let ws = CrewWorkspace::new();
    let db = ws.root().join(".forge/forge.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();

    let add = brokkr([
        "queue",
        "add",
        "--recipe",
        "demo",
        "--crew",
        "fast-crew",
        "--seat",
        "review=models=opus,efforts=opus:high",
        "--feature",
        "queued with crew",
        "--reason",
        "test crew queueing",
        "--db",
        db.to_str().unwrap(),
    ])
    .current_dir(ws.root())
    .env("HOME", ws.root())
    .output()
    .unwrap();
    assert!(
        add.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );

    let list = brokkr(["queue", "list", "--db", db.to_str().unwrap(), "--json"])
        .current_dir(ws.root())
        .env("HOME", ws.root())
        .output()
        .unwrap();
    assert!(
        list.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let parsed: Value = serde_json::from_slice(&list.stdout).unwrap();
    let rows = parsed.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0]["launch"]["crew"]["crew"],
        json!({"name": "fast-crew"})
    );
    assert_eq!(
        rows[0]["launch"]["crew"]["seats"]["review"]["models"],
        json!(["opus"])
    );
}

fn write_fake_claude(bin_dir: &Path) {
    use std::os::unix::fs::PermissionsExt;

    std::fs::create_dir_all(bin_dir).unwrap();
    let script = r#"#!/bin/sh
set -eu
if [ "${1:-}" = "--version" ]; then
  printf '2.1.316 (Claude Code)\n'
  exit 0
fi
model="unknown"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --model)
      model="${2:-unknown}"
      shift 2
      ;;
    --model=*)
      model="${1#--model=}"
      shift
      ;;
    *)
      shift
      ;;
  esac
done
prompt=$(cat)
marker='to exactly this file:

    '
after='

with the shape:'
rest=${prompt##*"$marker"}
target=${rest%%"$after"*}
mkdir -p "$(dirname "$target")"
case "$prompt" in
  *"Phase: review"*)
    printf '{"result":"clean","findings":[],"notes":"model=%s"}\n' "$model" > "$target"
    ;;
  *)
    printf '{"result":"complete","notes":"model=%s"}\n' "$model" > "$target"
    ;;
esac
printf '{"type":"system","subtype":"init","session_id":"sess-%s","model":"%s"}\n' "$model" "$model"
printf '{"type":"assistant","message":{"id":"msg_%s","model":"%s","usage":{"input_tokens":10,"output_tokens":5}}}\n' "$model" "$model"
printf '{"type":"result","subtype":"success","session_id":"sess-%s","num_turns":1,"total_cost_usd":0.01,"usage":{"input_tokens":10,"output_tokens":5}}\n' "$model"
"#;
    let bin = bin_dir.join("claude");
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn extract_run_id(stderr: &str) -> String {
    stderr
        .lines()
        .find_map(|line| line.strip_prefix("run started: "))
        .map(str::trim)
        .expect("run started line in stderr")
        .to_string()
}

fn setup_eval_matrix_workspace(root: &Path) -> (std::path::PathBuf, String) {
    write_json(
        &root.join("agents/eval-imp.json"),
        &json!({
            "description": "Multi-model eval implementer.",
            "charter": "charters/imp.md",
            "models": ["fable", "opus", "sonnet"],
            "efforts": {"fable": "xhigh", "opus": "high", "sonnet": "low"}
        }),
    );
    write_two_phase_recipe(
        &root.join("recipes/eval-matrix"),
        "eval-matrix",
        "Single recipe run across three declared models.",
        "eval-imp",
    );
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@example.com"],
        &["config", "user.name", "Test"],
        &["add", "."],
        &["commit", "-q", "-m", "init"],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }
    let bin_dir = root.join("fake-bin");
    write_fake_claude(&bin_dir);
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let db = root.join(".forge/forge.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    (db, path_env)
}

fn assert_eval_pair_compares_as_one_recipe(
    root: &Path,
    db: &Path,
    left: &(&str, &str, String),
    right: &(&str, &str, String),
) {
    let (alias_a, concrete_a, id_a) = left;
    let (alias_b, concrete_b, id_b) = right;
    let cmp_out = brokkr(["runs", "compare", id_a, id_b, "--db", db.to_str().unwrap()])
        .current_dir(root)
        .env("HOME", root)
        .output()
        .unwrap();
    assert!(
        cmp_out.status.success(),
        "compare failed: {}",
        String::from_utf8_lossy(&cmp_out.stderr)
    );
    let cmp: Value = serde_json::from_slice(&cmp_out.stdout).unwrap();
    assert_eq!(cmp["comparison"]["same_recipe"], true);
    assert_eq!(cmp["comparison"]["same_feature"], true);
    assert_ne!(
        cmp["runs"][id_a]["manifest"]["sha256"],
        cmp["runs"][id_b]["manifest"]["sha256"]
    );
    assert_eq!(
        cmp["runs"][id_a]["crew"]["label"],
        format!("implement={alias_a}")
    );
    assert_eq!(
        cmp["runs"][id_b]["crew"]["label"],
        format!("implement={alias_b}")
    );
    assert_eq!(
        cmp["runs"][id_a]["crew"]["base_recipe_digest"],
        cmp["runs"][id_b]["crew"]["base_recipe_digest"]
    );
    assert_eq!(
        cmp["comparison"]["resolution_divergence"]["implement"]["a"]["model"],
        *concrete_a
    );
    assert_eq!(
        cmp["comparison"]["resolution_divergence"]["implement"]["b"]["model"],
        *concrete_b
    );
}

fn run_eval_choice(
    root: &Path,
    db: &Path,
    path_env: &str,
    alias: &str,
    effort: &str,
    concrete: &str,
) -> String {
    let out = brokkr([
        "run",
        "--recipe",
        "eval-matrix",
        "--feature",
        "eval-three-models",
        "--model",
        &format!("implement={alias}"),
        "--db",
        db.to_str().unwrap(),
        "--no-view",
    ])
    .current_dir(root)
    .env("HOME", root)
    .env("PATH", path_env)
    .output()
    .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "run for {alias} failed:\nstderr: {stderr}"
    );
    let run_id = extract_run_id(&stderr);

    let inspect = brokkr([
        "runs",
        "inspect",
        "--run",
        &run_id,
        "--db",
        db.to_str().unwrap(),
        "--json",
    ])
    .current_dir(root)
    .env("HOME", root)
    .output()
    .unwrap();
    assert!(inspect.status.success());
    let view: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(view["crew"]["label"], format!("implement={alias}"));
    assert_eq!(view["crew"]["bindings"]["implement"]["origin"], "model");
    assert_eq!(
        view["crew"]["bindings"]["implement"]["models"],
        json!([alias])
    );
    assert_eq!(
        view["crew"]["bindings"]["implement"]["efforts"][alias],
        effort
    );
    let impl_part = view["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == "implement")
        .expect("implement participant");
    assert_eq!(impl_part["model"]["text"], concrete);
    run_id
}

#[test]
fn run_with_three_model_overrides_journals_each_override_and_compares_as_one_recipe() {
    let ws = CrewWorkspace::new();
    let root = ws.root();
    let (db, path_env) = setup_eval_matrix_workspace(root);

    let compiled = brokkr([
        "library",
        "compile",
        "--bundle",
        "recipes/eval-matrix",
        "--model",
        "implement=sonnet",
    ])
    .current_dir(root)
    .env("HOME", root)
    .output()
    .unwrap();
    assert!(
        compiled.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let compiled_json: Value = serde_json::from_slice(&compiled.stdout).unwrap();
    assert_eq!(
        compiled_json["manifest"]["agents"]["implement"]["model"],
        "sonnet"
    );
    assert_eq!(
        compiled_json["manifest"]["crew"]["bindings"]["implement"]["origin"],
        "model"
    );

    let choices = [
        ("fable", "xhigh", "claude-fable-5-2"),
        ("opus", "high", "claude-opus-5-5"),
        ("sonnet", "low", "claude-sonnet-5-5"),
    ];
    let run_ids: Vec<_> = choices
        .into_iter()
        .map(|(alias, effort, concrete)| {
            let id = run_eval_choice(root, &db, &path_env, alias, effort, concrete);
            (alias, concrete, id)
        })
        .collect();

    for i in 0..run_ids.len() {
        for j in (i + 1)..run_ids.len() {
            assert_eval_pair_compares_as_one_recipe(root, &db, &run_ids[i], &run_ids[j]);
        }
    }

    let run_refused = |args: &[&str]| -> String {
        let out = brokkr(args)
            .current_dir(root)
            .env("HOME", root)
            .env("PATH", &path_env)
            .output()
            .unwrap();
        assert!(!out.status.success(), "expected refusal for {args:?}");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let db_str = db.to_str().unwrap();
    let bad_stderr = run_refused(&[
        "run",
        "--recipe",
        "eval-matrix",
        "--feature",
        "eval-three-models",
        "--model",
        "implement=haiku",
        "--db",
        db_str,
        "--no-view",
    ]);
    assert!(
        bad_stderr.contains("haiku") && bad_stderr.contains("declared models"),
        "expected undeclared model refusal, got:\n{bad_stderr}"
    );

    // Operator verbs that do not apply launch bindings refuse `--model` fail-closed.
    let op_stderr = run_refused(&[
        "runs",
        "operator",
        "--run",
        &run_ids[0].2,
        "--reason",
        "no-model-on-stop",
        "--model",
        "implement=sonnet",
        "--db",
        db_str,
        "stop",
    ]);
    assert!(
        op_stderr.contains("--model belong to 'retry --member' alone"),
        "expected operator --model refusal, got:\n{op_stderr}"
    );
}
