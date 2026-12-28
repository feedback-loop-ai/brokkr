use std::os::unix::fs::{symlink, PermissionsExt};

use super::*;
use crate::hands::{seal, GitFacts};

fn seal_work(
    home: &Path,
    work: &Path,
    git_dir: Option<PathBuf>,
    common_dir: Option<PathBuf>,
) -> Sealed {
    let facts = GitFacts {
        git_dir,
        common_dir,
        identity: Vec::new(),
    };
    seal(&HandsSpec::default(), home, work, &facts, None)
}

#[test]
fn helpers_cover_curdir_relative_hooks_path_exists_and_link_paths() {
    assert!(real_directory_without_symlinks(Path::new(".")));

    let mut ns = Namespace::open(Profile::Workspace, false);
    let before = ns.argv.len();
    mount_hooks_if_real(&mut ns, Path::new("relative/hooks"), "/tmp/hooks");
    assert_eq!(ns.argv.len(), before);

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let regular = dir.path().join("file");
    std::fs::write(&regular, "x").unwrap();
    assert!(path_exists(&regular.join("child")).is_err());

    assert!(present_in(&[], Path::new("/unopened")));

    let workdir = dir.path().join("work");
    std::fs::create_dir_all(&workdir).unwrap();
    let sealed = seal_work(&home, &workdir, None, None);
    let inside = sealed.worktree_path().join("sub/dir");
    assert_eq!(
        box_path_of(&sealed, Path::new("/box/work"), &inside),
        PathBuf::from("/box/work/sub/dir")
    );

    let missing_parent = dir.path().join("no-such-parent/link");
    assert_eq!(canonical_link_path(&missing_parent), missing_parent);
    assert_eq!(canonical_link_path(Path::new("/")), PathBuf::from("/"));
}

#[test]
fn git_entry_mounts_covers_permission_error_unsealed_gitfile_and_vanished_dir() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();

    // 1. PermissionDenied on worktree/.git metadata.
    let locked_work = dir.path().join("locked");
    std::fs::create_dir_all(&locked_work).unwrap();
    let sealed_locked = seal_work(&home, &locked_work, None, None);
    std::fs::set_permissions(&locked_work, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut ns = Namespace::open(Profile::Workspace, false);
    let mut extra = Vec::new();
    let err = git_entry_mounts(&mut ns, &sealed_locked, &locked_work, &mut extra);
    std::fs::set_permissions(&locked_work, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(err.is_err());

    // 2. Regular .git file when sealed.git() is None.
    let unsealed_work = dir.path().join("unsealed");
    std::fs::create_dir_all(&unsealed_work).unwrap();
    std::fs::write(unsealed_work.join(".git"), "not a valid gitdir\n").unwrap();
    let sealed_none = seal_work(&home, &unsealed_work, None, None);
    assert!(sealed_none.git().is_none());
    let mut ns = Namespace::open(Profile::Workspace, false);
    let mut extra = Vec::new();
    git_entry_mounts(&mut ns, &sealed_none, &unsealed_work, &mut extra).unwrap();
    assert_eq!(extra.len(), 1);

    // 3. In-worktree gitdir replaced with a non-directory before git_entry_mounts.
    let repo = dir.path().join("sep-repo");
    let in_tree_git = repo.join("meta/gitdir");
    std::fs::create_dir_all(&in_tree_git).unwrap();
    std::fs::write(repo.join(".git"), "gitdir: meta/gitdir\n").unwrap();
    let canonical_git = std::fs::canonicalize(&in_tree_git).unwrap();
    let sealed_sep = seal_work(
        &home,
        &repo,
        Some(canonical_git.clone()),
        Some(canonical_git),
    );
    assert!(sealed_sep.git().is_some());
    std::fs::remove_dir_all(&in_tree_git).unwrap();
    std::fs::write(&in_tree_git, "replaced").unwrap();
    let mut ns = Namespace::open(Profile::Workspace, false);
    let mut extra = Vec::new();
    git_entry_mounts(&mut ns, &sealed_sep, &repo, &mut extra).unwrap();
    assert_eq!(extra.len(), 1);
}

#[test]
fn refuse_store_links_and_alternates_cover_edge_branches() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let workdir = dir.path().join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&workdir).unwrap();
    let sealed = seal_work(&home, &workdir, None, None);

    // refuse_store_links: ENOTDIR when dir entry is a regular file.
    let regular = dir.path().join("regular");
    std::fs::write(&regular, "x").unwrap();
    let ns = Namespace::open(Profile::Workspace, false);
    assert!(refuse_store_links(&[regular.as_path()], &ns, &sealed, &workdir, &[]).is_err());

    // refuse_store_links: dangling symlink and symlink to regular file are skipped.
    let git_dir = dir.path().join("git-links");
    std::fs::create_dir_all(&git_dir).unwrap();
    symlink(dir.path().join("no-such-target"), git_dir.join("objects")).unwrap();
    symlink(&regular, git_dir.join("refs")).unwrap();
    refuse_store_links(&[git_dir.as_path()], &ns, &sealed, &workdir, &[]).unwrap();

    // refuse_store_links: symlink to a directory that IS shown in namespace succeeds.
    let shown_dir = dir.path().join("shown-objects");
    std::fs::create_dir_all(&shown_dir).unwrap();
    let shown_canonical = std::fs::canonicalize(&shown_dir).unwrap();
    std::fs::remove_file(git_dir.join("objects")).unwrap();
    symlink(&shown_canonical, git_dir.join("objects")).unwrap();
    let mut ns_shown = Namespace::open(Profile::Workspace, false);
    ns_shown.mount_in_place(Mount::RoBind, &shown_canonical);
    refuse_store_links(&[git_dir.as_path()], &ns_shown, &sealed, &workdir, &[]).unwrap();

    // refuse_alternates_not_shown: read_regular_bounded error when objects/info is a regular file.
    let bad_objects = dir.path().join("bad-objects");
    std::fs::create_dir_all(&bad_objects).unwrap();
    std::fs::write(bad_objects.join("info"), "not a dir").unwrap();
    assert!(refuse_alternates_not_shown(vec![bad_objects], &ns, &sealed, &workdir, &[]).is_err());

    // refuse_alternates_not_shown: malformed quote, empty quoted string, nonexistent, non-dir.
    let alt_objects = dir.path().join("alt-objects");
    std::fs::create_dir_all(alt_objects.join("info")).unwrap();
    let alt_content = format!(
        "# comment\n\n\"unterminated\n\"\"\n{}\n{}\n",
        dir.path().join("does-not-exist").display(),
        regular.display()
    );
    std::fs::write(alt_objects.join("info/alternates"), alt_content).unwrap();
    refuse_alternates_not_shown(vec![alt_objects], &ns, &sealed, &workdir, &[]).unwrap();

    // refuse_commondir_in_primary: non-PrimaryCommonDir error (permission denied on dir).
    let locked_git = dir.path().join("locked-git");
    std::fs::create_dir_all(&locked_git).unwrap();
    std::fs::set_permissions(&locked_git, std::fs::Permissions::from_mode(0o000)).unwrap();
    let commondir_err = refuse_commondir_in_primary(&locked_git);
    std::fs::set_permissions(&locked_git, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(commondir_err.is_err());
}
