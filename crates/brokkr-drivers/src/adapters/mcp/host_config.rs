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

const HOST_TEMP: &str = "/tmp";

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
    outside_seat_paths(Path::new(HOST_TEMP), workdir, input)
}

/// Stage Ultra credentials in an external scratch directory or the host root.
/// Refuse a root that lies inside a box mount or another seat data path.
pub(crate) fn host_stage_root(workdir: &str, input: &Value) -> Result<PathBuf, StageRootError> {
    host_stage_root_with(workdir, input, |_| {})
}

fn host_stage_root_with(
    workdir: &str,
    input: &Value,
    checked: impl FnOnce(&Path),
) -> Result<PathBuf, StageRootError> {
    let workdir_path = workdir_or_dot(workdir);
    let reach = sealed_reach(input);
    let scratch = scratch_dir(input).map(resolve_candidate);
    if let Some(candidate) = scratch.as_deref() {
        if !in_workdir(candidate, workdir_path, &reach) {
            check_stage_root(candidate, workdir_path, input, &reach, None)?;
            checked(candidate);
            if candidate.is_dir() {
                return Ok(candidate.to_path_buf());
            }
        }
    }
    let root = Path::new(HOST_TEMP).canonicalize()?;
    check_stage_root(&root, workdir_path, input, &reach, scratch.as_deref())?;
    Ok(root)
}

pub(super) fn outside_seat_paths(temp: &Path, workdir: &str, input: &Value) -> io::Result<PathBuf> {
    let reach = sealed_reach(input);
    let root = temp.canonicalize()?;
    let reachable = seat_paths(workdir_or_dot(workdir), input)
        .into_iter()
        .flatten()
        .chain(scratch_dir(input))
        .chain([reach.worktree().path()])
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

fn scratch_dir(input: &Value) -> Option<&Path> {
    input
        .get("scratch_dir")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(Path::new)
}

fn seat_paths<'a>(workdir: &'a Path, input: &'a Value) -> [Option<&'a Path>; 4] {
    let path = |key| input.get(key).and_then(Value::as_str).map(Path::new);
    [
        Some(workdir),
        path("result_path").and_then(Path::parent),
        path(ARTIFACT_ROOT),
        path(KEPT_SESSION_HOME),
    ]
}

fn check_stage_root(
    candidate: &Path,
    workdir: &Path,
    input: &Value,
    reach: &Sealed,
    resolved_scratch: Option<&Path>,
) -> Result<(), StageRootError> {
    let mounted = workspace_host_mounts(reach)
        .into_iter()
        .chain(seat_paths(workdir, input).into_iter().flatten())
        .filter(|entry| !entry.as_os_str().is_empty())
        .map(resolve_candidate)
        .chain(resolved_scratch.map(Path::to_path_buf))
        .find(|mounted| candidate.starts_with(mounted));
    if let Some(bind) = mounted {
        return Err(StageRootError::InsideMount {
            root: candidate.to_path_buf(),
            bind,
        });
    }
    Ok(())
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
