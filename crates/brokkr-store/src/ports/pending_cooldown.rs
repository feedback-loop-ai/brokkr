//! Writer-tagged, version-prefixed pending-cooldown markers and per-store
//! advisory lock coordination for decoupled SQLite coordination stores
//! (decision 0148; `#1455` Slice 2B).

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::ports::fs_log::open_lock_exclusive;
use crate::ports::{
    extract_cooldowns, sqlite_sidecar_path, validate_cooldown_envelopes, PendingEvents, PortLock,
    PortLockOutcome,
};
use crate::{queue, StoreError};

use super::sqlite_coord_ops::apply_derived_counted;

const LEGACY_PREFIX: &str = "pending_cooldown:";
const WRITER_PREFIX: &str = "pending_cooldown_v2:";
const VALUE_V2_PREFIX: &str = "v2:";
const DEFAULT_WRITER: &str = "default";
const COOLDOWN_LOCK_SUFFIX: &str = "-cooldown.lock";

fn invalid_data(msg: String) -> StoreError {
    StoreError::Io(io::Error::new(io::ErrorKind::InvalidData, msg))
}

fn validate_writer_id(writer_id: &str) -> Result<(), StoreError> {
    if writer_id.is_empty() || writer_id.contains(':') {
        return Err(invalid_data(format!(
            "invalid pending_cooldown writer_id '{writer_id}'"
        )));
    }
    Ok(())
}

fn format_v2_value(target_seq: u64, writer_id: &str) -> String {
    format!("{VALUE_V2_PREFIX}{target_seq}:{writer_id}")
}

fn parse_target(raw: &str) -> Result<u64, StoreError> {
    raw.parse::<u64>()
        .map_err(|err| invalid_data(format!("invalid pending_cooldown seq '{raw}': {err}")))
}

fn parse_writer_value(raw: &str) -> Result<(u64, &str), StoreError> {
    let Some((seq, writer)) = raw
        .strip_prefix(VALUE_V2_PREFIX)
        .and_then(|rest| rest.split_once(':'))
    else {
        return Err(invalid_data(format!(
            "invalid pending_cooldown v2 marker '{raw}'"
        )));
    };
    validate_writer_id(writer)?;
    Ok((parse_target(seq)?, writer))
}

fn parse_legacy_value(run_id: &str, raw: &str) -> Result<u64, StoreError> {
    let target = if raw.starts_with(VALUE_V2_PREFIX) {
        parse_writer_value(raw).map(|(target, _)| target)
    } else {
        parse_target(raw)
    };
    // A legacy run ID may carry the version prefix. If it is also a valid
    // target encoding, preserve the target rather than clearing it early.
    target.or_else(|err| if raw == run_id { Ok(0) } else { Err(err) })
}

struct Marker {
    key: String,
    target_seq: u64,
    flock_writer: bool,
}

impl Marker {
    fn decode(key: String, raw: &str) -> Result<(String, Self), StoreError> {
        let (run_id, target_seq, flock_writer) = if let Some(rest) = key.strip_prefix(WRITER_PREFIX)
        {
            let Some((writer, run_id)) = rest.split_once(':') else {
                return Err(invalid_data(format!(
                    "invalid pending_cooldown_v2 key '{key}'"
                )));
            };
            let (target_seq, value_writer) = parse_writer_value(raw)?;
            if run_id.is_empty() || writer != value_writer {
                return Err(invalid_data(format!(
                    "invalid pending_cooldown_v2 key '{key}'"
                )));
            }
            (run_id, target_seq, true)
        } else {
            let run_id = key
                .strip_prefix(LEGACY_PREFIX)
                .expect("GLOB matched legacy prefix");
            (run_id, parse_legacy_value(run_id, raw)?, false)
        };
        Ok((
            run_id.to_string(),
            Self {
                key,
                target_seq,
                flock_writer,
            },
        ))
    }
}

fn read_pending_rows(conn: &Connection) -> Result<BTreeMap<String, Vec<Marker>>, StoreError> {
    let legacy_glob = format!("{LEGACY_PREFIX}*");
    let writer_glob = format!("{WRITER_PREFIX}*");
    let mut stmt = conn
        .prepare("SELECT key, value FROM meta WHERE key GLOB ?1 OR key GLOB ?2 ORDER BY key ASC")?;
    let map = |row: &rusqlite::Row<'_>| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
    let mut by_run = BTreeMap::<String, Vec<Marker>>::new();
    for row in stmt.query_map(rusqlite::params![legacy_glob, writer_glob], map)? {
        let (key, raw) = row?;
        let (run_id, marker) = Marker::decode(key, &raw)?;
        by_run.entry(run_id).or_default().push(marker);
    }
    Ok(by_run)
}

fn highest_target(markers: &[Marker]) -> u64 {
    markers
        .iter()
        .map(|m| m.target_seq)
        .max()
        .unwrap_or_default()
}

pub(super) fn read_pending_cooldowns(conn: &Connection) -> Result<Vec<(String, u64)>, StoreError> {
    Ok(read_pending_rows(conn)?
        .into_iter()
        .map(|(run_id, markers)| (run_id, highest_target(&markers)))
        .collect())
}

pub(super) fn mark_pending_default(
    conn: &Connection,
    run_id: &str,
    target_seq: u64,
) -> Result<(), StoreError> {
    crate::import::recordable(run_id)?;
    let key = format!("{LEGACY_PREFIX}{run_id}");
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            rusqlite::params![key],
            |row| row.get(0),
        )
        .optional()?;
    let next_seq = match existing.as_deref() {
        Some(raw) => match parse_legacy_value(run_id, raw) {
            Ok(cur) => cur.max(target_seq),
            Err(_) => target_seq,
        },
        None => target_seq,
    };
    let encoded = format_v2_value(next_seq, DEFAULT_WRITER);
    tx.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        rusqlite::params![key, encoded],
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) fn mark_pending_writer(
    conn: &Connection,
    run_id: &str,
    target_seq: u64,
    writer_id: &str,
) -> Result<(), StoreError> {
    crate::import::recordable(run_id)?;
    validate_writer_id(writer_id)?;
    let key = format!("{WRITER_PREFIX}{writer_id}:{run_id}");
    let encoded = format_v2_value(target_seq, writer_id);
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        rusqlite::params![key, encoded],
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) fn clear_pending_writer(
    conn: &Connection,
    run_id: &str,
    writer_id: &str,
) -> Result<(), StoreError> {
    validate_writer_id(writer_id)?;
    let key = format!("{WRITER_PREFIX}{writer_id}:{run_id}");
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM meta WHERE key = ?1", rusqlite::params![key])?;
    tx.commit()?;
    Ok(())
}

pub(super) fn clear_pending_through(
    conn: &Connection,
    run_id: &str,
    through_seq: u64,
) -> Result<(), StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    for marker in read_pending_rows(&tx)?.remove(run_id).into_iter().flatten() {
        if marker.target_seq <= through_seq {
            delete_marker(&tx, &marker.key)?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn lock_cooldown_append_file(db_path: &Path) -> Result<Option<PortLock>, StoreError> {
    crate::literal::reject_hard_linked_sqlite(db_path, db_path)?;
    let lock_path = sqlite_sidecar_path(db_path, COOLDOWN_LOCK_SUFFIX);
    let file = open_lock_exclusive(&lock_path)?;
    file.lock_shared()?;
    Ok(Some(PortLock::new(move || {
        drop(file);
    })))
}

pub(super) fn try_lock_cooldown_append_file(db_path: &Path) -> Result<PortLockOutcome, StoreError> {
    try_lock_cooldown_append_file_with(db_path, File::try_lock)
}

/// [`try_lock_cooldown_append_file`] over the `try_lock` it is handed, so a
/// test can make the lock call itself fail.
pub(super) fn try_lock_cooldown_append_file_with(
    db_path: &Path,
    try_lock: impl FnOnce(&File) -> Result<(), TryLockError>,
) -> Result<PortLockOutcome, StoreError> {
    crate::literal::reject_hard_linked_sqlite(db_path, db_path)?;
    let lock_path = sqlite_sidecar_path(db_path, COOLDOWN_LOCK_SUFFIX);
    let file = open_lock_exclusive(&lock_path)?;
    match try_lock(&file) {
        Ok(()) => Ok(PortLockOutcome::Acquired(PortLock::new(move || {
            drop(file);
        }))),
        Err(TryLockError::WouldBlock) => Ok(PortLockOutcome::Contended),
        Err(TryLockError::Error(err)) => Err(StoreError::Io(err)),
    }
}

pub(super) fn sync_pending_in_tx(
    tx: &Transaction<'_>,
    load_pending: PendingEvents<'_>,
    writers_active: bool,
    runs: Option<&[String]>,
) -> Result<queue::PendingSync, StoreError> {
    let mut synced = queue::PendingSync::default();
    for (peer_run_id, markers) in read_pending_rows(tx)? {
        if runs.is_some_and(|runs| !runs.contains(&peer_run_id)) {
            continue;
        }
        let abandoned_target = (!writers_active && markers.iter().all(|m| m.flock_writer))
            .then(|| highest_target(&markers));
        let events = load_pending(&peer_run_id, abandoned_target)?;
        let head_seq = events.last().map_or(0, |e| e.seq);
        validate_cooldown_envelopes(&peer_run_id, &events)?;
        let derived = extract_cooldowns(&events)?;
        let applied = apply_derived_counted(tx, &peer_run_id, &derived)?;
        synced.inserted += applied.inserted;
        synced.wrote |= applied.inserted > 0;
        for marker in markers {
            if head_seq >= marker.target_seq || (!writers_active && marker.flock_writer) {
                delete_marker(tx, &marker.key)?;
                synced.wrote = true;
            } else {
                synced.unresolved = true;
            }
        }
    }
    Ok(synced)
}

fn delete_marker(tx: &Transaction<'_>, key: &str) -> Result<(), StoreError> {
    tx.execute("DELETE FROM meta WHERE key = ?1", rusqlite::params![key])?;
    Ok(())
}
