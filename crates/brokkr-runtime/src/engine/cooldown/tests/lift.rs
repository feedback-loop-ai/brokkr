//! Decision 0106 ruling 3 (slice 0106c3a): current round on every probe and
//! waiting-driver lift consumption.

use super::probe_rows::{answer_starts, start_rows};
use super::*;

/// Decision 0106 ruling 3 (slice 0106c3a): after a probe's rate-limit refusal
/// writes round 2 in the same drive, the next probe's `'start'` row carries
/// round 2 rather than the terminal event's round 1.
#[test]
fn a_probe_after_a_refusal_in_its_drive_starts_at_the_current_round() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::RefuseThenAnswer,
        Some(1),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 30));
    let (mut engine, _now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();

    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "probe", "attempt:succeed"]
    );
    let starts = start_rows(&journal);
    let rounds: Vec<i64> = starts.iter().map(|row| row.rounds).collect();
    assert_eq!(rounds, [1, 2], "starts: {starts:?}");
    assert_eq!(answer_starts(&journal), [starts[1].seq]);
}

/// If `current_round` cannot read the effect's episode inside `hold_the_route`,
/// the probe parks with the episode error rather than writing a hold.
#[test]
fn hold_the_route_parks_when_episode_is_unreadable() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(1),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 30));
    let (mut engine, _now) = with_clock(engine);
    let bad_event = crate::envelope_builder::EnvelopeBuilder::new(
        EventType::EffectFailed,
        json!({"effect_id": "effect", "waits": "not-an-array"}),
    )
    .seq(2)
    .build();
    let wait = brokkr_core::ProviderWait {
        site: None,
        provider: "claude".into(),
        route: "first".into(),
        words: "rate limited".into(),
        retry_after_seconds: Some(1),
        seconds: 1,
        until: base(),
        rounds: 1,
        held: None,
    };
    request_effect(&mut engine);
    let events = engine.store.load(&engine.run_id).unwrap();
    let state = fold(&events).unwrap();
    let res = engine
        .probe(&[bad_event], &state, "effect", "work", &wait)
        .unwrap();
    match res {
        super::super::probe::Probe::Parked(park) => {
            assert!(
                park.reason().contains("an earlier wait does not read"),
                "unexpected park: {park}"
            );
        }
        _ => panic!("expected Probe::Parked"),
    }
}
