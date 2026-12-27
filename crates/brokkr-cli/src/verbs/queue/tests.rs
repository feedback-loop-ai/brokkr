//! `brokkr queue`, parsed as the operator types it: each command is its
//! own invocation, opening the journal afresh, as separate processes do.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brokkr_runtime::launch::MapSource;
use brokkr_store::{EntryId, NewEntry, Store};
use clap::Parser;
use serde_json::json;

use super::*;
use crate::tests::env_guard::EnvGuard;
use crate::{failure_line, report, Cli, Cmd};

/// A machine of the test's own (#783, #856): the environment held for the
/// test's whole body, with `XDG_CONFIG_HOME` at a directory the test owns
/// and that holds no host configuration, so the verb reads neither the
/// ambient `HOME` nor a value another test is writing.
pub(super) fn own_host() -> (EnvGuard, tempfile::TempDir) {
    let mut env = EnvGuard::lock();
    let config = tempfile::tempdir().unwrap();
    env.set("XDG_CONFIG_HOME", config.path());
    // No ambient `HOME` either: the verb's tests read only the root set
    // above, so an edit that drops it fails every run with the host
    // configuration refusal instead of flaking under load (#856).
    env.remove("HOME");
    (env, config)
}

/// The exit a command that succeeded leaves with.
pub(super) fn completed() -> ExitCode {
    ExitCode::from(Exit::Completed)
}

/// A temporary workspace a run's state has a place in, a recipe library
/// keeping its `.forge/` layout (decision 0083), and its journal.
pub(super) fn library(dir: &tempfile::TempDir) -> (&Path, std::path::PathBuf) {
    crate::folder::folder_tests::plant_library(dir.path());
    (dir.path(), dir.path().join("forge.db"))
}

/// `brokkr queue <words>` against `db`, parsed.
pub(super) fn parsed(db: &Path, words: &[&str]) -> QueueCmd {
    let tail = ["--db", db.to_str().unwrap()];
    let argv = ["brokkr", "queue"].iter().chain(words).chain(&tail);
    let Cmd::Queue { command } = Cli::try_parse_from(argv).unwrap().command else {
        unreachable!("parsed as a queue command")
    };
    command
}

/// Parse `brokkr queue <words>` against `db` and run it in `workspace`.
pub(super) fn queue_in(workspace: &Path, db: &Path, words: &[&str]) -> Result<ExitCode> {
    queue(workspace, parsed(db, words))
}

/// What `brokkr queue list`, `judge`, `repin`, `move` or `merged`, run in
/// `workspace` against `db`, prints on stderr.
fn stderr_of(workspace: &Path, db: &Path, words: &[&str]) -> String {
    let mut stderr = Vec::new();
    let exit = match parsed(db, words) {
        QueueCmd::List(args) => list(workspace, args, &mut std::io::sink(), &mut stderr),
        QueueCmd::Judge(args) => judge(workspace, args, &mut std::io::sink(), &mut stderr),
        QueueCmd::Repin(args) => repin(workspace, args, &mut stderr),
        QueueCmd::Move(args) => move_within(workspace, args, &mut stderr),
        QueueCmd::Merged(args) => change(workspace, args, QueueCommand::Merged, &mut stderr),
        _ => unreachable!("only list, judge, repin, move and merged are read on stderr here"),
    };
    assert_eq!(exit.unwrap(), completed());
    String::from_utf8(stderr).unwrap()
}

/// How `brokkr queue <words>`, refused, leaves: its failure line and exit.
pub(super) fn refused_in(workspace: &Path, db: &Path, words: &[&str]) -> (String, ExitCode) {
    let error = queue_in(workspace, db, words).unwrap_err();
    (failure_line(&error), report(&error))
}

/// A refusal that says `line` and leaves as failed.
pub(super) fn failed(line: &str) -> (String, ExitCode) {
    (line.to_string(), ExitCode::from(Exit::Failed))
}

/// Write `workspace`'s realms map: one realm, `here`, at `boundary`.
pub(super) fn map_of(workspace: &Path, boundary: &str) {
    let map = json!({"schema": "forge.realms/v4", "journal": "forge.db",
        "realms": [{"name": "here", "path": ".", "default_branch": "main",
                    "boundary": boundary}]});
    std::fs::write(workspace.join("realms.json"), map.to_string()).unwrap();
}

/// The listing as the handler reads it: each entry, its launch and
/// admission's verdict.
fn listed(db: &Path) -> Vec<Judged> {
    admission::pass(&Store::open(db).unwrap()).unwrap()
}

fn move_all<'a>(entry: &'a str, to: &'a str, reason: &'a str) -> [&'a str; 7] {
    [
        "move",
        entry,
        "--to",
        to,
        "--reason",
        reason,
        "--all-realms",
    ]
}

#[test]
fn the_queue_keeps_order_holds_and_runs_across_invocations() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    let commands: [&[&str]; 6] = [
        &[
            "add",
            "--bundle",
            "b",
            "--feature",
            "first",
            "--reason",
            "r",
        ],
        &[
            "add",
            "--recipe",
            "story",
            "--feature",
            "second\x1b[2J",
            "--after",
            "1:completed",
            "--priority",
            "-2",
            "--reason",
            "after one",
        ],
        &[
            "add",
            "--bundle",
            "b",
            "--feature",
            "third",
            "--reason",
            "r",
        ],
        &move_all("3", "1", "first now"),
        &["hold", "2", "--reason", "not yet"],
        &["drop", "1", "--reason", "not wanted"],
    ];
    for words in commands {
        assert_eq!(queue_in(ws, &db, words).unwrap(), completed(), "{words:?}");
    }
    let mut store = Store::open(&db).unwrap();
    store
        .create_run("run-3", "third", "b", &json!({"schema": "run-manifest/v1"}))
        .unwrap();
    brokkr_store::test_support::linked(&mut store, EntryId(3), "run-3");
    for words in [
        ["release", "2", "--reason", "go"],
        ["hold", "2", "--reason", "again"],
    ] {
        assert_eq!(queue_in(ws, &db, &words).unwrap(), completed(), "{words:?}");
    }

    let entries = listed(&db);
    // Every path the entry holds is anchored to the workspace it was
    // queued in.
    let (b, recipes) = (ws.join("b"), ws.join("recipes"));
    let shown = b.display().to_string();
    let w = shown.len();
    let dropped = "waits on 1:completed, which can never hold: entry 1 was dropped";
    assert_eq!(
        table(&rows(&entries), false),
        format!(
            "PLACE  ENTRY  STATE    PRIORITY  AFTER        RUN    {:w$}  FEATURE    ADMISSION\n\
             1      2      held     -2        1:completed  -      {:w$}  second[2J  held: held by \
             the operator | {dropped}\n\
             -      3      claimed  0         -            run-3  {shown}  third      -\n",
            "BUNDLE", "recipe story"
        )
    );
    let stamp = |n: usize| entries[n].entry.added_at.clone();
    let launch = |bundle, feature| {
        json!({"encoding": "queued-launch/v1", "workspace": ws, "bundle": bundle,
               "repo": null, "secrets": null, "feature": feature, "map": "unmapped",
               "dispatch": null})
    };
    let recipe = json!({"recipe": {"name": "story", "recipes_dir": recipes}});
    assert_eq!(
        serde_json::to_value(rows(&entries)).unwrap(),
        json!([
            {"place": 1, "entry": 2, "state": "held", "run": null, "priority": -2,
             "waits": [{"entry": 1, "on": "completed"}], "added_at": stamp(0),
             "launch": launch(recipe, "second\x1b[2J"),
             "admission": {"standing": "held", "reasons": [
                 {"kind": "operator_hold", "says": "held by the operator"},
                 {"kind": "dropped", "says": dropped}]}},
            {"place": null, "entry": 3, "state": "claimed", "run": "run-3", "priority": 0,
             "waits": [], "added_at": stamp(1), "launch": launch(json!({"dir": b}), "third"),
             "admission": null},
        ])
    );
    for json in [&["list"][..], &["list", "--json"]] {
        assert_eq!(queue_in(ws, &db, json).unwrap(), completed());
    }
    // run-3 holds no event, so the pass names it beside the queue, and
    // `list` says it on stderr.
    let store = Store::open(&db).unwrap();
    let (_, unstarted) =
        on_this_host(&[], |host| Ok(admission::pass_within(&store, host)?)).unwrap();
    assert_eq!(
        named(&unstarted),
        "unstarted_run: run 'run-3' was never started, a row an older brokkr left with no \
         run/started: it spawned nothing, and counts against no ceiling\n"
    );
}

/// An unstarted run's id is the journal's, and an older brokkr let
/// control and reordering characters into it. `list` and `judge` name
/// the run on stderr with controls dropped and format marks visible
/// (`render::Safe`), whether or not an entry waits on it.
#[test]
fn an_unstarted_run_is_named_on_stderr_with_its_id_made_safe() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    Store::open(&db).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let manifest = json!({"schema": "run-manifest/v1"}).to_string();
    let reorder = char::from_u32(0x202E).unwrap();
    for run in [
        "legacy-\x1b[2J\rhidden".to_string(),
        format!("legacy-{reorder}123"),
    ] {
        brokkr_store::test_support::plant_run(&conn, &run, &manifest).unwrap();
    }
    let said = |run: &str| {
        format!(
            "unstarted_run: run '{run}' was never started, a row an older brokkr left with no \
             run/started: it spawned nothing, and counts against no ceiling\n"
        )
    };
    let named = [said("legacy-[2Jhidden"), said("legacy-<U+202E>123")].concat();
    assert_eq!(stderr_of(ws, &db, &["list", "--all-realms"]), named);
    assert_eq!(
        stderr_of(ws, &db, &["judge", "--reason", "r", "--all-realms"]),
        format!(
            "judge checks realm drift across every realm in sqlite:{}\n{named}",
            db.display()
        )
    );
}

#[test]
fn an_entry_names_the_workspace_it_was_queued_in_absolutely() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let words = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    queue_in(Path::new("."), &db, &words).unwrap();
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(listed(&db)[0].launch.workspace, here);
}

/// The operator's release of an entry held because its realm changed
/// since it was queued: `judge` latches the hold, which outlives the map
/// put back as it was queued, and `repin`, journaled, takes only the map
/// judged, after which it is admissible.
#[test]
fn an_entry_held_for_a_changed_realm_is_released_by_repin() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    let map = |boundary: &str| map_of(ws, boundary);
    map("open");
    let add = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    queue_in(ws, &db, &add).unwrap();
    map("harness");
    let admission = || {
        let entries = listed(&db);
        let verdict = entries[0].verdict.clone().unwrap();
        AdmissionRow::of(&verdict).cell()
    };
    assert_eq!(
        admission(),
        "held: realm here changed since queued: boundary open → harness"
    );
    let refused = |words: &[&str]| refused_in(ws, &db, words);
    let repin = ["repin", "1", "--reason", "harness is right"];
    assert_eq!(
        refused(&repin),
        failed(
            "error: queue entry 1 holds no latched realm drift to release; `brokkr queue judge` \
             latches what it finds"
        )
    );
    let judge = ["judge", "--reason", "before the dispatcher"];
    assert_eq!(queue_in(ws, &db, &judge).unwrap(), completed());
    // The map put back as it was queued: still held, and not taken unseen.
    map("open");
    assert_eq!(
        admission(),
        "held: realm here changed since queued, latched until the operator re-pins, re-queues \
         or drops it: boundary open → harness; the map on disk has changed since, and `brokkr \
         queue judge` latches what it finds now"
    );
    assert_eq!(
        refused(&repin),
        failed(
            "error: the realms map on disk is not the one queue entry 1's latched hold found; \
             `brokkr queue judge` shows and latches what differs now"
        )
    );
    map("harness");
    assert_eq!(queue_in(ws, &db, &repin).unwrap(), completed());
    assert_eq!(admission(), "admissible");
    let store = Store::open(&db).unwrap();
    let MapSource::Ambient(_) =
        QueuedLaunch::decode(&store.queue_entry(EntryId(1)).unwrap().payload)
            .unwrap()
            .map
    else {
        panic!("not the ambient map it was queued under")
    };

    // An entry queued under no map, with none since, has nothing latched.
    std::fs::remove_file(ws.join("realms.json")).unwrap();
    queue_in(ws, &db, &add).unwrap();
    assert_eq!(
        refused(&["repin", "2", "--reason", "r"]),
        failed(
            "error: queue entry 2 holds no latched realm drift to release; `brokkr queue judge` \
             latches what it finds"
        )
    );
}

/// The differences a re-pin accepts are the latch's, read from the
/// journal, and an older brokkr or a hand-edited map let control,
/// reordering and zero-width characters into their names: `repin` says
/// them on stderr with those out (`render::Safe`).
#[test]
fn a_repin_says_the_differences_it_accepted_with_their_names_made_safe() {
    use brokkr_runtime::admission::Difference;

    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    map_of(ws, "open");
    let add = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    queue_in(ws, &db, &add).unwrap();
    map_of(ws, "harness");
    queue_in(ws, &db, &["judge", "--reason", "r"]).unwrap();
    // The latch judge wrote, its differences named as an older brokkr let
    // them be, latched again over the same pin: its map on disk stands.
    let mut store = Store::open(&db).unwrap();
    let queued = store.queue_entry(EntryId(1)).unwrap();
    let mut finding: serde_json::Value =
        serde_json::from_str(&queued.latch.as_ref().unwrap().finding).unwrap();
    let [reorder, zero_width] = [0x202E, 0x200B].map(|c| char::from_u32(c).unwrap());
    finding["differences"] = json!([
        Difference::GrantAdded("web\x1b[2J\rhidden".into()),
        Difference::Realm {
            was: Some(format!("old{reorder}{zero_width}name")),
            now: Some("here".into()),
        },
    ]);
    let by = brokkr_store::Attribution {
        operator: "o",
        reason: "r",
    };
    (store.queue_latch(EntryId(1), &finding.to_string(), queued.seen(), by)).unwrap();
    assert_eq!(
        stderr_of(ws, &db, &["repin", "1", "--reason", "r"]),
        format!(
            "re-pinned queue entry 1 to the realms map on disk in sqlite:{}, accepting: grant \
             web[2Jhidden added; the repository's realm old<U+202E><U+200B>name \u{2192} here\n",
            db.display()
        )
    );
}

/// `brokkr queue` reaches its handler through the CLI's own dispatch,
/// not only through the handler this file calls directly.
#[test]
fn the_cli_dispatches_brokkr_queue_to_its_handler() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    Store::open(&db).unwrap();
    let argv = ["brokkr", "queue", "list", "--db", db.to_str().unwrap()];
    let cli = Cli::try_parse_from(argv).unwrap();
    assert_eq!(crate::run(cli).unwrap(), completed());
}

/// The queue lists priority first (#1191): an entry queued later at a
/// higher priority lists first with its place, in the table and in
/// `--json`, and a move above it leaves the earlier entry at its place.
#[test]
fn a_higher_priority_entry_lists_first_with_its_place() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let urgent = ["--priority", "10"];
    let (ws, db) = library(&dir);
    let add = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    let lists_b_first = || {
        let entries = listed(&db);
        let painted = table(&rows(&entries), false);
        let columns: Vec<Vec<&str>> = (painted.lines())
            .map(|line| line.split_whitespace().take(4).collect())
            .collect();
        assert_eq!(
            columns,
            [
                ["PLACE", "ENTRY", "STATE", "PRIORITY"],
                ["1", "2", "queued", "10"],
                ["2", "1", "queued", "0"],
            ]
        );
        let shown = serde_json::to_value(rows(&entries)).unwrap();
        let placed: Vec<_> = (shown.as_array().unwrap().iter())
            .map(|row| {
                (
                    row["place"].clone(),
                    row["entry"].clone(),
                    row["priority"].clone(),
                )
            })
            .collect();
        assert_eq!(
            placed,
            [
                (json!(1), json!(2), json!(10)),
                (json!(2), json!(1), json!(0))
            ]
        );
    };
    for words in [&add[..], &[&add[..], &urgent].concat()] {
        assert_eq!(queue_in(ws, &db, words).unwrap(), completed(), "{words:?}");
    }
    lists_b_first();
    let above = move_all("1", "1", "first?");
    let held = format!(
        "moved queue entry 1 to place 2 in sqlite:{}\n",
        db.display()
    );
    assert_eq!(stderr_of(ws, &db, &above), held);
    lists_b_first();
}

/// `queue move` prints the place its own command journaled (#1191): an
/// entry moved down past its priority's edge says the last place among
/// its priority, not the place asked.
#[test]
fn a_move_down_past_its_priority_says_the_place_held() {
    let (_host, dir) = (own_host(), tempfile::tempdir().unwrap());
    let (ws, db) = library(&dir);
    for priority in ["10", "10", "0"] {
        let words = ["add", "--bundle", "b", "--feature", "f"];
        let words = [&words[..], &["--priority", priority, "--reason", "r"]].concat();
        assert_eq!(queue_in(ws, &db, &words).unwrap(), completed());
    }
    let below = move_all("1", "3", "last?");
    let held = format!(
        "moved queue entry 1 to place 2 in sqlite:{}\n",
        db.display()
    );
    assert_eq!(stderr_of(ws, &db, &below), held);
}

#[test]
fn an_empty_queue_says_so() {
    assert_eq!(table(&[], false), "the queue is empty\n");
    assert_eq!(serde_json::to_value(rows(&[])).unwrap(), json!([]));
}

/// `brokkr queue merged` (#1192) records a merge of an entry that started
/// a run and says so; of one that started none it is refused in its own
/// words.
#[test]
fn a_merge_is_recorded_of_a_started_entry_and_refused_of_an_unstarted_one() {
    let (dir, _host) = (tempfile::tempdir().unwrap(), own_host());
    let (ws, db) = library(&dir);
    for feature in ["merges", "waits"] {
        let add = [
            "add",
            "--bundle",
            "b",
            "--feature",
            feature,
            "--reason",
            "r",
        ];
        queue_in(ws, &db, &add).unwrap();
    }
    let mut store = Store::open(&db).unwrap();
    let manifest = json!({"schema": "run-manifest/v1"});
    (store.create_run("run-1", "f", "b", &manifest)).unwrap();
    brokkr_store::test_support::linked(&mut store, EntryId(1), "run-1");
    drop(store);
    let merged = ["merged", "1", "--reason", "PR #2 merged as abc123"];
    assert_eq!(
        stderr_of(ws, &db, &merged),
        format!("recorded queue entry 1 merged in sqlite:{}\n", db.display())
    );
    assert_eq!(
        refused_in(ws, &db, &["merged", "2", "--reason", "r"]),
        failed("error: queue entry 2 has started no run, so no merge of its work can be recorded")
    );
}

#[test]
fn each_refusal_leaves_with_its_own_words() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    let add = ["add", "--bundle", "b", "--feature", "f", "--reason", "r"];
    queue_in(ws, &db, &add).unwrap();
    queue_in(ws, &db, &["hold", "1", "--reason", "r"]).unwrap();
    let refused = |words: &[&str]| refused_in(ws, &db, words);
    assert_eq!(
        refused(&["hold", "1", "--reason", "r"]),
        failed("error: queue entry 1 is already held")
    );
    assert_eq!(
        refused(&move_all("1", "2", "r")),
        failed(
            "error: queue entry 1 cannot move to place 2: the places of its realm's queue run 1 \
             to 1"
        )
    );
    assert_eq!(
        refused(&["drop", "7", "--reason", "r"]),
        failed("error: queue entry 7 does not exist")
    );
    assert_eq!(
        refused(&[&add[..], &["--after", "7:ended"]].concat()),
        failed("error: a new queue entry cannot wait for entry 7, which does not exist")
    );
    // What `brokkr run` refuses before reading anything is not queued.
    let map = json!({"schema": "forge.realms/v4", "journal": "forge.db",
        "realms": [{"name": "here", "path": ".", "default_branch": "main"}]});
    std::fs::write(ws.join("map.json"), map.to_string()).unwrap();
    let realms = ws.join("map.json");
    let beside = ["--realms", realms.to_str().unwrap(), "--dispatch", "d.json"];
    assert_eq!(
        refused(&[&add[..], &beside].concat()),
        failed(
            "error: a run with --dispatch cannot pin the map named by --realms: the \
             Looper-bound run-manifest/v2 lineage carries no world, and dropping the map \
             silently would leave the run unable to say which one it believed in. Run \
             without --dispatch, or without --realms, until a jointly agreed v2-lineage \
             manifest version exists"
        )
    );
    assert_eq!(listed(&db).len(), 1);

    // A payload this brokkr cannot read refuses the listing, naming it.
    let mut store = Store::open(&db).unwrap();
    let foreign = NewEntry {
        payload: "{}",
        priority: 0,
        waits: &[],
    };
    let by = brokkr_store::Attribution {
        operator: "o",
        reason: "r",
    };
    store.queue_add(foreign, by).unwrap();
    assert_eq!(
        refused(&["list"]),
        failed(
            "error: queue entry 2: reading a queued launch: missing field `encoding` at line 1 \
             column 2"
        )
    );

    // A condition the queue does not know never reaches it.
    let argv = [
        "brokkr",
        "queue",
        "add",
        "--bundle",
        "b",
        "--feature",
        "f",
        "--reason",
        "r",
    ];
    let unknown = Cli::try_parse_from(argv.iter().chain(&["--after", "1:named"]));
    assert_eq!(
        unknown.err().unwrap().to_string(),
        "error: invalid value '1:named' for '--after <ENTRY:CONDITION>': '1:named' is not \
         ENTRY:CONDITION, with CONDITION one of completed, ended, shipped, shipped-flagged, \
         refused, failed, blocked, exhausted, superseded, infrastructure, delivered-elsewhere, \
         withdrawn, operator-stopped, merged\n\n\
         For more information, try '--help'.\n"
    );

    // Nor does a flag only `brokkr run` reads: queuing opens no run view.
    let no_view = Cli::try_parse_from(argv.iter().chain(&["--no-view"]));
    assert_eq!(
        no_view.err().unwrap().kind(),
        clap::error::ErrorKind::UnknownArgument
    );
}

#[test]
fn a_host_configuration_no_directory_places_refuses_the_pass() {
    let home = Some("relative/home".into());
    let error = on_the_host_at(None, home, Path::new("/t"), None, |_, _| Ok(())).unwrap_err();
    assert_eq!(
        error.to_string(),
        "no host configuration can be found: neither XDG_CONFIG_HOME nor HOME names an absolute \
         directory"
    );
}

/// A named map supplies the same invocation's journal and every other
/// hearth, even when --db overrides the first. An unreadable map refuses.
#[test]
fn admission_uses_the_named_map_for_its_registry_even_with_an_explicit_db() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    std::fs::create_dir(ws.join("other")).unwrap();
    let map = ws.join("world.json");
    let db = ws.join("selected.db");
    let resolve = |realms, db| admission_target(&ws, JournalArgs { realms, db });
    assert_eq!(
        resolve(None, Some(db.clone())).unwrap(),
        (db.clone(), vec![])
    );

    let realm = |name: &str, path: &str| json!({"name": name, "path": path, "default_branch": "main", "boundary": "open"});
    let mut there = realm("there", "other");
    there["journal"] = json!("there.db");
    let config = json!({"schema": "forge.realms/v4", "journal": "forge.db",
                       "realms": [realm("here", "."), there, realm("also", "other")]});
    std::fs::write(&map, config.to_string()).unwrap();
    let world = Some(map.clone());
    let journals = vec![ws.join("forge.db"), ws.join("there.db")];
    assert_eq!(
        resolve(world.clone(), None).unwrap(),
        (ws.join("forge.db"), journals.clone())
    );
    assert_eq!(
        resolve(world.clone(), Some(db.clone())).unwrap(),
        (db.clone(), journals)
    );

    std::fs::remove_file(&map).unwrap();
    let error = resolve(world, Some(db)).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<brokkr_runtime::realms::WorldError>(),
        Some(brokkr_runtime::realms::WorldError::Missing(path)) if path == map.to_str().unwrap()
    ));
}

/// Decision 0125 ruling 8: `--json` carries what a measured pass sized an
/// entry by, its demand as average and margin, what is available and what
/// is reserved; an entry the pass sized nothing for carries no `demand`.
#[test]
fn the_listing_carries_what_an_entry_was_sized_by() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);
    for _ in 0..2 {
        queue_in(
            ws,
            &db,
            &["add", "--bundle", "b", "--feature", "f", "--reason", "r"],
        )
        .unwrap();
    }
    let mut entries = listed(&db);
    let need = |average: u64, margin: u64| admission::Need {
        average,
        margin,
        demand: average + margin,
    };
    entries[0].demand = Some(Sized {
        recipe: "b".into(),
        source: admission::Source::Measured { runs: 3 },
        memory_bytes: need(400, 100),
        load_millicores: need(800, 200),
        available: admission::Available {
            memory_bytes: 450,
            memory_total: 1000,
            idle_millicores: 4000,
            cores_millicores: 8000,
        },
        reserved: admission::Reserved {
            memory_bytes: 50,
            load_millicores: 10,
            runs: 1,
            whole: 1,
            admitted: 0,
        },
    });
    let listed = serde_json::to_value(rows(&entries)).unwrap();
    assert_eq!(
        listed[0]["demand"],
        json!({"recipe": "b", "source": {"kind": "measured", "runs": 3},
               "memory_bytes": {"average": 400, "margin": 100, "demand": 500},
               "load_millicores": {"average": 800, "margin": 200, "demand": 1000},
               "available": {"memory_bytes": 450, "memory_total": 1000,
                             "idle_millicores": 4000, "cores_millicores": 8000},
               "reserved": {"memory_bytes": 50, "load_millicores": 10, "runs": 1, "whole": 1,
                            "admitted": 0}})
    );
    assert_eq!(listed[1].get("demand"), None);
}

/// #1461 I1: `on_the_host_at` hands `act` the host secrets store derived by
/// `places::host_secrets(xdg, home)` from the exact same `xdg`/`home` that
/// place `host.file`.
#[test]
fn on_the_host_at_derives_host_secrets_from_same_xdg_and_home() {
    let dir = tempfile::tempdir().unwrap();
    let xdg = dir.path().join("xdg");
    let home = dir.path().join("home");
    let temp = dir.path().join("tmp");

    let xdg_os = Some(xdg.as_os_str().to_os_string());
    let home_os = Some(home.as_os_str().to_os_string());
    let expected_file = admission::host_file(xdg_os.clone(), home_os.clone()).unwrap();
    let expected_secrets =
        brokkr_runtime::places::host_secrets(xdg_os.clone(), home_os.clone()).unwrap();

    let (seen_file, seen_secrets) =
        on_the_host_at(xdg_os, home_os.clone(), &temp, None, |host, secrets| {
            Ok((host.file.to_path_buf(), secrets.to_path_buf()))
        })
        .unwrap();
    assert_eq!(seen_file, expected_file);
    assert_eq!(seen_secrets, expected_secrets);
    assert_ne!(
        seen_secrets,
        brokkr_runtime::places::host_secrets(None, home_os.clone()).unwrap(),
        "test must distinguish XDG_CONFIG_HOME from HOME fallback"
    );

    let fallback_expected = brokkr_runtime::places::host_secrets(None, home_os.clone()).unwrap();
    let fallback_seen = on_the_host_at(None, home_os, &temp, None, |_, secrets| {
        Ok(secrets.to_path_buf())
    })
    .unwrap();
    assert_eq!(fallback_seen, fallback_expected);
}

/// Every admission standing word, walked from the one typed vocabulary: a
/// standing added to [`AdmissionStanding`] stops this compiling until the
/// walk reaches it.
fn standing_words() -> Vec<&'static str> {
    use admission::Standing::{Admissible, Held, Waiting};
    use AdmissionStanding::{Judged, Unjudged};

    let next = |standing: &AdmissionStanding| match standing {
        Judged(Admissible) => Some(Judged(Waiting)),
        Judged(Waiting) => Some(Judged(Held)),
        Judged(Held) => Some(Unjudged),
        Unjudged => None,
    };
    std::iter::successors(Some(Judged(Admissible)), next)
        .map(AdmissionStanding::word)
        .collect()
}

/// The JavaScript between `open` and the next `close` of a console source.
fn between<'a>(source: &'a str, open: &str, close: &str) -> &'a str {
    let (_, rest) = source.split_once(open).expect("the declaration");
    rest.split_once(close).expect("its end").0
}

/// The console cannot name the Rust type, so its two copies of the standing
/// words are held to it: what it accepts on the wire and what it paints are
/// exactly the typed words (decision 0071 ruling 5).
#[test]
fn the_console_accepts_and_paints_exactly_the_typed_standing_words() {
    let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/dsh/brokkr-console/lib");
    let source = |file: &str| std::fs::read_to_string(lib.join(file)).unwrap();

    let readouts = source("host/readouts.js");
    let accepted: Vec<&str> = between(&readouts, "const ADMISSIONS = [", "]")
        .split(", ")
        .map(|word| word.trim_matches('\''))
        .collect();
    assert_eq!(accepted, standing_words());

    // Each painted entry is `word: ['label', 'tone']`.
    let client = source("client.js");
    let painted: Vec<&str> = between(&client, "const ADMISSION = {", " }\n")
        .split_inclusive(']')
        .map(|entry| {
            entry
                .split(':')
                .next()
                .unwrap()
                .trim_start_matches([',', ' '])
        })
        .collect();
    assert_eq!(painted, standing_words());
}

/// Decision 0138 ruling 3: `brokkr queue add --base <rev>` resolves and journals
/// the full commit OID on the queued entry, defaulting to the realm's default
/// branch head when omitted in a Git repository and refusing unresolvable
/// `--base` explicitly without queuing an entry.
#[test]
fn queue_add_resolves_base_commit_and_refuses_unresolvable_base() {
    use std::process::Command;

    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = library(&dir);

    let git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(ws)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };

    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    std::fs::write(ws.join("seed.txt"), "seed\n").unwrap();
    git(&["add", "seed.txt"]);
    git(&["commit", "-q", "-m", "main seed"]);
    let main_oid = git(&["rev-parse", "HEAD"]);

    git(&["checkout", "-q", "-b", "topic"]);
    std::fs::write(ws.join("topic.txt"), "topic\n").unwrap();
    git(&["add", "topic.txt"]);
    git(&["commit", "-q", "-m", "topic work"]);
    let topic_oid = git(&["rev-parse", "HEAD"]);
    assert_ne!(main_oid, topic_oid);

    std::fs::write(
        ws.join("realms.json"),
        json!({
            "schema": "forge.realms/v1",
            "journal": "forge.db",
            "realms": [{"name": "here", "path": ".", "default_branch": "main"}]
        })
        .to_string(),
    )
    .unwrap();

    // Omitting --base resolves the realm's default_branch ('main'), not checked-out 'topic'.
    let default_add = ["add", "--bundle", "b", "--feature", "f1", "--reason", "r"];
    assert_eq!(queue_in(ws, &db, &default_add).unwrap(), completed());
    let store = Store::open(&db).unwrap();
    let first = QueuedLaunch::decode(&store.queue_entry(EntryId(1)).unwrap().payload).unwrap();
    assert_eq!(
        first.base.as_ref().map(|oid| oid.as_str()),
        Some(main_oid.as_str())
    );

    // Explicit --base topic journals topic's full commit OID.
    let explicit_add = [
        "add",
        "--bundle",
        "b",
        "--feature",
        "f2",
        "--base",
        "topic",
        "--reason",
        "r",
    ];
    assert_eq!(queue_in(ws, &db, &explicit_add).unwrap(), completed());
    let second = QueuedLaunch::decode(&store.queue_entry(EntryId(2)).unwrap().payload).unwrap();
    assert_eq!(
        second.base.as_ref().map(|oid| oid.as_str()),
        Some(topic_oid.as_str())
    );

    // Unresolvable --base refuses explicitly and writes no third entry.
    let bad_add = [
        "add",
        "--bundle",
        "b",
        "--feature",
        "f3",
        "--base",
        "does-not-exist",
        "--reason",
        "r",
    ];
    let err = queue_in(ws, &db, &bad_add).unwrap_err();
    assert!(
        err.to_string()
            .contains("cannot resolve base revision 'does-not-exist'"),
        "{err}"
    );
    assert_eq!(store.queue_list().unwrap().len(), 2);
}

/// A queue command's confirmation line names the target it acted on and
/// passes through [`Safe`] so terminal controls in a path or label never reach
/// the operator's terminal raw (#1531).
#[test]
fn report_command_names_target_and_sanitizes_terminal_controls() {
    let mut out = Vec::new();
    let code = report_command(
        EntryId(4),
        QueueCommand::Hold,
        None,
        "sqlite:/tmp/evil\x1b[2J/forge.db",
        &mut out,
    )
    .unwrap();
    assert_eq!(code, completed());
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "held queue entry 4 in sqlite:/tmp/evil[2J/forge.db\n"
    );
}
