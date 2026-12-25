//! `brokkr queue add`, `list` and `cooldowns` over a decoupled storage
//! backend (decision 0131 R5): `fs:<dir>` and `postgres://…`
//! (`MockPgServer`) route through [`CoordinationStore`], `sqlite:<path>`
//! and no target keep the journal, and no refusal echoes a password.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{ClaimOutcome, CoordinationStore, NewEvent, SqliteCoordinationStore};
use brokkr_store::{EntryId, EntryState, QueueEntry, QueueRefusal, Store, StoreError, WaitOn};
use brokkr_store_pg::test_support::{claim_admitting, MockPgServer};
use brokkr_store_pg::PgStore;
use clap::Parser;
use serde_json::{json, Value};

use std::collections::BTreeMap;

use super::port::{journal_only, Coordination, JournalOnly, TargetSource};
use super::tests::{library, map_of, own_host};
use super::*;
use crate::fleet::page::tests::Refusing;
use crate::store_target::read::PortReadError;
use crate::store_target::StoreTargetError;
use crate::tests::env_guard::EnvGuard;
use crate::{Cli, Cmd};

/// The test's own machine, with no storage target in its environment, and
/// a workspace on it that holds the recipe library. The directories are
/// declared first, so they go before the environment is released.
struct Host {
    dir: tempfile::TempDir,
    _config: tempfile::TempDir,
    env: EnvGuard,
}

impl Host {
    fn new() -> Host {
        let (mut env, config) = own_host();
        env.remove("BROKKR_STORE_URL");
        env.remove("PGPASSWORD");
        let dir = tempfile::tempdir().unwrap();
        library(&dir);
        Host {
            dir,
            _config: config,
            env,
        }
    }

    fn ws(&self) -> &Path {
        self.dir.path()
    }

    /// An empty directory in the workspace, and the `fs:` target naming it.
    fn fs(&self) -> (PathBuf, String) {
        let store = self.ws().join("store");
        std::fs::create_dir_all(&store).unwrap();
        let target = format!("fs:{}", store.display());
        (store, target)
    }
}

/// A PostgreSQL that is the mock server, and the URL naming it.
fn mock_pg() -> (MockPgServer, String) {
    let server = MockPgServer::start();
    let url = server.url();
    (server, url)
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

/// What `brokkr queue list <words>` prints on stdout and on stderr.
fn list_of(workspace: &Path, words: &[&str]) -> (String, String) {
    let QueueCmd::List(args) = parsed(&[&["list"], words].concat()) else {
        unreachable!("parsed as list")
    };
    let (mut out, mut stderr) = (Vec::new(), Vec::new());
    list(workspace, args, &mut out, &mut stderr).unwrap();
    (
        String::from_utf8(out).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

/// The notice about admission over an `fs:` backend.
fn unjudged_notice(label: &str) -> String {
    format!(
        "{label}: admission is not judged over this backend; the queue is shown as stored, and \
         its entry ids are not accepted by `judge`, `move`, `hold`, `release`, `drop` and \
         `merged`, which act on the SQLite journal only\n"
    )
}

/// The notice about admission over a `postgres://` backend.
fn unjudged_notice_pg(label: &str) -> String {
    format!(
        "{label}: admission is not judged over this backend; the queue is shown as stored, and \
         its entry ids are not accepted by `judge`, `move`, `hold`, `release` and `drop`, which \
         act on the SQLite journal only\n"
    )
}

fn unresolved_notice(workspace: &Path) -> String {
    format!(
        "no realm resolved for {}; listing every realm\n",
        workspace.display()
    )
}

/// A printed table as its lines' words.
fn cells(table: &str) -> Vec<Vec<&str>> {
    table
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect()
}

const HEADER: [&str; 10] = [
    "PLACE",
    "ENTRY",
    "REALM",
    "STATE",
    "PRIORITY",
    "AFTER",
    "RUN",
    "BUNDLE",
    "FEATURE",
    "ADMISSION",
];

/// An entry as `--json` carries it over a backend: queued by [`add`] in
/// `ws`, `admission` its word.
fn row_json(
    ws: &Path,
    (place, entry, priority, feature): (u32, i64, i64, &str),
    (state, waits, added_at, admission): (&str, Value, &str, Value),
) -> Value {
    json!({
        "place": place, "entry": entry, "state": state, "run": null, "priority": priority,
        "waits": waits, "added_at": added_at,
        "launch": {"encoding": "queued-launch/v1", "workspace": ws,
                   "bundle": {"dir": ws.join("b")}, "repo": null, "secrets": null,
                   "feature": feature, "map": "unmapped", "dispatch": null},
        "admission": admission
    })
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

/// Write `ws` a realms map, so the journal a command opens when nothing
/// names one is the returned path inside `ws`; without a map it is relative
/// to this test process's own directory.
fn mapped_journal(ws: &Path) -> PathBuf {
    map_of(ws, "open");
    ws.join("forge.db")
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
    let host = Host::new();
    let (ws, (store, target)) = (host.ws(), host.fs());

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

    let (printed, said) = list_of(ws, &["--store", &target]);
    assert_eq!(
        said,
        unjudged_notice(&format!("fs:{}", store.display())) + &unresolved_notice(ws),
        "{printed}"
    );
    let b = ws.join("b").display().to_string();
    let second = [
        "1",
        "2",
        "-",
        "queued",
        "3",
        "1:completed",
        "-",
        &b,
        "second",
        "unjudged",
    ];
    let first = [
        "2", "1", "-", "queued", "0", "-", "-", &b, "first", "unjudged",
    ];
    assert_eq!(cells(&printed), [HEADER, second, first]);

    let (printed, _) = list_of(ws, &["--store", &target, "--json"]);
    let unjudged = json!({"standing": "unjudged", "reasons": []});
    let waits = json!([{"entry": 1, "on": "completed"}]);
    assert_eq!(
        serde_json::from_str::<Value>(&printed).unwrap(),
        json!([
            row_json(
                ws,
                (1, 2, 3, "second"),
                ("queued", waits, &queued[0].added_at, unjudged.clone())
            ),
            row_json(
                ws,
                (2, 1, 0, "first"),
                ("queued", json!([]), &queued[1].added_at, unjudged)
            ),
        ])
    );
}

#[test]
fn a_listing_whose_notice_cannot_be_written_fails_and_prints_no_queue() {
    let host = Host::new();
    let (ws, (_, target)) = (host.ws(), host.fs());
    let QueueCmd::List(args) = parsed(&["list", "--store", &target]) else {
        unreachable!("parsed as list")
    };
    let mut out = Vec::new();
    let err = list(ws, args, &mut out, &mut Refusing::default()).unwrap_err();
    let refused = err.downcast_ref::<std::io::Error>().expect("the writer's");
    assert_eq!(refused.kind(), std::io::ErrorKind::BrokenPipe);
    assert_eq!(out, b"");
}

#[test]
fn an_fs_store_with_no_queue_lists_empty_and_creates_nothing() {
    let host = Host::new();
    let (ws, (store, target)) = (host.ws(), host.fs());

    let (printed, said) = list_of(ws, &["--store", &target]);
    assert_eq!(printed, "the queue is empty\n");
    assert_eq!(
        said,
        unjudged_notice(&format!("fs:{}", store.display())) + &unresolved_notice(ws)
    );
    let (printed, _) = list_of(ws, &["--store", &target, "--json"]);
    assert_eq!(printed, "[]\n");
    let cooling = cooldowns_of(ws, &["--store", &target]).unwrap();
    assert_eq!(cooling, "no provider is cooling\n");
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 0);
}

#[test]
fn a_directory_that_is_no_fs_store_has_no_queue_started_in_it() {
    let host = Host::new();
    let (ws, (store, target)) = (host.ws(), host.fs());
    let journal = mapped_journal(ws);
    std::fs::write(store.join("notes.txt"), "not a store").unwrap();

    let words = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    let words = [&words[..], &["--store", &target]].concat();
    let err = queue_of(ws, &words).unwrap_err();
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::NotAnFsStore(_))
    ));
    assert_eq!(
        err.to_string(),
        format!(
            "fs:{} is no fs: store: it holds neither runs/ nor queue.db and is not empty, so no \
             queue is started in it",
            store.display()
        )
    );
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 1);

    // A file by the event log's name is no event log.
    std::fs::write(store.join("runs"), "").unwrap();
    let err = queue_of(ws, &words).unwrap_err();
    assert!(matches!(
        err.downcast_ref::<PortReadError>(),
        Some(PortReadError::NotAnFsStore(_))
    ));
    assert!(!store.join("queue.db").exists());
    std::fs::remove_file(store.join("runs")).unwrap();

    // An event log makes it a store, and a queue once started keeps it one.
    std::fs::create_dir(store.join("runs")).unwrap();
    add(ws, &target, "first", &[]);
    std::fs::remove_dir(store.join("runs")).unwrap();
    add(ws, &target, "second", &[]);
    let queue = SqliteCoordinationStore::open(store.join("queue.db")).unwrap();
    assert_eq!(queue.list_queue().unwrap().len(), 2);
    assert!(!journal.exists(), "no SQLite journal was opened");
}

#[test]
fn cool_downs_in_force_are_read_from_an_fs_store_as_json_and_as_a_table() {
    let host = Host::new();
    let (ws, (store, target)) = (host.ws(), host.fs());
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
    let host = Host::new();
    let (ws, db) = (host.ws(), host.ws().join("forge.db"));
    let target = format!("sqlite:{}", db.display());
    add(ws, &target, "first", &[]);
    let queued = Store::open(&db).unwrap().queue_list().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].state, EntryState::Queued);

    let (_, said) = list_of(ws, &["--store", &target]);
    assert!(!said.contains("not judged"), "a journal is judged: {said}");
    let out = cooldowns_of(ws, &["--db", db.to_str().unwrap()]).unwrap();
    assert_eq!(out, "no provider is cooling\n");
}

#[test]
fn the_journals_cool_downs_are_listed_as_the_aggregate_holds_them() {
    let _host = Host::new();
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
    let host = Host::new();
    let (ws, (server, url)) = (host.ws(), mock_pg());

    add(ws, &url, "first", &[]);
    assert_eq!(server.db.lock().unwrap().queue_entries.len(), 1);
    let before = server.db.lock().unwrap().queries.len();

    let (printed, said) = list_of(ws, &["--store", &url]);
    assert_eq!(
        said,
        unjudged_notice_pg(&crate::store_target::pg_label(&server.config()))
            + &unresolved_notice(ws)
    );
    assert!(
        !said.contains(":pw@"),
        "the password is never echoed: {said}"
    );
    let b = ws.join("b").display().to_string();
    let first = [
        "1", "1", "-", "queued", "0", "-", "-", &b, "first", "unjudged",
    ];
    assert_eq!(cells(&printed), [HEADER, first]);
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

/// A script tells an entry that waits unjudged from one the dispatcher
/// has: only the second carries a null `admission`.
#[test]
fn a_claimed_entry_alone_carries_no_admission_over_a_backend() {
    let host = Host::new();
    let (ws, (server, url)) = (host.ws(), mock_pg());
    add(ws, &url, "first", &[]);
    add(ws, &url, "second", &["--priority", "1"]);
    let store = PgStore::connect(&server.config()).unwrap();
    claim_admitting(&store, "worker-a", "2026-11-30T09:00:00Z").unwrap();
    let held = store.list_queue().unwrap();

    let (printed, _) = list_of(ws, &["--store", &url, "--json"]);
    let rows: Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(
        rows,
        json!([
            row_json(
                ws,
                (1, 2, 1, "second"),
                ("launching", json!([]), &held[0].added_at, Value::Null)
            ),
            row_json(
                ws,
                (2, 1, 0, "first"),
                (
                    "queued",
                    json!([]),
                    &held[1].added_at,
                    json!({"standing": "unjudged", "reasons": []})
                )
            ),
        ])
    );
}

const MERGE_COMMAND: &[&str] = &["merged", "1", "--reason", "r"];

/// The commands that act on the SQLite journal only for every target.
const JOURNAL_COMMANDS: [&[&str]; 5] = [
    &["move", "1", "--to", "1", "--reason", "r"],
    &["hold", "1", "--reason", "r"],
    &["release", "1", "--reason", "r"],
    &["drop", "1", "--reason", "r"],
    &["judge", "--reason", "r"],
];

/// Every file's exact bytes under `dir` (non-recursively for a store root
/// or journal directory), to prove a refused command opened nothing.
fn dir_bytes(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            out.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    out
}

/// Exact bytes of a SQLite database file and any WAL/SHM siblings.
fn db_bytes(db: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for suffix in ["", "-wal", "-shm"] {
        let mut os = db.as_os_str().to_os_string();
        os.push(suffix);
        let path = PathBuf::from(os);
        if path.exists() {
            out.insert(suffix.to_string(), std::fs::read(&path).unwrap());
        }
    }
    out
}

fn expected_journal_only(from: TargetSource, label: &str) -> String {
    let (named_by, clear) = match from {
        TargetSource::Flag => ("--store", "omit --store"),
        TargetSource::Env => ("BROKKR_STORE_URL", "unset BROKKR_STORE_URL"),
    };
    format!(
        "{named_by} names {label}, and this command acts on the SQLite journal only (decision 0131 R5): name the journal with --store sqlite:<path>, --db <path> or --realms <map>, or {clear}"
    )
}

fn assert_refused_journal_only(
    err: &anyhow::Error,
    from: TargetSource,
    label: &str,
    context: &[&str],
) {
    let refused: &JournalOnly = err.downcast_ref().expect("refused as journal only");
    assert_eq!(refused.from, from, "{context:?}");
    assert_eq!(refused.backend, label, "{context:?}");
    let said = err.to_string();
    assert!(!said.contains("s3cret"), "{said}");
    assert_eq!(said, expected_journal_only(from, label), "{context:?}");
}

/// A mapped workspace with one queued entry in its journal and an `fs:` store dir.
fn mapped_host_with_entry() -> (Host, PathBuf, String, PathBuf) {
    let host = Host::new();
    let (store, target) = host.fs();
    let ws = host.dir.path();
    let journal = mapped_journal(ws);
    queue_of(
        ws,
        &["add", "--bundle", "b", "--feature", "f", "--reason", "r"],
    )
    .unwrap();
    (host, store, target, journal)
}

fn refused_commands(target: &str) -> impl Iterator<Item = &'static [&'static str]> {
    JOURNAL_COMMANDS
        .into_iter()
        .chain((!target.starts_with("postgres://")).then_some(MERGE_COMMAND))
}

fn assert_all_refused_with_flag(ws: &Path, targets: &[(&str, String)]) {
    for (flag, label) in targets {
        for words in refused_commands(flag) {
            let argv = [words, &["--store", flag]].concat();
            let err = queue_of(ws, &argv).unwrap_err();
            assert_refused_journal_only(&err, TargetSource::Flag, label, &argv);
        }
    }
}

/// An id `queue list` printed from a backend is never changed in the
/// journal behind it.
#[test]
fn a_command_with_no_backend_form_refuses_a_backend_the_environment_names() {
    let (mut host, store, target, journal) = mapped_host_with_entry();
    let ws = host.dir.path();
    let before = Store::open(&journal).unwrap().queue_list().unwrap();
    let journal_before = db_bytes(&journal);
    assert_eq!(before.len(), 1);

    let pg = "postgres://operator:s3cret@127.0.0.1:1/brokkr";
    let named = [
        (target.as_str(), format!("fs:{}", store.display())),
        (pg, "postgres://operator:***@127.0.0.1:1/brokkr".to_string()),
        (
            "https://journal.example.net/",
            "https://journal.example.net".to_string(),
        ),
        (
            "http://127.0.0.1:8431/",
            "http://127.0.0.1:8431".to_string(),
        ),
    ];
    for (url, label) in named {
        host.env.set("BROKKR_STORE_URL", url);
        for words in refused_commands(url) {
            let err = queue_of(ws, words).unwrap_err();
            assert_refused_journal_only(&err, TargetSource::Env, &label, words);
        }
    }
    assert_eq!(db_bytes(&journal), journal_before);
    assert_eq!(Store::open(&journal).unwrap().queue_list().unwrap(), before);

    // A journal named by flag outranks the environment.
    let words = ["hold", "1", "--reason", "r", "--db"];
    let words = [&words[..], &[journal.to_str().unwrap()]].concat();
    queue_of(ws, &words).unwrap();
    let held = Store::open(&journal).unwrap().queue_list().unwrap();
    assert_eq!(held[0].state, EntryState::Held);
}

#[test]
fn queue_merged_records_on_the_selected_postgres_store() {
    let mut host = Host::new();
    let ws = host.dir.path();
    let (srv, target) = mock_pg();
    add(ws, &target, "prerequisite", &[]);
    let pg = PgStore::connect(&srv.config()).unwrap();
    let id = EntryId(1);
    let now = "2026-12-01T10:00:00Z";
    let ClaimOutcome::Claimed(claim) = claim_admitting(&pg, "worker", now).unwrap() else {
        panic!("expected a claim");
    };
    assert_eq!(claim.id, id);
    pg.queue_link_port(id, "worker", claim.generation, "run-1", "linked")
        .unwrap();

    let args = [MERGE_COMMAND, &["--store", &target]].concat();
    let QueueCmd::Merged(merged_args) = parsed(&args) else {
        unreachable!("parsed as merged")
    };
    let mut stderr = Vec::new();
    assert_eq!(
        change(ws, merged_args, QueueCommand::Merged, &mut stderr).unwrap(),
        ExitCode::SUCCESS
    );
    let said = String::from_utf8(stderr).unwrap();
    let cfg = srv.config();
    let redacted = cfg.redacted_url();
    let pw = cfg.password.as_deref().expect("mock pg password");
    assert!(!pw.is_empty() && !said.contains(pw), "{said}");
    assert_eq!(
        said,
        format!("recorded queue entry 1 merged in {redacted}\n")
    );
    assert_eq!(
        pg.queue_entry(id).unwrap().state,
        EntryState::Claimed {
            run: "run-1".into(),
            merged: true
        }
    );

    host.env.set("BROKKR_STORE_URL", &target);
    queue_of(host.ws(), &["merged", "1", "--reason", "also checked"]).unwrap();
    let db = srv.db.lock().unwrap();
    let reasons: Vec<_> = db.queue_merges[&id.0]
        .iter()
        .map(|(_, reason, _)| reason.as_str())
        .collect();
    assert_eq!(reasons, ["r", "also checked"]);
}

/// Every command that goes through [`journal_only`] accepts `--store`,
/// refuses `fs:` and `postgres://` before opening anything (leaving journal
/// and backend byte-for-byte unchanged), and rejects `--store` with `--db`.
#[test]
fn each_journal_only_command_refuses_a_backend_flag_without_touching_any_store() {
    let (mut host, store, target, journal) = mapped_host_with_entry();
    let ws = host.dir.path();
    add(ws, &target, "split", &[]);
    let journal_before = db_bytes(&journal);
    let store_before = dir_bytes(&store);
    assert!(store_before.contains_key(&store.join("queue.db")));

    let missing = ws.join("absent-store");
    let missing_target = format!("fs:{}", missing.display());
    let pg = "postgres://operator:s3cret@127.0.0.1:1/brokkr";
    let pg_label_expected = "postgres://operator:***@127.0.0.1:1/brokkr";
    assert_all_refused_with_flag(
        ws,
        &[
            (target.as_str(), format!("fs:{}", store.display())),
            (missing_target.as_str(), missing_target.clone()),
            (pg, pg_label_expected.to_string()),
            (
                "https://journal.example.net/",
                "https://journal.example.net".to_string(),
            ),
            (
                "http://127.0.0.1:8431/",
                "http://127.0.0.1:8431".to_string(),
            ),
        ],
    );

    // PGPASSWORD is also redacted and never echoed.
    host.env.set("PGPASSWORD", "s3cret");
    let pg_env_pw = "postgres://operator@127.0.0.1:1/brokkr";
    let argv = [JOURNAL_COMMANDS[1], &["--store", pg_env_pw]].concat();
    let err = queue_of(ws, &argv).unwrap_err();
    assert_refused_journal_only(&err, TargetSource::Flag, pg_label_expected, &argv);

    assert_eq!(db_bytes(&journal), journal_before);
    assert_eq!(dir_bytes(&store), store_before);
    assert!(!missing.exists());

    // `--store` conflicts with `--db` on every journal-only command.
    for words in refused_commands(&target) {
        let argv = [
            &["brokkr", "queue"][..],
            words,
            &["--store", &target, "--db", journal.to_str().unwrap()],
        ]
        .concat();
        let err = Cli::try_parse_from(argv).err().unwrap();
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{words:?}"
        );
    }
}

/// `--store sqlite:<path>` acts on that journal alone across every
/// journal-only command, and `--store` outranks `BROKKR_STORE_URL` in both
/// directions.
#[test]
fn store_flag_acts_on_sqlite_target_alone_and_outranks_the_environment() {
    let (mut host, store, fs_target, default) = mapped_host_with_entry();
    let ws = host.dir.path();
    let other = ws.join("other.db");
    let other_flag = format!("sqlite:{}", other.display());
    for feat in ["one", "two", "started"] {
        add(ws, &other_flag, feat, &[]);
    }
    let mut other_store = Store::open(&other).unwrap();
    let manifest = json!({"schema": "run-manifest/v1"});
    other_store
        .create_run("run-1", "started", "b", &manifest)
        .unwrap();
    brokkr_store::test_support::linked(&mut other_store, EntryId(3), "run-1");
    drop(other_store);
    let default_before = db_bytes(&default);

    // Direction 1: flag `sqlite:` outranks a backend in `BROKKR_STORE_URL`.
    host.env.set("BROKKR_STORE_URL", &fs_target);
    let run_other = |words: &[&str]| {
        let argv = [words, &["--store", &other_flag]].concat();
        queue_of(ws, &argv).unwrap()
    };
    let entry_of = |id: i64| {
        Store::open(&other)
            .unwrap()
            .queue_entry(EntryId(id))
            .unwrap()
    };
    run_other(&["hold", "1", "--reason", "r"]);
    assert_eq!(entry_of(1).state, EntryState::Held);
    run_other(&["release", "1", "--reason", "r"]);
    run_other(&["move", "2", "--to", "1", "--reason", "r"]);
    let ids = || -> Vec<EntryId> {
        Store::open(&other)
            .unwrap()
            .queue_list()
            .unwrap()
            .into_iter()
            .map(|e| e.id)
            .collect()
    };
    assert_eq!(ids(), [EntryId(2), EntryId(1), EntryId(3)]);

    map_of(ws, "harness");
    run_other(&["judge", "--reason", "r"]);
    assert!(entry_of(1).latch.is_some());
    run_other(&["repin", "1", "--reason", "r"]);
    assert!(entry_of(1).latch.is_none());

    host.env.set(
        "BROKKR_STORE_URL",
        "postgres://operator:s3cret@127.0.0.1:1/brokkr",
    );
    run_other(&["merged", "3", "--reason", "r"]);
    assert_eq!(
        entry_of(3).state,
        EntryState::Claimed {
            run: "run-1".to_string(),
            merged: true,
        }
    );
    run_other(&["drop", "2", "--reason", "r"]);
    assert_eq!(ids(), [EntryId(1), EntryId(3)]);
    assert_eq!(db_bytes(&default), default_before);

    // Direction 2: flag backend outranks `sqlite:` in `BROKKR_STORE_URL`.
    let other_before = db_bytes(&other);
    host.env.set("BROKKR_STORE_URL", &other_flag);
    let pg = "postgres://operator:s3cret@127.0.0.1:1/brokkr";
    assert_all_refused_with_flag(
        ws,
        &[
            (fs_target.as_str(), format!("fs:{}", store.display())),
            (pg, "postgres://operator:***@127.0.0.1:1/brokkr".to_string()),
        ],
    );
    assert_eq!(db_bytes(&other), other_before);
    assert_eq!(db_bytes(&default), default_before);
}

/// Under `BROKKR_STORE_URL=sqlite:<path>` the ids `list` prints are the
/// ids every other command changes.
#[test]
fn a_sqlite_target_in_the_environment_is_the_journal_every_command_changes() {
    let mut host = Host::new();
    let ws = host.dir.path();
    let default = mapped_journal(ws);
    let other = ws.join("other.db");
    let add = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    queue_of(ws, &add).unwrap();
    queue_of(ws, &[&add[..], &["--db", other.to_str().unwrap()]].concat()).unwrap();
    let untouched = Store::open(&default).unwrap().queue_list().unwrap();
    host.env
        .set("BROKKR_STORE_URL", format!("sqlite:{}", other.display()));

    let states = || {
        let queued = Store::open(&other).unwrap().queue_list().unwrap();
        queued
            .into_iter()
            .map(|entry| entry.state)
            .collect::<Vec<_>>()
    };
    // A dropped entry leaves the listing.
    let changes: [(&[&str], &[EntryState]); 3] = [
        (JOURNAL_COMMANDS[1], &[EntryState::Held]),
        (JOURNAL_COMMANDS[2], &[EntryState::Queued]),
        (JOURNAL_COMMANDS[3], &[]),
    ];
    for (words, expected) in changes {
        queue_of(ws, words).unwrap();
        assert_eq!(states(), expected, "{words:?}");
    }
    assert_eq!(
        Store::open(&default).unwrap().queue_list().unwrap(),
        untouched
    );
}

#[test]
fn the_environment_moves_a_journal_command_only_where_no_flag_names_the_journal() {
    let mut host = Host::new();
    let named = |store: Option<&str>, db: Option<&str>, realms: Option<&str>| {
        journal_only(
            JournalArgs {
                db: db.map(PathBuf::from),
                realms: realms.map(PathBuf::from),
            },
            store,
        )
    };
    let paths = |args: JournalArgs| (args.db, args.realms);
    assert_eq!(paths(named(None, None, None).unwrap()), (None, None));

    host.env.set("BROKKR_STORE_URL", "sqlite:env.db");
    let moved = (Some(PathBuf::from("env.db")), None);
    assert_eq!(paths(named(None, None, None).unwrap()), moved);
    let typed = (Some(PathBuf::from("typed.db")), None);
    assert_eq!(paths(named(None, Some("typed.db"), None).unwrap()), typed);
    let mapped = (None, Some(PathBuf::from("realms.json")));
    assert_eq!(
        paths(named(None, None, Some("realms.json")).unwrap()),
        mapped
    );
    let flagged = (Some(PathBuf::from("flag.db")), None);
    assert_eq!(
        paths(named(Some("sqlite:flag.db"), None, None).unwrap()),
        flagged
    );

    let conflict = named(Some("sqlite:a.db"), Some("b.db"), None)
        .err()
        .unwrap();
    assert!(matches!(
        conflict.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::ConflictingFlags)
    ));
    let bad_flag = named(Some("mysql://x"), None, None).err().unwrap();
    assert!(matches!(
        bad_flag.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::UnsupportedScheme)
    ));

    host.env.set("BROKKR_STORE_URL", "mysql://x");
    let err = named(None, None, None).err().unwrap();
    assert!(matches!(
        err.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::UnsupportedScheme)
    ));
}

#[test]
fn a_postgres_refusal_of_the_entry_names_the_target_and_leaves_the_queue_alone() {
    let host = Host::new();
    let (ws, (server, url)) = (host.ws(), mock_pg());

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
    let host = Host::new();
    let ws = host.ws();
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
    let mut host = Host::new();
    let (store, target) = host.fs();
    let ws = host.dir.path();
    let db = PathBuf::from("forge.db");

    let named = |s: Option<&str>, d: Option<PathBuf>, r: Option<&Path>| route(ws, r, s, d, None);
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

    host.env.set("BROKKR_STORE_URL", &target);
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
    // The `..` step is normalized away in the directory the refusal names.
    let absent = format!("fs:{}", ws.join("store/../missing").display());
    host.env.set("BROKKR_STORE_URL", &absent);
    let err = named(None, None, None).err().unwrap();
    let refused = err.downcast_ref::<PortReadError>();
    assert!(
        matches!(refused, Some(PortReadError::StoreDirMissing(dir)) if *dir == ws.join("missing")),
        "{err:#}"
    );
    assert!(!ws.join("missing").exists());
}

#[test]
fn a_target_that_is_missing_conflicting_or_unknown_is_refused_by_name() {
    let host = Host::new();
    let ws = host.ws();
    let missing = format!("fs:{}", ws.join("missing").display());
    // Each verb that takes `--store` answers with the same refusal.
    let add = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    for words in [&add[..], &["list"], &["cooldowns"]] {
        let words = [words, &["--store", &missing]].concat();
        let err = queue_of(ws, &words).unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<PortReadError>(),
                Some(PortReadError::StoreDirMissing(_))
            ),
            "{words:?}"
        );
    }

    let err = route(
        ws,
        None,
        Some("sqlite:a.db"),
        Some(PathBuf::from("b.db")),
        None,
    )
    .err()
    .unwrap();
    assert!(matches!(
        err.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::ConflictingFlags)
    ));
    let err = route(ws, None, Some("mysql://x"), None, None)
        .err()
        .unwrap();
    assert!(matches!(
        err.downcast_ref::<StoreTargetError>(),
        Some(StoreTargetError::UnsupportedScheme)
    ));

    let (_, target) = host.fs();
    let err = route(
        ws,
        Some(Path::new("absent-realms.json")),
        Some(&target),
        None,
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

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@example.com")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@example.com")
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn pg_queue_add_resolves_namespace_realm_and_default_branch_from_pg_worktree() {
    use brokkr_core::worktree::{CommitOid, TreeKey, TreeState};
    use brokkr_store::NewTreeRecord;

    let host = Host::new();
    let ws = host.ws();
    let open_checkout = ws.join("open-checkout");
    std::fs::create_dir_all(&open_checkout).unwrap();

    // Real Git repo with two distinct branches: `main` (open-realm) and `ns-main` (ns-realm).
    run_git(&open_checkout, &["init", "-q", "-b", "main"]);
    std::fs::write(open_checkout.join("a.txt"), "main\n").unwrap();
    run_git(&open_checkout, &["add", "a.txt"]);
    run_git(&open_checkout, &["commit", "-q", "-m", "main commit"]);
    let main_oid = CommitOid::parse(&run_git(&open_checkout, &["rev-parse", "HEAD"])).unwrap();

    run_git(&open_checkout, &["checkout", "-q", "-b", "ns-main"]);
    std::fs::write(open_checkout.join("b.txt"), "ns\n").unwrap();
    run_git(&open_checkout, &["add", "b.txt"]);
    run_git(&open_checkout, &["commit", "-q", "-m", "ns commit"]);
    let ns_oid = CommitOid::parse(&run_git(&open_checkout, &["rev-parse", "HEAD"])).unwrap();
    assert_ne!(main_oid, ns_oid);
    run_git(&open_checkout, &["checkout", "-q", "main"]);

    let map_path = ws.join("realms.json");
    std::fs::write(
        &map_path,
        json!({
            "schema": "forge.realms/v4",
            "journal": "hearth.db",
            "realms": [
                {"name": "open-realm", "path": "open-checkout", "default_branch": "main", "boundary": "open"},
                {"name": "ns-realm", "path": "ns-checkout", "default_branch": "ns-main", "boundary": "namespace"}
            ]
        })
        .to_string(),
    )
    .unwrap();

    // Record an active ns-realm worktree in PostgreSQL for open-checkout.
    let (server, url) = mock_pg();
    let pg = PgStore::connect(&server.config()).unwrap();
    let key = TreeKey::entry(7).unwrap();
    pg.record_worktree_at(
        &NewTreeRecord {
            key: &key,
            path: &open_checkout,
            realm: "ns-realm",
            branch: "brokkr/entry-7",
            base: &ns_oid,
            state: TreeState::Active,
        },
        "2026-12-06T00:00:00Z",
    )
    .unwrap();

    queue_of(
        ws,
        &[
            "add",
            "--bundle",
            "b",
            "--feature",
            "pg-ns-worktree",
            "--repo",
            open_checkout.to_str().unwrap(),
            "--realms",
            map_path.to_str().unwrap(),
            "--store",
            &url,
            "--reason",
            "r",
        ],
    )
    .unwrap();

    let queued = pg.list_queue().unwrap();
    assert_eq!(queued.len(), 1);
    let launch = brokkr_runtime::launch::QueuedLaunch::decode(&queued[0].payload).unwrap();
    assert_eq!(
        launch.base,
        Some(ns_oid),
        "queue add over PostgreSQL must resolve ns-realm's default_branch (`ns-main`), not open-realm's `main`"
    );
    let payload_val: Value = serde_json::from_str(&queued[0].payload).unwrap();
    assert_eq!(
        payload_val["map"]["named"]["realm"],
        json!("ns-realm"),
        "QueuedLaunch::of_with must pin ns-realm from PostgreSQL worktree_by_path"
    );
    let path_lookups = server
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .filter(|q| q.contains("FROM brokkr_worktrees WHERE path = $1"))
        .count();
    assert_eq!(
        path_lookups, 1,
        "queue add over PostgreSQL must query worktree_by_path once for a single consistent realm+base snapshot"
    );
}

#[test]
fn queue_add_on_unborn_orphan_branch_in_non_empty_repo_returns_default_branch_missing() {
    let host = Host::new();
    let ws = host.ws();
    let repo = ws.join("orphan-repo");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "topic"]);
    std::fs::write(repo.join("t.txt"), "topic\n").unwrap();
    run_git(&repo, &["add", "t.txt"]);
    run_git(&repo, &["commit", "-q", "-m", "topic commit"]);
    run_git(&repo, &["checkout", "--orphan", "empty"]);
    run_git(&repo, &["rm", "-rf", "--quiet", "."]);

    let map_path = ws.join("realms.json");
    std::fs::write(
        &map_path,
        json!({
            "schema": "forge.realms/v4",
            "journal": "hearth.db",
            "realms": [
                {"name": "alpha", "path": "orphan-repo", "default_branch": "main", "boundary": "open"}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let err = queue_of(
        ws,
        &[
            "add",
            "--bundle",
            "b",
            "--feature",
            "orphan-check",
            "--repo",
            repo.to_str().unwrap(),
            "--realms",
            map_path.to_str().unwrap(),
            "--reason",
            "r",
        ],
    )
    .unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<brokkr_runtime::worktree::BaseCommitError>(),
            Some(brokkr_runtime::worktree::BaseCommitError::DefaultBranchMissing { branch, .. })
                if branch == "main"
        ),
        "expected BaseCommitError::DefaultBranchMissing, got: {err:?}"
    );
}

#[test]
fn repin_releases_latched_entry_over_fs_and_postgres_stores() {
    use crate::store_target::journal::{open_port_journal, PortTarget};
    use brokkr_runtime::dispatch::{port_pass, PortPassRequest};

    let host = Host::new();
    let ws = host.ws();
    let (fs_dir, fs_target) = host.fs();
    let (pg_server, pg_target) = mock_pg();

    let cases = [
        (fs_target.as_str(), PortTarget::Fs(fs_dir)),
        (pg_target.as_str(), PortTarget::Postgres(pg_server.config())),
    ];
    for (target, port_target) in cases {
        map_of(ws, "namespace");
        let realms = ws.join("realms.json");
        add(
            ws,
            target,
            "repin-port",
            &["--realms", realms.to_str().unwrap()],
        );
        map_of(ws, "open");

        let (journal, local) = open_port_journal(&port_target).unwrap();
        let entry = EntryId(1);
        let before = journal.coordination().queue_entry(entry).unwrap();
        let req = PortPassRequest::new(local, std::env::var_os("PATH").unwrap_or_default(), None);
        let report = port_pass(
            &journal,
            &req,
            || Ok(open_port_journal(&port_target).unwrap().0),
            |_, _| Ok(()),
            &mut |_| {},
        )
        .unwrap();
        assert!(report.started.is_empty());
        assert!(
            journal
                .coordination()
                .queue_entry(entry)
                .unwrap()
                .latch
                .is_some(),
            "port_pass must latch realm drift on {target}"
        );

        let QueueCmd::Repin(repin_args) =
            parsed(&["repin", "1", "--reason", "accept drift", "--store", target])
        else {
            unreachable!("parsed as repin")
        };
        let mut stderr = Vec::new();
        let code = repin(ws, repin_args, &mut stderr).unwrap();
        assert_eq!(code, Exit::Completed.into());
        let expected_target = match &port_target {
            PortTarget::Fs(dir) => format!("fs:{}", dir.display()),
            PortTarget::Postgres(cfg) => cfg.redacted_url(),
            PortTarget::Http(_) => unreachable!("only fs and pg cases"),
        };
        let said = String::from_utf8(stderr).unwrap();
        assert!(
            said.starts_with(&format!(
                "re-pinned queue entry 1 to the realms map on disk in {expected_target}, accepting: "
            )),
            "repin over {target} must name its store target: {said}"
        );
        let after = journal.coordination().queue_entry(entry).unwrap();
        assert!(
            after.latch.is_none(),
            "repin over {target} must clear the standing latch"
        );
        assert_ne!(
            after.payload, before.payload,
            "repin over {target} must persist the repinned payload"
        );
    }
}

/// Decision 0152 ruling 7 over a backend: `--realm` scopes the listing to
/// one realm's queue, and a listing of more than one realm labels each
/// entry; the working directory resolves no realm here, as no map is read.
#[test]
fn an_fs_listing_is_scoped_by_realm_and_labels_every_realm_it_covers() {
    let host = Host::new();
    let (ws, (store, target)) = (host.ws(), host.fs());
    super::realm_tests::map_two_realms(ws);
    add(ws, &target, "first", &[]);
    add(ws, &target, "second", &["--repo", "beta"]);
    let leading = |printed: &str| -> Vec<Vec<String>> {
        let words = |line: &str| {
            line.split_whitespace()
                .take(4)
                .map(str::to_string)
                .collect()
        };
        printed.lines().map(words).collect()
    };
    let (every, _) = list_of(ws, &["--store", &target]);
    assert_eq!(
        leading(&every),
        [
            ["PLACE", "ENTRY", "REALM", "STATE"],
            ["1", "1", "alpha", "queued"],
            ["1", "2", "beta", "queued"],
        ]
    );
    let (beta, said) = list_of(ws, &["--store", &target, "--realm", "beta"]);
    assert_eq!(
        leading(&beta),
        [
            ["PLACE", "ENTRY", "STATE", "PRIORITY"],
            ["1", "2", "queued", "0"]
        ]
    );
    let notice = unjudged_notice(&format!("fs:{}", store.display()));
    let note = "realm beta's queue; --all-realms lists every realm's\n";
    assert_eq!(said, notice + note);
}
