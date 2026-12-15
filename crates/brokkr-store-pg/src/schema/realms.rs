//! Schema version 5 (decision 0152 rulings 1 and 4): each queue entry's
//! realm, read once from its launch by [`brokkr_store::realm_of_payload`],
//! and its claim mark, the rising number a claim writes so a realm's turn
//! survives a reclaim, as the SQLite journal's `claim` commands do.

use brokkr_core::realms::{is_name, Boundary};
use brokkr_store::realm_of_payload;
use serde::Deserialize;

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
pub(crate) const UNFILLED_SQL: &str = "SELECT e.id, e.payload, latest.payload, original.finding
    FROM brokkr_queue_entries e
    LEFT JOIN LATERAL (
        SELECT payload FROM brokkr_queue_repins WHERE entry_id = e.id ORDER BY seq DESC LIMIT 1
    ) latest ON TRUE
    LEFT JOIN LATERAL (
        SELECT operator, reason, recorded_at FROM brokkr_queue_repins
        WHERE entry_id = e.id ORDER BY seq ASC LIMIT 1
    ) first_pin ON TRUE
    LEFT JOIN LATERAL (
        SELECT finding FROM brokkr_queue_latches WHERE entry_id = e.id
          AND released_at = first_pin.recorded_at
          AND released_by = first_pin.operator AND released_reason = first_pin.reason
        ORDER BY seq ASC LIMIT 1
    ) original ON TRUE
    WHERE e.realm IS NULL ORDER BY e.id ASC";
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
/// as every queue text is ([`encode_pg_text`]). The active payload's realm
/// is validated on every row, including rows overwritten by a version 4
/// re-pin, while placement uses the original selection.
fn fill(tx: &mut PgClient) -> Result<(), PgError> {
    let unfilled = tx.query(UNFILLED_SQL, &[])?;
    for row in &unfilled.rows {
        let id = row.get_i64(0)?.to_string();
        let payload = row.get_str(1)?;
        let active = realm_of_payload(&decode_pg_text(payload)?)
            .map_err(|error| PgError::IncompatibleSchema(error.to_string()))?;
        let realm = if row.get_opt_str(2)? == Some(payload) {
            original_realm(&id, row.get_opt_str(3)?)?
        } else {
            active
        };
        if let Some(realm) = realm {
            let realm = encode_pg_text(&realm);
            tx.query(FILL_SQL, &[Some(id.as_str()), Some(realm.as_ref())])?;
        }
    }
    Ok(())
}

// The version 4 latch, matching the closed `realm-drift/v1` schema so
// unreadable evidence or an absent `was` field is refused rather than
// absorbed into a fallback placement.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyFinding {
    encoding: FindingEncoding,
    realm: String,
    differences: Vec<LegacyDifference>,
    #[serde(default, rename = "on_disk")]
    _on_disk: Option<String>,
}

#[derive(Deserialize)]
enum FindingEncoding {
    #[serde(rename = "realm-drift/v1")]
    V1,
}

/// A `realm` difference's required `was` field: keeps an absent field (a
/// deserialization error) apart from an explicit JSON `null` (no-realm queue).
#[derive(Deserialize)]
#[serde(untagged)]
enum SelectedRealm {
    Named(String),
    Unmapped(()),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum LegacyDifference {
    Realm {
        was: SelectedRealm,
        #[serde(rename = "now")]
        _now: Option<String>,
    },
    Map {
        #[serde(rename = "was")]
        _was: String,
        #[serde(rename = "now")]
        _now: Option<String>,
    },
    GrantAdded(String),
    GrantRemoved(String),
    GrantChanged(String),
    Boundary {
        #[serde(rename = "was")]
        _was: Boundary,
        #[serde(rename = "now")]
        _now: Boundary,
    },
    House,
    Dialect,
}

impl LegacyDifference {
    fn original_realm(self) -> Option<Option<String>> {
        match self {
            Self::Realm { was, .. } => Some(match was {
                SelectedRealm::Named(name) => Some(name),
                SelectedRealm::Unmapped(()) => None,
            }),
            Self::GrantAdded(_name) | Self::GrantRemoved(_name) | Self::GrantChanged(_name) => None,
            Self::Map { .. } | Self::Boundary { .. } | Self::House | Self::Dialect => None,
        }
    }
}

/// Version 4 overwrote the launch on a repin. The latch released by the
/// first repin records the selection it overwrote. If the release
/// attribution repeats, its earliest latch still precedes later pins.
/// Refuse an unwitnessed overwrite or unreadable evidence rather than
/// placing an entry in the replacement or no-realm queue.
fn original_realm(id: &str, finding: Option<&str>) -> Result<Option<String>, PgError> {
    let unknown = || {
        PgError::IncompatibleSchema(format!(
            "queue entry {id}: original realm unavailable after a version 4 re-pin"
        ))
    };
    let finding = decode_pg_text(finding.ok_or_else(unknown)?)?;
    let LegacyFinding {
        encoding: FindingEncoding::V1,
        realm,
        differences,
        ..
    } = serde_json::from_str(&finding).map_err(|_| unknown())?;
    if differences.is_empty() {
        return Err(unknown());
    }
    let mut realm_differences = differences
        .into_iter()
        .filter_map(LegacyDifference::original_realm);
    let original = match realm_differences.next() {
        Some(selection) => {
            if realm_differences.next().is_some() {
                return Err(unknown());
            }
            selection
        }
        None => (!realm.is_empty()).then_some(realm),
    };
    if original.as_deref().is_some_and(|realm| !is_name(realm)) {
        return Err(unknown());
    }
    Ok(original)
}
