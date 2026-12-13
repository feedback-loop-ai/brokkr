use super::*;
use crate::drivers::pi::tests::keyed_pi_home;

#[test]
fn a_finished_pi_turn_releases_its_lock_with_an_inherited_descriptor_open() {
    let dir = tempfile::tempdir().unwrap();
    let root = DurableHome::open(&keyed_pi_home(dir.path())).unwrap();
    let id = "pi-lock";
    let (home, _) = root.create_store(STORE_PREFIX).unwrap();
    let name = format!("recorded_{id}.jsonl");
    let path = home.join(&name);
    let header = Header {
        id: id.into(),
        timestamp: "2026-12-10T12:56:52.241Z".into(),
        cwd: dir.path().to_str().unwrap().into(),
        version: 3,
    };
    let row = serde_json::json!({"type": "session", "id": header.id, "timestamp": header.timestamp,
        "cwd": header.cwd, "version": header.version});
    std::fs::write(&path, format!("{row}\n")).unwrap();
    let reopen = || {
        Session::reopen(
            &root,
            id,
            Target {
                provider_id: id,
                persistence_locator: &name,
                persistence_home: home.to_str().unwrap(),
            },
        )
    };
    let finish = |session: Session| {
        // A dup shares the lock's open file description, just as a fork does.
        let inherited = session.dir.0.try_clone().unwrap();
        assert!(matches!(
            reopen(),
            Err(StoreError::Locked(rustix::io::Errno::WOULDBLOCK))
        ));
        drop(session);
        inherited
    };

    let cold = Session::locate(&home, &header).unwrap();
    cold.keep_identity().unwrap();
    let inherited_cold = finish(cold);
    let inherited_rejoin = finish(reopen().unwrap());
    assert_eq!(reopen().unwrap().path, path);
    drop((inherited_cold, inherited_rejoin));
}
