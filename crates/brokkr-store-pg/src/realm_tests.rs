//! Per-realm logical queues over PostgreSQL (decision 0152): schema
//! version 5's columns and fill, each entry's realm read once from its
//! launch, places within one realm, claims that take turns across realms
//! and survive a reclaim, and waits that cross them.

use brokkr_store::ports::{
    Awaited, ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, Judgement,
};
use brokkr_store::{
    Attribution, EntryId, EntryState, Generation, NewEntry, QueueRefusal, StoreError, Wait, WaitOn,
};

use crate::test_support::MockPgServer;
use crate::{PgError, PgStore};

const NOW: &str = "2026-12-10T12:00:00Z";
const BY: Attribution<'_> = Attribution {
    operator: "judge",
    reason: "drift",
};

fn launch(realm: Option<&str>) -> String {
    match realm {
        Some(realm) => format!(r#"{{"map":{{"ambient":{{"realm":"{realm}"}}}}}}"#),
        None => r#"{"map":"unmapped"}"#.to_string(),
    }
}

fn put(store: &PgStore, realm: Option<&str>, priority: i64, waits: &[Wait]) -> EntryId {
    let payload = launch(realm);
    let entry = NewEntry {
        payload: &payload,
        priority,
        waits,
    };
    store.enqueue(&entry, NOW).expect("enqueue")
}

fn ask(worker: &str) -> ClaimRequest<'_> {
    ClaimRequest {
        worker,
        generation: Generation(1),
        now: NOW,
    }
}

/// Every entry a judge that defers each is offered, in order.
fn offered(store: &PgStore) -> Vec<EntryId> {
    let mut seen = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        seen.push(candidate.id);
        Judgement::Defer
    };
    store.claim_next(&ask("w1"), &mut defer).unwrap();
    seen
}

fn pending(payload: String) -> crate::test_support::QueueRow {
    (
        payload,
        0,
        "pending".to_string(),
        None,
        None,
        None,
        NOW.to_string(),
    )
}

#[test]
fn a_version_4_coordination_store_gains_its_realms_and_refuses_read_only_first() {
    let srv = MockPgServer::seeded(4, |db| {
        for column in ["realm", "claim_mark"] {
            db.omit_columns
                .insert(("brokkr_queue_entries".into(), column.into()));
        }
        db.queue_entries.insert(1, pending(launch(Some("alpha"))));
        db.queue_entries.insert(2, pending(launch(None)));
        db.queue_next_id = 2;
    });
    let refused = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert!(
        matches!(refused, PgError::IncompatibleSchema(_)),
        "{refused:?}"
    );

    let store = PgStore::connect(&srv.config()).unwrap();
    {
        let db = srv.db.lock().unwrap();
        assert_eq!(
            db.schema_meta.get("coordination"),
            Some(&crate::schema::CURRENT_SCHEMA_VERSION)
        );
        assert!(db.omit_columns.is_empty());
        let filled: Vec<_> = db.queue_realms.iter().collect();
        assert_eq!(filled, [(&1, &"alpha".to_string())]);
    }
    let listed = store.list_queue().unwrap();
    let realms: Vec<_> = listed.iter().map(|e| (e.id.0, e.realm.clone())).collect();
    assert_eq!(realms, [(1, Some("alpha".into())), (2, None)]);
    drop(store);
    PgStore::connect_read_only(&srv.config()).unwrap();
}

#[test]
fn places_stand_within_one_realm_and_a_batch_takes_turns_with_every_realm() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let batch: Vec<EntryId> = (0..3).map(|_| put(&store, Some("alpha"), 9, &[])).collect();
    let wait = Wait {
        entry: batch[2],
        on: WaitOn::Completed,
    };
    let lone = put(&store, Some("beta"), 0, &[wait]);
    let unmapped = put(&store, None, 0, &[]);

    let listed = store.list_queue().unwrap();
    let placed: Vec<_> = listed
        .iter()
        .map(|e| (e.id, e.realm.as_deref(), e.position))
        .collect();
    assert_eq!(
        placed,
        [
            (batch[0], Some("alpha"), Some(1)),
            (lone, Some("beta"), Some(1)),
            (unmapped, None, Some(1)),
            (batch[1], Some("alpha"), Some(2)),
            (batch[2], Some("alpha"), Some(3)),
        ]
    );
    let read = store.queue_entry(lone).unwrap();
    assert_eq!((read.position, read.waits), (Some(1), vec![wait]));
    assert_eq!(store.queue_entry(batch[2]).unwrap().position, Some(3));
    assert_eq!(
        offered(&store),
        [batch[0], batch[1], batch[2], lone, unmapped]
    );

    // A cross-realm wait must be present in the claim candidate. Beta
    // gets the next turn, but its wait makes the judge defer it.
    let rounds = [
        (batch[0], [lone, unmapped, batch[0], batch[1], batch[2]]),
        (unmapped, [lone, batch[0], batch[1], batch[2], unmapped]),
    ];
    for (id, after) in rounds {
        let mut admit = |candidate: &ClaimCandidate<'_>| {
            if candidate.id == lone {
                assert_eq!(
                    candidate.waits,
                    [Awaited {
                        wait,
                        state: EntryState::Queued
                    }]
                );
            }
            if candidate.waits.is_empty() {
                Judgement::Admit
            } else {
                Judgement::Defer
            }
        };
        let outcome = store.claim_next(&ask("w1"), &mut admit).unwrap();
        assert!(matches!(outcome, ClaimOutcome::Claimed(claim) if claim.id == id));
        store
            .queue_reclaim_port(id, "w1", Generation(1), "returned")
            .unwrap();
        assert_eq!(offered(&store), after, "after claiming {id:?}");
    }

    store
        .queue_latch(lone, "drift", store.queue_entry(lone).unwrap().seen(), BY)
        .unwrap();
    assert_eq!(store.list_queue().unwrap()[0].id, lone);
    assert_eq!(offered(&store), [batch[0], batch[1], batch[2], unmapped]);
}

#[test]
fn postgres_refuses_an_invalid_pinned_realm_name() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let refused = store
        .enqueue(
            &NewEntry {
                payload: r#"{"map":{"named":{"realm":"ALPHA"}}}"#,
                priority: 0,
                waits: &[],
            },
            NOW,
        )
        .unwrap_err();
    assert!(
        matches!(refused, StoreError::Queue(QueueRefusal::InvalidRealmName(realm)) if realm == "ALPHA")
    );
    assert_eq!(store.list_queue().unwrap(), []);

    let legacy = MockPgServer::seeded(4, |db| {
        db.queue_entries.insert(1, pending(launch(Some("ALPHA"))));
    });
    let refused = PgStore::connect(&legacy.config()).err().unwrap();
    assert!(
        matches!(refused, PgError::IncompatibleSchema(message) if message == "invalid realm name 'ALPHA'")
    );
}

#[test]
fn postgres_repin_refuses_an_invalid_realm_without_releasing_the_latch() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let entry = put(&store, Some("alpha"), 0, &[]);
    store
        .queue_latch(entry, "drift", brokkr_store::Seen::default(), BY)
        .unwrap();
    let seen = store.queue_entry(entry).unwrap().seen();
    let result = store.queue_repin(entry, &launch(Some("ALPHA")), seen, BY);
    assert!(matches!(
        result, Err(StoreError::Queue(QueueRefusal::InvalidRealmName(realm))) if realm == "ALPHA"
    ));
    assert_eq!(offered(&store), []);
    assert_eq!(srv.db.lock().unwrap().queue_repins.len(), 0);
    assert_eq!(
        store.queue_entry(entry).unwrap().payload,
        launch(Some("alpha"))
    );
}

#[test]
fn postgres_claim_bounds_its_walk_and_releases_deferred_rows() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let writer = PgStore::connect(&srv.config()).unwrap();
    let alpha = put(&store, Some("alpha"), 0, &[]);
    let beta = put(&store, Some("beta"), 0, &[]);
    let mut offers = Vec::new();
    let mut judge = |candidate: &ClaimCandidate<'_>| {
        offers.push((candidate.id, srv.locked_candidates()));
        if candidate.id == beta {
            Judgement::Admit
        } else {
            // Model a producer keeping alpha supplied while it is judged.
            if offers.len() <= 3 {
                put(&writer, Some("alpha"), 0, &[]);
            }
            Judgement::Defer
        }
    };
    let outcome = store.claim_next(&ask("worker"), &mut judge).unwrap();
    assert!(matches!(outcome, ClaimOutcome::Claimed(claim) if claim.id == beta));
    assert_eq!(offers, [(alpha, vec![alpha.0]), (beta, vec![beta.0])]);
}

const LATER_LATCH: &str = r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"beta","now":"gamma"}}]}"#;

fn version_four_repin(finding: Option<&str>) -> MockPgServer {
    version_four_repin_with(launch(Some("gamma")), finding)
}

fn version_four_repin_with(replaced: String, finding: Option<&str>) -> MockPgServer {
    MockPgServer::seeded(4, |db| {
        db.queue_entries.insert(1, pending(replaced.clone()));
        for (seq, payload) in [(1, launch(Some("beta"))), (2, replaced)] {
            db.queue_repins.insert(
                seq,
                (1, payload, BY.operator.into(), BY.reason.into(), NOW.into()),
            );
        }
        if let Some(finding) = finding {
            let released = |text: &str| {
                (
                    1,
                    text.into(),
                    "dispatch".into(),
                    "drift".into(),
                    NOW.into(),
                    Some(BY.operator.into()),
                    Some(BY.reason.into()),
                    Some(NOW.into()),
                )
            };
            db.queue_latches.insert(1, released(finding));
            db.queue_latches.insert(2, released(LATER_LATCH));
        }
    })
}

#[test]
fn postgres_migrates_a_repinned_entry_to_its_original_realm() {
    for (was, differences) in [
        (
            Some("alpha"),
            serde_json::json!([{"realm": {"was": "alpha", "now": "beta"}}]),
        ),
        (
            None,
            serde_json::json!([{"realm": {"was": null, "now": "beta"}}]),
        ),
        (Some("beta"), serde_json::json!(["house"])),
        (Some("beta"), serde_json::json!(["dialect"])),
        (
            Some("beta"),
            serde_json::json!([{"grant_added": "web-search"}]),
        ),
        (
            Some("beta"),
            serde_json::json!([{"grant_removed": "web-search"}]),
        ),
        (
            Some("beta"),
            serde_json::json!([{"grant_changed": "web-search"}]),
        ),
        (
            Some("beta"),
            serde_json::json!([{"boundary": {"was": "harness", "now": "open"}}]),
        ),
        (None, serde_json::json!([{"map": {"was": "a", "now": "b"}}])),
    ] {
        let realm_field = match (was, differences[0].get("map").is_some()) {
            (_, true) => "",
            (Some(name), false) => name,
            (None, false) => "beta",
        };
        let finding = serde_json::json!({
            "encoding": "realm-drift/v1", "realm": realm_field,
            "differences": differences, "on_disk": "digest"
        });
        let srv = version_four_repin(Some(&finding.to_string()));
        let store = PgStore::connect(&srv.config()).unwrap();
        let entry = store.queue_entry(EntryId(1)).unwrap();
        assert_eq!(entry.realm.as_deref(), was);
        assert_eq!(entry.payload, launch(Some("gamma")));
    }

    // Exercise the alternate order through the mock wire. This control
    // returns the second latch if the migration reverses its tie-break.
    let srv = version_four_repin(Some("first latch"));
    let mut pg = crate::PgClient::connect(&srv.config()).unwrap();
    let sql = crate::schema::UNFILLED_SQL;
    let tail = "ORDER BY seq ASC LIMIT 1\n    ) original";
    let reversed = sql.replace(tail, "ORDER BY seq DESC LIMIT 1\n    ) original");
    let rows = pg.query(&reversed, &[]).unwrap().rows;
    assert_eq!(rows[0].get_str(3).unwrap(), LATER_LATCH);
    let unmodeled = sql.replace(tail, "ORDER BY seq ASC LIMIT 2\n    ) original");
    let refused = pg.query(&unmodeled, &[]).unwrap_err();
    assert!(matches!(refused, PgError::Server { sqlstate, .. } if sqlstate == "0A000"));

    let latest_tail = "ORDER BY seq DESC LIMIT 1\n    ) latest";
    let reversed_latest = sql.replace(latest_tail, "ORDER BY seq ASC LIMIT 1\n    ) latest");
    let rows = pg.query(&reversed_latest, &[]).unwrap().rows;
    assert_eq!(rows[0].get_str(2).unwrap(), launch(Some("beta")));
    let unmodeled_latest = sql.replace(latest_tail, "ORDER BY seq DESC LIMIT 2\n    ) latest");
    let refused = pg.query(&unmodeled_latest, &[]).unwrap_err();
    assert!(matches!(refused, PgError::Server { sqlstate, .. } if sqlstate == "0A000"));
}

#[test]
fn postgres_refuses_to_guess_an_overwritten_realm_without_a_historical_latch() {
    for finding in [
        None,
        Some("{}"),
        Some(r#"{"encoding":"realm-drift/v1","realm":"BAD","differences":["house"]}"#),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"BAD","now":"beta"}}]}"#,
        ),
        Some(r#"{"encoding":"realm-drift/v1","realm":"alpha","differences":[]}"#),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"now":"beta"}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":42,"now":"beta"}}]}"#,
        ),
        Some(r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"bogus":1}]}"#),
        Some(r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"map":null}]}"#),
        Some(r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"map":{}}]}"#),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"map":{"was":"a","now":42}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"map":{"was":"a","extra":1}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"grant_added":null}]}"#,
        ),
        Some(r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"grant_removed":1}]}"#),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"grant_changed":{}}]}"#,
        ),
        Some(r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"boundary":null}]}"#),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"boundary":{"was":"chroot","now":"namespace"}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"boundary":{"was":"namespace"}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"alpha","now":42}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"alpha","extra":1}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"alpha","now":"beta"}},{"realm":{"was":"gamma","now":"beta"}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"alpha","now":"beta"}},{"realm":{"was":null,"now":"beta"}}]}"#,
        ),
        Some(
            r#"{"encoding":"realm-drift/v1","realm":"beta","differences":[{"realm":{"was":"alpha","now":"beta"}},{"realm":{"was":"alpha","now":"beta"}}]}"#,
        ),
    ] {
        let srv = version_four_repin(finding);
        let refused = PgStore::connect(&srv.config())
            .err()
            .unwrap_or_else(|| panic!("expected refusal for {finding:?}"));
        assert!(matches!(refused, PgError::IncompatibleSchema(message)
            if message == "queue entry 1: original realm unavailable after a version 4 re-pin"));
    }
}

#[test]
fn postgres_v4_repin_refuses_an_invalid_active_realm_name() {
    let finding = r#"{"encoding":"realm-drift/v1","realm":"alpha","differences":["house"]}"#;
    let invalid = r#"{"map":{"named":{"realm":"ALPHA"}}}"#;
    let srv = version_four_repin_with(invalid.into(), Some(finding));
    let refused = PgStore::connect(&srv.config()).err().unwrap();
    assert!(
        matches!(refused, PgError::IncompatibleSchema(ref message) if message == "invalid realm name 'ALPHA'"),
        "{refused:?}"
    );
}

#[test]
fn mock_realm_migration_refuses_unknown_sort_direction() {
    let srv = MockPgServer::seeded(4, |_| {});
    let mut pg = crate::PgClient::connect(&srv.config()).unwrap();
    let sql = crate::schema::UNFILLED_SQL;
    let cases = [
        sql.replace(
            "ORDER BY seq DESC LIMIT 1\n    ) latest",
            "ORDER BY seq SIDEWAYS LIMIT 1\n    ) latest",
        ),
        sql.replace(
            "ORDER BY seq ASC LIMIT 1\n    ) original",
            "ORDER BY seq SIDEWAYS LIMIT 1\n    ) original",
        ),
    ];
    for bad in cases {
        assert_ne!(bad, sql);
        let refused = pg.query(&bad, &[]).unwrap_err();
        assert!(
            matches!(
                refused,
                PgError::Server {
                    ref sqlstate,
                    constraint: None,
                    ..
                } if sqlstate == "0A000"
            ),
            "{refused:?}"
        );
    }
}

#[test]
fn mock_realm_migration_matches_only_latches_released_by_the_first_repin() {
    let latch_row = |entry_id: i64, finding: &str, op: &str, reason: &str, at: &str| {
        (
            entry_id,
            finding.to_string(),
            "dispatch".to_string(),
            "drift".to_string(),
            NOW.to_string(),
            Some(op.to_string()),
            Some(reason.to_string()),
            Some(at.to_string()),
        )
    };
    let srv = MockPgServer::seeded(4, |db| {
        db.queue_entries.insert(1, pending(launch(Some("gamma"))));
        db.queue_repins.insert(
            1,
            (
                1,
                launch(Some("beta")),
                BY.operator.into(),
                BY.reason.into(),
                NOW.into(),
            ),
        );
        db.queue_latches
            .insert(1, latch_row(2, "wrong-entry", BY.operator, BY.reason, NOW));
        db.queue_latches.insert(
            2,
            latch_row(1, "wrong-operator", "other-op", BY.reason, NOW),
        );
        db.queue_latches.insert(
            3,
            latch_row(1, "wrong-reason", BY.operator, "other-reason", NOW),
        );
        db.queue_latches.insert(
            4,
            latch_row(
                1,
                "wrong-time",
                BY.operator,
                BY.reason,
                "2026-12-10T12:00:01Z",
            ),
        );
    });

    let mut pg = crate::PgClient::connect(&srv.config()).unwrap();
    let rows = pg.query(crate::schema::UNFILLED_SQL, &[]).unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].columns[3], None);

    srv.db.lock().unwrap().queue_latches.insert(
        5,
        latch_row(1, "matched-latch", BY.operator, BY.reason, NOW),
    );
    let rows = pg.query(crate::schema::UNFILLED_SQL, &[]).unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get_str(3).unwrap(), "matched-latch");
}
