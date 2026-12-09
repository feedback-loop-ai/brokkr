//! A journal with no local path (`postgres://`, `local_path: None`) gives a
//! ship seat no journal: no `context.journal` in its input, no read-only
//! bind of a journal directory, and no SQLite files among a container's
//! excluded paths. A local path that does not resolve is handed on as
//! spelled (`#1455` Slice 2B).

use brokkr_hands::hands::HandsSpec;
use brokkr_store::ports::{
    DynJournal, FsEventLog, Journal, SqliteCoordinationStore, SqliteProjectionStore,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use crate::engine::tests::{engine, set_site_hands, single_body};
use crate::engine::{Engine, EngineStore};

fn ported(engine: &mut Engine, root: &Path, local_path: Option<PathBuf>) {
    let log = FsEventLog::open(root.join("runs")).unwrap();
    let proj = SqliteProjectionStore::open(root.join("index.db")).unwrap();
    let coord = SqliteCoordinationStore::open(root.join("queue.db")).unwrap();
    let journal: DynJournal = Journal::new(Box::new(log), Box::new(proj), Box::new(coord));
    engine.release_run_lock();
    engine.store = EngineStore::ports(journal, local_path);
}

#[test]
fn a_ship_seat_over_a_remote_journal_is_handed_no_journal() {
    let (dir, mut engine) = engine(single_body(vec!["driver".into()]));
    set_site_hands(&mut engine.bundle, "ship", HandsSpec::default());
    let workdir = engine.workdir();
    let mut local = json!({"context": {}});
    engine.attach_ship_journal("ship", &mut local);
    assert!(local["context"]["journal"].is_string());
    assert_eq!(engine.runtime_hands("ship").unwrap().binds.len(), 1);
    let with_db = engine.container_ro_excludes(&workdir);
    let db = engine.store.local_path().unwrap().to_path_buf();
    assert_eq!(with_db[with_db.len() - 5], db);

    ported(&mut engine, &dir.path().join("remote"), None);
    let mut input = json!({"context": {}});
    engine.attach_ship_journal("ship", &mut input);
    assert_eq!(input, json!({"context": {}}));
    assert_eq!(input["context"].get("journal"), None::<&Value>);
    assert!(engine.runtime_hands("ship").unwrap().binds.is_empty());
    assert_eq!(
        engine.container_ro_excludes(&workdir),
        with_db[..with_db.len() - 5]
    );
}

#[test]
fn a_ship_seat_is_handed_an_unresolved_local_journal_as_spelled() {
    let (dir, mut engine) = engine(single_body(vec!["driver".into()]));
    set_site_hands(&mut engine.bundle, "ship", HandsSpec::default());
    let unresolved = dir.path().join("gone").join("journal");
    ported(
        &mut engine,
        &dir.path().join("fs"),
        Some(unresolved.clone()),
    );
    let mut input = json!({"context": {}});
    engine.attach_ship_journal("ship", &mut input);
    assert_eq!(
        input["context"]["journal"],
        json!(unresolved.to_string_lossy())
    );
    let binds = engine.runtime_hands("ship").unwrap().binds;
    assert_eq!(binds.len(), 1);
    assert_eq!(Path::new(&binds[0].path), dir.path().join("gone"));
}
