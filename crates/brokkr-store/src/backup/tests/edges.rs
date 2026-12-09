//! The backup's edges (decision 0100, #431): what a refusal reports when
//! the place it reads or writes is not what the inventory promised, a
//! destination that appears in the race, a directory the host cannot sync,
//! and a snapshot whose tables are not the journal's shape. Each is refused
//! by name or as the I/O or SQLite error it is, and none leaves a byte
//! behind.

use super::*;

/// `store`'s backup into `to`, refused.
fn refused_backup_into(store: &Store, to: &Path) -> BackupError {
    backup(
        store,
        BackupOptions {
            to,
            now: TAKEN_AT,
            projection: PROJECTION,
        },
    )
    .unwrap_err()
}

/// A one-run, two-event journal in `dir`, and the backup place beside it.
fn seeded(dir: &Path) -> (Store, PathBuf) {
    let mut store = journal(dir);
    seed(&mut store, "alpha", 2);
    (store, dir.join("backup"))
}

/// A completed backup whose inventory `edit` changes, whose restore
/// refused and left its destination absent.
fn refused_inventory(edit: impl FnOnce(&mut Inventory)) -> BackupError {
    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    let mut inventory = inventory_of(&taken);
    edit(&mut inventory);
    rewrite_inventory(&taken, &inventory);
    let destination = absent_destination(dir.path());
    let refused = restore(&taken.to, &destination).unwrap_err();
    assert_absent(&destination);
    refused
}

/// The SQLite error a completed backup's restore reports once `shape`
/// rewrote its snapshot's tables (with one unowned event planted first
/// when `ghost`), the destination left absent.
fn refused_shape(shape: &str, ghost: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    let refused = refused_edited_restore(dir.path(), &taken, |connection| {
        if ghost {
            plant_unowned(connection);
        }
        connection.execute_batch(shape).unwrap();
    });
    let BackupError::Sqlite(error) = refused else {
        panic!("a snapshot not of the journal's shape is refused as SQLite's error: {refused:?}");
    };
    error.to_string()
}

#[test]
fn a_backup_into_an_existing_empty_directory_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (store, to) = seeded(dir.path());
    std::fs::create_dir(&to).unwrap();
    let taken = snapshot_of(&store, &to);
    assert_eq!((taken.runs, taken.events), (1, 2));
    let mut names: Vec<_> = files_under(&to)
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, [INVENTORY_FILE, SNAPSHOT_FILE]);
}

#[cfg(unix)]
#[test]
fn a_place_under_a_file_is_refused_as_its_io_error_by_backup_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = completed(dir.path());
    let file = dir.path().join("a-file");
    std::fs::write(&file, "operator bytes").unwrap();

    let refused = refused_backup_into(&store, &file.join("backup"));
    let BackupError::Io(error) = refused else {
        panic!("a backup under a file is refused as its I/O error: {refused:?}");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::NotADirectory);

    // The destination is asked before anything else is read: this backup
    // directory holds no inventory, and that is not what is reported.
    let unread = dir.path().join("unread");
    std::fs::create_dir(&unread).unwrap();
    let refused = restore(&unread, &file.join("restored.db")).unwrap_err();
    let BackupError::Io(error) = refused else {
        panic!("a restore under a file is refused as its I/O error: {refused:?}");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::NotADirectory);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "operator bytes");
}

#[cfg(unix)]
#[test]
fn a_snapshot_that_cannot_be_read_is_refused_as_its_io_error_and_not_as_missing() {
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    let snapshot = taken.to.join(SNAPSHOT_FILE);
    std::fs::remove_file(&snapshot).unwrap();
    // A Unix socket is present and fails open(2) with ENXIO/EOPNOTSUPP.
    let _socket = UnixListener::bind(&snapshot).unwrap();
    let destination = absent_destination(dir.path());
    let refused = restore(&taken.to, &destination).unwrap_err();
    assert!(
        matches!(refused, BackupError::Io(_)),
        "a snapshot that cannot be opened is refused as its I/O error: {refused:?}"
    );
    assert_absent(&destination);
}

/// A dangling symlink is a destination of a kind, wherever it stands: a
/// restore asks the link itself and never its target, so both the name and
/// a SQLite sidecar are refused by name and left as they were.
#[cfg(unix)]
#[test]
fn a_dangling_symlink_at_the_destination_or_a_sidecar_is_refused_by_name() {
    for suffix in [None, Some("-wal")] {
        let dir = tempfile::tempdir().unwrap();
        let (_, taken) = completed(dir.path());
        let destination = absent_destination(dir.path());
        let occupied = match suffix {
            Some(suffix) => sidecar_of(&destination, suffix),
            None => destination.clone(),
        };
        std::os::unix::fs::symlink("a-target-that-is-not-there", &occupied).unwrap();
        // A publish reaching this closure means the pre-check let the copy
        // run, and a refusal from `hard_link` meeting the link would name
        // the same path: the refusal must be `refuse_existing`'s, before a
        // byte is copied.
        let mut published = false;
        let refused = restore_through(
            &taken.to,
            &destination,
            &mut || {},
            &mut |temporary, final_path| {
                published = true;
                publish_noclobber(temporary, final_path)
            },
        )
        .unwrap_err();
        let BackupError::RestoreDestinationExists(found) = refused else {
            panic!("a dangling symlink at {occupied:?} is refused by name: {refused:?}");
        };
        assert_eq!(found, occupied);
        assert!(
            !published,
            "the pre-check did not refuse {occupied:?} before a byte was copied"
        );
        assert_eq!(
            std::fs::read_link(&occupied).unwrap(),
            Path::new("a-target-that-is-not-there")
        );
        assert!(!occupied.exists(), "the link is left dangling");
        assert_absent(&destination);
        assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());
    }
}

#[test]
fn a_destination_that_appears_before_the_publish_is_refused_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    let destination = absent_destination(dir.path());
    let refused = restore_through(&taken.to, &destination, &mut || {}, &mut |_, _| {
        Err(std::io::ErrorKind::AlreadyExists.into())
    })
    .unwrap_err();
    let BackupError::RestoreDestinationExists(found) = refused else {
        panic!("a destination that appeared in the race is refused by name: {refused:?}");
    };
    assert_eq!(found, destination);
    assert_absent(&destination);
    assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());

    let refused = restore_through(&taken.to, &destination, &mut || {}, &mut |_, _| {
        Err(std::io::Error::other("the disk went away"))
    })
    .unwrap_err();
    let BackupError::Io(error) = refused else {
        panic!("any other publish failure is its I/O error: {refused:?}");
    };
    assert_eq!(error.to_string(), "the disk went away");
    assert_absent(&destination);
    assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_snapshot_name_that_appears_before_the_publish_refuses_the_backup_as_not_empty() {
    let dir = tempfile::tempdir().unwrap();
    let (store, to) = seeded(dir.path());
    let refused = backup_through(
        &store,
        BackupOptions {
            to: &to,
            now: TAKEN_AT,
            projection: PROJECTION,
        },
        &mut |_, _| Err(std::io::ErrorKind::AlreadyExists.into()),
    )
    .unwrap_err();
    let BackupError::BackupDestinationNotEmpty(found) = refused else {
        panic!("a snapshot name that appeared in the race is refused by name: {refused:?}");
    };
    assert_eq!(found, to);
    assert_eq!(files_under(&to), Vec::<PathBuf>::new());
}

#[cfg(unix)]
#[test]
fn a_restore_whose_directory_cannot_be_synced_removes_what_it_published() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    // Written and searched, never listed: the publish lands, and opening
    // the directory to sync it is refused.
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o300)).unwrap();
    let destination = locked.join("restored.db");
    let refused = restore(&taken.to, &destination);
    let absent = !destination.exists();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    let refused = refused.unwrap_err();
    let BackupError::Io(error) = refused else {
        panic!("a directory that cannot be synced is its I/O error: {refused:?}");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(absent, "a refused restore left {}", destination.display());
    assert_eq!(files_under(&locked), Vec::<PathBuf>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn a_directory_whose_filesystem_answers_einval_is_not_suppressed_on_linux() {
    // On Linux, EINVAL from directory fsync (e.g. procfs) is NOT suppressed;
    // InvalidInput suppression is restricted strictly to macOS.
    let err = sync_dir(Path::new("/proc")).unwrap_err();
    assert!(matches!(
        err,
        BackupError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::InvalidInput
    ));
}

#[test]
fn a_bare_file_name_lives_in_the_current_directory() {
    assert_eq!(parent_of(Path::new("journal.db")), Path::new("."));
    assert_eq!(parent_of(Path::new("dir/journal.db")), Path::new("dir"));
}

#[test]
fn a_run_count_that_disagrees_with_the_boundary_is_refused_by_name() {
    let refused = refused_inventory(|inventory| inventory.boundary.runs += 1);
    let BackupError::CountsMismatch {
        found_runs,
        found_events,
        inventory_runs,
        inventory_events,
    } = refused
    else {
        panic!("a run count that disagrees with the boundary is refused by name: {refused:?}");
    };
    assert_eq!(
        (found_runs, found_events, inventory_runs, inventory_events),
        (3, 9, 4, 9)
    );
}

#[test]
fn a_head_seq_that_disagrees_with_the_boundary_is_refused_by_name() {
    let mut declared = None;
    let refused = refused_inventory(|inventory| {
        let head = &mut inventory.boundary.heads[0];
        head.seq += 1;
        declared = Some((head.run_id.clone(), head.seq, head.chain_head.clone()));
    });
    let (declared_run, declared_seq, declared_head) = declared.unwrap();
    let BackupError::HeadMismatch {
        run_id,
        found_seq,
        found_head,
        inventory_seq,
        inventory_head,
    } = refused
    else {
        panic!("a head seq that disagrees with the boundary is refused by name: {refused:?}");
    };
    assert_eq!(run_id, declared_run);
    // Only the seq moved: the chain head the snapshot found is the one
    // the boundary declares.
    assert_eq!((found_seq + 1, inventory_seq), (declared_seq, declared_seq));
    assert_eq!(
        (found_head.as_str(), inventory_head.as_str()),
        (declared_head.as_str(), declared_head.as_str())
    );
}

#[test]
fn a_boundary_missing_a_run_the_snapshot_holds_is_refused_by_name() {
    let refused = refused_inventory(|inventory| {
        inventory.boundary.heads.pop();
    });
    let BackupError::BoundaryRun { found, inventory } = refused else {
        panic!("a boundary missing a run is refused by name: {refused:?}");
    };
    assert_eq!((found.as_str(), inventory.as_str()), ("gamma", "<none>"));
}

#[test]
fn a_boundary_naming_a_run_the_snapshot_lacks_is_refused_by_name() {
    let refused = refused_inventory(|inventory| {
        inventory.boundary.heads.push(Head {
            run_id: "zulu".into(),
            seq: 1,
            chain_head: ZERO_HASH.into(),
        });
    });
    let BackupError::BoundaryRun { found, inventory } = refused else {
        panic!("a boundary naming an extra run is refused by name: {refused:?}");
    };
    assert_eq!((found.as_str(), inventory.as_str()), ("<none>", "zulu"));
}

#[test]
fn a_snapshot_whose_integrity_check_reports_problems_is_refused_with_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    // An index built empty and then declared whole: SQLite's pages are
    // sound, and `PRAGMA integrity_check` answers one row per problem.
    let refused = refused_edited_restore(dir.path(), &taken, |connection| {
        connection
            .execute_batch(
                "CREATE INDEX runs_probe ON runs(run_id) WHERE 0;
                 PRAGMA writable_schema = ON;
                 UPDATE sqlite_schema SET sql = 'CREATE INDEX runs_probe ON runs(run_id)'
                 WHERE name = 'runs_probe';
                 PRAGMA writable_schema = OFF;",
            )
            .unwrap();
    });
    let BackupError::Integrity { reported } = refused else {
        panic!("a snapshot failing integrity is refused by name: {refused:?}");
    };
    assert_eq!(
        reported,
        "wrong # of entries in index runs_probe; row 1 missing from index runs_probe; \
         row 2 missing from index runs_probe; row 3 missing from index runs_probe"
    );
}

#[test]
fn a_snapshot_whose_tables_are_not_the_journals_shape_is_refused_as_sqlites_error() {
    for (shape, ghost, said) in [
        (
            "ALTER TABLE runs RENAME TO runs_moved",
            false,
            "no such table: runs",
        ),
        (
            "ALTER TABLE events RENAME COLUMN run_id TO owner",
            false,
            "no such column: run_id",
        ),
        (
            "ALTER TABLE events RENAME COLUMN seq TO position",
            true,
            "no such column: seq",
        ),
        (
            "ALTER TABLE events RENAME COLUMN envelope TO body",
            false,
            "no such column: envelope",
        ),
    ] {
        let error = refused_shape(shape, ghost);
        assert!(error.contains(said), "{shape}: {error}");
    }
}

/// A snapshot whose stream is not what its metadata says (a FIFO reports no
/// bytes) is refused on what the copy read: an inventory that contradicts
/// the bytes is never published, though the digest names them. The writer
/// is joined under a deadline so a restore that refuses before opening the
/// source fails this test instead of leaving it blocked on `open(2)`.
/// A 0-byte FIFO at `journal.db` with NO writer must be refused immediately
/// via `O_NONBLOCK` + `fstat().is_file()` by both `restore` and `verify`
/// without blocking, and a regular snapshot longer than declared stops at
/// `inventory + 1` bytes with `SizeMismatch`.
#[cfg(unix)]
#[test]
fn a_fifo_snapshot_without_a_writer_and_oversized_snapshot_are_refused() {
    const DEADLINE: Duration = Duration::from_secs(10);

    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    let snapshot = taken.to.join(SNAPSHOT_FILE);
    let mut inventory = inventory_of(&taken);
    inventory.snapshot.bytes = 0;
    rewrite_inventory(&taken, &inventory);

    // Oversized regular snapshot stops after reading inventory + 1 bytes.
    let over_dest = absent_destination(dir.path());
    let over_err = restore(&taken.to, &over_dest).unwrap_err();
    assert!(
        matches!(
            over_err,
            BackupError::SizeMismatch {
                found: 1,
                inventory: 0
            }
        ),
        "{over_err:?}"
    );
    assert_absent(&over_dest);

    // 0-byte FIFO with NO writer never blocks open(2) in restore or verify.
    std::fs::remove_file(&snapshot).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&snapshot).status();
    assert!(made.unwrap().success(), "mkfifo {}", snapshot.display());
    let (answered, heard) = mpsc::channel();
    let asked = taken.to.clone();
    let dest = absent_destination(dir.path());
    let dest_for_thread = dest.clone();
    let worker = std::thread::spawn(move || {
        let r = restore(&asked, &dest_for_thread);
        let v = verify(&asked);
        let _ = answered.send((r, v));
    });
    let (r_res, v_res) = heard
        .recv_timeout(DEADLINE)
        .expect("restore/verify blocked on a 0-byte FIFO without a writer");
    worker.join().unwrap();
    assert!(
        matches!(r_res, Err(BackupError::NotRegularFile(ref p)) if p == &snapshot),
        "{r_res:?}"
    );
    assert!(
        matches!(v_res, Err(BackupError::NotRegularFile(ref p)) if p == &snapshot),
        "{v_res:?}"
    );
    assert_absent(&dest);
    assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());
}

/// The child half of [`a_snapshot_that_is_a_link_to_dev_zero_is_refused_after_one_byte`].
/// The parent hands it the prepared backup through the environment, and
/// the child runs under a file-size limit, so a regression that drops the
/// copy's bound dies at a few kilobytes instead of filling the disk.
#[cfg(unix)]
const DEV_ZERO_CHILD_TEST: &str =
    "backup::tests::edges::a_snapshot_that_is_a_link_to_dev_zero_is_refused_after_one_byte";
#[cfg(unix)]
const DEV_ZERO_BACKUP: &str = "BROKKR_DEV_ZERO_BACKUP";
#[cfg(unix)]
const DEV_ZERO_DESTINATION: &str = "BROKKR_DEV_ZERO_DESTINATION";

/// A snapshot that is a link to `/dev/zero` reports no bytes, so it passes
/// the metadata check against an inventory that says 0. The copy reads one
/// byte past the inventory and refuses: the destination is absent and no
/// temporary remains. The restore runs in a child under `ulimit -f 64` so
/// the test's own removal control cannot fill the disk or hang; the child
/// writes any instrumented profile to `/dev/null`, so the file-size limit
/// kills only a regression, never a passing child at its exit.
#[cfg(unix)]
#[test]
fn a_snapshot_that_is_a_link_to_dev_zero_is_refused_after_one_byte() {
    if let Some(backup) = std::env::var_os(DEV_ZERO_BACKUP) {
        let backup = PathBuf::from(backup);
        let destination = PathBuf::from(
            std::env::var_os(DEV_ZERO_DESTINATION).expect("the child names its destination"),
        );
        let refused = restore(&backup, &destination).unwrap_err();
        assert!(
            matches!(
                refused,
                BackupError::SymlinkNotAllowed(ref p) if p == &backup.join(SNAPSHOT_FILE)
            ),
            "{refused:?}"
        );
        assert_refused_without_trace(&backup, &destination);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());
    let snapshot = taken.to.join(SNAPSHOT_FILE);
    std::fs::remove_file(&snapshot).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &snapshot).unwrap();
    let mut inventory = inventory_of(&taken);
    inventory.snapshot.bytes = 0;
    rewrite_inventory(&taken, &inventory);
    let destination = absent_destination(dir.path());
    let output = child_under(
        "ulimit -f 64",
        DEV_ZERO_CHILD_TEST,
        &[
            (DEV_ZERO_BACKUP, taken.to.as_os_str()),
            (DEV_ZERO_DESTINATION, destination.as_os_str()),
        ],
    );
    assert_child_passed(&output, "the /dev/zero restore");
}

#[test]
fn verify_streams_snapshot_and_enforces_v2_orders_schema_and_file_checks() {
    let temp = tempfile::tempdir().unwrap();
    let (_, took) = completed(temp.path());
    let place = took.to.clone();
    let verified = verify(&place).unwrap();
    assert_eq!(verified, took);

    // Missing schemas.orders in v2 inventory is refused.
    let missing_orders = temp.path().join("missing-orders");
    std::fs::create_dir_all(&missing_orders).unwrap();
    std::fs::copy(
        place.join(SNAPSHOT_FILE),
        missing_orders.join(SNAPSHOT_FILE),
    )
    .unwrap();
    let mut raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(place.join(INVENTORY_FILE)).unwrap()).unwrap();
    raw["schemas"].as_object_mut().unwrap().remove("orders");
    std::fs::write(
        missing_orders.join(INVENTORY_FILE),
        serde_json::to_vec_pretty(&raw).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        verify(&missing_orders),
        Err(BackupError::InvalidInventory { .. })
    ));

    // Missing snapshot is refused by name.
    let no_snap = temp.path().join("no-snap");
    std::fs::create_dir_all(&no_snap).unwrap();
    std::fs::copy(place.join(INVENTORY_FILE), no_snap.join(INVENTORY_FILE)).unwrap();
    assert!(matches!(
        verify(&no_snap),
        Err(BackupError::MissingSnapshot(_))
    ));

    // Non-regular snapshot (directory) is refused without blocking in both verify and restore.
    let dir_snap = temp.path().join("dir-snap");
    std::fs::create_dir_all(dir_snap.join(SNAPSHOT_FILE)).unwrap();
    std::fs::copy(place.join(INVENTORY_FILE), dir_snap.join(INVENTORY_FILE)).unwrap();
    assert!(matches!(
        verify(&dir_snap),
        Err(BackupError::NotRegularFile(ref p)) if p == &dir_snap.join(SNAPSHOT_FILE)
    ));
    assert!(matches!(
        restore(&dir_snap, &temp.path().join("dir-snap-out.db")),
        Err(BackupError::NotRegularFile(ref p)) if p == &dir_snap.join(SNAPSHOT_FILE)
    ));
}

#[test]
fn verify_and_restore_use_private_0700_dir_and_refuse_symlinks_and_tampering() {
    let temp = tempfile::tempdir().unwrap();
    let (store, place) = seeded(temp.path());
    backup(
        &store,
        BackupOptions {
            to: &place,
            now: TAKEN_AT,
            projection: PROJECTION,
        },
    )
    .unwrap();

    // Prove `verify()` itself stages into a private owner-only 0700 directory
    // with a 0600 snapshot copy and cleans it up on drop.
    {
        use std::os::unix::fs::PermissionsExt;
        let mut observed_dir: Option<PathBuf> = None;
        let (verified, _) = verify_with(&place, &mut |copy_path| {
            let dir_path = copy_path.parent().unwrap().to_path_buf();
            let dir_mode = std::fs::symlink_metadata(&dir_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "verify temp dir must be private 0700");
            let file_mode = std::fs::symlink_metadata(copy_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "staged snapshot copy must be 0600");
            observed_dir = Some(dir_path);
        })
        .unwrap();
        assert_eq!(verified.to, place);
        let dir_path = observed_dir.expect("verify_with must invoke inspect_stage");
        assert!(
            !dir_path.exists(),
            "verify temp dir must be cleaned up on drop"
        );
    }

    // Unreadable snapshot returns its io error (not MissingSnapshot), guarded
    // against root / CAP_DAC_OVERRIDE.
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = temp.path().join("unreadable-snap");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::copy(place.join(INVENTORY_FILE), locked.join(INVENTORY_FILE)).unwrap();
        let locked_snap = locked.join(SNAPSHOT_FILE);
        std::fs::copy(place.join(SNAPSHOT_FILE), &locked_snap).unwrap();
        std::fs::set_permissions(&locked_snap, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = std::fs::File::open(&locked_snap).is_err();
        let res = verify(&locked);
        std::fs::set_permissions(&locked_snap, std::fs::Permissions::from_mode(0o600)).unwrap();
        if unreadable {
            assert!(matches!(res, Err(BackupError::Io(_))), "{res:?}");
        }
    }

    // Symlinked journal.db and symlinked inventory.json are refused by both verify() and restore().
    {
        let sym_snap = temp.path().join("symlink-snap");
        std::fs::create_dir_all(&sym_snap).unwrap();
        std::fs::copy(place.join(INVENTORY_FILE), sym_snap.join(INVENTORY_FILE)).unwrap();
        std::os::unix::fs::symlink(place.join(SNAPSHOT_FILE), sym_snap.join(SNAPSHOT_FILE))
            .unwrap();
        assert!(matches!(
            verify(&sym_snap),
            Err(BackupError::SymlinkNotAllowed(ref p)) if p == &sym_snap.join(SNAPSHOT_FILE)
        ));
        assert!(matches!(
            restore(&sym_snap, &temp.path().join("sym-snap-out.db")),
            Err(BackupError::SymlinkNotAllowed(ref p)) if p == &sym_snap.join(SNAPSHOT_FILE)
        ));

        let sym_inv = temp.path().join("symlink-inv");
        std::fs::create_dir_all(&sym_inv).unwrap();
        std::os::unix::fs::symlink(place.join(INVENTORY_FILE), sym_inv.join(INVENTORY_FILE))
            .unwrap();
        std::fs::copy(place.join(SNAPSHOT_FILE), sym_inv.join(SNAPSHOT_FILE)).unwrap();
        assert!(matches!(
            verify(&sym_inv),
            Err(BackupError::SymlinkNotAllowed(ref p)) if p == &sym_inv.join(INVENTORY_FILE)
        ));
        assert!(matches!(
            restore(&sym_inv, &temp.path().join("sym-inv-out.db")),
            Err(BackupError::SymlinkNotAllowed(ref p)) if p == &sym_inv.join(INVENTORY_FILE)
        ));
    }

    // Truncated snapshot returns SizeMismatch.
    let trunc = temp.path().join("trunc-snap");
    std::fs::create_dir_all(&trunc).unwrap();
    std::fs::copy(place.join(INVENTORY_FILE), trunc.join(INVENTORY_FILE)).unwrap();
    std::fs::write(trunc.join(SNAPSHOT_FILE), b"short").unwrap();
    assert!(matches!(
        verify(&trunc),
        Err(BackupError::SizeMismatch { found: 5, .. })
    ));

    // Tampered snapshot byte returns ChecksumMismatch.
    let tampered = temp.path().join("tampered-snap");
    std::fs::create_dir_all(&tampered).unwrap();
    std::fs::copy(place.join(INVENTORY_FILE), tampered.join(INVENTORY_FILE)).unwrap();
    let mut bytes = std::fs::read(place.join(SNAPSHOT_FILE)).unwrap();
    bytes[0] ^= 0xff;
    std::fs::write(tampered.join(SNAPSHOT_FILE), bytes).unwrap();
    assert!(matches!(
        verify(&tampered),
        Err(BackupError::ChecksumMismatch { .. })
    ));
}

#[test]
fn restore_returning_and_with_inventory_bytes_verify_single_copy() {
    let temp = tempfile::tempdir().unwrap();
    let (_, took) = completed(temp.path());
    let place = took.to.clone();
    let dest1 = temp.path().join("ret.db");
    let (r1, raw_inv) = crate::backup::restore_returning_inventory_bytes(&place, &dest1).unwrap();
    assert_eq!((r1.runs, r1.events), (took.runs, took.events));
    assert_eq!(raw_inv, std::fs::read(place.join(INVENTORY_FILE)).unwrap());

    let dest2 = temp.path().join("with-inv.db");
    let r2 =
        crate::backup::restore_with_inventory_bytes(&place.join(SNAPSHOT_FILE), &raw_inv, &dest2)
            .unwrap();
    assert_eq!((r2.runs, r2.events), (took.runs, took.events));

    // Byte-slice inventory parser enforces INVENTORY_MAX_BYTES directly.
    let mut oversized = raw_inv;
    oversized.resize(
        crate::backup::inventory::INVENTORY_MAX_BYTES as usize + 1,
        b' ',
    );
    let dest3 = temp.path().join("oversized-inv.db");
    let refused =
        crate::backup::restore_with_inventory_bytes(&place.join(SNAPSHOT_FILE), &oversized, &dest3)
            .unwrap_err();
    assert!(
        matches!(
            refused,
            BackupError::InventoryTooLarge {
                bound,
                ..
            } if bound == crate::backup::inventory::INVENTORY_MAX_BYTES
        ),
        "{refused:?}"
    );
    assert_absent(&dest3);
}

#[test]
fn restore_rechecks_sidecars_before_and_after_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (_, taken) = completed(dir.path());

    // 1. `<to>-wal` created during verification is refused before publishing `<to>`.
    let dest_before = dir.path().join("before-publish.db");
    let wal_before = PathBuf::from(format!("{}-wal", dest_before.display()));
    let mut published = false;
    let refused = restore_through(
        &taken.to,
        &dest_before,
        &mut || {
            std::fs::write(&wal_before, b"stale wal").unwrap();
        },
        &mut |temporary, final_path| {
            published = true;
            publish_noclobber(temporary, final_path)
        },
    )
    .unwrap_err();
    assert!(
        matches!(refused, BackupError::RestoreDestinationExists(ref p) if p == &wal_before),
        "{refused:?}"
    );
    assert!(!published, "publish must not run after concurrent <to>-wal");
    assert_absent(&dest_before);
    assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());

    // 2. `<to>-shm` appearing during publication triggers best-effort rollback of `<to>`.
    let dest_after = dir.path().join("after-publish.db");
    let shm_after = PathBuf::from(format!("{}-shm", dest_after.display()));
    let refused = restore_through(
        &taken.to,
        &dest_after,
        &mut || {},
        &mut |temporary, final_path| {
            publish_noclobber(temporary, final_path)?;
            std::fs::write(&shm_after, b"stale shm")?;
            Ok(())
        },
    )
    .unwrap_err();
    assert!(
        matches!(refused, BackupError::RestoreDestinationExists(ref p) if p == &shm_after),
        "{refused:?}"
    );
    assert_absent(&dest_after);
    assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());

    // 3. If a concurrent writer atomically replaces `<to>` with a different
    //    inode and writes `<to>-wal` before the post-publish sidecar check,
    //    rollback must leave the writer's database intact while still returning
    //    the sidecar refusal.
    #[cfg(unix)]
    {
        let dest_replaced = dir.path().join("replaced-after-publish.db");
        let replacement = dir.path().join("writer-replacement.db");
        let wal_replaced = PathBuf::from(format!("{}-wal", dest_replaced.display()));
        let writer_bytes = b"concurrent-writer-database";
        let refused = restore_through(
            &taken.to,
            &dest_replaced,
            &mut || {},
            &mut |temporary, final_path| {
                publish_noclobber(temporary, final_path)?;
                std::fs::write(&replacement, writer_bytes)?;
                std::fs::rename(&replacement, final_path)?;
                std::fs::write(&wal_replaced, b"writer wal")?;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(
            matches!(refused, BackupError::RestoreDestinationExists(ref p) if p == &wal_replaced),
            "{refused:?}"
        );
        assert_eq!(
            std::fs::read(&dest_replaced).unwrap(),
            writer_bytes,
            "rollback must not unlink a concurrent writer's replaced inode"
        );
        assert_eq!(temporaries_in(dir.path()), Vec::<PathBuf>::new());

        // Missing file identity fails closed and remove_if_same_file is a no-op.
        let absent = dir.path().join("absent-for-identity.db");
        assert!(crate::backup::file_identity(&absent).is_err());
        crate::backup::remove_if_same_file(&absent, (0, 0));
    }
}
