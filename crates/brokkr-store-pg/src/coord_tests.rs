//! Offline tests for `PgCoordinationStore` and `PgStore` queue, `FOR UPDATE SKIP LOCKED`,
//! and idempotent provider cooldown catch-up.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::ending::Ending;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, Claimed, CoordinationStore, EventLog, Judgement,
    SqlitePorts,
};
use brokkr_store::{
    Attribution, EntryId, EntryState, NewEntry, QueueCommand, QueueRefusal, Store, StoreError,
    Wait, WaitOn,
};
use serde_json::json;

use crate::test_support::{
    claim_admitting, sample_manifest as manifest, sealed_env as env, MockPgServer,
};
use crate::{PgCoordinationStore, PgEventLog, PgStore};

fn claimed(outcome: Result<ClaimOutcome, StoreError>) -> Claimed {
    match outcome.unwrap() {
        ClaimOutcome::Claimed(claimed) => claimed,
        other => panic!("expected a claim, got {other:?}"),
    }
}

fn connect_coord_pair() -> (MockPgServer, PgCoordinationStore, PgStore) {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let coord = PgCoordinationStore::connect(&cfg).expect("coord");
    let unified = PgStore::connect(&cfg).expect("unified");
    (srv, coord, unified)
}

const MERGE_BY: Attribution<'_> = Attribution {
    operator: "reviewer",
    reason: "PR #42 at abc0123",
};

fn merge_payload(realm: Option<&str>, fallback: &str) -> String {
    match realm {
        Some(realm) => format!(r#"{{"map":{{"ambient":{{"realm":"{realm}"}}}}}}"#),
        None => fallback.to_string(),
    }
}

fn assert_standing(
    coord: &dyn CoordinationStore,
    id: EntryId,
    realm: Option<&str>,
    position: Option<u32>,
    state: &EntryState,
) {
    let entry = coord.queue_entry(id).unwrap();
    assert_eq!(
        (entry.realm.as_deref(), entry.position, &entry.state),
        (realm, position, state)
    );
    let listed = coord.list_queue().unwrap();
    let row = listed.iter().find(|row| row.id == id).unwrap();
    assert_eq!(
        (row.realm.as_deref(), row.position, &row.state),
        (realm, position, state)
    );
}

fn enqueue_merge_pair(
    coord: &dyn CoordinationStore,
    now: &str,
    realms: (Option<&str>, Option<&str>),
) -> (EntryId, EntryId, Wait) {
    let (prereq_realm, dep_realm) = realms;
    let prereq_payload = merge_payload(prereq_realm, "A");
    let dep_payload = merge_payload(dep_realm, "B");
    let prerequisite = coord
        .enqueue(
            &NewEntry {
                payload: &prereq_payload,
                priority: 0,
                waits: &[],
            },
            now,
        )
        .unwrap();
    let wait: Wait = format!("{prerequisite}:merged").parse().unwrap();
    let dependent = coord
        .enqueue(
            &NewEntry {
                payload: &dep_payload,
                priority: 1,
                waits: &[wait],
            },
            now,
        )
        .unwrap();
    let expected_prereq_pos = if prereq_realm == dep_realm { 2 } else { 1 };
    assert_standing(
        coord,
        prerequisite,
        prereq_realm,
        Some(expected_prereq_pos),
        &EntryState::Queued,
    );
    assert_standing(coord, dependent, dep_realm, Some(1), &EntryState::Queued);
    (prerequisite, dependent, wait)
}

fn merge_wait_sequence(
    coord: &dyn CoordinationStore,
    log: &dyn EventLog,
    realms: (Option<&str>, Option<&str>),
    mut merge: impl FnMut(EntryId) -> Result<(), StoreError>,
) -> EntryId {
    let now = "2026-11-27T12:00:00Z";
    let run = "prerequisite";
    let (prerequisite, dependent, wait) = enqueue_merge_pair(coord, now, realms);

    assert!(matches!(
        merge(EntryId(999)),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(999))))
    ));
    let err = merge(prerequisite).unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::Unstarted(id)) if id == prerequisite));
    assert_eq!(
        err.to_string(),
        format!("queue entry {prerequisite} has started no run, so no merge of its work can be recorded")
    );

    let saw_unmerged = std::cell::Cell::new(false);
    let mut judge = |candidate: &ClaimCandidate<'_>| {
        if candidate.id == dependent
            && candidate.waits.iter().any(|awaited| {
                awaited.wait == wait
                    && matches!(awaited.state, EntryState::Claimed { merged: false, .. })
            })
        {
            saw_unmerged.set(true);
        }
        if candidate.waits.iter().all(|awaited| {
            awaited.wait == wait
                && matches!(awaited.state, EntryState::Claimed { merged: true, .. })
        }) {
            Judgement::Admit
        } else {
            Judgement::Defer
        }
    };
    let ask = ClaimRequest {
        worker: "worker",
        generation: coord.dispatch_hold(17).unwrap(),
        now,
    };
    let mut claim = || coord.claim_next(&ask, &mut judge);
    assert_eq!(claimed(claim()).id, prerequisite);
    assert!(matches!(
        merge(prerequisite),
        Err(StoreError::Queue(QueueRefusal::Launching(id))) if id == prerequisite
    ));
    coord
        .queue_reclaim_port(prerequisite, ask.worker, ask.generation, "released")
        .unwrap();
    assert!(matches!(
        merge(prerequisite),
        Err(StoreError::Queue(QueueRefusal::Unstarted(id))) if id == prerequisite
    ));
    assert_eq!(claimed(claim()).id, prerequisite);
    log.create_run(run, &manifest("prerequisite")).unwrap();
    coord
        .queue_link_port(prerequisite, ask.worker, ask.generation, run, "linked")
        .unwrap();
    assert_eq!(claim().unwrap(), ClaimOutcome::Deferred { judged: 1 });
    assert!(saw_unmerged.get());

    merge(prerequisite).unwrap();
    let merged = EntryState::Claimed {
        run: run.into(),
        merged: true,
    };
    assert_standing(coord, prerequisite, realms.0, None, &merged);
    assert_standing(coord, dependent, realms.1, Some(1), &EntryState::Queued);
    assert_eq!(claimed(claim()).id, dependent);
    prerequisite
}

fn assert_merge_wait_parity(realms: (Option<&str>, Option<&str>)) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("journal.db");
    let sqlite = Store::open(&path).unwrap();
    let mut sqlite_writer = Store::open(&path).unwrap();
    let ports = SqlitePorts::new(&sqlite);
    merge_wait_sequence(&ports, &ports, realms, |entry| {
        sqlite_writer
            .queue_command(entry, QueueCommand::Merged, MERGE_BY)
            .map(|_| ())
    });

    let (srv, _, pg) = connect_coord_pair();
    let prerequisite =
        merge_wait_sequence(&pg, &pg, realms, |entry| pg.queue_merge(entry, MERGE_BY));
    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    let expected = EntryState::Claimed {
        run: "prerequisite".into(),
        merged: true,
    };
    assert_standing(&ro, prerequisite, realms.0, None, &expected);
    let db = srv.db.lock().unwrap();
    assert!(db.created_tables.contains("brokkr_queue_merges"));
    let [(operator, reason, recorded_at)] = db.queue_merges[&prerequisite.0].as_slice() else {
        panic!("one merge witness");
    };
    assert_eq!(operator, MERGE_BY.operator);
    assert_eq!(reason, MERGE_BY.reason);
    brokkr_store::ports::parse_clock(recorded_at).unwrap();
}

#[test]
fn merged_wait_and_unstarted_refusal_match_sqlite() {
    assert_merge_wait_parity((None, None));
}

#[test]
fn cross_realm_merged_wait_releases_dependent_on_sqlite_and_postgres() {
    assert_merge_wait_parity((Some("alpha"), Some("beta")));
}

#[test]
fn same_realm_merged_wait_releases_dependent_on_sqlite_and_postgres() {
    assert_merge_wait_parity((Some("alpha"), Some("alpha")));
}

fn seed_v4_claimed_queue() -> MockPgServer {
    let srv = MockPgServer::start();
    let mut db = srv.db.lock().unwrap();
    for component in ["event_log", "projection", "coordination"] {
        db.schema_meta
            .insert(component.into(), crate::schema::CURRENT_SCHEMA_VERSION);
    }
    db.queue_entries.insert(
        1,
        (
            "A".into(),
            0,
            "claimed".into(),
            Some("1:worker".into()),
            Some("2026-11-27T12:00:00Z".into()),
            Some("run-1".into()),
            "2026-11-27T12:00:00Z".into(),
        ),
    );
    db.queue_entries.insert(
        2,
        (
            "B".into(),
            1,
            "pending".into(),
            None,
            None,
            None,
            "2026-11-27T12:00:00Z".into(),
        ),
    );
    drop(db);
    srv
}

fn assert_pg_permission_denied(err: &crate::PgError, table: &str) {
    let expected = format!("permission denied for table {table}");
    assert!(
        matches!(
            err,
            crate::PgError::Server {
                sqlstate,
                message,
                constraint: None,
            } if sqlstate == "42501" && message == &expected
        ),
        "expected SQLSTATE 42501 for {table}, got {err:?}"
    );
    assert_eq!(err.sqlstate(), Some("42501"));
}

fn assert_store_permission_denied(err: StoreError, table: &str) {
    let StoreError::Io(io_err) = err else {
        panic!("expected StoreError::Io wrapping PgError, got {err:?}");
    };
    let pg_err = io_err
        .get_ref()
        .and_then(|src| src.downcast_ref::<crate::PgError>())
        .expect("StoreError::Io must preserve typed PgError source");
    assert_pg_permission_denied(pg_err, table);
}

#[test]
fn pg_read_only_v4_database_without_queue_merges_table_succeeds_without_ddl() {
    let srv = seed_v4_claimed_queue();
    srv.db
        .lock()
        .unwrap()
        .omit_tables
        .insert("brokkr_queue_merges".into());

    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    let expected_claimed = EntryState::Claimed {
        run: "run-1".into(),
        merged: false,
    };
    assert_eq!(ro.queue_entry(EntryId(1)).unwrap().state, expected_claimed);
    let listed = ro.list_queue().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].state, EntryState::Queued);
    assert_eq!(listed[1].state, expected_claimed);

    crate::worktree_tests::assert_read_only_without_table(&srv, "brokkr_queue_merges");

    // When the additive table does exist, a missing column and a wrong-typed column
    // fail closed with distinguishable exact schema errors.
    {
        let mut db = srv.db.lock().unwrap();
        db.omit_tables.remove("brokkr_queue_merges");
        db.omit_columns
            .insert(("brokkr_queue_merges".into(), "reason".into()));
    }
    let missing_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert!(
        matches!(
            missing_err,
            crate::PgError::IncompatibleSchema(ref msg)
                if msg == "table 'brokkr_queue_merges' missing required column 'reason'"
        ),
        "unexpected missing-column error: {missing_err:?}"
    );

    {
        let mut db = srv.db.lock().unwrap();
        db.omit_columns
            .remove(&("brokkr_queue_merges".into(), "reason".into()));
        db.override_column_meta.insert(
            ("brokkr_queue_merges".into(), "reason".into()),
            ("integer".into(), "NO".into()),
        );
    }
    let type_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert!(
        matches!(
            type_err,
            crate::PgError::IncompatibleSchema(ref msg)
                if msg
                    == "table 'brokkr_queue_merges' column 'reason' has (integer, nullable=NO), expected (text, nullable=NO)"
        ),
        "unexpected wrong-type error: {type_err:?}"
    );
}

fn seed_v4_merged_queue() -> MockPgServer {
    let srv = seed_v4_claimed_queue();
    srv.db.lock().unwrap().queue_merges.insert(
        1,
        vec![(
            "reviewer".into(),
            "PR merged".into(),
            "2026-12-12T00:00:00Z".into(),
        )],
    );
    srv
}

fn assert_queue_reads_denied(ro: &PgStore, table: &str) {
    assert_store_permission_denied(ro.queue_entry(EntryId(1)).unwrap_err(), table);
    assert_store_permission_denied(ro.list_queue().unwrap_err(), table);
}

fn assert_queue_reads_merged(ro: &PgStore) {
    let expected = EntryState::Claimed {
        run: "run-1".into(),
        merged: true,
    };
    assert_eq!(ro.queue_entry(EntryId(1)).unwrap().state, expected);
    assert_eq!(ro.list_queue().unwrap()[1].state, expected);
}

#[test]
fn pg_read_only_missing_privilege_on_queue_merges_surfaces_typed_error() {
    let srv = seed_v4_merged_queue();
    srv.db
        .lock()
        .unwrap()
        .denied_tables
        .insert("brokkr_queue_merges".into());

    // Even though information_schema.columns hides brokkr_queue_merges from an
    // unprivileged role, pg_catalog sees the table and surfaces SQLSTATE 42501
    // instead of succeeding silently or misreporting a missing column.
    let open_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert_pg_permission_denied(&open_err, "brokkr_queue_merges");

    // Once open, revoking SELECT on brokkr_queue_merges must also surface
    // SQLSTATE 42501 on queue_entry/list_queue rather than returning merged=false.
    srv.db
        .lock()
        .unwrap()
        .denied_tables
        .remove("brokkr_queue_merges");
    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert_queue_reads_merged(&ro);

    srv.db
        .lock()
        .unwrap()
        .denied_tables
        .insert("brokkr_queue_merges".into());
    assert_queue_reads_denied(&ro, "brokkr_queue_merges");
}

#[test]
fn pg_read_only_partial_column_grant_on_queue_merges_fails_with_privilege_error() {
    let srv = seed_v4_merged_queue();
    srv.db.lock().unwrap().column_select_grants.insert(
        "brokkr_queue_merges".into(),
        ["reason".to_owned()].into_iter().collect(),
    );

    // Fresh read-only open with SELECT on only `reason` passes the table
    // presence probe, yet required columns exist in pg_catalog without SELECT;
    // it must surface typed SQLSTATE 42501, not IncompatibleSchema.
    let open_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert_pg_permission_denied(&open_err, "brokkr_queue_merges");
}

#[test]
fn pg_read_only_omitted_granted_column_leaves_table_unreadable() {
    let srv = seed_v4_merged_queue();
    {
        let mut db = srv.db.lock().unwrap();
        db.omit_columns
            .insert(("brokkr_queue_merges".into(), "seq".into()));
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            std::collections::BTreeSet::from(["seq".to_owned()]),
        );
    }

    // With SELECT granted only on an omitted column, has_any_column_privilege
    // sees zero readable columns and fails closed with SQLSTATE 42501 before
    // running the column-verification query.
    let denied = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert_pg_permission_denied(&denied, "brokkr_queue_merges");
    assert!(
        !srv.db
            .lock()
            .unwrap()
            .queries
            .iter()
            .any(|sql| sql.contains("pg_catalog.pg_attribute")),
        "presence probe must fail before querying pg_attribute"
    );

    // Granting a remaining column alongside the omitted one lets the probe
    // pass and surfaces the exact missing-column IncompatibleSchema error.
    srv.db
        .lock()
        .unwrap()
        .column_select_grants
        .get_mut("brokkr_queue_merges")
        .unwrap()
        .insert("reason".into());
    let missing = PgStore::connect_read_only(&srv.config()).err().unwrap();
    let crate::PgError::IncompatibleSchema(msg) = missing else {
        panic!("expected IncompatibleSchema for missing seq column, got {missing:?}");
    };
    assert_eq!(
        msg,
        "table 'brokkr_queue_merges' missing required column 'seq'"
    );
}

#[test]
fn pg_writable_init_with_insert_and_entry_id_select_on_queue_merges_succeeds() {
    let srv = seed_v4_claimed_queue();
    {
        let mut db = srv.db.lock().unwrap();
        // Owner revoked table-level SELECT on brokkr_queue_merges and kept
        // INSERT plus SELECT(entry_id): enough for every production statement
        // (INSERT without RETURNING and EXISTS on entry_id).
        db.table_insert_grants.insert("brokkr_queue_merges".into());
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            ["entry_id".to_owned()].into_iter().collect(),
        );
    }

    let rw = PgStore::connect(&srv.config()).unwrap();
    rw.queue_merge(
        EntryId(1),
        Attribution {
            operator: "owner",
            reason: "PR merged",
        },
    )
    .unwrap();
    assert_queue_reads_merged(&rw);

    // Fresh read-only opens still enforce the per-column SELECT check.
    let ro_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert_pg_permission_denied(&ro_err, "brokkr_queue_merges");
}

#[test]
fn pg_domain_typed_queue_merges_column_opens_read_only_and_writable() {
    let srv = seed_v4_merged_queue();
    srv.db.lock().unwrap().column_domain_types.insert(
        ("brokkr_queue_merges".into(), "reason".into()),
        "merge_reason".into(),
    );

    // A domain over `text` reports `text` through information_schema.columns
    // (while pg_catalog format_type(atttypid, NULL) would report the domain
    // name); both read-only and writable opens must continue to accept it.
    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert_queue_reads_merged(&ro);
    let rw = PgStore::connect(&srv.config()).unwrap();
    assert_queue_reads_merged(&rw);
}

#[test]
fn pg_read_only_column_grants_and_denied_worktrees_stay_scoped_to_queue_merges() {
    let srv = seed_v4_merged_queue();
    {
        let mut db = srv.db.lock().unwrap();
        // Column-level SELECT covering all required merge columns (no table-level
        // grant) must open and read merged=true; denying brokkr_worktrees must not
        // widen the queue-merges 42501 refusal onto read-only opens or queue reads.
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            ["seq", "entry_id", "operator", "reason", "recorded_at"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        db.denied_tables.insert("brokkr_worktrees".into());
    }

    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert_queue_reads_merged(&ro);

    // Narrowing column grants to exclude entry_id must still fail closed with
    // SQLSTATE 42501 when queue reads evaluate EXISTS on brokkr_queue_merges.
    srv.db.lock().unwrap().column_select_grants.insert(
        "brokkr_queue_merges".into(),
        ["reason".to_owned()].into_iter().collect(),
    );
    assert_queue_reads_denied(&ro, "brokkr_queue_merges");
}

#[test]
fn pg_read_only_references_only_on_worktrees_still_opens_and_reads_queue() {
    let srv = seed_v4_merged_queue();
    {
        let mut db = srv.db.lock().unwrap();
        // REFERENCES alone exposes brokkr_worktrees columns in
        // information_schema.columns without granting SELECT. Queue readers
        // must still open read-only cleanly because SELECT verification is
        // scoped to brokkr_queue_merges.
        db.denied_tables.insert("brokkr_worktrees".into());
        db.table_reference_grants.insert("brokkr_worktrees".into());
    }

    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert_queue_reads_merged(&ro);

    // On brokkr_queue_merges itself, REFERENCES plus SELECT(reason) still
    // lacks SELECT on required columns and must surface typed SQLSTATE 42501.
    {
        let mut db = srv.db.lock().unwrap();
        db.table_reference_grants
            .insert("brokkr_queue_merges".into());
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            ["reason".to_owned()].into_iter().collect(),
        );
    }
    let open_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert_pg_permission_denied(&open_err, "brokkr_queue_merges");
}

#[test]
fn pg_read_only_queue_merges_column_check_avoids_two_statement_grant_race() {
    let srv = seed_v4_merged_queue();
    let catalog_cols_sql = crate::test_support::schema_sql::CATALOG_COLUMNS_SQL;
    {
        let mut db = srv.db.lock().unwrap();
        db.column_select_grants.insert(
            "brokkr_queue_merges".into(),
            ["reason".to_owned()].into_iter().collect(),
        );
        // Simulate a concurrent GRANT SELECT committing right after the
        // table-presence probe: column metadata and SELECT privilege must be
        // read in one pg_catalog statement so a concurrent GRANT cannot split
        // two queries and misreport a missing required column.
        db.on_query = Some((
            catalog_cols_sql.into(),
            std::sync::Arc::new(|db| {
                db.column_select_grants.remove("brokkr_queue_merges");
            }),
        ));
    }

    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert_queue_reads_merged(&ro);

    // Only brokkr_queue_merges queries pg_catalog.pg_attribute during open,
    // and never via a second post-information_schema unreadable probe.
    {
        let db = srv.db.lock().unwrap();
        let attr_queries: Vec<&String> = db
            .queries
            .iter()
            .filter(|q| q.contains("pg_catalog.pg_attribute"))
            .collect();
        assert_eq!(attr_queries.len(), 1, "queries: {attr_queries:?}");
        assert!(
            !attr_queries[0].contains("NOT has_column_privilege"),
            "must not split into a separate NOT has_column_privilege query"
        );
    }

    // Conversely, a concurrent REVOKE right before column verification must
    // still surface typed SQLSTATE 42501, not IncompatibleSchema.
    {
        let mut db = srv.db.lock().unwrap();
        db.on_query = Some((
            catalog_cols_sql.into(),
            std::sync::Arc::new(|db| {
                db.denied_tables.insert("brokkr_queue_merges".into());
            }),
        ));
    }
    let revoke_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert_pg_permission_denied(&revoke_err, "brokkr_queue_merges");
}

#[test]
fn coordination_queue_and_skip_locked() {
    let (srv, coord, unified) = connect_coord_pair();

    assert!(matches!(
        coord.enqueue(
            &NewEntry {
                payload: "x",
                priority: 0,
                waits: &[]
            },
            "not-a-time"
        ),
        Err(StoreError::Clock { .. })
    ));
    assert!(matches!(
        coord.enqueue(
            &NewEntry {
                payload: "x",
                priority: 0,
                waits: &[Wait {
                    entry: EntryId(1),
                    on: WaitOn::Named(Ending::Unclassified)
                }]
            },
            "2026-11-27T12:00:00Z"
        ),
        Err(StoreError::Queue(QueueRefusal::NotACondition(_)))
    ));
    assert!(matches!(
        coord.enqueue(
            &NewEntry {
                payload: "x",
                priority: 0,
                waits: &[
                    Wait {
                        entry: EntryId(1),
                        on: WaitOn::Completed
                    },
                    Wait {
                        entry: EntryId(1),
                        on: WaitOn::Ended
                    },
                ]
            },
            "2026-11-27T12:00:00Z"
        ),
        Err(StoreError::Queue(QueueRefusal::DuplicateWait(EntryId(1))))
    ));
    assert!(matches!(
        coord.enqueue(
            &NewEntry {
                payload: "x",
                priority: 0,
                waits: &[Wait {
                    entry: EntryId(99),
                    on: WaitOn::Completed
                }]
            },
            "2026-11-27T12:00:00Z"
        ),
        Err(StoreError::Queue(QueueRefusal::UnknownWait(EntryId(99))))
    ));

    srv.db.lock().unwrap().force_empty_returning = true;
    assert!(matches!(
        coord.enqueue(
            &NewEntry {
                payload: "x",
                priority: 0,
                waits: &[]
            },
            "2026-11-27T12:00:00Z"
        ),
        Err(StoreError::Io(_))
    ));

    verify_queue_order_and_skip_locked(&srv, &coord, &unified);
}

fn verify_queue_order_and_skip_locked(
    srv: &MockPgServer,
    coord: &PgCoordinationStore,
    unified: &PgStore,
) {
    let id1 = coord
        .enqueue(
            &NewEntry {
                payload: "low",
                priority: 1,
                waits: &[],
            },
            "2026-11-27T12:00:00Z",
        )
        .unwrap();
    let id2 = unified
        .enqueue(
            &NewEntry {
                payload: "high",
                priority: 10,
                waits: &[Wait {
                    entry: id1,
                    on: WaitOn::Completed,
                }],
            },
            "2026-11-27T12:00:01Z",
        )
        .unwrap();

    {
        let mut db = srv.db.lock().unwrap();
        db.queue_entries.insert(
            90,
            (
                "h".into(),
                0,
                "held".into(),
                None,
                None,
                None,
                "2026-11-27T12:00:02Z".into(),
            ),
        );
        db.queue_entries.insert(
            91,
            (
                "l".into(),
                -1,
                "launching".into(),
                None,
                None,
                None,
                "2026-11-27T12:00:03Z".into(),
            ),
        );
    }
    let listed = unified.list_queue().unwrap();
    assert_eq!(listed[0].id, id2);
    assert_eq!(listed[0].position, Some(1));
    assert_eq!(
        listed[0].waits,
        vec![Wait {
            entry: id1,
            on: WaitOn::Completed
        }]
    );
    assert_eq!(listed[1].id, id1);
    assert_eq!(listed[2].state, EntryState::Held);
    assert_eq!(listed[3].state, EntryState::Launching);

    srv.db.lock().unwrap().locked_queue_ids.insert(id2.0);
    let c1 = claimed(claim_admitting(coord, "worker-a", "2026-11-27T12:01:00Z"));
    assert_eq!(c1.id, id1);
    assert_eq!(c1.worker, "worker-a");
    srv.db.lock().unwrap().locked_queue_ids.remove(&id2.0);

    let c2 = claimed(claim_admitting(unified, "worker-b", "2026-11-27T12:01:01Z"));
    assert_eq!(c2.id, id2);
    assert_eq!(
        c2.waits,
        vec![Wait {
            entry: id1,
            on: WaitOn::Completed
        }]
    );
    assert_eq!(
        claim_admitting(coord, "worker-c", "2026-11-27T12:01:02Z").unwrap(),
        ClaimOutcome::Empty
    );

    assert!(srv
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .any(|q| q.contains("ORDER BY priority DESC, id ASC FOR UPDATE SKIP LOCKED LIMIT 1")));

    verify_claimed_listing_and_bad_words(srv, coord, id1, id2);
}

fn verify_claimed_listing_and_bad_words(
    srv: &MockPgServer,
    coord: &PgCoordinationStore,
    id1: EntryId,
    id2: EntryId,
) {
    // Reject empty/blank worker_id with the typed queue refusal.
    for blank in ["", "   "] {
        let err = claim_admitting(coord, blank, "2026-11-27T12:01:05Z").unwrap_err();
        assert!(matches!(err, StoreError::Queue(QueueRefusal::BlankWorker)));
    }

    // Worker reservation without a started run_id MUST NOT report EntryState::Claimed { run: worker_id }.
    let listed_after = coord.list_queue().unwrap();
    assert!(listed_after
        .iter()
        .any(|e| { e.id == id2 && e.position.is_some() && e.state == EntryState::Launching }));
    assert!(!listed_after
        .iter()
        .any(|e| matches!(&e.state, EntryState::Claimed { run, .. } if run == "worker-b")));

    // A row with status='claimed' and run_id=None or run_id=Some("") still reports Launching
    // AND ranks in group 0 ahead of Claimed rows (even when the Claimed row has higher priority!).
    {
        let mut db = srv.db.lock().unwrap();
        db.queue_entries.get_mut(&id1.0).unwrap().2 = "claimed".into();
        db.queue_entries.get_mut(&id1.0).unwrap().5 = Some(String::new());
        db.queue_entries.get_mut(&id2.0).unwrap().2 = "claimed".into();
        db.queue_entries.get_mut(&id2.0).unwrap().5 = Some("run-real-1".into());
    }
    let listed_runs = coord.list_queue().unwrap();
    let idx_empty_run = listed_runs
        .iter()
        .position(|e| e.id == id1 && e.position.is_some() && e.state == EntryState::Launching)
        .expect("empty run_id decoded as Launching with position");
    let idx_real_claimed = listed_runs
        .iter()
        .position(|e| {
            e.id == id2
                && e.position.is_none()
                && e.state
                    == EntryState::Claimed {
                        run: "run-real-1".into(),
                        merged: false,
                    }
        })
        .expect("real run_id decoded as Claimed");
    assert!(
        idx_empty_run < idx_real_claimed,
        "empty run_id Launching entry must rank before Claimed entries"
    );
    assert!(srv
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .any(|q| q.contains("COALESCE(run_id, '') = ''")));

    srv.db.lock().unwrap().queue_entries.get_mut(&90).unwrap().2 = "bogus".into();
    assert!(matches!(coord.list_queue(), Err(StoreError::Io(_))));
    srv.db.lock().unwrap().queue_entries.get_mut(&90).unwrap().2 = "held".into();
    srv.db
        .lock()
        .unwrap()
        .queue_waits
        .insert((id2.0, id1.0), "bogus".into());
    assert!(matches!(coord.list_queue(), Err(StoreError::Io(_))));
    srv.db
        .lock()
        .unwrap()
        .queue_waits
        .insert((id2.0, id1.0), "completed".into());
}

#[test]
fn coordination_idempotent_cooldowns_and_conflict_refusals() {
    let (srv, coord, unified) = connect_coord_pair();
    let started = env(
        "cool-run",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "cool", "manifest": manifest("cool") }),
        "2026-11-27T12:00:00Z",
    );
    let failed = env(
        "cool-run",
        2,
        &started.event_hash,
        EventType::EffectFailed,
        json!({
            "phase": "build",
            "error": "rate_limited",
            "waits": [
                {
                    "provider": "openai",
                    "route": "primary",
                    "until": "2026-11-27T12:30:00Z",
                    "words": "slow down",
                    "retry_after_seconds": 30,
                    "seconds": 30,
                    "rounds": 1
                },
                {
                    "site": "expired-site",
                    "provider": "openai",
                    "route": "primary",
                    "until": "2026-11-27T11:59:00Z",
                    "words": "old",
                    "seconds": 60,
                    "rounds": 1
                }
            ]
        }),
        "2026-11-27T12:00:05Z",
    );
    let log = PgEventLog::connect(&srv.config()).unwrap();
    log.create_run("cool-run", &manifest("cool")).unwrap();
    log.append_envelopes(
        "cool-run",
        (0, ZERO_HASH),
        &[started.clone(), failed.clone()],
    )
    .unwrap();

    assert_eq!(
        coord
            .apply_cooldowns("cool-run", &[started.clone(), failed.clone()])
            .unwrap(),
        1
    );
    assert_eq!(
        unified
            .apply_cooldowns("cool-run", std::slice::from_ref(&failed))
            .unwrap(),
        0
    );
    assert_eq!(coord.sync_cooldowns_from(&log).unwrap(), 0);
    assert_eq!(unified.sync_cooldowns_from(&log).unwrap(), 0);

    let active = unified.active_cooldowns("2026-11-27T12:10:00Z").unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].provider, "openai");
    assert_eq!(active[0].retry_after_seconds, Some(30));
    assert!(coord
        .active_cooldowns("2026-11-27T12:40:00Z")
        .unwrap()
        .is_empty());
    // Refuses non-positive stored retry_after_seconds or rounds via checked u64::try_from.
    {
        let mut db = srv.db.lock().unwrap();
        db.cooldowns.get_mut(&1).unwrap().7 = Some(-5);
    }
    assert!(matches!(
        coord.active_cooldowns("2026-11-27T12:10:00Z"),
        Err(StoreError::Io(_))
    ));
    {
        let mut db = srv.db.lock().unwrap();
        db.cooldowns.get_mut(&1).unwrap().7 = Some(30);
        db.cooldowns.get_mut(&1).unwrap().8 = 0;
    }
    assert!(matches!(
        coord.active_cooldowns("2026-11-27T12:10:00Z"),
        Err(StoreError::Io(_))
    ));
    srv.db.lock().unwrap().cooldowns.get_mut(&1).unwrap().8 = 1;

    verify_cooldown_conflicts(&srv, &coord, &started, &failed);
}

fn verify_cooldown_conflicts(
    srv: &MockPgServer,
    coord: &PgCoordinationStore,
    started: &EventEnvelope,
    failed: &EventEnvelope,
) {
    let divergent_failed = env(
        "cool-run",
        2,
        &started.event_hash,
        EventType::EffectFailed,
        json!({
            "phase": "build",
            "error": "rate_limited",
            "waits": [{
                "provider": "openai",
                "route": "different-route",
                "until": "2026-11-27T12:30:00Z",
                "words": "slow down",
                "seconds": 60,
                    "rounds": 1
            }]
        }),
        "2026-11-27T12:00:05Z",
    );
    assert!(matches!(
        coord.apply_cooldowns("cool-run", &[divergent_failed]),
        Err(StoreError::DivergentEventLog { .. })
    ));

    let dup_batch = env(
        "cool-run",
        3,
        &failed.event_hash,
        EventType::EffectIndeterminate,
        json!({
            "waits": [
                { "provider": "p", "route": "r", "until": "2026-11-27T12:30:00Z", "words": "a", "seconds": 60,
                    "rounds": 1 },
                { "provider": "p", "route": "r", "until": "2026-11-27T12:30:00Z", "words": "a", "seconds": 60,
                    "rounds": 1 }
            ]
        }),
        "2026-11-27T12:00:10Z",
    );
    assert!(matches!(
        coord.apply_cooldowns("cool-run", &[dup_batch]),
        Err(StoreError::DivergentEventLog { .. })
    ));

    let huge_rounds = env(
        "cool-run",
        4,
        &failed.event_hash,
        EventType::EffectFailed,
        json!({
            "waits": [{
                "provider": "p",
                "route": "r",
                "until": "2026-11-27T12:30:00Z",
                "words": "a",
                "seconds": 60,
                "rounds": u64::MAX
            }]
        }),
        "2026-11-27T12:00:10Z",
    );
    assert!(matches!(
        coord.apply_cooldowns("cool-run", &[huge_rounds]),
        Err(StoreError::CooldownFieldOutOfRange {
            field: "rounds",
            ..
        })
    ));
    let empty_waits = env(
        "cool-run",
        5,
        &failed.event_hash,
        EventType::EffectFailed,
        json!({ "waits": [] }),
        "2026-11-27T12:00:10Z",
    );
    assert!(matches!(
        coord.apply_cooldowns("cool-run", &[empty_waits]),
        Err(StoreError::ProviderWait(_))
    ));

    verify_cooldown_edge_refusals(srv, coord, failed);
}

fn verify_cooldown_edge_refusals(
    srv: &MockPgServer,
    coord: &PgCoordinationStore,
    failed: &EventEnvelope,
) {
    let fresh_fail = env(
        "cool-run",
        6,
        &failed.event_hash,
        EventType::EffectFailed,
        json!({
            "waits": [{
                "provider": "p",
                "route": "r",
                "until": "2026-11-27T12:30:00Z",
                "words": "a",
                "seconds": 60,
                    "rounds": 1
            }]
        }),
        "2026-11-27T12:00:10Z",
    );
    srv.db.lock().unwrap().force_zero_cooldown_insert = true;
    assert!(matches!(
        coord.apply_cooldowns("cool-run", &[fresh_fail]),
        Err(StoreError::DivergentEventLog { .. })
    ));

    let bad_wait = env(
        "cool-run",
        7,
        &failed.event_hash,
        EventType::EffectFailed,
        json!({ "waits": [{"provider": "", "route": "r", "until": "bad", "words": "x", "seconds": 10, "rounds": 1}] }),
        "2026-11-27T12:00:10Z",
    );
    assert!(matches!(
        coord.apply_cooldowns("cool-run", &[bad_wait]),
        Err(StoreError::ProviderWait(_))
    ));
}

#[test]
fn coordination_queue_roundtrips_nul_bearing_payload_and_worker_id() {
    let (srv, coord, _) = connect_coord_pair();
    let raw_payload = "{\"job\":\"nul\u{0000}payload\\slash\"}";
    let raw_worker = "worker\u{0000}alpha\\1";

    let entry_id = coord
        .enqueue(
            &NewEntry {
                payload: raw_payload,
                priority: 5,
                waits: &[],
            },
            "2026-11-27T12:00:00Z",
        )
        .expect("enqueue NUL payload");

    let listed = coord.list_queue().expect("list NUL queue");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, entry_id);
    assert_eq!(listed[0].payload, raw_payload);

    let took = claimed(claim_admitting(&coord, raw_worker, "2026-11-27T12:00:05Z"));
    assert_eq!(took.id, entry_id);
    assert_eq!(took.payload, raw_payload);
    assert_eq!(took.worker, raw_worker);

    let db = srv.db.lock().unwrap();
    let stored = &db.queue_entries[&entry_id.0];
    assert!(!stored.0.as_bytes().contains(&0));
    let stored_lease = stored.3.as_deref().expect("claimed_by stored");
    assert!(!stored_lease.as_bytes().contains(&0));
    assert_eq!(
        crate::schema::decode_pg_text(stored_lease).unwrap(),
        format!("1:{raw_worker}")
    );
}

#[test]
fn queue_audit_table_builds_shared_audit_shape() {
    let spec = crate::schema::queue_audit_table(
        "brokkr_queue_merges",
        &crate::schema::QUEUE_AUDIT_COLUMNS,
        &["CREATE INDEX IF NOT EXISTS test_idx ON brokkr_queue_merges (entry_id)"],
    );
    assert_eq!(spec.name, "brokkr_queue_merges");
    let col_names: Vec<&str> = spec.columns.iter().map(|c| c.name).collect();
    assert_eq!(
        col_names,
        vec!["seq", "entry_id", "operator", "reason", "recorded_at"]
    );
    assert!(spec.checks.is_empty());
    assert!(spec.table_constraints.is_empty());
    assert_eq!(
        spec.indexes,
        &["CREATE INDEX IF NOT EXISTS test_idx ON brokkr_queue_merges (entry_id)"]
    );

    let repins = crate::schema::SchemaKind::Coordination
        .tables()
        .iter()
        .find(|t| t.name == "brokkr_queue_repins")
        .expect("brokkr_queue_repins table spec");
    let repin_cols: Vec<&str> = repins.columns.iter().map(|c| c.name).collect();
    assert_eq!(
        repin_cols,
        vec![
            "seq",
            "entry_id",
            "payload",
            "operator",
            "reason",
            "recorded_at"
        ]
    );
    assert!(repins.checks.is_empty());
    assert!(repins.table_constraints.is_empty());
    assert!(repins.indexes.is_empty());
}

fn check_fenced_queue_read(
    expected: &str,
    read: impl Fn(&PgStore, EntryId, EntryId, Wait) -> Result<(), StoreError>,
) {
    let (server, _, store) = connect_coord_pair();
    let (a, b, wait) = enqueue_merge_pair(&store, "2026-12-10T00:00:02Z", (None, Some("b")));
    server.db.lock().unwrap().queue_claim_marks.insert(a.0, 1);
    let (first, _) = crate::slice2b_tests::seed_fenced_wait_pair(&store, "run", "p", "r");
    crate::fence_tests::checked_fence(&store, "run", || {
        server.db.lock().unwrap().queries.clear();
        read(&store, a, b, wait)?;
        let queries = server.db.lock().unwrap().queries.clone();
        let reads: Vec<_> = queries
            .iter()
            .filter(|q| q.contains("FROM brokkr_queue_"))
            .collect();
        assert_eq!(reads.len(), 1, "{reads:?}");
        assert!(reads[0].contains("brokkr_queue_waits") && reads[0].contains(expected));
        Ok(first.clone())
    })
    .unwrap();
}

#[test]
fn fenced_list_queue_reads_entries_waits_and_marks_in_one_statement() {
    check_fenced_queue_read("claim_mark", |store, a, b, wait| {
        let listed = store.list_queue()?;
        assert_eq!([listed[0].id, listed[1].id], [b, a]);
        assert_eq!(listed[0].waits, [wait]);
        Ok(())
    });
}

#[test]
fn fenced_queue_entry_reads_position_and_waits_in_one_statement() {
    check_fenced_queue_read("COUNT(*)", |store, _, b, wait| {
        let entry = store.queue_entry(b)?;
        assert_eq!((entry.position, entry.waits), (Some(1), vec![wait]));
        Ok(())
    });
}
