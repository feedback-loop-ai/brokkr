use super::*;
use crate::envelope_builder;
use crate::summary::Account;
use serde_json::json;

#[path = "../../../../../tests/support/seat_rows.rs"]
pub(super) mod journals;
#[path = "../../../../../tests/support/seat_steps.rs"]
pub(super) mod seat_steps;

use seat_steps::at;

fn facts_of(events: &[EventEnvelope]) -> Vec<SeatFacts> {
    facts(Account::whole("run", events).seats())
}

/// A participant the journal states nothing of but that it was asked.
fn asked(effect_id: &str, member: Member) -> SeatFacts {
    SeatFacts {
        effect_id: effect_id.to_string(),
        member,
        model: None,
        effort: None,
        boundary: None,
        provider: None,
        usage: None,
        usage_aggregated: false,
        cost: None,
        cost_aggregated: false,
        last_attempt_cost: None,
        turns: None,
        turns_aggregated: false,
        items: None,
        transcript: None,
        outcome: Outcome::Working,
        carried_from: None,
        started_at: None,
        last_at: None,
        turn: None,
        tool: None,
        target: None,
        finish: None,
        session_id: None,
    }
}

fn named(member: &str) -> Member {
    Member::Named(member.to_string())
}

fn words(word: &str) -> Option<String> {
    Some(word.to_string())
}

/// A finish at `seq`'s stamp, its outcome shown as `outcome`.
fn finish(seq: u64, outcome: &str) -> Option<Finish> {
    Some(Finish {
        at: at(seq),
        outcome: words(outcome),
    })
}

fn provider(name: &str) -> Option<Provider> {
    Some(Provider::Named(name.to_string()))
}

fn tokens(input: u64, output: u64) -> TokenUsage {
    TokenUsage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        total_tokens: Some(input + output),
        ..TokenUsage::default()
    }
}

/// A retried seat's cost is every attempt's, summed in journal order, and
/// its last attempt's beside it; each attempt deduplicates its own repeated
/// turns (`meter::once`), so the retry's own first turn counts beside the
/// first attempt's and each attempt's Claude session settles its output;
/// what it last stated stands, and its boundary is its last attempt's.
#[test]
fn a_retried_seat_sums_its_attempts_and_reads_its_last() {
    assert_eq!(
        facts_of(&journals::retried()),
        [SeatFacts {
            model: words("opus-2"),
            effort: words("max"),
            boundary: words("harness"),
            provider: provider("openai"),
            usage: Some(tokens(250, 70)),
            cost: Some(0.30000000000000004),
            last_attempt_cost: Some(0.2),
            turns: Some(2),
            items: Some(2),
            transcript: Some(Transcript {
                kind: "claude-session".to_string(),
                locator: "s2".to_string(),
                home: "/h".to_string(),
            }),
            outcome: Outcome::Succeeded,
            started_at: Some(at(3)),
            last_at: Some(at(13)),
            turn: words("2"),
            tool: words("undefined"),
            ..asked("e1", Member::Seat)
        }]
    );
}

/// A first attempt recording after its retry started sums its cost in
/// journal order (`0.6000000000000001`, not attempt by attempt `0.6`),
/// while each attempt deduplicates its own turns (`meter::once`), matching
/// sites and `seat_costs`.
#[test]
fn an_attempt_recording_after_its_retry_started_reads_in_journal_order() {
    assert_eq!(
        facts_of(&journals::interleaved()),
        [SeatFacts {
            usage: Some(tokens(400, 40)),
            cost: Some(0.6000000000000001),
            turns: Some(2),
            outcome: Outcome::Succeeded,
            started_at: Some(at(2)),
            last_at: Some(at(6)),
            turn: words("2"),
            tool: words("undefined"),
            ..asked("i1", Member::Seat)
        }]
    );
}

/// A retry pricing two records after its first attempt priced one sums
/// the three in journal order, not its own two first, which reads `0.6`;
/// its last session record's cost stands beside.
#[test]
fn a_retry_s_two_prices_sum_after_its_first_attempt_s() {
    assert_eq!(
        facts_of(&journals::repriced()),
        [SeatFacts {
            cost: Some(0.6000000000000001),
            last_attempt_cost: Some(0.3),
            items: Some(1),
            outcome: Outcome::Succeeded,
            started_at: Some(at(2)),
            last_at: Some(at(7)),
            ..asked("c1", Member::Seat)
        }]
    );
}

/// Turns that carry tokens meter a seat whose session record is no
/// Claude session's: the record's tokens are not counted again, a
/// repeated message counts once, and its items count beside its turns.
#[test]
fn a_seat_s_turns_meter_it_over_its_session_record() {
    assert_eq!(
        facts_of(&journals::turns()),
        [SeatFacts {
            usage: Some(TokenUsage {
                cache_read_tokens: Some(450),
                reasoning_output_tokens: Some(15),
                ..tokens(900, 90)
            }),
            cost: Some(1.5),
            last_attempt_cost: Some(1.5),
            turns: Some(3),
            items: Some(2),
            started_at: Some(at(2)),
            last_at: Some(at(10)),
            ..asked("e2", Member::Seat)
        }]
    );
}

/// A panel's seat reports its members' where it has none of its own,
/// summed or joined and flagged; each member keeps its own, and its own
/// finish pins its outcome only by a word the view lets stand.
#[test]
fn a_panel_seat_reports_its_members() {
    let member = |name: &str, named_by: &str| SeatFacts {
        provider: provider(named_by),
        started_at: Some(at(if name == "a" { 4 } else { 5 })),
        ..asked("p1", named(name))
    };
    assert_eq!(
        facts_of(&journals::panel()),
        [
            SeatFacts {
                model: words("m-a, m-b"),
                effort: words("high, low"),
                boundary: words("harness, namespace"),
                usage: Some(tokens(30, 3)),
                usage_aggregated: true,
                cost: Some(0.75),
                cost_aggregated: true,
                last_attempt_cost: Some(0.75),
                turns: Some(5),
                turns_aggregated: true,
                outcome: Outcome::Succeeded,
                started_at: Some(at(3)),
                last_at: Some(at(8)),
                ..asked("p1", Member::Seat)
            },
            SeatFacts {
                model: words("m-a"),
                effort: words("low"),
                boundary: words("namespace"),
                usage: Some(tokens(10, 1)),
                cost: Some(0.5),
                last_attempt_cost: Some(0.5),
                turns: Some(3),
                outcome: Outcome::Failed,
                last_at: Some(at(11)),
                turn: words("undefined"),
                tool: words("Read"),
                finish: finish(9, "failed"),
                ..member("a", "anthropic")
            },
            SeatFacts {
                model: words("m-b"),
                effort: words("high"),
                boundary: words("harness"),
                usage: Some(tokens(20, 2)),
                cost: Some(0.25),
                last_attempt_cost: Some(0.25),
                turns: Some(2),
                outcome: Outcome::Succeeded,
                last_at: Some(at(10)),
                finish: finish(10, "unheard-of"),
                ..member("b", "openai")
            },
            asked("p2", Member::Seat),
        ]
    );
}

/// While a retry is in flight its seat is at work, though its first
/// attempt failed, and reads its first attempt's cost and session record
/// until the retry reports its own.
#[test]
fn a_seat_retrying_is_at_work() {
    assert_eq!(
        facts_of(&journals::retrying()),
        [SeatFacts {
            model: words("opus"),
            effort: words("high"),
            provider: provider("openai"),
            usage: Some(tokens(200, 50)),
            cost: Some(0.1),
            last_attempt_cost: Some(0.1),
            turns: Some(1),
            items: Some(1),
            transcript: Some(Transcript {
                kind: "claude-session".to_string(),
                locator: "s1".to_string(),
                home: "/h".to_string(),
            }),
            started_at: Some(at(3)),
            last_at: Some(at(9)),
            turn: words("1"),
            tool: words("Edit"),
            target: words("crates/brokkr-core/src/seat/row/said.rs"),
            ..asked("e1", Member::Seat)
        }]
    );
}

/// A start that names no attempt leaves none in flight: the failure
/// before it stands.
#[test]
fn a_start_naming_no_attempt_leaves_the_last_terminal_standing() {
    assert_eq!(
        facts_of(&journals::restarted()),
        [SeatFacts {
            outcome: Outcome::Failed,
            started_at: Some(at(2)),
            ..asked("r1", Member::Seat)
        }]
    );
}

/// A start naming an attempt that failed re-opens it: the seat is at work
/// again, dated by its first start.
#[test]
fn a_start_naming_a_concluded_attempt_re_opens_it() {
    assert_eq!(
        facts_of(&journals::reopened()),
        [SeatFacts {
            started_at: Some(at(2)),
            ..asked("o1", Member::Seat)
        }]
    );
}

/// A provenance entry naming no provider restates it as named by none:
/// the provider an earlier attempt's entry named does not stand.
#[test]
fn a_provenance_entry_naming_no_provider_replaces_the_last() {
    assert_eq!(
        facts_of(&journals::unprovided()),
        [SeatFacts {
            provider: Some(Provider::Unnamed),
            started_at: Some(at(2)),
            ..asked("v1", Member::Seat)
        }]
    );
}

/// A member its effect's last start carries is a participant concluded
/// as carried, naming its source's attempt and that attempt's place among
/// its phase's starts, none past a start naming no effect; a member only
/// an earlier start carried is at work with its effect.
#[test]
fn a_carried_member_names_where_its_verdict_settled() {
    let carried = |member: &str, from: Option<(&str, usize)>| SeatFacts {
        outcome: Outcome::Carried,
        carried_from: from.map(|(attempt_id, ordinal)| CarriedFrom {
            attempt_id: attempt_id.to_string(),
            ordinal,
        }),
        ..asked("c1", named(member))
    };
    assert_eq!(
        facts_of(&journals::carried()),
        [
            SeatFacts {
                started_at: Some(at(2)),
                ..asked("x1", Member::Seat)
            },
            SeatFacts {
                outcome: Outcome::Indeterminate,
                started_at: Some(at(4)),
                ..asked("s1", Member::Seat)
            },
            SeatFacts {
                provider: provider("test"),
                outcome: Outcome::Indeterminate,
                ..asked("s1", named("a"))
            },
            SeatFacts {
                started_at: Some(at(7)),
                ..asked("c1", Member::Seat)
            },
            carried("a", Some(("two", 2))),
            asked("c1", named("c")),
            carried("b", None),
        ]
    );
}

/// A carried verdict's source is named over the whole fold: an attempt
/// first started after the carrying start, and a start counted in the
/// phase by a request after every start.
#[test]
fn a_carried_source_named_later_is_named() {
    let carried = |member: &str, attempt_id: &str, ordinal| SeatFacts {
        outcome: Outcome::Carried,
        carried_from: Some(CarriedFrom {
            attempt_id: attempt_id.to_string(),
            ordinal,
        }),
        ..asked("e1", named(member))
    };
    assert_eq!(
        facts_of(&journals::later()),
        [
            SeatFacts {
                outcome: Outcome::Indeterminate,
                started_at: Some(at(3)),
                ..asked("e1", Member::Seat)
            },
            carried("a", "a2", 3),
            carried("b", "a0", 1),
            SeatFacts {
                outcome: Outcome::Failed,
                started_at: Some(at(6)),
                ..asked("e2", Member::Seat)
            },
            asked("e0", Member::Seat),
        ]
    );
}

/// A request no attempt started is a participant with nothing to report:
/// at work until a terminal naming no attempt concludes it.
#[test]
fn a_request_never_started_is_a_participant() {
    assert_eq!(
        facts_of(&journals::unstarted()),
        [
            SeatFacts {
                outcome: Outcome::Indeterminate,
                ..asked("u1", Member::Seat)
            },
            asked("u2", Member::Seat),
        ]
    );
}

/// An effect asked twice is one participant, as the view keys it by its
/// effect and member: read by the request it was first seen under, at
/// work while that request's attempt is, its cost summed in journal order
/// across both requests; a member first seen under the second request is
/// that request's, and no seat sums it.
#[test]
fn an_effect_asked_twice_is_one_participant_read_by_its_first_request() {
    use serde_json::json;
    let asked_in = |phase: &str| {
        let payload = json!({"effect_id": "e", "seat": "s", "phase": phase});
        (EventType::EffectRequested, payload)
    };
    let started = |attempt: &str| {
        let payload = json!({"effect_id": "e", "attempt_id": attempt});
        (EventType::EffectStarted, payload)
    };
    let session =
        |cost: f64| json!({"step": "claude-code-session-finished", "total_cost_usd": cost});
    let turn = json!({"member": "m", "step": "seat-turn", "turn": 2, "tool": "Read"});
    let done = json!({"effect_id": "e", "attempt_id": "b"});
    let events = journals::journal(vec![
        asked_in("work"),
        started("a"),
        journals::checkpoint("e", "a", session(1.0)),
        asked_in("check"),
        started("b"),
        journals::checkpoint("e", "b", session(0.5)),
        journals::checkpoint("e", "b", turn),
        (EventType::EffectSucceeded, done),
    ]);
    assert_eq!(
        facts_of(&events),
        [
            SeatFacts {
                cost: Some(1.5),
                last_attempt_cost: Some(0.5),
                started_at: Some(at(2)),
                last_at: Some(at(6)),
                ..asked("e", Member::Seat)
            },
            SeatFacts {
                turns: Some(2),
                outcome: Outcome::Succeeded,
                started_at: Some(at(7)),
                last_at: Some(at(7)),
                turn: words("2"),
                tool: words("Read"),
                ..asked("e", named("m"))
            },
        ]
    );
}

/// A member an effect asked again carries names its source counted in the
/// phase of the request it was first seen under, `x`, where one start is
/// counted, and not in the carrying request's, `y`, where none is.
#[test]
fn a_carried_source_counts_in_the_phase_its_member_was_first_seen_in() {
    let found = facts_of(&journals::carried_again());
    let member = found.iter().find(|facts| facts.member == named("m"));
    let carried = member.map(|member| (member.outcome, member.carried_from.clone()));
    let from = CarriedFrom {
        attempt_id: "b".to_string(),
        ordinal: 1,
    };
    assert_eq!(carried, Some((Outcome::Carried, Some(from))));
}

/// The request a participant was first seen under: the first of its
/// effect's requests holding a row of its member, though the effect was
/// asked before it, another effect's row of that member passed over.
#[test]
fn a_participant_s_home_is_its_effect_s_first_request_holding_its_member() {
    use serde_json::json;
    let asked_for = |effect: &str| (EventType::EffectRequested, json!({"effect_id": effect}));
    let started = |effect: &str| {
        let provenance = json!([{"member": "m", "provider": "p"}]);
        let payload = json!({"effect_id": effect, "attempt_id": "a", "provenance": provenance});
        (EventType::EffectStarted, payload)
    };
    let events = journals::journal(vec![
        asked_for("e0"),
        started("e0"),
        asked_for("e1"),
        asked_for("e1"),
        started("e1"),
        asked_for("e2"),
        asked_for("e1"),
    ]);
    let mut seats = Seats::default();
    for event in &events {
        seats.note(event);
    }
    assert_eq!(seats.home(4, &named("m")), 2);
    assert_eq!(seats.home(4, &Member::Seat), 1);
}

/// Records that name no attempt are the request's own row's, read while
/// no attempt is in flight; a stale attempt's terminal is passed over;
/// and a request with no effect, a record of an effect never asked and an
/// event of another kind add no row.
#[test]
fn records_naming_no_attempt_land_on_the_request_s_row() {
    let account = Account::whole("run", &journals::unnamed());
    assert_eq!(
        facts(account.seats()),
        [SeatFacts {
            model: words("m2"),
            boundary: words("container"),
            cost: Some(0.125),
            turns: Some(1),
            outcome: Outcome::Succeeded,
            started_at: Some(at(4)),
            last_at: Some(at(5)),
            turn: words("1"),
            tool: words("undefined"),
            ..asked("s1", Member::Seat)
        }]
    );
    assert_eq!(account.seats().len(), 1);
}

/// Each row is one participant of one attempt, opened in journal order,
/// keyed by its request, attempt and member, with the seat it hired, the
/// run's phase when its attempt started, that start, and its first and
/// last checkpoint.
#[test]
fn a_row_is_keyed_by_attempt_and_member_and_dated_by_its_checkpoints() {
    let account = Account::whole("run", &journals::retried());
    let place = |stamp: &Option<Stamp>| stamp.as_ref().map(|stamp| (stamp.seq, stamp.at.clone()));
    let rows: Vec<_> = account
        .seats()
        .iter()
        .map(|row| {
            (
                (
                    row.request_seq,
                    row.effect_id.as_str(),
                    row.attempt_id.as_deref(),
                ),
                (&row.member, row.seat.as_deref(), row.phase.as_deref()),
                [place(&row.started), place(&row.first), place(&row.last)],
            )
        })
        .collect();
    let stamp = |seq: u64| Some((seq, at(seq)));
    let seat = (&Member::Seat, Some("implementer"), Some("implement"));
    assert_eq!(
        rows,
        [
            (
                (2, "e1", None),
                (&Member::Seat, Some("implementer"), None),
                [None, None, None]
            ),
            (
                (2, "e1", Some("first")),
                seat,
                [stamp(3), stamp(4), stamp(12)]
            ),
            (
                (2, "e1", Some("again")),
                seat,
                [stamp(8), stamp(9), stamp(13)]
            ),
        ]
    );
}

/// A member's row of an attempt takes the attempt's start and phase
/// whether it opened at the start or at its first checkpoint, and a start
/// dates the rows of its attempt opened before it.
#[test]
fn a_member_s_row_takes_its_attempt_s_start() {
    let account = Account::whole("run", &journals::panel());
    let started: Vec<_> = account
        .seats()
        .iter()
        .map(|row| {
            (
                &row.member,
                row.phase.as_deref(),
                row.started.as_ref().map(|start| start.seq),
            )
        })
        .collect();
    let review = Some("review");
    assert_eq!(
        started,
        [
            (&Member::Seat, None, None),
            (&Member::Seat, review, Some(3)),
            (&named("a"), review, Some(3)),
            (&named("b"), review, Some(3)),
            (&Member::Seat, None, None),
        ]
    );
    let early = journals::journal(vec![
        (
            EventType::EffectRequested,
            serde_json::json!({"effect_id": "p1", "seat": "panel"}),
        ),
        journals::checkpoint("p1", "c1", serde_json::json!({"member": "a"})),
        (
            EventType::EffectStarted,
            serde_json::json!({"effect_id": "p1", "attempt_id": "c1"}),
        ),
    ]);
    let account = Account::whole("run", &early);
    let started: Vec<_> = account
        .seats()
        .iter()
        .map(|row| (&row.member, row.started.as_ref().map(|start| start.seq)))
        .collect();
    assert_eq!(
        started,
        [
            (&Member::Seat, None),
            (&named("a"), Some(3)),
            (&Member::Seat, Some(3))
        ]
    );
}

/// A member's row opened after its attempt started takes that start as
/// its last start, as its seat's row holds it.
#[test]
fn a_member_s_row_takes_its_attempt_s_last_start() {
    let account = Account::whole("run", &journals::panel());
    let since: Vec<_> = account
        .seats()
        .iter()
        .map(|row| (&row.member, row.since))
        .collect();
    assert_eq!(
        since,
        [
            (&Member::Seat, None),
            (&Member::Seat, Some(3)),
            (&named("a"), Some(3)),
            (&named("b"), Some(3)),
            (&Member::Seat, None),
        ]
    );
}

/// A run's rows are its account's however its events are carried: each
/// split of each journal reads as the journal read whole.
#[test]
fn rows_carried_over_any_split_are_the_rows_read_whole() {
    let committed = crate::committed_journals::committed_journals();
    let committed = committed.into_iter().map(|(path, events)| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        (name, events)
    });
    let hand_built = journals::journals().into_iter();
    for (name, events) in hand_built
        .map(|(name, events)| (name.to_string(), events))
        .chain(committed)
    {
        let whole = Account::whole("run", &events);
        // Every split of a hand-built journal; a committed one's every
        // seventh, which still falls inside each of its seats.
        let step = if events.len() > 20 { 7 } else { 1 };
        for split in (0..=events.len()).step_by(step) {
            let (head, tail) = events.split_at(split);
            let carried = Account::whole("run", head).onto(tail).account();
            assert_eq!(carried.seats(), whole.seats(), "{name} split at {split}");
            let kept = (carried.seats_kept(), whole.seats_kept());
            assert_eq!(kept.0, kept.1, "{name} split at {split}");
        }
    }
}

/// The words a panel member's finish pins its outcome by, and no other.
#[test]
fn a_member_s_finish_pins_only_the_view_s_words() {
    let pinned = ["working", "succeeded", "failed", "indeterminate", "pass"].map(Outcome::named);
    assert_eq!(
        pinned,
        [
            Some(Outcome::Working),
            Some(Outcome::Succeeded),
            Some(Outcome::Failed),
            Some(Outcome::Indeterminate),
            None,
        ]
    );
}

/// A start naming no attempt opens no site: its provider is its
/// participant row's, as it always was, and the site reading opens
/// nothing for it (decision 0089 ruling 7).
#[test]
fn a_start_naming_no_attempt_opens_no_site() {
    let run = |provenance: serde_json::Value| {
        let events = journals::journal(vec![
            (
                EventType::EffectRequested,
                serde_json::json!({"effect_id": "x", "seat": "s"}),
            ),
            (
                EventType::EffectStarted,
                serde_json::json!({"effect_id": "x", "provenance": provenance}),
            ),
        ]);
        Account::whole("run", &events)
    };
    let account = run(serde_json::json!([{"member": null, "provider": "anthropic"}]));
    assert_eq!(account.sites(), []);
    assert_eq!(account.seats().len(), 1);
    assert_eq!(
        account.seats()[0]
            .provider
            .as_ref()
            .map(|(_, provider)| provider),
        Some(&Provider::Named("anthropic".to_string()))
    );
    // A start naming neither an attempt nor a provider leaves the
    // participant's provider none, and opens no site either.
    let account = run(serde_json::json!([{"member": null}]));
    assert_eq!(account.sites(), []);
    assert_eq!(
        account.seats()[0]
            .provider
            .as_ref()
            .map(|(_, provider)| provider),
        Some(&Provider::Unnamed)
    );
}

/// A member's tag keys its site's row: the seat's own is none, a named
/// member's is its name.
#[test]
fn a_member_s_tag_keys_its_row() {
    assert_eq!(Member::Seat.tag(), None);
    assert_eq!(Member::Named("m".to_string()).tag(), Some("m"));
}

/// A site's row keeps the rule brokkr-core's reading gives its site, not
/// its own participant's turns: the row follows the reading as each
/// checkpoint lands (decision 0089 ruling 7).
#[test]
fn a_site_row_s_metering_is_the_site_reading_s() {
    let run = |steps: Vec<(EventType, serde_json::Value)>| {
        let mut events = vec![
            (
                EventType::EffectRequested,
                serde_json::json!({"effect_id": "x", "seat": "s"}),
            ),
            (
                EventType::EffectStarted,
                serde_json::json!({"effect_id": "x", "attempt_id": "a",
                    "provenance": [{"member": null, "provider": "anthropic"}]}),
            ),
        ];
        events.extend(steps);
        Account::whole("run", &journals::journal(events))
    };
    let turn = |record: serde_json::Value| {
        (
            EventType::EffectCheckpointed,
            serde_json::json!({"effect_id": "x", "attempt_id": "a", "checkpoint": record}),
        )
    };
    let account = run(vec![turn(
        serde_json::json!({"step": "seat-turn", "input_tokens": 10}),
    )]);
    let row = account
        .seats()
        .iter()
        .find(|row| row.site.is_some())
        .unwrap();
    assert_eq!(row.metering, Metering::Turns);
    let account = run(vec![
        turn(serde_json::json!({"step": "seat-turn", "input_tokens": 10})),
        turn(serde_json::json!({"step": "claude-session-finished", "output_tokens": 3})),
        turn(serde_json::json!({"step": "session-started", "session_id": "s"})),
    ]);
    let row = account
        .seats()
        .iter()
        .find(|row| row.site.is_some())
        .unwrap();
    assert_eq!(row.metering, Metering::Settled);
}

/// A start naming an attempt and member already started opens a second
/// site row: each keeps its own start's facts and the site reading's rule,
/// and the two rows are two sites, not one (decision 0089 ruling 7).
#[test]
fn a_reopened_attempt_opens_two_site_rows() {
    let started = || {
        (
            EventType::EffectStarted,
            serde_json::json!({"effect_id": "x", "attempt_id": "a",
                "provenance": [{"member": null, "provider": "anthropic"}]}),
        )
    };
    let turn = |record: serde_json::Value| {
        (
            EventType::EffectCheckpointed,
            serde_json::json!({"effect_id": "x", "attempt_id": "a", "checkpoint": record}),
        )
    };
    let events = journals::journal(vec![
        (
            EventType::EffectRequested,
            serde_json::json!({"effect_id": "x", "seat": "s"}),
        ),
        started(),
        turn(serde_json::json!({"step": "seat-turn"})),
        (
            EventType::EffectFailed,
            serde_json::json!({"effect_id": "x", "attempt_id": "a"}),
        ),
        started(),
        turn(serde_json::json!({"step": "seat-turn", "input_tokens": 10})),
    ]);
    let account = Account::whole("run", &events);
    let rows: Vec<&SeatRow> = account
        .seats()
        .iter()
        .filter(|row| row.site.is_some())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter().map(|row| row.site).collect::<Vec<_>>(),
        [Some(0), Some(1)]
    );
    assert_eq!(
        rows.iter().map(|row| row.metering).collect::<Vec<_>>(),
        [Metering::Session, Metering::Turns]
    );
}

/// A journal step: its event, payload and stamp.
type Step = (EventType, serde_json::Value, &'static str);

/// The run's `work` phase, entered at its first second.
fn work() -> Step {
    (
        EventType::PhaseEntered,
        json!({"phase": "work"}),
        "2026-01-01T00:00:00Z",
    )
}

/// Attempt `a` of `fx` started under `provenance` at `at`.
fn starts(provenance: serde_json::Value, at: &'static str) -> Step {
    (
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a", "provenance": provenance}),
        at,
    )
}

/// `fx` asked by the `worker` in the `work` phase at `at`.
fn asks(at: &'static str) -> Step {
    (
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "worker", "phase": "work"}),
        at,
    )
}

/// A checkpoint of `fx`'s attempt `a` recording `record` at `at`.
fn records(record: serde_json::Value, at: &'static str) -> Step {
    (
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "attempt_id": "a", "checkpoint": record}),
        at,
    )
}

/// The first records of a run whose checkpoint lands before its effect's
/// request: `work` entered, attempt `a` started under member `m`'s
/// anthropic provider, `record` at the second second, and the request at
/// the third.
fn early_records(record: serde_json::Value) -> Vec<Step> {
    early_run(records(record, "2026-01-01T00:00:02Z"))
}

/// `record` before its effect's request, after the same `work` phase and
/// provider-bearing start, and the request at the third second.
fn early_run(record: Step) -> Vec<Step> {
    vec![
        work(),
        starts(
            json!([{"member": "m", "provider": "anthropic"}]),
            "2026-01-01T00:00:01Z",
        ),
        record,
        asks("2026-01-01T00:00:03Z"),
    ]
}

/// A site's facts as the kept rows and the whole reading state them: its
/// attempt and member, its start in milliseconds, its phase, provider,
/// model and metering rule.
type SiteKey = (
    String,
    Option<String>,
    i64,
    Option<String>,
    String,
    Option<String>,
    Metering,
);

/// The facts [`SiteKey`] names of `site`.
fn site_facts(site: &crate::summary::Site) -> SiteKey {
    (
        site.attempt_id.clone(),
        site.member.clone(),
        site.at,
        site.phase.clone(),
        site.provider.clone(),
        site.model.clone(),
        site.metering,
    )
}

/// `account`'s one site against the whole reading of `events`, and its
/// facts against `expected`.
fn assert_site(account: &Account, events: &[EventEnvelope], expected: SiteKey) {
    let read = crate::summary::sites(events);
    let kept = account.sites();
    assert_eq!(kept.len(), 1);
    assert_eq!(site_facts(&kept[0]), site_facts(&read[0]));
    assert_eq!(site_facts(&kept[0]), expected);
}

/// The one site row a request opened.
fn the_site(account: &Account) -> &SeatRow {
    account
        .seats()
        .iter()
        .find(|row| row.site.is_some())
        .expect("a request opens the site its start named")
}

/// The facts of `member` among `account`'s participants.
fn the_member(account: &Account, member: &str) -> SeatFacts {
    facts(account.seats())
        .into_iter()
        .find(|facts| facts.member == named(member))
        .expect("the member's facts")
}

/// A provider-bearing start that lands before its effect is asked is
/// reconciled when the request lands, as main's walk reads it: its site
/// row opens, with its own provider.
#[test]
fn a_start_before_its_request_keeps_its_site_row() {
    use crate::summary::test_support::journal;
    let events = journal(&[
        work(),
        starts(
            json!([{"member": "m", "provider": "anthropic"}]),
            "2026-01-01T00:00:01Z",
        ),
        asks("2026-01-01T00:00:02Z"),
        records(
            json!({"member": "m", "step": "seat-turn"}),
            "2026-01-01T00:00:03Z",
        ),
    ]);
    let account = Account::whole("run", &events);
    let site = the_site(&account);
    assert_eq!(site.member, Member::Named("m".to_string()));
    assert_eq!(
        site.provider,
        Some((2, Provider::Named("anthropic".to_string())))
    );
}

/// A checkpoint that lands after its attempt's start but before the
/// effect's request still dates the site the request opens: the site keeps
/// the model and metering rule its checkpoint read, and the participant its
/// tokens and turn (review 753s4s3, M1). The record's order no kept row
/// represents exactly, so the head is withheld and the run is read whole
/// (decision 0089 ruling 8).
#[test]
fn a_checkpoint_before_its_request_keeps_its_site_facts() {
    use crate::summary::test_support::journal;
    let events = journal(&early_records(
        json!({"member": "m", "step": "seat-turn", "model": "opus", "input_tokens": 10}),
    ));
    let account = Account::whole("run", &events);
    let site = the_site(&account);
    assert_eq!(site.site_model.as_deref(), Some("opus"));
    assert_eq!(site.metering, Metering::Turns);
    let member = the_member(&account, "m");
    assert_eq!(member.model.as_deref(), Some("opus"));
    assert_eq!(
        member.usage,
        Some(TokenUsage {
            input_tokens: Some(10),
            total_tokens: Some(10),
            ..TokenUsage::default()
        })
    );
    assert_eq!(member.provider, provider("anthropic"));
    assert!(
        !account.seats_kept(),
        "a record before its request keeps no seat head"
    );
}

/// A terminal of a start whose effect was never asked cannot make its rows
/// current: the site waits for the request that would replay both, so the
/// writer keeps no seat head and a reader falls back to the run whole
/// (review 753s4s3, M2). The request, once it lands, replays the terminal
/// too, so the site is represented and concluded, but the record's order
/// still keeps no head (decision 0089 ruling 8).
#[test]
fn a_terminated_unrequested_start_keeps_its_rows_unkept() {
    use crate::summary::test_support::journal;
    let start = starts(
        json!([{"member": "m", "provider": "anthropic"}]),
        "2026-01-01T00:00:01Z",
    );
    let failed = (
        EventType::EffectFailed,
        json!({"effect_id": "fx", "attempt_id": "a"}),
        "2026-01-01T00:00:02Z",
    );
    let before = journal(&[work(), start.clone(), failed.clone()]);
    let account = Account::whole("run", &before);
    assert_eq!(
        account
            .seats()
            .iter()
            .filter(|row| row.site.is_some())
            .count(),
        0
    );
    assert_eq!(crate::summary::sites(&before).len(), 1);
    assert!(
        !account.seats_kept(),
        "a site no request replayed is not represented as current"
    );
    let after = journal(&[work(), start, failed, asks("2026-01-01T00:00:03Z")]);
    let account = Account::whole("run", &after);
    assert!(
        !account.seats_kept(),
        "a terminal before its request keeps no seat head"
    );
    assert_eq!(the_member(&account, "m").outcome, Outcome::Failed);
}

/// A run whose checkpoint lands before its effect's request keeps the
/// site's facts — its start's milliseconds, its keys, its provider, model
/// and metering rule — but no seat head: the checkpoint's order is no
/// kept row's, so every participant readout reads the run whole (review
/// 753s4s3, M1; decision 0089 rulings 4, 7 and 8).
#[test]
fn a_checkpoint_before_and_after_its_request_keeps_site_facts_no_head() {
    use crate::summary::test_support::journal;
    let mut steps = early_records(
        json!({"member": "m", "step": "seat-turn", "turn": 1, "tool": "Read",
               "model": "opus", "input_tokens": 10}),
    );
    steps.push(records(
        json!({"member": "m", "step": "seat-turn", "turn": 2, "tool": "Write"}),
        "2026-01-01T00:00:04Z",
    ));
    let events = journal(&steps);
    let account = Account::whole("run", &events);
    assert!(
        !account.seats_kept(),
        "the checkpoint landed before its request"
    );
    assert_site(
        &account,
        &events,
        (
            "a".to_string(),
            Some("m".to_string()),
            1_767_225_601_000,
            Some("work".to_string()),
            "anthropic".to_string(),
            Some("opus".to_string()),
            Metering::Turns,
        ),
    );
    // The head is withheld for the checkpoint alone, with no start before
    // it: the condition is the record's landing, not the start's.
    let only_checkpoint = journal(&[
        work(),
        records(
            json!({"member": "m", "step": "seat-turn", "input_tokens": 10}),
            "2026-01-01T00:00:02Z",
        ),
        asks("2026-01-01T00:00:03Z"),
    ]);
    assert!(!Account::whole("run", &only_checkpoint).seats_kept());
    // A record that is no participant's — a transition, even one naming
    // the effect — keeps the head: only a start, checkpoint or terminal
    // withholds it.
    let other = journal(&[
        (
            EventType::TransitionDecided,
            json!({"effect_id": "fx"}),
            "2026-01-01T00:00:00Z",
        ),
        asks("2026-01-01T00:00:01Z"),
    ]);
    assert!(Account::whole("run", &other).seats_kept());
}

/// A terminal of attempt `a` at the second second of an early run.
fn terminal(event_type: EventType) -> Step {
    (
        event_type,
        json!({"effect_id": "fx", "attempt_id": "a"}),
        "2026-01-01T00:00:02Z",
    )
}

/// A run whose `event_type`'s terminal of its provider-bearing attempt
/// lands before its effect's request keeps the site's facts — its start's
/// milliseconds, its keys and its metering rule — but no seat head: the
/// whole read reports `outcome`, so every participant readout reads the
/// run whole (decision 0089 rulings 4, 7 and 8).
fn assert_early_terminal(event_type: EventType, outcome: Outcome) {
    let journal = crate::summary::test_support::journal;
    let events = journal(&early_run(terminal(event_type)));
    let account = Account::whole("run", &events);
    assert!(
        !account.seats_kept(),
        "the terminal landed before its request"
    );
    assert_eq!(the_member(&account, "m").outcome, outcome);
    assert_site(
        &account,
        &events,
        (
            "a".to_string(),
            Some("m".to_string()),
            1_767_225_601_000,
            Some("work".to_string()),
            "anthropic".to_string(),
            None,
            Metering::Session,
        ),
    );
    // The head is withheld for the terminal alone, with no start before it.
    let only_terminal = journal(&[work(), terminal(event_type), asks("2026-01-01T00:00:03Z")]);
    assert!(!Account::whole("run", &only_terminal).seats_kept());
}

/// A run whose terminal lands before its effect's request keeps the site's
/// facts but no seat head: the terminal's order is no kept row's, so every
/// participant readout reads the run whole (review 753s4s3, M2; decision
/// 0089 rulings 4, 7 and 8).
#[test]
fn a_terminal_before_its_request_keeps_site_facts_no_head() {
    assert_early_terminal(EventType::EffectFailed, Outcome::Failed);
}

/// A run whose indeterminate terminal lands before its effect's request
/// keeps the site's facts but no seat head: the whole read reports the
/// attempt indeterminate, so every participant readout reads the run whole
/// (decision 0089 rulings 4 and 8).
#[test]
fn an_indeterminate_before_its_request_keeps_site_facts_no_head() {
    assert_early_terminal(EventType::EffectIndeterminate, Outcome::Indeterminate);
}

/// A providerless start before its request still updates its participant:
/// the later start states the participant's provider as none, while the
/// earlier site keeps the provider key its own start set (review 753s4s3,
/// M3).
#[test]
fn a_providerless_early_restart_updates_the_participant() {
    use crate::summary::test_support::journal;
    let events = journal(&[
        work(),
        starts(
            json!([{"member": "m", "provider": "anthropic"}]),
            "2026-01-01T00:00:01Z",
        ),
        starts(
            json!([{"member": "m", "provider": null}]),
            "2026-01-01T00:00:02Z",
        ),
        asks("2026-01-01T00:00:03Z"),
    ]);
    let account = Account::whole("run", &events);
    assert_eq!(
        the_site(&account).site_provider.as_deref(),
        Some("anthropic")
    );
    assert_eq!(the_member(&account, "m").provider, Some(Provider::Unnamed));
}

/// A record that is not a start is never deferred as one, whatever its
/// payload names: the request that asks its effect opens no site for it.
#[test]
fn a_record_that_is_not_a_start_is_not_deferred() {
    use crate::summary::test_support::journal;
    let events = journal(&[
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "provenance": [{"member": "m", "provider": "anthropic"}],
                   "checkpoint": {"member": "m", "step": "seat-turn"}}),
            "2026-01-01T00:00:00Z",
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "worker", "phase": "work"}),
            "2026-01-01T00:00:01Z",
        ),
    ]);
    let account = Account::whole("run", &events);
    assert_eq!(
        account
            .seats()
            .iter()
            .filter(|row| row.site.is_some())
            .count(),
        0
    );
}

/// A start held for one attempt awaits no other attempt's record: the
/// checkpoint of another attempt is not replayed into a row of its own,
/// though the run keeps no seat head for the record's early landing
/// (decision 0089 rulings 4 and 8).
#[test]
fn a_held_start_awaits_no_other_attempt() {
    use crate::summary::test_support::journal;
    let events = journal(&[
        work(),
        starts(
            json!([{"member": "m", "provider": "anthropic"}]),
            "2026-01-01T00:00:01Z",
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "b",
                   "checkpoint": {"member": "m", "step": "seat-turn"}}),
            "2026-01-01T00:00:02Z",
        ),
        asks("2026-01-01T00:00:03Z"),
    ]);
    let account = Account::whole("run", &events);
    assert!(!account.seats_kept());
    assert_eq!(the_site(&account).attempt_id.as_deref(), Some("a"));
    assert!(account
        .seats()
        .iter()
        .all(|row| row.attempt_id.as_deref() != Some("b")));
}

/// A start whose stamp does not parse states no provider on its rows, as
/// brokkr-core's site reading ignores it; before its effect's request it
/// also opens no site, though it names its attempt.
#[test]
fn an_unreadable_start_states_no_provider() {
    use crate::summary::test_support::journal;
    let events = journal(&[
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "worker", "phase": "work"}),
            "2026-01-01T00:00:00Z",
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "provenance": [{"member": "m", "provider": "anthropic"}]}),
            "not a stamp",
        ),
    ]);
    let read = facts(Account::whole("run", &events).seats());
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].provider, None);
    // An unreadable start before its request names its attempt and still
    // opens no site: the provider-bearing reading needs a readable stamp.
    let early = journal(&[
        work(),
        starts(
            json!([{"member": "m", "provider": "anthropic"}]),
            "not a stamp",
        ),
        asks("2026-01-01T00:00:02Z"),
    ]);
    let account = Account::whole("run", &early);
    assert!(account.sites().is_empty());
    assert_eq!(
        account
            .seats()
            .iter()
            .filter(|row| row.site.is_some())
            .count(),
        0
    );
    // The live block opens the early start's attempt row, but the request
    // replays no start into it: the row takes no start's stamp or phase,
    // as an unreadable start states neither.
    assert_eq!(account.seats().len(), 2);
    let attempt = account
        .seats()
        .iter()
        .find(|row| row.attempt_id.as_deref() == Some("a"))
        .expect("the live start's row");
    assert_eq!(attempt.started, None);
    assert_eq!(attempt.phase, None);
    assert!(!account.seats_kept());
}

/// A re-opened participant's later session record moves the earlier site's
/// rule: the carried account's site and seat row read as the run read whole
/// (decision 0089 ruling 7).
#[test]
fn a_reopened_session_moves_the_earlier_site_s_rule() {
    use crate::summary::test_support::journal;
    let steps = journal(&[
        (
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            "2026-01-01T00:00:00Z",
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "worker", "phase": "work"}),
            "2026-01-01T00:00:01Z",
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "provenance": [{"member": "m", "provider": "anthropic"}]}),
            "2026-01-01T00:00:02Z",
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "checkpoint": {"member": "m", "step": "seat-turn", "input_tokens": 10}}),
            "2026-01-01T00:00:02Z",
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "checkpoint": {"member": "m", "step": "claude-session-finished",
                                  "output_tokens": 3}}),
            "2026-01-01T00:00:03Z",
        ),
        (
            EventType::EffectFailed,
            json!({"effect_id": "fx", "attempt_id": "a"}),
            "2026-01-01T00:00:04Z",
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "provenance": [{"member": "m", "provider": "anthropic"}]}),
            "2026-01-01T00:00:05Z",
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "checkpoint": {"member": "m", "step": "claude-session-finished",
                                  "output_tokens": 4}}),
            "2026-01-01T00:00:06Z",
        ),
    ]);
    let whole = Account::whole("run", &steps);
    let mut carried = Account::empty("run");
    for event in &steps {
        carried = carried.onto(std::slice::from_ref(event)).account();
    }
    let rules = |account: &Account| -> Vec<Metering> {
        account.sites().iter().map(|site| site.metering).collect()
    };
    assert_eq!(rules(&carried), rules(&whole));
    assert_eq!(rules(&whole), [Metering::Turns, Metering::Session]);
    let rows = |account: &Account| -> Vec<(Option<u64>, Metering)> {
        account
            .seats()
            .iter()
            .filter(|row| row.site.is_some())
            .map(|row| (row.site, row.metering))
            .collect()
    };
    assert_eq!(rows(&carried), rows(&whole));
    assert_eq!(rows(&whole)[0].1, Metering::Turns);
}

/// Decision 0075 ruling 2, the controller's rulings R22 item 3 and R24: a
/// checkpoint transcript of a kind in the grammar no reader knows
/// (`trellis-trail`) is the seat's latest reference, kept as recorded and
/// never replaced by the earlier reference of a kind a reader knows, every
/// other fact of the row reads as it does for a known kind, and the kept
/// row reads back from its data.
#[test]
fn a_transcript_kind_no_reader_knows_is_kept_as_recorded_and_the_rest_reads() {
    let mut events = journals::retried();
    let last = (events.iter_mut().rev())
        .find(|event| event.payload.pointer("/checkpoint/transcript").is_some())
        .unwrap();
    last.payload["checkpoint"]["transcript"]["kind"] = json!("trellis-trail");
    let mut known = facts_of(&journals::retried());
    known[0].transcript.as_mut().unwrap().kind = "trellis-trail".to_string();
    assert_eq!(facts_of(&events), known);
    for row in Account::whole("run", &events).seats() {
        assert_eq!(SeatRow::of_data(row.data()).as_ref(), Some(row));
    }
}

/// One `implement` effect journal from a list of `(attempt_id, checkpoints)`
/// attempts, failing between earlier attempts so later attempts start fresh.
fn implement_attempts(attempts: &[(&str, Vec<serde_json::Value>)]) -> Vec<EventEnvelope> {
    let mut raw = vec![(
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "implement"}),
    )];
    for (idx, (attempt, checkpoints)) in attempts.iter().enumerate() {
        if idx > 0 {
            raw.push((
                EventType::EffectFailed,
                json!({"effect_id": "fx", "attempt_id": attempts[idx - 1].0, "error": "retry"}),
            ));
        }
        raw.push((
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": attempt,
                   "provenance": [{"member": null, "provider": "anthropic"}]}),
        ));
        for record in checkpoints {
            raw.push((
                EventType::EffectCheckpointed,
                json!({"effect_id": "fx", "attempt_id": attempt, "checkpoint": record}),
            ));
        }
    }
    journals::journal(raw)
}

/// Across multiple rows and after `SeatRow` persistence round-trip, a saturated
/// `cache_write_tokens` sum never repopulates cache-write tiers from a later row
/// and matches one-shot `sum_usage`.
#[test]
fn cache_write_tier_overflow_does_not_repopulate_across_rows_or_persistence() {
    let half = i64::MAX as u64;
    let events = implement_attempts(&[
        (
            "a1",
            vec![
                json!({"step": "seat-turn", "turn": 1, "cache_write_tokens": half, "cache_write_5m_tokens": half}),
                json!({"step": "seat-turn", "turn": 2, "cache_write_tokens": half - 1, "cache_write_5m_tokens": half - 1}),
                json!({"step": "seat-turn", "turn": 3, "cache_write_tokens": 3, "cache_write_1h_tokens": 3}),
            ],
        ),
        (
            "a2",
            vec![
                json!({"step": "seat-turn", "turn": 1, "cache_write_tokens": 5, "cache_write_1h_tokens": 5}),
            ],
        ),
    ]);
    let account = Account::whole("run", &events);
    let rows = account.seats();
    let reloaded: Vec<SeatRow> = rows
        .iter()
        .map(|row| SeatRow::of_data(row.data()).expect("row round-trips"))
        .collect();
    for projected in [facts(rows), facts(&reloaded)] {
        let usage = projected[0].usage.as_ref().expect("usage present");
        assert_eq!(usage.cache_write_tokens, Some(u64::MAX));
        assert_eq!(usage.cache_write_5m_tokens, None);
        assert_eq!(usage.cache_write_1h_tokens, None);
    }
}

/// Assert participant facts, per-site `counted` folds, and `seat_costs` all
/// report the same `(cache_write, 5m, 1h)` tuple for `"implement"`.
fn assert_implement_cache_tiers(
    events: &[EventEnvelope],
    expected_write: u64,
    expected_5m: Option<u64>,
    expected_1h: Option<u64>,
) {
    let account = Account::whole("run", events);
    let reloaded: Vec<SeatRow> = account
        .seats()
        .iter()
        .map(|row| SeatRow::of_data(row.data()).expect("row round-trips"))
        .collect();
    let part = facts(account.seats())[0].usage.clone().unwrap();
    assert_eq!(facts(&reloaded)[0].usage.as_ref(), Some(&part));
    let sites = crate::summary::sites(events);
    let by_sites = crate::seat::meter::sum_usage(sites.iter().flat_map(|site| {
        site.metered
            .iter()
            .filter_map(|cp| cp.meter.counted(site.metering, cp.session))
    }))
    .unwrap();
    let (cost_map, _) = crate::seat::seat_costs(events);
    let (row_costs, _) = crate::seat::row::costs(&reloaded);
    assert_eq!(cost_map, row_costs);
    assert_eq!(part, by_sites, "participant usage vs site usage");
    let seat_json = serde_json::to_value(&cost_map["implement"]).unwrap();
    let field_u64 = |k: &str| seat_json.get(k).and_then(serde_json::Value::as_u64);
    assert_eq!(
        (
            field_u64("input_tokens"),
            field_u64("output_tokens"),
            field_u64("cache_read_tokens"),
            field_u64("cache_write_tokens"),
            field_u64("cache_write_5m_tokens"),
            field_u64("cache_write_1h_tokens"),
            field_u64("reasoning_output_tokens"),
        ),
        (
            part.input_tokens,
            part.output_tokens,
            part.cache_read_tokens,
            part.cache_write_tokens,
            part.cache_write_5m_tokens,
            part.cache_write_1h_tokens,
            part.reasoning_output_tokens,
        ),
        "seat_costs usage vs participant usage"
    );
    assert_eq!(
        (
            part.cache_write_tokens,
            part.cache_write_5m_tokens,
            part.cache_write_1h_tokens,
        ),
        (Some(expected_write), expected_5m, expected_1h)
    );
}

fn turn_cp(input: u64, write: u64, tier: Option<(&str, u64)>) -> serde_json::Value {
    let mut cp = json!({
        "step": "seat-turn",
        "turn": 1,
        "input_tokens": input,
        "output_tokens": 1,
        "cache_write_tokens": write
    });
    if let Some((key, value)) = tier {
        cp[key] = json!(value);
    }
    cp
}

fn finish_cp(input: u64, output: u64, extra: &[(&str, u64)]) -> serde_json::Value {
    let mut cp = json!({
        "step": "claude-code-session-finished",
        "input_tokens": input,
        "output_tokens": output
    });
    for (key, value) in extra {
        cp[*key] = json!(value);
    }
    cp
}

/// Multi-attempt settled Claude participants preserve measured cache-write tiers
/// from every attempt's turns rather than dropping earlier attempts behind the
/// last session record, agreeing with `seat_costs` and per-site folds.
#[test]
fn multi_attempt_settled_claude_participant_preserves_all_attempts_cache_tiers() {
    let events = implement_attempts(&[
        (
            "a1",
            vec![
                turn_cp(100, 40, Some(("cache_write_5m_tokens", 40))),
                finish_cp(
                    100,
                    10,
                    &[("cache_write_tokens", 40), ("cache_write_5m_tokens", 40)],
                ),
            ],
        ),
        (
            "a2",
            vec![
                turn_cp(120, 5, Some(("cache_write_1h_tokens", 5))),
                finish_cp(
                    120,
                    20,
                    &[("cache_write_tokens", 5), ("cache_write_1h_tokens", 5)],
                ),
            ],
        ),
    ]);
    assert_implement_cache_tiers(&events, 45, Some(40), Some(5));
}

/// A `session-started` checkpoint carrying token counters still records
/// `session_id` for a working seat, but never meters tokens on either the
/// participant projection or `seat_costs`.
#[test]
fn session_started_checkpoint_never_meters_tokens_across_surfaces() {
    let events = implement_attempts(&[(
        "a1",
        vec![json!({"step": "session-started", "session_id": "s-1", "input_tokens": 10})],
    )]);
    let account = Account::whole("run", &events);
    let projected = facts(account.seats());
    assert_eq!(projected[0].session_id.as_deref(), Some("s-1"));
    assert_eq!(projected[0].usage, None);

    let (from_journal, _) = crate::seat::seat_costs(&events);
    let (from_rows, _) = crate::seat::row::costs(account.seats());
    assert_eq!(from_journal, from_rows);
    let seat_json = serde_json::to_value(&from_journal["implement"]).unwrap();
    assert_eq!(seat_json["input_tokens"], "not reported");
}

/// On a mixed-source retry where attempt 1 turns omit cache-write tiers and
/// its finishing checkpoint measures them while attempt 2 turns report 1h
/// tiers, participant facts, per-site `counted` folds, and `seat_costs` all
/// preserve both measured tiers (`40` 5m + `15` 1h = `55`).
fn finish_5m_40() -> serde_json::Value {
    finish_cp(
        100,
        10,
        &[("cache_write_tokens", 40), ("cache_write_5m_tokens", 40)],
    )
}

fn assert_retry_with_attempt_one(a1: Vec<serde_json::Value>) {
    let events = implement_attempts(&[
        ("a1", a1),
        (
            "a2",
            vec![
                turn_cp(120, 15, Some(("cache_write_1h_tokens", 15))),
                finish_cp(120, 20, &[]),
            ],
        ),
    ]);
    assert_implement_cache_tiers(&events, 55, Some(40), Some(15));
}

#[test]
fn mixed_source_retry_cache_tiers_match_across_participant_site_and_costs() {
    assert_retry_with_attempt_one(vec![turn_cp(100, 40, None), finish_5m_40()]);
}

/// Single-attempt settled Claude seats select `Metering::SettledTiers` iff no
/// deduplicated turn carried tiers and the finishing checkpoint's tier-backed
/// `cache_write_tokens` either supplies missing turn writes or matches them
/// exactly (including across repeated assistant rows and `SeatRow` persistence).
#[test]
fn single_attempt_settled_tiers_rules_and_mismatches_hold_across_surfaces() {
    let finish_5m = finish_cp(
        100,
        10,
        &[("cache_write_tokens", 40), ("cache_write_5m_tokens", 40)],
    );
    let cases = [
        (
            // Untiered turn (40) + finish (40, 5m: 40) -> SettledTiers.
            vec![turn_cp(100, 40, None), finish_5m.clone()],
            Metering::SettledTiers,
            (40, Some(40), None),
        ),
        (
            // Mismatched finish (turn 100 vs finish 40) -> stays Settled, keeps 100.
            vec![turn_cp(100, 100, None), finish_5m.clone()],
            Metering::Settled,
            (100, None, None),
        ),
        (
            // Turn with no cache writes + finish (40, 5m: 40) -> SettledTiers.
            vec![
                json!({"step": "seat-turn", "turn": 1, "input_tokens": 100, "output_tokens": 1}),
                finish_5m.clone(),
            ],
            Metering::SettledTiers,
            (40, Some(40), None),
        ),
        (
            // Turn already has 1h tier -> stays Settled, keeps turn's 1h tier.
            vec![
                turn_cp(100, 40, Some(("cache_write_1h_tokens", 40))),
                finish_5m,
            ],
            Metering::Settled,
            (40, None, Some(40)),
        ),
    ];
    for (checkpoints, expected_rule, (write, w5m, w1h)) in cases {
        let events = implement_attempts(&[("a1", checkpoints)]);
        let account = Account::whole("run", &events);
        assert_eq!(account.sites()[0].metering, expected_rule);
        assert_eq!(crate::summary::sites(&events)[0].metering, expected_rule);
        let reloaded: Vec<SeatRow> = account
            .seats()
            .iter()
            .map(|row| SeatRow::of_data(row.data()).expect("row round-trips"))
            .collect();
        assert_eq!(facts(&reloaded)[0].usage, facts(account.seats())[0].usage);
        assert_implement_cache_tiers(&events, write, w5m, w1h);
    }
    // Repeated Claude assistant row does not break incremental vs settled `SettledTiers`.
    let repeated = implement_attempts(&[(
        "a1",
        vec![
            turn_cp(100, 40, None),
            turn_cp(100, 40, None),
            finish_cp(
                100,
                10,
                &[("cache_write_tokens", 40), ("cache_write_5m_tokens", 40)],
            ),
        ],
    )]);
    let account = Account::whole("run", &repeated);
    assert_eq!(account.sites()[0].metering, Metering::SettledTiers);
    assert_eq!(
        crate::summary::sites(&repeated)[0].metering,
        Metering::SettledTiers
    );
    assert_implement_cache_tiers(&repeated, 40, Some(40), None);
}

/// On a retry where attempt 1 is finish-only (`40` writes in 5m) and attempt 2
/// has a turn (`15` writes in 1h) plus a finish with output, participant facts,
/// per-site folds, and `seat_costs` all report `(55, Some(40), Some(15))`.
#[test]
fn finish_only_attempt_plus_turn_retry_agrees_across_participant_site_and_costs() {
    assert_retry_with_attempt_one(vec![finish_5m_40()]);
}

/// A valid 0.16.1 journal with no metered turn, a custom `usage-reported`
/// checkpoint carrying `input_tokens: 100`, and a result without usage keeps
/// `100` across `Meter::of`, journal-fold `seat_costs`, and persisted
/// `seat_summary` rows, while `session-started` remains excluded.
#[test]
fn legacy_usage_reported_checkpoint_preserved_while_session_started_excluded() {
    let custom = json!({"step": "usage-reported", "input_tokens": 100});
    assert_eq!(
        Meter::of(&custom).usage().and_then(|u| u.input_tokens),
        Some(100)
    );
    let events = journals::journal(vec![
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1",
                   "provenance": [{"member": null, "provider": "anthropic"}]}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1",
                   "checkpoint": {"step": "session-started", "session_id": "s-1", "input_tokens": 10}}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": custom}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "attempt_id": "a1",
                   "result": {"result": "complete", "input_tokens": 120}}),
        ),
    ]);
    let account = Account::whole("run", &events);
    let reloaded: Vec<SeatRow> = account
        .seats()
        .iter()
        .map(|row| SeatRow::of_data(row.data()).expect("row round-trips"))
        .collect();
    let (from_journal, _) = crate::seat::seat_costs(&events);
    let (from_rows, _) = crate::seat::row::costs(&reloaded);
    assert_eq!(from_journal, from_rows);
    let seat_json = serde_json::to_value(&from_journal["implement"]).unwrap();
    assert_eq!(seat_json["input_tokens"], 100);
}

/// An interleaved late finish for `a1` arriving after `a2` starts stays
/// attributed to `a1` across participant facts, sites, journal `seat_costs`,
/// and reloaded `seat_summary` costs (`(55, Some(40), Some(15))`).
#[test]
fn interleaved_late_finish_agrees_across_participant_site_and_costs() {
    let prov = json!([{"member": null, "provider": "anthropic"}]);
    let start = |a: &str| {
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": a, "provenance": prov}),
        )
    };
    let cp = |a: &str, c| {
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": a, "checkpoint": c}),
        )
    };
    let events = journals::journal(vec![
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement"}),
        ),
        start("a1"),
        cp("a1", turn_cp(100, 40, None)),
        start("a2"),
        cp("a2", turn_cp(120, 15, Some(("cache_write_1h_tokens", 15)))),
        cp("a1", finish_5m_40()),
        cp("a2", finish_cp(120, 20, &[])),
    ]);
    assert_implement_cache_tiers(&events, 55, Some(40), Some(15));
}

/// When a retry (`a2`) repeats the exact same turn counts as `a1`, per-attempt
/// deduplication preserves `a2`'s writes so participant facts, sites, journal
/// `seat_costs`, and reloaded `seat_summary` costs all report `(80, Some(40), None)`.
#[test]
fn retry_repeating_first_attempt_turn_agrees_across_participant_site_and_costs() {
    let events = implement_attempts(&[
        ("a1", vec![turn_cp(100, 40, None), finish_5m_40()]),
        ("a2", vec![turn_cp(100, 40, None), finish_cp(100, 20, &[])]),
    ]);
    assert_implement_cache_tiers(&events, 80, Some(40), None);
}

fn round_trip_rows(events: &[EventEnvelope]) -> Vec<SeatRow> {
    Account::whole("run", events)
        .seats()
        .iter()
        .map(|row| SeatRow::of_data(row.data()).expect("row round-trips"))
        .collect()
}

fn assert_unsited(events: &[EventEnvelope], want: (u64, u64, Option<u64>, Option<u64>)) {
    let reloaded = round_trip_rows(events);
    let seat = facts(&reloaded);
    let u = seat[0].usage.as_ref().unwrap();
    let expected = (Some(want.0), Some(want.1), want.2, want.3);
    assert_eq!(
        (
            u.output_tokens,
            u.cache_write_tokens,
            u.cache_write_5m_tokens,
            u.cache_write_1h_tokens
        ),
        expected
    );
    let (journal_costs, _) = crate::seat::seat_costs(events);
    let (row_costs, _) = crate::seat::row::costs(&reloaded);
    assert_eq!(journal_costs, row_costs);
    let j = serde_json::to_value(&journal_costs["implement"]).unwrap();
    let u64_of = |k: &str| j.get(k).and_then(serde_json::Value::as_u64);
    assert_eq!(
        (
            u64_of("output_tokens"),
            u64_of("cache_write_tokens"),
            u64_of("cache_write_5m_tokens"),
            u64_of("cache_write_1h_tokens")
        ),
        expected
    );
}

/// Reopening the same `attempt_id` opens a fresh generation across participant
/// facts, sites, journal `seat_costs`, and reloaded `seat_summary` rows so
/// identical turns across openings sum instead of deduplicating together.
#[test]
fn reopened_same_attempt_id_agrees_across_participant_site_and_costs() {
    let prov = json!([{"member": null, "provider": "anthropic"}]);
    let start_ev = |with_prov: bool| {
        let p = if with_prov {
            json!({"effect_id": "fx", "attempt_id": "a1", "provenance": prov})
        } else {
            json!({"effect_id": "fx", "attempt_id": "a1"})
        };
        (EventType::EffectStarted, p)
    };
    let req = || {
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement"}),
        )
    };
    let fail = || {
        (
            EventType::EffectFailed,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        )
    };
    let cp = |c| {
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": c}),
        )
    };
    let build = |with_prov: bool, tail: Option<serde_json::Value>| {
        let mut steps = vec![
            req(),
            start_ev(with_prov),
            cp(turn_cp(100, 40, None)),
            fail(),
            start_ev(with_prov),
            cp(turn_cp(100, 40, None)),
        ];
        if let Some(finish) = tail {
            steps.push(cp(finish));
        }
        journals::journal(steps)
    };
    assert_implement_cache_tiers(&build(true, Some(finish_cp(100, 10, &[]))), 80, None, None);
    assert_implement_cache_tiers(&build(true, Some(finish_5m_40())), 80, Some(40), None);
    assert_unsited(&build(false, None), (2, 80, None, None));
    assert_unsited(
        &build(false, Some(finish_5m_40())),
        (11, 80, Some(40), None),
    );

    // Reopened attempt with two finishing records moves the finishing session flag off opening 1.
    for with_prov in [true, false] {
        let two_fin = journals::journal(vec![
            req(),
            start_ev(with_prov),
            cp(finish_5m_40()),
            fail(),
            start_ev(with_prov),
            cp(turn_cp(120, 15, Some(("cache_write_1h_tokens", 15)))),
            cp(finish_cp(120, 20, &[("reasoning_output_tokens", 3)])),
        ]);
        if with_prov {
            assert_implement_cache_tiers(&two_fin, 15, None, Some(15));
        } else {
            assert_unsited(&two_fin, (20, 15, None, Some(15)));
        }
    }

    // Pre-start turn before first sited start sums 80; before providerless start dedups to 40.
    for (with_prov, want_out, want_w) in [(true, 2, 80), (false, 1, 40)] {
        let pre = journals::journal(vec![
            req(),
            cp(turn_cp(100, 40, None)),
            start_ev(with_prov),
            cp(turn_cp(100, 40, None)),
        ]);
        assert_unsited(&pre, (want_out, want_w, None, None));
    }

    // Invalid per-turn tier split (5m > cache_write) is dropped per record across all surfaces.
    let bad_split = implement_attempts(&[(
        "a1",
        vec![
            turn_cp(100, 10, Some(("cache_write_5m_tokens", 20))),
            turn_cp(120, 20, None),
        ],
    )]);
    assert_implement_cache_tiers(&bad_split, 30, None, None);
}

/// A late `session-started` arriving after `claude-code-session-finished` on
/// the same opening updates `session_id` without dropping the finishing
/// record's `SettledTiers` meter or `last_attempt_cost`.
#[test]
fn late_session_started_after_finish_preserves_settled_tiers_and_cost() {
    let mut finish = finish_5m_40();
    finish["total_cost_usd"] = json!(0.5);
    finish["session_id"] = json!("s-1");
    let events = implement_attempts(&[(
        "a1",
        vec![
            turn_cp(100, 40, None),
            finish,
            json!({"step": "session-started", "session_id": "s-2"}),
        ],
    )]);
    assert_implement_cache_tiers(&events, 40, Some(40), None);
    let reloaded = round_trip_rows(&events);
    let seat = &facts(&reloaded)[0];
    assert_eq!(seat.last_attempt_cost, Some(0.5));
    assert_eq!(seat.session_id.as_deref(), Some("s-2"));
}

mod v9_sessions;
