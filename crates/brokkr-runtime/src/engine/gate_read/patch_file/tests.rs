use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::engine::gate_read::{patch_summary_path, tests::canonical_tempdir};

#[test]
fn refuses_symlinked_ancestor_before_creating_patch_directory() {
    let temp = canonical_tempdir();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let link = temp.path().join("link");
    symlink(&outside, &link).unwrap();
    let patch = patch_summary_path(&link.join("intermediate/state"), "effect");
    fs::create_dir(outside.join("intermediate")).unwrap();

    assert!(matches!(
        write(&patch, "patch contents"),
        Err(GateReadPatchError::CreateDir { source, .. })
            if matches!(source.raw_os_error(), Some(code)
                if code == Errno::LOOP.raw_os_error() || code == Errno::NOTDIR.raw_os_error())
    ));
    assert_eq!(
        fs::read_dir(outside.join("intermediate")).unwrap().count(),
        0
    );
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
        let _retained = temp;
        tx.send(write(&path, "patch contents")).unwrap();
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
    let (dir, name) = ensure_patch_dir(&path).unwrap();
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

    write(&path, "complete patch").unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "complete patch");
}

#[test]
fn retry_reuses_identical_patch_and_refuses_other_contents() {
    let temp = canonical_tempdir();
    let path = patch_summary_path(temp.path(), "effect");
    write(&path, "complete patch").unwrap();
    write(&path, "complete patch").unwrap();
    let err = write(&path, "other contents").unwrap_err();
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
        write(&path, "patch contents").unwrap_err(),
        Errno::NAMETOOLONG,
    );

    let path = patch_summary_path(temp.path(), &unnameable);
    expected_error(
        write(&path, "patch contents").unwrap_err(),
        Errno::NAMETOOLONG,
    );
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 0);
}
