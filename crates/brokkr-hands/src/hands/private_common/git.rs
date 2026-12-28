//! Git process invocations used to stage and promote a private common directory.

use std::ffi::OsStr;

use crate::hands::git::{
    bounded_output, bounded_output_with_input, scrubbed_git_command, Unanswered,
};

use super::errors::StoreError;

pub(super) struct GitRun {
    pub(super) ok: bool,
    pub(super) stdout: String,
    pub(super) stdout_bytes: Vec<u8>,
    pub(super) stderr: String,
}

pub(super) fn run_git_with_env(
    program: &str,
    args: &[&str],
    envs: &[(&str, &OsStr)],
) -> Result<GitRun, StoreError> {
    let mut cmd = scrubbed_git_command(program);
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = bounded_output(&mut cmd).map_err(|cause| could_not_run(program, args, cause))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Ok(GitRun {
        ok: out.status.success(),
        stdout,
        stdout_bytes: out.stdout,
        stderr,
    })
}

pub(super) fn run_git(program: &str, args: &[&str]) -> Result<GitRun, StoreError> {
    run_git_with_env(program, args, &[])
}

pub(super) fn git(program: &str, args: &[&str]) -> Result<String, StoreError> {
    git_with_env(program, args, &[])
}

/// Run `git` and return its raw stdout bytes, for callers that classify a
/// NUL-delimited configuration listing without lossy UTF-8 decoding.
pub(super) fn git_bytes(program: &str, args: &[&str]) -> Result<Vec<u8>, StoreError> {
    let run = run_git_with_env(program, args, &[])?;
    if !run.ok {
        return Err(git_failed(args, run.stderr));
    }
    Ok(run.stdout_bytes)
}

pub(super) fn git_with_env(
    program: &str,
    args: &[&str],
    envs: &[(&str, &OsStr)],
) -> Result<String, StoreError> {
    let run = run_git_with_env(program, args, envs)?;
    if !run.ok {
        return Err(git_failed(args, run.stderr));
    }
    Ok(run.stdout)
}

fn git_failed(args: &[&str], stderr: String) -> StoreError {
    StoreError::GitFailed {
        args: owned(args),
        stderr,
    }
}

/// Run `git` with explicit stdin bytes (used for atomic `git update-ref
/// --no-deref -z --stdin` transactions).
pub(super) fn git_with_stdin(
    program: &str,
    args: &[&str],
    stdin_bytes: &[u8],
) -> Result<String, StoreError> {
    let mut cmd = scrubbed_git_command(program);
    let out = bounded_output_with_input(cmd.args(args), stdin_bytes)
        .map_err(|cause| could_not_run(program, args, cause))?;
    if !out.status.success() {
        return Err(StoreError::GitFailed {
            args: owned(args),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn could_not_run(program: &str, args: &[&str], cause: Unanswered) -> StoreError {
    StoreError::CouldNotRun {
        program: program.to_string(),
        args: owned(args),
        cause: cause.to_string(),
    }
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(ToString::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_bytes_returns_git_failed_on_nonzero_exit() {
        let err = git_bytes("false", &["--version"]).unwrap_err();
        assert!(matches!(err, StoreError::GitFailed { .. }));
    }
}
