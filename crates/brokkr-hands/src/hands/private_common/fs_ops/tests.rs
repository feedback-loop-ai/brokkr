use std::fs;
use std::os::unix::fs::symlink;

use super::*;

fn identity(path: &Path) -> (u64, u64) {
    let meta = fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

struct Staging {
    root: tempfile::TempDir,
    store: PathBuf,
    common: PathBuf,
}

impl Staging {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join("store");
        let common = root.path().join("common");
        fs::create_dir(&store).unwrap();
        Self {
            root,
            store,
            common,
        }
    }

    fn open_with(
        &self,
        open_dir: impl FnOnce(&Path) -> rustix::io::Result<OwnedFd>,
    ) -> Result<OwnedFd, CleanupReason> {
        verify_and_open_dir_with(&self.store, identity(&self.store), &self.common, open_dir)
    }

    fn read_ref(&self, reference: &str) -> Option<String> {
        read_private_ref(&self.store, identity(&self.store), &self.common, reference)
    }
}

#[test]
fn rejects_a_different_directory_opened_under_the_same_name() {
    let stage = Staging::new();
    let expected = identity(&stage.store);

    let reason = stage
        .open_with(|path| {
            fs::rename(path, stage.root.path().join("original")).unwrap();
            fs::create_dir(path).unwrap();
            open_verified_dir(path)
        })
        .unwrap_err();

    assert_eq!(
        reason,
        CleanupReason::IdentityChanged {
            expected,
            found: identity(&stage.store),
        }
    );
}

#[test]
fn refuses_a_symlink_substituted_at_open_without_widening_its_target() {
    let stage = Staging::new();
    fs::create_dir(&stage.common).unwrap();
    fs::set_permissions(&stage.common, fs::Permissions::from_mode(0o500)).unwrap();
    let reason = stage
        .open_with(|path| {
            fs::rename(path, stage.root.path().join("original")).unwrap();
            symlink(&stage.common, path).unwrap();
            open_verified_dir(path)
        })
        .unwrap_err();

    assert_eq!(reason, CleanupReason::NotADirectory);
    assert_eq!(
        fs::metadata(&stage.common).unwrap().permissions().mode() & 0o777,
        0o500
    );
    fs::set_permissions(&stage.common, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn reports_when_the_verified_directory_disappears_before_open() {
    let stage = Staging::new();
    let reason = stage
        .open_with(|path| {
            fs::remove_dir(path).unwrap();
            open_verified_dir(path)
        })
        .unwrap_err();
    assert_eq!(
        reason,
        CleanupReason::Io(rustix::io::Errno::NOENT.to_string())
    );
}

#[test]
fn private_ref_reads_packed_refs_after_a_symref_and_rejects_a_cycle() {
    let stage = Staging::new();
    let direct = stage.store.join("refs/heads");
    fs::create_dir_all(&direct).unwrap();
    let oid = "a".repeat(64);
    fs::write(direct.join("alias"), "ref: refs/heads/packed\n").unwrap();
    fs::write(direct.join("loop"), "ref: refs/heads/loop\n").unwrap();
    fs::write(
        stage.store.join("packed-refs"),
        format!(
            concat!(
                "# pack-refs with: peeled\n",
                "^{oid}\nmalformed\n{oid} refs/heads/other\n",
                "A000000000000000000000000000000000000000 refs/heads/packed\n",
                "{oid} refs/heads/packed\n",
            ),
            oid = oid,
        ),
    )
    .unwrap();

    assert_eq!(stage.read_ref("refs/heads/alias"), Some(oid));
    assert_eq!(stage.read_ref("refs/heads/loop"), None);
    assert_eq!(stage.read_ref("refs/heads/missing"), None);
}

#[test]
fn private_ref_does_not_read_an_oid_through_parent_traversal() {
    let stage = Staging::new();
    fs::write(stage.store.join("HEAD"), "ref: ../outside\n").unwrap();
    fs::write(stage.root.path().join("outside"), "b".repeat(40)).unwrap();
    assert_eq!(stage.read_ref("HEAD"), None);
}

fn errno(err: &std::io::Error) -> Option<rustix::io::Errno> {
    rustix::io::Errno::from_io_error(err)
}

fn os_text(code: rustix::io::Errno) -> String {
    std::io::Error::from(code).to_string()
}

fn open_dir_fd(path: &Path) -> OwnedFd {
    open_verified_dir(path).unwrap()
}

#[test]
fn a_symlink_or_a_file_opened_as_the_store_reads_as_not_a_directory() {
    let stage = Staging::new();
    for refused in [rustix::io::Errno::LOOP, rustix::io::Errno::NOTDIR] {
        assert_eq!(
            stage.open_with(|_| Err(refused)).unwrap_err(),
            CleanupReason::NotADirectory
        );
    }
}

#[test]
fn an_entry_reads_as_its_type_as_gone_or_as_the_lookup_that_failed() {
    let stage = Staging::new();
    fs::write(stage.store.join("file"), "x").unwrap();
    symlink("file", stage.store.join("link")).unwrap();
    let fd = open_dir_fd(&stage.store);

    let read = |name: &str| entry_type_at(fd.as_fd(), OsStr::new(name));
    assert_eq!(read("file").unwrap(), Some(FileType::RegularFile));
    assert_eq!(read("link").unwrap(), Some(FileType::Symlink));
    assert_eq!(read("gone").unwrap(), None);
    let failed = read("file/child").unwrap_err();
    assert_eq!(errno(&failed), Some(rustix::io::Errno::NOTDIR));
}

#[test]
fn a_store_whose_refs_is_a_file_refuses_reclaim() {
    let stage = Staging::new();
    fs::write(stage.store.join("refs"), "not a directory").unwrap();
    let refused = reclaim_store_dir(
        &stage.store,
        identity(&stage.store),
        &stage.common,
        "alternates\n",
        "ref: refs/heads/main\n",
    )
    .unwrap_err();
    assert_eq!(
        refused,
        StoreError::Reclaim(os_text(rustix::io::Errno::NOTDIR))
    );
}

/// A FIFO the box planted as `packed-refs` or as a loose ref under `refs`
/// is gone after reclaim, so the trusted `git` that reads the store next
/// never blocks opening it; a regular loose ref stays.
#[test]
fn reclaim_removes_fifos_the_box_planted_among_the_refs() {
    let stage = Staging::new();
    fs::create_dir_all(stage.store.join("refs/heads")).unwrap();
    let oid = "a".repeat(40);
    fs::write(stage.store.join("refs/heads/kept"), &oid).unwrap();
    for planted in ["packed-refs", "refs/heads/fifo"] {
        let made = std::process::Command::new("mkfifo")
            .arg(stage.store.join(planted))
            .status()
            .unwrap();
        assert!(made.success(), "mkfifo {planted}");
    }

    reclaim_store_dir(
        &stage.store,
        identity(&stage.store),
        &stage.common,
        "alternates\n",
        "ref: refs/heads/kept\n",
    )
    .unwrap();

    for planted in ["packed-refs", "refs/heads/fifo"] {
        let gone = fs::symlink_metadata(stage.store.join(planted)).unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound, "{planted}");
    }
    assert_eq!(
        fs::read_to_string(stage.store.join("refs/heads/kept")).unwrap(),
        oid
    );
}

#[test]
fn each_step_reports_the_permission_the_kernel_refused() {
    let stage = Staging::new();
    fs::write(stage.store.join("held"), "x").unwrap();
    let fd = open_dir_fd(&stage.store);
    fs::set_permissions(&stage.store, fs::Permissions::from_mode(0o500)).unwrap();
    let denied = Some(rustix::io::Errno::ACCESS);
    let made = ensure_dir_at(fd.as_fd(), OsStr::new("new")).map(drop);
    let written = write_file_at(fd.as_fd(), OsStr::new("new"), b"x");
    let unlinked = unlink_ignore_noent(fd.as_fd(), OsStr::new("held"), AtFlags::empty());
    fs::set_permissions(&stage.store, fs::Permissions::from_mode(0o000)).unwrap();
    let listed = read_dir_names(fd.as_fd()).map(drop);
    fs::set_permissions(&stage.store, fs::Permissions::from_mode(0o700)).unwrap();

    for refused in [made, written, unlinked, listed] {
        assert_eq!(errno(&refused.unwrap_err()), denied);
    }
}

#[test]
fn reading_an_optional_file_refuses_a_directory_and_skips_an_absent_one() {
    let stage = Staging::new();
    assert_eq!(
        read_optional_file_nofollow(&stage.store).unwrap_err(),
        StoreError::Staging(format!("{} is not a regular file", stage.store.display()))
    );

    let copied = stage.root.path().join("copied");
    copy_file_nofollow(&stage.store.join("absent"), &copied).unwrap();
    assert!(!copied.exists());
}

#[test]
fn copies_skip_cur_dir_components_and_an_empty_ref_name() {
    let stage = Staging::new();
    fs::create_dir_all(stage.store.join("info")).unwrap();
    fs::create_dir_all(stage.store.join("refs/heads")).unwrap();
    fs::write(stage.store.join("info/exclude"), "*.tmp\n").unwrap();
    fs::write(stage.store.join("refs/heads/main"), "a\n").unwrap();
    let to = stage.root.path().join("to");

    copy_rel_tree_checked(&stage.store, Path::new("./info"), &to.join("info"), &[]).unwrap();
    copy_loose_ref_checked(&stage.store, &to, "./refs/heads/main").unwrap();
    copy_loose_ref_checked(&stage.store, &to, "").unwrap();

    assert_eq!(
        fs::read_to_string(to.join("info/exclude")).unwrap(),
        "*.tmp\n"
    );
    assert_eq!(
        fs::read_to_string(to.join("refs/heads/main")).unwrap(),
        "a\n"
    );
    let mut names: Vec<_> = fs::read_dir(&to)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["info", "refs"]);
}

#[test]
fn writing_to_an_empty_destination_reports_the_failed_write() {
    assert_eq!(
        write_regular_bytes(Path::new(""), b"x".to_vec()).unwrap_err(),
        StoreError::Staging(os_text(rustix::io::Errno::NOENT))
    );
}

#[test]
fn an_oid_is_forty_or_sixty_four_lowercase_hex_digits() {
    for (value, valid) in [
        ("a".repeat(40), true),
        ("0".repeat(64), true),
        ("a".repeat(41), false),
        ("A".repeat(40), false),
        ("g".repeat(40), false),
        (String::new(), false),
    ] {
        assert_eq!(valid_oid(&value), valid, "{value}");
    }
}
