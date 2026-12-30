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
fn stale_json_at_current_index_columns_is_refolded() {
    let (srv, store) = two_running();
    let stale = folded_run(&store, "run-a").unwrap();
    complete(&store, "run-a");
    catch_up_runs(&store, &store, &|| false).unwrap();
    {
        let mut db = srv.db.lock().unwrap();
        let indexed = db.kept_runs.get_mut("run-a").unwrap();
        indexed.3 = serde_json::to_string(&stale.row).unwrap();
        indexed.4 = serde_json::to_string(&stale).unwrap();
    }
    let fleet = KeptAsk::FleetOf(RUNS.map(String::from).into());
    for ask in [KeptAsk::Whole, KeptAsk::Rows, fleet] {
        assert_eq!(standing(&store, &ask), both(false, true));
    }
    assert_eq!(catch_up_runs(&store, &store, &|| false).unwrap(), 1);
    assert_eq!(standing(&store, &KeptAsk::Whole), both(true, true));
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

#[test]
fn fleet_bounds_stamps_even_for_older_kept_rows() {
    let (srv, store) = two_running();
    let id = RUNS[0];
    let stamp = "s".repeat(crate::kept_runs::FLEET_ROW_BYTES + 1);
    let mut kept = folded_run(&store, id).unwrap();
    let at = brokkr_core::summary::Bounded::within(&stamp, brokkr_core::summary::STAMP_BYTES);
    kept.row.created_at = at.clone();
    kept.row.last_recorded_at = Some(at.clone());
    store.keep_run(&kept).unwrap();
    let ask = KeptAsk::FleetOf(vec![id.into()]);
    let rows = store.kept_runs(&ask).unwrap().unwrap();
    let Some(KeptRow::Fleet(row, _, _)) = &rows[0].kept else {
        panic!("missing compact row")
    };
    for shown in [&row.created_at, row.last_recorded_at.as_ref().unwrap()] {
        assert_eq!(shown.cut, at.cut);
        assert!(shown.whole.is_none());
    }
    let mut db = srv.db.lock().unwrap();
    let entry = db.kept_runs.get_mut(id).unwrap();
    assert!(!entry.3.contains(&stamp));
    assert!(entry.4.contains(&stamp));
    // Legacy writers copied the unbounded values into both columns.
    entry.3 = serde_json::to_string(&kept.row).unwrap();
    drop(db);
    assert_eq!(standing(&store, &ask), vec![(id.into(), false)]);
}

#[test]
fn fleet_projects_waits_from_large_starts_without_the_feature() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let waits = json!([{"provider":"claude","route":"anthropic","words":"busy",
        "seconds":18000,"until":"2026-01-02T05:00:00Z","rounds":1}]);
    for (id, waiting) in [
        ("plain", false),
        ("waiting", true),
        ("nul", true),
        ("nul-plain", false),
        ("nul-other", false),
        ("oversize", true),
    ] {
        let feature = format!(
            "title\n{}{}",
            "x".repeat(65_537),
            if id.starts_with("nul") { "\0" } else { "" }
        );
        let manifest = sample_manifest(&feature);
        let mut payload =
            json!({"feature":feature,"manifest":manifest,"initial_phase":"implement"});
        if waiting {
            payload["waits"] = waits.clone();
        }
        if id == "nul" {
            payload["refused"] = json!({"note":feature});
        }
        if id == "nul-other" {
            payload["other"] = "waits".into();
        }
        if id == "oversize" {
            payload["waits"][0]["words"] = feature.clone().into();
        }
        let mut start = sealed_env(
            id,
            1,
            ZERO_HASH,
            EventType::RunStarted,
            payload,
            "2026-01-02T00:00:00Z",
        );
        start.correlation_id = feature.clone();
        start.causation_id = Some(feature.clone());
        start.attempt_id = Some(feature);
        let start = start.sealed();
        let expected = brokkr_core::provider_waits(&start);
        store.import_run_stream(id, &manifest, &[start]).unwrap();
        store.keep_run(&folded_run(&store, id).unwrap()).unwrap();
        let rows = store
            .kept_runs(&KeptAsk::FleetOf(vec![id.into()]))
            .unwrap()
            .unwrap();
        if id == "oversize" {
            assert!(rows[0].kept.is_none(), "unreadable waits require a fold");
            continue;
        }
        let Some(KeptRow::Fleet(row, indexed, head)) = &rows[0].kept else {
            panic!("missing fleet summary for {id}")
        };
        assert_eq!(row.feature_line, "title");
        assert_eq!(row.folded, *indexed);
        assert_eq!(head.is_some(), waiting);
        if let Some(head) = head {
            assert_eq!(head.run_id, id);
            assert_eq!((head.seq, &head.event_hash), (indexed.0, &indexed.1));
            assert_eq!(
                brokkr_core::provider_waits(head).unwrap(),
                expected.unwrap()
            );
            assert_eq!(head.payload.get("refused").is_some(), id == "nul");
            assert!(head.payload.get("feature").is_none());
            assert!(serde_json::to_vec(head).unwrap().len() <= crate::kept_runs::FLEET_WAIT_BYTES);
        }
    }
    let db = srv.db.lock().unwrap();
    let sql = db
        .queries
        .iter()
        .find(|q| q.starts_with("SELECT r.run_id, k.row_json"))
        .unwrap();
    assert!(!sql.contains("pg_input_is_valid"));
    assert!(sql.contains("::json AS event"));
    assert!(sql.contains("h.envelope->'payload'->'waits' IS NOT NULL"));
    assert!(sql.contains(r#""waits":' || (event->'payload'->'waits')::text"#));
    assert!(sql.contains("ELSE '' END AS projection"));
    assert!(sql.contains("octet_length(body) > 16384"));
    assert!(sql.contains("event->'payload'->'refused' IS NOT NULL"));
    assert!(!sql.contains("left(h.envelope_json"));
}

#[test]
fn fleet_isolates_damaged_wait_heads_for_a_verified_fold() {
    let (srv, store) = two_running();
    catch_up_runs(&store, &store, &|| false).unwrap();
    let ask = KeptAsk::FleetOf(RUNS.map(String::from).into());
    let key = (RUNS[0].to_owned(), 1);
    // Keep an index that names waits beside canonical text that cannot
    // support that answer, even when the envelope itself still reads.
    let mut db = srv.db.lock().unwrap();
    db.events_jsonb
        .insert(key.clone(), Some(r#"{"payload":{"waits":null}}"#.into()));
    let missing_wait = db.events[&key].4.clone();
    drop(db);
    let heads = KeptAsk::HeadsOf(RUNS.map(String::from).into());
    for damage in ["{", r#"{"payload":{}}"#, &missing_wait] {
        srv.db.lock().unwrap().events.get_mut(&key).unwrap().4 = damage.into();
        assert_eq!(standing(&store, &ask), both(false, true));
        assert_eq!(standing(&store, &heads), both(true, true));
    }
}

#[test]
fn kept_page_bounds_every_name_reason_refusal_and_citation() {
    use brokkr_core::ending::{Citation, Closing, Ended, Ending};
    use brokkr_core::summary::{
        Bounded, Hired, Refused, Ruled, CITATION_BYTES, NAME_BYTES, PARK_REASON_BYTES,
        REFUSAL_BYTES,
    };
    let (srv, store) = two_running();
    let id = RUNS[0];
    let mut kept = folded_run(&store, id).unwrap();
    let wide = "界".repeat(24_000);
    let name = || Bounded::within(&wide, NAME_BYTES);
    kept.row.phase = Some(name());
    kept.row.park_reason = Some(Bounded::within(&wide, PARK_REASON_BYTES));
    kept.row.hired = Some(Hired {
        seat: name(),
        failed_attempts: 1,
    });
    kept.row.refused = Some(Refused {
        seq: 1,
        words: Bounded::within(&wide, REFUSAL_BYTES),
    });
    let cut = brokkr_core::summary::cut(&wide, CITATION_BYTES);
    let run = |text: &str, named: bool| Citation::Run {
        realm: named.then(|| text.into()),
        run_id: text.into(),
    };
    for (ending, cited, expected, named) in [
        (Ending::Superseded, run(&wide, true), run(cut, true), true),
        (
            Ending::Superseded,
            run(&wide, false),
            run(cut, false),
            false,
        ),
        (
            Ending::DeliveredElsewhere,
            Citation::Ref(wide.clone()),
            Citation::Ref(cut.into()),
            true,
        ),
    ] {
        kept.row.ruled = Some(Ruled {
            rule_id: named.then(name),
            from: name(),
            routes: true,
        });
        kept.row.closing = Some(Closing {
            ended: Ended {
                ending,
                cited: Some(cited),
            },
            stood_over: false,
        });
        store.keep_run(&kept).unwrap();
        let db = srv.db.lock().unwrap();
        let stored = &db.kept_runs[id];
        assert!(stored.3.len() <= crate::kept_runs::FLEET_ROW_BYTES);
        assert_eq!(stored.4, serde_json::to_string(&kept).unwrap());
        drop(db);
        let rows = store.kept_runs(&KeptAsk::Rows).unwrap().unwrap();
        let Some(KeptRow::Row(row)) = rows.into_iter().find(|r| r.run_id == id).unwrap().kept
        else {
            panic!("missing page row")
        };
        let ruled = row.ruled.unwrap();
        assert_eq!(
            ruled.rule_id,
            named.then(|| Bounded {
                cut: name().cut,
                whole: None
            })
        );
        for field in [
            row.phase.unwrap(),
            row.park_reason.unwrap(),
            ruled.from,
            row.hired.unwrap().seat,
            row.refused.unwrap().words,
        ] {
            assert_eq!(field.whole, None);
        }
        assert_eq!(row.closing.unwrap().ended.cited, Some(expected));
    }
}
