//! Regression tests for `#1455` Slice 2B Revision 10 (`1455b10`): the
//! queue and cooldown edges the earlier revisions left unexercised.

use std::cell::Cell;
use std::fs::TryLockError;
use std::io;

use crate::ports::{
    ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, FsEventLog, Journal, Judgement,
    PortLockOutcome, SqliteCoordinationStore,
};
use crate::{EntryId, Generation, NewEntry, QueueRefusal, StoreError};

use super::slice2b_b7::started_before_a_wait;
use super::slice2b_residuals::run_started;

/// One queued entry and `D1`'s claim request under a fresh dispatch hold.
fn queued_entry(coord: &SqliteCoordinationStore) -> (EntryId, ClaimRequest<'static>) {
    let new = NewEntry {
        payload: r#"{"v":1}"#,
        priority: 1,
        waits: &[],
    };
    let id = coord.enqueue(&new, "2026-12-09T00:00:00Z").unwrap();
    let ask = ClaimRequest {
        worker: "D1",
        generation: coord.dispatch_hold(10).unwrap(),
        now: "2026-12-09T00:00:01Z",
    };
    (id, ask)
}

fn linked_entry(coord: &SqliteCoordinationStore) -> (EntryId, Generation) {
    let (id, ask) = queued_entry(coord);
    let outcome = coord.claim_next(&ask, &mut |_| Judgement::Admit).unwrap();
    assert!(matches!(outcome, ClaimOutcome::Claimed(ref c) if c.id == id));
    coord
        .queue_link_port(id, "D1", ask.generation, "run-b10", "linked")
        .unwrap();
    (id, ask.generation)
}

#[test]
fn append_clear_fenced_without_a_route_admits_past_an_unresolved_peer() {
    let tmp = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(tmp.path().join("runs")).unwrap();
    let coord = SqliteCoordinationStore::open(tmp.path().join("queue.db")).unwrap();
    let manifest = super::sample_manifest("b10-routes");
    let first = run_started("r-peer", "b10-routes", &manifest);
    log.create_run_with_events("r-peer", &manifest, std::slice::from_ref(&first))
        .unwrap();
    coord.mark_cooldown_pending("r-peer", 5).unwrap();
    let writer_lock = coord.lock_cooldown_append().unwrap();
    let mut loader = |peer: &str, _| log.read_stream(peer, 1);
    let appended = Cell::new(false);
    let mut do_append = || {
        appended.set(true);
        Ok(first.clone())
    };
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let landed = coord
        .append_clear_fenced("r-other", &[], now, &mut loader, &mut do_append)
        .unwrap();
    assert_eq!(landed.event_hash, first.event_hash);
    assert!(appended.get());
    assert_eq!(
        coord.pending_cooldown_runs().unwrap(),
        vec![("r-peer".to_string(), 5)]
    );
    drop(writer_lock);
}

#[test]
fn claim_next_never_rejudges_an_entry_latched_before_the_claim() {
    let tmp = tempfile::tempdir().unwrap();
    let coord = SqliteCoordinationStore::open(tmp.path().join("queue.db")).unwrap();
    let (id, ask) = queued_entry(&coord);
    let latch = |coord: &SqliteCoordinationStore| {
        let judged = Cell::new(0);
        let outcome = coord
            .claim_next(&ask, &mut |_| {
                judged.set(judged.get() + 1);
                Judgement::Latch("drifted".into())
            })
            .unwrap();
        (outcome, judged.get())
    };
    assert_eq!(latch(&coord), (ClaimOutcome::Deferred { judged: 1 }, 1));
    let standing = coord.queue_entry(id).unwrap().latch.map(|l| l.seq);
    assert_eq!(latch(&coord), (ClaimOutcome::Empty, 0));
    assert_eq!(
        coord.queue_entry(id).unwrap().latch.map(|l| l.seq),
        standing
    );
}

#[test]
fn adopt_by_the_standing_owner_records_nothing_and_a_claim_above_the_holder_is_superseded() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&db).unwrap();
    let (id, generation) = linked_entry(&coord);
    let own = format!("{}:D1", generation.0);
    coord
        .queue_adopt_port(id, "D1", generation, &own, "re-adopt")
        .unwrap();
    let raw = rusqlite::Connection::open(&db).unwrap();
    let adopts: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM queue_commands WHERE entry_id = ?1 AND command = 'adopt'",
            [id.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(adopts, 0);
    assert_eq!(
        coord.queue_entry_claim_lease(id).unwrap(),
        Some((own, generation))
    );

    // A claim row above the latest holder can only be forged, and it is
    // refused rather than adopted.
    let fixed: String = raw
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'queue_claims_fixed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    raw.execute_batch("DROP TRIGGER queue_claims_fixed")
        .unwrap();
    raw.execute(
        "UPDATE queue_claims SET generation = generation + 5 WHERE entry_id = ?1",
        [id.0],
    )
    .unwrap();
    raw.execute_batch(&fixed).unwrap();
    let forged = format!("{}:D1", generation.0 + 5);
    assert!(matches!(
        coord.queue_adopt_port(id, "D1", generation, &forged, "forged"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == generation
    ));
}

#[test]
fn a_failing_cooldown_append_lock_is_an_io_error_not_contention() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("queue.db");
    let refused = crate::ports::pending_cooldown::try_lock_cooldown_append_file_with(&db, |_| {
        Err(TryLockError::Error(io::Error::other("no locks left")))
    });
    assert!(matches!(
        refused,
        Err(StoreError::Io(err)) if err.to_string() == "no locks left"
    ));
    let contended = crate::ports::pending_cooldown::try_lock_cooldown_append_file_with(&db, |_| {
        Err(TryLockError::WouldBlock)
    });
    assert!(matches!(contended, Ok(PortLockOutcome::Contended)));
}

#[test]
fn projection_lag_on_a_wait_append_keeps_the_marker_without_reading_the_head() {
    let tmp = tempfile::tempdir().unwrap();
    let run_id = "lagging";
    let heads = Cell::new(0usize);
    let journal = Journal::new(
        super::InterceptingLog {
            inner: super::MemEventLog::default(),
            on_head: Some(Box::new(|| heads.set(heads.get() + 1))),
            on_list_run_ids: None,
            on_read_stream: None,
            override_run_ids: None,
        },
        super::MemProjectionStore::default(),
        SqliteCoordinationStore::open(tmp.path().join("queue.db")).unwrap(),
    );
    let (first, wait) = started_before_a_wait(journal.event_log(), run_id);
    journal
        .event_log()
        .inner
        .after_append
        .replace(Some(StoreError::ProjectionLag {
            run_id: run_id.into(),
            source: Box::new(StoreError::Io(io::Error::other("tip"))),
        }));
    let before = heads.get();
    assert!(matches!(
        journal.append_envelopes_if_head(run_id, (1, &first.event_hash), std::slice::from_ref(&wait)),
        Err(StoreError::ProjectionLag { run_id: ref lagged, .. }) if lagged == run_id
    ));
    assert_eq!(heads.get(), before);
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![(run_id.into(), 2)]
    );
}

#[test]
fn sync_pending_checked_refuses_lost_lock_when_marker_is_deleted_before_tx() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&db).unwrap();
    let peer = SqliteCoordinationStore::open(&db).unwrap();

    // Empty markers skip check_lock completely.
    let mut empty_checks = 0usize;
    assert_eq!(
        coord
            .sync_pending_cooldowns_checked(&mut |_, _| Ok(Vec::new()), &mut || {
                empty_checks += 1;
                Err(StoreError::Io(io::Error::other("lock lost")))
            })
            .unwrap(),
        0
    );
    assert_eq!(empty_checks, 0);

    // Seed a marker and delete it in the window between the outer read and tx.
    coord
        .mark_cooldown_pending_writer("run-a", 2, "w1")
        .unwrap();
    let mut loads = 0usize;
    let err = coord
        .sync_pending_cooldowns_checked_with(
            &mut |_, _| {
                loads += 1;
                Ok(Vec::new())
            },
            &mut || Err(StoreError::Io(io::Error::other("cooldown lock lost"))),
            || peer.clear_cooldown_pending("run-a", 2).unwrap(),
        )
        .unwrap_err();
    assert!(
        matches!(err, StoreError::Io(ref e) if e.to_string() == "cooldown lock lost"),
        "{err:?}"
    );
    assert_eq!(loads, 0);

    // When check_lock passes and the marker is deleted in the window, sync returns 0.
    coord
        .mark_cooldown_pending_writer("run-a", 2, "w1")
        .unwrap();
    assert_eq!(
        coord
            .sync_pending_cooldowns_checked_with(
                &mut |_, _| {
                    loads += 1;
                    Ok(Vec::new())
                },
                &mut || Ok(()),
                || peer.clear_cooldown_pending("run-a", 2).unwrap(),
            )
            .unwrap(),
        0
    );
    assert_eq!(loads, 0);
}

#[test]
fn rebuild_from_checked_covers_default_sqlite_and_by_ref() {
    use crate::ports::{OwnedSqlitePorts, ProjectionStore, SqlitePorts, SqliteProjectionStore};
    use crate::Store;

    let tmp = tempfile::tempdir().unwrap();
    let log = super::MemEventLog::default();
    let (ev_a, _) = started_before_a_wait(&log, "run-a");
    let _ = started_before_a_wait(&log, "run-b");
    let mf = serde_json::json!({"feature": "f"});

    // Default ProjectionStore::rebuild_from_checked fails closed as Unsupported.
    let mem_proj = super::MemProjectionStore::default();
    let unsupported = mem_proj
        .rebuild_from_checked(&log, &mut |_| Ok(()))
        .unwrap_err();
    assert!(
        matches!(unsupported, StoreError::Io(ref e) if e.kind() == io::ErrorKind::Unsupported),
        "{unsupported:?}"
    );

    // SqliteProjectionStore checks existing projected runs and log runs inside tx.
    let proj = SqliteProjectionStore::open(tmp.path().join("index.db")).unwrap();
    proj.apply_envelopes(
        "run-only-proj",
        Some(&mf),
        &[run_started("run-only-proj", "f", &mf)],
    )
    .unwrap();
    let proj_ref: &SqliteProjectionStore = &proj;
    let err = ProjectionStore::rebuild_from_checked(&proj_ref, &log, &mut |run_id| {
        if run_id == "run-only-proj" {
            Err(StoreError::Io(io::Error::other("lost projected")))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(matches!(err, StoreError::Io(ref e) if e.to_string() == "lost projected"));
    assert_eq!(proj.list_runs().unwrap().len(), 1);

    let boxed: Box<dyn ProjectionStore> =
        Box::new(SqliteProjectionStore::open(tmp.path().join("index.db")).unwrap());
    let err = boxed
        .rebuild_from_checked(&log, &mut |run_id| {
            if run_id == "run-b" {
                Err(StoreError::Io(io::Error::other("lost log")))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::Io(ref e) if e.to_string() == "lost log"));
    assert_eq!(proj.list_runs().unwrap()[0].0, "run-only-proj");
    assert_eq!(proj.rebuild_from_checked(&log, &mut |_| Ok(())).unwrap(), 2);

    // Co-located SqlitePorts and OwnedSqlitePorts check inside tx.
    let db = tmp.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let ports = SqlitePorts::new(&store);
    ports
        .create_run_with_events("run-a", &mf, std::slice::from_ref(&ev_a))
        .unwrap();
    let err = ports
        .rebuild_from_checked(&ports, &mut |run_id| {
            if run_id == "run-a" {
                Err(StoreError::Io(io::Error::other("lost mono")))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::Io(ref e) if e.to_string() == "lost mono"));
    assert_eq!(
        ports.rebuild_from_checked(&ports, &mut |_| Ok(())).unwrap(),
        1
    );
    drop(store);

    let owned = OwnedSqlitePorts::new(Store::open(&db).unwrap());
    assert_eq!(
        owned.rebuild_from_checked(&owned, &mut |_| Ok(())).unwrap(),
        1
    );
}

#[test]
fn coordination_checked_methods_cover_defaults_sqlite_and_by_ref() {
    let tmp = tempfile::tempdir().unwrap();
    let log = super::MemEventLog::default();
    let (ev_b, _) = started_before_a_wait(&log, "run-b");
    let now = time::OffsetDateTime::UNIX_EPOCH;

    let mem_coord = super::MemCoordinationStore::default();
    let mem_ref: &super::MemCoordinationStore = &mem_coord;
    let mut mem_lock_checks = 0usize;
    let appended = CoordinationStore::append_clear_fenced_checked(
        &mem_ref,
        "run-b",
        &[("openai", "responses")],
        now,
        &mut |_, _| Ok(Vec::new()),
        &mut || {
            mem_lock_checks += 1;
            Err(StoreError::Io(io::Error::other("never called")))
        },
        &mut || Ok(ev_b.clone()),
    )
    .unwrap();
    assert_eq!(appended.seq, ev_b.seq);
    assert_eq!(
        CoordinationStore::sync_pending_cooldowns_checked(
            &mem_ref,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                mem_lock_checks += 1;
                Err(StoreError::Io(io::Error::other("never called")))
            },
        )
        .unwrap(),
        0
    );
    assert_eq!(mem_lock_checks, 0);

    let sqlite_coord = SqliteCoordinationStore::open(tmp.path().join("q2.db")).unwrap();
    let boxed: Box<dyn CoordinationStore> = Box::new(sqlite_coord);
    let err = boxed
        .append_clear_fenced_checked(
            "run-b",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || Err(StoreError::Io(io::Error::other("sqlite fence lost"))),
            &mut || Ok(ev_b.clone()),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::Io(ref e) if e.to_string() == "sqlite fence lost"));
    assert_eq!(
        boxed
            .sync_pending_cooldowns_checked(&mut |_, _| Ok(Vec::new()), &mut || {
                Err(StoreError::Io(io::Error::other("empty skips")))
            })
            .unwrap(),
        0
    );
}
