use super::*;
use brokkr_store::ports::{folded_run, EventLog, FsEventLog};

#[test]
fn shared_store_tied_order_quarantines_only_run_damage() {
    let bad = StoreError::Unparsed {
        run_id: "bad".into(),
        seq: 1,
    };
    assert_eq!(tied_order(Err(bad)).unwrap(), None);
    assert!(matches!(
        tied_order(Err(StoreError::LockLost)),
        Err(StoreError::LockLost)
    ));
}

#[test]
fn shared_store_window_refolds_a_foreign_kept_identity() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let id = "wanted";
    let events = crate::store_target::read_tests::started_and_completed_events_at(id, id, "a", "b");
    log.import_run_stream(
        id,
        &brokkr_store_pg::test_support::sample_manifest(id),
        &events,
    )
    .unwrap();
    let row = folded_run(&log, id).unwrap().row;
    let port = PortReader(PortBackend::open_read_only(PortTarget::Fs(dir.path())).unwrap());
    let mut foreign = row.clone();
    foreign.run_id = "foreign".into();
    let mut stale = row.clone();
    stale.folded.0 -= 1;
    let mut wrong_hash = row.clone();
    wrong_hash.folded.1 = ZERO_HASH.into();
    let mut foreign_head = events[1].clone();
    foreign_head.run_id = "foreign".into();
    let mut wrong_seq = events[1].clone();
    wrong_seq.seq -= 1;
    let mut wrong_digest = events[1].clone();
    wrong_digest.event_hash = ZERO_HASH.into();
    for (invalid, head) in [
        (foreign, None),
        (stale, None),
        (wrong_hash, None),
        (row.clone(), Some(foreign_head)),
        (row.clone(), Some(wrong_seq)),
        (row.clone(), Some(wrong_digest)),
    ] {
        let listed = ListedRun {
            run_id: id.into(),
            kept: Some(KeptRow::Fleet(
                Box::new(invalid),
                log.head(id).unwrap(),
                head.map(Box::new),
            )),
        };
        assert_eq!(Batch::head_keys(vec![listed.clone()]), None);
        let mut batch = Batch::new(vec![listed]);
        let Candidate::Ready(facts) = batch.checked(&port, id, None).unwrap() else {
            panic!("expected a verified row")
        };
        assert_eq!(facts.row, row);
        assert_eq!(batch.budget, crate::fleet::AHEAD_ROWS - 1);
    }
    let mut batch = Batch::new(Vec::new());
    std::fs::remove_dir_all(dir.path().join("runs/wanted")).unwrap();
    assert!(matches!(
        batch.checked(&port, id, None).unwrap(),
        Candidate::Gone
    ));
}

#[test]
fn shared_store_latest_refolds_a_foreign_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let mut rows = Vec::new();
    for (id, stamp) in [("older", "a"), ("newer", "b")] {
        let events =
            crate::store_target::read_tests::started_and_completed_events_at(id, id, stamp, stamp);
        log.import_run_stream(
            id,
            &brokkr_store_pg::test_support::sample_manifest(id),
            &events,
        )
        .unwrap();
        let mut row = folded_run(&log, id).unwrap().row;
        if id == "older" {
            row.run_id = "foreign".into();
            row.created_at.cut = "z".into();
        }
        rows.push(ListedRun {
            run_id: id.into(),
            kept: Some(KeptRow::Row(Box::new(row))),
        });
    }
    let backend = PortBackend::open_read_only(PortTarget::Fs(dir.path())).unwrap();
    assert_eq!(
        resolve_latest_run(&backend, Some(rows)).unwrap().run_id,
        "newer"
    );
}

#[test]
fn shared_store_scan_restarts_past_a_window_of_damage() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    for n in 0..2 * crate::fleet::AHEAD_ROWS {
        let id = format!("bad-{n:03}");
        log.create_run(&id, &serde_json::json!({})).unwrap();
        std::fs::write(log.root().join(id).join("events.ndjson"), "bad\n").unwrap();
    }
    let port = PortReader(PortBackend::open_read_only(PortTarget::Fs(dir.path())).unwrap());
    let mut fleet = PortWindow::default();
    let poll = |fleet: &mut PortWindow| {
        fleet
            .read(&port, &Default::default(), "2026-01-02T00:00:00Z")
            .unwrap()
    };
    let first = poll(&mut fleet);
    assert_eq!(first.unread.behind, 0);
    assert_eq!(first.runs.count, crate::fleet::AHEAD_ROWS);
    for _ in 0..crate::fleet::AHEAD_ROWS {
        let frame = poll(&mut fleet);
        assert!(fleet.held.len() + fleet.deferred.len() <= LOOKAHEAD);
        assert_eq!(frame.unread.behind, 0);
        if fleet.scan.after.is_empty() {
            let ids: Vec<_> = frame
                .runs
                .runs
                .iter()
                .map(|row| row.run_id.as_str())
                .collect();
            let expected: Vec<_> = (100..200).rev().map(|n| format!("bad-{n:03}")).collect();
            assert_eq!(ids, expected);
            assert_eq!(frame.ahead.unwrap().run_id, "bad-150");
            assert_eq!(frame.runs.page.unwrap().next.unwrap().run_id, "bad-100");
            break;
        }
    }
    assert_eq!(fleet.scan.after, "");
    // Free one slot. At equal rank the earlier id otherwise loses
    // to every one of the retained damaged winners.
    std::fs::remove_dir_all(log.root().join("bad-199")).unwrap();
    log.create_run("a-new", &serde_json::json!({})).unwrap();
    poll(&mut fleet);
    assert!(fleet.held.contains_key("a-new"));
}

#[test]
fn shared_store_http_quarantines_an_unindexed_malformed_manifest() {
    use brokkr_store_http::{HttpStore, Scope, Server, ServerConfig, Token};
    use std::sync::atomic::{AtomicBool, Ordering};
    let pg = brokkr_store_pg::test_support::MockPgServer::start();
    let store = brokkr_store_pg::PgStore::connect(&pg.config()).unwrap();
    for id in ["bad", "healthy"] {
        let events =
            crate::store_target::read_tests::started_and_completed_events_at(id, id, "a", "b");
        store
            .import_run_stream(
                id,
                &brokkr_store_pg::test_support::sample_manifest(id),
                &events,
            )
            .unwrap();
    }
    pg.db.lock().unwrap().runs.get_mut("bad").unwrap().0 = "{".into();
    let token = || Token::new("reader".into()).unwrap();
    let config = ServerConfig::new(vec![(Scope::Read, token())]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let label = format!("http://{}", listener.local_addr().unwrap());
    let port = PortReader(PortBackend::Http {
        store: HttpStore::connect(&label, token()).unwrap(),
        label,
    });
    let stop = AtomicBool::new(false);
    let mut fleet = PortWindow::default();
    let frames = std::thread::scope(|scope| {
        let server = Server::new(store, config).unwrap();
        let stopped = &stop;
        scope.spawn(move || server.serve(&listener, stopped));
        let reads = (0..=crate::WATCH_TRANSIENT_FRAMES)
            .map(|_| fleet.read(&port, &Default::default(), "2026-01-02T00:00:00Z"))
            .collect::<Result<Vec<_>>>();
        stop.store(true, Ordering::SeqCst);
        reads
    })
    .unwrap();
    for frame in frames {
        assert_eq!(frame.runs.count, 2);
        let row = |id| frame.runs.runs.iter().find(|row| row.run_id == id).unwrap();
        assert_eq!(
            row("bad").quarantine,
            Some(brokkr_view::Quarantine::DoesNotLoad)
        );
        assert_eq!(row("healthy").seq, Some(2));
    }
}

#[test]
fn fleet_retries_both_moved_winners_without_losing_older_counts() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let now = "2026-02-01T00:00:00Z";
    let old = "2026-01-01T00:00:00Z";
    for n in 0..103 {
        let id = format!("run-{n:03}");
        let mut events =
            crate::store_target::read_tests::started_and_completed_events_at(&id, &id, old, old);
        if n == 98 {
            events.truncate(1);
        }
        log.import_run_stream(
            &id,
            &brokkr_store_pg::test_support::sample_manifest(&id),
            &events,
        )
        .unwrap();
    }
    let port = PortReader(PortBackend::open_read_only(PortTarget::Fs(dir.path())).unwrap());
    let mut fleet = PortWindow::default();
    let poll = |fleet: &mut PortWindow| fleet.read(&port, &Default::default(), now).unwrap();
    poll(&mut fleet);
    assert_eq!(fleet.held.len(), 100);
    // Model a prior retry in the lookahead slot and a moved head for
    // every held row. The leading key and retry consume two folds.
    fleet.scan.after = "run-100".into();
    fleet.deferred.insert("run-100".into());
    for entry in fleet.held.values_mut() {
        entry.facts.as_mut().ok().unwrap().row.folded.0 = 0;
    }
    let pending = poll(&mut fleet);
    assert_eq!(
        fleet.deferred,
        BTreeSet::from(["run-098".into(), "run-099".into()])
    );
    assert_eq!(fleet.held.len() + fleet.deferred.len(), LOOKAHEAD);
    assert_eq!(fleet.scan.older, 100);
    assert_eq!(pending.unread.older, 0);
    for _ in 0..3 {
        let frame = poll(&mut fleet);
        assert!(fleet.deferred.is_empty());
        assert_eq!(frame.runs.runs[0].run_id, "run-098");
        assert!(fleet.held["run-099"].older);
        assert_eq!(fleet.scan.completed, Some(102));
        assert_eq!(frame.unread.older, 3);
    }
}

#[test]
fn fleet_retains_and_renders_only_cut_stamps_after_a_fold() {
    use brokkr_core::summary::{Account, Listing, STAMP_BYTES};
    let stamp = "s".repeat(65_537);
    let events = crate::store_target::read_tests::started_and_completed_events_at(
        "run", "title", &stamp, &stamp,
    );
    let listing = Listing {
        feature: "title",
        created_at: &stamp,
    };
    let kept = brokkr_core::page::Kept::of_account(
        "run",
        &Account::whole("run", &events),
        listing,
        events.last(),
    );
    assert!(kept.row.created_at.whole.is_some());
    assert!(kept.row.last_recorded_at.as_ref().unwrap().whole.is_some());
    let facts = Facts::of(kept.row, None);
    assert_eq!(facts.row.created_at.whole, None);
    assert_eq!(facts.row.last_recorded_at.as_ref().unwrap().whole, None);
    let shown = summary_row(&facts.row, None, &facts.waits, &[]);
    assert_eq!(shown.created_at, &stamp[..STAMP_BYTES]);
    assert_eq!(
        shown.last_recorded_at.as_deref(),
        Some(&stamp[..STAMP_BYTES])
    );
}

#[test]
fn whole_row_wraps_non_quarantinable_catch_up_errors() {
    use brokkr_store_http::{HttpStore, Token};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let label = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let backend = PortBackend::Http {
        store: HttpStore::connect(&label, Token::new("reader".into()).unwrap()).unwrap(),
        label,
    };
    let err = backend.whole_row("missing", None, &[]).err().unwrap();
    assert!(
        matches!(err, PortReadError::Store(StoreError::Io(_))),
        "{err}"
    );
}
