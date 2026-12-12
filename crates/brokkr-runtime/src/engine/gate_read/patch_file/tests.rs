use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::engine::gate_read::{patch_summary_path, tests::canonical_tempdir};

/// A directory refused because a link stands where a component was walked.
fn refused_as_a_link(result: Result<(), GateReadPatchError>) -> bool {
    matches!(result,
        Err(GateReadPatchError::CreateDir { source, .. })
            if matches!(source.raw_os_error(), Some(code)
                if code == Errno::LOOP.raw_os_error() || code == Errno::NOTDIR.raw_os_error()))
}

#[test]
fn follows_a_symlinked_ancestor_and_refuses_a_symlinked_run_local() {
    let temp = canonical_tempdir();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let link = temp.path().join("link");
    symlink(&outside, &link).unwrap();
    for run_local in [link.join("state"), link.join("intermediate/state")] {
        fs::create_dir_all(run_local.parent().unwrap()).unwrap();
        write(
            &link,
            &patch_summary_path(&run_local, "effect"),
            "patch contents",
        )
        .unwrap();
    }
    for landed in ["state", "intermediate/state"] {
        let patch = outside.join(landed).join("gate-reads/effect.patch");
        assert_eq!(fs::read_to_string(patch).unwrap(), "patch contents");
    }

    // Inside a repository root, a symlinked worktree ancestor (`.brokkr` in
    // Folder layout) is refused with ELOOP/ENOTDIR instead of redirecting out.
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let escape = temp.path().join("escape");
    fs::create_dir(&escape).unwrap();
    symlink(&escape, repo.join(".brokkr")).unwrap();
    let folder_state = repo.join(".brokkr/state");
    assert!(refused_as_a_link(write(
        &repo,
        &patch_summary_path(&folder_state, "effect"),
        "patch contents",
    )));
    assert_eq!(fs::read_dir(&escape).unwrap().count(), 0);

    let elsewhere = temp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let run_local = temp.path().join("run-local");
    symlink(&elsewhere, &run_local).unwrap();
    assert!(refused_as_a_link(write(
        &repo,
        &patch_summary_path(&run_local, "effect"),
        "patch contents",
    )));
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn a_repo_root_spelled_another_way_still_walks_the_worktree_without_links() {
    let temp = canonical_tempdir();
    let repo = temp.path().join("repo");
    fs::create_dir_all(repo.join("sub")).unwrap();
    let alias = temp.path().join("alias");
    symlink(&repo, &alias).unwrap();
    let escape = temp.path().join("escape");
    fs::create_dir(&escape).unwrap();
    let folder_state = repo.join(".brokkr/state");
    let path = patch_summary_path(&folder_state, "effect");
    let spellings = [repo.join("sub/.."), alias];

    // The state root is canonical while `--repo` is not: the walk still
    // starts at the repository, so a seat's `.brokkr` link is refused.
    symlink(&escape, repo.join(".brokkr")).unwrap();
    for spelling in &spellings {
        assert!(refused_as_a_link(write(spelling, &path, "patch contents")));
    }
    assert_eq!(fs::read_dir(&escape).unwrap().count(), 0);

    fs::remove_file(repo.join(".brokkr")).unwrap();
    for spelling in &spellings {
        write(spelling, &path, "patch contents").unwrap();
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), "patch contents");
}

#[test]
fn a_link_back_to_the_repository_is_refused_not_taken_as_the_repository() {
    let temp = canonical_tempdir();
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();

    // An external `run_local` linked to the repository is refused, never
    // identified as the repository the walk may start from.
    let runs = temp.path().join("runs");
    fs::create_dir(&runs).unwrap();
    let run_local = runs.join("run-local");
    symlink(&repo, &run_local).unwrap();
    assert!(refused_as_a_link(write(
        &repo,
        &patch_summary_path(&run_local, "effect"),
        "patch contents",
    )));

    // A Folder-layout `.brokkr` linked back to the repository: the shortest
    // spelling is matched first, so the walk starts at the repository and
    // refuses the link instead of starting at it.
    symlink(&repo, repo.join(".brokkr")).unwrap();
    assert!(refused_as_a_link(write(
        &repo,
        &patch_summary_path(&repo.join(".brokkr/state"), "effect"),
        "patch contents",
    )));
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 1);
}

#[test]
fn refuses_existing_patch_fifo_without_waiting_for_a_writer() {
    let temp = canonical_tempdir();
    let path = patch_summary_path(temp.path(), "effect");
    fs::create_dir(path.parent().unwrap()).unwrap();
    assert!(Command::new("mkfifo")
        .arg(&path)
        .status()
        .unwrap()
        .success());

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let root = temp.path().to_path_buf();
        let _retained = temp;
        tx.send(write(&root, &path, "patch contents")).unwrap();
    });
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        result,
        Err(GateReadPatchError::WriteFile { source, .. })
            if source.kind() == io::ErrorKind::AlreadyExists
                && source.to_string() == "refusing non-regular or hard-linked existing gate-read patch path"
    ));
}

#[test]
fn partial_patch_write_leaves_final_name_free_for_retry() {
    let temp = canonical_tempdir();
    let path = patch_summary_path(temp.path(), "effect");
    let (dir, name) = ensure_patch_dir(temp.path(), &path).unwrap();
    let err = publish(&dir, name, "complete patch", |file| {
        assert_eq!(
            path.symlink_metadata().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        file.write_all(b"partial")?;
        Err(io::Error::from(io::ErrorKind::WriteZero))
    })
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::WriteZero);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 0);

    write(temp.path(), &path, "complete patch").unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "complete patch");
}

#[test]
fn retry_reuses_identical_patch_and_refuses_other_contents() {
    let temp = canonical_tempdir();
    let path = patch_summary_path(temp.path(), "effect");
    write(temp.path(), &path, "complete patch").unwrap();
    write(temp.path(), &path, "complete patch").unwrap();
    let err = write(temp.path(), &path, "other contents").unwrap_err();
    assert!(matches!(err,
        GateReadPatchError::WriteFile { source, .. }
            if source.kind() == io::ErrorKind::AlreadyExists
                && source.to_string() == "existing gate-read patch file does not match planned delta content"
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), "complete patch");
}

#[test]
fn patch_publisher_reports_filesystem_refusals() {
    let temp = canonical_tempdir();
    let unnameable = "x".repeat(4096);
    let expected_error = |error: GateReadPatchError, expected: Errno| {
        let source = match error {
            GateReadPatchError::CreateDir { source, .. }
            | GateReadPatchError::WriteFile { source, .. } => source,
            other => panic!("unexpected patch error: {other}"),
        };
        assert_eq!(source.raw_os_error(), Some(expected.raw_os_error()));
    };
    let path = patch_summary_path(&temp.path().join(&unnameable), "effect");
    expected_error(
        write(temp.path(), &path, "patch contents").unwrap_err(),
        Errno::NAMETOOLONG,
    );

    let path = patch_summary_path(temp.path(), &unnameable);
    expected_error(
        write(temp.path(), &path, "patch contents").unwrap_err(),
        Errno::NAMETOOLONG,
    );
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 0);
}

#[test]
fn a_repo_root_that_cannot_be_opened_is_refused_as_that_directory() {
    let temp = canonical_tempdir();
    let not_a_dir = temp.path().join("file");
    fs::write(&not_a_dir, "not a directory").unwrap();
    let run_local = temp.path().join("run-local");
    let path = patch_summary_path(&run_local, "effect");
    for (repo_root, errno) in [
        (temp.path().join("missing"), Errno::NOENT),
        (not_a_dir, Errno::NOTDIR),
    ] {
        match write(&repo_root, &path, "patch contents").unwrap_err() {
            GateReadPatchError::CreateDir { path, source } => {
                assert_eq!(path, repo_root);
                assert_eq!(source.raw_os_error(), Some(errno.raw_os_error()));
            }
            other => panic!("unexpected patch error: {other}"),
        }
    }
    assert!(!run_local.exists());
}
