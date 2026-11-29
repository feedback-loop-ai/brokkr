//! The machine-wide host secrets store and the one resolver that chooses which
//! store a run or CLI verb uses (decision 0012 addendum, #1461 rulings A and B).

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::SECRETS;

/// Why resolving a secrets store or its canonical kept place refused (#1461).
#[derive(Debug, Error)]
pub enum SecretsStoreError {
    /// A store symlink whose target leaf does not exist (#1461 H1).
    #[error(
        "secrets store '{}' is a dangling symlink pointing to '{}' (target does not exist)",
        link.display(),
        target.display()
    )]
    DanglingLink { link: PathBuf, target: PathBuf },
    /// Walking the store to its canonical kept place failed (#1461 H1).
    #[error(
        "secrets store '{}' cannot be resolved to its canonical place: {source}",
        path.display()
    )]
    Unresolvable {
        path: PathBuf,
        kind: std::io::ErrorKind,
        #[source]
        source: std::io::Error,
    },
    /// Probing whether a candidate secrets store exists failed (#1461 H3).
    #[error(
        "secrets store '{}' cannot be inspected: {source}",
        path.display()
    )]
    Probe {
        path: PathBuf,
        kind: std::io::ErrorKind,
        #[source]
        source: std::io::Error,
    },
    /// A candidate secrets store path exists but is not a regular file (#1461 H3).
    #[error(
        "secrets store '{}' is a {file_type}, not a regular file",
        path.display()
    )]
    NotRegularFile {
        path: PathBuf,
        file_type: &'static str,
    },
    /// The resolved store path is not valid UTF-8 and cannot be pinned
    /// losslessly in the JSON journal (#1461 M1).
    #[error(
        "secrets store '{}' is not valid UTF-8 and cannot be pinned losslessly in the journal",
        path.display()
    )]
    NonUtf8 { path: PathBuf },
    /// Consulting the host store failed because the host configuration
    /// directory could not be placed (#1461 M3).
    #[error(transparent)]
    HostUnplaced(Box<crate::admission::HostError>),
}

impl From<crate::admission::HostError> for SecretsStoreError {
    fn from(error: crate::admission::HostError) -> Self {
        Self::HostUnplaced(Box::new(error))
    }
}

/// Why the secrets store a run or verb uses was chosen (decision 0012
/// addendum, #1461 ruling B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretsStoreSource {
    /// Named explicitly by `--secrets-file`.
    Flag,
    /// The workspace's store file exists, and wins whole.
    Workspace,
    /// No workspace store file exists, and the host store file exists.
    Host,
    /// Neither store file exists; today's workspace spelling stands.
    Default,
}

impl SecretsStoreSource {
    /// The short reason printed beside the store path by CLI verbs and doctor.
    pub fn word(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Workspace => "workspace",
            Self::Host => "host",
            Self::Default => "default",
        }
    }
}

impl fmt::Display for SecretsStoreSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// The one secrets store a run or verb uses, and why it was chosen
/// (#1461 ruling B).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretsStore {
    pub path: PathBuf,
    pub source: SecretsStoreSource,
}

/// The host secrets store (#1461 ruling A): `secrets.env` in the machine's
/// configuration directory beside `host.json` (`$XDG_CONFIG_HOME/brokkr`, else
/// `$HOME/.config/brokkr`). Placed by the one root `host.json` is, and refused
/// as its lookup is where neither names an absolute directory.
pub fn host_secrets(
    xdg: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, crate::admission::HostError> {
    Ok(crate::admission::config_dir(xdg, home)?.join(SECRETS))
}

/// [`host_secrets`] as this process's environment places it: the one read of
/// `XDG_CONFIG_HOME` and `HOME` that the CLI's verbs and every run launch take
/// (#1461).
pub fn host_secrets_here() -> Result<PathBuf, crate::admission::HostError> {
    host_secrets(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Resolve the one secrets store a run or verb uses (#1461 ruling B):
/// `--secrets-file`, else `workspace` if that file exists, else `host` if that
/// file exists, else `workspace` as today's default spelling. There is no
/// per-name fallthrough between stores.
///
/// Existence is decided fail-closed (#1461 H3): `NotFound` means absent; any
/// other probe error (such as `EACCES` or `ELOOP`), a dangling symlink, or a
/// non-regular entry (such as a directory or FIFO) refuses rather than falling
/// through to another store.
pub fn resolve_secrets_store(
    flag: Option<PathBuf>,
    workspace: PathBuf,
    host: Result<PathBuf, crate::admission::HostError>,
) -> Result<SecretsStore, SecretsStoreError> {
    if let Some(path) = flag {
        return Ok(SecretsStore {
            path,
            source: SecretsStoreSource::Flag,
        });
    }
    if probe_store_candidate(&workspace)? {
        return Ok(SecretsStore {
            path: workspace,
            source: SecretsStoreSource::Workspace,
        });
    }
    let host_path = host?;
    if probe_store_candidate(&host_path)? {
        return Ok(SecretsStore {
            path: host_path,
            source: SecretsStoreSource::Host,
        });
    }
    Ok(SecretsStore {
        path: workspace,
        source: SecretsStoreSource::Default,
    })
}

/// [`resolve_secrets_store`] using this process's host store placement
/// ([`host_secrets_here`]). When neither `flag` nor `workspace` answers, a
/// host configuration directory that cannot be placed refuses (#1461 M3).
pub fn resolve_secrets_store_here(
    flag: Option<PathBuf>,
    workspace: PathBuf,
) -> Result<SecretsStore, SecretsStoreError> {
    let host = if flag.is_some() {
        Err(crate::admission::HostError::Unplaced)
    } else {
        host_secrets_here()
    };
    resolve_secrets_store(flag, workspace, host)
}

/// Decide fail-closed whether candidate store `path` exists as a regular file
/// (following symlinks to a regular file) (#1461 H3).
fn probe_store_candidate(path: &Path) -> Result<bool, SecretsStoreError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(source) => {
            return Err(SecretsStoreError::Probe {
                path: path.to_path_buf(),
                kind: source.kind(),
                source,
            });
        }
    };
    let effective = if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path).unwrap_or_default();
        match std::fs::metadata(path) {
            Ok(target_meta) => target_meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(SecretsStoreError::DanglingLink {
                    link: path.to_path_buf(),
                    target,
                });
            }
            Err(source) => {
                return Err(SecretsStoreError::Probe {
                    path: path.to_path_buf(),
                    kind: source.kind(),
                    source,
                });
            }
        }
    } else {
        meta
    };
    if !effective.file_type().is_file() {
        return Err(SecretsStoreError::NotRegularFile {
            path: path.to_path_buf(),
            file_type: file_type_label(effective.file_type()),
        });
    }
    Ok(true)
}

fn file_type_label(file_type: std::fs::FileType) -> &'static str {
    use std::os::unix::fs::FileTypeExt;
    if file_type.is_dir() {
        "directory"
    } else if file_type.is_fifo() {
        "FIFO"
    } else if file_type.is_socket() {
        "socket"
    } else if file_type.is_char_device() {
        "character device"
    } else if file_type.is_block_device() {
        "block device"
    } else {
        "non-regular file"
    }
}

/// Resolve `store` ONCE to its canonical kept place (#1461 H1; U8h rulings 17
/// and 18), using the one [`brokkr_protocol::hands::store_place`] walk.
///
/// A store that is a symlink whose target leaf does not exist is refused with
/// [`SecretsStoreError::DanglingLink`], naming the link and its target. For a
/// [`SecretsStoreSource::Default`] store whose run-local directory has not yet
/// been created, the missing run-local folder itself is resolved through
/// `store_place` without creating it so the pin and the kept place agree before
/// and after the folder is made.

/// Whether `store` belongs to the run's own `run_local` directory, which the
/// engine creates on demand (#1461 L5): always true for
/// [`SecretsStoreSource::Default`], and true when `store.path`'s parent equals
/// `run_local` (comparing both made absolute).
pub(crate) fn store_in_run_local(store: &SecretsStore, run_local: &Path) -> bool {
    if store.source == SecretsStoreSource::Default {
        return true;
    }
    let abs_store = std::path::absolute(&store.path).unwrap_or_else(|_| store.path.clone());
    let abs_run_local = std::path::absolute(run_local).unwrap_or_else(|_| run_local.to_path_buf());
    abs_store.parent() == Some(abs_run_local.as_path())
}

pub(crate) fn kept_store_place(
    store: &SecretsStore,
    run_local: &Path,
) -> Result<PathBuf, SecretsStoreError> {
    let abs =
        std::path::absolute(&store.path).map_err(|source| SecretsStoreError::Unresolvable {
            path: store.path.clone(),
            kind: source.kind(),
            source,
        })?;
    check_leaf_symlink(&abs)?;
    if let (Some(parent), Some(name)) = (abs.parent(), abs.file_name()) {
        if store_in_run_local(store, run_local)
            && matches!(
                std::fs::symlink_metadata(parent),
                Err(ref err) if err.kind() == std::io::ErrorKind::NotFound
            )
        {
            let resolved_parent =
                brokkr_protocol::hands::store_place(parent).map_err(|source| {
                    SecretsStoreError::Unresolvable {
                        path: abs.clone(),
                        kind: source.kind(),
                        source,
                    }
                })?;
            return Ok(resolved_parent.join(name));
        }
    }
    brokkr_protocol::hands::store_place(&abs).map_err(|source| SecretsStoreError::Unresolvable {
        path: abs,
        kind: source.kind(),
        source,
    })
}

/// Refuse a symlink at `path` whose target does not exist (#1461 H1), naming
/// both the link and its target.
fn check_leaf_symlink(path: &Path) -> Result<(), SecretsStoreError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = std::fs::read_link(path).unwrap_or_default();
            match std::fs::metadata(path) {
                Ok(_) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    Err(SecretsStoreError::DanglingLink {
                        link: path.to_path_buf(),
                        target,
                    })
                }
                Err(source) => Err(SecretsStoreError::Unresolvable {
                    path: path.to_path_buf(),
                    kind: source.kind(),
                    source,
                }),
            }
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(SecretsStoreError::Unresolvable {
            path: path.to_path_buf(),
            kind: source.kind(),
            source,
        }),
    }
}
