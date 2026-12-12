//! Descriptor-anchored filesystem primitives for staging, reclaiming,
//! reading, and cleaning up a seat's private Git common directory
//! (decision 0054; decision 0138 ruling 7).
//!
//! Every operation that mutates or reads a box-writable staging directory
//! first opens that directory with `O_NOFOLLOW | O_DIRECTORY`, verifies its
//! `(dev, ino)` via `fstat` against the identity recorded at staging time,
//! and verifies disjointness from the shared `common_dir`. Subsequent
//! directory traversal and unlinking stay anchored to that verified file
//! descriptor via `openat` / `statat` / `unlinkat`, closing symlink-swap
//! TOCTOU windows before any entry is read or deleted.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{
    chmodat, fchmod, fstat, mkdirat, open, openat, statat, unlinkat, AtFlags, Dir, FileType, Mode,
    OFlags,
};

use super::errors::{staging_failed, CleanupReason, StoreError};
use super::scope::{same_path, within};

/// The only names the runner keeps out of a store the box has held: the
/// objects the seat wrote and the refs it moved. Both are VALUES. Every
/// administrative name the box could have written — `commondir`, `config`,
/// `config.worktree`, `HEAD`, `hooks`, `shallow`, `info`, `worktrees`, and
/// any name a newer git introduces later — is stripped and re-authored
/// from the shared repository before any trusted git opens the store.
pub(super) const KEPT_IN_STORE: [&str; 3] = ["objects", "refs", "packed-refs"];

/// Verify `path` is a real directory matching `expected` `(dev, ino)` and
/// completely disjoint from `common_dir`, then open and `fstat`-reverify it
/// with `O_NOFOLLOW | O_DIRECTORY`.
pub(super) fn verify_and_open_dir(
    path: &Path,
    expected: (u64, u64),
    common_dir: &Path,
) -> Result<OwnedFd, CleanupReason> {
    verify_and_open_dir_with(path, expected, common_dir, open_verified_dir)
}

fn verify_and_open_dir_with(
    path: &Path,
    expected: (u64, u64),
    common_dir: &Path,
    open_dir: impl FnOnce(&Path) -> rustix::io::Result<OwnedFd>,
) -> Result<OwnedFd, CleanupReason> {
    let meta = std::fs::symlink_metadata(path).map_err(cleanup_reason_io)?;
    if !meta.file_type().is_dir() {
        return Err(CleanupReason::NotADirectory);
    }
    let found = (meta.dev(), meta.ino());
    if found != expected {
        return Err(CleanupReason::IdentityChanged { expected, found });
    }
    if same_path(path, common_dir) || within(path, common_dir) || within(common_dir, path) {
        return Err(CleanupReason::OverlapsCommonDir);
    }
    // The box held this directory read-write, which includes the right to
    // drop mode bits on the root itself. Widen `u+rwx` ONLY after proving
    // `path` is not a symlink and matches `expected`.
    let mode = meta.permissions().mode();
    if mode & 0o700 != 0o700 {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o700));
    }
    let fd = open_dir(path).map_err(|err| {
        if err == rustix::io::Errno::LOOP || err == rustix::io::Errno::NOTDIR {
            CleanupReason::NotADirectory
        } else {
            cleanup_reason_io(err)
        }
    })?;
    let stat = fstat(&fd).map_err(cleanup_reason_io)?;
    let opened = (stat.st_dev as u64, stat.st_ino as u64);
    if opened != expected {
        return Err(CleanupReason::IdentityChanged {
            expected,
            found: opened,
        });
    }
    let _ = fchmod(&fd, Mode::RWXU);
    Ok(fd)
}

fn open_verified_dir(path: &Path) -> rustix::io::Result<OwnedFd> {
    open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

/// Take the private store back from the box before any trusted git reads
/// it as a repository, anchored on an `O_NOFOLLOW`-verified directory fd.
pub(super) fn reclaim_store_dir(
    store: &Path,
    expected: (u64, u64),
    common_dir: &Path,
    alternates: &str,
    head_contents: &str,
) -> Result<(), StoreError> {
    let dir_fd = verify_and_open_dir(store, expected, common_dir).map_err(|reason| {
        StoreError::UnsafeReclaim {
            path: store.to_path_buf(),
            reason,
        }
    })?;
    let names = read_dir_names(dir_fd.as_fd()).map_err(reclaim_failed)?;
    for name in names {
        // A name gone since the listing is not kept, and its removal is a
        // no-op.
        let kind = entry_type_at(dir_fd.as_fd(), &name).map_err(reclaim_failed)?;
        let kept =
            kind.is_some_and(is_plain) && KEPT_IN_STORE.contains(&name.to_string_lossy().as_ref());
        if !kept {
            remove_entry_at(dir_fd.as_fd(), &name).map_err(reclaim_failed)?;
        }
    }
    strip_special_subdir(dir_fd.as_fd(), OsStr::new("objects")).map_err(reclaim_failed)?;
    strip_special_subdir(dir_fd.as_fd(), OsStr::new("refs")).map_err(reclaim_failed)?;
    reauthor_store_files(dir_fd.as_fd(), common_dir, alternates, head_contents)
}

fn reauthor_store_files(
    dir_fd: BorrowedFd<'_>,
    common_dir: &Path,
    alternates: &str,
    head_contents: &str,
) -> Result<(), StoreError> {
    let objects_fd = ensure_dir_at(dir_fd, OsStr::new("objects")).map_err(reclaim_failed)?;
    // `objects/` carries the seat's commits, so it stays — but
    // `objects/info` is configuration inside it (`alternates`, `grafts`, a
    // commit-graph the box could have chosen), and the runner authors the
    // one line it needs.
    remove_entry_at(objects_fd.as_fd(), OsStr::new("info")).map_err(reclaim_failed)?;
    let info_fd = ensure_dir_at(objects_fd.as_fd(), OsStr::new("info")).map_err(reclaim_failed)?;
    write_file_at(
        info_fd.as_fd(),
        OsStr::new("alternates"),
        alternates.as_bytes(),
    )
    .map_err(reclaim_failed)?;
    write_file_at(dir_fd, OsStr::new("HEAD"), head_contents.as_bytes()).map_err(reclaim_failed)?;
    let config_src = common_dir.join("config");
    if let Some(config_bytes) = read_optional_file_nofollow(&config_src)? {
        write_file_at(dir_fd, OsStr::new("config"), &config_bytes).map_err(reclaim_failed)?;
    }
    Ok(())
}

/// Remove a staged directory only after verifying it is a real directory
/// (not a symlink) matching its staged (dev, ino) and completely disjoint
/// from common_dir.
pub(super) fn safe_remove_dir(
    path: &Path,
    expected: (u64, u64),
    common_dir: &Path,
) -> Result<(), StoreError> {
    let Some(dir_fd) = open_removable_dir(path, expected, common_dir)? else {
        return Ok(());
    };
    let cleanup_failed = |err| cleanup_io(path, err);
    clear_dir_at(dir_fd.as_fd()).map_err(cleanup_failed)?;
    drop(dir_fd);
    std::fs::remove_dir(path).map_err(cleanup_failed)
}

/// Verify path is ready for removal without deleting it.
pub(super) fn check_removable_dir(
    path: &Path,
    expected: (u64, u64),
    common_dir: &Path,
) -> Result<(), StoreError> {
    open_removable_dir(path, expected, common_dir).map(drop)
}

fn open_removable_dir(
    path: &Path,
    expected: (u64, u64),
    common_dir: &Path,
) -> Result<Option<OwnedFd>, StoreError> {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(cleanup_io(path, err)),
        Ok(_) => verify_and_open_dir(path, expected, common_dir)
            .map(Some)
            .map_err(|reason| StoreError::UnsafeCleanup {
                path: path.to_path_buf(),
                reason,
            }),
    }
}

fn cleanup_reason_io(err: impl std::fmt::Display) -> CleanupReason {
    CleanupReason::Io(err.to_string())
}

fn reclaim_failed(err: std::io::Error) -> StoreError {
    StoreError::Reclaim(err.to_string())
}

fn cleanup_io(path: &Path, err: std::io::Error) -> StoreError {
    StoreError::UnsafeCleanup {
        path: path.to_path_buf(),
        reason: cleanup_reason_io(err),
    }
}

/// Remove every entry inside `dir_fd` without removing `dir_fd` itself.
pub(super) fn clear_dir_at(dir_fd: BorrowedFd<'_>) -> std::io::Result<()> {
    for name in read_dir_names(dir_fd)? {
        remove_entry_at(dir_fd, &name)?;
    }
    Ok(())
}

struct DirFrame {
    fd: OwnedFd,
    children: Vec<OsString>,
    name_in_parent: OsString,
}

/// Unlink one name out of `parent_fd`, whatever it is: a file, a symlink,
/// or an arbitrarily deep directory tree. Never follows symlinks and widens
/// dropped directory permissions before descending so a `chmod 0000` inside
/// the box cannot stop reclaim or cleanup.
pub(super) fn remove_entry_at(parent_fd: BorrowedFd<'_>, name: &OsStr) -> std::io::Result<()> {
    if entry_type_at(parent_fd, name)? != Some(FileType::Directory) {
        // A file, a symlink, or a name already gone.
        return unlink_ignore_noent(parent_fd, name, AtFlags::empty());
    }
    let root_fd = open_dir_widen(parent_fd, name)?;
    let root_children = read_dir_names(root_fd.as_fd())?;
    let mut frames = vec![DirFrame {
        fd: root_fd,
        children: root_children,
        name_in_parent: name.to_os_string(),
    }];
    while let Some(mut frame) = frames.pop() {
        let Some(child) = frame.children.pop() else {
            let dir_name = frame.name_in_parent;
            drop(frame.fd);
            let holder = frames
                .last()
                .map(|parent| parent.fd.as_fd())
                .unwrap_or(parent_fd);
            unlink_ignore_noent(holder, &dir_name, AtFlags::REMOVEDIR)?;
            continue;
        };
        if entry_type_at(frame.fd.as_fd(), &child)? == Some(FileType::Directory) {
            let next_fd = open_dir_widen(frame.fd.as_fd(), &child)?;
            let next_children = read_dir_names(next_fd.as_fd())?;
            frames.push(frame);
            frames.push(DirFrame {
                fd: next_fd,
                children: next_children,
                name_in_parent: child,
            });
        } else {
            // A file, a symlink, or a name gone since the listing.
            unlink_ignore_noent(frame.fd.as_fd(), &child, AtFlags::empty())?;
            frames.push(frame);
        }
    }
    Ok(())
}

/// The type of `name` under `parent`, read without following a symlink, or
/// `None` once the name is gone. Every walk here lists a directory and then
/// reads each entry, so an entry removed in between is the step's to skip,
/// never a failure.
fn entry_type_at(parent: BorrowedFd<'_>, name: &OsStr) -> std::io::Result<Option<FileType>> {
    match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Ok(Some(FileType::from_raw_mode(st.st_mode))),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn open_dir_widen(parent: BorrowedFd<'_>, name: &OsStr) -> std::io::Result<OwnedFd> {
    let _ = chmodat(parent, name, Mode::RWXU, AtFlags::empty());
    let fd = openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let _ = fchmod(&fd, Mode::RWXU);
    Ok(fd)
}

fn ensure_dir_at(parent: BorrowedFd<'_>, name: &OsStr) -> std::io::Result<OwnedFd> {
    match mkdirat(parent, name, Mode::RWXU) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(err) => return Err(err.into()),
    }
    open_dir_widen(parent, name)
}

fn unlink_ignore_noent(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    flags: AtFlags,
) -> std::io::Result<()> {
    match unlinkat(parent, name, flags) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(err) => Err(err.into()),
    }
}

/// Whether a reclaimed store keeps an entry of `kind`: only a regular file or
/// a directory. A symlink could lead a trusted read out of the store, and a
/// FIFO, socket or device the box planted would block or mislead the trusted
/// `git` that reads the store next: a FIFO loose ref or `packed-refs` hangs
/// promotion's `git rev-parse`, which has no deadline, under the writer lease.
fn is_plain(kind: FileType) -> bool {
    match kind {
        FileType::RegularFile | FileType::Directory => true,
        FileType::Symlink
        | FileType::Fifo
        | FileType::Socket
        | FileType::CharacterDevice
        | FileType::BlockDevice
        | FileType::Unknown => false,
    }
}

/// Remove every entry under `subdir` a reclaimed store does not keep
/// ([`is_plain`]), descending into each directory.
fn strip_special_subdir(dir_fd: BorrowedFd<'_>, subdir: &OsStr) -> std::io::Result<()> {
    let root_fd = match open_dir_widen(dir_fd, subdir) {
        Ok(fd) => fd,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut pending = vec![root_fd];
    while let Some(cur) = pending.pop() {
        for name in read_dir_names(cur.as_fd())? {
            // A name gone since the listing is neither walked nor removed.
            let kind = entry_type_at(cur.as_fd(), &name)?;
            if kind == Some(FileType::Directory) {
                pending.push(open_dir_widen(cur.as_fd(), &name)?);
            } else if kind.is_some_and(|kind| !is_plain(kind)) {
                unlink_ignore_noent(cur.as_fd(), &name, AtFlags::empty())?;
            }
        }
    }
    Ok(())
}

fn read_dir_names(dir_fd: BorrowedFd<'_>) -> std::io::Result<Vec<OsString>> {
    let dup = openat(
        dir_fd,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut dir = Dir::read_from(&dup)?;
    let mut names = Vec::new();
    while let Some(entry) = dir.read() {
        let entry = entry?;
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        names.push(OsStr::from_bytes(bytes).to_os_string());
    }
    Ok(names)
}

fn write_file_at(parent: BorrowedFd<'_>, name: &OsStr, bytes: &[u8]) -> std::io::Result<()> {
    unlink_ignore_noent(parent, name, AtFlags::empty())?;
    let fd = openat(
        parent,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o644),
    )?;
    File::from(fd).write_all(bytes)
}

const SOURCE_READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const SOURCE_FILE: OFlags = SOURCE_READ.union(OFlags::NONBLOCK);
const SOURCE_DIR: OFlags = SOURCE_READ.union(OFlags::DIRECTORY);

fn optional_source(
    path: &Path,
    result: rustix::io::Result<OwnedFd>,
) -> Result<Option<OwnedFd>, StoreError> {
    match result {
        Ok(fd) => Ok(Some(fd)),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(rustix::io::Errno::LOOP) => Err(StoreError::SymlinkInSource {
            path: path.to_path_buf(),
        }),
        Err(err) => Err(staging_failed(err)),
    }
}

fn open_source_dir(path: &Path) -> Result<Option<OwnedFd>, StoreError> {
    optional_source(path, open(path, SOURCE_DIR, Mode::empty()))
}

fn source_type(fd: &OwnedFd) -> Result<FileType, StoreError> {
    let stat = fstat(fd).map_err(staging_failed)?;
    Ok(FileType::from_raw_mode(stat.st_mode))
}

fn read_fd(fd: OwnedFd) -> Result<Vec<u8>, StoreError> {
    let mut bytes = Vec::new();
    File::from(fd)
        .read_to_end(&mut bytes)
        .map_err(staging_failed)?;
    Ok(bytes)
}

/// Read an optional regular file without following a trailing symlink or
/// blocking on a FIFO. Returns Ok(None) when absent and
/// Err(StoreError::SymlinkInSource) on a symlink.
pub(super) fn read_optional_file_nofollow(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(fd) = optional_source(path, open(path, SOURCE_FILE, Mode::empty()))? else {
        return Ok(None);
    };
    if source_type(&fd)? != FileType::RegularFile {
        return Err(StoreError::Staging(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    read_fd(fd).map(Some)
}

fn open_dir_step_nofollow(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    full_path: &Path,
) -> Result<Option<OwnedFd>, StoreError> {
    let result = openat(parent, name, SOURCE_DIR, Mode::empty());
    if matches!(result, Err(rustix::io::Errno::NOTDIR)) {
        if statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|st| FileType::from_raw_mode(st.st_mode) == FileType::Symlink)
        {
            return Err(StoreError::SymlinkInSource {
                path: full_path.to_path_buf(),
            });
        }
        return Ok(None);
    }
    optional_source(full_path, result)
}

fn open_rel_dir_nofollow(
    root_fd: BorrowedFd<'_>,
    root_path: &Path,
    rel: &Path,
) -> Result<Option<OwnedFd>, StoreError> {
    let mut held: Option<OwnedFd> = None;
    let mut cur_path = root_path.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(name) = comp else {
            continue;
        };
        cur_path.push(name);
        let base = held.as_ref().map(AsFd::as_fd).unwrap_or(root_fd);
        let Some(next) = open_dir_step_nofollow(base, name, &cur_path)? else {
            return Ok(None);
        };
        held = Some(next);
    }
    Ok(held)
}

fn write_regular_bytes(to: &Path, bytes: Vec<u8>) -> Result<(), StoreError> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(staging_failed)?;
    }
    std::fs::write(to, bytes).map_err(staging_failed)
}

fn refuse_non_regular(path: &Path) -> StoreError {
    StoreError::Staging(format!(
        "refused to stage non-regular entry {}",
        path.display()
    ))
}

fn copy_file_at_nofollow(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    src_path: &Path,
    to: &Path,
) -> Result<(), StoreError> {
    let Some(fd) = optional_source(src_path, openat(parent, name, SOURCE_FILE, Mode::empty()))?
    else {
        return Ok(());
    };
    if source_type(&fd)? != FileType::RegularFile {
        return Err(refuse_non_regular(src_path));
    }
    write_regular_bytes(to, read_fd(fd)?)
}

fn copy_dir_fd_checked(
    src_fd: BorrowedFd<'_>,
    src_path: &Path,
    to: &Path,
    skip_top_names: &[&str],
) -> Result<(), StoreError> {
    std::fs::create_dir_all(to).map_err(staging_failed)?;
    let names = read_dir_names(src_fd).map_err(staging_failed)?;
    for name in names {
        if skip_top_names.contains(&name.to_string_lossy().as_ref()) {
            continue;
        }
        let child_src = src_path.join(&name);
        let child_dst = to.join(&name);
        let kind = entry_type_at(src_fd, &name).map_err(staging_failed)?;
        match kind {
            Some(FileType::Symlink) => return Err(StoreError::SymlinkInSource { path: child_src }),
            Some(FileType::Directory) => {
                let child_fd = open_dir_step_nofollow(src_fd, &name, &child_src)?;
                copy_opened_source(child_fd, &child_src, &child_dst)?;
            }
            // A name gone since the listing reads as absent when its leaf
            // opens, and copies nothing.
            Some(FileType::RegularFile) | None => {
                copy_file_at_nofollow(src_fd, &name, &child_src, &child_dst)?;
            }
            Some(_) => return Err(refuse_non_regular(&child_src)),
        }
    }
    Ok(())
}

/// Copy a relative directory tree `rel` below `root_dir` into `to`, walking
/// EVERY intermediate component with `O_NOFOLLOW | O_DIRECTORY` so a symlink
/// at any ancestor (such as `refs/forge/keep`) refuses fail-closed with
/// [`StoreError::SymlinkInSource`], and skipping any top-level entry listed in
/// `skip_top_names` (such as `info/refs`).
pub(super) fn copy_rel_tree_checked(
    root_dir: &Path,
    rel: &Path,
    to: &Path,
    skip_top_names: &[&str],
) -> Result<(), StoreError> {
    let Some(dir_fd) = open_rel_source_dir(root_dir, rel)? else {
        return Ok(());
    };
    copy_dir_fd_checked(dir_fd.as_fd(), &root_dir.join(rel), to, skip_top_names)
}

/// The entry names of `rel` under `root_dir`, opened on the same `O_NOFOLLOW`
/// descriptors [`copy_rel_tree_checked`] copies through: none when it is
/// absent or no directory, and a symlink on the way refuses.
pub(super) fn rel_dir_names_checked(
    root_dir: &Path,
    rel: &Path,
) -> Result<Vec<OsString>, StoreError> {
    let Some(dir_fd) = open_rel_source_dir(root_dir, rel)? else {
        return Ok(Vec::new());
    };
    read_dir_names(dir_fd.as_fd()).map_err(staging_failed)
}

fn open_rel_source_dir(root_dir: &Path, rel: &Path) -> Result<Option<OwnedFd>, StoreError> {
    let Some(root_fd) = open_source_dir(root_dir)? else {
        return Ok(None);
    };
    open_rel_dir_nofollow(root_fd.as_fd(), root_dir, rel)
}

/// Copy one name out of the shared git directory into the private one, file
/// or directory tree, anchored on `O_NOFOLLOW` file descriptors so replacing a
/// checked directory with a symlink between check and open refuses fail-closed
/// with [`StoreError::SymlinkInSource`]. A missing source name is not a
/// failure: a repository with every ref packed has no loose `refs/heads`, and
/// one that is not shallow has no `shallow`.
pub(crate) fn copy_tree_checked(from: &Path, to: &Path) -> Result<(), StoreError> {
    let fd = optional_source(from, open(from, SOURCE_FILE, Mode::empty()))?;
    copy_opened_source(fd, from, to)
}

/// Copy one source already opened without following a symlink, a directory
/// tree or a regular file, into `to`. A source that was absent (`None`)
/// copies nothing.
fn copy_opened_source(fd: Option<OwnedFd>, from: &Path, to: &Path) -> Result<(), StoreError> {
    let Some(fd) = fd else {
        return Ok(());
    };
    match source_type(&fd)? {
        FileType::Directory => copy_dir_fd_checked(fd.as_fd(), from, to, &[]),
        FileType::RegularFile => write_regular_bytes(to, read_fd(fd)?),
        _ => Err(refuse_non_regular(from)),
    }
}

/// Copy a single regular file without following symlinks on the file itself.
pub(super) fn copy_file_nofollow(from: &Path, to: &Path) -> Result<(), StoreError> {
    let Some(bytes) = read_optional_file_nofollow(from)? else {
        return Ok(());
    };
    write_regular_bytes(to, bytes)
}

/// Copy one relative ref path (`refs/heads/...` or `refs/forge/...`) from
/// `common_dir` to `store`, walking EVERY intermediate directory with
/// `O_NOFOLLOW | O_DIRECTORY` and opening the leaf with `O_NOFOLLOW |
/// O_NONBLOCK` so no symlink swap or FIFO can bypass staging.
pub(super) fn copy_loose_ref_checked(
    common_dir: &Path,
    store: &Path,
    refname: &str,
) -> Result<(), StoreError> {
    let components: Vec<&OsStr> = Path::new(refname)
        .components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    let Some((leaf, parents)) = components.split_last() else {
        return Ok(());
    };
    let Some(root_fd) = open_source_dir(common_dir)? else {
        return Ok(());
    };
    let mut parent_rel = PathBuf::new();
    for p in parents {
        parent_rel.push(p);
    }
    let parent_fd = if parents.is_empty() {
        None
    } else {
        match open_rel_dir_nofollow(root_fd.as_fd(), common_dir, &parent_rel)? {
            Some(fd) => Some(fd),
            None => return Ok(()),
        }
    };
    let base = parent_fd
        .as_ref()
        .map(AsFd::as_fd)
        .unwrap_or(root_fd.as_fd());
    copy_file_at_nofollow(base, leaf, &common_dir.join(refname), &store.join(refname))
}

/// Safely read a ref's commit OID from an unreclaimed private store without
/// spawning `git` against box-writable metadata (`commondir` / `config`).
/// Verifies `(dev, ino)` first, walks components with `O_NOFOLLOW`, opens
/// leaves with `O_NONBLOCK`, and falls back to `packed-refs`.
pub(super) fn read_private_ref(
    store: &Path,
    expected: (u64, u64),
    common_dir: &Path,
    reference: &str,
) -> Option<String> {
    let dir_fd = verify_and_open_dir(store, expected, common_dir).ok()?;
    let mut current = reference.to_string();
    for _ in 0..8 {
        if let Some(raw) = read_rel_file_nofollow(dir_fd.as_fd(), &current) {
            let trimmed = raw.trim();
            if let Some(next) = trimmed.strip_prefix("ref:") {
                current = next.trim().to_string();
                continue;
            }
            return valid_oid(trimmed).then(|| trimmed.to_string());
        }
        return read_packed_ref(dir_fd.as_fd(), &current);
    }
    None
}

/// Safely read a detached `HEAD` commit OID from `<store>/worktrees/<wt>/HEAD`
/// without spawning `git` against box-writable metadata.
pub(super) fn read_private_detached_head(
    store: &Path,
    expected: (u64, u64),
    common_dir: &Path,
    wt_name: &str,
) -> Option<String> {
    let dir_fd = verify_and_open_dir(store, expected, common_dir).ok()?;
    let rel = format!("worktrees/{wt_name}/HEAD");
    let raw = read_rel_file_nofollow(dir_fd.as_fd(), &rel)?;
    let trimmed = raw.trim();
    valid_oid(trimmed).then(|| trimmed.to_string())
}

/// Safely read raw bytes of `<store>/worktrees/<wt>/index` from an unreclaimed
/// private store without following symlinks or blocking on a FIFO.
pub(super) fn read_private_worktree_index(
    store: &Path,
    expected: (u64, u64),
    common_dir: &Path,
    wt_name: &str,
) -> Option<Vec<u8>> {
    let dir_fd = verify_and_open_dir(store, expected, common_dir).ok()?;
    read_rel_bytes_nofollow(dir_fd.as_fd(), &format!("worktrees/{wt_name}/index"))
}

/// Verify `<store>/objects` is a real directory under the verified private
/// store fd (not a symlink) and return its path for read-only alternate object
/// lookups during gate tree checks.
pub(super) fn verify_private_objects_dir(
    store: &Path,
    expected: (u64, u64),
    common_dir: &Path,
) -> Option<PathBuf> {
    let dir_fd = verify_and_open_dir(store, expected, common_dir).ok()?;
    openat(
        &dir_fd,
        "objects",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    Some(store.join("objects"))
}

fn read_rel_bytes_nofollow(dir_fd: BorrowedFd<'_>, rel: &str) -> Option<Vec<u8>> {
    let components: Vec<&OsStr> = Path::new(rel)
        .components()
        .map(|c| match c {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let (leaf, parents) = components.split_last()?;
    let mut held: Option<OwnedFd> = None;
    for parent in parents {
        let base = held.as_ref().map(AsFd::as_fd).unwrap_or(dir_fd);
        let next = openat(
            base,
            *parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?;
        held = Some(next);
    }
    let base = held.as_ref().map(AsFd::as_fd).unwrap_or(dir_fd);
    let fd = openat(
        base,
        *leaf,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let stat = fstat(&fd).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut bytes = Vec::new();
    File::from(fd).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn read_rel_file_nofollow(dir_fd: BorrowedFd<'_>, rel: &str) -> Option<String> {
    let bytes = read_rel_bytes_nofollow(dir_fd, rel)?;
    String::from_utf8(bytes).ok()
}

fn read_packed_ref(dir_fd: BorrowedFd<'_>, reference: &str) -> Option<String> {
    let text = read_rel_file_nofollow(dir_fd, "packed-refs")?;
    for line in text.lines() {
        if line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        let Some((oid, name)) = line.split_once(' ') else {
            continue;
        };
        if name == reference && valid_oid(oid) {
            return Some(oid.to_string());
        }
    }
    None
}

pub(super) fn valid_oid(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests;
