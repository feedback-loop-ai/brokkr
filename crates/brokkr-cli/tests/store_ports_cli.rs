//! End-to-end CLI tests for Slice 2B (`#1455`, decision 0131 R5–R6):
//! `brokkr run`, `resume`, `runs operator`, `runs conclude`, and
//! `queue dispatch --once` over `--store sqlite:<path>`, `--store fs:<dir>`,
//! and `--store postgres://...` (against `MockPgServer`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use brokkr_runtime::launch::{BundleSource, LaunchRequest, NewRun, QueuedLaunch, RunMap};
use brokkr_store::ports::{CoordinationStore, SqliteCoordinationStore};
use brokkr_store::{EntryState, NewEntry};
use brokkr_store_pg::test_support::MockPgServer;
use brokkr_store_pg::PgCoordinationStore;
use serde_json::{json, Value};

fn build_policy_json(rules: &[(&str, &str, &str, &str, &str)]) -> String {
    let entries: Vec<Value> = rules
        .iter()
        .map(|(id, from, result, next, reason)| {
            json!({"id": id, "from": from, "result": result, "next": next, "reason": reason})
        })
        .collect();
    json!({
        "phases": ["intake", "review", "done"],
        "initial": "intake",
        "terminal": ["done"],
        "rules": entries,
    })
    .to_string()
}

fn two_phase_policy() -> String {
    build_policy_json(&[
        ("INTAKE-OK", "intake", "resolved", "review", "framed"),
        ("REVIEW-CLEAN", "review", "clean", "done", "clean"),
    ])
}

fn start_mock_pg() -> (MockPgServer, brokkr_store_pg::PgConfig, String) {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let url = format!(
        "postgres://{}@{}:{}/{}",
        cfg.user, cfg.host, cfg.port, cfg.database
    );
    (srv, cfg, url)
}

struct PortWs {
    dir: tempfile::TempDir,
}

impl PortWs {
    fn new(script: Value) -> Self {
        let dir = crate::brokkr_folder::clean_repository();
        let root = dir.path();
        let bundle = root.join("bundle");
        std::fs::create_dir_all(bundle.join("roles")).unwrap();
        std::fs::create_dir_all(root.join("state")).unwrap();
        std::fs::create_dir_all(root.join(".brokkr")).unwrap();
        std::fs::write(bundle.join("policy.json"), two_phase_policy()).unwrap();
        std::fs::write(bundle.join("roles/role.md"), "# test role\n").unwrap();
        let script_path = root.join("script.json");
        std::fs::write(&script_path, serde_json::to_string(&script).unwrap()).unwrap();
        crate::fake_office::hire(&root.join(".brokkr"), &script_path, &root.join("state"));
        let config = json!({
            "name": "port-cli",
            "policy": "policy.json",
            "seats": {
                "intake": crate::fake_office::seat(&["resolved"]),
                "review": crate::fake_office::seat(&["clean"]),
            },
        });
        std::fs::write(bundle.join("bundle.json"), config.to_string()).unwrap();
        let host_dir = root.join(".test-config/brokkr");
        std::fs::create_dir_all(&host_dir).unwrap();
        let host = json!({
            "schema": "forge.host/v5",
            "providers": {"fake": {"ceiling": 4, "routes": {"fake": {"ceiling": 4, "class": "cloud"}}}},
            "floors": [{"place": "temp", "floor_bytes": 1}],
            "boxed_builds": {"ceiling": 2},
            "runs": {"ceiling": 4},
            "demand": {"recipes": {"port-cli": {"peak_memory_bytes": 1, "peak_load_millicores": 1}}}
        });
        std::fs::write(host_dir.join("host.json"), host.to_string()).unwrap();
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn bundle(&self) -> PathBuf {
        self.dir.path().join("bundle")
    }

    fn cli(&self, args: &[&str]) -> Output {
        crate::built::brokkr(args)
            .current_dir(self.path())
            .env("XDG_CONFIG_HOME", self.path().join(".test-config"))
            .env_remove("BROKKR_STORE_URL")
            .env_remove("PGPASSWORD")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn cli_without_host(&self, args: &[&str]) -> Output {
        crate::built::brokkr(args)
            .current_dir(self.path())
            .env("XDG_CONFIG_HOME", self.path().join(".no-host-config"))
            .env_remove("BROKKR_STORE_URL")
            .env_remove("PGPASSWORD")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn queued_payload(&self, feature: &str) -> String {
        let req = LaunchRequest {
            workspace: self.path().to_path_buf(),
            bundle: BundleSource::Dir(self.bundle()),
            shelf: None,
            journal: self.path().join("unused.db"),
            repo: Some(self.path().to_path_buf()),
            secrets: None,
            host_path: std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
            crew: None,
        };
        let run = NewRun {
            entry: None,
            feature: feature.into(),
            map: RunMap::Unmapped,
            dispatch: None,
            claim: None,
        };
        QueuedLaunch::of(&req, &run).unwrap().encode().unwrap()
    }
}

// Detached drivers can wait behind other boxed seats on parallel builds.
// Keep polling for the terminal state even when both seats have to wait.
const DETACHED_DRIVER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

fn wait_until_completed(ws: &PortWs, run_id: &str, store_spec: &str) -> bool {
    let deadline = std::time::Instant::now() + DETACHED_DRIVER_TIMEOUT;
    while std::time::Instant::now() < deadline {
        let insp = ws.cli(&[
            "runs", "inspect", "--run", run_id, "--store", store_spec, "--json",
        ]);
        if insp.status.code() == Some(0)
            && parse_stdout(&insp)["summary"]["status"].as_str() == Some("completed")
        {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    false
}

fn ok_script() -> Value {
    json!({"seats": {
        "intake": [{"behavior": "succeed", "result": {"result": "resolved"}}],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }})
}

fn fail_then_ok_script() -> Value {
    json!({"seats": {
        "intake": [
            {"behavior": "fail", "error": "transient"},
            {"behavior": "succeed", "result": {"result": "resolved"}},
        ],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }})
}

fn fail_once_script() -> Value {
    json!({"seats": {
        "intake": [{"behavior": "fail", "error": "parked"}],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }})
}

fn parse_stdout(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout not JSON ({e}): stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn cli_run_resume_operator_and_conclude_work_on_fs_and_sqlite_targets() {
    let store_dir = tempfile::tempdir().unwrap();
    let fs_spec = format!("fs:{}", store_dir.path().join("fs-store").display());
    let sql_spec = format!("sqlite:{}", store_dir.path().join("sql.db").display());

    // 1. Happy run on both --store sqlite:<path> and --store fs:<dir>.
    let ws_sql = PortWs::new(ok_script());
    let out_sql = ws_sql.cli(&[
        "run",
        "--bundle",
        ws_sql.bundle().to_str().unwrap(),
        "--feature",
        "cli-sql-ok",
        "--store",
        &sql_spec,
    ]);
    assert_eq!(
        out_sql.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out_sql.stderr)
    );
    assert_eq!(parse_stdout(&out_sql)["status"], "completed");

    let ws_fs = PortWs::new(ok_script());
    let out_fs = ws_fs.cli(&[
        "run",
        "--bundle",
        ws_fs.bundle().to_str().unwrap(),
        "--feature",
        "cli-fs-ok",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(
        out_fs.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out_fs.stderr)
    );
    assert_eq!(parse_stdout(&out_fs)["status"], "completed");

    // 2. Park -> runs operator retry -> resume -> complete on --store fs:<dir>.
    let ws_retry = PortWs::new(fail_then_ok_script());
    let parked = ws_retry.cli(&[
        "run",
        "--bundle",
        ws_retry.bundle().to_str().unwrap(),
        "--feature",
        "cli-fs-retry",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(
        parked.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&parked.stderr)
    );
    let retry = ws_retry.cli(&[
        "runs",
        "operator",
        "--run",
        "latest",
        "retry",
        "--reason",
        "try again",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(
        retry.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let resumed = ws_retry.cli(&[
        "resume",
        "--bundle",
        ws_retry.bundle().to_str().unwrap(),
        "--run",
        "latest",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert_eq!(parse_stdout(&resumed)["status"], "completed");
}

#[test]
fn cli_operator_retry_stop_and_conclude_work_on_sqlite_target() {
    let store_dir = tempfile::tempdir().unwrap();
    let sql_spec = format!("sqlite:{}", store_dir.path().join("sql-ops.db").display());

    // Park -> runs operator retry -> resume -> complete on --store sqlite:<path>.
    let ws_sql_retry = PortWs::new(fail_then_ok_script());
    let parked_sql = ws_sql_retry.cli(&[
        "run",
        "--bundle",
        ws_sql_retry.bundle().to_str().unwrap(),
        "--feature",
        "cli-sql-retry",
        "--store",
        &sql_spec,
    ]);
    assert_eq!(parked_sql.status.code(), Some(2));
    let retry_sql = ws_sql_retry.cli(&[
        "runs",
        "operator",
        "--run",
        "latest",
        "retry",
        "--reason",
        "try again",
        "--store",
        &sql_spec,
    ]);
    assert_eq!(retry_sql.status.code(), Some(0));
    let resumed_sql = ws_sql_retry.cli(&[
        "resume",
        "--bundle",
        ws_sql_retry.bundle().to_str().unwrap(),
        "--run",
        "latest",
        "--store",
        &sql_spec,
    ]);
    assert_eq!(resumed_sql.status.code(), Some(0));
    assert_eq!(parse_stdout(&resumed_sql)["status"], "completed");

    // Park -> runs operator stop -> runs conclude on --store sqlite:<path>.
    let ws_sql_stop = PortWs::new(fail_once_script());
    assert_eq!(
        ws_sql_stop
            .cli(&[
                "run",
                "--bundle",
                ws_sql_stop.bundle().to_str().unwrap(),
                "--feature",
                "cli-sql-stop",
                "--store",
                &sql_spec,
            ])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        ws_sql_stop
            .cli(&[
                "runs",
                "operator",
                "--run",
                "latest",
                "stop",
                "--cause",
                "withdrawn",
                "--reason",
                "cancel",
                "--store",
                &sql_spec,
            ])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        ws_sql_stop
            .cli(&[
                "runs",
                "conclude",
                "--run",
                "latest",
                "--cause",
                "withdrawn",
                "--reason",
                "done",
                "--store",
                &sql_spec,
            ])
            .status
            .code(),
        Some(3)
    );
}

#[test]
fn cli_operator_stop_and_conclude_work_on_fs_target() {
    let store_dir = tempfile::tempdir().unwrap();
    let fs_spec = format!("fs:{}", store_dir.path().join("fs-store").display());
    // Park -> runs operator stop -> runs conclude on --store fs:<dir>.
    let ws_stop = PortWs::new(fail_once_script());
    let parked_stop = ws_stop.cli(&[
        "run",
        "--bundle",
        ws_stop.bundle().to_str().unwrap(),
        "--feature",
        "cli-fs-stop",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(parked_stop.status.code(), Some(2));
    let stopped_cmd = ws_stop.cli(&[
        "runs",
        "operator",
        "--run",
        "latest",
        "stop",
        "--cause",
        "withdrawn",
        "--reason",
        "cancel",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(
        stopped_cmd.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&stopped_cmd.stderr)
    );

    let ws_conc = PortWs::new(fail_once_script());
    let parked_conc = ws_conc.cli(&[
        "run",
        "--bundle",
        ws_conc.bundle().to_str().unwrap(),
        "--feature",
        "cli-fs-conclude",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(parked_conc.status.code(), Some(2));
    let concluded = ws_conc.cli(&[
        "runs",
        "conclude",
        "--run",
        "latest",
        "--cause",
        "withdrawn",
        "--reason",
        "done",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(
        concluded.status.code(),
        Some(3),
        "stderr: {}",
        String::from_utf8_lossy(&concluded.stderr)
    );
    assert_eq!(parse_stdout(&concluded)["status"], "stopped");
}

#[test]
fn cli_dispatch_once_and_run_work_on_fs_and_mock_postgres_targets() {
    // 1. fs:<dir> queue dispatch --once.
    let fs_dir = tempfile::tempdir().unwrap();
    let fs_root = fs_dir.path().join("fs-q");
    std::fs::create_dir_all(&fs_root).unwrap();
    let fs_spec = format!("fs:{}", fs_root.display());
    let ws_fs = PortWs::new(ok_script());
    let payload_fs = ws_fs.queued_payload("cli-fs-dispatch");
    let coord_fs = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    let entry_fs = coord_fs
        .enqueue(
            &NewEntry {
                payload: &payload_fs,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    drop(coord_fs);

    let disp_fs = ws_fs.cli(&["queue", "dispatch", "--once", "--store", &fs_spec]);
    assert_eq!(
        disp_fs.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&disp_fs.stdout),
        String::from_utf8_lossy(&disp_fs.stderr)
    );
    let coord_fs = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    assert!(
        matches!(
            coord_fs.queue_entry(entry_fs).unwrap().state,
            EntryState::Claimed { .. }
        ),
        "state={:?} stdout={} stderr={}",
        coord_fs.queue_entry(entry_fs).unwrap().state,
        String::from_utf8_lossy(&disp_fs.stdout),
        String::from_utf8_lossy(&disp_fs.stderr),
    );

    // 2. postgres://... (MockPgServer) run + conclude + queue dispatch --once.
    let (_srv, pg_cfg, pg_url) = start_mock_pg();

    let ws_pg = PortWs::new(ok_script());
    let out_pg = ws_pg.cli(&[
        "run",
        "--bundle",
        ws_pg.bundle().to_str().unwrap(),
        "--feature",
        "cli-pg-ok",
        "--store",
        &pg_url,
    ]);
    assert_eq!(
        out_pg.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out_pg.stderr)
    );
    assert_eq!(parse_stdout(&out_pg)["status"], "completed");

    let ws_pg_q = PortWs::new(ok_script());
    let payload_pg = ws_pg_q.queued_payload("cli-pg-dispatch");
    let coord_pg = PgCoordinationStore::connect(&pg_cfg).unwrap();
    let entry_pg = coord_pg
        .enqueue(
            &NewEntry {
                payload: &payload_pg,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();
    drop(coord_pg);

    let disp_pg = ws_pg_q.cli(&["queue", "dispatch", "--once", "--store", &pg_url]);
    assert_eq!(
        disp_pg.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&disp_pg.stdout),
        String::from_utf8_lossy(&disp_pg.stderr)
    );
    let coord_pg = PgCoordinationStore::connect(&pg_cfg).unwrap();
    let pg_run_id = match coord_pg.queue_entry(entry_pg).unwrap().state {
        EntryState::Claimed { run, .. } => run,
        other => panic!("expected Claimed on PG, got {other:?}"),
    };
    drop(coord_pg);
    assert!(
        wait_until_completed(&ws_pg_q, &pg_run_id, &pg_url),
        "detached PG driver completed {pg_run_id}"
    );
}

#[test]
fn cli_port_entry_pg_resume_and_dispatch_edge_paths() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-edges");
    std::fs::create_dir_all(&fs_root).unwrap();
    let fs_spec = format!("fs:{}", fs_root.display());
    let sql_spec = format!("sqlite:{}", dir.path().join("sql-disp.db").display());

    // 1. Empty fs:<dir> queue dispatch --once prints deferred summary and exits 0.
    let ws = PortWs::new(ok_script());
    let empty_disp = ws.cli(&["queue", "dispatch", "--once", "--store", &fs_spec]);
    assert_eq!(empty_disp.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&empty_disp.stdout).contains("0 deferred"));

    // 2. Reclaimed entry on fs:<dir> queue dispatch --once prints reclaimed line and exits 1.
    let bad_payload = serde_json::json!({"bad": true}).to_string();
    let coord = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    coord
        .enqueue(
            &NewEntry {
                payload: &bad_payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    drop(coord);
    let rec_disp = ws.cli(&["queue", "dispatch", "--once", "--store", &fs_spec]);
    assert_eq!(rec_disp.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rec_disp.stdout).contains("reclaimed entry"));

    // 3. --store sqlite:<path> queue dispatch --once exercises RunBackend::Sqlite(Some(db)).
    let sql_disp = ws.cli(&["queue", "dispatch", "--once", "--store", &sql_spec]);
    assert_eq!(sql_disp.status.code(), Some(0));

    // 4. --enter work --continues latest on --store fs:<dir> exercises run_in_port's entry path.
    let first = ws.cli(&[
        "run",
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "fs-first",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(first.status.code(), Some(0));
    let entered = ws.cli(&[
        "run",
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "fs-continued",
        "--enter",
        "review",
        "--continues",
        "latest",
        "--store",
        &fs_spec,
    ]);
    assert_eq!(entered.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&entered.stderr).contains("cannot enter 'review'"),
        "stderr: {}",
        String::from_utf8_lossy(&entered.stderr)
    );
}

#[test]
fn cli_pg_park_retry_and_resume_work_over_mock_postgres() {
    // Park -> operator retry -> resume on --store postgres://... (MockPgServer).
    let (_srv, _pg_cfg, pg_url) = start_mock_pg();
    let ws_pg = PortWs::new(fail_then_ok_script());
    assert_eq!(
        ws_pg
            .cli(&[
                "run",
                "--bundle",
                ws_pg.bundle().to_str().unwrap(),
                "--feature",
                "pg-retry",
                "--store",
                &pg_url,
            ])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        ws_pg
            .cli(&[
                "runs", "operator", "--run", "latest", "retry", "--reason", "again", "--store",
                &pg_url,
            ])
            .status
            .code(),
        Some(0)
    );
    let pg_res = ws_pg.cli(&[
        "resume",
        "--bundle",
        ws_pg.bundle().to_str().unwrap(),
        "--run",
        "latest",
        "--store",
        &pg_url,
    ]);
    assert_eq!(
        pg_res.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&pg_res.stderr)
    );
    assert_eq!(parse_stdout(&pg_res)["status"], "completed");
}

#[test]
fn cli_slice2b_operator_store_parity_by_realm_preflight_and_queue_notice() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-op-parity");
    std::fs::create_dir_all(&fs_root).unwrap();
    let fs_spec = format!("fs:{}", fs_root.display());

    let ws = PortWs::new(json!({"seats": {
        "intake": [
            {"behavior": "fail", "error": "boom once"},
            {"behavior": "succeed", "result": {"result": "resolved"}}
        ],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}]
    }}));

    // 1. Start and park a run in fs:<dir>.
    let first = ws.cli(&[
        "run",
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "op-s2b",
        "--store",
        &fs_spec,
        "--no-view",
    ]);
    assert_eq!(first.status.code(), Some(2));
    let run_id = parse_stdout(&first)["run_id"].as_str().unwrap().to_string();

    // 2. Blank --run "" is rejected cleanly via shared selector::resolve.
    let blank = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "",
        "retry",
        "--reason",
        "blank selector",
        "--store",
        &fs_spec,
    ]);
    assert_ne!(blank.status.code(), Some(0));

    // 3. Empty --reason "" is rejected cleanly before writing anything.
    let empty_reason = ws.cli(&[
        "runs", "operator", "--run", &run_id, "retry", "--reason", "   ", "--store", &fs_spec,
    ]);
    assert_eq!(empty_reason.status.code(), Some(1));

    // 4. Unknown --by-realm on stop --cause superseded and conclude --cause superseded fails closed.
    let bad_stop = ws.cli(&[
        "runs",
        "operator",
        "--run",
        &run_id,
        "stop",
        "--cause",
        "superseded",
        "--by-realm",
        "ghost-realm",
        "--by-run",
        &run_id,
        "--reason",
        "cross-realm",
        "--store",
        &fs_spec,
    ]);
    assert_ne!(bad_stop.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&bad_stop.stderr).contains("ghost-realm"),
        "stderr={}",
        String::from_utf8_lossy(&bad_stop.stderr)
    );

    let bad_conclude = ws.cli(&[
        "runs",
        "conclude",
        "--run",
        &run_id,
        "--cause",
        "superseded",
        "--by-realm",
        "ghost-realm",
        "--by-run",
        &run_id,
        "--reason",
        "cross-realm",
        "--store",
        &fs_spec,
    ]);
    assert_ne!(bad_conclude.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&bad_conclude.stderr).contains("ghost-realm"));

    assert_operator_fail_closed_and_continue_flags(&ws, &fs_spec, &run_id);
}

fn assert_operator_fail_closed_and_continue_flags(ws: &PortWs, fs_spec: &str, run_id: &str) {
    // 5. Unsupported operator verbs (`acknowledge`, `settle`, `approve`) honour --store and fail
    //    closed (NEVER falling through to workspace SQLite).
    for verb in ["acknowledge", "settle", "approve"] {
        let out = ws.cli(&[
            "runs",
            "operator",
            "--run",
            run_id,
            verb,
            "--reason",
            "check fail closed",
            "--store",
            fs_spec,
        ]);
        assert_ne!(out.status.code(), Some(0));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("not supported on store backend"),
            "verb={verb} stderr={stderr}"
        );
    }

    // 6. Accepted retry prints `--store fs:...` in the continue instruction.
    let retry_ok = ws.cli(&[
        "runs", "operator", "--run", run_id, "retry", "--reason", "go again", "--store", fs_spec,
    ]);
    assert_eq!(retry_ok.status.code(), Some(0));
    let retry_err = String::from_utf8_lossy(&retry_ok.stderr);
    assert!(
        retry_err.contains("--store fs:"),
        "expected --store in retry stderr: {retry_err}"
    );

    // 7. Conclude and classify work against --store fs:<dir>.
    let conc = ws.cli(&[
        "runs",
        "conclude",
        "--run",
        run_id,
        "--cause",
        "withdrawn",
        "--reason",
        "close it",
        "--store",
        fs_spec,
    ]);
    assert_eq!(conc.status.code(), Some(3));
    let cls = ws.cli(&[
        "runs",
        "operator",
        "--run",
        run_id,
        "classify",
        "--cause",
        "withdrawn",
        "--reason",
        "re-confirm",
        "--store",
        fs_spec,
    ]);
    assert_eq!(cls.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&cls.stderr).contains("--store fs:"));

    // 8. `queue add --store fs:...` no longer prints the stale "no dispatcher reads this queue yet".
    let qadd = ws.cli(&[
        "queue",
        "add",
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "q-notice",
        "--reason",
        "enqueue",
        "--store",
        fs_spec,
    ]);
    assert_eq!(qadd.status.code(), Some(0));
    let qerr = String::from_utf8_lossy(&qadd.stderr);
    assert!(
        !qerr.contains("no dispatcher reads this queue yet"),
        "stale notice still printed: {qerr}"
    );
}

#[test]
fn cli_slice2b_dispatch_enforces_host_admission_spawns_detached_and_stands_on_store() {
    use rustix::process::{kill_process, Pid, Signal};

    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-disp-s2b");
    std::fs::create_dir_all(&fs_root).unwrap();
    let fs_spec = format!("fs:{}", fs_root.display());
    let ws = PortWs::new(ok_script());
    let payload = ws.queued_payload("detached-run");
    let coord = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    let entry = coord
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    drop(coord);

    // 1. Without host.json, queue dispatch --once --store fs:... defers (does not fail open).
    let no_host = ws.cli_without_host(&["queue", "dispatch", "--once", "--store", &fs_spec]);
    assert_eq!(no_host.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&no_host.stdout).contains("1 deferred"),
        "stdout={}",
        String::from_utf8_lossy(&no_host.stdout)
    );
    let coord = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    assert_eq!(coord.queue_entry(entry).unwrap().state, EntryState::Queued);
    drop(coord);

    // 2. Standing `brokkr queue dispatch --every 5 --store fs:...` honours --store, dispatches
    //    entry via detached driver, and stops cleanly on SIGTERM.
    let standing = crate::built::brokkr(["queue", "dispatch", "--every", "5", "--store", &fs_spec])
        .current_dir(ws.path())
        .env("XDG_CONFIG_HOME", ws.path().join(".test-config"))
        .env_remove("BROKKR_STORE_URL")
        .env_remove("PGPASSWORD")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Poll until entry is Claimed and its detached driver finishes the run (status == completed).
    let mut claimed_run = None;
    for _ in 0..80 {
        let coord = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
        if let EntryState::Claimed { run, .. } = coord.queue_entry(entry).unwrap().state {
            claimed_run = Some(run);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let run_id = claimed_run.expect("standing --store dispatcher claimed entry");

    let completed = wait_until_completed(&ws, &run_id, &fs_spec);
    let log_body = std::fs::read_to_string(fs_root.join("drivers").join(format!("{run_id}.log")))
        .unwrap_or_else(|e| format!("<no log: {e}>"));
    let last_insp = ws.cli(&[
        "runs", "inspect", "--run", &run_id, "--store", &fs_spec, "--json",
    ]);
    assert!(
        completed,
        "detached driver completed run {run_id}; log={log_body}; insp_rc={:?} out={} err={}",
        last_insp.status.code(),
        String::from_utf8_lossy(&last_insp.stdout),
        String::from_utf8_lossy(&last_insp.stderr),
    );
    assert!(
        fs_root
            .join("drivers")
            .join(format!("{run_id}.log"))
            .is_file(),
        "detached driver wrote log file"
    );

    // Send SIGTERM to standing dispatcher and confirm clean exit 0.
    let pid = Pid::from_raw(standing.id() as i32).unwrap();
    kill_process(pid, Signal::TERM).unwrap();
    let out = standing.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("dispatcher stopped"));
}

fn open_cli_op_fs_journal(
    ws: &PortWs,
    name: &str,
) -> (std::path::PathBuf, String, brokkr_store::ports::DynJournal) {
    use brokkr_store::ports::{
        DynJournal, FsEventLog, SqliteCoordinationStore, SqliteProjectionStore,
    };

    let fs_root = ws.path().join(name);
    std::fs::create_dir_all(&fs_root).unwrap();
    let fs_spec = format!("fs:{}", fs_root.display());
    let log = FsEventLog::open(fs_root.join("runs")).unwrap();
    let index = SqliteProjectionStore::open(fs_root.join("index.db")).unwrap();
    let queue = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    let journal = DynJournal::new(Box::new(log), Box::new(index), Box::new(queue)).unwrap();
    (fs_root, fs_spec, journal)
}

fn seed_residual_run_for_supersede(
    journal: &brokkr_store::ports::DynJournal,
    m: &serde_json::Value,
) -> u64 {
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::NewEvent;

    let r1 = journal
        .start_run(
            "run-res-cli",
            m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: serde_json::json!({"feature": "res", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    let mut prev_id = r1.event_id;
    let steps = [
        (
            EventType::PhaseEntered,
            serde_json::json!({"phase": "review"}),
            None,
            "2026-12-06T00:00:02Z",
        ),
        (
            EventType::EffectRequested,
            serde_json::json!({"effect_id": "fx-1", "phase": "review", "seat": "review"}),
            None,
            "2026-12-06T00:00:03Z",
        ),
        (
            EventType::EffectStarted,
            serde_json::json!({"effect_id": "fx-1", "attempt_id": "att-1"}),
            Some("att-1"),
            "2026-12-06T00:00:04Z",
        ),
        (
            EventType::EffectSucceeded,
            serde_json::json!({"effect_id": "fx-1", "attempt_id": "att-1", "result": {"result": "clean", "notes": "ok"}}),
            Some("att-1"),
            "2026-12-06T00:00:05Z",
        ),
        (
            EventType::TransitionDecided,
            serde_json::json!({"from": "review", "next": "done", "result": "clean", "rule_id": "r1", "inputs": {"high_risk_uncovered": true}}),
            None,
            "2026-12-06T00:00:06Z",
        ),
        (
            EventType::RunCompleted,
            serde_json::json!({"summary": "done"}),
            None,
            "2026-12-06T00:00:07Z",
        ),
    ];
    let mut finding_seq = 0;
    for (et, payload, att, ts) in steps {
        let ev = journal
            .append_event(
                "run-res-cli",
                NewEvent {
                    event_type: et,
                    payload,
                    causation_id: Some(&prev_id),
                    attempt_id: att,
                    ts,
                },
            )
            .unwrap();
        if et == EventType::TransitionDecided {
            finding_seq = ev.seq;
        }
        prev_id = ev.event_id;
    }
    finding_seq
}

#[test]
fn cli_operator_ports_classify_by_realm() {
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::NewEvent;
    use brokkr_store::Store;

    let ws = PortWs::new(fail_once_script());
    let (_fs_root, fs_spec, journal) = open_cli_op_fs_journal(&ws, "fs-op-classify");
    let m = serde_json::json!({"schema_version": "run-manifest/v14", "feature": "cli-ports"});
    // 1. Stopped run + realms.json citing a SQLite hearth -> `classify --by-realm`.
    let s1 = journal
        .start_run(
            "run-stop-realm",
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: serde_json::json!({"feature": "cli-ports", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    assert_port_classify_refuses_live_run(&ws, &fs_spec, &journal, &s1);
    journal
        .append_event(
            "run-stop-realm",
            NewEvent {
                event_type: EventType::RunStopped,
                payload: serde_json::json!({"reason": "stopped"}),
                causation_id: Some(&s1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
    let other_dir = ws.path().join("other-realm");
    std::fs::create_dir_all(&other_dir).unwrap();
    let mut other_store = Store::open(&ws.path().join(".brokkr/forge.db")).unwrap();
    other_store
        .create_run("cited-in-other", "f", "b", &m)
        .unwrap();
    other_store
        .append_next(
            "cited-in-other",
            EventType::RunStarted,
            serde_json::json!({"feature": "f", "manifest": m}),
            None,
            None,
        )
        .unwrap();
    let realms_path = ws.path().join("realms.json");
    std::fs::write(
        &realms_path,
        serde_json::to_vec(&serde_json::json!({
            "schema": "forge.realms/v9",
            "realms": [
                { "name": "here", "path": ws.path(), "default_branch": "main" },
                { "name": "other", "path": other_dir, "default_branch": "main" }
            ],
            "journal": ".brokkr/forge.db"
        }))
        .unwrap(),
    )
    .unwrap();
    let cls = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "run-stop-realm",
        "--store",
        &fs_spec,
        "--realms",
        realms_path.to_str().unwrap(),
        "classify",
        "--cause",
        "superseded",
        "--by-run",
        "cited-in-other",
        "--by-realm",
        "other",
        "--reason",
        "classified across realm",
    ]);
    assert_eq!(
        cls.status.code(),
        Some(0),
        "classify --by-realm failed: {}",
        String::from_utf8_lossy(&cls.stderr)
    );
}

fn assert_port_classify_refuses_live_run(
    ws: &PortWs,
    fs_spec: &str,
    journal: &brokkr_store::ports::DynJournal,
    first: &brokkr_core::EventEnvelope,
) {
    let running = ws.cli(&[
        "runs",
        "operator",
        "--run",
        first.run_id.as_str(),
        "--store",
        fs_spec,
        "classify",
        "--cause",
        "withdrawn",
        "--reason",
        "too soon",
    ]);
    assert_eq!(running.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&running.stderr)
            .contains(&format!("run '{}' is running", first.run_id)),
        "{}",
        String::from_utf8_lossy(&running.stderr)
    );
    assert_eq!(
        journal.head(&first.run_id).unwrap(),
        (first.seq, first.event_hash.clone())
    );
}

#[test]
fn cli_operator_ports_repair_late_tail() {
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::NewEvent;

    let ws = PortWs::new(fail_once_script());
    let (fs_root, fs_spec, journal) = open_cli_op_fs_journal(&ws, "fs-op-repair");
    let m = serde_json::json!({"schema_version": "run-manifest/v14", "feature": "cli-ports"});
    // 2. Late-tail run -> `repair` on `--store fs:...`.
    let l1 = journal
        .start_run(
            "run-late-cli",
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: serde_json::json!({"feature": "late", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    let l2 = journal
        .append_event(
            "run-late-cli",
            NewEvent {
                event_type: EventType::RunCompleted,
                payload: serde_json::json!({"summary": "done"}),
                causation_id: Some(&l1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
    let late_ev = NewEvent {
        event_type: EventType::PhaseEntered,
        payload: serde_json::json!({"phase": "late"}),
        causation_id: Some(&l2.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("run-late-cli", 3, "late-3".into(), &l2.event_hash);
    let late_dir = fs_root.join("runs/run-late-cli");
    let mut nd = std::fs::read_to_string(late_dir.join("events.ndjson")).unwrap();
    nd.push_str(&serde_json::to_string(&late_ev).unwrap());
    nd.push('\n');
    std::fs::write(late_dir.join("events.ndjson"), nd).unwrap();
    let _ = std::fs::remove_file(late_dir.join("tip.json"));

    let rep = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "run-late-cli",
        "--store",
        &fs_spec,
        "repair",
        "--reason",
        "repair late tail via cli",
    ]);
    assert_eq!(
        rep.status.code(),
        Some(0),
        "repair failed: {}",
        String::from_utf8_lossy(&rep.stderr)
    );
    assert!(String::from_utf8_lossy(&rep.stderr).contains("recorded repair at seq 4"));
}

#[test]
fn cli_operator_ports_supersede_refusals_and_acceptance() {
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::NewEvent;

    let ws = PortWs::new(fail_once_script());
    let (_fs_root, fs_spec, journal) = open_cli_op_fs_journal(&ws, "fs-op-supersede");
    let m = serde_json::json!({"schema_version": "run-manifest/v14", "feature": "cli-ports"});
    let _ = journal
        .start_run(
            "run-stop-realm",
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: serde_json::json!({"feature": "s", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    // 3. `supersede` on `--store fs:...`: missing --findings, missing --by-run, then valid.
    let no_find = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "run-stop-realm",
        "--store",
        &fs_spec,
        "supersede",
        "--reason",
        "missing findings",
    ]);
    assert_ne!(no_find.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&no_find.stderr).contains("supersede needs --findings"));

    let no_by = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "run-stop-realm",
        "--store",
        &fs_spec,
        "supersede",
        "--findings",
        "2",
        "--reason",
        "missing by",
    ]);
    assert_ne!(no_by.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&no_by.stderr).contains("supersede needs --by-run and --by-seq")
    );

    let finding_seq = seed_residual_run_for_supersede(&journal, &m);
    let c1 = journal
        .start_run(
            "run-close-cli",
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: serde_json::json!({"feature": "close", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    let c2 = journal
        .append_event(
            "run-close-cli",
            NewEvent {
                event_type: EventType::TransitionDecided,
                payload: serde_json::json!({"from": "review", "next": "done", "result": "clean", "rule_id": "r2"}),
                causation_id: Some(&c1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();

    let sup = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "run-res-cli",
        "--store",
        &fs_spec,
        "supersede",
        "--findings",
        &finding_seq.to_string(),
        "--by-run",
        "run-close-cli",
        "--by-seq",
        &c2.seq.to_string(),
        "--reason",
        "superseded via cli",
    ]);
    assert_eq!(
        sup.status.code(),
        Some(0),
        "supersede failed: {}",
        String::from_utf8_lossy(&sup.stderr)
    );
    assert!(String::from_utf8_lossy(&sup.stderr).contains("recorded supersede"));
}

#[test]
fn cli_operator_ports_retry_member_refusals() {
    let ws = PortWs::new(fail_once_script());
    let (_fs_root, fs_spec, journal) = open_cli_op_fs_journal(&ws, "fs-op-retry-ref");
    let m = serde_json::json!({"schema_version": "run-manifest/v14", "feature": "cli-ports"});
    let _ = seed_residual_run_for_supersede(&journal, &m);
    // 4. `retry --member` on `--store fs:...`: FoldRefused on a completed run, CarryRefused on a
    //    non-panel parked run.
    let bundle = ws.bundle();
    let fold_ref = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "run-res-cli",
        "--store",
        &fs_spec,
        "retry",
        "--member",
        "alpha",
        "--bundle",
        bundle.to_str().unwrap(),
        "--reason",
        "retry completed",
    ]);
    assert_eq!(fold_ref.status.code(), Some(1));

    let started = ws.cli(&[
        "run",
        "--bundle",
        bundle.to_str().unwrap(),
        "--feature",
        "member-park-test",
        "--store",
        &fs_spec,
        "--no-view",
    ]);
    assert_eq!(
        started.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    let carry_ref = ws.cli(&[
        "runs",
        "operator",
        "--run",
        "latest",
        "--store",
        &fs_spec,
        "retry",
        "--member",
        "alpha",
        "--bundle",
        bundle.to_str().unwrap(),
        "--reason",
        "retry non-panel",
    ]);
    assert_eq!(carry_ref.status.code(), Some(1));
    assert!(
        !String::from_utf8_lossy(&carry_ref.stderr).is_empty(),
        "expected CarryRefused message"
    );
}

#[test]
fn cli_operator_ports_retry_member_disposes_panel_member() {
    let ws = PortWs::new(fail_once_script());
    let (_fs_root, _fs_spec, _journal) = open_cli_op_fs_journal(&ws, "fs-op-retry-ok");
    // 5. Panel run parked on member `security` -> `retry --member security --store fs:...`
    //    succeeds (`MemberRetryOutcome::Disposed`).
    let clear = json!({"max_residual_severity": "none", "has_security_residual": false});
    let panel_ws = PortWs::new(json!({"seats": {
        "intake": [{"behavior": "succeed", "result": {"result": "resolved"}}],
        "review:correctness": [{"behavior": "succeed", "result": {"result": "clean", "inputs": clear, "notes": "settled"}}],
        "review:security": [
            {"behavior": "fail", "error": "member down"},
            {"behavior": "succeed", "result": {"result": "clean", "inputs": clear, "notes": "retried"}}
        ],
    }}));
    let bpath = panel_ws.bundle().join("bundle.json");
    let mut cfg: Value = serde_json::from_str(&std::fs::read_to_string(&bpath).unwrap()).unwrap();
    let mut panel = serde_json::Map::new();
    panel.insert("correctness".into(), crate::fake_office::of("review-panel"));
    panel.insert("security".into(), crate::fake_office::of("review-panel"));
    let seat = cfg["seats"]["review"].as_object_mut().unwrap();
    seat.insert("panel".into(), Value::Object(panel));
    seat.insert("aggregate".into(), json!("review-panel"));
    seat.insert(
        "results".into(),
        json!(["clean", "residual", "security-hold"]),
    );
    seat.remove("agent");
    std::fs::write(&bpath, serde_json::to_string(&cfg).unwrap()).unwrap();
    let panel_policy = build_policy_json(&[
        ("INTAKE-OK", "intake", "resolved", "review", "framed"),
        ("REVIEW-CLEAN", "review", "clean", "done", "clean"),
        ("REVIEW-RES", "review", "residual", "intake", "residual"),
        (
            "REVIEW-SEC",
            "review",
            "security-hold",
            "intake",
            "security",
        ),
    ]);
    std::fs::write(panel_ws.bundle().join("policy.json"), panel_policy).unwrap();

    let panel_fs = format!("fs:{}", panel_ws.path().join("panel-fs").display());
    let panel_parked = panel_ws.cli(&[
        "run",
        "--bundle",
        panel_ws.bundle().to_str().unwrap(),
        "--feature",
        "panel-member-port",
        "--store",
        &panel_fs,
        "--no-view",
    ]);
    assert_eq!(
        panel_parked.status.code(),
        Some(2),
        "expected panel run to park: {}",
        String::from_utf8_lossy(&panel_parked.stderr)
    );
    let member_retry = panel_ws.cli(&[
        "runs",
        "operator",
        "--run",
        "latest",
        "--store",
        &panel_fs,
        "retry",
        "--member",
        "security",
        "--bundle",
        panel_ws.bundle().to_str().unwrap(),
        "--reason",
        "retry failed security member",
    ]);
    assert_eq!(
        member_retry.status.code(),
        Some(0),
        "panel retry --member failed: {}",
        String::from_utf8_lossy(&member_retry.stderr)
    );
    let member_stderr = String::from_utf8_lossy(&member_retry.stderr);
    assert!(
        member_stderr.contains("recorded operator retry"),
        "got: {member_stderr}"
    );
    assert!(
        member_stderr.contains("--store fs:"),
        "got: {member_stderr}"
    );
}

#[test]
fn queue_repin_releases_latched_fs_entry_and_drive_formats_generation_cleanly() {
    let ws = PortWs::new(json!([{"status": "ok", "result": "resolved"}]));
    crate::brokkr_folder::git(ws.path(), &["branch", "-M", "main"]);
    let fs_dir = ws.path().join("fs-repin-e2e");
    std::fs::create_dir_all(&fs_dir).unwrap();
    let target = format!("fs:{}", fs_dir.display());
    let write_map = |boundary: &str| {
        let map = json!({
            "schema": "forge.realms/v4",
            "journal": "forge.db",
            "realms": [{"name": "here", "path": ".", "default_branch": "main", "boundary": boundary}]
        });
        std::fs::write(ws.path().join("realms.json"), map.to_string()).unwrap();
    };
    write_map("namespace");

    let added = ws.cli(&[
        "queue",
        "add",
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "repin-e2e",
        "--reason",
        "q",
        "--realms",
        "realms.json",
        "--store",
        &target,
    ]);
    assert_eq!(
        added.status.code(),
        Some(0),
        "add: {}",
        String::from_utf8_lossy(&added.stderr)
    );

    write_map("open");
    let tick = ws.cli(&["queue", "dispatch", "--once", "--store", &target]);
    assert_eq!(
        tick.status.code(),
        Some(0),
        "tick: {}",
        String::from_utf8_lossy(&tick.stderr)
    );
    let coord = SqliteCoordinationStore::open(fs_dir.join("queue.db")).unwrap();
    let entry = brokkr_store::EntryId(1);
    let qe = coord.queue_entry(entry).unwrap();
    assert!(
        qe.latch.is_some(),
        "entry={qe:?}, tick_out={}, tick_err={}",
        String::from_utf8_lossy(&tick.stdout),
        String::from_utf8_lossy(&tick.stderr)
    );

    let repinned = ws.cli(&[
        "queue",
        "repin",
        "1",
        "--reason",
        "accept drift",
        "--store",
        &target,
    ]);
    assert_eq!(
        repinned.status.code(),
        Some(0),
        "repin stderr: {}",
        String::from_utf8_lossy(&repinned.stderr)
    );
    assert!(coord.queue_entry(entry).unwrap().latch.is_none());

    // Claim mismatch formatting in `brokkr queue dispatch drive`: no Debug Some(Generation(...)).
    let g = coord.dispatch_hold(std::process::id()).unwrap();
    let _ = coord
        .claim_next(
            &brokkr_store::ports::ClaimRequest {
                worker: "w-e2e",
                generation: g,
                now: "2026-12-06T00:00:01Z",
            },
            &mut |_| brokkr_store::ports::Judgement::Admit,
        )
        .unwrap();
    coord
        .queue_link_port(entry, "w-e2e", g, "run-e2e-claim", "linked")
        .unwrap();
    let wrong = ws.cli(&[
        "queue",
        "dispatch",
        "drive",
        "--store",
        &target,
        "--entry=1",
        "--claim=999",
    ]);
    assert_ne!(wrong.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&wrong.stderr);
    assert!(
        stderr.contains(&format!("does not match active claim ({})", g.0))
            && !stderr.contains("Some(")
            && !stderr.contains("Generation("),
        "unexpected claim-mismatch stderr: {stderr}"
    );
}

#[test]
fn delivery_handlers_refuse_conflicting_store_and_db_before_opening_either() {
    let ws = PortWs::new(ok_script());
    let bundle = ws.bundle();
    let bundle = bundle.to_str().unwrap();
    let db = ws.path().join("would-create.db");
    let fs_root = ws.path().join("would-create");
    let fs_spec = format!("fs:{}", fs_root.display());
    for command in [
        vec!["run", "--bundle", bundle, "--feature", "conflict"],
        vec!["resume", "--bundle", bundle, "--run", "missing"],
        vec![
            "runs",
            "conclude",
            "--run",
            "missing",
            "--cause",
            "withdrawn",
            "--reason",
            "check store resolution",
        ],
    ] {
        let args = [
            command.as_slice(),
            &["--store", &fs_spec, "--db", db.to_str().unwrap()],
        ]
        .concat();
        let result = ws.cli(&args);
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&result.stderr).trim(),
            "error: --store and --db are mutually exclusive; pass one or the other",
            "{args:?}"
        );
    }
    assert!(!db.exists());
    assert!(!fs_root.exists());
}

mod http;
pub(crate) use http::with_pg_reader;
mod http_r7;
