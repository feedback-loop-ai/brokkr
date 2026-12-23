//! The realm a launch selected, read once (decision 0152 rulings 1 and 2).

use serde_json::json;

use super::realm_of_payload;

#[test]
fn a_launch_selects_the_realm_its_pin_names_and_no_other() {
    let read = |launch: serde_json::Value| realm_of_payload(&launch.to_string()).unwrap();
    let pinned = json!({"realm": "alpha", "source": "realms.json", "digest": "d"});
    let launch = |map| json!({"encoding": "v1", "feature": "f", "map": map});
    assert_eq!(
        read(launch(json!({"ambient": pinned}))).as_deref(),
        Some("alpha")
    );
    assert_eq!(
        read(launch(json!({"named": pinned}))).as_deref(),
        Some("alpha")
    );
    assert_eq!(read(launch(json!({"named": {"realm": null}}))), None);
    assert_eq!(read(launch(json!("unmapped"))), None);
    assert_eq!(read(launch(json!({"named": {"realm": 42}}))), None);
    assert_eq!(read(json!({"feature": "no map"})), None);
    assert_eq!(realm_of_payload("launch 1"), Ok(None));
}

#[test]
fn backfill_reports_place_renumbering_errors() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = crate::Store::open(&db).unwrap();
    let by = crate::Attribution {
        operator: "tester",
        reason: "seed queue entry for backfill error test",
    };
    let entry = crate::NewEntry {
        payload: "launch 1",
        priority: 0,
        waits: &[],
    };
    store.queue_add(entry, by).unwrap();

    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER block_place_renumber
             BEFORE UPDATE OF position ON queue_entries
             BEGIN SELECT RAISE(ABORT, 'place renumber refused'); END;",
    )
    .unwrap();

    let error = super::backfill(&conn).unwrap_err();
    assert!(
        matches!(
            error,
            crate::StoreError::Sqlite(rusqlite::Error::SqliteFailure(failure, _))
                if failure.code == rusqlite::ErrorCode::ConstraintViolation
                    && failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER
        ),
        "{error:?}"
    );
}
