//! Store-level decoder tests for D-P (probe rows and cross-row invariants),
//! HIGH 3 (lifted start grant verification), D-C (cool-down candidates), and
//! D-X (multi-route clearing computed in Rust) (decision 0106 slice 0106c1).

use brokkr_core::envelope::EventType;
use rusqlite::types::Value;
use serde_json::json;
use time::OffsetDateTime;

use crate::queue::QueueRefusal;
use crate::{
    CooldownAppend, Cooling, NewLiftGrant, ProbeHold, ProbeStart, ProbeStartId, Store, StoreError,
};

fn at(seconds: i64) -> OffsetDateTime {
    let base = OffsetDateTime::now_utc().unix_timestamp();
    OffsetDateTime::from_unix_timestamp(base + seconds).unwrap()
}

fn planted_run(store: &Store, run_id: &str) {
    store
        .conn
        .execute(
            "INSERT INTO runs (run_id, feature, bundle_name, manifest, created_at)
             VALUES (?1, 'f', 'b', '{}', '2026-01-01T00:00:00Z')",
            [run_id],
        )
        .unwrap();
}

fn append_cooling(
    store: &mut Store,
    run_id: &str,
    provider: &str,
    route: &str,
    until_at: OffsetDateTime,
    reason: &str,
) {
    let event = CooldownAppend {
        run_id,
        fenced: None,
        event_type: EventType::EffectFailed,
        payload: json!({"effect_id": "eff", "error": reason}),
        causation_id: None,
        attempt_id: None,
    };
    let row = Cooling {
        site: String::new(),
        provider: provider.into(),
        route: route.into(),
        until_at,
        reason: reason.into(),
        retry_after_seconds: None,
        rounds: 1,
        held: None,
    };
    store.append_with_cooldowns(event, &[row]).unwrap();
}

fn assert_all_readers_refuse(
    store: &mut Store,
    now: OffsetDateTime,
    check_unconsumed: bool,
    expected_text: &str,
    pred: impl Fn(&StoreError) -> bool,
) {
    let hold = ProbeHold {
        run_id: "run-a",
        attempt_id: "att-1",
        site: "",
        provider: "claude",
        route: "first",
        deadline: at(3600),
    };
    let retry_event = || CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "eff", "attempt_id": "att-2"}),
        causation_id: None,
        attempt_id: None,
    };
    let mut errors = vec![
        store.cooldowns_in_force(now).unwrap_err(),
        store.cooldown("claude", "first", now).unwrap_err(),
        store.hold_probe(&hold, now).unwrap_err(),
        store
            .append_clear(retry_event(), &[("claude", "first")], now)
            .unwrap_err(),
    ];
    if check_unconsumed {
        errors.push(store.unconsumed_lifts("run-a", "eff").unwrap_err());
    }
    for err in errors {
        assert_eq!(err.to_string(), expected_text, "{err:?}");
        assert!(pred(&err), "{err:?}");
    }
}

fn plant_probe_override(
    store: &Store,
    defaults: [(&str, Value); 13],
    col: &str,
    val: Value,
) -> i64 {
    let vals: Vec<Value> = defaults
        .into_iter()
        .map(|(n, d)| if n == col { val.clone() } else { d })
        .collect();
    store
        .conn
        .execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at, start_seq, answered_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             RETURNING seq",
            rusqlite::params_from_iter(vals),
            |r| r.get(0),
        )
        .unwrap();
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;")
        .unwrap();
    seq
}

fn start_defaults() -> [(&'static str, Value); 13] {
    [
        ("kind", Value::Text("start".into())),
        ("probe", Value::Text("p-1".into())),
        ("lift", Value::Null),
        ("run_id", Value::Text("run-a".into())),
        ("effect_id", Value::Text("eff".into())),
        ("site", Value::Text(String::new())),
        ("rounds", Value::Integer(1)),
        ("provider", Value::Text("claude".into())),
        ("route", Value::Text("first".into())),
        ("cleared_through_seq", Value::Integer(1)),
        ("started_at", Value::Integer(at(5).unix_timestamp())),
        ("start_seq", Value::Null),
        ("answered_at", Value::Null),
    ]
}

fn answer_defaults(start_seq: i64) -> [(&'static str, Value); 13] {
    [
        ("kind", Value::Text("answer".into())),
        ("probe", Value::Null),
        ("lift", Value::Null),
        ("run_id", Value::Null),
        ("effect_id", Value::Null),
        ("site", Value::Null),
        ("rounds", Value::Null),
        ("provider", Value::Null),
        ("route", Value::Null),
        ("cleared_through_seq", Value::Null),
        ("started_at", Value::Null),
        ("start_seq", Value::Integer(start_seq)),
        ("answered_at", Value::Integer(at(10).unix_timestamp())),
    ]
}

/// HIGH 1: a `'start'` row with a BLOB `probe` token (admitted by canonical
/// DDL) refuses every reader by name (`LiftProbeRow { seq }`).
#[test]
fn a_start_with_a_blob_probe_token_refuses_every_reader() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");

    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let start_seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', X'70726f6265', 'run-a', 'eff', '', 1, 'claude', 'first', 1, ?1)
             RETURNING seq",
            [at(5).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store.conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at) VALUES ('answer', ?1, ?2)",
        rusqlite::params![start_seq, at(10).unix_timestamp()],
    ).unwrap();
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();

    let text = format!(
        "the journal's provider_lift_probes row {start_seq} violates lift_probe_token_named"
    );
    assert_all_readers_refuse(&mut store, at(60), true, &text, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == "provider_lift_probes" && v.seq == Some(start_seq)
        )
    });
}

/// HIGH 2: an `'answer'` row whose `seq` precedes its start's (admitted by
/// canonical DDL) refuses every reader by name (`LiftProbeAnswerOrder { seq }`).
#[test]
fn an_answer_preceding_its_start_refuses_every_reader() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");

    store
        .conn
        .execute_batch(&format!(
            "PRAGMA ignore_check_constraints = ON;
             PRAGMA defer_foreign_keys = ON;
             BEGIN;
             INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at)
             VALUES (1, 'answer', 2, {});
             INSERT INTO provider_lift_probes
                (seq, kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES (2, 'start', 'p-late', 'run-a', 'eff', '', 1, 'claude', 'first', 1, {});
             COMMIT;
             PRAGMA ignore_check_constraints = OFF;",
            at(10).unix_timestamp(),
            at(5).unix_timestamp(),
        ))
        .unwrap();
    let check_text =
        "the journal's provider_lift_probes row 1 violates lift_probe_answer_after_start";
    assert_all_readers_refuse(&mut store, at(60), true, check_text, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == "provider_lift_probes" && v.seq == Some(1)
        )
    });

    // An answer with start_seq < seq naming another answer refuses LiftProbeAnswerOrder.
    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    planted_run(&store2, "run-b");
    append_cooling(&mut store2, "run-b", "claude", "first", at(3600), "held");
    let s1 = store2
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
            at(5),
        )
        .unwrap();
    let a1 = store2.answer_probe(s1.id, at(10)).unwrap();
    let bad_ans: i64 = store2
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2) RETURNING seq",
            rusqlite::params![a1.0, at(11).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    let order_text = format!(
        "the journal's provider lift probe answer {bad_ans} does not follow an earlier start"
    );
    assert_all_readers_refuse(
        &mut store2,
        at(60),
        true,
        &order_text,
        |e| matches!(e, StoreError::Queue(QueueRefusal::LiftProbeAnswerOrder { seq }) if *seq == bad_ans),
    );
}

/// HIGH 4: decreasing `cleared_through_seq` across `'start'` rows in `seq`
/// order refuses every reader by name (`LiftProbeSnapshot { seq }`).
#[test]
fn decreasing_snapshots_across_starts_refuse_every_reader() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "first");

    let s1 = plant_probe_override(
        &store,
        start_defaults(),
        "cleared_through_seq",
        Value::Integer(2),
    );
    let s2 = store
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
            at(6),
        )
        .unwrap();
    assert_eq!(s2.cleared_through_seq, 1);
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "second");
    let bad = s2.id.0;
    let ans_err = store.answer_probe(ProbeStartId(s1), at(10)).unwrap_err();
    assert!(matches!(
        ans_err,
        StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }) if seq == bad
    ));
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            rusqlite::params![s1, at(10).unix_timestamp()],
        )
        .unwrap();
    let text = format!("the journal's provider lift probe {bad} records a snapshot it cannot read");
    assert_all_readers_refuse(
        &mut store,
        at(60),
        true,
        &text,
        |e| matches!(e, StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }) if *seq == bad),
    );
}

/// HIGH 3: a planted lifted `'start'` whose grant names another run, effect,
/// site, round, token, provider, or route — or is unreadable — refuses every
/// reader by name.
#[test]
fn a_lifted_start_with_a_mismatched_grant_refuses_every_reader() {
    let mismatches = [
        ("run", "run-b", "eff", "", 1, "tok-1", "claude", "first"),
        (
            "effect", "run-a", "eff-2", "", 1, "tok-1", "claude", "first",
        ),
        ("site", "run-a", "eff", "s2", 1, "tok-1", "claude", "first"),
        ("rounds", "run-a", "eff", "", 2, "tok-1", "claude", "first"),
        ("probe", "run-a", "eff", "", 1, "tok-2", "claude", "first"),
        ("provider", "run-a", "eff", "", 1, "tok-1", "codex", "first"),
        ("route", "run-a", "eff", "", 1, "tok-1", "claude", "second"),
    ];
    for (_label, run_id, eff, site, rounds, tok, prov, route) in mismatches {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        planted_run(&store, "run-b");
        append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");
        let lift = store
            .grant_lifts(
                &[NewLiftGrant {
                    command_id: "cmd-1",
                    run_id: "run-a",
                    effect_id: "eff",
                    site: "",
                    rounds: 1,
                    probe: "tok-1",
                    provider: "claude",
                    route: "first",
                    until_at: at(3600),
                    operator: "op",
                    reason: "why",
                }],
                at(0),
            )
            .unwrap()[0]
            .0;
        let start_seq: i64 = store
            .conn
            .query_row(
                "INSERT INTO provider_lift_probes
                    (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9)
                 RETURNING seq",
                rusqlite::params![
                    tok,
                    lift,
                    run_id,
                    eff,
                    site,
                    rounds,
                    prov,
                    route,
                    at(5).unix_timestamp()
                ],
                |r| r.get(0),
            )
            .unwrap();
        let ans_err = store
            .answer_probe(ProbeStartId(start_seq), at(10))
            .unwrap_err();
        assert!(matches!(
            ans_err,
            StoreError::Queue(QueueRefusal::LiftProbeGrant { seq, lift: got })
                if seq == start_seq && got == lift
        ));
        store
            .conn
            .execute(
                "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
                 VALUES ('answer', ?1, ?2)",
                rusqlite::params![start_seq, at(10).unix_timestamp()],
            )
            .unwrap();

        let text = format!(
            "the journal's provider lift probe {start_seq} consumes lift grant {lift} which does \
             not authorize it"
        );
        assert_all_readers_refuse(&mut store, at(60), true, &text, |e| {
            matches!(
                e,
                StoreError::Queue(QueueRefusal::LiftProbeGrant { seq, lift: got })
                    if *seq == start_seq && *got == lift
            )
        });
    }
}

/// Kind LOW: INTEGER and BLOB `kind` values refuse both readers and
/// `answer_probe` by name (`LiftProbeKind { seq }`).
#[test]
fn non_text_probe_kind_refuses_readers_and_answer_probe_by_name() {
    for (label, bad_kind) in [
        ("integer", Value::Integer(7)),
        ("blob", Value::Blob(b"start".to_vec())),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        store
            .conn
            .execute_batch(
                "DROP TABLE provider_lift_probes;
                 CREATE TABLE provider_lift_probes (
                     seq INTEGER PRIMARY KEY,
                     kind BLOB,
                     probe TEXT, lift INTEGER, run_id TEXT, effect_id TEXT, site TEXT,
                     rounds INTEGER, provider TEXT, route TEXT, cleared_through_seq INTEGER,
                     started_at INTEGER, start_seq INTEGER, answered_at INTEGER
                 );",
            )
            .unwrap();
        let seq: i64 = store
            .conn
            .query_row(
                "INSERT INTO provider_lift_probes (seq, kind, started_at)
                 VALUES (7, ?1, ?2) RETURNING seq",
                rusqlite::params![bad_kind, at(5).unix_timestamp()],
                |r| r.get(0),
            )
            .unwrap();

        let text =
            "the journal's provider_lift_probes schema has changed table 'provider_lift_probes'";
        assert_all_readers_refuse(&mut store, at(60), true, text, |e| {
            matches!(
                e,
                StoreError::Queue(QueueRefusal::TableSchema(drift))
                    if drift.table == "provider_lift_probes"
                        && drift.kind == crate::SchemaObjectKind::Table
                        && drift.drift == crate::SchemaDriftKind::Changed
            )
        });
        let ans_err = store.answer_probe(ProbeStartId(seq), at(10)).unwrap_err();
        assert_eq!(ans_err.to_string(), text, "{label}: {ans_err:?}");
        assert!(matches!(
            ans_err,
            StoreError::Queue(QueueRefusal::TableSchema(_))
        ));
    }
}

/// Shape LOW: an `'answer'` carrying `lift` or any other start column, or a
/// malformed `start_seq`, refuses every reader by name (`LiftProbeRow { seq }`).
#[test]
fn an_answer_carrying_lift_or_any_start_column_refuses_every_reader() {
    let bad_cols: [(&str, Value); 11] = [
        ("lift", Value::Integer(1)),
        ("probe", Value::Text("p-x".into())),
        ("run_id", Value::Text("run-a".into())),
        ("effect_id", Value::Text("eff".into())),
        ("site", Value::Text(String::new())),
        ("rounds", Value::Integer(1)),
        ("provider", Value::Text("claude".into())),
        ("route", Value::Text("first".into())),
        ("cleared_through_seq", Value::Integer(0)),
        ("started_at", Value::Integer(at(5).unix_timestamp())),
        ("start_seq", Value::Integer(0)),
    ];
    for (col, bad) in bad_cols {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        let start = store
            .start_probe(
                &ProbeStart {
                    probe: "p-ok",
                    lift: None,
                    run_id: "run-a",
                    effect_id: "eff",
                    site: "",
                    rounds: 1,
                    provider: "claude",
                    route: "first",
                },
                at(5),
            )
            .unwrap();
        let seq = plant_probe_override(&store, answer_defaults(start.id.0), col, bad);
        let check = if col == "start_seq" {
            crate::SchemaCheck::LiftProbeStartSeqWhole
        } else {
            crate::SchemaCheck::LiftProbeColumnsMatchKind
        };
        let text = format!("the journal's provider_lift_probes row {seq} violates {check}");
        assert_all_readers_refuse(&mut store, at(60), true, &text, |e| {
            matches!(
                e,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lift_probes"
                        && v.constraint == crate::TableConstraint::Check(check)
                        && v.seq == Some(seq)
            )
        });
    }
}

/// A `'start'` carrying answer columns or malformed start columns refuses every
/// reader by name (`LiftProbeRow { seq }`).
#[test]
fn a_start_with_malformed_columns_or_answer_fields_refuses_every_reader() {
    let bad_cols: [(&str, Value, crate::SchemaCheck); 10] = [
        (
            "start_seq",
            Value::Integer(1),
            crate::SchemaCheck::LiftProbeAnswerAfterStart,
        ),
        (
            "answered_at",
            Value::Integer(at(10).unix_timestamp()),
            crate::SchemaCheck::LiftProbeColumnsMatchKind,
        ),
        (
            "probe",
            Value::Text(String::new()),
            crate::SchemaCheck::LiftProbeTokenNamed,
        ),
        (
            "lift",
            Value::Integer(0),
            crate::SchemaCheck::LiftProbeLiftWhole,
        ),
        (
            "run_id",
            Value::Text(String::new()),
            crate::SchemaCheck::LiftProbeRunNamed,
        ),
        (
            "effect_id",
            Value::Blob(b"eff".to_vec()),
            crate::SchemaCheck::LiftProbeEffectNamed,
        ),
        (
            "site",
            Value::Blob(b"s".to_vec()),
            crate::SchemaCheck::LiftProbeSiteIsText,
        ),
        (
            "rounds",
            Value::Integer(0),
            crate::SchemaCheck::LiftProbeRoundsWhole,
        ),
        (
            "provider",
            Value::Text(String::new()),
            crate::SchemaCheck::LiftProbeProviderNamed,
        ),
        (
            "route",
            Value::Blob(b"first".to_vec()),
            crate::SchemaCheck::LiftProbeRouteNamed,
        ),
    ];
    for (col, bad, check) in bad_cols {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        planted_run(&store, "run-b");
        append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");
        let seq = plant_probe_override(&store, start_defaults(), col, bad);
        let text = format!("the journal's provider_lift_probes row {seq} violates {check}");
        assert_all_readers_refuse(&mut store, at(60), true, &text, |e| {
            matches!(
                e,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_lift_probes"
                        && v.constraint == crate::TableConstraint::Check(check)
                        && v.seq == Some(seq)
            )
        });
    }
}

/// Dropped-index duplicates refuse read-only readers by name, and a malformed
/// duplicate start (`rounds = -1`) refuses writable open as `LiftProbeRow`.
#[test]
fn probe_table_duplicates_refuse_readers_and_malformed_duplicate_refuses_open() {
    for case in ["start", "lift", "answer"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forge.db");
        let mut store = Store::open(&path).unwrap();
        planted_run(&store, "run-a");
        let grant_id = store
            .grant_lifts(
                &[NewLiftGrant {
                    command_id: "cmd-1",
                    run_id: "run-a",
                    effect_id: "eff",
                    site: "",
                    rounds: 1,
                    probe: "tok-1",
                    provider: "claude",
                    route: "first",
                    until_at: at(3600),
                    operator: "op",
                    reason: "why",
                }],
                at(0),
            )
            .unwrap()[0];
        let sql = match case {
            "start" => {
                "DROP INDEX provider_lift_probes_start_once;
                 INSERT INTO provider_lift_probes
                    (kind, probe, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', 'p-d', 'run-a', 'eff', '', 1, 'claude', 'first', 0, 100),
                        ('start', 'p-d', 'run-a', 'eff', '', 1, 'claude', 'first', 0, 101);"
            }
            "lift" => {
                "DROP INDEX provider_lift_probes_lift_once;
                 INSERT INTO provider_lift_probes
                    (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', 'tok-1', 1, 'run-a', 'eff', '', 1, 'claude', 'first', 0, 100),
                        ('start', 'tok-1', 1, 'run-a', 'eff', 's2', 1, 'claude', 'first', 0, 101);"
            }
            _ => {
                "INSERT INTO provider_lift_probes
                    (kind, probe, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', 'p-1', 'run-a', 'eff', '', 1, 'claude', 'first', 0, 100);
                 DROP INDEX provider_lift_probes_answer_once;
                 INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
                 VALUES ('answer', 1, 105), ('answer', 1, 106);"
            }
        };
        store.conn.execute_batch(sql).unwrap();
        drop(store);
        let ro = Store::open_read_only(&path).unwrap();
        let expected_index = match case {
            "start" => "provider_lift_probes_start_once",
            "lift" => "provider_lift_probes_lift_once",
            _ => "provider_lift_probes_answer_once",
        };
        let err = ro.cooldowns_in_force(at(60)).unwrap_err();
        assert!(matches!(
            &err,
            StoreError::Queue(QueueRefusal::TableSchema(drift))
                if drift.table == "provider_lift_probes"
                    && drift.kind == crate::SchemaObjectKind::Index
                    && drift.object == expected_index
                    && drift.drift == crate::SchemaDriftKind::Missing
        ));
        let direct = super::super::probe::decode_probe_cutoffs(&ro.conn).unwrap_err();
        match case {
            "start" => assert!(matches!(
                direct,
                StoreError::Queue(QueueRefusal::LiftProbeStartDuplicate(_))
            )),
            "lift" => assert!(
                matches!(direct, StoreError::Queue(QueueRefusal::LiftProbeConsumedDuplicate { lift }) if lift == grant_id.0)
            ),
            _ => assert!(matches!(
                direct,
                StoreError::Queue(QueueRefusal::LiftProbeAnswerDuplicate { start_seq: 1 })
            )),
        }
    }
}

#[test]
fn malformed_duplicate_start_refuses_writable_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad-dup.db");
    let store = Store::open(&path).unwrap();
    planted_run(&store, "run-a");
    store
        .conn
        .execute_batch(
            "DROP INDEX provider_lift_probes_start_once;
             PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-bad', 'run-a', 'eff', '', -1, 'claude', 'first', 0, 100),
                    ('start', 'p-bad', 'run-a', 'eff', '', -1, 'claude', 'first', 0, 101);
             PRAGMA ignore_check_constraints = OFF;",
        )
        .unwrap();
    drop(store);
    let err = Store::open(&path).err().expect("refused");
    assert!(matches!(
        err,
        StoreError::Queue(QueueRefusal::LiftProbeRow { seq: 1 })
    ));
}

/// D-C: a REAL `until_at` of 99.5 read at 100 and a TEXT `until_at`, each
/// covered by an answered probe and each uncovered, plus malformed `provider`
/// and `route`, refuse every in-force reader by name.
#[test]
fn malformed_cooldown_candidates_refuse_every_reader_covered_or_uncovered() {
    let time_cases: [(&str, Value, bool); 4] = [
        ("real_uncovered", Value::Real(99.5), false),
        ("real_covered", Value::Real(99.5), true),
        ("text_uncovered", Value::Text("x".into()), false),
        ("text_covered", Value::Text("x".into()), true),
    ];
    let now = OffsetDateTime::from_unix_timestamp(100).unwrap();
    for (_label, bad_until, covered) in time_cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        planted_run(&store, "run-b");
        let ev = store
            .append_next("run-b", EventType::EffectFailed, json!({}), None, None)
            .unwrap();
        store
            .conn
            .execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO provider_cooldowns
                    (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
                 VALUES ('run-b', ?1, '', 'claude', 'first', ?2, 'bad', 1, 50)",
                rusqlite::params![ev.seq as i64, bad_until],
            )
            .unwrap();
        store
            .conn
            .execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
        if covered {
            let start_err = store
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
                    OffsetDateTime::from_unix_timestamp(90).unwrap(),
                )
                .unwrap_err();
            assert!(
                matches!(
                    start_err,
                    StoreError::Queue(QueueRefusal::TableConstraint(ref v))
                        if v.table == "provider_cooldowns"
                            && v.constraint == crate::TableConstraint::Check(crate::SchemaCheck::UntilIsSeconds)
                            && v.seq == Some(1)
                ),
                "{start_err:?}"
            );
            let start_seq: i64 = store
                .conn
                .query_row(
                    "INSERT INTO provider_lift_probes
                        (kind, probe, run_id, effect_id, site, rounds, provider, route,
                         cleared_through_seq, started_at)
                     VALUES ('start', 'p-1', 'run-a', 'eff', '', 1, 'claude', 'first', 1, 90)
                     RETURNING seq",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
                     VALUES ('answer', ?1, 95)",
                    [start_seq],
                )
                .unwrap();
        }
        let text = "the journal's provider_cooldowns row 1 violates until_is_seconds";
        assert_all_readers_refuse(&mut store, now, false, text, |e| {
            matches!(
                e,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == "provider_cooldowns"
                        && v.constraint == crate::TableConstraint::Check(crate::SchemaCheck::UntilIsSeconds)
                        && v.seq == Some(1)
            )
        });
    }
}

/// D-C: BLOB or empty `provider` and `route` columns on candidate cool-downs
/// refuse every in-force reader by name (`CooldownRow { seq }`).
#[test]
fn malformed_cooldown_provider_or_route_refuses_every_reader() {
    for (col, bad) in [
        ("provider", Value::Blob(b"claude".to_vec())),
        ("provider", Value::Text(String::new())),
        ("route", Value::Blob(b"first".to_vec())),
        ("route", Value::Text(String::new())),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        planted_run(&store, "run-b");
        let ev = store
            .append_next("run-b", EventType::EffectFailed, json!({}), None, None)
            .unwrap();
        let prov = if col == "provider" {
            bad.clone()
        } else {
            Value::Text("claude".into())
        };
        let route = if col == "route" {
            bad
        } else {
            Value::Text("first".into())
        };
        store
            .conn
            .execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO provider_cooldowns
                    (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
                 VALUES ('run-b', ?1, '', ?2, ?3, ?4, 'bad', 1, 50)",
                rusqlite::params![ev.seq as i64, prov, route, at(3600).unix_timestamp()],
            )
            .unwrap();
        store
            .conn
            .execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
        if matches!(&prov, Value::Text(t) if t.is_empty())
            || matches!(&route, Value::Text(t) if t.is_empty())
        {
            let check = if col == "provider" {
                crate::SchemaCheck::ProviderNamed
            } else {
                crate::SchemaCheck::RouteNamed
            };
            let text = format!("the journal's provider_cooldowns row 1 violates {check}");
            assert_all_readers_refuse(&mut store, at(60), false, &text, |e| {
                matches!(
                    e,
                    StoreError::Queue(QueueRefusal::TableConstraint(v))
                        if v.table == "provider_cooldowns"
                            && v.constraint == crate::TableConstraint::Check(check)
                            && v.seq == Some(1)
                )
            });
        } else {
            let text = "the journal's provider cool-down 1 records a field it cannot read";
            assert_all_readers_refuse(&mut store, at(60), false, text, |e| {
                matches!(e, StoreError::Queue(QueueRefusal::CooldownRow { seq: 1 }))
            });
        }
    }
}

/// A valid history of several starts (both lifted and unlifted) and answers on
/// two routes still clears each route to its highest answered snapshot.
#[test]
fn a_valid_multi_route_probe_history_clears_each_route_to_its_highest_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "f-1");
    let s1 = store
        .start_probe(
            &ProbeStart {
                probe: "p-f1",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(1),
        )
        .unwrap();
    append_cooling(&mut store, "run-b", "claude", "second", at(3600), "s-2");
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "f-3");

    let grant = store
        .grant_lifts(
            &[NewLiftGrant {
                command_id: "cmd-1",
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 2,
                probe: "tok-f2",
                provider: "claude",
                route: "first",
                until_at: at(3600),
                operator: "op",
                reason: "recover",
            }],
            at(2),
        )
        .unwrap()[0];
    let s2 = store
        .start_probe(
            &ProbeStart {
                probe: "tok-f2",
                lift: Some(grant),
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 2,
                provider: "claude",
                route: "first",
            },
            at(3),
        )
        .unwrap();
    let s3 = store
        .start_probe(
            &ProbeStart {
                probe: "p-s1",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "second",
            },
            at(4),
        )
        .unwrap();
    append_cooling(&mut store, "run-b", "claude", "second", at(3600), "s-4");

    assert_eq!(s1.cleared_through_seq, 1);
    assert_eq!(s2.cleared_through_seq, 3);
    // Answer the higher-snapshot start before the lower-snapshot start on the
    // same route so last-answer-wins fails while max-snapshot still clears f-3.
    store.answer_probe(s2.id, at(5)).unwrap();
    store.answer_probe(s1.id, at(6)).unwrap();
    store.answer_probe(s3.id, at(7)).unwrap();

    let in_force = store.cooldowns_in_force(at(60)).unwrap();
    let reasons: Vec<&str> = in_force.iter().map(|c| c.reason.as_str()).collect();
    assert_eq!(reasons, vec!["s-4"]);
    assert!(store.cooldown("claude", "first", at(60)).unwrap().is_none());
    assert!(matches!(
        store.cooldown("claude", "second", at(60)).unwrap(),
        Some(crate::CooldownAggregate::Ordinary(end)) if end.reason == "s-4"
    ));
}

/// A lifted `'start'` referencing a missing grant refuses `LiftProbeGrant`, and
/// one referencing an unreadable grant (empty `operator`) refuses `LiftRow`
/// through D-G before clearing anything.
#[test]
fn a_lifted_start_with_missing_or_malformed_grant_refuses_every_reader() {
    // Missing grant (FK bypassed).
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");
    let seq = plant_probe_override(&store, start_defaults(), "lift", Value::Integer(99));
    let text = format!(
        "the journal's provider_lift_probes row {seq} violates foreign key to provider_lifts"
    );
    assert_eq!(
        store
            .answer_probe(ProbeStartId(seq), at(10))
            .unwrap_err()
            .to_string(),
        text
    );
    store.conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at) VALUES ('answer', ?1, ?2)",
        rusqlite::params![seq, at(10).unix_timestamp()],
    ).unwrap();
    assert_all_readers_refuse(&mut store, at(60), true, &text, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == "provider_lift_probes"
                    && v.constraint == crate::TableConstraint::ForeignKey(crate::ForeignKeyParent::ProviderLifts)
                    && v.seq == Some(seq)
        )
    });

    // Malformed grant (empty operator) referenced by an otherwise valid start.
    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    planted_run(&store2, "run-b");
    append_cooling(&mut store2, "run-b", "claude", "first", at(3600), "held");
    store2
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    store2
        .conn
        .execute(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'run-a', 'eff', '', 1, 'p-1', 'claude', 'first', ?1, '', 'why', ?2)",
            rusqlite::params![at(3600).unix_timestamp(), at(0).unix_timestamp()],
        )
        .unwrap();
    store2
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    let seq2 = plant_probe_override(&store2, start_defaults(), "lift", Value::Integer(1));
    let text2 = "the journal's provider_lifts row 1 violates lift_operator_named";
    assert_eq!(
        store2
            .answer_probe(ProbeStartId(seq2), at(10))
            .unwrap_err()
            .to_string(),
        text2
    );
    store2.conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at) VALUES ('answer', ?1, ?2)",
        rusqlite::params![seq2, at(10).unix_timestamp()],
    ).unwrap();
    assert_all_readers_refuse(&mut store2, at(60), true, text2, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == "provider_lifts" && v.seq == Some(1)
        )
    });
}
