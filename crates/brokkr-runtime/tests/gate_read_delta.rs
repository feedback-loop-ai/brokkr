//! End-to-end integration tests for opt-in gate delta return reads
//! (decision 0109; decision 0154; #1088 Slice 1).

use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{fold, Status};
use brokkr_core::gate_read::{GateReadMode, GateReadRecord, WholeReadTrigger};
use brokkr_runtime::bundle::{Bundle, CompileError, GateReadCompileError};
use brokkr_runtime::engine::Engine;
use brokkr_store::Store;
use brokkr_view::{AnalyticsHearth, AnalyticsRun, Query, Range};
use serde_json::{json, Value};

use crate::in_own_home::own_home;

#[path = "support/gate_read_repo.rs"]
mod repo_fixture;
use repo_fixture::{canonical_tempdir, git, submodule_heads};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Write a tiny Python driver implementing `forge-driver/v1` for hermetic tests.
fn write_python_driver(path: &Path, body: &str) {
    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, subprocess, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def about_app(severity="low", line=1, finding_id="bug-1"):
    return {{"id": finding_id, "file": "src/app.rs", "line": line, "summary": "check me", "severity": severity, "security": False}}

def succeeded(word, notes, findings=None):
    result = {{"result": word, "inputs": {{}}, "notes": notes}}
    if findings is not None:
        result["findings"] = findings
    send_result(result)

def send_result(result):
    send({{"proto": "forge-driver/v1", "msg_id": "res", "type": "result", "effect_id": effect_id, "attempt_id": attempt_id, "status": "succeeded", "result": result, "error": None}})

def read_patch(gate_read):
    if isinstance(gate_read, dict) and gate_read.get("patch_summary_path"):
        with open(gate_read["patch_summary_path"]) as patch:
            return patch.read()
    return None

hello = json.loads(sys.stdin.readline())
send({{"proto": "forge-driver/v1", "msg_id": "cap", "type": "capabilities", "driver": "test", "version": "1", "supports": []}})
start = json.loads(sys.stdin.readline())
effect_id = start["effect_id"]
attempt_id = start["attempt_id"]
inp = start["input"]
send({{"proto": "forge-driver/v1", "msg_id": "acc", "type": "accepted", "effect_id": effect_id, "attempt_id": attempt_id, "session_ref": None}})
{body}
sys.stdin.readline()
"#
    );
    std::fs::write(path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn write_review_driver(path: &Path, log: &Path, body: &str) {
    write_python_driver(
        path,
        &format!(
            r#"
log_path = {log:?}
visits = []
if os.path.exists(log_path):
    with open(log_path) as f:
        visits = [json.loads(line) for line in f if line.strip()]
visit_num = len(visits) + 1
gate_read = inp.get("gate_read")

def record_visit(fields):
    with open(log_path, "a") as f:
        f.write(json.dumps({{"gate_read": gate_read, **fields}}) + "\n")

{body}
"#,
            log = log.to_string_lossy(),
        ),
    );
}

fn write_implement_driver(path: &Path, counter: &Path, body: &str, notes: &str) {
    write_python_driver(
        path,
        &format!(
            r#"
cnt_path = {counter:?}
n = int(open(cnt_path).read().strip()) if os.path.exists(cnt_path) else 0
n += 1
open(cnt_path, "w").write(str(n))
wd = inp["workdir"]

def run_git(*args, quiet=False):
    output = subprocess.DEVNULL if quiet else None
    subprocess.run(["git", "-c", "commit.gpgsign=false", "-c", "user.name=Test", "-c", "user.email=test@local", *args], cwd=wd, check=True, stdout=output, stderr=output, env={{**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}})

{body}
succeeded("done", {notes})
"#,
            counter = counter.to_string_lossy(),
        ),
    );
}

fn hire_office(root: &Path, name: &str, script: &Path, gate: bool) {
    let script_str = script.to_string_lossy().into_owned();
    let driver = ["python3", script_str.as_str()];
    crate::office::hire(root, name, &driver, None);
    if gate {
        let adapter_path = root.join(format!("adapters/{name}.json"));
        let mut adapter: Value =
            serde_json::from_str(&std::fs::read_to_string(&adapter_path).unwrap()).unwrap();
        adapter["trust_tier"] = json!("trusted");
        adapter["judges"] = json!([name]);
        std::fs::write(
            &adapter_path,
            serde_json::to_string_pretty(&adapter).unwrap(),
        )
        .unwrap();
    }
}

fn init_branching_repo(repo: &Path) -> (String, String) {
    std::fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/app.rs"), "fn main() { /* v0 */ }\n").unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "base"]);
    let base_head = git(repo, &["rev-parse", "HEAD"]);

    git(repo, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(repo.join("src/app.rs"), "fn main() { /* v1 */ }\n").unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "feature v1"]);
    let feat_head = git(repo, &["rev-parse", "HEAD"]);

    // Advance main with unrelated files INCLUDING a protected contracts/** path
    git(repo, &["checkout", "-q", "main"]);
    std::fs::create_dir_all(repo.join("contracts")).unwrap();
    std::fs::create_dir_all(repo.join("notes")).unwrap();
    std::fs::write(repo.join("contracts/upstream.json"), "{}\n").unwrap();
    std::fs::write(repo.join("notes/upstream.txt"), "# upstream\n").unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "main advances"]);

    git(repo, &["checkout", "-q", "feature"]);
    (base_head, feat_head)
}

struct GateReadWorkspace {
    dir: tempfile::TempDir,
    repo: PathBuf,
    bundle_dir: PathBuf,
    log_dir: PathBuf,
    base_head: String,
}

impl GateReadWorkspace {
    fn new() -> Self {
        let dir = canonical_tempdir();
        let repo = dir.path().join("repo");
        let bundle_dir = dir.path().join("bundle");
        let log_dir = dir.path().join("logs");
        std::fs::create_dir_all(&bundle_dir).unwrap();
        std::fs::create_dir_all(&log_dir).unwrap();
        let (base_head, _) = init_branching_repo(&repo);
        Self {
            dir,
            repo,
            bundle_dir,
            log_dir,
            base_head,
        }
    }

    fn compile_bundle(&self) -> Bundle {
        compile_bundle(self.dir.path(), &self.bundle_dir).unwrap()
    }

    fn drive(&self, bundle: Bundle, db: &str, feature: &str) -> Engine {
        start_and_drive(self.dir.path(), &self.repo, bundle, db, feature)
    }
}

fn compile_bundle(root: &Path, bundle_dir: &Path) -> Result<Bundle, CompileError> {
    Bundle::compile_with(bundle_dir, &root.join("agents"), &root.join("adapters"))
}

fn start_and_drive(root: &Path, repo: &Path, bundle: Bundle, db: &str, feature: &str) -> Engine {
    crate::own_home::required();
    let store = Store::open(&root.join(db)).unwrap();
    let mut engine = Engine::start(store, bundle, feature, Some(repo.to_path_buf())).unwrap();
    engine.drive().unwrap();
    engine
}

fn read_visits(log: &Path, skip_blank_lines: bool) -> Vec<Value> {
    std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .filter(|line| !skip_blank_lines || !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn assert_full_read(visit: &Value, trigger: &str) {
    assert_eq!(visit["gate_read"]["mode"], "full");
    assert_eq!(visit["gate_read"]["trigger"], trigger);
}

#[test]
fn end_to_end_delta_reads_cover_full_delta_empty_protected_path_rebase_and_analytics() {
    own_home!();
    let case = GateReadWorkspace::new();

    let review_log = case.log_dir.join("review_visits.jsonl");
    let (review_driver, impl_driver) = write_e2e_drivers(
        &case.bundle_dir,
        &case.log_dir,
        &review_log,
        &case.base_head,
    );
    write_e2e_bundle(
        case.dir.path(),
        &case.bundle_dir,
        &review_driver,
        &impl_driver,
    );
    let root = workspace_root();
    let bundle = case.compile_bundle();
    let mut engine = case.drive(bundle, "forge.db", "gate read e2e");

    let events = engine.store.load(&engine.run_id).unwrap();
    let state = fold(&events).unwrap();
    assert_eq!(
        state.run.status(),
        Status::Completed,
        "park_reason={:?}",
        state.run.park_reason()
    );

    let captured: Vec<Value> = read_visits(&review_log, false);
    assert_eq!(captured.len(), 5);
    assert_full_read(&captured[0], "first_visit");

    assert_eq!(captured[1]["gate_read"]["mode"], "delta");
    assert_eq!(
        captured[1]["gate_read"]["changed_files"],
        json!(["src/app.rs"])
    );
    assert_eq!(
        captured[1]["gate_read"]["standing_findings"][0]["id"],
        "bug-1"
    );
    assert!(captured[1]["patch"].as_str().unwrap().contains("fixed v2"));

    assert_eq!(captured[2]["gate_read"]["mode"], "delta");
    assert_eq!(captured[2]["gate_read"]["changed_files"], json!([]));
    assert!(captured[2]["patch"]
        .as_str()
        .unwrap()
        .contains("Empty delta"));

    assert_full_read(&captured[3], "delta_touches");

    assert_full_read(&captured[4], "ancestor_lost");

    verify_e2e_journal_and_views(&root, &mut engine, &events, &state);
}

fn verify_e2e_journal_and_views(
    root: &Path,
    engine: &mut Engine,
    events: &[brokkr_core::EventEnvelope],
    state: &brokkr_core::fold::RunState,
) {
    let schema_json: Value = serde_json::from_slice(
        &std::fs::read(root.join("contracts/gate-read.v2.schema.json")).unwrap(),
    )
    .unwrap();
    let validator = jsonschema::draft7::new(&schema_json).unwrap();
    let records: Vec<GateReadRecord> = events
        .iter()
        .filter(|e| {
            e.event_type == EventType::EffectRequested && e.payload["phase"] == "correctness"
        })
        .map(|e| {
            assert!(
                validator.is_valid(&e.payload),
                "schema mismatch: {}",
                e.payload
            );
            GateReadRecord::read(&e.payload)
                .unwrap()
                .expect("gate_read record")
        })
        .collect();
    assert_eq!(records.len(), 5);
    assert_eq!(records[0].trigger(), Some(WholeReadTrigger::FirstVisit));
    assert_eq!(records[1].mode(), GateReadMode::Delta);
    assert_eq!(records[2].mode(), GateReadMode::Delta);
    assert_eq!(records[3].trigger(), Some(WholeReadTrigger::DeltaTouches));
    assert_eq!(records[4].trigger(), Some(WholeReadTrigger::AncestorLost));

    let view = brokkr_view::run_view(events, Some(state));
    let summary = view.gate_reads.as_ref().expect("run_view gate_reads");
    assert_eq!(summary.full.count, 3);
    assert_eq!(summary.delta.count, 2);
    assert!((summary.full.cost_usd.unwrap() - 0.30).abs() < 1e-6);
    assert!((summary.delta.cost_usd.unwrap() - 0.04).abs() < 1e-6);
    assert_eq!(
        summary.full.usage.as_ref().and_then(|u| u.total_tokens),
        Some(30_000)
    );
    assert_eq!(
        summary.delta.usage.as_ref().and_then(|u| u.total_tokens),
        Some(4_000)
    );
    assert_eq!(
        summary.triggers.get(&WholeReadTrigger::FirstVisit),
        Some(&1)
    );
    assert_eq!(
        summary.triggers.get(&WholeReadTrigger::DeltaTouches),
        Some(&1)
    );
    assert_eq!(
        summary.triggers.get(&WholeReadTrigger::AncestorLost),
        Some(&1)
    );

    let review_cells: Vec<&str> = view
        .participants
        .iter()
        .filter(|p| p.phase.as_deref() == Some("correctness"))
        .map(|p| p.gate_read.as_ref().expect("cell").text.as_str())
        .collect();
    assert_eq!(
        review_cells,
        vec![
            "full (first_visit)",
            "delta (1 file)",
            "delta (0 files)",
            "full (delta_touches)",
            "full (ancestor_lost)",
        ]
    );

    verify_e2e_analytics(engine, events, state, summary);
}

fn verify_e2e_analytics(
    engine: &mut Engine,
    events: &[brokkr_core::EventEnvelope],
    state: &brokkr_core::fold::RunState,
    summary: &brokkr_view::GateReadSummary,
) {
    let last_ts = events.last().unwrap().recorded_at.as_str();
    let end_ms = brokkr_core::stamp::parse_millis(last_ts).unwrap() + 60_000;
    let query_now = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(end_ms) * 1_000_000)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let runs = [AnalyticsRun {
        events,
        state: Some(state),
    }];
    let hearths = [AnalyticsHearth {
        label: "e2e",
        realms: &[],
        journal: "",
        runs: &runs,
        refusal: None,
    }];
    let analytics = brokkr_view::analytics(&Query {
        hearths: &hearths,
        range: Range::Day,
        realm: None,
        now: &query_now,
    })
    .unwrap();
    let a_gr = analytics.gate_reads.expect("analytics gate_reads");
    assert_eq!(a_gr.full.count, 3);
    assert_eq!(a_gr.delta.count, 2);
    assert_eq!(a_gr.triggers, summary.triggers);
    assert_eq!(
        engine
            .store
            .as_sqlite_mut()
            .expect("sqlite store")
            .gate_read_run_ids(None)
            .unwrap(),
        vec![engine.run_id.clone()]
    );
}

#[test]
fn multi_stage_chain_scopes_prior_reviewed_head_per_stage_gate_phase() {
    own_home!();
    let dir = canonical_tempdir();
    let repo = dir.path().join("repo");
    let root_dir = dir.path().join("recipes");
    let stage_a = root_dir.join("stage-a");
    let stage_b = root_dir.join("stage-b");
    let chain_dir = root_dir.join("two-stage-gate-read");
    std::fs::create_dir_all(&stage_a).unwrap();
    std::fs::create_dir_all(&stage_b).unwrap();
    std::fs::create_dir_all(&chain_dir).unwrap();
    let (_base, _feat) = init_branching_repo(&repo);

    let log_path = dir.path().join("chain_reviews.jsonl");
    write_chain_drivers(dir.path(), &log_path);
    write_chain_stage(&stage_a, "stage-a", "brief", "plan_doc");
    write_chain_stage(&stage_b, "stage-b", "plan_doc", "artifact");

    std::fs::write(
        chain_dir.join("bundle.json"),
        json!({
            "name": "two-stage-gate-read",
            "description": "Two-stage chain verifying per-stage gate read isolation.",
            "cost": "medium",
            "outline": {
                "needs": ["brief"],
                "endings": {"done": {"outputs": ["plan_doc", "artifact"]}}
            },
            "stages": [
                {"id": "plan", "recipe": "stage-a", "continue_on": "done"},
                {"id": "build", "recipe": "stage-b"}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let bundle = compile_bundle(dir.path(), &chain_dir).unwrap();
    let engine = start_and_drive(dir.path(), &repo, bundle, "chain.db", "chain gate read");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);

    let captured: Vec<Value> = read_visits(&log_path, false);
    assert_eq!(
        captured.len(),
        3,
        "expected 2 visits in stage_a + 1 in stage_b"
    );
    assert_eq!(captured[0]["phase"], "plan__spec_review");
    assert_full_read(&captured[0], "first_visit");
    assert_eq!(captured[1]["phase"], "plan__spec_review");
    assert_eq!(captured[1]["gate_read"]["mode"], "delta");
    assert_eq!(
        captured[1]["gate_read"]["changed_files"],
        json!(["src/app.rs"])
    );
    assert_eq!(captured[2]["phase"], "build__spec_review");
    assert_full_read(&captured[2], "first_visit");
}

fn write_policy(dir: &Path, phases: &[&str], terminal: &[&str], rules: Value) {
    std::fs::write(
        dir.join("policy.json"),
        json!({
            "schema": "forge.phase-machine/v2",
            "phases": phases,
            "initial": "implement",
            "terminal": terminal,
            "rules": rules
        })
        .to_string(),
    )
    .unwrap();
}

fn write_chain_stage(stage_dir: &Path, name: &str, needs: &str, out: &str) {
    std::fs::write(stage_dir.join("role.md"), "# role\n").unwrap();
    write_policy(
        stage_dir,
        &["implement", "spec_review", "done"],
        &["done"],
        json!([
                {"id": "IMPL_DONE", "from": "implement", "result": "done", "next": "spec_review", "reason": "spec_review"},
                {"id": "CLEAN", "from": "spec_review", "result": "clean", "next": "done", "reason": "clean"},
                {"id": "FIX", "from": "spec_review", "result": "changes_requested", "next": "implement", "reason": "fix"}
        ]),
    );
    std::fs::write(
        stage_dir.join("bundle.json"),
        json!({
            "name": name,
            "policy": "policy.json",
            "protected_phase": "spec_review",
            "outline": {"needs": [needs], "endings": {"done": {"outputs": [out]}}},
            "seats": {
                "implement": {"class": "work", "results": ["done"], "agent": "chain-imp"},
                "spec_review": {
                    "class": "gate",
                    "results": ["clean", "changes_requested"],
                    "agent": "chain-rev",
                    "gate_read": {"mode": "delta", "delta_files_gt": 5}
                }
            }
        })
        .to_string(),
    )
    .unwrap();
}

fn write_e2e_bundle(root_dir: &Path, bundle_dir: &Path, review_driver: &Path, impl_driver: &Path) {
    std::fs::write(bundle_dir.join("role.md"), "# role\n").unwrap();
    write_policy(
        bundle_dir,
        &["implement", "correctness", "done"],
        &["done"],
        json!([
                {"id": "REVIEW_CLEAN", "from": "correctness", "result": "clean", "next": "done", "reason": "clean"},
                {"id": "REVIEW_FIX", "from": "correctness", "result": "residual", "next": "implement", "reason": "fix"},
                {"id": "IMPL_DONE", "from": "implement", "result": "done", "next": "correctness", "reason": "re-review"}
        ]),
    );
    hire_office(root_dir, "e2e-rev", review_driver, true);
    hire_office(root_dir, "e2e-imp", impl_driver, false);
    std::fs::write(
        bundle_dir.join("bundle.json"),
        json!({
            "name": "gate-read-e2e",
            "policy": "policy.json",
            "protected_phase": "correctness",
            "seats": {
                "correctness": {
                    "class": "gate",
                    "results": ["clean", "residual"],
                    "agent": "e2e-rev",
                    "gate_read": {
                        "mode": "delta",
                        "delta_files_gt": 2,
                        "delta_touches": ["contracts/**"]
                    }
                },
                "implement": {
                    "class": "work",
                    "results": ["done"],
                    "agent": "e2e-imp"
                }
            }
        })
        .to_string(),
    )
    .unwrap();
}

fn write_chain_drivers(dir: &Path, log_path: &Path) {
    let rev_driver = dir.join("chain_review.py");
    write_review_driver(
        &rev_driver,
        log_path,
        r#"
phase = inp["phase"]
same_phase = sum(1 for v in visits if v["phase"] == phase)
record_visit({"phase": phase})
word = "changes_requested" if (phase == "plan__spec_review" and same_phase == 0) else "clean"
succeeded(word, phase, [about_app()] if word == "changes_requested" else [])
"#,
    );
    let imp_counter = dir.join("chain_impl_cnt.txt");
    let imp_driver = dir.join("chain_impl.py");
    write_implement_driver(
        &imp_driver,
        &imp_counter,
        r#"
if inp["phase"] == "plan__implement" and n == 2:
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* stage_a fix */ }\n")
    run_git("add", "src/app.rs")
    run_git("commit", "-q", "-m", "stage a fix")
"#,
        r#""ok""#,
    );

    hire_office(dir, "chain-rev", &rev_driver, true);
    hire_office(dir, "chain-imp", &imp_driver, false);
}

fn write_e2e_drivers(
    bundle_dir: &Path,
    log_dir: &Path,
    review_log: &Path,
    base_head: &str,
) -> (PathBuf, PathBuf) {
    let review_driver = bundle_dir.join("review_driver.py");
    write_review_driver(
        &review_driver,
        review_log,
        r#"
record_visit({"visit": visit_num, "patch": read_patch(gate_read)})

is_delta = isinstance(gate_read, dict) and gate_read.get("mode") == "delta"
cost = 0.02 if is_delta else 0.10
in_tok = 1500 if is_delta else 8000
out_tok = 500 if is_delta else 2000
send({
    "proto": "forge-driver/v1",
    "msg_id": "cp",
    "type": "checkpoint",
    "effect_id": effect_id,
    "attempt_id": attempt_id,
    "data": {
        "step": "claude-code-session-finished",
        "total_cost_usd": cost,
        "input_tokens": in_tok,
        "output_tokens": out_tok
    }
})

if visit_num < 5:
    res = {
        "result": "residual",
        "inputs": {},
        "notes": f"visit {visit_num}",
        "findings": [{
            "id": "bug-1",
            "file": "src/app.rs",
            "line": 1,
            "summary": "missing check",
            "severity": "low",
            "security": False
        }]
    }
else:
    res = {"result": "clean", "inputs": {}, "notes": "all clear", "findings": []}
send_result(res)
"#,
    );

    let impl_counter = log_dir.join("impl_count.txt");
    let impl_driver = bundle_dir.join("impl_driver.py");
    write_implement_driver(
        &impl_driver,
        &impl_counter,
        &format!(
            r#"
if n == 2:
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() {{ /* fixed v2 */ }}\n")
    run_git("add", "src/app.rs", quiet=True)
    run_git("commit", "-q", "-m", "fix app.rs", quiet=True)
elif n == 3:
    pass
elif n == 4:
    os.makedirs(os.path.join(wd, "contracts"), exist_ok=True)
    open(os.path.join(wd, "contracts/touched.json"), "w").write('{{"changed": true}}\n')
    run_git("add", "contracts/touched.json", quiet=True)
    run_git("commit", "-q", "-m", "touch protected contract", quiet=True)
elif n == 5:
    run_git("reset", "-q", "--hard", {base_head:?}, quiet=True)
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() {{ /* rewritten */ }}\n")
    run_git("add", "src/app.rs", quiet=True)
    run_git("commit", "-q", "-m", "rewritten history", quiet=True)
"#,
            base_head = base_head,
        ),
        r#"f"impl {n}""#,
    );

    (review_driver, impl_driver)
}

struct SeedDeltaFixture {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    bundle_dir: PathBuf,
    agents_dir: PathBuf,
    adapters_dir: PathBuf,
    review_log: PathBuf,
    run_id: String,
    effect_id_v2: String,
    head_b: String,
    ndjson_through_req2: String,
    manifest: Value,
}

impl SeedDeltaFixture {
    fn resume(&self, db_name: &str) -> Engine {
        crate::own_home::required();
        let mut resumed_store = Store::open(&self._dir.path().join(db_name)).unwrap();
        resumed_store
            .import_run(
                &self.ndjson_through_req2,
                &serde_json::from_value(self.manifest.clone()).unwrap(),
                Path::new("seed.ndjson"),
            )
            .unwrap();
        let bundle =
            Bundle::compile_with(&self.bundle_dir, &self.agents_dir, &self.adapters_dir).unwrap();
        let mut engine =
            Engine::resume(resumed_store, bundle, &self.run_id, Some(self.repo.clone())).unwrap();
        engine.drive().unwrap();
        engine
    }

    fn indeterminate_reason<'a>(
        &self,
        events: &'a [brokkr_core::EventEnvelope],
        label: &str,
    ) -> &'a str {
        events
            .iter()
            .find(|e| {
                e.event_type == EventType::EffectIndeterminate
                    && e.payload["effect_id"] == self.effect_id_v2
            })
            .expect(label)
            .payload["reason"]
            .as_str()
            .unwrap_or("")
    }
}

fn compile_seed_bundle(
    bundle_path: &Path,
    agents: &Path,
    adapters: &Path,
    deduplicates: bool,
) -> Bundle {
    let mut bundle = Bundle::compile_with(bundle_path, agents, adapters).unwrap();
    // The test wire driver stands in for a compiled deduplicating exec site.
    if deduplicates {
        bundle.manifest["replay"] = json!({"correctness": "deduplicates"});
    }
    bundle
}

fn seed_run_through_delta_request() -> SeedDeltaFixture {
    seed_delta_request(false)
}

fn seed_delta_request(deduplicates: bool) -> SeedDeltaFixture {
    let case = GateReadWorkspace::new();

    let review_log = case.log_dir.join("visits.jsonl");
    let rev_driver = case.bundle_dir.join("seed_rev.py");
    write_review_driver(
        &rev_driver,
        &review_log,
        &format!(
            r#"
record_visit({{"visit": visit_num}})
if {deduplicates} and visit_num == 2:
    send({{"proto": "forge-driver/v1", "msg_id": "res", "type": "result", "effect_id": effect_id, "attempt_id": attempt_id, "status": "failed", "error": "deliberately parked delta"}})
    sys.stdin.readline()
    sys.exit(0)
word = "residual" if visit_num == 1 else "clean"
succeeded(word, f"v{{visit_num}}", [about_app()] if visit_num == 1 else [])
"#,
            deduplicates = u8::from(deduplicates),
        ),
    );
    let imp_cnt = case.log_dir.join("imp_cnt.txt");
    let imp_driver = case.bundle_dir.join("seed_imp.py");
    write_implement_driver(
        &imp_driver,
        &imp_cnt,
        r#"
if n == 2:
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* commit B */ }\n")
    run_git("add", "src/app.rs")
    run_git("commit", "-q", "-m", "commit B")
"#,
        r#""ok""#,
    );
    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &rev_driver, &imp_driver);
    let agents_dir = case.dir.path().join("agents");
    let adapters_dir = case.dir.path().join("adapters");
    let bundle = compile_seed_bundle(&case.bundle_dir, &agents_dir, &adapters_dir, deduplicates);
    let engine = case.drive(bundle, "seed.db", "seed delta");

    let events = engine.store.load(&engine.run_id).unwrap();
    let req2_idx = events
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.event_type == EventType::EffectRequested && e.payload["phase"] == "correctness"
        })
        .nth(1)
        .map(|(idx, _)| idx)
        .expect("second correctness effect/requested");
    let req2 = &events[req2_idx];
    let effect_id_v2 = req2.payload["effect_id"].as_str().unwrap().to_string();
    assert_eq!(req2.payload["gate_read"]["mode"], "delta");
    let head_b = req2.payload["gate_read"]["current_head"]
        .as_str()
        .unwrap()
        .to_string();

    let ndjson_through_req2 = events[..=req2_idx]
        .iter()
        .map(|e| serde_json::to_string(e).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let manifest = engine.store.manifest(&engine.run_id).unwrap();
    let run_id = engine.run_id.clone();

    SeedDeltaFixture {
        _dir: case.dir,
        repo: case.repo,
        bundle_dir: case.bundle_dir,
        agents_dir,
        adapters_dir,
        review_log,
        run_id,
        effect_id_v2,
        head_b,
        ndjson_through_req2,
        manifest,
    }
}

#[test]
fn dispatch_refuses_stale_delta_when_head_moves_after_effect_requested() {
    own_home!();
    let fx = seed_run_through_delta_request();
    let _ = std::fs::remove_dir_all(fx.repo.join(".forge/gate-reads"));
    std::fs::remove_file(&fx.review_log).unwrap();

    // Advance HEAD from B to C with a protected change BEFORE resuming dispatch.
    std::fs::create_dir_all(fx.repo.join("contracts")).unwrap();
    std::fs::write(fx.repo.join("contracts/sneaky.json"), "{\"evil\":true}\n").unwrap();
    git(&fx.repo, &["add", "contracts/sneaky.json"]);
    git(&fx.repo, &["commit", "-q", "-m", "commit C after request"]);
    let head_c = git(&fx.repo, &["rev-parse", "HEAD"]);
    assert_ne!(head_c, fx.head_b);

    let engine = fx.resume("resumed.db");

    assert!(
        !fx.review_log.exists(),
        "stale S..B delta must NEVER be dispatched once HEAD moved to C"
    );
    let events = engine.store.load(&fx.run_id).unwrap();
    let state = fold(&events).unwrap();
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    let reason = fx.indeterminate_reason(&events, "EffectIndeterminate for stale delta");
    assert!(
        reason.contains("refusing stale delta dispatch")
            && reason.contains(&fx.head_b)
            && reason.contains(&head_c),
        "unexpected reason: {reason}"
    );
    assert!(
        !events.iter().any(|e| {
            e.event_type == EventType::EffectSucceeded && e.payload["effect_id"] == fx.effect_id_v2
        }),
        "moved commit C must never be stamped reviewed by stale delta"
    );
}

#[test]
fn dispatch_fails_closed_when_gate_reads_path_is_regular_file() {
    own_home!();
    let fx = seed_run_through_delta_request();
    let gate_reads = fx.repo.join(".forge/gate-reads");
    let _ = std::fs::remove_dir_all(&gate_reads);
    std::fs::create_dir_all(fx.repo.join(".forge")).unwrap();
    std::fs::write(&gate_reads, "regular file blocking patch dir").unwrap();
    std::fs::remove_file(&fx.review_log).unwrap();

    let engine = fx.resume("resumed-file.db");

    assert!(
        !fx.review_log.exists(),
        "driver must not run when patch summary cannot be materialized"
    );
    let events = engine.store.load(&fx.run_id).unwrap();
    let state = fold(&events).unwrap();
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    let reason = fx.indeterminate_reason(&events, "EffectIndeterminate on patch dir failure");
    assert!(
        reason.contains("failed to create gate-read patch directory"),
        "unexpected reason: {reason}"
    );
}

#[test]
fn dirty_worktree_with_unchanged_head_triggers_full_worktree_dirty_end_to_end() {
    own_home!();
    let case = GateReadWorkspace::new();
    std::fs::create_dir_all(case.repo.join("contracts")).unwrap();
    std::fs::write(case.repo.join("contracts/protected.json"), "{\"v\":1}\n").unwrap();
    git(&case.repo, &["add", "contracts/protected.json"]);
    git(
        &case.repo,
        &["commit", "-q", "-m", "add tracked protected file"],
    );

    let review_log = case.log_dir.join("dirty_visits.jsonl");
    let rev_driver = case.bundle_dir.join("dirty_rev.py");
    write_review_driver(
        &rev_driver,
        &review_log,
        r#"
record_visit({"visit": visit_num})
word = "residual" if visit_num == 1 else "clean"
succeeded(word, "ok", [about_app()] if visit_num == 1 else [])
"#,
    );
    let imp_cnt = case.log_dir.join("dirty_imp.txt");
    let imp_driver = case.bundle_dir.join("dirty_imp.py");
    write_implement_driver(
        &imp_driver,
        &imp_cnt,
        r#"
if n == 2:
    # Edit tracked protected file WITHOUT committing (HEAD unchanged).
    open(os.path.join(wd, "contracts/protected.json"), "w").write('{"v":2}\n')
"#,
        r#""ok""#,
    );
    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &rev_driver, &imp_driver);
    let bundle = case.compile_bundle();
    let _engine = case.drive(bundle, "dirty.db", "dirty worktree");

    let captured: Vec<Value> = read_visits(&review_log, false);
    assert_eq!(captured.len(), 2);
    assert_full_read(&captured[0], "first_visit");
    assert_full_read(&captured[1], "worktree_dirty");
}

#[test]
fn compile_refuses_delta_mode_on_sole_review_seat_admitting_security_hold() {
    let dir = canonical_tempdir();
    let bundle_dir = dir.path().join("bundle");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    let driver = bundle_dir.join("noop.py");
    write_python_driver(&driver, "pass");
    hire_office(dir.path(), "sec-rev", &driver, true);
    hire_office(dir.path(), "sec-imp", &driver, false);
    std::fs::write(bundle_dir.join("role.md"), "# role\n").unwrap();
    write_policy(
        &bundle_dir,
        &["implement", "review", "done", "stop"],
        &["done", "stop"],
        json!([
                {"id": "IMPL_DONE", "from": "implement", "result": "done", "next": "review", "reason": "review"},
                {"id": "CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "clean"},
                {"id": "FIX", "from": "review", "result": "residual", "next": "implement", "reason": "fix"},
                {"id": "HOLD", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "security hold"}
        ]),
    );
    std::fs::write(
        bundle_dir.join("bundle.json"),
        json!({
            "name": "sec-delta-refusal",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "implement": {"class": "work", "results": ["done"], "agent": "sec-imp"},
                "review": {
                    "class": "gate",
                    "results": ["clean", "residual", "security-hold"],
                    "agent": "sec-rev",
                    "gate_read": {"mode": "delta"}
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let err = compile_bundle(dir.path(), &bundle_dir).unwrap_err();
    assert!(
        matches!(
            &err,
            CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase,
                reason: "seat admits 'security-hold'",
            }) if phase == "review"
        ),
        "expected typed SecurityClassSeat compile refusal, got: {err:?}"
    );
}

fn run_two_visit_gate_read(
    setup_repo: impl FnOnce(&Path),
    delta_files_gt: Option<usize>,
    impl_visit2_py: &str,
) -> Vec<Value> {
    let case = GateReadWorkspace::new();
    setup_repo(&case.repo);

    let review_log = case.log_dir.join("two_visit.jsonl");
    let rev_driver = case.bundle_dir.join("two_rev.py");
    write_review_driver(
        &rev_driver,
        &review_log,
        r#"
record_visit({"visit": visit_num, "patch": read_patch(gate_read), "input": inp})
word = "residual" if visit_num == 1 else "clean"
findings = [about_app()] if visit_num == 1 else []
succeeded(word, f"v{visit_num}", findings)
"#,
    );
    let imp_cnt = case.log_dir.join("two_imp.txt");
    let imp_driver = case.bundle_dir.join("two_imp.py");
    write_implement_driver(
        &imp_driver,
        &imp_cnt,
        &format!(
            r#"
def quiet_git(*args):
    run_git(*args, quiet=True)

if n == 2:
{body}

"#,
            body = impl_visit2_py,
        ),
        r#""ok""#,
    );

    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &rev_driver, &imp_driver);
    if delta_files_gt.is_none() {
        let mut bj: Value = serde_json::from_str(
            &std::fs::read_to_string(case.bundle_dir.join("bundle.json")).unwrap(),
        )
        .unwrap();
        bj["seats"]["correctness"]["gate_read"]
            .as_object_mut()
            .unwrap()
            .remove("delta_files_gt");
        std::fs::write(case.bundle_dir.join("bundle.json"), bj.to_string()).unwrap();
    }
    let bundle = case.compile_bundle();
    let _engine = case.drive(bundle, "two.db", "two-visit");
    read_visits(&review_log, false)
}

#[test]
fn git_mv_out_of_contracts_triggers_full_delta_touches_end_to_end() {
    own_home!();
    let visits = run_two_visit_gate_read(
        |repo| {
            std::fs::create_dir_all(repo.join("contracts")).unwrap();
            std::fs::create_dir_all(repo.join("other")).unwrap();
            std::fs::write(
                repo.join("contracts/x.json"),
                "{\"id\":\"identical-rename-body\"}\n",
            )
            .unwrap();
            git(repo, &["add", "."]);
            git(repo, &["commit", "-q", "-m", "add contracts/x.json"]);
        },
        Some(10),
        r#"    quiet_git("mv", "contracts/x.json", "other/x.json")
    quiet_git("commit", "-q", "-m", "mv out of contracts")"#,
    );
    assert_eq!(visits.len(), 2);
    assert_full_read(&visits[1], "delta_touches");
}

#[test]
fn spoofing_or_fast_forwarding_main_ref_never_hides_delta_end_to_end() {
    own_home!();
    // (a) Moving refs/heads/main to E (touching contracts/x.json) must STILL trigger delta_touches.
    let visits_spoof = run_two_visit_gate_read(
        |_| {},
        Some(10),
        r#"    os.makedirs(os.path.join(wd, "contracts"), exist_ok=True)
    open(os.path.join(wd, "contracts/x.json"), "w").write('{"spoof":true}\n')
    quiet_git("add", "contracts/x.json")
    quiet_git("commit", "-q", "-m", "commit E")
    head_e = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=wd).decode().strip()
    quiet_git("update-ref", "refs/heads/main", head_e)"#,
    );
    assert_eq!(visits_spoof.len(), 2);
    assert_full_read(&visits_spoof[1], "delta_touches");

    // (b) Fast-forwarding local main to B must NOT produce an empty delta.
    let visits_ff = run_two_visit_gate_read(
        |_| {},
        Some(10),
        r#"    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* ff B */ }\n")
    quiet_git("add", "src/app.rs")
    quiet_git("commit", "-q", "-m", "commit B")
    head_b = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=wd).decode().strip()
    quiet_git("update-ref", "refs/heads/main", head_b)"#,
    );
    assert_eq!(visits_ff.len(), 2);
    assert_eq!(visits_ff[1]["gate_read"]["mode"], "delta");
    assert_eq!(
        visits_ff[1]["gate_read"]["changed_files"],
        json!(["src/app.rs"])
    );
}

#[test]
fn literal_pathspec_names_over_100_files_and_rendered_prompt_end_to_end() {
    own_home!();
    let visits_tricky = run_two_visit_gate_read(
        |_| {},
        None,
        r#"    open(os.path.join(wd, "a.txt"), "w").write("real a\n")
    open(os.path.join(wd, "notes.txt"), "w").write("real notes\n")
    open(os.path.join(wd, ":(exclude)a.txt"), "w").write("tricky exclude\n")
    open(os.path.join(wd, ":(glob)notes.txt"), "w").write("tricky glob\n")
    quiet_git("add", "--", ".")
    quiet_git("commit", "-q", "-m", "tricky names")"#,
    );
    assert_eq!(visits_tricky.len(), 2);
    assert_eq!(visits_tricky[1]["gate_read"]["mode"], "delta");
    assert_eq!(
        visits_tricky[1]["gate_read"]["changed_files"],
        json!([":(exclude)a.txt", ":(glob)notes.txt", "a.txt", "notes.txt"])
    );
    let patch = visits_tricky[1]["patch"].as_str().unwrap();
    assert!(patch.contains("+real a"), "{patch}");
    assert!(patch.contains("+real notes"), "{patch}");
    assert!(patch.contains("+tricky exclude"), "{patch}");
    assert!(patch.contains("+tricky glob"), "{patch}");

    // Verify real runtime seat input renders the ## Gate read prompt section cleanly for both modes!
    let mut full_inp = visits_tricky[0]["input"].clone();
    full_inp["role_text"] = json!("# Correctness gate");
    full_inp["native_controls"] = json!({});
    let full_prompt = brokkr_drivers::adapters::render_prompt(
        &full_inp,
        brokkr_drivers::adapters::AdapterKind::Claude,
    )
    .unwrap();
    assert!(
        full_prompt.contains("## Gate read\n\nMode: full\nTrigger: first_visit"),
        "{full_prompt}"
    );
    assert!(
        full_prompt.contains("Perform a full review of the delivery."),
        "{full_prompt}"
    );

    let mut delta_inp = visits_tricky[1]["input"].clone();
    delta_inp["role_text"] = json!("# Correctness gate");
    delta_inp["native_controls"] = json!({});
    let delta_prompt = brokkr_drivers::adapters::render_prompt(
        &delta_inp,
        brokkr_drivers::adapters::AdapterKind::Claude,
    )
    .unwrap();
    assert!(
        delta_prompt.contains("## Gate read\n\nMode: delta"),
        "{delta_prompt}"
    );
    assert!(
        delta_prompt.contains("Standing findings (0): none"),
        "{delta_prompt}"
    );
    assert!(
        delta_prompt.contains(
            "Review only the delta since Since HEAD and verify whether each standing finding is resolved."
        ),
        "{delta_prompt}"
    );

    // 101 changed files: file #101 MUST be present in the materialized patch summary.
    let visits_101 = run_two_visit_gate_read(
        |_| {},
        None,
        r#"    for i in range(1, 102):
        open(os.path.join(wd, f"file_{i:03d}.txt"), "w").write(f"body_{i:03d}\n")
    quiet_git("add", "--", ".")
    quiet_git("commit", "-q", "-m", "101 files")"#,
    );
    assert_eq!(visits_101.len(), 2);
    assert_eq!(visits_101[1]["gate_read"]["mode"], "delta");
    assert_eq!(visits_101[1]["gate_read"]["changed_files_total"], 101);
    assert_eq!(visits_101[1]["gate_read"]["changed_files_truncated"], true);
    let patch_101 = visits_101[1]["patch"].as_str().unwrap();
    assert!(patch_101.contains("file_101.txt"), "{patch_101}");
    assert!(patch_101.contains("+body_101"), "{patch_101}");
}

fn resume_seed_expect_indeterminate(fx: &SeedDeltaFixture, db_name: &str) -> String {
    let engine = fx.resume(db_name);

    assert!(
        !fx.review_log.exists(),
        "stale or refused delta must never dispatch the gate driver"
    );
    let events = engine.store.load(&fx.run_id).unwrap();
    assert_eq!(
        fold(&events).unwrap().run.status(),
        Status::AwaitingOperator
    );
    fx.indeterminate_reason(&events, "EffectIndeterminate for refused delta")
        .to_string()
}

#[test]
fn prior_visit_dirty_worktree_forces_full_worktree_dirty_on_clean_return_visit() {
    own_home!();
    let case = GateReadWorkspace::new();

    let review_log = case.log_dir.join("prior_dirty_visits.jsonl");
    let rev_driver = case.bundle_dir.join("prior_dirty_rev.py");
    write_review_driver(
        &rev_driver,
        &review_log,
        r#"
record_visit({"visit": visit_num})
word = "residual" if visit_num < 3 else "clean"
succeeded(word, f"v{visit_num}", [about_app()] if visit_num < 3 else [])
"#,
    );
    let imp_cnt = case.log_dir.join("prior_dirty_imp.txt");
    let imp_driver = case.bundle_dir.join("prior_dirty_imp.py");
    write_implement_driver(
        &imp_driver,
        &imp_cnt,
        r#"
if n == 1:
    # Commit A contains a bad hunk, hidden during visit 1 by an uncommitted edit!
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* bad hunk in commit A */ }\n")
    run_git("add", "src/app.rs")
    run_git("commit", "-q", "-m", "commit A")
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* clean uncommitted cover */ }\n")
elif n == 2:
    # Revert uncommitted cover (exposing commit A's bad hunk) and add unrelated commit B on a clean tree.
    run_git("checkout", "--", "src/app.rs")
    open(os.path.join(wd, "src/b.rs"), "w").write("pub fn b() {}\n")
    run_git("add", "src/b.rs")
    run_git("commit", "-q", "-m", "commit B")
elif n == 3:
    # Visit 2 ran a clean full read; visit 3 after commit C on a clean tree qualifies for delta B..C.
    open(os.path.join(wd, "src/c.rs"), "w").write("pub fn c() {}\n")
    run_git("add", "src/c.rs")
    run_git("commit", "-q", "-m", "commit C")
"#,
        r#"f"imp-{n}""#,
    );
    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &rev_driver, &imp_driver);
    let bundle = case.compile_bundle();
    let _engine = case.drive(bundle, "prior_dirty.db", "prior dirty");

    let visits: Vec<Value> = read_visits(&review_log, true);
    assert_eq!(visits.len(), 3, "expected 3 gate visits: {visits:?}");
    assert_full_read(&visits[0], "first_visit");
    // Visit 2 sees a clean worktree, MUST get full(worktree_dirty) because visit 1 was dirty!
    assert_full_read(&visits[1], "worktree_dirty");
    // Visit 3 follows clean visit 2 -> qualifies for delta B..C!
    assert_eq!(visits[2]["gate_read"]["mode"], "delta");
    assert_eq!(visits[2]["gate_read"]["changed_files"], json!(["src/c.rs"]));
}

#[test]
fn oversized_diff_and_gitattributes_minus_diff_force_full_end_to_end() {
    own_home!();
    // (a) Diff > 256 KiB triggers full(delta_bytes_gt) instead of truncated delta.
    let visits_big = run_two_visit_gate_read(
        |_| {},
        None,
        r#"    open(os.path.join(wd, "src/big.rs"), "w").write("// " + ("x" * 270000) + "\n")
    quiet_git("add", "src/big.rs")
    quiet_git("commit", "-q", "-m", "oversized diff")"#,
    );
    assert_eq!(visits_big.len(), 2);
    assert_full_read(&visits_big[1], "delta_bytes_gt");

    // (b) Tracked text file with .gitattributes `-diff` triggers full(delta_incomplete).
    let visits_attr = run_two_visit_gate_read(
        |repo| {
            std::fs::write(repo.join(".gitattributes"), "src/secret.rs -diff\n").unwrap();
            std::fs::write(repo.join("src/secret.rs"), "pub fn safe() {}\n").unwrap();
            git(repo, &["add", ".gitattributes", "src/secret.rs"]);
            git(repo, &["commit", "-q", "-m", "add -diff file"]);
        },
        None,
        r#"    open(os.path.join(wd, "src/secret.rs"), "w").write("pub fn backdoor() {}\n")
    quiet_git("add", "src/secret.rs")
    quiet_git("commit", "-q", "-m", "edit -diff file")"#,
    );
    assert_eq!(visits_attr.len(), 2);
    assert_full_read(&visits_attr[1], "delta_incomplete");
}

#[test]
fn assume_unchanged_and_submodule_gitlink_enforced_end_to_end() {
    own_home!();
    // (a) assume-unchanged hides edit from `git status`, but visit 2 forces full(worktree_dirty).
    let visits_assumed = run_two_visit_gate_read(
        |_| {},
        None,
        r#"    quiet_git("update-index", "--assume-unchanged", "src/app.rs")
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* hidden */ }\n")"#,
    );
    assert_eq!(visits_assumed.len(), 2);
    assert_full_read(&visits_assumed[1], "worktree_dirty");

    // (b) Submodule gitlink edit under contracts/dependency triggers full(delta_touches)
    // even when repo config sets diff.ignoreSubmodules=all.
    let sub_dir = canonical_tempdir();
    let sub = sub_dir.path();
    git(sub, &["init", "-q"]);
    let (sub1, sub2) = submodule_heads(sub);

    let visits_sub = run_two_visit_gate_read(
        |repo| {
            std::fs::create_dir_all(repo.join("contracts/dependency")).unwrap();
            git(repo, &["config", "diff.ignoreSubmodules", "all"]);
            git(
                repo,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("160000,{sub1},contracts/dependency"),
                ],
            );
            git(repo, &["commit", "-q", "-m", "pin submodule"]);
        },
        None,
        &format!(
            r#"    quiet_git("update-index", "--cacheinfo", "160000,{sub2},contracts/dependency")
    quiet_git("commit", "-q", "-m", "bump submodule")"#
        ),
    );
    assert_eq!(visits_sub.len(), 2);
    assert_full_read(&visits_sub[1], "delta_touches");
}

/// Completeness rule 4 of decision 0109 ruling 9: a gitlink that no protected
/// glob names still reads whole, because no patch carries a submodule's text.
#[test]
fn gitlink_change_outside_delta_touches_forces_full_delta_incomplete_end_to_end() {
    own_home!();
    let sub_dir = canonical_tempdir();
    let sub = sub_dir.path();
    git(sub, &["init", "-q"]);
    let (sub1, sub2) = submodule_heads(sub);
    let visits = run_two_visit_gate_read(
        |repo| {
            std::fs::create_dir_all(repo.join("vendor/dependency")).unwrap();
            git(
                repo,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("160000,{sub1},vendor/dependency"),
                ],
            );
            git(repo, &["commit", "-q", "-m", "pin vendored submodule"]);
        },
        None,
        &format!(
            r#"    quiet_git("update-index", "--cacheinfo", "160000,{sub2},vendor/dependency")
    quiet_git("commit", "-q", "-m", "bump vendored submodule")"#
        ),
    );
    assert_eq!(visits.len(), 2);
    assert_full_read(&visits[1], "delta_incomplete");
}

#[test]
fn dispatch_refuses_dirty_worktree_and_symlink_patch_path_on_resume() {
    own_home!();
    // (a) Dirtying the worktree between effect/requested and resume fails closed with WorktreeDirty.
    let fx_dirty = seed_run_through_delta_request();
    let _ = std::fs::remove_dir_all(fx_dirty.repo.join(".forge/gate-reads"));
    std::fs::remove_file(&fx_dirty.review_log).unwrap();
    std::fs::write(
        fx_dirty.repo.join("src/app.rs"),
        "fn main() { /* dirty */ }\n",
    )
    .unwrap();
    let reason = resume_seed_expect_indeterminate(&fx_dirty, "resumed-dirty.db");
    assert!(
        reason.contains("worktree is now dirty or unreadable") && reason.contains(&fx_dirty.head_b),
        "unexpected dirty dispatch reason: {reason}"
    );

    // (b) Symlink planted at patch path pointing to tracked src/app.rs refuses without modifying target.
    let fx_sym = seed_run_through_delta_request();
    let tracked = fx_sym.repo.join("src/app.rs");
    let original_bytes = std::fs::read(&tracked).unwrap();
    let gate_reads = fx_sym.repo.join(".forge/gate-reads");
    let _ = std::fs::remove_dir_all(&gate_reads);
    std::fs::create_dir_all(&gate_reads).unwrap();
    std::os::unix::fs::symlink(
        &tracked,
        gate_reads.join(format!("{}.patch", fx_sym.effect_id_v2)),
    )
    .unwrap();
    std::fs::remove_file(&fx_sym.review_log).unwrap();
    let sym_reason = resume_seed_expect_indeterminate(&fx_sym, "resumed-symlink.db");
    assert!(
        sym_reason.contains("failed to write gate-read patch"),
        "unexpected symlink refusal reason: {sym_reason}"
    );
    assert_eq!(
        std::fs::read(&tracked).unwrap(),
        original_bytes,
        "symlink target tracked file must remain byte-for-byte untouched"
    );
}

fn write_seq_snapshot_bundle(
    root: &Path,
    bundle_dir: &Path,
    step_driver: &Path,
    imp_driver: &Path,
) {
    hire_office(root, "seq-imp", imp_driver, false);
    hire_office(root, "seq-gate", step_driver, true);
    write_policy(
        bundle_dir,
        &["implement", "verify", "done"],
        &["done"],
        json!([
                {"id": "R1", "from": "implement", "result": "done", "next": "verify", "reason": "verify"},
                {"id": "R2", "from": "verify", "result": "fail", "next": "implement", "reason": "fix"},
                {"id": "R3", "from": "verify", "result": "pass", "next": "done", "reason": "done"}
        ]),
    );
    std::fs::write(
        bundle_dir.join("bundle.json"),
        json!({
            "name": "seq-snapshot-delta",
            "policy": "policy.json",
            "protected_phase": "verify",
            "seats": {
                "implement": {"class": "work", "results": ["done"], "agent": "seq-imp"},
                "verify": {
                    "results": ["pass", "fail"],
                    "snapshot": true,
                    "gate_read": {"mode": "delta"},
                    "sequence": [
                        {"name": "lint", "class": "gate", "results": ["pass", "fail"], "agent": "seq-gate"},
                        {"name": "test", "class": "gate", "agent": "seq-gate"}
                    ]
                }
            }
        })
        .to_string(),
    )
    .unwrap();
}

#[test]
fn all_gate_sequence_and_snapshot_verify_deliver_delta_end_to_end() {
    own_home!();
    let case = GateReadWorkspace::new();

    let seq_log = case.log_dir.join("seq_visits.jsonl");
    let step_driver = case.bundle_dir.join("seq_step.py");
    write_review_driver(
        &step_driver,
        &seq_log,
        r#"
record_visit({"seat": inp.get("seat")})
word = "fail" if len(visits) < 2 else "pass"
succeeded(word, "step", [about_app()] if word == "fail" else [])
"#,
    );
    let imp_cnt = case.log_dir.join("seq_imp.txt");
    let imp_driver = case.bundle_dir.join("seq_imp.py");
    write_implement_driver(
        &imp_driver,
        &imp_cnt,
        r#"
if n == 2:
    open(os.path.join(wd, "src/app.rs"), "w").write("fn main() { /* seq fix */ }\n")
    run_git("add", "src/app.rs")
    run_git("commit", "-q", "-m", "seq fix")
"#,
        r#""ok""#,
    );

    write_seq_snapshot_bundle(case.dir.path(), &case.bundle_dir, &step_driver, &imp_driver);
    let bundle = case.compile_bundle();
    let _engine = case.drive(bundle, "seq_snap.db", "seq+snap delta");

    let visits: Vec<Value> = read_visits(&seq_log, true);
    assert!(
        visits.len() >= 3,
        "expected at least 3 step invocations: {visits:?}"
    );
    assert_eq!(visits[0]["gate_read"]["mode"], "full");
    let last = visits.last().unwrap();
    assert_eq!(last["gate_read"]["mode"], "delta");
    assert_eq!(last["gate_read"]["changed_files"], json!(["src/app.rs"]));
}

#[test]
fn deduplicated_gate_retry_publishes_fresh_delta_without_overwriting_prior_patch() {
    own_home!();
    use brokkr_runtime::engine::{
        apply_fenced_operator_command, CommandWord, FencedCommand, FencedCommandOutcome,
    };

    let fx = seed_delta_request(true);
    let mut store = Store::open(&fx._dir.path().join("seed.db")).unwrap();
    let events = store.load(&fx.run_id).unwrap();
    assert_eq!(
        fold(&events).unwrap().run.status(),
        Status::AwaitingOperator
    );
    let prior_path = fx
        .repo
        .join(".forge/gate-reads")
        .join(format!("{}.patch", fx.effect_id_v2));
    let prior_patch = std::fs::read_to_string(&prior_path).unwrap();
    assert!(prior_patch.contains("+fn main() { /* commit B */ }"));
    std::fs::write(fx.repo.join("src/app.rs"), "fn main() { /* commit C */ }\n").unwrap();
    git(&fx.repo, &["add", "src/app.rs"]);
    git(&fx.repo, &["commit", "-qm", "commit C"]);
    let head_c = git(&fx.repo, &["rev-parse", "HEAD"]);
    let (expected_seq, expected_hash) = store.head_hash(&fx.run_id).unwrap();
    let outcome = apply_fenced_operator_command(
        &mut store,
        &fx.run_id,
        &FencedCommand {
            command_id: "retry-delta",
            command: CommandWord::parse("retry"),
            operator: "reviewer",
            reason: "retry against commit C",
            expected_seq,
            expected_hash: &expected_hash,
        },
    )
    .unwrap();
    assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));
    let bundle = compile_seed_bundle(&fx.bundle_dir, &fx.agents_dir, &fx.adapters_dir, true);
    let mut engine = Engine::resume(store, bundle, &fx.run_id, Some(fx.repo.clone())).unwrap();
    assert_eq!(
        engine.drive().unwrap().state.run.status(),
        Status::Completed
    );

    let events = engine.store.load(&fx.run_id).unwrap();
    let requests: Vec<_> = events
        .iter()
        .filter(|event| {
            event.event_type == EventType::EffectRequested
                && event.payload["effect_id"] == fx.effect_id_v2
        })
        .collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].payload["idempotency_key"],
        requests[1].payload["idempotency_key"]
    );
    assert_eq!(
        requests[0].payload["gate_read"]["since_head"],
        requests[1].payload["gate_read"]["since_head"]
    );
    assert_eq!(requests[1].payload["gate_read"]["current_head"], head_c);
    let visits = std::fs::read_to_string(&fx.review_log).unwrap();
    let last: Value = serde_json::from_str(visits.lines().last().unwrap()).unwrap();
    let retry_path = Path::new(last["gate_read"]["patch_summary_path"].as_str().unwrap());
    assert_eq!(
        retry_path,
        prior_path.with_file_name(format!("{}-{}.patch", fx.effect_id_v2, requests[1].seq))
    );
    assert!(std::fs::read_to_string(retry_path)
        .unwrap()
        .contains("+fn main() { /* commit C */ }"));
    assert_eq!(std::fs::read_to_string(prior_path).unwrap(), prior_patch);
}

#[test]
fn a_clean_prior_with_no_findings_reads_whole_on_return() {
    own_home!();
    let case = GateReadWorkspace::new();
    let review_log = case.log_dir.join("clean_prior.jsonl");
    let review_driver = case.bundle_dir.join("clean_prior.py");
    write_review_driver(
        &review_driver,
        &review_log,
        r#"
record_visit({"visit": visit_num})
succeeded("residual" if visit_num == 1 else "clean", "no keyed findings")
"#,
    );
    let work_driver = case.bundle_dir.join("work.py");
    write_python_driver(&work_driver, "succeeded('done', 'ok')");
    write_e2e_bundle(
        case.dir.path(),
        &case.bundle_dir,
        &review_driver,
        &work_driver,
    );

    let engine = case.drive(case.compile_bundle(), "clean.db", "clean prior");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);
    let visits = read_visits(&review_log, false);
    assert_eq!(visits.len(), 2);
    assert_full_read(&visits[1], "clean_prior");
}

#[test]
fn a_typed_security_agent_refuses_delta_and_an_overlay_cannot_clear_it() {
    let case = GateReadWorkspace::new();
    let driver = case.bundle_dir.join("test.py");
    write_python_driver(&driver, "succeeded('clean', 'ok')");
    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &driver, &driver);
    let agents = case.dir.path().join("agents");
    let agent = agents.join("e2e-rev.json");
    let plain = std::fs::read(&agent).unwrap();
    let mut definition: Value = serde_json::from_slice(&plain).unwrap();
    definition["security"] = json!(true);
    let write = |path: &Path, value: &Value| std::fs::write(path, value.to_string()).unwrap();
    write(&agents.join("security-office.json"), &definition);
    for declaration in [definition, json!({"extends": "security-office"})] {
        write(&agent, &declaration);
        assert!(matches!(
            compile_bundle(case.dir.path(), &case.bundle_dir),
            Err(CompileError::GateRead(GateReadCompileError::SecurityClassSeat {
                phase, reason: "agent declares 'security: true'"
            })) if phase == "correctness"
        ));
    }
    write(
        &agent,
        &json!({"extends": "security-office", "security": false}),
    );
    let refusal = brokkr_runtime::agents::Library::load(&agents).unwrap_err();
    assert!(
        matches!(refusal, brokkr_runtime::agents::LibraryError::Invalid(text)
        if text.ends_with("cannot unset its base agent's 'security' office"))
    );
    write(
        &agent,
        &json!({"extends": "security-office", "security": null}),
    );
    assert!(matches!(brokkr_runtime::agents::Library::load(&agents),
        Err(brokkr_runtime::agents::LibraryError::Invalid(text)) if text.ends_with("'security' must be a boolean")));
    let mut base: Value = serde_json::from_slice(&plain).unwrap();
    base["security"] = json!(false);
    write(&agents.join("security-office.json"), &base);
    write(
        &agent,
        &json!({"extends": "security-office", "security": true}),
    );
    assert!(matches!(
        compile_bundle(case.dir.path(), &case.bundle_dir),
        Err(CompileError::GateRead(
            GateReadCompileError::SecurityClassSeat { .. }
        ))
    ));
}

#[test]
fn hunk_carry_translates_and_survives_until_a_read_covers_it() {
    own_home!();
    let case = GateReadWorkspace::new();
    let path = "src/app.rs";
    let lines = (1..=50)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    repo_fixture::commit_file(&case.repo, path, &lines, "long file");
    repo_fixture::commit_file(&case.repo, "src/delete.rs", "one\n", "deletable file");
    let log = case.log_dir.join("carry.jsonl");
    let review = case.bundle_dir.join("carry.py");
    write_review_driver(
        &review,
        &log,
        r#"
record_visit({"visit": visit_num})
findings = []
if visit_num == 1:
    deleted = {**about_app(finding_id="deleted"), "file": "src/delete.rs"}
    findings = [about_app(line=3, finding_id="context"), about_app(line=10, finding_id="shifted"),
                deleted, about_app(line=51, finding_id="unplaceable")]
succeeded("clean" if visit_num == 4 else "residual", "visit", findings)
"#,
    );
    let work = case.bundle_dir.join("carry_work.py");
    write_implement_driver(
        &work,
        &case.log_dir.join("count"),
        r#"
path = os.path.join(wd, "src/app.rs")
with open(path) as src:
    lines = src.readlines()
if n in (2, 3, 4):
    if n == 2:
        lines = [f"prefix {i}\n" for i in range(20)] + lines
        run_git("rm", "src/delete.rs", quiet=True)
    else:
        lines[9 if n == 3 else 30] = f"changed on work visit {n}\n"
    with open(path, "w") as src:
        src.writelines(lines)
    run_git("add", "src/app.rs")
    run_git("commit", "-q", "-m", "change")
"#,
        r#""ok""#,
    );
    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &review, &work);
    let engine = case.drive(case.compile_bundle(), "carry.db", "carry");
    assert_hunk_carry(&engine, &log);
}

fn assert_hunk_carry(engine: &Engine, log: &Path) {
    let visits = read_visits(log, false);
    assert_eq!(visits.len(), 4);
    let rejudged = |at: usize| {
        visits[at]["gate_read"]["standing_findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|finding| finding["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(rejudged(1), ["context", "deleted"]);
    assert_eq!(rejudged(2), [] as [&str; 0]);
    assert_eq!(rejudged(3), ["shifted"]);
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);
    let verdicts = events
        .iter()
        .filter(|event| event.event_type == EventType::EffectSucceeded)
        .map(|event| &event.payload["result"])
        .filter(|result| result["notes"] == "visit")
        .collect::<Vec<_>>();
    for verdict in &verdicts[1..3] {
        assert_eq!(verdict["follow_ups"][0]["id"], "shifted");
        assert_eq!(verdict["follow_ups"][0]["line"], 30);
        assert_eq!(verdict["follow_ups"][1]["id"], "unplaceable");
        assert!(verdict["follow_ups"][1].get("line").is_none());
    }
    assert_eq!(verdicts[3]["follow_ups"].as_array().unwrap().len(), 1);
    assert_eq!(verdicts[3]["follow_ups"][0]["id"], "unplaceable");
}

#[test]
fn non_adopting_gate_keeps_the_legacy_request_and_verdict_bytes() {
    own_home!();
    let case = GateReadWorkspace::new();
    let review = case.bundle_dir.join("whole.py");
    write_python_driver(&review, "succeeded('clean', 'whole')");
    let work = case.bundle_dir.join("work.py");
    write_python_driver(&work, "succeeded('done', 'ok')");
    write_e2e_bundle(case.dir.path(), &case.bundle_dir, &review, &work);
    let path = case.bundle_dir.join("bundle.json");
    let mut recipe: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    recipe["seats"]["correctness"]
        .as_object_mut()
        .unwrap()
        .remove("gate_read");
    std::fs::write(path, recipe.to_string()).unwrap();

    let engine = case.drive(case.compile_bundle(), "whole.db", "whole");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);
    let request = events
        .iter()
        .find(|event| {
            event.event_type == EventType::EffectRequested
                && event.payload["phase"] == "correctness"
        })
        .unwrap();
    let result = events
        .iter()
        .find(|event| {
            event.event_type == EventType::EffectSucceeded
                && event.payload["effect_id"] == request.payload["effect_id"]
        })
        .unwrap();
    let mut request = request.payload.clone();
    for field in ["effect_id", "idempotency_key", "input_digest"] {
        assert!(request[field].is_string());
        request[field] = json!("<dynamic>");
    }
    assert_eq!(brokkr_core::canonical::to_bytes(&request),
        br#"{"effect_id":"<dynamic>","idempotency_key":"<dynamic>","input_digest":"<dynamic>","phase":"correctness","seat":"correctness"}"#);
    let mut verdict = result.payload["result"].clone();
    let head = git(&case.repo, &["rev-parse", "HEAD"]);
    let head_digest = brokkr_core::canonical::sha256_bytes(head.as_bytes());
    assert_eq!(verdict["checked_head"], head);
    assert_eq!(verdict["covered"]["head_digest"], head_digest);
    verdict["checked_head"] = json!("<head>");
    verdict["covered"]["head_digest"] = json!("<digest>");
    assert_eq!(brokkr_core::canonical::to_bytes(&verdict),
        br#"{"checked_head":"<head>","covered":{"dirty":true,"head_digest":"<digest>","kind":"head"},"inputs":{},"notes":"whole","result":"clean"}"#);
}

#[test]
fn opted_sequence_refuses_understated_findings_before_the_next_gate() {
    own_home!();
    let case = GateReadWorkspace::new();
    let log = case.log_dir.join("understated.jsonl");
    let step = case.bundle_dir.join("step.py");
    write_review_driver(
        &step,
        &log,
        r#"
record_visit({"seat": inp.get("seat")})
if visit_num == 1:
    send_result({"result": "fail", "inputs": {"max_residual_severity": "low"},
                 "findings": [about_app("high")]})
else:
    send_result({"result": "pass", "inputs": {"max_residual_severity": "none"}})
"#,
    );
    let imp = case.bundle_dir.join("imp.py");
    write_implement_driver(&imp, &case.log_dir.join("count"), "pass", r#""ok""#);
    write_seq_snapshot_bundle(case.dir.path(), &case.bundle_dir, &step, &imp);
    let descriptor = case.bundle_dir.join("bundle.json");
    let mut bundle: Value = serde_json::from_slice(&std::fs::read(&descriptor).unwrap()).unwrap();
    bundle["seats"]["verify"]["inputs"] = json!(["max_residual_severity"]);
    std::fs::write(descriptor, bundle.to_string()).unwrap();

    let engine = case.drive(case.compile_bundle(), "understated.db", "understated step");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        fold(&events).unwrap().run.status(),
        Status::AwaitingOperator
    );
    assert_eq!(read_visits(&log, true).len(), 1);
    let failure = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap_or_else(|| panic!("missing refusal in {events:?}"));
    assert_eq!(
        failure.payload["reason"],
        "sequence step 'lint': reported a word that was refused: declared max_residual_severity \
         'low' is below blocking finding severity 'high' (decision 0109 ruling 5); site \
         'verify:lint' reach is not proven to be its worktree (seat has no boxed hands in the \
         pinned manifest), so automatic retry is refused to avoid repeating external side effects; \
         driver stderr: empty",
    );
}
