//! The queue over HTTP: entries, the judged claim, and a claim's steps,
//! each beside the same on a journal reached directly.

use std::num::NonZeroU32;
use std::sync::Barrier;
use std::thread;

use brokkr_store::ports::{
    ClaimOutcome, ClaimRequest, CoordinationLocks, CoordinationStore, DynJournal, Judgement,
    OwnedSqlitePorts, QueueClaims, QueuePorts, QueueRead, QueueWrite, SqlitePorts,
};
use brokkr_store::{
    Attribution, EntryId, EntryState, Generation, NewEntry, QueueEntry, QueueRefusal, StartRefusal,
    Store, StoreError, Wait, WaitOn,
};

use super::{over_http, parity, start, Dyn};

const NOW: &str = "2026-12-10T00:00:00Z";

fn enqueue(j: &Dyn<'_>, payload: &str, priority: i64, waits: &[Wait]) -> EntryId {
    let new = NewEntry {
        payload,
        priority,
        waits,
    };
    QueuePorts::new(*j.coordination())
        .enqueue(&new, NOW)
        .unwrap()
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
fn listing_needs_only_queue_read() {
    struct Listing(Vec<QueueEntry>);

    impl QueueRead for Listing {
        fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
            Ok(self.0.clone())
        }

        fn queue_entry(&self, _: EntryId) -> Result<QueueEntry, StoreError> {
            unreachable!()
        }

        fn queue_entry_claim_generation(
            &self,
            _: EntryId,
        ) -> Result<Option<Generation>, StoreError> {
            unreachable!()
        }

        fn queue_entry_claim_lease(
            &self,
            _: EntryId,
        ) -> Result<Option<(String, Generation)>, StoreError> {
            unreachable!()
        }

        fn queue_entry_spawned(&self, _: EntryId) -> Result<bool, StoreError> {
            unreachable!()
        }
    }

    let row = |id, place| {
        QueueEntry::new(
            EntryId(id),
            Some(place),
            EntryState::Queued,
            0,
            vec![],
            id.to_string(),
            NOW.into(),
        )
    };
    let queue = Listing(vec![row(2, 1), row(1, 2)]);
    let wire = crate::server::dispatch::list_queue(&queue).unwrap();
    assert_eq!(
        wire.into_iter().map(QueueEntry::from).collect::<Vec<_>>(),
        queue.0
    );
}

#[test]
fn entries_are_queued_listed_latched_and_repinned_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let c = QueuePorts::new(*j.coordination());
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
        let c = QueuePorts::new(*j.coordination());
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
        let c = QueuePorts::new(*j.coordination());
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
        let c = QueuePorts::new(*j.coordination());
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
fn a_claim_whose_queue_grows_under_every_round_ends_contended_without_latching() {
    let served = super::Served::start();
    let client = served.client(crate::Scope::Worker);
    let peer = served.client(crate::Scope::Admin);
    let j = super::journal(&peer);
    let generation = client.dispatch_hold(7).unwrap();
    let a = enqueue(&j, "a", 0, &[]);
    let b = enqueue(&j, "b", 0, &[]);
    let mut rounds = 0;
    let mut judge = |candidate: &brokkr_store::ports::ClaimCandidate<'_>| {
        if candidate.id == b {
            rounds += 1;
            enqueue(&j, "more", -1, &[]);
        }
        if candidate.id == a {
            Judgement::Latch("drift".to_owned())
        } else {
            Judgement::Defer
        }
    };
    let err = client
        .claim_next(&ask("w", generation), &mut judge)
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Contended {
            operation: "claim_next",
            ..
        }
    ));
    assert_eq!(client.queue_entry(a).unwrap().latch, None);
    assert_eq!(rounds, 8);
    let invalid = crate::body::ClaimReq {
        ask: crate::body::AskReq::of(&ask("", generation)),
        judged: Vec::new(),
    };
    let op = crate::op::Op::Claim(crate::op::ClaimOp::ClaimNext);
    assert!(matches!(
        client.call::<_, crate::body::ClaimReply>(op, &invalid),
        Err(StoreError::Queue(QueueRefusal::BlankWorker))
    ));
    let failure = std::io::Error::new(
        std::io::ErrorKind::BrokenPipe,
        crate::HttpStoreError::ShippedLogWrite,
    );
    let reply = crate::server::dispatch::claim_reply(Err(failure.into()));
    assert!(matches!(
        reply,
        Err(StoreError::Io(error))
            if error.kind() == std::io::ErrorKind::BrokenPipe
                && matches!(
                    error
                        .get_ref()
                        .and_then(|source| source.downcast_ref::<crate::HttpStoreError>()),
                    Some(crate::HttpStoreError::ShippedLogWrite)
                )
    ));
}

#[test]
fn a_checked_claim_reaches_the_backend_through_two_servers() {
    let upstream = super::Served::start();
    let backend = upstream.client(crate::Scope::Admin);
    let server = crate::Server::new(backend, super::config()).unwrap();
    let proxy = super::Served::serving(server, (), std::path::PathBuf::new(), None);
    let client = proxy.client(crate::Scope::Admin);
    let j = super::journal(&client);
    let generation = client.dispatch_hold(7).unwrap();
    let entry = enqueue(&j, "work", 0, &[]);
    let ask = ask("worker", generation);

    let mut checks = Vec::new();
    let refusal = QueuePorts::new(&client)
        .claim_next_checked(
            &ask,
            &mut |_| Judgement::Latch("drift".into()),
            &mut |count| {
                checks.push(count);
                Err(QueueRefusal::UnknownEntry(EntryId(99)).into())
            },
        )
        .unwrap_err();
    assert_eq!(checks, [1]);
    assert!(matches!(
        refusal,
        StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(99)))
    ));
    assert_eq!(client.queue_entry(entry).unwrap().latch, None);

    let claimed = QueuePorts::new(&client)
        .claim_next(&ask, &mut |_| Judgement::Admit)
        .unwrap();
    assert!(matches!(claimed, ClaimOutcome::Claimed(claim) if claim.id == entry));
}

#[test]
fn a_chained_server_retries_when_its_upstream_offer_moves() {
    let local = super::Local::new();
    let j = super::journal(&local.ports);
    let generation = j.coordination().dispatch_hold(7).unwrap();
    let first = enqueue(&j, "original", 0, &[]);
    let path = local._dir.path().join("forge.db");
    let server = crate::Server::new(local.ports, super::config()).unwrap();
    let peer_path = path.clone();
    let upstream = super::Served::serving(
        server,
        local._dir,
        path,
        Some((
            1,
            Box::new(move |server, stream| {
                let peer = brokkr_store::ports::OwnedSqlitePorts::new(
                    brokkr_store::Store::open(&peer_path).unwrap(),
                );
                enqueue(&super::journal(&peer), "urgent", 1, &[]);
                server.connection(stream);
            }),
        )),
    );
    let backend = upstream.client(crate::Scope::Worker);
    let server = crate::Server::new(backend, super::config()).unwrap();
    let proxy = super::Served::serving(server, (), std::path::PathBuf::new(), None);
    let client = proxy.client(crate::Scope::Worker);

    let mut offered = Vec::new();
    let outcome = client
        .claim_next(&ask("worker", generation), &mut |candidate| {
            offered.push(candidate.id);
            Judgement::Admit
        })
        .unwrap();
    assert_eq!(offered, [EntryId(first.0 + 1)]);
    assert!(matches!(outcome, ClaimOutcome::Claimed(claim) if claim.payload == "urgent"));
    assert_eq!(client.queue_entry(first).unwrap().state, EntryState::Queued);
}

#[test]
fn a_claim_and_its_steps_run_under_each_generation_as_directly() {
    let steps = parity(|j: &Dyn<'_>| {
        let c = QueuePorts::new(*j.coordination());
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
        let c = QueuePorts::new(*j.coordination());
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
    parity(|j| {
        let c = QueuePorts::new(*j.coordination());
        let generation = c.dispatch_hold(7).unwrap();
        let admit = &mut |_: &brokkr_store::ports::ClaimCandidate<'_>| Judgement::Admit;
        let blank = c.claim_next(&ask(" ", generation), admit).unwrap_err();
        let superseded = c.claim_next(&ask("w", Generation(9)), admit).unwrap_err();
        let a = enqueue(j, "a", 0, &[]);
        enqueue(j, "b", 0, &[]);
        c.claim_next(&ask("w", generation), admit).unwrap();
        let in_flight = c.claim_next(&ask("w", generation), admit).unwrap_err();
        let unknown = c.queue_entry(EntryId(99)).unwrap_err();
        let new = NewEntry {
            payload: "c",
            priority: 0,
            waits: &[Wait {
                entry: EntryId(99),
                on: WaitOn::Completed,
            }],
        };
        let unknown_wait = c.enqueue(&new, NOW).unwrap_err();
        for (error, expected) in [
            (blank, QueueRefusal::BlankWorker),
            (superseded, QueueRefusal::Superseded(Generation(9))),
            (in_flight, QueueRefusal::InFlight(a)),
            (unknown, QueueRefusal::UnknownEntry(EntryId(99))),
            (unknown_wait, QueueRefusal::UnknownWait(EntryId(99))),
        ] {
            let StoreError::Queue(refused) = error else {
                panic!("expected {expected:?}, got {error:?}");
            };
            assert_eq!(refused, expected);
        }
        let clock = j.coordination().active_cooldowns("not a time").unwrap_err();
        assert!(matches!(clock, StoreError::Clock { now } if now == "not a time"));
    });
}

#[test]
fn a_repin_refusal_carries_the_replacement_latch() {
    parity(|j| {
        let c = QueuePorts::new(*j.coordination());
        let entry = enqueue(j, "a", 0, &[]);
        let queued = c.queue_entry(entry).unwrap().seen();
        c.queue_latch(entry, "original finding", queued, by())
            .unwrap();
        let original = c.queue_entry(entry).unwrap().seen();
        c.queue_latch(entry, "a peer's finding", original, by())
            .unwrap();
        let standing = c.queue_entry(entry).unwrap().latch;
        let err = c.queue_repin(entry, "b", original, by()).unwrap_err();
        let StoreError::Queue(refusal) = err else {
            panic!("expected LatchMoved, got {err:?}");
        };
        assert_eq!(refusal, QueueRefusal::LatchMoved { entry, standing });
        refusal
    });
}

#[test]
fn http_queues_keep_the_original_realm_and_take_turns_after_a_repin() {
    let (listed, pinned, claimed) = parity(|journal: &Dyn<'_>| {
        let c = journal.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        let alpha = r#"{"map":{"ambient":{"realm":"alpha"}}}"#;
        let beta = r#"{"map":{"named":{"realm":"beta"}}}"#;
        let first = enqueue(journal, alpha, 10, &[]);
        enqueue(journal, alpha, 5, &[]);
        enqueue(journal, beta, 0, &[]);
        let seen = c.queue_entry(first).unwrap().seen();
        c.queue_repin(first, beta, seen, by()).unwrap();
        let listed = c.list_queue().unwrap();
        let pinned = c.queue_entry(first).unwrap();
        let claimed = ["one", "two"].map(|worker| {
            let outcome = c
                .claim_next(&ask(worker, generation), &mut |_| Judgement::Admit)
                .unwrap();
            let ClaimOutcome::Claimed(claim) = outcome else {
                panic!("{outcome:?}")
            };
            c.queue_reclaim_port(claim.id, worker, generation, "retry")
                .unwrap();
            claim.id
        });
        (listed, pinned, claimed)
    });
    assert_eq!(pinned.realm.as_deref(), Some("alpha"));
    assert_eq!(listed[0], pinned);
    let places = listed
        .iter()
        .map(|e| (e.realm.as_deref(), e.position))
        .collect::<Vec<_>>();
    assert_eq!(
        places,
        [
            (Some("alpha"), Some(1)),
            (Some("beta"), Some(1)),
            (Some("alpha"), Some(2))
        ]
    );
    assert_eq!(claimed, [EntryId(1), EntryId(3)]);
}

#[test]
fn an_invalid_queue_realm_is_a_typed_refusal_over_http() {
    over_http(|journal: &Dyn<'_>| {
        let entry = NewEntry {
            payload: r#"{"map":{"named":{"realm":"bad realm"}}}"#,
            priority: 1,
            waits: &[],
        };
        let err = journal.coordination().enqueue(&entry, NOW).unwrap_err();
        assert!(
            matches!(err, StoreError::Queue(QueueRefusal::InvalidRealmName(ref name)) if name == "bad realm"),
            "{err:?}"
        );
    });
}

#[test]
fn empty_checked_claim_runs_check_with_zero_and_returns_empty() {
    over_http(|journal: &Dyn<'_>| {
        let c = journal.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        let mut seen = Vec::new();
        let outcome = c
            .claim_next_checked(
                &ask("w", generation),
                &mut |_| panic!("judge must not run on empty queue"),
                &mut |count| {
                    seen.push(count);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(outcome, ClaimOutcome::Empty);
        assert_eq!(seen, [0]);
    });
}

fn compete(first: &dyn CoordinationStore, second: impl CoordinationStore + Send) {
    let queue = QueuePorts::new(first);
    let generation = queue.dispatch_hold(7).unwrap();
    let entry = queue
        .enqueue(
            &NewEntry {
                payload: "work",
                priority: 0,
                waits: &[],
            },
            NOW,
        )
        .unwrap();
    let before = queue.list_queue().unwrap();
    let mut checks = Vec::new();
    let refused = queue.claim_next_checked(
        &ask("first", generation),
        &mut |_| Judgement::Admit,
        &mut |count| {
            checks.push(count);
            Err(QueueRefusal::Superseded(generation).into())
        },
    );
    assert!(
        matches!(refused, Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == generation)
    );
    assert_eq!(checks, [1]);
    assert_eq!(queue.list_queue().unwrap(), before);
    assert_eq!(queue.queue_entry_claim_lease(entry).unwrap(), None);

    // A checked HTTP claim can lose its offer between screening and commit.
    let ready = Barrier::new(2);
    let claim = |claims: &dyn QueueClaims, worker| {
        ready.wait();
        claims.claim_next_checked(
            &ask(worker, generation),
            &mut |_| Judgement::Admit,
            &mut |_| Ok(()),
        )
    };
    let (a, b) = thread::scope(|scope| {
        let peer = scope.spawn(move || claim(&QueuePorts::new(&second), "second"));
        let local = claim(&queue, "first");
        (local, peer.join().unwrap())
    });
    let (winner, worker, loser, refusal) = match (a, b) {
        (Ok(ClaimOutcome::Claimed(winner)), Err(err)) => (winner, "first", "second", err),
        (Err(err), Ok(ClaimOutcome::Claimed(winner))) => (winner, "second", "first", err),
        pair => panic!("expected one claim and one refusal, got {pair:?}"),
    };
    assert!(
        matches!(refusal, StoreError::Queue(QueueRefusal::InFlight(id)) if id == entry)
            || crate::wire::PortRefusal::OfferMoved.matches(&refusal),
        "{refusal:?}"
    );
    assert_eq!(
        (winner.id, winner.worker.as_str(), winner.generation),
        (entry, worker, generation)
    );
    assert!(queue
        .claim_lease_stands(entry, &winner.worker, generation)
        .unwrap());
    let assert_superseded = |worker: &str| {
        assert!(!queue.claim_lease_stands(entry, worker, generation).unwrap());
        let stale = queue.queue_reclaim_port(entry, worker, generation, "stale");
        assert!(
            matches!(stale, Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == generation)
        );
        assert_eq!(
            queue.queue_entry(entry).unwrap().state,
            EntryState::Launching
        );
    };
    assert_superseded(loser);
    let successor = queue.dispatch_hold(8).unwrap();
    assert!(successor.0 > generation.0);
    assert_superseded(&winner.worker);
}

#[test]
fn competing_checked_claims_have_one_winner_across_ports() {
    let dir = tempfile::tempdir().unwrap();
    let open = |name| Store::open(&dir.path().join(name)).unwrap();
    let owned = OwnedSqlitePorts::new(open("owned"));
    compete(&owned, OwnedSqlitePorts::new(open("owned")));

    let borrowed = open("borrowed");
    compete(
        &SqlitePorts::new(&borrowed),
        OwnedSqlitePorts::new(open("borrowed")),
    );

    let boxed = || Box::new(OwnedSqlitePorts::new(open("boxed")));
    let journal = DynJournal::new(boxed(), boxed(), boxed()).unwrap();
    compete(journal.coordination(), boxed());

    let served = super::Served::start();
    let client = || served.client(crate::Scope::Admin);
    compete(&client(), client());
}
