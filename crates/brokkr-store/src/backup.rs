//! A journal's backup: one consistent snapshot and the versioned
//! inventory that makes it a complete recovery unit (decision 0100, the
//! journal half of #431).
//!
//! A byte copy of a WAL journal is not a snapshot: SQLite may hold recent
//! commits in the `-wal` beside it and may write pages while the copy
//! runs. The snapshot here is SQLite's own consistent copy, `VACUUM
//! INTO`, which reads one transaction of the live journal while writers
//! may run, so the file it writes is a database at one instant. The
//! boundary in the inventory — the run and event counts, and every run's
//! head seq and chain head — is read FROM that snapshot, so the declared
//! boundary and the bytes it declares are the same database by
//! construction. (The commission's recommendation put `VACUUM INTO` and
//! the boundary read inside one read transaction; `VACUUM` cannot run
//! inside a transaction, and reading the boundary from its output is the
//! stronger form of the same promise.)
//!
//! Completeness is by construction. The snapshot and the inventory are
//! written under temporary names and fsynced, and the inventory is
//! published LAST, so a directory that holds a snapshot and no inventory
//! is an interrupted backup and never a complete one. Neither name is
//! ever written over: a backup refuses a `--to` that holds any file.
//!
//! [`restore`] is the other half, and it accepts nothing it has not
//! checked: the inventory's `format`, the snapshot's size and SHA-256,
//! SQLite's `integrity_check`, every run's chain and its boundary head,
//! the whole-table counts, and the projections. It writes to a temporary
//! name beside its destination and publishes only after every check has
//! passed, so a refusal leaves the destination absent. It starts nothing
//! — no driver, no queue claim, no resume — and a run in flight at the
//! snapshot stays as it was recorded, under the existing
//! indeterminate-recovery rule.
//!
//! What this slice deliberately does not carry is named in the
//! inventory's `excluded` list: Git objects and refs/forge anchors,
//! artifacts outside the journal, harness transcripts, and credentials.
//! The journal holds no credential by design (decision 0065's bindings
//! name secrets; the values live in the operator's store), so a backup of
//! the journal copies none.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::ZERO_HASH;
use rusqlite::params;
use sha2::{Digest, Sha256};
use thiserror::Error;

pub use crate::schema::SchemaKey;
#[doc(hidden)]
pub use inventory::INVENTORY_MAX_BYTES;
pub use inventory::JOURNAL_BACKUP_FORMAT;
pub(crate) use inventory::{
    Boundary, Head, Inventory, Schemas, Snapshot, EXCLUDED, INVENTORY_FILE,
};

use inventory::{OrdersSchema, JOURNAL_BACKUP_V1};

use crate::orders::orders_schema;
use crate::queue::queue_schema;
use crate::schema::schema_version;
use crate::{patiently, Store, StoreError};

/// The snapshot's one name inside a backup directory.
pub(crate) const SNAPSHOT_FILE: &str = "journal.db";

/// What a backup is asked for.
#[derive(Debug, Clone, Copy)]
pub struct BackupOptions<'a> {
    /// The directory the backup is written into. It must be absent or
    /// empty; nothing in it is overwritten.
    pub to: &'a Path,
    /// When the snapshot was taken, RFC 3339, passed in rather than read
    /// so a test can pin it.
    pub now: &'a str,
    /// The projection version the taking build reads
    /// (`brokkr_view::VIEW_VERSION` at the CLI). The journal records no
    /// projection version of its own, so the build states the one it is
    /// writing for.
    pub projection: u32,
}

/// What a completed backup wrote, for the verb's readout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub to: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub runs: u64,
    pub events: u64,
}

/// What a completed restore accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub to: PathBuf,
    pub runs: u64,
    pub events: u64,
}

/// Which stored fact of an event row a snapshot's envelope disagrees with
/// (decision 0100 ruling 4): the row's key, or the hash the store appends
/// under.
pub use consistency::RowField;

/// Why a backup or a restore refused. Each variant names what failed; a
/// restore's variants all leave its destination absent.
#[derive(Debug, Error)]
pub enum BackupError {
    #[error(
        "refused: '{0}' already holds a file, so it is not an empty place for a backup; \
         nothing was written"
    )]
    BackupDestinationNotEmpty(PathBuf),
    #[error("refused: '{0}' exists and is not a directory; nothing was written")]
    BackupDestinationNotDirectory(PathBuf),
    #[error(
        "refused: '{0}' exists; a restore writes into a new location and never over a \
         journal that may be live"
    )]
    RestoreDestinationExists(PathBuf),
    #[error(
        "the backup at '{0}' has no {INVENTORY_FILE}: an interrupted backup is incomplete, \
         because the inventory is written last"
    )]
    MissingInventory(PathBuf),
    #[error("the backup's {INVENTORY_FILE} at '{path}' cannot be read: {source}")]
    UnreadableInventory {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "the backup's {INVENTORY_FILE} at '{0}' is not a regular file; a backup's inventory \
         must be one"
    )]
    InventoryNotRegular(PathBuf),
    /// An inventory past the bound. A restore raises it for the file it
    /// read, and `path` names that file; a backup raises it before it
    /// publishes anything, and `path` names the file it would have
    /// written, with nothing written there.
    #[error(
        "the backup's {INVENTORY_FILE} for '{path}' comes to more than this build's \
         {bound}-byte bound"
    )]
    InventoryTooLarge { path: PathBuf, bound: u64 },
    #[error("the backup's {INVENTORY_FILE} is not one this build reads: {source}")]
    InvalidInventory { source: serde_json::Error },
    #[error("the backup's format is '{found}'; this build reads '{JOURNAL_BACKUP_V1}' and '{JOURNAL_BACKUP_FORMAT}'")]
    UnknownFormat { found: String },
    #[error(
        "the backup has no {SNAPSHOT_FILE} at '{0}': a backup without its snapshot is incomplete"
    )]
    MissingSnapshot(PathBuf),
    #[error("refused: '{0}' is a symbolic link; backups must hold regular files")]
    SymlinkNotAllowed(PathBuf),
    #[error("refused: '{0}' is not a regular file")]
    NotRegularFile(PathBuf),
    #[error("the backup's snapshot is {found} bytes; its inventory says {inventory}")]
    SizeMismatch { found: u64, inventory: u64 },
    #[error("the backup's snapshot sha256 is {found}; its inventory says {inventory}")]
    ChecksumMismatch { found: String, inventory: String },
    #[error("the backup's snapshot fails PRAGMA integrity_check: {reported}")]
    Integrity { reported: String },
    #[error("run '{run_id}' does not verify: {source}")]
    Chain {
        run_id: String,
        #[source]
        source: brokkr_core::envelope::ChainError,
    },
    #[error(
        "run '{run_id}' head is seq {found_seq} ({found_head}); the inventory's boundary \
         says seq {inventory_seq} ({inventory_head})"
    )]
    HeadMismatch {
        run_id: String,
        found_seq: u64,
        found_head: String,
        inventory_seq: u64,
        inventory_head: String,
    },
    #[error(
        "the snapshot holds run '{found}', where the inventory's boundary names '{inventory}'"
    )]
    BoundaryRun { found: String, inventory: String },
    #[error(
        "the snapshot holds {found_runs} runs and {found_events} events; the inventory's \
         boundary says {inventory_runs} runs and {inventory_events} events"
    )]
    CountsMismatch {
        found_runs: u64,
        found_events: u64,
        inventory_runs: u64,
        inventory_events: u64,
    },
    #[error(
        "the snapshot holds {count} events no run owns; the first is run '{run_id}' at seq {seq}"
    )]
    UnownedEvents {
        count: u64,
        run_id: String,
        seq: i64,
    },
    #[error(
        "the snapshot's event row for run '{run_id}' at SQL seq {seq} disagrees with its \
         envelope: its {field} is '{found}', and the envelope's is '{expected}'"
    )]
    RowMismatch {
        run_id: String,
        seq: i64,
        field: RowField,
        found: String,
        expected: String,
    },
    #[error("the snapshot's projections disagree: {first}")]
    ProjectionDisagreement { first: String },
    #[error("the journal records no '{key}' schema")]
    UnrecordedSchema { key: SchemaKey },
    #[error("refused: '{0}' is not a path SQLite can name")]
    UnnameablePath(PathBuf),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

/// Take one consistent snapshot of `store`'s journal into `options.to`,
/// and write the inventory that completes it.
pub fn backup(store: &Store, options: BackupOptions<'_>) -> Result<Backup, BackupError> {
    backup_through(store, options, &mut publish_noclobber)
}

/// [`backup`] with its one publish step handed in, so the test that proves
/// the inventory is written LAST can interrupt the second publish (ruling
/// 9). Production passes [`publish_noclobber`].
fn backup_through(
    store: &Store,
    options: BackupOptions<'_>,
    publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<Backup, BackupError> {
    let to = &literal::destination(options.to)?;
    let scratch = Scratch::in_directory(to);
    let temporary = vacuum_into(store, &scratch)?;
    sync_file(&temporary)?;
    let snapshot_store = Store::open_read_only(&temporary)?;
    let boundary = boundary_of(&snapshot_store, store.path(), options.now)?;
    let schemas = schemas_of(&snapshot_store, store.path(), options.projection)?;
    drop(snapshot_store);
    let snapshot = Snapshot {
        bytes: std::fs::metadata(&temporary)?.len(),
        sha256: sha256_file(&temporary)?,
    };
    let inventory = Inventory {
        format: JOURNAL_BACKUP_FORMAT.into(),
        engine: env!("CARGO_PKG_VERSION").into(),
        schemas,
        snapshot,
        boundary,
        excluded: EXCLUDED.to_vec(),
    };
    // The inventory's bound is a fact of its bytes, known before the first
    // publish: a backup whose inventory would exceed it is refused while
    // the destination is still empty, rather than after its snapshot has
    // landed.
    let inventory_bytes = inventory::serialize(&inventory, &to.join(INVENTORY_FILE))?;
    // The snapshot is published first and the inventory last: an
    // interrupted backup therefore leaves a snapshot with no inventory,
    // which [`restore`] refuses.
    publish(&temporary, &to.join(SNAPSHOT_FILE))
        .map_err(|error| backup_publish_error(error, to))?;
    sync_dir(to)?;
    let written = scratch.path(&format!("{INVENTORY_FILE}.tmp"));
    inventory::write(&inventory_bytes, &written)?;
    publish(&written, &to.join(INVENTORY_FILE)).map_err(|error| backup_publish_error(error, to))?;
    sync_dir(to)?;
    let boundary = inventory.boundary;
    Ok(Backup {
        to: to.to_path_buf(),
        bytes: inventory.snapshot.bytes,
        sha256: inventory.snapshot.sha256,
        runs: boundary.runs,
        events: boundary.events,
    })
}

/// Open a backup's `journal.db` read-only without following symlinks or
/// blocking on FIFOs, verifying the opened descriptor is a regular file.
fn open_snapshot(source: &Path) -> Result<File, BackupError> {
    let file = match inventory::open_nonblocking(source) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(BackupError::MissingSnapshot(source.to_path_buf()));
        }
        Err(error) if inventory::is_symlink_error(&error) => {
            return Err(BackupError::SymlinkNotAllowed(source.to_path_buf()));
        }
        Err(error) => return Err(error.into()),
    };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(BackupError::NotRegularFile(source.to_path_buf()));
    }
    Ok(file)
}

/// Verify a backup directory's `inventory.json` (including v1/v2
/// `schemas.orders` rules) and full snapshot integrity (`journal.db` size,
/// SHA-256, SQLite `PRAGMA integrity_check`, `schemas.orders`, boundary
/// counts/chains/heads, and projections) on a private `0700` scratch copy,
/// refusing symlinks and non-regular files on both `inventory.json` and
/// `journal.db`.
pub fn verify(from: &Path) -> Result<Backup, BackupError> {
    Ok(verify_with(from, &mut |_| {})?.0)
}

/// Workspace-internal verify returning the exact verified `inventory.json`
/// bytes read once during verification so callers (such as legacy
/// `verify-backup`) never re-read `from/inventory.json` across a TOCTOU window.
#[doc(hidden)]
pub fn verify_returning_inventory_bytes(from: &Path) -> Result<(Backup, Vec<u8>), BackupError> {
    verify_with(from, &mut |_| {})
}

/// [`verify`] with a seam inspecting the live private staging path before it is
/// dropped so tests prove `verify` itself stages inside an owner-only `0700`
/// directory and cleans it up on drop.
fn verify_with(
    from: &Path,
    inspect_stage: &mut dyn FnMut(&Path),
) -> Result<(Backup, Vec<u8>), BackupError> {
    let from = &crate::literal::literal(from)?;
    let (inventory, raw_inventory) = inventory::read_inventory(from)?;
    let source = from.join(SNAPSHOT_FILE);
    let file = open_snapshot(&source)?;
    let private_dir = PrivateVerifyDir::create()?;
    let copy_path = private_dir.snapshot_path();
    let reader = file.take(inventory.snapshot.bytes.saturating_add(1));
    let (found, sha256) = copy_and_hash(reader, &copy_path, true)?;
    inspect_stage(&copy_path);
    verify_copied_snapshot(&source, &copy_path, found, sha256, &inventory)?;
    Ok((
        Backup {
            to: from.to_path_buf(),
            bytes: inventory.snapshot.bytes,
            sha256: inventory.snapshot.sha256,
            runs: inventory.boundary.runs,
            events: inventory.boundary.events,
        },
        raw_inventory,
    ))
}

/// Restore the backup at `from` into the journal path `to`, which no file
/// or SQLite sidecar may occupy, after every check passed.
pub fn restore(from: &Path, to: &Path) -> Result<Restored, BackupError> {
    Ok(restore_through(from, to, &mut || {}, &mut publish_noclobber)?.0)
}

/// Workspace-internal restore returning the exact verified `inventory.json`
/// bytes read once during staging so callers (such as offline restore drills)
/// never re-read `from/inventory.json` across a TOCTOU window.
#[doc(hidden)]
pub fn restore_returning_inventory_bytes(
    from: &Path,
    to: &Path,
) -> Result<(Restored, Vec<u8>), BackupError> {
    restore_through(from, to, &mut || {}, &mut publish_noclobber)
}

/// Workspace-internal single-copy snapshot restore against already-verified
/// `inventory.json` bytes, avoiding copying a recovery bundle's `journal.db`
/// twice while verifying the exact `inventory.json` pinned by `bundle.json`.
#[doc(hidden)]
pub fn restore_with_inventory_bytes(
    snapshot_path: &Path,
    inventory_bytes: &[u8],
    to: &Path,
) -> Result<Restored, BackupError> {
    let (source, to) = (
        &crate::literal::literal(snapshot_path)?,
        &crate::literal::literal(to)?,
    );
    refuse_existing(to)?;
    let inv_path = parent_of(source).join(INVENTORY_FILE);
    let inventory = inventory::parse_inventory_bytes(&inv_path, inventory_bytes)?;
    restore_parsed_inventory(source, &inventory, to, &mut || {}, &mut publish_noclobber)
}

/// [`restore`] with verification and publish seams handed in, so tests can
/// prove a destination or SQLite sidecar appearing during verification or
/// publication is refused by name without leaving `to` published (decision
/// 0100 ruling 4). Production passes `&mut || {}` and [`publish_noclobber`].
fn restore_through(
    from: &Path,
    to: &Path,
    after_verify: &mut dyn FnMut(),
    publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(Restored, Vec<u8>), BackupError> {
    let (from, to) = (
        &crate::literal::literal(from)?,
        &crate::literal::literal(to)?,
    );
    refuse_existing(to)?;
    let (inventory, raw_inventory) = inventory::read_inventory(from)?;
    let restored = restore_parsed_inventory(
        &from.join(SNAPSHOT_FILE),
        &inventory,
        to,
        after_verify,
        publish,
    )?;
    Ok((restored, raw_inventory))
}

fn restore_parsed_inventory(
    source: &Path,
    inventory: &Inventory,
    to: &Path,
    after_verify: &mut dyn FnMut(),
    publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<Restored, BackupError> {
    let file = open_snapshot(source)?;
    let temporary = Temp::beside(to)?;
    // Copy one byte past the inventory's declared size so a file that grew
    // past the inventory is refused immediately before hashing unbounded bytes.
    let reader = file.take(inventory.snapshot.bytes.saturating_add(1));
    let (copied, sha256) = copy_and_hash(reader, temporary.path(), false)?;
    verify_copied_snapshot(source, temporary.path(), copied, sha256, inventory)?;
    after_verify();
    refuse_sidecars(to)?;
    let published_id = file_identity(temporary.path())?;
    publish(temporary.path(), to).map_err(|error| destination_error(error, to))?;
    temporary.disarm();
    if let Err(error) = sync_dir(parent_of(to)).and_then(|()| refuse_sidecars(to)) {
        // A failure after the publish must not leave the destination: the
        // restore reports a refusal, and a refusal writes nothing. Only unlink
        // if `to` still names the inode we published so a concurrent writer's
        // atomic replacement is never removed.
        remove_if_same_file(to, published_id);
        let _ = sync_dir(parent_of(to));
        return Err(error);
    }
    Ok(Restored {
        to: to.to_path_buf(),
        runs: inventory.boundary.runs,
        events: inventory.boundary.events,
    })
}

/// The names SQLite gives a journal's sidecars beside it: the hot rollback
/// journal, the write-ahead log and the WAL's shared-memory index. A
/// destination any of them occupies is refused, so a later writable open
/// cannot roll one into the restored bytes.
const SQLITE_SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

fn check_absent(occupied: &Path) -> Result<(), BackupError> {
    match std::fs::symlink_metadata(occupied) {
        Ok(_) => Err(BackupError::RestoreDestinationExists(
            occupied.to_path_buf(),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Refuse if any SQLite sidecar (`-journal`, `-wal`, `-shm`) occupies `to`.
fn refuse_sidecars(to: &Path) -> Result<(), BackupError> {
    for suffix in SQLITE_SIDECARS {
        let mut name = to.as_os_str().to_os_string();
        name.push(suffix);
        check_absent(&PathBuf::from(name))?;
    }
    Ok(())
}

/// Refuse a destination that already exists, of any kind — including a
/// symlink, which is why this asks the link itself and not its target —
/// or that any SQLite sidecar beside it occupies.
fn refuse_existing(to: &Path) -> Result<(), BackupError> {
    check_absent(to)?;
    refuse_sidecars(to)
}

/// Workspace-internal offline verification of one standalone SQLite journal
/// (such as a copy salvaged with SQLite `.recover`, #1000): opens the file
/// read-only, runs `PRAGMA integrity_check`, refuses unowned events, verifies
/// every run's envelopes, hash chain, SQL row identity, and projections, and
/// never writes or repairs the file.
#[doc(hidden)]
pub fn verify_journal_file(path: &Path) -> Result<(u64, u64), BackupError> {
    let store = Store::open_read_only(path)?;
    if integrity_of(&store).is_err() {
        return Err(StoreError::Damaged {
            journal: path.to_path_buf(),
            damage: crate::Damage::Malformed,
        }
        .into());
    }
    let boundary = boundary_of(&store, path, "")?;
    check_projections(&store)?;
    Ok((boundary.runs, boundary.events))
}

fn check_projections(store: &Store) -> Result<(), BackupError> {
    match store.summary_disagreements()?.into_iter().next() {
        Some(first) => Err(BackupError::ProjectionDisagreement {
            first: first.to_string(),
        }),
        None => Ok(()),
    }
}

/// The checks a copied snapshot must pass before it may be accepted: exact
/// byte length, SHA-256 digest, SQLite's own integrity, `schemas.orders`,
/// every chain with its boundary head, whole-table counts, and projections.
fn verify_copied_snapshot(
    source: &Path,
    path: &Path,
    found_bytes: u64,
    found_sha256: String,
    inventory: &Inventory,
) -> Result<(), BackupError> {
    if found_bytes != inventory.snapshot.bytes {
        return Err(BackupError::SizeMismatch {
            found: found_bytes,
            inventory: inventory.snapshot.bytes,
        });
    }
    if found_sha256 != inventory.snapshot.sha256 {
        return Err(BackupError::ChecksumMismatch {
            found: found_sha256,
            inventory: inventory.snapshot.sha256.clone(),
        });
    }
    let store = Store::open_read_only(path)?;
    integrity_of(&store)?;
    consistency::verify_orders_schema(&store, &inventory.schemas.orders)?;
    let boundary = boundary_of(&store, source, &inventory.boundary.taken_at)?;
    compared_boundary(&boundary, &inventory.boundary)?;
    check_projections(&store)
}

/// SQLite's `PRAGMA integrity_check`, which must answer exactly `ok`. A
/// failure prints one row per problem; every row is reported, and no row
/// is a refusal too (the operator's 2026-09-26 ruling).
fn integrity_of(store: &Store) -> Result<(), BackupError> {
    let mut statement = store.conn.prepare("PRAGMA integrity_check")?;
    // A pragma that cannot step is not the answer `ok` either; it is the
    // same refusal, with the database's own words.
    let rows = match statement
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
    {
        Ok(rows) => rows,
        Err(reported) => {
            return Err(BackupError::Integrity {
                reported: reported.to_string(),
            });
        }
    };
    if rows.as_slice() == ["ok"] {
        return Ok(());
    }
    Err(BackupError::Integrity {
        reported: rows.join("; "),
    })
}

/// The boundary a store's own pages record: every run, by id, with its
/// chain verified and its head taken from the chain's last event. The
/// counts are the whole tables', never the sum of what a reader loaded, so
/// an event no run owns is counted and then refused by name.
fn boundary_of(store: &Store, journal: &Path, taken_at: &str) -> Result<Boundary, BackupError> {
    let (runs, events): (u64, u64) = store.conn.query_row(
        "SELECT (SELECT count(*) FROM runs), (SELECT count(*) FROM events)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    consistency::refuse_unowned(store)?;
    let mut statement = store
        .conn
        .prepare("SELECT run_id FROM runs ORDER BY run_id")?;
    let run_ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut heads = Vec::with_capacity(runs as usize);
    for run_id in run_ids {
        let chain = consistency::chain(store, journal, &run_id)?;
        let (seq, chain_head) = chain
            .last()
            .map(|event| (event.seq, event.event_hash.clone()))
            .unwrap_or((0, ZERO_HASH.to_string()));
        heads.push(Head {
            run_id,
            seq,
            chain_head,
        });
    }
    Ok(Boundary {
        taken_at: taken_at.to_string(),
        runs,
        events,
        heads,
    })
}

/// Compare the boundary the snapshot records with the inventory's. Runs
/// are matched by id, and the first difference in the inventory's order
/// is the one named.
fn compared_boundary(found: &Boundary, inventory: &Boundary) -> Result<(), BackupError> {
    if found.runs != inventory.runs || found.events != inventory.events {
        return Err(BackupError::CountsMismatch {
            found_runs: found.runs,
            found_events: found.events,
            inventory_runs: inventory.runs,
            inventory_events: inventory.events,
        });
    }
    let mut found = found.heads.iter();
    let mut inventory = inventory.heads.iter();
    loop {
        match (found.next(), inventory.next()) {
            (None, None) => return Ok(()),
            (Some(found), Some(inventory)) if found.run_id != inventory.run_id => {
                return Err(BackupError::BoundaryRun {
                    found: found.run_id.clone(),
                    inventory: inventory.run_id.clone(),
                });
            }
            (Some(found), Some(inventory))
                if found.seq != inventory.seq || found.chain_head != inventory.chain_head =>
            {
                return Err(BackupError::HeadMismatch {
                    run_id: inventory.run_id.clone(),
                    found_seq: found.seq,
                    found_head: found.chain_head.clone(),
                    inventory_seq: inventory.seq,
                    inventory_head: inventory.chain_head.clone(),
                });
            }
            (Some(_), Some(_)) => {}
            (Some(found), None) => {
                return Err(BackupError::BoundaryRun {
                    found: found.run_id.clone(),
                    inventory: "<none>".into(),
                });
            }
            (None, Some(inventory)) => {
                return Err(BackupError::BoundaryRun {
                    found: "<none>".into(),
                    inventory: inventory.run_id.clone(),
                });
            }
        }
    }
}

/// The journal's recorded schema versions, read through the store's own
/// readers, and the projection version the taking build reads.
fn schemas_of(store: &Store, journal: &Path, projection: u32) -> Result<Schemas, BackupError> {
    let database = schema_version(&store.conn)?.ok_or(BackupError::UnrecordedSchema {
        key: SchemaKey::Database,
    })?;
    let queue = queue_schema(&store.conn)?.ok_or(BackupError::UnrecordedSchema {
        key: SchemaKey::Queue,
    })?;
    let orders =
        orders_schema(&store.conn).map_err(|error| crate::damage::classified(journal, error))?;
    Ok(Schemas {
        database,
        queue,
        projection,
        orders: OrdersSchema::Recorded(orders),
    })
}

/// `VACUUM INTO` one temporary file under `scratch`, retried through the
/// store's one busy handler. A retry that meets the file its own refused
/// attempt left behind fails as a refusal, never as a second snapshot.
fn vacuum_into(store: &Store, scratch: &Scratch) -> Result<PathBuf, BackupError> {
    let temporary = scratch.path("snapshot.db");
    // `literal::nameable` refused any other destination first; bound by
    // a_path_sqlite_cannot_name_is_refused_by_name.
    let named = temporary
        .to_str()
        .expect("a destination SQLite can name, joined with an ASCII file name");
    patiently("backup", store.patience, &store.path, || {
        Ok(store.conn.execute("VACUUM INTO ?1", params![named])?)
    })?;
    Ok(temporary)
}

/// The directory a path lives in, with an empty parent read as the
/// current directory (a bare file name has one).
#[doc(hidden)]
pub fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// A backup destination that is absent or an empty directory; anything
/// else is refused before a byte is written.
fn prepare_directory(to: &Path) -> Result<(), BackupError> {
    match std::fs::symlink_metadata(to) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            let mut entries = std::fs::read_dir(to)?;
            match entries.next() {
                Some(_) => Err(BackupError::BackupDestinationNotEmpty(to.to_path_buf())),
                None => Ok(()),
            }
        }
        Ok(_) => Err(BackupError::BackupDestinationNotDirectory(to.to_path_buf())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(to)?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// Opaque same-file identity used to guard post-publish rollback unlinks.
#[cfg(unix)]
#[doc(hidden)]
pub type FileIdentity = (u64, u64);

/// Opaque same-file identity placeholder on non-Unix platforms.
#[cfg(not(unix))]
#[doc(hidden)]
pub type FileIdentity = ();

/// Read `path`'s Unix `(dev, ino)` identity without following symlinks.
#[cfg(unix)]
#[doc(hidden)]
pub fn file_identity(path: &Path) -> std::io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

/// No-op identity placeholder on non-Unix platforms.
#[cfg(not(unix))]
#[doc(hidden)]
pub fn file_identity(_path: &Path) -> std::io::Result<FileIdentity> {
    Ok(())
}

/// Unlink `path` only when it still names `expected`'s `(dev, ino)`, so a
/// post-publish rollback never removes a concurrent writer's replacement.
///
/// POSIX and Linux have no atomic `unlink_by_inode` syscall, so the `lstat` +
/// `unlink` pair narrows the race window rather than eliminating it
/// kernel-atomically; callers that already hold or pin the parent directory fd
/// (`brokkr-cli`'s `unlink_if_same_at`) further eliminate parent-path symlink
/// re-resolution races.
#[cfg(unix)]
#[doc(hidden)]
pub fn remove_if_same_file(path: &Path, expected: FileIdentity) {
    if file_identity(path).ok() == Some(expected) {
        let _ = std::fs::remove_file(path);
    }
}

/// Unlink `path` unconditionally on non-Unix platforms where `(dev, ino)` is
/// unavailable via `std::os::unix`.
#[cfg(not(unix))]
#[doc(hidden)]
pub fn remove_if_same_file(path: &Path, _expected: FileIdentity) {
    let _ = std::fs::remove_file(path);
}

/// Publish `temporary` as `final_path` without ever writing over a file
/// that is already there. A hard link refuses an existing name atomically;
/// the temporary is then removed, leaving one name for the inode.
fn publish_noclobber(temporary: &Path, final_path: &Path) -> std::io::Result<()> {
    std::fs::hard_link(temporary, final_path)?;
    let _ = std::fs::remove_file(temporary);
    Ok(())
}

/// Map a publish failure on backup to the empty-place refusal when the
/// name appeared in the race, and to the io error otherwise.
fn backup_publish_error(error: std::io::Error, to: &Path) -> BackupError {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        BackupError::BackupDestinationNotEmpty(to.to_path_buf())
    } else {
        BackupError::Io(error)
    }
}

/// Map a publish failure on restore to the destination refusal when the
/// name appeared in the race, and to the io error otherwise.
fn destination_error(error: std::io::Error, to: &Path) -> BackupError {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        BackupError::RestoreDestinationExists(to.to_path_buf())
    } else {
        BackupError::Io(error)
    }
}

/// Stream `reader` into `writer` using a fixed 64 KiB buffer while computing
/// its byte count and lowercase hex SHA-256 digest in one pass.
#[doc(hidden)]
pub fn stream_copy_and_hash(
    mut reader: impl Read,
    mut writer: impl Write,
) -> std::io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        hasher.update(&buffer[..read]);
        total = total.saturating_add(read as u64);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// Stream `reader` into a brand-new owner-only (`0o600`) file at `to` while
/// computing its SHA-256 in one pass. `private` skips fsync for temporary
/// verification copies; restore syncs the destination copy before publish.
fn copy_and_hash(
    reader: impl Read,
    to: &Path,
    private: bool,
) -> Result<(u64, String), BackupError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut target = options.open(to)?;
    let (total, sha256) = stream_copy_and_hash(reader, &mut target)?;
    if !private {
        target.sync_all()?;
    }
    Ok((total, sha256))
}

/// fsync one file already written.
fn sync_file(path: &Path) -> Result<(), BackupError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

/// fsync a directory, so a published name survives a power loss, reusing the
/// crate's single directory-sync policy ([`crate::ports::sync_dir`]).
fn sync_dir(dir: &Path) -> Result<(), BackupError> {
    Ok(crate::ports::sync_dir(dir)?)
}

/// The SHA-256 of a file's bytes, in lowercase hex.
fn sha256_file(path: &Path) -> Result<String, BackupError> {
    Ok(stream_copy_and_hash(File::open(path)?, std::io::sink())?.1)
}

#[cfg(test)]
use consistency::OrdersSchemaMismatch;
use temp::{PrivateVerifyDir, Scratch, Temp};

mod consistency;
mod inventory;
mod literal;
mod temp;

#[cfg(test)]
mod tests;
