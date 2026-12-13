//! Hermetic end-to-end proof of the positive valid-command path through
//! `Engine` + `CodexDriver` for boxed Codex resume (`boxed-workspace`):
//! argv/MCP handoff, passing `check_final`, cumulative `turn.completed.usage`
//! rollout-baseline delta accounting, missing-rollout fail-closed handling,
//! and rejected-rejoin cold-replacement baseline reset through the real
//! `brokkr run` CLI and `adapters/codex.json` (proposed decision 0056
//! addendum of 2026-12-08). Negative `check_final` refusal proofs live in
//! `crates/brokkr-drivers/src/adapters/final_check/tests/refusals.rs`. Uses a
//! fake `codex` shell shim that prints JSONL without spawning `bwrap` or
//! `mcp__brokkr__workspace`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_core::{EventEnvelope, EventType};
use brokkr_store::Store;
use serde_json::{json, Value};

const THREAD: &str = "01a252b1-0e41-7593-bef4-9dcf7fe5d2b3";

fn write_exec(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn write_json(path: &Path, value: Value) {
    std::fs::write(path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
}

fn stage_boxed_codex_library(root: &Path, repo: &Path) {
    let ws = crate::workspace_root::workspace();
    std::fs::create_dir_all(root.join("adapters")).unwrap();
    for name in ["codex.json", "exec.json"] {
        std::fs::copy(
            ws.join("adapters").join(name),
            root.join("adapters").join(name),
        )
        .unwrap();
    }
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(root.join("agents/smith.md"), "You implement the task.\n").unwrap();
    write_json(
        &root.join("agents/smith.json"),
        json!({
            "description": "Boxed codex implementer for resume E2E.",
            "charter": "smith.md",
            "models": ["sol"],
            "efforts": { "sol": "low" },
            "hands": { "kind": "workspace", "network": false, "binds": [] },
            "limits": { "max_attempts": 2, "timeout_seconds": 60 }
        }),
    );
    write_json(
        &root.join("realms.json"),
        json!({
            "schema": "forge.realms/v9",
            "realms": [{
                "name": "test",
                "path": repo.to_str().unwrap(),
                "default_branch": "main",
                "boundary": "namespace"
            }],
            "journal": repo.join(".forge/forge.db").to_str().unwrap()
        }),
    );
}

fn stage_boxed_codex_bundle(root: &Path, review_gate: &Path) {
    let recipe = root.join("recipes/boxed-codex");
    std::fs::create_dir_all(&recipe).unwrap();
    std::fs::write(recipe.join("review.md"), "Review the change.\n").unwrap();
    write_json(
        &recipe.join("policy.json"),
        json!({
            "schema": "forge.phase-machine/v2",
            "description": "Two-phase boxed codex reforge test.",
            "phases": ["implement", "review", "done"],
            "initial": "implement",
            "terminal": ["done"],
            "rules": [
                {
                    "id": "IMPL-DONE",
                    "from": "implement",
                    "result": "complete",
                    "next": "review",
                    "reason": "Proceed to review."
                },
                {
                    "id": "REV-REFORGE",
                    "from": "review",
                    "result": "reforge",
                    "next": "implement",
                    "reason": "Reforge once to test warm boxed resume."
                },
                {
                    "id": "REV-CLEAN",
                    "from": "review",
                    "result": "clean",
                    "next": "done",
                    "reason": "Clean."
                }
            ]
        }),
    );
    write_json(
        &recipe.join("bundle.json"),
        json!({
            "name": "boxed-codex",
            "description": "Boxed codex resume E2E.",
            "policy": "policy.json",
            "seats": {
                "implement": {
                    "results": ["complete"],
                    "class": "work",
                    "limits": { "max_attempts": 2, "timeout_seconds": 60 },
                    "agent": "smith"
                },
                "review": {
                    "role": "review.md",
                    "results": ["clean", "reforge"],
                    "class": "work",
                    "limits": { "max_attempts": 2, "timeout_seconds": 60 },
                    "driver": {
                        "command": [
                            "{brokkr}", "driver", "exec", "--",
                            review_gate.to_str().unwrap(), "{prompt_file}"
                        ]
                    }
                }
            }
        }),
    );
}

#[derive(Clone, Copy)]
enum Visit2Mode {
    CumulativeDelta,
    MissingRollout,
    RejectedFallback,
}

fn write_review_gate(dir: &Path, codex_home: &Path, mode: Visit2Mode) -> PathBuf {
    let review_counter = dir.join("review-count");
    let remove_rollout = match mode {
        Visit2Mode::MissingRollout => {
            format!("rm -rf '{}'\n", codex_home.join("sessions").display())
        }
        _ => String::new(),
    };
    let review_gate = dir.join("review-gate.sh");
    write_exec(
        &review_gate,
        &format!(
            "#!/bin/sh\n\
             out=$(grep -oE '/[^[:space:]]+/\\.forge/results/[0-9a-f-]+\\.json' \"$1\" | head -n 1)\n\
             n=0\n\
             if [ -f '{rc}' ]; then n=$(cat '{rc}'); fi\n\
             n=$((n + 1))\n\
             echo \"$n\" > '{rc}'\n\
             if [ \"$n\" -eq 1 ]; then\n\
               {remove_rollout}\
               printf '{{\"result\":\"reforge\",\"notes\":\"retry once\"}}' > \"$out\"\n\
             else\n\
               printf '{{\"result\":\"clean\",\"notes\":\"ok\"}}' > \"$out\"\n\
             fi\n",
            rc = review_counter.display(),
            remove_rollout = remove_rollout,
        ),
    );
    review_gate
}

fn write_codex_shim(dir: &Path, codex_home: &Path, argv_log: &Path, mode: Visit2Mode) -> PathBuf {
    let visit_counter = dir.join("visit-count");
    let resume_action = match mode {
        Visit2Mode::CumulativeDelta | Visit2Mode::MissingRollout => format!(
            "printf '{{\"type\":\"thread.started\",\"thread_id\":\"{THREAD}\"}}\\n'\n\
             printf '{{\"type\":\"turn.started\"}}\\n'\n\
             printf '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":77842,\"cached_input_tokens\":49024,\"output_tokens\":842,\"reasoning_output_tokens\":60}}}}\\n'\n\
             printf '{{\"result\":\"complete\",\"notes\":\"visit 2\"}}' > \"$res_path\"\n\
             exit 0\n"
        ),
        Visit2Mode::RejectedFallback => "exit 1\n".to_string(),
    };
    let codex_shim = dir.join("codex-shim.sh");
    write_exec(
        &codex_shim,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then echo 'codex-cli 0.166.0'; exit 0; fi\n\
             printf '%s\\n' \"$*\" >> '{argv}'\n\
             prompt=$(cat)\n\
             res_path=$(printf '%s\\n' \"$prompt\" | grep -oE '/[^[:space:]]+/\\.forge/results/[0-9a-f-]+\\.json' | head -n 1)\n\
             n=0\n\
             if [ -f '{vc}' ]; then n=$(cat '{vc}'); fi\n\
             n=$((n + 1))\n\
             echo \"$n\" > '{vc}'\n\
             if [ \"$1\" = \"exec\" ] && [ \"$2\" = \"resume\" ]; then\n\
               {resume_action}\
             fi\n\
             if [ \"$n\" -eq 1 ]; then\n\
               mkdir -p '{ch}/sessions/2026/12/08'\n\
               printf '{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{{\"input_tokens\":36338,\"cached_input_tokens\":11776,\"output_tokens\":230}}}}}}}}\\n' > '{ch}/sessions/2026/12/08/rollout-2026-12-08T00-00-00-{THREAD}.jsonl'\n\
               printf '{{\"type\":\"thread.started\",\"thread_id\":\"{THREAD}\"}}\\n'\n\
               printf '{{\"type\":\"turn.started\"}}\\n'\n\
               printf '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":36338,\"cached_input_tokens\":11776,\"output_tokens\":230}}}}\\n'\n\
               printf '{{\"result\":\"complete\",\"notes\":\"visit 1\"}}' > \"$res_path\"\n\
             else\n\
               printf '{{\"type\":\"thread.started\",\"thread_id\":\"01a252b1-0e41-7593-bef4-9dcf7fe5d2b9\"}}\\n'\n\
               printf '{{\"type\":\"turn.started\"}}\\n'\n\
               printf '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":50,\"cached_input_tokens\":10,\"output_tokens\":5}}}}\\n'\n\
               printf '{{\"result\":\"complete\",\"notes\":\"cold replacement\"}}' > \"$res_path\"\n\
             fi\n",
            argv = argv_log.display(),
            vc = visit_counter.display(),
            ch = codex_home.display(),
            resume_action = resume_action,
        ),
    );
    codex_shim
}

fn run_boxed_codex_reforge(mode: Visit2Mode) -> (Vec<EventEnvelope>, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    crate::git::git(&repo, &["init", "-b", "main"]);
    crate::git::git(&repo, &["config", "user.email", "test@example.com"]);
    crate::git::git(&repo, &["config", "user.name", "Test"]);
    std::fs::write(repo.join("README.md"), "seed\n").unwrap();
    crate::git::git(&repo, &["add", "README.md"]);
    crate::git::git(&repo, &["commit", "-m", "seed"]);

    let codex_home = dir.path().join("codex-home");
    std::fs::create_dir_all(&codex_home).unwrap();
    let argv_log = dir.path().join("codex-argv.log");
    let review_gate = write_review_gate(dir.path(), &codex_home, mode);
    let codex_shim = write_codex_shim(dir.path(), &codex_home, &argv_log, mode);

    stage_boxed_codex_library(&repo, &repo);
    stage_boxed_codex_bundle(&repo, &review_gate);

    let home_dir = tempfile::tempdir().unwrap();
    let home = crate::engine::home_in(home_dir.path());
    let tmp_dir = tempfile::tempdir().unwrap();
    let output = crate::engine::brokkr_in(
        &repo,
        &[
            "run",
            "--bundle",
            "recipes/boxed-codex",
            "--realms",
            "realms.json",
            "--feature",
            "boxed-resume-e2e",
        ],
    )
    .env("TMPDIR", tmp_dir.path())
    .env("HOME", &home)
    .env("CODEX_HOME", &codex_home)
    .env("BROKKR_CODEX_BIN", &codex_shim)
    .output()
    .unwrap();
    assert!(
        output.status.success(),
        "brokkr run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let store = Store::open(&repo.join(".forge/forge.db")).unwrap();
    let runs = store.list_runs().unwrap();
    let [(run_id, ..)] = runs.as_slice() else {
        panic!("expected 1 run, found {}", runs.len());
    };
    let events = store.load(run_id).unwrap();
    let log = std::fs::read_to_string(&argv_log).unwrap();
    (events, log)
}

fn checkpoints_of_step<'a>(events: &'a [EventEnvelope], step: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e.event_type == EventType::EffectCheckpointed)
        .filter_map(|e| e.payload.get("checkpoint"))
        .filter(|cp| cp.get("step").and_then(Value::as_str) == Some(step))
        .collect()
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "fails on macOS until #1659 is fixed")]
fn boxed_codex_resume_e2e_verifies_argv_and_exact_cumulative_delta() {
    let (events, log) = run_boxed_codex_reforge(Visit2Mode::CumulativeDelta);

    let launches = checkpoints_of_step(&events, "harness-started");
    assert_eq!(launches.len(), 2, "two implement visits: {launches:#?}");
    assert_eq!(launches[0]["launch"], "cold");
    assert_eq!(launches[0]["boundary"], "namespace");
    assert_eq!(launches[0]["root_session"]["id"], THREAD);
    assert_eq!(launches[0]["root_session"]["harness_version"], "0.166.0");

    assert_eq!(launches[1]["launch"], "resumed");
    assert_eq!(launches[1]["sandbox"], "read-only");
    assert!(launches[1].get("resume_refusal").is_none());
    assert_eq!(launches[1]["root_session"]["id"], THREAD);

    let resume_line = log
        .lines()
        .find(|line| line.starts_with("exec resume --json "))
        .unwrap_or_else(|| panic!("expected boxed exec resume line in:\n{log}"));
    for expected in [
        "permissions.brokkr=",
        "default_permissions=\"brokkr\"",
        "model_reasoning_effort=\"low\"",
        "--model gpt-6.2-sol",
        "mcp_servers.brokkr.command=",
        "mcp_servers.brokkr.args=",
        "mcp_servers.brokkr.default_tools_approval_mode=\"approve\"",
        "--ignore-user-config --disable apps --disable plugins",
        "-c web_search=\"disabled\"",
        &format!("{THREAD} -"),
    ] {
        assert!(
            resume_line.contains(expected),
            "boxed resume argv missing {expected:?}:\n{resume_line}"
        );
    }

    let turns = checkpoints_of_step(&events, "turn-completed");
    assert_eq!(turns.len(), 2, "{turns:#?}");
    assert_eq!(turns[0]["input_tokens"], 36338);
    assert_eq!(turns[0]["cache_read_tokens"], 11776);
    assert_eq!(turns[0]["output_tokens"], 230);
    assert_eq!(turns[1]["input_tokens"], 41504);
    assert_eq!(turns[1]["cache_read_tokens"], 37248);
    assert_eq!(turns[1]["output_tokens"], 612);
    assert_eq!(turns[1]["reasoning_output_tokens"], 60);

    let finished = checkpoints_of_step(&events, "codex-session-finished");
    assert_eq!(finished.len(), 2);
    assert_eq!(finished[1]["input_tokens"], 41504);
    assert_eq!(finished[1]["cache_read_tokens"], 37248);
    assert_eq!(finished[1]["output_tokens"], 612);
    assert_eq!(finished[1]["reasoning_output_tokens"], 60);
    assert_eq!(finished[1]["num_turns"], 1);
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "fails on macOS until #1659 is fixed")]
fn boxed_codex_resume_e2e_fails_closed_when_rollout_missing_and_resets_on_cold_replacement() {
    let (events, _) = run_boxed_codex_reforge(Visit2Mode::MissingRollout);
    let launches = checkpoints_of_step(&events, "harness-started");
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1]["launch"], "resumed");
    let turns = checkpoints_of_step(&events, "turn-completed");
    assert_eq!(turns.len(), 2);
    for key in [
        "input_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "output_tokens",
        "reasoning_output_tokens",
    ] {
        assert!(
            turns[1].get(key).is_none(),
            "missing rollout must fail closed for {key}: {}",
            turns[1]
        );
    }
    let finished = checkpoints_of_step(&events, "codex-session-finished");
    assert_eq!(finished[1]["num_turns"], 1);
    assert!(finished[1].get("input_tokens").is_none());

    let (events, log) = run_boxed_codex_reforge(Visit2Mode::RejectedFallback);
    assert!(log.lines().any(|l| l.starts_with("exec resume --json ")));
    let launches = checkpoints_of_step(&events, "harness-started");
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1]["launch"], "cold");
    assert_eq!(launches[1]["resume_refusal"], "harness-refused");
    let turns = checkpoints_of_step(&events, "turn-completed");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["input_tokens"], 50);
    assert_eq!(turns[1]["cache_read_tokens"], 10);
    assert_eq!(turns[1]["output_tokens"], 5);
}
