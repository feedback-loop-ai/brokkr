use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use brokkr_core::work_order::WorkOrderId;
use brokkr_core::worktree::{CommitOid, TreeKey, TreeState};
use brokkr_store::{NewTreeRecord, StoreError, WorktreeRefusal};

use crate::test_support::MockPgServer;
use crate::PgStore;

fn oid(ch: &str) -> CommitOid {
    CommitOid::parse(&ch.repeat(40)).unwrap()
}

fn new_active<'a>(
    realm: &'a str,
    key: &'a TreeKey,
    path: &'a Path,
    branch: &'a str,
    base: &'a CommitOid,
) -> NewTreeRecord<'a> {
    NewTreeRecord {
        key,
        path,
        realm,
        branch,
        base,
        state: TreeState::Active,
    }
}

#[test]
fn pg_worktree_record_lookup_list_uniqueness_and_transitions() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();

    // Write-mode schema init installs identity-immutable and no-delete triggers.
    let init_queries = srv.db.lock().unwrap().queries.clone();
    assert!(init_queries
        .iter()
        .any(|q| q.contains("CREATE TRIGGER brokkr_worktrees_identity_immutable")));
    assert!(init_queries
        .iter()
        .any(|q| q.contains("CREATE TRIGGER brokkr_worktrees_no_delete")));

    let wo_key = TreeKey::work_order(WorkOrderId::from_number(3).unwrap());
    let path = Path::new("/state/worktrees/brokkr/WO-3");
    let base = oid("e");
    let rec = store
        .record_worktree_at(
            &new_active("brokkr", &wo_key, path, "brokkr/WO-3", &base),
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    assert_eq!(
        store.worktree("brokkr", &wo_key).unwrap(),
        Some(rec.clone())
    );
    assert_eq!(store.worktree("other", &wo_key).unwrap(), None);
    assert_eq!(store.worktree_by_path(path).unwrap(), Some(rec.clone()));
    let non_utf8 = Path::new(OsStr::from_bytes(b"/state/\xff"));
    assert_eq!(store.worktree_by_path(non_utf8).unwrap(), None);

    // A second realm in the same PostgreSQL store can hold the same WO key and branch.
    let other_realm = store
        .record_worktree_at(
            &new_active(
                "other",
                &wo_key,
                Path::new("/state/worktrees/other/WO-3"),
                "brokkr/WO-3",
                &base,
            ),
            "2026-12-06T00:00:10Z",
        )
        .unwrap();
    assert_eq!(
        store.worktree("other", &wo_key).unwrap(),
        Some(other_realm.clone())
    );
    assert_eq!(
        store.list_worktrees().unwrap(),
        vec![rec.clone(), other_realm]
    );
}

#[test]
fn pg_worktree_maps_23505_constraints_and_enforces_atomic_transitions() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let wo_key = TreeKey::work_order(WorkOrderId::from_number(3).unwrap());
    let path = Path::new("/state/worktrees/brokkr/WO-3");
    let base = oid("e");
    store
        .record_worktree_at(
            &new_active("brokkr", &wo_key, path, "brokkr/WO-3", &base),
            "2026-12-06T00:00:00Z",
        )
        .unwrap();

    // Duplicate key and duplicate path refused via SQLSTATE 23505 constraint mapping.
    assert!(matches!(
        store.record_worktree_at(
            &new_active(
                "brokkr",
                &wo_key,
                Path::new("/state/worktrees/brokkr/other"),
                "brokkr/WO-3",
                &base,
            ),
            "2026-12-06T00:01:00Z",
        ),
        Err(StoreError::Worktree(WorktreeRefusal::DuplicateKey(k))) if k == wo_key
    ));
    let entry_key = TreeKey::entry(4).unwrap();
    assert!(matches!(
        store.record_worktree_at(
            &new_active("brokkr", &entry_key, path, "brokkr/entry-4", &base),
            "2026-12-06T00:01:00Z",
        ),
        Err(StoreError::Worktree(WorktreeRefusal::DuplicatePath(p))) if p == path
    ));

    // Plant mismatched branch row in same realm to exercise 23505 DuplicateBranch mapping.
    srv.db.lock().unwrap().worktrees.insert(
        ("brokkr".into(), "entry-88".into()),
        (
            "/state/worktrees/brokkr/entry-88".into(),
            "brokkr".into(),
            "brokkr/entry-4".into(),
            "e".repeat(40),
            "active".into(),
            "2026-12-06T00:00:30Z".into(),
        ),
    );
    assert!(matches!(
        store.record_worktree_at(
            &new_active(
                "brokkr",
                &entry_key,
                Path::new("/state/worktrees/brokkr/entry-4"),
                "brokkr/entry-4",
                &base,
            ),
            "2026-12-06T00:02:00Z",
        ),
        Err(StoreError::Worktree(WorktreeRefusal::DuplicateBranch(b))) if b == "brokkr/entry-4"
    ));

    // Non-matching 23505 constraint and non-23505 errors fall through to StoreError::Io.
    srv.db.lock().unwrap().force_next_error =
        Some(("23505".into(), "unexpected unique constraint".into()));
    srv.db.lock().unwrap().error_constraint = Some("unknown_constraint".into());
    assert!(matches!(
        store.record_worktree_at(
            &new_active(
                "brokkr",
                &TreeKey::entry(9).unwrap(),
                Path::new("/state/worktrees/brokkr/entry-9"),
                "brokkr/entry-9",
                &base,
            ),
            "2026-12-06T00:02:00Z",
        ),
        Err(StoreError::Io(_))
    ));
    srv.db.lock().unwrap().force_next_error =
        Some(("40001".into(), "serialization failure".into()));
    assert!(matches!(
        store.record_worktree_at(
            &new_active(
                "brokkr",
                &TreeKey::entry(10).unwrap(),
                Path::new("/state/worktrees/brokkr/entry-10"),
                "brokkr/entry-10",
                &base,
            ),
            "2026-12-06T00:02:00Z",
        ),
        Err(StoreError::Io(_))
    ));
}

#[test]
fn pg_worktree_enforces_atomic_transitions() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let queries = srv.db.lock().unwrap().queries.clone();
    assert!(
        queries
            .iter()
            .any(|q| q.contains("CREATE TRIGGER brokkr_worktrees_identity_immutable")),
        "missing identity-immutable trigger DDL"
    );
    assert!(
        queries
            .iter()
            .any(|q| q.contains("CREATE TRIGGER brokkr_worktrees_no_delete")),
        "missing no-delete trigger DDL"
    );
    let wo_key = TreeKey::work_order(WorkOrderId::from_number(3).unwrap());
    let entry_key = TreeKey::entry(4).unwrap();
    let base = oid("e");
    store
        .record_worktree_at(
            &new_active(
                "brokkr",
                &wo_key,
                Path::new("/state/worktrees/brokkr/WO-3"),
                "brokkr/WO-3",
                &base,
            ),
            "2026-12-06T00:00:00Z",
        )
        .unwrap();

    // Atomic transitions and unknown key refusal.
    assert_eq!(
        store
            .set_worktree_state("brokkr", &wo_key, TreeState::Active)
            .unwrap()
            .state,
        TreeState::Active
    );
    for expected in [TreeState::Removed, TreeState::Removed] {
        let updated = store
            .set_worktree_state("brokkr", &wo_key, expected)
            .unwrap();
        assert_eq!(updated.state, expected);
    }
    let revive = store.set_worktree_state("brokkr", &wo_key, TreeState::Active);
    assert!(
        matches!(
            revive,
            Err(StoreError::Worktree(WorktreeRefusal::InvalidTransition {
                from: TreeState::Removed,
                to: TreeState::Active,
                ..
            }))
        ),
        "expected InvalidTransition, got {revive:?}"
    );
    let missing = store.set_worktree_state("brokkr", &entry_key, TreeState::Removed);
    assert!(
        matches!(missing, Err(StoreError::Worktree(WorktreeRefusal::Unknown(ref k))) if *k == entry_key),
        "expected Unknown, got {missing:?}"
    );
}

fn start_seeded_pg(configure: impl FnOnce(&mut crate::test_support::MockDb)) -> MockPgServer {
    MockPgServer::seeded(crate::schema::CURRENT_SCHEMA_VERSION, configure)
}

pub(crate) fn assert_read_only_without_table(srv: &MockPgServer, omitted_table: &str) {
    let queries = srv.db.lock().unwrap().queries.clone();
    let forbidden_from = format!("FROM {omitted_table}");
    assert!(
        queries.iter().all(|q| !q.starts_with("CREATE ")
            && !q.starts_with("DROP ")
            && !q.starts_with("INSERT ")
            && !q.starts_with("ALTER ")
            && !q.contains(&forbidden_from)),
        "read-only open executed mutating or missing-table SQL: {queries:?}"
    );
}

#[test]
fn pg_read_only_v017_database_without_worktrees_table_succeeds_without_ddl() {
    let srv = start_seeded_pg(|db| {
        db.omit_tables.insert("brokkr_worktrees".into());
    });
    let ro = PgStore::connect_read_only(&srv.config()).unwrap();
    assert!(ro.list_worktrees().unwrap().is_empty());
    assert!(ro
        .worktree_by_path(Path::new("/state/a"))
        .unwrap()
        .is_none());
    assert!(ro
        .worktree("brokkr", &TreeKey::entry(1).unwrap())
        .unwrap()
        .is_none());

    assert_read_only_without_table(&srv, "brokkr_worktrees");
}

#[test]
fn pg_worktree_corrupt_row_refuses_with_typed_error() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    srv.db.lock().unwrap().worktrees.insert(
        ("brokkr".into(), "entry-7".into()),
        (
            "/state/wt/entry-7".into(),
            "brokkr".into(),
            "brokkr/entry-7".into(),
            "not-a-valid-oid".into(),
            "active".into(),
            "2026-12-06T00:00:00Z".into(),
        ),
    );
    let err = store
        .worktree("brokkr", &TreeKey::entry(7).unwrap())
        .expect_err("invalid base_oid must fail with CorruptRow");
    assert!(
        matches!(
            err,
            StoreError::Worktree(WorktreeRefusal::CorruptRow {
                column: "base_oid",
                ..
            })
        ),
        "unexpected error: {err:?}"
    );
}

#[test]
fn pg_worktree_map_insert_error_falls_through_on_unknown_constraint_or_other_error() {
    let key = TreeKey::entry(9).unwrap();
    let base = oid("a");
    let rec = NewTreeRecord {
        key: &key,
        path: Path::new("/state/wt/entry-9"),
        realm: "brokkr",
        branch: "brokkr/entry-9",
        base: &base,
        state: TreeState::Active,
    };
    let unknown_constraint = crate::PgError::Server {
        sqlstate: "23505".into(),
        message: "duplicate key".into(),
        constraint: Some("other_unique".into()),
    };
    assert!(matches!(
        crate::worktrees::map_insert_error(unknown_constraint, &rec, "/state/wt/entry-9"),
        StoreError::Io { .. }
    ));
    let other_sqlstate = crate::PgError::Server {
        sqlstate: "53300".into(),
        message: "too many connections".into(),
        constraint: None,
    };
    assert!(matches!(
        crate::worktrees::map_insert_error(other_sqlstate, &rec, "/state/wt/entry-9"),
        StoreError::Io { .. }
    ));
    let non_server = crate::PgError::Protocol("unexpected eof".into());
    assert!(matches!(
        crate::worktrees::map_insert_error(non_server, &rec, "/state/wt/entry-9"),
        StoreError::Io { .. }
    ));
}

#[test]
fn pg_record_and_lookup_canonicalize_symlink_aliases_both_ways() {
    use std::os::unix::fs::symlink;

    let (_guard, root) = temp_worktree_dir("canon");

    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let base = oid("e");

    // 1. Record via symlink alias -> canonical lookup (and alias lookup) hits.
    let real1 = root.join("real-1");
    std::fs::create_dir_all(&real1).unwrap();
    let canon1 = real1.canonicalize().unwrap();
    let alias1 = root.join("alias-1");
    symlink(&real1, &alias1).unwrap();
    let key1 = TreeKey::entry(201).unwrap();
    let rec1 = store
        .record_worktree_at(
            &new_active("ns-realm", &key1, &alias1, "brokkr/entry-201", &base),
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    assert_eq!(rec1.path, canon1);
    assert_eq!(store.worktree_by_path(&canon1).unwrap(), Some(rec1.clone()));
    assert_eq!(store.worktree_by_path(&alias1).unwrap(), Some(rec1));

    // 2. Vice versa: record via canonical path -> symlink alias lookup hits.
    let real2 = root.join("real-2");
    std::fs::create_dir_all(&real2).unwrap();
    let canon2 = real2.canonicalize().unwrap();
    let alias2 = root.join("alias-2");
    symlink(&real2, &alias2).unwrap();
    let key2 = TreeKey::entry(202).unwrap();
    let rec2 = store
        .record_worktree_at(
            &new_active("ns-realm", &key2, &canon2, "brokkr/entry-202", &base),
            "2026-12-06T00:01:00Z",
        )
        .unwrap();
    assert_eq!(rec2.path, canon2);
    assert_eq!(store.worktree_by_path(&alias2).unwrap(), Some(rec2));
}

#[test]
fn pg_stale_global_worktree_branch_index_fails_closed_on_write_and_read_only_open() {
    let srv = start_seeded_pg(|db| {
        db.indexes.insert(
            ("public".into(), "brokkr_worktrees_branch_key".into()),
            "brokkr_worktrees".into(),
        );
    });
    let write_err = PgStore::connect(&srv.config())
        .err()
        .expect("write open must fail on stale global worktree branch index");
    assert!(
        matches!(write_err, crate::PgError::IncompatibleSchema(ref msg) if msg.contains("brokkr_worktrees_branch_key")),
        "expected IncompatibleSchema on write open, got {write_err:?}"
    );
    let ro_err = PgStore::connect_read_only(&srv.config())
        .err()
        .expect("read-only open must fail on stale global worktree branch index");
    assert!(
        matches!(ro_err, crate::PgError::IncompatibleSchema(ref msg) if msg.contains("brokkr_worktrees_branch_key")),
        "expected IncompatibleSchema on read-only open, got {ro_err:?}"
    );
}

struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_worktree_dir(tag: &str) -> (TempDirGuard, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "brokkr-pg-wt-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    (TempDirGuard(root.clone()), root)
}

#[test]
fn pg_worktree_by_path_finds_legacy_non_canonical_alias_row_and_preserves_removed() {
    use std::os::unix::fs::symlink;

    let (_guard, root) = temp_worktree_dir("legacy");
    let base_dir = root.canonicalize().unwrap();
    let real_tree = base_dir.join("real-tree");
    let other_tree = base_dir.join("other-tree");
    let removed_tree = base_dir.join("removed-tree");
    for d in [&real_tree, &other_tree, &removed_tree] {
        std::fs::create_dir_all(d).unwrap();
    }
    let alias_tree = base_dir.join("alias-tree");
    symlink(&real_tree, &alias_tree).unwrap();

    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    {
        let mut db = srv.db.lock().unwrap();
        db.worktrees.insert(
            ("ns-realm".into(), "entry-301".into()),
            (
                other_tree.to_str().unwrap().into(),
                "ns-realm".into(),
                "brokkr/entry-301".into(),
                oid("a").as_str().into(),
                "active".into(),
                "2026-12-06T00:00:00Z".into(),
            ),
        );
        db.worktrees.insert(
            ("ns-realm".into(), "entry-302".into()),
            (
                alias_tree.to_str().unwrap().into(),
                "ns-realm".into(),
                "brokkr/entry-302".into(),
                oid("a").as_str().into(),
                "active".into(),
                "2026-12-06T00:01:00Z".into(),
            ),
        );
        db.worktrees.insert(
            ("ns-realm".into(), "entry-303".into()),
            (
                removed_tree.to_str().unwrap().into(),
                "ns-realm".into(),
                "brokkr/entry-303".into(),
                oid("a").as_str().into(),
                "removed".into(),
                "2026-12-06T00:02:00Z".into(),
            ),
        );
    }

    let found = store
        .worktree_by_path(&real_tree)
        .unwrap()
        .expect("canonical target must find legacy symlink alias row in PostgreSQL");
    assert_eq!(found.key, TreeKey::entry(302).unwrap());
    assert_eq!(found.realm, "ns-realm");

    let removed = store
        .worktree_by_path(&removed_tree)
        .unwrap()
        .expect("verbatim removed row must still be returned when no active alias exists");
    assert_eq!(removed.state, TreeState::Removed);

    // Non-UTF-8 canonical target via replaced UTF-8 active row still matches in PostgreSQL.
    // APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ.
    #[cfg(target_os = "linux")]
    {
        let utf8_tree = base_dir.join("pg-utf8-tree");
        std::fs::create_dir_all(&utf8_tree).unwrap();
        let key_utf8 = TreeKey::entry(304).unwrap();
        let base_oid = oid("a");
        let rec_utf8 = store
            .record_worktree_at(
                &new_active(
                    "ns-realm",
                    &key_utf8,
                    &utf8_tree,
                    "brokkr/entry-304",
                    &base_oid,
                ),
                "2026-12-06T00:03:00Z",
            )
            .unwrap();
        let non_utf8_target = base_dir.join(OsStr::from_bytes(b"pg-target-\xff"));
        std::fs::create_dir_all(&non_utf8_target).unwrap();
        std::fs::remove_dir(&utf8_tree).unwrap();
        symlink(&non_utf8_target, &utf8_tree).unwrap();
        assert_eq!(
            store.worktree_by_path(&non_utf8_target).unwrap(),
            Some(rec_utf8.clone())
        );
        assert_eq!(store.worktree_by_path(&utf8_tree).unwrap(), Some(rec_utf8));
    }
}

#[test]
fn worktree_state_check_matches_the_postgres_catalog_and_refuses_a_changed_value() {
    // pg_get_constraintdef prints casts on text literals, even when the
    // table was originally created with untyped string constants.
    let catalog = "CHECK (((state = 'active'::text) OR (state = 'removed'::text)))";
    let key = (
        "brokkr_worktrees".into(),
        "brokkr_worktrees_state_chk".into(),
    );
    let srv = start_seeded_pg(|db| {
        db.override_check_defs.insert(key.clone(), catalog.into());
    });
    PgStore::connect_read_only(&srv.config()).unwrap();
    srv.db
        .lock()
        .unwrap()
        .override_check_defs
        .insert(key, catalog.replace("removed", "deleted"));
    assert!(
        matches!(PgStore::connect_read_only(&srv.config()), Err(crate::PgError::IncompatibleSchema(message)) if message.contains("brokkr_worktrees_state_chk"))
    );
}
