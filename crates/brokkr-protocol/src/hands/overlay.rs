//! Where a box's overlay binds write, their bubblewrap argv (#504), and
//! which bubblewrap can build them.

use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use super::session::{private_dir, Anchor, Existing};
use super::{namespace_path, overlay_supported_by, BindMode, HandsSpec};

/// The overlay floor on a spec, asking `reported` for bwrap's version
/// only when the spec binds an overlay: the launch runs the binary, and
/// `doctor` hands in what its probe found, so both judge by one rule.
pub fn overlay_supported_with(
    spec: &HandsSpec,
    bwrap: &Path,
    reported: impl FnOnce() -> String,
) -> Result<(), String> {
    if !spec.binds.iter().any(|bind| bind.mode == BindMode::Overlay) {
        return Ok(());
    }
    overlay_supported_by(&reported(), bwrap)
}

/// Where a box's overlay binds write.
#[derive(Debug, Clone, Copy)]
pub enum OverlayWrites<'a> {
    /// Upper layers in this session's held tree, which outlives one call:
    /// a hands server runs one box per tool call, and a call reads what
    /// the last one wrote. The layers are made in the tree it holds, never
    /// through its name (#1091 ar7, B1).
    Session(&'a Anchor),
    /// A tmpfs inside the box (`--tmp-overlay`), gone with it: a
    /// single-shot exec box's writes are discarded. An upper layer on the
    /// host's disk made the box's init, unmounting it, sync that whole
    /// disk, which on a loaded host outlasted the engine's settle bound.
    /// The tmpfs has no size of its own, so the kernel's default holds,
    /// half the host's RAM: past it a write fails with ENOSPC in the box,
    /// and nothing falls back to disk.
    Ram,
}

/// The argv of the overlay bind at `index` over `host`, its lower layer
/// `lower`, the source sealed for it (U8a2c), and its writes where `writes`
/// says. A session's layer is made before the box starts, and a layer that
/// cannot be made is an error, never a writable bind. Its upper and work
/// directories are made by the walk in the session's held tree, owner-only,
/// and returned by their paths below it and the descriptors the walk
/// returned (#1091 ar7, B1): bubblewrap takes an overlay's layers by name,
/// so the box holds each name to its descriptor at its last look
/// ([`super::session::unchanged`]).
pub(super) fn overlay_argv(
    lower: &Path,
    host: &Path,
    index: usize,
    writes: OverlayWrites<'_>,
) -> std::io::Result<(Vec<String>, Layers)> {
    let host_path = |path: &Path| path.to_string_lossy().into_owned();
    let mut argv = vec!["--overlay-src".to_string(), host_path(lower)];
    let mut layers = Vec::new();
    match writes {
        OverlayWrites::Session(session) => {
            let layer = Path::new("overlay").join(index.to_string());
            argv.push("--overlay".to_string());
            for below in [layer.join("upper"), layer.join("work")] {
                let held = private_dir(session, &below, Existing::Narrow)?;
                argv.push(host_path(&session.path().join(&below)));
                layers.push((below, held));
            }
        }
        OverlayWrites::Ram => argv.push("--tmp-overlay".to_string()),
    }
    argv.push(namespace_path(host));
    Ok((argv, layers))
}

/// A session's overlay layers, each by its path below the session and the
/// descriptor the walk returned for it.
pub(super) type Layers = Vec<(PathBuf, OwnedFd)>;
