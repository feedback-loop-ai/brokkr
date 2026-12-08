use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::NewTreeRecord;
use brokkr_core::work_order::WorkOrderId;
use brokkr_core::worktree::{CommitOid, TreeKey, TreeState};
use rusqlite::Connection;
use tempfile::tempdir;

use super::{
    decode_worktree_row, migrate_worktrees, worktrees_intact, worktrees_schema, WorktreeRefusal,
    WORKTREES_SCHEMA, WORKTREES_SCHEMA_KEY,
};
use crate::{Damage, Store, StoreError};

fn oid(ch: &str) -> CommitOid {
    CommitOid::parse(&ch.repeat(40)).unwrap()
}

fn record_active(
    store: &mut Store,
    entry: i64,
    path: &Path,
    realm: &str,
    now: &str,
) -> super::TreeRecord {
    let key = TreeKey::entry(entry).unwrap();
    let branch = key.branch();
    store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path,
                realm,
                branch: &branch,
                base: &oid("a"),
                state: TreeState::Active,
            },
            now,
        )
        .unwrap()
}

fn assert_worktrees_damaged(db: &Path, path: &Path) {
    let ro = Store::open_read_only(db).unwrap();
    assert!(matches!(
        ro.worktree_by_path(path),
        Err(StoreError::Damaged {
            damage: Damage::Worktrees,
            ..
        })
    ));
}

fn replace_branch_index_and_assert_damaged(db: &Path, path: &Path, create_sql: &str) {
    let conn = Connection::open(db).unwrap();
    conn.execute_batch(&format!("DROP INDEX worktrees_branch_unique; {create_sql}"))
        .unwrap();
    drop(conn);
    assert_worktrees_damaged(db, path);
}

#[test]
fn record_lookup_list_and_state_transition() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();

    let wo_key = TreeKey::work_order(WorkOrderId::from_number(7).unwrap());
    let base = oid("a");
    let wo_path = Path::new("/state/brokkr/worktrees/brokkr/WO-7");
    let rec = store
        .record_worktree_at(
            &NewTreeRecord {
                key: &wo_key,
                path: wo_path,
                realm: "brokkr",
                branch: "brokkr/WO-7",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    assert_eq!(rec.key, wo_key);
    assert_eq!(rec.path, wo_path);
    assert_eq!(rec.realm, "brokkr");
    assert_eq!(rec.branch, "brokkr/WO-7");
    assert_eq!(rec.base, base);
    assert_eq!(rec.state, TreeState::Active);
    assert_eq!(rec.created_at, "2026-12-06T00:00:00Z");

    let entry_key = TreeKey::entry(12).unwrap();
    let entry_path = Path::new("/state/brokkr/worktrees/brokkr/entry-12");
    let entry_rec = store
        .record_worktree(&NewTreeRecord {
            key: &entry_key,
            path: entry_path,
            realm: "brokkr",
            branch: "brokkr/entry-12",
            base: &oid("b"),
            state: TreeState::Active,
        })
        .unwrap();

    assert_eq!(
        store.worktree("brokkr", &wo_key).unwrap(),
        Some(rec.clone())
    );
    assert_eq!(store.worktree_by_path(wo_path).unwrap(), Some(rec.clone()));
    assert_eq!(store.worktree_by_path(Path::new("/nope")).unwrap(), None);
    let non_utf8 = Path::new(OsStr::from_bytes(b"/tmp/\xff"));
    assert_eq!(store.worktree_by_path(non_utf8).unwrap(), None);

    let all = store.list_worktrees().unwrap();
    assert_eq!(all, vec![rec.clone(), entry_rec.clone()]);

    assert_eq!(
        store
            .set_worktree_state("brokkr", &wo_key, TreeState::Active)
            .unwrap()
            .state,
        TreeState::Active
    );
    assert_eq!(
        store
            .set_worktree_state("brokkr", &wo_key, TreeState::Removed)
            .unwrap()
            .state,
        TreeState::Removed
    );
    assert_eq!(
        store
            .set_worktree_state("brokkr", &wo_key, TreeState::Removed)
            .unwrap()
            .state,
        TreeState::Removed
    );

    assert!(matches!(
        store.set_worktree_state("brokkr", &wo_key, TreeState::Active),
        Err(StoreError::Worktree(WorktreeRefusal::InvalidTransition {
            key,
            from: TreeState::Removed,
            to: TreeState::Active,
        })) if key == wo_key
    ));

    let missing = TreeKey::entry(999).unwrap();
    assert!(matches!(
        store.set_worktree_state("brokkr", &missing, TreeState::Removed),
        Err(StoreError::Worktree(WorktreeRefusal::Unknown(key))) if key == missing
    ));
}

fn open_entry_fixture() -> (tempfile::TempDir, Store, TreeKey, CommitOid) {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    (dir, store, TreeKey::entry(1).unwrap(), oid("c"))
}

#[test]
fn enforces_uniqueness_validation_and_sqlite_constraints() {
    let (_dir, mut store, key, base) = open_entry_fixture();
    let path = Path::new("/state/wt/brokkr/entry-1");

    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path: Path::new("relative/path"),
                realm: "brokkr",
                branch: "brokkr/entry-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::RelativePath(_)))
    ));
    let non_utf8 = Path::new(OsStr::from_bytes(b"/state/\xff"));
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path: non_utf8,
                realm: "brokkr",
                branch: "brokkr/entry-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::NonUtf8Path(_)))
    ));
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path,
                realm: "   ",
                branch: "brokkr/entry-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::BlankRealm))
    ));
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path,
                realm: "brokkr",
                branch: "brokkr/entry-2",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::BranchMismatch(_)))
    ));
}

#[test]
fn enforces_duplicate_key_path_branch_and_sqlite_guards() {
    let (_dir, mut store, key, base) = open_entry_fixture();
    let path = Path::new("/state/wt/brokkr/entry-1");
    store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path,
                realm: "brokkr",
                branch: "brokkr/entry-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();

    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path: Path::new("/state/wt/brokkr/other"),
                realm: "brokkr",
                branch: "brokkr/entry-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:01:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::DuplicateKey(dup))) if dup == key
    ));

    let key2 = TreeKey::entry(2).unwrap();
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key2,
                path,
                realm: "brokkr",
                branch: "brokkr/entry-2",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:01:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::DuplicatePath(p))) if p == path
    ));
}

#[test]
fn enforces_sqlite_pk_immutability_no_delete_and_duplicate_branch() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("guards.db");
    let mut store = Store::open(&db).unwrap();
    let key = TreeKey::entry(1).unwrap();
    let base = oid("c");
    store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path: Path::new("/state/wt/brokkr/entry-1"),
                realm: "brokkr",
                branch: "brokkr/entry-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let conn = Connection::open(&db).unwrap();
    let pk_err = conn
        .execute(
            "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
             VALUES ('entry-1', '/x', 'brokkr', 'b', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'active', '2026-12-06T00:00:00Z')",
            [],
        )
        .unwrap_err();
    assert!(
        pk_err.to_string().contains("UNIQUE constraint failed"),
        "{pk_err}"
    );

    let immut_err = conn
        .execute(
            "UPDATE worktrees SET realm = 'other' WHERE tree_key = 'entry-1'",
            [],
        )
        .unwrap_err();
    assert!(
        immut_err
            .to_string()
            .contains("worktree identity columns are immutable"),
        "{immut_err}"
    );

    let del_err = conn
        .execute("DELETE FROM worktrees WHERE tree_key = 'entry-1'", [])
        .unwrap_err();
    assert!(
        del_err
            .to_string()
            .contains("worktree records are not deleted"),
        "{del_err}"
    );

    conn.execute(
        "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
         VALUES ('entry-99', '/state/wt/brokkr/entry-99', 'brokkr', 'brokkr/entry-3', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'active', '2026-12-06T00:00:00Z')",
        [],
    )
    .unwrap();
    let key3 = TreeKey::entry(3).unwrap();
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key3,
                path: Path::new("/state/wt/brokkr/entry-3"),
                realm: "brokkr",
                branch: "brokkr/entry-3",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:02:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::DuplicateBranch(b))) if b == "brokkr/entry-3"
    ));
}

#[test]
fn read_only_v017_journal_without_worktrees_never_mutates_schema() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("legacy.db");
    {
        let _store = Store::open(&db).unwrap();
    }
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute("DROP TABLE worktrees", []).unwrap();
        conn.execute("DELETE FROM meta WHERE key = ?1", [WORKTREES_SCHEMA_KEY])
            .unwrap();
    }

    let ro = Store::open_read_only(&db).unwrap();
    let key = TreeKey::entry(1).unwrap();
    assert_eq!(ro.worktree("brokkr", &key).unwrap(), None);
    assert_eq!(ro.worktree_by_path(Path::new("/state/a")).unwrap(), None);
    assert_eq!(ro.list_worktrees().unwrap(), vec![]);
    drop(ro);

    {
        let conn = Connection::open(&db).unwrap();
        assert_eq!(worktrees_schema(&conn).unwrap(), None);
        assert!(!worktrees_intact(&conn).unwrap());
    }

    let writable = Store::open(&db).unwrap();
    assert_eq!(writable.list_worktrees().unwrap(), vec![]);
    drop(writable);
    let conn = Connection::open(&db).unwrap();
    assert_eq!(worktrees_schema(&conn).unwrap(), Some(WORKTREES_SCHEMA));
    assert!(worktrees_intact(&conn).unwrap());
}

#[test]
fn schema_mismatch_damage_and_corrupt_row_decoding() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("future.db");
    let _store = Store::open(&db).unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE meta SET value = '99' WHERE key = ?1",
            [WORKTREES_SCHEMA_KEY],
        )
        .unwrap();
        assert!(worktrees_intact(&conn).unwrap());
        migrate_worktrees(&conn).unwrap();
    }
    let mut store = Store::open(&db).unwrap();
    let key = TreeKey::entry(1).unwrap();
    assert!(matches!(
        store.worktree("r", &key),
        Err(StoreError::Worktree(WorktreeRefusal::SchemaMismatch(99)))
    ));
    assert!(matches!(
        store.worktree_by_path(Path::new("/a")),
        Err(StoreError::Worktree(WorktreeRefusal::SchemaMismatch(99)))
    ));
    assert!(matches!(
        store.list_worktrees(),
        Err(StoreError::Worktree(WorktreeRefusal::SchemaMismatch(99)))
    ));
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path: Path::new("/a"),
                realm: "r",
                branch: "brokkr/entry-1",
                base: &oid("d"),
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z"
        ),
        Err(StoreError::Worktree(WorktreeRefusal::SchemaMismatch(99)))
    ));
    assert!(matches!(
        store.set_worktree_state("r", &key, TreeState::Removed),
        Err(StoreError::Worktree(WorktreeRefusal::SchemaMismatch(99)))
    ));
}

#[test]
fn worktree_damage_and_corrupt_row_decoding() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("damaged.db");
    let _store = Store::open(&db).unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE meta SET value = X'FF' WHERE key = ?1",
            [WORKTREES_SCHEMA_KEY],
        )
        .unwrap();
        assert!(matches!(
            worktrees_schema(&conn),
            Err(StoreError::Damaged {
                damage: Damage::Worktrees,
                ..
            })
        ));
        conn.execute(
            "UPDATE meta SET value = 'not-a-number' WHERE key = ?1",
            [WORKTREES_SCHEMA_KEY],
        )
        .unwrap();
        assert!(matches!(
            worktrees_schema(&conn),
            Err(StoreError::Damaged {
                damage: Damage::Worktrees,
                ..
            })
        ));
        conn.execute(
            "UPDATE meta SET value = '1' WHERE key = ?1",
            [WORKTREES_SCHEMA_KEY],
        )
        .unwrap();
        conn.execute("DROP TABLE worktrees", []).unwrap();
        let err = worktrees_schema(&conn).unwrap_err();
        assert!(matches!(
            crate::damage::classified(&db, err),
            StoreError::Damaged {
                damage: Damage::Worktrees,
                ..
            }
        ));
    }

    assert_eq!(
        decode_worktree_row(
            "bad-key",
            "/a".into(),
            "r".into(),
            "b".into(),
            &"a".repeat(40),
            "active",
            "t".into()
        ),
        Err(WorktreeRefusal::CorruptRow {
            column: "tree_key",
            value: "bad-key".into(),
        })
    );
    assert_eq!(
        decode_worktree_row(
            "entry-1",
            "/a".into(),
            "r".into(),
            "b".into(),
            "not-oid",
            "active",
            "t".into()
        ),
        Err(WorktreeRefusal::CorruptRow {
            column: "base_oid",
            value: "not-oid".into(),
        })
    );
    assert_eq!(
        decode_worktree_row(
            "entry-1",
            "/a".into(),
            "r".into(),
            "b".into(),
            &"a".repeat(40),
            "mystery",
            "t".into()
        ),
        Err(WorktreeRefusal::CorruptRow {
            column: "state",
            value: "mystery".into(),
        })
    );
    assert_eq!(
        Damage::Worktrees.to_string(),
        "its worktree storage is damaged"
    );
}

#[test]
fn dropped_index_repaired_on_open_and_corrupt_stored_row_refuses() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("repair.db");
    {
        let _store = Store::open(&db).unwrap();
    }
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute("DROP INDEX worktrees_path_unique", [])
            .unwrap();
        assert!(!worktrees_intact(&conn).unwrap());
    }
    let store = Store::open(&db).unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        assert!(worktrees_intact(&conn).unwrap());
        conn.execute(
            "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
             VALUES ('entry-5', '/state/wt', 'brokkr', 'brokkr/entry-5', 'bad-oid', 'active', '2026-12-06T00:00:00Z')",
            [],
        )
        .unwrap();
    }
    let key = TreeKey::entry(5).unwrap();
    assert!(matches!(
        store.worktree("brokkr", &key),
        Err(StoreError::Worktree(WorktreeRefusal::CorruptRow {
            column: "base_oid",
            ..
        }))
    ));
}

#[test]
fn two_realms_sharing_one_hearth_keep_independent_work_order_keys_and_branches() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("hearth.db");
    let mut store = Store::open(&db).unwrap();
    let wo1 = TreeKey::work_order(WorkOrderId::from_number(1).unwrap());
    let base = oid("e");

    let alpha = store
        .record_worktree_at(
            &NewTreeRecord {
                key: &wo1,
                path: Path::new("/state/wt/alpha/WO-1"),
                realm: "alpha",
                branch: "brokkr/WO-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let beta = store
        .record_worktree_at(
            &NewTreeRecord {
                key: &wo1,
                path: Path::new("/state/wt/beta/WO-1"),
                realm: "beta",
                branch: "brokkr/WO-1",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:01:00Z",
        )
        .unwrap();

    assert_eq!(store.worktree("alpha", &wo1).unwrap(), Some(alpha.clone()));
    assert_eq!(store.worktree("beta", &wo1).unwrap(), Some(beta.clone()));
    assert_eq!(store.worktree("gamma", &wo1).unwrap(), None);

    // Removing alpha's WO-1 leaves beta's WO-1 active.
    assert_eq!(
        store
            .set_worktree_state("alpha", &wo1, TreeState::Removed)
            .unwrap()
            .state,
        TreeState::Removed
    );
    assert_eq!(
        store.worktree("beta", &wo1).unwrap().unwrap().state,
        TreeState::Active
    );
}

#[test]
fn canonical_worktree_path_falls_back_when_no_ancestor_canonicalizes() {
    let target = Path::new("/missing/a/./b/../c");
    let got = super::canonical_worktree_path_with(target, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();
    assert_eq!(got, Path::new("/missing/a/c"));
    // Leading `.` produces `Component::CurDir` from `Path::components()`.
    let rel = super::canonical_worktree_path_with(Path::new("./a/b/../c"), |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();
    assert_eq!(rel, Path::new("a/c"));
}

#[test]
fn record_and_lookup_canonicalize_symlink_aliases_both_ways() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let base = oid("a");

    // 1. Existing directory recorded via symlink alias -> canonical lookup hits (and alias hits).
    let real1 = dir.path().join("real-1");
    std::fs::create_dir_all(&real1).unwrap();
    let canon1 = real1.canonicalize().unwrap();
    let alias1 = dir.path().join("alias-1");
    symlink(&real1, &alias1).unwrap();
    let rec1 = record_active(&mut store, 101, &alias1, "ns-realm", "2026-12-06T00:00:00Z");
    assert_eq!(rec1.path, canon1);
    assert_eq!(store.worktree_by_path(&canon1).unwrap(), Some(rec1.clone()));
    assert_eq!(store.worktree_by_path(&alias1).unwrap(), Some(rec1.clone()));

    // 2. Vice versa: recorded via canonical path -> lookup via symlink alias hits.
    let real2 = dir.path().join("real-2");
    std::fs::create_dir_all(&real2).unwrap();
    let canon2 = real2.canonicalize().unwrap();
    let alias2 = dir.path().join("alias-2");
    symlink(&real2, &alias2).unwrap();
    let rec2 = record_active(&mut store, 102, &canon2, "ns-realm", "2026-12-06T00:01:00Z");
    assert_eq!(rec2.path, canon2);
    assert_eq!(store.worktree_by_path(&alias2).unwrap(), Some(rec2.clone()));

    // 3. Not-yet-created leaf under a symlinked parent -> canonicalizes parent + leaf.
    let parent_real = dir.path().join("real-parent");
    std::fs::create_dir_all(&parent_real).unwrap();
    let parent_alias = dir.path().join("alias-parent");
    symlink(&parent_real, &parent_alias).unwrap();
    let canon3 = parent_real.canonicalize().unwrap().join("WO-3");
    let key3 = TreeKey::work_order(WorkOrderId::from_number(3).unwrap());
    let rec3 = store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key3,
                path: &parent_alias.join("WO-3"),
                realm: "ns-realm",
                branch: "brokkr/WO-3",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:02:00Z",
        )
        .unwrap();
    assert_eq!(rec3.path, canon3);
    assert_eq!(store.worktree_by_path(&canon3).unwrap(), Some(rec3));
}

#[test]
fn worktrees_table_without_meta_or_with_stale_branch_index_fails_closed() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let key = TreeKey::entry(77).unwrap();
    let path = Path::new("/state/wt/ns/entry-77");
    store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path,
                realm: "ns-realm",
                branch: "brokkr/entry-77",
                base: &oid("a"),
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    drop(store);

    // 1. Deleting worktrees_schema while worktrees table exists MUST fail closed with Damaged.
    let conn = Connection::open(&db).unwrap();
    conn.execute("DELETE FROM meta WHERE key = ?1", [WORKTREES_SCHEMA_KEY])
        .unwrap();
    drop(conn);
    assert_worktrees_damaged(&db, path);
    let ro = Store::open_read_only(&db).unwrap();
    assert!(matches!(
        ro.list_worktrees(),
        Err(StoreError::Damaged {
            damage: Damage::Worktrees,
            ..
        })
    ));
    drop(ro);

    // 2. Stale global worktrees_branch_unique ON worktrees (branch) MUST fail closed with Damaged.
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)",
        rusqlite::params![WORKTREES_SCHEMA_KEY, WORKTREES_SCHEMA.to_string()],
    )
    .unwrap();
    drop(conn);
    replace_branch_index_and_assert_damaged(
        &db,
        path,
        "CREATE UNIQUE INDEX worktrees_branch_unique ON worktrees (branch);",
    );
}

fn open_canon_db(
    name: &str,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    Store,
) {
    let dir = tempdir().unwrap();
    let base_dir = dir.path().canonicalize().unwrap();
    let db = base_dir.join(name);
    let store = Store::open(&db).unwrap();
    (dir, base_dir, db, store)
}

#[test]
fn dangling_symlink_leaves_and_relative_targets_canonicalize_before_creation() {
    use std::os::unix::fs::symlink;

    let (_dir, base_dir, _db, mut store) = open_canon_db("forge.db");
    let base = oid("a");

    // 1. Dangling leaf symlink pointing to an absolute target created later.
    let future_abs = base_dir.join("future-open-tree");
    let dangling_abs = base_dir.join("dangling-abs");
    symlink(&future_abs, &dangling_abs).unwrap();
    let rec1 = record_active(
        &mut store,
        201,
        &dangling_abs,
        "ns-realm",
        "2026-12-06T00:00:00Z",
    );
    assert_eq!(rec1.path, future_abs);
    std::fs::create_dir_all(&future_abs).unwrap();
    assert_eq!(
        store.worktree_by_path(&future_abs).unwrap(),
        Some(rec1.clone())
    );

    // 2. Dangling parent symlink with relative target and trailing components.
    let links_dir = base_dir.join("links");
    std::fs::create_dir_all(&links_dir).unwrap();
    let dangling_rel = links_dir.join("parent-alias");
    symlink("../future-parent", &dangling_rel).unwrap();
    let nested_via_alias = dangling_rel.join("sub/./child/../leaf");
    let expected_nested = base_dir.join("future-parent/sub/leaf");
    let key2 = TreeKey::entry(202).unwrap();
    let rec2 = store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key2,
                path: &nested_via_alias,
                realm: "ns-realm",
                branch: "brokkr/entry-202",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:01:00Z",
        )
        .unwrap();
    assert_eq!(rec2.path, expected_nested);
    std::fs::create_dir_all(&expected_nested).unwrap();
    assert_eq!(
        store.worktree_by_path(&expected_nested).unwrap(),
        Some(rec2)
    );

    // 3. Symlink after popped missing component resolves BEFORE subsequent `..`.
    let w_dir = base_dir.join("w");
    let r_sub = base_dir.join("r/sub");
    std::fs::create_dir_all(&w_dir).unwrap();
    std::fs::create_dir_all(&r_sub).unwrap();
    symlink(&r_sub, w_dir.join("link")).unwrap();
    let across_missing = w_dir.join("missing/../link/../tree");
    assert!(!w_dir.join("missing").exists());
    assert_eq!(
        super::canonical_worktree_path(&across_missing).unwrap(),
        base_dir.join("r/tree")
    );

    // 4. Symlink cycle hits depth cap fail-closed (Err, never Ok(input)).
    let loop_a = base_dir.join("loop-a");
    let loop_b = base_dir.join("loop-b");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();
    assert!(matches!(
        super::canonical_worktree_path(&loop_a),
        Err(WorktreeRefusal::SymlinkCycle(ref p)) if p == &loop_a
    ));
    let cycle_key = TreeKey::entry(203).unwrap();
    assert!(matches!(
        store.record_worktree_at(
            &NewTreeRecord {
                key: &cycle_key,
                path: &loop_a,
                realm: "ns-realm",
                branch: "brokkr/entry-203",
                base: &base,
                state: TreeState::Active,
            },
            "2026-12-06T00:02:00Z",
        ),
        Err(StoreError::Worktree(WorktreeRefusal::SymlinkCycle(_)))
    ));
    assert!(matches!(
        store.worktree_by_path(&loop_a),
        Err(StoreError::Worktree(WorktreeRefusal::SymlinkCycle(_)))
    ));
}

#[test]
fn worktree_by_path_finds_legacy_non_canonical_alias_row_and_preserves_removed() {
    use std::os::unix::fs::symlink;

    let (_dir, base_dir, db, store) = open_canon_db("legacy-alias.db");
    drop(store);

    let [real_tree, other_tree, removed_tree] = ["real", "other", "removed"].map(|name| {
        let p = base_dir.join(format!("{name}-tree"));
        std::fs::create_dir_all(&p).unwrap();
        p
    });
    let alias_tree = base_dir.join("alias-tree");
    symlink(&real_tree, &alias_tree).unwrap();

    // Insert literal alias row, unrelated active row, and a removed exact row directly.
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
         VALUES ('entry-301', ?1, 'ns-realm', 'brokkr/entry-301', ?2, 'active', '2026-12-06T00:00:00Z')",
        rusqlite::params![other_tree.to_str().unwrap(), oid("a").as_str()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
         VALUES ('entry-302', ?1, 'ns-realm', 'brokkr/entry-302', ?2, 'active', '2026-12-06T00:01:00Z')",
        rusqlite::params![alias_tree.to_str().unwrap(), oid("a").as_str()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO worktrees (tree_key, path, realm, branch, base_oid, state, created_at)
         VALUES ('entry-303', ?1, 'ns-realm', 'brokkr/entry-303', ?2, 'removed', '2026-12-06T00:02:00Z')",
        rusqlite::params![removed_tree.to_str().unwrap(), oid("a").as_str()],
    )
    .unwrap();
    drop(conn);

    let ro = Store::open_read_only(&db).unwrap();
    let found = ro
        .worktree_by_path(&real_tree)
        .unwrap()
        .expect("canonical target must find legacy symlink alias row");
    assert_eq!(found.key, TreeKey::entry(302).unwrap());
    assert_eq!(found.realm, "ns-realm");

    let removed = ro
        .worktree_by_path(&removed_tree)
        .unwrap()
        .expect("verbatim removed row must still be returned when no active alias exists");
    assert_eq!(removed.state, TreeState::Removed);
}

#[test]
fn worktrees_branch_index_pragma_handles_spacing_non_unique_and_dropped() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("pragma.db");
    let mut store = Store::open(&db).unwrap();
    let key = TreeKey::entry(401).unwrap();
    let path = Path::new("/state/wt-pragma");
    store
        .record_worktree_at(
            &NewTreeRecord {
                key: &key,
                path,
                realm: "ns-realm",
                branch: "brokkr/entry-401",
                base: &oid("a"),
                state: TreeState::Active,
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    drop(store);

    // 1. Compact whitespace `(realm,branch)` MUST succeed.
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP INDEX worktrees_branch_unique;
         CREATE UNIQUE INDEX worktrees_branch_unique ON worktrees(realm,branch);",
    )
    .unwrap();
    drop(conn);
    let ro = Store::open_read_only(&db).unwrap();
    assert_eq!(ro.worktree_by_path(path).unwrap().unwrap().key, key);
    drop(ro);

    // 2. Non-unique index on `(realm, branch)` MUST fail closed with Damaged.
    replace_branch_index_and_assert_damaged(
        &db,
        path,
        "CREATE INDEX worktrees_branch_unique ON worktrees(realm, branch);",
    );

    // 2b. Partial unique index (`WHERE 0`) MUST fail closed with Damaged.
    replace_branch_index_and_assert_damaged(
        &db,
        path,
        "CREATE UNIQUE INDEX worktrees_branch_unique ON worktrees(realm,branch) WHERE 0;",
    );

    // 3. Dropped branch index is detected as not intact and repaired on Store::open.
    let conn = Connection::open(&db).unwrap();
    conn.execute("DROP INDEX worktrees_branch_unique", [])
        .unwrap();
    assert!(!worktrees_intact(&conn).unwrap());
    drop(conn);
    let _repaired = Store::open(&db).unwrap();
    let conn = Connection::open(&db).unwrap();
    assert!(worktrees_intact(&conn).unwrap());
}

#[test]
fn worktree_by_path_matches_non_utf8_canonical_target_and_refuses_cyclic_active_row() {
    use std::os::unix::fs::symlink;

    let (_dir, base_dir, _db, mut store) = open_canon_db("nonutf8.db");

    let utf8_tree = base_dir.join("utf8-tree");
    std::fs::create_dir_all(&utf8_tree).unwrap();
    let rec = record_active(
        &mut store,
        501,
        &utf8_tree,
        "ns-realm",
        "2026-12-06T00:00:00Z",
    );

    // Replace the UTF-8 directory with a symlink to a non-UTF-8 basename dir.
    // APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ.
    #[cfg(target_os = "linux")]
    {
        let non_utf8_target = base_dir.join(OsStr::from_bytes(b"target-\xff"));
        std::fs::rename(&utf8_tree, &non_utf8_target).unwrap();
        symlink(&non_utf8_target, &utf8_tree).unwrap();

        for probe in [non_utf8_target.as_path(), utf8_tree.as_path()] {
            assert_eq!(store.worktree_by_path(probe).unwrap(), Some(rec.clone()));
        }
        std::fs::remove_file(&utf8_tree).unwrap();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = &rec;
        std::fs::remove_dir(&utf8_tree).unwrap();
    }

    // Replacing the stored active row with a symlink cycle fails closed during fallback scan.
    let other_loop = base_dir.join("other-loop");
    symlink(&other_loop, &utf8_tree).unwrap();
    symlink(&utf8_tree, &other_loop).unwrap();
    assert!(matches!(
        store.worktree_by_path(&base_dir.join("unrelated")),
        Err(StoreError::Worktree(WorktreeRefusal::SymlinkCycle(_)))
    ));
}
