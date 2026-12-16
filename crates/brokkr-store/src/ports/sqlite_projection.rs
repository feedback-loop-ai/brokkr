//! Dedicated trigger-free [`SqliteProjectionStore`] implementation of
//! [`ProjectionStore`] (decision 0128 ruling 4, Slice 2).
//!
//! Stores disposable read-model tables (`projected_runs`, `projected_events`)
//! in a standalone SQLite WAL database (such as `index.db`) with no `runs` or
//! `events` tables and zero SQLite triggers. Any projection database can be
//! deleted and rebuilt cleanly from any [`EventLog`] via
//! [`ProjectionStore::rebuild_from`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_core::event_index::Indexed;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::{damage, patiently, StoreError, BUSY_TIMEOUT};

use super::sqlite_schema::{read_user_version, ExpectedSchema, SchemaMatch};

use super::{
    checked_seq, divergent, envelope_seq_bounds, missing_manifest_feature, normalize_storage_path,
    open_standalone_store, projection_ops::resolve_projection_listing, read_only_store,
    read_verified_log_checked, rebuild_run_header, reconcile_projection_batch, sort_verified_runs,
    validate_projection_apply, EventLog, ProjectionBatchOps, ProjectionPlan, ProjectionSnapshot,
    ProjectionStore, RebuildCheck, RunMetadata, StoredProjectionEvent, StoredProjectionRun,
};

const PROJECTION_SCHEMA_VERSION_V1: &str = "1";
const PROJECTION_SCHEMA_VERSION: &str = "2";
const PROJECTION_USER_VERSION: i64 = 2;

const PROJECTION_COMMON_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS projection_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS projected_runs (
    run_id TEXT PRIMARY KEY,
    feature TEXT NOT NULL,
    created_at TEXT NOT NULL,
    head_seq INTEGER NOT NULL,
    head_hash TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS projected_runs_created_idx
    ON projected_runs (created_at, run_id);
"#;

const PROJECTED_EVENTS_V2_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS projected_events (
    run_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    attempt_id TEXT,
    member TEXT,
    event_hash TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
);
"#;

const PROJECTED_EVENTS_V1_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS projected_events (
    run_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_type TEXT NOT NULL,
    event_hash TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
);
"#;

const DROP_LEGACY_PROJECTION_DDL: &str = r#"
DROP TABLE IF EXISTS projected_events;
DROP TABLE IF EXISTS projected_runs;
DROP TABLE IF EXISTS projection_meta;
"#;

fn init_projection_tables(conn: &Connection, events_ddl: &str) -> Result<(), StoreError> {
    conn.execute_batch(PROJECTION_COMMON_DDL)?;
    conn.execute_batch(events_ddl)?;
    Ok(())
}

#[cfg(test)]
pub(super) fn seed_legacy_v1_schema(conn: &Connection, user_version: i64) {
    init_projection_tables(conn, PROJECTED_EVENTS_V1_DDL).expect("seed v1 tables");
    conn.execute(UPSERT_META_SQL, params![PROJECTION_SCHEMA_VERSION_V1])
        .expect("seed v1 meta");
    conn.pragma_update(None, "user_version", user_version)
        .expect("seed v1 user_version");
}

static EXPECTED_PROJECTION_SCHEMA: LazyLock<ExpectedSchema> = LazyLock::new(|| {
    ExpectedSchema::from_initializer(|conn| {
        init_projection_tables(conn, PROJECTED_EVENTS_V2_DDL).expect("canonical projection DDL");
    })
});

static LEGACY_PROJECTION_SCHEMA_V1: LazyLock<ExpectedSchema> = LazyLock::new(|| {
    ExpectedSchema::from_initializer(|conn| {
        init_projection_tables(conn, PROJECTED_EVENTS_V1_DDL)
            .expect("canonical legacy v1 projection DDL");
    })
});

const INSERT_PROJECTED_EVENT_SQL: &str = "INSERT INTO projected_events
         (run_id, seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";
const UPSERT_PROJECTED_RUN_SQL: &str =
    "INSERT INTO projected_runs (run_id, feature, created_at, head_seq, head_hash)
     VALUES (?1, ?2, ?3, ?4, ?5)
     ON CONFLICT (run_id) DO UPDATE SET
         feature = excluded.feature,
         created_at = excluded.created_at,
         head_seq = excluded.head_seq,
         head_hash = excluded.head_hash";
const UPSERT_META_SQL: &str =
    "INSERT OR REPLACE INTO projection_meta (key, value) VALUES ('projection_schema', ?1)";
const LIST_PROJECTED_RUNS_SQL: &str =
    "SELECT run_id, feature, created_at FROM projected_runs ORDER BY created_at, rowid";
const LIST_PROJECTED_HEADERS_SQL: &str =
    "SELECT run_id, feature, created_at, head_seq, head_hash FROM projected_runs ORDER BY created_at, rowid";
const LIST_ALL_PROJECTED_EVENTS_SQL: &str =
    "SELECT run_id, seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload
     FROM projected_events
     ORDER BY run_id, seq";
const SELECT_RANGE_ROWS_SQL: &str =
    "SELECT seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload
     FROM projected_events
     WHERE run_id = ?1 AND seq >= ?2 AND seq <= ?3
     ORDER BY seq";
const SELECT_MIN_EVENT_SEQ_SQL: &str =
    "SELECT seq FROM projected_events WHERE run_id = ?1 ORDER BY seq ASC LIMIT 1";
const SELECT_MAX_EVENT_SEQ_SQL: &str =
    "SELECT seq FROM projected_events WHERE run_id = ?1 ORDER BY seq DESC LIMIT 1";
const SELECT_PROJECTED_EVENT_COUNT_SQL: &str =
    "SELECT COUNT(*) FROM projected_events WHERE run_id = ?1";
const CHECK_PROJECTED_RUNS_SQL: &str =
    "SELECT run_id FROM projected_runs UNION SELECT run_id FROM projected_events ORDER BY run_id";

const SELECT_EVENT_HASH_AT_SQL: &str =
    "SELECT event_hash FROM projected_events WHERE run_id = ?1 AND seq = ?2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProjectionSchemaState {
    Fresh,
    UpgradeMeta,
    UpgradeLegacyV1,
    Ready,
}

/// Standalone trigger-free SQLite [`ProjectionStore`] (e.g. `index.db`).
pub struct SqliteProjectionStore {
    conn: Connection,
    path: PathBuf,
    patience: std::time::Duration,
}

impl SqliteProjectionStore {
    /// Open (creating if absent) a disposable trigger-free SQLite projection
    /// database at `path` in WAL mode with `busy_timeout`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let (conn, owned) = open_standalone_store(
            path.as_ref(),
            "projection_migrate",
            |conn, normalized| {
                let _ = inspect_projection_schema(conn, normalized)?;
                Ok(())
            },
            |_| Ok(()),
            ensure_schema,
        )?;
        Ok(Self {
            conn,
            path: owned,
            patience: BUSY_TIMEOUT,
        })
    }

    /// Inspect an existing SQLite projection database strictly untouched in
    /// read-only mode (decision 0119 ruling 3), performing no WAL switch, no
    /// `-wal`/`-shm` sidecar creation, no schema creation, and no upgrade.
    pub fn inspect_read_only(path: impl AsRef<Path>) -> Result<(), StoreError> {
        let normalized = normalize_storage_path(path.as_ref())?;
        read_only_projection(&normalized, "projection_inspect", |_, _| Ok(()))
            .map_err(|err| damage::classified(&normalized, err))
    }

    /// List projected run headers (`feature`, `created_at`, `head_seq`,
    /// `head_hash`) in split SQLite listing order (`created_at, rowid`) from an
    /// existing SQLite projection database strictly untouched in read-only mode
    /// (creating no file, `-wal`, or `-shm`, and performing no schema mutation).
    pub fn list_run_headers_read_only(
        path: impl AsRef<Path>,
    ) -> Result<Vec<(String, StoredProjectionRun)>, StoreError> {
        let normalized = normalize_storage_path(path.as_ref())?;
        read_only_projection(&normalized, "projection_list_headers", |tx, state| {
            require_readable_projection_schema(&normalized, state)?;
            query_projected_headers(tx)
        })
        .map_err(|err| damage::classified(&normalized, err))
    }

    /// Read a single-transaction read-only snapshot of both `projected_runs`
    /// headers and `projected_events` rows for parity verification.
    pub fn read_projection_snapshot_read_only(
        path: impl AsRef<Path>,
    ) -> Result<ProjectionSnapshot, StoreError> {
        let normalized = normalize_storage_path(path.as_ref())?;
        read_only_projection(&normalized, "projection_snapshot", |tx, state| {
            require_readable_projection_schema(&normalized, state)?;
            let headers = query_projected_headers(tx)?;
            let events = query_all_projected_events(tx)?;
            Ok((headers, events))
        })
        .map_err(|err| damage::classified(&normalized, err))
    }

    /// Resolve a run's `(feature, created_at)` listing metadata using the
    /// single projection precedence rule: once `envelopes` is non-empty,
    /// `RunStarted` > `manifest` `feature` and `envelopes[0].recorded_at`
    /// always win; `fallback` (`run_meta.json`) is only used when `envelopes`
    /// is empty.
    pub fn resolve_listing<'a>(
        envelopes: &'a [EventEnvelope],
        manifest: Option<&'a Value>,
        fallback: Option<&'a RunMetadata>,
    ) -> (&'a str, &'a str) {
        resolve_projection_listing(envelopes, manifest, None, fallback)
    }

    /// Return the path to this projection database file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

struct ProjectedEventRow {
    seq: i64,
    event_id: String,
    event_type: String,
    attempt_id: Option<String>,
    member: Option<String>,
    event_hash: String,
    recorded_at: String,
    payload: String,
}

pub(super) fn read_only_projection<T>(
    normalized: &Path,
    op: &'static str,
    f: impl FnMut(&Transaction<'_>, ProjectionSchemaState) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    read_only_store(normalized, op, inspect_projection_schema, f)
}

fn query_projected_runs(conn: &Connection) -> Result<Vec<(String, String, String)>, StoreError> {
    let mut stmt = conn.prepare(LIST_PROJECTED_RUNS_SQL)?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn query_projected_headers(
    conn: &Connection,
) -> Result<Vec<(String, StoredProjectionRun)>, StoreError> {
    let mut stmt = conn.prepare(LIST_PROJECTED_HEADERS_SQL)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (run_id, feature, created_at, raw_seq, head_hash) = row?;
        let head_seq = u64::try_from(raw_seq).map_err(|_| divergent(&run_id))?;
        out.push((
            run_id,
            StoredProjectionRun {
                feature,
                created_at,
                head_seq,
                head_hash,
            },
        ));
    }
    Ok(out)
}

fn require_readable_projection_schema(
    normalized: &Path,
    state: ProjectionSchemaState,
) -> Result<(), StoreError> {
    match state {
        ProjectionSchemaState::Ready | ProjectionSchemaState::UpgradeMeta => Ok(()),
        ProjectionSchemaState::Fresh => Err(StoreError::Damaged {
            journal: normalized.to_path_buf(),
            damage: crate::Damage::NoSchema,
        }),
        ProjectionSchemaState::UpgradeLegacyV1 => Err(foreign_projection_db(normalized)),
    }
}

fn query_all_projected_events(conn: &Connection) -> Result<Vec<StoredProjectionEvent>, StoreError> {
    let mut stmt = conn.prepare(LIST_ALL_PROJECTED_EVENTS_SQL)?;
    let rows = stmt.query_map([], |row| {
        Ok(StoredProjectionEvent {
            run_id: row.get(0)?,
            seq: row.get(1)?,
            event_id: row.get(2)?,
            event_type: row.get(3)?,
            attempt_id: row.get(4)?,
            member: row.get(5)?,
            event_hash: row.get(6)?,
            recorded_at: row.get(7)?,
            payload: row.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn foreign_projection_db(path: &Path) -> StoreError {
    StoreError::ForeignDatabase {
        path: path.to_path_buf(),
        expected: "projection index",
    }
}

fn read_projection_schema_version(conn: &Connection) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT value FROM projection_meta WHERE key = 'projection_schema'",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

fn inspect_legacy_v1_schema(
    conn: &Connection,
    path: &Path,
    user_version: i64,
) -> Result<ProjectionSchemaState, StoreError> {
    if LEGACY_PROJECTION_SCHEMA_V1.matches(conn)? != SchemaMatch::Exact {
        return Err(foreign_projection_db(path));
    }
    let version = read_projection_schema_version(conn)?;
    if version.as_deref() == Some(PROJECTION_SCHEMA_VERSION_V1) && matches!(user_version, 0 | 1) {
        Ok(ProjectionSchemaState::UpgradeLegacyV1)
    } else {
        Err(foreign_projection_db(path))
    }
}

fn inspect_projection_schema(
    conn: &Connection,
    path: &Path,
) -> Result<ProjectionSchemaState, StoreError> {
    let user_version = read_user_version(conn)?;
    match EXPECTED_PROJECTION_SCHEMA.matches(conn)? {
        SchemaMatch::Empty if user_version == 0 => Ok(ProjectionSchemaState::Fresh),
        SchemaMatch::Empty => Err(foreign_projection_db(path)),
        SchemaMatch::Foreign => inspect_legacy_v1_schema(conn, path, user_version),
        SchemaMatch::Exact => match (
            read_projection_schema_version(conn)?.as_deref(),
            user_version,
        ) {
            (Some(PROJECTION_SCHEMA_VERSION), PROJECTION_USER_VERSION) => {
                Ok(ProjectionSchemaState::Ready)
            }
            (Some(PROJECTION_SCHEMA_VERSION), 0) | (Some(PROJECTION_SCHEMA_VERSION_V1), 0 | 1) => {
                Ok(ProjectionSchemaState::UpgradeMeta)
            }
            _ => Err(foreign_projection_db(path)),
        },
    }
}

fn ensure_schema(conn: &Connection, path: &Path) -> Result<(), StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    match inspect_projection_schema(&tx, path)? {
        ProjectionSchemaState::Ready => {
            tx.commit()?;
            return Ok(());
        }
        ProjectionSchemaState::Fresh => init_projection_tables(&tx, PROJECTED_EVENTS_V2_DDL)?,
        ProjectionSchemaState::UpgradeMeta => {}
        ProjectionSchemaState::UpgradeLegacyV1 => {
            tx.execute_batch(DROP_LEGACY_PROJECTION_DDL)?;
            init_projection_tables(&tx, PROJECTED_EVENTS_V2_DDL)?;
        }
    }
    tx.execute(UPSERT_META_SQL, params![PROJECTION_SCHEMA_VERSION])?;
    tx.pragma_update(None, "user_version", PROJECTION_USER_VERSION)?;
    tx.commit()?;
    Ok(())
}

fn load_stored_run(
    tx: &Connection,
    run_id: &str,
) -> Result<Option<StoredProjectionRun>, StoreError> {
    let row: Option<(String, String, i64, String)> = tx
        .query_row(
            "SELECT feature, created_at, head_seq, head_hash
             FROM projected_runs WHERE run_id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((feature, created_at, head_seq, head_hash)) = row else {
        return Ok(None);
    };
    let head_seq = u64::try_from(head_seq).map_err(|_| divergent(run_id))?;
    Ok(Some(StoredProjectionRun {
        feature,
        created_at,
        head_seq,
        head_hash,
    }))
}

fn refuse_out_of_range_events(
    tx: &Connection,
    run_id: &str,
    head_seq: u64,
) -> Result<(), StoreError> {
    let limit = checked_seq(head_seq)?;
    let lowest: Option<i64> = tx
        .query_row(SELECT_MIN_EVENT_SEQ_SQL, params![run_id], |row| row.get(0))
        .optional()?;
    if lowest.is_some_and(|seq| seq < 1) {
        return Err(divergent(run_id));
    }
    let highest: Option<i64> = tx
        .query_row(SELECT_MAX_EVENT_SEQ_SQL, params![run_id], |row| row.get(0))
        .optional()?;
    if highest.is_some_and(|seq| seq > limit) {
        return Err(divergent(run_id));
    }
    Ok(())
}

fn verify_stored_event_count(
    tx: &Connection,
    run_id: &str,
    head_seq: u64,
) -> Result<(), StoreError> {
    let expected = checked_seq(head_seq)?;
    let count: i64 = tx.query_row(SELECT_PROJECTED_EVENT_COUNT_SQL, params![run_id], |row| {
        row.get(0)
    })?;
    if count != expected {
        return Err(divergent(run_id));
    }
    Ok(())
}

fn verify_stored_head_event_hash(
    tx: &Connection,
    run_id: &str,
    row: &StoredProjectionRun,
) -> Result<(), StoreError> {
    let seq = checked_seq(row.head_seq)?;
    let stored_hash: Option<String> = tx
        .query_row(SELECT_EVENT_HASH_AT_SQL, params![run_id, seq], |r| r.get(0))
        .optional()?;
    if stored_hash.as_deref() != Some(row.head_hash.as_str()) {
        return Err(divergent(run_id));
    }
    Ok(())
}

fn verify_stored_prefix_range(
    tx: &Connection,
    run_id: &str,
    start: i64,
    limit: i64,
    envelopes: &[EventEnvelope],
) -> Result<BTreeSet<u64>, StoreError> {
    let mut stmt = tx.prepare(SELECT_RANGE_ROWS_SQL)?;
    let rows = stmt.query_map(params![run_id, start, limit], |row| {
        Ok(ProjectedEventRow {
            seq: row.get(0)?,
            event_id: row.get(1)?,
            event_type: row.get(2)?,
            attempt_id: row.get(3)?,
            member: row.get(4)?,
            event_hash: row.get(5)?,
            recorded_at: row.get(6)?,
            payload: row.get(7)?,
        })
    })?;
    let mut present = BTreeSet::new();
    for row in rows {
        let stored = row?;
        let idx = usize::try_from(stored.seq - start).expect("range query filters seq >= start");
        let expected = &envelopes[idx];
        let indexed = Indexed::of(expected);
        let expected_payload = serde_json::to_string(&expected.payload)?;
        let matches = stored.event_id == expected.event_id
            && stored.event_type == expected.event_type.as_str()
            && stored.attempt_id.as_deref() == indexed.attempt_id
            && stored.member.as_deref() == indexed.member
            && stored.event_hash == expected.event_hash
            && stored.recorded_at == expected.recorded_at
            && stored.payload == expected_payload;
        if !matches {
            return Err(divergent(run_id));
        }
        present.insert(stored.seq as u64);
    }
    Ok(present)
}

fn insert_projected_events(
    tx: &Connection,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    let mut stmt = tx.prepare_cached(INSERT_PROJECTED_EVENT_SQL)?;
    for envelope in envelopes {
        let seq = checked_seq(envelope.seq)?;
        let indexed = Indexed::of(envelope);
        let payload = serde_json::to_string(&envelope.payload)?;
        let args = params![
            run_id,
            seq,
            envelope.event_id,
            envelope.event_type.as_str(),
            indexed.attempt_id,
            indexed.member,
            envelope.event_hash,
            envelope.recorded_at,
            payload,
        ];
        stmt.execute(args)?;
    }
    Ok(())
}

fn upsert_projected_run(
    tx: &Connection,
    run_id: &str,
    feature: &str,
    created_at: &str,
    head_seq: u64,
    head_hash: &str,
) -> Result<(), StoreError> {
    let seq = checked_seq(head_seq)?;
    let args = params![run_id, feature, created_at, seq, head_hash];
    tx.execute(UPSERT_PROJECTED_RUN_SQL, args)?;
    Ok(())
}

fn maybe_fill_manifest_feature(
    tx: &Connection,
    run_id: &str,
    existing: &StoredProjectionRun,
    manifest: Option<&Value>,
) -> Result<(), StoreError> {
    let Some(mf) = missing_manifest_feature(existing, manifest) else {
        return Ok(());
    };
    upsert_projected_run(
        tx,
        run_id,
        mf,
        &existing.created_at,
        existing.head_seq,
        &existing.head_hash,
    )
}

fn apply_batch_tx(
    tx: &Connection,
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    let existing = load_stored_run(tx, run_id)?;
    let stored_head_seq = existing.as_ref().map_or(0, |row| row.head_seq);
    refuse_out_of_range_events(tx, run_id, stored_head_seq)?;
    let mut conn = tx;
    let plan = reconcile_projection_batch(
        &mut conn,
        run_id,
        manifest,
        envelopes,
        existing.as_ref(),
        ProjectionBatchOps {
            check_head: |c, id, row| {
                verify_stored_event_count(c, id, row.head_seq)?;
                verify_stored_head_event_hash(c, id, row)
            },
            verify_prefix: |c, id, prefix| {
                let (start, limit) =
                    envelope_seq_bounds(prefix)?.expect("verify_prefix receives non-empty prefix");
                verify_stored_prefix_range(c, id, start, limit, prefix)
            },
            insert_events: |c, id, batch| insert_projected_events(c, id, batch),
        },
    )?;
    match plan {
        ProjectionPlan::UpsertEmpty {
            feature,
            created_at,
        } => upsert_projected_run(tx, run_id, feature, created_at, 0, ZERO_HASH),
        ProjectionPlan::NoAdvance => {
            let row = existing.as_ref().expect("NoAdvance requires existing row");
            maybe_fill_manifest_feature(tx, run_id, row, manifest)?;
            Ok(())
        }
        ProjectionPlan::Advance {
            feature,
            created_at,
            head_seq,
            head_hash,
        } => upsert_projected_run(tx, run_id, feature, created_at, head_seq, head_hash),
    }
}

impl ProjectionStore for SqliteProjectionStore {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        validate_projection_apply(run_id, manifest, envelopes)?;
        patiently("projection_apply", self.patience, &self.path, || {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            apply_batch_tx(&tx, run_id, manifest, envelopes)?;
            tx.commit()?;
            Ok(())
        })
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        patiently("projection_list_runs", self.patience, &self.path, || {
            query_projected_runs(&self.conn)
        })
    }

    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        self.rebuild_from_checked(log, RebuildCheck::LostRuns(&BTreeSet::new()))
    }

    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        mut check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        patiently("projection_rebuild", self.patience, &self.path, || {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            if let Err(err) = check_projected_runs_tx(&tx, &mut check)? {
                return Ok(Err(err));
            }
            let mut verified = match read_verified_log_checked(log, &mut check) {
                Ok(runs) => runs,
                Err(log_err) => return Ok(Err(log_err)),
            };
            sort_verified_runs(&mut verified);
            tx.execute("DELETE FROM projected_events", [])?;
            tx.execute("DELETE FROM projected_runs", [])?;
            let mut total = 0u64;
            for run in &verified {
                let (feature, created_at, head_seq, head_hash) = rebuild_run_header(run);
                upsert_projected_run(&tx, &run.run_id, feature, created_at, head_seq, head_hash)?;
                insert_projected_events(&tx, &run.run_id, &run.events)?;
                total += run.events.len() as u64;
            }
            tx.commit()?;
            Ok(Ok(total))
        })?
    }
}

fn check_projected_runs_tx(
    tx: &Connection,
    check: &mut RebuildCheck<'_>,
) -> Result<Result<(), StoreError>, StoreError> {
    let prepared = tx.prepare(CHECK_PROJECTED_RUNS_SQL);
    let mut stmt = prepared?;
    let run_ids: Vec<String> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for run_id in run_ids {
        if let Err(err) = check.run(&run_id) {
            return Ok(Err(err));
        }
    }
    Ok(Ok(()))
}
