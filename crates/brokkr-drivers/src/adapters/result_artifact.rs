//! Fail-closed sanitising of a child-written result file for a staged
//! credential attempt (#1705).
//!
//! The result file is untrusted workspace data: it may be a symlink planted
//! during the turn, may be read-only, and may carry a credential the staged
//! database mask knows. Opening never follows a link, rewriting verifies the
//! opened identity, and a rewrite that cannot land removes the original or
//! refuses rather than reporting a successful turn with plaintext on disk.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::secret::{self, BoundSecret};

/// What happened to a result path during a scrub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScrubOutcome {
    Absent,
    Rewritten,
    Removed,
}

/// One opened regular result file and the identity it was opened with.
pub(super) struct ResultFile {
    path: PathBuf,
    file: File,
    file_id: u128,
}

impl ResultFile {
    pub(super) fn read(&mut self) -> io::Result<Vec<u8>> {
        let mut raw = Vec::new();
        self.file.read_to_end(&mut raw)?;
        Ok(raw)
    }

    /// Rewrite the opened file in place, first relaxing an owner write mode
    /// on the already-opened inode. If the write cannot land, remove the
    /// original fail-closed; only when removal also fails is the error
    /// returned.
    pub(super) fn write_masked(&self, bytes: &[u8]) -> io::Result<ScrubOutcome> {
        Self::write_or_remove_with(|| self.rewrite(bytes), || self.remove())
    }

    fn write_or_remove_with(
        write: impl FnOnce() -> io::Result<()>,
        remove: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<ScrubOutcome> {
        match write() {
            Ok(()) => Ok(ScrubOutcome::Rewritten),
            Err(error) => match remove() {
                Ok(()) => Ok(ScrubOutcome::Removed),
                Err(_) => Err(error),
            },
        }
    }

    fn rewrite(&self, bytes: &[u8]) -> io::Result<()> {
        let mut writer = match self.open_writer() {
            Ok(writer) => writer,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                self.file
                    .set_permissions(fs::Permissions::from_mode(0o600))?;
                self.open_writer()?
            }
            Err(error) => return Err(error),
        };
        self.verify_identity(&writer.metadata()?)?;
        writer.set_len(0)?;
        writer.seek(SeekFrom::Start(0))?;
        writer.write_all(bytes)
    }

    fn open_writer(&self) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&self.path)
    }

    fn verify_identity(&self, meta: &fs::Metadata) -> io::Result<()> {
        if file_id(meta) != self.file_id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "result file identity changed",
            ));
        }
        if meta.nlink() != 1 {
            return Err(hard_link_refusal());
        }
        Ok(())
    }

    /// Remove the path only while it still names the opened file inode.
    fn remove(&self) -> io::Result<()> {
        self.verify_identity(&fs::symlink_metadata(&self.path)?)?;
        fs::remove_file(&self.path)
    }
}

/// Open `path` without following links and require a regular file.
pub(super) fn open_result(path: &Path) -> io::Result<ResultFile> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "result path is not a regular file",
        ));
    }
    if meta.nlink() != 1 {
        return Err(hard_link_refusal());
    }
    Ok(ResultFile {
        path: path.to_path_buf(),
        file,
        file_id: file_id(&meta),
    })
}

fn file_id(meta: &fs::Metadata) -> u128 {
    (u128::from(meta.dev()) << 64) | u128::from(meta.ino())
}

#[derive(Debug, thiserror::Error)]
#[error("result path has multiple hard links")]
struct HardLinkRefusal;

fn hard_link_refusal() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, HardLinkRefusal)
}

fn is_hard_link_refusal(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|source| source.is::<HardLinkRefusal>())
}

/// Remove a result file fail-closed when the staged credential itself is
/// compromised and the mask cannot promise to know every secret it wrote.
/// A symlink is unlinked without touching its target; a non-regular entry is
/// left alone; a hard-linked regular file is refused so no surviving link
/// keeps plaintext readable.
pub(super) fn remove_fail_closed(path: &Path) -> io::Result<ScrubOutcome> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ScrubOutcome::Absent),
        Err(error) => Err(error),
        Ok(meta) if meta.file_type().is_symlink() || meta.is_file() => {
            if meta.is_file() && meta.nlink() > 1 {
                return Err(hard_link_refusal());
            }
            match fs::remove_file(path) {
                Ok(()) => Ok(ScrubOutcome::Removed),
                Err(_) if meta.is_file() => {
                    // The directory refuses the unlink, but the file itself may
                    // still be writable: truncate it in place so secret bytes
                    // cannot remain readable, using the same identity-checked
                    // rewrite the success path uses.
                    let artifact = open_result(path)?;
                    artifact.write_masked(&[])
                }
                Err(error) => Err(error),
            }
        }
        Ok(_) => Ok(ScrubOutcome::Absent),
    }
}

/// Mask or remove a result file on a non-success exit path. A symlink is
/// unlinked without touching its target; a non-regular entry is left alone.
pub(super) fn scrub(path: &Path, bindings: &[BoundSecret]) -> io::Result<ScrubOutcome> {
    let mut artifact = match open_result(path) {
        Ok(artifact) => artifact,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(ScrubOutcome::Absent),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            fs::remove_file(path)?;
            return Ok(ScrubOutcome::Removed);
        }
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return remove_fail_closed(path);
        }
        Err(error) if is_hard_link_refusal(&error) => return Err(error),
        Err(_) => return Ok(ScrubOutcome::Absent),
    };
    let raw = artifact.read()?;
    let masked = match serde_json::from_slice::<Value>(&raw) {
        Ok(mut value) => {
            secret::mask_json(&mut value, bindings);
            value.to_string()
        }
        Err(_) => {
            artifact.remove()?;
            return Ok(ScrubOutcome::Removed);
        }
    };
    artifact.write_masked(masked.as_bytes())
}

#[cfg(test)]
mod tests;
