//! Stage opencode's Google AI Ultra credential row into the seat's private
//! `OPENCODE_DB` without modifying or linking the operator's database (#1705).

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use brokkr_protocol::adapter_data::OPENCODE_ULTRA_ROUTE;
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, OpenFlags};
use serde_json::Value;

use super::launch::Store;
use crate::drivers::secret_mask::StagedRead;
pub(super) use crate::drivers::ultra_json::SecretWalkError;
use crate::drivers::ultra_json::{
    recorded_entry_metadata, walk_members, walk_value, RawJson, WalkLevel, WalkRules,
    WalkViolation, MIN_STAGED_SECRET_BYTES,
};

const MASK_NAME: &str = "GOOGLE_AI_PLAN_CREDENTIAL";
pub(crate) const SIGN_IN: &str = "opencode auth login google-ai-plan --standalone";
const HISTORY_TABLE: &str = "__brokkr_secret_history";
const HISTORY_TRIGGERS: [&str; 3] = [
    "__brokkr_secret_insert",
    "__brokkr_secret_update",
    "__brokkr_secret_delete",
];

/// Recorded public schema field names of opencode 2.5+'s `google-ai-plan`
/// credential JSON. Any other member name is redacted before reaching an error
/// message so initial validation never echoes raw sensitive keys.
const KNOWN_FIELDS: &[&str] = &[
    "type",
    "methodID",
    "refresh",
    "access",
    "expires",
    "metadata",
    "email",
    "sub",
    "dpopKey",
    "dpopNonce",
    "kty",
    "crv",
    "x",
    "y",
    "d",
    "ext",
];

const WALK_RULES: WalkRules = WalkRules {
    mask_name: MASK_NAME,
    known_fields: KNOWN_FIELDS,
    dpop_metadata: is_recorded_dpop_metadata,
    entry_metadata: is_recorded_entry_metadata,
    metadata_container: Some("metadata"),
};

fn walk_error(violation: WalkViolation) -> StageError {
    StageError::Walk(violation.into_error("opencode", OPENCODE_ULTRA_ROUTE))
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StageError {
    #[error(
        "not_logged_in: opencode could not read a {OPENCODE_ULTRA_ROUTE} credential; run `{SIGN_IN}`"
    )]
    SignIn,
    #[error(
        "opencode's {OPENCODE_ULTRA_ROUTE} store contains multiple active credentials and cannot be safely staged"
    )]
    DuplicateCredential,
    #[error(transparent)]
    Walk(#[from] SecretWalkError),
    #[error("could not write opencode's private {OPENCODE_ULTRA_ROUTE} database: {0}")]
    Write(String),
}

type MigrationRows = (Vec<String>, Vec<Vec<SqlValue>>);
type HistoryRow = (Option<String>, Option<String>);

struct ExtractedSql {
    ddl: Vec<String>,
    migrations: Option<MigrationRows>,
    columns: Vec<String>,
    rows: Vec<Vec<SqlValue>>,
}

struct ExtractedRow {
    ddl: Vec<String>,
    migrations: Option<MigrationRows>,
    columns: Vec<String>,
    values: Vec<SqlValue>,
    secrets: Vec<(&'static str, Vec<u8>)>,
}

struct SnapshotGuard {
    _dir: tempfile::TempDir,
    conn: Connection,
}

impl SnapshotGuard {
    fn conn(&self) -> &Connection {
        &self.conn
    }
}

fn sign_in_err<E>(_: E) -> StageError {
    StageError::SignIn
}

fn write_io_err(err: io::Error) -> StageError {
    StageError::Write(err.kind().to_string())
}

fn write_sql_err(err: rusqlite::Error) -> StageError {
    StageError::Write(err.to_string())
}

pub(super) fn operator_db() -> Result<PathBuf, StageError> {
    operator_db_from(|name| std::env::var_os(name))
}

fn operator_db_from(read: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf, StageError> {
    let data = match read("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(
            read("HOME")
                .filter(|value| !value.is_empty())
                .ok_or(StageError::SignIn)?,
        )
        .join(".local/share"),
    };
    Ok(data.join("opencode/opencode.db"))
}

pub(super) fn stage(
    store: &Store,
    stage_root: &Path,
) -> Result<Vec<(&'static str, Vec<u8>)>, StageError> {
    let source = operator_db()?;
    stage_from(&source, store, stage_root)
}

pub(super) fn stage_from(
    source: &Path,
    store: &Store,
    stage_root: &Path,
) -> Result<Vec<(&'static str, Vec<u8>)>, StageError> {
    let opened = open_operator_readonly(source, stage_root)?;
    let extracted = extract_credential(opened.conn())?;
    drop(opened);
    write_private_db(store, &extracted)?;
    Ok(extracted.secrets)
}

/// Re-read secret strings from the seat's private `OPENCODE_DB` after a turn
/// so an in-turn access token or DPoP nonce refresh is masked too. Any
/// unreadable, malformed or entry-less database refuses the turn rather than
/// silently supplying no masks or skipping invalid JSON.
pub(super) fn read_refreshed_secrets(db_path: &Path) -> StagedRead {
    match read_refreshed_secrets_inner(db_path) {
        Ok(read) => read,
        Err(_) => StagedRead::Unparseable,
    }
}

fn read_refreshed_secrets_inner(db_path: &Path) -> rusqlite::Result<StagedRead> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let columns = table_columns(&conn, "credential")?;
    let mut secrets = Vec::new();
    collect_current_labels(&conn, &columns, &mut secrets)?;
    if !has_column(&columns, "value") {
        return Ok(StagedRead::Invalid { secrets });
    }
    let (valid, current_raw, mut invalid) = current_credential(&conn, &columns, &mut secrets)?;
    let Some(history) = read_history(&conn, &columns)? else {
        return Ok(StagedRead::Invalid { secrets });
    };
    let current = current_raw.as_deref();
    invalid |= collect_history_secrets(history, current, &mut secrets);
    if invalid || valid != 1 {
        return Ok(StagedRead::Invalid { secrets });
    }
    Ok(StagedRead::Valid(secrets))
}

fn collect_current_labels(
    conn: &Connection,
    columns: &[String],
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
) -> rusqlite::Result<()> {
    if has_column(columns, "label") {
        for label in read_cells(conn, "label")? {
            push_label(label, secrets);
        }
    }
    Ok(())
}

fn current_credential(
    conn: &Connection,
    columns: &[String],
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
) -> rusqlite::Result<(usize, Option<String>, bool)> {
    let (valid, mut invalid) = collect_credential_values(conn, secrets)?;
    let plan_rows = if has_column(columns, "integration_id") {
        read_plan_rows(conn, columns)?
    } else {
        Vec::new()
    };
    let value_idx = column_index(columns, "value").expect("value column checked above");
    let current_raw = match plan_rows.as_slice() {
        [row] => match row.get(value_idx) {
            Some(SqlValue::Text(raw)) => Some(raw.clone()),
            _ => {
                invalid = true;
                None
            }
        },
        _ => {
            invalid = true;
            None
        }
    };
    Ok((valid, current_raw, invalid))
}

fn collect_history_secrets(
    history: Vec<HistoryRow>,
    current_raw: Option<&str>,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
) -> bool {
    let mut invalid = history.is_empty();
    let mut current_recorded = false;
    for (value, label) in history {
        push_label(label, secrets);
        match value {
            None => invalid = true,
            Some(raw) => {
                if current_raw == Some(raw.as_str()) {
                    current_recorded = true;
                }
                invalid |= collect_history_value(&raw, secrets);
            }
        }
    }
    invalid || (current_raw.is_some() && !current_recorded)
}

fn collect_history_value(raw: &str, secrets: &mut Vec<(&'static str, Vec<u8>)>) -> bool {
    match check_credential_json(raw) {
        CredentialCheck::Valid(found) => {
            secrets.extend(found);
            false
        }
        CredentialCheck::Invalid { secrets: found, .. } => {
            secrets.extend(found);
            true
        }
        CredentialCheck::Unparseable => true,
    }
}

fn push_label(label: Option<String>, secrets: &mut Vec<(&'static str, Vec<u8>)>) {
    if let Some(label) = label.filter(|label| label.len() >= MIN_STAGED_SECRET_BYTES) {
        secrets.push((MASK_NAME, label.into_bytes()));
    }
}

fn collect_credential_values(
    conn: &Connection,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
) -> rusqlite::Result<(usize, bool)> {
    let mut valid = 0_usize;
    let mut invalid = false;
    for cell in read_cells(conn, "value")? {
        match cell {
            None => invalid = true,
            Some(raw) => match check_credential_json(&raw) {
                CredentialCheck::Valid(found) => {
                    secrets.extend(found);
                    valid += 1;
                }
                CredentialCheck::Invalid { secrets: found, .. } => {
                    secrets.extend(found);
                    invalid = true;
                }
                CredentialCheck::Unparseable => invalid = true,
            },
        }
    }
    Ok((valid, invalid))
}

fn read_history(
    conn: &Connection,
    columns: &[String],
) -> rusqlite::Result<Option<Vec<HistoryRow>>> {
    if !history_wired(conn, columns)? {
        return Ok(None);
    }
    let sql = format!("SELECT \"value\", \"label\" FROM \"{HISTORY_TABLE}\"");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| Ok((cell_text(row, 0)?, cell_text(row, 1)?)))?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map(Some)
}

fn history_wired(conn: &Connection, columns: &[String]) -> rusqlite::Result<bool> {
    let history_columns = table_columns(conn, HISTORY_TABLE)?;
    if history_columns.len() != 2
        || !history_columns[0].eq_ignore_ascii_case("value")
        || !history_columns[1].eq_ignore_ascii_case("label")
    {
        return Ok(false);
    }
    let mut stmt =
        conn.prepare("SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE type = 'trigger'")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let actual = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let expected = history_triggers(columns);
    if actual.len() != expected.len() {
        return Ok(false);
    }
    for (name, trigger_sql) in expected {
        let Some((_, stored)) = actual.iter().find(|(actual_name, _)| actual_name == name) else {
            return Ok(false);
        };
        if normalized_sql(stored) != normalized_sql(&trigger_sql) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn normalized_sql(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cell_text(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    match row.get::<_, SqlValue>(idx)? {
        SqlValue::Text(text) => Ok(Some(text)),
        _ => Ok(None),
    }
}

fn read_cells(conn: &Connection, column: &str) -> rusqlite::Result<Vec<Option<String>>> {
    let sql = format!("SELECT {} FROM \"credential\"", quote_ident(column));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| cell_text(row, 0))?;
    rows.collect()
}

fn open_operator_readonly(source: &Path, stage_root: &Path) -> Result<SnapshotGuard, StageError> {
    open_operator_readonly_with(source, stage_root, &mut || {})
}

fn open_operator_readonly_with(
    source: &Path,
    stage_root: &Path,
    between_copies: &mut dyn FnMut(),
) -> Result<SnapshotGuard, StageError> {
    let wal = sidecar_path(source, "-wal");
    open_wal_snapshot_with(source, &wal, stage_root, between_copies)
}

/// How many stable file-stamp attempts a snapshot makes before refusing.
/// A concurrent SQLite checkpoint between copying the main database and its
/// WAL changes at least one stamp, so the torn pair is discarded and retried.
const SNAPSHOT_ATTEMPTS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
}

fn file_stamp(path: &Path) -> Result<FileStamp, StageError> {
    let meta = fs::symlink_metadata(path).map_err(sign_in_err)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(StageError::SignIn);
    }
    Ok(stamp_of(&meta))
}

fn optional_file_stamp(path: &Path) -> Result<Option<FileStamp>, StageError> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(sign_in_err(error)),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => Err(StageError::SignIn),
        Ok(meta) => Ok(Some(stamp_of(&meta))),
    }
}

fn stamp_of(meta: &fs::Metadata) -> FileStamp {
    FileStamp {
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.size(),
        mtime: meta.mtime(),
        mtime_nsec: meta.mtime_nsec(),
        ctime: meta.ctime(),
        ctime_nsec: meta.ctime_nsec(),
    }
}

fn ensure_no_rollback_journal(source: &Path) -> Result<(), StageError> {
    match fs::symlink_metadata(sidecar_path(source, "-journal")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.is_file() && meta.len() == 0 => Ok(()),
        _ => Err(StageError::SignIn),
    }
}

fn open_wal_snapshot_with(
    source: &Path,
    wal: &Path,
    stage_root: &Path,
    between_copies: &mut dyn FnMut(),
) -> Result<SnapshotGuard, StageError> {
    let dir = tempfile::Builder::new()
        .prefix("wal-read-")
        .tempdir_in(stage_root)
        .map_err(write_io_err)?;
    let copy_db = dir.path().join("opencode.db");
    let copy_wal = sidecar_path(&copy_db, "-wal");
    for _ in 0..SNAPSHOT_ATTEMPTS {
        if let Some(conn) = try_wal_snapshot_copy(source, wal, &copy_db, &copy_wal, between_copies)?
        {
            return Ok(SnapshotGuard { _dir: dir, conn });
        }
    }
    Err(StageError::SignIn)
}

fn try_wal_snapshot_copy(
    source: &Path,
    wal: &Path,
    copy_db: &Path,
    copy_wal: &Path,
    between_copies: &mut dyn FnMut(),
) -> Result<Option<Connection>, StageError> {
    let _ = fs::remove_file(copy_db);
    let _ = fs::remove_file(copy_wal);
    ensure_no_rollback_journal(source)?;
    let before_db = file_stamp(source)?;
    let before_wal = optional_file_stamp(wal)?;
    copy_private_file(source, copy_db).map_err(sign_in_err)?;
    between_copies();
    ensure_no_rollback_journal(source)?;
    if before_wal.is_some() && copy_private_file(wal, copy_wal).is_err() {
        // A last-connection checkpoint can remove the WAL between the
        // stamp and the copy; any failed copy invalidates this pair and
        // the next attempt re-stamps both files, refusing after the bound.
        return Ok(None);
    }
    let after_db = file_stamp(source)?;
    let after_wal = optional_file_stamp(wal)?;
    if before_db != after_db || before_wal != after_wal {
        return Ok(None);
    }
    if after_wal.is_none_or(|stamp| stamp.len == 0) {
        let _ = fs::remove_file(copy_wal);
    }
    let conn = Connection::open_with_flags(
        copy_db,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sign_in_err)?;
    Ok(Some(conn))
}

fn copy_private_file(src: &Path, dst: &Path) -> io::Result<()> {
    let mut reader = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(src)?;
    if !reader.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dst)?;
    io::copy(&mut reader, &mut writer)?;
    Ok(())
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(suffix);
    PathBuf::from(raw)
}

fn extract_credential(conn: &Connection) -> Result<ExtractedRow, StageError> {
    let sql = extract_sql(conn).map_err(sign_in_err)?;
    let value_idx = column_index(&sql.columns, "value").ok_or(StageError::SignIn)?;
    let values = match sql.rows.len() {
        0 => return Err(StageError::SignIn),
        1 => sql.rows.into_iter().next().expect("checked len == 1"),
        _ => return Err(StageError::DuplicateCredential),
    };
    let raw_value = match &values[value_idx] {
        SqlValue::Text(text) => text.as_str(),
        _ => return Err(StageError::SignIn),
    };
    let mut secrets = validate_credential_json(raw_value)?;
    if let Some(label_idx) = column_index(&sql.columns, "label") {
        if let SqlValue::Text(label) = &values[label_idx] {
            if label.len() >= MIN_STAGED_SECRET_BYTES {
                secrets.push((MASK_NAME, label.as_bytes().to_vec()));
            }
        }
    }
    Ok(ExtractedRow {
        ddl: sql.ddl,
        migrations: sql.migrations,
        columns: sql.columns,
        values,
        secrets,
    })
}

fn extract_sql(conn: &Connection) -> rusqlite::Result<ExtractedSql> {
    let ddl = read_schema_ddl(conn)?;
    let columns = table_columns(conn, "credential")?;
    let rows = if has_column(&columns, "integration_id") && has_column(&columns, "value") {
        read_plan_rows(conn, &columns)?
    } else {
        Vec::new()
    };
    let migrations = read_drizzle_migrations(conn)?;
    Ok(ExtractedSql {
        ddl,
        migrations,
        columns,
        rows,
    })
}

fn read_schema_ddl(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT sql FROM sqlite_master \
         WHERE type IN ('table', 'index') \
         AND name NOT LIKE 'sqlite_%' \
         AND sql IS NOT NULL \
         ORDER BY CASE type WHEN 'table' THEN 0 ELSE 1 END, rowid",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    rows.collect()
}

fn table_columns(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let sql = format!("PRAGMA table_info({})", quote_ident(table));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    rows.collect()
}

fn query_rows(
    stmt: &mut rusqlite::Statement<'_>,
    params: impl rusqlite::Params,
    width: usize,
) -> rusqlite::Result<Vec<Vec<SqlValue>>> {
    let rows = stmt.query_map(params, |row| {
        (0..width)
            .map(|idx| row.get::<_, SqlValue>(idx))
            .collect::<rusqlite::Result<Vec<_>>>()
    })?;
    rows.collect()
}

fn active_column(columns: &[String]) -> Option<&str> {
    columns
        .iter()
        .find(|name| name.eq_ignore_ascii_case("active"))
        .map(String::as_str)
}

fn column_index(columns: &[String], name: &str) -> Option<usize> {
    columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case(name))
}

fn has_column(columns: &[String], name: &str) -> bool {
    column_index(columns, name).is_some()
}

fn read_plan_rows(conn: &Connection, columns: &[String]) -> rusqlite::Result<Vec<Vec<SqlValue>>> {
    let Some(active) = active_column(columns) else {
        return Ok(Vec::new());
    };
    let select_list = quoted_list(columns);
    let active = quote_ident(active);
    let sql = format!(
        "SELECT {select_list} FROM \"credential\" WHERE \"integration_id\" = ?1 \
         AND {active} = 1 AND typeof({active}) = 'integer'"
    );
    let mut stmt = conn.prepare(&sql)?;
    query_rows(&mut stmt, [OPENCODE_ULTRA_ROUTE], columns.len())
}

fn read_drizzle_migrations(conn: &Connection) -> rusqlite::Result<Option<MigrationRows>> {
    let columns = table_columns(conn, "__drizzle_migrations")?;
    if columns.is_empty() {
        return Ok(None);
    }
    let select_list = quoted_list(&columns);
    let sql = format!("SELECT {select_list} FROM \"__drizzle_migrations\"");
    let mut stmt = conn.prepare(&sql)?;
    let rows = query_rows(&mut stmt, [], columns.len())?;
    Ok(Some((columns, rows)))
}

fn write_private_db(store: &Store, extracted: &ExtractedRow) -> Result<(), StageError> {
    store.create_database().map_err(write_io_err)?;
    write_db_tx(&store.database(), extracted).map_err(write_sql_err)
}

fn write_db_tx(db_path: &Path, extracted: &ExtractedRow) -> rusqlite::Result<()> {
    let mut conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let tx = conn.transaction()?;
    for stmt in &extracted.ddl {
        tx.execute_batch(stmt)?;
    }
    create_history(&tx, &extracted.columns)?;
    if let Some((columns, rows)) = &extracted.migrations {
        insert_rows(&tx, "__drizzle_migrations", columns, rows)?;
    }
    let credential_rows = std::slice::from_ref(&extracted.values);
    insert_rows(&tx, "credential", &extracted.columns, credential_rows)?;
    tx.commit()
}

fn history_triggers(columns: &[String]) -> [(&'static str, String); 3] {
    let has_label = has_column(columns, "label");
    let (new_label, old_label) = if has_label {
        ("NEW.\"label\"", "OLD.\"label\"")
    } else {
        ("NULL", "NULL")
    };
    [
        (
            HISTORY_TRIGGERS[0],
            format!(
                r#"CREATE TRIGGER "{insert}" AFTER INSERT ON "credential" BEGIN
  INSERT INTO "{HISTORY_TABLE}" ("value", "label") VALUES (NEW."value", {new_label});
END"#,
                insert = HISTORY_TRIGGERS[0],
            ),
        ),
        (
            HISTORY_TRIGGERS[1],
            format!(
                r#"CREATE TRIGGER "{update}" AFTER UPDATE ON "credential" BEGIN
  INSERT INTO "{HISTORY_TABLE}" ("value", "label") VALUES (OLD."value", {old_label});
  INSERT INTO "{HISTORY_TABLE}" ("value", "label") VALUES (NEW."value", {new_label});
END"#,
                update = HISTORY_TRIGGERS[1],
            ),
        ),
        (
            HISTORY_TRIGGERS[2],
            format!(
                r#"CREATE TRIGGER "{delete}" AFTER DELETE ON "credential" BEGIN
  INSERT INTO "{HISTORY_TABLE}" ("value", "label") VALUES (OLD."value", {old_label});
END"#,
                delete = HISTORY_TRIGGERS[2],
            ),
        ),
    ]
}

fn create_history(conn: &Connection, columns: &[String]) -> rusqlite::Result<()> {
    let mut sql = format!(r#"CREATE TABLE "{HISTORY_TABLE}" ("value" TEXT, "label" TEXT)"#);
    for (_, trigger) in history_triggers(columns) {
        sql.push_str(";\n");
        sql.push_str(&trigger);
    }
    sql.push(';');
    conn.execute_batch(&sql)?;
    stamp_database_generation(conn)
}

/// Give each staged database a random generation in its SQLite header so the
/// database watch can tell the file Brokkr created from a replacement or
/// replayed template even when its history looks like a valid append.
fn stamp_database_generation(conn: &Connection) -> rusqlite::Result<()> {
    let nonce = uuid::Uuid::new_v4();
    stamp_database_generation_with(conn, nonce.as_bytes())
}

fn stamp_database_generation_with(conn: &Connection, nonce: &[u8; 16]) -> rusqlite::Result<()> {
    let generation = signed_pragma_word(u32::from_le_bytes(
        nonce[..4].try_into().expect("four bytes"),
    ));
    let tag = signed_pragma_word(u32::from_le_bytes(
        nonce[4..8].try_into().expect("four bytes"),
    ));
    conn.pragma_update(None, "user_version", generation)?;
    conn.pragma_update(None, "application_id", tag)
}

/// SQLite parses both header pragmas as signed 32-bit integers and stores a
/// non-zero value verbatim. Remap a zero word so a generation can never
/// collapse to SQLite's "unset" header, where two staged databases would
/// otherwise share the same identity.
fn signed_pragma_word(word: u32) -> i32 {
    match i32::from_le_bytes(word.to_le_bytes()) {
        0 => 1,
        signed => signed,
    }
}

fn insert_rows(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    columns: &[String],
    rows: &[Vec<SqlValue>],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let col_list = quoted_list(columns);
    let placeholders = vec!["?"; columns.len()].join(", ");
    let sql = format!(
        "INSERT INTO {} ({col_list}) VALUES ({placeholders})",
        quote_ident(table)
    );
    let mut stmt = tx.prepare(&sql)?;
    for row in rows {
        stmt.execute(params_from_iter(row.iter()))?;
    }
    Ok(())
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn quoted_list(columns: &[String]) -> String {
    columns
        .iter()
        .map(|name| quote_ident(name))
        .collect::<Vec<_>>()
        .join(", ")
}

enum CredentialCheck {
    Valid(Vec<(&'static str, Vec<u8>)>),
    Invalid {
        error: StageError,
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
    Unparseable,
}

fn validate_credential_json(raw: &str) -> Result<Vec<(&'static str, Vec<u8>)>, StageError> {
    match check_credential_json(raw) {
        CredentialCheck::Valid(secrets) => Ok(secrets),
        CredentialCheck::Invalid { error, .. } => Err(error),
        CredentialCheck::Unparseable => Err(StageError::SignIn),
    }
}

fn check_credential_json(raw: &str) -> CredentialCheck {
    let doc: RawJson = match serde_json::from_str(raw) {
        Ok(doc) => doc,
        Err(_) => return CredentialCheck::Unparseable,
    };
    let entries = match doc {
        RawJson::Object(entries) => entries,
        other => {
            let mut secrets = Vec::new();
            let mut ignored = None;
            walk_value(
                &WALK_RULES,
                OPENCODE_ULTRA_ROUTE,
                false,
                &other,
                &mut secrets,
                &mut ignored,
                walk_error,
            );
            return CredentialCheck::Invalid {
                error: StageError::SignIn,
                secrets,
            };
        }
    };
    let mut secrets = Vec::new();
    let mut violation = None;
    walk_members(
        &WALK_RULES,
        "",
        &entries,
        WalkLevel {
            skip_entry_metadata: true,
            allow_dpop_at_level: true,
        },
        &mut secrets,
        &mut violation,
        &walk_error,
    );
    let error =
        violation.or_else(|| (!has_oauth_credential(&entries)).then_some(StageError::SignIn));
    match error {
        Some(error) => CredentialCheck::Invalid { error, secrets },
        None => CredentialCheck::Valid(secrets),
    }
}

/// The measured `google-ai-plan` row carries the OAuth discriminator
/// (`type: "oauth"`, `methodID: "google"`) and its refresh and access tokens.
/// A row with only metadata, a non-OAuth type or another method is a
/// malformed login and must not reach a launch.
fn has_oauth_credential(entries: &[(String, RawJson)]) -> bool {
    let string_field = |name: &str| {
        entries
            .iter()
            .any(|(key, value)| key == name && matches!(value, RawJson::String(_)))
    };
    string_field("refresh")
        && string_field("access")
        && entries.iter().any(|(key, value)| {
            key == "type" && matches!(value, RawJson::String(text) if text == "oauth")
        })
        && entries.iter().any(|(key, value)| {
            key == "methodID" && matches!(value, RawJson::String(text) if text == "google")
        })
}

fn is_recorded_entry_metadata(key: &str, value: &RawJson) -> bool {
    recorded_entry_metadata(key, value, &["type", "methodID"])
}

fn is_recorded_dpop_metadata(key: &str, value: &RawJson) -> bool {
    matches!(
        (key, value),
        ("kty" | "crv", RawJson::String(_)) | ("ext", RawJson::Scalar(Value::Bool(_)))
    )
}

#[cfg(test)]
pub(crate) mod tests;
