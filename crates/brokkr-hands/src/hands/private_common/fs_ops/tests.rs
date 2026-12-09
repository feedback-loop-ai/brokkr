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
