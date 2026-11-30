//! Offline tests for the judged multi-worker claim (decision 0130 ruling
//! 4): admission verdicts, deferral, an empty queue, contention
//! between workers, keyset paging past deferred rows, lease fencing and the
//! facts the judge reads inside the claim's transaction.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    Awaited, ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, Judgement,
};
use brokkr_store::{
    EntryId, EntryState, Generation, NewEntry, QueueRefusal, StoreError, Wait, WaitOn,
};
use serde_json::json;

use crate::test_support::{claim_admitting, sealed_env as env, MockPgServer};
use crate::PgStore;

const NOW: &str = "2026-11-27T12:00:00Z";

fn store() -> (MockPgServer, PgStore) {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).expect("connect");
    (srv, store)
}

fn put(store: &PgStore, priority: i64, waits: &[Wait]) -> EntryId {
    let entry = NewEntry {
        payload: "launch",
        priority,
        waits,
    };
    store.enqueue(&entry, NOW).expect("enqueue")
}

fn ask(worker: &str, generation: i64) -> ClaimRequest<'_> {
    ClaimRequest {
        worker,
        generation: Generation(generation),
        now: NOW,
    }
}

fn status_of(srv: &MockPgServer, id: EntryId) -> String {
    srv.db.lock().unwrap().queue_entries[&id.0].2.clone()
}

/// Offer every candidate to a judge that defers it, noting each one's id
/// and awaited entries.
fn offered(store: &PgStore, worker: &str) -> (ClaimOutcome, Vec<(EntryId, Vec<Awaited>)>) {
    let mut seen = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        seen.push((candidate.id, candidate.waits.to_vec()));
        Judgement::Defer
    };
    let outcome = store.claim_next(&ask(worker, 1), &mut defer).unwrap();
    (outcome, seen)
}

#[test]
fn a_judge_that_defers_everything_claims_nothing() {
    let (srv, store) = store();
    let first = put(&store, 0, &[]);
    let urgent = put(&store, 5, &[]);
    let wait = Wait {
        entry: first,
        on: WaitOn::Completed,
    };
    let later = put(&store, 0, &[wait]);

    let (outcome, seen) = offered(&store, "worker-a");
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 3 });
    let order: Vec<EntryId> = seen.iter().map(|(id, _)| *id).collect();
    assert_eq!(order, [urgent, first, later]);
    let queued = Awaited {
        wait,
        state: EntryState::Queued,
    };
    assert_eq!(seen[2].1, vec![queued]);
    for id in [first, urgent, later] {
        assert_eq!(status_of(&srv, id), "pending");
    }
}

#[test]
fn an_empty_queue_offers_nothing_to_the_judge() {
    let (_srv, store) = store();
    let (outcome, seen) = offered(&store, "worker-a");
    assert_eq!(outcome, ClaimOutcome::Empty);
    assert!(seen.is_empty());
}

#[test]
fn the_admitted_entry_is_claimed_under_the_workers_lease() {
    let (srv, store) = store();
    let first = put(&store, 0, &[]);
    let urgent = put(&store, 5, &[]);
    let mut admit_first = |candidate: &ClaimCandidate<'_>| match candidate.id == first {
        true => Judgement::Admit,
        false => Judgement::Defer,
    };
    let outcome = store
        .claim_next(&ask("worker-a", 7), &mut admit_first)
        .unwrap();
    let ClaimOutcome::Claimed(took) = outcome else {
        panic!("the judge admitted an entry");
    };
    assert_eq!((took.id, took.generation), (first, Generation(7)));
    assert_eq!(
        (took.worker.as_str(), took.claimed_at.as_str()),
        ("worker-a", NOW)
    );
    assert_eq!(status_of(&srv, first), "launching");
    assert_eq!(status_of(&srv, urgent), "pending");
    let db = srv.db.lock().unwrap();
    let stored = &db.queue_entries[&first.0];
    assert_eq!(stored.3.as_deref(), Some("7:worker-a"));
    assert_eq!(stored.4.as_deref(), Some(NOW));
}

#[test]
fn a_row_another_worker_holds_is_skipped_never_waited_on() {
    let (srv, store) = store();
    let held = put(&store, 5, &[]);
    let open = put(&store, 0, &[]);
    srv.db.lock().unwrap().locked_queue_ids.insert(held.0);
    let (outcome, seen) = offered(&store, "worker-b");
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 1 });
    assert_eq!(seen.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [open]);

    srv.db.lock().unwrap().locked_queue_ids.insert(open.0);
    assert_eq!(
        claim_admitting(&store, "worker-b", NOW).unwrap(),
        ClaimOutcome::Empty
    );
}

#[test]
fn concurrent_workers_claim_disjoint_entries_and_one_lease_starts_one_entry() {
    let (srv, store) = store();
    let first = put(&store, 0, &[]);
    let second = put(&store, 0, &[]);
    let ClaimOutcome::Claimed(by_a) = claim_admitting(&store, "worker-a", NOW).unwrap() else {
        panic!("worker-a claims the first entry");
    };
    let ClaimOutcome::Claimed(by_b) = claim_admitting(&store, "worker-b", NOW).unwrap() else {
        panic!("worker-b claims the next entry while worker-a's is launching");
    };
    assert_eq!((by_a.id, by_b.id), (first, second));

    let err = claim_admitting(&store, "worker-a", NOW).unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::InFlight(id)) if id == first));
    put(&store, 0, &[]);
    let mut admit_all = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let newer = store
        .claim_next(&ask("worker-a", 2), &mut admit_all)
        .unwrap();
    assert!(matches!(newer, ClaimOutcome::Claimed(_)));
    assert_eq!(status_of(&srv, second), "launching");
}

#[test]
fn a_launching_entry_linked_to_its_run_holds_its_lease_no_longer() {
    let (srv, store) = store();
    let first = put(&store, 0, &[]);
    let second = put(&store, 0, &[]);
    claim_admitting(&store, "worker-a", NOW).unwrap();
    srv.db
        .lock()
        .unwrap()
        .queue_entries
        .get_mut(&first.0)
        .unwrap()
        .5 = Some("run-1".into());
    let ClaimOutcome::Claimed(next) = claim_admitting(&store, "worker-a", NOW).unwrap() else {
        panic!("a linked entry is no start in flight");
    };
    assert_eq!(next.id, second);
}

#[test]
fn the_judge_reads_awaited_states_and_cool_downs_in_the_claims_transaction() {
    let (srv, store) = store();
    let parent = put(&store, 1, &[]);
    let wait = Wait {
        entry: parent,
        on: WaitOn::Completed,
    };
    let child = put(&store, 0, &[wait]);
    srv.db
        .lock()
        .unwrap()
        .queue_entries
        .get_mut(&parent.0)
        .unwrap()
        .2 = "dropped".into();

    let started = env(
        "cool-run",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "cool" }),
        NOW,
    );
    let failed = env(
        "cool-run",
        2,
        &started.event_hash,
        EventType::EffectFailed,
        json!({
            "waits": [{
                "provider": "openai",
                "route": "primary",
                "until": "2026-11-27T12:30:00Z",
                "words": "slow down",
                "seconds": 30,
                "rounds": 1
            }]
        }),
        "2026-11-27T12:00:05Z",
    );
    store
        .apply_cooldowns("cool-run", &[started, failed])
        .unwrap();

    let mut facts = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        let routes: Vec<_> = candidate.cooling.iter().map(|c| c.route.clone()).collect();
        facts.push((candidate.id, candidate.waits.to_vec(), routes));
        Judgement::Defer
    };
    store.claim_next(&ask("worker-a", 1), &mut defer).unwrap();
    let dropped = Awaited {
        wait,
        state: EntryState::Dropped,
    };
    assert_eq!(facts, [(child, vec![dropped], vec!["primary".to_string()])]);
}

#[test]
fn a_blank_worker_or_a_bad_instant_is_refused_before_the_transaction() {
    let (srv, store) = store();
    put(&store, 0, &[]);
    let queries = srv.db.lock().unwrap().queries.len();
    let err = claim_admitting(&store, " ", NOW).unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::BlankWorker)));
    let err = claim_admitting(&store, "worker-a", "later").unwrap_err();
    assert!(matches!(err, StoreError::Clock { ref now } if now == "later"));
    assert_eq!(srv.db.lock().unwrap().queries.len(), queries);
}
