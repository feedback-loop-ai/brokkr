//! `brokkr queue add`, `list` and `cooldowns` over a decoupled storage
//! backend (decision 0130 ruling 4): `fs:<dir>` and `postgres://…`
//! (`MockPgServer`) route through [`CoordinationStore`], `sqlite:<path>`
//! and no target keep the journal, and no refusal echoes a password.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{CoordinationStore, NewEvent, SqliteCoordinationStore};
use brokkr_store::{EntryId, EntryState, QueueEntry, QueueRefusal, Store, StoreError, WaitOn};
use brokkr_store_pg::test_support::MockPgServer;
use clap::Parser;
use serde_json::{json, Value};

use super::port::Coordination;
use super::tests::{library, own_host};
use super::*;
use crate::store_target::read::PortReadError;
use crate::store_target::StoreTargetError;
use crate::tests::env_guard::EnvGuard;
use crate::{Cli, Cmd};

/// The test's own machine, with no storage target in its environment.
fn store_host() -> (EnvGuard, tempfile::TempDir) {
    let (mut env, config) = own_host();
    env.remove("BROKKR_STORE_URL");
    env.remove("PGPASSWORD");
    (env, config)
}

fn parsed(words: &[&str]) -> QueueCmd {
    let argv = ["brokkr", "queue"].iter().chain(words);
    let Cmd::Queue { command } = Cli::try_parse_from(argv).unwrap().command else {
        unreachable!("parsed as a queue command")
    };
    command
}

/// `brokkr queue <words>` run in `workspace`.
fn queue_of(workspace: &Path, words: &[&str]) -> Result<ExitCode> {
    queue(workspace, parsed(words))
}

/// What `brokkr queue list <words>` prints on stderr.
fn listed_on_stderr(workspace: &Path, words: &[&str]) -> String {
    let QueueCmd::List(args) = parsed(&[&["list"], words].concat()) else {
        unreachable!("parsed as list")
    };
    let mut stderr = Vec::new();
    list(workspace, args, &mut stderr).unwrap();
    String::from_utf8(stderr).unwrap()
}

/// What `brokkr queue cooldowns <words>` prints on stdout.
fn cooldowns_of(workspace: &Path, words: &[&str]) -> Result<String> {
    let QueueCmd::Cooldowns(args) = parsed(&[&["cooldowns"], words].concat()) else {
        unreachable!("parsed as cooldowns")
    };
    let mut out = Vec::new();
    cooldowns::cooldowns(workspace, args, &mut out)?;
    Ok(String::from_utf8(out).unwrap())
}

fn add(workspace: &Path, target: &str, feature: &str, more: &[&str]) {
    let base = ["add", "--bundle", "b", "--reason", "r", "--store", target];
    let words = [&base[..], &["--feature", feature], more].concat();
    assert_eq!(
        queue_of(workspace, &words).unwrap(),
        crate::Exit::Completed.into()
    );
}

fn fs_target(dir: &tempfile::TempDir) -> (PathBuf, String) {
    let store = dir.path().join("store");
    std::fs::create_dir_all(&store).unwrap();
    let target = format!("fs:{}", store.display());
    (store, target)
}

/// A provider wait still running in 2099, as a terminal event carries it.
fn cooling_event(run: &str) -> brokkr_core::EventEnvelope {
    NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "waits": [{
                "site": "implement",
                "provider": "anthropic",
                "route": "claude-sonnet",
                "until": "2099-01-01T00:00:00Z",
                "words": "rate limited \u{1b}[2J",
                "retry_after_seconds": 60,
                "seconds": 60,
                "rounds": 1
            }]
        }),
        causation_id: None,
        attempt_id: None,
        ts: "2026-11-30T09:00:00Z",
    }
    .seal(run, 2, "ev-cooling".into(), ZERO_HASH)
}

#[test]
fn an_fs_store_queues_lists_and_reads_through_the_coordination_port() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, _) = library(&dir);
    let (store, target) = fs_target(&dir);

    add(ws, &target, "first", &[]);
    add(
        ws,
        &target,
        "second",
        &["--after", "1:completed", "--priority", "3"],
    );

    let queue_db = store.join("queue.db");
    let queued = SqliteCoordinationStore::open(&queue_db)
        .unwrap()
        .list_queue()
        .unwrap();
    let ids: Vec<EntryId> = queued.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [EntryId(2), EntryId(1)]);
    assert_eq!(queued[0].waits.len(), 1);
    assert_eq!(queued[0].waits[0].on, WaitOn::Completed);
    assert!(
        !dir.path().join(".forge/forge.db").exists(),
        "no SQLite journal was opened"
    );

    let said = listed_on_stderr(ws, &["--store", &target]);
    let notice = format!(
        "fs:{}: admission is not judged over this backend",
        store.display()
    );
    assert!(said.starts_with(&notice), "{said}");

    let judged: Vec<Judged> = queued.into_iter().map(|e| unjudged(e).unwrap()).collect();
    let printed = table(&rows(&judged));
    let lines: Vec<&str> = printed.lines().collect();
    assert!(
        lines[1].contains("second") && lines[1].contains("1:completed"),
        "{printed}"
    );
    assert!(lines[2].contains("first"), "{printed}");
}

#[test]
fn an_fs_store_with_no_queue_lists_empty_and_creates_nothing() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, _) = library(&dir);
    let (store, target) = fs_target(&dir);

    let said = listed_on_stderr(ws, &["--store", &target]);
    assert!(said.contains("admission is not judged"), "{said}");
    let cooling = cooldowns_of(ws, &["--store", &target]).unwrap();
    assert_eq!(cooling, "no provider is cooling\n");
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 0);
}

#[test]
fn cool_downs_in_force_are_read_from_an_fs_store_as_json_and_as_a_table() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, _) = library(&dir);
    let (store, target) = fs_target(&dir);
    let coordination = SqliteCoordinationStore::open(store.join("queue.db")).unwrap();
    assert_eq!(
        coordination
            .apply_cooldowns("run-1", &[cooling_event("run-1")])
            .unwrap(),
        1
    );

    let out = cooldowns_of(ws, &["--store", &target, "--json"]).unwrap();
    let rows: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        rows,
        json!([{
            "provider": "anthropic",
            "route": "claude-sonnet",
            "site": "implement",
            "until": "2099-01-01T00:00:00Z",
            "reason": "rate limited \u{1b}[2J",
            "retry_after_seconds": 60,
            "rounds": 1,
            "recorded_at": "2026-11-30T09:00:00Z",
            "probe": false
        }])
    );
    let table = cooldowns_of(ws, &["--store", &target]).unwrap();
    assert!(table.starts_with("PROVIDER"), "{table}");
    assert!(table.contains("anthropic  claude-sonnet  implement  2099-01-01T00:00:00Z  1"));
    assert!(
        !table.contains('\u{1b}'),
        "the provider's words are made safe: {table:?}"
    );
}

#[test]
fn a_sqlite_target_is_the_journal_and_the_default_reads_the_journal() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    let target = format!("sqlite:{}", db.display());
    add(ws, &target, "first", &[]);
    let queued = Store::open(&db).unwrap().queue_list().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].state, EntryState::Queued);

    let said = listed_on_stderr(ws, &["--store", &target]);
    assert!(!said.contains("not judged"), "a journal is judged: {said}");
    let out = cooldowns_of(ws, &["--db", db.to_str().unwrap()]).unwrap();
    assert_eq!(out, "no provider is cooling\n");
}

#[test]
fn the_journals_cool_downs_are_listed_as_the_aggregate_holds_them() {
    let _host = store_host();
    let (_dir, db) = crate::tests::cooling::cooling_journal();
    let ws = db.parent().unwrap();
    let out = cooldowns_of(ws, &["--db", db.to_str().unwrap(), "--json"]).unwrap();
    let rows: Value = serde_json::from_str(&out).unwrap();
    let held: Vec<(&Value, &Value, &Value)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (&row["rounds"], &row["until"], &row["reason"]))
        .collect();
    assert_eq!(
        held,
        [
            (
                &json!(1),
                &json!(crate::tests::cooling::COOLING_FIRST),
                &json!(crate::tests::cooling::COOLING_WORDS)
            ),
            (
                &json!(2),
                &json!(crate::tests::cooling::COOLING_LATER),
                &json!("probe refused: usage limit")
            ),
        ]
    );
}

#[test]
fn a_postgres_target_queues_and_reads_without_writing_on_a_read() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, _) = library(&dir);
    let server = MockPgServer::start();
    let url = server.url();

    add(ws, &url, "first", &[]);
    assert_eq!(server.db.lock().unwrap().queue_entries.len(), 1);
    let before = server.db.lock().unwrap().queries.len();

    let said = listed_on_stderr(ws, &["--store", &url]);
    assert!(
        said.starts_with("postgres://brokkr:***@127.0.0.1:"),
        "{said}"
    );
    assert!(
        !said.contains(":pw@"),
        "the password is never echoed: {said}"
    );
    assert_eq!(
        cooldowns_of(ws, &["--store", &url]).unwrap(),
        "no provider is cooling\n"
    );
    let queries = server.db.lock().unwrap().queries.clone();
    let writes = |q: &&String| {
        ["INSERT", "UPDATE", "DELETE", "CREATE"]
            .iter()
            .any(|w| q.starts_with(w))
    };
    assert_eq!(
        queries[before..].iter().filter(writes).count(),
        0,
        "{queries:?}"
    );
}

#[test]
fn a_postgres_refusal_of_the_entry_names_the_target_and_leaves_the_queue_alone() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, _) = library(&dir);
    let server = MockPgServer::start();
    let url = server.url();

    let words = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    let words = [&words[..], &["--after", "9:completed", "--store", &url]].concat();
    let err = queue_of(ws, &words).unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<PortReadError>(),
            Some(PortReadError::PostgresStore {
                source: StoreError::Queue(QueueRefusal::UnknownWait(EntryId(9))),
                ..
            })
        ),
        "{err:#}"
    );
    assert!(!format!("{err:#}").contains(":pw@"));
    assert!(server.db.lock().unwrap().queue_entries.is_empty());
}

#[test]
fn a_refused_postgres_connection_names_the_target_and_never_the_password() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, _) = library(&dir);
    let target = "postgres://operator:s3cret@127.0.0.1:1/brokkr";
    for words in [
        vec!["list", "--store", target],
        vec!["cooldowns", "--store", target],
    ] {
        let err = queue_of(ws, &words).unwrap_err();
        let said = format!("{err:#}");
        assert!(!said.contains("s3cret"), "{said}");
        assert!(
            said.starts_with("postgres://operator:***@127.0.0.1:1/brokkr: "),
            "{said}"
        );
        assert!(matches!(
            err.downcast_ref::<PortReadError>(),
            Some(PortReadError::PostgresConnect { .. })
        ));
    }
}

#[test]
fn routes_follow_the_flags_then_the_environment_and_never_create_a_store() {
    let (mut env, _config) = store_host();
    let dir = tempfile::tempdir().unwrap();
    let (store, target) = fs_target(&dir);
    let ws = dir.path();
    let db = PathBuf::from("forge.db");

    let named = |s: Option<&str>, d: Option<PathBuf>, r: Option<&Path>| route(ws, r, s, d);
    assert!(
        matches!(named(None, Some(db.clone()), None).unwrap(), Route::Journal(Some(p)) if p == db)
    );
    assert!(matches!(
        named(None, None, None).unwrap(),
        Route::Journal(None)
    ));
    assert!(
        matches!(named(Some("sqlite:x.db"), None, None).unwrap(), Route::Journal(Some(p)) if p == Path::new("x.db"))
    );
    assert!(
        matches!(named(Some(&target), None, None).unwrap(), Route::Port(Coordination::Fs(p)) if p.root == store)
    );

    env.set("BROKKR_STORE_URL", &target);
    assert!(matches!(
        named(None, None, None).unwrap(),
        Route::Port(Coordination::Fs(_))
    ));
    assert!(matches!(
        named(None, Some(db.clone()), None).unwrap(),
        Route::Journal(Some(_))
    ));
    let realms = Path::new("realms.json");
    assert!(matches!(
        named(None, None, Some(realms)).unwrap(),
        Route::Journal(None)
    ));
    env.set(
        "BROKKR_STORE_URL",
        dir.path().join("missing").display().to_string().as_str(),
    );
    assert!(named(None, None, None).is_err());
}

#[test]
fn a_target_that_is_missing_conflicting_or_unknown_is_refused_by_name() {
    let _host = store_host();
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let missing = format!("fs:{}", dir.path().join("missing").display());
    let err = route(ws, None, Some(&missing), None).err().unwrap();
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::StoreDirMissing(_))
    ));

    let err = route(ws, None, Some("sqlite:a.db"), Some(PathBuf::from("b.db")))
        .err()
        .unwrap();
    assert!(matches!(
        err.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::ConflictingFlags)
    ));
    let err = route(ws, None, Some("mysql://x"), None).err().unwrap();
    assert!(matches!(
        err.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::UnsupportedScheme)
    ));

    let (_, target) = fs_target(&dir);
    let err = route(
        ws,
        Some(Path::new("absent-realms.json")),
        Some(&target),
        None,
    )
    .err();
    assert_eq!(
        err.unwrap().to_string(),
        "no realms map at absent-realms.json"
    );
}

#[test]
fn an_entry_whose_launch_cannot_be_read_is_refused_by_id_not_skipped() {
    let entry = QueueEntry::new(
        EntryId(7),
        Some(1),
        EntryState::Queued,
        0,
        Vec::new(),
        "not a launch".to_string(),
        "2026-11-30T09:00:00Z".to_string(),
    );
    let err = unjudged(entry).unwrap_err();
    assert_eq!(
        err.to_string(),
        "queue entry 7 holds no launch brokkr can read"
    );
}
