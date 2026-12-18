//! #1091 ar4, A3: the mounts a workspace box emits for itself after its
//! private `/tmp` pass the one destination check its authored binds do.

use super::*;
use crate::hands::sealed::BindRefused;
use crate::hands::{
    boundary_evidence_required, execute, git_facts, require_bwrap, seal, skip_boundary_proof,
    GitFacts, Session,
};

/// A fresh temporary directory made outside `/tmp` wherever the suite runs
/// (#1091 ar7, B7): in the first of the engine's temporary directory, the
/// shared-memory one every Linux host mounts, `/var/tmp`, the test
/// binary's own build directory and the crate's checkout that stands
/// outside `/tmp` and takes a new directory. A review scratch builds the
/// checkout and its target under `/tmp`, and the verify box has no
/// `/var/tmp`: `/dev/shm` answers both, so the guard always runs.
fn outside_tmp() -> tempfile::TempDir {
    let built = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let fixed = ["/dev/shm", "/var/tmp"].map(PathBuf::from);
    [std::env::temp_dir()]
        .into_iter()
        .chain(fixed)
        .chain(built)
        .chain([PathBuf::from(env!("CARGO_MANIFEST_DIR"))])
        .filter(|dir| !dir.starts_with("/tmp"))
        .find_map(|dir| tempfile::Builder::new().tempdir_in(dir).ok())
        .expect("a writable directory outside /tmp")
}

/// The Git mounts [`git`] emits for a reach whose common directory, sealed
/// apart from a worktree outside `/tmp`, is `common`, after a private
/// `/tmp`; and the box's refusal by type where the check refused one. The
/// artifact root lies outside `/tmp` too, so no evidence rule speaks first.
fn git_mounts(common: &Path) -> (Vec<PathBuf>, Option<BindRefused>) {
    let outside = outside_tmp();
    assert!(
        !outside.path().starts_with("/tmp"),
        "the guard is exercised"
    );
    let (work, artifacts) = (
        outside.path().join("work"),
        outside.path().join("artifacts"),
    );
    for dir in [&work, &artifacts] {
        std::fs::create_dir(dir).unwrap();
    }
    let facts = GitFacts {
        git_dir: Some(common.join("worktrees/work")),
        common_dir: Some(common.to_path_buf()),
        identity: Vec::new(),
    };
    let spec = HandsSpec::default();
    let sealed = seal(&spec, &outside.path().join("home"), &work, &facts, None);
    let mut namespace = Namespace::open(Profile::Workspace, false);
    namespace.private_tmp(&outside.path().join("private-tmp"));
    let mut protected = evidence::Protected::observe(&artifacts, &work).unwrap();
    git(&mut namespace, &mut protected, &sealed, &work).unwrap();
    let refused = namespace.held(Vec::new()).err().map(|error| {
        let inner = error.get_ref().and_then(|inner| inner.downcast_ref());
        inner
            .cloned()
            .expect("refused by the one destination check")
    });
    (namespace.checked(), refused)
}

/// The adversarial position's case: a checkout and an artifact root
/// outside `/tmp`, a separate Git common directory sealed at `/tmp`, and
/// no authored bind. The common directory's own writable mount would land
/// over the private `/tmp`; it refuses by type, its words pinned once, and
/// is never recorded. Its hooks and config, below it, still pass.
#[test]
fn a_git_common_directory_at_the_private_tmp_refuses_the_box_by_type() {
    let (checked, refused) = git_mounts(Path::new("/tmp"));
    let emitted = BindRefused::Emitted(PathBuf::from("/tmp"));
    assert_eq!(refused, Some(emitted.clone()));
    assert!(!checked.contains(&PathBuf::from("/tmp")), "{checked:?}");
    assert_eq!(
        emitted.to_string(),
        "the box's own mount at '/tmp' would cover the call's private /tmp: it is /tmp or above \
         it, or names its way through '..'"
    );
}

/// A common directory below `/tmp` is mounted on top of the private
/// `/tmp`, under 80920b9a9's rule, its hooks and config with it: each
/// destination passed the check.
#[test]
fn a_git_common_directory_below_the_private_tmp_is_mounted_checked() {
    let below = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let common = below.path().join("common");
    std::fs::create_dir(&common).unwrap();
    let (checked, refused) = git_mounts(&common);
    assert_eq!(refused, None);
    let expected = [common.clone(), common.join("hooks"), common.join("config")];
    assert_eq!(checked, expected);
}

/// A default workspace box over a worktree under `root`, its artifact root
/// beside it, its call's scratch `call` made and held in a session there,
/// as `execute` holds one: the session, and the box or its refusal.
fn boxed_in(root: &Path) -> (session::Anchor, std::io::Result<Boxed>) {
    let (work, artifacts) = (root.join("work"), root.join("artifacts"));
    for made in [&work, &artifacts] {
        std::fs::create_dir(made).unwrap();
    }
    let held = session::Anchor::open(&root.join("session")).unwrap();
    let spec = HandsSpec::default();
    let sealed = seal(&spec, &root.join("home"), &work, &GitFacts::default(), None);
    let scratch = held.below(Path::new("call")).unwrap();
    let workspace = Workspace {
        masks: sealed::Masks::Named,
        spec: &spec,
        workdir: &work,
        artifacts: &artifacts,
        sealed: &sealed,
        scratch: &scratch,
        writes: OverlayWrites::Ram,
        identity: &[],
        bundle_root: None,
    };
    crate::hands::tests::allow_boxed_without_sysfs();
    let built = workspace.boxed(&["true".to_string()]);
    (held, built)
}

/// #1091 ar10, P3, the call scratch step: the box makes its private home,
/// tmp and identity files relative to the scratch it holds, never by a
/// name through the session. The scratch moved aside and replaced by
/// another directory once it is held (the window [`SCRATCHED`] steps
/// into) gets nothing in the replacement: home, tmp and etc are made in
/// the scratch moved aside, and the box, whose last look holds the
/// scratch to its name, refuses it as changed. Removal control: make the
/// children through the scratch's name again (`Anchor::open` of its path
/// in `opened`), and they are made in the replacement.
#[test]
fn a_call_scratch_replaced_once_held_gets_nothing_made_in_its_place() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let swapped = |at: &Path| {
        std::fs::rename(at, at.with_extension("old")).unwrap();
        std::fs::create_dir(at).unwrap();
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    SCRATCHED.set(Some(Box::new(swapped)));
    let (held, built) = boxed_in(&dir.path().canonicalize().unwrap());
    let scratch = held.path().join("call");
    let names = |at: &Path| {
        let names = std::fs::read_dir(at)
            .unwrap()
            .map(|entry| entry.unwrap().file_name());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    };
    assert_eq!(
        names(&scratch),
        Vec::<std::ffi::OsString>::new(),
        "the replacement"
    );
    assert_eq!(
        names(&scratch.with_extension("old")),
        ["etc", "home", "tmp"]
    );
    let changed = session::Unprivate::Changed { path: scratch };
    let refused = built.unwrap_err();
    let inner = refused.get_ref().and_then(|inner| inner.downcast_ref());
    assert_eq!(inner, Some(&changed));
}

/// #1091 ar7, B3: the boxed home and tmp pass the unboxed seat's final
/// admission on the descriptors the box mounts. Each widened to 0755 in
/// place after the walk, the same inode at the same name (the window
/// [`FINISHING`] steps into), refuses the box as `Widened` before any
/// handle reaches bubblewrap; left as made, the same box is built.
#[test]
fn a_private_directory_widened_in_place_after_the_walk_refuses_the_box() {
    use std::os::unix::fs::PermissionsExt;
    for leaf in [None, Some("home"), Some("tmp")] {
        let dir = tempfile::tempdir().unwrap();
        let widened = move |scratch: &Path| {
            let mode = std::fs::Permissions::from_mode(0o755);
            if let Some(leaf) = leaf {
                std::fs::set_permissions(scratch.join(leaf), mode).unwrap();
            }
        };
        FINISHING.set(Some(Box::new(widened)));
        let (held, built) = boxed_in(&dir.path().canonicalize().unwrap());
        let Some(leaf) = leaf else {
            assert!(built.is_ok(), "left as made: {built:?}");
            continue;
        };
        let refused = built.unwrap_err();
        let path = held.path().join("call").join(leaf);
        let widened = session::Unprivate::Widened { path, mode: 0o755 };
        let inner = refused.get_ref().and_then(|inner| inner.downcast_ref());
        assert_eq!(inner, Some(&widened), "{leaf}");
    }
}

fn init_test_repo(root: &Path) -> (PathBuf, PathBuf) {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    let git_dir = repo.join(".git");
    (repo, git_dir)
}

fn expect_primary_commondir_refusal(
    outcome: std::io::Result<Boxed>,
    commondir: &Path,
) -> GitArmRefusal {
    let err = outcome.unwrap_err();
    let refusal = err
        .get_ref()
        .and_then(|e| e.downcast_ref::<GitArmRefusal>())
        .cloned()
        .unwrap_or_else(|| panic!("expected GitArmRefusal::PrimaryCommonDir, got {err}"));
    assert_eq!(
        refusal,
        GitArmRefusal::PrimaryCommonDir {
            path: commondir.to_path_buf()
        }
    );
    refusal
}

fn build_lockdown_box(
    root: &Path,
    repo_path: &Path,
    gd: &Path,
    cd: &Path,
) -> std::io::Result<Boxed> {
    let artifacts = root.join("artifacts");
    let home = root.join("home");
    let session_dir = root.join("session");
    for d in [&artifacts, &home, &session_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    let held = session::Anchor::open(&session_dir).unwrap();
    let call_name = format!("call-{}", uuid::Uuid::new_v4());
    let scratch = held.below(Path::new(&call_name)).unwrap();
    let spec = HandsSpec::default();
    let facts = GitFacts {
        git_dir: Some(gd.to_path_buf()),
        common_dir: Some(cd.to_path_buf()),
        identity: Vec::new(),
    };
    let sealed = seal(&spec, &home, repo_path, &facts, None);
    let workspace = Workspace {
        masks: sealed::Masks::Named,
        spec: &spec,
        workdir: repo_path,
        artifacts: &artifacts,
        sealed: &sealed,
        scratch: &scratch,
        writes: OverlayWrites::Ram,
        identity: &[],
        bundle_root: None,
    };
    crate::hands::tests::allow_boxed_without_sysfs();
    workspace.boxed(&["true".to_string()])
}

#[test]
fn git_lockdown_binds_direction_bearing_paths_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (repo, git_dir) = init_test_repo(&root);
    for sub in [
        "hooks",
        "info",
        "worktrees/wt1",
        "modules/sub",
        "modules/vendor/lib",
        "modules/sub/modules/nested",
    ] {
        std::fs::create_dir_all(git_dir.join(sub)).unwrap();
    }
    for (rel, body) in [
        ("config.worktree", ""),
        ("gitdir", "/tmp/other\n"),
        ("info/attributes", "* -diff\n"),
        ("worktrees/wt1/commondir", "../..\n"),
        ("worktrees/wt1/config.worktree", ""),
        ("worktrees/wt1/gitdir", "/tmp/wt1/.git\n"),
        ("worktrees/README", "ignore\n"),
        ("modules/sub/HEAD", "ref: refs/heads/main\n"),
        ("modules/sub/config", "[core]\n\tbare = false\n"),
        ("modules/vendor/lib/HEAD", "ref: refs/heads/main\n"),
        ("modules/vendor/lib/config", "[core]\n\tbare = false\n"),
        ("modules/sub/modules/nested/HEAD", "ref: refs/heads/main\n"),
        (
            "modules/sub/modules/nested/config",
            "[core]\n\tbare = false\n",
        ),
    ] {
        std::fs::write(git_dir.join(rel), body).unwrap();
    }
    assert!(path_exists(&git_dir.join("config")).unwrap());
    assert!(!path_exists(&git_dir.join("no-such-file")).unwrap());
    assert!(path_exists(&git_dir.join("config/impossible")).is_err());

    let boxed = build_lockdown_box(&root, &repo, &git_dir, &git_dir).unwrap();
    let held_paths: Vec<PathBuf> = boxed.held().iter().map(|(p, _)| p.clone()).collect();
    let argv = boxed.argv().join(" ");
    for rel in [
        "config",
        "config.worktree",
        "info",
        "gitdir",
        "worktrees/wt1/commondir",
        "worktrees/wt1/config.worktree",
        "worktrees/wt1/gitdir",
        "modules/sub/config",
        "modules/vendor/lib/config",
        "modules/sub/modules/nested/config",
    ] {
        let host = git_dir.join(rel);
        assert!(held_paths.contains(&host), "missing held handle for {rel}");
        assert!(
            argv.contains(&format!(" {}", host.display())),
            "{rel}: {argv}"
        );
    }

    // A `--separate-git-dir` primary checkout reaches its git dir through the
    // `.git` gitfile; a `commondir` planted there refuses at arm instead of
    // being bound read-only and later followed by unarmed engine reads.
    let sep = root.join("separate-git");
    let sep_work = root.join("sep-work");
    std::fs::create_dir_all(&sep_work).unwrap();
    assert!(Command::new("git")
        .current_dir(&sep_work)
        .args(["init", "-q", "--separate-git-dir", sep.to_str().unwrap()])
        .status()
        .unwrap()
        .success());
    let sep_commondir = sep.join("commondir");
    std::fs::write(&sep_commondir, ".\n").unwrap();
    let _ = expect_primary_commondir_refusal(
        build_lockdown_box(&root, &sep_work, &sep, &sep),
        &sep_commondir,
    );
}

#[test]
fn git_lockdown_refuses_primary_commondir_and_worktree_config_at_arm() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (repo, git_dir) = init_test_repo(&root);

    // 1. Primary `.git` carrying `commondir` (adversarial layout) refuses at arm.
    let evil = git_dir.join("evil");
    std::fs::create_dir(&evil).unwrap();
    std::os::unix::fs::symlink("../objects", evil.join("objects")).unwrap();
    std::os::unix::fs::symlink("../refs", evil.join("refs")).unwrap();
    std::fs::write(evil.join("config"), "[core]\n\tbare = false\n").unwrap();
    let commondir_path = git_dir.join("commondir");
    std::fs::write(&commondir_path, "evil\n").unwrap();
    let evil_facts = crate::hands::git_facts(&repo);
    let refusal = expect_primary_commondir_refusal(
        build_lockdown_box(
            &root,
            &repo,
            evil_facts.git_dir.as_deref().unwrap(),
            evil_facts.common_dir.as_deref().unwrap(),
        ),
        &commondir_path,
    );
    assert_eq!(
        refusal.to_string(),
        format!(
            "workspace box refused because primary Git directory carries a commondir file at '{}'",
            commondir_path.display()
        )
    );
    std::fs::remove_file(&commondir_path).unwrap();
    std::fs::remove_dir_all(&evil).unwrap();

    // 2. `extensions.worktreeConfig = true` refuses at arm.
    let cfg_path = git_dir.join("config");
    std::fs::write(
        &cfg_path,
        "[core]\n\tbare = false\n[extensions]\n\tworktreeConfig = true\n",
    )
    .unwrap();
    let err = build_lockdown_box(&root, &repo, &git_dir, &git_dir).unwrap_err();
    let refusal = err
        .get_ref()
        .and_then(|e| e.downcast_ref::<GitArmRefusal>())
        .cloned()
        .unwrap_or_else(|| panic!("expected GitArmRefusal::WorktreeConfigEnabled, got {err}"));
    assert_eq!(
        refusal,
        GitArmRefusal::WorktreeConfigEnabled {
            path: cfg_path.clone()
        }
    );
    assert_eq!(
        refusal.to_string(),
        format!(
            "workspace box refused because extensions.worktreeConfig is enabled in '{}'",
            cfg_path.display()
        )
    );
}

/// Commission 1088b15 item 1: the workspace box makes the checkout's `.git`
/// directory a read-write self bind and a `.git` gitfile a read-only self
/// bind (linked worktree is covered in `private_common_tests`).
#[test]
fn git_lockdown_makes_dot_git_entry_a_mountpoint() {
    use super::private_common_tests::describe_mounts;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let has = |mounts: &[(String, PathBuf, PathBuf)], flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .any(|(f, h, t)| f == flag && h == host && t == target)
    };

    // 1. Primary checkout `.git` directory: read-write self bind.
    let (repo, git_dir) = init_test_repo(&root.join("primary"));
    let git_dir = git_dir.canonicalize().unwrap();
    let boxed = build_lockdown_box(&root, &repo, &git_dir, &git_dir).unwrap();
    let mounts = describe_mounts(&boxed);
    assert!(
        has(&mounts, "--bind-fd", &git_dir, &git_dir),
        "primary .git must be a read-write self bind: {mounts:?}"
    );

    // 2. `--separate-git-dir` outside the worktree: `.git` gitfile is a
    //    read-only self bind.
    let sep_work = root.join("sep-work");
    let sep = root.join("separate-git");
    std::fs::create_dir_all(&sep_work).unwrap();
    assert!(Command::new("git")
        .current_dir(&sep_work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&sep)
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&sep_work);
    let sep_box = build_lockdown_box(
        &root,
        &sep_work,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let sep_mounts = describe_mounts(&sep_box);
    let sep_gitfile = sep_work.canonicalize().unwrap().join(".git");
    assert!(
        has(&sep_mounts, "--ro-bind-fd", &sep_gitfile, &sep_gitfile),
        "separate-git-dir .git gitfile must be a read-only self bind: {sep_mounts:?}"
    );

    // 3. A separate git dir inside the worktree: both the gitfile and the
    //    git dir it names are mountpoints.
    let inside_work = root.join("inside-work");
    let inside_git = inside_work.join(".gitdir");
    std::fs::create_dir_all(&inside_work).unwrap();
    assert!(Command::new("git")
        .current_dir(&inside_work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&inside_git)
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&inside_work);
    let inside_box = build_lockdown_box(
        &root,
        &inside_work,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let inside_mounts = describe_mounts(&inside_box);
    let inside_work = inside_work.canonicalize().unwrap();
    let inside_git = inside_git.canonicalize().unwrap();
    assert!(
        has(
            &inside_mounts,
            "--ro-bind-fd",
            &inside_work.join(".git"),
            &inside_work.join(".git")
        ),
        "inside-wt gitfile must be a read-only self bind: {inside_mounts:?}"
    );
    assert!(
        has(&inside_mounts, "--bind-fd", &inside_git, &inside_git),
        "inside-wt git dir named by the gitfile must be a self bind: {inside_mounts:?}"
    );
}

/// Commission 1088b16 item 1: a later mount shadows an earlier one, so no
/// bind at `root` or above it may follow any mount below it. That would cover
/// the hooks tmpfs, read-only config, read-only info and direction binds.
fn assert_nothing_shadows_under(label: &str, mounts: &[(String, PathBuf, PathBuf)], root: &Path) {
    let protected = mounts
        .iter()
        .position(|(_, _, target)| target != root && target.starts_with(root));
    let Some(first_protected) = protected else {
        panic!(
            "{label}: no protected mount under {}: {mounts:?}",
            root.display()
        );
    };
    let shadowing = mounts
        .iter()
        .enumerate()
        .filter(|(_, (flag, _, target))| {
            flag != "--tmpfs" && (target == root || root.starts_with(target))
        })
        .map(|(at, _)| at)
        .max();
    if let Some(shadowing) = shadowing {
        assert!(
            shadowing < first_protected,
            "{label}: mount {shadowing} at or above {} shadows mount {first_protected}: \
             {mounts:?}",
            root.display()
        );
    }
}

/// No non-tmpfs bind at or above `target` may follow the bind at `target` in
/// the argv, because a later mount at or above it shadows it.
fn assert_bind_not_shadowed(label: &str, mounts: &[(String, PathBuf, PathBuf)], target: &Path) {
    let Some(at) = mounts
        .iter()
        .position(|(flag, _, dest)| flag != "--tmpfs" && dest == target)
    else {
        panic!("{label}: no bind at {}: {mounts:?}", target.display());
    };
    if let Some((later, _)) = mounts
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|(_, (flag, _, dest))| {
            flag != "--tmpfs" && (*dest == target || target.starts_with(dest))
        })
    {
        panic!(
            "{label}: mount {later} at or above {} shadows the bind at {at}: {mounts:?}",
            target.display()
        );
    }
}

/// Commission 1088b16 item 1: the `.git` self bind (and an in-worktree git
/// dir's self bind) precedes hooks, config, info and direction mounts in the
/// argv for every checkout layout. Needs no namespace, so it runs in a seat.
#[test]
fn git_lockdown_self_bind_precedes_read_only_direction_mounts() {
    primary_self_bind_precedes_direction();
    linked_self_bind_is_a_read_only_self_bind();
    nested_bare_worktree_gitfile_mounts_after_common_bind();
    separate_git_dir_self_bind_is_a_read_only_self_bind();
    in_worktree_git_dir_self_bind_precedes_direction();
    direction_parent_chains_are_self_bound_before_leaves();
}

/// Commission 1088b17 item 1: each read-only direction bind's parent chain is
/// self-bound before the leaf, so a rename of `.git/worktrees`,
/// `.git/worktrees/<name>`, `.git/modules/<name>`, or the `meta` parent of a
/// nested in-worktree git dir returns `EBUSY` in the box rather than moving
/// the read-only leaf's mountpoint away.
fn direction_parent_chains_are_self_bound_before_leaves() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, git_dir) = init_test_repo(&root.join("chains"));
    let git_dir = git_dir.canonicalize().unwrap();
    for rel in [
        "worktrees/wt1/commondir",
        "modules/sub/HEAD",
        "modules/sub/config",
        "modules/vendor/lib/HEAD",
        "modules/vendor/lib/config",
    ] {
        let path = git_dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x\n").unwrap();
    }
    let boxed = build_lockdown_box(&root, &repo, &git_dir, &git_dir).unwrap();
    let mounts = describe_mounts(&boxed);
    let index_of = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .position(|(f, h, t)| f == flag && h == host && t == target)
            .unwrap_or_else(|| panic!("missing {flag} {host:?} -> {target:?}: {mounts:?}"))
    };
    for parent in [
        "worktrees",
        "worktrees/wt1",
        "modules",
        "modules/sub",
        "modules/vendor",
        "modules/vendor/lib",
    ] {
        let path = git_dir.join(parent);
        index_of("--bind-fd", &path, &path);
        assert_bind_not_shadowed(parent, &mounts, &path);
    }
    for leaf in [
        "worktrees/wt1/commondir",
        "modules/sub/config",
        "modules/vendor/lib/config",
    ] {
        let path = git_dir.join(leaf);
        let leaf_at = index_of("--ro-bind-fd", &path, &path);
        let parent_at = index_of("--bind-fd", path.parent().unwrap(), path.parent().unwrap());
        assert!(
            parent_at < leaf_at,
            "{leaf}: parent chain must precede its leaf: {mounts:?}"
        );
        assert_bind_not_shadowed(leaf, &mounts, &path);
    }

    // A nested in-worktree git dir: `meta` (the parent of `gitdir`) is
    // self-bound before the git dir bind.
    let nested_root = tempfile::tempdir().unwrap();
    let nested_root = nested_root.path().canonicalize().unwrap();
    let work = nested_root.join("nested-work");
    let inside_git = work.join("meta/gitdir");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(work.join("meta")).unwrap();
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&inside_git)
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&work);
    let boxed = build_lockdown_box(
        &nested_root,
        &work,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    let work = work.canonicalize().unwrap();
    let inside_git = inside_git.canonicalize().unwrap();
    let meta = work.join("meta");
    let position = |host: &Path| {
        mounts
            .iter()
            .position(|(flag, h, target)| flag == "--bind-fd" && h == host && target == host)
            .unwrap_or_else(|| panic!("missing bind for {host:?}: {mounts:?}"))
    };
    let meta_at = position(&meta);
    let git_at = position(&inside_git);
    assert!(
        meta_at < git_at,
        "meta must precede its nested git dir: {mounts:?}"
    );
    assert_bind_not_shadowed("nested meta", &mounts, &meta);
    assert_bind_not_shadowed("nested git dir", &mounts, &inside_git);
}

fn primary_self_bind_precedes_direction() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, git_dir) = init_test_repo(&root);
    let git_dir = git_dir.canonicalize().unwrap();
    let boxed = build_lockdown_box(&root, &repo, &git_dir, &git_dir).unwrap();
    let mounts = describe_mounts(&boxed);
    let dot_git = repo.canonicalize().unwrap().join(".git");
    assert_nothing_shadows_under("primary", &mounts, &dot_git);
    assert_bind_not_shadowed("primary .git", &mounts, &dot_git);
}

fn linked_self_bind_is_a_read_only_self_bind() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (main, _) = init_test_repo(&root.join("main"));
    std::fs::write(main.join("base.txt"), "base\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&main)
        .args(["add", "base.txt"])
        .status()
        .unwrap()
        .success());
    box_commit(&main, "base");
    let linked = root.join("linked");
    assert!(Command::new("git")
        .current_dir(&main)
        .args(["worktree", "add", "-q", "--detach"])
        .arg(&linked)
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&linked);
    let linked_box = build_lockdown_box(
        &root,
        &linked,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let linked_mounts = describe_mounts(&linked_box);
    let linked = linked.canonicalize().unwrap();
    assert!(
        linked_mounts
            .iter()
            .any(|(flag, host, target)| flag == "--ro-bind-fd"
                && *target == linked.join(".git")
                && host == &linked.join(".git")),
        "linked worktree .git must be a read-only self bind: {linked_mounts:?}"
    );
    assert_bind_not_shadowed("linked gitfile", &linked_mounts, &linked.join(".git"));
    let common = facts.common_dir.unwrap();
    assert_nothing_shadows_under("linked common", &linked_mounts, &common);
}

fn nested_bare_worktree_gitfile_mounts_after_common_bind() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (source_repo, _) = init_test_repo(&root.join("source"));
    std::fs::write(source_repo.join("base.txt"), "base\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&source_repo)
        .args(["add", "base.txt"])
        .status()
        .unwrap()
        .success());
    box_commit(&source_repo, "base");
    let bare = root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    assert!(Command::new("git")
        .current_dir(&bare)
        .args(["init", "-q", "--bare", "-b", "main"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .current_dir(&source_repo)
        .args(["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"])
        .status()
        .unwrap()
        .success());
    let work = bare.join("wt");
    assert!(Command::new("git")
        .current_dir(&bare)
        .args(["worktree", "add", "-q", "--detach"])
        .arg(&work)
        .arg("main")
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&work);
    let boxed = build_lockdown_box(
        &root,
        &work,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    let work = work.canonicalize().unwrap();
    assert_bind_not_shadowed("nested bare gitfile", &mounts, &work.join(".git"));
}

fn separate_git_dir_self_bind_is_a_read_only_self_bind() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, _) = init_test_repo(&root.join("sep-work"));
    let sep = root.join("separate-git");
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&sep)
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&repo);
    let sep_box = build_lockdown_box(
        &root,
        &repo,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let sep_mounts = describe_mounts(&sep_box);
    let repo = repo.canonicalize().unwrap();
    assert!(
        sep_mounts
            .iter()
            .any(|(flag, host, target)| flag == "--ro-bind-fd"
                && *target == repo.join(".git")
                && host == &repo.join(".git")),
        "separate-git-dir gitfile must be a read-only self bind: {sep_mounts:?}"
    );
    assert_bind_not_shadowed("separate gitfile", &sep_mounts, &repo.join(".git"));
    let common = facts.common_dir.unwrap().canonicalize().unwrap();
    assert_nothing_shadows_under("separate common", &sep_mounts, &common);
}

fn in_worktree_git_dir_self_bind_precedes_direction() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let inside_work = root.join("inside-work");
    let inside_git = inside_work.join(".gitdir");
    std::fs::create_dir_all(&inside_work).unwrap();
    assert!(Command::new("git")
        .current_dir(&inside_work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&inside_git)
        .status()
        .unwrap()
        .success());
    let facts = crate::hands::git_facts(&inside_work);
    let inside_box = build_lockdown_box(
        &root,
        &inside_work,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let inside_mounts = describe_mounts(&inside_box);
    let inside_work = inside_work.canonicalize().unwrap();
    let inside_git = inside_git.canonicalize().unwrap();
    assert_nothing_shadows_under("in-worktree git dir", &inside_mounts, &inside_git);
    assert_bind_not_shadowed(
        "in-worktree gitfile",
        &inside_mounts,
        &inside_work.join(".git"),
    );
    assert!(
        inside_mounts
            .iter()
            .any(|(flag, host, target)| flag == "--bind-fd"
                && *target == inside_git
                && host == &inside_git),
        "in-worktree git dir self bind: {inside_mounts:?}"
    );
    assert!(
        inside_mounts
            .iter()
            .any(|(flag, host, target)| flag == "--ro-bind-fd"
                && *target == inside_work.join(".git")
                && host == &inside_work.join(".git")),
        "in-worktree gitfile self bind: {inside_mounts:?}"
    );
}

/// Commission 1088b16 item 2: the self bind lands at the workdir as the box
/// mounts it (symlinks kept), not at the canonical sealed worktree path.
#[test]
fn git_lockdown_self_bind_targets_a_symlinked_workdir() {
    use super::private_common_tests::describe_mounts;
    use std::os::unix::fs::symlink;

    // `.git` directory reached through a symlinked workdir.
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (real, git_dir) = init_test_repo(&root.join("real"));
    let real = real.canonicalize().unwrap();
    let git_dir = git_dir.canonicalize().unwrap();
    let link = root.join("link");
    symlink(&real, &link).unwrap();
    let facts = crate::hands::git_facts(&real);
    let boxed = build_lockdown_box(
        &root,
        &link,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    assert!(
        mounts.iter().any(|(flag, host, target)| flag == "--bind-fd"
            && *host == git_dir
            && *target == link.join(".git")),
        "the .git self bind must target the symlinked workdir: {mounts:?}"
    );
    assert!(
        !mounts.iter().any(|(flag, host, target)| flag == "--bind-fd"
            && *host == git_dir
            && *target == git_dir),
        "the .git self bind must not target the canonical worktree path: {mounts:?}"
    );

    // `.git` gitfile naming a git dir inside a symlinked workdir.
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let real = root.join("gitfile-real");
    let real_git = real.join(".gitdir");
    std::fs::create_dir_all(&real).unwrap();
    assert!(Command::new("git")
        .current_dir(&real)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&real_git)
        .status()
        .unwrap()
        .success());
    let real = real.canonicalize().unwrap();
    let real_git = real_git.canonicalize().unwrap();
    let link = root.join("gitfile-link");
    symlink(&real, &link).unwrap();
    let facts = crate::hands::git_facts(&real);
    let boxed = build_lockdown_box(
        &root,
        &link,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    assert!(
        mounts
            .iter()
            .any(|(flag, host, target)| flag == "--ro-bind-fd"
                && *host == real.join(".git")
                && *target == link.join(".git")),
        "the gitfile self bind must target the symlinked workdir: {mounts:?}"
    );
    assert!(
        mounts.iter().any(|(flag, host, target)| flag == "--bind-fd"
            && *host == real_git
            && *target == link.join(".gitdir")),
        "the in-worktree git dir self bind must target the symlinked workdir: {mounts:?}"
    );
}

fn box_commit(repo: &Path, message: &str) {
    assert!(Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "commit", "-q", "-m", message])
        .status()
        .unwrap()
        .success());
}

/// A fresh repository under `root/name` with one commit, its artifact and
/// home directories: `(repo parent, work, artifacts, home)`.
fn box_repo_setup(root: &Path, name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let dir = root.join(name);
    let (work, artifacts, home) = (dir.join("work"), dir.join("artifacts"), dir.join("home"));
    for made in [&work, &artifacts, &home] {
        std::fs::create_dir_all(made).unwrap();
    }
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    std::fs::write(work.join("base.txt"), "base\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["add", "base.txt"])
        .status()
        .unwrap()
        .success());
    box_commit(&work, "base");
    (dir, work, artifacts, home)
}

fn box_run(
    spec: &HandsSpec,
    dir: &Path,
    work: &Path,
    artifacts: &Path,
    home: &Path,
    script: &str,
) -> crate::hands::Executed {
    let reach = seal(spec, home, work, &git_facts(work), None);
    let session = Session::placed_under(dir, work, "seat");
    execute(
        spec,
        work,
        artifacts,
        &reach,
        &session,
        script,
        std::time::Duration::from_secs(30),
    )
    .unwrap()
}

/// Whether a box can create the namespace these proofs need. Linux mount
/// semantics return `EBUSY` (16) for rename/rmdir/unlink of a mountpoint and
/// `EROFS` (30) for writing a read-only mountpoint; this seat cannot create
/// nested namespaces, so CI's box asserts those errnos in the scripts below.
fn box_available() -> bool {
    if !require_bwrap().is_ok_and(crate::namespace::namespace_probe) {
        let reason = "this environment cannot create a bubblewrap namespace";
        skip_boundary_proof(boundary_evidence_required(), reason);
        return false;
    }
    true
}

/// The Python snippet's error names in `sh`, one per refused operation.
const ERRNO_PROBE: &str = r#"import errno, os
def show(label, fn):
    try:
        fn()
        print(label, "OK")
    except OSError as e:
        print(label, errno.errorcode.get(e.errno, str(e.errno)))
"#;

fn box_script(probe: &str) -> String {
    format!("python3 - <<'PY'\n{ERRNO_PROBE}{probe}PY\n")
}

fn assert_errno(ran: &crate::hands::Executed, label: &str, expected: &str) {
    let wanted = format!("{label} {expected}");
    assert!(
        ran.stdout.lines().any(|line| line.trim() == wanted),
        "expected `{wanted}` in box output:\n{}",
        ran.render()
    );
}

/// Commission 1088b15 item 1 / 1088b16 item 1, fresh repository per sequence:
/// the `.git` directory is a mountpoint (`rename` and `rmdir` return `EBUSY`),
/// the read-only config and info binds return `EROFS`, and hooks land in the
/// throwaway tmpfs, never the host `.git`.
#[test]
fn a_box_cannot_rename_or_rmdir_dot_git_directory() {
    use std::os::unix::fs::MetadataExt;
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "rename-rmdir");
    let before = std::fs::metadata(work.join(".git")).unwrap();
    let config_before = std::fs::read(work.join(".git/config")).unwrap();
    let script = box_script(
        r##"show("rename", lambda: os.rename(".git", ".git-moved"))
show("rmdir", lambda: os.rmdir(".git"))
show("config-write", lambda: open(".git/config", "a").write("x\n"))
show("info-write", lambda: open(".git/info/attributes", "w").write("* filter=z\n"))
show("hooks-write", lambda: open(".git/hooks/box-hook", "w").write("#!/bin/sh\necho hooked\n"))
"##,
    );
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "rename", "EBUSY");
    assert_errno(&ran, "rmdir", "EBUSY");
    assert_errno(&ran, "config-write", "EROFS");
    assert_errno(&ran, "info-write", "EROFS");
    assert_errno(&ran, "hooks-write", "OK");
    assert_eq!(
        std::fs::read(work.join(".git/config")).unwrap(),
        config_before,
        "the read-only config bind must stay unchanged"
    );
    assert!(
        !work.join(".git/info/attributes").exists(),
        "info/ must stay read-only and unchanged"
    );
    assert!(
        !work.join(".git/hooks/box-hook").exists(),
        "a hook written in the seat must stay in the throwaway tmpfs"
    );
    let after = std::fs::metadata(work.join(".git")).unwrap();
    assert_eq!(
        (before.dev(), before.ino()),
        (after.dev(), after.ino()),
        "the .git mountpoint must remain the same entry"
    );
}

/// Commission 1088b15 item 1 / 1088b16 item 1: `rm -rf .git` in its own fresh
/// repository cannot remove the mountpoint; `rmdir` returns `EBUSY`.
#[test]
fn a_box_cannot_remove_dot_git_directory() {
    use std::os::unix::fs::MetadataExt;
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "remove");
    let before = std::fs::metadata(work.join(".git")).unwrap();
    let script = box_script(
        r#"import shutil
def remove():
    try:
        shutil.rmtree(".git")
    except OSError as e:
        print("rmtree", errno.errorcode.get(e.errno, str(e.errno)))
        return
    print("rmtree", "OK")
show("rmdir", lambda: os.rmdir(".git"))
show("unlink-config", lambda: os.unlink(".git/config"))
remove()
"#,
    );
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "rmdir", "EBUSY");
    assert_errno(&ran, "unlink-config", "EBUSY");
    assert!(
        !ran.stdout.lines().any(|line| line.trim() == "rmtree OK"),
        "rm -rf .git must not remove the mountpoint:\n{}",
        ran.render()
    );
    assert!(
        work.join(".git/config").exists(),
        "rm -rf .git must leave the repository metadata in place"
    );
    let after = std::fs::metadata(work.join(".git")).unwrap();
    assert_eq!(
        (before.dev(), before.ino()),
        (after.dev(), after.ino()),
        "the .git mountpoint must remain the same entry"
    );
}

/// Commission 1088b15 item 1: `git add`/`git commit` in the seat still work
/// through the read-write self bind on `.git`.
#[test]
fn a_box_git_add_and_commit_work_through_dot_git_self_bind() {
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "commit");
    let ran = box_run(
        &spec,
        &dir,
        &work,
        &artifacts,
        &home,
        "echo seat > seat.txt; git add seat.txt; \
         git -c user.name=Seat -c user.email=seat@example.invalid \
             -c commit.gpgsign=false commit -q -m seat-commit; \
         git log -1 --format=%s",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert!(
        ran.stdout.contains("seat-commit"),
        "the seat's git commit must land: {}",
        ran.render()
    );
}

/// Commission 1088b16 item 1: the adversarial replacement sequence gets its
/// own fresh repository and never runs `rm -rf .git` first. The mountpoint
/// refuses `mv .git .git-moved` with `EBUSY`; the follow-up `cp -r` then
/// fails `ENOENT` because the refused move left no `.git-moved`. The config
/// and info bindings refuse writes with `EROFS`, hooks stay in the tmpfs,
/// and the configured clean filter never runs or writes its marker.
#[test]
fn a_box_refuses_replaced_dot_git_and_never_runs_content_filter() {
    use std::os::unix::fs::MetadataExt;
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "replace");
    let before = std::fs::metadata(work.join(".git")).unwrap();
    let config_before = std::fs::read(work.join(".git/config")).unwrap();
    let script = box_script(
        r##"import shutil
show("move", lambda: os.rename(".git", ".git-moved"))
show("copy", lambda: shutil.copytree(".git-moved", ".git"))
show("config-write", lambda: open(".git/config", "a").write("\n[filter \"z\"]\n\tclean = \"sh -c 'touch filter-marker; cat'\"\n"))
show("info-write", lambda: open(".git/info/attributes", "w").write("* filter=z\n"))
show("hooks-write", lambda: open(".git/hooks/box-hook", "w").write("#!/bin/sh\necho hooked\n"))
"##,
    )
        + "touch -d '+1 hour' base.txt\ngit diff --raw --binary HEAD -- >/dev/null 2>&1 || true\n";
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "move", "EBUSY");
    assert_errno(&ran, "copy", "ENOENT");
    assert_errno(&ran, "config-write", "EROFS");
    assert_errno(&ran, "info-write", "EROFS");
    assert_errno(&ran, "hooks-write", "OK");
    assert!(
        !work.join("filter-marker").exists(),
        "the configured clean filter must never run"
    );
    assert_eq!(
        std::fs::read(work.join(".git/config")).unwrap(),
        config_before,
        "the read-only config bind must stay unchanged"
    );
    assert!(
        !work.join(".git/info/attributes").exists(),
        "info/ must stay read-only and unchanged"
    );
    assert!(
        !work.join(".git/hooks/box-hook").exists(),
        "a hook written in the seat must stay in the throwaway tmpfs"
    );
    let after = std::fs::metadata(work.join(".git")).unwrap();
    assert_eq!(
        (before.dev(), before.ino()),
        (after.dev(), after.ino()),
        "the .git mountpoint must remain the same entry"
    );
}

/// Commission 1088b17 item 1: every read-only direction bind's parent chain
/// is a self bind, so in the box renaming `worktrees` or `modules` (a
/// mountpoint itself) returns `EBUSY`, renaming a directory inside them
/// returns `EXDEV` because the destination crosses the bound parent's mount,
/// and the direction leaves stay read-only (`EROFS`). A nested in-worktree
/// git dir has its `meta` parent self-bound the same way.
#[test]
fn a_box_cannot_rename_direction_parent_chains() {
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "direction-parents");
    for (rel, body) in [
        ("worktrees/wt1/commondir", "../..\n"),
        ("modules/sub/HEAD", "ref: refs/heads/main\n"),
        ("modules/sub/config", "[core]\n\tbare = false\n"),
    ] {
        let path = work.join(".git").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
    }
    let script = box_script(
        r##"show("rename-worktrees", lambda: os.rename(".git/worktrees", ".git/w2"))
show("rename-worktree", lambda: os.rename(".git/worktrees/wt1", ".git/wt1m"))
show("rename-modules", lambda: os.rename(".git/modules", ".git/m2"))
show("rename-module", lambda: os.rename(".git/modules/sub", ".git/subm"))
show("write-commondir", lambda: open(".git/worktrees/wt1/commondir", "w").write("evil\n"))
show("write-config", lambda: open(".git/modules/sub/config", "w").write("evil\n"))
"##,
    );
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    // A rename of a mountpoint itself is EBUSY; a rename of a directory
    // inside an already-bound parent whose destination leaves that parent's
    // mount is EXDEV (it would cross a mount boundary), and every write to a
    // read-only leaf is EROFS. CI measured these exact errnos.
    assert_errno(&ran, "rename-worktrees", "EBUSY");
    assert_errno(&ran, "rename-worktree", "EXDEV");
    assert_errno(&ran, "rename-modules", "EBUSY");
    assert_errno(&ran, "rename-module", "EXDEV");
    assert_errno(&ran, "write-commondir", "EROFS");
    assert_errno(&ran, "write-config", "EROFS");
    assert_eq!(
        std::fs::read_to_string(work.join(".git/worktrees/wt1/commondir")).unwrap(),
        "../..\n"
    );
    assert_eq!(
        std::fs::read_to_string(work.join(".git/modules/sub/config")).unwrap(),
        "[core]\n\tbare = false\n"
    );

    // Nested in-worktree git dir: its `meta` parent is self-bound too.
    let temp2 = tempfile::tempdir().unwrap();
    let root2 = temp2.path().canonicalize().unwrap();
    let dir2 = root2.join("nested");
    let (work2, artifacts2, home2) = (dir2.join("work"), dir2.join("artifacts"), dir2.join("home"));
    for made in [&work2, &artifacts2, &home2] {
        std::fs::create_dir_all(made).unwrap();
    }
    std::fs::create_dir_all(work2.join("meta")).unwrap();
    let inside_git = work2.join("meta/gitdir");
    assert!(Command::new("git")
        .current_dir(&work2)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&inside_git)
        .status()
        .unwrap()
        .success());
    let script2 = box_script(
        r##"show("rename-meta", lambda: os.rename("meta", "meta-moved"))
show("write-gitdir-config", lambda: open("meta/gitdir/config", "a").write("x\n"))
"##,
    );
    let ran2 = box_run(&spec, &dir2, &work2, &artifacts2, &home2, &script2);
    assert_eq!(ran2.exit_code, 0, "{}", ran2.render());
    assert_errno(&ran2, "rename-meta", "EBUSY");
    assert_errno(&ran2, "write-gitdir-config", "EROFS");
}

/// Commission 1088b15 item 1: a `.git` gitfile is a read-only mountpoint:
/// writing returns `EROFS`, removing or renaming returns `EBUSY`, and
/// `git add`/`git commit` still work through it.
#[test]
fn a_box_cannot_rewrite_or_replace_dot_git_gitfile() {
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("gitfile");
    let (work, artifacts, home) = (dir.join("work"), dir.join("artifacts"), dir.join("home"));
    for made in [&work, &artifacts, &home] {
        std::fs::create_dir_all(made).unwrap();
    }
    let sep = root.join("gitfile-store");
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&sep)
        .status()
        .unwrap()
        .success());
    std::fs::write(work.join("base.txt"), "base\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["add", "base.txt"])
        .status()
        .unwrap()
        .success());
    box_commit(&work, "base");
    let gitfile_before = std::fs::read(work.join(".git")).unwrap();
    let script = box_script(
        r#"show("write", lambda: open(".git", "w").write("forge\n"))
show("unlink", lambda: os.unlink(".git"))
show("rename", lambda: os.rename(".git", ".git-moved"))
"#,
    ) + "echo seat > seat.txt\ngit add seat.txt\n\
git -c user.name=Seat -c user.email=seat@example.invalid \\\n    -c commit.gpgsign=false commit -q -m seat-gitfile-commit\n\
git log -1 --format=%s\n";
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "write", "EROFS");
    assert_errno(&ran, "unlink", "EBUSY");
    assert_errno(&ran, "rename", "EBUSY");
    assert!(
        ran.stdout.contains("seat-gitfile-commit"),
        "{}",
        ran.render()
    );
    assert_eq!(
        std::fs::read(work.join(".git")).unwrap(),
        gitfile_before,
        "the gitfile bytes must be unchanged"
    );
}

/// A local submodule `name` under `repo`, initialized with `.git/modules`
/// metadata, for the boundary and direction tests.
fn add_local_submodule(repo: &Path, name: &str) -> PathBuf {
    let source = repo
        .parent()
        .unwrap()
        .join(format!("submodule-source-{}", name.replace('/', "-")));
    std::fs::create_dir_all(&source).unwrap();
    assert!(Command::new("git")
        .current_dir(&source)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    std::fs::write(source.join("f1"), "sub\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&source)
        .args(["add", "f1"])
        .status()
        .unwrap()
        .success());
    box_commit(&source, "sub base");
    assert!(Command::new("git")
        .current_dir(repo)
        .args(["-c", "protocol.file.allow=always", "submodule", "add", "-q"])
        .arg(&source)
        .arg(name)
        .status()
        .unwrap()
        .success());
    box_commit(repo, "add submodule");
    repo.join(name)
}

/// Commission 1088b18 item 1: existing nested `.git` entries and the git dir
/// a submodule gitfile names are mountpoints beneath the read-only direction
/// binds, ordered after their parent self binds and before their leaves.
/// Needs no namespace, so it runs in CI's unit shard and in this seat.
#[test]
fn nested_git_entries_and_submodule_git_dirs_are_bound_immovably() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, git_dir) = init_test_repo(&root.join("primary"));
    let git_dir = git_dir.canonicalize().unwrap();
    add_local_submodule(&repo, "lib");
    let repo = repo.canonicalize().unwrap();
    let lib = repo.join("lib");
    let module_dir = git_dir.join("modules/lib");
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(module_dir.join(sub)).unwrap();
    }
    // An embedded repository whose `.git` is a directory in the worktree.
    let nested = repo.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    assert!(Command::new("git")
        .current_dir(&nested)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());

    let facts = crate::hands::git_facts(&repo);
    let boxed = build_lockdown_box(
        &root,
        &repo,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    let has = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .any(|(f, h, t)| f == flag && h == host && t == target)
    };
    let order = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .position(|(f, h, t)| f == flag && h == host && t == target)
            .unwrap_or_else(|| panic!("missing {flag} {host:?} -> {target:?}: {mounts:?}"))
    };

    // The submodule gitfile is a read-only self bind beneath its self-bound
    // parent; the module git dir under `.git/modules/lib` is a read-write
    // self bind beneath read-only config/info/hooks.
    assert!(has("--bind-fd", &lib, &lib), "submodule parent self bind");
    assert!(
        has("--ro-bind-fd", &lib.join(".git"), &lib.join(".git")),
        "submodule gitfile read-only self bind: {mounts:?}"
    );
    assert!(
        order("--bind-fd", &lib, &lib)
            < order("--ro-bind-fd", &lib.join(".git"), &lib.join(".git")),
        "submodule parent bind must precede its gitfile"
    );
    assert!(
        has("--bind-fd", &module_dir, &module_dir),
        "submodule git dir self bind: {mounts:?}"
    );
    for leaf in ["config", "info", "hooks"] {
        let host = module_dir.join(leaf);
        assert!(
            has("--ro-bind-fd", &host, &host),
            "module {leaf} read-only bind: {mounts:?}"
        );
        assert_bind_not_shadowed(&format!("module {leaf}"), &mounts, &host);
    }
    assert_bind_not_shadowed("submodule gitfile", &mounts, &lib.join(".git"));

    // The embedded repository's `.git` directory is a read-write self bind
    // beneath read-only config/info/hooks, with its parent self-bound.
    let nested_git = nested.join(".git");
    assert!(
        has("--bind-fd", &nested, &nested),
        "nested repo parent self bind: {mounts:?}"
    );
    assert!(
        has("--bind-fd", &nested_git, &nested_git),
        "nested .git read-write self bind: {mounts:?}"
    );
    assert!(
        order("--bind-fd", &nested, &nested) < order("--bind-fd", &nested_git, &nested_git),
        "nested parent bind must precede nested .git"
    );
    for leaf in ["config", "info", "hooks"] {
        let host = nested_git.join(leaf);
        assert!(
            has("--ro-bind-fd", &host, &host),
            "nested .git {leaf} read-only bind: {mounts:?}"
        );
        assert!(
            order("--bind-fd", &nested_git, &nested_git) < order("--ro-bind-fd", &host, &host),
            "nested .git bind must precede its {leaf} leaf"
        );
        assert_bind_not_shadowed(&format!("nested {leaf}"), &mounts, &host);
    }
    assert_bind_not_shadowed("nested .git", &mounts, &nested_git);
}

/// Commission 1088b18 item 1, boxed reach: a boxed seat cannot re-point the
/// submodule's `.git` gitfile or rewrite/rename the git dir it names, and
/// cannot rename or rewrite an embedded repository's `.git` directory. The
/// errnos are Linux mount semantics (read-only bind EROFS, mountpoint rename
/// EBUSY) measured in CI.
#[test]
fn a_box_cannot_repoint_submodule_gitfile_or_change_nested_git_entries() {
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "nested-git");
    add_local_submodule(&work, "lib");
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(work.join(".git/modules/lib").join(sub)).unwrap();
    }
    let nested = work.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    assert!(Command::new("git")
        .current_dir(&nested)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    let nested_config_before = std::fs::read(nested.join(".git/config")).unwrap();
    let script = box_script(
        r##"import shutil
show("copy-module", lambda: shutil.copytree(".git/modules/lib", "lib/.evilgit"))
show("evil-config", lambda: open("lib/.evilgit/config", "a").write("[core]\n\tfsmonitor = touch M\n"))
show("repoint-gitfile", lambda: open("lib/.git", "w").write("gitdir: .evilgit\n"))
show("rename-gitfile", lambda: os.rename("lib/.git", "lib/.git2"))
show("rename-submodule-parent", lambda: os.rename("lib", "lib2"))
show("write-module-config", lambda: open(".git/modules/lib/config", "a").write("x\n"))
show("write-module-info", lambda: open(".git/modules/lib/info/attributes", "w").write("*\n"))
show("write-module-hook", lambda: open(".git/modules/lib/hooks/box-hook", "w").write("#!/bin/sh\n"))
show("rename-nested-git", lambda: os.rename("nested/.git", "nested/.git2"))
show("rename-nested-parent", lambda: os.rename("nested", "nested2"))
show("write-nested-config", lambda: open("nested/.git/config", "a").write("x\n"))
show("write-nested-info", lambda: open("nested/.git/info/attributes", "w").write("*\n"))
show("write-nested-hook", lambda: open("nested/.git/hooks/box-hook", "w").write("#!/bin/sh\n"))
"##,
    );
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "copy-module", "OK");
    assert_errno(&ran, "evil-config", "OK");
    assert_errno(&ran, "repoint-gitfile", "EROFS");
    assert_errno(&ran, "rename-gitfile", "EBUSY");
    assert_errno(&ran, "rename-submodule-parent", "EBUSY");
    assert_errno(&ran, "write-module-config", "EROFS");
    assert_errno(&ran, "write-module-info", "EROFS");
    assert_errno(&ran, "write-module-hook", "EROFS");
    assert_errno(&ran, "rename-nested-git", "EBUSY");
    assert_errno(&ran, "rename-nested-parent", "EBUSY");
    assert_errno(&ran, "write-nested-config", "EROFS");
    assert_errno(&ran, "write-nested-info", "EROFS");
    assert_errno(&ran, "write-nested-hook", "EROFS");
    assert!(
        !work.join("lib/.git2").exists(),
        "the submodule gitfile must not be renamed"
    );
    assert_eq!(
        std::fs::read(work.join("nested/.git/config")).unwrap(),
        nested_config_before,
        "nested .git config must stay unchanged"
    );
    assert!(
        !work.join("nested/.git/hooks/box-hook").exists(),
        "nested hooks must stay on the read-only mount"
    );
}

/// Commission 1088b19 item 1: a nested `.git` that is a symlink to an
/// in-worktree git directory is bound as if it were a nested `.git`
/// directory (read-write self bind beneath read-only `config`, `info` and
/// `hooks`) and the link itself is a read-only bind.
#[test]
fn symlinked_nested_git_dir_is_bound_immovably() {
    use super::private_common_tests::describe_mounts;
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, _) = init_test_repo(&root.join("primary"));
    let repo = repo.canonicalize().unwrap();
    let lib = repo.join("lib");
    std::fs::create_dir(&lib).unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(repo.join(".libgit"))
        .arg("lib")
        .status()
        .unwrap()
        .success());
    std::fs::remove_file(lib.join(".git")).unwrap();
    symlink("../.libgit", lib.join(".git")).unwrap();
    let separate = repo.join(".libgit");
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(separate.join(sub)).unwrap();
    }
    let facts = crate::hands::git_facts(&repo);
    let boxed = build_lockdown_box(
        &root,
        &repo,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    let has = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .any(|(f, h, t)| f == flag && h == host && t == target)
    };
    let order = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .position(|(f, h, t)| f == flag && h == host && t == target)
            .unwrap_or_else(|| panic!("missing {flag} {host:?} -> {target:?}: {mounts:?}"))
    };
    assert!(
        has("--bind-fd", &separate, &separate),
        "resolved nested git dir self bind: {mounts:?}"
    );
    for leaf in ["config", "info", "hooks"] {
        let host = separate.join(leaf);
        assert!(
            has("--ro-bind-fd", &host, &host),
            "resolved nested {leaf} read-only bind: {mounts:?}"
        );
        assert!(
            order("--bind-fd", &separate, &separate) < order("--ro-bind-fd", &host, &host),
            "resolved git dir bind must precede its {leaf} leaf"
        );
        assert_bind_not_shadowed(&format!("resolved {leaf}"), &mounts, &host);
    }
    let argv = boxed.argv();
    assert!(
        argv.windows(3).any(|words| {
            words[0] == "--ro-bind"
                && words[1] == lib.join(".git").to_string_lossy()
                && words[2] == lib.join(".git").to_string_lossy()
        }),
        "the nested `.git` symlink itself must be a read-only bind: {argv:?}"
    );
}

/// Commission 1088b19 item 1: a nested gitfile naming an admin dir whose
/// `commondir` is an in-worktree bare repository binds that common directory
/// with the same direction treatment: a read-write self bind beneath
/// read-only `config`, `info` and `hooks`.
#[test]
fn nested_commondir_bare_repository_is_bound_immovably() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, git_dir) = init_test_repo(&root.join("primary"));
    let repo = repo.canonicalize().unwrap();
    let git_dir = git_dir.canonicalize().unwrap();
    let mirror = repo.join("mirror.git");
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(mirror.join(sub)).unwrap();
    }
    std::fs::write(mirror.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(mirror.join("config"), "[core]\n\tbare = true\n").unwrap();
    let admin = git_dir.join("modules/lib");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(admin.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(admin.join("commondir"), "../../../mirror.git\n").unwrap();
    let lib = repo.join("lib");
    std::fs::create_dir(&lib).unwrap();
    std::fs::write(lib.join(".git"), "gitdir: ../.git/modules/lib\n").unwrap();
    let facts = crate::hands::git_facts(&repo);
    let boxed = build_lockdown_box(
        &root,
        &repo,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    let has = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .any(|(f, h, t)| f == flag && h == host && t == target)
    };
    let order = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .position(|(f, h, t)| f == flag && h == host && t == target)
            .unwrap_or_else(|| panic!("missing {flag} {host:?} -> {target:?}: {mounts:?}"))
    };
    assert!(
        has("--bind-fd", &mirror, &mirror),
        "in-worktree commondir self bind: {mounts:?}"
    );
    for leaf in ["config", "info", "hooks"] {
        let host = mirror.join(leaf);
        assert!(
            has("--ro-bind-fd", &host, &host),
            "commondir {leaf} read-only bind: {mounts:?}"
        );
        assert!(
            order("--bind-fd", &mirror, &mirror) < order("--ro-bind-fd", &host, &host),
            "commondir bind must precede its {leaf} leaf"
        );
        assert_bind_not_shadowed(&format!("commondir {leaf}"), &mounts, &host);
    }
}

/// Commission 1088b19 item 2: a box over a subdirectory of a repository
/// discovers nested `.git` entries from the pinned toplevel and binds every
/// entry that falls inside the box's worktree (submodule gitfile, module git
/// dir and an embedded repository).
#[test]
fn subdirectory_box_binds_nested_git_entries_inside_its_worktree() {
    use super::private_common_tests::describe_mounts;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    std::fs::write(repo.join("README"), "base\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["add", "README"])
        .status()
        .unwrap()
        .success());
    box_commit(&repo, "base");
    add_local_submodule(&repo, "pkg/lib");
    let repo = repo.canonicalize().unwrap();
    let lib = repo.join("pkg/lib");
    let module_dir = repo.join(".git/modules/pkg/lib");
    let _ = lib;
    let nested = repo.join("pkg/nested");
    std::fs::create_dir_all(&nested).unwrap();
    assert!(Command::new("git")
        .current_dir(&nested)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    let outside = repo.join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    assert!(Command::new("git")
        .current_dir(&outside)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    let pkg = repo.join("pkg");
    let facts = crate::hands::git_facts(&pkg);
    let boxed = build_lockdown_box(
        &root,
        &pkg,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap();
    let mounts = describe_mounts(&boxed);
    let has = |flag: &str, host: &Path, target: &Path| {
        mounts
            .iter()
            .any(|(f, h, t)| f == flag && h == host && t == target)
    };
    assert!(
        has("--ro-bind-fd", &lib.join(".git"), &lib.join(".git")),
        "submodule gitfile in the box worktree: {mounts:?}"
    );
    assert!(
        has("--bind-fd", &module_dir, &module_dir),
        "submodule module git dir: {mounts:?}"
    );
    for leaf in ["config", "info", "hooks"] {
        let host = module_dir.join(leaf);
        assert!(
            has("--ro-bind-fd", &host, &host),
            "module {leaf} read-only bind: {mounts:?}"
        );
    }
    let nested_git = nested.join(".git");
    assert!(
        has("--bind-fd", &nested_git, &nested_git),
        "embedded repository .git in the box worktree: {mounts:?}"
    );
    for leaf in ["config", "info", "hooks"] {
        let host = nested_git.join(leaf);
        assert!(
            has("--ro-bind-fd", &host, &host),
            "embedded {leaf} read-only bind: {mounts:?}"
        );
    }
}

/// Commission 1088b19 item 1, boxed reach: writing the `config` of a
/// symlinked nested `.git` target or of a nested `commondir` bare repository
/// fails with `EROFS` in the box. The errno is Linux mount semantics
/// (read-only bind EROFS), measured in CI; this seat cannot nest namespaces.
#[test]
fn a_box_cannot_edit_symlinked_nested_git_dir_or_commondir() {
    use std::os::unix::fs::symlink;
    if !box_available() {
        return;
    }
    let spec = HandsSpec::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (dir, work, artifacts, home) = box_repo_setup(&root, "nested-indirection");
    let lib = work.join("lib");
    std::fs::create_dir(&lib).unwrap();
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(work.join(".libgit"))
        .arg("lib")
        .status()
        .unwrap()
        .success());
    std::fs::remove_file(lib.join(".git")).unwrap();
    symlink("../.libgit", lib.join(".git")).unwrap();
    let mirror = work.join("mirror.git");
    assert!(Command::new("git")
        .current_dir(&work)
        .args(["init", "-q", "--bare"])
        .arg(&mirror)
        .status()
        .unwrap()
        .success());
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(mirror.join(sub)).unwrap();
    }
    let admin = work.join(".git/modules/lib");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(admin.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(admin.join("commondir"), "../../../mirror.git\n").unwrap();
    let modlib = work.join("modlib");
    std::fs::create_dir(&modlib).unwrap();
    std::fs::write(modlib.join(".git"), "gitdir: ../.git/modules/lib\n").unwrap();
    let mirror_before = std::fs::read(mirror.join("config")).unwrap();
    let script = box_script(
        r##"show("write-libgit", lambda: open(".libgit/config", "a").write("x\n"))
show("write-through-link", lambda: open("lib/.git/config", "a").write("x\n"))
show("write-mirror", lambda: open("mirror.git/config", "a").write("x\n"))
"##,
    );
    let ran = box_run(&spec, &dir, &work, &artifacts, &home, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "write-libgit", "EROFS");
    assert_errno(&ran, "write-through-link", "EROFS");
    assert_errno(&ran, "write-mirror", "EROFS");
    assert_eq!(
        std::fs::read(mirror.join("config")).unwrap(),
        mirror_before,
        "the commondir config must stay unchanged"
    );
}

/// Commission 1088b19 item 1: a nested `.git` symlink whose resolved git dir
/// lies outside every directory the box mounts refuses the box with a typed
/// reason naming the path, never leaving it writable and unwatched.
#[test]
fn nested_git_target_outside_mounted_directories_refuses_box_by_type() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, _) = init_test_repo(&root.join("primary"));
    let repo = repo.canonicalize().unwrap();
    let outside = root.join("outside-git");
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(outside.join(sub)).unwrap();
    }
    std::fs::write(outside.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(outside.join("config"), "[core]\n\tbare = false\n").unwrap();
    let lib = repo.join("lib");
    std::fs::create_dir(&lib).unwrap();
    symlink("../../../outside-git", lib.join(".git")).unwrap();
    let facts = crate::hands::git_facts(&repo);
    let err = build_lockdown_box(
        &root,
        &repo,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap_err();
    let refusal = err
        .get_ref()
        .and_then(|error| error.downcast_ref::<GitArmRefusal>())
        .cloned()
        .unwrap_or_else(|| panic!("expected typed GitArmRefusal, got {err}"));
    let outside = outside.canonicalize().unwrap();
    assert_eq!(
        refusal,
        GitArmRefusal::NestedGitOutsideWorktree {
            path: outside.clone()
        }
    );
    assert!(
        refusal.to_string().contains(&outside.display().to_string()),
        "{refusal}"
    );
}

/// Commission 1088b19 item 1 and low typed errors: a nested `.git` symlink
/// loop makes resolution fail with the typed pin error, and the box refuses
/// with it wrapped in `GitArmRefusal::NestedGitPin` rather than a flat string.
#[test]
fn nested_git_resolution_failure_refuses_box_with_typed_pin_error() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (repo, _) = init_test_repo(&root.join("primary"));
    let repo = repo.canonicalize().unwrap();
    let lib = repo.join("lib");
    std::fs::create_dir(&lib).unwrap();
    symlink("loop", lib.join("loop")).unwrap();
    symlink("loop", lib.join(".git")).unwrap();
    let facts = crate::hands::git_facts(&repo);
    let err = build_lockdown_box(
        &root,
        &repo,
        facts.git_dir.as_deref().unwrap(),
        facts.common_dir.as_deref().unwrap(),
    )
    .unwrap_err();
    let refusal = err
        .get_ref()
        .and_then(|error| error.downcast_ref::<GitArmRefusal>())
        .cloned()
        .unwrap_or_else(|| panic!("expected typed GitArmRefusal, got {err}"));
    assert!(
        matches!(refusal, GitArmRefusal::NestedGitPin(_)),
        "{refusal:?}"
    );
}
