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

/// The runs at their heads in the event log, and what is kept of each at
/// that head: one descent of the event key per run, none of its events.
fn listed_sql(ask: &KeptAsk) -> String {
    let (kept, named) = match ask {
        KeptAsk::Rows => ("row_json", ""),
        KeptAsk::Whole => ("kept_json", ""),
        KeptAsk::WholeOf(_) => (
            "kept_json",
            " WHERE r.run_id IN (SELECT jsonb_array_elements_text($2::jsonb))",
        ),
    };
    format!(
        "SELECT r.run_id, k.{kept} FROM brokkr_runs r
         LEFT JOIN LATERAL (SELECT e.seq, e.event_hash FROM brokkr_events e
             WHERE e.run_id = r.run_id ORDER BY e.seq DESC LIMIT 1) h ON true
         LEFT JOIN brokkr_kept_runs k ON k.run_id = r.run_id AND k.format = $1::bigint
             AND k.folded_seq = h.seq AND k.folded_hash = h.event_hash{named}"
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
/// against is another database's or schema's (split stores).
pub(crate) fn listed(
    client: &mut PgClient,
    ask: &KeptAsk,
) -> Result<Option<Vec<ListedRun>>, StoreError> {
    let named = match ask {
        KeptAsk::Rows | KeptAsk::Whole => None,
        KeptAsk::WholeOf(run_ids) => Some(serde_json::to_string(run_ids)?),
    };
    let format = KEPT_FORMAT.to_string();
    let params: Vec<Option<&str>> = std::iter::once(Some(format.as_str()))
        .chain(named.as_deref().map(Some))
        .collect();
    let read = |client: &mut PgClient| -> Result<Option<Vec<ListedRun>>, PgError> {
        if !table_exists(client, KEPT_RUNS)? || !table_exists(client, EVENTS)? {
            return Ok(None);
        }
        let found = client.query(&listed_sql(ask), &params)?;
        let listed = found.rows.iter().map(|row| listed_of(row, ask));
        listed.collect::<Result<_, _>>().map(Some)
    };
    read(client).map_err(PgError::into_store_error)
}

fn listed_of(row: &PgRow, ask: &KeptAsk) -> Result<ListedRun, PgError> {
    // A value that does not read is one that is not kept: the run is read
    // from its events instead.
    let kept = row.get_opt_str(1)?.and_then(|text| match ask {
        KeptAsk::Rows => serde_json::from_str(text).ok().map(KeptRow::Row),
        KeptAsk::Whole | KeptAsk::WholeOf(_) => serde_json::from_str(text).ok().map(KeptRow::Whole),
    });
    Ok(ListedRun {
        run_id: row.get_str(0)?.to_string(),
        kept,
    })
}

/// Keep `kept` for its run, unless one folded further is kept already.
pub(crate) fn keep(client: &mut PgClient, kept: &Kept) -> Result<(), StoreError> {
    let (seq, hash) = &kept.row.folded;
    let row_json = serde_json::to_string(&kept.row)?;
    let kept_json = serde_json::to_string(kept)?;
    let (format, seq) = (KEPT_FORMAT.to_string(), seq.to_string());
    let params = [&kept.row.run_id, &format, &seq, hash, &row_json, &kept_json];
    client
        .query(KEEP_SQL, &params.map(|value| Some(value.as_str())))
        .map_err(PgError::into_store_error)?;
    Ok(())
}
