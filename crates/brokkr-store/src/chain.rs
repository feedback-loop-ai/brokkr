//! Appending several events of one run in one transaction, each caused by
//! the one before it (#464): a writer that held rows behind a peer's lock
//! takes the lock once to land them all, not once per row.

use std::collections::BTreeSet;

use brokkr_core::envelope::{EventEnvelope, EventType, EVENT_SCHEMA_VERSION};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::queue::insert_cooldowns;
use crate::{
    head_of, now_rfc3339, patiently, seat_record, summary, terminal, CooldownAppend, Cooling,
    SeatRecordError, SeatRecordVersion, Store, StoreError, ENGINE_OF_RUN,
};

/// The seat-record fence (decision 0034, ruling 6), inside the transaction
/// that would write `payload` at `seq`: a checkpoint or a successful
/// result that violates the contract is refused HERE, at the seq it would
/// have taken, before it is sealed into the chain. The journal is
/// append-only, so a nonconforming record that landed could never be
/// corrected — only discovered at export, when the run was already wanted
/// as evidence, and by then every verb that makes evidence of it (export,
/// anchor, offline verify) refuses the whole run forever. The outer error
/// is the journal's; the inner one is the fence's verdict.
pub(crate) fn fence(
    tx: &Connection,
    run_id: &str,
    event_type: EventType,
    payload: &Value,
    seq: u64,
) -> Result<Result<(), SeatRecordError>, StoreError> {
    if event_type == EventType::RunStarted {
        if seq > 1 {
            return fence_late_started(tx, run_id, payload);
        }
        return Ok(Ok(()));
    }
    let record = seat_record::record_of(event_type, payload);
    let settled = seat_record::settled_of(event_type, payload)
        .next()
        .is_some();
    if record.is_none() && !settled {
        return Ok(Ok(()));
    }
    // Judge incoming seat records against the strict intersection of
    // `runs.manifest`'s `engine` and the first `run/started` event's
    // `/manifest/engine` (falling back to `V1` when no `run/started` row
    // exists yet, matching `version_of_events`, `export_ndjson`, and
    // `ports::validate_seat_records`), read in one SQLite statement so an
    // absent or mismatched `run/started` cannot admit records at append that
    // `export_ndjson` later refuses forever (#354). A `run/started` arriving
    // at `seq > 1` still re-validates already-sealed rows in
    // `fence_late_started`.
    let (manifest_engine, started_engine): (Option<String>, Option<String>) = tx
        .prepare_cached(ENGINE_OF_RUN)?
        .query_row(params![run_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or((None, None));
    let manifest_version = SeatRecordVersion::of_manifest(manifest_engine.as_deref());
    let started_version = SeatRecordVersion::of_manifest(started_engine.as_deref());
    let marked = match settled {
        true => marked_members(tx, run_id, payload)?,
        false => BTreeSet::new(),
    };
    for version in manifest_version.intersection(started_version) {
        if let Some(Err(refusal)) =
            record.map(|record| seat_record::validate_seat_record(record, seq, version))
        {
            return Ok(Err(refusal));
        }
        if let Err(refusal) =
            seat_record::validate_settled((event_type, payload), &marked, seq, version)
        {
            return Ok(Err(refusal));
        }
    }
    Ok(Ok(()))
}

const HAS_RUN_STARTED: &str = "SELECT EXISTS(
    SELECT 1 FROM events
    WHERE run_id = ?1
      AND CASE WHEN json_valid(envelope) THEN
          CASE json_type(envelope) WHEN 'object' THEN json_extract(envelope, '$.type') END
      END = 'run/started'
)";

const ENVELOPES_OF_RUN: &str = "SELECT envelope FROM events WHERE run_id = ?1 ORDER BY seq ASC";

/// When a `run/started` event lands at `seq > 1` with no earlier `run/started`
/// in the journal, it becomes the event `export_ndjson` reads for the run's
/// seat-record contract; validate already-sealed seat records against that
/// version before admitting it.
fn fence_late_started(
    tx: &Connection,
    run_id: &str,
    payload: &Value,
) -> Result<Result<(), SeatRecordError>, StoreError> {
    let already_started: bool = tx
        .prepare_cached(HAS_RUN_STARTED)?
        .query_row(params![run_id], |r| r.get(0))?;
    if already_started {
        return Ok(Ok(()));
    }
    let started_version =
        SeatRecordVersion::of_manifest(payload.pointer("/manifest/engine").and_then(Value::as_str));
    let mut stmt = tx.prepare_cached(ENVELOPES_OF_RUN)?;
    let rows = stmt.query_map(params![run_id], |row| row.get::<_, String>(0))?;
    let mut existing = Vec::new();
    for row in rows {
        existing.push(serde_json::from_str::<EventEnvelope>(&row?)?);
    }
    Ok(seat_record::validate_incoming(
        &[],
        &existing,
        started_version,
    ))
}

/// Every checkpoint payload of one attempt of a run, read from its
/// journal: where the fence finds the engine's member markers.
const CHECKPOINTS_OF_ATTEMPT: &str = "SELECT json_extract(envelope, '$.payload') FROM events
     WHERE run_id = ?1
       AND CASE WHEN json_valid(envelope) THEN
           CASE json_type(envelope) WHEN 'object' THEN
               json_extract(envelope, '$.type') = 'effect/checkpointed'
               AND json_type(envelope, '$.payload') = 'object'
               AND CASE json_type(envelope, '$.payload.attempt_id')
                   WHEN 'text' THEN json_extract(envelope, '$.payload.attempt_id')
                   ELSE ''
               END = ?2
           END
       END = 1";

/// The members the engine's own markers settled in `payload`'s attempt,
/// read inside the fence's transaction, so the append fence judges a
/// settled member's payload by the mark export and verify read (fix round
/// 0109a1r6, W3).
fn marked_members(
    tx: &Connection,
    run_id: &str,
    payload: &Value,
) -> Result<BTreeSet<String>, StoreError> {
    let attempt = payload["attempt_id"].as_str().unwrap_or_default();
    let mut statement = tx.prepare_cached(CHECKPOINTS_OF_ATTEMPT)?;
    let rows = statement.query_map(params![run_id, attempt], |row| row.get::<_, String>(0))?;
    let mut marked = BTreeSet::new();
    for row in rows {
        let checkpointed: Value = serde_json::from_str(&row?)?;
        if let Some(member) =
            seat_record::marked_member(EventType::EffectCheckpointed, &checkpointed)
        {
            marked.insert(member.to_owned());
        }
    }
    Ok(marked)
}

/// The one insert every append seals its row with, prepared through the
/// connection's statement cache (#1156): prepared afresh, the statement
/// and every trigger it fires cost each row of a large append again.
const INSERT_EVENT: &str = "INSERT OR IGNORE INTO events (run_id, seq, event_hash, envelope)
         VALUES (?1, ?2, ?3, ?4)";

/// Seal `payload` as the run's next event after `head`, its seq and hash,
/// and insert it inside `tx`; a seq a peer already took is
/// [`StoreError::AppendConflict`], and a non-annotation after the run's
/// terminal event is [`StoreError::AfterTerminal`] (#440). Every append
/// path seals through here, so the terminal rule has one gate.
pub(crate) fn seal_and_insert(
    tx: &Connection,
    run_id: &str,
    (last_seq, previous_hash): (u64, String),
    event_type: EventType,
    payload: Value,
    causation_id: Option<String>,
    attempt_id: Option<String>,
) -> Result<EventEnvelope, StoreError> {
    terminal::refuse(tx, run_id, event_type, last_seq)?;
    let envelope = EventEnvelope {
        run_id: run_id.to_string(),
        seq: last_seq + 1,
        event_id: uuid::Uuid::new_v4().to_string(),
        event_schema_version: EVENT_SCHEMA_VERSION,
        event_type,
        payload,
        causation_id,
        correlation_id: run_id.to_string(),
        attempt_id,
        recorded_at: now_rfc3339(),
        previous_hash,
        event_hash: String::new(),
    }
    .sealed();
    let serialized = serde_json::to_string(&envelope)?;
    let mut insert = tx.prepare_cached(INSERT_EVENT)?;
    let row = params![run_id, envelope.seq as i64, envelope.event_hash, serialized];
    let inserted = insert.execute(row)?;
    if inserted == 0 {
        return Err(StoreError::AppendConflict { seq: envelope.seq });
    }
    Ok(envelope)
}

/// What one chained append wrote: the events it appended, in order, and,
/// when the seat-record fence refused one (decision 0034, ruling 6), that
/// refusal. The refused row is the one after the last appended, and
/// nothing after it was written.
#[derive(Debug)]
pub struct Chain {
    pub appended: Vec<EventEnvelope>,
    pub refused: Option<SeatRecordError>,
}

/// The rows a chained append writes, and how each becomes its event's
/// payload: only once the transaction holds the lock, so an attempt a
/// peer's lock refuses builds nothing.
pub struct Rows<'a, T> {
    pub rows: &'a [T],
    pub payload: &'a dyn Fn(&T) -> Value,
}

/// [`Store::append_chain`]'s one transaction, as a body [`patiently`] may
/// run again: every fact it writes is derived inside it, as
/// [`Store::append_next`]'s is. The rows before a refused one are
/// committed; any other error rolls back the whole chain. The writer's
/// carried account is judged over the rows that landed
/// ([`summary::judge`]).
fn chain_once<T>(
    (conn, carried): (&mut Connection, Option<&summary::Carried>),
    run_id: &str,
    event_type: EventType,
    rows: &Rows<'_, T>,
    causation_id: Option<String>,
    attempt_id: Option<String>,
) -> Result<(Chain, summary::Settled), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let found = head_of(&tx, run_id)?;
    let mut head = found.clone();
    let mut cause = causation_id;
    let mut chain = Chain {
        appended: Vec::new(),
        refused: None,
    };
    for row in rows.rows {
        let payload = (rows.payload)(row);
        if let Err(refusal) = fence(&tx, run_id, event_type, &payload, head.0 + 1)? {
            chain.refused = Some(refusal);
            break;
        }
        let event = seal_and_insert(
            &tx,
            run_id,
            head,
            event_type,
            payload,
            cause,
            attempt_id.clone(),
        )?;
        head = (event.seq, event.event_hash.clone());
        cause = Some(event.event_id.clone());
        chain.appended.push(event);
    }
    let settled = summary::judge(&tx, carried, (found.0, &found.1), &chain.appended)?;
    tx.commit()?;
    Ok((chain, settled))
}

impl Store {
    /// Append one event of `event_type` per row, in order, in one
    /// transaction: the first caused by `causation_id`, each next one by
    /// the event before it. The seat-record fence still judges every row,
    /// at the seq it would take; the rows before one it refuses land, and
    /// the refusal is returned beside them in the [`Chain`].
    pub fn append_chain<T>(
        &mut self,
        run_id: &str,
        event_type: EventType,
        rows: Rows<'_, T>,
        causation_id: Option<String>,
        attempt_id: Option<String>,
    ) -> Result<Chain, StoreError> {
        let (conn, carried) = (&mut self.conn, self.carried.as_ref());
        let (chain, settled) = patiently("append", self.patience, &self.path, || {
            chain_once(
                (conn, carried),
                run_id,
                event_type,
                &rows,
                causation_id.clone(),
                attempt_id.clone(),
            )
        })?;
        self.settle((run_id, chain.appended.len()), settled);
        Ok(chain)
    }

    /// [`Store::append_chain`], spending none of this store's patience: a
    /// peer that holds the write lock returns [`StoreError::Contended`] at
    /// once, and nothing was written. For a writer that keeps the rows and
    /// offers them again later, so a peer's lock costs it no wait (#394).
    pub fn append_chain_without_waiting<T>(
        &mut self,
        run_id: &str,
        event_type: EventType,
        rows: Rows<'_, T>,
        causation_id: Option<String>,
        attempt_id: Option<String>,
    ) -> Result<Chain, StoreError> {
        let patience = self.patience;
        self.set_patience(std::time::Duration::ZERO)?;
        let appended = self.append_chain(run_id, event_type, rows, causation_id, attempt_id);
        self.set_patience(patience)?;
        appended
    }
}

#[cfg(test)]
mod tests;

/// What [`Store::append_with_cooldowns`] wrote: the event, and the store's
/// own evidence of the rows that landed with it, so a caller derives
/// nothing from the rows it asked for (decision 0106 slice 0106b1, fix
/// round 0106b1r10, H4): a held row whose end passed before the event's
/// stamp, or an ordinary one on a queue this binary does not write, is not
/// written, and is not counted.
#[derive(Debug, Clone)]
pub struct Landed {
    pub envelope: EventEnvelope,
    /// The held rows the transaction wrote.
    pub held_rows: usize,
}

/// [`Store::append_next`]'s one transaction, as a body [`patiently`] may
/// run again.
///
/// Every fact it writes — the head it chains onto, the seq, the seal, and
/// the `event_seq` each cool-down row is keyed by — is derived INSIDE the
/// transaction, so a retry is the same call made again rather than a
/// second one: an attempt that ends busy committed nothing and the next
/// attempt reads the journal fresh. The envelope it discards was never
/// sealed into anything.
///
/// The two refusals it can return, [`StoreError::HeadMoved`] and
/// [`StoreError::AppendConflict`], leave here untouched. They are not
/// busy errors, so [`patiently`] does not look at them — which is what
/// keeps a fence a fence. The writer's carried account is judged against
/// the head found, in the same transaction ([`summary::judge`]). The
/// cool-down rows are written after the event, in the same transaction: a
/// row the table refuses rolls the event back with it. `admit` judges the
/// journal inside the same transaction, after the head's fence and before
/// anything is written, and its refusal writes nothing (fix round
/// 0106b1r14, R1).
pub(crate) fn append_once(
    store: (&mut Connection, Option<&summary::Carried>),
    event: &CooldownAppend<'_>,
    cooldowns: &[Cooling],
    admit: &dyn Fn(&Connection) -> Result<(), StoreError>,
) -> Result<(crate::Landed, summary::Settled), StoreError> {
    let (landed, (), settled) = append_once_beside(store, event, cooldowns, admit, &|_| Ok(()))?;
    Ok((landed, settled))
}

/// [`append_once`] with an additional transactional write `beside` that lands
/// in the same `Immediate` transaction as the event, or rolls the event back
/// with it on refusal (decision 0106 ruling 3, slice 0106c1).
pub(crate) fn append_once_beside<T>(
    (conn, carried): (&mut Connection, Option<&summary::Carried>),
    event: &CooldownAppend<'_>,
    cooldowns: &[Cooling],
    admit: &dyn Fn(&Connection) -> Result<(), StoreError>,
    beside: &dyn Fn(&Connection) -> Result<T, StoreError>,
) -> Result<(crate::Landed, T, summary::Settled), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (last_seq, previous_hash) = head_of(&tx, event.run_id)?;
    if let Some((expected_seq, expected_hash)) = event.fenced {
        if last_seq != expected_seq || previous_hash != expected_hash {
            // Dropping the transaction rolls it back: a fence that
            // fails writes nothing, not even the row it was building.
            return Err(StoreError::HeadMoved {
                expected_seq,
                found_seq: last_seq,
            });
        }
    }
    admit(&tx)?;
    // Dropping the transaction rolls it back: a refused record writes
    // nothing, like a fence that fails.
    let seq = last_seq + 1;
    fence(&tx, event.run_id, event.event_type, &event.payload, seq)??;
    let envelope = seal_and_insert(
        &tx,
        event.run_id,
        (last_seq, previous_hash.clone()),
        event.event_type,
        event.payload.clone(),
        event.causation_id.clone(),
        event.attempt_id.clone(),
    )?;
    let held_rows = insert_cooldowns(&tx, &envelope, cooldowns)?;
    let written = beside(&tx)?;
    let found = (last_seq, previous_hash.as_str());
    let settled = summary::judge(&tx, carried, found, std::slice::from_ref(&envelope))?;
    tx.commit()?;
    let landed = crate::Landed {
        envelope,
        held_rows,
    };
    Ok((landed, written, settled))
}
