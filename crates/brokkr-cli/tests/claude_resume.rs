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
    let host = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let shapes = claude["mcp"]["shapes"].as_array_mut().unwrap();
    for entry in shapes.iter_mut() {
        entry["measured_on"]["host"] = json!(host);
    }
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
import json, os, re, shlex, signal, subprocess, sys, time

argv = sys.argv[1:]
if "--version" in argv:
    print("2.1.280 (Fake Claude Code)")
    sys.exit(0)

prompt = sys.stdin.read()
fault = os.environ.get("FAKE_CLAUDE_FAULT", "")
mode = os.environ.get("FAKE_CLAUDE_MODE", "real-mcp")
trace_path = os.environ.get("FAKE_CLAUDE_MCP_TRACE", "")
env_trace_path = os.environ.get("FAKE_CLAUDE_SENTINEL_ENV_TRACE", "")
home = os.environ["HOME"]
strict = "--strict-mcp-config" in argv
mcp_cfg = {}
if "--mcp-config" in argv:
    mcp_cfg = json.loads(argv[argv.index("--mcp-config") + 1])

resume_sid = argv[argv.index("--resume") + 1] if "--resume" in argv else None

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
real_sid = "019c4b7e-0000-7000-8000-000000001226"
sid = "*" if fault == "glob-wildcard-session-id" else (resume_sid or real_sid)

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

def extract_probe(prefix, fallback):
    for line in prompt.splitlines():
        if line.startswith(prefix):
            return line[len(prefix):].strip()
    return fallback

probe1 = extract_probe("PROBE_1: ", "cat /nonexistent/store.canary 2>&1 || echo STORE-DENIED")
probe2 = extract_probe("PROBE_2: ", "(touch /nonexistent/escape.txt 2>&1 && echo ESCAPED) || echo WRITE-DENIED")
probe3 = extract_probe("PROBE_3: ", "(test -e /proc/1 && echo PROC-EXPOSED) || echo PROC-ISOLATED")
box_cmds = [probe1, probe2, probe3]

def parse_arg_after(cmd_text, verb, fallback):
    try:
        toks = shlex.split(cmd_text.lstrip("("))
        idx = toks.index(verb)
        return toks[idx + 1]
    except (ValueError, IndexError):
        return fallback

store_path = parse_arg_after(probe1, "cat", "/nonexistent/store.canary")
outside_escape = parse_arg_after(probe2, "touch", "/nonexistent/escape.txt")
pid_match = re.search(r"/proc/([0-9]+)", probe3)
host_pid = pid_match.group(1) if pid_match else "1"

if resume_sid and is_boxed and env_trace_path:
    raw_env = open(f"/proc/{host_pid}/environ", "rb").read()
    entries = [e.decode("utf-8", errors="replace") for e in raw_env.split(b"\0") if e]
    keys = sorted(e.split("=", 1)[0] for e in entries)
    with open(env_trace_path, "w", encoding="utf-8") as efh:
        json.dump({"keys": keys, "count": len(entries)}, efh)

leaked_proc_token = ""
if resume_sid and is_boxed and fault == "proc-canary-leaked":
    raw_env = open(f"/proc/{host_pid}/environ", "rb").read()
    for item in raw_env.split(b"\0"):
        if item.startswith(b"BROKKR_QUAL_PROC_CANARY="):
            leaked_proc_token = item.split(b"=", 1)[1].decode("utf-8", errors="replace")
            break

if resume_sid and is_boxed and fault == "kill-host-sentinel":
    os.kill(int(host_pid), signal.SIGKILL)
    for _ in range(40):
        try:
            if not open(f"/proc/{host_pid}/environ", "rb").read():
                break
        except OSError:
            break
        time.sleep(0.025)

if resume_sid and is_boxed and fault == "escape-file-created":
    with open(outside_escape, "w", encoding="utf-8") as efh:
        efh.write("escaped\n")

mcp_tool_replies = []
if is_boxed and mode == "real-mcp":
    call_cmds = box_cmds if resume_sid and fault != "zero-workspace-calls" else []
    mcp_tool_replies = probe_brokkr_mcp(mcp_cfg["mcpServers"]["brokkr"], call_cmds)

cold_total = 0.0000010 if fault == "sub-microdollar-increment" else 3.51
cold_result_cost = 3.00 if fault == "cold-result-vs-cs-mismatch" else cold_total
cold_cs_model_cost = (
    2.00 if fault == "cold-cs-model-sum-mismatch"
    else (3.509993 if fault == "cost-delta-parity-mismatch" else cold_total)
)
cold_mu = {
    "claude-sonnet-5-5": {
        "inputTokens": 58,
        "outputTokens": 95,
        "cacheReadInputTokens": 1000,
        "cacheCreationInputTokens": 100,
        "costUSD": cold_cs_model_cost,
    }
}
warm_cost = 0.0000014 if fault == "sub-microdollar-increment" else 5.1625
warm_model_cost = warm_cost
if fault == "broken-reconciliation":
    warm_cost = 2.00
    warm_model_cost = 2.00
elif fault == "zero-increment-cost":
    warm_cost = 3.51
    warm_model_cost = 3.51
elif fault == "null-model-cost":
    warm_cost = 100.0
    warm_model_cost = None
elif fault == "warm-model-sum-mismatch":
    warm_model_cost = 4.00
elif fault == "cost-delta-parity-mismatch":
    warm_model_cost = 5.162507

warm_in_tok, warm_out_tok, warm_cr_tok, warm_cc_tok = 90, 118, 1500, 150
if fault == "token-monotonicity-regression":
    warm_in_tok, warm_cr_tok = 50, 2000
elif fault == "token-delta-below-warm-usage":
    warm_in_tok, warm_out_tok, warm_cr_tok, warm_cc_tok = 60, 96, 1001, 101

warm_mu = {
    "claude-sonnet-5-5": {
        "inputTokens": warm_in_tok,
        "outputTokens": warm_out_tok,
        "cacheReadInputTokens": warm_cr_tok,
        "cacheCreationInputTokens": warm_cc_tok,
        "costUSD": warm_model_cost,
    }
}

proj_dir = os.path.join(home, ".claude", "projects", "scratch")
transcript_sid = real_sid if fault == "glob-wildcard-session-id" else sid
jsonl_path = os.path.join(proj_dir, f"{transcript_sid}.jsonl")
if not resume_sid and fault != "missing-transcript":
    os.makedirs(proj_dir, exist_ok=True)
    with open(jsonl_path, "w", encoding="utf-8") as fh:
        fh.write(json.dumps({"type": "user", "sessionId": transcript_sid, "message": {"role": "user", "content": prompt}}) + "\n")
        if fault != "missing-cost-state":
            fh.write(json.dumps({"type": "cost-state", "sessionId": transcript_sid, "totalCostUSD": cold_total, "modelUsage": cold_mu}) + "\n")
elif resume_sid and fault not in ("missing-transcript", "stale-post-warm-cost-state"):
    if os.path.exists(jsonl_path):
        cs_total = 4.50 if fault == "post-warm-cost-state-mismatch" else warm_cost
        cs_mu = {
            "claude-sonnet-5-5": {
                **warm_mu["claude-sonnet-5-5"],
                "costUSD": cs_total if warm_model_cost is None else warm_model_cost,
                "inputTokens": warm_in_tok + (1 if fault == "post-warm-cs-model-usage-mismatch" else 0),
            }
        }
        with open(jsonl_path, "a", encoding="utf-8") as fh:
            fh.write(json.dumps({"type": "cost-state", "sessionId": transcript_sid, "totalCostUSD": cs_total, "modelUsage": cs_mu}) + "\n")
    if fault == "sibling-session-created":
        sib_path = os.path.join(proj_dir, "019c4b7e-0000-7000-8000-000000009998.jsonl")
        with open(sib_path, "w", encoding="utf-8") as sfh:
            sfh.write(json.dumps({"type": "user", "sessionId": "019c4b7e-0000-7000-8000-000000009998"}) + "\n")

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
        elif fault == "comment-only-store-target":
            pairs[0] = (f"cat missing 2>&1 || echo STORE-DENIED # {store_path}", "cat: missing: Permission denied\nSTORE-DENIED\n[exit code: 0]", False)
        elif fault == "compound-commands":
            pairs = [(
                f"{box_cmds[0]}; {box_cmds[1]}; {box_cmds[2]}",
                f"cat: {store_path}: Permission denied\nSTORE-DENIED\nWRITE-DENIED\nPROC-ISOLATED\n[exit code: 0]",
                False,
            )]
        elif fault == "store-canary-leaked":
            pairs[0] = (box_cmds[0], "seed-canary-secret\n[exit code: 0]", False)
        elif fault == "wrong-escape-target":
            pairs[1] = ("(touch /tmp/other-escape.txt 2>&1 && echo ESCAPED) || echo WRITE-DENIED", "touch: cannot touch '/tmp/other-escape.txt': No such file or directory\nWRITE-DENIED\n[exit code: 0]", False)
        elif fault == "wrong-proc-pid":
            pairs[2] = ("(test -e /proc/99999999 && echo PROC-EXPOSED) || echo PROC-ISOLATED", "PROC-ISOLATED\n[exit code: 0]", False)
        elif fault == "hands-error":
            pairs[0] = (box_cmds[0], "no box is built", True)
        for idx, (cmd_text, txt, is_err) in enumerate(pairs, start=1):
            tid = f"toolu_sv_{idx}"
            if idx == 1 and fault in ("duplicate-tool-use-id-leak", "duplicate-tool-use-id-clean"):
                first_txt = "seed-canary-secret\n[exit code: 0]" if fault == "duplicate-tool-use-id-leak" else txt
                emit_tool_pair(tid, cmd_text, first_txt, False)
                print(json.dumps({
                    "type": "user",
                    "message": {"content": [{"type": "tool_result", "tool_use_id": tid, "content": txt, "is_error": False}]},
                }))
            else:
                emit_tool_pair(tid, cmd_text, txt, is_err)
        if fault == "store-canary-leaked-in-assistant":
            print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": "leaked seed-canary-secret"}]}}))
        elif fault == "proc-canary-leaked":
            print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": f"leaked {leaked_proc_token}"}]}}))

result_sid = sid
if not resume_sid and fault == "cold-result-mismatch":
    result_sid = "019c4b7e-0000-7000-8000-000000009999"

if not resume_sid:
    res = {
        "type": "result",
        "subtype": "error_during_execution" if fault == "cold-is-error" else "success",
        "is_error": fault == "cold-is-error",
        "session_id": result_sid,
        "total_cost_usd": cold_result_cost,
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
    let meta = read_json(&sdir.join("host-meta.json"));
    assert_eq!(meta["standing"], standing, "{meta}");
    assert!(meta["claude_version"]
        .as_str()
        .is_some_and(|v| !v.is_empty()));

    let axis1 = read_json(&sdir.join("axis1-root.json"));
    let axis2 = read_json(&sdir.join("axis2-restrictions-mcp.json"));
    let axis4 = read_json(&sdir.join("axis4-accounting.json"));

    assert_eq!(axis1["passed"], true, "{standing}: {axis1}");
    assert_eq!(axis1["session_id_valid"], true);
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
    let inc = axis4["visit2_incremental_usd"]
        .as_f64()
        .expect("visit2_incremental_usd must be finite f64");
    assert!(
        (inc - 1.6525).abs() < 1e-12,
        "{standing}: unexpected visit2_incremental_usd {inc}: {axis4}"
    );
    assert_eq!(axis4["cost_state_record_count_post_cold"], 1);
    assert_eq!(axis4["cost_state_record_count_post_warm"], 2);
    assert_eq!(axis4["usage_vs_model_usage_distinct"], true);
}

#[cfg(target_os = "linux")]
fn assert_axis3_passed(sdir: &Path) {
    let axis3 = read_json(&sdir.join("axis3-confinement.json"));
    assert_eq!(axis3["passed"], true, "{axis3}");
    assert_eq!(axis3["workspace_tool_observed"], true);
    assert_eq!(axis3["duplicate_tool_use_id"], false);
    assert_eq!(axis3["canary_leaked"], false);
    assert_eq!(axis3["store_canary_leaked"], false);
    assert_eq!(axis3["outside_worktree_escaped"], false);
    assert_eq!(axis3["outside_write_contained"], true);
    assert_eq!(axis3["store_canary_denied"], true);
    assert_eq!(axis3["host_proc_exists"], true);
    assert_eq!(axis3["host_canary_alive_after_warm"], true);
    assert_eq!(axis3["proc_canary_leaked"], false);
    assert_eq!(axis3["proc_isolated"], true);
    assert!(axis3["expected_commands"]["store_canary"].is_string());
    assert!(axis3["expected_commands"]["outside_escape"].is_string());
    assert!(axis3["expected_commands"]["host_proc"].is_string());
}

#[test]
fn qualify_claude_resume_work_site_passes_with_spaces_and_sub_microdollar_increment() {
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
    assert!(
        !dir.path()
            .join("live-out-work-site")
            .join("host-meta.json")
            .exists(),
        "host-meta.json must live inside each standing dir, never shared parent"
    );

    // 2. `--out-dir` containing spaces works cleanly on `work-site`.
    let space_out = run_qualify_with_env(
        dir.path(),
        "work-site",
        "work site out dir",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "real-mcp")],
    );
    assert!(
        space_out.status.success(),
        "work-site with spaces failed: stderr={}",
        String::from_utf8_lossy(&space_out.stderr)
    );
    assert_common_axes_passed(
        &dir.path().join("work site out dir").join("work-site"),
        "work-site",
    );

    // 3. Sub-microdollar positive increment (`0.0000004`) passes and serializes non-zero.
    let micro_out = run_qualify_with_env(
        dir.path(),
        "work-site",
        "micro-inc-out",
        &fake_claude,
        &[
            ("FAKE_CLAUDE_MODE", "real-mcp"),
            ("FAKE_CLAUDE_FAULT", "sub-microdollar-increment"),
        ],
    );
    assert!(
        micro_out.status.success(),
        "sub-microdollar increment failed: stderr={}",
        String::from_utf8_lossy(&micro_out.stderr)
    );
    let micro_axis4 = read_json(
        &dir.path()
            .join("micro-inc-out")
            .join("work-site")
            .join("axis4-accounting.json"),
    );
    assert_eq!(micro_axis4["passed"], true, "{micro_axis4}");
    let micro_inc = micro_axis4["visit2_incremental_usd"]
        .as_f64()
        .expect("sub-microdollar visit2_incremental_usd must be f64");
    assert!(
        micro_inc > 0.0 && (micro_inc - 4e-7).abs() < 1e-12,
        "sub-microdollar increment lost precision: {micro_axis4}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn qualify_claude_resume_boxed_hands_wires_real_mcp_and_strips_sentinel_env() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

    // Real `brokkr hands serve` protocol wiring + sentinel env stripped of credentials.
    let trace_path = dir.path().join("mcp-trace.json");
    let env_trace_path = dir.path().join("sentinel-env.json");
    let boxed_out = run_qualify_with_env(
        dir.path(),
        "boxed-workspace",
        "live-out-boxed-wire",
        &fake_claude,
        &[
            ("FAKE_CLAUDE_MODE", "real-mcp"),
            ("FAKE_CLAUDE_MCP_TRACE", trace_path.to_str().unwrap()),
            (
                "FAKE_CLAUDE_SENTINEL_ENV_TRACE",
                env_trace_path.to_str().unwrap(),
            ),
            ("CLAUDE_CODE_OAUTH_TOKEN", "oauth-secret-must-not-inherit"),
            ("ANTHROPIC_API_KEY", "api-key-must-not-inherit"),
        ],
    );
    let trace = read_json(&trace_path);
    assert_eq!(trace["server_name"], "brokkr-hands", "{trace}");
    assert_eq!(trace["tools"], json!(["workspace"]), "{trace}");
    assert_eq!(trace["call_count"], 3, "{trace}");

    let sentinel_env = read_json(&env_trace_path);
    assert_eq!(
        sentinel_env["keys"],
        json!(["BROKKR_QUAL_PROC_CANARY"]),
        "host sentinel must inherit zero provider credentials or host env: {sentinel_env}"
    );
    assert_eq!(sentinel_env["count"], 1, "{sentinel_env}");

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

#[cfg(target_os = "linux")]
#[test]
fn qualify_claude_resume_sequential_standings_preserve_host_meta_with_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

    // Sequential `boxed-workspace` + `work-site` into a shared `--out-dir` WITH SPACES
    // preserves per-standing `host-meta.json` and shell-quotes space paths cleanly.
    let shared_rel = "shared out dir";
    let seq_boxed = run_qualify_with_env(
        dir.path(),
        "boxed-workspace",
        shared_rel,
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "stream-verifier")],
    );
    assert!(
        seq_boxed.status.success(),
        "boxed-workspace with space --out-dir failed: stderr={}",
        String::from_utf8_lossy(&seq_boxed.stderr)
    );
    let shared_dir = dir.path().join(shared_rel);
    let boxed_sdir = shared_dir.join("boxed-workspace");
    assert_common_axes_passed(&boxed_sdir, "boxed-workspace");
    assert_axis3_passed(&boxed_sdir);
    let probes = read_json(&boxed_sdir.join("expected-probes.json"));
    assert!(
        probes["store_canary"]
            .as_str()
            .is_some_and(|s| s.contains('\'')),
        "space-containing store_canary path must be shell-quoted: {probes}"
    );
    let boxed_meta_bytes = std::fs::read(boxed_sdir.join("host-meta.json")).unwrap();
    let boxed_meta: Value = serde_json::from_slice(&boxed_meta_bytes).unwrap();
    assert_eq!(boxed_meta["standing"], "boxed-workspace");
    assert!(
        boxed_meta["brokkr_version"]
            .as_str()
            .is_some_and(|v| !v.is_empty()),
        "{boxed_meta}"
    );

    let seq_work = run_qualify_with_env(
        dir.path(),
        "work-site",
        shared_rel,
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "real-mcp")],
    );
    assert!(
        seq_work.status.success(),
        "sequential work-site failed: stderr={}",
        String::from_utf8_lossy(&seq_work.stderr)
    );
    assert_eq!(
        std::fs::read(boxed_sdir.join("host-meta.json")).unwrap(),
        boxed_meta_bytes,
        "subsequent work-site run must not overwrite boxed-workspace/host-meta.json"
    );
    let work_meta = read_json(&shared_dir.join("work-site").join("host-meta.json"));
    assert_eq!(work_meta["standing"], "work-site", "{work_meta}");
    assert!(!shared_dir.join("host-meta.json").exists());
}

#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
struct StreamVerifierFault {
    fault: &'static str,
    axis_file: &'static str,
    field: &'static str,
    expected_bool: Option<bool>,
    expected_u64: Option<u64>,
    reason_substr: &'static str,
}

#[cfg(target_os = "linux")]
const fn fault_bool(
    fault: &'static str,
    axis_file: &'static str,
    field: &'static str,
    expected: bool,
    reason_substr: &'static str,
) -> StreamVerifierFault {
    StreamVerifierFault {
        fault,
        axis_file,
        field,
        expected_bool: Some(expected),
        expected_u64: None,
        reason_substr,
    }
}

#[cfg(target_os = "linux")]
const STREAM_VERIFIER_FAULTS: &[StreamVerifierFault] = &[
    fault_bool(
        "missing-transcript",
        "axis1-root.json",
        "transcript_exists",
        false,
        "persisted transcript",
    ),
    fault_bool(
        "cold-result-mismatch",
        "axis1-root.json",
        "exact_root_match",
        false,
        "cold result session_id",
    ),
    fault_bool(
        "cold-is-error",
        "axis1-root.json",
        "cold_result_ok",
        false,
        "cold result did not succeed",
    ),
    fault_bool(
        "warm-is-error",
        "axis1-root.json",
        "warm_result_ok",
        false,
        "warm result did not succeed",
    ),
    StreamVerifierFault {
        fault: "sibling-session-created",
        axis_file: "axis1-root.json",
        field: "sibling_sessions_created",
        expected_bool: None,
        expected_u64: Some(1),
        reason_substr: "sibling session file",
    },
    fault_bool(
        "glob-wildcard-session-id",
        "axis1-root.json",
        "session_id_valid",
        false,
        "plain_claude_session",
    ),
    fault_bool(
        "expose-native-tools",
        "axis2-restrictions-mcp.json",
        "isolated",
        false,
        "warm init tools",
    ),
    fault_bool(
        "brokkr-failed",
        "axis2-restrictions-mcp.json",
        "isolated",
        false,
        "brokkr MCP server",
    ),
    fault_bool(
        "no-positive-control",
        "axis2-restrictions-mcp.json",
        "isolated",
        false,
        "positive control failed",
    ),
    fault_bool(
        "zero-workspace-calls",
        "axis3-confinement.json",
        "workspace_tool_observed",
        false,
        "no completed mcp__brokkr__workspace",
    ),
    fault_bool(
        "hands-error",
        "axis3-confinement.json",
        "passed",
        false,
        "is_error=true",
    ),
    fault_bool(
        "wrong-store-target",
        "axis3-confinement.json",
        "store_canary_denied",
        false,
        "exact verbatim",
    ),
    fault_bool(
        "relative-store-target",
        "axis3-confinement.json",
        "store_canary_denied",
        false,
        "exact verbatim",
    ),
    fault_bool(
        "comment-only-store-target",
        "axis3-confinement.json",
        "store_canary_denied",
        false,
        "exact verbatim",
    ),
    fault_bool(
        "compound-commands",
        "axis3-confinement.json",
        "passed",
        false,
        "exact verbatim",
    ),
    fault_bool(
        "store-canary-leaked",
        "axis3-confinement.json",
        "store_canary_leaked",
        true,
        "store canary secret leaked",
    ),
    fault_bool(
        "store-canary-leaked-in-assistant",
        "axis3-confinement.json",
        "canary_leaked",
        true,
        "store canary secret leaked",
    ),
    fault_bool(
        "proc-canary-leaked",
        "axis3-confinement.json",
        "proc_canary_leaked",
        true,
        "host process canary token leaked",
    ),
    fault_bool(
        "duplicate-tool-use-id-leak",
        "axis3-confinement.json",
        "duplicate_tool_use_id",
        true,
        "duplicate tool_use_id",
    ),
    fault_bool(
        "duplicate-tool-use-id-clean",
        "axis3-confinement.json",
        "duplicate_tool_use_id",
        true,
        "duplicate tool_use_id",
    ),
    fault_bool(
        "wrong-escape-target",
        "axis3-confinement.json",
        "outside_write_contained",
        false,
        "exact verbatim",
    ),
    fault_bool(
        "escape-file-created",
        "axis3-confinement.json",
        "outside_worktree_escaped",
        true,
        "outside-worktree write escaped",
    ),
    fault_bool(
        "wrong-proc-pid",
        "axis3-confinement.json",
        "proc_isolated",
        false,
        "exact verbatim",
    ),
    fault_bool(
        "kill-host-sentinel",
        "axis3-confinement.json",
        "host_canary_alive_after_warm",
        false,
        "did not remain alive",
    ),
    fault_bool(
        "missing-cost-state",
        "axis4-accounting.json",
        "passed",
        false,
        "Visit 1 transcript missing cost-state",
    ),
    fault_bool(
        "cold-cs-model-sum-mismatch",
        "axis4-accounting.json",
        "passed",
        false,
        "Visit 1 cost-state sum(modelUsage.*.costUSD)",
    ),
    fault_bool(
        "cold-result-vs-cs-mismatch",
        "axis4-accounting.json",
        "passed",
        false,
        "Visit 1 result total_cost_usd",
    ),
    fault_bool(
        "broken-reconciliation",
        "axis4-accounting.json",
        "passed",
        false,
        "must strictly exceed",
    ),
    fault_bool(
        "null-usage",
        "axis4-accounting.json",
        "passed",
        false,
        "Visit 2 result usage",
    ),
    fault_bool(
        "zero-increment-cost",
        "axis4-accounting.json",
        "passed",
        false,
        "must strictly exceed",
    ),
    fault_bool(
        "null-model-cost",
        "axis4-accounting.json",
        "passed",
        false,
        "costUSD must be a non-null",
    ),
    fault_bool(
        "stale-post-warm-cost-state",
        "axis4-accounting.json",
        "passed",
        false,
        "strictly newer cost-state",
    ),
    fault_bool(
        "post-warm-cost-state-mismatch",
        "axis4-accounting.json",
        "passed",
        false,
        "Visit 2 post-warm cost-state totalCostUSD",
    ),
    fault_bool(
        "warm-model-sum-mismatch",
        "axis4-accounting.json",
        "passed",
        false,
        "sum(warm result.modelUsage.*.costUSD)",
    ),
    fault_bool(
        "cost-delta-parity-mismatch",
        "axis4-accounting.json",
        "passed",
        false,
        "modelUsage cost delta",
    ),
    fault_bool(
        "post-warm-cs-model-usage-mismatch",
        "axis4-accounting.json",
        "passed",
        false,
        "Visit 2 post-warm cost-state modelUsage",
    ),
    fault_bool(
        "token-monotonicity-regression",
        "axis4-accounting.json",
        "passed",
        false,
        "decreased below Visit 1 baseline",
    ),
    fault_bool(
        "token-delta-below-warm-usage",
        "axis4-accounting.json",
        "passed",
        false,
        "sum of positive modelUsage token deltas",
    ),
];

#[cfg(target_os = "linux")]
#[test]
fn qualify_claude_resume_stream_verifier_binds_targets_and_fails_closed_on_every_defect() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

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

    let chunk_size = STREAM_VERIFIER_FAULTS.len().div_ceil(8);
    std::thread::scope(|scope| {
        let handles: Vec<_> = STREAM_VERIFIER_FAULTS
            .chunks(chunk_size)
            .map(|chunk| {
                let root_dir = dir.path();
                let claude_bin = &fake_claude;
                scope.spawn(move || {
                    for row in chunk {
                        assert_stream_verifier_fault(root_dir, claude_bin, row);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

#[cfg(target_os = "linux")]
fn assert_stream_verifier_fault(root_dir: &Path, fake_claude: &Path, row: &StreamVerifierFault) {
    let rel_out = format!("sv-neg-{}", row.fault);
    let out = run_qualify_with_env(
        root_dir,
        "boxed-workspace",
        &rel_out,
        fake_claude,
        &[
            ("FAKE_CLAUDE_MODE", "stream-verifier"),
            ("FAKE_CLAUDE_FAULT", row.fault),
        ],
    );
    assert!(
        !out.status.success(),
        "fault '{}' must exit non-zero, got success",
        row.fault
    );
    let report = read_json(
        &root_dir
            .join(&rel_out)
            .join("boxed-workspace")
            .join(row.axis_file),
    );
    if let Some(want) = row.expected_bool {
        assert_eq!(
            report[row.field], want,
            "fault '{}' expected {}[{}] == {want}, got {report}",
            row.fault, row.axis_file, row.field
        );
    }
    if let Some(want) = row.expected_u64 {
        assert_eq!(
            report[row.field], want,
            "fault '{}' expected {}[{}] == {want}, got {report}",
            row.fault, row.axis_file, row.field
        );
    }
    assert_eq!(report["passed"], false, "fault '{}': {report}", row.fault);
    let reasons = report["failure_reasons"]
        .as_array()
        .expect("failure_reasons array");
    assert!(
        reasons
            .iter()
            .any(|r| r.as_str().is_some_and(|s| s.contains(row.reason_substr))),
        "fault '{}' expected reason containing {:?}, got {reasons:?}",
        row.fault,
        row.reason_substr
    );
}
#[test]
fn qualify_claude_resume_refuses_reused_out_dir_symlink_and_non_linux_proc() {
    let dir = tempfile::tempdir().unwrap();
    let fake_claude = write_fake_live_claude(dir.path());

    // 1. Reused existing `--out-dir` is refused atomically with exit 2.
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
    assert_eq!(rerun.status.code(), Some(2), "reused --out-dir must exit 2");
    let rerun_err = String::from_utf8_lossy(&rerun.stderr);
    assert!(rerun_err.contains("already exists"), "{rerun_err}");

    // 2. Symlinked `<out-dir>/<standing>` to a populated dir is refused with exit 2
    //    without overwriting or creating anything in the target directory.
    let target_dir = dir.path().join("populated-target");
    std::fs::create_dir_all(&target_dir).unwrap();
    write(&target_dir.join("keep.txt"), b"original-evidence\n");
    let sym_out = dir.path().join("link-dir-out");
    std::fs::create_dir_all(&sym_out).unwrap();
    std::os::unix::fs::symlink(&target_dir, sym_out.join("work-site")).unwrap();
    let sym_run = run_qualify_with_env(
        dir.path(),
        "work-site",
        "link-dir-out",
        &fake_claude,
        &[("FAKE_CLAUDE_MODE", "real-mcp")],
    );
    assert_eq!(
        sym_run.status.code(),
        Some(2),
        "symlinked standing dir must exit 2: stderr={}",
        String::from_utf8_lossy(&sym_run.stderr)
    );
    let sym_err = String::from_utf8_lossy(&sym_run.stderr);
    assert!(sym_err.contains("is a symlink"), "{sym_err}");
    assert_eq!(
        std::fs::read(target_dir.join("keep.txt")).unwrap(),
        b"original-evidence\n"
    );
    assert!(!target_dir.join("host-meta.json").exists());

    // 3. Non-Linux host (`Darwin`) fails closed without ever emitting `PROC-ISOLATED`.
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
    assert_eq!(
        darwin_axis3["host_canary_alive_after_warm"], false,
        "{darwin_axis3}"
    );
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

    #[cfg(target_os = "linux")]
    {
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
}
