//! `brokkr sweep` (decision 0104 ruling 9, as R3 amends it): a dry run
//! opens read-only, writes no row, holder or migration, and lists what a
//! pass would remove; a pass takes the dispatch lock, removes the tree and
//! paints the same lines through `Safe`; and a second sweeper is refused
//! by the lock, by name, recording nothing.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brokkr_core::envelope::EventType;
use brokkr_runtime::dispatch::DispatcherError;
use brokkr_store::{Store, Swept as Closed};
use clap::Parser;
use serde_json::json;

use super::*;
use crate::tests::env_guard::EnvGuard;
use crate::{Cli, Cmd, GroupedCmd};

const RUN: &str = "run-sweep";
const EFFECT: &str = "effect-sweep";
const ATTEMPT: &str = "11111111-1111-4111-8111-111111111111";

/// A machine of the test's own: `TMPDIR` and `XDG_STATE_HOME` at a
/// directory the test owns, so the hands half and the verb's places read
/// nothing of the host's. The directory is kept, not deleted: another
/// test's `tempfile::tempdir()` can stand inside it while the guard holds
/// `TMPDIR`, and deleting it would take that test's journal with it.
fn own_host() -> (EnvGuard, PathBuf) {
    let mut env = EnvGuard::lock();
    let places = tempfile::Builder::new()
        .prefix("brokkr-sweep-")
        .tempdir()
        .unwrap()
        .keep();
    let places = std::fs::canonicalize(&places).unwrap();
    env.set("TMPDIR", &places);
    env.set("XDG_STATE_HOME", places.join("state"));
    (env, places)
}

fn db(dir: &Path) -> PathBuf {
    dir.join("forge.db")
}

fn append(
    store: &mut Store,
    event_type: EventType,
    payload: serde_json::Value,
    attempt: Option<&str>,
) {
    store
        .append_next(RUN, event_type, payload, None, attempt.map(str::to_string))
        .unwrap();
}

/// A run whose effect succeeded on `ATTEMPT`.
fn succeeded_run(store: &mut Store) {
    store
        .create_run(RUN, "a feature", "self", &json!({}))
        .unwrap();
    append(
        store,
        EventType::RunStarted,
        json!({"feature": "a feature", "manifest": {}}),
        None,
    );
    append(
        store,
        EventType::PhaseEntered,
        json!({"phase": "work"}),
        None,
    );
    append(
        store,
        EventType::EffectRequested,
        json!({"effect_id": EFFECT, "seat": "worker"}),
        None,
    );
    append(
        store,
        EventType::EffectStarted,
        json!({"effect_id": EFFECT, "attempt_id": ATTEMPT}),
        Some(ATTEMPT),
    );
    append(
        store,
        EventType::EffectSucceeded,
        json!({"effect_id": EFFECT, "result": {"result": "ok"}}),
        Some(ATTEMPT),
    );
}

/// The seat scratch root of the run state `dir/.forge` under the test's
/// own HOME `dir/home`, made by the protected walk at 0700, as the engine
/// records one (#1091 ar14, W2): the only root a pass removes from (#1091
/// ar15, H1).
fn scratch(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let (home, state) = (dir.join("home"), dir.join(".forge"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    crate::hands::HOME.set(home.clone());
    let keyed = brokkr_protocol::hands::Keyed::of(&home, &state);
    keyed.anchor().unwrap();
    let root = keyed.path().join("scratch");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    root
}

fn plant(root: &Path) -> PathBuf {
    let tree = root.join(ATTEMPT);
    std::fs::create_dir_all(tree.join("tmp")).unwrap();
    std::fs::write(tree.join("tmp").join("scratch"), b"xy").unwrap();
    tree
}

fn seat(store: &mut Store, root: &Path) {
    store.record_seat_tree(RUN, EFFECT, ATTEMPT, root).unwrap();
}

fn parsed(database: &Path, dry_run: bool) -> SweepArgs {
    let mut argv = vec!["brokkr", "sweep"];
    if dry_run {
        argv.push("--dry-run");
    }
    argv.extend(["--db", database.to_str().unwrap()]);
    let Cmd::Grouped(GroupedCmd::Sweep(args)) = Cli::try_parse_from(argv).unwrap().command else {
        panic!("parsed as a sweep command")
    };
    args
}

fn completed() -> ExitCode {
    ExitCode::from(Exit::Completed)
}

/// Run a dry run and hand back its painted lines.
fn dry_run(places: &Path, database: &Path) -> String {
    let mut out = Vec::new();
    let exit = sweep(places, parsed(database, true), &mut out).unwrap();
    assert_eq!(exit, completed());
    String::from_utf8(out).unwrap()
}

fn count(db: &Path, sql: &str) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

/// A run whose effect closed, its tree planted, and the bytes it holds.
fn ready(name: &str) -> (EnvGuard, PathBuf, PathBuf, Store, PathBuf, u64) {
    let (env, places) = own_host();
    let database = db(&places);
    // A root under the protected per-user root, as the engine records one.
    let root = scratch(&places.join(name));
    let mut store = Store::open(&database).unwrap();
    succeeded_run(&mut store);
    seat(&mut store, &root);
    let tree = plant(&root);
    let freed = brokkr_protocol::tree::count_tree(&tree)
        .unwrap()
        .unwrap()
        .bytes;
    (env, places, database, store, tree, freed)
}

#[test]
fn a_dry_run_writes_nothing_and_lists_what_a_pass_would_remove() {
    let (_env, places, database, store, tree, freed) = ready("run");
    drop(store);
    // A version 5 queue holds `seat_trees` without the sweep table: a read
    // must list the rows and leave the version and the table as it found.
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "DROP TABLE tree_sweeps;
             UPDATE meta SET value = '5' WHERE key = 'queue_schema';",
        )
        .unwrap();

    let said = dry_run(places.as_path(), &database);
    assert_eq!(
        said,
        format!(
            "sweep: would remove {}: {freed} bytes\nsweep: would free {freed} bytes\n",
            tree.display()
        )
    );
    assert!(tree.exists(), "a dry run removes nothing");
    assert_eq!(
        count(
            &database,
            "SELECT COUNT(*) FROM meta WHERE key = 'queue_schema' AND value = '5'"
        ),
        1,
        "a dry run does not migrate"
    );
    assert_eq!(
        count(
            &database,
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'tree_sweeps'"
        ),
        0,
        "a dry run writes no table"
    );
    assert_eq!(
        count(&database, "SELECT COUNT(*) FROM dispatch_holders"),
        0,
        "a dry run takes no hold"
    );
}

#[test]
fn a_pass_removes_records_and_prints_its_lines() {
    // A seat can write a control byte into a tree name: the line must not
    // carry it to the operator's terminal (#468).
    let (_env, places, database, store, tree, freed) = ready("run\x1b[2J");

    let mut out = Vec::new();
    let exit = sweep(places.as_path(), parsed(&database, false), &mut out).unwrap();

    assert_eq!(exit, completed());
    let said = String::from_utf8(out).unwrap();
    let named = Safe::new(&tree.display().to_string()).as_str().to_string();
    assert_eq!(
        said,
        format!("sweep: removed {named}: {freed} bytes\nsweep: freed {freed} bytes\n")
    );
    assert!(!said.contains('\x1b'), "a control byte reached the output");
    assert!(said.contains("run[2J"), "{said}");
    assert!(!tree.exists());
    let seq = store.seat_trees(RUN).unwrap()[0].seq;
    let rows = store.tree_sweeps().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, Closed::Scratch(seq));
    assert_eq!(rows[0].path, tree);
    assert_eq!(rows[0].bytes, Some(freed as i64));
    assert_eq!(rows[0].generation, 1);
}

/// A run state at `state`, its chain the engine's at 0700, holding a dead
/// owner's free session tree in its session root: the tree.
fn dead_session(state: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    for root in [state, &state.join("hands"), &state.join("scratch")] {
        std::fs::create_dir_all(root).unwrap();
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut exited = std::process::Command::new("true").spawn().unwrap();
    exited.wait().unwrap();
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let name = format!("brokkr-hands-serve-{}-{uuid}", exited.id());
    let tree = state.join("hands").join(name);
    std::fs::create_dir(&tree).unwrap();
    std::fs::write(tree.join(".owner.lock"), "").unwrap();
    tree
}

/// #1091 ar12, M1: the sweep and its dry run reap the workspace's own run
/// state, wherever its journal lives. A library workspace whose journal is
/// kept elsewhere, by `--db`, has its root under the protected per-user
/// root listed by the dry run and swept by the pass; its `.forge/hands`, an
/// old layout position, is listed as kept by both and stands (#1091 ar15,
/// H1); an admitted `hands` beside that journal, which is no run state of
/// the workspace's, is never listed or touched. Removal control: take the
/// journal's parent for the run state again, and the dry run lists the
/// tree beside the journal, not the workspace's.
#[test]
fn the_sweep_reaps_the_workspaces_run_state_wherever_its_journal_lives() {
    let (_env, places) = own_host();
    let (workspace, journal) = (places.join("workspace"), places.join("journal"));
    let state = workspace.join(".forge");
    let root = scratch(&workspace).parent().unwrap().to_path_buf();
    std::fs::remove_dir(root.join("scratch")).unwrap();
    let (ours, legacy, beside) = (
        dead_session(&root),
        dead_session(&state),
        dead_session(&journal),
    );
    let database = db(&journal);
    drop(Store::open(&database).unwrap());
    let kept = format!(
        "sweep: kept {}: a tree at an old layout position in the worktree, which the engine \
         never counts or removes: remove it by hand",
        state.join("hands").display()
    );
    let said = dry_run(&workspace, &database);
    let first = format!("sweep: would remove {}: 0 bytes", ours.display());
    assert_eq!(said.lines().next(), Some(first.as_str()), "{said}");
    assert!(said.lines().any(|line| line == kept), "{said}");
    assert!(!said.contains(&beside.display().to_string()), "{said}");
    assert!(ours.exists(), "a dry run removes nothing");
    let mut out = Vec::new();
    let exit = sweep(&workspace, parsed(&database, false), &mut out).unwrap();
    assert_eq!(exit, completed());
    let said = String::from_utf8(out).unwrap();
    assert!(!ours.exists(), "the workspace's tree is swept: {said}");
    assert!(said.lines().any(|line| line == kept), "{said}");
    assert!(legacy.exists(), "the legacy tree stands: {said}");
    assert!(
        beside.exists(),
        "the tree beside the journal stands: {said}"
    );
}

#[test]
fn a_record_refusal_prints_the_removal_and_exits_non_zero() {
    let (_env, places, database, store, tree, freed) = ready("run");
    drop(store);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER forced_sweep_record BEFORE INSERT ON tree_sweeps
             BEGIN SELECT RAISE(ABORT, 'forced record failure'); END;",
        )
        .unwrap();

    let mut out = Vec::new();
    let exit = sweep(places.as_path(), parsed(&database, false), &mut out).unwrap();

    assert_eq!(exit, ExitCode::from(Exit::Failed));
    let said = String::from_utf8(out).unwrap();
    assert!(
        said.contains(&format!("sweep: removed {}: {freed} bytes", tree.display())),
        "{said}"
    );
    assert!(said.contains("sweep: could not record"), "{said}");
    assert!(said.contains("forced record failure"), "{said}");
    assert!(!tree.exists());
}

#[test]
fn the_grouped_dispatch_runs_a_sweep() {
    let (_env, places, database, store, tree, _freed) = ready("run");
    drop(store);
    let cli = Cli {
        command: Cmd::Grouped(GroupedCmd::Sweep(parsed(&database, false))),
    };

    let exit = crate::run_with(
        cli,
        places.as_path(),
        |_, _, _| Ok(()),
        None,
        None,
        |_, _, _| panic!("a sweep opens no console"),
    )
    .unwrap();

    assert_eq!(exit, completed());
    assert!(!tree.exists());
}

#[test]
fn a_second_sweeper_is_refused_by_the_lock_by_name_recording_nothing() {
    let (_env, places, database, mut store, tree, _) = ready("run");
    let held = brokkr_runtime::dispatch::take_dispatch(&mut store)
        .unwrap()
        .unwrap();

    let refused = sweep(places.as_path(), parsed(&database, false), &mut Vec::new()).unwrap_err();

    assert!(
        matches!(
            refused.downcast_ref::<DispatcherError>(),
            Some(DispatcherError::Dispatched(at, Some(_))) if at == &database
        ),
        "{refused:?}"
    );
    assert!(tree.exists(), "the refused sweeper removed nothing");
    assert_eq!(
        count(&database, "SELECT COUNT(*) FROM dispatch_holders"),
        1,
        "the refused sweeper recorded no holder"
    );
    assert_eq!(
        count(&database, "SELECT COUNT(*) FROM tree_sweeps"),
        0,
        "the refused sweeper recorded no sweep"
    );
    drop(held);
}
