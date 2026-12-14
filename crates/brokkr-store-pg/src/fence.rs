//! Active PostgreSQL route-fence transaction sharing (`#1463`).
//!
//! When a fenced append runs against a PostgreSQL database, the event,
//! projection, and cool-down writes targeting that same cluster, database, and
//! schema execute inside the fencing transaction on the fencing connection. If
//! the fencing connection dies before `COMMIT`, PostgreSQL rolls the writes
//! back with the fence instead of letting them commit outside its exclusion.

use std::cell::RefCell;
use std::sync::Arc;

use brokkr_store::StoreError;

use crate::error::PgError;
use crate::wire::{PgClient, PgRow};

pub(crate) const SELECT_DB_IDENTITY_SQL: &str = concat!(
    "SELECT (SELECT system_identifier::text FROM pg_control_system()), ",
    "(SELECT oid::text FROM pg_database WHERE datname = current_database()), ",
    "current_schema()",
);

/// Server-reported identity of the PostgreSQL cluster, database, and active
/// schema backing a store handle.
#[derive(PartialEq, Eq)]
pub(crate) struct PgDbIdentity {
    pub(crate) system_identifier: String,
    pub(crate) database_oid: String,
    pub(crate) schema: String,
}

impl PgDbIdentity {
    pub(crate) fn same_database(&self, other: &Self) -> bool {
        self.system_identifier == other.system_identifier && self.database_oid == other.database_oid
    }
}

pub(crate) fn parse_db_identity(rows: &[PgRow]) -> Result<PgDbIdentity, PgError> {
    let [row] = rows else {
        return Err(PgError::Protocol(format!(
            "expected exactly 1 database identity row, got {}",
            rows.len()
        )));
    };
    Ok(PgDbIdentity {
        system_identifier: row.get_str(0)?.to_string(),
        database_oid: row.get_str(1)?.to_string(),
        schema: row.get_str(2)?.to_string(),
    })
}

pub(crate) fn read_db_identity(client: &mut PgClient) -> Result<Arc<PgDbIdentity>, PgError> {
    let res = client.query(SELECT_DB_IDENTITY_SQL, &[])?;
    parse_db_identity(&res.rows).map(Arc::new)
}

struct ActiveFenceTx {
    identity: Arc<PgDbIdentity>,
    tx: PgClient,
}

thread_local! {
    static ACTIVE_FENCE_TXS: RefCell<Vec<ActiveFenceTx>> = const { RefCell::new(Vec::new()) };
}

pub(crate) struct ActiveFenceTxGuard<'a> {
    slot: &'a mut PgClient,
}

impl<'a> ActiveFenceTxGuard<'a> {
    pub(crate) fn enter(identity: Arc<PgDbIdentity>, slot: &'a mut PgClient) -> Self {
        let tx = std::mem::replace(slot, PgClient::closed_placeholder());
        ACTIVE_FENCE_TXS.with(|fences| {
            fences.borrow_mut().push(ActiveFenceTx { identity, tx });
        });
        Self { slot }
    }
}

impl Drop for ActiveFenceTxGuard<'_> {
    fn drop(&mut self) {
        let active = ACTIVE_FENCE_TXS.with(|fences| {
            fences
                .borrow_mut()
                .pop()
                .expect("active fence transaction balanced on drop")
        });
        *self.slot = active.tx;
    }
}

/// Run `f` on the active fencing transaction for this thread if one matches
/// `identity` (same cluster, database, and schema).
fn find_active_tx_index(fences: &[ActiveFenceTx], identity: &PgDbIdentity) -> Option<usize> {
    fences
        .iter()
        .rposition(|fence| *fence.identity == *identity)
}

pub(crate) fn try_with_active_tx<T>(
    identity: &PgDbIdentity,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Option<Result<T, StoreError>> {
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        let idx = find_active_tx_index(&guard, identity)?;
        Some(f(&mut guard[idx].tx))
    })
}

/// Refuse a co-located append when this thread already holds an active fence on
/// the same PostgreSQL database under a different schema. Advisory locks are
/// database-wide, so a separate connection could self-deadlock on the fence's
/// route lock while the fencing connection targets a different schema.
pub(crate) fn check_fenced_schema_conflict(identity: &PgDbIdentity) -> Result<(), StoreError> {
    ACTIVE_FENCE_TXS.with(|fences| {
        if let Some(conflict) = fences
            .borrow()
            .iter()
            .rev()
            .find(|fence| fence.identity.same_database(identity))
        {
            return Err(PgError::IncompatibleSchema(format!(
                "fenced append cannot share database {} across schemas '{}' and '{}'",
                identity.database_oid, conflict.identity.schema, identity.schema
            ))
            .into_store_error());
        }
        Ok(())
    })
}
