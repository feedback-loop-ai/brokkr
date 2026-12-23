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
        "reasoning_output_tokens": 2,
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

fn assert_store_parity(
    store: &Store,
    run_id: &str,
    label: &str,
    want: (Option<u64>, Option<u64>, Option<u64>),
    sited: bool,
) -> brokkr_core::seat::row::SeatFacts {
    let events = store.load(run_id).unwrap();
    let rows = match store.seat_rows(run_id).unwrap() {
        SeatRows::Current(rows) => rows,
        SeatRows::Stale => panic!("{run_id} ({label}): seat_summary read as stale"),
    };
    let seat_facts = facts(&rows)
        .into_iter()
        .next()
        .expect("implement seat facts");
    let usage = seat_facts.usage.as_ref().expect("usage present");
    assert_eq!(tiers_of(Some(usage)), want, "{run_id} ({label}) facts");

    let (from_journal, _) = seat_costs(&events);
    let (from_rows, _) = row_costs(&rows);
    assert_eq!(
        from_journal, from_rows,
        "{run_id} ({label}) seat_costs vs rows"
    );
    let seat_json = serde_json::to_value(&from_rows["implement"]).unwrap();
    let field_u64 = |k: &str| seat_json.get(k).and_then(Value::as_u64);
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
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_tokens,
            usage.cache_write_tokens,
            usage.cache_write_5m_tokens,
            usage.cache_write_1h_tokens,
            usage.reasoning_output_tokens,
        ),
        "{run_id} ({label}) full usage parity"
    );

    if sited {
        let all_sites = read_sites(store, i64::MIN, i64::MAX, SiteOrder::Provider);
        let site_usage = sum_usage(all_sites.iter().filter_map(|site| site.usage.clone()));
        assert_eq!(
            site_usage.as_ref(),
            Some(usage),
            "{run_id} ({label}) window_sites full usage"
        );
        assert_reads_as_core(store, &[(run_id.to_string(), events)], i64::MIN, i64::MAX);
    }
    seat_facts
}

fn append_live_run(
    path: &std::path::Path,
    run_id: &str,
    engine: &str,
    steps: Vec<(EventType, Value)>,
) -> Store {
    let mut store = Store::open(path).unwrap();
    let manifest = json!({"engine": engine});
    store.create_run(run_id, "f", "self", &manifest).unwrap();
    for (kind, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "f", "manifest": manifest}),
        ),
        (EventType::PhaseEntered, json!({"phase": "implement"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "implement", "phase": "implement"}),
        ),
    ]
    .into_iter()
    .chain(steps)
    {
        store
            .append_next(run_id, kind, payload, None, None)
            .unwrap();
    }
    store
}

/// Append `steps` through live `Store::append_next`, verify live projections
/// BEFORE closing, then close and reopen fresh from disk and verify cold reload
/// parity across `window_sites`, persisted `seat_summary`, and `seat_costs`.
fn assert_live_append_and_cold_reload(
    run_id: &str,
    steps: Vec<(EventType, Value)>,
    want: (Option<u64>, Option<u64>, Option<u64>),
    sited: bool,
) -> brokkr_core::seat::row::SeatFacts {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    {
        let store = append_live_run(&path, run_id, "0.17.0", steps);
        assert_store_parity(&store, run_id, "live", want, sited);
    }
    let store = Store::open(&path).unwrap();
    assert_store_parity(&store, run_id, "reopened", want, sited)
}

#[test]
fn interleaved_late_finish_persists_through_sqlite_whole_and_disjoint_windows() {
    let live = assert_live_append_and_cold_reload(
        "interleaved-live",
        vec![
            start_with_prov("a1"),
            cp_event("a1", turn_cp(100, 40, None)),
            (
                EventType::EffectFailed,
                json!({"effect_id": "fx", "attempt_id": "a1"}),
            ),
            start_with_prov("a2"),
            cp_event("a2", turn_cp(120, 15, Some(("cache_write_1h_tokens", 15)))),
            cp_event("a1", finish_5m_40()),
            cp_event("a2", finish_output(120, 20)),
        ],
        (Some(55), Some(40), Some(15)),
        true,
    );
    let live_usage = live.usage.as_ref().unwrap();
    assert_eq!(live_usage.output_tokens, Some(30));
    assert_eq!(live_usage.reasoning_output_tokens, Some(2));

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
    let (t0, t4, t6) = (
        ms("2026-01-01T00:00:00Z"),
        ms("2026-01-01T00:00:04Z"),
        ms("2026-01-01T00:00:06Z"),
    );
    let left = read_sites(&store, t0, t4, SiteOrder::Provider);
    let right = read_sites(&store, t4, t6, SiteOrder::Provider);
    assert_reads_as_core(&store, &runs, t0, t4);
    assert_reads_as_core(&store, &runs, t4, t6);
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
        true,
    );

    // 2. Reopened same `attempt_id`: untiered (80), opening 2 SettledTiers (80, 40, None),
    //    and two finishing records (opening 2 supersedes opening 1's session -> (15, None, 15)).
    assert_live_append_and_cold_reload(
        "reopen-untiered",
        reopen_steps(finish_output(100, 10)),
        (Some(80), None, None),
        true,
    );
    assert_live_append_and_cold_reload(
        "reopen-settled-tiers",
        reopen_steps(finish_5m_40()),
        (Some(80), Some(40), None),
        true,
    );
    assert_live_append_and_cold_reload(
        "reopen-two-finishings",
        vec![
            start_with_prov("a1"),
            cp_event("a1", finish_5m_40()),
            (
                EventType::EffectFailed,
                json!({"effect_id": "fx", "attempt_id": "a1"}),
            ),
            start_with_prov("a1"),
            cp_event("a1", turn_cp(120, 15, Some(("cache_write_1h_tokens", 15)))),
            cp_event("a1", finish_output(120, 20)),
        ],
        (Some(15), None, Some(15)),
        true,
    );

    // 3. Providerless reopen keeps both openings separated in persisted `seat_summary`.
    let start_no_prov = (
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a1"}),
    );
    let pl = assert_live_append_and_cold_reload(
        "reopen-providerless",
        vec![
            start_no_prov.clone(),
            cp_event("a1", turn_cp(100, 40, None)),
            (
                EventType::EffectFailed,
                json!({"effect_id": "fx", "attempt_id": "a1"}),
            ),
            start_no_prov,
            cp_event("a1", turn_cp(100, 40, None)),
            cp_event("a1", finish_5m_40()),
        ],
        (Some(80), Some(40), None),
        false,
    );
    assert_eq!(pl.usage.as_ref().unwrap().output_tokens, Some(11));
    assert_eq!(pl.usage.as_ref().unwrap().reasoning_output_tokens, Some(2));

    // 4. Late `session-started` after `claude-code-session-finished` keeps tiers & cost.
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
        true,
    );
    assert_eq!(seat.last_attempt_cost, Some(0.5));
    assert_eq!(seat.session_id.as_deref(), Some("s-2"));
}

#[test]
fn legacy_float_usage_checkpoint_falls_back_to_result_through_sqlite_reload() {
    let check = |store: &Store, run_id: &str, label: &str| {
        let events = store.load(run_id).unwrap();
        let rows = match store.seat_rows(run_id).unwrap() {
            SeatRows::Current(rows) => rows,
            SeatRows::Stale => panic!("{run_id} ({label}): persisted seat_summary read as stale"),
        };
        let (from_journal, _) = seat_costs(&events);
        let (from_rows, _) = row_costs(&rows);
        assert_eq!(from_journal, from_rows, "{run_id} ({label})");
        let seat_json = serde_json::to_value(&from_rows["implement"]).unwrap();
        assert_eq!(
            seat_json["input_tokens"], "not reported",
            "{run_id} ({label})"
        );
        assert_eq!(seat_json["output_tokens"], 7, "{run_id} ({label})");
    };
    for (run_id, step) in [
        ("legacy-float-usage", "usage-reported"),
        ("legacy-float-finish", "claude-code-session-finished"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forge.db");
        {
            let store = append_live_run(
                &path,
                run_id,
                "0.16.1",
                vec![
                    start_with_prov("a1"),
                    cp_event("a1", json!({"step": step, "input_tokens": 100.0})),
                    (
                        EventType::EffectSucceeded,
                        json!({"effect_id": "fx", "attempt_id": "a1", "result": {"result": "complete", "output_tokens": 7}}),
                    ),
                ],
            );
            check(&store, run_id, "live");
        }
        let store = Store::open(&path).unwrap();
        check(&store, run_id, "reopened");
    }
}

#[test]
fn sited_start_then_providerless_reopen_persists_through_sqlite_reload() {
    let start_no_prov = (
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a1"}),
    );
    let fail = (
        EventType::EffectFailed,
        json!({"effect_id": "fx", "attempt_id": "a1"}),
    );
    let check_mixed = |run_id: &str,
                       steps: Vec<(EventType, Value)>,
                       want_seat: (Option<u64>, Option<u64>, Option<u64>),
                       want_seat_out: Option<u64>,
                       want_site_out: Option<u64>,
                       want_site_5m: Option<u64>| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forge.db");
        let verify = |store: &Store, label: &str| {
            let facts = assert_store_parity(store, run_id, label, want_seat, false);
            assert_eq!(
                facts.usage.as_ref().and_then(|u| u.output_tokens),
                want_seat_out,
                "{run_id} ({label}) seat output"
            );
            let events = store.load(run_id).unwrap();
            assert_reads_as_core(store, &[(run_id.to_string(), events)], i64::MIN, i64::MAX);
            let all_sites = read_sites(store, i64::MIN, i64::MAX, SiteOrder::Provider);
            let site_usage = sum_usage(all_sites.iter().filter_map(|site| site.usage.clone()));
            assert_eq!(
                site_usage.as_ref().and_then(|u| u.output_tokens),
                want_site_out,
                "{run_id} ({label}) site output"
            );
            assert_eq!(
                site_usage.as_ref().and_then(|u| u.cache_write_5m_tokens),
                want_site_5m,
                "{run_id} ({label}) site 5m"
            );
        };
        {
            let store = append_live_run(&path, run_id, "0.17.0", steps);
            verify(&store, "live");
        }
        let store = Store::open(&path).unwrap();
        verify(&store, "reopened");
    };

    // 1. Sited turn + providerless reopen turn + settling 5m finish:
    // seat rows sum both openings (11 out, 80 write, 40 5m); site 0 keeps opening 0's turn alone.
    check_mixed(
        "reopen-sited-then-providerless-finish",
        vec![
            start_with_prov("a1"),
            cp_event("a1", turn_cp(100, 40, None)),
            fail.clone(),
            start_no_prov.clone(),
            cp_event("a1", turn_cp(100, 40, None)),
            cp_event("a1", finish_5m_40()),
        ],
        (Some(80), Some(40), None),
        Some(11),
        Some(1),
        None,
    );

    // 2. Sited turn + settling 5m finish, then providerless reopen turn:
    // site 0 retains its own settled 5m tier (10 out, 40 5m) uncorrupted by opening 1.
    check_mixed(
        "reopen-sited-settled-then-providerless-turn",
        vec![
            start_with_prov("a1"),
            cp_event("a1", turn_cp(100, 40, None)),
            cp_event("a1", finish_5m_40()),
            fail.clone(),
            start_no_prov.clone(),
            cp_event("a1", turn_cp(100, 40, None)),
        ],
        (Some(80), Some(40), None),
        Some(11),
        Some(10),
        Some(40),
    );

    // 3. Sited finish, then providerless reopen finish moves session off site 0.
    check_mixed(
        "reopen-sited-finish-then-providerless-finish",
        vec![
            start_with_prov("a1"),
            cp_event("a1", finish_5m_40()),
            fail,
            start_no_prov,
            cp_event("a1", finish_output(120, 20)),
        ],
        (None, None, None),
        Some(20),
        None,
        None,
    );
}
