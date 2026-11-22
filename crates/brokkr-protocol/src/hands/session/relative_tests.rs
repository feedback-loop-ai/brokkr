//! #1091 ar10, P3: the steps a session's tree takes by name, each made
//! relative to the directory it holds, every one proved by a replacement
//! put in place just before the step.

use std::os::unix::fs::PermissionsExt;

use super::*;

/// Move the directory at `at` aside to its `.old` name and put another,
/// empty and 0700, in its place: what a writer of the parent does just
/// before a step that would reach the entry by its name.
fn swapped(at: &Path) {
    std::fs::rename(at, at.with_extension("old")).unwrap();
    std::fs::create_dir(at).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// A filesystem that refuses the lock file's creation, as a full RAM
/// `/tmp` answers `ENOSPC`.
fn no_space(_: BorrowedFd<'_>) -> std::io::Result<File> {
    Err(said(Errno::NOSPC))
}

/// The staging entry standing in `tmp` beside its moved original, empty:
/// the replacement a refused make left as it was put.
fn replacement_left(tmp: &Path) -> PathBuf {
    let names = std::fs::read_dir(tmp).unwrap();
    let mut names: Vec<String> = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let kept = names.iter().map(|name| name.strip_suffix(".old"));
    assert_eq!(
        kept.map(|stem| stem.is_some()).collect::<Vec<_>>(),
        [false, true],
        "the replacement and the original moved aside: {names:?}"
    );
    assert!(names[0].starts_with(STAGING), "{names:?}");
    let staging = tmp.join(&names[0]);
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    staging
}

/// The staging step: a make refused after its mkdir(2) removes only the
/// directory it opened there, relative to its held parent and while that
/// name is still it. A refused lock, its staging entry replaced just
/// before the removal, and a walk refused because its entry was replaced
/// between the judgement and the mode set, each leave the replacement
/// standing, empty as it was put, beside the original moved aside.
/// Removal control: remove whatever stands at the staging name again
/// (the identity guard in `held::unstage` dropped), and both replacements
/// are removed.
#[test]
fn a_refused_make_removes_only_the_staging_tree_it_made() {
    let tmp = tempfile::tempdir().unwrap();
    held::UNSTAGING.set(Some(Box::new(swapped)));
    let error = Session::create_in(tmp.path(), "serve", flock, no_space).unwrap_err();
    let SessionError::Io(cause) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(cause.raw_os_error(), Some(Errno::NOSPC.raw_os_error()));
    replacement_left(tmp.path());

    let tmp = tempfile::tempdir().unwrap();
    walk::JUDGED.set(Some(Box::new(swapped)));
    let error = Session::create_in(tmp.path(), "serve", flock, create_lock).unwrap_err();
    let staging = replacement_left(tmp.path());
    let SessionError::Io(cause) = &error else {
        panic!("{error:?}");
    };
    let changed = Unprivate::Changed { path: staging };
    let refused = cause.get_ref().and_then(|inner| inner.downcast_ref());
    assert_eq!(refused, Some(&changed));
}
