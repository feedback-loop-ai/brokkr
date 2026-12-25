use std::fs::{DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use brokkr_core::seat::{is_opencode_session_id, OPENCODE_TRANSCRIPT_FILE, TRANSCRIPT_SOURCE_CAP};
use rustix::fs::{flock, openat, statat, AtFlags, FileType, FlockOperation, Mode, OFlags, CWD};
use serde::Deserialize;

use super::{LaunchContext, LaunchError};
use crate::drivers::durable_home::{self, DurableHome, StoreOpenError};

const PREFIX: &str = "brokkr-opencode-store-";
const DATABASE: &str = "sessions.db";

/// The retained database and adjacent export share one engine-owned directory.
/// Holding its directory lock spans the pre-turn export, run and publication.
pub(crate) struct Store {
    pub(crate) home: PathBuf,
    lease: File,
}

impl Drop for Store {
    fn drop(&mut self) {
        // A fork can retain this open file description until exec. The
        // visit ends here, even while that inherited copy remains open.
        let _ = flock(&self.lease, FlockOperation::Unlock);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedTarget {
    provider_id: String,
    persistence_locator: String,
    persistence_home: PathBuf,
}

impl Store {
    pub(crate) fn cold(durable: Option<&DurableHome>, engine: &Path) -> Result<Self, LaunchError> {
        if let Some(durable) = durable {
            let (home, held) = durable
                .create_store(PREFIX)
                .map_err(LaunchError::KeptStore)?;
            let lease = lock(&held, ".").map_err(LaunchError::KeptStore)?;
            return Ok(Self { home, lease });
        }
        let home = engine.join("store");
        DirBuilder::new()
            .mode(0o700)
            .create(&home)
            .map_err(LaunchError::Stage)?;
        let lease = lock(CWD, &home).map_err(LaunchError::Stage)?;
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
        let lease = Self::reopen(durable, &home)?;
        let store = Self { home, lease };
        store.require_database()?;
        Ok(store)
    }

    fn reopen(durable: &DurableHome, home: &Path) -> Result<File, LaunchError> {
        let dir = durable
            .open_store(home, PREFIX)
            .map_err(|error| match error {
                StoreOpenError::Address => LaunchError::Target,
                StoreOpenError::Io(error) => LaunchError::KeptStore(error),
            })?;
        locked(dir).map_err(LaunchError::KeptStore)
    }

    pub(crate) fn require_database(&self) -> Result<(), LaunchError> {
        let stat = statat(&self.lease, DATABASE, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|error| LaunchError::KeptStore(error.into()))?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(LaunchError::Target);
        }
        Ok(())
    }

    pub(crate) fn database(&self) -> PathBuf {
        self.home.join(DATABASE)
    }

    pub(crate) fn create_database(&self) -> io::Result<File> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(&self.lease, DATABASE, flags, Mode::from_raw_mode(0o600))?;
        Ok(File::from(fd))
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

fn lock(at: impl AsFd, name: impl rustix::path::Arg) -> io::Result<File> {
    locked(durable_home::open_dir(at, name)?)
}

fn locked(dir: File) -> io::Result<File> {
    flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
    Ok(dir)
}

#[cfg(test)]
mod tests;
