//! Single-transaction PostgreSQL migration into an empty database
//! (decision 0129 amending decision 0128 ruling 5, #1455).

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{RunMetadata, VerifiedRun};
use brokkr_store::StoreError;
use serde_json::Value;

use crate::error::PgError;
use crate::wire::PgClient;
use crate::{coordination, event_log, projection, schema};

/// Fixed 64-bit PostgreSQL transaction advisory lock key (`"brokmigr"`)
/// serializing concurrent empty-database migrations.
const MIGRATE_LOCK_KEY: i64 = 0x6272_6f6b_6d69_6772;
const ACQUIRE_MIGRATE_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1::bigint)";
const LOCK_ALL_TABLES_SQL: &str = "LOCK TABLE brokkr_runs, brokkr_events,     brokkr_projected_runs, brokkr_projected_events,     brokkr_queue_entries, brokkr_queue_waits, brokkr_provider_cooldowns     IN EXCLUSIVE MODE";
const EMPTINESS_PROBES: [&str; 7] = [
    "SELECT 1 FROM brokkr_runs LIMIT 1",
    "SELECT 1 FROM brokkr_events LIMIT 1",
    "SELECT 1 FROM brokkr_projected_runs LIMIT 1",
    "SELECT 1 FROM brokkr_projected_events LIMIT 1",
    "SELECT 1 FROM brokkr_queue_entries LIMIT 1",
    "SELECT 1 FROM brokkr_queue_waits LIMIT 1",
    "SELECT 1 FROM brokkr_provider_cooldowns LIMIT 1",
];

/// One validated source run to import into an empty PostgreSQL database.
pub struct PgMigrationRun<'a> {
    pub run_id: &'a str,
    pub manifest_json: &'a str,
    pub metadata: &'a RunMetadata,
    pub events: &'a [EventEnvelope],
}

/// Read-only view inside the uncommitted migration transaction, used to verify
/// event-log and persisted projection parity before commit.
pub struct PgMigrationView<'a> {
    tx: &'a mut PgClient,
}

impl PgMigrationView<'_> {
    /// Read and serialize the validated manifest for `run_id` inside the
    /// migration transaction.
    pub fn manifest_json(&mut self, run_id: &str) -> Result<String, StoreError> {
        let manifest = event_log::manifest(self.tx, run_id)?;
        Ok(serde_json::to_string(&manifest)?)
    }

    /// Read and chain-verify all envelopes for `run_id` from `from_seq` inside
    /// the migration transaction.
    pub fn read_stream(
        &mut self,
        run_id: &str,
        from_seq: u64,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        event_log::read_stream_tx(self.tx, run_id, from_seq)
    }

    /// Read persisted projected runs from `brokkr_projected_runs` inside the
    /// migration transaction.
    pub fn projected_runs(&mut self) -> Result<Vec<(String, String, String)>, StoreError> {
        projection::list_runs(self.tx)
    }

    /// Count persisted projected event rows directly in `brokkr_projected_events`
    /// inside the migration transaction.
    pub fn projected_event_count(&mut self) -> Result<u64, StoreError> {
        projection::count_projected_events(self.tx)
    }
}

enum TxAbort {
    NotEmpty,
    VerifyFailed,
    Store(StoreError),
}

fn pg_abort(err: PgError) -> TxAbort {
    TxAbort::Store(err.into_store_error())
}

pub(crate) fn migrate_empty_database<E>(
    client: &mut PgClient,
    runs: &[PgMigrationRun<'_>],
    verify: impl FnOnce(&mut PgMigrationView<'_>) -> Result<(), E>,
) -> Result<Result<bool, E>, StoreError> {
    let mut verify = Some(verify);
    let mut verify_err = None;
    let outcome = run_migration_tx(client, runs, &mut |view| {
        verify_err = verify.take().expect("migration verify runs at most once")(view).err();
        verify_err.is_none()
    })?;
    Ok(verify_err.map_or(Ok(outcome), Err))
}

fn run_migration_tx(
    client: &mut PgClient,
    runs: &[PgMigrationRun<'_>],
    verify: &mut dyn FnMut(&mut PgMigrationView<'_>) -> bool,
) -> Result<bool, StoreError> {
    match client.in_read_committed_transaction(
        |tx| {
            if !prepare_and_import_tx(tx, runs).map_err(TxAbort::Store)? {
                return Err(TxAbort::NotEmpty);
            }
            let mut view = PgMigrationView { tx };
            if !verify(&mut view) {
                return Err(TxAbort::VerifyFailed);
            }
            Ok(())
        },
        pg_abort,
    ) {
        Ok(()) => Ok(true),
        Err(TxAbort::NotEmpty | TxAbort::VerifyFailed) => Ok(false),
        Err(TxAbort::Store(err)) => Err(err),
    }
}

fn prepare_and_import_tx(
    tx: &mut PgClient,
    runs: &[PgMigrationRun<'_>],
) -> Result<bool, StoreError> {
    let lock_key = MIGRATE_LOCK_KEY.to_string();
    tx.query(ACQUIRE_MIGRATE_LOCK_SQL, &[Some(&lock_key)])
        .map_err(PgError::into_store_error)?;
    schema::init_all_schemas_tx(tx).map_err(PgError::into_store_error)?;
    tx.query(LOCK_ALL_TABLES_SQL, &[])
        .map_err(PgError::into_store_error)?;
    if !target_is_empty(tx)? {
        return Ok(false);
    }
    import_local_runs_tx(tx, runs)?;
    let mut verified = read_verified_log_tx(tx)?;
    let _ = projection::rebuild_from_verified_tx(tx, &mut verified)?;
    let _ = coordination::sync_verified_cooldowns_tx(tx, &verified)?;
    Ok(true)
}

fn target_is_empty(tx: &mut PgClient) -> Result<bool, StoreError> {
    for probe in EMPTINESS_PROBES {
        let res = tx.query(probe, &[]).map_err(PgError::into_store_error)?;
        if !res.rows.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn import_local_runs_tx(tx: &mut PgClient, runs: &[PgMigrationRun<'_>]) -> Result<(), StoreError> {
    for run in runs {
        let manifest: Value = serde_json::from_str(run.manifest_json)?;
        event_log::create_run_with_metadata(tx, run.run_id, &manifest, run.metadata)?;
        if !run.events.is_empty() {
            event_log::append_envelopes_tx(tx, run.run_id, (0, ZERO_HASH), run.events)?;
        }
    }
    Ok(())
}

fn read_verified_log_tx(tx: &mut PgClient) -> Result<Vec<VerifiedRun>, StoreError> {
    let run_ids = event_log::list_run_ids(tx)?;
    let mut verified = Vec::with_capacity(run_ids.len());
    for run_id in run_ids {
        let manifest = event_log::manifest(tx, &run_id)?;
        let metadata = event_log::run_metadata(tx, &run_id)?;
        let events = event_log::read_stream_tx(tx, &run_id, 1)?;
        verified.push(VerifiedRun {
            run_id,
            manifest,
            metadata,
            events,
        });
    }
    Ok(verified)
}
