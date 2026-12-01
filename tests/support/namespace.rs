//! The one quiet probe of the boundary, shared by the hands' suite
//! (`brokkr-hands`) and the CLI's (`brokkr-cli`).

use std::ffi::OsStr;
use std::process::{Command, Stdio};

/// Ask the boundary itself, quietly, before a test claims it can build a
/// box: whether `program` builds a namespace over the host's root.
pub(crate) fn namespace_probe(program: impl AsRef<OsStr>) -> bool {
    Command::new(program)
        .args(["--ro-bind", "/", "/", "--", "true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
