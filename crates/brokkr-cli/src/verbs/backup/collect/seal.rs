//! Dirfd-pinned seal publication (`bundle.json.sig` + `bundle.json`) and
//! inode-guarded rollback (decision 0145 R3).

use std::ffi::OsStr;
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;

use brokkr_store::backup::parent_of;

use super::super::bundle::{
    open_dir_no_follow, open_regular_file_at_with_stat, unlink_if_same_at, BundleError,
    RegularFileStat, RollbackFailure, RollbackStep, UnlinkOutcome, BUNDLE_MANIFEST_FILE,
};
use super::super::signature::BUNDLE_SIGNATURE_FILE;

fn rollback_seal_files(
    dir: &File,
    to: &Path,
    manifest_id: Option<(u64, u64)>,
    sig_id: Option<(u64, u64)>,
    sync: &mut dyn FnMut(&File) -> std::io::Result<()>,
    cause: BundleError,
) -> BundleError {
    let mut needs_sync = false;
    let mut failures: Vec<RollbackFailure> = Vec::new();
    for (name, step, id) in [
        (
            BUNDLE_MANIFEST_FILE,
            RollbackStep::UnlinkManifest,
            manifest_id,
        ),
        (BUNDLE_SIGNATURE_FILE, RollbackStep::UnlinkSignature, sig_id),
    ] {
        if let Some(expected) = id {
            match unlink_if_same_at(dir.as_fd(), OsStr::new(name), expected) {
                Ok(
                    UnlinkOutcome::Unlinked
                    | UnlinkOutcome::AlreadyAbsent
                    | UnlinkOutcome::Replaced,
                ) => needs_sync = true,
                Err(source) => failures.push(RollbackFailure { step, source }),
            }
        }
    }
    if needs_sync {
        if let Err(source) = sync(dir) {
            failures.push(RollbackFailure {
                step: RollbackStep::SyncDirectory,
                source,
            });
        }
    }
    if failures.is_empty() {
        cause
    } else {
        BundleError::RollbackFailed {
            destination: to.to_path_buf(),
            cause: Box::new(cause),
            failures,
        }
    }
}

fn map_seal_publish_err(err: std::io::Error, to_root: &Path, name: &'static str) -> BundleError {
    if err.kind() == std::io::ErrorKind::AlreadyExists {
        BundleError::SealFileExists {
            destination: to_root.to_path_buf(),
            name,
        }
    } else {
        BundleError::Io(err)
    }
}

fn pin_staged_seal(src: &Path) -> Result<(File, &OsStr, File, RegularFileStat), BundleError> {
    let name = src
        .file_name()
        .ok_or_else(|| BundleError::NotRegularFile(src.to_path_buf()))?;
    let stage_dir = open_dir_no_follow(parent_of(src))?;
    let (file, stat) = open_regular_file_at_with_stat(stage_dir.as_fd(), name, src)?;
    Ok((stage_dir, name, file, stat))
}

/// Publish `bundle.json.sig` (when signed) and `bundle.json` LAST via noclobber
/// hard link from pinned staging directory handles into a single destination
/// directory handle pinned across the entire seal sequence, holding open
/// descriptors to each staged inode until seal or rollback finishes so POSIX
/// cannot reuse their `(st_dev, st_ino)` and a staging-tree swap cannot link
/// replacement bytes. Syncs the pinned directory after each link and rolls back
/// published files via [`unlink_if_same_at`] plus a directory sync on that same
/// handle when any step before final sync fails. Any rollback unlink or sync
/// error is surfaced via [`BundleError::RollbackFailed`].
/// Callback invoked to hard-link one staged seal file from its pinned source
/// directory into the pinned destination directory.
pub(in super::super) type SealPublishFn<'a> =
    &'a mut dyn FnMut(BorrowedFd<'_>, &OsStr, &Path, BorrowedFd<'_>, &OsStr) -> std::io::Result<()>;

pub(in super::super) fn publish_seal_files(
    staged_manifest: &Path,
    staged_sig: Option<&Path>,
    to: &Path,
    publish_at: SealPublishFn<'_>,
    sync: &mut dyn FnMut(&File) -> std::io::Result<()>,
) -> Result<(), BundleError> {
    let dir = open_dir_no_follow(to)?;
    let sig_pin = match staged_sig {
        Some(src) => {
            let (stage_dir, src_name, pin, stat) = pin_staged_seal(src)?;
            publish_at(
                stage_dir.as_fd(),
                src_name,
                src,
                dir.as_fd(),
                OsStr::new(BUNDLE_SIGNATURE_FILE),
            )
            .map_err(|err| map_seal_publish_err(err, to, BUNDLE_SIGNATURE_FILE))?;
            if let Err(err) = sync(&dir) {
                return Err(rollback_seal_files(
                    &dir,
                    to,
                    None,
                    Some(stat.identity),
                    sync,
                    err.into(),
                ));
            }
            Some((pin, stat.identity))
        }
        None => None,
    };
    let sig_id = sig_pin.as_ref().map(|(_, id)| *id);
    let (manifest_stage_dir, manifest_name, manifest_pin, manifest_stat) =
        match pin_staged_seal(staged_manifest) {
            Ok(pinned) => pinned,
            Err(err) => return Err(rollback_seal_files(&dir, to, None, sig_id, sync, err)),
        };
    if let Err(err) = publish_at(
        manifest_stage_dir.as_fd(),
        manifest_name,
        staged_manifest,
        dir.as_fd(),
        OsStr::new(BUNDLE_MANIFEST_FILE),
    )
    .map_err(|err| map_seal_publish_err(err, to, BUNDLE_MANIFEST_FILE))
    {
        return Err(rollback_seal_files(&dir, to, None, sig_id, sync, err));
    }
    if let Err(err) = sync(&dir) {
        return Err(rollback_seal_files(
            &dir,
            to,
            Some(manifest_stat.identity),
            sig_id,
            sync,
            err.into(),
        ));
    }
    drop((manifest_pin, sig_pin));
    Ok(())
}
