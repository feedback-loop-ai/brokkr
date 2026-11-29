//! Typed lift grant, probe start, probe answer writers, unconsumed-grant
//! reader, unreadable-row refusals and older-queue handling (decision 0106
//! ruling 3, slice 0106c1).

use brokkr_core::envelope::EventType;
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::planted_run;
use crate::queue::refusal::{LiftGrantRun, LiftGrantTarget, QueueRefusal, StartedProbeKey};
use crate::{
    CooldownAppend, Cooling, LiftGrant, LiftId, NewLiftGrant, ProbeStart, ProbeStartId, Store,
    StoreError,
};

fn base() -> OffsetDateTime {
    OffsetDateTime::parse("2099-01-01T00:00:00Z", &Rfc3339).expect("fixed instant parses")
}

fn at(seconds: i64) -> OffsetDateTime {
    base() + Duration::seconds(seconds)
}

fn grant<'a>(
    command_id: &'a str,
    run_id: &'a str,
    effect_id: &'a str,
    site: &'a str,
    rounds: u64,
    probe: &'a str,
) -> NewLiftGrant<'a> {
    NewLiftGrant {
        command_id,
        run_id,
        effect_id,
        site,
        rounds,
        probe,
        provider: "claude",
        route: "first",
        until_at: at(3600),
        operator: "op",
        reason: "provider recovered",
    }
}

fn probe_start<'a>(
    probe: &'a str,
    lift: Option<LiftId>,
    run_id: &'a str,
    effect_id: &'a str,
    site: &'a str,
    rounds: u64,
) -> ProbeStart<'a> {
    ProbeStart {
        probe,
        lift,
        run_id,
        effect_id,
        site,
        rounds,
        provider: "claude",
        route: "first",
    }
}

fn lift_count(store: &Store) -> i64 {
    store
        .conn
        .query_row("SELECT COUNT(*) FROM provider_lifts", [], |row| row.get(0))
        .unwrap()
}

fn probe_count(store: &Store) -> i64 {
    store
        .conn
        .query_row("SELECT COUNT(*) FROM provider_lift_probes", [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// A per-run lift appends its event and grants in one `Immediate` transaction:
/// a refused grant rolls the event back, and a moved fence writes neither.
/// Grant-only writes (`grant_lifts`) land in one transaction too.
#[test]
fn a_grant_lands_with_its_event_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    let first = store
        .append_next("run-a", EventType::RunStarted, json!({}), None, None)
        .unwrap();

    // Happy path: fenced event + grant land together.
    let g1 = grant("cmd-1", "run-a", "eff-1", "", 1, "tok-1");
    let (env, ids) = store
        .append_with_lifts(
            CooldownAppend {
                run_id: "run-a",
                fenced: Some((first.seq, &first.event_hash)),
                event_type: EventType::OperatorCommanded,
                payload: json!({"command_id": "cmd-1", "command": "stop", "operator": "op", "reason": "recover"}),
                causation_id: None,
                attempt_id: None,
            },
            &[g1],
            at(10),
        )
        .unwrap();
    assert_eq!(env.seq, 2);
    assert_eq!(ids.len(), 1);
    assert_eq!(lift_count(&store), 1);

    // Moved fence writes neither the event nor the grant.
    let g2 = grant("cmd-2", "run-a", "eff-1", "", 2, "tok-2");
    let moved = store
        .append_with_lifts(
            CooldownAppend {
                run_id: "run-a",
                fenced: Some((first.seq, &first.event_hash)),
                event_type: EventType::OperatorCommanded,
                payload: json!({"command_id": "cmd-1", "command": "stop", "operator": "op", "reason": "recover"}),
                causation_id: None,
                attempt_id: None,
            },
            &[g2],
            at(11),
        )
        .unwrap_err();
    assert!(matches!(
        moved,
        StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 2
        }
    ));
    assert_eq!(store.load("run-a").unwrap().len(), 2);
    assert_eq!(lift_count(&store), 1);

    // Refused grant (duplicate probe token) rolls the event and earlier grant back.
    let g_ok = grant("cmd-3", "run-a", "eff-1", "a", 1, "tok-3");
    let g_dup = grant("cmd-3", "run-a", "eff-1", "b", 1, "tok-1");
    let refused = store
        .append_with_lifts(
            CooldownAppend {
                run_id: "run-a",
                fenced: Some((env.seq, &env.event_hash)),
                event_type: EventType::OperatorCommanded,
                payload: json!({"command_id": "cmd-1", "command": "stop", "operator": "op", "reason": "recover"}),
                causation_id: None,
                attempt_id: None,
            },
            &[g_ok, g_dup],
            at(12),
        )
        .unwrap_err();
    assert!(matches!(refused, StoreError::Sqlite(_)), "{refused:?}");
    assert_eq!(store.load("run-a").unwrap().len(), 2);
    assert_eq!(lift_count(&store), 1);

    // Provider-wide grant-only write lands all grants in one transaction or none.
    let wide = store
        .grant_lifts(
            &[
                grant("cmd-wide", "run-a", "eff-1", "s1", 1, "tok-w1"),
                grant("cmd-wide", "run-b", "eff-2", "", 1, "tok-w2"),
            ],
            at(13),
        )
        .unwrap();
    assert_eq!(wide.len(), 2);
    assert_eq!(lift_count(&store), 3);

    // Duplicate (command_id, run_id, effect_id, site, rounds) rolls back whole batch.
    let bad_wide = store
        .grant_lifts(
            &[
                grant("cmd-wide2", "run-a", "eff-1", "s2", 1, "tok-w3"),
                grant("cmd-wide2", "run-a", "eff-1", "s2", 1, "tok-w4"),
            ],
            at(14),
        )
        .unwrap_err();
    assert!(matches!(bad_wide, StoreError::Sqlite(_)), "{bad_wide:?}");
    assert_eq!(lift_count(&store), 3);
}

/// A probe starts at most once per `(probe, site, rounds)`. A second start for
/// the same key refuses by name (`ProbeAlreadyStarted`) and writes nothing; a
/// distinct site or round starts beside it.
#[test]
fn a_probe_starts_once_per_probe_site_and_round() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    let s1 = probe_start("attempt-1", None, "run-a", "eff-1", "site-a", 1);
    let started = store.start_probe(&s1, at(10)).unwrap();
    assert_eq!(started.cleared_through_seq, 0);

    let refused = store.start_probe(&s1, at(11)).unwrap_err();
    let expected = QueueRefusal::ProbeAlreadyStarted(Box::new(StartedProbeKey {
        probe: "attempt-1".into(),
        site: "site-a".into(),
        rounds: 1,
    }));
    assert_eq!(
        refused.to_string(),
        "the journal's provider lift probes already recorded a start for probe 'attempt-1' site \
         'site-a' round 1; nothing was written"
    );
    assert!(matches!(refused, StoreError::Queue(r) if r == expected));
    assert_eq!(probe_count(&store), 1);

    // Different site or round succeeds.
    store
        .start_probe(
            &probe_start("attempt-1", None, "run-a", "eff-1", "site-b", 1),
            at(12),
        )
        .unwrap();
    store
        .start_probe(
            &probe_start("attempt-1", None, "run-a", "eff-1", "site-a", 2),
            at(13),
        )
        .unwrap();
    assert_eq!(probe_count(&store), 3);

    // Non-unique constraint failure (empty probe) returns StoreError::Sqlite.
    let bad = store
        .start_probe(
            &probe_start("", None, "run-a", "eff-1", "site-a", 1),
            at(14),
        )
        .unwrap_err();
    assert!(matches!(bad, StoreError::Sqlite(_)), "{bad:?}");
    assert_eq!(probe_count(&store), 3);
}

/// A lift grant is consumed by at most one probe start, and a start naming a
/// grant whose run, effect, site, round, probe, provider or route differs
/// (or a nonexistent grant) refuses by name (`LiftGrantMismatch`).
#[test]
fn a_grant_is_consumed_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    let lift = store
        .grant_lifts(&[grant("cmd-1", "run-a", "eff-1", "a", 1, "tok-1")], at(10))
        .unwrap()[0];

    let mismatches = [
        probe_start("tok-1", Some(LiftId(999)), "run-a", "eff-1", "a", 1),
        probe_start("tok-1", Some(lift), "run-b", "eff-1", "a", 1),
        probe_start("tok-1", Some(lift), "run-a", "eff-2", "a", 1),
        probe_start("tok-1", Some(lift), "run-a", "eff-1", "b", 1),
        probe_start("tok-1", Some(lift), "run-a", "eff-1", "a", 2),
        probe_start("tok-2", Some(lift), "run-a", "eff-1", "a", 1),
        ProbeStart {
            provider: "codex",
            ..probe_start("tok-1", Some(lift), "run-a", "eff-1", "a", 1)
        },
        ProbeStart {
            route: "second",
            ..probe_start("tok-1", Some(lift), "run-a", "eff-1", "a", 1)
        },
    ];
    for bad in mismatches {
        let expected = QueueRefusal::LiftGrantMismatch(Box::new(LiftGrantTarget {
            lift: bad.lift.unwrap().0,
            run_id: bad.run_id.into(),
            effect_id: bad.effect_id.into(),
            site: bad.site.into(),
            rounds: bad.rounds,
        }));
        let err = store.start_probe(&bad, at(11)).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "the journal's provider lift grant {} does not authorize run '{}' effect '{}' \
                 site '{}' round {}; nothing was written",
                bad.lift.unwrap().0,
                bad.run_id,
                bad.effect_id,
                bad.site,
                bad.rounds
            )
        );
        assert!(matches!(err, StoreError::Queue(r) if r == expected));
    }
    assert_eq!(probe_count(&store), 0);

    let valid = probe_start("tok-1", Some(lift), "run-a", "eff-1", "a", 1);
    store.start_probe(&valid, at(12)).unwrap();

    let second = store.start_probe(&valid, at(13)).unwrap_err();
    assert_eq!(
        second.to_string(),
        format!(
            "the journal's provider lift grant {} was already consumed by a probe; nothing was \
             written",
            lift.0
        )
    );
    assert!(matches!(
        second,
        StoreError::Queue(QueueRefusal::LiftAlreadyConsumed { lift: id }) if id == lift.0
    ));
    assert_eq!(probe_count(&store), 1);
}

/// A probe start takes `MAX(provider_cooldowns.seq)` inside its transaction
/// (0 when `provider_cooldowns` is empty) as `cleared_through_seq`.
#[test]
fn a_start_takes_the_latest_cooldown_seq_as_its_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    store
        .append_next("run-a", EventType::RunStarted, json!({}), None, None)
        .unwrap();

    let empty = store
        .start_probe(&probe_start("p-0", None, "run-a", "eff-1", "", 1), at(10))
        .unwrap();
    assert_eq!(empty.cleared_through_seq, 0);

    for idx in 1..=2 {
        let cooling = Cooling {
            site: format!("s{idx}"),
            provider: "claude".into(),
            route: "first".into(),
            until_at: at(3600),
            reason: "rate limited".into(),
            retry_after_seconds: Some(60),
            rounds: 1,
            held: None,
        };
        store
            .append_with_cooldowns(
                CooldownAppend {
                    run_id: "run-a",
                    fenced: None,
                    event_type: EventType::EffectFailed,
                    payload: json!({"effect_id": format!("eff-{idx}"), "error": "rate limited"}),
                    causation_id: None,
                    attempt_id: None,
                },
                &[cooling],
            )
            .unwrap();
    }
    let max_seq: i64 = store
        .conn
        .query_row("SELECT MAX(seq) FROM provider_cooldowns", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(max_seq, 2);

    let after = store
        .start_probe(&probe_start("p-1", None, "run-a", "eff-1", "", 2), at(20))
        .unwrap();
    assert_eq!(after.cleared_through_seq, 2);
}

/// A probe start is answered at most once. Answering a nonexistent row or an
/// answer row refuses `ProbeNotAStart`; answering a start twice refuses
/// `ProbeAlreadyAnswered`; other SQLite errors surface as `StoreError::Sqlite`.
#[test]
fn a_probe_is_answered_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    let missing = store.answer_probe(ProbeStartId(99), at(10)).unwrap_err();
    assert_eq!(
        missing.to_string(),
        "the journal's provider lift probe 99 is not a probe start, so no answer was written"
    );
    assert!(matches!(
        missing,
        StoreError::Queue(QueueRefusal::ProbeNotAStart { seq: 99 })
    ));

    let started = store
        .start_probe(&probe_start("p-1", None, "run-a", "eff-1", "", 1), at(10))
        .unwrap();
    let answer = store.answer_probe(started.id, at(15)).unwrap();

    let again = store.answer_probe(started.id, at(16)).unwrap_err();
    assert_eq!(
        again.to_string(),
        format!(
            "the journal's provider lift probe start {} was already answered; nothing was written",
            started.id.0
        )
    );
    assert!(matches!(
        again,
        StoreError::Queue(QueueRefusal::ProbeAlreadyAnswered { start_seq }) if start_seq == started.id.0
    ));

    let not_start = store
        .answer_probe(ProbeStartId(answer.0), at(17))
        .unwrap_err();
    assert!(matches!(
        not_start,
        StoreError::Queue(QueueRefusal::ProbeNotAStart { seq }) if seq == answer.0
    ));
    assert_eq!(probe_count(&store), 2);

    let s2 = store
        .start_probe(&probe_start("p-2", None, "run-a", "eff-1", "", 2), at(18))
        .unwrap();
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER block_answer BEFORE INSERT ON provider_lift_probes
             WHEN NEW.kind = 'answer'
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .unwrap();
    let blocked = store.answer_probe(s2.id, at(19)).unwrap_err();
    assert!(
        matches!(
            &blocked,
            StoreError::Queue(QueueRefusal::TableSchema(drift))
                if drift.table == "provider_lift_probes"
                    && drift.kind == crate::SchemaObjectKind::Trigger
                    && drift.object == "block_answer"
                    && drift.drift == crate::SchemaDriftKind::Extra
        ),
        "{blocked:?}"
    );
    assert_eq!(probe_count(&store), 3);
}

/// `unconsumed_lifts` returns the grants for `(run_id, effect_id)` in `seq`
/// order, excluding any grant whose probe start has been recorded.
#[test]
fn an_unconsumed_grant_reads_until_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    let ids = store
        .grant_lifts(
            &[
                grant("cmd-1", "run-a", "eff-1", "a", 1, "tok-a"),
                grant("cmd-1", "run-a", "eff-1", "b", 1, "tok-b"),
                grant("cmd-1", "run-a", "eff-2", "", 1, "tok-other-eff"),
                grant("cmd-1", "run-b", "eff-1", "", 1, "tok-other-run"),
            ],
            at(10),
        )
        .unwrap();

    let expected_a = LiftGrant {
        id: ids[0],
        command_id: "cmd-1".into(),
        run_id: "run-a".into(),
        effect_id: "eff-1".into(),
        site: "a".into(),
        rounds: 1,
        probe: "tok-a".into(),
        provider: "claude".into(),
        route: "first".into(),
        until_at: at(3600),
        operator: "op".into(),
        reason: "provider recovered".into(),
        recorded_at: at(10),
    };
    let expected_b = LiftGrant {
        id: ids[1],
        site: "b".into(),
        probe: "tok-b".into(),
        ..expected_a.clone()
    };

    assert_eq!(
        store.unconsumed_lifts("run-a", "eff-1").unwrap(),
        vec![expected_a, expected_b.clone()]
    );

    let started = store
        .start_probe(
            &probe_start("tok-a", Some(ids[0]), "run-a", "eff-1", "a", 1),
            at(11),
        )
        .unwrap();
    assert_eq!(
        store.unconsumed_lifts("run-a", "eff-1").unwrap(),
        vec![expected_b.clone()]
    );

    store.answer_probe(started.id, at(12)).unwrap();
    assert_eq!(
        store.unconsumed_lifts("run-a", "eff-1").unwrap(),
        vec![expected_b]
    );
}

/// A lift or probe row whose stored instant or kind this reader cannot read
/// refuses by name with its `seq`.
#[test]
fn an_unreadable_lift_row_refuses_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    store
        .conn
        .execute(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'run-a', 'eff-1', '', 1, 't1', 'claude', 'first',
                     ?1, 'op', 'why', 100)",
            [i64::MAX],
        )
        .unwrap();
    let bad_until = store.unconsumed_lifts("run-a", "eff-1").unwrap_err();
    assert_eq!(
        bad_until.to_string(),
        "the journal's provider lift 1 records a time it cannot read"
    );
    assert!(matches!(
        bad_until,
        StoreError::Queue(QueueRefusal::LiftTime { seq: 1 })
    ));

    let dir_rec = tempfile::tempdir().unwrap();
    let store_rec = Store::open(&dir_rec.path().join("forge.db")).unwrap();
    planted_run(&store_rec, "run-a");
    store_rec
        .conn
        .execute(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c2', 'run-a', 'eff-2', '', 1, 't2', 'claude', 'first',
                     100, 'op', 'why', ?1)",
            [i64::MAX],
        )
        .unwrap();
    let bad_rec = store_rec.unconsumed_lifts("run-a", "eff-2").unwrap_err();
    assert!(matches!(
        bad_rec,
        StoreError::Queue(QueueRefusal::LiftTime { seq: 1 })
    ));

    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-bad', 'run-a', 'eff-3', '', 1, 'claude', 'first', 0, ?1)",
            [i64::MAX],
        )
        .unwrap();
    let bad_start = store.unconsumed_lifts("run-a", "eff-3").unwrap_err();
    assert_eq!(
        bad_start.to_string(),
        "the journal's provider lift probe 1 records a time it cannot read"
    );
    assert!(matches!(
        bad_start,
        StoreError::Queue(QueueRefusal::LiftProbeTime { seq: 1 })
    ));
}

#[test]
fn bogus_probe_kind_refuses_by_schema_or_constraint() {
    let dir2 = tempfile::tempdir().unwrap();
    let store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    store2
        .conn
        .execute_batch(
            "DROP TABLE provider_lift_probes;
             CREATE TABLE provider_lift_probes (
                 seq INTEGER PRIMARY KEY, kind TEXT NOT NULL, probe TEXT, lift INTEGER,
                 run_id TEXT, effect_id TEXT, site TEXT, rounds INTEGER, provider TEXT,
                 route TEXT, cleared_through_seq INTEGER, started_at INTEGER,
                 start_seq INTEGER, answered_at INTEGER
             );
             INSERT INTO provider_lift_probes (seq, kind, started_at) VALUES (7, 'bogus', 100);",
        )
        .unwrap();
    let bad_kind = store2.unconsumed_lifts("run-a", "eff-1").unwrap_err();
    assert_eq!(
        bad_kind.to_string(),
        "the journal's provider_lift_probes schema has changed table 'provider_lift_probes'"
    );
    assert!(matches!(
        &bad_kind,
        StoreError::Queue(QueueRefusal::TableSchema(drift))
            if drift.table == "provider_lift_probes"
                && drift.drift == crate::SchemaDriftKind::Changed
    ));

    let dir3 = tempfile::tempdir().unwrap();
    let store3 = Store::open(&dir3.path().join("forge.db")).unwrap();
    store3
        .conn
        .execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_lift_probes (seq, kind, started_at) VALUES (7, 'bogus', 100);
             PRAGMA ignore_check_constraints = OFF;",
        )
        .unwrap();
    let bad_kind_row = store3.unconsumed_lifts("run-a", "eff-1").unwrap_err();
    assert!(matches!(
        &bad_kind_row,
        StoreError::Queue(QueueRefusal::TableConstraint(v))
            if v.table == "provider_lift_probes" && v.seq == Some(7)
    ));
}

/// A queue older than version 8 (or without a queue) answers no grants and
/// errors on nothing; an unknown version refuses `SchemaMismatch`; and every
/// lift/probe writer refuses `LiftUnstorable` on both older and unknown
/// versions without writing anything.
#[test]
fn an_older_queue_holds_no_lift_and_its_writers_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    let mut store = Store::open(&path).unwrap();
    planted_run(&store, "run-a");
    let head = store
        .append_next("run-a", EventType::RunStarted, json!({}), None, None)
        .unwrap();

    for version in ["4", "5", "6", "7"] {
        let sub = tempfile::tempdir().unwrap();
        let sub_path = sub.path().join("forge.db");
        let s = Store::open(&sub_path).unwrap();
        s.conn
            .execute_batch(&format!(
                "DROP TABLE provider_lift_probes;
                 DROP TABLE provider_lifts;
                 UPDATE meta SET value = '{version}' WHERE key = 'queue_schema';"
            ))
            .unwrap();
        drop(s);

        let ro = Store::open_read_only(&sub_path).unwrap();
        assert_eq!(ro.unconsumed_lifts("run-a", "eff-1").unwrap(), vec![]);
    }

    store
        .conn
        .execute("DELETE FROM meta WHERE key = 'queue_schema'", [])
        .unwrap();
    assert_eq!(store.unconsumed_lifts("run-a", "eff-1").unwrap(), vec![]);

    store
        .conn
        .execute(
            "INSERT INTO meta (key, value) VALUES ('queue_schema', '9')",
            [],
        )
        .unwrap();
    let mismatch = store.unconsumed_lifts("run-a", "eff-1").unwrap_err();
    assert!(matches!(
        mismatch,
        StoreError::Queue(QueueRefusal::SchemaMismatch { found: 9 })
    ));

    let unstorable_text = "the journal's queue storage is not one this binary writes, so it takes \
                           no lift or probe record and nothing was written";
    for version in ["7", "9"] {
        store
            .conn
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'queue_schema'",
                [version],
            )
            .unwrap();
        let g = grant("cmd-1", "run-a", "eff-1", "", 1, "tok-1");
        let e1 = store
            .append_with_lifts(
                CooldownAppend {
                    run_id: "run-a",
                    fenced: Some((head.seq, &head.event_hash)),
                    event_type: EventType::OperatorCommanded,
                    payload: json!({"command_id": "cmd-1", "command": "stop", "operator": "op", "reason": "recover"}),
                    causation_id: None,
                    attempt_id: None,
                },
                std::slice::from_ref(&g),
                at(10),
            )
            .unwrap_err();
        let e2 = store.grant_lifts(&[g], at(10)).unwrap_err();
        let e3 = store
            .start_probe(&probe_start("p-1", None, "run-a", "eff-1", "", 1), at(10))
            .unwrap_err();
        let e4 = store.answer_probe(ProbeStartId(1), at(10)).unwrap_err();
        for err in [e1, e2, e3, e4] {
            assert_eq!(err.to_string(), unstorable_text, "v{version}");
            assert!(
                matches!(err, StoreError::Queue(QueueRefusal::LiftUnstorable)),
                "v{version}: {err:?}"
            );
        }
    }
    assert_eq!(store.load("run-a").unwrap().len(), 1);
    assert_eq!(lift_count(&store), 0);
    assert_eq!(probe_count(&store), 0);
}

/// `append_with_lifts` requires a head fence and refuses any grant naming a
/// different run than the event, writing neither the event nor any grant.
#[test]
fn a_per_run_lift_requires_a_fence_and_its_own_runs_grants() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    let first = store
        .append_next("run-a", EventType::RunStarted, json!({}), None, None)
        .unwrap();
    let second = store
        .append_next("run-a", EventType::RunStopped, json!({}), None, None)
        .unwrap();

    // Unfenced call refuses by name and writes nothing.
    let unfenced = store
        .append_with_lifts(
            CooldownAppend {
                run_id: "run-a",
                fenced: None,
                event_type: EventType::OperatorCommanded,
                payload: json!({"command_id": "cmd-u", "command": "stop", "operator": "op", "reason": "recover"}),
                causation_id: None,
                attempt_id: None,
            },
            &[grant("cmd-u", "run-a", "eff-1", "", 1, "tok-u")],
            at(10),
        )
        .unwrap_err();
    assert_eq!(
        unfenced.to_string(),
        "the journal's per-run lift append for run 'run-a' requires a head fence; nothing was \
         written"
    );
    assert!(matches!(
        unfenced,
        StoreError::Queue(QueueRefusal::LiftAppendUnfenced { ref run_id }) if run_id == "run-a"
    ));
    assert_eq!(store.load("run-a").unwrap().len(), 2);
    assert_eq!(lift_count(&store), 0);

    // A grant for another run refuses by name, and neither the event nor the
    // earlier own-run grant lands.
    let cross_run = store
        .append_with_lifts(
            CooldownAppend {
                run_id: "run-a",
                fenced: Some((second.seq, &second.event_hash)),
                event_type: EventType::OperatorCommanded,
                payload: json!({"command_id": "cmd-x", "command": "stop", "operator": "op", "reason": "recover"}),
                causation_id: None,
                attempt_id: None,
            },
            &[
                grant("cmd-x", "run-a", "eff-1", "a", 1, "tok-xa"),
                grant("cmd-x", "run-b", "eff-1", "b", 1, "tok-xb"),
            ],
            at(11),
        )
        .unwrap_err();
    let expected = QueueRefusal::LiftGrantRunMismatch(Box::new(LiftGrantRun {
        event_run: "run-a".into(),
        grant_run: "run-b".into(),
    }));
    assert_eq!(
        cross_run.to_string(),
        "the journal's per-run lift append for run 'run-a' cannot write a grant for run 'run-b'; \
         nothing was written"
    );
    assert!(matches!(cross_run, StoreError::Queue(r) if r == expected));
    assert_eq!(store.load("run-a").unwrap().len(), 2);
    assert_eq!(lift_count(&store), 0);

    // A moved fence refuses with HeadMoved and writes nothing.
    let moved = store
        .append_with_lifts(
            CooldownAppend {
                run_id: "run-a",
                fenced: Some((first.seq, &first.event_hash)),
                event_type: EventType::OperatorCommanded,
                payload: json!({"command_id": "cmd-m", "command": "stop", "operator": "op", "reason": "recover"}),
                causation_id: None,
                attempt_id: None,
            },
            &[grant("cmd-m", "run-a", "eff-1", "", 1, "tok-m")],
            at(12),
        )
        .unwrap_err();
    assert!(matches!(
        moved,
        StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 2
        }
    ));
    assert_eq!(store.load("run-a").unwrap().len(), 2);
    assert_eq!(lift_count(&store), 0);
}

/// Consuming a lift grant in `start_probe` decodes the grant through the same
/// typed reader as `unconsumed_lifts`: a grant with an unreadable `until_at`
/// or `recorded_at` refuses by name (`LiftTime`) and records no consumption.
#[test]
fn a_probe_start_refuses_an_unreadable_grant_by_name() {
    for (cmd, tok, until_at, recorded_at) in [
        ("c1", "t-bad-until", i64::MAX, 100_i64),
        ("c2", "t-bad-rec", 100_i64, i64::MAX),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        store
            .conn
            .execute(
                "INSERT INTO provider_lifts
                    (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                     until_at, operator, reason, recorded_at)
                 VALUES (?1, 'run-a', 'eff-1', '', 1, ?2, 'claude', 'first',
                         ?3, 'op', 'why', ?4)",
                rusqlite::params![cmd, tok, until_at, recorded_at],
            )
            .unwrap();
        let err = store
            .start_probe(
                &probe_start(tok, Some(LiftId(1)), "run-a", "eff-1", "", 1),
                at(10),
            )
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "the journal's provider lift 1 records a time it cannot read"
        );
        assert!(matches!(
            err,
            StoreError::Queue(QueueRefusal::LiftTime { seq: 1 })
        ));
        assert_eq!(probe_count(&store), 0);
    }
}

/// Probe start/answer conflicts are typed only when SQLite's extended error
/// code is `SQLITE_CONSTRAINT_UNIQUE` naming the exact index. A trigger
/// refusal carrying the same display text, or a unique failure on another
/// index, stays `StoreError::Sqlite`.
#[test]
fn trigger_refusals_and_other_unique_indexes_stay_sqlite_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    // A trigger raising the lift uniqueness text on an unlifted start stays
    // StoreError::Sqlite instead of becoming LiftAlreadyConsumed { lift: 0 }.
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER fake_lift_unique
             BEFORE INSERT ON provider_lift_probes
             WHEN NEW.kind = 'start' AND NEW.probe = 'trig-lift'
             BEGIN
                 SELECT RAISE(ABORT, 'UNIQUE constraint failed: provider_lift_probes.lift');
             END;
             CREATE TRIGGER fake_start_unique
             BEFORE INSERT ON provider_lift_probes
             WHEN NEW.kind = 'start' AND NEW.probe = 'trig-start'
             BEGIN
                 SELECT RAISE(ABORT, 'UNIQUE constraint failed: provider_lift_probes.probe, provider_lift_probes.site, provider_lift_probes.rounds');
             END;
             CREATE TRIGGER fake_answer_unique
             BEFORE INSERT ON provider_lift_probes
             WHEN NEW.kind = 'answer'
             BEGIN
                 SELECT RAISE(ABORT, 'UNIQUE constraint failed: provider_lift_probes.start_seq');
             END;",
        )
        .unwrap();

    for probe_name in ["trig-lift", "trig-start"] {
        let err = store
            .start_probe(
                &probe_start(probe_name, None, "run-a", "eff-1", "", 1),
                at(10),
            )
            .unwrap_err();
        assert!(
            matches!(
                &err,
                StoreError::Queue(QueueRefusal::TableSchema(drift))
                    if drift.table == "provider_lift_probes"
                        && drift.kind == crate::SchemaObjectKind::Trigger
                        && drift.drift == crate::SchemaDriftKind::Extra
            ),
            "{probe_name}: {err:?}"
        );
    }
    let trig_err = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::ConstraintViolation,
            extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER,
        },
        Some("UNIQUE constraint failed: provider_lift_probes.lift".into()),
    );
    assert!(matches!(
        super::super::start_conflict(
            trig_err,
            &probe_start("trig-lift", None, "run-a", "eff-1", "", 1)
        ),
        StoreError::Sqlite(_)
    ));
    let ans_trig = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::ConstraintViolation,
            extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER,
        },
        Some("UNIQUE constraint failed: provider_lift_probes.start_seq".into()),
    );
    assert!(matches!(
        super::super::answer_conflict(ans_trig, ProbeStartId(1)),
        StoreError::Sqlite(_)
    ));
}

/// A lifted start colliding with an existing unlifted start on `(probe, site,
/// rounds)` refuses `ProbeAlreadyStarted`, and unique failures on unrelated
/// indexes stay `StoreError::Sqlite` for both starts and answers.
#[test]
fn other_unique_indexes_stay_sqlite_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    let real_start = store
        .start_probe(
            &probe_start("real-p", None, "run-a", "eff-1", "", 1),
            at(11),
        )
        .unwrap();

    let ids = store
        .grant_lifts(
            &[grant("cmd-c1", "run-a", "eff-1", "", 1, "real-p")],
            at(12),
        )
        .unwrap();
    let dup_start = store
        .start_probe(
            &probe_start("real-p", Some(ids[0]), "run-a", "eff-1", "", 1),
            at(13),
        )
        .unwrap_err();
    assert!(
        matches!(
            dup_start,
            StoreError::Queue(QueueRefusal::ProbeAlreadyStarted(_))
        ),
        "{dup_start:?}"
    );

    // Unrelated unique indexes stay StoreError::Sqlite for both start and answer.
    store
        .conn
        .execute_batch(
            "CREATE UNIQUE INDEX extra_start_effect
                 ON provider_lift_probes (effect_id) WHERE kind = 'start';
             CREATE UNIQUE INDEX extra_answer_time
                 ON provider_lift_probes (answered_at) WHERE kind = 'answer';",
        )
        .unwrap();
    let other_start = store
        .start_probe(
            &probe_start("other-p", None, "run-a", "eff-1", "", 2),
            at(14),
        )
        .unwrap_err();
    assert!(
        matches!(
            &other_start,
            StoreError::Queue(QueueRefusal::TableSchema(drift))
                if drift.table == "provider_lift_probes"
                    && drift.kind == crate::SchemaObjectKind::Index
                    && drift.drift == crate::SchemaDriftKind::Extra
        ),
        "{other_start:?}"
    );
    let _ = real_start;
    let other_uniq = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::ConstraintViolation,
            extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
        },
        Some("UNIQUE constraint failed: provider_lift_probes.effect_id".into()),
    );
    assert!(matches!(
        super::super::start_conflict(
            other_uniq,
            &probe_start("other-p", None, "run-a", "eff-1", "", 2)
        ),
        StoreError::Sqlite(_)
    ));
    let other_ans_uniq = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::ConstraintViolation,
            extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
        },
        Some("UNIQUE constraint failed: provider_lift_probes.answered_at".into()),
    );
    assert!(matches!(
        super::super::answer_conflict(other_ans_uniq, ProbeStartId(1)),
        StoreError::Sqlite(_)
    ));
}

/// Non-integer (TEXT) instants in `provider_lifts` and `provider_lift_probes`
/// refuse by name (`LiftTime` / `LiftProbeTime`) rather than escaping as
/// `StoreError::Sqlite(InvalidColumnType)`.
#[test]
fn non_integer_lift_and_probe_instants_refuse_by_name() {
    let cases = [
        (
            "until",
            "eff-1",
            "t-text-until",
            "VALUES ('c1', 'run-a', 'eff-1', '', 1, 't-text-until', 'claude', 'first',
                     '2099-01-01T00:00:00Z', 'op', 'why', 100)",
        ),
        (
            "recorded",
            "eff-2",
            "t-text-rec",
            "VALUES ('c2', 'run-a', 'eff-2', '', 1, 't-text-rec', 'claude', 'first',
                     100, 'op', 'why', 'not-seconds')",
        ),
    ];
    for (label, effect, tok, values_sql) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        store
            .conn
            .execute_batch(&format!(
                "PRAGMA ignore_check_constraints = ON;
                 INSERT INTO provider_lifts
                    (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                     until_at, operator, reason, recorded_at)
                 {values_sql};
                 PRAGMA ignore_check_constraints = OFF;"
            ))
            .unwrap();
        let list_err = store.unconsumed_lifts("run-a", effect).unwrap_err();
        assert!(
            matches!(
                &list_err,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lifts" && v.seq == Some(1)
            ),
            "{label} list: {list_err:?}"
        );
        let consume_err = store
            .start_probe(
                &probe_start(tok, Some(LiftId(1)), "run-a", effect, "", 1),
                at(10),
            )
            .unwrap_err();
        assert!(
            matches!(
                &consume_err,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lifts" && v.seq == Some(1)
            ),
            "{label} consume: {consume_err:?}"
        );
    }
}

/// Non-integer (TEXT) `started_at` and `answered_at` instants in
/// `provider_lift_probes` refuse by name (`LiftProbeTime`) rather than
/// escaping as `StoreError::Sqlite(InvalidColumnType)`.
#[test]
fn non_integer_probe_instants_refuse_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    // TEXT started_at refuses LiftProbeTime.
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let bad_start: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-text-start', 'run-a', 'eff-3', '', 1, 'claude', 'first',
                     0, '2099-01-01T00:00:00Z')
             RETURNING seq",
            [],
            |row| row.get(0),
        )
        .unwrap();
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    for err in [
        store.unconsumed_lifts("run-a", "eff-3").unwrap_err(),
        store.cooldowns_in_force(at(10)).unwrap_err(),
    ] {
        assert!(
            matches!(
                &err,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lift_probes" && v.seq == Some(bad_start)
            ),
            "bad start: {err:?}"
        );
    }

    // TEXT answered_at refuses LiftProbeTime.
    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    let valid_start = store2
        .start_probe(&probe_start("p-ok", None, "run-a", "eff-1", "", 1), at(10))
        .unwrap();
    store2
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let bad_answer: i64 = store2
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, '2099-01-01T00:00:00Z')
             RETURNING seq",
            [valid_start.id.0],
            |row| row.get(0),
        )
        .unwrap();
    store2
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    for err in [
        store2.unconsumed_lifts("run-a", "eff-1").unwrap_err(),
        store2.cooldowns_in_force(at(10)).unwrap_err(),
    ] {
        assert!(
            matches!(
                &err,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lift_probes" && v.seq == Some(bad_answer)
            ),
            "bad answer: {err:?}"
        );
    }
}
