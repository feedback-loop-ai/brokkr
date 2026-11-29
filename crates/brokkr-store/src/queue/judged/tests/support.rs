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
    store
        .conn
        .execute(
            "INSERT INTO runs (run_id, feature, bundle_name, manifest, created_at)
             VALUES (?1, 'f', 'b', '{}', '2026-01-01T00:00:00Z')",
            [run_id],
        )
        .unwrap();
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
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
         VALUES ('answer', ?1, ?2)",
        params![start_seq, answered_at.unix_timestamp()],
    )
    .unwrap();
}

pub(in crate::queue) fn plant_start_raw(
    conn: &Connection,
    probe_sql: &str,
    run_sql: &str,
    cleared_through_sql: &str,
    started_at: OffsetDateTime,
) -> i64 {
    conn.query_row(
        &format!(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', {probe_sql}, {run_sql}, 'eff', '', 1, 'claude', 'first',
                     {cleared_through_sql}, ?1)
             RETURNING seq"
        ),
        [started_at.unix_timestamp()],
        |r| r.get(0),
    )
    .unwrap()
}

pub(in crate::queue) fn plant_answered_probe(
    store: &Store,
    probe: &str,
    cleared_through_seq: i64,
    started_at: OffsetDateTime,
    answered_at: OffsetDateTime,
) -> i64 {
    let start_seq = plant_start_raw(
        &store.conn,
        &format!("'{probe}'"),
        "'run-a'",
        &cleared_through_seq.to_string(),
        started_at,
    );
    plant_answer(&store.conn, start_seq, answered_at);
    start_seq
}

pub(in crate::queue) fn plant_grant_raw(
    conn: &Connection,
    run_sql: &str,
    effect_sql: &str,
    probe_sql: &str,
    operator_sql: &str,
    until_at: OffsetDateTime,
    recorded_at: OffsetDateTime,
) -> i64 {
    conn.query_row(
        &format!(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES ('c1', {run_sql}, {effect_sql}, '', 1, {probe_sql}, 'claude', 'first',
                     ?1, {operator_sql}, 'why', ?2)
             RETURNING seq"
        ),
        params![until_at.unix_timestamp(), recorded_at.unix_timestamp()],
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
    conn.execute(
        &format!(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
             VALUES (?1, ?2, {site_sql}, 'claude', 'first', ?3, {reason_sql}, 1, ?4)"
        ),
        params![run_id, event_seq, until, recorded_at],
    )
    .unwrap();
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

pub(in crate::queue) fn plant_grant_times(
    conn: &Connection,
    cmd: &str,
    effect_id: &str,
    probe: &str,
    until_at: i64,
    recorded_at: i64,
) -> i64 {
    conn.query_row(
        "INSERT INTO provider_lifts
            (command_id, run_id, effect_id, site, rounds, probe, provider, route,
             until_at, operator, reason, recorded_at)
         VALUES (?1, 'run-a', ?2, '', 1, ?3, 'claude', 'first', ?4, 'op', 'why', ?5)
         RETURNING seq",
        params![cmd, effect_id, probe, until_at, recorded_at],
        |r| r.get(0),
    )
    .unwrap()
}

pub(in crate::queue) fn plant_start_ts(
    conn: &Connection,
    probe: &str,
    effect_id: &str,
    rounds: i64,
    cleared_through: &dyn rusqlite::ToSql,
    started_at: &dyn rusqlite::ToSql,
) -> i64 {
    conn.query_row(
        "INSERT INTO provider_lift_probes
            (kind, probe, run_id, effect_id, site, rounds, provider, route,
             cleared_through_seq, started_at)
         VALUES ('start', ?1, 'run-a', ?2, '', ?3, 'claude', 'first', ?4, ?5)
         RETURNING seq",
        params![probe, effect_id, rounds, cleared_through, started_at],
        |r| r.get(0),
    )
    .unwrap()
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
