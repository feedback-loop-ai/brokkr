//! Admission's cool-down leg (decision 0103 ruling 6, slice 4e): an entry
//! whose provider and route stand in a cool-down waits on it and is never
//! held, a route no row names is admitted, every unexpired row holds, an
//! expired row never does, a row the pass cannot read refuses it, and the
//! claim's fence refuses a row recorded after the pass read.

use std::path::{Path, PathBuf};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::{
    CooldownAggregate, Cooling as Row, Generation, QueueRefusal, RowEnd, Store, StoreError,
};
use serde_json::json;

use crate::admission::capacity::Unclaimed;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::admission::capacity::tests::{
    ceilings, claimed, refused_rows as refuse, route, started_run, verdicts, Fixture, PLENTY, TEMP,
};
use crate::admission::capacity::{Capacity, Room};
use crate::admission::{pass_within_at, AdmissionError, Host, Judged, Reason, Standing};

/// A fixed instant after every row this file writes records at, so a row
/// is in force when the pass measures it.
fn base() -> OffsetDateTime {
    OffsetDateTime::parse("2099-01-01T00:00:00Z", &Rfc3339).expect("a fixed instant parses")
}

/// The instant a test's clock reads, `seconds` after [`base`].
fn at(seconds: i64) -> OffsetDateTime {
    base() + Duration::seconds(seconds)
}

/// One row a provider's refusal records for a lane.
fn row(provider: &str, route: &str, until: OffsetDateTime, words: &str) -> Row {
    Row {
        site: String::new(),
        provider: provider.into(),
        route: route.into(),
        until_at: until,
        reason: words.into(),
        retry_after_seconds: None,
        rounds: 1,
        held: None,
    }
}

/// Create `run`, record its start and its stop, and answer the stop.
fn stopped_run(store: &mut Store, run: &str) -> EventEnvelope {
    started_run(store, run);
    store
        .append_next(run, EventType::RunStopped, json!({}), None, None)
        .unwrap()
}

/// A fixture whose one entry seats beta's cloud route and is admitted, its
/// host file, and the room the pass found before any row.
fn room_before_rows() -> (Fixture, PathBuf, Room) {
    let mut fixture = Fixture::new();
    fixture.seat("cloudy", "cloudy");
    fixture.queue();
    let file = fixture.declare(&declared());
    let room = judged_at(&fixture, &file, base())
        .remove(0)
        .room
        .expect("the pass admits the entry before any row");
    (fixture, file, room)
}

/// The entry's reasons under a pass measuring at `now`, every filesystem
/// reporting plenty free.
fn reasons_at(fixture: &Fixture, file: &Path, now: OffsetDateTime) -> Vec<Vec<Reason>> {
    verdicts(judged_at(fixture, file, now))
}

/// The one entry's reasons at `now`, refused unless the pass admitted it.
fn admitted_at(fixture: &Fixture, file: &Path, now: OffsetDateTime) -> Vec<Reason> {
    let judged = judged_at(fixture, file, now);
    assert!(judged[0].room.is_some(), "the entry is admitted");
    judged[0].verdict.as_ref().unwrap().reasons.clone()
}

/// Every entry the pass judged at `now`.
fn judged_at(fixture: &Fixture, file: &Path, now: OffsetDateTime) -> Vec<Judged> {
    judged_in(&fixture.store, file, now)
}

/// Run the admission pass over `store` at `now` with `file` and `PLENTY` space.
fn pass_at(
    store: &Store,
    file: &Path,
    now: OffsetDateTime,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    let probe = |_: &Path| Ok(PLENTY);
    let host = Host {
        file,
        temp: TEMP.as_ref(),
        free: &probe,
        machine: None,
    };
    pass_within_at(store, &host, now)
}

/// Every entry the pass over `store` judged at `now`.
fn judged_in(store: &Store, file: &Path, now: OffsetDateTime) -> Vec<Judged> {
    pass_at(store, file, now).unwrap().0
}

/// The capacity reason a lane stands at.
fn cooling(provider: &str, route: &str, until: OffsetDateTime, words: &str) -> Reason {
    let standing = CooldownAggregate::Ordinary(ending(until, words));
    cooling_by((provider, route), standing)
}

/// One row's end and words, as the aggregate shows them.
fn ending(until: OffsetDateTime, words: &str) -> RowEnd {
    RowEnd {
        until,
        reason: words.into(),
    }
}

/// The capacity reason a lane stands at, `standing`.
fn cooling_by((provider, route): (&str, &str), standing: CooldownAggregate) -> Reason {
    Reason::Capacity(Capacity::CoolingDown {
        provider: provider.into(),
        route: route.into(),
        standing: Box::new(standing),
    })
}

/// A probe's hold alone, its deadline's second and words.
fn hold_alone(until: OffsetDateTime, words: &str) -> CooldownAggregate {
    CooldownAggregate::Held {
        probe: ending(until, words),
        ordinary: None,
    }
}

/// The host this file declares: two places for each provider, beta's two
/// routes below their own ceilings.
fn declared() -> serde_json::Value {
    ceilings(
        2,
        2,
        json!({"cloud": route(2, "cloud"), "spark-glm": route(2, "cloud")}),
    )
}

/// The fixture, its one entry and the host file, with each of `rows`
/// written as one run before the pass.
fn refused(rows: &[Row]) -> (Fixture, PathBuf) {
    let mut fixture = Fixture::new();
    fixture.seat("cloudy", "cloudy");
    fixture.queue();
    let file = fixture.declare(&declared());
    for (index, row) in rows.iter().enumerate() {
        refuse(
            &mut fixture.store,
            &format!("run-{index}"),
            std::slice::from_ref(row),
        );
    }
    (fixture, file)
}

/// Copy the fixture's compiled bundle under `/bundle-<name>`, for the
/// entries that must seat different routes.
fn copy_bundle(fixture: &Fixture, name: &str) {
    let from = fixture.root.join("bundle");
    let to = fixture.root.join(format!("bundle-{name}"));
    std::fs::create_dir_all(to.join("roles")).unwrap();
    for file in ["bundle.json", "policy.json", "roles/work.md"] {
        std::fs::copy(from.join(file), to.join(file)).unwrap();
    }
}

#[test]
fn a_cooling_entry_is_not_admitted_and_its_lane_never_latches() {
    // A deliberate short end, not `LONG_WAIT` (#857): it is five minutes on
    // the fixed injected clock, which lies decades past the journal's real
    // recording, so no lock stall can lose the row.
    let until = at(300);
    let words = "the provider's words";
    let (fixture, file) = refused(&[row("beta", "cloud", until, words)]);

    let judged = judged_at(&fixture, &file, base());
    let verdict = judged[0].verdict.as_ref().expect("a waiting entry");
    assert_eq!(
        verdict.reasons,
        vec![cooling("beta", "cloud", until, words)]
    );
    assert_eq!(verdict.standing(), Standing::Waiting);
    assert!(!verdict.reasons[0].holds(), "a cool-down clears by itself");

    let reason = &verdict.reasons[0];
    assert_eq!(reason.kind(), "cooling_down");
    assert_eq!(
        reason.to_string(),
        format!(
            "provider beta is cooling on route cloud until {}: {words}",
            until.format(&Rfc3339).unwrap()
        )
    );
}

/// A probe's hold read a day past its probe's deadline still holds the
/// lane, and its refusal says no time ends the hold, never that the route
/// cools "until" a time already gone (the return of fix round 0106b1r12).
/// It names the second the deadline falls before, the first whole second
/// strictly after it: for a deadline at an exact second, thirty seconds in,
/// that is the thirty-first, never named as the deadline itself (fix round
/// 0106b1r13, L1); a deadline half a second later falls before the same
/// second.
#[test]
fn a_probe_holds_refusal_names_the_second_its_deadline_falls_before() {
    for deadline in [at(30), at(30) + time::Duration::milliseconds(500)] {
        let (fixture, file) = probe_held(deadline);
        let words = HOLD_WORDS;
        let reasons = reasons_at(&fixture, &file, at(86_400));
        let probing = cooling_by(("beta", "cloud"), hold_alone(at(31), words));
        assert_eq!(reasons, vec![vec![probing]], "{deadline}");
        assert_eq!(
            reasons[0][0].to_string(),
            format!(
                "provider beta is held on route cloud by a cool-down probe whose deadline falls \
                 before {}, and no time ends that hold: {words}",
                at(31).format(&Rfc3339).unwrap()
            ),
            "{deadline}"
        );
    }
}

/// The words the probe [`probe_held`] writes holds its route with.
const HOLD_WORDS: &str = "a cool-down probe of run run-probe (attempt a-1) holds the route until \
                          it answers, its renewed cool-down commits, or its process tree is \
                          settled";

/// The fixture with no row, and a probe of run `run-probe` (attempt `a-1`)
/// holding beta/cloud from the base instant to `deadline`.
fn probe_held(deadline: OffsetDateTime) -> (Fixture, PathBuf) {
    let (mut fixture, file) = refused(&[]);
    stopped_run(&mut fixture.store, "run-probe");
    let hold = brokkr_store::ProbeHold {
        run_id: "run-probe",
        effect_id: "eff-1",
        attempt_id: "a-1",
        site: "",
        rounds: 1,
        provider: "beta",
        route: "cloud",
        deadline,
    };
    fixture.store.hold_probe(&hold, base()).unwrap();
    (fixture, file)
}

/// Fix round 0106b1r14, L1: a standing hold beside a longer ordinary row,
/// read through both callers of the one fold of a route's latest end, the
/// engine's `Store::cooldown` and the pass, reports the hold. Each end
/// keeps the row it came from (fix round 0106b1r15, L1): the ordinary
/// row's 600 seconds and "longer" are named as the ordinary row's, and the
/// hold's own deadline second and words as the probe's, so the refusal
/// never shows the ordinary row's end or words as the probe's. Removal
/// controls: fold admission's rows its own way again, keeping only the
/// winning row's flag, and the pass names the route cooling, unheld; keep
/// the latest row's end and words under the probe flag, as r14's fold did,
/// and the hold reads "longer" at 600 seconds as the probe's.
#[test]
fn a_hold_beside_a_longer_ordinary_row_reads_held_through_both_callers() {
    let (mut fixture, file) = probe_held(at(30));
    refuse(
        &mut fixture.store,
        "run-a",
        &[row("beta", "cloud", at(600), "longer")],
    );
    let engine = fixture.store.cooldown("beta", "cloud", at(10)).unwrap();
    let aggregate = CooldownAggregate::Held {
        probe: ending(at(31), HOLD_WORDS),
        ordinary: Some(ending(at(600), "longer")),
    };
    assert_eq!(engine, Some(aggregate.clone()));
    let held = cooling_by(("beta", "cloud"), aggregate);
    let reasons = reasons_at(&fixture, &file, at(10));
    assert_eq!(reasons, vec![vec![held]]);
    assert_eq!(
        reasons[0][0].to_string(),
        format!(
            "provider beta is held on route cloud by a cool-down probe whose deadline falls \
             before {}, and no time ends that hold: {HOLD_WORDS}; a cool-down beside it holds \
             the route until {}: longer",
            at(31).format(&Rfc3339).unwrap(),
            at(600).format(&Rfc3339).unwrap()
        )
    );
}

#[test]
fn an_entry_on_a_route_with_no_row_is_admitted() {
    let mut fixture = Fixture::new();
    // The alpha lane takes no route, and no row holds a provider-wide lane.
    fixture.seat("one", "cloudy");
    fixture.queue();
    let file = fixture.declare(&declared());
    refuse(
        &mut fixture.store,
        "run-a",
        &[row("beta", "spark-glm", at(300), "another route")],
    );

    assert_eq!(admitted_at(&fixture, &file, base()), vec![]);
}

#[test]
fn two_runs_at_the_same_event_seq_hold_both_routes() {
    let mut fixture = Fixture::new();
    fixture.seat("cloudy", "cloudy");
    copy_bundle(&fixture, "cloud");
    fixture.seat("local", "local");
    copy_bundle(&fixture, "spark");
    fixture.queue_bundle("bundle-cloud");
    fixture.queue_bundle("bundle-spark");
    let file = fixture.declare(&declared());
    let cloud = at(300);
    let spark = at(600);
    let first = refuse(
        &mut fixture.store,
        "run-a",
        &[row("beta", "cloud", cloud, "run-a refused")],
    );
    let second = refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "spark-glm", spark, "run-b refused")],
    );
    // Both runs record their first event, so the seq alone cannot tell
    // the rows apart; the run is what keeps both.
    assert_eq!(first.seq, second.seq);

    assert_eq!(
        reasons_at(&fixture, &file, base()),
        vec![
            vec![cooling("beta", "cloud", cloud, "run-a refused")],
            vec![cooling("beta", "spark-glm", spark, "run-b refused")],
        ]
    );
}

#[test]
fn two_overlapping_refusals_hold_until_the_longer_ends() {
    let longer = at(300);
    let (fixture, file) = refused(&[
        row("beta", "cloud", longer, "the earlier, longer"),
        row("beta", "cloud", at(60), "the later, shorter"),
    ]);

    // The later row is shorter, and never shortens the lane.
    assert_eq!(
        reasons_at(&fixture, &file, base()),
        vec![vec![cooling(
            "beta",
            "cloud",
            longer,
            "the earlier, longer"
        )]]
    );
    // The later row ends first; the earlier still holds the lane, so the
    // entry waits for the longer end, not the latest row.
    assert_eq!(
        reasons_at(&fixture, &file, base() + Duration::seconds(120)),
        vec![vec![cooling(
            "beta",
            "cloud",
            longer,
            "the earlier, longer"
        )]]
    );
    // The longer row alone holds the lane to its end, and no further.
    assert_eq!(reasons_at(&fixture, &file, longer), vec![vec![]]);
}

/// A held wait's stated end lies past any declared maximum, and admission
/// holds the lane to it; a later, shorter row on the lane never shortens it
/// (decision 0106 ruling 2). The long row is planted held-kind, with the
/// maximum it passed, and both the pass and the claim judge it (fix round
/// 0106b1r3, R4).
#[test]
fn admission_holds_a_held_wait_to_its_stated_end_and_a_later_shorter_row_does_not_shorten_it() {
    let held = at(259_200);
    let words = "usage limit, three days";
    let mut long = row("beta", "cloud", held, words);
    long.held = Some(brokkr_core::Held { max_seconds: 7_200 });
    let shorter = row("beta", "cloud", at(60), "the later, shorter");
    let (fixture, file) = refused(&[long.clone(), shorter.clone()]);
    let seq = fixture.store.load("run-0").unwrap().last().unwrap().seq;
    let kinds = fixture
        .store
        .cooldown_held_rounds("run-0", seq, "")
        .unwrap();
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        [(1, brokkr_core::Held { max_seconds: 7_200 })]
    );
    let holding = vec![vec![cooling("beta", "cloud", held, words)]];
    for now in [base(), at(120), at(7_201)] {
        assert_eq!(reasons_at(&fixture, &file, now), holding, "at {now}");
    }
    assert_eq!(reasons_at(&fixture, &file, held), vec![vec![]]);

    // The claim's own read refuses the held row's lane too.
    let (mut fixture, _file, room) = room_before_rows();
    refuse(&mut fixture.store, "run-held", &[long]);
    refuse(&mut fixture.store, "run-shorter", &[shorter]);
    match room
        .claim(&mut fixture.store, Generation(1), "admitted", &mut || true)
        .unwrap()
    {
        Err(Unclaimed::Refused(reason)) => {
            assert_eq!(reason, cooling("beta", "cloud", held, words))
        }
        Err(Unclaimed::Stopped) => panic!("nothing asked the claim to stop"),
        Ok(claim) => panic!("the claim took {claim:?} over a held cool-down"),
    }
}

/// At one end, the latest row speaks for the lane (decision 0103 ruling 2):
/// the store reads rows by rising seq and keeps the latest row at the
/// latest `until_at`, and the pass and the claim both keep it.
#[test]
fn the_latest_row_at_the_latest_end_speaks_for_the_lane() {
    let until = at(300);
    let (fixture, file) = refused(&[
        row("beta", "cloud", until, "first"),
        row("beta", "cloud", until, "second"),
    ]);
    assert_eq!(
        reasons_at(&fixture, &file, base()),
        vec![vec![cooling("beta", "cloud", until, "second")]]
    );

    let (mut fixture, _file, room) = room_before_rows();
    refuse(
        &mut fixture.store,
        "run-first",
        &[row("beta", "cloud", until, "first")],
    );
    refuse(
        &mut fixture.store,
        "run-second",
        &[row("beta", "cloud", until, "second")],
    );
    match claimed(&mut fixture, &room) {
        Err(reason) => assert_eq!(reason, cooling("beta", "cloud", until, "second")),
        Ok(claim) => panic!("the claim took {claim:?} over a cool-down"),
    }
}

#[test]
fn an_expired_row_never_holds() {
    // A deliberate past end, not `LONG_WAIT` (#857): it is expired only on
    // the fixed injected clock, and still decades past the journal's real
    // recording, so the store keeps the row however long the append stalls.
    let (fixture, file) = refused(&[row("beta", "cloud", at(-60), "expired")]);
    assert_eq!(admitted_at(&fixture, &file, base()), vec![]);
    // The pass writes nothing: the expired row is history still.
    assert_eq!(
        fixture.store.cooldowns_in_force(at(-120)).unwrap().len(),
        1,
        "the pass cleared an expired row"
    );
}

/// A fixture whose one entry seats beta's cloud route, with a stopped run's
/// cool-down row planted by SQL at `until_at` and `words`, and the host
/// file. The row bypasses the writer's bound, as a journal written by
/// another build can.
fn planted(until_at: i64, words: &str) -> (Fixture, PathBuf) {
    let mut fixture = Fixture::new();
    fixture.seat("cloudy", "cloudy");
    fixture.queue();
    let file = fixture.declare(&declared());
    let event = stopped_run(&mut fixture.store, "run-planted");
    rusqlite::Connection::open(fixture.root.join("forge.db"))
        .unwrap()
        .execute(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
             VALUES (?1, ?2, '', 'beta', 'cloud', ?3, ?4, 1, 1)",
            rusqlite::params!["run-planted", event.seq as i64, until_at, words],
        )
        .unwrap();
    (fixture, file)
}

#[test]
fn an_unreadable_row_refuses_the_pass() {
    let (fixture, file) = planted(i64::MAX, "unreadable");
    // The largest instant the table's own constraints accept: no `time`
    // range spells it. A second past 9999 is not enough, because the
    // workspace test build enables `time`'s `large-dates` through a
    // dev-dependency, and then year 10000 is readable.
    let probe = |_: &Path| Ok(PLENTY);
    let host = Host {
        file: &file,
        temp: TEMP.as_ref(),
        free: &probe,
        machine: None,
    };
    let refused = pass_within_at(&fixture.store, &host, base()).unwrap_err();
    match refused {
        AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownTime { seq })) => {
            assert_eq!(seq, 1);
        }
        other => panic!("a row the pass cannot read was not refused: {other:?}"),
    }
}

/// An end RFC 3339 cannot spell still refuses, and printing its reason
/// never panics: a stored second of year 10000 is readable where `time`'s
/// `large-dates` is on (the workspace test build), and the fallback names
/// it in words; without it the reader refuses the row by name instead.
#[test]
fn a_reason_for_an_end_no_rfc_3339_text_can_spell_still_refuses_and_never_panics() {
    let (fixture, file) = planted(253_402_300_800, "the provider's words");
    let probe = |_: &Path| Ok(PLENTY);
    let host = Host {
        file: &file,
        temp: TEMP.as_ref(),
        free: &probe,
        machine: None,
    };
    match pass_within_at(&fixture.store, &host, base()) {
        Ok((judged, _)) => {
            let reason = judged[0].verdict.as_ref().expect("a waiting entry").reasons[0].clone();
            assert_eq!(reason.kind(), "cooling_down");
            let text = reason.to_string();
            assert!(
                text.contains("a time RFC 3339 cannot spell (second 253402300800)"),
                "the reason names the end it cannot spell: {text}"
            );
            assert!(text.contains("the provider's words"), "{text}");
        }
        Err(AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownTime { seq }))) => {
            assert_eq!(seq, 1);
        }
        Err(other) => panic!("a row no time range spells was not refused: {other:?}"),
    }
}

#[test]
fn the_claim_refuses_a_row_recorded_after_the_pass_read() {
    let (mut fixture, _file, room) = room_before_rows();
    let until = at(60);
    refuse(
        &mut fixture.store,
        "run-a",
        &[row("beta", "cloud", until, "recorded in between")],
    );

    match claimed(&mut fixture, &room) {
        Err(reason) => assert_eq!(
            reason,
            cooling("beta", "cloud", until, "recorded in between")
        ),
        Ok(claim) => panic!("the claim took {claim:?} over a cool-down"),
    }
}

mod snapshot;

mod clearing;
