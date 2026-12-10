use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use brokkr_core::seat::{
    is_clean_transcript_path, is_opencode_session_id, OPENCODE_TRANSCRIPT_FILE,
    TRANSCRIPT_SOURCE_CAP,
};
use rustix::fs::{flock, FlockOperation};
use serde::Deserialize;

use super::{LaunchContext, LaunchError};

const PREFIX: &str = "brokkr-opencode-store-";
const DATABASE: &str = "sessions.db";

/// The retained database and adjacent export share one engine-owned directory.
/// Holding its directory lock spans the pre-turn export, run and publication.
pub(crate) struct Store {
    pub(crate) home: PathBuf,
    _lease: File,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedTarget {
    provider_id: String,
    persistence_locator: String,
    persistence_home: PathBuf,
}

impl Store {
    pub(super) fn cold(scratch: Option<&Path>) -> Result<Self, LaunchError> {
        let home = match scratch {
            Some(path) => tempfile::Builder::new().prefix(PREFIX).tempdir_in(path)?,
            None => tempfile::Builder::new().prefix(PREFIX).tempdir()?,
        };
        let lease = lock(home.path())?;
        Ok(Self {
            home: home.keep(),
            _lease: lease,
        })
    }

    pub(super) fn rejoin(
        ctx: &LaunchContext<'_>,
        id: &str,
        scratch: Option<&Path>,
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
        if scratch.is_none()
            || home.parent() != scratch
            || !home
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(PREFIX))
            || !home.to_str().is_some_and(is_clean_transcript_path)
            || fs::canonicalize(&home)? != home
        {
            return Err(LaunchError::Target);
        }
        let lease = lock(&home)?;
        let store = Self {
            home,
            _lease: lease,
        };
        store.require_database()?;
        Ok(store)
    }

    pub(crate) fn require_database(&self) -> Result<(), LaunchError> {
        if !self.database().symlink_metadata()?.is_file() {
            return Err(LaunchError::Target);
        }
        Ok(())
    }

    pub(super) fn database(&self) -> PathBuf {
        self.home.join(DATABASE)
    }

    pub(crate) fn retained_export(&self) -> io::Result<Vec<u8>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.home.join(OPENCODE_TRANSCRIPT_FILE))?;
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

fn lock(home: &Path) -> io::Result<File> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(home)?;
    flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
    Ok(dir)
}
