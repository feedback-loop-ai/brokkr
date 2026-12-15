//! Each realm's logical queue in the one journal (decision 0152): the
//! realm column a version 8 queue gains and fills, places and moves kept
//! within one realm, the realm fixed once written, turns across realms,
//! and waits that cross them.

use serde_json::json;

use super::*;

/// A launch selecting `realm`, as the runtime encodes it, enough of it for
/// the store's one reader.
pub(in crate::queue) fn launch_in(realm: Option<&str>, n: u32) -> String {
    let map = match realm {
        Some(realm) => json!({"ambient": {"realm": realm}}),
        None => json!("unmapped"),
    };
    json!({"feature": format!("f{n}"), "map": map}).to_string()
}

fn add(store: &mut Store, realm: Option<&str>, n: u32, priority: i64, waits: &[Wait]) -> EntryId {
    let payload = launch_in(realm, n);
    let new = NewEntry {
        payload: &payload,
        priority,
        waits,
    };
    store.queue_add(new, BY).unwrap()
}

/// The listing as id, realm and place.
fn placed(store: &Store) -> Vec<(i64, Option<String>, Option<u32>)> {
    let listed = store.queue_list().unwrap().into_iter();
    listed.map(|e| (e.id.0, e.realm, e.position)).collect()
}

fn at(realm: &str) -> Option<String> {
    Some(realm.to_string())
}

pub(crate) fn downgrade_to_v8(conn: &Connection) {
    conn.execute_batch(
        "DROP TRIGGER queue_entries_realm_fixed;
         DROP INDEX queue_entries_realm;
         ALTER TABLE queue_entries DROP COLUMN realm;
         WITH arrival AS (
             SELECT entry_id, ROW_NUMBER() OVER (ORDER BY priority DESC, entry_id) AS place
             FROM queue_entries WHERE position IS NOT NULL
         )
         UPDATE queue_entries SET position = arrival.place
         FROM arrival WHERE queue_entries.entry_id = arrival.entry_id;
         UPDATE meta SET value = '8' WHERE key = 'queue_schema';",
    )
    .unwrap();
}

#[test]
fn legacy_positions_keep_a_new_entry_behind_its_realms_earlier_work() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal_after(dir.path(), "");
    add(&mut store, Some("beta"), 1, 0, &[]);
    add(&mut store, Some("beta"), 2, 0, &[]);
    let alpha = add(&mut store, Some("alpha"), 3, 0, &[]);
    downgrade_to_v8(&store.conn);
    drop(store);

    let mut store = opened_whole(&path);
    let next = add(&mut store, Some("alpha"), 4, 0, &[]);
    assert_eq!(store.queue_entry(alpha).unwrap().position, Some(1));
    assert_eq!(store.queue_entry(next).unwrap().position, Some(2));
}

#[test]
fn a_version_8_queue_gains_its_realms_from_the_launches_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal_after(dir.path(), "");
    add(&mut store, Some("alpha"), 1, 0, &[]);
    add(&mut store, None, 2, 0, &[]);
    queue(&mut store, 1);
    downgrade_to_v8(&store.conn);
    assert_eq!(
        placed(&store),
        [
            (1, at("alpha"), Some(1)),
            (2, None, Some(1)),
            (3, None, Some(2))
        ]
    );
    drop(store);

    let store = opened_whole(&path);
    let realms = "SELECT entry_id, realm FROM queue_entries ORDER BY entry_id";
    let filled = |conn: &Connection| -> Vec<(i64, Option<String>)> {
        let mut statement = conn.prepare(realms).unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        rows.unwrap().collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(
        filled(&store.conn),
        [(1, at("alpha")), (2, None), (3, None)]
    );
    // Migrated again, nothing moves: the fill ran only with the column.
    migrate_queue(&store.conn).unwrap();
    assert_eq!(
        filled(&store.conn),
        [(1, at("alpha")), (2, None), (3, None)]
    );
}

#[test]
fn sqlite_repin_refuses_an_invalid_realm_without_releasing_the_latch() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = journal_after(dir.path(), "");
    let entry = add(&mut store, Some("alpha"), 1, 0, &[]);
    store
        .queue_latch(entry, "drift", store.queue_entry(entry).unwrap().seen(), BY)
        .unwrap();
    let before = store.queue_entry(entry).unwrap();
    let payload = r#"{"map":{"named":{"realm":"ALPHA"}}}"#;
    let refused = store
        .queue_repin(entry, payload, before.seen(), BY)
        .unwrap_err();
    assert!(
        matches!(refused, StoreError::Queue(QueueRefusal::InvalidRealmName(ref realm)) if realm == "ALPHA")
    );
    assert_eq!(store.queue_entry(entry).unwrap(), before);
}

#[test]
fn the_realm_of_an_entry_is_fixed_once_written() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = journal_after(dir.path(), "");
    let entry = add(&mut store, Some("alpha"), 1, 0, &[]);
    let moved = store.conn.execute(
        "UPDATE queue_entries SET realm = 'beta' WHERE entry_id = ?1",
        [entry.0],
    );
    let refused = moved.unwrap_err().to_string();
    assert!(
        refused.contains("a queue entry's realm is fixed"),
        "{refused}"
    );
    assert_eq!(store.queue_entry(entry).unwrap().realm, at("alpha"));
}

#[test]
fn a_journal_that_lost_its_realm_guard_gets_it_back_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let (path, store) = journal_after(dir.path(), "DROP INDEX queue_entries_realm");
    assert!(!queue_intact(&store.conn).unwrap());
    drop(store);
    opened_whole(&path);
}

/// A guard's name does not stand in for the column it guards: a journal
/// whose realm index and trigger are present by name, the column gone,
/// is not intact, and opening it adds the column back.
#[test]
fn a_journal_missing_its_realm_column_is_not_intact_whatever_its_guards_names() {
    let dir = tempfile::tempdir().unwrap();
    let (_, trigger) = realm::MIGRATION_QUEUE_V9
        .split_once("CREATE TRIGGER")
        .unwrap();
    let forged = format!(
        "DROP TRIGGER queue_entries_realm_fixed;
         DROP INDEX queue_entries_realm;
         ALTER TABLE queue_entries DROP COLUMN realm;
         CREATE INDEX queue_entries_realm ON queue_entries (priority);
         CREATE TRIGGER{trigger}"
    );
    let (path, store) = journal_after(dir.path(), &forged);
    assert!(!realm::realm_present(&store.conn).unwrap());
    assert!(!queue_intact(&store.conn).unwrap());
    drop(store);
    let store = opened_whole(&path);
    assert!(realm::realm_present(&store.conn).unwrap());
}

#[test]
fn places_and_moves_stand_within_one_realm() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = journal_after(dir.path(), "");
    let a1 = add(&mut store, Some("alpha"), 1, 0, &[]);
    let b1 = add(&mut store, Some("beta"), 2, 0, &[]);
    let a2 = add(&mut store, Some("alpha"), 3, 0, &[]);
    let b2 = add(&mut store, Some("beta"), 4, 0, &[]);
    let a3 = add(&mut store, Some("alpha"), 5, 0, &[]);
    let before = placed(&store);
    assert_eq!(
        before,
        [
            (a1.0, at("alpha"), Some(1)),
            (b1.0, at("beta"), Some(1)),
            (a2.0, at("alpha"), Some(2)),
            (b2.0, at("beta"), Some(2)),
            (a3.0, at("alpha"), Some(3)),
        ]
    );
    let moved = store.queue_command(a3, QueueCommand::Move { to: 1 }, BY);
    assert_eq!(moved.unwrap(), Some(1));
    let place = |store: &Store, id: EntryId| store.queue_entry(id).unwrap().position;
    assert_eq!(
        [a3, a1, a2, b1, b2].map(|id| place(&store, id)),
        [Some(1), Some(2), Some(3), Some(1), Some(2)]
    );
    let past = store.queue_command(b2, QueueCommand::Move { to: 3 }, BY);
    assert!(matches!(
        past,
        Err(StoreError::Queue(QueueRefusal::PastTheEnds {
            to: 3,
            last: 2,
            ..
        }))
    ));
    store.queue_command(b1, QueueCommand::Drop, BY).unwrap();
    assert_eq!(
        [b2, a3, a2].map(|id| place(&store, id)),
        [Some(1), Some(1), Some(3)]
    );
}

#[test]
fn a_high_priority_batch_in_one_realm_does_not_starve_another() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = journal_after(dir.path(), "");
    let batch: Vec<EntryId> = (1..=3)
        .map(|n| add(&mut store, Some("alpha"), n, 9, &[]))
        .collect();
    let lone = add(&mut store, Some("beta"), 4, 0, &[]);
    let order = |store: &Store| -> Vec<EntryId> {
        store.queue_list().unwrap().iter().map(|e| e.id).collect()
    };
    assert_eq!(order(&store), [batch[0], lone, batch[1], batch[2]]);
    // A claim from alpha gives beta the next turn.
    let tx = store.conn.unchecked_transaction().unwrap();
    record(&tx, batch[0], claim::Step::Claim.word(), None, BY).unwrap();
    tx.commit().unwrap();
    assert_eq!(order(&store), [lone, batch[0], batch[1], batch[2]]);
}

#[test]
fn a_wait_crosses_realms() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = journal_after(dir.path(), "");
    let first = add(&mut store, Some("alpha"), 1, 0, &[]);
    let wait = Wait {
        entry: first,
        on: WaitOn::Completed,
    };
    let after = add(&mut store, Some("beta"), 2, 0, &[wait]);
    let read = store.queue_entry(after).unwrap();
    assert_eq!((read.realm, read.waits), (at("beta"), vec![wait]));
}

#[test]
fn a_version_8_repin_validates_its_active_payload_while_keeping_original_realm() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal_after(dir.path(), "");
    let entry = add(&mut store, Some("alpha"), 1, 0, &[]);
    let earlier_repin = launch_in(Some("beta"), 2);
    let valid_repin = launch_in(Some("gamma"), 3);
    for repin in [&earlier_repin, &valid_repin] {
        store
            .queue_repin(entry, repin, store.queue_entry(entry).unwrap().seen(), BY)
            .unwrap();
    }
    downgrade_to_v8(&store.conn);
    drop(store);

    let read_only = Store::open_read_only(&path).unwrap();
    let ro_entry = read_only.queue_entry(entry).unwrap();
    assert_eq!(ro_entry.realm, at("alpha"));
    assert_eq!(ro_entry.payload, valid_repin);
    assert_eq!(read_only.queue_list().unwrap(), vec![ro_entry]);
    drop(read_only);

    let store = opened_whole(&path);
    let read = store.queue_entry(entry).unwrap();
    assert_eq!(read.realm, at("alpha"));
    assert_eq!(read.payload, valid_repin);

    let bad_dir = tempfile::tempdir().unwrap();
    let (bad_path, mut bad_store) = journal_after(bad_dir.path(), "");
    let bad_entry = add(&mut bad_store, Some("alpha"), 1, 0, &[]);
    bad_store
        .queue_repin(
            bad_entry,
            &earlier_repin,
            bad_store.queue_entry(bad_entry).unwrap().seen(),
            BY,
        )
        .unwrap();
    let bad_payload = r#"{"map":{"named":{"realm":"ALPHA"}}}"#;
    let tx = bad_store.conn.unchecked_transaction().unwrap();
    let seq = record(&tx, bad_entry, "repin", None, BY).unwrap();
    tx.execute(
        "INSERT INTO queue_pins (seq, entry_id, payload) VALUES (?1, ?2, ?3)",
        params![seq, bad_entry.0, bad_payload],
    )
    .unwrap();
    tx.commit().unwrap();
    downgrade_to_v8(&bad_store.conn);
    drop(bad_store);

    let orig_dir = tempfile::tempdir().unwrap();
    let (orig_path, orig_store) = journal_after(orig_dir.path(), "");
    downgrade_to_v8(&orig_store.conn);
    orig_store
        .conn
        .execute(
            "INSERT INTO queue_entries (entry_id, state, priority, position, payload, added_at) VALUES (1, 'queued', 0, 1, ?1, ?2)",
            params![bad_payload, "2026-12-10T00:00:00Z"],
        )
        .unwrap();
    drop(orig_store);
    for path in [&bad_path, &orig_path] {
        let read_only = Store::open_read_only(path).unwrap();
        for refused in [
            read_only.queue_list().unwrap_err(),
            read_only.queue_entry(EntryId(1)).unwrap_err(),
        ] {
            assert!(
                matches!(refused, StoreError::Queue(QueueRefusal::InvalidRealmName(ref realm)) if realm == "ALPHA"),
                "{refused:?}"
            );
        }
        drop(read_only);
        let refused = Store::open(path).err().unwrap();
        assert!(
            matches!(refused, StoreError::Queue(QueueRefusal::InvalidRealmName(ref realm)) if realm == "ALPHA"),
            "{refused:?}"
        );
    }
}
