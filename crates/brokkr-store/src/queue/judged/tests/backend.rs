//! Per-backend judged read proof tests (decision 0106 addendum, 2026-11-29, #1035;
//! decision 0128).
//!
//! Proves that:
//! - `queue.db` (`SqliteCoordinationStore`) holds the v8 lift tables and canonical
//!   `provider_cooldowns` schema, enforces duties 1, 2 (without the two journal FKs),
//!   3, and 4 on `provider_cooldowns`, and never reads `provider_lifts` or
//!   `provider_lift_probes` (so nothing clears a cool-down in split mode);
//! - the monolith (`Store`) still refuses an orphan cool-down by name and refuses
//!   (never degrades) when `runs` is dropped.

use rusqlite::{params, Connection};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::{append_cooling, at, planted_run};
use crate::ports::{CoordinationStore, SqliteCoordinationStore};
use crate::queue::judged::{canonical, read_table_objects, Backend};
use crate::queue::lift::{LIFT_PROBE_TABLE, LIFT_TABLE};
use crate::queue::storage::{COOLDOWN_TABLE, MIGRATION_QUEUE_V4};
use crate::queue::{
    cooldowns_in_force_conn, ForeignKeyParent, QueueRefusal, SchemaCheck, SchemaDriftKind,
    SchemaObjectKind, TableConstraint, TableConstraintViolation,
};
use crate::{NewLiftGrant, ProbeStart, Store, StoreError};

fn rfc3339(ts: OffsetDateTime) -> String {
    ts.format(&Rfc3339).unwrap()
}

fn open_coord(dir: &tempfile::TempDir, name: &str) -> (SqliteCoordinationStore, Connection) {
    let path = dir.path().join(name);
    let coord = SqliteCoordinationStore::open(&path).unwrap();
    let raw = Connection::open(&path).unwrap();
    raw.pragma_update(None, "foreign_keys", "OFF").unwrap();
    (coord, raw)
}

fn insert_valid_cooldown(raw: &Connection, seq: i64, run_id: &str, event_seq: i64, now: i64) {
    raw.execute(
        "INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at)
         VALUES (?1, ?2, ?3, '', 'claude', 'first', ?4, '429 rate limited', 3600, 1, ?5)",
        params![seq, run_id, event_seq, now + 3600, now],
    )
    .unwrap();
}

fn plant_clearing_lift_rows(raw: &Connection, now_s: i64) {
    raw.execute(
        "INSERT INTO provider_lifts
            (seq, command_id, run_id, effect_id, site, rounds, probe,
             provider, route, until_at, operator, reason, recorded_at)
         VALUES (1, 'cmd-1', 'run-a', 'eff-1', '', 1, 'tok-1',
                 'claude', 'first', ?1, 'op', 'lift', ?2)",
        params![now_s + 3600, now_s + 10],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO provider_lift_probes
            (seq, kind, probe, lift, run_id, effect_id, site, rounds,
             provider, route, cleared_through_seq, started_at)
         VALUES (1, 'start', 'tok-1', 1, 'run-a', 'eff-1', '', 1,
                 'claude', 'first', 1, ?1)",
        params![now_s + 20],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at)
         VALUES (2, 'answer', 1, ?1)",
        params![now_s + 30],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO provider_lift_probes
            (seq, kind, probe, lift, run_id, effect_id, site, rounds,
             provider, route, cleared_through_seq, started_at)
         VALUES (3, 'start', 'probe-plain', NULL, 'run-a', 'eff-1', '', 2,
                 'claude', 'first', 1, ?1)",
        params![now_s + 40],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at)
         VALUES (4, 'answer', 3, ?1)",
        params![now_s + 50],
    )
    .unwrap();
}

fn assert_monolith_clears_same_probe(dir: &tempfile::TempDir, read_at: OffsetDateTime) {
    let mut mono = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&mono, "run-a");
    append_cooling(
        &mut mono,
        "run-a",
        "claude",
        "first",
        at(3600),
        "429 rate limited",
    );
    let ids = mono
        .grant_lifts(
            &[NewLiftGrant {
                command_id: "cmd-1",
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                probe: "tok-1",
                provider: "claude",
                route: "first",
                until_at: at(3600),
                operator: "op",
                reason: "lift",
            }],
            at(10),
        )
        .unwrap();
    let started = mono
        .start_probe(
            &ProbeStart {
                probe: "tok-1",
                lift: Some(ids[0]),
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(20),
        )
        .unwrap();
    assert_eq!(started.cleared_through_seq, 1);
    mono.answer_probe(started.id, at(30)).unwrap();
    assert!(mono.cooldowns_in_force(read_at).unwrap().is_empty());
}

/// On `queue.db`, `migrate_queue` creates the v8 lift tables and canonical
/// `provider_cooldowns` schema without `runs`/`events`. Even when lift grant,
/// start, and answer rows that clear the same cool-down on the monolith are
/// present (or when lift tables are dropped), `active_cooldowns` never reads
/// the lift tables and keeps the cool-down in force.
#[test]
fn queue_db_holds_v8_lift_tables_and_never_clears_a_cooldown_in_force() {
    let dir = tempfile::tempdir().unwrap();
    let (coord, raw) = open_coord(&dir, "queue.db");
    let schemas = canonical();

    assert_eq!(
        read_table_objects(&raw, COOLDOWN_TABLE).unwrap(),
        schemas.cooldowns_v7
    );
    assert_eq!(
        read_table_objects(&raw, LIFT_TABLE).unwrap(),
        schemas.lifts_v8
    );
    assert_eq!(
        read_table_objects(&raw, LIFT_PROBE_TABLE).unwrap(),
        schemas.probes_v8
    );
    let journal_tables: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema
             WHERE type = 'table' AND name IN ('runs', 'events')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(journal_tables, 0);

    let now_s = at(0).unix_timestamp();
    let read_at = OffsetDateTime::from_unix_timestamp(now_s + 60).unwrap();
    let read_at_str = rfc3339(read_at);

    insert_valid_cooldown(&raw, 1, "run-a", 1, now_s);
    assert_eq!(coord.active_cooldowns(&read_at_str).unwrap().len(), 1);

    plant_clearing_lift_rows(&raw, now_s);

    let active = coord.active_cooldowns(&read_at_str).unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].provider, "claude");
    assert_eq!(active[0].route, "first");
    assert_eq!(active[0].reason, "429 rate limited");
    assert_eq!(active[0].until_at.unix_timestamp(), now_s + 3600);

    raw.execute_batch("DROP TABLE provider_lift_probes; DROP TABLE provider_lifts;")
        .unwrap();
    assert_eq!(coord.active_cooldowns(&read_at_str).unwrap().len(), 1);

    assert_monolith_clears_same_probe(&dir, read_at);
}

/// On `queue.db`, `provider_cooldowns` holds duties 1 (canonical schema) and 2
/// (CHECK/NOT NULL without the two journal foreign keys), while an orphan row
/// with valid constraints is admitted (accepted residual, 2026-11-29 ruling).
#[test]
fn queue_db_refuses_schema_and_check_violations_without_journal_fks() {
    let dir = tempfile::tempdir().unwrap();
    let now_s = at(0).unix_timestamp();
    let read_at = rfc3339(OffsetDateTime::from_unix_timestamp(now_s + 60).unwrap());

    let (coord, raw) = open_coord(&dir, "orphan-ok.db");
    insert_valid_cooldown(&raw, 1, "no-such-run", 999, now_s);
    let rows = coord.active_cooldowns(&read_at).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].provider, "claude");
    assert_eq!(rows[0].route, "first");

    let (coord, raw) = open_coord(&dir, "schema-drift.db");
    raw.execute("DROP INDEX provider_cooldowns_once", [])
        .unwrap();
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::TableSchema(ref d)))
            if d.table == COOLDOWN_TABLE
                && d.kind == SchemaObjectKind::Index
                && d.object == "provider_cooldowns_once"
                && d.drift == SchemaDriftKind::Missing
    ));

    let (coord, raw) = open_coord(&dir, "check-reason.db");
    raw.pragma_update(None, "ignore_check_constraints", "ON")
        .unwrap();
    raw.execute(
        "INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at)
         VALUES (7, 'r1', 1, '', 'claude', 'first', ?1, '', NULL, 1, ?2)",
        params![now_s + 3600, now_s],
    )
    .unwrap();
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::TableConstraint(ref v)))
            if **v == TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: TableConstraint::Check(SchemaCheck::ReasonNamed),
                seq: Some(7),
            }
    ));

    let (coord, raw) = open_coord(&dir, "check-held.db");
    raw.pragma_update(None, "ignore_check_constraints", "ON")
        .unwrap();
    raw.execute(
        "INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at, held, max_seconds)
         VALUES (3, 'r1', 1, '', 'claude', 'first', ?1, '429', NULL, 1, ?2, 1, NULL)",
        params![now_s + 3600, now_s],
    )
    .unwrap();
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::TableConstraint(ref v)))
            if **v == TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: TableConstraint::Check(SchemaCheck::HeldNamesItsMaximum),
                seq: Some(3),
            }
    ));
}

/// On `queue.db`, duties 3 (storage class & UTF-8) and 4 (`seq >= 1`) and
/// unknown queue schema versions refuse by name without panicking.
#[test]
fn queue_db_refuses_storage_class_utf8_seq_and_unknown_schema_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let now_s = at(0).unix_timestamp();
    let read_at = rfc3339(OffsetDateTime::from_unix_timestamp(now_s + 60).unwrap());

    let (coord, raw) = open_coord(&dir, "bad-utf8.db");
    raw.execute(
        "INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at)
         VALUES (4, 'r1', 1, '', 'claude', 'first', ?1, CAST(X'FF' AS TEXT), NULL, 1, ?2)",
        params![now_s + 3600, now_s],
    )
    .unwrap();
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::CooldownRow { seq: 4 }))
    ));

    let (coord, raw) = open_coord(&dir, "blob-site.db");
    raw.execute(
        "INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at)
         VALUES (5, 'r1', 1, X'61', 'claude', 'first', ?1, '429', NULL, 1, ?2)",
        params![now_s + 3600, now_s],
    )
    .unwrap();
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::CooldownRow { seq: 5 }))
    ));

    let (coord, raw) = open_coord(&dir, "seq-zero.db");
    insert_valid_cooldown(&raw, 0, "r1", 1, now_s);
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::CooldownRow { seq: 0 }))
    ));

    let (coord, raw) = open_coord(&dir, "unknown-schema.db");
    raw.execute("UPDATE meta SET value = '9' WHERE key = 'queue_schema'", [])
        .unwrap();
    assert!(matches!(
        coord.active_cooldowns(&read_at),
        Err(StoreError::Queue(QueueRefusal::SchemaMismatch { found: 9 }))
    ));
}

/// On the monolith, an orphan cool-down (absent `runs` parent or absent
/// `events` parent) still refuses by name through both `cooldowns_in_force` and
/// `cooldown`. Removal control: routing `Backend::JOURNAL` through
/// `BackendKind::Coordination` makes this test fail because the orphan row is
/// returned in force instead of refusing `ForeignKey(Runs)`.
#[test]
fn monolith_refuses_orphan_cooldown_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    let now_s = at(0).unix_timestamp();
    let read_at = OffsetDateTime::from_unix_timestamp(now_s + 60).unwrap();

    store
        .conn
        .pragma_update(None, "foreign_keys", "OFF")
        .unwrap();
    insert_valid_cooldown(&store.conn, 1, "ghost-run", 1, now_s);
    store
        .conn
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();

    assert!(matches!(
        store.cooldowns_in_force(read_at),
        Err(StoreError::Queue(QueueRefusal::TableConstraint(ref v)))
            if **v == TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: TableConstraint::ForeignKey(ForeignKeyParent::Runs),
                seq: Some(1),
            }
    ));
    assert!(matches!(
        store.cooldown("claude", "first", read_at),
        Err(StoreError::Queue(QueueRefusal::TableConstraint(ref v)))
            if **v == TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: TableConstraint::ForeignKey(ForeignKeyParent::Runs),
                seq: Some(1),
            }
    ));

    let store2 = Store::open(&dir.path().join("forge-missing-event.db")).unwrap();
    planted_run(&store2, "real-run");
    store2
        .conn
        .pragma_update(None, "foreign_keys", "OFF")
        .unwrap();
    insert_valid_cooldown(&store2.conn, 2, "real-run", 99, now_s);
    store2
        .conn
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();

    assert!(matches!(
        store2.cooldowns_in_force(read_at),
        Err(StoreError::Queue(QueueRefusal::TableConstraint(ref v)))
            if **v == TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: TableConstraint::ForeignKey(ForeignKeyParent::Events),
                seq: Some(2),
            }
    ));
}

/// On the monolith, dropping `runs` still refuses — both with a live cool-down
/// row and on an empty cool-down table. The monolith never probes
/// `sqlite_schema` or degrades to coordination duties.
#[test]
fn monolith_with_dropped_runs_table_refuses_and_never_degrades_to_coordination() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let now_s = at(0).unix_timestamp();
    let read_at = OffsetDateTime::from_unix_timestamp(now_s + 60).unwrap();
    planted_run(&store, "run-a");
    append_cooling(&mut store, "run-a", "claude", "first", at(3600), "429");

    store
        .conn
        .pragma_update(None, "foreign_keys", "OFF")
        .unwrap();
    store.conn.execute("DROP TABLE runs", []).unwrap();

    let err = store.cooldowns_in_force(read_at).unwrap_err();
    assert!(
        matches!(err, StoreError::Sqlite(_)) && err.to_string().contains("no such table: runs"),
        "expected sqlite missing-runs refusal, got: {err:?}"
    );
    let agg_err = store.cooldown("claude", "first", read_at).unwrap_err();
    assert!(
        matches!(agg_err, StoreError::Sqlite(_))
            && agg_err.to_string().contains("no such table: runs"),
        "expected sqlite missing-runs refusal from aggregate, got: {agg_err:?}"
    );

    let empty_store = Store::open(&dir.path().join("forge-empty.db")).unwrap();
    empty_store
        .conn
        .pragma_update(None, "foreign_keys", "OFF")
        .unwrap();
    empty_store.conn.execute("DROP TABLE runs", []).unwrap();
    let empty_err = empty_store.cooldowns_in_force(read_at).unwrap_err();
    assert!(
        matches!(empty_err, StoreError::Sqlite(_))
            && empty_err.to_string().contains("no such table: runs"),
        "expected sqlite missing-runs refusal on empty table, got: {empty_err:?}"
    );
}

/// Coordination backend also evaluates the canonical v4 cool-down schema and
/// CHECK clauses without journal foreign keys when reading a v4-versioned queue.
#[test]
fn coordination_backend_judges_v4_cooldowns_without_journal_fks() {
    let dir = tempfile::tempdir().unwrap();
    let witness = SqliteCoordinationStore::open(dir.path().join("witness.db")).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
    conn.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta (key, value) VALUES ('queue_schema', '4');",
    )
    .unwrap();
    conn.execute_batch(MIGRATION_QUEUE_V4).unwrap();

    let now_s = at(0).unix_timestamp();
    let read_at = OffsetDateTime::from_unix_timestamp(now_s + 60).unwrap();
    insert_valid_cooldown(&conn, 1, "orphan-v4", 1, now_s);

    let rows =
        cooldowns_in_force_conn(&conn, read_at, Backend::for_coordination(&witness)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].provider, "claude");

    conn.pragma_update(None, "ignore_check_constraints", "ON")
        .unwrap();
    conn.execute(
        "INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at)
         VALUES (2, 'orphan-v4', 2, '', 'claude', 'second', ?1, '', NULL, 1, ?2)",
        params![now_s + 3600, now_s],
    )
    .unwrap();
    assert!(matches!(
        cooldowns_in_force_conn(&conn, read_at, Backend::for_coordination(&witness)),
        Err(StoreError::Queue(QueueRefusal::TableConstraint(ref v)))
            if **v == TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: TableConstraint::Check(SchemaCheck::ReasonNamed),
                seq: Some(2),
            }
    ));
}
