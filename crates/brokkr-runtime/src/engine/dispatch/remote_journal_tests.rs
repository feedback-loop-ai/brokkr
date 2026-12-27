//! A journal with no local path (`postgres://`, `local_path: None`) gives a
//! ship seat no journal: no `context.journal` in its input, no read-only
//! bind of a journal directory, and no SQLite files among a container's
//! excluded paths. A local path that does not resolve is handed on as
//! spelled (`#1455` Slice 2B).

use brokkr_hands::hands::HandsSpec;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use crate::engine::tests::{engine, fs_journal, set_site_hands, single_body};
use crate::engine::{Engine, EngineStore};

fn ported(engine: &mut Engine, root: &Path, local_path: Option<PathBuf>) {
    engine.release_run_lock();
    engine.store = EngineStore::ports(fs_journal(root), local_path);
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

/// A two-attempt work seat driven over a port journal whose event log
/// keeps a run's origin, as PostgreSQL and a served journal do (decision
/// 0183): what its retry was offered, with the run's recorded origin
/// rewritten by `moved` between the start and the drive.
fn retry_offer_over_a_port_journal(moved: Option<&str>) -> Vec<Option<String>> {
    use crate::engine::effect_replay::tests::worktree_bundle;
    use crate::engine::resume_tests::{bundle, driver, offers, received, seat, single};
    use brokkr_store::ports::OwnedSqlitePorts;
    use brokkr_store::Store;

    let dir = tempfile::tempdir().unwrap();
    let (root, work) = (dir.path().join("journal"), dir.path().join("work"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    crate::engine::tests::git_commit(&work, "base");
    let mut seats = std::collections::BTreeMap::new();
    let attempts = driver(dir.path(), "work", &["fail", "complete"]);
    seats.insert(
        "work".into(),
        seat(single(attempts, Vec::new()), &["complete"], 2),
    );
    let review = driver(dir.path(), "review", &["clean"]);
    seats.insert(
        "review".into(),
        seat(single(review, Vec::new()), &["clean"], 1),
    );
    let log = OwnedSqlitePorts::new(Store::open(&root.join("log.db")).unwrap());
    let journal = crate::engine::tests::journal_over(&root, Box::new(log));
    let mut engine = Engine::start_in_store(
        EngineStore::ports(journal, Some(root.clone())),
        worktree_bundle(bundle(dir.path(), seats)),
        "resume",
        Some(work),
        (None, None),
        (None, None, None),
    )
    .unwrap();
    assert!(engine.store.as_sqlite().is_none(), "the run is port-backed");
    if let Some(sql) = moved {
        rusqlite::Connection::open(root.join("log.db"))
            .unwrap()
            .execute(sql, [])
            .unwrap();
    }
    engine.drive().unwrap();
    offers(&received(dir.path(), "work"))
}

#[test]
fn a_retry_over_a_port_journal_rejoins_its_session_only_where_the_run_started() {
    assert_eq!(
        retry_offer_over_a_port_journal(None),
        [None, Some("work-1".into())],
        "the host that started the run is offered the session its seat opened"
    );
    assert_eq!(
        retry_offer_over_a_port_journal(Some("UPDATE runs SET origin_host = 'elsewhere'")),
        [None, None],
        "a run another host started is offered nothing"
    );
    assert_eq!(
        retry_offer_over_a_port_journal(Some("UPDATE runs SET origin_host = NULL")),
        [None, None],
        "a run with no recorded origin is offered nothing"
    );
}
