//! Parity, ordering, divergence, queue-decoding, and clock tests for read-only
//! port read surfaces (`fs:<dir>` and `postgres://...`).

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    CoordinationStore, EventLog, FsEventLog, NewEvent, ProjectionStore, RunMetadata,
    SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store_pg::test_support::{sample_manifest, MockPgServer};
use brokkr_store_pg::PgStore;
use serde_json::json;

use super::read::{inspect_load, report_doctor_at, PortTarget};
use super::read_tests::started_and_completed_events_at;
use crate::doctor::Report;
use crate::store_target::FsStorePaths;

#[test]
fn fs_partial_stale_and_mixed_list_order_keep_identical_latest_before_and_after_reindex() {
    let tmp = tempfile::tempdir().unwrap();
    let ts = "2026-11-28T10:00:00Z";
    let ev_z = started_and_completed_events_at("run-z", "feat-z", ts, ts);
    let ev_a = started_and_completed_events_at("run-a", "feat-a", ts, ts);
    let m_z = sample_manifest("feat-z");
    let m_a = sample_manifest("feat-a");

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
                    created_at: ts.into(),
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
    let pn_paths = FsStorePaths::of(&split_partial_none);
    let pn_log = FsEventLog::open(&pn_paths.runs).unwrap();
    pn_log.import_run_stream("run-z", &m_z, &ev_z).unwrap();
    pn_log.import_run_stream("run-a", &m_a, &ev_a).unwrap();
    {
        let idx = SqliteProjectionStore::open(&pn_paths.index).unwrap();
        idx.apply_envelopes("run-a", Some(&m_a), &ev_a).unwrap();
    }
    let (_, pn_before, _, _) = inspect_load(
        PortTarget::Fs(&split_partial_none),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    {
        let idx = SqliteProjectionStore::open(&pn_paths.index).unwrap();
        idx.rebuild_from(&pn_log).unwrap();
    }
    let (_, pn_after, _, _) = inspect_load(
        PortTarget::Fs(&split_partial_none),
        "latest",
        "2026-11-28T12:00:00Z",
    )
    .unwrap();
    assert_eq!((pn_before.as_str(), pn_after.as_str()), ("run-z", "run-z"));
}

#[test]
fn fs_stale_timestamp_and_mixed_list_order_keep_identical_latest_after_reindex() {
    let tmp = tempfile::tempdir().unwrap();
    let ts = "2026-11-28T10:00:00Z";
    let ev_z = started_and_completed_events_at("run-z", "feat-z", ts, ts);
    let ev_a = started_and_completed_events_at("run-a", "feat-a", ts, ts);
    let m_z = sample_manifest("feat-z");
    let m_a = sample_manifest("feat-a");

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
                created_at: ts.into(),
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
    let split = tmp.path().join("split");
    let paths = FsStorePaths::of(&split);
    let log = FsEventLog::open(&paths.runs).unwrap();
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
    report_doctor_at(&mut neg_doc, PortTarget::Fs(&split), "2026-11-28T12:00:00Z");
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
        report_doctor_at(&mut doc, PortTarget::Fs(&split), "2026-11-28T12:00:00Z");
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
        PortTarget::Fs(split),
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
        PortTarget::Fs(split),
        "2026-11-28T12:00:00Z",
    );
    assert!(!bad_q_doc.healthy);
    assert!(bad_q_doc.render().contains("MISSING  coordination queue:"));

    // Non-divergent corrupt index.db still fails read surfaces cleanly.
    std::fs::write(&paths.index, b"not-sqlite").unwrap();
    let err = inspect_load(PortTarget::Fs(split), "run-ok-1", "2026-11-28T12:00:00Z")
        .err()
        .unwrap();
    assert!(matches!(
        err.downcast_ref::<super::read::PortReadError>(),
        Some(super::read::PortReadError::Store(
            brokkr_store::StoreError::Damaged {
                damage: brokkr_store::Damage::NotADatabase,
                ..
            }
        ))
    ));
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
        PortTarget::Postgres(&pg_cfg),
        "2026-11-28T12:00:00Z",
    );
    assert!(!pg_neg_doc.healthy);
    assert!(pg_neg_doc.render().contains("MISSING  summary:"));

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
        PortTarget::Postgres(&pg_cfg),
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
        PortTarget::Postgres(&pg_cfg),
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
