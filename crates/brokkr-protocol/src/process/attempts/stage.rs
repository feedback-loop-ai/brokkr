//! The engine's private parent of a Vibe launch (decision 0177).

use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::OnceLock;

use rustix::fs::{
    chmodat, fchmod, fstat, openat, statat, unlinkat, AtFlags, Dir, FileType, Mode, OFlags, Stat,
    CWD,
};

use super::Unsettled;

pub(super) struct Stage {
    path: String,
    root: OwnedFd,
    removed: OnceLock<Result<(), Unsettled>>,
}

fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

impl Stage {
    pub(super) fn create() -> io::Result<Self> {
        Self::create_with(|path| openat(CWD, path, dir_flags(), Mode::empty()))
    }

    pub(super) fn create_with(
        open: impl FnOnce(&str) -> rustix::io::Result<OwnedFd>,
    ) -> io::Result<Self> {
        let path = Path::new("/tmp")
            .canonicalize()?
            .join(format!("brokkr-vibe-{}", uuid::Uuid::new_v4().simple()))
            .to_str()
            .ok_or(io::ErrorKind::InvalidData)?
            .to_owned();
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        let root = open(&path).inspect_err(|_| {
            // Nothing has been published. Only remove the empty parent we made.
            let _ = fs::remove_dir(&path);
        })?;
        Ok(Self {
            path,
            root,
            removed: OnceLock::new(),
        })
    }

    pub(super) fn path(&self) -> &str {
        &self.path
    }

    pub(super) fn remove(&self) -> Result<(), Unsettled> {
        self.remove_with(|| {})
    }

    pub(super) fn remove_with(&self, verified: impl FnOnce()) -> Result<(), Unsettled> {
        self.removed
            .get_or_init(|| {
                self.remove_tree(verified)
                    .map_err(|error| Unsettled::Stage(error.kind()))
            })
            .clone()
    }

    fn remove_tree(&self, verified: impl FnOnce()) -> io::Result<()> {
        let held = fstat(&self.root)?;
        let check_root =
            || same_directory(&held, &statat(CWD, &self.path, AtFlags::SYMLINK_NOFOLLOW)?);
        check_root()?;
        verified();
        fchmod(&self.root, Mode::RWXU)?;
        empty_directory(self.root.try_clone()?)?;
        check_root()?;
        fs::remove_dir(&self.path)
    }
}

fn same_directory(held: &Stat, named: &Stat) -> io::Result<()> {
    if (held.st_dev, held.st_ino) != (named.st_dev, named.st_ino) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

/// A child may have no read bit. Restore owner access before opening it
/// for traversal, without following a link or changing a regular file.
fn open_child(dir: &OwnedFd, name: &CStr, expected: &Stat) -> io::Result<OwnedFd> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;

        // O_PATH pins the directory without read access. Reopen that same
        // directory through "." after chmod, even if its name has changed.
        let pinned = openat(dir, name, dir_flags() | OFlags::PATH, Mode::empty())?;
        same_directory(expected, &fstat(&pinned)?)?;
        let path = format!("/proc/self/fd/{}", pinned.as_raw_fd());
        chmodat(CWD, path, Mode::RWXU, AtFlags::empty())?;
        Ok(openat(&pinned, ".", dir_flags(), Mode::empty())?)
    }
    #[cfg(not(target_os = "linux"))]
    {
        chmodat(dir, name, Mode::RWXU, AtFlags::SYMLINK_NOFOLLOW)?;
        let child = openat(dir, name, dir_flags(), Mode::empty())?;
        same_directory(expected, &fstat(&child)?)?;
        Ok(child)
    }
}

/// Close the directory stream before changing any entries or descending.
fn names(dir: &OwnedFd) -> io::Result<Vec<CString>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if !matches!(name.to_bytes(), b"." | b"..") {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

fn ascend_and_remove(dir: &OwnedFd, expected: &Stat, name: &CStr) -> io::Result<OwnedFd> {
    let parent = openat(dir, "..", dir_flags(), Mode::empty())?;
    same_directory(expected, &fstat(&parent)?)?;
    let named = statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    same_directory(&fstat(dir)?, &named)?;
    unlinkat(&parent, name, AtFlags::REMOVEDIR)?;
    Ok(parent)
}

/// Keep names and identities on the stack, never ancestor descriptors.
/// On ascent a rename could redirect "..", so verify both ends of the
/// edge before removing the empty child or resuming work in the parent.
fn empty_directory(mut dir: OwnedFd) -> io::Result<()> {
    let mut parents = Vec::new();
    let mut pending = names(&dir)?;
    loop {
        if let Some(name) = pending.pop() {
            let stat = statat(&dir, &name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
                let child = open_child(&dir, &name, &stat)?;
                parents.push((fstat(&dir)?, name, pending));
                dir = child;
                pending = names(&dir)?;
            } else {
                unlinkat(&dir, &name, AtFlags::empty())?;
            }
        } else if let Some((expected, name, rest)) = parents.pop() {
            dir = ascend_and_remove(&dir, &expected, &name)?;
            pending = rest;
        } else {
            return Ok(());
        }
    }
}
