use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

use brokkr_hands::hands::{CanonicalPath, GitPinError, Unanswered};

use super::{refuse_active_content_filters, refuse_bound_host_content_filters_with, SnapshotError};

fn write_script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn snapshot_error_unanswered_delegates_pin_variant() {
    let dir = tempfile::tempdir().unwrap();
    let repo = CanonicalPath::of(dir.path()).unwrap();
    let err = SnapshotError::Pin(GitPinError::Unanswered {
        repository: repo,
        cause: Unanswered::Deadline,
    });
    assert_eq!(err.unanswered(), Some(&Unanswered::Deadline));
}

#[test]
fn refuse_active_content_filters_handles_malformed_config_and_unbound_ambient_filter() {
    let dir = tempfile::tempdir().unwrap();
    let malformed = write_script(dir.path(), "malformed.sh", "#!/bin/sh\nprintf 'bad\\0'\n");
    let err = refuse_active_content_filters(|| Command::new(&malformed)).unwrap_err();
    assert!(matches!(err, SnapshotError::HostConfigUnreadable { .. }));

    let ambient = write_script(
        dir.path(),
        "ambient.sh",
        "#!/bin/sh\nif [ \"$1\" = \"config\" ]; then\n  printf 'global\\0filter.lfs.clean\\ncat\\0'\nfi\n",
    );
    assert!(refuse_active_content_filters(|| Command::new(&ambient)).is_ok());
}

#[test]
fn refuse_bound_host_content_filters_handles_non_filter_attrs_and_malformed_host_config() {
    let dir = tempfile::tempdir().unwrap();
    let non_filter = write_script(
        dir.path(),
        "non_filter.sh",
        "#!/bin/sh\nif [ \"$1\" = \"ls-files\" ]; then\n  printf 'a.txt\\0'\nelse\n  cat >/dev/null\n  printf 'a.txt\\0text\\0auto\\0'\nfi\n",
    );
    let unused_host = write_script(dir.path(), "unused.sh", "#!/bin/sh\nexit 1\n");
    let empty_tree = write_script(dir.path(), "empty_tree.sh", "#!/bin/sh\nexit 0\n");
    assert!(refuse_bound_host_content_filters_with(
        || Command::new(&empty_tree),
        || Command::new(&unused_host),
    )
    .is_ok());
    assert!(refuse_bound_host_content_filters_with(
        || Command::new(&non_filter),
        || Command::new(&unused_host),
    )
    .is_ok());

    let bound_filter = write_script(
        dir.path(),
        "bound_filter.sh",
        "#!/bin/sh\nif [ \"$1\" = \"ls-files\" ]; then\n  printf 'a.txt\\0'\nelse\n  cat >/dev/null\n  printf 'a.txt\\0filter\\0lfs\\0'\nfi\n",
    );
    let bad_host = write_script(dir.path(), "bad_host.sh", "#!/bin/sh\nprintf 'bad\\0'\n");
    let err = refuse_bound_host_content_filters_with(
        || Command::new(&bound_filter),
        || Command::new(&bad_host),
    )
    .unwrap_err();
    assert!(matches!(err, SnapshotError::HostConfigUnreadable { .. }));
}
