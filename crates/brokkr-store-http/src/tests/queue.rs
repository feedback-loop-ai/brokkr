//! The queue over HTTP: entries, the judged claim, and a claim's steps,
//! each beside the same on a journal reached directly.

use std::num::NonZeroU32;

use brokkr_store::ports::{ClaimOutcome, ClaimRequest, Judgement};
use brokkr_store::{
    Attribution, EntryId, EntryState, Generation, NewEntry, QueueRefusal, StartRefusal, StoreError,
    Wait, WaitOn,
};

use super::{outcome, over_http, parity, start, Dyn};

const NOW: &str = "2026-12-10T00:00:00Z";

fn enqueue(j: &Dyn<'_>, payload: &str, priority: i64, waits: &[Wait]) -> EntryId {
    let new = NewEntry {
        payload,
        priority,
        waits,
    };
    j.coordination().enqueue(&new, NOW).unwrap()
}

fn ask(worker: &str, generation: Generation) -> ClaimRequest<'_> {
    ClaimRequest {
        worker,
        generation,
        now: NOW,
    }
}

fn by() -> Attribution<'static> {
    Attribution {
        operator: "op",
        reason: "why",
    }
}

#[test]
fn entries_are_queued_listed_latched_and_repinned_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        let first = enqueue(j, "a", 0, &[]);
        let wait = Wait {
            entry: first,
            on: WaitOn::Completed,
        };
        let second = enqueue(j, "b", 0, &[wait]);
        let seen = c.queue_entry(first).unwrap().seen();
        c.queue_latch(first, "drift", seen, by()).unwrap();
        let latched = c.queue_entry(first).unwrap();
        c.queue_repin(first, "a2", latched.seen(), by()).unwrap();
        (
            latched,
            c.list_queue().unwrap(),
            c.queue_entry(second).unwrap(),
        )
    });
    assert_eq!(
        read.0.latch.as_ref().map(|latch| latch.finding.as_str()),
        Some("drift")
    );
    assert_eq!(read.1[0].payload, "a2");
    assert_eq!(read.1[0].seen().latch(), None);
    assert_eq!(
        read.2.waits,
        vec![Wait {
            entry: EntryId(1),
            on: WaitOn::Completed
        }]
    );
}

#[test]
fn a_judged_claim_defers_latches_and_admits_as_directly() {
    let claimed = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        let empty = c
            .claim_next(&ask("w", generation), &mut |_| Judgement::Admit)
            .unwrap();
        let a = enqueue(j, "a", 0, &[]);
        enqueue(j, "b", 0, &[]);
        let on_a = Wait {
            entry: a,
            on: WaitOn::Completed,
        };
        enqueue(j, "c", 0, &[on_a]);
        let deferred = c
            .claim_next(&ask("w", generation), &mut |_| Judgement::Defer)
            .unwrap();
        let mut judge =
            |candidate: &brokkr_store::ports::ClaimCandidate<'_>| match candidate.payload {
                "a" => Judgement::Defer,
                "b" => Judgement::Latch("drift".to_string()),
                _ => {
                    let awaited = &candidate.waits[0];
                    assert_eq!(
                        (awaited.wait.entry, &awaited.state),
                        (a, &EntryState::Queued)
                    );
                    Judgement::Admit
                }
            };
        let claimed = c.claim_next(&ask("w", generation), &mut judge).unwrap();
        (
            empty,
            deferred,
            claimed,
            c.queue_entry(EntryId(2)).unwrap().latch,
        )
    });
    assert_eq!(claimed.0, ClaimOutcome::Empty);
    assert_eq!(claimed.1, ClaimOutcome::Deferred { judged: 3 });
    assert!(
        matches!(&claimed.2, ClaimOutcome::Claimed(c) if c.id == EntryId(3) && c.worker == "w")
    );
    assert_eq!(
        claimed.3.map(|latch| latch.finding),
        Some("drift".to_string())
    );
}

#[test]
fn a_claim_whose_queue_moved_is_judged_again_on_what_the_claim_reads() {
    let (outcome, offered) = over_http(|j: &Dyn<'_>| {
        let c = j.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        enqueue(j, "a", 0, &[]);
        enqueue(j, "b", 0, &[]);
        let mut offered = Vec::new();
        let mut judge = |candidate: &brokkr_store::ports::ClaimCandidate<'_>| {
            offered.push(candidate.payload.to_string());
            if offered.len() == 1 {
                let seen = c.queue_entry(candidate.id).unwrap().seen();
                c.queue_repin(candidate.id, "a2", seen, by()).unwrap();
            }
            if candidate.payload == "b" {
                Judgement::Admit
            } else {
                Judgement::Defer
            }
        };
        let outcome = c.claim_next(&ask("w", generation), &mut judge).unwrap();
        (outcome, offered)
    });
    assert_eq!(offered, ["a", "b", "a2", "b"]);
    assert!(matches!(outcome, ClaimOutcome::Claimed(c) if c.payload == "b"));
}

#[test]
fn a_claim_whose_queue_shrank_is_judged_again_on_what_the_claim_reads() {
    let offered = over_http(|j: &Dyn<'_>| {
        let c = j.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        enqueue(j, "a", 0, &[]);
        let b = enqueue(j, "b", 0, &[]);
        let mut offered = Vec::new();
        let mut judge = |candidate: &brokkr_store::ports::ClaimCandidate<'_>| {
            offered.push(candidate.payload.to_string());
            if candidate.id == b {
                c.queue_latch(b, "drift", candidate.seen, by()).unwrap();
            }
            Judgement::Defer
        };
        let outcome = c.claim_next(&ask("w", generation), &mut judge).unwrap();
        assert_eq!(outcome, ClaimOutcome::Deferred { judged: 1 });
        offered
    });
    assert_eq!(offered, ["a", "b", "a"]);
}

#[test]
fn a_claim_whose_queue_grows_under_every_round_ends_contended() {
    let (err, rounds) = over_http(|j: &Dyn<'_>| {
        let c = j.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        enqueue(j, "a", 0, &[]);
        let mut rounds = 0;
        let mut judge = |candidate: &brokkr_store::ports::ClaimCandidate<'_>| {
            if candidate.payload == "a" {
                rounds += 1;
                enqueue(j, "more", 0, &[]);
            }
            Judgement::Defer
        };
        let err = c.claim_next(&ask("w", generation), &mut judge).unwrap_err();
        (err, rounds)
    });
    assert_eq!(rounds, 8);
    assert!(err.is_contention());
    assert!(matches!(
        err,
        StoreError::Contended {
            operation: "claim_next",
            ..
        }
    ));
}

#[test]
fn a_claim_and_its_steps_run_under_each_generation_as_directly() {
    let steps = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        let g1 = c.dispatch_hold(11).unwrap();
        let a = enqueue(j, "a", 0, &[]);
        let b = enqueue(j, "b", 0, &[]);
        let admit = &mut |_: &brokkr_store::ports::ClaimCandidate<'_>| Judgement::Admit;
        c.claim_next(&ask("w", g1), admit).unwrap();
        let stands = c.claim_lease_stands(a, "w", g1).unwrap();
        let bound = NonZeroU32::new(2).unwrap();
        let reclaimed = c.queue_fail_port(a, "w", g1, None, bound, "r").unwrap();
        c.claim_next(&ask("w", g1), admit).unwrap();
        c.queue_reclaim_port(a, "w", g1, "r").unwrap();
        c.claim_next(&ask("w", g1), admit).unwrap();
        let g2 = c.dispatch_hold(12).unwrap();
        c.queue_reconcile_reclaim(a, "w2", g2, "r").unwrap();
        c.claim_next(&ask("w2", g2), admit).unwrap();
        let g3 = c.dispatch_hold(13).unwrap();
        start(j, "run-1");
        c.queue_reconcile_link(a, "w3", g3, "run-1", "r").unwrap();
        c.claim_next(&ask("w3", g3), admit).unwrap();
        let held = c
            .queue_fail_port(
                b,
                "w3",
                g3,
                Some(StartRefusal::Compile),
                NonZeroU32::MIN,
                "r",
            )
            .unwrap();
        c.queue_entry(b).unwrap();
        (stands, reclaimed, held, c.queue_entry(a).unwrap().state, g3)
    });
    assert!(steps.0);
    assert_eq!(steps.1, brokkr_store::Disposal::Reclaimed(0));
    assert_eq!(
        steps.2,
        brokkr_store::Disposal::Held(StartRefusal::Compile, 1)
    );
    assert_eq!(
        steps.3,
        EntryState::Claimed {
            run: "run-1".to_string(),
            merged: false
        }
    );
    assert_eq!(steps.4, Generation(3));
}

#[test]
fn a_linked_claim_is_adopted_and_spawned_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        let g1 = c.dispatch_hold(11).unwrap();
        let a = enqueue(j, "a", 0, &[]);
        c.claim_next(&ask("w", g1), &mut |_| Judgement::Admit)
            .unwrap();
        start(j, "run-a");
        c.queue_link_port(a, "w", g1, "run-a", "r").unwrap();
        let g2 = c.dispatch_hold(12).unwrap();
        let lease = c.queue_entry_claim_lease(a).unwrap();
        c.queue_adopt_port(a, "w2", g2, "1:w", "r").unwrap();
        let spawned_before = c.queue_entry_spawned(a).unwrap();
        c.queue_spawn_port(a, "w2", g2, "r").unwrap();
        let holder = c.dispatch_holder().unwrap().map(|(g, pid, _)| (g, pid));
        (
            lease,
            spawned_before,
            c.queue_entry_spawned(a).unwrap(),
            c.queue_entry_claim_generation(a).unwrap(),
            holder,
        )
    });
    assert_eq!(read.0, Some(("1:w".to_string(), Generation(1))));
    assert_eq!((read.1, read.2), (false, true));
    assert_eq!(read.3, Some(Generation(2)));
    assert_eq!(read.4, Some((Generation(2), 12)));
}

#[test]
fn the_queue_refuses_over_http_with_the_refusals_it_gives_directly() {
    let refused = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        let admit = &mut |_: &brokkr_store::ports::ClaimCandidate<'_>| Judgement::Admit;
        let blank = outcome(c.claim_next(&ask(" ", generation), admit));
        let superseded = outcome(c.claim_next(&ask("w", Generation(9)), admit));
        enqueue(j, "a", 0, &[]);
        enqueue(j, "b", 0, &[]);
        c.claim_next(&ask("w", generation), admit).unwrap();
        let in_flight = outcome(c.claim_next(&ask("w", generation), admit));
        let unknown = outcome(c.queue_entry(EntryId(99)));
        let new = NewEntry {
            payload: "c",
            priority: 0,
            waits: &[Wait {
                entry: EntryId(99),
                on: WaitOn::Completed,
            }],
        };
        let unknown_wait = outcome(c.enqueue(&new, NOW));
        let clock = outcome(c.active_cooldowns("not a time"));
        (blank, superseded, in_flight, unknown, unknown_wait, clock)
    });
    assert_eq!(
        refused.0,
        Err(format!("Queue: {}", QueueRefusal::BlankWorker))
    );
    assert_eq!(
        refused.1,
        Err(format!(
            "Queue: {}",
            QueueRefusal::Superseded(Generation(9))
        ))
    );
    assert_eq!(
        refused.2,
        Err(format!("Queue: {}", QueueRefusal::InFlight(EntryId(1))))
    );
    assert_eq!(
        refused.3,
        Err(format!(
            "Queue: {}",
            QueueRefusal::UnknownEntry(EntryId(99))
        ))
    );
    assert_eq!(
        refused.4,
        Err(format!("Queue: {}", QueueRefusal::UnknownWait(EntryId(99))))
    );
    assert!(refused.5.unwrap_err().starts_with("Clock: "));
}
