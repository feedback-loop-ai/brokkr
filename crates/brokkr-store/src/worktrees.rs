//! Additive journal storage for Brokkr-managed worktree records (decision 0138
//! ruling 1): keyed uniquely by work order (`WO-<n>`) or entry (`entry-<id>`),
//! storing path, realm, branch, resolved base commit OID, and typed state.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use brokkr_core::worktree::{CommitOid, TreeKey, TreeState};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use thiserror::Error;

use crate::schema::all_present;
use crate::{now_rfc3339, patiently, Damage, Store, StoreError};

const WORKTREES_SCHEMA_KEY: &str = "worktrees_schema";
const WORKTREES_SCHEMA: u32 = 1;
const PATH_INDEX: &str = "worktrees_path_unique";
const BRANCH_INDEX: &str = "worktrees_branch_unique";
const IMMUTABLE_GUARD: &str = "worktrees_identity_immutable";
const NO_DELETE_GUARD: &str = "worktrees_no_delete";

const MIGRATION_WORKTREES_V1: &str = r#"
CREATE TABLE IF NOT EXISTS worktrees (
    tree_key TEXT NOT NULL,
    path TEXT NOT NULL,
    realm TEXT NOT NULL,
    branch TEXT NOT NULL,
    base_oid TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('active', 'removed')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (realm, tree_key)
);
CREATE UNIQUE INDEX IF NOT EXISTS worktrees_path_unique ON worktrees (path);
CREATE UNIQUE INDEX IF NOT EXISTS worktrees_branch_unique ON worktrees (realm, branch);
CREATE TRIGGER IF NOT EXISTS worktrees_identity_immutable
    BEFORE UPDATE OF tree_key, path, realm, branch, base_oid, created_at ON worktrees
    BEGIN SELECT RAISE(ABORT, 'worktree identity columns are immutable'); END;
CREATE TRIGGER IF NOT EXISTS worktrees_no_delete
    BEFORE DELETE ON worktrees
    BEGIN SELECT RAISE(ABORT, 'worktree records are not deleted'); END;
"#;

/// A journaled Brokkr-managed worktree record (decision 0138 ruling 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRecord {
    pub key: TreeKey,
    pub path: PathBuf,
    pub realm: String,
    pub branch: String,
    pub base: CommitOid,
    pub state: TreeState,
    pub created_at: String,
}

/// Fields supplied when inserting a new worktree record into a journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewTreeRecord<'a> {
    pub key: &'a TreeKey,
    pub path: &'a Path,
    pub realm: &'a str,
    pub branch: &'a str,
    pub base: &'a CommitOid,
    pub state: TreeState,
}

impl NewTreeRecord<'_> {
    /// Materialize the owned [`TreeRecord`] stamped with `created_at`
    /// (shared by SQLite and PostgreSQL insert paths; decision 0071 ruling 5).
    pub fn to_record(&self, created_at: &str) -> TreeRecord {
        TreeRecord {
            key: self.key.clone(),
            path: self.path.to_path_buf(),
            realm: self.realm.to_string(),
            branch: self.branch.to_string(),
            base: self.base.clone(),
            state: self.state,
            created_at: created_at.to_string(),
        }
    }
}

/// Details of a mismatched worktree branch name, boxed inside
/// [`WorktreeRefusal::BranchMismatch`] to keep [`StoreError`] compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchMismatch {
    pub key: TreeKey,
    pub expected: String,
    pub found: String,
}

/// A worktree-record read or write refused by the journal (decision 0138 ruling 1).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorktreeRefusal {
    #[error("this build does not read worktree storage version {0}")]
    SchemaMismatch(u32),
    #[error("worktree record for '{0}' already exists; a second record for one key is refused")]
    DuplicateKey(TreeKey),
    #[error("worktree path '{}' is already registered to another tree record", .0.display())]
    DuplicatePath(PathBuf),
    #[error("worktree branch '{0}' is already registered to another tree record")]
    DuplicateBranch(String),
    #[error("no worktree record exists for '{0}'")]
    Unknown(TreeKey),
    #[error("worktree path '{}' is not absolute", .0.display())]
    RelativePath(PathBuf),
    #[error("worktree path '{}' is not valid UTF-8", .0.display())]
    NonUtf8Path(PathBuf),
    #[error(
        "worktree path '{}' exceeds maximum symlink depth (possible symlink cycle)",
        .0.display()
    )]
    SymlinkCycle(PathBuf),
    #[error("worktree realm name must not be empty")]
    BlankRealm,
    #[error("worktree branch for '{}' must be '{}', found '{}'", .0.key, .0.expected, .0.found)]
    BranchMismatch(Box<BranchMismatch>),
    #[error("worktree '{key}' cannot transition from '{from}' to '{to}'")]
    InvalidTransition {
        key: TreeKey,
        from: TreeState,
        to: TreeState,
    },
    #[error("worktrees column '{column}' holds invalid value '{value}'")]
    CorruptRow { column: &'static str, value: String },
}

/// Maximum symlink/normalization resolution steps before stopping fail-closed
/// on a symlink cycle (matching Linux's `SYMLOOP_MAX`).
const MAX_SYMLINK_DEPTH: usize = 40;

enum PathStep {
    Root(OsString),
    Parent,
    Normal(OsString),
}

fn push_steps(stack: &mut Vec<PathStep>, path: &Path) {
    for part in path.components().rev() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => stack.push(PathStep::Parent),
            Component::RootDir | Component::Prefix(_) => {
                stack.push(PathStep::Root(part.as_os_str().to_os_string()));
            }
            Component::Normal(seg) => stack.push(PathStep::Normal(seg.to_os_string())),
        }
    }
}

/// Normalize a worktree path consistently across writes and lookups (decision
/// 0138 ruling 4; decision 0071 ruling 5): walks path components left-to-right,
/// resolving live and dangling symlinks via `read_link` before applying any
/// following `..` (including after popping non-existent components), and fails
/// closed with [`WorktreeRefusal::SymlinkCycle`] if symlink expansion exceeds
/// `MAX_SYMLINK_DEPTH`.
pub fn canonical_worktree_path(path: &Path) -> Result<PathBuf, WorktreeRefusal> {
    let abs = std::path::absolute(path);
    let probe = abs.as_deref().unwrap_or(path);
    canonical_worktree_path_with(probe, |p| std::fs::read_link(p))
}

pub(crate) fn canonical_worktree_path_with(
    probe: &Path,
    mut read_link: impl FnMut(&Path) -> std::io::Result<PathBuf>,
) -> Result<PathBuf, WorktreeRefusal> {
    let mut stack = Vec::new();
    push_steps(&mut stack, probe);
    let mut resolved = PathBuf::new();
    let mut links_followed = 0usize;
    while let Some(step) = stack.pop() {
        match step {
            PathStep::Root(root) => resolved.push(root),
            PathStep::Parent => {
                resolved.pop();
            }
            PathStep::Normal(seg) => {
                let candidate = resolved.join(&seg);
                if let Ok(target) = read_link(&candidate) {
                    links_followed += 1;
                    if links_followed > MAX_SYMLINK_DEPTH {
                        return Err(WorktreeRefusal::SymlinkCycle(probe.to_path_buf()));
                    }
                    if target.has_root() {
                        resolved.clear();
                    }
                    push_steps(&mut stack, &target);
                } else {
                    resolved = candidate;
                }
            }
        }
    }
    Ok(resolved)
}

/// Resolve one worktree record by canonicalized path using the shared backend
/// precedence rule (decision 0138 ruling 4; decision 0071 ruling 5):
/// 1. exact UTF-8 match when its state is [`TreeState::Active`] (skipped when
///    the canonicalized query path contains non-UTF-8 OS bytes),
/// 2. first active row whose stored path canonicalizes to `canonical`
///    (comparing raw `Path` bytes so non-UTF-8 symlink targets still match),
/// 3. exact non-active row when no active alias exists.
pub fn resolve_worktree_by_path<C>(
    ctx: &mut C,
    canonical: &Path,
    mut fetch_exact: impl FnMut(&mut C, &str) -> Result<Option<TreeRecord>, StoreError>,
    mut fetch_active: impl FnMut(&mut C) -> Result<Vec<TreeRecord>, StoreError>,
) -> Result<Option<TreeRecord>, StoreError> {
    let exact = match canonical.to_str() {
        Some(path_str) => fetch_exact(ctx, path_str)?,
        None => None,
    };
    if exact
        .as_ref()
        .is_some_and(|rec| rec.state == TreeState::Active)
    {
        return Ok(exact);
    }
    for rec in fetch_active(ctx)? {
        if canonical_worktree_path(&rec.path)? == canonical {
            return Ok(Some(rec));
        }
    }
    Ok(exact)
}

/// Validate a [`NewTreeRecord`] before inserting it into any journal backend,
/// returning the canonicalized UTF-8 path string (decision 0071 ruling 5).
pub fn validate_new_worktree(record: &NewTreeRecord<'_>) -> Result<String, WorktreeRefusal> {
    if !record.path.is_absolute() {
        return Err(WorktreeRefusal::RelativePath(record.path.to_path_buf()));
    }
    let canonical = canonical_worktree_path(record.path)?;
    let path = canonical
        .to_str()
        .ok_or_else(|| WorktreeRefusal::NonUtf8Path(record.path.to_path_buf()))?
        .to_string();
    if record.realm.trim().is_empty() {
        return Err(WorktreeRefusal::BlankRealm);
    }
    let expected = record.key.branch();
    if record.branch != expected {
        return Err(WorktreeRefusal::BranchMismatch(Box::new(BranchMismatch {
            key: record.key.clone(),
            expected,
            found: record.branch.to_string(),
        })));
    }
    Ok(path)
}

/// Validate a [`TreeState`] transition for an existing worktree record.
fn validate_worktree_transition(
    key: &TreeKey,
    from: TreeState,
    to: TreeState,
) -> Result<(), WorktreeRefusal> {
    match (from, to) {
        (TreeState::Active, TreeState::Active | TreeState::Removed)
        | (TreeState::Removed, TreeState::Removed) => Ok(()),
        (TreeState::Removed, TreeState::Active) => Err(WorktreeRefusal::InvalidTransition {
            key: key.clone(),
            from,
            to,
        }),
    }
}

/// Decode stored column text into a typed [`TreeRecord`], shared by SQLite and
/// PostgreSQL readers (decision 0071 ruling 5).
pub fn decode_worktree_row(
    key_raw: &str,
    path_raw: String,
    realm: String,
    branch: String,
    base_raw: &str,
    state_raw: &str,
    created_at: String,
) -> Result<TreeRecord, WorktreeRefusal> {
    let key = TreeKey::from_str(key_raw).map_err(|_| WorktreeRefusal::CorruptRow {
        column: "tree_key",
        value: key_raw.to_string(),
    })?;
    let base = CommitOid::parse(base_raw).map_err(|_| WorktreeRefusal::CorruptRow {
        column: "base_oid",
        value: base_raw.to_string(),
    })?;
    let state = TreeState::from_word(state_raw).ok_or_else(|| WorktreeRefusal::CorruptRow {
        column: "state",
        value: state_raw.to_string(),
    })?;
    Ok(TreeRecord {
        key,
        path: PathBuf::from(path_raw),
        realm,
        branch,
        base,
        state,
        created_at,
    })
}

/// Read the worktree storage version without taking a write lock.
pub(crate) fn worktrees_intact(conn: &Connection) -> Result<bool, StoreError> {
    match worktrees_schema(conn)? {
        None => Ok(false),
        Some(WORKTREES_SCHEMA) => Ok(all_present(conn, "index", &[PATH_INDEX, BRANCH_INDEX])?
            && all_present(conn, "trigger", &[IMMUTABLE_GUARD, NO_DELETE_GUARD])?),
        Some(_) => Ok(true),
    }
}

/// Install additive worktree storage on a connection already holding a write lock.
pub(crate) fn migrate_worktrees(conn: &Connection) -> Result<(), StoreError> {
    const SCHEMA_INSERT: &str = "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)";
    if worktrees_schema(conn)?.is_some_and(|found| found != WORKTREES_SCHEMA) {
        return Ok(());
    }
    conn.execute_batch(MIGRATION_WORKTREES_V1)?;
    let schema = WORKTREES_SCHEMA.to_string();
    conn.execute(SCHEMA_INSERT, params![WORKTREES_SCHEMA_KEY, schema])?;
    Ok(())
}

/// Fail closed when an older development journal carries the stale global
/// `worktrees_branch_unique ON worktrees (branch)`, a non-unique index, or a
/// partial unique index instead of the full unique realm-scoped `(realm, branch)`
/// index.
fn check_worktrees_ddl(conn: &Connection) -> Result<(), StoreError> {
    let mut list = conn.prepare("PRAGMA index_list('worktrees')")?;
    let branch_index = list
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|(name, _, _)| name == BRANCH_INDEX)
        .map(|(_, unique, partial)| (unique == 1, partial == 0));
    let Some((is_unique, is_full)) = branch_index else {
        return Ok(());
    };
    let mut info = conn.prepare(&format!("PRAGMA index_info('{BRANCH_INDEX}')"))?;
    let cols: Vec<Option<String>> = info
        .query_map([], |row| row.get(2))?
        .collect::<Result<Vec<_>, _>>()?;
    let expected = [Some("realm".to_string()), Some("branch".to_string())];
    if !is_unique || !is_full || cols != expected {
        return Err(StoreError::Damaged {
            journal: conn.path().unwrap_or_default().into(),
            damage: Damage::Worktrees,
        });
    }
    Ok(())
}

/// Read the recorded worktree schema version and verify table presence and DDL,
/// refusing a journal that carries a `worktrees` table without its `meta` key.
pub(crate) fn worktrees_schema(conn: &Connection) -> Result<Option<u32>, StoreError> {
    let found = crate::schema::additive_schema(
        conn,
        WORKTREES_SCHEMA_KEY,
        WORKTREES_SCHEMA,
        "worktrees",
        Damage::Worktrees,
    )?;
    match found {
        None if all_present(conn, "table", &["worktrees"])? => Err(StoreError::Damaged {
            journal: conn.path().unwrap_or_default().into(),
            damage: Damage::Worktrees,
        }),
        Some(WORKTREES_SCHEMA) => {
            check_worktrees_ddl(conn)?;
            Ok(found)
        }
        _ => Ok(found),
    }
}

enum WorktreeSchemaState {
    Absent,
    Current,
}

fn read_schema_state(conn: &Connection) -> Result<WorktreeSchemaState, StoreError> {
    match worktrees_schema(conn)? {
        None => Ok(WorktreeSchemaState::Absent),
        Some(WORKTREES_SCHEMA) => Ok(WorktreeSchemaState::Current),
        Some(found) => Err(WorktreeRefusal::SchemaMismatch(found).into()),
    }
}

fn require_current_schema(conn: &Connection) -> Result<(), StoreError> {
    match worktrees_schema(conn)?.unwrap_or(0) {
        WORKTREES_SCHEMA => Ok(()),
        found => Err(WorktreeRefusal::SchemaMismatch(found).into()),
    }
}

struct RawRow {
    key: String,
    path: String,
    realm: String,
    branch: String,
    base: String,
    state: String,
    created_at: String,
}

impl RawRow {
    fn from_sqlite(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            key: row.get(0)?,
            path: row.get(1)?,
            realm: row.get(2)?,
            branch: row.get(3)?,
            base: row.get(4)?,
            state: row.get(5)?,
            created_at: row.get(6)?,
        })
    }

    fn decode(self) -> Result<TreeRecord, StoreError> {
        Ok(decode_worktree_row(
            &self.key,
            self.path,
            self.realm,
            self.branch,
            &self.base,
            &self.state,
            self.created_at,
        )?)
    }
}

const SELECT_BY_KEY: &str =
    "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM worktrees WHERE realm = ?1 AND tree_key = ?2";
const SELECT_BY_PATH: &str =
    "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM worktrees WHERE path = ?1";
const SELECT_ACTIVE: &str =
    "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM worktrees WHERE state = 'active' ORDER BY created_at ASC, realm ASC, tree_key ASC";
const SELECT_ALL: &str =
    "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM worktrees ORDER BY created_at ASC, realm ASC, tree_key ASC";
const EXISTS_KEY: &str =
    "SELECT EXISTS (SELECT 1 FROM worktrees WHERE realm = ?1 AND tree_key = ?2)";
const EXISTS_PATH: &str = "SELECT EXISTS (SELECT 1 FROM worktrees WHERE path = ?1)";
const EXISTS_BRANCH: &str =
    "SELECT EXISTS (SELECT 1 FROM worktrees WHERE realm = ?1 AND branch = ?2)";

fn exists_one(tx: &Transaction<'_>, sql: &str, value: &str) -> Result<bool, StoreError> {
    Ok(tx.query_row(sql, [value], |row| row.get(0))?)
}

fn exists_two(tx: &Transaction<'_>, sql: &str, a: &str, b: &str) -> Result<bool, StoreError> {
    Ok(tx.query_row(sql, [a, b], |row| row.get(0))?)
}

fn select_rows(conn: &Connection, sql: &str) -> Result<Vec<TreeRecord>, StoreError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map([], RawRow::from_sqlite)?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(RawRow::decode).collect()
}

impl Store {
    /// Insert a new journaled worktree record stamped with the current UTC
    /// instant. Refuses duplicate keys, paths, or branches with a typed
    /// [`WorktreeRefusal`].
    pub fn record_worktree(
        &mut self,
        record: &NewTreeRecord<'_>,
    ) -> Result<TreeRecord, StoreError> {
        let now = now_rfc3339();
        self.record_worktree_at(record, &now)
    }

    /// Insert a new journaled worktree record at RFC 3339 timestamp `now`.
    pub fn record_worktree_at(
        &mut self,
        record: &NewTreeRecord<'_>,
        now: &str,
    ) -> Result<TreeRecord, StoreError> {
        let path_str = validate_new_worktree(record)?;
        crate::ports::parse_clock(now)?;
        let key_str = record.key.to_string();
        let patience = self.patience;
        patiently("record_worktree", patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            require_current_schema(&tx)?;
            if exists_two(&tx, EXISTS_KEY, record.realm, &key_str)? {
                return Err(WorktreeRefusal::DuplicateKey(record.key.clone()).into());
            }
            if exists_one(&tx, EXISTS_PATH, &path_str)? {
                return Err(WorktreeRefusal::DuplicatePath(PathBuf::from(&path_str)).into());
            }
            if exists_two(&tx, EXISTS_BRANCH, record.realm, record.branch)? {
                return Err(WorktreeRefusal::DuplicateBranch(record.branch.to_string()).into());
            }
            tx.execute(
                "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    key_str,
                    path_str.as_str(),
                    record.realm,
                    record.branch,
                    record.base.as_str(),
                    record.state.word(),
                    now,
                ],
            )?;
            tx.commit()?;
            let mut inserted = record.to_record(now);
            inserted.path = PathBuf::from(&path_str);
            Ok(inserted)
        })
    }

    /// Look up one worktree record by its `realm` and [`TreeKey`]. On an older
    /// v0.17.0 journal opened read-only without a `worktrees` table, returns
    /// `Ok(None)` without mutating schema.
    pub fn worktree(&self, realm: &str, key: &TreeKey) -> Result<Option<TreeRecord>, StoreError> {
        let key_str = key.to_string();
        patiently("worktree", self.patience, &self.path, || {
            if matches!(read_schema_state(&self.conn)?, WorktreeSchemaState::Absent) {
                return Ok(None);
            }
            let raw = self
                .conn
                .query_row(
                    SELECT_BY_KEY,
                    [realm, key_str.as_str()],
                    RawRow::from_sqlite,
                )
                .optional()?;
            raw.map(RawRow::decode).transpose()
        })
    }

    /// Look up one worktree record by canonicalized path, falling back across
    /// active rows (including non-UTF-8 canonical symlink targets) when no
    /// exact active UTF-8 row matches. On an older v0.17.0 journal opened
    /// read-only without a `worktrees` table, returns `Ok(None)`.
    pub fn worktree_by_path(&self, path: &Path) -> Result<Option<TreeRecord>, StoreError> {
        let canonical = canonical_worktree_path(path)?;
        patiently("worktree_by_path", self.patience, &self.path, || {
            if matches!(read_schema_state(&self.conn)?, WorktreeSchemaState::Absent) {
                return Ok(None);
            }
            let mut conn = &self.conn;
            resolve_worktree_by_path(
                &mut conn,
                &canonical,
                |conn, path_str| {
                    conn.query_row(SELECT_BY_PATH, [path_str], RawRow::from_sqlite)
                        .optional()?
                        .map(RawRow::decode)
                        .transpose()
                },
                |conn| select_rows(conn, SELECT_ACTIVE),
            )
        })
    }

    /// List all journaled worktree records in creation order. On an older
    /// v0.17.0 journal opened read-only without a `worktrees` table, returns
    /// an empty list without mutating schema.
    pub fn list_worktrees(&self) -> Result<Vec<TreeRecord>, StoreError> {
        patiently("list_worktrees", self.patience, &self.path, || {
            if matches!(read_schema_state(&self.conn)?, WorktreeSchemaState::Absent) {
                return Ok(Vec::new());
            }
            select_rows(&self.conn, SELECT_ALL)
        })
    }

    /// Transition the [`TreeState`] of an existing worktree record scoped to `realm`.
    pub fn set_worktree_state(
        &mut self,
        realm: &str,
        key: &TreeKey,
        state: TreeState,
    ) -> Result<TreeRecord, StoreError> {
        let key_str = key.to_string();
        let patience = self.patience;
        patiently("set_worktree_state", patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            require_current_schema(&tx)?;
            let mut record = tx
                .query_row(
                    SELECT_BY_KEY,
                    [realm, key_str.as_str()],
                    RawRow::from_sqlite,
                )
                .optional()?
                .ok_or_else(|| WorktreeRefusal::Unknown(key.clone()))?
                .decode()?;
            validate_worktree_transition(key, record.state, state)?;
            tx.execute(
                "UPDATE worktrees SET state = ?1 WHERE realm = ?2 AND tree_key = ?3",
                params![state.word(), realm, key_str],
            )?;
            tx.commit()?;
            record.state = state;
            Ok(record)
        })
    }
}

#[cfg(test)]
mod tests;
