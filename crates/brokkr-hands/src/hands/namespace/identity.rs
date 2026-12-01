//! The generated identity a box binds over its `/etc`, written in a
//! session's held tree (#1091 ar3, ar7). Moved here from `namespace.rs`,
//! which stands at its 800-line ceiling (decision 0071 ruling 4), when it
//! came to be made through descriptors.

use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};

use super::{generated, in_private, Resolver, ServerBox, ServerProfile, ServerProgram};
use crate::broker::{Reach, Refusal};
use crate::hands::session::{private_dir, Anchor, Existing};
use crate::hands::{Misplaced, Placement, Session};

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
/// where no scratch can hold the identity, or where its placement refuses
/// ([`placement`], #1091 ar7, B6). A box prepared with Git's ignore asker,
/// the broker's that serves a seat, is placed; one prepared without it,
/// provisioning's, whose box is let go before any seat runs, is made
/// unplaced, as before. The identity is written in the tree the session
/// holds, never through its name (#1091 ar7, B1).
pub(super) fn identity(
    profile: &ServerProfile<'_>,
    resolver: Resolver,
    asker: Asker<'_>,
) -> Result<(Session, PathBuf), Refusal> {
    identity_in(&std::env::temp_dir(), profile, resolver, asker)
}

/// [`identity`] under the temporary directory `tmp`: a test hands in its
/// own, so no test changes the process's `TMPDIR` under its siblings.
fn identity_in(
    tmp: &Path,
    profile: &ServerProfile<'_>,
    resolver: Resolver,
    asker: Asker<'_>,
) -> Result<(Session, PathBuf), Refusal> {
    (!in_private(profile.bootstrap))
        .then_some(())
        .ok_or(Refusal::Identity)?;
    let placed = match asker {
        Some(ignored) => placement(tmp, profile.reach, ignored),
        None => Ok(None),
    };
    let scratch = match placed.or(Err(Refusal::Establishment))? {
        Some(placement) => Session::placed("server", &placement),
        None => Session::create_under(tmp, "server"),
    };
    let scratch = scratch.or(Err(Refusal::Establishment))?;
    let anchor = scratch.anchor().or(Err(Refusal::Establishment))?;
    let (etc, _) = generate(&anchor, Path::new("etc"), resolver).or(Err(Refusal::Establishment))?;
    Ok((scratch, etc))
}

/// Where a server's session tree under `tmp` may stand, proved through the
/// one placement every box call's session takes ([`Placement::of`], #1091
/// ar7, B6), before anything is made: against the Git worktree that holds
/// each root of the seat's `reach` that stands, as Git names it from that
/// root. Reach exclusion (`clear`) keeps a root from holding the tree;
/// this keeps the tree out of the change set of a checkout a root lies in.
/// Inside such a checkout it is admitted only where `ignored`, the
/// caller's Git asker (brokkr-runtime's `places::git_ignored`, which this
/// crate cannot reach), answers that Git ignores it there. A reach with no
/// root standing has no checkout to keep the tree out of: `None`, and the
/// session is made unplaced.
pub(super) fn placement(
    tmp: &Path,
    reach: &Reach,
    ignored: &Ignored,
) -> Result<Option<Placement>, Misplaced> {
    let mut placed = None;
    for root in reach.writable.iter().chain(&reach.readable) {
        if root.is_dir() {
            let asked = |dir: &Path, rel: &str| ignored(dir, rel);
            let placement = Placement::temporary(tmp, root, asked)?;
            placed.get_or_insert(placement);
        }
    }
    Ok(placed)
}

/// Git's answer to whether `rel` under the worktree `dir` is ignored, as
/// the caller asks it, its refusal in Git's words.
pub(super) type Ignored = dyn Fn(&Path, &str) -> std::io::Result<bool>;

/// The asker a server box's identity tree is placed with, if any.
pub(super) type Asker<'a> = Option<&'a Ignored>;

impl ServerBox {
    /// [`ServerBox::prepare`], its identity tree placed before it is made
    /// through the one placement, against the checkout each standing root
    /// of the seat's reach lies in, Git asked through `ignored` (#1091 ar7,
    /// B6): the broker's box that serves a seat.
    pub fn prepare_placed(
        program: &ServerProgram,
        profile: &ServerProfile<'_>,
        ignored: &Ignored,
    ) -> Result<ServerBox, Refusal> {
        #[cfg(target_os = "linux")]
        return ServerBox::observed_with(
            program,
            profile,
            &super::sources::Host::live(),
            Some(ignored),
        );
        #[cfg(not(target_os = "linux"))]
        ServerBox::prepared(
            program,
            profile,
            |_, _| Err(Refusal::Unavailable),
            Some(ignored),
        )
    }
}

#[cfg(test)]
mod tests;
