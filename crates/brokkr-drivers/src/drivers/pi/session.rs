//! Pi's flat store and the identity kept before any rejoin is offered.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use brokkr_core::seat::{is_clean_transcript_path, is_pi_session_id, pi_session_file_id};
use rustix::fs::{flock, open, openat, FlockOperation, Mode, OFlags};
use serde::{Deserialize, Serialize};

const STORE_PREFIX: &str = "pi-session-";
pub(super) const IDENTITY_FILE: &str = ".brokkr-identity";
const HEADER_LIMIT: u64 = 65_536;

#[derive(Debug, thiserror::Error)]
pub(crate) enum StoreError {
    #[error("could not access pi's engine-owned session store: {}", .0.kind())]
    Io(#[from] io::Error),
    #[error("pi's session file is missing")]
    Missing,
    #[error("pi wrote more than one file for the assigned session id")]
    Ambiguous,
    #[error("pi's offered session has no address under this run's engine-owned store")]
    Address,
    #[error("pi's session file did not have a complete version 3 header")]
    Header,
    #[error("pi's session is already in use or its store cannot be locked: {0}")]
    Locked(rustix::io::Errno),
    #[error(transparent)]
    Identity(#[from] IdentityMismatch),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum IdentityMismatch {
    #[error("pi's session id differed")]
    Id,
    #[error("pi's session creation timestamp differed")]
    Timestamp,
    #[error("pi's session working directory differed")]
    Cwd,
    #[error("pi's session version was not 3")]
    Version,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Header {
    pub(super) id: String,
    timestamp: String,
    pub(super) cwd: String,
    version: u32,
}

impl Header {
    pub(super) fn check(&self, id: &str, kept: Option<&Self>) -> Result<(), IdentityMismatch> {
        if self.version != 3 {
            return Err(IdentityMismatch::Version);
        }
        if self.id != id {
            return Err(IdentityMismatch::Id);
        }
        if let Some(kept) = kept {
            if self.timestamp != kept.timestamp {
                return Err(IdentityMismatch::Timestamp);
            }
            if self.cwd != kept.cwd {
                return Err(IdentityMismatch::Cwd);
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FileHeader {
    Session(Header),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target<'a> {
    provider_id: &'a str,
    persistence_locator: &'a str,
    persistence_home: &'a str,
}

pub(super) enum Start {
    Cold { id: String, home: PathBuf },
    Rejoin(Session),
}

impl Start {
    pub(super) fn cold(root: &Path, id: String) -> Result<Self, StoreError> {
        Ok(Self::Cold {
            id,
            home: tempfile::Builder::new()
                .prefix(STORE_PREFIX)
                .tempdir_in(root)?
                .keep(),
        })
    }

    pub(super) fn rejoin(root: &Path, id: &str, target: Target<'_>) -> Result<Self, StoreError> {
        let home = Path::new(target.persistence_home);
        if target.provider_id != id
            || !is_pi_session_id(id)
            || pi_session_file_id(target.persistence_locator) != Some(id)
            || home.parent() != Some(root)
            || !home
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(STORE_PREFIX))
        {
            return Err(StoreError::Address);
        }
        let dir = open_dir(home)?;
        lock(&dir)?;
        let kept: Header = read_row(open_child(&dir, IDENTITY_FILE)?)?;
        kept.check(id, None)?;
        let path = home.join(target.persistence_locator);
        let FileHeader::Session(header) = read_row(open_child(&dir, target.persistence_locator)?)?;
        header.check(id, Some(&kept))?;
        Ok(Self::Rejoin(Session {
            header: kept,
            path,
            dir,
        }))
    }

    pub(super) fn home(&self) -> &Path {
        match self {
            Self::Cold { home, .. } => home,
            Self::Rejoin(session) => session.path.parent().expect("session file under its store"),
        }
    }

    pub(super) fn check(&self, observed: &Header) -> Result<(), IdentityMismatch> {
        match self {
            Self::Cold { id, .. } => observed.check(id, None),
            Self::Rejoin(session) => observed.check(&session.header.id, Some(&session.header)),
        }
    }

    pub(super) fn rejoining(&self) -> Option<&str> {
        match self {
            Self::Cold { .. } => None,
            Self::Rejoin(session) => Some(&session.header.id),
        }
    }
}

pub(super) struct Session {
    pub(super) header: Header,
    pub(super) path: PathBuf,
    dir: File,
}

impl Session {
    pub(super) fn locate(home: &Path, observed: &Header) -> Result<Self, StoreError> {
        let dir = open_dir(home)?;
        let name = locate_name(home, &observed.id)?;
        let FileHeader::Session(header) = read_row(open_child(&dir, &name)?)?;
        header.check(&observed.id, Some(observed))?;
        Ok(Self {
            header,
            path: home.join(name),
            dir,
        })
    }

    pub(super) fn verify_unique(&self) -> Result<(), StoreError> {
        let home = self.path.parent().expect("session file under its store");
        let name = locate_name(home, &self.header.id)?;
        if self.path.file_name() != Some(std::ffi::OsStr::new(&name)) {
            return Err(StoreError::Address);
        }
        let FileHeader::Session(header) = read_row(open_child(&self.dir, &name)?)?;
        Ok(header.check(&self.header.id, Some(&self.header))?)
    }

    pub(super) fn keep_identity(&self) -> Result<(), StoreError> {
        lock(&self.dir)?;
        let file = openat(
            &self.dir,
            IDENTITY_FILE,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(io::Error::from)?;
        use std::io::Write;
        let mut file = File::from(file);
        serde_json::to_writer(&mut file, &self.header).map_err(io::Error::from)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }
}

fn lock(dir: &File) -> Result<(), StoreError> {
    flock(dir, FlockOperation::NonBlockingLockExclusive).map_err(StoreError::Locked)
}

fn open_dir(home: &Path) -> Result<File, StoreError> {
    let dir = open(
        home,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    Ok(File::from(dir))
}

fn locate_name(home: &Path, id: &str) -> Result<String, StoreError> {
    let suffix = format!("_{id}.jsonl");
    let mut found = None;
    for entry in home.read_dir()? {
        let name = entry?.file_name();
        if name.as_encoded_bytes().ends_with(suffix.as_bytes()) && found.replace(name).is_some() {
            return Err(StoreError::Ambiguous);
        }
    }
    let name = found.ok_or(StoreError::Missing)?;
    let name = name.into_string().map_err(|_| StoreError::Address)?;
    if pi_session_file_id(&name) != Some(id) {
        return Err(StoreError::Address);
    }
    Ok(name)
}

fn open_child(dir: &File, name: &str) -> Result<File, StoreError> {
    let fd = openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let file = File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(StoreError::Address);
    }
    Ok(file)
}

fn read_row<T: serde::de::DeserializeOwned>(file: File) -> Result<T, StoreError> {
    let mut row = Vec::new();
    BufReader::new(file)
        .take(HEADER_LIMIT)
        .read_until(b'\n', &mut row)?;
    if !row.ends_with(b"\n") {
        return Err(StoreError::Header);
    }
    serde_json::from_slice(&row).map_err(|_| StoreError::Header)
}

pub(super) fn root(path: &Path) -> Result<PathBuf, StoreError> {
    let parent = path.parent().ok_or(StoreError::Address)?;
    let name = path.file_name().ok_or(StoreError::Address)?;
    fs::create_dir_all(parent)?;
    if !parent.symlink_metadata()?.is_dir() {
        return Err(StoreError::Address);
    }
    let root = parent.canonicalize()?.join(name);
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    if !root.symlink_metadata()?.is_dir() || !root.to_str().is_some_and(is_clean_transcript_path) {
        return Err(StoreError::Address);
    }
    Ok(root)
}
