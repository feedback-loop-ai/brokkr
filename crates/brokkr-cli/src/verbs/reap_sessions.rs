//! `brokkr system reap-sessions` (issue #1323, decision 0180): inspect or
//! remove host-wide kept harness sessions (`dsh-homes/engine-home-*` and
//! `agy-conversations/<uuid>`) owned by ended runs across every known
//! journal, with `--dry-run` and explicit `--orphans` opt-in.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{anyhow, Result};
use brokkr_runtime::reap_sessions::{self as reaper, JournalSource, ReapOptions};

use crate::render::Safe;
use crate::{hearths_of, now_rfc3339, Exit};

/// Arguments for `brokkr system reap-sessions`.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct ReapSessionsArgs {
    /// List what a pass would remove or keep, with sizes, and write nothing.
    #[arg(long = "dry-run")]
    pub(crate) dry_run: bool,
    /// Also remove kept sessions that no known journal names. Without this
    /// flag, unreferenced sessions are listed and kept.
    #[arg(long)]
    pub(crate) orphans: bool,
    /// Emit the report as JSON.
    #[arg(long)]
    pub(crate) json: bool,
    /// The world's map — every distinct hearth journal it names is scanned
    /// (default the found folder's .brokkr/realms.json or ./realms.json,
    /// when present).
    #[arg(long)]
    pub(crate) realms: Option<PathBuf>,
    /// Known journal database path to scan. Repeatable; outranks the realms
    /// map when given.
    #[arg(long)]
    pub(crate) db: Vec<PathBuf>,
}

/// Run `brokkr system reap-sessions` against the current host's `HOME`.
pub(crate) fn run(
    workspace: &Path,
    args: ReapSessionsArgs,
    out: &mut impl Write,
) -> Result<ExitCode> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("this host names no HOME, so it holds no kept sessions"))?;
    let now = now_rfc3339();
    run_in(workspace, args, &home, &now, out)
}

/// Testable seam for [`run`] with explicit `home` and `now`.
pub(crate) fn run_in(
    workspace: &Path,
    args: ReapSessionsArgs,
    home: &Path,
    now: &str,
    out: &mut impl Write,
) -> Result<ExitCode> {
    let journals = resolve_journals(workspace, args.realms, args.db)?;
    let report = reaper::reap(&ReapOptions {
        home,
        journals: &journals,
        dry_run: args.dry_run,
        include_orphans: args.orphans,
        now,
    })?;
    if args.json {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        out.write_all(report.lines_with(safe).as_bytes())?;
    }
    if report.failed.is_empty() {
        Ok(Exit::Completed.into())
    } else {
        Ok(Exit::Failed.into())
    }
}

fn resolve_journals(
    workspace: &Path,
    realms: Option<PathBuf>,
    dbs: Vec<PathBuf>,
) -> Result<Vec<JournalSource>> {
    if !dbs.is_empty() {
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(dbs.len());
        for path in dbs {
            if seen.insert(path.clone()) {
                out.push(JournalSource {
                    path,
                    required: true,
                });
            }
        }
        return Ok(out);
    }
    let hearths = hearths_of(workspace, realms, None)?;
    Ok(hearths
        .into_iter()
        .map(|hearth| JournalSource {
            path: hearth.journal,
            required: false,
        })
        .collect())
}

fn safe(text: &str) -> String {
    Safe::new(text).as_str().to_string()
}

#[cfg(test)]
mod tests;
