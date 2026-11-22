//! The generated identity a box binds over its `/etc`, written in a
//! session's held tree (#1091 ar3, ar7). Moved here from `namespace.rs`,
//! which stands at its 800-line ceiling (decision 0071 ruling 4), when it
//! came to be made through descriptors.

use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};

use super::{generated, in_private, Resolver};
use crate::broker::Refusal;
use crate::hands::session::{private_dir, Anchor, Existing};
use crate::hands::Session;

/// The identity's directory as its path, and each file in it by its path
/// and the handle it was written through.
pub(super) type Generated = (PathBuf, Vec<(PathBuf, OwnedFd)>);

/// Write the generated identity `below` the held directory `anchor`: the
/// directory made there by the walk at 0700, each file made in that
/// directory's descriptor without following a link and set to 0644 through
/// its own handle, so the box can read them whatever the umask (#1091 ar3)
/// and nothing is reached by a name above the anchor (#1091 ar7, B1). The
/// handles are returned, for a box to mount each file from its own.
pub(super) fn generate(
    anchor: &Anchor,
    below: &Path,
    resolver: Resolver,
) -> std::io::Result<Generated> {
    let held = private_dir(anchor, below, Existing::Narrow)?;
    let etc = anchor.path().join(below);
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW;
    let readable = Mode::from_bits_truncate(0o644);
    let mut files = Vec::new();
    for (name, text) in generated(resolver) {
        let made = rustix::fs::openat(&held, name, flags | OFlags::CLOEXEC, readable)?;
        rustix::fs::fchmod(&made, readable)?;
        let mut file = std::fs::File::from(made);
        file.write_all(text.as_bytes())?;
        files.push((etc.join(name), OwnedFd::from(file)));
    }
    Ok((etc, files))
}

/// The private session tree a server box's identity is generated in, and
/// its `/etc`; identity unprotected where the bootstrap lies in a private
/// directory, which must start empty (MB4), and the box not established
/// where no scratch can hold the identity. The identity is written in the
/// tree the session holds, never through its name (#1091 ar7, B1).
pub(super) fn identity(
    bootstrap: &Path,
    resolver: Resolver,
) -> Result<(Session, PathBuf), Refusal> {
    (!in_private(bootstrap))
        .then_some(())
        .ok_or(Refusal::Identity)?;
    let scratch = Session::create("server").or(Err(Refusal::Establishment))?;
    let anchor = scratch.anchor().or(Err(Refusal::Establishment))?;
    let (etc, _) = generate(&anchor, Path::new("etc"), resolver).or(Err(Refusal::Establishment))?;
    Ok((scratch, etc))
}
