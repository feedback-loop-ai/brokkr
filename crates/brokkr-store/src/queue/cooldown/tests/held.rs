//! Queue storage version 7 (decision 0106 ruling 2, slice 0106b1): a
//! cool-down row carries its kind. A version 6 journal migrates with every
//! row kept as an ordinary wait, a held wait's row takes its kind from its
//! own event, and the table's checks refuse a kind without its maximum.

use super::*;

/// The kind columns of every row, in seq order.
fn kinds(conn: &Connection) -> Vec<(Option<i64>, Option<i64>)> {
    conn.prepare("SELECT held, max_seconds FROM provider_cooldowns ORDER BY seq")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A terminal event on `run` whose one `waits` entry for site `a` is held
/// past a two-hour maximum, written with its row.
fn append_held(store: &mut Store, run: &str, until: OffsetDateTime) {
    let wait = json!({
        "site": "a", "provider": "codex", "route": "first", "words": "usage limit",
        "retry_after_seconds": 9000, "seconds": 9000,
        "until": until.format(&Rfc3339).unwrap(), "rounds": 1,
        "held": true, "max_seconds": 7200
    });
    let mut row = row("a", "codex", "first", until);
    row.retry_after_seconds = Some(9000);
    row.held = Some(brokkr_core::Held { max_seconds: 7200 });
    store
        .append_with_cooldowns(
            crate::CooldownAppend {
                run_id: run,
                fenced: None,
                event_type: EventType::EffectFailed,
                payload: json!({"effect_id": "effect", "error": "usage limit", "waits": [wait]}),
                causation_id: None,
                attempt_id: None,
            },
            &[row],
        )
        .unwrap();
}

/// A version 6 journal — its cool-down table without the two kind columns,
/// holding one row — is not intact to this binary, migrates at its next
/// writable open, and reads its row back unchanged as an ordinary wait.
#[test]
fn a_version_6_queue_migrates_to_version_7_and_keeps_its_cool_downs_ordinary() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    append(&mut store, "run-a", &[row("a", "claude", "first", at(60))]).unwrap();
    let held = store.cooldowns_in_force(at(0)).unwrap();
    // Version 6's table: `held` first, because its CHECK names
    // `max_seconds`.
    store
        .conn
        .execute_batch(
            "ALTER TABLE provider_cooldowns DROP COLUMN held;
             ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
             DROP TABLE probe_holds;
             UPDATE meta SET value = '6' WHERE key = 'queue_schema';",
        )
        .unwrap();
    assert_eq!(
        crate::queue::queue_schema(&store.conn).unwrap(),
        Some(crate::queue::storage::QUEUE_SCHEMA_V6)
    );
    assert!(!crate::queue::queue_intact(&store.conn).unwrap());
    drop(store);

    let mut store = crate::queue::tests::opened_whole(&dir.path().join("forge.db"));
    assert_eq!(crate::queue::queue_schema(&store.conn).unwrap(), Some(9));
    assert_eq!(store.cooldowns_in_force(at(0)).unwrap(), held);
    assert_eq!(kinds(&store.conn), vec![(None, None)]);
    // And the migrated table takes a held row.
    planted(&store, "run-b");
    request(&mut store, "run-b");
    append_held(&mut store, "run-b", at(9000));
    assert_eq!(
        kinds(&store.conn),
        vec![(None, None), (Some(1), Some(7200))]
    );
    // And version 7's probe holds' table, empty, taking a hold once the
    // migrated row has ended.
    store
        .hold_probe(&probe_hold("run-b", at(90)), at(60))
        .unwrap();
}

/// A probe hold on claude/first for `run`'s probe attempt `a-1` whose
/// probe's deadline is `deadline`.
fn probe_hold(run: &str, deadline: OffsetDateTime) -> crate::ProbeHold<'_> {
    crate::ProbeHold {
        run_id: run,
        effect_id: "effect",
        attempt_id: "a-1",
        site: "",
        rounds: 1,
        provider: "claude",
        route: "first",
        deadline,
    }
}

/// A probe hold is read by the in-force read, the pass's and the claim's
/// one statement, until it is ended, and only then (fix rounds 0106b1r4,
/// F1, and 0106b1r12, S1): its stored end, the first whole second strictly
/// after the end it was given (fix round 0106b1r6, D1), is a readout, so
/// at it and a year past it the hold stands, with words naming the probing
/// run and the evidence that ends it. Once ended it holds nothing; it ends
/// once, and a version 6 queue takes none.
#[test]
fn a_probe_hold_is_in_force_until_it_ends_whatever_the_time() {
    let (_dir, mut store, first) = held_run_a();
    let read = store.cooldowns_in_force(at(10)).unwrap();
    assert_eq!(
        read,
        [Cooldown {
            site: String::new(),
            provider: "claude".into(),
            route: "first".into(),
            until_at: at(31),
            reason: "a cool-down probe of run run-a (attempt a-1) holds the route until it \
                     answers, its renewed cool-down commits, or its process tree is settled"
                .into(),
            retry_after_seconds: None,
            rounds: 0,
            recorded_at: at(0),
            probe: true,
        }]
    );
    let year = 365 * 24 * 3600;
    for now in [at(30), at(31), at(31 + year)] {
        assert_eq!(store.cooldowns_in_force(now).unwrap(), read, "at {now}");
    }
    // The aggregate an admitted run's wait, retry and probe admission read
    // is the same reading: the hold, whatever the time (fix round
    // 0106b1r13, H1).
    for now in [at(10), at(31 + year)] {
        assert_eq!(
            store.cooldown("claude", "first", now).unwrap(),
            Some(CooldownAggregate::Held {
                probe: RowEnd {
                    until: at(31),
                    reason: read[0].reason.clone(),
                },
                ordinary: None,
            }),
            "at {now}"
        );
    }
    assert_eq!(store.cooldown("codex", "first", at(10)).unwrap(), None);
    // A second hold, on another route, for no hold is written beside a
    // standing one (fix round 0106b1r13, H2).
    let mut other = probe_hold("run-a", at(60));
    (other.attempt_id, other.route) = ("a-2", "second");
    let second = store.hold_probe(&other, at(0)).unwrap();
    store.end_probe_hold(Some(second.hold()), at(5)).unwrap();
    store.end_probe_hold(Some(second.hold()), at(6)).unwrap();
    store.end_probe_hold(None, at(6)).unwrap();
    assert_eq!(store.cooldowns_in_force(at(10)).unwrap(), read);
    store.end_probe_hold(Some(first.hold()), at(7)).unwrap();
    assert_eq!(store.cooldowns_in_force(at(10)).unwrap(), []);
    let ended: Vec<i64> = store
        .conn
        .prepare("SELECT ended_at FROM probe_holds ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ended, [at(7).unix_timestamp(), at(5).unix_timestamp()]);
    // A hold left standing is joined by no older queue's in-force read.
    let mut third = probe_hold("run-a", at(60));
    third.attempt_id = "a-3";
    store.hold_probe(&third, at(0)).unwrap();
    assert_eq!(store.cooldowns_in_force(at(10)).unwrap().len(), 1);
    store
        .conn
        .execute_batch(
            "ALTER TABLE provider_cooldowns DROP COLUMN held;
             ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
             UPDATE meta SET value = '6' WHERE key = 'queue_schema';",
        )
        .unwrap();
    assert_eq!(store.cooldowns_in_force(at(10)).unwrap(), []);
}

/// Fix round 0106b1r13, H1: the aggregate a wait reads joins a cool-down
/// row and a standing hold on its route as the gates do. While the later
/// ordinary row stands, the joined view names it as the source of its end
/// and words, and the hold as the probe's, with the hold's own deadline and
/// words, never the row's (fix round 0106b1r15, L1); once the row expires
/// the hold alone holds it, at its readout and a day past it; once the
/// hold ends, nothing does. Removal control: keep the latest row's end and
/// words under the probe flag, as r14's fold did, and the hold reads the
/// ordinary row's sixty seconds and words as its own.
#[test]
fn the_aggregate_joins_a_row_and_a_standing_hold_as_the_gates_do() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    // The hold first: none is written over a row in force (H2). A terminal
    // still lands its row over a standing hold.
    let hold = store
        .hold_probe(&probe_hold("run-b", at(30)), at(0))
        .unwrap();
    append(&mut store, "run-a", &[row("a", "claude", "first", at(60))]).unwrap();
    let held = |now| store.cooldown("claude", "first", now).unwrap();
    let words = store.cooldowns_in_force(at(60)).unwrap()[0].reason.clone();
    assert_ne!(words, "rate_limit: slow down");
    let probe = RowEnd {
        until: at(31),
        reason: words,
    };
    let ordinary = RowEnd {
        until: at(60),
        reason: "rate_limit: slow down".into(),
    };
    let joined = CooldownAggregate::Held {
        probe: probe.clone(),
        ordinary: Some(ordinary.clone()),
    };
    assert_eq!(held(at(10)), Some(joined));
    for now in [at(60), at(60 + 24 * 3600)] {
        let hold_only = CooldownAggregate::Held {
            probe: probe.clone(),
            ordinary: None,
        };
        assert_eq!(held(now), Some(hold_only), "at {now}");
    }
    store.end_probe_hold(Some(hold.hold()), at(61)).unwrap();
    assert_eq!(store.cooldown("claude", "first", at(61)).unwrap(), None);
    let alone = store.cooldown("claude", "first", at(10)).unwrap();
    assert_eq!(alone, Some(CooldownAggregate::Ordinary(ordinary)));
}

/// Fix round 0106b1r15, L1: the one fold joins a route's rows in whatever
/// order its caller hands them. An ordinary row joined after a hold is
/// named as the ordinary row's, never the probe's, and a later, shorter
/// one shortens neither end. Removal control: let the ordinary row replace
/// the probe's end and words, and the hold reads "the row" at sixty
/// seconds.
#[test]
fn a_row_joined_after_a_hold_keeps_each_end_with_its_own_row() {
    let read = |probe: bool, until: OffsetDateTime, reason: &str| Cooldown {
        site: String::new(),
        provider: "claude".into(),
        route: "first".into(),
        until_at: until,
        reason: reason.into(),
        retry_after_seconds: None,
        rounds: 1,
        recorded_at: at(0),
        probe,
    };
    let hold = CooldownAggregate::joined(None, &read(true, at(31), "the hold"));
    let joined = CooldownAggregate::joined(Some(hold), &read(false, at(60), "the row"));
    let ending = |until, reason: &str| RowEnd {
        until,
        reason: reason.into(),
    };
    let both = CooldownAggregate::Held {
        probe: ending(at(31), "the hold"),
        ordinary: Some(ending(at(60), "the row")),
    };
    assert_eq!(joined, both);
    let shorter = CooldownAggregate::joined(Some(joined), &read(false, at(40), "shorter"));
    assert_eq!(shorter, both);
    // A later ordinary row takes the ordinary end over the one kept.
    let later = CooldownAggregate::joined(Some(shorter), &read(false, at(70), "later"));
    let moved = CooldownAggregate::Held {
        probe: ending(at(31), "the hold"),
        ordinary: Some(ending(at(70), "later")),
    };
    assert_eq!(later, moved);
}

/// Fix round 0106b1r13, H2: no second hold is written while one stands, or
/// while a cool-down is in force, on its route. Another run's hold, and an
/// earlier attempt's of the same run, refuse a hold by name and write
/// nothing; a hold on another route is written beside it; once the
/// standing hold ends, or the row expires, the route takes one.
#[test]
fn no_second_hold_is_written_while_a_hold_or_a_row_holds_the_route() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    let first = store
        .hold_probe(&probe_hold("run-a", at(30)), at(0))
        .unwrap();
    let mut later = probe_hold("run-a", at(30));
    later.attempt_id = "a-2";
    for hold in [probe_hold("run-b", at(30)), later] {
        let refused = store.hold_probe(&hold, at(10)).unwrap_err();
        let StoreError::Queue(QueueRefusal::ProbeHoldContended(contended)) = &refused else {
            panic!("a contended hold was not refused by name: {refused:?}");
        };
        assert_eq!(contended.run_id, hold.run_id);
        assert_eq!(
            refused.to_string(),
            format!(
                "the journal's probe holds took no hold for run '{}' on claude/first: another \
                 probe's hold or a cool-down already holds the route, so no probe runs on it \
                 and nothing was written",
                hold.run_id
            )
        );
    }
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
    let mut beside = probe_hold("run-b", at(30));
    (beside.attempt_id, beside.route) = ("b-1", "second");
    store.hold_probe(&beside, at(10)).unwrap();
    store.end_probe_hold(Some(first.hold()), at(11)).unwrap();
    let mut next = probe_hold("run-b", at(30));
    next.attempt_id = "b-2";
    store.hold_probe(&next, at(12)).unwrap();
    assert_eq!(unended_holds(&store.conn), ["run-b", "run-b"]);
    // A row in force holds the route as a hold does, until it expires.
    append(&mut store, "run-a", &[row("a", "codex", "first", at(60))]).unwrap();
    let mut cooled = probe_hold("run-a", at(90));
    (cooled.attempt_id, cooled.provider) = ("a-3", "codex");
    let refused = store.hold_probe(&cooled, at(59)).unwrap_err();
    assert!(
        matches!(
            refused,
            StoreError::Queue(QueueRefusal::ProbeHoldContended(_))
        ),
        "{refused:?}"
    );
    store.hold_probe(&cooled, at(60)).unwrap();
    assert_eq!(unended_holds(&store.conn), ["run-b", "run-b", "run-a"]);
}

fn retry_start() -> crate::CooldownAppend<'static> {
    crate::CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "effect", "attempt_id": "retry"}),
        causation_id: None,
        attempt_id: Some("retry".into()),
    }
}

#[test]
fn a_start_on_a_version_three_queue_lands_without_checking_routes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    store
        .conn
        .execute_batch(
            "DROP TABLE probe_holds;
             DROP TABLE provider_cooldowns;
             UPDATE meta SET value = '3' WHERE key = 'queue_schema';",
        )
        .unwrap();

    let landed = store
        .append_clear(retry_start(), &[("claude", "first")], at(10))
        .unwrap();
    assert_eq!(landed.envelope.event_type, EventType::EffectStarted);
    let events = store.load("run-a").unwrap();
    let start = events.last().expect("the journal includes the start");
    assert_eq!(start.event_hash, landed.envelope.event_hash);
}

/// Fix round 0106b1r14, R1: a retry's start is journaled only where none of
/// its routes stands, read in the start's own transaction. A hold on any of
/// them refuses it by name and writes nothing; once the hold ends, the
/// start lands. Removal control: admit every append in `append_once`, and
/// the held start is written.
#[test]
fn a_start_over_a_held_route_refuses_by_name_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    let hold = store
        .hold_probe(&probe_hold("run-b", at(30)), at(0))
        .unwrap();
    let routes = [("codex", "second"), ("claude", "first")];
    let before = store.load("run-a").unwrap().len();
    let refused = store
        .append_clear(retry_start(), &routes, at(10))
        .unwrap_err();
    let StoreError::Queue(QueueRefusal::StartHeld(held)) = &refused else {
        panic!("a held start was not refused by name: {refused:?}");
    };
    assert_eq!(
        (held.provider.as_str(), held.route.as_str()),
        ("claude", "first")
    );
    assert_eq!(
        refused.to_string(),
        "the journal's cool-downs hold claude/first as run 'run-a''s retry would start, so the \
         retry does not start, its run waits on the route again, and nothing was written"
    );
    assert_eq!(store.load("run-a").unwrap().len(), before);
    store.end_probe_hold(Some(hold.hold()), at(11)).unwrap();
    let landed = store.append_clear(retry_start(), &routes, at(12)).unwrap();
    assert_eq!(landed.envelope.event_type, EventType::EffectStarted);
    assert_eq!(store.load("run-a").unwrap().len(), before + 1);
}

/// Ignore, by trigger, every end of a probe hold the journal of `store`
/// would write.
fn ends_ignored(store: &Store) {
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER ignored BEFORE UPDATE OF ended_at ON probe_holds
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
}

/// Fix round 0106b1r13, M2: the end of a named hold the table takes
/// without writing it (a trigger that ignores the update) refuses by name
/// and the hold stands. Ending an absent hold, or one already ended, stays
/// a success: the end is idempotent.
#[test]
fn an_end_the_table_does_not_write_refuses_and_the_hold_stands() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let ended = store
        .hold_probe(&probe_hold("run-a", at(30)), at(0))
        .unwrap();
    store.end_probe_hold(Some(ended.hold()), at(1)).unwrap();
    let mut other = probe_hold("run-a", at(30));
    other.attempt_id = "a-2";
    let standing = store.hold_probe(&other, at(2)).unwrap();
    ends_ignored(&store);
    store.end_probe_hold(Some(ended.hold()), at(3)).unwrap();
    store.end_probe_hold(None, at(3)).unwrap();
    let refused = store
        .end_probe_hold(Some(standing.hold()), at(3))
        .unwrap_err();
    let StoreError::Queue(QueueRefusal::ProbeHoldUnended(unended)) = &refused else {
        panic!("an unended hold was not refused by name: {refused:?}");
    };
    assert_eq!(
        **unended,
        crate::queue::UnsettledHold {
            run_id: "run-a".into(),
            attempt_id: "a-2".into(),
        }
    );
    assert_eq!(
        refused.to_string(),
        "the journal's probe holds kept run 'run-a''s hold for attempt 'a-2' standing through \
         its end, so its route stays held and nothing of that end was written"
    );
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
}

/// Fix round 0106b1r13, M2: a renewed round whose hold's end the table
/// does not write refuses whole: its row is not written either, and the
/// hold stands.
#[test]
fn a_round_whose_hold_end_is_not_written_refuses_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, event) = waited_journal(dir.path());
    let hold = (store.hold_probe(&probe_hold("run-a", at(90)), at(60))).unwrap();
    ends_ignored(&store);
    let mut round = next_round("run-a", event.seq, "a", at(120), 2);
    round.ends = Some(hold.hold());
    let refused = store.append_cooldown_round(round).unwrap_err();
    assert!(
        matches!(
            refused,
            StoreError::Queue(QueueRefusal::ProbeHoldUnended(_))
        ),
        "{refused:?}"
    );
    assert_eq!(
        store
            .cooldown_rounds("run-a", event.seq, "a")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
}

/// Fix round 0106b1r12, S2: a settlement ends every hold of the run that
/// names an attempt it proved, and no other: not another attempt's, nor
/// the same attempt's of another run. A queue this binary does not write
/// holds no hold, so a settlement there ends nothing and refuses nothing.
#[test]
fn a_settlement_ends_the_holds_of_the_attempts_it_proves_and_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    // Each on its own route, for no hold is written beside a standing one.
    let holds = [
        ("run-a", "a-1", "first", 1),
        ("run-a", "a-2", "second", 1),
        ("run-b", "a-1", "third", 2),
    ];
    for (run, attempt, route, rounds) in holds {
        let mut hold = probe_hold(run, at(30));
        (hold.attempt_id, hold.route, hold.rounds) = (attempt, route, rounds);
        store.hold_probe(&hold, at(0)).unwrap();
    }
    store
        .settle_probe_holds("run-a", &["a-1".into(), "a-9".into()], at(5))
        .unwrap();
    let in_force = store.cooldowns_in_force(at(10)).unwrap();
    let reasons: Vec<String> = in_force.into_iter().map(|hold| hold.reason).collect();
    let words = |run: &str, attempt: &str| {
        format!(
            "a cool-down probe of run {run} (attempt {attempt}) holds the route until it \
             answers, its renewed cool-down commits, or its process tree is settled"
        )
    };
    assert_eq!(reasons, [words("run-a", "a-2"), words("run-b", "a-1")]);
    store
        .conn
        .execute("UPDATE meta SET value = '6' WHERE key = 'queue_schema'", [])
        .unwrap();
    store
        .settle_probe_holds("run-a", &["a-2".into()], at(6))
        .unwrap();
    assert_eq!(unended_holds(&store.conn), ["run-a", "run-b"]);
}

/// The return of fix round 0106b1r12: a settlement's end the table takes
/// without writing it (a trigger that ignores the update) leaves the
/// settled attempt's hold standing, so the settlement refuses by name and
/// writes none of its ends, even one the table did take; it never reports
/// a hold ended that still stands.
#[test]
fn a_settlement_the_table_does_not_write_refuses_and_ends_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    for (attempt, route) in [("a-1", "first"), ("a-2", "second")] {
        let mut hold = probe_hold("run-a", at(30));
        (hold.attempt_id, hold.route) = (attempt, route);
        store.hold_probe(&hold, at(0)).unwrap();
    }
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER ignored BEFORE UPDATE OF ended_at ON probe_holds
             WHEN OLD.attempt_id = 'a-2'
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
    let refused = store
        .settle_probe_holds("run-a", &["a-1".into(), "a-2".into()], at(5))
        .unwrap_err();
    let StoreError::Queue(QueueRefusal::ProbeHoldUnsettled(unsettled)) = &refused else {
        panic!("an unsettled hold was not refused by name: {refused:?}");
    };
    assert_eq!(
        **unsettled,
        crate::queue::UnsettledHold {
            run_id: "run-a".into(),
            attempt_id: "a-2".into(),
        }
    );
    assert_eq!(
        refused.to_string(),
        "the journal's probe holds kept run 'run-a''s hold for attempt 'a-2' standing through \
         its settlement, so its route stays held and none of the settlement's ends was written"
    );
    assert_eq!(unended_holds(&store.conn), ["run-a", "run-a"]);
}

/// Fix round 0106b1r9, E3: a hold is only ever the evidence of its write.
/// A queue this binary does not write, an older version's or a newer
/// binary's, takes no hold, and refuses by name rather than reporting a
/// probe free to run with none; nothing is written.
#[test]
fn a_hold_on_a_queue_this_binary_does_not_write_refuses_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    for version in ["6", "10"] {
        store
            .conn
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'queue_schema'",
                [version],
            )
            .unwrap();
        let refused = store
            .hold_probe(&probe_hold("run-a", at(90)), at(0))
            .unwrap_err();
        let StoreError::Queue(QueueRefusal::ProbeHoldUnstorable(unstored)) = &refused else {
            panic!("an unstorable hold was not refused by name: {refused:?}");
        };
        assert_eq!(unstored.run_id, "run-a", "{version}");
        assert_eq!(
            refused.to_string(),
            "the journal's queue storage is not one this binary writes, so it takes no probe \
             hold for run 'run-a' on claude/first, no probe runs on it, and nothing was written"
        );
    }
    assert_eq!(unended_holds(&store.conn), Vec::<String>::new());
}

/// Fix round 0106b1r9, E3: a queue this binary does not write takes no
/// row. A terminal carrying a live held row refuses by name and writes no
/// event, so nothing is recorded as held that the store did not write; an
/// ordinary wait's event alone lands there, its `waits` the attempt's
/// record (decision 0103 ruling 2(a)).
#[test]
fn a_held_row_on_a_queue_this_binary_does_not_write_refuses_its_event() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    store
        .conn
        .execute(
            "UPDATE meta SET value = '10' WHERE key = 'queue_schema'",
            [],
        )
        .unwrap();
    let before = store.load("run-a").unwrap().len();
    let mut held = row("a", "claude", "first", at(60));
    held.held = Some(brokkr_core::Held { max_seconds: 30 });
    let refused = append(&mut store, "run-a", &[held]).unwrap_err();
    let StoreError::Queue(QueueRefusal::CooldownRowUnwritten(unwritten)) = &refused else {
        panic!("a held row with no table was not refused by name: {refused:?}");
    };
    assert_eq!((unwritten.site.as_str(), unwritten.rounds), ("a", 1));
    assert_eq!(store.load("run-a").unwrap().len(), before);
    let ordinary = landed(&mut store, "run-a", &[row("a", "claude", "first", at(60))]).unwrap();
    assert_eq!(store.load("run-a").unwrap().len(), before + 1);
    // Its row is not written, and the store's evidence says so (fix round
    // 0106b1r10, H4).
    assert_eq!(ordinary.held_rows, 0);
}

/// Fix round 0106b1r10, H4 (E3): a terminal's append returns the store's
/// own evidence of the held rows it wrote, never the rows it was asked
/// for. A live held row is written and counted; one whose end passed
/// before the event's stamp is history, neither written nor counted; an
/// ordinary row is written and counts as no held one.
#[test]
fn a_terminal_reports_only_the_held_rows_the_store_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let held = |until| {
        let mut held = row("a", "claude", "first", until);
        held.held = Some(brokkr_core::Held { max_seconds: 30 });
        held.retry_after_seconds = Some(90);
        held
    };
    let mut landed_held = |rows: &[Cooling]| landed(&mut store, "run-a", rows).unwrap().held_rows;
    assert_eq!(landed_held(&[held(at(60))]), 1);
    // `at(0)` is an hour after the stamp; this end is an hour before it.
    assert_eq!(landed_held(&[held(at(-7200))]), 0);
    assert_eq!(landed_held(&[row("a", "claude", "first", at(60))]), 0);
    assert_eq!(kinds(&store.conn), vec![(Some(1), Some(30)), (None, None)]);
}

/// A held wait's row carries `held` and `max_seconds` as its writer derived
/// them from its event's entry for its site, and an ordinary wait's row
/// carries neither: the store parses no payload for the kind (fix round
/// 0106b1r3).
#[test]
fn a_held_waits_row_carries_the_kind_its_writer_derived() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    append_held(&mut store, "run-a", at(9000));
    append(&mut store, "run-a", &[row("a", "claude", "first", at(60))]).unwrap();
    assert_eq!(
        kinds(&store.conn),
        vec![(Some(1), Some(7200)), (None, None)]
    );
}

/// A terminal's row the table takes without writing (a trigger that
/// ignores the insert) refuses the whole append by name, and the event
/// that records the wait rolls back with it (fix round 0106b1r6, D3).
#[test]
fn a_terminals_row_the_table_does_not_write_refuses_and_writes_no_event() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let before = store.load("run-a").unwrap().len();
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER ignored BEFORE INSERT ON provider_cooldowns
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
    let refused = append(&mut store, "run-a", &[row("a", "claude", "first", at(60))]).unwrap_err();
    let StoreError::Queue(QueueRefusal::CooldownRowUnwritten(unwritten)) = &refused else {
        panic!("an unwritten row was not refused by name: {refused:?}");
    };
    let seq = u64::try_from(before + 1).unwrap();
    assert_eq!(
        **unwritten,
        crate::queue::UnwrittenRow {
            run_id: "run-a".into(),
            event_seq: seq,
            site: "a".into(),
            rounds: 1,
        }
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "the journal's provider cool-downs wrote no row for run 'run-a' event {seq} site 'a' \
             round 1, so the event that records its wait was not written either"
        )
    );
    assert_eq!(store.load("run-a").unwrap().len(), before);
}

/// A probe's held round is written with its kind beside an ordinary round,
/// and read back by round (decision 0106 ruling 2, fix round 0106b1r2); a
/// version 6 queue has no kind columns and a version 3 one no table, and
/// each holds no held round.
#[test]
fn a_probes_held_round_is_read_back_by_its_round_and_an_older_queue_holds_none() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, event) = waited_journal(dir.path());
    let held = brokkr_core::Held { max_seconds: 30 };
    let round = next_round("run-a", event.seq, "a", at(120), 2);
    assert_eq!(
        store.append_held_round(round, held).unwrap(),
        RoundAppend::Written
    );
    let round = next_round("run-a", event.seq, "a", at(180), 3);
    assert_eq!(
        store.append_cooldown_round(round).unwrap(),
        RoundAppend::Written
    );
    let read = |store: &Store| store.cooldown_held_rounds("run-a", event.seq, "a").unwrap();
    assert_eq!(read(&store).into_iter().collect::<Vec<_>>(), [(2, held)]);
    assert_eq!(
        kinds(&store.conn),
        vec![(None, None), (Some(1), Some(30)), (None, None)]
    );
    for downgrade in [
        "ALTER TABLE provider_cooldowns DROP COLUMN held;
         ALTER TABLE provider_cooldowns DROP COLUMN max_seconds;
         UPDATE meta SET value = '6' WHERE key = 'queue_schema';",
        "UPDATE meta SET value = '3' WHERE key = 'queue_schema';",
    ] {
        store.conn.execute_batch(downgrade).unwrap();
        assert!(read(&store).is_empty(), "{downgrade}");
    }
}

/// The kind's checks refuse, by name, a held row without its maximum, a
/// maximum without `held`, a `held` that is not 1, and a maximum below one.
#[test]
fn the_kind_checks_refuse_a_kind_without_its_maximum() {
    let dir = tempfile::tempdir().unwrap();
    let store = journal(dir.path());
    for (case, held, max, broken) in [
        (
            "held without a maximum",
            Some(1),
            None,
            "held_names_its_maximum",
        ),
        (
            "a maximum without held",
            None,
            Some(7200),
            "held_names_its_maximum",
        ),
        (
            "held is not 1",
            Some(2),
            Some(7200),
            "held_names_its_maximum",
        ),
        ("a zero maximum", Some(1), Some(0), "max_positive"),
    ] {
        let error = store
            .conn
            .execute(
                "INSERT INTO provider_cooldowns
                    (run_id, event_seq, site, provider, route, until_at, reason,
                     retry_after_seconds, rounds, recorded_at, held, max_seconds)
                 VALUES ('run-a', 1, '', 'codex', 'first', ?1, 'w', 9000, 1, 0, ?2, ?3)",
                params![at(60).unix_timestamp(), held, max],
            )
            .expect_err(case);
        assert!(error.to_string().contains(broken), "{case}: {error}");
    }
}

/// A probe round the table takes without writing its row (a trigger that
/// ignores the insert) refuses by name, and its transaction ends no hold:
/// the hold stands and the round is not read back (fix round 0106b1r5,
/// H3).
#[test]
fn a_round_the_table_does_not_write_refuses_and_leaves_its_hold_standing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, event) = waited_journal(dir.path());
    // The probe holds once the attempt's row has ended (H2).
    let hold = (store.hold_probe(&probe_hold("run-a", at(90)), at(60))).unwrap();
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER ignored BEFORE INSERT ON provider_cooldowns
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
    let mut round = next_round("run-a", event.seq, "a", at(120), 2);
    round.ends = Some(hold.hold());
    let refused = store.append_cooldown_round(round).unwrap_err();
    let StoreError::Queue(QueueRefusal::CooldownRoundUnwritten(unwritten)) = &refused else {
        panic!("an unwritten round was not refused by name: {refused:?}");
    };
    assert_eq!(
        **unwritten,
        crate::queue::CooldownRoundMismatch {
            run_id: "run-a".into(),
            event_seq: event.seq,
            site: "a".into(),
            rounds: 2,
            standing: 1,
        }
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "the journal's provider cool-downs wrote no row for run 'run-a' event {} site 'a' \
             round 2, so the probe's hold on its route stands and nothing was written",
            event.seq
        )
    );
    let rounds = store.cooldown_rounds("run-a", event.seq, "a").unwrap();
    assert_eq!(rounds.len(), 1);
    let unended: i64 = (store.conn)
        .query_row(
            "SELECT COUNT(*) FROM probe_holds WHERE ended_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unended, 1);
}

/// A hold's end is stored strictly after its deadline, or not at all (fix
/// round 0106b1r9, E2): a deadline in the journal's last spellable second
/// is held to that second's end, and one whose next whole second is past
/// it refuses by name, writing no hold, never clamped to an end at or
/// before the deadline.
#[test]
fn a_hold_whose_end_cannot_be_stored_after_its_deadline_refuses_and_writes_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let last = OffsetDateTime::from_unix_timestamp(super::super::LAST_SECOND).unwrap();
    let before = last - time::Duration::milliseconds(500);
    store
        .hold_probe(&probe_hold("run-a", before), at(0))
        .unwrap();
    assert_eq!(store.cooldowns_in_force(before).unwrap()[0].until_at, last);
    let refused = store
        .hold_probe(&probe_hold("run-b", last), at(0))
        .unwrap_err();
    let StoreError::Queue(QueueRefusal::ProbeHoldUnending(unending)) = &refused else {
        panic!("an unending hold was not refused by name: {refused:?}");
    };
    assert_eq!(unending.run_id, "run-b");
    assert_eq!(
        refused.to_string(),
        "the journal's probe holds cannot show run 'run-b''s hold on claude/first ending after \
         its deadline: the first whole second after it is past 9999-12-31T23:59:59Z, the last \
         the journal can spell, so no probe runs on it and nothing was written"
    );
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
}

/// The probe holds standing unended, by run, in seq order.
fn unended_holds(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT run_id FROM probe_holds WHERE ended_at IS NULL ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A hold the table takes without writing its row (a trigger that ignores
/// the insert) refuses by name, though an earlier insert on the same
/// connection, another run's hold, left the connection a rowid: the hold's
/// id is only ever the row its own insert returned, so the refused probe
/// holds no id that could end the other run's hold, which stands (fix
/// round 0106b1r6, D2).
#[test]
fn a_hold_the_table_does_not_write_refuses_and_ends_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let mut other = probe_hold("run-a", at(90));
    other.route = "second";
    store.hold_probe(&other, at(0)).unwrap();
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER ignored BEFORE INSERT ON probe_holds
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
    let refused = store
        .hold_probe(&probe_hold("run-b", at(90)), at(0))
        .unwrap_err();
    let StoreError::Queue(QueueRefusal::ProbeHoldUnwritten(unwritten)) = &refused else {
        panic!("an unwritten hold was not refused by name: {refused:?}");
    };
    assert_eq!(
        **unwritten,
        crate::queue::UnwrittenHold {
            run_id: "run-b".into(),
            provider: "claude".into(),
            route: "first".into(),
        }
    );
    assert_eq!(
        refused.to_string(),
        "the journal's probe holds wrote no row for run 'run-b' on claude/first, so no probe \
         runs on it and nothing was written"
    );
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
}

/// The in-force read selects the standing holds at the storage edge (the
/// return of fix round 0106b1r12, its LOW): its statement reads through
/// version 7's partial index over the unended rows, so a pass or a claim
/// never reads or materializes a hold that has ended, however long the
/// never-deleted history grows.
#[test]
fn the_in_force_read_selects_only_the_standing_holds_through_their_index() {
    let dir = tempfile::tempdir().unwrap();
    let store = journal(dir.path());
    let plan: Vec<String> = (store.conn)
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            super::super::hold::STANDING
        ))
        .unwrap()
        .query_map([], |row| row.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(plan, ["SCAN probe_holds USING INDEX probe_holds_standing"]);
}

/// Decision 0106 ruling 3 (slice 0106c2): holding a probe writes its
/// `probe_holds` row and its `provider_lift_probes` `'start'` row in one
/// `Immediate` transaction, with `lift` NULL, `probe` set to the probe's
/// attempt id, and `cleared_through_seq` equal to the highest cool-down `seq`
/// standing in the journal at the hold.
#[test]
fn a_held_probe_writes_its_start_in_the_holds_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    append(
        &mut store,
        "run-a",
        &[
            row("a", "claude", "first", at(30)),
            row("b", "codex", "second", at(40)),
        ],
    )
    .unwrap();
    let max_seq: i64 = store
        .conn
        .query_row("SELECT MAX(seq) FROM provider_cooldowns", [], |r| r.get(0))
        .unwrap();
    assert_eq!(max_seq, 2);

    let hold = crate::ProbeHold {
        run_id: "run-b",
        effect_id: "eff-7",
        attempt_id: "probe-42",
        site: "member-a",
        rounds: 3,
        provider: "claude",
        route: "first",
        deadline: at(90),
    };
    let held = store.hold_probe(&hold, at(60)).unwrap();

    let hold_count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM probe_holds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(hold_count, 1);
    #[derive(Debug, PartialEq, Eq)]
    struct StartRow {
        seq: i64,
        kind: String,
        probe: String,
        lift: Option<i64>,
        run_id: String,
        effect_id: String,
        site: String,
        rounds: i64,
        provider: String,
        route: String,
        cleared_through_seq: i64,
        started_at: i64,
    }
    let start_row = store
        .conn
        .query_row(
            "SELECT seq, kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                    cleared_through_seq, started_at
             FROM provider_lift_probes",
            [],
            |r| {
                Ok(StartRow {
                    seq: r.get(0)?,
                    kind: r.get(1)?,
                    probe: r.get(2)?,
                    lift: r.get(3)?,
                    run_id: r.get(4)?,
                    effect_id: r.get(5)?,
                    site: r.get(6)?,
                    rounds: r.get(7)?,
                    provider: r.get(8)?,
                    route: r.get(9)?,
                    cleared_through_seq: r.get(10)?,
                    started_at: r.get(11)?,
                })
            },
        )
        .unwrap();
    assert_eq!(
        start_row,
        StartRow {
            seq: held.start().0,
            kind: "start".into(),
            probe: "probe-42".into(),
            lift: None,
            run_id: "run-b".into(),
            effect_id: "eff-7".into(),
            site: "member-a".into(),
            rounds: 3,
            provider: "claude".into(),
            route: "first".into(),
            cleared_through_seq: max_seq,
            started_at: at(60).unix_timestamp(),
        }
    );
}

/// Decision 0106 ruling 3 (slice 0106c2): a probe start the store refuses
/// (same attempt, site and round held a second time after the first hold
/// ended) refuses with `ProbeAlreadyStarted` and rolls the hold back so no
/// second `probe_holds` row is written. Removal control: commit the hold
/// before `start_probe_in`, and a second hold row stands.
#[test]
fn a_start_the_store_refuses_writes_no_hold() {
    let (_dir, mut store, first) = held_run_a();
    store.end_probe_hold(Some(first.hold()), at(10)).unwrap();

    let refused = store
        .hold_probe(&probe_hold("run-a", at(60)), at(20))
        .unwrap_err();
    let StoreError::Queue(QueueRefusal::ProbeAlreadyStarted(key)) = &refused else {
        panic!("expected ProbeAlreadyStarted, got {refused:?}");
    };
    assert_eq!(
        **key,
        crate::StartedProbeKey {
            probe: "a-1".into(),
            site: String::new(),
            rounds: 1,
        }
    );
    let hold_count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM probe_holds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(hold_count, 1);
    assert_eq!(unended_holds(&store.conn), Vec::<String>::new());
}

/// Decision 0106 ruling 3 (slice 0106c2): `Store::answer_probe_hold` writes
/// the probe's `'answer'` row and ends its hold in one `Immediate`
/// transaction; if the hold's end is ignored by the table, the transaction
/// refuses with `ProbeHoldUnended` and rolls the `'answer'` row back too.
#[test]
fn an_answered_hold_ends_with_its_answer_in_one_transaction() {
    let (_dir, mut store, held) = held_run_a();
    let answer_id = store.answer_probe_hold(held, at(20)).unwrap();

    assert_eq!(store.cooldowns_in_force(at(20)).unwrap(), []);
    let ended_at: Option<i64> = store
        .conn
        .query_row("SELECT ended_at FROM probe_holds WHERE seq = 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(ended_at, Some(at(20).unix_timestamp()));
    let answer_row: (i64, i64, i64) = store
        .conn
        .query_row(
            "SELECT seq, start_seq, answered_at FROM provider_lift_probes WHERE kind = 'answer'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        answer_row,
        (answer_id.0, held.start().0, at(20).unix_timestamp())
    );

    // An end the table ignores rolls the answer back with it.
    let mut second_hold = probe_hold("run-a", at(60));
    second_hold.attempt_id = "a-2";
    let second = store.hold_probe(&second_hold, at(25)).unwrap();
    ends_ignored(&store);
    let refused = store.answer_probe_hold(second, at(30)).unwrap_err();
    assert!(
        matches!(
            refused,
            StoreError::Queue(QueueRefusal::ProbeHoldUnended(_))
        ),
        "expected ProbeHoldUnended, got {refused:?}"
    );
    let answers_for_second: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM provider_lift_probes WHERE kind = 'answer' AND start_seq = ?1",
            [second.start().0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(answers_for_second, 0);
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
}

/// Decision 0106 ruling 3 (slice 0106c2): an answer the store refuses
/// (already answered through `Store::answer_probe`) refuses with
/// `ProbeAlreadyAnswered` and leaves the probe's hold standing. Removal
/// control: end the hold in its own transaction before the answer, and the
/// hold no longer stands.
#[test]
fn an_answer_the_store_refuses_leaves_the_hold_standing() {
    let (_dir, mut store, held) = held_run_a();
    store.answer_probe(held.start(), at(10)).unwrap();

    let refused = store.answer_probe_hold(held, at(20)).unwrap_err();
    assert!(
        matches!(
            refused,
            StoreError::Queue(QueueRefusal::ProbeAlreadyAnswered { start_seq })
                if start_seq == held.start().0
        ),
        "expected ProbeAlreadyAnswered for start {}, got {refused:?}",
        held.start().0
    );
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
    assert_eq!(store.cooldowns_in_force(at(20)).unwrap().len(), 1);
}

/// Open a fresh journal and hold `run-a` on `claude/first` at `at(0)` through `at(30)`.
fn held_run_a() -> (tempfile::TempDir, Store, crate::HeldProbe) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let held = store
        .hold_probe(&probe_hold("run-a", at(30)), at(0))
        .unwrap();
    (dir, store, held)
}

/// Hold `run-a` again at `at(20)` through `at(60)` under a second attempt,
/// `a-2`: the same run, site, provider and route as [`held_run_a`]'s hold.
fn hold_run_a_again(store: &mut Store) -> crate::HeldProbe {
    let second_hold = crate::ProbeHold {
        attempt_id: "a-2",
        ..probe_hold("run-a", at(60))
    };
    store.hold_probe(&second_hold, at(20)).unwrap()
}

/// Count `'answer'` rows currently in `provider_lift_probes`.
fn answer_count(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM provider_lift_probes WHERE kind = 'answer'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

/// Assert `store.answer_probe_hold(pair, now)` refuses with `ProbeStartUnpaired`
/// naming `pair`'s seqs and `mismatch`, and pin its Display wording.
fn assert_unpaired(
    store: &mut Store,
    pair: crate::HeldProbe,
    now: OffsetDateTime,
    mismatch: crate::ProbePairMismatch,
) {
    let refused = store.answer_probe_hold(pair, now).unwrap_err();
    let expected = QueueRefusal::ProbeStartUnpaired {
        hold_seq: pair.hold().raw(),
        start_seq: pair.start().0,
        mismatch,
    };
    let StoreError::Queue(actual) = &refused else {
        panic!("expected {expected:?}, got {refused:?}");
    };
    assert_eq!(actual, &expected);
    assert_eq!(
        refused.to_string(),
        format!(
            "the journal's probe hold {} and probe start {} do not pair to one probe ({mismatch}); no answer was written and the hold stands",
            pair.hold().raw(),
            pair.start().0,
        )
    );
}

/// Decision 0106 ruling 3 (slice 0106c2, fix round 0106c2r1 S2): answering a
/// hold of `run-a` on `claude/first` paired with a start of `run-b` on
/// `codex/second` refuses with `ProbeStartUnpaired`, leaves both holds
/// standing, writes no answer, and clears no `provider_cooldowns` row.
/// Removal control: deleting `verify_probe_pair` makes this test fail.
#[test]
fn an_unpaired_hold_and_start_from_different_probes_refuses_and_clears_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    request(&mut store, "run-b");
    append(&mut store, "run-b", &[row("", "codex", "second", at(0))]).unwrap();

    let held_a = store
        .hold_probe(&probe_hold("run-a", at(30)), at(0))
        .unwrap();
    let hold_b = crate::ProbeHold {
        provider: "codex",
        route: "second",
        attempt_id: "b-1",
        ..probe_hold("run-b", at(30))
    };
    let held_b = store.hold_probe(&hold_b, at(0)).unwrap();

    let swapped = crate::HeldProbe::for_test(held_a.hold(), held_b.start());
    assert_unpaired(&mut store, swapped, at(10), crate::ProbePairMismatch::RunId);
    assert_eq!(unended_holds(&store.conn), ["run-a", "run-b"]);
    assert_eq!(answer_count(&store.conn), 0);
    let in_force = store.cooldowns_in_force(at(-1)).unwrap();
    assert!(
        in_force
            .iter()
            .any(|row| !row.probe && row.provider == "codex" && row.route == "second"),
        "codex/second cool-down row must remain uncleared, got {in_force:?}"
    );
}

/// Decision 0106 ruling 3 (slice 0106c2, fix round 0106c2r1 S2): a hold and
/// start matching on run, site, provider and route but differing only in
/// attempt refuse with `ProbeStartUnpaired(Attempt)` and leave the hold
/// standing with no answer written. Removal control: deleting
/// `verify_probe_pair` makes this test fail.
#[test]
fn a_pair_differing_only_in_attempt_refuses_by_name() {
    let (_dir, mut store, first) = held_run_a();
    store.end_probe_hold(Some(first.hold()), at(10)).unwrap();
    let second = hold_run_a_again(&mut store);

    let pair = crate::HeldProbe::for_test(second.hold(), first.start());
    assert_unpaired(&mut store, pair, at(30), crate::ProbePairMismatch::Attempt);
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
    assert_eq!(answer_count(&store.conn), 0);
}

/// Decision 0106 ruling 3 (slice 0106c2, fix round 0106c2r1 S2): a start with
/// no hold row, a hold with no start row, or a hold paired with an `'answer'`
/// row refuses with `ProbeStartUnpaired` and writes nothing.
#[test]
fn a_missing_hold_missing_start_or_wrong_kind_refuses_by_name() {
    let (_dir, mut store, first) = held_run_a();

    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(crate::ProbeHoldId::for_test(999), first.start()),
        at(5),
        crate::ProbePairMismatch::Hold,
    );
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(first.hold(), crate::ProbeStartId(999)),
        at(5),
        crate::ProbePairMismatch::Start,
    );
    let answer_id = store.answer_probe_hold(first, at(10)).unwrap();
    let second = hold_run_a_again(&mut store);
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(second.hold(), crate::ProbeStartId(answer_id.0)),
        at(25),
        crate::ProbePairMismatch::Start,
    );
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
    assert_eq!(answer_count(&store.conn), 1);
}

/// Decision 0106 ruling 3 (slice 0106c2, fix round 0106c2r1 S2): differing
/// `site`, `provider`, `route`, or a lifted start row each refuse with
/// `ProbeStartUnpaired` naming the first differing field and leave the hold
/// standing.
#[test]
fn every_remaining_probe_pair_field_mismatch_refuses_by_name() {
    let (_dir, mut store, base) = held_run_a();
    let other_provider = store
        .hold_probe(
            &crate::ProbeHold {
                provider: "codex",
                attempt_id: "a-prov",
                ..probe_hold("run-a", at(30))
            },
            at(0),
        )
        .unwrap();
    let other_route = store
        .hold_probe(
            &crate::ProbeHold {
                route: "second",
                attempt_id: "a-route",
                ..probe_hold("run-a", at(30))
            },
            at(0),
        )
        .unwrap();
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(base.hold(), other_provider.start()),
        at(5),
        crate::ProbePairMismatch::Provider,
    );
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(base.hold(), other_route.start()),
        at(5),
        crate::ProbePairMismatch::Route,
    );

    // Lifted start on the same run, site, provider and route refuses on Lift.
    let grants = store
        .grant_lifts(
            &[crate::NewLiftGrant {
                command_id: "cmd-1",
                run_id: "run-a",
                effect_id: "effect",
                site: "",
                rounds: 1,
                probe: "lift-token",
                provider: "claude",
                route: "first",
                until_at: at(60),
                operator: "op",
                reason: "probe",
            }],
            at(1),
        )
        .unwrap();
    let lifted = store
        .start_probe(
            &crate::ProbeStart {
                probe: "lift-token",
                lift: Some(grants[0]),
                run_id: "run-a",
                effect_id: "effect",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(2),
        )
        .unwrap();
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(base.hold(), lifted.id),
        at(5),
        crate::ProbePairMismatch::Lift,
    );

    // Same run, provider and route with a different site refuses on Site.
    store.end_probe_hold(Some(base.hold()), at(10)).unwrap();
    let other_site = store
        .hold_probe(
            &crate::ProbeHold {
                site: "member-a",
                attempt_id: "a-site",
                ..probe_hold("run-a", at(60))
            },
            at(20),
        )
        .unwrap();
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(other_site.hold(), base.start()),
        at(25),
        crate::ProbePairMismatch::Site,
    );
    assert_eq!(answer_count(&store.conn), 0);
}

fn grant_run_a(store: &mut Store, command_id: &str, token: &str) -> crate::LiftGrant {
    store
        .grant_lifts(
            &[crate::NewLiftGrant {
                command_id,
                run_id: "run-a",
                effect_id: "effect",
                site: "",
                rounds: 1,
                probe: token,
                provider: "claude",
                route: "first",
                until_at: at(60),
                operator: "op",
                reason: "probe now",
            }],
            at(1),
        )
        .unwrap();
    store
        .unconsumed_lifts("run-a", "effect")
        .unwrap()
        .into_iter()
        .find(|grant| grant.probe == token)
        .expect("planted grant")
}

fn lifted_hold<'a>(grant: &'a crate::LiftGrant, deadline: OffsetDateTime) -> crate::ProbeHold<'a> {
    crate::ProbeHold {
        attempt_id: &grant.probe,
        ..probe_hold("run-a", deadline)
    }
}

fn plant_two_unexpired_rows(store: &mut Store) -> (i64, crate::LiftGrant) {
    planted(store, "run-b");
    request(store, "run-b");
    append(store, "run-b", &[row("", "claude", "first", at(90))]).unwrap();
    append(store, "run-a", &[row("", "claude", "first", at(60))]).unwrap();
    let max_seq: i64 = store
        .conn
        .query_row("SELECT MAX(seq) FROM provider_cooldowns", [], |r| r.get(0))
        .unwrap();
    let grant = grant_run_a(store, "cmd-1", "lift-tok-1");
    (max_seq, grant)
}

/// Decision 0106 ruling 3 (slice 0106c3a): a lifted probe hold is admitted
/// over the run's own unexpired row and another run's earlier one; its start
/// records `cleared_through_seq` at or above both and names the consumed grant.
#[test]
fn a_lifted_hold_is_admitted_over_every_row_at_or_below_its_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let (max_seq, grant) = plant_two_unexpired_rows(&mut store);

    let held = store
        .hold_lifted_probe(&lifted_hold(&grant, at(30)), &grant, at(5))
        .unwrap();
    assert_eq!(unended_holds(&store.conn), ["run-a"]);
    let (probe, lift, snapshot): (String, Option<i64>, i64) = store
        .conn
        .query_row(
            "SELECT probe, lift, cleared_through_seq FROM provider_lift_probes WHERE seq = ?1",
            [held.start().0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(probe, grant.probe);
    assert_eq!(lift, Some(grant.id.0));
    assert!(
        snapshot >= max_seq,
        "snapshot {snapshot} < max_seq {max_seq}"
    );
    assert!(store
        .unconsumed_lifts("run-a", "effect")
        .unwrap()
        .is_empty());
}

/// Decision 0106 ruling 3 (slice 0106c3a): a standing probe hold still refuses
/// a lifted hold with `ProbeHoldContended`, writing no hold or start and
/// leaving the grant unconsumed.
#[test]
fn a_lifted_hold_refuses_while_another_probe_hold_stands() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    planted(&store, "run-b");
    request(&mut store, "run-b");
    let _peer = store
        .hold_probe(
            &crate::ProbeHold {
                attempt_id: "peer-1",
                ..probe_hold("run-b", at(30))
            },
            at(0),
        )
        .unwrap();
    let grant = grant_run_a(&mut store, "cmd-1", "lift-tok-1");

    let err = store
        .hold_lifted_probe(&lifted_hold(&grant, at(30)), &grant, at(5))
        .unwrap_err();
    assert!(
        matches!(err, StoreError::Queue(QueueRefusal::ProbeHoldContended(_))),
        "expected ProbeHoldContended, got {err:?}"
    );
    assert_eq!(unended_holds(&store.conn), ["run-b"]);
    let starts: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM provider_lift_probes WHERE kind = 'start'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(starts, 1, "only peer's start row exists");
    assert_eq!(
        store.unconsumed_lifts("run-a", "effect").unwrap(),
        vec![grant]
    );
}

/// Decision 0106 ruling 3 (slice 0106c3a): an unlifted `hold_probe` before
/// `until` over an unexpired cool-down row still refuses `ProbeHoldContended`.
#[test]
fn an_unlifted_hold_before_its_until_still_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let (_max_seq, _grant) = plant_two_unexpired_rows(&mut store);

    let err = store
        .hold_probe(&probe_hold("run-a", at(30)), at(5))
        .unwrap_err();
    assert!(
        matches!(err, StoreError::Queue(QueueRefusal::ProbeHoldContended(_))),
        "expected ProbeHoldContended, got {err:?}"
    );
    assert!(unended_holds(&store.conn).is_empty());
}

/// Decision 0106 ruling 3 (slice 0106c3a): a grant is consumed by one lifted
/// hold; a second lifted hold naming the same grant refuses
/// `LiftAlreadyConsumed` and writes no second hold row.
#[test]
fn a_grant_is_consumed_by_one_lifted_hold() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let (_max_seq, grant) = plant_two_unexpired_rows(&mut store);

    let first = store
        .hold_lifted_probe(&lifted_hold(&grant, at(30)), &grant, at(5))
        .unwrap();
    store.end_probe_hold(Some(first.hold()), at(6)).unwrap();

    let err = store
        .hold_lifted_probe(&lifted_hold(&grant, at(30)), &grant, at(7))
        .unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::Queue(QueueRefusal::LiftAlreadyConsumed { lift }) if lift == grant.id.0
        ),
        "expected LiftAlreadyConsumed, got {err:?}"
    );
    let holds: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM probe_holds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(holds, 1, "no second hold row written");
}

/// Decision 0106 ruling 3 (slice 0106c3a): `answer_probe_hold` on a lifted
/// `HeldProbe` pairs, writes one answer, ends the hold, and clears the
/// unexpired rows at or below its start snapshot; a start whose token differs
/// from its grant's token refuses `ProbePairMismatch::Lift`.
#[test]
fn a_lifted_hold_and_its_answer_pair() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = journal(dir.path());
    let grant = grant_run_a(&mut store, "cmd-clear", "lift-tok-clear");
    let held = store
        .hold_lifted_probe(&lifted_hold(&grant, at(30)), &grant, at(2))
        .unwrap();
    store.answer_probe_hold(held, at(3)).unwrap();
    assert!(unended_holds(&store.conn).is_empty());
    assert_eq!(answer_count(&store.conn), 1);

    // Tampered start whose `probe` matches the hold's attempt but differs from
    // the grant's own token refuses with `ProbePairMismatch::Lift`.
    let grant2 = grant_run_a(&mut store, "cmd-tamper", "real-grant-tok");
    let unlifted = store
        .hold_probe(
            &crate::ProbeHold {
                attempt_id: "forged-tok",
                ..probe_hold("run-a", at(60))
            },
            at(10),
        )
        .unwrap();
    let forged_start: i64 = store
        .conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'forged-tok', ?1, 'run-a', 'effect', '', 2, 'claude', 'first', 0, ?2)
             RETURNING seq",
            rusqlite::params![grant2.id.0, at(11).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    assert_unpaired(
        &mut store,
        crate::HeldProbe::for_test(unlifted.hold(), crate::ProbeStartId(forged_start)),
        at(12),
        crate::ProbePairMismatch::Lift,
    );
    assert_eq!(answer_count(&store.conn), 1);
}
