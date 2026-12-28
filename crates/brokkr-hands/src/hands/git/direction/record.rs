//! Shared observation records and their compare keys (design DD3, DD6).

use std::fs::Metadata;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::super::route::{self, Step};
use super::super::GitPinError;
use super::budget::{BudgetOwner, Budgets, DIRECTION_FILE_BYTE_LIMIT};
use super::data::FileKind;

/// What stopped the arm at a configuration location it could not read
/// (clarify Q69, Q107). The close holds the entry to the same kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::hands) enum Barred {
    /// A directory without search permission.
    Directory,
    /// A regular file that may not be opened.
    File,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands) enum Record {
    Present,
    Identified { device: u64, inode: u64 },
    Regular { digest: [u8; 32], executable: bool },
    Symlink { link: Vec<u8> },
    Special { format: libc::mode_t, rdev: u64 },
    Absent,
    Unreadable(Barred),
}

impl Record {
    /// A route step by its identity: a directory's device and inode, a
    /// symlink's link bytes.
    pub(super) fn of_step(step: &Step) -> Self {
        match step {
            Step::Dir { device, inode, .. } => Self::Identified {
                device: *device,
                inode: *inode,
            },
            Step::Link { target, .. } => Self::Symlink {
                link: target.as_encoded_bytes().to_vec(),
            },
        }
    }

    /// Observe the entry `meta` describes by the identity of its kind, with
    /// the bytes a regular file is charged for. The close's scan takes a
    /// file's length from `meta` and opens nothing.
    pub(super) fn observed(
        path: &Path,
        meta: &Metadata,
        scan: bool,
    ) -> Result<(Self, Option<u64>), GitPinError> {
        Ok(match file_kind(meta) {
            FileKind::Dir => (
                Self::Identified {
                    device: meta.dev(),
                    inode: meta.ino(),
                },
                None,
            ),
            FileKind::Symlink => {
                let link =
                    std::fs::read_link(path).map_err(|error| route::entry_io(path, error))?;
                let link = link.into_os_string().into_encoded_bytes();
                (Self::Symlink { link }, None)
            }
            FileKind::File if scan => (
                Self::Regular {
                    digest: [0; 32],
                    executable: meta.mode() & 0o111 != 0,
                },
                Some(meta.len()),
            ),
            FileKind::File => {
                let (digest, executable, bytes) = hash_regular(path)?;
                (Self::Regular { digest, executable }, Some(bytes))
            }
            FileKind::Special(format) => (
                Self::Special {
                    format,
                    rdev: meta.rdev(),
                },
                None,
            ),
        })
    }

    /// Keep the stronger observation when two uses name one canonical entry.
    pub(super) fn merge(self, other: Self) -> Self {
        if self == other {
            return self;
        }
        let rank = |record: &Self| match record {
            Self::Unreadable(_) => 7,
            Self::Regular { .. } => 6,
            Self::Symlink { .. } => 5,
            Self::Identified { .. } => 4,
            Self::Special { .. } => 3,
            Self::Present => 2,
            Self::Absent => 1,
        };
        if rank(&self) >= rank(&other) {
            self
        } else {
            other
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::hands) enum RecordClass {
    Entry,
    Component,
    Resolution,
    Content,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct OrderKey {
    pub(super) phase: u8,
    pub(super) repository: usize,
    pub(super) class: RecordClass,
    pub(super) path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::hands) struct ArmedEntry {
    pub(super) record: Record,
    pub(super) bytes: usize,
    pub(super) owners: Vec<BudgetOwner>,
    pub(super) order: OrderKey,
}

impl ArmedEntry {
    pub(in crate::hands) fn is_symlink(&self) -> bool {
        matches!(self.record, Record::Symlink { .. })
    }

    #[cfg(test)]
    pub(in crate::hands) fn observed(&self) -> &Record {
        &self.record
    }

    #[cfg(test)]
    pub(in crate::hands) fn owners(&self) -> &[BudgetOwner] {
        &self.owners
    }

    #[cfg(test)]
    pub(in crate::hands) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(super) fn new(
        record: Record,
        bytes: usize,
        owner: BudgetOwner,
        phase: u8,
        repository: usize,
        class: RecordClass,
        path: PathBuf,
    ) -> Self {
        Self {
            record,
            bytes,
            owners: vec![owner],
            order: OrderKey {
                phase,
                repository,
                class,
                path,
            },
        }
    }

    pub(super) fn add_owner(&mut self, owner: BudgetOwner) {
        if !self.owners.contains(&owner) {
            self.owners.push(owner);
        }
    }
}

pub(super) fn file_kind(meta: &Metadata) -> FileKind {
    let ty = meta.file_type();
    if ty.is_dir() {
        FileKind::Dir
    } else if ty.is_file() {
        FileKind::File
    } else if ty.is_symlink() {
        FileKind::Symlink
    } else {
        FileKind::Special(meta.mode() as libc::mode_t & libc::S_IFMT)
    }
}

fn open_regular_meta(path: &Path) -> std::io::Result<(std::fs::File, Metadata)> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let meta = file.metadata()?;
    Ok((file, meta))
}

fn hash_reader(
    path: &Path,
    expected_len: u64,
    executable: bool,
    reader: &mut dyn Read,
) -> Result<([u8; 32], bool, u64), GitPinError> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut total = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| route::entry_io(path, error))?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > DIRECTION_FILE_BYTE_LIMIT {
            return Err(GitPinError::DirectionEntryTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_FILE_BYTE_LIMIT as usize,
            });
        }
        hasher.update(&buffer[..read]);
    }
    if total != expected_len {
        return Err(route::entry_io(
            path,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "direction file changed size",
            ),
        ));
    }
    Ok((hasher.finalize().into(), executable, total))
}

pub(super) fn hash_regular(path: &Path) -> Result<([u8; 32], bool, u64), GitPinError> {
    let (mut file, meta) = open_regular_meta(path).map_err(|error| route::entry_io(path, error))?;
    if !meta.file_type().is_file() {
        return Err(route::entry_io(
            path,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "direction entry ceased to be a regular file",
            ),
        ));
    }
    Budgets::check_file_size(path, meta.len())?;
    hash_reader(path, meta.len(), meta.mode() & 0o111 != 0, &mut file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::os::unix::fs::symlink;

    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read boom"))
        }
    }

    #[test]
    fn slice_b_record_merge_observed_and_hash_edges() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();

        // Record::merge covers all rank arms.
        let reg = Record::Regular {
            digest: [1; 32],
            executable: false,
        };
        let sym = Record::Symlink {
            link: b"target".to_vec(),
        };
        let id = Record::Identified {
            device: 1,
            inode: 2,
        };
        let spec = Record::Special {
            format: libc::S_IFIFO,
            rdev: 0,
        };
        assert_eq!(reg.clone().merge(sym.clone()), reg);
        assert_eq!(sym.clone().merge(reg.clone()), reg);
        assert_eq!(id.clone().merge(spec.clone()), id);
        assert_eq!(spec.clone().merge(Record::Absent), spec);
        assert_eq!(Record::Absent.merge(Record::Present), Record::Present);

        // Record::observed read_link error when metadata is a symlink but path is not.
        let target = root.join("target");
        std::fs::write(&target, "hi").unwrap();
        let link = root.join("link");
        symlink(&target, &link).unwrap();
        let link_meta = std::fs::symlink_metadata(&link).unwrap();
        assert!(Record::observed(&target, &link_meta, false).is_err());

        // hash_regular on a directory hits !meta.file_type().is_file().
        assert!(matches!(
            hash_regular(&root),
            Err(GitPinError::Io {
                kind: io::ErrorKind::InvalidData,
                ..
            })
        ));

        // hash_reader error, > byte limit, and size mismatch.
        assert!(hash_reader(&target, 0, false, &mut FailingReader).is_err());
        let oversized = vec![0u8; DIRECTION_FILE_BYTE_LIMIT as usize + 1];
        assert!(matches!(
            hash_reader(&target, 0, false, &mut oversized.as_slice()),
            Err(GitPinError::DirectionEntryTooLarge { .. })
        ));
        assert!(matches!(
            hash_reader(&target, 10, false, &mut b"short".as_slice()),
            Err(GitPinError::Io {
                kind: io::ErrorKind::InvalidData,
                ..
            })
        ));
    }
}
