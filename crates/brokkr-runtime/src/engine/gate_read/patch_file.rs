//! Publish and recover immutable gate patch files relative to held directories.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::fs::{
    fstat, mkdirat, openat, renameat_with, stat, unlinkat, AtFlags, FileType, Mode, OFlags,
    RenameFlags, Stat, CWD,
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
    let (mut cur, mut walked, rel_tail) = open_anchor(repo_root, parent)?;
    for component in rel_tail.components() {
        let name = component.as_os_str();
        walked.push(name);
        cur = ensure_child_dir(&cur, name, &walked)?;
    }
    Ok((cur, file_name))
}

/// Open the directory the walk to `parent` starts from, with the path it is
/// displayed as and the components still to walk below it.
///
/// Host-owned ancestors above the repository root (or above an external
/// `run_local`) may pass through a symlink (e.g. macOS `/tmp -> /private/tmp`),
/// so the anchor itself is opened following links. Every component inside
/// `repo_root` (including `.brokkr/state/gate-reads` in Folder layout) and
/// `run_local`/`gate-reads` itself is seat-writable and is walked with
/// `O_NOFOLLOW` (#1088, decision 0145 ruling 3 and its amendment of 0109
/// ruling 8). Whether `parent` lies inside the repository is decided by
/// directory identity, never by spelling: the operator's `--repo` text and the
/// canonical state root may name the same directory differently (`sub/..`,
/// `/tmp` against `/private/tmp`). Only `run_local`'s parent and its ancestors
/// are identified, so `run_local` itself is never resolved through a link.
fn open_anchor<'p>(
    repo_root: &Path,
    parent: &'p Path,
) -> Result<(OwnedFd, PathBuf, &'p Path), GateReadPatchError> {
    let repo = open_dir(
        CWD,
        from_cwd(repo_root).as_os_str(),
        repo_root,
        OFlags::empty(),
    )?;
    let repo_id = in_dir(repo_root, fstat(&repo))?;
    let run_local = parent
        .parent()
        .expect("patch_summary_path always has run_local");
    let root = run_local.parent().expect("run_local has a parent");
    if let Some(spelling) = repo_spelling_in(root, &repo_id) {
        let tail = parent
            .strip_prefix(spelling)
            .expect("an ancestor prefixes parent");
        return Ok((repo, spelling.to_path_buf(), tail));
    }
    let anchor = open_dir(CWD, from_cwd(root).as_os_str(), root, OFlags::empty())?;
    let tail = parent
        .strip_prefix(root)
        .expect("parent is under run_local.parent");
    Ok((anchor, root.to_path_buf(), tail))
}

/// The shortest of `root` and its ancestors naming the directory `repo`
/// identifies. Shortest first, so the match is found among host-owned
/// ancestors before any seat-writable component below the repository is
/// resolved; `run_local` lies below `root` and is never resolved here.
fn repo_spelling_in<'p>(root: &'p Path, repo: &Stat) -> Option<&'p Path> {
    let mut ancestors: Vec<&Path> = root.ancestors().collect();
    ancestors.reverse();
    ancestors.into_iter().find(|ancestor| {
        stat(from_cwd(ancestor))
            .is_ok_and(|found| (found.st_dev, found.st_ino) == (repo.st_dev, repo.st_ino))
    })
}

/// `path` as opened from the working directory: an absolute path as itself,
/// a relative one (the empty path included) under `.`.
fn from_cwd(path: &Path) -> PathBuf {
    Path::new(".").join(path)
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
    in_dir(
        display,
        openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | nofollow | OFlags::CLOEXEC,
            Mode::empty(),
        ),
    )
}

/// A directory call's result, its error carried as a [`GateReadPatchError::CreateDir`].
fn in_dir<T>(display: &Path, result: Result<T, Errno>) -> Result<T, GateReadPatchError> {
    result.map_err(|err| dir_error(display, err))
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
