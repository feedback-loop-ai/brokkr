//! A locked writer over HTTP backed by the local PG mock or live PostgreSQL.

use brokkr_store::ports::{CoordinationStore, EventLog, PortLockOutcome};
use brokkr_store_http::{HttpStore, Token};
use brokkr_store_pg::PgStore;
use rustix::process::Signal;

use super::{ok_script, PortWs, RunningServer, ADMIN, READER};
use super::{parse_stdout, provision, serve_mock_pg, serve_pg_url, success};

#[test]
fn pg_http_held_run_fences_append_and_reconciles_pending_cooldowns() {
    let (_mock, cfg, _owner, mut server) = serve_mock_pg();
    check_served_fence(&cfg, &mut server);
}

#[test]
#[ignore = "requires live PostgreSQL via BROKKR_TEST_PG_URL in a test-owned schema"]
fn live_pg_http_held_run_fences_append_and_reconciles_pending_cooldowns() {
    let (_schema, cfg) = crate::pg_store_e2e::live_test_schema("http");
    let (_owner, mut server) = serve_pg_url(&cfg.hint_url(), cfg.password.as_deref());
    check_served_fence(&cfg, &mut server);
}

/// Exercise the HTTP lock session and the PG route fence in the same write.
/// A separate database connection observes what actually committed.
fn check_served_fence(cfg: &brokkr_store_pg::PgConfig, server: &mut RunningServer) {
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::{NewEvent, OffsetDateTime, ProjectionStore};
    use brokkr_store::{QueueRefusal, StoreError};

    let remote =
        HttpStore::connect(&server.url("http"), Token::new(ADMIN.to_owned()).unwrap()).unwrap();
    let observer = PgStore::connect(cfg).unwrap();
    let id = "served-fence";
    let PortLockOutcome::Acquired(run) = remote.try_lock_run(id).unwrap() else {
        panic!("run lock was not granted")
    };
    assert!(matches!(
        observer.try_lock_run(id).unwrap(),
        PortLockOutcome::Contended
    ));
    let manifest =
        serde_json::json!({"engine": "0.19.0", "bundle_name": "demo", "feature": "held"});
    let first = NewEvent {
        event_type: EventType::RunStarted,
        payload: serde_json::json!({"feature": "held", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:00Z",
    }
    .seal(id, 1, "ev-start".into(), brokkr_core::canonical::ZERO_HASH);
    remote
        .create_run_with_events(id, &manifest, std::slice::from_ref(&first))
        .unwrap();
    let wait = NewEvent {
        event_type: EventType::EffectFailed,
        payload: serde_json::json!({
            "effect_id": "eff-1", "error": "rate limited",
            "waits": [{"provider": "openai", "route": "responses", "until": "2027-01-16T00:00:00Z",
                       "words": "later", "seconds": 30, "rounds": 1, "retry_after_seconds": 30}]
        }),
        causation_id: Some(&first.event_id),
        attempt_id: Some("att-1"),
        ts: "2026-12-10T00:00:01Z",
    }
    .seal(id, 2, "ev-wait".into(), &first.event_hash);
    let at = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let routes = [("openai", "responses")];
    let write = || {
        remote.append_clear_fenced(
            id,
            &routes,
            at,
            &mut |_, _| unreachable!("server loads pending runs"),
            &mut || {
                remote.append_envelopes(id, (1, &first.event_hash), std::slice::from_ref(&wait))?;
                Ok(wait.clone())
            },
        )
    };
    assert_eq!(write().unwrap().seq, 2);
    assert_eq!(observer.head(id).unwrap(), (2, wait.event_hash.clone()));
    // A co-located append already recorded the wait. Replaying a marker
    // must not insert the same cooldown twice.
    assert_eq!(
        observer
            .active_cooldowns("2026-12-10T00:00:02Z")
            .unwrap()
            .len(),
        1
    );
    remote.mark_cooldown_pending(id, 2).unwrap();
    assert_eq!(
        remote
            .sync_pending_cooldowns_for(Some(&[id.to_owned()]), &mut |_, _| unreachable!())
            .unwrap(),
        0
    );
    assert!(observer.pending_cooldown_runs().unwrap().is_empty());
    assert!(matches!(
        write(),
        Err(StoreError::Queue(QueueRefusal::StartHeld(_)))
    ));
    let persisted = observer.read_stream(id, 1).unwrap();
    assert_eq!(persisted.len(), 2);
    assert_eq!(persisted[0].event_hash, first.event_hash);
    assert_eq!(persisted[1].event_hash, wait.event_hash);
    assert_eq!(remote.rebuild_from(&remote).unwrap(), 2);
    assert_eq!(observer.list_runs().unwrap()[0].0, id);
    drop(run);
    server.signal(Signal::TERM);
    server.joined();
    assert!(matches!(
        observer.try_lock_run(id).unwrap(),
        PortLockOutcome::Acquired(_)
    ));
}

#[test]
fn a_served_pg_journal_keeps_its_runs_rows_and_a_reader_lists_them() {
    use brokkr_store::ports::{KeptAsk, ProjectionStore};

    let (_mock, cfg, _owner, mut server) = serve_mock_pg();
    let observer = PgStore::connect(&cfg).unwrap();
    let manifest = serde_json::json!({
        "engine": "0.19.0", "bundle_name": "demo", "feature": "listed"
    });
    let started = brokkr_store::ports::NewEvent {
        event_type: brokkr_core::envelope::EventType::RunStarted,
        payload: serde_json::json!({ "feature": "listed", "manifest": manifest }),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:00Z",
    }
    .seal("run-1", 1, "ev-1".into(), brokkr_core::canonical::ZERO_HASH);
    observer
        .create_run_with_events("run-1", &manifest, &[started])
        .unwrap();

    let ws = PortWs::new(ok_script());
    provision(&ws, READER);
    let url = server.url("http");
    let listed = ws.cli(&["runs", "list", "--store", &url, "--json"]);
    success(&listed);
    let listed = parse_stdout(&listed);
    assert_eq!(listed["runs"][0]["run_id"], "run-1", "{listed}");
    assert_eq!(listed["runs"][0]["feature"], "listed", "{listed}");
    let rows = observer.kept_runs(&KeptAsk::Rows).unwrap().unwrap();
    assert!(rows[0].kept.is_some(), "the server kept the row it folded");
    server.signal(Signal::TERM);
    server.joined();
}
