//! Fail-closed filesystem open, bounded read, streaming digest verification,
//! atomic noclobber publication, and directory accounting for recovery bundles
//! (decision 0141, #431).

use std::ffi::OsStr;
use std::fs::{File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use brokkr_core::canonical::{is_sha256_hex, sha256_bytes};
use brokkr_store::backup::{stream_copy_and_hash, INVENTORY_MAX_BYTES};
use brokkr_store::ports::sync_dir;
use rustix::fs::{linkat, openat, statat, unlinkat, AtFlags, Mode, OFlags, Stat, CWD};
use tempfile::{Builder, TempDir};

use super::{
    BundleError, BundleManifest, FileEntry, JournalInventory, BUNDLE_MANIFEST_FILE, INVENTORY_FILE,
    MANIFEST_MAX_BYTES, RECOVERY_BUNDLE_FORMAT,
};

/// Verify a directory is absent or empty without following symlinks.
pub(crate) fn check_absent_or_empty_dir(path: &Path) -> Result<(), BundleError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => {
            if std::fs::read_dir(path)?.next().is_some() {
                Err(BundleError::DestinationNotEmpty(path.to_path_buf()))
            } else {
                Ok(())
            }
        }
        Ok(_) => Err(BundleError::DestinationNotDirectory(path.to_path_buf())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

/// Ensure `path` is an empty directory, creating it if absent.
pub(crate) fn prepare_empty_dir(path: &Path) -> Result<(), BundleError> {
    check_absent_or_empty_dir(path)?;
    if std::fs::symlink_metadata(path).is_err() {
        std::fs::create_dir_all(path)?;
    }
    Ok(())
}

/// Create a private owner-only (`0o700`) temporary directory under `parent`
/// with `prefix`, enforcing exact `0o700` mode regardless of process `umask`.
pub(crate) fn private_tempdir_in(parent: &Path, prefix: &str) -> Result<TempDir, BundleError> {
    let mode = Permissions::from_mode(0o700);
    let dir = Builder::new()
        .prefix(prefix)
        .permissions(mode.clone())
        .tempdir_in(parent)?;
    std::fs::set_permissions(dir.path(), mode)?;
    Ok(dir)
}

/// Create a private owner-only (`0o700`) temporary directory in the system
/// temporary directory, enforcing exact `0o700` mode regardless of `umask`.
pub(crate) fn private_tempdir(prefix: &str) -> Result<TempDir, BundleError> {
    private_tempdir_in(&std::env::temp_dir(), prefix)
}

/// Validate a run id is safe to use as a filename component.
pub(crate) fn validate_run_id(run_id: &str) -> Result<(), BundleError> {
    let valid = !run_id.is_empty()
        && run_id.len() <= 128
        && run_id != "."
        && run_id != ".."
        && !run_id.contains("..")
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if valid {
        Ok(())
    } else {
        Err(BundleError::UnsafeRunId(run_id.to_owned()))
    }
}

/// Validate a relative path from a bundle manifest contains only normal components.
pub(crate) fn validate_relative_path(rel: &str) -> Result<PathBuf, BundleError> {
    if rel.is_empty() || rel.contains('\0') {
        return Err(BundleError::UnsafeRelativePath {
            path: rel.to_owned(),
        });
    }
    let mut normalized = PathBuf::new();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            _ => {
                return Err(BundleError::UnsafeRelativePath {
                    path: rel.to_owned(),
                });
            }
        }
    }
    Ok(normalized)
}

fn open_at_mapped(
    dir: BorrowedFd<'_>,
    part: &OsStr,
    full: &Path,
    flags: OFlags,
) -> Result<OwnedFd, BundleError> {
    match openat(dir, part, flags, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(err) if err == rustix::io::Errno::NOENT => {
            Err(BundleError::MissingBundleEntry(full.to_path_buf()))
        }
        Err(err) if err == rustix::io::Errno::LOOP => {
            Err(BundleError::SymlinkNotAllowed(full.to_path_buf()))
        }
        Err(err) if err == rustix::io::Errno::NOTDIR => {
            if std::fs::symlink_metadata(full).is_ok_and(|meta| meta.file_type().is_symlink()) {
                Err(BundleError::SymlinkNotAllowed(full.to_path_buf()))
            } else {
                Err(BundleError::NotDirectory(full.to_path_buf()))
            }
        }
        Err(err) => Err(BundleError::UnreadableFile {
            path: full.to_path_buf(),
            source: std::io::Error::from(err),
        }),
    }
}

/// Unix mode bits and `(dev, ino)` file identity read via `fstat` from an
/// already-opened regular file descriptor.
pub(crate) struct RegularFileStat {
    pub(crate) mode: u32,
    pub(crate) identity: (u64, u64),
}

fn ensure_regular_fd_with_stat(
    fd: OwnedFd,
    full: &Path,
) -> Result<(File, RegularFileStat), BundleError> {
    let file = File::from(fd);
    let meta = file
        .metadata()
        .ok()
        .filter(std::fs::Metadata::is_file)
        .ok_or_else(|| BundleError::NotRegularFile(full.to_path_buf()))?;
    let stat = RegularFileStat {
        mode: meta.permissions().mode() & 0o7777,
        identity: (meta.dev(), meta.ino()),
    };
    Ok((file, stat))
}

fn ensure_regular_fd(fd: OwnedFd, full: &Path) -> Result<File, BundleError> {
    Ok(ensure_regular_fd_with_stat(fd, full)?.0)
}

/// Open `name` inside `dir_fd` read-only without blocking on FIFOs or
/// following symlinks, verifying the opened descriptor is a regular file and
/// returning its Unix permission mode bits and `(dev, ino)` identity from the
/// opened descriptor.
pub(crate) fn open_regular_file_at_with_stat(
    dir_fd: BorrowedFd<'_>,
    name: &OsStr,
    full: &Path,
) -> Result<(File, RegularFileStat), BundleError> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let fd = open_at_mapped(dir_fd, name, full, flags)?;
    ensure_regular_fd_with_stat(fd, full)
}

/// Open a path read-only without blocking on FIFOs or following symlinks,
/// verifying the opened descriptor is a regular file and returning its Unix
/// permission mode bits and `(dev, ino)` identity from the opened descriptor.
pub(crate) fn open_regular_file_with_stat(
    path: &Path,
) -> Result<(File, RegularFileStat), BundleError> {
    open_regular_file_at_with_stat(CWD, path.as_os_str(), path)
}

/// Open a path read-only without blocking on FIFOs or following symlinks,
/// verifying the opened descriptor is a regular file.
pub(crate) fn open_regular_file(path: &Path) -> Result<File, BundleError> {
    Ok(open_regular_file_with_stat(path)?.0)
}

/// Open a relative path under `root`, refusing symbolic links on EVERY
/// intermediate directory component (`O_DIRECTORY | O_NOFOLLOW`) as well as
/// the leaf (`O_NONBLOCK | O_NOFOLLOW` + `fstat().is_file()`).
pub(crate) fn open_regular_under(root: &Path, rel: &str) -> Result<(PathBuf, File), BundleError> {
    let normalized = validate_relative_path(rel)?;
    let components: Vec<&OsStr> = normalized.components().map(|c| c.as_os_str()).collect();
    // `validate_relative_path` guarantees at least one normal component (bound
    // by `bundle_fs_and_inventory_agreement_edge_guards`).
    let (leaf, parents) = components
        .split_last()
        .expect("validate_relative_path guarantees at least one component");
    let root_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut dir = open_at_mapped(CWD, root.as_os_str(), root, root_flags)?;
    let mut cur = root.to_path_buf();
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for parent in parents {
        cur.push(parent);
        dir = open_at_mapped(dir.as_fd(), parent, &cur, dir_flags)?;
    }
    cur.push(leaf);
    let leaf_flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = open_at_mapped(dir.as_fd(), leaf, &cur, leaf_flags)?;
    Ok((cur.clone(), ensure_regular_fd(fd, &cur)?))
}

/// Read at most `bound` bytes from `file` into `bytes`, failing closed with
/// [`BundleError::FileTooLarge`] when more bytes exist.
pub(crate) fn read_bounded_into(
    path: &Path,
    file: File,
    bound: u64,
    bytes: &mut Vec<u8>,
) -> Result<(), BundleError> {
    file.take(bound.saturating_add(1)).read_to_end(bytes)?;
    if bytes.len() as u64 > bound {
        return Err(BundleError::FileTooLarge {
            path: path.to_path_buf(),
            bound,
        });
    }
    Ok(())
}

/// Read at most `bound` bytes from an already-opened regular file handle.
pub(crate) fn read_bounded_handle(
    path: &Path,
    file: File,
    bound: u64,
) -> Result<Vec<u8>, BundleError> {
    let mut bytes = Vec::new();
    read_bounded_into(path, file, bound, &mut bytes)?;
    Ok(bytes)
}

/// Open a path read-only without blocking on FIFOs or following symlinks,
/// verifying it is a regular file and reading at most `bound` bytes.
pub(crate) fn read_bounded_regular(path: &Path, bound: u64) -> Result<Vec<u8>, BundleError> {
    let file = open_regular_file(path)?;
    read_bounded_handle(path, file, bound)
}

/// Read exact raw bytes of `bundle.json` from `dir`, refusing symlinks,
/// non-regular files, and manifests exceeding [`MANIFEST_MAX_BYTES`].
pub(crate) fn read_bundle_manifest_bytes(dir: &Path) -> Result<Vec<u8>, BundleError> {
    let path = dir.join(BUNDLE_MANIFEST_FILE);
    match read_bounded_regular(&path, MANIFEST_MAX_BYTES) {
        Ok(bytes) => Ok(bytes),
        Err(BundleError::MissingBundleEntry(_)) => {
            Err(BundleError::MissingBundleManifest(dir.to_path_buf()))
        }
        Err(err) => Err(err),
    }
}

/// Parse and validate `bundle.json` from already-read exact bytes.
pub(crate) fn parse_bundle_manifest(bytes: &[u8]) -> Result<BundleManifest, BundleError> {
    let manifest: BundleManifest = serde_json::from_slice(bytes)
        .map_err(|source| BundleError::InvalidBundleManifest { source })?;
    if manifest.format != RECOVERY_BUNDLE_FORMAT {
        return Err(BundleError::UnknownBundleFormat {
            found: manifest.format,
        });
    }
    Ok(manifest)
}

/// Read and validate `bundle.json` from `dir`, refusing symlinks.
#[cfg(test)]
pub(crate) fn read_bundle_manifest(dir: &Path) -> Result<BundleManifest, BundleError> {
    let bytes = read_bundle_manifest_bytes(dir)?;
    parse_bundle_manifest(&bytes)
}

/// Parse already-read bytes of decision 0100's `inventory.json`.
pub(crate) fn parse_journal_inventory(
    bytes: &[u8],
    path: &Path,
) -> Result<JournalInventory, BundleError> {
    let inventory: JournalInventory =
        serde_json::from_slice(bytes).map_err(|err| BundleError::InvalidJournalInventory {
            path: path.to_path_buf(),
            detail: err.to_string(),
        })?;
    if inventory.format != "brokkr.journal-backup.v1"
        && inventory.format != brokkr_store::backup::JOURNAL_BACKUP_FORMAT
    {
        return Err(BundleError::InvalidJournalInventory {
            path: path.to_path_buf(),
            detail: format!("unknown journal inventory format '{}'", inventory.format),
        });
    }
    Ok(inventory)
}

/// Read and parse decision 0100's `inventory.json` from `dir`, refusing symlinks.
pub(crate) fn read_journal_inventory(
    dir: &Path,
) -> Result<(JournalInventory, Vec<u8>), BundleError> {
    let path = dir.join(INVENTORY_FILE);
    let bytes = read_bounded_regular(&path, INVENTORY_MAX_BYTES)?;
    let inventory = parse_journal_inventory(&bytes, &path)?;
    Ok((inventory, bytes))
}

fn open_verified_entry(root: &Path, entry: &FileEntry) -> Result<(PathBuf, File), BundleError> {
    if !is_sha256_hex(&entry.sha256) {
        return Err(BundleError::EntryChecksumMismatch {
            path: entry.path.clone(),
            found: "<invalid-expected-digest>".into(),
            expected: entry.sha256.clone(),
        });
    }
    open_regular_under(root, &entry.path)
}

/// Verify a regular file under `root` (with no symlink on any directory or
/// leaf component) matches `entry`'s size and SHA-256, returning its bytes.
pub(crate) fn verify_file_entry(
    root: &Path,
    entry: &FileEntry,
    max_bytes: u64,
) -> Result<Vec<u8>, BundleError> {
    let (full, file) = open_verified_entry(root, entry)?;
    let bytes = read_bounded_handle(&full, file, max_bytes)?;
    if bytes.len() as u64 != entry.bytes {
        return Err(BundleError::EntrySizeMismatch {
            path: entry.path.clone(),
            found: bytes.len() as u64,
            expected: entry.bytes,
        });
    }
    let found = sha256_bytes(&bytes);
    if found != entry.sha256 {
        return Err(BundleError::EntryChecksumMismatch {
            path: entry.path.clone(),
            found,
            expected: entry.sha256.clone(),
        });
    }
    Ok(bytes)
}

fn stream_verify_entry_to(
    root: &Path,
    entry: &FileEntry,
    max_bytes: u64,
    writer: &mut dyn Write,
) -> Result<(), BundleError> {
    let (full, file) = open_verified_entry(root, entry)?;
    let (total, found) = stream_copy_and_hash(file.take(max_bytes.saturating_add(1)), writer)?;
    if total > max_bytes {
        return Err(BundleError::FileTooLarge {
            path: full,
            bound: max_bytes,
        });
    }
    if total != entry.bytes {
        return Err(BundleError::EntrySizeMismatch {
            path: entry.path.clone(),
            found: total,
            expected: entry.bytes,
        });
    }
    if found != entry.sha256 {
        return Err(BundleError::EntryChecksumMismatch {
            path: entry.path.clone(),
            found,
            expected: entry.sha256.clone(),
        });
    }
    Ok(())
}

/// Stream-verify a regular file under `root` against `entry`'s size and
/// SHA-256 using `brokkr-store`'s single 64 KiB read-and-hash loop without
/// buffering the file in memory.
pub(crate) fn verify_file_entry_streaming(
    root: &Path,
    entry: &FileEntry,
    max_bytes: u64,
) -> Result<(), BundleError> {
    stream_verify_entry_to(root, entry, max_bytes, &mut std::io::sink())
}

/// Stream-verify a regular file under `root` against `entry`'s size and
/// SHA-256 while copying it into a private (`0o600`) staged file in one pass.
pub(crate) fn stage_verified_file_entry(
    root: &Path,
    entry: &FileEntry,
    max_bytes: u64,
    dest: &Path,
) -> Result<(), BundleError> {
    let mut staged = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    stream_verify_entry_to(root, entry, max_bytes, &mut staged)
}

/// Write bytes to a brand-new regular file and flush them to durable storage.
pub(crate) fn write_synced_file(target: &Path, payload: &[u8]) -> Result<(), BundleError> {
    let mut handle = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(target)?;
    handle.write_all(payload)?;
    handle.sync_all()?;
    Ok(())
}

/// Atomically publish `staged` at `destination` without overwriting an existing entry.
pub(crate) fn publish_noclobber(staged: &Path, destination: &Path) -> std::io::Result<()> {
    publish_noclobber_at(staged, CWD, destination.as_os_str())
}

/// Atomically publish `staged` as `name` inside the pinned directory descriptor
/// `dir_fd` without overwriting an existing entry.
pub(crate) fn publish_noclobber_at(
    staged: &Path,
    dir_fd: BorrowedFd<'_>,
    name: &OsStr,
) -> std::io::Result<()> {
    publish_noclobber_dir_at(CWD, staged.as_os_str(), dir_fd, name)
}

/// Atomically publish `src_name` from the pinned source directory descriptor
/// `src_dir` as `dst_name` inside the pinned destination directory descriptor
/// `dst_dir` without overwriting an existing entry or re-resolving parent paths.
pub(crate) fn publish_noclobber_dir_at(
    src_dir: BorrowedFd<'_>,
    src_name: &OsStr,
    dst_dir: BorrowedFd<'_>,
    dst_name: &OsStr,
) -> std::io::Result<()> {
    linkat(src_dir, src_name, dst_dir, dst_name, AtFlags::empty()).map_err(std::io::Error::from)?;
    unlinkat(src_dir, src_name, AtFlags::empty()).ok();
    Ok(())
}

/// Open `dir` as a pinned directory handle without following a trailing
/// symbolic link (`O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`).
pub(crate) fn open_dir_no_follow(dir: &Path) -> Result<File, BundleError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = openat(CWD, dir.as_os_str(), flags, Mode::empty())
        .map_err(|err| BundleError::Io(std::io::Error::from(err)))?;
    Ok(File::from(fd))
}

#[cfg(target_os = "linux")]
fn stat_identity(stat: &Stat) -> (u64, u64) {
    (stat.st_dev, stat.st_ino)
}

#[cfg(target_os = "macos")]
fn stat_identity(stat: &Stat) -> (u64, u64) {
    (stat.st_dev as u64, stat.st_ino)
}

/// Outcome of an inode-guarded `unlinkat` on a pinned directory descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnlinkOutcome {
    /// Entry was already absent (`ENOENT`); the parent directory still requires
    /// a sync so an unsynced concurrent unlink cannot revert on power loss.
    AlreadyAbsent,
    /// Entry's `(st_dev, st_ino)` belonged to a different file and was spared;
    /// the parent directory still requires a sync so crash recovery cannot
    /// resurrect an earlier synced orphan entry.
    Replaced,
    /// Entry matched and `unlinkat` succeeded.
    Unlinked,
}

/// Unlink `name` directly under the pinned directory descriptor `dir_fd` only
/// when its `(st_dev, st_ino)` still matches `expected`, pairing
/// `statat(..., AT_SYMLINK_NOFOLLOW)` with `unlinkat` and propagating any
/// non-`ENOENT` `statat` or `unlinkat` error.
///
/// POSIX and Linux have no atomic `unlink_by_inode` syscall, so this narrows
/// the race window to a same-directory replacement between `statat` and
/// `unlinkat` while eliminating parent-path re-resolution and directory-rename
/// races across publication and rollback. Callers hold an open file descriptor
/// to the published inode across seal and rollback so POSIX cannot reuse its
/// `(st_dev, st_ino)` before rollback finishes.
pub(crate) fn unlink_if_same_at(
    dir_fd: BorrowedFd<'_>,
    name: &OsStr,
    expected: (u64, u64),
) -> Result<UnlinkOutcome, std::io::Error> {
    let now = match statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) => return Ok(UnlinkOutcome::AlreadyAbsent),
        Err(err) => return Err(std::io::Error::from(err)),
    };
    if stat_identity(&now) != expected {
        return Ok(UnlinkOutcome::Replaced);
    }
    unlinkat(dir_fd, name, AtFlags::empty()).map_err(std::io::Error::from)?;
    Ok(UnlinkOutcome::Unlinked)
}

/// Sync an already-opened directory handle via [`File::sync_all`] (`F_FULLFSYNC`
/// on macOS, `fsync` on Linux) so published or unlinked entries survive power
/// loss. macOS may answer `EINVAL` for directory sync; on Linux `EINVAL` is
/// never suppressed.
pub(crate) fn sync_dir_file(dir: &File) -> std::io::Result<()> {
    sync_dir_file_with(|| dir.sync_all())
}

pub(crate) fn sync_dir_file_with(
    sync: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        sync().or_else(|err| {
            if err.kind() == std::io::ErrorKind::InvalidInput {
                Ok(())
            } else {
                Err(err)
            }
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        sync()
    }
}

/// Sync a directory by path through `brokkr-store`'s path-based directory-sync
/// helper (sibling of [`sync_dir_file`], which syncs an already-opened handle
/// under the same macOS `EINVAL` rule).
pub(crate) fn sync_directory(dir: &Path) -> Result<(), BundleError> {
    Ok(sync_dir(dir)?)
}

/// Sum regular-file bytes recursively under `root` without following symlinks.
pub(crate) fn dir_regular_bytes(root: &Path) -> Result<u64, BundleError> {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.file_type().is_dir() {
                stack.push(path);
            } else if meta.file_type().is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Ok(total)
}
