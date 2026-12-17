//! Offline tests for the judged multi-worker claim (decision 0130 ruling
//! 4): admission verdicts, deferral, an empty queue, contention
//! between workers, keyset paging past deferred rows, lease fencing and the
//! facts the judge reads inside the claim's transaction.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    Awaited, ClaimCandidate, ClaimOutcome, ClaimRequest, Claimed, CoordinationStore, Judgement,
};
use brokkr_store::{
    EntryId, EntryState, Generation, NewEntry, QueueRefusal, StoreError, Wait, WaitOn,
};
use serde_json::json;

use crate::test_support::{claim_admitting, sealed_env as env, MockPgServer};
use crate::{PgError, PgStore};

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
fn a_refusing_final_check_leaves_both_the_latch_and_claim_unwritten() {
    let (srv, store) = store();
    let deferred = put(&store, 5, &[]);
    let admitted = put(&store, 0, &[]);
    let refusal = store.claim_next_checked(
        &ask("worker", 1),
        &mut |candidate| {
            if candidate.id == deferred {
                Judgement::Latch("drift".into())
            } else {
                Judgement::Admit
            }
        },
        &mut |count| {
            assert_eq!(count, 2);
            Err(QueueRefusal::UnknownEntry(EntryId(99)).into())
        },
    );
    assert!(matches!(
        refusal,
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(99))))
    ));
    assert_eq!(status_of(&srv, admitted), "pending");
    assert_eq!(store.queue_entry(deferred).unwrap().latch, None);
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
    let third = put(&store, 0, &[]);
    let mut admit_all = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let newer = store
        .claim_next(&ask("worker-a", 2), &mut admit_all)
        .unwrap();
    let took = Claimed {
        id: third,
        priority: 0,
        payload: "launch".to_string(),
        added_at: NOW.to_string(),
        waits: Vec::new(),
        worker: "worker-a".to_string(),
        generation: Generation(2),
        claimed_at: NOW.to_string(),
    };
    assert_eq!(newer, ClaimOutcome::Claimed(took));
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

/// The claim holds the connection while its judge runs: a call the judge
/// makes back on that thread is refused by name, never left waiting for
/// its own claim, and the claim it judges still lands and lets go. The
/// claim and its mock server live on a thread of their own, so a wait
/// fails the test rather than hanging it.
#[test]
fn a_judge_that_calls_back_into_the_claiming_store_is_refused_not_deadlocked() {
    let (done, finished) = mpsc::channel();
    thread::spawn(move || {
        let (_srv, store) = store();
        let first = put(&store, 0, &[]);
        let mut calls = Vec::new();
        let mut reenter = |_: &ClaimCandidate<'_>| {
            let entry = NewEntry {
                payload: "launch",
                priority: 0,
                waits: &[],
            };
            calls = vec![
                store.enqueue(&entry, NOW).map(drop),
                store.list_queue().map(drop),
                store.active_cooldowns(NOW).map(drop),
                store.apply_cooldowns("run", &[]).map(drop),
                store.sync_cooldowns_from(&store).map(drop),
                claim_admitting(&store, "worker-b", NOW).map(drop),
            ];
            Judgement::Admit
        };
        let outcome = store.claim_next(&ask("worker-a", 1), &mut reenter);
        done.send((first, outcome, calls, store.list_queue()))
            .unwrap();
    });
    let (first, outcome, calls, after) = finished
        .recv_timeout(Duration::from_secs(10))
        .expect("a call back into the store waited for its own claim");

    assert_eq!(calls.len(), 6);
    assert_eq!(
        QueueRefusal::Reentered.to_string(),
        "a queue claim's judge called back into the store that is claiming; the call read and \
         wrote nothing"
    );
    for call in calls {
        assert!(
            matches!(call, Err(StoreError::Queue(QueueRefusal::Reentered))),
            "{call:?}"
        );
    }
    let ClaimOutcome::Claimed(took) = outcome.unwrap() else {
        panic!("the judge admitted the entry");
    };
    assert_eq!((took.id, took.worker.as_str()), (first, "worker-a"));
    let after: Vec<_> = after.unwrap().into_iter().map(|e| e.id).collect();
    assert_eq!(after, [first]);
}

#[test]
fn a_call_from_another_thread_waits_for_the_claim_and_is_answered() {
    let (_srv, store) = store();
    put(&store, 0, &[]);
    let listed = thread::scope(|scope| {
        let store = &store;
        let mut other = None;
        let mut admit_beside_a_reader = |_: &ClaimCandidate<'_>| {
            let (calling, called) = mpsc::channel();
            other = Some(scope.spawn(move || {
                calling.send(()).unwrap();
                store.list_queue()
            }));
            called.recv().unwrap();
            // Long enough for a refusal to be answered inside the claim.
            thread::sleep(Duration::from_millis(100));
            Judgement::Admit
        };
        store
            .claim_next(&ask("worker-a", 1), &mut admit_beside_a_reader)
            .unwrap();
        other.expect("the judge ran").join().unwrap()
    });
    assert_eq!(listed.unwrap()[0].state, EntryState::Launching);
}

#[test]
fn a_judge_that_panics_leaves_no_claim_standing_on_its_thread() {
    let (_srv, store) = store();
    put(&store, 0, &[]);
    let mut panics = |_: &ClaimCandidate<'_>| -> Judgement { panic!("the judge") };
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        store.claim_next(&ask("worker-a", 1), &mut panics)
    }));
    let said = unwound.unwrap_err();
    assert_eq!(said.downcast_ref::<&str>(), Some(&"the judge"));

    // The panic closed the connection mid-transaction, and that is what a
    // later call on this thread is told, not that a claim still holds it.
    let StoreError::Io(err) = store.list_queue().unwrap_err() else {
        panic!("a closed connection is an io refusal");
    };
    let closed = err.get_ref().and_then(|e| e.downcast_ref::<PgError>());
    assert!(matches!(closed, Some(PgError::ConnectionClosed)), "{err}");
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

#[test]
fn competing_claims_lock_before_selecting_and_marking_a_realm() {
    let (srv, first_conn) = store();
    let first = put(&first_conn, 0, &[]);
    let same_realm = put(&first_conn, 0, &[]);
    let other_realm = first_conn
        .enqueue(
            &NewEntry {
                payload: r#"{"map":{"named":{"realm":"beta"}}}"#,
                priority: 0,
                waits: &[],
            },
            NOW,
        )
        .unwrap();
    let second_conn = PgStore::connect(&srv.config()).unwrap();
    let mut gate = crate::wire::PgClient::connect(&srv.config()).unwrap();
    let key = crate::locks::advisory_key("queue-claim-mark", "public");
    gate.query("BEGIN", &[]).unwrap();
    crate::locks::lock_advisory_xact(&mut gate, key).unwrap();

    let (send, receive) = mpsc::channel();
    thread::scope(|scope| {
        for (conn, worker) in [(first_conn, "first"), (second_conn, "second")] {
            let send = send.clone();
            scope.spawn(move || {
                let mut judge = |candidate: &ClaimCandidate<'_>| {
                    send.send(candidate.id).unwrap();
                    Judgement::Admit
                };
                let outcome = conn.claim_next(&ask(worker, 1), &mut judge).unwrap();
                assert!(matches!(outcome, ClaimOutcome::Claimed(_)));
            });
        }
        let waited = srv.wait_for_advisory_waiter_within(key, Duration::from_secs(2));
        let before_commit = receive.try_recv();
        let marks_before_commit = srv.db.lock().unwrap().queue_claim_marks.clone();
        gate.query("COMMIT", &[]).unwrap();
        assert!(waited, "a claim should wait for the turn lock");
        assert_eq!(before_commit, Err(mpsc::TryRecvError::Empty));
        assert_eq!(marks_before_commit, Default::default());
    });
    let offered: Vec<_> = receive.try_iter().collect();
    assert_eq!(offered, [first, other_realm]);
    let db = srv.db.lock().unwrap();
    assert_eq!(
        db.queue_claim_marks,
        [(first.0, 1), (other_realm.0, 2)].into()
    );
    assert_eq!(db.queue_entries[&same_realm.0].2, "pending");
}

#[test]
fn claims_in_different_schemas_do_not_serialize_their_turn_lock() {
    let srv = MockPgServer::start();
    let cfg_one = crate::PgConfig::parse(&format!("{}?search_path=one", srv.url())).unwrap();
    let cfg_two =
        crate::PgConfig::parse(&format!("{}?search_path=two&io_timeout=1", srv.url())).unwrap();
    let store_one = PgStore::connect(&cfg_one).unwrap();
    let store_two = PgStore::connect(&cfg_two).unwrap();
    let first = put(&store_one, 0, &[]);

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (two_outcome, two_saw) = thread::scope(|scope| {
        let handle = scope.spawn(move || {
            let mut judge = |candidate: &ClaimCandidate<'_>| {
                entered_tx.send(candidate.id).unwrap();
                release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
                Judgement::Admit
            };
            store_one.claim_next(&ask("worker-one", 1), &mut judge)
        });
        assert_eq!(
            entered_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            first
        );
        let mut saw = Vec::new();
        let outcome = store_two.claim_next(&ask("worker-two", 1), &mut |candidate| {
            saw.push(candidate.id);
            Judgement::Defer
        });
        let _ = release_tx.send(());
        let one_outcome = handle.join().unwrap().unwrap();
        assert!(matches!(one_outcome, ClaimOutcome::Claimed(claim) if claim.id == first));
        (outcome, saw)
    });
    assert!(
        matches!(two_outcome, Ok(ClaimOutcome::Deferred { judged: 1 })),
        "{two_outcome:?}"
    );
    assert_eq!(two_saw, [first]);

    // An empty search_path (NULL current_schema()) fails closed before taking the lock.
    let empty_srv = MockPgServer::start();
    let empty_store = PgStore::connect(&empty_srv.config()).unwrap();
    empty_srv.db.lock().unwrap().search_path = crate::test_support::MockSearchPath::Schemas(vec![]);
    let refused = empty_store
        .claim_next(&ask("worker-empty", 1), &mut |_| Judgement::Admit)
        .unwrap_err();
    assert!(matches!(refused, StoreError::Io(_)), "{refused:?}");
}
