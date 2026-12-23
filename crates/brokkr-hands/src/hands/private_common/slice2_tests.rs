//! Decision 0138 Ruling 7 (Slice 2 / #851) tests: strict linked-worktree
//! fail-closed validation, isolated per-worktree staging, hostile git
//! commands, run-scoped `refs/forge/*` anchor CAS promotion, and
//! inode-checked safe cleanup.

use super::fs_ops::safe_remove_dir;
use super::promote::promote_seat_commits_with;
use super::scope::worktree_name;
use super::store::{
    is_run_anchor_ref, is_valid_run_id, keep_store_unsettled, BranchPolicy, StageOptions,
};
use super::tests::{git_cmd, run_checked, scope_of};
use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) fn git_ok(cwd: &Path, args: &[&str]) -> String {
    run_checked(git_cmd(cwd, args).output().unwrap(), args)
}

pub(crate) fn run_in_private_wt(wt: &Path, wt_store: &Path, args: &[&str]) -> String {
    let out = git_cmd(wt, args)
        .env("GIT_DIR", wt_store)
        .env("GIT_WORK_TREE", wt)
        .output()
        .unwrap();
    run_checked(out, args)
}

pub(crate) fn commit_in_private_wt(wt: &Path, wt_store: &Path, file: &str, msg: &str) {
    std::fs::write(wt.join(file), format!("{msg}\n")).unwrap();
    run_in_private_wt(wt, wt_store, &["add", file]);
    run_in_private_wt(wt, wt_store, &["commit", "-q", "-m", msg]);
}

pub(crate) struct LinkedPair {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) root: PathBuf,
    pub(crate) main: PathBuf,
    pub(crate) wt_a: PathBuf,
    pub(crate) wt_b: PathBuf,
    pub(crate) scope: GitScope,
}

impl LinkedPair {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let main = root.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git_ok(&main, &["init", "-q", "-b", "main"]);
        std::fs::write(main.join("base.txt"), "base\n").unwrap();
        git_ok(&main, &["add", "base.txt"]);
        git_ok(&main, &["commit", "-q", "-m", "base"]);

        let (wt_a, wt_b) = (root.join("wt-a"), root.join("wt-b"));
        git_ok(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "branch-a",
                wt_a.to_str().unwrap(),
            ],
        );
        git_ok(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "branch-b",
                wt_b.to_str().unwrap(),
            ],
        );
        let scope = scope_of(&wt_a);
        Self {
            dir,
            root,
            main,
            wt_a,
            wt_b,
            scope,
        }
    }

    pub(crate) fn stage(&self, run_id: Option<&str>) -> SeatGitStore {
        stage_seat_store_for_box(&self.scope, run_id, BranchPolicy::RequireBranch).unwrap()
    }

    fn stage_commit(&self, file: &str, message: &str) -> SeatGitStore {
        let staged = self.stage(None);
        let wt_store = staged.store_path().join("worktrees/wt-a");
        commit_in_private_wt(&self.wt_a, &wt_store, file, message);
        staged
    }

    pub(crate) fn git_shim(&self, on: &str, action: &str) -> PathBuf {
        let shim = self.root.join("git-shim");
        std::fs::write(
            &shim,
            format!("#!/bin/sh\nset -e\ncase \"$*\" in\n  *'{on}'*) {action} ;;\nesac\nexec git \"$@\"\n"),
        )
        .unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        shim
    }

    fn assert_cas_conflict(&self, shim: &Path, staged: SeatGitStore) {
        let kept =
            *promote_seat_commits_with(shim.to_str().unwrap(), staged, &self.scope).unwrap_err();
        match kept {
            KeptStore::Reclaimed {
                problem: StoreError::GitFailed { args, .. },
                path,
                ..
            } => {
                assert!(args.iter().any(|a| a == "update-ref"), "{args:?}");
                std::fs::remove_dir_all(path).unwrap();
            }
            other => panic!("expected Reclaimed(GitFailed(update-ref)), got {other:?}"),
        }
        assert!(!self.scope.git_dir.join("index.lock").exists());
    }

    fn assert_no_temporary_refs(&self) {
        assert_eq!(
            git_ok(
                &self.main,
                &["for-each-ref", "--format=%(refname)", "refs/brokkr/"]
            ),
            ""
        );
    }

    pub(crate) fn host_rev(&self, reference: &str) -> String {
        let out = git_cmd(&self.main, &["rev-parse", "--verify", "--quiet", reference])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

#[test]
fn validate_linked_scope_accepts_primary_and_valid_linked_and_refuses_malformed_layouts() {
    let pair = LinkedPair::new();
    let primary = GitScope {
        workspace: pair.main.clone(),
        git_dir: pair.main.join(".git"),
        common_dir: pair.main.join(".git"),
    };
    assert_eq!(validate_linked_scope(&primary), Ok(None));
    assert_eq!(
        validate_linked_scope(&pair.scope),
        Ok(Some("wt-a".to_string()))
    );

    // Non-canonical workspace symlink fails closed.
    let link_ws = pair.root.join("ws-link");
    symlink(&pair.wt_a, &link_ws).unwrap();
    let non_canon = GitScope {
        workspace: link_ws.clone(),
        ..pair.scope.clone()
    };
    assert_eq!(
        validate_linked_scope(&non_canon),
        Err(ScopeRefusal::NonCanonical {
            role: ScopeRole::Workspace,
            path: link_ws,
        })
    );

    // Symlinked `.git` fails closed.
    let fake_ws = pair.root.join("sym-ws");
    std::fs::create_dir_all(&fake_ws).unwrap();
    symlink(pair.wt_a.join(".git"), fake_ws.join(".git")).unwrap();
    let sym_scope = GitScope {
        workspace: fake_ws.clone(),
        ..pair.scope.clone()
    };
    assert_eq!(
        validate_linked_scope(&sym_scope),
        Err(ScopeRefusal::SymlinkedGit {
            workspace_git: fake_ws.join(".git"),
        })
    );

    // Malformed `.git` gitfile fails closed.
    let orig_git = std::fs::read(pair.wt_a.join(".git")).unwrap();
    for bad in [
        "not-a-gitdir\n",
        "gitdir: \n",
        "gitdir: a\nextra\n",
        "gitdir: a\rextra\n",
        "gitdir: /nonexistent\n",
    ] {
        std::fs::write(pair.wt_a.join(".git"), bad).unwrap();
        assert_eq!(
            validate_linked_scope(&pair.scope),
            Err(ScopeRefusal::MalformedGitFile {
                workspace_git: pair.wt_a.join(".git"),
            }),
            "bad gitfile: {bad:?}"
        );
    }
    std::fs::write(pair.wt_a.join(".git"), orig_git).unwrap();

    // Symlinked `gitdir` back-pointer fails closed.
    let gitdir_file = pair.scope.git_dir.join("gitdir");
    let orig_back = std::fs::read(&gitdir_file).unwrap();
    let target_back = pair.root.join("back-target");
    std::fs::write(&target_back, &orig_back).unwrap();
    std::fs::remove_file(&gitdir_file).unwrap();
    // Both existing and dangling back-pointer symlinks are refused.
    for target in [target_back, pair.root.join("nonexistent-target")] {
        symlink(target, &gitdir_file).unwrap();
        assert_eq!(
            validate_linked_scope(&pair.scope),
            Err(ScopeRefusal::SymlinkedBackPointer {
                gitdir_file: gitdir_file.clone(),
            })
        );
        std::fs::remove_file(&gitdir_file).unwrap();
    }
    std::fs::write(&gitdir_file, orig_back).unwrap();
}

#[test]
fn validate_linked_scope_refuses_missing_or_malformed_commondir_and_shared_git() {
    let pair = LinkedPair::new();
    // Missing, symlinked, empty, multi-line, or mismatched `commondir` fails closed.
    let commondir_file = pair.scope.git_dir.join("commondir");
    let orig_common = std::fs::read(&commondir_file).unwrap();
    std::fs::remove_file(&commondir_file).unwrap();
    assert_eq!(
        validate_linked_scope(&pair.scope),
        Err(ScopeRefusal::MissingCommonDir {
            commondir: commondir_file.clone(),
        })
    );
    let target_common = pair.root.join("common-target");
    std::fs::write(&target_common, &orig_common).unwrap();
    symlink(&target_common, &commondir_file).unwrap();
    assert_eq!(
        validate_linked_scope(&pair.scope),
        Err(ScopeRefusal::MissingCommonDir {
            commondir: commondir_file.clone(),
        })
    );
    std::fs::remove_file(&commondir_file).unwrap();
    for bad in ["\n", "../..\nextra\n", "../..\rextra\n", "/elsewhere\n"] {
        std::fs::write(&commondir_file, bad).unwrap();
        assert_eq!(
            validate_linked_scope(&pair.scope),
            Err(ScopeRefusal::MissingCommonDir {
                commondir: commondir_file.clone(),
            }),
            "bad commondir: {bad:?}"
        );
    }
    std::fs::write(&commondir_file, orig_common).unwrap();

    let shared_scope = GitScope {
        workspace: pair.wt_a.clone(),
        git_dir: pair.scope.common_dir.clone(),
        common_dir: pair.scope.common_dir.clone(),
    };
    assert_eq!(
        validate_linked_scope(&shared_scope),
        Err(ScopeRefusal::SharedGitDir {
            git_dir: pair.scope.common_dir.clone(),
        })
    );
    assert_eq!(worktree_name(Path::new("/")), None);
}

#[test]
fn new_error_variants_pin_display_text() {
    for (role, label) in [
        (ScopeRole::Workspace, "workspace"),
        (ScopeRole::WorkspaceGit, "workspace .git"),
        (ScopeRole::GitDir, "git_dir"),
        (ScopeRole::CommonDir, "common_dir"),
    ] {
        assert_eq!(
            ScopeRefusal::NonCanonical {
                role,
                path: PathBuf::from("/link"),
            }
            .to_string(),
            format!(
                "the linked worktree's {label} path /link is not a canonical, readable directory; \
                 refusing to stage a private Git common directory"
            )
        );
    }
    assert_eq!(
        ScopeRefusal::MalformedGitFile {
            workspace_git: PathBuf::from("/w/.git"),
        }
        .to_string(),
        "this seat's workspace has a malformed `.git` gitfile at /w/.git; refusing to stage a \
         private Git common directory"
    );
    assert_eq!(
        ScopeRefusal::MissingCommonDir {
            commondir: PathBuf::from("/g/commondir"),
        }
        .to_string(),
        "the per-worktree `commondir` file at /g/commondir is missing, a symlink, or does not \
         resolve to the repository's common directory; refusing to stage a private Git common \
         directory"
    );
    assert_eq!(
        ScopeRefusal::SymlinkedBackPointer {
            gitdir_file: PathBuf::from("/g/gitdir"),
        }
        .to_string(),
        "the per-worktree `gitdir` back-pointer at /g/gitdir is a symbolic link; refusing to \
         stage a private Git common directory"
    );
    assert_eq!(
        StoreError::UnsafeCleanup {
            path: PathBuf::from("/tmp/s"),
            reason: CleanupReason::NotADirectory,
        }
        .to_string(),
        "refused to remove private git staging directory /tmp/s: staging path is not a real directory"
    );
}

#[test]
fn isolated_box_store_protects_sibling_promotes_branch_and_run_anchors_and_refreshes_index() {
    let pair = LinkedPair::new();
    let sibling_before = pair.host_rev("refs/heads/branch-b");
    let sibling_admin = pair.scope.common_dir.join("worktrees/wt-b");
    assert!(sibling_admin.is_dir());

    let base_oid = pair.host_rev("refs/heads/branch-a");
    git_ok(
        &pair.main,
        &["update-ref", "refs/forge/other-run", &base_oid],
    );

    let staged =
        stage_seat_store_for_box(&pair.scope, Some("run-42"), BranchPolicy::RequireBranch).unwrap();
    let wt_store = staged.store_path().join("worktrees/wt-a");
    assert!(wt_store.is_dir(), "own worktree admin staged");
    assert!(
        !staged.store_path().join("worktrees/wt-b").exists(),
        "sibling worktree admin must never be staged"
    );
    assert_eq!(staged.private_common().store().path(), staged.store_path());
    assert_eq!(
        staged.private_common().trusted().path(),
        staged.trusted_path()
    );

    let seat_git = |args: &[&str]| run_in_private_wt(&pair.wt_a, &wt_store, args);

    seat_git(&["worktree", "prune"]);
    // Sibling branch must not even exist in the private store (Finding 5).
    let show_sibling = git_cmd(
        &pair.wt_a,
        &["show-ref", "--verify", "--quiet", "refs/heads/branch-b"],
    )
    .env("GIT_DIR", &wt_store)
    .env("GIT_WORK_TREE", &pair.wt_a)
    .output()
    .unwrap();
    assert!(
        !show_sibling.status.success(),
        "sibling branch must be invisible in private store"
    );
    let del_sibling = git_cmd(&pair.wt_a, &["branch", "-D", "branch-b"])
        .env("GIT_DIR", &wt_store)
        .env("GIT_WORK_TREE", &pair.wt_a)
        .output()
        .unwrap();
    assert!(
        !del_sibling.status.success(),
        "deleting absent sibling branch must fail"
    );
    seat_git(&["update-ref", "-d", "refs/heads/branch-b"]);

    std::fs::write(pair.wt_a.join("work.txt"), "slice2\n").unwrap();
    seat_git(&["add", "work.txt"]);
    seat_git(&["commit", "-q", "-m", "seat commit"]);
    let seat_tip = seat_git(&["rev-parse", "refs/heads/branch-a"]);
    seat_git(&["update-ref", "refs/forge/run-42", &seat_tip]);
    seat_git(&[
        "update-ref",
        &format!("refs/forge/keep/run-42/{seat_tip}"),
        &seat_tip,
    ]);
    seat_git(&["update-ref", "refs/forge/other-run", &seat_tip]);

    assert_eq!(pair.host_rev("refs/heads/branch-a"), base_oid);
    assert_eq!(pair.host_rev("refs/heads/branch-b"), sibling_before);
    assert!(sibling_admin.is_dir());
    assert!(pair.wt_b.is_dir());

    let store_path = staged.store_path().to_path_buf();
    let trusted_path = staged.trusted_path().to_path_buf();
    let promoted = promote_seat_commits(staged, &pair.scope).unwrap().unwrap();
    assert_eq!(promoted.reference, "refs/heads/branch-a");
    assert_eq!(promoted.from.as_deref(), Some(base_oid.as_str()));
    assert_eq!(promoted.to, seat_tip);

    assert_eq!(pair.host_rev("refs/heads/branch-a"), seat_tip);
    assert_eq!(pair.host_rev("refs/forge/run-42"), seat_tip);
    assert_eq!(
        pair.host_rev(&format!("refs/forge/keep/run-42/{seat_tip}")),
        seat_tip
    );
    assert_eq!(pair.host_rev("refs/forge/other-run"), base_oid);
    assert_eq!(pair.host_rev("refs/heads/branch-b"), sibling_before);
    assert!(sibling_admin.is_dir());
    assert!(pair.wt_b.is_dir());
    assert_eq!(git_ok(&pair.wt_a, &["status", "--porcelain"]), "");
    assert_eq!(
        git_ok(&pair.main, &["cat-file", "-p", "branch-a:work.txt"]),
        "slice2"
    );
    assert!(!store_path.exists());
    assert!(!trusted_path.exists());
}

#[test]
fn concurrent_host_anchor_move_refuses_without_clobbering() {
    let pair = LinkedPair::new();
    let base_oid = pair.host_rev("refs/heads/branch-a");
    git_ok(&pair.main, &["update-ref", "refs/forge/run-9", &base_oid]);

    let staged =
        stage_seat_store_for_box(&pair.scope, Some("run-9"), BranchPolicy::RequireBranch).unwrap();
    std::fs::write(pair.main.join("host.txt"), "host\n").unwrap();
    git_ok(&pair.main, &["add", "host.txt"]);
    git_ok(&pair.main, &["commit", "-q", "-m", "host move"]);
    let host_new = pair.host_rev("HEAD");
    git_ok(&pair.main, &["update-ref", "refs/forge/run-9", &host_new]);

    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "s.txt", "seat");
    let seat_tip = git_ok(staged.store_path(), &["rev-parse", "refs/heads/branch-a"]);
    git_ok(
        staged.store_path(),
        &["update-ref", "refs/forge/run-9", &seat_tip],
    );

    let err = *promote_seat_commits_with("git", staged, &pair.scope).unwrap_err();
    match err {
        KeptStore::Reclaimed {
            problem:
                StoreError::Moved {
                    reference,
                    baseline,
                    now,
                },
            path,
            ..
        } => {
            assert_eq!(reference, "refs/forge/run-9");
            assert_eq!(baseline, Some(base_oid.clone()));
            assert_eq!(now, Some(host_new.clone()));
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(Moved), got {other:?}"),
    }
    assert_eq!(pair.host_rev("refs/forge/run-9"), host_new);
    assert_eq!(
        pair.host_rev("refs/heads/branch-a"),
        base_oid,
        "atomic transaction must leave host branch unchanged when anchor CAS fails"
    );
}

#[test]
fn cleanup_enforces_inode_containment_and_handles_locked_subdirs() {
    let pair = LinkedPair::new();

    let staged = pair.stage(None);
    let locked = staged.store_path().join("locked/deep");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("f"), "x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::set_permissions(
        staged.store_path().join("locked"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let store_path = staged.store_path().to_path_buf();
    staged.cleanup().unwrap();
    assert!(!store_path.exists());
    assert!(pair.scope.common_dir.is_dir());

    let staged = pair.stage(None);
    let path = staged.store_path().to_path_buf();
    let displaced = path.with_extension("displaced");
    // Keep the original inode allocated while creating the replacement dir so
    // ext4/tmpfs cannot recycle the same inode number for `path`.
    std::fs::rename(&path, &displaced).unwrap();
    std::fs::create_dir(&path).unwrap();
    let expected = staged.store_identity;
    let meta = std::fs::symlink_metadata(&path).unwrap();
    let found = (meta.dev(), meta.ino());
    assert_eq!(
        staged.cleanup().unwrap_err(),
        StoreError::UnsafeCleanup {
            path: path.clone(),
            reason: CleanupReason::IdentityChanged { expected, found },
        }
    );
    assert!(path.is_dir());
    std::fs::remove_dir_all(&path).unwrap();
    std::fs::remove_dir_all(&displaced).unwrap();

    let staged = pair.stage(None);
    let path = staged.store_path().to_path_buf();
    std::fs::remove_dir_all(&path).unwrap();
    symlink(&pair.scope.common_dir, &path).unwrap();
    let err = staged.cleanup().unwrap_err();
    assert_eq!(
        err,
        StoreError::UnsafeCleanup {
            path: path.clone(),
            reason: CleanupReason::NotADirectory
        }
    );
    assert!(pair.scope.common_dir.is_dir());
    std::fs::remove_file(&path).unwrap();

    use std::os::unix::fs::MetadataExt;
    let common_meta = std::fs::symlink_metadata(&pair.scope.common_dir).unwrap();
    let err = safe_remove_dir(
        &pair.scope.common_dir,
        (common_meta.dev(), common_meta.ino()),
        &pair.scope.common_dir,
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::UnsafeCleanup { .. }));
    assert!(pair.scope.common_dir.is_dir());

    assert!(is_valid_run_id("run-1_a.b"));
    assert!(!is_valid_run_id(""));
    assert!(!is_valid_run_id("."));
    assert!(!is_valid_run_id(".."));
    assert!(!is_valid_run_id("a..b"));
    assert!(!is_valid_run_id("a/b"));
    assert!(is_run_anchor_ref("refs/forge/r1", "r1"));
    assert!(is_run_anchor_ref("refs/forge/keep/r1/abc", "r1"));
    assert!(!is_run_anchor_ref("refs/forge/r10", "r1"));
    assert!(!is_run_anchor_ref("refs/forge/keep/r1/", "r1"));
    assert!(!is_run_anchor_ref("refs/heads/main", "r1"));
    let default_opts = StageOptions::default();
    assert!(!default_opts.isolate_worktree);
    assert_eq!(default_opts.run_id, None);
    assert_eq!(default_opts.branch_policy, BranchPolicy::RequireBranch);
}

#[test]
fn remaining_scope_store_promote_and_error_branches_are_covered() {
    let pair = LinkedPair::new();

    // 1. Error string conversions (used by adapters boundary).
    let se = StoreError::NoBranch {
        workspace: PathBuf::from("/w"),
    };
    assert_eq!(String::from(se.clone()), se.to_string());
    let ks = Box::new(KeptStore::Reclaimed {
        problem: se,
        path: PathBuf::from("/p"),
        reference: "refs/heads/a".into(),
    });
    assert_eq!(String::from(ks.clone()), ks.to_string());

    // 2. stage_seat_store_in stages under requested base.
    let in_base = pair.root.join("stage-base");
    std::fs::create_dir_all(&in_base).unwrap();
    let staged_in = stage_seat_store_in(&pair.scope, &in_base).unwrap();
    assert!(staged_in.store_path().starts_with(&in_base));
    staged_in.cleanup().unwrap();

    // 3. scope_refusal direct coverage (primary, NotAdministrative, SymlinkedGit, NoBackPointer, Subdirectory, OtherWorktree).
    let primary = GitScope {
        workspace: pair.main.clone(),
        git_dir: pair.main.join(".git"),
        common_dir: pair.main.join(".git"),
    };
    assert_eq!(scope_refusal(&primary), None);
    let bad_admin = GitScope {
        workspace: pair.wt_a.clone(),
        git_dir: pair.root.join("not-admin"),
        common_dir: pair.scope.common_dir.clone(),
    };
    assert!(matches!(
        scope_refusal(&bad_admin),
        Some(ScopeRefusal::NotAdministrative { .. })
    ));
    let sym_ws = pair.root.join("sym-scope-ws");
    std::fs::create_dir_all(&sym_ws).unwrap();
    symlink(pair.wt_a.join(".git"), sym_ws.join(".git")).unwrap();
    assert!(matches!(
        scope_refusal(&GitScope {
            workspace: sym_ws,
            ..pair.scope.clone()
        }),
        Some(ScopeRefusal::SymlinkedGit { .. })
    ));
    let no_bp_dir = pair.scope.common_dir.join("worktrees/no-bp");
    std::fs::create_dir_all(&no_bp_dir).unwrap();
    let no_bp = GitScope {
        git_dir: no_bp_dir.clone(),
        ..pair.scope.clone()
    };
    let expected = Some(ScopeRefusal::NoBackPointer {
        git_dir: no_bp_dir.clone(),
        workspace: pair.wt_a.clone(),
    });
    assert_eq!(scope_refusal(&no_bp), expected);
    std::fs::write(no_bp_dir.join("gitdir"), "   \n").unwrap();
    assert_eq!(scope_refusal(&no_bp), expected);
    std::fs::remove_dir_all(&no_bp_dir).unwrap();
    let sub = pair.wt_a.join("nested");
    std::fs::create_dir_all(&sub).unwrap();
    assert!(matches!(
        scope_refusal(&GitScope {
            workspace: sub.clone(),
            ..pair.scope.clone()
        }),
        Some(ScopeRefusal::Subdirectory { .. })
    ));
    assert!(matches!(
        scope_refusal(&GitScope {
            workspace: pair.wt_b.clone(),
            ..pair.scope.clone()
        }),
        Some(ScopeRefusal::OtherWorktree { .. })
    ));
}

#[test]
fn detect_linked_scope_and_staged_file_refusal_cover_edge_branches() {
    let pair = LinkedPair::new();
    // 4. require_canonical_dir non-canonical `..` path & detect_linked_scope branches.
    let dotdot = pair.wt_a.join("../wt-a");
    assert!(matches!(
        validate_linked_scope(&GitScope {
            workspace: dotdot,
            ..pair.scope.clone()
        }),
        Err(ScopeRefusal::NonCanonical {
            role: ScopeRole::Workspace,
            ..
        })
    ));
    let plain = pair.root.join("plain-dir");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(
        detect_linked_scope(&plain, &crate::hands::git_facts(&plain).unwrap()),
        Ok(None)
    );
    assert_eq!(
        detect_linked_scope(&pair.main, &crate::hands::git_facts(&pair.main).unwrap()),
        Ok(None)
    );
    assert!(
        detect_linked_scope(&pair.wt_a, &crate::hands::git_facts(&pair.wt_a).unwrap())
            .unwrap()
            .is_some()
    );
    // Redirected primary `.git` directory returns Some(scope).
    let redir_facts = crate::hands::GitFacts {
        git_dir: Some(pair.scope.git_dir.clone()),
        common_dir: Some(pair.scope.common_dir.clone()),
        identity: Vec::new(),
    };
    assert!(detect_linked_scope(&pair.main, &redir_facts)
        .unwrap()
        .is_some());
    // Unreadable parent for `.git` triggers NonCanonical on NotADirectory.
    let file_as_dir = pair.root.join("regular-file");
    std::fs::write(&file_as_dir, "x").unwrap();
    assert!(matches!(
        detect_linked_scope(&file_as_dir, &crate::hands::GitFacts::default()),
        Err(ScopeRefusal::NonCanonical { .. })
    ));
    // Valid gitfile + valid commondir when git_facts returned None/None.
    assert!(
        detect_linked_scope(&pair.wt_a, &crate::hands::GitFacts::default())
            .unwrap()
            .is_some()
    );
    // Non-file `.git` (directory) under linked scope triggers MalformedGitFile.
    let orig_git = std::fs::read(pair.wt_a.join(".git")).unwrap();
    std::fs::remove_file(pair.wt_a.join(".git")).unwrap();
    std::fs::create_dir(pair.wt_a.join(".git")).unwrap();
    assert!(matches!(
        validate_linked_scope(&pair.scope),
        Err(ScopeRefusal::MalformedGitFile { .. })
    ));
    std::fs::remove_dir(pair.wt_a.join(".git")).unwrap();
    std::fs::write(pair.wt_a.join(".git"), orig_git).unwrap();

    // 5. staged_file_refusal covers Unreadable, NotAFile, NotEmpty, Empty.
    assert!(matches!(
        staged_file_refusal(&pair.root.join("missing"), true),
        Some(StagedRefusal::Unreadable { .. })
    ));
    assert!(matches!(
        staged_file_refusal(&pair.main, true),
        Some(StagedRefusal::NotAFile { .. })
    ));
    let non_empty = pair.root.join("non-empty");
    std::fs::write(&non_empty, "x").unwrap();
    assert!(matches!(
        staged_file_refusal(&non_empty, true),
        Some(StagedRefusal::NotEmpty { bytes: 1, .. })
    ));
    let empty_file = pair.root.join("empty");
    std::fs::write(&empty_file, "").unwrap();
    assert!(matches!(
        staged_file_refusal(&empty_file, false),
        Some(StagedRefusal::Empty { .. })
    ));
}

#[test]
fn copy_worktree_admin_and_safe_remove_dir_cover_remaining_branches() {
    let pair = LinkedPair::new();
    let file_as_dir = pair.root.join("regular-file-2");
    std::fs::write(&file_as_dir, "x").unwrap();
    // 6. copy_worktree_admin skips symlinks and hooks, and unchanged anchor is skipped cleanly.
    let stray_link = pair.scope.git_dir.join("stray-link");
    symlink(&pair.main, &stray_link).unwrap();
    std::fs::create_dir_all(pair.scope.git_dir.join("hooks")).unwrap();
    let base_oid = pair.host_rev("refs/heads/branch-a");
    git_ok(
        &pair.main,
        &["update-ref", "refs/forge/run-same", &base_oid],
    );
    let staged =
        stage_seat_store_for_box(&pair.scope, Some("run-same"), BranchPolicy::RequireBranch)
            .unwrap();
    assert!(!staged
        .store_path()
        .join("worktrees/wt-a/stray-link")
        .exists());
    // Promote with unchanged anchor & unchanged branch -> Ok(None).
    assert_eq!(promote_seat_commits(staged, &pair.scope).unwrap(), None);
    std::fs::remove_file(&stray_link).unwrap();

    // 7. safe_remove_dir returns Ok(()) when path is already gone, and Err on non-NotFound error.
    assert_eq!(
        safe_remove_dir(
            &pair.root.join("already-gone"),
            (0, 0),
            &pair.scope.common_dir
        ),
        Ok(())
    );
    assert!(matches!(
        safe_remove_dir(&file_as_dir.join("child"), (0, 0), &pair.scope.common_dir),
        Err(StoreError::UnsafeCleanup { .. })
    ));
}

#[test]
fn remaining_error_propagation_branches_in_private_common_bind() {
    let pair = LinkedPair::new();

    // detect_linked_scope on symlinked `.git`.
    let sym = pair.root.join("detect-sym");
    std::fs::create_dir_all(&sym).unwrap();
    symlink(pair.wt_a.join(".git"), sym.join(".git")).unwrap();
    assert!(matches!(
        detect_linked_scope(&sym, &crate::hands::GitFacts::default()),
        Err(ScopeRefusal::SymlinkedGit { .. })
    ));

    // list_run_anchors error propagation via fake git.
    let err = super::store::stage_seat_store_with(
        "git",
        &pair.scope,
        StageOptions {
            isolate_worktree: true,
            run_id: Some("run-err"),
            branch_policy: BranchPolicy::RequireBranch,
        },
        || Err(std::io::Error::other("disk full")),
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::Staging(_)));

    // list_run_anchors fails when git for-each-ref fails.
    let err = super::store::list_run_anchors(
        "git",
        pair.root.join("nonexistent-git-dir").to_str().unwrap(),
        "run-err",
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::GitFailed { .. }));

    // stage_isolated_worktree refuses a git_dir with no normal component.
    let root_scope = GitScope {
        workspace: pair.wt_a.clone(),
        git_dir: PathBuf::from("/"),
        common_dir: pair.scope.common_dir.clone(),
    };
    let tmp = tempfile::tempdir().unwrap();
    let err =
        super::store::stage_isolated_worktree("git", &root_scope, tmp.path(), None).unwrap_err();
    assert!(
        matches!(err, StoreError::Staging(ref m) if m.contains("no directory name")),
        "{err:?}"
    );

    // promote_run_anchors and refresh_worktree_index propagate git failures cleanly.
    let shim_dir = tempfile::tempdir().unwrap();
    let make_shim = |name: &str, needle: &str| {
        let p = shim_dir.path().join(name);
        std::fs::write(
            &p,
            format!("#!/bin/sh\ncase \"$*\" in\n  *'{needle}'*) echo fail >&2; exit 1;;\nesac\nexec git \"$@\"\n"),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let baseline_before_rt = pair.host_rev("refs/heads/branch-a");
    let read_tree_shim = make_shim("fail-read-tree", "read-tree -i -m");
    let staged = pair.stage(None);
    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "f1.txt", "c1");
    let kept = *promote_seat_commits_with(read_tree_shim.to_str().unwrap(), staged, &pair.scope)
        .unwrap_err();
    match kept {
        KeptStore::Reclaimed {
            problem: StoreError::IndexConflict { stderr, .. },
            path,
            ..
        } => {
            assert!(stderr.contains("fail"), "{stderr}");
            assert_eq!(
                pair.host_rev("refs/heads/branch-a"),
                baseline_before_rt,
                "index merge failure must abort BEFORE moving the host branch"
            );
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(IndexConflict), got {other:?}"),
    }

    // Fail fetch during anchor promotion.
    let anchor_shim = make_shim("fail-anchor", "fetch --no-tags");
    let staged2 =
        stage_seat_store_for_box(&pair.scope, Some("run-fail"), BranchPolicy::RequireBranch)
            .unwrap();
    let tip = git_ok(&pair.main, &["rev-parse", "refs/heads/branch-a"]);
    git_ok(
        staged2.store_path(),
        &["update-ref", "refs/forge/run-fail", &tip],
    );
    let kept2 = *promote_seat_commits_with(anchor_shim.to_str().unwrap(), staged2, &pair.scope)
        .unwrap_err();
    match kept2 {
        KeptStore::Reclaimed {
            problem: StoreError::GitFailed { args, stderr },
            path,
            ..
        } => {
            assert!(args.iter().any(|a| a == "fetch"), "{args:?}");
            assert!(stderr.contains("fail"), "{stderr}");
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(GitFailed(fetch)), got {other:?}"),
    }
}

#[test]
fn final_branch_coverage_in_scope_and_store() {
    use std::os::unix::fs::MetadataExt;
    let pair = LinkedPair::new();

    // safe_remove_dir: regular file (not symlink, not dir), subdir inside common_dir, parent above common_dir.
    let plain_file = pair.root.join("plain-file");
    std::fs::write(&plain_file, "x").unwrap();
    let fm = std::fs::symlink_metadata(&plain_file).unwrap();
    assert!(matches!(
        safe_remove_dir(&plain_file, (fm.dev(), fm.ino()), &pair.scope.common_dir),
        Err(StoreError::UnsafeCleanup { .. })
    ));
    let inside_common = pair.scope.common_dir.join("objects");
    let im = std::fs::symlink_metadata(&inside_common).unwrap();
    assert!(matches!(
        safe_remove_dir(&inside_common, (im.dev(), im.ino()), &pair.scope.common_dir),
        Err(StoreError::UnsafeCleanup { .. })
    ));
    let parent_meta = std::fs::symlink_metadata(&pair.main).unwrap();
    assert!(matches!(
        safe_remove_dir(
            &pair.main,
            (parent_meta.dev(), parent_meta.ino()),
            &pair.scope.common_dir
        ),
        Err(StoreError::UnsafeCleanup { .. })
    ));

    // require_canonical_dir: regular file (not symlink, not dir).
    assert!(matches!(
        validate_linked_scope(&GitScope {
            workspace: plain_file.clone(),
            ..pair.scope.clone()
        }),
        Err(ScopeRefusal::NonCanonical {
            role: ScopeRole::Workspace,
            ..
        })
    ));
}

#[test]
fn final_branch_coverage_in_scope_validation() {
    use std::os::unix::fs::MetadataExt;
    let pair = LinkedPair::new();
    // validate_linked_scope: common_dir inside workspace with git_dir != common_dir, and .git as file.
    let weird_primary = GitScope {
        workspace: pair.main.clone(),
        git_dir: pair.scope.git_dir.clone(),
        common_dir: pair.main.join(".git"),
    };
    assert_eq!(
        validate_linked_scope(&weird_primary),
        Err(ScopeRefusal::MalformedGitFile {
            workspace_git: pair.main.join(".git"),
        })
    );
    let file_git_ws = pair.root.join("file-git-ws");
    std::fs::create_dir_all(&file_git_ws).unwrap();
    std::fs::write(
        file_git_ws.join(".git"),
        "gitdir: /nope
",
    )
    .unwrap();
    let file_git_scope = GitScope {
        workspace: file_git_ws.clone(),
        git_dir: file_git_ws.join(".git"),
        common_dir: file_git_ws.join(".git"),
    };
    assert!(matches!(
        validate_linked_scope(&file_git_scope),
        Err(ScopeRefusal::NonCanonical {
            role: ScopeRole::GitDir,
            ..
        })
    ));

    // outside_or_redirected: common_dir inside workspace with git_dir != common_dir.
    let inside_mismatch = crate::hands::GitFacts {
        git_dir: Some(pair.scope.git_dir.clone()),
        common_dir: Some(pair.main.join(".git")),
        identity: Vec::new(),
    };
    assert!(detect_linked_scope(&pair.main, &inside_mismatch)
        .unwrap()
        .is_some());

    // scope_refusal: gitdir containing "/" (recorded_root == None).
    let root_bp = pair.scope.common_dir.join("worktrees/root-bp");
    std::fs::create_dir_all(&root_bp).unwrap();
    std::fs::write(
        root_bp.join("gitdir"),
        "/
",
    )
    .unwrap();
    assert!(matches!(
        scope_refusal(&GitScope {
            workspace: pair.wt_a.clone(),
            git_dir: root_bp.clone(),
            common_dir: pair.scope.common_dir.clone(),
        }),
        Some(ScopeRefusal::OtherWorktree { .. })
    ));
    std::fs::remove_dir_all(&root_bp).unwrap();

    // detect_linked_scope on subdirectory of linked worktree (common_dir outside workdir).
    let sub = pair.wt_a.join("sub-detect");
    std::fs::create_dir_all(&sub).unwrap();
    assert!(
        detect_linked_scope(&sub, &crate::hands::git_facts(&sub).unwrap())
            .unwrap()
            .is_some()
    );

    // require_canonical_dir on missing path (symlink_metadata Err).
    assert!(matches!(
        validate_linked_scope(&GitScope {
            workspace: pair.root.join("no-such-ws"),
            ..pair.scope.clone()
        }),
        Err(ScopeRefusal::NonCanonical {
            role: ScopeRole::Workspace,
            ..
        })
    ));

    // safe_remove_dir propagates remove_dir_all error (read-only parent prevents unlinking child).
    let ro_parent = pair.root.join("ro-parent");
    let ro_child = ro_parent.join("child");
    std::fs::create_dir_all(&ro_child).unwrap();
    let cm = std::fs::symlink_metadata(&ro_child).unwrap();
    std::fs::set_permissions(&ro_parent, std::fs::Permissions::from_mode(0o555)).unwrap();
    let err = safe_remove_dir(&ro_child, (cm.dev(), cm.ino()), &pair.scope.common_dir);
    std::fs::set_permissions(&ro_parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(err, Err(StoreError::UnsafeCleanup { .. })));
}

#[test]
fn reclaim_strips_nested_symlinks_in_refs_and_objects_and_handles_missing_refs() {
    let pair = LinkedPair::new();
    let staged = pair.stage(None);
    let store = staged.store_path();
    let sibling_ref = pair.scope.common_dir.join("refs/heads/branch-b");
    let sibling_bytes = std::fs::read(&sibling_ref).unwrap();

    // Plant nested symlinks inside refs/ and objects/.
    let nested_ref_link = store.join("refs/heads/branch-a");
    let _ = std::fs::remove_file(&nested_ref_link);
    symlink(&sibling_ref, &nested_ref_link).unwrap();
    let obj_sub = store.join("objects/ab");
    std::fs::create_dir_all(&obj_sub).unwrap();
    let obj_link = obj_sub.join("deadbeef");
    symlink(&sibling_ref, &obj_link).unwrap();

    staged.reclaim().unwrap();
    assert!(
        std::fs::symlink_metadata(&nested_ref_link).is_err(),
        "nested symlink under refs/ must be stripped during reclaim"
    );
    assert!(
        std::fs::symlink_metadata(&obj_link).is_err(),
        "nested symlink under objects/ must be stripped during reclaim"
    );
    assert_eq!(
        std::fs::read(&sibling_ref).unwrap(),
        sibling_bytes,
        "stripping nested symlinks must never touch their host target"
    );

    // Missing refs/ directory during reclaim is handled cleanly (strip_symlinks read_dir Err arm).
    std::fs::remove_dir_all(store.join("refs")).unwrap();
    staged.reclaim().unwrap();
}

/// Finding 1 (HIGH): A symbolic branch ref (`refs/heads/branch-a -> refs/heads/branch-b`)
/// must NEVER bypass the sibling checkout check at staging OR dereference during promotion.
#[test]
fn symbolic_branch_ref_refuses_staging_and_promotion_and_never_moves_sibling() {
    let pair = LinkedPair::new();
    let sibling_before = pair.host_rev("refs/heads/branch-b");

    // 1. Target branch ref itself is a symbolic ref -> staging refuses with SymbolicBranch.
    git_ok(
        &pair.main,
        &["symbolic-ref", "refs/heads/branch-a", "refs/heads/branch-b"],
    );
    let err = stage_seat_store_for_box(&pair.scope, None, BranchPolicy::RequireBranch).unwrap_err();
    assert_eq!(
        err,
        StoreError::SymbolicBranch {
            workspace: pair.wt_a.clone(),
            reference: "refs/heads/branch-a".into(),
            target: "refs/heads/branch-b".into(),
        }
    );

    // Restore direct ref on branch-a; now point sibling wt-b transitively through a symref
    // `refs/heads/sym-alias -> refs/heads/branch-a` -> staging refuses with BranchTaken.
    git_ok(
        &pair.main,
        &[
            "update-ref",
            "--no-deref",
            "refs/heads/branch-a",
            &sibling_before,
        ],
    );
    git_ok(
        &pair.main,
        &[
            "symbolic-ref",
            "refs/heads/sym-alias",
            "refs/heads/branch-a",
        ],
    );
    let wt_b_head = pair.scope.common_dir.join("worktrees/wt-b/HEAD");
    let orig_wt_b_head = std::fs::read(&wt_b_head).unwrap();
    std::fs::write(&wt_b_head, "ref: refs/heads/sym-alias\n").unwrap();
    let taken =
        stage_seat_store_for_box(&pair.scope, None, BranchPolicy::RequireBranch).unwrap_err();
    assert!(
        matches!(
            taken,
            StoreError::BranchTaken {
                ref reference,
                ..
            } if reference == "refs/heads/branch-a"
        ),
        "{taken:?}"
    );
    std::fs::write(&wt_b_head, orig_wt_b_head).unwrap();
    git_ok(
        &pair.main,
        &["update-ref", "-d", "--no-deref", "refs/heads/sym-alias"],
    );

    // 2. Host turns `refs/heads/branch-a` into a symbolic ref to `refs/heads/branch-b`
    //    AFTER staging, while the seat commits in the private store -> promotion refuses
    //    with SymbolicBranch and leaves sibling `refs/heads/branch-b` untouched!
    let staged = pair.stage(None);
    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "sym.txt", "from-seat");
    git_ok(
        &pair.main,
        &["symbolic-ref", "refs/heads/branch-a", "refs/heads/branch-b"],
    );
    let kept = *promote_seat_commits_with("git", staged, &pair.scope).unwrap_err();
    match kept {
        KeptStore::Reclaimed {
            problem:
                StoreError::SymbolicBranch {
                    reference, target, ..
                },
            path,
            ..
        } => {
            assert_eq!(reference, "refs/heads/branch-a");
            assert_eq!(target, "refs/heads/branch-b");
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(SymbolicBranch), got {other:?}"),
    }
    assert_eq!(
        pair.host_rev("refs/heads/branch-b"),
        sibling_before,
        "sibling branch must never be advanced through a symbolic branch ref"
    );
}

/// Finding 3 (HIGH): Replacing the staged private store directory pathname with a
/// symlink to the real common directory before `reclaim` refuses fail-closed without
/// reading or deleting any entry under the real `worktrees/`.
#[test]
fn symlink_swap_before_reclaim_refuses_without_touching_real_common_dir() {
    let pair = LinkedPair::new();
    let staged = pair.stage(None);
    let store_path = staged.store_path().to_path_buf();
    let sibling_admin = pair.scope.common_dir.join("worktrees/wt-b");
    let wt_a_admin = pair.scope.common_dir.join("worktrees/wt-a");
    assert!(sibling_admin.is_dir());
    assert!(wt_a_admin.is_dir());

    // Swap staged directory with a symlink pointing at the real common_dir.
    std::fs::remove_dir_all(&store_path).unwrap();
    symlink(&pair.scope.common_dir, &store_path).unwrap();

    let err = staged.reclaim().unwrap_err();
    assert_eq!(
        err,
        StoreError::UnsafeReclaim {
            path: store_path.clone(),
            reason: CleanupReason::NotADirectory,
        }
    );
    assert!(sibling_admin.is_dir(), "real sibling worktree must survive");
    assert!(wt_a_admin.is_dir(), "real worktree admin must survive");
    assert!(pair.scope.common_dir.join("config").is_file());

    let kept = *promote_seat_commits_with("git", staged, &pair.scope).unwrap_err();
    assert!(
        matches!(
            kept,
            KeptStore::Unreclaimed {
                problem: StoreError::UnsafeReclaim {
                    reason: CleanupReason::NotADirectory,
                    ..
                },
                ..
            }
        ),
        "{kept:?}"
    );
    assert!(sibling_admin.is_dir());
    assert!(wt_a_admin.is_dir());
    std::fs::remove_file(&store_path).unwrap();
}

/// Finding 4 (HIGH): Planting a symlink under `common/info` (or `packed-refs`)
/// pointing outside the workspace must refuse staging fail-closed.
#[test]
fn symlink_under_common_info_refuses_staging_fail_closed() {
    let pair = LinkedPair::new();
    let outside = tempfile::tempdir().unwrap();
    let secret_file = outside.path().join("outside-secret.txt");
    std::fs::write(&secret_file, "TOP-SECRET-BYTES\n").unwrap();

    let info_dir = pair.scope.common_dir.join("info");
    std::fs::create_dir_all(&info_dir).unwrap();
    let planted = info_dir.join("exfil");
    symlink(&secret_file, &planted).unwrap();

    let err = stage_seat_store_for_box(&pair.scope, None, BranchPolicy::RequireBranch).unwrap_err();
    assert_eq!(
        err,
        StoreError::SymlinkInSource {
            path: planted.clone()
        }
    );
    std::fs::remove_file(&planted).unwrap();

    let packed = pair.scope.common_dir.join("packed-refs");
    let _ = std::fs::remove_file(&packed);
    symlink(&secret_file, &packed).unwrap();
    let err2 =
        stage_seat_store_for_box(&pair.scope, None, BranchPolicy::RequireBranch).unwrap_err();
    assert_eq!(
        err2,
        StoreError::SymlinkInSource {
            path: packed.clone()
        }
    );
    std::fs::remove_file(&packed).unwrap();
}

/// Finding 5 (MEDIUM): Neither loose sibling branch refs nor packed sibling branch
/// refs are ever copied into the private store.
#[test]
fn sibling_branch_refs_are_excluded_from_loose_and_packed_private_store() {
    let pair = LinkedPair::new();
    let base_oid = pair.host_rev("refs/heads/branch-a");
    git_ok(&pair.main, &["update-ref", "refs/forge/run-vis", &base_oid]);
    git_ok(
        &pair.main,
        &["update-ref", "refs/forge/other-vis", &base_oid],
    );
    git_ok(&pair.main, &["pack-refs", "--all"]);

    let staged =
        stage_seat_store_for_box(&pair.scope, Some("run-vis"), BranchPolicy::RequireBranch)
            .unwrap();
    let packed_text = std::fs::read_to_string(staged.store_path().join("packed-refs")).unwrap();
    assert!(packed_text.contains("refs/heads/branch-a"), "{packed_text}");
    assert!(packed_text.contains("refs/forge/run-vis"), "{packed_text}");
    assert!(
        !packed_text.contains("refs/heads/branch-b"),
        "{packed_text}"
    );
    assert!(
        !packed_text.contains("refs/forge/other-vis"),
        "{packed_text}"
    );
    assert!(!staged.store_path().join("refs/heads/branch-b").exists());
}

/// Finding 6 (MEDIUM): Untouched run anchors are skipped even if the host moved them
/// mid-attempt (e.g. `brokkr journal anchor`).
#[test]
fn untouched_host_moved_anchor_is_skipped_while_branch_promotes_cleanly() {
    let pair = LinkedPair::new();
    let base_oid = pair.host_rev("refs/heads/branch-a");
    git_ok(&pair.main, &["update-ref", "refs/forge/run-mid", &base_oid]);

    let staged =
        stage_seat_store_for_box(&pair.scope, Some("run-mid"), BranchPolicy::RequireBranch)
            .unwrap();
    std::fs::write(pair.main.join("anchor-host.txt"), "host\n").unwrap();
    git_ok(&pair.main, &["add", "anchor-host.txt"]);
    git_ok(&pair.main, &["commit", "-q", "-m", "host anchor commit"]);
    let host_anchor = pair.host_rev("HEAD");
    git_ok(
        &pair.main,
        &["update-ref", "refs/forge/run-mid", &host_anchor],
    );

    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "work-mid.txt", "work");
    let seat_tip = git_ok(staged.store_path(), &["rev-parse", "refs/heads/branch-a"]);

    let promoted = promote_seat_commits_with("git", staged, &pair.scope)
        .unwrap()
        .expect("branch promotion must succeed");
    assert_eq!(promoted.to, seat_tip);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), seat_tip);
    assert_eq!(
        pair.host_rev("refs/forge/run-mid"),
        host_anchor,
        "untouched host-updated anchor must stay intact"
    );
}

/// Finding 7 (MEDIUM): Promoting a seat commit preserves unrelated host-staged index
/// entries instead of blindly discarding them via `git reset --mixed HEAD`.
#[test]
fn promotion_preserves_unrelated_host_staged_index_entries() {
    let pair = LinkedPair::new();
    let staged = pair.stage(None);
    std::fs::write(pair.wt_a.join("host_staged.txt"), "keep-me-staged\n").unwrap();
    git_ok(&pair.wt_a, &["add", "host_staged.txt"]);

    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "seat_commit.txt", "seat-work");
    let seat_tip = git_ok(staged.store_path(), &["rev-parse", "refs/heads/branch-a"]);

    let promoted = promote_seat_commits_with("git", staged, &pair.scope)
        .unwrap()
        .unwrap();
    assert_eq!(promoted.to, seat_tip);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), seat_tip);

    let cached = git_ok(&pair.wt_a, &["diff", "--cached", "--name-status"]);
    assert_eq!(cached, "A\thost_staged.txt");
    let status = git_ok(&pair.wt_a, &["status", "--porcelain"]);
    assert_eq!(status, "A  host_staged.txt");
}

/// Finding 8 (MEDIUM): When CAS fails inside `git update-ref --stdin`, the RAII guard
/// deletes every temporary `refs/brokkr/promotion-*` ref so zero temporary refs leak.
#[test]
fn cas_conflict_cleans_up_temporary_promotion_refs() {
    let pair = LinkedPair::new();
    let base_oid = pair.host_rev("refs/heads/branch-a");
    let staged = pair.stage_commit("race.txt", "seat");

    std::fs::write(pair.main.join("racer.txt"), "host-race\n").unwrap();
    git_ok(&pair.main, &["add", "racer.txt"]);
    git_ok(&pair.main, &["commit", "-q", "-m", "race"]);
    let racer_oid = pair.host_rev("HEAD");

    let shim = pair.git_shim(
        "update-ref -m",
        &format!(
            "git --git-dir '{}' update-ref refs/heads/branch-a '{racer_oid}'",
            pair.scope.common_dir.display()
        ),
    );
    pair.assert_cas_conflict(&shim, staged);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), racer_oid);
    assert_ne!(racer_oid, base_oid);
    pair.assert_no_temporary_refs();
}

/// Finding 9 (MEDIUM): `keep_store_unsettled` preserves the entire staged store
/// intact (including `worktrees/<name>` and its index) without calling `reclaim`.
#[test]
fn keep_store_unsettled_preserves_worktree_admin_without_reclaiming() {
    let pair = LinkedPair::new();
    let staged = pair.stage(None);
    let store_path = staged.store_path().to_path_buf();
    let wt_admin = store_path.join("worktrees/wt-a");
    assert!(wt_admin.is_dir());

    let kept = keep_store_unsettled(staged, StoreError::UnsettledAttempt);
    match kept {
        KeptStore::Unreclaimed {
            problem: StoreError::UnsettledAttempt,
            path,
            ..
        } => {
            assert_eq!(path, store_path);
            assert!(
                wt_admin.is_dir(),
                "worktrees/<name> must stay intact in a kept unsettled store"
            );
            assert!(wt_admin.join("HEAD").is_file());
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Unreclaimed(UnsettledAttempt), got {other:?}"),
    }
}

/// Finding 13 (MEDIUM): Non-linked repository layouts (primary subdirectory,
/// submodule, `--separate-git-dir`) return `Ok(None)` from `detect_linked_scope`,
/// and detached-HEAD linked worktrees are accepted under `BranchPolicy::AllowDetached`.
#[test]
fn non_linked_layouts_are_preserved_and_detached_head_gate_is_supported() {
    let pair = LinkedPair::new();

    // 1. Subdirectory of primary checkout -> Ok(None).
    let subdir = pair.main.join("nested/sub");
    std::fs::create_dir_all(&subdir).unwrap();
    let sub_facts = crate::hands::git_facts(&subdir).unwrap();
    assert_eq!(detect_linked_scope(&subdir, &sub_facts), Ok(None));

    // 2. `--separate-git-dir` checkout -> Ok(None).
    let sep_root = tempfile::tempdir().unwrap();
    let sep_wt = sep_root.path().join("sep-wt");
    let sep_git = sep_root.path().join("sep-git");
    git_ok(
        sep_root.path(),
        &[
            "init",
            "-q",
            "--separate-git-dir",
            sep_git.to_str().unwrap(),
            sep_wt.to_str().unwrap(),
        ],
    );
    let sep_facts = crate::hands::git_facts(&sep_wt).unwrap();
    assert_eq!(detect_linked_scope(&sep_wt, &sep_facts), Ok(None));

    // 3. Real `git submodule` checkout -> Ok(None).
    let sub_root = tempfile::tempdir().unwrap();
    let child_repo = sub_root.path().join("child");
    git_ok(
        sub_root.path(),
        &["init", "-q", "-b", "main", child_repo.to_str().unwrap()],
    );
    git_ok(&child_repo, &["config", "user.name", "Test"]);
    git_ok(&child_repo, &["config", "user.email", "t@e"]);
    std::fs::write(
        child_repo.join("c.txt"),
        "c
",
    )
    .unwrap();
    git_ok(&child_repo, &["add", "c.txt"]);
    git_ok(
        &child_repo,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "c"],
    );
    let super_repo = sub_root.path().join("super");
    git_ok(
        sub_root.path(),
        &["init", "-q", "-b", "main", super_repo.to_str().unwrap()],
    );
    git_ok(&super_repo, &["config", "user.name", "Test"]);
    git_ok(&super_repo, &["config", "user.email", "t@e"]);
    git_ok(
        &super_repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            child_repo.to_str().unwrap(),
            "sub",
        ],
    );
    let mod_wt = super_repo.join("sub");
    let mod_facts = crate::hands::git_facts(&mod_wt).unwrap();
    assert_eq!(detect_linked_scope(&mod_wt, &mod_facts), Ok(None));

    // 4. Detached-HEAD linked worktree: refused for RequireBranch, accepted for AllowDetached.
    let detached_oid = pair.host_rev("refs/heads/branch-a");
    git_ok(&pair.wt_a, &["checkout", "-q", "--detach", &detached_oid]);
    assert_eq!(
        stage_seat_store_for_box(&pair.scope, None, BranchPolicy::RequireBranch).unwrap_err(),
        StoreError::NoBranch {
            workspace: pair.wt_a.clone(),
        }
    );
    let gate_store =
        stage_seat_store_for_box(&pair.scope, None, BranchPolicy::AllowDetached).unwrap();
    assert!(gate_store.is_detached());
    assert_eq!(gate_store.reference(), "HEAD");
    assert_eq!(gate_store.baseline(), Some(detached_oid.as_str()));
    assert_eq!(
        gate_store.read_head().as_deref(),
        Some(detached_oid.as_str())
    );
    assert!(!gate_store.branch_moved());
    assert_eq!(
        promote_seat_commits_with("git", gate_store, &pair.scope).unwrap(),
        None
    );
}

/// Finding 15 (LOW): Invalid run IDs refuse fail-closed with `StoreError::InvalidRunId`
/// instead of silently turning run-anchor promotion off.
#[test]
fn invalid_run_id_refuses_staging_fail_closed() {
    let pair = LinkedPair::new();
    for bad in ["", ".", "..", "a..b", "a/b", "run with space"] {
        let err = stage_seat_store_for_box(&pair.scope, Some(bad), BranchPolicy::RequireBranch)
            .unwrap_err();
        assert_eq!(
            err,
            StoreError::InvalidRunId {
                run_id: bad.to_string(),
            },
            "bad run_id: {bad:?}"
        );
    }
}

/// Item 1 (HIGH): Editing and committing an existing tracked file (`base.txt`)
/// promotes cleanly with clean `git status`, preserves unrelated host-staged
/// files, and refuses BEFORE moving the host branch when host and seat stage
/// conflicting contents for the same path.
#[test]
fn promotion_merges_edits_to_tracked_files_preserves_unrelated_staged_and_aborts_on_conflict() {
    let pair = LinkedPair::new();

    // (a) Boxed seat edits and commits existing tracked file `base.txt`.
    let staged_a = pair.stage(None);
    let wt_store_a = staged_a.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store_a, "base.txt", "edited-by-seat-v2");
    let tip_a = run_in_private_wt(&pair.wt_a, &wt_store_a, &["rev-parse", "HEAD"]);
    let promo_a = promote_seat_commits_with("git", staged_a, &pair.scope)
        .unwrap()
        .expect("branch must promote");
    assert_eq!(promo_a.to, tip_a);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), tip_a);
    assert_eq!(
        git_ok(&pair.wt_a, &["status", "--porcelain"]),
        "",
        "worktree and host index must be completely clean after editing tracked file"
    );

    // (b) Unrelated host-staged file is preserved when seat edits & commits `base.txt`.
    let staged_b = pair.stage(None);
    let wt_store_b = staged_b.store_path().join("worktrees/wt-a");
    std::fs::write(pair.wt_a.join("host-only.txt"), "staged-by-host\n").unwrap();
    git_ok(&pair.wt_a, &["add", "host-only.txt"]);
    commit_in_private_wt(&pair.wt_a, &wt_store_b, "base.txt", "edited-by-seat-v3");
    let tip_b = run_in_private_wt(&pair.wt_a, &wt_store_b, &["rev-parse", "HEAD"]);
    let promo_b = promote_seat_commits_with("git", staged_b, &pair.scope)
        .unwrap()
        .expect("branch must promote");
    assert_eq!(promo_b.to, tip_b);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), tip_b);
    let cached = git_ok(&pair.wt_a, &["diff", "--cached", "--name-status"]);
    assert_eq!(
        cached, "A\thost-only.txt",
        "unrelated host-staged file must remain staged while edited base.txt is clean"
    );
    git_ok(&pair.wt_a, &["reset", "-q", "HEAD", "--", "host-only.txt"]);
    std::fs::remove_file(pair.wt_a.join("host-only.txt")).unwrap();

    // (c) Host and seat stage DIFFERENT contents for the SAME path `base.txt`:
    // promotion must refuse BEFORE moving the host branch!
    let baseline_c = pair.host_rev("refs/heads/branch-a");
    let staged_c = pair.stage(None);
    let wt_store_c = staged_c.store_path().join("worktrees/wt-a");
    std::fs::write(pair.wt_a.join("base.txt"), "host-staged-conflict\n").unwrap();
    git_ok(&pair.wt_a, &["add", "base.txt"]);
    commit_in_private_wt(
        &pair.wt_a,
        &wt_store_c,
        "base.txt",
        "seat-committed-conflict",
    );
    let kept = *promote_seat_commits_with("git", staged_c, &pair.scope).unwrap_err();
    match kept {
        KeptStore::Reclaimed {
            problem: StoreError::IndexConflict { reference, .. },
            path,
            ..
        } => {
            assert_eq!(reference, "refs/heads/branch-a");
            assert_eq!(
                pair.host_rev("refs/heads/branch-a"),
                baseline_c,
                "host branch MUST NOT advance when host-staged entry conflicts with seat commit"
            );
            assert!(
                git_ok(&pair.main, &["for-each-ref", "refs/brokkr/"]).is_empty(),
                "temporary promotion refs must be cleaned up on index conflict"
            );
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(IndexConflict), got {other:?}"),
    }
}

/// Item 3 (HIGH): Absent ref baselines emit `create <ref>\0<new>\0` in
/// `git update-ref -z`, so concurrent host creation between validation and
/// transaction commit fails atomically without overwriting the host anchor.
#[test]
fn absent_anchor_uses_create_so_concurrent_host_creation_refuses_atomically() {
    let pair = LinkedPair::new();
    let base_oid = pair.host_rev("refs/heads/branch-a");
    let staged = pair.stage(Some("run-cas-create"));
    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "base.txt", "seat-anchor-commit");
    let seat_tip = run_in_private_wt(&pair.wt_a, &wt_store, &["rev-parse", "HEAD"]);
    let anchor_ref = "refs/forge/keep/run-cas-create/x";
    git_ok(staged.store_path(), &["update-ref", anchor_ref, &seat_tip]);

    let shim = pair.git_shim(
        "fetch --no-tags",
        &format!(
            "git --git-dir '{}' update-ref '{anchor_ref}' '{base_oid}'",
            pair.scope.common_dir.display()
        ),
    );
    pair.assert_cas_conflict(&shim, staged);
    assert_eq!(pair.host_rev(anchor_ref), base_oid);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), base_oid);
}

/// Item 4 (HIGH): Re-verify worktree branch ownership at PROMOTION time so
/// switching the worktree away and checking out the branch in a sibling
/// mid-attempt refuses fail-closed without moving the sibling's branch or
/// rewriting the switched-away worktree's index.
#[test]
fn promotion_refuses_when_host_switches_worktree_away_or_checks_out_branch_in_sibling() {
    let pair = LinkedPair::new();
    let base_oid = pair.host_rev("refs/heads/branch-a");

    let staged = pair.stage_commit("base.txt", "mid-attempt-commit");
    git_ok(&pair.wt_a, &["checkout", "-q", "--detach", &base_oid]);
    git_ok(&pair.wt_b, &["checkout", "-q", "branch-a"]);
    let wt_a_index_before = std::fs::read(pair.scope.git_dir.join("index")).unwrap();

    let kept = *promote_seat_commits_with("git", staged, &pair.scope).unwrap_err();
    match kept {
        KeptStore::Reclaimed {
            problem: StoreError::BranchTaken {
                reference, other, ..
            },
            path,
            ..
        } => {
            assert_eq!(reference, "refs/heads/branch-a");
            assert_eq!(
                std::fs::canonicalize(&other).unwrap(),
                std::fs::canonicalize(pair.scope.common_dir.join("worktrees/wt-b")).unwrap()
            );
            assert_eq!(pair.host_rev("refs/heads/branch-a"), base_oid);
            assert_eq!(
                std::fs::read(pair.scope.git_dir.join("index")).unwrap(),
                wt_a_index_before
            );
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(BranchTaken), got {other:?}"),
    }

    git_ok(&pair.wt_b, &["checkout", "-q", "branch-b"]);
    git_ok(&pair.wt_a, &["checkout", "-q", "branch-a"]);
    let staged2 = pair.stage_commit("base.txt", "mid-attempt-commit-2");
    git_ok(&pair.wt_a, &["checkout", "-q", "--detach", &base_oid]);

    let kept2 = *promote_seat_commits_with("git", staged2, &pair.scope).unwrap_err();
    match kept2 {
        KeptStore::Reclaimed {
            problem: StoreError::HeadSwitched { reference, .. },
            path,
            ..
        } => {
            assert_eq!(reference, "refs/heads/branch-a");
            assert_eq!(pair.host_rev("refs/heads/branch-a"), base_oid);
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(HeadSwitched), got {other:?}"),
    }
}

/// Item 5 (HIGH): A `.git` file naming the parent repository's shared common
/// dir, OR a symlinked `--separate-git-dir` target (leaf or intermediate),
/// MUST refuse fail-closed and NEVER return `Ok(None)`.
#[test]
fn dot_git_file_to_parent_common_dir_or_symlinked_separate_git_dir_refuses_fail_closed() {
    let pair = LinkedPair::new();

    // (a) `.git` file pointing directly at parent repo's shared common dir.
    let redirected = pair.root.join("redirected-wt");
    std::fs::create_dir_all(&redirected).unwrap();
    std::fs::write(
        redirected.join(".git"),
        format!("gitdir: {}\n", pair.scope.common_dir.display()),
    )
    .unwrap();
    let facts = crate::hands::git_facts(&redirected).unwrap();
    assert!(
        matches!(
            detect_linked_scope(&redirected, &facts),
            Err(ScopeRefusal::SharedGitDir { .. })
        ),
        "redirected .git pointing at parent common dir must refuse fail-closed"
    );

    // (b) Symlinked `--separate-git-dir` target (leaf symlink & intermediate symlink).
    let sep_root = tempfile::tempdir().unwrap();
    let sep_root_canon = std::fs::canonicalize(sep_root.path()).unwrap();
    let real_git = sep_root_canon.join("real-git");
    let sep_wt = sep_root_canon.join("sep-wt");
    git_ok(
        &sep_root_canon,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            real_git.to_str().unwrap(),
            sep_wt.to_str().unwrap(),
        ],
    );
    let link_git = sep_root_canon.join("link-git");
    symlink(&real_git, &link_git).unwrap();
    std::fs::write(
        sep_wt.join(".git"),
        format!("gitdir: {}\n", link_git.display()),
    )
    .unwrap();
    let leaf_facts = crate::hands::git_facts(&sep_wt).unwrap();
    assert!(
        matches!(
            detect_linked_scope(&sep_wt, &leaf_facts),
            Err(ScopeRefusal::NonCanonical {
                role: ScopeRole::GitDir,
                ..
            })
        ),
        "leaf symlinked --separate-git-dir target must refuse fail-closed"
    );

    let real_holder = sep_root_canon.join("real-holder");
    std::fs::create_dir_all(&real_holder).unwrap();
    let nested_git = real_holder.join("nested-git");
    let sep_wt2 = sep_root_canon.join("sep-wt-2");
    git_ok(
        &sep_root_canon,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            nested_git.to_str().unwrap(),
            sep_wt2.to_str().unwrap(),
        ],
    );
    let link_holder = sep_root_canon.join("link-holder");
    symlink(&real_holder, &link_holder).unwrap();
    std::fs::write(sep_wt2.join(".git"), "gitdir: ../link-holder/nested-git\n").unwrap();
    let mid_facts = crate::hands::git_facts(&sep_wt2).unwrap();
    assert!(
        matches!(
            detect_linked_scope(&sep_wt2, &mid_facts),
            Err(ScopeRefusal::NonCanonical {
                role: ScopeRole::GitDir,
                ..
            })
        ),
        "intermediate symlinked --separate-git-dir component must refuse fail-closed"
    );
}

/// Item 7 (HIGH): An intermediate symlink at `refs/forge/keep` pointing to an
/// external directory containing `<run>/...` MUST refuse staging fail-closed
/// with `StoreError::SymlinkInSource`.
#[test]
fn symlinked_refs_forge_keep_intermediate_refuses_staging_fail_closed() {
    let pair = LinkedPair::new();
    let outside = tempfile::tempdir().unwrap();
    let outside_run = outside.path().join("run-sym/secret-anchor");
    std::fs::create_dir_all(outside_run.parent().unwrap()).unwrap();
    std::fs::write(&outside_run, "EXTERNAL-SECRET\n").unwrap();

    let forge_dir = pair.scope.common_dir.join("refs/forge");
    std::fs::create_dir_all(&forge_dir).unwrap();
    let keep_link = forge_dir.join("keep");
    symlink(outside.path(), &keep_link).unwrap();

    let err = stage_seat_store_for_box(&pair.scope, Some("run-sym"), BranchPolicy::RequireBranch)
        .unwrap_err();
    assert_eq!(
        err,
        StoreError::SymlinkInSource {
            path: keep_link.clone(),
        }
    );
    std::fs::remove_file(&keep_link).unwrap();
}

/// Item 8 (MEDIUM): Skip `common/info/refs`, open private loose refs with
/// `O_NONBLOCK` so a planted FIFO never blocks, and reject `.lock` / Git
/// `check-ref-format`-invalid run IDs.
#[test]
fn skip_info_refs_nonblock_fifo_and_reject_lock_run_ids() {
    let pair = LinkedPair::new();
    let info_dir = pair.scope.common_dir.join("info");
    std::fs::create_dir_all(&info_dir).unwrap();
    let sib_oid = pair.host_rev("refs/heads/branch-b");
    std::fs::write(
        info_dir.join("refs"),
        format!("{sib_oid}\trefs/heads/branch-b\n"),
    )
    .unwrap();
    std::fs::write(info_dir.join("exclude"), "*.tmp\n").unwrap();

    let staged = pair.stage(None);
    assert!(
        !staged.store_path().join("info/refs").exists(),
        "common/info/refs MUST NOT be copied into the private store"
    );
    assert!(
        staged.store_path().join("info/exclude").is_file(),
        "legitimate common/info/exclude must still be copied"
    );

    let loose_branch = staged.store_path().join("refs/heads/branch-a");
    let _ = std::fs::remove_file(&loose_branch);
    let _ = std::fs::remove_file(staged.store_path().join("packed-refs"));
    let status = std::process::Command::new("mkfifo")
        .arg(&loose_branch)
        .status()
        .unwrap();
    assert!(status.success(), "mkfifo must succeed");
    assert_eq!(
        staged.read_head(),
        None,
        "FIFO at private loose ref must return None immediately without blocking"
    );

    for bad in ["x.lock", ".hidden", "trailing.", "a@{b}", "a..b"] {
        assert!(!is_valid_run_id(bad), "run_id {bad:?} must be rejected");
        assert_eq!(
            stage_seat_store_for_box(&pair.scope, Some(bad), BranchPolicy::RequireBranch)
                .unwrap_err(),
            StoreError::InvalidRunId {
                run_id: bad.to_string(),
            }
        );
    }
}

/// Item 10 (L2): Post-promotion cleanup failure returns distinct typed
/// `KeptStore::CleanupAfterPromotion` rather than `KeptStore::Unreclaimed`
/// claiming commits were not promoted, and pins new variant display strings.
#[test]
fn post_promotion_cleanup_failure_returns_cleanup_after_promotion_variant() {
    let pair = LinkedPair::new();
    let staged = pair.stage_commit("base.txt", "promoted-before-cleanup");
    let tip = staged.read_head().unwrap();
    let trusted_path = staged.trusted_path().to_path_buf();
    let store_path = staged.store_path().to_path_buf();

    let backup = pair.root.join("trusted-backup");
    std::fs::rename(&trusted_path, &backup).unwrap();
    std::fs::create_dir(&trusted_path).unwrap();

    let kept = *promote_seat_commits_with("git", staged, &pair.scope).unwrap_err();
    match &kept {
        KeptStore::CleanupAfterPromotion {
            problem:
                StoreError::UnsafeCleanup {
                    reason: CleanupReason::IdentityChanged { .. },
                    ..
                },
            path,
            reference,
        } => {
            assert_eq!(path, &store_path);
            assert!(path.is_dir(), "the reported private store must still exist");
            assert_eq!(reference, "refs/heads/branch-a");
            assert_eq!(
                pair.host_rev("refs/heads/branch-a"),
                tip,
                "commits must already be promoted on the host branch"
            );
            let msg = kept.to_string();
            assert!(
                msg.contains("promoted commits to refs/heads/branch-a"),
                "{msg}"
            );
            assert!(msg.contains("already on refs/heads/branch-a"), "{msg}");
            let _ = std::fs::remove_dir_all(path);
            let _ = std::fs::remove_dir_all(&trusted_path);
        }
        other => panic!("expected CleanupAfterPromotion(UnsafeCleanup), got {other:?}"),
    }

    let hs = StoreError::HeadSwitched {
        workspace: PathBuf::from("/ws"),
        reference: "refs/heads/a".into(),
        current: Some("refs/heads/other".into()),
    }
    .to_string();
    assert!(
        hs.contains("no longer has refs/heads/a checked out"),
        "{hs}"
    );
    assert!(hs.contains("refs/heads/other"), "{hs}");

    let ic = StoreError::IndexConflict {
        workspace: PathBuf::from("/ws"),
        reference: "refs/heads/a".into(),
        stderr: "Entry base.txt would be overwritten".into(),
    }
    .to_string();
    assert!(
        ic.contains("without overwriting host-staged changes"),
        "{ic}"
    );
    assert!(ic.contains("before moving any host ref"), "{ic}");
}

#[test]
fn promotion_rechecks_branch_owner_after_fetch() {
    let pair = LinkedPair::new();
    let base = pair.host_rev("refs/heads/branch-a");
    let staged = pair.stage_commit("seat.txt", "private work");
    let saved_index = pair.root.join("detached-index");
    let index = pair.scope.git_dir.join("index");
    let shim = pair.git_shim(
        "fetch --no-tags",
        &format!(
            "git -C '{}' checkout -q --detach '{base}'; git -C '{}' checkout -q branch-a; cp '{}' '{}'",
            pair.wt_a.display(), pair.wt_b.display(), index.display(), saved_index.display(),
        ),
    );
    let refused =
        *promote_seat_commits_with(shim.to_str().unwrap(), staged, &pair.scope).unwrap_err();
    let KeptStore::Reclaimed {
        problem: StoreError::BranchTaken {
            reference, other, ..
        },
        path,
        ..
    } = refused
    else {
        panic!("expected the sibling branch ownership refusal, got {refused:?}");
    };
    assert_eq!(reference, "refs/heads/branch-a");
    assert_eq!(other, pair.scope.common_dir.join("worktrees/wt-b"));
    std::fs::remove_dir_all(path).unwrap();
    assert_eq!(pair.host_rev("refs/heads/branch-a"), base);
    assert_eq!(
        std::fs::read(index).unwrap(),
        std::fs::read(saved_index).unwrap()
    );
    assert!(!pair.scope.git_dir.join("index.lock").exists());
    pair.assert_no_temporary_refs();
}

#[test]
fn active_host_index_lock_refuses_promotion_and_keeps_index() {
    let pair = LinkedPair::new();
    let base = pair.host_rev("refs/heads/branch-a");
    let staged = pair.stage_commit("seat.txt", "private work");
    let index = pair.scope.git_dir.join("index");
    let before = std::fs::read(&index).unwrap();
    let lock = pair.scope.git_dir.join("index.lock");
    std::fs::write(&lock, "host writer").unwrap();

    let kept = *promote_seat_commits(staged, &pair.scope).unwrap_err();
    let KeptStore::Reclaimed {
        problem: StoreError::HostIndexLock { path: locked, .. },
        path,
        ..
    } = kept
    else {
        panic!("expected host index lock refusal, got {kept:?}");
    };
    assert_eq!(locked, lock);
    assert_eq!(std::fs::read_to_string(lock).unwrap(), "host writer");
    assert_eq!(std::fs::read(index).unwrap(), before);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), base);
    pair.assert_no_temporary_refs();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn preexisting_host_staged_entries_stay_out_of_the_seat_commit() {
    let pair = LinkedPair::new();
    std::fs::write(pair.wt_a.join("host-only.txt"), "staged before admission\n").unwrap();
    git_ok(&pair.wt_a, &["add", "host-only.txt"]);
    let staged = pair.stage_commit("seat.txt", "private work");

    let promotion = promote_seat_commits(staged, &pair.scope).unwrap().unwrap();
    assert_eq!(
        git_ok(&pair.wt_a, &["ls-tree", "--name-only", &promotion.to]),
        "base.txt\nseat.txt"
    );
    assert_eq!(
        git_ok(&pair.wt_a, &["diff", "--cached", "--name-status"]),
        "A\thost-only.txt"
    );
    assert!(!pair.scope.git_dir.join("index.lock").exists());
}

#[test]
fn branch_ownership_refuses_a_worktree_inventory_it_cannot_read() {
    let pair = LinkedPair::new();
    let worktrees = pair.scope.common_dir.join("worktrees");
    // A non-directory causes read_dir to fail even when tests run as root.
    std::fs::rename(&worktrees, pair.root.join("saved-worktrees")).unwrap();
    std::fs::write(&worktrees, "").unwrap();
    let refused = super::store::other_checkout_on("git", &pair.scope, "refs/heads/branch-a");
    assert!(
        matches!(refused, Err(StoreError::WorktreeInventory { path, .. }) if path == worktrees)
    );
}

fn checkout_redirected_to(root: &Path, target: &Path) -> PathBuf {
    let checkout = root.join("redirected");
    std::fs::create_dir(&checkout).unwrap();
    std::fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", target.display()),
    )
    .unwrap();
    checkout
}

#[test]
fn subdirectory_refuses_a_containing_gitfile_pointed_at_shared_common() {
    let pair = LinkedPair::new();
    let checkout = checkout_redirected_to(&pair.root, &pair.scope.common_dir);
    let subdir = checkout.join("subdir/nested");
    std::fs::create_dir_all(&subdir).unwrap();
    let facts = crate::hands::git_facts(&subdir).unwrap();
    assert_eq!(facts.git_dir, facts.common_dir);
    assert_eq!(
        detect_linked_scope(&subdir, &facts),
        Err(ScopeRefusal::SharedGitDir {
            git_dir: pair.scope.common_dir.clone(),
        })
    );
}

#[test]
fn gitfile_to_bare_common_with_worktrees_is_refused() {
    let pair = LinkedPair::new();
    let bare = pair.root.join("repo.git");
    git_ok(
        &pair.root,
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    std::fs::create_dir(bare.join("worktrees")).unwrap();
    let checkout = checkout_redirected_to(&pair.root, &bare);
    assert_eq!(
        detect_linked_scope(&checkout, &crate::hands::git_facts(&checkout).unwrap()),
        Err(ScopeRefusal::SharedGitDir { git_dir: bare })
    );
}

#[test]
fn gitfile_to_foreign_dot_git_without_worktrees_is_refused() {
    let pair = LinkedPair::new();
    let foreign = pair.root.join("foreign");
    git_ok(&pair.root, &["init", "-q", foreign.to_str().unwrap()]);
    let git_dir = foreign.join(".git");
    let checkout = checkout_redirected_to(&pair.root, &git_dir);
    assert_eq!(
        detect_linked_scope(&checkout, &crate::hands::git_facts(&checkout).unwrap()),
        Err(ScopeRefusal::SharedGitDir { git_dir })
    );
}

fn after_commit_failure(pair: &LinkedPair, shim: &Path) -> StoreError {
    let staged = pair.stage_commit("seat.txt", "private work");
    let tip = staged.read_head().unwrap();
    let store_path = staged.store_path().to_path_buf();
    let kept = *promote_seat_commits_with(shim.to_str().unwrap(), staged, &pair.scope).unwrap_err();
    let KeptStore::SettlementAfterPromotion {
        problem,
        path,
        reference,
    } = kept
    else {
        panic!("expected a post-promotion settlement failure, got {kept:?}");
    };
    assert_eq!(reference, "refs/heads/branch-a");
    assert_eq!(pair.host_rev(&reference), tip);
    assert_eq!(path, store_path);
    assert!(path.is_dir());
    assert!(!pair.scope.git_dir.join("index.lock").exists());
    std::fs::remove_dir_all(path).unwrap();
    problem
}

#[test]
fn index_install_failure_says_the_host_ref_transaction_committed() {
    let pair = LinkedPair::new();
    let index = pair.scope.git_dir.join("index");
    let lock = pair.scope.git_dir.join("index.lock");
    let shim = pair.git_shim(
        "update-ref -m",
        &format!(
            "test -f '{}'; git \"$@\"; rm '{}'; mkdir '{}'; exit 0",
            lock.display(),
            index.display(),
            index.display()
        ),
    );
    assert!(matches!(
        after_commit_failure(&pair, &shim),
        StoreError::InstallHostIndex { path, .. } if path == index
    ));
    pair.assert_no_temporary_refs();
}

#[test]
fn private_index_initialization_failure_refuses_admission() {
    let pair = LinkedPair::new();
    let shim = pair.git_shim("read-tree", "echo index-refused >&2; exit 1");
    let refused = super::store::stage_seat_store_with(
        shim.to_str().unwrap(),
        &pair.scope,
        StageOptions {
            isolate_worktree: true,
            ..StageOptions::default()
        },
        tempfile::tempdir,
    )
    .unwrap_err();
    assert!(matches!(
        refused,
        StoreError::GitFailed { args, stderr }
            if args.iter().any(|arg| arg == "read-tree") && stderr == "index-refused"
    ));
}

#[test]
fn promotion_creates_the_unborn_branch_and_installs_its_first_index() {
    let pair = LinkedPair::new();
    let reference = "refs/heads/unborn";
    git_ok(&pair.wt_a, &["symbolic-ref", "HEAD", reference]);
    git_ok(&pair.wt_a, &["read-tree", "--empty"]);
    let staged = pair.stage_commit("first.txt", "first commit");
    let tip = staged.read_head().unwrap();

    assert_eq!(
        promote_seat_commits(staged, &pair.scope).unwrap(),
        Some(Promotion {
            reference: reference.into(),
            from: None,
            to: tip.clone(),
        })
    );
    assert_eq!(pair.host_rev(reference), tip);
    assert_eq!(git_ok(&pair.wt_a, &["ls-files"]), "first.txt");
    pair.assert_no_temporary_refs();
}
