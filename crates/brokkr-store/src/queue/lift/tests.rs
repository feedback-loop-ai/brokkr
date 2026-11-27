//! Queue storage version 8 (decision 0106 ruling 3, slice 0106c1): the two
//! append-only lift tables, their guards, and migration from every older
//! queue version.

use rusqlite::Connection;

use super::{
    LIFT_ANSWER_INDEX, LIFT_CONSUMED_INDEX, LIFT_PROBE_TABLE, LIFT_START_INDEX, LIFT_TABLE,
};
use crate::queue::storage::{
    queue_intact, queue_schema, QUEUE_SCHEMA, QUEUE_SCHEMA_V1, QUEUE_SCHEMA_V2, QUEUE_SCHEMA_V3,
    QUEUE_SCHEMA_V4, QUEUE_SCHEMA_V5, QUEUE_SCHEMA_V6, QUEUE_SCHEMA_V7,
};
use crate::queue::QueueRefusal;
use crate::{Store, StoreError};

/// Every lift-table SQLite object installed by version 8, in name order.
const LIFT_OBJECTS: [&str; 9] = [
    LIFT_PROBE_TABLE,
    LIFT_ANSWER_INDEX,
    "provider_lift_probes_append_only_delete",
    "provider_lift_probes_append_only_update",
    LIFT_CONSUMED_INDEX,
    LIFT_START_INDEX,
    LIFT_TABLE,
    "provider_lifts_append_only_delete",
    "provider_lifts_append_only_update",
];

fn lift_objects(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE name LIKE 'provider_lift%' ORDER BY name")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn planted_run(store: &Store, run_id: &str) {
    crate::test_support::plant_run(&store.conn, run_id, "{}").unwrap();
}

/// Every older queue version (1 through 7) migrates to version 8 on its next
/// writable open, gaining `provider_lifts`, `provider_lift_probes`, all four
/// append-only triggers and all three unique partial indexes.
#[test]
fn the_queue_migrates_to_version_8_with_the_lift_tables() {
    let cases = [
        (
            QUEUE_SCHEMA_V1,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             DROP TABLE probe_holds;
             DROP TABLE tree_sweeps;
             DROP TABLE seat_trees;
             DROP TABLE provider_cooldowns;
             DROP TABLE dispatch_settings;
             DROP TABLE dispatch_holders;
             DROP TABLE queue_refusals;
             DROP TABLE queue_claims;
             DROP TABLE queue_pins;
             DROP TABLE queue_latches;
             UPDATE meta SET value = '1' WHERE key = 'queue_schema';",
        ),
        (
            QUEUE_SCHEMA_V2,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             DROP TABLE probe_holds;
             DROP TABLE tree_sweeps;
             DROP TABLE seat_trees;
             DROP TABLE provider_cooldowns;
             DROP TABLE dispatch_settings;
             DROP TABLE dispatch_holders;
             DROP TABLE queue_refusals;
             DROP TABLE queue_claims;
             UPDATE meta SET value = '2' WHERE key = 'queue_schema';",
        ),
        (
            QUEUE_SCHEMA_V3,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             DROP TABLE probe_holds;
             DROP TABLE tree_sweeps;
             DROP TABLE seat_trees;
             DROP TABLE provider_cooldowns;
             UPDATE meta SET value = '3' WHERE key = 'queue_schema';",
        ),
        (
            QUEUE_SCHEMA_V4,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             DROP TABLE probe_holds;
             DROP TABLE tree_sweeps;
             DROP TABLE seat_trees;
             ALTER TABLE provider_cooldowns DROP COLUMN held;
             ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
             UPDATE meta SET value = '4' WHERE key = 'queue_schema';",
        ),
        (
            QUEUE_SCHEMA_V5,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             DROP TABLE probe_holds;
             DROP TABLE tree_sweeps;
             ALTER TABLE provider_cooldowns DROP COLUMN held;
             ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
             UPDATE meta SET value = '5' WHERE key = 'queue_schema';",
        ),
        (
            QUEUE_SCHEMA_V6,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             DROP TABLE probe_holds;
             ALTER TABLE provider_cooldowns DROP COLUMN held;
             ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
             UPDATE meta SET value = '6' WHERE key = 'queue_schema';",
        ),
        (
            QUEUE_SCHEMA_V7,
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             UPDATE meta SET value = '7' WHERE key = 'queue_schema';",
        ),
    ];

    for (version, downgrade) in cases {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forge.db");
        let store = Store::open(&path).unwrap();
        store.conn.execute_batch(downgrade).unwrap();
        assert_eq!(queue_schema(&store.conn).unwrap(), Some(version));
        assert!(!queue_intact(&store.conn).unwrap(), "v{version}");
        assert_eq!(
            lift_objects(&store.conn),
            Vec::<String>::new(),
            "v{version}"
        );
        drop(store);

        let migrated = Store::open(&path).unwrap();
        assert_eq!(
            queue_schema(&migrated.conn).unwrap(),
            Some(QUEUE_SCHEMA),
            "v{version}"
        );
        assert!(queue_intact(&migrated.conn).unwrap(), "v{version}");
        assert_eq!(lift_objects(&migrated.conn), LIFT_OBJECTS, "v{version}");
    }
}

/// Dropping any of version 8's triggers or unique partial indexes makes
/// `queue_intact` false and is repaired on the next writable open; dropping
/// either table is refused by name (`TableLost`) rather than recreated empty.
#[test]
fn a_lost_lift_guard_is_repaired_and_a_lost_lift_table_refused() {
    let dir = tempfile::tempdir().unwrap();
    for surgery in [
        "DROP TRIGGER provider_lifts_append_only_update",
        "DROP TRIGGER provider_lifts_append_only_delete",
        "DROP TRIGGER provider_lift_probes_append_only_update",
        "DROP TRIGGER provider_lift_probes_append_only_delete",
        "DROP INDEX provider_lift_probes_start_once",
        "DROP INDEX provider_lift_probes_lift_once",
        "DROP INDEX provider_lift_probes_answer_once",
    ] {
        let path = dir.path().join("guard.db");
        let store = Store::open(&path).unwrap();
        store.conn.execute_batch(surgery).unwrap();
        assert!(!queue_intact(&store.conn).unwrap(), "{surgery}");
        drop(store);

        let repaired = Store::open(&path).unwrap();
        assert!(queue_intact(&repaired.conn).unwrap(), "{surgery}");
        assert_eq!(lift_objects(&repaired.conn), LIFT_OBJECTS, "{surgery}");
    }

    for (lose, table) in [
        (
            "DROP TABLE provider_lift_probes; DROP TABLE provider_lifts;",
            LIFT_TABLE,
        ),
        ("DROP TABLE provider_lift_probes", LIFT_PROBE_TABLE),
    ] {
        let path = dir.path().join(format!("lost-{table}.db"));
        let store = Store::open(&path).unwrap();
        store.conn.execute_batch(lose).unwrap();
        drop(store);

        let refused = match Store::open(&path).err().expect("refused") {
            StoreError::Queue(refused) => refused,
            other => panic!("not a queue refusal: {other}"),
        };
        assert_eq!(refused, QueueRefusal::TableLost { table });
    }
}

/// Both `provider_lifts` and `provider_lift_probes` reject UPDATE and DELETE
/// via their append-only triggers, and CHECK constraints reject mismatched
/// start/answer columns.
#[test]
fn the_lift_tables_are_append_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");

    store
        .conn
        .execute(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('cmd-1', 'run-a', 'eff-1', '', 1, 'tok-1', 'claude', 'first',
                     1000, 'op', 'recover', 900)",
            [],
        )
        .unwrap();
    let lift_seq: i64 = store
        .conn
        .query_row("SELECT seq FROM provider_lifts", [], |row| row.get(0))
        .unwrap();

    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'tok-1', ?1, 'run-a', 'eff-1', '', 1, 'claude', 'first', 0, 910)",
            [lift_seq],
        )
        .unwrap();
    let start_seq: i64 = store
        .conn
        .query_row(
            "SELECT seq FROM provider_lift_probes WHERE kind = 'start'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, 920)",
            [start_seq],
        )
        .unwrap();

    for (sql, expected) in [
        (
            "UPDATE provider_lifts SET reason = 'edited'",
            "provider lifts are append-only",
        ),
        (
            "DELETE FROM provider_lifts",
            "provider lifts are append-only",
        ),
        (
            "UPDATE provider_lift_probes SET answered_at = 999",
            "provider lift probes are append-only",
        ),
        (
            "DELETE FROM provider_lift_probes",
            "provider lift probes are append-only",
        ),
    ] {
        let err = store.conn.execute(sql, []).unwrap_err();
        assert_eq!(err.to_string(), expected, "{sql}");
    }

    // CHECK constraints tie columns to kind: an answer carries no snapshot and
    // a start carries no start_seq.
    let answer_with_snapshot = store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes
                (kind, cleared_through_seq, start_seq, answered_at)
             VALUES ('answer', 1, ?1, 925)",
            [start_seq],
        )
        .unwrap_err();
    assert!(
        answer_with_snapshot
            .to_string()
            .contains("lift_probe_columns_match_kind"),
        "{answer_with_snapshot}"
    );

    let start_with_start_seq = store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at, start_seq)
             VALUES ('start', 'tok-2', 'run-a', 'eff-1', '', 2, 'claude', 'first', 0, 930, ?1)",
            [start_seq],
        )
        .unwrap_err();
    assert!(
        start_with_start_seq
            .to_string()
            .contains("lift_probe_columns_match_kind"),
        "{start_with_start_seq}"
    );
}

mod clearing;
mod decode;
mod probe_decode;
mod writers;

/// A version-8 journal that has lost one of `provider_lift_probes`'s three
/// unique partial indexes and holds duplicate rows refuses its next writable
/// open by name rather than failing on SQLite's `CREATE UNIQUE INDEX` text.
#[test]
fn a_lost_lift_unique_index_over_a_duplicate_refuses_by_name() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Lost provider_lift_probes_lift_once with two starts naming the same lift.
    let lift_path = dir.path().join("dup-lift.db");
    let store = Store::open(&lift_path).unwrap();
    planted_run(&store, "run-a");
    store
        .conn
        .execute_batch(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'run-a', 'eff-1', '', 1, 'tok-1', 'claude', 'first',
                     1000, 'op', 'why', 900);
             DROP INDEX provider_lift_probes_lift_once;
             INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'tok-1', 1, 'run-a', 'eff-1', '', 1, 'claude', 'first', 0, 910),
                    ('start', 'tok-2', 1, 'run-a', 'eff-1', '', 2, 'claude', 'first', 0, 911);",
        )
        .unwrap();
    drop(store);
    let err = Store::open(&lift_path).err().expect("refused");
    assert_eq!(
        err.to_string(),
        "the journal's provider lift probes consume lift grant 1 more than once; the lost unique \
         index is not rebuilt over them"
    );
    assert!(matches!(
        err,
        StoreError::Queue(QueueRefusal::LiftProbeConsumedDuplicate { lift: 1 })
    ));

    // 2. Lost provider_lift_probes_start_once with two starts for one (probe, site, rounds).
    let start_path = dir.path().join("dup-start.db");
    let store = Store::open(&start_path).unwrap();
    planted_run(&store, "run-a");
    store
        .conn
        .execute_batch(
            "DROP INDEX provider_lift_probes_start_once;
             INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-dup', 'run-a', 'eff-1', 's1', 2, 'claude', 'first', 0, 910),
                    ('start', 'p-dup', 'run-a', 'eff-1', 's1', 2, 'claude', 'first', 0, 911);",
        )
        .unwrap();
    drop(store);
    let err = Store::open(&start_path).err().expect("refused");
    let expected = QueueRefusal::LiftProbeStartDuplicate(Box::new(crate::StartedProbeKey {
        probe: "p-dup".into(),
        site: "s1".into(),
        rounds: 2,
    }));
    assert_eq!(
        err.to_string(),
        "the journal's provider lift probes hold probe 'p-dup' site 's1' round 2 more than once; \
         the lost unique index is not rebuilt over them"
    );
    assert!(matches!(err, StoreError::Queue(r) if r == expected));

    // 3. Lost provider_lift_probes_answer_once with two answers for one start_seq.
    let ans_path = dir.path().join("dup-answer.db");
    let store = Store::open(&ans_path).unwrap();
    planted_run(&store, "run-a");
    store
        .conn
        .execute_batch(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-1', 'run-a', 'eff-1', '', 1, 'claude', 'first', 0, 910);
             DROP INDEX provider_lift_probes_answer_once;
             INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', 1, 920), ('answer', 1, 921);",
        )
        .unwrap();
    drop(store);
    let err = Store::open(&ans_path).err().expect("refused");
    assert_eq!(
        err.to_string(),
        "the journal's provider lift probes answer start 1 more than once; the lost unique index \
         is not rebuilt over them"
    );
    assert!(matches!(
        err,
        StoreError::Queue(QueueRefusal::LiftProbeAnswerDuplicate { start_seq: 1 })
    ));
}
