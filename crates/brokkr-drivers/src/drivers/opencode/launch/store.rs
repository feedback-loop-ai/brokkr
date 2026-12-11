use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use brokkr_core::seat::{
    is_clean_transcript_path, is_opencode_session_id, OPENCODE_TRANSCRIPT_FILE,
    TRANSCRIPT_SOURCE_CAP,
};
use brokkr_hands::hands::{private_dir, unchanged, Anchor, Existing, Keyed};
use rustix::fs::{flock, openat, statat, AtFlags, FileType, FlockOperation, Mode, OFlags, CWD};
use serde::Deserialize;

use super::{LaunchContext, LaunchError};

const PREFIX: &str = "brokkr-opencode-store-";
const DATABASE: &str = "sessions.db";

/// The retained database and adjacent export share one engine-owned directory.
/// Holding its directory lock spans the pre-turn export, run and publication.
pub(crate) struct Store {
    pub(crate) home: PathBuf,
    lease: File,
}

/// The run's existing keyed scratch layout, with the current attempt's
/// recorded tree as the parent for a newly created store.
pub(super) struct DurableHome {
    anchor: Anchor,
    attempt: PathBuf,
}

impl DurableHome {
    pub(super) fn open(attempt: &Path) -> Result<Self, LaunchError> {
        let scratch = attempt.parent().ok_or(LaunchError::Target)?;
        let keyed = Keyed::of_scratch(scratch).ok_or(LaunchError::Target)?;
        let name = attempt
            .file_name()
            .filter(|name| attempt_name(name))
            .ok_or(LaunchError::Target)?;
        let below = Path::new(brokkr_hands::hands::SEAT_SCRATCH).join(name);
        let anchor = keyed.anchor()?;
        Ok(Self {
            anchor,
            attempt: below,
        })
    }

    fn create(&self) -> Result<Store, LaunchError> {
        let below = self
            .attempt
            .join(format!("{PREFIX}{}", uuid::Uuid::new_v4()));
        let held = private_dir(&self.anchor, &below, Existing::Keep)?;
        unchanged(&self.anchor, &below, held.as_fd())?;
        let lease = lock(&held, ".")?;
        Ok(Store {
            home: self.anchor.path().join(below),
            lease,
        })
    }

    fn reopen(&self, home: &Path) -> Result<File, LaunchError> {
        let root = self.anchor.path().join(brokkr_hands::hands::SEAT_SCRATCH);
        let parent = home.parent().ok_or(LaunchError::Target)?;
        let attempt = parent
            .file_name()
            .filter(|name| attempt_name(name))
            .ok_or(LaunchError::Target)?;
        let name = home
            .file_name()
            .filter(|name| store_name(name))
            .ok_or(LaunchError::Target)?;
        let expected = root.join(attempt).join(name);
        if expected.as_os_str() != home.as_os_str()
            || !home.to_str().is_some_and(is_clean_transcript_path)
        {
            return Err(LaunchError::Target);
        }
        let scratch = open_dir(&self.anchor, brokkr_hands::hands::SEAT_SCRATCH)
            .map_err(LaunchError::KeptStore)?;
        let attempt = open_dir(&scratch, attempt).map_err(LaunchError::KeptStore)?;
        lock(&attempt, name).map_err(LaunchError::KeptStore)
    }
}

fn attempt_name(name: &OsStr) -> bool {
    name.to_str().and_then(|text| {
        uuid::Uuid::try_parse(text)
            .ok()
            .map(|id| id.to_string() == text)
    }) == Some(true)
}

fn store_name(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| name.starts_with(PREFIX))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedTarget {
    provider_id: String,
    persistence_locator: String,
    persistence_home: PathBuf,
}

impl Store {
    pub(super) fn cold(durable: Option<&DurableHome>, engine: &Path) -> Result<Self, LaunchError> {
        if let Some(durable) = durable {
            return durable.create();
        }
        let home = engine.join("store");
        fs::create_dir(&home)?;
        let lease = lock(CWD, &home)?;
        Ok(Self { home, lease })
    }

    pub(super) fn rejoin(
        ctx: &LaunchContext<'_>,
        id: &str,
        durable: &DurableHome,
    ) -> Result<Self, LaunchError> {
        let value = ctx
            .input
            .pointer("/resume_context/owned_target")
            .ok_or(LaunchError::Target)?;
        let target: OwnedTarget = crate::object::one(value).map_err(|_| LaunchError::Target)?;
        if !is_opencode_session_id(id)
            || target.provider_id != id
            || target.persistence_locator != id
        {
            return Err(LaunchError::Target);
        }
        let home = target.persistence_home;
        let lease = durable.reopen(&home)?;
        let store = Self { home, lease };
        store.require_database()?;
        Ok(store)
    }

    pub(crate) fn require_database(&self) -> Result<(), LaunchError> {
        let stat = statat(&self.lease, DATABASE, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|error| LaunchError::KeptStore(error.into()))?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(LaunchError::Target);
        }
        Ok(())
    }

    pub(super) fn database(&self) -> PathBuf {
        self.home.join(DATABASE)
    }

    pub(crate) fn retained_export(&self) -> io::Result<Vec<u8>> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = File::from(openat(
            &self.lease,
            OPENCODE_TRANSCRIPT_FILE,
            flags,
            Mode::empty(),
        )?);
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > TRANSCRIPT_SOURCE_CAP {
            return Err(io::Error::other("invalid retained export file"));
        }
        let mut bytes = Vec::new();
        file.take(TRANSCRIPT_SOURCE_CAP + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub(crate) fn publish(&self, bytes: &[u8]) -> io::Result<()> {
        let mut export = tempfile::NamedTempFile::new_in(&self.home)?;
        export.write_all(bytes)?;
        export.persist(self.home.join(OPENCODE_TRANSCRIPT_FILE))?;
        Ok(())
    }
}

fn open_dir(at: impl AsFd, name: impl rustix::path::Arg) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC;
    Ok(File::from(openat(at, name, flags, Mode::empty())?))
}

fn lock(at: impl AsFd, name: impl rustix::path::Arg) -> io::Result<File> {
    let dir = open_dir(at, name)?;
    flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
    Ok(dir)
}

#[cfg(test)]
mod tests;
