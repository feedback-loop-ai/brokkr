use super::*;
use brokkr_core::fold::Status;
use serde::Deserialize;
use serde_json::json;

#[path = "../../../tests/support/envelope.rs"]
pub(crate) mod envelope_builder;
use envelope_builder::EnvelopeBuilder;
pub(crate) mod cache_hit;
#[path = "../../../tests/support/run_state.rs"]
mod run_state;

#[path = "../../../tests/support/late_wait.rs"]
pub(crate) mod late_wait;
use run_state::{run_state, standing};
mod capability_calls;
mod entry;
#[path = "../../../tests/support/entry_records.rs"]
mod entry_records;
mod returns;

const T0: &str = "2026-01-01T00:00:00Z";
const T1: &str = "2026-01-01T00:00:05Z";
const T2: &str = "2026-01-01T00:02:03Z";
const T3: &str = "2026-01-01T01:05:00Z";
pub(crate) fn ev(seq: u64, event_type: EventType, payload: Value, at: &str) -> EventEnvelope {
    EnvelopeBuilder::new(event_type, payload)
        .run("r1")
        .correlation("corr")
        .seq(seq)
        .event_id(format!("ev{seq}"))
        .at(at)
        .previous("")
        .build()
}
fn caused(mut event: EventEnvelope, cause: &str) -> EventEnvelope {
    event.causation_id = Some(cause.to_string());
    event
}
pub(crate) fn state(phase: Option<&str>, status: Status, last_decision: Option<Value>) -> RunState {
    let mut state = run_state("r1", 7, standing(status, "needs a human"));
    state.phase = phase.map(str::to_string);
    state.last_decision = last_decision.map(|decision| Decided::deserialize(&decision).unwrap());
    state.feature = Some("feat".to_string());
    state
}
/// A run parked in `phase` with the stated `reason` the fold carries.
pub(crate) fn parked_state(phase: &str, reason: &str) -> RunState {
    let mut state = run_state("r1", 7, standing(Status::AwaitingOperator, reason));
    state.phase = Some(phase.to_string());
    state
}
/// A listed run with no refusal, residual, ending or last event: the fleet fixtures' one builder.
pub(crate) fn listed<'a>(
    run_id: &'a str,
    feature: &'a str,
    created_at: &'a str,
    state: Option<&'a RunState>,
) -> RunEntry<'a> {
    RunEntry {
        waits: Default::default(),
        park_cause: None,
        run_id,
        feature,
        created_at,
        last_recorded_at: None,
        state,
        detail: None,
        residuals: &[],
        closing: None,
    }
}
/// A single seat that starts, turns, finishes its session and succeeds.
pub(crate) fn seat_journal() -> Vec<EventEnvelope> {
    vec![
        ev(1, EventType::RunStarted, json!({"feature": "build it"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "intake", "phase": "intake"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "seat-turn", "turn": 1, "tool": "Read",
                                  "target": "crates/brokkr-view/src/lib.rs"}}),
            T0,
        ),
        ev(
            6,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "claude-session-finished",
                                  "transcript": {"kind": "claude-session",
                                    "locator": "sess-1",
                                    "home": "/home/operator/.claude/projects"},
                                  "total_cost_usd": 0.03125}}),
            T1,
        ),
        ev(
            7,
            EventType::EffectSucceeded,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "result": {"result": "intook"}}),
            T2,
        ),
    ]
}
// ------------------------------------------------------------- AC-1
// AC-1 (no I/O, no clock, no terminal concept) has one home:
// crates/brokkr-cli/tests/layering/ lexes every production file of this
// crate against a closed std allowlist and holds its manifest to a closed
// dependency set (decision 0071 ruling 1, #336).
// ------------------------------------------------------ small helpers
#[test]
fn js_truthiness_and_the_fixed_tables_are_ported_whole() {
    assert!(!truthy(None));
    assert!(!truthy(Some(&Value::Null)));
    assert!(!truthy(Some(&json!(false))));
    assert!(truthy(Some(&json!(true))));
    assert!(!truthy(Some(&json!(0))));
    assert!(truthy(Some(&json!(2))));
    assert!(!truthy(Some(&json!(""))));
    assert!(truthy(Some(&json!("x"))));
    assert!(truthy(Some(&json!({"a": 1}))));
    assert_eq!(Status::Running.as_str(), "running");
    assert_eq!(Status::AwaitingOperator.as_str(), "awaiting_operator");
    assert_eq!(Status::Completed.as_str(), "completed");
    assert_eq!(Status::Stopped.as_str(), "stopped");
    // Each type's wire name is `EventType::as_str`'s, pinned in brokkr-core.
    assert_eq!(type_tail("effect/succeeded"), "succeeded");
    assert_eq!(type_tail("bare"), "");

    assert_eq!(
        terminal_status(EventType::EffectSucceeded),
        Some(WORKING).map(|_| ("succeeded", "completed"))
    );
    assert_eq!(
        terminal_status(EventType::EffectFailed),
        Some(("failed", "stopped"))
    );
    assert_eq!(
        terminal_status(EventType::EffectIndeterminate),
        Some(("indeterminate", "awaiting_operator"))
    );
    assert_eq!(terminal_status(EventType::RunStarted), None);

    // `working` really is in the member allowlist: a member can be
    // pinned to working by its own outcome after the effect concluded.
    assert_eq!(outcome_status("working"), Some(("working", "running")));
    assert_eq!(
        outcome_status("succeeded"),
        Some(("succeeded", "completed"))
    );
    assert_eq!(outcome_status("failed"), Some(("failed", "stopped")));
    assert_eq!(
        outcome_status("indeterminate"),
        Some(("indeterminate", "awaiting_operator"))
    );
    assert_eq!(outcome_status("elsewhere"), None);

    assert_eq!(
        outcome_state("succeeded"),
        Some(("finished", "on-phosphor"))
    );
    assert_eq!(outcome_state("failed"), Some(("failed", "on-halt")));
    assert_eq!(
        outcome_state("indeterminate"),
        Some(("indeterminate", "on-park"))
    );
    assert_eq!(outcome_state("working"), None);

    assert_eq!(
        severity_class(&json!({"severity": "flagged"})),
        "awaiting_operator"
    );
    assert_eq!(severity_class(&json!({"severity": "hard"})), "stopped");
    assert_eq!(severity_class(&json!({"severity": "normal"})), "");
    assert_eq!(
        severity_class(&json!({})),
        "",
        "an unlisted severity is no class"
    );
    assert_eq!(severity_class(&json!({"severity": "urgent"})), "");

    assert_eq!(
        result_token(&json!({"result": {"result": "ok"}})),
        Some("ok")
    );
    assert_eq!(result_token(&json!({"result": "ok"})), Some("ok"));
    assert_eq!(result_token(&json!({"result": 3})), None);
    assert_eq!(result_token(&json!({})), None);

    assert_eq!(display_or_mark(None), "?");
    assert_eq!(display_or_mark(Some(&Value::Null)), "?");
    assert_eq!(display_or_mark(Some(&json!("design"))), "design");
}

// ------------------------------------------------------------- AC-5/6

#[test]
fn fmt_dur_and_age_hit_every_boundary_the_console_has() {
    assert_eq!(fmt_dur(T0, "2026-01-01T00:00:59Z").as_deref(), Some("59s"));
    // Math.round is half-up: 59500ms is a minute, not 59 seconds.
    assert_eq!(
        fmt_dur(T0, "2026-01-01T00:00:59.500Z").as_deref(),
        Some("1m00s"),
        "seconds are zero-padded below an hour"
    );
    assert_eq!(fmt_dur(T0, T2).as_deref(), Some("2m03s"));
    // At an hour and above, seconds are dropped entirely.
    assert_eq!(fmt_dur(T0, T3).as_deref(), Some("1h05m"));
    assert_eq!(fmt_dur(T2, T0), None, "a negative delta is no duration");
    assert_eq!(fmt_dur(T0, "not a time"), None);
    assert_eq!(fmt_dur("not a time", T0), None);
    assert_eq!(age(T0, T2).as_deref(), Some("2m03s"));
}

#[test]
fn short_target_keeps_the_informative_tail() {
    let short = "src/lib.rs";
    assert_eq!(
        short_target(short),
        short,
        "44 code units or fewer, verbatim"
    );
    // Accumulation stops when one more segment would pass 40.
    assert_eq!(
        short_target("crates/brokkr-view/src/derivation/participants/activity.rs"),
        "…/src/derivation/participants/activity.rs"
    );
    // Accumulation can instead run out of segments: everything but the
    // head still fits, so the loop ends on its own condition.
    assert_eq!(
        short_target("aaaaaaaaaa/bb/cc/dddddddddddddddddddddddddddddddddd"),
        "…/bb/cc/dddddddddddddddddddddddddddddddddd"
    );
    // A single segment has nothing to accumulate.
    assert_eq!(
        short_target("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        "…/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    // A é-bearing target counts UTF-16 code units, not bytes.
    let accented = "répertoire/répertoire/répertoire/répertoire/fichier.rs";
    assert_eq!(
        short_target(accented),
        "…/répertoire/répertoire/fichier.rs",
        "code units, not bytes: a byte count would stop a segment early"
    );
}

#[test]
fn clamp_truncates_on_char_boundaries() {
    assert_eq!(clamp("abc", 0), "");
    assert_eq!(clamp("abc", 3), "abc");
    assert_eq!(clamp("abcdef", 4), "abc…");
    assert_eq!(clamp("ééééé", 3), "éé…", "multi-byte chars never split");
}

// ------------------------------------------------------------ AC-15

#[test]
fn run_rows_are_newest_first_and_carry_the_whole_feature() {
    let running = state(Some("design"), Status::Running, None);
    let entries = [
        RunEntry {
            waits: Default::default(),
            detail: Some(Quarantine::DoesNotFold.in_words("event 93: OperatorAccepted")),
            ..listed("old", "the older feature", T0, None)
        },
        listed("new", "the newer feature", T1, Some(&running)),
    ];
    let view = run_rows(&entries, &[]);
    assert_eq!(view.count, 2);
    assert_eq!(view.view_version, VIEW_VERSION);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["runs"][0]["run_id"], "new");
    assert_eq!(json["runs"][0]["status"], "running");
    assert_eq!(json["runs"][0]["status_known"], true);
    assert_eq!(json["runs"][0]["phase"], "design");
    assert_eq!(json["runs"][0]["seq"], 7);
    assert_eq!(json["runs"][0]["feature"], "the newer feature");
    // A journal that does not fold carries no status — not a guessed one.
    assert_eq!(json["runs"][1]["run_id"], "old");
    assert_eq!(json["runs"][1]["status"], Value::Null);
    assert_eq!(json["runs"][1]["status_known"], false);
    assert_eq!(json["runs"][1]["seq"], Value::Null);
    // …and it says why, in the fold's own words. A row that reads `?`
    // with no reason is the same blindness one row further in.
    assert_eq!(json["runs"][1]["detail"], "event 93: OperatorAccepted");
    assert_eq!(json["runs"][1]["quarantine"], "does_not_fold");
    assert_eq!(json["runs"][0]["detail"], Value::Null);
    assert_eq!(json["runs"][0]["quarantine"], Value::Null);
}

/// A many-hearth world's fleet is grouped by realm and never merged
/// (decision 0026 rulings 3 and 5): each section is the SAME derivation
/// `run_rows` produces for one journal, arranged under the realm it was
/// read from, and the world's count is a sum rather than a fold.
#[test]
fn fleet_rows_group_by_realm_and_never_merge_two_journals() {
    let running = state(Some("design"), Status::Running, None);
    let alpha = [
        listed("a-old", "alpha's older feature", T0, Some(&running)),
        listed("a-new", "alpha's newer feature", T1, Some(&running)),
    ];
    let beta = [RunEntry {
        waits: Default::default(),
        detail: Some(Quarantine::DoesNotFold.in_words("event 4: the journal does not fold")),
        ..listed("b-one", "beta's only feature", T1, None)
    }];
    let view = fleet_rows(
        &[
            HearthEntries {
                realm: "alpha",
                journal: "a/forge.db",
                entries: &alpha,
                detail: None,
            },
            HearthEntries {
                realm: "beta",
                journal: "b/forge.db",
                entries: &beta,
                detail: None,
            },
            HearthEntries {
                realm: "gamma",
                journal: "c/forge.db",
                entries: &[],
                detail: Some("unable to open database file"),
            },
        ],
        &[],
    );
    assert_eq!(view.view_version, VIEW_VERSION);
    assert_eq!(view.count, 3, "the world's runs, summed and not merged");
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["realms"][0]["realm"], "alpha");
    assert_eq!(json["realms"][0]["journal"], "a/forge.db");
    assert_eq!(json["realms"][0]["count"], 2);
    // Newest first WITHIN a hearth: the ordering rule is per journal,
    // because there is no ordering across journals to have.
    assert_eq!(json["realms"][0]["runs"][0]["run_id"], "a-new");
    assert_eq!(json["realms"][0]["runs"][1]["run_id"], "a-old");
    assert_eq!(json["realms"][1]["realm"], "beta");
    assert_eq!(json["realms"][1]["runs"][0]["run_id"], "b-one");
    assert_eq!(
        json["realms"][1]["runs"][0]["detail"],
        "event 4: the journal does not fold"
    );
    // A hearth whose journal would not open lists nothing and says why;
    // the rest of the world is still listed.
    assert_eq!(json["realms"][2]["count"], 0);
    assert_eq!(json["realms"][2]["detail"], "unable to open database file");
    assert_eq!(json["realms"][0]["detail"], Value::Null);
}

/// A world with one hearth derives exactly what `run_rows` derives for
/// it — the grouping is an arrangement, never a second derivation.
#[test]
fn one_hearth_groups_to_the_same_rows_run_rows_derives() {
    let running = state(Some("design"), Status::Running, None);
    let entries = [listed("solo", "the one feature", T0, Some(&running))];
    let flat = serde_json::to_value(run_rows(&entries, &[])).unwrap();
    let grouped = serde_json::to_value(fleet_rows(
        &[HearthEntries {
            realm: "brokkr",
            journal: "j.db",
            entries: &entries,
            detail: None,
        }],
        &[],
    ))
    .unwrap();
    assert_eq!(grouped["realms"][0]["runs"], flat["runs"]);
    assert_eq!(grouped["count"], flat["count"]);
}

/// A run whose journal does not fold is the loudest thing in a fleet:
/// it travels as a finding, cited by the sequence the fold refused at,
/// so the operator's aide can propose about it instead of losing it.
#[test]
fn a_quarantined_run_becomes_a_finding_that_cites_where_the_fold_stopped() {
    let finding = quarantine_finding(
        "tui-graph-run",
        93,
        "event 93: OperatorAccepted is impossible at cursor EffectInFlight",
    );
    assert_eq!(finding.run_id, "tui-graph-run");
    assert_eq!(finding.seq, 93);
    assert_eq!(finding.input, "journal_folds");
    assert_eq!(finding.value, "false");
    // The evaluator ruled nothing here: the claim is the fleet read's.
    assert_eq!(finding.phase, ABSENT);
    assert_eq!(finding.rule_id, ABSENT);
    assert_eq!(
        finding.line,
        "tui-graph-run seq 93 · journal does not fold · \
         event 93: OperatorAccepted is impossible at cursor EffectInFlight"
    );
}

// ------------------------------------------------------------ AC-2/4

#[test]
fn a_seat_participant_carries_its_attempts_turns_cost_and_activity() {
    let events = seat_journal();
    let view = run_view(&events, None);
    let json = serde_json::to_value(&view).unwrap();
    let part = &json["participants"][0];
    assert_eq!(part["key"], "eff1");
    assert_eq!(part["label"], "intake");
    assert_eq!(part["member"], Value::Null);
    assert_eq!(part["phase"], "intake");
    assert_eq!(part["status"], "succeeded");
    assert_eq!(part["status_class"], "completed");
    assert_eq!(part["attempts"], 1);
    assert_eq!(part["turns"], 1);
    assert_eq!(part["turns_cell"]["text"], "1");
    assert_eq!(part["turns_cell"]["absent"], false);
    // The console's toFixed rounding, not Rust's.
    assert_eq!(part["cost_cell"]["text"], "$0.0313");
    assert_eq!(part["cost_aggregated"], false);
    assert_eq!(part["session_id"], "sess-1");
    // Concluded: the result token and how long the work took.
    assert_eq!(part["activity"]["text"], "intook · 2m03s");
    assert_eq!(part["activity"]["absent"], false);
    assert_eq!(
        part["terminal_line"]["text"],
        format!("effect/succeeded · {T2}")
    );
    assert_eq!(part["checkpoints"][0]["step"], "Read");
    assert_eq!(part["checkpoints"][0]["turn"]["text"], "1");
    assert_eq!(
        part["checkpoints"][0]["target"]["text"],
        "crates/brokkr-view/src/lib.rs"
    );
    assert_eq!(part["checkpoints"][0]["target_full"], Value::Null);
    assert_eq!(part["checkpoints"][1]["step"], "claude-session-finished");
    assert_eq!(part["checkpoints"][1]["turn"]["text"], ABSENT);
    assert_eq!(
        part["checkpoints"][1]["turn"]["note"],
        "not a numbered turn"
    );
    assert_eq!(part["checkpoints"][1]["target"]["absent"], true);
    assert_eq!(view.event_count, 7);
}

// ------------------------------------------- tokens where dollars aren't

/// A codex seat as `docs/evidence/brokkr-export-gains-redact-a-san-c5d011df.ndjson`
/// journals one: `turn-started`/`turn-completed` where claude journals
/// `seat-turn`, per-turn token counts, and — the whole point — no
/// `total_cost_usd` anywhere, because a subscription harness reports no
/// marginal price and the adapter invents none.
///
/// Each element is one turn's `turn-completed` usage. The finished
/// checkpoint repeats aggregate usage; the view must prefer the turns
/// and never count that repetition again.
fn codex_journal(turns: Vec<Value>) -> Vec<EventEnvelope> {
    let mut events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
    ];
    let mut session = json!({"step": "codex-session-finished", "exit_code": 0,
                             "session_id": "01a05992-e55c-7fc1-852a-0bbe590fcc2e"});
    for (index, usage) in turns.into_iter().enumerate() {
        let turn = index as u64 + 1;
        let seq = events.len() as u64 + 1;
        events.push(ev(
            seq,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"harness": "codex", "step": "turn-started", "turn": turn}}),
            T0,
        ));
        let mut checkpoint = usage;
        checkpoint["harness"] = json!("codex");
        checkpoint["step"] = json!("turn-completed");
        checkpoint["turn"] = json!(turn);
        for key in [
            "input_tokens",
            "cache_read_tokens",
            "cache_write_tokens",
            "output_tokens",
        ] {
            if let Some(value) = checkpoint.get(key).and_then(Value::as_u64) {
                session[key] = json!(session[key].as_u64().unwrap_or_default() + value);
            }
        }
        let seq = events.len() as u64 + 1;
        events.push(ev(
            seq,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1", "checkpoint": checkpoint}),
            T0,
        ));
    }
    let seq = events.len() as u64 + 1;
    events.push(ev(
        seq,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att1", "checkpoint": session}),
        T1,
    ));
    let seq = events.len() as u64 + 1;
    events.push(ev(
        seq,
        EventType::EffectSucceeded,
        json!({"effect_id": "eff1", "attempt_id": "att1", "result": {"result": "complete"}}),
        T2,
    ));
    events
}

/// A two-member panel, each member's telemetry given as the
/// `turn-completed`-or-`seat-turn` checkpoint it journals and the
/// finished checkpoint that closes it.
fn panel_of(members: Vec<(&str, Value, Value)>) -> Vec<EventEnvelope> {
    let mut events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
    ];
    for (member, working, finished) in members {
        for mut checkpoint in [working, finished] {
            checkpoint["member"] = json!(member);
            let seq = events.len() as u64 + 1;
            events.push(ev(
                seq,
                EventType::EffectCheckpointed,
                json!({"effect_id": "eff1", "attempt_id": "att1", "checkpoint": checkpoint}),
                T0,
            ));
        }
    }
    let seq = events.len() as u64 + 1;
    events.push(ev(
        seq,
        EventType::EffectSucceeded,
        json!({"effect_id": "eff1", "attempt_id": "att1", "result": {"result": "designed"}}),
        T2,
    ));
    events
}

#[test]
fn a_codex_seat_shows_its_tokens_where_a_price_would_be() {
    // The wager's crew-B numbers exactly: 3,975,322 input tokens, of
    // which 3,830,272 were cache reads, and 14,051 output. The cache
    // reads sit INSIDE the input count — a cache hit is still an input
    // token, billed differently — so the total is input + output only.
    let events = codex_journal(vec![json!({
        "input_tokens": 3_975_322, "cache_read_tokens": 3_830_272, "output_tokens": 14_051
    })]);
    let view = run_view(&events, None);
    let part = &view.participants[0];
    assert_eq!(part.cost, None, "no price was reported, so none is claimed");
    assert_eq!(part.cost_cell.text, "3.99M tok");
    assert!(!part.cost_cell.absent);
    assert_eq!(part.cost_cell.note, None);
    assert!(
        !part.cost_cell.text.contains('$'),
        "a token count is never money"
    );
    assert_eq!(part.usage.as_ref().unwrap().input_tokens, Some(3_975_322));
    assert_eq!(part.usage.as_ref().unwrap().output_tokens, Some(14_051));
    assert_eq!(part.usage.as_ref().unwrap().total_tokens, Some(3_989_373));
    assert_eq!(
        part.usage.as_ref().unwrap().cache_read_tokens,
        Some(3_830_272)
    );
    assert!(part.usage.as_ref().unwrap().cache_write_tokens.is_none());
    assert_eq!(part.checkpoints[1].usage.text, part.usage_cell.text);
    // The turns gap: not one `seat-turn` in this journal, and the seat
    // shows the turn it took rather than an absence mark.
    assert_eq!(part.turns, Some(1));
    assert_eq!(part.turns_cell.text, "1");
    assert!(!part.turns_cell.absent);
    assert_eq!(
        part.session_id.as_deref(),
        Some("01a05992-e55c-7fc1-852a-0bbe590fcc2e")
    );
}

#[test]
fn a_multi_turn_codex_seat_sums_its_turns_rather_than_its_last_one() {
    let events = codex_journal(vec![
        json!({"input_tokens": 200_000, "cache_read_tokens": 180_000, "output_tokens": 5_000}),
        json!({"input_tokens": 100_000, "cache_read_tokens": 90_000, "output_tokens": 7_000}),
    ]);
    let view = run_view(&events, None);
    let part = &view.participants[0];
    // 205,000 + 107,000. The finished checkpoint repeats that aggregate;
    // reading it as well as the turns would print `624k tok`.
    assert_eq!(part.cost_cell.text, "312k tok");
    assert_eq!(
        part.turns,
        Some(2),
        "the highest turn number, as with seat-turn"
    );
    assert_eq!(part.turns_cell.text, "2");
}

#[test]
fn a_codex_seat_with_no_usage_journaled_keeps_the_absence_mark() {
    // A turn ran and closed and the harness counted nothing with it.
    // There is no price and no token count, so the cell says nothing —
    // which is the honest answer, not a zero.
    let events = codex_journal(vec![json!({})]);
    let view = run_view(&events, None);
    let part = &view.participants[0];
    assert_eq!(part.cost, None);
    assert_eq!(part.cost_cell.text, ABSENT);
    assert!(part.cost_cell.absent);
    assert_eq!(
        part.cost_cell.note.as_deref(),
        Some("no session cost or token usage recorded")
    );
    assert_eq!(
        part.turns_cell.text, "1",
        "a turn that counted no tokens is still a turn"
    );
}

#[test]
fn a_priced_claude_seat_shows_dollars_and_its_token_record_in_separate_cells() {
    let mut events = codex_journal(vec![json!({
        "input_tokens": 300_000, "cache_read_tokens": 250_000,
        "cache_write_tokens": 42_000, "output_tokens": 12_000
    })]);
    // The same seat on a harness that DOES report a price. The price is
    // the answer; the token count is what fills the cell in its absence,
    // never a second opinion printed beside it.
    let session = events
        .iter_mut()
        .find(|event| event.payload["checkpoint"]["step"] == "codex-session-finished")
        .expect("the helper journals a finished session");
    session.payload["checkpoint"]["total_cost_usd"] = json!(0.03125);
    let view = run_view(&events, None);
    let part = &view.participants[0];
    assert_eq!(part.cost, Some(0.03125));
    assert_eq!(part.cost_cell.text, "$0.0313");
    assert!(
        !part.cost_cell.text.contains("tok"),
        "dollars and tokens never share a cell"
    );
    assert_eq!(
        part.usage_cell.text,
        "312k tok · in 300k tok · out 12k tok · cache read 250k tok · cache write 42k tok"
    );
    assert_eq!(
        part.usage.as_ref().unwrap().cache_write_tokens,
        Some(42_000)
    );
}

#[test]
fn a_panel_of_unpriced_members_sums_their_tokens_with_a_sigma() {
    let events = panel_of(vec![
        (
            "simplicity",
            json!({"step": "turn-completed", "turn": 1,
                   "input_tokens": 200_000, "output_tokens": 12_000}),
            json!({"step": "codex-session-finished", "session_id": "s1"}),
        ),
        (
            "robustness",
            json!({"step": "turn-completed", "turn": 1,
                   "input_tokens": 290_000, "output_tokens": 10_000}),
            json!({"step": "codex-session-finished", "session_id": "s2"}),
        ),
    ]);
    let view = run_view(&events, None);
    let parent = &view.participants[0];
    assert_eq!(parent.cost_cell.text, "Σ 512k tok");
    assert!(
        !parent.cost_aggregated,
        "there was no cost to aggregate — the Σ here is over tokens"
    );
    assert_eq!(parent.cost, None);
    assert_eq!(
        view.participants[1].cost_cell.text, "212k tok",
        "no Σ on a member"
    );
    assert_eq!(view.participants[2].cost_cell.text, "300k tok");
}

#[test]
fn a_parent_with_its_own_tokens_does_not_aggregate_its_members() {
    let mut events = panel_of(vec![
        (
            "simplicity",
            json!({"step": "turn-completed", "turn": 1,
                   "input_tokens": 200_000, "output_tokens": 12_000}),
            json!({"step": "codex-session-finished", "session_id": "s1"}),
        ),
        (
            "robustness",
            json!({"step": "turn-completed", "turn": 1,
                   "input_tokens": 290_000, "output_tokens": 10_000}),
            json!({"step": "codex-session-finished", "session_id": "s2"}),
        ),
    ]);
    // The seat counted tokens of its own. Its own count is the answer —
    // a Σ over its members would be a second, different claim about the
    // same seat, which is what the cost rule already refuses.
    let seq = events.len() as u64 + 1;
    events.push(ev(
        seq,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att1",
               "checkpoint": {"step": "turn-completed", "turn": 1,
                              "input_tokens": 40_000, "output_tokens": 2_000}}),
        T0,
    ));
    let view = run_view(&events, None);
    let parent = &view.participants[0];
    assert_eq!(parent.cost_cell.text, "42k tok");
    assert!(
        !parent.cost_cell.text.starts_with('Σ'),
        "its own telemetry, so nothing was aggregated"
    );
}

#[test]
fn a_sigma_whose_members_disagree_in_kind_stays_in_dollars() {
    let events = panel_of(vec![
        (
            "priced",
            json!({"step": "seat-turn", "turn": 1, "tool": "Write"}),
            json!({"step": "claude-session-finished", "session_id": "s1",
                   "total_cost_usd": 0.25}),
        ),
        (
            "unpriced",
            json!({"step": "turn-completed", "turn": 1,
                   "input_tokens": 290_000, "output_tokens": 10_000}),
            json!({"step": "codex-session-finished", "session_id": "s2"}),
        ),
    ]);
    let view = run_view(&events, None);
    let parent = &view.participants[0];
    // The Σ is a dollar total over the members that reported dollars. It
    // does not grow by a token and it does not print one: a roll-up that
    // mixed the units would be a number nothing in the world matches.
    assert_eq!(parent.cost_cell.text, "Σ $0.2500");
    assert!(parent.cost_aggregated);
    assert_eq!(parent.last_attempt_cost, Some(0.25));
    assert!(!parent.cost_cell.text.contains("tok"));
    // The unpriced member's tokens are not lost — they are on its own
    // row, in their own unit, one line below the Σ.
    assert_eq!(view.participants[2].cost_cell.text, "300k tok");
}

#[test]
fn the_token_humanizer_pins_its_three_tiers() {
    assert_eq!(fmt_tokens(0), "0 tok");
    assert_eq!(fmt_tokens(842), "842 tok");
    assert_eq!(fmt_tokens(999), "999 tok");
    // Half-up, the rounding every other humanized number here uses.
    assert_eq!(fmt_tokens(1_499), "1k tok");
    assert_eq!(fmt_tokens(1_500), "2k tok");
    assert_eq!(fmt_tokens(312_400), "312k tok");
    // The rounding picks the tier, so 999,999 reads as a million rather
    // than as the `1000k` a threshold check would print.
    assert_eq!(fmt_tokens(999_999), "1.00M tok");
    assert_eq!(fmt_tokens(3_989_373), "3.99M tok");
    assert_eq!(fmt_tokens(12_000_000), "12.00M tok");
    // Absurd input still reads as tokens and never as money.
    assert!(!fmt_tokens(u64::MAX).contains('$'));
}

#[test]
fn a_live_seat_shows_the_tool_and_a_shortened_target() {
    let mut events = seat_journal();
    events.truncate(5);
    events.push(ev(
        6,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att1",
               "checkpoint": {"step": "seat-turn", "turn": 4, "tool": "Edit",
                              "target": "crates/brokkr-view/src/derivation/participants/activity.rs"}}),
        T1,
    ));
    let view = run_view(&events, None);
    let part = &view.participants[0];
    assert_eq!(part.status, "working");
    assert_eq!(part.status_class, "running");
    assert_eq!(
        part.turns,
        Some(4),
        "turns is a max of the seat's own turns"
    );
    assert_eq!(part.activity.tool.as_deref(), Some("Edit"));
    assert_eq!(
        part.activity.target_short.as_deref(),
        Some("…/src/derivation/participants/activity.rs")
    );
    assert!(
        part.activity.target_full.is_some(),
        "shortened, so the full path rides along"
    );
    assert_eq!(
        part.activity.text,
        "Edit · …/src/derivation/participants/activity.rs"
    );
    assert_eq!(part.terminal_line.text, "no terminal event yet");
    assert!(part.terminal_line.absent);
    assert_eq!(part.cost_cell.text, ABSENT);
    assert_eq!(
        part.cost_cell.note.as_deref(),
        Some("no session cost or token usage recorded")
    );
    // The live block is a second scan and it is populated here.
    assert_eq!(view.live.len(), 1);
    assert_eq!(view.live[0].label, "intake");
    assert_eq!(view.live[0].text, "intake · turn 4 · Edit");
}

#[test]
fn a_live_seat_turn_without_a_tool_prints_the_js_undefined() {
    let events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "intake", "phase": "intake"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "seat-turn", "target": ""}}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    // JS string concatenation of an absent field yields the literal
    // `undefined`; the console prints exactly this today.
    assert_eq!(view.live[0].text, "intake · turn undefined · undefined");
    assert_eq!(view.participants[0].activity.text, "undefined");
    assert_eq!(
        view.participants[0].activity.tool.as_deref(),
        Some("undefined")
    );
    assert_eq!(view.participants[0].turns, None);
    assert_eq!(view.participants[0].turns_cell.text, ABSENT);
}

#[test]
fn a_terminal_for_a_stale_attempt_is_ignored_entirely() {
    let events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att2"}),
            T1,
        ),
        // A late terminal for the FIRST attempt: it must not conclude the
        // retry, must not set the status, and must contribute nothing —
        // no duration and no result token. A port matching on effect_id
        // alone would mark a retrying seat concluded.
        ev(
            4,
            EventType::EffectSucceeded,
            json!({"effect_id": "eff1", "attempt_id": "att1", "result": "stale"}),
            T2,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.participants[0].status, "working");
    assert_eq!(view.participants[0].attempts, 2);
    assert_eq!(view.participants[0].activity.text, ABSENT);
    assert_eq!(
        view.participants[0].activity.note.as_deref(),
        Some("no activity recorded")
    );
    // The live block still shows the open second attempt.
    assert_eq!(view.live[0].text, "implement · working");
}

#[test]
fn unknown_and_unkeyed_effect_events_are_skipped_not_repaired() {
    let events = vec![
        // No effect_id: not a participant, and not an error either.
        ev(1, EventType::EffectRequested, json!({"seat": "ghost"}), T0),
        // A known type naming an effect nobody requested.
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "nobody", "attempt_id": "a"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "phase": "intake"}),
            T0,
        ),
        // An event that names the effect but is not part of its lifecycle.
        ev(
            4,
            EventType::TransitionDecided,
            json!({"effect_id": "eff1", "rule_id": "R", "from": "intake", "next": "design"}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.participants.len(), 1);
    assert_eq!(view.participants[0].label, "?", "an unnamed seat is '?'");
    assert_eq!(view.participants[0].attempts, 0);
    // The live block is a different scan: it tracks the last start
    // globally, so an unrequested effect still opens it.
    assert_eq!(view.live[0].text, "? · working");
}

// -------------------------------------------------------------- AC-3

/// A panel: the parent seat carries no telemetry, its two members do.
fn panel_journal() -> Vec<EventEnvelope> {
    vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "design"}), T0),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "simplicity", "step": "seat-turn", "turn": 2,
                                  "tool": "Write"}}),
            T0,
        ),
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "robustness", "step": "seat-turn", "turn": 3,
                                  "tool": "Write"}}),
            T0,
        ),
        ev(
            6,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "simplicity", "step": "claude-session-finished",
                                  "session_id": "s1", "total_cost_usd": 0.03125}}),
            T1,
        ),
        ev(
            7,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "robustness", "step": "claude-session-finished",
                                  "session_id": "s2", "total_cost_usd": 0.25}}),
            T1,
        ),
        ev(
            8,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "simplicity", "step": "panel-member-finished",
                                  "outcome": "succeeded"}}),
            T1,
        ),
        ev(
            9,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "robustness", "step": "panel-member-finished",
                                  "outcome": "failed"}}),
            T1,
        ),
        ev(
            10,
            EventType::EffectSucceeded,
            json!({"effect_id": "eff1", "attempt_id": "att1", "result": {"result": "designed"}}),
            T2,
        ),
    ]
}

#[test]
fn a_panel_parent_aggregates_its_members_with_a_sigma() {
    let events = panel_journal();
    let view = run_view(&events, None);
    let parent = &view.participants[0];
    assert_eq!(parent.label, "design");
    assert_eq!(parent.member_count, 2);
    assert!(parent.cost_aggregated && parent.turns_aggregated);
    assert_eq!(parent.turns, Some(5), "Σ turns is a SUM across members");
    assert_eq!(parent.turns_cell.text, "Σ 5");
    assert_eq!(parent.cost_cell.text, "Σ $0.2813");
    assert_eq!(parent.activity.text, "designed · 2m03s");

    let simplicity = &view.participants[1];
    assert_eq!(simplicity.key, "eff1:simplicity");
    assert_eq!(simplicity.label, "design:simplicity");
    assert_eq!(simplicity.member.as_deref(), Some("simplicity"));
    assert_eq!(simplicity.status, "succeeded");
    assert!(!simplicity.cost_aggregated, "a member never aggregates");
    assert_eq!(simplicity.cost_cell.text, "$0.0313");
    assert_eq!(simplicity.turns_cell.text, "2", "no Σ on a member");
    assert_eq!(
        simplicity.terminal_line.text,
        format!("panel-member-finished · succeeded · {T1}")
    );

    // A member rules on its own outcome, not the effect's.
    let robustness = &view.participants[2];
    assert_eq!(robustness.status, "failed");
    assert_eq!(robustness.status_class, "stopped");
    assert_eq!(
        robustness.activity.text, "5s",
        "a member has no result token"
    );
}

#[test]
fn panel_and_terminal_rows_aggregate_one_or_several_served_models() {
    let with_models = |second: &str| {
        let mut events = panel_journal();
        for event in &mut events {
            let member = event
                .payload
                .pointer("/checkpoint/member")
                .and_then(Value::as_str);
            let model = match member {
                Some("simplicity") => Some("model-a"),
                Some("robustness") => Some(second),
                _ => None,
            };
            if let Some(model) = model {
                event.payload["checkpoint"]["model"] = json!(model);
            }
        }
        events
    };

    let one = run_view(&with_models("model-a"), None);
    assert_eq!(one.participants[0].served.model.text, "model-a");
    assert_eq!(one.journal.last().unwrap().served.model.text, "model-a");

    let several = run_view(&with_models("model-b"), None);
    assert_eq!(
        several.participants[0].served.model.text,
        "model-a, model-b"
    );
    assert_eq!(
        several.journal.last().unwrap().served.model.text,
        "model-a, model-b"
    );
}

/// The applied effort aggregates across a panel exactly as the served
/// model does: a panel whose members ran at one level says that level,
/// and one whose members disagreed says both rather than picking a
/// winner. Two seats hired at different efforts are not comparable, and
/// a parent row that hid the difference would be the thing decision 0035
/// exists to stop.
#[test]
fn a_panel_parent_reports_one_effort_or_every_effort_its_members_applied() {
    let with_efforts = |second: &str| {
        let mut events = panel_journal();
        for event in &mut events {
            let member = event
                .payload
                .pointer("/checkpoint/member")
                .and_then(Value::as_str);
            let effort = match member {
                Some("simplicity") => Some("high"),
                Some("robustness") => Some(second),
                _ => None,
            };
            if let Some(effort) = effort {
                event.payload["checkpoint"]["effort"] = json!(effort);
            }
        }
        events
    };

    let one = run_view(&with_efforts("high"), None);
    assert_eq!(one.participants[0].effort.text, "high");

    let several = run_view(&with_efforts("low"), None);
    assert_eq!(several.participants[0].effort.text, "high, low");

    // A panel whose members reported no effort at all leaves the parent
    // absent rather than inventing agreement between silences.
    let silent = run_view(&panel_journal(), None);
    assert!(silent.participants[0].effort.absent);
}

/// A record whose only accounting is its reasoning still says so. The
/// figure is a subset of an output the harness did not report, so there
/// is no total to carry it — and dropping it would lose a meter the
/// harness did report, which is the one thing this record must not do.
#[test]
fn a_record_carrying_only_reasoning_is_kept_rather_than_dropped() {
    let events = vec![
        ev(
            1,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": {
                "step": "turn-completed", "turn": 1,
                "reasoning_output_tokens": 9
            }}),
            T1,
        ),
    ];
    let view = run_view(&events, None);
    let usage = view.participants[0].usage.as_ref().unwrap();
    assert_eq!(usage.reasoning_output_tokens, Some(9));
    assert_eq!(usage.total_tokens, None);
    let cell = &view.participants[0].usage_cell.text;
    assert_eq!(cell, "reasoning 9 tok");
}

#[test]
fn a_parent_with_its_own_telemetry_does_not_aggregate() {
    let mut events = panel_journal();
    events.push(ev(
        11,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att1",
               "checkpoint": {"step": "claude-session-finished", "total_cost_usd": 1.5}}),
        T2,
    ));
    events.push(ev(
        12,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att1",
               "checkpoint": {"step": "seat-turn", "turn": 9, "tool": "Bash"}}),
        T2,
    ));
    let view = run_view(&events, None);
    let parent = &view.participants[0];
    assert!(!parent.cost_aggregated && !parent.turns_aggregated);
    assert_eq!(parent.cost_cell.text, "$1.5000");
    assert_eq!(parent.turns_cell.text, "9");
}

#[test]
fn a_parent_whose_members_report_nothing_says_so_rather_than_reading_empty() {
    let events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint": {"member": "a", "step": "note"}}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.participants[0].member_count, 1);
    assert_eq!(view.participants[0].activity.text, "1 members ↓");
    assert!(view.participants[0].activity.absent);
    assert_eq!(view.participants[0].cost_cell.text, ABSENT);
    // The member's own row: no panel-member-finished and no effect
    // terminal, so no duration either.
    assert_eq!(view.participants[1].activity.text, ABSENT);
}

#[test]
fn a_member_outcome_of_working_pins_the_member_after_the_effect_concluded() {
    let mut events = panel_journal();
    events.truncate(8);
    events.push(ev(
        9,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att1",
               "checkpoint": {"member": "robustness", "step": "panel-member-finished",
                              "outcome": "working"}}),
        T1,
    ));
    events.push(ev(
        10,
        EventType::EffectSucceeded,
        json!({"effect_id": "eff1", "attempt_id": "att1", "result": "designed"}),
        T2,
    ));
    let view = run_view(&events, None);
    let robustness = view
        .participants
        .iter()
        .find(|part| part.key == "eff1:robustness")
        .unwrap();
    assert_eq!(
        robustness.status, "working",
        "`working` is in the allowlist, so the console shows it here"
    );
    // Working with a last turn: the activity is the live tool again.
    assert_eq!(robustness.activity.text, "Write");
    assert_eq!(robustness.activity.target_short, None);
}

#[test]
fn a_null_member_outcome_falls_through_to_the_effects_own_terminal() {
    let events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "a", "step": "panel-member-finished",
                                  "outcome": null}}),
            T0,
        ),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "b", "step": "panel-member-finished"}}),
            T0,
        ),
        // A panel-member-finished with no member is not a member outcome.
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "panel-member-finished", "outcome": "succeeded"}}),
            T0,
        ),
        ev(
            6,
            EventType::EffectIndeterminate,
            json!({"effect_id": "eff1", "attempt_id": "att1", "reason": "vanished"}),
            T1,
        ),
    ];
    let view = run_view(&events, None);
    let member_a = &view.participants[1];
    assert_eq!(member_a.status, "indeterminate");
    assert_eq!(member_a.status_class, "awaiting_operator");
    assert_eq!(
        member_a.terminal_line.text,
        format!("effect/indeterminate · {T1}"),
        "a null outcome is not a conclusion"
    );
    // An ABSENT outcome is a conclusion, and prints the JS undefined.
    let member_b = &view.participants[2];
    assert_eq!(
        member_b.terminal_line.text,
        format!("panel-member-finished · undefined · {T0}")
    );
    assert_eq!(view.participants[0].status, "indeterminate");
}

// -------------------------------------------------------------- AC-14

#[test]
fn the_live_block_synthesizes_a_bare_seat_row_when_the_scan_found_nothing() {
    let events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "", "phase": "p"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        // A checkpoint for a DIFFERENT attempt contributes no live row.
        ev(
            3,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "other",
                   "checkpoint": {"step": "seat-turn", "turn": 1}}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    // `p.seat` truthiness: an empty seat name is not a name.
    assert_eq!(view.live.len(), 1);
    assert_eq!(view.live[0].label, "?");
    assert_eq!(view.live[0].text, "? · working");
}

#[test]
fn the_live_block_keeps_a_turn_over_a_later_bare_checkpoint() {
    let events = vec![
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "one", "step": "note"}}),
            T0,
        ),
        // A second bare checkpoint for a label already standing at
        // "working" leaves it where it is.
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "one", "step": "note"}}),
            T0,
        ),
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "one", "step": "seat-turn", "turn": 2, "tool": "Read"}}),
            T0,
        ),
        // A bare checkpoint after the turn must not erase it.
        ev(
            6,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "one", "step": "note"}}),
            T0,
        ),
        ev(
            7,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        // A checkpoint belonging to another effect entirely.
        ev(
            8,
            EventType::EffectCheckpointed,
            json!({"effect_id": "elsewhere", "attempt_id": "att1",
                   "checkpoint": {"step": "seat-turn", "turn": 9}}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.live.len(), 2);
    assert_eq!(view.live[0].text, "design:one · turn 2 · Read");
    assert_eq!(view.live[1].text, "design · working");
}

#[test]
fn a_matching_terminal_closes_the_live_block() {
    let view = run_view(&seat_journal(), None);
    assert!(view.live.is_empty());
}

// --------------------------------------------------------- AC-8, AC-9

#[test]
fn phase_names_are_unique_within_a_run_view() {
    // `visits` is a fold keyed by name, so a revisited phase is ONE
    // segment of the rail. Every surface selects a phase BY NAME —
    // `brokkr runs inspect --phase`, the console's `selectedPhase`, and now
    // `brokkr tui`'s graph cursor — so two segments sharing a name would
    // scope the wrong one, invisibly. The coupling is named here rather
    // than left silent; it is an invariant of the derivation, and no
    // renderer may assume it without this test standing behind it.
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": "design"}), T0),
        ev(3, EventType::PhaseEntered, json!({"phase": "intake"}), T1),
        ev(4, EventType::PhaseEntered, json!({"phase": "design"}), T2),
    ];
    let view = run_view(&events, None);
    let names: Vec<&str> = view
        .phases
        .iter()
        .map(|phase| phase.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["intake", "design"],
        "a revisited phase is one segment, in first-visit order"
    );
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "no two phases share a name");
    assert_eq!(view.phases[0].visits, 2);
    assert_eq!(view.phases[1].visits, 2);

    // And the same over a journal that carries real structure, so the
    // invariant is not an artefact of a rail with nothing on it.
    let view = run_view(&panel_journal(), None);
    let mut names: Vec<&str> = view
        .phases
        .iter()
        .map(|phase| phase.name.as_str())
        .collect();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "and over a structured run too");
}

#[test]
fn the_rail_records_the_road_back_once_per_pair_and_only_where_it_was_taken() {
    // Decision 0022's reforging, as the journal writes it: review rules
    // a security residual and the run goes BACK to implement, twice.
    // The revisit count is not the fact — `visits > 1` is necessary and
    // not sufficient — so the pair comes from the ruling that caused it.
    let back = json!({"from": "review", "next": "implement",
                      "result": "residual", "rule_id": "REVIEW-REFORGE"});
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(
            2,
            EventType::TransitionDecided,
            json!({"from": "intake", "next": "implement", "result": "resolved"}),
            T0,
        ),
        ev(
            3,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(4, EventType::PhaseEntered, json!({"phase": "review"}), T0),
        ev(5, EventType::TransitionDecided, back.clone(), T1),
        ev(
            6,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T1,
        ),
        ev(7, EventType::PhaseEntered, json!({"phase": "review"}), T2),
        ev(8, EventType::TransitionDecided, back, T2),
        ev(
            9,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T2,
        ),
    ];
    let view = run_view(&events, None);
    let named: Vec<(&str, u64, Vec<&str>)> = view
        .phases
        .iter()
        .map(|phase| {
            (
                phase.name.as_str(),
                phase.visits,
                phase
                    .returns
                    .iter()
                    .map(|road| road.from.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        named,
        [
            ("intake", 1, vec![]),
            // Two reforgings, ONE road: the count is the `×N` marker's
            // to carry, never a second entry here.
            ("implement", 3, vec!["review"]),
            ("review", 2, vec![]),
        ]
    );

    // The forward transition that opened the run recorded nothing: at
    // the moment it was ruled, `implement` had not been entered.
    let forward = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(
            2,
            EventType::TransitionDecided,
            json!({"from": "intake", "next": "implement", "result": "resolved"}),
            T0,
        ),
        ev(
            3,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
    ];
    assert!(run_view(&forward, None)
        .phases
        .iter()
        .all(|phase| phase.returns.is_empty()));

    // A ruling that parks carries no `next`, and one whose `from` the
    // journal lost carries no departure: neither is repaired into a
    // road, and neither loses the events around it.
    let ruined = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(
            2,
            EventType::TransitionDecided,
            json!({"from": "review", "next": null, "result": "residual"}),
            T0,
        ),
        ev(
            3,
            EventType::TransitionDecided,
            json!({"next": "intake", "result": "residual"}),
            T0,
        ),
    ];
    let view = run_view(&ruined, None);
    assert_eq!(view.phases.len(), 1);
    assert!(view.phases[0].returns.is_empty());
}

#[test]
fn a_phase_with_no_observed_effect_draws_one_plain_node() {
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": 7}), T0),
        ev(3, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.phases.len(), 1, "a non-string phase name is skipped");
    assert_eq!(view.phases[0].visits, 2);
    assert!(view.phases[0].plain);
    assert!(view.phases[0].columns.is_empty());
    assert!(
        view.phases[0].current,
        "the last visited phase, with no summary"
    );
}

#[test]
fn the_current_phase_comes_from_the_summary_when_it_was_visited() {
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": "design"}), T0),
    ];
    let visited = state(Some("intake"), Status::Running, None);
    let view = run_view(&events, Some(&visited));
    assert!(view.phases[0].current && !view.phases[1].current);
    // A phase the run never entered falls back to the last visited one.
    let elsewhere = state(Some("nowhere"), Status::Running, None);
    let view = run_view(&events, Some(&elsewhere));
    assert!(!view.phases[0].current && view.phases[1].current);
    // No phases at all: an empty rail, not an invented one.
    assert!(run_view(&[], None).phases.is_empty());
}

#[test]
fn a_panel_phase_renders_its_members_as_one_parallel_column() {
    let view = run_view(&panel_journal(), None);
    let phase = &view.phases[0];
    assert!(!phase.plain);
    assert_eq!(phase.columns.len(), 1);
    assert_eq!(phase.columns[0].label, None);
    assert_eq!(phase.columns[0].nodes.len(), 2);
    assert_eq!(phase.columns[0].nodes[0].label, "simplicity");
    assert_eq!(phase.columns[0].nodes[0].key, "eff1:simplicity");
    assert_eq!(phase.columns[0].nodes[0].state, "finished");
    assert_eq!(phase.columns[0].nodes[0].state_class, "on-phosphor");
    assert_eq!(phase.columns[0].nodes[1].state, "failed");
    assert_eq!(phase.columns[0].nodes[1].state_class, "on-halt");
}

#[test]
fn a_sequence_phase_renders_its_steps_in_finished_order_with_member_forks() {
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "design"}), T0),
        // An earlier effect for the same phase: the NEWEST one wins.
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "old", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint":
                   {"step": "sequence-step-finished", "step_name": "positions"}}),
            T0,
        ),
        // Repeats are deduped in first-observed order.
        ev(
            6,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint":
                   {"step": "sequence-step-finished", "step_name": "positions"}}),
            T0,
        ),
        ev(
            7,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint":
                   {"step": "sequence-step-finished"}}),
            T0,
        ),
        ev(
            8,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint":
                   {"member": "positions:simplicity", "step": "panel-member-finished",
                    "outcome": "succeeded"}}),
            T0,
        ),
        ev(
            9,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint":
                   {"member": "positions:robustness", "step": "seat-turn", "turn": 1}}),
            T0,
        ),
        // A member tag naming a step the sequence has not finished yet.
        ev(
            10,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint": {"member": "chief", "step": "note"}}),
            T0,
        ),
        // A finished step nobody tagged: a single node whose key names
        // no participant at all.
        ev(
            11,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint":
                   {"step": "sequence-step-finished", "step_name": "review"}}),
            T0,
        ),
        // A checkpoint with no checkpoint object at all.
        ev(
            12,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1"}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    let phase = &view.phases[0];
    assert!(!phase.plain);
    assert_eq!(phase.columns.len(), 3);
    // The finished step forks into its two members.
    assert_eq!(phase.columns[0].label.as_deref(), Some("positions"));
    assert_eq!(phase.columns[0].nodes[0].label, "simplicity");
    assert_eq!(phase.columns[0].nodes[0].state, "finished");
    assert_eq!(phase.columns[0].nodes[1].label, "robustness");
    assert_eq!(
        phase.columns[0].nodes[1].state, "finished",
        "a finished step is phosphor even without its own outcome"
    );
    // A finished step nobody tagged is one node, phosphor, naming no
    // participant of its own.
    assert_eq!(phase.columns[1].label, None);
    assert_eq!(phase.columns[1].nodes[0].label, "review");
    assert_eq!(phase.columns[1].nodes[0].key, "eff1:review");
    assert_eq!(phase.columns[1].nodes[0].state, "finished");
    // The unfinished step is a single node keyed on its tag.
    assert_eq!(phase.columns[2].label, None);
    assert_eq!(phase.columns[2].nodes[0].label, "chief");
    assert_eq!(phase.columns[2].nodes[0].key, "eff1:chief");
    assert_eq!(phase.columns[2].nodes[0].state, "active");
    assert_eq!(phase.columns[2].nodes[0].state_class, "in-active");
}

#[test]
fn a_structureless_phase_draws_one_node_labelled_by_its_seat() {
    let view = run_view(&seat_journal(), None);
    let phase = &view.phases[0];
    assert!(phase.plain);
    assert_eq!(phase.columns[0].nodes[0].label, "intake");
    assert_eq!(phase.columns[0].nodes[0].key, "eff1");
    assert_eq!(phase.columns[0].nodes[0].state, "finished");

    // An effect requested with no seat name draws the same `?` the
    // participant scan gives it.
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "solo"}), T0),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "phase": "solo"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "phase": "solo"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectRequested,
            json!({"effect_id": "eff2"}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.phases[0].columns[0].nodes[0].label, "?");
    // The repeat request in the same phase is one membership, not two.
    let row = view.journal.iter().find(|row| row.seq == 3).unwrap();
    assert_eq!(row.phases, vec!["solo".to_string()]);
}

#[test]
fn an_effect_failure_colours_its_node_by_the_effects_own_status() {
    let events = vec![
        ev(
            1,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectFailed,
            json!({"effect_id": "eff1", "attempt_id": "att1", "error": ""}),
            T1,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.phases[0].columns[0].nodes[0].state, "failed");
    assert_eq!(view.participants[0].activity.text, "5s");
    let row = view.journal.iter().find(|row| row.seq == 4).unwrap();
    assert_eq!(row.what.text, "implement");
    assert_eq!(row.what.problem, None, "an empty error is no problem line");
}

// ------------------------------------------------------ AC-10, AC-13

#[test]
fn the_summary_carries_its_keys_and_the_ruling_reads_the_last_decision() {
    let decision = json!({
        "rule_id": "DESIGN-OK", "severity": "flagged", "from": "design",
        "next": "implement", "result": "designed",
        "inputs": {"positions": 2}, "problem": "none really",
    });
    let parked = state(Some("design"), Status::AwaitingOperator, Some(decision));
    let view = run_view(&seat_journal(), Some(&parked));
    let json = serde_json::to_value(&view).unwrap();
    let summary = &json["summary"];
    for key in [
        "consecutive_failures",
        "cursor",
        "feature",
        "last_decision",
        "park_reason",
        "phase",
        "run_id",
        "seq",
        "status",
        "strategy",
    ] {
        assert!(summary.get(key).is_some(), "summarize() key {key}");
    }
    assert_eq!(summary["cursor"], "Idle");
    assert_eq!(summary["status"], "awaiting_operator");
    let ruling = &json["ruling"];
    assert_eq!(ruling["rule_id"], "DESIGN-OK");
    assert_eq!(ruling["severity_class"], "awaiting_operator");
    assert_eq!(ruling["from"], "design");
    assert_eq!(ruling["next"], "implement");
    assert_eq!(ruling["result"], "designed");
    assert_eq!(ruling["inputs"][0][0], "positions");
    assert_eq!(ruling["inputs"][0][1], "2");
    assert_eq!(ruling["problem"], "none really");
}

#[test]
fn the_strategy_is_shown_beside_the_triage_phase_only() {
    let events = vec![
        ev(1, EventType::RunStarted, json!({"feature": "route it"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": "triage"}), T0),
        ev(
            3,
            EventType::TransitionDecided,
            json!({"from":"triage", "result":"chore", "rule_id":"TRIAGE-CHORE",
                   "next":"implement", "severity":"normal", "inputs":{}, "problem":null}),
            T0,
        ),
        ev(
            4,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
    ];
    let mut folded = state(Some("implement"), Status::Running, None);
    folded.strategy = Some("chore".into());
    let view = run_view(&events, Some(&folded));
    assert_eq!(view.summary.unwrap().strategy.as_deref(), Some("chore"));
    assert_eq!(view.phases[0].name, "triage");
    assert_eq!(view.phases[0].strategy.as_deref(), Some("chore"));
    assert_eq!(view.phases[1].strategy, None);
}

#[test]
fn a_decision_without_a_rule_id_is_not_a_ruling() {
    // A decision is a typed record: one that is not an object, or names
    // no ruling phase, is refused by the fold before a view reads it.
    let decided = |payload: Value| Decided::deserialize(&payload).unwrap();
    assert!(ruling_of(None, None).is_none());
    let unruled = decided(json!({"from": "a", "result": "r"}));
    assert!(ruling_of(Some(&unruled), None).is_none());
    let bare = decided(json!({"from": "a", "rule_id": null, "result": "", "problem": null}));
    let bare = ruling_of(Some(&bare), None).unwrap();
    assert!(bare.superseded.is_none(), "no annotation, no mark");
    assert_eq!(bare.rule_id, "?");
    assert_eq!(bare.from, "a", "the ruling phase is always recorded");
    assert_eq!(bare.next, "?");
    assert_eq!(bare.result, None, "an empty result is no result");
    assert_eq!(bare.problem, None);
    assert!(bare.inputs.is_empty());
    assert_eq!(bare.severity_class, "");
}

#[test]
fn scope_tags_are_precomputed_so_no_surface_implements_the_predicate() {
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "design"}), T0),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        // A decision LEAVING design belongs to design; `next` is
        // deliberately not a match.
        ev(
            4,
            EventType::TransitionDecided,
            json!({"rule_id": "R", "from": "design", "next": "implement"}),
            T0,
        ),
        // phase and from naming the same phase is one membership.
        ev(
            5,
            EventType::RunParked,
            json!({"phase": "design", "from": "design", "reason": "stuck"}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.participants[0].phase.as_deref(), Some("design"));
    let by_seq = |seq: u64| {
        &view
            .journal
            .iter()
            .find(|row| row.seq == seq)
            .unwrap()
            .phases
    };
    assert_eq!(by_seq(1), &vec!["design".to_string()]);
    assert_eq!(by_seq(2), &vec!["design".to_string()]);
    assert_eq!(
        by_seq(3),
        &vec!["design".to_string()],
        "an effect rides its phase"
    );
    assert_eq!(by_seq(4), &vec!["design".to_string()]);
    assert_eq!(by_seq(5), &vec!["design".to_string()]);
}

// ----------------------------------------------------- AC-11, AC-12

#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn the_trail_classifies_every_event_type_it_knows() {
    let events = vec![
        ev(1, EventType::RunStarted, json!({"feature": "hello"}), T0),
        ev(2, EventType::RunStarted, json!({}), T0),
        ev(3, EventType::PhaseEntered, json!({"phase": "design"}), T0),
        ev(4, EventType::PhaseEntered, json!({}), T0),
        caused(
            ev(
                5,
                EventType::TransitionDecided,
                json!({"rule_id": "DESIGN-OK", "severity": "hard", "from": "design",
                       "next": "implement", "result": "designed", "problem": "a problem"}),
                T0,
            ),
            "ev3",
        ),
        ev(6, EventType::TransitionDecided, json!({}), T0),
        ev(
            7,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T0,
        ),
        ev(
            8,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T0,
        ),
        ev(
            9,
            EventType::EffectFailed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "error": "a very long error that the trail clamps"}),
            T0,
        ),
        // A terminal for an effect nobody requested falls back to the id.
        ev(
            10,
            EventType::EffectSucceeded,
            json!({"effect_id": "ghost", "result": {"result": "done"}}),
            T0,
        ),
        ev(11, EventType::EffectIndeterminate, json!({}), T0),
        ev(
            12,
            EventType::RunParked,
            json!({"reason": "operator needed"}),
            T0,
        ),
        ev(
            13,
            EventType::OperatorCommanded,
            json!({"command": "retry"}),
            T0,
        ),
        // A crafted causation id must not resolve through a prototype.
        caused(ev(14, EventType::RunCompleted, json!({}), T0), "__proto__"),
        ev(
            15,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1",
                   "checkpoint": {"step": "seat-turn", "tool": "Read", "member": "one"}}),
            T0,
        ),
        ev(
            16,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint": {"step": "seat-turn"}}),
            T0,
        ),
        ev(
            17,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "checkpoint": {}}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    let row = |seq: u64| view.journal.iter().find(|row| row.seq == seq).unwrap();

    // The 110-character clamp's ellipsis is UNCONDITIONAL.
    assert_eq!(row(1).what.text, "hello…");
    assert_eq!(row(2).what.text, "run started");
    assert_eq!(row(3).what.badge.as_deref(), Some("design"));
    assert_eq!(row(4).what.text, "?");
    assert_eq!(row(5).what.text, "DESIGN-OK design → implement · designed");
    assert_eq!(row(5).what.badge_class.as_deref(), Some("stopped"));
    assert_eq!(row(5).what.problem.as_deref(), Some("a problem"));
    assert_eq!(row(5).causation_seq, Some(3));
    assert_eq!(row(6).what.text, "? ? → ?");
    assert_eq!(row(6).what.problem, None);
    assert_eq!(row(9).what.text, "design");
    assert!(row(9).what.problem.is_some());
    assert_eq!(row(10).what.text, "ghost · done");
    assert_eq!(row(11).what.text, "?", "no effect id and no participant");
    assert_eq!(row(12).what.text, "operator needed");
    assert_eq!(
        row(13).what.text,
        "retry · commanded at seq 13",
        "the operator's command and seq"
    );
    assert_eq!(
        row(14).causation_seq,
        None,
        "an unknown causation is no arrow"
    );

    // The default trail hides checkpoints and effect plumbing.
    assert!(!row(7).in_trail && !row(8).in_trail && !row(15).in_trail);
    assert!(row(1).in_trail && row(5).in_trail && row(9).in_trail);
    assert_eq!(view.event_count, 17, "the count is unfiltered");

    // Full-journal labels, including the checkpoint override.
    assert_eq!(row(5).label.text, "DESIGN-OK");
    assert_eq!(row(3).label.text, "design");
    assert_eq!(row(10).label.text, "done", "the result token");
    assert_eq!(row(13).label.text, "retry");
    assert_eq!(row(12).label.text, "operator needed");
    assert_eq!(row(15).label.text, "one · Read");
    assert_eq!(row(16).label.text, "seat-turn", "a turn with no tool");
    assert_eq!(row(17).label.text, ABSENT);
    assert!(row(17).label.absent);
    assert_eq!(row(14).label.text, ABSENT);
    assert_eq!(row(9).label.text, ABSENT, "an error is not a label");
}

#[test]
fn payload_json_is_derived_once_so_both_surfaces_agree() {
    let mut events = vec![ev(1, EventType::RunStarted, json!({"turns": 1.0}), T0)];
    events.push(ev(2, EventType::RunParked, Value::String("odd".into()), T0));
    let view = run_view(&events, None);
    // Named delta versus today's console: serde_json renders 1.0 where
    // JSON.stringify renders 1. Key order is unaffected.
    assert_eq!(view.journal[0].payload_json, r#"{"turns":1.0}"#);
    // A non-object payload is the console's `e.payload || {}`.
    assert_eq!(view.journal[1].payload_json, "{}");
    assert_eq!(view.journal[1].what.text, "parked");
}

#[test]
fn the_odd_shapes_a_journal_can_carry_are_read_not_repaired() {
    let events = vec![
        ev(1, EventType::PhaseEntered, json!({"phase": "design"}), T2),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "design", "phase": "design"}),
            T2,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
            T2,
        ),
        // An empty target string is not a target.
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "seat-turn", "turn": 1, "tool": "Bash",
                                  "target": ""}}),
            T2,
        ),
        // A member outcome outside the allowlist does not override.
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"member": "one", "step": "panel-member-finished",
                                  "outcome": "elsewhere"}}),
            T2,
        ),
        // A checkpoint that names no effect at all.
        ev(
            6,
            EventType::EffectCheckpointed,
            json!({"checkpoint": {"step": "seat-turn"}}),
            T2,
        ),
        // A terminal for a DIFFERENT effect leaves the open one open.
        ev(
            7,
            EventType::EffectSucceeded,
            json!({"effect_id": "elsewhere", "attempt_id": "att1"}),
            T2,
        ),
        // A ruling whose problem is present but empty is no problem.
        ev(
            8,
            EventType::TransitionDecided,
            json!({"rule_id": "R", "from": "design", "next": "ship", "problem": ""}),
            T2,
        ),
        // The effect concludes BEFORE it started: a negative delta is no
        // duration, and the activity falls back to the result token.
        ev(
            9,
            EventType::EffectSucceeded,
            json!({"effect_id": "eff1", "attempt_id": "att1", "result": "designed"}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    let parent = &view.participants[0];
    assert_eq!(
        parent.activity.text, "designed",
        "no duration, just the token"
    );
    assert_eq!(parent.checkpoints[0].target.text, ABSENT);
    assert_eq!(
        view.participants[1].status, "succeeded",
        "an unlisted member outcome does not override the effect"
    );
    let row = view.journal.iter().find(|row| row.seq == 8).unwrap();
    assert_eq!(row.what.problem, None);
    // The live block closed on the matching terminal, not the foreign one.
    assert!(view.live.is_empty());
    assert_eq!(view.phases[0].columns[0].nodes[0].state, "finished");
}

#[test]
fn an_effect_with_no_ids_at_all_still_reads_as_the_console_reads_it() {
    // JavaScript compares `undefined === undefined` and finds them
    // equal, so an id-less attempt still matches its own checkpoints.
    let events = vec![
        // A named effect that is NOT the open one: its seat must not
        // leak into the live line.
        ev(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "other", "seat": "elsewhere", "phase": "p"}),
            T0,
        ),
        ev(2, EventType::EffectRequested, json!({"seat": "ghost"}), T0),
        ev(3, EventType::EffectStarted, json!({}), T0),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"checkpoint": {"step": "seat-turn", "turn": 1, "tool": "Grep"}}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    assert_eq!(view.participants.len(), 1, "no effect id, no participant");
    assert_eq!(view.participants[0].label, "elsewhere");
    assert_eq!(view.live[0].text, "ghost · turn 1 · Grep");
}

// ------------------------------- agent provenance and run-level notices

/// The journal an adopting run leaves: a first attempt that fails to
/// start, a second on the next link of the chain, and a compile-time
/// notice already carried inside `run/started`'s manifest.
fn adopting_journal() -> Vec<EventEnvelope> {
    vec![
        ev(
            1,
            EventType::RunStarted,
            json!({"feature": "build it", "manifest": {"agents": {
                "intake": {"notices": [
                    {"message": "optional capability gap: no MCP server 'github'"},
                ]},
            }}}),
            T0,
        ),
        ev(2, EventType::PhaseEntered, json!({"phase": "intake"}), T0),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "intake", "phase": "intake"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "a1", "driver": "d",
                   "provenance": [{"member": null, "agent": "intake",
                                   "model": "fable", "provider": "claude",
                                   "chain_index": 0}]}),
            T0,
        ),
        ev(
            5,
            EventType::EffectFailed,
            json!({"effect_id": "eff1", "attempt_id": "a1", "error": "no binary",
                   "start_failure": true, "start_failure_sites": [null]}),
            T1,
        ),
        ev(
            6,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "a2", "driver": "d",
                   "provenance": [{"member": null, "agent": "intake",
                                   "model": "opus", "provider": "claude",
                                   "chain_index": 1}]}),
            T1,
        ),
        ev(
            7,
            EventType::EffectSucceeded,
            json!({"effect_id": "eff1", "attempt_id": "a2",
                   "result": {"result": "resolved"}}),
            T2,
        ),
    ]
}

/// The single derivation: one place turns a journaled record into the
/// sentence four surfaces print, and a fallback is named as a fallback.
#[test]
fn provenance_is_derived_once_and_names_a_fallback_as_one() {
    let view = run_view(&adopting_journal(), None);
    let seat = view
        .participants
        .iter()
        .find(|part| part.label == "intake")
        .expect("the seat participant");
    let provenance = seat.provenance.as_ref().expect("an adopting seat");
    assert_eq!(provenance.agent, "intake");
    // What ACTUALLY ran: the second attempt, on the second link.
    assert_eq!(provenance.model, "opus");
    assert_eq!(provenance.provider, "claude");
    assert_eq!(provenance.chain_index, 1);
    assert!(provenance.fallback);
    assert!(provenance
        .line
        .contains("intake · selected opus via claude"));
    assert!(provenance.line.contains("not the agent's first choice"));
}

/// A first-choice selection reads as a plain statement — Brokkr does
#[test]
fn served_model_is_distinct_from_selection_and_reaches_every_view_model() {
    let events = vec![
        ev(
            1,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1", "provenance": [{
                "member": null, "agent": "implementer", "model": "abstract-choice",
                "provider": "claude", "chain_index": 0
            }]}),
            T0,
        ),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": {
                "step": "seat-turn", "turn": 1, "tool": "Read",
                "model": "claude-fable-5-1"
            }}),
            T1,
        ),
        ev(
            5,
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "attempt_id": "a1", "result": {
                "result": "complete", "model": "claude-fable-5-1"
            }}),
            T2,
        ),
    ];
    let view = run_view(&events, None);
    let participant = &view.participants[0];
    assert_eq!(participant.served.model.text, "claude-fable-5-1");
    assert_eq!(
        participant.provenance.as_ref().unwrap().model,
        "abstract-choice"
    );
    assert_eq!(
        participant.checkpoints[0].served.model.text,
        "claude-fable-5-1"
    );
    assert_eq!(
        view.phases[0].columns[0].nodes[0].served.model.text,
        "claude-fable-5-1"
    );
    assert_eq!(view.journal[3].served.model.text, "claude-fable-5-1");
    assert_eq!(view.journal[4].served.model.text, "claude-fable-5-1");
}

#[test]
fn old_journals_keep_model_absent_instead_of_borrowing_the_selected_pin() {
    let view = run_view(&adopting_journal(), None);
    let participant = &view.participants[0];
    assert!(participant.served.model.absent);
    assert_eq!(participant.served.model.text, ABSENT);
    assert_eq!(participant.provenance.as_ref().unwrap().model, "opus");
}

/// Decision 0035 ruling 6: the pin and the applied effort are two facts
/// and stay two cells. The plan's pin comes from this run's resolution,
/// the applied value from the harness's own echo, and NEITHER is ever
/// filled from the other — which is the move ruling 3 refused for the
/// model and refuses again here.
#[test]
fn the_pinned_effort_and_the_applied_effort_are_two_separate_cells() {
    let events = vec![
        ev(
            1,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1", "provenance": [{
                "member": null, "agent": "implementer", "model": "opus",
                "effort": "high", "provider": "claude", "chain_index": 0
            }]}),
            T0,
        ),
        // The harness echoes a DIFFERENT level than the plan pinned —
        // the case that makes the two cells worth having, and exactly
        // what a profile or plugin layer can do to a pin on the way
        // down.
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": {
                "step": "seat-turn", "turn": 1, "tool": "Read",
                "model": "claude-opus-5", "effort": "medium"
            }}),
            T1,
        ),
        ev(
            5,
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "attempt_id": "a1", "result": {
                "result": "complete", "model": "claude-opus-5", "effort": "medium"
            }}),
            T2,
        ),
    ];
    let view = run_view(&events, None);
    let participant = &view.participants[0];
    assert_eq!(participant.effort_pin.text, "high");
    assert_eq!(participant.effort.text, "medium");
    assert!(!participant.effort_pin.absent);
    assert!(!participant.effort.absent);
    assert_eq!(
        participant.provenance.as_ref().unwrap().effort.as_deref(),
        Some("high")
    );
    // Per turn, because both harnesses that echo an effort write it per
    // turn: a thread that changed level mid-seat says so row by row.
    assert_eq!(participant.checkpoints[0].effort.text, "medium");
}

/// A journal written before decision 0035 carries neither effort, and
/// each cell says so in its own words. The applied cell never borrows
/// the plan's pin, and the pin cell never borrows the harness's echo —
/// ruling 6 asks for visible absence, not a plausible answer.
#[test]
fn old_journals_keep_both_efforts_absent_with_no_fallback_between_them() {
    let view = run_view(&adopting_journal(), None);
    let participant = &view.participants[0];
    // The resolution is there and names a model, so this is a journal
    // that HAD a pin recorded — it simply predates the effort half.
    assert_eq!(participant.provenance.as_ref().unwrap().model, "opus");
    assert!(participant.provenance.as_ref().unwrap().effort.is_none());
    assert!(participant.effort_pin.absent);
    assert_eq!(participant.effort_pin.text, ABSENT);
    assert!(participant.effort.absent);
    assert_eq!(participant.effort.text, ABSENT);
}

/// Decision 0035 ruling 4: reasoning is a reported SUBSET of the output
/// it is already inside, on exactly the terms `cache_read_tokens` has
/// inside `input_tokens`. It is shown and never summed a second time, so
/// the total stays input + output however much of the output was
/// reasoning.
#[test]
fn reasoning_output_is_shown_beside_the_total_and_never_added_to_it() {
    let events = vec![
        ev(
            1,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": {
                "step": "turn-completed", "turn": 1,
                "input_tokens": 100, "output_tokens": 40,
                "cache_read_tokens": 30, "reasoning_output_tokens": 25
            }}),
            T1,
        ),
    ];
    let view = run_view(&events, None);
    let usage = view.participants[0].usage.as_ref().unwrap();
    assert_eq!(usage.reasoning_output_tokens, Some(25));
    // 100 + 40. Not 165, and not 195: neither the cache read inside the
    // input nor the reasoning inside the output is a second addend.
    assert_eq!(usage.total_tokens, Some(140));
    let cell = &view.participants[0].usage_cell.text;
    assert!(cell.contains("reasoning 25 tok"), "{cell}");
    assert!(cell.contains("140 tok"), "{cell}");
}

/// A harness that reports no reasoning figure for a record leaves the
/// field absent — never zero, and never back-filled from a run total.
/// Claude is this case exactly: it meters its thinking only in its
/// result, so its per-turn rows stay silent rather than each claiming a
/// share nobody measured.
#[test]
fn a_turn_with_no_reported_reasoning_stays_absent_rather_than_zero() {
    let events = vec![
        ev(
            1,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
        ev(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
            T0,
        ),
        ev(
            3,
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": {
                "step": "turn-completed", "turn": 1,
                "input_tokens": 100, "output_tokens": 40
            }}),
            T1,
        ),
    ];
    let view = run_view(&events, None);
    let usage = view.participants[0].usage.as_ref().unwrap();
    assert_eq!(usage.reasoning_output_tokens, None);
    assert_eq!(usage.total_tokens, Some(140));
    assert!(
        !view.participants[0].usage_cell.text.contains("reasoning"),
        "{}",
        view.participants[0].usage_cell.text
    );
}

/// A first-choice selection reads as a plain statement — the machine does
/// not decorate what it did not have to fall back from.
#[test]
fn a_first_choice_selection_carries_no_fallback_language() {
    let mut events = adopting_journal();
    events.truncate(5);
    events[4] = ev(
        5,
        EventType::EffectSucceeded,
        json!({"effect_id": "eff1", "attempt_id": "a1", "result": {"result": "resolved"}}),
        T1,
    );
    let view = run_view(&events, None);
    let provenance = view.participants[0].provenance.as_ref().unwrap();
    assert_eq!(provenance.chain_index, 0);
    assert!(!provenance.fallback);
    assert_eq!(provenance.line, "intake · selected fable via claude");
    assert!(!provenance.line.contains("fallback"));
}

/// A record missing every field still renders, and renders as absence
/// rather than as a confident lie.
#[test]
fn an_unreadable_provenance_record_reads_as_absence() {
    let derived = provenance_of(&json!({}));
    assert_eq!(derived.agent, "?");
    assert_eq!(derived.line, "? · selected ? via ?");
    assert!(!derived.fallback);
}

/// AC-17: both kinds of run-level fact surface as notices, deduplicated,
/// and an inline run has none at all.
#[test]
fn run_notices_carry_capability_gaps_and_fallbacks_without_duplicates() {
    let view = run_view(&adopting_journal(), None);
    assert_eq!(view.notices.len(), 2);
    assert_eq!(view.notices[0].kind, "capability-gap");
    assert!(view.notices[0]
        .text
        .starts_with("intake: optional capability gap"));
    assert_eq!(view.notices[1].kind, "fallback");
    assert!(view.notices[1]
        .text
        .starts_with("seat: intake · selected opus"));

    // A second fallback attempt on the same link says it once.
    let mut repeated = adopting_journal();
    repeated.push(ev(
        8,
        EventType::EffectStarted,
        json!({"effect_id": "eff1", "attempt_id": "a3", "driver": "d",
               "provenance": [{"member": null, "agent": "intake",
                               "model": "opus", "provider": "claude",
                               "chain_index": 1}]}),
        T3,
    ));
    assert_eq!(run_view(&repeated, None).notices.len(), 2);

    // An inline run has neither kind, and its participants carry none.
    let inline = run_view(&seat_journal(), None);
    assert!(inline.notices.is_empty());
    assert!(inline.participants.iter().all(|p| p.provenance.is_none()));
}

/// A named site gets a participant even when it never checkpoints:
/// "which model served this member" is a fact about the attempt, not
/// about whether the member said anything.
#[test]
fn a_member_named_only_in_provenance_still_becomes_a_participant() {
    let events = vec![
        ev(1, EventType::RunStarted, json!({"feature": "f"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": "review"}), T0),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "review", "phase": "review"}),
            T0,
        ),
        ev(
            4,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "a1", "driver": "panel[2]",
            "provenance": [
                {"member": "correctness", "agent": "review-correctness",
                 "model": "opus", "provider": "claude", "chain_index": 0},
                {"member": "security", "agent": "review-security",
                 "model": "sonnet", "provider": "other", "chain_index": 0},
            ]}),
            T0,
        ),
    ];
    let view = run_view(&events, None);
    let members: Vec<&Participant> = view
        .participants
        .iter()
        .filter(|part| part.member.is_some())
        .collect();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].provenance.as_ref().unwrap().provider, "claude");
    assert_eq!(members[1].provenance.as_ref().unwrap().provider, "other");
}

#[test]
fn a_working_seat_carries_its_transcript_from_the_shared_checkpoint() {
    // The reference arrives at init, so a working seat's transcript can
    // already be located. The finished checkpoint later repeats it while
    // bringing the cost.
    let mut events = seat_journal();
    events.truncate(5); // requested, started, one turn — still working
    events.insert(
        4,
        ev(
            9,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
            "checkpoint": {"step": "transcript",
                           "transcript": {
                               "kind": "claude-session",
                               "locator": "sess-live",
                               "home": "/test/.claude/projects"
                           }}}),
            T0,
        ),
    );
    let view = run_view(&events, Some(&state(Some("intake"), Status::Running, None)));
    let part = &view.participants[0];
    assert_eq!(part.status, "working");
    assert_eq!(
        part.session_id.as_deref(),
        Some("sess-live"),
        "a WORKING seat knows its session"
    );
    assert!(part.cost.is_none(), "no cost until the session finishes");

    // The full journal: finished replaces started and brings the cost.
    let whole = run_view(
        &seat_journal(),
        Some(&state(Some("intake"), Status::Completed, None)),
    );
    let part = &whole.participants[0];
    assert_eq!(part.session_id.as_deref(), Some("sess-1"));
    assert!(part.cost.is_some());

    // A RETRY: attempt two's transcript arrives after attempt one's
    // finished, and the LIVE transcript is the one the drill must stream
    // — never the dead attempt's transcript.
    let mut retried = seat_journal();
    retried.truncate(6); // through attempt one's session-finished
    retried.push(ev(
        10,
        EventType::EffectStarted,
        json!({"effect_id": "eff1", "attempt_id": "att2"}),
        T2,
    ));
    retried.push(ev(
        11,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att2",
        "checkpoint": {"step": "transcript",
                       "transcript": {
                           "kind": "claude-session",
                           "locator": "sess-2-live",
                           "home": "/test/.claude/projects"
                       }}}),
        T2,
    ));
    let view = run_view(
        &retried,
        Some(&state(Some("intake"), Status::Running, None)),
    );
    assert_eq!(
        view.participants[0].session_id.as_deref(),
        Some("sess-2-live"),
        "the retry's live session replaces the dead attempt's"
    );
}

/// The two-attempt fixture of #376: attempt one finished at $0.25 and
/// was retried, and attempt two finished at $0.50. The seat spent both,
/// and the view says so — the figure `brokkr stats costs` reports — with the
/// last attempt's own cost beside it rather than in its place.
fn two_attempt_journal() -> Vec<EventEnvelope> {
    let mut events = seat_journal();
    events.truncate(6); // through attempt one's session-finished
    events[5].payload["checkpoint"]["total_cost_usd"] = json!(0.25);
    events.push(ev(
        7,
        EventType::EffectStarted,
        json!({"effect_id": "eff1", "attempt_id": "att2"}),
        T2,
    ));
    events.push(ev(
        8,
        EventType::EffectCheckpointed,
        json!({"effect_id": "eff1", "attempt_id": "att2",
               "checkpoint": {"step": "claude-session-finished",
                              "total_cost_usd": 0.5}}),
        T2,
    ));
    events.push(ev(
        9,
        EventType::EffectSucceeded,
        json!({"effect_id": "eff1", "attempt_id": "att2",
               "result": {"result": "intook"}}),
        T2,
    ));
    events
}

#[test]
fn a_retried_seat_spent_every_attempt_and_the_cell_says_so() {
    let view = run_view(
        &two_attempt_journal(),
        Some(&state(Some("intake"), Status::Completed, None)),
    );
    let part = &view.participants[0];
    assert_eq!(part.attempts, 2);
    assert_eq!(part.cost, Some(0.75));
    assert_eq!(part.last_attempt_cost, Some(0.5));
    assert!(!part.cost_aggregated);
    assert_eq!(part.cost_cell.text, "$0.7500 over 2 attempts");
}

#[test]
fn the_transcript_shape_is_closed_and_its_absences_are_explicit() {
    for kind in ["claude-session", "codex-thread", "dsh-session", "none"] {
        let parsed = transcript_of(&json!({
            "kind": kind, "locator": "seat-or-id", "home": "/test/home"
        }))
        .unwrap();
        assert_eq!(parsed.kind, kind);
        assert_eq!(parsed.locator, "seat-or-id");
        assert_eq!(parsed.home, "/test/home");
    }

    // An unrecognized kind is preserved, not filtered: selection happens
    // before validation, so the reader can echo `unsupported-kind` for the
    // latest recorded reference instead of falling back to a stale one.
    let future = transcript_of(&json!({
        "kind": "future-kind", "locator": "seat-or-id", "home": "/test/home"
    }))
    .unwrap();
    assert_eq!(future.kind, "future-kind");
    assert_eq!(future.locator, "seat-or-id");
    assert_eq!(future.home, "/test/home");

    for malformed in [
        json!({"locator":"id", "home":"/h"}),
        json!({"kind":"codex-thread", "home":"/h"}),
        json!({"kind":"codex-thread", "locator":"id"}),
    ] {
        assert!(transcript_of(&malformed).is_none(), "{malformed}");
    }

    let none = Transcript {
        kind: "none".into(),
        locator: String::new(),
        home: String::new(),
    };
    assert_eq!(transcript_cell(Some(&none)).text, "none");

    let unannounced = Transcript {
        kind: "codex-thread".into(),
        locator: String::new(),
        home: String::new(),
    };
    assert_eq!(
        transcript_cell(Some(&unannounced)).text,
        "codex-thread · — · home —"
    );
    let absent = transcript_cell(None);
    assert!(absent.absent);
    assert_eq!(
        absent.note.as_deref(),
        Some("no transcript reference recorded")
    );
}

#[test]
fn only_a_parked_run_admits_an_operator_command() {
    let parked = state(Some("verify"), Status::AwaitingOperator, None);
    assert_eq!(operator_commands(&parked), ["retry", "stop"]);
    let parked_before_any_phase = state(None, Status::AwaitingOperator, None);
    assert_eq!(operator_commands(&parked_before_any_phase), ["stop"]);
    for status in [Status::Running, Status::Completed, Status::Stopped] {
        assert!(
            operator_commands(&state(Some("verify"), status, None)).is_empty(),
            "{status:?} admits no operator command"
        );
    }
}

#[test]
fn residual_findings_come_from_the_structured_rule_inputs_only() {
    let events = vec![
        // Not a ruling at all.
        ev(1, EventType::PhaseEntered, json!({"phase": "verify"}), T0),
        // A ruling from a phase that carries no residuals.
        ev(
            2,
            EventType::TransitionDecided,
            json!({"from": "implement", "rule_id": "IMPL-OK",
                   "inputs": {"max_residual_severity": "high"}}),
            T0,
        ),
        // A ruling with no `from` at all.
        ev(
            3,
            EventType::TransitionDecided,
            json!({"rule_id": "ORPHAN", "inputs": {"has_security_residual": true}}),
            T0,
        ),
        // A verify ruling whose inputs are not an object.
        ev(
            4,
            EventType::TransitionDecided,
            json!({"from": "verify", "rule_id": "VERIFY-PASS", "inputs": "none"}),
            T0,
        ),
        // Every arm of the vocabulary, in one review ruling: a ranked
        // severity above `none`, a true flag, a false flag, a severity
        // of `none`, an unranked severity name, a non-string severity,
        // and a key the vocabulary does not read.
        ev(
            5,
            EventType::TransitionDecided,
            json!({"from": "review", "rule_id": null,
            "inputs": {
                "max_residual_severity": "high",
                "has_security_residual": true,
                "high_risk_uncovered": false,
                "fixes_applied": true,
            }}),
            T0,
        ),
        ev(
            6,
            EventType::TransitionDecided,
            json!({"from": "verify", "rule_id": "VERIFY-PASS",
                   "inputs": {"max_residual_severity": "none"}}),
            T0,
        ),
        ev(
            7,
            EventType::TransitionDecided,
            json!({"from": "verify", "rule_id": "VERIFY-PASS",
                   "inputs": {"max_residual_severity": "enormous"}}),
            T0,
        ),
        ev(
            8,
            EventType::TransitionDecided,
            json!({"from": "verify", "rule_id": "VERIFY-PASS",
                   "inputs": {"max_residual_severity": 3}}),
            T0,
        ),
    ];
    let findings = residual_findings_at("r1", &events, None);
    let lines: Vec<&str> = findings.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(
        lines,
        vec![
            "r1 seq 5 · review · ? · has_security_residual: true",
            "r1 seq 5 · review · ? · max_residual_severity: high",
        ],
        "only the ranked severity and the true flag survive"
    );
    assert_eq!(findings[0].run_id, "r1");
    assert_eq!(findings[0].seq, 5);
    assert_eq!(findings[0].phase, "review");
    assert_eq!(findings[1].input, "max_residual_severity");
    assert_eq!(findings[1].value, "high");

    // The other true flag, and a named rule, so the rendered sentence is
    // read with a rule id as well as without one.
    let uncovered = vec![ev(
        1,
        EventType::TransitionDecided,
        json!({"from": "review", "rule_id": "REVIEW-RESIDUAL-OK",
               "inputs": {"high_risk_uncovered": true}}),
        T0,
    )];
    assert_eq!(
        residual_findings_at("r2", &uncovered, None)[0].line,
        "r2 seq 1 · review · REVIEW-RESIDUAL-OK · high_risk_uncovered: true"
    );
    assert!(residual_findings_at("r3", &[], None).is_empty());
}

#[test]
fn a_cache_only_record_is_usage_without_a_total() {
    // A harness can report a cache read or a cache write and nothing
    // else. That is still usage worth showing, and it has no total:
    // the total is input + output, and neither was reported.
    let read_only = finish_usage(TokenUsage {
        cache_read_tokens: Some(5),
        ..TokenUsage::default()
    })
    .expect("a cache read alone is usage");
    assert!(read_only.total_tokens.is_none());
    assert_eq!(usage_text(&read_only, ""), "cache read 5 tok");

    let write_only = finish_usage(TokenUsage {
        cache_write_tokens: Some(2),
        ..TokenUsage::default()
    })
    .expect("a cache write alone is usage");
    assert!(write_only.total_tokens.is_none());
    assert_eq!(usage_text(&write_only, "· "), "· cache write 2 tok");

    assert!(
        finish_usage(TokenUsage::default()).is_none(),
        "a record reporting nothing is not usage"
    );
}

// ------------------------------ decision 0046 ruling 3: the boundary

/// The manifest of a bundle that boxes its `verify` seat: `hands` is the
/// one key the view reads, and only for the run-level boolean. The
/// `boundary` map beside it is deliberately present so a test can prove
/// no cell was ever read from it.
fn boxed_manifest() -> Value {
    json!({"hands": {"verify": {"binds": []}}, "boundary": {"verify": "namespace"}})
}

/// A manifest that boxes nothing: no `hands` key at all.
fn plain_manifest() -> Value {
    json!({"agents": {}})
}

fn entry(member: Option<&str>, word: &str, gate: bool) -> Value {
    json!({"member": member, "boundary": word, "gate": gate})
}

/// A `verify` seat with three turns under one attempt. `entries` is the
/// attempt's `effect/started.boundary` (absent when null), and `stamp`
/// is the word the engine wrote beside every record that names a model
/// (design DD19) — absent for a journal written before this change.
/// The first turn names no model, so its row can only read the site's
/// entry, never a stamp.
fn boxed_journal(manifest: Value, entries: Value, stamp: Option<&str>) -> Vec<EventEnvelope> {
    let stamped = |mut record: Value| {
        if let Some(word) = stamp {
            record["boundary"] = json!(word);
        }
        record
    };
    let mut started = json!({"effect_id": "eff1", "attempt_id": "att1"});
    if !entries.is_null() {
        started["boundary"] = entries;
    }
    vec![
        ev(
            1,
            EventType::RunStarted,
            json!({"feature": "box it", "manifest": manifest}),
            T0,
        ),
        ev(2, EventType::PhaseEntered, json!({"phase": "verify"}), T0),
        ev(
            3,
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "verify", "phase": "verify"}),
            T0,
        ),
        ev(4, EventType::EffectStarted, started, T0),
        ev(
            5,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": {"step": "seat-turn", "turn": 1, "tool": "Read"}}),
            T0,
        ),
        ev(
            6,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": stamped(json!({"step": "seat-turn", "turn": 2, "tool": "Read",
                                                "model": "claude-fable-5-1"}))}),
            T0,
        ),
        ev(
            7,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": stamped(json!({"step": "seat-turn", "turn": 3, "tool": "Bash",
                                                "model": "claude-fable-5-1"}))}),
            T1,
        ),
        ev(
            8,
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "checkpoint": stamped(json!({"step": "claude-session-finished",
                                                "model": "claude-fable-5-1",
                                                "total_cost_usd": 0.01}))}),
            T1,
        ),
        ev(
            9,
            EventType::EffectSucceeded,
            json!({"effect_id": "eff1", "attempt_id": "att1",
                   "result": stamped(json!({"result": "pass", "model": "claude-fable-5-1"}))}),
            T2,
        ),
    ]
}

fn absent_with_note(cell: &Cell, note: &str) -> bool {
    cell.absent && cell.text == ABSENT && cell.note.as_deref() == Some(note)
}

/// A boxed gate seat that started under `harness`: its participant's
/// cell reads the plain word beside its model, and the run is rendered
/// unboxed from that one entry.
#[test]
fn a_boxed_seats_row_carries_the_word() {
    let events = boxed_journal(
        boxed_manifest(),
        json!([entry(None, "harness", true)]),
        Some("harness"),
    );
    let view = run_view(&events, None);
    let seat = &view.participants[0];
    assert_eq!(seat.served.model.text, "claude-fable-5-1");
    assert_eq!(seat.served.boundary.text, "harness");
    assert!(!seat.served.boundary.absent);
    assert!(seat.served.boundary.note.is_none());
    assert_eq!(view.boundary.word.text, "harness");
    assert!(view.boundary.unboxed);
    assert_eq!(view.boundary.text, "harness · unboxed");
}

/// Every model cell has a boundary cell beside it reading the same
/// word: the participant, its phase-rail node, each of its checkpoint
/// rows — including the turn that named no model and therefore reads
/// the attempt's entry — and every journal row of its effect. A
/// `run/started` row belongs to no effect and reads the absence.
#[test]
fn every_model_cell_has_a_boundary_cell_beside_it() {
    let events = boxed_journal(
        boxed_manifest(),
        json!([entry(None, "namespace", true)]),
        Some("namespace"),
    );
    let view = run_view(&events, None);
    let seat = &view.participants[0];
    assert_eq!(seat.served.boundary.text, "namespace");
    assert_eq!(
        view.phases[0].columns[0].nodes[0].served.boundary.text,
        "namespace"
    );
    assert_eq!(seat.checkpoints.len(), 4);
    for row in &seat.checkpoints {
        assert_eq!(row.served.boundary.text, "namespace", "{}", row.step);
    }
    assert!(seat.checkpoints[0].served.model.absent);
    for row in &view.journal[2..] {
        assert_eq!(row.served.boundary.text, "namespace", "seq {}", row.seq);
    }
    assert!(absent_with_note(
        &view.journal[0].served.boundary,
        NO_BOUNDARY
    ));
    assert!(absent_with_note(
        &view.journal[1].served.boundary,
        NO_BOUNDARY
    ));
    assert_eq!(view.boundary.text, "namespace");
    assert!(!view.boundary.unboxed);
}

/// A journal written before this change whose manifest boxes a seat:
/// no entry and no stamp anywhere, so every cell renders the one
/// absence, the run-level fact does too, and nothing reads `namespace`
/// — not even from the manifest that names it.
#[test]
fn a_pre_0046_journal_renders_absence() {
    let events = boxed_journal(boxed_manifest(), Value::Null, None);
    let view = run_view(&events, None);
    let seat = &view.participants[0];
    assert_eq!(seat.served.model.text, "claude-fable-5-1");
    assert!(absent_with_note(&seat.served.boundary, NO_BOUNDARY));
    assert!(absent_with_note(
        &view.phases[0].columns[0].nodes[0].served.boundary,
        NO_BOUNDARY
    ));
    for row in &seat.checkpoints {
        assert!(absent_with_note(&row.served.boundary, NO_BOUNDARY));
    }
    for row in &view.journal {
        assert!(absent_with_note(&row.served.boundary, NO_BOUNDARY));
    }
    assert!(absent_with_note(&view.boundary.word, NO_BOUNDARY));
    assert!(!view.boundary.unboxed);
    assert_eq!(view.boundary.text, "not recorded");
    // No surface prints `namespace` for it: the cells carry none. (The
    // journal rows' verbatim payloads carry the manifest, which is the
    // record, not a cell.)
    let json = serde_json::to_value(&view).unwrap();
    let cells = format!(
        "{}{}{}",
        json["participants"], json["boundary"], json["phases"]
    );
    assert!(!cells.contains("namespace"), "{cells}");
}

/// A site without hands journals no entry; its finishing checkpoint
/// carries the engine's stamp, and the cell reads that stamp — while the
/// manifest beside it names `namespace`, which nothing reads.
#[test]
fn a_site_without_hands_reads_not_applicable_from_its_record() {
    let events = boxed_journal(boxed_manifest(), Value::Null, Some("not applicable"));
    let view = run_view(&events, None);
    let seat = &view.participants[0];
    assert_eq!(seat.served.boundary.text, "not applicable");
    assert!(!seat.served.boundary.absent);
    // The run-level fact reads entries alone: with none, the run that
    // declares hands is not recorded — the stamp never boxes a run.
    assert!(absent_with_note(&view.boundary.word, NO_BOUNDARY));
    assert_eq!(view.boundary.text, "not recorded");
}

/// A journal whose manifest carries no `hands` key at all: absence on
/// every seat, `not applicable` nowhere, and no run-level fact.
#[test]
fn an_old_plain_journal_renders_absence_and_no_run_level_fact() {
    let events = boxed_journal(plain_manifest(), Value::Null, None);
    let view = run_view(&events, None);
    let seat = &view.participants[0];
    assert!(absent_with_note(&seat.served.boundary, NO_BOUNDARY));
    let json = serde_json::to_string(&serde_json::to_value(&view).unwrap()).unwrap();
    assert!(!json.contains("not applicable"), "{json}");
    assert!(view.boundary.word.absent);
    assert_eq!(view.boundary.word.text, ABSENT);
    assert!(view.boundary.word.note.is_none());
    assert!(!view.boundary.unboxed);
    assert_eq!(view.boundary.text, "");
}

/// A hands-less seat whose attempt has started and whose finishing
/// record has not landed: the absence, never `namespace` and never
/// `not applicable`.
#[test]
fn a_hands_less_seat_still_running_renders_absence() {
    let mut events = boxed_journal(boxed_manifest(), Value::Null, Some("not applicable"));
    events.truncate(5);
    let view = run_view(&events, None);
    let seat = &view.participants[0];
    assert_eq!(seat.status, "working");
    assert!(absent_with_note(&seat.served.boundary, NO_BOUNDARY));
    assert!(absent_with_note(
        &seat.checkpoints[0].served.boundary,
        NO_BOUNDARY
    ));
}

/// Design DD14: an entry whose word is outside the six, one without its
/// `member` key, and one without a word are all not recorded — the
/// site's cell is absent, the run is not unboxed on their account, and
/// no cell prints the word. A stamp outside the vocabulary is refused
/// the same way.
#[test]
fn an_entry_outside_the_vocabulary_is_not_recorded() {
    for entries in [
        json!([entry(None, "chroot", true)]),
        json!([{"boundary": "harness", "gate": true}]),
        json!([{"member": null, "gate": true}]),
        json!("harness"),
    ] {
        let events = boxed_journal(boxed_manifest(), entries.clone(), Some("chroot"));
        let view = run_view(&events, None);
        let seat = &view.participants[0];
        assert!(
            absent_with_note(&seat.served.boundary, NO_BOUNDARY),
            "{entries}"
        );
        assert!(!view.boundary.unboxed, "{entries}");
        assert!(absent_with_note(&view.boundary.word, NO_BOUNDARY));
        assert_eq!(view.boundary.text, "not recorded");
        for row in &seat.checkpoints {
            assert!(absent_with_note(&row.served.boundary, NO_BOUNDARY));
        }
    }
    // An entry without `gate` is read, and reads as no gate.
    let events = boxed_journal(
        boxed_manifest(),
        json!([{"member": null, "boundary": "open"}]),
        Some("open"),
    );
    let view = run_view(&events, None);
    assert_eq!(view.participants[0].served.boundary.text, "open");
    assert!(!view.boundary.unboxed);
    assert_eq!(view.boundary.text, "open");
}

/// The wire: version 10 — two shape changes met in one merge, decision
/// 0046's boundary cells and decision 0047's supersede marks, and each
/// had independently claimed 9 — with `model` and `boundary` as siblings
/// on every carrier, the run-level fact at the root, and every absence a
/// null-bearing cell rather than a skipped key.
#[test]
fn the_wire_version_moves() {
    assert_eq!(VIEW_VERSION, 34); // 34 (#1557): cache_write_5m_tokens / cache_write_1h_tokens on TokenUsage. 33 (0106b2): a waiting standing and each wait's kind. 32 (0106): a park's typed cause. 31 (0103 4f): waits. 30 (0108): a repair's late tail. 29 (0064): ending, ending_cited, wants. 28 (#909): stopping. 27 (0094): entry. 26 (#787): carried_from. 25 (#753): a page's next. 24 (#568): visit. 23 (#568): analytics recipes. 22 (#568): tokens. 21 (#511): acknowledgement. 20 (#568): recipe. 19 (#568): commands. 18 (#351): scopes. 17: working. 16 (0065): capability call.
                                  // 15: quarantine. 14: dashboard. 13: hire. 12: title. 11 (#376): `cost` is every attempt's spend,
                                  // and the last attempt's own figure stands beside it on the wire.
    let retried = serde_json::to_value(run_view(&two_attempt_journal(), None)).unwrap();
    assert_eq!(retried["view_version"], 34);
    // 22: every participant carries its token cells, each a cell even when absent.
    assert_eq!(
        retried["participants"][0]["tokens"]["cache_hit"]["absent"],
        json!(true)
    );
    assert_eq!(retried["participants"][0]["cost"], json!(0.75));
    assert_eq!(retried["participants"][0]["last_attempt_cost"], json!(0.5));
    let view = run_view(&boxed_journal(plain_manifest(), Value::Null, None), None);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["view_version"], 34);
    let seat = &json["participants"][0];
    assert_eq!(seat["model"]["text"], "claude-fable-5-1");
    assert_eq!(seat["boundary"]["absent"], json!(true));
    assert_eq!(seat["boundary"]["note"], NO_BOUNDARY);
    assert!(seat.get("served").is_none(), "the unit is flattened");
    assert!(seat["checkpoints"][0].get("boundary").is_some());
    assert!(json["phases"][0]["columns"][0]["nodes"][0]
        .get("boundary")
        .is_some());
    assert!(json["journal"][0].get("boundary").is_some());
    assert_eq!(json["boundary"]["word"]["text"], ABSENT);
    assert_eq!(json["boundary"]["word"]["note"], Value::Null);
    assert!(json["boundary"]["word"].get("note").is_some());
    assert_eq!(json["boundary"]["unboxed"], json!(false));
    assert_eq!(json["boundary"]["text"], "");
}

/// The adjective: `harness` and `open` under a gate are unboxed; the
/// three boxes render their word alone; a work-class seat under
/// `harness` is not unboxed because no gate stood there; and a run
/// whose boxed sites disagree names every word.
#[test]
fn a_run_is_unboxed_exactly_when_a_gate_stood_under_harness_or_open() {
    let text_of = |word: &str, gate: bool| {
        let view = run_view(
            &boxed_journal(
                boxed_manifest(),
                json!([entry(None, word, gate)]),
                Some(word),
            ),
            None,
        );
        (view.boundary.text, view.boundary.unboxed)
    };
    assert_eq!(text_of("harness", true), ("harness · unboxed".into(), true));
    assert_eq!(text_of("open", true), ("open · unboxed".into(), true));
    assert_eq!(text_of("namespace", true), ("namespace".into(), false));
    assert_eq!(text_of("seatbelt", true), ("seatbelt".into(), false));
    assert_eq!(text_of("container", true), ("container".into(), false));
    assert_eq!(text_of("harness", false), ("harness".into(), false));

    // Two attempts, two words: the gate stood under `open` on the second.
    let mut events = boxed_journal(
        boxed_manifest(),
        json!([entry(None, "namespace", true)]),
        Some("namespace"),
    );
    events[3].payload["boundary"] = json!([entry(None, "open", true)]);
    let view = run_view(&events, None);
    assert_eq!(view.boundary.word.text, "open");
    // An earlier attempt under `namespace`, before the one that ran.
    events.insert(
        3,
        ev(
            10,
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att0",
                   "boundary": [entry(None, "namespace", true)]}),
            T0,
        ),
    );
    let view = run_view(&events, None);
    assert_eq!(view.boundary.word.text, "namespace, open");
    assert_eq!(view.boundary.text, "namespace, open · unboxed");
    // The participant's is the LAST attempt's, as provenance is.
    assert_eq!(view.participants[0].served.boundary.text, "open");

    // A run that boxes nothing prints nothing for it.
    let view = run_view(&boxed_journal(plain_manifest(), Value::Null, None), None);
    assert_eq!(view.boundary.text, "");
}

/// A panel: each member's cell is its own site's entry; the parent seat
/// has no site of its own and reports what its members reported,
/// aggregated exactly as its model cell is. A member with neither an
/// entry nor a stamp stays absent, and a journal row of a member's
/// checkpoint reads that member's word.
#[test]
fn a_panel_parent_aggregates_its_members_boundaries_as_it_does_their_models() {
    let mut events = panel_journal();
    events[2].payload["boundary"] = json!([
        entry(Some("simplicity"), "harness", false),
        entry(Some("robustness"), "not applicable", false),
    ]);
    let view = run_view(&events, None);
    let by_label = |label: &str| {
        view.participants
            .iter()
            .find(|part| part.label == label)
            .unwrap_or_else(|| panic!("{label}"))
    };
    assert_eq!(
        by_label("design:simplicity").served.boundary.text,
        "harness"
    );
    assert_eq!(
        by_label("design:robustness").served.boundary.text,
        "not applicable"
    );
    assert_eq!(
        by_label("design").served.boundary.text,
        "harness, not applicable"
    );
    // No gate stood under `harness`: the word alone.
    assert_eq!(view.boundary.text, "harness");
    let member_rows: Vec<&JournalRow> = view
        .journal
        .iter()
        .filter(|row| row.event_type == "effect/checkpointed")
        .collect();
    assert!(!member_rows.is_empty());
    for row in member_rows {
        let member = serde_json::from_str::<Value>(&row.payload_json).unwrap()["checkpoint"]
            ["member"]
            .as_str()
            .unwrap()
            .to_string();
        let expected = by_label(&format!("design:{member}"))
            .served
            .boundary
            .text
            .clone();
        assert_eq!(row.served.boundary.text, expected, "seq {}", row.seq);
    }

    // A member the entries never name, with no stamp, is absent — and
    // the parent aggregates only what was reported.
    events[2].payload["boundary"] = json!([entry(Some("simplicity"), "namespace", true)]);
    let view = run_view(&events, None);
    let by_label = |label: &str| {
        view.participants
            .iter()
            .find(|part| part.label == label)
            .unwrap()
    };
    assert!(absent_with_note(
        &by_label("design:robustness").served.boundary,
        NO_BOUNDARY
    ));
    assert_eq!(by_label("design").served.boundary.text, "namespace");
    assert_eq!(view.boundary.text, "namespace");
}

/// A successful result's stamp reaches the seat when no entry was
/// journaled, and the terminal row reads it too.
#[test]
fn a_results_stamp_serves_the_seat_when_no_entry_was_journaled() {
    let mut events = boxed_journal(boxed_manifest(), Value::Null, None);
    events[8].payload["result"]["boundary"] = json!("container");
    let view = run_view(&events, None);
    assert_eq!(view.participants[0].served.boundary.text, "container");
    assert_eq!(view.journal[8].served.boundary.text, "container");
    // The checkpoint rows carry no stamp and the site no entry: absent.
    for row in &view.participants[0].checkpoints {
        assert!(absent_with_note(&row.served.boundary, NO_BOUNDARY));
    }
}

#[test]
fn retry_rows_keep_their_own_attempt_and_a_new_attempt_clears_old_boundary_evidence() {
    let mut events = boxed_journal(
        boxed_manifest(),
        json!([entry(None, "namespace", true)]),
        Some("open"),
    );
    // The entry is authoritative even when a foreign stamp disagrees.
    let first = run_view(&events, None);
    assert!(first.participants[0]
        .checkpoints
        .iter()
        .all(|row| row.served.boundary.text == "namespace"));
    assert_eq!(
        first.journal.last().unwrap().served.boundary.text,
        "namespace"
    );
    events.push(ev(
        10,
        EventType::EffectStarted,
        json!({"effect_id":"eff1", "attempt_id":"att2", "boundary":[entry(None, "harness", true)]}),
        T2,
    ));
    events.push(ev(11, EventType::EffectCheckpointed, json!({"effect_id":"eff1", "attempt_id":"att2", "checkpoint":{"step":"seat-turn", "turn":1}}), T2));
    let retried = run_view(&events, None);
    assert_eq!(retried.participants[0].served.boundary.text, "harness");
    assert_eq!(
        retried.participants[0].checkpoints[0].served.boundary.text,
        "namespace"
    );
    assert_eq!(
        retried.participants[0]
            .checkpoints
            .last()
            .unwrap()
            .served
            .boundary
            .text,
        "harness"
    );
    assert_eq!(retried.journal[8].served.boundary.text, "namespace");
    assert_eq!(retried.journal[10].served.boundary.text, "harness");
    events.push(ev(
        12,
        EventType::EffectStarted,
        json!({"effect_id":"eff1", "attempt_id":"att3"}),
        T2,
    ));
    // A late old checkpoint cannot provide the new attempt's fallback.
    events.push(ev(13, EventType::EffectCheckpointed, json!({"effect_id":"eff1", "attempt_id":"att1", "checkpoint":{"step":"seat-turn", "turn":4, "model":"m", "boundary":"namespace"}}), T2));
    let absent = run_view(&events, None);
    assert!(absent_with_note(
        &absent.participants[0].served.boundary,
        NO_BOUNDARY
    ));
    assert!(absent_with_note(
        &absent.journal[11].served.boundary,
        NO_BOUNDARY
    ));
    assert_eq!(absent.journal[12].served.boundary.text, "namespace");
    events.push(ev(14, EventType::EffectCheckpointed, json!({"effect_id":"eff1", "attempt_id":"att3", "checkpoint":{"step":"seat-turn", "turn":1, "model":"m", "boundary":"not applicable"}}), T2));
    let stamped = run_view(&events, None);
    assert_eq!(
        stamped.participants[0].served.boundary.text,
        "not applicable"
    );
    assert_eq!(stamped.journal[13].served.boundary.text, "not applicable");
}

/// One `operator/commanded` carrying a supersede annotation, as
/// decision 0047 ruling 1 shapes its `args`.
fn annotation(seq: u64, findings: Value, by: Value, at: &str) -> EventEnvelope {
    ev(
        seq,
        EventType::OperatorCommanded,
        json!({"command_id": "cmd", "command": "supersede",
               "operator": "operator",
               "args": {"findings": findings, "by": by,
                        "reason": "closed by the later run"}}),
        at,
    )
}

/// The one ruling every test below supersedes: a review hold carrying a
/// security residual.
fn security_hold(seq: u64) -> EventEnvelope {
    ev(
        seq,
        EventType::TransitionDecided,
        json!({"from": "review", "rule_id": "REVIEW-SECURITY-HOLD", "next": null,
               "result": "residual",
               "inputs": {"has_security_residual": true}}),
        T0,
    )
}

/// Decision 0047 ruling 3: the view reads the annotation the fold
/// ignores. The finding stays derived, stays listed and stays cited —
/// it gains the operator's mark, on the model and on the rendered line.
#[test]
fn a_superseded_finding_carries_the_operators_mark_and_stays_a_finding() {
    let ruling = security_hold(4);
    let plain = residual_findings_at("r1", std::slice::from_ref(&ruling), None);
    assert_eq!(plain.len(), 1);
    assert!(plain[0].superseded.is_none(), "no annotation, no mark");

    let marked_events = [
        ruling.clone(),
        annotation(
            9,
            json!([4]),
            json!({"realm": null, "run_id": "later", "seq": 21}),
            T1,
        ),
    ];
    let marked = residual_findings_at("r1", &marked_events, None);
    assert_eq!(marked.len(), 1, "a superseded finding is still a finding");
    let mark = marked[0]
        .superseded
        .as_ref()
        .expect("the finding carries the mark");
    assert_eq!(mark.seq, 9, "the ANNOTATION's own seq, not the ruling's");
    assert_eq!(mark.by.run_id, "later");
    assert_eq!(mark.by.seq, 21);
    assert!(mark.by.realm.is_none());
    assert_eq!(mark.reason, "closed by the later run");
    assert_eq!(mark.operator, "operator");
    assert_eq!(mark.recorded_at, T1);
    assert_eq!(
        marked[0].line,
        "r1 seq 4 · review · REVIEW-SECURITY-HOLD · has_security_residual: true \
         · superseded by later seq 21",
        "every surface printing the line prints the mark"
    );

    // The same fact, keyed by the realm it was read in (decision 0026
    // ruling 3), reads as `realm/run` wherever a citation is rendered.
    let keyed_events = [
        ruling.clone(),
        annotation(
            9,
            json!([4]),
            json!({"realm": "brokkr", "run_id": "later", "seq": 21}),
            T1,
        ),
    ];
    let keyed = residual_findings_at("r1", &keyed_events, None);
    let by = &keyed[0].superseded.as_ref().expect("the mark reads").by;
    assert_eq!(by.realm.as_deref(), Some("brokkr"));
    assert_eq!(cited(by), "brokkr/later seq 21");
    assert!(keyed[0].line.ends_with("superseded by brokkr/later seq 21"));

    // A finding named by more than one supersede carries the LAST in
    // journal order; the earlier annotation stays in the journal.
    let twice = residual_findings_at(
        "r1",
        &[
            ruling,
            annotation(
                9,
                json!([4]),
                json!({"realm": null, "run_id": "first", "seq": 21}),
                T1,
            ),
            annotation(
                10,
                json!([4]),
                json!({"realm": null, "run_id": "second", "seq": 22}),
                T2,
            ),
        ],
        None,
    );
    assert_eq!(
        twice[0]
            .superseded
            .as_ref()
            .expect("the mark reads")
            .by
            .run_id,
        "second",
        "the last annotation in journal order wins"
    );

    // A quarantine finding is the fleet read's own claim about a
    // journal that will not fold, and carries no mark.
    assert!(quarantine_finding("r1", 6, "boom").superseded.is_none());
}

/// A citation that is not there to read is not half-read into a mark:
/// deriving structure from a broken payload is repair (decision 0001).
/// Every field the annotation must carry, absent one at a time.
#[test]
fn an_unreadable_supersede_annotation_marks_nothing() {
    let ruling = security_hold(4);
    let commanded = |payload: Value| ev(9, EventType::OperatorCommanded, payload, T1);
    let by = json!({"realm": null, "run_id": "later", "seq": 21});
    for (what, event) in [
        (
            "another operator command entirely",
            commanded(json!({"command_id": "c", "command": "stop", "args": {},
                             "operator": "operator"})),
        ),
        (
            "an event that is not an operator command",
            ev(
                9,
                EventType::OperatorRejected,
                json!({"command_id": "c", "command": "supersede", "operator": "o"}),
                T1,
            ),
        ),
        (
            "no args at all",
            commanded(json!({"command_id": "c", "command": "supersede", "operator": "o"})),
        ),
        (
            "no by",
            commanded(
                json!({"command_id": "c", "command": "supersede", "operator": "o",
                             "args": {"findings": [4], "reason": "why"}}),
            ),
        ),
        (
            "findings that are not a list",
            commanded(
                json!({"command_id": "c", "command": "supersede", "operator": "o",
                             "args": {"findings": 4, "by": by, "reason": "why"}}),
            ),
        ),
        (
            "a by with no run_id",
            commanded(
                json!({"command_id": "c", "command": "supersede", "operator": "o",
                             "args": {"findings": [4], "reason": "why",
                                      "by": {"realm": null, "seq": 21}}}),
            ),
        ),
        (
            "a by whose seq is not a number",
            commanded(
                json!({"command_id": "c", "command": "supersede", "operator": "o",
                             "args": {"findings": [4], "reason": "why",
                                      "by": {"run_id": "later", "seq": "21"}}}),
            ),
        ),
    ] {
        let findings = residual_findings_at("r1", &[ruling.clone(), event], None);
        assert!(
            findings[0].superseded.is_none(),
            "{what} marks nothing: {}",
            findings[0].line
        );
    }
    // A well-formed annotation with no operator and no reason recorded
    // still reads, with the absence mark where the words would be, and
    // a findings entry that is not a sequence number names nothing.
    let bare = residual_findings_at(
        "r1",
        &[
            ruling,
            commanded(json!({"command_id": "c", "command": "supersede",
                             "args": {"findings": [4, "not a seq"], "by": by}})),
        ],
        None,
    );
    let mark = bare[0].superseded.as_ref().expect("the citation reads");
    assert_eq!(mark.operator, ABSENT);
    assert_eq!(mark.reason, ABSENT);
}

/// Ruling 3's surfaces: `inspect` and `tui` read the mark off the
/// ruling line — the header ruling for the run's last one, the trail row
/// for the ruling it was ruled on — and `runs --json` carries the
/// findings with their marks.
#[test]
fn the_ruling_line_and_the_run_rows_carry_the_mark() {
    let mut events = seat_journal();
    let ruled = events.len() as u64 + 1;
    events.push(security_hold(ruled));
    events.push(annotation(
        ruled + 1,
        json!([ruled]),
        json!({"realm": null, "run_id": "later", "seq": 21}),
        T2,
    ));
    let stopped = state(
        Some("review"),
        Status::Stopped,
        Some(json!({"from": "review", "rule_id": "REVIEW-SECURITY-HOLD",
                    "next": null, "result": "residual"})),
    );
    let view = run_view(&events, Some(&stopped));
    let mark = view
        .ruling
        .as_ref()
        .expect("the run has a ruling")
        .superseded
        .as_ref()
        .expect("the last ruling carries the mark");
    assert_eq!(mark.by.run_id, "later");
    assert_eq!(mark.seq, ruled + 1);
    let row = view
        .journal
        .iter()
        .find(|row| row.seq == ruled)
        .expect("the ruling has a trail row");
    assert!(
        row.what.text.ends_with("superseded by later seq 21"),
        "the trail's ruling line carries it too: {}",
        row.what.text
    );

    // The same journal without the annotation renders exactly what it
    // always did — nothing is marked and no line grew.
    let plain = run_view(&events[..events.len() - 1], Some(&stopped));
    assert!(plain
        .ruling
        .as_ref()
        .expect("the ruling still reads")
        .superseded
        .is_none());
    assert!(!plain
        .journal
        .iter()
        .any(|row| row.what.text.contains("superseded")));

    // `brokkr runs --json` is a surface that prints a residual finding,
    // so it prints the mark.
    let residuals = residual_findings_at("r1", &events, None);
    let entries = [RunEntry {
        waits: Default::default(),
        residuals: &residuals,
        ..listed("r1", "the finding is closed by name", T0, Some(&stopped))
    }];
    let json = serde_json::to_value(run_rows(&entries, &[])).unwrap();
    assert_eq!(json["runs"][0]["residuals"][0]["seq"], ruled);
    assert_eq!(
        json["runs"][0]["residuals"][0]["superseded"]["seq"],
        ruled + 1
    );
    assert_eq!(
        json["runs"][0]["residuals"][0]["superseded"]["by"]["run_id"],
        "later"
    );
}
