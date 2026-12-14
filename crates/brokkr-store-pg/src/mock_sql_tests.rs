//! Fidelity tests for the offline PostgreSQL mock (`test_support`): each
//! modelled statement answers the rows and affected counts PostgreSQL would
//! for rows its `WHERE` clause must skip, and the mock refuses statements it
//! does not model (`#1455` Slice 2B).

use crate::claim::NEXT_PENDING_SQL as CLAIM_WALK;
use crate::test_support::{CooldownDbRow, LatchDbRow, MockPgServer, QueueRow};
use crate::{PgClient, PgError};

const LEASE: &str = "1:D1";

fn entry(status: &str, lease: Option<&str>, run: Option<&str>) -> QueueRow {
    (
        "{}".into(),
        5,
        status.into(),
        lease.map(Into::into),
        None,
        run.map(Into::into),
        "2026-12-09T00:00:00Z".into(),
    )
}

fn seeded(rows: Vec<(i64, QueueRow)>) -> (MockPgServer, PgClient) {
    let srv = MockPgServer::start();
    srv.db.lock().unwrap().queue_entries.extend(rows);
    let client = PgClient::connect(&srv.config()).unwrap();
    (srv, client)
}

fn affected(client: &mut PgClient, sql: &str, params: &[Option<&str>]) -> u64 {
    client.query(sql, params).unwrap().rows_affected
}

fn rows(client: &mut PgClient, sql: &str, params: &[Option<&str>]) -> Vec<Vec<Option<String>>> {
    let res = client.query(sql, params).unwrap();
    res.rows.into_iter().map(|row| row.columns).collect()
}

fn cooldown(
    run: &str,
    event_seq: i64,
    site: &str,
    rounds: i64,
    held: Option<i64>,
) -> CooldownDbRow {
    (
        run.into(),
        event_seq,
        site.into(),
        "openai".into(),
        "responses".into(),
        0,
        "2099-01-01T00:00:00Z".into(),
        Some(30),
        rounds,
        1,
        held,
        held.map(|_| 60),
    )
}

fn latch(entry: i64, released: bool) -> LatchDbRow {
    let release = |text: &str| released.then(|| text.to_string());
    (
        entry,
        "drifted".into(),
        "op".into(),
        "why".into(),
        "2026-12-09T00:00:00Z".into(),
        release("op"),
        release("released"),
        release("2026-12-09T00:00:01Z"),
    )
}

/// Two pending entries, 1 and 2, under `latches`.
fn two_pending_latched(
    latches: impl IntoIterator<Item = (i64, LatchDbRow)>,
) -> (MockPgServer, PgClient) {
    let (srv, client) = seeded(vec![
        (1, entry("pending", None, None)),
        (2, entry("pending", None, None)),
    ]);
    srv.db.lock().unwrap().queue_latches.extend(latches);
    (srv, client)
}

#[test]
fn mock_queue_position_counts_only_active_entries_ahead_in_one_realm() {
    let (srv, mut client) = seeded(vec![
        (1, entry("pending", None, None)),
        (2, entry("claimed", Some(LEASE), None)),
        (3, entry("claimed", Some(LEASE), Some("run-3"))),
        (4, entry("done", None, Some("run-4"))),
        (5, entry("claimed", Some(LEASE), Some(""))),
        (6, entry("pending", None, None)),
    ]);
    srv.db
        .lock()
        .unwrap()
        .queue_realms
        .insert(6, "other".into());
    let position = "SELECT COUNT(*) + 1 FROM brokkr_queue_entries
     WHERE (status IN ('pending', 'held', 'launching') OR (status = 'claimed' AND COALESCE(run_id, '') = ''))
       AND realm IS NOT DISTINCT FROM $3
       AND (priority > $1::bigint OR (priority = $1::bigint AND id < $2::bigint))";
    assert_eq!(
        rows(&mut client, position, &[Some("5"), Some("9"), None]),
        vec![vec![Some("4".to_string())]]
    );
    assert_eq!(
        rows(
            &mut client,
            position,
            &[Some("5"), Some("9"), Some("other")]
        ),
        vec![vec![Some("2".to_string())]]
    );
}

#[test]
fn mock_launching_lease_updates_skip_linked_foreign_and_missing_rows() {
    let (srv, mut client) = seeded(vec![
        (1, entry("launching", Some(LEASE), None)),
        (2, entry("launching", Some(LEASE), Some("run-2"))),
        (3, entry("pending", None, None)),
    ]);
    let stands = "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2";
    for (id, lease, found) in [
        ("1", LEASE, 1),
        ("1", "2:D2", 0),
        ("2", LEASE, 0),
        ("3", LEASE, 0),
    ] {
        assert_eq!(
            rows(&mut client, stands, &[Some(id), Some(lease)]).len(),
            found,
            "entry {id}"
        );
    }
    let link = "UPDATE brokkr_queue_entries SET status = 'claimed', run_id = $1 WHERE id = $2::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $3";
    let reclaim = "UPDATE brokkr_queue_entries SET status = 'pending', claimed_by = NULL, claimed_at = NULL WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2";
    let hold = "UPDATE brokkr_queue_entries SET status = 'held', claimed_by = NULL, claimed_at = NULL WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2";
    let reconcile_link = "UPDATE brokkr_queue_entries SET status = 'claimed', run_id = $1, claimed_by = $3 WHERE id = $2::bigint AND status = 'launching' AND run_id IS NULL";
    for id in ["2", "3", "9"] {
        assert_eq!(
            affected(&mut client, link, &[Some("run-x"), Some(id), Some(LEASE)]),
            0
        );
        assert_eq!(affected(&mut client, reclaim, &[Some(id), Some(LEASE)]), 0);
        assert_eq!(affected(&mut client, hold, &[Some(id), Some(LEASE)]), 0);
        assert_eq!(
            affected(
                &mut client,
                reconcile_link,
                &[Some("run-x"), Some(id), Some(LEASE)]
            ),
            0
        );
    }
    assert_eq!(
        affected(&mut client, link, &[Some("run-1"), Some("1"), Some("2:D2")]),
        0
    );
    assert_eq!(
        affected(&mut client, reclaim, &[Some("1"), Some("2:D2")]),
        0
    );
    assert_eq!(affected(&mut client, hold, &[Some("1"), Some("2:D2")]), 0);
    assert_eq!(
        affected(&mut client, link, &[Some("run-1"), Some("1"), Some(LEASE)]),
        1
    );
    let db = srv.db.lock().unwrap();
    assert_eq!(db.queue_entries[&1].2, "claimed");
    assert_eq!(db.queue_entries[&1].5.as_deref(), Some("run-1"));
}

#[test]
fn mock_linked_claim_adopt_spawn_and_payload_updates_need_their_row() {
    let (_srv, mut client) = seeded(vec![
        (1, entry("claimed", Some(LEASE), Some("run-1"))),
        (2, entry("claimed", Some(LEASE), None)),
        (3, entry("launching", Some(LEASE), Some("run-3"))),
    ]);
    let adopt = "UPDATE brokkr_queue_entries SET claimed_by = $3 WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND spawned_at IS NULL AND claimed_by = $2";
    let spawn = "UPDATE brokkr_queue_entries SET spawned_at = COALESCE(spawned_at, $2) WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND claimed_by = $3";
    let spawned = "SELECT spawned_at FROM brokkr_queue_entries WHERE id = $1::bigint";
    let repin = "UPDATE brokkr_queue_entries SET payload = $2 WHERE id = $1::bigint";
    let lease_run = "UPDATE brokkr_runs SET claim_lease = $2 WHERE run_id = $1";
    for id in ["2", "3", "9"] {
        assert_eq!(
            affected(&mut client, adopt, &[Some(id), Some(LEASE), Some("2:D2")]),
            0
        );
        assert_eq!(
            affected(&mut client, spawn, &[Some(id), Some("now"), Some(LEASE)]),
            0
        );
    }
    assert_eq!(
        rows(&mut client, spawned, &[Some("9")]),
        Vec::<Vec<Option<String>>>::new()
    );
    assert_eq!(rows(&mut client, spawned, &[Some("1")]), vec![vec![None]]);
    assert_eq!(affected(&mut client, repin, &[Some("9"), Some("{}")]), 0);
    assert_eq!(
        affected(&mut client, lease_run, &[Some("no-run"), Some(LEASE)]),
        0
    );
    assert_eq!(
        rows(
            &mut client,
            "SELECT claim_lease FROM brokkr_runs WHERE run_id = $1",
            &[Some("no-run")]
        ),
        Vec::<Vec<Option<String>>>::new()
    );
}

#[test]
fn mock_latch_reads_and_releases_skip_other_entries_and_released_latches() {
    let (_srv, mut client) = two_pending_latched([
        (1, latch(2, false)),
        (2, latch(1, true)),
        (3, latch(2, true)),
        (4, latch(1, false)),
    ]);
    let standing = "SELECT seq, finding FROM brokkr_queue_latches WHERE entry_id = $1::bigint AND released_at IS NULL ORDER BY seq DESC LIMIT 1";
    let latched = |seq: &str| vec![vec![Some(seq.to_string()), Some("drifted".to_string())]];
    assert_eq!(rows(&mut client, standing, &[Some("2")]), latched("1"));
    let release = "UPDATE brokkr_queue_latches SET released_by = $2, released_reason = $3, released_at = $4 WHERE entry_id = $1::bigint AND released_at IS NULL";
    assert_eq!(
        affected(
            &mut client,
            release,
            &[Some("2"), Some("op"), Some("r"), Some("t")]
        ),
        1
    );
    assert_eq!(
        affected(
            &mut client,
            release,
            &[Some("2"), Some("op"), Some("r"), Some("t")]
        ),
        0
    );
    assert_eq!(
        rows(&mut client, standing, &[Some("2")]),
        Vec::<Vec<Option<String>>>::new()
    );
    assert_eq!(rows(&mut client, standing, &[Some("1")]), latched("4"));
}

#[test]
fn mock_cooldown_round_reads_match_run_event_and_site() {
    let (srv, mut client) = seeded(Vec::new());
    srv.db.lock().unwrap().cooldowns.extend([
        (1, cooldown("run-a", 2, "s", 1, Some(1))),
        (2, cooldown("run-b", 2, "s", 1, Some(1))),
        (3, cooldown("run-a", 3, "s", 1, Some(1))),
        (4, cooldown("run-a", 2, "t", 1, Some(1))),
        (5, cooldown("run-a", 2, "s", 2, None)),
    ]);
    let rounds = "SELECT seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at FROM brokkr_provider_cooldowns WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3 ORDER BY rounds ASC";
    let held = "SELECT seq, rounds, max_seconds FROM brokkr_provider_cooldowns WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3 AND held IS NOT NULL ORDER BY rounds ASC";
    let args = [Some("run-a"), Some("2"), Some("s")];
    let seqs = |found: Vec<Vec<Option<String>>>| -> Vec<Option<String>> {
        found.into_iter().map(|row| row[0].clone()).collect()
    };
    assert_eq!(
        seqs(rows(&mut client, rounds, &args)),
        [Some("1".into()), Some("5".into())]
    );
    assert_eq!(
        rows(&mut client, held, &args),
        vec![vec![
            Some("1".to_string()),
            Some("1".to_string()),
            Some("60".to_string())
        ]]
    );
}

#[test]
fn mock_session_locks_are_reentrant_and_release_only_for_their_owner() {
    let srv = MockPgServer::start();
    let mut owner = PgClient::connect(&srv.config()).unwrap();
    let mut other = PgClient::connect(&srv.config()).unwrap();
    let try_lock = "SELECT pg_try_advisory_lock($1::bigint)";
    let unlock = "SELECT pg_advisory_unlock($1::bigint)";
    let answer = |client: &mut PgClient, sql| rows(client, sql, &[Some("77")])[0][0].clone();
    let yes = Some("t".to_string());
    let no = Some("f".to_string());
    assert_eq!(answer(&mut owner, try_lock), yes);
    assert_eq!(answer(&mut owner, try_lock), yes);
    assert_eq!(answer(&mut other, try_lock), no);
    assert_eq!(answer(&mut other, unlock), no);
    assert_eq!(answer(&mut owner, unlock), yes);
    assert_eq!(answer(&mut other, try_lock), no);
    assert_eq!(answer(&mut owner, unlock), yes);
    assert_eq!(answer(&mut other, try_lock), yes);
}

#[test]
fn mock_schema_bump_and_alter_model_only_what_postgres_would_do() {
    let (srv, mut client) = seeded(Vec::new());
    srv.db
        .lock()
        .unwrap()
        .schema_meta
        .insert("coordination".into(), 3);
    let bump = "UPDATE brokkr_pg_schema_meta SET version = $2::integer WHERE component = $1 AND version = $3::integer";
    assert_eq!(
        affected(
            &mut client,
            bump,
            &[Some("coordination"), Some("5"), Some("4")]
        ),
        0
    );
    assert_eq!(
        affected(
            &mut client,
            bump,
            &[Some("coordination"), Some("4"), Some("3")]
        ),
        1
    );
    for unmodelled in [
        "ALTER TABLE brokkr_queue_entries DROP COLUMN spawned_at",
        "ALTER TABLE brokkr_queue_entries ADD COLUMN spawned_at TEXT NOT NULL",
        "SELECT e.id, e.status, e.priority, e.payload, e.added_at, e.run_id, e.claimed_by FROM brokkr_queue_entries e",
    ] {
        let refused = client.query(unmodelled, &[]).unwrap_err();
        assert!(
            matches!(&refused, PgError::Server { sqlstate, .. } if sqlstate == "42601"),
            "{unmodelled}: {refused:?}"
        );
    }
}

fn assert_walk_refused(client: &mut PgClient, sql: &str) {
    let refused = client
        .in_transaction(
            |tx| tx.query(sql, &[None, None, None, Some("2")]),
            std::convert::identity,
        )
        .unwrap_err();
    assert!(matches!(refused, PgError::Server { .. }), "{refused:?}");
}

#[test]
fn mock_claim_walk_skips_only_the_entry_a_standing_latch_names() {
    let (_srv, mut client) = two_pending_latched([(1, latch(1, false))]);
    let found = rows(&mut client, CLAIM_WALK, &[None, None, None, Some("2")]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0][0].as_deref(), Some("2"));

    let predicate = "AND NOT EXISTS (SELECT 1 FROM brokkr_queue_latches l WHERE l.entry_id = brokkr_queue_entries.id AND l.released_at IS NULL)";
    for broken in [
        CLAIM_WALK.replace(predicate, ""),
        CLAIM_WALK.replace("AND l.released_at IS NULL", "AND l.released_at IS NOT NULL"),
    ] {
        assert_walk_refused(&mut client, &broken);
    }
}

#[test]
fn mock_claim_walk_reads_one_realm_and_refuses_a_walk_that_names_none() {
    let (srv, mut client) = seeded(vec![
        (1, entry("pending", None, None)),
        (2, entry("pending", None, None)),
    ]);
    srv.db
        .lock()
        .unwrap()
        .queue_realms
        .insert(1, "alpha".into());
    let first =
        |client: &mut PgClient, realm| rows(client, CLAIM_WALK, &[None, None, realm, Some("2")]);
    assert_eq!(
        first(&mut client, Some("alpha"))[0][0].as_deref(),
        Some("1")
    );
    assert_eq!(first(&mut client, None)[0][0].as_deref(), Some("2"));
    assert!(first(&mut client, Some("beta")).is_empty());
    let unscoped = CLAIM_WALK.replace("AND realm IS NOT DISTINCT FROM $3", "");
    assert_walk_refused(&mut client, &unscoped);
}

#[test]
fn mock_queue_merge_sql_matches_exact_predicates_enforces_fk_and_table_presence() {
    let (srv, mut client) = seeded(vec![(1, entry("claimed", Some(LEASE), Some("run-1")))]);
    let insert_merge = "INSERT INTO brokkr_queue_merges (entry_id, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4)";

    let fk_err = client
        .query(
            insert_merge,
            &[
                Some("999"),
                Some("op"),
                Some("merged"),
                Some("2026-12-09T00:00:00Z"),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(&fk_err, PgError::Server { sqlstate, .. } if sqlstate == "23503"),
        "{fk_err:?}"
    );

    let mutated_awaited = concat!(
        "SELECT w.awaits, w.condition, e.status, e.run_id, ",
        "(EXISTS (SELECT 1 FROM brokkr_queue_merges m WHERE m.entry_id = e.id))::int ",
        "FROM brokkr_queue_waits w JOIN brokkr_queue_entries e ON e.id = w.awaits ",
        "WHERE w.entry_id = $1::bigint AND FALSE ORDER BY w.awaits ASC"
    );
    let syntax_err = client.query(mutated_awaited, &[Some("1")]).unwrap_err();
    assert!(
        matches!(&syntax_err, PgError::Server { sqlstate, .. } if sqlstate == "42601"),
        "{syntax_err:?}"
    );

    srv.db
        .lock()
        .unwrap()
        .omit_tables
        .insert("brokkr_queue_merges".into());
    let awaited = concat!(
        "SELECT w.awaits, w.condition, e.status, e.run_id, ",
        "(EXISTS (SELECT 1 FROM brokkr_queue_merges m WHERE m.entry_id = e.id))::int ",
        "FROM brokkr_queue_waits w JOIN brokkr_queue_entries e ON e.id = w.awaits ",
        "WHERE w.entry_id = $1::bigint ORDER BY w.awaits ASC"
    );
    let select_entry = format!("{MERGE_SNAPSHOT_PREFIX_SQL} WHERE e.id = $1::bigint");
    let list_entries = format!("{MERGE_SNAPSHOT_PREFIX_SQL} WHERE e.status <> 'dropped' ORDER BY CASE WHEN e.status IN ('pending', 'held', 'launching') OR COALESCE(run_id, '') = '' THEN 0 ELSE 1 END, e.priority DESC, e.id ASC");
    let queries = [
        (awaited, &[Some("1")][..]),
        (select_entry.as_str(), &[Some("1")][..]),
        (list_entries.as_str(), &[][..]),
        (
            insert_merge,
            &[
                Some("1"),
                Some("op"),
                Some("merged"),
                Some("2026-12-09T00:00:00Z"),
            ][..],
        ),
    ];
    assert!(rows(
        &mut client,
        INFO_SCHEMA_COLS_SQL,
        &[Some("brokkr_queue_merges")]
    )
    .is_empty());
    for (sql, params) in queries {
        let missing_err = client.query(sql, params).unwrap_err();
        assert!(
            matches!(&missing_err, PgError::Server { sqlstate, .. } if sqlstate == "42P01"),
            "{sql}: {missing_err:?}"
        );
    }

    {
        let mut db = srv.db.lock().unwrap();
        db.omit_tables.remove("brokkr_queue_merges");
        db.denied_tables.insert("brokkr_queue_merges".into());
    }
    assert!(rows(
        &mut client,
        INFO_SCHEMA_COLS_SQL,
        &[Some("brokkr_queue_merges")]
    )
    .is_empty());
    for (sql, params) in queries {
        let denied_err = client.query(sql, params).unwrap_err();
        assert!(
            matches!(&denied_err, PgError::Server { sqlstate, .. } if sqlstate == "42501"),
            "{sql}: {denied_err:?}"
        );
    }
}

const INFO_SCHEMA_COLS_SQL: &str = "SELECT column_name, data_type, is_nullable FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = $1";
const MERGE_SNAPSHOT_PREFIX_SQL: &str = "SELECT e.id, e.status, e.priority, e.payload, e.added_at, e.run_id, (SELECT MAX(r.seq) FROM brokkr_queue_repins r WHERE r.entry_id = e.id), l.seq, l.finding, e.realm, (EXISTS (SELECT 1 FROM brokkr_queue_merges m WHERE m.entry_id = e.id))::int FROM brokkr_queue_entries e LEFT JOIN LATERAL ( SELECT seq, finding FROM brokkr_queue_latches WHERE entry_id = e.id AND released_at IS NULL ORDER BY seq DESC LIMIT 1 ) l ON TRUE";

#[test]
fn mock_queue_merge_column_grants_gate_catalog_and_exists_predicates() {
    let srv = MockPgServer::start();
    let mut client = PgClient::connect(&srv.config()).unwrap();
    let catalog_probe = "SELECT has_any_column_privilege(c.oid, 'SELECT')::int FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = current_schema() AND c.relname = $1 AND c.relkind IN ('r', 'p')";
    let catalog_cols = crate::test_support::schema_sql::CATALOG_COLUMNS_SQL;
    let format_type_cols = crate::test_support::schema_sql::FORMAT_TYPE_COLUMNS_SQL;
    let select_entry = format!("{MERGE_SNAPSHOT_PREFIX_SQL} WHERE e.id = $1::bigint");

    {
        let mut db = srv.db.lock().unwrap();
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            ["reason".into()].into_iter().collect(),
        );
        db.column_domain_types.insert(
            ("brokkr_queue_merges".into(), "reason".into()),
            "merge_reason".into(),
        );
    }
    assert_eq!(
        rows(&mut client, catalog_probe, &[Some("brokkr_queue_merges")]),
        vec![vec![Some("1".into())]]
    );
    assert_eq!(
        rows(&mut client, catalog_cols, &[Some("brokkr_queue_merges")]),
        vec![
            vec![Some("seq".into()), None, None, Some("0".into())],
            vec![Some("entry_id".into()), None, None, Some("0".into())],
            vec![Some("operator".into()), None, None, Some("0".into())],
            vec![
                Some("reason".into()),
                Some("text".into()),
                Some("NO".into()),
                Some("1".into()),
            ],
            vec![Some("recorded_at".into()), None, None, Some("0".into())],
        ]
    );
    let format_rows = rows(
        &mut client,
        format_type_cols,
        &[Some("brokkr_queue_merges")],
    );
    assert_eq!(format_rows[3][1].as_deref(), Some("merge_reason"));
    assert_eq!(format_rows[0][1].as_deref(), Some("bigint"));
    assert_eq!(
        rows(
            &mut client,
            INFO_SCHEMA_COLS_SQL,
            &[Some("brokkr_queue_merges")]
        )
        .len(),
        1
    );
    let err = client.query(&select_entry, &[Some("1")]).unwrap_err();
    assert!(
        matches!(&err, PgError::Server { sqlstate, .. } if sqlstate == "42501"),
        "missing entry_id SELECT must fail with 42501: {err:?}"
    );

    srv.db.lock().unwrap().column_select_grants.insert(
        "brokkr_queue_merges".into(),
        ["entry_id".into()].into_iter().collect(),
    );
    assert!(rows(&mut client, &select_entry, &[Some("1")]).is_empty());

    {
        let mut db = srv.db.lock().unwrap();
        db.column_select_grants.clear();
        db.denied_tables.insert("brokkr_queue_merges".into());
        db.table_reference_grants.insert("brokkr_worktrees".into());
        db.denied_tables.insert("brokkr_worktrees".into());
    }
    let denied_rows = rows(&mut client, catalog_cols, &[Some("brokkr_queue_merges")]);
    assert_eq!(denied_rows.len(), 5);
    assert!(denied_rows.iter().all(|r| r[3].as_deref() == Some("0")));
    assert_eq!(
        rows(
            &mut client,
            INFO_SCHEMA_COLS_SQL,
            &[Some("brokkr_worktrees")]
        )
        .len(),
        7
    );
    assert_eq!(
        rows(&mut client, catalog_probe, &[Some("brokkr_worktrees")]),
        vec![vec![Some("0".into())]]
    );
    srv.db
        .lock()
        .unwrap()
        .omit_tables
        .insert("brokkr_queue_merges".into());
    assert!(rows(&mut client, catalog_cols, &[Some("brokkr_queue_merges")]).is_empty());
}

#[test]
fn mock_queue_merge_insert_grant_exposes_info_schema_without_select() {
    let srv = MockPgServer::start();
    let mut client = PgClient::connect(&srv.config()).unwrap();
    let catalog_cols = crate::test_support::schema_sql::CATALOG_COLUMNS_SQL;
    {
        let mut db = srv.db.lock().unwrap();
        db.table_insert_grants.insert("brokkr_queue_merges".into());
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            ["entry_id".into()].into_iter().collect(),
        );
    }
    assert_eq!(
        rows(
            &mut client,
            INFO_SCHEMA_COLS_SQL,
            &[Some("brokkr_queue_merges")]
        )
        .len(),
        5
    );
    let cat_rows = rows(&mut client, catalog_cols, &[Some("brokkr_queue_merges")]);
    assert_eq!(cat_rows.len(), 5);
    assert_eq!(cat_rows[0][1].as_deref(), Some("bigint"));
    assert_eq!(cat_rows[0][3].as_deref(), Some("0"));
    assert_eq!(cat_rows[1][3].as_deref(), Some("1"));
}
