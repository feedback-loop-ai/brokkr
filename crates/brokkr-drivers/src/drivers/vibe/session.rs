//! The identity marker kept in a durable VIBE_HOME store for level 2 rejoin.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub(crate) const IDENTITY_FILE: &str = ".brokkr-vibe-identity";
const IDENTITY_LIMIT: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub(crate) session_id: String,
    pub(crate) workdir: String,
    pub(crate) model: String,
    pub(crate) thinking: String,
    pub(crate) boxed: bool,
    pub(crate) turn_ids: Vec<String>,
}

pub(crate) fn write(home: &Path, identity: &Identity) -> io::Result<()> {
    let bytes = serde_json::to_vec(identity).map_err(io::Error::other)?;
    if bytes.len() as u64 + 1 > IDENTITY_LIMIT {
        return Err(io::Error::other("vibe identity exceeds the bound"));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(home.join(IDENTITY_FILE))?;
    file.write_all(&bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()
}

/// Remove the marker so a kept root whose turn history cannot be recorded is
/// no longer eligible to rejoin, rather than re-offering a marker that would
/// replay an already-counted turn.
pub(crate) fn invalidate(home: &Path) -> io::Result<()> {
    invalidate_with(home, sync_dir)
}

pub(super) fn invalidate_with(
    home: &Path,
    sync: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    std::fs::remove_file(home.join(IDENTITY_FILE))?;
    sync(home)
}

pub(super) fn sync_dir(dir: &Path) -> io::Result<()> {
    sync_dir_result(File::open(dir).and_then(|file| file.sync_all()))
}

/// macOS answers `EINVAL` for directory fsync; on Linux `EINVAL` is never
/// suppressed. The same semantics as `brokkr-store`'s directory sync, kept
/// local because the driver crate does not depend on the store crate.
pub(super) fn sync_dir_result(result: io::Result<()>) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    if let Err(error) = &result {
        if error.kind() == io::ErrorKind::InvalidInput {
            return Ok(());
        }
    }
    result
}

pub(crate) fn read(home: &Path) -> io::Result<Identity> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(home.join(IDENTITY_FILE))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("vibe identity is not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(IDENTITY_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > IDENTITY_LIMIT {
        return Err(io::Error::other("vibe identity exceeds the bound"));
    }
    let identity: Identity = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if identity.turn_ids.is_empty() || identity.turn_ids.iter().any(|id| id.is_empty()) {
        return Err(io::Error::other("vibe identity records no turn"));
    }
    Ok(identity)
}
