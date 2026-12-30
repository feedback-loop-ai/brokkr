//! Where a PostgreSQL run is driven from (decision 0183): `origin_host`
//! beside the run's row, written only with the origin its creator states,
//! read back for `Journal::started_here`, and added by the version 7
//! migration.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::{
    ClaimCandidate, ClaimLease, ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Judgement,
    NewEvent, RunStarter,
};
use brokkr_store::{NewEntry, StoreError};
use serde_json::json;

use crate::test_support::{sample_manifest, sealed_env, MockPgServer};
use crate::{PgError, PgStore};

const TS: &str = "2026-12-26T10:00:00Z";
const ADD_ORIGIN_COLUMN: &str = "ALTER TABLE brokkr_runs ADD COLUMN IF NOT EXISTS origin_host TEXT";

pub(super) fn run_started(feature: &str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": feature, "manifest": sample_manifest(feature)}),
        causation_id: None,
        attempt_id: None,
        ts: TS,
    }
}

fn started(run_id: &str, feature: &str) -> EventEnvelope {
    sealed_env(
        run_id,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": feature, "manifest": sample_manifest(feature)}),
        TS,
    )
}

fn stored_origin(srv: &MockPgServer, run_id: &str) -> Option<String> {
    srv.db.lock().unwrap().run_origin_hosts.get(run_id).cloned()
}

#[test]
fn a_run_started_over_postgres_is_started_here_only_for_the_host_that_drives_it() {
    let srv = MockPgServer::start();
    let journal = PgStore::connect(&srv.config()).unwrap().into_dyn_journal();
    let manifest = sample_manifest("pg-origin");

    journal
        .start_run("pg-here", &manifest, run_started("pg-origin"))
        .unwrap();

    let recorded = journal
        .event_log()
        .run_origin_host("pg-here")
        .unwrap()
        .expect("the driving journal's origin is recorded");
    assert_eq!(stored_origin(&srv, "pg-here"), Some(recorded));
    assert!(journal.started_here("pg-here").unwrap());
    // A later engine process on this host, over its own connection, is the
    // same host: this is the resume that rejoins a seat's session.
    let later = PgStore::connect(&srv.config()).unwrap().into_dyn_journal();
    assert!(later.started_here("pg-here").unwrap());

    // The same row read from any other host is not that host's run.
    srv.db
        .lock()
        .unwrap()
        .run_origin_hosts
        .insert("pg-here".into(), "another-host".into());
    assert_eq!(
        later.event_log().run_origin_host("pg-here").unwrap(),
        Some("another-host".to_string())
    );
    assert!(!later.started_here("pg-here").unwrap());

    // A NULL origin equals no host.
    srv.db.lock().unwrap().run_origin_hosts.remove("pg-here");
    assert_eq!(later.event_log().run_origin_host("pg-here").unwrap(), None);
    assert!(!later.started_here("pg-here").unwrap());
}

#[test]
fn postgres_records_only_a_stated_origin_and_only_with_its_run() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let manifest = sample_manifest("pg-stated");

    // Exactly what the creator states, NUL included, and nothing of the
    // connection's own.
    let stated = "host\u{0}one";
    let starter = RunStarter {
        lease: None,
        origin: Some(stated),
    };
    store
        .create_run_from(
            "pg-stated",
            &manifest,
            &[started("pg-stated", "pg-stated")],
            starter,
        )
        .unwrap();
    assert_eq!(
        store.run_origin_host("pg-stated").unwrap(),
        Some(stated.to_string())
    );

    store
        .create_run_with_events("pg-plain", &manifest, &[started("pg-plain", "pg-stated")])
        .unwrap();
    let unplaced = RunStarter {
        lease: None,
        origin: None,
    };
    store
        .create_run_from(
            "pg-unplaced",
            &manifest,
            &[started("pg-unplaced", "pg-stated")],
            unplaced,
        )
        .unwrap();
    store.create_run("pg-empty", &manifest).unwrap();
    store
        .import_run_stream(
            "pg-imported",
            &manifest,
            &[started("pg-imported", "pg-stated")],
        )
        .unwrap();
    for run in ["pg-plain", "pg-unplaced", "pg-empty", "pg-imported"] {
        assert_eq!(store.run_origin_host(run).unwrap(), None, "{run}");
        assert_eq!(stored_origin(&srv, run), None, "{run}");
    }
    assert!(matches!(
        store.run_origin_host("pg-absent"),
        Err(StoreError::RunNotFound(run)) if run == "pg-absent"
    ));

    // The origin is written in the transaction that creates the run: a
    // creation that fails leaves neither.
    srv.db.lock().unwrap().force_insert_event_error = Some(("40001".into(), "retry".into()));
    let failed_starter = RunStarter {
        lease: None,
        origin: Some("host-two"),
    };
    store
        .create_run_from(
            "pg-failed",
            &manifest,
            &[started("pg-failed", "pg-stated")],
            failed_starter,
        )
        .unwrap_err();
    assert_eq!(stored_origin(&srv, "pg-failed"), None);
    assert!(matches!(
        store.run_origin_host("pg-failed"),
        Err(StoreError::RunNotFound(run)) if run == "pg-failed"
    ));
}

#[test]
fn a_fenced_postgres_start_records_the_lease_and_the_origin() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let entry = NewEntry {
        payload: "{}",
        priority: 1,
        waits: &[],
    };
    let id = store.enqueue(&entry, TS).unwrap();
    let generation = store.dispatch_hold(42).unwrap();
    let worker = (0..128)
        .map(|_| uuid::Uuid::new_v4().simple().to_string())
        .collect::<String>();
    let ask = ClaimRequest {
        worker: &worker,
        generation,
        now: TS,
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    assert!(matches!(
        store.claim_next(&ask, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    let journal = store.into_dyn_journal();
    let lease = ClaimLease {
        entry: id,
        worker: &worker,
        generation,
    };

    let manifest = sample_manifest("pg-fenced");
    journal
        .start_run_fenced("pg-fenced", &manifest, run_started("pg-fenced"), lease)
        .unwrap();

    let token = brokkr_store::ports::lease_text(&worker, generation);
    assert_eq!(
        journal.event_log().run_claim_lease("pg-fenced").unwrap(),
        Some(token.clone())
    );
    assert_eq!(
        journal.event_log().find_run_by_claim_lease(&token).unwrap(),
        ["pg-fenced"]
    );
    assert!(stored_origin(&srv, "pg-fenced").is_some());
    assert!(journal.started_here("pg-fenced").unwrap());
    drop(journal);
    let index = ("public".into(), "brokkr_runs_claim_lease_idx".into());
    srv.db.lock().unwrap().index_defs.insert(index.clone(),
        "CREATE INDEX brokkr_runs_claim_lease_idx ON public.brokkr_runs (claim_lease) WHERE claim_lease IS NOT NULL".into());
    let reopened = PgStore::connect(&srv.config()).unwrap();
    assert_eq!(
        reopened.find_run_by_claim_lease(&token).unwrap(),
        ["pg-fenced"]
    );
    let db = srv.db.lock().unwrap();
    assert!(db.index_defs[&index].contains("md5(claim_lease)"));
}

#[test]
fn a_version_6_store_gains_the_origin_column_and_its_runs_stay_unplaced() {
    let srv = MockPgServer::start();
    let manifest = sample_manifest("pg-v6");
    PgStore::connect(&srv.config())
        .unwrap()
        .create_run_with_events("pg-old", &manifest, &[started("pg-old", "pg-v6")])
        .unwrap();
    {
        let mut db = srv.db.lock().unwrap();
        for component in ["event_log", "projection", "coordination"] {
            db.schema_meta.insert(component.into(), 6);
        }
        db.omit_columns
            .insert(("brokkr_runs".into(), "origin_host".into()));
        db.queries.clear();
    }

    // A read-only open never migrates, so it refuses the older store.
    let refused = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert!(
        matches!(refused, PgError::IncompatibleSchema(_)),
        "{refused:?}"
    );
    assert_eq!(
        srv.db.lock().unwrap().schema_meta.get("event_log"),
        Some(&6)
    );

    let store = PgStore::connect(&srv.config()).unwrap();
    {
        let db = srv.db.lock().unwrap();
        for component in ["event_log", "projection", "coordination"] {
            assert_eq!(db.schema_meta.get(component), Some(&7), "{component}");
        }
        assert!(db.omit_columns.is_empty());
        let added = db.queries.iter().filter(|sql| *sql == ADD_ORIGIN_COLUMN);
        assert_eq!(added.count(), 1, "only the event log gains the column");
    }
    assert_eq!(crate::schema::CURRENT_SCHEMA_VERSION, 7);

    // A run that predates the column was started nowhere this store knows.
    assert_eq!(store.run_origin_host("pg-old").unwrap(), None);
    assert!(!store.into_dyn_journal().started_here("pg-old").unwrap());
    PgStore::connect_read_only(&srv.config()).unwrap();
}
