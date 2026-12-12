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
        assert_eq!(db.schema_meta.get("coordination"), Some(&5));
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

fn version_four_repin(finding: Option<&str>) -> MockPgServer {
    MockPgServer::seeded(4, |db| {
        let pin = launch(Some("beta"));
        db.queue_entries.insert(
            1,
            (
                pin.clone(),
                0,
                "pending".into(),
                None,
                None,
                None,
                NOW.into(),
            ),
        );
        db.queue_repins.insert(
            1,
            (1, pin, BY.operator.into(), BY.reason.into(), NOW.into()),
        );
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
            db.queue_latches.insert(1, released("superseded finding"));
            db.queue_latches.insert(2, released(finding));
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
    ] {
        let finding = serde_json::json!({
            "encoding": "realm-drift/v1", "realm": was.unwrap_or("beta"),
            "differences": differences, "on_disk": "digest"
        });
        let srv = version_four_repin(Some(&finding.to_string()));
        let store = PgStore::connect(&srv.config()).unwrap();
        let entry = store.queue_entry(EntryId(1)).unwrap();
        assert_eq!(entry.realm.as_deref(), was);
        assert_eq!(entry.payload, launch(Some("beta")));
    }
}

#[test]
fn postgres_refuses_to_guess_an_overwritten_realm_without_a_historical_latch() {
    for finding in [
        None,
        Some("{}"),
        Some(r#"{"encoding":"realm-drift/v1","realm":"BAD","differences":[]}"#),
    ] {
        let srv = version_four_repin(finding);
        let refused = PgStore::connect(&srv.config()).err().unwrap();
        assert!(matches!(refused, PgError::IncompatibleSchema(message)
            if message == "queue entry 1: original realm unavailable after a version 4 re-pin"));
    }
}
