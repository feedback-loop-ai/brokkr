//! Identity-checked cleanup of Muse's managed stage tree on normal refusal.
//!
//! Staging records the identity and an open descriptor of every managed nested
//! directory before it creates anything below it. Drop verifies each recorded
//! directory descriptor before clearing entries within it, and walks entries
//! relative to those descriptors so a real replacement directory at a managed
//! pathname is neither traversed nor removed.

use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;

use rustix::fs::{fstat, openat, statat, unlinkat, AtFlags, Dir, Mode, OFlags, Stat};

use super::same_identity;

#[derive(Debug, Default)]
pub(super) struct ManagedStage {
    dirs: Vec<ManagedDir>,
    files: Vec<ManagedFile>,
}

#[derive(Debug)]
struct ManagedDir {
    rel: Vec<OsString>,
    fd: OwnedFd,
    stat: Stat,
}

#[derive(Debug)]
struct ManagedFile {
    parent: Vec<OsString>,
    name: OsString,
    stat: Stat,
}

impl ManagedStage {
    pub(super) fn record_dir(
        &mut self,
        rel: &[&str],
        fd: BorrowedFd<'_>,
        stat: Stat,
    ) -> std::io::Result<()> {
        let held = fd.try_clone_to_owned()?;
        self.dirs.push(ManagedDir {
            rel: rel.iter().map(OsString::from).collect(),
            fd: held,
            stat,
        });
        Ok(())
    }

    pub(super) fn record_file(&mut self, parent: &[&str], name: &str, stat: Stat) {
        self.files.push(ManagedFile {
            parent: parent.iter().map(OsString::from).collect(),
            name: OsString::from(name),
            stat,
        });
    }
}

/// Clear every managed directory through its recorded descriptor, deepest
/// first, then the held stage root. Replacement directories at managed paths
/// are skipped; an owned directory moved aside is still cleared through its
/// held descriptor.
pub(super) fn clear_owned_tree(stage: &ManagedStage, stage_fd: BorrowedFd<'_>, stage_stat: &Stat) {
    let mut order: Vec<usize> = (0..stage.dirs.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(stage.dirs[index].rel.len()));
    for index in order {
        let dir = &stage.dirs[index];
        let _ = clear_verified_dir(dir, stage);
    }
    let _ = clear_verified_stage(stage_fd, stage_stat, stage);
}

fn clear_verified_dir(dir: &ManagedDir, stage: &ManagedStage) -> Option<()> {
    let actual = fstat(dir.fd.as_fd()).ok()?;
    same_identity(&actual, &dir.stat).ok()?;
    let _ = clear_managed_dir(dir.fd.as_fd(), &dir.rel, stage);
    Some(())
}

fn clear_verified_stage(
    stage_fd: BorrowedFd<'_>,
    stage_stat: &Stat,
    stage: &ManagedStage,
) -> Option<()> {
    let actual = fstat(stage_fd).ok()?;
    same_identity(&actual, stage_stat).ok()?;
    let _ = clear_managed_dir(stage_fd, &[], stage);
    Some(())
}

fn clear_managed_dir(
    parent_fd: BorrowedFd<'_>,
    parent_rel: &[OsString],
    stage: &ManagedStage,
) -> std::io::Result<()> {
    let expected_dirs: Vec<&ManagedDir> = stage
        .dirs
        .iter()
        .filter(|dir| direct_child(&dir.rel, parent_rel))
        .collect();
    let expected_files: Vec<&ManagedFile> = stage
        .files
        .iter()
        .filter(|file| file.parent == parent_rel)
        .collect();
    let mut dir = open_scan(parent_fd)?;
    for entry in &mut dir {
        let entry = entry?;
        let name = entry.file_name();
        if name == c"." || name == c".." {
            continue;
        }
        let osname = OsStr::from_bytes(name.to_bytes());
        let _ = clear_entry(
            parent_fd,
            name,
            osname,
            &expected_dirs,
            &expected_files,
            stage,
        );
    }
    Ok(())
}

fn clear_entry(
    parent_fd: BorrowedFd<'_>,
    name: &std::ffi::CStr,
    osname: &OsStr,
    expected_dirs: &[&ManagedDir],
    expected_files: &[&ManagedFile],
    stage: &ManagedStage,
) -> std::io::Result<()> {
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let named_dir = expected_dirs
        .iter()
        .any(|dir| child_name(&dir.rel) == osname);
    let named_file = expected_files.iter().any(|file| file.name == osname);
    if let Ok(child_fd) = openat(parent_fd, name, dir_flags, Mode::empty()) {
        let actual = fstat(child_fd.as_fd()).map_err(std::io::Error::from)?;
        if let Some(expected) = expected_dirs
            .iter()
            .find(|dir| same_identity(&actual, &dir.stat).is_ok())
        {
            let _ = clear_managed_dir(child_fd.as_fd(), &expected.rel, stage);
            let _ = unlinkat(parent_fd, name, AtFlags::REMOVEDIR);
        } else if !named_dir && !named_file {
            let _ = clear_dir_at(child_fd.as_fd());
            let _ = unlinkat(parent_fd, name, AtFlags::REMOVEDIR);
        }
        return Ok(());
    }
    if let Some(expected) = expected_files.iter().find(|file| file.name == osname) {
        if statat(parent_fd, name, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|actual| same_identity(&actual, &expected.stat).is_ok())
        {
            let _ = unlinkat(parent_fd, name, AtFlags::empty());
        }
    } else if !named_dir {
        let _ = unlinkat(parent_fd, name, AtFlags::empty());
    }
    Ok(())
}

fn direct_child(rel: &[OsString], parent: &[OsString]) -> bool {
    rel.len() == parent.len() + 1 && rel[..parent.len()] == *parent
}

fn child_name(rel: &[OsString]) -> &OsStr {
    rel.last().map(OsString::as_os_str).unwrap_or_default()
}

fn open_scan(dir_fd: BorrowedFd<'_>) -> std::io::Result<Dir> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let scan_fd = openat(dir_fd, ".", flags, Mode::empty())?;
    Ok(Dir::read_from(scan_fd)?)
}

fn clear_dir_at(dir_fd: BorrowedFd<'_>) -> std::io::Result<()> {
    let mut dir = open_scan(dir_fd)?;
    for entry in &mut dir {
        let entry = entry?;
        let name = entry.file_name();
        if name == c"." || name == c".." {
            continue;
        }
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        if let Ok(child_fd) = openat(dir_fd, name, flags, Mode::empty()) {
            clear_dir_at(child_fd.as_fd())?;
            let _ = unlinkat(dir_fd, name, AtFlags::REMOVEDIR);
        } else {
            let _ = unlinkat(dir_fd, name, AtFlags::empty());
        }
    }
    Ok(())
}
