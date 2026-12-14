//! Select the host root for per-launch configuration.

use std::{
    io,
    path::{Path, PathBuf},
};

use brokkr_hands::hands::workspace_host_mounts;
use brokkr_protocol::adapter_data::KEPT_SESSION_HOME;
use brokkr_protocol::hands_data::Sealed;
use serde_json::Value;

use super::{sealed_reach, ARTIFACT_ROOT};

/// Why selecting a host stage root failed closed (decision 0162).
#[derive(Debug, thiserror::Error)]
pub(crate) enum StageRootError {
    #[error(
        "stage root '{}' lies inside mounted box path '{}'",
        root.display(),
        bind.display()
    )]
    InsideMount { root: PathBuf, bind: PathBuf },
    #[error(
        "could not stage pi's private engine directory and launch configuration: {}",
        .0.kind()
    )]
    Io(#[from] io::Error),
}

/// A workspace namespace has its own /tmp. The host's fixed temporary
/// root also avoids inheriting a TMPDIR that another seat can write.
pub fn host_config_root(workdir: &str, input: &Value) -> io::Result<PathBuf> {
    outside_seat_paths(Path::new("/tmp"), workdir, input)
}

/// Stage inside `input["scratch_dir"]` when it names an existing directory
/// outside every path the workspace box mounts and every seat data path.
/// Absent or in-workdir `scratch_dir` falls back to [`host_config_root`].
/// An external `scratch_dir` inside any mounted box path or seat path refuses
/// naming both the root and the bind; it never falls back silently (O1).
pub(crate) fn host_stage_root(workdir: &str, input: &Value) -> Result<PathBuf, StageRootError> {
    if let Some(scratch) = input
        .get("scratch_dir")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
    {
        let workdir_path = workdir_or_dot(workdir);
        let reach = sealed_reach(input);
        let candidate = resolve_candidate(Path::new(scratch));
        if !in_workdir(&candidate, workdir_path, &reach) {
            if let Some(bind) = first_mounted_path(&candidate, workdir_path, input, &reach, false) {
                return Err(StageRootError::InsideMount {
                    root: candidate,
                    bind,
                });
            }
            if let Ok(root) = Path::new(scratch).canonicalize() {
                if root.is_dir() {
                    return Ok(root);
                }
            }
        }
    }
    Ok(host_config_root(workdir, input)?)
}

pub(super) fn outside_seat_paths(temp: &Path, workdir: &str, input: &Value) -> io::Result<PathBuf> {
    let workdir_path = workdir_or_dot(workdir);
    let reach = sealed_reach(input);
    let root = temp.canonicalize()?;
    if first_mounted_path(&root, workdir_path, input, &reach, true).is_some() {
        return Err(io::Error::other(
            "the host temporary directory is inside the seat's paths",
        ));
    }
    Ok(root)
}

fn workdir_or_dot(workdir: &str) -> &Path {
    Path::new(if workdir.is_empty() { "." } else { workdir })
}

fn in_workdir(candidate: &Path, workdir: &Path, reach: &Sealed) -> bool {
    let worktree = reach.worktree().path();
    let bases = [
        Some(workdir),
        (!worktree.as_os_str().is_empty()).then_some(worktree),
    ];
    bases
        .into_iter()
        .flatten()
        .any(|base| candidate.starts_with(resolve_candidate(base)))
}

fn first_mounted_path(
    candidate: &Path,
    workdir: &Path,
    input: &Value,
    reach: &Sealed,
    include_scratch: bool,
) -> Option<PathBuf> {
    let path = |key| input.get(key).and_then(Value::as_str).map(Path::new);
    let seat_paths = [
        Some(workdir),
        include_scratch.then(|| path("scratch_dir")).flatten(),
        path("result_path").and_then(Path::parent),
        path(ARTIFACT_ROOT),
        path(KEPT_SESSION_HOME),
    ];
    workspace_host_mounts(reach)
        .into_iter()
        .chain(seat_paths.into_iter().flatten())
        .filter(|entry| !entry.as_os_str().is_empty())
        .map(resolve_candidate)
        .find(|mounted| candidate.starts_with(mounted))
}

fn resolve_candidate(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or(path.to_path_buf());
    abs.ancestors()
        .find_map(|ancestor| {
            let resolved = ancestor.canonicalize().ok()?;
            let tail = abs.strip_prefix(ancestor).unwrap_or(Path::new(""));
            Some(resolved.join(tail))
        })
        .unwrap_or(abs)
}

#[cfg(test)]
mod tests;
