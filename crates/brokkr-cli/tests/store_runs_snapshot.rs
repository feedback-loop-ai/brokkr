//! Change the journal at an exact read boundary of the real runs command.
use std::process::Output;
use std::sync::{Arc, Mutex};

use brokkr_core::{canonical::ZERO_HASH, envelope::EventType, stamp::parse_millis};
use brokkr_store::ports::{catch_up_runs, EventLog};
use brokkr_store_pg::{
    test_support::{sample_manifest, sealed_env, MockDb, MockPgServer},
    PgStore,
};
use serde_json::{json, Value};

use crate::store_ports_cli::with_pg_reader;

const START: &str = "2026-11-28T10:00:00Z";
const LATER: &str = "2026-11-28T10:02:00Z";
const STREAM: &str =
    "SELECT seq, event_hash, envelope_json FROM brokkr_events WHERE run_id = $1 ORDER BY seq ASC";
const UNPAGED: &[&str] = &["runs", "list", "--json", "--hide-settled"];
const PAGE: &[&str] = &["runs", "list", "--json", "--hide-settled", "--limit", "2"];
type Reader<'a> = dyn Fn(&[&str]) -> Output + 'a;

fn direct(server: &MockPgServer) -> impl Fn(&[&str]) -> Output + '_ {
    |args| {
        crate::built::brokkr(args)
            .args(["--store", &server.url()])
            .output()
            .unwrap()
    }
}

fn list(read: &Reader<'_>, args: &[&str]) -> Value {
    let output = read(args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let page: Value = serde_json::from_slice(&output.stdout).unwrap();
    println!("{args:?} {page}");
    page
}

fn start(server: &MockPgServer, ids: &[&str]) -> Arc<PgStore> {
    let writer = Arc::new(PgStore::connect(&server.config()).unwrap());
    for id in ids {
        let manifest = sample_manifest(id);
        let first = sealed_env(
            id,
            1,
            ZERO_HASH,
            EventType::RunStarted,
            json!({
                "feature": id, "bundle_name": "fast", "bundle_digest": "sha256:0000",
                "initial_phase": "implement", "manifest": manifest
            }),
            START,
        );
        writer.import_run_stream(id, &manifest, &[first]).unwrap();
    }
    writer
}

fn advance(writer: &PgStore, id: &str, change: (EventType, Value)) {
    let (seq, hash) = writer.head(id).unwrap();
    let event = sealed_env(id, seq + 1, &hash, change.0, change.1, LATER);
    writer.append_envelopes(id, (seq, &hash), &[event]).unwrap();
}

fn complete(writer: &PgStore, id: &str) {
    advance(
        writer,
        id,
        (EventType::RunCompleted, json!({"final_phase":"done"})),
    );
}

fn keep(writer: &PgStore) {
    catch_up_runs(writer, writer, &|| false).unwrap();
}

// Learn the exact SQL on a steady read. Running rows are expanded once,
// between reading their summaries and filtering the page.
fn detail(server: &MockPgServer) -> String {
    server
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .find(|sql| {
            sql.starts_with("SELECT r.run_id, k.kept_json") && sql.contains("WHERE r.run_id IN")
        })
        .unwrap()
        .clone()
}

fn on_expansion(server: &MockPgServer, change: impl Fn() + Send + Sync + 'static) {
    let query = detail(server);
    server.db.lock().unwrap().on_query_unlocked = Some((query, Arc::new(change)));
}

fn on_second(server: &MockPgServer, query: String, change: impl Fn() + Send + Sync + 'static) {
    let db = server.db.clone();
    let change = Arc::new(change);
    server.db.lock().unwrap().on_query_unlocked = Some((
        query.clone(),
        Arc::new(move || {
            db.lock().unwrap().on_query_unlocked = Some((query.clone(), change.clone()));
        }),
    ));
}

fn completion(server: &MockPgServer, read: &Reader<'_>) {
    let writer = start(server, &["run-live"]);
    keep(&writer);
    let args = ["runs", "list", "--limit", "1", "--hide-settled", "--json"];
    let before = list(read, &args);
    assert_eq!(before["runs"][0]["status"], "running");
    assert_eq!(before["runs"][0]["seq"], 1);
    on_expansion(server, move || {
        complete(&writer, "run-live");
        keep(&writer);
    });
    let during = list(read, &args);
    let after = list(read, &args);
    assert_eq!(after["count"], 0);
    assert!(during == before || during == after, "mixed page: {during}");
}

#[test]
fn hide_settled_never_returns_a_completed_run() {
    let server = MockPgServer::start();
    completion(&server, &direct(&server));
}

#[test]
fn http_completion_while_listing() {
    with_pg_reader(completion);
}

fn assert_ids(page: &Value, ids: &[&str]) {
    assert_eq!(page["count"], ids.len());
    let rows = page["runs"].as_array().unwrap();
    assert!(rows.iter().all(|row| row["status"] == "running"));
    assert_eq!(
        rows.iter()
            .map(|row| row["run_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ids
    );
}

fn enter_review(writer: &PgStore) {
    advance(
        writer,
        "b",
        (EventType::PhaseEntered, json!({"phase":"review"})),
    );
}

fn reorder(server: &MockPgServer, read: &Reader<'_>) {
    let writer = start(server, &["a", "b", "c"]);
    keep(&writer);
    let before = list(read, PAGE);
    assert_ids(&before, &["c", "b"]);
    on_expansion(server, move || {
        enter_review(&writer);
        keep(&writer);
    });
    let during = list(read, PAGE);
    assert_eq!(during, list(read, PAGE));
    assert_ids(&during, &["b", "c"]);
    assert_eq!(during["runs"][0]["last_recorded_at"], LATER);
    let cursor = during["next"].as_str().unwrap();
    assert_eq!(
        cursor,
        format!("needs-you:{}:c", parse_millis(START).unwrap())
    );
    let next = list(read, &[PAGE, &["--after", cursor]].concat());
    assert_ids(&next, &["a"]);
    assert_eq!(next["next"], Value::Null);

    // Remove a selected run entirely while the next page-one read is in flight.
    let db = server.db.clone();
    on_expansion(server, move || {
        db.lock().unwrap().runs.remove("b").unwrap();
    });
    let refilled = list(read, PAGE);
    assert_ids(&refilled, &["c", "a"]);
    assert_eq!(refilled["next"], Value::Null);
}

#[test]
fn tied_rows_move_and_disappear_during_paging() {
    let server = MockPgServer::start();
    reorder(&server, &direct(&server));
}

#[test]
fn http_latest_preserves_list_order_with_and_without_kept_rows() {
    both_readers(|server, read| {
        let ids = ["z-first", "a-last"];
        let writer = start(server, &ids);
        let dir = tempfile::tempdir().unwrap();
        let mut local = brokkr_store::Store::open(&dir.path().join("local.db")).unwrap();
        for id in ids {
            let events = writer.read_stream(id, 1).unwrap();
            let text = brokkr_store::ports::export_canonical_ndjson(&events).unwrap();
            local
                .import_run(&text, &Default::default(), std::path::Path::new(id))
                .unwrap();
        }
        let expected = local.latest_run().unwrap().unwrap().0;
        assert_eq!(expected, "a-last");
        keep(&writer);
        let latest = || {
            list(read, &["runs", "inspect", "--json", "--run", "latest"])["summary"]["run_id"]
                .clone()
        };
        assert_eq!(latest(), expected);
        omit_kept_table(server);
        assert_eq!(latest(), expected);
    });
}

#[test]
fn http_ties_cursor_and_refill() {
    with_pg_reader(reorder);
}

fn both_readers(check: impl Fn(&MockPgServer, &Reader<'_>)) {
    let server = MockPgServer::start();
    check(&server, &direct(&server));
    with_pg_reader(|server, read| check(server, read));
}

fn complete_between_streams(
    server: &MockPgServer,
    writer: Arc<PgStore>,
    read: &Reader<'_>,
    args: &[&str],
) {
    // Between the reads of a and b, finish a first, then b. A listing
    // containing a without b never existed in the journal.
    on_second(server, STREAM.into(), move || {
        complete(&writer, "a");
        complete(&writer, "b");
    });
    let during = list(read, args);
    assert_ids(&during, &["c"]);
    assert_eq!(during, list(read, args));
}

fn omit_kept_table(server: &MockPgServer) {
    server
        .db
        .lock()
        .unwrap()
        .omit_tables
        .insert("brokkr_kept_runs".into());
}

fn list_advancing_run(server: &MockPgServer, read: &Reader<'_>, args: &[&str]) {
    // Every stream read sees a new head, even on a retry. The row needs
    // no second stream to establish where it stood in this listing.
    fn advance_on_read(db: &Arc<Mutex<MockDb>>, writer: &Arc<PgStore>) {
        let writer = Arc::downgrade(writer);
        let next = Arc::downgrade(db);
        db.lock().unwrap().on_query_unlocked = Some((
            STREAM.into(),
            Arc::new(move || {
                let writer = writer.upgrade().unwrap();
                let checkpoint = (EventType::EffectCheckpointed, json!({"effect_id":"work"}));
                advance(&writer, "b", checkpoint);
                advance_on_read(&next.upgrade().unwrap(), &writer);
            }),
        ));
    }
    let writer = start(server, &["b"]);
    enter_review(&writer);
    let request = json!({"effect_id":"work", "seat":"reviewer"});
    let attempt = json!({"effect_id":"work", "attempt_id":"first"});
    advance(&writer, "b", (EventType::EffectRequested, request));
    advance(&writer, "b", (EventType::EffectStarted, attempt));
    advance_on_read(&server.db, &writer);
    let page = list(read, args);
    assert_ids(&page, &["b"]);
    assert_eq!(page["runs"][0]["seq"], 5);
    assert_eq!(writer.head("b").unwrap().0, 5, "one stream read");
}

#[test]
fn unpaged_fallback_lists_a_continuously_advancing_run() {
    both_readers(|server, read| {
        omit_kept_table(server);
        list_advancing_run(server, read, UNPAGED);
    });
}

#[test]
fn paged_missing_projection_reads_an_advancing_run_once() {
    both_readers(|server, read| list_advancing_run(server, read, PAGE));
}

#[test]
fn unpaged_single_stream_rechecks_membership() {
    both_readers(|server, read| {
        let writer = start(server, &["a", "b"]);
        let db = server.db.clone();
        let a = db.lock().unwrap().runs.remove("a").unwrap();
        // Make a visible before b finishes. An empty listing never existed.
        server.db.lock().unwrap().on_query_unlocked = Some((
            STREAM.into(),
            Arc::new(move || {
                db.lock().unwrap().runs.insert("a".into(), a.clone());
                complete(&writer, "b");
            }),
        ));
        assert_ids(&list(read, UNPAGED), &["a"]);
    });
}

#[test]
fn unpaged_missing_rows_cannot_mix_heads() {
    both_readers(|server, read| {
        let writer = start(server, &["a", "b", "c"]);
        complete_between_streams(server, writer, read, UNPAGED);
    });
}

#[test]
fn missing_rows_and_legacy_log_reads_cannot_mix_heads() {
    for legacy in [false, true] {
        let server = MockPgServer::start();
        let writer = start(&server, &["a", "b", "c"]);
        if legacy {
            omit_kept_table(&server);
        }
        let read = direct(&server);
        assert_ids(&list(&read, PAGE), &["c", "b"]);
        complete_between_streams(&server, writer, &read, PAGE);
    }
}

#[test]
fn same_sequence_with_a_different_hash_refills_the_filtered_page() {
    let server = MockPgServer::start();
    let writer = start(&server, &["a", "b", "c"]);
    advance(
        &writer,
        "b",
        (EventType::RunParked, json!({"reason":"review"})),
    );
    keep(&writer);
    let read = direct(&server);
    let before = list(&read, PAGE);
    assert_eq!(before["runs"][0]["run_id"], "b");
    assert_eq!(before["runs"][0]["status"], "awaiting_operator");
    assert_eq!(before["runs"][1]["run_id"], "c");
    // Expand the running rows first, then hydrate only the parked row.
    let db = server.db.clone();
    on_second(&server, detail(&server), move || {
        // Simulate a replacement history in the mock. The projection still
        // names the old seq 2, forcing hydration from the replacement log.
        db.lock().unwrap().events.remove(&("b".into(), 2)).unwrap();
        complete(&writer, "b");
    });
    let during = list(&read, PAGE);
    assert_ids(&during, &["c", "a"]);
    assert_eq!(during, list(&read, PAGE));
}

fn vanish(server: &MockPgServer, read: &Reader<'_>, args: &[&str]) {
    let _writer = start(server, &["a", "b", "c"]);
    omit_kept_table(server);
    let mut db = server.db.lock().unwrap();
    db.on_query = Some((
        "SELECT manifest_json FROM brokkr_runs WHERE run_id = $1".into(),
        Arc::new(|db| {
            db.runs.remove("a").unwrap();
        }),
    ));
    drop(db);
    let page = list(read, args);
    assert_ids(&page, &["c", "b"]);
    assert_eq!(page["next"], Value::Null);
}

#[test]
fn fallback_reselects_when_a_stream_vanishes() {
    both_readers(|server, read| vanish(server, read, PAGE));
}

#[test]
fn unpaged_fallback_reselects_when_a_stream_vanishes() {
    both_readers(|server, read| vanish(server, read, UNPAGED));
}

#[test]
fn repeated_removal_during_running_expansion_refuses_the_page() {
    fn remove_next(db: &mut MockDb, query: String) {
        db.on_query = Some((
            query.clone(),
            Arc::new(move |db| {
                db.runs.pop_first().unwrap();
                remove_next(db, query.clone());
            }),
        ));
    }
    let server = MockPgServer::start();
    keep(&start(&server, &["a", "b", "c", "d"]));
    let read = direct(&server);
    assert_ids(&list(&read, PAGE), &["d", "c"]);
    let query = detail(&server);
    remove_next(&mut server.db.lock().unwrap(), query);
    let result = read(PAGE);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert_eq!(server.db.lock().unwrap().runs.len(), 1);
    assert_eq!(
        String::from_utf8(result.stderr).unwrap().trim(),
        "error: runs list: the journal changed during all 3 attempts to read a page"
    );
}
