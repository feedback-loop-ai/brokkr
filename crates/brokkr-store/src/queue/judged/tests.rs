//! Tests for SQLite-judged canonical schemas and constraints (decision 0106
//! slice 0106c1, #1035; fix round 0106c1r5 item S).

use brokkr_core::envelope::EventType;
use rusqlite::{params, Connection};
use serde_json::json;
use time::OffsetDateTime;

use super::{
    canonical, read_table_objects, COOLDOWN_CHECKS_V4, COOLDOWN_CHECKS_V7, COOLDOWN_NOT_NULLS,
    LIFT_CHECKS, LIFT_NOT_NULLS, PROBE_CHECKS, PROBE_NOT_NULLS,
};
use crate::queue::lift::{LIFT_PROBE_TABLE, LIFT_TABLE, MIGRATION_QUEUE_V8};
use crate::queue::storage::{COOLDOWN_TABLE, MIGRATION_QUEUE_V4, MIGRATION_QUEUE_V7};
use crate::queue::{
    ForeignKeyParent, NotNullColumn, QueueRefusal, QueueSchemaDrift, SchemaCheck, SchemaDriftKind,
    SchemaObjectKind, TableConstraint, TableConstraintViolation,
};
use crate::{
    CooldownAppend, Cooling, LiftId, ProbeHold, ProbeStart, ProbeStartId, Store, StoreError,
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

pub(in crate::queue) fn plant_answered_probe(
    store: &Store,
    probe: &str,
    cleared_through_seq: i64,
    started_at: OffsetDateTime,
    answered_at: OffsetDateTime,
) -> i64 {
    let start_seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', ?1, 'run-a', 'eff', '', 1, 'claude', 'first', ?2, ?3)
             RETURNING seq",
            params![probe, cleared_through_seq, started_at.unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            params![start_seq, answered_at.unix_timestamp()],
        )
        .unwrap();
    start_seq
}

fn assert_in_force_readers_refuse(
    store: &mut Store,
    now: OffsetDateTime,
    check_unconsumed: bool,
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
        assert!(pred(&err), "{err:?} ({err})");
    }
}

/// Normalize whitespace in DDL text so multi-line CHECK expressions compare
/// verbatim against the constants in `judged.rs`.
fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extract every `CONSTRAINT <name> CHECK (<expr>)` from `ddl`, balancing
/// nested parentheses.
fn find_matching_paren(s: &str) -> usize {
    let mut depth = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                return idx;
            }
        }
    }
    panic!("balanced parentheses in CHECK");
}

fn extract_named_checks(ddl: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = ddl;
    while let Some(pos) = rest.find("CONSTRAINT ") {
        let after = &rest[pos + "CONSTRAINT ".len()..];
        let mut parts = after.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap().trim().to_string();
        let tail = parts.next().unwrap_or("").trim_start();
        if let Some(after_check) = tail.strip_prefix("CHECK") {
            let trimmed = after_check.trim_start();
            assert!(
                trimmed.starts_with('('),
                "expected '(' after CHECK in {name}"
            );
            let close = find_matching_paren(trimmed);
            let expr = collapse_ws(&trimmed[1..close]);
            out.push((name, expr));
            rest = &trimmed[close + 1..];
        } else {
            rest = tail;
        }
    }
    out
}

/// Pin every CHECK expression evaluated in `judged.rs` verbatim to the DDL in
/// `MIGRATION_QUEUE_V4`, `MIGRATION_QUEUE_V7`, and `MIGRATION_QUEUE_V8`.
#[test]
fn ddl_check_expressions_are_pinned_to_the_migrations() {
    let v4_checks = extract_named_checks(MIGRATION_QUEUE_V4);
    let expected_v4: Vec<(String, String)> = COOLDOWN_CHECKS_V4
        .iter()
        .map(|(n, e)| ((*n).to_string(), collapse_ws(e)))
        .collect();
    assert_eq!(v4_checks, expected_v4);

    let v7_ddl: String = MIGRATION_QUEUE_V7
        .iter()
        .map(|(_, sql)| *sql)
        .collect::<Vec<_>>()
        .join("\n");
    let v7_checks = extract_named_checks(&v7_ddl);
    let expected_v7: Vec<(String, String)> = COOLDOWN_CHECKS_V7
        .iter()
        .map(|(n, e)| ((*n).to_string(), collapse_ws(e)))
        .collect();
    assert_eq!(v7_checks, expected_v7);

    let v8_checks = extract_named_checks(MIGRATION_QUEUE_V8);
    let expected_v8: Vec<(String, String)> = LIFT_CHECKS
        .iter()
        .chain(PROBE_CHECKS.iter())
        .map(|(n, e)| ((*n).to_string(), collapse_ws(e)))
        .collect();
    assert_eq!(v8_checks, expected_v8);
}

/// Pin the canonical `sqlite_schema` objects for fresh v8 stores, stores
/// migrated from v4/v6/v7 to v8, and older read-only v4/v6/v7 stores; all are
/// admitted.
#[test]
fn canonical_schema_pins_fresh_migrated_and_older_stores() {
    let schemas = canonical();
    // Fresh v8 store matches canonical v7 cool-downs and v8 lift/probe objects.
    let fresh_dir = tempfile::tempdir().unwrap();
    let fresh = Store::open(&fresh_dir.path().join("forge.db")).unwrap();
    assert_eq!(
        read_table_objects(&fresh.conn, COOLDOWN_TABLE).unwrap(),
        schemas.cooldowns_v7
    );
    assert_eq!(
        read_table_objects(&fresh.conn, LIFT_TABLE).unwrap(),
        schemas.lifts_v8
    );
    assert_eq!(
        read_table_objects(&fresh.conn, LIFT_PROBE_TABLE).unwrap(),
        schemas.probes_v8
    );
    assert_eq!(fresh.cooldowns_in_force(at(0)).unwrap(), vec![]);

    // Older v4/v6 read-only store (without held/max_seconds or lift tables)
    // matches canonical v4 objects and reads cleanly, and after migration to v8
    // matches canonical v7 cool-downs and v8 lift tables and reads cleanly.
    for version in ["4", "6"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forge.db");
        let mut store = Store::open(&path).unwrap();
        planted_run(&store, "run-a");
        append_cooling(&mut store, "run-a", "claude", "first", at(3600), "held");
        store
            .conn
            .execute_batch(&format!(
                "DROP TABLE provider_lift_probes;
                 DROP TABLE provider_lifts;
                 DROP TABLE probe_holds;
                 ALTER TABLE provider_cooldowns DROP COLUMN held;
                 ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
                 UPDATE meta SET value = '{version}' WHERE key = 'queue_schema';"
            ))
            .unwrap();
        assert_eq!(
            read_table_objects(&store.conn, COOLDOWN_TABLE).unwrap(),
            schemas.cooldowns_v4,
            "v{version} schema must match canonical v4"
        );
        drop(store);

        let ro = Store::open_read_only(&path).unwrap();
        assert_eq!(ro.cooldowns_in_force(at(0)).unwrap().len(), 1);
        assert_eq!(ro.unconsumed_lifts("run-a", "eff").unwrap(), vec![]);
        drop(ro);

        // Migrate to v8 and confirm canonical v8 schema admits.
        let migrated = Store::open(&path).unwrap();
        assert_eq!(
            read_table_objects(&migrated.conn, COOLDOWN_TABLE).unwrap(),
            schemas.cooldowns_v7
        );
        assert_eq!(
            read_table_objects(&migrated.conn, LIFT_TABLE).unwrap(),
            schemas.lifts_v8
        );
        assert_eq!(
            read_table_objects(&migrated.conn, LIFT_PROBE_TABLE).unwrap(),
            schemas.probes_v8
        );
        assert_eq!(migrated.cooldowns_in_force(at(0)).unwrap().len(), 1);
    }

    // Older v7 read-only store (with held/max_seconds, without lift tables).
    let dir7 = tempfile::tempdir().unwrap();
    let path7 = dir7.path().join("forge.db");
    let mut store7 = Store::open(&path7).unwrap();
    planted_run(&store7, "run-a");
    append_cooling(&mut store7, "run-a", "claude", "first", at(3600), "held");
    store7
        .conn
        .execute_batch(
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             UPDATE meta SET value = '7' WHERE key = 'queue_schema';",
        )
        .unwrap();
    drop(store7);
    let ro7 = Store::open_read_only(&path7).unwrap();
    assert_eq!(ro7.cooldowns_in_force(at(0)).unwrap().len(), 1);
    drop(ro7);
    let migrated7 = Store::open(&path7).unwrap();
    assert_eq!(migrated7.cooldowns_in_force(at(0)).unwrap().len(), 1);
}

/// HIGH 1 (ghost run): a start naming a run that does not exist (planted with
/// `foreign_keys = OFF`, as the sqlite3 shell defaults to) refuses every
/// in-force reader, `unconsumed_lifts`, and `answer_probe` by name; a ghost-run
/// grant refuses `unconsumed_lifts`, `start_probe`, and in-force readers.
#[test]
fn ghost_run_start_and_grant_refuse_every_reader() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    append_cooling(&mut store, "run-a", "claude", "first", at(3600), "held");

    store
        .conn
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .unwrap();
    let start_seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-ghost', 'ghost', 'eff', '', 1, 'claude', 'first', 1, ?1)
             RETURNING seq",
            [at(5).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            params![start_seq, at(10).unix_timestamp()],
        )
        .unwrap();
    store
        .conn
        .execute_batch("PRAGMA foreign_keys = ON;")
        .unwrap();

    let is_ghost_probe = |e: &StoreError| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == LIFT_PROBE_TABLE
                    && v.constraint == TableConstraint::ForeignKey(ForeignKeyParent::Runs)
                    && v.seq == Some(start_seq)
        )
    };
    assert_in_force_readers_refuse(&mut store, at(60), true, is_ghost_probe);
    assert!(is_ghost_probe(
        &store
            .answer_probe(ProbeStartId(start_seq), at(20))
            .unwrap_err()
    ));
}

/// HIGH 1 (ghost-run grant): a grant naming a missing run refuses
/// `unconsumed_lifts`, `start_probe`, and every in-force reader.
#[test]
fn ghost_run_grant_refuses_every_reader() {
    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    store2
        .conn
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .unwrap();
    let grant_seq: i64 = store2
        .conn
        .query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'ghost', 'eff', '', 1, 'tok-g', 'claude', 'first', ?1, 'op', 'why', ?2)
             RETURNING seq",
            params![at(3600).unix_timestamp(), at(0).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store2
        .conn
        .execute_batch("PRAGMA foreign_keys = ON;")
        .unwrap();

    let is_ghost_grant = |e: &StoreError| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == LIFT_TABLE
                    && v.constraint == TableConstraint::ForeignKey(ForeignKeyParent::Runs)
                    && v.seq == Some(grant_seq)
        )
    };
    assert!(is_ghost_grant(
        &store2.unconsumed_lifts("ghost", "eff").unwrap_err()
    ));
    let consume_err = store2
        .start_probe(
            &ProbeStart {
                probe: "tok-g",
                lift: Some(LiftId(grant_seq)),
                run_id: "ghost",
                effect_id: "eff",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(10),
        )
        .unwrap_err();
    assert!(is_ghost_grant(&consume_err));
    assert_in_force_readers_refuse(&mut store2, at(60), true, is_ghost_grant);
}

/// HIGH 2 (SQLite length() vs Rust is_empty()): a NUL-leading probe token
/// (`CAST(X'0070' AS TEXT)`) and a NUL-leading grant operator
/// (`CAST(X'006F' AS TEXT)`) refuse by name through SQLite's own CHECK judge.
#[test]
fn nul_leading_probe_token_and_grant_operator_refuse_every_reader() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    append_cooling(&mut store, "run-a", "claude", "first", at(3600), "held");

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
             VALUES ('start', CAST(X'0070' AS TEXT), 'run-a', 'eff', '', 1,
                     'claude', 'first', 1, ?1)
             RETURNING seq",
            [at(5).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            params![start_seq, at(10).unix_timestamp()],
        )
        .unwrap();
    store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();

    assert_in_force_readers_refuse(&mut store, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == LIFT_PROBE_TABLE && v.seq == Some(start_seq)
        )
    });

    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    store2
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let grant_seq: i64 = store2
        .conn
        .query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'run-a', 'eff', '', 1, 'tok-nul', 'claude', 'first', ?1,
                     CAST(X'006F' AS TEXT), 'why', ?2)
             RETURNING seq",
            params![at(3600).unix_timestamp(), at(0).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store2
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();

    let is_grant_err = |e: &StoreError| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == LIFT_TABLE && v.seq == Some(grant_seq)
        )
    };
    assert!(is_grant_err(
        &store2.unconsumed_lifts("run-a", "eff").unwrap_err()
    ));
    assert!(is_grant_err(
        &store2
            .start_probe(
                &ProbeStart {
                    probe: "tok-nul",
                    lift: Some(LiftId(grant_seq)),
                    run_id: "run-a",
                    effect_id: "eff",
                    site: "",
                    rounds: 1,
                    provider: "claude",
                    route: "first",
                },
                at(10),
            )
            .unwrap_err()
    ));
    assert_in_force_readers_refuse(&mut store2, at(60), true, is_grant_err);
}

/// HIGH 3 & HIGH 4 (cool-down half): malformed cool-down candidates (empty
/// reason, rounds -1, recorded_at after until_at, negative retry-after, BLOB
/// site, missing event parent, and seq 0) refuse every in-force reader by name
/// even when covered by an answered probe.
#[test]
fn malformed_cooldown_candidates_and_seq_zero_refuse_even_when_covered() {
    let cols = "(run_id, event_seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at)";
    let cases: [(&str, String, Option<TableConstraint>); 7] = [
        ("empty_reason", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'claude', 'first', 4000000000, '', NULL, 1, 100)"), Some(TableConstraint::Check(SchemaCheck::ReasonNamed))),
        ("rounds_neg", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'claude', 'first', 4000000000, 'why', NULL, -1, 100)"), Some(TableConstraint::Check(SchemaCheck::RoundsWhole))),
        ("recorded_after_until", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'claude', 'first', 4000000200, 'why', NULL, 1, 4000000300)"), Some(TableConstraint::Check(SchemaCheck::UntilAfterRecord))),
        ("neg_retry_after", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'claude', 'first', 4000000000, 'why', -5, 1, 100)"), Some(TableConstraint::Check(SchemaCheck::RetryAfterPositive))),
        ("missing_event_parent", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 999, '', 'claude', 'first', 4000000000, 'why', NULL, 1, 100)"), Some(TableConstraint::ForeignKey(ForeignKeyParent::Events))),
        ("blob_site", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, X'73697465', 'claude', 'first', 4000000000, 'why', NULL, 1, 100)"), None),
        ("seq_zero", "INSERT INTO provider_cooldowns (seq, run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at) VALUES (0, 'run-b', 1, '', 'claude', 'first', 4000000000, 'why', 1, 100)".into(), None),
    ];

    for (label, insert_sql, expected_constraint) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        planted_run(&store, "run-b");
        store
            .append_next("run-b", EventType::EffectFailed, json!({}), None, None)
            .unwrap();
        store
            .conn
            .execute_batch(&format!(
                "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;
                 {insert_sql};
                 PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;"
            ))
            .unwrap();
        let expected_seq = if label == "seq_zero" { 0 } else { 1 };
        let matches_err = |e: &StoreError| match &expected_constraint {
            Some(name) => matches!(
                e,
                StoreError::Queue(QueueRefusal::TableConstraint(v))
                    if v.table == COOLDOWN_TABLE
                        && v.constraint == *name
                        && v.seq == Some(expected_seq)
            ),
            None => matches!(
                e,
                StoreError::Queue(QueueRefusal::CooldownRow { seq }) if *seq == expected_seq
            ),
        };
        // A1: start_probe judges the highest-seq cool-down row too, so it refuses
        // before recording a snapshot over the malformed row.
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
                at(5),
            )
            .unwrap_err();
        assert!(matches_err(&start_err), "{label}: {start_err:?}");
        // Plant the covering start + answer directly so every in-force reader is
        // still tested against a covered malformed candidate.
        let start_seq: i64 = store
            .conn
            .query_row(
                "INSERT INTO provider_lift_probes
                    (kind, probe, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', 'p-1', 'run-a', 'eff', '', 1, 'claude', 'first', ?1, ?2)
                 RETURNING seq",
                params![expected_seq.max(0), at(5).unix_timestamp()],
                |r| r.get(0),
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
                 VALUES ('answer', ?1, ?2)",
                params![start_seq, at(10).unix_timestamp()],
            )
            .unwrap();
        assert_in_force_readers_refuse(&mut store, at(60), false, matches_err);
    }
}

/// HIGH 5 & schema-drift tests: `provider_lifts` recreated without UNIQUE
/// constraints, `provider_lifts` with canonical table SQL text but its unique
/// autoindex dropped, a DDL changed by one CHECK, an extra trigger on a lift
/// table (including uppercase table name), and a missing index all refuse by
/// typed `TableSchema` naming the table and object.
#[test]
fn schema_drift_refuses_every_reader_naming_table_and_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    let no_unique_sql = MIGRATION_QUEUE_V8
        .replace("probe TEXT NOT NULL UNIQUE ", "probe TEXT NOT NULL ")
        .replace(
            ",\n    UNIQUE (command_id, run_id, effect_id, site, rounds)",
            "",
        );
    store
        .conn
        .execute_batch(&format!(
            "DROP TABLE provider_lift_probes; DROP TABLE provider_lifts; {no_unique_sql}"
        ))
        .unwrap();
    assert_in_force_readers_refuse(&mut store, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableSchema(d))
                if d.table == LIFT_TABLE
                    && d.kind == SchemaObjectKind::Table
                    && d.object == LIFT_TABLE
                    && d.drift == SchemaDriftKind::Changed
        )
    });

    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    store2
        .conn
        .execute_batch(
            "PRAGMA writable_schema = ON;
             DELETE FROM sqlite_schema
              WHERE type = 'index' AND name = 'sqlite_autoindex_provider_lifts_1';
             PRAGMA writable_schema = OFF;",
        )
        .unwrap();
    assert_in_force_readers_refuse(&mut store2, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableSchema(d))
                if d.table == LIFT_TABLE
                    && d.kind == SchemaObjectKind::Index
                    && d.object == "sqlite_autoindex_provider_lifts_1"
                    && d.drift == SchemaDriftKind::Missing
        )
    });
}

/// Altered CHECK, extra trigger on a lift table (case-insensitive), and a
/// missing cool-down index each refuse every reader by typed `TableSchema`.
#[test]
fn altered_check_extra_trigger_and_missing_index_refuse_every_reader() {
    let dir3 = tempfile::tempdir().unwrap();
    let mut store3 = Store::open(&dir3.path().join("forge.db")).unwrap();
    planted_run(&store3, "run-a");
    let one_check_changed = MIGRATION_QUEUE_V8.replace(
        "CHECK (typeof(operator) = 'text' AND length(operator) > 0)",
        "CHECK (typeof(operator) = 'text' AND length(operator) >= 0)",
    );
    assert_ne!(one_check_changed, MIGRATION_QUEUE_V8);
    store3
        .conn
        .execute_batch(&format!(
            "DROP TABLE provider_lift_probes; DROP TABLE provider_lifts; {one_check_changed}"
        ))
        .unwrap();
    assert_in_force_readers_refuse(&mut store3, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableSchema(d))
                if d.table == LIFT_TABLE
                    && d.kind == SchemaObjectKind::Table
                    && d.object == LIFT_TABLE
                    && d.drift == SchemaDriftKind::Changed
        )
    });

    let dir4 = tempfile::tempdir().unwrap();
    let mut store4 = Store::open(&dir4.path().join("forge.db")).unwrap();
    planted_run(&store4, "run-a");
    store4
        .conn
        .execute_batch(
            "CREATE TRIGGER sneaky_lift BEFORE INSERT ON PROVIDER_LIFTS
             BEGIN SELECT 1; END;",
        )
        .unwrap();
    assert_in_force_readers_refuse(&mut store4, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableSchema(d))
                if d.table == LIFT_TABLE
                    && d.kind == SchemaObjectKind::Trigger
                    && d.object == "sneaky_lift"
                    && d.drift == SchemaDriftKind::Extra
        )
    });

    let dir5 = tempfile::tempdir().unwrap();
    let mut store5 = Store::open(&dir5.path().join("forge.db")).unwrap();
    planted_run(&store5, "run-a");
    store5
        .conn
        .execute_batch("DROP INDEX provider_cooldowns_once;")
        .unwrap();
    assert_in_force_readers_refuse(&mut store5, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableSchema(d))
                if d.table == COOLDOWN_TABLE
                    && d.kind == SchemaObjectKind::Index
                    && d.object == "provider_cooldowns_once"
                    && d.drift == SchemaDriftKind::Missing
        )
    });
}

/// Pin the operator Display strings for `QueueSchemaDrift` and
/// `TableConstraintViolation` (both `Some(seq)` and `None`) and verify
/// `read_opt_text` / `read_opt_i64` storage-class edge arms.
#[test]
fn schema_drift_and_constraint_display_and_value_ref_helpers() {
    let missing = QueueSchemaDrift {
        table: LIFT_TABLE,
        kind: SchemaObjectKind::Index,
        object: "idx".into(),
        drift: SchemaDriftKind::Missing,
    };
    assert_eq!(
        missing.to_string(),
        "the journal's provider_lifts schema is missing index 'idx' (no such index: idx)"
    );
    let changed = QueueSchemaDrift {
        table: LIFT_TABLE,
        kind: SchemaObjectKind::Table,
        object: LIFT_TABLE.into(),
        drift: SchemaDriftKind::Changed,
    };
    assert_eq!(
        changed.to_string(),
        "the journal's provider_lifts schema has changed table 'provider_lifts'"
    );
    let extra = QueueSchemaDrift {
        table: LIFT_TABLE,
        kind: SchemaObjectKind::Trigger,
        object: "rogue".into(),
        drift: SchemaDriftKind::Extra,
    };
    assert_eq!(
        extra.to_string(),
        "the journal's provider_lifts schema has unexpected trigger 'rogue'"
    );

    let with_seq = TableConstraintViolation {
        table: LIFT_TABLE,
        constraint: TableConstraint::Check(SchemaCheck::LiftOperatorNamed),
        seq: Some(3),
    };
    assert_eq!(
        with_seq.to_string(),
        "the journal's provider_lifts row 3 violates lift_operator_named"
    );
    let not_null = TableConstraintViolation {
        table: COOLDOWN_TABLE,
        constraint: TableConstraint::NotNull(NotNullColumn::Reason),
        seq: Some(4),
    };
    assert_eq!(
        not_null.to_string(),
        "the journal's provider_cooldowns row 4 violates reason NOT NULL"
    );
    let fk = TableConstraintViolation {
        table: LIFT_PROBE_TABLE,
        constraint: TableConstraint::ForeignKey(ForeignKeyParent::ProviderLiftProbes),
        seq: Some(5),
    };
    assert_eq!(
        fk.to_string(),
        "the journal's provider_lift_probes row 5 violates foreign key to provider_lift_probes"
    );
    let no_seq = TableConstraintViolation {
        table: LIFT_TABLE,
        constraint: TableConstraint::Unmapped {
            table: LIFT_TABLE,
            seq: None,
            detail: "malformed database page".into(),
        },
        seq: None,
    };
    assert_eq!(
        no_seq.to_string(),
        "the journal's provider_lifts violates malformed database page"
    );

    let conn = Connection::open_in_memory().unwrap();
    let (bad_opt_text, bad_opt_i64, bad_i64): (
        Option<Option<String>>,
        Option<Option<i64>>,
        Option<i64>,
    ) = conn
        .query_row("SELECT 42, 'text', X'01'", [], |row| {
            Ok((
                super::read_opt_text(row, 0),
                super::read_opt_i64(row, 1),
                super::read_i64(row, 2),
            ))
        })
        .unwrap();
    assert_eq!(bad_opt_text, None);
    assert_eq!(bad_opt_i64, None);
    assert_eq!(bad_i64, None);
}

/// V (HIGH 4 lift half + single-row DDL facts): every new CHECK in v8 refuses
/// its violating row directly at INSERT and through S when bypassed, while a
/// fresh v8 store admits `cleared_through_seq = 0` and all valid rows.
#[test]
fn v8_ddl_checks_refuse_each_single_row_violation() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    let zero_snap = store
        .start_probe(
            &ProbeStart {
                probe: "p-zero",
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
    assert_eq!(zero_snap.cleared_through_seq, 0);
    store.answer_probe(zero_snap.id, at(2)).unwrap();
    assert_eq!(store.cooldowns_in_force(at(10)).unwrap(), vec![]);

    let lift_cases: [(&str, &str); 10] = [
        ("seq_zero", "INSERT INTO provider_lifts (seq, command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES (0, 'c', 'run-a', 'e', '', 1, 't', 'claude', 'first', 100, 'op', 'why', 50)"),
        ("blob_command", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES (X'63', 'run-a', 'e', '', 1, 't', 'claude', 'first', 100, 'op', 'why', 50)"),
        ("blob_run", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', X'72756e2d61', 'e', '', 1, 't', 'claude', 'first', 100, 'op', 'why', 50)"),
        ("blob_effect", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', X'65', '', 1, 't', 'claude', 'first', 100, 'op', 'why', 50)"),
        ("blob_site", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', 'e', X'73', 1, 't', 'claude', 'first', 100, 'op', 'why', 50)"),
        ("blob_probe", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', 'e', '', 1, X'74', 'claude', 'first', 100, 'op', 'why', 50)"),
        ("blob_provider", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', 'e', '', 1, 't', X'63', 'first', 100, 'op', 'why', 50)"),
        ("blob_route", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', 'e', '', 1, 't', 'claude', X'66', 100, 'op', 'why', 50)"),
        ("blob_operator", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', 'e', '', 1, 't', 'claude', 'first', 100, X'6f', 'why', 50)"),
        ("blob_reason", "INSERT INTO provider_lifts (command_id, run_id, effect_id, site, rounds, probe, provider, route, until_at, operator, reason, recorded_at) VALUES ('c', 'run-a', 'e', '', 1, 't', 'claude', 'first', 100, 'op', X'77', 50)"),
    ];
    for (label, sql) in lift_cases {
        let d = tempfile::tempdir().unwrap();
        let mut st = Store::open(&d.path().join("forge.db")).unwrap();
        planted_run(&st, "run-a");
        assert!(
            st.conn.execute(sql, []).is_err(),
            "{label}: DDL must refuse"
        );
        st.conn
            .execute_batch(&format!(
                "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON; {sql};
             PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;"
            ))
            .unwrap();
        let want_seq = if label == "seq_zero" { 0 } else { 1 };
        assert_in_force_readers_refuse(
            &mut st,
            at(60),
            true,
            |e| matches!(e, StoreError::Queue(QueueRefusal::TableConstraint(v)) if v.table == LIFT_TABLE && v.seq == Some(want_seq)),
        );
    }
}

/// V (probes half): every new v8 CHECK on `provider_lift_probes` refuses
/// at INSERT and through S when bypassed.
#[test]
fn v8_probe_ddl_checks_refuse_each_single_row_violation() {
    let probe_cases: [(&str, &str, i64); 10] = [
        ("seq_zero", "INSERT INTO provider_lift_probes (seq, kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES (0, 'start', 'p', 'run-a', 'e', '', 1, 'claude', 'first', 0, 50)", 0),
        ("blob_kind", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES (X'7374617274', 'p', 'run-a', 'e', '', 1, 'claude', 'first', 0, 50)", 1),
        ("blob_probe", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES ('start', X'70', 'run-a', 'e', '', 1, 'claude', 'first', 0, 50)", 1),
        ("blob_run", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES ('start', 'p', X'72756e2d61', 'e', '', 1, 'claude', 'first', 0, 50)", 1),
        ("blob_effect", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES ('start', 'p', 'run-a', X'65', '', 1, 'claude', 'first', 0, 50)", 1),
        ("blob_site", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES ('start', 'p', 'run-a', 'e', X'73', 1, 'claude', 'first', 0, 50)", 1),
        ("blob_provider", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES ('start', 'p', 'run-a', 'e', '', 1, X'63', 'first', 0, 50)", 1),
        ("blob_route", "INSERT INTO provider_lift_probes (kind, probe, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at) VALUES ('start', 'p', 'run-a', 'e', '', 1, 'claude', X'66', 0, 50)", 1),
        ("answer_self", "INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at) VALUES (1, 'answer', 1, 50)", 1),
        ("answer_future", "INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at) VALUES (1, 'answer', 2, 50)", 1),
    ];
    for (label, sql, want_seq) in probe_cases {
        let d = tempfile::tempdir().unwrap();
        let mut st = Store::open(&d.path().join("forge.db")).unwrap();
        planted_run(&st, "run-a");
        assert!(
            st.conn.execute(sql, []).is_err(),
            "{label}: DDL must refuse"
        );
        st.conn
            .execute_batch(&format!(
                "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON; {sql};
             PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;"
            ))
            .unwrap();
        assert_in_force_readers_refuse(
            &mut st,
            at(60),
            true,
            |e| matches!(e, StoreError::Queue(QueueRefusal::TableConstraint(v)) if v.table == LIFT_PROBE_TABLE && v.seq == Some(want_seq)),
        );
    }
}

/// C (UTF-8 MEDIUM): `CAST(X'FF' AS TEXT)` in a start token, grant operator,
/// cool-down site, and cool-down reason — each planted with CHECK clauses and foreign
/// keys ON — refuses by typed name with its `seq` and never panics.
#[test]
fn invalid_utf8_text_refuses_by_name_without_panicking() {
    // 1. Start probe token = CAST(X'FF' AS TEXT)
    let dir1 = tempfile::tempdir().unwrap();
    let mut store1 = Store::open(&dir1.path().join("forge.db")).unwrap();
    planted_run(&store1, "run-a");
    append_cooling(&mut store1, "run-a", "claude", "first", at(3600), "held");
    let start_seq: i64 = store1
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', CAST(X'FF' AS TEXT), 'run-a', 'eff', '', 1,
                     'claude', 'first', 1, ?1)
             RETURNING seq",
            [at(5).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    store1
        .conn
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            params![start_seq, at(10).unix_timestamp()],
        )
        .unwrap();
    assert_in_force_readers_refuse(
        &mut store1,
        at(60),
        true,
        |e| matches!(e, StoreError::Queue(QueueRefusal::LiftProbeRow { seq }) if *seq == start_seq),
    );

    // 2. Grant operator = CAST(X'FF' AS TEXT)
    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    let grant_seq: i64 = store2
        .conn
        .query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'run-a', 'eff', '', 1, 'tok-utf8', 'claude', 'first',
                     ?1, CAST(X'FF' AS TEXT), 'why', ?2)
             RETURNING seq",
            params![at(3600).unix_timestamp(), at(0).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    let is_lift_row = |e: &StoreError| matches!(e, StoreError::Queue(QueueRefusal::LiftRow { seq }) if *seq == grant_seq);
    assert!(is_lift_row(
        &store2.unconsumed_lifts("run-a", "eff").unwrap_err()
    ));
    assert!(is_lift_row(
        &store2
            .start_probe(
                &ProbeStart {
                    probe: "tok-utf8",
                    lift: Some(LiftId(grant_seq)),
                    run_id: "run-a",
                    effect_id: "eff",
                    site: "",
                    rounds: 1,
                    provider: "claude",
                    route: "first",
                },
                at(10),
            )
            .unwrap_err()
    ));
}

/// C (UTF-8 MEDIUM, cool-downs): `CAST(X'FF' AS TEXT)` in cool-down `site`
/// and `reason` (with CHECK clauses and FKs ON) refuses `CooldownRow` without panicking.
#[test]
fn invalid_utf8_cooldown_site_and_reason_refuse_without_panicking() {
    // 3 & 4. Cool-down site and cool-down reason = CAST(X'FF' AS TEXT)
    for (label, site_sql, reason_sql) in [
        ("site", "CAST(X'FF' AS TEXT)", "'why'"),
        ("reason", "''", "CAST(X'FF' AS TEXT)"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        planted_run(&store, "run-a");
        let ev = store
            .append_next("run-a", EventType::EffectFailed, json!({}), None, None)
            .unwrap();
        store
            .conn
            .execute(
                &format!(
                    "INSERT INTO provider_cooldowns
                        (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
                     VALUES ('run-a', ?1, {site_sql}, 'claude', 'first', ?2, {reason_sql}, 1, ?3)"
                ),
                params![ev.seq as i64, at(3600).unix_timestamp(), at(0).unix_timestamp()],
            )
            .unwrap();
        assert_in_force_readers_refuse(&mut store, at(60), false, |e| {
            matches!(e, StoreError::Queue(QueueRefusal::CooldownRow { seq: 1 }))
        });
        let _ = label;
    }
}

/// C (grant uniqueness re-check): duplicate probe token and duplicate
/// `(command_id, run_id, effect_id, site, rounds)` key refuse by typed name in
/// Rust beneath SQLite's unique autoindexes.
#[test]
fn grant_uniqueness_recheck_refuses_duplicate_token_and_command_key() {
    let base_grant = |id: i64, cmd: &str, probe: &str| crate::LiftGrant {
        id: LiftId(id),
        command_id: cmd.into(),
        run_id: "run-a".into(),
        effect_id: "eff".into(),
        site: String::new(),
        rounds: 1,
        probe: probe.into(),
        provider: "claude".into(),
        route: "first".into(),
        until_at: at(3600),
        operator: "op".into(),
        reason: "why".into(),
        recorded_at: at(0),
    };
    let dup_tok = crate::queue::lift::grant::verify_grant_uniqueness(&[
        base_grant(1, "cmd-1", "tok-dup"),
        base_grant(2, "cmd-2", "tok-dup"),
    ])
    .unwrap_err();
    assert_eq!(
        dup_tok.to_string(),
        "the journal's provider lift 2 duplicates a probe token"
    );
    assert!(matches!(
        dup_tok,
        StoreError::Queue(QueueRefusal::LiftTokenDuplicate { seq: 2 })
    ));

    let dup_key = crate::queue::lift::grant::verify_grant_uniqueness(&[
        base_grant(1, "cmd-1", "tok-1"),
        base_grant(2, "cmd-1", "tok-2"),
    ])
    .unwrap_err();
    assert_eq!(
        dup_key.to_string(),
        "the journal's provider lift 2 duplicates a command grant key"
    );
    assert!(matches!(
        dup_key,
        StoreError::Queue(QueueRefusal::LiftGrantDuplicate { seq: 2 })
    ));
}

/// L1: `answer_probe_in` decodes its target start through the shared probe
/// decoder, refusing a start with invalid UTF-8 bytes without writing an answer.
#[test]
fn answer_probe_decodes_target_start_through_shared_decoder() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    let start_seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', CAST(X'FF' AS TEXT), 'run-a', 'eff', '', 1,
                     'claude', 'first', 0, ?1)
             RETURNING seq",
            [at(5).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    let err = store
        .answer_probe(ProbeStartId(start_seq), at(10))
        .unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::Queue(QueueRefusal::LiftProbeRow { seq }) if seq == start_seq
        ),
        "expected LiftProbeRow, got {err:?}"
    );
    let answers: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM provider_lift_probes WHERE kind = 'answer'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(answers, 0);
}

/// L2: grant listing decodes every grant row before filtering by `(run_id, effect_id)`
/// so invalid-UTF8 or BLOB `effect_id` rows refuse by name instead of returning empty.
#[test]
fn unconsumed_lifts_decodes_all_grants_before_filtering() {
    // Invalid UTF-8 TEXT passes v8 CHECK clauses and FKs; decoding all grants refuses by name.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("utf8.db")).unwrap();
    planted_run(&store, "run-a");
    let seq: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('cmd-1', 'run-a', CAST(X'FF' AS TEXT), '', 1, 'tok-1',
                     'claude', 'first', ?1, 'op', 'why', ?2)
             RETURNING seq",
            params![at(3600).unix_timestamp(), at(0).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    let err = store.unconsumed_lifts("run-a", "eff").unwrap_err();
    assert!(
        matches!(err, StoreError::Queue(QueueRefusal::LiftRow { seq: got }) if got == seq),
        "expected LiftRow, got {err:?}"
    );

    // BLOB effect_id (checks bypassed) also refuses by name rather than returning empty.
    let blob_dir = tempfile::tempdir().unwrap();
    let blob_store = Store::open(&blob_dir.path().join("blob.db")).unwrap();
    planted_run(&blob_store, "run-a");
    blob_store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let blob_seq: i64 = blob_store
        .conn
        .query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('cmd-1', 'run-a', X'656666', '', 1, 'tok-1',
                     'claude', 'first', ?1, 'op', 'why', ?2)
             RETURNING seq",
            params![at(3600).unix_timestamp(), at(0).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    blob_store
        .conn
        .execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    let err = blob_store.unconsumed_lifts("run-a", "eff").unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::Queue(QueueRefusal::TableConstraint(ref v))
                if v.table == "provider_lifts" && v.seq == Some(blob_seq)
        ),
        "expected TableConstraint, got {err:?}"
    );
}

/// L3: `lift/duplicates.rs` reads `lift` and `start_seq` keys by `ValueRef`
/// storage class and refuses non-INTEGER keys by name (`LiftProbeRow { seq }`).
#[test]
fn duplicate_open_refuses_non_integer_lift_and_start_seq_keys_by_name() {
    // 1. Non-INTEGER duplicate `lift` key with `provider_lift_probes_lift_once` dropped.
    let dir1 = tempfile::tempdir().unwrap();
    let path1 = dir1.path().join("blob-lift.db");
    let store1 = Store::open(&path1).unwrap();
    planted_run(&store1, "run-a");
    store1
        .conn
        .execute_batch(
            "DROP INDEX provider_lift_probes_lift_once;
             PRAGMA foreign_keys = OFF;
             PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-1', X'F1', 'run-a', 'eff', '', 1, 'claude', 'first', 0, 10),
                    ('start', 'p-2', X'F1', 'run-a', 'eff', '', 2, 'claude', 'first', 0, 11);
             PRAGMA ignore_check_constraints = OFF;
             PRAGMA foreign_keys = ON;",
        )
        .unwrap();
    drop(store1);
    let err1 = Store::open(&path1).err().expect("refused");
    assert!(
        matches!(
            err1,
            StoreError::Queue(QueueRefusal::LiftProbeRow { seq: 1 })
        ),
        "expected LiftProbeRow for BLOB lift, got {err1:?}"
    );

    // 2. Non-INTEGER duplicate `start_seq` key with `provider_lift_probes_answer_once` dropped.
    let dir2 = tempfile::tempdir().unwrap();
    let path2 = dir2.path().join("blob-start-seq.db");
    let store2 = Store::open(&path2).unwrap();
    store2
        .conn
        .execute_batch(
            "DROP INDEX provider_lift_probes_answer_once;
             PRAGMA foreign_keys = OFF;
             PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', X'F1', 10),
                    ('answer', X'F1', 11);
             PRAGMA ignore_check_constraints = OFF;
             PRAGMA foreign_keys = ON;",
        )
        .unwrap();
    drop(store2);
    let err2 = Store::open(&path2).err().expect("refused");
    assert!(
        matches!(
            err2,
            StoreError::Queue(QueueRefusal::LiftProbeRow { seq: 1 })
        ),
        "expected LiftProbeRow for BLOB start_seq, got {err2:?}"
    );
}

/// Fix round 0106c1r6, A1: an invalid expired cool-down row planted above a
/// live row cannot widen the snapshot bound (`PROBES_SQL` or `start_probe_in`).
/// Every reader (`cooldowns_in_force`, `cooldown`, `hold_probe`, `append_clear`,
/// `unconsumed_lifts`, `answer_probe`, and `start_probe`) refuses by name on
/// the planted row's `seq`.
#[test]
fn invalid_expired_max_cooldown_row_refuses_snapshot_bound_and_start_probe() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    append_cooling(&mut store, "run-a", "claude", "first", at(3600), "live");

    // Exact A1 repro: expired cool-down at seq 1000 breaking FK runs, FK events,
    // reason_named, and rounds_whole, plus a start with cleared_through_seq 999
    // and its answer.
    store
        .conn
        .execute_batch(
            "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_cooldowns
                (seq, run_id, event_seq, site, provider, route, until_at, reason,
                 retry_after_seconds, rounds, recorded_at)
             VALUES (1000, 'ghost', 99, '', 'claude', 'first', 2, '', NULL, 0, 1);
             PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;",
        )
        .unwrap();

    let is_bound_refusal = |e: &StoreError| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::TableConstraint(v))
                if v.table == COOLDOWN_TABLE
                    && v.constraint == TableConstraint::Check(SchemaCheck::ReasonNamed)
                    && v.seq == Some(1000)
        )
    };

    // Even before any probe row exists, start_probe_in refuses the unjudged bound.
    let start_err = store
        .start_probe(
            &ProbeStart {
                probe: "p-live",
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
        .unwrap_err();
    assert!(is_bound_refusal(&start_err), "{start_err:?}");

    // Plant the repro start (cleared_through_seq 999) and its answer directly.
    let start_seq = plant_answered_probe(&store, "p-repro", 999, at(5), at(10));

    assert_in_force_readers_refuse(&mut store, at(60), true, is_bound_refusal);
    assert!(is_bound_refusal(
        &store
            .answer_probe(ProbeStartId(start_seq), at(20))
            .unwrap_err()
    ));
}

/// Fix round 0106c1r6, A1: a valid history whose highest cool-down row has
/// already expired still bounds `start_probe_in` and clears earlier live rows
/// when answered, exactly as before.
#[test]
fn valid_expired_highest_cooldown_still_bounds_and_clears() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");
    append_cooling(&mut store, "run-a", "claude", "first", at(3600), "live");
    // A second valid cool-down on another route that is already expired at at(60).
    let expired_until = at(10);
    let expired_event = store
        .append_next("run-b", EventType::EffectFailed, json!({}), None, None)
        .unwrap();
    store
        .conn
        .execute(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason,
                 retry_after_seconds, rounds, recorded_at)
             VALUES ('run-b', ?1, '', 'codex', 'other', ?2, 'valid expired', NULL, 1, ?3)",
            params![
                expired_event.seq as i64,
                expired_until.unix_timestamp(),
                at(0).unix_timestamp()
            ],
        )
        .unwrap();

    let started = store
        .start_probe(
            &ProbeStart {
                probe: "p-valid-exp",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(20),
        )
        .unwrap();
    assert_eq!(started.cleared_through_seq, 2);
    store.answer_probe(started.id, at(30)).unwrap();

    assert!(store.cooldowns_in_force(at(60)).unwrap().is_empty());
    assert!(store.cooldown("claude", "first", at(60)).unwrap().is_none());
}

fn two_grants(store: &mut Store, end: OffsetDateTime) -> Vec<LiftId> {
    let grant = |cmd, tok, provider, route| crate::NewLiftGrant {
        command_id: cmd,
        run_id: "run-a",
        effect_id: "eff",
        site: "",
        rounds: 1,
        probe: tok,
        provider,
        route,
        until_at: end,
        operator: "op",
        reason: "lift",
    };
    store
        .grant_lifts(
            &[
                grant("cmd-1", "tok-1", "claude", "first"),
                grant("cmd-2", "tok-2", "codex", "second"),
            ],
            at(0),
        )
        .unwrap()
}

/// Fix round 0106c1r6, A2: decoding grants once per read keyed by `LiftId`
/// clears when two starts consume two valid grants and refuses when a second
/// lifted start consumes a mismatched grant.
#[test]
fn two_lifted_starts_consuming_two_grants_clear_and_refuse_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    let end = at(3600);
    append_cooling(&mut store, "run-a", "claude", "first", end, "live-1");
    append_cooling(&mut store, "run-a", "codex", "second", end, "live-2");
    let grants = two_grants(&mut store, end);
    let start = |probe, lift, provider, route| ProbeStart {
        probe,
        lift: Some(lift),
        run_id: "run-a",
        effect_id: "eff",
        site: "",
        rounds: 1,
        provider,
        route,
    };
    let s1 = store
        .start_probe(&start("tok-1", grants[0], "claude", "first"), at(5))
        .unwrap();
    let s2 = store
        .start_probe(&start("tok-2", grants[1], "codex", "second"), at(6))
        .unwrap();
    store.answer_probe(s1.id, at(10)).unwrap();
    store.answer_probe(s2.id, at(11)).unwrap();
    assert!(store.cooldowns_in_force(at(60)).unwrap().is_empty());
    assert!(store.cooldown("claude", "first", at(60)).unwrap().is_none());
    assert!(store.cooldown("codex", "second", at(60)).unwrap().is_none());

    let dir2 = tempfile::tempdir().unwrap();
    let mut store2 = Store::open(&dir2.path().join("forge.db")).unwrap();
    planted_run(&store2, "run-a");
    append_cooling(&mut store2, "run-a", "claude", "first", end, "live-1");
    let grants2 = two_grants(&mut store2, end);
    store2
        .start_probe(&start("tok-1", grants2[0], "claude", "first"), at(5))
        .unwrap();
    let bad_seq: i64 = store2
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'tok-2', ?1, 'run-a', 'eff', '', 1, 'codex', 'wrong-route', 1, ?2)
             RETURNING seq",
            params![grants2[1].0, at(6).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    assert_in_force_readers_refuse(&mut store2, at(60), true, |e| {
        matches!(
            e,
            StoreError::Queue(QueueRefusal::LiftProbeGrant { seq, lift })
                if *seq == bad_seq && *lift == grants2[1].0
        )
    });
}

/// Fix round 0106c1r6, I2: `quick_check_table` maps canonical DDL violations to
/// typed `TableConstraint::{NotNull, Check}` (never raw SQLite `quick_check`
/// text), and `QueueSchemaDrift.kind` distinguishes `Table`, `Index`, and
/// `Trigger`.
#[test]
fn typed_schema_kinds_and_mapped_constraints_refuse_by_typed_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    store
        .conn
        .execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', 'run-a', 'eff', '', 1, 'tok', 'claude', 'first', 200, '', 'why', 100);
             PRAGMA ignore_check_constraints = OFF;",
        )
        .unwrap();
    let err = store.cooldowns_in_force(at(60)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "the journal's provider_lifts row 1 violates lift_operator_named"
    );
    assert!(
        matches!(
            err,
            StoreError::Queue(QueueRefusal::TableConstraint(ref v))
                if v.table == LIFT_TABLE
                    && v.constraint == TableConstraint::Check(SchemaCheck::LiftOperatorNamed)
                    && v.seq == Some(1)
        ),
        "expected typed Check(LiftOperatorNamed), got {err:?}"
    );
    assert_eq!(SchemaObjectKind::Table.as_str(), "table");
    assert_eq!(SchemaObjectKind::Index.as_str(), "index");
    assert_eq!(SchemaObjectKind::Trigger.as_str(), "trigger");
}

/// Fix round 0106c1r6, I2: violations SQLite reports without a mapped canonical
/// constraint fall into `TableConstraint::Unmapped` carrying the table and
/// `seq`, and every canonical foreign-key parent maps by variant.
#[test]
fn unmapped_quick_check_and_foreign_key_violations_carry_table_and_seq() {
    let mem = Connection::open_in_memory().unwrap();
    mem.execute_batch(
        "CREATE TABLE custom_tbl (seq INTEGER PRIMARY KEY, x INTEGER CHECK (x > 10));
         PRAGMA ignore_check_constraints = ON;
         INSERT INTO custom_tbl (seq, x) VALUES (7, 1);
         PRAGMA ignore_check_constraints = OFF;",
    )
    .unwrap();
    let unmapped_qc = super::quick_check_table(
        &mem,
        "custom_tbl",
        "PRAGMA quick_check(custom_tbl)",
        "SELECT seq, NULL FROM custom_tbl WHERE 0",
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(
            unmapped_qc,
            StoreError::Queue(QueueRefusal::TableConstraint(ref v))
                if v.table == "custom_tbl"
                    && v.seq.is_none()
                    && matches!(
                        &v.constraint,
                        TableConstraint::Unmapped {
                            table: "custom_tbl",
                            seq: None,
                            detail,
                        } if detail.contains("CHECK")
                    )
        ),
        "expected Unmapped quick_check violation, got {unmapped_qc:?}"
    );

    mem.execute_batch(
        "CREATE TABLE other_parent (id TEXT PRIMARY KEY);
         CREATE TABLE custom_child (seq INTEGER PRIMARY KEY, pid TEXT REFERENCES other_parent(id));
         PRAGMA foreign_keys = OFF;
         INSERT INTO custom_child (seq, pid) VALUES (9, 'missing');",
    )
    .unwrap();
    let unmapped_fk = super::foreign_key_check_table(
        &mem,
        "custom_child",
        "PRAGMA foreign_key_check(custom_child)",
    )
    .unwrap_err();
    assert_eq!(
        unmapped_fk.to_string(),
        "the journal's custom_child row 9 violates foreign key to other_parent"
    );
    assert!(
        matches!(
            unmapped_fk,
            StoreError::Queue(QueueRefusal::TableConstraint(ref v))
                if v.table == "custom_child"
                    && v.seq == Some(9)
                    && matches!(
                        &v.constraint,
                        TableConstraint::Unmapped {
                            table: "custom_child",
                            seq: Some(9),
                            detail,
                        } if detail == "foreign key to other_parent"
                    )
        ),
        "expected Unmapped FK violation, got {unmapped_fk:?}"
    );

    assert_eq!(
        super::parse_foreign_key_parent("runs"),
        Some(ForeignKeyParent::Runs)
    );
    assert_eq!(
        super::parse_foreign_key_parent("events"),
        Some(ForeignKeyParent::Events)
    );
    assert_eq!(
        super::parse_foreign_key_parent("provider_lifts"),
        Some(ForeignKeyParent::ProviderLifts)
    );
    assert_eq!(
        super::parse_foreign_key_parent("provider_lift_probes"),
        Some(ForeignKeyParent::ProviderLiftProbes)
    );
    assert_eq!(super::parse_foreign_key_parent("other_parent"), None);
}

/// Fix round 0106c1r6 (ruling 2 / ruling 9 removal control): `parse_schema_object_kind`
/// matches `table`, `index`, and `trigger` exhaustively and rejects unknown or
/// empty kinds instead of labelling them `Trigger`, while `read_table_objects`'s
/// `type IN ('table', 'index', 'trigger')` predicate excludes views.
#[test]
fn schema_object_kind_parses_exhaustively_and_sql_filter_excludes_views() {
    assert_eq!(
        super::parse_schema_object_kind("table"),
        Some(SchemaObjectKind::Table)
    );
    assert_eq!(
        super::parse_schema_object_kind("index"),
        Some(SchemaObjectKind::Index)
    );
    assert_eq!(
        super::parse_schema_object_kind("trigger"),
        Some(SchemaObjectKind::Trigger)
    );
    assert_eq!(super::parse_schema_object_kind("view"), None);
    assert_eq!(super::parse_schema_object_kind(""), None);

    let mem = Connection::open_in_memory().unwrap();
    mem.execute_batch(
        "CREATE TABLE sample (seq INTEGER PRIMARY KEY);
         CREATE VIEW sample_view AS SELECT seq FROM sample;",
    )
    .unwrap();
    let objs = read_table_objects(&mem, "sample_view").unwrap();
    assert!(
        objs.is_empty(),
        "views must be excluded by SQL filter: {objs:?}"
    );
}

/// Fix round 0106c1r6 (rulings 2 and 9): pin every `NotNullColumn` and
/// `ForeignKeyParent` variant's `Display` name and hold `COOLDOWN_NOT_NULLS`,
/// `LIFT_NOT_NULLS`, `PROBE_NOT_NULLS`, and `ForeignKeyParent` to the live
/// canonical v8 DDL via SQLite's `PRAGMA table_info` and `PRAGMA foreign_key_list`.
#[test]
fn ddl_not_null_columns_and_foreign_key_parents_are_pinned_to_the_migrations() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();

    let not_null_cols = |table: &str| -> Vec<String> {
        let mut stmt = store
            .conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        stmt.query_map([], |row| {
            let name: String = row.get(1)?;
            let notnull: i64 = row.get(3)?;
            Ok((name, notnull))
        })
        .unwrap()
        .map(Result::unwrap)
        .filter(|(_, notnull)| *notnull == 1)
        .map(|(name, _)| name)
        .collect()
    };

    assert_eq!(
        not_null_cols(COOLDOWN_TABLE),
        COOLDOWN_NOT_NULLS
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        not_null_cols(LIFT_TABLE),
        LIFT_NOT_NULLS
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        not_null_cols(LIFT_PROBE_TABLE),
        PROBE_NOT_NULLS
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );

    let fk_parents = |table: &str| -> std::collections::BTreeSet<String> {
        let mut stmt = store
            .conn
            .prepare(&format!("PRAGMA foreign_key_list({table})"))
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(2))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };

    assert_eq!(
        fk_parents(COOLDOWN_TABLE),
        [ForeignKeyParent::Runs, ForeignKeyParent::Events]
            .into_iter()
            .map(|p| p.to_string())
            .collect()
    );
    assert_eq!(
        fk_parents(LIFT_TABLE),
        [ForeignKeyParent::Runs]
            .into_iter()
            .map(|p| p.to_string())
            .collect()
    );
    assert_eq!(
        fk_parents(LIFT_PROBE_TABLE),
        [
            ForeignKeyParent::Runs,
            ForeignKeyParent::ProviderLifts,
            ForeignKeyParent::ProviderLiftProbes,
        ]
        .into_iter()
        .map(|p| p.to_string())
        .collect()
    );
}

mod backend;
