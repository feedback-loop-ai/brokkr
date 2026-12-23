//! Unit tests for dirfd-pinned seal publication (`bundle.json.sig` +
//! `bundle.json`), inode-guarded rollback (`unlink_if_same_at`), renamed
//! destination resilience, and typed rollback errors (decision 0145 R3).

use std::ffi::OsStr;
use std::fs;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use brokkr_store::Store;
use tempfile::TempDir;

use super::super::bundle::{
    open_dir_no_follow, open_regular_file_with_stat, publish_noclobber_at,
    publish_noclobber_dir_at, sync_dir_file, sync_dir_file_with, unlink_if_same_at, BundleError,
    RollbackFailure, RollbackStep, UnlinkOutcome, BUNDLE_MANIFEST_FILE, DEFAULT_MAX_ARTIFACT_BYTES,
};
use super::super::collect::{publish_seal_files, take_bundle_with, BundleOptions};
use super::super::signature::BUNDLE_SIGNATURE_FILE;

fn file_identity(path: &Path) -> (u64, u64) {
    open_regular_file_with_stat(path).unwrap().1.identity
}

fn staged_pair(stage: &Path, tag: &str) -> (PathBuf, PathBuf) {
    let manifest = stage.join(format!("m-{tag}.tmp"));
    let sig = stage.join(format!("s-{tag}.tmp"));
    fs::write(&manifest, format!("manifest-{tag}")).unwrap();
    fs::write(&sig, format!("sig-{tag}")).unwrap();
    (manifest, sig)
}

fn publish_from_dir(
    src_dir: BorrowedFd<'_>,
    src_name: &OsStr,
    _src_path: &Path,
    dst_dir: BorrowedFd<'_>,
    dst_name: &OsStr,
) -> std::io::Result<()> {
    publish_noclobber_dir_at(src_dir, src_name, dst_dir, dst_name)
}

fn enforces_dac(parent: &Path) -> bool {
    let probe_dir = parent.join("dac-probe-dir");
    let _ = fs::remove_dir_all(&probe_dir);
    fs::create_dir(&probe_dir).unwrap();
    fs::set_permissions(&probe_dir, fs::Permissions::from_mode(0o500)).unwrap();
    let probe_res = fs::File::create(probe_dir.join("probe"));
    fs::set_permissions(&probe_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let _ = fs::remove_dir_all(&probe_dir);
    matches!(probe_res, Err(ref err) if err.kind() == std::io::ErrorKind::PermissionDenied)
}

fn assert_manifest_rollback_sync_failed(err: &BundleError, expected_dest: &Path, label: &str) {
    assert!(
        matches!(
            err,
            BundleError::RollbackFailed {
                ref destination,
                ref cause,
                ref failures,
            } if destination == expected_dest
                && matches!(
                    cause.as_ref(),
                    BundleError::SealFileExists {
                        name: BUNDLE_MANIFEST_FILE,
                        ..
                    }
                )
                && failures.len() == 1
                && failures[0].step == RollbackStep::SyncDirectory
                && failures[0].source.kind() == std::io::ErrorKind::Other
        ),
        "{label}: got {err:?}"
    );
}

fn assert_perm_denied_failure(failure: &RollbackFailure, step: RollbackStep) -> String {
    assert_eq!(failure.step, step);
    assert_eq!(failure.source.kind(), std::io::ErrorKind::PermissionDenied);
    failure.source.to_string()
}

fn publish_sig_then_fail_manifest(
    mut on_manifest: impl FnMut() -> std::io::Error,
) -> impl FnMut(BorrowedFd<'_>, &OsStr, &Path, BorrowedFd<'_>, &OsStr) -> std::io::Result<()> {
    move |src_dir, src_name, _src_path, dst_dir, dst_name| {
        if dst_name == OsStr::new(BUNDLE_MANIFEST_FILE) {
            Err(on_manifest())
        } else {
            publish_noclobber_dir_at(src_dir, src_name, dst_dir, dst_name)
        }
    }
}

#[test]
fn unlink_if_same_at_handles_absent_mismatch_match_stat_error_and_unlink_error() {
    let dir = TempDir::new().unwrap();
    let file_a = dir.path().join("a.sig");
    let file_b = dir.path().join("b.sig");
    fs::write(&file_a, b"a").unwrap();
    fs::write(&file_b, b"b").unwrap();
    let id_a = file_identity(&file_a);
    let id_b = file_identity(&file_b);

    let dir_handle = open_dir_no_follow(dir.path()).unwrap();

    // Missing leaf returns Ok(AlreadyAbsent).
    assert_eq!(
        unlink_if_same_at(dir_handle.as_fd(), OsStr::new("absent.sig"), id_a).unwrap(),
        UnlinkOutcome::AlreadyAbsent
    );
    // Mismatched inode spares the file and returns Ok(Replaced).
    assert_eq!(
        unlink_if_same_at(dir_handle.as_fd(), OsStr::new("b.sig"), id_a).unwrap(),
        UnlinkOutcome::Replaced
    );
    assert!(file_b.exists());
    // Overlong component triggers non-ENOENT statat error (ENAMETOOLONG).
    let overlong = "x".repeat(300);
    let stat_err = unlink_if_same_at(dir_handle.as_fd(), OsStr::new(&overlong), id_a).unwrap_err();
    assert_ne!(stat_err.kind(), std::io::ErrorKind::NotFound);

    // Read-only directory (0500) lets statat succeed and makes unlinkat fail with EACCES
    // whenever DAC mode bits are enforced (skipping both root and CAP_DAC_OVERRIDE).
    if enforces_dac(dir.path()) {
        let ro_dir = dir.path().join("ro");
        fs::create_dir(&ro_dir).unwrap();
        let ro_file = ro_dir.join("locked.sig");
        fs::write(&ro_file, b"locked").unwrap();
        let ro_id = file_identity(&ro_file);
        let ro_handle = open_dir_no_follow(&ro_dir).unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o500)).unwrap();
        let unlink_err = unlink_if_same_at(ro_handle.as_fd(), OsStr::new("locked.sig"), ro_id);
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            unlink_err.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(ro_file.exists());
    }

    // Matching inode unlinks and returns Ok(Unlinked).
    assert_eq!(
        unlink_if_same_at(dir_handle.as_fd(), OsStr::new("b.sig"), id_b).unwrap(),
        UnlinkOutcome::Unlinked
    );
    assert!(!file_b.exists());
}

#[test]
fn open_dir_no_follow_publish_at_and_sync_dir_file_cover_error_paths() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("does-not-exist");
    assert!(matches!(
        open_dir_no_follow(&missing).unwrap_err(),
        BundleError::Io(_)
    ));

    // Trailing symlink to a real directory must be refused (ENOTDIR on Linux
    // and ELOOP on macOS when combining O_DIRECTORY | O_NOFOLLOW).
    let real_dir = dir.path().join("real-dir");
    fs::create_dir(&real_dir).unwrap();
    let link_dir = dir.path().join("link-dir");
    std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();
    let sym_err = open_dir_no_follow(&link_dir).unwrap_err();
    assert!(
        matches!(
            sym_err,
            BundleError::Io(ref err)
                if matches!(
                    err.raw_os_error(),
                    Some(code)
                        if code == rustix::io::Errno::LOOP.raw_os_error()
                            || code == rustix::io::Errno::NOTDIR.raw_os_error()
                )
        ),
        "expected ELOOP/ENOTDIR from O_NOFOLLOW on symlinked dir, got {sym_err:?}"
    );

    let dir_handle = open_dir_no_follow(dir.path()).unwrap();
    sync_dir_file(&dir_handle).unwrap();

    let staged = dir.path().join("staged.tmp");
    fs::write(&staged, b"one").unwrap();
    fs::write(dir.path().join("existing"), b"two").unwrap();
    let dup =
        publish_noclobber_at(&staged, dir_handle.as_fd(), OsStr::new("existing")).unwrap_err();
    assert_eq!(dup.kind(), std::io::ErrorKind::AlreadyExists);

    // `/dev/null` is not a syncable directory on either Linux (`EINVAL`) or
    // macOS (`ENODEV`/`ENOTTY`/`ENOTSUP`), so `sync_dir_file` must surface an
    // error on both platforms; macOS directory `EINVAL` suppression is proven
    // directly through `sync_dir_file_with`.
    let dev_null = fs::File::open("/dev/null").unwrap();
    let null_err = sync_dir_file(&dev_null).unwrap_err();
    #[cfg(target_os = "macos")]
    assert!(
        matches!(
            null_err.raw_os_error(),
            Some(code)
                if code == rustix::io::Errno::NODEV.raw_os_error()
                    || code == rustix::io::Errno::NOTTY.raw_os_error()
                    || code == rustix::io::Errno::NOTSUP.raw_os_error()
                    || code == rustix::io::Errno::OPNOTSUPP.raw_os_error()
        ),
        "expected ENODEV/ENOTTY/ENOTSUP/EOPNOTSUPP from syncing /dev/null on macOS, got {null_err:?}"
    );
    #[cfg(not(target_os = "macos"))]
    assert_eq!(null_err.kind(), std::io::ErrorKind::InvalidInput);
    let invalid =
        sync_dir_file_with(|| Err(std::io::Error::from(std::io::ErrorKind::InvalidInput)));
    let expected_kind = (!cfg!(target_os = "macos")).then_some(std::io::ErrorKind::InvalidInput);
    assert_eq!(invalid.err().map(|err| err.kind()), expected_kind);
    let other = sync_dir_file_with(|| Err(std::io::Error::other("sync failed")));
    assert_eq!(other.unwrap_err().kind(), std::io::ErrorKind::Other);
}

#[test]
fn publish_seal_files_rolls_back_sig_on_sync_failure_and_honors_inode_guard() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    let (m0, s0) = staged_pair(&stage, "0");
    assert!(matches!(
        publish_seal_files(
            &m0,
            Some(&s0),
            &dir.path().join("missing-to"),
            &mut publish_from_dir,
            &mut sync_dir_file,
        )
        .unwrap_err(),
        BundleError::Io(_)
    ));

    let to_msig = dir.path().join("to-msig");
    fs::create_dir(&to_msig).unwrap();
    assert!(matches!(
        publish_seal_files(
            &m0,
            Some(&stage.join("absent-sig.tmp")),
            &to_msig,
            &mut publish_from_dir,
            &mut sync_dir_file,
        )
        .unwrap_err(),
        BundleError::MissingBundleEntry(_)
    ));

    let to_dup = dir.path().join("to-dup");
    fs::create_dir(&to_dup).unwrap();
    fs::write(to_dup.join(BUNDLE_SIGNATURE_FILE), b"existing").unwrap();
    let dup_err = publish_seal_files(
        &m0,
        Some(&s0),
        &to_dup,
        &mut publish_from_dir,
        &mut sync_dir_file,
    )
    .unwrap_err();
    assert!(matches!(
        dup_err,
        BundleError::SealFileExists {
            ref destination,
            name: BUNDLE_SIGNATURE_FILE,
        } if destination == &to_dup
    ));
    assert_eq!(
        dup_err.to_string(),
        format!(
            "refused: seal file '{BUNDLE_SIGNATURE_FILE}' already exists in '{}' (destination \
             changed concurrently during publication)",
            to_dup.display()
        )
    );

    // Non-AlreadyExists I/O error on seal publish propagates as BundleError::Io.
    let to_io = dir.path().join("to-io");
    fs::create_dir(&to_io).unwrap();
    let io_err = publish_seal_files(
        &m0,
        Some(&s0),
        &to_io,
        &mut |_, _, _, _, _| Err(std::io::Error::other("linkat I/O failure")),
        &mut sync_dir_file,
    )
    .unwrap_err();
    assert!(matches!(io_err, BundleError::Io(_)));

    let to1 = dir.path().join("to1");
    fs::create_dir(&to1).unwrap();
    let (m1, s1) = staged_pair(&stage, "1");
    let mut to1_syncs = 0usize;
    let err1 = publish_seal_files(&m1, Some(&s1), &to1, &mut publish_from_dir, &mut |_| {
        to1_syncs += 1;
        if to1_syncs == 1 {
            Err(std::io::Error::other("sync sig failed"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(matches!(err1, BundleError::Io(_)));
    assert_eq!(to1_syncs, 2);
    assert!(!to1.join(BUNDLE_SIGNATURE_FILE).exists());
    assert!(!to1.join(BUNDLE_MANIFEST_FILE).exists());
}

#[test]
fn publish_seal_files_spares_replaced_entry_and_syncs_parent_dir() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    // Replaced entry is spared AND parent dir is still synced so power loss
    // cannot resurrect the prior synced orphan entry.
    let to2 = dir.path().join("to2");
    fs::create_dir(&to2).unwrap();
    let (m2, s2) = staged_pair(&stage, "2");
    let sig_dst2 = to2.join(BUNDLE_SIGNATURE_FILE);
    let mut to2_syncs = 0usize;
    let err2 = publish_seal_files(&m2, Some(&s2), &to2, &mut publish_from_dir, &mut |_| {
        to2_syncs += 1;
        if to2_syncs == 1 {
            let replacement = to2.join("replacement.tmp");
            fs::write(&replacement, b"concurrent-replacement").unwrap();
            fs::rename(&replacement, &sig_dst2).unwrap();
            Err(std::io::Error::other("sync failed after race"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(matches!(err2, BundleError::Io(_)));
    assert_eq!(to2_syncs, 2);
    assert_eq!(fs::read(&sig_dst2).unwrap(), b"concurrent-replacement");
}

#[test]
fn publish_seal_files_rolls_back_on_manifest_publish_and_final_sync_failure() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    let to3 = dir.path().join("to3");
    fs::create_dir(&to3).unwrap();
    let (m3, s3) = staged_pair(&stage, "3");
    let mut sync_sig_present = Vec::new();
    let mut fail_manifest = publish_sig_then_fail_manifest(|| {
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "raced manifest")
    });
    let err3 = publish_seal_files(&m3, Some(&s3), &to3, &mut fail_manifest, &mut |_| {
        sync_sig_present.push(to3.join(BUNDLE_SIGNATURE_FILE).exists());
        Ok(())
    })
    .unwrap_err();
    assert!(matches!(
        err3,
        BundleError::SealFileExists {
            ref destination,
            name: BUNDLE_MANIFEST_FILE,
        } if destination == &to3
    ));
    assert!(!to3.join(BUNDLE_SIGNATURE_FILE).exists());
    assert_eq!(sync_sig_present, vec![true, false]);

    let to4 = dir.path().join("to4");
    fs::create_dir(&to4).unwrap();
    let (m4, s4) = staged_pair(&stage, "4");
    let mut sync_call = 0usize;
    let err4 = publish_seal_files(&m4, Some(&s4), &to4, &mut publish_from_dir, &mut |_| {
        sync_call += 1;
        if sync_call == 2 {
            Err(std::io::Error::other("final sync failed"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(matches!(err4, BundleError::Io(_)));
    assert_eq!(sync_call, 3);
    assert!(!to4.join(BUNDLE_SIGNATURE_FILE).exists());
    assert!(!to4.join(BUNDLE_MANIFEST_FILE).exists());

    let to5 = dir.path().join("to5");
    fs::create_dir(&to5).unwrap();
    let m5 = stage.join("m5.tmp");
    fs::write(&m5, b"manifest5").unwrap();
    let mut sync5 = 0usize;
    let err5 = publish_seal_files(&m5, None, &to5, &mut publish_from_dir, &mut |_| {
        sync5 += 1;
        if sync5 == 1 {
            Err(std::io::Error::other("unsigned sync failed"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(matches!(err5, BundleError::Io(_)));
    assert_eq!(sync5, 2);
    assert!(!to5.join(BUNDLE_MANIFEST_FILE).exists());
}

#[test]
fn publish_seal_files_syncs_dir_after_concurrent_enoent() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    // Concurrent actor unlinks `bundle.json.sig` (unsynced) before `bundle.json`
    // publish fails -> rollback sees `AlreadyAbsent` and MUST still sync the
    // parent directory so power loss cannot resurrect the previously synced orphan.
    let to_enoent = dir.path().join("to-enoent");
    fs::create_dir(&to_enoent).unwrap();
    let (m1, s1) = staged_pair(&stage, "enoent");
    let sig_dst1 = to_enoent.join(BUNDLE_SIGNATURE_FILE);
    let mut sync_calls = 0usize;
    let mut remove_then_fail = publish_sig_then_fail_manifest(|| {
        fs::remove_file(&sig_dst1).unwrap();
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "raced manifest")
    });
    let err1 = publish_seal_files(
        &m1,
        Some(&s1),
        &to_enoent,
        &mut remove_then_fail,
        &mut |_| {
            sync_calls += 1;
            if sync_calls == 2 {
                Err(std::io::Error::other("enoent rollback sync EIO"))
            } else {
                Ok(())
            }
        },
    )
    .unwrap_err();
    assert_eq!(sync_calls, 2);
    assert_manifest_rollback_sync_failed(
        &err1,
        &to_enoent,
        "expected RollbackFailed(SyncDirectory) on AlreadyAbsent rollback sync failure",
    );
}

#[test]
fn publish_seal_files_pins_sig_inode_against_reuse() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    // Concurrent actor unlinks `bundle.json.sig` and immediately creates a new file
    // at the same path while `publish_seal_files` holds the open pin descriptor ->
    // POSIX cannot reuse the pinned `(dev, ino)`, so rollback spares the replacement.
    let to_pin = dir.path().join("to-pin");
    fs::create_dir(&to_pin).unwrap();
    let (m2, s2) = staged_pair(&stage, "pin");
    let sig_dst2 = to_pin.join(BUNDLE_SIGNATURE_FILE);
    let mut published_id = None;
    let mut replacement_id = None;
    let mut sig_fd_pinned = false;
    let mut unlink_and_recreate = publish_sig_then_fail_manifest(|| {
        let orig_meta = fs::symlink_metadata(&sig_dst2).unwrap();
        let orig_id = (orig_meta.dev(), orig_meta.ino());
        published_id = Some(orig_id);
        fs::remove_file(&sig_dst2).unwrap();
        #[cfg(target_os = "linux")]
        {
            sig_fd_pinned = fs::read_dir("/proc/self/fd")
                .unwrap()
                .flatten()
                .any(|entry| {
                    fs::metadata(entry.path()).is_ok_and(|meta| (meta.dev(), meta.ino()) == orig_id)
                });
        }
        #[cfg(not(target_os = "linux"))]
        {
            sig_fd_pinned = true;
        }
        fs::write(&sig_dst2, b"new-owner-sig").unwrap();
        let new_meta = fs::symlink_metadata(&sig_dst2).unwrap();
        replacement_id = Some((new_meta.dev(), new_meta.ino()));
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "raced manifest")
    });
    let err2 = publish_seal_files(
        &m2,
        Some(&s2),
        &to_pin,
        &mut unlink_and_recreate,
        &mut sync_dir_file,
    )
    .unwrap_err();
    drop(unlink_and_recreate);
    assert!(matches!(
        err2,
        BundleError::SealFileExists {
            name: BUNDLE_MANIFEST_FILE,
            ..
        }
    ));
    assert!(
        sig_fd_pinned,
        "publish_seal_files must hold an open fd pinning the published sig inode across rollback"
    );
    assert_ne!(
        published_id.unwrap(),
        replacement_id.unwrap(),
        "open pin descriptor must prevent POSIX inode reuse before rollback"
    );
    assert_eq!(fs::read(&sig_dst2).unwrap(), b"new-owner-sig");
}

#[test]
fn publish_seal_files_surfaces_rollback_sync_failure() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    // Manifest publish hits AlreadyExists, then rollback parent-dir sync fails ->
    // must surface typed RollbackFailed wrapping SealFileExists + SyncDirectory.
    let to1 = dir.path().join("to-rollback-sync-fail");
    fs::create_dir(&to1).unwrap();
    let (m1, s1) = staged_pair(&stage, "rb-sync");
    let mut sync_call = 0usize;
    let mut fail_manifest = publish_sig_then_fail_manifest(|| {
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "raced manifest")
    });
    let err1 = publish_seal_files(&m1, Some(&s1), &to1, &mut fail_manifest, &mut |_| {
        sync_call += 1;
        if sync_call == 2 {
            Err(std::io::Error::other("rollback sync EIO"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_manifest_rollback_sync_failed(
        &err1,
        &to1,
        "expected typed RollbackFailed(SyncDirectory)",
    );
    assert_eq!(
        err1.to_string(),
        format!(
            "backup publication failed (refused: seal file '{BUNDLE_MANIFEST_FILE}' already exists \
             in '{}' (destination changed concurrently during publication)) and rollback of staged \
             seal files in '{}' did not complete durably (sync directory: rollback sync EIO); an \
             orphan bundle.json.sig or bundle.json may remain",
            to1.display(),
            to1.display()
        )
    );
}

fn dac_stage_setup(dest_name: &str, tag: &str) -> Option<(TempDir, PathBuf, PathBuf, PathBuf)> {
    let dir = TempDir::new().unwrap();
    if !enforces_dac(dir.path()) {
        return None;
    }
    let stage = dir.path().join("stage");
    let to = dir.path().join(dest_name);
    fs::create_dir(&stage).unwrap();
    fs::create_dir(&to).unwrap();
    let (m, s) = staged_pair(&stage, tag);
    Some((dir, to, m, s))
}

#[test]
fn publish_seal_files_surfaces_rollback_sig_unlink_failure() {
    let Some((_dir, to2, m2, s2)) = dac_stage_setup("to-rollback-unlink-sig", "rb-unlink-sig")
    else {
        return;
    };

    // Rollback unlinkat fails on signature (dir made 0500 after sig publish) ->
    // typed RollbackStep::UnlinkSignature + PermissionDenied.
    let mut chmod_then_fail = publish_sig_then_fail_manifest(|| {
        fs::set_permissions(&to2, fs::Permissions::from_mode(0o500)).unwrap();
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "raced manifest")
    });
    let err2 = publish_seal_files(
        &m2,
        Some(&s2),
        &to2,
        &mut chmod_then_fail,
        &mut sync_dir_file,
    )
    .unwrap_err();
    fs::set_permissions(&to2, fs::Permissions::from_mode(0o700)).unwrap();
    let sig_src = match &err2 {
        BundleError::RollbackFailed {
            destination,
            cause,
            failures,
        } => {
            assert_eq!(destination, &to2);
            assert!(matches!(
                cause.as_ref(),
                BundleError::SealFileExists {
                    name: BUNDLE_MANIFEST_FILE,
                    ..
                }
            ));
            assert_eq!(failures.len(), 1);
            assert_perm_denied_failure(&failures[0], RollbackStep::UnlinkSignature)
        }
        other => panic!("expected RollbackFailed(UnlinkSignature), got {other:?}"),
    };
    assert_eq!(
        err2.to_string(),
        format!(
            "backup publication failed (refused: seal file '{BUNDLE_MANIFEST_FILE}' already \
             exists in '{}' (destination changed concurrently during publication)) and rollback \
             of staged seal files in '{}' did not complete durably (unlink \
             bundle.json.sig: {sig_src}); an orphan bundle.json.sig or \
             bundle.json may remain",
            to2.display(),
            to2.display()
        )
    );
}

#[test]
fn publish_seal_files_surfaces_rollback_both_unlink_failures() {
    let Some((_dir, to3, m3, s3)) = dac_stage_setup("to-rollback-unlink-both", "rb-unlink-both")
    else {
        return;
    };

    // Final sync fails after both seal files land and dir became 0500 -> both
    // UnlinkManifest and UnlinkSignature fail and join with "; ".
    let mut sync3 = 0usize;
    let err3 = publish_seal_files(
        &m3,
        Some(&s3),
        &to3,
        &mut publish_from_dir,
        &mut |dir_file| {
            sync3 += 1;
            if sync3 == 2 {
                fs::set_permissions(&to3, fs::Permissions::from_mode(0o500)).unwrap();
                Err(std::io::Error::other("final sync EIO"))
            } else {
                sync_dir_file(dir_file)
            }
        },
    )
    .unwrap_err();
    fs::set_permissions(&to3, fs::Permissions::from_mode(0o700)).unwrap();
    let (manifest_src, both_sig_src) = match &err3 {
        BundleError::RollbackFailed {
            destination,
            cause,
            failures,
        } => {
            assert_eq!(destination, &to3);
            assert!(matches!(cause.as_ref(), BundleError::Io(_)));
            assert_eq!(failures.len(), 2);
            (
                assert_perm_denied_failure(&failures[0], RollbackStep::UnlinkManifest),
                assert_perm_denied_failure(&failures[1], RollbackStep::UnlinkSignature),
            )
        }
        other => panic!("expected RollbackFailed(UnlinkManifest + UnlinkSignature), got {other:?}"),
    };
    assert_eq!(
        err3.to_string(),
        format!(
            "backup publication failed (io: final sync EIO) and rollback of staged seal files \
             in '{}' did not complete durably (unlink bundle.json: {manifest_src}; unlink \
             bundle.json.sig: {both_sig_src}); an orphan bundle.json.sig or bundle.json may remain",
            to3.display()
        )
    );
}

#[test]
fn publish_seal_files_rolls_back_original_directory_after_destination_rename() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    let to = dir.path().join("original-dest");
    let moved = dir.path().join("renamed-dest");
    fs::create_dir(&to).unwrap();
    let (m, s) = staged_pair(&stage, "rename");

    let mut sync_sig_in_moved = Vec::new();
    let mut fail_manifest = publish_sig_then_fail_manifest(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "manifest failed after rename",
        )
    });
    let err = publish_seal_files(&m, Some(&s), &to, &mut fail_manifest, &mut |dir_file| {
        sync_dir_file(dir_file)?;
        if !moved.exists() {
            // Rename destination after the first sidecar sync and place a decoy at `to`.
            fs::rename(&to, &moved).unwrap();
            fs::create_dir(&to).unwrap();
            fs::write(to.join(BUNDLE_SIGNATURE_FILE), b"decoy-sig").unwrap();
        }
        sync_sig_in_moved.push(moved.join(BUNDLE_SIGNATURE_FILE).exists());
        Ok(())
    })
    .unwrap_err();

    assert!(matches!(
        err,
        BundleError::SealFileExists {
            name: BUNDLE_MANIFEST_FILE,
            ..
        }
    ));
    // Pinned dirfd unlinked and synced `bundle.json.sig` in the renamed original directory
    // without touching the decoy placed at the old pathname.
    assert!(!moved.join(BUNDLE_SIGNATURE_FILE).exists());
    assert_eq!(sync_sig_in_moved, vec![true, false]);
    assert_eq!(
        fs::read(to.join(BUNDLE_SIGNATURE_FILE)).unwrap(),
        b"decoy-sig"
    );
}

#[test]
fn publish_seal_files_rolls_back_sig_on_staged_manifest_open_failure() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();

    let to1 = dir.path().join("to-stat-fail");
    fs::create_dir(&to1).unwrap();
    let missing_manifest = stage.join("missing-manifest.tmp");
    let sig1 = stage.join("sig1.tmp");
    fs::write(&sig1, b"sig1").unwrap();
    let err1 = publish_seal_files(
        &missing_manifest,
        Some(&sig1),
        &to1,
        &mut publish_from_dir,
        &mut |_| Ok(()),
    )
    .unwrap_err();
    assert!(matches!(err1, BundleError::MissingBundleEntry(_)));
    assert!(!to1.join(BUNDLE_SIGNATURE_FILE).exists());
    assert!(!to1.join(BUNDLE_MANIFEST_FILE).exists());

    let to2 = dir.path().join("to-stat-fail-raced");
    fs::create_dir(&to2).unwrap();
    let sig2 = stage.join("sig2.tmp");
    fs::write(&sig2, b"sig2").unwrap();
    let sig_dst2 = to2.join(BUNDLE_SIGNATURE_FILE);
    let err2 = publish_seal_files(
        &missing_manifest,
        Some(&sig2),
        &to2,
        &mut publish_from_dir,
        &mut |_| {
            let replacement = to2.join("replacement.sig");
            fs::write(&replacement, b"concurrent-sig").unwrap();
            fs::rename(&replacement, &sig_dst2).unwrap();
            Ok(())
        },
    )
    .unwrap_err();
    assert!(matches!(err2, BundleError::MissingBundleEntry(_)));
    assert_eq!(fs::read(&sig_dst2).unwrap(), b"concurrent-sig");
}

#[test]
fn publish_seal_files_links_pinned_staging_dir_despite_staging_tree_swap() {
    let dir = TempDir::new().unwrap();
    let stage = dir.path().join("stage");
    let moved_stage = dir.path().join("stage-moved");
    let to = dir.path().join("to");
    fs::create_dir(&stage).unwrap();
    fs::create_dir(&to).unwrap();
    let (m, s) = staged_pair(&stage, "pinned-stage");

    publish_seal_files(
        &m,
        Some(&s),
        &to,
        &mut |src_dir, src_name, _src_path, dst_dir, dst_name| {
            if dst_name == OsStr::new(BUNDLE_MANIFEST_FILE) && !moved_stage.exists() {
                // Swap the entire staging directory path with forged manifest bytes
                // after `pin_staged_seal` pinned `src_dir`.
                fs::rename(&stage, &moved_stage).unwrap();
                fs::create_dir(&stage).unwrap();
                fs::write(&m, b"forged-manifest").unwrap();
            }
            publish_noclobber_dir_at(src_dir, src_name, dst_dir, dst_name)
        },
        &mut sync_dir_file,
    )
    .unwrap();

    assert_eq!(
        fs::read(to.join(BUNDLE_MANIFEST_FILE)).unwrap(),
        b"manifest-pinned-stage"
    );
    assert_eq!(
        fs::read(to.join(BUNDLE_SIGNATURE_FILE)).unwrap(),
        b"sig-pinned-stage"
    );
    assert!(matches!(
        publish_seal_files(
            Path::new("/"),
            None,
            &to,
            &mut publish_from_dir,
            &mut sync_dir_file,
        )
        .unwrap_err(),
        BundleError::NotRegularFile(_)
    ));
}

#[test]
fn payload_publish_propagates_non_already_exists_io_error() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("source.db");
    let store = Store::open(&db).unwrap();
    let dest = dir.path().join("out");
    let err = take_bundle_with(
        &store,
        BundleOptions {
            to: &dest,
            now: "2026-12-09T00:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
        &mut |_, _| Err(std::io::Error::other("injected payload link error")),
    )
    .unwrap_err();
    assert!(matches!(err, BundleError::Io(_)));
    assert!(!dest.join(BUNDLE_MANIFEST_FILE).exists());
}
