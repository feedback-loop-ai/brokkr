#![cfg(unix)]

//! Hermetic end-to-end `Engine` + `ClaudeDriver` reforge re-entry proofs for
//! both `boxed-workspace` and `work-site` standings, plus the fail-closed
//! cross-standing decline check (#226; decision 0056; decision 0042 R2).

use std::path::{Path, PathBuf};

use brokkr_store::Store;
use serde_json::{json, Value};

use crate::qoder_driver::{checkpoints, root, write, write_mode};

const VERSION: &str = "2.1.280";
/// A later release of [`VERSION`]'s major, installed after Visit 1.
const LATER: &str = "2.1.356";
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

/// What the harness is by the time the reforge rejoins.
#[derive(Clone, Copy, PartialEq)]
enum Harness {
    /// The measured release throughout, whose shape declares no range.
    Measured,
    /// [`LATER`] from the review on, under a shape that declares the range.
    Later,
    /// [`Harness::Later`], and its first `--resume` lists a native tool.
    LaterDrifting,
}

fn supported_shape(boundaries: &[&str], hands: &str, harness: Harness) -> Value {
    let mut shape = json!({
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
    });
    if harness != Harness::Measured {
        shape["identity"]["semver_compatible"] = json!(true);
    }
    shape
}

fn write_adapters(root: &Path, enabled: SupportedShapes, harness: Harness) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut claude: Value =
        serde_json::from_slice(&std::fs::read(repo.join("adapters/claude.json")).unwrap()).unwrap();
    let (shape_name, other_name) = match enabled {
        SupportedShapes::BoxedWorkspace => ("boxed-workspace", "work-site"),
        SupportedShapes::WorkSite => ("work-site", "boxed-workspace"),
    };
    let matching: Vec<brokkr_protocol::adapter_data::ClaudeRejoinStanding> =
        brokkr_protocol::adapter_data::CLAUDE_REJOIN_STANDINGS
            .into_iter()
            .filter(|standing| standing.resume_shape() == shape_name)
            .collect();
    assert!(!matching.is_empty(), "unknown Claude shape: {shape_name}");
    let boundaries: Vec<&str> = matching.iter().map(|s| s.boundary_word()).collect();
    let hands = matching[0].hands_word();
    claude["resume"][shape_name] = supported_shape(&boundaries, hands, harness);
    // Keep the non-selected shape unmeasured so single-shape and cross-standing
    // tests isolate one standing at a time even when shipped claude.json supports both.
    let other_standings: Vec<brokkr_protocol::adapter_data::ClaudeRejoinStanding> =
        brokkr_protocol::adapter_data::CLAUDE_REJOIN_STANDINGS
            .into_iter()
            .filter(|standing| standing.resume_shape() == other_name)
            .collect();
    let other_boundaries: Vec<&str> = other_standings.iter().map(|s| s.boundary_word()).collect();
    claude["resume"][other_name] = json!({
        "status": "unmeasured",
        "identity": {"unknown": "disabled in single-shape test fixture"},
        "classes": ["work"],
        "boundaries": other_boundaries,
        "hands": other_standings[0].hands_word(),
        "reason": "disabled in single-shape test fixture"
    });
    let host = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let shapes = claude["mcp"]["shapes"].as_array_mut().unwrap();
    shapes.retain(|entry| !entry["invocation"].is_object());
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
    harness: Harness,
) -> PathBuf {
    write_adapters(root, enabled, harness);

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
/// `review(clean)`. Under [`Harness::LaterDrifting`] the call after the review
/// lists `Bash` and hangs, and the next one plays Visit 2 in its place.
fn fake_versioned_claude(root: &Path, harness: Harness) -> PathBuf {
    let (later, drifts) = match harness {
        Harness::Measured => (VERSION, "no"),
        Harness::Later => (LATER, "no"),
        Harness::LaterDrifting => (LATER, "yes"),
    };
    let script = format!(
        r#"#!/bin/sh
set -eu
root_dir=${{0%/*}}
count_file="$root_dir/call.count"
if [ "${{1:-}}" = "--version" ]; then
  if [ -f "$count_file" ]; then ver='{later}'; else ver='{ver}'; fi
  printf '%s (Claude Code)\n' "$ver"
  exit 0
fi
n=0
if [ -f "$count_file" ]; then
  n=$(cat "$count_file")
fi
n=$((n + 1))
printf '%s' "$n" > "$count_file"
printf '%s\n' "$@" > "$root_dir/argv-$n.log"
prompt=$(cat)
marker='to exactly this file:

    '
before="${{marker}}${{root_dir}}/"
after='

with the shape:'
case "$prompt" in
  *"$before"*) rest=${{prompt##*"$before"}} ;;
  *) printf 'missing result target in prompt\n' >&2; exit 2 ;;
esac
case "$rest" in
  *"$marker"*) printf 'missing result target in prompt\n' >&2; exit 2 ;;
  *"$after"*) rel=${{rest%%"$after"*}} ;;
  *) printf 'missing result target in prompt\n' >&2; exit 2 ;;
esac
[ -n "$rel" ] || {{ printf 'missing result target in prompt\n' >&2; exit 2; }}
target="${{root_dir}}/${{rel}}"
servers='"mcp_servers":[{{"name":"brokkr","status":"connected"}}]'
if [ '{drifts}' = yes ] && [ "$n" -ge 3 ]; then
  if [ "$n" = 3 ]; then
    printf '{{"type":"system","subtype":"init","session_id":"{impl_sid}","model":"claude-opus-5-5",%s,"tools":["mcp__brokkr__workspace","Bash"]}}\n' "$servers"
    sleep 20
    : > "$root_dir/ran-past-drift"
    exit 0
  fi
  n=$((n - 1))
fi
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
    printf '{{"type":"system","subtype":"init","session_id":"{impl_sid}","model":"claude-opus-5-5",%s,"tools":["mcp__brokkr__workspace"]}}\n' "$servers"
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
        impl_sid = IMPL_SESSION,
        gate1 = GATE_SESSION_1,
        gate2 = GATE_SESSION_2,
    );
    let bin = root.join("claude");
    write_mode(&bin, script.as_bytes(), 0o755);
    bin
}

fn stage_bwrap(root: &Path, bwrap: &Path, cwd: &Path) -> PathBuf {
    let dir = root.join("bwrap-bin");
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("bwrap");
    std::os::unix::fs::symlink(cwd.join(bwrap), &link).unwrap();
    link
}

fn drive_claude_reforge(
    root: &Path,
    boxed: bool,
    boundary: &str,
    enabled: SupportedShapes,
    harness: Harness,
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

    let recipe = build_reforge_world(root, &work, boxed, boundary, enabled, harness);
    let bin = fake_versioned_claude(root, harness);
    let db = root.join("forge.db");
    let realms = root.join("realms.json");
    let search_path = if boxed {
        let bwrap = brokkr_hands::hands::require_bwrap()
            .expect("boxed namespace proof requires `bwrap` on PATH");
        let cwd = std::env::current_dir().expect("current_dir");
        stage_bwrap(root, &bwrap, &cwd);
        "bwrap-bin:/usr/bin:/bin"
    } else {
        "/usr/bin:/bin"
    };

    let paths = [&recipe, &realms, &db, &work].map(|path| path.to_str().unwrap());
    let [recipe, realms, db, work] = paths;
    let brokkr = |args: &[&str], code: i32| {
        let output = crate::engine::brokkr_in(root, args)
            .env("BROKKR_CLAUDE_BIN", &bin)
            .env("PATH", search_path)
            .output()
            .expect("brokkr executes");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(
            output.status.code(),
            Some(code),
            "brokkr {args:?}\nstdout:\n{}\nstderr:\n{stderr}",
            String::from_utf8_lossy(&output.stdout),
        );
        stderr
    };
    let site = [
        "--bundle",
        recipe,
        "--realms",
        realms,
        "--db",
        db,
        "--repo",
        work,
        "--no-view",
    ];
    let run = [&["run", "--feature", "claude-reforge"][..], &site].concat();
    if harness == Harness::LaterDrifting {
        // The stopped command may have acted, so the run parks on it.
        let stderr = brokkr(&run, 2);
        assert!(
            stderr.contains(
                "the rejoin was stopped and its session will not be offered again: the resumed \
                 session's init lists the tool 'Bash', which the boxed seat does not hold"
            ),
            "{stderr}"
        );
        let retry = ["runs", "operator", "retry", "--run", "latest"];
        let retry = [&retry[..], &["--reason", "start cold", "--db", db]].concat();
        brokkr(&retry, 0);
        brokkr(&[&["resume", "--run", "latest"][..], &site].concat(), 0);
    } else {
        brokkr(&run, 0);
    }

    let store = Store::open(Path::new(db)).unwrap();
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

fn assert_reforge_cycle(boxed: bool, boundary: &str, enabled: SupportedShapes, harness: Harness) {
    let (_home, root) = root();
    let events = drive_claude_reforge(&root, boxed, boundary, enabled, harness);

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
    // The journal says when a rejoin stood on semver and not a measurement.
    let (installed, note) = match harness {
        Harness::Measured => (VERSION, Value::Null),
        Harness::Later | Harness::LaterDrifting => (
            LATER,
            json!("unmeasured harness 2.1.356 (measured 2.1.280, root 2.1.280)"),
        ),
    };
    assert_eq!(starts[2]["root_session"]["harness_version"], installed);
    assert_eq!(starts[2]["step_name"], note);
    assert_eq!(starts[0]["step_name"], Value::Null);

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

#[cfg(target_os = "linux")]
fn assert_boxed_reforge(harness: Harness) {
    assert_reforge_cycle(true, "namespace", SupportedShapes::BoxedWorkspace, harness);
}

#[cfg(target_os = "linux")]
#[test]
fn boxed_claude_reforge_rejoins_reimposes_restrictions_keeps_gate_blind_and_reconciles_cost() {
    assert_boxed_reforge(Harness::Measured);
}

/// #1240: a CLI that updated within its major between the visits still
/// rejoins under a shape that declares the range, on the cold argv, with exact
/// deltas, and the journaled launch row names the versions.
#[cfg(target_os = "linux")]
#[test]
fn boxed_claude_reforge_rejoins_on_a_later_release_of_the_declared_major() {
    assert_boxed_reforge(Harness::Later);
}

/// #1240: a later release that drops the box's `--tools` on `--resume` is
/// stopped at its init and its root retracted, so the run parks and the
/// operator's retry starts cold.
#[cfg(target_os = "linux")]
#[test]
fn boxed_claude_rejoin_that_lists_a_native_tool_is_stopped_and_its_retry_is_cold() {
    let (_home, root) = root();
    let events = drive_claude_reforge(
        &root,
        true,
        "namespace",
        SupportedShapes::BoxedWorkspace,
        Harness::LaterDrifting,
    );

    let kinds = |kind: &str| events.iter().filter(|event| event["type"] == kind).count();
    assert_eq!(kinds("effect/indeterminate"), 1);
    assert_eq!(kinds("effect/succeeded"), 4);
    assert!(!root.join("ran-past-drift").exists());

    let retracted: Vec<&Value> = checkpoints(&events)
        .into_iter()
        .filter(|row| row["root_session"]["persistent"] == false)
        .collect();
    assert_eq!(retracted.len(), 1, "{retracted:?}");
    assert_eq!(retracted[0]["root_session"]["id"], IMPL_SESSION);

    // Visit 1, review, the retry and the second review: the stopped rejoin
    // began no turn, so it has no launch row.
    let starts = started_rows(&events);
    let launches: Vec<&Value> = starts.iter().map(|row| &row["launch"]).collect();
    assert_eq!(launches, ["cold", "cold", "cold", "cold"]);
    assert!(starts[2].get("resume_refusal").is_none(), "{:?}", starts[2]);
    let resumes = |call| read_argv(&root, call).iter().any(|arg| arg == "--resume");
    assert_eq!([3, 4].map(resumes), [true, false]);
}

#[test]
fn unboxed_claude_reforge_rejoins_on_work_site_and_reconciles_cost() {
    assert_reforge_cycle(
        false,
        "namespace",
        SupportedShapes::WorkSite,
        Harness::Measured,
    );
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
    let cases: &[(&str, bool, SupportedShapes)] = &[
        #[cfg(target_os = "linux")]
        ("boxed-with-only-work-site", true, SupportedShapes::WorkSite),
        (
            "unboxed-with-only-boxed-workspace",
            false,
            SupportedShapes::BoxedWorkspace,
        ),
    ];
    for &(label, boxed, enabled) in cases {
        let (_home, root) = root();
        let events = drive_claude_reforge(&root, boxed, "namespace", enabled, Harness::Measured);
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
fn fake_versioned_claude_handles_special_bytes_in_root_path() {
    use std::ffi::OsStr;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::process::{Command, Stdio};

    let (_home, base) = root();
    // macOS APFS rejects invalid UTF-8 filenames, so include raw 0xff on Linux
    // alongside apostrophe, glob/backslash, opening/closing delimiters, and newlines.
    let prefix: &[u8] = if cfg!(target_os = "linux") {
        b"tmp'quoted-[a]\\\xff"
    } else {
        b"tmp'quoted-[a]\\"
    };
    let before: &[u8] = b"to exactly this file:\n\n    ";
    let after: &[u8] = b"\n\nwith the shape:\n";
    let dir_bytes = [prefix, after, before, b"\nends-in-nl\n"].concat();
    let quoted_root = base.join(OsStr::from_bytes(&dir_bytes));
    let truncated = base.join(OsStr::from_bytes(prefix));
    let target = quoted_root.join("result.json");
    let realms_decoy = quoted_root.join("realms.json");
    let fake_home = quoted_root.join("home");
    std::fs::create_dir_all(&fake_home).unwrap();
    write(&realms_decoy, b"untouched\n");
    let bin = fake_versioned_claude(&quoted_root, Harness::Measured);
    let run_fake = |prompt: &[u8]| {
        let mut child = Command::new("/bin/sh")
            .arg(&bin)
            .args(["--model", "claude-opus-5-5"])
            .current_dir(&fake_home)
            .env("HOME", &fake_home)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fake claude");
        child.stdin.as_mut().unwrap().write_all(prompt).unwrap();
        drop(child.stdin.take());
        child.wait_with_output().expect("wait fake claude")
    };

    let footer = |p: &Path| [before, p.as_os_str().as_bytes(), after].concat();
    let prompt = [
        b"Read realms:\n    ".as_slice(),
        realms_decoy.as_os_str().as_bytes(),
        b"\n",
        &footer(&realms_decoy),
        &footer(&target),
        after,
        b"trailing\n",
    ]
    .concat();

    let out = run_fake(&prompt);
    assert!(
        out.status.success(),
        "fake claude failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let count = std::fs::read_to_string(quoted_root.join("call.count")).unwrap();
    assert_eq!(count, "1");
    assert_eq!(read_argv(&quoted_root, 1), ["--model", "claude-opus-5-5"]);
    let body: Value = serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    assert_eq!(body, json!({"result": "complete", "notes": "visit 1 done"}));
    assert_eq!(std::fs::read(&realms_decoy).unwrap(), b"untouched\n");
    assert!(!truncated.exists(), "truncated sibling must not exist");

    std::fs::remove_dir_all(fake_home.join(".claude")).unwrap();
    let root_bytes = quoted_root.as_os_str().as_bytes();
    let dangling = quoted_root.join("dangling.json");
    let bad_prompts = [
        [b"decoy.json".as_slice(), after].concat(),
        [b"    ".as_slice(), root_bytes, b"/unmarked.json", after].concat(),
        footer(Path::new("relative.json")),
        [footer(&realms_decoy), footer(Path::new("relative.json"))].concat(),
        [before, dangling.as_os_str().as_bytes(), b"\n"].concat(),
        [before, root_bytes, b"/", after, after].concat(),
    ];
    for bad_prompt in &bad_prompts {
        let _ = std::fs::remove_file(quoted_root.join("call.count"));
        let bad = run_fake(bad_prompt);
        assert_eq!(bad.status.code(), Some(2));
        assert_eq!(bad.stderr, b"missing result target in prompt\n");
    }
    assert_eq!(std::fs::read(&realms_decoy).unwrap(), b"untouched\n");
    assert!(!fake_home.join(".claude").exists());
    for name in [
        "decoy.json",
        "unmarked.json",
        "relative.json",
        "dangling.json",
    ] {
        assert!(!quoted_root.join(name).exists(), "{name} must not exist");
    }
    assert!(!fake_home.join("relative.json").exists());
}

#[test]
fn stage_bwrap_resolves_absolute_relative_bare_and_colon_paths() {
    let (_home, scratch) = root();
    for (idx, (bwrap, cwd, expected)) in [
        ("/usr/local/bin/bwrap", "/work", "/usr/local/bin/bwrap"),
        ("rel-bin/bwrap", "/work:local", "/work:local/rel-bin/bwrap"),
        ("bwrap", "/work:local", "/work:local/bwrap"),
    ]
    .into_iter()
    .enumerate()
    {
        let case_root = scratch.join(format!("case-{idx}"));
        let link = stage_bwrap(&case_root, Path::new(bwrap), Path::new(cwd));
        assert_eq!(link, case_root.join("bwrap-bin/bwrap"));
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            PathBuf::from(expected),
            "bwrap={bwrap}, cwd={cwd}"
        );
    }

    let cwd_colon = scratch.join("cwd:colon");
    let real_bwrap = cwd_colon.join("rel-bin/bwrap");
    write_mode(&real_bwrap, b"#!/bin/sh\n", 0o755);
    let root_colon = scratch.join("root:colon");
    let link = stage_bwrap(&root_colon, Path::new("rel-bin/bwrap"), &cwd_colon);
    assert_eq!(link, root_colon.join("bwrap-bin/bwrap"));
    assert_eq!(std::fs::read_link(&link).unwrap(), real_bwrap);
    assert!(
        link.is_file(),
        "staged symlink into colon-containing checkout must resolve as a file"
    );
}
