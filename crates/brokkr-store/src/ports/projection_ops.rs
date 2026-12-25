//! Shared projection listing, ordering, and batch-reconciliation helpers used by
//! both [`super::SqliteProjectionStore`] and external [`super::ProjectionStore`]
//! backends such as `brokkr-store-pg` (decision 0071 ruling 5).

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{ChainError, EventEnvelope};
use brokkr_core::event_index::Indexed;
use serde_json::Value;

use crate::StoreError;

use super::{
    checked_seq, divergent, non_empty_str, started_feature_of, validate_manifest, validate_run_id,
    validate_started_manifests, verify_chain_checked, RunMetadata,
};

#[doc(hidden)]
pub struct VerifiedRun {
    pub run_id: String,
    pub manifest: Value,
    pub metadata: Option<RunMetadata>,
    pub events: Vec<EventEnvelope>,
}

/// Snapshot of a projected run row loaded inside a projection transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredProjectionRun {
    pub feature: String,
    pub created_at: String,
    pub head_seq: u64,
    pub head_hash: String,
}

/// Outcome of reconciling an incoming envelope batch against the stored
/// projection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionPlan<'a> {
    /// Run has no events yet (`head_seq == 0`); upsert empty run metadata.
    UpsertEmpty {
        feature: &'a str,
        created_at: &'a str,
    },
    /// Stored projection is already at or ahead of the batch; only fill missing
    /// manifest metadata when present.
    NoAdvance,
    /// Batch advanced the projection to `(head_seq, head_hash)`; upsert the
    /// projected run header after events have been inserted.
    Advance {
        feature: &'a str,
        created_at: &'a str,
        head_seq: u64,
        head_hash: &'a str,
    },
}

/// Sort verified runs in deterministic projection-rebuild order (`list_order`,
/// then `run_id`).
/// Compute `(feature, created_at, head_seq, head_hash)` for a verified run
/// during a projection rebuild.
pub fn rebuild_run_header(run: &VerifiedRun) -> (&str, &str, u64, &str) {
    let (feature, created_at) = resolve_projection_listing(
        &run.events,
        Some(&run.manifest),
        None,
        run.metadata.as_ref(),
    );
    let (head_seq, head_hash) = run
        .events
        .last()
        .map_or((0, ZERO_HASH), |last| (last.seq, last.event_hash.as_str()));
    (feature, created_at, head_seq, head_hash)
}

/// Snapshot of a projected event row loaded for read-only parity verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredProjectionEvent {
    pub run_id: String,
    pub seq: i64,
    pub event_id: String,
    pub event_type: String,
    pub attempt_id: Option<String>,
    pub member: Option<String>,
    pub event_hash: String,
    pub recorded_at: String,
    pub payload: String,
}

/// Single-transaction read-only snapshot of projected run headers and events.
pub type ProjectionSnapshot = (
    Vec<(String, StoredProjectionRun)>,
    Vec<StoredProjectionEvent>,
);

/// Summary of read-only projection parity against a verified [`super::EventLog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionParity {
    pub projected_runs: usize,
    pub orphan_runs: usize,
    pub unindexed_runs: usize,
    pub lagging_runs: usize,
    pub divergent_runs: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunParity {
    Synced,
    Lagging,
    Divergent,
}

fn projected_event_matches(row: &StoredProjectionEvent, expected: &EventEnvelope) -> bool {
    let indexed = Indexed::of(expected);
    let expected_payload = expected.payload.to_string();
    (
        row.seq,
        row.event_id.as_str(),
        row.event_type.as_str(),
        row.attempt_id.as_deref(),
        row.member.as_deref(),
        row.event_hash.as_str(),
        row.recorded_at.as_str(),
        row.payload.as_str(),
    ) == (
        expected.seq as i64,
        expected.event_id.as_str(),
        expected.event_type.as_str(),
        indexed.attempt_id,
        indexed.member,
        expected.event_hash.as_str(),
        expected.recorded_at.as_str(),
        expected_payload.as_str(),
    )
}

fn prefix_events_match(
    proj_events: &[&StoredProjectionEvent],
    expected_prefix: &[EventEnvelope],
) -> bool {
    proj_events.len() == expected_prefix.len()
        && proj_events
            .iter()
            .zip(expected_prefix)
            .all(|(row, expected)| projected_event_matches(row, expected))
}

fn classify_run_parity(
    run: &VerifiedRun,
    proj: &StoredProjectionRun,
    proj_events: &[&StoredProjectionEvent],
) -> RunParity {
    let (exp_feature, exp_created_at, exp_head_seq, exp_head_hash) = rebuild_run_header(run);
    if proj.head_seq > exp_head_seq {
        return RunParity::Divergent;
    }
    let prefix = &run.events[..proj.head_seq as usize];
    if !prefix_events_match(proj_events, prefix) {
        return RunParity::Divergent;
    }
    if proj.head_seq == exp_head_seq {
        let same_header = (
            proj.feature.as_str(),
            proj.created_at.as_str(),
            proj.head_hash.as_str(),
        ) == (exp_feature, exp_created_at, exp_head_hash);
        return if same_header {
            RunParity::Synced
        } else {
            RunParity::Divergent
        };
    }
    let exp_prefix_hash = prefix
        .last()
        .map_or(ZERO_HASH, |last| last.event_hash.as_str());
    if proj.head_hash != exp_prefix_hash {
        return RunParity::Divergent;
    }
    if !prefix_listing_matches(run, prefix, proj) {
        return RunParity::Divergent;
    }
    RunParity::Lagging
}

fn prefix_listing_matches(
    run: &VerifiedRun,
    prefix: &[EventEnvelope],
    proj: &StoredProjectionRun,
) -> bool {
    let actual = (proj.feature.as_str(), proj.created_at.as_str());
    if !prefix.is_empty() {
        let expected =
            resolve_projection_listing(prefix, Some(&run.manifest), None, run.metadata.as_ref());
        return actual == expected;
    }
    let from_manifest = resolve_projection_listing(&[], Some(&run.manifest), None, None);
    let from_metadata =
        resolve_projection_listing(&[], Some(&run.manifest), None, run.metadata.as_ref());
    actual == from_manifest || actual == from_metadata
}

/// Evaluate read-only projection parity against a verified [`super::EventLog`],
/// distinguishing recoverable lag (unindexed runs or valid shorter prefixes)
/// from structural divergence (orphan runs/events, ahead-of-log headers,
/// mismatched prefix hashes, altered listing fields, or missing/tampered
/// projected event rows).
pub fn evaluate_projection_parity(
    verified: &[VerifiedRun],
    headers: &[(String, StoredProjectionRun)],
    events: &[StoredProjectionEvent],
) -> Result<ProjectionParity, StoreError> {
    for run in verified {
        verify_chain_checked(&run.run_id, (0, ZERO_HASH), &run.events)?;
    }
    let proj_by_id: BTreeMap<&str, &StoredProjectionRun> =
        headers.iter().map(|(id, hdr)| (id.as_str(), hdr)).collect();
    let mut events_by_run: BTreeMap<&str, Vec<&StoredProjectionEvent>> = BTreeMap::new();
    for ev in events {
        events_by_run
            .entry(ev.run_id.as_str())
            .or_default()
            .push(ev);
    }
    let log_ids: BTreeSet<&str> = verified.iter().map(|r| r.run_id.as_str()).collect();
    let mut orphan_ids: BTreeSet<&str> = proj_by_id
        .keys()
        .copied()
        .filter(|id| !log_ids.contains(id))
        .collect();
    for id in events_by_run.keys() {
        if !log_ids.contains(id) {
            orphan_ids.insert(*id);
        }
    }
    let mut unindexed_runs = 0usize;
    let mut lagging_runs = 0usize;
    let mut divergent_runs = 0usize;
    for run in verified {
        let proj_events = events_by_run
            .get(run.run_id.as_str())
            .map_or(&[][..], Vec::as_slice);
        match proj_by_id.get(run.run_id.as_str()) {
            None if proj_events.is_empty() => unindexed_runs += 1,
            None => divergent_runs += 1,
            Some(proj) => match classify_run_parity(run, proj, proj_events) {
                RunParity::Synced => {}
                RunParity::Lagging => lagging_runs += 1,
                RunParity::Divergent => divergent_runs += 1,
            },
        }
    }
    Ok(ProjectionParity {
        projected_runs: headers.len(),
        orphan_runs: orphan_ids.len(),
        unindexed_runs,
        lagging_runs,
        divergent_runs,
    })
}

pub fn sort_verified_runs(runs: &mut [VerifiedRun]) {
    runs.sort_by(|a, b| {
        let order_a = a.metadata.as_ref().and_then(|m| m.list_order);
        let order_b = b.metadata.as_ref().and_then(|m| m.list_order);
        (order_a.is_none(), order_a)
            .cmp(&(order_b.is_none(), order_b))
            .then_with(|| a.run_id.cmp(&b.run_id))
    });
}

/// Return the subset of `envelopes` whose sequence numbers are absent from
/// `present`, preserving sequence order.
fn missing_projected_events(
    envelopes: &[EventEnvelope],
    present: &BTreeSet<u64>,
) -> Vec<EventEnvelope> {
    envelopes
        .iter()
        .filter(|env| !present.contains(&env.seq))
        .cloned()
        .collect()
}

/// Validate `run_id`, optional `manifest`, hash-chain continuity (either a
/// full prefix from seq 1 or a contiguous incremental suffix starting at
/// `seq > 1`), and any embedded `RunStarted` manifests before opening a
/// projection write transaction.
pub fn validate_projection_apply(
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    validate_run_id(run_id)?;
    if let Some(m) = manifest {
        validate_manifest(run_id, m)?;
    }
    if let Some(first) = envelopes.first() {
        let anchor = if first.seq > 1 {
            (first.seq - 1, first.previous_hash.as_str())
        } else {
            (0, ZERO_HASH)
        };
        verify_chain_checked(run_id, anchor, envelopes)?;
    }
    validate_started_manifests(run_id, envelopes)?;
    Ok(())
}

/// Resolve a run's `(feature, created_at)` listing metadata using the single
/// projection precedence rule shared across SQLite and PostgreSQL backends:
/// once `envelopes` is non-empty, `RunStarted` > `manifest` > existing started
/// `feature` and `envelopes[0].recorded_at` always win; `fallback` and existing
/// unstarted `created_at` are only used when `envelopes` is empty.
pub(super) fn resolve_projection_listing<'a>(
    envelopes: &'a [EventEnvelope],
    manifest: Option<&'a Value>,
    existing: Option<&'a StoredProjectionRun>,
    fallback: Option<&'a RunMetadata>,
) -> (&'a str, &'a str) {
    let manifest_feature = manifest.and_then(|m| non_empty_str(m.get("feature")));
    if let Some(first) = envelopes.first() {
        let existing_started_feature = existing
            .filter(|r| r.head_seq > 0)
            .map(|r| r.feature.as_str())
            .filter(|s| !s.is_empty());
        if first.seq > 1 {
            let feature = existing_started_feature.or(manifest_feature).unwrap_or("");
            let created_at = existing
                .filter(|r| r.head_seq > 0)
                .map(|r| r.created_at.as_str())
                .unwrap_or("");
            return (feature, created_at);
        }
        let feature = started_feature_of(envelopes)
            .or(manifest_feature)
            .or(existing_started_feature)
            .unwrap_or("");
        return (feature, first.recorded_at.as_str());
    }
    let existing_feature = existing
        .map(|r| r.feature.as_str())
        .filter(|s| !s.is_empty());
    let existing_created_at = existing
        .map(|r| r.created_at.as_str())
        .filter(|s| !s.is_empty());
    let feature = fallback
        .map(|m| m.feature.as_str())
        .or(existing_feature)
        .or(manifest_feature)
        .unwrap_or("");
    let created_at = fallback
        .map(|m| m.created_at.as_str())
        .or(existing_created_at)
        .or_else(|| manifest.and_then(|m| non_empty_str(m.get("created_at"))))
        .unwrap_or("");
    (feature, created_at)
}

/// Return the manifest `"feature"` to backfill when a replayed batch does not
/// advance the stored projection and `existing.feature` is still empty.
pub fn missing_manifest_feature<'a>(
    existing: &StoredProjectionRun,
    manifest: Option<&'a Value>,
) -> Option<&'a str> {
    if !existing.feature.is_empty() {
        return None;
    }
    manifest.and_then(|m| non_empty_str(m.get("feature")))
}

/// Return checked SQL `(first_seq, last_seq)` bounds for a non-empty envelope
/// batch, or `Ok(None)` when `envelopes` is empty.
#[doc(hidden)]
pub fn envelope_seq_bounds(envelopes: &[EventEnvelope]) -> Result<Option<(i64, i64)>, StoreError> {
    let (Some(first), Some(last)) = (envelopes.first(), envelopes.last()) else {
        return Ok(None);
    };
    Ok(Some((checked_seq(first.seq)?, checked_seq(last.seq)?)))
}

type PrefixResult = Result<BTreeSet<u64>, StoreError>;

/// Backend callbacks invoked inside a projection transaction by
/// [`reconcile_projection_batch`].
pub struct ProjectionBatchOps<Ctx> {
    pub check_head: fn(&mut Ctx, &str, &StoredProjectionRun) -> Result<(), StoreError>,
    pub verify_prefix: fn(&mut Ctx, &str, &[EventEnvelope]) -> PrefixResult,
    pub insert_events: fn(&mut Ctx, &str, &[EventEnvelope]) -> Result<(), StoreError>,
}

/// Reconcile a validated `envelopes` batch against `existing`, verifying stored
/// heads and prefixes, repairing gaps on equal or advancing batches, inserting
/// new suffix events, and returning the [`ProjectionPlan`] for the caller's run
/// header update.
pub fn reconcile_projection_batch<'a, Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    manifest: Option<&'a Value>,
    envelopes: &'a [EventEnvelope],
    existing: Option<&'a StoredProjectionRun>,
    ops: ProjectionBatchOps<Ctx>,
) -> Result<ProjectionPlan<'a>, StoreError> {
    if let Some(row) = existing {
        if row.head_seq == 0 && row.head_hash != ZERO_HASH {
            return Err(divergent(run_id));
        }
    }
    let (feature, created_at) = resolve_projection_listing(envelopes, manifest, existing, None);
    let Some(last) = envelopes.last() else {
        if let Some(row) = existing.filter(|r| r.head_seq > 0) {
            (ops.check_head)(ctx, run_id, row)?;
            return Ok(ProjectionPlan::NoAdvance);
        }
        return Ok(ProjectionPlan::UpsertEmpty {
            feature,
            created_at,
        });
    };
    reconcile_non_empty(
        ctx,
        ReconcileBatch {
            run_id,
            envelopes,
            last,
            existing,
            listing: (feature, created_at),
        },
        ops,
    )
}

struct ReconcileBatch<'r, 'a> {
    run_id: &'r str,
    envelopes: &'a [EventEnvelope],
    last: &'a EventEnvelope,
    existing: Option<&'a StoredProjectionRun>,
    listing: (&'a str, &'a str),
}

fn verify_and_repair_prefix<Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    prefix: &[EventEnvelope],
    ops: &ProjectionBatchOps<Ctx>,
) -> Result<(), StoreError> {
    let present = (ops.verify_prefix)(ctx, run_id, prefix)?;
    let missing = missing_projected_events(prefix, &present);
    if !missing.is_empty() {
        (ops.insert_events)(ctx, run_id, &missing)?;
    }
    Ok(())
}

fn verify_complete_subset<'a, Ctx>(
    ctx: &mut Ctx,
    run_id: &str,
    row: &StoredProjectionRun,
    envelopes: &[EventEnvelope],
    ops: &ProjectionBatchOps<Ctx>,
) -> Result<ProjectionPlan<'a>, StoreError> {
    (ops.check_head)(ctx, run_id, row)?;
    let present = (ops.verify_prefix)(ctx, run_id, envelopes)?;
    if present.len() != envelopes.len() {
        return Err(divergent(run_id));
    }
    Ok(ProjectionPlan::NoAdvance)
}

fn reconcile_suffix<'a, Ctx>(
    ctx: &mut Ctx,
    batch: ReconcileBatch<'_, 'a>,
    ops: ProjectionBatchOps<Ctx>,
) -> Result<ProjectionPlan<'a>, StoreError> {
    let ReconcileBatch {
        run_id,
        envelopes,
        last,
        existing,
        listing: (feature, created_at),
    } = batch;
    let first = &envelopes[0];
    let Some(row) = existing.filter(|r| r.head_seq > 0) else {
        return Err(StoreError::Chain(ChainError::SeqGap {
            seq: first.seq,
            expected: 1,
        }));
    };
    let expected_next = row.head_seq.checked_add(1).ok_or(ChainError::SeqOverflow {
        after: row.head_seq,
    })?;
    if first.seq > expected_next {
        return Err(StoreError::Chain(ChainError::SeqGap {
            seq: first.seq,
            expected: expected_next,
        }));
    }
    if first.seq == expected_next {
        if first.previous_hash != row.head_hash {
            return Err(divergent(run_id));
        }
        (ops.check_head)(ctx, run_id, row)?;
        (ops.insert_events)(ctx, run_id, envelopes)?;
        return Ok(ProjectionPlan::Advance {
            feature,
            created_at,
            head_seq: last.seq,
            head_hash: &last.event_hash,
        });
    }
    if last.seq <= row.head_seq {
        if last.seq == row.head_seq && last.event_hash != row.head_hash {
            return Err(divergent(run_id));
        }
        return verify_complete_subset(ctx, run_id, row, envelopes, &ops);
    }
    let overlap_len = (row.head_seq - first.seq + 1) as usize;
    let overlap = &envelopes[..overlap_len];
    if overlap[overlap_len - 1].event_hash != row.head_hash {
        return Err(divergent(run_id));
    }
    verify_and_repair_prefix(ctx, run_id, overlap, &ops)?;
    (ops.check_head)(ctx, run_id, row)?;
    (ops.insert_events)(ctx, run_id, &envelopes[overlap_len..])?;
    Ok(ProjectionPlan::Advance {
        feature,
        created_at,
        head_seq: last.seq,
        head_hash: &last.event_hash,
    })
}

fn reconcile_non_empty<'a, Ctx>(
    ctx: &mut Ctx,
    batch: ReconcileBatch<'_, 'a>,
    ops: ProjectionBatchOps<Ctx>,
) -> Result<ProjectionPlan<'a>, StoreError> {
    if batch.envelopes[0].seq > 1 {
        return reconcile_suffix(ctx, batch, ops);
    }
    let ReconcileBatch {
        run_id,
        envelopes,
        last,
        existing,
        listing: (feature, created_at),
    } = batch;
    let Some(row) = existing.filter(|r| r.head_seq > 0) else {
        (ops.insert_events)(ctx, run_id, envelopes)?;
        return Ok(ProjectionPlan::Advance {
            feature,
            created_at,
            head_seq: last.seq,
            head_hash: &last.event_hash,
        });
    };
    if row.head_seq > last.seq {
        return verify_complete_subset(ctx, run_id, row, envelopes, &ops);
    }
    if row.head_seq == last.seq {
        if row.head_hash != last.event_hash {
            return Err(divergent(run_id));
        }
        verify_and_repair_prefix(ctx, run_id, envelopes, &ops)?;
        return Ok(ProjectionPlan::NoAdvance);
    }
    let split = row.head_seq as usize;
    let prefix = &envelopes[..split];
    if prefix[split - 1].event_hash != row.head_hash {
        return Err(divergent(run_id));
    }
    verify_and_repair_prefix(ctx, run_id, prefix, &ops)?;
    (ops.insert_events)(ctx, run_id, &envelopes[split..])?;
    Ok(ProjectionPlan::Advance {
        feature,
        created_at,
        head_seq: last.seq,
        head_hash: &last.event_hash,
    })
}
