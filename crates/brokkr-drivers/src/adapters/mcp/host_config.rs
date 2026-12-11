//! Select the host root for per-launch configuration.

use std::{
    io,
    path::{Path, PathBuf},
};

use brokkr_protocol::adapter_data::KEPT_SESSION_HOME;
use serde_json::Value;

use super::{sealed_reach, ARTIFACT_ROOT};

/// A workspace namespace has its own /tmp. The host's fixed temporary
/// root also avoids inheriting a TMPDIR that another seat can write.
pub(crate) fn host_config_root(workdir: &str, input: &Value) -> io::Result<PathBuf> {
    outside_seat_paths(Path::new("/tmp"), workdir, input)
}

pub(super) fn outside_seat_paths(temp: &Path, workdir: &str, input: &Value) -> io::Result<PathBuf> {
    let path = |key| input.get(key).and_then(Value::as_str).map(Path::new);
    let workdir = Path::new(if workdir.is_empty() { "." } else { workdir });
    let reach = sealed_reach(input);
    let root = temp.canonicalize()?;
    let paths = [
        Some(workdir),
        path("scratch_dir"),
        path("result_path").and_then(Path::parent),
        path(ARTIFACT_ROOT),
        path(KEPT_SESSION_HOME),
        Some(reach.worktree().path()),
    ];
    let reachable = paths
        .into_iter()
        .flatten()
        .chain(reach.binds().iter().map(|bind| bind.path()));
    if reachable
        .filter_map(|path| path.canonicalize().ok())
        .any(|path| root.starts_with(path))
    {
        return Err(io::Error::other(
            "the host temporary directory is inside the seat's paths",
        ));
    }
    Ok(root)
}

#[cfg(test)]
mod tests;
