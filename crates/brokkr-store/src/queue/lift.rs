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

use std::collections::{BTreeMap, HashMap};

use brokkr_core::envelope::EventEnvelope;
use rusqlite::{params, Connection, TransactionBehavior};
use time::OffsetDateTime;

use super::judged::{
    judge_lift_constraints, judge_schema_bound, judged_max_cooldown_seq_bound, Backend,
    BoundBackend,
};
use super::refusal::{LiftGrantRun, QueueRefusal, StartedProbeKey};
use super::storage::{cool_downs_writable, queue_stored, Stored};
use crate::{chain, patiently, CooldownAppend, Store, StoreError};

mod duplicates;
pub(super) mod grant;
mod probe;
pub(super) use duplicates::refuse_lift_duplicates;
use grant::{read_unconsumed_lifts, verify_grant_target};
use probe::decode_probes_bound;
pub(super) use probe::{apply_cutoffs, decode_probe_cutoffs};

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
    seq INTEGER PRIMARY KEY CONSTRAINT lift_seq_positive CHECK (seq >= 1),
    command_id TEXT NOT NULL CONSTRAINT lift_command_named
        CHECK (typeof(command_id) = 'text' AND length(command_id) > 0),
    run_id TEXT NOT NULL REFERENCES runs(run_id) CONSTRAINT lift_run_named
        CHECK (typeof(run_id) = 'text' AND length(run_id) > 0),
    effect_id TEXT NOT NULL CONSTRAINT lift_effect_named
        CHECK (typeof(effect_id) = 'text' AND length(effect_id) > 0),
    site TEXT NOT NULL CONSTRAINT lift_site_is_text CHECK (typeof(site) = 'text'),
    rounds INTEGER NOT NULL CONSTRAINT lift_rounds_whole
        CHECK (typeof(rounds) = 'integer' AND rounds >= 1),
    probe TEXT NOT NULL UNIQUE CONSTRAINT lift_probe_named
        CHECK (typeof(probe) = 'text' AND length(probe) > 0),
    provider TEXT NOT NULL CONSTRAINT lift_provider_named
        CHECK (typeof(provider) = 'text' AND length(provider) > 0),
    route TEXT NOT NULL CONSTRAINT lift_route_named
        CHECK (typeof(route) = 'text' AND length(route) > 0),
    until_at INTEGER NOT NULL CONSTRAINT lift_until_is_seconds
        CHECK (typeof(until_at) = 'integer'),
    operator TEXT NOT NULL CONSTRAINT lift_operator_named
        CHECK (typeof(operator) = 'text' AND length(operator) > 0),
    reason TEXT NOT NULL CONSTRAINT lift_reason_named
        CHECK (typeof(reason) = 'text' AND length(reason) > 0),
    recorded_at INTEGER NOT NULL CONSTRAINT lift_recorded_is_seconds
        CHECK (typeof(recorded_at) = 'integer'),
    UNIQUE (command_id, run_id, effect_id, site, rounds)
);
CREATE TABLE IF NOT EXISTS provider_lift_probes (
    seq INTEGER PRIMARY KEY CONSTRAINT lift_probe_seq_positive CHECK (seq >= 1),
    kind TEXT NOT NULL CONSTRAINT lift_probe_kind_named
        CHECK (typeof(kind) = 'text' AND kind IN ('start', 'answer')),
    probe TEXT CONSTRAINT lift_probe_token_named
        CHECK (probe IS NULL OR (typeof(probe) = 'text' AND length(probe) > 0)),
    lift INTEGER REFERENCES provider_lifts(seq)
        CONSTRAINT lift_probe_lift_whole
        CHECK (lift IS NULL OR (typeof(lift) = 'integer' AND lift >= 1)),
    run_id TEXT REFERENCES runs(run_id) CONSTRAINT lift_probe_run_named
        CHECK (run_id IS NULL OR (typeof(run_id) = 'text' AND length(run_id) > 0)),
    effect_id TEXT CONSTRAINT lift_probe_effect_named
        CHECK (effect_id IS NULL OR (typeof(effect_id) = 'text' AND length(effect_id) > 0)),
    site TEXT CONSTRAINT lift_probe_site_is_text
        CHECK (site IS NULL OR typeof(site) = 'text'),
    rounds INTEGER CONSTRAINT lift_probe_rounds_whole
        CHECK (rounds IS NULL OR (typeof(rounds) = 'integer' AND rounds >= 1)),
    provider TEXT CONSTRAINT lift_probe_provider_named
        CHECK (provider IS NULL OR (typeof(provider) = 'text' AND length(provider) > 0)),
    route TEXT CONSTRAINT lift_probe_route_named
        CHECK (route IS NULL OR (typeof(route) = 'text' AND length(route) > 0)),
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
    CONSTRAINT lift_probe_answer_after_start CHECK (start_seq IS NULL OR start_seq < seq),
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

/// One answered lift grant and the instant its probe answered, as a reader
/// holds it (decision 0106 ruling 3, slice 0106c3b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsweredLift {
    pub grant: LiftGrant,
    pub answered_at: OffsetDateTime,
}

/// Unconsumed and answered lift grants for one `(run_id, effect_id)`, read in
/// one snapshot (decision 0106 ruling 3, slice 0106c3a).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectLifts {
    pub unconsumed: Vec<LiftGrant>,
    pub answered: Vec<AnsweredLift>,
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

fn insert_one_grant(
    tx: &Connection,
    grant: &NewLiftGrant<'_>,
    recorded: i64,
) -> Result<LiftId, StoreError> {
    let sql = "INSERT INTO provider_lifts
            (command_id, run_id, effect_id, site, rounds, probe, provider, route,
             until_at, operator, reason, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         RETURNING seq";
    let args = params![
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
    ];
    let seq: i64 = tx.query_row(sql, args, |row| row.get(0))?;
    Ok(LiftId(seq))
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
        ids.push(insert_one_grant(tx, grant, recorded)?);
    }
    Ok(ids)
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
/// reads the judged highest-`seq` `provider_cooldowns` row (`0` when empty)
/// via [`judged_max_cooldown_seq`] as `cleared_through_seq`, validates any
/// named grant's target, and inserts the row once per `(probe, site, rounds)`
/// and once per consumed grant.
fn prepare_lift_probe(target: BoundBackend<'_>) -> Result<&Connection, StoreError> {
    let tx = target.conn();
    if !cool_downs_writable(tx)? {
        return Err(QueueRefusal::LiftUnstorable.into());
    }
    judge_schema_bound(target, Stored::V8)?;
    if target.is_journal() {
        judge_lift_constraints(tx, false)?;
    }
    Ok(tx)
}

pub(super) fn start_probe_in(
    target: BoundBackend<'_>,
    start: &ProbeStart<'_>,
    now: OffsetDateTime,
) -> Result<StartedProbe, StoreError> {
    let tx = prepare_lift_probe(target)?;
    if let Some(lift) = start.lift {
        verify_grant_target(tx, lift, start)?;
    }
    let cleared_through_seq = judged_max_cooldown_seq_bound(target)?;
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
    target: BoundBackend<'_>,
    start: ProbeStartId,
    now: OffsetDateTime,
) -> Result<ProbeAnswerId, StoreError> {
    let tx = prepare_lift_probe(target)?;
    let probes = decode_probes_bound(target)?;
    if !probes.starts.contains(&start.0) {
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

/// Meta key recording that accepted lift `(run_id, command_id)` has already
/// been satisfied (including zero-row lifts whose sites were already covered).
fn lift_handled_meta_key(run_id: &str, command_id: &str) -> String {
    let encoded = serde_json::to_string(&(run_id, command_id))
        .expect("string tuple always serializes to JSON");
    format!("lift_handled:{encoded}")
}

fn lift_command_exists(
    conn: &Connection,
    run_id: &str,
    command_id: &str,
) -> Result<bool, StoreError> {
    let check_lift =
        "SELECT EXISTS(SELECT 1 FROM provider_lifts WHERE command_id = ?1 AND run_id = ?2)";
    if conn.query_row(check_lift, params![command_id, run_id], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(true);
    }
    let meta_key = lift_handled_meta_key(run_id, command_id);
    let check_meta = "SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)";
    Ok(conn.query_row(check_meta, params![meta_key], |r| r.get::<_, bool>(0))?)
}

pub(crate) fn mark_lift_handled_conn(
    conn: &Connection,
    run_id: &str,
    command_id: &str,
) -> Result<(), StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if !cool_downs_writable(&tx)? {
        return Err(QueueRefusal::LiftUnstorable.into());
    }
    let meta_key = lift_handled_meta_key(run_id, command_id);
    tx.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, '1')",
        params![meta_key],
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn is_lift_handled_conn(
    conn: &Connection,
    run_id: &str,
    command_id: &str,
) -> Result<bool, StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
    if !cool_downs_writable(&tx)? {
        return Ok(false);
    }
    lift_command_exists(&tx, run_id, command_id)
}

/// Idempotently write `grants` in one `Immediate` transaction over
/// `&Connection` (used by [`crate::ports::CoordinationStore::grant_lifts`]):
/// because all grants for one accepted `lift` command commit atomically in one
/// transaction, any `(command_id, run_id)` that already has rows in
/// `provider_lifts` is skipped wholesale so crash or `ProjectionLag` recovery
/// never duplicates a grant or re-mints an older command for another site or
/// later round (decision 0148).
pub(crate) fn grant_lifts_conn(
    conn: &Connection,
    grants: &[NewLiftGrant<'_>],
    now: OffsetDateTime,
) -> Result<Vec<LiftId>, StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if !cool_downs_writable(&tx)? {
        return Err(QueueRefusal::LiftUnstorable.into());
    }
    let recorded = now.unix_timestamp();
    let mut prior: std::collections::BTreeMap<(&str, &str), bool> =
        std::collections::BTreeMap::new();
    let mut ids = Vec::with_capacity(grants.len());
    for grant in grants {
        let key = (grant.command_id, grant.run_id);
        let already = match prior.get(&key) {
            Some(&seen) => seen,
            None => {
                let exists = lift_command_exists(&tx, grant.run_id, grant.command_id)?;
                prior.insert(key, exists);
                exists
            }
        };
        if !already {
            ids.push(insert_one_grant(&tx, grant, recorded)?);
        }
    }
    tx.commit()?;
    Ok(ids)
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
        let (conn, carried) = (&mut self.conn, self.carried.get_mut().as_ref());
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
            let started = start_probe_in(BoundBackend::journal(&tx, Backend::JOURNAL), start, now)?;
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
            let answer = answer_probe_in(BoundBackend::journal(&tx, Backend::JOURNAL), start, now)?;
            tx.commit()?;
            Ok(answer)
        })
    }

    /// The lift grants for `(run_id, effect_id)` that no probe `'start'` has
    /// consumed, in `seq` order (decision 0106 ruling 3, slice 0106c1). A
    /// queue older than version 8 holds none and errors on nothing; an
    /// unknown version refuses by name; any unreadable lift or probe row
    /// refuses by name with its `seq`.
    #[cfg(test)]
    pub(crate) fn unconsumed_lifts(
        &self,
        run_id: &str,
        effect_id: &str,
    ) -> Result<Vec<LiftGrant>, StoreError> {
        Ok(self.effect_lifts(run_id, effect_id)?.unconsumed)
    }

    /// The unconsumed and answered lift grants for `(run_id, effect_id)` in
    /// `seq` order, read from one snapshot (decision 0106 ruling 3, slice
    /// 0106c3a). A queue older than version 8 holds none and errors on
    /// nothing; an unknown version refuses by name; any unreadable lift or
    /// probe row refuses by name with its `seq`.
    pub fn effect_lifts(&self, run_id: &str, effect_id: &str) -> Result<EffectLifts, StoreError> {
        patiently("effect_lifts", self.patience, &self.path, || {
            self.read_snapshot(|| {
                effect_lifts_bound(
                    BoundBackend::journal(&self.conn, Backend::JOURNAL),
                    run_id,
                    effect_id,
                )
            })
        })
    }

    /// The highest `seq` of `provider_lifts`, `0` where none stands or the
    /// queue holds no version 8 lift table: an unjudged watermark sampled
    /// beside [`Store::high_water`] so a waiting engine runs the judged
    /// [`Store::effect_lifts`] read only when a grant or event may have
    /// landed (decision 0106 ruling 3, slice 0106c3a). The sample decides only
    /// whether to read and relies on no row.
    pub fn lift_high_water(&self) -> Result<i64, StoreError> {
        patiently("lift_high_water", self.patience, &self.path, || {
            lift_high_water_conn(&self.conn)
        })
    }
}

fn answered_grants(
    grants: Option<&BTreeMap<LiftId, LiftGrant>>,
    answered: &HashMap<LiftId, OffsetDateTime>,
    run_id: &str,
    effect_id: &str,
) -> Vec<AnsweredLift> {
    let Some(grants) = grants else {
        return Vec::new();
    };
    grants
        .values()
        .filter_map(|grant| {
            let answered_at = *answered.get(&grant.id)?;
            (grant.run_id == run_id && grant.effect_id == effect_id).then(|| AnsweredLift {
                grant: grant.clone(),
                answered_at,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;

/// Read unconsumed and answered cooldown-lift grants for `(run_id, effect_id)`
/// across either a monolithic journal or a split coordination store.
fn effect_lifts_bound(
    target: BoundBackend<'_>,
    run_id: &str,
    effect_id: &str,
) -> Result<EffectLifts, StoreError> {
    match queue_stored(target.conn())? {
        Some(stored @ (Stored::V8 | Stored::V9)) => {
            judge_schema_bound(target, stored)?;
            judge_lift_constraints(target.conn(), !target.is_journal())?;
            let probes = decode_probes_bound(target)?;
            let answered = answered_grants(
                probes.grants.as_ref(),
                &probes.answered_lifts,
                run_id,
                effect_id,
            );
            let unconsumed = read_unconsumed_lifts(
                target.conn(),
                run_id,
                effect_id,
                &probes.consumed_lifts,
                probes.grants,
            )?;
            Ok(EffectLifts {
                unconsumed,
                answered,
            })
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
        | None => Ok(EffectLifts::default()),
    }
}

pub(crate) fn effect_lifts_journal(
    conn: &Connection,
    run_id: &str,
    effect_id: &str,
) -> Result<EffectLifts, StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Deferred)?;
    let result = effect_lifts_bound(
        BoundBackend::journal(&tx, Backend::JOURNAL),
        run_id,
        effect_id,
    );
    tx.commit()?;
    result
}

pub(crate) fn effect_lifts_coordination(
    store: &crate::ports::SqliteCoordinationStore,
    run_id: &str,
    effect_id: &str,
) -> Result<EffectLifts, StoreError> {
    let conn = store.conn();
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Deferred)?;
    let result = effect_lifts_bound(BoundBackend::coordination_tx(&tx), run_id, effect_id);
    tx.commit()?;
    result
}

/// Read the highest `seq` of `provider_lifts` over a raw SQLite connection.
pub(crate) fn lift_high_water_conn(conn: &Connection) -> Result<i64, StoreError> {
    match queue_stored(conn)? {
        Some(Stored::V8 | Stored::V9) => {
            let query = "SELECT COALESCE(MAX(seq), 0) FROM provider_lifts";
            Ok(conn.query_row(query, [], |row| row.get(0))?)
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
        | None => Ok(0),
    }
}
