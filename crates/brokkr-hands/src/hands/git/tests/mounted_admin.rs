use super::super::pins::linked_common_dir_with;
use super::*;

/// A linked worktree whose `commondir` names a second store holding a
/// `worktrees/wt` of its own, as a private common store's box writes it.
struct Shown {
    _root: tempfile::TempDir,
    worktree: PathBuf,
    admin: PathBuf,
    store: PathBuf,
}

fn shown() -> Shown {
    let root = tempfile::tempdir().unwrap();
    let top = root.path().canonicalize().unwrap();
    let (worktree, common, store) = (top.join("wt"), top.join("common"), top.join("store"));
    let admin = common.join("worktrees/wt");
    for dir in [&worktree, &admin, &store.join("worktrees/wt")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let line = |path: &Path| format!("{}\n", path.display());
    std::fs::write(worktree.join(".git"), format!("gitdir: {}", line(&admin))).unwrap();
    std::fs::write(admin.join("gitdir"), line(&worktree.join(".git"))).unwrap();
    std::fs::write(admin.join("commondir"), line(&store)).unwrap();
    Shown {
        _root: root,
        worktree,
        admin,
        store,
    }
}

fn refused(shown: &Shown) {
    assert_eq!(
        expected_git_dirs(&shown.worktree).unwrap_err(),
        GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&shown.admin.join("commondir")).unwrap()
        }
    );
}

/// A box with a private common store shows one administrative directory at
/// two paths, and it is a linked worktree's there too (decision 0138). Two
/// directories that only share the layout are not one. Mutation: the
/// identities not compared, or a mount never recognized.
#[test]
fn an_admin_directory_a_mount_shows_in_the_named_store_is_a_linked_worktrees() {
    let shown = shown();
    let seen = |identity: &dyn Fn(&Path) -> Option<(u64, u64)>| {
        linked_common_dir_with(&shown.admin, identity)
    };
    assert_eq!(seen(&|_| Some((1, 2))), Some(shown.store.clone()));
    let apart = |dir: &Path| Some((1, u64::from(dir == shown.admin)));
    assert_eq!(seen(&apart), None);
    assert_eq!(seen(&|_| None), None, "nothing read is no identity");
    refused(&shown);
}

/// What a seat can write without a mount, a symlink at either component of
/// the named store's path, reaches the administrative directory and is
/// refused. Mutation: the canonical path not compared.
#[test]
fn a_symlink_to_the_admin_directory_does_not_make_the_named_store_common() {
    for linked in ["worktrees", "worktrees/wt"] {
        let shown = shown();
        let link = shown.store.join(linked);
        std::fs::remove_dir_all(&link).unwrap();
        let common = shown.admin.ancestors().nth(2).unwrap();
        std::os::unix::fs::symlink(common.join(linked), &link).unwrap();
        assert_eq!(
            std::fs::canonicalize(shown.store.join("worktrees/wt")).unwrap(),
            shown.admin
        );
        refused(&shown);
        assert_eq!(
            linked_common_dir_with(&shown.admin, |_| Some((1, 2))),
            None,
            "{linked}"
        );
    }
}
