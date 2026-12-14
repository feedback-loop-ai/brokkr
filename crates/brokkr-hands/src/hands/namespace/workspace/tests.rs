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

#[test]
fn workspace_host_mounts_covers_system_and_sealed_reach_mounts() {
    use crate::hands::workspace_host_mounts;
    use crate::hands_data::{Git, PrivateCommon, Sealed, Source};

    let empty = Sealed::default();
    let base_mounts = workspace_host_mounts(&empty);
    let ns = Namespace::open(Profile::Workspace, false);
    for bind in &ns.binds {
        assert!(
            base_mounts.contains(&bind.host.as_path()),
            "workspace system mount {} missing from workspace_host_mounts",
            bind.host.display()
        );
    }
    assert!(
        base_mounts.contains(&Path::new("/usr/local")),
        "HOST_TOOLCHAIN_BINDS entry /usr/local must be in workspace_host_mounts"
    );

    let work = PathBuf::from("/w/repo");
    let git_dir = PathBuf::from("/g/worktrees/wt");
    let git_common = PathBuf::from("/g/common");
    let store = PathBuf::from("/p/store");
    let trusted = PathBuf::from("/p/trusted");
    let declared = PathBuf::from("/d/cache");
    let reach = Sealed::new(
        PathBuf::from("/home/u"),
        Source::new(work.clone(), None),
        Some(Git::new(
            Source::new(git_dir.clone(), None),
            Source::new(git_common.clone(), None),
        )),
        vec![Source::new(declared.clone(), None)],
        None,
    )
    .with_private_common(PrivateCommon::new(
        Source::new(store.clone(), None),
        Source::new(trusted.clone(), None),
    ));
    let full = workspace_host_mounts(&reach);
    for expected in [&work, &git_dir, &git_common, &store, &trusted, &declared] {
        assert!(
            full.contains(&expected.as_path()),
            "expected {} in workspace_host_mounts",
            expected.display()
        );
    }
}
