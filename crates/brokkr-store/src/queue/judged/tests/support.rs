//! Shared test fixtures, raw SQL planters and reader-refusal helpers for
//! `queue::judged::tests` and `queue::lift::tests` (decision 0106 slice 0106c1).

use std::path::PathBuf;

use brokkr_core::envelope::EventType;
use rusqlite::{params, Connection};
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::queue::QueueRefusal;
use crate::{
    CooldownAppend, Cooling, LiftGrant, LiftId, NewLiftGrant, ProbeHold, ProbeStart, Store,
    StoreError,
};

pub(in crate::queue) fn at_now(seconds: i64) -> OffsetDateTime {
    let base = OffsetDateTime::now_utc().unix_timestamp();
    OffsetDateTime::from_unix_timestamp(base + seconds).unwrap()
}

pub(in crate::queue) fn at_2099(seconds: i64) -> OffsetDateTime {
    let base = OffsetDateTime::parse("2099-01-01T00:00:00Z", &Rfc3339).expect("fixed instant");
    base + Duration::seconds(seconds)
}

pub(in crate::queue) fn at_epoch(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000 + seconds).unwrap()
}

pub(in crate::queue) fn planted_run(store: &Store, run_id: &str) {
    crate::test_support::plant_run(&store.conn, run_id, "{}").unwrap();
}

pub(in crate::queue) fn open_store(runs: &[&str]) -> (tempfile::TempDir, PathBuf, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("store.db");
    let store = Store::open(&path).expect("open store");
    runs.iter().for_each(|run| planted_run(&store, run));
    (dir, path, store)
}

pub(in crate::queue) fn append_cooling(
    store: &mut Store,
    run_id: &str,
    provider: &str,
    route: &str,
    until_at: OffsetDateTime,
    reason: &str,
) {
    append_cooling_with_retry(store, run_id, provider, route, until_at, reason, None);
}

pub(in crate::queue) fn append_cooling_with_retry(
    store: &mut Store,
    run_id: &str,
    provider: &str,
    route: &str,
    until_at: OffsetDateTime,
    reason: &str,
    retry_after_seconds: Option<u64>,
) {
    let event = CooldownAppend {
        run_id,
        fenced: None,
        event_type: EventType::EffectFailed,
        payload: json!({"effect_id": "eff", "error": reason}),
        causation_id: None,
        attempt_id: None,
    };
    let row = Cooling {
        site: String::new(),
        provider: provider.into(),
        route: route.into(),
        until_at,
        reason: reason.into(),
        retry_after_seconds,
        rounds: 1,
        held: None,
    };
    store.append_with_cooldowns(event, &[row]).unwrap();
}

pub(in crate::queue) fn default_probe_hold(deadline: OffsetDateTime) -> ProbeHold<'static> {
    ProbeHold {
        run_id: "run-a",
        effect_id: "eff",
        attempt_id: "att-1",
        site: "",
        rounds: 1,
        provider: "claude",
        route: "first",
        deadline,
    }
}

pub(in crate::queue) fn default_retry_append() -> CooldownAppend<'static> {
    CooldownAppend {
        run_id: "run-a",
        fenced: None,
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "eff", "attempt_id": "att-2"}),
        causation_id: None,
        attempt_id: None,
    }
}

pub(in crate::queue) fn make_grant<'a>(
    command_id: &'a str,
    run_id: &'a str,
    effect_id: &'a str,
    probe: &'a str,
    route: &'a str,
    until_at: OffsetDateTime,
) -> NewLiftGrant<'a> {
    NewLiftGrant {
        command_id,
        run_id,
        effect_id,
        site: "",
        rounds: 1,
        probe,
        provider: "claude",
        route,
        until_at,
        operator: "op",
        reason: "provider recovered",
    }
}

pub(in crate::queue) fn make_start<'a>(
    probe: &'a str,
    lift: Option<LiftId>,
    run_id: &'a str,
    effect_id: &'a str,
) -> ProbeStart<'a> {
    ProbeStart {
        probe,
        lift,
        run_id,
        effect_id,
        site: "",
        rounds: 1,
        provider: "claude",
        route: "first",
    }
}

pub(in crate::queue) fn with_pragmas<T>(
    conn: &Connection,
    fks_off: bool,
    checks_off: bool,
    f: impl FnOnce(&Connection) -> T,
) -> T {
    if fks_off {
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    }
    if checks_off {
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
    }
    let out = f(conn);
    if checks_off {
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
    }
    if fks_off {
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    }
    out
}

pub(in crate::queue) fn plant_answer(
    conn: &Connection,
    start_seq: i64,
    answered_at: OffsetDateTime,
) {
    crate::test_support::plant_raw_answer(conn, start_seq, answered_at.unix_timestamp());
}

pub(in crate::queue) fn plant_start(
    conn: &Connection,
    probe_sql: &str,
    run_sql: &str,
    effect_id: &str,
    rounds: i64,
    cleared_through: &dyn rusqlite::ToSql,
    started_at: &dyn rusqlite::ToSql,
) -> i64 {
    crate::test_support::plant_raw_start(
        conn,
        &crate::test_support::RawStart {
            probe_sql,
            run_sql,
            effect_id,
            rounds,
            provider: "claude",
            route: "first",
            cleared_through,
            started_at,
        },
    )
}

pub(in crate::queue) fn plant_answered_probe(
    store: &Store,
    probe: &str,
    cleared_through_seq: i64,
    started_at: OffsetDateTime,
    answered_at: OffsetDateTime,
) -> i64 {
    let start_seq = plant_start(
        &store.conn,
        &format!("'{probe}'"),
        "'run-a'",
        "eff",
        1,
        &cleared_through_seq,
        &started_at.unix_timestamp(),
    );
    plant_answer(&store.conn, start_seq, answered_at);
    start_seq
}

pub(in crate::queue) struct RawGrant<'a> {
    pub(in crate::queue) command_id: &'a str,
    pub(in crate::queue) run_sql: &'a str,
    pub(in crate::queue) effect_sql: &'a str,
    pub(in crate::queue) probe_sql: &'a str,
    pub(in crate::queue) operator_sql: &'a str,
    pub(in crate::queue) until_at: i64,
    pub(in crate::queue) recorded_at: i64,
}

pub(in crate::queue) fn plant_grant(conn: &Connection, grant: &RawGrant<'_>) -> i64 {
    conn.query_row(
        &format!(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES (?1, {}, {}, '', 1, {}, 'claude', 'first', ?2, {}, 'why', ?3)
             RETURNING seq",
            grant.run_sql, grant.effect_sql, grant.probe_sql, grant.operator_sql,
        ),
        params![grant.command_id, grant.until_at, grant.recorded_at],
        |r| r.get(0),
    )
    .unwrap()
}

pub(in crate::queue) fn plant_cooldown_raw(
    conn: &Connection,
    run_id: &str,
    event_seq: i64,
    site_sql: &str,
    until: impl rusqlite::ToSql,
    reason_sql: &str,
    recorded_at: i64,
) {
    crate::test_support::plant_raw_cooldown(
        conn,
        &crate::test_support::RawCooldown {
            run_id,
            event_seq,
            site_sql,
            provider: "claude",
            route: "first",
            until: &until,
            reason_sql,
            recorded_at,
        },
    );
}

pub(in crate::queue) fn queue_refusal<T>(res: Result<T, StoreError>) -> QueueRefusal {
    match res.err().expect("expected queue refusal") {
        StoreError::Queue(refused) => refused,
        other => panic!("not a queue refusal: {other:?}"),
    }
}

pub(in crate::queue) fn assert_all_readers_refuse(
    store: &mut Store,
    now: OffsetDateTime,
    check_unconsumed: bool,
    expected_text: Option<&str>,
    pred: impl Fn(&QueueRefusal) -> bool,
) {
    let hold = default_probe_hold(now + Duration::seconds(3600));
    let mut errors = vec![
        store.cooldowns_in_force(now).unwrap_err(),
        store.cooldown("claude", "first", now).unwrap_err(),
        store.hold_probe(&hold, now).unwrap_err(),
        store
            .append_clear(default_retry_append(), &[("claude", "first")], now)
            .unwrap_err(),
    ];
    if check_unconsumed {
        errors.push(store.unconsumed_lifts("run-a", "eff").unwrap_err());
    }
    for err in errors {
        if let Some(want) = expected_text {
            assert_eq!(err.to_string(), want, "{err:?}");
        }
        assert!(
            matches!(&err, StoreError::Queue(r) if pred(r)),
            "{err:?} ({err})"
        );
    }
}

pub(in crate::queue) fn expected_grant(
    id: LiftId,
    command_id: &str,
    effect_id: &str,
    probe: &str,
    until_at: OffsetDateTime,
    recorded_at: OffsetDateTime,
) -> LiftGrant {
    LiftGrant {
        id,
        command_id: command_id.into(),
        run_id: "run-a".into(),
        effect_id: effect_id.into(),
        site: String::new(),
        rounds: 1,
        probe: probe.into(),
        provider: "claude".into(),
        route: "first".into(),
        until_at,
        operator: "op".into(),
        reason: "why".into(),
        recorded_at,
    }
}
