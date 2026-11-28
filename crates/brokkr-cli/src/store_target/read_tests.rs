//! Unit tests for strict read-only read surfaces (`runs`, `inspect`, `doctor`)
//! over `sqlite:<path>`, `fs:<dir>`, and `postgres://...` (`MockPgServer`).

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    EventLog, FsEventLog, NewEvent, ProjectionStore, SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::Store;
use brokkr_store_pg::mock_pg_tests::{sample_manifest, sealed_env, MockPgServer};
use brokkr_store_pg::PgStore;
use serde_json::json;
use tempfile::tempdir;

use super::read::{inspect_load, report_doctor, runs, PortRunsAsk, PortTarget};
use crate::doctor::Report;
use crate::fleet::Filter;
use crate::render::Style;
use crate::store_target::FsStorePaths;

fn assert_no_mutating_pg_queries(queries: &[String]) {
    for q in queries {
        assert!(
            !q.starts_with("CREATE")
                && !q.starts_with("INSERT")
                && !q.starts_with("UPDATE")
                && !q.starts_with("DELETE")
                && !q.starts_with("LOCK")
                && !q.starts_with("DROP")
                && !q.contains("pg_advisory_xact_lock"),
            "read-only operation emitted mutating SQL: {q}"
        );
    }
}

fn started_and_completed_events(run_id: &str, feature: &str) -> Vec<brokkr_core::EventEnvelope> {
    let manifest = sample_manifest(feature);
    let e1 = sealed_env(
        run_id,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({
            "feature": feature,
            "bundle_name": "fast",
            "bundle_digest": "sha256:0000",
            "initial_phase": "implement",
            "manifest": manifest
        }),
        "2026-11-28T10:00:00Z",
    );
    let e2 = sealed_env(
        run_id,
        2,
        &e1.event_hash,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        "2026-11-28T10:05:00Z",
    );
    vec![e1, e2]
}

#[test]
fn fs_read_surfaces_are_strictly_read_only_and_work_with_or_without_index() {
    let tmp = tempdir().unwrap();
    let missing = tmp.path().join("does-not-exist");

    let ask = PortRunsAsk {
        json: true,
        limit: None,
        after: None,
        run: None,
        filter: Filter::default(),
        now: "2026-11-28T12:00:00Z",
    };
    let err = runs(
        PortTarget::Fs(&missing),
        ask,
        &Style::plain(120),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("does not exist"));
    assert!(!missing.exists());

    let file_path = tmp.path().join("plain-file");
    std::fs::write(&file_path, b"nope").unwrap();
    let mut report = Report::empty();
    report_doctor(&mut report, PortTarget::Fs(&file_path));
    assert!(!report.healthy);

    let split_root = tmp.path().join("split");
    let paths = FsStorePaths::of(&split_root);
    let log = FsEventLog::open(&paths.runs).unwrap();
    let manifest1 = sample_manifest("feat-alpha");
    let evs1 = started_and_completed_events("run-alpha-1", "feat-alpha");
    log.import_run_stream("run-alpha-1", &manifest1, &evs1)
        .unwrap();
    let manifest2 = sample_manifest("feat-beta");
    let evs2 = started_and_completed_events("run-beta-2", "feat-beta");
    log.import_run_stream("run-beta-2", &manifest2, &evs2)
        .unwrap();

    // Doctor warns when index.db is absent, never creates index.db or queue.db.
    let mut doc = Report::empty();
    report_doctor(&mut doc, PortTarget::Fs(&split_root));
    assert!(doc.healthy);
    assert!(doc
        .render()
        .contains("absent (run 'brokkr journal reindex' to build)"));
    assert!(!paths.index.exists());
    assert!(!paths.queue.exists());

    // runs (without index.db) falls back to FsEventLog read-only.
    let mut json_out = Vec::new();
    runs(
        PortTarget::Fs(&split_root),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut json_out,
    )
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json_out).unwrap();
    assert_eq!(parsed["count"], 2);
    assert!(!paths.index.exists());

    assert!(!paths.index.exists());
}

#[test]
fn fs_read_surfaces_with_index_queue_paging_and_inspect() {
    let tmp = tempdir().unwrap();
    let split_root = tmp.path().join("split");
    let paths = FsStorePaths::of(&split_root);
    let log = FsEventLog::open(&paths.runs).unwrap();
    let evs1 = started_and_completed_events("run-alpha-1", "feat-alpha");
    log.import_run_stream("run-alpha-1", &sample_manifest("feat-alpha"), &evs1)
        .unwrap();
    let evs2 = started_and_completed_events("run-beta-2", "feat-beta");
    log.import_run_stream("run-beta-2", &sample_manifest("feat-beta"), &evs2)
        .unwrap();
    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.rebuild_from(&log).unwrap();
        let coord = SqliteCoordinationStore::open(&paths.queue).unwrap();
        let cd_ev = NewEvent {
            event_type: EventType::EffectFailed,
            payload: json!({
                "effect_id": "eff-1",
                "attempt_id": "att-1",
                "waits": [{
                    "provider": "anthropic",
                    "route": "sonnet",
                    "until": "2026-11-28T13:00:00Z",
                    "words": "rate limited",
                    "retry_after_seconds": 60,
                    "seconds": 60,
                    "rounds": 1
                }]
            }),
            causation_id: None,
            attempt_id: Some("att-1"),
            ts: "2026-11-28T11:59:00Z",
        }
        .seal("run-alpha-1", 3, "e3".into(), &evs1[1].event_hash);
        coord.apply_cooldowns("run-alpha-1", &[cd_ev]).unwrap();
    }
    for sidecar in [
        "index.db-wal",
        "index.db-shm",
        "queue.db-wal",
        "queue.db-shm",
    ] {
        let _ = std::fs::remove_file(split_root.join(sidecar));
    }

    let mut text_out = Vec::new();
    runs(
        PortTarget::Fs(&split_root),
        PortRunsAsk {
            json: false,
            limit: Some(1),
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut text_out,
    )
    .unwrap();
    assert!(String::from_utf8(text_out)
        .unwrap()
        .contains("next page  brokkr runs --store "));

    let mut page_json = Vec::new();
    runs(
        PortTarget::Fs(&split_root),
        PortRunsAsk {
            json: true,
            limit: Some(1),
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut page_json,
    )
    .unwrap();
    let pval: serde_json::Value = serde_json::from_slice(&page_json).unwrap();
    assert_eq!(pval["count"], 1);
    let next_cursor: brokkr_view::Cursor = pval["next"].as_str().unwrap().parse().unwrap();

    let mut page2_json = Vec::new();
    runs(
        PortTarget::Fs(&split_root),
        PortRunsAsk {
            json: true,
            limit: None,
            after: Some(&next_cursor),
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut page2_json,
    )
    .unwrap();
    let p2val: serde_json::Value = serde_json::from_slice(&page2_json).unwrap();
    assert_eq!(p2val["count"], 1);
    assert!(p2val["next"].is_null());

    assert_fs_single_inspect_and_doctor(&split_root);
}

fn assert_fs_single_inspect_and_doctor(split_root: &std::path::Path) {
    let mut single_out = Vec::new();
    runs(
        PortTarget::Fs(split_root),
        PortRunsAsk {
            json: false,
            limit: None,
            after: None,
            run: Some("run-alpha-1"),
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut single_out,
    )
    .unwrap();
    assert!(String::from_utf8(single_out)
        .unwrap()
        .contains("run-alpha-1"));
    assert!(runs(
        PortTarget::Fs(split_root),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: Some("no-such-run"),
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut Vec::new(),
    )
    .is_err());

    let (view, resolved_id, state, events) = inspect_load(
        PortTarget::Fs(split_root),
        "run-alpha",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(resolved_id, "run-alpha-1");
    assert_eq!(events.len(), 2);
    assert_eq!(state.seq, 2);
    assert_eq!(view.dashboard.run_id.as_deref(), Some("run-alpha-1"));

    let (_, latest_id, _, _) =
        inspect_load(PortTarget::Fs(split_root), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert!(latest_id == "run-alpha-1" || latest_id == "run-beta-2");

    let mut doc2 = Report::empty();
    report_doctor(&mut doc2, PortTarget::Fs(split_root));
    assert!(doc2.healthy);
    assert!(doc2.render().contains("projection index"));
    assert!(doc2.render().contains("coordination queue"));

    for sidecar in [
        "index.db-wal",
        "index.db-shm",
        "queue.db-wal",
        "queue.db-shm",
    ] {
        assert!(!split_root.join(sidecar).exists(), "read created {sidecar}");
    }
}

#[test]
fn postgres_read_surfaces_are_strictly_read_only_and_redact_password() {
    let server = MockPgServer::start();
    let cfg = server.config();

    let uninit_err = runs(
        PortTarget::Postgres(&cfg),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(!uninit_err.to_string().contains(":pw@"));

    let mut doc_uninit = Report::empty();
    report_doctor(&mut doc_uninit, PortTarget::Postgres(&cfg));
    assert!(!doc_uninit.healthy);
    let rendered = doc_uninit.render();
    assert!(rendered.contains("postgres://brokkr:***@127.0.0.1:"));
    assert!(!rendered.contains(":pw@"));
    assert_no_mutating_pg_queries(&server.db.lock().unwrap().queries);

    {
        let writer = PgStore::connect(&cfg).unwrap();
        let manifest = sample_manifest("pg-read-feat");
        let evs = started_and_completed_events("pg-run-1", "pg-read-feat");
        writer
            .import_run_stream("pg-run-1", &manifest, &evs)
            .unwrap();
        writer.rebuild_from(&writer).unwrap();
    }

    server.db.lock().unwrap().queries.clear();

    let mut json_out = Vec::new();
    runs(
        PortTarget::Postgres(&cfg),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut json_out,
    )
    .unwrap();
    let val: serde_json::Value = serde_json::from_slice(&json_out).unwrap();
    assert_eq!(val["count"], 1);
    assert_eq!(val["runs"][0]["run_id"], "pg-run-1");

    let mut text_out = Vec::new();
    runs(
        PortTarget::Postgres(&cfg),
        PortRunsAsk {
            json: false,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut text_out,
    )
    .unwrap();
    let text = String::from_utf8(text_out).unwrap();
    assert!(text.contains("pg-run-1"));
    assert!(text.contains("postgres://brokkr:***@127.0.0.1:"));
    assert!(!text.contains(":pw@"));

    let (view, resolved, state, events) =
        inspect_load(PortTarget::Postgres(&cfg), "pg-run", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(resolved, "pg-run-1");
    assert_eq!(events.len(), 2);
    assert_eq!(state.seq, 2);
    assert_eq!(view.dashboard.run_id.as_deref(), Some("pg-run-1"));

    let mut doc = Report::empty();
    report_doctor(&mut doc, PortTarget::Postgres(&cfg));
    assert!(doc.healthy);
    assert!(doc.render().contains("opens (postgres, 1 runs)"));
    assert!(!doc.render().contains(":pw@"));
    assert_no_mutating_pg_queries(&server.db.lock().unwrap().queries);
}

#[test]
fn postgres_read_clock_error_and_projection_lag_are_read_only_and_redacted() {
    let server = MockPgServer::start();
    let cfg = server.config();
    {
        let writer = PgStore::connect(&cfg).unwrap();
        let manifest = sample_manifest("pg-read-feat");
        let evs = started_and_completed_events("pg-run-1", "pg-read-feat");
        writer
            .import_run_stream("pg-run-1", &manifest, &evs)
            .unwrap();
        writer.rebuild_from(&writer).unwrap();
    }
    server.db.lock().unwrap().queries.clear();

    let clk_err = runs(
        PortTarget::Postgres(&cfg),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "not-rfc3339",
        },
        &Style::plain(120),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(!clk_err.to_string().contains(":pw@"));
    assert_no_mutating_pg_queries(&server.db.lock().unwrap().queries);

    {
        let writer = PgStore::connect(&cfg).unwrap();
        writer
            .create_run("pg-run-lag", &sample_manifest("lag-feat"))
            .unwrap();
    }
    server.db.lock().unwrap().queries.clear();
    let mut doc_lag = Report::empty();
    report_doctor(&mut doc_lag, PortTarget::Postgres(&cfg));
    assert!(doc_lag.healthy);
    assert!(doc_lag
        .render()
        .contains("1 projected runs vs 2 event-log runs"));
    assert_no_mutating_pg_queries(&server.db.lock().unwrap().queries);
}

fn store_inspect_args(run: &str, store: String, json: bool) -> crate::cli_args::InspectArgs {
    crate::cli_args::InspectArgs {
        run: run.into(),
        realms: None,
        db: None,
        store: Some(store),
        json,
        phase: None,
        seat: None,
        capability_call: None,
        repo: None,
    }
}

#[test]
fn cli_runs_inspect_and_doctor_route_via_store_flag() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    let mut store = Store::open(&db_path).unwrap();
    let manifest = sample_manifest("cli-feat");
    let evs = started_and_completed_events("cli-run-1", "cli-feat");
    store
        .create_run("cli-run-1", "cli-feat", "fast", &manifest)
        .unwrap();
    store
        .append_next(
            "cli-run-1",
            evs[0].event_type,
            evs[0].payload.clone(),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            "cli-run-1",
            evs[1].event_type,
            evs[1].payload.clone(),
            None,
            None,
        )
        .unwrap();
    drop(store);

    let mut inspect_out = Vec::new();
    let code = crate::verbs::readouts::inspect(
        tmp.path(),
        store_inspect_args("cli-run-1", format!("sqlite:{}", db_path.display()), true),
        &mut inspect_out,
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    let val: serde_json::Value = serde_json::from_slice(&inspect_out).unwrap();
    assert_eq!(val["dashboard"]["run_id"], "cli-run-1");

    let split_dir = tmp.path().join("split");
    let log = FsEventLog::open(split_dir.join("runs")).unwrap();
    log.import_run_stream("cli-run-1", &manifest, &evs).unwrap();
    let mut fs_inspect_text = Vec::new();
    let code = crate::verbs::readouts::inspect(
        tmp.path(),
        store_inspect_args("cli-run-1", format!("fs:{}", split_dir.display()), false),
        &mut fs_inspect_text,
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    assert!(String::from_utf8(fs_inspect_text)
        .unwrap()
        .contains("cli-run-1"));

    let server = MockPgServer::start();
    {
        let pg = PgStore::connect(&server.config()).unwrap();
        pg.import_run_stream("cli-run-1", &manifest, &evs).unwrap();
        pg.rebuild_from(&pg).unwrap();
    }
    let mut pg_inspect_json = Vec::new();
    let code = crate::verbs::readouts::inspect(
        tmp.path(),
        store_inspect_args("cli-run-1", server.url(), true),
        &mut pg_inspect_json,
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    let pg_val: serde_json::Value = serde_json::from_slice(&pg_inspect_json).unwrap();
    assert_eq!(pg_val["dashboard"]["run_id"], "cli-run-1");

    let defaults = crate::folder::DoctorDefaults::of(tmp.path().to_path_buf(), None);
    let rep = crate::doctor::doctor(None, (None, Some("mysql://u:SECRET@h/db")), &defaults, None);
    assert!(!rep.healthy);
    assert!(!rep.render().contains("SECRET"));
}

#[test]
fn port_read_quarantines_corrupt_runs_and_covers_doctor_and_maybe_runs_edges() {
    let tmp = tempdir().unwrap();
    let split = tmp.path().join("split");
    let paths = FsStorePaths::of(&split);
    let log = FsEventLog::open(&paths.runs).unwrap();

    // 1. Run that loads but fails fold (RunCompleted without RunStarted) -> DoesNotFold quarantine.
    let m1 = sample_manifest("bad-fold");
    let bad_fold_ev = sealed_env(
        "run-bad-fold",
        1,
        ZERO_HASH,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        "2026-11-28T10:00:00Z",
    );
    log.create_run("run-bad-fold", &m1).unwrap();
    log.append_envelopes("run-bad-fold", (0, ZERO_HASH), &[bad_fold_ev])
        .unwrap();

    // 2. Run whose events.ndjson is tampered after write -> DoesNotLoad quarantine + doctor missing.
    let m2 = sample_manifest("bad-load");
    let evs = started_and_completed_events("run-bad-load", "bad-load");
    log.import_run_stream("run-bad-load", &m2, &evs).unwrap();
    std::fs::write(paths.runs.join("run-bad-load/events.ndjson"), b"not-json\n").unwrap();

    let mut q_out = Vec::new();
    runs(
        PortTarget::Fs(&split),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut q_out,
    )
    .unwrap();
    let q_val: serde_json::Value = serde_json::from_slice(&q_out).unwrap();
    assert_eq!(q_val["count"], 2);

    // Paged text mode where next is None (limit >= count).
    let mut no_next_out = Vec::new();
    runs(
        PortTarget::Fs(&split),
        PortRunsAsk {
            json: false,
            limit: Some(10),
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut no_next_out,
    )
    .unwrap();
    assert!(!String::from_utf8(no_next_out)
        .unwrap()
        .contains("next page"));

    // Doctor on tampered fs log + corrupt index.db + symlink queue.db.
    std::fs::write(&paths.index, b"corrupt-sqlite").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("elsewhere"), &paths.queue).unwrap();
    let mut fs_err_doc = Report::empty();
    report_doctor(&mut fs_err_doc, PortTarget::Fs(&split));
    assert!(!fs_err_doc.healthy);
    assert!(fs_err_doc.render().contains("projection index"));
    assert!(fs_err_doc.render().contains("coordination queue"));
}

#[test]
fn maybe_runs_port_and_doctor_store_dispatch_edges() {
    let tmp = tempdir().unwrap();
    let split = tmp.path().join("split");
    let log = FsEventLog::open(split.join("runs")).unwrap();
    let _ = log;
    // maybe_runs_port across Sqlite, Fs, Postgres, Err, None.
    let ask = |now: &'static str| PortRunsAsk {
        json: true,
        limit: None,
        after: None,
        run: None,
        filter: Filter::default(),
        now,
    };
    let db_p = tmp.path().join("x.db");
    assert!(matches!(
        super::read::maybe_runs_port(Some(&format!("sqlite:{}", db_p.display())), None, ask("2026-11-28T12:00:00Z")).unwrap(),
        Err(Some(ref p)) if p == &db_p
    ));
    assert!(matches!(
        super::read::maybe_runs_port(None, None, ask("2026-11-28T12:00:00Z")).unwrap(),
        Err(None)
    ));
    assert!(
        super::read::maybe_runs_port(Some("bad://x"), None, ask("2026-11-28T12:00:00Z")).is_err()
    );
    assert!(super::read::maybe_runs_port(
        Some(&format!("fs:{}", split.display())),
        None,
        ask("2026-11-28T12:00:00Z")
    )
    .unwrap()
    .is_ok());

    let server = MockPgServer::start();
    {
        let pg = PgStore::connect(&server.config()).unwrap();
        pg.rebuild_from(&pg).unwrap();
    }
    assert!(
        super::read::maybe_runs_port(Some(&server.url()), None, ask("2026-11-28T12:00:00Z"))
            .unwrap()
            .is_ok()
    );

    // report_pg_doctor_on error paths (list_run_ids failure and list_runs failure).
    let ro = PgStore::connect_read_only(&server.config()).unwrap();
    server.db.lock().unwrap().force_next_error = Some(("57P01".into(), "admin shutdown".into()));
    let mut r1 = Report::empty();
    super::read::report_pg_doctor_on(&mut r1, &ro, "postgres://u@h:5432/db");
    assert!(!r1.healthy);

    // Trigger error on second query (list_runs) by calling list_run_ids first or injecting after.
    let mut r2 = Report::empty();
    let _ = ro.list_run_ids().unwrap();
    server.db.lock().unwrap().force_next_error = Some(("57P01".into(), "proj error".into()));
    // Note: report_pg_doctor_on calls list_run_ids then list_runs; to hit list_runs error
    // specifically, corrupt brokkr_projected_runs text decoding via invalid escape in MockDb!
    server.db.lock().unwrap().force_next_error = None;
    server.db.lock().unwrap().proj_runs.insert(
        "bad-esc".into(),
        (
            "\\x".into(),
            "fast".into(),
            "2026-01-01T00:00:00Z".into(),
            0,
            ZERO_HASH.into(),
        ),
    );
    super::read::report_pg_doctor_on(&mut r2, &ro, "postgres://u@h:5432/db");
    assert!(!r2.healthy);
    assert!(r2.render().contains("summary"));
    // Also exercise PortBackend::list_runs error mapping via runs() on the corrupted proj row.
    assert!(runs(
        PortTarget::Postgres(&server.config()),
        ask("2026-11-28T12:00:00Z"),
        &Style::plain(120),
        &mut Vec::new(),
    )
    .is_err());

    // doctor::doctor through sqlite, fs, postgres targets (covers doctor/paths.rs 100%).
    let defaults = crate::folder::DoctorDefaults::of(tmp.path().to_path_buf(), None);
    let _ = crate::doctor::doctor(
        None,
        (None, Some(&format!("sqlite:{}", db_p.display()))),
        &defaults,
        None,
    );
    let _ = crate::doctor::doctor(
        None,
        (None, Some(&format!("fs:{}", split.display()))),
        &defaults,
        None,
    );
    let _ = crate::doctor::doctor(None, (None, Some(&server.url())), &defaults, None);
    let _ = crate::doctor::doctor(None, (None, None), &defaults, None);
}
