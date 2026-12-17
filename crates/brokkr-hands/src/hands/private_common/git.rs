//! Git process invocations used to stage and promote a private common directory.

use std::ffi::OsStr;
use std::io::Write;
use std::process::Stdio;

use crate::hands::git::scrubbed_git_command;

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
    let out = crate::process::spawned::output(&mut cmd)
        .map_err(|error| could_not_run(program, args, error))?;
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
    let out = scrubbed_git_command(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            // `Stdio::piped()` above always hands back a stdin handle. It
            // is dropped before the wait so git reads end of input.
            let mut stdin = child.stdin.take().expect("stdin is piped");
            let _ = stdin.write_all(stdin_bytes);
            drop(stdin);
            child.wait_with_output()
        })
        .map_err(|error| could_not_run(program, args, error))?;
    if !out.status.success() {
        return Err(StoreError::GitFailed {
            args: owned(args),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn could_not_run(program: &str, args: &[&str], error: std::io::Error) -> StoreError {
    StoreError::CouldNotRun {
        program: program.to_string(),
        args: owned(args),
        cause: error.to_string(),
    }
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(ToString::to_string).collect()
}
