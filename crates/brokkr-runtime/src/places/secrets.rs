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
pub fn resolve_secrets_store(
    flag: Option<PathBuf>,
    workspace: PathBuf,
    host: Option<PathBuf>,
) -> SecretsStore {
    if let Some(path) = flag {
        return SecretsStore {
            path,
            source: SecretsStoreSource::Flag,
        };
    }
    if workspace.is_file() {
        return SecretsStore {
            path: workspace,
            source: SecretsStoreSource::Workspace,
        };
    }
    if let Some(path) = host.filter(|candidate| candidate.is_file()) {
        return SecretsStore {
            path,
            source: SecretsStoreSource::Host,
        };
    }
    SecretsStore {
        path: workspace,
        source: SecretsStoreSource::Default,
    }
}

/// [`resolve_secrets_store`] using this process's host store placement
/// ([`host_secrets_here`]).
pub fn resolve_secrets_store_here(flag: Option<PathBuf>, workspace: PathBuf) -> SecretsStore {
    let host = if flag.is_some() {
        None
    } else {
        host_secrets_here().ok()
    };
    resolve_secrets_store(flag, workspace, host)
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
pub(crate) fn kept_store_place(store: &SecretsStore) -> Result<PathBuf, SecretsStoreError> {
    let abs =
        std::path::absolute(&store.path).map_err(|source| SecretsStoreError::Unresolvable {
            path: store.path.clone(),
            kind: source.kind(),
            source,
        })?;
    check_leaf_symlink(&abs)?;
    if store.source == SecretsStoreSource::Default {
        if let (Some(parent), Some(name)) = (abs.parent(), abs.file_name()) {
            if matches!(
                std::fs::symlink_metadata(parent),
                Err(ref err) if err.kind() == std::io::ErrorKind::NotFound
            ) {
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
