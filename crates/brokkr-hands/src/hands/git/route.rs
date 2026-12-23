//! Spelled routes and physical locations are distinct. A gitfile is
//! interpreted where Git opens it, even when the file itself is a link.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{self, FileType, Metadata};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::direction::DIRECTION_FILE_BYTE_LIMIT;
use super::GitPinError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands) struct SpelledPath(OsString);

impl SpelledPath {
    pub(in crate::hands) fn observed(path: &Path) -> Self {
        Self(path.as_os_str().to_owned())
    }

    pub(in crate::hands) fn path(&self) -> &Path {
        Path::new(&self.0)
    }
}

/// Git resolves each value from the file's spelling before any link
/// at that name. Absolute values replace the base in Path::join.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::hands) enum NextStepFile {
    Gitfile,
    Commondir,
    AdminGitdir,
    Include,
    Alternates,
    Worktree,
}

impl NextStepFile {
    pub(in crate::hands) fn base(self, read_by: &SpelledPath) -> &Path {
        let path = read_by.path();
        match self {
            Self::Gitfile
            | Self::Commondir
            | Self::AdminGitdir
            | Self::Include
            | Self::Worktree => path.parent().unwrap_or(path),
            Self::Alternates => path.parent().and_then(Path::parent).unwrap_or(path),
        }
    }

    pub(in crate::hands) fn target(self, read_by: &Path, value: &[u8]) -> PathBuf {
        self.base(&SpelledPath::observed(read_by))
            .join(OsStr::from_bytes(value))
    }
}

pub(super) fn gitfile_target(entry: &Path, bytes: &[u8]) -> Option<PathBuf> {
    parse_gitfile_target(
        NextStepFile::Gitfile.base(&SpelledPath::observed(entry)),
        bytes,
    )
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CanonicalPath(PathBuf);

impl CanonicalPath {
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    fn failure(self, error: io::Error) -> GitPinError {
        GitPinError::Io {
            path: self,
            kind: error.kind(),
            errno: error.raw_os_error(),
            detail: error.to_string(),
        }
    }

    pub fn into_path(self) -> PathBuf {
        self.0
    }

    /// Locate an entry itself, stopping before a final symlink. A missing
    /// suffix has only one observable location, the first absent name.
    pub fn of(path: &Path) -> Result<Self, GitPinError> {
        let route = Walker::walk(&SpelledPath::observed(path), Leaf::Entry)?;
        Ok(route.resolution.path().clone())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands) enum Step {
    Dir {
        path: CanonicalPath,
        device: u64,
        inode: u64,
    },
    Link {
        path: CanonicalPath,
        target: OsString,
    },
}

impl Step {
    pub(in crate::hands) fn path(&self) -> &CanonicalPath {
        match self {
            Self::Dir { path, .. } | Self::Link { path, .. } => path,
        }
    }
}

/// A missing or unreadable step is always terminal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands) enum Resolution {
    Reached { path: CanonicalPath, kind: FileType },
    Missing(CanonicalPath),
    Unreadable(CanonicalPath),
}

impl Resolution {
    /// Where the route ends, reached or not.
    pub(in crate::hands) fn path(&self) -> &CanonicalPath {
        match self {
            Self::Reached { path, .. } | Self::Missing(path) | Self::Unreadable(path) => path,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands) struct Route {
    pub(in crate::hands) spelled: SpelledPath,
    pub(in crate::hands) steps: Vec<Step>,
    pub(in crate::hands) resolution: Resolution,
}

pub(in crate::hands) fn resolve(spelled: &SpelledPath) -> Result<Route, GitPinError> {
    Walker::walk(spelled, Leaf::Follow)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Leaf {
    Entry,
    Follow,
}

struct Walker {
    dir: PathBuf,
    pending: VecDeque<OsString>,
    steps: Vec<Step>,
    hops: usize,
}

impl Walker {
    fn walk(spelled: &SpelledPath, leaf: Leaf) -> Result<Route, GitPinError> {
        let mut walker = Self {
            dir: PathBuf::from("/"),
            pending: VecDeque::new(),
            steps: Vec::new(),
            hops: 0,
        };
        let path = spelled.path();
        walker.prepend(path);
        if path.is_relative() {
            let cwd = std::env::current_dir()
                .map_err(|error| CanonicalPath(PathBuf::from("/")).failure(error))?;
            walker.prepend(&cwd);
        }
        let resolution = walker.finish(leaf)?;
        Ok(Route {
            spelled: spelled.clone(),
            steps: walker.steps,
            resolution,
        })
    }

    // Keep an explicit trailing directory requirement. Path::components
    // would discard the final dot in a spelling such as file/.
    fn prepend(&mut self, path: &Path) {
        let bytes = path.as_os_str().as_bytes();
        if bytes.ends_with(b"/") && bytes.len() > 1 {
            self.pending.push_front(".".into());
        }
        for part in bytes.rsplit(|&b| b == b'/').filter(|part| !part.is_empty()) {
            self.pending.push_front(OsStr::from_bytes(part).to_owned());
        }
        if path.is_absolute() {
            self.pending.push_front("/".into());
        }
    }

    fn follow(&mut self, path: PathBuf) -> Result<(), GitPinError> {
        if self.hops == 40 {
            return Err(
                CanonicalPath(path.clone()).failure(io::Error::from_raw_os_error(libc::ELOOP))
            );
        }
        let target =
            fs::read_link(&path).map_err(|error| CanonicalPath(path.clone()).failure(error))?;
        self.hops += 1;
        self.prepend(&target);
        self.steps.push(Step::Link {
            path: CanonicalPath(path),
            target: target.into_os_string(),
        });
        Ok(())
    }

    fn enter(&mut self, part: &OsStr, meta: &Metadata) {
        match part.as_bytes() {
            b".." => {
                self.dir.pop();
            }
            b"." => {}
            _ => self.dir.push(part),
        }
        self.steps.push(Step::Dir {
            path: CanonicalPath(self.dir.clone()),
            device: meta.dev(),
            inode: meta.ino(),
        });
    }

    fn finish(&mut self, leaf: Leaf) -> Result<Resolution, GitPinError> {
        loop {
            let part = self.pending.pop_front().expect("absolute route has a root");
            let mut path = self.dir.join(&part);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Ok(Resolution::Missing(CanonicalPath(path)));
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    return Ok(Resolution::Unreadable(CanonicalPath(self.dir.clone())));
                }
                Err(e) => return Err(CanonicalPath(path.clone()).failure(e)),
            };
            let last = self.pending.is_empty();
            if meta.is_symlink() && (!last || leaf == Leaf::Follow) {
                self.follow(path)?;
                continue;
            }
            if meta.is_dir() {
                self.enter(&part, &meta);
                path = self.dir.clone();
            } else if !last {
                return Err(CanonicalPath(path.clone())
                    .failure(io::Error::from_raw_os_error(libc::ENOTDIR)));
            }
            if last {
                return Ok(Resolution::Reached {
                    path: CanonicalPath(path),
                    kind: meta.file_type(),
                });
            }
        }
    }
}

pub(in crate::hands) fn entry_io(path: &Path, error: io::Error) -> GitPinError {
    match CanonicalPath::of(path) {
        Ok(location) => location.failure(error),
        Err(failure) => failure,
    }
}

/// Where the entry at `path` itself lies, a final symlink left unfollowed,
/// or `path` as spelled where that cannot be told.
pub(super) fn canonical_entry(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

/// Where `path` leads, a final symlink followed, or `path` as spelled where
/// it leads nowhere.
pub(super) fn canonical_target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A non-configuration reader cannot accept an unreadable route.
pub(in crate::hands) fn destination(
    path: &Path,
) -> Result<Option<(PathBuf, FileType)>, GitPinError> {
    reached(resolve(&SpelledPath::observed(path))?)
}

fn reached(route: Route) -> Result<Option<(PathBuf, FileType)>, GitPinError> {
    match route.resolution {
        Resolution::Reached { path, kind } => Ok(Some((path.0, kind))),
        Resolution::Missing(_) => Ok(None),
        Resolution::Unreadable(path) => Err(entry_io(
            &path.0,
            io::Error::from_raw_os_error(libc::EACCES),
        )),
    }
}

pub(super) fn read_small_line(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    let Some(bytes) = read_small_file(path)? else {
        return Ok(None);
    };
    let line = bytes.trim_ascii();
    Ok((!line.is_empty()).then(|| line.to_vec()))
}

/// Read only a resolved regular file. Check both the opened length and
/// the actual read, including a one-byte lookahead for a growing file.
pub(super) fn read_small_file(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    let Some((path, _)) = reached(Walker::walk(&SpelledPath::observed(path), Leaf::Entry)?)? else {
        return Ok(None);
    };
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(entry_io(&path, error)),
    };
    let meta = file.metadata().map_err(|error| entry_io(&path, error))?;
    if !meta.is_file() || meta.len() > DIRECTION_FILE_BYTE_LIMIT {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(DIRECTION_FILE_BYTE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| entry_io(&path, error))?;
    Ok((bytes.len() as u64 <= DIRECTION_FILE_BYTE_LIMIT).then_some(bytes))
}

fn irregular(path: &Path) -> GitPinError {
    entry_io(
        path,
        io::Error::new(
            io::ErrorKind::InvalidData,
            "direction file is not a regular file",
        ),
    )
}

/// Refuse a file Git opens at `path`, a final symlink followed, where what
/// stands there is not regular, without opening it.
pub(super) fn refuse_irregular(path: &Path) -> Result<(), GitPinError> {
    match fs::metadata(path) {
        Ok(meta) if !meta.is_file() => Err(irregular(path)),
        _ => Ok(()),
    }
}

/// Read a regular file without blocking, following a final symlink as Git
/// does, with the direction file cap enforced before reading its bytes.
/// A FIFO or other non-regular file refuses immediately.
pub(in crate::hands) fn read_regular_bounded(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(entry_io(path, error)),
    };
    let meta = file.metadata().map_err(|error| entry_io(path, error))?;
    if !meta.file_type().is_file() {
        return Err(irregular(path));
    }
    if meta.len() > DIRECTION_FILE_BYTE_LIMIT {
        return Err(GitPinError::DirectionEntryTooLarge {
            path: path.to_path_buf(),
            limit: DIRECTION_FILE_BYTE_LIMIT as usize,
        });
    }
    let mut bytes = Vec::new();
    file.take(DIRECTION_FILE_BYTE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| entry_io(path, error))?;
    if bytes.len() as u64 > DIRECTION_FILE_BYTE_LIMIT {
        return Err(GitPinError::DirectionEntryTooLarge {
            path: path.to_path_buf(),
            limit: DIRECTION_FILE_BYTE_LIMIT as usize,
        });
    }
    Ok(Some(bytes))
}

pub(in crate::hands) fn strip_line_ending(mut bytes: &[u8]) -> &[u8] {
    while let Some(&b'\n' | &b'\r') = bytes.last() {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

/// Parse a `.git` gitfile's `gitdir: <path>` target bytes relative to `base`,
/// stripping trailing CR/LF bytes without touching the filesystem (decision
/// 0071 ruling 5). Callers apply their own filesystem checks (existence,
/// `is_dir`, or canonicalization).
pub fn parse_gitfile_target(base: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let target = strip_line_ending(bytes).strip_prefix(b"gitdir: ")?;
    if target.is_empty() {
        return None;
    }
    Some(base.join(OsStr::from_bytes(target)))
}

#[cfg(test)]
#[path = "tests/route.rs"]
mod tests;
