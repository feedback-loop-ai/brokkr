//! The machine-wide host secrets store and the one resolver that chooses which
//! store a run or CLI verb uses (decision 0012 addendum, #1461 rulings A and B).

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use super::SECRETS;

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

/// Normalize `path` to a stable canonical place for comparing a run's started
/// store against a continuation's resolved store (#1461): make it absolute,
/// canonicalize its longest existing ancestor so symlinks agree even when the
/// leaf directory (such as `.brokkr/state` or `.forge`) did not exist yet at
/// start, and re-attach any missing tail.
pub(crate) fn normalized_store_place(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.as_path();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return absolute;
        };
        tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return absolute;
        };
        existing = parent;
    }
    let mut resolved = std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}
