//! Typed decoder tests for lift grants (D-G), probe rows (D-P), and
//! cool-down candidates (D-C) (decision 0106 ruling 3, slice 0106c1).

use rusqlite::types::Value;

use crate::queue::judged::tests::support::{at_epoch as at, make_start, open_store, with_pragmas};
use crate::queue::QueueRefusal;
use crate::{LiftId, ProbeStart, Store, StoreError};

fn start_for(lift: i64) -> ProbeStart<'static> {
    make_start("tok-1", Some(LiftId(lift)), "run-a", "eff-1")
}

fn assert_grant_readers_refuse(
    store: &mut Store,
    seq: i64,
    check_list: bool,
    expected_text: Option<&str>,
    label: &str,
    pred: impl Fn(&QueueRefusal) -> bool,
) {
    let mut errors = vec![(
        "start_probe",
        store.start_probe(&start_for(seq), at(10)).unwrap_err(),
    )];
    if check_list {
        errors.push((
            "unconsumed_lifts",
            store.unconsumed_lifts("run-a", "eff-1").unwrap_err(),
        ));
    }
    for (ctx, err) in errors {
        if let Some(want) = expected_text {
            assert_eq!(err.to_string(), want, "{label} {ctx}: {err:?}");
        }
        assert!(
            matches!(&err, StoreError::Queue(r) if pred(r)),
            "{label} {ctx}: {err:?}"
        );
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
    with_pragmas(&store.conn, true, true, |conn| {
        conn.query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             RETURNING seq",
            rusqlite::params_from_iter(values),
            |row| row.get(0),
        )
        .unwrap()
    })
}

/// HIGH 6: a grant with an empty `operator` refuses by name (`LiftRow`) through
/// both `unconsumed_lifts` and `start_probe`, and records no consumption.
#[test]
fn a_grant_with_an_empty_operator_refuses_listing_and_consumption() {
    let (_dir, _path, mut store) = open_store(&["run-a"]);

    let seq = plant_grant_override(&store, "operator", Value::Text(String::new()));
    let expected = format!("the journal's provider_lifts row {seq} violates lift_operator_named");

    assert_grant_readers_refuse(
        &mut store,
        seq,
        true,
        Some(&expected),
        "empty-operator",
        |r| matches!(r, QueueRefusal::TableConstraint(v) if v.table == "provider_lifts" && v.seq == Some(seq)),
    );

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
        let (_dir, _path, mut store) = open_store(&["run-a"]);

        let seq = plant_grant_override(&store, "rounds", bad_rounds);
        assert_grant_readers_refuse(
            &mut store,
            seq,
            true,
            None,
            label,
            |r| matches!(r, QueueRefusal::TableConstraint(v) if v.table == "provider_lifts" && v.seq == Some(seq)),
        );
    }
}

/// Every `provider_lifts` column is decoded by storage class and DDL CHECK:
/// empty named text, BLOB text, non-text `site`, invalid `rounds`, and
/// non-integer instants refuse by name (`LiftRow` / `LiftTime`) through
/// `start_probe` (and `unconsumed_lifts` when the filter matches) and never
/// escape as `StoreError::Sqlite`.
#[test]
fn every_grant_column_refuses_wrong_storage_class_or_check_by_name() {
    let row_cases: [(&str, &str, Value, bool); 14] = [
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
        ("until_real", "until_at", Value::Real(99.5), true),
        ("recorded_real", "recorded_at", Value::Real(99.5), true),
    ];

    for (label, col, bad, reachable_by_list) in row_cases {
        let (_dir, _path, mut store) = open_store(&["run-a"]);
        let seq = plant_grant_override(&store, col, bad);
        assert_grant_readers_refuse(
            &mut store,
            seq,
            reachable_by_list,
            None,
            label,
            |r| matches!(r, QueueRefusal::TableConstraint(v) if v.table == "provider_lifts" && v.seq == Some(seq)),
        );
    }
}
