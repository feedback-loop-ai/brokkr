//! PostgreSQL implementation of [`brokkr_store::ports::EventLog`] (decision 0128 ruling 5).

mod rows;
pub(crate) use rows::decode_rows;
use rows::insert_events;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, Mutex};

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_core::fold::{terminal_event, Status};
use brokkr_store::ports::{
    first_started_of, lease_text, manifest_meta, record_marked_checkpoint, started_feature_of,
    validate_append_batch, validate_append_batch_bounded, validate_import_stream,
    validate_manifest, validate_run_id, verify_active_start, verify_chain_checked,
    verify_decoded_head, BoundedAppendChecks, ClaimLease, FirstStarted, RunMetadata, VerifiedRun,
};
use brokkr_store::{QueueRefusal, StoreError};
use serde_json::Value;

use crate::config::PgConfig;
use crate::error::{PgError, SQLSTATE_UNIQUE_VIOLATION};
use crate::fence::{try_with_active_tx, FenceCall, FenceDispatch, FenceOp, PgHandleIdentity};
use crate::schema::{decode_pg_text, encode_pg_text, jsonb_param};
use crate::wire::{PgClient, PgRow};

const INSERT_RUN_SQL: &str =
    "INSERT INTO brokkr_runs (run_id, manifest, manifest_json, feature, created_at)
     VALUES ($1, $2::jsonb, $3, $4, $5)";
const INSERT_RUN_WITH_ORDER_SQL: &str =
    "INSERT INTO brokkr_runs (run_id, manifest, manifest_json, feature, created_at, list_order)
     VALUES ($1, $2::jsonb, $3, $4, $5, $6::bigint)";
const SET_RUN_LIST_ORDER_SEQ_SQL: &str =
    "SELECT setval(pg_get_serial_sequence('brokkr_runs', 'list_order'), $1::bigint, true)";
const LOCK_RUN_MANIFEST_SQL: &str =
    "SELECT manifest_json FROM brokkr_runs WHERE run_id = $1 FOR UPDATE";
const SELECT_RUN_MANIFEST_SQL: &str = "SELECT manifest_json FROM brokkr_runs WHERE run_id = $1";
const SELECT_RUN_META_SQL: &str =
    "SELECT feature, created_at, list_order FROM brokkr_runs WHERE run_id = $1";
const UPDATE_RUN_CLAIM_LEASE_SQL: &str =
    "UPDATE brokkr_runs SET claim_lease = $2 WHERE run_id = $1";
const SELECT_RUN_CLAIM_LEASE_SQL: &str = "SELECT claim_lease FROM brokkr_runs WHERE run_id = $1";
const UPDATE_RUN_ORIGIN_HOST_SQL: &str =
    "UPDATE brokkr_runs SET origin_host = $2 WHERE run_id = $1";
const SELECT_RUN_ORIGIN_HOST_SQL: &str = "SELECT origin_host FROM brokkr_runs WHERE run_id = $1";
const SELECT_RUN_EXISTS_SQL: &str = "SELECT 1 FROM brokkr_runs WHERE run_id = $1";
const SELECT_EVENTS_SQL: &str =
    "SELECT seq, event_hash, envelope_json FROM brokkr_events WHERE run_id = $1 ORDER BY seq ASC";
// A sparse candidate needs the hash from its actual predecessor in the
// same snapshot. The primary key supports one lookup per selected row.
const CANDIDATE_SELECT: &str = "SELECT run_id, seq, event_hash, envelope_json,
    (SELECT p.event_hash FROM brokkr_events p WHERE p.run_id = e.run_id AND p.seq = e.seq - 1)
    FROM brokkr_events e";
static SELECT_SEAT_CANDIDATES_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{CANDIDATE_SELECT} WHERE run_id = $1 AND ({}) ORDER BY seq ASC",
        crate::schema::seat_candidate_predicate()
    )
});
const SELECT_HEAD_SNAPSHOT_SQL: &str = "SELECT
        stats.cnt,
        stats.min_seq,
        t.seq,
        t.event_hash,
        t.envelope_json
     FROM brokkr_runs r
     CROSS JOIN (
        SELECT COUNT(*) AS cnt, MIN(seq) AS min_seq
        FROM brokkr_events
        WHERE run_id = $1
     ) stats
     LEFT JOIN (
        SELECT seq, event_hash, envelope_json
        FROM brokkr_events
        WHERE run_id = $1
        ORDER BY seq DESC
        LIMIT 2
     ) t ON TRUE
     WHERE r.run_id = $1
     ORDER BY t.seq DESC";
const SELECT_FIRST_EVENT_SQL: &str =
    "SELECT envelope_json FROM brokkr_events WHERE run_id = $1 AND seq = 1";
static SELECT_FIRST_STARTED_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT seq, envelope_json FROM brokkr_events
         WHERE run_id = $1 AND ({})
         ORDER BY seq ASC",
        crate::schema::FIRST_STARTED_PREDICATE
    )
});
static SELECT_CHECKPOINT_EVENTS_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT seq, envelope_json FROM brokkr_events
         WHERE run_id = $1
           AND ({})
           AND ({}) = md5($2)
         ORDER BY seq ASC",
        crate::schema::CHECKPOINT_PREDICATE,
        crate::schema::CHECKPOINT_ATTEMPT_KEY_EXPR
    )
});
const SELECT_NUL_ENVELOPE_EVENTS_SQL: &str = "SELECT seq, envelope_json FROM brokkr_events
     WHERE run_id = $1 AND envelope IS NULL
     ORDER BY seq ASC";
static SELECT_TERMINAL_EVENT_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT seq, envelope_json FROM brokkr_events
         WHERE run_id = $1 AND ({})
         ORDER BY seq DESC",
        crate::schema::terminal_predicate()
    )
});
const UPDATE_STARTED_META_SQL: &str = "UPDATE brokkr_runs
     SET created_at = $2,
         feature = CASE WHEN $3 <> '' THEN $3 ELSE feature END
     WHERE run_id = $1";
const LIST_RUN_IDS_SQL: &str = "SELECT run_id FROM brokkr_runs ORDER BY run_id ASC";
const FIND_RUN_BY_CLAIM_LEASE_SQL: &str =
    "SELECT run_id FROM brokkr_runs WHERE md5(claim_lease) = md5($1) AND claim_lease = $1 ORDER BY run_id ASC";
// DISTINCT ON returns one key per nonempty stream. The planner may still
// visit every primary-key entry to find those keys.
static ACTIVE_CANDIDATES_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{CANDIDATE_SELECT}
         JOIN (
             (SELECT DISTINCT ON (run_id) run_id, seq FROM brokkr_events ORDER BY run_id, seq ASC)
             UNION
             SELECT run_id, seq FROM brokkr_events WHERE ({})
         ) candidates USING (run_id, seq)
         ORDER BY run_id, seq",
        crate::schema::terminal_predicate()
    )
});
const LOCK_CLAIM_LEASE_SQL: &str =
    "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2 FOR UPDATE";

pub(crate) fn create_run(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
) -> Result<(), StoreError> {
    validate_run_id(run_id)?;
    validate_manifest(run_id, manifest)?;
    let (feature, _) = manifest_meta(manifest);
    let created_at = manifest
        .get("created_at")
        .and_then(Value::as_str)
        .unwrap_or("");
    client.in_guarded_write(|tx| insert_run_row(tx, run_id, manifest, feature, created_at, None))
}

pub(crate) fn create_run_with_events(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    create_run_from(client, run_id, manifest, envelopes, None, None)
}

pub(crate) fn create_run_with_events_fenced(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
    envelopes: &[EventEnvelope],
    lease: ClaimLease<'_>,
) -> Result<(), StoreError> {
    create_run_from(client, run_id, manifest, envelopes, Some(lease), None)
}

/// One run's row and first events in one transaction, under `lease` when
/// one is given, with `origin` written beside the row when the driving
/// process stated one (decision 0183 ruling 1). `origin_host` stays `NULL`
/// otherwise: this connection's own host is never recorded.
pub(crate) fn create_run_from(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
    envelopes: &[EventEnvelope],
    lease: Option<ClaimLease<'_>>,
    origin: Option<&str>,
) -> Result<(), StoreError> {
    validate_run_id(run_id)?;
    validate_manifest(run_id, manifest)?;
    validate_append_batch(run_id, manifest, &[], (0, ZERO_HASH), envelopes)?;
    let (manifest_feature, _) = manifest_meta(manifest);
    let feature = started_feature_of(envelopes).unwrap_or(manifest_feature);
    let created_at = envelopes
        .first()
        .map(|e| e.recorded_at.as_str())
        .or_else(|| manifest.get("created_at").and_then(Value::as_str))
        .unwrap_or("");
    client.in_transaction(
        |tx| {
            let encoded_lease = if let Some(lease) = lease {
                let id_str = lease.entry.0.to_string();
                let lease_raw = lease_text(lease.worker, lease.generation);
                let lease_enc = encode_pg_text(&lease_raw).into_owned();
                let res = tx
                    .query(
                        LOCK_CLAIM_LEASE_SQL,
                        &[Some(id_str.as_str()), Some(lease_enc.as_str())],
                    )
                    .map_err(PgError::into_store_error)?;
                if res.rows.is_empty() {
                    return Err(QueueRefusal::Superseded(lease.generation).into());
                }
                Some(lease_enc)
            } else {
                None
            };
            insert_run_row(tx, run_id, manifest, feature, created_at, None)?;
            if let Some(lease_enc) = encoded_lease.as_deref() {
                tx.query(UPDATE_RUN_CLAIM_LEASE_SQL, &[Some(run_id), Some(lease_enc)])
                    .map_err(PgError::into_store_error)?;
            }
            record_origin_host(tx, run_id, origin)?;
            insert_events(tx, run_id, envelopes)?;
            Ok(())
        },
        PgError::into_store_error,
    )
}

/// Write `origin` beside `run_id`'s row, inside the transaction that
/// inserted it. With none stated the column keeps its `NULL`.
fn record_origin_host(
    tx: &mut PgClient,
    run_id: &str,
    origin: Option<&str>,
) -> Result<(), StoreError> {
    let Some(origin) = origin else {
        return Ok(());
    };
    let origin = encode_pg_text(origin);
    tx.query(
        UPDATE_RUN_ORIGIN_HOST_SQL,
        &[Some(run_id), Some(origin.as_ref())],
    )
    .map_err(PgError::into_store_error)?;
    Ok(())
}

pub(crate) fn create_run_with_metadata_order(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
    metadata: &RunMetadata,
    list_order: i64,
) -> Result<(), StoreError> {
    validate_run_id(run_id)?;
    validate_manifest(run_id, manifest)?;
    insert_run_row(
        client,
        run_id,
        manifest,
        &metadata.feature,
        &metadata.created_at,
        Some(list_order),
    )
}

pub(crate) fn sync_list_order_sequence(
    tx: &mut PgClient,
    max_order: i64,
) -> Result<(), StoreError> {
    let val = max_order.to_string();
    tx.query(SET_RUN_LIST_ORDER_SEQ_SQL, &[Some(val.as_str())])
        .map_err(PgError::into_store_error)?;
    Ok(())
}

pub(crate) fn read_verified_log_tx(tx: &mut PgClient) -> Result<Vec<VerifiedRun>, StoreError> {
    let run_ids = list_run_ids(tx)?;
    let mut verified = Vec::with_capacity(run_ids.len());
    for run_id in run_ids {
        let manifest = manifest(tx, &run_id)?;
        let metadata = run_metadata(tx, &run_id)?;
        let events = read_stream_tx(tx, &run_id, 1)?;
        verified.push(VerifiedRun {
            run_id,
            manifest,
            metadata,
            events,
        });
    }
    Ok(verified)
}

pub(crate) fn append_envelopes(
    client: &Mutex<PgClient>,
    config: &PgConfig,
    identity: &PgHandleIdentity,
    run_id: &str,
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
    colocated_coordination: bool,
) -> Result<(), StoreError> {
    crate::fence_epochs::append_fenced_envelopes(crate::fence_epochs::AppendEnvelopesReq {
        client,
        config,
        identity,
        run_id,
        expected_head,
        envelopes,
        colocated_coordination,
    })
}

pub(crate) fn append_envelopes_tx(
    tx: &mut PgClient,
    run_id: &str,
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    let manifest = read_manifest_query(tx, LOCK_RUN_MANIFEST_SQL, run_id)?;
    let (head_seq, head_hash) = load_verified_head(tx, run_id)?;
    validate_append_batch_bounded(
        tx,
        run_id,
        &manifest,
        (head_seq, &head_hash),
        expected_head,
        envelopes,
        BoundedAppendChecks {
            existing_terminal: load_terminal_status,
            first_started: load_first_started,
            marked_members: load_marked_members,
            existing_events: load_prior_seat_events,
        },
    )?;
    insert_events(tx, run_id, envelopes)?;
    if envelopes.first().is_some_and(|e| e.seq == 1) {
        let feature = encode_pg_text(started_feature_of(envelopes).unwrap_or(""));
        let created_at = encode_pg_text(&envelopes[0].recorded_at);
        tx.query(
            UPDATE_STARTED_META_SQL,
            &[
                Some(run_id),
                Some(created_at.as_ref()),
                Some(feature.as_ref()),
            ],
        )
        .map_err(PgError::into_store_error)?;
    }
    Ok(())
}

pub(crate) fn import_run_stream(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
    envelopes: &[EventEnvelope],
    arrival: Option<&brokkr_store::Arrival>,
) -> Result<(), StoreError> {
    validate_import_stream(run_id, manifest, envelopes)?;
    let (manifest_feature, _) = manifest_meta(manifest);
    let feature = started_feature_of(envelopes).unwrap_or(manifest_feature);
    let created_at = envelopes[0].recorded_at.as_str();
    client.in_transaction(
        |tx| {
            insert_run_row(tx, run_id, manifest, feature, created_at, None)?;
            if let Some(arrival) = arrival {
                let receipt = serde_json::to_string(arrival)?;
                tx.query(
                    "INSERT INTO brokkr_arrivals (run_id, receipt) VALUES ($1, $2)",
                    &[Some(run_id), Some(&receipt)],
                )
                .map_err(PgError::into_store_error)?;
            }
            insert_events(tx, run_id, envelopes)
        },
        PgError::into_store_error,
    )
}

pub(crate) fn arrival(
    client: &mut PgClient,
    run_id: &str,
) -> Result<Option<brokkr_store::Arrival>, StoreError> {
    if !crate::schema::table_exists(client, crate::schema::ARRIVALS)
        .map_err(PgError::into_store_error)?
    {
        ensure_run_exists(client, run_id)?;
        return Ok(None);
    }
    let sql = "SELECT a.receipt FROM brokkr_runs r LEFT JOIN brokkr_arrivals a ON r.run_id = a.run_id WHERE r.run_id = $1";
    let receipt = raw_run_text(client, sql, run_id)?;
    Ok(receipt.as_deref().map(serde_json::from_str).transpose()?)
}

fn with_fenced_read<T>(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Option<Result<T, StoreError>> {
    let empty = BTreeSet::new();
    let call = FenceCall {
        client,
        identity,
        run_id,
        routes: &empty,
        op: FenceOp::Read,
    };
    match try_with_active_tx(&call, f) {
        FenceDispatch::Handled(res) => Some(res),
        FenceDispatch::NoFence | FenceDispatch::Split { .. } => None,
    }
}

pub(crate) fn head(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
) -> Result<(u64, String), StoreError> {
    if let Some(res) = with_fenced_read(client, identity, run_id, |tx| {
        load_verified_head(tx, run_id)
    }) {
        return res;
    }
    crate::lock_client(client).in_transaction(
        |tx| load_verified_head(tx, run_id),
        PgError::into_store_error,
    )
}

pub(crate) fn read_stream(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
    from_seq: u64,
) -> Result<Vec<EventEnvelope>, StoreError> {
    if let Some(res) = with_fenced_read(client, identity, run_id, |tx| {
        read_stream_tx(tx, run_id, from_seq)
    }) {
        return res;
    }
    crate::lock_client(client).in_transaction(
        |tx| read_stream_tx(tx, run_id, from_seq),
        PgError::into_store_error,
    )
}

pub(crate) fn read_stream_tx(
    tx: &mut PgClient,
    run_id: &str,
    from_seq: u64,
) -> Result<Vec<EventEnvelope>, StoreError> {
    ensure_run_exists(tx, run_id)?;
    let events = load_verified_events(tx, run_id)?;
    Ok(events
        .into_iter()
        .filter(|event| event.seq >= from_seq)
        .collect())
}

pub(crate) fn manifest(client: &mut PgClient, run_id: &str) -> Result<Value, StoreError> {
    read_manifest_query(client, SELECT_RUN_MANIFEST_SQL, run_id)
}

pub(crate) fn manifest_port(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
) -> Result<Value, StoreError> {
    if let Some(res) = with_fenced_read(client, identity, run_id, |tx| manifest(tx, run_id)) {
        return res;
    }
    manifest(&mut crate::lock_client(client), run_id)
}

pub(crate) fn run_metadata_port(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
) -> Result<Option<RunMetadata>, StoreError> {
    if let Some(res) = with_fenced_read(client, identity, run_id, |tx| run_metadata(tx, run_id)) {
        return res;
    }
    run_metadata(&mut crate::lock_client(client), run_id)
}

pub(crate) fn run_metadata(
    client: &mut PgClient,
    run_id: &str,
) -> Result<Option<RunMetadata>, StoreError> {
    let row = query_run_row(client, SELECT_RUN_META_SQL, run_id)?;
    let feature = decode_pg_text(row.get_str(0).map_err(PgError::into_store_error)?)
        .map_err(PgError::into_store_error)?;
    let created_at = decode_pg_text(row.get_str(1).map_err(PgError::into_store_error)?)
        .map_err(PgError::into_store_error)?;
    let list_order = u64::try_from(row.get_i64(2).map_err(PgError::into_store_error)?).ok();
    Ok(Some(RunMetadata {
        feature,
        created_at,
        list_order,
    }))
}

pub(crate) fn run_claim_lease(
    client: &mut PgClient,
    run_id: &str,
) -> Result<Option<String>, StoreError> {
    read_nullable_run_text(client, SELECT_RUN_CLAIM_LEASE_SQL, run_id)
}

/// One nullable `TEXT` column of `run_id`'s row, as `sql` selects it by
/// run id: `None` for `NULL`, [`StoreError::RunNotFound`] for no row.
fn read_nullable_run_text(
    client: &mut PgClient,
    sql: &str,
    run_id: &str,
) -> Result<Option<String>, StoreError> {
    let raw = raw_run_text(client, sql, run_id)?;
    raw.as_deref()
        .map(decode_pg_text)
        .transpose()
        .map_err(PgError::into_store_error)
}

// JSON receipts already carry JSON escapes, unlike encoded text columns.
fn raw_run_text(
    client: &mut PgClient,
    sql: &str,
    run_id: &str,
) -> Result<Option<String>, StoreError> {
    let res = client
        .query(sql, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    let Some(row) = res.rows.first() else {
        return Err(StoreError::RunNotFound(run_id.to_string()));
    };
    Ok(row
        .get_opt_str(0)
        .map_err(PgError::into_store_error)?
        .map(str::to_owned))
}

/// The origin [`create_run_from`] recorded for `run_id`: `None` while the
/// column is `NULL`, and [`StoreError::RunNotFound`] for no such run.
pub(crate) fn run_origin_host(
    client: &mut PgClient,
    run_id: &str,
) -> Result<Option<String>, StoreError> {
    read_nullable_run_text(client, SELECT_RUN_ORIGIN_HOST_SQL, run_id)
}

pub(crate) fn list_run_ids(client: &mut PgClient) -> Result<Vec<String>, StoreError> {
    run_ids(client, LIST_RUN_IDS_SQL, &[])
}

pub(crate) fn find_run_by_claim_lease(
    client: &mut PgClient,
    lease: &str,
) -> Result<Vec<String>, StoreError> {
    let encoded = encode_pg_text(lease);
    run_ids(client, FIND_RUN_BY_CLAIM_LEASE_SQL, &[Some(&encoded)])
}

fn run_ids(
    client: &mut PgClient,
    sql: &str,
    params: &[Option<&str>],
) -> Result<Vec<String>, StoreError> {
    let res = client
        .query(sql, params)
        .map_err(PgError::into_store_error)?;
    res.rows
        .iter()
        .map(|row| {
            row.get_str(0)
                .map(str::to_owned)
                .map_err(PgError::into_store_error)
        })
        .collect()
}

/// Every first row qualifies independently of its derived types. Keep the
/// database's ordering as each run's conclusion follows its first row.
pub(crate) fn list_active_run_ids(client: &mut PgClient) -> Result<Vec<String>, StoreError> {
    let res = client
        .query(&ACTIVE_CANDIDATES_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let mut active = Vec::new();
    let mut previous_run = None;
    for row in &res.rows {
        let run = row.get_str(0).map_err(PgError::into_store_error)?;
        let first = previous_run != Some(run);
        let event = rows::decode_candidate(run, row, first)?;
        previous_run = Some(run);
        if first {
            verify_active_start(&event)?;
            active.push(run.to_owned());
        } else if terminal_event(event.event_type).is_some()
            && active.last().is_some_and(|id| id == run)
        {
            active.pop();
        }
    }
    Ok(active)
}

fn map_unique_run_error(run_id: &str, err: PgError) -> StoreError {
    if err.sqlstate() == Some(SQLSTATE_UNIQUE_VIOLATION) {
        StoreError::RunExists(run_id.to_string())
    } else {
        err.into_store_error()
    }
}

fn ensure_run_exists(tx: &mut PgClient, run_id: &str) -> Result<(), StoreError> {
    let res = tx
        .query(SELECT_RUN_EXISTS_SQL, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    if res.rows.is_empty() {
        return Err(StoreError::RunNotFound(run_id.to_string()));
    }
    Ok(())
}

fn insert_run_row(
    client: &mut PgClient,
    run_id: &str,
    manifest: &Value,
    feature: &str,
    created_at: &str,
    list_order: Option<i64>,
) -> Result<(), StoreError> {
    let manifest_json = serde_json::to_string(manifest)?;
    let manifest_jsonb = jsonb_param(manifest, &manifest_json);
    let feature_enc = encode_pg_text(feature);
    let created_enc = encode_pg_text(created_at);
    match list_order {
        None => client.query(
            INSERT_RUN_SQL,
            &[
                Some(run_id),
                manifest_jsonb,
                Some(manifest_json.as_str()),
                Some(feature_enc.as_ref()),
                Some(created_enc.as_ref()),
            ],
        ),
        Some(order) => {
            let order_str = order.to_string();
            client.query(
                INSERT_RUN_WITH_ORDER_SQL,
                &[
                    Some(run_id),
                    manifest_jsonb,
                    Some(manifest_json.as_str()),
                    Some(feature_enc.as_ref()),
                    Some(created_enc.as_ref()),
                    Some(order_str.as_str()),
                ],
            )
        }
    }
    .map_err(|err| map_unique_run_error(run_id, err))?;
    Ok(())
}

fn query_run_row(client: &mut PgClient, sql: &str, run_id: &str) -> Result<PgRow, StoreError> {
    let res = client
        .query(sql, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    res.rows
        .into_iter()
        .next()
        .ok_or_else(|| StoreError::RunNotFound(run_id.to_string()))
}

fn read_manifest_query(
    client: &mut PgClient,
    sql: &str,
    run_id: &str,
) -> Result<Value, StoreError> {
    let row = query_run_row(client, sql, run_id)?;
    let raw = row.get_str(0).map_err(PgError::into_store_error)?;
    let manifest: Value = serde_json::from_str(raw)?;
    validate_manifest(run_id, &manifest)?;
    Ok(manifest)
}

pub(crate) fn decode_envelope(
    run_id: &str,
    seq: i64,
    raw: &str,
) -> Result<EventEnvelope, StoreError> {
    serde_json::from_str(raw).map_err(|_| StoreError::Unparsed {
        run_id: run_id.to_string(),
        seq,
    })
}

fn load_verified_head(tx: &mut PgClient, run_id: &str) -> Result<(u64, String), StoreError> {
    let res = tx
        .query(SELECT_HEAD_SNAPSHOT_SQL, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    let Some(first) = res.rows.first() else {
        return Err(StoreError::RunNotFound(run_id.to_string()));
    };
    // Live `COUNT(*)` over `brokkr_events` is always non-negative (pinned by
    // `pg_head_snapshot_is_single_atomic_query_and_schema_matches_v3`).
    let count = first.get_i64(0).map_err(PgError::into_store_error)? as u64;
    if let Some(min_seq) = first
        .get_opt_i64(1)
        .map_err(PgError::into_store_error)?
        .filter(|seq| *seq < 1)
    {
        return Err(StoreError::RowBeforeChain {
            run_id: run_id.to_string(),
            seq: min_seq,
        });
    }
    let mut decoded = Vec::with_capacity(res.rows.len());
    for row in &res.rows {
        let Some(sql_seq) = row.get_opt_i64(2).map_err(PgError::into_store_error)? else {
            continue;
        };
        let sql_hash = row
            .get_str(3)
            .map_err(PgError::into_store_error)?
            .to_string();
        let raw_env = row.get_str(4).map_err(PgError::into_store_error)?;
        let envelope = decode_envelope(run_id, sql_seq, raw_env)?;
        decoded.push((sql_seq, sql_hash, envelope));
    }
    verify_decoded_head(run_id, count, &decoded)
}

fn load_terminal_status(tx: &mut PgClient, run_id: &str) -> Result<Option<Status>, StoreError> {
    let res = tx
        .query(SELECT_TERMINAL_EVENT_SQL.as_str(), &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    for row in &res.rows {
        let sql_seq = row.get_i64(0).map_err(PgError::into_store_error)?;
        let raw_env = row.get_str(1).map_err(PgError::into_store_error)?;
        let envelope = decode_envelope(run_id, sql_seq, raw_env)?;
        if let Some(status) = terminal_event(envelope.event_type) {
            return Ok(Some(status));
        }
    }
    Ok(None)
}

fn load_first_started(tx: &mut PgClient, run_id: &str) -> Result<FirstStarted, StoreError> {
    // Only invoked when `head_seq > 0` after `load_verified_head` proved
    // `1..=head_seq` is contiguous (`pg_head_and_append_refuse_missing_interior_row_and_broken_head_link`).
    let first = tx
        .query(SELECT_FIRST_EVENT_SQL, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    let raw_env = first.rows[0]
        .get_str(0)
        .map_err(PgError::into_store_error)?;
    let envelope = decode_envelope(run_id, 1, raw_env)?;
    let probe = first_started_of(&envelope);
    if probe != FirstStarted::None {
        return Ok(probe);
    }
    let later = tx
        .query(SELECT_FIRST_STARTED_SQL.as_str(), &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    for row in &later.rows {
        let sql_seq = row.get_i64(0).map_err(PgError::into_store_error)?;
        let raw_env = row.get_str(1).map_err(PgError::into_store_error)?;
        let envelope = decode_envelope(run_id, sql_seq, raw_env)?;
        let probe = first_started_of(&envelope);
        if probe != FirstStarted::None {
            return Ok(probe);
        }
    }
    Ok(FirstStarted::None)
}

fn collect_marked_rows(
    rows: &[PgRow],
    run_id: &str,
    attempts: &BTreeSet<&str>,
    marked: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<(), StoreError> {
    for row in rows {
        let sql_seq = row.get_i64(0).map_err(PgError::into_store_error)?;
        let raw_env = row.get_str(1).map_err(PgError::into_store_error)?;
        let envelope = decode_envelope(run_id, sql_seq, raw_env)?;
        record_marked_checkpoint(marked, envelope.event_type, &envelope.payload, attempts);
    }
    Ok(())
}

fn load_marked_members(
    tx: &mut PgClient,
    run_id: &str,
    attempts: &BTreeSet<&str>,
) -> Result<BTreeMap<String, BTreeSet<String>>, StoreError> {
    let mut marked = BTreeMap::new();
    for attempt in attempts {
        // PostgreSQL TEXT parameters reject raw `0x00` (SQLSTATE 22P05) and
        // JSONB cannot hold `\u0000`, so NUL-bearing attempts can only live
        // in `envelope IS NULL` rows scanned below.
        if attempt.contains('\0') {
            continue;
        }
        let res = tx
            .query(
                SELECT_CHECKPOINT_EVENTS_SQL.as_str(),
                &[Some(run_id), Some(*attempt)],
            )
            .map_err(PgError::into_store_error)?;
        collect_marked_rows(&res.rows, run_id, attempts, &mut marked)?;
    }
    let nul_rows = tx
        .query(SELECT_NUL_ENVELOPE_EVENTS_SQL, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    collect_marked_rows(&nul_rows.rows, run_id, attempts, &mut marked)?;
    Ok(marked)
}

fn load_verified_events(tx: &mut PgClient, run_id: &str) -> Result<Vec<EventEnvelope>, StoreError> {
    let res = tx
        .query(SELECT_EVENTS_SQL, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    let events = res
        .rows
        .iter()
        .map(|row| rows::decode_stream_row(run_id, row))
        .collect::<Result<Vec<_>, _>>()?;
    verify_chain_checked(run_id, (0, ZERO_HASH), &events)?;
    Ok(events)
}

fn load_prior_seat_events(
    tx: &mut PgClient,
    run_id: &str,
) -> Result<Vec<EventEnvelope>, StoreError> {
    let res = tx
        .query(&SELECT_SEAT_CANDIDATES_SQL, &[Some(run_id)])
        .map_err(PgError::into_store_error)?;
    res.rows
        .iter()
        .map(|row| rows::decode_candidate(run_id, row, false))
        .collect()
}
