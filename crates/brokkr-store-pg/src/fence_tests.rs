use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use brokkr_store::ports::{
    CooldownLockCheck, CoordinationStore, EventLog, OffsetDateTime, ProjectionStore,
};
use brokkr_store::StoreError;
use serde_json::json;

use crate::test_support::{route_advisory_key, sample_manifest, sealed_env, MockPgServer};
use crate::{PgConfig, PgCoordinationStore, PgStore};

use crate::fence_split_tests::separate_projection_store;
use crate::slice2b_tests::seed_fenced_wait_pair;

fn start_journal_run(journal: &brokkr_store::ports::DynJournal, run_id: &str, feature: &str) {
    let mf = sample_manifest(feature);
    journal
        .start_run(
            run_id,
            &mf,
            brokkr_store::ports::NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": feature, "manifest": mf}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-10T00:00:00Z",
            },
        )
        .unwrap();
}

fn short_timeout_config(url: &str) -> PgConfig {
    let mut cfg = PgConfig::parse(url).unwrap();
    cfg.io_timeout = Duration::from_secs(1);
    cfg
}
pub(super) fn is_pg_tx_aborted(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Io(io)
            if io
                .get_ref()
                .and_then(|s| s.downcast_ref::<crate::PgError>())
                .is_some_and(|pg| matches!(pg, crate::PgError::TransactionAborted))
    )
}

fn assert_lock_proof_lost(err: &StoreError) {
    assert!(
        matches!(
            err,
            StoreError::Io(io)
                if io
                    .get_ref()
                    .and_then(|s| s.downcast_ref::<brokkr_store::ports::LockProofLost>())
                    .is_some()
        ),
        "expected LockProofLost, got: {err:?}"
    );
}

fn run_with_concurrent_unfenced_wait(
    run_fenced: &str,
    run_unfenced: &str,
    on_waiter_blocked: impl FnOnce(&PgStore) -> Result<(), StoreError>,
) {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let store = Arc::new(PgStore::connect(&short_timeout_config(&srv.url())).unwrap());
    let (started_f, wait_f) = seed_fenced_wait_pair(&*store, run_fenced, "openai", "responses");
    let (started_u, wait_u) = seed_fenced_wait_pair(&*store, run_unfenced, "openai", "responses");
    let key = route_advisory_key("openai", "responses");

    let entered_callback = Arc::new(Barrier::new(2));
    let store_bg = Arc::clone(&store);
    let barrier_bg = Arc::clone(&entered_callback);
    let wait_u_bg = wait_u.clone();
    let started_u_hash = started_u.event_hash.clone();
    let unfenced_id = run_unfenced.to_string();
    let unfenced = thread::spawn(move || {
        barrier_bg.wait();
        store_bg.append_envelopes(
            &unfenced_id,
            (started_u.seq, &started_u_hash),
            std::slice::from_ref(&wait_u_bg),
        )
    });

    let mut check = Some(on_waiter_blocked);
    store
        .append_clear_fenced(
            run_fenced,
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                entered_callback.wait();
                srv.wait_for_advisory_waiter(key);
                if let Some(cb) = check.take() {
                    cb(&store)?;
                }
                store
                    .append_envelopes(
                        run_fenced,
                        (started_f.seq, &started_f.event_hash),
                        std::slice::from_ref(&wait_f),
                    )
                    .map(|()| wait_f.clone())
            },
        )
        .unwrap();

    unfenced.join().unwrap().unwrap();
    assert_eq!(
        store.head(run_fenced).unwrap(),
        (wait_f.seq, wait_f.event_hash)
    );
    assert_eq!(
        store.head(run_unfenced).unwrap(),
        (wait_u.seq, wait_u.event_hash)
    );
    assert_eq!(
        store
            .active_cooldowns("2026-12-10T00:00:02Z")
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn checked_append_refuses_mixed_handles_before_route_or_event_writes() {
    use brokkr_store::ports::{FsEventLog, SqliteCoordinationStore};
    let dir = tempfile::tempdir().unwrap();
    let sqlite = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let fs = FsEventLog::open(dir.path().join("runs")).unwrap();
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let standalone = crate::PgEventLog::connect(&cfg).unwrap();
    let owner = PgStore::connect(&cfg).unwrap();
    let other = PgStore::connect(&cfg).unwrap();
    let pairs: [(&dyn CoordinationStore, &dyn EventLog); 3] =
        [(&sqlite, &standalone), (&owner, &fs), (&owner, &other)];
    for (coord, log) in pairs {
        let run = "mixed";
        let result = coord.append_fenced_checked(
            log,
            (run, &[("p", "r")], OffsetDateTime::UNIX_EPOCH),
            &mut |_, _| unreachable!(),
            CooldownLockCheck::Available,
            &mut || Ok(seed_fenced_wait_pair(log, run, "p", "r").0),
        );
        assert!(
            matches!(
                result,
                Err(StoreError::UnsupportedTopology(
                    brokkr_store::TopologyRefusal::MixedStoreHandles
                ))
            ),
            "{result:?}"
        );
        assert_eq!(log.list_run_ids().unwrap(), Vec::<String>::new());
        assert_eq!(
            srv.fence_epoch(
                "public",
                &crate::test_support::route_epoch_subject("p", "r")
            ),
            None
        );
    }
}

#[test]
fn checked_append_rolls_back_a_caught_shared_projection_failure() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let observer = PgStore::connect(&srv.config()).unwrap();
    let run = "caught-gap";
    // The log already has seq 1, but the projection has no rows.
    let (first, wait) = seed_fenced_wait_pair(&store, run, "p", "r");
    for invalid_hash in [false, true] {
        let err = store
            .append_fenced_checked(
                &store,
                (run, &[("p", "r")], OffsetDateTime::UNIX_EPOCH),
                &mut |_, _| unreachable!(),
                CooldownLockCheck::Available,
                &mut || {
                    store.append_envelopes(
                        run,
                        (1, &first.event_hash),
                        std::slice::from_ref(&wait),
                    )?;
                    let mut projected = wait.clone();
                    if invalid_hash {
                        projected.event_hash.clear();
                    }
                    let failure = store
                        .apply_envelopes(run, Some(&store.manifest(run)?), &[projected])
                        .unwrap_err();
                    assert!(
                        matches!(
                            (invalid_hash, &failure),
                            (
                                false,
                                StoreError::Chain(ChainError::SeqGap {
                                    seq: 2,
                                    expected: 1
                                })
                            ) | (true, StoreError::Chain(ChainError::BadHash { seq: 2 }))
                        ),
                        "{failure:?}"
                    );
                    Ok(wait.clone())
                },
            )
            .unwrap_err();
        assert!(is_pg_tx_aborted(&err), "{err:?}");
        assert_eq!(observer.head(run).unwrap(), (1, first.event_hash.clone()));
        assert!(observer.list_runs().unwrap().is_empty());
        assert!(observer
            .active_cooldowns("2026-12-10T00:00:02Z")
            .unwrap()
            .is_empty());
    }
}

pub(super) fn phase_after(prev: &EventEnvelope) -> EventEnvelope {
    sealed_env(
        &prev.run_id,
        prev.seq + 1,
        &prev.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "build"}),
        "2026-12-10T00:00:02Z",
    )
}

fn append_first_phase(store: &PgStore, first: &EventEnvelope) -> EventEnvelope {
    let second = phase_after(first);
    store
        .append_envelopes(
            &first.run_id,
            (1, &first.event_hash),
            std::slice::from_ref(&second),
        )
        .unwrap();
    second
}

pub(super) fn checked_fence(
    store: &PgStore,
    run: &str,
    mut append: impl FnMut() -> Result<EventEnvelope, StoreError>,
) -> Result<EventEnvelope, StoreError> {
    store.append_fenced_checked(
        store,
        (run, &[("p", "r")], OffsetDateTime::UNIX_EPOCH),
        &mut |_, _| unreachable!(),
        CooldownLockCheck::Available,
        &mut append,
    )
}

#[test]
fn checked_fence_aborts_on_a_caught_gap_before_the_first_write() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let run = "early-gap";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let second = append_first_phase(&store, &first);
    let third = phase_after(&second);
    let mut write = None;
    let result = checked_fence(&store, run, || {
        assert!(matches!(
            store.apply_envelopes(
                run,
                Some(&store.manifest(run)?),
                std::slice::from_ref(&second)
            ),
            Err(StoreError::Chain(ChainError::SeqGap {
                seq: 2,
                expected: 1
            }))
        ));
        write = Some(store.append_envelopes(
            run,
            (2, &second.event_hash),
            std::slice::from_ref(&third),
        ));
        Ok(third.clone())
    });
    assert!(is_pg_tx_aborted(&result.unwrap_err()));
    assert!(is_pg_tx_aborted(&write.unwrap().unwrap_err()));
    assert_eq!(store.head(run).unwrap(), (2, second.event_hash));
    assert!(store.list_runs().unwrap().is_empty());
}

#[test]
fn checked_fence_refuses_projection_after_an_early_gap() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let run = "early-poison";
    let (first, second) = seed_fenced_wait_pair(&store, run, "p", "r");
    let manifest = store.manifest(run).unwrap();
    let err = checked_fence(&store, run, || {
        assert!(matches!(
            store.apply_envelopes(run, Some(&manifest), std::slice::from_ref(&second)),
            Err(StoreError::Chain(ChainError::SeqGap {
                seq: 2,
                expected: 1
            }))
        ));
        let refused = store.apply_envelopes(run, Some(&manifest), std::slice::from_ref(&first));
        assert!(is_pg_tx_aborted(&refused.unwrap_err()));
        Ok(second.clone())
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
    assert!(server.db.lock().unwrap().proj_events.is_empty());
    assert!(store.list_runs().unwrap().is_empty());
}

#[test]
fn checked_fence_rolls_back_projection_before_append() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let run = "early-rollback";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let err = checked_fence(&store, run, || {
        store.apply_envelopes(run, None, std::slice::from_ref(&first))?;
        Err(StoreError::RunNotFound(run.into()))
    })
    .unwrap_err();
    assert!(matches!(err, StoreError::RunNotFound(id) if id == run));
    assert!(server.db.lock().unwrap().proj_events.is_empty());
    assert!(store.list_runs().unwrap().is_empty());
}

#[test]
fn checked_fence_defers_early_projection_and_refuses_it_after_poison() {
    let (_events, projections, store) = separate_projection_store();
    let run = "deferred";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let second = phase_after(&first);
    for poison in [true, false] {
        let result = checked_fence(&store, run, || {
            store.apply_envelopes(run, None, std::slice::from_ref(&first))?;
            assert!(projections.db.lock().unwrap().proj_events.is_empty());
            store.append_envelopes(run, (1, &first.event_hash), std::slice::from_ref(&second))?;
            if poison {
                let mut bad = second.clone();
                bad.event_hash.clear();
                assert!(matches!(
                    store.apply_envelopes(run, None, &[bad]),
                    Err(StoreError::Chain(ChainError::BadHash { seq: 2 }))
                ));
                let refused = store.apply_envelopes(run, None, std::slice::from_ref(&second));
                assert!(is_pg_tx_aborted(&refused.unwrap_err()));
            }
            Ok(second.clone())
        });
        if poison {
            assert!(is_pg_tx_aborted(&result.unwrap_err()));
            assert_eq!(store.head(run).unwrap(), (1, first.event_hash.clone()));
            assert!(store.list_runs().unwrap().is_empty());
        } else {
            assert_eq!(result.unwrap().event_hash, second.event_hash);
            assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 1);
        }
    }
}

pub(super) fn without_relocking(check: impl FnOnce() + Send + 'static) {
    let (send, receive) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        check();
        send.send(()).unwrap();
    });
    let completed = receive.recv_timeout(Duration::from_secs(10));
    assert_ne!(completed, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
    worker.join().unwrap();
}

pub(super) fn session_lock(store: &PgStore, run: &str) -> brokkr_store::ports::PortLock {
    use brokkr_store::ports::PortLockOutcome;
    let PortLockOutcome::Acquired(lock) = store.try_lock_run(run).unwrap() else {
        panic!("expected run lock");
    };
    lock
}

pub(super) fn session_fence(
    store: &PgStore,
    run: &str,
    mut append: impl FnMut(&dyn EventLog, &dyn ProjectionStore) -> Result<EventEnvelope, StoreError>,
) -> Result<EventEnvelope, StoreError> {
    let lock = session_lock(store, run);
    let ports = lock.session_ports().unwrap();
    let log: &dyn EventLog = match ports.event_log.as_deref() {
        Some(log) => log,
        None => store,
    };
    let proj = ports.projections.as_deref().unwrap();
    ports
        .coordination
        .as_deref()
        .unwrap()
        .append_fenced_checked(
            log,
            (run, &[("p", "r")], OffsetDateTime::UNIX_EPOCH),
            &mut |_, _| unreachable!(),
            CooldownLockCheck::Available,
            &mut || append(log, proj),
        )
}

#[test]
fn checked_fence_session_projection_returns_gap_without_relocking() {
    without_relocking(|| {
        let server = MockPgServer::start();
        let store = PgStore::connect(&server.config()).unwrap();
        let run = "session-gap";
        let (_, second) = seed_fenced_wait_pair(&store, run, "p", "r");
        let manifest = store.manifest(run).unwrap();
        let result = session_fence(&store, run, |_, proj| {
            let applied = proj.apply_envelopes(run, Some(&manifest), std::slice::from_ref(&second));
            assert!(is_pg_tx_aborted(&proj.list_runs().unwrap_err()));
            applied.map(|()| second.clone())
        });
        assert!(
            matches!(
                result,
                Err(StoreError::Chain(ChainError::SeqGap {
                    seq: 2,
                    expected: 1
                }))
            ),
            "{result:?}"
        );
    });
}

enum ForeignWrite {
    Projection,
    Append,
    SessionAppend,
}

fn check_foreign_run(write: ForeignWrite) {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let run = "run-a";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let (other, _) = seed_fenced_wait_pair(&store, "run-b", "p", "r");
    let second = append_first_phase(&store, &first);
    let third = phase_after(&second);
    let callback = |log: &dyn EventLog| {
        let batch = std::slice::from_ref(&second);
        let err = match write {
            ForeignWrite::Projection => store.apply_envelopes("run-b", None, batch),
            ForeignWrite::Append | ForeignWrite::SessionAppend => {
                log.append_envelopes("run-b", (1, &other.event_hash), batch)
            }
        }
        .unwrap_err();
        assert!(
            matches!(err, StoreError::Chain(ChainError::ForeignRun { seq: 2 })),
            "{err:?}"
        );
        let write =
            log.append_envelopes(run, (2, &second.event_hash), std::slice::from_ref(&third));
        assert!(is_pg_tx_aborted(&write.unwrap_err()));
        Ok(third.clone())
    };
    let result = if matches!(write, ForeignWrite::SessionAppend) {
        session_fence(&store, run, |log, _| {
            assert_eq!(log.head("run-b")?, (1, other.event_hash.clone()));
            callback(log)
        })
    } else {
        checked_fence(&store, run, || callback(&store))
    };
    assert!(is_pg_tx_aborted(&result.unwrap_err()));
    assert_eq!(store.head(run).unwrap(), (2, second.event_hash));
    assert_eq!(store.head("run-b").unwrap(), (1, other.event_hash));
}

#[test]
fn checked_fence_aborts_on_foreign_run_append_of_its_event() {
    check_foreign_run(ForeignWrite::Append);
}

#[test]
fn checked_fence_session_refuses_foreign_append_without_relocking() {
    without_relocking(|| check_foreign_run(ForeignWrite::SessionAppend));
}

#[test]
fn checked_fence_aborts_on_foreign_run_projection_of_its_event() {
    check_foreign_run(ForeignWrite::Projection);
}

fn separate_coordination_store() -> (MockPgServer, MockPgServer, PgStore) {
    let events = MockPgServer::start();
    let coord = MockPgServer::start();
    let cfg = events.config();
    let store = PgStore::connect_split(&cfg, &cfg, &coord.config()).unwrap();
    (events, coord, store)
}

#[test]
fn checked_fence_wraps_stale_lag_with_the_landed_split_tip() {
    let (_events, _coord, store) = separate_coordination_store();
    let run = "stale-lag";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let second = phase_after(&first);
    let mut saved = Some(
        checked_fence(&store, run, || {
            store.append_envelopes(run, (1, &first.event_hash), std::slice::from_ref(&second))?;
            Err(StoreError::projection_lag(
                &second,
                StoreError::RunNotFound(run.into()),
            ))
        })
        .unwrap_err(),
    );
    let third = phase_after(&second);
    let err = checked_fence(&store, run, || {
        store.append_envelopes(run, (2, &second.event_hash), std::slice::from_ref(&third))?;
        Err(saved.take().unwrap())
    })
    .unwrap_err();
    assert_eq!(store.head(run).unwrap(), (3, third.event_hash.clone()));
    let StoreError::FencedAppendLanded { envelope, source } = err else {
        panic!("expected landed seq 3, got {err:?}");
    };
    assert_eq!((envelope.seq, envelope.event_hash), (3, third.event_hash));
    assert!(
        matches!(*source, StoreError::ProjectionLag { run_id, committed_head: Some(head), .. }
        if run_id == run && *head == (2, second.event_hash))
    );
}

#[test]
fn checked_fence_requires_the_split_lag_run_and_hash_to_match() {
    let (_events, _coord, store) = separate_coordination_store();
    let run = "split-head";
    let (mut prev, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let second = phase_after(&prev);
    for (lag_run, head) in [
        ("other", Some((2, second.event_hash.clone()))),
        (run, Some((3, second.event_hash))),
        (run, None),
    ] {
        let tip = phase_after(&prev);
        let err = checked_fence(&store, run, || {
            store.append_envelopes(
                run,
                (prev.seq, &prev.event_hash),
                std::slice::from_ref(&tip),
            )?;
            Err(StoreError::ProjectionLag {
                run_id: lag_run.into(),
                committed_head: head.clone().map(Box::new),
                source: Box::new(StoreError::RunNotFound(lag_run.into())),
            })
        })
        .unwrap_err();
        assert!(
            matches!(&err, StoreError::FencedAppendLanded { envelope, source }
            if envelope.event_hash == tip.event_hash &&
                matches!(**source, StoreError::ProjectionLag { .. })),
            "{err:?}"
        );
        prev = tip;
    }
}

#[test]
fn checked_fence_preserves_the_journal_gap_on_shared_rollback() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let run = "journal-gap";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let second = phase_after(&first);
    let journal = store.into_dyn_journal();
    let err = journal
        .append_clear_fenced(run, &[("p", "r")], OffsetDateTime::UNIX_EPOCH, &mut || {
            journal.append_envelopes_if_head(
                run,
                (1, &first.event_hash),
                std::slice::from_ref(&second),
            )?;
            Ok(second.clone())
        })
        .unwrap_err();
    assert!(
        matches!(&err, StoreError::FencedAppendRolledBack { run_id, source }
        if run_id == run && matches!(source.as_ref(), StoreError::Chain(ChainError::SeqGap { seq: 2, expected: 1 }))),
        "{err:?}"
    );
    assert_eq!(journal.head(run).unwrap(), (1, first.event_hash));
}

fn split_validation_failure(retry: bool) {
    let events = MockPgServer::start();
    let projections = MockPgServer::start();
    let coordination = MockPgServer::start();
    let store = PgStore::connect_split(
        &events.config(),
        &projections.config(),
        &coordination.config(),
    )
    .unwrap();
    let run = "split-validation";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let manifest = store.manifest(run).unwrap();
    let project = |event: &EventEnvelope| {
        store.apply_envelopes(run, Some(&manifest), std::slice::from_ref(event))
    };
    let second = phase_after(&first);
    let result = checked_fence(&store, run, || {
        project(&first)?;
        store.append_envelopes(run, (1, &first.event_hash), std::slice::from_ref(&second))?;
        let mut damaged = second.clone();
        damaged.event_hash.clear();
        assert!(matches!(
            project(&damaged),
            Err(StoreError::Chain(ChainError::BadHash { seq: 2 }))
        ));
        if retry {
            project(&second)?;
        } else {
            // Neither an empty append nor replaying an older row repairs seq 2.
            store.append_envelopes(run, (2, &second.event_hash), &[])?;
            project(&first)?;
        }
        Ok(second.clone())
    });
    assert_eq!(store.head(run).unwrap(), (2, second.event_hash.clone()));
    assert_eq!(
        store.list_projected_headers().unwrap()[0].1.head_seq,
        if retry { 2 } else { 1 }
    );
    if retry {
        assert_eq!(result.unwrap().event_hash, second.event_hash);
    } else {
        assert!(
            matches!(&result, Err(StoreError::FencedAppendLanded { envelope, .. }) if envelope.seq == 2 && envelope.event_hash == second.event_hash),
            "{result:?}"
        );
    }
}

#[test]
fn checked_fence_reports_a_split_append_after_caught_bad_hash() {
    split_validation_failure(false);
}

#[test]
fn checked_fence_accepts_a_successful_split_projection_retry() {
    split_validation_failure(true);
}

fn assert_deferred_lag(foreign: bool) {
    let (_events, projections, store) = separate_projection_store();
    let run = "run-1";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let manifest = store.manifest(run).unwrap();
    store
        .apply_envelopes(run, Some(&manifest), std::slice::from_ref(&first))
        .unwrap();
    projections
        .db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut(run)
        .unwrap()
        .4 = "corrupt".into();
    let second = phase_after(&first);
    let third = phase_after(&second);
    let returned = if foreign {
        seed_fenced_wait_pair(&store, "other", "p", "r").0
    } else {
        second.clone()
    };
    let batch = [second, third];
    let err = checked_fence(&store, run, || {
        store.append_envelopes(run, (1, &first.event_hash), &batch)?;
        store.apply_envelopes(run, Some(&manifest), &batch)?;
        Ok(returned.clone())
    })
    .unwrap_err();
    let head = (3, batch[1].event_hash.clone());
    assert_eq!(store.head(run).unwrap(), head);
    assert!(
        matches!(&err, StoreError::ProjectionLag { run_id, committed_head: Some(tip), source }
        if run_id == run && **tip == head && matches!(source.as_ref(), StoreError::DivergentEventLog { .. })),
        "{err:?}"
    );
}

#[test]
fn checked_fence_reports_the_batch_tip_when_returning_its_first_event() {
    assert_deferred_lag(false);
}

#[test]
fn checked_fence_reports_the_batch_tip_when_returning_a_foreign_event() {
    assert_deferred_lag(true);
}

#[test]
fn pg_dead_fence_connection_mid_callback_never_commits_event_or_cooldown() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let key = route_advisory_key("openai", "responses");

    // Subcase A: fence connection dies mid-callback before append_envelopes runs,
    // and a peer acquires the same route fence for another run before the callback writes.
    let srv_a = MockPgServer::start();
    let cfg_a = short_timeout_config(&srv_a.url());
    let store_a = PgStore::connect(&cfg_a).unwrap();
    let peer_a = Arc::new(PgStore::connect(&cfg_a).unwrap());
    let (started_a, wait_a) =
        seed_fenced_wait_pair(&store_a, "run-dead-before", "openai", "responses");

    let err_a = store_a
        .append_clear_fenced(
            "run-dead-before",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                let fence_conn = srv_a
                    .advisory_lock_holder(key)
                    .expect("fence holds advisory lock");
                srv_a.kill_connection(fence_conn);
                srv_a.wait_for_advisory_release(key);

                // Peer takes the same route fence while our callback is still running.
                let peer_entered = Arc::new(Barrier::new(2));
                let peer_release = Arc::new(Barrier::new(2));
                let entered_bg = Arc::clone(&peer_entered);
                let release_bg = Arc::clone(&peer_release);
                let peer_bg = Arc::clone(&peer_a);
                let wait_bg = wait_a.clone();
                let peer_handle = thread::spawn(move || {
                    peer_bg
                        .append_clear_fenced(
                            "run-peer",
                            &[("openai", "responses")],
                            now,
                            &mut |_, _| Ok(Vec::new()),
                            &mut || {
                                entered_bg.wait();
                                release_bg.wait();
                                Ok(wait_bg.clone())
                            },
                        )
                        .unwrap();
                });
                peer_entered.wait();

                let res = store_a
                    .append_envelopes(
                        "run-dead-before",
                        (started_a.seq, &started_a.event_hash),
                        std::slice::from_ref(&wait_a),
                    )
                    .map(|()| wait_a.clone());
                peer_release.wait();
                peer_handle.join().unwrap();
                res
            },
        )
        .unwrap_err();
    assert!(matches!(err_a, StoreError::Io(_)), "{err_a:?}");

    srv_a.wait_for_advisory_release(key);
    let check_a = PgStore::connect(&cfg_a).unwrap();
    assert_eq!(
        check_a.head("run-dead-before").unwrap(),
        (started_a.seq, started_a.event_hash)
    );
    assert!(
        check_a
            .active_cooldowns("2026-12-10T00:00:02Z")
            .unwrap()
            .is_empty(),
        "dead fence must not commit cooldown"
    );
}

#[test]
fn pg_dead_fence_connection_before_commit_rolls_back_event_and_cooldown() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let key = route_advisory_key("openai", "responses");
    // Subcase B: fence connection dies after append_envelopes wrote inside the
    // fencing transaction but before COMMIT.
    let srv_b = MockPgServer::start();
    let cfg_b = short_timeout_config(&srv_b.url());
    let store_b = PgStore::connect(&cfg_b).unwrap();
    let (started_b, wait_b) =
        seed_fenced_wait_pair(&store_b, "run-dead-commit", "openai", "responses");

    let err_b = store_b
        .append_clear_fenced(
            "run-dead-commit",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store_b.append_envelopes(
                    "run-dead-commit",
                    (started_b.seq, &started_b.event_hash),
                    std::slice::from_ref(&wait_b),
                )?;
                let fence_conn = srv_b
                    .advisory_lock_holder(key)
                    .expect("fence holds advisory lock");
                srv_b.kill_connection(fence_conn);
                srv_b.wait_for_advisory_release(key);
                Ok(wait_b.clone())
            },
        )
        .unwrap_err();
    assert!(
        matches!(err_b, StoreError::CommitIndeterminate(_)),
        "{err_b:?}"
    );

    let check_b = PgStore::connect(&cfg_b).unwrap();
    assert_eq!(
        check_b.head("run-dead-commit").unwrap(),
        (started_b.seq, started_b.event_hash)
    );
    assert!(
        check_b
            .active_cooldowns("2026-12-10T00:00:02Z")
            .unwrap()
            .is_empty(),
        "rolled-back fence must not commit cooldown"
    );
}

#[test]
fn pg_fenced_append_matches_server_identity_across_two_addresses() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let alias_url = srv.alias_url();
    assert_ne!(srv.url(), alias_url);

    let ev_cfg = short_timeout_config(&srv.url());
    let co_cfg = short_timeout_config(&alias_url);
    let store = PgStore::connect_split(&ev_cfg, &ev_cfg, &co_cfg).unwrap();
    let (started, wait) = seed_fenced_wait_pair(&store, "run-alias", "openai", "responses");

    srv.db.lock().unwrap().advisory_xact_locks.clear();
    store
        .append_clear_fenced(
            "run-alias",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store
                    .append_envelopes(
                        "run-alias",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&wait),
                    )
                    .map(|()| wait.clone())
            },
        )
        .unwrap();

    assert_eq!(
        store.head("run-alias").unwrap(),
        (wait.seq, wait.event_hash)
    );
    crate::slice2b_tests::assert_responses_cooling(&store);
    let (coord_conn, event_conn, locks) = srv.fence_lock_connections();
    assert_eq!(coord_conn, event_conn);
    let key = route_advisory_key("openai", "responses");
    assert!(locks.iter().all(|&(c, k)| c == coord_conn && k == key));
}

#[test]
fn pg_direct_store_fenced_append_does_not_deadlock_with_concurrent_unfenced_wait() {
    run_with_concurrent_unfenced_wait("run-fenced", "run-unfenced", |_| Ok(()));
}

#[test]
fn pg_unprepared_split_fence_fails_closed_and_never_queries_pg_control_system() {
    use crate::{PgEventLog, PgProjectionStore};

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg_s1 = short_timeout_config(&format!("{}?search_path=s1", srv.url()));
    let cfg_s2 = short_timeout_config(&format!("{}?search_path=s2", srv.url()));
    let _coord_s1 = PgCoordinationStore::connect(&cfg_s1).unwrap();
    let _log_s2 = PgEventLog::connect(&cfg_s2).unwrap();
    let _proj_s2 = PgProjectionStore::connect(&cfg_s2).unwrap();
    let _store_rw = PgStore::connect(&srv.config()).unwrap();
    let _store_ro = PgStore::connect_read_only(&srv.config()).unwrap();
    let split = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();

    let (started, wait) = seed_fenced_wait_pair(&split, "run-unprep", "openai", "responses");
    // Direct split PgStore prepares route epochs automatically at acquisition.
    let ok = split
        .append_clear_fenced(
            "run-unprep",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                split
                    .append_envelopes(
                        "run-unprep",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&wait),
                    )
                    .map(|()| wait.clone())
            },
        )
        .unwrap();
    assert_eq!(ok.seq, 2);
    assert_eq!(
        split.head("run-unprep").unwrap(),
        (wait.seq, wait.event_hash)
    );

    // A dead split fence whose successor bumps epoch refuses and writes nothing.
    let split_dead = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();
    let (started_dead, wait_dead) =
        seed_fenced_wait_pair(&split_dead, "run-unprep-dead", "anthropic", "messages");
    let key_dead = route_advisory_key("anthropic", "messages");
    let cfg_s1_bg = cfg_s1.clone();
    let cfg_s2_bg = cfg_s2.clone();
    let env_bg = started_dead.clone();
    let err = split_dead
        .append_clear_fenced(
            "run-unprep-dead",
            &[("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                let conn = srv.advisory_lock_holder(key_dead).unwrap();
                srv.kill_connection(conn);
                srv.wait_for_advisory_release(key_dead);
                let cfg1 = cfg_s1_bg.clone();
                let cfg2 = cfg_s2_bg.clone();
                let env_c = env_bg.clone();
                std::thread::spawn(move || {
                    let succ = PgStore::connect_split(&cfg2, &cfg2, &cfg1).unwrap();
                    succ.append_clear_fenced(
                        "run-unprep-succ",
                        &[("anthropic", "messages")],
                        now,
                        &mut |_, _| Ok(Vec::new()),
                        &mut || Ok(env_c.clone()),
                    )
                    .unwrap();
                })
                .join()
                .unwrap();
                split_dead
                    .append_envelopes(
                        "run-unprep-dead",
                        (started_dead.seq, &started_dead.event_hash),
                        std::slice::from_ref(&wait_dead),
                    )
                    .map(|()| wait_dead.clone())
            },
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::Io(_)), "{err:?}");
    assert_eq!(
        split_dead.head("run-unprep-dead").unwrap(),
        (started_dead.seq, started_dead.event_hash)
    );
    // Medium 1: pg_control_system() is never queried by any connect or fence path.
    assert!(
        srv.db
            .lock()
            .unwrap()
            .queries
            .iter()
            .all(|q| !q.contains("pg_control_system")),
        "pg_control_system() must never be required"
    );
}

#[test]
fn pg_fenced_journal_append_shares_tx_for_reads_writes_and_projections() {
    use brokkr_store::ports::NewEvent;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    // 1. Journal::append_event + read_stream inside append_clear_fenced share the
    //    fencing connection for head, manifest, read_stream, append, and projection.
    let srv = MockPgServer::start();
    let journal = PgStore::connect(&srv.config()).unwrap().into_dyn_journal();
    start_journal_run(&journal, "run-j", "pg-journal-fence");
    let appended = journal
        .append_clear_fenced("run-j", &[("openai", "responses")], now, &mut || {
            let prior = journal.event_log().read_stream("run-j", 1)?;
            assert_eq!(prior.len(), 1);
            let env = journal.append_event(
                "run-j",
                NewEvent {
                    event_type: EventType::EffectFailed,
                    payload: json!({
                        "effect_id": "fx-j",
                        "error": "rate limited",
                        "waits": [{
                            "provider": "openai",
                            "route": "responses",
                            "until": "2027-01-16T00:00:00Z",
                            "words": "limited",
                            "retry_after_seconds": 30,
                            "seconds": 30,
                            "rounds": 1
                        }]
                    }),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )?;
            let after = journal.event_log().read_stream("run-j", 1)?;
            assert_eq!(after.len(), 2);
            Ok(env)
        })
        .unwrap();
    assert_eq!(appended.seq, 2);
    assert_eq!(journal.head("run-j").unwrap().0, 2);
    assert_eq!(journal.list_runs().unwrap().len(), 1);
    // Bind both transaction sharing and projection advancement (Medium 4).
    let (coord_conn, event_conn, _) = srv.fence_lock_connections();
    let proj_conn = srv.last_query_connection("INSERT INTO brokkr_projected_events");
    assert_eq!(
        coord_conn, event_conn,
        "event append must share fence connection"
    );
    assert_eq!(
        coord_conn, proj_conn,
        "projection apply must share fence connection"
    );
    let check = PgStore::connect(&srv.config()).unwrap();
    let headers = check.list_projected_headers().unwrap();
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].0, "run-j");
    assert_eq!(headers[0].1.head_seq, 2);
    assert_eq!(headers[0].1.head_hash, appended.event_hash);
}

#[test]
fn pg_fenced_non_wait_and_standalone_event_log_share_tx() {
    use crate::PgEventLog;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    // 2. Non-wait event inside append_clear_fenced + standalone PgEventLog inside fence.
    let srv_nw = MockPgServer::start();
    let store_nw = PgStore::connect(&srv_nw.config()).unwrap();
    let raw_log = PgEventLog::connect(&srv_nw.config()).unwrap();
    let raw_coord = PgCoordinationStore::connect(&srv_nw.config()).unwrap();
    let (started_nw, _) = seed_fenced_wait_pair(&store_nw, "run-nw", "openai", "responses");
    let plain = sealed_env(
        "run-nw",
        2,
        &started_nw.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "work"}),
        "2026-12-10T00:00:01Z",
    );
    store_nw
        .append_clear_fenced(
            "run-nw",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store_nw
                    .append_envelopes(
                        "run-nw",
                        (started_nw.seq, &started_nw.event_hash),
                        std::slice::from_ref(&plain),
                    )
                    .map(|()| plain.clone())
            },
        )
        .unwrap();
    let (coord_nw, event_nw, _) = srv_nw.fence_lock_connections();
    assert_eq!(
        coord_nw, event_nw,
        "non-wait append must run on fence connection"
    );
    let plain3 = sealed_env(
        "run-nw",
        3,
        &plain.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "done"}),
        "2026-12-10T00:00:02Z",
    );
    // Standalone PgCoordinationStore is refused at append_clear_fenced.
    let err_standalone = raw_coord
        .append_clear_fenced(
            "run-nw",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || unreachable!("standalone coord must refuse"),
        )
        .unwrap_err();
    assert!(matches!(
        err_standalone,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::MixedStoreHandles)
    ));

    // PgStore::into_dyn_journal runs on the fence connection and bumps brokkr_fence_epochs.
    let dyn_j = store_nw.into_dyn_journal();
    dyn_j
        .append_clear_fenced("run-nw", &[("openai", "responses")], now, &mut || {
            dyn_j
                .event_log()
                .append_envelopes(
                    "run-nw",
                    (plain.seq, &plain.event_hash),
                    std::slice::from_ref(&plain3),
                )
                .map(|()| plain3.clone())
        })
        .unwrap();
    let (coord_dyn, event_dyn, _) = srv_nw.fence_lock_connections();
    assert_eq!(
        coord_dyn, event_dyn,
        "into_dyn_journal event log must run on fence connection"
    );
    assert_eq!(
        srv_nw.db.lock().unwrap().fence_epochs.get(&(
            "public".to_string(),
            crate::fence_epochs::route_epoch_subject("openai", "responses"),
        )),
        Some(&2),
        "each PgStore fence acquisition bumps brokkr_fence_epochs once"
    );
    assert_eq!(raw_log.head("run-nw").unwrap(), (3, plain3.event_hash));
}

#[test]
fn pg_dead_fence_rolls_back_projection_and_unwind_cleans_active_tx() {
    use brokkr_store::ports::{NewEvent, ProjectionStore};

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let key = route_advisory_key("openai", "responses");
    // 3. Dead fence after Journal::append_event rolls back both event and projection.
    let srv_rb = MockPgServer::start();
    let cfg_rb = short_timeout_config(&srv_rb.url());
    let j_rb = PgStore::connect(&cfg_rb).unwrap().into_dyn_journal();
    start_journal_run(&j_rb, "run-rb", "pg-journal-rb");
    let err = j_rb
        .append_clear_fenced("run-rb", &[("openai", "responses")], now, &mut || {
            let env = j_rb.append_event(
                "run-rb",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": "work"}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )?;
            let fence_conn = srv_rb.advisory_lock_holder(key).expect("fence holder");
            srv_rb.kill_connection(fence_conn);
            srv_rb.wait_for_advisory_release(key);
            Ok(env)
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::CommitIndeterminate(_)), "{err:?}");
    let check_rb = PgStore::connect(&cfg_rb).unwrap();
    assert_eq!(check_rb.head("run-rb").unwrap().0, 1);
    assert_eq!(check_rb.list_projected_headers().unwrap()[0].1.head_seq, 1);

    // 4. Panic inside append_clear_fenced unwinds ActiveFenceTxGuard cleanly.
    let srv_p = MockPgServer::start();
    let store_p = PgStore::connect(&srv_p.config()).unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store_p.append_clear_fenced(
            "run-panic",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || panic!("boom inside fence"),
        );
    }));
    assert!(panicked.is_err());
    // Subsequent operations on a fresh store on the same thread see no leaked fence.
    let fresh = PgStore::connect(&srv_p.config()).unwrap();
    let (s_fresh, w_fresh) =
        seed_fenced_wait_pair(&fresh, "run-after-panic", "openai", "responses");
    fresh
        .append_envelopes(
            "run-after-panic",
            (s_fresh.seq, &s_fresh.event_hash),
            std::slice::from_ref(&w_fresh),
        )
        .unwrap();
    assert_eq!(
        fresh.head("run-after-panic").unwrap(),
        (w_fresh.seq, w_fresh.event_hash)
    );
    let _ = ProjectionStore::list_runs(&fresh).unwrap();
}

#[test]
fn pg_db_identity_parsing_and_error_branches() {
    use crate::fence::{parse_session_context, SELECT_SESSION_CONTEXT_SQL};
    use crate::{PgError, PgEventLog, PgRow};

    let empty = parse_session_context(&[]).err().unwrap();
    assert!(matches!(empty, PgError::Protocol(_)));
    let null_sys = parse_session_context(&[PgRow {
        columns: vec![None, Some("16384".into()), Some("public".into())],
    }])
    .err()
    .unwrap();
    assert!(matches!(null_sys, PgError::Protocol(_)));
    let null_oid = parse_session_context(&[PgRow {
        columns: vec![Some("sys".into()), None, Some("public".into())],
    }])
    .err()
    .unwrap();
    assert!(matches!(null_oid, PgError::Protocol(_)));
    let null_schema = parse_session_context(&[PgRow {
        columns: vec![Some("sys".into()), Some("16384".into()), None],
    }])
    .err()
    .unwrap();
    assert!(matches!(null_schema, PgError::Protocol(_)));
    let ok = parse_session_context(&[PgRow {
        columns: vec![
            Some("sys-1".into()),
            Some("16384".into()),
            Some("public".into()),
        ],
    }])
    .unwrap();
    assert_eq!(ok.database, "sys-1");
    assert_eq!(ok.schema, "16384");
    assert_eq!(ok.user, "public");

    // Failing SELECT_SESSION_CONTEXT_SQL refuses connect_initialized and read_session_context.
    let srv = MockPgServer::start();
    srv.db.lock().unwrap().on_query = Some((
        SELECT_SESSION_CONTEXT_SQL.into(),
        Arc::new(|db| {
            db.search_path = crate::test_support::MockSearchPath::Schemas(Vec::new());
        }),
    ));
    let err = PgEventLog::connect(&srv.config()).err().unwrap();
    assert!(matches!(err, PgError::Protocol(_)), "{err:?}");

    let mut raw = crate::PgClient::connect(&srv.config()).unwrap();
    srv.db.lock().unwrap().force_next_error =
        Some(("57P01".into(), "identity probe failed".into()));
    let err_q = crate::fence::read_session_context(&mut raw).err().unwrap();
    assert!(matches!(err_q, PgError::Server { ref sqlstate, .. } if sqlstate == "57P01"));

    // Malformed wait event and cooldown insert failure inside PgStore::append_envelopes.
    let srv_cd = MockPgServer::start();
    let store_cd = PgStore::connect(&srv_cd.config()).unwrap();
    let (started, wait) = seed_fenced_wait_pair(&store_cd, "run-cd-err", "openai", "responses");
    let bad_wait = sealed_env(
        "run-cd-err",
        2,
        &started.event_hash,
        EventType::EffectFailed,
        json!({"effect_id": "fx-bad", "error": "bad", "waits": []}),
        "2026-12-10T00:00:01Z",
    );
    let err_bad = store_cd
        .append_envelopes(
            "run-cd-err",
            (started.seq, &started.event_hash),
            std::slice::from_ref(&bad_wait),
        )
        .unwrap_err();
    assert!(
        matches!(err_bad, StoreError::ProviderWait(_)),
        "{err_bad:?}"
    );

    srv_cd.db.lock().unwrap().force_zero_cooldown_insert = true;
    let err_ins = store_cd
        .append_envelopes(
            "run-cd-err",
            (started.seq, &started.event_hash),
            std::slice::from_ref(&wait),
        )
        .unwrap_err();
    assert!(
        matches!(err_ins, StoreError::DivergentEventLog { .. }),
        "{err_ins:?}"
    );

    let derived = brokkr_store::ports::extract_cooldowns(std::slice::from_ref(&wait)).unwrap();
    let mut closed = crate::PgClient::closed_placeholder();
    let err_closed =
        crate::coordination::apply_derived_tx(&mut closed, None, "run-cd-err", &derived)
            .unwrap_err();
    assert!(matches!(err_closed, StoreError::Io(_)), "{err_closed:?}");
}

#[test]
fn pg_high1_invalid_cooldown_refuses_before_insert_and_poisons_shared_fence() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let store = PgStore::connect(&short_timeout_config(&srv.url())).unwrap();
    let (started, _) = seed_fenced_wait_pair(&store, "run-h1", "openai", "responses");
    let overflow_rounds = (i64::MAX as u64) + 1;
    let bad_rounds = sealed_env(
        "run-h1",
        2,
        &started.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-overflow",
            "error": "rate limited",
            "waits": [{
                "provider": "openai",
                "route": "responses",
                "until": "2027-01-16T00:00:00Z",
                "words": "limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": overflow_rounds
            }]
        }),
        "2026-12-10T00:00:01Z",
    );

    // Subcase A: CooldownFieldOutOfRange refuses BEFORE inserting the event,
    // and poisons the shared fence so swallowing the error cannot commit.
    let mut inner_err: Option<StoreError> = None;
    let mut after_poison_err: Option<StoreError> = None;
    let fence_err = store
        .append_clear_fenced(
            "run-h1",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                inner_err = store
                    .append_envelopes(
                        "run-h1",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&bad_rounds),
                    )
                    .err();
                after_poison_err = store.head("run-h1").err();
                Ok(started.clone())
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            inner_err,
            Some(StoreError::CooldownFieldOutOfRange {
                field: "rounds",
                value
            }) if value == overflow_rounds
        ),
        "{inner_err:?}"
    );
    assert!(
        is_pg_tx_aborted(after_poison_err.as_ref().unwrap()),
        "{after_poison_err:?}"
    );
    assert!(is_pg_tx_aborted(&fence_err), "{fence_err:?}");
    assert_eq!(
        store.head("run-h1").unwrap(),
        (started.seq, started.event_hash.clone())
    );
}

#[test]
fn pg_high1_post_insert_cooldown_failure_poisons_shared_fence() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let store = PgStore::connect(&short_timeout_config(&srv.url())).unwrap();
    let (started, valid_wait) = seed_fenced_wait_pair(&store, "run-h1-b", "openai", "responses");
    srv.db.lock().unwrap().force_zero_cooldown_insert = true;
    let mut post_insert_err: Option<StoreError> = None;
    let commit_refused = store
        .append_clear_fenced(
            "run-h1-b",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                post_insert_err = store
                    .append_envelopes(
                        "run-h1-b",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&valid_wait),
                    )
                    .err();
                Ok(valid_wait.clone())
            },
        )
        .unwrap_err();
    assert!(
        matches!(post_insert_err, Some(StoreError::DivergentEventLog { .. })),
        "{post_insert_err:?}"
    );
    assert!(is_pg_tx_aborted(&commit_refused), "{commit_refused:?}");
    let fresh = PgStore::connect(&short_timeout_config(&srv.url())).unwrap();
    assert_eq!(
        fresh.head("run-h1-b").unwrap(),
        (started.seq, started.event_hash)
    );
}

#[test]
fn pg_high2_nested_fences_isolate_runs_and_routes() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg = short_timeout_config(&srv.url());
    let store_a = PgStore::connect(&cfg).unwrap();
    let store_b = PgStore::connect(&cfg).unwrap();
    let (started_a, _) = seed_fenced_wait_pair(&store_a, "run-nested-a", "openai", "responses");
    let (_started_b, _) = seed_fenced_wait_pair(&store_b, "run-nested-b", "anthropic", "messages");
    let err = store_a
        .append_clear_fenced(
            "run-nested-a",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store_b.append_clear_fenced(
                    "run-nested-b",
                    &[("anthropic", "messages")],
                    now,
                    &mut |_, _| Ok(Vec::new()),
                    &mut || unreachable!("nested fence must refuse before callback"),
                )?;
                Ok(started_a.clone())
            },
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::NestedRouteFence)
    ));
    let check = PgStore::connect(&cfg).unwrap();
    assert_eq!(check.head("run-nested-a").unwrap().0, 1);
    assert_eq!(check.head("run-nested-b").unwrap().0, 1);
}

#[test]
fn pg_high2_nested_fences_isolate_routes_for_same_run() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv_r = MockPgServer::start();
    let cfg_r = short_timeout_config(&srv_r.url());
    let store_r = PgStore::connect(&cfg_r).unwrap();
    let store_r2 = PgStore::connect(&cfg_r).unwrap();
    let (started_r, _) = seed_fenced_wait_pair(&store_r, "run-same-routes", "openai", "responses");
    let key_b = route_advisory_key("anthropic", "messages");
    let err = store_r
        .append_clear_fenced(
            "run-same-routes",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store_r2.append_clear_fenced(
                    "run-same-routes",
                    &[("anthropic", "messages")],
                    now,
                    &mut |_, _| Ok(Vec::new()),
                    &mut || unreachable!("nested X+Y fence must refuse before taking inner locks"),
                )?;
                Ok(started_r.clone())
            },
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::NestedRouteFence)
    ));
    assert!(
        srv_r
            .db
            .lock()
            .unwrap()
            .advisory_xact_locks
            .iter()
            .all(|&(_, k)| k != key_b),
        "refused nested fence must not acquire inner route advisory lock"
    );
    assert_eq!(
        PgStore::connect(&cfg_r)
            .unwrap()
            .head("run-same-routes")
            .unwrap()
            .0,
        1
    );
}

#[test]
fn pg_high4_distinct_role_revoked_insert_is_not_bypassed_in_fence() {
    use crate::PgError;
    use brokkr_store::ports::NewEvent;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg_coord = short_timeout_config(&format!(
        "postgres://coord_rw:pw@127.0.0.1:{}/brokkr",
        srv.port
    ));
    let cfg_event = short_timeout_config(&format!(
        "postgres://event_ro:pw@127.0.0.1:{}/brokkr",
        srv.port
    ));
    let journal: brokkr_store::ports::DynJournal =
        PgStore::connect_split(&cfg_event, &cfg_event, &cfg_coord)
            .unwrap()
            .into_dyn_journal();
    start_journal_run(&journal, "run-acl", "acl-check");
    srv.db
        .lock()
        .unwrap()
        .denied_insert_roles
        .insert(("event_ro".into(), "brokkr_events".into()));

    let err = journal
        .append_clear_fenced("run-acl", &[("openai", "responses")], now, &mut || {
            journal.append_event(
                "run-acl",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": "blocked-acl"}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &err,
            StoreError::Io(io)
                if io.get_ref().and_then(|s| s.downcast_ref::<PgError>()).is_some_and(|pg| pg.sqlstate() == Some("42501"))
        ),
        "event role ACL 42501 must not be bypassed by coord role, got: {err:?}"
    );
    assert_eq!(journal.head("run-acl").unwrap().0, 1);
}

#[test]
fn pg_high7_fenced_projection_failure_returns_rolled_back_not_lag() {
    use brokkr_store::ports::NewEvent;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let key = route_advisory_key("openai", "responses");

    // Subcase A: fence connection dies between event INSERT and projection apply.
    let srv_a = Arc::new(MockPgServer::start());
    let cfg_a = short_timeout_config(&srv_a.url());
    let j_a = PgStore::connect(&cfg_a).unwrap().into_dyn_journal();
    start_journal_run(&j_a, "run-h7-die", "h7-die");
    let kill_srv = Arc::clone(&srv_a);
    srv_a.db.lock().unwrap().on_query_unlocked = Some((
        "SELECT feature, bundle_name, created_at, head_seq, head_hash FROM brokkr_projected_runs WHERE run_id = $1 FOR UPDATE".into(),
        Arc::new(move || {
            if let Some(conn) = kill_srv.advisory_lock_holder(key) {
                kill_srv.kill_connection(conn);
            }
        }),
    ));
    let err_a = j_a
        .append_clear_fenced("run-h7-die", &[("openai", "responses")], now, &mut || {
            j_a.append_event(
                "run-h7-die",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": "rolled-back-die"}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &err_a,
            StoreError::FencedAppendRolledBack { run_id, .. } if run_id == "run-h7-die"
        ),
        "expected FencedAppendRolledBack (never ProjectionLag), got: {err_a:?}"
    );
    srv_a.wait_for_advisory_release(key);
    let check_a = PgStore::connect(&cfg_a).unwrap();
    assert_eq!(check_a.head("run-h7-die").unwrap().0, 1);
    assert_eq!(check_a.list_projected_headers().unwrap()[0].1.head_seq, 1);

    // Subcase B: divergent projection inside shared fence rolls back event and
    // returns FencedAppendRolledBack (never ProjectionLag).
    let srv_b = MockPgServer::start();
    let cfg_b = short_timeout_config(&srv_b.url());
    let j_b = PgStore::connect(&cfg_b).unwrap().into_dyn_journal();
    start_journal_run(&j_b, "run-h7-div", "h7-div");
    srv_b
        .db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("run-h7-div")
        .unwrap()
        .4 = "corrupt-hash".into();
    let err_b = j_b
        .append_clear_fenced("run-h7-div", &[("openai", "responses")], now, &mut || {
            j_b.append_event(
                "run-h7-div",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": "rolled-back-div"}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &err_b,
            StoreError::FencedAppendRolledBack { run_id, source }
                if run_id == "run-h7-div"
                    && matches!(source.as_ref(), StoreError::DivergentEventLog { .. })
        ),
        "expected FencedAppendRolledBack(DivergentEventLog), got: {err_b:?}"
    );
    let check_b = PgStore::connect(&cfg_b).unwrap();
    assert_eq!(check_b.head("run-h7-div").unwrap().0, 1);
}

#[test]
fn pg_high7_split_topology_projection_failure_returns_projection_lag() {
    use brokkr_store::ports::NewEvent;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv_c = MockPgServer::start();
    let cfg_s1 = short_timeout_config(&format!("{}?search_path=s1", srv_c.url()));
    let cfg_s2 = short_timeout_config(&format!("{}?search_path=s2", srv_c.url()));
    let j_c: brokkr_store::ports::DynJournal = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1)
        .unwrap()
        .into_dyn_journal();
    start_journal_run(&j_c, "run-h7-split", "h7-split");
    srv_c
        .db
        .lock()
        .unwrap()
        .denied_insert_roles
        .insert(("brokkr".into(), "brokkr_projected_events".into()));
    let err_c = j_c
        .append_clear_fenced("run-h7-split", &[("openai", "responses")], now, &mut || {
            j_c.append_event(
                "run-h7-split",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": "split-durable"}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &err_c,
            StoreError::ProjectionLag { run_id, .. } if run_id == "run-h7-split"
        ),
        "split topology event committed before projection failed -> ProjectionLag, got: {err_c:?}"
    );
    assert_eq!(j_c.head("run-h7-split").unwrap().0, 2);
}

#[test]
fn pg_medium2_run_metadata_inside_fence_does_not_deadlock_with_concurrent_unfenced_wait() {
    run_with_concurrent_unfenced_wait("run-meta-fenced", "run-meta-unfenced", |store| {
        let meta = store
            .run_metadata("run-meta-fenced")?
            .expect("seeded run has metadata");
        assert_eq!(meta.feature, "pg-same-route");
        Ok(())
    });
}

#[test]
fn pg_live_proof_epoch_helpers_and_v4_to_v5_migration_edges() {
    use crate::fence::prove_same_live_server_with_nonce;
    use crate::fence_epochs::{bump_fence_epochs, require_fence_epochs_tx, route_epoch_subject};
    use crate::{PgClient, PgError};
    use std::collections::{BTreeMap, BTreeSet};

    let srv_a = MockPgServer::start();
    let srv_b = MockPgServer::start();
    let mut c_a = PgClient::connect(&srv_a.config()).unwrap();
    let mut c_a2 = PgClient::connect(&srv_a.config()).unwrap();
    let mut c_b = PgClient::connect(&srv_b.config()).unwrap();
    let mut c_b2 = PgClient::connect(&srv_b.config()).unwrap();

    assert!(prove_same_live_server_with_nonce(&mut c_a, &mut c_a2, 4242).unwrap());
    assert!(!prove_same_live_server_with_nonce(&mut c_a, &mut c_b, 4243).unwrap());
    c_a2.query("SELECT pg_try_advisory_lock($1::bigint)", &[Some("4244")])
        .unwrap();
    assert!(!prove_same_live_server_with_nonce(&mut c_a, &mut c_b, 4244).unwrap());
    c_a2.query("SELECT pg_advisory_unlock($1::bigint)", &[Some("4244")])
        .unwrap();
    c_b2.query("SELECT pg_try_advisory_lock($1::bigint)", &[Some("4245")])
        .unwrap();
    assert!(!prove_same_live_server_with_nonce(&mut c_a, &mut c_b, 4245).unwrap());
    c_b2.query("SELECT pg_advisory_unlock($1::bigint)", &[Some("4245")])
        .unwrap();
    let mut closed = PgClient::closed_placeholder();
    let closed_err = prove_same_live_server_with_nonce(&mut c_a, &mut closed, 4246).unwrap_err();
    assert!(matches!(closed_err, PgError::ConnectionClosed));
    let relock = c_a2
        .query("SELECT pg_try_advisory_lock($1::bigint)", &[Some("4246")])
        .unwrap();
    assert_eq!(relock.rows[0].get_str(0).unwrap(), "t");
    c_a2.query("SELECT pg_advisory_unlock($1::bigint)", &[Some("4246")])
        .unwrap();

    assert!(bump_fence_epochs(&mut c_a, &BTreeSet::new())
        .unwrap()
        .is_empty());
    let mut subjects = BTreeSet::new();
    let subj = route_epoch_subject("openai", "responses");
    subjects.insert(subj.clone());
    srv_a.db.lock().unwrap().force_empty_returning = true;
    let empty_ret = bump_fence_epochs(&mut c_a, &subjects).unwrap_err();
    assert!(
        matches!(
            &empty_ret,
            StoreError::Io(io)
                if io.get_ref().and_then(|s| s.downcast_ref::<PgError>()).is_some_and(|pg| matches!(pg, PgError::Protocol(_)))
        ),
        "{empty_ret:?}"
    );
    srv_a.db.lock().unwrap().force_empty_returning = false;
    let mut expected = BTreeMap::new();
    expected.insert(subj.clone(), 1);
    assert_lock_proof_lost(&require_fence_epochs_tx(&mut c_a, &expected).unwrap_err());
    let e1 = bump_fence_epochs(&mut c_a, &subjects).unwrap();
    assert_eq!(e1.get(&subj), Some(&1));
    let e2 = bump_fence_epochs(&mut c_a, &subjects).unwrap();
    assert_eq!(e2.get(&subj), Some(&2));
    assert_lock_proof_lost(&require_fence_epochs_tx(&mut c_a, &e1).unwrap_err());

    let srv_v4 = MockPgServer::start();
    {
        let mut db = srv_v4.db.lock().unwrap();
        db.schema_meta.insert("event_log".into(), 4);
        db.schema_meta.insert("projection".into(), 4);
        db.schema_meta.insert("coordination".into(), 4);
        db.omit_tables.insert("brokkr_fence_epochs".into());
    }
    assert!(matches!(
        PgStore::connect_read_only(&srv_v4.config()),
        Err(PgError::IncompatibleSchema(_))
    ));
    srv_v4.db.lock().unwrap().omit_tables.clear();
    let _upgraded = PgStore::connect(&srv_v4.config()).unwrap();
    assert_eq!(
        srv_v4.db.lock().unwrap().schema_meta.get("event_log"),
        Some(&crate::schema::CURRENT_SCHEMA_VERSION)
    );
    assert!(srv_v4
        .db
        .lock()
        .unwrap()
        .created_tables
        .contains("brokkr_fence_epochs"));

    let raw_log = crate::PgEventLog::connect(&srv_v4.config()).unwrap();
    raw_log
        .prepare_route_fence("no-fence-run", &[("openai", "responses")])
        .unwrap();
    assert!(!raw_log.in_shared_fence_tx("no-fence-run"));
}

#[test]
fn pg_standalone_event_log_inside_store_fence_refuses_mixed_handles() {
    use crate::PgEventLog;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg = short_timeout_config(&srv.url());
    let store = PgStore::connect(&cfg).unwrap();
    let raw_log = PgEventLog::connect(&cfg).unwrap();
    let (started, _) = seed_fenced_wait_pair(&store, "run-mix-ev", "openai", "responses");
    let plain = sealed_env(
        "run-mix-ev",
        2,
        &started.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "refused"}),
        "2026-12-10T00:00:01Z",
    );
    let err = store
        .append_clear_fenced(
            "run-mix-ev",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                raw_log
                    .append_envelopes(
                        "run-mix-ev",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&plain),
                    )
                    .map(|()| plain.clone())
            },
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::MixedStoreHandles)
    ));
    assert_eq!(raw_log.head("run-mix-ev").unwrap(), (1, started.event_hash));
}

#[test]
fn pg_handle_identity_and_live_query_helpers_cover_sharing_and_bad_rows() {
    use crate::fence::PgSessionContext;
    use crate::{PgClient, PgError};

    let session = PgSessionContext {
        database: "db".into(),
        schema: "public".into(),
        user: "brokkr".into(),
    };
    let standalone = crate::fence::PgHandleIdentity::standalone(session.clone());
    assert!(!standalone.is_shared_tx_with(&standalone));
    let store_id = uuid::Uuid::new_v4();
    let a = crate::fence::PgHandleIdentity::in_group_for_store(store_id, 7, session.clone());
    let b = crate::fence::PgHandleIdentity::in_group_for_store(store_id, 7, session.clone());
    assert!(a.is_shared_tx_with(&b));
    let other_store = crate::fence::PgHandleIdentity::in_group_for_store(
        uuid::Uuid::new_v4(),
        7,
        session.clone(),
    );
    assert!(!a.is_shared_tx_with(&other_store));
    let other_group =
        crate::fence::PgHandleIdentity::in_group_for_store(store_id, 8, session.clone());
    assert!(!a.is_shared_tx_with(&other_group));
    let other_session = crate::fence::PgHandleIdentity::in_group_for_store(
        store_id,
        7,
        PgSessionContext {
            database: "db2".into(),
            ..session
        },
    );
    assert!(!a.is_shared_tx_with(&other_session));

    let srv = MockPgServer::start();
    let mut client = PgClient::connect(&srv.config()).unwrap();
    assert!(crate::fence::query_bool(
        &mut client,
        "SELECT pg_try_advisory_lock($1::bigint)",
        &[Some("991")]
    )
    .unwrap());
    let mut other = PgClient::connect(&srv.config()).unwrap();
    assert!(!crate::fence::query_bool(
        &mut other,
        "SELECT pg_try_advisory_lock($1::bigint)",
        &[Some("991")]
    )
    .unwrap());
    assert!(crate::fence::query_bool(
        &mut client,
        "SELECT pg_advisory_unlock($1::bigint)",
        &[Some("991")]
    )
    .unwrap());
    let empty = crate::fence::query_bool(
        &mut client,
        "SELECT 1 FROM brokkr_runs WHERE run_id = $1",
        &[Some("absent")],
    )
    .unwrap_err();
    assert!(
        matches!(empty, PgError::Protocol(ref msg) if msg.contains("got 0 rows")),
        "{empty:?}"
    );
    let bad = crate::fence::query_bool(
        &mut client,
        "SELECT COUNT(*) FROM brokkr_projected_events",
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(bad, PgError::Protocol(ref msg) if msg.contains("expected boolean value")),
        "{bad:?}"
    );
}

#[test]
fn pg_active_fence_internal_guards_cover_poison_split_and_projection_edges() {
    use std::collections::{BTreeMap, BTreeSet};

    use brokkr_store::TopologyRefusal;

    use crate::fence::{
        in_shared_log_transaction, poison_shared_fence_for_handle, prepare_route_fence_for_handle,
        try_with_active_tx, ActiveFenceTxGuard, FenceCall, FenceDispatch, FenceOp,
        PgHandleIdentity, PgSessionContext,
    };

    let session = PgSessionContext {
        database: "db".into(),
        schema: "public".into(),
        user: "brokkr".into(),
    };
    let store_id = uuid::Uuid::new_v4();
    let coord_identity = PgHandleIdentity::for_store(store_id, session.clone());
    let shared_identity =
        PgHandleIdentity::in_group_for_store(store_id, coord_identity.live_group, session.clone());
    let split_identity = PgHandleIdentity::for_store(store_id, session.clone());
    let other_identity = PgHandleIdentity::for_store(uuid::Uuid::new_v4(), session);
    let routes = BTreeSet::new();

    // Calls outside an active fence are inert.
    assert!(prepare_route_fence_for_handle(&shared_identity, "run").is_ok());
    poison_shared_fence_for_handle(&shared_identity, "run");

    let client = Arc::new(std::sync::Mutex::new(crate::PgClient::closed_placeholder()));
    let mut slot = crate::lock_client(&client);
    let guard = ActiveFenceTxGuard::enter(
        "run",
        store_id,
        (&routes, 0),
        crate::claim::ColocatedPorts {
            event_log: true,
            projections: true,
        },
        (Arc::clone(&coord_identity), Arc::as_ptr(&client)),
        BTreeMap::new(),
        &mut slot,
    );
    assert!(in_shared_log_transaction(&shared_identity, "run"));
    assert!(!in_shared_log_transaction(&shared_identity, "other"));
    assert!(!in_shared_log_transaction(&split_identity, "run"));
    poison_shared_fence_for_handle(&shared_identity, "other");
    poison_shared_fence_for_handle(&split_identity, "run");

    // A shared read can return an error without poisoning the fence.
    let read_call = FenceCall {
        client: &client,
        identity: &shared_identity,
        run_id: "run",
        routes: &routes,
        op: FenceOp::Read,
    };
    let read = try_with_active_tx(&read_call, |_| -> Result<(), StoreError> {
        Err(StoreError::RunNotFound("missing".into()))
    });
    assert!(matches!(
        read,
        FenceDispatch::Handled(Err(StoreError::RunNotFound(_)))
    ));
    assert!(prepare_route_fence_for_handle(&shared_identity, "run").is_ok());

    // Non-write handles of another store are outside the fence, not mixed.
    let foreign_read = FenceCall {
        client: &client,
        identity: &other_identity,
        run_id: "run",
        routes: &routes,
        op: FenceOp::Read,
    };
    assert!(matches!(
        try_with_active_tx(&foreign_read, |_| -> Result<(), StoreError> {
            panic!("foreign read must not run")
        }),
        FenceDispatch::NoFence
    ));

    // Poison the fence through a matching shared handle, then a split write
    // must be refused as aborted.
    poison_shared_fence_for_handle(&shared_identity, "run");
    assert!(matches!(
        prepare_route_fence_for_handle(&other_identity, "run"),
        Err(StoreError::UnsupportedTopology(
            TopologyRefusal::MixedStoreHandles
        ))
    ));
    assert!(is_pg_tx_aborted(
        &prepare_route_fence_for_handle(&shared_identity, "run").unwrap_err()
    ));
    let split_write = FenceCall {
        client: &client,
        identity: &split_identity,
        run_id: "run",
        routes: &routes,
        op: FenceOp::Append(&[]),
    };
    match try_with_active_tx(&split_write, |_| -> Result<(), StoreError> {
        panic!("poisoned split write must not run")
    }) {
        FenceDispatch::Handled(Err(err)) => assert!(is_pg_tx_aborted(&err), "{err:?}"),
        other => panic!(
            "expected poisoned refusal, got {:?}",
            matches!(other, FenceDispatch::NoFence)
        ),
    }
    drop(guard);
}

#[test]
fn pg_bump_and_seed_empty_subjects_is_a_no_op() {
    use std::collections::BTreeSet;

    let srv = MockPgServer::start();
    let mut client = crate::PgClient::connect(&srv.config()).unwrap();
    let before = srv.db.lock().unwrap().conn_queries.len();
    assert!(
        crate::fence_epochs::bump_and_seed_fence_epochs(&mut client, &BTreeSet::new())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        srv.db.lock().unwrap().conn_queries.len(),
        before,
        "an empty subject set must not open a transaction or issue a query"
    );
}

#[test]
fn pg_coord_binding_insert_failure_is_reported() {
    use crate::{PgError, PgStore};

    let srv = MockPgServer::start();
    srv.db.lock().unwrap().force_coord_binding_error =
        Some(("57P01".into(), "binding insert failed".into()));
    let cfg = srv.config();
    let err = PgStore::connect_split(&cfg, &cfg, &cfg)
        .err()
        .expect("binding insert failure must refuse connect");
    assert!(
        matches!(err, PgError::Server { ref sqlstate, .. } if sqlstate == "57P01"),
        "{err:?}"
    );
}

#[test]
fn pg_split_connect_link_failure_is_reported() {
    use crate::fence::SELECT_SESSION_CONTEXT_SQL;
    use crate::{PgError, PgStore};

    let core = MockPgServer::start();
    let proj = MockPgServer::start();
    proj.db.lock().unwrap().on_query = Some((
        SELECT_SESSION_CONTEXT_SQL.into(),
        Arc::new(|db| {
            db.force_next_error = Some(("57P01".into(), "link probe failed".into()));
        }),
    ));
    let err = PgStore::connect_split(&core.config(), &proj.config(), &core.config())
        .err()
        .expect("link probe failure must refuse connect");
    assert!(
        matches!(err, PgError::Server { ref sqlstate, .. } if sqlstate == "57P01"),
        "{err:?}"
    );
}

#[test]
fn pg_derived_cooldown_bump_failure_on_event_link_is_reported() {
    use std::sync::Mutex;

    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_store::ports::extract_cooldowns;

    use crate::fence::OwnedEventLogLink;
    use crate::PgClient;

    let wait = sealed_env(
        "run-cd-link",
        2,
        ZERO_HASH,
        EventType::EffectFailed,
        crate::test_support::fixtures::rate_limited_wait_payload(),
        "2026-12-10T00:00:01Z",
    );
    let derived = extract_cooldowns(std::slice::from_ref(&wait)).unwrap();
    let event_srv = MockPgServer::start();
    let coord_srv = MockPgServer::start();
    let event_client = PgClient::connect(&event_srv.config()).unwrap();
    event_srv.db.lock().unwrap().force_next_error =
        Some(("57P01".into(), "event bump failed".into()));
    let mut tx = PgClient::connect(&coord_srv.config()).unwrap();
    let link = OwnedEventLogLink {
        store_id: uuid::Uuid::new_v4(),
        client: Arc::new(Mutex::new(event_client)),
        same_epoch_table: false,
    };
    let err = crate::coordination::apply_derived_tx(&mut tx, Some(&link), "run-cd-link", &derived)
        .unwrap_err();
    crate::locks::tests::assert_pg_server_error(&err, "57P01");
}

#[test]
fn pg_colocated_unfenced_wait_append_insert_error_is_reported() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let (started, wait) = seed_fenced_wait_pair(&store, "run-insert-err", "openai", "responses");
    srv.db.lock().unwrap().force_insert_event_error =
        Some(("23505".into(), "duplicate event".into()));
    let err = store
        .append_envelopes(
            "run-insert-err",
            (started.seq, &started.event_hash),
            std::slice::from_ref(&wait),
        )
        .unwrap_err();
    assert!(
        matches!(err, StoreError::AppendConflict { seq } if seq == wait.seq),
        "{err:?}"
    );
}
