//! Failure-path cleanup tests for the agy keeper and restorer (#1432 R1, R5).

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_core::seat::{AGY_TRANSCRIPT_FILE, TRANSCRIPT_SOURCE_CAP};
use rustix::fs::{openat, Mode, OFlags, CWD};
use rustix::io::Errno;

use super::super::keep::{owned_parent_with, ConvGuard, KeepNotice, ParentError};
use super::super::rejoin::RejoinNotice;
use super::super::restore::stage_replace_transcript_with;

const UUID: &str = "11111111-2222-3333-4444-555555555555";
const OLD_TRANSCRIPT: &[u8] = b"old-transcript\n";

struct ModeGuard(PathBuf);

impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

fn owned_parent_dir() -> (tempfile::TempDir, PathBuf, OwnedFd) {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("agy-conversations");
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let fd = openat(
        CWD,
        &parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    (dir, parent, fd)
}

struct ReplaceFixture {
    dir: tempfile::TempDir,
    parent_fd: OwnedFd,
    conv_dir: PathBuf,
    transcript: PathBuf,
    src_fd: OwnedFd,
}

fn replace_fixture() -> ReplaceFixture {
    let (dir, parent, parent_fd) = owned_parent_dir();
    let conv_dir = parent.join(UUID);
    std::fs::create_dir(&conv_dir).unwrap();
    std::fs::set_permissions(&conv_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let transcript = conv_dir.join(AGY_TRANSCRIPT_FILE);
    std::fs::write(&transcript, OLD_TRANSCRIPT).unwrap();
    let src_path = dir.path().join("src.jsonl");
    std::fs::write(&src_path, b"new-transcript\n").unwrap();
    let src_fd = openat(
        CWD,
        &src_path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    ReplaceFixture {
        dir,
        parent_fd,
        conv_dir,
        transcript,
        src_fd,
    }
}

fn entry_set(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// #1432 (R1): when opening a freshly created conversation directory fails and
/// `unlink_if_same` also fails (here because the directory is non-empty),
/// `open_created_dir` reports `ParentError::CleanupFailed` instead of
/// discarding the removal error.
#[test]
fn conv_guard_reports_cleanup_failure_when_open_and_unlink_both_fail() {
    let (_dir, parent, parent_fd) = owned_parent_dir();
    let conv_dir = parent.join(UUID);
    let _restore_mode = ModeGuard(conv_dir.clone());

    let err = ConvGuard::create_with(
        &parent_fd,
        UUID,
        |_, name| {
            let target = parent.join(name);
            std::fs::write(target.join("blocker"), b"x").unwrap();
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o300)).unwrap();
        },
        |_, _| {},
    )
    .err()
    .expect("open failure with failed cleanup must return an error");

    assert_eq!(
        err,
        KeepNotice::Parent(ParentError::CleanupFailed {
            open: ErrorKind::PermissionDenied,
            cleanup: ErrorKind::DirectoryNotEmpty,
        })
    );
    let rendered = err.to_string();
    let open_text = std::io::Error::from(ErrorKind::PermissionDenied);
    let cleanup_text = std::io::Error::from(ErrorKind::DirectoryNotEmpty);
    assert_eq!(
        rendered,
        format!(
            "agy transcript not kept: could not open newly created kept directory ({open_text}) \
             and rollback could not remove it ({cleanup_text})"
        )
    );
    assert_eq!(
        RejoinNotice::Parent(ParentError::CleanupFailed {
            open: ErrorKind::PermissionDenied,
            cleanup: ErrorKind::DirectoryNotEmpty,
        })
        .to_string(),
        format!(
            "agy rejoin state not kept: could not open newly created kept directory ({open_text}) \
             and rollback could not remove it ({cleanup_text})"
        )
    );
    assert!(!rendered.contains(UUID), "notice must not echo UUID");
    assert!(
        !rendered.contains(&parent.to_string_lossy().into_owned()),
        "notice must not echo parent path"
    );
    assert!(
        conv_dir.is_dir(),
        "failed unlinkat leaves the non-empty staged directory on disk"
    );
}

/// #1432 (R1): `ensure_parent_dir` shares `open_created_dir`, so a failed
/// open plus failed removal of a newly created parent directory reports the
/// same `ParentError::CleanupFailed`.
#[test]
fn owned_parent_reports_cleanup_failure_when_open_and_unlink_both_fail() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("agy-conversations");
    let _restore_mode = ModeGuard(parent.clone());

    let err = owned_parent_with(
        &parent,
        || {
            std::fs::write(parent.join("blocker"), b"x").unwrap();
            std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o300)).unwrap();
        },
        || {},
    )
    .unwrap_err();

    assert_eq!(
        err,
        KeepNotice::Parent(ParentError::CleanupFailed {
            open: ErrorKind::PermissionDenied,
            cleanup: ErrorKind::DirectoryNotEmpty,
        })
    );
}

/// #1432 (R5): when `fchmod` fails on the exclusive staging file during
/// transcript replacement, `stage_replace_transcript_with` removes the empty
/// staging sibling, leaves the existing `transcript.jsonl` intact, and returns
/// the I/O notice so persistence still declines.
#[test]
fn stage_replace_transcript_removes_staging_file_on_fchmod_failure() {
    let fx = replace_fixture();

    let err = stage_replace_transcript_with(
        &fx.parent_fd,
        UUID,
        fx.src_fd,
        TRANSCRIPT_SOURCE_CAP,
        |_, _| Err(Errno::PERM),
    )
    .unwrap_err();

    assert_eq!(err, KeepNotice::Io(ErrorKind::PermissionDenied));
    assert_eq!(
        entry_set(&fx.conv_dir),
        BTreeSet::from([AGY_TRANSCRIPT_FILE.to_string()]),
        "fchmod error must clean up the empty staging sibling"
    );
    assert_eq!(
        std::fs::read(&fx.transcript).unwrap(),
        OLD_TRANSCRIPT,
        "existing transcript must remain intact"
    );
}

/// #1432 (R5): cleanup after an `fchmod` failure stays inode-checked through
/// `unlink_if_same` and spares a file replaced at the staging name.
#[test]
fn stage_replace_transcript_fchmod_failure_spares_replaced_staging_file() {
    let fx = replace_fixture();
    let moved = fx.dir.path().join("moved-stage");
    let mut staged_name = None;

    let err = stage_replace_transcript_with(
        &fx.parent_fd,
        UUID,
        fx.src_fd,
        TRANSCRIPT_SOURCE_CAP,
        |_, _| {
            let stage = entry_set(&fx.conv_dir)
                .into_iter()
                .find(|name| name.starts_with(".transcript.next."))
                .expect("staging file must exist before fchmod");
            let stage_path = fx.conv_dir.join(&stage);
            std::fs::rename(&stage_path, &moved).unwrap();
            std::fs::write(&stage_path, b"replacement").unwrap();
            staged_name = Some(stage);
            Err(Errno::PERM)
        },
    )
    .unwrap_err();

    assert_eq!(err, KeepNotice::Io(ErrorKind::PermissionDenied));
    let stage = staged_name.expect("closure ran");
    assert_eq!(
        std::fs::read(fx.conv_dir.join(&stage)).unwrap(),
        b"replacement",
        "inode-checked cleanup must spare a file not created by stage_replace_transcript"
    );
    assert_eq!(std::fs::read(&fx.transcript).unwrap(), OLD_TRANSCRIPT);
}
