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
