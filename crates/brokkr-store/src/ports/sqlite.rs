//! Co-located SQLite [`SqlitePorts`] implementations of [`EventLog`],
//! [`ProjectionStore`], and [`CoordinationStore`] over [`Store`] (decision
//! 0126, Slice 1).
//!
//! Wrapped behind [`SqlitePorts`] rather than implemented directly on
//! [`Store`] so importing `brokkr_store::ports::*` never shadows inherent
//! [`Store`] methods (`create_run`, `list_runs`, `manifest`).
//!
//! `SqlitePorts` is strictly co-located with its wrapped [`Store`]: its
//! projection methods verify that inputs match the local `runs`/`events`
//! tables and refresh [`Store`]'s own read-model tables cleanly. Dedicated
//! decoupled SQLite projections (`index.db`) belong to Slice 2 (decision 0128
//! ruling 4).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{verify_chain_after, ChainError, EventEnvelope, EventType};
use brokkr_core::summary::{Account, Summary};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::event_index::ordinal::OrdinalState;
use crate::event_index::{IndexFault, IndexReading};
use crate::start::Row;
use crate::summary::Listed;
use crate::{
    damage, event_index, import, patiently, refuse_existing, seat_summary, start, summary,
    terminal, Cooldown, QueueEntry, Store, StoreError,
};

use super::sqlite_coord_ops::{
    delegate_sqlite_coordination_common, SqliteCoordOps, SqliteCoordTarget,
};
use super::sqlite_probes::{
    load_first_started, load_marked_members, load_verified_head, read_local_event,
    read_prior_seat_events, read_verified_range, CarriedCache,
};
use super::{
    checked_seq, divergent, lease_text, manifest_meta, parse_clock, read_verified_log_checked,
    started_feature, started_feature_of, validate_append_batch, validate_append_batch_bounded,
    validate_import_stream, validate_manifest, BoundedAppendChecks, ClaimLease, CoordinationStore,
    EventLog, ProjectionStore, RebuildCheck, RunStarter, VerifiedRun,
};

const RUN_CLAIM_LEASE_PREFIX: &str = "run_claim_lease:";

struct SqlitePortsInner<'a> {
    store: &'a Store,
    carried: RefCell<CarriedCache>,
}

/// Thin co-located adapter exposing a SQLite [`Store`] through the
/// [`EventLog`], [`ProjectionStore`], and [`CoordinationStore`] traits without
/// shadowing [`Store`]'s inherent methods.
pub struct SqlitePorts<'a>(SqlitePortsInner<'a>);

impl<'a> SqlitePorts<'a> {
    /// Wrap a [`Store`] reference as a co-located port implementation.
    pub fn new(store: &'a Store) -> Self {
        Self(SqlitePortsInner {
            store,
            carried: RefCell::new(CarriedCache::new()),
        })
    }

    fn store(&self) -> &'a Store {
        self.0.store
    }
}

const UPDATE_STARTED_META: &str = "UPDATE runs
     SET created_at = ?2,
         feature = CASE WHEN ?3 != '' THEN ?3 ELSE feature END
     WHERE run_id = ?1";
const LOCAL_RUNS: &str = "SELECT run_id FROM runs
     UNION SELECT DISTINCT run_id FROM events
     ORDER BY run_id";
const PROJECTION_TABLES: [&str; 5] = [
    "run_summary",
    "seat_summary",
    "seat_head",
    "seat_lag",
    "event_index",
];

fn has_run(conn: &Connection, run_id: &str) -> Result<bool, StoreError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM runs WHERE run_id = ?1",
            params![run_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn ensure_run_exists(conn: &Connection, run_id: &str) -> Result<(), StoreError> {
    if has_run(conn, run_id)? {
        Ok(())
    } else {
        Err(StoreError::RunNotFound(run_id.to_string()))
    }
}

fn query_strings(conn: &Connection, sql: &str) -> Result<Vec<String>, StoreError> {
    Ok(conn
        .prepare(sql)?
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

fn refuse_row_before_chain(conn: &Connection, run_id: &str) -> Result<(), StoreError> {
    let lowest: Option<i64> = conn
        .query_row(
            "SELECT MIN(seq) FROM events WHERE run_id = ?1",
            params![run_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if let Some(seq) = lowest.filter(|seq| *seq < 1) {
        return Err(StoreError::RowBeforeChain {
            run_id: run_id.to_string(),
            seq,
        });
    }
    Ok(())
}

fn read_verified_rows(
    conn: &Connection,
    run_id: &str,
    after: Option<i64>,
    on_mismatch: &dyn Fn(ChainError) -> StoreError,
) -> Result<Vec<EventEnvelope>, StoreError> {
    const ALL: &str = "SELECT seq, event_hash, envelope FROM events WHERE run_id = ?1 ORDER BY seq";
    const AFTER: &str =
        "SELECT seq, event_hash, envelope FROM events WHERE run_id = ?1 AND seq > ?2 ORDER BY seq";
    let rows = match after {
        None => conn
            .prepare(ALL)?
            .query_map(params![run_id], read_local_event)?
            .collect::<Result<Vec<_>, _>>()?,
        Some(seq) => conn
            .prepare(AFTER)?
            .query_map(params![run_id, seq], read_local_event)?
            .collect::<Result<Vec<_>, _>>()?,
    };
    let mut events = Vec::with_capacity(rows.len());
    for (sql_seq, sql_hash, raw) in rows {
        let envelope = damage::envelope(run_id, sql_seq, &raw)?;
        if sql_seq < 1 {
            return Err(StoreError::RowBeforeChain {
                run_id: run_id.to_string(),
                seq: sql_seq,
            });
        }
        if sql_seq as u64 != envelope.seq {
            return Err(on_mismatch(ChainError::SeqGap {
                seq: envelope.seq,
                expected: sql_seq as u64,
            }));
        }
        if sql_hash != envelope.event_hash {
            return Err(on_mismatch(ChainError::BadHash { seq: envelope.seq }));
        }
        events.push(envelope);
    }
    Ok(events)
}

#[cfg(test)]
thread_local! {
    static FULL_LOCAL_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_full_local_loads() -> usize {
    FULL_LOCAL_LOADS.with(std::cell::Cell::take)
}

fn load_verified_local(
    tx: &Connection,
    run_id: &str,
    on_mismatch: &dyn Fn(ChainError) -> StoreError,
) -> Result<Vec<EventEnvelope>, StoreError> {
    #[cfg(test)]
    FULL_LOCAL_LOADS.with(|c| c.set(c.get() + 1));
    refuse_row_before_chain(tx, run_id)?;
    let local = read_verified_rows(tx, run_id, None, on_mismatch)?;
    verify_chain_after(run_id, 0, ZERO_HASH, &local)?;
    Ok(local)
}

fn insert_events(
    tx: &Connection,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    // Plain `INSERT` (not `INSERT OR IGNORE`) so duplicate `(run_id, seq)` is
    // never silently ignored; `verify_chain_for_sqlite` rules out duplicates
    // (pinned by `sqlite_append_envelopes_enforces_chain_integrity`), so a
    // redundant `inserted == 0` guard would be unreachable under exact coverage.
    let mut insert = tx.prepare_cached(import::INSERT_EVENT)?;
    for envelope in envelopes {
        let seq = checked_seq(envelope.seq)?;
        let serialized = serde_json::to_string(envelope)?;
        insert.execute(params![run_id, seq, envelope.event_hash, serialized])?;
        if envelope.seq == 1 {
            let feature = (envelope.event_type == EventType::RunStarted)
                .then(|| started_feature(&envelope.payload))
                .flatten()
                .unwrap_or_default();
            let args = params![run_id, envelope.recorded_at, feature];
            tx.execute(UPDATE_STARTED_META, args)?;
        }
    }
    Ok(())
}

fn max_indexed_seq(tx: &Connection, run_id: &str) -> Result<Option<i64>, StoreError> {
    tx.query_row(
        "SELECT MAX(seq) FROM event_index WHERE run_id = ?1",
        params![run_id],
        |row| row.get(0),
    )
    .map_err(StoreError::from)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexSyncPlan {
    Current,
    Refresh,
    Incremental,
    Rebuild,
}

fn plan_index_sync(
    tx: &Connection,
    run_id: &str,
    reading: IndexReading,
    ordinals: OrdinalState,
) -> Result<IndexSyncPlan, StoreError> {
    if ordinals == OrdinalState::Corrupt {
        return Ok(IndexSyncPlan::Rebuild);
    }
    match reading {
        IndexReading::Agrees if ordinals == OrdinalState::Agrees => Ok(IndexSyncPlan::Current),
        IndexReading::Agrees | IndexReading::Behind => Ok(IndexSyncPlan::Refresh),
        IndexReading::Parted(first_missing, IndexFault::Missing)
            if max_indexed_seq(tx, run_id)?.is_none_or(|max| max < first_missing as i64) =>
        {
            Ok(IndexSyncPlan::Incremental)
        }
        IndexReading::Parted(_, _) => Ok(IndexSyncPlan::Rebuild),
    }
}

fn apply_index_plan(tx: &Connection, run_id: &str, plan: IndexSyncPlan) -> Result<(), StoreError> {
    match plan {
        IndexSyncPlan::Current | IndexSyncPlan::Refresh => Ok(()),
        IndexSyncPlan::Incremental => event_index::index_run(tx, run_id),
        IndexSyncPlan::Rebuild => {
            tx.execute("DELETE FROM event_index WHERE run_id = ?1", params![run_id])?;
            event_index::index_run(tx, run_id)
        }
    }
}

fn sync_event_index(
    tx: &Connection,
    run_id: &str,
    events: &[EventEnvelope],
    account: &Account,
) -> Result<(), StoreError> {
    let reading = event_index::first_unindexed(tx, run_id, events)?;
    let ordinals = event_index::ordinal::check(tx, run_id, events)?;
    let plan = plan_index_sync(tx, run_id, reading, ordinals)?;
    if plan == IndexSyncPlan::Current {
        return Ok(());
    }
    apply_index_plan(tx, run_id, plan)?;
    if plan != IndexSyncPlan::Rebuild && ordinals == OrdinalState::Behind {
        event_index::ordinal::renumber(tx, run_id)?;
    }
    event_index::write_parks(tx, account)?;
    event_index::checkpoint::write_behind(tx, account)?;
    Ok(())
}

fn write_colocated_projection(
    tx: &Connection,
    run_id: &str,
    events: &[EventEnvelope],
) -> Result<summary::Carried, StoreError> {
    let listed = Listed::of(tx, run_id)?;
    let account = Account::whole(run_id, events);
    summary::upsert(tx, run_id, &Summary::of(&account, listed.listing()))?;
    seat_summary::write(tx, &account, None)?;
    sync_event_index(tx, run_id, events, &account)?;
    Ok(summary::Carried {
        account: account.carried(),
        listed: Some(listed),
    })
}

fn summary_folded_at(
    tx: &Connection,
    run_id: &str,
    seq: u64,
    hash: &str,
) -> Result<bool, StoreError> {
    let expected_seq = checked_seq(seq)?;
    let row: Option<(Option<i64>, Option<String>)> = tx
        .query_row(
            "SELECT folded_seq, folded_hash FROM run_summary WHERE run_id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.is_some_and(|(folded_seq, folded_hash)| {
        folded_seq == Some(expected_seq) && folded_hash.as_deref() == Some(hash)
    }))
}

fn clear_projections(tx: &Connection) -> Result<(), StoreError> {
    for table in PROJECTION_TABLES {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    Ok(())
}

fn load_local_manifest(tx: &Connection, run_id: &str) -> Result<Option<Value>, StoreError> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT manifest FROM runs WHERE run_id = ?1",
            params![run_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_str(&raw)?))
}

fn require_local_manifest(tx: &Connection, run_id: &str) -> Result<Value, StoreError> {
    load_local_manifest(tx, run_id)?.ok_or_else(|| StoreError::RunNotFound(run_id.to_string()))
}

fn verify_local_events_match(tx: &Connection, verified: &[VerifiedRun]) -> Result<(), StoreError> {
    let local_runs = query_strings(tx, LOCAL_RUNS)?;
    let mut expected: BTreeMap<&str, &VerifiedRun> = verified
        .iter()
        .map(|run| (run.run_id.as_str(), run))
        .collect();
    for run_id in local_runs {
        let Some(local_manifest) = load_local_manifest(tx, &run_id)? else {
            return Err(StoreError::DivergentEventLog { run_id });
        };
        let local = load_verified_local(tx, &run_id, &|_| divergent(&run_id))?;
        let Some(external) = expected.remove(run_id.as_str()) else {
            return Err(StoreError::DivergentEventLog { run_id });
        };
        if local_manifest != external.manifest
            || serde_json::to_vec(&local)? != serde_json::to_vec(&external.events)?
        {
            return Err(StoreError::DivergentEventLog { run_id });
        }
    }
    if let Some((extra, _)) = expected.into_iter().next() {
        return Err(divergent(extra));
    }
    Ok(())
}

impl SqlitePorts<'_> {
    /// One run's row and first events in one transaction. `origin` is what
    /// the driving process stated, never this process's own fingerprint: a
    /// served journal's holder is not where its runs are driven from
    /// (decision 0183 ruling 1).
    fn insert_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        claim: Option<ClaimLease<'_>>,
        origin: Option<&str>,
    ) -> Result<(), StoreError> {
        let claim_lease = claim.map(|l| lease_text(l.worker, l.generation));
        import::recordable(run_id)?;
        validate_manifest(run_id, manifest)?;
        validate_append_batch(run_id, manifest, &[], (0, ZERO_HASH), envelopes)?;
        let (feature, bundle_name) = manifest_meta(manifest);
        let manifest_json = serde_json::to_string(manifest)?;
        let store = self.store();
        patiently("create_run", store.patience, &store.path, || {
            let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
            let row = Row {
                run_id,
                feature,
                bundle_name,
                manifest: &manifest_json,
                origin,
            };
            start::insert_run(&tx, &row)?;
            insert_events(&tx, run_id, envelopes)?;
            if let Some(lease) = claim_lease.as_deref() {
                let key = format!("{RUN_CLAIM_LEASE_PREFIX}{run_id}");
                let sql = "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)";
                tx.execute(sql, params![key, lease])?;
            }
            tx.commit()?;
            Ok(())
        })
    }
}

impl EventLog for SqlitePorts<'_> {
    fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
        self.create_run_with_events(run_id, manifest, &[])
    }

    fn create_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.insert_run_with_events(run_id, manifest, envelopes, None, None)
    }

    fn create_run_with_events_fenced(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        lease: ClaimLease<'_>,
    ) -> Result<(), StoreError> {
        self.insert_run_with_events(run_id, manifest, envelopes, Some(lease), None)
    }

    fn create_run_from(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        starter: RunStarter<'_>,
    ) -> Result<(), StoreError> {
        let RunStarter { lease, origin } = starter;
        self.insert_run_with_events(run_id, manifest, envelopes, lease, origin)
    }

    fn run_origin_host(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        let store = self.store();
        patiently("run_origin_host", store.patience, &store.path, || {
            let sql = "SELECT origin_host FROM runs WHERE run_id = ?1";
            let recorded: Option<Option<String>> = store
                .conn
                .query_row(sql, params![run_id], |row| row.get(0))
                .optional()?;
            recorded.ok_or_else(|| StoreError::RunNotFound(run_id.to_string()))
        })
    }

    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let store = self.store();
        patiently("append", store.patience, &store.path, || {
            let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
            let manifest = require_local_manifest(&tx, run_id)?;
            let (head_seq, head_hash) = load_verified_head(&tx, run_id, &StoreError::Chain)?;
            let mut conn: &Connection = &tx;
            validate_append_batch_bounded(
                &mut conn,
                run_id,
                &manifest,
                (head_seq, &head_hash),
                expected_head,
                envelopes,
                BoundedAppendChecks {
                    existing_terminal: |c, id| terminal::any_terminal(c, id),
                    first_started: |c, id| load_first_started(c, id),
                    marked_members: |c, id, attempts| load_marked_members(c, id, attempts),
                    existing_events: |c, id| read_prior_seat_events(c, id),
                },
            )?;
            insert_events(&tx, run_id, envelopes)?;
            tx.commit()?;
            Ok(())
        })
    }

    fn import_run_stream(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        validate_import_stream(run_id, manifest, envelopes)?;
        let (manifest_feature, bundle_name) = manifest_meta(manifest);
        let feature = started_feature_of(envelopes).unwrap_or(manifest_feature);
        let manifest_json = serde_json::to_string(manifest)?;
        // `brokkr_core::fold` above refuses empty streams with `FoldError::Empty`,
        // proved by `sqlite_import_run_stream_enforces_adoptable_id_fold_and_post_terminal`.
        let created_at = envelopes
            .first()
            .map_or("", |first| first.recorded_at.as_str());
        let store = self.store();
        patiently("import_run", store.patience, &store.path, || {
            let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
            refuse_existing(&tx, run_id)?;
            tx.execute(
                "INSERT INTO runs (run_id, feature, bundle_name, manifest, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![run_id, feature, bundle_name, manifest_json, created_at],
            )?;
            insert_events(&tx, run_id, envelopes)?;
            tx.commit()?;
            Ok(())
        })
    }

    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        let store = self.store();
        patiently("head", store.patience, &store.path, || {
            let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
            ensure_run_exists(&tx, run_id)?;
            let head = load_verified_head(&tx, run_id, &StoreError::Chain)?;
            tx.commit()?;
            Ok(head)
        })
    }

    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        let store = self.store();
        patiently("load", store.patience, &store.path, || {
            ensure_run_exists(&store.conn, run_id)?;
            let rows = if from_seq <= 1 {
                read_verified_rows(&store.conn, run_id, None, &StoreError::Chain)?
            } else if let Ok(after) = i64::try_from(from_seq - 1) {
                read_verified_rows(&store.conn, run_id, Some(after), &StoreError::Chain)?
            } else {
                Vec::new()
            };
            refuse_row_before_chain(&store.conn, run_id)?;
            Ok(rows)
        })
    }

    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        Store::manifest(self.store(), run_id)
    }

    fn run_metadata(&self, run_id: &str) -> Result<Option<super::RunMetadata>, StoreError> {
        let store = self.store();
        patiently("run_metadata", store.patience, &store.path, || {
            let row: Option<(String, String, i64)> = store
                .conn
                .query_row(
                    "SELECT feature, created_at, rowid FROM runs WHERE run_id = ?1",
                    params![run_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((feature, created_at, rowid)) = row else {
                return Err(StoreError::RunNotFound(run_id.to_string()));
            };
            Ok(Some(super::RunMetadata {
                feature,
                created_at,
                list_order: u64::try_from(rowid).ok(),
            }))
        })
    }

    fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        let store = self.store();
        let key = format!("{RUN_CLAIM_LEASE_PREFIX}{run_id}");
        patiently("run_claim_lease", store.patience, &store.path, || {
            ensure_run_exists(&store.conn, run_id)?;
            store
                .conn
                .query_row(
                    "SELECT value FROM meta WHERE key = ?1",
                    params![key],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .map_err(StoreError::from)
        })
    }

    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        let store = self.store();
        patiently("list_runs", store.patience, &store.path, || {
            query_strings(
                &store.conn,
                "SELECT run_id FROM runs ORDER BY created_at, run_id",
            )
        })
    }
}

fn verified_incremental_batch(
    tx: &Connection,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<Option<bool>, StoreError> {
    let (Some(first), Some(last)) = (envelopes.first(), envelopes.last()) else {
        return Ok(None);
    };
    let single_start = first.seq == 1 && envelopes.len() == 1;
    if !single_start && first.seq <= 1 {
        return Ok(None);
    }
    let contiguous = envelopes
        .iter()
        .enumerate()
        .all(|(i, e)| e.seq == first.seq + i as u64);
    if !contiguous {
        return Ok(None);
    }
    let (local_head_seq, local_head_hash) = load_verified_head(tx, run_id, &|_| divergent(run_id))?;
    if local_head_seq != last.seq || local_head_hash != last.event_hash {
        return Ok(None);
    }
    let matched = read_verified_range(tx, run_id, first.seq, last.seq, &|_| divergent(run_id))?;
    if serde_json::to_vec(&matched)? != serde_json::to_vec(envelopes)? {
        return Err(divergent(run_id));
    }
    Ok(Some(single_start))
}

fn matching_carried<'a>(
    cache: &'a CarriedCache,
    store_carried: &'a Option<summary::Carried>,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Option<&'a summary::Carried> {
    let first = envelopes.first()?;
    let expected = (first.seq.saturating_sub(1), first.previous_hash.as_str());
    cache
        .get(run_id)
        .filter(|c| c.account.head() == expected)
        .or_else(|| {
            store_carried
                .as_ref()
                .filter(|c| c.account.run_id() == run_id && c.account.head() == expected)
        })
}

fn try_apply_incremental(
    tx: &Connection,
    run_id: &str,
    envelopes: &[EventEnvelope],
    carried: Option<&summary::Carried>,
) -> Result<Option<summary::Settled>, StoreError> {
    let Some(single_start) = verified_incremental_batch(tx, run_id, envelopes)? else {
        return Ok(None);
    };
    if single_start {
        let next = write_colocated_projection(tx, run_id, envelopes)?;
        return Ok(Some(summary::Settled::Carried(Box::new(next))));
    }
    let first = &envelopes[0];
    let last = &envelopes[envelopes.len() - 1];
    let Some(prev) = carried else {
        return Ok(None);
    };
    if !summary_folded_at(tx, run_id, first.seq - 1, &first.previous_hash)?
        || max_indexed_seq(tx, run_id)? != Some(checked_seq(last.seq)?)
    {
        return Ok(None);
    }
    let settled = summary::judge(
        tx,
        Some(prev),
        (first.seq - 1, &first.previous_hash),
        envelopes,
    )?;
    Ok(Some(settled))
}

fn validate_apply_inputs(
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    if let Some(expected) = manifest {
        validate_manifest(run_id, expected)?;
    }
    if envelopes.iter().any(|envelope| envelope.run_id != run_id) {
        return Err(divergent(run_id));
    }
    Ok(())
}

pub(super) fn apply_envelopes_cached(
    store: &Store,
    carried_cache: &RefCell<CarriedCache>,
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    validate_apply_inputs(run_id, manifest, envelopes)?;
    let next_carried = patiently("apply_envelopes", store.patience, &store.path, || {
        let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
        let local_manifest = require_local_manifest(&tx, run_id)?;
        if let Some(expected) = manifest {
            if &local_manifest != expected {
                return Err(divergent(run_id));
            }
        }
        let prev_cache = carried_cache.borrow();
        let prev_store = store.carried.borrow();
        let prev = matching_carried(&prev_cache, &prev_store, run_id, envelopes);
        if let Some(settled) = try_apply_incremental(&tx, run_id, envelopes, prev)? {
            tx.commit()?;
            return Ok(settled);
        }
        drop(prev_store);
        drop(prev_cache);
        let local = load_verified_local(&tx, run_id, &|_| divergent(run_id))?;
        if !envelopes.is_empty() {
            let matched: Vec<EventEnvelope> = local
                .iter()
                .skip_while(|event| event.seq < envelopes[0].seq)
                .take(envelopes.len())
                .cloned()
                .collect();
            if serde_json::to_vec(&matched)? != serde_json::to_vec(envelopes)? {
                return Err(divergent(run_id));
            }
        }
        let carried = write_colocated_projection(&tx, run_id, &local)?;
        tx.commit()?;
        Ok(if local.is_empty() {
            summary::Settled::Lost
        } else {
            summary::Settled::Carried(Box::new(carried))
        })
    })?;
    let mut cache = carried_cache.borrow_mut();
    let mut store_carried = store.carried.borrow_mut();
    let same_store_run = store_carried
        .as_ref()
        .is_some_and(|c| c.account.run_id() == run_id);
    match next_carried {
        summary::Settled::Carried(carried) => {
            if same_store_run {
                *store_carried = Some((*carried).clone());
            }
            cache.insert(run_id.to_string(), *carried);
        }
        summary::Settled::Lost | summary::Settled::Kept => {
            cache.remove(run_id);
            if same_store_run {
                *store_carried = None;
            }
        }
    }
    Ok(())
}

pub(super) fn rebuild_from_cached(
    store: &Store,
    carried_cache: &RefCell<CarriedCache>,
    log: &dyn EventLog,
) -> Result<u64, StoreError> {
    rebuild_from_cached_checked(
        store,
        carried_cache,
        log,
        RebuildCheck::LostRuns(&BTreeSet::new()),
    )
}

pub(super) fn rebuild_from_cached_checked(
    store: &Store,
    carried_cache: &RefCell<CarriedCache>,
    log: &dyn EventLog,
    mut check: RebuildCheck<'_>,
) -> Result<u64, StoreError> {
    let projection_runs = PROJECTION_TABLES
        .map(|table| format!("SELECT run_id FROM {table}"))
        .join(" UNION ");
    let rebuild_runs =
        format!("SELECT run_id FROM ({LOCAL_RUNS}) UNION {projection_runs} ORDER BY run_id");
    let total = patiently("rebuild", store.patience, &store.path, || {
        let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
        for run_id in query_strings(&tx, &rebuild_runs)? {
            check.run(&run_id)?;
        }
        let verified = read_verified_log_checked(log, &mut check)?;
        verify_local_events_match(&tx, &verified)?;
        clear_projections(&tx)?;
        let mut total = 0u64;
        for run in &verified {
            let _ = write_colocated_projection(&tx, &run.run_id, &run.events)?;
            total += run.events.len() as u64;
        }
        tx.commit()?;
        Ok(total)
    })?;
    carried_cache.borrow_mut().clear();
    Ok(total)
}

impl ProjectionStore for SqlitePorts<'_> {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        apply_envelopes_cached(self.store(), &self.0.carried, run_id, manifest, envelopes)
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.store().list_runs()
    }

    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        rebuild_from_cached(self.store(), &self.0.carried, log)
    }

    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        rebuild_from_cached_checked(self.store(), &self.0.carried, log, check)
    }
}

impl SqlitePorts<'_> {
    fn coord_ops(&self) -> SqliteCoordOps<'_> {
        let store = self.store();
        SqliteCoordOps {
            target: SqliteCoordTarget::Journal(&store.conn),
            patience: store.patience,
            path: &store.path,
        }
    }
}

impl CoordinationStore for SqlitePorts<'_> {
    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        Store::queue_list(self.store())
    }

    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        let parsed = parse_clock(now)?;
        self.store().cooldowns_in_force(parsed)
    }

    delegate_sqlite_coordination_common!(coord_ops);
}
