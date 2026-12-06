//! Shared fail-closed `launchctl print` classification for both the helper
//! executable (`src/main.rs`) and the native probe host (`native.rs`).
//!
//! A spawn error, signal termination, or unexpected nonzero exit (including a
//! missing bootstrap domain or permission refusal) is returned as `Err` so job
//! absence is never certified when `launchctl` itself fails.

use std::process::Command;

/// Result of querying a launchd service target with `launchctl print`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchdJobPresence {
    Loaded,
    Absent,
}

fn is_service_not_found(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    combined.contains("could not find service")
        || combined.contains("could not find specified service")
}

fn diagnostic_excerpt(stdout: &str, stderr: &str) -> String {
    match (stdout.trim(), stderr.trim()) {
        ("", err) => err.to_string(),
        (out, "") => out.to_string(),
        (out, err) => format!("{out} | {err}"),
    }
}

/// Classify a `launchctl print <domain-target>` exit status, stdout, and stderr.
///
/// Only exit code `0` certifies `Loaded`, and only `launchctl`'s explicit
/// service-not-found diagnostic (exit `113` or `3` with a "Could not find
/// [specified] service" message on stdout or stderr) certifies `Absent`. Every
/// other nonzero exit or signal termination fails closed as `Err`.
pub(crate) fn classify_launchctl_print(
    status_code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<LaunchdJobPresence, String> {
    match status_code {
        Some(0) => Ok(LaunchdJobPresence::Loaded),
        Some(113 | 3) if is_service_not_found(stdout, stderr) => Ok(LaunchdJobPresence::Absent),
        Some(code) => Err(format!(
            "launchctl print failed with exit code {code}: {}",
            diagnostic_excerpt(stdout, stderr)
        )),
        None => Err(format!(
            "launchctl print terminated by signal: {}",
            diagnostic_excerpt(stdout, stderr)
        )),
    }
}

/// Run `<launchctl_bin> print <domain_target>` and classify job presence.
pub(crate) fn job_presence_with(
    launchctl_bin: &str,
    domain_target: &str,
) -> Result<LaunchdJobPresence, String> {
    let out = Command::new(launchctl_bin)
        .args(["print", domain_target])
        .output()
        .map_err(|error| format!("{launchctl_bin} print {domain_target}: {error}"))?;
    classify_launchctl_print(
        out.status.code(),
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
    )
}

/// Return `Ok(true)` if the job is loaded, `Ok(false)` only when `launchctl`
/// explicitly reports the service absent, and `Err` on any execution error.
pub(crate) fn job_loaded_with(launchctl_bin: &str, domain_target: &str) -> Result<bool, String> {
    job_presence_with(launchctl_bin, domain_target).map(|state| state == LaunchdJobPresence::Loaded)
}
