//! Unit tests for strict read-only read surfaces (`runs`, `inspect`, `doctor`)
//! over `sqlite:<path>`, `fs:<dir>`, and `postgres://...` (`MockPgServer`).

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::ending::Ending;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    EventLog, FsEventLog, NewEvent, ProjectionStore, RunMetadata, SqliteCoordinationStore,
    SqliteProjectionStore,
};
use brokkr_store::{Store, StoreError};
use brokkr_store_pg::test_support::{sample_manifest, sealed_env, MockPgServer};
use brokkr_store_pg::PgStore;
use serde_json::json;
use tempfile::tempdir;

use super::read::{
    inspect_load, report_doctor, report_pg_doctor_on, runs, PortReadError, PortRunsAsk, PortTarget,
};
use super::StoreTargetError;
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

pub(super) fn started_and_completed_events_at(
    run_id: &str,
    feature: &str,
    start_ts: &str,
    end_ts: &str,
) -> Vec<brokkr_core::EventEnvelope> {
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
        start_ts,
    );
    let e2 = sealed_env(
        run_id,
        2,
        &e1.event_hash,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        end_ts,
    );
    vec![e1, e2]
}

fn started_and_completed_events(run_id: &str, feature: &str) -> Vec<brokkr_core::EventEnvelope> {
    started_and_completed_events_at(
        run_id,
        feature,
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    )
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
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::StoreDirMissing(p)) if *p == missing
    ));
    assert!(!missing.exists());

    let file_path = tmp.path().join("plain-file");
    std::fs::write(&file_path, b"nope").unwrap();
    let mut report = Report::empty();
    report_doctor(&mut report, PortTarget::Fs(&file_path));
    assert!(!report.healthy);
    assert!(report.render().contains("store path is not a directory"));

    let split_root = tmp.path().join("split");
    let paths = FsStorePaths::of(&split_root);
    let log = FsEventLog::open(&paths.runs).unwrap();
    let manifest1 = sample_manifest("feat-alpha");
    let evs1 = started_and_completed_events_at(
        "run-alpha-1",
        "feat-alpha",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    log.import_run_stream("run-alpha-1", &manifest1, &evs1)
        .unwrap();
    let manifest2 = sample_manifest("feat-beta");
    let evs2 = started_and_completed_events_at(
        "run-beta-2",
        "feat-beta",
        "2026-11-28T10:10:00Z",
        "2026-11-28T10:15:00Z",
    );
    log.import_run_stream("run-beta-2", &manifest2, &evs2)
        .unwrap();

    // Doctor warns when index.db is absent, never creates index.db or queue.db.
    let mut doc = Report::empty();
    report_doctor(&mut doc, PortTarget::Fs(&split_root));
    assert!(doc.healthy);
    assert!(doc
        .render()
        .contains("absent (run 'brokkr journal reindex --store "));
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
}

#[test]
fn fs_read_surfaces_with_index_queue_paging_filters_and_unindexed_membership() {
    let tmp = tempdir().unwrap();
    let split_root = tmp.path().join("split");
    let paths = FsStorePaths::of(&split_root);
    let log = FsEventLog::open(&paths.runs).unwrap();
    let evs1 = started_and_completed_events_at(
        "run-alpha-1",
        "feat-alpha",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    log.import_run_stream("run-alpha-1", &sample_manifest("feat-alpha"), &evs1)
        .unwrap();
    let evs2 = started_and_completed_events_at(
        "run-beta-2",
        "feat-beta",
        "2026-11-28T10:10:00Z",
        "2026-11-28T10:15:00Z",
    );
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

    // Paged continuation hint preserves --ending / --needs-operator / --hide-settled flags.
    let mut text_out = Vec::new();
    runs(
        PortTarget::Fs(&split_root),
        PortRunsAsk {
            json: false,
            limit: Some(1),
            after: None,
            run: None,
            filter: Filter {
                ending: Some(Ending::Shipped),
                needs_operator: false,
                hide_settled: false,
            },
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut text_out,
    )
    .unwrap();
    let text_str = String::from_utf8(text_out).unwrap();
    assert!(text_str.contains("next page  brokkr runs --store "));
    assert!(text_str.contains("--ending shipped"));

    assert_fs_json_paging(&split_root);

    assert_fs_single_inspect_and_doctor(&split_root);
    assert_fs_unindexed_run_membership_and_lag(&split_root, &log);
}

fn assert_fs_unindexed_run_membership_and_lag(split_root: &std::path::Path, log: &FsEventLog) {
    // Newly committed run NOT yet in index.db is still visible to runs, --run, inspect, and latest!
    let evs3 = started_and_completed_events_at(
        "run-gamma-3",
        "feat-gamma",
        "2026-11-28T10:30:00Z",
        "2026-11-28T10:35:00Z",
    );
    log.import_run_stream("run-gamma-3", &sample_manifest("feat-gamma"), &evs3)
        .unwrap();
    let mut all_out = Vec::new();
    runs(
        PortTarget::Fs(split_root),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: None,
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut all_out,
    )
    .unwrap();
    let all_val: serde_json::Value = serde_json::from_slice(&all_out).unwrap();
    assert_eq!(all_val["count"], 3);
    let (_, latest_id, _, _) =
        inspect_load(PortTarget::Fs(split_root), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(latest_id, "run-gamma-3");

    // FS doctor warns on lagging index.db (2 projected vs 3 verified runs).
    let mut lag_doc = Report::empty();
    report_doctor(&mut lag_doc, PortTarget::Fs(split_root));
    assert!(lag_doc.healthy);
    assert!(lag_doc
        .render()
        .contains("2 projected runs vs 3 event-log runs"));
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

    let missing_err = runs(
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
    .unwrap_err();
    assert!(matches!(
        missing_err.downcast_ref::<PortReadError>(),
        Some(PortReadError::Store(StoreError::RunNotFound(id))) if id == "no-such-run"
    ));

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

    // Distinct timestamps let us assert the EXACT latest run ID!
    let (_, latest_id, _, _) =
        inspect_load(PortTarget::Fs(split_root), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(latest_id, "run-beta-2");

    let mut doc2 = Report::empty();
    report_doctor(&mut doc2, PortTarget::Fs(split_root));
    assert!(doc2.healthy);
    assert!(
        doc2.render().contains("projection index:")
            && doc2.render().contains("read-only verified, 2 runs")
    );
    assert!(doc2.render().contains("coordination queue:"));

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
fn unpaged_port_runs_uses_view_section_order_needs_operator_before_newer_completed() {
    let tmp = tempdir().unwrap();
    let split = tmp.path().join("split");
    let log = FsEventLog::open(split.join("runs")).unwrap();

    // Older quarantined (needs-operator) run at 09:00Z.
    let m_old = sample_manifest("needs-op-feat");
    let bad_ev = sealed_env(
        "run-needs-op",
        1,
        ZERO_HASH,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        "2026-11-28T09:00:00Z",
    );
    log.create_run("run-needs-op", &m_old).unwrap();
    log.append_envelopes("run-needs-op", (0, ZERO_HASH), &[bad_ev])
        .unwrap();

    // Newer completed run at 11:00Z.
    let evs_new = started_and_completed_events_at(
        "run-newer-done",
        "done-feat",
        "2026-11-28T11:00:00Z",
        "2026-11-28T11:05:00Z",
    );
    log.import_run_stream("run-newer-done", &sample_manifest("done-feat"), &evs_new)
        .unwrap();

    let mut out = Vec::new();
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
        &mut out,
    )
    .unwrap();
    let val: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(val["count"], 2);
    assert_eq!(val["runs"][0]["run_id"], "run-needs-op");
    assert_eq!(val["runs"][1]["run_id"], "run-newer-done");
}

#[test]
fn postgres_read_surfaces_are_strictly_read_only_reconcile_membership_and_strip_hint_passwords() {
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
        let evs1 = started_and_completed_events_at(
            "pg-run-1",
            "pg-read-feat",
            "2026-11-28T10:00:00Z",
            "2026-11-28T10:05:00Z",
        );
        writer
            .import_run_stream("pg-run-1", &sample_manifest("pg-read-feat"), &evs1)
            .unwrap();
        let evs2 = started_and_completed_events_at(
            "pg-run-2",
            "pg-read-feat-2",
            "2026-11-28T10:10:00Z",
            "2026-11-28T10:15:00Z",
        );
        writer
            .import_run_stream("pg-run-2", &sample_manifest("pg-read-feat-2"), &evs2)
            .unwrap();
        writer.rebuild_from(&writer).unwrap();
    }

    server.db.lock().unwrap().queries.clear();

    // Paged text hint omits :***@ password so PGPASSWORD works, and keeps filter flags.
    let mut paged_text = Vec::new();
    runs(
        PortTarget::Postgres(&cfg),
        PortRunsAsk {
            json: false,
            limit: Some(1),
            after: None,
            run: None,
            filter: Filter {
                ending: Some(Ending::Shipped),
                needs_operator: false,
                hide_settled: false,
            },
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut paged_text,
    )
    .unwrap();
    let paged_str = String::from_utf8(paged_text).unwrap();
    assert!(paged_str.contains(&format!(
        "next page  brokkr runs --store {} --limit 1 --after ",
        cfg.hint_url()
    )));
    assert!(paged_str.contains("--ending shipped"));
    assert!(!paged_str.contains(&format!("--store {}", cfg.redacted_url())));
    assert!(!paged_str.contains(":pw@"));

    assert_pg_unindexed_membership_and_doctor(&server, &cfg);
}

fn assert_pg_unindexed_membership_and_doctor(
    server: &MockPgServer,
    cfg: &brokkr_store_pg::PgConfig,
) {
    // Unindexed/unstarted run committed after rebuild is still found by runs and inspect!
    {
        let writer = PgStore::connect(cfg).unwrap();
        writer
            .create_run("pg-run-3-unindexed", &sample_manifest("pg-unindexed"))
            .unwrap();
    }
    server.db.lock().unwrap().queries.clear();

    let mut json_out = Vec::new();
    runs(
        PortTarget::Postgres(cfg),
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
    assert_eq!(val["count"], 3);

    let (view, resolved, state, events) = inspect_load(
        PortTarget::Postgres(cfg),
        "pg-run-1",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(resolved, "pg-run-1");
    assert_eq!(events.len(), 2);
    assert_eq!(state.seq, 2);
    assert_eq!(view.dashboard.run_id.as_deref(), Some("pg-run-1"));

    let mut doc = Report::empty();
    report_doctor(&mut doc, PortTarget::Postgres(cfg));
    assert!(doc.healthy);
    let doc_str = doc.render();
    assert!(doc_str.contains("opens (postgres, 3 runs, 4 events)"));
    assert!(doc_str.contains("2 projected runs vs 3 event-log runs"));
    assert!(doc_str.contains(&format!(
        "brokkr journal reindex --store {}",
        cfg.hint_url()
    )));
    assert!(!doc_str.contains(&format!("--store {}", cfg.redacted_url())));
    assert!(!doc_str.contains(":pw@"));
    assert_no_mutating_pg_queries(&server.db.lock().unwrap().queries);
}

#[test]
fn postgres_doctor_detects_corrupt_chain_manifest_and_equal_length_mismatched_ids() {
    let server = MockPgServer::start();
    let cfg = server.config();
    {
        let writer = PgStore::connect(&cfg).unwrap();
        let evs = started_and_completed_events("pg-run-1", "pg-read-feat");
        writer
            .import_run_stream("pg-run-1", &sample_manifest("pg-read-feat"), &evs)
            .unwrap();
        writer.rebuild_from(&writer).unwrap();
    }

    // 1. Equal-length mismatched IDs (log has pg-run-1, proj has orphan-run-9) -> unhealthy!
    {
        let mut db = server.db.lock().unwrap();
        db.proj_runs.clear();
        db.proj_runs.insert(
            "orphan-run-9".into(),
            (
                "orphan".into(),
                "fast".into(),
                "2026-11-28T10:00:00Z".into(),
                0,
                ZERO_HASH.into(),
            ),
        );
    }
    let mut doc_mismatch = Report::empty();
    report_doctor(&mut doc_mismatch, PortTarget::Postgres(&cfg));
    assert!(!doc_mismatch.healthy);
    assert!(doc_mismatch
        .render()
        .contains("projection divergence (1 orphan, 1 divergent, 0 unindexed, 0 lagging"));
    assert!(doc_mismatch
        .render()
        .contains(&format!("--store {}", cfg.hint_url())));

    // 2. Broken hash chain in brokkr_events -> unhealthy database error!
    {
        let writer = PgStore::connect(&cfg).unwrap();
        writer.rebuild_from(&writer).unwrap();
    }
    server
        .db
        .lock()
        .unwrap()
        .events
        .get_mut(&("pg-run-1".into(), 1))
        .unwrap()
        .1 = "tampered-hash".into();
    let mut doc_chain = Report::empty();
    report_doctor(&mut doc_chain, PortTarget::Postgres(&cfg));
    assert!(!doc_chain.healthy);
    assert!(doc_chain.render().contains("MISSING  database:"));

    // 3. Invalid clock error on Postgres reads is redacted and read-only.
    let server2 = MockPgServer::start();
    let cfg2 = server2.config();
    {
        let writer = PgStore::connect(&cfg2).unwrap();
        writer.rebuild_from(&writer).unwrap();
    }
    server2.db.lock().unwrap().queries.clear();
    let clk_err = runs(
        PortTarget::Postgres(&cfg2),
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
    assert!(clk_err.to_string().contains("not-rfc3339"));
    assert!(!clk_err.to_string().contains(":pw@"));
    assert_no_mutating_pg_queries(&server2.db.lock().unwrap().queries);
}

fn store_inspect_args(
    run: &str,
    store: Option<String>,
    db: Option<std::path::PathBuf>,
    realms: Option<std::path::PathBuf>,
    json: bool,
) -> crate::cli_args::InspectArgs {
    crate::cli_args::InspectArgs {
        run: run.into(),
        realms,
        db,
        store,
        json,
        phase: None,
        seat: None,
        capability_call: None,
        repo: None,
    }
}

#[test]
fn cli_runs_inspect_and_doctor_route_via_store_flag_and_validate_realms() {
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
        store_inspect_args(
            "cli-run-1",
            Some(format!("sqlite:{}", db_path.display())),
            None,
            None,
            true,
        ),
        &mut inspect_out,
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    let val: serde_json::Value = serde_json::from_slice(&inspect_out).unwrap();
    assert_eq!(val["dashboard"]["run_id"], "cli-run-1");

    // Explicit --db + invalid --realms must validate --realms instead of dropping it!
    let bad_realms = tmp.path().join("no-such-realms.json");
    let err_db_realms = crate::verbs::readouts::inspect(
        tmp.path(),
        store_inspect_args(
            "cli-run-1",
            None,
            Some(db_path.clone()),
            Some(bad_realms.clone()),
            true,
        ),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_db_realms.downcast_ref::<brokkr_runtime::WorldError>(),
            Some(brokkr_runtime::WorldError::Missing(path)) if std::path::Path::new(path) == bad_realms
        ),
        "expected WorldError::Missing for {}, got: {err_db_realms:?}",
        bad_realms.display()
    );

    let err_runs_bad_store = crate::verbs::readouts::runs(
        tmp.path(),
        crate::cli_args::RunsArgs {
            realms: None,
            db: None,
            store: Some("mysql://bad".into()),
            json: true,
            limit: None,
            after: None,
            run: None,
            ending: None,
            needs_operator: false,
            hide_settled: false,
        },
    )
    .unwrap_err();
    assert!(matches!(
        err_runs_bad_store.downcast_ref::<crate::store_target::StoreTargetError>(),
        Some(crate::store_target::StoreTargetError::UnsupportedScheme)
    ));

    assert_cli_inspect_fs_pg_and_invalid_store(tmp.path(), &bad_realms, &manifest, &evs);
}

fn assert_cli_inspect_fs_pg_and_invalid_store(
    root: &std::path::Path,
    bad_realms: &std::path::Path,
    manifest: &serde_json::Value,
    evs: &[brokkr_core::EventEnvelope],
) {
    let split_dir = root.join("split");
    let log = FsEventLog::open(split_dir.join("runs")).unwrap();
    log.import_run_stream("cli-run-1", manifest, evs).unwrap();
    let mut fs_inspect_text = Vec::new();
    let code = crate::verbs::readouts::inspect(
        root,
        store_inspect_args(
            "cli-run-1",
            Some(format!("fs:{}", split_dir.display())),
            None,
            None,
            false,
        ),
        &mut fs_inspect_text,
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    assert!(String::from_utf8(fs_inspect_text)
        .unwrap()
        .contains("cli-run-1"));

    // Explicit --store fs:<dir> + invalid --realms must validate --realms too!
    let err_fs_realms = crate::verbs::readouts::inspect(
        root,
        store_inspect_args(
            "cli-run-1",
            Some(format!("fs:{}", split_dir.display())),
            None,
            Some(bad_realms.to_path_buf()),
            true,
        ),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_fs_realms.downcast_ref::<brokkr_runtime::WorldError>(),
            Some(brokkr_runtime::WorldError::Missing(path)) if std::path::Path::new(path) == bad_realms
        ),
        "expected WorldError::Missing for {}, got: {err_fs_realms:?}",
        bad_realms.display()
    );

    let server = MockPgServer::start();
    {
        let pg = PgStore::connect(&server.config()).unwrap();
        pg.import_run_stream("cli-run-1", manifest, evs).unwrap();
        pg.rebuild_from(&pg).unwrap();
    }
    let mut pg_inspect_json = Vec::new();
    let code = crate::verbs::readouts::inspect(
        root,
        store_inspect_args("cli-run-1", Some(server.url()), None, None, true),
        &mut pg_inspect_json,
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    let pg_val: serde_json::Value = serde_json::from_slice(&pg_inspect_json).unwrap();
    assert_eq!(pg_val["dashboard"]["run_id"], "cli-run-1");

    let defaults = crate::folder::DoctorDefaults::of(root.to_path_buf(), None);
    let rep = crate::doctor::doctor(None, (None, Some("mysql://u:SECRET@h/db")), &defaults, None);
    assert!(!rep.healthy);
    assert!(rep.render().contains("unsupported store target scheme"));
    assert!(!rep.render().contains("SECRET"));
}

#[test]
fn port_read_quarantines_corrupt_runs_manifest_and_meta_and_checks_fs_doctor_strictly() {
    let tmp = tempdir().unwrap();
    let split = tmp.path().join("split");
    let paths = FsStorePaths::of(&split);
    let log = FsEventLog::open(&paths.runs).unwrap();

    // 1. Run that loads but fails fold -> DoesNotFold quarantine.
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

    // 2. Run whose events.ndjson is tampered -> DoesNotLoad quarantine.
    let evs = started_and_completed_events("run-bad-load", "bad-load");
    log.import_run_stream("run-bad-load", &sample_manifest("bad-load"), &evs)
        .unwrap();
    std::fs::write(paths.runs.join("run-bad-load/events.ndjson"), b"not-json\n").unwrap();

    // 3. Run whose manifest.json is corrupt (with no index.db) -> DoesNotLoad quarantine, never dropped!
    let evs3 = started_and_completed_events("run-bad-manifest", "bad-manifest");
    log.import_run_stream("run-bad-manifest", &sample_manifest("bad-manifest"), &evs3)
        .unwrap();
    std::fs::write(
        paths.runs.join("run-bad-manifest/manifest.json"),
        b"not-json",
    )
    .unwrap();

    // 4. Run whose run_meta.json is corrupt (with no index.db) -> DoesNotLoad quarantine, never dropped!
    let evs4 = started_and_completed_events("run-bad-meta", "bad-meta");
    log.import_run_stream("run-bad-meta", &sample_manifest("bad-meta"), &evs4)
        .unwrap();
    std::fs::write(paths.runs.join("run-bad-meta/run_meta.json"), b"{bad-json").unwrap();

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
    assert_eq!(q_val["count"], 4);
    let by_id: std::collections::BTreeMap<&str, &serde_json::Value> = q_val["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["run_id"].as_str().unwrap(), row))
        .collect();
    assert_corrupt_quarantine_details(&split, &paths, &by_id);
    assert_fs_doctor_strict_index_and_queue_checks(tmp.path(), &split, &paths, &evs);
}

fn assert_corrupt_quarantine_details(
    split: &std::path::Path,
    paths: &FsStorePaths,
    by_id: &std::collections::BTreeMap<&str, &serde_json::Value>,
) {
    let expected_damaged = |path: &std::path::Path, reason: &str| {
        format!(
            "the journal '{}' is damaged ({reason}); nothing was read from it; restore it from a backup with `brokkr journal restore` and see the guide's \"A damaged journal\" (#1000)",
            path.display().to_string().escape_debug()
        )
    };
    let bad_events_path = paths.runs.join("run-bad-load/events.ndjson");
    let bad_manifest_path = paths.runs.join("run-bad-manifest/manifest.json");
    let bad_meta_path = paths.runs.join("run-bad-meta/run_meta.json");
    for (id, expected_quarantine, expected_detail) in [
        (
            "run-bad-fold",
            "does_not_fold",
            "event 1: first event must be run/started".to_string(),
        ),
        (
            "run-bad-load",
            "does_not_load",
            expected_damaged(
                &bad_events_path,
                "run 'run-bad-load' holds an envelope at seq 1 that is not JSON",
            ),
        ),
        (
            "run-bad-manifest",
            "does_not_load",
            expected_damaged(
                &bad_manifest_path,
                "malformed JSON: expected ident at line 1 column 2",
            ),
        ),
        (
            "run-bad-meta",
            "does_not_load",
            expected_damaged(
                &bad_meta_path,
                "malformed JSON: key must be a string at line 1 column 2",
            ),
        ),
    ] {
        let row = by_id[id];
        assert_eq!(row["quarantine"], expected_quarantine, "row: {row}");
        assert_eq!(row["verdict"]["standing"], "quarantined", "row: {row}");
        assert_eq!(row["status_known"], false, "row: {row}");
        assert_eq!(
            row["detail"].as_str(),
            Some(expected_detail.as_str()),
            "exact refusal detail mismatch for {id}: {row}"
        );
    }

    for (run_id, file_rel) in [
        ("run-bad-manifest", "run-bad-manifest/manifest.json"),
        ("run-bad-meta", "run-bad-meta/run_meta.json"),
    ] {
        let bad_path = paths.runs.join(file_rel);
        let err = inspect_load(PortTarget::Fs(split), run_id, "2026-11-28T12:00:00Z")
            .err()
            .unwrap();
        assert!(matches!(
            err.downcast_ref::<PortReadError>(),
            Some(PortReadError::Store(StoreError::Damaged {
                journal,
                damage: brokkr_store::Damage::MalformedJson { .. },
            })) if journal == &bad_path
        ));
    }
}

fn assert_fs_doctor_strict_index_and_queue_checks(
    tmp_root: &std::path::Path,
    split: &std::path::Path,
    paths: &FsStorePaths,
    evs: &[brokkr_core::EventEnvelope],
) {
    // Paged text mode where next is None (limit >= count).
    let mut no_next_out = Vec::new();
    runs(
        PortTarget::Fs(split),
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

    // FS doctor refuses empty (no-schema) index.db and empty queue.db strictly like read verbs!
    drop(rusqlite::Connection::open(&paths.index).unwrap());
    drop(rusqlite::Connection::open(&paths.queue).unwrap());
    let mut empty_side_doc = Report::empty();
    report_doctor(&mut empty_side_doc, PortTarget::Fs(split));
    assert!(!empty_side_doc.healthy);
    assert!(empty_side_doc
        .render()
        .contains("MISSING  projection index:"));
    assert!(empty_side_doc
        .render()
        .contains("MISSING  coordination queue:"));

    // Valid index.db alongside a tampered FsEventLog + indexed run failing load_stream:
    let _ = std::fs::remove_file(&paths.index);
    let _ = std::fs::remove_file(&paths.queue);
    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.apply_envelopes("run-bad-load", Some(&sample_manifest("bad-load")), evs)
            .unwrap();
    }
    let mut indexed_bad_out = Vec::new();
    runs(
        PortTarget::Fs(split),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: Some("run-bad-load"),
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut indexed_bad_out,
    )
    .unwrap();
    let idx_bad_val: serde_json::Value = serde_json::from_slice(&indexed_bad_out).unwrap();
    assert_eq!(idx_bad_val["runs"][0]["quarantine"], "does_not_load");
    let mut valid_idx_tampered_log_doc = Report::empty();
    report_doctor(&mut valid_idx_tampered_log_doc, PortTarget::Fs(split));
    assert!(!valid_idx_tampered_log_doc.healthy);
    assert!(valid_idx_tampered_log_doc
        .render()
        .contains("ok       projection index:"));

    // FS doctor refuses corrupt index.db, symlink index.db, and symlink queue.db.
    std::fs::write(&paths.index, b"corrupt-sqlite").unwrap();
    let _ = std::fs::remove_file(&paths.queue);
    std::os::unix::fs::symlink(tmp_root.join("elsewhere"), &paths.queue).unwrap();
    let mut fs_err_doc = Report::empty();
    report_doctor(&mut fs_err_doc, PortTarget::Fs(split));
    assert!(!fs_err_doc.healthy);
    assert!(fs_err_doc.render().contains("MISSING  projection index:"));
    assert!(fs_err_doc.render().contains("MISSING  coordination queue:"));

    let _ = std::fs::remove_file(&paths.index);
    std::os::unix::fs::symlink(tmp_root.join("elsewhere-idx"), &paths.index).unwrap();
    let mut sym_idx_doc = Report::empty();
    report_doctor(&mut sym_idx_doc, PortTarget::Fs(split));
    assert!(!sym_idx_doc.healthy);
    assert!(sym_idx_doc.render().contains("MISSING  projection index:"));
}

#[test]
fn maybe_runs_port_and_doctor_store_dispatch_edges_and_sqlite_read_only_probe() {
    let tmp = tempdir().unwrap();
    let split = tmp.path().join("split");
    let _log = FsEventLog::open(split.join("runs")).unwrap();
    let ask = |now: &'static str| PortRunsAsk {
        json: true,
        limit: None,
        after: None,
        run: None,
        filter: Filter::default(),
        now,
    };
    let missing_db = tmp.path().join("missing-readonly.db");
    assert!(matches!(
        super::read::maybe_runs_port(
            (tmp.path(), None),
            (Some(&format!("sqlite:{}", missing_db.display())), None),
            ask("2026-11-28T12:00:00Z"),
        )
        .unwrap(),
        Err(Some(ref p)) if p == &missing_db
    ));
    assert!(matches!(
        super::read::maybe_runs_port(
            (tmp.path(), None),
            (None, None),
            ask("2026-11-28T12:00:00Z")
        )
        .unwrap(),
        Err(None)
    ));
    let bad_err = super::read::maybe_runs_port(
        (tmp.path(), None),
        (Some("bad://x"), None),
        ask("2026-11-28T12:00:00Z"),
    )
    .unwrap_err();
    assert!(matches!(
        bad_err.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::UnsupportedScheme)
    ));
    assert_eq!(
        super::read::maybe_runs_port(
            (tmp.path(), None),
            (Some(&format!("fs:{}", split.display())), None),
            ask("2026-11-28T12:00:00Z"),
        )
        .unwrap()
        .unwrap(),
        crate::Exit::Completed.into()
    );

    let server = MockPgServer::start();
    {
        let pg = PgStore::connect(&server.config()).unwrap();
        pg.rebuild_from(&pg).unwrap();
    }
    assert_eq!(
        super::read::maybe_runs_port(
            (tmp.path(), None),
            (Some(&server.url()), None),
            ask("2026-11-28T12:00:00Z"),
        )
        .unwrap()
        .unwrap(),
        crate::Exit::Completed.into()
    );

    assert_doctor_pg_errors_and_sqlite_read_only_probe(tmp.path(), &split, &missing_db, &server);
}

fn assert_doctor_pg_errors_and_sqlite_read_only_probe(
    tmp_root: &std::path::Path,
    split: &std::path::Path,
    missing_db: &std::path::Path,
    server: &MockPgServer,
) {
    let ask = |now: &'static str| PortRunsAsk {
        json: true,
        limit: None,
        after: None,
        run: None,
        filter: Filter::default(),
        now,
    };
    // report_pg_doctor_on error paths (read_verified_log failure and list_runs failure).
    let ro = PgStore::connect_read_only(&server.config()).unwrap();
    server.db.lock().unwrap().force_next_error = Some(("57P01".into(), "admin shutdown".into()));
    let mut r1 = Report::empty();
    super::read::report_pg_doctor_on(
        &mut r1,
        &ro,
        "postgres://u:***@h:5432/db",
        "postgres://u@h:5432/db",
        "2026-11-28T12:00:00Z",
    );
    assert!(!r1.healthy);
    assert!(r1.render().contains("MISSING  database:"));

    let mut r2 = Report::empty();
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
    super::read::report_pg_doctor_on(
        &mut r2,
        &ro,
        "postgres://u:***@h:5432/db",
        "postgres://u@h:5432/db",
        "2026-11-28T12:00:00Z",
    );
    assert!(!r2.healthy);
    assert!(r2.render().contains("MISSING  summary:"));
    // Corrupt projection row must NOT block verified PG event-log listing; an
    // authoritative event-log error after connect fails `runs` with credentials redacted.
    let pg_ro = PgStore::connect_read_only(&server.config()).unwrap();
    server.db.lock().unwrap().force_next_error = Some(("57P01".into(), "admin shutdown".into()));
    let pg_runs_err = super::read::runs_on_pg(
        pg_ro,
        &server.config(),
        ask("2026-11-28T12:00:00Z"),
        &Style::plain(120),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(pg_runs_err.to_string().contains("postgres://brokkr:***@"));
    assert!(!pg_runs_err.to_string().contains(":pw@"));

    // doctor --store sqlite:<missing> is strictly read-only: reports MISSING and NEVER creates the file!
    let defaults = crate::folder::DoctorDefaults::of(tmp_root.to_path_buf(), None);
    let rep_missing_sqlite = crate::doctor::doctor(
        None,
        (None, Some(&format!("sqlite:{}", missing_db.display()))),
        &defaults,
        None,
    );
    assert!(!rep_missing_sqlite.healthy);
    assert!(rep_missing_sqlite.render().contains("MISSING  database:"));
    assert!(
        !missing_db.exists(),
        "doctor --store sqlite:<missing> must never create a missing file"
    );

    // doctor --store sqlite:<existing> opens read-only and leaves no WAL/SHM sidecars!
    let existing_db = tmp_root.join("existing.db");
    drop(Store::open(&existing_db).unwrap());
    let _ = std::fs::remove_file(tmp_root.join("existing.db-wal"));
    let _ = std::fs::remove_file(tmp_root.join("existing.db-shm"));
    let rep_existing_sqlite = crate::doctor::doctor(
        None,
        (None, Some(&format!("sqlite:{}", existing_db.display()))),
        &defaults,
        None,
    );
    assert!(rep_existing_sqlite
        .render()
        .contains("opens (read-only verified)"));

    let rep_fs = crate::doctor::doctor(
        None,
        (None, Some(&format!("fs:{}", split.display()))),
        &defaults,
        None,
    );
    assert!(rep_fs
        .render()
        .contains("opens (split event log, 0 runs, 0 events)"));

    server.db.lock().unwrap().proj_runs.clear();
    let rep_pg = crate::doctor::doctor(None, (None, Some(&server.url())), &defaults, None);
    assert!(rep_pg
        .render()
        .contains("opens (postgres, 0 runs, 0 events)"));

    let rep_db_flag = crate::doctor::doctor(None, (Some(&existing_db), None), &defaults, None);
    assert!(rep_db_flag
        .render()
        .contains("opens (WAL, append-only triggers)"));

    let rep_default = crate::doctor::doctor(None, (None, None), &defaults, None);
    assert!(rep_default.render().contains("database:"));
}

fn assert_fs_json_paging(split_root: &std::path::Path) {
    let mut page_json = Vec::new();
    runs(
        PortTarget::Fs(split_root),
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
        PortTarget::Fs(split_root),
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
}

#[test]
fn fs_reconcile_preserves_list_order_and_split_index_order_on_tied_timestamps() {
    let tmp = tempfile::tempdir().unwrap();
    let split = tmp.path().join("split");
    let paths = FsStorePaths::of(&split);
    let log = FsEventLog::open(&paths.runs).unwrap();
    let ts = "2026-11-28T10:00:00Z";

    let m_z = sample_manifest("feat-z");
    let m_a = sample_manifest("feat-a");
    let meta_z = RunMetadata {
        feature: "feat-z".into(),
        created_at: ts.into(),
        list_order: Some(0),
    };
    let meta_a = RunMetadata {
        feature: "feat-a".into(),
        created_at: ts.into(),
        list_order: Some(1),
    };
    log.create_run_with_metadata("run-z", &m_z, &meta_z)
        .unwrap();
    log.create_run_with_metadata("run-a", &m_a, &meta_a)
        .unwrap();
    let ev_z = started_and_completed_events_at("run-z", "feat-z", ts, ts);
    let ev_a = started_and_completed_events_at("run-a", "feat-a", ts, ts);
    log.append_envelopes("run-z", (0, ZERO_HASH), &ev_z)
        .unwrap();
    log.append_envelopes("run-a", (0, ZERO_HASH), &ev_a)
        .unwrap();

    let (_, latest_no_idx, _, _) =
        inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(latest_no_idx, "run-a");

    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.rebuild_from(&log).unwrap();
    }
    let (_, latest_with_idx, _, _) =
        inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(latest_with_idx, "run-a");

    let split_live = tmp.path().join("split-live");
    let live_paths = FsStorePaths::of(&split_live);
    let live_log = FsEventLog::open(&live_paths.runs).unwrap();
    live_log.import_run_stream("run-z", &m_z, &ev_z).unwrap();
    live_log.import_run_stream("run-a", &m_a, &ev_a).unwrap();
    {
        let idx = SqliteProjectionStore::open(&live_paths.index).unwrap();
        idx.apply_envelopes("run-z", Some(&m_z), &ev_z).unwrap();
        idx.apply_envelopes("run-a", Some(&m_a), &ev_a).unwrap();
    }
    let (_, latest_live, _, _) = inspect_load(
        PortTarget::Fs(&split_live),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    {
        let idx = SqliteProjectionStore::open(&live_paths.index).unwrap();
        idx.rebuild_from(&live_log).unwrap();
    }
    let (_, latest_live_after, _, _) = inspect_load(
        PortTarget::Fs(&split_live),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(
        (latest_live.as_str(), latest_live_after.as_str()),
        ("run-z", "run-z")
    );
}

#[test]
fn fs_missing_manifest_quarantines_bad_run_without_blocking_healthy_fleet_or_inspect() {
    let tmp = tempfile::tempdir().unwrap();
    let split = tmp.path().join("split");
    let paths = FsStorePaths::of(&split);
    let log = FsEventLog::open(&paths.runs).unwrap();

    let ev_ok = started_and_completed_events("run-healthy", "healthy-feat");
    log.import_run_stream("run-healthy", &sample_manifest("healthy-feat"), &ev_ok)
        .unwrap();
    let ev_bad = started_and_completed_events("run-no-manifest", "broken-feat");
    log.import_run_stream("run-no-manifest", &sample_manifest("broken-feat"), &ev_bad)
        .unwrap();
    let missing_manifest = paths.runs.join("run-no-manifest/manifest.json");
    std::fs::remove_file(&missing_manifest).unwrap();

    let mut out = Vec::new();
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
        &mut out,
    )
    .unwrap();
    let val: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(val["count"], 2);
    let by_id: std::collections::BTreeMap<&str, &serde_json::Value> = val["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["run_id"].as_str().unwrap(), row))
        .collect();
    assert!(by_id["run-healthy"]["quarantine"].is_null());
    assert_eq!(by_id["run-no-manifest"]["quarantine"], "does_not_load");
    let expected_detail = format!(
        "the journal '{}' is damaged (run directory is missing a regular manifest.json); nothing was read from it; restore it from a backup with `brokkr journal restore` and see the guide's \"A damaged journal\" (#1000)",
        missing_manifest.display().to_string().escape_debug()
    );
    assert_eq!(
        by_id["run-no-manifest"]["detail"].as_str(),
        Some(expected_detail.as_str())
    );

    let (_, resolved, state, _) = inspect_load(
        PortTarget::Fs(&split),
        "run-healthy",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(resolved, "run-healthy");
    assert_eq!(state.seq, 2);

    let err = inspect_load(
        PortTarget::Fs(&split),
        "run-no-manifest",
        "2026-11-28T12:00:00Z",
    )
    .err()
    .unwrap();
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::Store(StoreError::Damaged {
            journal,
            damage: brokkr_store::Damage::MissingManifest,
        })) if journal == &missing_manifest
    ));
}

#[test]
fn reconcile_rejects_stale_projected_headers_and_corrupt_manifest_even_when_indexed() {
    let tmp = tempfile::tempdir().unwrap();
    let split = tmp.path().join("split");
    let paths = FsStorePaths::of(&split);
    let log = FsEventLog::open(&paths.runs).unwrap();

    let ev_old = started_and_completed_events_at(
        "run-old",
        "old-feat",
        "2026-11-28T09:00:00Z",
        "2026-11-28T09:05:00Z",
    );
    log.import_run_stream("run-old", &sample_manifest("old-feat"), &ev_old)
        .unwrap();
    let m_new = sample_manifest("stale-feat");
    let meta_new = RunMetadata {
        feature: "stale-feat".into(),
        created_at: "2026-11-28T08:00:00Z".into(),
        list_order: Some(0),
    };
    log.create_run_with_metadata("run-new", &m_new, &meta_new)
        .unwrap();
    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.rebuild_from(&log).unwrap();
    }

    let ev_new = started_and_completed_events_at(
        "run-new",
        "fresh-feat",
        "2026-11-28T11:00:00Z",
        "2026-11-28T11:05:00Z",
    );
    log.append_envelopes("run-new", (0, ZERO_HASH), &ev_new)
        .unwrap();

    let (_, latest, _, _) =
        inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(latest, "run-new");

    let mut out = Vec::new();
    runs(
        PortTarget::Fs(&split),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: Some("run-new"),
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut out,
    )
    .unwrap();
    let val: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(val["runs"][0]["feature"], "fresh-feat");

    let mut fs_doc = Report::empty();
    report_doctor(&mut fs_doc, PortTarget::Fs(&split));
    assert!(fs_doc.healthy);
    assert!(fs_doc
        .render()
        .contains("projection out of date (1 lagging, 0 unindexed"));

    std::fs::write(paths.runs.join("run-new/run_meta.json"), b"{bad-meta").unwrap();
    let mut bad_out = Vec::new();
    runs(
        PortTarget::Fs(&split),
        PortRunsAsk {
            json: true,
            limit: None,
            after: None,
            run: Some("run-new"),
            filter: Filter::default(),
            now: "2026-11-28T12:00:00Z",
        },
        &Style::plain(120),
        &mut bad_out,
    )
    .unwrap();
    let bad_val: serde_json::Value = serde_json::from_slice(&bad_out).unwrap();
    assert_eq!(bad_val["runs"][0]["quarantine"], "does_not_load");
    let err = inspect_load(PortTarget::Fs(&split), "run-new", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::Store(StoreError::Damaged {
            damage: brokkr_store::Damage::MalformedJson { .. },
            ..
        }))
    ));
}

#[test]
fn doctor_detects_stale_pg_headers_exercises_pg_coordination_and_typed_port_errors() {
    use brokkr_store_pg::PgError;

    let tmp = tempfile::tempdir().unwrap();
    let missing_dir = tmp.path().join("no-such-dir");
    let err_missing = inspect_load(
        PortTarget::Fs(&missing_dir),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .err()
    .unwrap();
    assert!(matches!(
        err_missing.downcast_ref::<PortReadError>(),
        Some(PortReadError::StoreDirMissing(_))
    ));
    let regular_file = tmp.path().join("not-a-dir");
    std::fs::write(&regular_file, b"x").unwrap();
    let err_not_dir = inspect_load(
        PortTarget::Fs(&regular_file),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .err()
    .unwrap();
    assert!(matches!(
        err_not_dir.downcast_ref::<PortReadError>(),
        Some(PortReadError::StorePathNotDirectory(_))
    ));

    let server = MockPgServer::start();
    let cfg = server.config();
    let err_conn = inspect_load(PortTarget::Postgres(&cfg), "latest", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert!(matches!(
        err_conn.downcast_ref::<PortReadError>(),
        Some(PortReadError::PostgresConnect {
            source: PgError::IncompatibleSchema(_),
            ..
        })
    ));

    {
        let writer = PgStore::connect(&cfg).unwrap();
        let ts = "2026-11-28T10:00:00Z";
        let evs1 = started_and_completed_events_at("pg-hdr-1", "pg-hdr-feat", ts, ts);
        let evs2 = started_and_completed_events_at("pg-hdr-2", "pg-hdr-feat", ts, ts);
        writer
            .import_run_stream("pg-hdr-1", &sample_manifest("pg-hdr-feat"), &evs1)
            .unwrap();
        writer
            .import_run_stream("pg-hdr-2", &sample_manifest("pg-hdr-feat"), &evs2)
            .unwrap();
        writer.rebuild_from(&writer).unwrap();
    }
    // Equal-timestamp PG runs tie-break deterministically by run_id (Decision 0128 R5).
    let (_, pg_latest, _, _) =
        inspect_load(PortTarget::Postgres(&cfg), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(pg_latest, "pg-hdr-2");
    let err_clock = inspect_load(PortTarget::Postgres(&cfg), "pg-hdr-1", "not-a-clock")
        .err()
        .unwrap();
    assert!(matches!(
        err_clock.downcast_ref::<PortReadError>(),
        Some(PortReadError::PostgresStore {
            source: StoreError::Clock { .. },
            ..
        })
    ));
    let mut healthy_doc = Report::empty();
    report_doctor(&mut healthy_doc, PortTarget::Postgres(&cfg));
    assert!(healthy_doc.healthy);
    assert!(healthy_doc
        .render()
        .contains("opens (postgres, 0 queued, 0 active cooldowns)"));

    // Genuine recoverable lag: projected at seq 1 with seq 1's hash and only seq 1 in proj_events.
    {
        let mut db = server.db.lock().unwrap();
        let seq1_hash = db.events.get(&("pg-hdr-1".into(), 1)).unwrap().1.clone();
        let hdr = db.proj_runs.get_mut("pg-hdr-1").unwrap();
        hdr.3 = 1;
        hdr.4 = seq1_hash;
        db.proj_events.remove(&("pg-hdr-1".into(), 2));
    }
    let mut stale_doc = Report::empty();
    report_doctor(&mut stale_doc, PortTarget::Postgres(&cfg));
    assert!(stale_doc.healthy);
    assert!(stale_doc
        .render()
        .contains("projection out of date (1 lagging, 0 unindexed"));

    {
        let writer = PgStore::connect(&cfg).unwrap();
        writer.rebuild_from(&writer).unwrap();
    }
    assert_pg_doctor_coordination_errors(&server, &cfg);
}

fn assert_pg_doctor_coordination_errors(server: &MockPgServer, cfg: &brokkr_store_pg::PgConfig) {
    let ro = PgStore::connect_read_only(cfg).unwrap();
    server.db.lock().unwrap().queue_entries.insert(
        1,
        (
            "{}".into(),
            0,
            "bogus-status".into(),
            None,
            None,
            None,
            "2026-11-28T00:00:00Z".into(),
        ),
    );
    let mut q_err_doc = Report::empty();
    report_pg_doctor_on(
        &mut q_err_doc,
        &ro,
        &cfg.redacted_url(),
        &cfg.hint_url(),
        "2026-11-28T12:00:00Z",
    );
    assert!(!q_err_doc.healthy);
    assert!(q_err_doc.render().contains("MISSING  coordination queue:"));
    server.db.lock().unwrap().queue_entries.clear();

    server.db.lock().unwrap().cooldowns.insert(
        1,
        (
            "pg-hdr-1".into(),
            1,
            "site".into(),
            "prov".into(),
            "route".into(),
            i64::MAX,
            "rate limited".into(),
            None,
            1,
            0,
        ),
    );
    let mut cd_err_doc = Report::empty();
    report_pg_doctor_on(
        &mut cd_err_doc,
        &ro,
        &cfg.redacted_url(),
        &cfg.hint_url(),
        "2026-11-28T12:00:00Z",
    );
    assert!(!cd_err_doc.healthy);
    assert!(cd_err_doc.render().contains("MISSING  coordination queue:"));
}

/// A run directory the store refuses to name, selected by prefix, is a typed
/// refusal, never a panic (#1455 final round, `adv-fs-inspect-prefix-panic`).
#[test]
fn inspect_by_prefix_refuses_an_unsafe_listed_run_dir() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("split");
    let paths = FsStorePaths::of(&root);
    FsEventLog::open(&paths.runs).unwrap();
    std::fs::create_dir(paths.runs.join("abc\\def")).unwrap();

    let err = inspect_load(PortTarget::Fs(&root), "abc", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::Store(StoreError::UnsafeRunId(id))) if id == "abc\\u{005c}def"
    ));
}
