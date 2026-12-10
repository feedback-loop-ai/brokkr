//! Schema version 5 (decision 0152 rulings 1 and 4): each queue entry's
//! realm, read once from its launch by [`brokkr_store::realm_of_payload`],
//! and its claim mark, the rising number a claim writes so a realm's turn
//! survives a reclaim, as the SQLite journal's `claim` commands do.

use brokkr_store::realm_of_payload;

use super::{decode_pg_text, encode_pg_text, SchemaKind};
use crate::wire::PgClient;
use crate::PgError;

/// The index a realm's walk of its pending entries reads.
pub(super) const REALM_INDEX: &str = "CREATE INDEX IF NOT EXISTS brokkr_queue_entries_realm_idx
            ON brokkr_queue_entries (realm, status, priority DESC, id ASC)";

/// The index a claim's next mark and a realm's latest claim read.
pub(super) const CLAIM_MARK_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS brokkr_queue_entries_claim_mark_idx
            ON brokkr_queue_entries (claim_mark)";

const ADD_REALM_SQL: &str = "ALTER TABLE brokkr_queue_entries ADD COLUMN IF NOT EXISTS realm TEXT";
const ADD_CLAIM_MARK_SQL: &str =
    "ALTER TABLE brokkr_queue_entries ADD COLUMN IF NOT EXISTS claim_mark BIGINT";
const UNFILLED_SQL: &str =
    "SELECT id, payload FROM brokkr_queue_entries WHERE realm IS NULL ORDER BY id ASC";
const FILL_SQL: &str = "UPDATE brokkr_queue_entries SET realm = $2 WHERE id = $1::bigint";

/// Version 5's step for `kind`: the coordination component gains both
/// columns and each entry an older version queued gains the realm its
/// launch selected; the other components hold nothing it adds.
pub(super) fn v4_to_v5(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    match kind {
        SchemaKind::Coordination => {
            tx.query(ADD_REALM_SQL, &[])?;
            tx.query(ADD_CLAIM_MARK_SQL, &[])?;
            fill(tx)
        }
        SchemaKind::EventLog | SchemaKind::Projection => Ok(()),
    }
}

/// Write each unfilled entry's realm, where its launch selected one, kept
/// as every queue text is ([`encode_pg_text`]).
fn fill(tx: &mut PgClient) -> Result<(), PgError> {
    let unfilled = tx.query(UNFILLED_SQL, &[])?;
    for row in &unfilled.rows {
        let id = row.get_i64(0)?.to_string();
        let payload = decode_pg_text(row.get_str(1)?)?;
        if let Some(realm) = realm_of_payload(&payload) {
            let realm = encode_pg_text(&realm);
            tx.query(FILL_SQL, &[Some(id.as_str()), Some(realm.as_ref())])?;
        }
    }
    Ok(())
}
