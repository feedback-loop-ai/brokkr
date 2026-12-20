use super::*;
use crate::hands::{GitPinTrust, GitPins};
use std::fs;
use std::os::unix::fs::symlink;

#[test]
fn snapshot_errors_keep_their_own_paths_and_causes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    let location = CanonicalPath::of(&path).unwrap();
    let extension = GitPinError::WorktreeConfigEnabled {
        path: location.clone(),
    };
    assert_eq!(
        GitPinError::from(SnapshotError::WorktreeConfigEnabled { path: path.clone() }),
        extension
    );
    assert_eq!(
        GitPinError::from(SnapshotError::Pin(extension.clone())),
        extension
    );
    let source = io::Error::from_raw_os_error(libc::EACCES);
    let detail = source.to_string();
    assert_eq!(
        GitPinError::from(SnapshotError::Io {
            path: path.clone(),
            source
        }),
        GitPinError::Io {
            path: location.clone(),
            kind: io::ErrorKind::PermissionDenied,
            errno: Some(libc::EACCES),
            detail
        }
    );
    for (failure, cause) in [
        (
            SnapshotError::NotADirectory { path: path.clone() },
            EntryCause::SnapshotDirectory(path.clone()),
        ),
        (
            SnapshotError::NotRegularFile { path: path.clone() },
            EntryCause::SnapshotRegularFile(path.clone()),
        ),
    ] {
        let detail = failure.to_string();
        let error = GitPinError::from(failure);
        assert_eq!(
            error,
            GitPinError::UnresolvableEntry {
                path: location.clone(),
                cause
            }
        );
        assert_eq!(
            error.to_string(),
            format!(
                "git repository pin refused at '{}': {detail}",
                location.as_path().display()
            )
        );
    }
}

#[test]
fn nested_loop_and_missing_head_refuse_at_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let mut pins = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    let nested = repo.join("vendor");
    fs::create_dir(&nested).unwrap();
    let entry = nested.join(".git");
    symlink(".git", &entry).unwrap();
    let path = CanonicalPath::of(&entry).unwrap();
    let expected = GitPinError::Arm(ArmRefusal::InvalidNestedEntry { path: path.clone() });
    assert_eq!(pins.arm_direction(), Err(expected.clone()));
    assert_eq!(
        expected.to_string(),
        format!(
            "nested .git entry names no git directory with HEAD at '{}'",
            path.as_path().display()
        )
    );
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    assert_eq!(pins.arm_direction(), Err(expected));
}
