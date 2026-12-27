use super::*;
use std::os::unix::fs::PermissionsExt;

use super::super::budget::BudgetOwner;
use super::super::data::Scope;
use super::super::observe::{ContentRoot, Place};
use super::super::record::{ArmedEntry, RecordClass};
use super::super::WorktreeWatch;
use crate::hands::git::{GitEnvironment, GitPinTrust};

#[test]
fn slice_b_close_helpers_and_branches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // missing() on PermissionDenied (non-NotFound error).
    let locked_dir = root.join("locked");
    std::fs::create_dir(&locked_dir).unwrap();
    let inside_locked = locked_dir.join("child");
    std::fs::write(&inside_locked, "x").unwrap();
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(!missing(&inside_locked));
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Base manifest for testing is_git_root, lfs_first_add_allowed, Comparison::reached.
    let git_dir = root.join("gitdir");
    std::fs::create_dir(&git_dir).unwrap();
    let content_git = root.join("content_git");
    std::fs::create_dir(&content_git).unwrap();
    let non_git = root.join("non_git");
    std::fs::create_dir(&non_git).unwrap();

    let mut manifest =
        DirectionManifest::observe_with(&[git_dir.as_path()], &|p| std::fs::symlink_metadata(p))
            .unwrap();
    manifest.content_roots.push(ContentRoot {
        root: non_git.clone(),
        spelled: non_git.clone(),
        scope: Scope::Whole,
        owner: BudgetOwner::SharedConfig,
        phase: 0,
        repository: 0,
        is_root_git: false,
    });
    manifest.content_roots.push(ContentRoot {
        root: content_git.clone(),
        spelled: content_git.clone(),
        scope: Scope::Admin,
        owner: BudgetOwner::GitDir(content_git.clone()),
        phase: 0,
        repository: 0,
        is_root_git: true,
    });

    // is_git_root: false in git_roots, true via content_roots, false for non_git.
    assert!(is_git_root(&manifest, &git_dir));
    assert!(is_git_root(&manifest, &content_git));
    assert!(!is_git_root(&manifest, &non_git));

    // lfs_first_add_allowed: "/" (no parent), wrong name, non-git parent, already in entries.
    assert!(!lfs_first_add_allowed(&manifest, Path::new("/")));
    assert!(!lfs_first_add_allowed(&manifest, &git_dir.join("other")));
    assert!(!lfs_first_add_allowed(&manifest, &non_git.join("lfs")));
    let existing_lfs = git_dir.join("lfs");
    std::fs::create_dir_all(existing_lfs.join("objects")).unwrap();
    manifest.entries.insert(
        existing_lfs.clone(),
        ArmedEntry::new(
            Record::Present,
            0,
            BudgetOwner::GitDir(git_dir.clone()),
            0,
            0,
            RecordClass::Content,
            existing_lfs.clone(),
        ),
    );
    assert!(!lfs_first_add_allowed(&manifest, &existing_lfs));

    // gitfile_points_to: non-regular, unreadable regular, malformed regular.
    let admin = root.join("admin");
    std::fs::create_dir(&admin).unwrap();
    assert!(!gitfile_points_to(&admin, &admin));
    let bad_gitfile = root.join("bad_gitfile");
    std::fs::write(&bad_gitfile, "not a gitfile\n").unwrap();
    assert!(!gitfile_points_to(&bad_gitfile, &admin));
    std::fs::set_permissions(&bad_gitfile, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(!gitfile_points_to(&bad_gitfile, &admin));
    std::fs::set_permissions(&bad_gitfile, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn slice_b_close_reached_and_fresh_content_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git_dir = root.join("gitdir");
    std::fs::create_dir(&git_dir).unwrap();
    let mut manifest =
        DirectionManifest::observe_with(&[git_dir.as_path()], &|p| std::fs::symlink_metadata(p))
            .unwrap();

    // Comparison::reached with roots (both unchanged & changed root).
    let root_a = root.join("root_a");
    let root_b = root.join("root_b");
    let child_a = root_a.join("child");
    let child_b = root_b.join("child");
    std::fs::create_dir(&root_a).unwrap();
    std::fs::write(&child_a, "ok").unwrap();
    manifest.entries.insert(
        root_a.clone(),
        ArmedEntry::new(
            Record::Present,
            0,
            BudgetOwner::SharedConfig,
            0,
            0,
            RecordClass::Entry,
            root_a.clone(),
        ),
    );
    manifest.entries.insert(
        root_b.clone(),
        ArmedEntry::new(
            Record::Present,
            0,
            BudgetOwner::SharedConfig,
            0,
            0,
            RecordClass::Entry,
            root_b.clone(),
        ),
    );
    let prev = manifest.reaches.walk(Some(root_a.clone()));
    manifest.reaches.met(&child_a);
    manifest.reaches.walk(Some(root_b.clone()));
    manifest.reaches.met(&child_b);
    manifest.reaches.walk(prev);
    let mut cmp = Comparison {
        manifest: &manifest,
        compared: BTreeMap::new(),
    };
    assert!(cmp.reached(&child_a));
    assert!(!cmp.reached(&child_b));

    // fresh_content with PermissionDenied on a content root (non-NotFound symlink_metadata error).
    let denied_parent = root.join("denied_parent");
    std::fs::create_dir(&denied_parent).unwrap();
    let hidden_root = denied_parent.join("sub");
    std::fs::create_dir(&hidden_root).unwrap();
    let denied_manifest = DirectionManifest::observe_with(&[hidden_root.as_path()], &|p| {
        std::fs::symlink_metadata(p)
    })
    .unwrap();
    std::fs::set_permissions(&denied_parent, std::fs::Permissions::from_mode(0o000)).unwrap();
    let fresh = fresh_content(&denied_manifest);
    std::fs::set_permissions(&denied_parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!fresh.unwrap().unscanned.is_empty());
}

#[test]
fn slice_b_close_external_worktree_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // valid_external_worktree: worktree watch None, target in git_dir, target in common_dir,
    // and worktree_additions_allowed with extra file (!only_pointers).
    let wt_top = root.join("wt_top");
    let wt_git = root.join("wt_git");
    let wt_common = root.join("wt_common");
    let wt_admin = wt_common.join("worktrees/ext");
    std::fs::create_dir_all(&wt_top).unwrap();
    std::fs::create_dir_all(&wt_git).unwrap();
    std::fs::create_dir_all(&wt_admin).unwrap();
    std::fs::write(wt_admin.join("commondir"), "../..\n").unwrap();
    let ext_dotgit = root.join("ext_wt/.git");
    std::fs::create_dir_all(ext_dotgit.parent().unwrap()).unwrap();
    std::fs::write(&ext_dotgit, format!("gitdir: {}\n", wt_admin.display())).unwrap();
    std::fs::write(
        wt_admin.join("gitdir"),
        format!("{}\n", ext_dotgit.display()),
    )
    .unwrap();

    let mut denied_manifest =
        DirectionManifest::observe_with(&[wt_common.as_path()], &|p| std::fs::symlink_metadata(p))
            .unwrap();
    // worktree: None -> valid_external_worktree returns true.
    denied_manifest.worktree = None;
    denied_manifest.git_roots = vec![wt_common.clone()];
    assert!(valid_external_worktree(
        &denied_manifest,
        &wt_common,
        &wt_admin
    ));

    // worktree: Some -> target inside git_dir or common_dir returns false.
    denied_manifest.worktree = Some(WorktreeWatch {
        worktree: wt_top.clone(),
        git_dir: wt_git.clone(),
        common_dir: wt_common.clone(),
        trust: GitPinTrust::Namespace,
        git: GitEnvironment::capture(),
    });
    let in_git = wt_git.join(".git");
    std::fs::write(&in_git, format!("gitdir: {}\n", wt_admin.display())).unwrap();
    std::fs::write(wt_admin.join("gitdir"), format!("{}\n", in_git.display())).unwrap();
    assert!(!valid_external_worktree(
        &denied_manifest,
        &wt_common,
        &wt_admin
    ));

    let in_common = wt_common.join(".git");
    std::fs::write(&in_common, format!("gitdir: {}\n", wt_admin.display())).unwrap();
    std::fs::write(
        wt_admin.join("gitdir"),
        format!("{}\n", in_common.display()),
    )
    .unwrap();
    assert!(!valid_external_worktree(
        &denied_manifest,
        &wt_common,
        &wt_admin
    ));

    // Restore valid external gitdir, then test worktree_additions_allowed with an extra file.
    std::fs::write(
        wt_admin.join("gitdir"),
        format!("{}\n", ext_dotgit.display()),
    )
    .unwrap();
    let mut additions = BTreeMap::new();
    let place = Place::new(0, 0, RecordClass::Content);
    for p in [
        wt_admin.clone(),
        wt_admin.join("commondir"),
        wt_admin.join("gitdir"),
        wt_admin.join("extra"),
    ] {
        additions.insert(
            p.clone(),
            ArmedEntry::new(
                Record::Present,
                0,
                BudgetOwner::GitDir(wt_common.clone()),
                place.phase,
                place.repository,
                place.class,
                p,
            ),
        );
    }
    let allowed = worktree_additions_allowed(&denied_manifest, &additions);
    assert!(allowed.is_empty());
}
