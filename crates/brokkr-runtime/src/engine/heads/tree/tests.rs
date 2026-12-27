use super::*;

#[test]
fn an_incomplete_or_inconsistent_diff_is_unreadable() {
    for bytes in [
        &b"missing separator"[..],
        b":header M\0\0diff --git a/file b/file\n",
        b":header M\0file\0\0missing patch",
        b":header T\0file\0\0diff --git a/file b/file\n",
        b":header M\0file\0\0diff --git a/file b/file\ndiff --git a/extra b/extra\n",
    ] {
        assert_eq!(parse(bytes), None, "{bytes:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let absent = dir.path().canonicalize().unwrap().join("missing");
    let unanswered = read(&absent, GitTrust::Ownership).map(|_| ()).unwrap_err();
    let refused = "git could not start: entity not found";
    let refused = format!("git gave no answer at '{}': {refused}", absent.display());
    assert_eq!(unanswered.to_string(), refused);
    assert_eq!(read_flagged_file(dir.path(), b"../outside"), None);
    assert_eq!(missing(io::ErrorKind::PermissionDenied.into()), None);
}

#[test]
fn the_root_is_the_one_line_git_printed() {
    let dir = tempfile::tempdir().unwrap();
    let resolved = dir.path().canonicalize().unwrap();
    let mut line = resolved.as_os_str().as_bytes().to_vec();
    assert_eq!(worktree_root(dir.path(), Some(&line)), None);
    line.push(b'\n');
    assert_eq!(worktree_root(dir.path(), Some(&line)), Some(resolved));
    assert_eq!(worktree_root(dir.path(), Some(b"missing\n")), None);
    assert_eq!(worktree_root(dir.path(), None), None);
}

/// Commission 1088b16 item 2: `read_private` runs the shared content-filter
/// preflight before its private-index diff read; the configured clean filter
/// never runs.
#[test]
fn read_private_preflights_content_filters_before_private_diff() {
    use crate::engine::tests::git_commit;
    use crate::engine::worktree::{git_head, GitTrust};
    use std::process::Command;
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("private-filter");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("tracked.txt"), "hello\n").unwrap();
    let _head = git_commit(&repo, "base");
    let marker = dir.path().join("private-filter-marker");
    let clean = format!("sh -c 'touch \"{}\"; cat'", marker.display());
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["config", "filter.z.clean", &clean])
        .status()
        .unwrap()
        .success());
    std::fs::write(repo.join(".git/info/attributes"), "* filter=z\n").unwrap();
    let tracked = std::fs::OpenOptions::new()
        .write(true)
        .open(repo.join("tracked.txt"))
        .unwrap();
    tracked
        .set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    let repo = repo.canonicalize().unwrap();
    let git_dir = repo.join(".git");
    let index_bytes = std::fs::read(git_dir.join("index")).unwrap();
    let objects_dir = git_dir.join("objects");
    let head = git_head(&repo).unwrap();
    let ctx = PrivateTreeContext {
        program: "git".into(),
        git_dir: &git_dir,
        common_dir: &git_dir,
        work_tree: &repo,
        index_bytes: &index_bytes,
        objects_dir: &objects_dir,
        head_oid: &head,
    };
    assert!(
        read_private(&ctx, GitTrust::Ownership).unwrap().is_none(),
        "read_private must refuse an active content filter"
    );
    assert!(
        !marker.exists(),
        "read_private's preflight must prevent the clean filter from running"
    );
}

#[test]
fn read_flagged_file_treats_symlinked_parent_as_missing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let real = root.join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("f.txt"), b"hi").unwrap();
    std::os::unix::fs::symlink(&real, root.join("link")).unwrap();
    assert_eq!(
        read_flagged_file(&root, b"link/f.txt"),
        Some(FileReading::Missing)
    );
}

#[test]
fn read_private_returns_none_when_temp_index_cannot_be_created() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let ctx = PrivateTreeContext {
        program: std::ffi::OsString::from("git"),
        git_dir: root,
        common_dir: root,
        work_tree: root,
        index_bytes: b"index",
        objects_dir: root,
        head_oid: "0000000000000000000000000000000000000000",
    };
    let bad_path = root.join("missing-dir/index.idx");
    assert!(
        read_private_with_index_path(&ctx, GitTrust::Ownership, bad_path)
            .unwrap()
            .is_none()
    );
}
