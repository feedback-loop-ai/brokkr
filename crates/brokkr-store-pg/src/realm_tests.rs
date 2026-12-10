//! Per-realm logical queues over PostgreSQL (decision 0152): schema
//! version 5's columns and fill, each entry's realm read once from its
//! launch, places within one realm, claims that take turns across realms
//! and survive a reclaim, and waits that cross them.

use brokkr_store::ports::{ClaimCandidate, ClaimRequest, CoordinationStore, Judgement};
use brokkr_store::{EntryId, Generation, NewEntry, Wait, WaitOn};

use crate::test_support::MockPgServer;
use crate::{PgError, PgStore};

const NOW: &str = "2026-12-10T12:00:00Z";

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

#[test]
fn a_version_4_coordination_store_gains_its_realms_and_refuses_read_only_first() {
    let srv = MockPgServer::seeded(4, |db| {
        for column in ["realm", "claim_mark"] {
            db.omit_columns
                .insert(("brokkr_queue_entries".into(), column.into()));
        }
        let row = |payload: String| {
            let at = NOW.to_string();
            (payload, 0, "pending".to_string(), None, None, None, at)
        };
        db.queue_entries.insert(1, row(launch(Some("alpha"))));
        db.queue_entries.insert(2, row(launch(None)));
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
        [batch[0], lone, unmapped, batch[1], batch[2]]
    );

    // Each claim, returned, hands the next turn to the realm whose latest
    // claim is oldest, whichever realm's oldest entry is older.
    let rounds = [
        (batch[0], [lone, unmapped, batch[0], batch[1], batch[2]]),
        (lone, [unmapped, batch[0], lone, batch[1], batch[2]]),
        (batch[0], [unmapped, lone, batch[0], batch[1], batch[2]]),
    ];
    for (id, after) in rounds {
        let mut admit = |candidate: &ClaimCandidate<'_>| {
            if candidate.id == id {
                Judgement::Admit
            } else {
                Judgement::Defer
            }
        };
        store.claim_next(&ask("w1"), &mut admit).unwrap();
        store
            .queue_reclaim_port(id, "w1", Generation(1), "returned")
            .unwrap();
        assert_eq!(offered(&store), after, "after claiming {id:?}");
    }
}
