//! Stage only the operator's Qoder auth files into the engine-owned
//! `--config-dir`, mode 0700/0600, never touching the operator's `~/.qoder`,
//! and extract their string secrets for masking.

use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{fstat, openat, FileType, Mode, OFlags, CWD};
use rustix::io::Errno;
use serde_json::Value;

use crate::secret::{BoundSecret, Secret};

const SECRET_NAME: &str = "QODER_AUTH_CREDENTIAL";

/// Exact minimal auth filenames Qoder needs from the operator's config root.
/// Logs, settings, plugins, caches, projects and arbitrary matches are never
/// staged.
const AUTH_FILES: [&str; 6] = [
    "auth.json",
    "credentials.json",
    "token.json",
    "login.json",
    "oauth.json",
    "account.json",
];

/// The directory under the config root where Qoder CLI keeps its browser
/// login.
const AUTH_DIR: &str = ".auth";

/// Exact files Qoder needs from [`AUTH_DIR`]. Everything else there, such as
/// `dynamic-error-codes.json`, is never staged.
const NESTED_AUTH_FILES: [&str; 2] = ["user", "machine_id"];

pub(crate) fn operator_dir_from(home: Option<PathBuf>) -> Option<PathBuf> {
    home.map(|home| home.join(".qoder"))
}

pub(crate) fn operator_dir() -> Option<PathBuf> {
    operator_dir_from(
        std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from),
    )
}

/// Read credential bindings from the minimal auth files already staged in
/// `config_dir`, returning empty when none exist and failing closed on a
/// non-regular or unreadable entry.
pub fn auth_bindings(config_dir: &Path) -> Result<Vec<BoundSecret>, io::Error> {
    let dir = open_auth_dir(CWD, config_dir, true)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "qoder config dir not found"))?;
    let entries = read_dir_secrets(&dir)?;
    Ok(entries
        .into_iter()
        .map(|(name, bytes)| BoundSecret::mask_only(name.to_owned(), Secret::new(bytes)))
        .collect())
}

/// Open the directory `path` names from `base`, or `None` when it is absent.
fn open_auth_dir(base: BorrowedFd<'_>, path: &Path, nofollow: bool) -> io::Result<Option<OwnedFd>> {
    let mut flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    if nofollow {
        flags |= OFlags::NOFOLLOW;
    }
    match openat(base, path, flags, Mode::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(Errno::NOENT) => Ok(None),
        Err(Errno::LOOP) | Err(Errno::NOTDIR) => {
            Err(io::Error::other("qoder auth dir is not a directory"))
        }
        Err(error) => Err(error.into()),
    }
}

fn read_auth_file_at(dir: &OwnedFd, name: &str) -> io::Result<Option<Vec<u8>>> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) | Err(Errno::ISDIR) => {
            return Err(io::Error::other("qoder auth entry is not a regular file"));
        }
        Err(error) => return Err(error.into()),
    };
    let stat = fstat(&fd)?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(io::Error::other("qoder auth entry is not a regular file"));
    }
    let mut bytes = Vec::new();
    fs::File::from(fd).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// Read secret entries from any exact [`AUTH_FILES`] regular file in `dir`
/// and any exact [`NESTED_AUTH_FILES`] regular file in its [`AUTH_DIR`].
fn read_dir_secrets(dir: &OwnedFd) -> Result<Vec<(&'static str, Vec<u8>)>, io::Error> {
    let mut secrets = Vec::new();
    let mut collect = |_: &str, bytes: &[u8]| {
        collect_secrets(bytes, &mut secrets);
        Ok(())
    };
    each_auth_file(dir, &AUTH_FILES, &mut collect)?;
    if let Some(nested) = open_auth_dir(dir.as_fd(), Path::new(AUTH_DIR), true)? {
        each_auth_file(&nested, &NESTED_AUTH_FILES, &mut collect)?;
    }
    Ok(secrets)
}

/// Hand `take` the name and bytes of each of `names` that stands in `dir`.
fn each_auth_file(
    dir: &OwnedFd,
    names: &[&str],
    take: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    for name in names {
        if let Some(bytes) = read_auth_file_at(dir, name)? {
            take(name, &bytes)?;
        }
    }
    Ok(())
}

/// The staged [`AUTH_DIR`] under the config root held as `staged`: made when
/// absent, never entered through a link, and owner-only either way.
fn private_auth_dir(config_dir: &Path, staged: &OwnedFd) -> io::Result<PathBuf> {
    let path = config_dir.join(AUTH_DIR);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&path)?;
    let dir = open_auth_dir(staged.as_fd(), Path::new(AUTH_DIR), true)?
        .ok_or(io::Error::from(io::ErrorKind::NotFound))?;
    fs::File::from(dir).set_permissions(fs::Permissions::from_mode(0o700))?;
    Ok(path)
}

/// Stage minimal auth files from `operator` into `config_dir` and return the
/// secret entries from BOTH any already-staged files in `config_dir` and any
/// files read from `operator`. A missing operator root leaves retained masks
/// active; any file failure refuses before the harness starts.
pub(crate) fn stage_auth(
    config_dir: &Path,
    operator: Option<&Path>,
) -> Result<Vec<(&'static str, Vec<u8>)>, io::Error> {
    fs::set_permissions(config_dir, fs::Permissions::from_mode(0o700))?;
    let staged_dir =
        open_auth_dir(CWD, config_dir, true)?.ok_or(io::Error::from(io::ErrorKind::NotFound))?;
    let mut secrets = read_dir_secrets(&staged_dir)?;
    let Some(operator) = operator else {
        return Ok(secrets);
    };
    let Some(operator_dir) = open_auth_dir(CWD, operator, false)? else {
        return Ok(secrets);
    };
    let mut stage = |target: PathBuf, bytes: &[u8]| {
        write_private(&target, bytes)?;
        collect_secrets(bytes, &mut secrets);
        Ok(())
    };
    each_auth_file(&operator_dir, &AUTH_FILES, &mut |name, bytes| {
        stage(config_dir.join(name), bytes)
    })?;
    if let Some(nested) = open_auth_dir(operator_dir.as_fd(), Path::new(AUTH_DIR), true)? {
        let staged = private_auth_dir(config_dir, &staged_dir)?;
        each_auth_file(&nested, &NESTED_AUTH_FILES, &mut |name, bytes| {
            stage(staged.join(name), bytes)
        })?;
    }
    Ok(secrets)
}

fn write_private(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(".qoder-auth-")
        .permissions(fs::Permissions::from_mode(0o600))
        .tempfile_in(target.parent().expect("auth file under config dir"))?;
    file.write_all(bytes)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    file.persist(target).map_err(|error| error.error)?;
    Ok(())
}

fn collect_secrets(bytes: &[u8], out: &mut Vec<(&'static str, Vec<u8>)>) {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        collect_json(&value, out);
        return;
    }
    let text = bytes.trim_ascii();
    if !text.is_empty() {
        out.push((SECRET_NAME, text.to_vec()));
    }
}

fn collect_json(value: &Value, out: &mut Vec<(&'static str, Vec<u8>)>) {
    match value {
        Value::String(text) if !text.is_empty() => {
            out.push((SECRET_NAME, text.as_bytes().to_vec()))
        }
        Value::Array(items) => {
            for item in items {
                collect_json(item, out);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_json(item, out);
            }
        }
        _ => {}
    }
}
