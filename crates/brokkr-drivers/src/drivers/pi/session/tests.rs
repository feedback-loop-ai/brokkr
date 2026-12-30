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
            false,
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
    cold.keep_identity(false).unwrap();
    let inherited_cold = finish(cold);
    let inherited_rejoin = finish(reopen().unwrap());
    assert_eq!(reopen().unwrap().path, path);
    drop((inherited_cold, inherited_rejoin));
}

#[test]
fn pi_cold_kept_store_failure_reports_session_store_and_follows_no_link() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{symlink, PermissionsExt};

    use crate::drivers::pi::LaunchError;

    let dir = tempfile::tempdir().unwrap();
    let home = keyed_pi_home(dir.path());
    let root = DurableHome::open(&home).unwrap();
    root.check_site_for_launch(LaunchError::KeptSite).unwrap();

    fs::set_permissions(&home, Permissions::from_mode(0o500)).unwrap();
    let denied: Result<_, LaunchError> =
        Start::cold(&root, "pi-denied".into()).map_err(LaunchError::from);
    fs::set_permissions(&home, Permissions::from_mode(0o700)).unwrap();
    let Err(ref error @ LaunchError::Session(StoreError::Io(ref cause))) = denied else {
        panic!("expected LaunchError::Session(StoreError::Io) for an unwritable site");
    };
    assert_eq!(cause.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        error.to_string(),
        format!(
            "could not access pi's engine-owned session store: {}",
            cause.kind()
        )
    );

    let target = dir.path().join("outside-target");
    fs::create_dir(&target).unwrap();
    fs::remove_dir(&home).unwrap();
    symlink(&target, &home).unwrap();
    let linked: Result<_, LaunchError> =
        Start::cold(&root, "pi-linked".into()).map_err(LaunchError::from);
    fs::remove_file(&home).unwrap();
    let Err(ref error @ LaunchError::Session(StoreError::Io(ref cause))) = linked else {
        panic!("expected LaunchError::Session(StoreError::Io) for a planted link");
    };
    assert!(matches!(
        cause.raw_os_error(),
        Some(libc::ENOTDIR | libc::ELOOP)
    ));
    assert_eq!(
        error.to_string(),
        format!(
            "could not access pi's engine-owned session store: {}",
            cause.kind()
        )
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
}
