//! The kept page rows (decision 0089 over the ports of decision 0128): one
//! row per run beside the head it was folded at, in an additive table, so a
//! listing reads the runs' rows and never their events. A row is handed out
//! only at its run's own head in the event log: a run any writer appended
//! to since, an older build's included, is handed out without one.

use brokkr_core::page::{Kept, KEPT_FORMAT};
use brokkr_store::ports::{KeptAsk, KeptRow, ListedRun};
use brokkr_store::StoreError;

use crate::error::PgError;
use crate::schema::{table_exists, KEPT_RUNS};
use crate::wire::{PgClient, PgRow};

/// Bound the candidate ids before looking up kept rows. The count and
/// page share a snapshot, including on stores without a kept table.
pub(crate) fn run_ids_after(
    client: &mut PgClient,
    after: &str,
    limit: u32,
) -> Result<(Vec<String>, u64), StoreError> {
    let sql = r#"SELECT run_id, (SELECT count(*) FROM brokkr_runs WHERE run_id COLLATE "C" > $1) FROM brokkr_runs
        WHERE run_id COLLATE "C" > $1 ORDER BY run_id COLLATE "C" LIMIT $2::bigint"#;
    let found = client
        .query(sql, &[Some(after), Some(&limit.to_string())])
        .map_err(PgError::into_store_error)?;
    let mut ids = Vec::with_capacity(found.rows.len());
    let mut count = 0;
    for row in &found.rows {
        ids.push(
            row.get_str(0)
                .map_err(PgError::into_store_error)?
                .to_owned(),
        );
        count = row.get_i64(1).map_err(PgError::into_store_error)?;
    }
    let remaining = (count as u64).saturating_sub(ids.len() as u64);
    Ok((ids, remaining))
}

/// Maximum bytes of a single fleet summary, apart from its wait envelope.
pub(crate) const FLEET_ROW_BYTES: usize = 64 * 1024;
/// Maximum bytes of the projected wait event on the fleet wire.
pub(crate) const FLEET_WAIT_BYTES: usize = 16 * 1024;

/// The runs at their heads in the event log, and what is kept of each at
/// that head: one descent of the event key per run.
fn listed_sql(ask: &KeptAsk) -> String {
    let named = " WHERE r.run_id IN (SELECT jsonb_array_elements_text($2::jsonb))";
    // Older writers stored whole stamps in both columns. Bound the join
    // itself so an oversized row takes the ordinary missing-summary path.
    let fleet = format!(" AND octet_length(k.row_json) <= {FLEET_ROW_BYTES}{named}");
    let (kept, filter) = match ask {
        KeptAsk::HeadsOf(_) => {
            return "SELECT r.run_id, h.seq, h.event_hash FROM brokkr_runs r
            LEFT JOIN LATERAL (SELECT seq, event_hash FROM brokkr_events
                WHERE run_id = r.run_id ORDER BY seq DESC LIMIT 1) h ON true
            WHERE r.run_id IN (SELECT jsonb_array_elements_text($1::jsonb))"
                .into()
        }
        KeptAsk::Rows => ("row_json", ""),
        KeptAsk::FleetOf(_) => ("row_json", fleet.as_str()),
        KeptAsk::Whole => ("kept_json", ""),
        KeptAsk::WholeOf(_) => ("kept_json", named),
    };
    // JSONB only selects candidates. Extract JSON tokens from the compact
    // canonical text: JSONB would expand exponent numbers into integers
    // and add separator spaces. Escape NUL reversibly for the JSON reader.
    // Only an absent wait is SQL NULL. If the index names waits but the
    // canonical envelope lacks them, return '' to require a verified fold.
    let wait = if matches!(ask, KeptAsk::FleetOf(_)) {
        format!(
            r#", CASE WHEN k.folded_seq IS NOT NULL AND (h.envelope->'payload'->'waits' IS NOT NULL
            OR (h.envelope IS NULL AND strpos(h.envelope_json, '"waits"') > 0))
            THEN (
                WITH source AS (
                    SELECT replace(replace(h.envelope_json,
                        '\u0001', '\u00011'), '\u0000', '\u00010')::json AS event
                ), compact AS (
                    SELECT CASE
                        WHEN h.envelope IS NULL AND event->'payload'->'waits' IS NULL THEN NULL
                        WHEN json_typeof(event->'event_id') = 'string'
                            AND json_typeof(event->'recorded_at') = 'string'
                            AND json_typeof(event->'previous_hash') = 'string'
                            AND json_typeof(event->'correlation_id') = 'string'
                        THEN coalesce(
                            '{{"run_id":' || (event->'run_id')::text ||
                            ',"seq":' || (event->'seq')::text ||
                            ',"event_hash":' || (event->'event_hash')::text ||
                            ',"type":' || (event->'type')::text ||
                            ',"event_schema_version":' || (event->'event_schema_version')::text ||
                            ',"event_id":"","correlation_id":"","causation_id":null,"recorded_at":"","previous_hash":"",' ||
                            '"payload":{{"waits":' || (event->'payload'->'waits')::text ||
                            CASE WHEN event->'payload'->'refused' IS NOT NULL THEN ',"refused":true' ELSE '' END ||
                            '}}}}', '')
                        ELSE '' END AS projection FROM source
                ), restored AS (
                    SELECT replace(replace(projection, '\u00010', '\u0000'), '\u00011', '\u0001') AS body
                    FROM compact
                )
                SELECT CASE WHEN octet_length(body) > {FLEET_WAIT_BYTES} THEN '' ELSE body END FROM restored
            ) END"#
        )
    } else {
        String::new()
    };
    format!(
        "SELECT r.run_id, k.{kept}, k.folded_seq, k.folded_hash{wait} FROM brokkr_runs r
         LEFT JOIN LATERAL (SELECT e.seq, e.event_hash, e.envelope, e.envelope_json FROM brokkr_events e
             WHERE e.run_id = r.run_id ORDER BY e.seq DESC LIMIT 1) h ON true
         LEFT JOIN brokkr_kept_runs k ON k.run_id = r.run_id AND k.format = $1::bigint
             AND k.folded_seq = h.seq AND k.folded_hash = h.event_hash{filter}"
    )
}

/// The event log's table, which [`listed`] holds each row against.
const EVENTS: &str = "brokkr_events";
/// A row never gives way to one folded at an earlier head.
const KEEP_SQL: &str = "INSERT INTO brokkr_kept_runs
        (run_id, format, folded_seq, folded_hash, row_json, kept_json)
     VALUES ($1, $2::bigint, $3::bigint, $4, $5, $6)
     ON CONFLICT (run_id) DO UPDATE SET
         format = EXCLUDED.format,
         folded_seq = EXCLUDED.folded_seq,
         folded_hash = EXCLUDED.folded_hash,
         row_json = EXCLUDED.row_json,
         kept_json = EXCLUDED.kept_json
     WHERE brokkr_kept_runs.format <> EXCLUDED.format
         OR brokkr_kept_runs.folded_seq <= EXCLUDED.folded_seq";

/// The runs `ask` names, or `None` where the database has no table of kept
/// rows yet, for a reader creates none, or where the log a row is held
/// against is another database's or schema's (split stores). A heads-only
/// recheck needs just the event log.
pub(crate) fn listed(
    client: &mut PgClient,
    ask: &KeptAsk,
) -> Result<Option<Vec<ListedRun>>, StoreError> {
    let mut exists = |table| table_exists(client, table).map_err(PgError::into_store_error);
    if !exists(EVENTS)? || (!matches!(ask, KeptAsk::HeadsOf(_)) && !exists(KEPT_RUNS)?) {
        return Ok(None);
    }
    read_rows(client, ask).map(Some)
}

fn read_rows(client: &mut PgClient, ask: &KeptAsk) -> Result<Vec<ListedRun>, StoreError> {
    let named = match ask {
        KeptAsk::Rows | KeptAsk::Whole => None,
        KeptAsk::FleetOf(run_ids) | KeptAsk::HeadsOf(run_ids) | KeptAsk::WholeOf(run_ids) => {
            Some(serde_json::to_string(run_ids)?)
        }
    };
    let format = KEPT_FORMAT.to_string();
    let params: Vec<Option<&str>> = (!matches!(ask, KeptAsk::HeadsOf(_)))
        .then_some(format.as_str())
        .into_iter()
        .chain(named.as_deref())
        .map(Some)
        .collect();
    let result = client.query(&listed_sql(ask), &params);
    let code = result.as_ref().err().and_then(PgError::sqlstate);
    if let (KeptAsk::FleetOf(ids), Some("22P02")) = (ask, code) {
        return isolate_invalid_json(client, ids);
    }
    let found = result.map_err(PgError::into_store_error)?;
    found
        .rows
        .iter()
        .map(|row| listed_of(row, ask))
        .collect::<Result<_, _>>()
        .map_err(PgError::into_store_error)
}

/// PostgreSQL before 16 has no safe input cast. Bisect only on invalid
/// JSON so a damaged head loses its summary without losing its neighbours.
fn isolate_invalid_json(
    client: &mut PgClient,
    ids: &[String],
) -> Result<Vec<ListedRun>, StoreError> {
    if ids.len() <= 1 {
        return Ok(ids
            .iter()
            .map(|id| ListedRun {
                run_id: id.clone(),
                kept: None,
            })
            .collect());
    }
    let (left, right) = ids.split_at(ids.len() / 2);
    let mut runs = read_rows(client, &KeptAsk::FleetOf(left.to_vec()))?;
    runs.extend(read_rows(client, &KeptAsk::FleetOf(right.to_vec()))?);
    Ok(runs)
}

fn listed_of(row: &PgRow, ask: &KeptAsk) -> Result<ListedRun, PgError> {
    // A value that does not read is one that is not kept: the run is read
    // from its events instead.
    let indexed = || Ok::<_, PgError>((row.get_i64(2)? as u64, row.get_str(3)?.to_owned()));
    let kept = match (ask, row.get_opt_str(1)?) {
        (KeptAsk::HeadsOf(_), _) => Some(KeptRow::Head(
            row.get_opt_i64(1)?.unwrap_or(0) as u64,
            row.get_opt_str(2)?
                .unwrap_or(brokkr_core::canonical::ZERO_HASH)
                .to_owned(),
        )),
        (KeptAsk::Rows | KeptAsk::FleetOf(_) | KeptAsk::Whole | KeptAsk::WholeOf(_), None) => None,
        (KeptAsk::Rows | KeptAsk::FleetOf(_), Some(text)) => {
            let indexed = indexed()?;
            let brief = serde_json::from_str::<Box<brokkr_core::page::Row>>(text)
                .ok()
                .filter(|row| row.folded == indexed);
            if matches!(ask, KeptAsk::FleetOf(_)) {
                let wait = row.get_opt_str(4)?.map(serde_json::from_str).transpose();
                brief
                    .zip(wait.ok())
                    .map(|(row, head)| KeptRow::Fleet(row, indexed, head))
            } else {
                brief.map(KeptRow::Row)
            }
        }
        (KeptAsk::Whole | KeptAsk::WholeOf(_), Some(text)) => {
            let indexed = indexed()?;
            serde_json::from_str::<Box<Kept>>(text)
                .ok()
                .filter(|kept| kept.row.folded == indexed)
                .map(KeptRow::Whole)
        }
    };
    Ok(ListedRun {
        run_id: row.get_str(0)?.to_string(),
        kept,
    })
}

/// Keep `kept` for its run, unless one folded further is kept already.
pub(crate) fn keep(client: &mut PgClient, kept: &Kept) -> Result<(), StoreError> {
    let (seq, hash) = &kept.row.folded;
    let mut row = kept.row.clone();
    row.compact();
    let row_json = serde_json::to_string(&row)?;
    let kept_json = serde_json::to_string(kept)?;
    let (format, seq) = (KEPT_FORMAT.to_string(), seq.to_string());
    let params = [&kept.row.run_id, &format, &seq, hash, &row_json, &kept_json];
    client
        .query(KEEP_SQL, &params.map(|value| Some(value.as_str())))
        .map_err(PgError::into_store_error)?;
    Ok(())
}
