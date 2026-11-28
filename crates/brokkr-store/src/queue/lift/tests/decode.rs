//! Typed decoder tests for lift grants (D-G), probe rows (D-P), and
//! cool-down candidates (D-C) (decision 0106 ruling 3, slice 0106c1).

use rusqlite::types::Value;
use time::OffsetDateTime;

use crate::queue::QueueRefusal;
use crate::{LiftId, ProbeStart, Store, StoreError};

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000 + seconds).unwrap()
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

fn start_for(lift: i64) -> ProbeStart<'static> {
    ProbeStart {
        probe: "tok-1",
        lift: Some(LiftId(lift)),
        run_id: "run-a",
        effect_id: "eff-1",
        site: "",
        rounds: 1,
        provider: "claude",
        route: "first",
    }
}

fn plant_grant_override(store: &Store, column: &str, value: Value) -> i64 {
    let cols = [
        ("command_id", Value::Text("cmd-1".into())),
        ("run_id", Value::Text("run-a".into())),
        ("effect_id", Value::Text("eff-1".into())),
        ("site", Value::Text(String::new())),
        ("rounds", Value::Integer(1)),
        ("probe", Value::Text("tok-1".into())),
        ("provider", Value::Text("claude".into())),
        ("route", Value::Text("first".into())),
        ("until_at", Value::Integer(at(3600).unix_timestamp())),
        ("operator", Value::Text("op".into())),
        ("reason", Value::Text("why".into())),
        ("recorded_at", Value::Integer(at(0).unix_timestamp())),
    ];
    let values: Vec<Value> = cols
        .into_iter()
        .map(|(name, default)| {
            if name == column {
                value.clone()
            } else {
                default
            }
        })
        .collect();
    store
        .conn
        .execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             RETURNING seq",
            rusqlite::params_from_iter(values),
            |row| row.get(0),
        )
        .unwrap();
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;")
        .unwrap();
    seq
}

/// HIGH 6: a grant with an empty `operator` refuses by name (`LiftRow`) through
/// both `unconsumed_lifts` and `start_probe`, and records no consumption.
#[test]
fn a_grant_with_an_empty_operator_refuses_listing_and_consumption() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    let seq = plant_grant_override(&store, "operator", Value::Text(String::new()));
    let expected = format!(
        "the journal's provider_lifts row {seq} violates CHECK constraint failed in provider_lifts"
    );

    let list_err = store.unconsumed_lifts("run-a", "eff-1").unwrap_err();
    assert_eq!(list_err.to_string(), expected);
    assert!(matches!(
        &list_err,
        StoreError::Queue(QueueRefusal::TableConstraint(v))
            if v.table == "provider_lifts" && v.seq == Some(seq)
    ));

    let consume_err = store.start_probe(&start_for(seq), at(10)).unwrap_err();
    assert_eq!(consume_err.to_string(), expected);
    assert!(matches!(
        &consume_err,
        StoreError::Queue(QueueRefusal::TableConstraint(v))
            if v.table == "provider_lifts" && v.seq == Some(seq)
    ));

    let probe_count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM provider_lift_probes", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(probe_count, 0, "malformed grant must record no consumption");
}

/// Grant `rounds` of `-1`, `0`, text, or real refuse by name (`LiftRow`)
/// through both `unconsumed_lifts` and `start_probe` rather than wrapping via
/// `as u64`.
#[test]
fn grant_rounds_below_one_or_non_integer_refuse_by_name() {
    let cases = [
        ("negative", Value::Integer(-1)),
        ("zero", Value::Integer(0)),
        ("text", Value::Text("one".into())),
        ("real", Value::Real(1.5)),
    ];
    for (label, bad_rounds) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");

        let seq = plant_grant_override(&store, "rounds", bad_rounds);
        for err in [
            store.unconsumed_lifts("run-a", "eff-1").unwrap_err(),
            store.start_probe(&start_for(seq), at(10)).unwrap_err(),
        ] {
            assert!(
                matches!(
                    &err,
                    StoreError::Queue(QueueRefusal::TableConstraint(v))
                        if v.table == "provider_lifts" && v.seq == Some(seq)
                ),
                "{label}: {err:?}"
            );
        }
    }
}

/// Every `provider_lifts` column is decoded by storage class and DDL CHECK:
/// empty named text, BLOB text, non-text `site`, invalid `rounds`, and
/// non-integer instants refuse by name (`LiftRow` / `LiftTime`) through
/// `start_probe` (and `unconsumed_lifts` when the filter matches) and never
/// escape as `StoreError::Sqlite`.
#[test]
fn every_grant_column_refuses_wrong_storage_class_or_check_by_name() {
    let row_cases: [(&str, &str, Value, bool); 12] = [
        (
            "command_empty",
            "command_id",
            Value::Text(String::new()),
            true,
        ),
        (
            "command_blob",
            "command_id",
            Value::Blob(b"cmd".to_vec()),
            true,
        ),
        ("run_empty", "run_id", Value::Text(String::new()), false),
        ("run_blob", "run_id", Value::Blob(b"run-a".to_vec()), false),
        (
            "effect_empty",
            "effect_id",
            Value::Text(String::new()),
            false,
        ),
        ("site_blob", "site", Value::Blob(b"s".to_vec()), true),
        ("probe_blob", "probe", Value::Blob(b"tok-1".to_vec()), true),
        (
            "provider_empty",
            "provider",
            Value::Text(String::new()),
            true,
        ),
        (
            "provider_blob",
            "provider",
            Value::Blob(b"claude".to_vec()),
            true,
        ),
        ("route_empty", "route", Value::Text(String::new()), true),
        (
            "operator_blob",
            "operator",
            Value::Blob(b"op".to_vec()),
            true,
        ),
        ("reason_empty", "reason", Value::Text(String::new()), true),
    ];

    for (label, col, bad, reachable_by_list) in row_cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        let seq = plant_grant_override(&store, col, bad);

        let expect_constraint = label.ends_with("_empty") || col == "run_id";
        let check = |err: &StoreError, ctx: &str| {
            if expect_constraint {
                assert!(
                    matches!(
                        err,
                        StoreError::Queue(QueueRefusal::TableConstraint(v))
                            if v.table == "provider_lifts" && v.seq == Some(seq)
                    ),
                    "{label} {ctx}: {err:?}"
                );
            } else {
                assert!(
                    matches!(err, StoreError::Queue(QueueRefusal::LiftRow { seq: got }) if *got == seq),
                    "{label} {ctx}: {err:?}"
                );
            }
        };
        let err = store.start_probe(&start_for(seq), at(10)).unwrap_err();
        check(&err, "start_probe");
        if reachable_by_list {
            let list_err = store.unconsumed_lifts("run-a", "eff-1").unwrap_err();
            check(&list_err, "unconsumed_lifts");
        }
    }

    for (label, col, bad) in [
        ("until_real", "until_at", Value::Real(99.5)),
        ("recorded_real", "recorded_at", Value::Real(99.5)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        let seq = plant_grant_override(&store, col, bad);
        for err in [
            store.unconsumed_lifts("run-a", "eff-1").unwrap_err(),
            store.start_probe(&start_for(seq), at(10)).unwrap_err(),
        ] {
            assert!(
                matches!(
                    &err,
                    StoreError::Queue(QueueRefusal::TableConstraint(v))
                        if v.table == "provider_lifts" && v.seq == Some(seq)
                ),
                "{label}: {err:?}"
            );
        }
    }
}
