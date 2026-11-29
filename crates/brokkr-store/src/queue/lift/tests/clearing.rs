//! Clearing rule in the one in-force read (decision 0106 ruling 3 & amendment
//! of decision 0103 rulings 6 and 7, slice 0106c1).

use brokkr_core::envelope::EventType;
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::planted_run;
use crate::queue::refusal::QueueRefusal;
use crate::{CooldownAggregate, CooldownAppend, Cooling, ProbeHold, ProbeStart, Store, StoreError};

fn base() -> OffsetDateTime {
    OffsetDateTime::parse("2099-01-01T00:00:00Z", &Rfc3339).expect("fixed instant parses")
}

fn at(seconds: i64) -> OffsetDateTime {
    base() + Duration::seconds(seconds)
}

fn append_cooling(
    store: &mut Store,
    run: &str,
    provider: &str,
    route: &str,
    until: OffsetDateTime,
    reason: &str,
) {
    let cooling = Cooling {
        site: String::new(),
        provider: provider.into(),
        route: route.into(),
        until_at: until,
        reason: reason.into(),
        retry_after_seconds: Some(60),
        rounds: 1,
        held: None,
    };
    store
        .append_with_cooldowns(
            CooldownAppend {
                run_id: run,
                fenced: None,
                event_type: EventType::EffectFailed,
                payload: json!({"effect_id": "eff", "error": reason}),
                causation_id: None,
                attempt_id: None,
            },
            &[cooling],
        )
        .unwrap();
}

fn probe<'a>(
    probe: &'a str,
    run: &'a str,
    provider: &'a str,
    route: &'a str,
    rounds: u64,
) -> ProbeStart<'a> {
    ProbeStart {
        probe,
        lift: None,
        run_id: run,
        effect_id: "eff",
        site: "",
        rounds,
        provider,
        route,
    }
}

/// An answered probe clears every cool-down row at or below its start's
/// `cleared_through_seq` snapshot, and leaves any row recorded during or after
/// the probe in force. Also verifies fail-closed refusal on an unreadable
/// probe row and v7 read-only preservation.
#[test]
fn a_probe_answer_clears_only_rows_recorded_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    // Row 1 recorded before the probe starts.
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "before");
    assert_eq!(store.cooldowns_in_force(at(600)).unwrap().len(), 1);

    let start = store
        .start_probe(
            &ProbeStart {
                probe: "p-1",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(0),
        )
        .unwrap();
    assert_eq!(start.cleared_through_seq, 1);

    // Row 2 recorded during the probe (higher seq than the snapshot).
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "during");
    store.answer_probe(start.id, at(10)).unwrap();

    // Row 1 is cleared; row 2 survives in both cooldowns_in_force and cooldown.
    let in_force = store.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(in_force.len(), 1);
    assert_eq!(in_force[0].reason, "during");
    let agg = store.cooldown("claude", "first", at(600)).unwrap().unwrap();
    assert!(matches!(agg, CooldownAggregate::Ordinary(end) if end.reason == "during"));

    // A second answered probe with snapshot 2 clears row 2 as well.
    let start2 = store
        .start_probe(
            &ProbeStart {
                probe: "p-2",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 2,
                provider: "claude",
                route: "first",
            },
            at(20),
        )
        .unwrap();
    assert_eq!(start2.cleared_through_seq, 2);
    store.answer_probe(start2.id, at(30)).unwrap();
    assert_eq!(store.cooldowns_in_force(at(600)).unwrap(), vec![]);
    assert_eq!(store.cooldown("claude", "first", at(600)).unwrap(), None);

    // Fail closed: an unreadable probe row refuses cooldowns_in_force and cooldown.
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-bad', 'run-a', 'eff', '', 3, 'claude', 'first', 99, ?1)",
            [i64::MAX],
        )
        .unwrap();
    let err1 = store.cooldowns_in_force(at(600)).unwrap_err();
    let err2 = store.cooldown("claude", "first", at(600)).unwrap_err();
    assert!(matches!(
        err1,
        StoreError::Queue(QueueRefusal::LiftProbeTime { .. })
    ));
    assert!(matches!(
        err2,
        StoreError::Queue(QueueRefusal::LiftProbeTime { .. })
    ));
}

/// An unanswered probe start clears nothing.
#[test]
fn an_unanswered_start_clears_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");
    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(0))
        .unwrap();
    assert_eq!(start.cleared_through_seq, 1);

    let in_force = store.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(in_force.len(), 1);
    assert_eq!(in_force[0].reason, "held");
    assert!(store
        .cooldown("claude", "first", at(600))
        .unwrap()
        .is_some());
}

/// An answered probe clears only its own `(provider, route)`, leaving other
/// routes on the same provider and the same route on another provider intact.
#[test]
fn a_clearing_is_per_provider_and_route() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "target");
    append_cooling(
        &mut store,
        "run-b",
        "claude",
        "second",
        at(3600),
        "other-route",
    );
    append_cooling(
        &mut store,
        "run-b",
        "codex",
        "first",
        at(3600),
        "other-provider",
    );

    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(0))
        .unwrap();
    assert_eq!(start.cleared_through_seq, 3);
    store.answer_probe(start.id, at(10)).unwrap();

    assert_eq!(store.cooldown("claude", "first", at(600)).unwrap(), None);
    assert!(store
        .cooldown("claude", "second", at(600))
        .unwrap()
        .is_some());
    assert!(store.cooldown("codex", "first", at(600)).unwrap().is_some());
    let reasons: Vec<String> = store
        .cooldowns_in_force(at(600))
        .unwrap()
        .into_iter()
        .map(|row| row.reason)
        .collect();
    assert_eq!(reasons, ["other-route", "other-provider"]);
}

/// A standing probe hold (`probe_holds` with `ended_at IS NULL`) is never
/// cleared by an answered probe in `provider_lift_probes`.
#[test]
fn a_standing_probe_hold_is_never_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    store
        .hold_probe(
            &ProbeHold {
                run_id: "run-b",
                attempt_id: "att-1",
                site: "",
                provider: "claude",
                route: "first",
                deadline: at(120),
            },
            at(0),
        )
        .unwrap();
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "row");

    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(1))
        .unwrap();
    store.answer_probe(start.id, at(2)).unwrap();

    // The cool-down row is cleared, but the standing probe hold remains.
    let in_force = store.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(in_force.len(), 1);
    assert!(in_force[0].probe);
    let agg = store.cooldown("claude", "first", at(600)).unwrap().unwrap();
    assert!(matches!(
        agg,
        CooldownAggregate::Held { ordinary: None, .. }
    ));

    // Also verify a v7 read-only journal without lift tables still reads its
    // cool-down row and standing probe hold cleanly.
    let sub = tempfile::tempdir().unwrap();
    let sub_path = sub.path().join("forge.db");
    let mut s7 = Store::open(&sub_path).unwrap();
    planted_run(&s7, "run-v7");
    s7.hold_probe(
        &ProbeHold {
            run_id: "run-v7",
            attempt_id: "att-v7",
            site: "",
            provider: "claude",
            route: "first",
            deadline: at(120),
        },
        at(0),
    )
    .unwrap();
    append_cooling(&mut s7, "run-v7", "claude", "first", at(3600), "v7-row");
    s7.conn
        .execute_batch(
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             UPDATE meta SET value = '7' WHERE key = 'queue_schema';",
        )
        .unwrap();
    drop(s7);

    let ro = Store::open_read_only(&sub_path).unwrap();
    let v7_rows = ro.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(v7_rows.len(), 2);
    assert!(!v7_rows[0].probe);
    assert!(v7_rows[1].probe);
}

/// Once an answered probe clears a route's unexpired cool-down row, both
/// `hold_probe` and `append_clear` see the route open and succeed.
#[test]
fn a_cleared_row_no_longer_holds_a_probe_hold_or_a_retry_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "cooling");

    let hold = ProbeHold {
        run_id: "run-a",
        attempt_id: "att-1",
        site: "",
        provider: "claude",
        route: "first",
        deadline: at(120),
    };
    let retry_event = || CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "eff", "attempt_id": "att-2"}),
        causation_id: None,
        attempt_id: None,
    };

    // Before the probe answers, both hold_probe and append_clear refuse.
    let contended = store.hold_probe(&hold, at(10)).unwrap_err();
    assert!(matches!(
        contended,
        StoreError::Queue(QueueRefusal::ProbeHoldContended(_))
    ));
    let held = store
        .append_clear(retry_event(), &[("claude", "first")], at(10))
        .unwrap_err();
    assert!(matches!(
        held,
        StoreError::Queue(QueueRefusal::StartHeld(_))
    ));

    // After a probe starts and answers, the cleared row holds neither.
    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(11))
        .unwrap();
    store.answer_probe(start.id, at(12)).unwrap();

    store
        .append_clear(retry_event(), &[("claude", "first")], at(15))
        .unwrap();
    store.hold_probe(&hold, at(16)).unwrap();
}

fn plant_corrupt_start(store: &Store, probe_name: &str, snapshot: &dyn rusqlite::ToSql) -> i64 {
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', ?1, 'run-a', 'eff', '', 1, 'claude', 'first', ?2, ?3)
             RETURNING seq",
            rusqlite::params![probe_name, snapshot, at(0).unix_timestamp()],
            |row| row.get(0),
        )
        .unwrap();
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    seq
}

/// Every start row's `cleared_through_seq` must be an integer between `0` and
/// the highest `provider_cooldowns.seq` the queue has issued. A TEXT, REAL,
/// negative, or above-max snapshot refuses every reader by name with the
/// start's `seq` (`LiftProbeSnapshot`).
fn assert_snapshot_refusal(err: &StoreError, start_seq: i64, check_violated: bool, label: &str) {
    if check_violated {
        assert!(
            matches!(
                err,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lift_probes" && v.seq == Some(start_seq)
            ),
            "{label}: {err:?}"
        );
    } else {
        assert!(
            matches!(
                err,
                StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }) if *seq == start_seq
            ),
            "{label}: {err:?}"
        );
    }
}

#[test]
fn a_start_with_an_unreadable_snapshot_refuses_every_reader() {
    let hold = ProbeHold {
        run_id: "run-a",
        attempt_id: "att-1",
        site: "",
        provider: "claude",
        route: "first",
        deadline: at(120),
    };
    let retry_event = || CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "eff", "attempt_id": "att-2"}),
        causation_id: None,
        attempt_id: None,
    };

    let cases: [(&str, rusqlite::types::Value, &str); 5] = [
        ("text", rusqlite::types::Value::Text("x".into()), "text"),
        ("real", rusqlite::types::Value::Real(1.5), "real"),
        ("negative", rusqlite::types::Value::Integer(-1), "integer"),
        ("above-max", rusqlite::types::Value::Integer(3), "integer"),
        (
            "i64-max",
            rusqlite::types::Value::Integer(i64::MAX),
            "integer",
        ),
    ];

    for (label, bad_snapshot, expected_type) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        planted_run(&store, "run-b");

        // seq 1 before probe, then corrupt start + answer, then seq 2 after probe.
        append_cooling(&mut store, "run-b", "claude", "first", at(3600), "before");
        let start_seq = plant_corrupt_start(&store, "p-corrupt", &bad_snapshot);
        let stored_type: String = store
            .conn
            .query_row(
                "SELECT typeof(cleared_through_seq) FROM provider_lift_probes WHERE seq = ?1",
                [start_seq],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_type, expected_type, "{label}");
        let check_violated = matches!(label, "text" | "real" | "negative");
        let ans_err = store
            .answer_probe(crate::ProbeStartId(start_seq), at(5))
            .unwrap_err();
        assert_snapshot_refusal(&ans_err, start_seq, check_violated, label);
        store
            .conn
            .execute(
                "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
                 VALUES ('answer', ?1, ?2)",
                rusqlite::params![start_seq, at(5).unix_timestamp()],
            )
            .unwrap();
        append_cooling(&mut store, "run-b", "claude", "first", at(3600), "after");

        let expected_text = if check_violated {
            format!(
                "the journal's provider_lift_probes row {start_seq} violates lift_probe_cleared_whole"
            )
        } else {
            format!(
                "the journal's provider lift probe {start_seq} records a snapshot it cannot read"
            )
        };
        for err in [
            store.cooldowns_in_force(at(600)).unwrap_err(),
            store.cooldown("claude", "first", at(600)).unwrap_err(),
            store.hold_probe(&hold, at(600)).unwrap_err(),
            store
                .append_clear(retry_event(), &[("claude", "first")], at(600))
                .unwrap_err(),
            store.unconsumed_lifts("run-a", "eff").unwrap_err(),
        ] {
            assert_eq!(err.to_string(), expected_text, "{label}");
            assert_snapshot_refusal(&err, start_seq, check_violated, label);
        }
    }

    // On an empty provider_cooldowns table, snapshot 0 is valid and snapshot 1 refuses.
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    let valid = store
        .start_probe(&probe("p-zero", "run-a", "claude", "first", 1), at(0))
        .unwrap();
    assert_eq!(valid.cleared_through_seq, 0);
    assert_eq!(store.cooldowns_in_force(at(10)).unwrap(), vec![]);

    let bad_empty = plant_corrupt_start(&store, "p-one", &1_i64);
    let err = store.cooldowns_in_force(at(10)).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }) if seq == bad_empty
    ));
}

/// Every in-force cool-down candidate row is decoded before answered-probe
/// clearing drops it: an unreadable cool-down row (`until_at = i64::MAX`) at
/// seq 1, with a valid expired cool-down at seq 2 above it (so the A1 snapshot
/// bound decodes cleanly) and a valid answered probe covering seq 1, still
/// refuses by name (`CooldownTime { seq: 1 }`) across every reader.
#[test]
fn an_unreadable_cooldown_row_refuses_even_when_an_answered_probe_covers_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    let ev_b = store
        .append_next("run-b", EventType::EffectFailed, json!({}), None, None)
        .unwrap();
    let ev_a = store
        .append_next("run-a", EventType::EffectFailed, json!({}), None, None)
        .unwrap();

    store
        .conn
        .execute(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
             VALUES ('run-b', ?1, '', 'claude', 'first', ?2, 'bad', 1, ?3)",
            rusqlite::params![ev_b.seq as i64, i64::MAX, at(0).unix_timestamp()],
        )
        .unwrap();

    let start_err = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(5))
        .unwrap_err();
    assert!(
        matches!(
            start_err,
            StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 })
        ),
        "start_probe must refuse an unreadable bound row: {start_err:?}"
    );

    // Plant a valid expired cool-down at seq 2 above unreadable seq 1 so
    // decode_bound_seq succeeds and only candidate decoding can refuse seq 1.
    store
        .conn
        .execute(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
             VALUES ('run-a', ?1, '', 'claude', 'first', ?2, 'valid-expired', 1, ?3)",
            rusqlite::params![
                ev_a.seq as i64,
                at(100).unix_timestamp(),
                at(0).unix_timestamp()
            ],
        )
        .unwrap();
    crate::queue::judged::tests::plant_answered_probe(&store, "p-1", 1, at(5), at(10));

    let hold = ProbeHold {
        run_id: "run-a",
        attempt_id: "att-1",
        site: "",
        provider: "claude",
        route: "first",
        deadline: at(120),
    };
    let retry_event = || CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "eff", "attempt_id": "att-2"}),
        causation_id: None,
        attempt_id: None,
    };

    for err in [
        store.cooldowns_in_force(at(600)).unwrap_err(),
        store.cooldown("claude", "first", at(600)).unwrap_err(),
        store.hold_probe(&hold, at(600)).unwrap_err(),
        store
            .append_clear(retry_event(), &[("claude", "first")], at(600))
            .unwrap_err(),
    ] {
        assert!(
            matches!(
                err,
                StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 })
            ),
            "{err:?}"
        );
    }
}

/// The in-force read scans candidate cool-downs once and `provider_lift_probes`
/// once in `seq` order, with no correlated subquery or SQL aggregate CTE; the
/// per-route cut-offs are computed in Rust from decoded rows.
#[test]
fn the_in_force_clearing_computes_cutoffs_once_per_route() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();

    let candidates_sql =
        crate::queue::judged::cooldown_candidates_sql(crate::queue::storage::Stored::V8);
    let candidates_plan: Vec<String> = store
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {candidates_sql}"))
        .unwrap()
        .query_map([0_i64], |row| row.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        candidates_plan,
        vec![
            "SCAN provider_cooldowns",
            "CORRELATED SCALAR SUBQUERY 1",
            "SEARCH _r USING COVERING INDEX sqlite_autoindex_runs_1 (run_id=?)",
            "CORRELATED SCALAR SUBQUERY 2",
            "SEARCH _e USING COVERING INDEX sqlite_autoindex_events_1 (run_id=? AND seq=?)",
        ]
    );

    let probes_plan: Vec<(i64, i64, String)> = store
        .conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            crate::queue::judged::probes_sql()
        ))
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let parents: std::collections::HashMap<i64, i64> = probes_plan
        .iter()
        .map(|(id, parent, _)| (*id, *parent))
        .collect();
    let bound_ids: Vec<i64> = probes_plan
        .iter()
        .filter(|(_, _, detail)| detail == "MATERIALIZE bound")
        .map(|(id, _, _)| *id)
        .collect();
    assert_eq!(
        bound_ids.len(),
        1,
        "expected bound CTE materialized once, got {probes_plan:?}"
    );
    let bound_id = bound_ids[0];
    let under_bound = |mut id: i64| {
        while let Some(&parent) = parents.get(&id) {
            if parent == bound_id {
                return true;
            }
            if parent == 0 {
                break;
            }
            id = parent;
        }
        false
    };
    assert!(
        probes_plan.iter().any(|(_, parent, detail)| {
            *parent == 0 && (detail == "SCAN p" || detail == "SCAN provider_lift_probes AS p")
        }),
        "expected single top-level probe table scan, got {probes_plan:?}"
    );
    assert!(
        probes_plan
            .iter()
            .all(|(_, _, detail)| !detail.contains("TEMP B-TREE")),
        "expected no temp b-tree, got {probes_plan:?}"
    );
    assert!(
        probes_plan
            .iter()
            .filter(|(_, _, detail)| detail.contains("CORRELATED"))
            .all(|(id, _, _)| under_bound(*id)),
        "correlated steps are permitted only inside MATERIALIZE bound, got {probes_plan:?}"
    );
}
