//! Security-hold and review-residual regression tests for bounded head gap
//! detection, first `run/started` version resolution, bounded per-attempt
//! checkpoint lookup with NULL-safe payload reads, multi-run carried caching,
//! and split-projection catch-up (`#1515`).

use super::*;
use crate::ports::{SqliteCoordinationStore, SqliteProjectionStore};
use crate::SeatRecordVersion;

#[test]
fn sqlite_head_and_append_refuse_missing_interior_row_and_broken_head_link() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("gap-detect.db");
    let store = Store::open(&path).unwrap();
    let ports = SqlitePorts::new(&store);
    let journal = sqlite_journal(&store);
    journal
        .create_run("gap-1", &sample_manifest("gap-detect"))
        .unwrap();
    let e1 = journal
        .append_event(
            "gap-1",
            plain_event(
                EventType::RunStarted,
                started_payload("gap-detect"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "gap-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "plan"}),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    let e3 = journal
        .append_event(
            "gap-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                "2026-11-25T10:00:02Z",
            ),
        )
        .unwrap();

    let e4 = journal
        .append_event(
            "gap-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T10:00:03Z",
            ),
        )
        .unwrap();

    // Delete interior row seq 2 while seq 3 and seq 4 stay intact at head -> row_count catches gap.
    exec_raw_sql(
        &path,
        "DROP TRIGGER events_append_only_delete;
         DELETE FROM events WHERE run_id = 'gap-1' AND seq = 2;",
    );
    assert!(matches!(
        ports.head("gap-1"),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 4,
            expected: 3
        }))
    ));
    assert!(matches!(
        journal.append_if_head(
            "gap-1",
            (4, &e4.event_hash),
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "review"}),
                None,
                "2026-11-25T10:00:04Z",
            )
        ),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 4,
            expected: 3
        }))
    ));

    assert_verify_stored_head_edge_arms(&e1, &e3);
}

fn assert_verify_stored_head_edge_arms(e1: &EventEnvelope, e3: &EventEnvelope) {
    assert!(matches!(
        super::super::verify_stored_head("gap-1", 1, &[]),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 0,
            expected: 1
        }))
    ));
    fn head_row(env: &EventEnvelope) -> super::super::StoredHeadRow<'_> {
        super::super::StoredHeadRow {
            sql_seq: env.seq as i64,
            sql_hash: &env.event_hash,
            envelope: env,
        }
    }
    assert!(matches!(
        super::super::verify_stored_head("gap-1", 3, &[head_row(e3)]),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 3,
            expected: 2
        }))
    ));
    assert!(matches!(
        super::super::verify_stored_head("gap-1", 3, &[head_row(e3), head_row(e1)]),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 3,
            expected: 2
        }))
    ));
    let before = super::super::StoredHeadRow {
        sql_seq: 0,
        sql_hash: &e1.event_hash,
        envelope: e1,
    };
    assert!(matches!(
        super::super::verify_stored_head("gap-1", 1, &[before]),
        Err(StoreError::RowBeforeChain { ref run_id, seq: 0 }) if run_id == "gap-1"
    ));
    let mut bad_ver = e1.clone();
    bad_ver.event_schema_version = 99;
    bad_ver.event_hash = bad_ver.compute_hash();
    assert!(matches!(
        super::super::verify_stored_head("gap-1", 1, &[head_row(&bad_ver)]),
        Err(StoreError::Chain(ChainError::BadSchemaVersion {
            seq: 1,
            found: 99
        }))
    ));
    let bad_genesis = sealed_event(
        "gap-1",
        1,
        EventType::RunStarted,
        started_payload("gap-detect"),
        "not-zero-hash",
        "2026-11-25T10:00:00Z",
    );
    assert!(matches!(
        super::super::verify_stored_head("gap-1", 1, &[head_row(&bad_genesis)]),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 1,
            prev_seq: 0
        }))
    ));
}

#[test]
fn sqlite_head_and_append_refuse_broken_head_previous_hash_link() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("broken-link.db");
    let store = Store::open(&path).unwrap();
    let ports = SqlitePorts::new(&store);
    let journal = sqlite_journal(&store);
    journal
        .create_run("broken-link", &sample_manifest("broken-link"))
        .unwrap();
    let b1 = journal
        .append_event(
            "broken-link",
            plain_event(
                EventType::RunStarted,
                started_payload("broken-link"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "broken-link",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "plan"}),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "broken-link",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                "2026-11-25T10:00:02Z",
            ),
        )
        .unwrap();
    let bad_b3 = sealed_event(
        "broken-link",
        3,
        EventType::PhaseEntered,
        json!({"phase": "tampered"}),
        &b1.event_hash,
        "2026-11-25T10:00:02Z",
    );
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TRIGGER events_append_only_update;")
        .unwrap();
    conn.execute(
        "UPDATE events SET event_hash = ?1, envelope = ?2 WHERE run_id = 'broken-link' AND seq = 3",
        rusqlite::params![bad_b3.event_hash, serde_json::to_string(&bad_b3).unwrap()],
    )
    .unwrap();
    assert!(matches!(
        ports.head("broken-link"),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 3,
            prev_seq: 2
        }))
    ));
    assert!(matches!(
        journal.append_if_head(
            "broken-link",
            (3, &bad_b3.event_hash),
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T10:00:03Z",
            )
        ),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 3,
            prev_seq: 2
        }))
    ));
}

#[test]
fn first_run_started_rule_matches_export_across_two_run_started_events() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("two-starts.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let journal = sqlite_journal(&store);
    let mem = MemEventLog::default();
    let v8_manifest = json!({"engine": "0.18.0", "feature": "two-starts", "bundle_name": "self"});

    // Single batch: RunStarted({}) then RunStarted({engine: 0.18.0}) + v8 record -> refused under V1.
    ports.create_run("batch-two", &v8_manifest).unwrap();
    mem.create_run("batch-two", &v8_manifest).unwrap();
    let s1 = sealed_event(
        "batch-two",
        1,
        EventType::RunStarted,
        json!({"feature": "two-starts", "manifest": {}}),
        ZERO_HASH,
        "2026-11-25T10:00:00Z",
    );
    let s2 = sealed_event(
        "batch-two",
        2,
        EventType::RunStarted,
        json!({"feature": "two-starts", "manifest": {"engine": "0.18.0"}}),
        &s1.event_hash,
        "2026-11-25T10:00:01Z",
    );
    let s3 = sealed_event(
        "batch-two",
        3,
        EventType::EffectSucceeded,
        v8_only_succeeded_payload(),
        &s2.event_hash,
        "2026-11-25T10:00:02Z",
    );
    for err in [
        ports
            .append_envelopes(
                "batch-two",
                (0, ZERO_HASH),
                &[s1.clone(), s2.clone(), s3.clone()],
            )
            .unwrap_err(),
        mem.append_envelopes("batch-two", (0, ZERO_HASH), &[s1, s2, s3])
            .unwrap_err(),
    ] {
        assert!(matches!(
            err,
            StoreError::SeatRecord(ref e) if e.contract == SeatRecordVersion::V1.contract()
        ));
    }

    // Separate appends: seq 1 RunStarted({}), seq 2 RunStarted(0.18.0) -> still V1.
    journal.create_run("split-two", &v8_manifest).unwrap();
    for (payload, ts) in [
        (
            json!({"feature": "two-starts", "manifest": {}}),
            "2026-11-25T10:00:00Z",
        ),
        (
            json!({"feature": "two-starts", "manifest": {"engine": "0.18.0"}}),
            "2026-11-25T10:00:01Z",
        ),
    ] {
        journal
            .append_event(
                "split-two",
                plain_event(EventType::RunStarted, payload, None, ts),
            )
            .unwrap();
    }
    assert_v8_refused_under_v1(&journal, "split-two");

    assert_late_run_started_rules(&journal, &v8_manifest);
}

fn assert_late_run_started_rules(
    journal: &Journal<SqlitePorts<'_>, SqlitePorts<'_>, SqlitePorts<'_>>,
    v8_manifest: &Value,
) {
    // Non-RunStarted at seq 1, RunStarted({}) at seq 2, RunStarted(0.18.0) at seq 3 -> still V1.
    journal.create_run("late-two", v8_manifest).unwrap();
    journal
        .append_event(
            "late-two",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "pre"}),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "late-two",
            plain_event(
                EventType::RunStarted,
                json!({"feature": "two-starts", "manifest": {}}),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "late-two",
            plain_event(
                EventType::RunStarted,
                json!({"feature": "two-starts", "manifest": {"engine": "0.18.0"}}),
                None,
                "2026-11-25T10:00:02Z",
            ),
        )
        .unwrap();
    assert_v8_refused_under_v1(journal, "late-two");

    // Non-RunStarted at seq 1, RunStarted(0.18.0) at seq 2 -> admits v8 and exports cleanly.
    journal.create_run("late-v8", v8_manifest).unwrap();
    journal
        .append_event(
            "late-v8",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "pre"}),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    journal
        .append_event(
            "late-v8",
            plain_event(
                EventType::RunStarted,
                json!({"feature": "two-starts", "manifest": {"engine": "0.18.0"}}),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    journal
        .append_event("late-v8", v8_succeeded_event())
        .unwrap();
    assert!(journal.export_ndjson("late-v8").is_ok());

    // Run with no RunStarted at all resolves FirstStarted::None -> V1 refusal.
    journal.create_run("no-start", v8_manifest).unwrap();
    journal
        .append_event(
            "no-start",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "pre"}),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    assert_v8_refused_under_v1(journal, "no-start");
}

#[test]
fn sqlite_checkpoint_lookup_filters_by_attempt_and_ignores_null_payload() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("cp-filter.db")).unwrap();
    let journal = sqlite_journal(&store);
    let manifest = json!({"engine": "0.18.0", "feature": "cp-filter", "bundle_name": "self"});
    journal.create_run("cp-1", &manifest).unwrap();
    let e1 = journal
        .append_event(
            "cp-1",
            plain_event(
                EventType::RunStarted,
                json!({"feature": "cp-filter", "manifest": manifest}),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();

    // Unmarked checkpoint with NULL payload + marked checkpoint on unrelated attempt.
    let null_cp = sealed_event(
        "cp-1",
        2,
        EventType::EffectCheckpointed,
        Value::Null,
        &e1.event_hash,
        "2026-11-25T10:00:01Z",
    );
    let mut other_cp_payload = panel_member_checkpoint();
    other_cp_payload["attempt_id"] = json!("att-other");
    let other_cp = sealed_event(
        "cp-1",
        3,
        EventType::EffectCheckpointed,
        other_cp_payload,
        &null_cp.event_hash,
        "2026-11-25T10:00:02Z",
    );
    journal
        .event_log()
        .append_envelopes("cp-1", (1, &e1.event_hash), &[null_cp, other_cp])
        .unwrap();

    // att-target is unmarked (alpha was only marked on att-other) and fetches 0 unrelated rows.
    let mut target_fail = bad_settled_payload();
    target_fail["attempt_id"] = json!("att-target");
    let _ = super::super::sqlite_probes::take_checkpoint_rows_fetched();
    journal
        .append_event(
            "cp-1",
            plain_event(
                EventType::EffectFailed,
                target_fail.clone(),
                None,
                "2026-11-25T10:00:03Z",
            ),
        )
        .unwrap();
    assert_eq!(
        super::super::sqlite_probes::take_checkpoint_rows_fetched(),
        0
    );

    // Missing attempt_id hits empty attempt "" (including the NULL-payload checkpoint row) cleanly.
    let no_attempt_fail = json!({
        "effect_id": "eff-1",
        "reason": "no attempt",
        "settled_members": { "alpha": {"not_a_result": true} }
    });
    journal
        .append_event(
            "cp-1",
            plain_event(
                EventType::EffectFailed,
                no_attempt_fail,
                None,
                "2026-11-25T10:00:04Z",
            ),
        )
        .unwrap();

    assert_marked_target_refuses(&journal, target_fail);
}

fn assert_marked_target_refuses(
    journal: &Journal<SqlitePorts<'_>, SqlitePorts<'_>, SqlitePorts<'_>>,
    target_fail: Value,
) {
    // Unmarked object checkpoint on att-target is ignored cleanly by record_marked_checkpoint.
    journal
        .append_event(
            "cp-1",
            plain_event(
                EventType::EffectCheckpointed,
                json!({"effect_id": "eff-1", "attempt_id": "att-target", "checkpoint": {"step": "note"}}),
                None,
                "2026-11-25T10:00:04Z",
            ),
        )
        .unwrap();

    // Marking alpha on att-target refuses invalid settled_members for att-target.
    let mut target_cp = panel_member_checkpoint();
    target_cp["attempt_id"] = json!("att-target");
    journal
        .append_event(
            "cp-1",
            plain_event(
                EventType::EffectCheckpointed,
                target_cp,
                None,
                "2026-11-25T10:00:05Z",
            ),
        )
        .unwrap();
    let _ = super::super::sqlite_probes::take_checkpoint_rows_fetched();
    let err = journal
        .append_event(
            "cp-1",
            plain_event(
                EventType::EffectFailed,
                target_fail,
                None,
                "2026-11-25T10:00:06Z",
            ),
        )
        .unwrap_err();
    assert_eq!(
        super::super::sqlite_probes::take_checkpoint_rows_fetched(),
        2
    );
    assert!(matches!(
        err,
        StoreError::SeatRecord(ref e) if e.settled_member.as_deref().map(String::as_str) == Some("alpha")
    ));
}

#[test]
fn colocated_sqlite_multi_run_alternating_appends_stay_o1_and_cache_evicts() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("multi-run.db")).unwrap();
    let journal = sqlite_journal(&store);
    let runs = ["mr-1", "mr-2", "mr-3"];
    let mut heads = Vec::new();
    for id in runs {
        journal.create_run(id, &sample_manifest(id)).unwrap();
        let e1 = journal
            .append_event(
                id,
                plain_event(
                    EventType::RunStarted,
                    started_payload(id),
                    None,
                    "2026-11-25T10:00:00Z",
                ),
            )
            .unwrap();
        heads.push((e1.seq, e1.event_hash));
    }

    let _ = super::super::sqlite::take_full_local_loads();
    for round in 2..=15u64 {
        let ts = format!("2026-11-25T10:00:{round:02}Z");
        for (idx, id) in runs.iter().enumerate() {
            let ev = journal
                .append_if_head(
                    id,
                    (heads[idx].0, &heads[idx].1),
                    plain_event(
                        EventType::PhaseEntered,
                        json!({"phase": format!("r-{round}")}),
                        None,
                        &ts,
                    ),
                )
                .unwrap();
            heads[idx] = (ev.seq, ev.event_hash);
        }
    }
    assert_eq!(super::super::sqlite::take_full_local_loads(), 0);
    assert!(store.summary_disagreements().unwrap().is_empty());

    // Bounded LRU cache eviction check.
    let mut cache = super::super::sqlite_probes::CarriedCache::with_limit(2);
    let mk = |id: &str| crate::summary::Carried {
        account: brokkr_core::summary::Account::whole(
            id,
            &[started_event(id, id, "2026-11-25T10:00:00Z")],
        )
        .carried(),
        listed: None,
    };
    cache.insert("a".into(), mk("a"));
    cache.insert("b".into(), mk("b"));
    cache.insert("a".into(), mk("a"));
    cache.insert("c".into(), mk("c"));
    assert!(cache.get("a").is_some());
    assert!(cache.get("b").is_none());
    assert!(cache.get("c").is_some());
    cache.remove("a");
    assert!(cache.get("a").is_none());
    cache.clear();
    assert!(cache.get("c").is_none());
}

#[test]
fn split_projection_catches_up_lagging_suffix_and_repairs_interior_gap() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("log.db")).unwrap();
    let log = SqlitePorts::new(&store);
    let proj_path = dir.path().join("proj.db");
    let proj = SqliteProjectionStore::open(&proj_path).unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("coord.db")).unwrap();
    let failing = FailingProjectionStore::toggleable(&proj);
    let journal = Journal::new(&log, &failing, &coord).unwrap();
    let manifest = sample_manifest("catchup");
    journal.create_run("cu-1", &manifest).unwrap();

    // Unprojected run catch-up: fail seq 1 projection, then append seq 2 -> heals [1, 2].
    failing.set_fail(true);
    assert!(matches!(
        journal.append_event(
            "cu-1",
            plain_event(
                EventType::RunStarted,
                started_payload("catchup"),
                None,
                "2026-11-25T10:00:00Z"
            ),
        ),
        Err(StoreError::ProjectionLag { .. })
    ));
    failing.set_fail(false);
    assert_eq!(
        journal
            .append_event(
                "cu-1",
                plain_event(
                    EventType::PhaseEntered,
                    json!({"phase": "plan"}),
                    None,
                    "2026-11-25T10:00:01Z"
                ),
            )
            .unwrap()
            .seq,
        2
    );

    // Lagging suffix catch-up: fail seq 3 projection, then append seq 4 -> catches up [3, 4].
    failing.set_fail(true);
    assert!(matches!(
        journal.append_event(
            "cu-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                "2026-11-25T10:00:02Z"
            ),
        ),
        Err(StoreError::ProjectionLag { .. })
    ));
    failing.set_fail(false);
    let e4 = journal
        .append_event(
            "cu-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T10:00:03Z",
            ),
        )
        .unwrap();
    assert_eq!(e4.seq, 4);
    assert_eq!(sqlite_table_count(&proj_path, "projected_events"), 4);

    assert_split_projection_interior_gap_and_tamper(&journal, &proj, &proj_path, &manifest, &e4);
}

fn assert_split_projection_interior_gap_and_tamper(
    journal: &Journal<
        &SqlitePorts<'_>,
        &FailingProjectionStore<&SqliteProjectionStore>,
        &SqliteCoordinationStore,
    >,
    proj: &SqliteProjectionStore,
    proj_path: &std::path::Path,
    manifest: &Value,
    e4: &EventEnvelope,
) {
    // Missing interior projected row (seq 2 deleted while head_seq = 4): direct suffix refuses.
    exec_raw_sql(
        proj_path,
        "DELETE FROM projected_events WHERE run_id = 'cu-1' AND seq = 2",
    );
    let synthetic_e5 = sealed_event(
        "cu-1",
        5,
        EventType::PhaseEntered,
        json!({"phase": "review"}),
        &e4.event_hash,
        "2026-11-25T10:00:04Z",
    );
    for batch in [
        vec![synthetic_e5.clone()],
        vec![e4.clone()],
        vec![e4.clone(), synthetic_e5],
    ] {
        assert!(matches!(
            proj.apply_envelopes("cu-1", Some(manifest), &batch),
            Err(StoreError::DivergentEventLog { ref run_id }) if run_id == "cu-1"
        ));
    }

    // Journal::append_event heals the missing interior row and advances cleanly to seq 5.
    let e5 = journal
        .append_event(
            "cu-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "review"}),
                None,
                "2026-11-25T10:00:04Z",
            ),
        )
        .unwrap();
    assert_eq!(e5.seq, 5);
    assert_eq!(sqlite_table_count(proj_path, "projected_events"), 5);

    // Genuine tampering on a projected row still refuses fail-closed during repair.
    exec_raw_sql(
        proj_path,
        "UPDATE projected_events SET event_hash = 'tampered' WHERE run_id = 'cu-1' AND seq = 2;
         DELETE FROM projected_events WHERE run_id = 'cu-1' AND seq = 3;",
    );
    let err = journal
        .append_event(
            "cu-1",
            plain_event(
                EventType::RunCompleted,
                json!({}),
                None,
                "2026-11-25T10:00:05Z",
            ),
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::ProjectionLag { ref run_id, ref source, .. }
            if run_id == "cu-1" && matches!(source.as_ref(), StoreError::DivergentEventLog { .. })
    ));
}

#[test]
fn sqlite_head_and_checkpoint_probes_scale_o1_and_use_indexes() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("o1-probes.db");
    let store = Store::open(&path).unwrap();
    let ports = SqlitePorts::new(&store);
    let journal = sqlite_journal(&store);
    let manifest = json!({"engine": "0.18.0", "feature": "o1-probes", "bundle_name": "self"});
    journal.create_run("o1-run", &manifest).unwrap();
    journal
        .append_event(
            "o1-run",
            plain_event(
                EventType::RunStarted,
                json!({"feature": "o1-probes", "manifest": manifest}),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();

    let append_checkpoints = |start: usize, count: usize| {
        for i in start..(start + count) {
            journal
                .append_event(
                    "o1-run",
                    plain_event(
                        EventType::EffectCheckpointed,
                        json!({
                            "effect_id": "eff-1",
                            "attempt_id": format!("att-unrelated-{i}"),
                            "checkpoint": {
                                "step": "panel-member-finished",
                                "outcome": "succeeded",
                                "member": "m1",
                                "authored": "engine"
                            }
                        }),
                        None,
                        "2026-11-25T10:00:01Z",
                    ),
                )
                .unwrap();
        }
    };
    append_checkpoints(0, 10);

    // Measure live index-only head & O(1) absent-attempt checkpoint VM steps at N = 11.
    let head_small = ports.head("o1-run").unwrap();
    assert_eq!(head_small.0, 11);

    let _ = super::super::sqlite_probes::take_checkpoint_vm_steps();
    journal
        .append_event(
            "o1-run",
            plain_event(
                EventType::EffectFailed,
                json!({
                    "effect_id": "eff-1",
                    "attempt_id": "att-absent-a",
                    "reason": "failed",
                    "settled_members": { "m1": {"bad": true} }
                }),
                None,
                "2026-11-25T10:00:02Z",
            ),
        )
        .unwrap();
    let cp_steps_small = super::super::sqlite_probes::take_checkpoint_vm_steps();

    // Grow run by 140 more unrelated checkpoints -> N = 152.
    append_checkpoints(10, 140);

    let head_large = ports.head("o1-run").unwrap();
    assert_eq!(head_large.0, 152);

    let _ = super::super::sqlite_probes::take_checkpoint_vm_steps();
    journal
        .append_event(
            "o1-run",
            plain_event(
                EventType::EffectFailed,
                json!({
                    "effect_id": "eff-1",
                    "attempt_id": "att-absent-b",
                    "reason": "failed",
                    "settled_members": { "m1": {"bad": true} }
                }),
                None,
                "2026-11-25T10:00:03Z",
            ),
        )
        .unwrap();
    let cp_steps_large = super::super::sqlite_probes::take_checkpoint_vm_steps();
    assert!(
        cp_steps_large <= cp_steps_small + 16,
        "absent-attempt checkpoint probe must stay O(1) via event_index_checkpoint_attempt: small={cp_steps_small}, large={cp_steps_large}"
    );

    assert_sqlite_probe_query_plans(&path);
}

#[test]
fn sqlite_probe_schema_repairs_reads_pre_migration_ro_and_ignores_non_checkpoint_event() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("probe-repair.db");
    let store = Store::open(&path).unwrap();
    let journal = sqlite_journal(&store);
    let manifest = sample_manifest("probe-repair");
    journal.create_run("pr-1", &manifest).unwrap();
    let e1 = journal
        .append_event(
            "pr-1",
            plain_event(
                EventType::RunStarted,
                started_payload("probe-repair"),
                None,
                "2026-11-25T10:00:00Z",
            ),
        )
        .unwrap();
    let _e2 = journal
        .append_event(
            "pr-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "plan"}),
                None,
                "2026-11-25T10:00:01Z",
            ),
        )
        .unwrap();
    let _e3 = journal
        .append_event(
            "pr-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "impl"}),
                None,
                "2026-11-25T10:00:02Z",
            ),
        )
        .unwrap();
    let e4 = journal
        .append_event(
            "pr-1",
            plain_event(
                EventType::PhaseEntered,
                json!({"phase": "verify"}),
                None,
                "2026-11-25T10:00:03Z",
            ),
        )
        .unwrap();

    // No writable run_event_counts copy or count triggers exist in sqlite_master.
    let count_objs: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE name = 'run_event_counts' OR name LIKE 'events_count_after_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count_objs, 0);
    drop(store);

    // Pre-migration journal lacking probe indexes still reads cleanly read-only.
    exec_raw_sql(
        &path,
        "DROP INDEX event_index_started;
         DROP INDEX event_index_checkpoint_attempt;",
    );
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(
        SqlitePorts::new(&ro).head("pr-1").unwrap(),
        (4, e4.event_hash.clone())
    );
    drop(ro);

    // Writable open restores both partial indexes.
    let repaired = Store::open(&path).unwrap();
    assert_eq!(
        SqlitePorts::new(&repaired).head("pr-1").unwrap(),
        (4, e4.event_hash.clone())
    );
    assert!(super::super::sqlite_probes::intact(&repaired.conn).unwrap());
    drop(repaired);

    assert_sqlite_index_repairs_and_gap_detection(&path);

    // Non-checkpoint event type is never recorded as a marked checkpoint member.
    let mut marked = BTreeMap::new();
    let attempts: BTreeSet<&str> = ["att-1"].into_iter().collect();
    let spoof_payload = json!({
        "effect_id": "eff-1",
        "attempt_id": "att-1",
        "checkpoint": {
            "step": "panel-member-finished",
            "outcome": "succeeded",
            "member": "m-spoof",
            "authored": "engine"
        }
    });
    super::super::record_marked_checkpoint(
        &mut marked,
        EventType::PhaseEntered,
        &spoof_payload,
        &attempts,
    );
    assert!(marked.is_empty());
    assert_eq!(e1.seq, 1);
}

fn assert_sqlite_probe_query_plans(path: &std::path::Path) {
    let conn = rusqlite::Connection::open(path).unwrap();
    let explain = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map(args, |row| row.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let head_plan = explain(
        super::super::sqlite_probes::SELECT_HEAD_STATS_SQL,
        &[&"o1-run"],
    );
    assert!(
        head_plan.contains("COVERING INDEX"),
        "expected covering index-only scan for head stats: {head_plan}"
    );
    let started_plan = explain(
        super::super::sqlite_probes::SELECT_FIRST_STARTED_SQL.as_str(),
        &[&"o1-run"],
    );
    assert!(
        started_plan.contains("event_index_started"),
        "expected event_index_started in plan: {started_plan}"
    );
    for sql in [
        crate::ENGINE_OF_RUN.as_str(),
        super::super::sqlite_probes::HAS_RUN_STARTED.as_str(),
    ] {
        let plan = explain(sql, &[&"o1-run"]);
        assert!(plan.contains("event_index_started"), "{plan}");
        assert!(!plan.contains("sqlite_autoindex_events_1"), "{plan}");
    }
    let seat_plan = explain(
        super::super::sqlite_probes::SELECT_SEAT_CANDIDATES.as_str(),
        &[&"o1-run"],
    );
    assert!(
        seat_plan.contains("event_index_seat_candidates"),
        "{seat_plan}"
    );
    assert!(
        !seat_plan.contains("sqlite_autoindex_events_1"),
        "{seat_plan}"
    );
    let cp_plan = explain(
        super::super::sqlite_probes::SELECT_CHECKPOINT_PAYLOAD_SQL.as_str(),
        &[&"o1-run", &"att-absent-b"],
    );
    assert!(
        cp_plan.contains("event_index_checkpoint_attempt"),
        "expected event_index_checkpoint_attempt in plan: {cp_plan}"
    );
}

fn assert_sqlite_index_repairs_and_gap_detection(path: &std::path::Path) {
    let wrong_order_sql = format!(
        "DROP INDEX event_index_checkpoint_attempt;
         CREATE INDEX event_index_checkpoint_attempt
         ON events (seq, COALESCE({}, ''), run_id)
         WHERE {} = 'effect/checkpointed';",
        crate::summary::text_at("envelope", "$.payload.attempt_id"),
        crate::summary::text_at("envelope", "$.type")
    );
    for tamper_sql in [
        "DROP INDEX event_index_started;".to_string(),
        "DROP INDEX event_index_checkpoint_attempt;".to_string(),
        "DROP INDEX event_index_seat_candidates;".to_string(),
        wrong_order_sql,
    ] {
        exec_raw_sql(path, &tamper_sql);
        let raw = rusqlite::Connection::open(path).unwrap();
        assert!(
            !super::super::sqlite_probes::intact(&raw).unwrap(),
            "intact() must reject tampered index: {tamper_sql}"
        );
        drop(raw);
        let reopened = Store::open(path).unwrap();
        assert!(super::super::sqlite_probes::intact(&reopened.conn).unwrap());
    }

    exec_raw_sql(
        path,
        "DROP TRIGGER events_append_only_delete;
         DELETE FROM events WHERE run_id = 'pr-1' AND seq = 2;",
    );
    let after_del = Store::open_read_only(path).unwrap();
    assert!(matches!(
        SqlitePorts::new(&after_del).head("pr-1"),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 4,
            expected: 3
        }))
    ));
}
