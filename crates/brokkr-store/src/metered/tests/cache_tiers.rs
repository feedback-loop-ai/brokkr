//! Real SQLite `Store` persistence parity tests for cache-write tier settling,
//! interleaved late finishes, repeated-turn retries, reopened `attempt_id`s,
//! late `session-started` openers, and legacy float usage fallback (#1557).

use brokkr_core::envelope::EventType;
use brokkr_core::seat::meter::sum_usage;
use brokkr_core::seat::row::{costs as row_costs, facts};
use brokkr_core::seat::{seat_costs, TokenUsage};
use serde_json::{json, Value};

use super::{assert_reads_as_core, ms, read_sites, Journal, Site, SiteOrder};
use crate::test_support::plant_older_writer;
use crate::{SeatRows, Store};

fn turn_cp(input: u64, write: u64, tier: Option<(&str, u64)>) -> Value {
    let mut cp = json!({
        "step": "seat-turn",
        "turn": 1,
        "input_tokens": input,
        "output_tokens": 1,
        "cache_write_tokens": write,
    });
    if let Some((key, val)) = tier {
        cp[key] = json!(val);
    }
    cp
}

fn finish_5m_40() -> Value {
    json!({
        "step": "claude-code-session-finished",
        "input_tokens": 100,
        "output_tokens": 10,
        "cache_write_tokens": 40,
        "cache_write_5m_tokens": 40,
    })
}

fn finish_output(input: u64, output: u64) -> Value {
    json!({
        "step": "claude-code-session-finished",
        "input_tokens": input,
        "output_tokens": output,
    })
}

fn tiers_of(usage: Option<&TokenUsage>) -> (Option<u64>, Option<u64>, Option<u64>) {
    (
        usage.and_then(|u| u.cache_write_tokens),
        usage.and_then(|u| u.cache_write_5m_tokens),
        usage.and_then(|u| u.cache_write_1h_tokens),
    )
}

fn sum_site_tiers(sites: &[Site]) -> (Option<u64>, Option<u64>, Option<u64>) {
    let summed = sum_usage(sites.iter().filter_map(|site| site.usage.clone()));
    tiers_of(summed.as_ref())
}

fn start_with_prov(attempt: &str) -> (EventType, Value) {
    (
        EventType::EffectStarted,
        json!({
            "effect_id": "fx",
            "attempt_id": attempt,
            "provenance": [{"member": null, "provider": "anthropic"}],
        }),
    )
}

fn cp_event(attempt: &str, checkpoint: Value) -> (EventType, Value) {
    (
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "attempt_id": attempt, "checkpoint": checkpoint}),
    )
}

fn seed_journal(run_id: &str, realm: Option<&str>) -> Journal {
    let mut journal = Journal::new(run_id);
    journal.started("2026-01-01T00:00:00Z", realm);
    journal.phase("2026-01-01T00:00:01Z", "implement");
    journal.push(
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
        "2026-01-01T00:00:01Z",
    );
    journal.push(
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a1",
               "provenance": [{"member": null, "provider": "anthropic"}]}),
        "2026-01-01T00:00:02Z",
    );
    journal
}

fn reopen_steps(finish: Value) -> Vec<(EventType, Value)> {
    vec![
        start_with_prov("a1"),
        cp_event("a1", turn_cp(100, 40, None)),
        (
            EventType::EffectFailed,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        ),
        start_with_prov("a1"),
        cp_event("a1", turn_cp(100, 40, None)),
        cp_event("a1", finish),
    ]
}

/// Append `steps` through live `Store::append_next`, close the SQLite handle,
/// reopen from disk, and verify `window_sites`, persisted `seat_summary`
/// (`SeatFacts` and `row::costs`), and journal `seat_costs` all report `want`.
fn assert_live_append_and_cold_reload(
    run_id: &str,
    steps: Vec<(EventType, Value)>,
    want: (Option<u64>, Option<u64>, Option<u64>),
) -> brokkr_core::seat::row::SeatFacts {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    {
        let mut store = Store::open(&path).unwrap();
        let manifest = json!({"engine": "0.17.0"});
        store.create_run(run_id, "f", "self", &manifest).unwrap();
        store
            .append_next(
                run_id,
                EventType::RunStarted,
                json!({"feature": "f", "manifest": manifest}),
                None,
                None,
            )
            .unwrap();
        store
            .append_next(
                run_id,
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                None,
            )
            .unwrap();
        store
            .append_next(
                run_id,
                EventType::EffectRequested,
                json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
                None,
                None,
            )
            .unwrap();
        for (kind, payload) in steps {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        }
    }

    // Reopen fresh from disk so nothing comes from in-memory writer state.
    let store = Store::open(&path).unwrap();
    let events = store.load(run_id).unwrap();
    let rows = match store.seat_rows(run_id).unwrap() {
        SeatRows::Current(rows) => rows,
        SeatRows::Stale => panic!("{run_id}: persisted seat_summary read as stale"),
    };
    let seat_facts = facts(&rows)
        .into_iter()
        .next()
        .expect("implement seat facts");
    assert_eq!(tiers_of(seat_facts.usage.as_ref()), want, "{run_id} facts");

    let (from_journal, _) = seat_costs(&events);
    let (from_rows, _) = row_costs(&rows);
    assert_eq!(from_journal, from_rows, "{run_id} seat_costs vs rows");
    let seat_json = serde_json::to_value(&from_rows["implement"]).unwrap();
    assert_eq!(
        (
            seat_json.get("cache_write_tokens").and_then(Value::as_u64),
            seat_json
                .get("cache_write_5m_tokens")
                .and_then(Value::as_u64),
            seat_json
                .get("cache_write_1h_tokens")
                .and_then(Value::as_u64),
        ),
        want,
        "{run_id} persisted seat_summary costs"
    );

    let all_sites = read_sites(&store, i64::MIN, i64::MAX, SiteOrder::Provider);
    assert_eq!(sum_site_tiers(&all_sites), want, "{run_id} window_sites");
    assert_reads_as_core(&store, &[(run_id.to_string(), events)], i64::MIN, i64::MAX);
    seat_facts
}

#[test]
fn interleaved_late_finish_persists_through_sqlite_whole_and_disjoint_windows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    let mut journal = seed_journal("interleaved", Some("hearth"));
    journal.checkpoint("2026-01-01T00:00:02Z", "fx", "a1", turn_cp(100, 40, None));
    journal.failed("2026-01-01T00:00:02Z", "fx", "a1");
    journal.push(
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a2",
               "provenance": [{"member": null, "provider": "anthropic"}]}),
        "2026-01-01T00:00:03Z",
    );
    journal.checkpoint(
        "2026-01-01T00:00:03Z",
        "fx",
        "a2",
        turn_cp(120, 15, Some(("cache_write_1h_tokens", 15))),
    );
    journal.checkpoint("2026-01-01T00:00:04Z", "fx", "a1", finish_5m_40());
    journal.checkpoint("2026-01-01T00:00:05Z", "fx", "a2", finish_output(120, 20));
    {
        let store = Store::open(&path).unwrap();
        plant_older_writer(&store, "interleaved", &journal.events);
    }
    let store = Store::open(&path).unwrap();
    let runs = vec![("interleaved".to_string(), journal.events.clone())];
    let want = (Some(55), Some(40), Some(15));

    let whole = read_sites(
        &store,
        ms("2026-01-01T00:00:00Z"),
        ms("2026-01-01T00:00:06Z"),
        SiteOrder::Provider,
    );
    assert_eq!(sum_site_tiers(&whole), want);
    assert_reads_as_core(
        &store,
        &runs,
        ms("2026-01-01T00:00:00Z"),
        ms("2026-01-01T00:00:06Z"),
    );

    // Disjoint split windows [00..04) and [04..06) stay additive under SQLite `window_sites`.
    let left = read_sites(
        &store,
        ms("2026-01-01T00:00:00Z"),
        ms("2026-01-01T00:00:04Z"),
        SiteOrder::Provider,
    );
    let right = read_sites(
        &store,
        ms("2026-01-01T00:00:04Z"),
        ms("2026-01-01T00:00:06Z"),
        SiteOrder::Provider,
    );
    assert_reads_as_core(
        &store,
        &runs,
        ms("2026-01-01T00:00:00Z"),
        ms("2026-01-01T00:00:04Z"),
    );
    assert_reads_as_core(
        &store,
        &runs,
        ms("2026-01-01T00:00:04Z"),
        ms("2026-01-01T00:00:06Z"),
    );
    let combined = sum_usage(
        left.iter()
            .chain(&right)
            .filter_map(|site| site.usage.clone()),
    );
    assert_eq!(tiers_of(combined.as_ref()), want);

    let rows = match store.seat_rows("interleaved").unwrap() {
        SeatRows::Current(rows) => rows,
        SeatRows::Stale => panic!("interleaved seat_summary read as stale"),
    };
    assert_eq!(tiers_of(facts(&rows)[0].usage.as_ref()), want);
    let (from_journal, _) = seat_costs(&journal.events);
    let (from_rows, _) = row_costs(&rows);
    assert_eq!(from_journal, from_rows);
    let seat_json = serde_json::to_value(&from_rows["implement"]).unwrap();
    assert_eq!(seat_json["cache_write_tokens"], 55);
    assert_eq!(seat_json["cache_write_5m_tokens"], 40);
    assert_eq!(seat_json["cache_write_1h_tokens"], 15);
}

#[test]
fn retry_reopen_and_late_opener_persist_through_sqlite_reload() {
    // 1. Repeated-turn retry (`a1` 5m=40, `a2` identical untiered 40) -> (80, Some(40), None).
    assert_live_append_and_cold_reload(
        "retry-repeat",
        vec![
            start_with_prov("a1"),
            cp_event("a1", turn_cp(100, 40, None)),
            cp_event("a1", finish_5m_40()),
            (
                EventType::EffectFailed,
                json!({"effect_id": "fx", "attempt_id": "a1"}),
            ),
            start_with_prov("a2"),
            cp_event("a2", turn_cp(100, 40, None)),
            cp_event("a2", finish_output(100, 20)),
        ],
        (Some(80), Some(40), None),
    );

    // 2. Reopened same `attempt_id` (untiered -> 80; opening 2 SettledTiers -> (80, Some(40), None)).
    assert_live_append_and_cold_reload(
        "reopen-untiered",
        reopen_steps(finish_output(100, 10)),
        (Some(80), None, None),
    );
    assert_live_append_and_cold_reload(
        "reopen-settled-tiers",
        reopen_steps(finish_5m_40()),
        (Some(80), Some(40), None),
    );

    // 3. Late `session-started` after `claude-code-session-finished` keeps tiers & cost.
    let mut finish = finish_5m_40();
    finish["total_cost_usd"] = json!(0.5);
    finish["session_id"] = json!("s-1");
    let seat = assert_live_append_and_cold_reload(
        "late-opener",
        vec![
            start_with_prov("a1"),
            cp_event("a1", turn_cp(100, 40, None)),
            cp_event("a1", finish),
            cp_event(
                "a1",
                json!({"step": "session-started", "session_id": "s-2"}),
            ),
        ],
        (Some(40), Some(40), None),
    );
    assert_eq!(seat.last_attempt_cost, Some(0.5));
    assert_eq!(seat.session_id.as_deref(), Some("s-2"));
}

#[test]
fn legacy_float_usage_checkpoint_falls_back_to_result_through_sqlite_reload() {
    for (run_id, step) in [
        ("legacy-float-usage", "usage-reported"),
        ("legacy-float-finish", "claude-code-session-finished"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forge.db");
        let mut journal = seed_journal(run_id, None);
        journal.checkpoint(
            "2026-01-01T00:00:03Z",
            "fx",
            "a1",
            json!({"step": step, "input_tokens": 100.0}),
        );
        journal.push(
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "attempt_id": "a1",
                   "result": {"result": "complete", "output_tokens": 7}}),
            "2026-01-01T00:00:04Z",
        );
        {
            let store = Store::open(&path).unwrap();
            plant_older_writer(&store, run_id, &journal.events);
        }
        let store = Store::open(&path).unwrap();
        let rows = match store.seat_rows(run_id).unwrap() {
            SeatRows::Current(rows) => rows,
            SeatRows::Stale => panic!("{run_id}: persisted seat_summary read as stale"),
        };
        let (from_journal, _) = seat_costs(&journal.events);
        let (from_rows, _) = row_costs(&rows);
        assert_eq!(from_journal, from_rows, "{run_id}");
        let seat_json = serde_json::to_value(&from_rows["implement"]).unwrap();
        assert!(seat_json.get("input_tokens").is_none(), "{run_id}");
        assert_eq!(seat_json["output_tokens"], 7, "{run_id}");
    }
}
