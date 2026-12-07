use super::{pstr, MockDb, SqlRes, WorktreeDbRow};
use crate::schema::{
    WORKTREES_BRANCH_CONSTRAINT, WORKTREES_PATH_CONSTRAINT, WORKTREES_PKEY_CONSTRAINT,
};

fn worktree_row(key: &str, r: &WorktreeDbRow) -> Vec<Option<String>> {
    vec![
        Some(key.to_string()),
        Some(r.0.clone()),
        Some(r.1.clone()),
        Some(r.2.clone()),
        Some(r.3.clone()),
        Some(r.4.clone()),
        Some(r.5.clone()),
    ]
}

fn exec_worktree_select(db: &MockDb, norm: &str, params: &[Option<String>]) -> Option<SqlRes> {
    if norm.starts_with(
        "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM brokkr_worktrees WHERE realm = $1 AND tree_key = $2",
    ) {
        let realm = pstr(params, 0);
        let key = pstr(params, 1);
        let rows = db
            .worktrees
            .get(&(realm.to_string(), key.to_string()))
            .map(|r| vec![worktree_row(key, r)])
            .unwrap_or_default();
        return Some(Ok((rows, "SELECT".into())));
    }
    if norm.starts_with(
        "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM brokkr_worktrees WHERE path = $1",
    ) {
        let target = pstr(params, 0);
        let rows = db
            .worktrees
            .iter()
            .find(|(_, r)| r.0 == target)
            .map(|((_, k), r)| vec![worktree_row(k, r)])
            .unwrap_or_default();
        return Some(Ok((rows, "SELECT".into())));
    }
    let active_only = norm.starts_with(
        "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM brokkr_worktrees WHERE state = 'active' ORDER BY",
    );
    if active_only
        || norm.starts_with(
            "SELECT tree_key, path, realm, branch, base_oid, state, created_at FROM brokkr_worktrees ORDER BY",
        )
    {
        let mut entries: Vec<_> = db
            .worktrees
            .iter()
            .filter(|(_, v)| !active_only || v.4 == "active")
            .collect();
        entries.sort_by(|((ra, ka), va), ((rb, kb), vb)| (&va.5, ra, ka).cmp(&(&vb.5, rb, kb)));
        let rows = entries
            .into_iter()
            .map(|((_, k), r)| worktree_row(k, r))
            .collect();
        return Some(Ok((rows, "SELECT".into())));
    }
    None
}

pub(super) fn exec_worktrees(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if let Some(res) = exec_worktree_select(db, norm, params) {
        return Some(res);
    }
    if norm.starts_with("INSERT INTO brokkr_worktrees") {
        let key = pstr(params, 0).to_string();
        let path = pstr(params, 1).to_string();
        let realm = pstr(params, 2).to_string();
        let branch = pstr(params, 3).to_string();
        if db.worktrees.contains_key(&(realm.clone(), key.clone())) {
            db.error_constraint = Some(WORKTREES_PKEY_CONSTRAINT.into());
            return Some(Err(("23505".into(), "duplicate worktree key".into())));
        }
        if db.worktrees.values().any(|row| row.0 == path) {
            db.error_constraint = Some(WORKTREES_PATH_CONSTRAINT.into());
            return Some(Err(("23505".into(), "duplicate worktree path".into())));
        }
        if db
            .worktrees
            .values()
            .any(|row| row.1 == realm && row.2 == branch)
        {
            db.error_constraint = Some(WORKTREES_BRANCH_CONSTRAINT.into());
            return Some(Err(("23505".into(), "duplicate worktree branch".into())));
        }
        db.worktrees.insert(
            (realm.clone(), key),
            (
                path,
                realm,
                branch,
                pstr(params, 4).into(),
                pstr(params, 5).into(),
                pstr(params, 6).into(),
            ),
        );
        return Some(Ok((vec![], "INSERT 0 1".into())));
    }
    if norm.starts_with(
        "UPDATE brokkr_worktrees SET state = $1 WHERE realm = $2 AND tree_key = $3 AND ($1 = 'removed' OR state <> 'removed') RETURNING",
    ) {
        let state = pstr(params, 0).to_string();
        let realm = pstr(params, 1).to_string();
        let key = pstr(params, 2).to_string();
        let rows = match db.worktrees.get_mut(&(realm, key.clone())) {
            Some(row) if state == "removed" || row.4 != "removed" => {
                row.4 = state;
                vec![worktree_row(&key, row)]
            }
            _ => Vec::new(),
        };
        let count = rows.len();
        return Some(Ok((rows, format!("UPDATE {count}"))));
    }
    None
}
