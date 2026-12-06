//! Settling the Antigravity CLI driver's environment roots once at the edge
//! (#1325; decision 0071 rulings 2 and 3).
//!
//! Both the temporary directory and a non-empty `HOME` must be absolute paths
//! before any login check, symbolic link, kept conversation or child process
//! runs. An absolute root is handed down as the exact bytes the environment
//! supplied, with no symbolic-link resolution and no new refusal; an unset or
//! empty `HOME` stays absent so the launch still refuses as signed out; a
//! relative root is refused at the edge without naming its bytes.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use super::home::Homes;
use super::LaunchError;

/// Which environment root the driver read at launch (#1325).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DriverRoot {
    /// The operator's `HOME` environment variable.
    Home,
    /// The process's temporary directory (`TMPDIR` or platform default).
    TempDir,
}

impl fmt::Display for DriverRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriverRoot::Home => f.write_str("HOME"),
            DriverRoot::TempDir => f.write_str("temporary directory"),
        }
    }
}

/// Settled absolute roots handed down from the driver's edge to `home::made`,
/// the keeper, the restorer and the child's `HOME` (#1325).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SettledRoots {
    temp: PathBuf,
    operator: Option<PathBuf>,
}

impl SettledRoots {
    /// Settle the raw `(temp, HOME)` values read from the environment once at
    /// the driver's edge.
    ///
    /// - A relative (or empty) temporary directory refuses with
    ///   [`LaunchError::RelativeRoot`] naming [`DriverRoot::TempDir`].
    /// - An unset or empty `HOME` settles to `None` so downstream still
    ///   refuses with [`LaunchError::SignedOut`].
    /// - A non-empty relative `HOME` refuses with
    ///   [`LaunchError::RelativeRoot`] naming [`DriverRoot::Home`].
    /// - Absolute paths are kept byte-for-byte unchanged, without resolving
    ///   symbolic links.
    pub(super) fn settle(
        temp: PathBuf,
        operator: Option<OsString>,
    ) -> Result<SettledRoots, LaunchError> {
        if !temp.is_absolute() {
            return Err(LaunchError::RelativeRoot(DriverRoot::TempDir));
        }
        let operator = match operator {
            Some(raw) if !raw.is_empty() => {
                let path = PathBuf::from(raw);
                if !path.is_absolute() {
                    return Err(LaunchError::RelativeRoot(DriverRoot::Home));
                }
                Some(path)
            }
            _ => None,
        };
        Ok(SettledRoots { temp, operator })
    }

    /// Borrow the settled absolute roots as [`Homes`].
    pub(super) fn homes(&self) -> Homes<'_> {
        Homes {
            temp: &self.temp,
            operator: self.operator.as_deref(),
        }
    }
}
