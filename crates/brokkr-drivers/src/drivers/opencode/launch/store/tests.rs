use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

use super::super::tests::durable_attempt;
use super::*;

#[test]
fn cold_store_directory_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::cold(None, dir.path(), Kind::Native).unwrap();
    assert_eq!(
        fs::metadata(&store.home).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn private_database_creation_refuses_existing_files_and_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::cold(None, dir.path(), Kind::Native).unwrap();
    let db = store.database();
    let existing = dir.path().join("existing");
    fs::write(&db, b"preserve").unwrap();
    let refuse = || {
        assert_eq!(
            store.create_database().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    };
    refuse();
    fs::rename(&db, &existing).unwrap();
    symlink(&existing, &db).unwrap();
    refuse();
    assert_eq!(fs::read(&existing).unwrap(), b"preserve");
}

#[test]
fn opencode_kept_store_reopen_refuses_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let attempt = durable_attempt(&root);
    let durable = DurableHome::open(&attempt).unwrap();
    let store = Store::cold(Some(&durable), &root, Kind::Native).unwrap();
    let home = store.home.clone();
    drop(store);
    drop(Store::reopen(&durable, &home, Kind::Native).unwrap());

    // Each link leads to the very directory the reopen would otherwise
    // accept. The refusal must come from the component walk.
    let moved = root.join("moved");
    for component in [
        attempt.parent().unwrap().parent().unwrap(),
        attempt.parent().unwrap(),
        attempt.as_path(),
        &home,
    ] {
        fs::rename(component, &moved).unwrap();
        symlink(&moved, component).unwrap();
        assert!(
            matches!(
                Store::reopen(&durable, &home, Kind::Native),
                Err(LaunchError::KeptStore(error))
                    if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP))
            ),
            "{} was followed",
            component.display()
        );
        fs::remove_file(component).unwrap();
        fs::rename(&moved, component).unwrap();
    }
}

#[test]
fn the_kept_home_refuses_noncanonical_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = durable_attempt(&root);
    DurableHome::open(&home).unwrap();
    let alias = home
        .parent()
        .unwrap()
        .join(".")
        .join(home.file_name().unwrap());
    assert!(matches!(
        DurableHome::open(&alias),
        Err(crate::drivers::durable_home::HomeError::Address)
    ));
}

#[test]
fn reopening_a_store_refuses_control_characters_in_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("control\ncharacter");
    fs::create_dir(&root).unwrap();
    let durable = DurableHome::open(&durable_attempt(&root)).unwrap();
    let store = Store::cold(Some(&durable), &root, Kind::Native).unwrap();
    let home = store.home.clone();
    drop(store);
    assert!(matches!(
        Store::reopen(&durable, &home, Kind::Native),
        Err(LaunchError::Target)
    ));
}

#[test]
fn the_kept_database_must_be_a_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::cold(None, dir.path(), Kind::Native).unwrap();
    fs::create_dir(store.database()).unwrap();
    assert!(matches!(store.require_database(), Err(LaunchError::Target)));
    fs::remove_dir(store.database()).unwrap();
    store.create_database().unwrap();
    assert!(matches!(store.require_database(), Err(LaunchError::Target)));
    fs::write(store.database(), "data").unwrap();
    for mode in [0o400, 0o640, 0o604, 0o700] {
        fs::set_permissions(store.database(), fs::Permissions::from_mode(mode)).unwrap();
        assert!(matches!(store.require_database(), Err(LaunchError::Target)));
    }
    fs::set_permissions(store.database(), fs::Permissions::from_mode(0o600)).unwrap();
    store.require_database().unwrap();
}

#[test]
fn the_retained_export_must_exist_and_be_regular_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::cold(None, dir.path(), Kind::Native).unwrap();
    let export = store.home.join(OPENCODE_TRANSCRIPT_FILE);
    assert_eq!(
        store.retained_export().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );

    fs::create_dir(&export).unwrap();
    let error = store.retained_export().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "invalid retained export file");
    fs::remove_dir(&export).unwrap();

    File::create(&export)
        .unwrap()
        .set_len(TRANSCRIPT_SOURCE_CAP + 1)
        .unwrap();
    let error = store.retained_export().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "invalid retained export file");
    fs::write(&export, b"export").unwrap();
    assert_eq!(store.retained_export().unwrap(), b"export");
}

#[test]
fn the_next_opencode_visit_does_not_wait_for_an_inherited_directory_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let durable = DurableHome::open(&durable_attempt(&root)).unwrap();
    let cold = Store::cold(Some(&durable), &root, Kind::Native).unwrap();
    let home = cold.home.clone();
    let reopen = || Store::reopen(&durable, &home, Kind::Native);
    let contended = || {
        assert!(matches!(
            reopen(),
            Err(LaunchError::KeptStore(err)) if err.kind() == io::ErrorKind::WouldBlock
        ));
    };

    // A duplicate models the open file description a concurrent fork holds
    // until exec. Neither it nor a failed contender owns the visit.
    let inherited = cold.lease.try_clone().unwrap();
    contended();
    contended();
    drop(cold);
    let warm = Store {
        home: home.clone(),
        lease: reopen().unwrap(),
        kind: Kind::Native,
    };
    drop(inherited);
    contended();

    let inherited = warm.lease.try_clone().unwrap();
    drop(warm);
    let next = reopen().unwrap();
    drop(inherited);
    contended();
    drop(next);
}

#[test]
fn opencode_cold_kept_store_failure_reports_kept_store_and_follows_no_link() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let attempt = durable_attempt(&root);
    let durable = DurableHome::open(&attempt).unwrap();
    durable
        .check_site_for_launch(LaunchError::KeptSite)
        .unwrap();

    fs::set_permissions(&attempt, fs::Permissions::from_mode(0o500)).unwrap();
    let unwritable = Store::cold(Some(&durable), &root, Kind::Native);
    fs::set_permissions(&attempt, fs::Permissions::from_mode(0o700)).unwrap();
    let Err(ref error @ LaunchError::KeptStore(ref cause)) = unwritable else {
        panic!("expected LaunchError::KeptStore for an unwritable site");
    };
    assert_eq!(cause.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        error.to_string(),
        format!("opencode could not open the kept session store: {cause}")
    );

    let elsewhere = root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let moved = root.join("moved-site");
    for component in [
        attempt.parent().unwrap().parent().unwrap(),
        attempt.parent().unwrap(),
        attempt.as_path(),
    ] {
        fs::rename(component, &moved).unwrap();
        symlink(&elsewhere, component).unwrap();
        let linked = Store::cold(Some(&durable), &root, Kind::Native);
        fs::remove_file(component).unwrap();
        fs::rename(&moved, component).unwrap();
        let Err(ref error @ LaunchError::KeptStore(ref cause)) = linked else {
            panic!(
                "expected LaunchError::KeptStore for planted link at {}",
                component.display()
            );
        };
        assert!(matches!(
            cause.raw_os_error(),
            Some(libc::ENOTDIR | libc::ELOOP)
        ));
        assert_eq!(
            error.to_string(),
            format!("opencode could not open the kept session store: {cause}")
        );
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }
}
