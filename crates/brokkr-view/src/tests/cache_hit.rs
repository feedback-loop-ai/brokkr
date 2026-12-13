//! #568's console tab: a participant's tokens are read apart once, here —
//! the total, input, output, and the cache hit as cache reads over input
//! and cache writes.
//! A child of the owning `tests.rs`, which sits at its line baseline.

use super::*;
use crate::tokens::cache_hit_text;

#[test]
fn the_cache_hit_is_cache_reads_over_input_and_writes_and_absent_without_both() {
    // A real review seat (3,002,733 of 3,004,371) first, then a Claude
    // seat that wrote 243,474 tokens to its cache, its misses, and read
    // 100.0% over input alone; nothing to compare is no figure, never a zero.
    let hits = [
        (3_002_733, 3_004_371, None, "99.9%"),
        (20_213_446, 20_213_688, Some(243_474), "98.8%"),
        (0, 80, None, "0.0%"),
        (1, 3, Some(1), "25.0%"),
    ];
    for (read, input, write, hit) in hits
        .map(|(r, i, w, h)| (Some(r), Some(i), w, Some(h)))
        .into_iter()
        .chain([
            (None, Some(80), Some(20), None),
            (Some(5), None, Some(5), None),
            (Some(0), Some(0), None, None),
        ])
    {
        let usage = TokenUsage {
            cache_read_tokens: read,
            input_tokens: input,
            cache_write_tokens: write,
            ..TokenUsage::default()
        };
        assert_eq!(cache_hit_text(&usage).as_deref(), hit);
    }
}

#[test]
fn a_seats_token_cells_are_its_usage_read_apart() {
    // The wager's crew-B seat: 3,830,272 of 3,975,322 input tokens were cache reads.
    let events = codex_journal(vec![json!({
        "input_tokens": 3_975_322, "cache_read_tokens": 3_830_272, "output_tokens": 14_051
    })]);
    let tokens = &run_view(&events, None).participants[0].tokens;
    let cells = [
        &tokens.total,
        &tokens.input,
        &tokens.output,
        &tokens.cache_hit,
    ];
    assert_eq!(
        cells.map(|cell| (cell.text.as_str(), cell.absent)),
        [
            ("3.99M tok", false),
            ("3.98M", false),
            ("14k", false),
            ("96.4%", false)
        ]
    );
}

/// One Claude message's turn rows as a driver journaled each streamed
/// line: the probe's usage of 2026-10-18, with an untokened tool use.
pub(crate) fn streamed_turns() -> Vec<Value> {
    let first = json!({"step": "seat-turn", "input_tokens": 11_230, "cache_read_tokens": 11_228,
                       "cache_write_tokens": 11_389, "output_tokens": 16});
    let second = json!({"step": "seat-turn", "input_tokens": 22_619, "cache_read_tokens": 22_617,
                        "cache_write_tokens": 306, "output_tokens": 3});
    let untokened = json!({"step": "seat-turn", "tool": "Read"});
    vec![first.clone(), first.clone(), untokened, first, second]
}

/// A Claude seat whose turns are [`streamed_turns`], closed by the
/// session record `session`.
fn streamed_seat(session: Value) -> Vec<EventEnvelope> {
    let mut events = codex_journal(vec![]);
    let succeeded = events.pop().unwrap();
    events.pop();
    let rows = streamed_turns().into_iter().chain([session]);
    for (turn, mut checkpoint) in (1..).zip(rows) {
        if checkpoint["step"] == "seat-turn" {
            checkpoint["turn"] = json!(turn);
        }
        let payload = json!({"effect_id": "eff1", "attempt_id": "att1", "checkpoint": checkpoint});
        let seq = events.len() as u64 + 1;
        events.push(ev(seq, EventType::EffectCheckpointed, payload, T0));
    }
    events.push(succeeded);
    events
}

#[test]
fn a_claude_message_streamed_line_by_line_is_metered_once() {
    // Claude Code streams a message as one line per content block, each
    // repeating its usage, and the driver journaled a turn for each. The
    // first message's three repeats, an untokened tool use between them,
    // are one message beside the second: 33,849 input, not 56,309. Its
    // session record reports no output to settle the turns' with.
    let events = streamed_seat(json!({"step": "claude-code-session-finished"}));
    let view = run_view(&events, None);
    let cells = crate::analytics::tests::cells(&view.participants[0].tokens);
    assert_eq!(cells, ["34k tok", "34k", "19", "74.3%"]);
}

#[test]
fn a_claude_seats_output_and_thinking_are_what_its_results_reported() {
    // The streamed lines carried 19 output, their messages' before it was
    // final. Claude Code 2.1.302's results reported 114 and 3, 43 of them
    // thinking, summed on the session record: the seat's output is that,
    // its input and cache still its turns', each message once.
    let session = json!({"step": "claude-code-session-finished", "input_tokens": 33_849,
                         "cache_read_tokens": 33_845, "cache_write_tokens": 11_695,
                         "output_tokens": 117, "reasoning_output_tokens": 43});
    let view = run_view(&streamed_seat(session), None);
    let participant = &view.participants[0];
    let cells = crate::analytics::tests::cells(&participant.tokens);
    assert_eq!(cells, ["34k tok", "34k", "117", "74.3%"]);
    assert!(
        participant.usage_cell.text.ends_with("reasoning 43 tok"),
        "{}",
        participant.usage_cell.text
    );
}

#[test]
fn usage_text_and_seat_view_render_cache_write_tiers_and_secondary_models() {
    let usage = crate::finish_usage(crate::TokenUsage {
        input_tokens: Some(100_000),
        output_tokens: Some(2_000),
        cache_read_tokens: Some(90_000),
        cache_write_tokens: Some(15_000),
        cache_write_5m_tokens: Some(5_000),
        cache_write_1h_tokens: Some(10_000),
        ..Default::default()
    })
    .unwrap();
    let rendered = crate::usage_text(&usage, "");
    assert!(rendered.contains("cache write 15k tok"), "{rendered}");
    assert!(rendered.contains("cache write 5m 5k tok"), "{rendered}");
    assert!(rendered.contains("cache write 1h 10k tok"), "{rendered}");

    let checkpoint = json!({
        "step": "claude-code-session-finished",
        "model": "claude-opus-5-5",
        "input_tokens": 100_000,
        "output_tokens": 2_000,
        "cache_write_tokens": 15_000,
        "cache_write_5m_tokens": 5_000,
        "cache_write_1h_tokens": 10_000,
        "model_usage": {
            "claude-opus-5-5": {"input_tokens": 100_000, "cost_usd": 1.2},
            "claude-haiku-4-5": {"input_tokens": 20_000, "cost_usd": 0.1}
        }
    });
    let view = single_checkpoint_view("e9", "a9", checkpoint);
    let seat = view.participants.first().unwrap();
    assert!(
        seat.usage_cell.text.contains("cache write 5m 5k tok"),
        "{}",
        seat.usage_cell.text
    );
    assert!(
        seat.usage_cell.text.contains("cache write 1h 10k tok"),
        "{}",
        seat.usage_cell.text
    );
    let row = seat.checkpoints.first().unwrap();
    assert!(
        row.usage.text.contains("cache write 5m 5k tok"),
        "{}",
        row.usage.text
    );
    assert!(
        row.usage.text.contains("cache write 1h 10k tok"),
        "{}",
        row.usage.text
    );
    assert!(
        row.usage
            .text
            .contains("models claude-haiku-4-5, claude-opus-5-5"),
        "{}",
        row.usage.text
    );
}

#[test]
fn seat_view_checkpoint_renders_models_without_top_level_tokens() {
    let checkpoint = json!({
        "step": "claude-code-session-finished",
        "model": "claude-opus-5-5",
        "model_usage": {
            "claude-opus-5-5": {"cost_usd": 1.0},
            "claude-haiku-4-5": {"cost_usd": 0.2}
        }
    });
    let view = single_checkpoint_view("e10", "a10", checkpoint);
    let row = view
        .participants
        .first()
        .unwrap()
        .checkpoints
        .first()
        .unwrap();
    assert_eq!(row.usage.text, "models claude-haiku-4-5, claude-opus-5-5");
}

fn single_checkpoint_view(
    effect_id: &str,
    attempt_id: &str,
    checkpoint: serde_json::Value,
) -> crate::RunView {
    let events = [
        (
            EventType::EffectRequested,
            json!({"effect_id": effect_id, "phase": "implement", "seat": "implement"}),
            T0,
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": effect_id, "attempt_id": attempt_id}),
            T0,
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": effect_id, "attempt_id": attempt_id, "checkpoint": checkpoint}),
            T1,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (kind, payload, at))| ev(i as u64 + 1, kind, payload, at))
    .collect::<Vec<_>>();
    crate::run_view(&events, None)
}

fn assert_run_and_composed_view_parity(
    steps: Vec<(EventType, serde_json::Value)>,
    want: (Option<u64>, Option<u64>, Option<u64>),
    want_cost: Option<f64>,
    want_session: Option<&str>,
) {
    use brokkr_core::summary::Account;
    use std::collections::BTreeMap;

    let mut all = vec![
        (
            EventType::RunStarted,
            json!({"feature": "f", "manifest": {}}),
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "phase": "implement", "seat": "implement"}),
        ),
    ];
    all.extend(steps);
    let events: Vec<EventEnvelope> = all
        .into_iter()
        .enumerate()
        .map(|(i, (kind, payload))| ev(i as u64 + 1, kind, payload, T1))
        .collect();
    let scanned = crate::run_view(&events, None);
    let account = Account::whole("r", &events);
    let parts = crate::Parts {
        egress: None,
        trail: &events,
        seats: account.seats(),
        page: &events,
        causes: &BTreeMap::new(),
        head_seq: events.len() as u64,
        last_at: T1,
        waits: &crate::Waits::default(),
    };
    let composed = crate::composed_view(&parts, None).expect("run composes");
    assert_eq!(
        scanned.participants[0].usage, composed.participants[0].usage,
        "run_view vs composed_view full TokenUsage"
    );
    for view in [&scanned, &composed] {
        let p = &view.participants[0];
        let usage = p.usage.as_ref().expect("usage present");
        assert_eq!(
            (
                usage.cache_write_tokens,
                usage.cache_write_5m_tokens,
                usage.cache_write_1h_tokens,
            ),
            want
        );
        assert_eq!(p.last_attempt_cost, want_cost);
        assert_eq!(p.session_id.as_deref(), want_session);
    }
}

fn start_a1(with_prov: bool) -> (EventType, serde_json::Value) {
    let payload = if with_prov {
        json!({"effect_id": "fx", "attempt_id": "a1", "provenance": [{"member": null, "provider": "anthropic"}]})
    } else {
        json!({"effect_id": "fx", "attempt_id": "a1"})
    };
    (EventType::EffectStarted, payload)
}

fn cp_a1(checkpoint: serde_json::Value) -> (EventType, serde_json::Value) {
    (
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": checkpoint}),
    )
}

fn turn_40() -> (EventType, serde_json::Value) {
    cp_a1(json!({
        "step": "seat-turn", "turn": 1, "input_tokens": 100,
        "output_tokens": 1, "cache_write_tokens": 40
    }))
}

fn finish_5m(cost: f64, session_id: &str) -> (EventType, serde_json::Value) {
    cp_a1(json!({
        "step": "claude-code-session-finished", "input_tokens": 100,
        "output_tokens": 10, "cache_write_tokens": 40,
        "cache_write_5m_tokens": 40, "total_cost_usd": cost,
        "session_id": session_id
    }))
}

#[test]
fn reopened_attempt_and_late_opener_agree_between_run_view_and_composed_view() {
    let fail = || {
        (
            EventType::EffectFailed,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        )
    };

    // 1. Reopened same attempt_id: opening 1 untiered (40), opening 2 SettledTiers (40 all-5m).
    assert_run_and_composed_view_parity(
        vec![
            start_a1(true),
            turn_40(),
            fail(),
            start_a1(true),
            turn_40(),
            finish_5m(0.4, "s-reopen"),
        ],
        (Some(80), Some(40), None),
        Some(0.4),
        Some("s-reopen"),
    );

    // 2. Late session-started after claude-code-session-finished keeps 5m split & cost.
    assert_run_and_composed_view_parity(
        vec![
            start_a1(true),
            turn_40(),
            finish_5m(0.5, "s-1"),
            cp_a1(json!({"step": "session-started", "session_id": "s-2"})),
        ],
        (Some(40), Some(40), None),
        Some(0.5),
        Some("s-2"),
    );

    // 3. Reopened attempt with two finishings clears opening 1's session (both sited & providerless).
    for with_prov in [true, false] {
        assert_run_and_composed_view_parity(
            vec![
                start_a1(with_prov),
                finish_5m(0.4, "s-1"),
                fail(),
                start_a1(with_prov),
                cp_a1(json!({
                    "step": "seat-turn", "turn": 1, "input_tokens": 120,
                    "output_tokens": 2, "cache_write_tokens": 15, "cache_write_1h_tokens": 15
                })),
                cp_a1(json!({
                    "step": "claude-code-session-finished", "input_tokens": 120,
                    "output_tokens": 20, "total_cost_usd": 0.9, "session_id": "s-2"
                })),
            ],
            (Some(15), None, Some(15)),
            Some(0.9),
            Some("s-2"),
        );
    }
}

#[test]
fn providerless_reopen_pre_start_and_cross_attempt_opener_agree_in_views() {
    let fail = (
        EventType::EffectFailed,
        json!({"effect_id": "fx", "attempt_id": "a1"}),
    );

    // 4. Providerless reopen with SettledTiers on opening 2 keeps both openings separated.
    assert_run_and_composed_view_parity(
        vec![
            start_a1(false),
            turn_40(),
            fail,
            start_a1(false),
            turn_40(),
            finish_5m(0.4, "s-pl"),
        ],
        (Some(80), Some(40), None),
        Some(0.4),
        Some("s-pl"),
    );

    // 5. Pre-start turn before first sited start sums 80; before providerless start dedups to 40.
    assert_run_and_composed_view_parity(
        vec![turn_40(), start_a1(true), turn_40()],
        (Some(80), None, None),
        None,
        None,
    );
    assert_run_and_composed_view_parity(
        vec![turn_40(), start_a1(false), turn_40()],
        (Some(40), None, None),
        None,
        None,
    );

    // 6. Late session-started naming an earlier finished attempt (a1) after a2 finished
    // preserves a1's last_attempt_cost across both run_view and composed_view.
    let start_a2 = (
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a2", "provenance": [{"member": null, "provider": "anthropic"}]}),
    );
    let finish_a2 = (
        EventType::EffectCheckpointed,
        json!({
            "effect_id": "fx",
            "attempt_id": "a2",
            "checkpoint": {
                "step": "claude-code-session-finished", "input_tokens": 120,
                "output_tokens": 20, "cache_write_tokens": 15,
                "cache_write_1h_tokens": 15, "total_cost_usd": 0.8, "session_id": "s-2"
            }
        }),
    );
    assert_run_and_composed_view_parity(
        vec![
            start_a1(true),
            turn_40(),
            finish_5m(0.5, "s-1"),
            start_a2,
            finish_a2,
            cp_a1(json!({"step": "session-started", "session_id": "s-1-late"})),
        ],
        (Some(55), Some(40), Some(15)),
        Some(0.5),
        Some("s-1-late"),
    );
}

#[test]
fn many_named_attempts_agree_in_views_without_quadratic_scan() {
    let mut steps = Vec::with_capacity(2_010);
    for i in 0..1_000u64 {
        let id = format!("a{i}");
        steps.push((
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": id,
                   "provenance": [{"member": null, "provider": "anthropic"}]}),
        ));
        steps.push((
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx",
                "attempt_id": id,
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "input_tokens": 10,
                    "output_tokens": 3,
                    "cache_write_tokens": 4,
                    "cache_write_5m_tokens": 4,
                    "total_cost_usd": 0.01,
                    "session_id": format!("s-{i}")
                }
            }),
        ));
    }
    // Reopen a0 so its newer finishing checkpoint supersedes opening 0 across both views.
    steps.push((
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a0",
               "provenance": [{"member": null, "provider": "anthropic"}]}),
    ));
    steps.push((
        EventType::EffectCheckpointed,
        json!({
            "effect_id": "fx",
            "attempt_id": "a0",
            "checkpoint": {
                "step": "claude-code-session-finished",
                "input_tokens": 20,
                "output_tokens": 7,
                "cache_write_tokens": 4,
                "cache_write_1h_tokens": 4,
                "total_cost_usd": 0.25,
                "session_id": "s-a0-reopen"
            }
        }),
    ));
    assert_run_and_composed_view_parity(
        steps,
        (Some(4_000), Some(3_996), Some(4)),
        Some(0.25),
        Some("s-a0-reopen"),
    );
}
