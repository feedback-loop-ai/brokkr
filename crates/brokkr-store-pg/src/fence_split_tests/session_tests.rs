//! Route fences must retain both transaction ownership and the session's lock proof.

mod repair_tests;

use super::*;
use crate::fence_tests::is_pg_tx_aborted;
use brokkr_store::ports::{folded_run, PortLockOutcome, RebuildCheck};

const RUN: &str = "run-b";
const OTHER: &str = "run-a";
const ROUTES: &[(&str, &str)] = &[("p", "r")];
const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

fn projected_run() -> (MockPgServer, PgStore, brokkr_core::envelope::EventEnvelope) {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let first = seed_projected(&store, RUN);
    (server, store, first)
}

fn assert_nested<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(
        matches!(
            result,
            Err(StoreError::UnsupportedTopology(
                TopologyRefusal::NestedRouteFence
            ))
        ),
        "{result:?}"
    );
}

#[test]
fn lost_session_cannot_write_through_base_or_dispatch_fence() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let lock = session_lock(&store, RUN);
    let ports = lock.session_ports().unwrap();
    let log = ports.event_log.as_deref().unwrap();
    let proj = ports.projections.as_deref().unwrap();
    let PortLockOutcome::Acquired(dispatch) = store.try_lock_dispatch().unwrap() else {
        panic!("dispatch lock");
    };
    let coord = dispatch
        .session_ports()
        .unwrap()
        .coordination
        .as_deref()
        .unwrap();
    server.close_advisory_lock_session_for("run", RUN);
    for run in [RUN, OTHER] {
        let first = seed_projected(&store, run);
        let second = phase_after(&first);
        let mut append = || append_stale(log, run, &first.event_hash, &second);
        assert_session_refusal(checked_fence(&store, run, &mut append));
        assert_session_refusal(coord.append_clear_fenced(
            run,
            ROUTES,
            NOW,
            &mut |_, _| unreachable!(),
            &mut append,
        ));
        let journal = Journal::new(log, &store, &store).unwrap();
        assert_session_refusal(journal.append_clear_fenced(run, ROUTES, NOW, &mut append));
        let caught = checked_fence(&store, run, || {
            assert_session_refusal(proj.apply_envelopes(run, None, std::slice::from_ref(&second)));
            Ok(second.clone())
        });
        assert!(is_pg_tx_aborted(&caught.unwrap_err()));
        assert_eq!(store.head(run).unwrap(), (1, first.event_hash));
    }
    let headers = store.list_projected_headers().unwrap();
    assert_eq!(headers.len(), 2);
    assert!(headers.iter().all(|(_, h)| h.head_seq == 1));
}

#[test]
fn mixed_session_cannot_hide_fenced_run_in_batch_or_kept_row() {
    let (server, store, first) = projected_run();
    let kept = folded_run(&store, RUN).unwrap();
    let lock = session_lock(&store, OTHER);
    let ports = lock.session_ports().unwrap();
    let log = ports.event_log.as_deref().unwrap();
    let proj = ports.projections.as_deref().unwrap();
    let err = checked_fence(&store, RUN, || {
        assert_session_refusal(append_stale(
            log,
            OTHER,
            &first.event_hash,
            &phase_after(&first),
        ));
        Ok(first.clone())
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
    assert_session_refusal(checked_fence(&store, RUN, || {
        proj.keep_run(&kept)?;
        Ok(first.clone())
    }));
    assert!(server.db.lock().unwrap().kept_runs.is_empty());
    server.clear_session_lock_without_closing("run", OTHER);
    let result = checked_fence(&store, OTHER, || {
        proj.keep_run(&kept)?;
        Ok(first.clone())
    });
    assert!(matches!(result, Err(StoreError::LockLost)), "{result:?}");
}

#[test]
fn fenced_projection_rejects_foreign_kept_row_and_aborts() {
    let (server, store, first) = projected_run();
    let kept = folded_run(&store, RUN).unwrap();
    let err = session_fence(&store, OTHER, |_, proj| {
        assert_session_refusal(proj.keep_run(&kept));
        Ok(first.clone())
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
    assert!(server.db.lock().unwrap().kept_runs.is_empty());
}

fn check_reindex<E: EventLog, P: ProjectionStore, C: CoordinationStore>(
    server: &MockPgServer,
    journal: Journal<E, P, C>,
) {
    let err = journal
        .append_clear_fenced(RUN, ROUTES, NOW, &mut || {
            let second = journal.append_event(RUN, phase_event("build", "2026-12-10T00:00:02Z"))?;
            assert_eq!(journal.reindex()?, 2);
            let owner = server.last_query_connection("INSERT INTO brokkr_events");
            assert_eq!(
                server.last_query_connection("LOCK TABLE brokkr_projected_runs"),
                owner
            );
            assert_eq!(journal.head(RUN)?, (2, second.event_hash));
            Err(StoreError::RunNotFound(RUN.into()))
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::RunNotFound(id) if id == RUN));
    assert_eq!(journal.head(RUN).unwrap().0, 1);
}

#[test]
fn unified_reindex_uses_the_append_connection() {
    without_relocking(|| {
        let server = MockPgServer::start();
        let store = PgStore::connect(&server.config()).unwrap();
        seed_projected(&store, RUN);
        check_reindex(&server, Journal::new(&store, &store, &store).unwrap());
        check_reindex(&server, store.into_dyn_journal());
    });
}

#[test]
fn split_log_kept_row_rolls_back_with_coordination() {
    let (_events, coord, store) = separate_event_store();
    let first = seed_projected(&store, RUN);
    let kept = folded_run(&store, RUN).unwrap();
    let journal = store.into_dyn_journal();
    let result = journal.append_clear_fenced(RUN, ROUTES, NOW, &mut || {
        // The split log is durable independently. A mislabeled projection
        // still fails validation without poisoning the coordination write.
        assert!(matches!(
            journal
                .projections()
                .apply_envelopes(OTHER, None, std::slice::from_ref(&first)),
            Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
        ));
        journal.projections().keep_run(&kept)?;
        assert_eq!(coord.db.lock().unwrap().kept_runs[RUN].1, 1);
        Err(StoreError::RunNotFound(RUN.into()))
    });
    assert!(matches!(result, Err(StoreError::RunNotFound(id)) if id == RUN));
    assert!(coord.db.lock().unwrap().kept_runs.is_empty());
}

#[test]
fn base_projection_reads_refuse_poisoned_fence() {
    let (_server, store, first) = projected_run();
    let err = checked_fence(&store, RUN, || {
        let mut reject = |id: &str| Err(StoreError::RunNotFound(id.into()));
        let check = RebuildCheck::Callback(&mut reject);
        let rebuild = store.rebuild_from_checked(&store, check);
        assert!(matches!(rebuild, Err(StoreError::RunNotFound(id)) if id == RUN));
        assert!(is_pg_tx_aborted(&store.list_runs().unwrap_err()));
        assert!(is_pg_tx_aborted(
            &store.kept_runs(&KeptAsk::Rows).unwrap_err()
        ));
        Ok(first.clone())
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
}

#[test]
fn separate_projection_cannot_publish_uncommitted_head() {
    let (_events, projection, store) = separate_projection_store();
    let first = seed_projected(&store, RUN);
    let lock = session_lock(&store, RUN);
    let ports = lock.session_ports().unwrap();
    let log = ports.event_log.as_deref().unwrap();
    let journal = Journal::new(log, &store, ports.coordination.as_deref().unwrap()).unwrap();
    for rebuild in [true, false] {
        let result = journal.append_clear_fenced(RUN, ROUTES, NOW, &mut || {
            let second = journal.append_event(RUN, phase_event("build", "2026-12-10T00:00:02Z"))?;
            assert_eq!(second.seq, 2);
            if rebuild {
                assert_session_refusal(journal.reindex());
            } else {
                let kept = folded_run(log, RUN)?;
                assert_eq!(kept.row.folded.0, 2);
                assert_session_refusal(store.keep_run(&kept));
            }
            Err(StoreError::RunNotFound(RUN.into()))
        });
        assert!(matches!(result, Err(StoreError::RunNotFound(id)) if id == RUN));
        assert_eq!(store.head(RUN).unwrap(), (1, first.event_hash.clone()));
        assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 1);
        assert!(projection.db.lock().unwrap().kept_runs.is_empty());
    }
}

#[test]
fn session_reads_and_liveness_do_not_relock() {
    without_relocking(|| {
        let (_server, store, first) = projected_run();
        let lock = session_lock(&store, RUN);
        // PortLock::is_held takes &mut self. Its probe runs the same check
        // while the session ports borrow the lock.
        let probe = lock.liveness_probe().unwrap();
        let ports = lock.session_ports().unwrap();
        let log = ports.event_log.as_deref().unwrap();
        let coord = ports.coordination.as_deref().unwrap();
        let result =
            coord.append_clear_fenced(RUN, ROUTES, NOW, &mut |_, _| unreachable!(), &mut || {
                assert_eq!(log.run_origin_host(RUN)?, None);
                assert_eq!(log.run_claim_lease(RUN)?, None);
                assert_nested(log.create_run(OTHER, &sample_manifest(OTHER)));
                assert!(coord.active_cooldowns("2026-12-10T00:00:02Z")?.is_empty());
                assert!(coord.list_queue()?.is_empty());
                assert_nested(coord.apply_cooldowns(RUN, &[]));
                assert_nested(coord.try_lock_dispatch());
                assert!(probe.is_held());
                assert!(lock.set_peer_guard(None));
                log.poison_shared_fence(RUN);
                assert!(!probe.is_held());
                assert!(is_pg_tx_aborted(&coord.list_queue().unwrap_err()));
                Ok(first.clone())
            });
        assert!(is_pg_tx_aborted(&result.unwrap_err()));
    });
}

#[test]
fn live_session_refuses_its_threads_contended_route() {
    without_relocking(|| {
        let server = MockPgServer::start();
        let store = PgStore::connect(&server.config()).unwrap();
        let (first, wait) = seed_fenced_wait_pair(&store, RUN, "p", "r");
        let lock = session_lock(&store, RUN);
        let log = lock.session_ports().unwrap().event_log.as_deref().unwrap();
        assert_nested(checked_fence(&store, OTHER, || {
            use crate::fence::check_route_wait;
            check_route_wait(
                &mut crate::lock_client(&store.event_log),
                route_advisory_key("p", "s"),
            )?;
            append_stale(log, RUN, &first.event_hash, &wait)
        }));
        assert_eq!(store.head(RUN).unwrap(), (1, first.event_hash));
    });
}

#[test]
fn session_reindex_reads_all_runs_without_keeping_foreign_rows() {
    without_relocking(|| {
        let (server, store, _) = projected_run();
        let other = seed_projected(&store, OTHER);
        let lock = session_lock(&store, RUN);
        let ports = lock.session_ports().unwrap();
        let journal = Journal::new(
            ports.event_log.as_deref().unwrap(),
            ports.projections.as_deref().unwrap(),
            ports.coordination.as_deref().unwrap(),
        )
        .unwrap();
        journal
            .append_clear_fenced(RUN, ROUTES, NOW, &mut || {
                let second =
                    journal.append_event(RUN, phase_event("build", "2026-12-10T00:00:02Z"))?;
                assert_eq!(journal.head(OTHER)?, (1, other.event_hash.clone()));
                assert_eq!(journal.reindex()?, 3);
                Ok(second)
            })
            .unwrap();
        let headers = store.list_projected_headers().unwrap();
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0].1.head_hash, other.event_hash);
        assert_eq!(headers[1].1.head_seq, 2);
        assert_eq!(server.db.lock().unwrap().kept_runs[RUN].1, 2);
        assert!(!server.db.lock().unwrap().kept_runs.contains_key(OTHER));
    });
}

fn refuse_mixed_rebuild(store: &PgStore, log: &dyn EventLog, target: &dyn ProjectionStore) {
    let journal = Journal::new(store, store, store).unwrap();
    let err = checked_fence(store, RUN, || {
        let second = journal.append_event(RUN, phase_event("build", "2026-12-10T00:00:02Z"))?;
        assert_session_refusal(target.rebuild_from(log));
        Ok(second)
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
    assert_eq!(store.head(RUN).unwrap().0, 1);
    assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 1);
}

#[test]
fn fenced_log_cannot_rebuild_an_independent_target() {
    let (server, store, _) = projected_run();
    let separate = MockPgServer::start();
    let standalone = PgProjectionStore::connect(&separate.config()).unwrap();
    assert_eq!(standalone.rebuild_from(&store).unwrap(), 1);
    refuse_mixed_rebuild(&store, &store, &standalone);
    let observer = PgStore::connect(&separate.config()).unwrap();
    assert_eq!(observer.list_projected_headers().unwrap()[0].1.head_seq, 1);
    let peer = PgStore::connect(&server.config()).unwrap();
    refuse_mixed_rebuild(&store, &store, &peer);
}

#[test]
fn fenced_target_cannot_rebuild_from_a_different_session() {
    let (_server, store, _) = projected_run();
    let lock = session_lock(&store, RUN);
    let log = lock.session_ports().unwrap().event_log.as_deref().unwrap();
    refuse_mixed_rebuild(&store, log, &store);
}

#[test]
fn foreign_apply_refuses_even_after_rebuild_and_poisons_shared_fence() {
    let (_server, store, first) = projected_run();
    let other = seed_projected(&store, OTHER);
    let apply = || store.apply_envelopes(OTHER, None, std::slice::from_ref(&other));
    let err = checked_fence(&store, RUN, || {
        assert_eq!(store.rebuild_from(&store)?, 2);
        assert_session_refusal(apply());
        assert!(is_pg_tx_aborted(&apply().unwrap_err()));
        Ok(first.clone())
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
}

#[test]
fn unified_log_metadata_refuses_poisoned_fence() {
    let (_server, store, first) = projected_run();
    let err = checked_fence(&store, RUN, || {
        store.poison_shared_fence(RUN);
        assert!(is_pg_tx_aborted(&store.run_origin_host(RUN).unwrap_err()));
        assert!(is_pg_tx_aborted(&store.run_claim_lease(RUN).unwrap_err()));
        assert!(is_pg_tx_aborted(&store.list_run_ids().unwrap_err()));
        Ok(first.clone())
    })
    .unwrap_err();
    assert!(is_pg_tx_aborted(&err));
}

#[test]
fn peer_store_refuses_its_threads_contended_route() {
    without_relocking(|| {
        let server = MockPgServer::start();
        let store = PgStore::connect(&server.config()).unwrap();
        let peer = PgStore::connect(&short_cfg(&server.url())).unwrap();
        let (first, wait) = seed_fenced_wait_pair(&store, RUN, "p", "r");
        assert_nested(checked_fence(&store, OTHER, || {
            append_stale(&peer, RUN, &first.event_hash, &wait)
        }));
        assert_eq!(store.head(RUN).unwrap(), (1, first.event_hash));
    });
}

#[test]
fn cooldown_writers_refuse_only_the_local_fences_route() {
    without_relocking(|| {
        let server = MockPgServer::start();
        let store = PgStore::connect(&short_cfg(&server.url())).unwrap();
        let peer = PgCoordinationStore::connect(&short_cfg(&server.url())).unwrap();
        let remote = MockPgServer::start();
        let independent = PgStore::connect(&remote.config()).unwrap();
        let (first, wait) = seed_fenced_wait_pair(&independent, RUN, "p", "r");
        append_stale(&independent, RUN, &first.event_hash, &wait).unwrap();
        session_fence(&store, OTHER, |_, _| {
            let batch = std::slice::from_ref(&wait);
            assert_nested(store.apply_cooldowns(RUN, batch));
            assert_nested(peer.sync_cooldowns_from(&independent));
            // Contention on the same key on a different server is a
            // legitimate wait. Release it once the waiter reaches PostgreSQL.
            let mut blocker = crate::PgClient::connect(&remote.config()).unwrap();
            blocker.query("BEGIN", &[]).unwrap();
            crate::locks::lock_route_xact(&mut blocker, "p", "r")?;
            thread::scope(|scope| {
                scope.spawn(|| {
                    remote.wait_for_advisory_waiter(route_advisory_key("p", "r"));
                    blocker.query("COMMIT", &[]).unwrap();
                });
                assert_eq!(independent.apply_cooldowns(RUN, batch).unwrap(), 0);
            });
            Ok(first.clone())
        })
        .unwrap();
        assert!(store
            .active_cooldowns("2026-12-10T00:00:02Z")
            .unwrap()
            .is_empty());
    });
}

#[test]
fn dead_session_cannot_lend_lock_loss_to_a_route_waiter() {
    let (server, store, _) = projected_run();
    let mut waiter = crate::PgClient::connect(&server.config()).unwrap();
    let key = route_advisory_key("p", "r");
    for poison in [true, false] {
        let err = checked_fence(&store, RUN, || {
            if poison {
                store.poison_shared_fence(RUN);
            } else {
                store.coordination.read(None, |tx| {
                    let failure = tx.query("INVALID", &[]).unwrap_err();
                    assert_eq!(failure.sqlstate(), Some("42601"));
                    Ok(())
                })?;
            }
            server.db.lock().unwrap().queries.clear();
            assert_nested(crate::fence::check_route_wait(&mut waiter, key));
            assert!(server.db.lock().unwrap().queries.is_empty());
            Err(StoreError::RunNotFound(RUN.into()))
        });
        assert!(matches!(err, Err(StoreError::RunNotFound(id)) if id == RUN));
    }
    let result = session_fence(&store, RUN, |log, _| {
        server.close_advisory_lock_session_for("run", RUN);
        assert!(matches!(log.head(RUN), Err(StoreError::LockLost)));
        assert_nested(crate::fence::check_route_wait(&mut waiter, key));
        Err(StoreError::LockLost)
    });
    assert!(matches!(result, Err(StoreError::LockLost)));
}

#[test]
fn split_log_reindex_keeps_only_the_fenced_run() {
    let (_events, coord, store) = separate_event_store();
    let first = seed_projected(&store, RUN);
    seed_projected(&store, OTHER);
    // A projection database may also contain event rows for another store.
    let local = PgEventLog::connect(&coord.config()).unwrap();
    seed_fenced_wait_pair(&local, OTHER, "p", "r");
    let journal = store.into_dyn_journal();
    journal
        .append_clear_fenced(RUN, ROUTES, NOW, &mut || {
            assert_eq!(journal.reindex()?, 2);
            Ok(first.clone())
        })
        .unwrap();
    let db = coord.db.lock().unwrap();
    assert_eq!(db.kept_runs[RUN].1, 1);
    assert!(!db.kept_runs.contains_key(OTHER));
}

#[test]
fn standalone_wait_refuses_its_threads_shared_epoch_lock() {
    let (server, store, first) = projected_run();
    let log = PgEventLog::connect(&short_cfg(&server.url())).unwrap();
    let (other, wait) = seed_fenced_wait_pair(&log, OTHER, "p", "r");
    let (third, different) = seed_fenced_wait_pair(&log, "other-route", "p", "s");
    checked_fence(&store, RUN, || {
        let second = append_stale(&store, RUN, &first.event_hash, &phase_after(&first))?;
        assert_nested(append_stale(&log, OTHER, &other.event_hash, &wait));
        append_stale(&log, "other-route", &third.event_hash, &different)?;
        Ok(second)
    })
    .unwrap();
    assert_eq!(log.head(OTHER).unwrap(), (1, other.event_hash));
}

#[test]
fn foreign_journal_append_cannot_outlive_its_fenced_projection() {
    let (_server, store, _) = projected_run();
    let first = seed_projected(&store, OTHER);
    let journal = Journal::new(&store, &store, &store).unwrap();
    assert_session_refusal(checked_fence(&store, RUN, || {
        journal.append_event(OTHER, phase_event("build", "2026-12-10T00:00:02Z"))
    }));
    assert_eq!(store.head(OTHER).unwrap(), (1, first.event_hash));
    assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 1);
}

fn apply_in_separate_tables(
    server: &MockPgServer,
    event: &brokkr_core::envelope::EventEnvelope,
) -> Result<(), StoreError> {
    for url in [
        format!("{}?search_path=elsewhere", server.url()),
        format!("postgres://brokkr:pw@127.0.0.1:{}/other", server.port),
    ] {
        let separate = PgProjectionStore::connect(&short_cfg(&url)).unwrap();
        separate.apply_envelopes(&event.run_id, None, std::slice::from_ref(event))?;
    }
    Ok(())
}

#[test]
fn rebuilt_tables_refuse_a_direct_session_apply() {
    let (server, store, first) = projected_run();
    checked_fence(&store, OTHER, || {
        assert_eq!(store.rebuild_from(&store)?, 1);
        Ok(first.clone())
    })
    .unwrap();
    let other = seed_projected(&store, OTHER);
    let lock = session_lock(&store, OTHER);
    let projection = lock
        .session_ports()
        .unwrap()
        .projections
        .as_deref()
        .unwrap();
    let apply = || projection.apply_envelopes(OTHER, None, std::slice::from_ref(&other));
    checked_fence(&store, RUN, || {
        apply()?;
        store.rebuild_from(&store)?;
        assert_nested(apply());
        apply_in_separate_tables(&server, &other)?;
        Ok(first.clone())
    })
    .unwrap();
}

#[test]
fn caught_foreign_session_apply_aborts_shared_append() {
    let (_server, store, first) = projected_run();
    let other = seed_projected(&store, OTHER);
    let result = session_fence(&store, RUN, |log, projection| {
        let second = append_stale(log, RUN, &first.event_hash, &phase_after(&first))?;
        assert_session_refusal(projection.apply_envelopes(
            OTHER,
            None,
            std::slice::from_ref(&other),
        ));
        Ok(second)
    });
    assert!(is_pg_tx_aborted(&result.unwrap_err()));
    assert_eq!(store.head(RUN).unwrap(), (1, first.event_hash));
}

#[test]
fn direct_rebuild_reads_its_lock_session_inside_an_independent_fence() {
    without_relocking(|| {
        let (_server, store, first) = projected_run();
        let (_remote, peer, _) = projected_run();
        let lock = session_lock(&peer, OTHER);
        let ports = lock.session_ports().unwrap();
        let projection = ports.projections.as_deref().unwrap();
        let log = ports.event_log.as_deref().unwrap();
        checked_fence(&store, RUN, || {
            store.rebuild_from(&store)?;
            let mut check = |_: &str| {
                assert!(lock.set_peer_guard(None));
                assert!(lock.liveness_probe().unwrap().is_held());
                assert_nested(log.create_run(OTHER, &sample_manifest(OTHER)));
                assert_nested(log.append_envelopes(OTHER, (0, ""), &[]));
                assert_nested(peer.rebuild_from(&peer));
                Ok(())
            };
            let checked = RebuildCheck::Callback(&mut check);
            assert_eq!(projection.rebuild_from_checked(log, checked)?, 1);
            Ok(first.clone())
        })
        .unwrap();
    });
}

#[test]
fn concurrent_probes_do_not_pin_the_session_check() {
    without_relocking(|| {
        let (server, store, _) = projected_run();
        let lock = session_lock(&store, RUN);
        let local = lock.liveness_probe().unwrap();
        let remote_held = || {
            let remote = lock.liveness_probe().unwrap();
            thread::spawn(move || remote.is_held()).join().unwrap()
        };
        let coord = lock
            .session_ports()
            .unwrap()
            .coordination
            .as_deref()
            .unwrap();
        let result =
            coord.append_clear_fenced(RUN, ROUTES, NOW, &mut |_, _| unreachable!(), &mut || {
                // The remote probe must finish while we own the client and
                // leave the shared PortLock check available to our local probe.
                assert!(remote_held());
                assert!(local.is_held());
                server.clear_session_lock_without_closing("run", RUN);
                assert!(!remote_held());
                assert!(!local.is_held());
                Err(StoreError::LockLost)
            });
        assert!(matches!(result, Err(StoreError::LockLost)), "{result:?}");
    });
}

#[test]
fn unwound_session_probes_fail_closed() {
    let (_server, store, _) = projected_run();
    let lock = session_lock(&store, RUN);
    let probe = lock.liveness_probe().unwrap();
    let coord = lock
        .session_ports()
        .unwrap()
        .coordination
        .as_deref()
        .unwrap();
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ =
            coord.append_clear_fenced(RUN, ROUTES, NOW, &mut |_, _| unreachable!(), &mut || {
                panic!("session unwound")
            });
    }))
    .unwrap_err();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"session unwound"));
    assert!(!probe.is_held());
}

fn refuse_peer_writes(peer: &PgStore, event: &brokkr_core::envelope::EventEnvelope) {
    let run = &event.run_id;
    assert_nested(peer.apply_envelopes(run, None, std::slice::from_ref(event)));
    assert_nested(peer.rebuild_from(peer));
    assert_nested(peer.keep_run(&folded_run(peer, run).unwrap()));
}

#[test]
fn fenced_apply_and_keep_exclude_peer_projection_writers() {
    let (server, store, first) = projected_run();
    let peer = PgStore::connect(&short_cfg(&server.url())).unwrap();
    let other = seed_projected(&store, OTHER);
    let kept = folded_run(&store, RUN).unwrap();
    for keep in [false, true] {
        checked_fence(&store, RUN, || {
            if keep {
                store.keep_run(&kept)?;
            } else {
                store.apply_envelopes(RUN, None, std::slice::from_ref(&first))?;
            }
            refuse_peer_writes(&peer, &other);
            Ok(first.clone())
        })
        .unwrap();
    }
}

#[test]
fn direct_rebuild_excludes_only_local_projection_writers() {
    let (server, store, first) = projected_run();
    let peer = PgStore::connect(&short_cfg(&server.url())).unwrap();
    let (_remote, independent, event) = projected_run();
    let mut check = |_: &str| {
        refuse_peer_writes(&peer, &first);
        apply_in_separate_tables(&server, &first)?;
        independent.apply_envelopes(RUN, None, std::slice::from_ref(&event))
    };
    assert_eq!(
        store
            .rebuild_from_checked(&store, RebuildCheck::Callback(&mut check))
            .unwrap(),
        1
    );
    peer.apply_envelopes(RUN, None, &[first]).unwrap();
}

#[test]
fn dedicated_log_reports_lag_for_a_foreign_fenced_projection() {
    let (_server, store, first) = projected_run();
    let lock = session_lock(&store, RUN);
    let log = lock.session_ports().unwrap().event_log.as_deref().unwrap();
    let journal = Journal::new(log, &store, &store).unwrap();
    let result = checked_fence(&store, OTHER, || {
        journal.append_event(RUN, phase_event("build", "2026-12-10T00:00:02Z"))
    });
    let head = store.head(RUN).unwrap();
    assert_eq!(head.0, 2);
    assert!(
        matches!(&result,
            Err(StoreError::ProjectionLag { run_id, committed_head: Some(tip), source })
            if run_id == RUN && **tip == head && matches!(**source,
                StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles))
        ),
        "{result:?}"
    );
    assert_eq!(
        store.list_projected_headers().unwrap()[0].1.head_hash,
        first.event_hash
    );
}

#[test]
fn base_fence_refuses_new_runs_before_the_event_commit() {
    let (server, store, first) = projected_run();
    let peer = PgStore::connect(&server.config()).unwrap();
    let journal = Journal::new(&peer, &peer, &peer).unwrap();
    let remote = MockPgServer::start();
    let independent = PgEventLog::connect(&remote.config()).unwrap();
    let manifest = sample_manifest(OTHER);
    let start = || journal.start_run(OTHER, &manifest, crate::origin_tests::run_started(OTHER));
    let result = checked_fence(&store, RUN, || {
        store.apply_envelopes(RUN, None, std::slice::from_ref(&first))?;
        independent.create_run(OTHER, &manifest)?;
        assert_nested(start());
        assert_nested(store.create_run(OTHER, &manifest));
        assert_nested(store.create_run_with_events(OTHER, &manifest, &[]));
        let lease = brokkr_store::ports::ClaimLease {
            entry: brokkr_store::EntryId(1),
            worker: "worker",
            generation: brokkr_store::Generation(1),
        };
        assert_nested(store.create_run_with_events_fenced(OTHER, &manifest, &[], lease));
        assert_nested(store.import_run_stream(OTHER, &manifest, &[]));
        Err(StoreError::RunNotFound(OTHER.into()))
    });
    assert!(matches!(result, Err(StoreError::RunNotFound(id)) if id == OTHER));
    assert_eq!(store.list_run_ids().unwrap(), [RUN]);
    assert_eq!(start().unwrap().seq, 1);
}

fn rebuild_after_scan(
    store: &PgStore,
    mut write: impl FnMut() -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    // The second check of run-b follows the stream read of run-a.
    let mut visits = 0;
    let mut check = |id: &str| {
        if id == RUN {
            visits += 1;
            if visits == 2 {
                write()?;
            }
        }
        Ok(())
    };
    assert_eq!(
        store.rebuild_from_checked(store, RebuildCheck::Callback(&mut check))?,
        2
    );
    assert_eq!(visits, 2);
    Ok(())
}

fn assert_unchanged_head(store: &PgStore, hash: String) {
    assert_eq!(store.head(OTHER).unwrap(), (1, hash.clone()));
    assert_eq!(store.list_projected_headers().unwrap()[0].1.head_hash, hash);
}

#[test]
fn direct_rebuild_refuses_peer_fenced_append_after_scan() {
    let (server, store, _) = projected_run();
    let first = seed_projected(&store, OTHER);
    let peer = PgStore::connect(&server.config()).unwrap();
    rebuild_after_scan(&store, || {
        checked_fence(&peer, OTHER, || {
            let second = phase_after(&first);
            assert_nested(append_stale(&peer, OTHER, &first.event_hash, &second));
            assert_nested(peer.apply_envelopes(OTHER, None, &[second]));
            Ok(first.clone())
        })?;
        Ok(())
    })
    .unwrap();
    assert_unchanged_head(&store, first.event_hash);
}

#[test]
fn fenced_rebuild_refuses_writes_after_scanning_a_run() {
    let (server, store, _) = projected_run();
    let first = seed_projected(&store, OTHER);
    let journal = Journal::new(&store, &store, &store).unwrap();
    checked_fence(&store, OTHER, || {
        rebuild_after_scan(&store, || {
            assert_nested(
                journal.append_event(OTHER, phase_event("build", "2026-12-10T00:00:02Z")),
            );
            assert_nested(store.apply_envelopes(OTHER, None, &[phase_after(&first)]));
            assert_nested(store.keep_run(&folded_run(&store, OTHER)?));
            assert_nested(store.rebuild_from(&store));
            Ok(())
        })?;
        Ok(first.clone())
    })
    .unwrap();
    assert_unchanged_head(&store, first.event_hash);
    assert_eq!(server.db.lock().unwrap().kept_runs[OTHER].1, 1);
}

#[test]
fn cooldown_sync_refuses_uncommitted_shared_waits() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let remote = MockPgServer::start();
    let coord = PgCoordinationStore::connect(&remote.config()).unwrap();
    let (first, wait) = seed_fenced_wait_pair(&store, RUN, "p", "r");
    let result = checked_fence(&store, RUN, || {
        append_stale(&store, RUN, &first.event_hash, &wait)?;
        assert_nested(coord.sync_cooldowns_from(&store));
        Err(StoreError::RunNotFound(RUN.into()))
    });
    assert!(matches!(result, Err(StoreError::RunNotFound(id)) if id == RUN));
    assert_eq!(store.head(RUN).unwrap(), (1, first.event_hash));
    assert!(remote.db.lock().unwrap().cooldowns.is_empty());
}
