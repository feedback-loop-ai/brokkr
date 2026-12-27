//! Decision 0138 Ruling 7 (Slice 2 / #851) workspace-box tests:
//! verifies fd-backed private-common-dir mounts, fail-closed drift/unheld-dir
//! checks, and hostile-seat boundary proofs in real Linux namespaces.

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::hands::private_common::slice2_tests::{git_ok, LinkedPair};
use crate::hands::private_common::{
    promote_seat_commits, stage_seat_store_for_box, BranchPolicy, GitScope, KeptStore,
    ScopeRefusal, StoreError, ALTERNATES_FILE, COMMONDIR_FILE, CONFIG_FILE, HEAD_FILE, MASK_FILE,
};
use crate::hands::sealed::Drifted;
use crate::hands::{
    boundary_evidence_required, execute, git_facts, require_bwrap, seal, skip_boundary_proof, Bind,
    BindMode, HandsSpec, PrivateCommon, Session,
};
use crate::hands_data::Source;

struct BoxFixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    main: PathBuf,
    wt_a: PathBuf,
    wt_b: PathBuf,
    scope: GitScope,
    artifacts: PathBuf,
    home: PathBuf,
}

impl BoxFixture {
    fn new() -> Self {
        let pair = LinkedPair::new();
        let artifacts = pair.root.join("artifacts");
        let home = pair.root.join("home");
        for d in [&artifacts, &home] {
            std::fs::create_dir_all(d).unwrap();
        }
        Self {
            dir: pair.dir,
            root: pair.root,
            main: pair.main,
            wt_a: pair.wt_a,
            wt_b: pair.wt_b,
            scope: pair.scope,
            artifacts,
            home,
        }
    }

    fn seal_with_facts(&self, facts: &crate::hands::GitFacts, private: PrivateCommon) -> Sealed {
        seal(&HandsSpec::default(), &self.home, &self.wt_a, facts, None)
            .with_private_common(private)
    }

    fn stage(&self, run_id: &str) -> (crate::hands::SeatGitStore, Sealed) {
        let staged =
            stage_seat_store_for_box(&self.scope, Some(run_id), BranchPolicy::RequireBranch)
                .unwrap();
        let reach = self.seal_with_facts(&git_facts(&self.wt_a).unwrap(), staged.private_common());
        (staged, reach)
    }

    fn build_box(&self, reach: &Sealed) -> std::io::Result<Boxed> {
        self.build_box_with(reach, &HandsSpec::default(), None)
    }

    fn build_box_with(
        &self,
        reach: &Sealed,
        spec: &HandsSpec,
        bundle_root: Option<&Path>,
    ) -> std::io::Result<Boxed> {
        let session_dir = self.root.join("session");
        std::fs::create_dir_all(&session_dir).unwrap();
        let held = session::Anchor::open(&session_dir).unwrap();
        let scratch = held.below(Path::new("call")).unwrap();
        let workspace = Workspace {
            spec,
            workdir: &self.wt_a,
            artifacts: &self.artifacts,
            sealed: reach,
            scratch: &scratch,
            writes: OverlayWrites::Ram,
            identity: &[],
            bundle_root,
            masks: sealed::Masks::Named,
        };
        crate::hands::tests::allow_boxed_without_sysfs();
        workspace.boxed(&["true".to_string()])
    }
}

pub(super) fn describe_mounts(boxed: &Boxed) -> Vec<(String, PathBuf, PathBuf)> {
    let mut out = Vec::new();
    let argv = boxed.argv();
    let mut i = 0;
    while i + 2 < argv.len() {
        let flag = argv[i].as_str();
        if matches!(flag, "--bind-fd" | "--ro-bind-fd") {
            let fd: i32 = argv[i + 1].parse().unwrap();
            let host = boxed
                .held()
                .iter()
                .find(|(_, owned)| owned.as_raw_fd() == fd)
                .map(|(p, _)| p.clone())
                .unwrap();
            out.push((flag.to_string(), host, PathBuf::from(&argv[i + 2])));
            i += 3;
        } else if matches!(
            flag,
            "--bind" | "--bind-try" | "--ro-bind" | "--ro-bind-try"
        ) {
            out.push((
                flag.to_owned(),
                argv[i + 1].clone().into(),
                argv[i + 2].clone().into(),
            ));
            i += 3;
        } else if flag == "--overlay-src" {
            let host = Path::new(&argv[i + 1]);
            if !host.starts_with("/proc/self/fd") {
                out.push((flag.to_owned(), host.to_path_buf(), PathBuf::new()));
            }
            i += 2;
        } else if flag == "--tmpfs" {
            out.push((
                flag.to_string(),
                PathBuf::new(),
                PathBuf::from(&argv[i + 1]),
            ));
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

#[test]
fn workspace_host_mounts_covers_the_complete_box_mount_plan() {
    use crate::hands::workspace_host_mounts;
    use std::collections::BTreeSet;

    let fx = BoxFixture::new();
    let (staged, _) = fx.stage("run-1");
    let declared = fx.root.join("toolchain");
    let bundle = fx.root.join("bundle");
    for path in [&declared, &bundle] {
        std::fs::create_dir(path).unwrap();
    }
    let spec = HandsSpec {
        binds: vec![Bind {
            path: declared.display().to_string(),
            mode: BindMode::Overlay,
            mask: Vec::new(),
        }],
        ..HandsSpec::default()
    };
    let engine_mounts = [
        "home",
        "tmp",
        "etc/passwd",
        "etc/group",
        "etc/hosts",
        "etc/nsswitch.conf",
    ]
    .map(|name| fx.root.join("session/call").join(name))
    .into_iter()
    .chain([bundle.clone()])
    .collect::<BTreeSet<_>>();

    let check_plan = |reach: &Sealed, allow_parent_cover: bool| {
        let boxed = fx.build_box_with(reach, &spec, Some(&bundle)).unwrap();
        let actual = describe_mounts(&boxed)
            .into_iter()
            .filter(|(_, host, _)| !host.as_os_str().is_empty())
            .map(|(_, host, _)| host)
            .collect::<BTreeSet<_>>();
        assert!(engine_mounts.is_subset(&actual), "{actual:?}");
        let guarded = workspace_host_mounts(reach);
        let sealed: Vec<_> = actual.difference(&engine_mounts).collect();
        let unguarded: Vec<_> = sealed
            .iter()
            .filter(|mount| !guarded.iter().any(|root| mount.starts_with(root)))
            .collect();
        assert_eq!(unguarded, Vec::<&&PathBuf>::new());
        let absent: Vec<_> = guarded
            .iter()
            .filter(|root| {
                !sealed.iter().any(|mount| {
                    mount.starts_with(root) || (allow_parent_cover && root.starts_with(mount))
                })
            })
            .collect();
        assert_eq!(absent, Vec::<&&Path>::new());
        actual
    };

    let private_reach = seal(
        &spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    )
    .with_private_common(staged.private_common());
    check_plan(&private_reach, false);

    // Cover the ordinary git branch (without private_common) so its
    // `common_outside` mount is compared too.
    let ordinary_reach = seal(
        &spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    );
    let common_outside = ordinary_reach
        .common_outside()
        .expect("linked worktree without private_common mounts common_outside");
    let ordinary_actual = check_plan(&ordinary_reach, true);
    assert!(
        ordinary_actual.contains(common_outside),
        "ordinary git branch must mount common_outside: {ordinary_actual:?}"
    );
}

#[test]
fn workspace_box_mounts_private_common_dir_and_shared_objects_read_only() {
    let fx = BoxFixture::new();
    let (staged, reach) = fx.stage("run-1");

    let boxed = fx.build_box(&reach).unwrap();
    let mounts = describe_mounts(&boxed);
    let common = &fx.scope.common_dir;
    let git_dir = &fx.scope.git_dir;
    let store = staged.store_path();
    let trusted = staged.trusted_path();

    let has = |flag: &str, host: PathBuf, target: PathBuf| {
        mounts
            .iter()
            .any(|(f, h, t)| f == flag && h == &host && t == &target)
    };

    // Shared objects read-only; shared common_dir itself and sibling worktrees NEVER mounted.
    assert!(has(
        "--ro-bind-fd",
        common.join("objects"),
        common.join("objects")
    ));
    assert!(!mounts.iter().any(|(_, _, t)| t == common));
    assert!(!mounts.iter().any(|(_, _, t)| t == &common.join("refs")));
    assert!(!mounts
        .iter()
        .any(|(_, _, t)| t == &common.join("worktrees/wt-b")));

    // Private store mounted RW, with config/HEAD/alternates/config.worktree masked RO and hooks tmpfs.
    assert!(has("--bind-fd", store.to_path_buf(), store.to_path_buf()));
    assert!(has(
        "--ro-bind-fd",
        trusted.join(CONFIG_FILE),
        store.join("config")
    ));
    assert!(has(
        "--ro-bind-fd",
        trusted.join(HEAD_FILE),
        store.join("HEAD")
    ));
    // The live files are never a mount source: git replaces them at will.
    for live in ["config", "HEAD"] {
        assert!(!mounts.iter().any(|(_, h, _)| h == &common.join(live)));
    }
    assert!(has(
        "--ro-bind-fd",
        trusted.join(MASK_FILE),
        store.join("config.worktree")
    ));
    assert!(has(
        "--ro-bind-fd",
        trusted.join(ALTERNATES_FILE),
        store.join("objects/info/alternates")
    ));
    assert!(has("--tmpfs", PathBuf::new(), store.join("hooks")));

    // Private per-worktree admin bound over `<common>/worktrees/wt-a`, with host HEAD/gitdir/commondir/config masked RO.
    assert!(has(
        "--bind-fd",
        store.join("worktrees/wt-a"),
        git_dir.to_path_buf()
    ));
    assert!(has(
        "--ro-bind-fd",
        git_dir.join("HEAD"),
        git_dir.join("HEAD")
    ));
    assert!(has(
        "--ro-bind-fd",
        git_dir.join("gitdir"),
        git_dir.join("gitdir")
    ));
    assert!(has(
        "--ro-bind-fd",
        trusted.join(COMMONDIR_FILE),
        git_dir.join("commondir")
    ));
    assert!(has(
        "--ro-bind-fd",
        trusted.join(MASK_FILE),
        git_dir.join("config")
    ));
    assert!(has(
        "--ro-bind-fd",
        trusted.join(MASK_FILE),
        git_dir.join("config.worktree")
    ));
    // Q111: the default hooks tmpfs lives on the common directory's hooks,
    // never on the per-worktree administration directory's.
    assert!(!has("--tmpfs", PathBuf::new(), git_dir.join("hooks")));
    // Commission 1088b15 item 1: the linked worktree's `.git` gitfile in the
    // writable worktree is a read-only self bind, so the seat cannot replace
    // or re-point it.
    let gitfile = fx.wt_a.join(".git");
    let gitfile_at = mounts
        .iter()
        .position(|(f, h, t)| f == "--ro-bind-fd" && h == &gitfile && t == &gitfile)
        .unwrap_or_else(|| panic!("missing .git gitfile self bind: {mounts:?}"));
    // Commission 1088b17 item 1: the scoped linked-worktree branch's git entry
    // self bind precedes the private common store's mounts, and no later mount
    // at or above the gitfile shadows it.
    let store_at = mounts
        .iter()
        .position(|(f, h, t)| {
            f == "--bind-fd" && h == &store.to_path_buf() && t == &store.to_path_buf()
        })
        .unwrap_or_else(|| panic!("missing private store bind: {mounts:?}"));
    assert!(
        gitfile_at < store_at,
        "gitfile self bind must precede private store mounts: {mounts:?}"
    );
    for (at, (flag, _, target)) in mounts.iter().enumerate().skip(gitfile_at + 1) {
        assert!(
            flag == "--tmpfs" || !(*target == gitfile || gitfile.starts_with(target.as_path())),
            "mount {at} at or above the gitfile shadows mount {gitfile_at}: {mounts:?}"
        );
    }
}

#[test]
fn workspace_box_refuses_drifted_or_unheld_private_common_dir() {
    let fx = BoxFixture::new();
    let spec = HandsSpec::default();
    let staged = stage_seat_store_for_box(&fx.scope, None, BranchPolicy::RequireBranch).unwrap();

    // 1. Unsealed identity on PrivateCommon refuses as Drifted::Unsealed.
    let unsealed = seal(
        &spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    )
    .with_private_common(PrivateCommon::new(
        Source::new(staged.store_path().to_path_buf(), None),
        Source::new(staged.trusted_path().to_path_buf(), None),
    ));
    let err = fx.build_box(&unsealed).unwrap_err();
    assert_eq!(
        *err.into_inner().unwrap().downcast::<Drifted>().unwrap(),
        Drifted::Unsealed
    );
    let no_trusted_id = seal(
        &spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    )
    .with_private_common(PrivateCommon::new(
        staged.private_common().store().clone(),
        Source::new(staged.trusted_path().to_path_buf(), None),
    ));
    let err = fx.build_box(&no_trusted_id).unwrap_err();
    assert_eq!(
        *err.into_inner().unwrap().downcast::<Drifted>().unwrap(),
        Drifted::Unsealed
    );
    let no_git = fx.seal_with_facts(&crate::hands::GitFacts::default(), staged.private_common());
    let err = fx.build_box(&no_git).unwrap_err();
    assert_eq!(
        *err.into_inner().unwrap().downcast::<Drifted>().unwrap(),
        Drifted::Unsealed
    );

    // 2. Replacing `<store>/worktrees/wt-a` with a regular file refuses as Drifted::UnheldDir.
    let reach = seal(
        &spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    )
    .with_private_common(staged.private_common());
    let wt_store = staged.store_path().join("worktrees/wt-a");
    std::fs::remove_dir_all(&wt_store).unwrap();
    std::fs::write(&wt_store, "not-a-dir").unwrap();
    let err = fx.build_box(&reach).unwrap_err();
    let drifted = *err.into_inner().unwrap().downcast::<Drifted>().unwrap();
    assert_eq!(drifted, Drifted::UnheldDir(wt_store.clone()));
    assert!(drifted.to_string().contains("is not one directory"));

    // 3. Replacing the staged store directory with another directory refuses as Drifted::Moved.
    let store_path = staged.store_path().to_path_buf();
    let displaced = store_path.with_extension("displaced");
    // Keep the original inode allocated while creating the replacement dir so
    // ext4/tmpfs cannot recycle the same inode number for `store_path`.
    std::fs::rename(&store_path, &displaced).unwrap();
    std::fs::create_dir(&store_path).unwrap();
    let err = fx.build_box(&reach).unwrap_err();
    let drifted = *err.into_inner().unwrap().downcast::<Drifted>().unwrap();
    assert_eq!(drifted, Drifted::Moved(store_path.clone()));
    let _ = std::fs::remove_dir_all(&store_path);
    let _ = std::fs::remove_dir_all(&displaced);
}

/// Git replaces the shared `config` and `HEAD` by renaming over them, so a
/// box that mounted the live files would hold mounts of deleted files, and
/// every box nested in it would refuse. Both are replaced while the box runs.
#[test]
fn shared_config_and_head_replaced_while_a_box_runs_leave_no_deleted_mount() {
    if !require_bwrap().is_ok_and(crate::namespace::namespace_probe) {
        let reason = "this environment cannot create a bubblewrap namespace";
        skip_boundary_proof(boundary_evidence_required(), reason);
        return;
    }
    let fx = BoxFixture::new();
    let (_staged, reach) = fx.stage("run-replaced");
    let session = Session::placed_under(fx.dir.path(), &fx.wt_a, "replaced");
    let (ready, replaced) = (fx.wt_a.join("ready"), fx.wt_a.join("replaced"));
    let common = fx.scope.common_dir.clone();
    let replacer = std::thread::spawn({
        let (ready, replaced) = (ready.clone(), replaced.clone());
        move || {
            for _ in 0..200 {
                if ready.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            for name in ["config", "HEAD"] {
                let next = common.join(format!("{name}.next"));
                std::fs::copy(common.join(name), &next).unwrap();
                std::fs::rename(&next, common.join(name)).unwrap();
            }
            std::fs::write(&replaced, "").unwrap();
        }
    });
    let script = "touch ready; for _ in $(seq 200); do [ -e replaced ] && break; sleep 0.05; done; \
                  [ -e replaced ] || exit 97; grep deleted /proc/self/mountinfo; git status --short >/dev/null";
    let ran = execute(
        &HandsSpec::default(),
        &fx.wt_a,
        &fx.artifacts,
        &reach,
        &session,
        script,
        Duration::from_secs(30),
    )
    .unwrap();
    replacer.join().unwrap();
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert!(!ran.render().contains("deleted"), "{}", ran.render());
}

#[test]
fn hostile_seat_in_real_namespace_cannot_harm_sibling_or_objects_and_promotes_cleanly() {
    if !require_bwrap().is_ok_and(crate::namespace::namespace_probe) {
        let reason = "this environment cannot create a bubblewrap namespace";
        skip_boundary_proof(boundary_evidence_required(), reason);
        return;
    }
    let fx = BoxFixture::new();
    let (staged, reach) = fx.stage("run-box");
    let spec = HandsSpec::default();
    let session = Session::placed_under(fx.dir.path(), &fx.wt_a, "hostile");
    let timeout = Duration::from_secs(30);

    let sibling_before = git_ok(&fx.main, &["rev-parse", "refs/heads/branch-b"]);
    let sibling_admin = fx.scope.common_dir.join("worktrees/wt-b");
    let objects_dir = fx.scope.common_dir.join("objects");
    let sample_obj = first_object_file(&objects_dir);
    let sample_bytes = std::fs::read(&sample_obj).unwrap();

    // 1. Hostile commands inside the real namespace box.
    let hostile = format!(
        "git worktree prune && \
         (! git show-ref --verify --quiet refs/heads/branch-b) && \
         (! git branch -D branch-b 2>/dev/null) && \
         git update-ref -d refs/heads/branch-b && \
         (rm -f '{}' 2>/dev/null && exit 99 || true) && \
         (echo corrupt > '{}' 2>/dev/null && exit 98 || true) && \
         echo ok > boxed.txt && \
         git -c commit.gpgsign=false add boxed.txt && \
         git -c user.name=Seat -c user.email=s@e -c commit.gpgsign=false commit -q -m 'boxed commit'",
        sample_obj.display(),
        sample_obj.display()
    );
    let ran = execute(
        &spec,
        &fx.wt_a,
        &fx.artifacts,
        &reach,
        &session,
        &hostile,
        timeout,
    )
    .unwrap();
    assert_eq!(ran.exit_code, 0, "{}", ran.render());

    // Sibling admin, sibling directory, sibling branch, and shared objects are 100% intact.
    assert!(sibling_admin.is_dir());
    assert!(fx.wt_b.is_dir());
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/branch-b"]),
        sibling_before
    );
    assert_eq!(std::fs::read(&sample_obj).unwrap(), sample_bytes);

    // 2. Promote legitimate commit cleanly and verify host visibility & clean index.
    let promoted = promote_seat_commits(staged, &fx.scope).unwrap().unwrap();
    assert_eq!(promoted.reference, "refs/heads/branch-a");
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/branch-a"]),
        promoted.to
    );
    assert_eq!(git_ok(&fx.wt_a, &["status", "--porcelain"]), "");

    assert_concurrent_host_move_refuses_in_namespace(&fx, &spec, &session, timeout, &promoted.to);
}

fn assert_concurrent_host_move_refuses_in_namespace(
    fx: &BoxFixture,
    spec: &HandsSpec,
    session: &Session,
    timeout: Duration,
    promoted_tip: &str,
) {
    // 3. Concurrent host branch move fails closed without clobbering host's new tip.
    let staged2 = stage_seat_store_for_box(&fx.scope, None, BranchPolicy::RequireBranch).unwrap();
    let reach2 = seal(
        spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    )
    .with_private_common(staged2.private_common());
    let ran2 = execute(
        spec,
        &fx.wt_a,
        &fx.artifacts,
        &reach2,
        session,
        "echo two > two.txt && git -c commit.gpgsign=false add two.txt && \
         git -c user.name=Seat -c user.email=s@e -c commit.gpgsign=false commit -q -m 'two'",
        timeout,
    )
    .unwrap();
    assert_eq!(ran2.exit_code, 0, "{}", ran2.render());
    // Host moves branch-a concurrently.
    let host_commit = git_ok(
        &fx.main,
        &[
            "commit-tree",
            &git_ok(&fx.main, &["rev-parse", "HEAD^{tree}"]),
            "-p",
            promoted_tip,
            "-m",
            "host concurrent",
        ],
    );
    git_ok(
        &fx.main,
        &["update-ref", "refs/heads/branch-a", &host_commit],
    );
    let err = *promote_seat_commits(staged2, &fx.scope).unwrap_err();
    match err {
        KeptStore::Reclaimed {
            problem: StoreError::Moved { .. },
            path,
            ..
        } => {
            let _ = std::fs::remove_dir_all(path);
        }
        other => panic!("expected Reclaimed(Moved), got {other:?}"),
    }
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/branch-a"]),
        host_commit
    );
}

fn first_object_file(objects: &Path) -> PathBuf {
    for entry in std::fs::read_dir(objects).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() && name.len() == 2 {
            if let Some(file) = std::fs::read_dir(&path)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| p.is_file())
            {
                return file;
            }
        }
    }
    panic!(
        "expected at least one loose object under {}",
        objects.display()
    );
}

#[test]
fn git_private_refuses_missing_git_or_non_administrative_git_dir() {
    let fx = BoxFixture::new();
    let staged = stage_seat_store_for_box(&fx.scope, None, BranchPolicy::RequireBranch).unwrap();
    let spec = HandsSpec::default();
    let mut ns = Namespace::open(Profile::Workspace, false);
    let mut prot = evidence::Protected::observe(&fx.artifacts, &fx.wt_a).unwrap();

    // Missing git metadata on Sealed refuses with MissingGitMetadata (downcast typed variant).
    let no_git = fx.seal_with_facts(&crate::hands::GitFacts::default(), staged.private_common());
    let err = git(&mut ns, &mut prot, &no_git, &fx.wt_a).unwrap_err();
    assert_eq!(
        err.get_ref().and_then(|e| e.downcast_ref::<ScopeRefusal>()),
        Some(&ScopeRefusal::MissingGitMetadata {
            workspace: fx.wt_a.clone(),
        })
    );

    // Non-administrative git_dir refuses with NotAdministrative (downcast typed variant).
    let bad_facts = crate::hands::GitFacts {
        git_dir: Some(fx.scope.common_dir.clone()),
        common_dir: Some(fx.scope.common_dir.clone()),
        identity: Vec::new(),
    };
    let bad_git = seal(&spec, &fx.home, &fx.wt_a, &bad_facts, None)
        .with_private_common(staged.private_common());
    let err = git(&mut ns, &mut prot, &bad_git, &fx.wt_a).unwrap_err();
    assert_eq!(
        err.get_ref().and_then(|e| e.downcast_ref::<ScopeRefusal>()),
        Some(&ScopeRefusal::NotAdministrative {
            git_dir: fx.scope.common_dir.clone(),
            administrative: fx.scope.common_dir.join("worktrees"),
        })
    );
}

#[test]
fn private_build_checks_host_common_config_before_store_mounts() {
    let fx = BoxFixture::new();
    let (staged, reach) = fx.stage("run-config");
    let config = fx.scope.common_dir.join("config");
    let include = fx.scope.common_dir.join("inc.cfg");
    let original = std::fs::read(&config).unwrap();
    let write = |text: &str| {
        let mut bytes = original.clone();
        bytes.extend_from_slice(text.as_bytes());
        std::fs::write(&config, &bytes).unwrap();
    };

    // Disabled (own and included) builds with the private store mounts.
    write("[extensions]\n worktreeConfig = false\n[include]\n path = inc.cfg\n");
    std::fs::write(&include, "[extensions]\n worktreeConfig = false\n").unwrap();
    let boxed = fx.build_box(&reach).unwrap();
    let mounts = describe_mounts(&boxed);
    assert!(mounts.iter().any(|(flag, host, target)| flag == "--bind-fd"
        && host == staged.store_path()
        && target == staged.store_path()));

    // Own true then included false, with no config.worktree, refuses.
    write("[extensions]\n worktreeConfig = true\n[include]\n path = inc.cfg\n");
    std::fs::write(&include, "[extensions]\n worktreeConfig = false\n").unwrap();
    assert!(!fx
        .scope
        .common_dir
        .join("worktrees")
        .join("wt-a")
        .join("config.worktree")
        .exists());
    let refusal = |result: std::io::Result<Boxed>| {
        let err = result.unwrap_err();
        err.get_ref()
            .and_then(|inner| inner.downcast_ref::<GitArmRefusal>())
            .cloned()
            .unwrap_or_else(|| panic!("expected GitArmRefusal, got {err}"))
    };
    assert_eq!(
        refusal(fx.build_box(&reach)),
        GitArmRefusal::WorktreeConfigEnabled {
            path: config.canonicalize().unwrap()
        }
    );

    // A bare enable refuses.
    write("[extensions]\n worktreeConfig\n[include]\n path = inc.cfg\n");
    assert_eq!(
        refusal(fx.build_box(&reach)),
        GitArmRefusal::WorktreeConfigEnabled {
            path: config.canonicalize().unwrap()
        }
    );

    // An enabled included value alone refuses too.
    write("[include]\n path = inc.cfg\n");
    std::fs::write(&include, "[extensions]\n worktreeConfig = yes\n").unwrap();
    assert_eq!(
        refusal(fx.build_box(&reach)),
        GitArmRefusal::WorktreeConfigEnabled {
            path: config.canonicalize().unwrap()
        }
    );
    std::fs::write(&config, original).unwrap();
}

#[test]
fn private_build_reaches_through_to_a_further_hidden_alternate() {
    let fx = BoxFixture::new();
    let staged =
        stage_seat_store_for_box(&fx.scope, Some("run-alt"), BranchPolicy::RequireBranch).unwrap();
    let reach = fx.seal_with_facts(&git_facts(&fx.wt_a).unwrap(), staged.private_common());
    let mirror = fx.root.join("mirror-objects");
    std::fs::create_dir_all(&mirror).unwrap();
    let objects = fx.scope.common_dir.join("objects");
    std::fs::write(
        objects.join("info/alternates"),
        format!("{}\n", mirror.display()),
    )
    .unwrap();
    let err = fx.build_box(&reach).unwrap_err();
    assert_eq!(
        err.get_ref()
            .and_then(|inner| inner.downcast_ref::<GitArmRefusal>()),
        Some(&GitArmRefusal::AlternateNotShown {
            path: mirror.canonicalize().unwrap()
        })
    );

    // A declared read-only bind of the mirror serves it.
    let mut spec = HandsSpec::default();
    spec.binds.push(crate::hands::Bind {
        path: mirror.display().to_string(),
        mode: crate::hands::BindMode::Ro,
        mask: Vec::new(),
    });
    let reach = seal(
        &spec,
        &fx.home,
        &fx.wt_a,
        &git_facts(&fx.wt_a).unwrap(),
        None,
    )
    .with_private_common(staged.private_common());
    let boxed = fx.build_box_with(&reach, &spec, None).unwrap();
    let mounts = describe_mounts(&boxed);
    assert!(mounts
        .iter()
        .any(|(flag, host, target)| flag == "--ro-bind-fd"
            && host == &mirror.canonicalize().unwrap()
            && target == &mirror.canonicalize().unwrap()));
}
