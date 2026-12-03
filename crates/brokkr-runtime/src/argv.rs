//! Decision 0009's argv convention, read once (#349, ask 8): a built-in
//! driver is dispatched as `<engine> driver <kind> -- …`, and the engine
//! token itself is never matched on — a bundle may spell it `{brokkr}` or
//! the absolute path of the binary it means, and both are the same
//! dispatch. [`Dispatch`] is that reading, and [`Executable`] is the engine
//! token's value: resolved once by the entry point that compiles or runs,
//! and handed to the compile's `{brokkr}` expansion and to the engine's
//! every spawn that names it.

use std::path::{Path, PathBuf};

use brokkr_protocol::adapter_data::DriverDispatch;

/// One argv as decision 0009's convention reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dispatch<'a> {
    /// `<engine> driver <kind> …`: the driver kind, and what the command
    /// hands it behind the verb, less one escape `--` directly behind it.
    Driver { kind: &'a str, tail: &'a [String] },
    /// Any other argv — a raw process, an empty one, one too short to name
    /// a kind, or one placing `--` or an option in the kind slot —
    /// dispatches no built-in driver.
    Raw,
}

impl<'a> Dispatch<'a> {
    /// `argv` read as a dispatch through `brokkr-protocol`'s canonical
    /// decision 0009 parser (#1481, #1540).
    pub(crate) fn of(argv: &'a [String]) -> Dispatch<'a> {
        match DriverDispatch::parse(argv) {
            DriverDispatch::Driver { kind, tail } => Dispatch::Driver { kind, tail },
            DriverDispatch::Raw => Dispatch::Raw,
        }
    }

    /// Whether this is the engine's own `exec` driver.
    pub(crate) fn is_exec(self) -> bool {
        self.exec_tail().is_some()
    }

    /// What the engine's own `exec` driver is handed behind its verb, the
    /// escape `--` read as optional; `None` for any other dispatch.
    pub(crate) fn exec_tail(self) -> Option<&'a [String]> {
        match self {
            Dispatch::Driver { kind: "exec", tail } => Some(tail),
            Dispatch::Driver { .. } | Dispatch::Raw => None,
        }
    }
}

/// The engine's own executable, as `std::env::current_exe` answered it
/// once for the entry point that holds this value: `None` when the
/// platform could not say. Machine-local, so never digested; each reader
/// keeps the spelling it has always given an unreadable one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Executable(pub(crate) Option<PathBuf>);

impl Executable {
    /// This process's executable, read once by an entry point that compiles
    /// or runs and passed from there to everything that names it.
    pub fn current() -> Executable {
        Executable(std::env::current_exe().ok())
    }

    /// The path, when it was readable.
    pub(crate) fn path(&self) -> Option<&Path> {
        self.0.as_deref()
    }

    /// The path the engine composes a spawn with: the empty path when it was
    /// unreadable, as the engine has always spelled it.
    pub(crate) fn or_empty(&self) -> &Path {
        self.path().unwrap_or(Path::new(""))
    }

    /// [`Executable::or_empty`] as the argv token a spawn carries.
    pub(crate) fn lossy(&self) -> String {
        self.or_empty().to_string_lossy().into_owned()
    }
}

#[cfg(test)]
pub(crate) mod tests;
