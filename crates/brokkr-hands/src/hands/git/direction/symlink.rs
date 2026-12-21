//! Recording what a symlink in walked direction content names.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::route::{self, CanonicalPath};
use super::super::GitPinError;
use super::record::Record;

pub(super) struct SymlinkTarget {
    pub(super) path: PathBuf,
    pub(super) record: Record,
    pub(super) bytes: Option<u64>,
    pub(super) is_directory: bool,
}

fn regular_target(path: &Path, dry_run: bool) -> Result<(Record, u64), GitPinError> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| route::entry_io(path, error))?;
    if dry_run {
        return Ok((
            Record::Regular {
                digest: [0; 32],
                executable: meta.mode() & 0o111 != 0,
            },
            meta.len(),
        ));
    }
    let (digest, executable, bytes) = super::record::hash_regular(path)?;
    Ok((Record::Regular { digest, executable }, bytes))
}

pub(super) fn observe_target(
    link_path: &Path,
    link: &[u8],
    dry_run: bool,
) -> Result<SymlinkTarget, GitPinError> {
    let meta = match std::fs::metadata(link_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let base = link_path.parent().unwrap_or(link_path);
            let target = CanonicalPath::of(&base.join(OsStr::from_bytes(link)))?.into_path();
            return Ok(SymlinkTarget {
                path: target,
                record: Record::Absent,
                bytes: None,
                is_directory: false,
            });
        }
        Err(error) => return Err(route::entry_io(link_path, error)),
    };
    let path = std::fs::canonicalize(link_path).unwrap_or_else(|_| link_path.to_path_buf());
    if meta.file_type().is_file() {
        let (record, bytes) = regular_target(&path, dry_run)?;
        return Ok(SymlinkTarget {
            path,
            record,
            bytes: Some(bytes),
            is_directory: false,
        });
    }
    if meta.file_type().is_dir() {
        return Ok(SymlinkTarget {
            path,
            record: Record::Identified {
                device: meta.dev(),
                inode: meta.ino(),
            },
            bytes: None,
            is_directory: true,
        });
    }
    Ok(SymlinkTarget {
        path,
        record: Record::Special {
            format: meta.mode() & libc::S_IFMT,
            rdev: meta.rdev(),
        },
        bytes: None,
        is_directory: false,
    })
}
