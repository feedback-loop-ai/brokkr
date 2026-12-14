use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use brokkr_core::envelope::EventType;
use brokkr_store::ports::{CoordinationStore, EventLog, OffsetDateTime};
use brokkr_store::StoreError;
use serde_json::json;

use crate::test_support::{route_advisory_key, sample_manifest, sealed_env, MockPgServer};
use crate::{PgConfig, PgCoordinationStore, PgStore};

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
    assert!(matches!(err_b, StoreError::Io(_)), "{err_b:?}");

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

    let store = PgStore::connect(&short_timeout_config(&srv.url())).unwrap();
    let coord = PgCoordinationStore::connect(&short_timeout_config(&alias_url)).unwrap();
    let (started, wait) = seed_fenced_wait_pair(&store, "run-alias", "openai", "responses");

    srv.db.lock().unwrap().advisory_xact_locks.clear();
    coord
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
    assert!(coord
        .active_cooldowns("2026-12-10T00:00:02Z")
        .unwrap()
        .iter()
        .any(|c| c.provider == "openai" && c.route == "responses"));
    let (coord_conn, event_conn, locks) = srv.fence_lock_connections();
    assert_eq!(coord_conn, event_conn);
    let key = route_advisory_key("openai", "responses");
    assert!(locks.iter().all(|&(c, k)| c == coord_conn && k == key));
}

#[test]
fn pg_direct_store_fenced_append_does_not_deadlock_with_concurrent_unfenced_wait() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let store = Arc::new(PgStore::connect(&short_timeout_config(&srv.url())).unwrap());
    let (started_f, wait_f) = seed_fenced_wait_pair(&*store, "run-fenced", "openai", "responses");
    let (started_u, wait_u) = seed_fenced_wait_pair(&*store, "run-unfenced", "openai", "responses");
    let key = route_advisory_key("openai", "responses");

    let entered_callback = Arc::new(Barrier::new(2));
    let store_bg = Arc::clone(&store);
    let barrier_bg = Arc::clone(&entered_callback);
    let wait_u_bg = wait_u.clone();
    let started_u_hash = started_u.event_hash.clone();
    let unfenced = thread::spawn(move || {
        barrier_bg.wait();
        store_bg.append_envelopes(
            "run-unfenced",
            (started_u.seq, &started_u_hash),
            std::slice::from_ref(&wait_u_bg),
        )
    });

    store
        .append_clear_fenced(
            "run-fenced",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                entered_callback.wait();
                // Wait until the unfenced thread holds `store.event_log` mutex
                // and is blocked on our route advisory lock.
                srv.wait_for_advisory_waiter(key);
                store
                    .append_envelopes(
                        "run-fenced",
                        (started_f.seq, &started_f.event_hash),
                        std::slice::from_ref(&wait_f),
                    )
                    .map(|()| wait_f.clone())
            },
        )
        .unwrap();

    unfenced.join().unwrap().unwrap();
    assert_eq!(
        store.head("run-fenced").unwrap(),
        (wait_f.seq, wait_f.event_hash)
    );
    assert_eq!(
        store.head("run-unfenced").unwrap(),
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
fn pg_fenced_append_refuses_same_database_across_different_schemas() {
    use crate::PgError;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg_s1 = short_timeout_config(&format!("{}?search_path=s1", srv.url()));
    let cfg_s2 = short_timeout_config(&format!("{}?search_path=s2", srv.url()));
    let coord_s1 = PgCoordinationStore::connect(&cfg_s1).unwrap();
    let store_s2 = PgStore::connect(&cfg_s2).unwrap();
    let (started, wait) = seed_fenced_wait_pair(&store_s2, "run-schema", "openai", "responses");

    let err = coord_s1
        .append_clear_fenced(
            "run-schema",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store_s2
                    .append_envelopes(
                        "run-schema",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&wait),
                    )
                    .map(|()| wait.clone())
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &err,
            StoreError::Io(io)
                if io
                    .get_ref()
                    .and_then(|s| s.downcast_ref::<PgError>())
                    .is_some_and(|pg| matches!(pg, PgError::IncompatibleSchema(_)))
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "io: incompatible postgres schema: fenced append cannot share database 16384 across schemas 's1' and 's2'"
    );
    assert_eq!(
        store_s2.head("run-schema").unwrap(),
        (started.seq, started.event_hash)
    );

    // Same cluster system_identifier but different database_oid is a distinct
    // database: no conflict, and both databases take their own route lock.
    let srv_other_db = MockPgServer::start();
    srv_other_db.db.lock().unwrap().system_identifier =
        srv.db.lock().unwrap().system_identifier.clone();
    srv_other_db.db.lock().unwrap().database_oid = 16385;
    let store_other = PgStore::connect(&srv_other_db.config()).unwrap();
    let (started_o, wait_o) =
        seed_fenced_wait_pair(&store_other, "run-other-oid", "openai", "responses");
    srv_other_db.db.lock().unwrap().advisory_xact_locks.clear();
    coord_s1
        .append_clear_fenced(
            "run-other-oid",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store_other
                    .append_envelopes(
                        "run-other-oid",
                        (started_o.seq, &started_o.event_hash),
                        std::slice::from_ref(&wait_o),
                    )
                    .map(|()| wait_o.clone())
            },
        )
        .unwrap();
    assert_eq!(
        store_other.head("run-other-oid").unwrap(),
        (wait_o.seq, wait_o.event_hash)
    );
    assert_eq!(srv_other_db.db.lock().unwrap().advisory_xact_locks.len(), 1);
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
    let plain3 = sealed_env(
        "run-nw",
        3,
        &plain.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "done"}),
        "2026-12-10T00:00:02Z",
    );
    raw_coord
        .append_clear_fenced(
            "run-nw",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                raw_log
                    .append_envelopes(
                        "run-nw",
                        (plain.seq, &plain.event_hash),
                        std::slice::from_ref(&plain3),
                    )
                    .map(|()| plain3.clone())
            },
        )
        .unwrap();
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
    assert!(matches!(err, StoreError::Io(_)), "{err:?}");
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
    use crate::fence::{parse_db_identity, SELECT_DB_IDENTITY_SQL};
    use crate::{PgError, PgEventLog, PgRow};

    let empty = parse_db_identity(&[]).err().unwrap();
    assert!(matches!(empty, PgError::Protocol(_)));
    let null_sys = parse_db_identity(&[PgRow {
        columns: vec![None, Some("16384".into()), Some("public".into())],
    }])
    .err()
    .unwrap();
    assert!(matches!(null_sys, PgError::Protocol(_)));
    let null_oid = parse_db_identity(&[PgRow {
        columns: vec![Some("sys".into()), None, Some("public".into())],
    }])
    .err()
    .unwrap();
    assert!(matches!(null_oid, PgError::Protocol(_)));
    let null_schema = parse_db_identity(&[PgRow {
        columns: vec![Some("sys".into()), Some("16384".into()), None],
    }])
    .err()
    .unwrap();
    assert!(matches!(null_schema, PgError::Protocol(_)));
    let ok = parse_db_identity(&[PgRow {
        columns: vec![
            Some("sys-1".into()),
            Some("16384".into()),
            Some("public".into()),
        ],
    }])
    .unwrap();
    assert_eq!(ok.system_identifier, "sys-1");
    assert_eq!(ok.database_oid, "16384");
    assert_eq!(ok.schema, "public");

    // Failing SELECT_DB_IDENTITY_SQL refuses connect_initialized and read_db_identity.
    let srv = MockPgServer::start();
    srv.db.lock().unwrap().on_query = Some((
        SELECT_DB_IDENTITY_SQL.into(),
        Arc::new(|db| {
            db.search_path = crate::test_support::MockSearchPath::Schemas(Vec::new());
        }),
    ));
    let err = PgEventLog::connect(&srv.config()).err().unwrap();
    assert!(matches!(err, PgError::Protocol(_)), "{err:?}");

    let mut raw = crate::PgClient::connect(&srv.config()).unwrap();
    srv.db.lock().unwrap().force_next_error =
        Some(("57P01".into(), "identity probe failed".into()));
    let err_q = crate::fence::read_db_identity(&mut raw).err().unwrap();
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
        crate::coordination::apply_derived_tx(&mut closed, "run-cd-err", &derived).unwrap_err();
    assert!(matches!(err_closed, StoreError::Io(_)), "{err_closed:?}");
}
