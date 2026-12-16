//! #1091 ar4, A3: the mounts a workspace box emits for itself after its
//! private `/tmp` pass the one destination check its authored binds do.

use super::*;
use crate::hands::sealed::BindRefused;
use crate::hands::{seal, GitFacts};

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
        ("modules/sub/config", "[core]\n\tbare = false\n"),
        ("modules/vendor/lib/config", "[core]\n\tbare = false\n"),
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
