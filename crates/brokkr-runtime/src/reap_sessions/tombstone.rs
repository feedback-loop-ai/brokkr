//! Sealed tombstone records written once a kept session directory has been
//! removed (decision 0180 ruling 4). Every local transcript surface reads
//! this one module so a reaped session reports a typed `reaped` notice rather
//! than `not-found` or `unavailable`.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use brokkr_core::seat::is_agy_uuid;
use rustix::fs::{fstat, mkdirat, openat, renameat, FileType, Mode, OFlags, CWD};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

/// The subdirectory under `<HOME>/.local/state/brokkr/` holding engine-only
/// DSH homes (`engine-home-*`).
pub const DSH_HOMES_DIR: &str = "dsh-homes";

/// The entry-name prefix every engine-only DSH home carries.
pub const DSH_ENTRY_PREFIX: &str = "engine-home-";

/// The subdirectory under `<HOME>/.local/state/brokkr/` holding kept
/// Antigravity CLI conversations (`<uuid>/`).
pub const AGY_CONVERSATIONS_DIR: &str = "agy-conversations";

/// The sibling subdirectory under `<HOME>/.local/state/brokkr/` holding
/// reaped-session tombstones.
pub const REAPED_SESSIONS_DIR: &str = "reaped-sessions";

/// The closed tombstone format token.
pub const REAPED_SESSION_FORMAT: &str = "brokkr.reaped-session.v1";

/// Maximum tombstone size accepted on read.
const MAX_TOMBSTONE_BYTES: u64 = 4096;

/// Which host-wide kept session tree an entry belongs to (decision 0180).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeptKind {
    DshSession,
    AgyConversation,
}

impl KeptKind {
    /// The directory name under `<HOME>/.local/state/brokkr/` and
    /// `reaped-sessions/` for this kind.
    pub const fn dir_name(self) -> &'static str {
        match self {
            KeptKind::DshSession => DSH_HOMES_DIR,
            KeptKind::AgyConversation => AGY_CONVERSATIONS_DIR,
        }
    }

    /// Whether `name` is a valid engine-owned entry name for this kind.
    pub fn is_valid_entry(self, name: &str) -> bool {
        match self {
            KeptKind::DshSession => {
                name.strip_prefix(DSH_ENTRY_PREFIX)
                    .is_some_and(|rest| !rest.is_empty())
                    && !name.contains(['/', '\0'])
            }
            KeptKind::AgyConversation => is_agy_uuid(name),
        }
    }
}

/// One typed tombstone written after a kept session directory is removed
/// (decision 0180 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReapedRecord {
    pub format: String,
    pub kind: KeptKind,
    pub entry: String,
    pub reaped_at: String,
}

fn nofollow_dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn io_err(errno: Errno) -> io::Error {
    io::Error::from_raw_os_error(errno.raw_os_error())
}

fn ensure_subdir(parent: BorrowedFd<'_>, name: &str) -> io::Result<OwnedFd> {
    match mkdirat(parent, name, Mode::RWXU) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(errno) => return Err(io_err(errno)),
    }
    openat(parent, name, nofollow_dir_flags(), Mode::empty()).map_err(io_err)
}

/// Write `<state_dir>/reaped-sessions/<kind>/<entry>.json` atomically without
/// following symlinks below `state_dir`.
pub(super) fn write_tombstone(
    state_dir: &Path,
    kind: KeptKind,
    entry: &str,
    reaped_at: &str,
) -> io::Result<()> {
    let state_fd = openat(
        CWD,
        state_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io_err)?;
    let reaped_fd = ensure_subdir(state_fd.as_fd(), REAPED_SESSIONS_DIR)?;
    let kind_fd = ensure_subdir(reaped_fd.as_fd(), kind.dir_name())?;
    let record = ReapedRecord {
        format: REAPED_SESSION_FORMAT.to_string(),
        kind,
        entry: entry.to_string(),
        reaped_at: reaped_at.to_string(),
    };
    let bytes = serde_json::to_vec(&record).expect("ReapedRecord serializes");
    let tmp_name = format!(".{entry}.{}.tmp", std::process::id());
    let final_name = format!("{entry}.json");
    let flags =
        OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file_fd =
        openat(kind_fd.as_fd(), &tmp_name, flags, Mode::RUSR | Mode::WUSR).map_err(io_err)?;
    let mut file = File::from(file_fd);
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    renameat(kind_fd.as_fd(), &tmp_name, kind_fd.as_fd(), &final_name).map_err(io_err)
}

/// Read and verify `<state_dir>/reaped-sessions/<kind>/<entry>.json` without
/// following symlinks below `state_dir`. Returns `None` when absent, unsafe,
/// oversized, or mismatched.
pub fn read_tombstone(state_dir: &Path, kind: KeptKind, entry: &str) -> Option<ReapedRecord> {
    let state_fd = openat(
        CWD,
        state_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let reaped_fd = openat(
        state_fd.as_fd(),
        REAPED_SESSIONS_DIR,
        nofollow_dir_flags(),
        Mode::empty(),
    )
    .ok()?;
    let kind_fd = openat(
        reaped_fd.as_fd(),
        kind.dir_name(),
        nofollow_dir_flags(),
        Mode::empty(),
    )
    .ok()?;
    let file_name = format!("{entry}.json");
    let file_fd = openat(
        kind_fd.as_fd(),
        &file_name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let stat = fstat(&file_fd).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut buf = Vec::new();
    File::from(file_fd)
        .take(MAX_TOMBSTONE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_TOMBSTONE_BYTES {
        return None;
    }
    let record: ReapedRecord = serde_json::from_slice(&buf).ok()?;
    let matches = record.format == REAPED_SESSION_FORMAT
        && record.kind == kind
        && record.entry == entry
        && !record.reaped_at.is_empty();
    matches.then_some(record)
}

/// Look up a tombstone for a validated transcript reference (`home` and
/// `locator`) without reading the process environment (decision 0180 ruling 4).
pub fn tombstone_for_reference(kind: KeptKind, home: &str, locator: &str) -> Option<ReapedRecord> {
    match kind {
        KeptKind::DshSession => {
            let home_path = Path::new(home);
            let entry = home_path.file_name()?.to_str()?;
            if !KeptKind::DshSession.is_valid_entry(entry) {
                return None;
            }
            let dsh_homes = home_path.parent()?;
            if dsh_homes.file_name() != Some(OsStr::new(DSH_HOMES_DIR)) {
                return None;
            }
            let state_dir = dsh_homes.parent()?;
            read_tombstone(state_dir, KeptKind::DshSession, entry)
        }
        KeptKind::AgyConversation => {
            if !KeptKind::AgyConversation.is_valid_entry(locator) {
                return None;
            }
            let home_path = Path::new(home);
            if home_path.file_name() != Some(OsStr::new(AGY_CONVERSATIONS_DIR)) {
                return None;
            }
            let state_dir = home_path.parent()?;
            read_tombstone(state_dir, KeptKind::AgyConversation, locator)
        }
    }
}
