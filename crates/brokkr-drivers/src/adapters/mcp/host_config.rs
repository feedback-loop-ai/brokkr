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
pub fn host_config_root(workdir: &str, input: &Value) -> io::Result<PathBuf> {
    outside_seat_paths(Path::new("/tmp"), workdir, input)
}

/// Stage inside `input["scratch_dir"]` when it names an existing directory
/// outside the seat's reachable paths (`workdir`, `result_path`,
/// `artifact_root`, `kept_session_home`, sealed worktree and binds); fall
/// back to [`host_config_root`] otherwise so an in-workspace `scratch_dir`
/// never places host-staged files inside a boxed seat.
pub(crate) fn host_stage_root(workdir: &str, input: &Value) -> io::Result<PathBuf> {
    if let Some(scratch) = input
        .get("scratch_dir")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
    {
        if let Ok(root) = outside_seat_paths_with(Path::new(scratch), workdir, input, false) {
            if root.is_dir() {
                return Ok(root);
            }
        }
    }
    host_config_root(workdir, input)
}

pub(super) fn outside_seat_paths(temp: &Path, workdir: &str, input: &Value) -> io::Result<PathBuf> {
    outside_seat_paths_with(temp, workdir, input, true)
}

fn outside_seat_paths_with(
    temp: &Path,
    workdir: &str,
    input: &Value,
    include_scratch: bool,
) -> io::Result<PathBuf> {
    let path = |key| input.get(key).and_then(Value::as_str).map(Path::new);
    let workdir = Path::new(if workdir.is_empty() { "." } else { workdir });
    let reach = sealed_reach(input);
    let root = temp.canonicalize()?;
    let paths = [
        Some(workdir),
        include_scratch.then(|| path("scratch_dir")).flatten(),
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
