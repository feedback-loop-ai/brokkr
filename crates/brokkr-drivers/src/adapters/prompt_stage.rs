//! Prompt-file staging outside the deliverable worktree (proposed decision
//! 0139, #1571).
//!
//! When an ambient `TMPDIR` points inside the seat's worktree (or inside the
//! enclosing Git repository when `workdir` is omitted), `{prompt_file}` is
//! created under the first available directory root strictly outside that guard
//! so transient prompt files never pollute verified Git trees.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::{stage_prompt_with, PromptStageError};

/// Stage `{prompt_file}` outside `workdir` (or the enclosing Git repository
/// root / non-root `current_dir` when `workdir` is omitted, failing closed if
/// `current_dir` cannot be resolved) when ambient `TMPDIR` points inside the
/// worktree, so temporary prompt files never pollute a deliverable tree (#1571).
pub(super) fn stage_prompt_outside(
    prompt: &str,
    workdir: &str,
) -> Result<tempfile::NamedTempFile, PromptStageError> {
    let roots = [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
    ];
    stage_prompt_outside_with(prompt, workdir, std::env::current_dir, &roots)
}

/// Walk upward from `start` to locate any enclosing Git repository root
/// (directory containing a `.git` directory or file).
fn enclosing_git_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| dir.join(".git").symlink_metadata().is_ok())
        .map(Path::to_path_buf)
}

pub(crate) fn stage_prompt_outside_with(
    prompt: &str,
    workdir: &str,
    current_dir: impl FnOnce() -> std::io::Result<PathBuf>,
    roots: &[PathBuf],
) -> Result<tempfile::NamedTempFile, PromptStageError> {
    let guard = if !workdir.is_empty() {
        Some(resolve_stage_path(Path::new(workdir)))
    } else {
        let cwd = current_dir().map_err(PromptStageError::Create)?;
        let resolved = resolve_stage_path(&cwd);
        enclosing_git_root(&resolved).or_else(|| (resolved.parent().is_some()).then_some(resolved))
    };
    stage_prompt_outside_in(prompt, guard.as_deref(), roots)
}

pub(crate) fn stage_prompt_outside_in(
    prompt: &str,
    workdir: Option<&Path>,
    roots: &[PathBuf],
) -> Result<tempfile::NamedTempFile, PromptStageError> {
    let create = || {
        let mut last_err = None;
        for root in roots {
            if !root.is_dir() {
                continue;
            }
            if let Some(dir) = workdir {
                if resolve_stage_path(root).starts_with(dir) {
                    continue;
                }
            }
            match tempfile::Builder::new()
                .prefix("forge-prompt-")
                .suffix(".md")
                .tempfile_in(root)
            {
                Ok(file) => return Ok(file),
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            std::io::Error::other("no temporary directory available outside workdir")
        }))
    };
    stage_prompt_with(prompt, create, |file, bytes| file.write_all(bytes))
}

/// Stage a prompt file inside `dir` when the engine supplies an in-workspace
/// `scratch_dir` (e.g. `.brokkr/work/scratch`, #1570), falling back to
/// [`stage_prompt_outside`] otherwise (#1571).
#[cfg(test)]
pub(crate) fn stage_prompt_in(
    prompt: &str,
    dir: Option<&Path>,
) -> Result<tempfile::NamedTempFile, PromptStageError> {
    stage_prompt_for(prompt, "", dir)
}

pub(super) fn stage_prompt_for(
    prompt: &str,
    workdir: &str,
    dir: Option<&Path>,
) -> Result<tempfile::NamedTempFile, PromptStageError> {
    let Some(dir) = dir else {
        return stage_prompt_outside(prompt, workdir);
    };
    std::fs::create_dir_all(dir).map_err(PromptStageError::Create)?;
    stage_prompt_with(
        prompt,
        || {
            tempfile::Builder::new()
                .prefix("forge-prompt-")
                .suffix(".md")
                .tempfile_in(dir)
        },
        |file, bytes| file.write_all(bytes),
    )
}

fn resolve_stage_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
