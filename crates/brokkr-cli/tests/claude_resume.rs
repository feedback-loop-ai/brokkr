#![cfg(unix)]

//! Hermetic end-to-end `Engine` + `ClaudeDriver` retry & reforge re-entry
//! proofs for both `boxed-workspace` and `work-site` standings, plus the
//! fail-closed cross-standing decline check (#226; decision 0056; decision
//! 0042 R2).

use std::path::{Path, PathBuf};

use brokkr_store::Store;
use serde_json::{json, Value};

use crate::qoder_driver::{checkpoints, root, write, write_mode};

const VERSION: &str = "2.1.280";
const IMPL_SESSION: &str = "019c4b7e-0000-7000-8000-000000000226";
const GATE_SESSION_1: &str = "019c4b7e-0000-7000-8000-000000000227";
const GATE_SESSION_2: &str = "019c4b7e-0000-7000-8000-000000000228";

/// Which Claude resume shape the fixture adapter marks `supported` (with a
/// matching measured MCP resume row).
#[derive(Clone, Copy)]
enum SupportedShapes {
    BoxedWorkspace,
    WorkSite,
}

fn supported_shape(boundaries: &[&str], hands: &str) -> Value {
    json!({
        "status": "supported",
        "identity": {"version": VERSION, "applies_to": VERSION},
        "classes": ["work"],
        "boundaries": boundaries,
        "hands": hands,
        "evidence": {
            "interface": "fixture",
            "restrictions": "fixture",
            "root": "fixture",
            "accounting": "fixture"
        },
        "limitations": []
    })
}

fn write_adapters(root: &Path, enabled: SupportedShapes) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut claude: Value =
        serde_json::from_slice(&std::fs::read(repo.join("adapters/claude.json")).unwrap()).unwrap();
    let (shape_name, boundaries, hands) = match enabled {
        SupportedShapes::BoxedWorkspace => (
            "boxed-workspace",
            &["namespace", "seatbelt", "container"][..],
            "boxed",
        ),
        SupportedShapes::WorkSite => ("work-site", &["not applicable", "container"][..], "none"),
    };
    claude["resume"][shape_name] = supported_shape(boundaries, hands);
    let shapes = claude["mcp"]["shapes"].as_array_mut().unwrap();
    let mut row = shapes
        .iter()
        .find(|s| s["invocation"] == "replacement" && s["hands"] == hands)
        .unwrap()
        .clone();
    row["invocation"] = json!({"resume": shape_name});
    shapes.push(row);
    write(
        &root.join("adapters/claude.json"),
        serde_json::to_vec_pretty(&claude).unwrap().as_slice(),
    );
    write(
        &root.join("adapters/exec.json"),
        &std::fs::read(repo.join("adapters/exec.json")).unwrap(),
    );
}

fn build_reforge_world(
    root: &Path,
    work: &Path,
    boxed: bool,
    boundary: &str,
    enabled: SupportedShapes,
) -> PathBuf {
    write_adapters(root, enabled);

    write(&root.join("agents/charters/smith.md"), b"# smith\n");
    write(&root.join("agents/charters/reviewer.md"), b"# reviewer\n");
    let mut smith = json!({
        "description": "claude work seat",
        "charter": "charters/smith.md",
        "models": ["opus"],
        "efforts": {"opus": "high"},
        "limits": {"max_attempts": 1, "timeout_seconds": 30},
    });
    if boxed {
        smith["hands"] = json!({"kind": "workspace", "network": false});
    }
    write(
        &root.join("agents/smith.json"),
        smith.to_string().as_bytes(),
    );
    write(
        &root.join("agents/reviewer.json"),
        json!({
            "description": "claude gate seat",
            "charter": "charters/reviewer.md",
            "models": ["opus"],
            "efforts": {"opus": "high"},
            "limits": {"max_attempts": 1, "timeout_seconds": 30},
        })
        .to_string()
        .as_bytes(),
    );

    write(
        &root.join("realms.json"),
        json!({
            "schema": "forge.realms/v9",
            "realms": [{
                "name": "fixture",
                "path": work,
                "default_branch": "main",
                "house": "house.md",
                "boundary": boundary,
            }],
            "journal": root.join("forge.db"),
        })
        .to_string()
        .as_bytes(),
    );

    let recipe = root.join("recipe");
    write(
        &recipe.join("policy.json"),
        json!({
            "phases": ["implement", "review", "done"],
            "initial": "implement",
            "terminal": ["done"],
            "rules": [
                {"id": "IMPL", "from": "implement", "result": "complete", "next": "review", "reason": "ready"},
                {"id": "REFORGE", "from": "review", "result": "residual", "next": "implement", "reason": "fix findings"},
                {"id": "CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "approved"},
            ],
        })
        .to_string()
        .as_bytes(),
    );
    write(
        &recipe.join("bundle.json"),
        json!({
            "name": "claude-reforge-e2e",
            "policy": "policy.json",
            "seats": {
                "implement": {
                    "results": ["complete"],
                    "class": "work",
                    "agent": "smith",
                },
                "review": {
                    "results": ["clean", "residual"],
                    "class": "gate",
                    "agent": "reviewer",
                },
            },
        })
        .to_string()
        .as_bytes(),
    );
    recipe
}

/// Fake versioned `claude` CLI compatible with minimal `PATH=/usr/bin:/bin`:
/// logs exact argv per call (`argv-1.log`..`argv-4.log`), persists Visit 1's
/// `cost-state` ($3.5100) into `$HOME/.claude/projects/repo/<session>.jsonl`,
/// emits cumulative `total_cost_usd` ($5.1625) and incremental `usage` on Visit
/// 2 reforge, and drives `implement` -> `review(residual)` -> `implement` ->
/// `review(clean)`.
fn fake_versioned_claude(root: &Path) -> PathBuf {
    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "${{1:-}}" = "--version" ]; then
  printf '%s (Claude Code)\n' '{ver}'
  exit 0
fi
count_file='{root}/call.count'
n=0
if [ -f "$count_file" ]; then
  n=$(cat "$count_file")
fi
n=$((n + 1))
printf '%s' "$n" > "$count_file"
printf '%s\n' "$@" > "{root}/argv-$n.log"
prompt=$(cat)
target=$(printf '%s\n' "$prompt" | sed -n 's/^    \(\/.*\.json\)$/\1/p' | head -1)
case "$n" in
  1)
    mkdir -p "$HOME/.claude/projects/repo"
    printf '{{"type":"cost-state","sessionId":"{impl_sid}","totalCostUSD":3.51}}\n' \
      > "$HOME/.claude/projects/repo/{impl_sid}.jsonl"
    printf '{{"result":"complete","notes":"visit 1 done"}}\n' > "$target"
    printf '{{"type":"system","subtype":"init","session_id":"{impl_sid}","model":"claude-opus-5-5"}}\n'
    printf '{{"type":"assistant","message":{{"id":"msg_v1","model":"claude-opus-5-5","usage":{{"input_tokens":58,"cache_read_input_tokens":2454100,"cache_creation_input_tokens":139270,"output_tokens":95240}}}}}}\n'
    printf '{{"type":"result","subtype":"success","session_id":"{impl_sid}","num_turns":35,"total_cost_usd":3.51,"usage":{{"input_tokens":58,"cache_read_input_tokens":2454100,"cache_creation_input_tokens":139270,"output_tokens":95240}}}}\n'
    ;;
  2)
    printf '{{"result":"residual","inputs":{{"max_residual_severity":"low","has_security_residual":false}},"findings":[{{"id":"f1","file":"src/lib.rs","line":1,"summary":"fix edge case","severity":"low","security":false}}],"notes":"residual"}}\n' > "$target"
    printf '{{"type":"system","subtype":"init","session_id":"{gate1}","model":"claude-opus-5-5"}}\n'
    printf '{{"type":"assistant","message":{{"id":"msg_g1","model":"claude-opus-5-5","usage":{{"input_tokens":20,"output_tokens":10}}}}}}\n'
    printf '{{"type":"result","subtype":"success","session_id":"{gate1}","num_turns":1,"total_cost_usd":0.40,"usage":{{"input_tokens":20,"output_tokens":10}}}}\n'
    ;;
  3)
    printf '{{"result":"complete","notes":"reforge done"}}\n' > "$target"
    printf '{{"type":"system","subtype":"init","session_id":"{impl_sid}","model":"claude-opus-5-5"}}\n'
    printf '{{"type":"assistant","message":{{"id":"msg_v2","model":"claude-opus-5-5","usage":{{"input_tokens":32,"cache_read_input_tokens":3059171,"cache_creation_input_tokens":71742,"output_tokens":23330}}}}}}\n'
    printf '{{"type":"result","subtype":"success","session_id":"{impl_sid}","num_turns":16,"total_cost_usd":5.1625,"usage":{{"input_tokens":32,"cache_read_input_tokens":3059171,"cache_creation_input_tokens":71742,"output_tokens":23330}}}}\n'
    ;;
  4)
    printf '{{"result":"clean","inputs":{{"max_residual_severity":"none","has_security_residual":false}},"findings":[],"notes":"clean"}}\n' > "$target"
    printf '{{"type":"system","subtype":"init","session_id":"{gate2}","model":"claude-opus-5-5"}}\n'
    printf '{{"type":"assistant","message":{{"id":"msg_g2","model":"claude-opus-5-5","usage":{{"input_tokens":15,"output_tokens":8}}}}}}\n'
    printf '{{"type":"result","subtype":"success","session_id":"{gate2}","num_turns":1,"total_cost_usd":0.35,"usage":{{"input_tokens":15,"output_tokens":8}}}}\n'
    ;;
  *)
    printf 'unexpected call %s\n' "$n" >&2
    exit 1
    ;;
esac
exit 0
"#,
        ver = VERSION,
        root = root.display(),
        impl_sid = IMPL_SESSION,
        gate1 = GATE_SESSION_1,
        gate2 = GATE_SESSION_2,
    );
    let bin = root.join("claude");
    write_mode(&bin, script.as_bytes(), 0o755);
    bin
}

fn drive_claude_reforge(
    root: &Path,
    boxed: bool,
    boundary: &str,
    enabled: SupportedShapes,
    feature: &str,
) -> Vec<Value> {
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    crate::git::git(&work, &["init", "-q"]);
    crate::git::git(&work, &["config", "user.email", "test@example.com"]);
    crate::git::git(&work, &["config", "user.name", "Test"]);
    write(&work.join("src/lib.rs"), b"pub fn seed() {}\n");
    write(&work.join("house.md"), b"# house\n");
    crate::git::git(&work, &["add", "."]);
    crate::git::git(&work, &["commit", "-q", "-m", "seed"]);

    let recipe = build_reforge_world(root, &work, boxed, boundary, enabled);
    let bin = fake_versioned_claude(root);
    let db = root.join("forge.db");
    let realms = root.join("realms.json");

    let output = crate::engine::brokkr_in(
        root,
        &[
            "run",
            "--bundle",
            recipe.to_str().unwrap(),
            "--feature",
            feature,
            "--realms",
            realms.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
            "--repo",
            work.to_str().unwrap(),
            "--no-view",
        ],
    )
    .env("BROKKR_CLAUDE_BIN", &bin)
    .env("PATH", "/usr/bin:/bin")
    .output()
    .expect("brokkr run executes");
    assert!(
        output.status.success(),
        "{feature}: brokkr run failed ({:?})\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let store = Store::open(&db).unwrap();
    let runs = store.list_runs().unwrap();
    assert_eq!(runs.len(), 1, "expected 1 run in temp journal");
    store
        .load(&runs[0].0)
        .unwrap()
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .collect()
}

fn read_argv(root: &Path, call: usize) -> Vec<String> {
    std::fs::read_to_string(root.join(format!("argv-{call}.log")))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn started_rows(events: &[Value]) -> Vec<Value> {
    checkpoints(events)
        .into_iter()
        .filter(|row| row["step"] == "harness-started")
        .cloned()
        .collect()
}

fn succeeded_costs(events: &[Value]) -> Vec<f64> {
    events
        .iter()
        .filter(|event| event["type"] == "effect/succeeded")
        .map(|event| {
            event["payload"]["result"]["total_cost_usd"]
                .as_f64()
                .expect("total_cost_usd recorded")
        })
        .collect()
}

fn assert_reforge_cycle(boxed: bool, boundary: &str, enabled: SupportedShapes) {
    let (_home, root) = root();
    let events = drive_claude_reforge(&root, boxed, boundary, enabled, "claude-reforge");

    let starts = started_rows(&events);
    assert_eq!(
        starts.len(),
        4,
        "expected 4 harness-started rows: {starts:?}"
    );

    // Visit 1 (implement, cold): emits `launch: "cold"` and `claude-session` root.
    assert_eq!(starts[0]["launch"], "cold");
    assert_eq!(starts[0]["root_session"]["id"], IMPL_SESSION);
    assert_eq!(starts[0]["root_session"]["kind"], "claude-session");
    assert_eq!(starts[0]["root_session"]["persistent"], true);
    assert_eq!(starts[0]["root_session"]["harness_version"], VERSION);

    // Review gate Visits 1 & 2: ALWAYS cold with NO resume offer (Decision 0042 R2).
    for (idx, call) in [(1usize, 2usize), (3usize, 4usize)] {
        assert_eq!(starts[idx]["launch"], "cold", "gate visit {idx}");
        assert!(
            starts[idx].get("resume_refusal").is_none(),
            "gate must never be offered a resume: {:?}",
            starts[idx]
        );
        let gate_argv = read_argv(&root, call);
        assert!(
            !gate_argv.iter().any(|arg| arg == "--resume"),
            "gate argv must never carry --resume: {gate_argv:?}"
        );
    }

    // Visit 2 (implement reforge): rejoins via `--resume <id>`, re-imposes every
    // cold restriction flag byte-for-byte, and reconciles `total_cost_usd`
    // against Visit 1's `cost-state` ($5.1625 - $3.5100 = $1.6525).
    assert_eq!(starts[2]["launch"], "resumed");
    assert_eq!(starts[2]["root_session"]["id"], IMPL_SESSION);
    assert!(starts[2].get("resume_refusal").is_none());

    let cold_argv = read_argv(&root, 1);
    let warm_argv = read_argv(&root, 3);
    let mut expected_warm = cold_argv.clone();
    expected_warm.push("--resume".to_string());
    expected_warm.push(IMPL_SESSION.to_string());
    assert_eq!(
        warm_argv, expected_warm,
        "warm reforge argv must re-impose every cold flag byte-for-byte"
    );
    assert!(cold_argv
        .windows(2)
        .any(|w| w == ["--permission-mode", "acceptEdits"]));
    assert!(cold_argv
        .windows(2)
        .any(|w| w == ["--model", "claude-opus-5-5"]));
    assert!(cold_argv.windows(2).any(|w| w == ["--effort", "high"]));
    assert!(cold_argv.iter().any(|a| a == "--strict-mcp-config"));
    if boxed {
        assert!(cold_argv.windows(2).any(|w| w == ["--tools", ""]));
        assert!(cold_argv
            .windows(2)
            .any(|w| w == ["--allowedTools", "mcp__brokkr__workspace"]));
    } else {
        assert!(cold_argv
            .windows(2)
            .any(|w| w == ["--mcp-config", r#"{"mcpServers":{}}"#]));
    }

    let costs = succeeded_costs(&events);
    assert_eq!(costs.len(), 4);
    assert!((costs[0] - 3.51).abs() < 1e-6, "visit 1 cost: {:?}", costs);
    assert!(
        (costs[2] - 1.6525).abs() < 1e-6,
        "visit 2 cost must be reconciled ($5.1625 - $3.51 = $1.6525), not double-counted: {:?}",
        costs
    );
}

#[test]
fn boxed_claude_reforge_rejoins_reimposes_restrictions_keeps_gate_blind_and_reconciles_cost() {
    assert_reforge_cycle(true, "namespace", SupportedShapes::BoxedWorkspace);
}

#[test]
fn unboxed_claude_reforge_rejoins_on_work_site_and_reconciles_cost() {
    assert_reforge_cycle(false, "namespace", SupportedShapes::WorkSite);
}

#[test]
fn cross_standing_support_never_rejoins_and_gate_stays_fresh_end_to_end() {
    // 1. Boxed work seat (`namespace`, `boxed`) when adapter ONLY marks
    //    `work-site` supported, and unboxed work seat (`not applicable`, `none`)
    //    when adapter ONLY marks `boxed-workspace` supported: Visit 1 must not
    //    borrow the other standing's shape to mint a `root_session`, Visit 2
    //    stays cold with no `--resume`, AND the unboxed `review` gate (which
    //    records a `root_session` on Visit 1 when `work-site` is supported)
    //    still receives NO resume offer on Visit 2 (Decision 0042 R2).
    for (label, boxed, enabled) in [
        ("boxed-with-only-work-site", true, SupportedShapes::WorkSite),
        (
            "unboxed-with-only-boxed-workspace",
            false,
            SupportedShapes::BoxedWorkspace,
        ),
    ] {
        let (_home, root) = root();
        let events = drive_claude_reforge(&root, boxed, "namespace", enabled, label);
        let starts = started_rows(&events);
        assert_eq!(starts.len(), 4, "{label}: {starts:?}");
        assert_eq!(starts[0]["launch"], "cold", "{label}");
        assert!(
            starts[0].get("root_session").is_none(),
            "{label}: work visit 1 must not borrow the other standing's shape: {:?}",
            starts[0]
        );
        assert_eq!(starts[2]["launch"], "cold", "{label}");
        assert!(
            !read_argv(&root, 3).iter().any(|a| a == "--resume"),
            "{label}: work visit 2 must not pass --resume"
        );
        // Gate visits stay fresh/blind even when the gate's standing IS supported.
        assert_eq!(starts[1]["launch"], "cold", "{label}");
        assert_eq!(starts[3]["launch"], "cold", "{label}");
        assert!(starts[3].get("resume_refusal").is_none(), "{label}");
        assert!(
            !read_argv(&root, 4).iter().any(|a| a == "--resume"),
            "{label}: gate visit 2 must never receive --resume"
        );
    }
}

#[test]
fn qualify_claude_resume_script_validates_args_and_runs_hermetic_dry_run_and_check() {
    use std::process::Command;

    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/qualify-claude-resume.sh");
    assert!(script.is_file(), "qualification script must exist");

    // `--help` exits 0 and names all four Decision 0056 axes.
    let help = Command::new("bash")
        .arg(&script)
        .arg("--help")
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("help runs");
    assert!(help.status.success(), "{help:?}");
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("--standing"));
    assert!(help_text.contains("--dry-run"));
    assert!(help_text.contains("--check"));

    // `--check` exits 0 with valid JSON without invoking live claude.
    let check = Command::new("bash")
        .arg(&script)
        .args([
            "--check",
            "--standing",
            "all",
            "--claude-bin",
            "no-such-claude-bin",
        ])
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("check runs");
    assert!(check.status.success(), "{check:?}");
    let check_json: Value = serde_json::from_slice(&check.stdout).expect("valid check JSON");
    assert_eq!(check_json["mode"], "check");
    assert_eq!(check_json["standing"], "all");
    assert_eq!(check_json["tools"]["claude"], "missing");

    // `--dry-run` writes structured `plan.json` for each standing mode.
    let dir = tempfile::tempdir().unwrap();
    for (standing, want_boxed, want_work) in [
        ("boxed-workspace", true, false),
        ("work-site", false, true),
        ("all", true, true),
    ] {
        let out = dir.path().join(standing);
        let run = Command::new("bash")
            .arg(&script)
            .args([
                "--dry-run",
                "--standing",
                standing,
                "--out-dir",
                out.to_str().unwrap(),
            ])
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("dry-run runs");
        assert!(run.status.success(), "{standing}: {run:?}");
        let plan: Value =
            serde_json::from_slice(&std::fs::read(out.join("plan.json")).unwrap()).unwrap();
        assert_eq!(plan["mode"], "dry-run");
        assert_eq!(plan["non_destructive"], true);
        assert_eq!(plan["standings"]["boxed-workspace"]["selected"], want_boxed);
        assert_eq!(plan["standings"]["work-site"]["selected"], want_work);
        assert!(plan["standings"]["boxed-workspace"]["axes"]["axis3_confinement"].is_string());
        assert!(plan["standings"]["work-site"]["axes"]["axis4_accounting"].is_string());
    }

    // Invalid arguments fail closed with exit code 2.
    for bad in [
        vec!["--standing", "bogus", "--check"],
        vec!["--dry-run", "--standing", "work-site"],
        vec!["--check", "--timeout", "abc"],
        vec!["--unknown-flag"],
    ] {
        let res = Command::new("bash")
            .arg(&script)
            .args(&bad)
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("bad args run");
        assert_eq!(res.status.code(), Some(2), "{bad:?}: {res:?}");
    }
}
