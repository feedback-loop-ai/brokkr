//! Provider cool-down lifts and probe records in the queue (decision 0106
//! ruling 3, slice 0106c1): two append-only tables beside
//! `provider_cooldowns`, added in queue storage version 8.
//!
//! `provider_lifts` records each authorized lift grant — one row per
//! authorized `(run, effect, site, round, probe)` under one operator command,
//! naming the provider, route, wait end, operator and reason.
//! `provider_lift_probes` records every probe's start — carrying
//! `cleared_through_seq`, the latest `provider_cooldowns.seq` read in the
//! start's own `Immediate` transaction, and an optional `lift` grant key when
//! the probe consumes a lift — and its answer, naming that start row and
//! `answered_at`. Both tables' instants are Unix seconds (UTC), never text,
//! for the reason version 4's are.

use brokkr_core::envelope::EventEnvelope;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use time::OffsetDateTime;

use super::refusal::{LiftGrantRun, LiftGrantTarget, QueueRefusal, StartedProbeKey};
use super::storage::{cool_downs_writable, queue_stored, Stored};
use crate::{chain, patiently, CooldownAppend, Store, StoreError};

mod duplicates;
pub(super) use duplicates::refuse_lift_duplicates;

/// Version 8's grant table, by name.
pub(super) const LIFT_TABLE: &str = "provider_lifts";

/// Version 8's probe start/answer table, by name.
pub(super) const LIFT_PROBE_TABLE: &str = "provider_lift_probes";

/// Version 8's unique partial index holding one start per
/// `(probe, site, rounds)`.
pub(super) const LIFT_START_INDEX: &str = "provider_lift_probes_start_once";

/// Version 8's unique partial index holding one start per consumed grant.
pub(super) const LIFT_CONSUMED_INDEX: &str = "provider_lift_probes_lift_once";

/// Version 8's unique partial index holding one answer per start row.
pub(super) const LIFT_ANSWER_INDEX: &str = "provider_lift_probes_answer_once";

/// Version 8's additions (decision 0106 ruling 3, slice 0106c1): append-only
/// `provider_lifts` grant rows and `provider_lift_probes` start and answer
/// rows beside `provider_cooldowns`.
///
/// A grant row authorizes one `(run, effect, site, round, probe)` under its
/// command id, with a unique probe token and a unique `(command_id, run_id,
/// effect_id, site, rounds)` key so one command names a round once. A probe
/// row is either a `'start'` — carrying its probe token, optional consumed
/// `lift` grant, run, effect, site, round, provider, route, the
/// `cleared_through_seq` snapshot taken in its own `Immediate` transaction,
/// and `started_at` — or an `'answer'` naming its `start_seq` and
/// `answered_at`. CHECK constraints tie every column to its kind so an answer
/// carries no snapshot and a start carries no `start_seq`. Three unique
/// partial indexes hold one start per `(probe, site, rounds)`, one consumption
/// per grant, and one answer per start. Both tables are append-only: UPDATE
/// and DELETE raise.
pub(super) const MIGRATION_QUEUE_V8: &str = r#"
CREATE TABLE IF NOT EXISTS provider_lifts (
    seq INTEGER PRIMARY KEY,
    command_id TEXT NOT NULL CONSTRAINT lift_command_named CHECK (length(command_id) > 0),
    run_id TEXT NOT NULL REFERENCES runs(run_id),
    effect_id TEXT NOT NULL CONSTRAINT lift_effect_named CHECK (length(effect_id) > 0),
    site TEXT NOT NULL,
    rounds INTEGER NOT NULL CONSTRAINT lift_rounds_whole
        CHECK (typeof(rounds) = 'integer' AND rounds >= 1),
    probe TEXT NOT NULL UNIQUE CONSTRAINT lift_probe_named CHECK (length(probe) > 0),
    provider TEXT NOT NULL CONSTRAINT lift_provider_named CHECK (length(provider) > 0),
    route TEXT NOT NULL CONSTRAINT lift_route_named CHECK (length(route) > 0),
    until_at INTEGER NOT NULL CONSTRAINT lift_until_is_seconds
        CHECK (typeof(until_at) = 'integer'),
    operator TEXT NOT NULL CONSTRAINT lift_operator_named CHECK (length(operator) > 0),
    reason TEXT NOT NULL CONSTRAINT lift_reason_named CHECK (length(reason) > 0),
    recorded_at INTEGER NOT NULL CONSTRAINT lift_recorded_is_seconds
        CHECK (typeof(recorded_at) = 'integer'),
    UNIQUE (command_id, run_id, effect_id, site, rounds)
);
CREATE TABLE IF NOT EXISTS provider_lift_probes (
    seq INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CONSTRAINT lift_probe_kind_named
        CHECK (kind IN ('start', 'answer')),
    probe TEXT CONSTRAINT lift_probe_token_named
        CHECK (probe IS NULL OR length(probe) > 0),
    lift INTEGER REFERENCES provider_lifts(seq)
        CONSTRAINT lift_probe_lift_whole
        CHECK (lift IS NULL OR (typeof(lift) = 'integer' AND lift >= 1)),
    run_id TEXT REFERENCES runs(run_id),
    effect_id TEXT CONSTRAINT lift_probe_effect_named
        CHECK (effect_id IS NULL OR length(effect_id) > 0),
    site TEXT,
    rounds INTEGER CONSTRAINT lift_probe_rounds_whole
        CHECK (rounds IS NULL OR (typeof(rounds) = 'integer' AND rounds >= 1)),
    provider TEXT CONSTRAINT lift_probe_provider_named
        CHECK (provider IS NULL OR length(provider) > 0),
    route TEXT CONSTRAINT lift_probe_route_named
        CHECK (route IS NULL OR length(route) > 0),
    cleared_through_seq INTEGER CONSTRAINT lift_probe_cleared_whole
        CHECK (cleared_through_seq IS NULL
            OR (typeof(cleared_through_seq) = 'integer' AND cleared_through_seq >= 0)),
    started_at INTEGER CONSTRAINT lift_probe_started_is_seconds
        CHECK (started_at IS NULL OR typeof(started_at) = 'integer'),
    start_seq INTEGER REFERENCES provider_lift_probes(seq)
        CONSTRAINT lift_probe_start_seq_whole
        CHECK (start_seq IS NULL OR (typeof(start_seq) = 'integer' AND start_seq >= 1)),
    answered_at INTEGER CONSTRAINT lift_probe_answered_is_seconds
        CHECK (answered_at IS NULL OR typeof(answered_at) = 'integer'),
    CONSTRAINT lift_probe_columns_match_kind CHECK (
        (kind = 'start'
            AND probe IS NOT NULL
            AND run_id IS NOT NULL
            AND effect_id IS NOT NULL
            AND site IS NOT NULL
            AND rounds IS NOT NULL
            AND provider IS NOT NULL
            AND route IS NOT NULL
            AND cleared_through_seq IS NOT NULL
            AND started_at IS NOT NULL
            AND start_seq IS NULL
            AND answered_at IS NULL)
        OR (kind = 'answer'
            AND probe IS NULL
            AND lift IS NULL
            AND run_id IS NULL
            AND effect_id IS NULL
            AND site IS NULL
            AND rounds IS NULL
            AND provider IS NULL
            AND route IS NULL
            AND cleared_through_seq IS NULL
            AND started_at IS NULL
            AND start_seq IS NOT NULL
            AND answered_at IS NOT NULL)
    )
);
CREATE UNIQUE INDEX IF NOT EXISTS provider_lift_probes_start_once
    ON provider_lift_probes (probe, site, rounds) WHERE kind = 'start';
CREATE UNIQUE INDEX IF NOT EXISTS provider_lift_probes_lift_once
    ON provider_lift_probes (lift) WHERE lift IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS provider_lift_probes_answer_once
    ON provider_lift_probes (start_seq) WHERE kind = 'answer';
CREATE TRIGGER IF NOT EXISTS provider_lifts_append_only_update
    BEFORE UPDATE ON provider_lifts
    BEGIN SELECT RAISE(ABORT, 'provider lifts are append-only'); END;
CREATE TRIGGER IF NOT EXISTS provider_lifts_append_only_delete
    BEFORE DELETE ON provider_lifts
    BEGIN SELECT RAISE(ABORT, 'provider lifts are append-only'); END;
CREATE TRIGGER IF NOT EXISTS provider_lift_probes_append_only_update
    BEFORE UPDATE ON provider_lift_probes
    BEGIN SELECT RAISE(ABORT, 'provider lift probes are append-only'); END;
CREATE TRIGGER IF NOT EXISTS provider_lift_probes_append_only_delete
    BEFORE DELETE ON provider_lift_probes
    BEGIN SELECT RAISE(ABORT, 'provider lift probes are append-only'); END;
"#;

/// A written `provider_lifts` grant row, by its `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LiftId(pub i64);

/// A written `provider_lift_probes` `'start'` row, by its `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProbeStartId(pub i64);

/// A written `provider_lift_probes` `'answer'` row, by its `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProbeAnswerId(pub i64);

/// One lift grant to write into `provider_lifts`: one authorized
/// `(run, effect, site, round, probe)` under one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLiftGrant<'a> {
    pub command_id: &'a str,
    pub run_id: &'a str,
    pub effect_id: &'a str,
    /// The invocation-site tag, `''` for a single seat.
    pub site: &'a str,
    pub rounds: u64,
    /// The unique token this grant authorizes for one probe.
    pub probe: &'a str,
    pub provider: &'a str,
    pub route: &'a str,
    pub until_at: OffsetDateTime,
    pub operator: &'a str,
    pub reason: &'a str,
}

/// One `provider_lifts` grant row as a reader holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftGrant {
    pub id: LiftId,
    pub command_id: String,
    pub run_id: String,
    pub effect_id: String,
    pub site: String,
    pub rounds: u64,
    pub probe: String,
    pub provider: String,
    pub route: String,
    pub until_at: OffsetDateTime,
    pub operator: String,
    pub reason: String,
    pub recorded_at: OffsetDateTime,
}

/// One probe's start to write into `provider_lift_probes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStart<'a> {
    /// The grant's token for a lifted probe, or the probe's own attempt id.
    pub probe: &'a str,
    /// The lift grant this probe consumes, if any.
    pub lift: Option<LiftId>,
    pub run_id: &'a str,
    pub effect_id: &'a str,
    /// The invocation-site tag, `''` for a single seat.
    pub site: &'a str,
    pub rounds: u64,
    pub provider: &'a str,
    pub route: &'a str,
}

/// What starting a probe wrote: its row id and the `provider_cooldowns.seq`
/// snapshot it took inside its `Immediate` transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartedProbe {
    pub id: ProbeStartId,
    pub cleared_through_seq: i64,
}

fn integer_time(raw: rusqlite::types::Value) -> Option<OffsetDateTime> {
    match raw {
        rusqlite::types::Value::Integer(seconds) => {
            OffsetDateTime::from_unix_timestamp(seconds).ok()
        }
        _ => None,
    }
}

fn lift_time(raw: rusqlite::types::Value, seq: i64) -> Result<OffsetDateTime, StoreError> {
    integer_time(raw).ok_or_else(|| QueueRefusal::LiftTime { seq }.into())
}

fn probe_time(raw: rusqlite::types::Value, seq: i64) -> Result<OffsetDateTime, StoreError> {
    integer_time(raw).ok_or_else(|| QueueRefusal::LiftProbeTime { seq }.into())
}

/// The in-force cool-down query with a per-route clearing CTE (decision 0106
/// ruling 3, slice 0106c1): computes `MAX(cleared_through_seq)` once per
/// answered `(provider, route)` and attaches it to every unexpired candidate
/// row so the caller decodes every row before clearing drops it.
pub(super) fn cleared_in_force_sql(rows: &str) -> String {
    format!(
        "WITH cleared AS (
             SELECT s.provider AS cleared_provider,
                    s.route AS cleared_route,
                    MAX(s.cleared_through_seq) AS cutoff
             FROM provider_lift_probes AS a
             JOIN provider_lift_probes AS s ON s.seq = a.start_seq
             WHERE a.kind = 'answer'
               AND s.kind = 'start'
             GROUP BY s.provider, s.route
         )
         SELECT {rows}, cl.cutoff
         FROM provider_cooldowns AS c
         LEFT JOIN cleared AS cl
           ON cl.cleared_provider = c.provider AND cl.cleared_route = c.route
         WHERE c.until_at > ?1
         ORDER BY c.seq"
    )
}

/// Whether `cutoff` from [`cleared_in_force_sql`] covers cool-down `seq`.
pub(super) fn cleared_by(seq: i64, cutoff: &rusqlite::types::Value) -> bool {
    match cutoff {
        rusqlite::types::Value::Null => false,
        rusqlite::types::Value::Integer(limit) => seq <= *limit,
        // SQLite sorts non-integer values above integers; treat them as
        // clearing here so `verify_probes` (in the same snapshot) is the
        // single authority that refuses them.
        _ => true,
    }
}

fn probe_snapshot(
    raw: rusqlite::types::Value,
    max_cooldown_seq: i64,
    seq: i64,
) -> Result<(), StoreError> {
    match raw {
        rusqlite::types::Value::Integer(n) if (0..=max_cooldown_seq).contains(&n) => Ok(()),
        _ => Err(QueueRefusal::LiftProbeSnapshot { seq }.into()),
    }
}

/// Verify that every row in `provider_lift_probes` carries a known `kind`
/// (`'start'` or `'answer'`), a readable stored instant, and — for a `'start'`
/// row — an integer `cleared_through_seq` between `0` and the highest
/// `provider_cooldowns.seq` the queue has issued. `provider_cooldowns` is
/// append-only (`provider_cooldowns_append_only_delete` aborts DELETE and
/// `seq` is `INTEGER PRIMARY KEY` without `AUTOINCREMENT`), so
/// `COALESCE(MAX(seq), 0)` is that exact bound. A row the store did not write
/// refuses the read by its `seq`, so a clearing or consumption is never
/// inferred from one that does not read.
struct RawProbe {
    seq: i64,
    kind: String,
    started_at: rusqlite::types::Value,
    answered_at: rusqlite::types::Value,
    cleared_through_seq: rusqlite::types::Value,
    max_cooldown_seq: i64,
}

impl RawProbe {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawProbe> {
        Ok(RawProbe {
            seq: row.get(0)?,
            kind: row.get(1)?,
            started_at: row.get(2)?,
            answered_at: row.get(3)?,
            cleared_through_seq: row.get(4)?,
            max_cooldown_seq: row.get(5)?,
        })
    }

    fn verify(self) -> Result<(), StoreError> {
        match self.kind.as_str() {
            "start" => {
                probe_time(self.started_at, self.seq)?;
                probe_snapshot(self.cleared_through_seq, self.max_cooldown_seq, self.seq)
            }
            "answer" => probe_time(self.answered_at, self.seq).map(|_| ()),
            _ => Err(QueueRefusal::LiftProbeKind { seq: self.seq }.into()),
        }
    }
}

pub(super) fn verify_probes(conn: &Connection) -> Result<(), StoreError> {
    let mut statement = conn.prepare(
        "SELECT seq, kind, started_at, answered_at, cleared_through_seq,
                (SELECT COALESCE(MAX(seq), 0) FROM provider_cooldowns)
         FROM provider_lift_probes
         ORDER BY seq",
    )?;
    let raw = statement.query_map([], RawProbe::read)?;
    for row in raw {
        row?.verify()?;
    }
    Ok(())
}

fn insert_grants(
    tx: &Connection,
    grants: &[NewLiftGrant<'_>],
    now: OffsetDateTime,
) -> Result<Vec<LiftId>, StoreError> {
    if !cool_downs_writable(tx)? {
        return Err(QueueRefusal::LiftUnstorable.into());
    }
    let recorded = now.unix_timestamp();
    let mut ids = Vec::with_capacity(grants.len());
    for grant in grants {
        let seq: i64 = tx.query_row(
            "INSERT INTO provider_lifts
                (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                 until_at, operator, reason, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             RETURNING seq",
            params![
                grant.command_id,
                grant.run_id,
                grant.effect_id,
                grant.site,
                grant.rounds as i64,
                grant.probe,
                grant.provider,
                grant.route,
                grant.until_at.unix_timestamp(),
                grant.operator,
                grant.reason,
                recorded,
            ],
            |row| row.get(0),
        )?;
        ids.push(LiftId(seq));
    }
    Ok(ids)
}

const GRANT_COLUMNS: &str = "seq, command_id, run_id, effect_id, site, rounds, probe,
    provider, route, until_at, operator, reason, recorded_at";

fn verify_grant_target(
    tx: &Connection,
    lift: LiftId,
    start: &ProbeStart<'_>,
) -> Result<(), StoreError> {
    let sql = format!("SELECT {GRANT_COLUMNS} FROM provider_lifts WHERE seq = ?1");
    let raw = tx.query_row(&sql, [lift.0], RawGrant::read).optional()?;
    let grant = raw.map(RawGrant::typed).transpose()?;
    let matches = grant.as_ref().is_some_and(|grant| {
        (
            grant.run_id.as_str(),
            grant.effect_id.as_str(),
            grant.site.as_str(),
            grant.rounds,
            grant.probe.as_str(),
            grant.provider.as_str(),
            grant.route.as_str(),
        ) == (
            start.run_id,
            start.effect_id,
            start.site,
            start.rounds,
            start.probe,
            start.provider,
            start.route,
        )
    });
    if !matches {
        return Err(QueueRefusal::LiftGrantMismatch(Box::new(LiftGrantTarget {
            lift: lift.0,
            run_id: start.run_id.to_string(),
            effect_id: start.effect_id.to_string(),
            site: start.site.to_string(),
            rounds: start.rounds,
        }))
        .into());
    }
    Ok(())
}

fn unique_message(err: &rusqlite::Error) -> Option<&str> {
    match err {
        rusqlite::Error::SqliteFailure(failure, Some(message))
            if failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            Some(message.as_str())
        }
        _ => None,
    }
}

fn start_conflict(err: rusqlite::Error, start: &ProbeStart<'_>) -> StoreError {
    let Some(message) = unique_message(&err) else {
        return StoreError::Sqlite(err);
    };
    if let Some(lift) = start.lift {
        if message == "UNIQUE constraint failed: provider_lift_probes.lift" {
            return QueueRefusal::LiftAlreadyConsumed { lift: lift.0 }.into();
        }
    }
    if message
        == "UNIQUE constraint failed: provider_lift_probes.probe, provider_lift_probes.site, provider_lift_probes.rounds"
    {
        return QueueRefusal::ProbeAlreadyStarted(Box::new(StartedProbeKey {
            probe: start.probe.to_string(),
            site: start.site.to_string(),
            rounds: start.rounds,
        }))
        .into();
    }
    StoreError::Sqlite(err)
}

fn answer_conflict(err: rusqlite::Error, start: ProbeStartId) -> StoreError {
    if unique_message(&err) == Some("UNIQUE constraint failed: provider_lift_probes.start_seq") {
        QueueRefusal::ProbeAlreadyAnswered { start_seq: start.0 }.into()
    } else {
        StoreError::Sqlite(err)
    }
}

/// Record one probe's `'start'` row inside an open `Immediate` transaction:
/// reads `COALESCE(MAX(seq), 0)` from `provider_cooldowns` as
/// `cleared_through_seq`, validates any named grant's target, and inserts the
/// row once per `(probe, site, rounds)` and once per consumed grant.
pub(super) fn start_probe_in(
    tx: &Connection,
    start: &ProbeStart<'_>,
    now: OffsetDateTime,
) -> Result<StartedProbe, StoreError> {
    if !cool_downs_writable(tx)? {
        return Err(QueueRefusal::LiftUnstorable.into());
    }
    if let Some(lift) = start.lift {
        verify_grant_target(tx, lift, start)?;
    }
    let cleared_through_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM provider_cooldowns",
        [],
        |row| row.get(0),
    )?;
    let seq: i64 = tx
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             RETURNING seq",
            params![
                start.probe,
                start.lift.map(|id| id.0),
                start.run_id,
                start.effect_id,
                start.site,
                start.rounds as i64,
                start.provider,
                start.route,
                cleared_through_seq,
                now.unix_timestamp(),
            ],
            |row| row.get(0),
        )
        .map_err(|err| start_conflict(err, start))?;
    Ok(StartedProbe {
        id: ProbeStartId(seq),
        cleared_through_seq,
    })
}

/// Record one probe's `'answer'` row inside an open `Immediate` transaction:
/// refuses if `start` does not name an existing `'start'` row or if that
/// start was already answered.
pub(super) fn answer_probe_in(
    tx: &Connection,
    start: ProbeStartId,
    now: OffsetDateTime,
) -> Result<ProbeAnswerId, StoreError> {
    if !cool_downs_writable(tx)? {
        return Err(QueueRefusal::LiftUnstorable.into());
    }
    let kind: Option<String> = tx
        .query_row(
            "SELECT kind FROM provider_lift_probes WHERE seq = ?1",
            [start.0],
            |row| row.get(0),
        )
        .optional()?;
    if kind.as_deref() != Some("start") {
        return Err(QueueRefusal::ProbeNotAStart { seq: start.0 }.into());
    }
    let seq: i64 = tx
        .query_row(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)
             RETURNING seq",
            params![start.0, now.unix_timestamp()],
            |row| row.get(0),
        )
        .map_err(|err| answer_conflict(err, start))?;
    Ok(ProbeAnswerId(seq))
}

struct RawGrant {
    seq: i64,
    command_id: String,
    run_id: String,
    effect_id: String,
    site: String,
    rounds: i64,
    probe: String,
    provider: String,
    route: String,
    until_at: rusqlite::types::Value,
    operator: String,
    reason: String,
    recorded_at: rusqlite::types::Value,
}

impl RawGrant {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawGrant> {
        Ok(RawGrant {
            seq: row.get(0)?,
            command_id: row.get(1)?,
            run_id: row.get(2)?,
            effect_id: row.get(3)?,
            site: row.get(4)?,
            rounds: row.get(5)?,
            probe: row.get(6)?,
            provider: row.get(7)?,
            route: row.get(8)?,
            until_at: row.get(9)?,
            operator: row.get(10)?,
            reason: row.get(11)?,
            recorded_at: row.get(12)?,
        })
    }

    fn typed(self) -> Result<LiftGrant, StoreError> {
        Ok(LiftGrant {
            id: LiftId(self.seq),
            command_id: self.command_id,
            run_id: self.run_id,
            effect_id: self.effect_id,
            site: self.site,
            rounds: self.rounds as u64,
            probe: self.probe,
            provider: self.provider,
            route: self.route,
            until_at: lift_time(self.until_at, self.seq)?,
            operator: self.operator,
            reason: self.reason,
            recorded_at: lift_time(self.recorded_at, self.seq)?,
        })
    }
}

fn read_unconsumed_lifts(
    conn: &Connection,
    run_id: &str,
    effect_id: &str,
) -> Result<Vec<LiftGrant>, StoreError> {
    let sql = format!(
        "SELECT {GRANT_COLUMNS}
         FROM provider_lifts
         WHERE run_id = ?1
           AND effect_id = ?2
           AND NOT EXISTS (
               SELECT 1 FROM provider_lift_probes AS p
               WHERE p.kind = 'start' AND p.lift = provider_lifts.seq
           )
         ORDER BY seq"
    );
    let mut statement = conn.prepare(&sql)?;
    let raw = statement.query_map(params![run_id, effect_id], RawGrant::read)?;
    let rows = raw.collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(RawGrant::typed).collect()
}

impl Store {
    /// Append `event` and `grants` atomically in one `Immediate` transaction
    /// (decision 0106 ruling 3, slice 0106c1): `event.fenced` is required,
    /// every grant must name `event.run_id`, a moved fence writes nothing, and
    /// a refused grant rolls the event back with it.
    pub fn append_with_lifts(
        &mut self,
        event: CooldownAppend<'_>,
        grants: &[NewLiftGrant<'_>],
        now: OffsetDateTime,
    ) -> Result<(EventEnvelope, Vec<LiftId>), StoreError> {
        if event.fenced.is_none() {
            return Err(QueueRefusal::LiftAppendUnfenced {
                run_id: event.run_id.to_string(),
            }
            .into());
        }
        if let Some(other) = grants.iter().find(|grant| grant.run_id != event.run_id) {
            return Err(QueueRefusal::LiftGrantRunMismatch(Box::new(LiftGrantRun {
                event_run: event.run_id.to_string(),
                grant_run: other.run_id.to_string(),
            }))
            .into());
        }
        let (conn, carried) = (&mut self.conn, self.carried.as_ref());
        let (landed, ids, settled) =
            patiently("append_with_lifts", self.patience, &self.path, || {
                chain::append_once_beside((conn, carried), &event, &[], &|_| Ok(()), &|tx| {
                    insert_grants(tx, grants, now)
                })
            })?;
        self.settle((event.run_id, 1), settled);
        Ok((landed.envelope, ids))
    }

    /// Write `grants` in one `Immediate` transaction with no run event, for a
    /// provider-wide lift (decision 0106 ruling 3, slice 0106c1).
    pub fn grant_lifts(
        &mut self,
        grants: &[NewLiftGrant<'_>],
        now: OffsetDateTime,
    ) -> Result<Vec<LiftId>, StoreError> {
        patiently("grant_lifts", self.patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let ids = insert_grants(&tx, grants, now)?;
            tx.commit()?;
            Ok(ids)
        })
    }

    /// Record one probe's `'start'` row in one `Immediate` transaction
    /// (decision 0106 ruling 3, slice 0106c1).
    pub fn start_probe(
        &mut self,
        start: &ProbeStart<'_>,
        now: OffsetDateTime,
    ) -> Result<StartedProbe, StoreError> {
        patiently("start_probe", self.patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let started = start_probe_in(&tx, start, now)?;
            tx.commit()?;
            Ok(started)
        })
    }

    /// Record one probe's `'answer'` row in one `Immediate` transaction
    /// (decision 0106 ruling 3, slice 0106c1).
    pub fn answer_probe(
        &mut self,
        start: ProbeStartId,
        now: OffsetDateTime,
    ) -> Result<ProbeAnswerId, StoreError> {
        patiently("answer_probe", self.patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let answer = answer_probe_in(&tx, start, now)?;
            tx.commit()?;
            Ok(answer)
        })
    }

    /// The lift grants for `(run_id, effect_id)` that no probe `'start'` has
    /// consumed, in `seq` order (decision 0106 ruling 3, slice 0106c1). A
    /// queue older than version 8 holds none and errors on nothing; an
    /// unknown version refuses by name; any unreadable lift or probe row
    /// refuses by name with its `seq`.
    pub fn unconsumed_lifts(
        &self,
        run_id: &str,
        effect_id: &str,
    ) -> Result<Vec<LiftGrant>, StoreError> {
        patiently("unconsumed_lifts", self.patience, &self.path, || {
            self.read_snapshot(|| match queue_stored(&self.conn)? {
                Some(Stored::V8) => {
                    verify_probes(&self.conn)?;
                    read_unconsumed_lifts(&self.conn, run_id, effect_id)
                }
                Some(
                    Stored::V1
                    | Stored::V2
                    | Stored::V3
                    | Stored::V4
                    | Stored::V5
                    | Stored::V6
                    | Stored::V7,
                )
                | None => Ok(Vec::new()),
            })
        })
    }
}

#[cfg(test)]
mod tests;
