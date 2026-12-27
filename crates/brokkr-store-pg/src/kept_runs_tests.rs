//! The kept page rows over the mock server: a row stands only at its run's
//! head, a pass over the rows folds only what is behind, and a database
//! without the table lists none.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_core::fold::Status;
use brokkr_store::ports::{catch_up_runs, folded_run, EventLog, KeptAsk, KeptRow, ProjectionStore};
use serde_json::json;

use crate::test_support::{sample_manifest, sealed_env, MockPgServer};
use crate::PgStore;

const RUNS: [&str; 2] = ["run-a", "run-b"];

/// A server holding [`RUNS`], each started and not ended.
fn two_running() -> (MockPgServer, PgStore) {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    for run_id in RUNS {
        let manifest = sample_manifest(run_id);
        let started = sealed_env(
            run_id,
            1,
            ZERO_HASH,
            EventType::RunStarted,
            json!({ "feature": run_id, "initial_phase": "implement", "manifest": manifest }),
            "2026-11-28T10:00:00Z",
        );
        store
            .import_run_stream(run_id, &manifest, &[started])
            .unwrap();
    }
    (srv, store)
}

/// End `run_id`, which only started.
fn complete(store: &PgStore, run_id: &str) {
    let (seq, hash) = store.head(run_id).unwrap();
    let ended = sealed_env(
        run_id,
        seq + 1,
        &hash,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        "2026-11-28T10:05:00Z",
    );
    store
        .append_envelopes(run_id, (seq, &hash), &[ended])
        .unwrap();
}

/// Each run `ask` lists, and whether a row stands at its head.
fn standing(store: &PgStore, ask: &KeptAsk) -> Vec<(String, bool)> {
    let listed = store.kept_runs(ask).unwrap().unwrap();
    let mut runs: Vec<_> = listed
        .into_iter()
        .map(|run| (run.run_id, run.kept.is_some()))
        .collect();
    runs.sort();
    runs
}

fn both(a: bool, b: bool) -> Vec<(String, bool)> {
    vec![("run-a".into(), a), ("run-b".into(), b)]
}

#[test]
fn a_row_stands_only_at_its_runs_head_and_a_pass_folds_only_those_behind() {
    let (_srv, store) = two_running();
    let pass = || catch_up_runs(&store, &store, &|| false).unwrap();
    assert_eq!(standing(&store, &KeptAsk::Rows), both(false, false));
    assert_eq!(pass(), 2);
    assert_eq!(standing(&store, &KeptAsk::Rows), both(true, true));
    assert_eq!(pass(), 0, "nothing moved");

    complete(&store, "run-a");
    for ask in [KeptAsk::Rows, KeptAsk::Whole] {
        assert_eq!(standing(&store, &ask), both(false, true));
    }
    assert_eq!(pass(), 1);
    let named = KeptAsk::WholeOf(vec!["run-a".into()]);
    let listed = store.kept_runs(&named).unwrap().unwrap();
    let [run] = listed.as_slice() else {
        panic!("one run was named: {listed:?}");
    };
    let Some(KeptRow::Whole(kept)) = &run.kept else {
        panic!("a whole row was asked for: {run:?}");
    };
    assert_eq!(kept.row.status, Some(Status::Completed));
    assert_eq!(kept.row.folded, store.head("run-a").unwrap());
    assert_eq!(kept.whole.feature, "run-a");
    assert!(kept.head.is_none(), "only a running run waits at its head");
}

#[test]
fn a_row_folded_at_an_earlier_head_never_replaces_a_later_one() {
    let (_srv, store) = two_running();
    let earlier = folded_run(&store, "run-a").unwrap();
    assert!(earlier.head.is_some(), "a running run keeps its head");
    complete(&store, "run-a");
    store
        .keep_run(&folded_run(&store, "run-a").unwrap())
        .unwrap();
    store.keep_run(&earlier).unwrap();
    assert_eq!(standing(&store, &KeptAsk::Rows), both(true, false));
}

#[test]
fn a_row_of_another_format_or_that_does_not_read_is_not_kept() {
    let (srv, store) = two_running();
    catch_up_runs(&store, &store, &|| false).unwrap();
    {
        let mut db = srv.db.lock().unwrap();
        db.kept_runs.get_mut("run-a").unwrap().0 += 1;
        let unread = db.kept_runs.get_mut("run-b").unwrap();
        (unread.3, unread.4) = ("{}".into(), "{}".into());
    }
    for ask in [KeptAsk::Rows, KeptAsk::Whole] {
        assert_eq!(standing(&store, &ask), both(false, false));
    }
    // A pass writes both again: a row of another format never holds its place.
    assert_eq!(catch_up_runs(&store, &store, &|| false).unwrap(), 2);
    assert_eq!(standing(&store, &KeptAsk::Rows), both(true, true));
}

#[test]
fn a_database_without_the_table_lists_no_rows_and_a_reader_creates_none() {
    let (srv, store) = two_running();
    let table = crate::schema::KEPT_RUNS.to_string();
    srv.db.lock().unwrap().omit_tables.insert(table.clone());
    assert!(store.kept_runs(&KeptAsk::Rows).unwrap().is_none());
    assert_eq!(catch_up_runs(&store, &store, &|| false).unwrap(), 0);
    let reader = PgStore::connect_read_only(&srv.config()).unwrap();
    assert!(reader.kept_runs(&KeptAsk::Whole).unwrap().is_none());
    assert!(srv.db.lock().unwrap().omit_tables.contains(&table));

    // Nor does one whose log is another database's.
    let log = "brokkr_events".to_string();
    srv.db.lock().unwrap().omit_tables = [log].into_iter().collect();
    assert!(store.kept_runs(&KeptAsk::Rows).unwrap().is_none());
}

#[test]
fn a_pass_skips_a_run_that_does_not_read_and_stops_when_asked() {
    let (srv, store) = two_running();
    assert_eq!(catch_up_runs(&store, &store, &|| true).unwrap(), 0);
    let mut db = srv.db.lock().unwrap();
    db.events.get_mut(&("run-a".into(), 1)).unwrap().4 = "{}".into();
    drop(db);
    assert_eq!(catch_up_runs(&store, &store, &|| false).unwrap(), 1);
    assert_eq!(standing(&store, &KeptAsk::Rows), both(false, true));
}
