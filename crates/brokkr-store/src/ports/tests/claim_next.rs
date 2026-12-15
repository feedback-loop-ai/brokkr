//! Judged `claim_next` conformance (decision 0130 rulings 1–3): the same
//! scenario runs against an in-memory port, the co-located [`SqlitePorts`]
//! and the isolated [`SqliteCoordinationStore`], then the SQLite-only
//! fences, holds, latches, cool-down facts and claim rows.

use rusqlite::Connection;

use super::split::waits_effect_payload;
use super::*;
use crate::ports::{ClaimCandidate, Claimed, Judgement, SqliteCoordinationStore};
use crate::{Attribution, Generation, QueueCommand, QueueRefusal, WaitOn};

const NOW: &str = "2026-11-26T10:00:00Z";

fn ask(worker: &str, generation: Generation) -> ClaimRequest<'_> {
    ClaimRequest {
        worker,
        generation,
        now: NOW,
    }
}

fn put(coord: &dyn CoordinationStore, priority: i64, waits: &[Wait]) -> EntryId {
    let entry = NewEntry {
        payload: "launch",
        priority,
        waits,
    };
    coord.enqueue(&entry, NOW).unwrap()
}

fn claimed(outcome: ClaimOutcome) -> Claimed {
    match outcome {
        ClaimOutcome::Claimed(claimed) => claimed,
        other => panic!("expected a claim, got {other:?}"),
    }
}

fn state_of(coord: &dyn CoordinationStore, id: EntryId) -> EntryState {
    let listed = coord.list_queue().unwrap();
    listed.into_iter().find(|e| e.id == id).unwrap().state
}

/// The whole judged claim, as any backend must answer it.
fn judged_claim_conformance(coord: &dyn CoordinationStore, generation: Generation) -> EntryId {
    let me = ask("worker-a", generation);
    let mut unreachable = |_: &ClaimCandidate<'_>| -> Judgement { panic!("nothing is queued") };
    assert_eq!(
        coord.claim_next(&me, &mut unreachable).unwrap(),
        ClaimOutcome::Empty
    );

    let first = put(coord, 0, &[]);
    let urgent = put(coord, 5, &[]);
    let wait = Wait {
        entry: first,
        on: WaitOn::Completed,
    };
    let later = put(coord, 0, &[wait]);

    let mut seen = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        seen.push((candidate.id, candidate.priority, candidate.waits.to_vec()));
        Judgement::Defer
    };
    let outcome = coord.claim_next(&me, &mut defer).unwrap();
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 3 });
    let order: Vec<EntryId> = seen.iter().map(|(id, ..)| *id).collect();
    assert_eq!(order, [urgent, first, later]);
    assert_eq!(seen[0].1, 5);
    let awaiting = Awaited {
        wait,
        state: EntryState::Queued,
    };
    assert_eq!(seen[2].2, vec![awaiting]);
    for id in [first, urgent, later] {
        assert_eq!(state_of(coord, id), EntryState::Queued);
    }

    let mut admit_first = |candidate: &ClaimCandidate<'_>| match candidate.id == first {
        true => Judgement::Admit,
        false => Judgement::Defer,
    };
    let took = claimed(coord.claim_next(&me, &mut admit_first).unwrap());
    assert_eq!(
        took,
        Claimed {
            id: first,
            priority: 0,
            payload: "launch".to_string(),
            added_at: NOW.to_string(),
            waits: Vec::new(),
            worker: "worker-a".to_string(),
            generation,
            claimed_at: NOW.to_string(),
        }
    );
    assert_eq!(state_of(coord, first), EntryState::Launching);
    assert_eq!(state_of(coord, urgent), EntryState::Queued);
    first
}

/// One entry launching at a time, journal-wide (decision 0095 ruling 7).
fn refuses_a_second_claim_in_flight(coord: &dyn CoordinationStore, generation: Generation) {
    let first = judged_claim_conformance(coord, generation);
    let mut admit_all = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let me = ask("worker-b", generation);
    let err = coord.claim_next(&me, &mut admit_all).unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::InFlight(id)) if id == first));
}

/// The refusals every backend makes before it writes anything.
fn refuses_before_writing(coord: &dyn CoordinationStore, generation: Generation) {
    let id = put(coord, 0, &[]);
    let mut admit_all = |_: &ClaimCandidate<'_>| Judgement::Admit;
    for blank in ["", "  "] {
        let err = coord
            .claim_next(&ask(blank, generation), &mut admit_all)
            .unwrap_err();
        assert!(matches!(err, StoreError::Queue(QueueRefusal::BlankWorker)));
    }
    let late = ClaimRequest {
        now: "not-a-time",
        ..ask("worker-a", generation)
    };
    let err = coord.claim_next(&late, &mut admit_all).unwrap_err();
    assert!(matches!(err, StoreError::Clock { ref now } if now == "not-a-time"));
    assert_eq!(state_of(coord, id), EntryState::Queued);
}

fn sqlite_claim_row(path: &std::path::Path) -> (String, i64, String) {
    let conn = Connection::open(path).unwrap();
    conn.query_row(
        "SELECT c.operator, q.generation, q.digest
         FROM queue_claims q JOIN queue_commands c ON c.seq = q.seq",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .unwrap()
}

/// The claim row a port claim by `worker-a` under `generation` writes.
fn assert_port_claim_row(path: &std::path::Path, generation: Generation) {
    let (operator, recorded, digest) = sqlite_claim_row(path);
    assert_eq!(
        (operator.as_str(), recorded, digest.as_str()),
        ("worker-a", generation.0, "port-claim")
    );
}

/// An isolated `queue.db` in a directory of its own, and its path.
fn split_queue() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    SqliteCoordinationStore,
) {
    let dir = tempdir().unwrap();
    let path = dir.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&path).unwrap();
    (dir, path, coord)
}

fn hold_split_queue(path: &std::path::Path) -> Generation {
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "INSERT INTO dispatch_holders (host, pid, started_at) VALUES (NULL, 1, ?1)",
        [NOW],
    )
    .unwrap();
    Generation(conn.last_insert_rowid())
}

#[test]
fn memory_port_answers_the_judged_claim() {
    let coord = MemCoordinationStore::default();
    judged_claim_conformance(&coord, Generation(1));
}

#[test]
fn a_borrowed_port_forwards_the_claim_to_the_port_it_borrows() {
    let coord = MemCoordinationStore::default();
    let id = put(&coord, 0, &[]);
    let borrowed = &coord;
    let mut admit_all = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let ask = ask("worker-a", Generation(1));
    let outcome = CoordinationStore::claim_next(&borrowed, &ask, &mut admit_all).unwrap();
    assert_eq!(claimed(outcome).id, id);
    assert_eq!(state_of(&coord, id), EntryState::Launching);
}

#[test]
fn memory_port_refuses_before_writing() {
    let coord = MemCoordinationStore::default();
    refuses_before_writing(&coord, Generation(1));
}

#[test]
fn co_located_sqlite_answers_the_judged_claim() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("forge.db");
    let mut store = Store::open(&path).unwrap();
    let generation = store.dispatch_hold(7).unwrap();
    refuses_a_second_claim_in_flight(&SqlitePorts::new(&store), generation);
    assert_port_claim_row(&path, generation);
}

#[test]
fn co_located_sqlite_refuses_before_writing() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let generation = store.dispatch_hold(7).unwrap();
    refuses_before_writing(&SqlitePorts::new(&store), generation);
}

#[test]
fn split_sqlite_answers_the_judged_claim() {
    let (_dir, path, coord) = split_queue();
    let generation = hold_split_queue(&path);
    refuses_a_second_claim_in_flight(&coord, generation);
    assert_port_claim_row(&path, generation);
}

#[test]
fn split_sqlite_refuses_before_writing() {
    let (_dir, path, coord) = split_queue();
    refuses_before_writing(&coord, hold_split_queue(&path));
}

#[test]
fn sqlite_fences_a_claim_by_the_journals_latest_holder() {
    let (_dir, path, coord) = split_queue();
    let mut admit_all = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let unheld = Generation(1);
    let err = coord
        .claim_next(&ask("worker-a", unheld), &mut admit_all)
        .unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::Superseded(g)) if g == unheld));

    let id = put(&coord, 0, &[]);
    let old = hold_split_queue(&path);
    let newer = hold_split_queue(&path);
    let err = coord
        .claim_next(&ask("worker-a", old), &mut admit_all)
        .unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::Superseded(g)) if g == old));
    assert_eq!(state_of(&coord, id), EntryState::Queued);
    let took = claimed(
        coord
            .claim_next(&ask("worker-b", newer), &mut admit_all)
            .unwrap(),
    );
    assert_eq!((took.id, took.generation), (id, newer));
}

#[test]
fn sqlite_never_offers_a_held_or_latched_entry() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let generation = store.dispatch_hold(7).unwrap();
    let by = Attribution {
        operator: "op",
        reason: "test",
    };
    let held = store
        .queue_add(
            NewEntry {
                payload: "launch",
                priority: 3,
                waits: &[],
            },
            by,
        )
        .unwrap();
    let latched = store
        .queue_add(
            NewEntry {
                payload: "launch",
                priority: 2,
                waits: &[],
            },
            by,
        )
        .unwrap();
    let open = store
        .queue_add(
            NewEntry {
                payload: "launch",
                priority: 1,
                waits: &[],
            },
            by,
        )
        .unwrap();
    store.queue_command(held, QueueCommand::Hold, by).unwrap();
    let seen = store.queue_entry(latched).unwrap().seen();
    store.queue_latch(latched, "drift", seen, by).unwrap();

    let mut offered = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        offered.push(candidate.id);
        Judgement::Defer
    };
    let ports = SqlitePorts::new(&store);
    let outcome = ports
        .claim_next(&ask("worker-a", generation), &mut defer)
        .unwrap();
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 1 });
    assert_eq!(offered, [open]);
}

#[test]
fn sqlite_offers_the_cool_downs_in_force_to_the_judge() {
    let (_dir, path, coord) = split_queue();
    let generation = hold_split_queue(&path);
    let failed = sealed_event(
        "cool-1",
        2,
        EventType::EffectFailed,
        waits_effect_payload("2026-11-26T10:15:00Z", "2026-11-26T10:05:00Z"),
        ZERO_HASH,
        "2026-11-26T10:01:00Z",
    );
    assert_eq!(coord.apply_cooldowns("cool-1", &[failed]).unwrap(), 2);
    put(&coord, 0, &[]);

    let mut providers = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        providers.extend(candidate.cooling.iter().map(|c| c.provider.clone()));
        Judgement::Defer
    };
    coord
        .claim_next(&ask("worker-a", generation), &mut defer)
        .unwrap();
    assert_eq!(providers, ["anthropic", "openai"]);
}

/// Every entry `coord` offers a judge that defers each, in the order offered.
fn offered(coord: &dyn CoordinationStore, me: &ClaimRequest<'_>) -> Vec<EntryId> {
    let mut seen = Vec::new();
    let mut defer = |candidate: &ClaimCandidate<'_>| {
        seen.push(candidate.id);
        Judgement::Defer
    };
    coord.claim_next(me, &mut defer).unwrap();
    seen
}

fn put_in(
    coord: &dyn CoordinationStore,
    realm: &str,
    priority: i64,
    waits: &[Wait],
) -> Result<EntryId, StoreError> {
    let payload = format!(r#"{{"map":{{"named":{{"realm":"{realm}"}}}}}}"#);
    coord.enqueue(
        &NewEntry {
            payload: &payload,
            priority,
            waits,
        },
        NOW,
    )
}

#[test]
fn sqlite_refuses_an_invalid_pinned_realm_name() {
    let (_dir, _path, coord) = split_queue();
    let refused = put_in(&coord, "ALPHA", 0, &[]).unwrap_err();
    assert!(
        matches!(refused, StoreError::Queue(QueueRefusal::InvalidRealmName(realm)) if realm == "ALPHA")
    );
    assert_eq!(coord.list_queue().unwrap(), []);
}

#[test]
fn version_8_split_queue_reads_its_realms_before_migrating_on_open() {
    let (_dir, path, coord) = split_queue();
    let first = put_in(&coord, "alpha", 0, &[]).unwrap();
    let second = put_in(&coord, "beta", 0, &[]).unwrap();
    drop(coord);
    let conn = Connection::open(&path).unwrap();
    crate::queue::downgrade_to_v8(&conn);
    let legacy_place: i64 = conn
        .query_row(
            "SELECT position FROM queue_entries WHERE entry_id = ?1",
            [second.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(legacy_place, 2);
    assert_eq!(crate::queue::queue_schema(&conn).unwrap(), Some(8));

    let old = SqliteCoordinationStore::list_queue_read_only(&path).unwrap();
    let labeled: Vec<_> = old
        .iter()
        .map(|entry| (entry.id, entry.realm.as_deref()))
        .collect();
    assert_eq!(labeled, [(first, Some("alpha")), (second, Some("beta"))]);
    assert_eq!(crate::queue::queue_schema(&conn).unwrap(), Some(8));
    let coord = SqliteCoordinationStore::open(&path).unwrap();
    assert_eq!(crate::queue::queue_schema(&conn).unwrap(), Some(9));
    assert_eq!(coord.list_queue().unwrap(), old);
    let next = put_in(&coord, "alpha", 0, &[]).unwrap();
    let ids: Vec<_> = coord
        .list_queue()
        .unwrap()
        .iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(ids, [first, second, next]);
}

#[test]
fn sqlite_claim_checks_a_realms_ready_entries_behind_its_latched_head() {
    let (_dir, path, coord) = split_queue();
    let generation = hold_split_queue(&path);
    let head = put_in(&coord, "alpha", 0, &[]).unwrap();
    let next = put_in(&coord, "alpha", 0, &[]).unwrap();
    put_in(&coord, "beta", 0, &[]).unwrap();
    coord
        .queue_latch(
            head,
            "drift",
            coord.queue_entry(head).unwrap().seen(),
            Attribution {
                operator: "judge",
                reason: "drift",
            },
        )
        .unwrap();
    let mut admit = |candidate: &ClaimCandidate<'_>| {
        assert_ne!(candidate.id, head);
        Judgement::Admit
    };
    assert_eq!(
        claimed(
            coord
                .claim_next(&ask("worker", generation), &mut admit)
                .unwrap()
        )
        .id,
        next
    );
}

/// Decision 0152 ruling 4: a high-priority batch in one realm takes turns
/// with every other realm's entries, and a claim from a realm hands the
/// next turn to another; a wait names an entry of any realm.
fn takes_turns_across_realms(coord: &dyn CoordinationStore, generation: Generation) {
    let me = ask("worker-a", generation);
    let prerequisite = put_in(coord, "alpha", 9, &[]).unwrap();
    let wait = Wait {
        entry: prerequisite,
        on: WaitOn::Completed,
    };
    let blocked = put_in(coord, "beta", 9, &[wait]).unwrap();
    let ready = put_in(coord, "beta", 0, &[]).unwrap();
    let following = put_in(coord, "alpha", 0, &[]).unwrap();
    assert_eq!(
        offered(coord, &me),
        [prerequisite, following, blocked, ready]
    );

    let claim_and_return = |expected: EntryId| {
        let mut admit = |candidate: &ClaimCandidate<'_>| {
            if candidate.id == blocked {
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
        assert_eq!(
            claimed(coord.claim_next(&me, &mut admit).unwrap()).id,
            expected
        );
        coord
            .queue_reclaim_port(expected, "worker-a", generation, "returned")
            .unwrap();
    };
    claim_and_return(prerequisite);
    assert_eq!(
        offered(coord, &me),
        [blocked, ready, prerequisite, following]
    );
    claim_and_return(ready);
    assert_eq!(
        offered(coord, &me),
        [prerequisite, following, blocked, ready]
    );

    let listed = coord.list_queue().unwrap();
    let beta = listed.iter().find(|entry| entry.id == blocked).unwrap();
    assert_eq!(
        (beta.realm.as_deref(), beta.position),
        (Some("beta"), Some(1))
    );
    assert_eq!(beta.waits, [wait]);
}

#[test]
fn co_located_sqlite_takes_turns_across_realms() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let generation = store.dispatch_hold(7).unwrap();
    takes_turns_across_realms(&SqlitePorts::new(&store), generation);
}

#[test]
fn split_sqlite_takes_turns_across_realms() {
    let (_dir, path, coord) = split_queue();
    takes_turns_across_realms(&coord, hold_split_queue(&path));
}
