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

use super::slice2b_b7::wait_terminal_ev;
use super::slice2b_residuals::run_started;

fn linked_entry(coord: &SqliteCoordinationStore) -> (EntryId, Generation) {
    let new = NewEntry {
        payload: r#"{"v":1}"#,
        priority: 1,
        waits: &[],
    };
    let id = coord.enqueue(&new, "2026-12-09T00:00:00Z").unwrap();
    let generation = coord.dispatch_hold(10).unwrap();
    let ask = ClaimRequest {
        worker: "D1",
        generation,
        now: "2026-12-09T00:00:01Z",
    };
    let outcome = coord.claim_next(&ask, &mut |_| Judgement::Admit).unwrap();
    assert!(matches!(outcome, ClaimOutcome::Claimed(ref c) if c.id == id));
    coord
        .queue_link_port(id, "D1", generation, "run-b10", "linked")
        .unwrap();
    (id, generation)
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
    let new = NewEntry {
        payload: r#"{"v":1}"#,
        priority: 1,
        waits: &[],
    };
    let id = coord.enqueue(&new, "2026-12-09T00:00:00Z").unwrap();
    let generation = coord.dispatch_hold(10).unwrap();
    let ask = ClaimRequest {
        worker: "D1",
        generation,
        now: "2026-12-09T00:00:01Z",
    };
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
    let manifest = super::sample_manifest(run_id);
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
    let first = run_started(run_id, run_id, &manifest);
    journal
        .event_log()
        .create_run_with_events(run_id, &manifest, std::slice::from_ref(&first))
        .unwrap();
    let wait = wait_terminal_ev(run_id, 2, &first.event_hash, "openai", "responses");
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
