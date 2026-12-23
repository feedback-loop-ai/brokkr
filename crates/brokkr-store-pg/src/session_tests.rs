//! Schema and pinned queue operations used by the HTTP lock sessions.

use crate::test_support::MockPgServer;
use crate::PgStore;

#[test]
fn pg_schema_v4_migrates_cleanly_to_v6_and_refuses_read_only_before_upgrade() {
    use crate::PgError;
    let srv = MockPgServer::start();
    {
        let mut db = srv.db.lock().unwrap();
        db.schema_meta.insert("event_log".into(), 4);
        db.schema_meta.insert("projection".into(), 4);
        db.schema_meta.insert("coordination".into(), 4);
        db.omit_tables.insert("brokkr_lock_fences".into());
    }

    let ro_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert!(
        matches!(ro_err, PgError::IncompatibleSchema(_)),
        "read-only open on v4 must refuse with IncompatibleSchema, got: {ro_err:?}"
    );
    {
        let db = srv.db.lock().unwrap();
        assert_eq!(db.schema_meta.get("coordination"), Some(&4));
        assert!(db.omit_tables.contains("brokkr_lock_fences"));
    }

    let store = PgStore::connect(&srv.config()).unwrap();
    {
        let db = srv.db.lock().unwrap();
        assert_eq!(
            db.schema_meta.get("event_log"),
            Some(&crate::schema::CURRENT_SCHEMA_VERSION)
        );
        assert_eq!(
            db.schema_meta.get("projection"),
            Some(&crate::schema::CURRENT_SCHEMA_VERSION)
        );
        assert_eq!(
            db.schema_meta.get("coordination"),
            Some(&crate::schema::CURRENT_SCHEMA_VERSION)
        );
        assert!(!db.omit_tables.contains("brokkr_lock_fences"));
    }

    drop(store);
    let _ro_ok = PgStore::connect_read_only(&srv.config()).unwrap();
    let _rw_ok = PgStore::connect(&srv.config()).unwrap();
}

/// Claim `entry` under `gen1` as `w1` and link it to `run_id`.
pub(crate) fn claim_and_link_pg_entry(
    store: &PgStore,
    entry: brokkr_store::EntryId,
    gen1: brokkr_store::Generation,
    run_id: &str,
    now: &str,
) {
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, CoordinationStore, Judgement};
    let claimed = store
        .claim_next(
            &ClaimRequest {
                worker: "w1",
                generation: gen1,
                now,
            },
            &mut |_| Judgement::Admit,
        )
        .unwrap();
    assert!(matches!(claimed, ClaimOutcome::Claimed(c) if c.id == entry));
    store
        .queue_link_port(entry, "w1", gen1, run_id, "link")
        .unwrap();
}

fn link_pg_entry(
    store: &PgStore,
    gen1: brokkr_store::Generation,
    payload: &str,
    run_id: &str,
) -> brokkr_store::EntryId {
    use brokkr_store::ports::CoordinationStore;
    use brokkr_store::{EntryState, NewEntry};

    let entry = store
        .enqueue(
            &NewEntry {
                payload,
                priority: 0,
                waits: &[],
            },
            "2026-12-15T00:00:00Z",
        )
        .unwrap();
    claim_and_link_pg_entry(store, entry, gen1, run_id, "2026-12-15T00:00:01Z");
    assert_eq!(
        store.queue_entry(entry).unwrap().state,
        EntryState::Claimed {
            run: run_id.to_string(),
            merged: false,
        }
    );
    entry
}

fn assert_pg_pin_fencing(
    store: &PgStore,
    entry: brokkr_store::EntryId,
    gen1: brokkr_store::Generation,
    bad_pins: &[brokkr_store::ports::EntryPin],
    good_pin: &brokkr_store::ports::EntryPin,
) {
    use brokkr_store::ports::CoordinationStore;
    use brokkr_store::{QueueRefusal, StoreError};

    for bad in bad_pins {
        let adopt_err = store
            .queue_adopt_port_pinned(entry, "w2", gen1, "1:w1", "adopt", Some(bad))
            .unwrap_err();
        assert!(matches!(
            adopt_err,
            StoreError::Queue(QueueRefusal::Superseded(g)) if g == gen1
        ));
        let spawn_err = store
            .queue_spawn_port_pinned(entry, "w1", gen1, "spawn", Some(bad))
            .unwrap_err();
        assert!(matches!(
            spawn_err,
            StoreError::Queue(QueueRefusal::Superseded(g)) if g == gen1
        ));
    }
    store
        .queue_adopt_port_pinned(entry, "w2", gen1, "1:w1", "adopt", Some(good_pin))
        .unwrap();
    store
        .queue_spawn_port_pinned(entry, "w2", gen1, "spawn", Some(good_pin))
        .unwrap();
    assert!(store.queue_entry_spawned(entry).unwrap());
}

fn dispatch_store(pid: u32) -> (MockPgServer, PgStore, brokkr_store::Generation) {
    use brokkr_store::ports::CoordinationStore;

    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let generation = store.dispatch_hold(pid).unwrap();
    (srv, store, generation)
}

#[test]
fn pg_pinned_adopt_and_spawn_refuse_wrong_or_unclaimed_pin() {
    use brokkr_store::ports::EntryPin;
    let (_srv, store, gen1) = dispatch_store(7);
    let entry = link_pg_entry(&store, gen1, "pg-pin", "run-a");
    assert_pg_pin_fencing(
        &store,
        entry,
        gen1,
        &[EntryPin::NotClaimed, EntryPin::Claimed("run-b".into())],
        &EntryPin::Claimed("run-a".into()),
    );
}

#[test]
fn pg_pinned_adopt_and_spawn_match_backslash_run_ids_literally() {
    use brokkr_store::ports::EntryPin;
    let (_srv, store, gen1) = dispatch_store(9);

    let run_y = r"run\a";
    let run_x = crate::schema::encode_pg_text(run_y).into_owned();
    assert_eq!(run_x, r"run\\a");
    assert_ne!(run_x, run_y);

    let pin_y = EntryPin::Claimed(run_y.into());
    let pin_x = EntryPin::Claimed(run_x.clone());
    for (payload, linked, bad, good) in [
        ("pg-pin-x", run_x.as_str(), &pin_y, &pin_x),
        ("pg-pin-y", run_y, &pin_x, &pin_y),
    ] {
        let entry = link_pg_entry(&store, gen1, payload, linked);
        assert_pg_pin_fencing(&store, entry, gen1, std::slice::from_ref(bad), good);
    }
}
