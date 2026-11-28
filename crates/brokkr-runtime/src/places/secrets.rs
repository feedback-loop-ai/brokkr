//! The machine-wide host secrets store and the one resolver that chooses which
//! store a run or CLI verb uses (decision 0012 addendum, #1461 rulings A and B).

use std::ffi::OsString;
use std::path::PathBuf;

use super::SECRETS;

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
