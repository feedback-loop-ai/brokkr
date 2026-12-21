use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{
    read_bounded_bytes, read_rollout_baseline, CodexUsageBaseline, CodexUsageCounts,
    CodexUsageCursor, StrictRolloutCounts, TokenCountPayload,
};
use crate::adapters::codex_fold::{
    fold_codex_row, fold_codex_row_with, CodexFoldState, ResumedThread,
};
use crate::adapters::refusal::codex_refusal;
use crate::adapters::row::Row;
use crate::adapters::{CodexThreadEcho, Step};
use crate::transcript::Transcript;

const THREAD: &str = "01a252ba-e109-7fd2-b3be-e79a55932d9c";

fn write_rollout(home: &Path, rel: &str, lines: &[String]) -> PathBuf {
    let path = home.join("sessions").join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut body = lines.join("\n");
    if !body.is_empty() {
        body.push('\n');
    }
    std::fs::write(&path, body).unwrap();
    path
}

fn token_count_line(totals: Value) -> String {
    json!({
        "timestamp": "2026-12-08T00:43:58Z",
        "type": "event_msg",
        "payload": {
            "type": "token_count",
            "info": {
                "total_token_usage": totals,
                "last_token_usage": totals,
            }
        }
    })
    .to_string()
}

fn ready(counts: CodexUsageCounts) -> CodexUsageBaseline {
    CodexUsageBaseline::Ready(CodexUsageCursor::new(counts))
}

fn ready_after(
    counts: CodexUsageCounts,
    cached_credit: u64,
    reasoning_credit: u64,
) -> CodexUsageBaseline {
    CodexUsageBaseline::Ready(CodexUsageCursor {
        seen: counts,
        accounted: counts,
        credit: super::SubsetCredit {
            cached_input_tokens: cached_credit,
            reasoning_output_tokens: reasoning_credit,
        },
    })
}

fn resumed_events(turns: &[(u64, u64, u64, u64)]) -> Vec<Value> {
    let mut events = vec![json!({"type": "thread.started", "thread_id": THREAD})];
    for &(input, cached, output, reasoning) in turns {
        events.push(json!({"type": "turn.started"}));
        events.push(json!({
            "type": "turn.completed",
            "usage": {
                "input_tokens": input,
                "cached_input_tokens": cached,
                "output_tokens": output,
                "reasoning_output_tokens": reasoning
            }
        }));
    }
    events
}

fn cold_events(usage: Value) -> Vec<Value> {
    vec![
        json!({"type": "turn.started"}),
        json!({"type": "turn.completed", "usage": usage}),
    ]
}

fn completed_rows(emitted: &[(Step, Value)]) -> Vec<&Value> {
    emitted
        .iter()
        .filter(|(step, _)| *step == Step::TurnCompleted)
        .map(|(_, row)| row)
        .collect()
}

fn completed_row(emitted: &[(Step, Value)]) -> &Value {
    completed_rows(emitted)
        .into_iter()
        .next()
        .expect("a completed turn was emitted")
}

#[test]
fn snapshot_reads_last_token_count_and_computes_multi_turn_deltas() {
    let dir = tempfile::tempdir().unwrap();
    write_rollout(
        dir.path(),
        &format!("2026/12/08/rollout-2026-12-08T00-43-58-{THREAD}.jsonl"),
        &[
            token_count_line(json!({
                "input_tokens": 11987,
                "cached_input_tokens": 4096,
                "output_tokens": 85
            })),
            token_count_line(json!({
                "input_tokens": 36338,
                "cached_input_tokens": 11776,
                "output_tokens": 230
            })),
        ],
    );

    let baseline = CodexUsageBaseline::snapshot(dir.path(), THREAD);
    assert_eq!(
        baseline,
        ready(CodexUsageCounts {
            input_tokens: 36338,
            cached_input_tokens: 11776,
            cache_write_input_tokens: 0,
            output_tokens: 230,
            reasoning_output_tokens: 0,
        })
    );

    // Fold two resumed `turn.completed` events matching controller 0.166.0 numbers.
    let (_, meta, emitted) = fold_events(
        baseline,
        Some(THREAD),
        &resumed_events(&[(77842, 49024, 842, 60), (90000, 60000, 1000, 80)]),
    );

    let completed = completed_rows(&emitted);
    assert_eq!(completed.len(), 2);
    assert_eq!(completed[0]["input_tokens"], 41504);
    assert_eq!(completed[0]["cache_read_tokens"], 37248);
    assert_eq!(completed[0]["output_tokens"], 612);
    assert_eq!(completed[0]["reasoning_output_tokens"], 60);
    assert!(completed[0].get("cache_write_tokens").is_none());

    assert_eq!(completed[1]["input_tokens"], 12158);
    assert_eq!(completed[1]["cache_read_tokens"], 10976);
    assert_eq!(completed[1]["output_tokens"], 158);
    assert_eq!(completed[1]["reasoning_output_tokens"], 20);

    assert_eq!(meta["input_tokens"], 53662);
    assert_eq!(meta["cache_read_tokens"], 48224);
    assert_eq!(meta["output_tokens"], 770);
    assert_eq!(meta["reasoning_output_tokens"], 80);
    assert_eq!(meta["num_turns"], 2);
}

#[test]
fn contradictory_usage_subsets_are_bounded_on_resumed_and_omitted_on_cold_turns() {
    // A resumed cumulative delta can push reasoning_output_tokens above
    // output_tokens (or cache reads above input) even though both cumulative
    // samples are internally consistent. The part this turn's input/output
    // delta admits is emitted and the remainder stays held, so no pair the
    // store's v9 subset fence refuses is published.
    let (_, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &resumed_events(&[(101, 55, 21, 3)]),
    );
    for (label, row) in [
        ("checkpoint", completed_row(&emitted).clone()),
        ("meta", Value::Object(meta)),
    ] {
        assert_eq!(row["input_tokens"], 1, "{label}");
        assert_eq!(row["cache_read_tokens"], 1, "{label}");
        assert_eq!(row["output_tokens"], 1, "{label}");
        assert_eq!(row["reasoning_output_tokens"], 1, "{label}");
    }

    // The cold fold drops a contradictory reading's subsets instead of
    // emitting a pair the store refuses.
    let (_, cold_meta, cold_emitted) = fold_events(
        CodexUsageBaseline::Cold,
        None,
        &cold_events(json!({
            "input_tokens": 1,
            "cached_input_tokens": 2,
            "output_tokens": 1,
            "reasoning_output_tokens": 2
        })),
    );
    assert_subset_usage_omitted(completed_row(&cold_emitted), &cold_meta);
}

#[test]
fn contradictory_subset_deltas_are_reconciled_on_a_later_resumed_turn() {
    let (usage, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &resumed_events(&[(101, 55, 21, 3), (111, 56, 31, 4)]),
    );
    assert_eq!(
        usage,
        ready_after(
            CodexUsageCounts {
                input_tokens: 111,
                cached_input_tokens: 56,
                cache_write_input_tokens: 0,
                output_tokens: 31,
                reasoning_output_tokens: 4,
            },
            5,
            7,
        )
    );
    let completed = completed_rows(&emitted);
    assert_eq!(completed.len(), 2);
    assert_counts(completed[0], [1, 1, 1, 1]);
    assert_counts(completed[1], [10, 5, 10, 3]);
    assert_counts(&Value::Object(meta), [11, 6, 11, 4]);
}

#[test]
fn pending_subset_credit_survives_turns_that_do_not_absorb_the_whole_delta() {
    // Each later turn's input delta is smaller than the pending cache-read
    // increment, but across turns the valid cumulative net is fully emitted.
    let (_, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &resumed_events(&[(101, 55, 21, 3), (105, 55, 23, 3)]),
    );
    let completed = completed_rows(&emitted);
    assert_eq!(completed.len(), 2);
    assert_counts(completed[0], [1, 1, 1, 1]);
    assert_counts(completed[1], [4, 4, 2, 2]);
    assert_counts(&Value::Object(meta), [5, 5, 3, 3]);
}

#[test]
fn pending_subset_credit_survives_repeated_partial_turns() {
    // No single later turn's input/output delta covers the held cache-read
    // and reasoning increments, yet the cumulative net is fully emitted and
    // every checkpoint pair stays valid.
    let (_, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &resumed_events(&[(101, 55, 21, 3), (104, 56, 23, 4), (108, 57, 26, 5)]),
    );
    let completed = completed_rows(&emitted);
    assert_eq!(completed.len(), 3);
    assert_counts(completed[0], [1, 1, 1, 1]);
    assert_counts(completed[1], [3, 3, 2, 2]);
    assert_counts(completed[2], [4, 3, 3, 2]);
    assert_counts(&Value::Object(meta), [8, 7, 6, 5]);
}

#[test]
fn resumed_subset_is_emitted_against_an_earlier_unclaimed_total_increment() {
    // Turn 1 grows input with no cache reads, leaving unclaimed total
    // capacity; turn 2's cache-read increment is emitted alone because the
    // total stalled, keeping the result's cumulative pair valid.
    let (_, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &resumed_events(&[(110, 50, 20, 0), (110, 55, 20, 0)]),
    );
    let completed = completed_rows(&emitted);
    assert_eq!(completed.len(), 2);
    assert_eq!(completed[0]["input_tokens"], 10);
    assert!(completed[0].get("cache_read_tokens").is_none());
    assert!(completed[1].get("input_tokens").is_none());
    assert_eq!(completed[1]["cache_read_tokens"], 5);
    assert_eq!(meta["input_tokens"], 10);
    assert_eq!(meta["cache_read_tokens"], 5);
}

#[test]
fn cold_usage_preserves_positive_subsets_when_their_totals_are_absent() {
    let (_, meta, emitted) = fold_events(
        CodexUsageBaseline::Cold,
        None,
        &cold_events(json!({
            "reasoning_output_tokens": 3,
            "cached_input_tokens": 5
        })),
    );
    let completed = completed_row(&emitted);
    for (label, row) in [
        ("checkpoint", completed.clone()),
        ("meta", Value::Object(meta.clone())),
    ] {
        assert_eq!(row["cache_read_tokens"], 5, "{label}");
        assert_eq!(row["reasoning_output_tokens"], 3, "{label}");
        assert_eq!(row.get("input_tokens"), None, "{label}");
        assert_eq!(row.get("output_tokens"), None, "{label}");
    }
}

#[test]
fn cold_usage_reconciles_subsets_with_later_totals_across_turns() {
    let mut events = cold_events(json!({
        "cached_input_tokens": 5,
        "reasoning_output_tokens": 3
    }));
    events.extend(cold_events(json!({
        "input_tokens": 2,
        "output_tokens": 1
    })));
    let (_, meta, emitted) = fold_events(CodexUsageBaseline::Cold, None, &events);
    let completed = completed_rows(&emitted);
    assert_eq!(completed.len(), 2);
    assert_eq!(completed[0]["cache_read_tokens"], 5);
    assert_eq!(completed[0]["reasoning_output_tokens"], 3);
    assert_eq!(completed[1]["input_tokens"], 2);
    assert_eq!(completed[1]["output_tokens"], 1);
    assert!(completed[1].get("cache_read_tokens").is_none());
    assert!(completed[1].get("reasoning_output_tokens").is_none());
    assert_eq!(meta["input_tokens"], 2);
    assert_eq!(meta["output_tokens"], 1);
    assert_eq!(meta["cache_read_tokens"], 2);
    assert_eq!(meta["reasoning_output_tokens"], 1);

    // A later larger total restores the reported subset demand instead of
    // leaving it silently lost.
    events.extend(cold_events(json!({
        "input_tokens": 10,
        "output_tokens": 10
    })));
    let (_, restored, _) = fold_events(CodexUsageBaseline::Cold, None, &events);
    assert_eq!(restored["input_tokens"], 12);
    assert_eq!(restored["output_tokens"], 11);
    assert_eq!(restored["cache_read_tokens"], 5);
    assert_eq!(restored["reasoning_output_tokens"], 3);
}

#[test]
fn snapshot_fails_closed_on_missing_duplicate_and_symlinked_rollouts() {
    let dir = tempfile::tempdir().unwrap();
    // Zero matches (no sessions dir, then empty sessions dir).
    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), THREAD),
        CodexUsageBaseline::Unusable
    );
    std::fs::create_dir_all(dir.path().join("sessions")).unwrap();
    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), THREAD),
        CodexUsageBaseline::Unusable
    );

    // Duplicate match across two subdirs.
    let dup = tempfile::tempdir().unwrap();
    let valid = token_count_line(json!({
        "input_tokens": 10,
        "cached_input_tokens": 2,
        "output_tokens": 3
    }));
    write_rollout(
        dup.path(),
        &format!("2026/12/08/rollout-a-{THREAD}.jsonl"),
        std::slice::from_ref(&valid),
    );
    write_rollout(
        dup.path(),
        &format!("2026/12/09/rollout-b-{THREAD}.jsonl"),
        std::slice::from_ref(&valid),
    );
    assert_eq!(
        CodexUsageBaseline::snapshot(dup.path(), THREAD),
        CodexUsageBaseline::Unusable
    );

    // Symlinked rollout file.
    let sym = tempfile::tempdir().unwrap();
    let outside = sym.path().join("real.jsonl");
    std::fs::write(&outside, format!("{valid}\n")).unwrap();
    std::fs::create_dir_all(sym.path().join("sessions/2026")).unwrap();
    symlink(
        &outside,
        sym.path()
            .join(format!("sessions/2026/rollout-{THREAD}.jsonl")),
    )
    .unwrap();
    assert_eq!(
        CodexUsageBaseline::snapshot(sym.path(), THREAD),
        CodexUsageBaseline::Unusable
    );

    // Symlinked sessions directory.
    let sym_dir = tempfile::tempdir().unwrap();
    let real_sessions = sym_dir.path().join("real_sessions");
    std::fs::create_dir_all(&real_sessions).unwrap();
    std::fs::write(
        real_sessions.join(format!("rollout-{THREAD}.jsonl")),
        format!("{valid}\n"),
    )
    .unwrap();
    symlink(&real_sessions, sym_dir.path().join("sessions")).unwrap();
    assert_eq!(
        CodexUsageBaseline::snapshot(sym_dir.path(), THREAD),
        CodexUsageBaseline::Unusable
    );
}

#[test]
fn snapshot_fails_closed_on_malformed_lines_bad_numbers_and_bounds() {
    let valid_line = token_count_line(json!({
        "input_tokens": 10,
        "cached_input_tokens": 2,
        "output_tokens": 3
    }));

    // Bad counter types (null optional, float, negative, string, overflow, missing required).
    for (label, totals) in [
        (
            "null optional",
            json!({"input_tokens": 10, "cached_input_tokens": 2, "output_tokens": 3, "reasoning_output_tokens": null}),
        ),
        (
            "float counter",
            json!({"input_tokens": 10.5, "cached_input_tokens": 2, "output_tokens": 3}),
        ),
        (
            "whole float counter",
            json!({"input_tokens": 10.0, "cached_input_tokens": 2, "output_tokens": 3}),
        ),
        (
            "negative counter",
            json!({"input_tokens": -1, "cached_input_tokens": 2, "output_tokens": 3}),
        ),
        (
            "string counter",
            json!({"input_tokens": "10", "cached_input_tokens": 2, "output_tokens": 3}),
        ),
        (
            "missing required cached_input_tokens",
            json!({"input_tokens": 10, "output_tokens": 3}),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_rollout(
            dir.path(),
            &format!("rollout-{THREAD}.jsonl"),
            &[token_count_line(totals)],
        );
        assert_eq!(
            CodexUsageBaseline::snapshot(dir.path(), THREAD),
            CodexUsageBaseline::Unusable,
            "{label}"
        );
    }

    // Overflow beyond u64::MAX (raw JSON string so serde parses as f64).
    let over = tempfile::tempdir().unwrap();
    write_rollout(
        over.path(),
        &format!("rollout-{THREAD}.jsonl"),
        &[r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":18446744073709551616,"cached_input_tokens":0,"output_tokens":1}}}}"#.to_string()],
    );
    assert_eq!(
        CodexUsageBaseline::snapshot(over.path(), THREAD),
        CodexUsageBaseline::Unusable
    );

    // Truncated / malformed JSON line anywhere in rollout.
    let bad_json = tempfile::tempdir().unwrap();
    write_rollout(
        bad_json.path(),
        &format!("rollout-{THREAD}.jsonl"),
        &[valid_line.clone(), "{truncated".to_string()],
    );
    assert_eq!(
        CodexUsageBaseline::snapshot(bad_json.path(), THREAD),
        CodexUsageBaseline::Unusable
    );

    // Non-UTF-8 bytes in rollout.
    let bad_utf8 = tempfile::tempdir().unwrap();
    let p = bad_utf8
        .path()
        .join(format!("sessions/rollout-{THREAD}.jsonl"));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"\xff\xfe\n").unwrap();
    assert_eq!(
        CodexUsageBaseline::snapshot(bad_utf8.path(), THREAD),
        CodexUsageBaseline::Unusable
    );

    // Size, line, and entry caps enforced strictly.
    let capped = tempfile::tempdir().unwrap();
    write_rollout(
        capped.path(),
        &format!("rollout-{THREAD}.jsonl"),
        &[valid_line.clone(), valid_line.clone()],
    );
    assert_eq!(
        CodexUsageBaseline::snapshot_with(capped.path(), THREAD, 6, 100, 10, 100),
        CodexUsageBaseline::Unusable,
        "byte cap"
    );
    assert_eq!(
        CodexUsageBaseline::snapshot_with(capped.path(), THREAD, 6, 100, 10_000, 1),
        CodexUsageBaseline::Unusable,
        "line cap"
    );
    assert_eq!(
        CodexUsageBaseline::snapshot_with(capped.path(), THREAD, 6, 0, 10_000, 100),
        CodexUsageBaseline::Unusable,
        "entry cap"
    );
}

#[test]
fn regression_or_unusable_baseline_emits_zero_usage_and_keeps_turn_metadata() {
    let start = ready(CodexUsageCounts {
        input_tokens: 100,
        cached_input_tokens: 50,
        cache_write_input_tokens: 0,
        output_tokens: 20,
        reasoning_output_tokens: 5,
    });
    // `input_tokens` grew, but `output_tokens` regressed (10 < 20): ZERO partial emission!
    let (usage, meta, emitted) = fold_events(
        start,
        Some(THREAD),
        &[
            json!({"type": "thread.started", "thread_id": THREAD}),
            json!({"type": "turn.started"}),
            json!({
                "type": "turn.completed",
                "model": "gpt-6-luna",
                "usage": {
                    "input_tokens": 200,
                    "cached_input_tokens": 80,
                    "output_tokens": 10,
                    "reasoning_output_tokens": 5
                }
            }),
            // Once unusable, a later valid-looking cumulative event also emits nothing.
            json!({"type": "turn.started"}),
            json!({
                "type": "turn.completed",
                "model": "gpt-6-luna",
                "usage": {
                    "input_tokens": 300,
                    "cached_input_tokens": 90,
                    "output_tokens": 30,
                    "reasoning_output_tokens": 10
                }
            }),
        ],
    );

    assert_eq!(usage, CodexUsageBaseline::Unusable);
    assert_no_usage(&meta, &emitted);
    assert_eq!(meta["num_turns"], 2);
    assert_eq!(meta["model"], "gpt-6-luna");

    // Absent optional counter when prior > 0 also fails closed as regression,
    // and a missing raw line fails closed too.
    let mut baseline = start;
    let omitted = r#"{"type":"turn.completed","usage":{"input_tokens":150,"cached_input_tokens":60,"output_tokens":30}}"#;
    assert_eq!(baseline.advance(Some(omitted)), None);
    assert_eq!(baseline, CodexUsageBaseline::Unusable);
    assert_eq!(baseline.advance(Some(omitted)), None);

    let mut missing_raw = start;
    assert_eq!(missing_raw.advance(None), None);
    assert_eq!(missing_raw, CodexUsageBaseline::Unusable);
}

pub(crate) fn stage_rollout_baseline(
    home: &Path,
    thread: &str,
    input: u64,
    cached: u64,
    output: u64,
) {
    let line = token_count_line(json!({
        "input_tokens": input,
        "cached_input_tokens": cached,
        "output_tokens": output
    }));
    write_rollout(
        home,
        &format!("2026/12/08/rollout-2026-12-08T00-00-00-{thread}.jsonl"),
        &[line],
    );
}

pub(in crate::adapters) fn default_standing(shape: &str) -> (&'static str, &'static str) {
    if shape == crate::drivers::codex::CODEX_SHAPE {
        ("harness", "none")
    } else {
        ("namespace", "boxed")
    }
}

fn sample_baseline() -> CodexUsageBaseline {
    ready(CodexUsageCounts {
        input_tokens: 100,
        cached_input_tokens: 50,
        cache_write_input_tokens: 0,
        output_tokens: 20,
        reasoning_output_tokens: 0,
    })
}

fn completed_event(input: u64, cached: u64, output: u64) -> Value {
    json!({
        "type": "turn.completed",
        "usage": {
            "input_tokens": input,
            "cached_input_tokens": cached,
            "output_tokens": output
        }
    })
}

fn fold_raw_events(
    usage: CodexUsageBaseline,
    offered_thread: Option<&str>,
    lines: &[&str],
) -> (CodexUsageBaseline, Map<String, Value>, Vec<(Step, Value)>) {
    let mut state = CodexFoldState {
        turn: 0,
        transcript: Transcript::none(),
        echo: CodexThreadEcho::new(&[]),
        usage,
        cold_usage: Default::default(),
        resumed_thread: ResumedThread::from_offered(offered_thread.map(str::to_owned)),
    };
    let mut meta = Map::new();
    let mut emitted = Vec::new();
    for line in lines {
        let value: Value = serde_json::from_str(line).unwrap();
        fold_codex_row_with(
            &Row::with_raw_line(&value, line, &[]),
            &mut state,
            &mut meta,
            &mut |e| emitted.push((e.step, e.row.clone())),
            &codex_refusal,
        );
    }
    (state.usage, meta, emitted)
}

fn fold_events(
    usage: CodexUsageBaseline,
    offered_thread: Option<&str>,
    events: &[Value],
) -> (CodexUsageBaseline, Map<String, Value>, Vec<(Step, Value)>) {
    let owned: Vec<String> = events.iter().map(Value::to_string).collect();
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    fold_raw_events(usage, offered_thread, &refs)
}

fn fold_codex_events(events: &[Value]) -> (Map<String, Value>, Vec<Value>) {
    let (mut turn, mut meta) = (0, Map::new());
    let mut transcript = Transcript::none();
    let mut echo = CodexThreadEcho::default();
    let mut cold_usage = Default::default();
    let mut emitted = Vec::new();
    for event in events {
        fold_codex_row(
            &Row::new(event, &[]),
            &mut turn,
            &mut meta,
            &mut transcript,
            &mut echo,
            &mut cold_usage,
            &mut |value| emitted.push(value.row.clone()),
        );
    }
    (meta, emitted)
}

fn assert_counts(row: &Value, expected: [u64; 4]) {
    for (key, value) in [
        ("input_tokens", expected[0]),
        ("cache_read_tokens", expected[1]),
        ("output_tokens", expected[2]),
        ("reasoning_output_tokens", expected[3]),
    ] {
        assert_eq!(row[key], json!(value), "{key}: {row}");
    }
}

fn assert_subset_usage_omitted(checkpoint: &Value, meta: &Map<String, Value>) {
    for row in [
        ("checkpoint", checkpoint.clone()),
        ("meta", Value::Object(meta.clone())),
    ] {
        let (label, row) = row;
        assert_eq!(row["input_tokens"], 1, "{label}");
        assert_eq!(row.get("cache_read_tokens"), None, "{label}");
        assert_eq!(row["output_tokens"], 1, "{label}");
        assert_eq!(row.get("reasoning_output_tokens"), None, "{label}");
    }
}

fn assert_no_usage(meta: &Map<String, Value>, emitted: &[(Step, Value)]) {
    for key in [
        "input_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "output_tokens",
        "reasoning_output_tokens",
    ] {
        assert!(
            meta.get(key).is_none(),
            "meta must not carry {key}: {meta:?}"
        );
        for (_, row) in emitted {
            assert!(
                row.get(key).is_none(),
                "checkpoint must not carry {key}: {row}"
            );
        }
    }
}

#[test]
fn resumed_usage_less_turn_poisons_baseline_instead_of_absorbing_next_turn() {
    let (usage, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &[
            json!({"type": "thread.started", "thread_id": THREAD}),
            json!({"type": "turn.started"}),
            json!({"type": "turn.completed"}),
            json!({"type": "turn.started"}),
            completed_event(250, 90, 60),
        ],
    );
    assert_eq!(usage, CodexUsageBaseline::Unusable);
    assert_eq!(meta["num_turns"], 2);
    assert_no_usage(&meta, &emitted);

    // A Cold launch is per-turn, so a usage-less turn does not poison later turns.
    let (cold_usage, cold_meta, _) = fold_events(
        CodexUsageBaseline::Cold,
        None,
        &[
            json!({"type": "turn.started"}),
            json!({"type": "turn.completed"}),
            json!({"type": "turn.started"}),
            json!({
                "type": "turn.completed",
                "usage": {"input_tokens": 40, "cached_input_tokens": 10, "output_tokens": 5}
            }),
        ],
    );
    assert_eq!(cold_usage, CodexUsageBaseline::Cold);
    assert_eq!(cold_meta["input_tokens"], 40);
    assert_eq!(cold_meta["output_tokens"], 5);
}

#[test]
fn snapshot_rejects_duplicate_counter_keys_and_overwritten_nulls() {
    for (label, raw_totals) in [
        (
            "null overwritten by integer on required key",
            r#"{"input_tokens":null,"input_tokens":5,"cached_input_tokens":2,"output_tokens":3}"#,
        ),
        (
            "duplicate numeric required key",
            r#"{"input_tokens":3,"input_tokens":5,"cached_input_tokens":2,"output_tokens":3}"#,
        ),
        (
            "null overwritten by integer on optional key",
            r#"{"input_tokens":5,"cached_input_tokens":2,"output_tokens":3,"reasoning_output_tokens":null,"reasoning_output_tokens":1}"#,
        ),
        (
            "duplicate numeric optional key",
            r#"{"input_tokens":5,"cached_input_tokens":2,"output_tokens":3,"reasoning_output_tokens":1,"reasoning_output_tokens":2}"#,
        ),
        (
            "integer overwritten by null",
            r#"{"input_tokens":5,"input_tokens":null,"cached_input_tokens":2,"output_tokens":3}"#,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let line = format!(
            r#"{{"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{raw_totals}}}}}}}"#
        );
        write_rollout(dir.path(), &format!("rollout-{THREAD}.jsonl"), &[line]);
        assert_eq!(
            CodexUsageBaseline::snapshot(dir.path(), THREAD),
            CodexUsageBaseline::Unusable,
            "{label}"
        );
    }
}

pub(in crate::adapters) struct RestoreMode(pub(in crate::adapters) PathBuf);

impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn walk_skips_unrelated_symlinks_and_unreadable_siblings_but_rejects_symlinked_target() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let valid = token_count_line(json!({
        "input_tokens": 120,
        "cached_input_tokens": 40,
        "output_tokens": 15
    }));
    write_rollout(
        dir.path(),
        &format!("2026/12/08/rollout-2026-12-08T00-00-00-{THREAD}.jsonl"),
        std::slice::from_ref(&valid),
    );
    // Unrelated dangling symlink, unrelated symlinked .jsonl, and unrelated symlinked subdir.
    symlink(
        dir.path().join("does-not-exist"),
        dir.path().join("sessions/2026/12/08/dangling.jsonl"),
    )
    .unwrap();
    let sibling_real = dir.path().join("other.jsonl");
    std::fs::write(&sibling_real, format!("{valid}\n")).unwrap();
    symlink(
        &sibling_real,
        dir.path()
            .join("sessions/2026/12/08/rollout-00000000-0000-0000-0000-000000000001.jsonl"),
    )
    .unwrap();
    symlink(
        dir.path().join("does-not-exist-dir"),
        dir.path().join("sessions/2026/12/07-link"),
    )
    .unwrap();
    // Unreadable sibling directory (restored on drop).
    let locked = dir.path().join("sessions/2026/12/07-locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let _guard = RestoreMode(locked);

    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), THREAD),
        ready(CodexUsageCounts {
            input_tokens: 120,
            cached_input_tokens: 40,
            cache_write_input_tokens: 0,
            output_tokens: 15,
            reasoning_output_tokens: 0,
        })
    );

    // Binding budget test: matching rollout sits in dir #2 (`sessions/a`),
    // before sibling `sessions/b` trips `max_dirs = 2`.
    let cap_dir = tempfile::tempdir().unwrap();
    write_rollout(
        cap_dir.path(),
        &format!("a/rollout-2026-12-08T00-00-00-{THREAD}.jsonl"),
        std::slice::from_ref(&valid),
    );
    std::fs::create_dir_all(cap_dir.path().join("sessions/b")).unwrap();
    assert_eq!(
        CodexUsageBaseline::snapshot_with(cap_dir.path(), THREAD, 6, 3, 10_000, 100),
        ready(CodexUsageCounts {
            input_tokens: 120,
            cached_input_tokens: 40,
            cache_write_input_tokens: 0,
            output_tokens: 15,
            reasoning_output_tokens: 0,
        })
    );
    assert_eq!(
        CodexUsageBaseline::snapshot_with(cap_dir.path(), THREAD, 6, 2, 10_000, 100),
        CodexUsageBaseline::Unusable
    );

    // Unreadable candidate (`0o400` dir: `read_dir` lists names, `symlink_metadata` fails):
    // unrelated siblings are skipped, while a matching unreadable candidate fails closed.
    let sib = cap_dir.path().join("sessions/b");
    std::fs::write(sib.join("unrelated.jsonl"), format!("{valid}\n")).unwrap();
    std::fs::write(sib.join("note.txt"), "skip\n").unwrap();
    std::fs::set_permissions(&sib, std::fs::Permissions::from_mode(0o400)).unwrap();
    let _sib_guard = RestoreMode(sib.clone());
    assert!(matches!(
        CodexUsageBaseline::snapshot(cap_dir.path(), THREAD),
        CodexUsageBaseline::Ready(_)
    ));

    std::fs::set_permissions(&sib, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        sib.join(format!("rollout-2026-12-08T00-00-01-{THREAD}.jsonl")),
        format!("{valid}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&sib, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(
        CodexUsageBaseline::snapshot(cap_dir.path(), THREAD),
        CodexUsageBaseline::Unusable
    );
}

#[test]
fn thread_mismatch_and_pre_confirmation_turn_fail_closed_while_empty_id_does_not_latch() {
    let other = "01a252ba-e109-7fd2-b3be-e79a55932d99";

    // Mismatched thread.started fails closed.
    let (usage, meta, emitted) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &[
            json!({"type": "thread.started", "thread_id": other}),
            json!({"type": "turn.started"}),
            completed_event(250, 90, 60),
        ],
    );
    assert_eq!(usage, CodexUsageBaseline::Unusable);
    assert_no_usage(&meta, &emitted);

    // Empty thread.started is ignored identically to LaunchHold::observe so a
    // subsequent exact offered thread.started confirms and emits the delta.
    let (confirmed, meta, _) = fold_events(
        sample_baseline(),
        Some(THREAD),
        &[
            json!({"type": "thread.started", "thread_id": ""}),
            json!({"type": "thread.started", "thread_id": THREAD}),
            json!({"type": "thread.started", "thread_id": other}),
            json!({"type": "turn.started"}),
            completed_event(250, 90, 60),
        ],
    );
    assert_eq!(
        confirmed,
        ready_after(
            CodexUsageCounts {
                input_tokens: 250,
                cached_input_tokens: 90,
                cache_write_input_tokens: 0,
                output_tokens: 60,
                reasoning_output_tokens: 0,
            },
            110,
            40,
        )
    );
    assert_eq!(meta["input_tokens"], 150);
    assert_eq!(meta["cache_read_tokens"], 40);
    assert_eq!(meta["output_tokens"], 40);

    // turn.completed arriving before thread.started (followed by mismatch or match)
    // fails closed and never emits a delta against the offered root.
    for trailing in [other, THREAD] {
        let (early, meta, emitted) = fold_events(
            sample_baseline(),
            Some(THREAD),
            &[
                json!({"type": "turn.started"}),
                completed_event(250, 90, 60),
                json!({"type": "thread.started", "thread_id": trailing}),
                json!({"type": "turn.started"}),
                completed_event(300, 100, 80),
            ],
        );
        assert_eq!(early, CodexUsageBaseline::Unusable, "trailing={trailing}");
        assert_no_usage(&meta, &emitted);
    }
}

#[test]
fn live_stream_rejects_duplicate_counter_keys_arrays_and_malformed_usage() {
    let started = format!(r#"{{"type":"thread.started","thread_id":"{THREAD}"}}"#);
    for (label, raw_completed) in [
        (
            "null overwritten by integer on required key",
            r#"{"type":"turn.completed","usage":{"input_tokens":null,"input_tokens":250,"cached_input_tokens":90,"output_tokens":60}}"#,
        ),
        (
            "duplicate integer counter key",
            r#"{"type":"turn.completed","usage":{"input_tokens":200,"input_tokens":250,"cached_input_tokens":90,"output_tokens":60}}"#,
        ),
        (
            "duplicate usage object key",
            r#"{"type":"turn.completed","usage":null,"usage":{"input_tokens":250,"cached_input_tokens":90,"output_tokens":60}}"#,
        ),
        (
            "positional array usage",
            r#"{"type":"turn.completed","usage":[250,90,0,60,0]}"#,
        ),
        (
            "float counter",
            r#"{"type":"turn.completed","usage":{"input_tokens":250.5,"cached_input_tokens":90,"output_tokens":60}}"#,
        ),
        (
            "negative counter",
            r#"{"type":"turn.completed","usage":{"input_tokens":-1,"cached_input_tokens":90,"output_tokens":60}}"#,
        ),
    ] {
        let (usage, meta, emitted) = fold_raw_events(
            sample_baseline(),
            Some(THREAD),
            &[&started, r#"{"type":"turn.started"}"#, raw_completed],
        );
        assert_eq!(usage, CodexUsageBaseline::Unusable, "{label}");
        assert_no_usage(&meta, &emitted);
    }
}

#[test]
fn bare_turn_completion_produces_a_result() {
    let completed = json!({"type": "turn.completed"});
    let outcome = fold_codex_row(
        &Row::new(&completed, &[]),
        &mut 0,
        &mut Map::new(),
        &mut Transcript::none(),
        &mut CodexThreadEcho::default(),
        &mut Default::default(),
        &mut |_| {},
    );
    assert!(outcome.produced_result);
}

#[test]
fn turn_completed_without_turn_started_omits_zero_turn_counters() {
    let (meta, emitted) = fold_codex_events(&[
        json!({"type": "item.started", "item": {"type": "command_execution"}}),
        json!({"type": "turn.completed", "usage": {
            "input_tokens": 10, "cached_input_tokens": 4, "output_tokens": 2
        }}),
    ]);
    assert_eq!(meta.get("num_turns"), None, "{meta:?}");
    assert_eq!(
        emitted
            .iter()
            .map(|row| row["step"].clone())
            .collect::<Vec<_>>(),
        vec![json!("item-started"), json!("turn-completed")]
    );
    assert_eq!(emitted[0]["turn"], 1, "{}", emitted[0]);
    assert!(emitted.iter().all(|row| row["turn"] != json!(0)));
    let completed = emitted.last().unwrap();
    assert_eq!(completed.get("turn"), None, "{completed}");
    assert_eq!(completed["input_tokens"], 10);
    assert_eq!(completed["cache_read_tokens"], 4);
    assert_eq!(completed["output_tokens"], 2);
}

#[test]
fn empty_or_invalid_codex_item_types_omit_the_tool_field() {
    let (_, emitted) = fold_codex_events(&[
        json!({"type": "item.completed", "item": {"type": ""}}),
        json!({"type": "item.started", "item": {"type": "bad name"}}),
        json!({"type": "item.started", "item": {"type": "command_execution"}}),
    ]);
    assert_eq!(emitted.len(), 3);
    assert_eq!(emitted[0]["step"], "item-completed");
    assert_eq!(emitted[0]["turn"], 1);
    assert!(emitted[0].get("tool").is_none(), "{}", emitted[0]);
    assert_eq!(emitted[1]["step"], "item-started");
    assert_eq!(emitted[1]["turn"], 1);
    assert!(emitted[1].get("tool").is_none(), "{}", emitted[1]);
    assert_eq!(emitted[2]["tool"], "command_execution");
    assert_eq!(emitted[0]["observation"]["tool"]["name"], "");
}

#[test]
fn snapshot_rejects_duplicate_payload_type_after_null() {
    let dir = tempfile::tempdir().unwrap();
    write_rollout(
        dir.path(),
        &format!("rollout-{THREAD}.jsonl"),
        &[r#"{"type":"event_msg","payload":{"type":null,"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}}}}"#.into()],
    );
    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), THREAD),
        CodexUsageBaseline::Unusable
    );
}

fn write_rollout_with_trailing_line(home: &Path, line: String) {
    let valid = token_count_line(json!({
        "input_tokens": 100,
        "cached_input_tokens": 50,
        "output_tokens": 20
    }));
    write_rollout(home, &format!("rollout-{THREAD}.jsonl"), &[valid, line]);
}

#[test]
fn snapshot_skips_unrelated_non_object_payloads() {
    let dir = tempfile::tempdir().unwrap();
    for payload in ["null", "true", "-1", "1", "1.5", r#""text""#, "[1, 2]"] {
        let line = format!(r#"{{"type":"session_meta","payload":{payload}}}"#);
        write_rollout_with_trailing_line(dir.path(), line);
        assert_eq!(
            CodexUsageBaseline::snapshot(dir.path(), THREAD),
            sample_baseline(),
            "{payload}"
        );
    }
}

#[test]
fn snapshot_rejects_non_object_or_ambiguous_rollout_lines() {
    let dir = tempfile::tempdir().unwrap();
    for line in [
        "[]",
        r#"["session_meta",{}]"#,
        "null",
        r#"{"type":null,"type":"session_meta"}"#,
        r#"{"type":"session_meta","payload":null,"payload":{"type":"token_count"}}"#,
        r#"{"type":"session_meta","payload":{},"payload":null}"#,
    ] {
        write_rollout_with_trailing_line(dir.path(), line.into());
        assert_eq!(
            CodexUsageBaseline::snapshot(dir.path(), THREAD),
            CodexUsageBaseline::Unusable,
            "{line}"
        );
    }
}

#[test]
fn snapshot_rejects_positional_arrays_and_duplicate_envelopes() {
    for (label, line) in [
        (
            "positional info array",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":[{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}]}}"#,
        ),
        (
            "positional total_token_usage array",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":[100,50,0,20,0]}}}"#,
        ),
        (
            "positional payload array",
            r#"{"type":"event_msg","payload":["token_count",{"total_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}}]}"#,
        ),
        (
            "duplicate info key",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null,"info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}}}}"#,
        ),
        (
            "duplicate total_token_usage key",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":null,"total_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}}}}"#,
        ),
        (
            "duplicate payload key",
            r#"{"type":"event_msg","payload":null,"payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}}}}"#,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_rollout(
            dir.path(),
            &format!("rollout-{THREAD}.jsonl"),
            &[line.into()],
        );
        assert_eq!(
            CodexUsageBaseline::snapshot(dir.path(), THREAD),
            CodexUsageBaseline::Unusable,
            "{label}"
        );
    }
    let error = serde_json::from_str::<TokenCountPayload>(
        r#"["token_count",{"total_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20}}]"#
    )
    .err()
    .unwrap();
    assert_eq!(error.classify(), serde_json::error::Category::Data);
    assert!(error
        .to_string()
        .starts_with("invalid type: sequence, expected a JSON object with a unique `info` field"));
}

#[test]
fn snapshot_matches_only_delimited_jsonl_names() {
    let dir = tempfile::tempdir().unwrap();
    let line = token_count_line(json!({
        "input_tokens": 100,
        "cached_input_tokens": 50,
        "output_tokens": 20
    }));
    for name in [
        format!("rollout-{THREAD}.jsonl"),
        format!("rollout-{THREAD}.txt"),
        format!("rollout-a{THREAD}.jsonl"),
        format!("rollout-{THREAD}b.jsonl"),
    ] {
        write_rollout(dir.path(), &name, std::slice::from_ref(&line));
    }
    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), THREAD),
        sample_baseline()
    );
    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), "../thread"),
        CodexUsageBaseline::Unusable
    );
}

#[test]
fn bounded_rollout_read_rejects_growth_past_metadata_limit() {
    for (limit, expected) in [(3, Some(b"abc".to_vec())), (2, None)] {
        assert_eq!(read_bounded_bytes(&b"abc"[..], limit), expected, "{limit}");
    }
}

#[test]
fn rollout_read_refuses_nonfiles_empty_files_and_blank_rows() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_rollout_baseline(dir.path(), 4096, 10), None);

    let path = write_rollout(dir.path(), "empty.jsonl", &[]);
    assert_eq!(read_rollout_baseline(&path, 4096, 10), None);

    write_rollout_with_trailing_line(dir.path(), String::new());
    let path = dir
        .path()
        .join("sessions")
        .join(format!("rollout-{THREAD}.jsonl"));
    assert_eq!(read_rollout_baseline(&path, 4096, 10), None);
}

#[test]
fn strict_rollout_counts_require_input_and_output() {
    for (field, raw) in [
        (
            "input_tokens",
            r#"{"cached_input_tokens":2,"output_tokens":3}"#,
        ),
        (
            "output_tokens",
            r#"{"input_tokens":5,"cached_input_tokens":2}"#,
        ),
    ] {
        let error = serde_json::from_str::<StrictRolloutCounts>(raw)
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            format!("missing field `{field}` at line 1 column {}", raw.len())
        );
    }
}

#[test]
fn snapshot_keeps_cache_writes_and_ignores_unknown_usage_keys() {
    let dir = tempfile::tempdir().unwrap();
    let totals = json!({
        "input_tokens": 100,
        "cached_input_tokens": 50,
        "cache_write_input_tokens": 12,
        "output_tokens": 20,
        "future_counter": {"total": 42}
    });
    write_rollout(
        dir.path(),
        &format!("rollout-{THREAD}.jsonl"),
        &[token_count_line(totals)],
    );
    assert_eq!(
        CodexUsageBaseline::snapshot(dir.path(), THREAD),
        ready(CodexUsageCounts {
            input_tokens: 100,
            cached_input_tokens: 50,
            cache_write_input_tokens: 12,
            output_tokens: 20,
            reasoning_output_tokens: 0,
        })
    );
}
