//! Bounded head-tip verification and append-batch validation shared across
//! SQLite, PostgreSQL, and in-memory [`super::EventLog`] implementations
//! (decision 0071 ruling 5; `#1515`).

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{ChainError, EventEnvelope, EventType, EVENT_SCHEMA_VERSION};
use brokkr_core::fold::{lawful_after_terminal, terminal_event, Status};
use serde_json::Value;

use crate::{seat_record, SeatRecordVersion, StoreError};

use super::{
    validate_started_manifests, verify_chain_checked, ClearAppend, CooldownLockCheck,
    CoordinationStore, EventLog, OffsetDateTime, PendingEvents,
};

/// Shared implementation for the coordination adapters. Refuse lost
/// proofs before a forwarding adapter can run local code. Leave callback
/// checks to the locking backend, and prepare inside its transaction.
#[doc(hidden)]
pub fn append_under_fence(
    coordination: &(impl CoordinationStore + ?Sized),
    log: &dyn EventLog,
    (run_id, routes, now): (&str, &[(&str, &str)], OffsetDateTime),
    load_pending: PendingEvents<'_>,
    check_lock: CooldownLockCheck<'_>,
    append: ClearAppend<'_>,
) -> Result<EventEnvelope, StoreError> {
    if matches!(check_lock, CooldownLockCheck::Lost) {
        return Err(super::LockProofLost.into());
    }
    // The fence has only two participants. Use the log owner for the
    // absent projection port and check before acquiring route epochs.
    let owner = log.store_identity();
    super::check_port_topology(owner, owner, coordination.store_identity())?;
    coordination.append_clear_fenced_checked(
        run_id,
        routes,
        now,
        load_pending,
        check_lock,
        &mut || {
            log.prepare_route_fence(run_id, routes)?;
            append().inspect_err(|_| {
                AppendState::of(log, run_id).invalidate_shared(run_id);
            })
        },
    )
}

/// A shared append can still roll back until the route fence closes.
/// Its page row must wait and projection failure must abort the write.
pub(super) enum AppendState<'a> {
    Committed,
    Shared(&'a dyn EventLog),
}

impl<'a> AppendState<'a> {
    pub(super) fn of(log: &'a dyn EventLog, run_id: &str) -> Self {
        if log.in_shared_fence_tx(run_id) {
            Self::Shared(log)
        } else {
            Self::Committed
        }
    }

    fn invalidate_shared(&self, run_id: &str) -> bool {
        match self {
            Self::Shared(log) => {
                log.poison_shared_fence(run_id);
                true
            }
            Self::Committed => false,
        }
    }

    /// Resolve projection failure before returning to the fenced callback.
    /// A shared write is provisional. Even a caller that catches this error
    /// must leave the transaction unable to commit. Only durable events can
    /// repair a divergent projection by replaying the verified stream.
    pub(super) fn finish_projection(
        &self,
        head: &EventEnvelope,
        result: Result<(), StoreError>,
        replay: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let Err(source) = result else {
            return Ok(());
        };
        if self.invalidate_shared(&head.run_id) {
            return Err(StoreError::FencedAppendRolledBack {
                run_id: head.run_id.clone(),
                source: Box::new(source),
            });
        }
        match source {
            StoreError::DivergentEventLog { .. } => replay(),
            other => Err(other),
        }
        .map_err(|source| StoreError::projection_lag(head, source))
    }
}

/// A stored event row `(sql_seq, sql_hash, envelope)` passed to
/// [`verify_stored_head`].
#[doc(hidden)]
pub struct StoredHeadRow<'a> {
    pub sql_seq: i64,
    pub sql_hash: &'a str,
    pub envelope: &'a EventEnvelope,
}

/// Result of probing existing stored events for the run's first `run/started`
/// event, distinguishing "no `run/started` yet" from "first `run/started`
/// existed without `/manifest/engine`" (decision 0071 ruling 3).
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstStarted {
    None,
    Found(Option<String>),
}

pub(super) fn verify_stored_row(run_id: &str, row: &StoredHeadRow<'_>) -> Result<(), StoreError> {
    if row.sql_seq < 1 {
        return Err(StoreError::RowBeforeChain {
            run_id: run_id.to_string(),
            seq: row.sql_seq,
        });
    }
    if row.envelope.run_id != run_id {
        return Err(StoreError::Chain(ChainError::ForeignRun {
            seq: row.envelope.seq,
        }));
    }
    if row.sql_seq as u64 != row.envelope.seq {
        return Err(StoreError::Chain(ChainError::SeqGap {
            seq: row.envelope.seq,
            expected: row.sql_seq as u64,
        }));
    }
    if row.sql_hash != row.envelope.event_hash
        || row.envelope.event_hash != row.envelope.compute_hash()
    {
        return Err(StoreError::Chain(ChainError::BadHash {
            seq: row.envelope.seq,
        }));
    }
    if row.envelope.event_schema_version != EVENT_SCHEMA_VERSION {
        return Err(StoreError::Chain(ChainError::BadSchemaVersion {
            seq: row.envelope.seq,
            found: row.envelope.event_schema_version,
        }));
    }
    Ok(())
}

/// Verify the stored head `tail` (up to the two highest rows in descending
/// `seq` order) against `row_count` and `run_id` in bounded reads, refusing
/// missing interior rows (`row_count != head_seq`) and broken head-to-previous
/// links, and returning `(head_seq, head_hash)`.
#[doc(hidden)]
pub fn verify_stored_head(
    run_id: &str,
    row_count: u64,
    tail: &[StoredHeadRow<'_>],
) -> Result<(u64, String), StoreError> {
    let Some(head) = tail.first() else {
        if row_count != 0 {
            return Err(StoreError::Chain(ChainError::SeqGap {
                seq: 0,
                expected: row_count,
            }));
        }
        return Ok((0, ZERO_HASH.to_string()));
    };
    verify_stored_row(run_id, head)?;
    if row_count != head.envelope.seq {
        return Err(StoreError::Chain(ChainError::SeqGap {
            seq: head.envelope.seq,
            expected: row_count,
        }));
    }
    if head.envelope.seq == 1 {
        if head.envelope.previous_hash != ZERO_HASH {
            return Err(StoreError::Chain(ChainError::BrokenChain {
                seq: 1,
                prev_seq: 0,
            }));
        }
    } else {
        let Some(prev) = tail.get(1) else {
            return Err(StoreError::Chain(ChainError::SeqGap {
                seq: head.envelope.seq,
                expected: head.envelope.seq - 1,
            }));
        };
        verify_stored_row(run_id, prev)?;
        if prev.envelope.seq != head.envelope.seq - 1 {
            return Err(StoreError::Chain(ChainError::SeqGap {
                seq: head.envelope.seq,
                expected: prev.envelope.seq + 1,
            }));
        }
        if head.envelope.previous_hash != prev.envelope.event_hash {
            return Err(StoreError::Chain(ChainError::BrokenChain {
                seq: head.envelope.seq,
                prev_seq: prev.envelope.seq,
            }));
        }
    }
    Ok((head.envelope.seq, head.envelope.event_hash.clone()))
}

/// Verify decoded `(sql_seq, sql_hash, envelope)` head-tail rows via
/// [`verify_stored_head`].
#[doc(hidden)]
pub fn verify_decoded_head(
    run_id: &str,
    row_count: u64,
    decoded: &[(i64, String, EventEnvelope)],
) -> Result<(u64, String), StoreError> {
    let tail: Vec<StoredHeadRow<'_>> = decoded
        .iter()
        .map(|(sql_seq, sql_hash, envelope)| StoredHeadRow {
            sql_seq: *sql_seq,
            sql_hash,
            envelope,
        })
        .collect();
    verify_stored_head(run_id, row_count, &tail)
}

/// Refuse any non-annotation event in `incoming` once `terminal` (from the
/// existing run or an earlier event in `incoming`) has been reached.
pub(crate) fn refuse_after_terminal_from(
    run_id: &str,
    mut terminal: Option<Status>,
    incoming: &[EventEnvelope],
) -> Result<(), StoreError> {
    for envelope in incoming {
        if let Some(status) = terminal {
            if !lawful_after_terminal(envelope.event_type) {
                return Err(StoreError::AfterTerminal {
                    run_id: run_id.to_string(),
                    status,
                    event_type: envelope.event_type,
                });
            }
        } else {
            terminal = terminal_event(envelope.event_type);
        }
    }
    Ok(())
}

/// Inspect a single envelope for `run/started` and its embedded
/// `/manifest/engine`, returning [`FirstStarted::Found`] even when the
/// manifest omits `engine` so callers never scan past the first `run/started`.
#[doc(hidden)]
pub fn first_started_of(envelope: &EventEnvelope) -> FirstStarted {
    if envelope.event_type != EventType::RunStarted {
        return FirstStarted::None;
    }
    let engine = envelope
        .payload
        .pointer("/manifest/engine")
        .and_then(Value::as_str)
        .map(str::to_owned);
    FirstStarted::Found(engine)
}

/// Find the first `run/started` event in `envelopes` (matching export's
/// `seat_record::version_of_events`), inspecting only that first `run/started`
/// and never skipping past an empty manifest to a later `run/started`.
#[doc(hidden)]
pub fn first_started_in(envelopes: &[EventEnvelope]) -> FirstStarted {
    envelopes
        .iter()
        .find(|event| event.event_type == EventType::RunStarted)
        .map_or(FirstStarted::None, first_started_of)
}

/// Record any engine-marked settled member from a checkpoint `payload` into
/// `marked` when its `attempt_id` is in `attempts`.
#[doc(hidden)]
pub fn record_marked_checkpoint(
    marked: &mut BTreeMap<String, BTreeSet<String>>,
    event_type: EventType,
    payload: &Value,
    attempts: &BTreeSet<&str>,
) {
    let Some(member) = seat_record::marked_member(event_type, payload) else {
        return;
    };
    let attempt = payload["attempt_id"].as_str().unwrap_or_default();
    if attempts.contains(attempt) {
        marked
            .entry(attempt.to_owned())
            .or_default()
            .insert(member.to_owned());
    }
}

/// Engine-marked settled members grouped by `attempt_id`.
type MarkedMembers = BTreeMap<String, BTreeSet<String>>;

/// Bounded backend queries invoked by [`validate_append_batch_bounded`] inside
/// an `EventLog::append_envelopes` transaction so only the tip, terminal index,
/// and (when required by a seat record) the first `run/started` / target
/// attempt checkpoints are read for a normal append. A first late start
/// also inspects prior seat-record candidates, in journal order. SQLite's
/// partial index bounds that extra read to the candidate rows.
#[doc(hidden)]
pub struct BoundedAppendChecks<Ctx> {
    pub existing_terminal: fn(&mut Ctx, &str) -> Result<Option<Status>, StoreError>,
    pub first_started: fn(&mut Ctx, &str) -> Result<FirstStarted, StoreError>,
    pub marked_members: fn(&mut Ctx, &str, &BTreeSet<&str>) -> Result<MarkedMembers, StoreError>,
    pub existing_events: fn(&mut Ctx, &str) -> Result<Vec<EventEnvelope>, StoreError>,
}

/// Validate `envelopes` against `head`, `expected_head`, and bounded storage
/// probes, enforcing head fencing, chain integrity, post-terminal refusal,
/// embedded `RunStarted` manifests, and seat-record / settled-member contracts
/// in bounded reads per append.
#[doc(hidden)]
pub fn validate_append_batch_bounded<Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    manifest: &Value,
    head: (u64, &str),
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
    checks: BoundedAppendChecks<Ctx>,
) -> Result<(), StoreError> {
    let probe_terminal = checks.existing_terminal;
    validate_envelopes(ctx, run_id, head, expected_head, envelopes, probe_terminal)?;
    let incoming_started = first_started_in(envelopes);
    let has_late_started = head.0 > 0 && matches!(incoming_started, FirstStarted::Found(_));
    let needs_seat = seat_record::needs_validation(envelopes);
    if !has_late_started && !needs_seat {
        return Ok(());
    }
    let from_existing = if head.0 > 0 {
        (checks.first_started)(ctx, run_id)?
    } else {
        FirstStarted::None
    };
    if let (true, FirstStarted::None, FirstStarted::Found(late_engine)) =
        (has_late_started, &from_existing, &incoming_started)
    {
        let existing = (checks.existing_events)(ctx, run_id)?;
        let started_version = SeatRecordVersion::of_manifest(late_engine.as_deref());
        seat_record::validate_incoming(&[], &existing, started_version)?;
    }
    if needs_seat {
        return validate_seat_records_by_manifest(
            ctx,
            run_id,
            manifest,
            envelopes,
            from_existing,
            incoming_started,
            checks.marked_members,
        );
    }
    Ok(())
}

/// Check the head fence and envelope rules before probing seat records.
fn validate_envelopes<Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    head: (u64, &str),
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
    probe_terminal: fn(&mut Ctx, &str) -> Result<Option<Status>, StoreError>,
) -> Result<(), StoreError> {
    if head.0 != expected_head.0 || head.1 != expected_head.1 {
        return Err(StoreError::HeadMoved {
            expected_seq: expected_head.0,
            found_seq: head.0,
        });
    }
    verify_chain_checked(run_id, expected_head, envelopes)?;
    let needs_terminal = envelopes
        .iter()
        .any(|event| !lawful_after_terminal(event.event_type));
    let existing_terminal = if needs_terminal {
        probe_terminal(ctx, run_id)?
    } else {
        None
    };
    refuse_after_terminal_from(run_id, existing_terminal, envelopes)?;
    validate_started_manifests(run_id, envelopes)
}

/// Read the seat-record versions from the run manifest and the first start.
fn validate_seat_records_by_manifest<Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    manifest: &Value,
    envelopes: &[EventEnvelope],
    from_existing: FirstStarted,
    incoming_started: FirstStarted,
    marked_members: fn(&mut Ctx, &str, &BTreeSet<&str>) -> Result<MarkedMembers, StoreError>,
) -> Result<(), StoreError> {
    let started_engine = match from_existing {
        FirstStarted::Found(engine) => engine,
        FirstStarted::None => match incoming_started {
            FirstStarted::Found(engine) => engine,
            FirstStarted::None => None,
        },
    };
    let versions = (
        SeatRecordVersion::of_manifest(manifest.get("engine").and_then(Value::as_str)),
        SeatRecordVersion::of_manifest(started_engine.as_deref()),
    );
    validate_seat_records_bounded(ctx, run_id, envelopes, versions, marked_members)
}

fn validate_seat_records_bounded<Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    envelopes: &[EventEnvelope],
    versions: (SeatRecordVersion, SeatRecordVersion),
    marked_members: fn(&mut Ctx, &str, &BTreeSet<&str>) -> Result<MarkedMembers, StoreError>,
) -> Result<(), StoreError> {
    let attempts = seat_record::settled_attempts(envelopes);
    let marked = if attempts.is_empty() {
        BTreeMap::new()
    } else {
        marked_members(ctx, run_id, &attempts)?
    };
    for version in versions.0.intersection(versions.1) {
        let mut marked_pass = marked.clone();
        seat_record::validate_incoming_with_marked(&mut marked_pass, envelopes, version)?;
    }
    Ok(())
}
