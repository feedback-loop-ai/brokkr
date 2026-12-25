//! Parity, ordering, divergence, queue-decoding, and clock tests for read-only
//! port read surfaces (`fs:<dir>` and `postgres://...`).

use std::sync::Arc;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    read_verified_log, CoordinationStore, EventLog, FsEventLog, NewEvent, ProjectionStore,
    RunMetadata, SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::StoreError;
use brokkr_store_pg::test_support::{sample_manifest, MockPgServer};
use brokkr_store_pg::PgStore;
use serde_json::json;

use super::read::{
    inspect_load, report_doctor_at, report_fs_log_and_index_with, runs_on_pg, DoctorTarget,
    PortReadError, PortRunsAsk, PortTarget,
};
use super::read_tests::{json_runs, open_split_dir, started_and_completed_events_at};
use crate::doctor::Report;
use crate::fleet::Filter;
use crate::render::Style;
use crate::selector::{refusal_kind, Refusal};
use crate::store_target::FsStorePaths;

/// The instant the tied runs start and complete at.
const TIED_TS: &str = "2026-11-28T10:00:00Z";

/// `run-<tag>` of feature `feat-<tag>`, started and completed at
/// [`TIED_TS`]: its events beside its manifest.
fn tied_run(tag: &str) -> (Vec<brokkr_core::EventEnvelope>, serde_json::Value) {
    let (run, feature) = (format!("run-{tag}"), format!("feat-{tag}"));
    (
        started_and_completed_events_at(&run, &feature, TIED_TS, TIED_TS),
        sample_manifest(&feature),
    )
}

#[test]
fn fs_partial_stale_and_mixed_list_order_keep_identical_latest_before_and_after_reindex() {
    let tmp = tempfile::tempdir().unwrap();
    let ((ev_z, m_z), (ev_a, m_a)) = (tied_run("z"), tied_run("a"));

    // 1. Partial index: run-z has list_order=0 (unindexed), run-a has list_order=1 (indexed).
    let split_partial = tmp.path().join("partial");
    let p_paths = FsStorePaths::of(&split_partial);
    let p_log = FsEventLog::open(&p_paths.runs).unwrap();
    for (id, m, ord, evs) in [("run-z", &m_z, 0, &ev_z), ("run-a", &m_a, 1, &ev_a)] {
        p_log
            .create_run_with_metadata(
                id,
                m,
                &RunMetadata {
                    feature: m["feature"].as_str().unwrap().into(),
                    created_at: TIED_TS.into(),
                    list_order: Some(ord),
                },
            )
            .unwrap();
        p_log.append_envelopes(id, (0, ZERO_HASH), evs).unwrap();
    }
    {
        let idx = SqliteProjectionStore::open(&p_paths.index).unwrap();
        idx.apply_envelopes("run-a", Some(&m_a), &ev_a).unwrap();
    }
    let (_, before_reidx, _, _) = inspect_load(
        PortTarget::Fs(&split_partial),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    {
        let idx = SqliteProjectionStore::open(&p_paths.index).unwrap();
        idx.rebuild_from(&p_log).unwrap();
    }
    let (_, after_reidx, _, _) = inspect_load(
        PortTarget::Fs(&split_partial),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(
        (before_reidx.as_str(), after_reidx.as_str()),
        ("run-a", "run-a")
    );

    // 2. Partial index with absent list_order: run-a indexed, run-z unindexed -> latest matches reindex.
    let split_partial_none = tmp.path().join("partial-none");
    let partial_paths = FsStorePaths::of(&split_partial_none);
    let partial_log = FsEventLog::open(&partial_paths.runs).unwrap();
    partial_log.import_run_stream("run-z", &m_z, &ev_z).unwrap();
    partial_log.import_run_stream("run-a", &m_a, &ev_a).unwrap();
    {
        let idx = SqliteProjectionStore::open(&partial_paths.index).unwrap();
        idx.apply_envelopes("run-a", Some(&m_a), &ev_a).unwrap();
    }
    let (_, partial_before, _, _) = inspect_load(
        PortTarget::Fs(&split_partial_none),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    {
        let idx = SqliteProjectionStore::open(&partial_paths.index).unwrap();
        idx.rebuild_from(&partial_log).unwrap();
    }
    let (_, partial_after, _, _) = inspect_load(
        PortTarget::Fs(&split_partial_none),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(
        (partial_before.as_str(), partial_after.as_str()),
        ("run-z", "run-z")
    );
}

#[test]
fn fs_stale_timestamp_and_mixed_list_order_keep_identical_latest_after_reindex() {
    let tmp = tempfile::tempdir().unwrap();
    let ((ev_z, m_z), (ev_a, m_a)) = (tied_run("z"), tied_run("a"));

    // 3. Stale timestamp in index.db must NOT distort projected_pos.
    let split_stale = tmp.path().join("stale-ts");
    let s_paths = FsStorePaths::of(&split_stale);
    let s_log = FsEventLog::open(&s_paths.runs).unwrap();
    s_log.import_run_stream("run-z", &m_z, &ev_z).unwrap();
    s_log
        .create_run_with_metadata(
            "run-a",
            &m_a,
            &RunMetadata {
                feature: "feat-a".into(),
                created_at: "2026-11-28T08:00:00Z".into(),
                list_order: None,
            },
        )
        .unwrap();
    {
        let idx = SqliteProjectionStore::open(&s_paths.index).unwrap();
        idx.rebuild_from(&s_log).unwrap();
    }
    s_log
        .append_envelopes("run-a", (0, ZERO_HASH), &ev_a)
        .unwrap();
    let (_, stale_before, _, _) = inspect_load(
        PortTarget::Fs(&split_stale),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    {
        let idx = SqliteProjectionStore::open(&s_paths.index).unwrap();
        idx.rebuild_from(&s_log).unwrap();
    }
    let (_, stale_after, _, _) = inspect_load(
        PortTarget::Fs(&split_stale),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(
        (stale_before.as_str(), stale_after.as_str()),
        ("run-z", "run-z")
    );

    // 4. Mixed recorded Some(0) and absent None list_order: Some(0) sorts before None before & after reindex.
    let split_mixed = tmp.path().join("mixed");
    let m_paths = FsStorePaths::of(&split_mixed);
    let m_log = FsEventLog::open(&m_paths.runs).unwrap();
    m_log
        .create_run_with_metadata(
            "run-z",
            &m_z,
            &RunMetadata {
                feature: "feat-z".into(),
                created_at: TIED_TS.into(),
                list_order: Some(0),
            },
        )
        .unwrap();
    m_log
        .append_envelopes("run-z", (0, ZERO_HASH), &ev_z)
        .unwrap();
    m_log.import_run_stream("run-a", &m_a, &ev_a).unwrap();
    let (_, mixed_before, _, _) = inspect_load(
        PortTarget::Fs(&split_mixed),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    {
        let idx = SqliteProjectionStore::open(&m_paths.index).unwrap();
        idx.rebuild_from(&m_log).unwrap();
    }
    let (_, mixed_after, _, _) = inspect_load(
        PortTarget::Fs(&split_mixed),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(
        (mixed_before.as_str(), mixed_after.as_str()),
        ("run-a", "run-a")
    );
}

fn sample_mixed_cooldown_event(run_id: &str, event_id: &str) -> brokkr_core::EventEnvelope {
    NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "eff-mix",
            "attempt_id": "att-mix",
            "waits": [{
                "provider": "anthropic",
                "route": "expired",
                "until": "2026-11-28T11:00:00Z",
                "words": "expired wait",
                "seconds": 60,
                "rounds": 1
            }, {
                "provider": "openai",
                "route": "active",
                "until": "2026-11-28T13:00:00Z",
                "words": "active wait",
                "seconds": 60,
                "rounds": 2
            }]
        }),
        causation_id: None,
        attempt_id: Some("att-mix"),
        ts: "2026-11-28T10:00:00Z",
    }
    .seal(run_id, 1, event_id.into(), ZERO_HASH)
}

#[test]
fn negative_projected_head_seq_never_blocks_fs_reads_and_doctor_flags_divergence_queue_and_clock() {
    let tmp = tempfile::tempdir().unwrap();
    let (split, paths, log) = open_split_dir(tmp.path(), "split");
    let ev1 = started_and_completed_events_at(
        "run-ok-1",
        "feat-1",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    let ev2 = started_and_completed_events_at(
        "run-ok-2",
        "feat-2",
        "2026-11-28T10:10:00Z",
        "2026-11-28T10:15:00Z",
    );
    log.import_run_stream("run-ok-1", &sample_manifest("feat-1"), &ev1)
        .unwrap();
    log.import_run_stream("run-ok-2", &sample_manifest("feat-2"), &ev2)
        .unwrap();
    let rebuild = || {
        SqliteProjectionStore::open(&paths.index)
            .unwrap()
            .rebuild_from(&log)
            .unwrap();
    };
    rebuild();

    // Negative projected head_seq in FS index.db does NOT block inspect of healthy run.
    let idx_conn = rusqlite::Connection::open(&paths.index).unwrap();
    idx_conn
        .execute(
            "UPDATE projected_runs SET head_seq = -1 WHERE run_id = 'run-ok-1'",
            [],
        )
        .unwrap();
    let (_, insp_id, _, _) =
        inspect_load(PortTarget::Fs(&split), "run-ok-2", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(insp_id, "run-ok-2");
    let mut neg_doc = Report::empty();
    report_doctor_at(
        &mut neg_doc,
        DoctorTarget::Fs(&split),
        "2026-11-28T12:00:00Z",
    );
    assert!(!neg_doc.healthy);
    assert!(neg_doc.render().contains("MISSING  projection index:"));

    // Ahead-of-log head_seq, altered same-head feature, and missing projected event -> divergence.
    for sql in [
        "UPDATE projected_runs SET head_seq = 9 WHERE run_id = 'run-ok-1'",
        "UPDATE projected_runs SET feature = 'altered' WHERE run_id = 'run-ok-1'",
        "DELETE FROM projected_events WHERE run_id = 'run-ok-1' AND seq = 2",
    ] {
        rebuild();
        idx_conn.execute(sql, []).unwrap();
        let mut doc = Report::empty();
        report_doctor_at(&mut doc, DoctorTarget::Fs(&split), "2026-11-28T12:00:00Z");
        assert!(
            !doc.healthy,
            "expected divergence for `{sql}`:\n{}",
            doc.render()
        );
        assert!(
            doc.render()
                .contains("projection divergence (0 orphan, 1 divergent"),
            "unexpected report for `{sql}`:\n{}",
            doc.render()
        );
    }

    assert_fs_doctor_queue_and_cooldown_clock(&split, &paths, &log);
}

fn assert_fs_doctor_queue_and_cooldown_clock(
    split: &std::path::Path,
    paths: &FsStorePaths,
    log: &FsEventLog,
) {
    SqliteProjectionStore::open(&paths.index)
        .unwrap()
        .rebuild_from(log)
        .unwrap();
    {
        let coord = SqliteCoordinationStore::open(&paths.queue).unwrap();
        coord
            .enqueue(
                &brokkr_store::NewEntry {
                    payload: r#"{"k":"v"}"#,
                    priority: 0,
                    waits: &[],
                },
                "2026-11-28T10:00:00Z",
            )
            .unwrap();
        coord
            .apply_cooldowns(
                "run-ok-1",
                &[sample_mixed_cooldown_event("run-ok-1", "ev-fs-cd")],
            )
            .unwrap();
    }
    let mut fs_cd_doc = Report::empty();
    report_doctor_at(
        &mut fs_cd_doc,
        DoctorTarget::Fs(split),
        "2026-11-28T12:00:00Z",
    );
    assert!(fs_cd_doc.healthy);
    assert!(
        fs_cd_doc
            .render()
            .contains("opens (read-only verified, 1 queued, 1 active cooldowns)"),
        "expected only 1 active cooldown, got:\n{}",
        fs_cd_doc.render()
    );

    rusqlite::Connection::open(&paths.queue)
        .unwrap()
        .execute("UPDATE queue_entries SET state = 'bogus-state'", [])
        .unwrap();
    let mut bad_q_doc = Report::empty();
    report_doctor_at(
        &mut bad_q_doc,
        DoctorTarget::Fs(split),
        "2026-11-28T12:00:00Z",
    );
    assert!(!bad_q_doc.healthy);
    assert!(bad_q_doc.render().contains("MISSING  coordination queue:"));

    // Wrong storage type in disposable index.db falls back cleanly to FsEventLog for fleet + inspect.
    rusqlite::Connection::open(&paths.index)
        .unwrap()
        .execute(
            "UPDATE projected_runs SET head_seq = 'wrong-type', feature = X'deadbeef'",
            [],
        )
        .unwrap();
    let _ = std::fs::remove_file(&paths.queue);
    let fleet_val = json_runs(PortTarget::Fs(split), None).unwrap();
    assert_eq!(fleet_val["count"], 2);
    let (_, exact_id, _, _) =
        inspect_load(PortTarget::Fs(split), "run-ok-1", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(exact_id, "run-ok-1");
    let (_, latest_id, _, _) =
        inspect_load(PortTarget::Fs(split), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(latest_id, "run-ok-2");

    // Corrupt non-SQLite disposable index.db also falls back cleanly to FsEventLog.
    std::fs::write(&paths.index, b"not-sqlite").unwrap();
    let (_, fallback_id, _, _) =
        inspect_load(PortTarget::Fs(split), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(fallback_id, "run-ok-2");

    // Symlinked sidecar on index.db is still refused as a security boundary.
    let wal_link = paths.index.with_file_name("index.db-wal");
    let _ = std::fs::remove_file(&wal_link);
    std::os::unix::fs::symlink(paths.root.join("elsewhere-wal"), &wal_link).unwrap();
    let sym_err = json_runs(PortTarget::Fs(split), None)
        .expect_err("symlinked index.db-wal must still be refused");
    assert!(matches!(
        sym_err.downcast_ref::<PortReadError>(),
        Some(PortReadError::Store(StoreError::SymlinkRefused(_)))
    ));
    let _ = std::fs::remove_file(&wal_link);
}

#[test]
fn pg_negative_head_seq_never_blocks_reads_and_doctor_catches_missing_events_and_expired_cooldowns()
{
    let ev1 = started_and_completed_events_at(
        "run-ok-1",
        "feat-1",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    let ev2 = started_and_completed_events_at(
        "run-ok-2",
        "feat-2",
        "2026-11-28T10:10:00Z",
        "2026-11-28T10:15:00Z",
    );
    let srv = MockPgServer::start();
    let pg_cfg = srv.config();
    {
        let writer = PgStore::connect(&pg_cfg).unwrap();
        writer
            .import_run_stream("run-ok-1", &sample_manifest("feat-1"), &ev1)
            .unwrap();
        writer
            .import_run_stream("run-ok-2", &sample_manifest("feat-2"), &ev2)
            .unwrap();
        writer.rebuild_from(&writer).unwrap();
    }
    srv.db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("run-ok-1")
        .unwrap()
        .3 = -1;
    let (_, pg_insp_id, _, _) = inspect_load(
        PortTarget::Postgres(&pg_cfg),
        "run-ok-2",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(pg_insp_id, "run-ok-2");
    let mut pg_neg_doc = Report::empty();
    report_doctor_at(
        &mut pg_neg_doc,
        DoctorTarget::Postgres(&pg_cfg),
        "2026-11-28T12:00:00Z",
    );
    assert!(!pg_neg_doc.healthy);
    assert_pg_doctor_complete_after_projection_error(&pg_neg_doc.render());

    // Missing projected event on PG -> divergence (unhealthy).
    PgStore::connect(&pg_cfg)
        .unwrap()
        .rebuild_from(&PgStore::connect(&pg_cfg).unwrap())
        .unwrap();
    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("run-ok-1".into(), 2));
    let mut pg_ev_doc = Report::empty();
    report_doctor_at(
        &mut pg_ev_doc,
        DoctorTarget::Postgres(&pg_cfg),
        "2026-11-28T12:00:00Z",
    );
    assert!(!pg_ev_doc.healthy);
    assert!(pg_ev_doc
        .render()
        .contains("projection divergence (0 orphan, 1 divergent"));

    // Expired vs active cooldowns on PG -> doctor excludes expired cooldowns at `now`.
    {
        let writer = PgStore::connect(&pg_cfg).unwrap();
        writer.rebuild_from(&writer).unwrap();
        writer
            .apply_cooldowns(
                "run-ok-1",
                &[sample_mixed_cooldown_event("run-ok-1", "ev-pg-cd")],
            )
            .unwrap();
    }
    let mut pg_cd_doc = Report::empty();
    report_doctor_at(
        &mut pg_cd_doc,
        DoctorTarget::Postgres(&pg_cfg),
        "2026-11-28T12:00:00Z",
    );
    assert!(pg_cd_doc.healthy);
    assert!(
        pg_cd_doc
            .render()
            .contains("opens (postgres, 0 queued, 1 active cooldowns)"),
        "expected only 1 active cooldown at now, got:\n{}",
        pg_cd_doc.render()
    );
}

#[test]
fn fs_doctor_handles_concurrent_log_advancement_without_false_divergence() {
    let tmp = tempfile::tempdir().unwrap();
    let (_split, paths, log) = open_split_dir(tmp.path(), "split");
    let m = sample_manifest("concurrent-feat");
    let evs = started_and_completed_events_at(
        "run-conc",
        "concurrent-feat",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    log.import_run_stream("run-conc", &m, std::slice::from_ref(&evs[0]))
        .unwrap();
    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.rebuild_from(&log).unwrap();
    }

    // Simulate concurrent writer committing seq 2 to FsEventLog and index.db
    // between doctor's initial log read and its index snapshot read.
    let mut advanced = false;
    let mut report = Report::empty();
    let fs_label = format!("fs:{}", paths.root.display());
    report_fs_log_and_index_with(
        &mut report,
        &fs_label,
        &paths.index,
        &mut || read_verified_log(&log),
        &mut || {
            if !advanced {
                advanced = true;
                log.append_envelopes(
                    "run-conc",
                    (1, &evs[0].event_hash),
                    std::slice::from_ref(&evs[1]),
                )
                .unwrap();
                let idx = SqliteProjectionStore::open(&paths.index).unwrap();
                idx.apply_envelopes("run-conc", Some(&m), &evs).unwrap();
            }
            SqliteProjectionStore::read_projection_snapshot_read_only(&paths.index).map(Some)
        },
    );
    assert!(
        report.healthy,
        "concurrent advancement must not report divergence:
{}",
        report.render()
    );
    let rendered = report.render();
    assert!(
        rendered.contains("split event log, 1 runs, 2 events"),
        "{rendered}"
    );
    assert!(!rendered.contains("projection divergence"), "{rendered}");
    assert!(!rendered.contains("projection out of date"), "{rendered}");

    // If re-read fails after detecting divergence, report logs database error cleanly.
    let mut calls = 0usize;
    let mut err_report = Report::empty();
    let mut forged_snap =
        SqliteProjectionStore::read_projection_snapshot_read_only(&paths.index).unwrap();
    forged_snap.0[0].1.head_seq = 99;
    report_fs_log_and_index_with(
        &mut err_report,
        &fs_label,
        &paths.index,
        &mut || {
            calls += 1;
            if calls == 1 {
                read_verified_log(&log)
            } else {
                Err(StoreError::RunNotFound("vanished".into()))
            }
        },
        &mut || Ok(Some(forged_snap.clone())),
    );
    assert!(!err_report.healthy);
    assert!(err_report.render().contains("MISSING  database:"));

    // Concurrent new run creation (initially appears as orphan_runs > 0 in index.db) re-checks cleanly.
    let ev_new = started_and_completed_events_at(
        "run-conc-2",
        "concurrent-feat-2",
        "2026-11-28T10:10:00Z",
        "2026-11-28T10:12:00Z",
    );
    let m2 = sample_manifest("concurrent-feat-2");
    let mut created_new = false;
    let mut orphan_report = Report::empty();
    report_fs_log_and_index_with(
        &mut orphan_report,
        &fs_label,
        &paths.index,
        &mut || read_verified_log(&log),
        &mut || {
            if !created_new {
                created_new = true;
                log.import_run_stream("run-conc-2", &m2, &ev_new).unwrap();
                let idx = SqliteProjectionStore::open(&paths.index).unwrap();
                idx.apply_envelopes("run-conc-2", Some(&m2), &ev_new)
                    .unwrap();
            }
            SqliteProjectionStore::read_projection_snapshot_read_only(&paths.index).map(Some)
        },
    );
    assert!(orphan_report.healthy, "{}", orphan_report.render());
}

#[test]
fn exact_inspect_and_single_run_bypass_locked_and_unrelated_streams() {
    let tmp = tempfile::tempdir().unwrap();
    let (split, paths, log) = open_split_dir(tmp.path(), "split");
    let ev_good = started_and_completed_events_at(
        "run-good-1",
        "good-feat",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    let ev_locked = started_and_completed_events_at(
        "run-locked-2",
        "locked-feat",
        "2026-11-28T10:10:00Z",
        "2026-11-28T10:15:00Z",
    );
    log.import_run_stream("run-good-1", &sample_manifest("good-feat"), &ev_good)
        .unwrap();
    log.import_run_stream("run-locked-2", &sample_manifest("locked-feat"), &ev_locked)
        .unwrap();

    // Hold an exclusive lock on the unrelated run's `.lock` file.
    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(paths.runs.join("run-locked-2/.lock"))
        .unwrap();
    lock_file.lock().unwrap();

    // Exact inspect, unique prefix inspect, and `--run <exact>` must all succeed without blocking.
    let (_, exact_id, _, _) =
        inspect_load(PortTarget::Fs(&split), "run-good-1", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(exact_id, "run-good-1");

    let (_, prefix_id, _, _) =
        inspect_load(PortTarget::Fs(&split), "run-go", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!(prefix_id, "run-good-1");

    let single_val = json_runs(PortTarget::Fs(&split), Some("run-good-1")).unwrap();
    assert_eq!(single_val["runs"][0]["run_id"], "run-good-1");

    // Empty and unsafe path selectors still refuse cleanly via selector rules without touching locks.
    let blank_err = inspect_load(PortTarget::Fs(&split), "", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert_eq!(refusal_kind(&blank_err), Some(Refusal::Blank));
    let unsafe_err = inspect_load(PortTarget::Fs(&split), "../bad", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert_eq!(refusal_kind(&unsafe_err), Some(Refusal::Missing));
    drop(lock_file);
}

#[test]
fn pg_exact_inspect_reads_only_target_stream_and_propagates_io_errors() {
    // PostgreSQL exact inspect must NOT scan all run IDs or read unrelated streams.
    let srv = MockPgServer::start();
    let pg_cfg = srv.config();
    {
        let writer = PgStore::connect(&pg_cfg).unwrap();
        for (id, feat, start, end) in [
            (
                "run-good-1",
                "good-feat",
                "2026-11-28T10:00:00Z",
                "2026-11-28T10:05:00Z",
            ),
            (
                "run-locked-2",
                "locked-feat",
                "2026-11-28T10:10:00Z",
                "2026-11-28T10:15:00Z",
            ),
        ] {
            let evs = started_and_completed_events_at(id, feat, start, end);
            writer
                .import_run_stream(id, &sample_manifest(feat), &evs)
                .unwrap();
        }
    }
    srv.db.lock().unwrap().queries.clear();
    let (_, pg_exact, _, _) = inspect_load(
        PortTarget::Postgres(&pg_cfg),
        "run-good-1",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(pg_exact, "run-good-1");
    let queries = srv.db.lock().unwrap().queries.clone();
    assert!(
        !queries
            .iter()
            .any(|q| q == "SELECT run_id FROM brokkr_runs ORDER BY run_id ASC"),
        "exact PG inspect should not list all runs: {queries:?}"
    );
    let event_reads = queries
        .iter()
        .filter(|q| q.starts_with("SELECT seq, event_hash, envelope_json FROM brokkr_events"))
        .count();
    assert_eq!(
        event_reads, 1,
        "exact PG inspect must read only 1 stream: {queries:?}"
    );

    // PG prefix inspect uses list_run_ids(), and PG backend errors propagate from both exact and prefix lookups.
    let (_, pg_pref, _, _) = inspect_load(
        PortTarget::Postgres(&pg_cfg),
        "run-good",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!(pg_pref, "run-good-1");

    srv.db.lock().unwrap().on_query = Some((
        "SELECT manifest_json FROM brokkr_runs WHERE run_id = $1".into(),
        Arc::new(|db| {
            db.force_next_error = Some(("08006".into(), "exact lookup io fail".into()));
        }),
    ));
    let exact_io_err = inspect_load(
        PortTarget::Postgres(&pg_cfg),
        "run-good-1",
        "2026-11-28T12:00:00Z",
    )
    .err()
    .unwrap();
    assert!(matches!(
        exact_io_err.downcast_ref::<PortReadError>(),
        Some(PortReadError::PostgresStore {
            source: StoreError::Io(_),
            ..
        })
    ));

    srv.db.lock().unwrap().on_query = Some((
        "SELECT manifest_json FROM brokkr_runs WHERE run_id = $1".into(),
        Arc::new(|db| {
            db.force_next_error = Some(("08006".into(), "list ids io fail".into()));
        }),
    ));
    let prefix_io_err = inspect_load(
        PortTarget::Postgres(&pg_cfg),
        "run-good",
        "2026-11-28T12:00:00Z",
    )
    .err()
    .unwrap();
    assert!(matches!(
        prefix_io_err.downcast_ref::<PortReadError>(),
        Some(PortReadError::PostgresStore {
            source: StoreError::Io(_),
            ..
        })
    ));
}

#[test]
fn fs_equal_list_order_and_absent_list_order_are_invariant_across_reindex() {
    let tmp = tempfile::tempdir().unwrap();
    let ts = "2026-11-28T10:00:00Z";
    // Equal recorded list_order = Some(0) with live index inserted in [run-z, run-a] order.
    let (split, paths, log) = open_split_dir(tmp.path(), "equal-ord");
    let idx = SqliteProjectionStore::open(&paths.index).unwrap();
    for (id, feat) in [("run-z", "feat-z"), ("run-a", "feat-a")] {
        let m = sample_manifest(feat);
        let evs = started_and_completed_events_at(id, feat, ts, ts);
        let meta = RunMetadata {
            feature: feat.into(),
            created_at: ts.into(),
            list_order: Some(0),
        };
        log.create_run_with_metadata(id, &m, &meta).unwrap();
        log.append_envelopes(id, (0, ZERO_HASH), &evs).unwrap();
        idx.apply_envelopes(id, Some(&m), &evs).unwrap();
    }
    drop(idx);
    let (_, before, _, _) =
        inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z").unwrap();
    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.rebuild_from(&log).unwrap();
    }
    let (_, after, _, _) =
        inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z").unwrap();
    assert_eq!((before.as_str(), after.as_str()), ("run-z", "run-z"));
}

#[test]
fn latest_never_skips_unreadable_newest_run_with_or_without_index() {
    let tmp = tempfile::tempdir().unwrap();
    let (split, paths, log) = open_split_dir(tmp.path(), "latest-corrupt");
    let ev_old = started_and_completed_events_at(
        "run-old",
        "older-feat",
        "2026-11-28T08:30:00Z",
        "2026-11-28T08:35:00Z",
    );
    let ev_new = started_and_completed_events_at(
        "run-new",
        "newest-feat",
        "2026-11-28T11:30:00Z",
        "2026-11-28T11:35:00Z",
    );
    log.import_run_stream("run-old", &sample_manifest("older-feat"), &ev_old)
        .unwrap();
    log.import_run_stream("run-new", &sample_manifest("newest-feat"), &ev_new)
        .unwrap();
    {
        let idx = SqliteProjectionStore::open(&paths.index).unwrap();
        idx.rebuild_from(&log).unwrap();
    }

    // First corrupt only events while manifest + run_meta.json still carry non-empty feature/created_at.
    std::fs::write(
        paths.runs.join("run-new/run_meta.json"),
        serde_json::to_vec(&RunMetadata {
            feature: "newest-feat".into(),
            created_at: "2026-11-28T11:30:00Z".into(),
            list_order: Some(1),
        })
        .unwrap(),
    )
    .unwrap();
    std::fs::write(paths.runs.join("run-new/events.ndjson"), b"not-json\n").unwrap();
    let meta_fleet = json_runs(PortTarget::Fs(&split), None).unwrap();
    let meta_row = meta_fleet["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run_id"] == "run-new")
        .unwrap();
    assert_eq!(meta_row["feature"], "newest-feat");
    assert_eq!(meta_row["quarantine"], "does_not_load");

    // Now remove run_meta.json and corrupt manifest too so only index.db holds the timestamp + feature.
    std::fs::remove_file(paths.runs.join("run-new/run_meta.json")).unwrap();
    std::fs::write(paths.runs.join("run-new/manifest.json"), b"{bad").unwrap();

    // 1. With index.db present, indexed timestamp + feature are preserved -> `latest` refuses on run-new.
    let err_indexed = inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert!(
        matches!(
            err_indexed.downcast_ref::<PortReadError>(),
            Some(PortReadError::Store(StoreError::Damaged { .. }))
        ),
        "expected latest to fail on corrupt newest run, got: {err_indexed}"
    );
    let fleet_val = json_runs(PortTarget::Fs(&split), None).unwrap();
    let new_row = fleet_val["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run_id"] == "run-new")
        .unwrap();
    assert_eq!(new_row["feature"], "newest-feat");
    assert_eq!(new_row["quarantine"], "does_not_load");

    // 2. Without index.db, run-new has no timestamp anywhere -> `latest` refuses instead of returning run-old!
    std::fs::remove_file(&paths.index).unwrap();
    let err_no_idx = inspect_load(PortTarget::Fs(&split), "latest", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert!(
        matches!(
            err_no_idx.downcast_ref::<PortReadError>(),
            Some(PortReadError::UnreadableLatestCandidate { run_id, .. }) if run_id == "run-new"
        ),
        "expected UnreadableLatestCandidate for run-new, got: {err_no_idx}"
    );
}

#[test]
fn pg_list_propagates_backend_io_error_instead_of_quarantining() {
    // Without the table of kept rows, the runs' ids are listed first.
    assert_list_fails_after(
        "SELECT run_id FROM brokkr_runs ORDER BY run_id ASC",
        |srv| {
            let table = "brokkr_kept_runs".to_string();
            srv.db.lock().unwrap().omit_tables.insert(table);
        },
    );
    assert_list_fails_after("SELECT r.run_id, k.kept_json FROM brokkr_runs r", |_| {});
    // The kept rows' own listing fails too, after the look for their table.
    assert_list_fails_after("SELECT column_name", |_| {});
}

/// The listing of one run whose store `prepare` made ready, the query after
/// `listed` failing at the backend.
fn assert_list_fails_after(listed: &str, prepare: impl Fn(&MockPgServer)) {
    let srv = MockPgServer::start();
    let pg_cfg = srv.config();
    let ev = started_and_completed_events_at(
        "run-pg-1",
        "feat-1",
        "2026-11-28T10:00:00Z",
        "2026-11-28T10:05:00Z",
    );
    let store = PgStore::connect(&pg_cfg).unwrap();
    store
        .import_run_stream("run-pg-1", &sample_manifest("feat-1"), &ev)
        .unwrap();

    prepare(&srv);
    srv.db.lock().unwrap().queries.clear();
    json_runs(PortTarget::Postgres(&pg_cfg), None).unwrap();
    let asked = srv.db.lock().unwrap().queries.clone();
    let listing = asked.into_iter().find(|query| query.starts_with(listed));

    // Let the listing succeed, then fail the very next per-run query with a PG backend error.
    srv.db.lock().unwrap().on_query = Some((
        listing.expect("the runs are listed so"),
        Arc::new(|db| {
            db.force_next_error = Some(("08006".into(), "connection failure".into()));
        }),
    ));
    let mut out = Vec::new();
    let err = runs_on_pg(
        store,
        &pg_cfg,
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
    .expect_err("PG backend/transport error must fail command, never quarantine");
    assert!(
        matches!(
            err.downcast_ref::<PortReadError>(),
            Some(PortReadError::PostgresStore {
                source: StoreError::Io(_),
                ..
            })
        ),
        "expected PostgresStore(Io), got: {err}"
    );
}

fn assert_pg_doctor_complete_after_projection_error(rendered: &str) {
    assert!(
        rendered.contains("ok       database:")
            && rendered.contains("opens (postgres, 2 runs, 4 events)"),
        "expected verified log health despite projection header error, got:\n{rendered}"
    );
    assert!(
        rendered.contains("MISSING  summary:")
            && rendered.contains("brokkr journal reindex --store "),
        "expected projection error with reindex hint, got:\n{rendered}"
    );
    assert!(
        rendered.contains("ok       coordination queue:")
            && rendered.contains("opens (postgres, 0 queued, 0 active cooldowns)"),
        "expected coordination probe to still run after projection error, got:\n{rendered}"
    );
}

/// A PostgreSQL journal of a run that shipped, one that still runs, one that
/// parked and one whose events do not read.
fn four_endings() -> (MockPgServer, PgStore) {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let end = |tag: &str| format!("2026-11-28T10:{tag}:00Z");
    for (tag, minute) in [
        ("shipped", "05"),
        ("running", "06"),
        ("parked", "07"),
        ("torn", "08"),
    ] {
        let (run, feature) = (format!("run-{tag}"), format!("feat-{tag}\nand more of it"));
        let mut events = started_and_completed_events_at(&run, &feature, TIED_TS, &end(minute));
        match tag {
            "running" => events.truncate(1),
            "parked" => {
                let parked = NewEvent {
                    event_type: EventType::RunParked,
                    payload: json!({ "reason": "the operator decides" }),
                    causation_id: None,
                    attempt_id: None,
                    ts: &end(minute),
                };
                let first = events[0].event_hash.clone();
                events[1] = parked.seal(&run, 2, "ev-parked".into(), &first);
            }
            _ => {}
        }
        store
            .import_run_stream(&run, &sample_manifest(&feature), &events)
            .unwrap();
    }
    let mut db = srv.db.lock().unwrap();
    let torn = db.events.get_mut(&("run-torn".into(), 2)).unwrap();
    torn.1 = "not its hash".into();
    drop(db);
    (srv, store)
}

/// What `runs list` prints over `srv` for each ask a kept row can answer
/// otherwise than the run's events: all, a page
/// and a filter, each as JSON and as the frame.
fn every_listing(srv: &MockPgServer) -> Vec<String> {
    let mut printed = Vec::new();
    let config = srv.config();
    let shipped = Filter {
        ending: Some(brokkr_core::ending::Ending::Shipped),
        ..Filter::default()
    };
    for (limit, filter) in [
        (None, Filter::default()),
        (Some(2), Filter::default()),
        (Some(1), shipped),
    ] {
        for json in [true, false] {
            let mut out = Vec::new();
            let ask = PortRunsAsk {
                json,
                limit,
                after: None,
                run: None,
                filter,
                now: "2026-11-28T12:00:00Z",
            };
            let target = PortTarget::Postgres(&config);
            super::read::runs(target, ask, &Style::plain(120), &mut out).unwrap();
            printed.push(String::from_utf8(out).unwrap());
        }
    }
    printed
}

#[test]
fn a_listing_from_kept_rows_prints_what_the_runs_events_print() {
    let (srv, store) = four_endings();
    let table = "brokkr_kept_runs".to_string();
    srv.db.lock().unwrap().omit_tables.insert(table.clone());
    let from_events = every_listing(&srv);
    srv.db.lock().unwrap().omit_tables.remove(&table);

    assert_eq!(every_listing(&srv), from_events, "no row is kept yet");
    let caught = brokkr_store::ports::catch_up_runs(&store, &store, &|| false).unwrap();
    assert_eq!(caught, 3, "the torn run keeps none");
    srv.db.lock().unwrap().queries.clear();
    assert_eq!(every_listing(&srv), from_events, "each row is kept");
    let queries = srv.db.lock().unwrap().queries.clone();
    assert!(
        !queries
            .iter()
            .any(|q| q.contains("INSERT") || q.contains("CREATE")),
        "a listing writes nothing: {queries:?}"
    );

    // The rows go while a page is read: each run is read from its events.
    let gone = table.clone();
    let brief = |q: &&String| q.starts_with("SELECT r.run_id, k.row_json");
    let listing = queries.iter().find(brief).unwrap().clone();
    srv.db.lock().unwrap().on_query = Some((
        listing,
        Arc::new(move |db| {
            db.omit_tables.insert(gone.clone());
        }),
    ));
    assert_eq!(every_listing(&srv), from_events, "the rows went");
    assert!(srv.db.lock().unwrap().omit_tables.contains(&table));
}

#[test]
fn runs_verb_returns_early_for_fs_store_target() {
    let dir = tempfile::tempdir().unwrap();
    let split = dir.path().join("split-runs");
    let paths = FsStorePaths::of(&split);
    let _log = FsEventLog::open(&paths.runs).unwrap();
    let code = crate::verbs::readouts::runs(
        dir.path(),
        crate::cli_args::RunsArgs {
            read: crate::cli_args::ReadViewArgs {
                journal: crate::cli_args::JournalArgs {
                    realms: None,
                    db: None,
                },
                store: Some(format!("fs:{}", split.display())),
                secrets_file: None,
                json: true,
            },
            limit: None,
            after: None,
            run: None,
            ending: None,
            needs_operator: false,
            hide_settled: false,
        },
    )
    .unwrap();
    assert_eq!(code, std::process::ExitCode::SUCCESS);
}
