//! Parallel `brokkr run` stress and integrity tests against one shared SQLite
//! journal (#1000).
//!
//! Each writer runs an exec-only four-phase recipe (`step1` -> `step2` ->
//! `step3` -> `review` -> `done`, 35 journal events per run) in its own Git
//! worktree and private `HOME`, all targeting the same fresh SQLite journal.
//! After every trial, SQLite's `PRAGMA integrity_check` must return `ok` and
//! `brokkr journal verify --db` must verify every run's envelopes, hash chain,
//! SQL row identity, and projections.
//!
//! Run the multi-trial stress harness by hand:
//!
//! `cargo test --locked -p brokkr-cli --test it -- --ignored --exact --nocapture parallel_journal::parallel_brokkr_runs_stress_integrity`

#![cfg(unix)]

use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use crate::boundary_readouts::brokkr;
use crate::workspace_root::workspace;

const EVENTS_PER_RUN: u64 = 35;

const SEAT_SCRIPT: &str = r#"#!/bin/sh
set -eu
result_word="$1"
extra="$2"
prompt_file="$3"
result_path=""
while IFS= read -r line; do
  trimmed=$(printf '%s' "$line" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')
  case "$trimmed" in /*.json) result_path="$trimmed" ;; esac
done < "$prompt_file"
mkdir -p "$(dirname "$result_path")"
printf '{"result":"%s"%s,"notes":"ok"}
' "$result_word" "$extra" > "$result_path"
"#;

struct ExecStressFixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    bundle: PathBuf,
    worktrees: Vec<PathBuf>,
    homes: Vec<PathBuf>,
}

impl ExecStressFixture {
    fn new(writers: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        crate::engine::library(&root);
        let bundle = root.join("bundle");
        write_exec_bundle(&root, &bundle);

        let mut worktrees = Vec::with_capacity(writers);
        let mut homes = Vec::with_capacity(writers);
        for idx in 0..writers {
            let wt = root.join(format!("wt-{idx}"));
            std::fs::create_dir_all(&wt).unwrap();
            init_repo(&wt);
            let home = root.join(format!("home-{idx}"));
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&home)
                .unwrap();
            worktrees.push(wt);
            homes.push(home);
        }
        Self {
            _dir: dir,
            root,
            bundle,
            worktrees,
            homes,
        }
    }

    fn spawn_wave(
        &self,
        db: &Path,
        prefix: &str,
        range: std::ops::Range<usize>,
    ) -> Vec<(usize, Child)> {
        let bundle = self.bundle.to_str().unwrap();
        let db_str = db.to_str().unwrap();
        range
            .map(|idx| {
                let feature = format!("{prefix}-w{idx}");
                let wt = self.worktrees[idx].to_str().unwrap();
                let child = crate::built::brokkr([
                    "run",
                    "--bundle",
                    bundle,
                    "--feature",
                    &feature,
                    "--db",
                    db_str,
                    "--repo",
                    wt,
                ])
                .current_dir(&self.root)
                .env("TMPDIR", &self.root)
                .env("HOME", &self.homes[idx])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn brokkr run");
                (idx, child)
            })
            .collect()
    }

    fn wait_wave(&self, wave: Vec<(usize, Child)>, label: &str) {
        for (idx, child) in wave {
            let out = child.wait_with_output().expect("wait on brokkr run");
            assert!(
                out.status.success(),
                "{label} writer {idx} exited {:?}\nstdout: {}\nstderr: {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

fn init_repo(dir: &Path) {
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=stress",
                "-c",
                "user.email=stress@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "--allow-empty", "-q", "-m", "init"]);
}

fn write_json(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn write_gate_adapter_and_agent(root: &Path, repo_exec: &Path, seat_sh: &Path) {
    let mut gate: Value = serde_json::from_slice(&std::fs::read(repo_exec).unwrap()).unwrap();
    gate["provider"] = json!("gate-exec");
    gate["trust_tier"] = json!("trusted");
    gate["models"] = json!({"gate-reviewer": "gate-exec/gate-reviewer"});
    gate["judges"] = json!(["gate-reviewer"]);
    gate["model_flag"] = json!("--model");
    gate["driver"] = json!([
        "{brokkr}",
        "driver",
        "exec",
        "--",
        "sh",
        seat_sh.to_str().unwrap(),
        "clean",
        r#","findings":[]"#,
        "{prompt_file}"
    ]);
    write_json(&root.join("adapters/gate-exec.json"), &gate);
    std::fs::write(root.join("agents/review.md"), "# review\n").unwrap();
    write_json(
        &root.join("agents/gate-reviewer.json"),
        &json!({
            "description": "exec review gate",
            "charter": "review.md",
            "models": ["gate-reviewer"],
        }),
    );
}

fn write_exec_bundle(root: &Path, bundle: &Path) {
    for sub in ["adapters", "agents"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    for sub in ["roles", "scripts"] {
        std::fs::create_dir_all(bundle.join(sub)).unwrap();
    }
    let repo_exec = workspace().join("adapters/exec.json");
    std::fs::copy(&repo_exec, root.join("adapters/exec.json")).unwrap();

    let seat_sh = bundle.join("scripts/seat.sh");
    std::fs::write(&seat_sh, SEAT_SCRIPT).unwrap();
    std::fs::set_permissions(&seat_sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    write_gate_adapter_and_agent(root, &repo_exec, &seat_sh);

    for role in ["step1", "step2", "step3"] {
        std::fs::write(
            bundle.join(format!("roles/{role}.md")),
            format!("# {role}\n"),
        )
        .unwrap();
    }

    let policy = json!({
        "schema": "forge.phase-machine/v1",
        "phases": ["step1", "step2", "step3", "review", "done"],
        "initial": "step1",
        "terminal": ["done"],
        "rules": [
            {"id": "S1", "from": "step1", "result": "complete", "next": "step2", "reason": "step1 done"},
            {"id": "S2", "from": "step2", "result": "complete", "next": "step3", "reason": "step2 done"},
            {"id": "S3", "from": "step3", "result": "complete", "next": "review", "reason": "step3 done"},
            {"id": "REV", "from": "review", "result": "clean", "next": "done", "reason": "review clean"},
        ],
    });
    write_json(&bundle.join("policy.json"), &policy);

    let work_seat = |role: &str| {
        json!({
            "results": ["complete"],
            "role": format!("roles/{role}.md"),
            "limits": {"max_attempts": 1, "timeout_seconds": 60},
            "driver": {
                "command": [
                    "{brokkr}",
                    "driver",
                    "exec",
                    "--",
                    "sh",
                    "./scripts/seat.sh",
                    "complete",
                    "",
                    "{prompt_file}"
                ]
            },
        })
    };

    let config = json!({
        "name": "exec-parallel-stress",
        "policy": "policy.json",
        "protected_phase": "review",
        "seats": {
            "step1": work_seat("step1"),
            "step2": work_seat("step2"),
            "step3": work_seat("step3"),
            "review": {
                "results": ["clean"],
                "class": "gate",
                "limits": {"max_attempts": 1, "timeout_seconds": 60},
                "agent": "gate-reviewer",
            },
        },
    });
    let payload = serde_json::to_string_pretty(&config).expect("serialize bundle");
    std::fs::write(bundle.join("bundle.json"), payload).expect("write bundle.json");
}

fn assert_journal_intact(dir: &Path, db: &Path, expected_runs: u64) {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open journal read-only for PRAGMA integrity_check");
    let mut stmt = conn.prepare("PRAGMA integrity_check").unwrap();
    let rows: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec!["ok".to_string()],
        "PRAGMA integrity_check failed on {}",
        db.display()
    );
    drop(stmt);
    drop(conn);

    let expected_events = expected_runs * EVENTS_PER_RUN;
    let verified = brokkr_store::backup::verify_journal_file(db).unwrap_or_else(|err| {
        panic!("verify_journal_file failed on {}: {err}", db.display());
    });
    assert_eq!(verified, (expected_runs, expected_events));

    let db_str = db.to_str().unwrap();
    let (stdout, stderr, ok) = brokkr(dir, &["journal", "verify", "--db", db_str]);
    assert!(ok, "brokkr journal verify --db failed: {stderr}");
    let doc: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        doc,
        json!({
            "chains": "verified",
            "events": expected_events,
            "integrity": "ok",
            "journal": db_str,
            "projections": "verified",
            "runs": expected_runs,
        })
    );
}

/// Four parallel `brokkr run` processes running an exec-only multi-phase
/// recipe against one fresh SQLite journal all finish cleanly and leave the
/// journal passing `PRAGMA integrity_check` and full chain verification (#1000).
#[test]
fn parallel_brokkr_runs_keep_one_journal_intact() {
    const WRITERS: usize = 4;
    let fixture = ExecStressFixture::new(WRITERS);
    let db = fixture.root.join("shared.db");
    let wave = fixture.spawn_wave(&db, "smoke", 0..WRITERS);
    fixture.wait_wave(wave, "smoke");
    assert_journal_intact(&fixture.root, &db, WRITERS as u64);
}

/// Multi-trial stress harness for #1000: 10 fresh journals, each hammered by
/// two overlapping waves of parallel `brokkr run` processes (12 simultaneous
/// writers followed immediately by 4 more writers racing the first wave's
/// connection closes and WAL checkpoints), verified with `PRAGMA integrity_check`
/// and full chain verification after every trial.
#[test]
#[ignore = "a stress harness for #1000, run by hand"]
fn parallel_brokkr_runs_stress_integrity() {
    const DEFAULT_TRIALS: usize = 10;
    const WAVE_ONE: usize = 12;
    const WAVE_TWO: usize = 4;
    const TOTAL_WRITERS: usize = WAVE_ONE + WAVE_TWO;

    let trials: usize = std::env::var("BROKKR_STRESS_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_TRIALS);
    let fixture = ExecStressFixture::new(TOTAL_WRITERS);
    for trial in 1..=trials {
        let started = Instant::now();
        let db = fixture.root.join(format!("stress-trial-{trial}.db"));
        let mut wave1 = fixture.spawn_wave(&db, &format!("t{trial}a"), 0..WAVE_ONE);
        // Wait for the first process in wave 1 to finish (closing its SQLite
        // connection and potentially triggering a WAL checkpoint), then launch
        // wave 2 to race the remaining closes and checkpoints.
        let (first_idx, first_child) = wave1.remove(0);
        let first_out = first_child.wait_with_output().expect("wait wave1[0]");
        assert!(
            first_out.status.success(),
            "trial {trial} wave1 writer {first_idx} failed: {}",
            String::from_utf8_lossy(&first_out.stderr)
        );
        let wave2 = fixture.spawn_wave(&db, &format!("t{trial}b"), WAVE_ONE..TOTAL_WRITERS);
        fixture.wait_wave(wave1, &format!("trial {trial} wave1"));
        fixture.wait_wave(wave2, &format!("trial {trial} wave2"));
        assert_journal_intact(&fixture.root, &db, TOTAL_WRITERS as u64);
        eprintln!(
            "trial {trial}/{trials}: writers={TOTAL_WRITERS} runs={TOTAL_WRITERS} events={} integrity_check=ok ({:.2}s)",
            TOTAL_WRITERS as u64 * EVENTS_PER_RUN,
            started.elapsed().as_secs_f64()
        );
    }
}

#[test]
fn watch_subscription_wakes_across_processes_before_the_fallback() {
    use brokkr_core::EventType;
    use std::io::{BufRead, BufReader};
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("live.db");
    let mut store = brokkr_store::Store::open(&db).unwrap();
    store
        .create_run("live", "wake", "test", &json!({}))
        .unwrap();
    store
        .append_next(
            "live",
            EventType::RunStarted,
            json!({"feature":"wake","manifest":{}}),
            None,
            None,
        )
        .unwrap();
    let mut child = crate::built::brokkr([
        "watch",
        "--run",
        "live",
        "--db",
        db.to_str().unwrap(),
        "--interval",
        "60000",
    ])
    .current_dir(dir.path())
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let output = child.stdout.take().unwrap();
    let (frame, frames) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            if line.unwrap().starts_with("── ") {
                frame.send(()).unwrap();
            }
        }
    });
    // The first frame proves the subscription was armed. Never use a
    // startup sleep to guess when the child is ready.
    let wait = || frames.recv_timeout(Duration::from_secs(5));
    let first = wait();
    store
        .append_next("live", EventType::RunCompleted, json!({}), None, None)
        .unwrap();
    let second = wait();
    if second.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().unwrap();
    reader.join().unwrap();
    assert_eq!((first, second), (Ok(()), Ok(())));
    assert_eq!(status.code(), Some(0));
    assert_eq!(frames.try_iter().count(), 0);
}
