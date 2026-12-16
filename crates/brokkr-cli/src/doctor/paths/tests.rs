//! `brokkr doctor`'s summary check (decision 0089 ruling 4): a run whose
//! summary row stands at its head and is not its fold's is a failure,
//! named with its first differing column, as is a run that does not load
//! wherever its row stands; a journal whose rows agree adds no line.

use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use serde_json::json;

use super::*;

/// A temporary directory under the canonical temporary root: macOS's
/// `/var` is a link to `/private/var`, and R5 keeps every tree under a
/// root that is not its own canonical path.
fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

pub(super) use crate::hands::tests::keyed_scratch as laid;

/// A journal of `runs`, each created and started, written and closed.
fn journal(dir: &Path, runs: &[&str]) -> PathBuf {
    let db = dir.join("forge.db");
    let mut store = Store::open(&db).unwrap();
    for run in runs {
        started(&mut store, run);
    }
    db
}

/// `run` created and started by `store`, which carries its fold.
fn started(store: &mut Store, run: &str) {
    store
        .create_run(run, "a feature", "self", &json!({}))
        .unwrap();
    let opened = json!({"feature": "a feature", "manifest": {}});
    store
        .append_next(run, EventType::RunStarted, opened, None, None)
        .unwrap();
}

fn edit(db: &Path, statements: &str) {
    rusqlite::Connection::open(db)
        .unwrap()
        .execute_batch(statements)
        .unwrap();
}

fn report() -> Report {
    Report {
        healthy: true,
        lines: Vec::new(),
    }
}

#[test]
fn a_journal_whose_rows_agree_with_their_folds_adds_no_line() {
    let dir = tempdir();
    let db = journal(dir.path(), &["r1", "r2"]);
    let mut report = report();
    report_database(&mut report, Ok(&db));
    assert!(report.healthy);
    assert_eq!(
        report.lines,
        [format!(
            "ok       database: {} opens (WAL, append-only triggers)",
            db.display()
        )]
    );
}

#[test]
fn a_row_at_its_head_that_is_not_its_fold_s_is_a_failure_named_by_its_column() {
    let dir = tempdir();
    let db = journal(dir.path(), &["edited", "gone", "corrupt"]);
    edit(
        &db,
        "UPDATE run_summary SET phase = 'review' WHERE run_id = 'edited';
         DELETE FROM run_summary WHERE run_id = 'gone';
         DROP TRIGGER events_append_only_update;
         UPDATE events SET envelope = replace(envelope, 'a feature', 'spoiled')
             WHERE run_id = 'corrupt';",
    );
    let mut report = report();
    report_database(&mut report, Ok(&db));
    assert!(!report.healthy);
    assert_eq!(
        report.lines[1..],
        [
            "MISSING  summary: run 'corrupt' does not load: chain: event 1: event_hash does not \
             match canonical content",
            "MISSING  summary: run 'edited': its summary row stands at its head, and its \
             phase is not its fold's",
            "MISSING  summary: run 'gone' has no summary row",
        ]
    );
}

/// The frozen broken-chain journal, planted in `db` as a writer from
/// before the summary leaves it: its run and events, nothing folded.
fn plant_broken_chain(db: &Path) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/journals/conclude-broken-chain-hand-built.ndjson");
    let conn = rusqlite::Connection::open(db).unwrap();
    brokkr_store::test_support::plant_run(&conn, "conclude-broken-chain-hand-built", "{}").unwrap();
    for line in std::fs::read_to_string(fixture).unwrap().lines() {
        let event = serde_json::from_str(line).unwrap();
        brokkr_store::test_support::plant_envelope(&conn, &event).unwrap();
    }
}

/// A run that does not load is a failure whether its row stands behind
/// its head, which no open's catch-up can fold, or at it, as a row folded
/// before the chain broke beneath it would stand (decision 0089 ruling 7:
/// the doctor's sweep reads every run whole).
#[test]
fn a_run_that_does_not_load_is_a_failure_behind_its_head_and_at_it() {
    let dir = tempdir();
    let db = journal(dir.path(), &["healthy"]);
    plant_broken_chain(&db);
    let unread = "MISSING  summary: run 'conclude-broken-chain-hand-built' does not load: \
                  chain: event 11: event_hash does not match canonical content";
    let to_its_head = "UPDATE run_summary SET folded_seq = head_seq, folded_hash = head_hash";
    for (place, statements) in [("behind its head", ""), ("at its head", to_its_head)] {
        edit(&db, statements);
        let mut report = report();
        report_database(&mut report, Ok(&db));
        assert!(!report.healthy, "{place}");
        assert_eq!(report.lines[1..], [unread], "{place}");
    }
}

#[test]
fn a_summary_the_journal_cannot_be_read_for_is_a_failure() {
    let dir = tempdir();
    let db = journal(dir.path(), &["r1"]);
    let store = Store::open(&db).unwrap();
    edit(&db, "DROP TABLE run_summary");
    let mut report = report();
    report_summaries(&mut report, &store);
    assert!(!report.healthy);
    assert_eq!(
        report.lines,
        ["MISSING  summary: not read: sqlite: no such table: run_summary"]
    );
}

/// An event index that is not what its run's events project to is a
/// failure, named by the first seq where they part and how (decision
/// 0089 ruling 4): an index row is the trigger's, so it never lags.
#[test]
fn an_event_index_that_is_not_its_events_is_a_failure_named_by_its_seq() {
    let dir = tempdir();
    let db = journal(dir.path(), &["edited", "gone", "stray", "timed"]);
    edit(
        &db,
        "UPDATE event_index SET member = 'm' WHERE run_id = 'edited' AND seq = 1;
         UPDATE event_index SET recorded_at = 'then' WHERE run_id = 'timed' AND seq = 1;
         DELETE FROM event_index WHERE run_id = 'gone';
         INSERT INTO event_index (run_id, seq) VALUES ('stray', 9), ('absent', 4);",
    );
    let mut report = report();
    report_database(&mut report, Ok(&db));
    assert!(!report.healthy);
    assert_eq!(
        report.lines[1..],
        [
            "MISSING  summary: run 'edited': the event index row of its event 1 is not the \
             event's in its member",
            "MISSING  summary: run 'gone': its event 1 has no event index row",
            "MISSING  summary: run 'stray': the event index holds a row at 9, where the run \
             holds no event",
            "MISSING  summary: run 'timed': the event index row of its event 1 is not the \
             event's in its recorded_at",
            "MISSING  summary: run 'absent': the event index holds a row at 4, where the run \
             holds no event",
        ]
    );
}

/// `run` created in `db`, started, and its effect requested: its seat
/// rows, the request's own.
fn requested(db: &Path, run: &str) {
    let mut store = Store::open(db).unwrap();
    started(&mut store, run);
    let phase = json!({"phase": "work"});
    store
        .append_next(run, EventType::PhaseEntered, phase, None, None)
        .unwrap();
    let requested = json!({"effect_id": "fx", "seat": "worker"});
    store
        .append_next(run, EventType::EffectRequested, requested, None, None)
        .unwrap();
}

/// `run`'s effect `effect` started and succeeded on `attempt`, so its tree
/// is one the sweep would remove rather than keep.
/// Append one event to `run`, opening the journal for it, and hand the
/// store back so a helper can append the next.
fn append(
    db: &Path,
    run: &str,
    event: EventType,
    payload: serde_json::Value,
    attempt: Option<&str>,
) -> Store {
    let mut store = Store::open(db).unwrap();
    store
        .append_next(run, event, payload, None, attempt.map(str::to_string))
        .unwrap();
    store
}

fn succeeded(db: &Path, run: &str, effect: &str, attempt: &str) {
    let began = json!({"effect_id": effect, "attempt_id": attempt});
    let mut store = append(db, run, EventType::EffectStarted, began, Some(attempt));
    let result = json!({"effect_id": effect, "result": {"result": "ok"}});
    store
        .append_next(
            run,
            EventType::EffectSucceeded,
            result,
            None,
            Some(attempt.to_string()),
        )
        .unwrap();
}

/// `run`'s effect `effect` ended indeterminate on `attempt`, and the run
/// stopped: the sweep keeps the attempt's tree and doctor names it.
fn indeterminate(db: &Path, run: &str, effect: &str, attempt: &str) {
    let began = json!({"effect_id": effect, "attempt_id": attempt});
    let mut store = append(db, run, EventType::EffectStarted, began, Some(attempt));
    let ended = json!({
        "effect_id": effect,
        "attempt_id": attempt,
        "reason": "the driver stopped answering",
    });
    store
        .append_next(
            run,
            EventType::EffectIndeterminate,
            ended,
            None,
            Some(attempt.to_string()),
        )
        .unwrap();
    store
        .append_next(run, EventType::RunStopped, json!({}), None, None)
        .unwrap();
}

/// A seat row that stands at its run's head and is not its fold's is a
/// failure, named by the run, the row's place and its first differing
/// column (decision 0089 ruling 4).
#[test]
fn a_seat_row_at_its_head_that_is_not_its_fold_s_is_a_failure_named_by_its_column() {
    let dir = tempdir();
    let db = journal(dir.path(), &[]);
    requested(&db, "seated");
    edit(&db, "UPDATE seat_summary SET seat = 'other'");
    let mut report = report();
    report_database(&mut report, Ok(&db));
    assert!(!report.healthy);
    assert_eq!(
        report.lines[1..],
        [
            "MISSING  summary: run 'seated': its seat rows stand at its head, and the seat of its \
          seat row 0 is not its fold's"
        ]
    );
}

/// Seat rows and a seat head of a run the journal does not hold are
/// failures, the rows named at their first place and the head as a head
/// (decision 0089 ruling 4): a sweep that walks the runs never reaches
/// them.
#[test]
fn seat_rows_and_heads_of_no_run_are_failures_named_as_strays() {
    let dir = tempdir();
    let db = journal(dir.path(), &[]);
    requested(&db, "seated");
    edit(
        &db,
        "INSERT INTO seat_summary (run_id, opened, request_seq, effect_id, digest)
             VALUES ('absent', 3, 1, 'fx', ''), ('absent', 5, 1, 'fx', '');
         INSERT INTO seat_head (run_id, folded_seq, folded_hash) VALUES ('hollow', 0, 'h');",
    );
    let mut report = report();
    report_database(&mut report, Ok(&db));
    assert!(!report.healthy);
    assert_eq!(
        report.lines[1..],
        [
            "MISSING  summary: run 'absent': the seat summary holds a row at 3, where its fold \
             holds none",
            "MISSING  summary: run 'hollow': the seat summary holds a seat head of it, where the \
             journal holds no such run",
        ]
    );
}

/// Seat rows behind their run's head, as a writer from before them
/// leaves them until the next writable open refolds them, are a lag, as
/// a summary row's is: no line, whatever they hold.
#[test]
fn seat_rows_behind_their_head_add_no_line() {
    let dir = tempdir();
    let db = journal(dir.path(), &[]);
    requested(&db, "lagging");
    let store = Store::open(&db).unwrap();
    edit(
        &db,
        "UPDATE seat_head SET folded_seq = 1; UPDATE seat_summary SET seat = 'other';",
    );
    let mut report = report();
    report_summaries(&mut report, &store);
    assert!(report.healthy);
    assert_eq!(report.lines, Vec::<String>::new());
}

/// Doctor reaches the unrecorded-tree child after its database line: a
/// directory under a recorded root that no seat row names is warned with
/// its size, the report stays healthy, and nothing is removed (decision
/// 0104 ruling 6).
#[test]
fn a_tree_no_row_names_is_warned_after_the_database_line_and_kept() {
    let dir = tempdir();
    let db = journal(dir.path(), &[]);
    requested(&db, "seated");
    succeeded(&db, "seated", "fx", "11111111-1111-4111-8111-111111111111");
    let root = laid(dir.path());
    let named = root.join("11111111-1111-4111-8111-111111111111");
    let orphan = root.join("orphan");
    std::fs::create_dir_all(&named).unwrap();
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("data"), b"x").unwrap();
    let bytes = brokkr_hands::tree::count_tree(&orphan)
        .unwrap()
        .unwrap()
        .bytes;
    let mut store = Store::open(&db).unwrap();
    store
        .record_seat_tree(
            "seated",
            "fx",
            "11111111-1111-4111-8111-111111111111",
            &root,
        )
        .unwrap();
    drop(store);

    let mut report = report();
    report_database(&mut report, Ok(&db));

    assert!(report.healthy, "an unrecorded tree is a warning");
    assert_eq!(
        report.lines,
        [
            format!(
                "ok       database: {} opens (WAL, append-only triggers)",
                db.display()
            ),
            format!(
                "warn     tree: {}: {bytes} bytes, named by no seat tree",
                orphan.display()
            ),
        ]
    );
    assert!(orphan.is_dir(), "doctor removes nothing");
}

/// Doctor names each tree the sweep would keep, with the sweep's own
/// reason and the bytes it holds, after its database line; it removes
/// nothing (decision 0104 ruling 7 as the operator's succeeded-only
/// ruling amends it).
#[test]
fn a_kept_attempt_tree_is_warned_with_its_reason_after_the_database_line() {
    let dir = tempdir();
    let db = journal(dir.path(), &[]);
    requested(&db, "kept");
    let attempt = "22222222-2222-4222-8222-222222222222";
    indeterminate(&db, "kept", "fx", attempt);
    let root = laid(dir.path());
    let tree = root.join(attempt);
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join("data"), b"x").unwrap();
    let bytes = brokkr_hands::tree::count_tree(&tree)
        .unwrap()
        .unwrap()
        .bytes;
    let mut store = Store::open(&db).unwrap();
    store
        .record_seat_tree("kept", "fx", attempt, &root)
        .unwrap();
    drop(store);

    let mut report = report();
    report_database(&mut report, Ok(&db));

    assert!(report.healthy, "a kept tree is a warning");
    assert_eq!(
        report.lines,
        [
            format!(
                "ok       database: {} opens (WAL, append-only triggers)",
                db.display()
            ),
            format!(
                "warn     tree: {}: {bytes} bytes, kept: its attempt ended indeterminate",
                tree.display()
            ),
        ]
    );
    assert!(tree.is_dir(), "doctor removes nothing");
}

use crate::store_target::http::ClientError;
use brokkr_hands::secret::{store_set, STORE_TOKEN_NAME};
use brokkr_runtime::places::{SecretsStore, SecretsStoreSource};
use brokkr_store_http::Endpoint;

#[test]
fn doctor_reports_http_target_and_sealed_token_without_its_value() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    let store = SecretsStore {
        path: path.clone(),
        source: SecretsStoreSource::Flag,
    };
    match http::token(&store) {
        Err(ClientError::MissingToken(at)) => assert_eq!(at, path),
        other => panic!("expected MissingToken, got {other:?}"),
    }

    let endpoint = Endpoint::parse("https://journal.example.net/").unwrap();
    let secrets = Ok(store);
    let mut report = Report {
        healthy: true,
        lines: Vec::new(),
    };
    report_store(&mut report, StoreProbe::Http(&endpoint), &secrets);
    assert!(!report.healthy);
    let token = "this-token-must-stay-out-of-doctor";
    assert_eq!(store_set(&path, STORE_TOKEN_NAME, token).unwrap(), None);

    let mut report = Report {
        healthy: true,
        lines: Vec::new(),
    };
    report_store(&mut report, StoreProbe::Http(&endpoint), &secrets);
    assert!(report.healthy);
    let text = format!("{:?}", report.lines);
    assert!(text.contains("https://journal.example.net"));
    assert!(text.contains(&format!("resolves from '{}'", path.display())));
    assert!(!text.contains(token));

    let missing = Err(brokkr_runtime::places::SecretsStoreError::HostUnplaced(
        Box::new(brokkr_runtime::admission::HostError::Unplaced),
    ));
    let reason = missing.as_ref().unwrap_err().to_string();
    let mut report = Report {
        healthy: true,
        lines: Vec::new(),
    };
    report_store(&mut report, StoreProbe::Http(&endpoint), &missing);
    assert!(!report.healthy);
    assert_eq!(
        report.lines[1],
        format!("MISSING  {STORE_TOKEN_NAME}: {reason}"),
        "operator sees why the token cannot be resolved"
    );
}
