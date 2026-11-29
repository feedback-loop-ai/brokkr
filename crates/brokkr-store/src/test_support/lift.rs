//! Raw `provider_cooldowns` and `provider_lift_probes` planters for tests
//! across `brokkr-store` and `brokkr-runtime` (decision 0071 ruling 5;
//! decision 0106 slice 0106c2).

use rusqlite::{params, Connection, ToSql};

/// One raw `provider_cooldowns` row planted past the store's writers.
pub struct RawCooldown<'a> {
    pub run_id: &'a str,
    pub event_seq: i64,
    pub site_sql: &'a str,
    pub provider: &'a str,
    pub route: &'a str,
    pub until: &'a dyn ToSql,
    pub reason_sql: &'a str,
    pub recorded_at: i64,
}

/// Insert one raw `provider_cooldowns` row.
pub fn plant_raw_cooldown(conn: &Connection, row: &RawCooldown<'_>) {
    conn.execute(
        &format!(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
             VALUES (?1, ?2, {}, ?3, ?4, ?5, {}, 1, ?6)",
            row.site_sql, row.reason_sql,
        ),
        params![
            row.run_id,
            row.event_seq,
            row.provider,
            row.route,
            row.until,
            row.recorded_at,
        ],
    )
    .unwrap();
}

/// One raw `provider_lift_probes` `'start'` row planted past the store's writers.
pub struct RawStart<'a> {
    pub probe_sql: &'a str,
    pub run_sql: &'a str,
    pub effect_id: &'a str,
    pub rounds: i64,
    pub provider: &'a str,
    pub route: &'a str,
    pub cleared_through: &'a dyn ToSql,
    pub started_at: &'a dyn ToSql,
}

/// Insert one raw `provider_lift_probes` `'start'` row and return its `seq`.
pub fn plant_raw_start(conn: &Connection, row: &RawStart<'_>) -> i64 {
    conn.query_row(
        &format!(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', {}, {}, ?1, '', ?2, ?3, ?4, ?5, ?6)
             RETURNING seq",
            row.probe_sql, row.run_sql,
        ),
        params![
            row.effect_id,
            row.rounds,
            row.provider,
            row.route,
            row.cleared_through,
            row.started_at,
        ],
        |r| r.get(0),
    )
    .unwrap()
}

/// Insert one raw `provider_lift_probes` `'answer'` row for `start_seq`.
pub fn plant_raw_answer(conn: &Connection, start_seq: i64, answered_at: i64) {
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
         VALUES ('answer', ?1, ?2)",
        params![start_seq, answered_at],
    )
    .unwrap();
}
