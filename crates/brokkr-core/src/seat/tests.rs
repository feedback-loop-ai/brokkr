use super::meter::{counted, once, sum_usage, Meter, Metering, OpeningTracker};
use super::*;
use serde_json::json;

/// A usage's six figures in its fields' order: input, output, cache
/// read, cache write, reasoning output, total.
type Figures = [Option<u64>; 6];

fn figures(usage: Option<TokenUsage>) -> Option<Figures> {
    usage.map(|usage| {
        [
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_tokens,
            usage.cache_write_tokens,
            usage.reasoning_output_tokens,
            usage.total_tokens,
        ]
    })
}

/// A checkpoint of `step` carrying the token keys of `tokens`, read once.
fn checkpoint(step: &str, mut tokens: Value) -> Meter {
    tokens["step"] = json!(step);
    Meter::of(&tokens)
}

fn reading(by: Metering) -> &'static str {
    match by {
        Metering::Turns => "turns",
        Metering::Settled => "settled",
        Metering::SettledTiers => "settled-tiers",
        Metering::Session => "session",
    }
}

#[test]
fn a_token_count_is_added_only_where_one_was_reported_and_saturates() {
    let mut total = None;
    add_token(&mut total, None);
    assert_eq!(total, None);
    add_token(&mut total, Some(7));
    add_token(&mut total, Some(5));
    assert_eq!(total, Some(12));
    add_token(&mut total, Some(u64::MAX));
    assert_eq!(total, Some(u64::MAX));
}

/// Whether a checkpoint is one of its seat's turns is its step's reading
/// alone: the two turn steps say so, every other step, a finishing session
/// record included, does not (decision 0089 ruling 7).
#[test]
fn a_turn_is_read_from_its_step_alone() {
    for (step, turn) in [
        ("seat-turn", true),
        ("turn-completed", true),
        ("tool-use", false),
        ("claude-code-session-finished", false),
        ("not-a-step", false),
    ] {
        assert_eq!(checkpoint(step, json!({})).turn(), turn, "{step}");
    }
}

/// The total is input + output made again, never read; any one figure
/// alone keeps the record, and none at all is no record.
#[test]
fn a_finished_usage_totals_input_and_output_and_keeps_any_lone_figure() {
    let lone = |set: fn(&mut TokenUsage)| {
        let mut usage = TokenUsage::default();
        set(&mut usage);
        figures(finish_usage(usage))
    };
    assert_eq!(lone(|_| {}), None);
    assert_eq!(
        [
            lone(|usage| usage.input_tokens = Some(3)),
            lone(|usage| usage.output_tokens = Some(4)),
            lone(|usage| usage.cache_read_tokens = Some(2)),
            lone(|usage| usage.cache_write_tokens = Some(6)),
            lone(|usage| usage.reasoning_output_tokens = Some(1)),
            lone(|usage| usage.total_tokens = Some(99)),
        ],
        [
            Some([Some(3), None, None, None, None, Some(3)]),
            Some([None, Some(4), None, None, None, Some(4)]),
            Some([None, None, Some(2), None, None, None]),
            Some([None, None, None, Some(6), None, None]),
            Some([None, None, None, None, Some(1), None]),
            None,
        ]
    );
}

#[test]
fn token_usage_sums_each_key_its_records_carry_and_nothing_else() {
    let records = [
        json!({"input_tokens": 10, "output_tokens": 2, "cache_read_tokens": 8}),
        json!({"input_tokens": 5, "cache_write_tokens": 1,
               "reasoning_output_tokens": 1, "total_tokens": 1000}),
        json!({"step": "seat-turn", "input_tokens": "40"}),
    ];
    assert_eq!(
        figures(token_usage(records.iter())),
        Some([Some(15), Some(2), Some(8), Some(1), Some(1), Some(17)])
    );
    assert_eq!(figures(token_usage(records[2..].iter())), None);
    assert_eq!(figures(sum_usage(std::iter::empty())), None);
}

#[test]
fn only_an_item_completed_step_counts_an_item() {
    let mut items = None;
    count_item(&mut items, Some("seat-turn"));
    count_item(&mut items, None);
    assert_eq!(items, None);
    count_item(&mut items, Some("item-completed"));
    assert_eq!(items, Some(1));
    count_item(&mut items, Some("item-completed"));
    assert_eq!(items, Some(2));
}

/// A kind this reader does not know is still the reference recorded; a
/// reference lacking any of its three strings is none.
#[test]
fn a_transcript_reference_is_read_verbatim_whatever_its_kind() {
    let recorded = json!({"kind": "vendor-log", "locator": "runs/a.jsonl",
                          "home": "/srv/home", "pid": 7});
    assert_eq!(
        transcript_of(&recorded),
        Some(Transcript {
            kind: "vendor-log".to_string(),
            locator: "runs/a.jsonl".to_string(),
            home: "/srv/home".to_string(),
        })
    );
    let not_text = |key: &str| {
        let mut partial = recorded.clone();
        partial[key] = json!(1);
        transcript_of(&partial)
    };
    assert_eq!(
        [not_text("kind"), not_text("locator"), not_text("home")],
        [None, None, None]
    );
}

#[test]
fn a_records_cost_is_its_total_cost_usd_alone() {
    let cost = |record: Value| reported_cost(&record).map(f64::to_bits);
    assert_eq!(
        cost(json!({"total_cost_usd": 0.25, "cost_usd": 9.5})),
        Some(0.25_f64.to_bits())
    );
    assert_eq!(cost(json!({"total_cost_usd": 3})), Some(3.0_f64.to_bits()));
    assert_eq!(cost(json!({"cost_usd": 9.5})), None);
    assert_eq!(cost(json!({"total_cost_usd": "0.25"})), None);
}

/// A word outside the six, or an entry with no `member` key, is dropped;
/// a `member` that is not a string is kept as no tag.
#[test]
fn boundary_entries_keep_the_six_words_of_entries_that_name_a_member() {
    let entries = |payload: Value| {
        boundary_entries(&payload)
            .into_iter()
            .map(|entry| (entry.member, entry.word, entry.gate))
            .collect::<Vec<_>>()
    };
    let payload = json!({"boundary": [
        {"member": "implement", "boundary": "namespace", "gate": true},
        {"member": null, "boundary": "not applicable"},
        {"member": "verify", "boundary": "boxed"},
        {"boundary": "open"},
        {"member": "review", "boundary": "open", "gate": "yes"},
    ]});
    assert_eq!(
        entries(payload),
        vec![
            (Some("implement".to_string()), "namespace".to_string(), true),
            (None, "not applicable".to_string(), false),
            (Some("review".to_string()), "open".to_string(), false),
        ]
    );
    assert_eq!(entries(json!({"boundary": "namespace"})), vec![]);
    assert_eq!(entries(json!({})), vec![]);
}

#[test]
fn a_seat_records_stamp_is_its_boundary_word_within_the_six() {
    let stamp = |record: Value| stamp_of(&record);
    assert_eq!(
        stamp(json!({"boundary": "seatbelt", "model": "m"})),
        Some("seatbelt".to_string())
    );
    assert_eq!(
        stamp(json!({"boundary": "not applicable"})),
        Some("not applicable".to_string())
    );
    assert_eq!(stamp(json!({"boundary": "boxed"})), None);
    assert_eq!(stamp(json!({"model": "m"})), None);
}

/// A seat is read by its turns when one carries tokens, settled by a
/// Claude session record that reports output, and by its session alone
/// when no turn carries any.
#[test]
fn a_seat_is_read_by_its_turns_settled_by_a_claude_session_or_by_its_session() {
    let turn = checkpoint(
        "seat-turn",
        json!({"input_tokens": 100, "output_tokens": 2}),
    );
    let bare = checkpoint("turn-completed", json!({}));
    let item = checkpoint("item-completed", json!({"input_tokens": 9}));
    let claude = checkpoint(
        "claude-code-session-finished",
        json!({"input_tokens": 300, "output_tokens": 40}),
    );
    let quiet = checkpoint(
        "claude-lanetally-session-finished",
        json!({"input_tokens": 300}),
    );
    let codex = checkpoint("codex-session-finished", json!({"output_tokens": 40}));
    let by = |meters: &[&Meter], session: Option<&Meter>| {
        reading(Metering::of(meters.iter().copied(), session))
    };
    assert_eq!(
        [
            by(&[&turn], Some(&claude)),
            by(&[&turn], Some(&quiet)),
            by(&[&turn], Some(&codex)),
            by(&[&turn], None),
            by(&[&bare, &item], Some(&claude)),
            by(&[], None),
        ],
        ["settled", "turns", "turns", "turns", "session", "session"]
    );
}

/// A stored checkpoint's rule, pinned once: the row's turn, session and
/// tokens count as the whole-run reading counts them, so a window that
/// reads a checkpoint's row reads what `brokkr stats analytics` reads whole
/// (decision 0089 ruling 7).
#[test]
fn a_stored_checkpoint_counts_by_its_sites_rule() {
    let usage = || TokenUsage {
        input_tokens: Some(100),
        output_tokens: Some(2),
        cache_read_tokens: Some(80),
        cache_write_tokens: Some(8),
        cache_write_5m_tokens: Some(3),
        cache_write_1h_tokens: Some(5),
        reasoning_output_tokens: Some(1),
        total_tokens: Some(102),
    };
    let whole = Some(usage());
    let settled_turn = Some(TokenUsage {
        output_tokens: None,
        reasoning_output_tokens: None,
        ..usage()
    });
    let settled_session = Some(TokenUsage {
        input_tokens: None,
        output_tokens: Some(2),
        cache_read_tokens: None,
        cache_write_tokens: None,
        cache_write_5m_tokens: None,
        cache_write_1h_tokens: None,
        reasoning_output_tokens: Some(1),
        total_tokens: None,
    });
    assert_eq!(
        [
            counted(Metering::Turns, true, false, Some(usage())),
            counted(Metering::Turns, false, true, Some(usage())),
            counted(Metering::Session, false, true, Some(usage())),
            counted(Metering::Session, true, false, Some(usage())),
            counted(Metering::Settled, true, false, Some(usage())),
            counted(Metering::Settled, false, true, Some(usage())),
            counted(Metering::Settled, false, false, Some(usage())),
            counted(Metering::Turns, true, false, None),
        ],
        [
            whole.clone(),
            None,
            whole,
            None,
            settled_turn,
            settled_session,
            None,
            None,
        ]
    );
}

/// Settled, a turn counts all but its output and reasoning, which the
/// session record alone counts; the total a checkpoint carries is the one
/// it was read with, made again when summed.
#[test]
fn a_checkpoint_counts_what_its_seats_reading_takes_from_it() {
    let turn = checkpoint(
        "seat-turn",
        json!({"input_tokens": 100, "output_tokens": 2,
               "cache_read_tokens": 80, "reasoning_output_tokens": 1}),
    );
    let session = checkpoint(
        "claude-code-session-finished",
        json!({"input_tokens": 300, "output_tokens": 40, "reasoning_output_tokens": 30}),
    );
    let whole_turn = [Some(100), Some(2), Some(80), None, Some(1), Some(102)];
    let whole_session = [Some(300), Some(40), None, None, Some(30), Some(340)];
    assert_eq!(
        [
            figures(turn.counted(Metering::Turns, false)),
            figures(session.counted(Metering::Turns, true)),
            figures(turn.counted(Metering::Session, false)),
            figures(session.counted(Metering::Session, true)),
            figures(turn.counted(Metering::Settled, false)),
            figures(session.counted(Metering::Settled, true)),
            figures(session.counted(Metering::Settled, false)),
        ],
        [
            Some(whole_turn),
            None,
            None,
            Some(whole_session),
            Some([Some(100), None, Some(80), None, None, Some(102)]),
            Some([None, Some(40), None, None, Some(30), None]),
            None,
        ]
    );
}

/// A turn repeating the usage the last metered turn carried is that
/// message again and meters nothing; a turn carrying none is passed over,
/// and a record that is not a turn is left as it is.
#[test]
fn once_meters_each_message_of_a_seats_turns_once() {
    let usage = json!({"input_tokens": 100, "output_tokens": 2});
    let mut meters = [
        checkpoint("seat-turn", usage.clone()),
        checkpoint("seat-turn", json!({})),
        checkpoint("turn-completed", usage.clone()),
        checkpoint("claude-code-session-finished", usage.clone()),
        checkpoint(
            "seat-turn",
            json!({"input_tokens": 140, "output_tokens": 9}),
        ),
        checkpoint("seat-turn", usage),
    ];
    once(meters.iter_mut());
    let input = |meter: &Meter, session: bool| {
        let by = if session {
            Metering::Session
        } else {
            Metering::Turns
        };
        meter
            .counted(by, session)
            .and_then(|usage| usage.input_tokens)
    };
    assert_eq!(
        [
            input(&meters[0], false),
            input(&meters[1], false),
            input(&meters[2], false),
            input(&meters[3], true),
            input(&meters[4], false),
            input(&meters[5], false),
        ],
        [Some(100), None, None, Some(100), Some(140), Some(100)]
    );
}

/// #1227 U8: the one shared transcript cap and lowercase UUID rule live in
/// `brokkr-core` and are consumed by both `brokkr-protocol` and `brokkr-view`.
#[test]
fn transcript_source_cap_and_agy_uuid_rule_bind() {
    assert_eq!(TRANSCRIPT_SOURCE_CAP, 33_554_432);
    assert_eq!(AGY_TRANSCRIPT_KIND, "agy-conversation");
    assert_eq!(QODER_TRANSCRIPT_KIND, "qoder-session");
    assert!(is_qoder_session_id("32786eb8-d649-4c35-9110-c8c87a1cdb7d"));
    assert!(!is_qoder_session_id("s-1"));
    assert_eq!(AGY_TRANSCRIPT_FILE, "transcript.jsonl");
    let uuid = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    assert!(is_agy_uuid(uuid));
    assert!(is_clean_transcript_path(uuid));
    assert!(!is_clean_transcript_path("a\0b"));
    for bad in [
        "",
        "32786EB8-d649-4c35-9110-c8c87a1cdb7d",
        "../32786eb8-d649-4c35-9110-c8c87a1cdb7d",
        "32786eb8-d649-4c35-9110-c8c87a1cdb7",
        "32786eb8-d649-4c35-9110-c8c87a1cdb7de",
        "32786eb8_d649-4c35-9110-c8c87a1cdb7d",
        "zzzzzzzz-d649-4c35-9110-c8c87a1cdb7d",
    ] {
        assert!(!is_agy_uuid(bad), "rejected {bad}");
    }
}

/// #1227 Y2 & Y3: one seat-record v8 kind grammar (rejecting `none` for
/// declared kinds) and one transcript-home rule shared across crates.
#[test]
fn shared_record_kind_grammar_and_transcript_home_rule_bind() {
    let at_bound = "a".repeat(40);
    let over_bound = "a".repeat(41);
    assert!(is_record_kind_word("none"));
    assert!(!is_declared_record_kind("none"));
    for good in ["agy-conversation", "a", "a1-b2", at_bound.as_str()] {
        assert!(is_record_kind_word(good), "kind word {good}");
        assert!(is_declared_record_kind(good), "declared kind {good}");
    }
    for bad in [
        "",
        "Agy",
        "AGY-CONVERSATION",
        "9a",
        "a--b",
        "a-",
        "a_b",
        "aB",
        over_bound.as_str(),
    ] {
        assert!(!is_record_kind_word(bad), "rejected word {bad}");
        assert!(!is_declared_record_kind(bad), "rejected declared {bad}");
    }
    assert!(is_valid_transcript_home("/home/operator"));
    assert!(is_native_transcript_home("/home/operator"));
    for foreign_home in [r"C:\Users\operator", "C:/Users/operator", r"\\server\share"] {
        assert!(
            is_valid_transcript_home(foreign_home),
            "lexically valid {foreign_home:?}"
        );
        assert!(
            !is_native_transcript_home(foreign_home),
            "non-native {foreign_home:?}"
        );
    }
    for bad_home in [
        "",
        "C:",
        r"1:\foo",
        "C:rel",
        r"\\",
        "relative/home",
        "/home/bad\nline",
        "/home/bad\x07bell",
    ] {
        assert!(!is_valid_transcript_home(bad_home), "rejected {bad_home:?}");
    }
}

#[test]
fn sum_usage_drops_cache_write_tiers_on_u64_saturation_and_orphans() {
    let half = i64::MAX as u64;
    let usages = [
        TokenUsage {
            cache_write_tokens: Some(half),
            cache_write_5m_tokens: Some(half),
            ..TokenUsage::default()
        },
        TokenUsage {
            cache_write_tokens: Some(half),
            cache_write_5m_tokens: Some(half),
            ..TokenUsage::default()
        },
        TokenUsage {
            cache_write_tokens: Some(2),
            cache_write_1h_tokens: Some(2),
            ..TokenUsage::default()
        },
    ];
    let summed = sum_usage(usages.into_iter()).unwrap();
    assert_eq!(summed.cache_write_tokens, Some(u64::MAX));
    assert_eq!(summed.cache_write_5m_tokens, None);
    assert_eq!(summed.cache_write_1h_tokens, None);

    // Removal-control for `finish_usage`: orphan tier counters without
    // `cache_write_tokens` are dropped fail-closed, returning `None`.
    let orphan_5m = TokenUsage {
        cache_write_5m_tokens: Some(10),
        ..TokenUsage::default()
    };
    let orphan_1h = TokenUsage {
        cache_write_1h_tokens: Some(10),
        ..TokenUsage::default()
    };
    assert_eq!(finish_usage(orphan_5m), None);
    assert_eq!(finish_usage(orphan_1h), None);

    // Non-overflowing tier sum exceeding cache_write_tokens, or overflowing
    // `5m + 1h` beneath a non-saturated parent total, also drops tiers.
    for (write_5m, write_1h) in [(6, 5), (u64::MAX, 1)] {
        let exceeded = finish_usage(TokenUsage {
            cache_write_tokens: Some(10),
            cache_write_5m_tokens: Some(write_5m),
            cache_write_1h_tokens: Some(write_1h),
            ..TokenUsage::default()
        })
        .unwrap();
        assert_eq!(exceeded.cache_write_tokens, Some(10));
        assert_eq!(exceeded.cache_write_5m_tokens, None);
        assert_eq!(exceeded.cache_write_1h_tokens, None);
    }
}

#[test]
fn settled_claude_turns_own_cache_tiers_and_windows_are_additive() {
    let turn_1 = checkpoint(
        "seat-turn",
        json!({
            "input_tokens": 100,
            "output_tokens": 1,
            "cache_write_tokens": 60,
            "cache_write_5m_tokens": 40,
            "cache_write_1h_tokens": 20
        }),
    );
    let turn_2 = checkpoint(
        "seat-turn",
        json!({"input_tokens": 200, "output_tokens": 1}),
    );
    let finish = checkpoint(
        "claude-code-session-finished",
        json!({
            "input_tokens": 300,
            "output_tokens": 50,
            "reasoning_output_tokens": 12,
            "cache_write_tokens": 60,
            "cache_write_5m_tokens": 40,
            "cache_write_1h_tokens": 20
        }),
    );
    let turns = [&turn_1, &turn_2];
    let by = Metering::of(turns, Some(&finish));
    assert_eq!(by, Metering::Settled);

    // Whole run: turns own input/cache_write/tiers, finish owns output/reasoning.
    let whole = sum_usage(
        turns
            .into_iter()
            .filter_map(|m| m.counted(by, false))
            .chain(finish.counted(by, true)),
    )
    .unwrap();
    assert_eq!(whole.input_tokens, Some(300));
    assert_eq!(whole.output_tokens, Some(50));
    assert_eq!(whole.reasoning_output_tokens, Some(12));
    assert_eq!(whole.cache_write_tokens, Some(60));
    assert_eq!(whole.cache_write_5m_tokens, Some(40));
    assert_eq!(whole.cache_write_1h_tokens, Some(20));

    // Disjoint windows `[turn_1]` + `[turn_2, finish]` sum to the exact whole run.
    let w1 = sum_usage(turn_1.counted(by, false).into_iter()).unwrap();
    let w2 = sum_usage(
        turn_2
            .counted(by, false)
            .into_iter()
            .chain(finish.counted(by, true)),
    )
    .unwrap();
    assert_eq!(w1.cache_write_tokens, Some(60));
    assert_eq!(w1.cache_write_5m_tokens, Some(40));
    assert_eq!(w2.cache_write_tokens, None);
    assert_eq!(w2.cache_write_5m_tokens, None);
    assert_eq!(w2.cache_write_1h_tokens, None);
    assert_eq!(sum_usage([w1, w2].into_iter()).unwrap(), whole);

    // Under Session metering (no metered turns), finishing session owns cache_write + tiers.
    assert_eq!(Metering::of([], Some(&finish)), Metering::Session);
    let session_only = sum_usage(finish.counted(Metering::Session, true).into_iter()).unwrap();
    assert_eq!(session_only.cache_write_tokens, Some(60));
    assert_eq!(session_only.cache_write_5m_tokens, Some(40));
    assert_eq!(session_only.cache_write_1h_tokens, Some(20));
}

#[test]
fn pairwise_meter_and_matches_one_shot_sum_usage_on_tier_overflow() {
    let half = i64::MAX as u64;
    let terms = [
        checkpoint(
            "seat-turn",
            json!({"cache_write_tokens": half, "cache_write_5m_tokens": half}),
        ),
        checkpoint(
            "seat-turn",
            json!({"cache_write_tokens": half, "cache_write_5m_tokens": half}),
        ),
        checkpoint(
            "seat-turn",
            json!({"cache_write_tokens": 2, "cache_write_1h_tokens": 2}),
        ),
        checkpoint(
            "seat-turn",
            json!({"cache_write_tokens": 5, "cache_write_1h_tokens": 5}),
        ),
    ];
    let one_shot = sum_usage(terms.iter().filter_map(|m| m.usage().cloned())).unwrap();
    let folded = terms
        .iter()
        .skip(1)
        .fold(terms[0].clone(), |acc, next| acc.and(next));
    assert_eq!(one_shot.cache_write_tokens, Some(u64::MAX));
    assert_eq!(one_shot.cache_write_5m_tokens, None);
    assert_eq!(one_shot.cache_write_1h_tokens, None);
    assert_eq!(folded.usage(), Some(&one_shot));
}

/// Mixed-tier Claude turns (`(40, 5m=40)` + untiered `20`) recover a strict
/// refinement from the finishing record across every surface (`Metering::of`,
/// `Account`/`sites`, `SeatRow` round-trip, `seat_costs`, `row::costs`), while
/// a contradicting finish stays fail-closed on `Metering::Settled`.
#[test]
fn mixed_tier_turns_recover_session_refinement_and_reject_contradiction() {
    use crate::envelope::EventType;
    use crate::seat::row::{costs as row_costs, facts, SeatRow};
    use crate::summary::test_support::journal;
    use crate::summary::{sites, Account};

    let build = |finish: Value| {
        let t1 = json!({
            "step": "seat-turn", "turn": 1, "input_tokens": 100, "output_tokens": 1,
            "cache_write_tokens": 40, "cache_write_5m_tokens": 40
        });
        let t2 = json!({
            "step": "seat-turn", "turn": 2, "input_tokens": 200, "output_tokens": 1,
            "cache_write_tokens": 20
        });
        journal(&[
            (
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                "2026-01-01T00:00:00Z",
            ),
            (
                EventType::EffectRequested,
                json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
                "2026-01-01T00:00:01Z",
            ),
            (
                EventType::EffectStarted,
                json!({"effect_id": "fx", "attempt_id": "a1", "provenance": [{"member": null, "provider": "anthropic"}]}),
                "2026-01-01T00:00:02Z",
            ),
            (
                EventType::EffectCheckpointed,
                json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": t1}),
                "2026-01-01T00:00:03Z",
            ),
            (
                EventType::EffectCheckpointed,
                json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": t2}),
                "2026-01-01T00:00:04Z",
            ),
            (
                EventType::EffectCheckpointed,
                json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": finish}),
                "2026-01-01T00:00:05Z",
            ),
        ])
    };
    let cases = [
        (
            // Recovers measured 1h=20 alongside turn-measured 5m=40.
            json!({"step": "claude-code-session-finished", "input_tokens": 300, "output_tokens": 50,
                   "cache_write_tokens": 60, "cache_write_5m_tokens": 40, "cache_write_1h_tokens": 20}),
            Metering::SettledTiers,
            (Some(60), Some(40), Some(20)),
        ),
        (
            // Recovers additional 5m=20 (60 > 40) when 1h is absent.
            json!({"step": "claude-code-session-finished", "input_tokens": 300, "output_tokens": 50,
                   "cache_write_tokens": 60, "cache_write_5m_tokens": 60}),
            Metering::SettledTiers,
            (Some(60), Some(60), None),
        ),
        (
            // Contradicts turn-measured 5m=40 (30 < 40) -> fail-closed Settled.
            json!({"step": "claude-code-session-finished", "input_tokens": 300, "output_tokens": 50,
                   "cache_write_tokens": 60, "cache_write_5m_tokens": 30, "cache_write_1h_tokens": 30}),
            Metering::Settled,
            (Some(60), Some(40), None),
        ),
    ];
    for (finish, want_rule, want_tiers) in cases {
        let events = build(finish);
        let account = Account::whole("r", &events);
        assert_eq!(account.sites()[0].metering, want_rule);
        assert_eq!(sites(&events)[0].metering, want_rule);
        let reloaded: Vec<SeatRow> = account
            .seats()
            .iter()
            .map(|r| SeatRow::of_data(r.data()).expect("round-trip"))
            .collect();
        let part = facts(&reloaded)[0].usage.clone().unwrap();
        assert_eq!(
            (
                part.cache_write_tokens,
                part.cache_write_5m_tokens,
                part.cache_write_1h_tokens
            ),
            want_tiers
        );
        assert_eq!(part.output_tokens, Some(50));
        let (j_costs, _) = seat_costs(&events);
        let (r_costs, _) = row_costs(&reloaded);
        assert_eq!(j_costs, r_costs);
        let v = serde_json::to_value(&j_costs["implement"]).unwrap();
        let u = |k: &str| v.get(k).and_then(Value::as_u64);
        assert_eq!(
            (
                u("cache_write_tokens"),
                u("cache_write_5m_tokens"),
                u("cache_write_1h_tokens")
            ),
            want_tiers
        );
    }
}

/// `OpeningTracker::start` clears prior `sited` entries for `attempt_id` on
/// every reopen (before timestamp validation), so providerless, unparseable,
/// and narrowed-panel reopens report `(reopen, false)` in agreement with
/// `SiteMap::detach` and `SeatRow`.
#[test]
fn opening_tracker_clears_sited_on_reopen_and_omitted_panel_member() {
    use crate::envelope::EventType;
    use crate::seat::row::{costs as row_costs, SeatRow};
    use crate::summary::test_support::journal;
    use crate::summary::Account;

    let ts = "2026-12-07T00:00:00Z";
    let started = |recorded_at: &str, provenance: Value| {
        journal(&[(
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1", "provenance": provenance}),
            recorded_at,
        )])
        .pop()
        .unwrap()
    };

    // Initial unsited start stays `(0, false)`.
    let mut unsited = OpeningTracker::default();
    assert_eq!(unsited.generation("a0", None), (0, false));
    unsited.start("a0", &started(ts, json!([])));
    assert_eq!(unsited.generation("a0", None), (0, false));

    // Sited start -> providerless reopen -> sited reopen -> unparseable-timestamp reopen.
    let mut tracker = OpeningTracker::default();
    tracker.start(
        "a1",
        &started(ts, json!([{"member": null, "provider": "anthropic"}])),
    );
    assert_eq!(tracker.generation("a1", None), (0, true));

    tracker.start("a1", &started(ts, json!([])));
    assert_eq!(tracker.generation("a1", None), (1, false));

    tracker.start(
        "a1",
        &started(ts, json!([{"member": null, "provider": "anthropic"}])),
    );
    assert_eq!(tracker.generation("a1", None), (2, true));

    tracker.start(
        "a1",
        &started(
            "not-a-timestamp",
            json!([{"member": null, "provider": "anthropic"}]),
        ),
    );
    assert_eq!(tracker.generation("a1", None), (3, false));

    // Panel reopen omitting previously sited member `"m2"` clears `"m2"` to
    // `(1, false)` while keeping re-sited `"m1"` at `(1, true)` and leaving
    // unrelated attempt `"other"` untouched.
    tracker.start(
        "other",
        &started(ts, json!([{"member": "m2", "provider": "anthropic"}])),
    );
    tracker.start(
        "panel",
        &started(
            ts,
            json!([
                {"member": "m1", "provider": "anthropic"},
                {"member": "m2", "provider": "anthropic"}
            ]),
        ),
    );
    assert_eq!(tracker.generation("panel", Some("m1")), (0, true));
    assert_eq!(tracker.generation("panel", Some("m2")), (0, true));
    tracker.start(
        "panel",
        &started(ts, json!([{"member": "m1", "provider": "anthropic"}])),
    );
    assert_eq!(tracker.generation("panel", Some("m1")), (1, true));
    assert_eq!(tracker.generation("panel", Some("m2")), (1, false));
    assert_eq!(tracker.generation("other", Some("m2")), (0, true));

    // End-to-end parity across Account/SeatRow/seat_costs on sited -> providerless reopen.
    let turn = (
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": {"step": "seat-turn", "turn": 1, "input_tokens": 50, "output_tokens": 4}}),
        ts,
    );
    let events = journal(&[
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement"}),
            ts,
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1", "provenance": [{"member": null, "provider": "anthropic"}]}),
            ts,
        ),
        turn.clone(),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
            ts,
        ),
        turn,
    ]);
    let account = Account::whole("r", &events);
    let rows: Vec<SeatRow> = account
        .seats()
        .iter()
        .map(|r| SeatRow::of_data(r.data()).expect("round-trip"))
        .collect();
    let (j_costs, _) = super::costs::seat_costs(&events);
    let (r_costs, _) = row_costs(&rows);
    assert_eq!(j_costs, r_costs);
    assert_eq!(
        serde_json::to_value(&j_costs["implement"]).unwrap()["input_tokens"],
        100
    );
}

#[test]
fn grok_session_id_requires_an_exact_lowercase_uuid() {
    assert_eq!(GROK_TRANSCRIPT_KIND, "grok-session");
    assert_eq!(GROK_TRANSCRIPT_FILE, "chat_history.jsonl");
    assert!(is_grok_session_id("0193f5a0-0000-7000-8000-00000000b002"));
    for invalid in [
        "",
        "brokkr-run-1",
        "0193F5A0-0000-7000-8000-00000000B002",
        "0193f5a0-0000-7000-8000-00000000b00",
        "0193f5a0-0000-7000-8000-00000000b0020",
        "../0193f5a0-0000-7000-8000-00000000b002",
    ] {
        assert!(!is_grok_session_id(invalid), "{invalid:?}");
    }
}

#[test]
fn opencode_session_id_requires_a_nonempty_bounded_suffix() {
    assert!(is_opencode_session_id(&format!("ses_{}", "a".repeat(76))));
    assert!(!is_opencode_session_id("ses_"));
    assert!(!is_opencode_session_id(&format!("ses_{}", "a".repeat(77))));
}

#[test]
fn a_pi_session_id_is_alphanumeric_at_both_ends_with_inner_hyphens_and_at_most_eighty_bytes() {
    for valid in ["a", "a1", "a-b", "019ab3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b"] {
        assert!(is_pi_session_id(valid), "{valid}");
    }
    assert!(is_pi_session_id(&"a".repeat(80)));
    assert!(!is_pi_session_id(&"a".repeat(81)));
    for invalid in ["", "-a", "a-", "a_b", "a.b", "a b", "a/b", "é"] {
        assert!(!is_pi_session_id(invalid), "{invalid}");
    }
}

#[test]
fn a_pi_session_file_names_its_exact_id_and_nothing_else() {
    assert_eq!(
        pi_session_file_id("2026-12-10T13-21-00-000Z_019ab3c4-5d6e.jsonl"),
        Some("019ab3c4-5d6e")
    );
    // The id is what follows the last underscore.
    assert_eq!(pi_session_file_id("a_b_c1.jsonl"), Some("c1"));
    // The whole basename may be eighty bytes and no more.
    let longest = format!("{}_{}.jsonl", "p".repeat(80 - "_id1.jsonl".len()), "id1");
    assert_eq!(longest.len(), 80);
    assert_eq!(pi_session_file_id(&longest), Some("id1"));
    let longer = format!("p{longest}");
    assert_eq!(pi_session_file_id(&longer), None);
    for refused in [
        "stamp_id1.json",
        "stamp-id1.jsonl",
        "_id1.jsonl",
        "stamp_.jsonl",
        "stamp_-id1.jsonl",
        "stamp_id_1x.jsonl.bak",
        "dir/stamp_id1.jsonl",
        "dir\\stamp_id1.jsonl",
        "..\u{0}_id1.jsonl",
    ] {
        assert_eq!(pi_session_file_id(refused), None, "{refused:?}");
    }
}

#[test]
fn muse_session_id_requires_dated_uuid_session_locator() {
    let id = "0193f5a0-0000-7000-8000-00000000b002";
    assert_eq!(
        muse_session_id(&format!("muse/sessions/2026/12/29/{id}/session.jsonl")),
        Some(id)
    );
    for invalid in [
        &format!("other/sessions/2026/12/29/{id}/session.jsonl"),
        &format!("muse/sessions2026/12/29/{id}/session.jsonl"),
        &format!("muse/sessions/202/12/29/{id}/session.jsonl"),
        &format!("muse/sessions/20260/12/29/{id}/session.jsonl"),
        &format!("muse/sessions/202a/12/29/{id}/session.jsonl"),
        &format!("muse/sessions/2026/1/29/{id}/session.jsonl"),
        &format!("muse/sessions/2026/1b/29/{id}/session.jsonl"),
        &format!("muse/sessions/2026/12/9/{id}/session.jsonl"),
        &format!("muse/sessions/2026/12/2c/{id}/session.jsonl"),
        "muse/sessions/2026/12/29/not-a-uuid/session.jsonl",
        &format!("muse/sessions/2026/12/29/{id}/other.jsonl"),
        &format!("muse/sessions/2026/12/29/{id}/session.jsonl/extra"),
        &format!("muse/sessions/2026/12/29/{id}"),
    ] {
        assert_eq!(muse_session_id(invalid), None, "{invalid}");
    }
}
