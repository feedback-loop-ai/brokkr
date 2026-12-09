//! Publish and recover immutable gate patch files relative to held directories.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use rustix::fs::{
    fstat, mkdirat, openat, renameat_with, unlinkat, AtFlags, FileType, Mode, OFlags, RenameFlags,
    CWD,
};
use rustix::io::Errno;
use uuid::Uuid;

use super::GateReadPatchError;

pub(super) fn write(repo_root: &Path, path: &Path, text: &str) -> Result<(), GateReadPatchError> {
    let (dir, name) = ensure_patch_dir(repo_root, path)?;
    let result = publish(&dir, name, text, |file| file.write_all(text.as_bytes()));
    result.map_err(|source| GateReadPatchError::WriteFile {
        path: path.to_path_buf(),
        source,
    })
}

fn ensure_patch_dir<'a>(
    repo_root: &Path,
    path: &'a Path,
) -> Result<(OwnedFd, &'a OsStr), GateReadPatchError> {
    let parent = path.parent().expect("patch_summary_path always has parent");
    let file_name = path
        .file_name()
        .expect("patch_summary_path always has file name");
    let run_local = parent
        .parent()
        .expect("patch_summary_path always has run_local");
    // Host-owned ancestors above the repository root (or above an external
    // `run_local`) may pass through a symlink (e.g. macOS `/tmp -> /private/tmp`).
    // Every component inside `repo_root` (including `.brokkr/state/gate-reads`
    // in Folder layout) and `run_local`/`gate-reads` itself is seat-writable and
    // must be walked with `O_NOFOLLOW` (#1091 ar8 T1).
    let (anchor, rel_tail) = match parent.strip_prefix(repo_root) {
        Ok(rel) if !rel.as_os_str().is_empty() => (repo_root, rel),
        _ => {
            let root = run_local.parent().expect("run_local has a parent");
            (
                root,
                parent
                    .strip_prefix(root)
                    .expect("parent is under run_local.parent"),
            )
        }
    };
    let mut cur = open_dir(
        CWD,
        Path::new(".").join(anchor).as_os_str(),
        anchor,
        OFlags::empty(),
    )?;
    let mut walked = anchor.to_path_buf();
    for component in rel_tail.components() {
        let name = component.as_os_str();
        walked.push(name);
        cur = ensure_child_dir(&cur, name, &walked)?;
    }
    Ok((cur, file_name))
}

fn ensure_child_dir(
    parent: &OwnedFd,
    name: &OsStr,
    display: &Path,
) -> Result<OwnedFd, GateReadPatchError> {
    match mkdirat(parent, name, Mode::RWXU) {
        Ok(()) | Err(Errno::EXIST) => open_dir(parent, name, display, OFlags::NOFOLLOW),
        Err(err) => Err(dir_error(display, err)),
    }
}

/// Open the directory `name` under `parent`; `nofollow` is
/// [`OFlags::NOFOLLOW`] where a link in its place must be refused.
fn open_dir(
    parent: impl AsFd,
    name: &OsStr,
    display: &Path,
    nofollow: OFlags,
) -> Result<OwnedFd, GateReadPatchError> {
    openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | nofollow | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|err| dir_error(display, err))
}

fn dir_error(path: &Path, source: Errno) -> GateReadPatchError {
    GateReadPatchError::CreateDir {
        path: path.to_path_buf(),
        source: source.into(),
    }
}

fn publish(
    dir: &OwnedFd,
    file_name: &OsStr,
    expected: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let temp = format!(".{}.tmp", Uuid::new_v4());
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = openat(dir, temp.as_str(), flags, Mode::RUSR | Mode::WUSR)?;
    let mut file = File::from(fd);
    if let Err(err) = write(&mut file).and_then(|()| file.sync_all()) {
        let _ = unlinkat(dir, temp.as_str(), AtFlags::empty());
        return Err(err);
    }
    match renameat_with(dir, temp.as_str(), dir, file_name, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(err) => {
            unlinkat(dir, temp.as_str(), AtFlags::empty())?;
            if err == Errno::EXIST {
                verify_existing_patch(dir, file_name, expected)
            } else {
                Err(err.into())
            }
        }
    }
}

fn verify_existing_patch(dir: &OwnedFd, file_name: &OsStr, expected: &str) -> io::Result<()> {
    let fd = openat(
        dir,
        file_name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let stat = fstat(&fd)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_nlink != 1 {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "refusing non-regular or hard-linked existing gate-read patch path",
        ));
    }
    let mut existing = Vec::new();
    File::from(fd)
        .take((expected.len() + 1) as u64)
        .read_to_end(&mut existing)?;
    if existing != expected.as_bytes() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "existing gate-read patch file does not match planned delta content",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
