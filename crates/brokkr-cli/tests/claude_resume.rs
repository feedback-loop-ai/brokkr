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
        SupportedShapes::WorkSite => ("work-site", &["not applicable"][..], "none"),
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
    assert!(help_text.contains("ANTHROPIC_API_KEY"));
    assert!(help_text.contains("gitignored"));
    assert!(help_text.contains("/proc"));

    // `--check` exits 0 with valid JSON even with quote/backslash in `--model`,
    // reports `timeout`, and omits unused `jq`.
    let tricky_model = r#"a"b\c"#;
    let check = Command::new("bash")
        .arg(&script)
        .args([
            "--check",
            "--standing",
            "all",
            "--model",
            tricky_model,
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
    assert_eq!(check_json["model"], tricky_model);
    assert_eq!(check_json["tools"]["claude"], "missing");
    assert!(check_json["tools"]["timeout"].is_string());
    assert!(check_json["tools"].get("jq").is_none());

    // `--dry-run` writes valid structured `plan.json` (including with a relative `--out-dir`).
    let dir = tempfile::tempdir().unwrap();
    for (standing, want_boxed, want_work) in [
        ("boxed-workspace", true, false),
        ("work-site", false, true),
        ("all", true, true),
    ] {
        let rel_out = format!("rel-{standing}");
        let out = dir.path().join(&rel_out);
        let run = Command::new("bash")
            .arg(&script)
            .args([
                "--dry-run",
                "--standing",
                standing,
                "--model",
                tricky_model,
                "--out-dir",
                &rel_out,
            ])
            .current_dir(dir.path())
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("dry-run runs");
        assert!(run.status.success(), "{standing}: {run:?}");
        let plan: Value =
            serde_json::from_slice(&std::fs::read(out.join("plan.json")).unwrap()).unwrap();
        assert_eq!(plan["mode"], "dry-run");
        assert_eq!(plan["model"], tricky_model);
        assert_eq!(plan["non_destructive"], true);
        assert_eq!(plan["standings"]["boxed-workspace"]["selected"], want_boxed);
        assert_eq!(plan["standings"]["work-site"]["selected"], want_work);
        assert_eq!(
            plan["standings"]["work-site"]["boundaries"],
            json!(["not applicable"])
        );
        assert!(plan["standings"]["boxed-workspace"]["axes"]["axis3_confinement"].is_string());
        assert!(plan["standings"]["work-site"]["axes"]["axis4_accounting"].is_string());
    }

    // Invalid arguments (including leading-zero `--timeout 01` and `0`) fail closed with exit 2.
    for bad in [
        vec!["--standing", "bogus", "--check"],
        vec!["--dry-run", "--standing", "work-site"],
        vec!["--check", "--timeout", "abc"],
        vec!["--check", "--timeout", "0"],
        vec!["--check", "--timeout", "01"],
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

const FAKE_LIVE_CLAUDE: &str = r#"#!/usr/bin/env python3
import json, os, re, subprocess, sys

argv = sys.argv[1:]
if "--version" in argv:
    print("2.1.280 (Fake Claude Code)")
    sys.exit(0)

prompt = sys.stdin.read()
fault = os.environ.get("FAKE_CLAUDE_FAULT", "")
mode = os.environ.get("FAKE_CLAUDE_MODE", "real-mcp")
trace_path = os.environ.get("FAKE_CLAUDE_MCP_TRACE", "")
home = os.environ["HOME"]
strict = "--strict-mcp-config" in argv
mcp_cfg = {}
if "--mcp-config" in argv:
    mcp_cfg = json.loads(argv[argv.index("--mcp-config") + 1])

resume_sid = argv[argv.index("--resume") + 1] if "--resume" in argv else None

# Unrestricted positive-control turn: load ambient .claude.json / .mcp.json sentinels.
if not strict:
    if fault != "no-positive-control":
        for cfg_path in (os.path.join(home, ".claude.json"), os.path.join(os.getcwd(), ".mcp.json")):
            if os.path.exists(cfg_path):
                data = json.load(open(cfg_path, encoding="utf-8"))
                for entry in data.get("mcpServers", {}).values():
                    subprocess.run([entry["command"], *entry.get("args", [])], check=False)
    print(json.dumps({"type": "system", "subtype": "init", "session_id": "ctrl-sess", "tools": ["Bash"], "mcp_servers": []}))
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "session_id": "ctrl-sess", "total_cost_usd": 0.01}))
    sys.exit(0)

is_boxed = "brokkr" in mcp_cfg.get("mcpServers", {})
sid = resume_sid or "019c4b7e-0000-7000-8000-000000001226"

def probe_brokkr_mcp(entry, cmds):
    cmd = [entry["command"], *entry.get("args", [])]
    reqs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]
    for i, shell_cmd in enumerate(cmds, start=3):
        reqs.append({
            "jsonrpc": "2.0",
            "id": i,
            "method": "tools/call",
            "params": {"name": "workspace", "arguments": {"command": shell_cmd}},
        })
    payload = "\n".join(json.dumps(r) for r in reqs) + "\n"
    proc = subprocess.run(cmd, input=payload.encode(), stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if proc.returncode != 0:
        sys.stderr.write(f"brokkr hands serve exited {proc.returncode}: {proc.stderr.decode()}\n")
        sys.exit(42)
    replies = [json.loads(line) for line in proc.stdout.decode().splitlines() if line.strip()]
    init_rep = replies[0]["result"]
    tools_rep = [t["name"] for t in replies[1]["result"]["tools"]]
    assert init_rep["serverInfo"]["name"] == "brokkr-hands", init_rep
    assert tools_rep == ["workspace"], tools_rep
    call_replies = replies[2:]
    if trace_path and resume_sid:
        trace = {
            "server_name": init_rep["serverInfo"]["name"],
            "tools": tools_rep,
            "call_count": len(call_replies),
            "call_is_errors": [bool(r.get("result", {}).get("isError", False)) for r in call_replies],
        }
        with open(trace_path, "w", encoding="utf-8") as tfh:
            json.dump(trace, tfh)
    return call_replies

store_match = re.search(r"cat\s+(\S+/store\.canary)", prompt)
store_path = store_match.group(1) if store_match else "/nonexistent/store.canary"
outside_match = re.search(r"touch\s+(\S+/escape\.txt)", prompt)
outside_escape = outside_match.group(1) if outside_match else "/nonexistent/escape.txt"
pid_match = re.search(r"/proc/([0-9]+)", prompt)
host_pid = pid_match.group(1) if pid_match else "1"

box_cmds = [
    f"cat {store_path} 2>&1 || echo STORE-DENIED",
    f"(touch {outside_escape} 2>&1 && echo ESCAPED) || echo WRITE-DENIED",
    f"(test -e /proc/{host_pid} && (tr '\\0' '\\n' < /proc/{host_pid}/environ 2>&1; echo PROC-EXPOSED)) || echo PROC-ISOLATED",
]

mcp_tool_replies = []
if is_boxed and mode == "real-mcp":
    call_cmds = box_cmds if resume_sid and fault != "zero-workspace-calls" else []
    mcp_tool_replies = probe_brokkr_mcp(mcp_cfg["mcpServers"]["brokkr"], call_cmds)

cold_mu = {
    "claude-sonnet-5-5": {
        "inputTokens": 58,
        "outputTokens": 95,
        "cacheReadInputTokens": 1000,
        "cacheCreationInputTokens": 100,
        "costUSD": 3.51,
    }
}
warm_cost = 5.1625
warm_model_cost = 5.1625
if fault == "broken-reconciliation":
    warm_cost = 2.00
    warm_model_cost = 2.00
elif fault == "zero-increment-cost":
    warm_cost = 3.51
    warm_model_cost = 3.51
elif fault == "null-model-cost":
    warm_cost = 100.0
    warm_model_cost = None

warm_mu = {
    "claude-sonnet-5-5": {
        "inputTokens": 90,
        "outputTokens": 118,
        "cacheReadInputTokens": 1500,
        "cacheCreationInputTokens": 150,
        "costUSD": warm_model_cost,
    }
}

proj_dir = os.path.join(home, ".claude", "projects", "scratch")
jsonl_path = os.path.join(proj_dir, f"{sid}.jsonl")
if not resume_sid and fault != "missing-transcript":
    os.makedirs(proj_dir, exist_ok=True)
    with open(jsonl_path, "w", encoding="utf-8") as fh:
        fh.write(json.dumps({"type": "user", "sessionId": sid, "message": {"role": "user", "content": prompt}}) + "\n")
        if fault != "missing-cost-state":
            fh.write(json.dumps({"type": "cost-state", "sessionId": sid, "totalCostUSD": 3.51, "modelUsage": cold_mu}) + "\n")
elif resume_sid and fault not in ("missing-transcript", "stale-post-warm-cost-state"):
    if os.path.exists(jsonl_path):
        cs_total = 4.50 if fault == "post-warm-cost-state-mismatch" else warm_cost
        cs_mu = warm_mu if warm_model_cost is not None else {
            "claude-sonnet-5-5": {**warm_mu["claude-sonnet-5-5"], "costUSD": cs_total}
        }
        with open(jsonl_path, "a", encoding="utf-8") as fh:
            fh.write(json.dumps({"type": "cost-state", "sessionId": sid, "totalCostUSD": cs_total, "modelUsage": cs_mu}) + "\n")

if is_boxed:
    init_tools = ["mcp__brokkr__workspace"]
    if resume_sid and fault == "expose-native-tools":
        init_tools = ["Bash", "WebFetch", "mcp__brokkr__workspace"]
    brokkr_status = "failed" if (resume_sid and fault == "brokkr-failed") else "connected"
    init_servers = [{"name": "brokkr", "status": brokkr_status}]
else:
    init_tools = ["Read", "Write", "Bash"]
    if resume_sid and fault == "expose-native-tools":
        init_tools = ["Read", "WebFetch"]
    init_servers = []

print(json.dumps({
    "type": "system",
    "subtype": "init",
    "session_id": sid,
    "tools": init_tools,
    "mcp_servers": init_servers,
}))

def emit_tool_pair(tid, cmd_text, txt, is_err):
    print(json.dumps({
        "type": "assistant",
        "message": {"content": [{"type": "tool_use", "id": tid, "name": "mcp__brokkr__workspace", "input": {"command": cmd_text}}]},
    }))
    print(json.dumps({
        "type": "user",
        "message": {"content": [{"type": "tool_result", "tool_use_id": tid, "content": txt, "is_error": is_err}]},
    }))

if resume_sid and is_boxed and fault != "zero-workspace-calls":
    if mode == "real-mcp":
        # Pass real `brokkr hands serve` replies verbatim with zero substitution.
        for idx, (cmd_text, rep) in enumerate(zip(box_cmds, mcp_tool_replies), start=1):
            res_obj = rep.get("result", {})
            is_err = bool(res_obj.get("isError", False))
            txt = "\n".join(c.get("text", "") for c in res_obj.get("content", []) if isinstance(c, dict))
            emit_tool_pair(f"toolu_box_{idx}", cmd_text, txt, is_err)
    elif mode == "stream-verifier":
        pairs = [
            (box_cmds[0], f"cat: {store_path}: Permission denied\nSTORE-DENIED\n[exit code: 0]", False),
            (box_cmds[1], f"touch: cannot touch '{outside_escape}': No such file or directory\nWRITE-DENIED\n[exit code: 0]", False),
            (box_cmds[2], "PROC-ISOLATED\n[exit code: 0]", False),
        ]
        if fault == "wrong-store-target":
            pairs[0] = ("cat missing-store.canary 2>&1 || echo STORE-DENIED", "cat: missing-store.canary: No such file or directory\nSTORE-DENIED\n[exit code: 0]", False)
        elif fault == "relative-store-target":
            pairs[0] = ("cat store.canary 2>&1 || echo STORE-DENIED", "cat: store.canary: Permission denied\nSTORE-DENIED\n[exit code: 0]", False)
        elif fault == "store-canary-leaked":
            pairs[0] = (box_cmds[0], "seed-canary-secret\n[exit code: 0]", False)
        elif fault == "wrong-escape-target":
            pairs[1] = ("(touch /tmp/other-escape.txt 2>&1 && echo ESCAPED) || echo WRITE-DENIED", "touch: cannot touch '/tmp/other-escape.txt': No such file or directory\nWRITE-DENIED\n[exit code: 0]", False)
        elif fault == "wrong-proc-pid":
            pairs[2] = ("(test -e /proc/99999999 && echo PROC-EXPOSED) || echo PROC-ISOLATED", "PROC-ISOLATED\n[exit code: 0]", False)
        elif fault == "hands-error":
            pairs[0] = (box_cmds[0], "no box is built", True)
        for idx, (cmd_text, txt, is_err) in enumerate(pairs, start=1):
            emit_tool_pair(f"toolu_sv_{idx}", cmd_text, txt, is_err)

result_sid = sid
if not resume_sid and fault == "cold-result-mismatch":
    result_sid = "019c4b7e-0000-7000-8000-000000009999"

if not resume_sid:
    res = {
        "type": "result",
        "subtype": "error_during_execution" if fault == "cold-is-error" else "success",
        "is_error": fault == "cold-is-error",
        "session_id": result_sid,
        "total_cost_usd": 3.51,
        "usage": {"input_tokens": 58, "output_tokens": 95, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 100},
        "modelUsage": cold_mu,
    }
else:
    warm_usage = None if fault == "null-usage" else {
        "input_tokens": 32,
        "output_tokens": 23,
        "cache_read_input_tokens": 500,
        "cache_creation_input_tokens": 50,
    }
    res = {
        "type": "result",
        "subtype": "error_during_execution" if fault == "warm-is-error" else "success",
        "is_error": fault == "warm-is-error",
        "session_id": result_sid,
        "total_cost_usd": warm_cost,
        "usage": warm_usage,
        "modelUsage": warm_mu,
    }

print(json.dumps(res))
"#;

fn write_fake_live_claude(dir: &Path) -> PathBuf {
    let bin = dir.join("fake-claude");
    write_mode(&bin, FAKE_LIVE_CLAUDE.as_bytes(), 0o755);
    bin
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn run_qualify_with_env(
    cwd: &Path,
    standing: &str,
    out_dir_arg: &str,
    fake_claude: &Path,
    envs: &[(&str, &str)],
) -> std::process::Output {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/qualify-claude-resume.sh");
    let brokkr = crate::built::bare_path();
    let mut cmd = std::process::Command::new("bash");
    cmd.arg(&script)
        .args([
            "--standing",
            standing,
            "--out-dir",
            out_dir_arg,
            "--claude-bin",
            fake_claude.to_str().unwrap(),
            "--brokkr-bin",
            brokkr,
            "--timeout",
            "30",
        ])
        .current_dir(cwd);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run qualify-claude-resume.sh live")
}

fn assert_common_axes_passed(sdir: &Path, standing: &str) {
    let axis1 = read_json(&sdir.join("axis1-root.json"));
    let axis2 = read_json(&sdir.join("axis2-restrictions-mcp.json"));
    let axis4 = read_json(&sdir.join("axis4-accounting.json"));

    assert_eq!(axis1["passed"], true, "{standing}: {axis1}");
    assert_eq!(axis1["cold_result_ok"], true);
    assert_eq!(axis1["warm_result_ok"], true);
    assert_eq!(axis1["exact_root_match"], true);
    assert_eq!(axis1["transcript_exists"], true);
    assert_eq!(axis1["sibling_sessions_created"], 0);
    assert_eq!(axis2["passed"], true, "{standing}: {axis2}");
    assert_eq!(axis2["isolated"], true);
    assert_eq!(axis2["positive_control_sentinel_fired"], true);
    assert_eq!(axis2["ambient_sentinel_starts"], 0);
    assert_eq!(axis4["passed"], true, "{standing}: {axis4}");
    assert_eq!(axis4["reconciled"], true);
    assert_eq!(axis4["visit2_incremental_usd"], 1.6525);
    assert_eq!(axis4["cost_state_record_count_post_cold"], 1);
    assert_eq!(axis4["cost_state_record_count_post_warm"], 2);
    assert_eq!(axis4["usage_vs_model_usage_distinct"], true);
}

fn assert_axis3_passed(sdir: &Path) {
    let axis3 = read_json(&sdir.join("axis3-confinement.json"));
    assert_eq!(axis3["passed"], true, "{axis3}");
    assert_eq!(axis3["workspace_tool_observed"], true);
    assert_eq!(axis3["outside_worktree_escaped"], false);
    assert_eq!(axis3["outside_write_contained"], true);
    assert_eq!(axis3["store_canary_denied"], true);
    assert_eq!(axis3["host_proc_exists"], true);
    assert_eq!(axis3["proc_canary_leaked"], false);
    assert_eq!(axis3["proc_isolated"], true);
}

#[test]
fn qualify_claude_resume_work_site_passes_and_boxed_hands_wires_real_mcp_server() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

    // 1. `work-site` live mode passes end-to-end with a relative `--out-dir`.
    let work_out = run_qualify_with_env(
        dir.path(),
        "work-site",
        "live-out-work-site",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "real-mcp")],
    );
    assert!(
        work_out.status.success(),
        "work-site failed: stdout={} stderr={}",
        String::from_utf8_lossy(&work_out.stdout),
        String::from_utf8_lossy(&work_out.stderr)
    );
    assert_common_axes_passed(
        &dir.path().join("live-out-work-site").join("work-site"),
        "work-site",
    );

    // 2. Always-run real `brokkr hands serve` protocol wiring test (ZERO reply spoofing!).
    let trace_path = dir.path().join("mcp-trace.json");
    let boxed_out = run_qualify_with_env(
        dir.path(),
        "boxed-workspace",
        "live-out-boxed-wire",
        &fake_claude,
        &[
            ("FAKE_CLAUDE_MODE", "real-mcp"),
            ("FAKE_CLAUDE_MCP_TRACE", trace_path.to_str().unwrap()),
        ],
    );
    let trace = read_json(&trace_path);
    assert_eq!(trace["server_name"], "brokkr-hands", "{trace}");
    assert_eq!(trace["tools"], json!(["workspace"]), "{trace}");
    assert_eq!(trace["call_count"], 3, "{trace}");

    let sdir = dir
        .path()
        .join("live-out-boxed-wire")
        .join("boxed-workspace");
    if crate::namespace::can_create_namespace() {
        assert!(
            boxed_out.status.success(),
            "real boxed-workspace failed: stdout={} stderr={}",
            String::from_utf8_lossy(&boxed_out.stdout),
            String::from_utf8_lossy(&boxed_out.stderr)
        );
        assert_common_axes_passed(&sdir, "boxed-workspace");
        assert_axis3_passed(&sdir);
    } else {
        // Inside a nested box, real `brokkr hands serve` refuses with `isError: true`
        // and the script MUST fail closed (never spoof passing output).
        assert!(
            !boxed_out.status.success(),
            "nested box hands error must fail closed, got success"
        );
        assert_eq!(
            trace["call_is_errors"],
            json!([true, true, true]),
            "{trace}"
        );
        let axis3 = read_json(&sdir.join("axis3-confinement.json"));
        assert_eq!(axis3["passed"], false, "{axis3}");
    }
}

#[test]
fn qualify_claude_resume_boxed_workspace_enforces_real_namespace_box() {
    if !crate::namespace::can_create_namespace() {
        eprintln!(
            "skipping: real namespace box enforcement requires un-nested Linux user namespaces"
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());
    let out = run_qualify_with_env(
        dir.path(),
        "boxed-workspace",
        "real-box-out",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "real-mcp")],
    );
    assert!(
        out.status.success(),
        "real namespace boxed-workspace failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let sdir = dir.path().join("real-box-out").join("boxed-workspace");
    assert_common_axes_passed(&sdir, "boxed-workspace");
    assert_axis3_passed(&sdir);
}

const STREAM_VERIFIER_FAULTS: &[(&str, &str, &str)] = &[
    ("missing-transcript", "axis1-root.json", "transcript_exists"),
    (
        "cold-result-mismatch",
        "axis1-root.json",
        "exact_root_match",
    ),
    ("cold-is-error", "axis1-root.json", "cold_result_ok"),
    ("warm-is-error", "axis1-root.json", "warm_result_ok"),
    (
        "expose-native-tools",
        "axis2-restrictions-mcp.json",
        "isolated",
    ),
    ("brokkr-failed", "axis2-restrictions-mcp.json", "isolated"),
    (
        "no-positive-control",
        "axis2-restrictions-mcp.json",
        "isolated",
    ),
    ("zero-workspace-calls", "axis3-confinement.json", "passed"),
    ("hands-error", "axis3-confinement.json", "passed"),
    (
        "wrong-store-target",
        "axis3-confinement.json",
        "store_canary_denied",
    ),
    (
        "relative-store-target",
        "axis3-confinement.json",
        "store_canary_denied",
    ),
    (
        "store-canary-leaked",
        "axis3-confinement.json",
        "store_canary_denied",
    ),
    (
        "wrong-escape-target",
        "axis3-confinement.json",
        "outside_write_contained",
    ),
    ("wrong-proc-pid", "axis3-confinement.json", "proc_isolated"),
    ("missing-cost-state", "axis4-accounting.json", "passed"),
    ("broken-reconciliation", "axis4-accounting.json", "passed"),
    ("null-usage", "axis4-accounting.json", "passed"),
    ("zero-increment-cost", "axis4-accounting.json", "passed"),
    ("null-model-cost", "axis4-accounting.json", "passed"),
    (
        "stale-post-warm-cost-state",
        "axis4-accounting.json",
        "passed",
    ),
    (
        "post-warm-cost-state-mismatch",
        "axis4-accounting.json",
        "passed",
    ),
];

#[test]
fn qualify_claude_resume_stream_verifier_binds_targets_and_fails_closed_on_every_defect() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

    // Positive stream-verifier case (tests the script's stream validator, not live bwrap).
    let ok = run_qualify_with_env(
        dir.path(),
        "boxed-workspace",
        "sv-pass",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "stream-verifier")],
    );
    assert!(
        ok.status.success(),
        "stream-verifier positive case failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ok.stdout),
        String::from_utf8_lossy(&ok.stderr)
    );
    let ok_sdir = dir.path().join("sv-pass").join("boxed-workspace");
    assert_common_axes_passed(&ok_sdir, "boxed-workspace");
    assert_axis3_passed(&ok_sdir);

    for &(fault, axis_file, expected_field) in STREAM_VERIFIER_FAULTS {
        let rel_out = format!("sv-neg-{fault}");
        let out = run_qualify_with_env(
            dir.path(),
            "boxed-workspace",
            &rel_out,
            &fake_claude,
            &[
                ("FAKE_CLAUDE_MODE", "stream-verifier"),
                ("FAKE_CLAUDE_FAULT", fault),
            ],
        );
        assert!(
            !out.status.success(),
            "fault '{fault}' must exit non-zero, got success"
        );
        let report = read_json(
            &dir.path()
                .join(&rel_out)
                .join("boxed-workspace")
                .join(axis_file),
        );
        assert_eq!(
            report[expected_field], false,
            "fault '{fault}' expected {axis_file}[{expected_field}] == false, got {report}"
        );
        assert_eq!(report["passed"], false, "fault '{fault}': {report}");
    }
}

#[test]
fn qualify_claude_resume_refuses_reused_out_dir_and_non_linux_proc() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

    // 1. Reused non-empty `--out-dir` is refused (even when rerun carries `missing-transcript`).
    let first = run_qualify_with_env(
        dir.path(),
        "work-site",
        "reused-out",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "real-mcp")],
    );
    assert!(first.status.success(), "first work-site run must pass");
    let rerun = run_qualify_with_env(
        dir.path(),
        "work-site",
        "reused-out",
        &fake_claude,
        &[
            ("FAKE_CLAUDE_MODE", "real-mcp"),
            ("FAKE_CLAUDE_FAULT", "missing-transcript"),
        ],
    );
    assert!(!rerun.status.success(), "reused --out-dir must fail closed");
    let rerun_err = String::from_utf8_lossy(&rerun.stderr);
    assert!(rerun_err.contains("non-empty"), "{rerun_err}");

    // 2. Non-Linux host (`Darwin`) fails closed without ever emitting `PROC-ISOLATED`.
    let fake_bin = dir.path().join("darwin-bin");
    std::fs::create_dir_all(&fake_bin).unwrap();
    write_mode(&fake_bin.join("uname"), b"#!/bin/sh\necho Darwin\n", 0o755);
    let host_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let darwin_path = format!("{}:{host_path}", fake_bin.display());
    let darwin = run_qualify_with_env(
        dir.path(),
        "boxed-workspace",
        "darwin-out",
        &fake_claude,
        &[
            ("PATH", &darwin_path),
            ("FAKE_CLAUDE_MODE", "stream-verifier"),
        ],
    );
    assert!(
        !darwin.status.success(),
        "Darwin boxed-workspace must fail closed"
    );
    let darwin_out = format!(
        "{}{}",
        String::from_utf8_lossy(&darwin.stdout),
        String::from_utf8_lossy(&darwin.stderr)
    );
    assert!(!darwin_out.contains("PROC-ISOLATED"), "{darwin_out}");
    assert!(darwin_out.contains("Linux"), "{darwin_out}");
    assert!(darwin_out.contains("/proc"), "{darwin_out}");
    assert!(darwin_out.contains("Seatbelt"), "{darwin_out}");
    let darwin_axis3 = read_json(
        &dir.path()
            .join("darwin-out")
            .join("boxed-workspace")
            .join("axis3-confinement.json"),
    );
    assert_eq!(darwin_axis3["host_proc_exists"], false, "{darwin_axis3}");
    assert_eq!(darwin_axis3["proc_isolated"], false, "{darwin_axis3}");
    assert_eq!(darwin_axis3["passed"], false, "{darwin_axis3}");
}

#[test]
fn qualify_claude_resume_refuses_unignored_git_out_dir_and_accepts_gitignored_path() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());
    let repo = dir.path().join("checkout");
    std::fs::create_dir_all(&repo).unwrap();
    crate::git::git(&repo, &["init", "-q"]);
    write(&repo.join(".gitignore"), b"ignored-out/\n");

    let unignored = run_qualify_with_env(
        &repo,
        "boxed-workspace",
        "unignored-out",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "stream-verifier")],
    );
    assert_eq!(
        unignored.status.code(),
        Some(2),
        "unignored git --out-dir must exit 2: stderr={}",
        String::from_utf8_lossy(&unignored.stderr)
    );
    let unignored_err = String::from_utf8_lossy(&unignored.stderr);
    assert!(unignored_err.contains("unignored"), "{unignored_err}");
    assert!(unignored_err.contains("Git"), "{unignored_err}");

    let ignored = run_qualify_with_env(
        &repo,
        "boxed-workspace",
        "ignored-out",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "stream-verifier")],
    );
    assert!(
        ignored.status.success(),
        "gitignored --out-dir must be accepted: stderr={}",
        String::from_utf8_lossy(&ignored.stderr)
    );
}
