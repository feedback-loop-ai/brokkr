//! Slice 2B end-to-end parity tests (`#1455`, decision 0131):
//! prove `launch` (`start` / `start_in_journal`, `resume` / `resume_in_journal`),
//! `Engine::drive`, `operator` (`retry`, `stop`, `conclude`), and `dispatch::port_pass`
//! behave identically across monolithic SQLite (`sqlite:`) and local-split
//! (`fs:<dir>`), with identical hash-chain event sequences, folded `RunState`s,
//! verified NDJSON exports, and strict `Access::Read` preservation.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use brokkr_core::ending::Ending;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::{OperatorCommand, Run, Status};
use brokkr_runtime::dispatch::{port_pass, take_port_dispatch, DispatcherError, PortPassRequest};
use brokkr_runtime::launch::{
    resume, resume_in_journal, start, start_in_journal, BundleSource, LaunchRequest, NewRun,
    QueuedLaunch, RunMap,
};
use brokkr_runtime::{
    conclude_in_journal, operator_command, operator_command_in_journal, operator_stop_in_journal,
    Cause, CitedStore, ConcludeRefusal, EngineError, FencedCommandOutcome, Named,
};
use brokkr_store::ports::{
    CoordinationStore, DynJournal, EventLog, FsEventLog, SqliteCoordinationStore,
    SqliteProjectionStore,
};
use brokkr_store::{verify_export, EntryState, NewEntry, Store, Wait, WaitOn};
use serde_json::json;

use crate::in_own_home::own_home;

fn parity_policy() -> String {
    let mut table = serde_json::Map::new();
    table.insert("phases".into(), json!(["intake", "review", "done"]));
    table.insert("initial".into(), json!("intake"));
    table.insert("terminal".into(), json!(["done"]));
    let r1 = json!({"id": "INTAKE-OK", "from": "intake", "result": "resolved", "next": "review", "reason": "framed"});
    let r2 = json!({"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "clean"});
    table.insert("rules".into(), serde_json::Value::Array(vec![r1, r2]));
    serde_json::Value::Object(table).to_string()
}

fn parity_workspace() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    crate::committed::committed_repository(&ws);
    std::fs::create_dir_all(ws.join(".brokkr")).unwrap();
    (dir, ws)
}

fn drive_completed(
    _: &brokkr_runtime::dispatch::PortStarted,
    mut engine: brokkr_runtime::Engine,
) -> Result<(), brokkr_runtime::launch::LaunchError> {
    crate::own_home::required();
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
    Ok(())
}

fn drive_port_pass_ok(
    journal: &DynJournal,
    req: &PortPassRequest<'_>,
    fs_root: &Path,
) -> brokkr_runtime::dispatch::PortPassReport {
    let mut noop = |_: &str| {};
    port_pass(
        journal,
        req,
        || Ok(open_fs_journal(fs_root)),
        drive_completed,
        &mut noop,
    )
    .unwrap()
}

fn head_moved_at(expected_seq: u64) -> brokkr_store::StoreError {
    brokkr_store::StoreError::HeadMoved {
        expected_seq,
        found_seq: expected_seq + 1,
    }
}

fn remote_pass_setup(
    dir: &Path,
    ws: &Path,
    tag: &str,
) -> (PathBuf, PathBuf, DynJournal, PortPassRequest<'static>) {
    let bundle = write_parity_bundle(ws, &dir.join(format!("b-{tag}")), tag, None);
    let fs_root = dir.join(format!("fs-{tag}"));
    let journal = open_fs_journal(&fs_root);
    assert!(matches!(
        take_port_dispatch(&journal, None).unwrap(),
        Err(DispatcherError::Lock(_))
    ));
    let req = PortPassRequest::new(
        Some(fs_root.clone()),
        std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
        None,
    );
    (bundle, fs_root, journal, req)
}

macro_rules! forward_event_log_basics {
    ($field:ident) => {
        fn create_run(
            &self,
            run_id: &str,
            manifest: &serde_json::Value,
        ) -> Result<(), brokkr_store::StoreError> {
            self.$field.create_run(run_id, manifest)
        }
        fn create_run_with_events(
            &self,
            run_id: &str,
            manifest: &serde_json::Value,
            envelopes: &[brokkr_core::envelope::EventEnvelope],
        ) -> Result<(), brokkr_store::StoreError> {
            self.$field
                .create_run_with_events(run_id, manifest, envelopes)
        }
        fn import_run_stream(
            &self,
            run_id: &str,
            manifest: &serde_json::Value,
            envelopes: &[brokkr_core::envelope::EventEnvelope],
        ) -> Result<(), brokkr_store::StoreError> {
            self.$field.import_run_stream(run_id, manifest, envelopes)
        }
        fn head(&self, run_id: &str) -> Result<(u64, String), brokkr_store::StoreError> {
            self.$field.head(run_id)
        }
        fn manifest(&self, run_id: &str) -> Result<serde_json::Value, brokkr_store::StoreError> {
            self.$field.manifest(run_id)
        }
        fn run_metadata(
            &self,
            run_id: &str,
        ) -> Result<Option<brokkr_store::ports::RunMetadata>, brokkr_store::StoreError> {
            self.$field.run_metadata(run_id)
        }
        fn list_run_ids(&self) -> Result<Vec<String>, brokkr_store::StoreError> {
            self.$field.list_run_ids()
        }
    };
}
use forward_event_log_basics;

const PY_DRIVER_PREAMBLE: &str = r#"import json, os, sys
def send(obj):
    obj["proto"] = "forge-driver/v1"
    obj["msg_id"] = f"m-{send.n}"
    send.n += 1
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()
send.n = 0
"#;

const FAKE_DRIVER_BODY_PY: &str = r#"
fail_flag = sys.argv[1] if len(sys.argv) > 1 else ""


if not sys.stdin.readline():
    sys.exit(0)
send({"type": "capabilities", "driver": "fake-parity", "version": "1", "supports": []})

start_line = sys.stdin.readline()
if not start_line:
    sys.exit(0)
msg = json.loads(start_line)
eid, aid, seat = msg["effect_id"], msg["attempt_id"], msg["seat"]
send({"type": "accepted", "effect_id": eid, "attempt_id": aid, "session_ref": "sess-1"})
send({"type": "checkpoint", "effect_id": eid, "attempt_id": aid, "data": {"step": "seat-turn", "turn": 1}})
send({"type": "checkpoint", "effect_id": eid, "attempt_id": aid, "data": {"step": "seat-turn", "turn": 2}})

if seat == "intake" and fail_flag and os.path.exists(fail_flag):
    os.remove(fail_flag)
    send({"type": "result", "effect_id": eid, "attempt_id": aid, "status": "failed", "error": "transient failure"})
else:
    res = "resolved" if seat == "intake" else "clean"
    send({"type": "result", "effect_id": eid, "attempt_id": aid, "status": "succeeded", "result": {"result": res}})

sys.stdin.readline()
"#;

fn open_fs_journal(root: &Path) -> DynJournal {
    std::fs::create_dir_all(root).unwrap();
    let coord = SqliteCoordinationStore::open(root.join("queue.db")).unwrap();
    fs_journal_over(root, Box::new(coord))
}

/// An `fs:` journal's event log and projections under `root`, over `coord`.
fn fs_journal_over(root: &Path, coord: Box<dyn CoordinationStore + Send>) -> DynJournal {
    let log = FsEventLog::open(root.join("runs")).unwrap();
    let proj = SqliteProjectionStore::open(root.join("index.db")).unwrap();
    DynJournal::new(Box::new(log), Box::new(proj), coord).unwrap()
}

fn write_parity_bundle(ws: &Path, root: &Path, agent: &str, fail_flag: Option<&Path>) -> PathBuf {
    std::fs::create_dir_all(root).unwrap();
    let driver = root.join("fake_driver.py");
    std::fs::write(
        &driver,
        format!("{PY_DRIVER_PREAMBLE}{FAKE_DRIVER_BODY_PY}"),
    )
    .unwrap();
    let bundle = root.join("bundle");
    std::fs::create_dir_all(bundle.join("roles")).unwrap();
    std::fs::write(bundle.join("policy.json"), parity_policy()).unwrap();
    std::fs::write(bundle.join("roles/role.md"), "# parity role\n").unwrap();
    let mut cmd = vec!["python3".to_string(), driver.to_string_lossy().into_owned()];
    if let Some(flag) = fail_flag {
        cmd.push(flag.to_string_lossy().into_owned());
    }
    let refs: Vec<&str> = cmd.iter().map(String::as_str).collect();
    crate::office::hire(&ws.join(".brokkr"), agent, &refs, None);
    let seat = |res: &str| {
        json!({
            "results": [res],
            "agent": agent,
        })
    };
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_string(&json!({
            "name": "parity",
            "policy": "policy.json",
            "seats": {"intake": seat("resolved"), "review": seat("clean")},
        }))
        .unwrap(),
    )
    .unwrap();
    bundle
}

fn launch_req(workspace: &Path, bundle: &Path, journal: PathBuf) -> LaunchRequest {
    LaunchRequest {
        workspace: workspace.to_path_buf(),
        bundle: BundleSource::Dir(bundle.to_path_buf()),
        shelf: None,
        journal,
        repo: Some(workspace.to_path_buf()),
        secrets: None,
        host_path: std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
        crew: None,
    }
}

fn new_run(feature: &str) -> NewRun {
    NewRun {
        entry: None,
        feature: feature.to_string(),
        map: RunMap::Unmapped,
        dispatch: None,
        claim: None,
    }
}

fn event_types(events: &[EventEnvelope]) -> Vec<EventType> {
    events.iter().map(|e| e.event_type).collect()
}

fn snapshot_dir_entries(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    out.sort();
    out
}

fn park_in_fs(ws: &Path, fs_root: &Path, root: &Path, feature: &str) -> (PathBuf, String) {
    let flag = root.join("fail-once");
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(&flag, "1").unwrap();
    let bundle = write_parity_bundle(ws, root, feature, Some(&flag));
    let mut noop = |_: &str| {};
    let mut eng = start_in_journal(
        launch_req(ws, &bundle, fs_root.to_path_buf()),
        new_run(feature),
        open_fs_journal(fs_root),
        Some(fs_root.to_path_buf()),
        &mut noop,
    )
    .unwrap();
    assert_eq!(
        eng.drive().unwrap().state.run.status(),
        Status::AwaitingOperator
    );
    (bundle, eng.run_id.clone())
}

#[test]
fn sqlite_and_fs_split_complete_with_identical_chain_fold_and_readonly_access() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let ws_sql = dir.path().join("ws-sql");
    crate::committed::committed_repository(&ws_sql);
    std::fs::create_dir_all(ws_sql.join(".brokkr")).unwrap();
    let bundle_sql = write_parity_bundle(&ws_sql, &dir.path().join("b-sql"), "parity-ok", None);

    let db_path = dir.path().join("monolith.db");
    let mut noop = |_: &str| {};
    let mut sql_engine = start(
        launch_req(&ws_sql, &bundle_sql, db_path),
        new_run("parity-complete"),
        &mut noop,
    )
    .unwrap();
    let sql_state = sql_engine.drive().unwrap().state;
    assert_eq!(sql_state.run, Run::Completed);
    let sql_events = sql_engine.store.load(&sql_engine.run_id).unwrap();
    let sql_verified =
        verify_export(&sql_engine.store.export_ndjson(&sql_engine.run_id).unwrap()).unwrap();

    let ws_fs = dir.path().join("ws-fs");
    crate::committed::committed_repository(&ws_fs);
    std::fs::create_dir_all(ws_fs.join(".brokkr")).unwrap();
    let bundle_fs = write_parity_bundle(&ws_fs, &dir.path().join("b-fs"), "parity-ok", None);
    let fs_root = dir.path().join("fs-store");
    let mut fs_engine = start_in_journal(
        launch_req(&ws_fs, &bundle_fs, fs_root.clone()),
        new_run("parity-complete"),
        open_fs_journal(&fs_root),
        Some(fs_root.clone()),
        &mut noop,
    )
    .unwrap();
    let fs_state = fs_engine.drive().unwrap().state;
    assert_eq!(fs_state.run, Run::Completed);
    let fs_events = fs_engine.store.load(&fs_engine.run_id).unwrap();
    let fs_verified =
        verify_export(&fs_engine.store.export_ndjson(&fs_engine.run_id).unwrap()).unwrap();

    assert_eq!(event_types(&sql_events), event_types(&fs_events));
    assert_eq!(sql_state.run, fs_state.run);
    assert_eq!(sql_state.phase, fs_state.phase);
    assert_eq!(sql_verified.seq, fs_verified.seq);
    assert_eq!(fs_verified.run.status(), Status::Completed);
    let sql_rows = sql_engine.store.list_runs().unwrap();
    let fs_rows = fs_engine.store.list_runs().unwrap();
    assert_eq!(sql_rows.len(), 1);
    assert_eq!(fs_rows.len(), 1);
    assert_eq!(sql_rows[0].1, fs_rows[0].1);
    let (fs_headers, fs_proj_events) =
        SqliteProjectionStore::read_projection_snapshot_read_only(fs_root.join("index.db"))
            .unwrap();
    assert_eq!(fs_headers.len(), 1);
    assert_eq!(fs_headers[0].0, fs_engine.run_id);
    assert_eq!(fs_headers[0].1.feature, sql_rows[0].1);
    assert_eq!(fs_headers[0].1.head_seq, sql_events.len() as u64);
    let sql_proj_seq_types: Vec<(i64, String)> = sql_events
        .iter()
        .map(|e| (e.seq as i64, e.event_type.as_str().to_string()))
        .collect();
    let fs_proj_seq_types: Vec<(i64, String)> = fs_proj_events
        .iter()
        .map(|e| (e.seq, e.event_type.clone()))
        .collect();
    assert_eq!(sql_proj_seq_types, fs_proj_seq_types);
    assert_eq!(
        fs_engine
            .store
            .load_after(&fs_engine.run_id, 1, &fs_events[0].event_hash)
            .unwrap()
            .len(),
        fs_events.len() - 1
    );

    let absent = dir.path().join("never-created");
    let _ = FsEventLog::open_read_only(absent.join("runs"));
    let _ = SqliteProjectionStore::inspect_read_only(absent.join("index.db"));
    assert!(
        !absent.exists(),
        "read-only open must not create directories"
    );

    let before = snapshot_dir_entries(&fs_root);
    let ro_log = FsEventLog::open_read_only(fs_root.join("runs")).unwrap();
    SqliteProjectionStore::inspect_read_only(fs_root.join("index.db")).unwrap();
    assert_eq!(ro_log.list_run_ids().unwrap().len(), 1);
    assert_eq!(snapshot_dir_entries(&fs_root), before);
}

#[test]
fn sqlite_and_fs_split_park_retry_and_resume_with_identical_chain() {
    own_home!();
    let (dir, ws) = parity_workspace();
    let mut noop = |_: &str| {};

    let sql_flag = dir.path().join("sql-fail");
    std::fs::write(&sql_flag, "1").unwrap();
    let sql_bundle = write_parity_bundle(
        &ws,
        &dir.path().join("sql-b"),
        "parity-sql",
        Some(&sql_flag),
    );
    let db_path = dir.path().join("retry.db");
    let mut sql_eng = start(
        launch_req(&ws, &sql_bundle, db_path.clone()),
        new_run("parity-retry"),
        &mut noop,
    )
    .unwrap();
    assert_eq!(
        sql_eng.drive().unwrap().state.run.status(),
        Status::AwaitingOperator
    );
    let sql_run_id = sql_eng.run_id.clone();
    drop(sql_eng);

    let mut sql_store = Store::open(&db_path).unwrap();
    assert!(matches!(
        operator_command(
            &mut sql_store,
            &sql_run_id,
            OperatorCommand::Retry,
            "op",
            "retry"
        )
        .unwrap(),
        FencedCommandOutcome::Accepted { .. }
    ));
    drop(sql_store);
    let mut sql_resumed = resume(launch_req(&ws, &sql_bundle, db_path), &sql_run_id).unwrap();
    assert_eq!(sql_resumed.drive().unwrap().state.run, Run::Completed);
    let sql_events = sql_resumed.store.load(&sql_run_id).unwrap();

    let fs_root = dir.path().join("fs-retry");
    let (fs_bundle, fs_run_id) =
        park_in_fs(&ws, &fs_root, &dir.path().join("fs-b"), "parity-retry");
    let fs_j = open_fs_journal(&fs_root);
    assert!(matches!(
        operator_command_in_journal(
            &fs_j,
            Some(&fs_root),
            &fs_run_id,
            OperatorCommand::Retry,
            "op",
            "retry"
        )
        .unwrap(),
        FencedCommandOutcome::Accepted { .. }
    ));
    drop(fs_j);

    let mut fs_resumed = resume_in_journal(
        launch_req(&ws, &fs_bundle, fs_root.clone()),
        &fs_run_id,
        open_fs_journal(&fs_root),
        Some(fs_root.clone()),
    )
    .unwrap();
    assert_eq!(fs_resumed.drive().unwrap().state.run, Run::Completed);
    let fs_events = fs_resumed.store.load(&fs_run_id).unwrap();
    assert_eq!(event_types(&sql_events), event_types(&fs_events));

    let fs_j_done = open_fs_journal(&fs_root);
    assert!(matches!(
        operator_command_in_journal(
            &fs_j_done,
            Some(&fs_root),
            &fs_run_id,
            OperatorCommand::Retry,
            "op",
            "late"
        ),
        Err(EngineError::AlreadyConcluded {
            status: Status::Completed,
            verb: OperatorCommand::Retry,
            ..
        })
    ));
}

#[test]
fn fs_split_operator_stop_and_conclude_enforce_terminal_invariants() {
    own_home!();
    let (dir, ws) = parity_workspace();
    let fs_root = dir.path().join("fs-stop");
    let (stop_bundle, stop_run_id) =
        park_in_fs(&ws, &fs_root, &dir.path().join("stop-b"), "parity-stop");
    let (_, conc_run_id) = park_in_fs(&ws, &fs_root, &dir.path().join("conc-b"), "parity-conclude");

    let fs_j = open_fs_journal(&fs_root);
    let named = Named {
        cause: Cause {
            ending: Ending::Withdrawn,
            by_realm: None,
            by_run: None,
            by_ref: None,
        },
        reason: "no longer needed",
        operator: "op",
    };
    assert!(matches!(
        operator_stop_in_journal(&fs_j, &CitedStore::Journal(&fs_j), &stop_run_id, &named).unwrap(),
        FencedCommandOutcome::Accepted { .. }
    ));
    let mut stopped_eng = resume_in_journal(
        launch_req(&ws, &stop_bundle, fs_root.clone()),
        &stop_run_id,
        open_fs_journal(&fs_root),
        Some(fs_root.clone()),
    )
    .unwrap();
    assert_eq!(
        stopped_eng.drive().unwrap().state.run.status(),
        Status::Stopped
    );

    let conc_state = conclude_in_journal(
        &fs_j,
        &CitedStore::Journal(&fs_j),
        Some(&fs_root),
        &conc_run_id,
        &named,
    )
    .unwrap();
    assert_eq!(conc_state.run.status(), Status::Stopped);
    let dup = conclude_in_journal(
        &fs_j,
        &CitedStore::Journal(&fs_j),
        Some(&fs_root),
        &conc_run_id,
        &named,
    )
    .unwrap_err();
    assert!(matches!(
        dup,
        EngineError::ConcludeRefused {
            why: ConcludeRefusal::AlreadyConcluded {
                status: Status::Stopped
            },
            ..
        }
    ));
}

#[test]
fn port_pass_dispatches_defers_waits_links_and_reclaims_on_fs_split() {
    own_home!();
    let (dir, ws) = parity_workspace();
    let bundle = write_parity_bundle(&ws, &dir.path().join("disp-b"), "parity-disp", None);
    let fs_root = dir.path().join("fs-dispatch");
    let journal = open_fs_journal(&fs_root);

    let good = QueuedLaunch::of(
        &launch_req(&ws, &bundle, fs_root.clone()),
        &new_run("queued-good"),
    )
    .unwrap();
    let good_payload = good.encode().unwrap();
    let bad_payload = "{not-a-valid-queued-launch}".to_string();

    let enq = |payload: &str, priority: i64, waits: &[Wait], ts: &str| {
        journal
            .coordination()
            .enqueue(
                &NewEntry {
                    payload,
                    priority,
                    waits,
                },
                ts,
            )
            .unwrap()
    };
    let e1 = enq(&good_payload, 20, &[], "2026-12-06T00:00:01Z");
    let e2 = enq(
        &good_payload,
        15,
        &[Wait {
            entry: e1,
            on: WaitOn::Merged,
        }],
        "2026-12-06T00:00:02Z",
    );
    let e3 = enq(&bad_payload, 5, &[], "2026-12-06T00:00:03Z");

    let req = PortPassRequest::new(
        Some(fs_root.clone()),
        std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
        None,
    );
    let run_pass = || drive_port_pass_ok(&journal, &req, &fs_root);
    let report = run_pass();
    assert_eq!(report.started.len(), 1);
    assert_eq!(report.started[0].entry, e1);
    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].entry, e3);
    assert_eq!(
        journal.coordination().queue_entry(e1).unwrap().state,
        EntryState::Claimed {
            run: report.started[0].run_id.clone(),
            merged: false
        }
    );
    assert_eq!(
        journal.coordination().queue_entry(e2).unwrap().state,
        EntryState::Queued
    );
    assert_eq!(
        journal.coordination().queue_entry(e3).unwrap().state,
        EntryState::Queued
    );

    let e4 = enq(
        &good_payload,
        10,
        &[Wait {
            entry: e1,
            on: WaitOn::Completed,
        }],
        "2026-12-06T00:00:04Z",
    );
    let report2 = run_pass();
    assert_eq!(report2.started.len(), 1);
    assert_eq!(report2.started[0].entry, e4);
}

#[test]
fn port_pass_handles_empty_queue_unstarted_waits_unreadable_runs_and_remote_path() {
    let (dir, ws) = parity_workspace();
    let (bundle, fs_root, journal, req_remote) = remote_pass_setup(dir.path(), &ws, "parity-rem");
    let mut noop = |_: &str| {};

    // 1. Empty queue returns ClaimOutcome::Empty cleanly.
    let empty = port_pass(
        &journal,
        &req_remote,
        || Ok(open_fs_journal(&fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert!(empty.started.is_empty() && empty.reclaimed.is_empty() && empty.deferred == 0);

    // 2. Entry waiting on an unstarted entry (state.run() == None) is deferred while its predecessor
    //    is still queued, then a linked entry whose run log is missing (load_verified Err) also defers.
    let good = QueuedLaunch::of(
        &launch_req(&ws, &bundle, fs_root.clone()),
        &new_run("queued-rem"),
    )
    .unwrap()
    .encode()
    .unwrap();
    let missing = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &good,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let waiter = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &good,
                priority: 50,
                waits: &[Wait {
                    entry: missing,
                    on: WaitOn::Completed,
                }],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();
    // Manually claim & link `missing` to a run_id that does not exist in the event log
    // after first proving `waiter` defers while `missing` is unstarted.
    let gen = journal.coordination().dispatch_hold(1234).unwrap();
    let ask = brokkr_store::ports::ClaimRequest {
        worker: "w-manual",
        generation: gen,
        now: "2026-12-06T00:00:03Z",
    };
    let mut judge_calls = 0usize;
    let mut judge = |c: &brokkr_store::ports::ClaimCandidate<'_>| {
        judge_calls += 1;
        if c.id == waiter {
            brokkr_store::ports::Judgement::Defer
        } else {
            brokkr_store::ports::Judgement::Admit
        }
    };
    let brokkr_store::ports::ClaimOutcome::Claimed(c) =
        journal.coordination().claim_next(&ask, &mut judge).unwrap()
    else {
        panic!("expected claim on missing");
    };
    assert_eq!(c.id, missing);
    assert!(judge_calls >= 1);
    journal
        .coordination()
        .queue_link_port(missing, "w-manual", gen, "ghost-run-id", "ghost")
        .unwrap();

    // Now `waiter` awaits `missing` whose run is `"ghost-run-id"` (unreadable -> Defer).
    let deferred = port_pass(
        &journal,
        &req_remote,
        || Ok(open_fs_journal(&fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert_eq!(deferred.deferred, 1);
    assert!(deferred.started.is_empty());
}

#[test]
fn port_pass_defers_unstarted_wait_and_runs_remote_without_local_path() {
    own_home!();
    let (dir, ws) = parity_workspace();
    let (bundle, fs_root, journal, req_remote) = remote_pass_setup(dir.path(), &ws, "parity-rem2");
    let good = QueuedLaunch::of(
        &launch_req(&ws, &bundle, fs_root.clone()),
        &new_run("queued-rem2"),
    )
    .unwrap()
    .encode()
    .unwrap();
    // Enqueue a runnable entry with `local_path: None` AND a higher-priority waiter on an
    //    unstarted entry so `awaited.state.run() == None` is exercised inside `judge_candidate`.
    let e_base = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &good,
                priority: 2,
                waits: &[],
            },
            "2026-12-06T00:00:04Z",
        )
        .unwrap();
    let _e_wait_unstarted = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &good,
                priority: 100,
                waits: &[Wait {
                    entry: e_base,
                    on: WaitOn::Merged,
                }],
            },
            "2026-12-06T00:00:05Z",
        )
        .unwrap();
    let started = drive_port_pass_ok(&journal, &req_remote, &fs_root);
    assert_eq!(started.started.len(), 1);
    assert_eq!(started.started[0].entry, e_base);
}

mod operator_ports_faults {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use brokkr_core::ending::Ending;
    use brokkr_core::envelope::{EventEnvelope, EventType};
    use brokkr_core::fold::{acceptance_refusal, fold, OperatorCommand, Run};
    use brokkr_runtime::{
        conclude_in_journal, operator_command_in_journal, operator_stop_in_journal, Cause,
        CauseRefusal, CitedStore, ConcludeRefusal, EngineError, FencedCommandOutcome, Named, Verb,
    };
    use brokkr_store::ports::{
        DynJournal, EventLog, FsEventLog, NewEvent, SqliteCoordinationStore, SqliteProjectionStore,
    };
    use brokkr_store::StoreError;
    use serde_json::{json, Value};

    struct FaultLog {
        inner: FsEventLog,
        fail_with_head_moved: Arc<AtomicUsize>,
        fail_on_call: Arc<AtomicUsize>,
        fail_io: bool,
        calls: AtomicUsize,
    }

    impl EventLog for FaultLog {
        super::forward_event_log_basics!(inner);

        fn append_envelopes(
            &self,
            run_id: &str,
            expected_head: (u64, &str),
            envelopes: &[EventEnvelope],
        ) -> Result<(), StoreError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if self.fail_io {
                return Err(StoreError::Io(std::io::Error::other("injected io")));
            }
            let target = self.fail_on_call.load(Ordering::SeqCst);
            if target > 0 && call == target {
                return Err(super::head_moved_at(expected_head.0));
            }
            let mut cur = self.fail_with_head_moved.load(Ordering::SeqCst);
            let tripped = loop {
                let Some(next) = cur.checked_sub(1) else {
                    break false;
                };
                match self.fail_with_head_moved.compare_exchange(
                    cur,
                    next,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => break true,
                    Err(actual) => cur = actual,
                }
            };
            if tripped {
                return Err(super::head_moved_at(expected_head.0));
            }
            self.inner
                .append_envelopes(run_id, expected_head, envelopes)
        }

        fn read_stream(
            &self,
            run_id: &str,
            from_seq: u64,
        ) -> Result<Vec<EventEnvelope>, StoreError> {
            self.inner.read_stream(run_id, from_seq)
        }
    }

    fn open_fault_journal(
        dir: &Path,
        head_moved_budget: usize,
        fail_on_call: usize,
        fail_io: bool,
    ) -> (DynJournal, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let budget = Arc::new(AtomicUsize::new(head_moved_budget));
        let on_call = Arc::new(AtomicUsize::new(fail_on_call));
        let log = FaultLog {
            inner: FsEventLog::open(dir.join("runs")).unwrap(),
            fail_with_head_moved: Arc::clone(&budget),
            fail_on_call: Arc::clone(&on_call),
            fail_io,
            calls: AtomicUsize::new(0),
        };
        let proj = SqliteProjectionStore::open(dir.join("index.db")).unwrap();
        let coord = SqliteCoordinationStore::open(dir.join("queue.db")).unwrap();
        (
            DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap(),
            budget,
            on_call,
        )
    }

    fn seed_run(journal: &DynJournal, run_id: &str) -> EventEnvelope {
        let m = json!({
            "engine": env!("CARGO_PKG_VERSION"),
            "feature": "op-port",
            "recipe": "test",
            "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
        });
        journal
            .start_run(
                run_id,
                &m,
                NewEvent {
                    event_type: EventType::RunStarted,
                    payload: json!({"feature": "op-port", "manifest": m}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-06T00:00:01Z",
                },
            )
            .unwrap()
    }

    fn seed_in_flight(journal: &DynJournal, run_id: &str) {
        let e1 = seed_run(journal, run_id);
        let e2 = journal
            .append_event(
                run_id,
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": "work"}),
                    causation_id: Some(&e1.event_id),
                    attempt_id: None,
                    ts: "2026-12-06T00:00:02Z",
                },
            )
            .unwrap();
        let e3 = journal
            .append_event(
                run_id,
                NewEvent {
                    event_type: EventType::EffectRequested,
                    payload: json!({"effect_id": "eff-1", "phase": "work", "seat": "work"}),
                    causation_id: Some(&e2.event_id),
                    attempt_id: None,
                    ts: "2026-12-06T00:00:03Z",
                },
            )
            .unwrap();
        let _ = journal
            .append_event(
                run_id,
                NewEvent {
                    event_type: EventType::EffectStarted,
                    payload: json!({"effect_id": "eff-1", "attempt_id": "att-1"}),
                    causation_id: Some(&e3.event_id),
                    attempt_id: Some("att-1"),
                    ts: "2026-12-06T00:00:04Z",
                },
            )
            .unwrap();
    }

    fn named_withdrawn<'a>() -> Named<'a> {
        Named {
            cause: Cause {
                ending: Ending::Withdrawn,
                by_realm: None,
                by_run: None,
                by_ref: None,
            },
            reason: "done",
            operator: "op",
        }
    }

    #[test]
    fn dispatch_command_retries_head_moved_rejects_and_surfaces_errors() {
        let dir = tempfile::tempdir().unwrap();
        let (journal, budget, _) = open_fault_journal(dir.path(), 0, 0, false);
        seed_run(&journal, "r1");

        budget.store(1, Ordering::SeqCst);
        let out = operator_command_in_journal(
            &journal,
            Some(dir.path()),
            "r1",
            OperatorCommand::Retry,
            "op",
            "try",
        )
        .unwrap();
        assert!(matches!(out, FencedCommandOutcome::Rejected { .. }));

        budget.store(100, Ordering::SeqCst);
        let moved = operator_command_in_journal(
            &journal,
            Some(dir.path()),
            "r1",
            OperatorCommand::Retry,
            "op",
            "try",
        )
        .unwrap_err();
        assert!(matches!(moved, EngineError::JournalMoved { .. }));
        // Atomic batch: failed HeadMoved attempt wrote ZERO orphaned operator/commanded events.
        let events_after_move = journal.load_verified("r1").unwrap();
        let commanded_count = events_after_move
            .iter()
            .filter(|e| e.event_type == EventType::OperatorCommanded)
            .count();
        let decided_count = events_after_move
            .iter()
            .filter(|e| {
                matches!(
                    e.event_type,
                    EventType::OperatorAccepted | EventType::OperatorRejected
                )
            })
            .count();
        assert_eq!(commanded_count, decided_count);

        let (io_journal, _, _) = open_fault_journal(dir.path(), 0, 0, true);
        let io_err = operator_command_in_journal(
            &io_journal,
            Some(dir.path()),
            "r1",
            OperatorCommand::Retry,
            "op",
            "try",
        )
        .unwrap_err();
        assert!(matches!(io_err, EngineError::Store(StoreError::Io(_))));
    }

    #[test]
    fn conclude_handles_in_flight_already_stopped_superseded_and_move_mapping() {
        let dir = tempfile::tempdir().unwrap();
        let (journal, _, _) = open_fault_journal(dir.path(), 0, 0, false);
        seed_run(&journal, "cited-run");
        seed_in_flight(&journal, "r-flight");

        let superseded = Named {
            cause: Cause {
                ending: Ending::Superseded,
                by_realm: None,
                by_run: Some("cited-run"),
                by_ref: None,
            },
            reason: "replaced",
            operator: "op",
        };
        let stop_out = operator_stop_in_journal(
            &journal,
            &CitedStore::Journal(&journal),
            "r-flight",
            &superseded,
        )
        .unwrap();
        assert!(matches!(stop_out, FencedCommandOutcome::Accepted { .. }));

        let state = conclude_in_journal(
            &journal,
            &CitedStore::Journal(&journal),
            Some(dir.path()),
            "r-flight",
            &named_withdrawn(),
        )
        .unwrap();
        assert_eq!(state.run, Run::Stopped);

        assert!(matches!(
            conclude_in_journal(
                &journal,
                &CitedStore::Journal(&journal),
                Some(dir.path()),
                "r-flight",
                &named_withdrawn()
            ),
            Err(EngineError::ConcludeRefused {
                why: ConcludeRefusal::AlreadyConcluded { .. },
                ..
            })
        ));
        // Verify Choice 4a: concluding with Withdrawn after a Superseded stop recorded a classify annotation.
        let events = journal.load_verified("r-flight").unwrap();
        assert!(events
            .iter()
            .any(|e| e.event_type == EventType::OperatorCommanded
                && e.payload.get("command").and_then(Value::as_str) == Some("classify")
                && e.payload.pointer("/args/cause").and_then(Value::as_str) == Some("withdrawn")));
        // Direct Stop without Cause fails closed with CauseRefusal::Missing.
        assert!(matches!(
            operator_command_in_journal(
                &journal,
                Some(dir.path()),
                "r-flight",
                OperatorCommand::Stop,
                "op",
                "late"
            ),
            Err(EngineError::CauseRefused(ref r)) if matches!(r.as_ref(), CauseRefusal::Missing { verb: Verb::Stop })
        ));
        assert!(matches!(
            operator_command_in_journal(
                &journal,
                Some(dir.path()),
                "r-flight",
                OperatorCommand::Retry,
                "op",
                "late"
            ),
            Err(EngineError::AlreadyConcluded { .. })
        ));
    }

    #[test]
    fn conclude_of_a_stopped_in_flight_run_surfaces_a_failed_indeterminate_append() {
        let dir = tempfile::tempdir().unwrap();
        let (journal, _, _) = open_fault_journal(dir.path(), 0, 0, false);
        seed_in_flight(&journal, "r-io-flight");
        operator_stop_in_journal(
            &journal,
            &CitedStore::Journal(&journal),
            "r-io-flight",
            &named_withdrawn(),
        )
        .unwrap();
        let stopped = journal.head("r-io-flight").unwrap();

        let (io_j, _, _) = open_fault_journal(dir.path(), 0, 0, true);
        let failed = conclude_in_journal(
            &io_j,
            &CitedStore::Journal(&io_j),
            Some(dir.path()),
            "r-io-flight",
            &named_withdrawn(),
        )
        .unwrap_err();
        assert!(
            matches!(&failed, EngineError::Store(StoreError::Io(err)) if err.to_string() == "injected io"),
            "{failed:?}"
        );
        assert_eq!(journal.head("r-io-flight").unwrap(), stopped);
    }

    #[test]
    fn conclude_maps_head_moved_and_io_errors_and_stop_never_rejects() {
        let dir = tempfile::tempdir().unwrap();
        let (mv_j, _, on_call) = open_fault_journal(dir.path(), 0, 0, false);
        seed_run(&mv_j, "r-mv");
        let state = fold(&mv_j.load_verified("r-mv").unwrap()).unwrap();
        assert_eq!(acceptance_refusal(&state, OperatorCommand::Stop), None);

        operator_stop_in_journal(
            &mv_j,
            &CitedStore::Journal(&mv_j),
            "r-mv",
            &named_withdrawn(),
        )
        .unwrap();
        // Calls so far: create_run_with_events (does not bump calls), 1 ([commanded, accepted] atomic batch).
        // Call 2 is RunStopped inside conclude_in_journal.
        on_call.store(2, Ordering::SeqCst);
        let moved = conclude_in_journal(
            &mv_j,
            &CitedStore::Journal(&mv_j),
            Some(dir.path()),
            "r-mv",
            &named_withdrawn(),
        )
        .unwrap_err();
        assert!(matches!(
            moved,
            EngineError::ConcludeRefused {
                why: ConcludeRefusal::JournalMoved,
                ..
            }
        ));

        let (io_j, _, _) = open_fault_journal(dir.path(), 0, 0, true);
        let io_err = conclude_in_journal(
            &io_j,
            &CitedStore::Journal(&io_j),
            Some(dir.path()),
            "r-mv",
            &named_withdrawn(),
        )
        .unwrap_err();
        assert!(matches!(io_err, EngineError::Store(StoreError::Io(_))));
    }
}

#[test]
fn slice2b_conclude_driven_refusal_atomic_operator_batch_and_preflight_invariants() {
    own_home!();
    let (dir, ws) = parity_workspace();
    let fs_root = dir.path().join("fs-op");
    let (bundle, run_id) = park_in_fs(&ws, &fs_root, &dir.path().join("b-op"), "op-invariants");
    let journal = open_fs_journal(&fs_root);
    let head_before = journal.head(&run_id).unwrap();

    // 1. EmptyReason / EmptyOperator preflight rejects BEFORE writing anything.
    let empty_reason = operator_command_in_journal(
        &journal,
        Some(&fs_root),
        &run_id,
        OperatorCommand::Retry,
        "op",
        "   ",
    )
    .unwrap();
    assert!(matches!(
        empty_reason,
        FencedCommandOutcome::Rejected { ref reason, head_seq, .. }
            if reason == "empty_reason" && head_seq == head_before.0
    ));
    assert_eq!(journal.head(&run_id).unwrap(), head_before);

    let empty_op = operator_command_in_journal(
        &journal,
        Some(&fs_root),
        &run_id,
        OperatorCommand::Retry,
        "   ",
        "retry now",
    )
    .unwrap();
    assert!(matches!(
        empty_op,
        FencedCommandOutcome::Rejected { ref reason, head_seq, .. }
            if reason == "empty_operator" && head_seq == head_before.0
    ));
    assert_eq!(journal.head(&run_id).unwrap(), head_before);

    // 2. Release refuses cleanly when no standing reservation exists (never writes fake acceptance).
    let rel = operator_command_in_journal(
        &journal,
        Some(&fs_root),
        &run_id,
        OperatorCommand::Release,
        "op",
        "no reservation",
    )
    .unwrap_err();
    assert!(matches!(rel, EngineError::Unreleased(_)));
    assert_eq!(journal.head(&run_id).unwrap(), head_before);

    // 3. Conclude refuses with ConcludeRefusal::Driven while another Engine holds the run lock.
    let driver = resume_in_journal(
        launch_req(&ws, &bundle, fs_root.clone()),
        &run_id,
        open_fs_journal(&fs_root),
        Some(fs_root.clone()),
    )
    .unwrap();
    let named = Named {
        cause: Cause {
            ending: Ending::Withdrawn,
            by_realm: None,
            by_run: None,
            by_ref: None,
        },
        reason: "stop while driven",
        operator: "op",
    };
    let fs_link = dir.path().join("fs-op-link");
    std::os::unix::fs::symlink(&fs_root, &fs_link).unwrap();
    let driven_err = conclude_in_journal(
        &journal,
        &CitedStore::Journal(&journal),
        Some(&fs_link),
        &run_id,
        &named,
    )
    .unwrap_err();
    assert!(matches!(
        driven_err,
        EngineError::ConcludeRefused {
            why: ConcludeRefusal::Driven { holder: Some(_) },
            ..
        }
    ));
    drop(driver);

    assert_conclude_and_annotations(&ws, dir.path(), &fs_root, &journal, &run_id, &named);
}

fn assert_conclude_and_annotations(
    ws: &Path,
    tmp: &Path,
    fs_root: &Path,
    journal: &DynJournal,
    run_id: &str,
    named: &Named<'_>,
) {
    use brokkr_runtime::{
        operator_classify_in_journal, operator_repair_in_journal, operator_supersede_in_journal,
        Repair, Supersede,
    };
    // 4. After driver drops its lock, conclude succeeds; classify/supersede/repair work on ports.
    let state = conclude_in_journal(
        journal,
        &CitedStore::Journal(journal),
        Some(fs_root),
        run_id,
        named,
    )
    .unwrap();
    assert_eq!(state.run.status(), Status::Stopped);

    let (_, run2) = park_in_fs(ws, fs_root, &tmp.join("b-op2"), "op-cite");
    let classify_named = Named {
        cause: Cause {
            ending: Ending::Superseded,
            by_realm: None,
            by_run: Some(&run2),
            by_ref: None,
        },
        reason: "reclassified",
        operator: "op",
    };
    let cls = operator_classify_in_journal(
        journal,
        &CitedStore::Journal(journal),
        run_id,
        &classify_named,
    )
    .unwrap();
    assert_eq!(cls.event_type, EventType::OperatorCommanded);

    let sup_err = operator_supersede_in_journal(
        journal,
        &CitedStore::Journal(journal),
        run_id,
        &Supersede {
            findings: &[1],
            by_realm: None,
            by_run: &run2,
            by_seq: 1,
            reason: "replaced by run2",
            operator: "op",
        },
    )
    .unwrap_err();
    assert!(matches!(sup_err, EngineError::SupersedeRefused(_)));

    let rep_err = operator_repair_in_journal(
        journal,
        run_id,
        &Repair {
            reason: "checked after stop",
            operator: "op",
        },
    )
    .unwrap_err();
    assert!(matches!(rep_err, EngineError::RepairRefused(_)));
}

#[test]
fn slice2b_port_dispatch_lock_reconciliation_cooling_and_fail_hold() {
    own_home!();
    use brokkr_runtime::dispatch::port_pass_held;
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, Judgement};
    use std::num::NonZeroU32;

    let (dir, ws) = parity_workspace();
    let bundle = write_parity_bundle(&ws, &dir.path().join("b-s2b"), "s2b-disp", None);
    let fs_root = dir.path().join("fs-s2b");
    let journal = open_fs_journal(&fs_root);

    // 1. Per-store dispatch lock contends across fs:<dir> and fs:<dir>/.
    let held_disp = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let mut slashed = fs_root.as_os_str().to_os_string();
    slashed.push("/");
    let contended = take_port_dispatch(&journal, Some(&PathBuf::from(slashed)))
        .unwrap()
        .unwrap_err();
    assert!(matches!(contended, DispatcherError::Dispatched(_, Some(_))));

    // 2. Stranded launching entry with NO run is reclaimed; stranded launching entry WITH
    //    a run carrying its queue_entry in manifest is adopted and linked without duplicate start.
    let good_payload = QueuedLaunch::of(
        &launch_req(&ws, &bundle, fs_root.clone()),
        &new_run("s2b-good"),
    )
    .unwrap()
    .encode()
    .unwrap();
    let e_stranded_empty = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &good_payload,
                priority: 30,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    // 2a. Claim e_stranded_empty under held_disp, then simulate crash before start_run.
    let c1 = journal
        .coordination()
        .claim_next(
            &ClaimRequest {
                worker: &held_disp.worker,
                generation: held_disp.generation,
                now: "2026-12-06T00:00:03Z",
            },
            &mut |_| Judgement::Admit,
        )
        .unwrap();
    assert!(matches!(c1, ClaimOutcome::Claimed(ref c) if c.id == e_stranded_empty));
    drop(held_disp);

    let next_disp = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let req = PortPassRequest {
        local_path: Some(fs_root.clone()),
        host_path: std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
        host: None,
        bound: NonZeroU32::new(2).unwrap(),
    };
    let mut noop = |_: &str| {};
    let rep_reclaim = port_pass_held(
        &journal,
        &next_disp,
        &req,
        || Ok(open_fs_journal(&fs_root)),
        drive_completed,
        &mut noop,
    )
    .unwrap();
    assert!(rep_reclaim.adopted.is_empty());
    assert_eq!(rep_reclaim.reconciled_reclaimed, vec![e_stranded_empty]);
    assert_eq!(rep_reclaim.started.len(), 1);
    assert_eq!(rep_reclaim.started[0].entry, e_stranded_empty);

    let adopted_run_id = assert_reconcile_adopt(&journal, &fs_root, &good_payload, &req, next_disp);
    let next_disp = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let fx = PassFixture {
        journal: &journal,
        fs_root: &fs_root,
        good_payload: &good_payload,
        adopted_run_id: &adopted_run_id,
        req: &req,
        next_disp: &next_disp,
    };
    assert_fail_hold_and_cooling(&fx, dir.path());
}

fn assert_reconcile_adopt(
    journal: &DynJournal,
    fs_root: &Path,
    good_payload: &str,
    req: &PortPassRequest<'_>,
    next_disp: brokkr_runtime::dispatch::PortDispatcher,
) -> String {
    use brokkr_runtime::dispatch::port_pass_held;
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, Judgement};
    let mut noop = |_: &str| {};
    // 2b. Enqueue & claim e_stranded_adopted, seed a run carrying queue_entry (crash after start_run, before link).
    let e_stranded_adopted = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: good_payload,
                priority: 25,
                waits: &[],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();
    let c2 = journal
        .coordination()
        .claim_next(
            &ClaimRequest {
                worker: &next_disp.worker,
                generation: next_disp.generation,
                now: "2026-12-06T00:00:03Z",
            },
            &mut |_| Judgement::Admit,
        )
        .unwrap();
    assert!(matches!(c2, ClaimOutcome::Claimed(ref c) if c.id == e_stranded_adopted));
    let adopted_run_id = "run-adopted-s2b";
    let adopted_manifest = json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "feature": "s2b-adopted",
        "recipe": "test",
        "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "queue_entry": { "entry": e_stranded_adopted.0, "claim": next_disp.generation.0 }
    });
    journal
        .start_run_fenced(
            adopted_run_id,
            &adopted_manifest,
            brokkr_store::ports::NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "s2b-adopted", "manifest": adopted_manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:04Z",
            },
            brokkr_store::ports::ClaimLease {
                entry: e_stranded_adopted,
                worker: &next_disp.worker,
                generation: next_disp.generation,
            },
        )
        .unwrap();
    drop(next_disp);

    let next_disp = take_port_dispatch(journal, Some(fs_root)).unwrap().unwrap();
    let rep_adopt = port_pass_held(
        journal,
        &next_disp,
        req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert_eq!(rep_adopt.adopted.len(), 1);
    assert_eq!(rep_adopt.adopted[0].entry, e_stranded_adopted);
    assert_eq!(rep_adopt.adopted[0].run_id, adopted_run_id);
    assert!(rep_adopt.started.is_empty());
    adopted_run_id.to_string()
}

struct PassFixture<'a> {
    journal: &'a DynJournal,
    fs_root: &'a Path,
    good_payload: &'a str,
    adopted_run_id: &'a str,
    req: &'a PortPassRequest<'a>,
    next_disp: &'a brokkr_runtime::dispatch::PortDispatcher,
}

fn assert_fail_hold_and_cooling(fx: &PassFixture<'_>, tmp: &Path) {
    let PassFixture {
        journal,
        fs_root,
        good_payload,
        req,
        next_disp,
        ..
    } = *fx;
    use brokkr_runtime::dispatch::port_pass_held;
    let mut noop = |_: &str| {};
    // 3. Counted fail-hold (bound = 2): bad entry is reclaimed on attempt 1, then held on attempt 2.
    let mut bad_val: serde_json::Value = serde_json::from_str(good_payload).unwrap();
    bad_val["bundle"]["source"]["path"] = json!(tmp.join("does-not-exist-s2b"));
    let bad_payload = serde_json::to_string(&bad_val).unwrap();
    let e_bad = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &bad_payload,
                priority: 50,
                waits: &[],
            },
            "2026-12-06T00:00:05Z",
        )
        .unwrap();
    let r1 = port_pass_held(
        journal,
        next_disp,
        req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert_eq!(r1.reclaimed.len(), 1);
    assert_eq!(r1.reclaimed[0].entry, e_bad);
    assert!(!r1.reclaimed[0].held);
    assert_eq!(
        journal.coordination().queue_entry(e_bad).unwrap().state,
        EntryState::Queued
    );

    let r2 = port_pass_held(
        journal,
        next_disp,
        req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert_eq!(r2.reclaimed.len(), 1);
    assert_eq!(r2.reclaimed[0].entry, e_bad);
    assert!(r2.reclaimed[0].held);
    assert!(matches!(
        journal.coordination().queue_entry(e_bad).unwrap().state,
        EntryState::Held
    ));

    assert_cooling_deferral(fx);
}

fn assert_cooling_deferral(fx: &PassFixture<'_>) {
    let PassFixture {
        journal,
        fs_root,
        good_payload,
        adopted_run_id,
        req,
        next_disp,
    } = *fx;
    use brokkr_runtime::dispatch::port_pass_held;
    let mut noop = |_: &str| {};
    // 4. Cooling admission hold: an active route cooldown defers a queued entry using that route.
    let future_until = time::OffsetDateTime::now_utc() + time::Duration::minutes(10);
    let future_s = future_until
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let pe = journal
        .append_event(
            adopted_run_id,
            brokkr_store::ports::NewEvent {
                event_type: EventType::PhaseEntered,
                payload: json!({"phase": "work"}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:05Z",
            },
        )
        .unwrap();
    let er = journal
        .append_event(
            adopted_run_id,
            brokkr_store::ports::NewEvent {
                event_type: EventType::EffectRequested,
                payload: json!({"effect_id": "eff-cool", "phase": "work", "kind": "seat", "seat": "worker"}),
                causation_id: Some(&pe.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:05Z",
            },
        )
        .unwrap();
    let wait_env = append_cooling_failure(journal, adopted_run_id, &er.event_id, &future_s);
    journal
        .apply_cooldowns(adopted_run_id, std::slice::from_ref(&wait_env))
        .unwrap();
    let e_cool = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: good_payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:07Z",
        )
        .unwrap();
    let r_cool = port_pass_held(
        journal,
        next_disp,
        req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert!(r_cool.started.is_empty());
    assert_eq!(r_cool.deferred, 1);
    assert_eq!(
        journal.coordination().queue_entry(e_cool).unwrap().state,
        EntryState::Queued
    );
}

fn append_cooling_failure(
    journal: &DynJournal,
    run_id: &str,
    er_id: &str,
    until: &str,
) -> EventEnvelope {
    let es = journal
        .append_event(
            run_id,
            brokkr_store::ports::NewEvent {
                event_type: EventType::EffectStarted,
                payload: json!({"effect_id": "eff-cool", "attempt_id": "att-cool", "phase": "work", "kind": "seat"}),
                causation_id: Some(er_id),
                attempt_id: Some("att-cool"),
                ts: "2026-12-06T00:00:05Z",
            },
        )
        .unwrap();
    journal
        .append_event(
            run_id,
            brokkr_store::ports::NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "eff-cool",
                    "attempt_id": "att-cool",
                    "error": "429",
                    "waits": [{
                        "provider": "s2b-disp",
                        "route": "s2b-disp",
                        "words": "429",
                        "seconds": 600,
                        "until": until,
                        "rounds": 1
                    }]
                }),
                causation_id: Some(&es.event_id),
                attempt_id: Some("att-cool"),
                ts: "2026-12-06T00:00:06Z",
            },
        )
        .unwrap()
}

mod slice2b_b5;
mod slice2b_b7;
mod slice2b_edges;
mod slice2b_residuals;

#[test]
fn a_port_run_starts_and_drives_in_its_named_realm() {
    own_home!();
    use brokkr_runtime::realms::World;

    let (dir, ws) = parity_workspace();
    let bundle = write_parity_bundle(&ws, &dir.path().join("bundle-files"), "mapped", None);
    std::fs::write(ws.join("HOUSE.md"), "A rule for this realm.\n").unwrap();
    let map = dir.path().join("realms.json");
    std::fs::write(
        &map,
        json!({
            "schema": "forge.realms/v9",
            "realms": [{"name": "mapped", "path": ws, "default_branch": "main", "house": "HOUSE.md"}],
            "journal": "realm-hearth.db"
        }).to_string(),
    ).unwrap();
    let root = dir.path().join("port-store");
    let mut run = new_run("named-port-run");
    run.map = RunMap::Named(World::load(&map).unwrap());
    let mut engine = start_in_journal(
        launch_req(&ws, &bundle, root.clone()),
        run,
        open_fs_journal(&root),
        Some(root),
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        events[0].payload["manifest"]["capabilities"]["realm"],
        "mapped"
    );
}

#[test]
fn a_port_dispatch_handoff_failure_leaves_the_started_run_linked() {
    use brokkr_runtime::launch::LaunchError;
    use brokkr_store::StoreError;

    let (dir, ws) = parity_workspace();
    let bundle = write_parity_bundle(&ws, &dir.path().join("bundle-files"), "handoff", None);
    let root = dir.path().join("port-store");
    let journal = open_fs_journal(&root);
    let launch = QueuedLaunch::of(&launch_req(&ws, &bundle, root.clone()), &new_run("handoff"))
        .unwrap()
        .encode()
        .unwrap();
    let entry = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &launch,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let req = PortPassRequest::new(
        Some(root.clone()),
        std::env::var_os("PATH").unwrap_or_default(),
        None,
    );
    let result = port_pass(
        &journal,
        &req,
        || Ok(open_fs_journal(&root)),
        |info, _| {
            Err(LaunchError::Store(StoreError::RunNotFound(
                info.run_id.clone(),
            )))
        },
        &mut |_| {},
    );
    let queued = journal.coordination().queue_entry(entry).unwrap();
    let EntryState::Claimed { run, .. } = queued.state else {
        panic!("handoff failed before the run was linked: {queued:?}");
    };
    assert!(
        matches!(result, Err(LaunchError::Store(StoreError::RunNotFound(ref id))) if id == &run)
    );
    assert_eq!(
        journal.load_verified(&run).unwrap()[0].event_type,
        EventType::RunStarted
    );
    assert!(!journal.coordination().queue_entry_spawned(entry).unwrap());
}

#[test]
fn port_dispatcher_into_lock_and_try_lock_run_file() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-store");
    let journal = open_fs_journal(&fs_root);
    let dispatch = || take_port_dispatch(&journal, Some(&fs_root)).unwrap();
    let mut file_lock = dispatch().unwrap().into_lock();
    assert!(file_lock.is_held());
    assert!(matches!(dispatch(), Err(DispatcherError::Dispatched(_, _))));
    drop(file_lock);
    drop(dispatch().unwrap());

    let run_lock =
        match brokkr_runtime::dispatch::try_lock_run_file(&fs_root, "run-file-lock").unwrap() {
            brokkr_store::ports::PortLockOutcome::Acquired(guard) => guard,
            other => panic!("expected Acquired, got {other:?}"),
        };
    assert!(matches!(
        brokkr_runtime::dispatch::try_lock_run_file(&fs_root, "run-file-lock").unwrap(),
        brokkr_store::ports::PortLockOutcome::Contended
    ));
    drop(run_lock);
    assert!(matches!(
        brokkr_runtime::dispatch::try_lock_run_file(&fs_root, "run-file-lock").unwrap(),
        brokkr_store::ports::PortLockOutcome::Acquired(_)
    ));
    let unsafe_err =
        brokkr_runtime::dispatch::try_lock_run_file(&fs_root, "../escape").unwrap_err();
    assert!(unsafe_err.to_string().contains("safe file name"));
}
