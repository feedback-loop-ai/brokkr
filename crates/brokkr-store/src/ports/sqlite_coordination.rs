//! Isolated [`SqliteCoordinationStore`] implementation of [`CoordinationStore`]
//! with idempotent provider cooldown catch-up (decision 0128 rulings 3–4,
//! Slice 2).
//!
//! Stores dispatcher queue and provider cooldown state in a standalone SQLite
//! WAL database (such as `queue.db`), completely isolated from event logs and
//! read-model projections, reusing [`crate::queue`] schema, validation, and
//! SQL helpers directly.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use brokkr_core::envelope::EventEnvelope;
use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::{
    damage, patiently, queue, Attribution, Cooldown, Damage, EntryId, NewEntry, QueueEntry,
    StoreError, BUSY_TIMEOUT,
};

use super::sqlite_schema::{read_user_version, ExpectedSchema, SchemaMatch};
use super::{
    extract_cooldowns, normalize_storage_path, open_standalone_store, parse_clock,
    read_verified_log, reject_non_regular_file, reject_symlink, sqlite_sidecar_path,
    validate_cooldown_envelopes, ClaimOutcome, ClaimRequest, CooldownBatch, CoordinationStore,
    EventLog, Judge,
};

const META_DDL: &str = "CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);";
const MONOLITH_META_SQL: &str = "SELECT COUNT(*) FROM meta WHERE key = 'database_schema'";

static EXPECTED_COORDINATION_SCHEMA: LazyLock<ExpectedSchema> = LazyLock::new(|| {
    ExpectedSchema::from_initializer(|conn| {
        conn.execute_batch(META_DDL)
            .expect("canonical coordination meta DDL");
        queue::migrate_queue(conn).expect("canonical coordination queue migration");
    })
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CoordinationSchemaState {
    Fresh,
    Ready,
}

/// Standalone SQLite [`CoordinationStore`] (e.g. `queue.db`), isolated from
/// event logs and projections.
pub struct SqliteCoordinationStore {
    conn: Connection,
    path: PathBuf,
    patience: std::time::Duration,
}

impl SqliteCoordinationStore {
    /// Open (creating if absent) an isolated SQLite coordination database at
    /// `path` in WAL mode with `busy_timeout`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let (conn, owned) = open_standalone_store(
            path.as_ref(),
            "coordination_migrate",
            |conn, normalized| {
                let _ = inspect_coordination_schema(conn, normalized)?;
                Ok(())
            },
            |conn| {
                conn.pragma_update(None, "foreign_keys", "OFF")?;
                Ok(())
            },
            ensure_schema,
        )?;
        Ok(Self {
            conn,
            path: owned,
            patience: BUSY_TIMEOUT,
        })
    }

    /// Read active provider cooldowns from an existing SQLite coordination
    /// database strictly untouched in read-only mode.
    pub fn active_cooldowns_read_only(
        path: impl AsRef<Path>,
        now: &str,
    ) -> Result<Vec<Cooldown>, StoreError> {
        let parsed = parse_clock(now)?;
        let normalized = normalize_storage_path(path.as_ref())?;
        read_only_coordination(&normalized, "cooldowns_in_force", |tx, state| {
            require_ready_coordination_schema(&normalized, state)?;
            queue::cooldowns_in_force_conn(tx, parsed)
        })
        .map_err(|err| damage::classified(&normalized, err))
    }

    /// Read the queue in dispatch order from an existing SQLite coordination
    /// database strictly untouched in read-only mode.
    pub fn list_queue_read_only(path: impl AsRef<Path>) -> Result<Vec<QueueEntry>, StoreError> {
        let normalized = normalize_storage_path(path.as_ref())?;
        read_only_coordination(&normalized, "queue_list", |tx, state| {
            require_ready_coordination_schema(&normalized, state)?;
            queue::list_in_tx(tx, &mut || {})
        })
        .map_err(|err| damage::classified(&normalized, err))
    }

    /// Inspect an existing SQLite coordination database strictly untouched in
    /// read-only mode, decoding both queue entries and active cooldowns at `now`
    /// and returning `(queued_count, active_cooldown_count)`.
    pub fn inspect_coordination_read_only(
        path: impl AsRef<Path>,
        now: &str,
    ) -> Result<(usize, usize), StoreError> {
        let parsed = parse_clock(now)?;
        let normalized = normalize_storage_path(path.as_ref())?;
        read_only_coordination(&normalized, "coordination_inspect", |tx, state| {
            require_ready_coordination_schema(&normalized, state)?;
            let queued = queue::list_in_tx(tx, &mut || {})?;
            let cooldowns = queue::cooldowns_in_force_conn(tx, parsed)?;
            Ok((queued.len(), cooldowns.len()))
        })
        .map_err(|err| damage::classified(&normalized, err))
    }

    /// Return the path to this coordination database file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Derive and idempotently persist provider cooldowns from committed
    /// `envelopes` belonging to `run_id`, returning the count of newly
    /// recorded cooldown rows (decision 0128 ruling 3).
    ///
    /// Re-applying the same envelopes is a no-op (`Ok(0)`) because cooldown
    /// rows are deduplicated on `(run_id, event_seq, site, rounds)` without
    /// requiring two-phase commit across storage engines; conflicting fields
    /// for the same key fail closed with [`StoreError::DivergentEventLog`].
    pub fn apply_cooldowns(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<u64, StoreError> {
        crate::import::recordable(run_id)?;
        validate_cooldown_envelopes(run_id, envelopes)?;
        let derived = extract_cooldowns(envelopes)?;
        patiently("apply_cooldowns", self.patience, &self.path, || {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            let inserted = apply_derived(&tx, run_id, &derived)?;
            tx.commit()?;
            Ok(inserted)
        })
    }

    /// Scan every verified run in `log` and idempotently catch up provider
    /// cooldowns across the entire event log, returning the count of newly
    /// recorded cooldown rows (decision 0128 ruling 3).
    pub fn sync_cooldowns_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        let verified = read_verified_log(log)?;
        patiently("sync_cooldowns", self.patience, &self.path, || {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            let mut inserted = 0u64;
            for run in &verified {
                let derived = extract_cooldowns(&run.events)?;
                inserted += apply_derived(&tx, &run.run_id, &derived)?;
            }
            tx.commit()?;
            Ok(inserted)
        })
    }
}

fn apply_derived(
    tx: &Connection,
    run_id: &str,
    derived: &[CooldownBatch<'_>],
) -> Result<u64, StoreError> {
    let mut inserted = 0u64;
    for (seq, recorded_at, rows) in derived {
        inserted += queue::insert_cooldowns_idempotent(tx, run_id, *seq, recorded_at, rows)?;
    }
    Ok(inserted)
}

pub(super) fn read_only_coordination<T>(
    normalized: &Path,
    op: &'static str,
    mut f: impl FnMut(&Transaction<'_>, CoordinationSchemaState) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let _ = reject_non_regular_file(normalized)?;
    let _ = reject_symlink(&sqlite_sidecar_path(normalized, "-wal"))?;
    let _ = reject_symlink(&sqlite_sidecar_path(normalized, "-shm"))?;
    crate::untouched::read_connection_untouched(normalized, |conn| {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        patiently(op, BUSY_TIMEOUT, normalized, || {
            let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Deferred)?;
            let state = inspect_coordination_schema(&tx, normalized)?;
            let out = f(&tx, state)?;
            tx.commit()?;
            Ok(out)
        })
    })
}

fn require_ready_coordination_schema(
    normalized: &Path,
    state: CoordinationSchemaState,
) -> Result<(), StoreError> {
    match state {
        CoordinationSchemaState::Ready => Ok(()),
        CoordinationSchemaState::Fresh => Err(StoreError::Damaged {
            journal: normalized.to_path_buf(),
            damage: Damage::NoSchema,
        }),
    }
}

fn foreign_coordination_db(path: &Path) -> StoreError {
    StoreError::ForeignDatabase {
        path: path.to_path_buf(),
        expected: "coordination store",
    }
}

fn inspect_coordination_schema(
    conn: &Connection,
    path: &Path,
) -> Result<CoordinationSchemaState, StoreError> {
    let user_version = read_user_version(conn)?;
    if user_version != 0 || queue::has_foreign_queue_triggers(conn)? {
        return Err(foreign_coordination_db(path));
    }
    match EXPECTED_COORDINATION_SCHEMA.matches(conn)? {
        SchemaMatch::Empty => Ok(CoordinationSchemaState::Fresh),
        SchemaMatch::Foreign => Err(foreign_coordination_db(path)),
        SchemaMatch::Exact => {
            let monolith_meta: i64 = conn.query_row(MONOLITH_META_SQL, [], |row| row.get(0))?;
            if monolith_meta > 0 || queue::queue_schema(conn)? != Some(queue::QUEUE_SCHEMA) {
                return Err(foreign_coordination_db(path));
            }
            Ok(CoordinationSchemaState::Ready)
        }
    }
}

fn ensure_schema(conn: &Connection, path: &Path) -> Result<(), StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if inspect_coordination_schema(&tx, path)? == CoordinationSchemaState::Fresh {
        tx.execute_batch(META_DDL)?;
        queue::migrate_queue(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

impl CoordinationStore for SqliteCoordinationStore {
    fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
        let _ = parse_clock(now)?;
        let by = Attribution {
            operator: "port",
            reason: "enqueue",
        };
        patiently("queue_add", self.patience, &self.path, || {
            queue::add_at(&self.conn, *entry, by, now)
        })
    }

    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        patiently("queue_list", self.patience, &self.path, || {
            queue::list_once(&self.conn, &mut || {})
        })
    }

    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        let parsed = parse_clock(now)?;
        patiently("cooldowns_in_force", self.patience, &self.path, || {
            queue::cooldowns_in_force_conn(&self.conn, parsed)
        })
    }

    /// Fenced by the latest `dispatch_holders` row in this database, which
    /// nothing outside a test writes to a split store yet: every claim here
    /// is refused as [`crate::QueueRefusal::Superseded`] until Slice 2B
    /// (decision 0130 ruling 3).
    fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        patiently("queue_claim", self.patience, &self.path, || {
            queue::claim_next_at(&self.conn, ask, &mut *judge)
        })
    }
}
