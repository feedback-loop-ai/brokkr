//! Clearing rule in the one in-force read (decision 0106 ruling 3 & amendment
//! of decision 0103 rulings 6 and 7, slice 0106c1).

use brokkr_core::envelope::EventType;
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::planted_run;
use crate::queue::refusal::QueueRefusal;
use crate::{CooldownAggregate, CooldownAppend, Cooling, ProbeHold, ProbeStart, Store, StoreError};

fn base() -> OffsetDateTime {
    OffsetDateTime::parse("2099-01-01T00:00:00Z", &Rfc3339).expect("fixed instant parses")
}

fn at(seconds: i64) -> OffsetDateTime {
    base() + Duration::seconds(seconds)
}

fn append_cooling(
    store: &mut Store,
    run: &str,
    provider: &str,
    route: &str,
    until: OffsetDateTime,
    reason: &str,
) {
    let cooling = Cooling {
        site: String::new(),
        provider: provider.into(),
        route: route.into(),
        until_at: until,
        reason: reason.into(),
        retry_after_seconds: Some(60),
        rounds: 1,
        held: None,
    };
    store
        .append_with_cooldowns(
            CooldownAppend {
                run_id: run,
                fenced: None,
                event_type: EventType::EffectFailed,
                payload: json!({"effect_id": "eff", "error": reason}),
                causation_id: None,
                attempt_id: None,
            },
            &[cooling],
        )
        .unwrap();
}

fn probe<'a>(
    probe: &'a str,
    run: &'a str,
    provider: &'a str,
    route: &'a str,
    rounds: u64,
) -> ProbeStart<'a> {
    ProbeStart {
        probe,
        lift: None,
        run_id: run,
        effect_id: "eff",
        site: "",
        rounds,
        provider,
        route,
    }
}

/// An answered probe clears every cool-down row at or below its start's
/// `cleared_through_seq` snapshot, and leaves any row recorded during or after
/// the probe in force. Also verifies fail-closed refusal on an unreadable
/// probe row and v7 read-only preservation.
#[test]
fn a_probe_answer_clears_only_rows_recorded_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    // Row 1 recorded before the probe starts.
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "before");
    assert_eq!(store.cooldowns_in_force(at(600)).unwrap().len(), 1);

    let start = store
        .start_probe(
            &ProbeStart {
                probe: "p-1",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            at(0),
        )
        .unwrap();
    assert_eq!(start.cleared_through_seq, 1);

    // Row 2 recorded during the probe (higher seq than the snapshot).
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "during");
    store.answer_probe(start.id, at(10)).unwrap();

    // Row 1 is cleared; row 2 survives in both cooldowns_in_force and cooldown.
    let in_force = store.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(in_force.len(), 1);
    assert_eq!(in_force[0].reason, "during");
    let agg = store.cooldown("claude", "first", at(600)).unwrap().unwrap();
    assert!(matches!(agg, CooldownAggregate::Ordinary(end) if end.reason == "during"));

    // A second answered probe with snapshot 2 clears row 2 as well.
    let start2 = store
        .start_probe(
            &ProbeStart {
                probe: "p-2",
                lift: None,
                run_id: "run-a",
                effect_id: "eff",
                site: "",
                rounds: 2,
                provider: "claude",
                route: "first",
            },
            at(20),
        )
        .unwrap();
    assert_eq!(start2.cleared_through_seq, 2);
    store.answer_probe(start2.id, at(30)).unwrap();
    assert_eq!(store.cooldowns_in_force(at(600)).unwrap(), vec![]);
    assert_eq!(store.cooldown("claude", "first", at(600)).unwrap(), None);

    // Fail closed: an unreadable probe row refuses cooldowns_in_force and cooldown.
    store
        .conn
        .execute(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-bad', 'run-a', 'eff', '', 3, 'claude', 'first', 99, ?1)",
            [i64::MAX],
        )
        .unwrap();
    let err1 = store.cooldowns_in_force(at(600)).unwrap_err();
    let err2 = store.cooldown("claude", "first", at(600)).unwrap_err();
    assert!(matches!(
        err1,
        StoreError::Queue(QueueRefusal::LiftProbeTime { .. })
    ));
    assert!(matches!(
        err2,
        StoreError::Queue(QueueRefusal::LiftProbeTime { .. })
    ));
}

/// An unanswered probe start clears nothing.
#[test]
fn an_unanswered_start_clears_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "held");
    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(0))
        .unwrap();
    assert_eq!(start.cleared_through_seq, 1);

    let in_force = store.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(in_force.len(), 1);
    assert_eq!(in_force[0].reason, "held");
    assert!(store
        .cooldown("claude", "first", at(600))
        .unwrap()
        .is_some());
}

/// An answered probe clears only its own `(provider, route)`, leaving other
/// routes on the same provider and the same route on another provider intact.
#[test]
fn a_clearing_is_per_provider_and_route() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "target");
    append_cooling(
        &mut store,
        "run-b",
        "claude",
        "second",
        at(3600),
        "other-route",
    );
    append_cooling(
        &mut store,
        "run-b",
        "codex",
        "first",
        at(3600),
        "other-provider",
    );

    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(0))
        .unwrap();
    assert_eq!(start.cleared_through_seq, 3);
    store.answer_probe(start.id, at(10)).unwrap();

    assert_eq!(store.cooldown("claude", "first", at(600)).unwrap(), None);
    assert!(store
        .cooldown("claude", "second", at(600))
        .unwrap()
        .is_some());
    assert!(store.cooldown("codex", "first", at(600)).unwrap().is_some());
    let reasons: Vec<String> = store
        .cooldowns_in_force(at(600))
        .unwrap()
        .into_iter()
        .map(|row| row.reason)
        .collect();
    assert_eq!(reasons, ["other-route", "other-provider"]);
}

/// A standing probe hold (`probe_holds` with `ended_at IS NULL`) is never
/// cleared by an answered probe in `provider_lift_probes`.
#[test]
fn a_standing_probe_hold_is_never_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    store
        .hold_probe(
            &ProbeHold {
                run_id: "run-b",
                attempt_id: "att-1",
                site: "",
                provider: "claude",
                route: "first",
                deadline: at(120),
            },
            at(0),
        )
        .unwrap();
    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "row");

    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(1))
        .unwrap();
    store.answer_probe(start.id, at(2)).unwrap();

    // The cool-down row is cleared, but the standing probe hold remains.
    let in_force = store.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(in_force.len(), 1);
    assert!(in_force[0].probe);
    let agg = store.cooldown("claude", "first", at(600)).unwrap().unwrap();
    assert!(matches!(
        agg,
        CooldownAggregate::Held { ordinary: None, .. }
    ));

    // Also verify a v7 read-only journal without lift tables still reads its
    // cool-down row and standing probe hold cleanly.
    let sub = tempfile::tempdir().unwrap();
    let sub_path = sub.path().join("forge.db");
    let mut s7 = Store::open(&sub_path).unwrap();
    planted_run(&s7, "run-v7");
    s7.hold_probe(
        &ProbeHold {
            run_id: "run-v7",
            attempt_id: "att-v7",
            site: "",
            provider: "claude",
            route: "first",
            deadline: at(120),
        },
        at(0),
    )
    .unwrap();
    append_cooling(&mut s7, "run-v7", "claude", "first", at(3600), "v7-row");
    s7.conn
        .execute_batch(
            "DROP TABLE provider_lift_probes;
             DROP TABLE provider_lifts;
             UPDATE meta SET value = '7' WHERE key = 'queue_schema';",
        )
        .unwrap();
    drop(s7);

    let ro = Store::open_read_only(&sub_path).unwrap();
    let v7_rows = ro.cooldowns_in_force(at(600)).unwrap();
    assert_eq!(v7_rows.len(), 2);
    assert!(!v7_rows[0].probe);
    assert!(v7_rows[1].probe);
}

/// Once an answered probe clears a route's unexpired cool-down row, both
/// `hold_probe` and `append_clear` see the route open and succeed.
#[test]
fn a_cleared_row_no_longer_holds_a_probe_hold_or_a_retry_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    planted_run(&store, "run-a");
    planted_run(&store, "run-b");

    append_cooling(&mut store, "run-b", "claude", "first", at(3600), "cooling");

    let hold = ProbeHold {
        run_id: "run-a",
        attempt_id: "att-1",
        site: "",
        provider: "claude",
        route: "first",
        deadline: at(120),
    };
    let retry_event = || CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "eff", "attempt_id": "att-2"}),
        causation_id: None,
        attempt_id: None,
    };

    // Before the probe answers, both hold_probe and append_clear refuse.
    let contended = store.hold_probe(&hold, at(10)).unwrap_err();
    assert!(matches!(
        contended,
        StoreError::Queue(QueueRefusal::ProbeHoldContended(_))
    ));
    let held = store
        .append_clear(retry_event(), &[("claude", "first")], at(10))
        .unwrap_err();
    assert!(matches!(
        held,
        StoreError::Queue(QueueRefusal::StartHeld(_))
    ));

    // After a probe starts and answers, the cleared row holds neither.
    let start = store
        .start_probe(&probe("p-1", "run-a", "claude", "first", 1), at(11))
        .unwrap();
    store.answer_probe(start.id, at(12)).unwrap();

    store
        .append_clear(retry_event(), &[("claude", "first")], at(15))
        .unwrap();
    store.hold_probe(&hold, at(16)).unwrap();
}
