//! Additive coordination schema for dispatcher-owned worktrees (decision 0138).

use super::{current_schema, CheckSpec, ColumnSpec, PgColType, TableSpec, SELECT_LEGACY_INDEX_SQL};
use crate::{wire::PgClient, PgError};

pub(crate) const WORKTREES_PKEY_CONSTRAINT: &str = "brokkr_worktrees_pkey";
pub(crate) const WORKTREES_PATH_CONSTRAINT: &str = "brokkr_worktrees_path_key";
pub(crate) const WORKTREES_BRANCH_CONSTRAINT: &str = "brokkr_worktrees_realm_branch_key";
const STALE_WORKTREES_BRANCH_INDEX: &str = "brokkr_worktrees_branch_key";

const WORKTREES_GUARD_DDL: &[&str] = &[
    "CREATE OR REPLACE FUNCTION brokkr_worktrees_guard_update() RETURNS trigger
    LANGUAGE plpgsql AS $$
    BEGIN
        IF NEW.tree_key IS DISTINCT FROM OLD.tree_key
           OR NEW.path IS DISTINCT FROM OLD.path
           OR NEW.realm IS DISTINCT FROM OLD.realm
           OR NEW.branch IS DISTINCT FROM OLD.branch
           OR NEW.base_oid IS DISTINCT FROM OLD.base_oid
           OR NEW.created_at IS DISTINCT FROM OLD.created_at
        THEN
            RAISE EXCEPTION 'worktree identity columns are immutable';
        END IF;
        RETURN NEW;
    END;
    $$",
    "DROP TRIGGER IF EXISTS brokkr_worktrees_identity_immutable ON brokkr_worktrees",
    "CREATE TRIGGER brokkr_worktrees_identity_immutable
        BEFORE UPDATE ON brokkr_worktrees
        FOR EACH ROW EXECUTE FUNCTION brokkr_worktrees_guard_update()",
    "CREATE OR REPLACE FUNCTION brokkr_worktrees_guard_delete() RETURNS trigger
    LANGUAGE plpgsql AS $$
    BEGIN
        RAISE EXCEPTION 'worktree records are not deleted';
    END;
    $$",
    "DROP TRIGGER IF EXISTS brokkr_worktrees_no_delete ON brokkr_worktrees",
    "CREATE TRIGGER brokkr_worktrees_no_delete
        BEFORE DELETE ON brokkr_worktrees
        FOR EACH ROW EXECUTE FUNCTION brokkr_worktrees_guard_delete()",
];

pub(super) const ADDITIVE_COORDINATION_TABLES: &[TableSpec] = &[TableSpec {
    name: "brokkr_worktrees",
    columns: &[
        col!("tree_key", Text, false, ""),
        col!("path", Text, false, ""),
        col!("realm", Text, false, ""),
        col!("branch", Text, false, ""),
        col!("base_oid", Text, false, ""),
        col!("state", Text, false, ""),
        col!("created_at", Text, false, ""),
    ],
    checks: &[CheckSpec {
        name: "brokkr_worktrees_state_chk",
        expr: "state = 'active' OR state = 'removed'",
    }],
    table_constraints: &[
        "CONSTRAINT brokkr_worktrees_pkey PRIMARY KEY (realm, tree_key)",
        "CONSTRAINT brokkr_worktrees_path_key UNIQUE (path)",
        "CONSTRAINT brokkr_worktrees_realm_branch_key UNIQUE (realm, branch)",
    ],
    indexes: WORKTREES_GUARD_DDL,
}];

/// Fail closed when an older development database carries the stale global
/// `brokkr_worktrees_branch_key` unique index instead of the realm-scoped
/// `brokkr_worktrees_realm_branch_key` constraint.
pub(super) fn verify_no_stale_worktree_branch_index(
    tx: &mut PgClient,
    table: &TableSpec,
) -> Result<(), PgError> {
    if table.name != "brokkr_worktrees" {
        return Ok(());
    }
    let schema = current_schema(tx)?;
    let params = [
        Some(schema.as_str()),
        Some(table.name),
        Some(STALE_WORKTREES_BRANCH_INDEX),
    ];
    if !tx.query(SELECT_LEGACY_INDEX_SQL, &params)?.rows.is_empty() {
        return Err(PgError::IncompatibleSchema(format!(
            "table '{}' carries stale global unique index '{}'; expected composite '{}'",
            table.name, STALE_WORKTREES_BRANCH_INDEX, WORKTREES_BRANCH_CONSTRAINT
        )));
    }
    Ok(())
}
