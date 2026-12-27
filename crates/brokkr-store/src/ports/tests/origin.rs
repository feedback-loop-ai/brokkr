//! Where a run is driven from, across the storage ports (decision 0183):
//! the origin a driving journal states is recorded beside the chain, a
//! port names none of its own, and `started_here` is one comparison on
//! every backend.

use brokkr_core::envelope::EventType;
use tempfile::tempdir;

use super::slice2b::open_split_dyn;
use super::{sample_manifest, started_event, started_payload};
use crate::origin::local_host;
use crate::ports::{
    ClaimCandidate, ClaimLease, ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Journal,
    Judgement, NewEvent, OwnedSqlitePorts, RunStarter, SqliteCoordinationStore, SqlitePorts,
};
use crate::{NewEntry, Store, StoreError};

const TS: &str = "2026-12-26T10:00:00Z";

fn run_started(feature: &str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::RunStarted,
        payload: started_payload(feature),
        causation_id: None,
        attempt_id: None,
        ts: TS,
    }
}

#[test]
fn a_journal_records_its_own_origin_and_a_port_records_only_the_one_it_is_told() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("origin.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let journal = Journal::new(&ports, &ports, &ports).unwrap();
    let manifest = sample_manifest("origin");
    let here = local_host().expect("this machine can place itself");

    // The journal drives the run, so the run is placed where the journal is.
    journal
        .start_run("driven", &manifest, run_started("origin"))
        .unwrap();
    assert_eq!(ports.run_origin_host("driven").unwrap(), Some(here.clone()));
    assert!(journal.started_here("driven").unwrap());
    assert!(store.started_here("driven").unwrap());
    // An installation that cannot place itself is offered nothing.
    assert!(!journal.started_under("driven", None).unwrap());

    // A run another host drives through this port is that host's, not ours.
    let elsewhere = started_event("elsewhere", "origin", TS);
    let starter = RunStarter {
        lease: None,
        origin: Some("far-away"),
    };
    ports
        .create_run_from("elsewhere", &manifest, &[elsewhere], starter)
        .unwrap();
    assert_eq!(
        ports.run_origin_host("elsewhere").unwrap(),
        Some("far-away".to_string())
    );
    assert!(!journal.started_here("elsewhere").unwrap());
    assert!(!store.started_here("elsewhere").unwrap());
    assert!(journal
        .started_under("elsewhere", Some("far-away".to_string()))
        .unwrap());

    // A creation that states no origin records none: the port's holder is
    // never taken for the place the run is driven from.
    let plain = started_event("plain", "origin", TS);
    ports
        .create_run_with_events("plain", &manifest, &[plain])
        .unwrap();
    let unplaced = started_event("unplaced", "origin", TS);
    let unplaced_starter = RunStarter {
        lease: None,
        origin: None,
    };
    ports
        .create_run_from("unplaced", &manifest, &[unplaced], unplaced_starter)
        .unwrap();
    ports.create_run("empty", &manifest).unwrap();
    let imported = started_event("imported", "origin", TS);
    ports
        .import_run_stream("imported", &manifest, &[imported])
        .unwrap();
    for run in ["plain", "unplaced", "empty", "imported"] {
        assert_eq!(ports.run_origin_host(run).unwrap(), None, "{run}");
        assert!(!journal.started_here(run).unwrap(), "{run}");
        assert!(!journal.started_under(run, None).unwrap(), "{run}");
        assert!(!store.started_here(run).unwrap(), "{run}");
    }

    assert!(matches!(
        ports.run_origin_host("absent"),
        Err(StoreError::RunNotFound(run)) if run == "absent"
    ));
    assert!(matches!(
        journal.started_here("absent"),
        Err(StoreError::RunNotFound(run)) if run == "absent"
    ));
}

#[test]
fn a_fenced_start_records_the_lease_and_the_origin_in_one_run_row() {
    let dir = tempdir().unwrap();
    let owned = OwnedSqlitePorts::new(Store::open(&dir.path().join("fenced.db")).unwrap());
    let queue = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let journal = Journal::new(&owned, &owned, &queue).unwrap();
    let entry = NewEntry {
        payload: "{}",
        priority: 1,
        waits: &[],
    };
    let id = queue.enqueue(&entry, TS).unwrap();
    let generation = queue.dispatch_hold(42).unwrap();
    let ask = ClaimRequest {
        worker: "w-1",
        generation,
        now: TS,
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    assert!(matches!(
        queue.claim_next(&ask, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    let lease = ClaimLease {
        entry: id,
        worker: "w-1",
        generation,
    };

    let manifest = sample_manifest("fenced");
    journal
        .start_run_fenced("fenced", &manifest, run_started("fenced"), lease)
        .unwrap();

    assert_eq!(
        owned.run_claim_lease("fenced").unwrap(),
        Some(crate::ports::lease_text("w-1", generation))
    );
    assert_eq!(owned.run_origin_host("fenced").unwrap(), local_host());
    assert!(journal.started_here("fenced").unwrap());
    assert!(owned.store().started_here("fenced").unwrap());
}

#[test]
fn a_backend_that_keeps_no_origin_creates_the_run_and_answers_none() {
    let dir = tempdir().unwrap();
    let journal = open_split_dyn(dir.path());
    let manifest = sample_manifest("kept-nowhere");

    journal
        .start_run("fs-run", &manifest, run_started("kept-nowhere"))
        .unwrap();

    assert_eq!(journal.head("fs-run").unwrap().0, 1);
    assert_eq!(journal.event_log().run_origin_host("fs-run").unwrap(), None);
    assert!(!journal.started_here("fs-run").unwrap());
}
