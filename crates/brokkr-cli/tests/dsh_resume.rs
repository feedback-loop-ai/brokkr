#![cfg(target_os = "linux")]

//! Hermetic end-to-end tests for native `dsh 0.2.2-rc.5` `--json --session-id`
//! session resume through the real `Engine` and real `brokkr driver dsh`
//! binary (proposed decision 0056 addendum of 2026-12-08).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use brokkr_core::fold::OperatorCommand;
use brokkr_core::realms::Boundary;
use brokkr_runtime::bundle::RealmLaw;
use brokkr_runtime::{Bundle, DriveEnd, Engine};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::qoder_driver::env_guard::EnvGuard;
use crate::qoder_driver::{checkpoints, patch, write, write_mode};
use crate::workspace_root::workspace;

fn own_engine(test: &str) -> bool {
    brokkr_protocol::process::in_its_own_engine(&format!("dsh_resume::{test}"))
}

fn seed_dsh_world(root: &Path, boxed: bool, target_visits: usize) -> PathBuf {
    let shipped = workspace().join("adapters");
    for name in ["dsh.json", "exec.json"] {
        let bytes = std::fs::read(shipped.join(name)).unwrap();
        write(&root.join("adapters").join(name), &bytes);
    }
    write(&root.join("agents/charters/smith.md"), b"# smith\n");
    let mut office = json!({
        "description": "dsh work smith",
        "charter": "charters/smith.md",
        "models": ["flash"],
        "efforts": {"flash": "low"},
        "limits": {"max_attempts": 1, "timeout_seconds": 30},
    });
    if boxed {
        office["hands"] = json!({"kind": "workspace"});
    }
    write(
        &root.join("agents/smith.json"),
        office.to_string().as_bytes(),
    );

    let counter = root.join("review-count");
    let gate_script = root.join("review-gate.sh");
    let gate_body = format!(
        r#"#!/bin/sh
c=0
[ -f '{counter}' ] && c=$(cat '{counter}')
c=$((c + 1))
printf '%s' "$c" > '{counter}'
target=$(sed -n 's/^    \(\/.*\.json\)$/\1/p' "$1" | head -1)
if [ "$c" -lt {target_visits} ]; then
  printf '{{"result":"failed"}}\n' > "$target"
else
  printf '{{"result":"complete"}}\n' > "$target"
fi
exit 0
"#,
        counter = counter.display(),
        target_visits = target_visits,
    );
    write_mode(&gate_script, gate_body.as_bytes(), 0o755);

    let recipe = root.join("recipe");
    let policy = json!({
        "phases": ["work", "review", "done"],
        "initial": "work",
        "terminal": ["done"],
        "rules": [
            {"id": "to-review", "from": "work", "result": "complete", "next": "review", "reason": "w"},
            {"id": "reforge", "from": "review", "result": "failed", "next": "work", "reason": "r"},
            {"id": "finish", "from": "review", "result": "complete", "next": "done", "reason": "c"},
        ],
    });
    let bundle = json!({
        "name": if boxed { "dsh-boxed" } else { "dsh-work" },
        "policy": "policy.json",
        "seats": {
            "work": {"results": ["complete"], "agent": "smith"},
            "review": {
                "results": ["complete", "failed"],
                "driver": {
                    "command": ["{brokkr}", "driver", "exec", "--", gate_script.to_str().unwrap(), "{prompt_file}"]
                }
            },
        },
    });
    write(&recipe.join("policy.json"), policy.to_string().as_bytes());
    write(&recipe.join("bundle.json"), bundle.to_string().as_bytes());
    recipe
}

fn write_mock_dsh(
    root: &Path,
    session_id: &str,
    version_file: &Path,
    dump_file: Option<&Path>,
    fail_warm_startup: bool,
) -> PathBuf {
    let dump_block = match dump_file {
        Some(dump) => format!(
            r#"
for arg in "$@"; do
  if [ "$arg" = "--dump-config" ]; then
    printf '%s\n' "$*" >> '{root}/dump-argv.log'
    cat '{dump}'
    exit 0
  fi
done
"#,
            root = root.display(),
            dump = dump.display(),
        ),
        None => String::new(),
    };
    let startup_fail = if fail_warm_startup {
        r#"
if [ "$visit" -eq 2 ]; then
  echo 'dsh: warning: 1 entry did not activate' >&2
  echo 'brokkr-hands (@deepseek-ai/dsh-mcp-client): Error: simulated activation failure' >&2
fi
"#
    } else {
        ""
    };
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  cat '{version_file}'
  exit 0
fi
{dump_block}
vfile='{root}/visit-count'
visit=0
[ -f "$vfile" ] && visit=$(cat "$vfile")
visit=$((visit + 1))
printf '%s' "$visit" > "$vfile"
printf '%s\n' "$DSH_HOME" >> '{root}/dsh-homes.log'
argv_line=""
n=$#
i=0
for a in "$@"; do
  i=$((i + 1))
  if [ "$i" -lt "$n" ]; then
    argv_line="$argv_line $a"
  fi
done
printf '%s\n' "$argv_line" >> '{root}/session-argv.log'

patch=""
prompt=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--patch" ]; then
    patch="$2"
    shift 2
    continue
  fi
  prompt="$1"
  shift
done
if [ "$prompt" != "-" ]; then
  echo "mock-dsh: expected '-' prompt positional, got '$prompt'" >&2
  exit 2
fi
prompt=$(cat)
cp "$patch" '{root}/patch-visit-'"$visit"'.yml'
root_dir=$(awk '/root:/ {{print $2}}' "$patch" | tr -d "'\"")
sdir="$root_dir/--w--/{session_id}"
mkdir -p "$sdir"
f="$sdir/session.v4.jsonl"
if [ ! -f "$f" ]; then
  printf '{{"type":"session","version":4,"id":"{session_id}","delegationDepth":0}}\n' > "$f"
fi
printf '{{"type":"session","sessionId":"{session_id}","cwd":"."}}\n'
if [ "$visit" -eq 1 ]; then
  printf '{{"type":"assistant/message","seq":18,"data":{{"turn":1,"step":1,"message":{{"source":{{"model":"deepseek-flash"}}}},"usage":{{"inputTokens":100,"outputTokens":20,"cacheReadTokens":1000,"cacheCreationTokens":0}}}}}}\n' >> "$f"
  printf '{{"type":"assistant/message","seq":26,"data":{{"turn":1,"step":2,"message":{{"source":{{"model":"deepseek-flash"}}}},"usage":{{"inputTokens":50,"outputTokens":10,"cacheReadTokens":1100,"cacheCreationTokens":0}}}}}}\n' >> "$f"
elif [ "$visit" -eq 2 ]; then
  printf '{{"type":"assistant/message","seq":48,"data":{{"turn":2,"step":1,"message":{{"source":{{"model":"deepseek-flash"}}}},"usage":{{"inputTokens":200,"outputTokens":40,"cacheReadTokens":2000,"cacheCreationTokens":0}}}}}}\n' >> "$f"
  printf '{{"type":"assistant/message","seq":56,"data":{{"turn":2,"step":2,"message":{{"source":{{"model":"deepseek-flash"}}}},"usage":{{"inputTokens":75,"outputTokens":15,"cacheReadTokens":2100,"cacheCreationTokens":0}}}}}}\n' >> "$f"
else
  printf '{{"type":"assistant/message","seq":72,"data":{{"turn":3,"step":1,"message":{{"source":{{"model":"deepseek-flash"}}}},"usage":{{"inputTokens":300,"outputTokens":60,"cacheReadTokens":3000,"cacheCreationTokens":0}}}}}}\n' >> "$f"
fi
{startup_fail}
target=$(printf '%s\n' "$prompt" | sed -n 's/^    \(\/.*\.json\)$/\1/p' | head -1)
[ -n "$target" ] && printf '{{"result":"complete"}}\n' > "$target"
printf '{{"type":"final","sessionId":"{session_id}","reason":"end","text":"OK"}}\n'
exit 0
"#,
        version_file = version_file.display(),
        dump_block = dump_block,
        root = root.display(),
        session_id = session_id,
        startup_fail = startup_fail,
    );
    let bin = root.join("mock-dsh");
    write_mode(&bin, script.as_bytes(), 0o755);
    bin
}

fn assert_boxed_patch_overlays(root: &Path, workdir: &Path, artifacts: &Path) {
    let mut patches: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("patch-visit-") && name.ends_with(".yml"))
        })
        .collect();
    patches.sort();
    assert!(
        !patches.is_empty(),
        "boxed visits must stage --patch overlays"
    );
    for patch in patches {
        let body = std::fs::read_to_string(&patch).unwrap();
        for required in [
            "id: brokkr-hands",
            "name: '@deepseek-ai/dsh-mcp-client'",
            "serverName: brokkr",
            "transport: stdio",
            "failOnStartupError: true",
            "- 'hands'",
            "- 'serve'",
            "- '--reach-base64url'",
            "- '--spec-base64url'",
        ] {
            assert!(
                body.contains(required),
                "{} missing required hands entry `{required}`:
{body}",
                patch.display()
            );
        }
        let lines: Vec<_> = body.lines().map(str::trim).collect();
        for (flag, path) in [("--workdir", workdir), ("--artifacts", artifacts)] {
            let pair = [format!("- '{flag}'"), format!("- '{}'", path.display())];
            assert!(
                lines.windows(2).any(|lines| lines == pair),
                "{} missing adjacent hands argv {pair:?}: {body}",
                patch.display(),
            );
        }
        for disabled_row in [
            "tool-bash",
            "tool-pwsh",
            "tool-jobs",
            "tool-fs",
            "tool-fs-search",
            "tool-skill",
            "tool-subagent",
            "tool-subagent-fork",
            "tool-workflow",
            "tool-web",
            "tool-executor-ptc",
            "tool-agent-team",
        ] {
            let expected = format!(
                "- id: {disabled_row}
  disabled: true"
            );
            assert!(
                body.contains(&expected),
                "{} missing disabled tool row `{disabled_row}`:
{body}",
                patch.display()
            );
        }
    }
}

fn build_rc5_dump() -> String {
    let base = std::fs::read_to_string(
        workspace().join("docs/evidence/adapters/dsh-hands-1277/dump-base64url.txt"),
    )
    .unwrap()
    .replace("mode: read-only", "mode: workspace-write")
    .replace(
        "@deepseek-ai/dsh-deepseek-account-platform",
        "@deepseek-ai/dsh-deepseek-account",
    );
    let added = concat!(
        "- id: agent-team
",
        "  name: '@deepseek-ai/dsh-agent-team'
",
        "- id: tool-agent-team
",
        "  name: '@deepseek-ai/dsh-tool-agent-team'
",
        "  disabled: true
",
    );
    let marker = "# == /var/tmp/probe-agy/";
    let idx = base.find(marker).expect("dump marker");
    format!("{}{}{}", &base[..idx], added, &base[idx..])
}

type DriveResult = Result<DriveEnd, brokkr_runtime::EngineError>;

struct DshFixture {
    dir: tempfile::TempDir,
    recipe: PathBuf,
    version: PathBuf,
    bin: PathBuf,
    boxed: bool,
}

impl DshFixture {
    fn new(session: &str, boxed: bool, visits: usize, fail_warm_startup: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let recipe = seed_dsh_world(root, boxed, visits);
        let version = root.join("dsh.version");
        write(&version, b"0.2.2-rc.5\n");
        let dump = boxed.then(|| {
            let dump = root.join("dump-0-2-2-rc5.txt");
            write(&dump, build_rc5_dump().as_bytes());
            dump
        });
        let bin = write_mock_dsh(root, session, &version, dump.as_deref(), fail_warm_startup);
        Self {
            dir,
            recipe,
            version,
            bin,
            boxed,
        }
    }

    fn drive(&self) -> (DriveResult, Vec<Value>) {
        self.drive_with(|mut engine| {
            let outcome = engine.drive();
            (engine, outcome)
        })
    }

    fn drive_to_done(&self) -> Vec<Value> {
        let (outcome, events) = self.drive();
        assert_eq!(outcome.unwrap().state.phase.as_deref(), Some("done"));
        events
    }

    fn drive_with(
        &self,
        drive: impl FnOnce(Engine) -> (Engine, DriveResult),
    ) -> (DriveResult, Vec<Value>) {
        let root = self.dir.path();
        let law = RealmLaw {
            boundary: Boundary::Namespace,
            provisional_offices: Vec::new(),
        };
        let (agents, adapters) = (root.join("agents"), root.join("adapters"));
        let mut bundle = Bundle::compile_under(&self.recipe, &agents, &adapters, law)
            .unwrap_or_else(|e| panic!("bundle compiles: {e}"));
        patch(&mut bundle);
        let mut env = EnvGuard::lock();
        env.set("BROKKR_DSH_BIN", &self.bin);
        env.set("HOME", root);
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "test@example.com"][..],
            &["config", "user.name", "Test"][..],
            &["commit", "--allow-empty", "-q", "-m", "init"][..],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(&work)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        let store = Store::open(&root.join("forge.db")).unwrap();
        let work = work.canonicalize().unwrap();
        let engine = Engine::start(store, bundle, "dsh-resume-e2e", Some(work.clone())).unwrap();
        let run_id = engine.run_id.clone();
        let (engine, outcome) = drive(engine);
        if self.boxed {
            let local = brokkr_runtime::places::run_local(None, &work);
            let artifacts = brokkr_runtime::engine::artifacts::artifact_root(&local);
            assert_boxed_patch_overlays(root, &work, &artifacts);
        }
        let events = engine
            .store
            .load(&run_id)
            .unwrap()
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect();
        (outcome, events)
    }
}

fn log_lines(root: &Path, name: &str) -> Vec<String> {
    std::fs::read_to_string(root.join(name))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn assert_native_argv(root: &Path, warm_session: &str, visits: usize) {
    let argvs = log_lines(root, "session-argv.log");
    assert_eq!(argvs.len(), visits);
    assert!(argvs[0].contains("--json --approval-policy never"));
    assert!(!argvs[0].contains("--session-id"));
    let warm = format!("--json --session-id {warm_session} --approval-policy never");
    for argv in &argvs[1..] {
        assert!(argv.contains(&warm), "{argv}");
    }
    assert!(argvs.iter().all(|argv| !argv.contains("--permission-mode")));
}

fn assert_native_launches(events: &[Value], session: &str, visits: usize) -> Vec<Value> {
    let launches = launch_rows(events);
    assert_eq!(launches.len(), visits, "{launches:?}");
    for (i, row) in launches.iter().enumerate() {
        let kind = if i == 0 { "cold" } else { "resumed" };
        assert_eq!(row["launch"], kind, "visit {i}");
        assert_eq!(row["root_session"]["id"], session, "visit {i}");
    }
    launches
}

fn launch_rows(events: &[Value]) -> Vec<Value> {
    checkpoints(events)
        .into_iter()
        .filter(|cp| cp.get("step").and_then(Value::as_str) == Some("harness-started"))
        .cloned()
        .collect()
}

fn seat_turn_rows(events: &[Value]) -> Vec<Value> {
    checkpoints(events)
        .into_iter()
        .filter(|cp| cp.get("step").and_then(Value::as_str) == Some("seat-turn"))
        .cloned()
        .collect()
}

#[test]
fn native_unboxed_headless_work_rejoins_across_three_visits_with_fresh_homes_and_incremental_usage()
{
    if !own_engine(
        "native_unboxed_headless_work_rejoins_across_three_visits_with_fresh_homes_and_incremental_usage",
    ) {
        return;
    }
    let session = "session-e2e-work-1";
    let fixture = DshFixture::new(session, false, 3, false);
    let root = fixture.dir.path();
    let events = fixture.drive_to_done();

    let launches = assert_native_launches(&events, session, 3);
    for row in &launches {
        assert_eq!(row["root_session"]["harness_version"], "0.2.2-rc.5");
        assert!(row["root_session"].get("wrapper_digest").is_none());
    }
    let home1 = launches[0]["transcript"]["home"].as_str().unwrap();
    assert_eq!(launches[1]["transcript"]["home"].as_str(), Some(home1));
    assert_eq!(launches[2]["transcript"]["home"].as_str(), Some(home1));

    let dsh_homes = log_lines(root, "dsh-homes.log");
    assert_eq!(dsh_homes.len(), 3, "three distinct homes: {dsh_homes:?}");
    let unique_homes: BTreeSet<&String> = dsh_homes.iter().collect();
    assert_eq!(
        unique_homes.len(),
        3,
        "every visit must stage a brand-new empty DSH_HOME: {dsh_homes:?}"
    );
    assert!(
        Path::new(&dsh_homes[0]).is_dir(),
        "Visit 1 transcript-owning home must stay retained"
    );
    for warm_home in &dsh_homes[1..] {
        assert!(
            !Path::new(warm_home).exists(),
            "warm visit empty scratch DSH_HOME must be cleaned up: {warm_home}"
        );
    }

    assert_native_argv(root, session, 3);

    let turns = seat_turn_rows(&events);
    assert_eq!(
        turns.len(),
        5,
        "no double-counting across 3 visits: {turns:?}"
    );
    let out_sum: u64 = turns
        .iter()
        .map(|row| row["output_tokens"].as_u64().unwrap())
        .sum();
    assert_eq!(out_sum, 20 + 10 + 40 + 15 + 60);
}

#[test]
fn native_boxed_headless_boxed_rejoins_with_dump_config_and_startup_gate_on_both_visits() {
    if !own_engine(
        "native_boxed_headless_boxed_rejoins_with_dump_config_and_startup_gate_on_both_visits",
    ) {
        return;
    }
    let session = "session-e2e-boxed-1";
    let fixture = DshFixture::new(session, true, 2, false);
    let root = fixture.dir.path();
    let events = fixture.drive_to_done();

    assert_native_launches(&events, session, 2);
    let dumps = log_lines(root, "dump-argv.log");
    assert_eq!(dumps.len(), 2, "dump-config runs cold and warm: {dumps:?}");
    for d in &dumps {
        assert!(d.starts_with("--profile headless --patch "), "{d}");
        assert!(d.ends_with(" --dump-config"), "{d}");
        assert!(
            !d.contains("--json"),
            "dump-config must not pass --json: {d}"
        );
        assert!(
            !d.contains("--session-id"),
            "dump-config must not pass --session-id: {d}"
        );
    }

    assert_native_argv(root, session, 2);

    let turns = seat_turn_rows(&events);
    assert_eq!(
        turns.len(),
        4,
        "no double-counting on boxed rejoin: {turns:?}"
    );
}

#[test]
fn native_boxed_warm_startup_gate_refuses_unactivated_hands_row() {
    if !own_engine("native_boxed_warm_startup_gate_refuses_unactivated_hands_row") {
        return;
    }
    let fixture = DshFixture::new("session-e2e-boxed-fail", true, 2, true);
    let (outcome, events) = fixture.drive();
    assert!(
        !matches!(&outcome, Ok(end) if end.state.phase.as_deref() == Some("done")),
        "warm boxed visit with unactivated hands row must fail closed: {outcome:?}"
    );
    let end = outcome.expect("engine parks cleanly on startup_gate refusal");
    assert_eq!(end.state.visits.get("work").copied(), Some(2));
    assert!(
        events.iter().any(|ev| {
            ev["type"] == "effect/indeterminate"
                && ev["payload"]["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("driver exited after accepting, before a result"))
        }),
        "warm boxed startup_gate refusal must prevent result delivery and park indeterminate"
    );
}

#[test]
fn native_version_mismatch_declines_warm_offer_cold_with_unverified_harness() {
    if !own_engine("native_version_mismatch_declines_warm_offer_cold_with_unverified_harness") {
        return;
    }
    let fixture = DshFixture::new("session-e2e-drift-1", false, 2, false);
    let orig = std::fs::read_to_string(&fixture.bin).unwrap();
    let drifted = orig.replace(
        "exit 0\n",
        &format!(
            "if [ \"$visit\" -eq 1 ]; then printf '0.2.2-rc.1\\n' > '{}'; fi\nexit 0\n",
            fixture.version.display()
        ),
    );
    std::fs::write(&fixture.bin, drifted.as_bytes()).unwrap();

    let (outcome, events) = fixture.drive();
    assert!(
        matches!(&outcome, Ok(end) if end.state.phase.as_deref() == Some("done")),
        "version-drifted warm offer must decline to cold and finish: {outcome:?}"
    );
    let launches = launch_rows(&events);
    assert_eq!(launches.len(), 2, "cold + declined cold: {launches:?}");
    assert_eq!(launches[0]["launch"], "cold");
    assert_eq!(launches[0]["root_session"]["id"], "session-e2e-drift-1");
    assert_eq!(launches[1]["launch"], "cold");
    assert_eq!(launches[1]["resume_refusal"], "unverified-harness");
    assert!(launches[1].get("root_session").is_none());

    let argvs = log_lines(fixture.dir.path(), "session-argv.log");
    assert_eq!(argvs.len(), 2);
    assert!(
        !argvs[1].contains("--session-id") && !argvs[1].contains("--json"),
        "declined warm offer must fall back to shipped cold argv: {}",
        argvs[1]
    );
}

#[test]
fn native_late_sibling_retraction_blocks_the_next_resume_offer() {
    if !own_engine("native_late_sibling_retraction_blocks_the_next_resume_offer") {
        return;
    }
    let session = "session-e2e-retracted";
    let fixture = DshFixture::new(session, false, 2, false);
    let root = fixture.dir.path();
    let script = std::fs::read_to_string(&fixture.bin).unwrap();
    let late_sibling = format!(
        r#"
if [ "$visit" -eq 2 ]; then
  printf '%s\n' '{{"type":"step_end","step":2}}'
  i=0
  while [ ! -f '{ack}' ] && [ "$i" -lt 500 ]; do sleep 0.01; i=$((i + 1)); done
  mkdir -p "$root_dir/--w--/session-sibling"
  printf '%s\n' '{{"type":"session","id":"session-sibling","delegationDepth":0}}' > "$root_dir/--w--/session-sibling/session.v4.jsonl"
fi
"#,
        ack = root.join("confirmed.ack").display(),
    );
    let script = script.replace("target=$(printf", &format!("{late_sibling}target=$(printf"));
    std::fs::write(&fixture.bin, script).unwrap();

    let (outcome, events) = fixture.drive_with(|engine| retry_after_late_sibling(engine, root));
    assert_eq!(outcome.unwrap().state.phase.as_deref(), Some("done"));
    let launches = launch_rows(&events);
    let shapes: Vec<_> = launches
        .iter()
        .map(|row| row["launch"].as_str().unwrap())
        .collect();
    assert_eq!(shapes, ["cold", "resumed", "cold"]);
    let retracted = checkpoints(&events)
        .into_iter()
        .find(|row| row["step"] == "root-retracted")
        .expect("the warm root was retracted");
    assert_eq!(retracted["root_session"]["id"], session);
    assert_eq!(retracted["root_session"]["persistent"], false);
    let argv = log_lines(root, "session-argv.log");
    assert_eq!(argv.len(), 3);
    assert!(argv[1].contains(&format!("--session-id {session}")));
    assert!(
        argv[2].contains("--json --approval-policy never"),
        "{argv:?}"
    );
    assert!(!argv[2].contains("--session-id"), "{argv:?}");
}

fn retry_after_late_sibling(mut engine: Engine, root: &Path) -> (Engine, DriveResult) {
    let run_id = engine.run_id.clone();
    let db = root.join("forge.db");
    let parked = std::thread::scope(|scope| {
        let ack = scope.spawn(|| acknowledge_warm_launch(&db, &run_id, root));
        let end = engine.drive().unwrap();
        ack.join().unwrap();
        end
    });
    assert_eq!(parked.state.phase.as_deref(), Some("work"));
    assert_eq!(parked.state.visits.get("work"), Some(&2));

    let bundle = engine.bundle.clone();
    let repo = engine.repo.clone();
    drop(engine);
    let mut store = Store::open(&db).unwrap();
    let retry = brokkr_runtime::operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "test",
        "retry after mismatch",
    )
    .unwrap();
    assert!(
        matches!(retry, brokkr_runtime::FencedCommandOutcome::Accepted { .. }),
        "{retry:?}"
    );
    let mut engine = Engine::resume(store, bundle, &run_id, Some(repo)).unwrap();
    let outcome = engine.drive();
    (engine, outcome)
}

fn acknowledge_warm_launch(db: &Path, run_id: &str, root: &Path) {
    let store = Store::open(db).unwrap();
    for _ in 0..500 {
        let events = store.load(run_id).unwrap();
        if events.iter().any(|e| {
            e.payload
                .pointer("/checkpoint/launch")
                .and_then(Value::as_str)
                == Some("resumed")
        }) {
            write(&root.join("confirmed.ack"), b"confirmed");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the warm launch must publish before the provider creates the sibling");
}
