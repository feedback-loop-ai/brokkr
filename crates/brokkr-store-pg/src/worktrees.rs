//! PostgreSQL storage for Brokkr-managed worktree records (decision 0138
//! ruling 1): additive `brokkr_worktrees` table preserving backwards
//! compatibility with v0.17.0 PostgreSQL journals on strict read-only opens.

use std::path::{Path, PathBuf};

use brokkr_core::worktree::{TreeKey, TreeState};
use brokkr_store::ports::parse_clock;
use brokkr_store::{
    canonical_worktree_path, decode_worktree_row, resolve_worktree_by_path, validate_new_worktree,
    NewTreeRecord, StoreError, TreeRecord, WorktreeRefusal,
};

use crate::error::{PgError, SQLSTATE_UNIQUE_VIOLATION};
use crate::schema::{
    self, decode_pg_text, encode_pg_text, WORKTREES_BRANCH_CONSTRAINT, WORKTREES_PATH_CONSTRAINT,
    WORKTREES_PKEY_CONSTRAINT,
};
use crate::wire::{PgClient, PgRow};

const WORKTREES_TABLE_NAME: &str = "brokkr_worktrees";
const INSERT_WORKTREE_SQL: &str =
    "INSERT INTO brokkr_worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
     VALUES ($1, $2, $3, $4, $5, $6, $7)";
const SELECT_BY_KEY_SQL: &str = "SELECT tree_key, path, realm, branch, base_oid, state, created_at
     FROM brokkr_worktrees WHERE realm = $1 AND tree_key = $2";
const SELECT_BY_PATH_SQL: &str = "SELECT tree_key, path, realm, branch, base_oid, state, created_at
     FROM brokkr_worktrees WHERE path = $1";
const SELECT_ACTIVE_SQL: &str = "SELECT tree_key, path, realm, branch, base_oid, state, created_at
     FROM brokkr_worktrees WHERE state = 'active' ORDER BY created_at ASC, realm ASC, tree_key ASC";
const SELECT_ALL_SQL: &str = "SELECT tree_key, path, realm, branch, base_oid, state, created_at
     FROM brokkr_worktrees ORDER BY created_at ASC, realm ASC, tree_key ASC";
const UPDATE_STATE_SQL: &str = "UPDATE brokkr_worktrees
     SET state = $1
     WHERE realm = $2 AND tree_key = $3 AND ($1 = 'removed' OR state <> 'removed')
     RETURNING tree_key, path, realm, branch, base_oid, state, created_at";

fn pg_text_col(row: &PgRow, index: usize) -> Result<String, StoreError> {
    let raw = row.get_str(index).map_err(PgError::into_store_error)?;
    decode_pg_text(raw).map_err(PgError::into_store_error)
}

fn decode_row(row: &PgRow) -> Result<TreeRecord, StoreError> {
    let key_raw = pg_text_col(row, 0)?;
    let path_raw = pg_text_col(row, 1)?;
    let realm = pg_text_col(row, 2)?;
    let branch = pg_text_col(row, 3)?;
    let base_raw = pg_text_col(row, 4)?;
    let state_raw = pg_text_col(row, 5)?;
    let created_at = pg_text_col(row, 6)?;
    Ok(decode_worktree_row(
        &key_raw, path_raw, realm, branch, &base_raw, &state_raw, created_at,
    )?)
}

pub(crate) fn map_insert_error(
    err: PgError,
    record: &NewTreeRecord<'_>,
    canonical_path: &str,
) -> StoreError {
    if let PgError::Server {
        ref sqlstate,
        ref constraint,
        ..
    } = err
    {
        if sqlstate == SQLSTATE_UNIQUE_VIOLATION {
            match constraint.as_deref() {
                Some(WORKTREES_PKEY_CONSTRAINT) => {
                    return WorktreeRefusal::DuplicateKey(record.key.clone()).into();
                }
                Some(WORKTREES_PATH_CONSTRAINT) => {
                    return WorktreeRefusal::DuplicatePath(PathBuf::from(canonical_path)).into();
                }
                Some(WORKTREES_BRANCH_CONSTRAINT) => {
                    return WorktreeRefusal::DuplicateBranch(record.branch.to_string()).into();
                }
                _ => {}
            }
        }
    }
    err.into_store_error()
}

pub(crate) fn record_worktree_at(
    client: &mut PgClient,
    record: &NewTreeRecord<'_>,
    now: &str,
) -> Result<TreeRecord, StoreError> {
    let path_str = validate_new_worktree(record)?;
    let _ = parse_clock(now)?;
    let key_str = record.key.to_string();
    let encoded_key = encode_pg_text(&key_str);
    let encoded_path = encode_pg_text(&path_str);
    let encoded_realm = encode_pg_text(record.realm);
    let encoded_branch = encode_pg_text(record.branch);
    let encoded_base = encode_pg_text(record.base.as_str());
    let encoded_state = record.state.word();
    let encoded_now = encode_pg_text(now);

    client.in_transaction(
        |tx| {
            tx.query(
                INSERT_WORKTREE_SQL,
                &[
                    Some(encoded_key.as_ref()),
                    Some(encoded_path.as_ref()),
                    Some(encoded_realm.as_ref()),
                    Some(encoded_branch.as_ref()),
                    Some(encoded_base.as_ref()),
                    Some(encoded_state),
                    Some(encoded_now.as_ref()),
                ],
            )
            .map_err(|err| map_insert_error(err, record, &path_str))?;
            let mut inserted = record.to_record(now);
            inserted.path = PathBuf::from(&path_str);
            Ok(inserted)
        },
        PgError::into_store_error,
    )
}

pub(crate) fn worktree(
    client: &mut PgClient,
    realm: &str,
    key: &TreeKey,
) -> Result<Option<TreeRecord>, StoreError> {
    let key_str = key.to_string();
    let encoded_realm = encode_pg_text(realm);
    let encoded_key = encode_pg_text(&key_str);
    client.in_transaction(
        |tx| {
            if !schema::table_exists(tx, WORKTREES_TABLE_NAME).map_err(PgError::into_store_error)? {
                return Ok(None);
            }
            let res = tx
                .query(
                    SELECT_BY_KEY_SQL,
                    &[Some(encoded_realm.as_ref()), Some(encoded_key.as_ref())],
                )
                .map_err(PgError::into_store_error)?;
            res.rows.first().map(decode_row).transpose()
        },
        PgError::into_store_error,
    )
}

pub(crate) fn worktree_by_path(
    client: &mut PgClient,
    path: &Path,
) -> Result<Option<TreeRecord>, StoreError> {
    let canonical = canonical_worktree_path(path)?;
    client.in_transaction(
        |tx| {
            if !schema::table_exists(tx, WORKTREES_TABLE_NAME).map_err(PgError::into_store_error)? {
                return Ok(None);
            }
            resolve_worktree_by_path(
                tx,
                &canonical,
                |tx, path_str| {
                    let encoded_path = encode_pg_text(path_str);
                    let res = tx
                        .query(SELECT_BY_PATH_SQL, &[Some(encoded_path.as_ref())])
                        .map_err(PgError::into_store_error)?;
                    res.rows.first().map(decode_row).transpose()
                },
                |tx| {
                    let active = tx
                        .query(SELECT_ACTIVE_SQL, &[])
                        .map_err(PgError::into_store_error)?;
                    active.rows.iter().map(decode_row).collect()
                },
            )
        },
        PgError::into_store_error,
    )
}

pub(crate) fn list_worktrees(client: &mut PgClient) -> Result<Vec<TreeRecord>, StoreError> {
    client.in_transaction(
        |tx| {
            if !schema::table_exists(tx, WORKTREES_TABLE_NAME).map_err(PgError::into_store_error)? {
                return Ok(Vec::new());
            }
            let res = tx
                .query(SELECT_ALL_SQL, &[])
                .map_err(PgError::into_store_error)?;
            res.rows.iter().map(decode_row).collect()
        },
        PgError::into_store_error,
    )
}

pub(crate) fn set_worktree_state(
    client: &mut PgClient,
    realm: &str,
    key: &TreeKey,
    state: TreeState,
) -> Result<TreeRecord, StoreError> {
    let key_str = key.to_string();
    let encoded_realm = encode_pg_text(realm);
    let encoded_key = encode_pg_text(&key_str);
    client.in_transaction(
        |tx| {
            let updated = tx
                .query(
                    UPDATE_STATE_SQL,
                    &[
                        Some(state.word()),
                        Some(encoded_realm.as_ref()),
                        Some(encoded_key.as_ref()),
                    ],
                )
                .map_err(PgError::into_store_error)?;
            if let Some(row) = updated.rows.first() {
                return decode_row(row);
            }
            let existing = tx
                .query(
                    SELECT_BY_KEY_SQL,
                    &[Some(encoded_realm.as_ref()), Some(encoded_key.as_ref())],
                )
                .map_err(PgError::into_store_error)?;
            if !existing.rows.is_empty() {
                return Err(WorktreeRefusal::InvalidTransition {
                    key: key.clone(),
                    from: TreeState::Removed,
                    to: state,
                }
                .into());
            }
            Err(WorktreeRefusal::Unknown(key.clone()).into())
        },
        PgError::into_store_error,
    )
}
