//! Regression tests for `#1455` Slice 2B Revision 10 (`1455b10`): the
//! queue and cooldown edges the earlier revisions left unexercised.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs::TryLockError;
use std::io;

use crate::ports::{
    ClaimOutcome, ClaimRequest, CooldownLockCheck, CoordinationStore, EventLog, FsEventLog,
    Journal, Judgement, LockProofLost, PortLockOutcome, RebuildCheck, SqliteCoordinationStore,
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
    )
    .unwrap();
    let (first, wait) = started_before_a_wait(journal.event_log(), run_id);
    journal
        .event_log()
        .inner
        .after_append
        .replace(Some(StoreError::projection_lag(
            &wait,
            StoreError::Io(io::Error::other("tip")),
        )));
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
            .sync_pending_cooldowns_checked(
                None,
                &mut |_, _| Ok(Vec::new()),
                CooldownLockCheck::Callback(&mut || {
                    empty_checks += 1;
                    Err(StoreError::UnknownHead { seq: 47 })
                })
            )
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
            CooldownLockCheck::Callback(&mut || Err(StoreError::UnknownHead { seq: 47 })),
            || peer.clear_cooldown_pending("run-a", 2).unwrap(),
        )
        .unwrap_err();
    assert!(
        matches!(err, StoreError::UnknownHead { seq: 47 }),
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
                CooldownLockCheck::Available,
                || peer.clear_cooldown_pending("run-a", 2).unwrap(),
            )
            .unwrap(),
        0
    );
    assert_eq!(loads, 0);
}

fn assert_lock_proof_lost(err: StoreError) {
    assert!(
        matches!(&err, StoreError::Io(io) if io.kind() == io::ErrorKind::PermissionDenied
            && io.get_ref().is_some_and(|source| source.is::<LockProofLost>())),
        "{err:?}"
    );
}

fn assert_callback_check_unsupported(err: StoreError) {
    assert!(
        matches!(
            &err,
            StoreError::Io(e)
                if e.kind() == io::ErrorKind::Unsupported
                    && e.get_ref()
                        .is_some_and(|source| source.is::<crate::ports::CallbackCheckUnsupported>())
        ),
        "{err:?}"
    );
    assert_eq!(
        crate::ports::CallbackCheckUnsupported.to_string(),
        "a caller-supplied transaction check callback is not supported by this port"
    );
    assert_eq!(
        err.to_string(),
        "io: a caller-supplied transaction check callback is not supported by this port"
    );
    assert!(format!("{err:?}").contains("CallbackCheckUnsupported"));
}

fn refuse_rebuild_run(run_id: &str, refused_run: &str, seq: u64) -> Result<(), StoreError> {
    if run_id == refused_run {
        Err(StoreError::UnknownHead { seq })
    } else {
        Ok(())
    }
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

    let mem_proj = super::MemProjectionStore::default();
    assert_eq!(
        mem_proj
            .rebuild_from_checked(&log, RebuildCheck::LostRuns(&BTreeSet::new()))
            .unwrap(),
        2
    );

    let lost = BTreeSet::from(["run-a".to_string()]);
    let err = mem_proj
        .rebuild_from_checked(&log, RebuildCheck::LostRuns(&lost))
        .unwrap_err();
    assert_lock_proof_lost(err);
    let err = mem_proj
        .rebuild_from_checked(
            &log,
            RebuildCheck::Callback(&mut |_| panic!("no transaction")),
        )
        .unwrap_err();
    assert_callback_check_unsupported(err);

    // SqliteProjectionStore checks existing projected runs and log runs inside tx.
    let proj = SqliteProjectionStore::open(tmp.path().join("index.db")).unwrap();
    proj.apply_envelopes(
        "run-only-proj",
        Some(&mf),
        &[run_started("run-only-proj", "f", &mf)],
    )
    .unwrap();
    let proj_ref: &SqliteProjectionStore = &proj;
    let err = ProjectionStore::rebuild_from_checked(
        &proj_ref,
        &log,
        RebuildCheck::Callback(&mut |run_id| refuse_rebuild_run(run_id, "run-only-proj", 51)),
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 51 }));
    assert_eq!(proj.list_runs().unwrap().len(), 1);

    let boxed: Box<dyn ProjectionStore> =
        Box::new(SqliteProjectionStore::open(tmp.path().join("index.db")).unwrap());
    let err = boxed
        .rebuild_from_checked(
            &log,
            RebuildCheck::Callback(&mut |run_id| refuse_rebuild_run(run_id, "run-b", 52)),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 52 }));
    assert_eq!(proj.list_runs().unwrap()[0].0, "run-only-proj");
    assert_eq!(
        proj.rebuild_from_checked(&log, RebuildCheck::LostRuns(&BTreeSet::new()))
            .unwrap(),
        2
    );

    // Co-located SqlitePorts and OwnedSqlitePorts check inside tx.
    let db = tmp.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let ports = SqlitePorts::new(&store);
    ports
        .create_run_with_events("run-a", &mf, std::slice::from_ref(&ev_a))
        .unwrap();
    let err = ports
        .rebuild_from_checked(
            &ports,
            RebuildCheck::Callback(&mut |run_id| refuse_rebuild_run(run_id, "run-a", 53)),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 53 }));
    assert_eq!(
        ports
            .rebuild_from_checked(&ports, RebuildCheck::LostRuns(&BTreeSet::new()))
            .unwrap(),
        1
    );
    drop(store);

    let owned = OwnedSqlitePorts::new(Store::open(&db).unwrap());
    assert_eq!(
        owned
            .rebuild_from_checked(&owned, RebuildCheck::LostRuns(&BTreeSet::new()))
            .unwrap(),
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
    let err = CoordinationStore::append_clear_fenced_checked(
        &mem_ref,
        "run-b",
        &[("openai", "responses")],
        now,
        &mut |_, _| Ok(Vec::new()),
        CooldownLockCheck::Lost,
        &mut || Ok(ev_b.clone()),
    )
    .unwrap_err();
    assert_lock_proof_lost(err);
    let err = CoordinationStore::sync_pending_cooldowns_checked(
        &mem_ref,
        None,
        &mut |_, _| Ok(Vec::new()),
        CooldownLockCheck::Lost,
    )
    .unwrap_err();
    assert_lock_proof_lost(err);

    assert_eq!(
        CoordinationStore::append_clear_fenced_checked(
            &mem_ref,
            "run-b",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            CooldownLockCheck::Available,
            &mut || Ok(ev_b.clone()),
        )
        .unwrap()
        .event_hash,
        ev_b.event_hash,
    );
    assert_eq!(
        CoordinationStore::sync_pending_cooldowns_checked(
            &mem_ref,
            None,
            &mut |_, _| Ok(Vec::new()),
            CooldownLockCheck::Available,
        )
        .unwrap(),
        0,
    );

    let sqlite_coord = SqliteCoordinationStore::open(tmp.path().join("q2.db")).unwrap();
    let boxed: Box<dyn CoordinationStore> = Box::new(sqlite_coord);
    let err = boxed
        .append_clear_fenced_checked(
            "run-b",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            CooldownLockCheck::Callback(&mut || Err(StoreError::UnknownHead { seq: 54 })),
            &mut || Ok(ev_b.clone()),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 54 }));
    assert_eq!(
        boxed
            .sync_pending_cooldowns_checked(
                None,
                &mut |_, _| Ok(Vec::new()),
                CooldownLockCheck::Lost
            )
            .unwrap(),
        0
    );
}

#[test]
fn sqlite_rebuild_checks_a_run_present_only_in_event_index() {
    use crate::ports::{ProjectionStore, SqlitePorts};

    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("mono.db");
    let store = crate::Store::open(&db).unwrap();
    let ports = SqlitePorts::new(&store);
    let peer = rusqlite::Connection::open(&db).unwrap();
    peer.execute(
        "INSERT INTO event_index (run_id, seq) VALUES ('run-a', 1)",
        [],
    )
    .unwrap();

    let err = ports
        .rebuild_from_checked(
            &ports,
            RebuildCheck::Callback(&mut |run_id| {
                assert_eq!(run_id, "run-a");
                Err(StoreError::UnknownHead { seq: 47 })
            }),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 47 }));
    let remaining: i64 = peer
        .query_row(
            "SELECT seq FROM event_index WHERE run_id = 'run-a'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 1);
}

struct SharedFenceLog {
    inner: FsEventLog,
    in_fence: std::sync::atomic::AtomicBool,
    prepared: std::sync::atomic::AtomicBool,
    poisoned: std::sync::atomic::AtomicBool,
}

impl EventLog for SharedFenceLog {
    super::delegate_log_writes!();

    fn create_run_with_events_fenced(
        &self,
        run_id: &str,
        manifest: &serde_json::Value,
        envelopes: &[brokkr_core::envelope::EventEnvelope],
        lease: crate::ports::ClaimLease<'_>,
    ) -> Result<(), StoreError> {
        self.inner
            .create_run_with_events_fenced(run_id, manifest, envelopes, lease)
    }
    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        self.inner.head(run_id)
    }
    fn read_stream(
        &self,
        run_id: &str,
        from_seq: u64,
    ) -> Result<Vec<brokkr_core::envelope::EventEnvelope>, StoreError> {
        self.inner.read_stream(run_id, from_seq)
    }
    fn manifest(&self, run_id: &str) -> Result<serde_json::Value, StoreError> {
        self.inner.manifest(run_id)
    }
    fn run_metadata(&self, run_id: &str) -> Result<Option<crate::ports::RunMetadata>, StoreError> {
        self.inner.run_metadata(run_id)
    }
    fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        self.inner.run_claim_lease(run_id)
    }
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        self.inner.list_run_ids()
    }
    fn prepare_route_fence(
        &self,
        _run_id: &str,
        _routes: &[(&str, &str)],
    ) -> Result<(), StoreError> {
        self.prepared
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn in_shared_fence_tx(&self, _run_id: &str) -> bool {
        self.in_fence.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn poison_shared_fence(&self, _run_id: &str) {
        self.poisoned
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

struct FailingSharedProj;

impl crate::ports::ProjectionStore for FailingSharedProj {
    fn apply_envelopes(
        &self,
        _run_id: &str,
        _manifest: Option<&serde_json::Value>,
        _envelopes: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        Err(StoreError::Io(std::io::Error::other("proj fail")))
    }
    fn rebuild_from(&self, _log: &dyn EventLog) -> Result<u64, StoreError> {
        Ok(0)
    }
    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        Ok(Vec::new())
    }
}

fn shared_fence_journal(
    root: &std::path::Path,
    subdir: &str,
    in_fence: bool,
) -> Journal<SharedFenceLog, FailingSharedProj, SqliteCoordinationStore> {
    let wrapped = SharedFenceLog {
        inner: FsEventLog::open(root.join(subdir)).unwrap(),
        in_fence: std::sync::atomic::AtomicBool::new(in_fence),
        prepared: std::sync::atomic::AtomicBool::new(false),
        poisoned: std::sync::atomic::AtomicBool::new(false),
    };
    let coord = SqliteCoordinationStore::open(root.join("coord.db")).unwrap();
    Journal::new(wrapped, FailingSharedProj, coord).unwrap()
}

#[test]
fn checked_fence_requires_proof_before_preparing_and_invalidates_before_returning() {
    use std::sync::atomic::Ordering::SeqCst;

    let dir = tempfile::tempdir().unwrap();
    let j = shared_fence_journal(dir.path(), "checked", true);
    let log = j.event_log();
    let (first, _) = started_before_a_wait(log, "checked");
    let clear = (
        "checked",
        &[("openai", "responses")][..],
        time::OffsetDateTime::UNIX_EPOCH,
    );
    let lost = j.coordination().append_fenced_checked(
        log,
        clear,
        &mut |_, _| unreachable!(),
        CooldownLockCheck::Lost,
        &mut || panic!("lost proof admitted the append"),
    );
    assert_lock_proof_lost(lost.unwrap_err());
    assert!(!log.prepared.load(SeqCst));
    assert_eq!(j.head("checked").unwrap(), (1, first.event_hash.clone()));

    let failed = j.coordination().append_fenced_checked(
        log,
        clear,
        &mut |_, _| unreachable!(),
        CooldownLockCheck::Available,
        &mut || Err(StoreError::UnknownHead { seq: 2 }),
    );
    assert!(matches!(failed, Err(StoreError::UnknownHead { seq: 2 })));
    assert!(log.poisoned.swap(false, SeqCst));

    j.append_clear_fenced(clear.0, clear.1, clear.2, &mut || {
        assert!(log.prepared.load(SeqCst));
        let result = j.append_event(
            "checked",
            super::plain_event(
                brokkr_core::envelope::EventType::PhaseEntered,
                serde_json::json!({"phase": "checked"}),
                None,
                "2026-12-10T00:00:01Z",
            ),
        );
        assert!(matches!(
            result,
            Err(StoreError::FencedAppendRolledBack { .. })
        ));
        assert!(log.poisoned.load(SeqCst));
        Ok(first.clone())
    })
    .unwrap();
}

#[test]
fn fenced_append_rolled_back_display_and_event_log_fence_defaults_and_forwarders() {
    use crate::ports::NewEvent;
    use brokkr_core::envelope::EventType;

    let dir = tempfile::tempdir().unwrap();
    use crate::ports::{
        CoordinationStore, PortStoreIdentity, ProjectionStore, SqliteProjectionStore,
    };

    let fs_log = FsEventLog::open(dir.path().join("fs")).unwrap();
    assert_eq!(fs_log.store_identity(), PortStoreIdentity::Any);
    fs_log.prepare_route_fence("r", &[]).unwrap();
    assert!(!fs_log.in_shared_fence_tx("r"));
    fs_log.poison_shared_fence("r");
    let ref_log: &FsEventLog = &fs_log;
    assert_eq!(EventLog::store_identity(&ref_log), PortStoreIdentity::Any);
    EventLog::prepare_route_fence(&ref_log, "r", &[]).unwrap();
    assert!(!EventLog::in_shared_fence_tx(&ref_log, "r"));
    EventLog::poison_shared_fence(&ref_log, "r");
    let boxed: Box<dyn EventLog + Send> =
        Box::new(FsEventLog::open(dir.path().join("fs2")).unwrap());
    assert_eq!(boxed.store_identity(), PortStoreIdentity::Any);
    boxed.prepare_route_fence("r", &[]).unwrap();
    assert!(!boxed.in_shared_fence_tx("r"));
    boxed.poison_shared_fence("r");

    let proj = SqliteProjectionStore::open(dir.path().join("p.db")).unwrap();
    let ref_proj: &SqliteProjectionStore = &proj;
    assert_eq!(
        ProjectionStore::store_identity(&ref_proj),
        PortStoreIdentity::Any
    );
    let boxed_proj: Box<dyn ProjectionStore + Send> = Box::new(proj);
    assert_eq!(boxed_proj.store_identity(), PortStoreIdentity::Any);

    let coord = SqliteCoordinationStore::open(dir.path().join("c.db")).unwrap();
    let ref_coord: &SqliteCoordinationStore = &coord;
    assert_eq!(
        CoordinationStore::store_identity(&ref_coord),
        PortStoreIdentity::Any
    );
    let boxed_coord: Box<dyn CoordinationStore + Send> = Box::new(coord);
    assert_eq!(boxed_coord.store_identity(), PortStoreIdentity::Any);

    let j = shared_fence_journal(dir.path(), "shared", true);
    let mf = serde_json::json!({"engine": "0.18.0", "feature": "f", "bundle_name": "b"});
    let _ = j.start_run(
        "r-rb",
        &mf,
        NewEvent {
            event_type: EventType::RunStarted,
            payload: serde_json::json!({"feature": "f", "manifest": mf}),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:00Z",
        },
    );
    let err = j
        .append_event(
            "r-rb",
            NewEvent {
                event_type: EventType::PhaseEntered,
                payload: serde_json::json!({"phase": "p"}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-10T00:00:01Z",
            },
        )
        .unwrap_err();
    assert!(matches!(
        &err,
        StoreError::FencedAppendRolledBack { run_id, .. } if run_id == "r-rb"
    ));
    assert_eq!(
        err.to_string(),
        "fenced append for run 'r-rb' rolled back after projection update failed (io: proj fail); nothing was recorded"
    );
    assert!(
        j.event_log()
            .poisoned
            .load(std::sync::atomic::Ordering::SeqCst),
        "Journal must poison shared fence when reporting FencedAppendRolledBack"
    );
}

fn effect_failed_wait(
    run_id: &str,
    seq: u64,
    prev: &str,
    provider: &str,
    route: &str,
) -> brokkr_core::envelope::EventEnvelope {
    let w = serde_json::json!({"provider": provider, "route": route, "until": "2027-01-16T00:00:00Z", "words": "slow", "retry_after_seconds": 15, "seconds": 15, "rounds": 1});
    crate::ports::NewEvent {
        event_type: brokkr_core::envelope::EventType::EffectFailed,
        payload: serde_json::json!({"effect_id": "fx-bump", "error": "rate limited", "waits": [w]}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:01Z",
    }
    .seal(run_id, seq, format!("ev-w-{seq}"), prev)
}

#[test]
fn apply_cooldowns_bumps_event_log_route_epochs_and_landed_display() {
    let dir = tempfile::tempdir().unwrap();
    let j = shared_fence_journal(dir.path(), "bump", false);
    let wait_env = effect_failed_wait(
        "r-rb",
        2,
        brokkr_core::canonical::ZERO_HASH,
        "openai",
        "responses",
    );
    let _ = j
        .apply_cooldowns("r-rb", std::slice::from_ref(&wait_env))
        .unwrap();
    let landed_err = StoreError::FencedAppendLanded {
        envelope: Box::new(wait_env),
        source: Box::new(StoreError::UnknownHead { seq: 2 }),
    };
    assert_eq!(
        landed_err.to_string(),
        "fenced append for run 'r-rb' committed at seq 2, but closing the coordination fence failed (unknown head: the run holds no event 2 with the hash given)"
    );
}

#[test]
fn journal_topology_checks_store_identity_and_display() {
    use crate::ports::{check_port_topology, PortStoreIdentity};
    use crate::TopologyRefusal;

    let id_a = uuid::Uuid::new_v4();
    let id_b = uuid::Uuid::new_v4();
    check_port_topology(
        PortStoreIdentity::Any,
        PortStoreIdentity::Any,
        PortStoreIdentity::Any,
    )
    .unwrap();
    check_port_topology(
        PortStoreIdentity::Owned(id_a),
        PortStoreIdentity::Owned(id_a),
        PortStoreIdentity::Owned(id_a),
    )
    .unwrap();
    for bad in [
        (
            PortStoreIdentity::Owned(id_a),
            PortStoreIdentity::Owned(id_b),
            PortStoreIdentity::Owned(id_a),
        ),
        (
            PortStoreIdentity::Owned(id_a),
            PortStoreIdentity::Standalone,
            PortStoreIdentity::Standalone,
        ),
        (
            PortStoreIdentity::Standalone,
            PortStoreIdentity::Standalone,
            PortStoreIdentity::Standalone,
        ),
        (
            PortStoreIdentity::Owned(id_a),
            PortStoreIdentity::Any,
            PortStoreIdentity::Any,
        ),
    ] {
        let err = check_port_topology(bad.0, bad.1, bad.2).unwrap_err();
        assert!(matches!(
            err,
            StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
        ));
    }
    assert_eq!(
        StoreError::from(TopologyRefusal::MixedStoreHandles).to_string(),
        "mixed PostgreSQL store handles: event log, projection, and coordination must belong to one PgStore instance; nothing was written"
    );
    assert_eq!(
        StoreError::from(TopologyRefusal::NestedRouteFence).to_string(),
        "nested route fences on one thread are unsupported; nothing was written"
    );
}
